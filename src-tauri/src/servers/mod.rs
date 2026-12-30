//! Background servers (web servers now, databases later): start, stop and watch them.
//!
//! A server is a main process plus optional helpers it needs (the php-cgi pools of a web server).
//! Starting checks its ports first and says who has a busy one; stopping ends every process of the
//! tree. Each running server is measured by `stats` for the Stats tab. The concrete servers (Nginx,
//! Apache, ...) build the commands (`server::Server`); this module only runs them.

pub mod apache;
pub mod database;
pub mod db;
pub mod distro;
pub mod frankenphp;
pub mod job;
pub mod meilisearch;
pub mod meilisearch_api;
pub mod objstore;
pub mod s3;
pub mod compass;
pub mod mongo;
pub mod mysqld;
pub mod pgadmin;
pub mod phpmyadmin;
pub mod postgres;
pub mod nginx;
pub mod openlitespeed;
pub mod ports;
pub mod proclist;
pub mod redis;
pub mod redis_keys;
pub mod typesense;
pub mod typesense_api;
pub mod resp;
pub mod server;
pub mod sites;
pub mod stats;

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

pub use server::{RunningServer, Server, WebServer, Wsl};
use stats::{Source, Stats};

use crate::proc;

const OUTPUT_LINES: usize = 200;

/// (id, data folder) of each server that is installed or has data: what the disk sampler measures.
/// One inside WSL only while its distribution runs. `version`: what each server uses now.
pub fn data_folders(version: impl Fn(crate::runtime::Runtime) -> Option<String>) -> Vec<(String, std::path::PathBuf)> {
    server::all()
        .filter_map(|s| Some((s, server::readable_data_dir(s, version(s.runtime()).as_deref())?)))
        .filter(|(s, dir)| s.wsl().is_some() || !crate::runtime::installed_versions(s.runtime()).is_empty() || dir.exists())
        .map(|(s, dir)| (s.runtime().slug().to_string(), dir))
        .collect()
}

/// The last `max` lines of a log file (reads only its end, logs can be large).
pub fn tail(path: &std::path::Path, max: usize) -> Vec<String> {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(256 * 1024);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // cut in the middle of a line
    }
    let from = lines.len().saturating_sub(max);
    lines[from..].iter().map(|l| l.to_string()).collect()
}

