//! Live CPU / RAM of the servers (and later the databases): what a Stats tab draws.
//!
//! Each watched server is an entry with a source (a process tree, or processes found by name such as
//! WSL's `vmmemWSL`). A sampler thread measures every running entry about once a second, keeps the last
//! five minutes, and hands each sample to a callback (the app turns it into a `ServerStats` event).
//! History stays after a server stops, so the chart is still there when the page is opened again.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use specta::Type;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use super::proclist::{self, ProcInfo};

/// Samples kept per server: five minutes at one a second.
pub const HISTORY: usize = 300;

/// One measurement of a server.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, serde::Deserialize, Type)]
pub struct Sample {
    /// Unix time in milliseconds.
    pub t: f64,
    /// CPU use as a share of the whole machine, 0 to 100.
    pub cpu: f32,
    /// Working set of all its processes, in bytes.
    pub memory: f64,
    /// How many processes it has right now.
    pub processes: u32,
}

/// Where a server's processes are.
#[derive(Debug, Clone)]
pub enum Source {
    /// These processes and every process they started (master, workers, php-cgi).
    Tree(Vec<u32>),
    /// Every process with one of these names, e.g. `vmmemWSL` for the WSL virtual machine. It counts
    /// as running only while one exists, since it started.
    Named(Vec<String>),
    /// What the server reports about itself (a server in WSL, measured inside Linux).
    Reported(Report),
}

/// The latest `@essenv-stats` line of a server, shared with the thread reading its output.
pub type Report = Arc<Mutex<Option<Reported>>>;

/// One `@essenv-stats <cpu centiseconds> <memory bytes> <processes> <port,port,...>` line.
#[derive(Debug, Clone, PartialEq)]
pub struct Reported {
    /// CPU time of all its processes so far, in 1/100 s (Linux clock ticks).
    pub cpu_ticks: u64,
    pub memory: u64,
    pub processes: u32,
    pub ports: Vec<u16>,
}

