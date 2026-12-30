//! Gradle beyond its versions: what `gradlew` downloaded into the Gradle user home, the Gradle
//! daemons, the dependency caches, and `gradle.properties`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

use crate::config::Config;
use crate::tasks::TaskCtx;
use crate::proc;
use crate::runtime::{self, Runtime};


/// Where gradlew and Gradle keep everything: the user's `GRADLE_USER_HOME` (read from the registry, so
/// a move made in this run counts), else this process's, else `%USERPROFILE%\.gradle`.
pub fn user_home() -> PathBuf {
    crate::envpath::user_var("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("GRADLE_USER_HOME").map(PathBuf::from))
        .unwrap_or_else(default_home)
}

/// Gradle's own default.
fn default_home() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".gradle")
}

/// Essenv's Gradle home, so everything Gradle downloads lives in Essenv's folder.
pub fn essenv_home() -> PathBuf {
    crate::paths::data_dir().join("gradle")
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

/// Move the Gradle home into Essenv's folder: stop the daemons (they hold files open), rename the
/// folder (same disk, instant; a folder in use fails with nothing moved), then point the user's
/// GRADLE_USER_HOME at it. With no Gradle home yet, only the variable is set.
pub fn move_home(ctx: &TaskCtx) -> Result<()> {
    let log = ctx.log;
    let from = user_home();
    let to = essenv_home();
    if same_dir(&from, &to) {
        log(format!("Gradle already uses {}.", to.display()));
        return Ok(());
    }
    if crate::envpath::user_var("GRADLE_USER_HOME").is_some() {
        bail!("GRADLE_USER_HOME is set to {} by you; Essenv leaves it alone", from.display());
    }
    tracing::info!("moving the Gradle home from {} to {}", from.display(), to.display());
    if from.is_dir() {
        if let Err(e) = stop_daemons(ctx) {
            ctx.check()?;
            log(format!("Could not stop the daemons: {e}"));
        }
        if to.exists() {
            fs::remove_dir(&to).with_context(|| format!("{} already exists and is not empty", to.display()))?;
        }
        log(format!("Moving {} to {}...", from.display(), to.display()));
        fs::rename(&from, &to).with_context(|| {
            format!("{} is in use. Close Android Studio and running builds, then try again", from.display())
        })?;
    } else {
        fs::create_dir_all(&to)?;
    }
    crate::envpath::set_user_var("GRADLE_USER_HOME", &to.to_string_lossy())?;
    log("GRADLE_USER_HOME now points to Essenv's folder (open a new terminal to use it).".into());
    Ok(())
}

/// At start-up: drop GRADLE_USER_HOME when it points to Essenv's Gradle home and that folder is gone.
pub fn forget_if_removed() {
    if !essenv_home().exists() {
        let _ = crate::envpath::remove_user_var_if("GRADLE_USER_HOME", &essenv_home().to_string_lossy());
    }
}

fn dists_dir() -> PathBuf {
    user_home().join("wrapper").join("dists")
}

/// A Gradle distribution downloaded by a project's `gradlew` (e.g. `gradle-8.14.5-bin`).
#[derive(Debug, Clone, Serialize, Type)]
pub struct WrapperDist {
    /// Folder name, used to remove it.
    pub name: String,
    pub version: String,
    /// "bin" (Gradle only) or "all" (with sources and docs).
    pub kind: String,
    /// Size on disk in bytes.
    pub size: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct GradleCache {
    pub home: String,
    /// The home is Essenv's own folder.
    pub in_essenv: bool,
    /// GRADLE_USER_HOME was set by the user to another folder (then Essenv does not move it).
    pub custom: bool,
    pub dists: Vec<WrapperDist>,
    /// Size of `caches` (downloaded dependencies, build caches) in bytes.
    pub caches_size: f64,
}

pub fn cache() -> GradleCache {
    let mut dists: Vec<WrapperDist> = fs::read_dir(dists_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (version, kind) = parse_dist(&name)?;
            Some(WrapperDist { size: dir_size(&e.path()) as f64, name, version, kind })
        })
        .collect();
    dists.sort_by_key(|d| std::cmp::Reverse(runtime::version_key(&d.version)));
    GradleCache {
        home: user_home().display().to_string(),
        in_essenv: same_dir(&user_home(), &essenv_home()),
        custom: crate::envpath::user_var("GRADLE_USER_HOME").is_some() && !same_dir(&user_home(), &essenv_home()),
        dists,
        caches_size: dir_size(&user_home().join("caches")) as f64,
    }
}

/// `gradle-8.14.5-bin` -> ("8.14.5", "bin"). Anything else is not a wrapper download.
fn parse_dist(name: &str) -> Option<(String, String)> {
    let rest = name.strip_prefix("gradle-")?;
    let (version, kind) = rest.rsplit_once('-')?;
    let ok = matches!(kind, "bin" | "all")
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !version.contains("..");
    ok.then(|| (version.to_string(), kind.to_string()))
}

/// Total size of a folder. Links / junctions are not followed.
pub fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = fs::symlink_metadata(e.path()) else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else if m.is_file() {
                total += m.len();
            }
        }
    }
    total
}

