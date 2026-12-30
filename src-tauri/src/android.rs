//! Android SDK: Essenv's own SDK in `%LOCALAPPDATA%\Essenv\android-sdk`.
//!
//! Setting it up downloads Google's command-line tools (sdkmanager, avdmanager) into
//! `cmdline-tools\latest`, sets the user `ANDROID_HOME` and puts the tools first on the user PATH.
//! Packages (platform-tools, platforms, build-tools, ...) are installed afterwards with sdkmanager.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use specta::Type;

use crate::paths;
use crate::proc;
use crate::runtime::http;
use crate::tasks::TaskCtx;

const REPOSITORY: &str = "https://dl.google.com/android/repository/";

pub fn sdk_root() -> PathBuf {
    paths::data_dir().join("android-sdk")
}

fn cmdline_tools() -> PathBuf {
    sdk_root().join("cmdline-tools").join("latest")
}

pub fn sdkmanager() -> PathBuf {
    cmdline_tools().join("bin").join("sdkmanager.bat")
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AndroidStatus {
    /// Essenv's SDK folder.
    pub root: String,
    /// The command-line tools are installed (sdkmanager exists).
    pub installed: bool,
    /// Version of the command-line tools (Pkg.Revision), e.g. "23.0".
    pub cmdline_tools: Option<String>,
    /// The user's ANDROID_HOME, or the machine one when the user has none.
    pub android_home: Option<String>,
    /// ANDROID_HOME points to Essenv's SDK.
    pub active: bool,
}

pub fn status() -> AndroidStatus {
    let root = sdk_root();
    let android_home = crate::envpath::user_var("ANDROID_HOME").or_else(|| std::env::var("ANDROID_HOME").ok());
    let active = android_home.as_deref().is_some_and(|h| same_path(h, &root.to_string_lossy()));
    AndroidStatus {
        root: root.display().to_string(),
        installed: sdkmanager().is_file(),
        cmdline_tools: read_revision(&cmdline_tools().join("source.properties")),
        android_home,
        active,
    }
}

fn same_path(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('\\').eq_ignore_ascii_case(b.trim().trim_end_matches('\\'))
}

/// `Pkg.Revision=23.0` from a package's source.properties.
fn read_revision(file: &std::path::Path) -> Option<String> {
    fs::read_to_string(file)
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("Pkg.Revision=").map(|v| v.trim().to_string()))
}

/// Size of the SDK folder in bytes.
pub fn size() -> f64 {
    let mut total = 0u64;
    let mut stack = vec![sdk_root()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = fs::symlink_metadata(e.path()) else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                total += m.len();
            }
        }
    }
    total as f64
}

/// The Windows archive of the latest command-line tools, from Google's repository list.
#[derive(Debug)]
struct Archive {
    file: String,
    sha1: String,
    size: u64,
    revision: String,
}

fn latest_cmdline_tools() -> Result<Archive> {
    let xml = http()?
        .get(format!("{REPOSITORY}repository2-3.xml"))
        .send()?
        .error_for_status()?
        .text()
        .context("reading Google's Android repository list")?;
    parse_cmdline_tools(&xml)
}

/// Text between `<tag>` and `</tag>` (first match).
fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = s.find(&open)? + open.len();
    let end = s[start..].find(&format!("</{name}>"))? + start;
    Some(s[start..end].trim())
}

fn parse_cmdline_tools(xml: &str) -> Result<Archive> {
    let start = xml.find(r#"<remotePackage path="cmdline-tools;latest">"#).ok_or_else(|| anyhow!("cmdline-tools not listed"))?;
    let end = xml[start..].find("</remotePackage>").map(|e| e + start).ok_or_else(|| anyhow!("bad repository list"))?;
    let pkg = &xml[start..end];
    let revision = match (tag(pkg, "major"), tag(pkg, "minor")) {
        (Some(major), Some(minor)) => format!("{major}.{minor}"),
        (Some(major), None) => major.to_string(),
        _ => String::new(),
    };
    for archive in pkg.split("<archive>").skip(1) {
        if tag(archive, "host-os") != Some("windows") {
            continue;
        }
        let file = tag(archive, "url").ok_or_else(|| anyhow!("archive without url"))?.to_string();
        // Only a plain file name from Google's repository folder.
        if !file.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) || !file.ends_with(".zip") {
            bail!("unexpected archive name: {file}");
        }
        let sha1 = archive
            .split("<checksum type=\"sha1\">")
            .nth(1)
            .and_then(|r| r.split("</checksum>").next())
            .map(|s| s.trim().to_string())
            .ok_or_else(|| anyhow!("archive without sha1"))?;
        let size = tag(archive, "size").and_then(|s| s.parse().ok()).unwrap_or(0);
        return Ok(Archive { file, sha1, size, revision });
    }
    bail!("no Windows build of the command-line tools")
}

