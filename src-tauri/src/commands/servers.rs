//! Servers (web servers, databases): state, live stats and Stop. Starting is per server (its own
//! module builds the command).

#[allow(unused_imports)]
use super::*;
use crate::config::ServerSite;
use crate::servers::{Server, ServerStatus, ports, server, stats::StatsSnapshot};

#[tauri::command]
#[specta::specta]
pub async fn server_status(app: AppHandle, id: String) -> CmdResult<ServerStatus> {
    blocking(move || Ok(app.state::<AppState>().servers.status(&id))).await
}

/// CPU / RAM history (last five minutes), the processes and the ports they listen on.
#[tauri::command]
#[specta::specta]
pub async fn server_stats(state: State<'_, AppState>, id: String) -> CmdResult<StatsSnapshot> {
    let mut snap = state.stats.snapshot(&id);
    let pids = snap.pids.clone();
    if !pids.is_empty() {
        snap.ports = blocking(move || Ok(ports::ports_of(&pids))).await?;
    }
    Ok(snap)
}

#[tauri::command]
#[specta::specta]
pub async fn stop_server(app: AppHandle, id: String) -> CmdResult<()> {
    // By hand: no group stops it later.
    super::groups::forget(&app, crate::groups::MemberKind::Server, &id);
    // A database may need up to 20 s to finish its writes.
    blocking(move || {
        app.state::<AppState>().servers.stop(&id);
        Ok(())
    })
    .await
}

fn server_rt(id: &str) -> CmdResult<Runtime> {
    Ok(find(id)?.runtime())
}

/// A server by the id its page sent.
fn find(id: &str) -> CmdResult<&'static dyn Server> {
    server::by_id(id).ok_or_else(|| anyhow_err(anyhow::anyhow!("unknown server {id}")))
}

/// The server of a runtime known to be one.
pub(crate) fn server_of(rt: Runtime) -> anyhow::Result<&'static dyn Server> {
    server::get(rt).ok_or_else(|| anyhow::anyhow!("{} is not a server", rt.name()))
}

/// The version a server starts with: its default, else the newest installed one.
pub(crate) fn pick_version(app: &AppHandle, rt: Runtime) -> anyhow::Result<String> {
    let default = app.state::<AppState>().cfg.lock().unwrap().default_version(rt).cloned();
    crate::groups::version_to_start(rt, None, default.as_deref(), &runtime::installed_versions(rt))
}

/// The server when it runs, with the version and ports it was started with.
pub(crate) fn running(app: &AppHandle, rt: Runtime) -> Option<crate::servers::RunningServer> {
    app.state::<AppState>().servers.running(rt.slug())
}

/// The version the server's config and settings are for: the running one (a group may have started
/// another than the default), else the one a start would use.
pub(crate) fn used_version(app: &AppHandle, rt: Runtime) -> anyhow::Result<String> {
    app.state::<AppState>().servers.active_version(rt.slug()).map_or_else(|| pick_version(app, rt), Ok)
}

/// The data folders the disk sampler measures now.
pub(crate) fn data_folders(app: &AppHandle) -> Vec<(String, std::path::PathBuf)> {
    crate::servers::data_folders(|rt| used_version(app, rt).ok())
}

/// Start the server with its sites and their php-cgi pools.
fn start(app: &AppHandle, rt: Runtime) -> anyhow::Result<()> {
    let version = pick_version(app, rt)?;
    start_version(app, rt, &version, false, false, &|| Ok(()))
}

/// Restart by hand: a new default version is used now, except where a group pinned the running one.
fn restart(app: &AppHandle, rt: Runtime) -> anyhow::Result<()> {
    let pinned = app.state::<AppState>().servers.pinned(rt.slug());
    if pinned {
        return restart_same(app, rt);
    }
    let version = pick_version(app, rt)?;
    start_version(app, rt, &version, true, false, &|| Ok(()))
}

/// Restart to use a changed setting (a site, a password): always with the version that runs, whose
/// data another version could upgrade or not open.
pub(crate) fn restart_same(app: &AppHandle, rt: Runtime) -> anyhow::Result<()> {
    restart_after(app, rt, &|| Ok(()))
}

