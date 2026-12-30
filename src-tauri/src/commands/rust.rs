//! Rust: Essenv's own rustup and cargo.

#[allow(unused_imports)]
use super::*;
use crate::rust as rust_mod;

#[tauri::command]
#[specta::specta]
pub async fn rust_status() -> CmdResult<rust_mod::RustStatus> {
    blocking(|| Ok(rust_mod::status())).await
}

/// Size of Essenv's Rust folder in bytes.
#[tauri::command]
#[specta::specta]
pub async fn rust_size() -> CmdResult<f64> {
    blocking(|| Ok(rust_mod::size())).await
}

/// Install rustup + stable into Essenv's folder and set RUSTUP_HOME / CARGO_HOME / PATH.
/// Cancellable task; returns its id.
#[tauri::command]
#[specta::specta]
pub fn rust_setup(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Rust, Data::Versions, Data::Packages], |ctx| rust_mod::setup(ctx)))
}

/// Remove Essenv's Rust completely (folder, RUSTUP_HOME / CARGO_HOME, PATH). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn rust_remove(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    stop_first(&state, crate::runtime::Runtime::Rust)?;
    Ok(state.tasks.spawn_fn(&app, &[Data::Rust, Data::Versions, Data::Packages], |log| rust_mod::remove(log)))
}

/// Refuse while a project of this runtime runs (its files are in use).
pub(crate) fn stop_first(state: &State<AppState>, runtime: crate::runtime::Runtime) -> CmdResult<()> {
    let cfg = state.cfg.lock().unwrap();
    let mut svc = state.svc.lock().unwrap();
    if cfg.sites.iter().any(|s| cfg.uses(s, runtime, None) && svc.is_active(&s.id)) {
        return Err("Stop the running projects first".into());
    }
    Ok(())
}

/// Installed toolchains with their rustc versions.
#[tauri::command]
#[specta::specta]
pub async fn rust_toolchains() -> CmdResult<Vec<rust_mod::Toolchain>> {
    blocking(rust_mod::toolchains).await
}

/// Every stable Rust release (newest first).
#[tauri::command]
#[specta::specta]
pub async fn rust_releases() -> CmdResult<Vec<rust_mod::RustRelease>> {
    blocking(rust_mod::releases).await
}

/// Toolchains (and rustup) with a newer release.
#[tauri::command]
#[specta::specta]
pub async fn rust_updates() -> CmdResult<Vec<rust_mod::RustUpdate>> {
    blocking(rust_mod::updates).await
}

/// Install, update or remove a toolchain. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn rust_toolchain(
    app: AppHandle,
    state: State<AppState>,
    action: rust_mod::ToolchainAction,
    name: String,
) -> CmdResult<String> {
    // Check the name now so a bad one fails the call instead of the task.
    rust_mod::toolchain_command(action, &name).map_err(anyhow_err)?;
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Rust, Data::Versions], move |ctx| rust_mod::toolchain_action(ctx, action, &name)))
}

/// Make a toolchain the default one.
#[tauri::command]
#[specta::specta]
pub async fn rust_set_default(app: AppHandle, name: String) -> CmdResult<()> {
    changing(app, &[Data::Rust, Data::Versions], move |_| rust_mod::set_default(&name)).await
}

/// Targets or components of a toolchain.
#[tauri::command]
#[specta::specta]
pub async fn rust_parts(kind: rust_mod::PartKind, toolchain: String) -> CmdResult<Vec<rust_mod::RustPart>> {
    blocking(move || rust_mod::parts(kind, &toolchain)).await
}

/// Add or remove a target / component. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn rust_part(
    app: AppHandle,
    state: State<AppState>,
    kind: rust_mod::PartKind,
    action: rust_mod::PartAction,
    toolchain: String,
    name: String,
) -> CmdResult<String> {
    rust_mod::part_command(kind, action, &toolchain, &name).map_err(anyhow_err)?;
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Rust], move |ctx| rust_mod::part_action(ctx, kind, action, &toolchain, &name)))
}

/// cargo's config.toml in Essenv's cargo home.
#[tauri::command]
#[specta::specta]
pub fn rust_read_config() -> CmdResult<TextFile> {
    let (path, text) = rust_mod::read_config().map_err(anyhow_err)?;
    Ok(TextFile { path, text })
}

#[tauri::command]
#[specta::specta]
pub fn rust_write_config(app: AppHandle, text: String) -> CmdResult<()> {
    let result = rust_mod::write_config(&text).map_err(anyhow_err);
    changed(&app, &[Data::SettingsFiles]);
    result
}

/// Size of the crate cache (registry + git) in bytes.
#[tauri::command]
#[specta::specta]
pub async fn rust_cache_size() -> CmdResult<f64> {
    blocking(|| Ok(rust_mod::cache_size())).await
}

/// Delete the crate cache. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn rust_clean_cache(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    Ok(state.tasks.spawn_fn(&app, &[Data::Rust], |log| rust_mod::clean_cache(log)))
}
