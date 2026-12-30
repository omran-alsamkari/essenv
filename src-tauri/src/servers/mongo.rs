//! MongoDB: only `mongod.exe` out of MongoDB's official Windows zip (52 of its 996 MB, fetched with
//! HTTP range requests; the rest is debug symbols and mongos), versions from
//! `downloads.mongodb.org/current.json`. Run with Essenv's `mongod.cfg` in `<data>\servers\mongodb`;
//! each major has its own data folder (`data-9`), an empty folder MongoDB fills on its first start.
//!
//! The shell `mongosh` is a separate download (GitHub releases of mongodb-js/mongosh), shared by
//! all versions in `tools\mongosh` and removed with the last version. Databases, users, the clean
//! stop and Open shell go through it; the root password (if one is set) is passed in an environment
//! variable and read by the script, never on the command line.
//!
//! Logins: none until a root password is set. Set root password makes the `root` user (role root)
//! and starts mongod with `--auth` from then on (a restart); Remove root password drops it again.

use std::cell::Cell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::Value;

use super::database::{Control, DatabaseInfo, DatabaseServer, OtherData};
use super::db::{self, Database, DbUser};
use super::{RunningServer, ServerSpec};
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime};
use crate::tasks::TaskCtx;

const VERSIONS: &str = "https://downloads.mongodb.org/current.json";
const MONGOSH_RELEASE: &str = "https://api.github.com/repos/mongodb-js/mongosh/releases/latest";
pub const DEFAULT_PORT: u16 = 27017;
const RT: Runtime = Runtime::MongoDB;
const ADMIN: &str = "root";
/// The environment variables the scripts read the passwords from.
const ROOT_PW_ENV: &str = "ESSENV_ROOT_PW";
const NEW_PW_ENV: &str = "ESSENV_NEW_PW";

/// Databases MongoDB keeps for itself: listed, never dropped.
pub const SYSTEM_DATABASES: [&str; 3] = ["admin", "config", "local"];

/// `<data>\servers\mongodb`.
pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join(RT.slug())
}

pub fn config_path() -> PathBuf {
    prefix().join("mongod.cfg")
}

fn logs_dir() -> PathBuf {
    prefix().join("logs")
}

fn log_file() -> PathBuf {
    logs_dir().join("mongod.log")
}

pub fn logs() -> Vec<(String, PathBuf)> {
    vec![("mongod.log".into(), log_file())]
}

/// root's password is kept per data folder (each major's folder has its own users).
fn password_file_of(major: u32) -> PathBuf {
    prefix().join(format!("root-password-{major}.bin"))
}

/// `tools\mongosh`: the shell, shared by every MongoDB version.
fn mongosh_dir() -> PathBuf {
    crate::paths::data_dir().join("tools").join("mongosh")
}

fn mongosh_exe() -> PathBuf {
    mongosh_dir().join("bin").join("mongosh.exe")
}

/// The major of a version: "9.0.9" -> 9, "8.3.18" -> 8.
fn major(version: &str) -> u32 {
    version.split('.').next().and_then(|m| m.parse().ok()).unwrap_or(0)
}

/// The data folder of a major: `data-9`.
fn data_dir_of(major: u32) -> PathBuf {
    prefix().join(format!("data-{major}"))
}

/// MongoDB has written to a data folder (its storage engine's files are there).
fn is_data(dir: &Path) -> bool {
    dir.join("WiredTiger").is_file()
}

/// Majors that have a data folder, newest first.
fn data_majors() -> Vec<u32> {
    let mut out: Vec<u32> = std::fs::read_dir(prefix())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("data-")?.parse().ok())
        .filter(|m| is_data(&data_dir_of(*m)))
        .collect();
    out.sort_unstable_by(|a, b| b.cmp(a));
    out
}

/// The major whose data folder and password are used with `version` (the one that runs, else the one
/// a start would use); without any version, the newest folder there is.
fn used_major(version: Option<&str>) -> u32 {
    version.map(major).or_else(|| data_majors().first().copied()).unwrap_or(0)
}

fn mongod(version: &str) -> Result<PathBuf> {
    let p = runtime::exe_path(RT, version);
    if !p.is_file() {
        bail!("MongoDB {version} is not installed");
    }
    Ok(p)
}

// ------------------------------------------------------------------ versions

#[derive(Deserialize)]
struct Release {
    version: String,
    #[serde(default)]
    production_release: bool,
    #[serde(default)]
    downloads: Vec<Download>,
}

#[derive(Deserialize)]
struct Download {
    #[serde(default)]
    target: String,
    #[serde(default)]
    edition: String,
    #[serde(default)]
    arch: String,
    archive: Option<Archive>,
}

#[derive(Deserialize)]
struct Archive {
    url: String,
}

#[derive(Deserialize)]
struct Current {
    versions: Vec<Release>,
}

