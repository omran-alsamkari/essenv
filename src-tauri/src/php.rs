//! PHP-specific features: php.ini editing and per-version options (CA certificate, ...).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::paths;
use crate::proc;
use crate::runtime::{self, Runtime};

fn php_dir(version: &str) -> PathBuf {
    paths::install_dir(Runtime::Php, version)
}

pub fn ini_path(version: &str) -> PathBuf {
    php_dir(version).join("php.ini")
}

// ------------------------------------------------------------------ php.ini

/// Set `key = value` in php.ini text. Replaces an existing (or commented-out `;key =`) line,
/// otherwise appends the setting under `[section]` (or at the end).
pub fn ini_set(text: &str, key: &str, value: &str, section: Option<&str>) -> String {
    let line_for = format!("{key} = {value}");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();

    let matches = |l: &str, allow_comment: bool| {
        let t = l.trim_start();
        let t = if allow_comment { t.trim_start_matches(';').trim_start() } else { t };
        t.strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with('='))
    };
    // Prefer an active line, then a commented-out one.
    if let Some(i) = lines.iter().position(|l| matches(l, false)).or_else(|| lines.iter().position(|l| matches(l, true))) {
        lines[i] = line_for;
    } else {
        let header = section.map(|s| format!("[{s}]"));
        match header.and_then(|h| lines.iter().position(|l| l.trim().eq_ignore_ascii_case(&h))) {
            Some(i) => lines.insert(i + 1, line_for),
            None => {
                if let Some(s) = section {
                    lines.push(String::new());
                    lines.push(format!("[{s}]"));
                }
                lines.push(line_for);
            }
        }
    }
    lines.join("\r\n") + "\r\n"
}

/// Value of an active `key = value` line, without quotes.
pub fn ini_get(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let rest = l.trim_start().strip_prefix(key)?.trim_start().strip_prefix('=')?;
        Some(rest.trim().trim_matches('"').to_string())
    })
}

/// The settings shown in the php.ini "Quick settings" form, with their php.ini section.
pub const QUICK_SETTINGS: &[(&str, &str)] = &[
    ("memory_limit", "PHP"),
    ("upload_max_filesize", "PHP"),
    ("post_max_size", "PHP"),
    ("max_execution_time", "PHP"),
    ("display_errors", "PHP"),
    ("error_reporting", "PHP"),
    ("date.timezone", "Date"),
];

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct IniSetting {
    pub key: String,
    /// `None` when the setting is not active in php.ini (PHP uses its built-in default).
    pub value: Option<String>,
}

pub fn quick_settings(version: &str) -> Result<Vec<IniSetting>> {
    let ini = read_ini(version)?;
    Ok(QUICK_SETTINGS
        .iter()
        .map(|(key, _)| IniSetting { key: key.to_string(), value: ini_get(&ini, key) })
        .collect())
}

/// Write the given quick settings. Values are validated so they cannot break the php.ini syntax.
pub fn set_quick_settings(version: &str, settings: &[IniSetting]) -> Result<()> {
    let mut ini = read_ini(version)?;
    for s in settings {
        let Some((_, section)) = QUICK_SETTINGS.iter().find(|(k, _)| *k == s.key) else {
            anyhow::bail!("'{}' is not a quick setting", s.key);
        };
        let Some(value) = s.value.as_deref().map(str::trim).filter(|v| !v.is_empty()) else { continue };
        if value.contains(['\r', '\n', '"', ';']) {
            anyhow::bail!("Invalid value for {}", s.key);
        }
        // error_reporting is an expression (E_ALL & ~E_DEPRECATED); time zones contain '/'.
        let needs_quotes = s.key == "date.timezone";
        let v = if needs_quotes { format!("\"{value}\"") } else { value.to_string() };
        ini = ini_set(&ini, &s.key, &v, Some(section));
    }
    write_ini(version, &ini)
}

pub fn read_ini_file(version: &str) -> Result<(String, String)> {
    Ok((ini_path(version).display().to_string(), read_ini(version)?))
}

pub fn write_ini_file(version: &str, text: &str) -> Result<()> {
    write_ini(version, text)
}

fn read_ini(version: &str) -> Result<String> {
    let path = ini_path(version);
    fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
}

fn write_ini(version: &str, text: &str) -> Result<()> {
    let path = ini_path(version);
    fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
}

