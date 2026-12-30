//! Composer (PHP's package manager): install, self-update, global packages and config files.
//!
//! One `composer.phar` (plus a `composer.bat` shim) lives in `%LOCALAPPDATA%\Essenv\composer`,
//! on the user PATH. Everything "global" belongs to ONE PHP version: each PHP version has its own
//! `COMPOSER_HOME` (`<php>\composer`) with its own global packages, config.json and auth.json, so
//! PHP 7.4 can keep laravel/installer 4 while PHP 8.4 has the latest.
//!
//! The shim calls Essenv's default `php.exe` by full path (another PHP, e.g. Laravel Herd's, may
//! come first on PATH) with that version's `COMPOSER_HOME`, and is rewritten when the default changes.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;

use crate::config::Config;
use crate::envpath;
use crate::packages::{GlobalPackage, OutdatedPackage, PackageAction, PackageHit};
use crate::paths;
use crate::proc;
use crate::runtime::{self, Runtime};

const DOWNLOAD: &str = "https://getcomposer.org/download";

pub fn dir() -> PathBuf {
    paths::data_dir().join("composer")
}

fn phar() -> PathBuf {
    dir().join("composer.phar")
}

/// `COMPOSER_HOME` of one PHP version: its global packages, config.json and auth.json.
pub fn home(php_version: &str) -> PathBuf {
    paths::install_dir(Runtime::Php, php_version).join("composer")
}

