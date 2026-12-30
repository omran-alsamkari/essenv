//! Apache httpd: Apache Lounge's Windows builds, run as `httpd -d <version folder> -f <Essenv's
//! httpd.conf>`, so modules come from the version while the config, logs and sites live in Essenv's
//! `<data>\servers\apache` and stay when the version changes. Essenv writes only
//! `conf\essenv-sites.conf` (Sites tab); `httpd.conf` is the user's (the Modules tab edits its
//! `LoadModule` lines, after `httpd -t` passed).

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

use super::ServerSpec;
use super::sites::{Pool, conf_path};
use crate::config::ServerSite;
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime};

const LOUNGE: &str = "https://www.apachelounge.com";

pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join("apache")
}

pub fn config_path() -> PathBuf {
    prefix().join("conf").join("httpd.conf")
}

pub fn sites_path() -> PathBuf {
    prefix().join("conf").join("essenv-sites.conf")
}

pub fn logs() -> Vec<(String, PathBuf)> {
    let dir = prefix().join("logs");
    vec![("error.log".into(), dir.join("error.log")), ("access.log".into(), dir.join("access.log"))]
}

/// Apache Lounge keeps only the newest build of each Visual Studio line on its download page.
pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let client = runtime::http()?;
    let html = client.get(format!("{LOUNGE}/download/")).send()?.error_for_status()?.text().context("reading apachelounge.com")?;
    let mut list = parse_versions(&html);
    // The SHA-256 is in a .txt next to each zip.
    for r in &mut list {
        let txt = client.get(format!("{}.txt", r.url)).send().ok().filter(|r| r.status().is_success()).and_then(|r| r.text().ok());
        r.sha256 = txt.as_deref().and_then(parse_sha256);
    }
    Ok(list)
}

/// `href="/download/VS18/binaries/httpd-2.4.71-261112-Win64-VS18.zip"` -> 2.4.71, build 261112.
fn parse_versions(html: &str) -> Vec<RemoteVersion> {
    let mut out: Vec<RemoteVersion> = Vec::new();
    for (i, _) in html.match_indices("href=\"") {
        let rest = &html[i + 6..];
        let Some(href) = rest.split('"').next() else { continue };
        let Some(file) = href.rsplit('/').next() else { continue };
        let Some(name) = file.strip_prefix("httpd-").and_then(|f| f.strip_suffix(".zip")) else { continue };
        // 2.4.71-261112-Win64-VS18
        let parts: Vec<&str> = name.split('-').collect();
        if parts.len() != 4 || !parts[2].eq_ignore_ascii_case("win64") || !crate::validate::is_version(parts[0]) {
            continue;
        }
        let url = if href.starts_with("https://") { href.to_string() } else { format!("{LOUNGE}{href}") };
        if out.iter().any(|r| r.version == parts[0]) {
            continue;
        }
        out.push(RemoteVersion { version: parts[0].into(), url, label: format!("{} build {}", parts[3], parts[1]), npm: None, sha256: None });
    }
    out.sort_by_key(|r| std::cmp::Reverse(runtime::version_key(&r.version)));
    out
}

/// The SHA256 line of Apache Lounge's checksum file.
fn parse_sha256(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|l| l.starts_with("SHA256-Checksum"))?;
    let hash = lines.find(|l| !l.is_empty())?;
    (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
}

/// Modules the default config loads (what a PHP / static site and the Sites tab need).
const LOADED: &[&str] = &[
    "access_compat", "actions", "alias", "allowmethods", "auth_basic", "authn_core", "authn_file", "authz_core", "authz_host",
    "authz_user", "autoindex", "dir", "env", "filter", "headers", "include", "lbmethod_byrequests", "log_config", "mime",
    "negotiation", "proxy", "proxy_balancer", "proxy_fcgi", "rewrite", "setenvif", "slotmem_shm",
];

/// Modules listed in the default config but switched off (turned on in the Modules tab).
const OFF: &[&str] = &[
    "cache", "cache_disk", "deflate", "expires", "http2", "info", "proxy_http", "proxy_wstunnel", "socache_shmcb", "ssl",
    "status", "vhost_alias",
];

