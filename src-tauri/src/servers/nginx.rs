//! Nginx: the official Windows zips from nginx.org, run with Essenv's own prefix folder
//! (`<data>\servers\nginx`: conf, logs, temp, html), so the config and logs stay when the version
//! changes. Essenv writes only `conf\essenv-sites.conf` (Sites tab); `nginx.conf` is the user's.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::ServerSpec;
use super::sites::{Pool, conf_path};
use crate::config::ServerSite;
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime};

const DOWNLOADS: &str = "https://nginx.org/en/download.html";

/// `<data>\servers\nginx`.
pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join("nginx")
}

pub fn config_path() -> PathBuf {
    prefix().join("conf").join("nginx.conf")
}

pub fn sites_path() -> PathBuf {
    prefix().join("conf").join("essenv-sites.conf")
}

pub fn logs() -> Vec<(String, PathBuf)> {
    let dir = prefix().join("logs");
    vec![("error.log".into(), dir.join("error.log")), ("access.log".into(), dir.join("access.log"))]
}

/// The versions on nginx.org's download page: mainline (odd minor), stable (newest even minor) and
/// legacy lines, newest first.
pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let html = runtime::http()?.get(DOWNLOADS).send()?.error_for_status()?.text().context("reading nginx.org")?;
    Ok(parse_versions_remote(&html))
}

