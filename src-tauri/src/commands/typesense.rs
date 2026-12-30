//! Typesense in Essenv's WSL distribution `Essenv-Typesense`: install, versions, API key, data, remove.

#[allow(unused_imports)]
use super::*;
use crate::servers::typesense;

fn running(app: &AppHandle) -> bool {
    super::servers::running(app, Runtime::Typesense).is_some()
}

#[tauri::command]
#[specta::specta]
pub async fn typesense_status() -> CmdResult<typesense::TypesenseStatus> {
    blocking(|| Ok(typesense::status())).await
}

/// Create `Essenv-Typesense` and install `version` (the newest when None). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn typesense_install(app: AppHandle, state: State<AppState>, version: Option<String>) -> CmdResult<String> {
    if let Some(v) = &version {
        validate::version(v)?;
    }
    tracing::info!("installing Typesense {} in WSL", version.as_deref().unwrap_or("(newest)"));
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Versions, Data::Distros, Data::WslServers], move |ctx| typesense::install(ctx, version.as_deref()).map(|_| ())))
}

/// Change the installed Typesense to another version (stopped first). Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn typesense_change_version(app: AppHandle, state: State<AppState>, version: String) -> CmdResult<String> {
    validate::version(&version)?;
    if running(&app) {
        return Err(super::servers::validation("Stop Typesense before changing its version".to_string()));
    }
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Versions, Data::Distros, Data::WslServers], move |ctx| typesense::change_version(ctx, &version)))
}

/// The admin API key (to show and copy on the Connection tab).
#[tauri::command]
#[specta::specta]
pub async fn typesense_api_key() -> CmdResult<Option<String>> {
    blocking(|| Ok(typesense::api_key())).await
}

/// Replace the API key with a new random one, restarting a running Typesense.
#[tauri::command]
#[specta::specta]
pub async fn typesense_renew_key(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::ServerConfig], move |app| {
        typesense::renew_key()?;
        if running(app) {
            super::servers::restart_same(app, Runtime::Typesense)?;
        }
        Ok(())
    })
    .await
}

/// Delete every collection. Typesense must be stopped; the typed word is checked here too.
#[tauri::command]
#[specta::specta]
pub async fn typesense_remove_data(app: AppHandle, typed: String) -> CmdResult<()> {
    if typed != "typesense" {
        return Err(super::servers::validation("Type typesense to delete its data".to_string()));
    }
    if running(&app) {
        return Err(super::servers::validation("Stop Typesense before deleting its data".to_string()));
    }
    changing(app, &[Data::ServerData, Data::Distros], |_| typesense::remove_data()).await
}

/// Stop Typesense and delete its WSL distribution (everything inside it).
#[tauri::command]
#[specta::specta]
pub async fn typesense_remove(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::Versions, Data::Distros, Data::WslServers], |app| {
        app.state::<AppState>().servers.stop(Runtime::Typesense.slug());
        typesense::remove()
    })
    .await
}

// ------------------------------------------------------------------ Collections tab

use crate::servers::typesense_api as api;

/// The running Typesense's API (the Collections tab needs it running).
fn client(app: &AppHandle) -> CmdResult<api::Api> {
    let on = super::servers::running(app, Runtime::Typesense).ok_or_else(|| super::servers::validation("Typesense is not running: start it first"))?;
    let key = typesense::api_key().ok_or_else(|| super::servers::validation("typesense-server.ini has no api-key".to_string()))?;
    Ok(api::Api::new(on.port(), key)?)
}

#[tauri::command]
#[specta::specta]
pub async fn typesense_collections(app: AppHandle) -> CmdResult<Vec<api::TsCollection>> {
    let c = client(&app)?;
    blocking(move || c.collections()).await
}

/// A collection's first documents, or the hits of `query` (Typesense's own search).
#[tauri::command]
#[specta::specta]
pub async fn typesense_documents(app: AppHandle, collection: String, query: String) -> CmdResult<api::TsDocuments> {
    api::check_name(&collection)?;
    if query.len() > 1000 {
        return Err(super::servers::validation("The search is too long".to_string()));
    }
    let c = client(&app)?;
    blocking(move || c.documents(&collection, &query)).await
}

/// Delete a collection; `typed` must be its name.
#[tauri::command]
#[specta::specta]
pub async fn typesense_delete_collection(app: AppHandle, collection: String, typed: String) -> CmdResult<()> {
    api::check_name(&collection)?;
    if typed != collection {
        return Err(super::servers::validation(format!("Type {collection} to delete it")));
    }
    let c = client(&app)?;
    changing(app, &[Data::ServerData], move |_| c.delete_collection(&collection)).await
}
