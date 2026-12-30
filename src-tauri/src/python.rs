//! Python-specific features: pip inside each installed Python version.

use std::collections::HashMap;
use std::process::Command;

use anyhow::{Result, bail};
use serde::Deserialize;

use crate::packages::{GlobalPackage, OutdatedPackage, PackageAction, PackageHit};
use crate::paths;
use crate::proc;
use crate::runtime::{self, Runtime, version_key};
use crate::uv;


/// pip version inside a Python version, from its `pip-X.Y.dist-info` folder (no process start).
pub fn pip_version(python_version: &str) -> Option<String> {
    let site = paths::install_dir(Runtime::Python, python_version).join("Lib").join("site-packages");
    std::fs::read_dir(site).ok()?.flatten().find_map(|e| {
        let name = e.file_name().into_string().ok()?;
        name.strip_prefix("pip-")?.strip_suffix(".dist-info").map(str::to_string)
    })
}

#[derive(Deserialize)]
struct PypiProject {
    releases: HashMap<String, Vec<PypiFile>>,
}

#[derive(Deserialize)]
struct PypiFile {
    #[serde(default)]
    requires_python: Option<String>,
    #[serde(default)]
    yanked: bool,
}

/// A pip release and the Python versions it supports (`requires_python`).
pub struct PipRelease {
    pub version: String,
    requires_python: Option<String>,
}

