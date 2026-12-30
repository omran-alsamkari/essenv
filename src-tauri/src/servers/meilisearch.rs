//! Meilisearch: the official Windows build (one exe per version, from its GitHub releases, sha256
//! checked). Its config.toml, data, dumps and log live in `servers\meilisearch`, so they survive a
//! version change. Analytics are off (Essenv's config.toml). A master key, when set, is kept
//! DPAPI-encrypted and passed in `MEILI_MASTER_KEY`, never on the command line or in config.toml.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::ServerSpec;
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime, version_key};

const RELEASES: &str = "https://api.github.com/repos/meilisearch/meilisearch/releases?per_page=100";
const ASSET: &str = "meilisearch-windows-amd64.exe";
pub const DEFAULT_PORT: u16 = 7700;
const RT: Runtime = Runtime::Meilisearch;
const KEY_ENV: &str = "MEILI_MASTER_KEY";

pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join("meilisearch")
}

pub fn config_path() -> PathBuf {
    prefix().join("config.toml")
}

pub fn data_dir() -> PathBuf {
    prefix().join("data")
}

pub fn dumps_dir() -> PathBuf {
    prefix().join("dumps")
}

fn log_file() -> PathBuf {
    prefix().join("logs").join("meilisearch.log")
}

pub fn logs() -> Vec<(String, PathBuf)> {
    vec![("meilisearch.log".into(), log_file())]
}

fn key_file() -> PathBuf {
    prefix().join("master-key.bin")
}

// ------------------------------------------------------------------ versions

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let releases: Vec<Release> = runtime::http()?.get(RELEASES).send()?.error_for_status()?.json().context("reading Meilisearch's GitHub releases")?;
    Ok(parse_releases(releases))
}

/// Stable releases with the Windows exe, newest first.
fn parse_releases(releases: Vec<Release>) -> Vec<RemoteVersion> {
    let mut out: Vec<RemoteVersion> = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let asset = r.assets.into_iter().find(|a| a.name == ASSET)?;
            let version = r.tag_name.trim_start_matches('v').to_string();
            crate::validate::is_version(&version).then(|| RemoteVersion {
                url: asset.browser_download_url,
                label: "GitHub".into(),
                sha256: asset.digest.and_then(|d| d.strip_prefix("sha256:").map(str::to_string)),
                npm: None,
                version,
            })
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    out
}

fn exe(version: &str) -> Result<PathBuf> {
    let exe = runtime::exe_path(RT, version);
    if !exe.is_file() {
        bail!("Meilisearch {version} is not installed");
    }
    Ok(exe)
}

// ------------------------------------------------------------------ config.toml

/// A path in config.toml: a literal string (backslashes kept as they are), which cannot hold an
/// apostrophe; a path with one is a basic string, with its backslashes doubled.
fn toml_path(p: &Path) -> String {
    let p = p.to_string_lossy();
    if p.contains('\'') { format!("\"{}\"", p.replace('\\', "\\\\")) } else { format!("'{p}'") }
}

/// Essenv's config.toml: where everything lives, localhost only, development mode, no analytics.
pub fn default_config(port: u16) -> String {
    format!(
        "# Meilisearch's settings, started by Essenv. Every option:\n\
         # https://www.meilisearch.com/docs/learn/self_hosted/configure_meilisearch_at_launch\n\
         # The master key is not kept here: set it on the Connection tab.\n\
         \n\
         env = \"development\"\n\
         http_addr = \"127.0.0.1:{port}\"\n\
         db_path = {}\n\
         dump_dir = {}\n\
         snapshot_dir = {}\n\
         \n\
         # Meilisearch sends anonymous usage analytics unless this is set.\n\
         no_analytics = true\n\
         log_level = \"INFO\"\n",
        toml_path(&data_dir()),
        toml_path(&dumps_dir()),
        toml_path(&prefix().join("snapshots")),
    )
}

/// A quoted setting's value (the last line that sets it; a comment after it is left out).
fn setting<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let value = text.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim() == name).last()?.1.trim();
    let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    value[1..].split(quote).next()
}

/// The port of `http_addr` ("127.0.0.1:7700").
pub fn port_of(text: &str) -> u16 {
    setting(text, "http_addr").and_then(|a| a.rsplit(':').next()?.parse().ok()).unwrap_or(DEFAULT_PORT)
}

