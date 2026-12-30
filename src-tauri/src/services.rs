//! Starting / stopping site processes and collecting their output.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::config::{Config, Process, Site};
use crate::paths;
use crate::proc;
use crate::runtime::{self, Runtime};

const MAX_LOG_LINES: usize = 2000;

type LogBuf = Arc<Mutex<VecDeque<String>>>;

/// Pushed to the UI so it doesn't have to poll.
#[derive(Debug, Clone)]
pub enum ServiceEvent {
    /// A process started or was stopped.
    Changed { id: String },
    /// A process ended (also right after a stop). Sent by its reader thread, with no lock held.
    Ended { id: String },
    /// A new line of output from a site.
    Log { id: String, line: String },
}

pub type Notify = Arc<dyn Fn(ServiceEvent) + Send + Sync>;

/// Log buffer for one site plus the notifier, cloned into reader threads.
#[derive(Clone)]
struct LogSink {
    id: String,
    buf: LogBuf,
    notify: Notify,
}

impl LogSink {
    fn push(&self, line: String) {
        push_line(&self.buf, line.clone());
        (self.notify)(ServiceEvent::Log { id: self.id.clone(), line });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Running,
    Exited(Option<i32>),
}

struct Proc {
    child: Option<Child>,
    exit: Option<Option<i32>>,
    /// When it was started: the last one is stopped first.
    since: Instant,
}

/// Whether `id` is the project `site` or one of its processes (`Site::process_id`).
fn belongs(id: &str, site: &str) -> bool {
    id.strip_prefix(site).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub struct ServiceManager {
    procs: HashMap<String, Proc>,
    logs: HashMap<String, LogBuf>,
    /// When each process that starts again ended lately.
    ends: HashMap<String, Vec<Instant>>,
    notify: Notify,
}

/// The pause before a process starts again.
pub const RESTART_PAUSE: Duration = Duration::from_secs(1);
/// So many ends within this time, and it stays down.
const MAX_ENDS: usize = 5;
const ENDS_WITHIN: Duration = Duration::from_secs(60);

/// Note an end; whether the process may start again.
fn may_start_again(ends: &mut Vec<Instant>, now: Instant) -> bool {
    ends.retain(|t| now.saturating_duration_since(*t) < ENDS_WITHIN);
    ends.push(now);
    ends.len() < MAX_ENDS
}

impl Default for ServiceManager {
    fn default() -> Self {
        Self::new(Arc::new(|_| {}))
    }
}

impl ServiceManager {
    pub fn new(notify: Notify) -> Self {
        Self { procs: HashMap::new(), logs: HashMap::new(), ends: HashMap::new(), notify }
    }

    fn sink(&mut self, id: &str) -> LogSink {
        LogSink {
            id: id.to_string(),
            buf: self.logs.entry(id.to_string()).or_default().clone(),
            notify: self.notify.clone(),
        }
    }

    fn changed(&self, id: &str) {
        (self.notify)(ServiceEvent::Changed { id: id.to_string() });
    }

    pub fn status(&mut self, id: &str) -> Status {
        let Some(p) = self.procs.get_mut(id) else {
            return Status::Stopped;
        };
        if let Some(code) = p.exit {
            return Status::Exited(code);
        }
        match p.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => Status::Running,
            Some(Ok(Some(st))) => {
                p.exit = Some(st.code());
                p.child = None;
                Status::Exited(st.code())
            }
            _ => Status::Stopped,
        }
    }

    /// The project's main process runs (or the process with this id).
    pub fn is_running(&mut self, id: &str) -> bool {
        self.status(id) == Status::Running
    }

    /// Any process of the project runs.
    pub fn is_active(&mut self, site: &str) -> bool {
        let ids: Vec<String> = self.procs.keys().filter(|id| belongs(id, site)).cloned().collect();
        ids.iter().any(|id| self.is_running(id))
    }

    pub fn logs(&self, id: &str) -> Vec<String> {
        self.logs
            .get(id)
            .map(|l| l.lock().unwrap().iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_logs(&self, id: &str) {
        if let Some(l) = self.logs.get(id) {
            l.lock().unwrap().clear();
        }
    }

    /// Start what does not run yet: the main process, then the others in their order. An error: the main
    /// process did not start, so nothing did. Else the others that did not start (`name: reason`).
    pub fn start(&mut self, site: &Site, cfg: &Config) -> Result<Vec<String>> {
        let main = self.is_running(&site.id);
        let waiting: Vec<&Process> = site.processes.iter().filter(|p| !self.is_running(&site.process_id(&p.name))).collect();
        if main && waiting.is_empty() {
            bail!("{} is already running", site.name);
        }
        if !main {
            self.start_main(site, cfg)?;
        }
        Ok(waiting.into_iter().filter_map(|p| self.start_process(site, p, cfg).err().map(|e| format!("{}: {e:#}", p.name))).collect())
    }

    /// Start only the main process.
    pub fn start_main(&mut self, site: &Site, cfg: &Config) -> Result<()> {
        if self.is_running(&site.id) {
            bail!("{} is already running", site.name);
        }
        let (version, exe) = installed(site.runtime, cfg.resolve_version(site))?;
        let root = root_of(site)?;
        // A Python project with a .venv runs inside it.
        let venv = (site.runtime == Runtime::Python).then(|| crate::python::venv_python(root)).flatten();
        let mut cmd = build_command(site, &venv.unwrap_or(exe), &version)?;
        let path = language(&mut cmd, site.runtime, &version, root, cfg)?;
        self.spawn(&site.id, &site.name, Some(site.port), root, cmd, path)
    }

    /// Start one of the other processes.
    pub fn start_process(&mut self, site: &Site, process: &Process, cfg: &Config) -> Result<()> {
        self.ends.remove(&site.process_id(&process.name));
        self.run_process(site, process, cfg)
    }

    /// `RESTART_PAUSE` after a process ended: start it again when its switch is on.
    pub fn start_again(&mut self, id: &str, cfg: &Config) {
        let Some((site, process)) = self.wants_again(id, cfg) else { return };
        if let Err(e) = self.run_process(site, process, cfg) {
            self.sink(id).push(format!("[not started again: {e:#}]"));
        }
    }

    /// The process to start again: its switch is on, it ended by itself (one that was stopped is gone
    /// from the list, one that was started meanwhile runs) and not too often.
    fn wants_again<'a>(&mut self, id: &str, cfg: &'a Config) -> Option<(&'a Site, &'a Process)> {
        let (site, process) = cfg.sites.iter().find_map(|s| s.processes.iter().find(|p| s.process_id(&p.name) == id).map(|p| (s, p)))?;
        let Status::Exited(code) = self.status(id) else { return None };
        if !process.restart {
            return None;
        }
        let again = may_start_again(self.ends.entry(id.to_string()).or_default(), Instant::now());
        let code = code.map_or("no exit code".to_string(), |c| format!("exit code {c}"));
        tracing::info!(site = %id, again, "project process ended by itself ({code})");
        self.sink(id).push(if again {
            format!("[ended ({code}), starting again]")
        } else {
            format!("[ended ({code}) {MAX_ENDS} times within a minute: not started again]")
        });
        again.then_some((site, process))
    }

    /// Its command in a shell, with its language first on PATH and the project's behind it.
    fn run_process(&mut self, site: &Site, process: &Process, cfg: &Config) -> Result<()> {
        let id = site.process_id(&process.name);
        if self.is_running(&id) {
            bail!("{} is already running", process.name);
        }
        let root = root_of(site)?;
        let (rt, picked) = cfg.language_of(site, process);
        let (version, _) = installed(rt, picked)?;
        let mut cmd = crate::cmdline::shell(process.command.trim());
        let mut path = Vec::new();
        if rt != site.runtime {
            // Only a help (`npm run dev` that calls php): the process also starts without it.
            if let Ok((version, _)) = installed(site.runtime, cfg.resolve_version(site)) {
                path = language(&mut cmd, site.runtime, &version, root, cfg).unwrap_or_default();
            }
        }
        // Second, so that its variables win.
        let mut first = language(&mut cmd, rt, &version, root, cfg)?;
        first.append(&mut path);
        self.spawn(&id, &format!("{} ({})", process.name, site.name), process.port, root, cmd, first)
    }

    fn spawn(&mut self, id: &str, name: &str, port: Option<u16>, root: &Path, mut cmd: Command, mut path: Vec<PathBuf>) -> Result<()> {
        if let Some(port) = port {
            // Fail early with a clear message instead of a cryptic process exit.
            TcpListener::bind(("127.0.0.1", port)).with_context(|| format!("port {port} is already in use"))?;
            cmd.env("PORT", port.to_string())
                .env("HOST", "127.0.0.1")
                // Spring Boot reads SERVER_PORT.
                .env("SERVER_PORT", port.to_string());
        }
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        cmd.env("PATH", std::env::join_paths(path)?)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let sink = self.sink(id);
        let shown: Vec<String> = std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        sink.push(format!("> {}", shown.join(" ")));

        let mut child = cmd.spawn().context("failed to start process")?;
        // Ends with Essenv even if Essenv is killed.
        crate::servers::job::projects().map(|j| j.add(&child));
        tracing::info!(site = %name, port, "project started: {}", shown.join(" "));
        if let Some(out) = child.stdout.take() {
            // stdout closing means the process exited: tell the UI.
            spawn_reader(out, sink.clone(), true);
        }
        if let Some(err) = child.stderr.take() {
            spawn_reader(err, sink.clone(), false);
        }
        self.procs.insert(id.to_string(), Proc { child: Some(child), exit: None, since: Instant::now() });
        self.changed(id);
        Ok(())
    }

    /// Stop the project: all its processes, the last started first.
    pub fn stop(&mut self, site: &str) {
        self.stop_where(|id| belongs(id, site));
        self.changed(site);
    }

    /// After a change of the project: stop the processes it no longer has.
    pub fn stop_removed(&mut self, site: &Site) {
        let kept: Vec<String> = std::iter::once(site.id.clone()).chain(site.processes.iter().map(|p| site.process_id(&p.name))).collect();
        self.stop_where(|id| belongs(id, &site.id) && !kept.iter().any(|k| k == id));
    }

    /// The last started first.
    fn stop_where(&mut self, wanted: impl Fn(&str) -> bool) {
        let mut ids: Vec<(Instant, String)> = self.procs.iter().filter(|(id, _)| wanted(id)).map(|(id, p)| (p.since, id.clone())).collect();
        ids.sort_by(|a, b| b.cmp(a));
        for (_, id) in ids {
            self.stop_one(&id);
        }
    }

    /// Stop one process (the project's own id: its main one).
    pub fn stop_one(&mut self, id: &str) {
        let Some(mut p) = self.procs.remove(id) else { return };
        tracing::info!(site = %id, "project stopped");
        if let Some(child) = p.child.as_mut() {
            // With all its children (needed for `cmd /C npm ...`).
            crate::servers::kill_tree(child);
        }
        self.sink(id).push("[stopped]".into());
        self.changed(id);
    }

    pub fn stop_all(&mut self) {
        self.stop_where(|_| true);
    }
}

impl Drop for ServiceManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// The version a process runs with and that language's program: installed, else the reason.
fn installed(rt: Runtime, version: Option<String>) -> Result<(String, PathBuf)> {
    if rt == Runtime::Rust {
        // No version means rustup's choice (rust-toolchain.toml, else the default toolchain).
        let version = version.unwrap_or_default();
        if !version.is_empty() && !runtime::exe_path(rt, &version).is_file() {
            bail!("Rust {version} is not installed (Rust → Versions)");
        }
        let cargo = crate::rust::cargo_bin().join("cargo.exe");
        if !cargo.is_file() {
            bail!("Rust is not installed");
        }
        return Ok((version, cargo));
    }
    let version = version.with_context(|| format!("no {} version selected: install one and set it as default, or pick one for this site", rt.name()))?;
    let exe = runtime::exe_path(rt, &version);
    if !exe.is_file() {
        bail!("{} {version} is not installed", rt.name());
    }
    Ok((version, exe))
}

fn root_of(site: &Site) -> Result<&Path> {
    let root = Path::new(&site.root);
    if !root.is_dir() {
        bail!("project folder does not exist: {}", site.root);
    }
    Ok(root)
}

/// What a command of this language needs: its variables are set on `cmd`, its folders for the front
/// of PATH are returned.
fn language(cmd: &mut Command, rt: Runtime, version: &str, root: &Path, cfg: &Config) -> Result<Vec<PathBuf>> {
    let bin = runtime::bin_dir(rt, version);
    let mut path = vec![bin.clone()];
    // JAVA_HOME: the picked JDK for Java; Kotlin and Gradle run on the default JDK.
    let mut java_home = None;
    match rt {
        Runtime::Python => {
            path.push(bin.join("Scripts")); // pip, flask, uvicorn, ...
            // Inside the project's .venv, when it has one: its python and Scripts come first.
            if let Some(scripts) = crate::python::venv_python(root).as_deref().and_then(Path::parent) {
                cmd.env("VIRTUAL_ENV", scripts.parent().unwrap_or(scripts));
                path.insert(0, scripts.to_path_buf());
            }
        }
        Runtime::Go => {
            path.push(crate::go::gobin(version)); // its `go install` tools (air, ...)
            crate::go::apply_vars(cmd, version);
        }
        Runtime::Rust => {
            cmd.env("RUSTUP_HOME", crate::rust::rustup_home()).env("CARGO_HOME", crate::rust::cargo_home());
            // A RUSTUP_TOOLCHAIN from Essenv's own environment must not override the project's.
            if version.is_empty() { cmd.env_remove("RUSTUP_TOOLCHAIN") } else { cmd.env("RUSTUP_TOOLCHAIN", version) };
        }
        Runtime::Flutter => {
            crate::flutter::environment(cmd, version);
            path.push(crate::pub_global::bin_dir(version));
        }
        Runtime::Java => java_home = Some(paths::install_dir(rt, version)),
        Runtime::Kotlin | Runtime::Gradle => {
            let jdk = cfg.default_version(Runtime::Java).filter(|v| runtime::exe_path(Runtime::Java, v).is_file());
            let Some(jdk) = jdk else {
                bail!("{} needs a JDK: install Java and set it as default (Java → Versions)", rt.name());
            };
            path.push(runtime::bin_dir(Runtime::Java, jdk));
            java_home = Some(paths::install_dir(Runtime::Java, jdk));
        }
        _ => {}
    }
    if let Some(home) = java_home {
        cmd.env("JAVA_HOME", home);
        // Essenv's process may predate a Gradle home move: gradlew gets the current one.
        cmd.env("GRADLE_USER_HOME", crate::gradle::user_home());
    }
    Ok(path)
}

/// A Gradle project's command line. The entry is the task(s) (`bootRun`, `run --args=x`), or a full
/// `gradle ...` / `gradlew ...` command. Tasks run with the project's wrapper when it has one (it pins
/// the project's own Gradle), otherwise with the selected Gradle version (on PATH for the process).
fn gradle_line(root: &Path, entry: &str) -> Result<String> {
    if entry.is_empty() {
        bail!("Gradle projects need a task: e.g. bootRun or run");
    }
    let first = entry.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if ["gradle", "gradle.bat", "gradlew", "gradlew.bat"].contains(&first.as_str()) {
        return Ok(entry.to_string());
    }
    let runner = if root.join("gradlew.bat").is_file() { "gradlew.bat" } else { "gradle" };
    Ok(format!("{runner} {entry}"))
}

/// A Go project's command line: `go run .` when empty.
fn go_line(entry: &str) -> String {
    if entry.is_empty() { "go run .".to_string() } else { entry.to_string() }
}

/// A Rust project's cargo arguments: the entry is a cargo command (`run`, `run --release`,
/// `watch -x run`, optionally starting with `cargo`), `+<toolchain>` first when one is picked.
fn cargo_args(entry: &str, toolchain: &str) -> Vec<String> {
    let mut words: Vec<&str> = entry.split_whitespace().collect();
    if words.first().is_some_and(|w| w.eq_ignore_ascii_case("cargo") || w.eq_ignore_ascii_case("cargo.exe")) {
        words.remove(0);
    }
    if words.is_empty() {
        words.push("run");
    }
    let pick = (!toolchain.is_empty() && !words[0].starts_with('+')).then(|| format!("+{toolchain}"));
    pick.into_iter().chain(words.into_iter().map(str::to_string)).collect()
}

fn build_command(site: &Site, exe: &Path, version: &str) -> Result<Command> {
    let entry = site.entry.trim();
    Ok(match site.runtime {
        Runtime::Rust => {
            let mut c = proc::command(exe);
            c.args(cargo_args(entry, version));
            c
        }
        Runtime::Php => {
            let mut c = proc::command(exe);
            c.arg("-S")
                .arg(format!("127.0.0.1:{}", site.port))
                .arg("-t")
                .arg(&site.root);
            if !entry.is_empty() {
                c.arg(entry); // router script
            }
            c
        }
        Runtime::Java => {
            if entry.is_empty() {
                bail!("Java projects need a command: a jar (app.jar) or e.g. mvnw spring-boot:run");
            }
            if entry.to_ascii_lowercase().ends_with(".jar") && !entry.contains(' ') {
                let mut c = proc::command(exe);
                c.arg("-jar").arg(entry);
                c
            } else {
                // mvnw / gradlew are .cmd scripts, so go through cmd.exe.
                crate::cmdline::shell(entry)
            }
        }
        Runtime::Kotlin => {
            if entry.is_empty() {
                bail!("Kotlin projects need a command: gradlew run, an app.jar, or a script.main.kts");
            }
            let lower = entry.to_ascii_lowercase();
            // kotlinc / java are .bat / on PATH (Kotlin bin + the default JDK), so go through cmd.exe.
            let line = if lower.ends_with(".kts") && !entry.contains(' ') {
                format!("kotlinc -script {entry}")
            } else if lower.ends_with(".jar") && !entry.contains(' ') {
                format!("java -jar {entry}")
            } else {
                entry.to_string()
            };
            crate::cmdline::shell(&line)
        }
        Runtime::Nginx | Runtime::Apache | Runtime::FrankenPHP | Runtime::OpenLiteSpeed => bail!("{} is a web server, not a project runtime", site.runtime.name()),
        Runtime::MariaDB | Runtime::MySQL | Runtime::PostgreSQL | Runtime::MongoDB => bail!("{} is a database server, not a project runtime", site.runtime.name()),
        Runtime::Redis => bail!("Redis is a cache server, not a project runtime"),
        Runtime::Typesense => bail!("Typesense is a search engine, not a project runtime"),
        Runtime::Meilisearch => bail!("Meilisearch is a search engine, not a project runtime"),
        Runtime::RustFS | Runtime::MinIO => bail!("{} is an object storage server, not a project runtime", site.runtime.name()),
        Runtime::Flutter => {
            let mut c = proc::command(exe);
            c.arg("--suppress-analytics").args(crate::flutter::project_args(entry, site.port));
            c
        }
        Runtime::Go => {
            // `go run .` by default; any other command (`go run ./cmd/api`, `air`) through cmd.exe,
            // with this version's go and gobin first on PATH (see `language`).
            crate::cmdline::shell(&go_line(entry))
        }
        Runtime::Gradle => {
            let line = gradle_line(Path::new(&site.root), entry)?;
            crate::cmdline::shell(&line)
        }
        Runtime::Python => {
            if entry.is_empty() {
                bail!("Python projects need a command: a script (app.py) or e.g. flask run");
            }
            if entry.to_ascii_lowercase().ends_with(".py") && !entry.contains(' ') {
                let mut c = proc::command(exe);
                c.arg(entry);
                c
            } else {
                // flask / uvicorn / manage.py runserver ... (Scripts\*.exe or python -m ...)
                crate::cmdline::shell(entry)
            }
        }
        Runtime::Node => {
            if entry.is_empty() {
                bail!("Node sites need an entry: a script (server.js) or a command (npm run dev)");
            }
            let is_script = [".js", ".mjs", ".cjs"]
                .iter()
                .any(|ext| entry.to_ascii_lowercase().ends_with(ext))
                && !entry.contains(' ');
            if is_script {
                let mut c = proc::command(exe);
                c.arg(entry);
                c
            } else {
                // npm/npx/etc. are .cmd shims, so go through cmd.exe.
                crate::cmdline::shell(entry)
            }
        }
    })
}

fn push_line(logs: &LogBuf, line: String) {
    let mut l = logs.lock().unwrap();
    l.push_back(line);
    while l.len() > MAX_LOG_LINES {
        l.pop_front();
    }
}

fn spawn_reader(stream: impl Read + Send + 'static, sink: LogSink, notify_exit: bool) {
    thread::spawn(move || {
        let reader = BufReader::new(stream);
        for line in reader.split(b'\n').map_while(Result::ok) {
            sink.push(String::from_utf8_lossy(&line).trim_end().to_string());
        }
        if notify_exit {
            // Give the OS a moment so try_wait() sees the exit code.
            thread::sleep(std::time::Duration::from_millis(100));
            (sink.notify)(ServiceEvent::Ended { id: sink.id.clone() });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_args_pick_the_toolchain() {
        assert_eq!(cargo_args("", ""), ["run"]);
        assert_eq!(cargo_args("run --release", ""), ["run", "--release"]);
        assert_eq!(cargo_args("cargo watch -x run", "1.99.1"), ["+1.99.1", "watch", "-x", "run"]);
        assert_eq!(cargo_args("+nightly run", "stable"), ["+nightly", "run"]);
    }

    #[test]
    #[ignore = "network, downloads PHP"]
    fn php_site_serves_and_stops() {
        let rt = Runtime::Php;
        let rv = runtime::fetch_remote(rt).unwrap().into_iter().nth(1).unwrap();
        let fresh = !runtime::exe_path(rt, &rv.version).exists();
        if fresh {
            runtime::install(rt, &rv, |_, _, _| {}, &|| false).unwrap();
        }
        let root = std::env::temp_dir().join("essenv-site-test");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("index.php"), "<?php echo 'hello ' . PHP_VERSION;").unwrap();
        let site = Site {
            id: "t".into(), name: "t".into(), domain: String::new(),
            root: root.to_string_lossy().into(), runtime: rt, version: Some(rv.version.clone()),
            port: 18765, entry: String::new(), hosts_entry: false, processes: Vec::new(),
        };
        let mut svc = ServiceManager::default();
        svc.start(&site, &Config::default()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert_eq!(svc.status("t"), Status::Running);
        let body = crate::runtime::local_http().build().unwrap().get("http://127.0.0.1:18765/").send().unwrap().text().unwrap();
        println!("body: {body}
logs: {:?}", svc.logs("t"));
        assert_eq!(body, format!("hello {}", rv.version));
        svc.stop("t");
        assert_eq!(svc.status("t"), Status::Stopped);
        assert!(std::net::TcpListener::bind(("127.0.0.1", 18765)).is_ok());
        if fresh {
            runtime::uninstall(rt, &rv.version).unwrap();
        }
    }
}

#[cfg(test)]
mod gradle_tests {
    use super::gradle_line;

    #[test]
    fn wrapper_first_then_gradle() {
        let dir = std::env::temp_dir().join("essenv-gradle-line-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(gradle_line(&dir, "bootRun").unwrap(), "gradle bootRun");
        assert_eq!(gradle_line(&dir, "gradlew.bat run --args=x").unwrap(), "gradlew.bat run --args=x");
        std::fs::write(dir.join("gradlew.bat"), "").unwrap();
        assert_eq!(gradle_line(&dir, "bootRun").unwrap(), "gradlew.bat bootRun");
        assert!(gradle_line(&dir, "").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;

    fn site(runtime: Runtime, entry: &str) -> Site {
        Site {
            id: "t".into(),
            name: "t".into(),
            domain: String::new(),
            root: std::env::temp_dir().to_string_lossy().into_owned(),
            runtime,
            version: None,
            port: 8123,
            entry: entry.into(),
            hosts_entry: false,
            processes: Vec::new(),
        }
    }

    /// Program and arguments as one line (raw arguments included).
    fn line(c: &Command) -> String {
        std::iter::once(c.get_program()).chain(c.get_args()).map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
    }

    fn env(c: &Command, name: &str) -> Option<String> {
        c.get_envs().find(|(k, _)| k.eq_ignore_ascii_case(name)).and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
    }

    fn build(rt: Runtime, entry: &str) -> Result<Command> {
        build_command(&site(rt, entry), Path::new("EXE"), "1.0.0")
    }

    /// The command with its language's variables, and its folders on PATH.
    fn with_language(rt: Runtime, entry: &str) -> (Command, Vec<PathBuf>) {
        let mut c = build(rt, entry).unwrap();
        let path = language(&mut c, rt, "1.0.0", &std::env::temp_dir(), &Config::default()).unwrap();
        (c, path)
    }

    #[test]
    fn a_project_owns_its_processes_and_no_others() {
        for (id, site, mine) in [("a", "a", true), ("a/queue", "a", true), ("ab", "a", false), ("ab/queue", "a", false), ("a", "a/queue", false)] {
            assert_eq!(belongs(id, site), mine, "{id} of {site}");
        }
    }

    /// Processes that need no installed language: started through `spawn`, as `start_process` does.
    #[test]
    fn processes_stop_together_one_alone_and_when_they_are_removed() {
        let root = std::env::temp_dir();
        let queue = |name: &str| Process { name: name.into(), command: "x".into(), ..Default::default() };
        let mut s = Site { processes: vec![queue("one"), queue("two")], ..site(Runtime::Node, "x.js") };
        let mut svc = ServiceManager::default();
        let run = |svc: &mut ServiceManager, id: &str| svc.spawn(id, id, None, &root, crate::cmdline::shell("ping -n 30 127.0.0.1 >NUL"), Vec::new()).unwrap();
        for id in ["t", "t/one", "t/two", "other"] {
            run(&mut svc, id);
        }
        svc.stop_one("t/one");
        assert_eq!((svc.status("t/one"), svc.status("t/two"), svc.status("t")), (Status::Stopped, Status::Running, Status::Running));
        // Without its main process it still counts as active.
        svc.stop_one("t");
        assert!(!svc.is_running("t") && svc.is_active("t"));
        run(&mut svc, "t");
        s.processes.pop();
        svc.stop_removed(&s);
        assert_eq!((svc.status("t/two"), svc.status("t")), (Status::Stopped, Status::Running));
        run(&mut svc, "t/one");
        svc.stop("t");
        assert!(!svc.is_active("t") && svc.is_running("other"));
        assert_eq!(svc.logs("t/one").last().map(String::as_str), Some("[stopped]"));
    }

    #[test]
    fn a_process_that_keeps_ending_stays_down() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut ends = Vec::new();
        let tries: Vec<bool> = (0..5).map(|n| may_start_again(&mut ends, at(n * 2))).collect();
        assert_eq!(tries, [true, true, true, true, false]);
        // One that ends now and then goes on for ever.
        let mut ends = Vec::new();
        assert!((0..50).all(|n| may_start_again(&mut ends, at(n * 20))));
        assert!(ends.len() <= 4);
    }

    #[test]
    fn only_a_process_with_the_switch_that_ended_by_itself_starts_again() {
        let root = std::env::temp_dir();
        let process = |name: &str, restart: bool| Process { name: name.into(), command: "x".into(), restart, ..Default::default() };
        let cfg = Config { sites: vec![Site { processes: vec![process("worker", true), process("vite", false)], ..site(Runtime::Node, "x.js") }], ..Default::default() };
        let (tx, ended) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let mut svc = ServiceManager::new(Arc::new(move |e| {
            if let ServiceEvent::Ended { id } = e {
                let _ = tx.lock().unwrap().send(id);
            }
        }));
        let run = |svc: &mut ServiceManager, id: &str, line: &str| svc.spawn(id, id, None, &root, crate::cmdline::shell(line), Vec::new()).unwrap();
        for id in ["t/worker", "t/vite", "t"] {
            run(&mut svc, id, "exit 7");
            assert_eq!(ended.recv_timeout(Duration::from_secs(10)).unwrap(), id);
            assert_eq!(svc.wants_again(id, &cfg).map(|(_, p)| p.name.as_str()), (id == "t/worker").then_some("worker"), "{id}");
        }
        assert_eq!(svc.logs("t/worker").last().map(String::as_str), Some("[ended (exit code 7), starting again]"));
        // Stopped by the user, or running already.
        run(&mut svc, "t/worker", "ping -n 30 127.0.0.1 >NUL");
        assert!(svc.wants_again("t/worker", &cfg).is_none());
        svc.stop("t");
        assert_eq!(ended.recv_timeout(Duration::from_secs(10)).unwrap(), "t/worker");
        assert!(svc.wants_again("t/worker", &cfg).is_none());
        assert!(svc.wants_again("t/gone", &cfg).is_none());
    }

    #[test]
    fn a_process_that_ends_shows_its_exit_code_and_a_taken_port_is_refused() {
        let root = std::env::temp_dir();
        let mut svc = ServiceManager::default();
        svc.spawn("t/one", "one", None, &root, crate::cmdline::shell("echo out& echo %PORT%%SERVER_PORT%& exit 3"), Vec::new()).unwrap();
        let start = Instant::now();
        while svc.status("t/one") == Status::Running {
            assert!(start.elapsed().as_secs() < 10);
            thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(svc.status("t/one"), Status::Exited(Some(3)));
        let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let e = svc.spawn("t/two", "two", Some(port), &root, crate::cmdline::shell("echo no"), Vec::new()).unwrap_err();
        assert!(e.to_string().contains(&format!("port {port} is already in use")), "{e}");
        assert_eq!(svc.status("t/two"), Status::Stopped);
    }

    #[test]
    fn an_empty_command_works_exactly_where_the_form_allows_it() {
        let cfg = Config::default();
        for rt in Runtime::ALL {
            let s = site(rt, "");
            assert_eq!(
                cfg.validate(&s).is_ok(),
                build(rt, "").is_ok(),
                "{rt:?}: validation and the start command disagree about an empty command"
            );
        }
    }

    #[test]
    fn php_serves_the_folder_with_an_optional_router() {
        let root = std::env::temp_dir().to_string_lossy().into_owned();
        assert_eq!(line(&build(Runtime::Php, "").unwrap()), format!("EXE -S 127.0.0.1:8123 -t {root}"));
        assert_eq!(line(&build(Runtime::Php, "server.php").unwrap()), format!("EXE -S 127.0.0.1:8123 -t {root} server.php"));
    }

    #[test]
    fn scripts_run_directly_and_commands_through_cmd() {
        assert_eq!(line(&build(Runtime::Node, "server.mjs").unwrap()), "EXE server.mjs");
        assert_eq!(line(&build(Runtime::Node, "npm run dev").unwrap()), r#"cmd /S /C "npm run dev""#);
        assert_eq!(line(&build(Runtime::Python, "app.py").unwrap()), "EXE app.py");
        assert_eq!(line(&build(Runtime::Python, "flask run").unwrap()), r#"cmd /S /C "flask run""#);
        assert_eq!(line(&build(Runtime::Java, "app.jar").unwrap()), "EXE -jar app.jar");
        assert_eq!(line(&build(Runtime::Java, "mvnw spring-boot:run").unwrap()), r#"cmd /S /C "mvnw spring-boot:run""#);
        assert_eq!(line(&build(Runtime::Kotlin, "build.main.kts").unwrap()), r#"cmd /S /C "kotlinc -script build.main.kts""#);
        assert_eq!(line(&build(Runtime::Kotlin, "app.jar").unwrap()), r#"cmd /S /C "java -jar app.jar""#);
        assert_eq!(line(&build(Runtime::Kotlin, "gradlew run").unwrap()), r#"cmd /S /C "gradlew run""#);
    }

    #[test]
    fn go_runs_go_run_by_default_with_essenvs_go_variables() {
        let (c, path) = with_language(Runtime::Go, "");
        assert_eq!(path, [runtime::bin_dir(Runtime::Go, "1.0.0"), crate::go::gobin("1.0.0")]);
        assert_eq!(line(&c), r#"cmd /S /C "go run .""#);
        assert_eq!(line(&build(Runtime::Go, "air").unwrap()), r#"cmd /S /C "air""#);
        assert_eq!(env(&c, "GOBIN"), Some(crate::go::gobin("1.0.0").to_string_lossy().into_owned()));
        assert!(env(&c, "GOPATH").is_some() && env(&c, "GOCACHE").is_some() && env(&c, "GOTOOLCHAIN").is_some());
        // A GOROOT from Essenv's own environment must not point go at another install.
        assert!(c.get_envs().any(|(k, v)| k == "GOROOT" && v.is_none()));
    }

    #[test]
    fn rust_runs_cargo_with_the_projects_toolchain_and_essenvs_homes() {
        let (c, _) = with_language(Runtime::Rust, "");
        assert_eq!(line(&c), "EXE +1.0.0 run");
        assert_eq!(env(&c, "RUSTUP_HOME"), Some(crate::rust::rustup_home().to_string_lossy().into_owned()));
        assert_eq!(env(&c, "CARGO_HOME"), Some(crate::rust::cargo_home().to_string_lossy().into_owned()));
        // A RUSTUP_TOOLCHAIN from Essenv's own environment must not override the project's.
        assert_eq!(env(&c, "RUSTUP_TOOLCHAIN").as_deref(), Some("1.0.0"));
        let mut c = build(Runtime::Rust, "").unwrap();
        language(&mut c, Runtime::Rust, "", &std::env::temp_dir(), &Config::default()).unwrap();
        assert!(c.get_envs().any(|(k, v)| k == "RUSTUP_TOOLCHAIN" && v.is_none()));
    }

    #[test]
    fn flutter_serves_the_web_app_on_the_projects_port_with_its_own_tools() {
        let (c, path) = with_language(Runtime::Flutter, "");
        assert_eq!(line(&c), "EXE --suppress-analytics run -d web-server --web-hostname 127.0.0.1 --web-port 8123");
        assert_eq!(line(&build(Runtime::Flutter, "flutter run -d windows").unwrap()), "EXE --suppress-analytics run -d windows");
        assert_eq!(env(&c, "PUB_CACHE"), Some(crate::pub_global::cache("1.0.0").to_string_lossy().into_owned()));
        assert_eq!(env(&c, "GRADLE_USER_HOME"), Some(crate::gradle::user_home().to_string_lossy().into_owned()));
        // This version's flutter and dart come before any other Flutter on PATH.
        assert_eq!(path, [runtime::bin_dir(Runtime::Flutter, "1.0.0"), crate::pub_global::bin_dir("1.0.0")]);
    }
}
