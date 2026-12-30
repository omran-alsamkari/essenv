use std::path::PathBuf;
use std::sync::OnceLock;

use crate::runtime::Runtime;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Root folder for everything the app manages: `%LOCALAPPDATA%\Essenv`.
/// Resolved once; the old `Essenv` folder is moved there first (`migrate.rs`).
pub fn data_dir() -> PathBuf {
    DATA_DIR.get_or_init(|| resolve().0).clone()
}

/// Resolve the data folder at start-up and report what the move did (logged by the caller).
pub fn init() -> (PathBuf, crate::migrate::Outcome) {
    let (dir, outcome) = resolve();
    (DATA_DIR.get_or_init(|| dir).clone(), outcome)
}

fn resolve() -> (PathBuf, crate::migrate::Outcome) {
    let local = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    crate::migrate::data_dir(&local)
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.json")
}

pub fn downloads_dir() -> PathBuf {
    data_dir().join("downloads")
}

/// `%LOCALAPPDATA%\Essenv\versions\<runtime>`
pub fn versions_dir(rt: Runtime) -> PathBuf {
    data_dir().join("versions").join(rt.slug())
}

/// `%LOCALAPPDATA%\Essenv\versions\<runtime>\<version>`
///
/// Commands validate versions first; this is the backstop: an invalid version (e.g. `..\..\x`)
/// maps to a folder that never exists instead of a path outside the versions folder.
pub fn install_dir(rt: Runtime, version: &str) -> PathBuf {
    if crate::validate::is_version(version) {
        versions_dir(rt).join(version)
    } else {
        versions_dir(rt).join("_invalid_version_")
    }
}

/// Delete a whole install folder. It is first renamed next to itself: Windows refuses that while a
/// program runs from it or holds a file open, so an install in use fails with nothing deleted
/// instead of being left half-removed.
pub fn remove_folder(dir: &std::path::Path) -> anyhow::Result<()> {
    use anyhow::Context;
    if !dir.exists() {
        return Ok(());
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let doomed = dir.with_file_name(format!("{name}.removing"));
    let _ = std::fs::remove_dir_all(&doomed); // left over from an earlier try
    std::fs::rename(dir, &doomed).with_context(|| {
        format!("{} is in use. Close the programs using it (VS Code, terminals) and try again", dir.display())
    })?;
    std::fs::remove_dir_all(&doomed).with_context(|| format!("deleting {}", doomed.display()))
}

fn set_aside(dir: &std::path::Path) -> PathBuf {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dir.with_file_name(format!("{name}.old"))
}

/// Put back what `replace_folder` set aside, when that was cut short (Essenv closed meanwhile).
pub fn restore_replaced(dir: &std::path::Path) -> anyhow::Result<()> {
    let old = set_aside(dir);
    if old.exists() {
        remove_folder(dir)?;
        std::fs::rename(&old, dir)?;
    }
    Ok(())
}

/// Make the folder `dir` anew with `make`. What was there is set aside first (refused while in use)
/// and only deleted when `make` worked; when it fails it is put back.
pub fn replace_folder<T>(dir: &std::path::Path, make: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    use anyhow::Context;
    restore_replaced(dir)?;
    let old = set_aside(dir);
    if dir.exists() {
        std::fs::rename(dir, &old).with_context(|| format!("{} is in use. Close the programs using it and try again", dir.display()))?;
    }
    match make() {
        Ok(made) => {
            if let Err(e) = remove_folder(&old) {
                tracing::warn!("could not delete the replaced folder: {e:#}");
            }
            Ok(made)
        }
        Err(e) => {
            // A process that was just cancelled can hold its files a moment longer.
            let mut undone = remove_folder(dir).and_then(|_| restore_replaced(dir));
            for _ in 0..10 {
                if undone.is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                undone = remove_folder(dir).and_then(|_| restore_replaced(dir));
            }
            match undone {
                Ok(()) => Err(e),
                Err(u) => Err(e.context(format!("the old folder could not be put back ({u:#}): Essenv tries again when it starts"))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn replace_folder_keeps_the_old_one_until_the_new_one_works() {
        let base = std::env::temp_dir().join("essenv-replace-test");
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("tool");
        let write = |text: &str| -> anyhow::Result<()> {
            std::fs::create_dir_all(&dir)?;
            Ok(std::fs::write(dir.join("a.txt"), text)?)
        };
        let read = || std::fs::read_to_string(dir.join("a.txt")).ok();
        let fail = |text: &str| super::replace_folder(&dir, || { write(text)?; anyhow::bail!("no network") }).map(|_: ()| ()).unwrap_err().to_string();
        assert_eq!(fail("half"), "no network");
        assert!(!dir.exists(), "nothing there before: nothing left");
        super::replace_folder(&dir, || write("one")).unwrap();
        assert_eq!(fail("half"), "no network");
        assert_eq!(read().as_deref(), Some("one"), "the old one is back");
        super::replace_folder(&dir, || write("two")).unwrap();
        assert_eq!(read().as_deref(), Some("two"));
        // Closed half way: the old one is set aside, a part of the new one is there.
        std::fs::rename(&dir, base.join("tool.old")).unwrap();
        write("half").unwrap();
        super::restore_replaced(&dir).unwrap();
        assert_eq!(read().as_deref(), Some("two"));
        super::restore_replaced(&dir).unwrap();
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 1, "nothing left next to it");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn remove_folder_deletes_and_refuses_open_files() {
        let dir = std::env::temp_dir().join("essenv-remove-test").join("tool");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("a.txt"), "x").unwrap();
        {
            // An open file without delete sharing, like a running exe.
            use std::os::windows::fs::OpenOptionsExt;
            let _f = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("bin").join("a.txt")).unwrap();
            assert!(super::remove_folder(&dir).is_err());
            assert!(dir.join("bin").join("a.txt").is_file(), "nothing deleted while in use");
        }
        super::remove_folder(&dir).unwrap();
        assert!(!dir.exists());
        super::remove_folder(&dir).unwrap(); // already gone is fine
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
