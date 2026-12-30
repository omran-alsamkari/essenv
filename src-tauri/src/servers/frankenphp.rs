//! FrankenPHP: the official native Windows build (Caddy with PHP embedded, thread-safe), from GitHub
//! releases. Run as `frankenphp run --config <Essenv's Caddyfile>` from `<data>\servers\frankenphp`,
//! which also holds its own php.ini (found through PHPRC) and the logs, so they stay when the version
//! changes. `conf.d\essenv.ini` (PHP_INI_SCAN_DIR) points `extension_dir` at the running version.
//! Essenv writes only `essenv-sites.caddy` (Sites tab); the Caddyfile and php.ini are the user's.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::ServerSpec;
use super::sites::conf_path;
use crate::config::ServerSite;
use crate::php_ext::{self, ExtensionKind, ExtensionState, PhpExtension};
use crate::proc;
use crate::runtime::{self, RemoteVersion, Runtime};

const RELEASES: &str = "https://api.github.com/repos/php/frankenphp/releases?per_page=30";
const ASSET: &str = "frankenphp-windows-x86_64.zip";
/// `ServerSite::php` of a FrankenPHP site that runs PHP (always its own bundled PHP).
pub const BUNDLED: &str = "bundled";

pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join("frankenphp")
}

pub fn config_path() -> PathBuf {
    prefix().join("Caddyfile")
}

pub fn sites_path() -> PathBuf {
    prefix().join("essenv-sites.caddy")
}

pub fn ini_path() -> PathBuf {
    prefix().join("php.ini")
}

pub fn logs() -> Vec<(String, PathBuf)> {
    let dir = prefix().join("logs");
    vec![("frankenphp.log".into(), dir.join("frankenphp.log")), ("access.log".into(), dir.join("access.log"))]
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    prerelease: bool,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

/// Releases with a Windows build (since 1.12), newest first.
pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let releases: Vec<Release> = runtime::http()?.get(RELEASES).send()?.error_for_status()?.json().context("reading GitHub releases")?;
    Ok(parse_releases(releases))
}

fn parse_releases(releases: Vec<Release>) -> Vec<RemoteVersion> {
    let mut out: Vec<RemoteVersion> = releases
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let asset = r.assets.into_iter().find(|a| a.name == ASSET)?;
            let version = r.tag_name.trim_start_matches('v').to_string();
            crate::validate::is_version(&version).then(|| RemoteVersion {
                url: asset.browser_download_url,
                label: if r.prerelease { "pre-release".into() } else { "GitHub".into() },
                sha256: asset.digest.and_then(|d| d.strip_prefix("sha256:").map(str::to_string)),
                npm: None,
                version,
            })
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(runtime::version_key(&r.version)));
    out
}

fn default_config(port: u16) -> String {
    let p = conf_path(&prefix().to_string_lossy());
    format!(
        r#"# FrankenPHP (Caddy with PHP), started by Essenv. Edit freely: Essenv only writes
# essenv-sites.caddy (Sites tab). PHP settings are in php.ini next to this file.
{{
	# Essenv restarts FrankenPHP to apply changes, so Caddy's admin API (port 2019) is off.
	admin off
	# Sites use http:// addresses: no certificates.
	auto_https off
	frankenphp
	log {{
		output file "{p}/logs/frankenphp.log"
	}}
}}

# Any host on this port that no site claims (localhost, 127.0.0.1, ...).
http://:{port} {{
	root "{p}/public"
	log {{
		output file "{p}/logs/access.log"
	}}
	php_server
}}

import "{p}/essenv-sites.caddy"
"#
    )
}

