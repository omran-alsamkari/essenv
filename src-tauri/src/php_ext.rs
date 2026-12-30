//! PHP extensions of one installed version: built in, installed (active / inactive), enable / disable.

use std::collections::BTreeMap;
use std::fs;

use anyhow::{Result, bail};
use serde::Serialize;
use specta::Type;

use crate::paths;
use crate::php;
use crate::proc;
use crate::runtime::{self, Runtime};

/// Extensions loaded with `zend_extension=` instead of `extension=`.
const ZEND_EXTENSIONS: &[&str] = &["opcache", "xdebug"];
/// DLLs in `ext\` that are only for PHP's own test suite.
const HIDDEN: &[&str] = &["dl_test", "zend_test"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ExtensionState {
    /// Loaded: compiled in, or enabled in php.ini.
    Active,
    /// The DLL is installed but php.ini does not load it.
    Inactive,
    /// Not installed; may be downloadable (see `available`).
    NotInstalled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ExtensionKind {
    /// Compiled into php.exe: always on.
    BuiltIn,
    /// A DLL that ships with PHP in `ext\`.
    Bundled,
    /// Downloaded by Essenv (from PECL's Windows builds).
    Downloaded,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct PhpExtension {
    pub name: String,
    pub state: ExtensionState,
    pub kind: ExtensionKind,
    /// Version of a downloaded extension.
    pub version: Option<String>,
}

/// An extension that can be downloaded for a PHP version.
#[derive(Debug, Clone, Serialize, Type)]
pub struct AvailableExtension {
    pub name: String,
    /// Newest stable release with a Windows build for this PHP line; `None` if there is none.
    pub version: Option<String>,
    /// Why PECL could not be asked (offline, ...): then a missing `version` says nothing.
    pub error: Option<String>,
}

/// Popular PECL extensions offered for download.
pub const DOWNLOADABLE: &[&str] = &[
    "apcu", "ds", "igbinary", "imagick", "memcached", "mongodb", "msgpack", "pcov", "pdo_sqlsrv",
    "redis", "sqlsrv", "ssh2", "xdebug", "yaml", "zstd",
];

const PECL: &str = "https://downloads.php.net/~windows/pecl/releases";

/// What Essenv downloaded into a PHP version: extension name -> version.
fn manifest_path(version: &str) -> std::path::PathBuf {
    paths::install_dir(Runtime::Php, version).join("ext").join("rustenv-extensions.json")
}

fn read_manifest(version: &str) -> BTreeMap<String, String> {
    fs::read_to_string(manifest_path(version)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write_manifest(version: &str, m: &BTreeMap<String, String>) -> Result<()> {
    fs::write(manifest_path(version), serde_json::to_string_pretty(m)?)?;
    Ok(())
}

/// "8.4.28" -> "8.4"
fn php_line(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// Folder names that look like `6.3.0/` in a directory listing.
fn listed_dirs(html: &str) -> Vec<String> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|p| p.split('"').next())
        .filter_map(|h| h.strip_suffix('/'))
        .filter(|h| !h.is_empty() && h.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

/// Zip file for `ext` `ext_version` built for PHP `line` (NTS, x64), if the listing has one.
fn find_build(html: &str, ext: &str, ext_version: &str, line: &str) -> Option<String> {
    let prefix = format!("php_{ext}-{ext_version}-{line}-nts-");
    html.split("href=\"")
        .skip(1)
        .filter_map(|p| p.split('"').next())
        .map(|h| h.rsplit('/').next().unwrap_or(h))
        .find(|f| {
            f.to_ascii_lowercase().starts_with(&prefix.to_ascii_lowercase())
                && f.to_ascii_lowercase().ends_with("-x64.zip")
        })
        .map(str::to_string)
}

/// Newest stable `(version, zip url)` of `ext` with a Windows build for `php_version`.
fn latest_build(client: &reqwest::blocking::Client, ext: &str, php_version: &str) -> Result<Option<(String, String)>> {
    let line = php_line(php_version);
    let html = client.get(format!("{PECL}/{ext}/")).send()?.error_for_status()?.text()?;
    let mut versions: Vec<String> = listed_dirs(&html)
        .into_iter()
        .filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.')) // stable only
        .collect();
    versions.sort_by_key(|v| std::cmp::Reverse(runtime::version_key(v)));
    // Older releases rarely gain builds for new PHP lines, so a few tries are enough.
    for v in versions.into_iter().take(4) {
        let listing = client.get(format!("{PECL}/{ext}/{v}/")).send()?.error_for_status()?.text()?;
        if let Some(file) = find_build(&listing, ext, &v, &line) {
            return Ok(Some((v.clone(), format!("{PECL}/{ext}/{v}/{file}"))));
        }
    }
    Ok(None)
}

fn availability(ext: &str, build: Result<Option<(String, String)>>) -> AvailableExtension {
    let (version, error) = match build {
        Ok(found) => (found.map(|(v, _)| v), None),
        // PECL has no folder for it: no build, not a failure.
        Err(e) if e.downcast_ref::<reqwest::Error>().and_then(|e| e.status()) == Some(reqwest::StatusCode::NOT_FOUND) => (None, None),
        Err(e) => (None, Some(format!("{e:#}"))),
    };
    AvailableExtension { name: ext.to_string(), version, error }
}

/// Which popular extensions can be downloaded for this PHP version (asks PECL, in parallel).
pub fn available(php_version: &str) -> Result<Vec<AvailableExtension>> {
    let client = runtime::http()?;
    let results: Vec<AvailableExtension> = std::thread::scope(|s| {
        let handles: Vec<_> = DOWNLOADABLE
            .iter()
            .map(|&ext| {
                let client = &client;
                s.spawn(move || availability(ext, latest_build(client, ext, php_version)))
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    Ok(results)
}

/// Download `ext` for a PHP version, put its DLLs in place and enable it.
/// Returns PHP's startup warning if it no longer starts cleanly.
pub fn install(php_version: &str, ext: &str) -> Result<Option<String>> {
    if !DOWNLOADABLE.contains(&ext) {
        bail!("{ext} is not a downloadable extension");
    }
    let client = runtime::http()?;
    let Some((ext_version, url)) = latest_build(&client, ext, php_version)? else {
        bail!("No Windows build of {ext} for PHP {}", php_line(php_version));
    };
    let bytes = client.get(&url).send()?.error_for_status()?.bytes()?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;

    let php_dir = paths::install_dir(Runtime::Php, php_version);
    let main_dll = format!("php_{ext}.dll");
    let mut found = false;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let Some(name) = file.enclosed_name().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".dll") {
            continue; // licences, debug symbols, config files
        }
        // The extension goes in ext\; libraries it needs go next to php.exe, where Windows finds them.
        let target = if name.eq_ignore_ascii_case(&main_dll) {
            found = true;
            php_dir.join("ext").join(&main_dll)
        } else {
            php_dir.join(&name)
        };
        let mut out = fs::File::create(&target)?;
        std::io::copy(&mut file, &mut out)?;
    }
    if !found {
        bail!("{main_dll} was not in the download");
    }
    let mut manifest = read_manifest(php_version);
    manifest.insert(ext.to_string(), ext_version);
    write_manifest(php_version, &manifest)?;

    let ini_path = php::ini_path(php_version);
    let ini = fs::read_to_string(&ini_path)?;
    fs::write(&ini_path, set_enabled(&ini, ext, true, by_file_name(php_version)))?;
    Ok(startup_warning(php_version))
}

/// Remove a downloaded extension (its php.ini line and DLL). Helper DLLs next to php.exe stay,
/// since other extensions may share them.
pub fn uninstall(php_version: &str, ext: &str) -> Result<()> {
    let mut manifest = read_manifest(php_version);
    if manifest.remove(ext).is_none() {
        bail!("{ext} was not downloaded by Essenv");
    }
    let ini_path = php::ini_path(php_version);
    let ini = fs::read_to_string(&ini_path)?;
    fs::write(&ini_path, set_enabled(&ini, ext, false, by_file_name(php_version)))?;
    let dll = paths::install_dir(Runtime::Php, php_version).join("ext").join(format!("php_{ext}.dll"));
    if dll.exists() {
        fs::remove_file(&dll)?;
    }
    write_manifest(php_version, &manifest)
}

/// Name in an `extension=` value: `php_gd.dll`, `gd`, `"ext\php_gd.dll"` -> `gd`.
fn ext_name(value: &str) -> String {
    let v = value.split(';').next().unwrap_or("").trim().trim_matches('"');
    let file = v.rsplit(['\\', '/']).next().unwrap_or(v);
    let file = file.strip_suffix(".dll").unwrap_or(file);
    file.strip_prefix("php_").unwrap_or(file).to_ascii_lowercase()
}

/// `(commented, directive, name)` for a line that loads an extension.
fn parse_line(line: &str) -> Option<(bool, &'static str, String)> {
    let t = line.trim_start();
    let (commented, t) = match t.strip_prefix(';') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, t),
    };
    for directive in ["zend_extension", "extension"] {
        if let Some(rest) = t.strip_prefix(directive) {
            if let Some(value) = rest.trim_start().strip_prefix('=') {
                let name = ext_name(value);
                if !name.is_empty() && !name.contains(char::is_whitespace) {
                    return Some((commented, directive, name));
                }
            }
        }
    }
    None
}

/// PHP before 7.2 only finds an extension by its file name (`extension=php_curl.dll`).
pub fn by_file_name(php_version: &str) -> bool {
    runtime::version_key(php_version) < runtime::version_key("7.2")
}

/// Extensions php.ini loads.
pub fn active_in_ini(ini: &str) -> Vec<String> {
    ini.lines().filter_map(parse_line).filter(|(c, _, _)| !c).map(|(_, _, n)| n).collect()
}

/// Enable or disable `name` in php.ini text. Enabling uncomments its line if there is one,
/// otherwise adds a line after the last extension line.
/// `by_file`: written as its file name (`by_file_name`).
pub fn set_enabled(ini: &str, name: &str, enabled: bool, by_file: bool) -> String {
    let directive = if ZEND_EXTENSIONS.contains(&name) { "zend_extension" } else { "extension" };
    let value = if by_file { format!("php_{name}.dll") } else { name.to_string() };
    let mut lines: Vec<String> = ini.lines().map(str::to_string).collect();
    let mut found = false;
    for line in lines.iter_mut() {
        let Some((commented, _, n)) = parse_line(line) else { continue };
        if n != name {
            continue;
        }
        if enabled && commented && !found {
            *line = format!("{directive}={value}");
            found = true;
        } else if enabled && !commented {
            found = true;
        } else if !enabled && !commented {
            *line = format!(";{}", line.trim_start());
        }
    }
    if enabled && !found {
        let at = lines.iter().rposition(|l| parse_line(l).is_some()).map(|i| i + 1).unwrap_or(lines.len());
        lines.insert(at, format!("{directive}={value}"));
    }
    lines.join("\r\n") + "\r\n"
}

/// Modules compiled into php.exe (`php -n -m`: no php.ini, so only built-in ones).
fn built_in(version: &str) -> Vec<String> {
    let Ok(out) = proc::command(runtime::exe_path(Runtime::Php, version))
        .args(["-n", "-m"])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .take_while(|l| *l != "[Zend Modules]")
        .filter(|l| !l.is_empty() && !l.starts_with('['))
        .map(str::to_ascii_lowercase)
        .collect()
}

/// DLL extensions in `ext\`.
fn installed_dlls(version: &str) -> Vec<String> {
    let dir = paths::install_dir(Runtime::Php, version).join("ext");
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let f = e.file_name().into_string().ok()?;
            let name = f.strip_prefix("php_")?.strip_suffix(".dll")?.to_ascii_lowercase();
            (!HIDDEN.contains(&name.as_str())).then_some(name)
        })
        .collect()
}

pub fn list(version: &str) -> Result<Vec<PhpExtension>> {
    let ini = fs::read_to_string(php::ini_path(version)).unwrap_or_default();
    let active = active_in_ini(&ini);
    let downloaded = read_manifest(version);
    let mut out: BTreeMap<String, PhpExtension> = BTreeMap::new();
    for name in built_in(version) {
        out.insert(
            name.clone(),
            PhpExtension { name, state: ExtensionState::Active, kind: ExtensionKind::BuiltIn, version: None },
        );
    }
    for name in installed_dlls(version) {
        let state = if active.contains(&name) { ExtensionState::Active } else { ExtensionState::Inactive };
        let (kind, ext_version) = match downloaded.get(&name) {
            Some(v) => (ExtensionKind::Downloaded, Some(v.clone())),
            None => (ExtensionKind::Bundled, None),
        };
        out.entry(name.clone()).or_insert(PhpExtension { name, state, kind, version: ext_version });
    }
    // Popular downloadable ones that are not installed yet.
    for &name in DOWNLOADABLE {
        out.entry(name.to_string()).or_insert(PhpExtension {
            name: name.to_string(),
            state: ExtensionState::NotInstalled,
            kind: ExtensionKind::Downloaded,
            version: None,
        });
    }
    Ok(out.into_values().collect())
}

/// Enable / disable an installed extension. Returns PHP's startup warning if it no longer starts cleanly.
pub fn toggle(version: &str, name: &str, enabled: bool) -> Result<Option<String>> {
    if !installed_dlls(version).iter().any(|n| n == name) {
        bail!("{name} is not installed for PHP {version}");
    }
    let path = php::ini_path(version);
    let ini = fs::read_to_string(&path)?;
    fs::write(&path, set_enabled(&ini, name, enabled, by_file_name(version)))?;
    Ok(startup_warning(version))
}

/// First "PHP Startup" warning printed by `php -m`, e.g. a DLL that failed to load.
pub fn startup_warning(version: &str) -> Option<String> {
    let out = proc::command(runtime::exe_path(Runtime::Php, version))
        .arg("-m")
        .output()
        .ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    text.lines().find(|l| l.contains("PHP Startup") || l.contains("Warning:")).map(|l| l.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_check_is_not_a_missing_build() {
        let ok = availability("redis", Ok(Some(("6.2.0".into(), "https://x/y.zip".into()))));
        assert_eq!((ok.version.as_deref(), ok.error), (Some("6.2.0"), None));
        let none = availability("redis", Ok(None));
        assert_eq!((none.version, none.error), (None, None));
        // Nothing listens there: like being offline.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let offline = crate::runtime::local_http().build().unwrap().get(format!("http://127.0.0.1:{port}/")).send().unwrap_err();
        let failed = availability("redis", Err(offline.into()));
        assert!(failed.version.is_none() && failed.error.is_some());
    }

    const INI: &str = "[PHP]\r\n;extension=bz2\r\nextension=curl\r\n;extension=exif      ; Must be after mbstring\r\nextension=php_gd.dll\r\n;zend_extension=opcache\r\n\r\n[CLI Server]\r\n";

    #[test]
    fn parses_names() {
        assert_eq!(ext_name("php_gd.dll"), "gd");
        assert_eq!(ext_name("\"C:\\php\\ext\\php_xdebug.dll\""), "xdebug");
        assert_eq!(ext_name("exif      ; Must be after mbstring"), "exif");
        assert_eq!(active_in_ini(INI), vec!["curl", "gd"]);
    }

    #[test]
    fn enable_uncomments_existing_line() {
        let out = set_enabled(INI, "exif", true, false);
        assert!(out.contains("\r\nextension=exif\r\n"), "{out}");
        assert!(active_in_ini(&out).contains(&"exif".to_string()));
        let out = set_enabled(INI, "opcache", true, false);
        assert!(out.contains("\r\nzend_extension=opcache\r\n"), "{out}");
    }

    #[test]
    fn an_old_php_gets_file_names() {
        assert!(by_file_name("7.1.33") && by_file_name("5.6.40") && !by_file_name("7.2.0") && !by_file_name("8.4.1"));
        let out = set_enabled(";extension=php_curl.dll\r\n", "curl", true, true);
        assert_eq!(out, "extension=php_curl.dll\r\n");
        assert!(set_enabled(&out, "opcache", true, true).contains("zend_extension=php_opcache.dll\r\n"));
    }

    #[test]
    fn enable_adds_line_after_last_extension() {
        let out = set_enabled(INI, "sodium", true, false);
        assert!(out.contains(";zend_extension=opcache\r\nextension=sodium\r\n"), "{out}");
    }

    #[test]
    fn finds_pecl_build_for_php_line() {
        let html = r#"<a href="php_redis-6.3.0-8.3-nts-vs16-x64.zip">x</a><a href="/~windows/pecl/releases/redis/6.3.0/php_redis-6.3.0-8.4-nts-vs17-x64.zip">y</a><a href="php_redis-6.3.0-8.4-ts-vs17-x64.zip">z</a>"#;
        assert_eq!(find_build(html, "redis", "6.3.0", "8.4").as_deref(), Some("php_redis-6.3.0-8.4-nts-vs17-x64.zip"));
        assert_eq!(find_build(html, "redis", "6.3.0", "8.6"), None);
        assert_eq!(listed_dirs(r#"<a href="../">..</a><a href="6.3.0/">6.3.0/</a><a href="6.4.0RC1/">x</a>"#), vec!["6.3.0", "6.4.0RC1"]);
        assert_eq!(php_line("8.4.28"), "8.4");
    }

    #[test]
    fn disable_comments_out_and_is_idempotent() {
        let out = set_enabled(INI, "gd", false, false);
        assert!(out.contains("\r\n;extension=php_gd.dll\r\n"), "{out}");
        assert!(!active_in_ini(&out).contains(&"gd".to_string()));
        assert_eq!(set_enabled(&out, "gd", false, false), out);
        assert_eq!(set_enabled(INI, "curl", true, false), INI);
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore = "reads the installed PHP; read-only"]
    fn list_installed() {
        let v = crate::runtime::installed_versions(crate::runtime::Runtime::Php).into_iter().next().unwrap();
        for e in super::list(&v).unwrap() {
            print!("{}:{:?}/{:?}  ", e.name, e.state, e.kind);
        }
        println!();
    }
}

#[cfg(test)]
mod download_live {
    #[test]
    #[ignore = "network; installs and removes apcu in the installed PHP"]
    fn available_install_uninstall() {
        let v = crate::runtime::installed_versions(crate::runtime::Runtime::Php).into_iter().next().unwrap();
        let t = std::time::Instant::now();
        let avail = super::available(&v).unwrap();
        println!("available in {:?}:", t.elapsed());
        for a in &avail {
            print!("{}={:?}  ", a.name, a.version);
        }
        println!();
        let warning = super::install(&v, "apcu").unwrap();
        let state = super::list(&v).unwrap().into_iter().find(|e| e.name == "apcu").unwrap();
        let modules = crate::proc::command(crate::runtime::exe_path(crate::runtime::Runtime::Php, &v)).arg("-m").output().unwrap();
        let loaded = String::from_utf8_lossy(&modules.stdout).lines().any(|l| l.trim() == "apcu");
        super::uninstall(&v, "apcu").unwrap();
        let after = super::list(&v).unwrap().into_iter().find(|e| e.name == "apcu").unwrap();
        println!("installed: {state:?} warning={warning:?} loaded={loaded}\nafter uninstall: {after:?}");
        assert!(loaded && warning.is_none());
        assert_eq!(after.state, super::ExtensionState::NotInstalled);
    }
}
