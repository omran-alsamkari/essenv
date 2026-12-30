//! Redis: the official Linux build from Redis's own apt repository (`packages.redis.io`), in
//! Essenv's WSL distribution `Essenv-Redis` (decided: Redis has no official Windows build, and the
//! user wants the official one rather than a Windows port).
//!
//! One version at a time (apt), installed pinned and held. Essenv writes its own
//! `/etc/redis/redis.conf` (the package's is kept as `redis.conf.dist`), and a running Redis is a
//! runner script in the distribution (a reported server, like OpenLiteSpeed): it starts
//! `redis-server` as the `redis` user, prints `@essenv-stats` once a second and stops Redis with SIGTERM
//! (Redis saves its snapshot first, like SHUTDOWN) when Essenv stops it. Windows reaches it on 127.0.0.1 through WSL's
//! localhost forwarding.

use std::fs;
use std::path::PathBuf;
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

use super::ServerSpec;
use super::distro::Distro;
use crate::proc;
use crate::runtime::{RemoteVersion, Runtime, version_key};
use crate::tasks::TaskCtx;

pub const DISTRO: &str = "Essenv-Redis";
const D: Distro = Distro::new(DISTRO);
pub const DEFAULT_PORT: u16 = 6379;
const CONF: &str = "/etc/redis/redis.conf";
const DATA: &str = "/var/lib/redis";
const LOG: &str = "/var/log/redis/redis-server.log";
const PACKAGES: &str = "https://packages.redis.io/deb/dists/noble/main/binary-amd64/Packages";

/// Essenv's folder for Redis: the installed version.
pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join("redis")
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

/// The installed Redis version, when its distribution exists.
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
    vec![("redis-server.log".into(), D.unc(LOG))]
}

// ------------------------------------------------------------------ versions

/// One build in the repository's Packages list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Build {
    /// "8.12.2"
    version: String,
    /// apt's full version: "6:8.12.2-1rl1~noble1".
    apt: String,
}

/// `redis-server` builds in the repository's Packages list, newest first; a version built twice
/// (`-1rl1`, `-1rl2`) keeps its newest build.
fn parse_packages(text: &str) -> Vec<Build> {
    let mut out: Vec<Build> = Vec::new();
    for stanza in text.split("\n\n") {
        let field = |name: &str| stanza.lines().find_map(|l| l.strip_prefix(name).map(|v| v.trim().to_string()));
        if field("Package:").as_deref() != Some("redis-server") {
            continue;
        }
        let Some(apt) = field("Version:") else { continue };
        let Some(version) = upstream(&apt) else { continue };
        out.push(Build { version, apt });
    }
    out.sort_by(|a, b| version_key(&b.version).cmp(&version_key(&a.version)).then_with(|| version_key(&b.apt).cmp(&version_key(&a.apt))));
    out.dedup_by(|a, b| a.version == b.version);
    out
}

/// Redis's own version in apt's: "6:8.12.2-1rl1~noble1" is "8.12.2".
fn upstream(apt: &str) -> Option<String> {
    let version = apt.split_once(':').map_or(apt, |(_, v)| v).split('-').next().unwrap_or_default();
    (!version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.')).then(|| version.to_string())
}

fn builds() -> Result<Vec<Build>> {
    let text = crate::runtime::http()?.get(PACKAGES).send()?.error_for_status()?.text().context("reading Redis's package list")?;
    Ok(parse_packages(&text))
}

/// For the Versions list: every Redis release the repository has for Ubuntu 24.04.
pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    Ok(builds()?
        .into_iter()
        .map(|b| RemoteVersion { version: b.version, url: PACKAGES.into(), label: String::new(), npm: None, sha256: None })
        .collect())
}

fn apt_version(version: &str) -> Result<String> {
    builds()?.into_iter().find(|b| b.version == version).map(|b| b.apt).with_context(|| format!("Redis {version} is not in Redis's repository"))
}

// ------------------------------------------------------------------ install / remove

