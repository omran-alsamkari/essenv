//! Long-running commands (package installs, updates, downloads) as background tasks.
//!
//! A task streams every output line to the UI as a `TaskOutput` event and ends with one
//! `TaskFinished` event. Right before that it says what it changed (`DataChanged`), so whoever
//! starts a task has to name it. Commands that start a task return its id right away.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;
use tauri_specta::Event;

use crate::events::{Data, changed};
use crate::servers::job::Job;

/// One output line of a running task.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct TaskOutput {
    pub task: String,
    pub line: String,
}

/// A task ended. `error` is set when it failed or was cancelled.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct TaskFinished {
    pub task: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// What a running task reports. Kept separate from Tauri so the runner can be tested on its own.
#[derive(Debug, Clone)]
pub enum TaskEvent {
    Output(TaskOutput),
    /// What the task changed, right before `Finished` (not sent when it names nothing).
    Changed(&'static [Data]),
    Finished(TaskFinished),
}

pub type Sink = Arc<dyn Fn(TaskEvent) + Send + Sync>;

/// Everything a task reports, as events for the UI.
fn to_ui(app: &AppHandle) -> Sink {
    let app = app.clone();
    Arc::new(move |e| match e {
        TaskEvent::Output(o) => _ = o.emit(&app),
        TaskEvent::Changed(what) => changed(&app, what),
        TaskEvent::Finished(f) => _ = f.emit(&app),
    })
}

/// The end of a task: first what it changed, also when it failed or was cancelled (something may be
/// half done), then the result.
fn finish(sink: &Sink, task: String, changes: &'static [Data], result: Result<(), String>) {
    match &result {
        Ok(()) => tracing::info!(task = %task, "task finished"),
        Err(e) => tracing::warn!(task = %task, "task failed: {e}"),
    }
    if !changes.is_empty() {
        sink(TaskEvent::Changed(changes));
    }
    sink(TaskEvent::Finished(TaskFinished { task, ok: result.is_ok(), error: result.err() }));
}

/// Check run after the process exits successfully (e.g. "is the new version really there?").
pub type Verify = Box<dyn FnOnce() -> anyhow::Result<()> + Send>;

/// Running tasks, so they can be cancelled: process tasks by process id, in-app tasks by a flag
/// their work checks.
#[derive(Default, Clone)]
pub struct Tasks {
    running: Arc<Mutex<HashMap<String, u32>>>,
    flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

/// What a cancellable in-app task gets: `log` for output, `cancelled` to check between steps.
pub struct TaskCtx<'a> {
    pub log: &'a dyn Fn(String),
    pub cancelled: &'a dyn Fn() -> bool,
}

impl TaskCtx<'_> {
    /// Stop the work with a "Cancelled" error when the user pressed Cancel.
    pub fn check(&self) -> anyhow::Result<()> {
        if (self.cancelled)() { anyhow::bail!("Cancelled") } else { Ok(()) }
    }

    /// Run a process as one step of the work: its output goes to the task log, Cancel kills it
    /// (with its child processes). Fails when it exits with an error.
    pub fn run(&self, cmd: Command) -> anyhow::Result<()> {
        self.run_step(cmd, Stdio::null(), None)
    }

    /// `run` with the process in `job`, for one that starts programs which can outlive it: closing the
    /// job ends all of them, also the ones `kill_tree` cannot find (their parent is gone).
    pub fn run_in(&self, job: Option<&Job>, cmd: Command) -> anyhow::Result<()> {
        self.run_step(cmd, Stdio::null(), job)
    }

    /// `run` with `input` as the process's stdin (a file to load).
    pub fn run_with_input(&self, cmd: Command, input: Stdio) -> anyhow::Result<()> {
        self.run_step(cmd, input, None)
    }

