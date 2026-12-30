//! Redis in Essenv's WSL distribution `Essenv-Redis`: install, versions, password, data, remove.

#[allow(unused_imports)]
use super::*;
use crate::servers::redis;

fn running(app: &AppHandle) -> bool {
    super::servers::running(app, Runtime::Redis).is_some()
}

/// Redis as it runs now.
fn on(app: &AppHandle) -> CmdResult<crate::servers::RunningServer> {
    super::servers::running(app, Runtime::Redis).ok_or_else(|| super::servers::validation("Redis is not running: start it first"))
}

#[tauri::command]
#[specta::specta]
pub async fn redis_status() -> CmdResult<redis::RedisStatus> {
    blocking(|| Ok(redis::status())).await
}

/// Create `Essenv-Redis` and install `version` (the newest when None). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn redis_install(app: AppHandle, state: State<AppState>, version: Option<String>) -> CmdResult<String> {
    if let Some(v) = &version {
        validate::version(v)?;
    }
    tracing::info!("installing Redis {} in WSL", version.as_deref().unwrap_or("(newest)"));
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Versions, Data::Distros, Data::WslServers], move |ctx| redis::install(ctx, version.as_deref()).map(|_| ())))
}

/// Change the installed Redis to another version (stopped first). Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn redis_change_version(app: AppHandle, state: State<AppState>, version: String) -> CmdResult<String> {
    validate::version(&version)?;
    if running(&app) {
        return Err(super::servers::validation("Stop Redis before changing its version".to_string()));
    }
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Versions, Data::Distros, Data::WslServers], move |ctx| redis::change_version(ctx, &version)))
}

/// Set (Some) or remove (None) the password in redis.conf, restarting a running Redis.
#[tauri::command]
#[specta::specta]
pub async fn redis_set_password(app: AppHandle, password: Option<String>) -> CmdResult<()> {
    changing(app, &[Data::ServerConfig], move |app| {
        redis::set_password(password.as_deref())?;
        if running(app) {
            super::servers::restart_same(app, Runtime::Redis)?;
        }
        Ok(())
    })
    .await
}

/// The password Essenv set (to show and copy on the Connection tab).
#[tauri::command]
#[specta::specta]
pub async fn redis_password() -> CmdResult<Option<String>> {
    blocking(|| Ok(redis::password())).await
}

/// Delete every key (snapshot and AOF). Redis must be stopped; the typed word is checked here too.
#[tauri::command]
#[specta::specta]
pub async fn redis_remove_data(app: AppHandle, typed: String) -> CmdResult<()> {
    if typed != "redis" {
        return Err(super::servers::validation("Type redis to delete its data".to_string()));
    }
    if running(&app) {
        return Err(super::servers::validation("Stop Redis before deleting its data".to_string()));
    }
    changing(app, &[Data::ServerData, Data::Distros], |_| redis::remove_data()).await
}

/// Stop Redis and delete its WSL distribution (everything inside it).
#[tauri::command]
#[specta::specta]
pub async fn redis_remove(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::Versions, Data::Distros, Data::WslServers], |app| {
        app.state::<AppState>().servers.stop(Runtime::Redis.slug());
        redis::remove()
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn redis_open_shell(app: AppHandle) -> CmdResult<()> {
    let on = on(&app)?;
    blocking(move || redis::open_shell(&on)).await
}

// ------------------------------------------------------------------ Keys tab

use crate::servers::redis_keys as keys;

/// Port and password of the running Redis (the Keys tab needs it running).
fn connection(app: &AppHandle) -> CmdResult<(u16, Option<String>)> {
    Ok((on(app)?.port(), redis::password()))
}

fn check_db(db: u32) -> CmdResult<()> {
    if db >= 1024 {
        return Err(super::servers::validation(format!("not a Redis database: {db}")));
    }
    Ok(())
}

fn check_key(key: &str) -> CmdResult<()> {
    if key.is_empty() || key.len() > 4096 {
        return Err(super::servers::validation("A key name is 1 to 4096 bytes".to_string()));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn redis_databases(app: AppHandle) -> CmdResult<Vec<keys::RedisDb>> {
    let (port, pw) = connection(&app)?;
    blocking(move || keys::databases(port, pw.as_deref())).await
}

/// Keys of `db` matching `pattern` (Redis glob; empty = all), at most 500.
#[tauri::command]
#[specta::specta]
pub async fn redis_keys(app: AppHandle, db: u32, pattern: String) -> CmdResult<keys::RedisKeyList> {
    check_db(db)?;
    if pattern.len() > 1024 {
        return Err(super::servers::validation("The pattern is too long".to_string()));
    }
    let (port, pw) = connection(&app)?;
    blocking(move || keys::keys(port, pw.as_deref(), db, &pattern)).await
}

#[tauri::command]
#[specta::specta]
pub async fn redis_value(app: AppHandle, db: u32, key: String) -> CmdResult<keys::RedisValue> {
    check_db(db)?;
    check_key(&key)?;
    let (port, pw) = connection(&app)?;
    blocking(move || keys::value(port, pw.as_deref(), db, &key)).await
}

#[tauri::command]
#[specta::specta]
pub async fn redis_delete_key(app: AppHandle, db: u32, key: String) -> CmdResult<bool> {
    check_db(db)?;
    check_key(&key)?;
    let (port, pw) = connection(&app)?;
    changing(app, &[Data::ServerData], move |_| keys::delete(port, pw.as_deref(), db, &key)).await
}

/// FLUSHDB on one database; `typed` must be its number.
#[tauri::command]
#[specta::specta]
pub async fn redis_flush_db(app: AppHandle, db: u32, typed: String) -> CmdResult<()> {
    check_db(db)?;
    if typed.trim() != db.to_string() {
        return Err(super::servers::validation(format!("Type {db} to flush database {db}")));
    }
    let (port, pw) = connection(&app)?;
    changing(app, &[Data::ServerData], move |_| keys::flush(port, pw.as_deref(), db)).await
}
