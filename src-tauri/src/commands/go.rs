//! Go beyond its versions: Essenv's Go folder (module and build caches).

#[allow(unused_imports)]
use super::*;
use crate::go as go_mod;

/// Size of `Essenv\go` in bytes (0 when it does not exist).
#[tauri::command]
#[specta::specta]
pub async fn go_home_size() -> CmdResult<f64> {
    blocking(|| Ok(go_mod::home_size() as f64)).await
}

/// Delete `Essenv\go` (asked after the last Go version is uninstalled).
#[tauri::command]
#[specta::specta]
pub async fn go_remove_home(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::Go, Data::Packages], |_| go_mod::remove_home()).await
}

/// Go's caches and `go env`, read with the default version (else the newest installed).
#[tauri::command]
#[specta::specta]
pub async fn go_caches(state: State<'_, AppState>) -> CmdResult<go_mod::GoCaches> {
    let default = state.cfg.lock().unwrap().default_version(crate::runtime::Runtime::Go).cloned();
    blocking(move || {
        let v = go_mod::tab_version(default.as_deref())?;
        go_mod::caches(&v)
    })
    .await
}

/// `go clean -modcache` or `go clean -cache`. Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn go_clean(app: AppHandle, state: State<AppState>, which: go_mod::GoCache) -> CmdResult<String> {
    let default = state.cfg.lock().unwrap().default_version(crate::runtime::Runtime::Go).cloned();
    let v = go_mod::tab_version(default.as_deref()).map_err(anyhow_err)?;
    tracing::info!("go clean {which:?} with Go {v}");
    Ok(state.tasks.spawn(&app, &[Data::Go], go_mod::clean_command(&v, which), None))
}
