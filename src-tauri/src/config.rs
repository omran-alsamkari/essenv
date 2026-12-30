use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::paths;
use crate::runtime::Runtime;

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct Site {
    pub id: String,
    pub name: String,
    /// Local domain, e.g. `myapp.test`. Added to the hosts file when `hosts_entry` is set.
    pub domain: String,
    /// Project folder (document root for PHP, working directory for Node).
    pub root: String,
    pub runtime: Runtime,
    /// Specific runtime version; `None` means "use the default version".
    pub version: Option<String>,
    pub port: u16,
    /// PHP: optional router script (e.g. `server.php`).
    /// Node: a script file (`server.js`) or a shell command (`npm run dev`).
    pub entry: String,
    pub hosts_entry: bool,
    /// What else runs with it (a queue worker, Vite), started after the main process above.
    #[serde(default)]
    pub processes: Vec<Process>,
}

/// One more process of a project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Process {
    /// Unique in its project. Part of the id of its log (`Site::process_id`).
    pub name: String,
    /// Run by a shell in the project's folder.
    pub command: String,
    /// The language it needs; None: the project's, with the project's version.
    #[serde(default)]
    pub runtime: Option<Runtime>,
    /// The version of that other language; None: its default one.
    #[serde(default)]
    pub version: Option<String>,
    /// Given to it as PORT; None: it has none, or picks its own.
    #[serde(default)]
    pub port: Option<u16>,
    /// Start it again when it ends by itself (a queue worker does, from time to time).
    #[serde(default)]
    pub restart: bool,
}

/// At most this many more processes in a project, and characters in a name and a command (the
/// WebView is untrusted).
pub const MAX_PROCESSES: usize = 16;
const MAX_PROCESS_NAME: usize = 30;
const MAX_COMMAND: usize = 1000;

impl Process {
    /// What does not depend on other projects.
    pub fn check(&self) -> Result<(), String> {
        let name = &self.name;
        let fine = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | ':');
        if name.trim().is_empty() || name.trim() != name || name.chars().count() > MAX_PROCESS_NAME || !name.chars().all(fine) {
            return Err(format!("A process name is 1 to {MAX_PROCESS_NAME} letters, digits, spaces, - _ . or : (got \"{name}\")"));
        }
        if name.eq_ignore_ascii_case("main") {
            return Err("\"main\" is the project's own process: pick another name".into());
        }
        if self.command.trim().is_empty() {
            return Err(format!("The process {name} needs a command"));
        }
        if self.command.chars().count() > MAX_COMMAND || self.command.chars().any(char::is_control) {
            return Err(format!("The command of {name} must be one line of at most {MAX_COMMAND} characters"));
        }
        if let Some(rt) = self.runtime.filter(|rt| rt.is_server()) {
            return Err(format!("{} is a server, not a language: start it on its page, or in a group", rt.name()));
        }
        if let Some(v) = &self.version {
            crate::validate::version_of(self.runtime.unwrap_or(Runtime::Node), v)?;
        }
        if self.port == Some(0) {
            return Err(format!("The port of {name} is 1 to 65535"));
        }
        Ok(())
    }
}

impl Site {
    /// The id of a process's log and state: the project's own id is its main process.
    pub fn process_id(&self, name: &str) -> String {
        format!("{}/{name}", self.id)
    }

    /// The ports it listens on.
    pub fn ports(&self) -> Vec<u16> {
        std::iter::once(self.port).chain(self.processes.iter().filter_map(|p| p.port)).collect()
    }

    pub fn url(&self) -> String {
        let host = if self.hosts_entry && !self.domain.is_empty() {
            self.domain.as_str()
        } else {
            "127.0.0.1"
        };
        if self.port == 80 {
            format!("http://{host}")
        } else {
            format!("http://{host}:{}", self.port)
        }
    }
}