/// `env = "production"`: Meilisearch then refuses to start without a master key.
fn production(text: &str) -> bool {
    setting(text, "env") == Some("production")
}

pub fn current_port() -> u16 {
    port_of(&fs::read_to_string(config_path()).unwrap_or_default())
}

fn free_port() -> u16 {
    (DEFAULT_PORT..DEFAULT_PORT + 10).find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok()).unwrap_or(DEFAULT_PORT)
}

/// Make the folder and config.toml the first time.
pub fn ensure_prefix() -> Result<()> {
    fs::create_dir_all(prefix())?;
    if !config_path().exists() {
        fs::write(config_path(), default_config(free_port()))?;
    }
    Ok(())
}

/// The command for a version: Meilisearch's own `MEILI_*` variables from Windows are dropped, so
/// only config.toml (and Essenv's key) decide; no colors in the log.
fn command(version: &str) -> Result<Command> {
    let mut c = proc::command(exe(version)?);
    // `vars_os`: `vars` panics on a variable that is not Unicode.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("MEILI_") {
            c.env_remove(k);
        }
    }
    c.env("NO_COLOR", "1").current_dir(prefix());
    Ok(c)
}

/// Meilisearch has no check flag: the text is started on a copy, with a throwaway data folder and
/// a free port. Still running after a few seconds = fine (then stopped); else its error is the reason.
pub fn check_config(version: &str, text: &str) -> Result<()> {
    check_with_key(version, text, master_key().as_deref())
}

fn check_with_key(version: &str, text: &str, key: Option<&str>) -> Result<()> {
    if production(text) && key.is_none() {
        bail!("env = \"production\" needs a master key: set one on the Connection tab first");
    }
    let dir = prefix().join(".check");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let file = dir.join("config.toml");
    fs::write(&file, text)?;
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
    let mut c = command(version)?;
    c.arg("--config-file-path").arg(&file).arg("--db-path").arg(dir.join("data")).arg("--http-addr").arg(format!("127.0.0.1:{port}"))
        .arg("--dump-dir").arg(dir.join("dumps")).arg("--snapshot-dir").arg(dir.join("snapshots")).arg("--no-analytics");
    if let Some(key) = key {
        c.env(KEY_ENV, key);
    }
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("starting Meilisearch")?;
    let started = Instant::now();
    let result = loop {
        if let Some(_status) = child.try_wait()? {
            let out = child.wait_with_output()?;
            let text = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
            break Err(anyhow::anyhow!("{}", config_errors(&text)));
        }
        // Up as soon as it answers on its port.
        if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(200)).is_ok() || started.elapsed() > Duration::from_secs(8) {
            let _ = child.kill();
            let _ = child.wait();
            break Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let _ = fs::remove_dir_all(&dir);
    result
}

/// What Meilisearch said when it refused to start: its `Error:` line(s), else the last lines.
fn config_errors(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    // Its error is a block: "Error: TOML parse error at line 3, column 1", the line, a marker and
    // the reason ("unknown field `bogus`, expected one of ..."): all of it, from the Error line,
    // without the lines that are only the `|` / `^` marker.
    let marker = |l: &&str| l.chars().all(|c| c == '|' || c == '^' || c.is_whitespace());
    let pick: Vec<&str> = match lines.iter().position(|l| l.starts_with("Error") || l.contains(" ERROR ")) {
        Some(i) => lines[i..].iter().take(8).copied().filter(|l| !marker(l)).collect(),
        None => lines.iter().rev().take(3).rev().copied().collect(),
    };
    if pick.is_empty() { "Meilisearch refused the file".into() } else { pick.join(" | ") }
}

// ------------------------------------------------------------------ data versions

/// The version that made the data folder (`data\VERSION`, e.g. "1.60.0").
pub fn data_version() -> Option<String> {
    let v = fs::read_to_string(data_dir().join("VERSION")).ok()?.trim().to_string();
    (!v.is_empty()).then_some(v)
}

#[derive(Debug, PartialEq, Eq)]
enum DataCheck {
    /// No data yet, or made by this version.
    Ready,
    /// Older data: this version upgrades it while starting.
    Upgrade,
}

fn check_data(data: Option<&str>, version: &str) -> Result<DataCheck> {
    let Some(data) = data else { return Ok(DataCheck::Ready) };
    match version_key(data).cmp(&version_key(version)) {
        std::cmp::Ordering::Equal => Ok(DataCheck::Ready),
        std::cmp::Ordering::Less if upgrade_flag(version).is_none() => bail!("The data was made by Meilisearch {data}, and {version} cannot upgrade it (1.13 and newer can). Start {data}, or a newer version than {version}, or remove the data (Connection tab) to start again"),
        std::cmp::Ordering::Less => Ok(DataCheck::Upgrade),
        std::cmp::Ordering::Greater => bail!("The data was made by Meilisearch {data}: {version} cannot open it. Start {data} or newer, or remove the data (Connection tab) to start again"),
    }
}

/// The option that lets a version open older data (without it Meilisearch refuses). A version only
/// knows its own; before 1.13 there is none.
fn upgrade_flag(version: &str) -> Option<&'static str> {
    match version_key(version) {
        v if v >= version_key("1.51") => Some("--upgrade-db"),
        v if v >= version_key("1.13") => Some("--experimental-dumpless-upgrade"),
        _ => None,
    }
}

