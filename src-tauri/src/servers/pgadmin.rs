//! pgAdmin 4 for PostgreSQL, from PyPI (`pgadmin4`), like phpMyAdmin runs on a PHP from the PHP
//! page: it gets its own environment (`python -m venv`) in `<data>\tools\pgadmin4\venv` made from a
//! Python of the Python page. pgAdmin's packages support Python 3.10 to 3.13 on Windows (its
//! pywinpty pin has no newer wheels), so the default Python is used when it is one of those, else
//! the newest installed one that is.
//!
//! It runs in pgAdmin's desktop mode (no pgAdmin login) as the server `pgadmin@postgresql`, on
//! 127.0.0.1 and a free port, so it stops with PostgreSQL and when Essenv closes. A random key in
//! the address Essenv opens (`?key=`, pgAdmin's own desktop protection) keeps other local programs
//! out. Its config (`essenv_config.py`, given with `CONFIG_DISTRO_FILE_PATH`) keeps all of its data
//! in `tools\pgadmin4\data`, not in `%APPDATA%`, and Essenv's server is registered before each start.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

use super::ServerSpec;
use crate::proc;
use crate::runtime::Runtime;
use crate::tasks::TaskCtx;

/// The Pythons pgAdmin's packages have Windows wheels for.
const PYTHONS: std::ops::RangeInclusive<u64> = 10..=13;

/// The key of the pgAdmin that runs now (the address with it is opened again on the next click).
static KEY: Mutex<Option<String>> = Mutex::new(None);

pub fn dir() -> PathBuf {
    crate::paths::data_dir().join("tools").join("pgadmin4")
}

fn venv() -> PathBuf {
    dir().join("venv")
}

fn python() -> PathBuf {
    venv().join("Scripts").join("python.exe")
}

fn package() -> PathBuf {
    venv().join("Lib").join("site-packages").join("pgadmin4")
}

fn data() -> PathBuf {
    dir().join("data")
}

fn version_file() -> PathBuf {
    dir().join("essenv-version.txt")
}

pub fn server_id() -> String {
    format!("pgadmin@{}", Runtime::PostgreSQL.slug())
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct PgAdminStatus {
    pub version: String,
    /// The Python version its environment was made from.
    pub python: String,
    /// That Python is still installed (removing it from the Python page breaks pgAdmin until Update).
    pub python_ok: bool,
}

/// The `home` of the environment's pyvenv.cfg: the Python folder it was made from.
fn venv_home() -> Option<PathBuf> {
    let cfg = std::fs::read_to_string(venv().join("pyvenv.cfg")).ok()?;
    cfg.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "home").map(|(_, v)| PathBuf::from(v.trim())))
}