/// `restart_same` with something to do while the server is stopped.
pub(crate) fn restart_after(app: &AppHandle, rt: Runtime, while_stopped: &dyn Fn() -> anyhow::Result<()>) -> anyhow::Result<()> {
    let version = used_version(app, rt)?;
    let pinned = app.state::<AppState>().servers.pinned(rt.slug());
    start_version(app, rt, &version, true, pinned, while_stopped)
}

/// Start a given installed version. `pinned`: a group asked for this version, so Restart keeps it.
/// `before`: work between the stop of a restart and the start.
pub(crate) fn start_version(app: &AppHandle, rt: Runtime, version: &str, restart: bool, pinned: bool, before: &dyn Fn() -> anyhow::Result<()>) -> anyhow::Result<()> {
    let server = server_of(rt)?;
    let state = app.state::<AppState>();
    let on = state.servers.launch(rt.slug(), version, restart, pinned, || {
        before()?;
        // The sites file is written here too, with php-cgi ports that are free now.
        let sites = crate::servers::sites::of(&state.cfg.lock().unwrap().server_sites, rt.slug());
        server.spec(version, &sites)
    })?;
    server.after_start(&on);
    Ok(())
}

/// Every server's state, for the sidebar buttons.
#[tauri::command]
#[specta::specta]
pub async fn list_servers(app: AppHandle) -> CmdResult<Vec<ServerStatus>> {
    blocking(move || {
        let state = app.state::<AppState>();
        Ok(server::all().map(|s| state.servers.status(s.runtime().slug())).collect())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn start_server(app: AppHandle, id: String) -> CmdResult<()> {
    let rt = server_rt(&id)?;
    super::groups::forget(&app, crate::groups::MemberKind::Server, &id);
    blocking(move || start(&app, rt)).await
}

#[tauri::command]
#[specta::specta]
pub async fn restart_server(app: AppHandle, id: String) -> CmdResult<()> {
    let rt = server_rt(&id)?;
    blocking(move || restart(&app, rt)).await
}

/// The main config file (created with Essenv's defaults the first time).
#[tauri::command]
#[specta::specta]
pub async fn server_config(app: AppHandle, id: String) -> CmdResult<TextFile> {
    let server = find(&id)?;
    blocking(move || {
        server.prepare(used_version(&app, server.runtime()).ok().as_deref())?;
        let path = server.config_path();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        Ok(TextFile { path: path.to_string_lossy().into_owned(), text })
    })
    .await
}

/// Save the config after the server's own check passed (`nginx -t`); a running server must be
/// restarted to use it.
#[tauri::command]
#[specta::specta]
pub async fn save_server_config(app: AppHandle, id: String, text: String) -> CmdResult<()> {
    let server = find(&id)?;
    changing(app, &[Data::ServerConfig], move |app| {
        let version = used_version(app, server.runtime())?;
        server.check_config(&version, &text)?;
        std::fs::write(server.config_path(), &text)?;
        server::remember_port(server, &text);
        tracing::info!("saved the {} config", server.runtime().name());
        Ok(())
    })
    .await
}

#[derive(Serialize, Type)]
pub struct ServerLog {
    name: String,
    path: String,
    /// The last lines (at most 500).
    lines: Vec<String>,
}

#[tauri::command]
#[specta::specta]
pub async fn server_logs(id: String) -> CmdResult<Vec<ServerLog>> {
    let server = find(&id)?;
    blocking(move || {
        Ok(server
            .logs()
            .into_iter()
            .map(|(name, path)| ServerLog { lines: server.read_log(&path, 500), path: path.to_string_lossy().into_owned(), name })
            .collect())
    })
    .await
}

/// Empty one log file (the server keeps writing to it).
#[tauri::command(async)]
#[specta::specta]
pub fn clear_server_log(app: AppHandle, id: String, name: String) -> CmdResult<()> {
    let (_, path) = find(&id)?.logs().into_iter().find(|(n, _)| *n == name).ok_or_else(|| anyhow_err(anyhow::anyhow!("unknown log {name}")))?;
    if path.exists() {
        std::fs::write(&path, "").map_err(|e| anyhow_err(e.into()))?;
    }
    changed(&app, &[Data::Logs]);
    Ok(())
}

// ------------------------------------------------------------------ sites

pub(crate) fn validation(m: impl Into<String>) -> error::AppError {
    error::AppError::new(error::ErrorKind::Validation, m.into())
}

/// A server's sites, in the order they were added.
#[tauri::command(async)]
#[specta::specta]
pub fn list_server_sites(state: State<AppState>, server: String) -> CmdResult<Vec<ServerSite>> {
    server_rt(&server)?;
    Ok(crate::servers::sites::of(&state.cfg.lock().unwrap().server_sites, &server))
}

/// A blank site for the form: the port the server already listens on, the default PHP version.
#[tauri::command]
#[specta::specta]
pub async fn new_server_site(app: AppHandle, server: String) -> CmdResult<ServerSite> {
    let found = find(&server)?;
    let rt = found.runtime();
    blocking(move || {
        found.prepare(used_version(&app, rt).ok().as_deref())?;
        let port = found.config_ports().first().copied().unwrap_or(80);
        let php = if rt.own_php() {
            Some(crate::servers::frankenphp::BUNDLED.to_string())
        } else {
            app.state::<AppState>().cfg.lock().unwrap().default_version(Runtime::Php).cloned()
        };
        let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0).to_string();
        Ok(ServerSite { id, server, domain: String::new(), root: String::new(), php, port, hosts_entry: false, worker: None })
    })
    .await
}

/// Add or update a site; a running server restarts to use it. Returns a warning (hosts file, restart).
#[tauri::command]
#[specta::specta]
pub async fn save_server_site(app: AppHandle, site: ServerSite) -> CmdResult<Option<String>> {
    let result = store_site(app.clone(), site).await;
    changed(&app, &[Data::ServerSites]);
    result
}

async fn store_site(app: AppHandle, mut site: ServerSite) -> CmdResult<Option<String>> {
    let rt = server_rt(&site.server)?;
    site.domain = site.domain.trim().to_ascii_lowercase();
    site.root = site.root.trim().to_string();
    site.worker = site.worker.map(|w| w.trim().to_string()).filter(|w| !w.is_empty());
    if let (Some(v), false) = (&site.php, rt.own_php()) {
        validate::version(v).map_err(validation)?;
        if !runtime::installed_versions(Runtime::Php).contains(v) {
            return Err(validation(format!("PHP {v} is not installed")));
        }
    }
    let warning = {
        let state = app.state::<AppState>();
        let mut cfg = state.cfg.lock().unwrap();
        cfg.validate_server_site(&site).map_err(validation)?;
        let before = cfg.host_domains();
        match cfg.server_sites.iter_mut().find(|s| s.id == site.id) {
            Some(existing) => *existing = site,
            None => cfg.server_sites.push(site),
        }
        cfg.save().map_err(anyhow_err)?;
        super::sites::sync_hosts_if_changed(&cfg, before)
    };
    let restart = blocking(move || apply_sites(&app, rt)).await?;
    Ok(warning.or(restart))
}

#[tauri::command]
#[specta::specta]
pub async fn delete_server_site(app: AppHandle, id: String) -> CmdResult<Option<String>> {
    let result = remove_site(app.clone(), id).await;
    changed(&app, &[Data::ServerSites]);
    result
}

async fn remove_site(app: AppHandle, id: String) -> CmdResult<Option<String>> {
    let (rt, warning) = {
        let state = app.state::<AppState>();
        let mut cfg = state.cfg.lock().unwrap();
        let Some(site) = cfg.server_sites.iter().find(|s| s.id == id).cloned() else { return Ok(None) };
        let before = cfg.host_domains();
        cfg.server_sites.retain(|s| s.id != id);
        cfg.save().map_err(anyhow_err)?;
        (server_rt(&site.server)?, super::sites::sync_hosts_if_changed(&cfg, before))
    };
    let restart = blocking(move || apply_sites(&app, rt)).await?;
    Ok(warning.or(restart))
}

/// After a site change: restart a running server (its sites file and pools are made at start), or
/// write the sites file of a stopped one so its config check sees the sites.
pub(crate) fn apply_sites(app: &AppHandle, rt: Runtime) -> anyhow::Result<Option<String>> {
    if running(app, rt).is_some() {
        return Ok(restart_same(app, rt).err().map(|e| format!("Site saved, but {} did not restart: {e:#}", rt.name())));
    }
    if let Some(web) = server_of(rt)?.web() {
        let sites = crate::servers::sites::of(&app.state::<AppState>().cfg.lock().unwrap().server_sites, rt.slug());
        web.write_sites(&sites)?;
    }
    Ok(None)
}

// ------------------------------------------------------------------ Apache modules

/// Every module of the Apache version that runs (else default, else newest installed).
#[tauri::command]
#[specta::specta]
pub async fn apache_modules(app: AppHandle) -> CmdResult<Vec<crate::servers::apache::ApacheModule>> {
    blocking(move || crate::servers::apache::modules(&used_version(&app, Runtime::Apache)?)).await
}

/// Switch a module in httpd.conf, after `httpd -t` passed with the change. Restart Apache to use it.
#[tauri::command]
#[specta::specta]
pub async fn set_apache_module(app: AppHandle, name: String, on: bool) -> CmdResult<()> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(validation(format!("not a module name: {name}")));
    }
    changing(app, &[Data::ServerConfig], move |app| {
        use crate::servers::apache;
        let version = used_version(app, Runtime::Apache)?;
        if !crate::paths::install_dir(Runtime::Apache, &version).join("modules").join(format!("mod_{name}.so")).is_file() {
            anyhow::bail!("Apache {version} has no module {name}");
        }
        let text = std::fs::read_to_string(apache::config_path())?;
        let changed = apache::with_module(&text, &name, on);
        apache::check_config(&version, &changed)?;
        std::fs::write(apache::config_path(), changed)?;
        tracing::info!("Apache module {name} switched {}", if on { "on" } else { "off" });
        Ok(())
    })
    .await
}

