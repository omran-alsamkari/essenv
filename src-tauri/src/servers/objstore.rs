//! Object storage servers with an S3 API and a web console: RustFS (its official Windows build) and
//! MinIO (Pigsty's Silo builds). Each one's settings are an env file in `servers\<id>` (`RUSTFS_*=value` lines, the
//! config tab), passed to the server as environment variables. Data and logs live there too, so
//! they survive a version change. The root credentials are the tool's usual defaults (decided) until
//! changed on the Connection tab; changed ones are kept DPAPI-encrypted and passed in the
//! environment, never on the command line or in the env file.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::ServerSpec;
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime, version_key};

pub const DEFAULT_PORT: u16 = 9000;

/// What differs between the object storage servers.
pub struct Flavor {
    pub rt: Runtime,
    /// Prefix of its settings (`RUSTFS_`).
    pub env_prefix: &'static str,
    pub env_file: &'static str,
    pub user_env: &'static str,
    pub password_env: &'static str,
    pub default_user: &'static str,
    pub default_password: &'static str,
    /// Settings that the env file must not hold (Essenv sets them).
    pub reserved: &'static [&'static str],
    /// The settings with the S3 API's and the console's addresses.
    pub address_env: &'static str,
    pub console_env: &'static str,
    pub releases: &'static str,
}

pub const RUSTFS: Flavor = Flavor {
    rt: Runtime::RustFS,
    env_prefix: "RUSTFS_",
    env_file: "rustfs.env",
    user_env: "RUSTFS_ACCESS_KEY",
    password_env: "RUSTFS_SECRET_KEY",
    default_user: "rustfsadmin",
    default_password: "rustfsadmin",
    reserved: &["RUSTFS_VOLUMES", "RUSTFS_ACCESS_KEY", "RUSTFS_SECRET_KEY", "RUSTFS_ACCESS_KEY_FILE", "RUSTFS_SECRET_KEY_FILE", "RUSTFS_OBS_LOG_DIRECTORY"],
    address_env: "RUSTFS_ADDRESS",
    console_env: "RUSTFS_CONSOLE_ADDRESS",
    releases: "https://api.github.com/repos/rustfs/rustfs/releases?per_page=50",
};

/// MinIO from Pigsty's fork Silo (decided: MinIO itself publishes no builds any more). It reads its
/// addresses from `MINIO_ADDRESS` / `MINIO_CONSOLE_ADDRESS` like any other option.
pub const MINIO: Flavor = Flavor {
    rt: Runtime::MinIO,
    env_prefix: "MINIO_",
    env_file: "minio.env",
    user_env: "MINIO_ROOT_USER",
    password_env: "MINIO_ROOT_PASSWORD",
    default_user: "minioadmin",
    default_password: "minioadmin",
    reserved: &[
        "MINIO_VOLUMES",
        "MINIO_ROOT_USER",
        "MINIO_ROOT_PASSWORD",
        "MINIO_ROOT_USER_FILE",
        "MINIO_ROOT_PASSWORD_FILE",
        "MINIO_ACCESS_KEY",
        "MINIO_SECRET_KEY",
        "MINIO_ACCESS_KEY_FILE",
        "MINIO_SECRET_KEY_FILE",
        "MINIO_CONFIG_ENV_FILE",
    ],
    address_env: "MINIO_ADDRESS",
    console_env: "MINIO_CONSOLE_ADDRESS",
    releases: "https://api.github.com/repos/pgsty/silo/releases?per_page=50",
};

pub fn flavor(rt: Runtime) -> &'static Flavor {
    match rt {
        Runtime::RustFS => &RUSTFS,
        Runtime::MinIO => &MINIO,
        _ => unreachable!("not an object storage server: {rt:?}"),
    }
}

impl Flavor {
    pub fn prefix(&self) -> PathBuf {
        crate::paths::data_dir().join("servers").join(self.rt.slug())
    }

    pub fn config_path(&self) -> PathBuf {
        self.prefix().join(self.env_file)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.prefix().join("data")
    }

    fn logs_dir(&self) -> PathBuf {
        self.prefix().join("logs")
    }

