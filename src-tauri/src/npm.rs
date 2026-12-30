//! npm inside each installed Node.js version: read its version, find compatible upgrades, upgrade it.
//!
//! Every Node.js zip bundles its own npm in `<install>/node_modules/npm`. Upgrading runs that
//! version's npm with `--prefix <install>` so the new npm lands in the same folder and does not
//! leak into the shared `%APPDATA%\npm` global folder.

use std::collections::HashMap;
use std::process::Command;

use anyhow::{Context, Result, bail};
use semver::{Version, VersionReq};
use serde::Deserialize;


use crate::packages::{GlobalPackage, OutdatedPackage, PackageAction, PackageHit};
use crate::paths;
use crate::proc;
use crate::runtime::{self, Runtime};



/// npm version bundled in an installed Node.js version.
pub fn bundled_version(node_version: &str) -> Option<String> {
    let pkg = paths::install_dir(Runtime::Node, node_version).join("node_modules/npm/package.json");
    let text = std::fs::read_to_string(pkg).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json.get("version")?.as_str().map(str::to_string)
}

#[derive(Deserialize)]
struct Packument {
    versions: HashMap<String, PackageVersion>,
}

#[derive(Deserialize)]
struct PackageVersion {
    #[serde(default)]
    engines: Option<serde_json::Value>,
}

/// A published npm release and the Node.js range it supports.
pub struct NpmRelease {
    pub version: Version,
    node_range: Vec<VersionReq>,
}

impl NpmRelease {
    fn supports(&self, node: &Version) -> bool {
        self.node_range.is_empty() || self.node_range.iter().any(|r| r.matches(node))
    }
}

/// All stable npm releases, newest first.
pub fn fetch_releases() -> Result<Vec<NpmRelease>> {
    // The abbreviated document is much smaller than the full one and still has `engines`.
    let doc: Packument = runtime::http()?
        .get("https://registry.npmjs.org/npm")
        .header("Accept", "application/vnd.npm.install-v1+json")
        .send()?
        .error_for_status()?
        .json()?;
    let mut out: Vec<NpmRelease> = doc
        .versions
        .into_iter()
        .filter_map(|(v, meta)| {
            let version = Version::parse(&v).ok().filter(|v| v.pre.is_empty())?;
            let range = meta
                .engines
                .as_ref()
                .and_then(|e| e.get("node"))
                .and_then(|n| n.as_str())
                .map(parse_range)
                .unwrap_or_default();
            Some(NpmRelease { version, node_range: range })
        })
        .collect();
    out.sort_by(|a, b| b.version.cmp(&a.version));
    Ok(out)
}

/// The newest release of each npm major that supports this Node.js version, newest first.
/// The first entry is the newest compatible npm overall.
pub fn compatible_choices(releases: &[NpmRelease], node_version: &str) -> Vec<String> {
    let Ok(node) = Version::parse(node_version) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    releases
        .iter()
        // npm older than 6 declares no Node range at all and is long dead: leave it out.
        .filter(|r| r.version.major >= 6 && r.supports(&node) && seen.insert(r.version.major))
        .map(|r| r.version.to_string())
        .collect()
}

/// Parse an npm-style range (`^18.17.0 || >=20.5.0`, `>=14.17.0 <15`) into alternatives.
/// The semver crate wants comma-separated comparators and no `||`, so convert.
fn parse_range(range: &str) -> Vec<VersionReq> {
    range
        .split("||")
        .filter_map(|alt| {
            let mut parts: Vec<String> = Vec::new();
            let mut pending_op = String::new();
            for tok in alt.split_whitespace() {
                if tok.chars().all(|c| "<>=~^".contains(c)) {
                    pending_op.push_str(tok); // operator separated from its version, e.g. ">= 6"
                } else {
                    parts.push(format!("{pending_op}{tok}"));
                    pending_op.clear();
                }
            }
            if parts.is_empty() {
                return VersionReq::parse("*").ok();
            }
            VersionReq::parse(&parts.join(", ")).ok()
        })
        .collect()
}

