//! Database servers: their databases, users, root password, shell, data folder and disk space.
//! The server's own page (Stats, Versions, Logs, config) goes through `commands::servers`.

#[allow(unused_imports)]
use super::*;
use crate::servers::database::{Control, DatabaseInfo, DatabaseServer};
use crate::servers::db::{Database, DbUser, DiskSample};
use crate::servers::{RunningServer, ServerState, mongo, postgres, server};

/// The database server with this page id.
fn find(id: &str) -> CmdResult<&'static dyn DatabaseServer> {
    server::by_id(id).and_then(|s| s.database()).ok_or_else(|| anyhow_err(anyhow::anyhow!("unknown database server {id}")))
}

/// The server as it runs now (databases and users are read from the running server).
fn running(app: &AppHandle, rt: Runtime) -> anyhow::Result<RunningServer> {
    super::servers::running(app, rt).ok_or_else(|| anyhow::anyhow!("{} is not running: start it first", rt.name()))
}

/// Do something with a running database server, off the window's thread.
async fn on_running<T: Send + 'static>(
    app: AppHandle,
    id: &str,
    f: impl FnOnce(&'static dyn DatabaseServer, &RunningServer) -> anyhow::Result<T> + Send + 'static,
) -> CmdResult<T> {
    let db = find(id)?;
    blocking(move || f(db, &running(&app, db.runtime())?)).await
}

/// `on_running` for what changes the server: the pages read `what` again, also after an error.
async fn changing_running<T: Send + 'static>(
    app: AppHandle,
    what: &'static [Data],
    id: &str,
    f: impl FnOnce(&'static dyn DatabaseServer, &RunningServer) -> anyhow::Result<T> + Send + 'static,
) -> CmdResult<T> {
    let result = on_running(app.clone(), id, f).await;
    changed(&app, what);
    result
}

#[tauri::command]
#[specta::specta]
pub async fn database_info(app: AppHandle, id: String) -> CmdResult<DatabaseInfo> {
    let db = find(&id)?;
    blocking(move || Ok(db.info(super::servers::used_version(&app, db.runtime()).ok().as_deref()))).await
}

