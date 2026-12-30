//! Tauri commands, one module per feature. Commands stay thin: validate the arguments
//! (`validate.rs`), call the feature module, map the result.

#![allow(unused_imports)]

pub(crate) use std::collections::HashMap;
pub(crate) use std::sync::{Arc, Mutex};
pub(crate) use std::time::{Duration, Instant};

pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use specta::Type;
pub(crate) use tauri::{AppHandle, Manager, State};
pub(crate) use tauri_specta::Event;

pub(crate) use crate::config::{Config, Site};
pub(crate) use crate::events::{Data, InstallProgress, LogLine, ServiceChanged, changed};
pub(crate) use crate::runtime::{self, RemoteVersion, Runtime};
pub(crate) use crate::services::{ServiceEvent, ServiceManager, Status};
pub(crate) use crate::{
    composer as composer_mod, defaults, envpath, error, hosts as hosts_mod, npm, packages as packages_mod, paths, php as php_mod,
    php_ext, python as python_mod, tasks as tasks_mod, uv as uv_mod, validate,
};

pub struct AppState {
    pub cfg: Mutex<Config>,
    pub svc: Mutex<ServiceManager>,
    pub tasks: tasks_mod::Tasks,
    /// Web servers and databases.
    pub servers: crate::servers::Servers,
    /// Their CPU / RAM history (also inside `servers`; here so reading it never waits for a start).
    pub stats: crate::servers::stats::Stats,
    /// Why each group member did not start in its group's last run: group id -> member key
    /// (`server:mysql`, `site:<id>`, `project:<id>`) -> reason.
    pub group_errors: Mutex<HashMap<String, HashMap<String, String>>>,
    /// The running groups and which group started each member.
    pub runs: Mutex<crate::groups::Runs>,
}

/// Every command returns this: errors reach the UI as `{ kind, message }`.
pub type CmdResult<T> = Result<T, error::AppError>;

pub fn anyhow_err(e: anyhow::Error) -> error::AppError {
    e.into()
}

pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(anyhow_err)
}

/// `blocking` for work that changes data: when it is over the pages read `what` again, also after an
/// error (something may be half done).
pub async fn changing<T: Send + 'static>(
    app: AppHandle,
    what: &'static [Data],
    work: impl FnOnce(&AppHandle) -> anyhow::Result<T> + Send + 'static,
) -> CmdResult<T> {
    let handle = app.clone();
    let result = blocking(move || work(&handle)).await;
    changed(&app, what);
    result
}

/// A text file shown in an editor (php.ini, ...).
#[derive(Serialize, Type)]
pub struct TextFile {
    path: String,
    text: String,
}

/// A tool bundled inside one runtime version (npm in Node.js, pip in Python).
#[derive(Serialize, Type)]
pub struct BundledToolRow {
    /// Runtime version, e.g. Node.js "26.13.1".
    runtime: String,
    /// Tool version currently inside it.
    tool: Option<String>,
    /// Newest release of each tool major that supports this runtime version, newest first.
    choices: Vec<String>,
}

#[derive(Serialize, Type)]
pub struct BundledToolOverview {
    rows: Vec<BundledToolRow>,
    /// Set when the registry could not be reached (rows still show the local versions).
    error: Option<String>,
}

pub mod versions;
pub mod sites;
pub mod project_file;
pub mod hosts;
pub mod node;
pub mod python;
pub mod packages;
pub mod php;
pub mod uv;
pub mod composer;
pub mod tasks;
pub mod gradle;
pub mod go;
pub mod android;
pub mod rust;
pub mod flutter;
pub mod servers;
pub mod wsl;
pub mod databases;
pub mod redis;
pub mod settings;
pub mod typesense;
pub mod meilisearch;
pub mod objstore;
pub mod groups;
