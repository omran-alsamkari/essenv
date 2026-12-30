//! Gradle: wrapper downloads, daemons and caches in the Gradle user home.

#[allow(unused_imports)]
use super::*;
use crate::gradle as gradle_mod;

/// Wrapper downloads (with sizes) and the size of the dependency caches.
#[tauri::command]
#[specta::specta]
pub async fn gradle_cache() -> CmdResult<gradle_mod::GradleCache> {
    blocking(|| Ok(gradle_mod::cache())).await
}

/// Delete one wrapper download (e.g. `gradle-8.14.5-bin`).
#[tauri::command]
#[specta::specta]
pub async fn gradle_remove_dist(app: AppHandle, name: String) -> CmdResult<()> {
    changing(app, &[Data::Gradle], move |_| gradle_mod::remove_dist(&name)).await
}

/// Stop the Gradle daemons of every known Gradle version. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn gradle_stop_daemons(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Gradle], |ctx| gradle_mod::stop_daemons(ctx)))
}

/// Stop the daemons and delete the dependency caches. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn gradle_clean_caches(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Gradle], |ctx| gradle_mod::clean_caches(ctx)))
}

/// `gradle.properties` in the Gradle user home.
#[tauri::command]
#[specta::specta]
pub fn gradle_read_properties() -> CmdResult<TextFile> {
    let (path, text) = gradle_mod::read_properties().map_err(anyhow_err)?;
    Ok(TextFile { path, text })
}

#[tauri::command]
#[specta::specta]
pub fn gradle_write_properties(app: AppHandle, text: String) -> CmdResult<()> {
    let result = gradle_mod::write_properties(&text).map_err(anyhow_err);
    changed(&app, &[Data::SettingsFiles]);
    result
}

/// Move the Gradle home into Essenv's folder (stops the daemons first). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn gradle_move_home(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Gradle, Data::SettingsFiles], |ctx| gradle_mod::move_home(ctx)))
}