/// Size of the data folder over the last hour (measured every 30 s).
#[tauri::command]
#[specta::specta]
pub async fn database_disk(app: AppHandle, id: String) -> CmdResult<Vec<DiskSample>> {
    // Not only the databases: every server with a data folder has this chart.
    let server = server::by_id(&id).filter(|s| s.data_dir(None).is_some()).ok_or_else(|| anyhow_err(anyhow::anyhow!("{id} has no data folder")))?;
    blocking(move || {
        let version = super::servers::used_version(&app, server.runtime()).ok();
        Ok(match server::readable_data_dir(server, version.as_deref()) {
            Some(dir) => crate::servers::db::disk_history(&id, &dir),
            None => crate::servers::db::disk_samples(&id),
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn database_list(app: AppHandle, id: String) -> CmdResult<Vec<Database>> {
    on_running(app, &id, |db, on| db.databases(on)).await
}

#[tauri::command]
#[specta::specta]
pub async fn database_create(app: AppHandle, id: String, name: String) -> CmdResult<()> {
    changing_running(app, &[Data::ServerData], &id, move |db, on| db.create_database(on, &name)).await
}

#[tauri::command]
#[specta::specta]
pub async fn database_drop(app: AppHandle, id: String, name: String) -> CmdResult<()> {
    changing_running(app, &[Data::ServerData], &id, move |db, on| db.drop_database(on, &name)).await
}

#[tauri::command]
#[specta::specta]
pub async fn database_users(app: AppHandle, id: String) -> CmdResult<Vec<DbUser>> {
    on_running(app, &id, |db, on| db.users(on)).await
}

/// A new user with all rights on `databases`.
#[tauri::command]
#[specta::specta]
pub async fn database_user_create(app: AppHandle, id: String, name: String, password: String, databases: Vec<String>) -> CmdResult<()> {
    changing_running(app, &[Data::ServerData], &id, move |db, on| db.create_user(on, &name, &password, &databases)).await
}

#[tauri::command]
#[specta::specta]
pub async fn database_user_password(app: AppHandle, id: String, name: String, host: String, password: String) -> CmdResult<()> {
    changing_running(app, &[Data::ServerData], &id, move |db, on| db.set_user_password(on, &name, &host, &password)).await
}

#[tauri::command]
#[specta::specta]
pub async fn database_user_drop(app: AppHandle, id: String, name: String, host: String) -> CmdResult<()> {
    changing_running(app, &[Data::ServerData], &id, move |db, on| db.drop_user(on, &name, &host)).await
}

/// The server manager, for a new root password.
struct ServerControl {
    app: AppHandle,
    rt: Runtime,
}

impl Control for ServerControl {
    fn restart(&self, while_stopped: &dyn Fn() -> anyhow::Result<()>) -> anyhow::Result<RunningServer> {
        super::servers::restart_after(&self.app, self.rt, while_stopped)?;
        running(&self.app, self.rt)
    }

    fn stop_tools(&self) {
        self.app.state::<AppState>().servers.stop_tools(self.rt.slug());
    }
}

/// Set root's password (None: no password again). Essenv keeps it encrypted for its own actions.
#[tauri::command]
#[specta::specta]
pub async fn database_root_password(app: AppHandle, id: String, password: Option<String>) -> CmdResult<()> {
    let handle = app.clone();
    changing_running(app, &[Data::ServerConfig, Data::ServerData], &id, move |db, on| {
        db.set_root_password(on, password.as_deref(), &ServerControl { app: handle, rt: db.runtime() })
    })
    .await
}

/// A terminal with the server's own client connected as root (to `database`, if given).
#[tauri::command]
#[specta::specta]
pub async fn database_open_shell(app: AppHandle, id: String, database: Option<String>) -> CmdResult<()> {
    on_running(app, &id, move |db, on| db.open_shell(on, database.as_deref())).await
}

/// Delete every database (the data folder). Refused while the server runs.
#[tauri::command]
#[specta::specta]
pub async fn database_remove_data(app: AppHandle, id: String) -> CmdResult<()> {
    let db = find(&id)?;
    changing(app, &[Data::ServerData], move |app| {
        stopped(app, db.runtime())?;
        db.remove_data(super::servers::used_version(app, db.runtime()).ok().as_deref())
    })
    .await
}

fn stopped(app: &AppHandle, rt: Runtime) -> anyhow::Result<()> {
    if app.state::<AppState>().servers.settled(rt.slug()).state.is_active() {
        anyhow::bail!("Stop {} first", rt.name());
    }
    Ok(())
}

/// Export a database to a .sql file (`path`, picked in a save dialog). Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn database_export(app: AppHandle, state: State<AppState>, id: String, name: String, path: String) -> CmdResult<String> {
    let db = find(&id)?;
    let on = running(&app, db.runtime()).map_err(anyhow_err)?;
    tracing::info!("exporting {} database {name}", db.runtime().name());
    Ok(state.tasks.spawn_cancellable(&app, &[], move |ctx| {
        let size = db.export(ctx, &on, &name, std::path::Path::new(&path))?;
        (ctx.log)(format!("Exported {name} to {path} ({:.1} MB).", size as f64 / 1048576.0));
        Ok(())
    }))
}

/// Load a .sql file (`path`, picked in an open dialog) into the database `name`. Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn database_import(app: AppHandle, state: State<AppState>, id: String, name: String, path: String) -> CmdResult<String> {
    let db = find(&id)?;
    let on = running(&app, db.runtime()).map_err(anyhow_err)?;
    tracing::info!("importing into {} database {name}", db.runtime().name());
    Ok(state.tasks.spawn_cancellable(&app, &[Data::ServerData], move |ctx| {
        db.import(ctx, &on, &name, std::path::Path::new(&path))?;
        (ctx.log)(format!("Imported {path} into {name}."));
        Ok(())
    }))
}

// ------------------------------------------------------------------ phpMyAdmin

/// The installed phpMyAdmin version (None: not installed).
#[tauri::command]
#[specta::specta]
pub fn phpmyadmin_status() -> Option<String> {
    crate::servers::phpmyadmin::installed_version()
}

/// Download the newest phpMyAdmin (or replace an older one). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn phpmyadmin_install(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    tracing::info!("installing phpMyAdmin");
    let stop = app.clone();
    Ok(state.tasks.spawn_cancellable(&app, &[Data::DatabaseTools], move |ctx| {
        stop_phpmyadmin(&stop);
        crate::servers::phpmyadmin::install(ctx).map(|_| ())
    }))
}

/// Start phpMyAdmin for the database `id` (if it is not running yet) and return its address.
#[tauri::command]
#[specta::specta]
pub async fn phpmyadmin_open(app: AppHandle, id: String) -> CmdResult<String> {
    let rt = find(&id)?.runtime();
    blocking(move || {
        let on = running(&app, rt)?;
        let pma = crate::servers::phpmyadmin::server_id(rt);
        let state = app.state::<AppState>();
        let status = state.servers.settled(&pma);
        let port = match (status.state, status.ports.first()) {
            (ServerState::Running, Some(p)) => *p,
            _ => {
                if !matches!(rt, Runtime::MariaDB | Runtime::MySQL) {
                    anyhow::bail!("phpMyAdmin is for MariaDB and MySQL");
                }
                let php = php_for_phpmyadmin(&app)?;
                let spec = crate::servers::phpmyadmin::spec(rt, &php, on.port(), crate::servers::mysqld::root_password(rt))?;
                let port = spec.ports[0];
                state.servers.launch(&pma, &spec.version.clone(), false, false, || Ok(spec))?;
                port
            }
        };
        Ok(format!("http://127.0.0.1:{port}/"))
    })
    .await
}

/// The default PHP version, else the newest installed one that has mysqli.
fn php_for_phpmyadmin(app: &AppHandle) -> anyhow::Result<String> {
    let has_mysqli = |v: &String| crate::paths::install_dir(Runtime::Php, v).join("ext").join("php_mysqli.dll").is_file();
    let default = app.state::<AppState>().cfg.lock().unwrap().default_version(Runtime::Php).cloned();
    default
        .filter(has_mysqli)
        .or_else(|| crate::runtime::installed_versions(Runtime::Php).into_iter().find(has_mysqli))
        .ok_or_else(|| anyhow::anyhow!("phpMyAdmin runs on PHP: install a PHP version on the PHP page first"))
}

/// Stop every phpMyAdmin that runs.
fn stop_phpmyadmin(app: &AppHandle) {
    let state = app.state::<AppState>();
    for rt in Runtime::ALL.into_iter().filter(|rt| rt.is_database()) {
        state.servers.stop(&crate::servers::phpmyadmin::server_id(rt));
    }
}

/// Delete phpMyAdmin (stopping it first).
#[tauri::command]
#[specta::specta]
pub async fn phpmyadmin_remove(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::DatabaseTools], |app| {
        stop_phpmyadmin(app);
        crate::servers::phpmyadmin::remove()
    })
    .await
}

