//! PostgreSQL: EDB's Windows binaries zips (versions from postgresql.org's `versions.json`: the
//! supported majors and their newest minor), run with Essenv's own `postgresql.conf` and
//! `pg_hba.conf` in `<data>\servers\postgresql`. Data is tied to the major version, so each major
//! has its own folder (`data-19`), made on its first start with `initdb -U postgres -E UTF8
//! --no-locale`. A folder from an older major can be upgraded into the current one with
//! `pg_upgrade` (both versions installed) or removed; it is never touched otherwise.
//!
//! Logins: only from 127.0.0.1 / ::1. `postgres` has no password until one is set (pg_hba `trust`
//! for it); every other user needs its password (`scram-sha-256`). Databases and users are managed
//! through the version's own `psql`, SQL on stdin, the password (if one is set) in `PGPASSWORD`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::database::{Control, DatabaseInfo, DatabaseServer, OtherData};
use super::db::{self, Database, DbUser, pg_string};
use super::{RunningServer, ServerSpec};
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime};
use crate::tasks::TaskCtx;

const VERSIONS: &str = "https://www.postgresql.org/versions.json";
pub const DEFAULT_PORT: u16 = 5432;
const RT: Runtime = Runtime::PostgreSQL;
/// psql's field separator: a character no name or number contains.
const SEP: char = '\u{1f}';

/// Databases PostgreSQL keeps for itself: listed, never dropped.
pub const SYSTEM_DATABASES: [&str; 3] = ["postgres", "template0", "template1"];
const ADMIN: &str = "postgres";

/// `<data>\servers\postgresql`.
pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join(RT.slug())
}

pub fn config_path() -> PathBuf {
    prefix().join("postgresql.conf")
}

fn hba_path() -> PathBuf {
    prefix().join("pg_hba.conf")
}

fn logs_dir() -> PathBuf {
    prefix().join("logs")
}

fn log_file() -> PathBuf {
    logs_dir().join("postgresql.log")
}

/// postgres's password is kept per data folder (each major's folder has its own postgres).
fn password_file_of(major: u32) -> PathBuf {
    prefix().join(format!("root-password-{major}.bin"))
}

pub fn logs() -> Vec<(String, PathBuf)> {
    vec![("postgresql.log".into(), log_file())]
}

/// The major of a version: "19.0" -> 19, "18.7" -> 18.
fn major(version: &str) -> u32 {
    version.split('.').next().and_then(|m| m.parse().ok()).unwrap_or(0)
}

/// The data folder of a major: `data-19`.
fn data_dir_of(major: u32) -> PathBuf {
    prefix().join(format!("data-{major}"))
}

/// Majors that have a data folder, newest first.
fn data_majors() -> Vec<u32> {
    let mut out: Vec<u32> = std::fs::read_dir(prefix())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("data-")?.parse().ok())
        .filter(|m| data_dir_of(*m).join("PG_VERSION").is_file())
        .collect();
    out.sort_unstable_by(|a, b| b.cmp(a));
    out
}

/// The major whose data folder and password are used with `version` (the one that runs, else the one
/// a start would use); without any version, the newest folder there is.
fn used_major(version: Option<&str>) -> u32 {
    version.map(major).or_else(|| data_majors().first().copied()).unwrap_or(0)
}

fn bin(version: &str, exe: &str) -> Result<PathBuf> {
    let p = crate::paths::install_dir(RT, version).join("bin").join(exe);
    if !p.is_file() {
        bail!("PostgreSQL {version} is not installed (no {exe})");
    }
    Ok(p)
}

// ------------------------------------------------------------------ versions

#[derive(Deserialize)]
struct Line {
    major: String,
    #[serde(rename = "latestMinor")]
    latest_minor: String,
    supported: bool,
    current: bool,
    #[serde(rename = "eolDate")]
    eol_date: String,
}

/// (version, label) of each supported major's newest release, newest first.
fn supported_releases(lines: &[Line]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = lines
        .iter()
        .filter(|l| l.supported && l.major.chars().all(|c| c.is_ascii_digit()))
        .map(|l| {
            let label = if l.current { "newest".to_string() } else { format!("supported until {}", l.eol_date.get(..7).unwrap_or(&l.eol_date)) };
            (format!("{}.{}", l.major, l.latest_minor), label)
        })
        .collect();
    out.sort_by_key(|(v, _)| std::cmp::Reverse(runtime::version_key(v)));
    out
}

fn edb_url(version: &str, build: u32) -> String {
    format!("https://get.enterprisedb.com/postgresql/postgresql-{version}-{build}-windows-x64-binaries.zip")
}