fn default_config(port: u16) -> String {
    let p = conf_path(&prefix().to_string_lossy());
    let modules: String = LOADED
        .iter()
        .map(|m| format!("LoadModule {m}_module modules/mod_{m}.so\n"))
        .chain(OFF.iter().map(|m| format!("#LoadModule {m}_module modules/mod_{m}.so\n")))
        .collect();
    format!(
        r#"# Apache httpd, started by Essenv. Edit freely: Essenv only writes essenv-sites.conf (Sites tab).
# ServerRoot is the running Apache version's folder (Essenv starts httpd with -d), so modules/ and
# conf/mime.types below are that version's. Switch modules on the Modules tab or here.

Listen {port}
ServerName localhost:{port}
ServerAdmin admin@localhost

{modules}
<IfModule dir_module>
    DirectoryIndex index.html index.php
</IfModule>

DocumentRoot "{p}/htdocs"
<Directory />
    AllowOverride none
    Require all denied
</Directory>
<Directory "{p}/htdocs">
    Options Indexes FollowSymLinks
    AllowOverride All
    Require all granted
</Directory>
<Files ".ht*">
    Require all denied
</Files>

ErrorLog "{p}/logs/error.log"
LogLevel warn
LogFormat "%h %l %u %t \"%r\" %>s %b \"%{{Referer}}i\" \"%{{User-Agent}}i\"" combined
CustomLog "{p}/logs/access.log" combined
PidFile "{p}/logs/httpd.pid"

TypesConfig conf/mime.types
AddType application/x-compress .Z
AddType application/x-gzip .gz .tgz

# Windows: no accept filters (they break with some antivirus and VPN drivers).
AcceptFilter http none
AcceptFilter https none

IncludeOptional "{p}/conf/essenv-sites.conf"
"#
    )
}

const WELCOME: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Apache on Essenv</title>
<style>body{font-family:system-ui,sans-serif;margin:4rem auto;max-width:36rem;color:#222}code{background:#eee;padding:0 .3em}</style></head>
<body><h1>Apache is running</h1><p>Started by Essenv. This page is <code>servers\apache\htdocs\index.html</code>; add sites on the Sites tab.</p></body></html>
"#;

const SITES_HEADER: &str = "# Written by Essenv from the Sites tab. Changes here are replaced.\n";

fn first_free_port() -> u16 {
    std::iter::once(80).chain(8080..8100).find(|p| super::ports::owner(*p).is_none()).unwrap_or(8080)
}

/// Create the folder on first use: conf (httpd.conf, sites file), logs, htdocs.
pub fn ensure_prefix() -> Result<()> {
    let p = prefix();
    for dir in ["conf", "logs", "htdocs"] {
        std::fs::create_dir_all(p.join(dir))?;
    }
    if !config_path().exists() {
        std::fs::write(config_path(), default_config(first_free_port()))?;
    }
    if !sites_path().exists() {
        std::fs::write(sites_path(), SITES_HEADER)?;
    }
    let index = p.join("htdocs").join("index.html");
    if !index.exists() {
        std::fs::write(index, WELCOME)?;
    }
    Ok(())
}

/// Ports in `Listen` lines (`Listen 80`, `Listen 127.0.0.1:8080`, `Listen [::]:80 http`).
pub fn listen_ports(text: &str) -> Vec<u16> {
    let mut ports: Vec<u16> = text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let key = words.next()?;
            if !key.eq_ignore_ascii_case("Listen") {
                return None;
            }
            words.next()?.rsplit(':').next()?.parse().ok()
        })
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// `essenv-sites.conf`: a balancer per php-cgi pool, `Listen` for ports httpd.conf does not listen
/// on, then per port a localhost host (keeps the welcome page the default) and the sites.
pub fn sites_config(sites: &[ServerSite], pools: &[Pool], main_ports: &[u16]) -> String {
    let p = conf_path(&prefix().to_string_lossy());
    let mut out = String::from(SITES_HEADER);
    let mut ports: Vec<u16> = sites.iter().map(|s| s.port).collect();
    ports.sort_unstable();
    ports.dedup();
    for port in ports.iter().filter(|p| !main_ports.contains(p)) {
        out.push_str(&format!("Listen {port}\n"));
    }
    for pool in pools {
        out.push_str(&format!("\n<Proxy \"balancer://{}/\">\n", pool.name()));
        for port in &pool.ports {
            out.push_str(&format!("    BalancerMember \"fcgi://127.0.0.1:{port}\"\n"));
        }
        out.push_str("</Proxy>\n");
    }
    for port in &ports {
        out.push_str(&format!("\n<VirtualHost *:{port}>\n    ServerName localhost\n    DocumentRoot \"{p}/htdocs\"\n</VirtualHost>\n"));
        for site in sites.iter().filter(|s| s.port == *port) {
            let root = conf_path(&site.root);
            let pool = site.php.as_ref().and_then(|v| pools.iter().find(|p| &p.php == v));
            out.push_str(&format!(
                r#"
# {domain}
<VirtualHost *:{port}>
    ServerName {domain}
    DocumentRoot "{root}"
    <Directory "{root}">
        Options Indexes FollowSymLinks
        AllowOverride All
        Require all granted
    </Directory>
    DirectoryIndex {index}
"#,
                domain = site.domain,
                index = if pool.is_some() { "index.php index.html index.htm" } else { "index.html index.htm" },
            ));
            if let Some(pool) = pool {
                // Through a balancer Apache hands php-cgi `proxy:fcgi://host:port/C:/...` (php-fpm
                // strips that, php-cgi does not): pass the plain Windows path as SCRIPT_FILENAME.
                out.push_str(&format!(
                    r#"    <FilesMatch "\.php$">
        ProxyFCGISetEnvIf "reqenv('SCRIPT_FILENAME') =~ m#^(?:proxy:fcgi://[^/]+)?/*([A-Za-z]:/.*)$#" SCRIPT_FILENAME "$1"
        SetHandler "proxy:balancer://{}/"
    </FilesMatch>
"#,
                    pool.name()
                ));
            }
            out.push_str("</VirtualHost>\n");
        }
    }
    out
}

