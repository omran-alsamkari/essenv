//! Runtime versions: list, install, uninstall, set as default.

#[allow(unused_imports)]
use super::*;

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    config: Config,
    installed: HashMap<Runtime, Vec<String>>,
    elevated: bool,
    hosts_path: String,
}

#[tauri::command(async)]
#[specta::specta]
pub fn get_overview(state: State<AppState>) -> Overview {
    Overview {
        config: state.cfg.lock().unwrap().clone(),
        installed: Runtime::ALL.iter().map(|&rt| (rt, runtime::installed_versions(rt))).collect(),
        elevated: hosts_mod::is_elevated(),
        hosts_path: hosts_mod::hosts_path().display().to_string(),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_remote(runtime: Runtime) -> CmdResult<Vec<RemoteVersion>> {
    blocking(move || runtime::fetch_remote(runtime)).await
}

/// Installs the user asked to cancel; the install checks (and clears) its entry.
static CANCELLED: std::sync::Mutex<std::collections::BTreeSet<(Runtime, String)>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// The installs that run now, with their last progress: the page shows them again when it is opened
/// again, and the same version is not installed twice at once.
static INSTALLS: std::sync::Mutex<Vec<InstallProgress>> = std::sync::Mutex::new(Vec::new());

/// A running install, listed in `INSTALLS` until it is dropped.
struct RunningInstall(Runtime, String);

impl RunningInstall {
    fn begin(runtime: Runtime, version: &str) -> anyhow::Result<Self> {
        let mut installs = INSTALLS.lock().unwrap();
        if installs.iter().any(|i| i.runtime == runtime && i.version == version) {
            anyhow::bail!("{} {version} is being installed already", runtime.name());
        }
        installs.push(InstallProgress { runtime, version: version.into(), phase: runtime::InstallPhase::Download, done: 0.0, total: None });
        Ok(Self(runtime, version.into()))
    }

    fn update(&self, progress: &InstallProgress) {
        if let Some(i) = INSTALLS.lock().unwrap().iter_mut().find(|i| i.runtime == self.0 && i.version == self.1) {
            *i = progress.clone();
        }
    }
}

impl Drop for RunningInstall {
    fn drop(&mut self) {
        INSTALLS.lock().unwrap().retain(|i| !(i.runtime == self.0 && i.version == self.1));
    }
}

#[tauri::command]
#[specta::specta]
pub fn running_installs() -> Vec<InstallProgress> {
    INSTALLS.lock().unwrap().clone()
}

/// Stop a running install; it fails with "Cancelled" and removes what it downloaded.
#[tauri::command(async)]
#[specta::specta]
pub fn cancel_install(runtime: Runtime, version: String) -> CmdResult<()> {
    validate::version(&version)?;
    CANCELLED.lock().unwrap().insert((runtime, version));
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn install_version(app: AppHandle, runtime: Runtime, remote: RemoteVersion) -> CmdResult<()> {
    validate::version(&remote.version)?;
    validate::download_url(&remote.url)?;
    changing(app, &[Data::Versions], move |app| install(app, runtime, &remote, &|| false, &mut |_, _, _| {})).await
}

/// Download and install a version; the first one of a runtime becomes its default. The Versions tab shows
/// and can cancel it, whoever started it; `cancelled` is asked too, and `progress` gets each step.
pub(crate) fn install(
    app: &AppHandle,
    runtime: Runtime,
    remote: &RemoteVersion,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(runtime::InstallPhase, u64, Option<u64>),
) -> anyhow::Result<()> {
    let version = remote.version.as_str();
    let running = RunningInstall::begin(runtime, version)?;
    let key = (runtime, version.to_string());
    CANCELLED.lock().unwrap().remove(&key);
    let mut last = Instant::now();
    runtime::install(
        runtime,
        remote,
        |phase, done, total| {
            progress(phase, done, total);
            if last.elapsed() > Duration::from_millis(100) {
                last = Instant::now();
                let progress = InstallProgress { runtime, version: version.into(), phase, done: done as f64, total: total.map(|t| t as f64) };
                running.update(&progress);
                let _ = progress.emit(app);
            }
        },
        &|| cancelled() || CANCELLED.lock().unwrap().remove(&key),
    )?;
    if runtime == Runtime::Flutter {
        crate::flutter::after_install(version, &|line| tracing::info!("flutter {version}: {line}"));
    }
    if runtime == Runtime::Go {
        if let Err(e) = crate::go::check_install(version) {
            let _ = runtime::uninstall(runtime, version);
            return Err(e);
        }
    }
    // First install becomes the default automatically.
    let state = app.state::<AppState>();
    let mut cfg = state.cfg.lock().unwrap();
    if cfg.default_version(runtime).is_none() {
        defaults::apply(&mut cfg, runtime, Some(version))?;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn uninstall_version(app: AppHandle, runtime: Runtime, version: String) -> CmdResult<()> {
    validate::version(&version)?;
    let handle = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || uninstall(&handle.state::<AppState>(), runtime, &version)).await;
    changed(&app, &[Data::Versions]);
    result.map_err(|e| e.to_string())?
}

fn uninstall(state: &AppState, runtime: Runtime, version: &String) -> CmdResult<()> {
    if runtime.is_server() {
        // A Stop under way: uninstall when it is over.
        state.servers.running(runtime.slug());
    }
    check_unused(state, runtime, version)?;
    // Without a lock: a big folder takes a while, and one in use is refused as a whole.
    runtime::uninstall(runtime, version).map_err(anyhow_err)?;
    let mut cfg = state.cfg.lock().unwrap();
    if cfg.default_version(runtime) == Some(version) {
        defaults::apply(&mut cfg, runtime, None)?;
    }
    Ok(())
}

/// Refused while a project, a PHP site's server or the server itself runs with this version.
fn check_unused(state: &AppState, runtime: Runtime, version: &String) -> CmdResult<()> {
    let cfg = state.cfg.lock().unwrap().clone();
    let mut svc = state.svc.lock().unwrap();
    if let Some(s) = cfg.sites.iter().find(|s| cfg.uses(s, runtime, Some(version)) && svc.is_active(&s.id)) {
        return Err(format!("The project {} uses this version: stop it first", s.name).into());
    }
    if runtime == Runtime::Php {
        let used = cfg.server_sites.iter().find(|s| s.php.as_deref() == Some(version.as_str()) && state.servers.status(&s.server).state.is_active());
        if let Some(site) = used {
            return Err(format!("{} uses PHP {version}: stop {} first", site.domain, site.server).into());
        }
    }
    if runtime.is_server() {
        if state.servers.active_version(runtime.slug()).as_ref() == Some(version) {
            return Err(format!("Stop {} first", runtime.name()).into());
        }
    }
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn set_default(app: AppHandle, state: State<AppState>, runtime: Runtime, version: Option<String>) -> CmdResult<()> {
    if let Some(v) = &version {
        validate::version(v)?;
    }
    let result = defaults::apply(&mut state.cfg.lock().unwrap(), runtime, version.as_deref());
    changed(&app, &[Data::Versions]);
    Ok(result?)
}

#[tauri::command]
#[specta::specta]
pub fn install_dir(runtime: Runtime, version: String) -> CmdResult<String> {
    validate::version(&version)?;
    // A server in WSL: the folder of its distribution's disk, in Essenv's wsl folder.
    if let Some(wsl) = crate::servers::server::get(runtime).and_then(|s| s.wsl()) {
        return Ok((wsl.disk_dir)().display().to_string());
    }
    Ok(paths::install_dir(runtime, &version).display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_not_installed_twice_at_once() {
        let version = "0.0.1-test";
        let listed = || running_installs().iter().filter(|i| i.version == version).count();
        let first = RunningInstall::begin(Runtime::Node, version).unwrap();
        assert!(RunningInstall::begin(Runtime::Node, version).err().unwrap().to_string().contains("being installed already"));
        let _other = RunningInstall::begin(Runtime::Go, version).unwrap();
        first.update(&InstallProgress { runtime: Runtime::Node, version: version.into(), phase: runtime::InstallPhase::Extract, done: 3.0, total: Some(9.0) });
        assert!(running_installs().iter().any(|i| i.runtime == Runtime::Node && i.done == 3.0));
        assert_eq!(listed(), 2);
        drop(first);
        assert_eq!(listed(), 1);
        RunningInstall::begin(Runtime::Node, version).unwrap();
    }
}
