//! Putting the default PHP / Node / Java version on the user's PATH (HKCU\Environment).


use anyhow::Result;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

use crate::paths;
use crate::runtime::{self, Runtime};

/// Remove any Essenv-managed entry for `rt` from the user PATH and, if
/// `version` is given, prepend that version's folder.
pub fn set_default(rt: Runtime, version: Option<&str>) -> Result<()> {
    let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
    let current: String = env.get_value("Path").unwrap_or_default();

    let managed_root = paths::versions_dir(rt).to_string_lossy().into_owned();
    let entries = version.map(|v| default_entries(rt, v)).unwrap_or_default();
    let new_path = default_path(&current, &managed_root, &entries);

    let mut changed = false;
    if new_path != current {
        set_expand_sz(&env, "Path", &new_path)?;
        tracing::info!("user PATH: default {} is now {}", rt.name(), version.unwrap_or("(none)"));
        changed = true;
    }
    if rt == Runtime::Java {
        changed |= set_java_home(&env, version)?;
    }
    if rt == Runtime::Flutter {
        changed |= set_pub_cache(&env, version)?;
    }
    if rt == Runtime::Go {
        changed |= go_vars(&env, version)?;
    }
    if changed {
        broadcast_env_change();
    }
    Ok(())
}

/// The PATH folders of one default version, in order. Node.js zip builds keep `npm install -g`
/// packages inside the version folder (npm's global prefix on Windows is node.exe's folder), so its
/// one entry also covers their commands.
fn default_entries(rt: Runtime, version: &str) -> Vec<String> {
    let dir = runtime::bin_dir(rt, version);
    let mut out = vec![dir.to_string_lossy().into_owned()];
    match rt {
        // pip.exe and commands from `pip install` live in Scripts.
        Runtime::Python => out.push(dir.join("Scripts").to_string_lossy().into_owned()),
        // Commands from `composer global require` of this PHP version (per-version COMPOSER_HOME).
        Runtime::Php => out.push(crate::composer::bin_dir(version).to_string_lossy().into_owned()),
        // Commands from `dart pub global activate` of this version (per-version PUB_CACHE).
        Runtime::Flutter => out.push(crate::pub_global::bin_dir(version).to_string_lossy().into_owned()),
        // Commands from `go install` of this version (per-version GOBIN).
        Runtime::Go => out.push(crate::go::gobin(version).to_string_lossy().into_owned()),
        _ => {}
    }
    out
}

/// The user PATH with every entry under `managed_root` (any version of the runtime) taken out and
/// `entries` put first. Other entries keep their order.
fn default_path(current: &str, managed_root: &str, entries: &[String]) -> String {
    let root = managed_root.to_lowercase();
    let mut parts: Vec<String> = entries.to_vec();
    parts.extend(
        current
            .split(';')
            .filter(|p| !p.trim().is_empty() && !p.to_lowercase().starts_with(&root))
            .map(str::to_string),
    );
    parts.join(";")
}

/// What to do with a variable Essenv manages (JAVA_HOME, PUB_CACHE).
#[derive(Debug, PartialEq, Eq)]
enum VarChange {
    Keep,
    Set(String),
    Delete,
}

/// A variable that is someone else's (pointing outside `managed_root`) is never touched; an unset
/// or Essenv-managed one follows `wanted` (None deletes it).
fn managed_var_change(current: Option<&str>, managed_root: &str, wanted: Option<String>) -> VarChange {
    let ours = current.is_none_or(|c| c.to_lowercase().starts_with(&managed_root.to_lowercase()));
    match (ours, wanted) {
        (false, _) => VarChange::Keep,
        (true, Some(w)) if current == Some(w.as_str()) => VarChange::Keep,
        (true, Some(w)) => VarChange::Set(w),
        (true, None) if current.is_some() => VarChange::Delete,
        (true, None) => VarChange::Keep,
    }
}

fn apply_var_change(env: &RegKey, name: &str, change: VarChange) -> Result<bool> {
    match change {
        VarChange::Keep => Ok(false),
        VarChange::Set(v) => {
            env.set_value(name, &v)?;
            Ok(true)
        }
        VarChange::Delete => {
            env.delete_value(name)?;
            Ok(true)
        }
    }
}

/// Point PUB_CACHE at the default Flutter version's Dart cache, so `dart pub global` in a terminal
/// uses that version's packages. Only touches PUB_CACHE if it is unset or already managed by Essenv.
fn set_pub_cache(env: &RegKey, version: Option<&str>) -> Result<bool> {
    let current: Option<String> = env.get_value("PUB_CACHE").ok();
    let root = paths::versions_dir(Runtime::Flutter).to_string_lossy().into_owned();
    let wanted = version.map(|v| crate::pub_global::cache(v).to_string_lossy().into_owned());
    apply_var_change(env, "PUB_CACHE", managed_var_change(current.as_deref(), &root, wanted))
}

