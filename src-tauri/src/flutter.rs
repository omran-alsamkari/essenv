//! Flutter: versions from Google's release list, and running the `flutter` tool with the pieces
//! Essenv manages (default JDK, Android SDK, Gradle home).

use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::config::Config;
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime};

const RELEASES: &str = "https://storage.googleapis.com/flutter_infra_release/releases/releases_windows.json";

#[derive(Deserialize)]
struct ReleaseList {
    base_url: String,
    releases: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    channel: String,
    version: String,
    archive: String,
    sha256: String,
    release_date: String,
    dart_sdk_version: Option<String>,
}

/// Stable and beta releases (dev is old and unmaintained), each with its sha256 and Dart version.
pub fn fetch_releases() -> Result<Vec<RemoteVersion>> {
    let list: ReleaseList = runtime::http()?
        .get(RELEASES)
        .send()?
        .error_for_status()?
        .json()
        .context("reading Flutter's release list")?;
    Ok(parse_releases(list))
}

fn parse_releases(list: ReleaseList) -> Vec<RemoteVersion> {
    let base = list.base_url.trim_end_matches('/').to_string();
    let mut out: Vec<(Release, RemoteVersion)> = Vec::new();
    for r in list.releases {
        if !matches!(r.channel.as_str(), "stable" | "beta")
            || !crate::validate::is_version(&r.version)
            || out.iter().any(|(o, _)| o.version == r.version)
        {
            continue;
        }
        let dart = r.dart_sdk_version.as_deref().map(|d| format!(" · Dart {}", d.split_whitespace().next().unwrap_or(d)));
        let rv = RemoteVersion {
            version: r.version.clone(),
            url: format!("{base}/{}", r.archive),
            label: format!("{}{}", r.channel, dart.unwrap_or_default()),
            npm: None,
            sha256: Some(r.sha256.clone()),
        };
        out.push((r, rv));
    }
    // Newest line first; inside a line stable before beta, so "Major versions" picks the stable one.
    out.sort_by(|(a, _), (b, _)| {
        let line = |r: &Release| runtime::version_key(r.version.split('-').next().unwrap_or(&r.version));
        line(b)
            .cmp(&line(a))
            .then((a.channel != "stable").cmp(&(b.channel != "stable")))
            .then(b.release_date.cmp(&a.release_date))
    });
    out.into_iter().map(|(_, rv)| rv).collect()
}

/// What a Flutter build needs from outside Flutter, for the page's banners.
#[derive(Debug, serde::Serialize, specta::Type)]
pub struct FlutterStatus {
    /// The flutter tool runs git (version info, `flutter channel`).
    pub git: bool,
    /// Essenv's Android SDK is set up (Android builds).
    pub android_sdk: bool,
    /// The Visual Studio C++ build tools (Windows desktop builds).
    pub build_tools: bool,
}

pub fn status() -> FlutterStatus {
    let git = proc::command("git").arg("--version").output().is_ok_and(|o| o.status.success());
    FlutterStatus {
        git,
        android_sdk: crate::android::status().installed,
        build_tools: crate::rust::build_tools_installed(),
    }
}

/// `flutter <args>` of one installed version, with the default JDK, Essenv's Android SDK and Gradle
/// home, and without analytics or the version check (Essenv manages versions).
pub fn command(version: &str, args: &[&str]) -> Result<Command> {
    let bat = runtime::exe_path(Runtime::Flutter, version);
    if !bat.is_file() {
        bail!("Flutter {version} is not installed");
    }
    let mut cmd = proc::command(&bat);
    cmd.args(["--suppress-analytics", "--no-version-check"]).args(args);
    environment(&mut cmd, version);
    Ok(cmd)
}

/// What a Flutter build needs from the other pages, plus this version's own Dart package cache.
/// Read from the registry, because Essenv's own environment is older than a Set as default made in
/// this run.
pub fn environment(cmd: &mut Command, version: &str) {
    cmd.env("PUB_CACHE", crate::pub_global::cache(version));
    // This version's flutter / dart first, so the tool does not find another Flutter on PATH
    // (flutter doctor warns, and plugins run `dart` from PATH).
    let mut path = vec![runtime::bin_dir(Runtime::Flutter, version), crate::pub_global::bin_dir(version)];
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    if let Ok(joined) = std::env::join_paths(path) {
        cmd.env("PATH", joined);
    }
    let cfg = Config::load();
    if let Some(jdk) = cfg.default_version(Runtime::Java).filter(|v| runtime::exe_path(Runtime::Java, v).is_file()) {
        cmd.env("JAVA_HOME", crate::paths::install_dir(Runtime::Java, jdk));
    }
    if let Some(sdk) = crate::envpath::user_var("ANDROID_HOME") {
        cmd.env("ANDROID_HOME", sdk);
    }
    cmd.env("GRADLE_USER_HOME", crate::gradle::user_home());
}