/// Remove Essenv's SDK completely: the folder with every package, ANDROID_HOME when it still
/// points there, and the SDK's PATH entries.
pub fn remove(log: &dyn Fn(String)) -> Result<()> {
    let root = sdk_root();
    tracing::info!("removing the Android SDK from {}", root.display());
    // adb leaves a background server running from platform-tools, which keeps the folder in use.
    let adb = root.join("platform-tools").join("adb.exe");
    if adb.is_file() {
        log("Stopping the adb server...".into());
        let _ = proc::command(&adb).arg("kill-server").output();
    }
    log(format!("Deleting {}...", root.display()));
    crate::paths::remove_folder(&root)?;
    crate::envpath::remove_user_var_if("ANDROID_HOME", &root.to_string_lossy())?;
    crate::envpath::remove_from_path(&root.join("platform-tools"))?;
    crate::envpath::remove_from_path(&cmdline_tools().join("bin"))?;
    tracing::info!("Android SDK removed from {}", root.display());
    crate::flutter::sync_config();
    log("Android SDK removed. ANDROID_HOME and the PATH entries are gone (open a new terminal).".into());
    Ok(())
}

/// At start-up: when Essenv's SDK folder is gone but ANDROID_HOME / PATH still point to it, drop
/// those leftovers.
pub fn forget_if_removed() {
    let root = sdk_root();
    if root.exists() {
        return;
    }
    let _ = crate::envpath::remove_user_var_if("ANDROID_HOME", &root.to_string_lossy());
    let _ = crate::envpath::remove_from_path(&root.join("platform-tools"));
    let _ = crate::envpath::remove_from_path(&cmdline_tools().join("bin"));
}