pub fn write_sites(sites: &[ServerSite]) -> Result<Vec<Pool>> {
    ensure_prefix()?;
    let pools = super::sites::pools_for(Runtime::Apache, sites)?;
    let main = listen_ports(&std::fs::read_to_string(config_path()).unwrap_or_default());
    std::fs::write(sites_path(), sites_config(sites, &pools, &main))?;
    Ok(pools)
}

fn httpd(version: &str) -> Result<Command> {
    let exe = runtime::exe_path(Runtime::Apache, version);
    if !exe.is_file() {
        bail!("Apache {version} is not installed");
    }
    let mut cmd = proc::command(exe);
    cmd.arg("-d").arg(conf_path(&crate::paths::install_dir(Runtime::Apache, version).to_string_lossy())).current_dir(prefix());
    Ok(cmd)
}

/// `httpd -t` on `text` (written next to httpd.conf so relative includes resolve the same way).
pub fn check_config(version: &str, text: &str) -> Result<()> {
    ensure_prefix()?;
    let tmp = prefix().join("conf").join("httpd.conf.essenv-check");
    std::fs::write(&tmp, text)?;
    let out = httpd(version)?.arg("-f").arg(&tmp).arg("-t").output();
    let _ = std::fs::remove_file(&tmp);
    let out = out.context("running httpd -t")?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).replace("httpd.conf.essenv-check", "httpd.conf");
        bail!("{}", text.trim());
    }
    Ok(())
}

pub fn spec(version: &str, sites: &[ServerSite]) -> Result<ServerSpec> {
    let pools = write_sites(sites)?;
    let conf = std::fs::read_to_string(config_path()).unwrap_or_default();
    let mut ports = listen_ports(&conf);
    ports.extend(sites.iter().map(|s| s.port));
    ports.sort_unstable();
    ports.dedup();
    let mut main = httpd(version)?;
    main.arg("-f").arg(config_path());
    Ok(ServerSpec { id: Runtime::Apache.slug().into(), version: version.into(), main, helpers: super::sites::commands(&pools), ports, stop: None, reported: false, log_file: None })
}

// ------------------------------------------------------------------ Modules tab

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ApacheModule {
    /// e.g. `rewrite` (the `LoadModule rewrite_module modules/mod_rewrite.so` line).
    pub name: String,
    pub active: bool,
    /// What it is for, for common modules.
    pub note: Option<String>,
}