pub fn status() -> Option<PgAdminStatus> {
    let version = std::fs::read_to_string(version_file()).ok()?.trim().to_string();
    // Without its web app (a broken PyPI release) it counts as not installed: the button reinstalls.
    if version.is_empty() || !package().join("pgAdmin4.py").is_file() || !has_web_app() {
        return None;
    }
    let home = venv_home();
    let python = home.as_ref().and_then(|h| h.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Some(PgAdminStatus { version, python, python_ok: home.is_some_and(|h| h.join("python.exe").is_file()) })
}

/// Can pgAdmin's packages run on this Python version?
fn supported(python_version: &str) -> bool {
    let k = crate::runtime::version_key(python_version);
    k.first() == Some(&3) && k.get(1).is_some_and(|m| PYTHONS.contains(m))
}

/// The default Python if pgAdmin supports it, else the newest installed one it supports.
pub fn pick_python(default: Option<&str>) -> Result<String> {
    let installed = crate::runtime::installed_versions(Runtime::Python);
    default
        .filter(|v| supported(v) && installed.iter().any(|i| i == v))
        .map(str::to_string)
        .or_else(|| installed.into_iter().find(|v| supported(v)))
        .ok_or_else(|| anyhow::anyhow!("pgAdmin needs Python 3.10 to 3.13: install 3.13 on the Python page (your other versions stay)"))
}

/// Make pgAdmin's environment from Python `python_version` and install the newest pgAdmin into it
/// (replacing an older one, which stays until the new one works; its saved settings in `data` stay).
pub fn install(ctx: &TaskCtx, python_version: &str) -> Result<String> {
    let py = crate::paths::install_dir(Runtime::Python, python_version).join("python.exe");
    if !py.is_file() {
        bail!("Python {python_version} is not installed");
    }
    std::fs::create_dir_all(dir())?;
    let result = crate::paths::replace_folder(&venv(), || -> Result<String> {
        (ctx.log)(format!("Making pgAdmin's environment with Python {python_version}..."));
        let mut mk = proc::command(&py);
        mk.args(["-I", "-m", "venv"]).arg(venv());
        ctx.run(mk)?;
        (ctx.log)("Installing pgadmin4 from PyPI (about 150 MB with what it needs; a few minutes)...".into());
        let mut pip = proc::command(python());
        // No cache: nothing is left in pip's own folder outside Essenv's.
        pip.args(["-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-input", "--no-cache-dir", "pgadmin4"]);
        ctx.run(pip)?;
        let mut version = installed_package_version()?;
        // A release can reach PyPI without its built web app (9.19 did): pgAdmin then never gets
        // past "Loading". Step back to the release before it until one has it.
        if !has_web_app() {
            let older = older_releases(&version).unwrap_or_default();
            for v in older.into_iter().take(3) {
                (ctx.log)(format!("pgAdmin {version} on PyPI is missing its web app (a broken release): installing {v} instead..."));
                ctx.check()?;
                let mut pin = proc::command(python());
                pin.args(["-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-input", "--no-cache-dir", &format!("pgadmin4=={v}")]);
                ctx.run(pin)?;
                version = installed_package_version()?;
                if has_web_app() {
                    break;
                }
            }
            if !has_web_app() {
                bail!("the pgAdmin releases on PyPI are missing their web app: try Update again later");
            }
        }
        std::fs::write(version_file(), &version)?;
        Ok(version)
    });
    match result {
        Ok(v) => {
            tracing::info!("installed pgAdmin {v} on Python {python_version}");
            (ctx.log)(format!("pgAdmin {v} is installed."));
            Ok(v)
        }
        Err(e) => {
            if let Some(kept) = status() {
                (ctx.log)(format!("pgAdmin {} is still installed.", kept.version));
            }
            Err(e)
        }
    }
}

/// An update that was cut short (Essenv closed meanwhile): the pgAdmin from before comes back.
pub fn restore_interrupted() {
    if let Err(e) = crate::paths::restore_replaced(&venv()) {
        tracing::warn!("could not put pgAdmin back after an interrupted update: {e:#}");
    }
}

fn installed_package_version() -> Result<String> {
    let out = proc::command(python())
        .args(["-I", "-c", "import importlib.metadata as m; print(m.version('pgadmin4'))"])
        .stdin(Stdio::null())
        .output()?;
    let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || !crate::validate::is_version(&version) {
        bail!("pgadmin4 did not install");
    }
    Ok(version)
}

/// The built web app pgAdmin's page loads (`static/js/generated/app.bundle.js`).
fn has_web_app() -> bool {
    package().join("pgadmin").join("static").join("js").join("generated").join("app.bundle.js").is_file()
}

/// pgAdmin releases on PyPI older than `version`, newest first.
fn older_releases(version: &str) -> Result<Vec<String>> {
    let json: serde_json::Value = crate::runtime::http()?.get("https://pypi.org/pypi/pgadmin4/json").send()?.error_for_status()?.json()?;
    let releases = json["releases"].as_object().context("PyPI's pgadmin4 page has no releases")?;
    Ok(newest_below(releases.keys().map(String::as_str), version))
}

fn newest_below<'a>(all: impl Iterator<Item = &'a str>, version: &str) -> Vec<String> {
    let current = crate::runtime::version_key(version);
    let mut out: Vec<String> = all
        .filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.') && crate::runtime::version_key(v) < current)
        .map(str::to_string)
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(crate::runtime::version_key(v)));
    out
}

