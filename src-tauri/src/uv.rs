//! uv (Astral): the fast Python package and tool manager Essenv uses as its Python engine.
//!
//! Essenv keeps its own copy in `%LOCALAPPDATA%\Essenv\uv` (uv.exe, uvx.exe, uvw.exe), on the
//! user PATH. Any release can be installed (checksum verified), like pip inside a Python version.

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

use crate::config::Config;
use crate::packages::{GlobalPackage, OutdatedPackage, PackageAction};
use crate::proc;
use crate::runtime::Runtime;
use crate::{envpath, paths, runtime};
use crate::tasks::TaskCtx;

const RELEASES: &str = "https://github.com/astral-sh/uv/releases";
const ASSET: &str = "uv-x86_64-pc-windows-msvc.zip";

pub fn dir() -> PathBuf {
    paths::data_dir().join("uv")
}

pub fn exe() -> PathBuf {
    dir().join("uv.exe")
}

pub fn installed() -> bool {
    exe().is_file()
}

#[derive(Debug, Serialize, Type)]
pub struct UvStatus {
    /// Installed version, e.g. "0.13.10".
    pub version: Option<String>,
    /// Newest release on GitHub (`None` if it could not be checked).
    pub latest: Option<String>,
}

fn installed_version() -> Option<String> {
    let out = proc::command(exe()).arg("--version").output().ok()?;
    // "uv 0.13.10 (abc123 2026-11-20)"
    String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1).map(str::to_string)
}

/// Newest release, from where /releases/latest redirects to (no API rate limit).
fn latest_version() -> Result<String> {
    let resp = runtime::http()?.get(format!("{RELEASES}/latest")).send()?.error_for_status()?;
    let url = resp.url().as_str().to_string();
    url.rsplit('/').next().filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_digit())).map(str::to_string)
        .with_context(|| format!("unexpected release URL {url}"))
}

pub fn status() -> UvStatus {
    UvStatus { version: version(), latest: latest_version().ok() }
}

/// Installed uv version, if any.
pub fn version() -> Option<String> {
    if installed() { installed_version() } else { None }
}

/// All uv release versions (from GitHub's tag list: a few small pages, cached; no big download).
fn all_versions() -> Result<Vec<String>> {
    let mut versions: Vec<String> = runtime::github_tags("astral-sh/uv", 5)?
        .into_iter()
        .filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .collect();
    versions.sort_by_key(|v| std::cmp::Reverse(runtime::version_key(v)));
    versions.dedup();
    Ok(versions)
}

/// The newest release of each uv line (0.13, 0.12, ...), newest first.
pub fn version_choices() -> Result<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    Ok(all_versions()?
        .into_iter()
        .filter(|v| {
            let k = runtime::version_key(v);
            // uv 0.3+ ships the Windows zip used here.
            (k[0], k[1]) >= (0, 3) && seen.insert((k[0], k[1]))
        })
        .collect())
}

/// Download uv `version` (checksum verified) and put it on PATH.
pub fn install(version: &str, ctx: &TaskCtx) -> Result<()> {
    let log = ctx.log;
    if !version.chars().all(|c| c.is_ascii_digit() || c == '.') {
        bail!("'{version}' is not a uv version");
    }
    let base = format!("{RELEASES}/download/{version}");
    fs::create_dir_all(paths::downloads_dir())?;
    let file = paths::downloads_dir().join(ASSET);
    let bytes = (|| -> Result<Vec<u8>> {
        crate::download::download(ctx, &format!("{base}/{ASSET}"), &file)?;
        let expected = runtime::http()?.get(format!("{base}/{ASSET}.sha256")).send()?.error_for_status()?.text()?;
        crate::download::check_sha256(&file, expected.split_whitespace().next().unwrap_or_default())?;
        ctx.check()?;
        Ok(fs::read(&file)?)
    })();
    let _ = fs::remove_file(&file);
    let bytes = bytes?;

    fs::create_dir_all(dir())?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let Some(name) = file.enclosed_name().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".exe") {
            continue;
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        let target = dir().join(&name);
        // A running uv.exe cannot be overwritten, but it can be renamed out of the way.
        if target.exists() && fs::write(&target, &data).is_ok() {
            continue;
        }
        if target.exists() {
            let old = dir().join(format!("{name}.old"));
            let _ = fs::remove_file(&old);
            fs::rename(&target, &old).with_context(|| format!("replacing {name}"))?;
        }
        fs::write(&target, &data).with_context(|| format!("writing {name}"))?;
        log(format!("Installed {name}"));
    }
    if !installed() {
        bail!("uv.exe was not in the download");
    }
    envpath::ensure_on_path(&dir())?;
    match installed_version() {
        Some(v) if v == version => {
            log(format!("uv {v} is ready"));
            Ok(())
        }
        Some(v) => bail!("uv reports {v} after installing {version}"),
        None => bail!("uv does not start after the install"),
    }
}

/// At start-up: drop uv's PATH entry when its folder is gone.
pub fn forget_if_removed() {
    if !dir().exists() {
        let _ = envpath::remove_from_path(&dir());
    }
}