pub fn parse_report(line: &str) -> Option<Reported> {
    let mut parts = line.strip_prefix("@essenv-stats ")?.split_whitespace();
    let cpu_ticks = parts.next()?.parse().ok()?;
    let memory = parts.next()?.parse().ok()?;
    let processes = parts.next()?.parse().ok()?;
    let mut ports: Vec<u16> = parts.next().unwrap_or("").split(',').filter_map(|p| p.parse().ok()).collect();
    ports.sort_unstable();
    ports.dedup();
    Some(Reported { cpu_ticks, memory, processes, ports })
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct StatsSnapshot {
    pub id: String,
    pub running: bool,
    /// Unix time in milliseconds when it started (None when stopped).
    pub started: Option<f64>,
    /// Its processes in the last sample.
    pub pids: Vec<u32>,
    /// Ports its processes listen on (filled in by the command, not by the sampler).
    pub ports: Vec<u16>,
    pub history: Vec<Sample>,
}

struct Entry {
    source: Option<Source>,
    started: Option<f64>,
    pids: Vec<u32>,
    history: VecDeque<Sample>,
    /// For a Named source: (time in ms, CPU time in 100 ns) at the last sample, per process
    /// (a Reported source keeps its CPU ticks under pid 0).
    cpu_before: HashMap<u32, (f64, u64)>,
    /// Ports a Reported source listens on (others are found from their pids).
    ports: Vec<u16>,
}

/// Called with (server id, sample) after each measurement.
pub type OnSample = Arc<dyn Fn(&str, Sample) + Send + Sync>;

/// The watched servers. Cheap to clone; every clone sees the same entries.
#[derive(Clone, Default)]
pub struct Stats {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
}

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

impl Stats {
    /// Start measuring `id` (keeps its earlier history).
    pub fn watch(&self, id: &str, source: Source) {
        let mut entries = self.entries.lock().unwrap();
        let e = entries.entry(id.to_string()).or_insert_with(|| Entry {
            source: None,
            started: None,
            pids: Vec::new(),
            history: VecDeque::new(),
            cpu_before: HashMap::new(),
            ports: Vec::new(),
        });
        e.started = (!matches!(source, Source::Named(_))).then(now_ms);
        e.source = Some(source);
    }

    /// Stop measuring `id`; its history stays for the chart.
    pub fn unwatch(&self, id: &str) {
        if let Some(e) = self.entries.lock().unwrap().get_mut(id) {
            e.source = None;
            e.started = None;
            e.pids.clear();
            e.cpu_before.clear();
            e.ports.clear();
        }
    }

    pub fn snapshot(&self, id: &str) -> StatsSnapshot {
        let entries = self.entries.lock().unwrap();
        match entries.get(id) {
            Some(e) => StatsSnapshot {
                id: id.to_string(),
                running: match &e.source {
                    Some(Source::Tree(_) | Source::Reported(_)) => true,
                    Some(Source::Named(_)) => !e.pids.is_empty(),
                    None => false,
                },
                started: e.started,
                pids: e.pids.clone(),
                ports: e.ports.clone(),
                history: e.history.iter().copied().collect(),
            },
            None => StatsSnapshot { id: id.to_string(), running: false, started: None, pids: Vec::new(), ports: Vec::new(), history: Vec::new() },
        }
    }

    /// Measure every watched server once. Tree sources read `sys`, which must have been refreshed
    /// twice for CPU numbers (sysinfo measures CPU between two refreshes); Named sources read `procs`.
    fn sample_all(&self, sys: &System, procs: &[ProcInfo], cpus: f32, on_sample: &OnSample) {
        let t = now_ms();
        let mut done = Vec::new();
        {
            let mut entries = self.entries.lock().unwrap();
            for (id, e) in entries.iter_mut() {
                let Some(source) = &e.source else { continue };
                let mut processes = None;
                let (pids, cpu, memory) = match source {
                    Source::Reported(report) => {
                        let Some(r) = report.lock().unwrap().clone() else { continue };
                        // CPU % of the whole machine since the last sample: 1 tick = 10 ms.
                        let cpu = match e.cpu_before.get(&0) {
                            Some((t0, c0)) if t > *t0 => (r.cpu_ticks.saturating_sub(*c0) as f64 * 10.0 / (t - t0) * 100.0) as f32 / cpus,
                            _ => 0.0,
                        };
                        e.cpu_before.insert(0, (t, r.cpu_ticks));
                        e.ports = r.ports;
                        processes = Some(r.processes);
                        // Linux pids mean nothing on Windows: none are kept.
                        (Vec::new(), cpu, r.memory)
                    }
                    Source::Tree(_) => {
                        let pids = members(sys, source);
                        let (cpu, memory) = pids.iter().filter_map(|p| sys.process(Pid::from_u32(*p))).fold((0.0f32, 0u64), |(c, m), p| {
                            (c + p.cpu_usage(), m + p.memory())
                        });
                        (pids, cpu / cpus, memory)
                    }
                    Source::Named(names) => {
                        let found = named(procs, names);
                        // CPU % since the last sample: CPU time used / wall time / cores.
                        let mut cpu = 0.0f32;
                        let mut before = HashMap::new();
                        for p in &found {
                            if let Some((t0, c0)) = e.cpu_before.get(&p.pid) {
                                let wall = (t - t0) * 10_000.0;
                                if wall > 0.0 {
                                    cpu += (p.cpu_time.saturating_sub(*c0) as f64 / wall * 100.0) as f32 / cpus;
                                }
                            }
                            before.insert(p.pid, (t, p.cpu_time));
                        }
                        e.cpu_before = before;
                        e.started = found.iter().map(|p| p.created_ms).reduce(f64::min);
                        (found.iter().map(|p| p.pid).collect(), cpu, found.iter().map(|p| p.working_set).sum())
                    }
                };
                let sample = Sample { t, cpu: cpu.min(100.0), memory: memory as f64, processes: processes.unwrap_or(pids.len() as u32) };
                e.pids = pids;
                e.history.push_back(sample);
                while e.history.len() > HISTORY {
                    e.history.pop_front();
                }
                done.push((id.clone(), sample));
            }
        }
        for (id, s) in done {
            on_sample(&id, s);
        }
    }

    fn any_watched(&self) -> bool {
        self.entries.lock().unwrap().values().any(|e| e.source.is_some())
    }

    /// (a Tree source is watched, a Named source is watched): which process lists to read.
    fn watched_kinds(&self) -> (bool, bool) {
        let entries = self.entries.lock().unwrap();
        let has = |f: fn(&Source) -> bool| entries.values().any(|e| e.source.as_ref().is_some_and(f));
        (has(|s| matches!(s, Source::Tree(_))), has(|s| matches!(s, Source::Named(_))))
    }

    /// The sampler thread: once a second while something is watched, idle otherwise.
    pub fn spawn_sampler(&self, on_sample: OnSample) {
        let stats = self.clone();
        std::thread::spawn(move || {
            let mut sys = match System::new() {
                Ok(sys) => sys,
                Err(e) => {
                    tracing::warn!("server stats are off: cannot read the process list: {e:?}");
                    return;
                }
            };
            let cpus = std::thread::available_parallelism().map(|n| n.get() as f32).unwrap_or(1.0);
            let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if !stats.any_watched() {
                    continue;
                }
                let (trees, named) = stats.watched_kinds();
                // A Reported source needs neither list.
                if trees {
                    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
                }
                let procs = if named { proclist::list() } else { Vec::new() };
                stats.sample_all(&sys, &procs, cpus, &on_sample);
            }
        });
    }
}

