//! One-time move from the old name (RustEnv) to Essenv, run at start-up before anything else.
//!
//! - `%LOCALAPPDATA%\RustEnv` is renamed to `%LOCALAPPDATA%\Essenv` (same disk, so it is instant).
//! - A junction `RustEnv -> Essenv` is left behind: files written by other tools keep old absolute
//!   paths (pip / uv command launchers, venvs' pyvenv.cfg), and they keep working through it.
//! - User PATH entries and JAVA_HOME that point into the old folder are rewritten, and so are the
//!   paths in each PHP version's php.ini.
//! - The WebView data folder (theme choice) moves to the new app identifier.
//!
//! If the old folder is in use (a program still runs from it), nothing is moved and the app keeps
//! using the old folder for this run; the move is tried again on the next start.

use std::path::{Path, PathBuf};

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

use crate::proc;

const OLD_NAME: &str = "RustEnv";
const NEW_NAME: &str = "Essenv";
const OLD_WEBVIEW: &str = "com.rustenv.react";
const NEW_WEBVIEW: &str = "com.essenv.desktop";

/// What happened, logged once logging is up (logging lives in the data folder, so it starts after).
pub enum Outcome {
    Nothing,
    Moved,
    Failed(String),
}

/// Pick the data folder, moving the old one first if needed. Returns the folder to use.
pub fn data_dir(local: &Path) -> (PathBuf, Outcome) {
    let old = local.join(OLD_NAME);
    let new = local.join(NEW_NAME);
    move_webview(local);
    // Already moved (the old name is then a junction, or gone), or a fresh install.
    if new.exists() || !is_real_dir(&old) {
        // Entries with the old folder can come back (e.g. an old build ran once): keep PATH tidy.
        let _ = tidy_user_path(&old.to_string_lossy(), &new.to_string_lossy());
        return (new, Outcome::Nothing);
    }
    if let Err(e) = std::fs::rename(&old, &new) {
        return (old, Outcome::Failed(e.to_string()));
    }
    let _ = junction(&old, &new);
    let (from, to) = (old.to_string_lossy().into_owned(), new.to_string_lossy().into_owned());
    let _ = fix_environment(&from, &to);
    fix_php_ini(&new, &from, &to);
    (new, Outcome::Moved)
}

pub fn log(outcome: &Outcome, dir: &Path) {
    match outcome {
        Outcome::Nothing => {}
        Outcome::Moved => tracing::info!("moved the data folder from {OLD_NAME} to {}", dir.display()),
        Outcome::Failed(e) => {
            tracing::warn!("could not move the data folder from {OLD_NAME} (in use?): {e}; using {}", dir.display())
        }
    }
}

/// A real folder, not the junction left by an earlier move.
fn is_real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink() && !is_junction(&m))
}

