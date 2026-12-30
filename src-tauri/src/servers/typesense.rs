//! Typesense: the official Linux build (`typesense-server-<ver>-linux-amd64.tar.gz` from
//! dl.typesense.org; Typesense has no Windows build) in Essenv's WSL distribution `Essenv-Typesense`
//! (decided: its own distribution, like Redis). One version at a time in `/opt/typesense`. A running
//! Typesense is a runner script (a reported server): it starts `typesense-server` as the `typesense`
//! user, prints `@essenv-stats` once a second and stops it with SIGTERM.
//!
//! Typesense always needs an admin API key: a random one is made inside the distribution at install
//! and kept in its config file (`/etc/typesense/typesense-server.ini`, Typesense's own place for it).

use std::fs;
use std::path::PathBuf;
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::ServerSpec;
use super::distro::Distro;
use crate::runtime::{RemoteVersion, Runtime, version_key};
use crate::tasks::TaskCtx;

pub const DISTRO: &str = "Essenv-Typesense";
const D: Distro = Distro::new(DISTRO);
pub const DEFAULT_PORT: u16 = 8108;
const CONF: &str = "/etc/typesense/typesense-server.ini";
const DATA: &str = "/var/lib/typesense";
const LOG: &str = "/var/log/typesense/typesense.log";
const BIN: &str = "/opt/typesense/typesense-server";
const RELEASES: &str = "https://api.github.com/repos/typesense/typesense/releases?per_page=50";

pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join("typesense")
}

fn version_file() -> PathBuf {
    prefix().join("version.txt")
}

pub fn disk_dir() -> PathBuf {
    D.disk_dir()
}

pub fn distro_exists() -> bool {
    D.exists()
}

/// The installed Typesense version, when its distribution exists.
pub fn installed_version() -> Option<String> {
    let v = fs::read_to_string(version_file()).ok()?.trim().to_string();
    (!v.is_empty() && distro_exists()).then_some(v)
}

pub fn config_path() -> PathBuf {
    D.unc(CONF)
}

pub fn data_dir() -> PathBuf {
    D.unc(DATA)
}

pub fn logs() -> Vec<(String, PathBuf)> {
    vec![("typesense.log".into(), D.unc(LOG))]
}

// ------------------------------------------------------------------ versions

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

fn tarball(version: &str) -> String {
    format!("https://dl.typesense.org/releases/{version}/typesense-server-{version}-linux-amd64.tar.gz")
}

/// Stable releases, newest first (`v30.2`, `v29.1`, ... and the older `v0.25.2` style).
fn parse_releases(releases: Vec<Release>) -> Vec<RemoteVersion> {
    let mut out: Vec<RemoteVersion> = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let version = r.tag_name.trim_start_matches('v').to_string();
            crate::validate::is_version(&version).then(|| RemoteVersion { url: tarball(&version), label: "dl.typesense.org".into(), npm: None, sha256: None, version })
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    out
}

pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let releases: Vec<Release> = crate::runtime::http()?.get(RELEASES).send()?.error_for_status()?.json().context("reading Typesense's GitHub releases")?;
    Ok(parse_releases(releases))
}

// ------------------------------------------------------------------ install / remove

const SETUP: &str = r#"set -e
export DEBIAN_FRONTEND=noninteractive
echo "Updating Ubuntu's package lists..."
apt-get update -q
apt-get install -y -q --no-install-recommends ca-certificates procps iproute2
id typesense >/dev/null 2>&1 || useradd --system --home-dir /var/lib/typesense --shell /usr/sbin/nologin typesense
mkdir -p /opt/typesense /etc/typesense /var/lib/typesense /var/log/typesense
chown typesense:typesense /var/lib/typesense /var/log/typesense
"#;