/// The newest release of each line of the newest two majors (9.0, 8.3, 8.2, 8.0) that has a
/// Windows zip. x.0 is a major release; the others are MongoDB's rapid releases.
fn windows_releases(current: Current) -> Vec<RemoteVersion> {
    let mut out: Vec<RemoteVersion> = current
        .versions
        .into_iter()
        .filter(|r| r.production_release)
        .filter_map(|r| {
            let url = r.downloads.iter().find(|d| d.target == "windows" && d.edition == "base" && d.arch == "x86_64")?.archive.as_ref()?.url.clone();
            let minor = r.version.split('.').nth(1).unwrap_or("0");
            let label = if minor == "0" { "major release" } else { "rapid release" };
            Some(RemoteVersion { version: r.version, url, label: label.into(), npm: None, sha256: None })
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(runtime::version_key(&v.version)));
    let newest = out.first().map(|v| major(&v.version)).unwrap_or(0);
    out.retain(|v| major(&v.version) + 1 >= newest);
    out
}

pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let current: Current = runtime::http()?.get(VERSIONS).send()?.error_for_status()?.json().context("reading MongoDB's version list")?;
    let out = windows_releases(current);
    if out.is_empty() {
        bail!("no MongoDB release for Windows found in downloads.mongodb.org/current.json");
    }
    Ok(out)
}

// ------------------------------------------------------------------ download

/// A zip on a web server, read with range requests: only the parts asked for are downloaded.
struct RemoteFile {
    client: reqwest::blocking::Client,
    url: String,
    size: u64,
    pos: u64,
    chunk: Vec<u8>,
    chunk_start: u64,
    fetched: Rc<Cell<u64>>,
}

impl RemoteFile {
    const CHUNK: u64 = 4 * 1048576;

    fn open(url: &str, fetched: Rc<Cell<u64>>) -> Result<Self> {
        let client = runtime::http()?;
        let head = client.head(url).send()?.error_for_status().with_context(|| format!("reaching {url}"))?;
        // The header itself: reqwest's content_length() is the (empty) body's size for a HEAD.
        let size: u64 = head
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()?.parse().ok())
            .filter(|n| *n > 0)
            .context("the server did not say how big the zip is")?;
        Ok(Self { client, url: url.into(), size, pos: 0, chunk: Vec::new(), chunk_start: 0, fetched })
    }

    fn fetch(&mut self) -> std::io::Result<()> {
        let end = (self.pos + Self::CHUNK).min(self.size) - 1;
        let resp = self
            .client
            .get(&self.url)
            .header("Range", format!("bytes={}-{end}", self.pos))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(std::io::Error::other)?;
        if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(std::io::Error::other("the server does not send parts of the file"));
        }
        self.chunk = resp.bytes().map_err(std::io::Error::other)?.to_vec();
        self.chunk_start = self.pos;
        self.fetched.set(self.fetched.get() + self.chunk.len() as u64);
        Ok(())
    }
}

impl Read for RemoteFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.size {
            return Ok(0);
        }
        let in_chunk = self.pos >= self.chunk_start && self.pos < self.chunk_start + self.chunk.len() as u64;
        if !in_chunk {
            self.fetch()?;
        }
        let at = (self.pos - self.chunk_start) as usize;
        let n = buf.len().min(self.chunk.len() - at);
        buf[..n].copy_from_slice(&self.chunk[at..at + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for RemoteFile {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::End(d) => self.size as i64 + d,
            SeekFrom::Current(d) => self.pos as i64 + d,
        };
        if pos < 0 {
            return Err(std::io::Error::other("seek before the start of the zip"));
        }
        self.pos = pos as u64;
        Ok(self.pos)
    }
}

/// Download only `bin\mongod.exe` out of MongoDB's zip to `dest`. The zip's CRC of it is checked
/// while it is unpacked (MongoDB's published sha256 is of the whole 996 MB zip).
pub fn download_mongod(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, Option<u64>), cancelled: &dyn Fn() -> bool) -> Result<()> {
    crate::validate::download_url(url).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let fetched = Rc::new(Cell::new(0));
    let remote = RemoteFile::open(url, fetched.clone())?;
    let mut zip = zip::ZipArchive::new(remote).context("reading the list of files in MongoDB's zip")?;
    let name = zip.file_names().filter_map(|n| n.ok()).find(|n| n.ends_with("/bin/mongod.exe")).map(|n| n.into_owned()).context("MongoDB's zip has no bin/mongod.exe")?;
    let mut entry = zip.by_name(&name)?;
    let total = entry.compressed_size();
    let start = fetched.get();
    let mut file = std::fs::File::create(dest).with_context(|| format!("writing {}", dest.display()))?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancelled() {
            bail!("Cancelled");
        }
        let n = entry.read(&mut buf).context("downloading mongod.exe")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        progress((fetched.get() - start).min(total), Some(total));
    }
    // Its first part came with the entry's header, before `start`: done is all of it.
    progress(total, Some(total));
    tracing::info!("MongoDB: {name} downloaded ({} MB of the zip read), its CRC matches", fetched.get() / 1048576);
    Ok(())
}

// ------------------------------------------------------------------ mongosh

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    /// "sha256:<hex>".
    digest: Option<String>,
}

/// The installed mongosh version (from its folder's `essenv-version.txt`).
pub fn mongosh_version() -> Option<String> {
    mongosh_exe().is_file().then(|| db::data_version(&mongosh_dir())).flatten()
}