/// `npm <args> --prefix <install dir>` run with this Node.js version first on PATH.
/// `--prefix` keeps global packages inside the version's own folder.
fn npm_command(node_version: &str, args: &[&str]) -> Result<Command> {
    let dir = paths::install_dir(Runtime::Node, node_version);
    let npm_cmd = dir.join("npm.cmd");
    if !npm_cmd.is_file() {
        bail!("Node.js {node_version} is not installed");
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut paths_vec = vec![dir.clone()];
    paths_vec.extend(std::env::split_paths(&path));

    let mut cmd = proc::command(&npm_cmd);
    cmd.args(args)
        .arg("--prefix")
        .arg(&dir)
        .env("PATH", std::env::join_paths(paths_vec).context("bad PATH")?)
        .current_dir(&dir);
    Ok(cmd)
}

/// Command that upgrades (or downgrades) npm inside one installed Node.js version.
/// Run it as a task, then call [`verify_install`].
pub fn install_command(node_version: &str, npm_version: &str) -> Result<Command> {
    let spec = format!("npm@{npm_version}");
    npm_command(node_version, &["install", "--global", "--no-fund", "--no-audit", &spec])
}

/// Run npm and parse its `--json` output. Some npm commands exit with 1 and still print
/// valid JSON (e.g. `outdated` when something is outdated), so stdout is parsed either way.
fn npm_json(node_version: &str, args: &[&str]) -> Result<serde_json::Value> {
    let out = npm_command(node_version, args)?
        .output()
        .context("failed to run npm")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if stdout.trim().is_empty() {
        if out.status.success() {
            return Ok(serde_json::Value::Object(Default::default()));
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("npm failed: {}", stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("unknown error"));
    }
    serde_json::from_str(&stdout).context("npm returned invalid JSON")
}

#[derive(Deserialize)]
struct SearchResponse {
    objects: Vec<SearchObject>,
}

#[derive(Deserialize)]
struct SearchObject {
    package: SearchPackage,
}

#[derive(Deserialize)]
struct SearchPackage {
    name: String,
    version: String,
    #[serde(default)]
    description: Option<String>,
}

/// Search the npm registry.
pub fn search(query: &str) -> Result<Vec<PackageHit>> {
    let url = reqwest::Url::parse_with_params("https://registry.npmjs.org/-/v1/search", &[("text", query), ("size", "10")])?;
    let resp: SearchResponse = runtime::http()?
        .get(url)
        .send()?
        .error_for_status()?
        .json()?;
    Ok(resp
        .objects
        .into_iter()
        .map(|o| PackageHit {
            name: o.package.name,
            version: o.package.version,
            description: o.package.description.unwrap_or_default(),
        })
        .collect())
}

/// All published versions of an npm package.
pub fn versions(name: &str) -> Result<Vec<String>> {
    // Scoped names: "@nestjs/cli" -> "@nestjs%2fcli".
    let url = format!("https://registry.npmjs.org/{}", name.replacen('/', "%2f", 1));
    let doc: serde_json::Value = runtime::http()?
        .get(url)
        .header("Accept", "application/vnd.npm.install-v1+json")
        .send()?
        .error_for_status()?
        .json()?;
    Ok(doc.get("versions").and_then(|v| v.as_object()).map(|o| o.keys().cloned().collect()).unwrap_or_default())
}

/// Packages that ship with Node.js itself.
const BUNDLED: &[&str] = &["npm", "corepack"];

/// Global packages of one Node.js version.
pub fn list_globals(node_version: &str) -> Result<Vec<GlobalPackage>> {
    let json = npm_json(node_version, &["ls", "--global", "--depth=0", "--json"])?;
    let mut out: Vec<GlobalPackage> = json
        .get("dependencies")
        .and_then(|d| d.as_object())
        .into_iter()
        .flatten()
        .map(|(name, info)| GlobalPackage {
            name: name.clone(),
            version: info.get("version").and_then(|v| v.as_str()).unwrap_or("?").to_string(),
            bundled: BUNDLED.contains(&name.as_str()),
        })
        .collect();
    out.sort_by(|a, b| (a.bundled, &a.name).cmp(&(b.bundled, &b.name)));
    Ok(out)
}

/// Global packages of one Node.js version that have a newer release.
pub fn outdated_globals(node_version: &str) -> Result<Vec<OutdatedPackage>> {
    let json = npm_json(node_version, &["outdated", "--global", "--json"])?;
    Ok(json
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, info)| {
            let latest = info.get("latest")?.as_str()?.to_string();
            let current = info.get("current").and_then(|c| c.as_str());
            (current != Some(latest.as_str())).then(|| OutdatedPackage { name: name.clone(), latest })
        })
        .collect())
}