/// Download the tarball on Windows (progress, Cancel; Typesense publishes no checksum, so the
/// sha256 is logged), copy it into the distribution and unpack the server into `/opt/typesense`.
fn install_binary(ctx: &TaskCtx, version: &str) -> Result<()> {
    let url = tarball(version);
    fs::create_dir_all(crate::paths::downloads_dir())?;
    let file = crate::paths::downloads_dir().join(format!("typesense-server-{version}-linux-amd64.tar.gz"));
    (ctx.log)(format!("Downloading Typesense {version}..."));
    let result = (|| -> Result<()> {
        crate::download::download(ctx, &url, &file)?;
        ctx.check()?;
        let sha = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            std::io::copy(&mut fs::File::open(&file)?, &mut h)?;
            h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        tracing::info!("typesense-server {version}: no published checksum, sha256 {sha}");
        (ctx.log)(format!("sha256 {sha} (Typesense publishes no checksum to compare with)"));
        fs::copy(&file, D.unc("/opt/typesense/download.tar.gz")).context("copying Typesense into its distribution")?;
        D.write(
            "/root/.essenv/unpack.sh",
            &format!("set -e\ncd /opt/typesense\ntar -xzf download.tar.gz typesense-server\nrm -f download.tar.gz\nchmod 755 typesense-server\necho \"Typesense {version} is in /opt/typesense.\"\n"),
        )?;
        ctx.run(D.root(&["sh", "/root/.essenv/unpack.sh"]))?;
        fs::create_dir_all(prefix())?;
        fs::write(version_file(), version)?;
        Ok(())
    })();
    let _ = fs::remove_file(&file);
    result
}

/// A random admin API key, made inside the distribution.
fn new_key() -> Result<String> {
    let out = D.run_script("newkey.sh", "head -c 48 /dev/urandom | base64 | tr -d '/+=\\n' | cut -c1-40\n")?;
    let key = out.trim().to_string();
    if key.len() < 32 {
        bail!("could not make an API key");
    }
    Ok(key)
}

/// Create `Essenv-Typesense` and install `version` (the newest when None). Undoes everything when it
/// fails or is cancelled.
pub fn install(ctx: &TaskCtx, version: Option<&str>) -> Result<String> {
    let version = match version {
        Some(v) => v.to_string(),
        None => fetch_versions()?.into_iter().next().context("Typesense lists no release")?.version,
    };
    D.create(ctx)?;
    let result = (|| -> Result<String> {
        D.write("/root/.essenv/setup.sh", SETUP)?;
        ctx.run(D.root(&["sh", "/root/.essenv/setup.sh"]))?;
        ctx.check()?;
        install_binary(ctx, &version)?;
        let config = default_config(free_port(), &new_key()?);
        D.write(CONF, &config)?;
        super::server::remember_port(&Typesense, &config);
        tracing::info!("Typesense {version} installed in {DISTRO}");
        (ctx.log)(format!("Typesense {version} is installed in {DISTRO}."));
        Ok(version.clone())
    })();
    if result.is_err() {
        (ctx.log)(format!("Removing the unfinished {DISTRO}..."));
        let _ = remove();
    }
    result
}

/// Whether Typesense has written data (its `db` folder).
fn has_data() -> bool {
    data_dir().join("db").exists()
}

/// Change to another version. Typesense upgrades its data but cannot read data from a newer
/// version, so going back is refused while there is data.
pub fn change_version(ctx: &TaskCtx, version: &str) -> Result<()> {
    let current = installed_version().context("Typesense is not installed")?;
    if version == current {
        bail!("Typesense {version} is already installed");
    }
    if version_key(version) < version_key(&current) && has_data() {
        bail!("Typesense {current} has written data: {version} cannot read it. Remove the data first (Distribution tab) to go back");
    }
    install_binary(ctx, version)?;
    tracing::info!("Typesense changed from {current} to {version}");
    Ok(())
}

pub fn remove() -> Result<()> {
    D.unregister()?;
    let _ = fs::remove_dir_all(prefix());
    Ok(())
}

/// Delete every collection (the data folder's contents). Typesense must be stopped.
pub fn remove_data() -> Result<()> {
    D.run_script("rmdata.sh", &format!("set -e\nfind {DATA} -mindepth 1 -delete\n"))?;
    tracing::info!("Typesense data removed");
    Ok(())
}

// ------------------------------------------------------------------ config

fn free_port() -> u16 {
    (DEFAULT_PORT..DEFAULT_PORT + 10).find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok()).unwrap_or(DEFAULT_PORT)
}

pub fn default_config(port: u16, key: &str) -> String {
    format!(
        "; Typesense's settings, written by Essenv. Every option:\n\
         ; https://typesense.org/docs/latest/api/server-configuration.html\n\
         [server]\n\
         ; Windows reaches Typesense through WSL's localhost forwarding.\n\
         api-address = 127.0.0.1\n\
         api-port = {port}\n\
         peering-address = 127.0.0.1\n\
         data-dir = {DATA}\n\
         log-dir = /var/log/typesense\n\
         enable-cors = true\n\
         ; The admin API key (Connection tab: show, copy, New key).\n\
         api-key = {key}\n"
    )
}

/// A `key = value` setting (the last one wins).
fn setting<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == name).then(|| v.trim())
        })
        .last()
}