// ------------------------------------------------------------------ CA certificate

fn cacert_path(version: &str) -> PathBuf {
    php_dir(version).join("extras").join("ssl").join("cacert.pem")
}

/// The certificate file exists and php.ini points curl / openssl at it.
fn certificate_installed(version: &str, ini: &str) -> bool {
    let cert = cacert_path(version);
    let points_here = |key: &str| ini_get(ini, key).is_some_and(|v| Path::new(&v) == cert);
    cert.is_file() && points_here("curl.cainfo") && points_here("openssl.cafile")
}

/// Download Mozilla's CA bundle (from curl.se) and point php.ini at it. Fixes
/// "SSL certificate problem: unable to get local issuer certificate" in curl / Composer.
pub fn install_certificate(version: &str) -> Result<()> {
    let pem = runtime::http()?
        .get("https://curl.se/ca/cacert.pem")
        .send()?
        .error_for_status()?
        .text()?;
    if !pem.contains("BEGIN CERTIFICATE") {
        anyhow::bail!("downloaded file is not a certificate bundle");
    }
    let path = cacert_path(version);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, pem)?;

    let quoted = format!("\"{}\"", path.display());
    let mut ini = read_ini(version)?;
    ini = ini_set(&ini, "curl.cainfo", &quoted, Some("curl"));
    ini = ini_set(&ini, "openssl.cafile", &quoted, Some("openssl"));
    write_ini(version, &ini)
}

// ------------------------------------------------------------------ Visual C++ runtime

/// Status of the Microsoft Visual C++ runtime that PHP on Windows needs.
#[derive(Debug, Serialize, Type)]
pub struct VcRuntime {
    /// Installed runtime version from the registry, e.g. "14.51.36247".
    pub installed: Option<String>,
    /// Installed PHP versions that cannot start because the runtime is missing or too old.
    pub broken: Vec<String>,
}

/// Windows exit codes of a process whose DLLs could not be loaded.
const STATUS_DLL_NOT_FOUND: u32 = 0xC000_0135;
const STATUS_ENTRYPOINT_NOT_FOUND: u32 = 0xC000_0139;

/// Did the process fail because of a missing / too old runtime DLL?
fn is_missing_runtime(exit_code: Option<i32>) -> bool {
    matches!(exit_code.map(|c| c as u32), Some(STATUS_DLL_NOT_FOUND | STATUS_ENTRYPOINT_NOT_FOUND))
}

fn installed_vc_runtime() -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\X64")
        .ok()?;
    let installed: u32 = key.get_value("Installed").ok()?;
    let version: String = key.get_value("Version").ok()?;
    (installed == 1).then(|| version.trim_start_matches('v').trim_end_matches(".00").to_string())
}

/// Try to start every installed PHP version (`php -v`) and report the ones blocked by the runtime.
pub fn vc_runtime() -> VcRuntime {
    vc_runtime_of(Runtime::Php)
}

/// The same for another tool built with Visual C++ (Apache: `httpd -v`).
pub fn vc_runtime_of(rt: Runtime) -> VcRuntime {
    let broken = runtime::installed_versions(rt)
        .into_iter()
        .filter(|v| {
            proc::command(runtime::exe_path(rt, v))
                .arg("-v")
                .output()
                .is_ok_and(|o| is_missing_runtime(o.status.code()))
        })
        .collect();
    VcRuntime { installed: installed_vc_runtime(), broken }
}

/// Download Microsoft's latest Visual C++ Redistributable (x64) and start its installer.
/// The installer asks for administrator rights itself.
pub fn install_vc_runtime() -> Result<()> {
    let bytes = runtime::http()?
        .get("https://aka.ms/vc14/vc_redist.x64.exe")
        .send()?
        .error_for_status()?
        .bytes()?;
    let path = paths::downloads_dir().join("vc_redist.x64.exe");
    fs::create_dir_all(paths::downloads_dir())?;
    fs::write(&path, &bytes)?;
    // Start-Process goes through ShellExecute, which shows the UAC prompt the installer needs.
    let status = proc::command("powershell")
        .args(["-NoProfile", "-Command", "Start-Process", "-FilePath"])
        .arg(crate::cmdline::powershell_quote(&path))
        .args(["-ArgumentList", "'/install','/passive','/norestart'", "-Wait"])
        .status()
        .context("failed to start the installer")?;
    if !status.success() {
        anyhow::bail!("The installer was cancelled or failed");
    }
    Ok(())
}