    /// What the server prints to its console (Essenv writes it here; not `rustfs.log`, RustFS's own
    /// file name).
    fn console_log(&self) -> PathBuf {
        self.logs_dir().join("console.log")
    }

    /// RustFS's own log: JSON lines, rotated hourly; the newest `rustfs*` file in the logs folder.
    fn own_log(&self) -> PathBuf {
        let newest = fs::read_dir(self.logs_dir())
            .into_iter()
            .flatten()
            .flatten()
            // Not the rotated files it compresses (`.gz`, `.zst`).
            .filter(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                name.starts_with(self.rt.slug()) && !name.ends_with(".gz") && !name.ends_with(".zst")
            })
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .max_by_key(|(t, _)| *t)
            .map(|(_, p)| p);
        newest.unwrap_or_else(|| self.logs_dir().join(format!("{}.log", self.rt.slug())))
    }

    pub fn logs(&self) -> Vec<(String, PathBuf)> {
        match self.rt {
            // RustFS logs only to its own file; its console only shows what comes before that
            // (a refused option, a crash).
            Runtime::RustFS => vec![("rustfs.log".into(), self.own_log()), ("console.log".into(), self.console_log())],
            _ => vec![("console.log".into(), self.console_log())],
        }
    }

    fn credentials_file(&self) -> PathBuf {
        self.prefix().join("credentials.bin")
    }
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

pub fn fetch_versions(rt: Runtime) -> Result<Vec<RemoteVersion>> {
    let f = flavor(rt);
    let releases: Vec<Release> = runtime::http()?.get(f.releases).send()?.error_for_status()?.json().with_context(|| format!("reading {}'s GitHub releases", rt.name()))?;
    Ok(parse_releases(rt, releases))
}

/// Stable releases with the Windows build, newest first.
fn parse_releases(rt: Runtime, releases: Vec<Release>) -> Vec<RemoteVersion> {
    let mut out: Vec<RemoteVersion> = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let (version, asset) = match rt {
                // `rustfs-windows-x86_64-v1.0.7.zip` (the `-latest` copy is the same file).
                Runtime::RustFS => {
                    let version = r.tag_name.trim_start_matches('v').to_string();
                    let asset = r.assets.into_iter().find(|a| a.name == format!("rustfs-windows-x86_64-v{version}.zip"))?;
                    (version, asset)
                }
                // `RELEASE.2026-12-07T07-00-00Z` with `silo_20261207070000.0.0_windows_amd64.zip`,
                // shown as 2026.12.07 (older releases are tarballs of minio.exe: not offered).
                Runtime::MinIO => {
                    let (version, digits) = silo_version(&r.tag_name)?;
                    let asset = r.assets.into_iter().find(|a| a.name == format!("silo_{digits}.0.0_windows_amd64.zip"))?;
                    (version, asset)
                }
                _ => return None,
            };
            crate::validate::is_version(&version).then(|| RemoteVersion {
                url: asset.browser_download_url,
                // The page adds its source (GitHub); no other label.
                label: String::new(),
                sha256: asset.digest.and_then(|d| d.strip_prefix("sha256:").map(str::to_string)),
                npm: None,
                version,
            })
        })
        .collect();
    // Stable sort: of two releases on one day (MinIO), GitHub's newer one (listed first) stays.
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    out.dedup_by(|a, b| a.version == b.version);
    out
}

/// Silo's tag `RELEASE.2026-12-07T07-00-00Z` as (`2026.12.07`, `20261207070000`).
fn silo_version(tag: &str) -> Option<(String, String)> {
    let rest = tag.strip_prefix("RELEASE.")?.strip_suffix('Z')?;
    let (day, time) = rest.split_once('T')?;
    let d: Vec<&str> = day.split('-').collect();
    let t: Vec<&str> = time.split('-').collect();
    let all_digits = |p: &[&str]| p.iter().all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
    if d.len() != 3 || t.len() != 3 || !all_digits(&d) || !all_digits(&t) {
        return None;
    }
    Some((format!("{}.{}.{}", d[0], d[1], d[2]), format!("{}{}", d.concat(), t.concat())))
}

fn exe(rt: Runtime, version: &str) -> Result<PathBuf> {
    let exe = runtime::exe_path(rt, version);
    if !exe.is_file() {
        bail!("{} {version} is not installed", rt.name());
    }
    Ok(exe)
}

