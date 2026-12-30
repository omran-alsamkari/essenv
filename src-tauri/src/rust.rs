//! Rust: Essenv's own rustup in `%LOCALAPPDATA%\Essenv\rust`.
//!
//! `rust\rustup` holds the toolchains (RUSTUP_HOME), `rust\cargo` holds cargo's home (CARGO_HOME:
//! `bin` with the rustup proxies, the crate cache, `cargo install` binaries). Setting it up runs the
//! official rustup-init with both pointing there, sets them as user variables and puts
//! `rust\cargo\bin` first on the user PATH. The user's own `.rustup` / `.cargo` are never touched.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

use crate::paths;
use crate::proc;
use crate::runtime::http;
use crate::tasks::TaskCtx;

const RUSTUP_INIT: &str = "https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe";

pub fn root() -> PathBuf {
    paths::data_dir().join("rust")
}

pub fn rustup_home() -> PathBuf {
    root().join("rustup")
}

pub fn cargo_home() -> PathBuf {
    root().join("cargo")
}

pub fn cargo_bin() -> PathBuf {
    cargo_home().join("bin")
}

fn rustup_exe() -> PathBuf {
    cargo_bin().join("rustup.exe")
}

/// A command for one of Essenv's Rust tools (`rustup`, `cargo`, `rustc`, ...), always with Essenv's
/// RUSTUP_HOME / CARGO_HOME, whatever this process inherited.
pub fn command(tool: &str) -> Command {
    let mut cmd = proc::command(cargo_bin().join(format!("{tool}.exe")));
    cmd.env("RUSTUP_HOME", rustup_home())
        .env("CARGO_HOME", cargo_home())
        .env_remove("RUSTUP_TOOLCHAIN");
    cmd
}

/// First line of `<tool> --version`, e.g. "rustup 1.28.2 (e4f3ad6f8 2025-04-28)".
fn version_line(tool: &str, args: &[&str]) -> Option<String> {
    let out = command(tool).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).lines().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RustStatus {
    /// Essenv's Rust folder.
    pub root: String,
    /// rustup is installed in Essenv's folder.
    pub installed: bool,
    /// e.g. "1.28.2".
    pub rustup: Option<String>,
    /// Default toolchain, e.g. "stable-x86_64-pc-windows-msvc".
    pub default_toolchain: Option<String>,
    /// `rustc --version` of the default toolchain, e.g. "rustc 1.91.1 (ed61e7d7e 2025-11-07)".
    pub rustc: Option<String>,
    /// The user's RUSTUP_HOME and CARGO_HOME point to Essenv's folder.
    pub active: bool,
    /// The user's RUSTUP_HOME (or the inherited one), for showing where it points instead.
    pub rustup_home: Option<String>,
    /// The MSVC C++ build tools (the linker) are installed.
    pub build_tools: bool,
}

pub fn status() -> RustStatus {
    let installed = rustup_exe().is_file();
    let home = |name: &str| crate::envpath::user_var(name).or_else(|| std::env::var(name).ok());
    let rustup_home_var = home("RUSTUP_HOME");
    let active = rustup_home_var.as_deref().is_some_and(|h| same_path(h, &rustup_home()))
        && home("CARGO_HOME").is_some_and(|h| same_path(&h, &cargo_home()));
    let (rustup, default_toolchain, rustc) = if installed {
        (
            version_line("rustup", &["--version"]).and_then(|l| l.split_whitespace().nth(1).map(str::to_string)),
            version_line("rustup", &["default"]).and_then(|l| l.split_whitespace().next().map(str::to_string)),
            version_line("rustc", &["--version"]),
        )
    } else {
        (None, None, None)
    };
    RustStatus {
        root: root().display().to_string(),
        installed,
        rustup,
        default_toolchain,
        rustc,
        active,
        rustup_home: rustup_home_var,
        build_tools: build_tools_installed(),
    }
}

fn same_path(a: &str, b: &Path) -> bool {
    a.trim().trim_end_matches('\\').eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches('\\'))
}