/// Remove uv and what it installed: every `uv tool` tool, uv's download cache, its folder and its
/// PATH entry.
pub fn remove(log: &dyn Fn(String)) -> Result<()> {
    tracing::info!("removing uv");
    if installed() {
        log("Removing the tools installed with uv...".into());
        if let Err(e) = uv(&["tool", "uninstall", "--all"]).and_then(output_text) {
            log(format!("uv tool uninstall: {e}"));
        }
        log("Cleaning uv's cache...".into());
        if let Err(e) = uv(&["cache", "clean"]).and_then(output_text) {
            log(format!("uv cache clean: {e}"));
        }
    }
    log(format!("Deleting {}...", dir().display()));
    paths::remove_folder(&dir())?;
    envpath::remove_from_path(&dir())?;
    tracing::info!("uv removed");
    log("uv removed. Global packages and virtual environments use pip again.".into());
    Ok(())
}

// ------------------------------------------------------------------ tools (`uv tool`)

/// `uv <args>` that never downloads a Python of its own (Essenv manages Python versions).
fn uv(args: &[&str]) -> Result<Command> {
    if !installed() {
        bail!("uv is not installed (Python → uv)");
    }
    let mut cmd = proc::command(exe());
    cmd.args(args).env("UV_PYTHON_DOWNLOADS", "never").env("NO_COLOR", "1");
    Ok(cmd)
}

/// Python used for new tools: the default Python, else the newest installed one.
fn tool_python() -> Result<PathBuf> {
    let installed = runtime::installed_versions(Runtime::Python);
    let version = Config::load()
        .default_version(Runtime::Python)
        .cloned()
        .filter(|v| installed.contains(v))
        .or_else(|| installed.first().cloned());
    match version {
        Some(v) => Ok(runtime::exe_path(Runtime::Python, &v)),
        None => bail!("Install a Python version first (Python → Versions)"),
    }
}

/// Lines like `ruff v0.6.0 [CPython 3.13.18]` / `ruff v0.6.0 [latest: 0.17.6]` (executables are
/// listed below each tool as `- ruff`). Returns (name, version, bracket text).
fn parse_tool_lines(text: &str) -> Vec<(String, String, Option<String>)> {
    text.lines()
        .filter(|l| !l.starts_with('-') && !l.trim().is_empty())
        .filter_map(|l| {
            let mut parts = l.splitn(3, ' ');
            let name = parts.next()?.to_string();
            let version = parts.next()?.strip_prefix('v')?.to_string();
            let extra = parts.next().map(|e| e.trim().trim_start_matches('[').trim_end_matches(']').to_string());
            Some((name, version, extra))
        })
        .collect()
}

fn output_text(mut cmd: Command) -> Result<String> {
    let out = cmd.output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("{}", err.lines().find(|l| !l.trim().is_empty()).unwrap_or("uv failed"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Installed tools (each in its own isolated environment).
pub fn list_tools() -> Result<Vec<GlobalPackage>> {
    let text = output_text(uv(&["tool", "list"])?)?;
    Ok(parse_tool_lines(&text).into_iter().map(|(name, version, _)| GlobalPackage { name, version, bundled: false }).collect())
}

pub fn outdated_tools() -> Result<Vec<OutdatedPackage>> {
    let text = output_text(uv(&["tool", "list", "--outdated"])?)?;
    Ok(parse_tool_lines(&text)
        .into_iter()
        .filter_map(|(name, _, extra)| Some(OutdatedPackage { name, latest: extra?.strip_prefix("latest: ")?.to_string() }))
        .collect())
}

/// Install / update / remove tools. Installing `name==1.2.3` over an installed tool switches its version.
pub fn tools_command(action: PackageAction, packages: &[String]) -> Result<Command> {
    // Commands of installed tools go here; make sure it is on PATH.
    if let Ok(bin) = output_text(uv(&["tool", "dir", "--bin"])?) {
        let _ = envpath::ensure_on_path(std::path::Path::new(bin.trim()));
    }
    let names: Vec<&str> = packages.iter().map(String::as_str).collect();
    match action {
        PackageAction::Install => {
            let python = tool_python()?;
            // `uv tool install` takes one package: chain several with &&.
            if let [one] = names.as_slice() {
                let mut cmd = uv(&["tool", "install", one])?;
                cmd.arg("--python").arg(python);
                Ok(cmd)
            } else {
                let steps: Vec<Vec<String>> = names
                    .iter()
                    .map(|n| ["tool", "install", n, "--python", &python.display().to_string()].map(String::from).to_vec())
                    .collect();
                let mut cmd = crate::cmdline::shell(&crate::cmdline::steps(&exe(), &steps));
                cmd.env("UV_PYTHON_DOWNLOADS", "never").env("NO_COLOR", "1");
                Ok(cmd)
            }
        }
        PackageAction::Update => uv(&[&["tool", "upgrade"][..], &names].concat()),
        PackageAction::Remove => uv(&[&["tool", "uninstall"][..], &names].concat()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_tool_list() {
        let out = super::parse_tool_lines("ruff v0.6.0 [latest: 0.17.6]\n- ruff\nblack v24.1.0\n- black\n- blackd\n");
        assert_eq!(out[0], ("ruff".into(), "0.6.0".into(), Some("latest: 0.17.6".into())));
        assert_eq!(out[1], ("black".into(), "24.1.0".into(), None));
        assert_eq!(out.len(), 2);
        assert!(super::parse_tool_lines("No tools installed").is_empty());
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore = "network"]
    fn latest() {
        println!("latest uv: {}", super::latest_version().unwrap());
    }
}