/// Delete one wrapper download. `name` comes from the UI, so it must be a wrapper folder name.
pub fn remove_dist(name: &str) -> Result<()> {
    if parse_dist(name).is_none() {
        bail!("'{name}' is not a Gradle wrapper download");
    }
    let dir = dists_dir().join(name);
    if !dir.is_dir() {
        bail!("{name} is not downloaded");
    }
    fs::remove_dir_all(&dir).with_context(|| format!("removing {} (stop the Gradle daemons first?)", dir.display()))?;
    tracing::info!("removed Gradle wrapper download {name}");
    Ok(())
}

/// Every `gradle.bat` Essenv knows: installed versions and wrapper downloads.
fn launchers() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> =
        runtime::installed_versions(Runtime::Gradle).iter().map(|v| runtime::exe_path(Runtime::Gradle, v)).collect();
    // dists\gradle-X-bin\<hash>\gradle-X\bin\gradle.bat
    for dist in fs::read_dir(dists_dir()).into_iter().flatten().flatten() {
        for hash in fs::read_dir(dist.path()).into_iter().flatten().flatten() {
            for home in fs::read_dir(hash.path()).into_iter().flatten().flatten() {
                let bat = home.path().join("bin").join("gradle.bat");
                if bat.is_file() {
                    out.push(bat);
                }
            }
        }
    }
    out
}

/// Gradle runs on the default JDK.
fn with_jdk(cmd: &mut Command) -> Result<()> {
    let cfg = Config::load();
    let Some(jdk) = cfg.default_version(Runtime::Java).filter(|v| runtime::exe_path(Runtime::Java, v).is_file()) else {
        bail!("Gradle needs a JDK: install Java and set it as default (Java → Versions)");
    };
    let mut path = vec![runtime::bin_dir(Runtime::Java, jdk)];
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    cmd.env("JAVA_HOME", crate::paths::install_dir(Runtime::Java, jdk)).env("PATH", std::env::join_paths(path)?);
    Ok(())
}

/// `gradle --stop` only stops daemons of its own version, so run it with every known version.
pub fn stop_daemons(ctx: &TaskCtx) -> Result<()> {
    let log = ctx.log;
    let all = launchers();
    if all.is_empty() {
        log("No Gradle version found (installed or downloaded by gradlew).".into());
        return Ok(());
    }
    for bat in all {
        ctx.check()?;
        log(format!("> {} --stop", bat.display()));
        let mut cmd = proc::command(&bat);
        cmd.arg("--stop");
        with_jdk(&mut cmd)?;
        // One version can fail (the default JDK is too new for it): the others still stop theirs.
        if let Err(e) = ctx.run(cmd) {
            ctx.check()?;
            log(format!("{e:#}"));
        }
    }
    Ok(())
}

/// Stop the daemons, then delete `caches` (Gradle downloads the dependencies again when needed).
pub fn clean_caches(ctx: &TaskCtx) -> Result<()> {
    let log = ctx.log;
    // Without a JDK `gradle --stop` cannot run; the delete says so when a daemon holds the folder.
    if let Err(e) = stop_daemons(ctx) {
        ctx.check()?;
        log(format!("Could not stop the Gradle daemons: {e:#}"));
    }
    ctx.check()?;
    let caches = user_home().join("caches");
    if !caches.exists() {
        log("Nothing to clean.".into());
        return Ok(());
    }
    log(format!("Deleting {} ...", caches.display()));
    fs::remove_dir_all(&caches)
        .with_context(|| format!("deleting {} (a Gradle build or IDE may still be using it)", caches.display()))?;
    tracing::info!("cleaned Gradle caches");
    log("Done.".into());
    Ok(())
}

/// `gradle.properties` in the Gradle user home (settings for every build: JVM memory, proxy, ...).
pub fn properties_file() -> PathBuf {
    user_home().join("gradle.properties")
}

/// The file may not exist yet: then it reads as empty and is created on save.
pub fn read_properties() -> Result<(String, String)> {
    let path = properties_file();
    let text = if path.exists() { fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))? } else { String::new() };
    Ok((path.display().to_string(), text))
}

pub fn write_properties(text: &str) -> Result<()> {
    let path = properties_file();
    fs::create_dir_all(user_home())?;
    fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    tracing::info!("saved gradle.properties");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dist_names() {
        assert_eq!(parse_dist("gradle-8.14.5-bin"), Some(("8.14.5".into(), "bin".into())));
        assert_eq!(parse_dist("gradle-9.0-rc-1-all"), Some(("9.0-rc-1".into(), "all".into())));
        for bad in ["gradle-8.14.5", "gradle-..-bin", "other-8-bin", "gradle--bin", "gradle-8\\..\\x-bin"] {
            assert!(parse_dist(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn lists_the_wrapper_downloads() {
        let c = cache();
        println!("{} | caches {:.0} MB", c.home, c.caches_size / 1048576.0);
        for d in &c.dists {
            println!("{} {} {} {:.0} MB", d.name, d.version, d.kind, d.size / 1048576.0);
        }
    }

    #[test]
    #[ignore = "runs gradle --stop with every known Gradle version"]
    fn stops_daemons() {
        stop_daemons(&TaskCtx { log: &|l| println!("{l}"), cancelled: &|| false }).unwrap();
    }
}