const WELCOME: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>FrankenPHP on Essenv</title>
<style>body{font-family:system-ui,sans-serif;margin:4rem auto;max-width:36rem;color:#222}code{background:#eee;padding:0 .3em}</style></head>
<body><h1>FrankenPHP is running</h1><p>Started by Essenv with PHP <?= PHP_VERSION ?>. This page is <code>servers\frankenphp\public\index.php</code>; add sites on the Sites tab.</p></body></html>
"#;

const SITES_HEADER: &str = "# Written by Essenv from the Sites tab. Changes here are replaced.\n";

/// Extensions switched on in the php.ini Essenv creates (when the version has them).
const DEFAULT_EXTENSIONS: &[&str] = &["curl", "fileinfo", "gd", "intl", "mbstring", "mysqli", "openssl", "pdo_mysql", "pdo_sqlite", "sqlite3", "zip"];

fn first_free_port() -> u16 {
    std::iter::once(80).chain(8080..8100).find(|p| super::ports::owner(*p).is_none()).unwrap_or(8080)
}

/// Create the folder on first use: Caddyfile, sites file, php.ini (from the version's
/// php.ini-development), logs, the welcome page; and point extension_dir at `version`.
pub fn ensure_prefix(version: Option<&str>) -> Result<()> {
    let p = prefix();
    for dir in ["logs", "public", "conf.d"] {
        std::fs::create_dir_all(p.join(dir))?;
    }
    if !config_path().exists() {
        std::fs::write(config_path(), default_config(first_free_port()))?;
    }
    if !sites_path().exists() {
        std::fs::write(sites_path(), SITES_HEADER)?;
    }
    let index = p.join("public").join("index.php");
    if !index.exists() {
        std::fs::write(index, WELCOME)?;
    }
    if let Some(v) = version {
        let dir = crate::paths::install_dir(Runtime::FrankenPHP, v);
        if !ini_path().exists() {
            let template = std::fs::read_to_string(dir.join("php.ini-development")).unwrap_or_default();
            let mut ini = template;
            for ext in DEFAULT_EXTENSIONS {
                if dir.join("ext").join(format!("php_{ext}.dll")).is_file() {
                    ini = php_ext::set_enabled(&ini, ext, true, false);
                }
            }
            std::fs::write(ini_path(), ini)?;
        }
        std::fs::write(
            p.join("conf.d").join("essenv.ini"),
            format!("; Written by Essenv: the extensions of the FrankenPHP version that runs.\nextension_dir = \"{}/ext\"\n", conf_path(&dir.to_string_lossy())),
        )?;
    }
    Ok(())
}

/// Ports of the site addresses (`http://localhost:8080`, `:8081`, `http://a.localhost`), top level only.
pub fn listen_ports(text: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    let mut depth = 0i32;
    for line in text.lines() {
        let l = line.split('#').next().unwrap_or("").trim();
        // `(name) {` is a snippet and `&(name) {` a named route: reusable text, not a site.
        if depth == 0 && l.ends_with('{') && l != "{" && !l.starts_with('(') && !l.starts_with("&(") {
            for addr in l.trim_end_matches('{').split([',', ' ', '\t']).map(str::trim).filter(|a| !a.is_empty()) {
                let (scheme_port, rest) = match addr.split_once("://") {
                    Some(("http", r)) => (80, r),
                    Some((_, r)) => (443, r),
                    None => (443, addr),
                };
                let host_port = rest.split('/').next().unwrap_or("");
                let port = host_port.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).unwrap_or(scheme_port);
                ports.push(port);
            }
        }
        depth += l.matches('{').count() as i32 - l.matches('}').count() as i32;
    }
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// `essenv-sites.caddy`: a site block per site; PHP through `php_server` (with a worker when set).
pub fn sites_config(sites: &[ServerSite]) -> String {
    let p = conf_path(&prefix().to_string_lossy());
    let mut out = String::from(SITES_HEADER);
    for site in sites {
        let root = conf_path(&site.root);
        out.push_str(&format!(
            "\n# {domain}\nhttp://{domain}:{port} {{\n\troot \"{root}\"\n\tlog {{\n\t\toutput file \"{p}/logs/access.log\"\n\t}}\n",
            domain = site.domain,
            port = site.port,
        ));
        match (&site.php, &site.worker) {
            (None, _) => out.push_str("\tfile_server\n"),
            (Some(_), None) => out.push_str("\tphp_server\n"),
            (Some(_), Some(worker)) => out.push_str(&format!(
                "\tphp_server {{\n\t\tworker {{\n\t\t\tfile \"{root}/{worker}\"\n\t\t\twatch \"{root}/**/*.php\"\n\t\t}}\n\t}}\n",
                worker = worker.replace('\\', "/"),
            )),
        }
        out.push_str("}\n");
    }
    out
}

pub fn write_sites(sites: &[ServerSite]) -> Result<()> {
    ensure_prefix(None)?;
    std::fs::write(sites_path(), sites_config(sites))?;
    Ok(())
}

fn frankenphp(version: &str) -> Result<Command> {
    let exe = runtime::exe_path(Runtime::FrankenPHP, version);
    if !exe.is_file() {
        bail!("FrankenPHP {version} is not installed");
    }
    let mut cmd = proc::command(exe);
    cmd.current_dir(prefix()).env("PHPRC", prefix()).env("PHP_INI_SCAN_DIR", prefix().join("conf.d"));
    Ok(cmd)
}

/// `frankenphp validate` on `text` (written next to the Caddyfile so imports resolve the same way).
pub fn check_config(version: &str, text: &str) -> Result<()> {
    ensure_prefix(Some(version))?;
    let tmp = prefix().join("Caddyfile.essenv-check");
    std::fs::write(&tmp, text)?;
    let out = frankenphp(version)?.args(["validate", "--adapter", "caddyfile", "--config"]).arg(&tmp).output();
    let _ = std::fs::remove_file(&tmp);
    let out = out.context("running frankenphp validate")?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).replace("Caddyfile.essenv-check", "Caddyfile");
        // Caddy logs JSON lines; the last one with "error" says why.
        let why = text.lines().rev().find_map(json_error).unwrap_or_else(|| text.trim().to_string());
        bail!("{why}");
    }
    Ok(())
}

