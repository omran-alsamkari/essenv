//! What one Flutter project's Android build needs (SDK platform, NDK, Gradle, Android Gradle Plugin,
//! Kotlin, JDK), read from the project's Gradle files and checked against Essenv's Android SDK, the
//! Gradle home, the default JDK and the minimums of the project's Flutter version (read from that
//! version's own flutter_tools sources, so they are right for every version).

use std::path::{Path, PathBuf};

use serde::Serialize;
use specta::Type;

use crate::config::{Config, Site};
use crate::runtime::{self, Runtime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ReqState {
    /// Present and in range.
    Ok,
    /// Not installed (an Install or Open button fixes it).
    Missing,
    /// Works, but Flutter warns (older than recommended, or newer than Flutter knows).
    Warning,
    /// The build fails (below Flutter's minimum, or a JDK Gradle cannot run on).
    Error,
    /// The project sets it through a variable Essenv cannot read.
    Unknown,
}

/// What the row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ReqFix {
    /// Install `package` with sdkmanager.
    InstallSdkPackage,
    /// Open the Android SDK page (set up the SDK).
    OpenAndroid,
    /// Open the Java page (install a JDK or change the default).
    OpenJava,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Requirement {
    pub name: String,
    /// What the project asks for, e.g. "android-36", "9.5.0", "17 to 25".
    pub needed: String,
    /// What is there, e.g. "Installed", "JDK 21", "Downloads on the first build".
    pub found: String,
    pub state: ReqState,
    pub note: String,
    pub fix: Option<ReqFix>,
    /// sdkmanager path for InstallSdkPackage, e.g. "platforms/android-36".
    pub package: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProjectRequirements {
    /// The project has an `android` folder.
    pub android: bool,
    /// The Flutter version the project runs with.
    pub flutter: Option<String>,
    pub items: Vec<Requirement>,
}

// ------------------------------------------------------------------ reading Gradle files

/// The value set for `key` (`compileSdk = 36`, `compileSdkVersion 33`, `ndkVersion = "28.2"`,
/// `compileSdk = flutter.compileSdkVersion`), without quotes.
fn setting(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//"))
        .find_map(|l| {
            let rest = l.strip_prefix(key)?;
            if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                return None; // compileSdkVersion when looking for compileSdk
            }
            let rest = rest
                .trim_start()
                .trim_start_matches('=')
                .trim_start()
                .trim_start_matches('(')
                .trim_start();
            let value: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ')' | ',' | ';'))
                .collect();
            let value = value.trim_matches(|c| c == '"' || c == '\'').to_string();
            (!value.is_empty()).then_some(value)
        })
}

/// A declared constant (`val ndkVersion: String = "28.2.13676358"`, `const ndkVersion = '28.2'`,
/// `public final int compileSdkVersion = 34`), without quotes or `Version(…)` wrapping.
fn constant(text: &str, name: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//") && !l.starts_with('*'))
        .find_map(|l| {
            let at = l.find(name)?;
            let before = &l[..at];
            if before.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.') {
                return None;
            }
            let rest = &l[at + name.len()..];
            let rest = rest.split_once('=')?;
            // Only `name: Type =` or `name =` (not `x = name` or a longer name).
            let between = rest.0.trim();
            if !(between.is_empty() || between.starts_with(':')) {
                return None;
            }
            let value = rest.1.trim().trim_end_matches(';').trim();
            Some(unwrap_value(value))
        })
}

/// `"9.5.0"` -> 9.5.0, `Version(9, 3, 1)` -> 9.3.1, `JavaVersion.VERSION_17` -> 17.
fn unwrap_value(value: &str) -> String {
    if let Some(java) = value.split("VERSION_").nth(1) {
        let parts: Vec<&str> = java.split('_').collect();
        return if parts.first() == Some(&"1") && parts.len() > 1 {
            parts[1].to_string()
        } else {
            parts[0].to_string()
        };
    }
    if let Some((_, rest)) = value.split_once('(') {
        if let Some((inside, _)) = rest.rsplit_once(')') {
            return inside.split(',').map(str::trim).collect::<Vec<_>>().join(".");
        }
    }
    value.trim_matches(|c| c == '"' || c == '\'').to_string()
}

/// The version of a plugin in `plugins { id("com.android.application") version "8.7.0" }`.
fn plugin_version(text: &str, id: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//"))
        .find_map(|l| {
            let at = l
                .find(&format!("\"{id}\""))
                .or_else(|| l.find(&format!("'{id}'")))?;
            let rest = l[at + id.len() + 2..].split_once("version")?.1;
            let value: String = rest
                .trim_start()
                .trim_start_matches('(')
                .chars()
                .skip_while(|c| *c == '"' || *c == '\'')
                .take_while(|c| *c != '"' && *c != '\'' && *c != ')' && !c.is_whitespace())
                .collect();
            (!value.is_empty()).then_some(value)
        })
}

