//! Events Rust pushes to the UI.

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;
use tauri_specta::Event;

use crate::runtime::Runtime;

/// Download progress of a version install.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct InstallProgress {
    pub runtime: Runtime,
    pub version: String,
    pub phase: crate::runtime::InstallPhase,
    pub done: f64,
    pub total: Option<f64>,
}

/// A site started, stopped or its process exited.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct ServiceChanged {
    pub id: String,
}

/// A new output line from a running site.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct LogLine {
    pub id: String,
    pub line: String,
}

/// A server (web server, database) started, stopped or exited.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct ServerChanged {
    pub id: String,
}

/// A new CPU / RAM measurement of a running server (about once a second).
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct ServerStats {
    pub id: String,
    pub sample: crate::servers::stats::Sample,
}

/// A group's run ended: Start or Stop (`stopped`), from the page or in the background
/// (`background`: the start when Essenv opens, the tray, which no task shows). `failed` names the
/// members that did not start, with their reasons.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct GroupFinished {
    pub group: String,
    pub stopped: bool,
    pub background: bool,
    pub failed: Vec<String>,
}

/// What a command or a task can change, by what the pages show. `src/lib/refresh.ts` lists the
/// queries of each one (a new one does not compile there until it has its line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum Data {
    /// The installed versions and the defaults of every runtime and server.
    Versions,
    /// The projects of the runtime pages.
    Projects,
    /// A project's `essenv.json`, or that the user has seen it.
    ProjectFiles,
    /// The sites of the web servers.
    ServerSites,
    /// The groups and why their members did not start; whether Essenv starts with Windows.
    Groups,
    /// A server's config file, modules, password or key.
    ServerConfig,
    /// What a server stores: databases, users, keys, indexes, collections, buckets.
    ServerData,
    /// phpMyAdmin, pgAdmin and MongoDB Compass.
    DatabaseTools,
    /// WSL itself: installed, its version.
    Wsl,
    /// WSL's distributions: which there are, which run, their disks.
    Distros,
    /// A server in one of Essenv's own distributions was installed, changed or removed. Its queries
    /// read files inside WSL, which starts the distribution: not named by other changes.
    WslServers,
    /// The global packages of a package manager.
    Packages,
    /// The package managers: npm and pip inside a version, uv, Composer.
    PackageManagers,
    /// The `.venv` of the Python projects.
    Venvs,
    /// php.ini, the options and the extensions of a PHP version or of FrankenPHP's own PHP.
    Php,
    /// Microsoft's Visual C++ runtime.
    VcRuntime,
    /// The Android SDK and its packages.
    Android,
    /// rustup, its toolchains, targets and components, and the crate cache.
    Rust,
    /// Go's caches.
    Go,
    /// Gradle's home: wrapper downloads and caches.
    Gradle,
    /// Settings files: .npmrc, pip.ini, uv.toml, gradle.properties, cargo's config.toml, Composer's, .wslconfig.
    SettingsFiles,
    /// A log that was emptied.
    Logs,
}

/// A command or a task is over and changed this (or may have, when it failed half-way): the pages
/// read it again.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct DataChanged {
    pub what: Vec<Data>,
}

/// The window is closed and only in the tray for a while: a page that holds nothing only it knows answers with
/// `give_up_page` (`src/lib/in-tray.ts`).
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct InTray {}

/// Tell the pages what changed. Call it when the work is over and no lock is held.
pub fn changed(app: &AppHandle, what: &[Data]) {
    let _ = DataChanged { what: what.to_vec() }.emit(app);
}