/// Why FrankenPHP ended: it logs to its file, not to the output Essenv keeps.
pub fn exit_reason() -> Option<String> {
    let text = std::fs::read(prefix().join("logs").join("frankenphp.log")).ok()?;
    let tail = &text[text.len().saturating_sub(256 * 1024)..];
    last_run_error(&String::from_utf8_lossy(tail))
}

/// The last error of the newest run in a Caddy JSON log (a run starts with "using config from file").
fn last_run_error(log: &str) -> Option<String> {
    let run = log.rfind("\"using config from file\"").map_or(log, |i| &log[i..]);
    run.lines().rev().filter(|l| l.contains(r#""level":"error""#) || l.contains(r#""level":"fatal""#)).find_map(json_error)
}

/// The `error` (or `msg`) of a Caddy JSON log line, or the line when it is plain text.
fn json_error(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    match serde_json::from_str::<serde_json::Value>(line) {
        Ok(v) => v.get("error").or_else(|| v.get("msg")).and_then(|e| e.as_str()).map(str::to_string),
        Err(_) => Some(line.to_string()),
    }
}

pub fn spec(version: &str, sites: &[ServerSite]) -> Result<ServerSpec> {
    ensure_prefix(Some(version))?;
    write_sites(sites)?;
    let mut ports = listen_ports(&std::fs::read_to_string(config_path()).unwrap_or_default());
    ports.extend(sites.iter().map(|s| s.port));
    ports.sort_unstable();
    ports.dedup();
    let mut main = frankenphp(version)?;
    main.args(["run", "--adapter", "caddyfile", "--config"]).arg(config_path());
    Ok(ServerSpec { id: Runtime::FrankenPHP.slug().into(), version: version.into(), main, helpers: Vec::new(), ports, stop: None, reported: false, log_file: None })
}

// ------------------------------------------------------------------ PHP extensions tab

/// The bundled PHP's `php.exe`, run with FrankenPHP's own php.ini.
fn php(version: &str) -> Command {
    let dir = crate::paths::install_dir(Runtime::FrankenPHP, version);
    let mut c = proc::command(dir.join("php.exe"));
    c.env("PHPRC", prefix()).env("PHP_INI_SCAN_DIR", prefix().join("conf.d"));
    c
}

/// The bundled PHP's version, e.g. `8.5.13`.
pub fn php_version(version: &str) -> Option<String> {
    let out = php(version).args(["-n", "-r", "echo PHP_VERSION;"]).output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// Built-in modules and the DLLs in the version's `ext\`, with their state in FrankenPHP's php.ini.
pub fn extensions(version: &str) -> Result<Vec<PhpExtension>> {
    ensure_prefix(Some(version))?;
    let ini = std::fs::read_to_string(ini_path()).unwrap_or_default();
    let active = php_ext::active_in_ini(&ini);
    let out = php(version).args(["-n", "-m"]).output().context("running the bundled php.exe")?;
    let mut list: Vec<PhpExtension> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .take_while(|l| *l != "[Zend Modules]")
        .filter(|l| !l.is_empty() && !l.starts_with('['))
        .map(|n| PhpExtension { name: n.to_ascii_lowercase(), state: ExtensionState::Active, kind: ExtensionKind::BuiltIn, version: None })
        .collect();
    for name in dlls(version) {
        if list.iter().any(|e| e.name == name) {
            continue;
        }
        let state = if active.contains(&name) { ExtensionState::Active } else { ExtensionState::Inactive };
        list.push(PhpExtension { name, state, kind: ExtensionKind::Bundled, version: None });
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

fn dlls(version: &str) -> Vec<String> {
    let dir = crate::paths::install_dir(Runtime::FrankenPHP, version).join("ext");
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let f = e.file_name().into_string().ok()?;
            let name = f.strip_prefix("php_")?.strip_suffix(".dll")?.to_ascii_lowercase();
            (!["dl_test", "zend_test"].contains(&name.as_str())).then_some(name)
        })
        .collect()
}

/// Switch an extension in FrankenPHP's php.ini. Returns PHP's startup warning if it no longer loads.
pub fn toggle_extension(version: &str, name: &str, on: bool) -> Result<Option<String>> {
    if !dlls(version).iter().any(|n| n == name) {
        bail!("FrankenPHP {version} has no extension {name}");
    }
    ensure_prefix(Some(version))?;
    let ini = std::fs::read_to_string(ini_path())?;
    std::fs::write(ini_path(), php_ext::set_enabled(&ini, name, on, false))?;
    let out = php(version).arg("-m").output().ok();
    Ok(out.and_then(|o| {
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        text.lines().find(|l| l.contains("PHP Startup") || l.contains("Warning:")).map(|l| l.trim().to_string())
    }))
}

/// A site's worker script: relative to its folder, a `.php` file that exists there.
pub fn check_worker(root: &str, worker: &str) -> Result<(), String> {
    let w = worker.trim();
    let path = std::path::Path::new(w);
    if w.is_empty() || path.is_absolute() || w.contains("..") || w.contains(':') || !w.to_ascii_lowercase().ends_with(".php") {
        return Err("The worker is a .php file inside the site folder, e.g. index.php".into());
    }
    if !std::path::Path::new(root).join(path).is_file() {
        return Err(format!("{w} is not in the site folder"));
    }
    Ok(())
}

// ------------------------------------------------------------------ as a server

pub struct FrankenPhp;

impl super::Server for FrankenPhp {
    fn runtime(&self) -> Runtime {
        Runtime::FrankenPHP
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
        exit_reason().into_iter().collect()
    }
    fn web(&self) -> Option<&dyn super::WebServer> {
        Some(self)
    }
}

impl super::WebServer for FrankenPhp {
    fn write_sites(&self, sites: &[ServerSite]) -> Result<()> {
        write_sites(sites)
    }
    fn own_php(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::servers::sites::site;

    fn release(tag: &str, pre: bool, assets: &[&str]) -> Release {
        Release {
            tag_name: tag.into(),
            prerelease: pre,
            draft: false,
            assets: assets
                .iter()
                .map(|n| Asset { name: (*n).into(), browser_download_url: format!("https://github.com/x/{tag}/{n}"), digest: Some("sha256:abc".into()) })
                .collect(),
        }
    }

    #[test]
    fn only_releases_with_a_windows_build() {
        let list = parse_releases(vec![
            release("v1.14.1", false, &["frankenphp-linux-x86_64", ASSET]),
            release("v1.11.0", false, &["frankenphp-linux-x86_64"]),
            release("v1.15.0-rc.1", true, &[ASSET]),
        ]);
        let got: Vec<(&str, &str)> = list.iter().map(|r| (r.version.as_str(), r.label.as_str())).collect();
        assert_eq!(got, [("1.15.0-rc.1", "pre-release"), ("1.14.1", "GitHub")]);
        assert_eq!(list[1].sha256.as_deref(), Some("abc"));
        assert!(list[1].url.ends_with(ASSET));
    }

    #[test]
    fn finds_the_site_ports_of_a_caddyfile() {
        let c = default_config(8080);
        assert_eq!(listen_ports(&c), [8080], "the global options block is not a site");
        let text = "{\n\tadmin off\n}\nhttp://a.localhost, http://b.localhost:8081 {\n\troot x\n\tlog {\n\t\toutput file y\n\t}\n}\n:9000 {\n}\nexample.test {\n}\n";
        assert_eq!(listen_ports(text), [80, 443, 8081, 9000]);
        let snippets = "(headers) {\n\theader x y\n}\n&(shared) {\n\trespond ok\n}\nhttp://a.localhost:8080 {\n\timport headers\n}\n";
        assert_eq!(listen_ports(snippets), [8080]);
    }

    #[test]
    fn sites_become_caddy_site_blocks() {
        let mut worker = site("app.localhost", Some(BUNDLED), 80);
        worker.worker = Some(r"public\index.php".into());
        let sites = [site("shop.localhost", Some(BUNDLED), 80), site("docs.localhost", None, 8081), worker];
        let c = sites_config(&sites);
        let shop = &c[c.find("# shop.localhost").unwrap()..c.find("# docs.localhost").unwrap()];
        assert!(shop.contains("http://shop.localhost:80 {\n\troot \"C:/www/shop.localhost\"") && shop.contains("\tphp_server\n"), "{shop}");
        let docs = &c[c.find("# docs.localhost").unwrap()..c.find("# app.localhost").unwrap()];
        assert!(docs.contains("\tfile_server\n") && !docs.contains("php_server"), "{docs}");
        let app = &c[c.find("# app.localhost").unwrap()..];
        assert!(app.contains("file \"C:/www/app.localhost/public/index.php\"") && app.contains("watch \"C:/www/app.localhost/**/*.php\""), "{app}");
        assert_eq!(listen_ports(&c), [80, 8081]);
        assert_eq!(sites_config(&[]), SITES_HEADER);
    }

    #[test]
    fn caddy_errors_are_read_from_its_json_log() {
        assert_eq!(json_error(r#"{"level":"error","msg":"x","error":"adapting config: unknown directive: phpp"}"#).as_deref(), Some("adapting config: unknown directive: phpp"));
        assert_eq!(json_error("Error: plain").as_deref(), Some("Error: plain"));
        assert_eq!(json_error("  "), None);
        let log = concat!(
            r#"{"level":"info","msg":"using config from file"}"#, "\n",
            r#"{"level":"error","msg":"old run"}"#, "\n",
            r#"{"level":"info","msg":"using config from file"}"#, "\n",
            r#"{"level":"warn","msg":"worker script has failed on restart"}"#, "\n",
            r#"{"level":"error","msg":"loading initial config: x","error":"worker has not reached frankenphp_handle_request()"}"#, "\n",
        );
        assert_eq!(last_run_error(log).as_deref(), Some("worker has not reached frankenphp_handle_request()"));
        assert_eq!(last_run_error("{\"level\":\"info\",\"msg\":\"using config from file\"}\n{\"level\":\"info\",\"msg\":\"ok\"}\n"), None);
    }

    #[test]
    fn workers_stay_inside_the_site_folder() {
        let root = std::env::temp_dir().join(format!("essenv-worker-{}", std::process::id()));
        std::fs::create_dir_all(root.join("public")).unwrap();
        std::fs::write(root.join("public").join("index.php"), "<?php").unwrap();
        let r = root.to_string_lossy();
        assert_eq!(check_worker(&r, "public/index.php"), Ok(()));
        for bad in ["", "../x.php", r"C:\x.php", "public/index.html", "missing.php"] {
            assert!(check_worker(&r, bad).is_err(), "{bad:?} was accepted");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
