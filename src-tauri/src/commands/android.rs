//! Android SDK: Essenv's own SDK folder and its command-line tools.

#[allow(unused_imports)]
use super::*;
use crate::android as android_mod;

#[tauri::command]
#[specta::specta]
pub async fn android_status() -> CmdResult<android_mod::AndroidStatus> {
    blocking(|| Ok(android_mod::status())).await
}

/// Size of the SDK folder in bytes (walks the folder, so it is separate from the status).
#[tauri::command]
#[specta::specta]
pub async fn android_size() -> CmdResult<f64> {
    blocking(|| Ok(android_mod::size())).await
}

/// Download the command-line tools and set ANDROID_HOME. Cancellable task; returns its id.
#[tauri::command]
#[specta::specta]
pub fn android_setup(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Android], |ctx| android_mod::setup(ctx)))
}

/// Remove Essenv's Android SDK (folder, ANDROID_HOME, PATH). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn android_remove(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_fn(&app, &[Data::Android], |log| android_mod::remove(log)))
}

/// Installed and available SDK packages (platforms, build tools, platform tools, NDK, CMake).
#[tauri::command]
#[specta::specta]
pub async fn android_packages() -> CmdResult<Vec<android_mod::SdkPackage>> {
    blocking(android_mod::packages).await
}

/// Install, update or remove one SDK package. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn android_package(
    app: AppHandle,
    state: State<AppState>,
    action: android_mod::SdkAction,
    path: String,
) -> CmdResult<String> {
    let cmd = android_mod::package_command(action, &path).map_err(anyhow_err)?;
    Ok(state.tasks.spawn(&app, &[Data::Android], cmd, None))
}