// ------------------------------------------------------------------ the env file

/// Essenv's env file: localhost only, the console on, its logs in Essenv's folder.
pub fn default_config(f: &Flavor, port: u16) -> String {
    match f.rt {
        Runtime::RustFS => format!(
            "# RustFS's settings, started by Essenv: one RUSTFS_<NAME>=value per line, passed to RustFS\n\
             # as environment variables. Every option: rustfs.exe server --help, or\n\
             # https://docs.rustfs.com/\n\
             # The access key and secret are not kept here: change them on the Connection tab.\n\
             \n\
             # The S3 API, and the web console (RustFS listens on every network unless told otherwise).\n\
             RUSTFS_ADDRESS=127.0.0.1:{port}\n\
             RUSTFS_CONSOLE_ENABLE=true\n\
             RUSTFS_CONSOLE_ADDRESS=127.0.0.1:{}\n\
             \n\
             # Log level: error (RustFS's default), warn, info, debug.\n\
             RUSTFS_OBS_LOGGER_LEVEL=info\n\
             \n\
             # Essenv turns off RustFS's check for a newer version at start (RUSTFS_CHECK_UPDATE=false).\n",
            port + 1
        ),
        Runtime::MinIO => format!(
            "# MinIO's settings (Silo, Pigsty's MinIO builds), started by Essenv: one MINIO_<NAME>=value per\n\
             # line, passed to MinIO as environment variables. Every option: silo.exe server --help, or\n\
             # https://github.com/pgsty/silo\n\
             # The root user and password are not kept here: change them on the Connection tab.\n\
             \n\
             # The S3 API, and the web console (MinIO listens on every network unless told otherwise).\n\
             MINIO_ADDRESS=127.0.0.1:{port}\n\
             MINIO_CONSOLE_ADDRESS=127.0.0.1:{}\n\
             \n\
             # Essenv turns off MinIO's update checks (MINIO_UPDATE=off).\n",
            port + 1
        ),
        _ => unreachable!(),
    }
}

/// The `KEY=value` settings of an env file (comments and blank lines skipped, quotes around a value
/// taken off), or why a line is wrong.
pub fn parse_env(f: &Flavor, text: &str) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { bail!("line {}: not NAME=value: {line}", n + 1) };
        let k = k.trim();
        if !k.starts_with(f.env_prefix) || k.len() == f.env_prefix.len() || !k.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            bail!("line {}: {k} is not a {}<NAME> setting", n + 1, f.env_prefix);
        }
        if f.reserved.contains(&k) {
            bail!("line {}: {k} is set by Essenv (the access key and secret: Connection tab)", n + 1);
        }
        let v = v.trim();
        let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
        out.push((k.to_string(), v.to_string()));
    }
    Ok(out)
}

fn setting<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// The port of an address (`127.0.0.1:9000`, `:9000`).
fn port_in(addr: &str) -> Option<u16> {
    addr.rsplit(':').next()?.parse().ok()
}

/// The S3 API and console ports of a file (RustFS's defaults when not set).
pub fn ports_of(f: &Flavor, text: &str) -> (u16, u16) {
    let env = parse_env(f, text).unwrap_or_default();
    let (api, console) = (f.address_env, f.console_env);
    (
        setting(&env, api).and_then(port_in).unwrap_or(DEFAULT_PORT),
        setting(&env, console).and_then(port_in).unwrap_or(DEFAULT_PORT + 1),
    )
}

pub fn current_ports(f: &Flavor) -> (u16, u16) {
    ports_of(f, &fs::read_to_string(f.config_path()).unwrap_or_default())
}

/// The first pair of free ports from 9000 (9000/9001, 9010/9011, ...): RustFS and MinIO can run at
/// the same time.
fn free_ports() -> u16 {
    let free = |p: u16| std::net::TcpListener::bind(("127.0.0.1", p)).is_ok();
    (0..10).map(|i| DEFAULT_PORT + i * 10).find(|p| free(*p) && free(p + 1)).unwrap_or(DEFAULT_PORT)
}

