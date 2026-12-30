//! uv: its version, and switching to any release (like pip inside a Python version).

#[allow(unused_imports)]
use super::*;

/// Installed and latest uv version (the Tools tab uses it to know whether uv is installed).
#[tauri::command]
#[specta::specta]
pub async fn uv_status() -> CmdResult<uv_mod::UvStatus> {
    blocking(|| Ok(uv_mod::status())).await
}

/// uv's version and the releases it can switch to, in the same shape as the pip / npm tabs.
#[tauri::command]
#[specta::specta]
pub async fn uv_overview() -> CmdResult<BundledToolOverview> {
    blocking(|| {
        let (choices, error) = match uv_mod::version_choices() {
            Ok(c) => (c, None),
            Err(e) => (Vec::new(), Some(format!("Could not load the uv releases from GitHub: {e}"))),
        };
        Ok(BundledToolOverview {
            rows: vec![BundledToolRow { runtime: "uv".into(), tool: uv_mod::version(), choices }],
            error,
        })
    })
    .await
}

/// Install a specific uv version. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn install_uv(app: AppHandle, state: State<AppState>, version: String) -> CmdResult<String> {
    validate::version(&version)?;
    Ok(state.tasks.spawn_cancellable(&app, &[Data::PackageManagers, Data::Packages], move |ctx| uv_mod::install(&version, ctx)))
}

/// Remove uv, its tools and cache. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn uv_remove(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_fn(&app, &[Data::PackageManagers, Data::Packages], |log| uv_mod::remove(log)))
}