/// Old projects: `classpath 'com.android.tools.build:gradle:7.3.0'`.
fn classpath_version(text: &str, artifact: &str) -> Option<String> {
    let at = text.find(artifact)?;
    let value: String = text[at + artifact.len()..]
        .chars()
        .take_while(|c| *c != '"' && *c != '\'' && !c.is_whitespace())
        .collect();
    (!value.is_empty() && !value.starts_with('$')).then_some(value)
}

/// `distributionUrl=https\://services.gradle.org/distributions/gradle-8.12-all.zip` -> (8.12, all).
fn wrapper_dist(text: &str) -> Option<(String, String)> {
    let url = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("distributionUrl="))?;
    let file = url
        .rsplit('/')
        .next()?
        .strip_prefix("gradle-")?
        .strip_suffix(".zip")?;
    let (version, flavor) = file.rsplit_once('-')?;
    Some((version.to_string(), flavor.to_string()))
}

fn read_first(dir: &Path, names: &[&str]) -> String {
    names
        .iter()
        .find_map(|n| std::fs::read_to_string(dir.join(n)).ok())
        .unwrap_or_default()
}

// ------------------------------------------------------------------ Flutter's own numbers

/// Defaults and minimums of one Flutter version, from its flutter_tools sources.
#[derive(Default)]
struct FlutterNumbers {
    /// FlutterExtension (`flutter.compileSdkVersion`, `flutter.ndkVersion`, ...).
    extension: String,
    /// DependencyVersionChecker: error* (the build fails) and warn* (Flutter warns).
    checker: String,
    /// gradle_utils.dart: maxKnownAndSupported*.
    utils: String,
}

impl FlutterNumbers {
    fn load(version: &str) -> Self {
        Self::from_tools(
            &crate::paths::install_dir(Runtime::Flutter, version)
                .join("packages")
                .join("flutter_tools"),
        )
    }

    fn from_tools(tools: &Path) -> Self {
        let kotlin = tools.join("gradle").join("src").join("main").join("kotlin");
        let groovy = tools.join("gradle").join("src").join("main").join("groovy");
        Self {
            extension: read_first(&kotlin, &["FlutterExtension.kt"])
                + &read_first(&groovy, &["flutter.groovy"]),
            checker: read_first(&kotlin, &["DependencyVersionChecker.kt"]),
            utils: read_first(
                &tools.join("lib").join("src").join("android"),
                &["gradle_utils.dart"],
            ),
        }
    }

    /// `flutter.compileSdkVersion` -> 36; plain values stay as they are; other variables -> None.
    fn resolve(&self, value: &str) -> Option<String> {
        match value.strip_prefix("flutter.") {
            Some(name) => constant(&self.extension, name),
            None if value.starts_with(|c: char| c.is_ascii_digit()) => Some(value.to_string()),
            None => value.strip_prefix("android-").map(str::to_string),
        }
    }

    fn checker(&self, name: &str) -> Option<String> {
        constant(&self.checker, name)
    }

    fn utils(&self, name: &str) -> Option<String> {
        constant(&self.utils, name)
    }
}

// ------------------------------------------------------------------ checks

fn older(a: &str, b: &str) -> bool {
    runtime::version_key(a) < runtime::version_key(b)
}

/// Newer than `max`, compared only as far as `max` goes ("9.4.2" is not newer than "9.4").
fn newer_than(v: &str, max: &str) -> bool {
    let parts = max.split('.').count();
    let mut v = runtime::version_key(v);
    v.truncate(parts);
    let mut max = runtime::version_key(max);
    max.truncate(parts);
    v > max
}

/// Range check of a Gradle-side version against Flutter's minimum, recommended and newest known.
fn range_state(
    v: &str,
    error: Option<&str>,
    warn: Option<&str>,
    max: Option<&str>,
) -> (ReqState, String) {
    if let Some(e) = error.filter(|e| older(v, e)) {
        return (
            ReqState::Error,
            format!("This Flutter needs {e} or newer; update it in the project's Gradle files."),
        );
    }
    if let Some(w) = warn.filter(|w| older(v, w)) {
        return (
            ReqState::Warning,
            format!("Flutter recommends {w} or newer."),
        );
    }
    if let Some(m) = max.filter(|m| newer_than(v, m)) {
        return (
            ReqState::Warning,
            format!("Newer than this Flutter knows ({m}); it may not work."),
        );
    }
    (ReqState::Ok, String::new())
}

/// The newest Java the newest Gradle runs on.
const NEWEST_JAVA: u64 = 27;

/// The newest Java a Gradle version runs on (Gradle's compatibility matrix).
fn max_java_for_gradle(gradle: &str) -> u64 {
    const TABLE: [(&str, u64); 11] = [
        ("7.3", 16),
        ("7.5", 17),
        ("7.6", 18),
        ("8.3", 19),
        ("8.5", 20),
        ("8.8", 21),
        ("8.10", 22),
        ("8.14", 23),
        ("9.1", 24),
        ("9.4", 25),
        ("9.8", 26),
    ];
    TABLE
        .iter()
        .find(|(below, _)| older(gradle, below))
        .map_or(NEWEST_JAVA, |(_, java)| *java)
}

