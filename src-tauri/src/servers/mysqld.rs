//! MariaDB and MySQL, which share almost everything: the official Windows zips, run with Essenv's
//! own `my.ini` and data folder in `<data>\servers\<id>`, so databases survive a version change.
//! The data folder is made on the first start (`mariadb-install-db`, `mysqld --initialize-insecure`:
//! root without a password), stamped with the version that made it; a newer version upgrades it
//! (MariaDB with `mariadb-upgrade` after the start, MySQL by itself while starting), an older one
//! is refused. Databases and users are managed through the version's own client (`mariadb.exe`,
//! `mysql.exe`), with the SQL on stdin and the root password (if one is set) in `MYSQL_PWD`, never
//! on the command line.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::database::{Control, DatabaseInfo, DatabaseServer};
pub use super::db::{Database, DbUser};
use super::db::{self, DataCheck, sql_string};
use super::{RunningServer, ServerSpec};
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime};
use crate::tasks::TaskCtx;

pub const DEFAULT_PORT: u16 = 3306;

/// Databases the server keeps for itself (the same four in both): listed, never dropped.
pub const SYSTEM_DATABASES: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

/// What differs between MariaDB and MySQL.
struct Flavor {
    server: &'static str,
    client: &'static str,
    admin: &'static str,
    /// Its dump tool (Export).
    dump: &'static str,
    /// Accounts the server makes itself: listed, never dropped.
    builtin_users: &'static [&'static str],
    /// For new databases and the default config.
    collation: &'static str,
}

const MARIADB: Flavor = Flavor {
    server: "mariadbd.exe",
    client: "mariadb.exe",
    admin: "mariadb-admin.exe",
    dump: "mariadb-dump.exe",
    builtin_users: &["root", "mariadb.sys", "PUBLIC"],
    collation: "utf8mb4_unicode_ci",
};

const MYSQL: Flavor = Flavor {
    server: "mysqld.exe",
    client: "mysql.exe",
    admin: "mysqladmin.exe",
    dump: "mysqldump.exe",
    builtin_users: &["root", "mysql.sys", "mysql.session", "mysql.infoschema"],
    collation: "utf8mb4_0900_ai_ci",
};

fn flavor(rt: Runtime) -> &'static Flavor {
    match rt {
        Runtime::MySQL => &MYSQL,
        _ => &MARIADB,
    }
}

/// `<data>\servers\<id>`.
pub fn prefix(rt: Runtime) -> PathBuf {
    crate::paths::data_dir().join("servers").join(rt.slug())
}

/// The data folder: the `datadir` in my.ini, which the user may have moved to another disk.
pub fn data_dir(rt: Runtime) -> PathBuf {
    own_data_dir(rt).unwrap_or_else(|| default_data_dir(rt))
}

fn default_data_dir(rt: Runtime) -> PathBuf {
    prefix(rt).join("data")
}

/// The `datadir` in my.ini when it is not Essenv's own folder.
fn own_data_dir(rt: Runtime) -> Option<PathBuf> {
    let dir = data_dir_in(&std::fs::read_to_string(config_path(rt)).unwrap_or_default())?;
    let plain = |p: &Path| ini_path(p).trim_end_matches('/').to_lowercase();
    (dir.is_absolute() && plain(&dir) != plain(&default_data_dir(rt))).then_some(dir)
}

pub fn config_path(rt: Runtime) -> PathBuf {
    prefix(rt).join("my.ini")
}

fn logs_dir(rt: Runtime) -> PathBuf {
    prefix(rt).join("logs")
}

/// root's password belongs to the data folder: a folder of the user's has its own next to the data.
fn password_file(rt: Runtime) -> PathBuf {
    match own_data_dir(rt) {
        Some(data) => data.join("essenv-root-password.bin"),
        None => prefix(rt).join("root-password.bin"),
    }
}

pub fn logs(rt: Runtime) -> Vec<(String, PathBuf)> {
    vec![("error.log".into(), logs_dir(rt).join("error.log")), ("slow.log".into(), logs_dir(rt).join("slow.log"))]
}

fn bin(rt: Runtime, version: &str, exe: &str) -> Result<PathBuf> {
    let p = crate::paths::install_dir(rt, version).join("bin").join(exe);
    if !p.is_file() {
        bail!("{} {version} is not installed (no {exe})", rt.name());
    }
    Ok(p)
}

// ------------------------------------------------------------------ MariaDB versions

const MARIADB_API: &str = "https://downloads.mariadb.org/rest-api/mariadb/";

#[derive(Deserialize)]
struct Majors {
    major_releases: Vec<Major>,
}

#[derive(Deserialize)]
struct Major {
    release_id: String,
    release_status: String,
    /// None for a preview (13.3): it has no support yet.
    release_support_type: Option<String>,
}

#[derive(Deserialize)]
struct Releases {
    releases: std::collections::HashMap<String, Release>,
}

#[derive(Deserialize)]
struct Release {
    files: Vec<ReleaseFile>,
}

#[derive(Deserialize)]
struct ReleaseFile {
    file_name: String,
    file_download_url: String,
    checksum: Option<Checksum>,
}

#[derive(Deserialize)]
struct Checksum {
    sha256sum: Option<String>,
}

