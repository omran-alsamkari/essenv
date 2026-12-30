//! `go install`: command-line tools of one Go version, built into that version's `gobin`.
//!
//! Go has no package registry: a tool is its package path (`golang.org/x/tools/gopls`), and what is
//! installed is read back from the exes (`go version -m <gobin>` prints each one's package path,
//! module and version). Versions come from Go's module proxy (`proxy.golang.org`), which knows
//! modules, not packages: the package path is shortened until the proxy knows a module (and no further: a module
//! without tags answers with an empty list, and its parent is another module).

use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::packages::{GlobalPackage, OutdatedPackage, PackageAction, PackageHit};
use crate::runtime::{self, Runtime, version_key};

const PROXY: &str = "https://proxy.golang.org";

/// One exe in a version's gobin.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tool {
    exe: String,
    /// What `go install` takes: `github.com/go-delve/delve/cmd/dlv`.
    path: String,
    /// Its module: `github.com/go-delve/delve`.
    module: String,
    /// Without the `v`: `1.25.0` (or `(devel)` for a local build).
    version: String,
}

fn need_go(version: &str) -> Result<()> {
    if !runtime::exe_path(Runtime::Go, version).is_file() {
        bail!("Go {version} is not installed");
    }
    Ok(())
}

fn installed(version: &str) -> Result<Vec<Tool>> {
    need_go(version)?;
    let dir = crate::go::gobin(version);
    let has_exes = std::fs::read_dir(&dir).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")));
    if !has_exes {
        return Ok(Vec::new());
    }
    let out = crate::go::command(version).args(["version", "-m"]).arg(&dir).output().context("running go version -m")?;
    Ok(parse_version_m(&String::from_utf8_lossy(&out.stdout)))
}

/// `go version -m <dir>` prints, per exe:
/// ```text
/// C:\...\gobin\dlv.exe: go1.27.5
///         path    github.com/go-delve/delve/cmd/dlv
///         mod     github.com/go-delve/delve       v1.25.0 h1:...
///         dep     ...
/// ```
fn parse_version_m(text: &str) -> Vec<Tool> {
    let mut out = Vec::new();
    let mut cur: Option<Tool> = None;
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            out.extend(cur.take().filter(|t| !t.path.is_empty()));
            if let Some((exe, _)) = line.rsplit_once(": go") {
                cur = Some(Tool { exe: exe.to_string(), path: String::new(), module: String::new(), version: String::new() });
            }
            continue;
        }
        let Some(t) = cur.as_mut() else { continue };
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["path", p, ..] => t.path = p.to_string(),
            ["mod", m, v, ..] => {
                t.module = m.to_string();
                t.version = v.trim_start_matches('v').to_string();
            }
            _ => {}
        }
    }
    out.extend(cur.filter(|t| !t.path.is_empty()));
    out
}

pub fn list(version: &str) -> Result<Vec<GlobalPackage>> {
    Ok(installed(version)?.into_iter().map(|t| GlobalPackage { name: t.path, version: t.version, bundled: false }).collect())
}