/// Install the newest mongosh unless one is there (it comes with the first MongoDB version).
pub fn ensure_mongosh(progress: &mut dyn FnMut(u64, Option<u64>), cancelled: &dyn Fn() -> bool) -> Result<()> {
    if mongosh_exe().is_file() {
        return Ok(());
    }
    let release: GithubRelease = runtime::http()?.get(MONGOSH_RELEASE).send()?.error_for_status()?.json().context("reading mongosh's newest release")?;
    let asset = release.assets.iter().find(|a| a.name.ends_with("-win32-x64.zip")).context("mongosh's newest release has no Windows zip")?;
    let version = release.tag_name.trim_start_matches('v').to_string();
    tracing::info!("installing mongosh {version}");
    let zip_path = crate::paths::downloads_dir().join(&asset.name);
    let tmp = mongosh_dir().with_file_name(".tmp-mongosh");
    let result = (|| -> Result<()> {
        std::fs::create_dir_all(crate::paths::downloads_dir())?;
        let mut resp = runtime::http()?.get(&asset.browser_download_url).send()?.error_for_status()?;
        let total = resp.content_length();
        let mut file = std::fs::File::create(&zip_path)?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        loop {
            if cancelled() {
                bail!("Cancelled");
            }
            let n = resp.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            done += n as u64;
            progress(done, total);
        }
        drop(file);
        match asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) {
            Some(sum) => crate::download::check_sha256(&zip_path, sum)?,
            None => bail!("mongosh's release lists no sha256 for {}", asset.name),
        }
        let _ = std::fs::remove_dir_all(&tmp);
        zip::ZipArchive::new(std::fs::File::open(&zip_path)?)?.extract(&tmp).context("unpacking mongosh")?;
        // The zip has one folder (mongosh-2.14.3-win32-x64) with bin\mongosh.exe in it.
        let root = std::fs::read_dir(&tmp)?.flatten().map(|e| e.path()).find(|p| p.join("bin").join("mongosh.exe").is_file()).context("mongosh's zip has no bin\\mongosh.exe")?;
        if mongosh_dir().exists() {
            crate::paths::remove_folder(&mongosh_dir())?;
        }
        std::fs::rename(&root, mongosh_dir()).context("moving mongosh into place")?;
        db::set_data_version(&mongosh_dir(), &version)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&zip_path);
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

pub fn remove_mongosh() -> Result<()> {
    if mongosh_dir().exists() {
        crate::paths::remove_folder(&mongosh_dir())?;
        tracing::info!("removed mongosh (the last MongoDB version was removed)");
    }
    Ok(())
}

// ------------------------------------------------------------------ config

/// YAML single quotes: a Windows path keeps its backslashes (only `'` would need doubling).
fn yaml_path(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', "''"))
}

/// The mongod.cfg Essenv starts with: 127.0.0.1 only, one log file in Essenv's folder.
fn default_config(port: u16) -> String {
    format!(
        "# MongoDB, started by Essenv. Edit freely; restart MongoDB to use your changes.\n\
         # The data folder is given by Essenv when it starts the server (one per major: data-9).\n\
         # Logins are turned on by Essenv (--auth) once you set a root password on the Users tab.\n\
         net:\n\
         \x20 bindIp: 127.0.0.1\n\
         \x20 port: {port}\n\
         systemLog:\n\
         \x20 destination: file\n\
         \x20 path: {log}\n\
         \x20 logAppend: true\n\
         operationProfiling:\n\
         \x20 # Log operations slower than this many ms.\n\
         \x20 slowOpThresholdMs: 100\n",
        log = yaml_path(&log_file()),
    )
}

/// `net.port` of a mongod.cfg, else 27017.
pub fn port(text: &str) -> u16 {
    let mut section = String::new();
    let mut found = DEFAULT_PORT;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("");
        if line.trim().is_empty() {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let Some((key, value)) = line.trim().split_once(':') else { continue };
        if !indented {
            section = key.trim().to_string();
        } else if section == "net" && key.trim() == "port" {
            if let Ok(p) = value.trim().trim_matches(|c| c == '\'' || c == '"').parse() {
                found = p;
            }
        }
    }
    found
}

fn current_port() -> u16 {
    port(&std::fs::read_to_string(config_path()).unwrap_or_default())
}

/// Folders and mongod.cfg on first use.
pub fn ensure_prefix() -> Result<()> {
    std::fs::create_dir_all(logs_dir())?;
    if !config_path().exists() {
        let port = (DEFAULT_PORT..DEFAULT_PORT + 10).find(|p| super::ports::owner(*p).is_none()).unwrap_or(DEFAULT_PORT);
        if port != DEFAULT_PORT {
            tracing::info!("MongoDB: port {DEFAULT_PORT} is taken, Essenv's server gets {port}");
        }
        std::fs::write(config_path(), default_config(port))?;
    }
    Ok(())
}

/// The shape of a YAML mapping: `key: value` lines, no tabs (YAML forbids them for indenting).
fn check_conf(text: &str) -> Result<()> {
    for (n, raw) in text.lines().enumerate() {
        if raw.trim_start().starts_with('#') || raw.trim().is_empty() {
            continue;
        }
        if raw.starts_with('\t') || raw.trim_start_matches(' ').starts_with('\t') {
            bail!("line {}: YAML is indented with spaces, not tabs", n + 1);
        }
        let line = raw.trim();
        if !line.starts_with('-') && !line.contains(':') {
            bail!("line {}: not a setting (key: value): {line}", n + 1);
        }
    }
    if port(text) == 0 {
        bail!("net.port must be 1 to 65535");
    }
    Ok(())
}

/// Essenv's shape check, then mongod's own: `--outputConfig` reads the whole file, refuses unknown
/// settings and bad values, prints the result and exits (no data folder needed).
pub fn check_config(version: &str, text: &str) -> Result<()> {
    check_conf(text)?;
    ensure_prefix()?;
    let tmp = prefix().join("mongod.cfg.essenv-check");
    std::fs::write(&tmp, text)?;
    let out = proc::command(mongod(version)?).arg("--config").arg(&tmp).arg("--outputConfig").stdin(Stdio::null()).output();
    let _ = std::fs::remove_file(&tmp);
    let out = out.context("running mongod --outputConfig")?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).into_owned() + &String::from_utf8_lossy(&out.stdout);
        bail!("{}", check_errors(&text).replace("mongod.cfg.essenv-check", "mongod.cfg"));
    }
    Ok(())
}