/// Go's GOPATH / GOCACHE / GOBIN / GOTOOLCHAIN for the default `version` (None: removed), see
/// `go::var_changes`.
fn go_vars(env: &RegKey, version: Option<&str>) -> Result<bool> {
    let mut changed = false;
    for (name, change) in crate::go::var_changes(|n| env.get_value::<String, _>(n).ok(), version) {
        let this = match change {
            crate::go::VarChange::Keep => false,
            crate::go::VarChange::Set(v) => apply_var_change(env, name, VarChange::Set(v))?,
            crate::go::VarChange::Delete => apply_var_change(env, name, VarChange::Delete)?,
        };
        if this {
            tracing::info!("user {name} updated for Go");
        }
        changed |= this;
    }
    Ok(changed)
}

/// Point JAVA_HOME at the default JDK (Maven, Gradle and IDEs read it).
/// Only touches JAVA_HOME if it is unset or already managed by Essenv.
fn set_java_home(env: &RegKey, version: Option<&str>) -> Result<bool> {
    let current: Option<String> = env.get_value("JAVA_HOME").ok();
    let root = paths::versions_dir(Runtime::Java).to_string_lossy().into_owned();
    let wanted = version.map(|v| paths::install_dir(Runtime::Java, v).to_string_lossy().into_owned());
    apply_var_change(env, "JAVA_HOME", managed_var_change(current.as_deref(), &root, wanted))
}

/// Append `dir` to the user PATH if it is not there yet (for tools like Composer).
pub fn ensure_on_path(dir: &std::path::Path) -> Result<()> {
    let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
    let current: String = env.get_value("Path").unwrap_or_default();
    let entry = dir.to_string_lossy().into_owned();
    let present = current
        .split(';')
        .any(|p| p.trim().trim_end_matches('\\').eq_ignore_ascii_case(entry.trim_end_matches('\\')));
    if present {
        return Ok(());
    }
    let new_path = if current.trim().is_empty() {
        entry
    } else {
        format!("{};{entry}", current.trim_end_matches(';'))
    };
    set_expand_sz(&env, "Path", &new_path)?;
    tracing::info!("user PATH: added {}", dir.display());
    broadcast_env_change();
    Ok(())
}

/// A user environment variable (HKCU\Environment), if set.
pub fn user_var(name: &str) -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey("Environment").ok()?.get_value(name).ok()
}

/// Set a user environment variable (e.g. ANDROID_HOME) and tell new terminals.
pub fn set_user_var(name: &str, value: &str) -> Result<()> {
    let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
    if user_var(name).as_deref() == Some(value) {
        return Ok(());
    }
    env.set_value(name, &value)?;
    tracing::info!("user {name} set to {value}");
    broadcast_env_change();
    Ok(())
}

/// Delete a user environment variable, but only when it still holds `value` (Essenv's own folder):
/// a variable the user pointed elsewhere is left alone.
pub fn remove_user_var_if(name: &str, value: &str) -> Result<()> {
    let norm = |p: &str| p.trim().trim_end_matches('\\').to_lowercase();
    match user_var(name) {
        Some(v) if norm(&v) == norm(value) => {
            let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
            env.delete_value(name)?;
            tracing::info!("user {name} removed");
            broadcast_env_change();
        }
        _ => {}
    }
    Ok(())
}

/// Put `dirs` first on the user PATH, in this order (moving them if they are already there), so
/// they win over other copies of the same tools.
pub fn prepend_to_path(dirs: &[std::path::PathBuf]) -> Result<()> {
    let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
    let current: String = env.get_value("Path").unwrap_or_default();
    let new_path = prepend(&current, &dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect::<Vec<_>>());
    if new_path != current {
        set_expand_sz(&env, "Path", &new_path)?;
        tracing::info!("user PATH: put first {}", dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", "));
        broadcast_env_change();
    }
    Ok(())
}

fn prepend(current: &str, first: &[String]) -> String {
    let norm = |p: &str| p.trim().trim_end_matches('\\').to_lowercase();
    let wanted: Vec<String> = first.iter().map(|d| norm(d)).collect();
    let mut parts: Vec<String> = first.to_vec();
    parts.extend(current.split(';').filter(|p| !p.trim().is_empty() && !wanted.contains(&norm(p))).map(str::to_string));
    parts.join(";")
}

#[cfg(test)]
mod tests {
    #[test]
    fn prepend_moves_entries_to_the_front() {
        let first = vec![r"C:\E\platform-tools".to_string(), r"C:\E\cmdline-tools\latest\bin".to_string()];
        assert_eq!(
            super::prepend(r"C:\Windows;c:\e\platform-tools\;C:\Other;", &first),
            r"C:\E\platform-tools;C:\E\cmdline-tools\latest\bin;C:\Windows;C:\Other"
        );
    }
}

/// Remove `dir` from the user PATH if it is there.
pub fn remove_from_path(dir: &std::path::Path) -> Result<()> {
    let env = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)?;
    let current: String = env.get_value("Path").unwrap_or_default();
    let entry = dir.to_string_lossy();
    let same = |p: &str| p.trim().trim_end_matches('\\').eq_ignore_ascii_case(entry.trim_end_matches('\\'));
    if !current.split(';').any(same) {
        return Ok(());
    }
    let new_path: Vec<&str> = current.split(';').filter(|p| !p.trim().is_empty() && !same(p)).collect();
    set_expand_sz(&env, "Path", &new_path.join(";"))?;
    tracing::info!("user PATH: removed {}", dir.display());
    broadcast_env_change();
    Ok(())
}

