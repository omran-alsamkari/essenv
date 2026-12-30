//! The Windows hosts file.

#[allow(unused_imports)]
use super::*;

#[tauri::command]
#[specta::specta]
pub fn read_hosts() -> CmdResult<String> {
    hosts_mod::read().map_err(anyhow_err)
}

#[tauri::command(async)]
#[specta::specta]
pub fn write_hosts(text: String) -> CmdResult<()> {
    hosts_mod::write(&text).map_err(anyhow_err)
}

#[tauri::command(async)]
#[specta::specta]
pub fn sync_hosts(state: State<AppState>) -> CmdResult<()> {
    let domains = state.cfg.lock().unwrap().host_domains();
    hosts_mod::sync_domains(&domains).map_err(anyhow_err)
}

#[tauri::command]
#[specta::specta]
pub fn relaunch_as_admin(app: AppHandle) -> CmdResult<()> {
    hosts_mod::relaunch_as_admin().map_err(anyhow_err)?;
    app.exit(0);
    Ok(())
}
