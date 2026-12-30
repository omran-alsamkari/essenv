//! Composer: install, self-update, per-PHP-version config files.

#[allow(unused_imports)]
use super::*;

#[tauri::command]
#[specta::specta]
pub async fn composer_status() -> CmdResult<composer_mod::ComposerStatus> {
    blocking(|| Ok(composer_mod::status())).await
}

/// Download composer.phar (checksum verified), add it to PATH.
#[tauri::command]
#[specta::specta]
pub async fn composer_install(app: AppHandle, channel: composer_mod::ComposerChannel) -> CmdResult<()> {
    changing(app, &[Data::PackageManagers, Data::Packages], move |_| composer_mod::install(channel)).await
}

/// `composer self-update`, optionally switching between v1 and v2. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn composer_self_update(
    app: AppHandle,
    state: State<AppState>,
    channel: Option<composer_mod::ComposerChannel>,
) -> CmdResult<String> {
    let cmd = composer_mod::self_update_command(channel).map_err(anyhow_err)?;
    Ok(state.tasks.spawn(&app, &[Data::PackageManagers], cmd, None))
}

/// A PHP version's Composer `config.json` or `auth.json`.
#[tauri::command]
#[specta::specta]
pub fn composer_read_config(version: String, name: String) -> CmdResult<TextFile> {
    validate::version(&version)?;
    let (path, text) = composer_mod::read_config(&version, &name).map_err(anyhow_err)?;
    Ok(TextFile { path, text })
}

#[tauri::command]
#[specta::specta]
pub fn composer_write_config(app: AppHandle, version: String, name: String, text: String) -> CmdResult<()> {
    validate::version(&version)?;
    let result = composer_mod::write_config(&version, &name, &text).map_err(anyhow_err);
    changed(&app, &[Data::SettingsFiles]);
    result
}

/// Remove Composer (folder and PATH entry). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn composer_remove(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_fn(&app, &[Data::PackageManagers, Data::Packages], |log| composer_mod::remove(log)))
}