/// Every release of the stable lines MariaDB still supports, newest first, with sha256.
pub fn fetch_mariadb_versions() -> Result<Vec<RemoteVersion>> {
    let client = runtime::http()?;
    let majors: Majors = client.get(MARIADB_API).send()?.error_for_status()?.json().context("reading MariaDB's release list")?;
    let lines = stable_lines(&majors);
    let pages: Vec<Result<Vec<RemoteVersion>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = lines
            .iter()
            .map(|(line, label)| {
                let client = &client;
                scope.spawn(move || -> Result<Vec<RemoteVersion>> {
                    let r: Releases = client.get(format!("{MARIADB_API}{line}/")).send()?.error_for_status()?.json()?;
                    Ok(windows_zips(&r, label))
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Ok(Vec::new()))).collect()
    });
    let mut out = Vec::new();
    for page in pages {
        out.extend(page?);
    }
    out.sort_by_key(|r| std::cmp::Reverse(runtime::version_key(&r.version)));
    Ok(out)
}

/// (line, label) of the stable lines: "LTS" or "rolling".
fn stable_lines(m: &Majors) -> Vec<(String, String)> {
    m.major_releases
        .iter()
        .filter(|r| r.release_status == "Stable")
        .map(|r| (r.release_id.clone(), if r.release_support_type.as_deref().is_some_and(|t| t.contains("Long Term")) { "LTS".into() } else { "rolling".into() }))
        .collect()
}

fn windows_zips(r: &Releases, label: &str) -> Vec<RemoteVersion> {
    r.releases
        .iter()
        .filter_map(|(version, rel)| {
            let file = rel.files.iter().find(|f| f.file_name == format!("mariadb-{version}-winx64.zip"))?;
            crate::validate::is_version(version).then(|| RemoteVersion {
                version: version.clone(),
                url: file.file_download_url.replacen("http://", "https://", 1),
                label: label.to_string(),
                npm: None,
                sha256: file.checksum.as_ref().and_then(|c| c.sha256sum.clone()),
            })
        })
        .collect()
}

// ------------------------------------------------------------------ MySQL versions

/// Every `mysql-<version>` tag of the server's repository, in one answer (MySQL's own download
/// pages refuse scripts).
const MYSQL_TAGS: &str = "https://api.github.com/repos/mysql/mysql-server/git/matching-refs/tags/mysql-";
/// MySQL's long-term support lines; the others are innovation releases, supported until the next.
const MYSQL_LTS: [&str; 2] = ["8.4", "9.7"];
/// Older lines are past their end of life.
const MYSQL_OLDEST: (u64, u64) = (8, 4);

/// For each line worth offering: (line, label, its versions newest first). Every LTS line from 8.4,
/// and the newest innovation line when it is newer than the newest LTS.
fn mysql_lines(tags: &[String]) -> Vec<(String, String, Vec<String>)> {
    let mut lines: std::collections::BTreeMap<(u64, u64), Vec<String>> = Default::default();
    for v in tags {
        let parts: Vec<u64> = v.split('.').map_while(|p| p.parse().ok()).collect();
        if parts.len() == 3 && v.split('.').count() == 3 && (parts[0], parts[1]) >= MYSQL_OLDEST {
            lines.entry((parts[0], parts[1])).or_default().push(v.clone());
        }
    }
    let lts = |k: &(u64, u64)| MYSQL_LTS.contains(&format!("{}.{}", k.0, k.1).as_str());
    let newest_lts = lines.keys().filter(|k| lts(k)).max().copied();
    let newest_innovation = lines.keys().filter(|k| !lts(k)).max().copied().filter(|k| Some(*k) > newest_lts);
    let mut out: Vec<(String, String, Vec<String>)> = lines
        .into_iter()
        .filter(|(k, _)| lts(k) || Some(*k) == newest_innovation)
        .map(|(k, mut versions)| {
            versions.sort_by_key(|v| std::cmp::Reverse(runtime::version_key(v)));
            (format!("{}.{}", k.0, k.1), if lts(&k) { "LTS".to_string() } else { "innovation".to_string() }, versions)
        })
        .collect();
    out.reverse();
    out
}

/// Where a release's zip may be: the CDN keeps the newest of each line, older ones move to its archive.
fn mysql_urls(line: &str, version: &str) -> [String; 2] {
    [
        format!("https://cdn.mysql.com/Downloads/MySQL-{line}/mysql-{version}-winx64.zip"),
        format!("https://cdn.mysql.com/archives/mysql-{line}/mysql-{version}-winx64.zip"),
    ]
}