pub fn port_of(text: &str) -> u16 {
    setting(text, "api-port").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT)
}

pub fn key_of(text: &str) -> Option<String> {
    setting(text, "api-key").filter(|k| !k.is_empty()).map(str::to_string)
}

/// The text with `name = value` set: the existing line replaced, else added to [server].
fn with_setting(text: &str, name: &str, value: &str) -> String {
    let mut found = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| match l.split_once('=') {
            Some((k, _)) if k.trim() == name => {
                found = true;
                format!("{name} = {value}")
            }
            _ => l.to_string(),
        })
        .collect();
    if !found {
        match lines.iter().position(|l| l.trim() == "[server]") {
            Some(i) => lines.insert(i + 1, format!("{name} = {value}")),
            None => {
                lines.insert(0, "[server]".into());
                lines.insert(1, format!("{name} = {value}"));
            }
        }
    }
    lines.join("\n") + "\n"
}

fn config_text() -> String {
    fs::read_to_string(config_path()).unwrap_or_default()
}

pub fn current_port() -> u16 {
    port_of(&config_text())
}

pub fn api_key() -> Option<String> {
    key_of(&config_text())
}

/// Replace the API key with a new random one. The caller restarts a running Typesense.
pub fn renew_key() -> Result<()> {
    D.write(CONF, &with_setting(&config_text(), "api-key", &new_key()?))?;
    tracing::info!("Typesense API key replaced");
    Ok(())
}

/// Typesense has no check flag: the text is run on a copy with its own data folder, ports that
/// are free and no log file. Listening on its API port (or still starting after 15 s) = fine; else
/// its errors.
pub fn check_config(text: &str) -> Result<()> {
    if !distro_exists() {
        bail!("Typesense is not installed");
    }
    check_settings(text)?;
    let free =|| std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port());
    let (api, peer) = (free()?, free()?);
    let mut t = text.to_string();
    for (k, v) in [("data-dir", "/tmp/essenv-check/data".to_string()), ("api-port", api.to_string()), ("peering-port", peer.to_string()), ("log-dir", String::new())] {
        t = with_setting(&t, k, &v);
    }
    // An empty log-dir would still be read as a folder: take it out (logs go to the console).
    let t: String = t.lines().filter(|l| !matches!(l.split_once('='), Some((k, v)) if k.trim() == "log-dir" && v.trim().is_empty())).map(|l| format!("{l}\n")).collect();
    D.write("/root/.essenv/check.ini", &t)?;
    // Until it ends (refused: its output says why) or listens on the API port (fine), at most 15 s
    // (still starting then = fine, as before). A fixed wait lost the race on a busy machine.
    let script = format!(
        r#"rm -rf /tmp/essenv-check
mkdir -p /tmp/essenv-check/data
{BIN} --config=/root/.essenv/check.ini >/tmp/essenv-check/out 2>&1 &
pid=$!
port=$(printf '%04X' {api})
code=124
i=0
while [ $i -lt 150 ]; do
  if ! kill -0 $pid 2>/dev/null; then wait $pid; code=$?; [ $code -eq 0 ] && code=1; break; fi
  if grep -Eq ":$port [0-9A-F]+:0000 0A" /proc/net/tcp /proc/net/tcp6 2>/dev/null; then break; fi
  sleep 0.1
  i=$((i+1))
done
kill $pid 2>/dev/null
wait $pid 2>/dev/null
cat /tmp/essenv-check/out
rm -rf /tmp/essenv-check
exit $code
"#
    );
    D.write("/root/.essenv/check.sh", &script)?;
    let out = D.root(&["sh", "/root/.essenv/check.sh"]).stdin(Stdio::null()).output().context("running typesense-server")?;
    // 124: listening, or still starting after 15 s: the file was read without errors.
    if out.status.code() == Some(124) {
        return Ok(());
    }
    bail!("{}", config_errors(&String::from_utf8_lossy(&out.stdout)))
}

/// What Typesense would take silently but Essenv relies on (the check run replaces the ports, and
/// Typesense ignores options it does not know): the ports are port numbers, there is an API key.
fn check_settings(text: &str) -> Result<()> {
    for name in ["api-port", "peering-port"] {
        if let Some(v) = setting(text, name) {
            if !v.parse::<u16>().is_ok_and(|p| p > 0) {
                bail!("{name} = {v}: not a port number (1-65535)");
            }
        }
    }
    if key_of(text).is_none() {
        bail!("api-key is missing: Typesense needs an admin API key");
    }
    Ok(())
}