// ------------------------------------------------------------------ per-version options

/// State of the optional features of one installed PHP version.
#[derive(Debug, Serialize, Type)]
pub struct PhpOptions {
    pub version: String,
    pub certificate: bool,
    /// Xdebug is installed and enabled in php.ini.
    pub xdebug: bool,
    /// php.ini logs errors to Essenv's log file for this version.
    pub error_log: bool,
}

pub fn options(version: &str) -> PhpOptions {
    let ini = read_ini(version).unwrap_or_default();
    let xdebug_dll = php_dir(version).join("ext").join("php_xdebug.dll").is_file();
    PhpOptions {
        version: version.to_string(),
        certificate: certificate_installed(version, &ini),
        xdebug: xdebug_dll && crate::php_ext::active_in_ini(&ini).iter().any(|e| e == "xdebug"),
        error_log: error_log_enabled(version, &ini),
    }
}

// ------------------------------------------------------------------ error log

fn error_log_path(version: &str) -> PathBuf {
    php_dir(version).join("logs").join("php_errors.log")
}

fn error_log_enabled(version: &str, ini: &str) -> bool {
    let on = ini_get(ini, "log_errors").is_some_and(|v| v.eq_ignore_ascii_case("on") || v == "1");
    on && ini_get(ini, "error_log").is_some_and(|v| Path::new(&v) == error_log_path(version))
}

/// Log PHP errors to `<php>\logs\php_errors.log`.
pub fn enable_error_log(version: &str) -> Result<()> {
    let path = error_log_path(version);
    fs::create_dir_all(path.parent().unwrap())?;
    let mut ini = read_ini(version)?;
    ini = ini_set(&ini, "log_errors", "On", Some("PHP"));
    ini = ini_set(&ini, "error_log", &format!("\"{}\"", path.display()), Some("PHP"));
    write_ini(version, &ini)
}

/// The last `max` lines of the error log (empty if nothing was logged yet).
pub fn read_error_log(version: &str, max: usize) -> Vec<String> {
    let text = fs::read(error_log_path(version)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(max)..].iter().map(|l| l.to_string()).collect()
}

pub fn clear_error_log(version: &str) -> Result<()> {
    let path = error_log_path(version);
    if path.exists() {
        fs::write(&path, "")?;
    }
    Ok(())
}

// ------------------------------------------------------------------ Xdebug

/// Settings written when Xdebug is turned on. `trigger`: debugging starts only when the IDE /
/// browser extension asks for it (XDEBUG_TRIGGER), so normal requests stay fast.
const XDEBUG_SETTINGS: &[(&str, &str)] = &[
    ("xdebug.mode", "debug"),
    ("xdebug.start_with_request", "trigger"),
    ("xdebug.client_port", "9003"),
];

/// Turn Xdebug on (downloading it the first time) or off. Returns PHP's startup warning, if any.
pub fn set_xdebug(version: &str, on: bool) -> Result<Option<String>> {
    let dll = php_dir(version).join("ext").join("php_xdebug.dll");
    if on && !dll.is_file() {
        crate::php_ext::install(version, "xdebug")?; // also enables zend_extension=xdebug
    }
    let mut ini = read_ini(version)?;
    ini = crate::php_ext::set_enabled(&ini, "xdebug", on, crate::php_ext::by_file_name(version));
    if on {
        for (key, value) in XDEBUG_SETTINGS {
            ini = ini_set(&ini, key, value, Some("xdebug"));
        }
    }
    write_ini(version, &ini)?;
    Ok(crate::php_ext::startup_warning(version))
}