/// The repository (signed with Redis's key), and no service starts while apt installs (no
/// systemd here: the package's init script would start a Redis of its own).
const SETUP: &str = r#"set -e
export DEBIAN_FRONTEND=noninteractive
printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d
chmod +x /usr/sbin/policy-rc.d
echo "Updating Ubuntu's package lists..."
apt-get update -q
apt-get install -y -q --no-install-recommends ca-certificates curl gpg procps iproute2
echo "Adding Redis's package repository..."
curl -fsSL https://packages.redis.io/gpg | gpg --dearmor --yes -o /usr/share/keyrings/redis-archive-keyring.gpg
echo "deb [signed-by=/usr/share/keyrings/redis-archive-keyring.gpg] https://packages.redis.io/deb noble main" > /etc/apt/sources.list.d/redis.list
apt-get update -q
"#;

/// Install (or change to) one pinned version of redis-server and redis-tools and hold them, so an
/// Ubuntu upgrade never moves Redis.
fn install_version_script(apt: &str) -> String {
    format!(
        r#"set -e
export DEBIAN_FRONTEND=noninteractive
apt-mark unhold redis-server redis-tools >/dev/null 2>&1 || true
# Finish what a change that was cut off left half done (apt refuses to work until then).
dpkg --force-confdef --force-confold --configure -a
echo "Installing Redis {apt}..."
# Keep Essenv's redis.conf: without a terminal, dpkg's question about a changed config file stops apt.
apt-get install -y -q --allow-downgrades --no-install-recommends -o DPkg::Lock::Timeout=60 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold redis-server={apt} redis-tools={apt}
apt-mark hold redis-server redis-tools >/dev/null
pkill -x redis-server >/dev/null 2>&1 || true
[ -e {CONF}.dist ] || cp {CONF} {CONF}.dist
redis-server --version
"#
    )
}

/// After a change that failed or was cancelled: wait for an apt that is still ending, finish the
/// packages it left half configured, hold them again, and print the version that is there now.
const REPAIR: &str = r#"set -e
export DEBIAN_FRONTEND=noninteractive
for i in $(seq 30); do
  pgrep -x 'apt-get|dpkg' >/dev/null || break
  sleep 1
done
dpkg --force-confdef --force-confold --configure -a >&2
apt-mark hold redis-server redis-tools >/dev/null 2>&1 || true
pkill -x redis-server >/dev/null 2>&1 || true
dpkg-query -f '${Version}' -W redis-server
"#;

/// Create `Essenv-Redis` and install `version` in it (the newest when None). Undoes everything when
/// it fails or is cancelled.
pub fn install(ctx: &TaskCtx, version: Option<&str>) -> Result<String> {
    let build = match version {
        Some(v) => Build { version: v.to_string(), apt: apt_version(v)? },
        None => builds()?.into_iter().next().context("Redis's repository lists no version")?,
    };
    D.create(ctx)?;
    let result = (|| -> Result<String> {
        D.write("/root/.essenv/setup.sh", SETUP)?;
        ctx.run(D.root(&["sh", "/root/.essenv/setup.sh"]))?;
        ctx.check()?;
        install_pinned(ctx, &build)?;
        let config = default_config(free_port());
        D.write(CONF, &config)?;
        super::server::remember_port(&Redis, &config);
        tracing::info!("Redis {} installed in {DISTRO}", build.version);
        (ctx.log)(format!("Redis {} is installed in {DISTRO}.", build.version));
        Ok(build.version.clone())
    })();
    if result.is_err() {
        (ctx.log)(format!("Removing the unfinished {DISTRO}..."));
        let _ = remove();
    }
    result
}

fn install_pinned(ctx: &TaskCtx, build: &Build) -> Result<()> {
    D.write("/root/.essenv/install.sh", &install_version_script(&build.apt))?;
    ctx.run(D.root(&["sh", "/root/.essenv/install.sh"]))?;
    fs::create_dir_all(prefix())?;
    fs::write(version_file(), &build.version)?;
    Ok(())
}

/// The files Redis keeps its keys in: snapshots (`dump.rdb`) and the append-only files (`appendonlydir`,
/// or one `.aof` file of an old Redis).
fn is_data_file(name: &str) -> bool {
    name == "appendonlydir" || name.ends_with(".rdb") || name.ends_with(".aof")
}