/// Replace the user PATH (kept as REG_EXPAND_SZ so `%VAR%` entries keep working).
pub fn write_path(key: &RegKey, value: &str) -> Result<()> {
    set_expand_sz(key, "Path", value)
}

fn set_expand_sz(key: &RegKey, name: &str, value: &str) -> Result<()> {
    let bytes: Vec<u8> = value
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    key.set_raw_value(
        name,
        &winreg::RegValue {
            bytes: bytes.into(),
            vtype: winreg::enums::RegType::REG_EXPAND_SZ,
        },
    )?;
    Ok(())
}

/// Tell Explorer (and newly opened terminals) that the environment changed.
pub fn broadcast_env_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let param: Vec<u16> = "Environment\0".encode_utf16().collect();
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            2000,
            std::ptr::null_mut(),
        );
    }
}

#[cfg(test)]
mod var_tests {
    #[test]
    fn removes_a_var_only_when_it_matches() {
        let name = "ESSENV_TEST_VAR";
        super::set_user_var(name, r"C:\Essenv\x").unwrap();
        super::remove_user_var_if(name, r"C:\Other").unwrap();
        assert!(super::user_var(name).is_some(), "different value is kept");
        super::remove_user_var_if(name, r"c:\essenv\x\").unwrap();
        assert_eq!(super::user_var(name), None);
    }
}

#[cfg(test)]
mod default_tests {
    use super::{VarChange, default_entries, default_path, managed_var_change};
    use crate::paths;
    use crate::runtime::Runtime;

    fn root(rt: Runtime) -> String {
        paths::versions_dir(rt).to_string_lossy().into_owned()
    }

    #[test]
    fn each_runtime_puts_its_own_folders_first() {
        let bin = |rt, v| crate::runtime::bin_dir(rt, v).to_string_lossy().into_owned();
        assert_eq!(default_entries(Runtime::Node, "22.1.0"), [bin(Runtime::Node, "22.1.0")]);
        let py = default_entries(Runtime::Python, "3.13.1");
        assert_eq!(py.len(), 2);
        assert!(py[1].ends_with("Scripts"), "{py:?}");
        let php = default_entries(Runtime::Php, "8.4.1");
        assert_eq!(php[1], crate::composer::bin_dir("8.4.1").to_string_lossy());
        let flutter = default_entries(Runtime::Flutter, "3.50.2");
        assert_eq!(flutter[1], crate::pub_global::bin_dir("3.50.2").to_string_lossy());
    }

    #[test]
    fn switching_the_default_replaces_the_old_version() {
        let r = root(Runtime::Node);
        let current = format!(r"C:\Windows;{r}\20.0.0;C:\Tools;{}\20.0.0", r.to_uppercase());
        let new = default_path(&current, &r, &[format!(r"{r}\22.1.0")]);
        assert_eq!(new, format!(r"{r}\22.1.0;C:\Windows;C:\Tools"));
    }

    #[test]
    fn clearing_the_default_keeps_the_users_entries() {
        let r = root(Runtime::Php);
        let current = format!(r"{r}\8.4.1;{r}\8.4.1\composer;;C:\php-own\bin;C:\Windows");
        assert_eq!(default_path(&current, &r, &[]), r"C:\php-own\bin;C:\Windows");
        // Other runtimes' Essenv entries stay.
        let node = format!(r"{}\22.1.0", root(Runtime::Node));
        assert_eq!(default_path(&format!(r"{node};{r}\8.4.1"), &r, &[]), node);
    }

    #[test]
    fn managed_variables_never_take_over_someone_elses() {
        let r = root(Runtime::Java);
        let ours = format!(r"{r}\17.0.1");
        let next = format!(r"{r}\21.0.5");
        // Unset: set it.
        assert_eq!(managed_var_change(None, &r, Some(next.clone())), VarChange::Set(next.clone()));
        // Essenv's (any case): switch it, or keep it when it is already right.
        assert_eq!(managed_var_change(Some(&ours.to_uppercase()), &r, Some(next.clone())), VarChange::Set(next.clone()));
        assert_eq!(managed_var_change(Some(&next), &r, Some(next.clone())), VarChange::Keep);
        // Cleared: delete only Essenv's.
        assert_eq!(managed_var_change(Some(&ours), &r, None), VarChange::Delete);
        assert_eq!(managed_var_change(None, &r, None), VarChange::Keep);
        // Someone else's JDK: never touched.
        let other = r"C:\Program Files\Java\jdk-17";
        assert_eq!(managed_var_change(Some(other), &r, Some(next)), VarChange::Keep);
        assert_eq!(managed_var_change(Some(other), &r, None), VarChange::Keep);
    }
}
