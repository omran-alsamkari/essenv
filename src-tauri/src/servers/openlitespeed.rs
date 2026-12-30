//! OpenLiteSpeed: Linux only, so it runs in Essenv's own WSL distribution `Essenv-OpenLiteSpeed`,
//! made from Ubuntu's official WSL image with OpenLiteSpeed and lsphp from LiteSpeed's repository.
//! Removing it unregisters the distribution (everything inside goes with it); the user's other
//! distributions are never touched.
//!
//! Essenv reaches the distribution's files through `\\wsl$\Essenv-OpenLiteSpeed` (config, logs,
//! scripts) and runs commands in it as root. A running OpenLiteSpeed is a runner script inside the
//! distribution (started through `wsl.exe`, so it ends with Essenv's job): it starts `lswsctrl`,
//! prints `@essenv-stats` lines for the Stats tab, and exits when OpenLiteSpeed stops.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use super::ServerSpec;
use super::distro::Distro;
use crate::config::ServerSite;
use crate::runtime::Runtime;
use crate::tasks::TaskCtx;

pub const DISTRO: &str = "Essenv-OpenLiteSpeed";
const D: Distro = Distro::new(DISTRO);
const LSWS: &str = "/usr/local/lsws";
/// lsphp installed with OpenLiteSpeed (LiteSpeed's packages are per PHP line).
const LSPHP: &str = "84";
/// OpenLiteSpeed's WebAdmin console.
pub const WEBADMIN_PORT: u16 = 7080;

/// Essenv's folder for OpenLiteSpeed: the installed version, and the distribution's disk.
pub fn prefix() -> PathBuf {
    crate::paths::data_dir().join("servers").join("openlitespeed")
}

pub fn disk_dir() -> PathBuf {
    D.disk_dir()
}

fn version_file() -> PathBuf {
    prefix().join("version.txt")
}

/// A path inside the distribution, seen from Windows.
pub fn unc(linux: &str) -> PathBuf {
    D.unc(linux)
}

/// Whether the distribution exists (registry only: does not start it).
pub fn distro_exists() -> bool {
    D.exists()
}

/// The installed OpenLiteSpeed version, when its distribution exists.
pub fn installed_version() -> Option<String> {
    let v = fs::read_to_string(version_file()).ok()?.trim().to_string();
    (!v.is_empty() && distro_exists()).then_some(v)
}

pub fn config_path() -> PathBuf {
    unc(&format!("{LSWS}/conf/httpd_config.conf"))
}

pub fn logs() -> Vec<(String, PathBuf)> {
    let mut logs = vec![("error.log".into(), unc(&format!("{LSWS}/logs/error.log"))), ("access.log".into(), unc(&format!("{LSWS}/logs/access.log")))];
    // The stock Example vhost (the default site on 8088) keeps its own access log; Essenv's sites
    // use the server's.
    let example = unc(&format!("{LSWS}/Example/logs/access.log"));
    if example.exists() {
        logs.push(("Example access.log".into(), example));
    }
    logs
}

/// A command in the distribution, as root.
pub fn wsl_root(args: &[&str]) -> Command {
    D.root(args)
}

/// Write a script into the distribution and run it with sh, as root. Returns its output.
fn run_script(name: &str, script: &str) -> Result<String> {
    D.run_script(name, script)
}

/// Write a file inside the distribution (LF line endings, folders created).
fn write_linux(path: &str, text: &str) -> Result<()> {
    D.write(path, text)
}

// ------------------------------------------------------------------ install / remove

fn install_script() -> String {
    format!(
        r#"set -e -o pipefail
export DEBIAN_FRONTEND=noninteractive
echo "Updating Ubuntu's package lists..."
apt-get update -q
apt-get install -y -q --no-install-recommends wget ca-certificates gnupg procps iproute2
echo "Adding LiteSpeed's package repository..."
wget -q -O - https://repo.litespeed.sh | bash
apt-get update -q
echo "Installing OpenLiteSpeed and lsphp {LSPHP}..."
apt-get install -y -q openlitespeed lsphp{LSPHP} lsphp{LSPHP}-common lsphp{LSPHP}-mysql lsphp{LSPHP}-curl lsphp{LSPHP}-intl lsphp{LSPHP}-sqlite3 2>&1 | sed '/WebAdmin user\/password/d'
ln -sf {LSWS}/lsphp{LSPHP}/bin/lsphp {LSWS}/fcgi-bin/lsphp
{LSWS}/bin/lswsctrl stop >/dev/null 2>&1 || true
echo "OpenLiteSpeed $(cat {LSWS}/VERSION) installed."
"#
    )
}