    fn run_step(&self, mut cmd: Command, input: Stdio, job: Option<&Job>) -> anyhow::Result<()> {
        use std::sync::mpsc;
        use std::time::Duration;
        let mut child = cmd
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(job) = job {
            job.add(&child);
        }
        let (tx, rx) = mpsc::channel::<String>();
        let readers: Vec<_> = [
            child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
            child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .map(|src| {
            let tx = tx.clone();
            stream(src, Arc::new(move |e| {
                if let TaskEvent::Output(o) = e {
                    let _ = tx.send(o.line);
                }
            }), String::new())
        })
        .collect();
        drop(tx);
        // Why it failed, when it fails: its first ERROR line (psql prints the statement and a caret
        // after it), else the last line it printed.
        let mut last = String::new();
        let mut error_line: Option<String> = None;
        let mut log = |line: String| {
            let t = line.trim();
            if !t.is_empty() {
                last = t.to_string();
                if error_line.is_none() && t.contains("ERROR") {
                    error_line = Some(t.to_string());
                }
            }
            (self.log)(line);
        };
        let status = loop {
            if (self.cancelled)() {
                crate::servers::kill_tree(&mut child);
                anyhow::bail!("Cancelled");
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(line) => log(line),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(100)),
            }
            if let Some(s) = child.try_wait()? {
                break s;
            }
        };
        // Flush what the readers still have.
        for r in readers {
            let _ = r.join();
        }
        while let Ok(line) = rx.try_recv() {
            log(line);
        }
        if !status.success() {
            let last = error_line.unwrap_or(last);
            if last.is_empty() {
                anyhow::bail!("exited with code {}", status.code().unwrap_or(-1));
            }
            anyhow::bail!("exited with code {}: {last}", status.code().unwrap_or(-1));
        }
        Ok(())
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Tasks {
    /// Start `cmd` in the background, report to the UI, and return the task id. `changes`: what the
    /// pages read again when it ends (`&[]`: nothing they show).
    pub fn spawn(&self, app: &AppHandle, changes: &'static [Data], cmd: Command, verify: Option<Verify>) -> String {
        self.spawn_with(changes, cmd, verify, to_ui(app))
    }

    /// Start `cmd` in the background, report to `sink`, and return the task id.
    pub fn spawn_with(&self, changes: &'static [Data], mut cmd: Command, verify: Option<Verify>, sink: Sink) -> String {
        let id = format!("task-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let running = self.running.clone();
        let task = id.clone();

        std::thread::spawn(move || {
            let shown: Vec<String> = std::iter::once(cmd.get_program())
                .chain(cmd.get_args())
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            tracing::info!(task = %task, "task started: {}", shown.join(" "));
            sink(TaskEvent::Output(TaskOutput { task: task.clone(), line: format!("> {}", shown.join(" ")) }));

            let spawned = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            let result = match spawned {
                Err(e) => Err(format!("Could not start: {e}")),
                Ok(mut child) => {
                    running.lock().unwrap().insert(task.clone(), child.id());
                    let out = child.stdout.take().map(|s| stream(s, sink.clone(), task.clone()));
                    let err = child.stderr.take().map(|s| stream(s, sink.clone(), task.clone()));
                    let status = child.wait();
                    for h in [out, err].into_iter().flatten() {
                        let _ = h.join();
                    }
                    // cancel() removes the entry, so a missing entry means the user cancelled.
                    let cancelled = running.lock().unwrap().remove(&task).is_none();
                    match status {
                        _ if cancelled => Err("Cancelled".to_string()),
                        Ok(s) if s.success() => match verify {
                            Some(check) => check().map_err(|e| e.to_string()),
                            None => Ok(()),
                        },
                        Ok(s) => Err(format!("Failed (exit code {})", s.code().unwrap_or(-1))),
                        Err(e) => Err(e.to_string()),
                    }
                }
            };
            finish(&sink, task, changes, result);
        });
        id
    }

    /// Run in-app work (a download, ...) as a task: `work` reports progress through `log`.
    pub fn spawn_fn(
        &self,
        app: &AppHandle,
        changes: &'static [Data],
        work: impl FnOnce(&dyn Fn(String)) -> anyhow::Result<()> + Send + 'static,
    ) -> String {
        self.spawn_fn_with(changes, to_ui(app), work)
    }

    pub fn spawn_fn_with(
        &self,
        changes: &'static [Data],
        sink: Sink,
        work: impl FnOnce(&dyn Fn(String)) -> anyhow::Result<()> + Send + 'static,
    ) -> String {
        let id = format!("task-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let task = id.clone();
        std::thread::spawn(move || {
            let log = |line: String| sink(TaskEvent::Output(TaskOutput { task: task.clone(), line }));
            let result = work(&log).map_err(|e| format!("{e:#}"));
            finish(&sink, task, changes, result);
        });
        id
    }

    /// Run in-app work that can be cancelled: `work` checks `ctx.check()` between steps
    /// (e.g. after each downloaded chunk) and cleans up after itself when it stops.
    pub fn spawn_cancellable(
        &self,
        app: &AppHandle,
        changes: &'static [Data],
        work: impl FnOnce(&TaskCtx) -> anyhow::Result<()> + Send + 'static,
    ) -> String {
        self.spawn_cancellable_with(changes, to_ui(app), work)
    }

    pub fn spawn_cancellable_with(
        &self,
        changes: &'static [Data],
        sink: Sink,
        work: impl FnOnce(&TaskCtx) -> anyhow::Result<()> + Send + 'static,
    ) -> String {
        let id = format!("task-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let flag = Arc::new(AtomicBool::new(false));
        self.flags.lock().unwrap().insert(id.clone(), flag.clone());
        let flags = self.flags.clone();
        let task = id.clone();
        std::thread::spawn(move || {
            let log = |line: String| sink(TaskEvent::Output(TaskOutput { task: task.clone(), line }));
            let cancelled = || flag.load(Ordering::Relaxed);
            let result = work(&TaskCtx { log: &log, cancelled: &cancelled }).map_err(|e| format!("{e:#}"));
            flags.lock().unwrap().remove(&task);
            let result = if cancelled() { Err("Cancelled".to_string()) } else { result };
            finish(&sink, task, changes, result);
        });
        id
    }

    /// Stop a running task and its child processes.
    pub fn cancel(&self, id: &str) {
        if let Some(flag) = self.flags.lock().unwrap().get(id) {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(pid) = self.running.lock().unwrap().remove(id) {
            crate::servers::kill_pid_tree(pid);
        }
    }
}

/// Remove terminal color codes (`ESC [ ... m`) that some tools print even into a pipe.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Forward a process stream line by line. `\r` also ends a line (progress bars).
fn stream(src: impl Read + Send + 'static, sink: Sink, task: String) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(src);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf);
                    for line in text.split('\r').map(|l| l.trim_end_matches('\n')).filter(|l| !l.trim().is_empty()) {
                        sink(TaskEvent::Output(TaskOutput { task: task.clone(), line: strip_ansi(line) }));
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;
    use std::os::windows::process::CommandExt;

    /// Run `cmd` as a task; return (output lines, finished event).
    fn run(cmd: Command, cancel_after: Option<Duration>) -> (Vec<String>, TaskFinished) {
        let tasks = Tasks::default();
        let (tx, rx) = mpsc::channel::<TaskEvent>();
        let tx = Mutex::new(tx);
        let id = tasks.spawn_with(&[], cmd, None, Arc::new(move |e| {
            let _ = tx.lock().unwrap().send(e);
        }));
        if let Some(d) = cancel_after {
            std::thread::sleep(d);
            tasks.cancel(&id);
        }
        let mut lines = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(20)).expect("task did not finish") {
                TaskEvent::Output(o) => {
                    assert_eq!(o.task, id);
                    lines.push(o.line);
                }
                TaskEvent::Changed(what) => panic!("it named nothing, not {what:?}"),
                TaskEvent::Finished(f) => {
                    assert_eq!(f.task, id);
                    return (lines, f);
                }
            }
        }
    }

    /// The pings of `closing_the_job_...` (by their address: other tests ping too).
    fn pings() -> usize {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
        let mut sys = System::new().unwrap();
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always));
        let ping = |p: &&sysinfo::Process| p.name().eq_ignore_ascii_case("ping.exe") && p.cmd().iter().any(|a| a == "127.7.7.1");
        sys.processes().values().filter(ping).count()
    }

    #[test]
    fn closing_the_job_ends_what_a_cancel_cannot_find() {
        let job = Job::new().expect("job");
        let start = Instant::now();
        // The inner cmd ends at once, so its ping has no parent any more when Cancel is pressed.
        let script = "cmd /C start /b ping -n 20 127.7.7.1 >NUL & ping -n 20 127.0.0.1 >NUL";
        let ctx = TaskCtx { log: &|_| {}, cancelled: &|| start.elapsed() > Duration::from_secs(2) };
        assert_eq!(ctx.run_in(Some(&job), cmd(script)).unwrap_err().to_string(), "Cancelled");
        assert_eq!(pings(), 1, "the cancel found it: this test shows nothing");
        drop(job);
        let closed = Instant::now();
        while pings() > 0 {
            assert!(closed.elapsed() < Duration::from_secs(5), "ping outlived the job");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn cancellable_work_stops_when_cancelled() {
        let tasks = Tasks::default();
        let (tx, rx) = mpsc::channel::<TaskEvent>();
        let tx = Mutex::new(tx);
        let id = tasks.spawn_cancellable_with(
            &[],
            Arc::new(move |e| {
                let _ = tx.lock().unwrap().send(e);
            }),
            |ctx| {
                for i in 0..100 {
                    ctx.check()?;
                    (ctx.log)(format!("step {i}"));
                    std::thread::sleep(Duration::from_millis(50));
                }
                Ok(())
            },
        );
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        tasks.cancel(&id);
        let mut steps = 0;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).expect("task did not finish") {
                TaskEvent::Output(_) => steps += 1,
                TaskEvent::Changed(_) => {}
                TaskEvent::Finished(f) => {
                    assert!(!f.ok);
                    assert_eq!(f.error.as_deref(), Some("Cancelled"));
                    break;
                }
            }
        }
        assert!(steps < 20, "stopped early ({steps} steps)");
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    /// Run `script` inside cancellable work; returns (lines, error) after `cancel_after` or the end.
    fn run_in_work(script: &'static str, cancel_after: Option<Duration>) -> (Vec<String>, Option<String>) {
        let tasks = Tasks::default();
        let (tx, rx) = mpsc::channel::<TaskEvent>();
        let tx = Mutex::new(tx);
        let id = tasks.spawn_cancellable_with(
            &[],
            Arc::new(move |e| {
                let _ = tx.lock().unwrap().send(e);
            }),
            move |ctx| ctx.run(cmd(script)),
        );
        if let Some(d) = cancel_after {
            std::thread::sleep(d);
            tasks.cancel(&id);
        }
        let mut lines = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).expect("task did not finish") {
                TaskEvent::Output(o) => lines.push(o.line),
                TaskEvent::Changed(_) => {}
                TaskEvent::Finished(f) => return (lines, f.error),
            }
        }
    }

    #[test]
    fn work_runs_a_process() {
        let (lines, error) = run_in_work("echo one && echo two 1>&2", None);
        assert_eq!(error, None);
        assert!(lines.iter().any(|l| l.trim() == "one") && lines.iter().any(|l| l.trim() == "two"), "{lines:?}");
        let (_, error) = run_in_work("exit 3", None);
        assert_eq!(error.as_deref(), Some("exited with code 3"));
        // Its last line says why.
        let (_, error) = run_in_work("echo ERROR 1146: no such table 1>&2 && exit 1", None);
        assert_eq!(error.as_deref(), Some("exited with code 1: ERROR 1146: no such table"));
        let (_, error) = run_in_work("echo psql:a.sql:2: ERROR:  syntax error 1>&2 && echo LINE 1: THIS 1>&2 && echo ^^ 1>&2 && exit 3", None);
        assert_eq!(error.as_deref(), Some("exited with code 3: psql:a.sql:2: ERROR:  syntax error"));
    }

    #[test]
    fn work_process_is_killed_on_cancel() {
        let start = Instant::now();
        let (_, error) = run_in_work("ping -n 30 127.0.0.1", Some(Duration::from_millis(500)));
        assert_eq!(error.as_deref(), Some("Cancelled"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    fn cmd(script: &str) -> Command {
        let mut c = crate::proc::command("cmd");
        c.arg("/C").raw_arg(script);
        c
    }

    #[test]
    fn streams_output_and_succeeds() {
        let (lines, done) = run(cmd("echo hello& echo oops 1>&2"), None);
        assert!(done.ok, "{done:?}");
        assert!(lines.iter().any(|l| l.trim() == "hello"), "{lines:?}");
        assert!(lines.iter().any(|l| l.trim() == "oops"), "{lines:?}");
    }

    #[test]
    fn reports_failure() {
        let (_, done) = run(cmd("exit /b 3"), None);
        assert!(!done.ok);
        assert_eq!(done.error.as_deref(), Some("Failed (exit code 3)"));
    }

    #[test]
    fn verify_failure_fails_the_task() {
        let tasks = Tasks::default();
        let (tx, rx) = mpsc::channel::<TaskEvent>();
        let tx = Mutex::new(tx);
        tasks.spawn_with(
            &[],
            cmd("echo ok"),
            Some(Box::new(|| anyhow::bail!("version mismatch"))),
            Arc::new(move |e| {
                let _ = tx.lock().unwrap().send(e);
            }),
        );
        let done = loop {
            if let TaskEvent::Finished(f) = rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                break f;
            }
        };
        assert!(!done.ok);
        assert_eq!(done.error.as_deref(), Some("version mismatch"));
    }

    #[test]
    fn in_app_work_reports_lines_and_errors() {
        for (fail, ok) in [(false, true), (true, false)] {
            let tasks = Tasks::default();
            let (tx, rx) = mpsc::channel::<TaskEvent>();
            let tx = Mutex::new(tx);
            tasks.spawn_fn_with(
                &[],
                Arc::new(move |e| {
                    let _ = tx.lock().unwrap().send(e);
                }),
                move |log| {
                    log("step 1".into());
                    if fail { anyhow::bail!("boom") } else { Ok(()) }
                },
            );
            let mut lines = Vec::new();
            let done = loop {
                match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                    TaskEvent::Output(o) => lines.push(o.line),
                    TaskEvent::Changed(_) => {}
                    TaskEvent::Finished(f) => break f,
                }
            };
            assert_eq!(lines, vec!["step 1"]);
            assert_eq!(done.ok, ok);
        }
    }

    /// What a task reports besides its output, in order. `cancel`: stop it while it runs.
    fn reports(cancel: bool, start: impl FnOnce(&Tasks, Sink) -> String) -> Vec<TaskEvent> {
        let tasks = Tasks::default();
        let (tx, rx) = mpsc::channel::<TaskEvent>();
        let tx = Mutex::new(tx);
        let id = start(&tasks, Arc::new(move |e| {
            let _ = tx.lock().unwrap().send(e);
        }));
        if cancel {
            std::thread::sleep(Duration::from_millis(800));
            tasks.cancel(&id);
        }
        let mut seen = Vec::new();
        loop {
            let e = rx.recv_timeout(Duration::from_secs(20)).expect("task did not finish");
            let last = matches!(e, TaskEvent::Finished(_));
            if !matches!(e, TaskEvent::Output(_)) {
                seen.push(e);
            }
            if last {
                return seen;
            }
        }
    }

    #[test]
    fn a_task_says_what_it_changed_before_its_end() {
        const WHAT: &[Data] = &[Data::Versions, Data::Packages];
        // `error`: how the task's error starts (None: it is done).
        fn check(seen: &[TaskEvent], error: Option<&str>) {
            let [TaskEvent::Changed(what), TaskEvent::Finished(f)] = seen else { panic!("{seen:?}") };
            assert_eq!(*what, WHAT);
            assert_eq!(f.ok, error.is_none());
            assert!(f.error.as_deref().unwrap_or_default().starts_with(error.unwrap_or_default()), "{f:?}");
        }
        // A process: done, failed, never started, cancelled.
        check(&reports(false, |t, s| t.spawn_with(WHAT, cmd("echo ok"), None, s)), None);
        check(&reports(false, |t, s| t.spawn_with(WHAT, cmd("exit /b 3"), None, s)), Some("Failed (exit code 3)"));
        check(&reports(false, |t, s| t.spawn_with(WHAT, crate::proc::command("essenv-no-such-program"), None, s)), Some("Could not start"));
        check(&reports(true, |t, s| t.spawn_with(WHAT, cmd("ping -n 30 127.0.0.1"), None, s)), Some("Cancelled"));
        // In-app work: done, failed, cancelled.
        check(&reports(false, |t, s| t.spawn_fn_with(WHAT, s, |_| Ok(()))), None);
        check(&reports(false, |t, s| t.spawn_fn_with(WHAT, s, |_| anyhow::bail!("boom"))), Some("boom"));
        check(&reports(false, |t, s| t.spawn_cancellable_with(WHAT, s, |_| Ok(()))), None);
        check(&reports(false, |t, s| t.spawn_cancellable_with(WHAT, s, |_| anyhow::bail!("boom"))), Some("boom"));
        check(&reports(true, |t, s| t.spawn_cancellable_with(WHAT, s, |ctx| ctx.run(cmd("ping -n 30 127.0.0.1")))), Some("Cancelled"));
    }

    #[test]
    fn a_task_that_changes_nothing_only_ends() {
        let seen = reports(false, |t, s| t.spawn_fn_with(&[], s, |_| Ok(())));
        assert!(matches!(&seen[..], [TaskEvent::Finished(_)]), "{seen:?}");
    }

    #[test]
    fn cancel_stops_the_process() {
        let started = Instant::now();
        let (_, done) = run(cmd("ping -n 30 127.0.0.1"), Some(Duration::from_millis(800)));
        assert!(!done.ok);
        assert_eq!(done.error.as_deref(), Some("Cancelled"));
        assert!(started.elapsed() < Duration::from_secs(10), "took {:?}", started.elapsed());
    }
}