/// The newest release of every supported major that EDB has a Windows zip for.
pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let client = runtime::http()?;
    let lines: Vec<Line> = client.get(VERSIONS).send()?.error_for_status()?.json().context("reading postgresql.org's version list")?;
    let releases = supported_releases(&lines);
    let found: Vec<Option<RemoteVersion>> = std::thread::scope(|scope| {
        let handles: Vec<_> = releases
            .iter()
            .map(|(version, label)| {
                let client = &client;
                scope.spawn(move || {
                    // EDB's build number is 1, now and then 2 when they rebuilt a release.
                    [2, 1].into_iter().map(|b| edb_url(version, b)).find(|url| client.head(url).send().is_ok_and(|r| r.status().is_success())).map(|url| {
                        RemoteVersion { version: version.clone(), url, label: label.clone(), npm: None, sha256: None }
                    })
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    let out: Vec<RemoteVersion> = found.into_iter().flatten().collect();
    if out.is_empty() {
        bail!("no PostgreSQL release for Windows found on get.enterprisedb.com");
    }
    Ok(out)
}

// ------------------------------------------------------------------ config

/// Forward slashes: PostgreSQL reads backslashes in its config as escapes.
fn conf_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The postgresql.conf Essenv starts with: 127.0.0.1 only, one log file in Essenv's folder.
fn default_config(port: u16) -> String {
    format!(
        r#"# PostgreSQL, started by Essenv. Edit freely; restart PostgreSQL to use your changes.
# Data folder and pg_hba.conf are given by Essenv when it starts the server.
listen_addresses = '127.0.0.1'
port = {port}
max_connections = 100
shared_buffers = 128MB
# Only this PC can connect (postgres has no password until you set one on the Users tab).
password_encryption = scram-sha-256
logging_collector = on
log_directory = '{logs}'
log_filename = 'postgresql.log'
log_rotation_age = 0
log_rotation_size = 0
log_line_prefix = '%m [%p] '
# Log statements slower than this many ms (-1: off).
log_min_duration_statement = -1
datestyle = 'iso, mdy'
"#,
        // A quote in a value is doubled (a Windows user folder can have an apostrophe).
        logs = conf_path(&logs_dir()).replace('\'', "''"),
    )
}

/// Essenv's pg_hba.conf: only local addresses; `postgres` without a password until one is set.
fn hba(postgres_has_password: bool) -> String {
    let admin = if postgres_has_password { "scram-sha-256" } else { "trust" };
    format!(
        "# Written by Essenv (rewritten when the postgres password is set or removed).\n\
         # TYPE  DATABASE  USER      ADDRESS        METHOD\n\
         host    all       postgres  127.0.0.1/32   {admin}\n\
         host    all       postgres  ::1/128        {admin}\n\
         host    all       all       127.0.0.1/32   scram-sha-256\n\
         host    all       all       ::1/128        scram-sha-256\n"
    )
}

/// A line of postgresql.conf without its comment, and whether every quote in it is closed. A `#`
/// inside quotes is text (`log_line_prefix = '#%p '`); `''` and `\'` are a quote in the text.
fn without_comment(line: &str) -> (&str, bool) {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '\'' => quoted = !quoted,
            '#' if !quoted => return (line[..i].trim(), true),
            _ => {}
        }
    }
    (line.trim(), !quoted)
}

/// The `port` setting, else 5432.
pub fn port(text: &str) -> u16 {
    let mut found = DEFAULT_PORT;
    for line in text.lines() {
        let line = without_comment(line).0;
        if let Some((k, v)) = line.split_once('=').or_else(|| line.split_once(char::is_whitespace)) {
            if k.trim() == "port" {
                if let Ok(p) = v.trim().trim_matches('\'').parse() {
                    found = p; // the last one wins, as in PostgreSQL
                }
            }
        }
    }
    found
}

fn current_port() -> u16 {
    port(&std::fs::read_to_string(config_path()).unwrap_or_default())
}

/// Folders and postgresql.conf on first use, and pg_hba.conf matching whether this major's postgres
/// has a password.
fn ensure_prefix(major: u32) -> Result<()> {
    std::fs::create_dir_all(logs_dir())?;
    if !config_path().exists() {
        // Another PostgreSQL (an installed Windows service) often has 5432: take the next free one.
        let port = (DEFAULT_PORT..DEFAULT_PORT + 10).find(|p| super::ports::owner(*p).is_none()).unwrap_or(DEFAULT_PORT);
        if port != DEFAULT_PORT {
            tracing::info!("PostgreSQL: port {DEFAULT_PORT} is taken, Essenv's server gets {port}");
        }
        std::fs::write(config_path(), default_config(port))?;
    }
    let want = hba(password_file_of(major).exists());
    if std::fs::read_to_string(hba_path()).ok().as_deref() != Some(want.as_str()) {
        std::fs::write(hba_path(), want)?;
    }
    Ok(())
}

/// The shape of postgresql.conf: `name = value` (or `name value`) lines.
fn check_conf(text: &str) -> Result<()> {
    for (n, raw) in text.lines().enumerate() {
        let (line, closed) = without_comment(raw);
        if line.is_empty() {
            continue;
        }
        let key = line.split(|c: char| c == '=' || c.is_whitespace()).next().unwrap_or("");
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
            bail!("line {}: not a setting: {line}", n + 1);
        }
        if !closed {
            bail!("line {}: a quote is not closed: {line}", n + 1);
        }
    }
    if port(text) == 0 {
        bail!("port must be 1 to 65535");
    }
    Ok(())
}

/// Essenv's shape check, then PostgreSQL's own: `postgres -C port` reads the whole file and stops
/// at an unknown setting or a bad value (it needs a data folder: without one, only Essenv's check).
pub fn check_config(version: &str, text: &str) -> Result<()> {
    check_conf(text)?;
    std::fs::create_dir_all(logs_dir())?;
    let mut data = data_dir_of(major(version));
    // No data folder yet: a throwaway one to check against (a few seconds), deleted afterwards.
    let scratch = prefix().join(".check-data");
    if !data.join("PG_VERSION").is_file() {
        let _ = std::fs::remove_dir_all(&scratch);
        init_data(version, &scratch, None)?;
        data = scratch.clone();
    }
    let result = run_check(version, &data, text);
    if data == scratch {
        let _ = std::fs::remove_dir_all(&scratch);
    }
    result
}

fn run_check(version: &str, data: &Path, text: &str) -> Result<()> {
    let tmp = prefix().join("postgresql.conf.essenv-check");
    std::fs::write(&tmp, text)?;
    let out = proc::command(bin(version, "postgres.exe")?)
        .arg("-D")
        .arg(&data)
        .arg("-c")
        .arg(format!("config_file={}", tmp.display()))
        .args(["-C", "port"])
        .stdin(Stdio::null())
        .output();
    let _ = std::fs::remove_file(&tmp);
    let out = out.context("running postgres -C")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
        bail!("{}", lines.join("\n").replace("postgresql.conf.essenv-check", "postgresql.conf"));
    }
    Ok(())
}

// ------------------------------------------------------------------ data folders

/// Make this major's data folder the first time (`initdb`). Its own pg_hba.conf says `trust`: it is
/// only read by `pg_upgrade`, Essenv's starts use Essenv's pg_hba.conf. `checksums`: an `initdb` flag
/// for the page checksums (None: that version's own default).
fn init_data(version: &str, data: &Path, checksums: Option<&str>) -> Result<()> {
    if data.exists() && std::fs::read_dir(data)?.next().is_some() {
        bail!("{} is not empty but has no databases: move it away or use Remove data", data.display());
    }
    tracing::info!("creating PostgreSQL's data folder {} with {version}", data.display());
    let out = proc::command(bin(version, "initdb.exe")?)
        .arg("-D")
        .arg(data)
        .args(["-U", ADMIN, "-E", "UTF8", "--no-locale", "--auth=trust"])
        .args(checksums)
        .stdin(Stdio::null())
        .output()
        .context("running initdb")?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        let _ = std::fs::remove_dir_all(data);
        bail!("initdb failed: {}", text.trim());
    }
    db::set_data_version(data, version)?;
    Ok(())
}