/// Make the folders and the env file the first time.
pub fn ensure_prefix(f: &Flavor) -> Result<()> {
    fs::create_dir_all(f.data_dir())?;
    fs::create_dir_all(f.logs_dir())?;
    if !f.config_path().exists() {
        fs::write(f.config_path(), default_config(f, free_ports()))?;
    }
    Ok(())
}

// ------------------------------------------------------------------ credentials

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Credentials {
    pub user: String,
    pub password: String,
}

/// The root credentials: the changed ones, else the tool's defaults.
pub fn credentials(f: &Flavor) -> Credentials {
    super::db::read_password(&f.credentials_file())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| Credentials { user: f.default_user.into(), password: f.default_password.into() })
}

pub fn is_default(f: &Flavor) -> bool {
    !f.credentials_file().exists()
}

/// Save new credentials (None: back to the defaults). The caller restarts a running server.
pub fn set_credentials(f: &Flavor, c: Option<&Credentials>) -> Result<()> {
    if let Some(c) = c {
        let ok = |s: &str| !s.chars().any(|c| c.is_control() || c.is_whitespace());
        if c.user.len() < 3 || c.user.len() > 128 || !ok(&c.user) {
            bail!("The access key (user) is 3 to 128 characters, without spaces");
        }
        if c.password.len() < 8 || c.password.len() > 128 || !ok(&c.password) {
            bail!("The secret (password) is 8 to 128 characters, without spaces");
        }
    }
    fs::create_dir_all(f.prefix())?;
    super::db::write_password(&f.credentials_file(), c.map(|c| serde_json::to_string(c).unwrap_or_default()).as_deref())?;
    tracing::info!("{} credentials {}", f.rt.name(), if c.is_some() { "changed" } else { "back to the defaults" });
    Ok(())
}

// ------------------------------------------------------------------ running

/// The command for a version with these settings. The server's own variables from Windows are
/// dropped, so only the env file (and Essenv) decide.
fn command(f: &Flavor, version: &str, env: &[(String, String)], data: &std::path::Path, logs: &std::path::Path) -> Result<Command> {
    let mut c = proc::command(exe(f.rt, version)?);
    // `vars_os`: `vars` panics on a variable that is not Unicode.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with(f.env_prefix) {
            c.env_remove(k);
        }
    }
    if f.rt == Runtime::RustFS {
        // RustFS asks version.rustfs.com for a newer version on every start; Essenv shows its
        // versions itself. The env file can still turn it back on.
        c.env("RUSTFS_CHECK_UPDATE", "false");
    }
    if f.rt == Runtime::MinIO {
        c.env("MINIO_UPDATE", "off");
    }
    c.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let creds = credentials(f);
    c.env(f.user_env, &creds.user).env(f.password_env, &creds.password).env("NO_COLOR", "1");
    match f.rt {
        Runtime::RustFS => {
            // RustFS splits its data-folder argument on spaces (seen by FlyEnv), and a Windows user
            // folder can have one: it runs in the data folder and is given `.`.
            c.env("RUSTFS_OBS_LOG_DIRECTORY", logs).current_dir(data).args(["server", "."]);
        }
        Runtime::MinIO => {
            // MinIO logs to its console (Essenv writes that to console.log); `--quiet` is not used:
            // it would hide the start-up lines.
            let _ = logs;
            c.current_dir(data).args(["server", "."]);
        }
        _ => unreachable!(),
    }
    Ok(c)
}

/// No check flag: the text is checked line by line, then started on a copy with a throwaway data
/// folder and free ports. Answering within a few seconds = fine (then stopped); else its errors.
pub fn check_config(f: &Flavor, version: &str, text: &str) -> Result<()> {
    let mut env = parse_env(f, text)?;
    for (k, v) in &env {
        if k.ends_with("_ADDRESS") && !k.contains("KMS") && port_in(v).is_none() {
            bail!("{k}={v}: not an address with a port (127.0.0.1:9000)");
        }
    }
    let dir = f.prefix().join(".check");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data"))?;
    let free = || std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port());
    let (api, console) = (free()?, free()?);
    env.retain(|(k, _)| k != f.address_env && k != f.console_env);
    env.push((f.address_env.into(), format!("127.0.0.1:{api}")));
    env.push((f.console_env.into(), format!("127.0.0.1:{console}")));
    let mut c = command(f, version, &env, &dir.join("data"), &dir.join("logs"))?;
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().with_context(|| format!("starting {}", f.rt.name()))?;
    let started = Instant::now();
    let result = loop {
        if child.try_wait()?.is_some() {
            let out = child.wait_with_output()?;
            let text = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
            break Err(anyhow::anyhow!("{}", config_errors(f, &text)));
        }
        if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], api).into(), Duration::from_millis(200)).is_ok() || started.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            break Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    // The killed process may hold its files a moment longer.
    for _ in 0..20 {
        if fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    result
}