pub fn all_options() -> Vec<PhpOptions> {
    runtime::installed_versions(Runtime::Php).iter().map(|v| options(v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[PHP]\r\nmemory_limit = 128M\r\n\r\n[curl]\r\n;curl.cainfo =\r\n\r\n[openssl]\r\n;openssl.cafile=\r\n";

    #[test]
    fn set_replaces_commented_line() {
        let out = ini_set(INI, "curl.cainfo", "\"C:\\x\\cacert.pem\"", Some("curl"));
        assert!(out.contains("[curl]\r\ncurl.cainfo = \"C:\\x\\cacert.pem\"\r\n"), "{out}");
        assert_eq!(ini_get(&out, "curl.cainfo").as_deref(), Some("C:\\x\\cacert.pem"));
    }

    #[test]
    fn set_prefers_active_line() {
        let text = ";memory_limit = 1G\r\nmemory_limit = 128M\r\n";
        let out = ini_set(text, "memory_limit", "512M", None);
        assert_eq!(out, ";memory_limit = 1G\r\nmemory_limit = 512M\r\n");
    }

    #[test]
    fn set_appends_under_section_or_at_end() {
        let out = ini_set(INI, "xdebug.mode", "debug", Some("curl"));
        assert!(out.contains("[curl]\r\nxdebug.mode = debug\r\n"), "{out}");
        let out = ini_set("[PHP]\r\n", "zend_extension", "xdebug", Some("xdebug"));
        assert!(out.ends_with("[xdebug]\r\nzend_extension = xdebug\r\n"), "{out}");
    }

    #[test]
    fn missing_runtime_exit_codes() {
        assert!(is_missing_runtime(Some(0xC000_0135_u32 as i32)));
        assert!(is_missing_runtime(Some(0xC000_0139_u32 as i32)));
        assert!(!is_missing_runtime(Some(0)));
        assert!(!is_missing_runtime(Some(1)));
        assert!(!is_missing_runtime(None));
    }

    #[test]
    fn get_ignores_comments_and_similar_keys() {
        assert_eq!(ini_get(INI, "curl.cainfo"), None);
        assert_eq!(ini_get("memory_limit_x = 1\r\nmemory_limit=2", "memory_limit").as_deref(), Some("2"));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore = "network; creates and removes a fake PHP version folder"]
    fn certificate_roundtrip() {
        let v = "0.0.0-test";
        let dir = php_dir(v);
        fs::create_dir_all(&dir).unwrap();
        fs::write(ini_path(v), "[PHP]\r\n\r\n[curl]\r\n;curl.cainfo =\r\n\r\n[openssl]\r\n;openssl.cafile=\r\n").unwrap();
        let before = options(v).certificate;
        let result = install_certificate(v);
        let after = options(v).certificate;
        let ini = fs::read_to_string(ini_path(v)).unwrap();
        let size = fs::metadata(cacert_path(v)).map(|m| m.len()).unwrap_or(0);
        fs::remove_dir_all(&dir).unwrap();
        result.unwrap();
        println!("cacert.pem {size} bytes\n{ini}");
        assert!(!before && after);
    }
}

#[cfg(test)]
mod vc_live {
    #[test]
    #[ignore = "reads the registry and starts installed PHP versions"]
    fn vc_runtime_status() {
        println!("{:?}", super::vc_runtime());
    }
}

#[cfg(test)]
mod quick_live {
    use super::*;

    #[test]
    #[ignore = "creates and removes a fake PHP version folder"]
    fn quick_settings_roundtrip() {
        let v = "0.0.0-quick";
        fs::create_dir_all(php_dir(v)).unwrap();
        fs::write(ini_path(v), "[PHP]\r\nmemory_limit = 128M\r\n\r\n[Date]\r\n;date.timezone =\r\n").unwrap();
        let set = |k: &str, val: &str| IniSetting { key: k.into(), value: Some(val.into()) };
        let ok = set_quick_settings(v, &[set("memory_limit", "512M"), set("date.timezone", "Asia/Riyadh")]);
        let bad = set_quick_settings(v, &[set("memory_limit", "1G; extension=evil")]);
        let not_quick = set_quick_settings(v, &[set("extension", "evil")]);
        let read = quick_settings(v);
        let text = fs::read_to_string(ini_path(v)).unwrap();
        fs::remove_dir_all(php_dir(v)).unwrap();
        ok.unwrap();
        assert!(bad.is_err() && not_quick.is_err());
        let read = read.unwrap();
        let get = |k: &str| read.iter().find(|s| s.key == k).and_then(|s| s.value.clone());
        assert_eq!(get("memory_limit").as_deref(), Some("512M"));
        assert_eq!(get("date.timezone").as_deref(), Some("Asia/Riyadh"));
        assert_eq!(get("post_max_size"), None);
        assert!(text.contains("[Date]\r\ndate.timezone = \"Asia/Riyadh\"\r\n"), "{text}");
    }
}