/// All stable, non-yanked pip releases, newest first.
pub fn fetch_pip_releases() -> Result<Vec<PipRelease>> {
    let project: PypiProject = runtime::http()?.get("https://pypi.org/pypi/pip/json").send()?.error_for_status()?.json()?;
    let mut out: Vec<PipRelease> = project
        .releases
        .into_iter()
        .filter(|(v, files)| {
            v.chars().all(|c| c.is_ascii_digit() || c == '.') && !files.is_empty() && !files.iter().all(|f| f.yanked)
        })
        .map(|(version, files)| PipRelease {
            requires_python: files.iter().find_map(|f| f.requires_python.clone()),
            version,
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    Ok(out)
}

/// Does `python` (e.g. "3.13.18") satisfy a PEP 440 `requires_python` spec like
/// ">=3.9" or ">=2.7,!=3.0.*,!=3.1.*"? Unknown clauses are treated as satisfied.
pub fn satisfies(python: &str, spec: &str) -> bool {
    let py = version_key(python);
    spec.split(',').map(str::trim).filter(|c| !c.is_empty()).all(|clause| {
        let (op, ver) = ["~=", "==", "!=", ">=", "<=", ">", "<"]
            .iter()
            .find_map(|op| clause.strip_prefix(op).map(|v| (*op, v.trim())))
            .unwrap_or(("", clause));
        if let Some(prefix) = ver.strip_suffix(".*") {
            // "!=3.0.*" / "==3.*": compare only the given parts.
            let p = version_key(prefix);
            let n = prefix.split('.').count();
            let same = py.iter().take(n).eq(p.iter().take(n));
            return if op == "!=" { !same } else { same };
        }
        let v = version_key(ver);
        match op {
            ">=" => py >= v,
            ">" => py > v,
            "<=" => py <= v,
            "<" => py < v,
            "==" => py == v,
            "!=" => py != v,
            "~=" => {
                // ~=3.8 means >=3.8, ==3.*
                let n = ver.split('.').count().saturating_sub(1).max(1);
                py >= v && py.iter().take(n).eq(v.iter().take(n))
            }
            _ => true,
        }
    })
}

/// The newest pip of each major that supports this Python version, newest first (pip 20+).
pub fn compatible_pip_choices(releases: &[PipRelease], python_version: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    releases
        .iter()
        .filter(|r| {
            let major = version_key(&r.version).first().copied().unwrap_or(0);
            major >= 20 && r.requires_python.as_deref().is_none_or(|s| satisfies(python_version, s)) && seen.insert(major)
        })
        .map(|r| r.version.clone())
        .collect()
}

/// `python -m pip install pip==X` for one Python version. Run it as a task.
pub fn install_pip_command(python_version: &str, pip_version: &str) -> Result<Command> {
    let python = runtime::exe_path(Runtime::Python, python_version);
    if !python.is_file() {
        bail!("Python {python_version} is not installed");
    }
    if !pip_version.chars().all(|c| c.is_ascii_digit() || c == '.') {
        bail!("'{pip_version}' is not a pip version");
    }
    let mut cmd = proc::command(python);
    cmd.args(["-m", "pip", "install", "--disable-pip-version-check", "--no-warn-script-location"])
        .arg(format!("pip=={pip_version}"));
    Ok(cmd)
}

pub fn verify_pip(python_version: &str, wanted: &str) -> Result<()> {
    match pip_version(python_version) {
        Some(v) if v == wanted => Ok(()),
        Some(v) => bail!("pip reports {v} after installing {wanted}"),
        None => bail!("pip is missing after the install"),
    }
}

/// Make `pip`, `pip3` and `pip3.X` work in a terminal for one Python version.
///
/// The portable Python builds ship the pip module but no `pip.exe` launchers, so `Scripts` (on PATH
/// for the default version) is empty. Each shim runs `python -m pip` from its own folder (relative
/// path: still works if the folder moves). Skipped where pip already made a real `pip.exe`
/// (e.g. after changing the pip version), since `.exe` wins over `.bat` anyway.
pub fn ensure_pip_shims(python_version: &str) -> Result<()> {
    let root = paths::install_dir(Runtime::Python, python_version);
    if !root.join("python.exe").is_file() {
        return Ok(());
    }
    let scripts = root.join("Scripts");
    std::fs::create_dir_all(&scripts)?;
    let minor: String = python_version.split('.').take(2).collect::<Vec<_>>().join(".");
    for name in ["pip".to_string(), "pip3".to_string(), format!("pip{minor}")] {
        let bat = scripts.join(format!("{name}.bat"));
        if scripts.join(format!("{name}.exe")).exists() || bat.exists() {
            continue;
        }
        std::fs::write(&bat, "@echo off\r\n\"%~dp0..\\python.exe\" -m pip %*\r\n")?;
    }
    Ok(())
}

// ------------------------------------------------------------------ global packages

fn python_exe(python_version: &str) -> Result<std::path::PathBuf> {
    let exe = runtime::exe_path(Runtime::Python, python_version);
    if !exe.is_file() {
        bail!("Python {python_version} is not installed");
    }
    Ok(exe)
}

/// `python -m pip <args>` for one Python version.
fn pip(python_version: &str, args: &[&str]) -> Result<Command> {
    let mut cmd = proc::command(python_exe(python_version)?);
    cmd.args(["-m", "pip"]).args(args).args(["--disable-pip-version-check", "--no-color"]);
    Ok(cmd)
}

/// `uv pip <args> --python <python.exe>`: same as pip, much faster. Used when uv is installed.
fn uv_pip(python_version: &str, args: &[&str]) -> Result<Command> {
    let mut cmd = proc::command(uv::exe());
    cmd.arg("pip").args(args).arg("--python").arg(python_exe(python_version)?).env("NO_COLOR", "1");
    Ok(cmd)
}

fn json_output(mut cmd: Command) -> Result<serde_json::Value> {
    let out = cmd.output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    match stdout.find(['[', '{']) {
        Some(i) => Ok(serde_json::from_str(&stdout[i..])?),
        None if out.status.success() => Ok(serde_json::Value::Array(Vec::new())),
        None => {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("{}", err.lines().find(|l| !l.trim().is_empty()).unwrap_or("pip failed"))
        }
    }
}

/// Packages that ship with Python: managed on the pip tab, not removable here.
const BUNDLED: &[&str] = &["pip"];

/// Packages installed in one Python version that nothing else depends on (what you installed).
pub fn list_globals(python_version: &str) -> Result<Vec<GlobalPackage>> {
    let json = json_output(pip(python_version, &["list", "--format=json", "--not-required"])?)?;
    let mut out: Vec<GlobalPackage> = json
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p.get("name")?.as_str()?.to_string();
            Some(GlobalPackage {
                bundled: BUNDLED.contains(&name.to_ascii_lowercase().as_str()),
                version: p.get("version").and_then(|v| v.as_str()).unwrap_or("?").to_string(),
                name,
            })
        })
        .collect();
    out.sort_by(|a, b| (a.bundled, a.name.to_ascii_lowercase()).cmp(&(b.bundled, b.name.to_ascii_lowercase())));
    Ok(out)
}