/// Its error lines, else its last lines.
fn config_errors(f: &Flavor, output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let errors: Vec<&str> = lines.iter().copied().filter(|l| l.contains("ERROR") || l.contains("FATAL") || l.starts_with("error") || l.starts_with("Error")).collect();
    let pick: Vec<&str> = if errors.is_empty() { lines.iter().rev().take(4).rev().copied().collect() } else { errors.into_iter().take(4).collect() };
    if pick.is_empty() { format!("{} refused the file", f.rt.name()) } else { pick.join(" | ") }
}

pub fn spec(f: &Flavor, version: &str) -> Result<ServerSpec> {
    ensure_prefix(f)?;
    let text = fs::read_to_string(f.config_path())?;
    let env = parse_env(f, &text).with_context(|| format!("{} (fix it on its tab)", f.env_file))?;
    let main = command(f, version, &env, &f.data_dir(), &f.logs_dir())?;
    let (api, console) = ports_of(f, &text);
    Ok(ServerSpec {
        id: f.rt.slug().into(),
        version: version.into(),
        main,
        helpers: Vec::new(),
        ports: vec![api, console],
        // Objects are files written whole per request: ending the process loses nothing written.
        stop: None,
        reported: false,
        log_file: Some(f.console_log()),
    })
}

/// A JSON log line (RustFS: `{"timestamp":..,"level":"INFO","message":..,<fields>}`) as text:
/// `2026-12-10 15:04:27 INFO message field=value ...`, without the source location and thread. Any
/// other line is kept as it is.
pub fn readable_line(line: &str) -> String {
    let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(line) else { return line.to_string() };
    // Some lines have no message, only the error (`{"level":"ERROR","error":"S3Error { .. }"}`).
    let text = |k: &str| o.get(k).and_then(|v| v.as_str());
    let (Some(level), Some((key, message))) = (text("level"), ["message", "error", "err"].into_iter().find_map(|k| Some((k, text(k)?)))) else { return line.to_string() };
    let time = o.get("timestamp").and_then(|v| v.as_str()).map(|t| t.get(..19).unwrap_or(t).replace('T', " ")).unwrap_or_default();
    const SKIP: &[&str] = &["timestamp", "level", "message", "target", "filename", "line_number", "threadName", "threadId", "span", "spans"];
    let fields: Vec<String> = o
        .iter()
        .filter(|(k, _)| !SKIP.contains(&k.as_str()) && k.as_str() != key)
        .filter(|(k, v)| !(k.as_str() == "warning" && v.as_str() == Some(message)))
        .map(|(k, v)| match v {
            serde_json::Value::String(s) => format!("{k}={s}"),
            v => format!("{k}={v}"),
        })
        .collect();
    let mut out = format!("{time} {level} {message}");
    if !fields.is_empty() {
        out.push(' ');
        out.push_str(&fields.join(" "));
    }
    out
}

/// The last lines of each log, JSON lines made readable.
pub fn read_log(path: &std::path::Path, max: usize) -> Vec<String> {
    super::tail(path, max).iter().map(|l| readable_line(l)).collect()
}

/// Why it stopped by itself: the last error lines of its latest run in its own log (the log keeps
/// every run; what it printed to its console is in the status output already).
pub fn exit_reason(f: &Flavor) -> Vec<String> {
    // MinIO writes only to its console, which is the status output's reason already.
    if f.rt != Runtime::RustFS {
        return Vec::new();
    }
    let Some((_, own)) = f.logs().into_iter().next() else { return Vec::new() };
    let all = read_log(&own, 300);
    // Each run starts with RustFS's "local logging state" line.
    let start = all.iter().rposition(|l| l.contains("local logging state")).unwrap_or(0);
    let lines = &all[start..];
    let errors: Vec<String> = lines.iter().filter(|l| l.contains(" ERROR ") || l.starts_with("Error") || l.starts_with("error")).cloned().collect();
    errors[errors.len().saturating_sub(3)..].to_vec()
}