/// mongod's refusal: plain lines ("Unrecognized option: net2.what") and, from its JSON log lines,
/// only the errors' own text ("systemLog.destination expects one of 'syslog' or 'file'").
fn check_errors(output: &str) -> String {
    let lines: Vec<String> = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("try "))
        .filter_map(|l| match serde_json::from_str::<Value>(l) {
            Ok(v) if matches!(v["s"].as_str(), Some("F" | "E")) => Some(v["attr"]["error"]["errmsg"].as_str().or(v["msg"].as_str()).unwrap_or(l).to_string()),
            Ok(_) => None,
            Err(_) => Some(l.to_string()),
        })
        .collect();
    if lines.is_empty() { "mongod refused the config".into() } else { lines.join("\n") }
}

// ------------------------------------------------------------------ data folders

/// This major's data folder (MongoDB fills an empty folder on its first start).
fn prepare_data(version: &str) -> Result<PathBuf> {
    let data = data_dir_of(major(version));
    std::fs::create_dir_all(&data)?;
    if db::data_version(&data).as_deref() != Some(version) {
        db::set_data_version(&data, version)?;
    }
    Ok(data)
}

/// Data folders of other majors than the one in use (MongoDB upgrades data one major at a time
/// with setFeatureCompatibilityVersion: left to the user, the folder is kept until removed).
fn other_data(current: Option<u32>) -> Vec<OtherData> {
    data_majors()
        .into_iter()
        .filter(|m| Some(*m) != current)
        .map(|m| OtherData { major: m, path: data_dir_of(m).to_string_lossy().into_owned(), size: db::dir_size(&data_dir_of(m)) as f64, old_version: None })
        .collect()
}

/// Delete the data folder of another major (never the one in use).
fn remove_other_data(current: Option<u32>, m: u32) -> Result<()> {
    if current == Some(m) {
        bail!("MongoDB {m}'s data is in use: use Remove data");
    }
    let data = data_dir_of(m);
    if !is_data(&data) {
        bail!("there is no data folder for MongoDB {m}");
    }
    crate::paths::remove_folder(&data)?;
    let _ = std::fs::remove_file(password_file_of(m));
    tracing::info!("MongoDB: removed the data of {m}");
    Ok(())
}

// ------------------------------------------------------------------ running

/// root's password in the data folder of this version's major.
fn root_password(version: &str) -> Option<String> {
    db::read_password(&password_file_of(major(version)))
}

fn has_root_password(version: &str) -> bool {
    password_file_of(major(version)).exists()
}

fn uri(on: &RunningServer, database: &str) -> String {
    format!("mongodb://127.0.0.1:{}/{database}?directConnection=true&serverSelectionTimeoutMS=5000", on.port())
}

/// Log in as root first when a password is set (the password comes from the environment).
const LOGIN: &str = "if (process.env.ESSENV_ROOT_PW) { db.getSiblingDB('admin').auth('root', process.env.ESSENV_ROOT_PW); }\n";

/// mongosh connected to Essenv's server, with root's password (if any) for `LOGIN`.
fn mongosh(on: &RunningServer, database: &str) -> Result<Command> {
    if !mongosh_exe().is_file() {
        bail!("mongosh is missing: install a MongoDB version again to get it back");
    }
    let mut c = proc::command(mongosh_exe());
    c.args(["--norc"]).arg(uri(on, database));
    match root_password(on.version()) {
        Some(p) => c.env(ROOT_PW_ENV, p),
        None => c.env_remove(ROOT_PW_ENV),
    };
    // No telemetry, no update notices, no history file in the user's profile.
    c.env("MONGOSH_NO_UPDATE_CHECK", "1").env("DO_NOT_TRACK", "1");
    Ok(c)
}