// ------------------------------------------------------------------ master key

pub fn master_key() -> Option<String> {
    super::db::read_password(&key_file())
}

/// Save (Some) or forget (None) the master key. Meilisearch wants 16 bytes or more.
pub fn set_master_key(key: Option<&str>) -> Result<()> {
    if let Some(k) = key {
        if k.len() < 16 || k.len() > 256 || k.chars().any(|c| c.is_control() || c.is_whitespace()) {
            bail!("A master key is 16 to 256 characters, without spaces");
        }
    } else if production(&fs::read_to_string(config_path()).unwrap_or_default()) {
        bail!("config.toml says env = \"production\": Meilisearch does not start without a master key then. Change it to \"development\" first");
    }
    fs::create_dir_all(prefix())?;
    super::db::write_password(&key_file(), key)?;
    tracing::info!("Meilisearch master key {}", if key.is_some() { "set" } else { "removed" });
    Ok(())
}

// ------------------------------------------------------------------ running

pub fn spec(version: &str) -> Result<ServerSpec> {
    ensure_prefix()?;
    let check = check_data(data_version().as_deref(), version)?;
    let mut main = command(version)?;
    main.arg("--config-file-path").arg(config_path());
    if let Some(flag) = upgrade_flag(version).filter(|_| check == DataCheck::Upgrade) {
        tracing::info!("Meilisearch {version} upgrades data made by {}", data_version().unwrap_or_default());
        main.arg(flag);
    }
    if let Some(key) = master_key() {
        main.env(KEY_ENV, key);
    }
    Ok(ServerSpec {
        id: RT.slug().into(),
        version: version.into(),
        main,
        helpers: Vec::new(),
        ports: vec![current_port()],
        // LMDB keeps what was written: killing the process loses no committed data.
        stop: None,
        reported: false,
        log_file: Some(log_file()),
    })
}

/// Why it stopped by itself: its last error lines.
pub fn exit_reason() -> Vec<String> {
    let lines = super::tail(&log_file(), 60);
    let errors: Vec<String> = lines.iter().filter(|l| l.contains("ERROR") || l.starts_with("Error")).cloned().collect();
    errors[errors.len().saturating_sub(3)..].to_vec()
}