/// Installed packages with a newer release on PyPI.
pub fn outdated_globals(python_version: &str) -> Result<Vec<OutdatedPackage>> {
    let cmd = if uv::installed() {
        uv_pip(python_version, &["list", "--outdated", "--format", "json"])?
    } else {
        pip(python_version, &["list", "--outdated", "--format=json"])?
    };
    Ok(json_output(cmd)?
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(OutdatedPackage {
                name: p.get("name")?.as_str()?.to_string(),
                latest: p.get("latest_version")?.as_str()?.to_string(),
            })
        })
        .collect())
}

/// Runs inside the target Python: prints (JSON) the packages to uninstall so that removing
/// `argv` leaves no orphaned dependencies. A dependency goes too when only removed packages need it,
/// unless the user installed it too: pip and uv put a `REQUESTED` file next to what was asked for.
const ORPHANS_SCRIPT: &str = r#"
import json, re, sys
from importlib.metadata import distributions
norm = lambda n: re.sub(r"[-_.]+", "-", n).lower()
reqs = {}
needs = {}  # with the dependencies of extras: Python does not tell which extras were installed
keep = {"pip", "setuptools", "wheel"}
for d in distributions():
    name = d.metadata["Name"]
    if not name:
        continue
    name = norm(name)
    deps, extras = set(), set()
    for r in d.requires or []:
        m = re.match(r"\s*([A-Za-z0-9][A-Za-z0-9._-]*)", r)
        if m:
            (extras if re.search(r"extra\s*==", r) else deps).add(norm(m.group(1)))
    reqs[name] = deps
    needs[name] = deps | extras
    if d.read_text("REQUESTED") is not None:
        keep.add(name)
remove = {norm(a) for a in sys.argv[1:]}
changed = True
while changed:
    changed = False
    for cand in {d for r in remove for d in reqs.get(r, ())} - remove - keep:
        users = [n for n, deps in needs.items() if cand in deps and n not in remove]
        if not users and cand in reqs:
            remove.add(cand)
            changed = True
print(json.dumps(sorted(remove)))
"#;

/// The packages to uninstall so removing `packages` leaves no orphaned dependencies.
fn with_orphans(python_version: &str, packages: &[String]) -> Result<Vec<String>> {
    let out = proc::command(python_exe(python_version)?)
        .args(["-c", ORPHANS_SCRIPT])
        .args(packages)
        .output()?;
    let list: Vec<String> = serde_json::from_slice(&out.stdout).unwrap_or_default();
    Ok(if list.is_empty() { packages.to_vec() } else { list })
}