fn is_junction(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// `mklink /J` needs no administrator rights (unlike symbolic links).
fn junction(link: &Path, target: &Path) -> std::io::Result<()> {
    proc::command("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .output()
        .map(|_| ())
}

/// Replace a leading `from` (case-insensitive) with `to`.
fn rebase(value: &str, from: &str, to: &str) -> Option<String> {
    let lower = value.trim().to_lowercase();
    let prefix = from.to_lowercase();
    let rest = lower.strip_prefix(&prefix)?;
    if !(rest.is_empty() || rest.starts_with('\\')) {
        return None; // e.g. "RustEnvOther"
    }
    Some(format!("{to}{}", &value.trim()[from.len()..]))
}

fn fix_environment(from: &str, to: &str) -> anyhow::Result<()> {
    let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
    let path: String = env.get_value("Path").unwrap_or_default();
    let new_path = rewrite_path(&path, from, to);
    if new_path != path {
        crate::envpath::write_path(&env, &new_path)?;
    }
    if let Some(home) = env.get_value::<String, _>("JAVA_HOME").ok().and_then(|h| rebase(&h, from, to)) {
        env.set_value("JAVA_HOME", &home)?;
    }
    crate::envpath::broadcast_env_change();
    Ok(())
}

fn rewrite_path(path: &str, from: &str, to: &str) -> String {
    path.split(';').map(|p| rebase(p, from, to).unwrap_or_else(|| p.to_string())).collect::<Vec<_>>().join(";")
}

/// Old-folder entries rewritten to the new folder, then duplicates dropped (the first one stays,
/// so the order of what wins is kept).
fn tidy_path(path: &str, from: &str, to: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    rewrite_path(path, from, to)
        .split(';')
        .filter(|p| p.trim().is_empty() || seen.insert(p.trim().trim_end_matches('\\').to_lowercase()))
        .collect::<Vec<_>>()
        .join(";")
}

/// Run on every start after the move; writes the user PATH only when something changes.
fn tidy_user_path(from: &str, to: &str) -> anyhow::Result<()> {
    let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
    let path: String = env.get_value("Path").unwrap_or_default();
    let tidy = tidy_path(&path, from, to);
    if tidy != path {
        crate::envpath::write_path(&env, &tidy)?;
        crate::envpath::broadcast_env_change();
    }
    Ok(())
}

/// php.ini holds absolute paths (error log, CA certificate).
fn fix_php_ini(root: &Path, from: &str, to: &str) {
    let Ok(versions) = std::fs::read_dir(root.join("versions").join("php")) else {
        return;
    };
    for v in versions.flatten() {
        let ini = v.path().join("php.ini");
        if let Ok(text) = std::fs::read_to_string(&ini) {
            if text.contains(from) {
                let _ = std::fs::write(&ini, text.replace(from, to));
            }
        }
    }
}

/// WebView2 keeps its storage (the theme choice) in `%LOCALAPPDATA%\<identifier>`.
fn move_webview(local: &Path) {
    let (old, new) = (local.join(OLD_WEBVIEW), local.join(NEW_WEBVIEW));
    if old.is_dir() && !new.exists() {
        let _ = std::fs::rename(old, new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_only_entries_inside_the_old_folder() {
        let from = r"C:\Users\me\AppData\Local\RustEnv";
        let to = r"C:\Users\me\AppData\Local\Essenv";
        let path = r"c:\users\me\appdata\local\rustenv\versions\node\24.1.0;C:\Windows;C:\Users\me\AppData\Local\RustEnvOther;C:\Users\me\AppData\Local\RustEnv\uv";
        assert_eq!(
            rewrite_path(path, from, to),
            r"C:\Users\me\AppData\Local\Essenv\versions\node\24.1.0;C:\Windows;C:\Users\me\AppData\Local\RustEnvOther;C:\Users\me\AppData\Local\Essenv\uv"
        );
    }

    #[test]
    fn tidies_old_entries_and_duplicates() {
        let from = r"C:\Users\me\AppData\Local\RustEnv";
        let to = r"C:\Users\me\AppData\Local\Essenv";
        let path = r"C:\Users\me\AppData\Local\Essenv\php\7.3;C:\Users\me\AppData\Local\Essenv\rust\cargo\bin;C:\Users\me\AppData\Local\RustEnv\php\7.3;C:\Users\me\AppData\Local\RustEnv\node\;C:\Windows";
        assert_eq!(
            tidy_path(path, from, to),
            r"C:\Users\me\AppData\Local\Essenv\php\7.3;C:\Users\me\AppData\Local\Essenv\rust\cargo\bin;C:\Users\me\AppData\Local\Essenv\node\;C:\Windows"
        );
        let clean = r"C:\a;C:\b";
        assert_eq!(tidy_path(clean, from, to), clean);
    }

    #[test]
    fn moves_the_folder_and_leaves_a_junction() {
        let local = std::env::temp_dir().join("essenv-migrate-test");
        let _ = std::fs::remove_dir_all(&local);
        std::fs::create_dir_all(local.join(OLD_NAME).join("versions")).unwrap();
        std::fs::write(local.join(OLD_NAME).join("config.json"), "{}").unwrap();

        let old = local.join(OLD_NAME);
        let new = local.join(NEW_NAME);
        std::fs::rename(&old, &new).unwrap();
        junction(&old, &new).unwrap();
        assert!(new.join("config.json").is_file());
        assert!(old.join("config.json").is_file(), "old path works through the junction");
        assert!(!is_real_dir(&old));
        // A second start does nothing.
        let (dir, outcome) = data_dir(&local);
        assert_eq!(dir, new);
        assert!(matches!(outcome, Outcome::Nothing));
        let _ = std::fs::remove_dir(&old);
        let _ = std::fs::remove_dir_all(&local);
    }
}