fn note(name: &str) -> Option<&'static str> {
    Some(match name {
        "rewrite" => "URL rewriting (.htaccess RewriteRule, pretty URLs in Laravel / WordPress)",
        "ssl" => "HTTPS (needs socache_shmcb and a certificate)",
        "socache_shmcb" => "Session cache for ssl",
        "headers" => "Set or change HTTP headers",
        "proxy" => "Base for the proxy modules",
        "proxy_fcgi" => "PHP through php-cgi (used by PHP sites)",
        "proxy_balancer" => "Spreads PHP requests over the php-cgi pool (used by PHP sites)",
        "lbmethod_byrequests" => "Balancing method for the php-cgi pool (used by PHP sites)",
        "slotmem_shm" => "Shared memory for proxy_balancer (used by PHP sites)",
        "proxy_http" => "Reverse proxy to another HTTP server (Node.js, Vite)",
        "proxy_wstunnel" => "WebSockets through the reverse proxy",
        "deflate" => "gzip compression of responses",
        "expires" => "Cache headers by file type",
        "http2" => "HTTP/2",
        "status" => "server-status page",
        "info" => "server-info page",
        "vhost_alias" => "Mass virtual hosts from folder names",
        "dir" => "DirectoryIndex (index.php, index.html)",
        "mime" => "Content types by file extension",
        "log_config" => "The access log format",
        "authz_core" | "authz_host" => "Require all granted / denied",
        "alias" => "Alias and Redirect",
        "autoindex" => "Folder listings",
        "cache" | "cache_disk" => "Response cache",
        "access_compat" => "Order / Allow / Deny (Apache 2.2 syntax in older .htaccess files)",
        "actions" => "Run a handler or script for a file type",
        "allowmethods" => "Limit which HTTP methods are allowed",
        "auth_basic" => "Password prompt (Basic authentication)",
        "authn_core" | "authn_file" => "Users for Basic authentication (htpasswd file)",
        "authz_user" => "Require user / valid-user",
        "env" => "SetEnv / PassEnv",
        "filter" => "Output filters (deflate uses them)",
        "include" => "Server Side Includes",
        "negotiation" => "Content negotiation (index.html.en, MultiViews)",
        "setenvif" => "SetEnvIf (common in .htaccess files)",
        _ => return None,
    })
}

/// `LoadModule x_module ...` lines: (name, active, line index).
fn load_lines(text: &str) -> Vec<(String, bool, usize)> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| {
            let t = l.trim();
            let (active, rest) = match t.strip_prefix('#') {
                Some(r) => (false, r.trim_start()),
                None => (true, t),
            };
            let mut w = rest.split_whitespace();
            if !w.next()?.eq_ignore_ascii_case("LoadModule") {
                return None;
            }
            let name = w.next()?.strip_suffix("_module")?.to_string();
            w.next()?;
            Some((name, active, i))
        })
        .collect()
}