/// Apache versions that cannot start because the Visual C++ runtime is missing or too old.
#[tauri::command]
#[specta::specta]
pub async fn apache_vc_runtime() -> CmdResult<crate::php::VcRuntime> {
    blocking(|| Ok(crate::php::vc_runtime_of(Runtime::Apache))).await
}

// ------------------------------------------------------------------ FrankenPHP's own PHP

/// The bundled PHP version of the FrankenPHP that runs.
#[tauri::command]
#[specta::specta]
pub async fn frankenphp_php_version(app: AppHandle) -> CmdResult<Option<String>> {
    blocking(move || Ok(used_version(&app, Runtime::FrankenPHP).ok().and_then(|v| crate::servers::frankenphp::php_version(&v)))).await
}

#[tauri::command]
#[specta::specta]
pub async fn frankenphp_extensions(app: AppHandle) -> CmdResult<Vec<crate::php_ext::PhpExtension>> {
    blocking(move || crate::servers::frankenphp::extensions(&used_version(&app, Runtime::FrankenPHP)?)).await
}

/// Switch an extension in FrankenPHP's php.ini; returns PHP's startup warning if it fails to load.
#[tauri::command]
#[specta::specta]
pub async fn frankenphp_toggle_extension(app: AppHandle, name: String, enabled: bool) -> CmdResult<Option<String>> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(validation(format!("not an extension name: {name}")));
    }
    changing(app, &[Data::Php], move |app| crate::servers::frankenphp::toggle_extension(&used_version(app, Runtime::FrankenPHP)?, &name, enabled)).await
}

