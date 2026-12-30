//! Python: pip inside each version, config files, virtual environments.

#[allow(unused_imports)]
use super::*;

/// pip version of every installed Python version, with the upgrades each one supports.
#[tauri::command]
#[specta::specta]
pub async fn pip_overview() -> CmdResult<BundledToolOverview> {
    blocking(|| {
        let (releases, error) = match python_mod::fetch_pip_releases() {
            Ok(r) => (r, None),
            Err(e) => (Vec::new(), Some(format!("Could not reach PyPI: {e}"))),
        };
        let rows = runtime::installed_versions(Runtime::Python)
            .into_iter()
            .map(|py| BundledToolRow {
                tool: python_mod::pip_version(&py),
                choices: python_mod::compatible_pip_choices(&releases, &py),
                runtime: py,
            })
            .collect();
        Ok(BundledToolOverview { rows, error })
    })
    .await
}

/// `pip.ini` or `uv.toml` (user-level Python settings).
#[tauri::command]
#[specta::specta]
pub fn python_read_config(name: String) -> CmdResult<TextFile> {
    let (path, text) = python_mod::read_config(&name).map_err(anyhow_err)?;
    Ok(TextFile { path, text })
}

#[tauri::command]
#[specta::specta]
pub fn python_write_config(app: AppHandle, name: String, text: String) -> CmdResult<()> {
    let result = python_mod::write_config(&name, &text).map_err(anyhow_err);
    changed(&app, &[Data::SettingsFiles]);
    result
}

/// The `.venv` of a project folder.
#[tauri::command(async)]
#[specta::specta]
pub fn venv_info(folder: String) -> CmdResult<python_mod::VenvInfo> {
    validate::folder(&folder)?;
    python_mod::venv_info(&folder).map_err(anyhow_err)
}

/// Create (or recreate) a project's `.venv`. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn venv_create(app: AppHandle, state: State<AppState>, folder: String, python_version: String) -> CmdResult<String> {
    validate::folder(&folder)?;
    validate::version(&python_version)?;
    let cmd = python_mod::venv_create_command(&folder, &python_version).map_err(anyhow_err)?;
    Ok(state.tasks.spawn(&app, &[Data::Venvs], cmd, None))
}

/// Install a project's dependencies into its `.venv`. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn venv_install(app: AppHandle, state: State<AppState>, folder: String) -> CmdResult<String> {
    validate::folder(&folder)?;
    let cmd = python_mod::venv_install_command(&folder).map_err(anyhow_err)?;
    Ok(state.tasks.spawn(&app, &[Data::Venvs], cmd, None))
}

#[tauri::command(async)]
#[specta::specta]
pub fn venv_delete(app: AppHandle, folder: String) -> CmdResult<()> {
    validate::folder(&folder)?;
    let result = python_mod::venv_delete(&folder).map_err(anyhow_err);
    changed(&app, &[Data::Venvs]);
    result
}

/// Install a specific pip version inside one Python version. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn install_pip(app: AppHandle, state: State<AppState>, python_version: String, pip_version: String) -> CmdResult<String> {
    validate::version(&python_version)?;
    validate::version(&pip_version)?;
    let cmd = python_mod::install_pip_command(&python_version, &pip_version).map_err(anyhow_err)?;
    let verify: tasks_mod::Verify = Box::new(move || python_mod::verify_pip(&python_version, &pip_version));
    Ok(state.tasks.spawn(&app, &[Data::PackageManagers, Data::Packages], cmd, Some(verify)))
}