/// The first of them in the data folder.
fn data_file() -> Option<String> {
    fs::read_dir(data_dir()).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok()).find(|n| is_data_file(n))
}

/// Change the installed Redis to `version` (newer or older). An older one cannot read data written by
/// a newer Redis, so going back is refused while there is any.
pub fn change_version(ctx: &TaskCtx, version: &str) -> Result<()> {
    let current = installed_version().context("Redis is not installed")?;
    if version == current {
        bail!("Redis {version} is already installed");
    }
    if version_key(version) < version_key(&current) {
        if let Some(file) = data_file() {
            bail!("Redis {current} wrote the data ({file}): Redis {version} cannot read it. Remove the data first (Distribution tab) to go back");
        }
    }
    let build = Build { version: version.to_string(), apt: apt_version(version)? };
    if let Err(e) = install_pinned(ctx, &build) {
        (ctx.log)("Putting Redis's packages in order...".into());
        match D.run_script("repair.sh", REPAIR).map(|out| upstream(out.trim())) {
            Ok(Some(now)) => {
                fs::write(version_file(), &now)?;
                (ctx.log)(format!("Redis {now} is installed."));
            }
            Ok(None) => tracing::warn!("Redis: no installed version after a change that failed"),
            Err(r) => tracing::warn!("Redis's packages could not be put in order: {r:#}"),
        }
        return Err(e);
    }
    (ctx.log)(format!("Redis {version} is installed."));
    tracing::info!("Redis changed from {current} to {version}");
    Ok(())
}

/// Delete the distribution (Redis, its config and data) and Essenv's folder for it.
pub fn remove() -> Result<()> {
    D.unregister()?;
    let _ = fs::remove_dir_all(prefix());
    Ok(())
}

/// Delete the snapshot and AOF files (every key in every database). Redis must be stopped.
pub fn remove_data() -> Result<()> {
    D.run_script("rmdata.sh", &format!("set -e\nrm -rf {DATA}/*.rdb {DATA}/appendonlydir {DATA}/*.aof\n"))?;
    tracing::info!("Redis data removed");
    Ok(())
}

// ------------------------------------------------------------------ redis.conf

/// The first free port of 6379..6388 on Windows' localhost (where Redis is reached).
fn free_port() -> u16 {
    (DEFAULT_PORT..DEFAULT_PORT + 10).find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok()).unwrap_or(DEFAULT_PORT)
}

/// Essenv's redis.conf: only what differs from Redis's defaults, plus what Essenv relies on.
pub fn default_config(port: u16) -> String {
    format!(
        "# Written by Essenv. Redis's own full example is redis.conf.dist next to this file.\n\
         # Every setting: https://redis.io/docs/latest/operate/oss_and_stack/management/config/\n\
         \n\
         # Windows reaches Redis through WSL's localhost forwarding.\n\
         bind 127.0.0.1 -::1\n\
         port {port}\n\
         protected-mode yes\n\
         \n\
         # Essenv runs Redis in the foreground and stops it with SIGTERM (it saves first, like SHUTDOWN).\n\
         daemonize no\n\
         supervised no\n\
         \n\
         dir {DATA}\n\
         logfile {LOG}\n\
         loglevel notice\n\
         databases 16\n\
         \n\
         # Snapshots (dump.rdb): after 1 hour and 1 change, 5 minutes and 100, 1 minute and 10000.\n\
         save 3600 1 300 100 60 10000\n\
         appendonly no\n\
         \n\
         # No password (Redis only listens on 127.0.0.1). Set one on the Connection tab.\n"
    )
}

/// The port and password a redis.conf sets (the last one wins, like Redis reads it).
fn setting<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (k, v) = l.split_once(char::is_whitespace)?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().trim_matches('"'))
        })
        .last()
}

pub fn port_of(text: &str) -> u16 {
    setting(text, "port").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT)
}

pub fn password_of(text: &str) -> Option<String> {
    setting(text, "requirepass").filter(|p| !p.is_empty()).map(str::to_string)
}

fn config_text() -> String {
    fs::read_to_string(config_path()).unwrap_or_default()
}

pub fn current_port() -> u16 {
    port_of(&config_text())
}

pub fn password() -> Option<String> {
    password_of(&config_text())
}

