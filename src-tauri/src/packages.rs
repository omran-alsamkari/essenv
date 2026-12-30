//! Globally installed packages of a package manager (npm globals, later pip and Composer).
//!
//! Listing is quick and local; `outdated` asks the registry. Install / update / remove return a
//! command that the caller runs as a task (see `tasks.rs`) so the user sees live output.

use std::process::Command;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{cargo, composer, go_tools, npm, pub_global, python, uv};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum PackageManager {
    /// Global npm packages of one Node.js version.
    Npm,
    /// `composer global` packages of one PHP version (per-version COMPOSER_HOME).
    Composer,
    /// Packages installed in one Python version (uv when installed, otherwise pip).
    Pip,
    /// Python command-line tools, each in its own environment (`uv tool`). Not per version.
    UvTool,
    /// Rust command-line tools built with `cargo install` into Essenv's cargo. Not per version.
    Cargo,
    /// `dart pub global` packages of one Flutter version (per-version PUB_CACHE).
    Pub,
    /// `go install` tools of one Go version (per-version GOBIN).
    Go,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct GlobalPackage {
    pub name: String,
    pub version: String,
    /// Ships with the runtime (e.g. npm, corepack): managed elsewhere, cannot be removed here.
    pub bundled: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct OutdatedPackage {
    pub name: String,
    pub latest: String,
}

/// A search result from the package registry.
#[derive(Debug, Clone, Serialize, Type)]
pub struct PackageHit {
    pub name: String,
    pub version: String,
    pub description: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
pub enum PackageAction {
    Install,
    Update,
    Remove,
}

/// Package names / specs go to a shell (`cmd /C`), so only allow what package names use.
fn check_spec(spec: &str) -> Result<()> {
    let ok = !spec.is_empty()
        && !spec.starts_with('-')
        && spec.chars().all(|c| c.is_ascii_alphanumeric() || "@/._~^+-:=[]".contains(c));
    if !ok {
        bail!("'{spec}' is not a valid package name");
    }
    Ok(())
}

/// Global packages are kept per runtime version, so the version is required (except uv tools).
fn need_version(pm: PackageManager, version: Option<&str>) -> Result<&str> {
    version.ok_or_else(|| anyhow::anyhow!("{pm:?} needs a runtime version"))
}

pub fn list(pm: PackageManager, version: Option<&str>) -> Result<Vec<GlobalPackage>> {
    match pm {
        PackageManager::Npm => npm::list_globals(need_version(pm, version)?),
        PackageManager::Composer => composer::list_globals(need_version(pm, version)?),
        PackageManager::Pip => python::list_globals(need_version(pm, version)?),
        PackageManager::UvTool => uv::list_tools(),
        PackageManager::Cargo => cargo::list(),
        PackageManager::Pub => pub_global::list(need_version(pm, version)?),
        PackageManager::Go => go_tools::list(need_version(pm, version)?),
    }
}

pub fn outdated(pm: PackageManager, version: Option<&str>) -> Result<Vec<OutdatedPackage>> {
    match pm {
        PackageManager::Npm => npm::outdated_globals(need_version(pm, version)?),
        PackageManager::Composer => composer::outdated_globals(need_version(pm, version)?),
        PackageManager::Pip => python::outdated_globals(need_version(pm, version)?),
        PackageManager::UvTool => uv::outdated_tools(),
        PackageManager::Cargo => cargo::outdated(),
        PackageManager::Pub => pub_global::outdated(need_version(pm, version)?),
        PackageManager::Go => go_tools::outdated(need_version(pm, version)?),
    }
}

/// Search the registry for packages matching `query`.
pub fn search(pm: PackageManager, query: &str) -> Result<Vec<PackageHit>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    match pm {
        PackageManager::Npm => npm::search(query),
        PackageManager::Composer => composer::search(query),
        PackageManager::Pip | PackageManager::UvTool => python::search(query),
        PackageManager::Cargo => cargo::search(query),
        PackageManager::Pub => pub_global::search(query),
        PackageManager::Go => go_tools::search(query),
    }
}

/// Published stable versions of a package, newest first (for switching an installed package).
pub fn versions(pm: PackageManager, name: &str) -> Result<Vec<String>> {
    check_spec(name)?;
    let mut list = match pm {
        PackageManager::Npm => npm::versions(name)?,
        PackageManager::Composer => composer::versions(name)?,
        PackageManager::Pip | PackageManager::UvTool => python::versions(name)?,
        PackageManager::Cargo => cargo::versions(name)?,
        PackageManager::Pub => pub_global::versions(name)?,
        PackageManager::Go => go_tools::versions(name)?,
    };
    // Stable only: prereleases (1.0.0-beta, 2.0.0-RC1, dev-main) are rarely what you want here.
    list.retain(|v| {
        let v = v.trim_start_matches('v');
        !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.')
    });
    list.sort_by_key(|v| std::cmp::Reverse(crate::runtime::version_key(v)));
    list.dedup();
    list.truncate(300);
    Ok(list)
}

pub fn action_command(
    pm: PackageManager,
    version: Option<&str>,
    action: PackageAction,
    packages: &[String],
) -> Result<Command> {
    if packages.is_empty() {
        bail!("No package selected");
    }
    for p in packages {
        check_spec(p)?;
    }
    match pm {
        PackageManager::Npm => npm::globals_command(need_version(pm, version)?, action, packages),
        PackageManager::Composer => composer::globals_command(need_version(pm, version)?, action, packages),
        PackageManager::Pip => python::globals_command(need_version(pm, version)?, action, packages),
        PackageManager::UvTool => uv::tools_command(action, packages),
        PackageManager::Cargo => cargo::command(action, packages),
        PackageManager::Pub => pub_global::command(need_version(pm, version)?, action, packages),
        PackageManager::Go => go_tools::command(need_version(pm, version)?, action, packages),
    }
}

/// The check after the command, where its exit code does not tell.
pub fn verify(pm: PackageManager, version: Option<&str>, action: PackageAction, packages: &[String]) -> Result<Option<crate::tasks::Verify>> {
    match (pm, action) {
        (PackageManager::Go, PackageAction::Remove) => go_tools::verify_removed(need_version(pm, version)?, packages).map(Some),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::check_spec;

    #[test]
    fn package_specs() {
        for ok in ["typescript", "@nestjs/cli", "pnpm@9.1.0", "laravel/installer", "@angular/cli@^18", "requests==2.32.3", "uvicorn[standard]"] {
            assert!(check_spec(ok).is_ok(), "{ok}");
        }
        for bad in ["", "a&calc", "x | y", "\"q\"", "-g", "a b", "%PATH%", "a>b"] {
            assert!(check_spec(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod versions_live {
    use super::*;

    #[test]
    #[ignore = "network"]
    fn package_versions() {
        let npm = versions(PackageManager::Npm, "@nestjs/cli").unwrap();
        let composer = versions(PackageManager::Composer, "laravel/installer").unwrap();
        println!("npm {} first {:?}\ncomposer {} first {:?}", npm.len(), &npm[..3], composer.len(), &composer[..3]);
        assert!(npm.iter().all(|v| !v.contains('-')) && composer.iter().all(|v| !v.starts_with('v')));
        assert!(composer.contains(&"4.5.1".to_string()));
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;

    const ALL: [PackageManager; 7] = [
        PackageManager::Npm,
        PackageManager::Composer,
        PackageManager::Pip,
        PackageManager::UvTool,
        PackageManager::Cargo,
        PackageManager::Pub,
        PackageManager::Go,
    ];

    fn err(pm: PackageManager, version: Option<&str>, packages: &[&str]) -> String {
        let packages: Vec<String> = packages.iter().map(|p| p.to_string()).collect();
        match action_command(pm, version, PackageAction::Install, &packages) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    }

    /// Package names go into command lines: every manager checks them before running anything.
    #[test]
    fn every_manager_refuses_unsafe_names_and_empty_lists() {
        for pm in ALL {
            assert!(err(pm, Some("1.0.0"), &[]).contains("No package"), "{pm:?}");
            for bad in ["a&calc", "x | y", "-g", "%PATH%", "ok another&bad"] {
                assert!(!err(pm, Some("1.0.0"), &["ok", bad]).is_empty(), "{pm:?} accepted {bad:?}");
            }
        }
    }

    #[test]
    fn per_version_managers_need_a_version() {
        for pm in [PackageManager::Npm, PackageManager::Composer, PackageManager::Pip, PackageManager::Pub, PackageManager::Go] {
            assert!(err(pm, None, &["ok"]).contains("needs a runtime version"), "{pm:?}");
        }
    }

    #[test]
    fn a_missing_runtime_version_is_an_error_not_a_crash() {
        // 0.0.0 is never installed: each manager says so instead of running a missing program.
        for pm in [PackageManager::Npm, PackageManager::Composer, PackageManager::Pip, PackageManager::Pub, PackageManager::Go] {
            assert!(!err(pm, Some("0.0.0"), &["ok"]).is_empty(), "{pm:?}");
        }
    }
}