/// The oldest Java the Android Gradle Plugin runs on.
fn min_java_for_agp(agp: &str) -> u64 {
    if !older(agp, "8") {
        17
    } else if !older(agp, "7") {
        11
    } else {
        8
    }
}

/// The Gradle wrapper has fully downloaded this distribution (`<hash>\gradle-X-bin.zip.ok`).
fn gradle_downloaded(home: &Path, version: &str, flavor: &str) -> bool {
    let name = format!("gradle-{version}-{flavor}");
    let Ok(entries) = std::fs::read_dir(home.join("wrapper").join("dists").join(&name)) else {
        return false;
    };
    entries
        .flatten()
        .any(|e| e.path().join(format!("{name}.zip.ok")).is_file())
}

/// The SDK package of a compileSdk. Since Android 17 (37) a platform has a minor version in its name.
fn platform_package(api: &str) -> String {
    let minor = if api.parse::<u32>().is_ok_and(|n| n >= 37) { ".0" } else { "" };
    format!("platforms/android-{api}{minor}")
}

/// Its folder: `android-37`, or an installed `android-37.<minor>`.
fn platform_dir(sdk: &Path, api: &str) -> PathBuf {
    let platforms = sdk.join("platforms");
    let plain = platforms.join(format!("android-{api}"));
    if plain.is_dir() {
        return plain;
    }
    let minor = |name: &str| name.strip_prefix(&format!("android-{api}.")).is_some_and(|m| m.parse::<u32>().is_ok());
    let entries = std::fs::read_dir(&platforms).into_iter().flatten().flatten();
    entries.filter(|e| e.file_name().to_str().is_some_and(minor)).map(|e| e.path()).next().unwrap_or(plain)
}

/// What to show for a value Essenv could not resolve.
fn unread_needed(raw: &str) -> String {
    if raw.starts_with("flutter.") { "Flutter's default".into() } else { raw.into() }
}

fn unread_note(raw: &str) -> &'static str {
    if raw.starts_with("flutter.") {
        "Install the project's Flutter version in Essenv to check it."
    } else {
        "Set through a variable in app/build.gradle."
    }
}

fn row(
    name: &str,
    needed: impl Into<String>,
    found: impl Into<String>,
    state: ReqState,
    note: impl Into<String>,
) -> Requirement {
    Requirement {
        name: name.into(),
        needed: needed.into(),
        found: found.into(),
        state,
        note: note.into(),
        fix: None,
        package: None,
    }
}