/// A password Redis's config file can hold without quoting: printable, no spaces or quotes.
fn check_password(pw: &str) -> Result<()> {
    crate::servers::db::check_password(pw)?;
    if pw.chars().any(|c| c.is_whitespace() || "\"'\\".contains(c)) {
        bail!("Use a password without spaces, quotes or backslashes");
    }
    Ok(())
}

/// redis.conf with `requirepass` set to `password` (None: taken out), the rest unchanged.
pub fn with_password(text: &str, password: Option<&str>) -> String {
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim_start().to_ascii_lowercase().starts_with("requirepass"))
        .map(str::to_string)
        .collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if let Some(p) = password {
        lines.push(format!("requirepass \"{p}\""));
    }
    lines.join("\n") + "\n"
}

/// Set or remove the password in redis.conf. The caller restarts a running Redis.
pub fn set_password(password: Option<&str>) -> Result<()> {
    if let Some(p) = password {
        check_password(p)?;
    }
    D.write(CONF, &with_password(&config_text(), password))?;
    tracing::info!("Redis password {}", if password.is_some() { "set" } else { "removed" });
    Ok(())
}

/// Redis has no config check flag, but stops at once with `FATAL CONFIG FILE ERROR` on a bad file.
/// So the text is tried with Redis's own parser: started on a copy with no port and no snapshot,
/// it either fails within a moment (refused) or is still running (fine, then stopped).
pub fn check_config(text: &str) -> Result<()> {
    if !distro_exists() {
        bail!("Redis is not installed");
    }
    let tmp = "/root/.essenv/check.conf";
    D.write(tmp, &format!("{}\n# Essenv's check: no port, no files.\nport 0\nsave \"\"\nappendonly no\ndaemonize no\nlogfile \"\"\ndir /tmp\n", text.trim_end()))?;
    let out = D.root(&["timeout", "2", "redis-server", tmp]).stdin(Stdio::null()).output().context("running redis-server")?;
    // 124: still running when the timeout ended it, so the file was read without errors.
    if out.status.code() == Some(124) {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    bail!("{}", config_errors(&text))
}

/// The lines of Redis's config error that say what is wrong.
fn config_errors(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("***") && !l.contains("FATAL CONFIG FILE ERROR")).collect();
    if lines.is_empty() { "redis-server refused the file".to_string() } else { lines.join(" | ") }
}

// ------------------------------------------------------------------ running

const RUNNER: &str = r#"#!/bin/sh
# Written by Essenv on each start. Runs Redis while Essenv keeps this script running and prints its
# stats once a second ("@essenv-stats <cpu ticks> <memory bytes> <processes> <ports>").
# Redis treats SIGTERM like SHUTDOWN (saves its snapshot, logs "ready to exit"): no password or
# port needed, so a redis.conf changed while it runs never keeps it from stopping.
pid=
# Only this run's Redis: the runner of the previous run gets its hang-up a moment after Essenv
# stopped it, and must not stop the Redis that the next start has just launched.
stop_own() {
  [ -n "$pid" ] || return 0
  kill -TERM $pid 2>/dev/null || return 0
  for i in $(seq 1 60); do
    kill -0 $pid 2>/dev/null || return 0
    sleep 0.25
  done
}
trap 'stop_own; exit 0' TERM INT HUP
# A Redis left from an earlier run (Essenv killed) is stopped cleanly first.
if pkill -TERM -x redis-server 2>/dev/null; then
  for i in $(seq 1 60); do
    pgrep -x redis-server >/dev/null || break
    sleep 0.25
  done
fi
mkdir -p /var/log/redis /var/lib/redis /run/redis
chown redis:redis /var/log/redis /var/lib/redis /run/redis
# setpriv runs redis-server itself as the redis user (runuser would stay as its parent), so $pid
# is Redis: its stats, and the one process the trap stops.
setpriv --reuid=redis --regid=redis --init-groups redis-server /etc/redis/redis.conf &
pid=$!
sleep 0.5
while :; do
  if ! kill -0 $pid 2>/dev/null; then
    echo "Redis stopped. The end of its log:" >&2
    tail -n 8 /var/log/redis/redis-server.log >&2
    exit 1
  fi
  set -- $(sed 's/.*) //' /proc/$pid/stat 2>/dev/null) 0 0 0 0 0 0 0 0 0 0 0 0 0
  shift 11
  cpu=$(($1 + $2))
  set -- $(cat /proc/$pid/statm 2>/dev/null) 0 0
  rss=$(($2 * 4096))
  ports=$(ss -Hltnp 2>/dev/null | awk '/redis-server/ { k = split($4, a, ":"); print a[k] }' | sort -un | tr '\n' ',')
  echo "@essenv-stats $cpu $rss 1 $ports"
  sleep 1