/// Error lines every start logs while its single-node cluster forms: not a reason.
fn is_noise(line: &str) -> bool {
    line.contains("Node not ready yet") || line.contains("Peer refresh failed")
}

/// Typesense's error lines (glog `E...` lines, or `Error`), else its last lines.
fn config_errors(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty() && !is_noise(l)).collect();
    let errors: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with('E') && l.chars().nth(1).is_some_and(|c| c.is_ascii_digit()) || l.contains("Error") || l.contains("error:")).collect();
    let pick: Vec<&str> = if errors.is_empty() { lines.iter().rev().take(3).rev().copied().collect() } else { errors.into_iter().take(4).collect() };
    if pick.is_empty() { "Typesense refused the file".into() } else { pick.join(" | ") }
}

// ------------------------------------------------------------------ running

const RUNNER: &str = r#"#!/bin/sh
# Written by Essenv on each start. Runs Typesense while Essenv keeps this script running and prints
# its stats once a second ("@essenv-stats <cpu ticks> <memory bytes> <processes> <ports>").
BIN=/opt/typesense/typesense-server
pid=
# Only this run's Typesense: the previous run's runner gets its hang-up a moment after Stop.
stop_own() {
  [ -n "$pid" ] || return 0
  kill -TERM $pid 2>/dev/null || return 0
  for i in $(seq 1 120); do
    kill -0 $pid 2>/dev/null || return 0
    sleep 0.25
  done
}
trap 'stop_own; exit 0' TERM INT HUP
# A Typesense left from an earlier run (Essenv killed) is stopped first.
if pkill -TERM -f "^$BIN" 2>/dev/null; then
  for i in $(seq 1 120); do
    pgrep -f "^$BIN" >/dev/null || break
    sleep 0.25
  done
fi
mkdir -p /var/lib/typesense /var/log/typesense
chown typesense:typesense /var/lib/typesense /var/log/typesense
setpriv --reuid=typesense --regid=typesense --init-groups $BIN --config=/etc/typesense/typesense-server.ini &
pid=$!
sleep 0.5
while :; do
  if ! kill -0 $pid 2>/dev/null; then
    echo "Typesense stopped. The end of its log:" >&2
    tail -n 8 /var/log/typesense/typesense.log >&2
    exit 1
  fi
  set -- $(sed 's/.*) //' /proc/$pid/stat 2>/dev/null) 0 0 0 0 0 0 0 0 0 0 0 0 0
  shift 11
  cpu=$(($1 + $2))
  set -- $(cat /proc/$pid/statm 2>/dev/null) 0 0
  rss=$(($2 * 4096))
  ports=$(ss -Hltnp 2>/dev/null | awk '/typesense/ { k = split($4, a, ":"); print a[k] }' | sort -un | tr '\n' ',')
  echo "@essenv-stats $cpu $rss 1 $ports"
  sleep 1
done
"#;

/// The stop script: SIGTERM (Typesense saves and exits), then wait up to 30 s.
const STOP: &str = r#"#!/bin/sh
BIN=/opt/typesense/typesense-server
pkill -TERM -f "^$BIN" 2>/dev/null || exit 0
for i in $(seq 1 120); do
  pgrep -f "^$BIN" >/dev/null || exit 0
  sleep 0.25
done
exit 1
"#;

pub fn spec(version: &str) -> Result<ServerSpec> {
    if !distro_exists() {
        bail!("Typesense is not installed: install it on the Distribution tab");
    }
    D.write("/root/.essenv/run.sh", RUNNER)?;
    D.write("/root/.essenv/stop.sh", STOP)?;
    // A Typesense left running from before holds the port through WSL's relay: stop it now.
    if crate::wsl::is_running(DISTRO) {
        let _ = D.root(&["sh", "/root/.essenv/stop.sh"]).stdin(Stdio::null()).output();
    }
    let stop: super::StopCommand = Box::new(|_| Some(D.root(&["sh", "/root/.essenv/stop.sh"])));
    let config = config_text();
    super::server::remember_port(&Typesense, &config);
    Ok(ServerSpec {
        id: Runtime::Typesense.slug().into(),
        version: version.into(),
        main: D.root(&["sh", "/root/.essenv/run.sh"]),
        helpers: Vec::new(),
        ports: vec![port_of(&config)],
        stop: Some(stop),
        reported: true,
        log_file: None,
    })
}

