//! What every database server can do besides being a server: its databases, users, root password,
//! shell, export / import and data folders. `commands::databases` only calls this.
//!
//! What talks to the server takes a `RunningServer` (the version and port it was started with). What
//! works on the files of a stopped one takes `version`: the one that runs, else the one a start would
//! use (PostgreSQL and MongoDB keep a data folder and a root password per major).

use std::path::Path;

use anyhow::{Result, bail};
use serde::Serialize;
use specta::Type;

use super::db::{Database, DbUser};
use super::{RunningServer, Server};
use crate::tasks::TaskCtx;

/// What the Databases tab shows about the server itself.
#[derive(Serialize, Type)]
pub struct DatabaseInfo {
    /// The port in its config file.
    pub port: u16,
    /// A root password is set (Essenv keeps it encrypted).
    pub root_password: bool,
    /// The data folder exists (made on the first start).
    pub has_data: bool,
    pub data_dir: String,
    /// PostgreSQL / MongoDB: data folders of other majors (to upgrade from or remove).
    pub other_data: Vec<OtherData>,
    /// MongoDB: the installed mongosh (shared by its versions).
    pub mongosh: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct OtherData {
    /// The major that made it (`data-18`).
    pub major: u32,
    pub path: String,
    pub size: f64,
    /// An installed version of that major (pg_upgrade needs the old binaries).
    pub old_version: Option<String>,
}

/// What a new root password may need from the server manager.
pub trait Control {
    /// Stop the server, run `while_stopped`, start the same version again.
    fn restart(&self, while_stopped: &dyn Fn() -> Result<()>) -> Result<RunningServer>;
    /// Stop the tools that run for the server and logged in with the old password (phpMyAdmin): they
    /// start again on their next Open.
    fn stop_tools(&self);
}

pub trait DatabaseServer: Server {
    fn info(&self, version: Option<&str>) -> DatabaseInfo;

    fn databases(&self, on: &RunningServer) -> Result<Vec<Database>>;
    fn create_database(&self, on: &RunningServer, name: &str) -> Result<()>;
    fn drop_database(&self, on: &RunningServer, name: &str) -> Result<()>;

    fn users(&self, on: &RunningServer) -> Result<Vec<DbUser>>;
    /// A new user with all rights on `databases`.
    fn create_user(&self, on: &RunningServer, name: &str, password: &str, databases: &[String]) -> Result<()>;
    /// `host`: only MariaDB / MySQL users have one (pg_hba / bindIp decide it for the others).
    fn set_user_password(&self, on: &RunningServer, name: &str, host: &str, password: &str) -> Result<()>;
    fn drop_user(&self, on: &RunningServer, name: &str, host: &str) -> Result<()>;
    /// Set root's password (None: no password again), keep it encrypted for Essenv's own actions.
    fn set_root_password(&self, on: &RunningServer, password: Option<&str>, control: &dyn Control) -> Result<()>;

    /// A terminal with the server's own client connected as root (to `database`, if given).
    fn open_shell(&self, on: &RunningServer, database: Option<&str>) -> Result<()>;
    /// Export `database` to a .sql file; returns its size.
    fn export(&self, ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<u64>;
    /// Load a .sql file into `database`.
    fn import(&self, ctx: &TaskCtx, on: &RunningServer, database: &str, file: &Path) -> Result<()>;

    /// Delete every database (the data folder in use). The server must be stopped.
    fn remove_data(&self, version: Option<&str>) -> Result<()>;
    /// Delete the data folder of another major.
    fn remove_other_data(&self, _version: Option<&str>, _major: u32) -> Result<()> {
        bail!("{} keeps one data folder", self.runtime().name())
    }
}