/// The processes of a source that are alive now.
pub(crate) fn members(sys: &System, source: &Source) -> Vec<u32> {
    match source {
        Source::Tree(roots) => tree_of(&processes(sys), roots),
        Source::Named(names) => named(&proclist::list(), names).into_iter().map(|p| p.pid).collect(),
        Source::Reported(_) => Vec::new(),
    }
}

fn processes(sys: &System) -> HashMap<u32, Proc> {
    sys.processes().iter().map(|(pid, p)| (pid.as_u32(), Proc { parent: p.parent().map(Pid::as_u32), started: p.start_time() })).collect()
}

/// What a process tree is built from: the parent's PID and the start time (Unix seconds).
struct Proc {
    parent: Option<u32>,
    started: u64,
}

/// `roots` and every process they started. Windows keeps the PID of a parent that has ended and
/// gives it to new processes, so a "child" older than its parent is somebody else's.
fn tree_of(procs: &HashMap<u32, Proc>, roots: &[u32]) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, p) in procs {
        let Some(parent) = p.parent else { continue };
        if procs.get(&parent).is_some_and(|parent| p.started >= parent.started) {
            children.entry(parent).or_default().push(*pid);
        }
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut stack: Vec<u32> = roots.iter().copied().filter(|r| procs.contains_key(r)).collect();
    while let Some(pid) = stack.pop() {
        if seen.insert(pid) {
            stack.extend(children.get(&pid).into_iter().flatten().copied());
        }
    }
    let mut out: Vec<u32> = seen.into_iter().collect();
    out.sort_unstable();
    out
}

fn processes_now() -> Option<HashMap<u32, Proc>> {
    let mut sys = System::new().ok()?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    Some(processes(&sys))
}

/// A running process and every process it started, as they are now (empty: it has ended).
#[cfg(test)]
pub fn tree(root: u32) -> Option<Vec<u32>> {
    Some(tree_of(&processes_now()?, &[root]))
}

/// A process tree that is being ended. A process of it can start another one between the look at the
/// tree and its end: `next` finds those.
pub struct Ending {
    before: HashMap<u32, Proc>,
    /// Every process of the tree so far.
    tree: Vec<u32>,
}

impl Ending {
    /// The tree of `root` now (`tree` is empty when it has ended). None: Windows does not say.
    pub fn of(root: u32) -> Option<Self> {
        let before = processes_now()?;
        let tree = tree_of(&before, &[root]);
        Some(Self { before, tree })
    }

    pub fn tree(&self) -> &[u32] {
        &self.tree
    }

    /// After the tree was ended: what it started meanwhile, with their own children.
    pub fn next(&mut self) -> Vec<u32> {
        let Some(now) = processes_now() else { return Vec::new() };
        let new = started_meanwhile(&self.before, &now, &self.tree);
        self.tree.extend(&new);
        new
    }
}

/// The processes that are new since `before` and were started by one of `tree` (PIDs that Windows
/// gave to somebody else meanwhile do not count).
fn started_meanwhile(before: &HashMap<u32, Proc>, now: &HashMap<u32, Proc>, tree: &[u32]) -> Vec<u32> {
    let same = |pid: &u32, p: &Proc| before.get(pid).is_some_and(|old| old.started == p.started);
    let new: Vec<u32> = now
        .iter()
        .filter(|(pid, p)| !same(pid, p))
        .filter(|(pid, p)| p.parent.is_some_and(|parent| tree.contains(&parent) && !tree.contains(pid) && now.get(&parent).is_none_or(|q| same(&parent, q))))
        .map(|(pid, _)| *pid)
        .collect();
    tree_of(now, &new)
}