/// Installed tools whose module has a newer release (what `go install ...@latest` gets: never a
/// prerelease while the module has releases).
pub fn outdated(version: &str) -> Result<Vec<OutdatedPackage>> {
    let tools = installed(version)?;
    let found: Vec<Option<OutdatedPackage>> = std::thread::scope(|scope| {
        let handles: Vec<_> = tools
            .iter()
            .map(|t| {
                scope.spawn(move || {
                    let latest = update_for(&t.version, &module_versions(&t.module).ok()??)?;
                    Some(OutdatedPackage { name: t.path.clone(), latest })
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    Ok(found.into_iter().flatten().collect())
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Text(String),
}

/// Go's (semver's) order of versions: `1.0.0-rc.1` comes before `1.0.0`.
fn order(v: &str) -> (Vec<u64>, bool, Vec<Part>) {
    let (base, pre) = v.split_once('-').map_or((v, None), |(b, p)| (b, Some(p)));
    let parts = pre.unwrap_or_default().split('.').map(|p| p.parse().map_or_else(|_| Part::Text(p.to_string()), Part::Number)).collect();
    (version_key(base), pre.is_none(), parts)
}

/// The newest release of `versions` (newest first), when it is newer than `installed`.
fn update_for(installed: &str, versions: &[String]) -> Option<String> {
    let latest = versions.iter().find(|v| !v.contains('-'))?;
    (installed != "(devel)" && order(latest) > order(installed)).then(|| latest.clone())
}

/// The proxy spells upper-case letters as `!` + lower case (`github.com/!azure/...`).
fn escape(path: &str) -> String {
    path.chars().flat_map(|c| if c.is_ascii_uppercase() { vec!['!', c.to_ascii_lowercase()] } else { vec![c] }).collect()
}

/// Where a package path's module may start: the path itself, then shorter, down to `host/owner`.
fn module_candidates(path: &str) -> Vec<String> {
    let parts: Vec<&str> = path.split('/').collect();
    (2..=parts.len()).rev().map(|n| parts[..n].join("/")).collect()
}

/// Released versions of a module, newest first, without the `v`. None: the proxy knows no such
/// module (404 / 410). A module without tagged releases is Some(empty): the proxy answers 200 with
/// an empty list, and its parent path must not be tried then (it is another module).
fn module_versions(module: &str) -> Result<Option<Vec<String>>> {
    let resp = runtime::http()?.get(format!("{PROXY}/{}/@v/list", escape(module))).send()?;
    if matches!(resp.status().as_u16(), 404 | 410) {
        return Ok(None);
    }
    let resp = resp.error_for_status()?;
    let mut v: Vec<String> = resp.text()?.lines().map(|l| l.trim().trim_start_matches('v').to_string()).filter(|l| !l.is_empty()).collect();
    v.sort_by_key(|x| std::cmp::Reverse(order(x)));
    v.dedup();
    Ok(Some(v))
}

/// Versions of the module a package path belongs to: the longest path the proxy knows as a module
/// (empty when that module has no tagged releases; then only `@latest` installs it).
pub fn versions(path: &str) -> Result<Vec<String>> {
    for m in module_candidates(path) {
        if let Some(v) = module_versions(&m)? {
            return Ok(v);
        }
    }
    bail!("No Go module found for {path}")
}

/// Go has no package search: a typed package path that the proxy knows comes back as one hit.
pub fn search(query: &str) -> Result<Vec<PackageHit>> {
    let path = query.split('@').next().unwrap_or_default().trim();
    let looks_like_path = path.split('/').count() >= 2 && path.split('/').next().is_some_and(|h| h.contains('.'));
    if !looks_like_path {
        return Ok(Vec::new());
    }
    Ok(match versions(path) {
        Ok(v) => {
            // A module without tagged releases installs as `@latest` (its newest commit).
            let latest = v.into_iter().find(|x| x.chars().all(|c| c.is_ascii_digit() || c == '.')).unwrap_or_else(|| "latest".into());
            vec![PackageHit { name: path.to_string(), version: latest, description: "Go package (type the full path)".into() }]
        }
        Err(_) => Vec::new(),
    })
}

/// What `go install` gets: `@latest` when no version is given, and the `v` Go's versions carry.
fn install_spec(spec: &str) -> String {
    match spec.split_once('@') {
        None => format!("{spec}@latest"),
        Some((p, v)) if v.starts_with(|c: char| c.is_ascii_digit()) => format!("{p}@v{v}"),
        Some(_) => spec.to_string(),
    }
}

/// The exes of installed tools.
fn exes(version: &str, packages: &[String]) -> Result<Vec<String>> {
    let tools = installed(version)?;
    let exe = |p: &String| {
        let path = p.split('@').next().unwrap_or_default();
        let t = tools.iter().find(|t| t.path == path).with_context(|| format!("{path} is not installed in Go {version}"))?;
        Ok(t.exe.clone())
    };
    packages.iter().map(exe).collect()
}

/// Run after a remove: `del` also says it worked when an exe is in use and still there.
pub fn verify_removed(version: &str, packages: &[String]) -> Result<crate::tasks::Verify> {
    let exes = exes(version, packages)?;
    Ok(Box::new(move || still_there(&exes)))
}

fn still_there(exes: &[String]) -> Result<()> {
    if let Some(exe) = exes.iter().find(|e| std::path::Path::new(e).exists()) {
        bail!("{exe} is in use: close it and try again");
    }
    Ok(())
}

/// Install / update run `go install <path>@<version>` (one after another: Go builds each in its own
/// module); remove deletes the tool's exe from the version's gobin.
pub fn command(version: &str, action: PackageAction, packages: &[String]) -> Result<Command> {
    need_go(version)?;
    match action {
        PackageAction::Install | PackageAction::Update => {
            let line = packages.iter().map(|p| format!("go install {}", install_spec(p))).collect::<Vec<_>>().join(" && ");
            Ok(crate::go::shell(version, &line))
        }
        PackageAction::Remove => {
            let exes: Vec<String> = exes(version, packages)?.iter().map(|e| format!("\"{e}\"")).collect();
            Ok(crate::go::shell(version, &format!("del /F /Q {}", exes.join(" "))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remove_that_left_the_exe_is_an_error() {
        let here = std::env::current_exe().unwrap().display().to_string();
        assert!(still_there(&["C:/nowhere/gone.exe".into(), here.clone()]).unwrap_err().to_string().contains(&here));
        still_there(&["C:/nowhere/gone.exe".into()]).unwrap();
    }

    #[test]
    fn reads_tools_from_go_version_m() {
        let text = "C:\\E\\gobin\\dlv.exe: go1.27.5\n\tpath\tgithub.com/go-delve/delve/cmd/dlv\n\tmod\tgithub.com/go-delve/delve\tv1.25.0\th1:abc=\n\tdep\tgolang.org/x/sys\tv0.30.0\th1:x=\n\tbuild\t-compiler=gc\nC:\\E\\gobin\\hello.exe: go1.27.5\n\tpath\tgolang.org/x/example/hello\n\tmod\tgolang.org/x/example/hello\tv0.0.0-20250101000000-abcdef123456\th1:y=\nC:\\E\\gobin\\mine.exe: go1.27.5\n\tpath\texample.com/mine\n\tmod\texample.com/mine\t(devel)\t\n";
        let t = parse_version_m(text);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0], Tool { exe: "C:\\E\\gobin\\dlv.exe".into(), path: "github.com/go-delve/delve/cmd/dlv".into(), module: "github.com/go-delve/delve".into(), version: "1.25.0".into() });
        assert_eq!(t[1].version, "0.0.0-20250101000000-abcdef123456");
        assert_eq!(t[2].version, "(devel)");
        assert!(parse_version_m("").is_empty());
    }

    #[test]
    fn prereleases_are_not_updates() {
        let mut v: Vec<String> = ["0.20.0", "0.21.0-pre.1", "0.21.0-pre.2", "0.19.1"].map(String::from).to_vec();
        v.sort_by_key(|x| std::cmp::Reverse(order(x)));
        assert_eq!(v, ["0.21.0-pre.2", "0.21.0-pre.1", "0.20.0", "0.19.1"]);
        assert_eq!(update_for("0.20.0", &v), None, "@latest installs 0.20.0 again: an update for ever");
        assert_eq!(update_for("0.19.1", &v).as_deref(), Some("0.20.0"));
        assert_eq!(update_for("0.21.0-pre.1", &v), None);
        assert_eq!(update_for("0.20.0-pre.1", &v).as_deref(), Some("0.20.0"), "its release is out");
        assert_eq!(update_for("(devel)", &v), None);
        assert_eq!(update_for("1.0.0", &["2.0.0-rc.1".to_string()]), None);
        assert!(order("1.0.0-rc.1") > order("1.0.0-beta.2") && order("1.0.0") > order("1.0.0-rc.1"));
    }

    #[test]
    fn specs_get_latest_and_the_v() {
        assert_eq!(install_spec("golang.org/x/tools/gopls"), "golang.org/x/tools/gopls@latest");
        assert_eq!(install_spec("golang.org/x/tools/gopls@0.20.0"), "golang.org/x/tools/gopls@v0.20.0");
        assert_eq!(install_spec("golang.org/x/tools/gopls@v0.20.0"), "golang.org/x/tools/gopls@v0.20.0");
        assert_eq!(install_spec("github.com/air-verse/air@latest"), "github.com/air-verse/air@latest");
    }

    #[test]
    fn module_paths_for_the_proxy() {
        assert_eq!(module_candidates("github.com/go-delve/delve/cmd/dlv"), ["github.com/go-delve/delve/cmd/dlv", "github.com/go-delve/delve/cmd", "github.com/go-delve/delve", "github.com/go-delve"]);
        assert_eq!(escape("github.com/Azure/azure-sdk"), "github.com/!azure/azure-sdk");
    }

    #[test]
    fn a_missing_go_is_an_error() {
        assert!(command("0.0.0", PackageAction::Install, &["golang.org/x/tools/gopls".into()]).is_err());
        assert!(list("0.0.0").is_err());
    }

    #[test]
    #[ignore = "network"]
    fn live_proxy() {
        let v = versions("github.com/go-delve/delve/cmd/dlv").unwrap();
        assert!(version_key(&v[0]) >= version_key("1.25.0"), "{:?}", &v[..3]);
        let hits = search("golang.org/x/tools/gopls").unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        // A module without tags is found as itself, not as its parent: no versions, `latest`.
        assert_eq!(versions("golang.org/x/example/hello").unwrap(), Vec::<String>::new());
        assert_eq!(search("golang.org/x/example/hello").unwrap()[0].version, "latest");
        assert!(versions("golang.org/x/nonexistent-essenv-e2e/tool").is_err());
        assert!(search("gopls").unwrap().is_empty());
    }
}
