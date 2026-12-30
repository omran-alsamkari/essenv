//! Meilisearch beyond its versions: master key, data.

#[allow(unused_imports)]
use super::*;
use crate::servers::meilisearch as meili;

fn running(app: &AppHandle) -> bool {
    super::servers::running(app, Runtime::Meilisearch).is_some()
}

#[tauri::command]
#[specta::specta]
pub async fn meilisearch_status() -> CmdResult<meili::MeilisearchStatus> {
    blocking(|| Ok(meili::status())).await
}

/// The master key (to show and copy on the Connection tab).
#[tauri::command]
#[specta::specta]
pub async fn meilisearch_master_key() -> CmdResult<Option<String>> {
    blocking(|| Ok(meili::master_key())).await
}

/// Set (Some) or remove (None) the master key, restarting a running Meilisearch.
#[tauri::command]
#[specta::specta]
pub async fn meilisearch_set_master_key(app: AppHandle, key: Option<String>) -> CmdResult<()> {
    changing(app, &[Data::ServerConfig], move |app| {
        meili::set_master_key(key.as_deref())?;
        if running(app) {
            super::servers::restart_same(app, Runtime::Meilisearch)?;
        }
        Ok(())
    })
    .await
}

/// Delete the data folder (every index). Meilisearch must be stopped; the typed word is checked here too.
#[tauri::command]
#[specta::specta]
pub async fn meilisearch_remove_data(app: AppHandle, typed: String) -> CmdResult<()> {
    if typed != "meilisearch" {
        return Err(super::servers::validation("Type meilisearch to delete its data".to_string()));
    }
    if running(&app) {
        return Err(super::servers::validation("Stop Meilisearch before deleting its data".to_string()));
    }
    changing(app, &[Data::ServerData], |_| meili::remove_data()).await
}

// ------------------------------------------------------------------ Indexes tab

use crate::servers::meilisearch_api as api;

/// The running Meilisearch's API (the Indexes tab needs it running).
fn client(app: &AppHandle) -> CmdResult<api::Api> {
    let on = super::servers::running(app, Runtime::Meilisearch).ok_or_else(|| super::servers::validation("Meilisearch is not running: start it first"))?;
    Ok(api::Api::new(on.port(), meili::master_key())?)
}

#[tauri::command]
#[specta::specta]
pub async fn meilisearch_indexes(app: AppHandle) -> CmdResult<Vec<api::MeiliIndex>> {
    let c = client(&app)?;
    blocking(move || c.indexes()).await
}

/// An index's first documents, or the hits of `query` (Meilisearch's own search).
#[tauri::command]
#[specta::specta]
pub async fn meilisearch_documents(app: AppHandle, index: String, query: String) -> CmdResult<api::MeiliDocuments> {
    api::check_uid(&index)?;
    if query.len() > 1000 {
        return Err(super::servers::validation("The search is too long".to_string()));
    }
    let c = client(&app)?;
    blocking(move || c.documents(&index, &query)).await
}

/// Delete an index; `typed` must be its name.
#[tauri::command]
#[specta::specta]
pub async fn meilisearch_delete_index(app: AppHandle, index: String, typed: String) -> CmdResult<()> {
    api::check_uid(&index)?;
    if typed != index {
        return Err(super::servers::validation(format!("Type {index} to delete it")));
    }
    let c = client(&app)?;
    changing(app, &[Data::ServerData], move |_| c.delete_index(&index)).await
}

/// Create a dump in `servers\meilisearch\dumps`. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn meilisearch_create_dump(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    let c = client(&app)?;
    Ok(state.tasks.spawn_cancellable(&app, &[], move |ctx| c.create_dump(&|line| (ctx.log)(line), &|| ctx.check().is_err()).map(|_| ())))
}
