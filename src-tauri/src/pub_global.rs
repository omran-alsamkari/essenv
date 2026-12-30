//! Dart global packages (`dart pub global`) of one Flutter version. Each version has its own
//! PUB_CACHE (`<version>\.pub-cache`), so global packages never mix between versions; its `bin` is
//! on PATH for the default version. Versions and search come from pub.dev's API.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::packages::{GlobalPackage, OutdatedPackage, PackageAction, PackageHit};
use crate::proc;
use crate::runtime::{self, Runtime};


/// The Dart package cache of one Flutter version (project dependencies and global packages).
pub fn cache(version: &str) -> PathBuf {
    crate::paths::install_dir(Runtime::Flutter, version).join(".pub-cache")
}

/// Commands of the global packages (`flutterfire.bat`, ...).
pub fn bin_dir(version: &str) -> PathBuf {
    cache(version).join("bin")
}

/// `dart <args>` of one Flutter version, with its own PUB_CACHE.
fn dart(version: &str) -> Result<Command> {
    let bat = crate::paths::install_dir(Runtime::Flutter, version).join("bin").join("dart.bat");
    if !bat.is_file() {
        bail!("Flutter {version} is not installed");
    }
    let mut cmd = proc::command(bat);
    crate::flutter::environment(&mut cmd, version);
    Ok(cmd)
}

pub fn list(version: &str) -> Result<Vec<GlobalPackage>> {
    let out = dart(version)?.args(["pub", "global", "list"]).output()?;
    if !out.status.success() {
        bail!("dart pub global list failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(parse_list(&String::from_utf8_lossy(&out.stdout)))
}

/// Lines like `flutterfire_cli 1.3.1` (a path follows for packages activated from a folder).
fn parse_list(text: &str) -> Vec<GlobalPackage> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let name = words.next()?;
            let version = words.next()?;
            (version.starts_with(|c: char| c.is_ascii_digit()))
                .then(|| GlobalPackage { name: name.to_string(), version: version.to_string(), bundled: false })
        })
        .collect()
}

/// The package's page on pub.dev's API.
fn package(name: &str) -> Result<serde_json::Value> {
    Ok(runtime::http()?
        .get(format!("https://pub.dev/api/packages/{name}"))
        .send()?
        .error_for_status()
        .with_context(|| format!("'{name}' is not on pub.dev"))?
        .json()?)
}

/// Published versions, newest first (packages::versions keeps the stable ones).
pub fn versions(name: &str) -> Result<Vec<String>> {
    let doc = package(name)?;
    Ok(doc["versions"].as_array().into_iter().flatten().filter_map(|v| v["version"].as_str().map(str::to_string)).collect())
}

/// Installed packages with a newer release on pub.dev (asked in parallel).
pub fn outdated(version: &str) -> Result<Vec<OutdatedPackage>> {
    let installed = list(version)?;
    let found: Vec<Option<OutdatedPackage>> = std::thread::scope(|s| {
        let handles: Vec<_> = installed
            .iter()
            .map(|p| {
                s.spawn(move || {
                    let latest = package(&p.name).ok()?["latest"]["version"].as_str()?.to_string();
                    (runtime::version_key(&latest) > runtime::version_key(&p.version))
                        .then(|| OutdatedPackage { name: p.name.clone(), latest })
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    Ok(found.into_iter().flatten().collect())
}

/// pub.dev search; the results carry only names, so the first ten are looked up for their details.
pub fn search(query: &str) -> Result<Vec<PackageHit>> {
    let url = reqwest::Url::parse_with_params("https://pub.dev/api/search", &[("q", query)])?;
    let doc: serde_json::Value = runtime::http()?.get(url).send()?.error_for_status()?.json()?;
    let names: Vec<String> =
        doc["packages"].as_array().into_iter().flatten().filter_map(|p| p["package"].as_str().map(str::to_string)).take(10).collect();
    let hits: Vec<Option<PackageHit>> = std::thread::scope(|s| {
        let handles: Vec<_> = names
            .iter()
            .map(|n| {
                s.spawn(move || {
                    let doc = package(n).ok()?;
                    Some(PackageHit {
                        name: n.clone(),
                        version: doc["latest"]["version"].as_str()?.to_string(),
                        description: doc["latest"]["pubspec"]["description"].as_str().unwrap_or_default().trim().to_string(),
                    })
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    Ok(hits.into_iter().flatten().collect())
}

/// `name@1.2.3` -> `activate name 1.2.3`.
fn activate_args(spec: &str) -> Vec<String> {
    match spec.split_once('@') {
        Some((name, version)) => vec!["activate".into(), name.into(), version.into()],
        None => vec!["activate".into(), spec.into()],
    }
}

/// `dart pub global activate` (install, or update to the newest), `deactivate` (remove). Several
/// packages run one after the other.
pub fn command(version: &str, action: PackageAction, packages: &[String]) -> Result<Command> {
    let bat = crate::paths::install_dir(Runtime::Flutter, version).join("bin").join("dart.bat");
    if !bat.is_file() {
        bail!("Flutter {version} is not installed");
    }
    let steps: Vec<Vec<String>> = packages
        .iter()
        .map(|p| {
            let args = match action {
                PackageAction::Install | PackageAction::Update => activate_args(p),
                PackageAction::Remove => vec!["deactivate".into(), p.split('@').next().unwrap_or(p).into()],
            };
            ["pub".to_string(), "global".into()].into_iter().chain(args).collect()
        })
        .collect();
    let mut cmd = crate::cmdline::shell(&crate::cmdline::steps(&bat, &steps));
    crate::flutter::environment(&mut cmd, version);
    Ok(cmd)
}

/// The Dart cache the user had before Essenv (`%LOCALAPPDATA%\Pub\Cache`) moves into the first
/// installed Flutter version, so nothing is downloaded again. Same disk: a rename.
pub fn adopt_old_cache(version: &str, log: &dyn Fn(String)) {
    let Some(old) = dirs::data_local_dir().map(|d| d.join("Pub").join("Cache")) else { return };
    let new = cache(version);
    if !old.is_dir() || new.exists() || crate::envpath::user_var("PUB_CACHE").is_some() {
        return;
    }
    match std::fs::rename(&old, &new) {
        Ok(()) => log(format!("Moved the Dart package cache {} into Flutter {version}.", old.display())),
        Err(e) => log(format!("Could not move {} (in use?): {e}", old.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_global_list() {
        let list = parse_list("flutterfire_cli 1.3.1\nmy_tool 0.1.0 at path \"C:\\x\"\nResolving...\n");
        let v: Vec<_> = list.iter().map(|p| (p.name.as_str(), p.version.as_str())).collect();
        assert_eq!(v, [("flutterfire_cli", "1.3.1"), ("my_tool", "0.1.0")]);
    }

    #[test]
    fn activate_takes_the_version_as_its_own_argument() {
        assert_eq!(activate_args("melos@6.3.2"), ["activate", "melos", "6.3.2"]);
        assert_eq!(activate_args("melos"), ["activate", "melos"]);
    }

    #[test]
    #[ignore = "network"]
    fn live_pub_dev() {
        let hits = search("melos").unwrap();
        assert!(hits.iter().any(|h| h.name == "melos"), "{hits:?}");
        println!("{:?}", &hits[..2.min(hits.len())]);
        let v = versions("melos").unwrap();
        println!("melos versions: {} (first {:?}, last {:?})", v.len(), v.first(), v.last());
    }
}