fn py_string(p: &std::path::Path) -> String {
    // A raw string: Windows paths keep their backslashes. They can have an apostrophe, never a `"`.
    format!("r\"{}\"", p.display())
}

fn config(port: u16) -> String {
    format!(
        "# Written by Essenv before each start of pgAdmin.\n\
         SERVER_MODE = False\n\
         DATA_DIR = {data}\n\
         DEFAULT_SERVER = '127.0.0.1'\n\
         DEFAULT_SERVER_PORT = {port}\n\
         MASTER_PASSWORD_REQUIRED = False\n\
         UPGRADE_CHECK_ENABLED = False\n",
        data = py_string(&data()),
    )
}

fn servers_json(pg_port: u16) -> String {
    serde_json::json!({
        "Servers": {
            "1": {
                "Name": "PostgreSQL (Essenv)",
                "Group": "Servers",
                "Host": "127.0.0.1",
                "Port": pg_port,
                "MaintenanceDB": "postgres",
                "Username": "postgres",
                "SSLMode": "prefer",
                "PassFile": passfile().to_string_lossy()
            }
        }
    })
    .to_string()
}

/// pgAdmin connects with this file instead of asking for postgres's password.
fn passfile() -> PathBuf {
    dir().join("pgpass.conf")
}

fn passfile_line(pg_port: u16, password: Option<&str>) -> String {
    let p = password.unwrap_or("").replace('\\', "\\\\").replace(':', "\\:");
    format!("127.0.0.1:{pg_port}:*:postgres:{p}\n")
}

/// Write postgres's current password for pgAdmin (when pgAdmin is installed).
pub fn write_passfile(pg: &super::RunningServer) -> Result<()> {
    if status().is_some() {
        std::fs::write(passfile(), passfile_line(pg.port(), super::postgres::root_password(pg.version()).as_deref()))?;
    }
    Ok(())
}

/// A pgAdmin command with Essenv's config (`setup.py ...` or `pgAdmin4.py`).
fn pgadmin(script: &str) -> Command {
    let mut c = proc::command(python());
    c.arg(package().join(script)).current_dir(dir());
    c.env("CONFIG_DISTRO_FILE_PATH", dir().join("essenv_config.py")).env("PGADMIN_SERVER_MODE", "OFF");
    c
}