/// Every module of the version: active or not in httpd.conf, or only on disk.
pub fn modules(version: &str) -> Result<Vec<ApacheModule>> {
    ensure_prefix()?;
    let text = std::fs::read_to_string(config_path())?;
    let lines = load_lines(&text);
    let dir = crate::paths::install_dir(Runtime::Apache, version).join("modules");
    let on_disk: Vec<String> = std::fs::read_dir(&dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("mod_")?.strip_suffix(".so").map(str::to_string))
        .collect();
    let mut out: Vec<ApacheModule> = on_disk
        .iter()
        .map(|name| {
            // The last line for a module wins in Apache too.
            let active = lines.iter().rev().find(|(n, ..)| n == name).is_some_and(|(_, a, _)| *a);
            ApacheModule { name: name.clone(), active, note: note(name).map(str::to_string) }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// httpd.conf with module `name` switched on or off (an existing line is (un)commented, a new one
/// is added after the last LoadModule line).
pub fn with_module(text: &str, name: &str, on: bool) -> String {
    let lines = load_lines(text);
    let mut out: Vec<String> = text.lines().map(str::to_string).collect();
    let mine: Vec<usize> = lines.iter().filter(|(n, ..)| n == name).map(|(.., i)| *i).collect();
    if mine.is_empty() {
        if on {
            let at = lines.last().map(|(.., i)| i + 1).unwrap_or(0);
            out.insert(at, format!("LoadModule {name}_module modules/mod_{name}.so"));
        }
    } else {
        for i in mine {
            let body = out[i].trim().trim_start_matches('#').trim_start().to_string();
            out[i] = if on { body } else { format!("#{body}") };
        }
    }
    let mut s = out.join("\n");
    if text.ends_with('\n') {
        s.push('\n');
    }
    s
}

// ------------------------------------------------------------------ as a server

pub struct Apache;

impl super::Server for Apache {
    fn runtime(&self) -> Runtime {
        Runtime::Apache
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

impl super::WebServer for Apache {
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
    use crate::servers::sites::site;

    #[test]
    fn reads_the_download_page_and_checksum_file() {
        let html = r#"<a href="/download/VS18/binaries/httpd-2.4.71-261112-Win64-VS18.zip">x</a>
            <a href="/download/VS18/binaries/httpd-2.4.71-261112-Win64-VS18.zip.txt">t</a>
            <a href="/download/VS18/binaries/httpd-2.4.71-261112-win32-vs18.zip">32</a>
            <a href="/download/VS18/modules/mod_jk-1.2.50-win64-VS18.zip">jk</a>"#;
        let list = parse_versions(html);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].version, "2.4.71");
        assert_eq!(list[0].label, "VS18 build 261112");
        assert_eq!(list[0].url, "https://www.apachelounge.com/download/VS18/binaries/httpd-2.4.71-261112-Win64-VS18.zip");
        let txt = "\u{feff}Checksums\r\n\r\nSHA1-Checksum for: x.zip:\r\n3493F205D220F13651AD564C48F51F43C080C5FC\r\n\r\nSHA256-Checksum for: x.zip:\r\n44961A929DFF16B767B3ADBCEA55760A942A00239B2891DC55806BE34029E1FC\r\n";
        assert_eq!(parse_sha256(txt).as_deref(), Some("44961a929dff16b767b3adbcea55760a942a00239b2891dc55806be34029e1fc"));
        assert_eq!(parse_sha256("nothing"), None);
    }

    #[test]
    fn finds_listen_ports_and_the_sites_include() {
        let c = default_config(8080);
        assert_eq!(listen_ports(&c), [8080]);
        assert!(c.contains("IncludeOptional") && c.contains("essenv-sites.conf"));
        assert_eq!(listen_ports("Listen 80\n# Listen 81\nListen 127.0.0.1:8443 https\nlisten [::]:80\n"), [80, 8443]);
    }

    #[test]
    fn sites_become_virtual_hosts() {
        let sites = [site("shop.localhost", Some("8.4.1"), 80), site("docs.localhost", None, 8081)];
        let pools = [Pool { php: "8.4.1".into(), ports: vec![9100, 9101] }];
        let c = sites_config(&sites, &pools, &[80]);
        assert!(c.contains("Listen 8081\n") && !c.contains("Listen 80\n"), "{c}");
        assert!(c.contains("<Proxy \"balancer://essenv_php_8_4_1/\">\n    BalancerMember \"fcgi://127.0.0.1:9100\"\n    BalancerMember \"fcgi://127.0.0.1:9101\"\n</Proxy>"), "{c}");
        let shop = &c[c.find("# shop.localhost").unwrap()..];
        assert!(shop.contains("ServerName shop.localhost\n    DocumentRoot \"C:/www/shop.localhost\""), "{shop}");
        assert!(shop.contains("SetHandler \"proxy:balancer://essenv_php_8_4_1/\""), "{shop}");
        assert!(shop.contains("ProxyFCGISetEnvIf") && shop.contains("SCRIPT_FILENAME \"$1\""), "{shop}");
        let docs = &c[c.find("# docs.localhost").unwrap()..];
        assert!(docs.starts_with("# docs.localhost\n<VirtualHost *:8081>") && !docs.contains("SetHandler"), "{docs}");
        // The welcome page stays the default host on each port, before the sites.
        assert!(c.find("<VirtualHost *:80>\n    ServerName localhost").unwrap() < c.find("# shop.localhost").unwrap());
        assert_eq!(sites_config(&[], &[], &[80]), SITES_HEADER);
    }

    #[test]
    fn switches_modules_in_httpd_conf() {
        let text = "Listen 80\nLoadModule rewrite_module modules/mod_rewrite.so\n#LoadModule ssl_module modules/mod_ssl.so\nServerName x\n";
        let on = with_module(text, "ssl", true);
        assert!(on.contains("\nLoadModule ssl_module modules/mod_ssl.so\n"), "{on}");
        let off = with_module(text, "rewrite", false);
        assert!(off.contains("\n#LoadModule rewrite_module"), "{off}");
        let added = with_module(text, "deflate", true);
        assert_eq!(added.lines().nth(3), Some("LoadModule deflate_module modules/mod_deflate.so"), "{added}");
        assert_eq!(with_module(text, "deflate", false), text, "switching off a module that is not there changes nothing");
        assert_eq!(load_lines(&on).iter().filter(|(_, a, _)| *a).count(), 2);
    }
}