pub fn spec(version: &str) -> Result<ServerSpec> {
    ensure_prefix()?;
    let data = prepare_data(version)?;
    let mut main = proc::command(mongod(version)?);
    main.arg("--config").arg(config_path()).arg("--dbpath").arg(&data).current_dir(prefix());
    if has_root_password(version) {
        main.arg("--auth");
    }
    let stop: super::StopCommand = Box::new(|on| {
        let mut c = mongosh(on, "admin").ok()?;
        c.args(["--quiet", "--eval"]).arg(format!("{LOGIN}db.getSiblingDB('admin').shutdownServer({{timeoutSecs: 15}});"));
        Some(c)
    });
    Ok(ServerSpec { id: RT.slug().into(), version: version.into(), main, helpers: Vec::new(), ports: vec![current_port()], stop: Some(stop), reported: false, log_file: None })
}

/// Wait until mongod takes connections (after a restart).
fn wait_ready(on: &RunningServer) -> Result<()> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], on.port()));
    for _ in 0..60 {
        if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(500)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    bail!("MongoDB did not take connections within 30 seconds")
}

/// Why it stopped by itself: the last fatal / error entries of its (JSON) log.
pub fn exit_reason() -> Vec<String> {
    explain(log_errors(&super::tail(&log_file(), 300)))
}

/// An older release of the same major does not open data a newer one has used (they share the data
/// folder): say so before mongod's own words about it.
fn explain(mut errors: Vec<String>) -> Vec<String> {
    let compat = errors.iter().find(|e| e.contains("featureCompatibilityVersion")).map(|e| {
        // `... version: \"8.3\" }`: the release that used the data, when mongod names it.
        e.split("version: ")
            .skip(1)
            .map(|after| after.trim_start_matches(['\\', '"']).chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>())
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    });
    let newer = errors.iter().any(|e| e.contains("unsupported WiredTiger file version") || e.contains("IncompatibleWithUpgradedServer"));
    let by = match compat {
        Some(v) if !v.is_empty() => format!("MongoDB {v}"),
        Some(_) => "another MongoDB release".into(),
        None if newer => "a newer MongoDB release".into(),
        None => return errors,
    };
    errors.insert(0, format!("The databases were last used by {by}, and this one cannot open them. Start that release again (set it as default on the Versions tab)."));
    errors
}

fn log_errors(lines: &[String]) -> Vec<String> {
    let errors: Vec<String> = lines
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| matches!(v["s"].as_str(), Some("F" | "E")))
        .map(|v| {
            let msg = v["msg"].as_str().unwrap_or("").to_string();
            match v.get("attr").filter(|a| !a.is_null()) {
                Some(a) => format!("{msg}: {a}"),
                None => msg,
            }
        })
        .collect();
    errors[errors.len().saturating_sub(4)..].to_vec()
}

// ------------------------------------------------------------------ databases and users

/// Run a script (logged in as root when a password is set) that prints one JSON value; returns it.
fn eval(on: &RunningServer, script: &str, new_password: Option<&str>) -> Result<Value> {
    let mut c = mongosh(on, "admin")?;
    c.args(["--quiet", "--eval"]).arg(format!("{LOGIN}{script}"));
    match new_password {
        Some(p) => c.env(NEW_PW_ENV, p),
        None => c.env_remove(NEW_PW_ENV),
    };
    let out = c.stdin(Stdio::null()).output().context("running mongosh")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).into_owned() + &stdout;
        let text = text.trim();
        if text.contains("ECONNREFUSED") || text.contains("Server selection timed out") {
            bail!("MongoDB is not running: start it first");
        }
        if text.contains("Authentication failed") {
            bail!("MongoDB refused root's password: {text}");
        }
        // "MongoServerError: user already exists" -> the message after the error's name.
        let msg = text.lines().find_map(|l| l.split_once("Error: ").map(|(_, m)| m.trim())).unwrap_or(text);
        bail!("{msg}");
    }
    let last = stdout.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("null");
    serde_json::from_str(last).with_context(|| format!("reading mongosh's answer: {last}"))
}