fn parse_versions(html: &str) -> Vec<String> {
    let mut out: Vec<String> = html
        .match_indices("/download/nginx-")
        .filter_map(|(i, m)| {
            let rest = &html[i + m.len()..];
            let v = rest.split(".zip").next()?;
            (rest.starts_with(&format!("{v}.zip")) && crate::validate::is_version(v)).then(|| v.to_string())
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(runtime::version_key(v)));
    out.dedup();
    out
}

fn parse_versions_remote(html: &str) -> Vec<RemoteVersion> {
    let versions = parse_versions(html);
    let minor = |v: &str| v.split('.').nth(1).and_then(|m| m.parse::<u32>().ok()).unwrap_or(0);
    let newest_stable = versions.iter().find(|v| minor(v) % 2 == 0).cloned();
    versions
        .into_iter()
        .map(|v| {
            let label = if minor(&v) % 2 == 1 {
                "mainline"
            } else if Some(&v) == newest_stable.as_ref() {
                "stable"
            } else {
                "legacy"
            };
            RemoteVersion { url: format!("https://nginx.org/download/nginx-{v}.zip"), version: v, label: label.into(), npm: None, sha256: None }
        })
        .collect()
}

/// The config Essenv starts with: a welcome page on `port`, and the sites file included.
fn default_config(port: u16) -> String {
    format!(
        r#"# Nginx, started by Essenv. Edit freely: Essenv only writes essenv-sites.conf (Sites tab).
worker_processes  1;

error_log  logs/error.log;
pid        logs/nginx.pid;

events {{
    worker_connections  1024;
}}

http {{
    include       mime.types;
    default_type  application/octet-stream;
    access_log    logs/access.log;

    sendfile           on;
    keepalive_timeout  65;
    client_max_body_size  128m;

    server {{
        listen       {port};
        server_name  localhost;
        root         html;
        index        index.html index.htm index.php;
    }}

    include essenv-sites.conf;
}}
"#
    )
}

const WELCOME: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Nginx on Essenv</title>
<style>body{font-family:system-ui,sans-serif;margin:4rem auto;max-width:36rem;color:#222}code{background:#eee;padding:0 .3em}</style></head>
<body><h1>Nginx is running</h1><p>Started by Essenv. This page is <code>servers\nginx\html\index.html</code>; add sites on the Sites tab.</p></body></html>
"#;

/// The first free of 80, 8080, 8081, ...
fn first_free_port() -> u16 {
    std::iter::once(80).chain(8080..8100).find(|p| super::ports::owner(*p).is_none()).unwrap_or(8080)
}

/// Create the prefix folder on first use: conf (mime.types from the version), logs, temp, html.
pub fn ensure_prefix(version: Option<&str>) -> Result<()> {
    let p = prefix();
    for dir in ["conf", "logs", "temp", "html"] {
        std::fs::create_dir_all(p.join(dir))?;
    }
    // Files nginx.conf / essenv-sites.conf include, from the version's own conf folder.
    for name in ["mime.types", "fastcgi_params"] {
        let to = p.join("conf").join(name);
        if let (false, Some(v)) = (to.exists(), version) {
            let from = crate::paths::install_dir(Runtime::Nginx, v).join("conf").join(name);
            std::fs::copy(&from, &to).with_context(|| format!("copying {}", from.display()))?;
        }
    }
    if !config_path().exists() {
        std::fs::write(config_path(), default_config(first_free_port()))?;
    }
    if !sites_path().exists() {
        std::fs::write(sites_path(), SITES_HEADER)?;
    }
    let index = p.join("html").join("index.html");
    if !index.exists() {
        std::fs::write(index, WELCOME)?;
    }
    Ok(())
}

/// Ports in `listen` lines (`listen 80;`, `listen 127.0.0.1:8080 default_server;`, `listen [::]:80;`).
pub fn listen_ports(text: &str) -> Vec<u16> {
    let mut ports: Vec<u16> = text
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter_map(|l| l.strip_prefix("listen"))
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .filter_map(|rest| {
            let addr = rest.trim().split(|c: char| c.is_whitespace() || c == ';').next()?;
            let port = addr.rsplit(':').next()?;
            port.parse().ok()
        })
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

fn nginx(version: &str) -> Result<Command> {
    let exe = runtime::exe_path(Runtime::Nginx, version);
    if !exe.is_file() {
        bail!("Nginx {version} is not installed");
    }
    let mut cmd = proc::command(exe);
    // nginx wants the prefix with forward slashes and a trailing slash.
    let p = format!("{}/", prefix().to_string_lossy().replace('\\', "/"));
    cmd.arg("-p").arg(p).current_dir(prefix());
    Ok(cmd)
}

/// `nginx -t` on `text` (written next to nginx.conf so its includes resolve the same way). `-e stderr`
/// keeps the complaint out of the real error.log.
pub fn check_config(version: &str, text: &str) -> Result<()> {
    ensure_prefix(Some(version))?;
    let tmp = prefix().join("conf").join("nginx.conf.essenv-check");
    std::fs::write(&tmp, text)?;
    let out = nginx(version)?.args(["-c", "conf/nginx.conf.essenv-check", "-e", "stderr", "-t"]).output();
    let _ = std::fs::remove_file(&tmp);
    let out = out.context("running nginx -t")?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).replace("nginx.conf.essenv-check", "nginx.conf");
        let why: Vec<&str> = text.lines().filter(|l| !l.contains("test failed")).collect();
        bail!("{}", why.join("\n").trim());
    }
    Ok(())
}

const SITES_HEADER: &str = "# Written by Essenv from the Sites tab. Changes here are replaced.\n";

/// `essenv-sites.conf`: an upstream per php-cgi pool, a server block per site.
pub fn sites_config(sites: &[ServerSite], pools: &[Pool]) -> String {
    let mut out = String::from(SITES_HEADER);
    for pool in pools {
        out.push_str(&format!("\nupstream {} {{\n", pool.name()));
        for port in &pool.ports {
            out.push_str(&format!("    server 127.0.0.1:{port};\n"));
        }
        out.push_str("}\n");
    }
    for site in sites {
        let pool = site.php.as_ref().and_then(|v| pools.iter().find(|p| &p.php == v));
        let index = if pool.is_some() { "index.php index.html index.htm" } else { "index.html index.htm" };
        out.push_str(&format!(
            r#"
# {domain}
server {{
    listen       {port};
    server_name  {domain};
    root         "{root}";
    index        {index};
"#,
            domain = site.domain,
            port = site.port,
            root = conf_path(&site.root),
        ));
        match pool {
            Some(pool) => out.push_str(&format!(
                r#"
    location / {{
        try_files $uri $uri/ /index.php?$query_string;
    }}

    location ~ \.php$ {{
        try_files $fastcgi_script_name =404;
        fastcgi_pass   {};
        fastcgi_index  index.php;
        fastcgi_param  SCRIPT_FILENAME $document_root$fastcgi_script_name;
        include        fastcgi_params;
    }}
"#,
                pool.name()
            )),
            None => out.push_str("\n    location / {\n        try_files $uri $uri/ =404;\n    }\n"),
        }
        out.push_str("}\n");
    }
    out
}

/// Write the sites file (pools on ports free right now) and return the pools.
pub fn write_sites(sites: &[ServerSite]) -> Result<Vec<Pool>> {
    let pools = super::sites::pools_for(Runtime::Nginx, sites)?;
    std::fs::write(sites_path(), sites_config(sites, &pools))?;
    Ok(pools)
}

pub fn spec(version: &str, sites: &[ServerSite]) -> Result<ServerSpec> {
    ensure_prefix(Some(version))?;
    let pools = write_sites(sites)?;
    let conf = std::fs::read_to_string(config_path()).unwrap_or_default();
    let sites = std::fs::read_to_string(sites_path()).unwrap_or_default();
    let mut ports = listen_ports(&conf);
    ports.extend(listen_ports(&sites));
    ports.sort_unstable();
    ports.dedup();
    let mut main = nginx(version)?;
    main.args(["-c", "conf/nginx.conf"]);
    Ok(ServerSpec { id: Runtime::Nginx.slug().into(), version: version.into(), main, helpers: super::sites::commands(&pools), ports, stop: None, reported: false, log_file: None })
}

// ------------------------------------------------------------------ as a server

pub struct Nginx;

impl super::Server for Nginx {
    fn runtime(&self) -> Runtime {
        Runtime::Nginx
    }
    fn config_path(&self) -> PathBuf {
        config_path()
    }
    fn logs(&self) -> Vec<(String, PathBuf)> {
        logs()
    }
    fn prepare(&self, version: Option<&str>) -> Result<()> {
        ensure_prefix(version)
    }
    fn config_ports(&self) -> Vec<u16> {
        vec![listen_ports(&std::fs::read_to_string(config_path()).unwrap_or_default()).first().copied().unwrap_or(80)]
    }
    fn check_config(&self, version: &str, text: &str) -> Result<()> {
        check_config(version, text)
    }
    fn spec(&self, version: &str, sites: &[crate::config::ServerSite]) -> Result<ServerSpec> {
        spec(version, sites)
    }
    fn exit_reason(&self) -> Vec<String> {
        Vec::new() // on its output
    }
    fn web(&self) -> Option<&dyn super::WebServer> {
        Some(self)
    }
}

impl super::WebServer for Nginx {
    fn write_sites(&self, sites: &[ServerSite]) -> Result<()> {
        write_sites(sites).map(|_| ())
    }
    fn own_php(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_download_page() {
        let html = r#"<a href="/download/nginx-1.31.10.zip">nginx/Windows-1.31.10</a> <a href="/download/nginx-1.31.10.tar.gz">x</a>
            <a href="/download/nginx-1.30.8.zip">nginx/Windows-1.30.8</a> <a href="/download/nginx-1.28.3.zip">nginx/Windows-1.28.3</a>
            <a href="/download/nginx-1.30.8.zip.asc">pgp</a>"#;
        let list = parse_versions_remote(html);
        let got: Vec<(&str, &str)> = list.iter().map(|r| (r.version.as_str(), r.label.as_str())).collect();
        assert_eq!(got, [("1.31.10", "mainline"), ("1.30.8", "stable"), ("1.28.3", "legacy")]);
        assert_eq!(list[1].url, "https://nginx.org/download/nginx-1.30.8.zip");
    }

    #[test]
    fn finds_the_listen_ports() {
        let conf = "server {\n  listen 80;\n  listen [::]:80;\n  listen 127.0.0.1:8443 ssl default_server;\n  # listen 9999;\n  listening_hint 1;\n}\n";
        assert_eq!(listen_ports(conf), [80, 8443]);
    }

    #[test]
    fn sites_become_server_blocks() {
        use crate::servers::sites::site;
        let sites = [site("shop.localhost", Some("8.4.1"), 80), site("docs.localhost", None, 8081)];
        let pools = [Pool { php: "8.4.1".into(), ports: vec![9100, 9101] }];
        let c = sites_config(&sites, &pools);
        assert!(c.contains("upstream essenv_php_8_4_1 {\n    server 127.0.0.1:9100;\n    server 127.0.0.1:9101;\n}"), "{c}");
        assert!(c.contains("server_name  shop.localhost;\n    root         \"C:/www/shop.localhost\";"), "{c}");
        assert!(c.contains("fastcgi_pass   essenv_php_8_4_1;"), "{c}");
        let docs = &c[c.find("# docs.localhost").unwrap()..];
        assert!(docs.contains("listen       8081;") && docs.contains("=404;") && !docs.contains("fastcgi"), "{docs}");
        assert_eq!(listen_ports(&c), [80, 8081]);
        assert_eq!(sites_config(&[], &[]), SITES_HEADER);
    }

    #[test]
    fn the_default_config_includes_the_sites_file() {
        let c = default_config(8080);
        assert!(c.contains("listen       8080;") && c.contains("include essenv-sites.conf;"));
        assert_eq!(listen_ports(&c), [8080]);
    }
}