/// A Flutter project's arguments: the entry is a flutter command (`run -d windows`, optionally
/// starting with `flutter`); empty runs the web app on the project's port without opening a browser.
pub fn project_args(entry: &str, port: u16) -> Vec<String> {
    let mut words: Vec<String> = entry.split_whitespace().map(str::to_string).collect();
    if words.first().is_some_and(|w| w.eq_ignore_ascii_case("flutter") || w.eq_ignore_ascii_case("flutter.bat")) {
        words.remove(0);
    }
    if words.is_empty() {
        let web = format!("run -d web-server --web-hostname 127.0.0.1 --web-port {port}");
        return web.split(' ').map(str::to_string).collect();
    }
    words
}

fn run_quiet(mut cmd: Command) -> Result<String> {
    let out = cmd.output().context("running flutter")?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        bail!("{}", text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("flutter failed"));
    }
    Ok(text)
}

/// After an install: analytics off for Flutter and Dart (like `--no-metrics` for the Android CLI).
/// The first run also builds the flutter tool, so it is done here and not on the first project run.
pub fn after_install(version: &str, log: &dyn Fn(String)) {
    if runtime::installed_versions(Runtime::Flutter).len() == 1 {
        crate::pub_global::adopt_old_cache(version, log);
    }
    log("Turning off Flutter and Dart analytics...".into());
    if let Err(e) = command(version, &["config", "--no-analytics"]).and_then(run_quiet) {
        log(format!("flutter config --no-analytics: {e}"));
    }
    let dart = crate::paths::install_dir(Runtime::Flutter, version).join("bin").join("dart.bat");
    let mut cmd = proc::command(dart);
    cmd.arg("--disable-analytics");
    if let Err(e) = run_quiet(cmd) {
        log(format!("dart --disable-analytics: {e}"));
    }
}

/// Flutter keeps its own JDK and Android SDK settings (`flutter config --jdk-dir / --android-sdk`,
/// one settings file for all versions), and they win over JAVA_HOME / ANDROID_HOME. Point them at
/// the default JDK and Essenv's SDK (empty clears them). Runs in the background after the default
/// Flutter or JDK changes and after the Android SDK is set up or removed.
pub fn sync_config() {
    std::thread::spawn(|| {
        let cfg = Config::load();
        let Some(flutter) = cfg.default_version(Runtime::Flutter).cloned() else { return };
        let jdk = cfg
            .default_version(Runtime::Java)
            .filter(|v| runtime::exe_path(Runtime::Java, v).is_file())
            .map(|v| crate::paths::install_dir(Runtime::Java, v).to_string_lossy().into_owned())
            .unwrap_or_default();
        let sdk = if crate::android::status().installed {
            crate::android::sdk_root().to_string_lossy().into_owned()
        } else {
            String::new()
        };
        let args = ["config".to_string(), format!("--jdk-dir={jdk}"), format!("--android-sdk={sdk}")];
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match command(&flutter, &args).and_then(run_quiet) {
            Ok(_) => tracing::info!("flutter config: jdk-dir={jdk} android-sdk={sdk}"),
            Err(e) => tracing::warn!("flutter config failed: {e}"),
        }
    });
}