/// Install / update / remove packages in one Python version (uv when installed, else pip).
/// Removing also removes dependencies that nothing else needs any more.
pub fn globals_command(python_version: &str, action: PackageAction, packages: &[String]) -> Result<Command> {
    let packages = match action {
        PackageAction::Remove => with_orphans(python_version, packages)?,
        _ => packages.to_vec(),
    };
    let names: Vec<&str> = packages.iter().map(String::as_str).collect();
    fn join<'a>(base: &[&'a str], names: &[&'a str]) -> Vec<&'a str> {
        [base, names].concat()
    }
    let with = |base: &[&'static str]| join(base, &names);
    if uv::installed() {
        match action {
            PackageAction::Install => uv_pip(python_version, &with(&["install"])),
            PackageAction::Update => uv_pip(python_version, &with(&["install", "--upgrade"])),
            PackageAction::Remove => uv_pip(python_version, &with(&["uninstall"])),
        }
    } else {
        match action {
            PackageAction::Install => pip(python_version, &with(&["install", "--no-warn-script-location"])),
            PackageAction::Update => pip(python_version, &with(&["install", "--upgrade", "--no-warn-script-location"])),
            PackageAction::Remove => pip(python_version, &with(&["uninstall", "--yes"])),
        }
    }
}

/// PyPI has no search API: look the query up as an exact package name.
pub fn search(query: &str) -> Result<Vec<PackageHit>> {
    let name = query.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Ok(Vec::new());
    }
    let resp = runtime::http()?.get(format!("https://pypi.org/pypi/{name}/json")).send()?;
    if !resp.status().is_success() {
        return Ok(Vec::new());
    }
    let json: serde_json::Value = resp.json()?;
    let info = &json["info"];
    Ok(vec![PackageHit {
        name: info["name"].as_str().unwrap_or(name).to_string(),
        version: info["version"].as_str().unwrap_or("").to_string(),
        description: info["summary"].as_str().unwrap_or("").to_string(),
    }])
}

/// All published versions of a PyPI package.
pub fn versions(name: &str) -> Result<Vec<String>> {
    let json: serde_json::Value =
        runtime::http()?.get(format!("https://pypi.org/pypi/{name}/json")).send()?.error_for_status()?.json()?;
    Ok(json["releases"]
        .as_object()
        .map(|r| r.iter().filter(|(_, files)| files.as_array().is_some_and(|f| !f.is_empty())).map(|(v, _)| v.clone()).collect())
        .unwrap_or_default())
}

// ------------------------------------------------------------------ config files

/// `pip.ini` (`%APPDATA%\pip\pip.ini`) or `uv.toml` (`%APPDATA%\uv\uv.toml`): user-level settings.
pub fn config_file(name: &str) -> Result<std::path::PathBuf> {
    let appdata = dirs::config_dir().ok_or_else(|| anyhow::anyhow!("Could not find %APPDATA%"))?;
    match name {
        "pip.ini" => Ok(appdata.join("pip").join("pip.ini")),
        "uv.toml" => Ok(appdata.join("uv").join("uv.toml")),
        _ => bail!("unknown config file {name}"),
    }
}

pub fn read_config(name: &str) -> Result<(String, String)> {
    let path = config_file(name)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    Ok((path.display().to_string(), text))
}

pub fn write_config(name: &str, text: &str) -> Result<()> {
    let path = config_file(name)?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(path, text)?;
    Ok(())
}

// ------------------------------------------------------------------ virtual environments

/// `.venv` of a project folder.
#[derive(Debug, serde::Serialize, specta::Type)]
pub struct VenvInfo {
    pub folder: String,
    pub exists: bool,
    /// Python version the venv was created with (from pyvenv.cfg).
    pub python: Option<String>,
    pub has_requirements: bool,
    pub has_pyproject: bool,
}

fn project_dir(folder: &str) -> Result<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(folder);
    if !dir.is_dir() {
        bail!("Folder not found: {folder}");
    }
    Ok(dir)
}

/// Python inside a project's `.venv`, if there is one.
pub fn venv_python(folder: &std::path::Path) -> Option<std::path::PathBuf> {
    Some(folder.join(".venv").join("Scripts").join("python.exe")).filter(|p| p.is_file())
}

pub fn venv_info(folder: &str) -> Result<VenvInfo> {
    let dir = project_dir(folder)?;
    let cfg = std::fs::read_to_string(dir.join(".venv").join("pyvenv.cfg")).unwrap_or_default();
    // "version_info = 3.13.18" (uv) or "version = 3.13.18" (venv)
    let python = cfg.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        matches!(k.trim(), "version_info" | "version").then(|| v.trim().to_string())
    });
    Ok(VenvInfo {
        folder: folder.to_string(),
        exists: venv_python(&dir).is_some(),
        python,
        has_requirements: dir.join("requirements.txt").is_file(),
        has_pyproject: dir.join("pyproject.toml").is_file(),
    })
}