/// Download Google's command-line tools into Essenv's SDK and point ANDROID_HOME at it.
/// Cancellable: a cancelled or failed download leaves no partial files behind.
pub fn setup(ctx: &TaskCtx) -> Result<()> {
    let root = sdk_root();
    fs::create_dir_all(&root)?;
    (ctx.log)(format!("Android SDK folder: {}", root.display()));

    let archive = latest_cmdline_tools()?;
    (ctx.log)(format!(
        "Command-line tools {} ({:.0} MB): {REPOSITORY}{}",
        archive.revision,
        archive.size as f64 / 1048576.0,
        archive.file
    ));
    ctx.check()?;

    fs::create_dir_all(paths::downloads_dir())?;
    let zip_path = paths::downloads_dir().join(&archive.file);
    let downloaded = download(ctx, &format!("{REPOSITORY}{}", archive.file), &zip_path, archive.size);
    if let Err(e) = downloaded.and_then(|_| check_sha1(&zip_path, &archive.sha1)) {
        let _ = fs::remove_file(&zip_path);
        return Err(e);
    }

    // The zip holds one `cmdline-tools` folder; sdkmanager expects it at cmdline-tools\latest.
    (ctx.log)("Extracting...".into());
    let tmp = root.join(".tmp-cmdline-tools");
    let _ = fs::remove_dir_all(&tmp);
    let extracted = (|| -> Result<()> {
        zip::ZipArchive::new(File::open(&zip_path)?)?.extract(&tmp).context("extracting the command-line tools")?;
        ctx.check()?;
        let inner = tmp.join("cmdline-tools");
        if !inner.join("bin").join("sdkmanager.bat").is_file() {
            bail!("the archive has no cmdline-tools\\bin\\sdkmanager.bat");
        }
        let target = cmdline_tools();
        if target.exists() {
            fs::remove_dir_all(&target)?;
        }
        fs::create_dir_all(target.parent().unwrap())?;
        fs::rename(&inner, &target).context("moving the command-line tools into place")?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::remove_file(&zip_path);
    extracted?;

    crate::envpath::set_user_var("ANDROID_HOME", &root.to_string_lossy())?;
    crate::envpath::prepend_to_path(&[root.join("platform-tools"), cmdline_tools().join("bin")])?;
    tracing::info!("Android SDK command-line tools {} installed", archive.revision);
    crate::flutter::sync_config();
    (ctx.log)(format!("ANDROID_HOME is now {} (open a new terminal to use it).", root.display()));
    (ctx.log)("Done. Accept the SDK licenses, then install platform-tools and a platform from the Packages tab.".into());
    Ok(())
}

/// Stream `url` into `dest`, logging every 5 MB and stopping when the task is cancelled.
fn download(ctx: &TaskCtx, url: &str, dest: &std::path::Path, expected: u64) -> Result<()> {
    let mut resp = http()?.get(url).send()?.error_for_status().with_context(|| format!("downloading {url}"))?;
    let total = resp.content_length().unwrap_or(expected).max(1);
    let mut file = File::create(dest)?;
    let mut buf = vec![0u8; 256 * 1024];
    const STEP: u64 = 5 * 1048576;
    let (mut done, mut next_report) = (0u64, STEP);
    loop {
        ctx.check()?;
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        if done >= next_report || done == total {
            let pct = done * 100 / total;
            (ctx.log)(format!("Downloaded {:.0} of {:.0} MB ({pct}%)", done as f64 / 1048576.0, total as f64 / 1048576.0));
            next_report = done / STEP * STEP + STEP;
        }
    }
    Ok(())
}

fn check_sha1(file: &std::path::Path, expected: &str) -> Result<()> {
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    let mut f = File::open(file)?;
    std::io::copy(&mut f, &mut hasher)?;
    let actual: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !actual.eq_ignore_ascii_case(expected) {
        bail!("Checksum mismatch: the download is damaged, try again");
    }
    Ok(())
}

// ------------------------------------------------------------------ packages (Android CLI)

/// Google's Android CLI (`android sdk ...`), shipped with the command-line tools. It replaces
/// sdkmanager, brings its own Java runtime, and accepts the SDK license as part of installing.
fn cli() -> PathBuf {
    cmdline_tools().join("bin").join("android.exe")
}

/// `android --no-metrics --sdk=<Essenv's SDK> sdk <args>` (no usage data sent to Google).
fn cli_command(args: &[&str]) -> Result<std::process::Command> {
    if !cli().is_file() {
        bail!("Set up the Android SDK first (SDK tab)");
    }
    let root = sdk_root();
    let mut cmd = proc::command(cli());
    cmd.arg("--no-metrics")
        .arg(format!("--sdk={}", root.display()))
        .arg("sdk")
        .args(args)
        .env("ANDROID_HOME", &root);
    Ok(cmd)
}

/// Package groups shown in the Packages tab (no emulator images, add-ons or sources).
const GROUPS: &[&str] = &["platforms/", "build-tools/", "platform-tools", "cmdline-tools/", "ndk/", "cmake/"];

#[derive(Debug, Clone, Serialize, Type)]
pub struct SdkPackage {
    /// e.g. `platforms/android-36`, `build-tools/36.0.0`, `platform-tools`.
    pub path: String,
    pub version: String,
    /// Newer version available for an installed package.
    pub update: Option<String>,
    pub description: String,
    pub installed: bool,
}

/// Installed and available packages of the shown groups (`android sdk list --all`).
pub fn packages() -> Result<Vec<SdkPackage>> {
    let out = cli_command(&["list", "--all"])?.output().context("running the Android CLI")?;
    if !out.status.success() {
        bail!("android sdk list failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let mut list = parse_list(&String::from_utf8_lossy(&out.stdout));
    for p in list.iter_mut().filter(|p| p.installed && p.version == "unknown") {
        // Extracted by Essenv's setup (no package.xml): the version is in source.properties.
        let dir = sdk_root().join(p.path.replace('/', "\\"));
        if let Some(v) = read_revision(&dir.join("source.properties")) {
            p.version = v;
        }
    }
    for p in list.iter_mut() {
        let same = p
            .update
            .as_deref()
            .is_some_and(|u| crate::runtime::version_key(u) == crate::runtime::version_key(&p.version));
        if same {
            p.update = None;
        }
    }
    Ok(list)
}

/// Lines look like `  platforms/android-36   2.0.0   Android SDK Platform 36` (available) or
/// `  platform-tools   37.0.2  ->  37.0.3   Android SDK Platform-Tools` (installed, update available).
fn parse_list(text: &str) -> Vec<SdkPackage> {
    let mut installed = false;
    let mut out = Vec::new();
    for raw in text.lines() {
        // Installed lines are colored (yellow: update available, green: up to date).
        let line = crate::tasks::strip_ansi(raw);
        let line = line.as_str();
        let t = line.trim();
        if t.starts_with("Installed packages") {
            installed = true;
            continue;
        }
        if t.starts_with("Available packages") {
            installed = false;
            continue;
        }
        if !line.starts_with("  ") || t.starts_with('(') {
            continue;
        }
        let mut words = t.split_whitespace();
        let (Some(path), Some(version)) = (words.next(), words.next()) else { continue };
        if !GROUPS.iter().any(|g| path.starts_with(g)) {
            continue;
        }
        // "(+1)" before the name means more versions exist (shown with --all-versions): not part of the name.
        let rest: Vec<&str> =
            words.skip_while(|w| w.starts_with("(+") && w.ends_with(')')).collect();
        let (update, description) = match rest.as_slice() {
            ["->", new, desc @ ..] => (Some(new.to_string()), desc.join(" ")),
            desc => (None, desc.join(" ")),
        };
        out.push(SdkPackage { path: path.to_string(), version: version.to_string(), update, description, installed });
    }
    out
}

#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize, Type)]
pub enum SdkAction {
    Install,
    Update,
    Remove,
}

/// A package path from the UI: one of the shown groups, plain characters only.
pub fn valid_package(path: &str) -> bool {
    path.len() <= 100
        && GROUPS.iter().any(|g| path.starts_with(g))
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))
        && !path.contains("..")
}

/// The command for installing / updating / removing one package. Run it as a task.
pub fn package_command(action: SdkAction, path: &str) -> Result<std::process::Command> {
    if !valid_package(path) {
        bail!("'{path}' is not an Android SDK package");
    }
    let verb = match action {
        SdkAction::Install => "install",
        SdkAction::Update => "update",
        SdkAction::Remove => "remove",
    };
    cli_command(&[verb, path])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<remotePackage path="cmdline-tools;9.0"></remotePackage>
  <remotePackage path="cmdline-tools;latest">
    <revision><major>23</major><minor>0</minor></revision>
    <archives>
      <archive><complete><size>181052239</size><checksum type="sha1">aaa</checksum>
        <url>commandlinetools-linux-16111833_latest.zip</url></complete><host-os>linux</host-os></archive>
      <archive><complete><size>154957218</size><checksum type="sha1">57d04f2d</checksum>
        <url>commandlinetools-win-16111833_latest.zip</url></complete><host-os>windows</host-os></archive>
    </archives>
  </remotePackage>"#;

    #[test]
    fn finds_the_windows_archive() {
        let a = parse_cmdline_tools(SAMPLE).unwrap();
        assert_eq!(a.file, "commandlinetools-win-16111833_latest.zip");
        assert_eq!(a.sha1, "57d04f2d");
        assert_eq!(a.size, 154957218);
        assert_eq!(a.revision, "23.0");
    }

    #[test]
    fn parses_the_package_list() {
        let text = "Installed packages:\n\u{1b}[33m  cmdline-tools/latest   unknown   ->   23.0.0  Android SDK Command-line Tools (latest)\n  platform-tools   37.0.3   Android SDK Platform-Tools\nAvailable packages:\n  add-ons/addon-google_apis-google-10   2.0.0   Google APIs\n  platforms/android-36   2.0.0   (+1) Android SDK Platform 36\n  system-images/android-36/google_apis/x86_64   1.0.0   Google APIs x86_64\n";
        let list = parse_list(text);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].path, "cmdline-tools/latest");
        assert_eq!(list[0].update.as_deref(), Some("23.0.0"));
        assert!(list[0].installed && list[1].installed && !list[2].installed);
        assert_eq!(list[2].description, "Android SDK Platform 36");
    }

    #[test]
    fn package_paths() {
        for ok in ["platforms/android-36", "build-tools/36.0.0", "platform-tools", "ndk/28.0.13004108", "cmake/3.31.6"] {
            assert!(valid_package(ok), "{ok}");
        }
        for bad in ["system-images/android-36/x", "platforms/../x", "platforms/a b", "platforms/a;b", "", "add-ons/x"] {
            assert!(!valid_package(bad), "{bad}");
        }
    }

    #[test]
    #[ignore = "runs the Android CLI"]
    fn live_packages() {
        let list = packages().unwrap();
        let installed: Vec<_> = list.iter().filter(|p| p.installed).map(|p| (&p.path, &p.version, &p.update)).collect();
        println!("{} packages; installed: {installed:?}", list.len());
        assert!(list.iter().any(|p| p.path == "platform-tools" && p.installed));
    }

    #[test]
    #[ignore = "network"]
    fn live_repository_list() {
        let a = latest_cmdline_tools().unwrap();
        println!("{a:?}");
        assert!(a.file.starts_with("commandlinetools-win-"));
    }
}