/// What a concrete server hands over to be started.
pub struct ServerSpec {
    /// e.g. "nginx".
    pub id: String,
    /// Shown in the header ("1.30.8").
    pub version: String,
    /// The server itself. Its stdout / stderr are kept (start-up errors show there).
    pub main: Command,
    /// Started before the main process and stopped with it (php-cgi pools).
    pub helpers: Vec<Command>,
    /// Ports it will listen on; each must be free.
    pub ports: Vec<u16>,
    /// Run before the processes are killed, to stop the server cleanly (OpenLiteSpeed in WSL, the
    /// databases). Built when Stop is pressed, so it uses what is current then (a new password).
    pub stop: Option<StopCommand>,
    /// The main process reports the server's stats itself in `@essenv-stats` lines (a server inside
    /// WSL, whose Linux processes Windows cannot measure); else its Windows process tree is measured.
    pub reported: bool,
    /// Append the main process's output to this file (a server that only logs to its console:
    /// Meilisearch). Its lines still show in the status output.
    pub log_file: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ServerState {
    Starting,
    Running,
    Stopping,
    Stopped,
    /// It ended by itself (crashed, or a bad config); `exit_code` and `output` say why.
    Exited,
}

impl ServerState {
    /// Running, or on its way there or back: its files and version are in use.
    pub fn is_active(self) -> bool {
        matches!(self, ServerState::Starting | ServerState::Running | ServerState::Stopping)
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ServerStatus {
    pub id: String,
    pub state: ServerState,
    pub version: Option<String>,
    pub exit_code: Option<i32>,
    pub ports: Vec<u16>,
    /// Last lines the server printed.
    pub output: Vec<String>,
}

type Output = Arc<Mutex<VecDeque<String>>>;

struct Running {
    main: Child,
    since: std::time::Instant,
    helpers: Vec<Child>,
    /// What it was started with.
    on: RunningServer,
    /// In a version a group pinned: Restart keeps that version.
    pinned: bool,
    output: Output,
    stop: Option<StopCommand>,
    /// After its stop command, wait for the main process to end by itself (a database finishing its
    /// writes). Not for a server in WSL: its runner only notices later, and Linux ends it anyway.
    wait_exit: bool,
}

/// A server may take this long after its start to listen on its ports (a database that recovers).
const SLOW_START: Duration = Duration::from_secs(60);
/// How long the start of another server with the same port waits for that.
const LISTEN_WAIT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 15 });

/// Builds a server's own stop command for what runs (None: it cannot be built now, e.g. the version
/// is gone).
pub type StopCommand = Box<dyn Fn(&RunningServer) -> Option<Command> + Send>;

/// Told the id of a server whose state changed (started, stopped, exited).
pub type OnChange = Arc<dyn Fn(&str) + Send + Sync>;

/// What is being done to a server right now. Another start or stop of the same server waits for it;
/// everything else goes on.
struct Busy {
    /// Starting or Stopping.
    state: ServerState,
    /// The version being stopped, or the one being started.
    version: Option<String>,
    /// The ports it still has (Stopping) or is going to listen on (Starting): no other start may take
    /// them meanwhile.
    ports: Vec<u16>,
    /// It is stopped only to start again: it keeps its ports.
    restart: bool,
}

/// What a server's turn is for.
enum Turn<'a> {
    Start(&'a str),
    Restart(&'a str),
    Stop,
}

#[derive(Default)]
struct State {
    running: HashMap<String, Running>,
    busy: HashMap<String, Busy>,
}

impl State {
    /// The main process: Running, Exited (it ended by itself) or Stopped (there is none).
    fn process(&mut self, id: &str) -> ServerState {
        match self.running.get_mut(id) {
            None => ServerState::Stopped,
            Some(r) => match r.main.try_wait() {
                Ok(None) => ServerState::Running,
                _ => ServerState::Exited,
            },
        }
    }

    /// Up, and nobody is starting or stopping it.
    fn is_up(&mut self, id: &str) -> bool {
        !self.busy.contains_key(id) && self.process(id) == ServerState::Running
    }

    fn ids(&self) -> BTreeSet<String> {
        self.running.keys().chain(self.busy.keys()).cloned().collect()
    }
}

/// Every server Essenv runs. The state is locked for moments only: a start or stop (which can take a
/// minute) marks its server as busy instead, so the status of every server can always be read and
/// other servers start and stop meanwhile.
///
/// A start may lock the config (to read the sites): never start, stop or wait for a server while
/// holding `cfg` or `svc`.
pub struct Servers {
    state: Mutex<State>,
    /// Told when a server is no longer busy.
    idle: Condvar,
    closing: AtomicBool,
    pub stats: Stats,
    on_change: OnChange,
}

/// One start, stop or restart of a server, until it is dropped.
struct Operation<'a> {
    servers: &'a Servers,
    id: String,
    /// It runs: stop it first.
    up: bool,
}

impl Operation<'_> {
    /// A restart has stopped the server and starts `version` now.
    fn starting(&self, version: &str) {
        if let Some(b) = self.servers.state.lock().unwrap().busy.get_mut(&self.id) {
            b.state = ServerState::Starting;
            b.version = Some(version.to_string());
        }
        (self.servers.on_change)(&self.id);
    }
}

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        // Also after a panic in the work: the server must not stay busy for ever.
        self.servers.state.lock().unwrap_or_else(|e| e.into_inner()).busy.remove(&self.id);
        self.servers.idle.notify_all();
        (self.servers.on_change)(&self.id);
    }
}

impl Servers {
    pub fn new(stats: Stats, on_change: OnChange) -> Self {
        Self { state: Mutex::default(), idle: Condvar::new(), closing: AtomicBool::new(false), stats, on_change }
    }