fn prepare_data(version: &str) -> Result<PathBuf> {
    let data = data_dir_of(major(version));
    if !data.join("PG_VERSION").is_file() {
        init_data(version, &data, None)?;
    } else if db::data_version(&data).as_deref() != Some(version) {
        // A newer minor of the same major opens it as is.
        db::set_data_version(&data, version)?;
    }
    Ok(data)
}

/// Data folders of other majors than the one in use.
fn other_data(current: Option<u32>) -> Vec<OtherData> {
    let installed = runtime::installed_versions(RT);
    data_majors()
        .into_iter()
        .filter(|m| Some(*m) != current)
        .map(|m| OtherData {
            major: m,
            path: data_dir_of(m).to_string_lossy().into_owned(),
            size: db::dir_size(&data_dir_of(m)) as f64,
            old_version: installed.iter().find(|v| major(v) == m).cloned(),
        })
        .collect()
}

/// Delete the data folder of another major (never the one in use).
fn remove_other_data(current: Option<u32>, m: u32) -> Result<()> {
    if current == Some(m) {
        bail!("PostgreSQL {m}'s data is in use: use Remove data");
    }
    let data = data_dir_of(m);
    if !data.join("PG_VERSION").is_file() {
        bail!("there is no data folder for PostgreSQL {m}");
    }
    crate::paths::remove_folder(&data)?;
    let _ = std::fs::remove_file(password_file_of(m));
    tracing::info!("PostgreSQL: removed the data of {m}");
    Ok(())
}

/// Whether a data folder has page checksums, from its version's `pg_controldata`.
fn has_checksums(version: &str, data: &Path) -> Result<bool> {
    let out = proc::command(bin(version, "pg_controldata.exe")?)
        .arg("-D")
        .arg(data)
        // Its labels are translated otherwise.
        .env("LC_ALL", "C")
        .env("LC_MESSAGES", "C")
        .stdin(Stdio::null())
        .output()
        .context("running pg_controldata")?;
    if !out.status.success() {
        bail!("pg_controldata failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(checksums_on(&String::from_utf8_lossy(&out.stdout)))
}

/// "Data page checksum version: 0" (off) or 1 in pg_controldata's output.
fn checksums_on(controldata: &str) -> bool {
    controldata.lines().find_map(|l| l.strip_prefix("Data page checksum version:")).is_some_and(|v| v.trim() != "0")
}

/// The `initdb` flag that gives a new data folder the old one's checksum setting: pg_upgrade needs
/// both the same. PostgreSQL 18 turned them on by default (and only knows the "no" flag since then).
fn checksum_flag(old_has: bool, new_major: u32) -> Option<&'static str> {
    match old_has {
        true => Some("--data-checksums"),
        false if new_major >= 18 => Some("--no-data-checksums"),
        false => None,
    }
}

/// The pg_upgrade command (`-b`/`-d`: old, `-B`/`-D`: new), on ports nobody uses by default.
fn pg_upgrade_command(old_version: &str, new_version: &str, old_data: &Path, new_data: &Path) -> Result<Command> {
    let mut c = proc::command(bin(new_version, "pg_upgrade.exe")?);
    c.arg("-b")
        .arg(crate::paths::install_dir(RT, old_version).join("bin"))
        .arg("-B")
        .arg(crate::paths::install_dir(RT, new_version).join("bin"))
        .arg("-d")
        .arg(old_data)
        .arg("-D")
        .arg(new_data)
        .args(["-U", ADMIN, "-p", "50432", "-P", "50433"]);
    Ok(c)
}

/// Run pg_upgrade from `old` to `new` (version, data folder). The new data is made in `work` and only
/// gets its name when everything worked: a start never opens a half upgraded folder, whatever is
/// left of a failed or cancelled upgrade.
fn upgrade_into(ctx: &TaskCtx, old: (&str, &Path), new: (&str, &Path), work: &Path) -> Result<()> {
    crate::paths::remove_folder(work)?; // left over from an earlier try
    std::fs::create_dir_all(work)?;
    let making = work.join("data");
    let job = super::job::Job::new();
    let result = (|| -> Result<()> {
        (ctx.log)(format!("Making PostgreSQL {}'s data folder...", major(new.0)));
        init_data(new.0, &making, checksum_flag(has_checksums(old.0, old.1)?, major(new.0)))?;
        ctx.check()?;
        (ctx.log)(format!("Running pg_upgrade from {} to {}...", old.0, new.0));
        let mut c = pg_upgrade_command(old.0, new.0, old.1, &making)?;
        c.current_dir(work);
        ctx.run_in(job.as_ref(), c)
    })();
    if let Err(e) = result {
        // The servers pg_upgrade started run on their own: Cancel ends only pg_upgrade.
        for (version, data) in [old, (new.0, making.as_path())] {
            stop_leftover(version, data);
        }
        // PostgreSQL makes a child process suspended and wakes it up a moment later. One whose server was
        // ended in between sleeps for good and keeps the files in use: only the job still knows it.
        drop(job);
        // What was just ended may hold its files for a moment longer.
        let mut removed = crate::paths::remove_folder(work);
        for _ in 0..20 {
            if removed.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            removed = crate::paths::remove_folder(work);
        }
        if let Err(left) = removed {
            tracing::warn!("a stopped PostgreSQL upgrade left {}: {left:#}", work.display());
        }
        return Err(if (ctx.cancelled)() { e } else { e.context("pg_upgrade failed (its output says why)") });
    }
    db::set_data_version(&making, new.0)?;
    let _ = std::fs::remove_dir(new.1); // an empty one is in the way
    std::fs::rename(&making, new.1).with_context(|| format!("moving the upgraded data to {}", new.1.display()))?;
    let _ = std::fs::remove_dir_all(work);
    Ok(())
}

/// The servers of this version that run on this data folder (their process ids). Read from the
/// processes: a server that is only starting has no postmaster.pid yet, and `pg_ctl` misses it.
fn servers_on(version: &str, data: &Path) -> Vec<u32> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let (Ok(exe), Ok(mut sys)) = (bin(version, "postgres.exe"), System::new()) else { return Vec::new() };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(UpdateKind::Always).with_cmd(UpdateKind::Always));
    let same = |a: &str, b: &Path| a.replace('\\', "/").trim_matches(['"', '/']).eq_ignore_ascii_case(conf_path(b).trim_end_matches('/'));
    sys.processes()
        .values()
        .filter(|p| p.exe().is_some_and(|e| same(&e.to_string_lossy(), &exe)) && p.cmd().iter().any(|arg| same(&arg.to_string_lossy(), data)))
        .map(|p| p.pid().as_u32())
        .collect()
}