// ------------------------------------------------------------------ PostgreSQL data of other majors

/// Upgrade an older major's data folder into the current version's (`pg_upgrade`). Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn postgres_upgrade_data(app: AppHandle, state: State<AppState>, from: u32) -> CmdResult<String> {
    stopped(&app, Runtime::PostgreSQL)?;
    let to = super::servers::pick_version(&app, Runtime::PostgreSQL)?;
    tracing::info!("upgrading PostgreSQL data from {from}");
    Ok(state.tasks.spawn_cancellable(&app, &[Data::ServerData], move |ctx| postgres::upgrade_data(ctx, from, &to)))
}

/// Delete an older major's data folder (PostgreSQL, MongoDB).
#[tauri::command]
#[specta::specta]
pub async fn database_remove_old_data(app: AppHandle, id: String, major: u32) -> CmdResult<()> {
    let db = find(&id)?;
    changing(app, &[Data::ServerData], move |app| {
        db.remove_other_data(super::servers::used_version(app, db.runtime()).ok().as_deref(), major)
    })
    .await
}

// ------------------------------------------------------------------ pgAdmin

#[tauri::command]
#[specta::specta]
pub fn pgadmin_status() -> Option<crate::servers::pgadmin::PgAdminStatus> {
    crate::servers::pgadmin::status()
}

