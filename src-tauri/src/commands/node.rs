//! Node.js: .npmrc and the npm inside each version.

#[allow(unused_imports)]
use super::*;

pub fn npmrc_path() -> CmdResult<std::path::PathBuf> {
    dirs::home_dir().map(|h| h.join(".npmrc")).ok_or_else(|| "Could not find the user folder".into())
}

#[derive(Serialize, Type)]
pub struct Npmrc {
    path: String,
    /// Empty when the file does not exist yet.
    text: String,
}

/// The user's `~/.npmrc` (registry, proxy, auth tokens, ...).
#[tauri::command]
#[specta::specta]
pub fn read_npmrc() -> CmdResult<Npmrc> {
    let path = npmrc_path()?;
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    Ok(Npmrc { path: path.display().to_string(), text })
}

#[tauri::command]
#[specta::specta]
pub fn write_npmrc(app: AppHandle, text: String) -> CmdResult<()> {
    let result = std::fs::write(npmrc_path()?, text);
    changed(&app, &[Data::SettingsFiles]);
    Ok(result?)
}

/// npm version of every installed Node.js version, with the upgrades each one supports.
#[tauri::command]
#[specta::specta]
pub async fn npm_overview() -> CmdResult<BundledToolOverview> {
    blocking(|| {
        let (releases, error) = match npm::fetch_releases() {
            Ok(r) => (r, None),
            Err(e) => (Vec::new(), Some(format!("Could not reach the npm registry: {e}"))),
        };
        let rows = runtime::installed_versions(Runtime::Node)
            .into_iter()
            .map(|node| BundledToolRow {
                tool: npm::bundled_version(&node),
                choices: npm::compatible_choices(&releases, &node),
                runtime: node,
            })
            .collect();
        Ok(BundledToolOverview { rows, error })
    })
    .await
}

/// Install a specific npm version inside one Node.js version. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn install_npm(app: AppHandle, state: State<AppState>, node_version: String, npm_version: String) -> CmdResult<String> {
    validate::version(&node_version)?;
    validate::version(&npm_version)?;
    let cmd = npm::install_command(&node_version, &npm_version).map_err(anyhow_err)?;
    let verify: tasks_mod::Verify = Box::new(move || npm::verify_install(&node_version, &npm_version));
    Ok(state.tasks.spawn(&app, &[Data::PackageManagers, Data::Packages], cmd, Some(verify)))
}