/// Stop the servers pg_upgrade left running on a data folder nobody else uses: cleanly, else (one
/// that is only starting takes no stop yet) by ending the process. PostgreSQL recovers from that on
/// its next start, and pg_upgrade does so first.
fn stop_leftover(version: &str, data: &Path) {
    let mut quiet = 0;
    for _ in 0..40 {
        let left = servers_on(version, data);
        if left.is_empty() {
            quiet += 1;
            // Twice: one may have been started in the moment pg_upgrade was ended.
            if quiet == 2 {
                return;
            }
        } else {
            quiet = 0;
            let stopped = bin(version, "pg_ctl.exe").and_then(|exe| Ok(proc::command(exe).arg("stop").arg("-D").arg(data).args(["-m", "fast", "-w", "-t", "20"]).stdin(Stdio::null()).output()?));
            if !stopped.is_ok_and(|out| out.status.success()) {
                left.into_iter().for_each(super::kill_pid_tree);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    tracing::warn!("a PostgreSQL {version} started by pg_upgrade still runs on {}", data.display());
}

/// Upgrade the data of an older major into `new_version`'s (both stopped, both installed). Its
/// major's folder must not have databases of its own yet; the old folder stays.
pub fn upgrade_data(ctx: &TaskCtx, from: u32, new_version: &str) -> Result<()> {
    let to = major(new_version);
    if from >= to {
        bail!("PostgreSQL {from}'s data cannot be upgraded to {new_version}");
    }
    let Some(old_version) = runtime::installed_versions(RT).into_iter().find(|v| major(v) == from) else {
        bail!("pg_upgrade needs PostgreSQL {from} installed too: install it on the Versions tab");
    };
    let old_data = data_dir_of(from);
    if !old_data.join("PG_VERSION").is_file() {
        bail!("there is no data folder for PostgreSQL {from}");
    }
    let new_data = data_dir_of(to);
    if new_data.join("PG_VERSION").is_file() {
        bail!("PostgreSQL {to} already has a data folder: remove its data first (Remove data), then upgrade");
    }
    if new_data.exists() && std::fs::read_dir(&new_data)?.next().is_some() {
        bail!("{} is not empty but has no databases: move it away, then upgrade", new_data.display());
    }
    upgrade_into(ctx, (&old_version, &old_data), (new_version, &new_data), &prefix().join("pg_upgrade"))?;
    // The roles came along, postgres's password with them.
    if password_file_of(from).exists() {
        std::fs::copy(password_file_of(from), password_file_of(to))?;
    }
    (ctx.log)(format!("PostgreSQL {from}'s databases are now in {to}. The old folder stays until you remove it."));
    tracing::info!("PostgreSQL: upgraded data from {from} to {to}");
    Ok(())
}

// ------------------------------------------------------------------ running

/// postgres's password in the data folder of this version's major.
pub fn root_password(version: &str) -> Option<String> {
    db::read_password(&password_file_of(major(version)))
}

fn with_password(c: &mut Command, version: &str) {
    match root_password(version) {
        Some(p) => c.env("PGPASSWORD", p),
        None => c.env_remove("PGPASSWORD"),
    };
}

/// psql connected to Essenv's server as postgres, to `database`.
fn psql(on: &RunningServer, database: &str) -> Result<Command> {
    let mut c = proc::command(bin(on.version(), "psql.exe")?);
    c.args(["-X", "-h", "127.0.0.1", "-p", &on.port().to_string(), "-U", ADMIN, "-d", database]);
    c.env("PGCLIENTENCODING", "UTF8");
    with_password(&mut c, on.version());
    Ok(c)
}

pub fn spec(version: &str) -> Result<ServerSpec> {
    ensure_prefix(major(version))?;
    let data = prepare_data(version)?;
    let mut main = proc::command(bin(version, "postgres.exe")?);
    main.arg("-D")
        .arg(&data)
        .arg("-c")
        .arg(format!("config_file={}", config_path().display()))
        .arg("-c")
        .arg(format!("hba_file={}", hba_path().display()))
        .current_dir(prefix());
    let stop: super::StopCommand = Box::new(|on| {
        let mut c = proc::command(bin(on.version(), "pg_ctl.exe").ok()?);
        c.arg("stop").arg("-D").arg(data_dir_of(major(on.version()))).args(["-m", "fast", "-w", "-t", "20"]);
        Some(c)
    });
    Ok(ServerSpec { id: RT.slug().into(), version: version.into(), main, helpers: Vec::new(), ports: vec![current_port()], stop: Some(stop), reported: false, log_file: None })
}

/// Why it stopped by itself: the last FATAL / PANIC / ERROR lines of its log.
pub fn exit_reason() -> Vec<String> {
    let lines = super::tail(&log_file(), 200);
    let errors: Vec<String> = lines.iter().filter(|l| l.contains("FATAL:") || l.contains("PANIC:") || l.contains("ERROR:")).cloned().collect();
    errors[errors.len().saturating_sub(4)..].to_vec()
}

// ------------------------------------------------------------------ databases and users

/// Run SQL (on stdin) as postgres in `database`; rows of columns.
fn query_in(on: &RunningServer, database: &str, sql: &str) -> Result<Vec<Vec<String>>> {
    let mut child = psql(on, database)?
        .args(["-q", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-F"])
        .arg(SEP.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running psql")?;
    child.stdin.take().context("no stdin")?.write_all(sql.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        if err.contains("Connection refused") || err.contains("could not connect") {
            bail!("PostgreSQL is not running: start it first");
        }
        if err.contains("password authentication failed") || err.contains("no password supplied") {
            bail!("PostgreSQL refused postgres's password: {err}");
        }
        let msg = err.lines().find_map(|l| l.split_once("ERROR:").map(|(_, m)| m.trim())).unwrap_or(err);
        bail!("{msg}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.is_empty()).map(|l| l.split(SEP).map(str::to_string).collect()).collect())
}

fn query(on: &RunningServer, sql: &str) -> Result<Vec<Vec<String>>> {
    query_in(on, "postgres", sql)
}

/// Databases a user may connect to (not template0, which takes no connections).
fn connectable(on: &RunningServer) -> Result<Vec<String>> {
    Ok(query(on, "SELECT datname FROM pg_database WHERE datallowconn ORDER BY datname;")?.into_iter().filter_map(|r| r.into_iter().next()).collect())
}

fn databases(on: &RunningServer) -> Result<Vec<Database>> {
    let rows = query(on, "SELECT datname, pg_database_size(datname), datallowconn FROM pg_database ORDER BY datname;")?;
    let mut out = Vec::new();
    for r in rows.into_iter().filter(|r| r.len() >= 3) {
        let system = SYSTEM_DATABASES.contains(&r[0].as_str());
        // Tables are counted inside each database (a connection each): only the user's own.
        let tables = if r[2] == "t" && !system {
            query_in(on, &r[0], "SELECT count(*) FROM information_schema.tables WHERE table_schema NOT IN ('pg_catalog', 'information_schema');")
                .ok()
                .and_then(|rows| rows.first()?.first()?.parse().ok())
                .unwrap_or(0)
        } else {
            0
        };
        out.push(Database { size: r[1].parse().unwrap_or(0.0), tables, system, name: r[0].clone() });
    }
    Ok(out)
}

fn create_database(on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("database", name)?;
    query(on, &format!("CREATE DATABASE \"{name}\" ENCODING 'UTF8' TEMPLATE template0;"))?;
    tracing::info!("PostgreSQL: created database {name}");
    Ok(())
}

fn drop_database(on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("database", name)?;
    if SYSTEM_DATABASES.contains(&name) {
        bail!("{name} is PostgreSQL's own database");
    }
    // FORCE: closes the connections to it first (an app left running would block the drop).
    query(on, &format!("DROP DATABASE \"{name}\" WITH (FORCE);"))?;
    tracing::info!("PostgreSQL: dropped database {name}");
    Ok(())
}

/// Users that can log in, with the databases they may create in (all rights).
fn users(on: &RunningServer) -> Result<Vec<DbUser>> {
    let rows = query(
        on,
        "SELECT r.rolname, COALESCE(string_agg(d.datname, ',' ORDER BY d.datname), '')
         FROM pg_roles r LEFT JOIN pg_database d
           ON d.datallowconn AND NOT d.datistemplate AND d.datname <> 'postgres' AND has_database_privilege(r.oid, d.oid, 'CREATE')
         WHERE r.rolcanlogin GROUP BY r.rolname ORDER BY r.rolname;",
    )?;
    Ok(rows
        .into_iter()
        .filter(|r| r.len() >= 2 && !r[0].is_empty())
        .map(|r| DbUser {
            builtin: r[0] == ADMIN,
            databases: r[1].split(',').filter(|s| !s.is_empty()).map(str::to_string).collect(),
            name: r[0].clone(),
            // pg_hba lets everyone in from this PC only.
            host: "127.0.0.1".into(),
        })
        .collect())
}

/// All rights of `name` inside a database: its public schema, what is in it now, and what postgres
/// (an import) makes there later.
fn grants(name: &str) -> String {
    let mut sql = format!("GRANT ALL ON SCHEMA public TO \"{name}\";\n");
    for what in ["TABLES", "SEQUENCES", "ROUTINES"] {
        sql.push_str(&format!("GRANT ALL ON ALL {what} IN SCHEMA public TO \"{name}\";\n"));
        sql.push_str(&format!("ALTER DEFAULT PRIVILEGES FOR ROLE {ADMIN} IN SCHEMA public GRANT ALL ON {what} TO \"{name}\";\n"));
    }
    sql
}

/// Statements that give each table, view, sequence, routine and type of a database back to its owner
/// (not postgres's own; sequences of a serial column follow their table).
const OWNERS: &str = "
SELECT format('ALTER TABLE IF EXISTS %I.%I OWNER TO %I', n.nspname, c.relname, pg_get_userbyid(c.relowner))
  FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
  WHERE c.relkind IN ('r', 'p', 'v', 'm', 'S', 'f') AND n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema'
    AND pg_get_userbyid(c.relowner) <> 'postgres'
    AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype IN ('a', 'i'))
UNION ALL SELECT format('ALTER ROUTINE %s OWNER TO %I', p.oid::regprocedure, pg_get_userbyid(p.proowner))
  FROM pg_proc p WHERE pg_get_userbyid(p.proowner) <> 'postgres'
UNION ALL SELECT format('ALTER TYPE %s OWNER TO %I', t.oid::regtype, pg_get_userbyid(t.typowner))
  FROM pg_type t WHERE t.typtype IN ('e', 'd') AND pg_get_userbyid(t.typowner) <> 'postgres';";

/// Run statements where each may name something that is gone by now.
fn skipping_missing(statements: &[String]) -> String {
    let run = |s: &String| {
        format!("DO $essenv$ BEGIN EXECUTE {}; EXCEPTION WHEN undefined_table OR undefined_function OR undefined_object THEN NULL; END $essenv$;\n", pg_string(s))
    };
    statements.iter().map(run).collect()
}

/// A user with a password and all rights on `databases`.
fn create_user(on: &RunningServer, name: &str, password: &str, databases: &[String]) -> Result<()> {
    db::check_name("user", name)?;
    db::check_password(password)?;
    for d in databases {
        db::check_name("database", d)?;
    }
    let mut sql = format!("CREATE ROLE \"{name}\" LOGIN PASSWORD {};\n", pg_string(password));
    for d in databases {
        sql.push_str(&format!("GRANT ALL PRIVILEGES ON DATABASE \"{d}\" TO \"{name}\";\n"));
    }
    query(on, &sql)?;
    for d in databases {
        query_in(on, d, &grants(name))?;
    }
    tracing::info!("PostgreSQL: created user {name}");
    Ok(())
}

fn set_user_password(on: &RunningServer, name: &str, password: &str) -> Result<()> {
    db::check_name("user", name)?;
    db::check_password(password)?;
    if name == ADMIN {
        bail!("Use Set root password for postgres: Essenv keeps that one");
    }
    query(on, &format!("ALTER ROLE \"{name}\" PASSWORD {};", pg_string(password)))?;
    tracing::info!("PostgreSQL: changed the password of {name}");
    Ok(())
}

/// Drop a user: what it owns in each database goes to postgres first (its tables stay).
fn drop_user(on: &RunningServer, name: &str) -> Result<()> {
    db::check_name("user", name)?;
    if name == ADMIN {
        bail!("postgres is PostgreSQL's own account");
    }
    for d in connectable(on)? {
        query_in(on, &d, &format!("REASSIGN OWNED BY \"{name}\" TO {ADMIN}; DROP OWNED BY \"{name}\";"))?;
    }
    query(on, &format!("DROP ROLE \"{name}\";"))?;
    tracing::info!("PostgreSQL: dropped user {name}");
    Ok(())
}

/// Give postgres this password (None: none again), keep it encrypted, and switch pg_hba between
/// `scram-sha-256` and `trust` for it (the running server reloads it).
fn set_root_password(on: &RunningServer, password: Option<&str>) -> Result<()> {
    if let Some(p) = password {
        db::check_ascii_password("PostgreSQL", p)?;
    }
    let value = password.map(pg_string).unwrap_or_else(|| "NULL".into());
    query(on, &format!("ALTER ROLE {ADMIN} PASSWORD {value};"))?;
    db::write_password(&password_file_of(major(on.version())), password)?;
    ensure_prefix(major(on.version()))?;
    query(on, "SELECT pg_reload_conf();")?;
    tracing::info!("PostgreSQL: postgres password {}", if password.is_some() { "set" } else { "removed" });
    Ok(())
}

/// Export `database` to a plain .sql file with `pg_dump`, without owners and grants (so it loads
/// into another server whose users differ), each object dropped first if it exists (`--clean
/// --if-exists`: importing it again replaces the tables, as MariaDB / MySQL dumps do).
fn export(ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<u64> {
    db::check_name("database", database)?;
    (ctx.log)(format!("Exporting {database} with pg_dump..."));
    let size = db::export_to(file, |part| {
        let mut c = proc::command(bin(on.version(), "pg_dump.exe")?);
        c.args(["-h", "127.0.0.1", "-p", &on.port().to_string(), "-U", ADMIN, "-d", database, "--no-owner", "--no-privileges", "--clean", "--if-exists", "--encoding=UTF8", "-f"]).arg(part);
        with_password(&mut c, on.version());
        ctx.run(c)
    })?;
    tracing::info!("PostgreSQL: exported {database} to {}", file.display());
    Ok(size)
}

/// Load a .sql file into `database` with psql (stops at the first error). It runs as postgres and a
/// dump drops and makes its tables again: afterwards they go back to their owners, and the users with
/// all rights on the database get them on the new tables.
fn import(ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<()> {
    db::check_name("database", database)?;
    db::check_import_file(file)?;
    (ctx.log)(format!("Importing {} into {database}...", file.display()));
    let owners: Vec<String> = query_in(on, database, OWNERS)?.into_iter().filter_map(|r| r.into_iter().next()).collect();
    let mut c = psql(on, database)?;
    c.args(["-q", "-v", "ON_ERROR_STOP=1", "-f"]).arg(file);
    let loaded = ctx.run(c);
    // Also after an error half way: tables may have been replaced by then.
    let mut rights = skipping_missing(&owners);
    for u in users(on)?.into_iter().filter(|u| !u.builtin && u.databases.iter().any(|d| d == database) && db::check_name("user", &u.name).is_ok()) {
        rights.push_str(&grants(&u.name));
    }
    let restored = if rights.is_empty() { Ok(Vec::new()) } else { query_in(on, database, &rights) };
    loaded?;
    restored.context("the file is loaded, but the users' rights on its tables could not be set")?;
    tracing::info!("PostgreSQL: imported {} into {database}", file.display());
    Ok(())
}

/// A terminal with psql connected as postgres (to `database`, if given).
fn open_shell(on: &RunningServer, database: Option<&str>) -> Result<()> {
    if let Some(d) = database {
        db::check_name("database", d)?;
    }
    let mut c = psql(on, database.unwrap_or("postgres"))?;
    proc::in_terminal(&mut c).spawn().context("starting psql")?;
    Ok(())
}

/// Delete a major's data folder; the next start makes a new one. PostgreSQL must be stopped.
fn remove_data(major: u32) -> Result<()> {
    let data = data_dir_of(major);
    if data.exists() {
        crate::paths::remove_folder(&data)?;
    }
    // The next folder's postgres has no password.
    db::write_password(&password_file_of(major), None)?;
    ensure_prefix(major)?;
    tracing::info!("PostgreSQL: data folder {} removed", data.display());
    Ok(())
}

// ------------------------------------------------------------------ as a server

pub struct Postgres;

impl super::Server for Postgres {
    fn runtime(&self) -> Runtime {
        RT
    }
    fn config_path(&self) -> PathBuf {
        config_path()
    }
    fn logs(&self) -> Vec<(String, PathBuf)> {
        logs()
    }
    fn prepare(&self, version: Option<&str>) -> Result<()> {
        ensure_prefix(used_major(version))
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

impl DatabaseServer for Postgres {
    fn info(&self, version: Option<&str>) -> DatabaseInfo {
        let used = used_major(version);
        DatabaseInfo {
            port: current_port(),
            root_password: password_file_of(used).exists(),
            has_data: data_dir_of(used).join("PG_VERSION").is_file(),
            data_dir: data_dir_of(used).to_string_lossy().into_owned(),
            other_data: other_data(version.map(major)),
            mongosh: None,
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
    fn set_root_password(&self, on: &RunningServer, password: Option<&str>, _control: &dyn Control) -> Result<()> {
        set_root_password(on, password)?;
        // pgAdmin reads the password from its passfile on each connect.
        super::pgadmin::write_passfile(on)
    }
    fn open_shell(&self, on: &RunningServer, database: Option<&str>) -> Result<()> {
        open_shell(on, database)
    }
    fn export(&self, ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<u64> {
        export(ctx, on, database, file)
    }
    fn import(&self, ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<()> {
        import(ctx, on, database, file)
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
    fn reads_the_supported_majors() {
        let lines: Vec<Line> = serde_json::from_str(
            r#"[{"major": "14", "latestMinor": "20", "supported": false, "current": false, "eolDate": "2026-11-12"},
                {"major": "18", "latestMinor": "7", "supported": true, "current": false, "eolDate": "2030-11-14"},
                {"major": "19", "latestMinor": "0", "supported": true, "current": true, "eolDate": "2031-11-19"},
                {"major": "9.6", "latestMinor": "24", "supported": false, "current": false, "eolDate": "2021-11-11"}]"#,
        )
        .unwrap();
        assert_eq!(supported_releases(&lines), [("19.0".to_string(), "newest".to_string()), ("18.7".to_string(), "supported until 2030-11".to_string())]);
        assert_eq!(edb_url("19.0", 1), "https://get.enterprisedb.com/postgresql/postgresql-19.0-1-windows-x64-binaries.zip");
        crate::validate::download_url(&edb_url("19.0", 1)).unwrap();
    }

    #[test]
    fn majors_and_data_folders() {
        assert_eq!(major("19.0"), 19);
        assert_eq!(major("18.7"), 18);
        assert!(data_dir_of(19).ends_with("servers/postgresql/data-19") || data_dir_of(19).ends_with(r"servers\postgresql\data-19"));
    }

    #[test]
    fn an_upgraded_data_folder_keeps_the_checksum_setting() {
        assert!(!checksums_on("pg_control version number:            1700\nData page checksum version:           0\nMock: 1\n"));
        assert!(checksums_on("Data page checksum version:           1\n"));
        assert_eq!(checksum_flag(false, 19), Some("--no-data-checksums"), "17 -> 19: off by default before 18");
        assert_eq!(checksum_flag(true, 19), Some("--data-checksums"));
        assert_eq!(checksum_flag(false, 17), None, "17's initdb does not know the flag");
    }

    /// Runs the installed PostgreSQL on a throwaway folder: `cargo test --lib checksums_live -- --ignored`.
    /// From the installed version to itself: pg_upgrade allows it, and it takes the same steps.
    #[test]
    #[ignore = "needs an installed PostgreSQL"]
    fn an_upgrade_works_and_a_cancelled_one_leaves_nothing() {
        use std::time::{Duration, Instant};
        let v = runtime::installed_versions(RT).into_iter().next().expect("no PostgreSQL installed");
        // Every postgres.exe of this version, also a child whose server is gone.
        let exe = bin(&v, "postgres.exe").unwrap();
        let all = || -> Vec<u32> {
            let mut sys = sysinfo::System::new().unwrap();
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            let ours = |p: &&sysinfo::Process| p.exe().is_some_and(|e| conf_path(e).eq_ignore_ascii_case(&conf_path(&exe)));
            sys.processes().values().filter(ours).map(|p| p.pid().as_u32()).collect()
        };
        let before = all();
        let dir = std::env::temp_dir().join("essenv-pg-upgrade");
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new, work) = (dir.join("old"), dir.join("new"), dir.join("work"));
        std::fs::create_dir_all(&dir).unwrap();
        init_data(&v, &old, None).unwrap();
        let log = |l: String| println!("{l}");
        // Cancel while one of its servers starts. Several times: what it is doing then differs.
        for round in 1..=3 {
            let started = Instant::now();
            let pressed = std::cell::Cell::new(false);
            let running = || {
                pressed.set(pressed.get() || old.join("postmaster.pid").exists() || work.join("data").join("postmaster.pid").exists() || started.elapsed() > Duration::from_secs(40));
                pressed.get()
            };
            let e = upgrade_into(&TaskCtx { log: &log, cancelled: &running }, (&v, &old), (&v, &new), &work).unwrap_err();
            assert_eq!(e.to_string(), "Cancelled");
            assert!(started.elapsed() < Duration::from_secs(40), "no server was seen");
            let left: Vec<u32> = all().into_iter().filter(|p| !before.contains(p)).collect();
            assert!(left.is_empty(), "round {round}: postgres.exe still runs: {left:?}");
            assert!(!new.exists() && !work.exists(), "round {round}: left: {new:?} {} {work:?} {}", new.exists(), work.exists());
        }
        // Then the whole way, from data whose server may have been ended while starting.
        upgrade_into(&TaskCtx { log: &log, cancelled: &|| false }, (&v, &old), (&v, &new), &work).unwrap();
        assert!(new.join("PG_VERSION").is_file() && !work.exists());
        assert_eq!(db::data_version(&new).as_deref(), Some(v.as_str()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "needs an installed PostgreSQL"]
    fn checksums_live() {
        let v = runtime::installed_versions(RT).into_iter().next().expect("no PostgreSQL installed");
        let dir = std::env::temp_dir().join("essenv-pg-checksums");
        for old_has in [false, true] {
            let _ = std::fs::remove_dir_all(&dir);
            init_data(&v, &dir, checksum_flag(old_has, major(&v))).unwrap();
            assert_eq!(has_checksums(&v, &dir).unwrap(), old_has);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_default_config_listens_on_localhost_only() {
        let c = default_config(5432);
        assert!(c.contains("listen_addresses = '127.0.0.1'") && c.contains("logging_collector = on"));
        assert!(!c.contains('\\'), "paths use forward slashes: {c}");
        assert_eq!(port(&c), 5432);
        check_conf(&c).unwrap();
    }

    #[test]
    fn finds_the_port() {
        assert_eq!(port("#port = 1\nport = 5433 # mine\n"), 5433);
        assert_eq!(port("port 5434\n"), 5434);
        assert_eq!(port("port = 5435\nport = 5436\n"), 5436, "the last one wins");
        assert_eq!(port("max_connections = 10\n"), DEFAULT_PORT);
    }

    #[test]
    fn broken_configs_are_refused() {
        assert!(check_conf("port = 5432\nshared_buffers = '128MB'\n").is_ok());
        assert!(check_conf("port = 5432\nlog_directory = 'x\n").unwrap_err().to_string().contains("quote"));
        for fine in ["log_line_prefix = '#%p ' # the pid", "application_name = 'it''s # 1'", "x = 'a\\'b'", "# don't"] {
            check_conf(&format!("port = 5432\n{fine}\n")).unwrap_or_else(|e| panic!("{fine}: {e}"));
        }
        assert!(check_conf("port = 5432\nx = 'a # b\n").unwrap_err().to_string().contains("quote"));
        assert!(check_conf("what-is = this\n").unwrap_err().to_string().contains("not a setting"));
    }

    #[test]
    fn pg_hba_lets_postgres_in_without_a_password_until_one_is_set() {
        let open = hba(false);
        assert!(open.contains("postgres  127.0.0.1/32   trust") && open.contains("all       127.0.0.1/32   scram-sha-256"));
        assert!(!open.contains("0.0.0.0") && !open.contains("local "));
        let closed = hba(true);
        assert!(!closed.contains("trust"));
    }

    #[test]
    fn a_user_gets_rights_on_tables_that_exist_and_that_an_import_makes() {
        let sql = grants("app");
        assert!(sql.contains("GRANT ALL ON ALL TABLES IN SCHEMA public TO \"app\";"));
        assert!(sql.contains("ALTER DEFAULT PRIVILEGES FOR ROLE postgres IN SCHEMA public GRANT ALL ON SEQUENCES TO \"app\";"));
        assert_eq!(skipping_missing(&[]), "");
        assert!(skipping_missing(&["ALTER TYPE \"it's\" OWNER TO app".into()]).contains("EXECUTE 'ALTER TYPE \"it''s\" OWNER TO app';"));
    }

    #[test]
    fn pg_strings_keep_backslashes() {
        assert_eq!(pg_string(r"it's a \ test"), r"'it''s a \ test'");
    }
}