/// Create (or recreate) `<folder>\.venv` with a Python version. Run it as a task.
pub fn venv_create_command(folder: &str, python_version: &str) -> Result<Command> {
    let dir = project_dir(folder)?;
    let python = python_exe(python_version)?;
    let mut cmd = if uv::installed() {
        let mut c = proc::command(uv::exe());
        c.args(["venv", ".venv", "--python"]).arg(&python).args(["--clear", "--seed"]).env("UV_PYTHON_DOWNLOADS", "never");
        c
    } else {
        let mut c = proc::command(&python);
        c.args(["-m", "venv", "--clear", ".venv"]);
        c
    };
    cmd.current_dir(dir).env("NO_COLOR", "1");
    Ok(cmd)
}

/// Install the project's dependencies into its `.venv` (requirements.txt, else pyproject.toml).
pub fn venv_install_command(folder: &str) -> Result<Command> {
    let dir = project_dir(folder)?;
    let Some(python) = venv_python(&dir) else {
        bail!("Create the virtual environment first");
    };
    let source = if dir.join("requirements.txt").is_file() {
        "requirements.txt"
    } else if dir.join("pyproject.toml").is_file() {
        "pyproject.toml"
    } else {
        bail!("No requirements.txt or pyproject.toml in this folder");
    };
    let mut cmd = if uv::installed() {
        let mut c = proc::command(uv::exe());
        c.args(["pip", "install", "-r", source, "--python"]).arg(&python);
        c
    } else if source == "requirements.txt" {
        let mut c = proc::command(&python);
        c.args(["-m", "pip", "install", "--disable-pip-version-check", "-r", source]);
        c
    } else {
        // pip cannot read dependencies from pyproject.toml without installing the project itself.
        let mut c = proc::command(&python);
        c.args(["-m", "pip", "install", "--disable-pip-version-check", "-e", "."]);
        c
    };
    cmd.current_dir(dir).env("NO_COLOR", "1");
    Ok(cmd)
}

/// Delete `<folder>\.venv`.
pub fn venv_delete(folder: &str) -> Result<()> {
    let venv = project_dir(folder)?.join(".venv");
    // Only ever delete a real virtual environment.
    if !venv.join("pyvenv.cfg").is_file() {
        bail!("No virtual environment in this folder");
    }
    // Refuses while a program of it runs, instead of deleting half of it.
    crate::paths::remove_folder(&venv)
}

#[cfg(test)]
mod tests {
    use super::satisfies;

    #[test]
    fn requires_python() {
        assert!(satisfies("3.13.18", ">=3.10"));
        assert!(!satisfies("3.9.25", ">=3.10"));
        assert!(satisfies("3.12.1", ">=2.7,!=3.0.*,!=3.1.*,!=3.2.*"));
        assert!(!satisfies("3.1.4", ">=2.7,!=3.0.*,!=3.1.*,!=3.2.*"));
        assert!(satisfies("3.8.20", "~=3.8"));
        assert!(!satisfies("4.0.0", "~=3.8"));
        assert!(satisfies("3.11.0", "<3.12"));
        assert!(satisfies("3.11.0", ""));
    }
}