/// FrankenPHP's own php.ini (created from the version's php.ini-development the first time).
#[tauri::command]
#[specta::specta]
pub async fn frankenphp_read_ini(app: AppHandle) -> CmdResult<TextFile> {
    blocking(move || {
        crate::servers::frankenphp::ensure_prefix(used_version(&app, Runtime::FrankenPHP).ok().as_deref())?;
        let path = crate::servers::frankenphp::ini_path();
        Ok(TextFile { text: std::fs::read_to_string(&path).unwrap_or_default(), path: path.to_string_lossy().into_owned() })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub fn frankenphp_write_ini(app: AppHandle, text: String) -> CmdResult<()> {
    let result = std::fs::write(crate::servers::frankenphp::ini_path(), text);
    changed(&app, &[Data::Php]);
    result.map_err(|e| anyhow_err(e.into()))?;
    tracing::info!("saved FrankenPHP's php.ini");
    Ok(())
}

// ------------------------------------------------------------------ OpenLiteSpeed (in WSL)

/// The WebAdmin password of the last install, until the page shows it once.
static OLS_PASSWORD: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[derive(serde::Serialize, specta::Type)]
pub struct OpenLiteSpeedStatus {
    /// WSL is there to run it.
    pub wsl: bool,
    /// The installed OpenLiteSpeed version (its distribution exists).
    pub version: Option<String>,
    pub distro: String,
    /// Size of the distribution's virtual disk, in bytes.
    pub disk_bytes: Option<f64>,
    pub webadmin_port: u16,
}

#[tauri::command]
#[specta::specta]
pub async fn openlitespeed_status() -> CmdResult<OpenLiteSpeedStatus> {
    use crate::servers::openlitespeed as ols;
    blocking(|| {
        let distro = crate::wsl::distros().into_iter().find(|d| d.name == ols::DISTRO);
        Ok(OpenLiteSpeedStatus {
            wsl: crate::wsl::status().installed,
            version: ols::installed_version(),
            distro: ols::DISTRO.into(),
            disk_bytes: distro.and_then(|d| d.disk_bytes),
            webadmin_port: ols::WEBADMIN_PORT,
        })
    })
    .await
}

/// Create Essenv's WSL distribution and install OpenLiteSpeed in it. Returns the task id; the
/// WebAdmin password is then taken once with `openlitespeed_take_password`.
#[tauri::command(async)]
#[specta::specta]
pub fn openlitespeed_install(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    tracing::info!("installing OpenLiteSpeed in WSL");
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Versions, Data::Distros, Data::WslServers], |ctx| {
        let password = crate::servers::openlitespeed::install(ctx)?;
        *OLS_PASSWORD.lock().unwrap() = Some(password);
        Ok(())
    }))
}