done
"#;

/// The stop script: SIGTERM, which Redis handles like SHUTDOWN (snapshot saved first), then wait
/// up to 15 s for it to end.
const STOP: &str = r#"#!/bin/sh
pkill -TERM -x redis-server 2>/dev/null || exit 0
for i in $(seq 1 60); do
  pgrep -x redis-server >/dev/null || exit 0
  sleep 0.25
done
exit 1
"#;

pub fn spec(version: &str) -> Result<ServerSpec> {
    if !distro_exists() {
        bail!("Redis is not installed: install it on the Distribution tab");
    }
    D.write("/root/.essenv/run.sh", RUNNER)?;
    D.write("/root/.essenv/stop.sh", STOP)?;
    // A Redis left running from before (Essenv killed) holds the port through WSL's relay, and the
    // port check comes before the runner: stop it cleanly now.
    if crate::wsl::is_running(DISTRO) {
        let _ = D.root(&["sh", "/root/.essenv/stop.sh"]).stdin(Stdio::null()).output();
    }
    if !config_path().exists() {
        D.write(CONF, &default_config(free_port()))?;
    }
    let stop: super::StopCommand = Box::new(|_| Some(D.root(&["sh", "/root/.essenv/stop.sh"])));
    let config = config_text();
    super::server::remember_port(&Redis, &config);
    Ok(ServerSpec {
        id: Runtime::Redis.slug().into(),
        version: version.into(),
        main: D.root(&["sh", "/root/.essenv/run.sh"]),
        helpers: Vec::new(),
        ports: vec![port_of(&config)],
        stop: Some(stop),
        reported: true, log_file: None,
    })
}

/// Why Redis stopped by itself: the last warnings / errors of its log (`#` level lines).
pub fn exit_reason() -> Vec<String> {
    let lines = super::tail(&D.unc(LOG), 40);
    let found: Vec<String> = lines.iter().filter(|l| l.contains(" # ")).map(|l| l.split(" # ").nth(1).unwrap_or(l).to_string()).collect();
    found[found.len().saturating_sub(3)..].to_vec()
}

/// A terminal with redis-cli connected (the password read inside the distribution).
pub fn open_shell(on: &super::RunningServer) -> Result<()> {
    if !distro_exists() {
        bail!("Redis is not installed");
    }
    D.write(
        "/root/.essenv/shell.sh",
        "#!/bin/sh\nCONF=/etc/redis/redis.conf\nexport REDISCLI_AUTH=$(awk 'tolower($1)==\"requirepass\" { gsub(/\"/, \"\", $2); p = $2 } END { print p }' $CONF)\nexec redis-cli -p \"$1\"\n",
    )?;
    let mut c = proc::command("cmd");
    c.args(["/C", "start", "Redis (redis-cli)", "wsl.exe", "--distribution", DISTRO, "--user", "root", "--exec", "sh", "/root/.essenv/shell.sh", &on.port().to_string()]);
    proc::in_terminal(&mut c).spawn().context("opening a terminal")?;
    Ok(())
}

/// What the Connection and Distribution tabs show.
#[derive(Debug, Clone, Serialize, Type)]
pub struct RedisStatus {
    /// WSL itself is installed.
    pub wsl: bool,
    pub distro: String,
    pub version: Option<String>,
    pub port: u16,
    pub password: bool,
    /// Size of the distribution's disk.
    pub disk_bytes: Option<f64>,
}