/// Delete the data folder (every bucket and object). The server must be stopped.
pub fn remove_data(f: &Flavor) -> Result<()> {
    let dir = f.data_dir();
    if dir.exists() {
        crate::paths::remove_folder(&dir)?;
    }
    tracing::info!("{} data removed", f.rt.name());
    Ok(())
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ObjstoreStatus {
    pub port: u16,
    pub console_port: u16,
    /// The credentials are the tool's defaults.
    pub default_credentials: bool,
    pub data_dir: String,
}

/// Essenv's S3 client for the server's API port, with its root credentials.
pub fn client(f: &Flavor, on: &super::RunningServer) -> Result<super::s3::Client> {
    let c = credentials(f);
    super::s3::Client::new(on.port(), c.user, c.password)
}

pub fn status(f: &Flavor) -> ObjstoreStatus {
    let (port, console_port) = current_ports(f);
    ObjstoreStatus { port, console_port, default_credentials: is_default(f), data_dir: f.data_dir().display().to_string() }
}

// ------------------------------------------------------------------ as a server

impl super::Server for Flavor {
    fn runtime(&self) -> Runtime {
        self.rt
    }
    fn config_path(&self) -> PathBuf {
        self.config_path()
    }
    fn logs(&self) -> Vec<(String, PathBuf)> {
        self.logs()
    }
    fn prepare(&self, _version: Option<&str>) -> Result<()> {
        ensure_prefix(self)
    }
    fn config_ports(&self) -> Vec<u16> {
        let (api, console) = current_ports(self);
        vec![api, console]
    }
    fn check_config(&self, version: &str, text: &str) -> Result<()> {
        check_config(self, version, text)
    }
    fn spec(&self, version: &str, _sites: &[crate::config::ServerSite]) -> Result<ServerSpec> {
        spec(self, version)
    }
    fn exit_reason(&self) -> Vec<String> {
        exit_reason(self)
    }
    fn data_dir(&self, _version: Option<&str>) -> Option<PathBuf> {
        Some(self.data_dir())
    }
    fn read_log(&self, path: &std::path::Path, max: usize) -> Vec<String> {
        read_log(path, max)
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
            assets: vec![
                Asset { name: asset.into(), browser_download_url: format!("https://github.com/x/{tag}/{asset}"), digest: Some("sha256:abc".into()) },
                Asset { name: "rustfs-windows-x86_64-latest.zip".into(), browser_download_url: "latest".into(), digest: None },
            ],
        }
    }

    #[test]
    fn rustfs_versions_are_stable_releases_with_the_windows_zip() {
        let v = parse_releases(
            Runtime::RustFS,
            vec![
                release("1.0.6", false, "rustfs-windows-x86_64-v1.0.6.zip"),
                release("1.0.7", false, "rustfs-windows-x86_64-v1.0.7.zip"),
                release("1.1.0-alpha.1", true, "rustfs-windows-x86_64-v1.1.0-alpha.1.zip"),
                release("1.0.5", false, "rustfs-linux-x86_64-v1.0.5.zip"),
            ],
        );
        assert_eq!(v.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["1.0.7", "1.0.6"]);
        assert!(v[0].url.ends_with("rustfs-windows-x86_64-v1.0.7.zip"));
        assert_eq!(v[0].sha256.as_deref(), Some("abc"));
    }

    #[test]
    fn minio_versions_are_silo_releases_with_the_windows_zip_shown_as_dates() {
        let v = parse_releases(
            Runtime::MinIO,
            vec![
                release("RELEASE.2026-12-07T07-00-00Z", false, "silo_20261207070000.0.0_windows_amd64.zip"),
                release("RELEASE.2026-12-07T01-00-00Z", false, "silo_20261207010000.0.0_windows_amd64.zip"),
                release("RELEASE.2026-11-12T00-00-00Z", false, "silo_20261112000000.0.0_windows_amd64.zip"),
                release("RELEASE.2026-10-18T00-00-00Z", false, "silo_20261018000000.0.0_windows_amd64.tar.gz"),
                release("RELEASE.2026-08-04T00-00-00Z", false, "minio_20260804000000.0.0_windows_amd64.tar.gz"),
                release("RELEASE.2026-12-09T00-00-00Z", true, "silo_20261209000000.0.0_windows_amd64.zip"),
            ],
        );
        assert_eq!(v.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["2026.12.07", "2026.11.12"]);
        assert!(v[0].url.ends_with("silo_20261207070000.0.0_windows_amd64.zip"));
        assert_eq!(silo_version("RELEASE.2026-12-07T07-00-00Z"), Some(("2026.12.07".into(), "20261207070000".into())));
        assert_eq!(silo_version("v1.2.3"), None);
        assert_eq!(silo_version("RELEASE.2026-1x-07T07-00-00Z"), None);
    }

    #[test]
    fn minios_env_file() {
        let c = default_config(&MINIO, 9010);
        assert_eq!(ports_of(&MINIO, &c), (9010, 9011));
        assert!(!c.contains("MINIO_ROOT_PASSWORD="));
        for bad in ["MINIO_ROOT_PASSWORD=x", "MINIO_CONFIG_ENV_FILE=C:\\x.env", "MINIO_VOLUMES=C:\\d", "RUSTFS_ADDRESS=:1"] {
            assert!(parse_env(&MINIO, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn essenvs_env_file_and_its_ports() {
        let c = default_config(&RUSTFS, 9010);
        assert_eq!(ports_of(&RUSTFS, &c), (9010, 9011));
        let env = parse_env(&RUSTFS, &c).unwrap();
        assert_eq!(setting(&env, "RUSTFS_CONSOLE_ENABLE"), Some("true"));
        assert!(!c.contains("RUSTFS_SECRET_KEY="));
        assert_eq!(ports_of(&RUSTFS, "RUSTFS_ADDRESS=\":9100\"\n"), (9100, 9001));
        assert_eq!(ports_of(&RUSTFS, ""), (9000, 9001));
    }

    #[test]
    fn json_log_lines_become_text() {
        let line = r#"{"timestamp":"2026-12-10T15:04:27.458699+03:00","level":"INFO","message":"Starting RustFS server","event":"server_starting","port":"9000","target":"rustfs::main","filename":"x.rs","line_number":111,"threadName":"rustfs-main","threadId":"ThreadId(2)"}"#;
        assert_eq!(readable_line(line), "2026-12-10 15:04:27 INFO Starting RustFS server event=server_starting port=9000");
        assert_eq!(readable_line("plain text"), "plain text");
        let error = r#"{"timestamp":"2026-12-10T15:36:29.12+03:00","level":"ERROR","error":"S3Error { code: InvalidAccessKeyId }","target":"s3s::ops"}"#;
        assert_eq!(readable_line(error), "2026-12-10 15:36:29 ERROR S3Error { code: InvalidAccessKeyId }");
        let both = r#"{"level":"ERROR","message":"failed to prepare","err":"SignatureDoesNotMatch"}"#;
        assert_eq!(readable_line(both), " ERROR failed to prepare err=SignatureDoesNotMatch");
        assert_eq!(readable_line(r#"{"a":1}"#), r#"{"a":1}"#);
    }

    #[test]
    fn env_file_lines_are_checked() {
        assert!(parse_env(&RUSTFS, "# comment\n\nRUSTFS_REGION=us-east-1\n").is_ok());
        assert!(parse_env(&RUSTFS, "not a setting\n").unwrap_err().to_string().contains("line 1"));
        assert!(parse_env(&RUSTFS, "MINIO_ROOT_USER=x\n").unwrap_err().to_string().contains("RUSTFS_<NAME>"));
        assert!(parse_env(&RUSTFS, "RUSTFS_SECRET_KEY=x\n").unwrap_err().to_string().contains("Connection tab"));
        assert!(parse_env(&RUSTFS, "rustfs_address=x\n").is_err());
    }
}