#[tauri::command(async)]
#[specta::specta]
pub fn openlitespeed_take_password() -> Option<String> {
    OLS_PASSWORD.lock().unwrap().take()
}

/// `apt-get upgrade` inside its distribution. Returns the task id.
#[tauri::command(async)]
#[specta::specta]
pub fn openlitespeed_update(app: AppHandle, state: State<AppState>) -> CmdResult<String> {
    if state.servers.running(Runtime::OpenLiteSpeed.slug()).is_some() {
        return Err(validation("Stop OpenLiteSpeed before updating it".to_string()));
    }
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Versions, Data::Distros, Data::WslServers], |ctx| crate::servers::openlitespeed::update(ctx)))
}

/// Stop it and delete its WSL distribution (everything inside it).
#[tauri::command]
#[specta::specta]
pub async fn openlitespeed_remove(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::Versions, Data::Distros, Data::WslServers], |app| {
        app.state::<AppState>().servers.stop(Runtime::OpenLiteSpeed.slug());
        crate::servers::openlitespeed::unregister()
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn openlitespeed_reset_password() -> CmdResult<String> {
    blocking(crate::servers::openlitespeed::reset_password).await
}

/// The version of the lsphp inside (starts the distribution for a moment).
#[tauri::command]
#[specta::specta]
pub async fn openlitespeed_php_version() -> CmdResult<Option<String>> {
    blocking(|| Ok(crate::servers::openlitespeed::installed_version().and_then(|_| crate::servers::openlitespeed::php_version()))).await
}