/// Where `composer global require` puts commands (laravel, wp, ...) for one PHP version.
pub fn bin_dir(php_version: &str) -> PathBuf {
    home(php_version).join("vendor").join("bin")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
pub enum ComposerChannel {
    /// Composer 2 (current).
    V2,
    /// Composer 1 (legacy projects only).
    V1,
}

#[derive(Debug, Serialize, Type)]
pub struct ComposerStatus {
    pub installed: bool,
    /// e.g. "2.11.3"
    pub version: Option<String>,
    /// Default PHP version the `composer` command runs with.
    pub php: Option<String>,
}

fn default_php() -> Option<String> {
    Config::load().default_version(Runtime::Php).cloned().filter(|v| runtime::exe_path(Runtime::Php, v).is_file())
}

/// `php composer.phar <args>` with a specific PHP version and its own COMPOSER_HOME.
pub fn command_for(php_version: &str, args: &[&str]) -> Result<Command> {
    if !runtime::exe_path(Runtime::Php, php_version).is_file() {
        bail!("PHP {php_version} is not installed");
    }
    if !phar().is_file() {
        bail!("Composer is not installed (PHP → Composer)");
    }
    let mut cmd = proc::command(runtime::exe_path(Runtime::Php, php_version));
    cmd.arg(phar())
        .args(args)
        .args(["--no-interaction", "--no-ansi"])
        .env("COMPOSER_HOME", home(php_version));
    Ok(cmd)
}

/// `php composer.phar <args>` with the default PHP.
fn command(args: &[&str]) -> Result<Command> {
    let Some(php) = default_php() else {
        bail!("Set a default PHP version first (PHP → Versions)");
    };
    command_for(&php, args)
}

pub fn status() -> ComposerStatus {
    let version = command(&["--version"]).ok().and_then(|mut c| {
        let out = c.output().ok()?;
        // "Composer version 2.11.3 2026-..."
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.split_whitespace().skip_while(|w| *w != "version").nth(1).map(str::to_string)
    });
    ComposerStatus { installed: phar().is_file(), version, php: default_php() }
}

/// Download the latest stable composer.phar (checksum verified), write the shim, add to PATH.
pub fn install(channel: ComposerChannel) -> Result<()> {
    let which = match channel {
        ComposerChannel::V2 => "latest-stable",
        ComposerChannel::V1 => "latest-1.x",
    };
    let client = runtime::http()?;
    let bytes = client.get(format!("{DOWNLOAD}/{which}/composer.phar")).send()?.error_for_status()?.bytes()?;
    let expected = client
        .get(format!("{DOWNLOAD}/{which}/composer.phar.sha256sum"))
        .send()?
        .error_for_status()?
        .text()?;
    let expected = expected.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if expected != actual {
        bail!("Checksum mismatch for composer.phar (expected {expected}, got {actual})");
    }

    fs::create_dir_all(dir())?;
    fs::write(phar(), &bytes).context("writing composer.phar")?;
    write_shim()?;
    envpath::ensure_on_path(&dir())?;
    // The default PHP's vendor\bin goes on PATH with the PHP folder (see envpath::set_default).
    if let Some(php) = default_php() {
        envpath::set_default(Runtime::Php, Some(&php))?;
    }
    Ok(())
}

/// At start-up: drop Composer's PATH entry when its folder is gone.
pub fn forget_if_removed() {
    if !dir().exists() {
        let _ = envpath::remove_from_path(&dir());
    }
}

/// Remove Composer: its folder (composer.phar and the shim) and its PATH entry. Each PHP version's
/// settings and global packages stay with that version.
pub fn remove(log: &dyn Fn(String)) -> Result<()> {
    tracing::info!("removing Composer");
    log(format!("Deleting {}...", dir().display()));
    paths::remove_folder(&dir())?;
    envpath::remove_from_path(&dir())?;
    tracing::info!("Composer removed");
    log("Composer removed. Each PHP version keeps its Composer settings and global packages.".into());
    Ok(())
}

/// Write `composer.bat` so it runs with the current default PHP and that version's COMPOSER_HOME.
/// Called on install, at startup and whenever the default PHP changes. No-op without Composer.
pub fn write_shim() -> Result<()> {
    if !phar().is_file() {
        return Ok(());
    }
    fs::write(dir().join("composer.bat"), shim(default_php().as_deref()))?;
    Ok(())
}

/// The text of `composer.bat` for a default PHP. Its paths start at its own folder: cmd reads the file
/// in the console's code page, where a full path with letters like `é` would not be found.
fn shim(php: Option<&str>) -> String {
    let Some(v) = php else {
        return "@php \"%~dp0composer.phar\" %*\r\n".into(); // no default yet: php from PATH
    };
    let from_here = |p: PathBuf| match p.strip_prefix(paths::data_dir()) {
        Ok(inside) => format!("%~dp0..\\{}", inside.display()),
        Err(_) => p.display().to_string(),
    };
    format!(
        "@echo off\r\nsetlocal\r\nfor %%I in (\"{}\") do set \"COMPOSER_HOME=%%~fI\"\r\n\"{}\" \"%~dp0composer.phar\" %*\r\n",
        from_here(home(v)),
        from_here(runtime::exe_path(Runtime::Php, v))
    )
}

/// Earlier builds shared one global folder and put `%APPDATA%\Composer\vendor\bin` on PATH.
/// Global packages are per PHP version now, so remove that entry (the folder itself is left alone).
pub fn migrate_shared_bin() {
    if let Some(old) = dirs::config_dir().map(|d| d.join("Composer").join("vendor").join("bin")) {
        let _ = envpath::remove_from_path(&old);
    }
}

/// `composer self-update` (optionally switching channel). Run it as a task.
pub fn self_update_command(channel: Option<ComposerChannel>) -> Result<Command> {
    let mut args = vec!["self-update"];
    match channel {
        Some(ComposerChannel::V1) => args.push("--1"),
        Some(ComposerChannel::V2) => args.push("--2"),
        None => {}
    }
    command(&args)
}

// ------------------------------------------------------------------ global packages

/// Run composer for a PHP version and parse its JSON output.
fn composer_json(php_version: &str, args: &[&str]) -> Result<serde_json::Value> {
    let out = command_for(php_version, args)?.output().context("failed to run composer")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    match stdout.find(['{', '[']) {
        Some(i) => serde_json::from_str(&stdout[i..]).context("composer returned invalid JSON"),
        None if out.status.success() => Ok(serde_json::Value::Null),
        None => {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("composer failed: {}", err.lines().find(|l| !l.trim().is_empty()).unwrap_or("unknown error"))
        }
    }
}

/// `composer global show` for one PHP version: packages required globally (not dependencies).
pub fn list_globals(php_version: &str) -> Result<Vec<GlobalPackage>> {
    // Nothing installed globally yet: composer would complain about a missing composer.json.
    if !home(php_version).join("composer.json").is_file() {
        return Ok(Vec::new());
    }
    let json = composer_json(php_version, &["global", "show", "--direct", "--format=json"])?;
    Ok(json
        .get("installed")
        .and_then(|i| i.as_array())
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(GlobalPackage {
                name: p.get("name")?.as_str()?.to_string(),
                version: p.get("version").and_then(|v| v.as_str()).unwrap_or("?").to_string(),
                bundled: false,
            })
        })
        .collect())
}

