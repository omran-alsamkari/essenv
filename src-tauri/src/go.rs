//! Go: versions from go.dev, and the environment Go runs with.
//!
//! Everything Go downloads stays in Essenv's folder (decided): `GOPATH` = `Essenv\go` (the module
//! cache is `go\pkg\mod`), `GOCACHE` = `Essenv\go\cache`. Each version keeps its `go install`
//! tools in its own `gobin` folder (global packages are never shared between versions); `GOBIN`
//! follows the default version. `GOTOOLCHAIN=local` (decided): the picked version always runs, a
//! go.mod asking for a newer Go fails instead of making `go` download that toolchain. These user
//! variables are only set when unset or already Essenv's, and go when no default is left.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::paths;
use crate::proc;
use crate::runtime::{RemoteVersion, Runtime, version_key};

const VERSIONS_URL: &str = "https://go.dev/dl/?mode=json&include=all";

/// `Essenv\go`: GOPATH (module cache in `pkg\mod`) and the build cache.
pub fn home() -> PathBuf {
    paths::data_dir().join("go")
}

pub fn cache_dir() -> PathBuf {
    home().join("cache")
}

/// The `go install` tools of one version.
pub fn gobin(version: &str) -> PathBuf {
    paths::install_dir(Runtime::Go, version).join("gobin")
}

// ------------------------------------------------------------------ versions

#[derive(Deserialize)]
struct Release {
    version: String,
    stable: bool,
    files: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    filename: String,
    os: String,
    arch: String,
    kind: String,
    sha256: String,
}

pub fn fetch_versions() -> Result<Vec<RemoteVersion>> {
    let text = crate::runtime::http()?.get(VERSIONS_URL).send()?.error_for_status()?.text()?;
    parse_versions(&text)
}