/// Install / update / remove global packages of one Node.js version.
pub fn globals_command(node_version: &str, action: PackageAction, packages: &[String]) -> Result<Command> {
    let specs: Vec<String> = match action {
        // `npm update -g` stays inside semver ranges; installing `@latest` really updates.
        PackageAction::Update => packages.iter().map(|p| format!("{p}@latest")).collect(),
        _ => packages.to_vec(),
    };
    let verb = match action {
        PackageAction::Install | PackageAction::Update => "install",
        PackageAction::Remove => "uninstall",
    };
    let mut args = vec![verb, "--global", "--no-fund", "--no-audit"];
    args.extend(specs.iter().map(String::as_str));
    npm_command(node_version, &args)
}

/// Check that npm really is `npm_version` after an install.
pub fn verify_install(node_version: &str, npm_version: &str) -> Result<()> {
    match bundled_version(node_version) {
        Some(v) if v == npm_version => Ok(()),
        Some(v) => bail!("npm reports {v} after installing {npm_version}"),
        None => bail!("npm is missing after the install"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(range: &str, node: &str) -> bool {
        let r = NpmRelease { version: Version::new(0, 0, 0), node_range: parse_range(range) };
        r.supports(&Version::parse(node).unwrap())
    }

    #[test]
    fn engine_ranges() {
        assert!(ok("^18.17.0 || >=20.5.0", "18.20.8"));
        assert!(!ok("^18.17.0 || >=20.5.0", "19.9.0"));
        assert!(ok("^18.17.0 || >=20.5.0", "26.13.1"));
        assert!(ok(">=14.17.0 <15", "14.18.0"));
        assert!(!ok(">=14.17.0 <15", "16.0.0"));
        assert!(ok(">= 6", "8.0.0"));
        assert!(ok("*", "4.0.0"));
        assert!(ok("^14.17.0 || ^16.13.0 || >=18.0.0", "19.9.0"));
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore = "network"]
    fn choices_from_registry() {
        let releases = super::fetch_releases().unwrap();
        let c19 = super::compatible_choices(&releases, "19.9.0");
        let c26 = super::compatible_choices(&releases, "26.13.1");
        println!("19.9.0 -> {c19:?}\n26.13.1 -> {c26:?}");
        assert_eq!(c19.first().map(String::as_str), Some("9.9.4"));
    }
}

#[cfg(test)]
mod globals_live {
    #[test]
    #[ignore = "needs an installed Node.js; read-only"]
    fn list_and_outdated() {
        let v = crate::runtime::installed_versions(crate::runtime::Runtime::Node).into_iter().next().expect("no Node installed");
        let list = super::list_globals(&v).unwrap();
        println!("{v}: {list:?}");
        assert!(list.iter().any(|p| p.name == "npm" && p.bundled));
        println!("outdated: {:?}", super::outdated_globals(&v).unwrap());
    }
}