/// The newest downloadable release of each MySQL line (a HEAD request per candidate: a tag can be
/// there before its Windows zip).
pub fn fetch_mysql_versions() -> Result<Vec<RemoteVersion>> {
    let client = runtime::http()?;
    let refs: Vec<serde_json::Value> = client.get(MYSQL_TAGS).send()?.error_for_status()?.json().context("reading MySQL's release tags")?;
    let tags: Vec<String> = refs.iter().filter_map(|r| r["ref"].as_str()?.strip_prefix("refs/tags/mysql-").map(str::to_string)).collect();
    let lines = mysql_lines(&tags);
    let found: Vec<Option<RemoteVersion>> = std::thread::scope(|scope| {
        let handles: Vec<_> = lines
            .iter()
            .map(|(line, label, versions)| {
                let client = &client;
                scope.spawn(move || {
                    for v in versions.iter().take(3) {
                        for url in mysql_urls(line, v) {
                            if client.head(&url).send().is_ok_and(|r| r.status().is_success()) {
                                return Some(RemoteVersion { version: v.clone(), url, label: label.clone(), npm: None, sha256: None });
                            }
                        }
                    }
                    None
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    let out: Vec<RemoteVersion> = found.into_iter().flatten().collect();
    if out.is_empty() {
        bail!("no MySQL release for Windows found on cdn.mysql.com");
    }
    Ok(out)
}

// ------------------------------------------------------------------ config

/// Forward slashes: MariaDB and MySQL read backslashes in option files as escapes.
fn ini_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The my.ini Essenv starts with: 127.0.0.1 only, utf8mb4, Essenv's data and log folders.
fn default_config(rt: Runtime, port: u16) -> String {
    let mut text = format!(
        r#"# {name}, started by Essenv. Edit freely; restart {name} to use your changes.
[mysqld]
datadir="{data}"
port={port}
# Only this PC can connect (root has no password until you set one on the Users tab).
bind-address=127.0.0.1
log-error="{logs}/error.log"
slow_query_log=0
slow_query_log_file="{logs}/slow.log"
long_query_time=2
character-set-server=utf8mb4
collation-server={collation}
max_allowed_packet=64M
innodb_buffer_pool_size=128M
"#,
        name = rt.name(),
        data = ini_path(&default_data_dir(rt)),
        logs = ini_path(&logs_dir(rt)),
        collation = flavor(rt).collation,
    );
    if rt == Runtime::MySQL {
        // The X Protocol would listen on every address (port 33060): off, it is not needed here.
        text.push_str("mysqlx=OFF\n");
    }
    text
}

fn is_server_section(name: &str) -> bool {
    matches!(name, "mysqld" | "mariadb" | "server" | "mariadbd")
}

/// The value of an option in the server sections (`[mysqld]`, `[mariadb]`, `[server]`), without its
/// quotes; the last one wins, as in the server.
fn server_option(text: &str, name: &str) -> Option<String> {
    let mut section = String::new();
    let mut found = None;
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with(['#', ';'])) {
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.split(']').next()) {
            section = s.trim().to_ascii_lowercase();
        } else if is_server_section(&section) {
            let Some((k, v)) = line.split_once('=') else { continue };
            if k.trim().replace('_', "-") != name {
                continue;
            }
            let v = v.trim();
            let value = match v.chars().next() {
                Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or(""),
                _ => v.split(['#', ';']).next().unwrap_or("").trim(),
            };
            found = Some(value.to_string());
        }
    }
    found
}

/// The `port` in the server section, else 3306.
pub fn port(text: &str) -> u16 {
    server_option(text, "port").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT)
}

/// The `datadir` in the server section (a backslash may be doubled in an option file).
fn data_dir_in(text: &str) -> Option<PathBuf> {
    server_option(text, "datadir").filter(|d| !d.is_empty()).map(|d| PathBuf::from(d.replace("\\\\", "\\")))
}

pub fn current_port(rt: Runtime) -> u16 {
    port(&std::fs::read_to_string(config_path(rt)).unwrap_or_default())
}

/// Folders and my.ini on first use.
pub fn ensure_prefix(rt: Runtime) -> Result<()> {
    std::fs::create_dir_all(logs_dir(rt))?;
    if !config_path(rt).exists() {
        std::fs::write(config_path(rt), default_config(rt, DEFAULT_PORT))?;
    }
    Ok(())
}

/// The shape of an option file: sections, `key` or `key=value` lines, a server section.
fn check_ini(text: &str) -> Result<()> {
    let mut section: Option<String> = None;
    let mut server_section = false;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('!') {
            continue;
        }
        if line.starts_with('[') {
            let Some(name) = line.strip_prefix('[').and_then(|s| s.split(']').next()).filter(|_| line.contains(']')) else {
                bail!("line {}: a section needs a closing ]: {line}", n + 1);
            };
            let name = name.trim().to_ascii_lowercase();
            server_section |= is_server_section(&name);
            section = Some(name);
            continue;
        }
        if section.is_none() {
            bail!("line {}: an option before the first [section]: {line}", n + 1);
        }
        let key = line.split('=').next().unwrap_or("").trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.') {
            bail!("line {}: not an option: {line}", n + 1);
        }
    }
    if !server_section {
        bail!("my.ini needs a [mysqld] section");
    }
    let p = port(text);
    if p == 0 {
        bail!("port must be 1 to 65535");
    }
    if let Some(d) = data_dir_in(text).filter(|d| !d.is_absolute()) {
        bail!("datadir must be a full path, like D:/mysql-data (got {})", d.display());
    }
    Ok(())
}

/// Essenv's shape check, then the server's own: it reads every option and stops at an unknown one
/// or a bad value (MariaDB: `--help --verbose`; MySQL: `--validate-config`, `--console` so the
/// errors come to us and not to its error.log).
pub fn check_config(rt: Runtime, version: &str, text: &str) -> Result<()> {
    check_ini(text)?;
    ensure_prefix(rt)?;
    let tmp = prefix(rt).join("my.ini.essenv-check");
    std::fs::write(&tmp, text)?;
    let mut cmd = proc::command(bin(rt, version, flavor(rt).server)?);
    cmd.arg(format!("--defaults-file={}", tmp.display()));
    match rt {
        Runtime::MySQL => cmd.args(["--validate-config", "--console"]),
        _ => cmd.args(["--help", "--verbose"]),
    };
    let out = cmd.stdin(Stdio::null()).output();
    let _ = std::fs::remove_file(&tmp);
    let out = out.with_context(|| format!("running {}", flavor(rt).server))?;
    let err = String::from_utf8_lossy(&out.stderr).into_owned() + &String::from_utf8_lossy(&out.stdout);
    let problems: Vec<&str> = err.lines().filter(|l| l.contains("[ERROR]")).map(|l| error_text(l)).collect();
    if !out.status.success() || !problems.is_empty() {
        let why = if problems.is_empty() { String::from_utf8_lossy(&out.stderr).trim().to_string() } else { problems.join("\n") };
        bail!("{}", why.replace("my.ini.essenv-check", "my.ini"));
    }
    Ok(())
}

/// The message of an `[ERROR]` log line, without MySQL's `[MY-000067] [Server]` tags.
fn error_text(line: &str) -> &str {
    let mut rest = line.split("[ERROR]").nth(1).unwrap_or(line).trim();
    while rest.starts_with('[') {
        match rest.find(']') {
            Some(i) => rest = rest[i + 1..].trim_start(),
            None => break,
        }
    }
    rest
}

// ------------------------------------------------------------------ data folder

/// Make the data folder with this version the first time; refuse data made by a newer version.
fn prepare_data(rt: Runtime, version: &str) -> Result<()> {
    let data = data_dir(rt);
    let name = rt.name();
    if !data.join("mysql").is_dir() {
        if data.exists() && std::fs::read_dir(&data)?.next().is_some() {
            bail!("{} is not empty but has no databases: move it away or use Remove data", data.display());
        }
        tracing::info!("creating {name}'s data folder {} with {version}", data.display());
        if let Some(parent) = data.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("making {}", parent.display()))?;
        }
        let mut cmd = match rt {
            // Reads datadir (and the rest) from Essenv's my.ini; --console: its messages come back here.
            Runtime::MySQL => {
                let mut c = proc::command(bin(rt, version, MYSQL.server)?);
                c.arg(format!("--defaults-file={}", config_path(rt).display())).args(["--initialize-insecure", "--console"]);
                c
            }
            _ => {
                let mut c = proc::command(bin(rt, version, "mariadb-install-db.exe")?);
                c.arg(format!("--datadir={}", data.display()));
                c
            }
        };
        let out = cmd.stdin(Stdio::null()).output().context("making the data folder")?;
        if !out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
            let _ = std::fs::remove_dir_all(&data);
            bail!("{name} could not make its data folder: {}", text.trim());
        }
        // MariaDB's own my.ini there would only confuse: Essenv's is in the server folder.
        let _ = std::fs::remove_file(data.join("my.ini"));
        db::set_data_version(&data, version)?;
        return Ok(());
    }
    let Some(made_by) = db::data_version(&data) else {
        // A data folder Essenv did not stamp: trust it, and stamp it with this version.
        db::set_data_version(&data, version)?;
        // Root's password was kept in the server's folder before, also for a folder of the user's.
        let before = prefix(rt).join("root-password.bin");
        if own_data_dir(rt).is_some() && before.exists() && !password_file(rt).exists() {
            std::fs::copy(before, password_file(rt))?;
        }
        return Ok(());
    };
    match db::compare_data(&made_by, version) {
        DataCheck::Same => Ok(()),
        DataCheck::Upgrade => {
            tracing::info!("{name} {version} will upgrade data made by {made_by}");
            Ok(())
        }
        DataCheck::TooNew => bail!(
            "The databases were last used by {name} {made_by}; {version} is older and cannot open them. Start {made_by} or newer (set it as default on the Versions tab)."
        ),
    }
}

