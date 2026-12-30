//! What every server can do. One `impl Server` per server, next to its code; `get` is the only place
//! that goes from a `Runtime` to its server. A method without a default is one every server has to
//! answer: a new server does not compile until it does.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::ServerSpec;
use super::database::DatabaseServer;
use crate::config::ServerSite;
use crate::runtime::Runtime;

pub trait Server: Sync {
    fn runtime(&self) -> Runtime;
    /// The main config file (shown in the config tab).
    fn config_path(&self) -> PathBuf;
    /// Its log files: (name, path).
    fn logs(&self) -> Vec<(String, PathBuf)>;
    /// Create its own folder and default config if this is the first time (nothing to do for a
    /// server in WSL: its install does it).
    fn prepare(&self, version: Option<&str>) -> Result<()>;
    /// The ports in its config, the main one first (new sites start there). Reads the config: for a
    /// server in WSL that starts its distribution, see `known_ports`.
    fn config_ports(&self) -> Vec<u16>;
    /// The server's own syntax check of a config text, before it is saved.
    fn check_config(&self, version: &str, text: &str) -> Result<()>;
    /// How to start it with `sites` (its own ones; empty for a server without sites).
    fn spec(&self, version: &str, sites: &[ServerSite]) -> Result<ServerSpec>;
    /// Why it stopped by itself, from its own log file (empty: it says so on its output).
    fn exit_reason(&self) -> Vec<String>;

    /// The last `max` lines of one of its logs, as shown on the Logs tab.
    fn read_log(&self, path: &Path, max: usize) -> Vec<String> {
        super::tail(path, max)
    }
    /// Work after a successful start (a database upgrading data made by an older version). The start
    /// has already returned: long work goes on its own thread.
    fn after_start(&self, _on: &RunningServer) {}

    // What only some servers have.

    /// It lives in one of Essenv's WSL distributions.
    fn wsl(&self) -> Option<Wsl> {
        None
    }
    /// It serves sites (the Sites tab).
    fn web(&self) -> Option<&dyn WebServer> {
        None
    }
    /// It has databases and users (the Databases and Users tabs).
    fn database(&self) -> Option<&dyn DatabaseServer> {
        None
    }
    /// The data folder it uses with `version` (the one that runs, else the one a start would use):
    /// the disk chart. Read it through `readable_data_dir`.
    fn data_dir(&self, _version: Option<&str>) -> Option<PathBuf> {
        None
    }
}

/// A server with sites.
pub trait WebServer: Server {
    /// Write the sites file now (while it is stopped; a start writes it anyway).
    fn write_sites(&self, sites: &[ServerSite]) -> Result<()>;
    /// It brings its own PHP (sites say `php: "bundled"`), not the PHP page's php-cgi pools.
    fn own_php(&self) -> bool;
}

/// A server in one of Essenv's WSL distributions: one version at a time, installed on its own tab.
/// Reading its files through `\\wsl$` starts the distribution.
pub struct Wsl {
    pub distro: &'static str,
    /// The folder of the distribution's disk, on Windows.
    pub disk_dir: fn() -> PathBuf,
    pub installed_version: fn() -> Option<String>,
    /// The main port in a config text and the one it has by default (None: Essenv does not need it).
    pub port: Option<(fn(&str) -> u16, u16)>,
}

/// The server of a runtime (None: a language or tool). No `_` arm: a new runtime has to say here
/// whether it is a server.
pub fn get(rt: Runtime) -> Option<&'static dyn Server> {
    Some(match rt {
        Runtime::Nginx => &super::nginx::Nginx,
        Runtime::Apache => &super::apache::Apache,
        Runtime::FrankenPHP => &super::frankenphp::FrankenPhp,
        Runtime::OpenLiteSpeed => &super::openlitespeed::OpenLiteSpeed,
        Runtime::MariaDB => &super::mysqld::Mysqld(Runtime::MariaDB),
        Runtime::MySQL => &super::mysqld::Mysqld(Runtime::MySQL),
        Runtime::PostgreSQL => &super::postgres::Postgres,
        Runtime::MongoDB => &super::mongo::Mongo,
        Runtime::Redis => &super::redis::Redis,
        Runtime::Typesense => &super::typesense::Typesense,
        Runtime::Meilisearch => &super::meilisearch::Meilisearch,
        Runtime::RustFS => &super::objstore::RUSTFS,
        Runtime::MinIO => &super::objstore::MINIO,
        Runtime::Php | Runtime::Node | Runtime::Java | Runtime::Python | Runtime::Kotlin | Runtime::Gradle | Runtime::Flutter | Runtime::Rust | Runtime::Go => return None,
    })
}