/// Visual Studio (or its Build Tools) with the C++ x64 tools, found with Microsoft's vswhere.
pub fn build_tools_installed() -> bool {
    let Some(pf) = std::env::var_os("ProgramFiles(x86)") else { return false };
    let vswhere = PathBuf::from(pf).join(r"Microsoft Visual Studio\Installer\vswhere.exe");
    if !vswhere.is_file() {
        return false;
    }
    proc::command(vswhere)
        .args([
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// Size of Essenv's Rust folder in bytes.
pub fn size() -> f64 {
    crate::gradle::dir_size(&root()) as f64
}

/// Download rustup-init, install rustup + stable into Essenv's folder and point the user's
/// RUSTUP_HOME / CARGO_HOME / PATH at it. Cancellable: a cancelled or failed setup removes what it
/// installed.
pub fn setup(ctx: &TaskCtx) -> Result<()> {
    if rustup_exe().is_file() {
        bail!("Rust is already set up in {}", root().display());
    }
    let result = install(ctx);
    if result.is_err() {
        (ctx.log)("Removing the partial install...".into());
        let _ = fs::remove_dir_all(root());
    }
    result
}

fn install(ctx: &TaskCtx) -> Result<()> {
    fs::create_dir_all(root())?;
    (ctx.log)(format!("Rust folder: {}", root().display()));

    fs::create_dir_all(paths::downloads_dir())?;
    let exe = paths::downloads_dir().join("rustup-init.exe");
    let expected = http()?
        .get(format!("{RUSTUP_INIT}.sha256"))
        .send()?
        .error_for_status()?
        .text()
        .context("reading rustup-init's checksum")?;
    let expected = expected.split_whitespace().next().unwrap_or_default().to_string();
    (ctx.log)(format!("Downloading {RUSTUP_INIT}"));
    let downloaded = download(ctx, RUSTUP_INIT, &exe).and_then(|_| check_sha256(&exe, &expected));
    if let Err(e) = downloaded {
        let _ = fs::remove_file(&exe);
        return Err(e);
    }

    (ctx.log)("Installing rustup and the stable toolchain (minimal profile + clippy, rustfmt)...".into());
    let mut cmd = proc::command(&exe);
    cmd.args([
        "-y",
        "--no-modify-path",
        "--profile",
        "minimal",
        "--default-toolchain",
        "stable",
        "-c",
        "clippy,rustfmt",
    ])
    .env("RUSTUP_HOME", rustup_home())
    .env("CARGO_HOME", cargo_home())
    // The user's old rustup is on PATH; this install is meant to live next to it.
    .env("RUSTUP_INIT_SKIP_PATH_CHECK", "yes")
    .env_remove("RUSTUP_TOOLCHAIN");
    let ran = ctx.run(cmd);
    let _ = fs::remove_file(&exe);
    ran.context("rustup-init")?;
    if !rustup_exe().is_file() {
        bail!("rustup-init finished but {} is missing", rustup_exe().display());
    }

    crate::envpath::set_user_var("RUSTUP_HOME", &rustup_home().to_string_lossy())?;
    crate::envpath::set_user_var("CARGO_HOME", &cargo_home().to_string_lossy())?;
    crate::envpath::prepend_to_path(&[cargo_bin()])?;
    tracing::info!("Rust set up in {}", root().display());
    (ctx.log)("RUSTUP_HOME, CARGO_HOME and PATH now point to Essenv's Rust (open a new terminal to use it).".into());
    Ok(())
}

/// Remove Essenv's Rust completely: the folder (rustup, toolchains, cargo installs, crate cache),
/// RUSTUP_HOME / CARGO_HOME when they still point there, and cargo's PATH entry.
pub fn remove(log: &dyn Fn(String)) -> Result<()> {
    tracing::info!("removing Rust from {}", root().display());
    log(format!("Deleting {}...", root().display()));
    paths::remove_folder(&root())?;
    crate::envpath::remove_user_var_if("RUSTUP_HOME", &rustup_home().to_string_lossy())?;
    crate::envpath::remove_user_var_if("CARGO_HOME", &cargo_home().to_string_lossy())?;
    crate::envpath::remove_from_path(&cargo_bin())?;
    tracing::info!("Rust removed from {}", root().display());
    log("Rust removed. RUSTUP_HOME, CARGO_HOME and the PATH entry are gone (open a new terminal).".into());
    Ok(())
}

/// At start-up: when Essenv's Rust folder is gone (or empty) but RUSTUP_HOME / CARGO_HOME / PATH
/// still point to it, e.g. after a remove that was cut off, drop those leftovers.
pub fn forget_if_removed() {
    let root = root();
    let empty = fs::read_dir(&root).map(|mut d| d.next().is_none()).unwrap_or(true);
    if rustup_exe().is_file() || !empty {
        return;
    }
    let _ = fs::remove_dir(&root);
    let _ = crate::envpath::remove_user_var_if("RUSTUP_HOME", &rustup_home().to_string_lossy());
    let _ = crate::envpath::remove_user_var_if("CARGO_HOME", &cargo_home().to_string_lossy());
    let _ = crate::envpath::remove_from_path(&cargo_bin());
}

/// Stream `url` into `dest`, stopping when the task is cancelled.
fn download(ctx: &TaskCtx, url: &str, dest: &Path) -> Result<()> {
    let mut resp = http()?.get(url).send()?.error_for_status().with_context(|| format!("downloading {url}"))?;
    let mut file = File::create(dest)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        ctx.check()?;
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
    }
    (ctx.log)(format!("Downloaded {:.1} MB", done as f64 / 1048576.0));
    Ok(())
}

fn check_sha256(file: &Path, expected: &str) -> Result<()> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut File::open(file)?, &mut hasher)?;
    let actual: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if expected.len() != 64 || !actual.eq_ignore_ascii_case(expected) {
        bail!("Checksum mismatch: the download is damaged, try again");
    }
    Ok(())
}

