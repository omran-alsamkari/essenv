//! Start Essenv with Windows: a value under the per-user Run key (no admin rights, no Task
//! Scheduler) that runs essenv.exe with `--startup`, which opens it hidden in the tray. Off by
//! default; switching it off deletes the value, and start-up drops a value whose exe is gone.

use std::path::{Path, PathBuf};

use serde::Serialize;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Essenv";
/// The argument the Run key passes: open hidden in the tray.
pub const FLAG: &str = "--startup";

/// The Run key's value for `exe`.
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\" {FLAG}", exe.display())
}

/// The exe a Run-key value starts, when the value is Essenv's: a (quoted) path to an `essenv.exe`
/// followed by `--startup`. Anything else (another app's value under the same name) is not ours.
pub fn exe_of(value: &str) -> Option<PathBuf> {
    let value = value.trim();
    let (exe, rest) = match value.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => value.split_once(' ')?,
    };
    let exe = PathBuf::from(exe);
    let named = exe.file_name()?.to_str()?.eq_ignore_ascii_case("essenv.exe");
    (named && rest.split_whitespace().any(|a| a == FLAG)).then_some(exe)
}

/// Whether Essenv starts with Windows, and with which exe.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct AutostartStatus {
    /// The Run key starts an essenv.exe.
    pub enabled: bool,
    /// The exe it starts.
    pub exe: Option<String>,
    /// That exe is this one (a value for another copy, e.g. a debug build, is switched over by
    /// switching on again).
    pub this_exe: bool,
}

fn current_exe() -> anyhow::Result<PathBuf> {
    Ok(std::env::current_exe()?)
}

fn read() -> Option<String> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ).ok()?;
    key.get_value::<String, _>(VALUE).ok()
}

pub fn status() -> AutostartStatus {
    let exe = read().as_deref().and_then(exe_of);
    let this_exe = match (&exe, current_exe()) {
        (Some(e), Ok(me)) => e.to_string_lossy().eq_ignore_ascii_case(&me.to_string_lossy()),
        _ => false,
    };
    AutostartStatus { enabled: exe.is_some(), exe: exe.map(|e| e.display().to_string()), this_exe }
}

/// On: the Run key starts this exe with `--startup`. Off: Essenv's value is deleted (another app's
/// value under the same name is left alone).
pub fn set(on: bool) -> anyhow::Result<AutostartStatus> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
    if on {
        let line = command_line(&current_exe()?);
        key.set_value(VALUE, &line)?;
        tracing::info!("start with Windows: on ({line})");
    } else if read().as_deref().and_then(exe_of).is_some() {
        key.delete_value(VALUE)?;
        tracing::info!("start with Windows: off");
    }
    Ok(status())
}

/// At start-up: drop Essenv's value when the exe it starts no longer exists.
pub fn forget_if_removed() {
    let Some(exe) = read().as_deref().and_then(exe_of) else { return };
    if exe.exists() {
        return;
    }
    let removed = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
        .and_then(|k| k.delete_value(VALUE));
    tracing::info!("start with Windows: {} is gone, Run value removed ({removed:?})", exe.display());
}

/// Whether this run was started by the Run key (`--startup`).
pub fn started_by_windows(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a == FLAG)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_built_and_recognised() {
        let exe = Path::new(r"C:\Users\A B\AppData\Local\Essenv App\essenv.exe");
        let line = command_line(exe);
        assert_eq!(line, r#""C:\Users\A B\AppData\Local\Essenv App\essenv.exe" --startup"#);
        assert_eq!(exe_of(&line).as_deref(), Some(exe));
        // Unquoted without spaces, other case.
        assert_eq!(exe_of(r"C:\x\ESSENV.EXE --startup").as_deref(), Some(Path::new(r"C:\x\ESSENV.EXE")));
        // Not ours: another exe, no flag, nothing after the quote.
        assert_eq!(exe_of(r#""C:\x\other.exe" --startup"#), None);
        assert_eq!(exe_of(r#""C:\x\essenv.exe""#), None);
        assert_eq!(exe_of(r#""C:\x\essenv.exe" --hidden"#), None);
        assert_eq!(exe_of(""), None);
        assert_eq!(exe_of(r#""C:\x\essenv.exe"#), None);
    }

    #[test]
    fn startup_flag() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(started_by_windows(&args(&["essenv.exe", "--startup"])));
        assert!(!started_by_windows(&args(&["essenv.exe"])));
        assert!(!started_by_windows(&args(&["--startup"])));
    }
}
