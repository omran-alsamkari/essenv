//! MongoDB Compass, MongoDB's own GUI, as MongoDB's viewer: the "isolated" edition's Windows zip
//! (no telemetry, no update checks) from Compass's GitHub releases, sha256 from the release, into
//! `<data>\tools\compass\app`. It is a desktop app, not a server: Open starts it connected to
//! Essenv's MongoDB (the connection string as its argument) and it runs on its own. Its settings go
//! to `tools\compass\data` (`--user-data-dir`), not `%APPDATA%`, so Remove takes everything.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::proc;
use crate::tasks::TaskCtx;

const RELEASE: &str = "https://api.github.com/repos/mongodb-js/compass/releases/latest";
const EXE: &str = "MongoDBCompassIsolatedEdition.exe";

pub fn dir() -> PathBuf {
    crate::paths::data_dir().join("tools").join("compass")
}

fn app() -> PathBuf {
    dir().join("app")
}

fn data() -> PathBuf {
    dir().join("data")
}

fn version_file() -> PathBuf {
    dir().join("essenv-version.txt")
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct CompassStatus {
    pub version: String,
}

pub fn status() -> Option<CompassStatus> {
    if !app().join(EXE).is_file() {
        return None;
    }
    let version = std::fs::read_to_string(version_file()).ok()?.trim().to_string();
    (!version.is_empty()).then_some(CompassStatus { version })
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    /// "sha256:<hex>".
    digest: Option<String>,
}

/// The isolated edition's Windows zip of a release: (version, url, sha256).
fn pick_asset(release: &Release) -> Result<(String, String, String)> {
    let a = release
        .assets
        .iter()
        .find(|a| a.name.starts_with("mongodb-compass-isolated-") && a.name.ends_with("-win32-x64.zip"))
        .context("Compass's newest release has no Windows zip of the isolated edition")?;
    let sum = a.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).context("Compass's release lists no sha256 for its zip")?;
    Ok((release.tag_name.trim_start_matches('v').to_string(), a.browser_download_url.clone(), sum.to_string()))
}

/// Install the newest Compass (replacing an older one; its settings in `data` stay).
pub fn install(ctx: &TaskCtx) -> Result<String> {
    let release: Release = crate::runtime::http()?.get(RELEASE).send()?.error_for_status()?.json().context("reading Compass's newest release")?;
    let (version, url, sum) = pick_asset(&release)?;
    crate::validate::download_url(&url).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    std::fs::create_dir_all(crate::paths::downloads_dir())?;
    let zip_path = crate::paths::downloads_dir().join(format!("mongodb-compass-isolated-{version}.zip"));
    let tmp = dir().join(".tmp-app");
    let result = (|| -> Result<()> {
        crate::download::download(ctx, &url, &zip_path)?;
        (ctx.log)("Checking the download's sha256...".into());
        crate::download::check_sha256(&zip_path, &sum)?;
        (ctx.log)("Unpacking Compass (about 540 MB)...".into());
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&zip_path)?)?;
        for i in 0..zip.len() {
            ctx.check()?;
            let mut entry = zip.by_index(i)?;
            let Some(rel) = entry.enclosed_name() else { continue };
            let out = tmp.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)?;
            } else {
                if let Some(parent) = out.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::io::copy(&mut entry, &mut std::fs::File::create(&out)?)?;
            }
        }
        if !tmp.join(EXE).is_file() {
            bail!("Compass's zip has no {EXE}");
        }
        if app().exists() {
            crate::paths::remove_folder(&app())?;
        }
        std::fs::rename(&tmp, app()).context("moving Compass into place")?;
        std::fs::write(version_file(), &version)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&zip_path);
    let _ = std::fs::remove_dir_all(&tmp);
    result?;
    tracing::info!("installed MongoDB Compass {version}");
    (ctx.log)(format!("MongoDB Compass {version} is installed."));
    Ok(version)
}

/// The arguments Compass starts with: connect to `url`, keep its settings in Essenv's folder (an
/// Electron flag, which Compass refuses unless told to let flags it does not know through).
fn args(url: &str) -> Vec<String> {
    vec![url.to_string(), format!("--user-data-dir={}", data().display()), "--ignore-additional-command-line-flags".into()]
}

/// Start Compass connected to `url` (it runs on its own, like a terminal from Open shell).
pub fn open(url: &str) -> Result<()> {
    if status().is_none() {
        bail!("MongoDB Compass is not installed");
    }
    std::fs::create_dir_all(data())?;
    proc::visible(app().join(EXE)).args(args(url)).current_dir(app()).spawn().context("starting MongoDB Compass")?;
    Ok(())
}

/// Compass processes started from Essenv's folder (Remove and Update need them closed).
pub fn running() -> bool {
    let exe = app().join(EXE);
    let Ok(mut sys) = sysinfo::System::new() else { return false };
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| p.exe().is_some_and(|e| e == exe))
}

/// Delete Compass and its settings.
pub fn remove() -> Result<()> {
    if running() {
        bail!("Close MongoDB Compass first");
    }
    if dir().exists() {
        crate::paths::remove_folder(&dir())?;
    }
    tracing::info!("removed MongoDB Compass");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_isolated_windows_zip() {
        let release: Release = serde_json::from_str(
            r#"{"tag_name": "v1.53.4", "assets": [
              {"name": "mongodb-compass-1.53.4-win32-x64.zip", "browser_download_url": "https://github.com/a.zip", "digest": "sha256:aa"},
              {"name": "mongodb-compass-isolated-1.53.4-win32-x64.exe", "browser_download_url": "https://github.com/b.exe", "digest": "sha256:bb"},
              {"name": "mongodb-compass-isolated-1.53.4-win32-x64.zip", "browser_download_url": "https://github.com/c.zip", "digest": "sha256:cc"}]}"#,
        )
        .unwrap();
        assert_eq!(pick_asset(&release).unwrap(), ("1.53.4".into(), "https://github.com/c.zip".into(), "cc".into()));
    }

    #[test]
    fn starts_connected_with_its_settings_in_essenv() {
        let a = args("mongodb://127.0.0.1:27017/?directConnection=true");
        assert_eq!(a[0], "mongodb://127.0.0.1:27017/?directConnection=true");
        assert!(a[1].starts_with("--user-data-dir=") && a[1].ends_with(r"tools\compass\data"), "{}", a[1]);
        assert_eq!(a[2], "--ignore-additional-command-line-flags");
    }
}