/// `composer global outdated` for one PHP version: direct global packages with a newer release.
pub fn outdated_globals(php_version: &str) -> Result<Vec<OutdatedPackage>> {
    if !home(php_version).join("composer.json").is_file() {
        return Ok(Vec::new());
    }
    let json = composer_json(php_version, &["global", "outdated", "--direct", "--format=json"])?;
    Ok(json
        .get("installed")
        .and_then(|i| i.as_array())
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let latest = p.get("latest")?.as_str()?.to_string();
            let current = p.get("version").and_then(|v| v.as_str());
            (current != Some(latest.as_str()))
                .then(|| Some(OutdatedPackage { name: p.get("name")?.as_str()?.to_string(), latest }))
                .flatten()
        })
        .collect())
}

/// Install / update / remove global Composer packages of one PHP version.
pub fn globals_command(php_version: &str, action: PackageAction, packages: &[String]) -> Result<Command> {
    // `require` also updates and switches versions (`name:1.2.3`), widening the constraint as needed.
    let mut args = match action {
        PackageAction::Install | PackageAction::Update => vec!["global", "require", "--with-all-dependencies"],
        PackageAction::Remove => vec!["global", "remove"],
    };
    args.extend(packages.iter().map(String::as_str));
    command_for(php_version, &args)
}

/// Search Packagist.
pub fn search(query: &str) -> Result<Vec<PackageHit>> {
    let url = reqwest::Url::parse_with_params("https://packagist.org/search.json", &[("q", query), ("per_page", "10")])?;
    let json: serde_json::Value = runtime::http()?.get(url).send()?.error_for_status()?.json()?;
    Ok(json
        .get("results")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(PackageHit {
                name: r.get("name")?.as_str()?.to_string(),
                // Packagist search has no version; show the download count instead.
                version: r
                    .get("downloads")
                    .and_then(|d| d.as_u64())
                    .map(|d| format!("{} downloads", short_count(d)))
                    .unwrap_or_default(),
                description: r.get("description").and_then(|d| d.as_str()).unwrap_or("").to_string(),
            })
        })
        .collect())
}

/// All published versions of a Packagist package (leading "v" removed: `v4.5.1` -> `4.5.1`).
pub fn versions(name: &str) -> Result<Vec<String>> {
    let doc: serde_json::Value = runtime::http()?
        .get(format!("https://repo.packagist.org/p2/{name}.json"))
        .send()?
        .error_for_status()?
        .json()?;
    Ok(doc
        .pointer(&format!("/packages/{}", name.replace('~', "~0").replace('/', "~1")))
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.get("version")?.as_str().map(|s| s.trim_start_matches('v').to_string()))
        .collect())
}

fn short_count(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.0}k", n as f64 / 1e3),
        n => n.to_string(),
    }
}

// ------------------------------------------------------------------ config files

/// A PHP version's `config.json` (repositories, settings) or `auth.json` (tokens).
pub fn config_file(php_version: &str, name: &str) -> Result<PathBuf> {
    match name {
        "config.json" | "auth.json" => Ok(home(php_version).join(name)),
        _ => bail!("unknown Composer file {name}"),
    }
}

pub fn read_config(php_version: &str, name: &str) -> Result<(String, String)> {
    let path = config_file(php_version, name)?;
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    Ok((path.display().to_string(), text))
}

pub fn write_config(php_version: &str, name: &str, text: &str) -> Result<()> {
    if !text.trim().is_empty() {
        serde_json::from_str::<serde_json::Value>(text).context("Not valid JSON")?;
    }
    let path = config_file(php_version, name)?;
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, text)?;
    Ok(())
}

#[cfg(test)]
mod shim_tests {
    #[test]
    fn the_shim_has_no_full_path() {
        let bat = super::shim(Some("8.4.1"));
        assert!(!bat.contains(&crate::paths::data_dir().display().to_string()), "{bat}");
        assert!(bat.contains(r#""%~dp0..\versions\php\8.4.1\php.exe" "%~dp0composer.phar" %*"#), "{bat}");
        assert!(bat.contains(r#"in ("%~dp0..\versions\php\8.4.1\composer") do set "COMPOSER_HOME=%%~fI""#), "{bat}");
    }
}