/// Why it stopped by itself: its last error lines (glog `E` lines).
pub fn exit_reason() -> Vec<String> {
    let lines = super::tail(&D.unc(LOG), 60);
    let errors: Vec<String> = lines.iter().filter(|l| l.starts_with('E') && l.chars().nth(1).is_some_and(|c| c.is_ascii_digit()) && !is_noise(l)).cloned().collect();
    errors[errors.len().saturating_sub(3)..].to_vec()
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TypesenseStatus {
    pub wsl: bool,
    pub distro: String,
    pub version: Option<String>,
    pub port: u16,
    /// Size of the distribution's disk.
    pub disk_bytes: Option<f64>,
}

pub fn status() -> TypesenseStatus {
    let version = installed_version();
    let port = if version.is_some() { current_port() } else { DEFAULT_PORT };
    TypesenseStatus {
        wsl: crate::wsl::status().installed,
        distro: DISTRO.into(),
        port,
        disk_bytes: fs::metadata(D.disk_dir().join("ext4.vhdx")).ok().map(|m| m.len() as f64),
        version,
    }
}

// ------------------------------------------------------------------ as a server

pub struct Typesense;

impl super::Server for Typesense {
    fn runtime(&self) -> Runtime {
        Runtime::Typesense
    }
    fn config_path(&self) -> PathBuf {
        config_path()
    }
    fn logs(&self) -> Vec<(String, PathBuf)> {
        logs()
    }
    fn prepare(&self, _version: Option<&str>) -> Result<()> {
        Ok(())
    }
    fn config_ports(&self) -> Vec<u16> {
        vec![current_port()]
    }
    fn check_config(&self, _version: &str, text: &str) -> Result<()> {
        check_config(text)
    }
    fn spec(&self, version: &str, _sites: &[crate::config::ServerSite]) -> Result<ServerSpec> {
        spec(version)
    }
    fn exit_reason(&self) -> Vec<String> {
        exit_reason()
    }
    fn wsl(&self) -> Option<super::Wsl> {
        Some(super::Wsl { distro: DISTRO, disk_dir, installed_version, port: Some((port_of, DEFAULT_PORT)) })
    }
    fn data_dir(&self, _version: Option<&str>) -> Option<PathBuf> {
        Some(data_dir())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, prerelease: bool) -> Release {
        Release { tag_name: tag.into(), draft: false, prerelease }
    }

    #[test]
    fn versions_are_stable_tags_with_their_tarball() {
        let v = parse_releases(vec![rel("v29.1", false), rel("v30.2", false), rel("v31.0.rc1", true), rel("v0.25.2", false)]);
        assert_eq!(v.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["30.2", "29.1", "0.25.2"]);
        assert_eq!(v[0].url, "https://dl.typesense.org/releases/30.2/typesense-server-30.2-linux-amd64.tar.gz");
    }

    #[test]
    fn essenvs_config_and_what_is_read_back() {
        let c = default_config(8109, "abc123");
        assert_eq!(port_of(&c), 8109);
        assert_eq!(key_of(&c).as_deref(), Some("abc123"));
        assert!(c.contains("api-address = 127.0.0.1") && c.contains("data-dir = /var/lib/typesense"));
        let renewed = with_setting(&c, "api-key", "new");
        assert_eq!(key_of(&renewed).as_deref(), Some("new"));
        assert_eq!(renewed.matches("api-key").count(), 1);
        let added = with_setting(&c, "peering-port", "9000");
        assert!(added.contains("[server]\npeering-port = 9000\n"));
        assert_eq!(port_of(""), DEFAULT_PORT);
    }

    #[test]
    fn settings_essenv_relies_on_are_checked() {
        let c = default_config(8108, "abc");
        assert!(check_settings(&c).is_ok());
        assert!(check_settings(&c.replace("api-port = 8108", "api-port = notaport")).unwrap_err().to_string().contains("api-port"));
        assert!(check_settings(&with_setting(&c, "peering-port", "70000")).is_err());
        assert!(check_settings(&c.replace("api-key = abc", "api-key =")).unwrap_err().to_string().contains("api-key"));
    }

    #[test]
    fn errors_are_its_error_lines() {
        let out = "I20261210 10:00:00.000 1 typesense_server.cpp:100] Starting Typesense 30.2\nE20261210 10:00:00.100 1 typesense_server_utils.cpp:200] Typesense failed to start. Invalid api-port.\n";
        assert_eq!(config_errors(out), "E20261210 10:00:00.100 1 typesense_server_utils.cpp:200] Typesense failed to start. Invalid api-port.");
    }
}