/// Create the distribution and install OpenLiteSpeed in it. Undoes everything when it fails or is
/// cancelled. Returns the WebAdmin password (shown once).
pub fn install(ctx: &TaskCtx) -> Result<String> {
    D.create(ctx)?;
    let result = (|| -> Result<String> {
        write_linux("/root/.essenv/install.sh", &install_script())?;
        // bash, for pipefail (the package's own random password is filtered from the log: Essenv
        // sets another one right after).
        ctx.run(wsl_root(&["bash", "/root/.essenv/install.sh"]))?;
        ctx.check()?;
        let version = read_version()?;
        fs::create_dir_all(prefix())?;
        fs::write(version_file(), &version)?;
        let password = reset_password()?;
        tracing::info!("OpenLiteSpeed {version} installed in {DISTRO}");
        (ctx.log)(format!("OpenLiteSpeed {version} is installed in {DISTRO}."));
        Ok(password)
    })();
    if result.is_err() {
        (ctx.log)(format!("Removing the unfinished {DISTRO}..."));
        let _ = unregister();
    }
    result
}

fn read_version() -> Result<String> {
    let v = fs::read_to_string(unc(&format!("{LSWS}/VERSION"))).context("reading OpenLiteSpeed's VERSION")?;
    Ok(v.trim().to_string())
}

/// `apt-get upgrade` in the distribution (OpenLiteSpeed, lsphp and Ubuntu's own updates).
pub fn update(ctx: &TaskCtx) -> Result<()> {
    if !distro_exists() {
        bail!("OpenLiteSpeed is not installed");
    }
    write_linux(
        "/root/.essenv/update.sh",
        "set -e\nexport DEBIAN_FRONTEND=noninteractive\napt-get update -q\napt-get upgrade -y -q\n",
    )?;
    ctx.run(wsl_root(&["sh", "/root/.essenv/update.sh"]))?;
    let version = read_version()?;
    fs::write(version_file(), &version)?;
    (ctx.log)(format!("OpenLiteSpeed {version} is up to date."));
    tracing::info!("OpenLiteSpeed updated to {version}");
    Ok(())
}

/// Delete the distribution (and everything in it) and Essenv's folder for it.
pub fn unregister() -> Result<()> {
    D.unregister()?;
    let _ = fs::remove_dir_all(prefix());
    Ok(())
}

/// A new random WebAdmin password for user `admin`, set with OpenLiteSpeed's own htpasswd helper.
pub fn reset_password() -> Result<String> {
    let script = format!(
        r#"set -e
P=$(head -c 24 /dev/urandom | base64 | tr -d '/+=' | cut -c1-16)
H=$({LSWS}/admin/fcgi-bin/admin_php -q {LSWS}/admin/misc/htpasswd.php "$P")
echo "admin:$H" > {LSWS}/admin/conf/htpasswd
echo "$P"
"#
    );
    let out = run_script("admpass.sh", &script)?;
    let password = out.lines().last().unwrap_or("").trim().to_string();
    if password.len() < 12 {
        bail!("could not set the WebAdmin password");
    }
    tracing::info!("set a new OpenLiteSpeed WebAdmin password");
    Ok(password)
}

// ------------------------------------------------------------------ config and sites

/// Ports of the `listener` blocks (`address *:8088`), Essenv's own included.
pub fn listen_ports(text: &str) -> Vec<u16> {
    let mut ports: Vec<u16> = blocks(text)
        .into_iter()
        .filter(|b| b.kind == "listener")
        .filter_map(|b| b.body.lines().find_map(|l| l.trim().strip_prefix("address")).and_then(|a| a.trim().rsplit(':').next()?.trim().parse().ok()))
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// The ports of the user's own listeners (not Essenv's `essenv-*` ones).
fn user_listener_ports(text: &str) -> Vec<(String, u16)> {
    blocks(text)
        .into_iter()
        .filter(|b| b.kind == "listener" && !b.name.starts_with("essenv-"))
        .filter_map(|b| {
            let port = b.body.lines().find_map(|l| l.trim().strip_prefix("address")).and_then(|a| a.trim().rsplit(':').next()?.trim().parse().ok())?;
            Some((b.name.clone(), port))
        })
        .collect()
}

/// A top-level block: `kind name {` ... `}` and the lines it spans.
struct Block {
    kind: String,
    name: String,
    start: usize,
    end: usize,
    body: String,
}

fn blocks(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim();
        if l.ends_with('{') && !l.starts_with('#') {
            let head: Vec<&str> = l.trim_end_matches('{').split_whitespace().collect();
            let mut depth = 0i32;
            let start = i;
            loop {
                let t = lines[i].split('#').next().unwrap_or("");
                depth += t.matches('{').count() as i32 - t.matches('}').count() as i32;
                if depth <= 0 || i + 1 == lines.len() {
                    break;
                }
                i += 1;
            }
            out.push(Block {
                kind: head.first().unwrap_or(&"").to_string(),
                name: head.get(1).unwrap_or(&"").to_string(),
                start,
                end: i,
                body: lines[start..=i].join("\n"),
            });
        }
        i += 1;
    }
    out
}

