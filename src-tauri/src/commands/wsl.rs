//! The WSL page: WSL itself, its distributions, the WSL VM's stats and `.wslconfig`.

use tauri::{AppHandle, State};

use super::{AppState, CmdResult, Data, TextFile, anyhow_err, blocking, changed, changing};
use crate::servers::stats::Source;
use crate::{textfile, wsl};

/// Stats id of the WSL virtual machine.
const STATS_ID: &str = "wsl";

#[tauri::command]
#[specta::specta]
pub async fn wsl_status() -> CmdResult<wsl::WslStatus> {
    blocking(|| Ok(wsl::status())).await
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_distros() -> CmdResult<Vec<wsl::Distro>> {
    blocking(|| Ok(wsl::distros())).await
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_start(app: AppHandle, name: String) -> CmdResult<()> {
    changing(app, &[Data::Distros], move |_| wsl::start(&name)).await
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_stop(app: AppHandle, name: String) -> CmdResult<()> {
    changing(app, &[Data::Distros], move |_| wsl::stop(&name)).await
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_set_default(app: AppHandle, name: String) -> CmdResult<()> {
    changing(app, &[Data::Distros], move |_| wsl::set_default(&name)).await
}

/// `typed` is the name the user typed to confirm.
#[tauri::command]
#[specta::specta]
pub async fn wsl_remove(app: AppHandle, name: String, typed: String) -> CmdResult<()> {
    // A server that runs in it (Redis, ...) goes with it.
    changing(app, &[Data::Distros, Data::Versions, Data::WslServers], move |_| wsl::remove(&name, &typed)).await
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_shutdown(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::Distros], |_| wsl::shutdown()).await
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_open_terminal(name: String) -> CmdResult<()> {
    blocking(move || wsl::open_terminal(&name)).await
}

#[tauri::command]
#[specta::specta]
pub async fn wsl_open_files(name: String) -> CmdResult<()> {
    blocking(move || wsl::open_files(&name)).await
}

/// Install WSL (one admin prompt). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn wsl_install(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    tracing::info!("installing WSL");
    Ok(state.tasks.spawn(&app, &[Data::Wsl], wsl::install_command(), None))
}

/// `wsl --update`. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn wsl_update(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    tracing::info!("updating WSL");
    Ok(state.tasks.spawn(&app, &[Data::Wsl], wsl::update_command(), None))
}

/// Measure the WSL virtual machine while the page shows it (its history stays).
#[tauri::command]
#[specta::specta]
pub fn wsl_watch_stats(state: State<AppState>, on: bool) {
    if on {
        let names = ["vmmemWSL", "vmmemWSL.exe", "vmmem", "vmmem.exe"].map(String::from).to_vec();
        state.stats.watch(STATS_ID, Source::Named(names));
    } else {
        state.stats.unwatch(STATS_ID);
    }
}

#[tauri::command]
#[specta::specta]
pub fn wsl_read_config() -> CmdResult<TextFile> {
    Ok(TextFile { text: read_config()?, path: wsl::wslconfig_path().to_string_lossy().into_owned() })
}

/// `.wslconfig`'s text (none: empty). An error when it cannot be read: it is not to be replaced then.
fn read_config() -> CmdResult<String> {
    textfile::read(&wsl::wslconfig_path()).map_err(|e| anyhow_err(anyhow::Error::from(e).context("reading .wslconfig")))
}

#[tauri::command]
#[specta::specta]
pub fn wsl_write_config(app: AppHandle, text: String) -> CmdResult<()> {
    let result = write_config(&text);
    changed(&app, &[Data::SettingsFiles]);
    result
}

fn write_config(text: &str) -> CmdResult<()> {
    let path = wsl::wslconfig_path();
    // An empty file means WSL's defaults: no file at all.
    if text.trim().is_empty() {
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| anyhow_err(e.into()))?;
        }
        tracing::info!("removed the empty .wslconfig");
        return Ok(());
    }
    textfile::write(&path, text).map_err(|e| anyhow_err(e.into()))?;
    tracing::info!("saved .wslconfig");
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn wsl_settings() -> CmdResult<wsl::WslSettings> {
    Ok(wsl::read_settings(&read_config()?))
}

/// Set one common setting in `[wsl2]` (an empty value removes it).
#[tauri::command]
#[specta::specta]
pub fn wsl_set_setting(app: AppHandle, key: String, value: String) -> CmdResult<()> {
    let value = value.trim();
    if !wsl::SETTING_KEYS.contains(&key.as_str()) {
        return Err(anyhow_err(anyhow::anyhow!("{key} is not one of the settings here")));
    }
    if !value.is_empty() {
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        wsl::check_setting(&key, value, cpus).map_err(|e| anyhow_err(anyhow::anyhow!(e)))?;
    }
    let new = wsl::write_setting(&read_config()?, &key, (!value.is_empty()).then_some(value));
    let result = textfile::write(&wsl::wslconfig_path(), &new);
    changed(&app, &[Data::SettingsFiles]);
    result.map_err(|e| anyhow_err(e.into()))?;
    tracing::info!("set {key} in .wslconfig");
    Ok(())
}