/// The processes with one of these names (any case), by pid.
fn named<'a>(procs: &'a [ProcInfo], names: &[String]) -> Vec<&'a ProcInfo> {
    let mut out: Vec<&ProcInfo> = procs.iter().filter(|p| names.iter().any(|n| p.name.eq_ignore_ascii_case(n))).collect();
    out.sort_unstable_by_key(|p| p.pid);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refreshed() -> System {
        let mut sys = System::new().unwrap();
        let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        std::thread::sleep(Duration::from_millis(300));
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        sys
    }

    #[test]
    fn a_tree_includes_the_children_it_started() {
        // cmd starts ping: the tree of cmd must include ping.
        let mut child = crate::proc::command("cmd").args(["/C", "ping -n 30 127.0.0.1 >NUL"]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let sys = refreshed();
        let pids = members(&sys, &Source::Tree(vec![child.id()]));
        let names: Vec<String> = pids.iter().filter_map(|p| sys.process(Pid::from_u32(*p))).map(|p| p.name().to_string_lossy().to_lowercase()).collect();
        let _ = crate::proc::command("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).output();
        let _ = child.wait();
        assert!(names.contains(&"cmd.exe".to_string()) && names.contains(&"ping.exe".to_string()), "{names:?}");
        // A tree whose root is gone is empty.
        let sys = refreshed();
        assert!(members(&sys, &Source::Tree(vec![child.id()])).is_empty());
    }

    #[test]
    fn what_a_tree_starts_while_it_ends_is_found() {
        let p = |parent, started| Proc { parent: Some(parent), started };
        let before = HashMap::from([(10, p(1, 100)), (11, p(10, 101)), (60, p(1, 90))]);
        let now = HashMap::from([
            (11, p(10, 101)), // still ending
            (12, p(10, 103)), // started by the root just before its end
            (13, p(12, 103)), // and what that started
            (60, p(1, 90)),
            (61, p(60, 103)), // somebody else's
        ]);
        let mut found = started_meanwhile(&before, &now, &[10, 11]);
        found.sort();
        assert_eq!(found, [12, 13]);
        // PID 10 is another process's by now: what it starts is not ours.
        let now = HashMap::from([(10, p(1, 104)), (12, p(10, 105))]);
        assert!(started_meanwhile(&before, &now, &[10, 11]).is_empty());
    }

    #[test]
    fn a_process_older_than_its_parent_is_not_its_child() {
        let p = |parent, started| Proc { parent, started };
        let procs = HashMap::from([
            (10, p(Some(1), 100)),  // the server
            (11, p(Some(10), 100)), // its worker, in the same second
            (12, p(Some(11), 105)), // and what that started
            (50, p(Some(10), 40)),  // somebody else's: its real parent had PID 10 before the server
            (51, p(Some(50), 41)),
            (60, p(Some(10), 0)),   // start time unknown (a protected process): not ours
            (70, p(Some(99), 120)), // its parent has ended
        ]);
        assert_eq!(tree_of(&procs, &[10]), [10, 11, 12]);
        assert_eq!(tree_of(&procs, &[99]), [] as [u32; 0]);
    }

    #[test]
    fn processes_can_be_found_by_name() {
        let sys = refreshed();
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        let pids = members(&sys, &Source::Named(vec![me.to_uppercase()]));
        assert!(pids.contains(&std::process::id()), "{me}: {pids:?}");
    }

    #[test]
    fn samples_are_kept_for_five_minutes_and_survive_a_stop() {
        let stats = Stats::default();
        stats.watch("test", Source::Tree(vec![std::process::id()]));
        let sys = refreshed();
        let got: Arc<Mutex<Vec<Sample>>> = Arc::default();
        let sink = got.clone();
        let on: OnSample = Arc::new(move |id, s| {
            assert_eq!(id, "test");
            sink.lock().unwrap().push(s);
        });
        for _ in 0..HISTORY + 5 {
            stats.sample_all(&sys, &[], 1.0, &on);
        }
        let snap = stats.snapshot("test");
        assert!(snap.running && snap.started.is_some());
        assert_eq!(snap.history.len(), HISTORY);
        assert_eq!(got.lock().unwrap().len(), HISTORY + 5);
        let last = snap.history.last().unwrap();
        assert!(last.memory > 1_000_000.0 && last.processes >= 1 && last.cpu >= 0.0, "{last:?}");
        assert!(snap.pids.contains(&std::process::id()));

        stats.unwatch("test");
        let snap = stats.snapshot("test");
        assert!(!snap.running && snap.started.is_none() && snap.pids.is_empty());
        assert_eq!(snap.history.len(), HISTORY, "history stays after a stop");
        // Stopped servers are not measured.
        stats.sample_all(&sys, &[], 1.0, &on);
        assert_eq!(got.lock().unwrap().len(), HISTORY + 5);
        assert!(stats.snapshot("unknown").history.is_empty());
    }

    #[test]
    fn reads_reported_stats_lines() {
        assert_eq!(
            parse_report("@essenv-stats 1234 52428800 5 8088,7080,80,"),
            Some(Reported { cpu_ticks: 1234, memory: 52_428_800, processes: 5, ports: vec![80, 7080, 8088] })
        );
        assert_eq!(parse_report("@essenv-stats 0 0 0").map(|r| r.ports), Some(vec![]));
        assert_eq!(parse_report("2026-12-06 [INFO] started"), None);
        assert_eq!(parse_report("@essenv-stats x 1 1"), None);
    }

    #[test]
    fn reported_stats_give_cpu_from_ticks_and_keep_no_pids() {
        let stats = Stats::default();
        let report: Report = Arc::default();
        stats.watch("wsl-server", Source::Reported(report.clone()));
        let sys = System::new().unwrap();
        let on: OnSample = Arc::new(|_, _| {});
        // Nothing reported yet: no sample.
        stats.sample_all(&sys, &[], 2.0, &on);
        assert!(stats.snapshot("wsl-server").history.is_empty());
        *report.lock().unwrap() = Some(Reported { cpu_ticks: 1000, memory: 64 << 20, processes: 4, ports: vec![8088] });
        stats.sample_all(&sys, &[], 2.0, &on);
        std::thread::sleep(Duration::from_millis(500));
        // 25 ticks = 250 ms of CPU in about 500 ms on 2 cores: about 25 %.
        *report.lock().unwrap() = Some(Reported { cpu_ticks: 1025, memory: 64 << 20, processes: 4, ports: vec![8088] });
        stats.sample_all(&sys, &[], 2.0, &on);
        let snap = stats.snapshot("wsl-server");
        let last = snap.history.last().unwrap();
        assert!(last.cpu > 15.0 && last.cpu < 30.0, "{last:?}");
        assert_eq!((last.processes, last.memory), (4, (64u64 << 20) as f64));
        assert!(snap.running && snap.pids.is_empty() && snap.ports == [8088] && snap.started.is_some());
    }

    #[test]
    fn named_processes_are_measured_from_the_kernel_list() {
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        let stats = Stats::default();
        stats.watch("named", Source::Named(vec![me.to_uppercase()]));
        stats.watch("nothing", Source::Named(vec!["no-such-process-e2e.exe".into()]));
        let sys = System::new().unwrap();
        let on: OnSample = Arc::new(|_, _| {});
        stats.sample_all(&sys, &proclist::list(), 1.0, &on);
        // Some CPU time, so the second sample has something to measure.
        let spin = std::time::Instant::now();
        while spin.elapsed() < Duration::from_millis(200) {
            std::hint::black_box(spin.elapsed());
        }
        stats.sample_all(&sys, &proclist::list(), 1.0, &on);
        let snap = stats.snapshot("named");
        assert!(snap.running && snap.started.is_some() && snap.pids.contains(&std::process::id()));
        let last = snap.history.last().unwrap();
        assert!(last.memory > 1_000_000.0 && last.cpu > 0.0, "{last:?}");
        // A name that is not running: watched, but not running and no start time.
        let snap = stats.snapshot("nothing");
        assert!(!snap.running && snap.started.is_none() && snap.pids.is_empty());
    }
}