/// Braces must pair up (OpenLiteSpeed has no config test of its own).
pub fn check_config(text: &str) -> Result<()> {
    let mut depth = 0i32;
    for (n, line) in text.lines().enumerate() {
        let t = line.split('#').next().unwrap_or("");
        depth += t.matches('{').count() as i32 - t.matches('}').count() as i32;
        if depth < 0 {
            bail!("line {}: a }} without its {{", n + 1);
        }
    }
    if depth != 0 {
        bail!("a {{ block is not closed with }}");
    }
    Ok(())
}

/// A Windows folder as WSL sees it: `C:\www\app` → `/mnt/c/www/app`.
pub fn wsl_path(windows: &str) -> Result<String> {
    let p = windows.trim().replace('\\', "/");
    let mut chars = p.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(d), Some(':'), Some('/') | None) if d.is_ascii_alphabetic() => {
            Ok(format!("/mnt/{}{}", d.to_ascii_lowercase(), p[2..].trim_end_matches('/')))
        }
        _ => bail!("OpenLiteSpeed serves folders on a drive (C:\\...), not {windows}"),
    }
}

/// A name for a site in OpenLiteSpeed's config.
fn vhost_name(site: &ServerSite) -> String {
    let id: String = site.id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    format!("essenv-{id}")
}

/// httpd_config.conf with Essenv's `essenv-*` virtual hosts and listeners replaced by these sites.
/// Only blocks named `essenv-*` are Essenv's (WebAdmin rewrites the file, comments do not survive).
pub fn with_sites(text: &str, sites: &[ServerSite]) -> Result<String> {
    for (name, port) in user_listener_ports(text) {
        if let Some(s) = sites.iter().find(|s| s.port == port) {
            bail!("Port {port} is the {name} listener's in httpd_config.conf: give {} another port", s.domain);
        }
    }
    let lines: Vec<&str> = text.lines().collect();
    let ours: Vec<(usize, usize)> = blocks(text)
        .into_iter()
        .filter(|b| (b.kind == "virtualhost" || b.kind == "listener") && b.name.starts_with("essenv-"))
        .map(|b| (b.start, b.end))
        .collect();
    let mut kept: Vec<&str> = lines.iter().enumerate().filter(|(i, _)| !ours.iter().any(|(s, e)| i >= s && i <= e)).map(|(_, l)| *l).collect();
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    let mut out = kept.join("\n");
    out.push('\n');
    for site in sites {
        out.push_str(&format!(
            "\nvirtualhost {} {{\n  vhRoot                  {}\n  configFile              $SERVER_ROOT/conf/vhosts/{}/vhconf.conf\n  allowSymbolLink         1\n  enableScript            {}\n  restrained              0\n}}\n",
            vhost_name(site),
            wsl_path(&site.root)?,
            vhost_name(site),
            u8::from(site.php.is_some()),
        ));
    }
    let mut ports: Vec<u16> = sites.iter().map(|s| s.port).collect();
    ports.sort_unstable();
    ports.dedup();
    for port in ports {
        out.push_str(&format!("\nlistener essenv-{port} {{\n  address                 *:{port}\n  secure                  0\n"));
        for site in sites.iter().filter(|s| s.port == port) {
            out.push_str(&format!("  map                     {} {}\n", vhost_name(site), site.domain));
        }
        out.push_str("}\n");
    }
    Ok(out)
}

/// A site's vhconf.conf: its folder, index files, .htaccess rewrites.
fn vhconf(site: &ServerSite) -> String {
    let index = if site.php.is_some() { "index.php, index.html" } else { "index.html" };
    format!(
        "# Written by Essenv from the Sites tab ({}). Changes here are replaced.\ndocRoot                   $VH_ROOT/\nenableGzip                1\n\nindex  {{\n  useServer               0\n  indexFiles              {index}\n}}\n\nrewrite  {{\n  enable                  1\n  autoLoadHtaccess        1\n}}\n",
        site.domain
    )
}