// ------------------------------------------------------------------ toolchains

const HOST: &str = "-x86_64-pc-windows-msvc";

#[derive(Debug, Clone, Serialize, Type)]
pub struct Toolchain {
    /// rustup's full name, e.g. `stable-x86_64-pc-windows-msvc`.
    pub name: String,
    /// Without the host, e.g. `stable`, `1.99.1`, `nightly-2026-11-01`.
    pub channel: String,
    /// `rustc --version` without the "rustc " prefix, e.g. `1.100.1 (20ddd0171 2026-11-25)`.
    pub rustc: Option<String>,
    pub default: bool,
}

/// Installed toolchains (`rustup toolchain list`), each with its exact rustc version.
pub fn toolchains() -> Result<Vec<Toolchain>> {
    if !rustup_exe().is_file() {
        bail!("Set up Rust first");
    }
    let out = command("rustup").args(["toolchain", "list"]).output().context("running rustup")?;
    if !out.status.success() {
        bail!("rustup toolchain list failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(parse_toolchains(&String::from_utf8_lossy(&out.stdout))
        .into_iter()
        .map(|mut t| {
            let rustc = rustup_home().join("toolchains").join(&t.name).join("bin").join("rustc.exe");
            t.rustc = proc::command(rustc)
                .arg("--version")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_start_matches("rustc ").to_string());
            t
        })
        .collect())
}

/// Lines look like `stable-x86_64-pc-windows-msvc (active, default)`; "no installed toolchains" when empty.
fn parse_toolchains(text: &str) -> Vec<Toolchain> {
    text.lines()
        .filter_map(|l| {
            let name = l.split_whitespace().next()?;
            if !name.contains(HOST) {
                return None;
            }
            let flags = l[name.len()..].to_string();
            Some(Toolchain {
                name: name.to_string(),
                channel: name.replacen(HOST, "", 1),
                rustc: None,
                default: flags.contains("default"),
            })
        })
        .collect()
}

/// Folder of an installed toolchain (`stable` or the full name).
pub fn toolchain_dir(name: &str) -> PathBuf {
    let full = if name.ends_with(HOST) { name.to_string() } else { format!("{name}{HOST}") };
    if !valid_toolchain(&full) {
        return rustup_home().join("toolchains").join("_invalid_");
    }
    rustup_home().join("toolchains").join(full)
}

/// Installed toolchains by short name (`stable`, `1.99.1`), read from the folder (no process).
pub fn installed_channels() -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(rustup_home().join("toolchains"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("bin").join("cargo.exe").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(HOST).map(str::to_string))
        .collect();
    out.sort();
    out
}