fn setup(args: &[&str]) -> Result<()> {
    let out = pgadmin("setup.py").args(args).stdin(Stdio::null()).output().context("running pgAdmin's setup.py")?;
    if !out.status.success() {
        bail!("pgAdmin's setup failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// The first free port of 5050-5149.
fn free_port() -> Result<u16> {
    (5050..5150).find(|p| super::ports::owner(*p).is_none()).context("no free port in 5050-5149 for pgAdmin")
}

fn new_key() -> String {
    use sha2::{Digest, Sha256};
    let seed = format!("{:?}{}{:?}", std::time::SystemTime::now(), std::process::id(), std::thread::current().id());
    Sha256::digest(seed.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// pgAdmin with Essenv's running PostgreSQL registered; returns it with its key.
pub fn spec(pg: &super::RunningServer) -> Result<(ServerSpec, String)> {
    let Some(st) = status() else { bail!("pgAdmin is not installed") };
    if !st.python_ok {
        bail!("pgAdmin's Python ({}) is gone: press Update on the pgAdmin card to make its environment again", st.python);
    }
    let port = free_port()?;
    std::fs::create_dir_all(data())?;
    std::fs::write(dir().join("essenv_config.py"), config(port))?;
    let servers = dir().join("servers.json");
    std::fs::write(&servers, servers_json(pg.port()))?;
    write_passfile(pg)?;
    setup(&["setup-db"])?;
    setup(&["load-servers", &servers.to_string_lossy(), "--replace"])?;
    let key = new_key();
    let mut main = pgadmin("pgAdmin4.py");
    main.env("PGADMIN_INT_KEY", &key).env("PGADMIN_INT_PORT", port.to_string());
    Ok((ServerSpec { id: server_id(), version: st.version, main, helpers: Vec::new(), ports: vec![port], stop: None, reported: false, log_file: None }, key))
}

pub fn remember_key(key: Option<String>) {
    *KEY.lock().unwrap() = key;
}

pub fn key() -> Option<String> {
    KEY.lock().unwrap().clone()
}

/// The address to open: pgAdmin sets its cookie from the key and drops it from then on.
pub fn url(port: u16, key: &str) -> String {
    format!("http://127.0.0.1:{port}/?key={key}")
}

/// Wait until pgAdmin answers (it takes a few seconds to start).
pub fn wait_ready(port: u16) -> Result<()> {
    let client = crate::runtime::local_http().timeout(std::time::Duration::from_secs(2)).build()?;
    for _ in 0..60 {
        // Any answer means it is up: without the key (only the browser has it) every page is a 401.
        if client.get(format!("http://127.0.0.1:{port}/misc/ping")).send().is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    bail!("pgAdmin did not answer within 30 seconds")
}

/// Delete pgAdmin, its environment and its saved settings (it must be stopped first).
pub fn remove() -> Result<()> {
    if dir().exists() {
        crate::paths::remove_folder(&dir())?;
    }
    remember_key(None);
    tracing::info!("removed pgAdmin");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pythons_with_wheels_are_used() {
        assert!(supported("3.13.18") && supported("3.10.0"));
        assert!(!supported("3.15.2") && !supported("3.14.1") && !supported("3.9.20") && !supported("2.7.18"));
    }

    #[test]
    fn the_config_keeps_pgadmin_in_essenv() {
        let c = config(5050);
        assert!(c.contains("SERVER_MODE = False") && c.contains("DEFAULT_SERVER = '127.0.0.1'") && c.contains("DEFAULT_SERVER_PORT = 5050"));
        assert!(c.contains("DATA_DIR = r\"") && c.contains("pgadmin4"));
        assert_eq!(py_string(std::path::Path::new(r"C:\Users\O'Neil")), r#"r"C:\Users\O'Neil""#);
        assert!(c.contains("MASTER_PASSWORD_REQUIRED = False") && c.contains("UPGRADE_CHECK_ENABLED = False"));
    }

    #[test]
    fn registers_essenvs_server() {
        let v: serde_json::Value = serde_json::from_str(&servers_json(5433)).unwrap();
        let s = &v["Servers"]["1"];
        assert_eq!((s["Host"].as_str(), s["Port"].as_u64(), s["Username"].as_str()), (Some("127.0.0.1"), Some(5433), Some("postgres")));
        assert!(s["PassFile"].as_str().unwrap().ends_with("pgpass.conf"));
    }

    #[test]
    fn the_passfile_escapes_its_separators() {
        assert_eq!(passfile_line(5433, None), "127.0.0.1:5433:*:postgres:\n");
        assert_eq!(passfile_line(5433, Some(r"a:b\c")), "127.0.0.1:5433:*:postgres:a\\:b\\\\c\n");
    }

    #[test]
    fn steps_back_past_a_broken_release() {
        let all = ["9.19", "9.18", "9.2", "9.12", "10.0rc1", "8.14"];
        assert_eq!(newest_below(all.into_iter(), "9.19"), ["9.18", "9.12", "9.2", "8.14"]);
    }

    #[test]
    fn keys_are_random_enough() {
        let k = new_key();
        assert_eq!(k.len(), 32);
        assert_eq!(url(5050, &k), format!("http://127.0.0.1:5050/?key={k}"));
    }
}