/// Write the sites into httpd_config.conf and their vhconf.conf files; old Essenv vhosts go.
pub fn write_sites(sites: &[ServerSite]) -> Result<()> {
    let path = config_path();
    let text = fs::read_to_string(&path).context("reading httpd_config.conf")?;
    let new = with_sites(&text, sites)?;
    let vhosts = unc(&format!("{LSWS}/conf/vhosts"));
    if let Ok(dirs) = fs::read_dir(&vhosts) {
        for d in dirs.flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            if name.starts_with("essenv-") && !sites.iter().any(|s| vhost_name(s) == name) {
                let _ = fs::remove_dir_all(d.path());
            }
        }
    }
    for site in sites {
        write_linux(&format!("{LSWS}/conf/vhosts/{}/vhconf.conf", vhost_name(site)), &vhconf(site))?;
    }
    if new != text.replace("\r\n", "\n") {
        fs::write(&path, new)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ running

const RUNNER: &str = r#"#!/bin/sh
# Written by Essenv on each start. Runs OpenLiteSpeed while Essenv keeps this script running and
# prints its stats once a second ("@essenv-stats <cpu ticks> <memory bytes> <processes> <ports>").
LSWS=/usr/local/lsws
trap '$LSWS/bin/lswsctrl stop >/dev/null 2>&1; exit 0' TERM INT HUP
$LSWS/bin/lswsctrl stop >/dev/null 2>&1
# WebAdmin is off until this file exists; it lists the allowed clients (Windows' localhost arrives
# as 127.0.0.1). Kept when it is there, so other clients can be added.
if [ ! -e $LSWS/admin/conf/enable_webadmin ]; then
  printf '# Written by Essenv: clients allowed to open WebAdmin\n127.0.0.1\n::1\n' > $LSWS/admin/conf/enable_webadmin
fi
$LSWS/bin/lswsctrl start || exit 1
sleep 1
while :; do
  pids=$(pgrep -f 'litespeed|lshttpd|lscgid|lsphp' | tr '\n' ' ')
  if [ -z "$pids" ]; then
    echo "OpenLiteSpeed stopped. The end of its error.log:" >&2
    tail -n 8 $LSWS/logs/error.log >&2
    exit 1
  fi
  cpu=0; rss=0; n=0
  for p in $pids; do
    s=$(sed 's/.*) //' /proc/$p/stat 2>/dev/null) || continue
    [ -n "$s" ] || continue
    set -- $s
    shift 11
    cpu=$((cpu + $1 + $2))
    set -- $(cat /proc/$p/statm 2>/dev/null) 0 0
    rss=$((rss + $2 * 4096))
    n=$((n + 1))
  done
  ports=$(ss -Hltnp 2>/dev/null | awk '/litespeed|lshttpd/ { k = split($4, a, ":"); print a[k] }' | sort -un | tr '\n' ',')
  echo "@essenv-stats $cpu $rss $n $ports"
  sleep 1
done
"#;

/// How to start OpenLiteSpeed with these sites.
pub fn spec(version: &str, sites: &[ServerSite]) -> Result<ServerSpec> {
    write_sites(sites)?;
    write_linux("/root/.essenv/run.sh", RUNNER)?;
    let text = fs::read_to_string(config_path()).unwrap_or_default();
    // Its listeners first (the page opens the first one), then WebAdmin.
    let mut ports = listen_ports(&text);
    if !ports.contains(&WEBADMIN_PORT) {
        ports.push(WEBADMIN_PORT);
    }
    let stop: super::StopCommand = Box::new(|_| Some(wsl_root(&[&format!("{LSWS}/bin/lswsctrl"), "stop"])));
    Ok(ServerSpec {
        id: Runtime::OpenLiteSpeed.slug().into(),
        version: version.into(),
        main: wsl_root(&["sh", "/root/.essenv/run.sh"]),
        helpers: Vec::new(),
        ports,
        stop: Some(stop),
        reported: true, log_file: None,
    })
}

/// The lsphp version inside (e.g. "8.4.16"), from its `php -v`.
pub fn php_version() -> Option<String> {
    let out = wsl_root(&[&format!("{LSWS}/lsphp{LSPHP}/bin/lsphp"), "-v"]).stdin(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1).map(str::to_string)
}

// ------------------------------------------------------------------ as a server

pub struct OpenLiteSpeed;

impl super::Server for OpenLiteSpeed {
    fn runtime(&self) -> Runtime {
        Runtime::OpenLiteSpeed
    }
    fn config_path(&self) -> PathBuf {
        config_path()
    }
    fn logs(&self) -> Vec<(String, PathBuf)> {
        logs()
    }
    fn prepare(&self, _version: Option<&str>) -> Result<()> {
        Ok(())
    }
    fn config_ports(&self) -> Vec<u16> {
        // Its own Default listener (8088) is the user's: Essenv's sites get their own listener.
        vec![80]
    }
    fn check_config(&self, _version: &str, text: &str) -> Result<()> {
        check_config(text)
    }
    fn spec(&self, version: &str, sites: &[crate::config::ServerSite]) -> Result<ServerSpec> {
        spec(version, sites)
    }
    fn exit_reason(&self) -> Vec<String> {
        Vec::new() // on the runner's output
    }
    fn wsl(&self) -> Option<super::Wsl> {
        Some(super::Wsl { distro: DISTRO, disk_dir, installed_version, port: None })
    }
    fn web(&self) -> Option<&dyn super::WebServer> {
        Some(self)
    }
}

impl super::WebServer for OpenLiteSpeed {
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

    const CONF: &str = "serverName\nuser nobody\n\nlistener Default{\n  address                  *:8088\n  secure                   0\n  map                      Example *\n}\n\nvirtualhost Example{\n  vhRoot                   Example/\n}\n";

    #[test]
    fn finds_the_listener_ports() {
        assert_eq!(listen_ports(CONF), [8088]);
        assert_eq!(listen_ports("listener a {\n address 0.0.0.0:80\n}\nlistener b {\n address [::]:8443\n}\n"), [80, 8443]);
    }

    #[test]
    fn windows_folders_become_mnt_paths() {
        assert_eq!(wsl_path(r"C:\www\My App\").unwrap(), "/mnt/c/www/My App");
        assert_eq!(wsl_path("D:/sites").unwrap(), "/mnt/d/sites");
        assert!(wsl_path(r"\\server\share").is_err());
        assert!(wsl_path("relative").is_err());
    }

    #[test]
    fn sites_become_essenv_vhosts_and_listeners() {
        let mut php = site("shop.localhost", Some("bundled"), 80);
        php.id = "1".into();
        let mut docs = site("docs.localhost", None, 80);
        docs.id = "2".into();
        let mut other = site("api.localhost", Some("bundled"), 8081);
        other.id = "3".into();
        let text = with_sites(CONF, &[php.clone(), docs.clone(), other]).unwrap();
        assert!(text.starts_with(CONF.trim_end()), "the user's config stays first");
        assert!(text.contains("virtualhost essenv-1 {\n  vhRoot                  /mnt/c/www/shop.localhost\n"), "{text}");
        assert!(text.contains("enableScript            1"));
        assert!(text.contains("virtualhost essenv-2 {") && text.contains("enableScript            0"));
        let l80 = &text[text.find("listener essenv-80 ").unwrap()..];
        assert!(l80.contains("address                 *:80\n") && l80.contains("map                     essenv-1 shop.localhost\n") && l80.contains("map                     essenv-2 docs.localhost\n"));
        assert!(text.contains("listener essenv-8081 {"));
        assert_eq!(listen_ports(&text), [80, 8081, 8088]);
        // Writing again replaces Essenv's blocks and keeps the user's (no duplicates).
        let again = with_sites(&text, &[docs]).unwrap();
        assert_eq!(again.matches("virtualhost essenv-").count(), 1);
        assert_eq!(again.matches("listener essenv-").count(), 1);
        assert!(again.contains("listener Default{") && again.contains("virtualhost Example{"));
        assert_eq!(with_sites(&again, &[]).unwrap(), CONF);
    }

    #[test]
    fn a_site_cannot_take_a_port_of_the_users_listener() {
        let err = with_sites(CONF, &[site("a.localhost", None, 8088)]).unwrap_err().to_string();
        assert!(err.contains("8088") && err.contains("Default"), "{err}");
    }

    #[test]
    fn unbalanced_braces_are_refused() {
        assert!(check_config(CONF).is_ok());
        assert!(check_config("listener a {\n address *:80\n").is_err());
        assert!(check_config("}\n").is_err());
        assert!(check_config("# {\nuser nobody\n").is_ok());
    }
}