/// Releases as the shared remote-version list (shown only; toolchains install through rustup).
pub fn remote_versions() -> Result<Vec<crate::runtime::RemoteVersion>> {
    Ok(releases()?
        .into_iter()
        .map(|r| crate::runtime::RemoteVersion {
            url: format!("https://static.rust-lang.org/dist/{}/channel-rust-{}.toml", r.date, r.version),
            label: r.date,
            npm: None,
            sha256: None,
            version: r.version,
        })
        .collect())
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RustRelease {
    /// e.g. `1.100.1`.
    pub version: String,
    /// Release date, e.g. `2026-11-27`.
    pub date: String,
}

/// Every stable Rust release, newest first, from Rust's own manifest list (cached for 30 minutes).
pub fn releases() -> Result<Vec<RustRelease>> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<RustRelease>)>> = Mutex::new(None);
    if let Some((at, list)) = CACHE.lock().unwrap().as_ref() {
        if at.elapsed() < Duration::from_secs(30 * 60) {
            return Ok(list.clone());
        }
    }
    let text = http()?
        .get("https://static.rust-lang.org/manifests.txt")
        .send()?
        .error_for_status()?
        .text()
        .context("reading Rust's release list")?;
    let list = parse_releases(&text);
    if list.is_empty() {
        bail!("Rust's release list is empty");
    }
    *CACHE.lock().unwrap() = Some((Instant::now(), list.clone()));
    Ok(list)
}

/// Lines look like `static.rust-lang.org/dist/2026-11-27/channel-rust-1.100.1.toml`.
fn parse_releases(text: &str) -> Vec<RustRelease> {
    let mut out: Vec<RustRelease> = text
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("static.rust-lang.org/dist/")?;
            let (date, file) = rest.split_once('/')?;
            let version = file.strip_prefix("channel-rust-")?.strip_suffix(".toml")?;
            let numeric = version.split('.').count() == 3 && version.split('.').all(|p| p.parse::<u64>().is_ok());
            numeric.then(|| RustRelease { version: version.to_string(), date: date.to_string() })
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(crate::runtime::version_key(&r.version)));
    out.dedup_by(|a, b| a.version == b.version);
    out
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RustUpdate {
    /// Toolchain name (`stable-x86_64-pc-windows-msvc`) or `rustup` for rustup itself.
    pub name: String,
    /// The newer version, e.g. `1.100.1`.
    pub version: String,
}

/// Toolchains (and rustup) with a newer release (`rustup check`, asks the network).
pub fn updates() -> Result<Vec<RustUpdate>> {
    let out = command("rustup").arg("check").output().context("running rustup check")?;
    Ok(parse_check(&String::from_utf8_lossy(&out.stdout)))
}

/// Lines look like `stable-x86_64-pc-windows-msvc - update available : 1.99.0 (...) -> 1.100.1 (...)`.
fn parse_check(text: &str) -> Vec<RustUpdate> {
    text.lines()
        .filter(|l| l.to_ascii_lowercase().contains("update available"))
        .filter_map(|l| {
            let (name, rest) = l.split_once(" - ")?;
            let version = rest.rsplit_once("->")?.1.split_whitespace().next()?;
            Some(RustUpdate { name: name.trim().to_string(), version: version.to_string() })
        })
        .collect()
}

/// A toolchain name from the UI: a channel (`stable`, `beta`, `nightly`, `nightly-2026-11-01`) or a
/// release (`1.99.1`, `1.99`), optionally with the Windows MSVC host.
pub fn valid_toolchain(name: &str) -> bool {
    let base = name.strip_suffix(HOST).unwrap_or(name);
    let dated = |s: &str, ch: &str| {
        s.strip_prefix(ch).is_some_and(|d| {
            d.is_empty()
                || d.strip_prefix('-').is_some_and(|d| {
                    d.len() == 10 && d.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })
                })
        })
    };
    let release = {
        let parts: Vec<&str> = base.split('.').collect();
        (2..=3).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.len() <= 4 && p.chars().all(|c| c.is_ascii_digit()))
    };
    base == "stable" || dated(base, "beta") || dated(base, "nightly") || release
}

#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize, Type)]
pub enum ToolchainAction {
    Install,
    Update,
    Remove,
}