pub fn status() -> RedisStatus {
    let version = installed_version();
    let text = if version.is_some() { config_text() } else { String::new() };
    let disk = D.disk_dir().join("ext4.vhdx");
    RedisStatus {
        wsl: crate::wsl::status().installed,
        distro: DISTRO.into(),
        port: if text.is_empty() { DEFAULT_PORT } else { port_of(&text) },
        password: password_of(&text).is_some(),
        disk_bytes: fs::metadata(disk).ok().map(|m| m.len() as f64),
        version,
    }
}

// ------------------------------------------------------------------ as a server

pub struct Redis;

impl super::Server for Redis {
    fn runtime(&self) -> Runtime {
        Runtime::Redis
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

    #[test]
    fn reads_redis_version_out_of_apts() {
        assert_eq!(upstream("6:8.12.2-1rl1~noble1").as_deref(), Some("8.12.2"));
        assert_eq!(upstream("8.6.0-1").as_deref(), Some("8.6.0"));
        assert_eq!(upstream("5:7.0~rc1-1"), None);
        assert_eq!(upstream(""), None);
    }

    #[test]
    fn snapshots_and_append_only_files_are_data() {
        for name in ["dump.rdb", "keys.rdb", "appendonlydir", "appendonly.aof"] {
            assert!(is_data_file(name), "{name}");
        }
        assert!(!is_data_file("redis.log") && !is_data_file("nodes.conf"));
    }

    const PACKAGES_SAMPLE: &str = "Package: redis-server\nVersion: 6:8.10.0-1rl1~noble1\nArchitecture: amd64\n\nPackage: redis-server\nVersion: 6:8.12.2-1rl1~noble1\n\nPackage: redis-tools\nVersion: 6:8.12.2-1rl1~noble1\n\nPackage: redis-server\nVersion: 6:8.10.0-1rl2~noble1\n\nPackage: redis-server\nVersion: 6:8.12.1-1rl1~noble1\n\nPackage: redis\nVersion: 6:8.12.2-1rl1~noble1\n";

    #[test]
    fn versions_come_from_the_packages_list() {
        let b = parse_packages(PACKAGES_SAMPLE);
        let v: Vec<&str> = b.iter().map(|x| x.version.as_str()).collect();
        assert_eq!(v, ["8.12.2", "8.12.1", "8.10.0"]);
        assert_eq!(b[0].apt, "6:8.12.2-1rl1~noble1");
        // Built twice: the newer build.
        assert_eq!(b[2].apt, "6:8.10.0-1rl2~noble1");
    }

    #[test]
    fn essenvs_config_and_what_is_read_back() {
        let c = default_config(6380);
        assert_eq!(port_of(&c), 6380);
        assert_eq!(password_of(&c), None);
        assert!(c.contains("bind 127.0.0.1 -::1") && c.contains("daemonize no") && c.contains("dir /var/lib/redis"));
        let with = with_password(&c, Some("s3cret!"));
        assert_eq!(password_of(&with).as_deref(), Some("s3cret!"));
        assert_eq!(port_of(&with), 6380);
        let again = with_password(&with, Some("other"));
        assert_eq!(again.matches("requirepass").count(), 1);
        let without = with_password(&again, None);
        assert_eq!(password_of(&without), None);
        assert!(without.contains("port 6380"));
        // The last setting wins, as in Redis.
        assert_eq!(port_of("port 6379\nport 7000\n"), 7000);
    }

    #[test]
    fn passwords_must_fit_the_config_file() {
        assert!(check_password("Good-pass_123!").is_ok());
        for bad in ["has space", "q\"uote", "back\\slash", "single'q", ""] {
            assert!(check_password(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn config_errors_are_plain_text() {
        let out = "\n*** FATAL CONFIG FILE ERROR (Redis 8.12.2) ***\nReading the configuration file, at line 3\n>>> 'not_a_real_option_e2e 1'\nBad directive or wrong number of arguments\n";
        assert_eq!(config_errors(out), "Reading the configuration file, at line 3 | >>> 'not_a_real_option_e2e 1' | Bad directive or wrong number of arguments");
    }

    #[test]
    #[ignore = "network"]
    fn live_packages_list() {
        let b = builds().unwrap();
        assert!(b.len() > 10 && version_key(&b[0].version) >= version_key("8.12.2"), "{:?}", &b[..3]);
    }
}