fn has_data(rt: Runtime) -> bool {
    data_dir(rt).join("mysql").is_dir()
}

// ------------------------------------------------------------------ running

pub fn root_password(rt: Runtime) -> Option<String> {
    db::read_password(&password_file(rt))
}

/// A client tool connected to Essenv's server as root (`mariadb.exe`, `mysqladmin.exe`, ...).
fn tool(rt: Runtime, on: &RunningServer, exe: &str) -> Result<Command> {
    let mut c = proc::command(bin(rt, on.version(), exe)?);
    c.args(["--no-defaults", "--host=127.0.0.1", "--user=root", &format!("--port={}", on.port())]);
    match root_password(rt) {
        Some(p) => c.env("MYSQL_PWD", p),
        None => c.env_remove("MYSQL_PWD"),
    };
    Ok(c)
}

pub fn spec(rt: Runtime, version: &str) -> Result<ServerSpec> {
    ensure_prefix(rt)?;
    prepare_data(rt, version)?;
    let mut main = proc::command(bin(rt, version, flavor(rt).server)?);
    // --defaults-file must come first.
    main.arg(format!("--defaults-file={}", config_path(rt).display())).current_dir(prefix(rt));
    let stop: super::StopCommand = Box::new(move |on| {
        tool(rt, on, flavor(rt).admin).ok().map(|mut c| {
            c.arg("shutdown");
            c
        })
    });
    Ok(ServerSpec { id: rt.slug().into(), version: version.into(), main, helpers: Vec::new(), ports: vec![current_port(rt)], stop: Some(stop), reported: false, log_file: None })
}