/// The rustup command for installing / updating / removing a toolchain. Run it as a task.
pub fn toolchain_command(action: ToolchainAction, name: &str) -> Result<Command> {
    if !valid_toolchain(name) {
        bail!("'{name}' is not a Rust toolchain");
    }
    if !rustup_exe().is_file() {
        bail!("Set up Rust first");
    }
    let mut cmd = command("rustup");
    match action {
        // Same as the setup: minimal profile plus clippy and rustfmt (nightly: the newest day that has them).
        ToolchainAction::Install => cmd.args(["toolchain", "install", name, "-c", "clippy,rustfmt", "--allow-downgrade"]),
        ToolchainAction::Update => cmd.args(["update", name]),
        ToolchainAction::Remove => cmd.args(["toolchain", "uninstall", name]),
    };
    Ok(cmd)
}

/// Run a toolchain action as task work. A cancelled or failed install leaves nothing behind: the
/// half-installed toolchain is removed together with rustup's partial downloads.
pub fn toolchain_action(ctx: &TaskCtx, action: ToolchainAction, name: &str) -> Result<()> {
    let cmd = toolchain_command(action, name)?;
    let display = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
    (ctx.log)(format!("> rustup {display}"));
    let result = ctx.run(cmd);
    if result.is_err() && matches!(action, ToolchainAction::Install) {
        (ctx.log)("Removing the partial install...".into());
        let full = if name.ends_with(HOST) { name.to_string() } else { format!("{name}{HOST}") };
        let _ = fs::remove_dir_all(rustup_home().join("toolchains").join(&full));
        let _ = fs::remove_file(rustup_home().join("update-hashes").join(&full));
        clear_partial_downloads();
    }
    result?;
    if !matches!(action, ToolchainAction::Update) {
        if let Some(name) = keep_a_default()? {
            (ctx.log)(format!("{} is now the default toolchain.", name.replacen(HOST, "", 1)));
        }
    }
    Ok(())
}

/// After removing the default (or installing into a Rust with none), rustup has no default and
/// `cargo` outside a project fails: make one of the installed toolchains the default.
fn keep_a_default() -> Result<Option<String>> {
    let Some(name) = pick_default(&toolchains()?) else {
        return Ok(None);
    };
    set_default(&name)?;
    Ok(Some(name))
}

/// None when a default exists or nothing is installed; otherwise stable, else the first one.
fn pick_default(list: &[Toolchain]) -> Option<String> {
    if list.iter().any(|t| t.default) {
        return None;
    }
    list.iter().find(|t| t.channel == "stable").or(list.first()).map(|t| t.name.clone())
}

/// rustup keeps half-downloaded files in `downloads` and `tmp` to resume later; a cancelled
/// install should leave nothing behind.
fn clear_partial_downloads() {
    for dir in ["downloads", "tmp"] {
        for e in fs::read_dir(rustup_home().join(dir)).into_iter().flatten().flatten() {
            let _ = if e.path().is_dir() { fs::remove_dir_all(e.path()) } else { fs::remove_file(e.path()) };
        }
    }
}

// ------------------------------------------------------------------ cargo config and crate cache

/// cargo's user config: `rust\cargo\config.toml` (build jobs, registries, git-fetch-with-cli, ...).
pub fn config_file() -> PathBuf {
    cargo_home().join("config.toml")
}

/// The file may not exist yet: then it reads as empty and is created on save.
pub fn read_config() -> Result<(String, String)> {
    let path = config_file();
    let text = if path.exists() { fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))? } else { String::new() };
    Ok((path.display().to_string(), text))
}

pub fn write_config(text: &str) -> Result<()> {
    if !rustup_exe().is_file() {
        bail!("Set up Rust first");
    }
    fs::write(config_file(), text).with_context(|| format!("writing {}", config_file().display()))?;
    tracing::info!("saved cargo config.toml");
    Ok(())
}

/// What cargo downloaded: crate sources and index (`registry`) and git dependencies (`git`).
fn cache_dirs() -> [PathBuf; 2] {
    [cargo_home().join("registry"), cargo_home().join("git")]
}

/// Size of the crate cache in bytes.
pub fn cache_size() -> f64 {
    cache_dirs().iter().map(|d| crate::gradle::dir_size(d)).sum::<u64>() as f64
}

