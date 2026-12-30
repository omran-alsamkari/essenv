//! `cargo install`: command-line tools built from crates.io into Essenv's `rust\cargo\bin`.
//!
//! Versions come from crates.io's sparse index (a CDN, no API rate limit), search from the
//! crates.io API (one request per search, with Essenv's user agent as crates.io asks).

use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::packages::{GlobalPackage, OutdatedPackage, PackageAction, PackageHit};
use crate::runtime::{self, version_key};
use crate::rust;

/// Installed crates (`cargo install --list`).
pub fn list() -> Result<Vec<GlobalPackage>> {
    if !rust::cargo_bin().join("cargo.exe").is_file() {
        bail!("Set up Rust first");
    }
    let out = rust::command("cargo").args(["install", "--list"]).output().context("running cargo")?;
    if !out.status.success() {
        bail!("cargo install --list failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(parse_list(&String::from_utf8_lossy(&out.stdout)))
}

/// Lines look like `ripgrep v14.1.0:` (binaries follow, indented) or, for git / path installs,
/// `foo v0.1.0 (https://github.com/...#abc):`.
fn parse_list(text: &str) -> Vec<GlobalPackage> {
    text.lines()
        .filter(|l| !l.starts_with(char::is_whitespace))
        .filter_map(|l| {
            let mut words = l.trim_end_matches(':').split_whitespace();
            let name = words.next()?;
            let version = words.next()?.trim_start_matches('v');
            Some(GlobalPackage { name: name.to_string(), version: version.to_string(), bundled: false })
        })
        .collect()
}

/// Installed crates with a newer stable release on crates.io.
pub fn outdated() -> Result<Vec<OutdatedPackage>> {
    let installed = list()?;
    let found: Vec<Option<OutdatedPackage>> = std::thread::scope(|scope| {
        let handles: Vec<_> = installed
            .iter()
            .map(|p| {
                scope.spawn(move || {
                    let latest = versions(&p.name).ok()?.into_iter().next()?;
                    (version_key(&latest) > version_key(&p.version))
                        .then(|| OutdatedPackage { name: p.name.clone(), latest })
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    Ok(found.into_iter().flatten().collect())
}

/// Path of a crate in the sparse index: `1/a`, `2/ab`, `3/a/abc`, `ca/rg/cargo-watch`.
fn index_path(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    match n.len() {
        1 => format!("1/{n}"),
        2 => format!("2/{n}"),
        3 => format!("3/{}/{n}", &n[..1]),
        _ => format!("{}/{}/{n}", &n[..2], &n[2..4]),
    }
}

/// Published, not yanked versions of a crate, newest first.
pub fn versions(name: &str) -> Result<Vec<String>> {
    let text = runtime::http()?
        .get(format!("https://index.crates.io/{}", index_path(name)))
        .send()?
        .error_for_status()
        .with_context(|| format!("'{name}' is not on crates.io"))?
        .text()?;
    Ok(parse_index(&text))
}

/// One JSON object per line: `{"name":"x","vers":"1.2.3","yanked":false,...}`. Stable only.
fn parse_index(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| !v["yanked"].as_bool().unwrap_or(false))
        .filter_map(|v| v["vers"].as_str().map(str::to_string))
        .filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
    out.dedup();
    out
}

/// crates.io search, most downloaded first.
pub fn search(query: &str) -> Result<Vec<PackageHit>> {
    let url = reqwest::Url::parse_with_params(
        "https://crates.io/api/v1/crates",
        &[("q", query), ("per_page", "10"), ("sort", "relevance")],
    )?;
    let doc: serde_json::Value = runtime::http()?.get(url).send()?.error_for_status()?.json()?;
    Ok(doc["crates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(PackageHit {
                name: c["name"].as_str()?.to_string(),
                version: c["max_stable_version"].as_str().or(c["max_version"].as_str())?.to_string(),
                description: c["description"].as_str().unwrap_or_default().trim().to_string(),
            })
        })
        .collect())
}

/// `cargo install <crate[@version]>...` (builds from source, so it runs as a task), `cargo install
/// <crate>` again to update (cargo replaces it when a newer version exists), `cargo uninstall`.
pub fn command(action: PackageAction, packages: &[String]) -> Result<Command> {
    if !rust::cargo_bin().join("cargo.exe").is_file() {
        bail!("Set up Rust first");
    }
    let mut cmd = rust::command("cargo");
    match action {
        PackageAction::Install | PackageAction::Update => cmd.arg("install").args(packages),
        PackageAction::Remove => cmd.arg("uninstall").args(packages),
    };
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_install_list() {
        let list = parse_list("cargo-watch v8.5.3:\n    cargo-watch.exe\nripgrep v14.1.0:\n    rg.exe\nfoo v0.1.0 (https://github.com/x/foo#abc):\n    foo.exe\n");
        let names: Vec<_> = list.iter().map(|p| (p.name.as_str(), p.version.as_str())).collect();
        assert_eq!(names, [("cargo-watch", "8.5.3"), ("ripgrep", "14.1.0"), ("foo", "0.1.0")]);
    }

    #[test]
    fn index_paths_and_versions() {
        assert_eq!(index_path("a"), "1/a");
        assert_eq!(index_path("ab"), "2/ab");
        assert_eq!(index_path("abc"), "3/a/abc");
        assert_eq!(index_path("Cargo-Watch"), "ca/rg/cargo-watch");
        let v = parse_index(
            "{\"vers\":\"1.0.0\",\"yanked\":false}\n{\"vers\":\"1.2.0\",\"yanked\":true}\n{\"vers\":\"1.1.0\",\"yanked\":false}\n{\"vers\":\"2.0.0-rc.1\",\"yanked\":false}\n",
        );
        assert_eq!(v, ["1.1.0", "1.0.0"]);
    }

    #[test]
    #[ignore = "network"]
    fn live_crates_io() {
        let v = versions("cargo-watch").unwrap();
        println!("cargo-watch: {:?}", &v[..3]);
        let hits = search("cargo watch").unwrap();
        println!("{:?}", hits.iter().map(|h| (&h.name, &h.version)).collect::<Vec<_>>());
        assert!(!hits.is_empty());
        println!("installed: {:?}", list().unwrap().iter().map(|p| &p.name).collect::<Vec<_>>());
    }
}
