//! What every database server shares: name checks and SQL quoting, the stamp of the version that
//! made the data folder, the admin password kept encrypted for the Windows user (DPAPI), and the
//! size of the data folder over time (the Disk tile and chart of the Stats tab).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

/// A database or user name Essenv accepts: letters, digits and `_`, at most 64 (MySQL's limit).
pub fn check_name(kind: &str, name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 64 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("A {kind} name is 1 to 64 letters, digits or _ (got \"{name}\")");
    }
    Ok(())
}

/// A password Essenv accepts: 1 to 128 characters, no control characters (no line breaks).
pub fn check_password(password: &str) -> Result<()> {
    if password.is_empty() || password.chars().count() > 128 || password.chars().any(char::is_control) {
        bail!("A password is 1 to 128 characters, without line breaks or control characters");
    }
    Ok(())
}

/// An admin password for a server whose own tools read it from the environment in the PC's code page
/// (PostgreSQL's and MySQL's; MariaDB's and mongosh read Unicode): any other character arrives
/// changed, and Essenv could not log in again, not even to remove it.
pub fn check_ascii_password(server: &str, password: &str) -> Result<()> {
    check_password(password)?;
    if !password.is_ascii() {
        bail!("{server}'s own tools only take a root password of English letters, digits and symbols on Windows");
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Database {
    pub name: String,
    /// Data and indexes, in bytes (the server's own estimate).
    pub size: f64,
    pub tables: u32,
    /// The server's own (mysql, information_schema, ...): cannot be dropped.
    pub system: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct DbUser {
    pub name: String,
    /// Where it may connect from (`%`: anywhere, which is only this PC since the server listens on 127.0.0.1).
    pub host: String,
    /// Databases it has all rights on.
    pub databases: Vec<String>,
    /// Made by the server (root, mariadb.sys, mysql.sys, postgres): cannot be dropped.
    pub builtin: bool,
}


/// A string literal for MySQL / MariaDB SQL: `'it''s'` with backslashes doubled.
pub fn sql_string(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''"))
}

/// A string literal for PostgreSQL (`standard_conforming_strings` is on: a backslash is just a
/// backslash, only `'` is doubled).
pub fn pg_string(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The version that created a data folder, from its `essenv-version.txt`.
pub fn data_version(data: &Path) -> Option<String> {
    std::fs::read_to_string(data.join("essenv-version.txt")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn set_data_version(data: &Path, version: &str) -> Result<()> {
    std::fs::write(data.join("essenv-version.txt"), version).context("writing essenv-version.txt")
}

/// What starting `version` on data made by `made_by` means.
#[derive(Debug, PartialEq, Eq)]
pub enum DataCheck {
    Same,
    /// The data is older: the server upgrades it after it started.
    Upgrade,
    /// The data is newer: an older server must not open it.
    TooNew,
}

pub fn compare_data(made_by: &str, version: &str) -> DataCheck {
    use crate::runtime::version_key;
    match version_key(version).cmp(&version_key(made_by)) {
        std::cmp::Ordering::Equal => DataCheck::Same,
        std::cmp::Ordering::Greater => DataCheck::Upgrade,
        std::cmp::Ordering::Less => DataCheck::TooNew,
    }
}

// ------------------------------------------------------------------ admin password (DPAPI)

/// Encrypt for the current Windows user (only this user on this PC can decrypt it).
fn protect(data: &[u8]) -> Result<Vec<u8>> {
    dpapi(data, true)
}

fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    dpapi(data, false)
}

fn dpapi(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: `input` points to `data` for the call; `out` is filled by Windows and freed below.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 {
        bail!("Windows could not {} the password: {}", if encrypt { "encrypt" } else { "decrypt" }, std::io::Error::last_os_error());
    }
    // SAFETY: Windows returned `cbData` bytes at `pbData`, allocated with LocalAlloc.
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Ok(bytes)
}

/// The admin password saved in `file` (None: no password set).
pub fn read_password(file: &Path) -> Option<String> {
    let data = std::fs::read(file).ok()?;
    match unprotect(&data).map(String::from_utf8) {
        Ok(Ok(p)) => Some(p),
        _ => {
            tracing::warn!("cannot decrypt {} (made by another Windows user?)", file.display());
            None
        }
    }
}

/// Save (Some) or forget (None) the admin password.
pub fn write_password(file: &Path, password: Option<&str>) -> Result<()> {
    match password {
        Some(p) => std::fs::write(file, protect(p.as_bytes())?).with_context(|| format!("writing {}", file.display())),
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        },
    }
}

// ------------------------------------------------------------------ export / import

/// Export a database into `file` (a `.sql` the user picked): `dump(part)` writes `<file>.part`,
/// which becomes `file` only when it succeeded, so a failed or cancelled export leaves nothing
/// behind and never replaces an existing file with half a dump.
pub fn export_to(file: &Path, dump: impl FnOnce(&Path) -> Result<()>) -> Result<u64> {
    check_sql_file(file)?;
    let mut part = file.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = dump(&part).and_then(|_| {
        let size = std::fs::metadata(&part).context("the dump wrote no file")?.len();
        std::fs::rename(&part, file).with_context(|| format!("writing {}", file.display()))?;
        Ok(size)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// An export or import file: a `.sql` path in an existing folder.
pub fn check_sql_file(file: &Path) -> Result<()> {
    if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql")) {
        bail!("Pick a .sql file (got {})", file.display());
    }
    if !file.parent().is_some_and(Path::is_dir) {
        bail!("The folder of {} does not exist", file.display());
    }
    Ok(())
}

/// The file to import: a `.sql` that exists.
pub fn check_import_file(file: &Path) -> Result<std::fs::File> {
    check_sql_file(file)?;
    std::fs::File::open(file).with_context(|| format!("opening {}", file.display()))
}

// ------------------------------------------------------------------ disk space

/// Size of a folder and everything in it, in bytes (0 when it does not exist).
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

/// One measurement of a data folder.
#[derive(Debug, Clone, Copy, Serialize, Type)]
pub struct DiskSample {
    /// Unix time in milliseconds.
    pub t: f64,
    pub bytes: f64,
}

/// Samples kept: one hour at one per 30 s.
const DISK_HISTORY: usize = 120;
const DISK_EVERY: Duration = Duration::from_secs(30);

static DISK: Mutex<Option<HashMap<String, VecDeque<DiskSample>>>> = Mutex::new(None);

fn record(id: &str, bytes: u64) -> DiskSample {
    let sample = DiskSample { t: super::stats::now_ms(), bytes: bytes as f64 };
    let mut all = DISK.lock().unwrap();
    let h = all.get_or_insert_with(HashMap::new).entry(id.to_string()).or_default();
    h.push_back(sample);
    while h.len() > DISK_HISTORY {
        h.pop_front();
    }
    sample
}

/// The data folder's size over the last hour, measured again now if the last sample is older than
/// 10 s (the folder may have just been made by the first start, or a database dropped).
pub fn disk_history(id: &str, data: &Path) -> Vec<DiskSample> {
    let fresh = DISK.lock().unwrap().as_ref().and_then(|m| m.get(id)).and_then(|h| h.back().copied()).is_some_and(|s| super::stats::now_ms() - s.t < 10_000.0);
    if !fresh {
        record(id, dir_size(data));
    }
    DISK.lock().unwrap().as_ref().and_then(|m| m.get(id)).map(|h| h.iter().copied().collect()).unwrap_or_default()
}

/// The samples so far, without measuring now.
pub fn disk_samples(id: &str) -> Vec<DiskSample> {
    DISK.lock().unwrap().as_ref().and_then(|m| m.get(id)).map(|h| h.iter().copied().collect()).unwrap_or_default()
}

/// Measure every database's data folder every 30 s (also while it is stopped: a dump restored or
/// a folder removed shows up). `folders` lists (server id, data folder) of what is installed.
pub fn spawn_disk_sampler(folders: impl Fn() -> Vec<(String, PathBuf)> + Send + 'static) {
    std::thread::spawn(move || {
        loop {
            for (id, dir) in folders() {
                record(&id, dir_size(&dir));
            }
            std::thread::sleep(DISK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_passwords_are_checked() {
        assert!(check_name("database", "shop_2").is_ok());
        for bad in ["", "shop-db", "a b", "x;drop", "é", &"a".repeat(65)] {
            assert!(check_name("database", bad).is_err(), "{bad}");
        }
        assert!(check_password("pässwörd").is_ok() && check_ascii_password("PostgreSQL", "p@ss w'rd~").is_ok());
        assert!(check_ascii_password("PostgreSQL", "pässwörd").unwrap_err().to_string().starts_with("PostgreSQL's"));
        assert!(check_ascii_password("MySQL", "كلمة").is_err() && check_ascii_password("MySQL", "").is_err());
        assert!(check_password("p@ss w'rd\\").is_ok());
        assert!(check_password("").is_err() && check_password("a\nb").is_err() && check_password(&"x".repeat(129)).is_err());
    }

    #[test]
    fn sql_strings_are_quoted() {
        assert_eq!(sql_string("plain"), "'plain'");
        assert_eq!(sql_string("it's"), "'it''s'");
        assert_eq!(sql_string(r"back\slash'"), r"'back\\slash'''");
    }

    #[test]
    fn data_versions_decide_upgrade_or_refuse() {
        assert_eq!(compare_data("13.1.2", "13.1.2"), DataCheck::Same);
        assert_eq!(compare_data("12.3.4", "13.1.2"), DataCheck::Upgrade);
        assert_eq!(compare_data("13.1.2", "12.3.4"), DataCheck::TooNew);
        assert_eq!(compare_data("11.8.10", "11.8.9"), DataCheck::TooNew);
    }

    #[test]
    fn passwords_survive_encryption_and_are_not_stored_plainly() {
        let file = std::env::temp_dir().join(format!("essenv-dpapi-test-{}", std::process::id()));
        write_password(&file, Some("s3cret 'pw'")).unwrap();
        let raw = std::fs::read(&file).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("s3cret"));
        assert_eq!(read_password(&file).as_deref(), Some("s3cret 'pw'"));
        write_password(&file, None).unwrap();
        assert_eq!(read_password(&file), None);
        write_password(&file, None).unwrap(); // already gone: fine
    }

    #[test]
    fn a_failed_export_leaves_nothing_and_keeps_the_old_file() {
        let dir = std::env::temp_dir().join(format!("essenv-export-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("shop.sql");
        std::fs::write(&file, "old").unwrap();
        let err = export_to(&file, |part| {
            std::fs::write(part, "half")?;
            bail!("Cancelled")
        });
        assert!(err.is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert!(!dir.join("shop.sql.part").exists());
        assert_eq!(export_to(&file, |part| Ok(std::fs::write(part, "new dump")?)).unwrap(), 8);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new dump");
        assert!(export_to(&dir.join("shop.txt"), |_| Ok(())).is_err());
        assert!(export_to(&dir.join("missing").join("a.sql"), |_| Ok(())).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_sizes_add_up() {
        let dir = std::env::temp_dir().join(format!("essenv-size-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a"), [0u8; 1000]).unwrap();
        std::fs::write(dir.join("sub").join("b"), [0u8; 24]).unwrap();
        assert_eq!(dir_size(&dir), 1024);
        assert_eq!(dir_size(&dir.join("missing")), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
