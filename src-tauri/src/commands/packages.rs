//! Global packages of every package manager (npm, Composer, pip, uv tools).

#[allow(unused_imports)]
use super::*;

/// Globally installed packages. `version` is the runtime version for per-version managers (npm).
#[tauri::command]
#[specta::specta]
pub async fn list_global_packages(
    manager: packages_mod::PackageManager,
    version: Option<String>,
) -> CmdResult<Vec<packages_mod::GlobalPackage>> {
    if let Some(v) = &version {
        validate::version(v)?;
    }
    blocking(move || packages_mod::list(manager, version.as_deref())).await
}

/// Global packages that have a newer release (asks the registry).
#[tauri::command]
#[specta::specta]
pub async fn outdated_global_packages(
    manager: packages_mod::PackageManager,
    version: Option<String>,
) -> CmdResult<Vec<packages_mod::OutdatedPackage>> {
    if let Some(v) = &version {
        validate::version(v)?;
    }
    blocking(move || packages_mod::outdated(manager, version.as_deref())).await
}

/// Search the package registry (for the install box).
#[tauri::command]
#[specta::specta]
pub async fn search_packages(manager: packages_mod::PackageManager, query: String) -> CmdResult<Vec<packages_mod::PackageHit>> {
    blocking(move || packages_mod::search(manager, &query)).await
}

/// Published versions of a package, newest first (to switch an installed package's version).
#[tauri::command]
#[specta::specta]
pub async fn package_versions(manager: packages_mod::PackageManager, name: String) -> CmdResult<Vec<String>> {
    blocking(move || packages_mod::versions(manager, &name)).await
}

/// What a package manager changes: npm and pip can replace themselves, Cargo and Go fill their caches.
fn changes(manager: packages_mod::PackageManager) -> &'static [Data] {
    use packages_mod::PackageManager::*;
    match manager {
        Npm | Pip => &[Data::Packages, Data::PackageManagers],
        Cargo => &[Data::Packages, Data::Rust],
        Go => &[Data::Packages, Data::Go],
        Composer | UvTool | Pub => &[Data::Packages],
    }
}

/// Install / update / remove global packages. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn global_packages_task(
    app: AppHandle,
    state: State<AppState>,
    manager: packages_mod::PackageManager,
    version: Option<String>,
    action: packages_mod::PackageAction,
    packages: Vec<String>,
) -> CmdResult<String> {
    if let Some(v) = &version {
        validate::version(v)?;
    }
    let cmd = packages_mod::action_command(manager, version.as_deref(), action, &packages).map_err(anyhow_err)?;
    let verify = packages_mod::verify(manager, version.as_deref(), action, &packages).map_err(anyhow_err)?;
    Ok(state.tasks.spawn(&app, changes(manager), cmd, verify))
}