/// Make pgAdmin's environment from a Python of the Python page and install pgAdmin (or update it).
/// Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn pgadmin_install(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    let default = state.cfg.lock().unwrap().default_version(Runtime::Python).cloned();
    let python = crate::servers::pgadmin::pick_python(default.as_deref()).map_err(anyhow_err)?;
    tracing::info!("installing pgAdmin on Python {python}");
    let stop = app.clone();
    Ok(state.tasks.spawn_cancellable(&app, &[Data::DatabaseTools], move |ctx| {
        stop.state::<AppState>().servers.stop(&crate::servers::pgadmin::server_id());
        crate::servers::pgadmin::install(ctx, &python).map(|_| ())
    }))
}

/// Start pgAdmin (if it is not running yet) and return the address to open.
#[tauri::command]
#[specta::specta]
pub async fn pgadmin_open(app: AppHandle) -> CmdResult<String> {
    use crate::servers::pgadmin;
    blocking(move || {
        let on = running(&app, Runtime::PostgreSQL)?;
        let state = app.state::<AppState>();
        let status = state.servers.settled(&pgadmin::server_id());
        let (port, key) = match (status.state, status.ports.first(), pgadmin::key()) {
            (ServerState::Running, Some(p), Some(k)) => (*p, k),
            _ => {
                let (spec, key) = pgadmin::spec(&on)?;
                let port = spec.ports[0];
                state.servers.launch(&pgadmin::server_id(), &spec.version.clone(), false, false, || Ok(spec))?;
                pgadmin::remember_key(Some(key.clone()));
                (port, key)
            }
        };
        pgadmin::wait_ready(port)?;
        Ok(pgadmin::url(port, &key))
    })
    .await
}

/// Delete pgAdmin, its environment and settings (stopping it first).
#[tauri::command]
#[specta::specta]
pub async fn pgadmin_remove(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::DatabaseTools], |app| {
        app.state::<AppState>().servers.stop(&crate::servers::pgadmin::server_id());
        crate::servers::pgadmin::remove()
    })
    .await
}

// ------------------------------------------------------------------ MongoDB Compass

#[tauri::command]
#[specta::specta]
pub fn compass_status() -> Option<crate::servers::compass::CompassStatus> {
    crate::servers::compass::status()
}

/// Download the newest MongoDB Compass (or update it). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn compass_install(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    if crate::servers::compass::running() {
        return Err(anyhow_err(anyhow::anyhow!("Close MongoDB Compass first")));
    }
    tracing::info!("installing MongoDB Compass");
    Ok(state.tasks.spawn_cancellable(&app, &[Data::DatabaseTools], move |ctx| crate::servers::compass::install(ctx).map(|_| ())))
}

/// Start Compass connected to Essenv's MongoDB (as root when a password is set).
#[tauri::command]
#[specta::specta]
pub async fn compass_open(app: AppHandle) -> CmdResult<()> {
    blocking(move || {
        crate::servers::compass::open(&mongo::connection_url(&running(&app, Runtime::MongoDB)?))
    })
    .await
}

/// Delete Compass and its settings (it must be closed).
#[tauri::command]
#[specta::specta]
pub async fn compass_remove(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::DatabaseTools], |_| crate::servers::compass::remove()).await
}