// ------------------------------------------------------------------ flutter doctor

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type)]
pub enum DoctorLevel {
    Ok,
    Warning,
    Error,
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct DoctorLine {
    pub level: DoctorLevel,
    pub text: String,
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct DoctorSection {
    pub level: DoctorLevel,
    /// e.g. "Android toolchain - develop for Android devices (Android SDK version 37.0.0)".
    pub title: String,
    pub lines: Vec<DoctorLine>,
}

/// `flutter doctor -v` of the default version, as sections.
pub fn doctor() -> Result<Vec<DoctorSection>> {
    let Some(version) = Config::load().default_version(Runtime::Flutter).cloned() else {
        bail!("Install a Flutter version and set it as default first");
    };
    let out = command(&version, &["doctor", "-v"])?.output().context("running flutter doctor")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let sections = parse_doctor(&text);
    if sections.is_empty() {
        bail!("flutter doctor failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(sections)
}

/// Sections start with `[√]` / `[✓]`, `[!]` or `[X]` / `[✗]`; their lines with `•`, `!` or `X`
/// (lines without a mark continue the one above). The timing (` [453ms]`) is dropped.
fn parse_doctor(text: &str) -> Vec<DoctorSection> {
    let mark = |c: char| match c {
        '!' => Some(DoctorLevel::Warning),
        'X' | 'x' | '✗' | '☠' => Some(DoctorLevel::Error),
        '√' | '✓' | '•' => Some(DoctorLevel::Ok),
        _ => None,
    };
    let mut out: Vec<DoctorSection> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix('[') {
            let mut chars = rest.chars();
            if let (Some(c), Some(']')) = (chars.next(), chars.next()) {
                if let Some(level) = mark(c) {
                    let mut title = chars.as_str().trim().to_string();
                    if title.ends_with(']') {
                        if let Some(i) = title.rfind(" [") {
                            title.truncate(i);
                        }
                    }
                    out.push(DoctorSection { level, title, lines: Vec::new() });
                    continue;
                }
            }
        }
        let Some(section) = out.last_mut() else { continue };
        if !line.starts_with(' ') || line.trim().is_empty() {
            continue;
        }
        let trimmed = line.trim();
        let mut chars = trimmed.chars();
        match (chars.next().and_then(mark), chars.next()) {
            (Some(level), Some(' ')) => section.lines.push(DoctorLine { level, text: chars.as_str().trim().to_string() }),
            _ => match section.lines.last_mut() {
                Some(last) => {
                    last.text.push('\n');
                    last.text.push_str(trimmed);
                }
                None => section.lines.push(DoctorLine { level: DoctorLevel::Ok, text: trimmed.to_string() }),
            },
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_keep_stable_first_in_a_line() {
        let list: ReleaseList = serde_json::from_str(
            r#"{"base_url":"https://storage.googleapis.com/flutter_infra_release/releases","releases":[
            {"channel":"beta","version":"3.51.0-0.1.pre","archive":"beta/windows/b.zip","sha256":"aa","release_date":"2026-12-01","dart_sdk_version":"3.15.0 (build 3.15.0-1.0.dev)"},
            {"channel":"stable","version":"3.50.1","archive":"stable/windows/s.zip","sha256":"bb","release_date":"2026-11-20","dart_sdk_version":"3.14.0"},
            {"channel":"beta","version":"3.50.0-0.3.pre","archive":"beta/windows/c.zip","sha256":"cc","release_date":"2026-11-25"},
            {"channel":"dev","version":"2.0.0","archive":"dev/windows/d.zip","sha256":"dd","release_date":"2021-01-01"},
            {"channel":"stable","version":"3.50.1","archive":"stable/windows/dup.zip","sha256":"ee","release_date":"2026-11-19"}
            ]}"#,
        )
        .unwrap();
        let out = parse_releases(list);
        let v: Vec<_> = out.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(v, ["3.51.0-0.1.pre", "3.50.1", "3.50.0-0.3.pre"]);
        assert_eq!(out[1].url, "https://storage.googleapis.com/flutter_infra_release/releases/stable/windows/s.zip");
        assert_eq!(out[1].label, "stable · Dart 3.14.0");
        assert_eq!(out[0].label, "beta · Dart 3.15.0");
    }

    #[test]
    fn parses_flutter_doctor() {
        let text = r#"[√] Flutter (Channel stable, 3.50.0, on Microsoft Windows [Version 10.0.19045.6466], locale en-US) [453ms]
    • Flutter version 3.50.0 on channel stable at C:\Flutter
    • Dart version 3.14.0

[!] Android toolchain - develop for Android devices (Android SDK version 37.0.0) [271ms]
    • Android SDK at C:\Android\sdk
    ! Multiple adb binaries found. This can cause conflicts and device detection issues:
        - C:\Android\sdk\platform-tools\adb.exe
        - C:\Users\x\AppData\Local\Essenv\android-sdk\platform-tools\adb.exe
    • Java binary at: C:\Program Files\Java\jdk-17\bin\java
      This JDK is specified in your Flutter configuration.
    X Cannot execute C:\Program Files\Java\jdk-17\bin\java to determine the version

[✗] Visual Studio - develop Windows apps
    ✗ Visual Studio not installed

! Doctor found issues in 1 category.
"#;
        let s = parse_doctor(text);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].level, DoctorLevel::Ok);
        assert_eq!(s[0].title, "Flutter (Channel stable, 3.50.0, on Microsoft Windows [Version 10.0.19045.6466], locale en-US)");
        assert_eq!(s[1].level, DoctorLevel::Warning);
        assert_eq!(s[1].lines.len(), 4);
        assert_eq!(s[1].lines[1].level, DoctorLevel::Warning);
        assert!(s[1].lines[1].text.ends_with("platform-tools\\adb.exe"), "{}", s[1].lines[1].text);
        assert!(s[1].lines[2].text.contains("specified in your Flutter configuration"));
        assert_eq!(s[1].lines[3].level, DoctorLevel::Error);
        assert_eq!(s[2].level, DoctorLevel::Error);
        assert_eq!(s[2].lines[0].text, "Visual Studio not installed");
    }

    #[test]
    fn project_args_default_to_the_web_server() {
        assert_eq!(project_args("", 8100).join(" "), "run -d web-server --web-hostname 127.0.0.1 --web-port 8100");
        assert_eq!(project_args("flutter run -d windows", 8100), ["run", "-d", "windows"]);
        assert_eq!(project_args("build web", 1), ["build", "web"]);
    }

    #[test]
    #[ignore = "network"]
    fn live_releases() {
        let list = fetch_releases().unwrap();
        assert!(list.len() > 100);
        println!("{} {} {}", list[0].version, list[0].label, list[0].url);
    }
}