    /// Wait for the server's turn, then mark it as busy: Stopping when it runs (a restart stops it
    /// first), with the version and ports it has until then. A start of a running server is refused.
    fn begin(&self, id: &str, turn: Turn) -> Result<Operation<'_>> {
        let mut st = self.wait_idle(id);
        let on = if st.is_up(id) { st.running.get(id).map(|r| r.on.clone()) } else { None };
        let busy = match (&on, turn) {
            (Some(_), Turn::Start(_)) => bail!("{id} is already running"),
            (Some(on), turn) => Busy { state: ServerState::Stopping, version: Some(on.version().into()), ports: on.ports().to_vec(), restart: matches!(turn, Turn::Restart(_)) },
            (None, Turn::Start(v) | Turn::Restart(v)) => Busy { state: ServerState::Starting, version: Some(v.into()), ports: Vec::new(), restart: false },
            (None, Turn::Stop) => Busy { state: ServerState::Stopping, version: None, ports: Vec::new(), restart: false },
        };
        st.busy.insert(id.to_string(), busy);
        drop(st);
        (self.on_change)(id);
        Ok(Operation { servers: self, id: id.to_string(), up: on.is_some() })
    }

    /// Start `id`, or stop it and start it again (`restart`). `build` makes the command: it runs
    /// when the server is stopped (it writes the sites file, makes a data folder, ...). `pinned`: a
    /// group asked for this version, so Restart keeps it.
    pub fn launch(&self, id: &str, version: &str, restart: bool, pinned: bool, build: impl FnOnce() -> Result<ServerSpec>) -> Result<RunningServer> {
        let op = self.begin(id, if restart { Turn::Restart(version) } else { Turn::Start(version) })?;
        if op.up {
            self.end(id);
            op.starting(version);
        }
        // A tool of a server (`phpmyadmin@mariadb`) runs only while the server does. Looked at after
        // `begin`: a stop of the server from now on finds this start and waits to stop the tool.
        if let Some((_, server)) = id.split_once('@') {
            if !self.state.lock().unwrap().is_up(server) {
                bail!("{server} is not running: start it first");
            }
        }
        self.check_closing()?;
        self.run(build()?, pinned)
    }

    fn check_closing(&self) -> Result<()> {
        if self.closing.load(Ordering::Relaxed) {
            bail!("Essenv is closing");
        }
        Ok(())
    }

    /// Who has `port`, in words: one of our servers by name, else the process and its PID.
    fn port_taken(&self, port: u16) -> Option<String> {
        let owner = ports::owner(port)?;
        let running: Vec<String> = self.state.lock().unwrap().running.keys().cloned().collect();
        let ours = running.into_iter().find(|id| self.stats.snapshot(id).pids.contains(&owner.pid));
        Some(match ours {
            Some(id) => format!("Port {port} is used by {id} (started by Essenv): stop it first, or give this server another port"),
            None if owner.process.is_empty() => format!("Port {port} is used by Windows (PID {}): give this server another port", owner.pid),
            None => format!("Port {port} is used by {} (PID {}): stop it, or give this server another port", owner.process, owner.pid),
        })
    }

    /// Another server that started a moment ago has this port, but does not listen on it yet: taking
    /// the port now would make that one fail.
    fn about_to_listen(&self, id: &str, port: u16) -> Option<String> {
        if ports::owner(port).is_some() {
            return None;
        }
        let mut st = self.state.lock().unwrap();
        let new = |r: &Running| r.since.elapsed() < SLOW_START && r.on.ports().contains(&port);
        let others: Vec<String> = st.running.iter().filter(|(other, r)| *other != id && new(r)).map(|(other, _)| other.clone()).collect();
        others.into_iter().find(|other| st.process(other) == ServerState::Running)
    }

    /// Take the ports of a starting server. Another server that is starting too may be about to
    /// listen on one of them, which Windows does not know yet: refused. One that is stopping gives
    /// its port back in a moment (MariaDB, then MySQL): wait for it. True when it waited.
    fn claim(&self, id: &str, ports: &[u16]) -> Result<bool> {
        let mut st = self.state.lock().unwrap();
        let mut waited = false;
        loop {
            let holder = st.busy.iter().filter(|(other, _)| *other != id).find_map(|(other, b)| {
                let port = ports.iter().find(|p| b.ports.contains(p))?;
                // Its own server waits for this tool to stop it: never the other way round.
                let own = id.split_once('@').is_some_and(|(_, server)| server == other);
                Some((other.clone(), *port, b.state == ServerState::Stopping && !b.restart && !own))
            });
            match holder {
                None => break,
                Some((_, _, true)) => {
                    waited = true;
                    st = self.idle.wait(st).unwrap();
                }
                Some((other, port, false)) => bail!("Port {port} is used by {other} (started by Essenv): stop it first, or give this server another port"),
            }
        }
        if let Some(b) = st.busy.get_mut(id) {
            b.ports = ports.to_vec();
        }
        drop(st);
        self.check_closing()?;
        Ok(waited)
    }

    /// Run a server that is stopped, inside its operation.
    fn run(&self, mut spec: ServerSpec, pinned: bool) -> Result<RunningServer> {
        // The last run ended by itself: its helpers may still be there.
        let old = self.state.lock().unwrap().running.remove(&spec.id);
        if let Some(mut old) = old {
            old.helpers.iter_mut().for_each(kill_tree);
        }
        let waited = self.claim(&spec.id, &spec.ports)?;
        for port in spec.ports.clone() {
            // WSL's localhost relay keeps a port for a few seconds after a server in WSL stopped.
            if spec.reported || waited {
                let until = std::time::Instant::now() + Duration::from_secs(10);
                while ports::owner(port).is_some_and(|o| o.process.eq_ignore_ascii_case("wslrelay.exe")) && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
            let until = std::time::Instant::now() + LISTEN_WAIT;
            while let Some(other) = self.about_to_listen(&spec.id, port) {
                if std::time::Instant::now() > until {
                    bail!("Port {port} is used by {other} (started by Essenv): stop it first, or give this server another port");
                }
                self.check_closing()?;
                std::thread::sleep(Duration::from_millis(200));
            }
            if let Some(why) = self.port_taken(port) {
                bail!(why);
            }
        }
        // Before anything runs: a failure here must not leave processes behind.
        // One file handle shared by the stdout and stderr readers (appending, so lines never mix).
        let log = match &spec.log_file {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                Some(Arc::new(Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(path).with_context(|| format!("opening {}", path.display()))?)))
            }
            None => None,
        };
        let mut helpers = Vec::new();
        for h in &mut spec.helpers {
            match h.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(c) => {
                    job::servers().map(|j| j.add(&c));
                    helpers.push(c)
                }
                Err(e) => {
                    helpers.iter_mut().for_each(kill_tree);
                    return Err(e).with_context(|| format!("starting a helper of {}", spec.id));
                }
            }
        }
        let main = spec.main.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let mut main = match main {
            Ok(c) => c,
            Err(e) => {
                helpers.iter_mut().for_each(kill_tree);
                return Err(e).with_context(|| format!("starting {}", spec.id));
            }
        };
        // Ends with Essenv even if Essenv is killed.
        job::servers().map(|j| j.add(&main));
        let output: Output = Arc::default();
        let report: Option<stats::Report> = spec.reported.then(Arc::default);
        for stream in [main.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), main.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)].into_iter().flatten() {
            let output = output.clone();
            let on_change = self.on_change.clone();
            let id = spec.id.clone();
            let report = report.clone();
            let log = log.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
                    let line = String::from_utf8_lossy(&line).trim_end().to_string();
                    if let (Some(report), Some(r)) = (&report, stats::parse_report(&line)) {
                        *report.lock().unwrap() = Some(r);
                        continue;
                    }
                    if let Some(log) = &log {
                        use std::io::Write;
                        let _ = writeln!(log.lock().unwrap(), "{line}");
                    }
                    let mut o = output.lock().unwrap();
                    o.push_back(line);
                    while o.len() > OUTPUT_LINES {
                        o.pop_front();
                    }
                }
                // The stream closes when the process ends: tell the UI.
                std::thread::sleep(Duration::from_millis(100));
                on_change(&id);
            });
        }
        let roots: Vec<u32> = std::iter::once(main.id()).chain(helpers.iter().map(Child::id)).collect();
        let first_report = report.clone();
        self.stats.watch(&spec.id, match report {
            Some(report) => Source::Reported(report),
            None => Source::Tree(roots),
        });
        tracing::info!("server {} {} started (pid {})", spec.id, spec.version, main.id());
        let on = RunningServer::new(&spec.version, &spec.ports);
        let running = Running { main, since: std::time::Instant::now(), helpers, on: on.clone(), pinned, output, stop: spec.stop, wait_exit: !spec.reported };
        self.state.lock().unwrap().running.insert(spec.id.clone(), running);

        // A bad config makes most servers exit at once: report it as a failed start. A server that
        // reports itself is up with its first report (WSL may need a few seconds to start).
        match &first_report {
            None => std::thread::sleep(Duration::from_millis(600)),
            Some(report) => {
                let started = std::time::Instant::now();
                while report.lock().unwrap().is_none() && self.state.lock().unwrap().process(&spec.id) == ServerState::Running {
                    let failed = self.check_closing().and_then(|_| {
                        anyhow::ensure!(started.elapsed() < Duration::from_secs(60), "{} did not start within a minute", spec.id);
                        Ok(())
                    });
                    if failed.is_err() {
                        self.end(&spec.id);
                        failed?;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
        if self.state.lock().unwrap().process(&spec.id) == ServerState::Exited {
            let (exit_code, output) = self.last_words(&spec.id);
            self.end(&spec.id);
            let lines = output.iter().rev().take(8).rev().cloned().collect::<Vec<_>>().join("\n");
            bail!("{} stopped right after starting (exit code {}){}", spec.id, exit_code.map_or("?".into(), |c| c.to_string()), if lines.is_empty() { String::new() } else { format!(":\n{lines}") });
        }
        // Children started in the moment before the server joined the job (by now the sampler knows them).
        if let Some(j) = job::servers() {
            for pid in self.stats.snapshot(&spec.id).pids {
                j.add_pid(pid);
            }
        }
        Ok(on)
    }

    /// The exit code and last lines of a server that ended by itself.
    fn last_words(&self, id: &str) -> (Option<i32>, Vec<String>) {
        let (code, mut output) = match self.state.lock().unwrap().running.get_mut(id) {
            Some(r) => (r.main.try_wait().ok().flatten().and_then(|s| s.code()), r.output.lock().unwrap().iter().cloned().collect::<Vec<_>>()),
            None => return (None, Vec::new()),
        };
        // FrankenPHP and the databases write to their own log file: take the reason from there.
        if output.is_empty() {
            output.extend(server::by_id(id).map(|s| s.exit_reason()).unwrap_or_default());
        }
        (code, output)
    }

    /// How a server is right now (never waits: Starting or Stopping while something is done to it).
    pub fn status(&self, id: &str) -> ServerStatus {
        self.read(self.state.lock().unwrap(), id)
    }

    /// The state once nobody is starting or stopping the server any more. Read it under this same
    /// lock: the next start may be waiting for its turn.
    fn wait_idle(&self, id: &str) -> MutexGuard<'_, State> {
        self.idle.wait_while(self.state.lock().unwrap(), |st| st.busy.contains_key(id)).unwrap()
    }

    fn read(&self, mut guard: MutexGuard<'_, State>, id: &str) -> ServerStatus {
        let st = &mut *guard;
        let process = st.process(id);
        let state = st.busy.get(id).map_or(process, |b| b.state);
        let mut helpers = Vec::new();
        let (version, ports, output) = match (st.running.get_mut(id), st.busy.get(id)) {
            // Not a run that ended by itself while the next one starts.
            (Some(r), busy) if busy.is_none() || process == ServerState::Running => {
                if state == ServerState::Exited {
                    // Its helpers (php-cgi pools) serve nobody any more.
                    helpers = std::mem::take(&mut r.helpers);
                }
                (Some(r.on.version().to_string()), r.on.ports().to_vec(), r.output.lock().unwrap().iter().cloned().collect())
            }
            (_, Some(b)) => (b.version.clone(), Vec::new(), Vec::new()),
            (_, None) => (None, Vec::new(), Vec::new()),
        };
        if state != ServerState::Exited {
            return ServerStatus { id: id.into(), state, version, exit_code: None, ports, output };
        }
        // It is gone: stop measuring it (before the lock is given back: it may be started again right
        // away), keep the entry for its exit code and output.
        self.stats.unwatch(id);
        drop(guard);
        helpers.iter_mut().for_each(kill_tree);
        let (exit_code, output) = self.last_words(id);
        ServerStatus { id: id.into(), state, version, exit_code, ports, output }
    }

    /// `status` once nobody is starting or stopping the server any more: for a command that decides
    /// by it ("Stop X first", restart to use a new password).
    pub fn settled(&self, id: &str) -> ServerStatus {
        self.read(self.wait_idle(id), id)
    }

    /// The server when it runs, with what it was started with (waits for a start or stop under way).
    pub fn running(&self, id: &str) -> Option<RunningServer> {
        let mut st = self.wait_idle(id);
        st.is_up(id).then(|| st.running.get(id).map(|r| r.on.clone()))?
    }

    /// The version that runs or is being started or stopped now. Never waits, and never reads the log
    /// of a server that ended as `status` does (that starts the distribution of one in WSL).
    pub fn active_version(&self, id: &str) -> Option<String> {
        let mut st = self.state.lock().unwrap();
        if let Some(b) = st.busy.get(id) {
            return b.version.clone();
        }
        st.is_up(id).then(|| st.running.get(id).map(|r| r.on.version().to_string()))?
    }

    /// The running server was started in a version a group pinned.
    pub fn pinned(&self, id: &str) -> bool {
        let mut st = self.wait_idle(id);
        st.is_up(id) && st.running.get(id).is_some_and(|r| r.pinned)
    }

    /// End the server and its helpers (whole process trees), after a start under way.
    pub fn stop(&self, id: &str) {
        let op = self.begin(id, Turn::Stop);
        if op.is_ok() {
            self.end(id);
        }
    }

    /// `stop`, inside the server's operation.
    fn end(&self, id: &str) {
        self.stop_tools(id);
        let running = self.state.lock().unwrap().running.remove(id);
        if let Some(mut r) = running {
            if let Some(mut stop) = r.stop.take().and_then(|build| build(&r.on)) {
                stop_cleanly(&mut stop, id);
                // The server may still be finishing (a database writing its last pages): give it
                // up to 20 s to end by itself before the tree is killed.
                for _ in 0..if r.wait_exit { 200 } else { 0 } {
                    if r.main.try_wait().ok().flatten().is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            kill_tree(&mut r.main);
            r.helpers.iter_mut().for_each(kill_tree);
            tracing::info!("server {id} stopped");
        }
        self.stats.unwatch(id);
    }

    /// What runs for this server (phpMyAdmin for a database: `phpmyadmin@mariadb`) ends with it.
    pub fn stop_tools(&self, id: &str) {
        let tools: Vec<String> = self.state.lock().unwrap().ids().into_iter().filter(|k| k.ends_with(&format!("@{id}"))).collect();
        for tool in tools {
            self.stop(&tool);
        }
    }

    /// Essenv closes: stop every server, all at the same time, and start none any more.
    pub fn stop_all(&self) {
        self.closing.store(true, Ordering::Relaxed);
        let ids = self.state.lock().unwrap().ids();
        std::thread::scope(|s| {
            // A server stops its own tools.
            for id in ids.iter().filter(|id| id.split_once('@').is_none_or(|(_, server)| !ids.contains(server))) {
                s.spawn(move || self.stop(id));
            }
        });
    }
}

/// Run a server's own stop command, waiting at most 20 seconds.
fn stop_cleanly(cmd: &mut Command, id: &str) {
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else {
        tracing::warn!("could not run the stop command of {id}");
        return;
    };
    for _ in 0..200 {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    tracing::warn!("the stop command of {id} did not finish in 20 s");
    kill_tree(&mut child);
}

/// Kill a process and every process it started (found by Essenv, which tells a child from a process
/// whose ended parent had the same PID).
pub fn kill_tree(child: &mut Child) {
    kill_pid_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// `kill_tree` for a process known by its PID (its `Child` is still held, so Windows has not given
/// the PID to another process).
pub fn kill_pid_tree(root: u32) {
    let end = |args: Vec<String>| {
        let _ = proc::command("taskkill").arg("/F").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
    };
    let Some(mut ending) = stats::Ending::of(root) else { return end(vec!["/T".into(), "/PID".into(), root.to_string()]) };
    // The root first: a master process would start new workers.
    let mut pids: Vec<u32> = ending.tree().iter().copied().filter(|p| *p == root).collect();
    pids.extend(ending.tree().iter().filter(|p| **p != root));
    // Again for what they started meanwhile (a Stop right after the Start); empty: all have ended.
    for _ in 0..5 {
        if pids.is_empty() {
            return;
        }
        end(pids.iter().flat_map(|p| ["/PID".to_string(), p.to_string()]).collect());
        pids = ending.next();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servers() -> (Servers, Arc<Mutex<Vec<String>>>) {
        let changes: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = changes.clone();
        (Servers::new(Stats::default(), Arc::new(move |id| sink.lock().unwrap().push(id.to_string()))), changes)
    }

    /// A stand-in server: PowerShell listening on `port` until killed, with a helper process.
    fn spec(port: u16) -> ServerSpec {
        let mut main = proc::command("powershell");
        main.args([
            "-NoProfile",
            "-Command",
            &format!("Write-Output 'listening'; $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, {port}); $l.Start(); Start-Sleep 60"),
        ]);
        let mut helper = proc::command("cmd");
        helper.args(["/C", "ping -n 60 127.0.0.1 >NUL"]);
        ServerSpec { id: "fake".into(), version: "1.0".into(), main, helpers: vec![helper], ports: vec![port], stop: None, reported: false, log_file: None }
    }

    fn start(s: &Servers, spec: ServerSpec) -> Result<RunningServer> {
        s.launch(&spec.id.clone(), &spec.version.clone(), false, false, || Ok(spec))
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    #[test]
    fn starts_reports_and_stops_the_whole_tree() {
        let (s, changes) = servers();
        let port = free_port();
        start(&s, spec(port)).unwrap();
        // PowerShell takes a moment to open the port.
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while ports::owner(port).is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
        }
        let st = s.status("fake");
        assert_eq!(st.state, ServerState::Running);
        assert_eq!(st.version.as_deref(), Some("1.0"));
        assert!(st.output.iter().any(|l| l == "listening"), "{:?}", st.output);
        assert!(s.stats.snapshot("fake").running);

        // A second start, and another server on the same port, are refused with the reason.
        assert!(start(&s, spec(port)).unwrap_err().to_string().contains("already running"));
        let mut other = spec(port);
        other.id = "other".into();
        let err = start(&s, other).unwrap_err().to_string();
        assert!(err.contains(&format!("Port {port}")) && err.contains("powershell"), "{err}");

        assert!(!s.pinned("fake"));
        assert_eq!(s.running("fake"), Some(RunningServer::new("1.0", &[port])));

        let roots: Vec<u32> = {
            let st = s.state.lock().unwrap();
            std::iter::once(st.running["fake"].main.id()).chain(st.running["fake"].helpers.iter().map(Child::id)).collect()
        };
        let mut sys = sysinfo::System::new().unwrap();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let pids = stats::members(&sys, &Source::Tree(roots));
        assert!(pids.len() >= 3, "powershell, cmd and ping: {pids:?}");
        s.stop("fake");
        assert_eq!(s.status("fake").state, ServerState::Stopped);
        assert_eq!(s.running("fake"), None);
        assert!(!s.stats.snapshot("fake").running);
        std::thread::sleep(Duration::from_millis(500));
        let mut sys = sysinfo::System::new().unwrap();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        for pid in pids {
            assert!(sys.process(sysinfo::Pid::from_u32(pid)).is_none(), "process {pid} still running");
        }
        assert!(ports::owner(port).is_none(), "port still taken");
        assert!(changes.lock().unwrap().iter().filter(|id| *id == "fake").count() >= 2);
    }

    #[test]
    fn tail_reads_only_the_last_lines() {
        let path = std::env::temp_dir().join(format!("essenv-tail-{}.log", std::process::id()));
        let text: String = (0..50_000).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&path, text).unwrap();
        assert_eq!(tail(&path, 3), ["line 49997", "line 49998", "line 49999"]);
        assert!(tail(&path, 1_000_000).len() < 50_000, "only the end of a big file is read");
        std::fs::remove_file(&path).unwrap();
        assert!(tail(&path, 3).is_empty());
    }

    #[test]
    fn a_tree_ended_right_after_its_start_leaves_nothing() {
        for wait in 0..12 {
            // cmd starts ping a moment later: before, while or after its tree is looked at. What still
            // runs holds the other end of the pipe.
            let mut cmd = crate::cmdline::shell("ping -n 30 127.0.0.1").stdout(Stdio::piped()).spawn().unwrap();
            let mut out = cmd.stdout.take().unwrap();
            std::thread::sleep(Duration::from_millis(wait * 4));
            kill_tree(&mut cmd);
            let (tx, closed) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut out, &mut std::io::sink());
                let _ = tx.send(());
            });
            assert!(closed.recv_timeout(Duration::from_secs(5)).is_ok(), "ping still runs ({} ms after the start)", wait * 4);
        }
    }

    #[test]
    fn a_crashed_server_takes_its_helpers_with_it() {
        let (s, _) = servers();
        let helper_alive = |pid: u32| stats::tree(pid).is_some_and(|t| !t.is_empty());
        let mut spec = spec(free_port());
        spec.id = "crashes".into();
        // Runs past the start check, then ends by itself.
        spec.main = proc::command("cmd");
        spec.main.args(["/C", "ping -n 3 127.0.0.1 >NUL & exit 3"]);
        start(&s, spec).unwrap();
        let helper = s.state.lock().unwrap().running["crashes"].helpers[0].id();
        assert!(helper_alive(helper));
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while s.state.lock().unwrap().process("crashes") == ServerState::Running && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let st = s.status("crashes");
        assert_eq!((st.state, st.exit_code), (ServerState::Exited, Some(3)));
        assert!(!helper_alive(helper), "the helper outlived the crash");
        assert_eq!(s.status("crashes").exit_code, Some(3), "still there to show why");
        // Started again in another version: that one is shown, not the run that crashed.
        s.launch("crashes", "2.0", false, false, || {
            let st = s.status("crashes");
            assert_eq!((st.state, st.version.as_deref(), st.ports.len()), (ServerState::Starting, Some("2.0"), 0));
            Ok(idle("crashes", Vec::new()))
        })
        .unwrap();
        s.stop("crashes");
    }

    #[test]
    fn a_server_that_dies_at_once_is_a_failed_start_with_its_output() {
        let (s, _) = servers();
        let mut main = proc::command("cmd");
        main.args(["/C", "echo bad config in line 3 & exit 7"]);
        let err = start(&s, ServerSpec { id: "broken".into(), version: "1".into(), main, helpers: Vec::new(), ports: Vec::new(), stop: None, reported: false, log_file: None }).unwrap_err().to_string();
        assert!(err.contains("exit code 7") && err.contains("bad config in line 3"), "{err}");
        assert_eq!(s.status("broken").state, ServerState::Stopped);
    }

    /// A server that does nothing but run.
    fn idle(id: &str, ports: Vec<u16>) -> ServerSpec {
        let mut main = proc::command("cmd");
        main.args(["/C", "ping -n 60 127.0.0.1 >NUL"]);
        ServerSpec { id: id.into(), version: "1".into(), main, helpers: Vec::new(), ports, stop: None, reported: false, log_file: None }
    }

    #[test]
    fn a_server_that_does_not_listen_yet_keeps_its_port() {
        let (s, _) = servers();
        let port = free_port();
        start(&s, idle("slow", vec![port])).unwrap();
        let err = start(&s, idle("other", vec![port])).unwrap_err().to_string();
        assert!(err.contains("used by slow"), "{err}");
        s.stop("slow");
        start(&s, idle("other", vec![port])).unwrap();
        s.stop("other");
    }

    #[test]
    fn a_slow_start_blocks_nobody_else() {
        let (s, _) = servers();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (began, begins) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|t| {
            let slow = t.spawn(|| {
                s.launch("slow", "2.0", false, true, move || {
                    began.send(()).unwrap();
                    wait.recv().unwrap(); // a first start making its data folder
                    Ok(idle("slow", Vec::new()))
                })
            });
            begins.recv().unwrap();
            let st = s.status("slow");
            assert_eq!((st.state, st.version.as_deref()), (ServerState::Starting, Some("2.0")));
            assert_eq!(s.active_version("slow").as_deref(), Some("2.0"));
            // Another server starts and stops meanwhile.
            start(&s, idle("quick", Vec::new())).unwrap();
            s.stop("quick");
            // A second start waits for the first and then finds it running; so does what decides by it.
            let again = t.spawn(|| start(&s, idle("slow", Vec::new())));
            let settled = t.spawn(|| s.settled("slow"));
            assert_eq!(s.status("slow").state, ServerState::Starting);
            go.send(()).unwrap();
            slow.join().unwrap().unwrap();
            assert!(again.join().unwrap().unwrap_err().to_string().contains("already running"));
            assert_eq!(settled.join().unwrap().state, ServerState::Running);
        });
        assert!(s.pinned("slow"), "a version a group pinned stays pinned while it runs");
        // Restart: stopped while the new command is made.
        s.launch("slow", "2.1", true, false, || {
            assert_eq!(s.status("slow").state, ServerState::Starting);
            assert!(s.state.lock().unwrap().running.is_empty(), "stopped first");
            Ok(idle("slow", Vec::new()))
        })
        .unwrap();
        assert!(!s.pinned("slow"));
        s.stop("slow");
        assert_eq!((s.status("slow").state, s.running("slow")), (ServerState::Stopped, None));
    }

    #[test]
    fn a_stop_gives_its_port_to_a_waiting_start_a_restart_keeps_it() {
        let (s, _) = servers();
        let port = free_port();
        // Its stop command is made when Stop is pressed: the test holds it there.
        let slow_stop = |version: &str| {
            let (stopping, is_stopping) = std::sync::mpsc::channel::<()>();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let mut spec = idle("maria", vec![port]);
            spec.version = version.into();
            spec.stop = Some(Box::new(move |_| {
                stopping.send(()).unwrap();
                wait.recv().unwrap();
                None
            }));
            (spec, is_stopping, go)
        };
        let (spec, is_stopping, go) = slow_stop("11");
        start(&s, spec).unwrap();
        std::thread::scope(|t| {
            let stop = t.spawn(|| s.stop("maria"));
            is_stopping.recv().unwrap();
            let mysql = t.spawn(|| {
                let started = start(&s, idle("mysql", vec![port]));
                (started, s.status("maria").state)
            });
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(s.status("mysql").state, ServerState::Starting, "it waits for the port");
            go.send(()).unwrap();
            stop.join().unwrap();
            let (started, maria) = mysql.join().unwrap();
            started.unwrap();
            assert_eq!(maria, ServerState::Stopped);
        });
        s.stop("mysql");

        let (spec, is_stopping, go) = slow_stop("11");
        start(&s, spec).unwrap();
        std::thread::scope(|t| {
            let restart = t.spawn(|| s.launch("maria", "12", true, false, || Ok(idle("maria", vec![port]))));
            is_stopping.recv().unwrap();
            // The version that is being stopped, whose files are still in use.
            let st = s.status("maria");
            assert_eq!((st.state, st.version.as_deref()), (ServerState::Stopping, Some("11")));
            assert_eq!(s.active_version("maria").as_deref(), Some("11"));
            let refused = start(&s, idle("mysql", vec![port])).unwrap_err().to_string();
            assert!(refused.contains("is used by maria (started by Essenv)"), "{refused}");
            go.send(()).unwrap();
            restart.join().unwrap().unwrap();
        });
        assert_eq!(s.status("maria").state, ServerState::Running);
        s.stop_all();
    }

    #[test]
    fn a_failed_start_leaves_the_server_startable() {
        let (s, changes) = servers();
        assert!(s.launch("x", "1", false, false, || bail!("no data folder")).unwrap_err().to_string().contains("no data folder"));
        assert_eq!(s.status("x").state, ServerState::Stopped);
        assert_eq!(changes.lock().unwrap().len(), 2, "Starting, then Stopped");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.launch("x", "1", false, false, || panic!("a bug"))));
        assert!(panicked.is_err());
        start(&s, idle("x", Vec::new())).unwrap();
        s.stop("x");
    }

    #[test]
    fn two_servers_starting_together_do_not_get_the_same_port() {
        let (s, _) = servers();
        let port = free_port();
        let both = std::sync::Barrier::new(2);
        let run = |id: &'static str| {
            let (s, both) = (&s, &both);
            move || {
                s.launch(id, "1", false, false, || {
                    both.wait(); // both are past their own checks
                    Ok(idle(id, vec![port])) // listens later than the other one asks
                })
            }
        };
        let results: Vec<Result<RunningServer>> = std::thread::scope(|t| {
            let a = t.spawn(run("one"));
            let b = t.spawn(run("two"));
            vec![a.join().unwrap(), b.join().unwrap()]
        });
        let refused: Vec<String> = results.iter().filter_map(|r| r.as_ref().err().map(|e| e.to_string())).collect();
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(refused[0].contains(&format!("Port {port} is used by")) && refused[0].contains("(started by Essenv)"), "{refused:?}");
        s.stop_all();
        assert!(s.state.lock().unwrap().ids().is_empty());
        assert!(start(&s, idle("late", Vec::new())).unwrap_err().to_string().contains("closing"));
    }

    #[test]
    fn a_tool_runs_only_with_its_server() {
        let (s, _) = servers();
        assert!(start(&s, idle("tool@db", Vec::new())).unwrap_err().to_string().contains("db is not running"));
        start(&s, idle("db", Vec::new())).unwrap();
        start(&s, idle("tool@db", Vec::new())).unwrap();
        s.stop("db");
        assert_eq!(s.status("tool@db").state, ServerState::Stopped);
    }
}