/// Delete the crate cache. cargo downloads what a build needs again.
pub fn clean_cache(log: &dyn Fn(String)) -> Result<()> {
    let mut any = false;
    for dir in cache_dirs().iter().filter(|d| d.exists()) {
        any = true;
        log(format!("Deleting {} ...", dir.display()));
        fs::remove_dir_all(dir).with_context(|| format!("deleting {} (a cargo build may still be using it)", dir.display()))?;
    }
    log(if any { "Done." } else { "Nothing to clean." }.into());
    tracing::info!("cleaned the crate cache");
    Ok(())
}

// ------------------------------------------------------------------ targets and components

#[derive(Debug, Clone, Copy, PartialEq, Serialize, serde::Deserialize, Type)]
pub enum PartKind {
    Target,
    Component,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RustPart {
    /// Target triple (`wasm32-unknown-unknown`) or component without the host (`rust-src`, `clippy`).
    pub name: String,
    pub installed: bool,
    /// Removing it would break the toolchain (the host target, rustc, cargo, rust-std).
    pub required: bool,
}

const HOST_TRIPLE: &str = "x86_64-pc-windows-msvc";
const REQUIRED_COMPONENTS: &[&str] = &["rustc", "cargo", "rust-std"];

/// Targets or components of one toolchain (`rustup target|component list`).
pub fn parts(kind: PartKind, toolchain: &str) -> Result<Vec<RustPart>> {
    if !valid_toolchain(toolchain) {
        bail!("'{toolchain}' is not a Rust toolchain");
    }
    let what = if kind == PartKind::Target { "target" } else { "component" };
    let out = command("rustup").args([what, "list", "--toolchain", toolchain]).output().context("running rustup")?;
    if !out.status.success() {
        bail!("rustup {what} list failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(parse_parts(kind, &String::from_utf8_lossy(&out.stdout)))
}

/// Lines look like `wasm32-unknown-unknown` or `clippy-x86_64-pc-windows-msvc (installed)`.
fn parse_parts(kind: PartKind, text: &str) -> Vec<RustPart> {
    text.lines()
        .filter_map(|l| {
            let name = l.split_whitespace().next()?;
            let installed = l.contains("(installed)");
            let name = match kind {
                PartKind::Target => name.to_string(),
                // rust-std-<target> are the targets; they have their own list.
                PartKind::Component if name.starts_with("rust-std-") && name != format!("rust-std{HOST}") => return None,
                PartKind::Component => name.strip_suffix(HOST).unwrap_or(name).to_string(),
            };
            let required = match kind {
                PartKind::Target => name == HOST_TRIPLE,
                PartKind::Component => REQUIRED_COMPONENTS.contains(&name.as_str()),
            };
            Some(RustPart { name, installed, required })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize, Type)]
pub enum PartAction {
    Add,
    Remove,
}

/// `rustup target|component add|remove --toolchain <t> <name>`. Run it as a task.
pub fn part_command(kind: PartKind, action: PartAction, toolchain: &str, name: &str) -> Result<Command> {
    if !valid_toolchain(toolchain) {
        bail!("'{toolchain}' is not a Rust toolchain");
    }
    let plain = !name.is_empty() && name.len() <= 80 && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !plain || name.starts_with('-') {
        bail!("'{name}' is not a Rust target or component");
    }
    let required = match kind {
        PartKind::Target => name == HOST_TRIPLE,
        PartKind::Component => REQUIRED_COMPONENTS.contains(&name),
    };
    if required && matches!(action, PartAction::Remove) {
        bail!("{name} is part of the toolchain and cannot be removed");
    }
    let what = if kind == PartKind::Target { "target" } else { "component" };
    let verb = if matches!(action, PartAction::Add) { "add" } else { "remove" };
    let mut cmd = command("rustup");
    cmd.args([what, verb, "--toolchain", toolchain, name]);
    Ok(cmd)
}

/// Run a target / component change as task work (output to the log, Cancel stops rustup).
pub fn part_action(ctx: &TaskCtx, kind: PartKind, action: PartAction, toolchain: &str, name: &str) -> Result<()> {
    let cmd = part_command(kind, action, toolchain, name)?;
    let display = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
    (ctx.log)(format!("> rustup {display}"));
    let result = ctx.run(cmd);
    if result.is_err() && matches!(action, PartAction::Add) {
        clear_partial_downloads();
    }
    result
}

/// `rustup default <name>`: the toolchain used outside projects with a rust-toolchain.toml.
pub fn set_default(name: &str) -> Result<()> {
    if !valid_toolchain(name) {
        bail!("'{name}' is not a Rust toolchain");
    }
    let out = command("rustup").args(["default", name]).output().context("running rustup")?;
    if !out.status.success() {
        bail!("rustup default failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    tracing::info!("default Rust toolchain set to {name}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_in_essenv_folder() {
        assert!(rustup_home().starts_with(root()));
        assert!(cargo_bin().ends_with(r"rust\cargo\bin"));
        let cmd = command("cargo");
        let envs: Vec<_> = cmd.get_envs().map(|(k, _)| k.to_string_lossy().to_string()).collect();
        assert!(envs.contains(&"RUSTUP_HOME".to_string()) && envs.contains(&"CARGO_HOME".to_string()));
    }

    #[test]
    fn picks_a_default_only_when_none_is_left() {
        let list = parse_toolchains("nightly-x86_64-pc-windows-msvc\nstable-x86_64-pc-windows-msvc\n");
        assert_eq!(pick_default(&list).as_deref(), Some("stable-x86_64-pc-windows-msvc"));
        let list = parse_toolchains("1.99.1-x86_64-pc-windows-msvc\nbeta-x86_64-pc-windows-msvc\n");
        assert_eq!(pick_default(&list).as_deref(), Some("1.99.1-x86_64-pc-windows-msvc"));
        let list = parse_toolchains("beta-x86_64-pc-windows-msvc (default)\nstable-x86_64-pc-windows-msvc\n");
        assert_eq!(pick_default(&list), None);
        assert_eq!(pick_default(&[]), None);
    }

    #[test]
    fn parses_toolchains_releases_and_updates() {
        let list = parse_toolchains(
            "stable-x86_64-pc-windows-msvc (active, default)\nnightly-2026-11-01-x86_64-pc-windows-msvc\n1.99.1-x86_64-pc-windows-msvc (active)\n",
        );
        assert_eq!(list.len(), 3);
        assert!(list[0].default && !list[1].default && !list[2].default);
        assert_eq!(list[1].channel, "nightly-2026-11-01");
        assert!(parse_toolchains("no installed toolchains\n").is_empty());

        let rel = parse_releases(
            "static.rust-lang.org/dist/2026-11-12/channel-rust-1.100.0.toml\nstatic.rust-lang.org/dist/2026-11-27/channel-rust-1.100.1.toml\nstatic.rust-lang.org/dist/2026-11-27/channel-rust-stable.toml\nstatic.rust-lang.org/dist/2026-10-15/channel-rust-1.99.1.toml\nstatic.rust-lang.org/dist/2016-01-01/channel-rust-1.6.0-beta.toml\n",
        );
        let v: Vec<_> = rel.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(v, ["1.100.1", "1.100.0", "1.99.1"]);
        assert_eq!(rel[0].date, "2026-11-27");

        let up = parse_check("stable-x86_64-pc-windows-msvc - update available : 1.99.0 (a 2026-10-01) -> 1.100.1 (b 2026-11-25)\nnightly-x86_64-pc-windows-msvc - up to date: 1.101.0-nightly\nrustup - update available : 1.29.3 -> 1.30.0\n");
        assert_eq!(up.len(), 2);
        assert_eq!((up[0].name.as_str(), up[0].version.as_str()), ("stable-x86_64-pc-windows-msvc", "1.100.1"));
        assert_eq!((up[1].name.as_str(), up[1].version.as_str()), ("rustup", "1.30.0"));
    }

    #[test]
    fn parses_targets_and_components() {
        let t = parse_parts(PartKind::Target, "aarch64-linux-android\nwasm32-unknown-unknown (installed)\nx86_64-pc-windows-msvc (installed)\n");
        assert_eq!(t.len(), 3);
        assert!(!t[0].installed && t[1].installed && t[2].required && !t[1].required);

        let c = parse_parts(
            PartKind::Component,
            "cargo-x86_64-pc-windows-msvc (installed)\nclippy-x86_64-pc-windows-msvc (installed)\nrust-src\nrust-std-aarch64-linux-android\nrust-std-x86_64-pc-windows-msvc (installed)\n",
        );
        let names: Vec<_> = c.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["cargo", "clippy", "rust-src", "rust-std"]);
        assert!(c[0].required && !c[1].required && c[3].required);
    }

    #[test]
    fn part_commands() {
        let args = |c: Command| c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        let c = part_command(PartKind::Target, PartAction::Add, "stable", "wasm32-unknown-unknown").unwrap();
        assert_eq!(args(c), "target add --toolchain stable wasm32-unknown-unknown");
        let c = part_command(PartKind::Component, PartAction::Remove, "nightly", "rust-src").unwrap();
        assert_eq!(args(c), "component remove --toolchain nightly rust-src");
        assert!(part_command(PartKind::Component, PartAction::Remove, "stable", "cargo").is_err());
        assert!(part_command(PartKind::Target, PartAction::Remove, "stable", HOST_TRIPLE).is_err());
        assert!(part_command(PartKind::Target, PartAction::Add, "stable", "--force").is_err());
        assert!(part_command(PartKind::Target, PartAction::Add, "stable;x", "wasm32-unknown-unknown").is_err());
    }

    #[test]
    fn toolchain_names() {
        for ok in ["stable", "beta", "nightly", "nightly-2026-11-01", "1.99.1", "1.99", "stable-x86_64-pc-windows-msvc", "1.99.1-x86_64-pc-windows-msvc"] {
            assert!(valid_toolchain(ok), "{ok}");
        }
        for bad in ["", "stable;x", "nightly-2026-1-01", "1", "1.x.0", "../stable", "stable --force", "custom"] {
            assert!(!valid_toolchain(bad), "{bad}");
        }
    }

    #[test]
    #[ignore = "uses Essenv's Rust and the network"]
    fn live_toolchains() {
        println!("{:?}", toolchains().unwrap());
        let rel = releases().unwrap();
        println!("{} releases, newest {:?}", rel.len(), rel.first());
        println!("updates: {:?}", updates().unwrap());
    }

    /// Starts the real setup, cancels it while rustup-init downloads the toolchain and checks that
    /// nothing is left and the user's environment is untouched.
    #[test]
    #[ignore = "network, downloads part of a toolchain"]
    fn live_setup_cancel() {
        use crate::tasks::{TaskEvent, Tasks};
        use std::sync::{Arc, Mutex, mpsc};
        use std::time::{Duration, Instant};
        assert!(!rustup_exe().is_file(), "already set up");
        let before = (crate::envpath::user_var("RUSTUP_HOME"), crate::envpath::user_var("CARGO_HOME"));
        let tasks = Tasks::default();
        let (tx, rx) = mpsc::channel::<TaskEvent>();
        let tx = Mutex::new(tx);
        let id = tasks.spawn_cancellable_with(&[], Arc::new(move |e| { let _ = tx.lock().unwrap().send(e); }), |ctx| setup(ctx));
        let start = Instant::now();
        let mut cancelled = false;
        loop {
            match rx.recv_timeout(Duration::from_secs(120)).expect("no output") {
                TaskEvent::Output(o) => println!("| {}", o.line),
                TaskEvent::Changed(_) => {}
                TaskEvent::Finished(f) => {
                    println!("finished: {:?}", f.error);
                    assert_eq!(f.error.as_deref(), Some("Cancelled"));
                    break;
                }
            }
            if !cancelled && rustup_home().join("downloads").is_dir() {
                println!("toolchain download started after {:?}, folder exists: {}", start.elapsed(), root().is_dir());
                std::thread::sleep(Duration::from_secs(2));
                tasks.cancel(&id);
                cancelled = true;
            }
        }
        assert!(!root().exists(), "partial install left behind");
        assert!(!paths::downloads_dir().join("rustup-init.exe").exists());
        assert_eq!(before, (crate::envpath::user_var("RUSTUP_HOME"), crate::envpath::user_var("CARGO_HOME")));
    }

    #[test]
    #[ignore = "machine specific"]
    fn finds_build_tools() {
        println!("build tools: {}", build_tools_installed());
    }
}
