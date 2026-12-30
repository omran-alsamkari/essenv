//! App log: `%LOCALAPPDATA%\Essenv\logs\essenv.log.<date>`, one file per day, the last 7 kept.
//!
//! Logged: start-up, failed commands (kind + message), installs, tasks, project start/stop, PATH
//! changes. Never logged: the contents of settings files (php.ini, auth.json tokens, .npmrc, ...).
//!
//! A crash also writes `logs/last-crash.txt`, which the Settings page shows.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tracing_appender::rolling::{Builder, Rotation};

use crate::paths;

const CRASH_FILE: &str = "last-crash.txt";

pub fn logs_dir() -> PathBuf {
    paths::data_dir().join("logs")
}

/// Write down why Essenv crashes. A panic in any thread ends the release build at once
/// (`panic = "abort"`), and without a console nobody would see its message.
pub fn log_crashes(dir: PathBuf) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let thread = std::thread::current();
        let text = format!("Essenv {} crashed in thread '{}'\n{panic}\n", env!("CARGO_PKG_VERSION"), thread.name().unwrap_or("unnamed"));
        // The file first: the log could be what failed.
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(CRASH_FILE), &text);
        tracing::error!("{}", text.trim_end().replace('\n', ": "));
        before(panic);
    }));
}

/// The last crash of Essenv.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct Crash {
    /// Unix time in milliseconds.
    pub at: f64,
    pub text: String,
}

pub fn last_crash(dir: &Path) -> Option<Crash> {
    let file = dir.join(CRASH_FILE);
    let text = String::from_utf8_lossy(&std::fs::read(&file).ok()?).trim_end().to_string();
    let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(Crash { at: at.as_millis() as f64, text })
}

/// The user has seen it.
pub fn forget_crash(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(dir.join(CRASH_FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Start logging to the rolling file. Failing to set up logging never stops the app.
pub fn init() {
    let Ok(appender) = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("essenv.log")
        .max_log_files(7)
        .build(logs_dir())
    else {
        return;
    };
    // Written straight to the file (no background writer): the app can end with process::exit
    // (tray Quit), which would drop the lines still queued. Essenv logs a few lines a minute.
    let _ = tracing_subscriber::fmt()
        .with_writer(appender)
        .with_ansi(false)
        .with_target(false)
        .with_max_level(tracing::Level::INFO)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = "ESSENV_TEST_CRASH_DIR";

    /// Runs in a process of its own, started by the test below: the hook is for the whole process.
    #[test]
    #[ignore = "crashes on purpose"]
    fn crashing_child() {
        let Some(dir) = std::env::var_os(DIR) else { return };
        log_crashes(PathBuf::from(dir));
        let _ = std::thread::Builder::new().name("worker".into()).spawn(|| panic!("the sky fell")).unwrap().join();
    }

    #[test]
    fn a_crash_is_written_down() {
        let dir = std::env::temp_dir().join("essenv-crash-test");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(last_crash(&dir).is_none());
        let run = crate::proc::command(std::env::current_exe().unwrap())
            .args(["--exact", "logging::tests::crashing_child", "--include-ignored"])
            .env(DIR, &dir)
            .output()
            .unwrap();
        let crash = last_crash(&dir).unwrap_or_else(|| panic!("nothing written: {}", String::from_utf8_lossy(&run.stdout)));
        assert!(crash.text.contains("thread 'worker'") && crash.text.contains("the sky fell"), "{}", crash.text);
        assert!(crash.text.contains("logging.rs:"), "it says where: {}", crash.text);
        assert!(crash.at > 1.7e12, "{}", crash.at);
        forget_crash(&dir).unwrap();
        assert!(last_crash(&dir).is_none());
        forget_crash(&dir).unwrap(); // already gone
        let _ = std::fs::remove_dir_all(&dir);
    }
}
