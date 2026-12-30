//! Projects (sites): start / stop / logs, and their settings.

#[allow(unused_imports)]
use super::*;

#[derive(Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum ServiceStatus {
    Running,
    Stopped,
    Exited,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    id: String,
    status: ServiceStatus,
    exit_code: Option<i32>,
    url: String,
    version: Option<String>,
    /// Its other processes, in their order. The fields above are its main one's.
    processes: Vec<ProcessInfo>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    /// The id of its log.
    id: String,
    name: String,
    status: ServiceStatus,
    exit_code: Option<i32>,
}

fn status_of(svc: &mut ServiceManager, id: &str) -> (ServiceStatus, Option<i32>) {
    match svc.status(id) {
        Status::Running => (ServiceStatus::Running, None),
        Status::Stopped => (ServiceStatus::Stopped, None),
        Status::Exited(c) => (ServiceStatus::Exited, c),
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn list_services(state: State<AppState>) -> Vec<ServiceInfo> {
    let cfg = state.cfg.lock().unwrap();
    let mut svc = state.svc.lock().unwrap();
    cfg.sites
        .iter()
        .map(|s| {
            let (status, exit_code) = status_of(&mut svc, &s.id);
            let processes = s.processes.iter().map(|p| {
                let id = s.process_id(&p.name);
                let (status, exit_code) = status_of(&mut svc, &id);
                ProcessInfo { id, name: p.name.clone(), status, exit_code }
            });
            let processes = processes.collect();
            ServiceInfo { id: s.id.clone(), status, exit_code, url: s.url(), version: cfg.resolve_version(s), processes }
        })
        .collect()
}

pub fn find_site(cfg: &Config, id: &str) -> CmdResult<Site> {
    cfg.sites.iter().find(|s| s.id == id).cloned().ok_or_else(|| "site not found".into())
}

#[tauri::command(async)]
#[specta::specta]
pub fn start_site(state: State<AppState>, id: String) -> CmdResult<()> {
    // By hand: no group stops it later.
    state.runs.lock().unwrap().forget(&(crate::groups::MemberKind::Project, id.clone()));
    let cfg = state.cfg.lock().unwrap();
    let site = find_site(&cfg, &id)?;
    let failed = state.svc.lock().unwrap().start(&site, &cfg).map_err(anyhow_err)?;
    all_started(&site, failed)
}

/// The project runs, but not all of it.
fn all_started(site: &Site, failed: Vec<String>) -> CmdResult<()> {
    if failed.is_empty() { Ok(()) } else { Err(format!("{} runs without {}", site.name, failed.join("; ")).into()) }
}

/// Start, stop or restart one process of a project (None: its main one).
#[tauri::command(async)]
#[specta::specta]
pub fn process_action(state: State<AppState>, id: String, process: Option<String>, action: groups::MemberAction) -> CmdResult<()> {
    use groups::MemberAction;
    let cfg = state.cfg.lock().unwrap();
    let site = find_site(&cfg, &id)?;
    let process = match process {
        Some(name) => Some(site.processes.iter().find(|p| p.name == name).ok_or_else(|| format!("{} has no process {name}", site.name))?),
        None => None,
    };
    let mut svc = state.svc.lock().unwrap();
    if matches!(action, MemberAction::Stop | MemberAction::Restart) {
        svc.stop_one(&process.map_or(site.id.clone(), |p| site.process_id(&p.name)));
    }
    if matches!(action, MemberAction::Start | MemberAction::Restart) {
        match process {
            Some(p) => svc.start_process(&site, p, &cfg),
            None => svc.start_main(&site, &cfg),
        }
        .map_err(anyhow_err)?;
    }
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn stop_site(state: State<AppState>, id: String) {
    // By hand: no group stops it later.
    state.runs.lock().unwrap().forget(&(crate::groups::MemberKind::Project, id.clone()));
    state.svc.lock().unwrap().stop(&id);
}

#[tauri::command(async)]
#[specta::specta]
pub fn restart_site(state: State<AppState>, id: String) -> CmdResult<()> {
    let cfg = state.cfg.lock().unwrap();
    let site = find_site(&cfg, &id)?;
    let mut svc = state.svc.lock().unwrap();
    svc.stop(&id);
    let failed = svc.start(&site, &cfg).map_err(anyhow_err)?;
    all_started(&site, failed)
}

/// Starts every stopped site; returns the errors (one per failed site).
#[tauri::command(async)]
#[specta::specta]
pub fn start_all(state: State<AppState>) -> Vec<String> {
    let cfg = state.cfg.lock().unwrap();
    let mut svc = state.svc.lock().unwrap();
    cfg.sites
        .iter()
        .filter_map(|s| {
            if svc.is_running(&s.id) {
                return None;
            }
            match svc.start(s, &cfg) {
                Ok(failed) if failed.is_empty() => None,
                Ok(failed) => Some(format!("{} runs without {}", s.name, failed.join("; "))),
                Err(e) => Some(format!("{}: {e:#}", s.name)),
            }
        })
        .collect()
}

#[tauri::command(async)]
#[specta::specta]
pub fn stop_all(state: State<AppState>) {
    state.svc.lock().unwrap().stop_all();
}

#[tauri::command(async)]
#[specta::specta]
pub fn site_logs(state: State<AppState>, id: String) -> Vec<String> {
    state.svc.lock().unwrap().logs(&id)
}

#[tauri::command(async)]
#[specta::specta]
pub fn clear_logs(app: AppHandle, state: State<AppState>, id: String) {
    state.svc.lock().unwrap().clear_logs(&id);
    changed(&app, &[Data::Logs]);
}

#[tauri::command(async)]
#[specta::specta]
pub fn new_site(state: State<AppState>) -> Site {
    state.cfg.lock().unwrap().new_site()
}

/// Add or update a site. Returns a warning if the hosts file could not be updated.
#[tauri::command(async)]
#[specta::specta]
pub fn save_site(app: AppHandle, state: State<AppState>, site: Site) -> CmdResult<Option<String>> {
    let result = store_site(&state, site);
    changed(&app, &[Data::Projects]);
    result
}

fn store_site(state: &AppState, site: Site) -> CmdResult<Option<String>> {
    let mut cfg = state.cfg.lock().unwrap();
    cfg.validate(&site).map_err(|m| error::AppError::new(error::ErrorKind::Validation, m))?;
    let before = cfg.host_domains();
    match cfg.sites.iter_mut().find(|s| s.id == site.id) {
        Some(existing) => *existing = site.clone(),
        None => cfg.sites.push(site.clone()),
    }
    cfg.save().map_err(anyhow_err)?;
    state.svc.lock().unwrap().stop_removed(&site);
    Ok(sync_hosts_if_changed(&cfg, before))
}

#[tauri::command(async)]
#[specta::specta]
pub fn delete_site(app: AppHandle, state: State<AppState>, id: String) -> CmdResult<Option<String>> {
    let result = remove_site(&state, id);
    changed(&app, &[Data::Projects]);
    result
}

fn remove_site(state: &AppState, id: String) -> CmdResult<Option<String>> {
    state.svc.lock().unwrap().stop(&id);
    let mut cfg = state.cfg.lock().unwrap();
    let before = cfg.host_domains();
    cfg.sites.retain(|s| s.id != id);
    cfg.seen_files.remove(&id);
    cfg.save().map_err(anyhow_err)?;
    Ok(sync_hosts_if_changed(&cfg, before))
}

pub fn sync_hosts_if_changed(cfg: &Config, before: Vec<String>) -> Option<String> {
    let after = cfg.host_domains();
    if after == before {
        return None;
    }
    hosts_mod::sync_domains(&after).err().map(|e| format!("Site saved, but {e:#}"))
}