#[cfg(test)]
mod live {
    /// Made-up packages in a temp folder: only the script runs, nothing is installed or removed.
    #[test]
    #[ignore = "needs an installed Python"]
    fn orphans_live() {
        let v = super::runtime::installed_versions(super::Runtime::Python).into_iter().next().expect("no Python installed");
        let dir = std::env::temp_dir().join("essenv-orphans-test");
        let _ = std::fs::remove_dir_all(&dir);
        let package = |name: &str, requires: &[&str], requested: bool| {
            let info = dir.join(format!("{}-1.0.dist-info", name.replace('-', "_")));
            std::fs::create_dir_all(&info).unwrap();
            let requires: String = requires.iter().map(|r| format!("Requires-Dist: {r}\n")).collect();
            std::fs::write(info.join("METADATA"), format!("Metadata-Version: 2.1\nName: {name}\nVersion: 1.0\n{requires}")).unwrap();
            if requested {
                std::fs::write(info.join("REQUESTED"), "").unwrap();
            }
        };
        package("e2e-app", &["e2e-alone", "e2e-Asked>=1", "e2e-shared", "e2e-extra (>=1)"], true);
        package("e2e-other", &["e2e-shared", "e2e-extra ; extra == 'fast'"], true);
        package("e2e-alone", &["e2e-deep"], false);
        package("e2e-deep", &[], false);
        package("e2e_asked", &[], true);
        package("e2e-shared", &[], false);
        package("e2e-extra", &[], false);
        let out = crate::proc::command(super::python_exe(&v).unwrap()).env("PYTHONPATH", &dir).args(["-c", super::ORPHANS_SCRIPT, "e2e-app"]).output().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let list: Vec<String> = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        assert_eq!(list, ["e2e-alone", "e2e-app", "e2e-deep"]);
    }

    #[test]
    #[ignore = "network"]
    fn pip_choices() {
        let r = super::fetch_pip_releases().unwrap();
        println!("3.13: {:?}\n3.8: {:?}", super::compatible_pip_choices(&r, "3.13.18"), super::compatible_pip_choices(&r, "3.8.20"));
        println!("installed pip in 3.13.18: {:?}", super::pip_version("3.13.18"));
    }
}


#[cfg(test)]
mod venv_live {
    use super::{ensure_pip_shims, paths, runtime, Runtime};
    #[test]
    #[ignore = "writes pip shims into the first installed Python version"]
    fn pip_shims_run_pip() {
        let Some(v) = runtime::installed_versions(Runtime::Python).into_iter().next() else {
            return; // no Python installed on this machine
        };
        ensure_pip_shims(&v).unwrap();
        let minor: String = v.split('.').take(2).collect::<Vec<_>>().join(".");
        let scripts = paths::install_dir(Runtime::Python, &v).join("Scripts");
        for name in ["pip", "pip3", &format!("pip{minor}")] {
            let exe = scripts.join(format!("{name}.exe"));
            let bat = scripts.join(format!("{name}.bat"));
            let out = crate::proc::command(if exe.exists() { exe } else { bat }).arg("--version").output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && text.starts_with("pip "), "{name}: {text}");
        }
    }

    #[test]
    #[ignore = "creates a venv in a temp folder using the installed Python 3.13"]
    fn venv_roundtrip() {
        let dir = std::env::temp_dir().join("essenv-venv-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("requirements.txt"), "six==1.17.0\n").unwrap();
        let folder = dir.to_string_lossy().to_string();
        let py = crate::runtime::installed_versions(crate::runtime::Runtime::Python).into_iter().next().unwrap();
        let ok1 = super::venv_create_command(&folder, &py).unwrap().status().unwrap().success();
        let info = super::venv_info(&folder).unwrap();
        let ok2 = super::venv_install_command(&folder).unwrap().status().unwrap().success();
        let six = crate::proc::command(super::venv_python(&dir).unwrap()).args(["-c", "import six; print(six.__version__)"]).output().unwrap();
        super::venv_delete(&folder).unwrap();
        let after = super::venv_info(&folder).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        println!("{info:?}\nsix in venv: {}\nafter delete exists={}", String::from_utf8_lossy(&six.stdout).trim(), after.exists);
        assert!(ok1 && ok2 && info.exists && !after.exists);
        assert_eq!(String::from_utf8_lossy(&six.stdout).trim(), "1.17.0");
    }
}
