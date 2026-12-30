//! Sites on the web servers: the php-cgi pools behind them. php-cgi on Windows answers one request at a
//! time, so each PHP version used by a server's sites gets `POOL_SIZE` processes on their own ports,
//! started with the server and stopped with it.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Result, bail};

use crate::config::ServerSite;
use crate::proc;
use crate::runtime::Runtime;

pub const POOL_SIZE: usize = 4;
/// php-cgi ports are taken from here up. A range per server: two that start at the same moment do not
/// pick the same ports.
fn first_port(server: Runtime) -> u16 {
    match server {
        Runtime::Apache => 9300,
        _ => 9100,
    }
}

/// The php-cgi processes of one PHP version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pool {
    pub php: String,
    pub ports: Vec<u16>,
}

impl Pool {
    /// A name for the pool in server configs: `essenv_php_8_4_12`.
    pub fn name(&self) -> String {
        format!("essenv_php_{}", self.php.replace(['.', '-', '+'], "_"))
    }
}

/// The PHP versions these sites use, in order, once each.
pub fn php_versions(sites: &[ServerSite]) -> Vec<String> {
    let mut v: Vec<String> = sites.iter().filter_map(|s| s.php.clone()).collect();
    v.sort();
    v.dedup();
    v
}

/// A pool per PHP version, on ports that `taken` says are free.
fn plan_pools(first: u16, versions: &[String], taken: impl Fn(u16) -> bool) -> Vec<Pool> {
    let mut free = (first..=u16::MAX).filter(|p| !taken(*p));
    versions.iter().map(|php| Pool { php: php.clone(), ports: free.by_ref().take(POOL_SIZE).collect() }).collect()
}

/// Pools for these sites on ports nobody listens on right now.
pub fn pools_for(server: Runtime, sites: &[ServerSite]) -> Result<Vec<Pool>> {
    let versions = php_versions(sites);
    for v in &versions {
        if !php_cgi(v).is_file() {
            let site = sites.iter().find(|s| s.php.as_ref() == Some(v)).map(|s| s.domain.as_str()).unwrap_or("");
            bail!("PHP {v} (used by {site}) is not installed: install it on the PHP page or pick another version for the site");
        }
    }
    let listening: Vec<u16> = if versions.is_empty() { Vec::new() } else { super::ports::listening().into_iter().map(|(p, _)| p).collect() };
    Ok(plan_pools(first_port(server), &versions, |p| listening.contains(&p)))
}

fn php_cgi(version: &str) -> PathBuf {
    crate::paths::install_dir(Runtime::Php, version).join("php-cgi.exe")
}

/// One `php-cgi -b 127.0.0.1:<port>` per pool port.
pub fn commands(pools: &[Pool]) -> Vec<Command> {
    pools
        .iter()
        .flat_map(|pool| {
            pool.ports.iter().map(|port| {
                let mut c = proc::command(php_cgi(&pool.php));
                c.arg("-b").arg(format!("127.0.0.1:{port}")).current_dir(crate::paths::install_dir(Runtime::Php, &pool.php));
                // php-cgi quits after 500 requests by default; nothing would start it again.
                c.env("PHP_FCGI_MAX_REQUESTS", "0");
                c
            })
        })
        .collect()
}

/// A server's sites, in the order they were added.
pub fn of(sites: &[ServerSite], server: &str) -> Vec<ServerSite> {
    sites.iter().filter(|s| s.server == server).cloned().collect()
}

/// A folder in server configs: forward slashes (Nginx, Apache and Caddy all take them on Windows).
pub fn conf_path(p: &str) -> String {
    p.replace('\\', "/").trim_end_matches('/').to_string()
}

#[cfg(test)]
pub(crate) fn site(domain: &str, php: Option<&str>, port: u16) -> ServerSite {
    ServerSite {
        id: domain.into(),
        server: "nginx".into(),
        domain: domain.into(),
        root: format!(r"C:\www\{domain}\"),
        php: php.map(str::to_string),
        port,
        hosts_entry: false,
        worker: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pool_per_php_version_on_free_ports() {
        let sites = [site("a.localhost", Some("8.4.1"), 80), site("b.localhost", None, 80), site("c.localhost", Some("8.3.9"), 80), site("d.localhost", Some("8.4.1"), 8080)];
        assert_eq!(php_versions(&sites), ["8.3.9", "8.4.1"]);
        let pools = plan_pools(9100, &php_versions(&sites), |p| p == 9101 || p == 9104);
        assert_eq!(pools[0], Pool { php: "8.3.9".into(), ports: vec![9100, 9102, 9103, 9105] });
        assert_eq!(pools[1].ports, [9106, 9107, 9108, 9109]);
        assert_eq!(pools[1].name(), "essenv_php_8_4_1");
        assert!(plan_pools(9100, &[], |_| false).is_empty());
    }

    #[test]
    fn pool_commands_bind_each_port() {
        let pools = [Pool { php: "8.4.1".into(), ports: vec![9100, 9101] }];
        let cmds = commands(&pools);
        assert_eq!(cmds.len(), 2);
        let args: Vec<String> = cmds[1].get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["-b", "127.0.0.1:9101"]);
        assert!(cmds[0].get_envs().any(|(k, v)| k == "PHP_FCGI_MAX_REQUESTS" && v == Some("0".as_ref())));
    }

    #[test]
    fn config_paths_use_forward_slashes() {
        assert_eq!(conf_path(r"C:\www\my app\"), "C:/www/my app");
    }
}
