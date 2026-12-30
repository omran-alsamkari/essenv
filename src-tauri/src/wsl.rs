//! WSL itself: whether it is installed, its distributions (from the Lxss registry key, the same
//! in every Windows language), starting / stopping / removing them, and `%USERPROFILE%\.wslconfig`.
//! Essenv never uninstalls WSL (Windows owns it) and removes only distributions the user picks;
//! distributions other apps made (Docker Desktop, ...) cannot be removed here.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::proc;

const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
/// Distributions Essenv creates start with this (plan 11.8: Essenv-OpenLiteSpeed).
pub const ESSENV_PREFIX: &str = "Essenv-";
/// Distributions other apps made and manage themselves.
const APP_DISTROS: [(&str, &str); 3] = [("docker-desktop", "Docker Desktop"), ("rancher-desktop", "Rancher Desktop"), ("podman-", "Podman")];

/// `wsl.exe` with UTF-8 output (it writes UTF-16 otherwise) and no console window.
pub fn wsl() -> Command {
    let mut c = proc::command("wsl.exe");
    c.env("WSL_UTF8", "1");
    c
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct WslStatus {
    pub installed: bool,
    /// The lines of `wsl --version` (WSL, kernel, WSLg, ... versions), as (name, value).
    pub versions: Vec<(String, String)>,
    /// The WSL version new distributions get (1 or 2).
    pub default_version: u32,
}

pub fn status() -> WslStatus {
    let out = wsl().arg("--version").stdin(Stdio::null()).output();
    let installed = out.as_ref().is_ok_and(|o| o.status.success());
    let versions = match &out {
        Ok(o) if installed => parse_versions(&decode(&o.stdout)),
        _ => Vec::new(),
    };
    let default_version = lxss().and_then(|k| k.get_value::<u32, _>("DefaultVersion").ok()).unwrap_or(2);
    WslStatus { installed, versions, default_version }
}

/// wsl.exe honours WSL_UTF8 only in newer builds; older ones write UTF-16LE.
fn decode(bytes: &[u8]) -> String {
    let bom = bytes.starts_with(&[0xFF, 0xFE]);
    if bom || (bytes.len() >= 2 && bytes.iter().skip(1).step_by(2).take(16).all(|b| *b == 0)) {
        let bytes = if bom { &bytes[2..] } else { bytes };
        let wide: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&wide)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
    .replace('\u{feff}', "")
}

/// `Name: value` lines.
fn parse_versions(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum DistroOwner {
    /// Yours (installed from the Store, imported, ...): Essenv can remove it after you type its name.
    User,
    /// Made by Essenv (OpenLiteSpeed).
    Essenv,
    /// Made and managed by another app: Essenv does not remove it.
    App,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Distro {
    pub name: String,
    pub running: bool,
    /// WSL 1 or 2.
    pub version: u32,
    pub default: bool,
    /// Size of its virtual disk (WSL 2), in bytes.
    pub disk_bytes: Option<f64>,
    pub folder: String,
    pub owner: DistroOwner,
    /// The app that made it, for `DistroOwner::App`.
    pub app: Option<String>,
    /// Started by Essenv and kept running while Essenv is open.
    pub held: bool,
}

fn lxss() -> Option<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(LXSS).ok()
}

/// Who made a distribution, from its name.
pub fn owner_of(name: &str) -> (DistroOwner, Option<String>) {
    let lower = name.to_ascii_lowercase();
    if let Some((_, app)) = APP_DISTROS.iter().find(|(prefix, _)| lower.starts_with(prefix)) {
        return (DistroOwner::App, Some(app.to_string()));
    }
    if name.starts_with(ESSENV_PREFIX) {
        return (DistroOwner::Essenv, None);
    }
    (DistroOwner::User, None)
}

/// Every registered distribution, the default one first.
pub fn distros() -> Vec<Distro> {
    let Some(root) = lxss() else { return Vec::new() };
    let default: String = root.get_value("DefaultDistribution").unwrap_or_default();
    let running = running_names();
    let held: Vec<String> = holders().lock().unwrap().keys().cloned().collect();
    let mut list: Vec<Distro> = root
        .enum_keys()
        .flatten()
        .filter_map(|guid| {
            let k = root.open_subkey(&guid).ok()?;
            let name: String = k.get_value("DistributionName").ok()?;
            let folder = k.get_value::<String, _>("BasePath").unwrap_or_default().trim_start_matches(r"\\?\").to_string();
            let vhd: String = k.get_value("VhdFileName").unwrap_or_else(|_| "ext4.vhdx".into());
            let version = k.get_value::<u32, _>("Version").unwrap_or(2);
            let disk_bytes = (version == 2).then(|| std::fs::metadata(PathBuf::from(&folder).join(&vhd)).ok()).flatten().map(|m| m.len() as f64);
            let (owner, app) = owner_of(&name);
            Some(Distro {
                running: running.iter().any(|r| r.eq_ignore_ascii_case(&name)),
                held: held.iter().any(|h| h == &name),
                default: guid.eq_ignore_ascii_case(&default),
                name,
                version,
                disk_bytes,
                folder,
                owner,
                app,
            })
        })
        .collect();
    list.sort_by(|a, b| b.default.cmp(&a.default).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    list
}

/// Whether a distribution with this exact name is registered (registry only, no wsl.exe).
pub fn registered(name: &str) -> bool {
    let Some(root) = lxss() else { return false };
    root.enum_keys().flatten().any(|guid| root.open_subkey(&guid).ok().and_then(|k| k.get_value::<String, _>("DistributionName").ok()).is_some_and(|n| n == name))
}

/// Names of the running distributions (`wsl -l --running -q`; it fails when none runs).
fn running_names() -> Vec<String> {
    match wsl().args(["--list", "--running", "--quiet"]).stdin(Stdio::null()).output() {
        Ok(o) if o.status.success() => decode(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// Whether this distribution runs now (spawns wsl.exe: check `registered` first).
pub fn is_running(name: &str) -> bool {
    running_names().iter().any(|n| n == name)
}

/// A registered distribution by its exact name (every name from the UI goes through this).
pub fn find(name: &str) -> Result<Distro> {
    distros().into_iter().find(|d| d.name == name).with_context(|| format!("There is no WSL distribution named {name}"))
}

/// The `wsl.exe` processes that keep distributions Essenv started running (WSL stops an idle one
/// after a few seconds). They are in the kill-on-close job, so they end with Essenv.
fn holders() -> &'static Mutex<HashMap<String, Child>> {
    static H: OnceLock<Mutex<HashMap<String, Child>>> = OnceLock::new();
    H.get_or_init(Default::default)
}

pub fn start(name: &str) -> Result<()> {
    let d = find(name)?;
    let mut holders = holders().lock().unwrap();
    if let Some(child) = holders.get_mut(&d.name) {
        if child.try_wait().ok().flatten().is_none() {
            return Ok(());
        }
    }
    let child = wsl()
        .args(["--distribution", &d.name, "--exec", "sh", "-c", "while :; do sleep 3600; done"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("starting wsl.exe")?;
    if let Some(job) = crate::servers::job::servers() {
        job.add(&child);
    }
    holders.insert(d.name.clone(), child);
    drop(holders);
    // It is running once it answers.
    for _ in 0..40 {
        if running_names().iter().any(|r| r == &d.name) {
            tracing::info!("started WSL distribution {}", d.name);
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    stop_holder(&d.name);
    bail!("{} did not start", d.name)
}

fn stop_holder(name: &str) {
    if let Some(mut child) = holders().lock().unwrap().remove(name) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub fn stop(name: &str) -> Result<()> {
    let d = find(name)?;
    stop_holder(&d.name);
    run(&["--terminate", &d.name])?;
    tracing::info!("stopped WSL distribution {}", d.name);
    Ok(())
}

pub fn set_default(name: &str) -> Result<()> {
    let d = find(name)?;
    run(&["--set-default", &d.name])?;
    tracing::info!("WSL default distribution is now {}", d.name);
    Ok(())
}

/// Delete a distribution and everything inside it. `typed` must be its name (typed by the user).
pub fn remove(name: &str, typed: &str) -> Result<()> {
    let d = find(name)?;
    if let Some(app) = &d.app {
        bail!("{} belongs to {app}: remove it there", d.name);
    }
    if typed != d.name {
        bail!("Type the name {} to remove it", d.name);
    }
    stop_holder(&d.name);
    run(&["--unregister", &d.name])?;
    tracing::info!("removed WSL distribution {}", d.name);
    Ok(())
}

/// Stop every distribution and the WSL virtual machine.
pub fn shutdown() -> Result<()> {
    let names: Vec<String> = holders().lock().unwrap().keys().cloned().collect();
    for n in names {
        stop_holder(&n);
    }
    run(&["--shutdown"])?;
    tracing::info!("shut down WSL");
    Ok(())
}

/// A shell in the distribution, in its own console window, starting in the home folder.
pub fn open_terminal(name: &str) -> Result<()> {
    let d = find(name)?;
    proc::in_terminal(proc::command("wsl.exe").args(["--distribution", &d.name, "--cd", "~"])).spawn().context("starting wsl.exe")?;
    Ok(())
}

/// The distribution's files in Explorer (`\\wsl$\<name>`; Explorer starts it if needed).
pub fn open_files(name: &str) -> Result<()> {
    let d = find(name)?;
    proc::visible("explorer.exe").arg(format!(r"\\wsl$\{}", d.name)).spawn().context("starting Explorer")?;
    Ok(())
}

fn run(args: &[&str]) -> Result<()> {
    let out = wsl().args(args).stdin(Stdio::null()).output().context("running wsl.exe")?;
    if !out.status.success() {
        let text = decode(&out.stdout) + &decode(&out.stderr);
        bail!("wsl {} failed: {}", args.join(" "), text.trim());
    }
    Ok(())
}

/// `wsl --install --no-distribution` with one admin prompt; waits for it and returns its exit code.
pub fn install_command() -> Command {
    let mut c = proc::command("powershell.exe");
    c.args([
        "-NoProfile",
        "-Command",
        "$p = Start-Process -FilePath wsl.exe -ArgumentList '--install','--no-distribution' -Verb RunAs -Wait -PassThru; \
         Write-Output \"wsl --install finished with exit code $($p.ExitCode)\"; exit $p.ExitCode",
    ]);
    c
}

pub fn update_command() -> Command {
    let mut c = wsl();
    c.arg("--update");
    c
}

// ---- .wslconfig ----

pub fn wslconfig_path() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join(".wslconfig")
}

/// The common settings of the `[wsl2]` section, as written in the file (None: not set).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
pub struct WslSettings {
    pub memory: Option<String>,
    pub processors: Option<String>,
    pub swap: Option<String>,
    #[serde(rename = "networkingMode")]
    pub networking_mode: Option<String>,
}

pub const SETTING_KEYS: [&str; 4] = ["memory", "processors", "swap", "networkingMode"];

fn is_section(line: &str) -> Option<String> {
    let l = line.trim();
    (l.starts_with('[') && l.ends_with(']')).then(|| l[1..l.len() - 1].trim().to_ascii_lowercase())
}

/// The value of `key` in a line `key = value`, comments after `#` dropped.
fn key_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (k, v) = line.split_once('=')?;
    (k.trim().eq_ignore_ascii_case(key)).then(|| v.split('#').next().unwrap_or("").trim())
}

pub fn read_settings(text: &str) -> WslSettings {
    let mut s = WslSettings::default();
    let mut in_wsl2 = false;
    for line in text.lines() {
        if let Some(sec) = is_section(line) {
            in_wsl2 = sec == "wsl2";
            continue;
        }
        if !in_wsl2 || line.trim_start().starts_with(['#', ';']) {
            continue;
        }
        for (key, slot) in [("memory", &mut s.memory), ("processors", &mut s.processors), ("swap", &mut s.swap), ("networkingMode", &mut s.networking_mode)] {
            if let Some(v) = key_value(line, key) {
                *slot = Some(v.to_string()).filter(|v| !v.is_empty());
            }
        }
    }
    s
}

/// Set (or with None remove) `key` in `[wsl2]`, adding the section if needed; the rest stays as it was.
pub fn write_setting(text: &str, key: &str, value: Option<&str>) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut section: Option<usize> = None;
    let mut end = lines.len();
    let mut found: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(sec) = is_section(line) {
            if section.is_some() && end == lines.len() {
                end = i;
            }
            if sec == "wsl2" && section.is_none() {
                section = Some(i);
            }
            continue;
        }
        if section.is_some() && end == lines.len() && found.is_none() && !line.trim_start().starts_with(['#', ';']) && key_value(line, key).is_some() {
            found = Some(i);
        }
    }
    let new_line = value.map(|v| format!("{key}={v}"));
    match (found, new_line) {
        (Some(i), Some(l)) => lines[i] = l,
        (Some(i), None) => {
            lines.remove(i);
        }
        (None, Some(l)) => match section {
            Some(_) => {
                // After the section's last setting, before blank lines that separate it from the next.
                let mut at = end;
                while at > 0 && lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                lines.insert(at, l);
            }
            None => {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push("[wsl2]".into());
                lines.push(l);
            }
        },
        (None, None) => {}
    }
    let mut out = lines.join(nl);
    out.push_str(nl);
    out
}

/// A value for one of the common settings, or why it is not valid.
pub fn check_setting(key: &str, value: &str, cpus: usize) -> Result<(), String> {
    let v = value.trim();
    match key {
        "memory" | "swap" => {
            let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let unit = v[digits.len()..].to_ascii_uppercase();
            let ok = !digits.is_empty() && digits.parse::<f64>().is_ok_and(|n| n >= 0.0) && ["KB", "MB", "GB", "TB"].contains(&unit.as_str());
            if !ok {
                return Err(format!("{key} is a size like 8GB or 512MB"));
            }
            if key == "memory" && digits.parse::<f64>().unwrap_or(0.0) == 0.0 {
                return Err("memory must be more than 0".into());
            }
            Ok(())
        }
        "processors" => match v.parse::<usize>() {
            Ok(n) if (1..=cpus).contains(&n) => Ok(()),
            _ => Err(format!("processors is a number from 1 to {cpus}")),
        },
        "networkingMode" => match v {
            "NAT" | "mirrored" => Ok(()),
            _ => Err("networkingMode is NAT or mirrored".into()),
        },
        _ => Err(format!("{key} is not one of the settings here")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wsl_version_lines() {
        let v = parse_versions("WSL version: 3.0.5.0\nKernel version: 6.18.58.1-1\n\nWindows version: 10.0.19045.6466\n");
        assert_eq!(v[0], ("WSL version".into(), "3.0.5.0".into()));
        assert_eq!(v.len(), 3);
    }

    #[test]
    fn decodes_utf16_and_utf8_output() {
        let wide: Vec<u8> = "\u{feff}Ubuntu\r\n".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(decode(&wide), "Ubuntu\r\n");
        assert_eq!(decode(b"Ubuntu\n"), "Ubuntu\n");
    }

    #[test]
    fn distros_of_other_apps_are_theirs() {
        assert_eq!(owner_of("docker-desktop"), (DistroOwner::App, Some("Docker Desktop".into())));
        assert_eq!(owner_of("docker-desktop-data").0, DistroOwner::App);
        assert_eq!(owner_of("Essenv-OpenLiteSpeed"), (DistroOwner::Essenv, None));
        assert_eq!(owner_of("Ubuntu-24.04"), (DistroOwner::User, None));
    }

    #[test]
    fn reads_the_wsl2_settings() {
        let text = "[experimental]\nmemory=1GB\n\n[wsl2]\n# memory=2GB\nmemory = 8GB # half\nprocessors=4\nnetworkingMode=mirrored\n";
        let s = read_settings(text);
        assert_eq!(s, WslSettings { memory: Some("8GB".into()), processors: Some("4".into()), swap: None, networking_mode: Some("mirrored".into()) });
        assert_eq!(read_settings(""), WslSettings::default());
    }

    #[test]
    fn writes_one_setting_and_keeps_the_rest() {
        // A new file gets the section.
        assert_eq!(write_setting("", "memory", Some("8GB")), "[wsl2]\nmemory=8GB\n");
        // Replaced in place, comments and other sections kept.
        let text = "# mine\n[wsl2]\nmemory=4GB\n\n[experimental]\nautoMemoryReclaim=gradual\n";
        assert_eq!(write_setting(text, "memory", Some("6GB")), "# mine\n[wsl2]\nmemory=6GB\n\n[experimental]\nautoMemoryReclaim=gradual\n");
        // Added at the end of [wsl2], before the next section.
        assert_eq!(write_setting(text, "swap", Some("0GB")), "# mine\n[wsl2]\nmemory=4GB\nswap=0GB\n\n[experimental]\nautoMemoryReclaim=gradual\n");
        // Removed.
        assert_eq!(write_setting(text, "memory", None), "# mine\n[wsl2]\n\n[experimental]\nautoMemoryReclaim=gradual\n");
        // A file without [wsl2] gets it at the end; CRLF stays CRLF.
        assert_eq!(write_setting("[boot]\r\nsystemd=true\r\n", "processors", Some("2")), "[boot]\r\nsystemd=true\r\n\r\n[wsl2]\r\nprocessors=2\r\n");
        // The same key in another section is not touched.
        assert_eq!(write_setting("[experimental]\nmemory=1GB\n", "memory", None), "[experimental]\nmemory=1GB\n");
    }

    #[test]
    fn checks_setting_values() {
        assert!(check_setting("memory", "8GB", 8).is_ok());
        assert!(check_setting("memory", "512MB", 8).is_ok());
        assert!(check_setting("memory", "0GB", 8).is_err());
        assert!(check_setting("swap", "0GB", 8).is_ok());
        assert!(check_setting("memory", "8", 8).is_err());
        assert!(check_setting("memory", "8GB\nx=1", 8).is_err());
        assert!(check_setting("processors", "8", 8).is_ok());
        assert!(check_setting("processors", "9", 8).is_err());
        assert!(check_setting("networkingMode", "mirrored", 8).is_ok());
        assert!(check_setting("networkingMode", "bridged", 8).is_err());
        assert!(check_setting("kernel", "x", 8).is_err());
    }
}
