//! A project's `essenv.json` (`project_file.rs`): written from the project, reviewed, and a project set
//! up from it.

#[allow(unused_imports)]
use super::*;
use std::path::Path;

use anyhow::Context;

use crate::project_file::{self as pf, Change, NAME, ProjectFile};
use crate::project_setup::{self as setup, Need, NeedState, Pc, full_path, of_project, relative, site_of};
use crate::servers::server;

fn is_installed(rt: Runtime) -> bool {
    !runtime::installed_versions(rt).is_empty()
}

fn project(cfg: &Config, id: &str) -> anyhow::Result<Site> {
    cfg.sites.iter().find(|s| s.id == id).cloned().ok_or_else(|| anyhow::anyhow!("There is no project {id}"))
}

// ------------------------------------------------------------------ saving

/// What "Save essenv.json" will write, shown first.
#[derive(Debug, Serialize, Type)]
pub struct ProjectFilePreview {
    path: String,
    /// Sent back to save exactly this.
    text: String,
    /// There is a file already, and it says the same.
    exists: bool,
    same: bool,
    /// What changes in the file there is.
    changes: Vec<Change>,
    notes: Vec<String>,
}

fn preview(cfg: &Config, id: &str) -> anyhow::Result<ProjectFilePreview> {
    let project = project(cfg, id)?;
    let folder = Path::new(&project.root);
    let old = pf::load(folder)?;
    let file = of_project(cfg, &project, old.as_ref().map(|o| &o.file), &is_installed);
    let text = pf::write(&file, old.as_ref());
    // What Essenv writes it must be able to read.
    pf::parse(&text)?;
    let mut notes = Vec::new();
    for (name, command) in std::iter::once(("main command", &file.command)).chain(file.processes.iter().map(|p| (p.name.as_str(), &p.command))) {
        if full_path(command) {
            notes.push(format!("The {name} has a full path of this PC: it will not work on another one"));
        }
    }
    let here = cfg.server_sites.iter().filter(|s| relative(&project.root, &s.root).is_some()).count();
    if here > 1 {
        notes.push(format!("The file holds one site: {} of the {here} in this folder", file.site.as_ref().map_or("one", |s| &s.domain)));
    }
    if site_of(cfg, &project).is_some_and(|s| s.hosts_entry && !pf::local_domain(&s.domain)) {
        notes.push("The site's line in the hosts file is left out: a file may only ask for names that end in .test, .localhost, .local, .internal or .example".into());
    }
    if let Some(o) = old.as_ref().filter(|o| !o.unknown.is_empty()) {
        notes.push(format!("Kept, but not known to this Essenv: {}", o.unknown.join(", ")));
    }
    Ok(ProjectFilePreview {
        path: pf::path(folder).display().to_string(),
        exists: old.is_some(),
        same: old.as_ref().is_some_and(|o| o.text == text),
        changes: old.as_ref().map(|o| pf::changes(&o.file, &file)).unwrap_or_default(),
        notes,
        text,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn project_file_preview(app: AppHandle, id: String) -> CmdResult<ProjectFilePreview> {
    blocking(move || {
        let cfg = app.state::<AppState>().cfg.lock().unwrap().clone();
        preview(&cfg, &id)
    })
    .await
}

/// Write the project's `essenv.json` as it was shown (`text`).
#[tauri::command]
#[specta::specta]
pub async fn project_file_save(app: AppHandle, id: String, text: String) -> CmdResult<()> {
    changing(app, &[Data::ProjectFiles], move |app| {
        let state = app.state::<AppState>();
        let mut cfg = state.cfg.lock().unwrap();
        let now = preview(&cfg, &id)?;
        if now.text != text {
            anyhow::bail!("The project or its {NAME} changed meanwhile: look at it again");
        }
        if !now.same {
            crate::textfile::write(Path::new(&now.path), &text).with_context(|| format!("writing {}", now.path))?;
            tracing::info!("wrote {}", now.path);
        }
        cfg.seen_files.insert(id, pf::digest(&text));
        cfg.save()
    })
    .await
}

// ------------------------------------------------------------------ setting up

/// The name in the folder's `essenv.json`, for the project form (None: no such folder or file).
#[tauri::command]
#[specta::specta]
pub async fn project_file_in(folder: String) -> CmdResult<Option<String>> {
    blocking(move || {
        if validate::folder(&folder).is_err() {
            return Ok(None);
        }
        Ok(pf::load(Path::new(&folder))?.map(|l| l.file.name))
    })
    .await
}

/// One command of the file, as the review shows it.
#[derive(Debug, Serialize, Type)]
pub struct ReviewCommand {
    name: String,
    command: String,
    /// `PHP 8.5.1`.
    language: String,
    port: Option<u16>,
    restart: bool,
}

/// What setting up a folder from its file will do; nothing has happened yet.
#[derive(Debug, Serialize, Type)]
pub struct ProjectReview {
    folder: String,
    name: String,
    /// Sent back to set up exactly this.
    text: String,
    /// This folder's project, when there is one: it is updated.
    project: Option<String>,
    project_id: Option<String>,
    commands: Vec<ReviewCommand>,
    needs: Vec<Need>,
    site: Option<String>,
    group: Option<String>,
    /// What changes for the project there is.
    changes: Vec<Change>,
    unknown: Vec<String>,
    notes: Vec<String>,
    /// Why it cannot be set up.
    problem: Option<String>,
}

fn web_port(rt: Runtime) -> u16 {
    server::get(rt).and_then(|s| server::known_ports(s, None).first().copied()).unwrap_or(80)
}

fn is_version_installed(rt: Runtime, version: &str) -> bool {
    runtime::installed_versions(rt).iter().any(|v| v == version)
}

/// The size of each download, when its server says it (all asked at once).
fn add_sizes(needs: &mut [Need]) {
    let Ok(client) = runtime::http() else { return };
    let client = &client;
    std::thread::scope(|scope| {
        // Of MongoDB's zip only a part is downloaded.
        for need in needs.iter_mut().filter(|n| n.runtime != Runtime::MongoDB) {
            let Some(url) = need.remote.as_ref().map(|r| r.url.clone()) else { continue };
            scope.spawn(move || {
                let head = client.head(url).timeout(Duration::from_secs(8)).send().ok().filter(|r| r.status().is_success());
                let length = head.and_then(|r| r.headers().get("content-length")?.to_str().ok()?.parse::<f64>().ok());
                need.size = length.filter(|n| *n > 0.0);
            });
        }
    });
}

fn commands_of(file: &ProjectFile, project: Option<&Site>, needs: &[Need]) -> Vec<ReviewCommand> {
    // The version the project will have; without one (its default, or a problem) what was found for it.
    let language = |rt: Runtime, wanted: &Option<String>, set: Option<&String>| {
        let version = set.cloned().or_else(|| setup::chosen(needs, rt, wanted.as_deref())).or(wanted.clone());
        format!("{} {}", rt.name(), version.as_deref().unwrap_or("(default)"))
    };
    let port = project.map(|p| p.port).or(file.port);
    let main_version = project.and_then(|p| p.version.as_ref());
    let main = match (file.command.as_str(), file.runtime) {
        ("", Runtime::Php) => "php -S (PHP's own web server)".to_string(),
        ("", Runtime::Flutter) => "flutter run -d web-server".into(),
        ("", Runtime::Rust) => "cargo run".into(),
        ("", Runtime::Go) => "go run .".into(),
        (command, _) => command.into(),
    };
    let mut out = vec![ReviewCommand { name: "Main".into(), command: main, language: language(file.runtime, &file.version, main_version), port, restart: false }];
    for (n, p) in file.processes.iter().enumerate() {
        let set = project.and_then(|x| x.processes.get(n));
        let language = match p.runtime.filter(|rt| *rt != file.runtime) {
            Some(rt) => language(rt, &p.version, set.and_then(|x| x.version.as_ref())),
            None => language(file.runtime, &file.version, main_version),
        };
        let port = set.map_or(p.port, |x| x.port);
        out.push(ReviewCommand { name: p.name.clone(), command: p.command.clone(), language, port, restart: p.restart });
    }
    out
}

fn review(cfg: &Config, folder: &str) -> anyhow::Result<ProjectReview> {
    let loaded = pf::load(Path::new(folder))?.with_context(|| format!("There is no {NAME} in {folder}"))?;
    let file = &loaded.file;
    let mut needs = setup::needs(cfg, file, &runtime::installed_versions, &runtime::fetch_remote)?;
    add_sizes(&mut needs);
    let has = |rt: Runtime, wanted: Option<&str>| setup::chosen(&needs, rt, wanted);
    let next = setup::next(cfg, folder, file, &Pc { has: &has, installed: &is_version_installed, web_port: &web_port });
    let mut problem = setup::problem(&needs);
    let next = next.map_err(|e| problem.get_or_insert(format!("{e:#}")).clone()).ok();
    let known = setup::project_in(cfg, folder, &file.name);
    Ok(ProjectReview {
        folder: folder.into(),
        name: file.name.clone(),
        project: known.map(|p| p.name.clone()),
        project_id: known.map(|p| p.id.clone()),
        commands: commands_of(file, next.as_ref().map(|n| &n.project), &needs),
        site: file.site.as_ref().map(pf::site_text),
        group: next.as_ref().and_then(|n| n.group.clone()),
        changes: next.as_ref().map(|n| setup::changes(cfg, n)).unwrap_or_default(),
        notes: next.map(|n| n.notes).unwrap_or_default(),
        unknown: loaded.unknown,
        text: loaded.text,
        needs,
        problem,
    })
}

/// Read a folder's `essenv.json` and say what setting it up will do.
#[tauri::command]
#[specta::specta]
pub async fn project_file_review(app: AppHandle, folder: String) -> CmdResult<ProjectReview> {
    validate::folder(&folder)?;
    blocking(move || {
        let cfg = app.state::<AppState>().cfg.lock().unwrap().clone();
        review(&cfg, &folder)
    })
    .await
}

/// Set the project up as reviewed (`text`): download what is missing, then add or update the project, its
/// site and its group in one step. Returns the task id. Nothing is started.
#[tauri::command(async)]
#[specta::specta]
pub fn project_file_apply(app: AppHandle, state: State<AppState>, folder: String, text: String) -> CmdResult<String> {
    validate::folder(&folder)?;
    let handle = app.clone();
    let changes = &[Data::Versions, Data::Projects, Data::ServerSites, Data::Groups, Data::ProjectFiles];
    Ok(state.tasks.spawn_cancellable(&app, changes, move |ctx| apply(&handle, ctx, &folder, &text)))
}

fn apply(app: &AppHandle, ctx: &tasks_mod::TaskCtx, folder: &str, text: &str) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let log = |line: String| (ctx.log)(line);
    let loaded = pf::load(Path::new(folder))?.with_context(|| format!("There is no {NAME} in {folder}"))?;
    if loaded.text != text {
        anyhow::bail!("{NAME} changed since you looked at it: open it again");
    }
    let file = &loaded.file;
    let cfg = state.cfg.lock().unwrap().clone();
    let needs = setup::needs(&cfg, file, &runtime::installed_versions, &runtime::fetch_remote)?;
    if let Some(problem) = setup::problem(&needs) {
        anyhow::bail!(problem);
    }
    // What cannot work is refused before the downloads.
    let has = |rt: Runtime, wanted: Option<&str>| setup::chosen(&needs, rt, wanted);
    setup::next(&cfg, folder, file, &Pc { has: &has, installed: &is_version_installed, web_port: &web_port })?;
    for need in &needs {
        let Some(remote) = need.remote.as_ref().filter(|_| need.state == NeedState::Download) else { continue };
        ctx.check()?;
        log(format!("Downloading {} {}...", need.runtime.name(), remote.version));
        let mut shown = 0;
        super::versions::install(app, need.runtime, remote, ctx.cancelled, &mut |phase, done, total| {
            let percent = total.filter(|t| *t > 0).map_or(0, |t| done * 100 / t);
            if phase == runtime::InstallPhase::Download && percent >= shown + 10 {
                shown = percent / 10 * 10;
                log(format!("  {shown}%"));
            }
        })?;
        log(format!("Installed {} {}", need.runtime.name(), remote.version));
    }
    // A web server that was just installed has no config yet.
    if let Some(site) = &file.site {
        if let Some(server) = server::get(site.server).filter(|s| s.wsl().is_none() && is_installed(s.runtime())) {
            server.prepare(None)?;
        }
    }
    ctx.check()?;
    let next = {
        let mut cfg = state.cfg.lock().unwrap();
        let has = |rt: Runtime, wanted: Option<&str>| setup::installed_for(&cfg, rt, wanted, &runtime::installed_versions(rt));
        let mut next = setup::next(&cfg, folder, file, &Pc { has: &has, installed: &is_version_installed, web_port: &web_port })?;
        // With something left out, the row goes on to offer the review.
        if next.left_out.is_empty() {
            next.cfg.seen_files.insert(next.project.id.clone(), pf::digest(text));
        }
        let before = cfg.host_domains();
        next.cfg.save()?;
        *cfg = next.cfg.clone();
        state.svc.lock().unwrap().stop_removed(&next.project);
        if let Some(warning) = super::sites::sync_hosts_if_changed(&cfg, before) {
            log(warning);
        }
        next
    };
    tracing::info!("{} from {NAME}: {}", if next.known { "updated" } else { "set up" }, next.project.name);
    next.notes.iter().for_each(|n| log(n.clone()));
    for rt in &next.web {
        match super::servers::apply_sites(app, *rt) {
            Ok(None) => {}
            Ok(Some(warning)) => log(warning),
            Err(e) => log(format!("{}'s sites could not be written: {e:#}", rt.name())),
        }
    }
    log(match &next.group {
        Some(g) => format!("{} is ready: start the group {g} on the Groups page", next.project.name),
        None => format!("{} is ready: start it on the {} page", next.project.name, next.project.runtime.name()),
    });
    Ok(())
}

// ------------------------------------------------------------------ a file that changed

/// A project whose `essenv.json` says something else than the project.
#[derive(Debug, Serialize, Type)]
pub struct ProjectFileState {
    /// The project's id.
    id: String,
    /// The project was saved to its file or set up from it before; else the file is new to Essenv.
    seen: bool,
    /// The file cannot be read.
    error: Option<String>,
}

/// None: no file, one the user has seen, or one that says what the project is.
fn file_state(cfg: &Config, project: &Site) -> Option<ProjectFileState> {
    // A folder in WSL: looking into it would start its distribution.
    if project.root.starts_with("\\\\") {
        return None;
    }
    let seen = cfg.seen_files.get(&project.id);
    let state = |error: Option<String>| Some(ProjectFileState { id: project.id.clone(), seen: seen.is_some(), error });
    let loaded = match pf::load(Path::new(&project.root)) {
        Ok(loaded) => loaded?,
        Err(e) => return state(Some(format!("{e:#}"))),
    };
    let its_project = setup::project_in(cfg, &project.root, &loaded.file.name).is_some_and(|p| p.id == project.id);
    if !its_project || seen.is_some_and(|s| *s == pf::digest(&loaded.text)) {
        return None;
    }
    // What is not installed counts as a change, except a server that the review could only leave out.
    let has = |rt: Runtime, wanted: Option<&str>| {
        let installed = setup::installed_for(cfg, rt, wanted, &runtime::installed_versions(rt));
        installed.or_else(|| (!crate::groups::single_install(rt)).then(|| wanted.unwrap_or("0").to_string()))
    };
    match setup::next(cfg, &project.root, &loaded.file, &Pc { has: &has, installed: &is_version_installed, web_port: &web_port }) {
        Ok(next) if setup::changes(cfg, &next).is_empty() => None,
        // An error too: the review says what is wrong.
        _ => state(None),
    }
}

/// The projects whose `essenv.json` waits for a review (a `git pull` changed it). Only reads.
#[tauri::command]
#[specta::specta]
pub async fn project_files(app: AppHandle) -> CmdResult<Vec<ProjectFileState>> {
    blocking(move || {
        let cfg = app.state::<AppState>().cfg.lock().unwrap().clone();
        Ok(cfg.sites.iter().filter_map(|s| file_state(&cfg, s)).collect())
    })
    .await
}

/// "Keep as it is": the project stays, and this text of its file (as the review showed it) is not offered again.
#[tauri::command]
#[specta::specta]
pub async fn project_file_keep(app: AppHandle, id: String, text: String) -> CmdResult<()> {
    changing(app, &[Data::ProjectFiles], move |app| {
        let state = app.state::<AppState>();
        let mut cfg = state.cfg.lock().unwrap();
        project(&cfg, &id)?;
        cfg.seen_files.insert(id, pf::digest(&text));
        cfg.save()
    })
    .await
}