/// A site on one of Essenv's web servers (Nginx, Apache, ...), written into the server's included
/// sites file. PHP sites are served by a php-cgi pool of their PHP version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct ServerSite {
    pub id: String,
    /// The server's page id ("nginx").
    pub server: String,
    /// e.g. `myapp.localhost` (browsers resolve *.localhost themselves) or `myapp.test` with a hosts entry.
    pub domain: String,
    /// The folder served (document root).
    pub root: String,
    /// PHP version for `.php` files; None serves static files only.
    pub php: Option<String>,
    pub port: u16,
    pub hosts_entry: bool,
    /// FrankenPHP only: a worker script inside the folder (e.g. `public/index.php`), kept in memory
    /// between requests and reloaded when a .php file changes.
    #[serde(default)]
    pub worker: Option<String>,
}

/// A domain name: letters, digits, `-` and dots, no leading / trailing dot or dash.
pub fn valid_domain(d: &str) -> bool {
    !d.is_empty()
        && d.len() <= 253
        && d.split('.').all(|part| {
            !part.is_empty() && !part.starts_with('-') && !part.ends_with('-') && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct Config {
    pub default_php: Option<String>,
    pub default_node: Option<String>,
    #[serde(default)]
    pub default_java: Option<String>,
    #[serde(default)]
    pub default_python: Option<String>,
    #[serde(default)]
    pub default_kotlin: Option<String>,
    #[serde(default)]
    pub default_gradle: Option<String>,
    #[serde(default)]
    pub default_go: Option<String>,
    #[serde(default)]
    pub default_flutter: Option<String>,
    #[serde(default)]
    pub default_nginx: Option<String>,
    #[serde(default)]
    pub default_apache: Option<String>,
    #[serde(default)]
    pub default_frankenphp: Option<String>,
    #[serde(default)]
    pub default_mariadb: Option<String>,
    #[serde(default)]
    pub default_mysql: Option<String>,
    #[serde(default)]
    pub default_postgresql: Option<String>,
    #[serde(default)]
    pub default_mongodb: Option<String>,
    #[serde(default)]
    pub default_meilisearch: Option<String>,
    #[serde(default)]
    pub default_rustfs: Option<String>,
    #[serde(default)]
    pub default_minio: Option<String>,
    pub sites: Vec<Site>,
    #[serde(default)]
    pub server_sites: Vec<ServerSite>,
    /// Groups (Console): named stacks of servers, sites and projects.
    #[serde(default)]
    pub groups: Vec<crate::groups::Group>,
    /// The `essenv.json` each project was last saved to or set up from: project id -> `project_file::digest`.
    #[serde(default)]
    pub seen_files: std::collections::BTreeMap<String, String>,
    /// Section 16's single Startup group: read once into `groups`, then removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<crate::groups::Legacy>,
}

/// The config as last read or saved. config.json is read once, when Essenv starts.
static CURRENT: Mutex<Option<Config>> = Mutex::new(None);

/// config.json is there but could not be used: the next save keeps it under another name first.
static UNUSABLE: AtomicBool = AtomicBool::new(false);

/// Text of a file an editor may have saved as UTF-16 (with its byte order mark), else UTF-8.
fn decode(bytes: &[u8]) -> Option<String> {
    let utf16 = |unit: fn([u8; 2]) -> u16| String::from_utf16(&bytes[2..].chunks_exact(2).map(|c| unit([c[0], c[1]])).collect::<Vec<_>>()).ok();
    match bytes {
        [0xff, 0xfe, ..] => utf16(u16::from_le_bytes),
        [0xfe, 0xff, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8(bytes.to_vec()).ok(),
    }
}

impl Config {
    /// The config as last saved (config.json, read on the first call). A missing file gives the
    /// defaults. So does one that cannot be used, but then the first save keeps it as
    /// `config.json.broken-<unix time>`, so the user's sites are never silently wiped.
    pub fn load() -> Self {
        let mut current = CURRENT.lock().unwrap();
        current
            .get_or_insert_with(|| match Self::read(&paths::config_file()) {
                Ok(cfg) => cfg.unwrap_or_default(),
                Err(e) => {
                    tracing::error!("config.json cannot be used, starting with the defaults (the file is kept): {e:#}");
                    UNUSABLE.store(true, Ordering::SeqCst);
                    Self::default()
                }
            })
            .clone()
    }

    /// Read a config file (None: there is none).
    fn read(path: &Path) -> Result<Option<Self>> {
        let mut tries = 0;
        let bytes = loop {
            match fs::read(path) {
                Ok(b) => break b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                // An editor, a backup or an antivirus may hold it for a moment.
                Err(_) if tries < 10 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
            }
        };
        let text = decode(&bytes).context("it is not a text file")?;
        Self::parse(&text).map(Some).context("it is not a valid config")
    }

    /// The config in `text`, or None if it cannot be read. Editors (and PowerShell's Set-Content)
    /// may write a UTF-8 byte order mark.
    fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
    }

    pub fn save(&self) -> Result<()> {
        fs::create_dir_all(paths::data_dir())?;
        self.write(&paths::config_file(), UNUSABLE.load(Ordering::SeqCst))?;
        UNUSABLE.store(false, Ordering::SeqCst);
        *CURRENT.lock().unwrap() = Some(self.clone());
        Ok(())
    }

    /// Write a config file: a new file that then replaces the old one, so a crash in between never
    /// leaves half a config. `keep_old`: keep what is there as `config.json.broken-<unix time>`.
    fn write(&self, path: &Path, keep_old: bool) -> Result<()> {
        if keep_old && path.exists() {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let kept = path.with_extension(format!("json.broken-{stamp}"));
            fs::copy(path, &kept).with_context(|| format!("keeping the unreadable {} (nothing was saved)", path.display()))?;
            tracing::warn!("kept the unreadable config as {}", kept.display());
        }
        let tmp = path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut f = fs::File::create(&tmp).with_context(|| format!("writing {}", tmp.display()))?;
            f.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path).with_context(|| format!("saving {}", path.display()))
    }

    pub fn default_version(&self, rt: Runtime) -> Option<&String> {
        match rt {
            Runtime::Php => self.default_php.as_ref(),
            Runtime::Node => self.default_node.as_ref(),
            Runtime::Java => self.default_java.as_ref(),
            Runtime::Python => self.default_python.as_ref(),
            Runtime::Kotlin => self.default_kotlin.as_ref(),
            Runtime::Gradle => self.default_gradle.as_ref(),
            Runtime::Go => self.default_go.as_ref(),
            Runtime::Flutter => self.default_flutter.as_ref(),
            Runtime::Nginx => self.default_nginx.as_ref(),
            Runtime::Apache => self.default_apache.as_ref(),
            Runtime::FrankenPHP => self.default_frankenphp.as_ref(),
            Runtime::MariaDB => self.default_mariadb.as_ref(),
            Runtime::MySQL => self.default_mysql.as_ref(),
            Runtime::PostgreSQL => self.default_postgresql.as_ref(),
            Runtime::MongoDB => self.default_mongodb.as_ref(),
            Runtime::Meilisearch => self.default_meilisearch.as_ref(),
            Runtime::RustFS => self.default_rustfs.as_ref(),
            Runtime::MinIO => self.default_minio.as_ref(),
            // rustup keeps the default toolchain itself (`rustup default`); OpenLiteSpeed has one install.
            Runtime::Rust | Runtime::OpenLiteSpeed | Runtime::Redis | Runtime::Typesense => None,
        }
    }

    pub fn set_default_version(&mut self, rt: Runtime, v: Option<String>) {
        match rt {
            Runtime::Php => self.default_php = v,
            Runtime::Node => self.default_node = v,
            Runtime::Java => self.default_java = v,
            Runtime::Python => self.default_python = v,
            Runtime::Kotlin => self.default_kotlin = v,
            Runtime::Gradle => self.default_gradle = v,
            Runtime::Go => self.default_go = v,
            Runtime::Flutter => self.default_flutter = v,
            Runtime::Nginx => self.default_nginx = v,
            Runtime::Apache => self.default_apache = v,
            Runtime::FrankenPHP => self.default_frankenphp = v,
            Runtime::MariaDB => self.default_mariadb = v,
            Runtime::MySQL => self.default_mysql = v,
            Runtime::PostgreSQL => self.default_postgresql = v,
            Runtime::MongoDB => self.default_mongodb = v,
            Runtime::Meilisearch => self.default_meilisearch = v,
            Runtime::RustFS => self.default_rustfs = v,
            Runtime::MinIO => self.default_minio = v,
            Runtime::Rust | Runtime::OpenLiteSpeed | Runtime::Redis | Runtime::Typesense => {}
        }
    }

    /// Version a site will actually run with.
    pub fn resolve_version(&self, site: &Site) -> Option<String> {
        site.version
            .clone()
            .or_else(|| self.default_version(site.runtime).cloned())
    }

    /// The language and version a process of the project runs with.
    pub fn language_of(&self, site: &Site, process: &Process) -> (Runtime, Option<String>) {
        match process.runtime.filter(|rt| *rt != site.runtime) {
            Some(rt) => (rt, process.version.clone().or_else(|| self.default_version(rt).cloned())),
            None => (site.runtime, self.resolve_version(site)),
        }
    }

    /// Whether any process of the project runs with this language (and version, when one is given).
    pub fn uses(&self, site: &Site, rt: Runtime, version: Option<&str>) -> bool {
        std::iter::once((site.runtime, self.resolve_version(site)))
            .chain(site.processes.iter().map(|p| self.language_of(site, p)))
            .any(|(r, v)| r == rt && version.is_none_or(|wanted| v.as_deref() == Some(wanted)))
    }
}

impl Config {
    /// A blank site with a free port, used by the "New site" form.
    pub fn new_site(&self) -> Site {
        let used: std::collections::HashSet<u16> = self.sites.iter().flat_map(Site::ports).collect();
        let port = (8000..9000).find(|p| !used.contains(p)).unwrap_or(8000);
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
            .to_string();
        Site {
            id,
            name: String::new(),
            domain: String::new(),
            root: String::new(),
            runtime: Runtime::Php,
            version: None,
            port,
            entry: String::new(),
            hosts_entry: false,
            processes: Vec::new(),
        }
    }

    /// Check a web server site before it is saved (the PHP version being installed is checked by the
    /// command, which can see the disk).
    pub fn validate_server_site(&self, site: &ServerSite) -> Result<(), String> {
        if !valid_domain(&site.domain) {
            return Err("Enter a domain like myapp.localhost or myapp.test".into());
        }
        if site.domain.eq_ignore_ascii_case("localhost") {
            return Err("localhost is the server's own welcome page: use e.g. myapp.localhost".into());
        }
        let franken = site.server == crate::runtime::Runtime::FrankenPHP.slug();
        let own_php = crate::servers::server::runtime_of(&site.server).is_some_and(|rt| rt.own_php());
        match &site.php {
            // FrankenPHP and OpenLiteSpeed always run their own PHP.
            Some(v) if own_php => {
                if v != crate::servers::frankenphp::BUNDLED {
                    return Err(format!("{} sites use its own PHP", crate::servers::server::runtime_of(&site.server).map_or("", |rt| rt.name())));
                }
            }
            Some(v) => crate::validate::version(v)?,
            None => {}
        }
        if site.worker.is_some() && !(franken && site.php.is_some()) {
            return Err("Only FrankenPHP PHP sites have a worker".into());
        }
        if site.port == 0 {
            return Err("Enter a port".into());
        }
        if !std::path::Path::new(&site.root).is_dir() {
            return Err("The site folder does not exist".into());
        }
        if site.server == crate::runtime::Runtime::OpenLiteSpeed.slug() {
            crate::servers::openlitespeed::wsl_path(&site.root).map_err(|e| e.to_string())?;
        }
        if let Some(w) = &site.worker {
            crate::servers::frankenphp::check_worker(&site.root, w)?;
        }
        let clash = self.server_sites.iter().find(|s| {
            s.id != site.id && s.server == site.server && s.port == site.port && s.domain.eq_ignore_ascii_case(&site.domain)
        });
        if clash.is_some() {
            return Err(format!("{} on port {} is already a site", site.domain, site.port));
        }
        Ok(())
    }

    pub fn validate(&self, site: &Site) -> Result<(), String> {
        if let Some(v) = &site.version {
            crate::validate::version_of(site.runtime, v)?;
        }
        if site.runtime.is_server() {
            return Err(format!("{} is a web server: add sites on its Sites tab", site.runtime.name()));
        }
        if site.name.trim().is_empty() {
            return Err("Site name is required".into());
        }
        if !std::path::Path::new(&site.root).is_dir() {
            return Err("Project folder does not exist".into());
        }
        // PHP serves the folder, Flutter serves the web app on the port, Rust runs `cargo run`.
        let entry_optional = matches!(site.runtime, Runtime::Php | Runtime::Flutter | Runtime::Rust | Runtime::Go);
        if !entry_optional && site.entry.trim().is_empty() {
            return Err(format!("{} projects need a command to run", site.runtime.name()));
        }
        if site.hosts_entry {
            let d = site.domain.trim();
            if d.is_empty() || d.contains(char::is_whitespace) || d.contains('/') {
                return Err("Enter a valid domain like myapp.test".into());
            }
        }
        if site.processes.len() > MAX_PROCESSES {
            return Err(format!("At most {MAX_PROCESSES} more processes in a project"));
        }
        for (n, p) in site.processes.iter().enumerate() {
            p.check()?;
            if site.processes[..n].iter().any(|q| q.name.to_lowercase() == p.name.to_lowercase()) {
                return Err(format!("Two processes are named {}", p.name));
            }
        }
        let ports = site.ports();
        for (n, port) in ports.iter().enumerate() {
            if ports[..n].contains(port) {
                return Err(format!("Two processes of the project use port {port}"));
            }
            if let Some(other) = self.sites.iter().find(|s| s.id != site.id && s.ports().contains(port)) {
                return Err(format!("Port {port} is already used by site '{}'", other.name));
            }
        }
        Ok(())
    }

    /// Unique domains that should be in the hosts file.
    pub fn host_domains(&self) -> Vec<String> {
        let mut d: Vec<String> = self
            .sites
            .iter()
            .filter(|s| s.hosts_entry && !s.domain.trim().is_empty())
            .map(|s| s.domain.trim().to_string())
            .chain(self.server_sites.iter().filter(|s| s.hosts_entry).map(|s| s.domain.clone()))
            .collect();
        d.sort();
        d.dedup();
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unusable_config_is_kept_before_the_first_save() {
        let dir = std::env::temp_dir().join("essenv-config-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        assert!(Config::read(&path).unwrap().is_none(), "no file: the defaults, nothing to keep");

        let cfg = Config { default_node: Some("26.13.1".into()), ..Default::default() };
        cfg.write(&path, false).unwrap();
        assert_eq!(Config::read(&path).unwrap().unwrap().default_node, cfg.default_node);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temp file left, nothing kept");

        // Saved again as UTF-16 (PowerShell's > does that): still read.
        let text = fs::read_to_string(&path).unwrap();
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        fs::write(&path, utf16).unwrap();
        assert_eq!(Config::read(&path).unwrap().unwrap().default_node, cfg.default_node);

        // Broken: an error, and a save keeps the old file.
        fs::write(&path, "{\"sites\": [").unwrap();
        assert!(Config::read(&path).is_err());
        cfg.write(&path, true).unwrap();
        let kept: Vec<_> = fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".broken-")).collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(kept[0].path()).unwrap(), "{\"sites\": [");
        assert!(Config::read(&path).unwrap().is_some());

        // Held by another program: an error, not the defaults.
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
            assert!(Config::read(&path).is_err());
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A real folder for `root` (validation checks it exists).
    fn folder() -> String {
        std::env::temp_dir().to_string_lossy().into_owned()
    }

    fn site(id: &str, runtime: Runtime, port: u16, entry: &str) -> Site {
        Site {
            id: id.into(),
            name: format!("site {id}"),
            domain: String::new(),
            root: folder(),
            runtime,
            version: None,
            port,
            entry: entry.into(),
            hosts_entry: false,
            processes: Vec::new(),
        }
    }

    fn process(name: &str, command: &str) -> Process {
        Process { name: name.into(), command: command.into(), ..Default::default() }
    }

    #[test]
    fn a_project_saved_before_processes_has_none() {
        let old = r#"{"id":"a","name":"a","domain":"","root":"C:/x","runtime":"Node","version":null,"port":8000,"entry":"x.js","hosts_entry":false}"#;
        let mut s: Site = serde_json::from_str(old).unwrap();
        assert!(s.processes.is_empty());
        s.processes = vec![Process { runtime: Some(Runtime::Php), port: Some(5173), ..process("queue", "php artisan queue:work") }];
        let back: Site = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.processes, s.processes);
    }

    #[test]
    fn processes_are_checked() {
        let cfg = Config { sites: vec![Site { processes: vec![Process { port: Some(5173), ..process("vite", "npm run dev") }], ..site("other", Runtime::Node, 8000, "x.js") }], ..Default::default() };
        let with = |processes: Vec<Process>| cfg.validate(&Site { processes, ..site("a", Runtime::Node, 9000, "server.js") });
        with(vec![process("queue", "npm run queue"), Process { port: Some(5174), ..process("vite 2", "npm run dev") }]).unwrap();
        let refused = |processes: Vec<Process>, why: &str| {
            let e = with(processes).unwrap_err();
            assert!(e.contains(why), "expected {why:?}: {e}");
        };
        for name in ["", " x", "a/b", "a\\b", "a\nb", &"x".repeat(31)] {
            refused(vec![process(name, "run")], "A process name is");
        }
        refused(vec![process("Main", "run")], "the project's own process");
        refused(vec![process("q", "  ")], "needs a command");
        refused(vec![process("q", "a\nb")], "one line");
        refused(vec![process("q", "a"), process("Q", "b")], "Two processes are named Q");
        refused(vec![Process { runtime: Some(Runtime::Redis), ..process("q", "a") }], "is a server");
        refused(vec![Process { runtime: Some(Runtime::Php), version: Some("../x".into()), ..process("q", "a") }], "version");
        refused(vec![Process { port: Some(0), ..process("q", "a") }], "1 to 65535");
        refused(vec![Process { port: Some(9000), ..process("q", "a") }], "Two processes of the project use port 9000");
        refused(vec![Process { port: Some(5173), ..process("q", "a") }], "already used by site 'site other'");
        refused(vec![Process { port: Some(8000), ..process("q", "a") }], "already used by site 'site other'");
        refused((0..17).map(|n| process(&format!("p{n}"), "a")).collect(), "At most 16");
        // Another project's main port may not be a process's port either.
        assert!(cfg.validate(&site("b", Runtime::Node, 5173, "x.js")).unwrap_err().contains("already used"));
        assert!(!cfg.sites[0].ports().contains(&cfg.new_site().port));
    }

    #[test]
    fn a_process_runs_with_its_own_language_or_the_projects() {
        let cfg = Config { default_node: Some("26.13.1".into()), default_php: Some("8.5.1".into()), ..Default::default() };
        let vite = Process { runtime: Some(Runtime::Node), ..process("vite", "npm run dev") };
        let old_node = Process { version: Some("22.1.0".into()), ..vite.clone() };
        // The project's own language: always the project's version.
        let queue = Process { runtime: Some(Runtime::Php), version: Some("8.1.0".into()), ..process("queue", "php artisan queue:work") };
        let shop = Site { version: Some("8.4.2".into()), processes: vec![vite, old_node, queue], ..site("shop", Runtime::Php, 9000, "") };
        let of = |n: usize| cfg.language_of(&shop, &shop.processes[n]);
        assert_eq!(of(0), (Runtime::Node, Some("26.13.1".into())));
        assert_eq!(of(1), (Runtime::Node, Some("22.1.0".into())));
        assert_eq!(of(2), (Runtime::Php, Some("8.4.2".into())));
        for (rt, version, used) in [(Runtime::Php, "8.4.2", true), (Runtime::Php, "8.1.0", false), (Runtime::Node, "22.1.0", true), (Runtime::Node, "24.0.0", false), (Runtime::Go, "1.27.0", false)] {
            assert_eq!(cfg.uses(&shop, rt, Some(version)), used, "{rt:?} {version}");
        }
        assert!(cfg.uses(&shop, Runtime::Node, None) && !cfg.uses(&shop, Runtime::Go, None));
    }

    #[test]
    fn empty_command_only_for_php_flutter_rust_and_go() {
        let cfg = Config::default();
        for rt in Runtime::ALL.into_iter().filter(|rt| !rt.is_server()) {
            let optional = matches!(rt, Runtime::Php | Runtime::Flutter | Runtime::Rust | Runtime::Go);
            let result = cfg.validate(&site("a", rt, 9000, "  "));
            assert_eq!(result.is_ok(), optional, "{rt:?}: {result:?}");
            assert!(cfg.validate(&site("a", rt, 9000, "run")).is_ok(), "{rt:?} with a command");
        }
    }

    #[test]
    fn server_sites_need_a_domain_a_folder_and_a_free_name_on_their_port() {
        let mut cfg = Config::default();
        let mut s = crate::servers::sites::site("shop.localhost", Some("8.4.1"), 80);
        s.root = std::env::temp_dir().to_string_lossy().into_owned();
        assert_eq!(cfg.validate_server_site(&s), Ok(()));
        for bad in ["", "localhost", "my site.test", "-a.test", "a..test", "a/b"] {
            let t = ServerSite { domain: bad.into(), ..s.clone() };
            assert!(cfg.validate_server_site(&t).is_err(), "{bad:?} was accepted");
        }
        assert!(cfg.validate_server_site(&ServerSite { root: r"C:\no\such\folder".into(), ..s.clone() }).is_err());
        assert!(cfg.validate_server_site(&ServerSite { php: Some("8.4; rm".into()), ..s.clone() }).is_err());
        cfg.server_sites.push(s.clone());
        // The same site saved again is fine; another site with its name and port is not.
        assert_eq!(cfg.validate_server_site(&s), Ok(()));
        let twin = ServerSite { id: "other".into(), ..s.clone() };
        assert!(cfg.validate_server_site(&twin).unwrap_err().contains("already a site"));
        assert_eq!(cfg.validate_server_site(&ServerSite { port: 8080, ..twin.clone() }), Ok(()));
        assert_eq!(cfg.validate_server_site(&ServerSite { server: "apache".into(), ..twin }), Ok(()));
    }

    #[test]
    fn server_sites_with_hosts_entries_go_to_the_hosts_file() {
        let mut cfg = Config::default();
        let mut s = crate::servers::sites::site("shop.test", None, 80);
        cfg.server_sites.push(s.clone());
        assert!(cfg.host_domains().is_empty());
        s.hosts_entry = true;
        cfg.server_sites[0] = s;
        assert_eq!(cfg.host_domains(), ["shop.test"]);
    }

    #[test]
    fn old_config_files_load_without_server_sites() {
        let cfg = Config::parse(r#"{"default_php":null,"default_node":null,"sites":[]}"#).unwrap();
        assert!(cfg.server_sites.is_empty() && cfg.default_nginx.is_none());
    }

    #[test]
    fn web_servers_are_not_projects() {
        let err = Config::default().validate(&site("a", Runtime::Nginx, 9000, "run")).unwrap_err();
        assert!(err.contains("Sites tab"), "{err}");
    }

    #[test]
    fn needs_a_name_a_folder_and_a_good_version() {
        let cfg = Config::default();
        let mut s = site("a", Runtime::Node, 9000, "server.js");
        s.name = " ".into();
        assert!(cfg.validate(&s).unwrap_err().contains("name"));
        let mut s = site("a", Runtime::Node, 9000, "server.js");
        s.root = r"C:\does\not\exist\essenv".into();
        assert!(cfg.validate(&s).unwrap_err().contains("folder"));
        let mut s = site("a", Runtime::Node, 9000, "server.js");
        s.version = Some("22.1.0 & calc".into());
        assert!(cfg.validate(&s).is_err());
        s.version = Some("22.1.0".into());
        assert!(cfg.validate(&s).is_ok());
    }

    #[test]
    fn hosts_entry_needs_a_valid_domain() {
        let cfg = Config::default();
        let mut s = site("a", Runtime::Php, 9000, "");
        s.hosts_entry = true;
        for bad in ["", "my app.test", "a/b.test"] {
            s.domain = bad.into();
            assert!(cfg.validate(&s).is_err(), "{bad:?}");
        }
        s.domain = "myapp.test".into();
        assert!(cfg.validate(&s).is_ok());
        // Without a hosts entry the domain is not checked.
        s.hosts_entry = false;
        s.domain = "my app".into();
        assert!(cfg.validate(&s).is_ok());
    }

    #[test]
    fn a_port_belongs_to_one_project() {
        let mut cfg = Config::default();
        cfg.sites.push(site("a", Runtime::Php, 9000, ""));
        let err = cfg.validate(&site("b", Runtime::Node, 9000, "server.js")).unwrap_err();
        assert!(err.contains("9000") && err.contains("site a"), "{err}");
        // Saving the same project again is fine, and another port is free.
        assert!(cfg.validate(&site("a", Runtime::Php, 9000, "")).is_ok());
        assert!(cfg.validate(&site("b", Runtime::Node, 9001, "server.js")).is_ok());
    }

    #[test]
    fn new_projects_get_a_free_port() {
        let mut cfg = Config::default();
        let first = cfg.new_site();
        cfg.sites.push(Site { root: folder(), name: "x".into(), ..first.clone() });
        let second = cfg.new_site();
        assert_ne!(first.port, second.port);
        assert_ne!(first.id, second.id);
    }

    #[test]
    fn defaults_are_kept_per_runtime_and_used_by_projects() {
        let mut cfg = Config::default();
        for rt in Runtime::ALL {
            cfg.set_default_version(rt, Some(format!("1.{}", rt as u8)));
        }
        for rt in Runtime::ALL {
            let expected = (!matches!(rt, Runtime::Rust | Runtime::OpenLiteSpeed | Runtime::Redis | Runtime::Typesense)).then(|| format!("1.{}", rt as u8));
            assert_eq!(cfg.default_version(rt).cloned(), expected, "{rt:?}");
        }
        let mut s = site("a", Runtime::Node, 9000, "server.js");
        assert_eq!(cfg.resolve_version(&s), cfg.default_version(Runtime::Node).cloned());
        s.version = Some("20.0.0".into());
        assert_eq!(cfg.resolve_version(&s).as_deref(), Some("20.0.0"));
        cfg.set_default_version(Runtime::Node, None);
        assert_eq!(cfg.default_version(Runtime::Node), None);
    }

    #[test]
    fn hosts_file_domains_are_unique() {
        let mut cfg = Config::default();
        for (i, (d, on)) in [("b.test", true), ("a.test", true), ("b.test", true), ("c.test", false), (" ", true)].iter().enumerate() {
            let mut s = site(&i.to_string(), Runtime::Php, 9000 + i as u16, "");
            s.domain = d.to_string();
            s.hosts_entry = *on;
            cfg.sites.push(s);
        }
        assert_eq!(cfg.host_domains(), ["a.test", "b.test"]);
    }

    #[test]
    fn old_files_and_byte_order_marks_still_load() {
        // A config from before Java, Python, Kotlin, Gradle and Flutter existed.
        let old = r#"{"default_php":"8.3.1","default_node":null,"sites":[]}"#;
        let cfg = Config::parse(old).expect("old config");
        assert_eq!(cfg.default_php.as_deref(), Some("8.3.1"));
        assert_eq!(cfg.default_flutter, None);
        assert!(Config::parse(&format!("\u{feff}{old}")).is_some(), "BOM");
        // Round trip.
        let again = Config::parse(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(again.default_php, cfg.default_php);
        // Broken files are reported (load() then keeps a copy instead of overwriting it).
        assert!(Config::parse("{\"sites\": [").is_none());
    }
}