/// Stable releases with a Windows amd64 zip, newest first ("go1.27.5" becomes "1.27.5").
fn parse_versions(json: &str) -> Result<Vec<RemoteVersion>> {
    let all: Vec<Release> = serde_json::from_str(json).context("reading Go's version list")?;
    let mut out: Vec<RemoteVersion> = all
        .into_iter()
        .filter(|r| r.stable)
        .filter_map(|r| {
            let version = r.version.strip_prefix("go")?.to_string();
            if !crate::validate::is_version(&version) || !version.chars().all(|c| c.is_ascii_digit() || c == '.') {
                return None;
            }
            let file = r.files.into_iter().find(|f| f.os == "windows" && f.arch == "amd64" && f.kind == "archive" && f.filename.ends_with(".zip"))?;
            Some(RemoteVersion {
                version,
                url: format!("https://go.dev/dl/{}", file.filename),
                label: String::new(), // the UI shows the source ("go.dev")
                npm: None,
                sha256: Some(file.sha256).filter(|s| !s.is_empty()),
            })
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    out.dedup_by(|a, b| a.version == b.version);
    Ok(out)
}

// ------------------------------------------------------------------ environment

/// What one of Go's user variables should become.
#[derive(Debug, PartialEq, Eq)]
pub enum VarChange {
    Keep,
    Set(String),
    Delete,
}

/// The user variables Essenv manages for Go, for `version` as the default (None: no default left).
/// `current` reads a user variable. A variable the user set to something else is never touched:
/// a path variable is Essenv's when it points into Essenv's folder; GOTOOLCHAIN when it is "local".
pub fn var_changes(current: impl Fn(&str) -> Option<String>, version: Option<&str>) -> Vec<(&'static str, VarChange)> {
    let under = |v: &str, root: &PathBuf| v.trim().to_lowercase().starts_with(&root.to_string_lossy().to_lowercase());
    let versions = paths::versions_dir(Runtime::Go);
    let wanted: [(&'static str, Option<String>, Box<dyn Fn(&str) -> bool>); 4] = [
        ("GOPATH", version.map(|_| home().to_string_lossy().into_owned()), Box::new(|v| under(v, &home()))),
        ("GOCACHE", version.map(|_| cache_dir().to_string_lossy().into_owned()), Box::new(|v| under(v, &home()))),
        ("GOBIN", version.map(|v| gobin(v).to_string_lossy().into_owned()), Box::new(move |v| under(v, &versions))),
        ("GOTOOLCHAIN", version.map(|_| "local".to_string()), Box::new(|v| v.trim() == "local")),
    ];
    // "local" is also what a user may choose: only Essenv's while one of its folders is set too.
    let managed = wanted[..3].iter().any(|(name, _, ours)| current(name).is_some_and(|v| ours(&v)));
    wanted
        .into_iter()
        .map(|(name, want, ours)| {
            let now = current(name);
            let change = match (now.as_deref(), want) {
                (Some(n), _) if !ours(n) => VarChange::Keep,
                (Some(n), Some(w)) if n == w => VarChange::Keep,
                (_, Some(w)) => VarChange::Set(w),
                (Some(_), None) if name == "GOTOOLCHAIN" && !managed => VarChange::Keep,
                (Some(_), None) => VarChange::Delete,
                (None, None) => VarChange::Keep,
            };
            (name, change)
        })
        .collect()
}

/// The value Go gets for `name` when Essenv runs it: the user's own setting when there is one,
/// else Essenv's.
fn effective(name: &str, essenv: String) -> String {
    crate::envpath::user_var(name).filter(|v| !v.trim().is_empty()).unwrap_or(essenv)
}

/// `go` of `version`, with Essenv's GOPATH / GOCACHE / GOTOOLCHAIN and that version's GOBIN (read
/// fresh: Essenv's own environment can be older than the registry). The version's `bin` and `gobin`
/// come first on PATH, so tools it starts (and `air`) are that version's. GOROOT is removed: Go
/// finds its own folder, and a GOROOT left from another install breaks it.
pub fn command(version: &str) -> Command {
    let mut c = proc::command(crate::runtime::exe_path(Runtime::Go, version));
    let bin = crate::runtime::bin_dir(Runtime::Go, version);
    let path = std::env::var("PATH").unwrap_or_default();
    c.env("PATH", format!("{};{};{path}", bin.display(), gobin(version).display()));
    apply_vars(&mut c, version);
    c
}

/// A cmd.exe line run with `version`'s go (and gobin) first on PATH and Go's variables, for
/// several steps in one task (`go install a && go install b`).
pub fn shell(version: &str, line: &str) -> Command {
    let mut c = crate::cmdline::shell(line);
    let bin = crate::runtime::bin_dir(Runtime::Go, version);
    let path = std::env::var("PATH").unwrap_or_default();
    c.env("PATH", format!("{};{};{path}", bin.display(), gobin(version).display()));
    apply_vars(&mut c, version);
    c
}

/// Go's variables for `version` on any command (a project's `go run .` sets its PATH itself).
pub fn apply_vars(c: &mut Command, version: &str) {
    c.env("GOPATH", effective("GOPATH", home().to_string_lossy().into_owned()))
        .env("GOCACHE", effective("GOCACHE", cache_dir().to_string_lossy().into_owned()))
        .env("GOBIN", gobin(version))
        .env("GOTOOLCHAIN", effective("GOTOOLCHAIN", "local".into()))
        .env_remove("GOROOT");
}

/// `go version` of a fresh install: proves it runs (a broken zip fails the install).
pub fn check_install(version: &str) -> Result<String> {
    let out = command(version).arg("version").output().context("running go version")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || !text.contains(&format!("go{version}")) {
        anyhow::bail!("Go {version} does not run: {}{}", text, String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(text)
}

/// Size of `Essenv\go` (module and build caches) in bytes.
pub fn home_size() -> u64 {
    crate::servers::db::dir_size(&home())
}

/// Delete `Essenv\go`. Go makes its module cache read-only on purpose; Rust's folder delete
/// handles that on Windows (tested below).
pub fn remove_home() -> Result<()> {
    let dir = home();
    crate::paths::remove_folder(&dir)?;
    tracing::info!("removed {}", dir.display());
    Ok(())
}

// ------------------------------------------------------------------ caches

/// One of Go's caches, cleaned with `go clean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
pub enum GoCache {
    /// Downloaded modules (`go clean -modcache`).
    Modules,
    /// Compiled packages and test results (`go clean -cache`).
    Build,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct GoEnvVar {
    pub name: String,
    pub value: String,
}

/// The Caches tab: both caches with their sizes, and `go env` of the version it was read with.
#[derive(Debug, Clone, Serialize, Type)]
pub struct GoCaches {
    pub version: String,
    pub mod_cache: String,
    pub mod_size: f64,
    pub build_cache: String,
    pub build_size: f64,
    pub env: Vec<GoEnvVar>,
}

/// The version the Caches tab uses: the default when it is installed, else the newest.
pub fn tab_version(default: Option<&str>) -> Result<String> {
    let installed = crate::runtime::installed_versions(Runtime::Go);
    default
        .filter(|d| installed.iter().any(|v| v == d))
        .map(str::to_string)
        .or_else(|| installed.into_iter().next())
        .context("Install a Go version first (Versions tab)")
}

pub fn caches(version: &str) -> Result<GoCaches> {
    let out = command(version).args(["env", "-json"]).output().context("running go env")?;
    if !out.status.success() {
        anyhow::bail!("go env failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let env = env_vars(&String::from_utf8_lossy(&out.stdout))?;
    let get = |k: &str| env.iter().find(|v| v.name == k).map(|v| v.value.clone()).unwrap_or_default();
    let (mod_cache, build_cache) = (get("GOMODCACHE"), get("GOCACHE"));
    Ok(GoCaches {
        version: version.to_string(),
        mod_size: crate::servers::db::dir_size(std::path::Path::new(&mod_cache)) as f64,
        build_size: crate::servers::db::dir_size(std::path::Path::new(&build_cache)) as f64,
        mod_cache,
        build_cache,
        env,
    })
}

/// `go env -json`: one object of strings, sorted by name here.
fn env_vars(json: &str) -> Result<Vec<GoEnvVar>> {
    let map: std::collections::BTreeMap<String, String> = serde_json::from_str(json).context("reading go env")?;
    Ok(map.into_iter().map(|(name, value)| GoEnvVar { name, value }).collect())
}

/// `go clean -modcache` / `-cache` with `version` (run as a task).
pub fn clean_command(version: &str, which: GoCache) -> Command {
    let mut c = command(version);
    c.args(["clean", if which == GoCache::Modules { "-modcache" } else { "-cache" }]);
    c
}

/// At start-up: with no Go version left (folders deleted by hand), drop the variables Essenv set
/// and the PATH entries into `versions\go` (what "no default" does).
pub fn forget_if_removed() {
    if !crate::runtime::installed_versions(Runtime::Go).is_empty() {
        return;
    }
    let _ = crate::envpath::set_default(Runtime::Go, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const SAMPLE: &str = r#"[
      {"version": "go1.28rc1", "stable": false, "files": [
        {"filename": "go1.28rc1.windows-amd64.zip", "os": "windows", "arch": "amd64", "kind": "archive", "sha256": "aa"}]},
      {"version": "go1.27.5", "stable": true, "files": [
        {"filename": "go1.27.5.src.tar.gz", "os": "", "arch": "", "kind": "source", "sha256": "src"},
        {"filename": "go1.27.5.windows-amd64.msi", "os": "windows", "arch": "amd64", "kind": "installer", "sha256": "msi"},
        {"filename": "go1.27.5.windows-amd64.zip", "os": "windows", "arch": "amd64", "kind": "archive", "sha256": "d32fac"},
        {"filename": "go1.27.5.windows-arm64.zip", "os": "windows", "arch": "arm64", "kind": "archive", "sha256": "arm"}]},
      {"version": "go1.9", "stable": true, "files": [
        {"filename": "go1.9.windows-amd64.zip", "os": "windows", "arch": "amd64", "kind": "archive", "sha256": "old"}]},
      {"version": "go1.26.12", "stable": true, "files": [
        {"filename": "go1.26.12.windows-amd64.zip", "os": "windows", "arch": "amd64", "kind": "archive", "sha256": "b"}]},
      {"version": "go1.4", "stable": true, "files": [
        {"filename": "go1.4.linux-amd64.tar.gz", "os": "linux", "arch": "amd64", "kind": "archive", "sha256": "l"}]}
    ]"#;

    #[test]
    fn versions_are_stable_windows_zips_newest_first() {
        let v = parse_versions(SAMPLE).unwrap();
        let names: Vec<&str> = v.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(names, ["1.27.5", "1.26.12", "1.9"]);
        assert_eq!(v[0].url, "https://go.dev/dl/go1.27.5.windows-amd64.zip");
        assert_eq!(v[0].sha256.as_deref(), Some("d32fac"));
    }

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| map.get(k).cloned()
    }

    fn change<'a>(all: &'a [(&'static str, VarChange)], name: &str) -> &'a VarChange {
        &all.iter().find(|(n, _)| *n == name).unwrap().1
    }

    #[test]
    fn a_toolchain_setting_of_the_user_stays() {
        let user = var_changes(vars(&[("GOTOOLCHAIN", "local")]), None);
        assert_eq!(user.iter().find(|(n, _)| *n == "GOTOOLCHAIN").unwrap().1, VarChange::Keep);
        let gopath = home().to_string_lossy().into_owned();
        let essenv = var_changes(vars(&[("GOTOOLCHAIN", "local"), ("GOPATH", &gopath)]), None);
        assert!(essenv.iter().filter(|(n, _)| ["GOTOOLCHAIN", "GOPATH"].contains(n)).all(|(_, c)| *c == VarChange::Delete));
    }

    #[test]
    fn variables_are_set_kept_and_removed() {
        let home = home().to_string_lossy().into_owned();
        // Nothing set: all four are set.
        let c = var_changes(vars(&[]), Some("1.27.5"));
        assert_eq!(change(&c, "GOPATH"), &VarChange::Set(home.clone()));
        assert_eq!(change(&c, "GOCACHE"), &VarChange::Set(cache_dir().to_string_lossy().into_owned()));
        assert_eq!(change(&c, "GOBIN"), &VarChange::Set(gobin("1.27.5").to_string_lossy().into_owned()));
        assert_eq!(change(&c, "GOTOOLCHAIN"), &VarChange::Set("local".into()));
        // The user's own values are kept.
        let c = var_changes(vars(&[("GOPATH", r"D:\gopath"), ("GOTOOLCHAIN", "auto"), ("GOBIN", r"D:\bin")]), Some("1.27.5"));
        assert_eq!(change(&c, "GOPATH"), &VarChange::Keep);
        assert_eq!(change(&c, "GOTOOLCHAIN"), &VarChange::Keep);
        assert_eq!(change(&c, "GOBIN"), &VarChange::Keep);
        // Another default version moves GOBIN only.
        let old = gobin("1.26.12").to_string_lossy().into_owned();
        let c = var_changes(vars(&[("GOPATH", &home), ("GOBIN", &old), ("GOTOOLCHAIN", "local")]), Some("1.27.5"));
        assert_eq!(change(&c, "GOPATH"), &VarChange::Keep);
        assert_eq!(change(&c, "GOBIN"), &VarChange::Set(gobin("1.27.5").to_string_lossy().into_owned()));
        assert_eq!(change(&c, "GOTOOLCHAIN"), &VarChange::Keep);
        // No default left: Essenv's go, the user's stay.
        let c = var_changes(vars(&[("GOPATH", &home), ("GOBIN", &old), ("GOTOOLCHAIN", "auto")]), None);
        assert_eq!(change(&c, "GOPATH"), &VarChange::Delete);
        assert_eq!(change(&c, "GOBIN"), &VarChange::Delete);
        assert_eq!(change(&c, "GOTOOLCHAIN"), &VarChange::Keep);
        assert_eq!(change(&c, "GOCACHE"), &VarChange::Keep);
    }

    #[test]
    fn read_only_module_files_are_deleted() {
        let dir = std::env::temp_dir().join(format!("essenv-go-ro-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("pkg").join("mod").join("x@v1").join("x.go");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "package x").unwrap();
        for p in [file.clone(), file.parent().unwrap().to_path_buf()] {
            let mut perms = std::fs::metadata(&p).unwrap().permissions();
            perms.set_readonly(true);
            std::fs::set_permissions(&p, perms).unwrap();
        }
        crate::paths::remove_folder(&dir).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn go_env_is_read_and_sorted() {
        let v = env_vars(r#"{"GOPATH": "C:\\E\\go", "GOARCH": "amd64", "GOCACHE": "C:\\E\\go\\cache"}"#).unwrap();
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["GOARCH", "GOCACHE", "GOPATH"]);
        assert_eq!(v[2].value, "C:\\E\\go");
        assert!(env_vars("not json").is_err());
    }

    #[test]
    fn the_tab_uses_the_default_or_the_newest() {
        // Nothing of 0.0.0 is installed: never picked, even as the default.
        if let Ok(v) = tab_version(Some("0.0.0")) {
            assert_ne!(v, "0.0.0");
        }
    }

    #[test]
    #[ignore = "network"]
    fn live_versions_list() {
        let v = fetch_versions().unwrap();
        assert!(v.len() > 100, "{}", v.len());
        assert!(v[0].version.starts_with("1.") && v[0].sha256.is_some() && v[0].url.ends_with(".windows-amd64.zip"));
    }
}