/// A JavaScript string literal (JSON's quoting is valid JavaScript).
fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn databases(on: &RunningServer) -> Result<Vec<Database>> {
    let v = eval(
        on,
        "print(JSON.stringify(db.adminCommand({listDatabases: 1}).databases.map(d => \
         ({name: d.name, size: Number(d.sizeOnDisk), tables: db.getSiblingDB(d.name).getCollectionNames().length}))));",
        None,
    )?;
    let mut out: Vec<Database> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let name = d["name"].as_str()?.to_string();
            Some(Database { system: SYSTEM_DATABASES.contains(&name.as_str()), size: d["size"].as_f64().unwrap_or(0.0), tables: d["tables"].as_u64().unwrap_or(0) as u32, name })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// MongoDB makes a database with its first collection: an empty `essenv_init` one.
fn create_database(on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("database", name)?;
    if SYSTEM_DATABASES.contains(&name) {
        bail!("{name} is MongoDB's own database");
    }
    eval(on, &format!("const d = db.getSiblingDB({n}); if (d.getCollectionNames().length) {{ throw new Error('database ' + {n} + ' already exists'); }} d.createCollection('essenv_init'); print('true');", n = js(name)), None)?;
    tracing::info!("MongoDB: created database {name}");
    Ok(())
}

fn drop_database(on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("database", name)?;
    if SYSTEM_DATABASES.contains(&name) {
        bail!("{name} is MongoDB's own database");
    }
    eval(on, &format!("db.getSiblingDB({}).dropDatabase(); print('true');", js(name)), None)?;
    tracing::info!("MongoDB: dropped database {name}");
    Ok(())
}

/// Users of the admin database (where Essenv makes them), with the databases they own.
fn users(on: &RunningServer) -> Result<Vec<DbUser>> {
    let v = eval(on, "print(JSON.stringify(db.getSiblingDB('admin').runCommand({usersInfo: 1}).users.map(u => ({user: u.user, roles: u.roles}))));", None)?;
    let mut out: Vec<DbUser> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| {
            let name = u["user"].as_str()?.to_string();
            let mut databases: Vec<String> = u["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["role"].as_str() == Some("dbOwner"))
                .filter_map(|r| r["db"].as_str().map(str::to_string))
                .collect();
            databases.sort();
            Some(DbUser { builtin: name == ADMIN, databases, name, host: "127.0.0.1".into() })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// A user (in admin) that owns `databases` (role dbOwner on each).
fn create_user(on: &RunningServer, name: &str, password: &str, databases: &[String]) -> Result<()> {
    db::check_name("user", name)?;
    db::check_password(password)?;
    if name == ADMIN {
        bail!("root is made by Set root password");
    }
    for d in databases {
        db::check_name("database", d)?;
    }
    let roles: Vec<String> = databases.iter().map(|d| format!("{{role: 'dbOwner', db: {}}}", js(d))).collect();
    eval(on, &format!("db.getSiblingDB('admin').createUser({{user: {}, pwd: process.env.ESSENV_NEW_PW, roles: [{}]}}); print('true');", js(name), roles.join(", ")), Some(password))?;
    tracing::info!("MongoDB: created user {name}");
    Ok(())
}

fn set_user_password(on: &RunningServer, name: &str, password: &str) -> Result<()> {
    db::check_name("user", name)?;
    db::check_password(password)?;
    if name == ADMIN {
        bail!("Use Set root password for root: Essenv keeps that one");
    }
    eval(on, &format!("db.getSiblingDB('admin').changeUserPassword({}, process.env.ESSENV_NEW_PW); print('true');", js(name)), Some(password))?;
    tracing::info!("MongoDB: changed the password of {name}");
    Ok(())
}

fn drop_user(on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("user", name)?;
    if name == ADMIN {
        bail!("root is removed by Remove root password");
    }
    eval(on, &format!("db.getSiblingDB('admin').dropUser({}); print('true');", js(name)), None)?;
    tracing::info!("MongoDB: dropped user {name}");
    Ok(())
}

/// Make (or change) root with this password and keep it encrypted. Returns whether mongod must
/// restart: `--auth` follows whether a password is set.
fn set_root_password(on: &RunningServer, password: &str) -> Result<bool> {
    let had = has_root_password(on.version());
    db::check_password(password)?;
    eval(
        on,
        "const a = db.getSiblingDB('admin'); \
         if (a.getUser('root')) { a.changeUserPassword('root', process.env.ESSENV_NEW_PW); } \
         else { a.createUser({user: 'root', pwd: process.env.ESSENV_NEW_PW, roles: [{role: 'root', db: 'admin'}]}); } print('true');",
        Some(password),
    )?;
    db::write_password(&password_file_of(major(on.version())), Some(password))?;
    tracing::info!("MongoDB: root password set");
    Ok(!had)
}

/// Forget root's password: `version` then starts without `--auth`. Only while mongod is stopped (its
/// clean stop still logs in as root), followed by `drop_root` once it runs again.
fn forget_root_password(version: &str) -> Result<()> {
    db::write_password(&password_file_of(major(version)), None)?;
    tracing::info!("MongoDB: root password removed");
    Ok(())
}

/// Drop root (mongod runs without `--auth`).
fn drop_root(on: &RunningServer) -> Result<()> {
    eval(on, "const a = db.getSiblingDB('admin'); if (a.getUser('root')) { a.dropUser('root'); } print('true');", None)?;
    Ok(())
}

/// A terminal with mongosh connected (and logged in as root when a password is set) to `database`.
fn open_shell(on: &RunningServer, database: Option<&str>) -> Result<()> {
    if let Some(d) = database {
        db::check_name("database", d)?;
    }
    let mut c = mongosh(on, database.unwrap_or("test"))?;
    // --shell: stay in the shell after the login script.
    c.args(["--shell", "--eval"]).arg(LOGIN.trim());
    proc::in_terminal(&mut c).spawn().context("starting mongosh")?;
    Ok(())
}

/// Delete a major's data folder; the next start makes a new one. MongoDB must be stopped.
fn remove_data(major: u32) -> Result<()> {
    let data = data_dir_of(major);
    if data.exists() {
        crate::paths::remove_folder(&data)?;
    }
    // The next folder has no users.
    db::write_password(&password_file_of(major), None)?;
    tracing::info!("MongoDB: data folder {} removed", data.display());
    Ok(())
}

/// The URL Compass connects with (root's password in it when one is set).
pub fn connection_url(on: &RunningServer) -> String {
    match root_password(on.version()) {
        Some(p) => format!("mongodb://{ADMIN}:{}@127.0.0.1:{}/?authSource=admin&directConnection=true", url_encode(&p), on.port()),
        None => format!("mongodb://127.0.0.1:{}/?directConnection=true", on.port()),
    }
}

/// Percent-encode everything but unreserved characters (RFC 3986).
fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// ------------------------------------------------------------------ as a server

pub struct Mongo;

impl super::Server for Mongo {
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
    fn data_dir(&self, version: Option<&str>) -> Option<PathBuf> {
        Some(data_dir_of(used_major(version)))
    }
    fn database(&self) -> Option<&dyn DatabaseServer> {
        Some(self)
    }
}

impl DatabaseServer for Mongo {
    fn info(&self, version: Option<&str>) -> DatabaseInfo {
        let used = used_major(version);
        DatabaseInfo {
            port: current_port(),
            root_password: password_file_of(used).exists(),
            has_data: is_data(&data_dir_of(used)),
            data_dir: data_dir_of(used).to_string_lossy().into_owned(),
            other_data: other_data(version.map(major)),
            mongosh: mongosh_version(),
        }
    }
    fn databases(&self, on: &RunningServer) -> Result<Vec<Database>> {
        databases(on)
    }
    fn create_database(&self, on: &RunningServer, name: &str) -> Result<()> {
        create_database(on, name)
    }
    fn drop_database(&self, on: &RunningServer, name: &str) -> Result<()> {
        drop_database(on, name)
    }
    fn users(&self, on: &RunningServer) -> Result<Vec<DbUser>> {
        users(on)
    }
    fn create_user(&self, on: &RunningServer, name: &str, password: &str, databases: &[String]) -> Result<()> {
        create_user(on, name, password, databases)
    }
    fn set_user_password(&self, on: &RunningServer, name: &str, _host: &str, password: &str) -> Result<()> {
        set_user_password(on, name, password)
    }
    fn drop_user(&self, on: &RunningServer, name: &str, _host: &str) -> Result<()> {
        drop_user(on, name)
    }
    fn set_root_password(&self, on: &RunningServer, password: Option<&str>, control: &dyn Control) -> Result<()> {
        // Logins (--auth) follow whether a password is set: mongod starts again when that changes.
        match password {
            Some(p) => {
                if set_root_password(on, p)? {
                    wait_ready(&control.restart(&|| Ok(()))?)?;
                }
            }
            // The password is forgotten while mongod is stopped: its clean stop still logs in as
            // root (without root it would refuse the stop and be killed), and root goes last.
            None if has_root_password(on.version()) => {
                let on = control.restart(&|| forget_root_password(on.version()))?;
                wait_ready(&on)?;
                drop_root(&on)?;
            }
            None => {}
        }
        Ok(())
    }
    fn open_shell(&self, on: &RunningServer, database: Option<&str>) -> Result<()> {
        open_shell(on, database)
    }
    fn export(&self, _ctx: &TaskCtx, _on: &RunningServer, _database: &str, _file: &Path) -> Result<u64> {
        bail!("MongoDB's export needs MongoDB's Database Tools: not in Essenv yet")
    }
    fn import(&self, _ctx: &TaskCtx, _on: &RunningServer, _database: &str, _file: &Path) -> Result<()> {
        bail!("MongoDB's import needs MongoDB's Database Tools: not in Essenv yet")
    }
    fn remove_data(&self, version: Option<&str>) -> Result<()> {
        remove_data(used_major(version))
    }
    fn remove_other_data(&self, version: Option<&str>, major: u32) -> Result<()> {
        remove_other_data(version.map(self::major), major)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_two_majors_with_windows_zips() {
        let current: Current = serde_json::from_str(
            r#"{"versions": [
              {"version": "9.0.9", "production_release": true, "downloads": [
                {"target": "windows", "edition": "base", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-9.0.9.zip"}},
                {"target": "ubuntu2404", "edition": "base", "arch": "x86_64", "archive": {"url": "https://x/linux.tgz"}}]},
              {"version": "8.3.18", "production_release": true, "downloads": [
                {"target": "windows", "edition": "base", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-8.3.18.zip"}}]},
              {"version": "8.0.40", "production_release": true, "downloads": [
                {"target": "windows", "edition": "base", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-8.0.40.zip"}}]},
              {"version": "7.0.50", "production_release": true, "downloads": [
                {"target": "windows", "edition": "base", "arch": "x86_64", "archive": {"url": "https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-7.0.50.zip"}}]},
              {"version": "9.1.0-rc0", "production_release": false, "downloads": []}
            ]}"#,
        )
        .unwrap();
        let got: Vec<(String, String)> = windows_releases(current).into_iter().map(|v| (v.version, v.label)).collect();
        assert_eq!(
            got,
            [("9.0.9".into(), "major release".into()), ("8.3.18".into(), "rapid release".into()), ("8.0.40".into(), "major release".into())] as [(String, String); 3]
        );
        crate::validate::download_url("https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-9.0.9.zip").unwrap();
    }

    /// Downloads 52 MB from fastdl.mongodb.org: `cargo test --lib only_mongod -- --ignored`.
    #[test]
    #[ignore]
    fn only_mongod_is_downloaded() {
        let dir = std::env::temp_dir().join("essenv-mongod-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("mongod.exe");
        let mut last = (0, None);
        download_mongod("https://fastdl.mongodb.org/windows/mongodb-windows-x86_64-9.0.9.zip", &exe, &mut |d, t| last = (d, t), &|| false).unwrap();
        let size = std::fs::metadata(&exe).unwrap().len();
        println!("mongod.exe {size} bytes, progress {last:?}");
        assert_eq!(size, 169361408);
        assert_eq!(Some(last.0), last.1);
        let out = proc::command(&exe).arg("--version").output().unwrap();
        println!("{}", String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or(""));
        assert!(String::from_utf8_lossy(&out.stdout).contains("v9.0.9"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn majors_and_data_folders() {
        assert_eq!(major("9.0.9"), 9);
        assert_eq!(major("8.3.18"), 8);
        assert!(data_dir_of(9).ends_with(r"servers\mongodb\data-9"));
    }

    #[test]
    fn the_default_config_listens_on_localhost_only() {
        let c = default_config(27017);
        assert!(c.contains("  bindIp: 127.0.0.1\n") && c.contains("  port: 27017\n") && c.contains("  destination: file\n"));
        assert!(c.contains(r"\servers\mongodb\logs\mongod.log'"), "{c}");
        assert_eq!(port(&c), 27017);
        check_conf(&c).unwrap();
    }

    #[test]
    fn finds_the_port_under_net() {
        assert_eq!(port("net:\n  bindIp: 127.0.0.1\n  port: 27018 # mine\n"), 27018);
        assert_eq!(port("other:\n  port: 1\nnet:\n  bindIp: 127.0.0.1\n"), DEFAULT_PORT, "only net.port counts");
        assert_eq!(port("net:\n  port: '27019'\n"), 27019);
    }

    #[test]
    fn broken_configs_are_refused() {
        assert!(check_conf("net:\n\tport: 27017\n").unwrap_err().to_string().contains("tabs"));
        assert!(check_conf("net:\n  port 27017\n").unwrap_err().to_string().contains("not a setting"));
        assert!(check_conf("net:\n  port: 0\n").is_err());
    }

    #[test]
    fn config_errors_are_plain_text() {
        let out = "Unrecognized option: net2.what\n{\"s\":\"I\",\"msg\":\"Shuffling initializers\"}\n";
        assert_eq!(check_errors(out), "Unrecognized option: net2.what");
        let out = "{\"s\":\"I\",\"msg\":\"Shuffling initializers\"}\n{\"s\":\"F\",\"msg\":\"Error during global initialization\",\"attr\":{\"error\":{\"code\":2,\"errmsg\":\"systemLog.destination expects one of 'syslog' or 'file'\"}}}\n";
        assert_eq!(check_errors(out), "systemLog.destination expects one of 'syslog' or 'file'");
    }

    #[test]
    fn names_and_passwords_stay_out_of_the_script() {
        assert_eq!(js(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(url_encode("p:w@x y/é"), "p%3Aw%40x%20y%2F%C3%A9");
    }

    #[test]
    fn reads_the_log_reason() {
        let lines = [r#"{"s":"I","msg":"fine"}"#, "not json", r#"{"s":"E","msg":"Failed to set up listener","attr":{"error":"bad"}}"#, r#"{"s":"F","msg":"Fatal assertion"}"#].map(String::from);
        assert_eq!(log_errors(&lines), [r#"Failed to set up listener: {"error":"bad"}"#, "Fatal assertion"]);
    }

    #[test]
    fn data_of_a_newer_release_is_explained() {
        let log = r#"{"s":"F","msg":"Wrong mongod version","attr":{"error":"UPGRADE PROBLEM: Found an invalid featureCompatibilityVersion document (ERROR: Location4926900: Invalid featureCompatibilityVersion document in admin.system.version: { _id: \"featureCompatibilityVersion\", version: \"8.3\" }."}}"#;
        let why = explain(log_errors(&[log.to_string()]));
        assert!(why[0].contains("last used by MongoDB 8.3,") && why.len() == 2, "{why:?}");
        let engine = explain(vec!["WiredTiger error message: unsupported WiredTiger file version: this build only supports versions up to 10/1".into()]);
        assert!(engine[0].contains("a newer MongoDB release"), "{engine:?}");
        assert_eq!(explain(vec!["Address already in use".into()]), ["Address already in use"]);
    }
}