/// Every server, in the order of `Runtime::ALL`.
pub fn all() -> impl Iterator<Item = &'static dyn Server> {
    Runtime::ALL.into_iter().filter_map(get)
}

/// The server with this page id ("nginx").
pub fn by_id(id: &str) -> Option<&'static dyn Server> {
    all().find(|s| s.runtime().slug() == id)
}

/// The runtime of a server's page id ("nginx"); None for anything else.
pub fn runtime_of(id: &str) -> Option<Runtime> {
    by_id(id).map(|s| s.runtime())
}

/// `config_ports` without starting WSL (the Groups page asks for every member's ports): the config
/// of a server in WSL is inside its distribution, so this is the port it runs on, else the one
/// Essenv last saw in it.
pub fn known_ports(server: &dyn Server, running: Option<u16>) -> Vec<u16> {
    let Some((_, default)) = server.wsl().and_then(|w| w.port) else { return server.config_ports() };
    let last_seen = || std::fs::read_to_string(port_file(server.runtime())).ok()?.trim().parse().ok();
    vec![running.or_else(last_seen).unwrap_or(default)]
}

fn port_file(rt: Runtime) -> PathBuf {
    crate::paths::data_dir().join("servers").join(rt.slug()).join("port.txt")
}

/// Keep the port in a WSL server's config text for `known_ports` (nothing for the other servers).
pub fn remember_port(server: &dyn Server, config: &str) {
    let Some((port_of, _)) = server.wsl().and_then(|w| w.port) else { return };
    let rt = server.runtime();
    if let Err(e) = std::fs::write(port_file(rt), port_of(config).to_string()) {
        tracing::warn!("could not keep the port of {}: {e}", rt.name());
    }
}

/// The data folder when it can be read now: one inside WSL only while its distribution runs
/// (reading it would start it).
pub fn readable_data_dir(server: &dyn Server, version: Option<&str>) -> Option<PathBuf> {
    if let Some(w) = server.wsl() {
        if (w.installed_version)().is_none() || !crate::wsl::is_running(w.distro) {
            return None;
        }
    }
    server.data_dir(version)
}

/// A server that runs now: what talks to a server takes this, so it uses the version and the ports
/// the server was started with. The default version and the config file can change meanwhile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningServer {
    version: String,
    ports: Vec<u16>,
}

impl RunningServer {
    /// Only for `Servers`, which knows what it started.
    pub(super) fn new(version: &str, ports: &[u16]) -> Self {
        Self { version: version.into(), ports: ports.to_vec() }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// The main port.
    pub fn port(&self) -> u16 {
        self.ports.first().copied().unwrap_or_default()
    }

    pub fn ports(&self) -> &[u16] {
        &self.ports
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_server_answers_for_its_own_runtime() {
        for rt in Runtime::ALL {
            let Some(s) = get(rt) else { continue };
            assert_eq!(s.runtime(), rt, "get({rt:?}) is another server");
            assert!(by_id(rt.slug()).is_some_and(|b| b.runtime() == rt));
            assert!(!s.logs().is_empty(), "{rt:?} has no log");
            assert!(s.config_path().is_absolute() || s.wsl().is_some(), "{rt:?}");
            // A server has sites or data, and one in WSL has no folder in versions\.
            assert!(s.web().is_some() != s.data_dir(None).is_some(), "{rt:?}");
            assert!(s.database().is_none() || s.data_dir(None).is_some(), "{rt:?}");
        }
        assert_eq!(all().count(), 13);
        assert!(get(Runtime::Php).is_none() && by_id("php").is_none() && by_id("phpmyadmin@mysql").is_none());
    }

    #[test]
    fn what_the_pages_derive_from_the_servers() {
        let with = |f: &dyn Fn(&dyn Server) -> bool| all().filter(|s| f(*s)).map(|s| s.runtime().slug()).collect::<Vec<_>>();
        assert_eq!(with(&|s| s.web().is_some()), ["nginx", "apache", "frankenphp", "openlitespeed"]);
        assert_eq!(with(&|s| s.web().is_some_and(|w| w.own_php())), ["frankenphp", "openlitespeed"]);
        assert_eq!(with(&|s| s.wsl().is_some()), ["openlitespeed", "redis", "typesense"]);
        assert_eq!(with(&|s| s.database().is_some()), ["mariadb", "mysql", "postgresql", "mongodb"]);
    }

    #[test]
    fn a_wsl_server_shows_the_port_it_runs_on() {
        assert_eq!(known_ports(&crate::servers::redis::Redis, Some(6390)), [6390]);
    }
}