/// Delete the data folder (every index). Meilisearch must be stopped.
pub fn remove_data() -> Result<()> {
    let dir = data_dir();
    if dir.exists() {
        crate::paths::remove_folder(&dir)?;
    }
    tracing::info!("Meilisearch data removed");
    Ok(())
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct MeilisearchStatus {
    pub port: u16,
    pub master_key: bool,
    /// The version that made the data folder.
    pub data_version: Option<String>,
    pub data_dir: String,
    pub dumps_dir: String,
}

pub fn status() -> MeilisearchStatus {
    MeilisearchStatus { port: current_port(), master_key: key_file().exists(), data_version: data_version(), data_dir: data_dir().display().to_string(), dumps_dir: dumps_dir().display().to_string() }
}

// ------------------------------------------------------------------ as a server

pub struct Meilisearch;

impl super::Server for Meilisearch {
    fn runtime(&self) -> Runtime {
        RT
    }
    fn config_path(&self) -> PathBuf {
        config_path()
    }
    fn logs(&self) -> Vec<(String, PathBuf)> {
        logs()
    }
    fn prepare(&self, _version: Option<&str>) -> Result<()> {
        ensure_prefix()
    }
    fn config_ports(&self) -> Vec<u16> {
        vec![current_port()]
    }
    fn check_config(&self, version: &str, text: &str) -> Result<()> {
        check_config(version, text)
    }
    fn spec(&self, version: &str, _sites: &[crate::config::ServerSite]) -> Result<ServerSpec> {
        spec(version)
    }
    fn exit_reason(&self) -> Vec<String> {
        exit_reason()
    }
    fn data_dir(&self, _version: Option<&str>) -> Option<PathBuf> {
        Some(data_dir())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool, asset: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease,
            assets: vec![Asset { name: asset.into(), browser_download_url: format!("https://github.com/x/{tag}/{asset}"), digest: Some("sha256:abc".into()) }],
        }
    }

    #[test]
    fn versions_are_stable_releases_with_the_windows_exe() {
        let v = parse_releases(vec![
            release("v1.59.0", false, ASSET),
            release("v1.61.0-rc.1", true, ASSET),
            release("v1.60.0", false, ASSET),
            release("v1.58.0", false, "meilisearch-linux-amd64"),
        ]);
        assert_eq!(v.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["1.60.0", "1.59.0"]);
        assert_eq!(v[0].sha256.as_deref(), Some("abc"));
    }

    #[test]
    fn essenvs_config_and_its_port() {
        let c = default_config(7701);
        assert_eq!(port_of(&c), 7701);
        assert!(c.contains("no_analytics = true") && c.contains("env = \"development\"") && !c.contains("master_key"));
        assert!(c.contains(&format!("db_path = {}", toml_path(&data_dir()))));
        assert_eq!(toml_path(Path::new(r"C:\Users\Sam\data")), r"'C:\Users\Sam\data'");
        assert_eq!(toml_path(Path::new(r"C:\Users\O'Neil")), r#""C:\\Users\\O'Neil""#);
        assert_eq!(port_of("http_addr = '0.0.0.0:7800'\n"), 7800);
        assert_eq!(port_of(""), DEFAULT_PORT);
    }

    #[test]
    fn production_needs_a_master_key() {
        assert!(!production(&default_config(7700)));
        assert!(production("env = 'production' # live\n") && !production("# env = \"production\"\nenv = \"development\"\n"));
        let e = check_with_key("0.0.0", "env = \"production\"\n", None).unwrap_err().to_string();
        assert!(e.contains("Connection tab"), "{e}");
    }

    /// Runs the installed Meilisearch on a copy: `cargo test --lib production_live -- --ignored`.
    #[test]
    #[ignore = "needs an installed Meilisearch"]
    fn production_live() {
        let v = runtime::installed_versions(RT).into_iter().next().expect("no Meilisearch installed");
        let text = default_config(7700).replace("\"development\"", "\"production\"");
        check_with_key(&v, &text, Some("essenv-test-key-0123456789")).unwrap();
        assert!(check_with_key(&v, &format!("{text}bogus = 1\n"), Some("essenv-test-key-0123456789")).is_err());
    }

    #[test]
    fn data_from_another_version() {
        assert_eq!(check_data(None, "1.60.0").unwrap(), DataCheck::Ready);
        assert_eq!(check_data(Some("1.60.0"), "1.60.0").unwrap(), DataCheck::Ready);
        assert_eq!(check_data(Some("1.52.4"), "1.60.0").unwrap(), DataCheck::Upgrade);
        assert!(check_data(Some("1.11.3"), "1.12.0").unwrap_err().to_string().contains("cannot upgrade it"));
        assert_eq!(["1.12.8", "1.13.0", "1.50.0", "1.51.0", "1.60.0"].map(upgrade_flag), [None, Some("--experimental-dumpless-upgrade"), Some("--experimental-dumpless-upgrade"), Some("--upgrade-db"), Some("--upgrade-db")]);
        assert!(check_data(Some("1.60.0"), "1.59.0").unwrap_err().to_string().contains("made by Meilisearch 1.60.0"));
    }

    #[test]
    fn errors_are_its_error_lines() {
        let out = "Error: TOML parse error at line 15, column 1\n   |\n15 | bogus_option = 1\n   | ^^^^^^^^^^^^\nunknown field `bogus_option`, expected one of `db_path`\n";
        assert_eq!(config_errors(out), "Error: TOML parse error at line 15, column 1 | 15 | bogus_option = 1 | unknown field `bogus_option`, expected one of `db_path`");
        assert_eq!(config_errors(""), "Meilisearch refused the file");
    }
}