/// After a start, for data made by an older version: MariaDB runs `mariadb-upgrade`; MySQL has
/// upgraded it while starting. Then the data is stamped with this version.
fn after_start(rt: Runtime, on: &RunningServer) {
    let data = data_dir(rt);
    let version = on.version();
    let Some(made_by) = db::data_version(&data) else { return };
    if db::compare_data(&made_by, version) != DataCheck::Upgrade {
        return;
    }
    // The server needs a moment before it takes connections (MySQL longer, it upgrades first).
    let mut up = false;
    for _ in 0..240 {
        if query(rt, on, "SELECT 1").is_ok() {
            up = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    if !up {
        tracing::warn!("{} {version} did not take connections: data not stamped", rt.name());
        return;
    }
    if rt == Runtime::MySQL {
        let _ = db::set_data_version(&data, version);
        tracing::info!("MySQL data upgraded from {made_by} to {version}");
        return;
    }
    match tool(rt, on, "mariadb-upgrade.exe").and_then(|mut c| Ok(c.stdin(Stdio::null()).output()?)) {
        Ok(out) if out.status.success() => {
            let _ = db::set_data_version(&data, version);
            tracing::info!("MariaDB data upgraded from {made_by} to {version}");
        }
        Ok(out) => tracing::warn!("mariadb-upgrade failed: {}", String::from_utf8_lossy(&out.stdout).trim()),
        Err(e) => tracing::warn!("mariadb-upgrade did not run: {e:#}"),
    }
}

/// Why it stopped by itself: the last errors in its error.log (it writes nothing to stdout).
pub fn exit_reason(rt: Runtime) -> Vec<String> {
    let lines = super::tail(&logs_dir(rt).join("error.log"), 200);
    let errors: Vec<String> = lines.iter().filter(|l| l.contains("[ERROR]")).cloned().collect();
    errors[errors.len().saturating_sub(4)..].to_vec()
}

// ------------------------------------------------------------------ databases and users

/// Run SQL (on stdin) as root; rows of tab-separated columns.
fn query(rt: Runtime, on: &RunningServer, sql: &str) -> Result<Vec<Vec<String>>> {
    let name = rt.name();
    let mut child = tool(rt, on, flavor(rt).client)?
        .args(["--batch", "--skip-column-names", "--default-character-set=utf8mb4"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running {}", flavor(rt).client))?;
    child.stdin.take().context("no stdin")?.write_all(sql.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // mysql.exe warns about MYSQL_PWD being deprecated: not the error.
        let err = err.lines().filter(|l| !l.contains("[Warning]")).collect::<Vec<_>>().join("\n");
        let err = err.trim();
        if err.contains("Can't connect") || err.contains("(10061)") {
            bail!("{name} is not running: start it first");
        }
        if err.contains("Access denied") {
            bail!("{name} refused root's password: {err}");
        }
        bail!("{}", err.strip_prefix("ERROR").map(|e| e.trim_start_matches(|c: char| c != ':').trim_start_matches(':').trim()).unwrap_or(err));
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| l.split('\t').map(unescape).collect()).collect())
}

/// `--batch` escapes tabs, newlines and backslashes in values.
fn unescape(s: &str) -> String {
    s.replace("\\t", "\t").replace("\\n", "\n").replace("\\\\", "\\")
}

fn databases(rt: Runtime, on: &RunningServer) -> Result<Vec<Database>> {
    // MySQL answers with sizes it noted up to a day ago; MariaDB has no such setting.
    let fresh = if rt == Runtime::MySQL { "SET SESSION information_schema_stats_expiry = 0; " } else { "" };
    let rows = query(
        rt,
        on,
        &format!("{fresh}SELECT s.schema_name, COALESCE(SUM(t.data_length + t.index_length), 0), COUNT(t.table_name)
         FROM information_schema.schemata s LEFT JOIN information_schema.tables t ON t.table_schema = s.schema_name
         GROUP BY s.schema_name ORDER BY s.schema_name;"),
    )?;
    Ok(rows
        .into_iter()
        .filter(|r| r.len() >= 3)
        .map(|r| Database {
            system: SYSTEM_DATABASES.contains(&r[0].as_str()),
            size: r[1].parse().unwrap_or(0.0),
            tables: r[2].parse().unwrap_or(0),
            name: r[0].clone(),
        })
        .collect())
}

fn create_database(rt: Runtime, on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("database", name)?;
    query(rt, on, &format!("CREATE DATABASE `{name}` CHARACTER SET utf8mb4 COLLATE {};", flavor(rt).collation))?;
    tracing::info!("{}: created database {name}", rt.name());
    Ok(())
}

fn drop_database(rt: Runtime, on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("database", name)?;
    if SYSTEM_DATABASES.contains(&name) {
        bail!("{name} is {}'s own database", rt.name());
    }
    query(rt, on, &format!("DROP DATABASE `{name}`;"))?;
    tracing::info!("{}: dropped database {name}", rt.name());
    Ok(())
}

/// A host part Essenv accepts (from the user list: `localhost`, `%`, `127.0.0.1`, `::1`).
fn check_host(host: &str) -> Result<()> {
    if host.is_empty() || host.len() > 255 || !host.chars().all(|c| c.is_ascii_alphanumeric() || ".%:_-".contains(c)) {
        bail!("not a host: {host}");
    }
    Ok(())
}

fn users(rt: Runtime, on: &RunningServer) -> Result<Vec<DbUser>> {
    let rows = query(
        rt,
        on,
        "SELECT u.User, u.Host, COALESCE(GROUP_CONCAT(d.Db ORDER BY d.Db SEPARATOR ','), '')
         FROM mysql.user u LEFT JOIN mysql.db d ON d.User = u.User AND d.Host = u.Host
         GROUP BY u.User, u.Host ORDER BY u.User, u.Host;",
    )?;
    Ok(rows
        .into_iter()
        .filter(|r| r.len() >= 3 && !r[0].is_empty())
        .map(|r| DbUser {
            builtin: flavor(rt).builtin_users.contains(&r[0].as_str()),
            databases: r[2].split(',').filter(|s| !s.is_empty()).map(|s| s.replace("\\_", "_")).collect(),
            name: r[0].clone(),
            host: r[1].clone(),
        })
        .collect())
}

/// `_` stands for any character in a GRANT's database name: written as `\_` it is only itself.
fn create_user_sql(name: &str, password: &str, databases: &[String]) -> String {
    let mut sql = format!("CREATE USER '{name}'@'%' IDENTIFIED BY {};\n", sql_string(password));
    for d in databases {
        sql.push_str(&format!("GRANT ALL PRIVILEGES ON `{}`.* TO '{name}'@'%';\n", d.replace('_', "\\_")));
    }
    sql
}

/// A user that may connect from this PC (`%`: the server listens on 127.0.0.1 only) with all rights
/// on `databases`.
fn create_user(rt: Runtime, on: &RunningServer, name: &str, password: &str, databases: &[String]) -> Result<()> {
    db::check_name("user", name)?;
    db::check_password(password)?;
    for d in databases {
        db::check_name("database", d)?;
    }
    query(rt, on, &create_user_sql(name, password, databases))?;
    tracing::info!("{}: created user {name}", rt.name());
    Ok(())
}

fn set_user_password(rt: Runtime, on: &RunningServer, name: &str, host: &str, password: &str) -> Result<()> {
    db::check_name("user", name)?;
    check_host(host)?;
    db::check_password(password)?;
    if name == "root" {
        bail!("Use Set root password for root: Essenv keeps that one");
    }
    query(rt, on, &format!("ALTER USER '{name}'@'{host}' IDENTIFIED BY {};", sql_string(password)))?;
    tracing::info!("{}: changed the password of {name}@{host}", rt.name());
    Ok(())
}

fn drop_user(rt: Runtime, on: &RunningServer, name: &str, host: &str) -> Result<()> {
    db::check_name("user", name)?;
    check_host(host)?;
    if flavor(rt).builtin_users.contains(&name) {
        bail!("{name} is {}'s own account", rt.name());
    }
    query(rt, on, &format!("DROP USER '{name}'@'{host}';"))?;
    tracing::info!("{}: dropped user {name}@{host}", rt.name());
    Ok(())
}

fn has_root_password(rt: Runtime) -> bool {
    password_file(rt).exists()
}

/// Give every root account this password (None: no password again), then keep it encrypted so
/// Essenv's own actions still log in.
fn set_root_password(rt: Runtime, on: &RunningServer, password: Option<&str>) -> Result<()> {
    match password {
        Some(p) if rt == Runtime::MySQL => db::check_ascii_password(rt.name(), p)?,
        Some(p) => db::check_password(p)?,
        None => {}
    }
    let hosts: Vec<String> = query(rt, on, "SELECT Host FROM mysql.user WHERE User = 'root';")?.into_iter().filter_map(|r| r.into_iter().next()).collect();
    for h in &hosts {
        check_host(h)?;
    }
    let value = sql_string(password.unwrap_or(""));
    let sql: String = hosts.iter().map(|h| format!("ALTER USER 'root'@'{h}' IDENTIFIED BY {value};\n")).collect();
    query(rt, on, &sql)?;
    db::write_password(&password_file(rt), password)?;
    tracing::info!("{}: root password {}", rt.name(), if password.is_some() { "set" } else { "removed" });
    Ok(())
}

/// The dump command for `database` into `file`: everything needed to load it elsewhere (routines,
/// triggers, events), one consistent snapshot (`--single-transaction`), binary columns as hex.
fn dump_command(rt: Runtime, on: &RunningServer, database: &str, file: &Path) -> Result<Command> {
    let mut c = tool(rt, on, flavor(rt).dump)?;
    c.args(["--single-transaction", "--routines", "--triggers", "--events", "--hex-blob", "--default-character-set=utf8mb4"]);
    if rt == Runtime::MySQL {
        // No GTID lines: they only load into a server with GTIDs on.
        c.arg("--set-gtid-purged=OFF");
    }
    c.arg(format!("--result-file={}", file.display())).arg(database);
    Ok(c)
}

/// Export `database` to a .sql file with the version's own dump tool.
fn export(ctx: &TaskCtx, rt: Runtime, on: &RunningServer, database: &str, file: &Path) -> Result<u64> {
    db::check_name("database", database)?;
    (ctx.log)(format!("Exporting {database} with {}...", flavor(rt).dump));
    let size = db::export_to(file, |part| ctx.run(dump_command(rt, on, database, part)?))?;
    tracing::info!("{}: exported {database} to {}", rt.name(), file.display());
    Ok(size)
}

/// Load a .sql file into `database` with the version's own client (stops at the first error).
fn import(ctx: &TaskCtx, rt: Runtime, on: &RunningServer, database: &str, file: &Path) -> Result<()> {
    db::check_name("database", database)?;
    let input = db::check_import_file(file)?;
    (ctx.log)(format!("Importing {} into {database}...", file.display()));
    let mut c = tool(rt, on, flavor(rt).client)?;
    c.args(["--default-character-set=utf8mb4", database]);
    ctx.run_with_input(c, input.into())?;
    tracing::info!("{}: imported {} into {database}", rt.name(), file.display());
    Ok(())
}

/// A terminal with the server's client connected as root (to `database`, if given).
fn open_shell(rt: Runtime, on: &RunningServer, database: Option<&str>) -> Result<()> {
    let mut c = tool(rt, on, flavor(rt).client)?;
    if let Some(d) = database {
        db::check_name("database", d)?;
        c.arg(d);
    }
    proc::in_terminal(&mut c).spawn().with_context(|| format!("starting {}", flavor(rt).client))?;
    Ok(())
}

/// Delete every database (the data folder); the next start makes a new one. The server must be stopped.
fn remove_data(rt: Runtime) -> Result<()> {
    let data = data_dir(rt);
    if data.exists() {
        crate::paths::remove_folder(&data)?;
    }
    // A new data folder has root without a password again.
    db::write_password(&password_file(rt), None)?;
    tracing::info!("{}: data folder removed", rt.name());
    Ok(())
}

// ------------------------------------------------------------------ as a server

/// MariaDB or MySQL.
pub struct Mysqld(pub Runtime);

impl super::Server for Mysqld {
    fn runtime(&self) -> Runtime {
        self.0
    }
    fn config_path(&self) -> PathBuf {
        config_path(self.0)
    }
    fn logs(&self) -> Vec<(String, PathBuf)> {
        logs(self.0)
    }
    fn prepare(&self, _version: Option<&str>) -> Result<()> {
        ensure_prefix(self.0)
    }
    fn config_ports(&self) -> Vec<u16> {
        vec![current_port(self.0)]
    }
    fn check_config(&self, version: &str, text: &str) -> Result<()> {
        check_config(self.0, version, text)
    }
    fn spec(&self, version: &str, _sites: &[crate::config::ServerSite]) -> Result<ServerSpec> {
        spec(self.0, version)
    }
    fn exit_reason(&self) -> Vec<String> {
        exit_reason(self.0)
    }
    fn data_dir(&self, _version: Option<&str>) -> Option<PathBuf> {
        Some(data_dir(self.0))
    }
    fn after_start(&self, on: &super::RunningServer) {
        let (rt, on) = (self.0, on.clone());
        std::thread::spawn(move || after_start(rt, &on));
    }
    fn database(&self) -> Option<&dyn DatabaseServer> {
        Some(self)
    }
}

impl DatabaseServer for Mysqld {
    fn info(&self, _version: Option<&str>) -> DatabaseInfo {
        DatabaseInfo {
            port: current_port(self.0),
            root_password: has_root_password(self.0),
            has_data: has_data(self.0),
            data_dir: data_dir(self.0).to_string_lossy().into_owned(),
            other_data: Vec::new(),
            mongosh: None,
        }
    }
    fn databases(&self, on: &RunningServer) -> Result<Vec<Database>> {
        databases(self.0, on)
    }
    fn create_database(&self, on: &RunningServer, name: &str) -> Result<()> {
        create_database(self.0, on, name)
    }
    fn drop_database(&self, on: &RunningServer, name: &str) -> Result<()> {
        drop_database(self.0, on, name)
    }
    fn users(&self, on: &RunningServer) -> Result<Vec<DbUser>> {
        users(self.0, on)
    }
    fn create_user(&self, on: &RunningServer, name: &str, password: &str, databases: &[String]) -> Result<()> {
        create_user(self.0, on, name, password, databases)
    }
    fn set_user_password(&self, on: &RunningServer, name: &str, host: &str, password: &str) -> Result<()> {
        set_user_password(self.0, on, name, host, password)
    }
    fn drop_user(&self, on: &RunningServer, name: &str, host: &str) -> Result<()> {
        drop_user(self.0, on, name, host)
    }
    fn set_root_password(&self, on: &RunningServer, password: Option<&str>, control: &dyn Control) -> Result<()> {
        set_root_password(self.0, on, password)?;
        control.stop_tools();
        Ok(())
    }
    fn open_shell(&self, on: &RunningServer, database: Option<&str>) -> Result<()> {
        open_shell(self.0, on, database)
    }
    fn export(&self, ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<u64> {
        export(ctx, self.0, on, database, file)
    }
    fn import(&self, ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<()> {
        import(ctx, self.0, on, database, file)
    }
    fn remove_data(&self, _version: Option<&str>) -> Result<()> {
        remove_data(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_release_lists() {
        let majors: Majors = serde_json::from_str(
            r#"{"major_releases": [
                {"release_id": "13.3", "release_status": "Preview", "release_support_type": null},
                {"release_id": "13.2", "release_status": "RC", "release_support_type": "Rolling"},
                {"release_id": "13.1", "release_status": "Stable", "release_support_type": "Rolling"},
                {"release_id": "12.3", "release_status": "Stable", "release_support_type": "Long Term Support"}]}"#,
        )
        .unwrap();
        assert_eq!(stable_lines(&majors), [("13.1".to_string(), "rolling".to_string()), ("12.3".to_string(), "LTS".to_string())]);
        let releases: Releases = serde_json::from_str(
            r#"{"releases": {"12.3.4": {"files": [
                {"file_name": "mariadb-12.3.4.tar.gz", "file_download_url": "http://x/src", "checksum": {"sha256sum": "aa"}},
                {"file_name": "mariadb-12.3.4-winx64-debugsymbols.zip", "file_download_url": "http://x/dbg", "checksum": {"sha256sum": "bb"}},
                {"file_name": "mariadb-12.3.4-winx64.zip", "file_download_url": "http://downloads.mariadb.org/rest-api/mariadb/12.3.4/mariadb-12.3.4-winx64.zip", "checksum": {"sha256sum": "cc"}}]},
              "12.3.3": {"files": [{"file_name": "mariadb-12.3.3.tar.gz", "file_download_url": "http://x", "checksum": null}]}}}"#,
        )
        .unwrap();
        let zips = windows_zips(&releases, "LTS");
        assert_eq!(zips.len(), 1, "a release without a Windows zip is skipped");
        assert_eq!(zips[0].version, "12.3.4");
        assert_eq!(zips[0].url, "https://downloads.mariadb.org/rest-api/mariadb/12.3.4/mariadb-12.3.4-winx64.zip");
        assert_eq!(zips[0].sha256.as_deref(), Some("cc"));
        assert_eq!(zips[0].label, "LTS");
    }

    #[test]
    fn picks_the_mysql_lines_from_the_tags() {
        let tags: Vec<String> =
            ["8.0.44", "8.4.11", "8.4.13", "9.6.1", "9.7.2", "9.7.4", "26.7.0", "26.10.0", "26.10.0.1", "cluster-26.10.0", "9.7.4-rc"].map(String::from).to_vec();
        let lines = mysql_lines(&tags);
        let short: Vec<(&str, &str, &str)> = lines.iter().map(|(l, label, v)| (l.as_str(), label.as_str(), v[0].as_str())).collect();
        assert_eq!(short, [("26.10", "innovation", "26.10.0"), ("9.7", "LTS", "9.7.4"), ("8.4", "LTS", "8.4.13")]);
        assert_eq!(lines[2].2, ["8.4.13", "8.4.11"], "versions newest first, for the archive fallback");
        // No innovation line newer than the newest LTS: only the LTS lines.
        let only_lts = mysql_lines(&["8.4.13".into(), "9.6.1".into(), "9.7.4".into()]);
        assert_eq!(only_lts.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["9.7", "8.4"]);
        assert_eq!(mysql_urls("9.7", "9.7.4")[0], "https://cdn.mysql.com/Downloads/MySQL-9.7/mysql-9.7.4-winx64.zip");
    }

    #[test]
    fn the_data_folder_can_be_moved_in_my_ini() {
        let ini = |line: &str| format!("[client]\ndatadir=C:/client\n[mysqld] # the server\nport=3307\n{line}\n");
        let dir = |line: &str| data_dir_in(&ini(line)).map(|d| d.to_string_lossy().into_owned());
        assert_eq!(dir("datadir=\"D:/my #1 data\" # moved").as_deref(), Some("D:/my #1 data"));
        assert_eq!(dir(r"datadir = D:\\data").as_deref(), Some(r"D:\data"));
        assert_eq!(dir("#datadir=D:/x"), None);
        assert_eq!(dir("datadir=D:/a\ndatadir=D:/b").as_deref(), Some("D:/b"), "the last one wins");
        assert_eq!(port(&ini("")), 3307);
        assert!(check_ini(&ini("datadir=data")).unwrap_err().to_string().contains("full path"));
        check_ini(&ini("datadir=D:/data")).unwrap();
        // Essenv's own my.ini means Essenv's own folder.
        for rt in [Runtime::MariaDB, Runtime::MySQL] {
            assert_eq!(data_dir_in(&default_config(rt, 3306)).unwrap(), PathBuf::from(ini_path(&default_data_dir(rt))));
        }
    }

    #[test]
    fn a_user_only_gets_rights_on_the_picked_databases() {
        let sql = create_user_sql("shop", "p'w", &["shop_dev".into(), "blog".into()]);
        assert_eq!(sql, "CREATE USER 'shop'@'%' IDENTIFIED BY 'p''w';\nGRANT ALL PRIVILEGES ON `shop\\_dev`.* TO 'shop'@'%';\nGRANT ALL PRIVILEGES ON `blog`.* TO 'shop'@'%';\n");
    }

    #[test]
    #[ignore = "network"]
    fn mariadb_live_list() {
        let list = fetch_mariadb_versions().unwrap();
        assert!(list.iter().any(|r| r.label == "LTS"), "{} versions", list.len());
        // MariaDB publishes none for a few old releases (11.4.0).
        assert!(list[0].sha256.is_some(), "no checksum for {}", list[0].version);
        list.iter().for_each(|r| crate::validate::download_url(&r.url).unwrap());
    }

    #[test]
    #[ignore = "network"]
    fn mysql_live_list() {
        let list = fetch_mysql_versions().unwrap();
        for r in &list {
            println!("{} [{}] {}", r.version, r.label, r.url);
        }
        assert!(list.iter().any(|r| r.label == "LTS"));
        list.iter().for_each(|r| crate::validate::download_url(&r.url).unwrap());
    }

    #[test]
    fn the_default_config_listens_on_localhost_only() {
        for rt in [Runtime::MariaDB, Runtime::MySQL] {
            let c = default_config(rt, 3306);
            assert!(c.contains("bind-address=127.0.0.1") && c.contains("character-set-server=utf8mb4"));
            assert!(!c.contains('\\'), "paths use forward slashes: {c}");
            assert!(c.contains(&format!("servers/{}/data", rt.slug())));
            assert_eq!(port(&c), 3306);
            check_ini(&c).unwrap();
        }
        assert!(default_config(Runtime::MySQL, 3306).contains("mysqlx=OFF"));
        assert!(!default_config(Runtime::MariaDB, 3306).contains("mysqlx"));
    }

    #[test]
    fn finds_the_server_port() {
        assert_eq!(port("[client]\nport=1111\n[mysqld]\n# port=2222\nport = 3307\n"), 3307);
        assert_eq!(port("[mariadb]\nport=\"3310\"\n"), 3310);
        assert_eq!(port("[client]\nport=1111\n"), DEFAULT_PORT);
    }

    #[test]
    fn broken_option_files_are_refused() {
        assert!(check_ini("[mysqld]\nport=3306\nskip-name-resolve\n").is_ok());
        assert!(check_ini("port=3306\n[mysqld]\n").unwrap_err().to_string().contains("before the first"));
        assert!(check_ini("[mysqld\nport=3306\n").unwrap_err().to_string().contains("closing ]"));
        assert!(check_ini("[client]\nport=3306\n").unwrap_err().to_string().contains("[mysqld]"));
        assert!(check_ini("[mysqld]\nwhat is this\n").unwrap_err().to_string().contains("not an option"));
    }

    #[test]
    fn error_lines_lose_their_tags() {
        assert_eq!(error_text("2026-12-07T10:00:00Z 0 [ERROR] [MY-000067] [Server] unknown variable 'x=1'."), "unknown variable 'x=1'.");
        assert_eq!(error_text("2026-12-07 10:00:00 0 [ERROR] mariadbd: unknown variable 'x=1'"), "mariadbd: unknown variable 'x=1'");
    }

    #[test]
    fn batch_values_are_unescaped() {
        assert_eq!(unescape(r"a\tb\nc\\d"), "a\tb\nc\\d");
    }
}