/// Build-Tools: the version the project sets, or else any (Flutter prefers the platform's major,
/// e.g. 36.x for android-36, and finds no valid SDK without one). A missing one gets its exact
/// package later, in `requirements` (that needs the SDK's package list).
fn build_tools_row(app: &str, platform: &str, m: &Machine) -> Requirement {
    let name = "Build-Tools";
    let Some(sdk) = &m.sdk else {
        let mut r = row(name, format!("{platform}.x"), "No Android SDK", ReqState::Missing, "Set up the Android SDK first.");
        r.fix = Some(ReqFix::OpenAndroid);
        return r;
    };
    let mut installed: Vec<String> = std::fs::read_dir(sdk.join("build-tools"))
        .map(|d| d.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    installed.sort_by_key(|v| std::cmp::Reverse(runtime::version_key(v)));
    let missing = |needed: String, package: Option<String>| {
        let mut r = row(name, needed, "Not installed", ReqState::Missing, "Flutter needs it to find a valid Android SDK.");
        r.fix = Some(ReqFix::InstallSdkPackage);
        r.package = package;
        r
    };
    if let Some(v) = setting(app, "buildToolsVersion").filter(|v| v.starts_with(|c: char| c.is_ascii_digit())) {
        return if installed.contains(&v) {
            row(name, v, "Installed", ReqState::Ok, "")
        } else {
            missing(v.clone(), Some(format!("build-tools/{v}")))
        };
    }
    let prefix = format!("{platform}.");
    match installed.iter().find(|v| v.starts_with(&prefix)).or(installed.first()) {
        Some(v) => row(name, format!("{platform}.x"), format!("Installed ({v})"), ReqState::Ok, ""),
        None => missing(format!("{platform}.x"), None),
    }
}

struct Machine {
    sdk: Option<PathBuf>,
    gradle_home: PathBuf,
    /// Major version of the default JDK.
    jdk: Option<u64>,
}

fn check(android: &Path, flutter: &FlutterNumbers, m: &Machine) -> Vec<Requirement> {
    let app = read_first(&android.join("app"), &["build.gradle.kts", "build.gradle"]);
    let settings = read_first(android, &["settings.gradle.kts", "settings.gradle"]);
    let root_build = read_first(android, &["build.gradle.kts", "build.gradle"]);
    let wrapper = read_first(
        &android.join("gradle").join("wrapper"),
        &["gradle-wrapper.properties"],
    );
    let mut out = Vec::new();

    // Android SDK and its packages.
    let sdk_row =
        |name: &str, needed: String, package: String, dir: Option<PathBuf>, note: &str| {
            let mut r = match (&m.sdk, dir) {
                (None, _) => row(
                    name,
                    needed,
                    "No Android SDK",
                    ReqState::Missing,
                    "Set up the Android SDK first.",
                ),
                (Some(_), Some(d)) if d.is_dir() => {
                    row(name, needed, "Installed", ReqState::Ok, "")
                }
                _ => row(name, needed, "Not installed", ReqState::Missing, note),
            };
            if r.state == ReqState::Missing {
                r.fix = Some(if m.sdk.is_some() {
                    ReqFix::InstallSdkPackage
                } else {
                    ReqFix::OpenAndroid
                });
                r.package = m.sdk.is_some().then_some(package);
            }
            r
        };
    if m.sdk.is_none() {
        let mut r = row(
            "Android SDK",
            "Essenv's Android SDK",
            "Not set up",
            ReqState::Missing,
            "Android builds need it.",
        );
        r.fix = Some(ReqFix::OpenAndroid);
        out.push(r);
    }
    match setting(&app, "compileSdk").or_else(|| setting(&app, "compileSdkVersion")) {
        Some(raw) => match flutter.resolve(&raw) {
            Some(n) => {
                out.push(sdk_row(
                    "Android SDK Platform",
                    format!("android-{n}"),
                    platform_package(&n),
                    m.sdk.as_ref().map(|s| platform_dir(s, &n)),
                    "Gradle may also download it on the first build.",
                ));
                out.push(build_tools_row(&app, &n, m));
            }
            None => out.push(row(
                "Android SDK Platform",
                unread_needed(&raw),
                "",
                ReqState::Unknown,
                unread_note(&raw),
            )),
        },
        None => {}
    }
    if let Some(raw) = setting(&app, "ndkVersion") {
        match flutter.resolve(&raw).filter(|v| v.contains('.')) {
            Some(v) => out.push(sdk_row(
                "NDK",
                v.clone(),
                format!("ndk/{v}"),
                m.sdk.as_ref().map(|s| s.join("ndk").join(&v)),
                "Plugins with native code build with it (about 1 GB).",
            )),
            None => out.push(row(
                "NDK",
                unread_needed(&raw),
                "",
                ReqState::Unknown,
                unread_note(&raw),
            )),
        }
    }

    // Gradle (the wrapper downloads it into the Gradle home on the first build).
    let gradle = wrapper_dist(&wrapper);
    match &gradle {
        Some((v, flavor)) => {
            let (state, note) = range_state(
                v,
                flutter.checker("errorGradleVersion").as_deref(),
                flutter.checker("warnGradleVersion").as_deref(),
                flutter
                    .utils("maxKnownAndSupportedGradleVersion")
                    .as_deref(),
            );
            let found = if gradle_downloaded(&m.gradle_home, v, flavor) {
                "Downloaded"
            } else {
                "Downloads on the first build"
            };
            out.push(row("Gradle", v.clone(), found, state, note));
        }
        None => out.push(row(
            "Gradle",
            "",
            "",
            ReqState::Unknown,
            "No gradle-wrapper.properties in android/gradle/wrapper.",
        )),
    }

    // Android Gradle Plugin and Kotlin (Gradle downloads them from Maven).
    let agp = plugin_version(&settings, "com.android.application")
        .or_else(|| classpath_version(&root_build, "com.android.tools.build:gradle:"));
    if let Some(v) = &agp {
        let (state, note) = range_state(
            v,
            flutter.checker("errorAGPVersion").as_deref(),
            flutter.checker("warnAGPVersion").as_deref(),
            flutter.utils("maxKnownAndSupportedAgpVersion").as_deref(),
        );
        out.push(row(
            "Android Gradle Plugin",
            v.clone(),
            "Gradle downloads it",
            state,
            note,
        ));
    }
    let kgp = plugin_version(&settings, "org.jetbrains.kotlin.android").or_else(|| {
        constant(&root_build, "ext.kotlin_version")
            .or_else(|| constant(&root_build, "kotlin_version"))
    });
    if let Some(v) = kgp.filter(|v| v.starts_with(|c: char| c.is_ascii_digit())) {
        let (state, note) = range_state(
            &v,
            flutter.checker("errorKGPVersion").as_deref(),
            flutter.checker("warnKGPVersion").as_deref(),
            flutter.utils("maxKnownAndSupportedKgpVersion").as_deref(),
        );
        out.push(row("Kotlin", v, "Gradle downloads it", state, note));
    }

    // JDK: new enough for AGP and Flutter, old enough for Gradle.
    let min = [
        agp.as_deref().map(min_java_for_agp),
        flutter
            .checker("errorJavaVersion")
            .and_then(|j| j.parse().ok()),
    ]
    .into_iter()
    .flatten()
    .max()
    .unwrap_or(11);
    let max = gradle.as_ref().map_or(NEWEST_JAVA, |(v, _)| max_java_for_gradle(v));
    let needed = format!("{min} to {max}");
    let mut jdk = match m.jdk {
        None => row(
            "JDK",
            needed,
            "No default JDK",
            ReqState::Missing,
            "Install a JDK and set it as default.",
        ),
        Some(j) if j < min => row(
            "JDK",
            needed,
            format!("JDK {j}"),
            ReqState::Error,
            format!("Set a JDK {min} or newer as default."),
        ),
        Some(j) if j > max => row(
            "JDK",
            needed,
            format!("JDK {j}"),
            ReqState::Error,
            format!(
                "Gradle {} cannot run on JDK {j}; set JDK {max} or older as default, or update Gradle.",
                gradle.as_ref().map_or("", |g| g.0.as_str())
            ),
        ),
        Some(j) => row("JDK", needed, format!("JDK {j}"), ReqState::Ok, ""),
    };
    if jdk.state != ReqState::Ok {
        jdk.fix = Some(ReqFix::OpenJava);
    }
    out.push(jdk);
    out
}

/// The requirements of one Flutter project (its version, or the default).
pub fn requirements(site: &Site) -> ProjectRequirements {
    let cfg = Config::load();
    let flutter = site
        .version
        .clone()
        .or_else(|| cfg.default_version(Runtime::Flutter).cloned());
    let android = Path::new(&site.root).join("android");
    if !android.is_dir() {
        return ProjectRequirements {
            android: false,
            flutter,
            items: Vec::new(),
        };
    }
    let numbers = flutter
        .as_deref()
        .map(FlutterNumbers::load)
        .unwrap_or_default();
    let machine = Machine {
        sdk: crate::android::status()
            .installed
            .then(crate::android::sdk_root),
        gradle_home: crate::gradle::user_home(),
        jdk: cfg
            .default_version(Runtime::Java)
            .filter(|v| runtime::exe_path(Runtime::Java, v).is_file())
            .and_then(|v| runtime::version_key(v).first().copied()),
    };
    let mut items = check(&android, &numbers, &machine);
    // Missing Build-Tools without a set version: the newest stable release of the platform's major.
    if let Some(r) = items.iter_mut().find(|r| r.name == "Build-Tools" && r.fix == Some(ReqFix::InstallSdkPackage) && r.package.is_none()) {
        let major = r.needed.trim_end_matches(".x").to_string();
        match crate::android::packages() {
            Ok(list) => r.package = newest_build_tools(&list, &major),
            Err(e) => tracing::warn!("Android package list: {e}"),
        }
        if r.package.is_none() {
            r.fix = Some(ReqFix::OpenAndroid);
            r.note = "Install one from the Android SDK page (SDK packages).".into();
        } else if let Some(p) = &r.package {
            r.needed = p.trim_start_matches("build-tools/").to_string();
        }
    }
    ProjectRequirements { android: true, flutter, items }
}

/// `build-tools/36.1.0` for major 36: the newest stable one (no `-rc`), else the newest of any major.
fn newest_build_tools(list: &[crate::android::SdkPackage], major: &str) -> Option<String> {
    let mut stable: Vec<&str> = list
        .iter()
        .filter_map(|p| p.path.strip_prefix("build-tools/"))
        .filter(|v| !v.contains('-') && !v.contains("rc"))
        .collect();
    stable.sort_by_key(|v| std::cmp::Reverse(runtime::version_key(v)));
    let prefix = format!("{major}.");
    stable.iter().find(|v| v.starts_with(&prefix)).or(stable.first()).map(|v| format!("build-tools/{v}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_gradle_settings() {
        let kts = "android {\n    compileSdk = flutter.compileSdkVersion\n    ndkVersion = \"27.0.12077973\"\n}";
        assert_eq!(
            setting(kts, "compileSdk").as_deref(),
            Some("flutter.compileSdkVersion")
        );
        assert_eq!(setting(kts, "ndkVersion").as_deref(), Some("27.0.12077973"));
        let groovy = "android {\n    compileSdkVersion 33\n    // compileSdk 1\n}";
        assert_eq!(setting(groovy, "compileSdk"), None);
        assert_eq!(setting(groovy, "compileSdkVersion").as_deref(), Some("33"));
    }

    #[test]
    fn reads_constants_and_plugins() {
        let ext = "open class FlutterExtension {\n    val compileSdkVersion: Int = 36\n    val ndkVersion: String = \"28.2.13676358\"\n}";
        assert_eq!(constant(ext, "compileSdkVersion").as_deref(), Some("36"));
        assert_eq!(
            constant(ext, "ndkVersion").as_deref(),
            Some("28.2.13676358")
        );
        let checker = "internal val errorGradleVersion: Version = Version(9, 3, 1)\ninternal val errorJavaVersion: JavaVersion = JavaVersion.VERSION_17";
        assert_eq!(
            constant(checker, "errorGradleVersion").as_deref(),
            Some("9.3.1")
        );
        assert_eq!(constant(checker, "errorJavaVersion").as_deref(), Some("17"));
        assert_eq!(
            constant(
                "const maxKnownAndSupportedAgpVersion = '9.4';",
                "maxKnownAndSupportedAgpVersion"
            )
            .as_deref(),
            Some("9.4")
        );
        let settings = "plugins {\n    id(\"com.android.application\") version \"8.7.0\" apply false\n    id \"org.jetbrains.kotlin.android\" version \"1.8.22\" apply false\n}";
        assert_eq!(
            plugin_version(settings, "com.android.application").as_deref(),
            Some("8.7.0")
        );
        assert_eq!(
            plugin_version(settings, "org.jetbrains.kotlin.android").as_deref(),
            Some("1.8.22")
        );
        let old = "buildscript {\n    ext.kotlin_version = '1.7.10'\n    dependencies { classpath 'com.android.tools.build:gradle:7.3.0' }\n}";
        assert_eq!(
            classpath_version(old, "com.android.tools.build:gradle:").as_deref(),
            Some("7.3.0")
        );
        assert_eq!(
            constant(old, "ext.kotlin_version").as_deref(),
            Some("1.7.10")
        );
        let wrapper =
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.12-all.zip\n";
        assert_eq!(wrapper_dist(wrapper), Some(("8.12".into(), "all".into())));
    }

    #[test]
    fn java_and_version_ranges() {
        assert_eq!(max_java_for_gradle("8.12"), 23);
        assert_eq!(max_java_for_gradle("8.14.3"), 24);
        assert_eq!(max_java_for_gradle("9.3.1"), 25);
        assert_eq!(max_java_for_gradle("9.5.0"), 26);
        assert_eq!(max_java_for_gradle("9.8"), 27);
        assert_eq!(max_java_for_gradle("7.5"), 18);
        assert_eq!(min_java_for_agp("8.7.0"), 17);
        assert_eq!(min_java_for_agp("7.3.0"), 11);
        assert!(!newer_than("9.4.2", "9.4"));
        assert!(newer_than("9.5.0", "9.4"));
        assert_eq!(
            range_state("9.2.0", Some("9.3.1"), Some("9.5.0"), Some("9.5.0")).0,
            ReqState::Error
        );
        assert_eq!(
            range_state("9.4.0", Some("9.3.1"), Some("9.5.0"), Some("9.5.0")).0,
            ReqState::Warning
        );
        assert_eq!(
            range_state("9.5.0", Some("9.3.1"), Some("9.5.0"), Some("9.5.0")).0,
            ReqState::Ok
        );
    }

    #[test]
    fn checks_a_project() {
        let dir = std::env::temp_dir().join(format!("essenv-flutter-req-{}", std::process::id()));
        let android = dir.join("android");
        std::fs::create_dir_all(android.join("app")).unwrap();
        std::fs::create_dir_all(android.join("gradle").join("wrapper")).unwrap();
        std::fs::write(
            android.join("app").join("build.gradle.kts"),
            "compileSdk = flutter.compileSdkVersion\nndkVersion = flutter.ndkVersion\n",
        )
        .unwrap();
        std::fs::write(
            android.join("settings.gradle.kts"),
            "id(\"com.android.application\") version \"9.3.1\" apply false\n",
        )
        .unwrap();
        std::fs::write(
            android
                .join("gradle")
                .join("wrapper")
                .join("gradle-wrapper.properties"),
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-9.5.0-all.zip\n",
        )
        .unwrap();
        let sdk = dir.join("sdk");
        std::fs::create_dir_all(sdk.join("platforms").join("android-36")).unwrap();
        let numbers = FlutterNumbers {
            extension:
                "val compileSdkVersion: Int = 36\nval ndkVersion: String = \"28.2.13676358\"".into(),
            checker: "val errorJavaVersion: JavaVersion = JavaVersion.VERSION_17".into(),
            utils: String::new(),
        };
        let m = Machine {
            sdk: Some(sdk),
            gradle_home: dir.join("gradle"),
            jdk: Some(27),
        };
        let items = check(&android, &numbers, &m);
        let get = |n: &str| items.iter().find(|r| r.name == n).unwrap();
        assert_eq!(get("Android SDK Platform").state, ReqState::Ok);
        assert_eq!(get("NDK").state, ReqState::Missing);
        assert_eq!(get("NDK").package.as_deref(), Some("ndk/28.2.13676358"));
        assert_eq!(get("Gradle").found, "Downloads on the first build");
        assert_eq!(get("JDK").needed, "17 to 26");
        assert_eq!(get("JDK").state, ReqState::Error);
        assert_eq!(get("Build-Tools").state, ReqState::Missing);
        assert_eq!(get("Build-Tools").needed, "36.x");
        std::fs::create_dir_all(dir.join("sdk").join("build-tools").join("35.0.1")).unwrap();
        std::fs::create_dir_all(dir.join("sdk").join("build-tools").join("36.0.0")).unwrap();
        let items = check(&android, &numbers, &m);
        let bt = items.iter().find(|r| r.name == "Build-Tools").unwrap();
        assert_eq!((bt.state, bt.found.as_str()), (ReqState::Ok, "Installed (36.0.0)"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A project made from the templates of the newest Flutter installed in Essenv, checked against
    /// this machine.
    #[test]
    #[ignore = "needs a Flutter version installed in Essenv"]
    fn live_template_project() {
        let version = runtime::installed_versions(Runtime::Flutter).into_iter().next().expect("no Flutter installed");
        let tools = crate::paths::install_dir(Runtime::Flutter, &version).join("packages").join("flutter_tools");
        let tools = tools.as_path();
        let numbers = FlutterNumbers::from_tools(tools);
        let dir = std::env::temp_dir().join(format!("essenv-flutter-live-{}", std::process::id()));
        let android = dir.join("android");
        std::fs::create_dir_all(android.join("app")).unwrap();
        std::fs::create_dir_all(android.join("gradle").join("wrapper")).unwrap();
        let t = tools.join("templates").join("app");
        let app = std::fs::read_to_string(
            t.join("android-kotlin.tmpl")
                .join("app")
                .join("build.gradle.kts.tmpl"),
        )
        .unwrap();
        std::fs::write(android.join("app").join("build.gradle.kts"), app).unwrap();
        let settings =
            std::fs::read_to_string(t.join("android.tmpl").join("settings.gradle.kts.tmpl"))
                .unwrap();
        std::fs::write(
            android.join("settings.gradle.kts"),
            settings
                .replace("{{agpVersion}}", "8.7.0")
                .replace("{{kotlinVersion}}", "2.4.20"),
        )
        .unwrap();
        std::fs::write(
            android
                .join("gradle")
                .join("wrapper")
                .join("gradle-wrapper.properties"),
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.14.5-bin.zip\n",
        )
        .unwrap();
        let m = Machine {
            sdk: Some(crate::android::sdk_root()),
            gradle_home: crate::gradle::user_home(),
            jdk: Some(21),
        };
        for r in check(&android, &numbers, &m) {
            println!(
                "{:<22} {:<16} {:<30} {:?} {:?} {}",
                r.name, r.needed, r.found, r.state, r.package, r.note
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod build_tools_tests {
    use crate::android::SdkPackage;

    #[test]
    fn picks_the_newest_stable_build_tools_of_the_major() {
        let p = |path: &str| SdkPackage { path: path.into(), version: String::new(), update: None, description: String::new(), installed: false };
        let list = [p("build-tools/35.0.1"), p("build-tools/36.0.0"), p("build-tools/36.1.0"), p("build-tools/37.0.0-rc1"), p("platforms/android-36")];
        assert_eq!(super::newest_build_tools(&list, "36").as_deref(), Some("build-tools/36.1.0"));
        assert_eq!(super::newest_build_tools(&list, "40").as_deref(), Some("build-tools/36.1.0"));
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;

    /// A project folder with the given files (relative path, text), removed on drop.
    struct Project(PathBuf);

    impl Project {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let dir = std::env::temp_dir().join(format!("essenv-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for (rel, text) in files {
                let path = dir.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn android(&self) -> PathBuf {
            self.0.join("android")
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn get<'a>(items: &'a [Requirement], name: &str) -> &'a Requirement {
        items.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name} row in {items:#?}"))
    }

    fn numbers() -> FlutterNumbers {
        FlutterNumbers {
            extension: "val compileSdkVersion: Int = 36\nval ndkVersion: String = \"28.2.13676358\"".into(),
            checker: "val errorGradleVersion: Version = Version(8, 7, 0)\nval warnGradleVersion: Version = Version(8, 10, 0)\nval errorAGPVersion: AndroidPluginVersion = AndroidPluginVersion(8, 1, 1)\nval errorJavaVersion: JavaVersion = JavaVersion.VERSION_17".into(),
            utils: "const maxKnownAndSupportedGradleVersion = '9.5.0';".into(),
        }
    }

    #[test]
    fn old_groovy_projects_are_read_too() {
        let p = Project::new(
            "groovy",
            &[
                ("android/app/build.gradle", "android {\n    compileSdkVersion 33\n}\n"),
                ("android/build.gradle", "buildscript {\n    ext.kotlin_version = '1.7.10'\n    dependencies {\n        classpath 'com.android.tools.build:gradle:7.3.0'\n    }\n}\n"),
                ("android/gradle/wrapper/gradle-wrapper.properties", "distributionUrl=https\\://services.gradle.org/distributions/gradle-7.5-all.zip\n"),
            ],
        );
        let m = Machine { sdk: None, gradle_home: p.0.join("gradle-home"), jdk: Some(17) };
        let items = check(&p.android(), &numbers(), &m);
        assert_eq!(get(&items, "Android SDK Platform").needed, "android-33");
        assert_eq!(get(&items, "Android Gradle Plugin").needed, "7.3.0");
        assert_eq!(get(&items, "Kotlin").needed, "1.7.10");
        // Below this Flutter's minimums: the build fails, so these are errors.
        assert_eq!(get(&items, "Gradle").state, ReqState::Error);
        assert_eq!(get(&items, "Android Gradle Plugin").state, ReqState::Error);
        // AGP 7 runs on JDK 11, but Flutter needs 17; Gradle 7.5 runs on up to 18.
        assert_eq!(get(&items, "JDK").needed, "17 to 18");
        assert_eq!(get(&items, "JDK").state, ReqState::Ok);
    }

    #[test]
    fn a_platform_with_a_minor_version_is_found() {
        assert_eq!((platform_package("36"), platform_package("37")), ("platforms/android-36".into(), "platforms/android-37.0".into()));
        let p = Project::new("minor", &[("android/app/build.gradle.kts", "compileSdk = 37\n")]);
        let m = Machine { sdk: Some(p.0.join("sdk")), gradle_home: p.0.join("gradle-home"), jdk: None };
        let platform = || get(&check(&p.android(), &numbers(), &m), "Android SDK Platform").clone();
        assert_eq!((platform().state, platform().package.as_deref()), (ReqState::Missing, Some("platforms/android-37.0")));
        std::fs::create_dir_all(p.0.join("sdk/platforms/android-37.1")).unwrap();
        assert_eq!(platform().state, ReqState::Ok);
    }

    #[test]
    fn without_an_android_sdk_every_sdk_row_points_to_its_page() {
        let p = Project::new("nosdk", &[("android/app/build.gradle.kts", "compileSdk = flutter.compileSdkVersion\nndkVersion = flutter.ndkVersion\n")]);
        let m = Machine { sdk: None, gradle_home: p.0.join("gradle-home"), jdk: None };
        let items = check(&p.android(), &numbers(), &m);
        for name in ["Android SDK", "Android SDK Platform", "Build-Tools", "NDK"] {
            let r = get(&items, name);
            assert_eq!((r.state, r.fix), (ReqState::Missing, Some(ReqFix::OpenAndroid)), "{name}");
            assert_eq!(r.package, None, "{name}");
        }
        // No default JDK: the Java page fixes it. No wrapper: unknown, not a crash.
        assert_eq!(get(&items, "JDK").fix, Some(ReqFix::OpenJava));
        assert_eq!(get(&items, "Gradle").state, ReqState::Unknown);
    }

    #[test]
    fn a_half_downloaded_gradle_is_not_counted() {
        let p = Project::new(
            "gradle-dl",
            &[
                ("android/app/build.gradle.kts", ""),
                ("android/gradle/wrapper/gradle-wrapper.properties", "distributionUrl=https\\://services.gradle.org/distributions/gradle-9.5.0-bin.zip\n"),
                // The wrapper writes the .ok file last: without it the download was interrupted.
                ("gradle-home/wrapper/dists/gradle-9.5.0-bin/abc123/gradle-9.5.0-bin.zip", "partial"),
            ],
        );
        let m = Machine { sdk: None, gradle_home: p.0.join("gradle-home"), jdk: Some(21) };
        assert_eq!(get(&check(&p.android(), &numbers(), &m), "Gradle").found, "Downloads on the first build");
        std::fs::write(p.0.join("gradle-home/wrapper/dists/gradle-9.5.0-bin/abc123/gradle-9.5.0-bin.zip.ok"), "").unwrap();
        assert_eq!(get(&check(&p.android(), &numbers(), &m), "Gradle").found, "Downloaded");
    }

    #[test]
    fn a_set_build_tools_version_is_checked_exactly() {
        let p = Project::new("bt", &[("android/app/build.gradle", "android {\n    compileSdkVersion 34\n    buildToolsVersion \"34.0.0\"\n}\n")]);
        let sdk = p.0.join("sdk");
        std::fs::create_dir_all(sdk.join("build-tools").join("34.0.1")).unwrap();
        let m = Machine { sdk: Some(sdk.clone()), gradle_home: p.0.join("gradle-home"), jdk: Some(17) };
        let bt = get(&check(&p.android(), &numbers(), &m), "Build-Tools").clone();
        assert_eq!((bt.state, bt.package.as_deref()), (ReqState::Missing, Some("build-tools/34.0.0")));
        std::fs::create_dir_all(sdk.join("build-tools").join("34.0.0")).unwrap();
        assert_eq!(get(&check(&p.android(), &numbers(), &m), "Build-Tools").state, ReqState::Ok);
    }

    #[test]
    fn a_project_without_android_has_no_rows() {
        let p = Project::new("noandroid", &[("pubspec.yaml", "name: x\n")]);
        let site = Site {
            id: "t".into(),
            name: "t".into(),
            domain: String::new(),
            root: p.0.to_string_lossy().into_owned(),
            runtime: Runtime::Flutter,
            version: Some("0.0.0".into()),
            port: 1,
            entry: String::new(),
            hosts_entry: false,
            processes: Vec::new(),
        };
        let r = requirements(&site);
        assert!(!r.android && r.items.is_empty());
        assert_eq!(r.flutter.as_deref(), Some("0.0.0"));
    }
}
