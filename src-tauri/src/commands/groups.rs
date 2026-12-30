//! The Groups page: named groups of servers, sites and projects, Start / Stop per group (several
//! at a time, shared members kept running), and the start when Essenv opens.

#[allow(unused_imports)]
use super::*;
use crate::events::GroupFinished;
use crate::groups::{self, Group, GroupState, Known, Member, MemberKind};
use crate::servers::{ServerState, server};

/// A member as the page shows it.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct MemberInfo {
    pub member: Member,
    /// A server's name, a site's domain, a project's name.
    pub name: String,
    /// A server's runtime (a site: its server's), or the project's.
    pub runtime: Runtime,
    /// The language and version a site or project runs (`PHP 8.5`, `Python 3.13.1`, `static files`).
    pub language: Option<String>,
    /// The versions a server can be pinned to (empty: nothing to pick, a WSL server, a site or a project).
    pub versions: Vec<String>,
    /// What "Default" means now (a server's default, else its newest installed version; a project's
    /// version).
    pub default_version: Option<String>,
    /// The port(s) it is set to use.
    pub ports: Vec<u16>,
    /// The name of an earlier member on the same port.
    pub clash: Option<String>,
    /// Why it did not start in the group's last run.
    pub last_error: Option<String>,
    /// Running now (a site: its server runs).
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct GroupInfo {
    pub id: String,
    pub name: String,
    pub with_essenv: bool,
    pub state: GroupState,
    pub members: Vec<MemberInfo>,
}

/// Something that can be added to a group (the page leaves out what a group has already).
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct Candidate {
    pub kind: MemberKind,
    pub id: String,
    pub name: String,
    pub runtime: Runtime,
    /// `Nginx · PHP 8.5`, `Python project · 3.13.1`.
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct GroupsView {
    pub groups: Vec<GroupInfo>,
    pub candidates: Vec<Candidate>,
}

fn key_str(m: &Member) -> String {
    let kind = match m.kind {
        MemberKind::Server => "server",
        MemberKind::Site => "site",
        MemberKind::Project => "project",
    };
    format!("{kind}:{}", m.id)
}

/// The server's runtime when it is installed (the tools Essenv starts by itself are not servers here).
fn installed_server(id: &str) -> Option<Runtime> {
    server::runtime_of(id).filter(|rt| !runtime::installed_versions(*rt).is_empty())
}

fn server_of_site(cfg: &Config, site: &str) -> Option<String> {
    cfg.server_sites.iter().find(|s| s.id == site).map(|s| s.server.clone())
}

fn known(cfg: &Config, m: &Member) -> Option<Known> {
    match m.kind {
        MemberKind::Server => installed_server(&m.id).map(Known::Server),
        MemberKind::Site => {
            let server = server_of_site(cfg, &m.id)?;
            installed_server(&server).map(|_| Known::Site(server))
        }
        MemberKind::Project => cfg.sites.iter().any(|s| s.id == m.id).then_some(Known::Project),
    }
}

fn rt_of(m: &Member) -> Option<Runtime> {
    (m.kind == MemberKind::Server).then(|| server::runtime_of(&m.id)).flatten()
}

fn find(groups: &[Group], id: &str) -> anyhow::Result<Group> {
    groups.iter().find(|g| g.id == id).cloned().ok_or_else(|| anyhow::anyhow!("There is no group {id}"))
}

/// At start-up: section 16's single Startup group becomes a group (when it had members).
pub fn migrate(state: &AppState) {
    let mut cfg = state.cfg.lock().unwrap();
    let old = cfg.startup.take();
    let members = old.as_ref().map_or(0, |o| o.members.len());
    if groups::migrate(&mut cfg.groups, old) {
        tracing::info!("groups: the Startup group ({members} members) moved into the groups");
        if let Err(e) = cfg.save() {
            tracing::warn!("groups: saving after the move failed: {e:#}");
        }
    }
}

/// The groups without members whose server was uninstalled or site / project deleted (saved when
/// any went).
fn cleaned(state: &AppState) -> Vec<Group> {
    let mut cfg = state.cfg.lock().unwrap();
    let results: Vec<(Vec<Member>, Vec<Member>)> = cfg.groups.iter().map(|g| groups::clean(&g.members, |m| known(&cfg, m).is_some())).collect();
    let mut changed = false;
    for (g, (kept, dropped)) in cfg.groups.iter_mut().zip(results) {
        for m in &dropped {
            tracing::info!("group {}: dropped {} (no longer installed / no such site or project)", g.name, m.id);
        }
        if !dropped.is_empty() {
            g.members = kept;
            changed = true;
        }
    }
    if changed {
        if let Err(e) = cfg.save() {
            tracing::warn!("groups: saving after the drop failed: {e:#}");
        }
    }
    cfg.groups.clone()
}

fn server_running(state: &AppState, id: &str) -> bool {
    state.servers.status(id).state == ServerState::Running
}

/// `member_up` once a start or stop of its server under way is over.
fn settled_up(state: &AppState, cfg: &Config, m: &Member) -> bool {
    match m.kind {
        MemberKind::Server => state.servers.running(&m.id).is_some(),
        // Something of it may still run after its main process ended.
        MemberKind::Project => state.svc.lock().unwrap().is_active(&m.id),
        MemberKind::Site => member_up(state, cfg, m),
    }
}

fn member_up(state: &AppState, cfg: &Config, m: &Member) -> bool {
    match m.kind {
        MemberKind::Server => server_running(state, &m.id),
        MemberKind::Site => server_of_site(cfg, &m.id).is_some_and(|s| server_running(state, &s)),
        MemberKind::Project => state.svc.lock().unwrap().is_running(&m.id),
    }
}

fn member_info(state: &AppState, cfg: &Config, errors: Option<&HashMap<String, String>>, m: &Member) -> Option<MemberInfo> {
    let last_error = errors.and_then(|e| e.get(&key_str(m)).cloned());
    let running = member_up(state, cfg, m);
    match m.kind {
        MemberKind::Server => {
            let server = server::by_id(&m.id)?;
            let rt = server.runtime();
            let installed = runtime::installed_versions(rt);
            let default_version = groups::version_to_start(rt, None, cfg.default_version(rt).map(String::as_str), &installed).ok();
            let status = state.servers.status(rt.slug());
            let port = status.ports.first().copied().filter(|_| status.state == ServerState::Running);
            Some(MemberInfo {
                member: m.clone(),
                name: rt.name().into(),
                runtime: rt,
                language: None,
                versions: if groups::single_install(rt) { Vec::new() } else { installed },
                default_version,
                ports: server::known_ports(server, port),
                clash: None,
                last_error,
                running,
            })
        }
        MemberKind::Site => {
            let site = cfg.server_sites.iter().find(|s| s.id == m.id)?;
            let rt = server::runtime_of(&site.server)?;
            Some(MemberInfo {
                member: m.clone(),
                name: site.domain.clone(),
                runtime: rt,
                language: Some(site_language(rt, site.php.as_deref())),
                versions: Vec::new(),
                default_version: None,
                ports: vec![site.port],
                clash: None,
                last_error,
                running,
            })
        }
        MemberKind::Project => {
            let site = cfg.sites.iter().find(|s| s.id == m.id)?;
            let version = cfg.resolve_version(site);
            Some(MemberInfo {
                member: m.clone(),
                name: site.name.clone(),
                runtime: site.runtime,
                language: Some(format!("{} {}", site.runtime.name(), version.as_deref().unwrap_or("(none installed)"))),
                versions: Vec::new(),
                default_version: version,
                ports: site.ports(),
                clash: None,
                last_error,
                running,
            })
        }
    }
}

fn site_language(rt: Runtime, php: Option<&str>) -> String {
    match php {
        Some("bundled") => format!("{}'s PHP", rt.name()),
        Some(v) => format!("PHP {v}"),
        None => "static files".into(),
    }
}

fn view(state: &AppState) -> GroupsView {
    let list = cleaned(state);
    // A copy: the server and project locks are taken below, never while holding the config's.
    let cfg = state.cfg.lock().unwrap().clone();
    let errors = state.group_errors.lock().unwrap().clone();
    let running: std::collections::BTreeSet<String> = state.runs.lock().unwrap().running.clone();
    let groups = list
        .iter()
        .map(|g| {
            let mut members: Vec<MemberInfo> = g.members.iter().filter_map(|m| member_info(state, &cfg, errors.get(&g.id), m)).collect();
            // A site shares its port with its server (it listens there): not a clash.
            let ports: Vec<Vec<u16>> = members.iter().map(|m| if m.member.kind == MemberKind::Site { Vec::new() } else { m.ports.clone() }).collect();
            let names: Vec<String> = members.iter().map(|m| m.name.clone()).collect();
            for (m, clash) in members.iter_mut().zip(groups::clashes(&ports)) {
                m.clash = clash.map(|n| names[n].clone());
            }
            let up = members.iter().filter(|m| m.running).count();
            let state = groups::state_of(running.contains(&g.id), up, members.len());
            GroupInfo { id: g.id.clone(), name: g.name.clone(), with_essenv: g.with_essenv, state, members }
        })
        .collect();
    let mut candidates: Vec<Candidate> = Runtime::ALL
        .into_iter()
        .filter(|rt| rt.is_server() && !runtime::installed_versions(*rt).is_empty())
        .map(|rt| Candidate { kind: MemberKind::Server, id: rt.slug().into(), name: rt.name().into(), runtime: rt, detail: "Server".into() })
        .collect();
    candidates.sort_by(|a, b| a.name.cmp(&b.name));
    for s in &cfg.server_sites {
        if let Some(rt) = installed_server(&s.server) {
            candidates.push(Candidate { kind: MemberKind::Site, id: s.id.clone(), name: s.domain.clone(), runtime: rt, detail: format!("{} · {}", rt.name(), site_language(rt, s.php.as_deref())) });
        }
    }
    for s in &cfg.sites {
        let version = cfg.resolve_version(s).unwrap_or_default();
        candidates.push(Candidate { kind: MemberKind::Project, id: s.id.clone(), name: s.name.clone(), runtime: s.runtime, detail: format!("{} project · {version}", s.runtime.name()) });
    }
    GroupsView { groups, candidates }
}

#[tauri::command]
#[specta::specta]
pub async fn groups_view(app: AppHandle) -> CmdResult<GroupsView> {
    blocking(move || Ok(view(&app.state::<AppState>()))).await
}

/// A new, empty group.
#[tauri::command]
#[specta::specta]
pub async fn group_create(app: AppHandle, name: String) -> CmdResult<GroupsView> {
    changing(app, &[Data::Groups], move |app| {
        let state = app.state::<AppState>();
        {
            let mut cfg = state.cfg.lock().unwrap();
            if cfg.groups.len() >= groups::MAX_GROUPS {
                anyhow::bail!("At most {} groups", groups::MAX_GROUPS);
            }
            let name = groups::check_name(&name, None, &cfg.groups)?;
            let id = groups::new_id(&name, &cfg.groups);
            tracing::info!("group {name} created ({id})");
            cfg.groups.push(Group { id, name, members: Vec::new(), with_essenv: false });
            cfg.save()?;
        }
        Ok(view(&state))
    })
    .await
}

/// Save a group (name, members, pinned versions, the order within each kind, with Essenv). A site's
/// server is added when missing; stored in start order.
#[tauri::command]
#[specta::specta]
pub async fn group_save(app: AppHandle, group: Group) -> CmdResult<GroupsView> {
    changing(app, &[Data::Groups], move |app| {
        let state = app.state::<AppState>();
        {
            let mut cfg = state.cfg.lock().unwrap();
            let at = cfg.groups.iter().position(|g| g.id == group.id).ok_or_else(|| anyhow::anyhow!("There is no group {}", group.id))?;
            let name = groups::check_name(&group.name, Some(&group.id), &cfg.groups)?;
            let members = groups::with_site_servers(group.members, |s| server_of_site(&cfg, s));
            groups::check(&members, |m| known(&cfg, m), runtime::installed_versions)?;
            let members = groups::sorted(members, rt_of);
            tracing::info!("group {name} saved: {} members, with Essenv {}", members.len(), group.with_essenv);
            cfg.groups[at] = Group { id: group.id, name, members, with_essenv: group.with_essenv };
            cfg.save()?;
        }
        Ok(view(&state))
    })
    .await
}

/// Delete a group (asked first in the UI); a running one is stopped first.
#[tauri::command]
#[specta::specta]
pub async fn group_delete(app: AppHandle, id: String) -> CmdResult<GroupsView> {
    changing(app, &[Data::Groups], move |app| {
        let state = app.state::<AppState>();
        let group = find(&cleaned(&state), &id)?;
        if state.runs.lock().unwrap().running.contains(&id) {
            run_stop(app, &id, &|line| tracing::info!("group {}: {line}", group.name), &|| false)?;
        }
        {
            let mut cfg = state.cfg.lock().unwrap();
            cfg.groups.retain(|g| g.id != id);
            cfg.save()?;
        }
        state.group_errors.lock().unwrap().remove(&id);
        tracing::info!("group {} deleted", group.name);
        Ok(view(&state))
    })
    .await
}

fn name_of(state: &AppState, m: &Member) -> String {
    let cfg = state.cfg.lock().unwrap();
    match m.kind {
        MemberKind::Server => server::runtime_of(&m.id).map(|rt| rt.name().to_string()),
        MemberKind::Site => cfg.server_sites.iter().find(|s| s.id == m.id).map(|s| s.domain.clone()),
        MemberKind::Project => cfg.sites.iter().find(|s| s.id == m.id).map(|s| s.name.clone()),
    }
    .unwrap_or_else(|| m.id.clone())
}

/// The group that started a member, by name (None: started by hand, or not running).
fn owner_name(state: &AppState, groups: &[Group], key: &groups::Key) -> Option<String> {
    let owner = state.runs.lock().unwrap().started.get(key).cloned()?;
    groups.iter().find(|g| g.id == owner).map(|g| g.name.clone())
}

/// A start refused because Essenv runs another server on the port: name that server's group.
fn with_port_owner(state: &AppState, groups: &[Group], e: anyhow::Error) -> anyhow::Error {
    let text = format!("{e:#}");
    let other = text.split_once("is used by ").and_then(|(_, rest)| rest.split_once(" (started by Essenv)")).map(|(id, _)| id.to_string());
    match other.and_then(|id| owner_name(state, groups, &(MemberKind::Server, id))) {
        Some(g) => anyhow::anyhow!("{text} (for group {g})"),
        None => e,
    }
}

/// Start one member for `group` (nothing when it runs already: shared). Returns what it did.
fn start_member(app: &AppHandle, group: &Group, groups: &[Group], m: &Member) -> anyhow::Result<String> {
    let state = app.state::<AppState>();
    match m.kind {
        MemberKind::Server => {
            let rt = server::runtime_of(&m.id).ok_or_else(|| anyhow::anyhow!("{} is not a server", m.id))?;
            // A start by hand under way: the group shares it once it is up.
            let status = state.servers.settled(&m.id);
            if status.state == ServerState::Running {
                let running = status.version.unwrap_or_default();
                let owner = owner_name(&state, groups, &m.key());
                if let Some(reason) = groups::version_conflict(rt.name(), &running, m.version.as_deref(), owner.as_deref()) {
                    anyhow::bail!(reason);
                }
                return Ok(format!("{} {running} is running already: shared", rt.name()));
            }
            let default = state.cfg.lock().unwrap().default_version(rt).cloned();
            let version = groups::version_to_start(rt, m.version.as_deref(), default.as_deref(), &runtime::installed_versions(rt))?;
            super::servers::start_version(app, rt, &version, false, m.version.is_some(), &|| Ok(())).map_err(|e| with_port_owner(&state, groups, e))?;
            state.runs.lock().unwrap().started.insert(m.key(), group.id.clone());
            Ok(format!("Started {} {version}", rt.name()))
        }
        MemberKind::Site => {
            let server = server_of_site(&state.cfg.lock().unwrap(), &m.id).ok_or_else(|| anyhow::anyhow!("no site {}", m.id))?;
            let name = server::runtime_of(&server).map_or(server.clone(), |rt| rt.name().to_string());
            if state.servers.running(&server).is_none() {
                anyhow::bail!("{name} is not running, so its site is not served");
            }
            Ok(format!("Served by {name}"))
        }
        MemberKind::Project => {
            let cfg = state.cfg.lock().unwrap();
            let site = cfg.sites.iter().find(|s| s.id == m.id).ok_or_else(|| anyhow::anyhow!("no project {}", m.id))?;
            let mut svc = state.svc.lock().unwrap();
            if svc.is_running(&site.id) {
                return Ok(format!("{} is running already: shared", site.name));
            }
            let failed = svc.start(site, &cfg)?;
            state.runs.lock().unwrap().started.insert(m.key(), group.id.clone());
            if !failed.is_empty() {
                anyhow::bail!("it runs without {}", failed.join("; "));
            }
            Ok(format!("Started {}", site.name))
        }
    }
}

/// Start every member of the group in order; the ones that fail are kept with their reason and the
/// rest go on. Returns the failures (`name: reason`).
fn run_start(app: &AppHandle, id: &str, log: &dyn Fn(String), cancelled: &dyn Fn() -> bool) -> anyhow::Result<Vec<String>> {
    let state = app.state::<AppState>();
    let all = cleaned(&state);
    let group = find(&all, id)?;
    // Running from now on: another group's Stop leaves what this one needs.
    state.runs.lock().unwrap().running.insert(group.id.clone());
    state.group_errors.lock().unwrap().remove(&group.id);
    let mut failed = Vec::new();
    for m in &group.members {
        if cancelled() {
            anyhow::bail!("Cancelled");
        }
        let name = name_of(&state, m);
        log(format!("Starting {name}..."));
        match start_member(app, &group, &all, m) {
            Ok(done) => log(done),
            Err(e) => {
                let reason = format!("{e:#}");
                log(format!("{name} did not start: {reason}"));
                tracing::warn!("group {}: {name} did not start: {reason}", group.name);
                state.group_errors.lock().unwrap().entry(group.id.clone()).or_default().insert(key_str(m), reason.clone());
                failed.push(format!("{name}: {reason}"));
            }
        }
    }
    Ok(failed)
}

/// Stop the group backwards: only what a group started and no other running group needs.
fn run_stop(app: &AppHandle, id: &str, log: &dyn Fn(String), cancelled: &dyn Fn() -> bool) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let all = cleaned(&state);
    let group = find(&all, id)?;
    let cfg = state.cfg.lock().unwrap().clone();
    let sos = |s: &str| server_of_site(&cfg, s);
    let list = groups::to_stop(&group, &all, &state.runs.lock().unwrap(), sos);
    let stopping: std::collections::BTreeSet<groups::Key> = list.iter().map(Member::key).collect();
    for m in group.members.iter().rev().filter(|m| m.kind != MemberKind::Site && settled_up(&state, &cfg, m) && !stopping.contains(&m.key())) {
        log(format!("{} stays: {}", name_of(&state, m), if state.runs.lock().unwrap().started.contains_key(&m.key()) { "another running group needs it" } else { "started by hand" }));
    }
    for m in &list {
        if cancelled() {
            anyhow::bail!("Cancelled");
        }
        let name = name_of(&state, m);
        if settled_up(&state, &cfg, m) {
            log(format!("Stopping {name}..."));
            match m.kind {
                MemberKind::Server => state.servers.stop(&m.id),
                MemberKind::Project => state.svc.lock().unwrap().stop(&m.id),
                MemberKind::Site => {}
            }
        }
        state.runs.lock().unwrap().forget(&m.key());
    }
    state.runs.lock().unwrap().running.remove(&group.id);
    state.group_errors.lock().unwrap().remove(&group.id);
    tracing::info!("group {} stopped", group.name);
    Ok(())
}

/// Start a group. Returns the task id; the task fails when a member did not start (the others
/// still started), naming them.
#[tauri::command(async)]
#[specta::specta]
pub fn group_start(app: AppHandle, state: State<AppState>, id: String) -> CmdResult<String> {
    let group = find(&state.cfg.lock().unwrap().groups, &id)?;
    if group.members.is_empty() {
        return Err(super::servers::validation(format!("The group {} is empty: add servers, sites or projects first", group.name)));
    }
    let handle = app.clone();
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Groups], move |ctx| {
        let failed = run_start(&handle, &id, &|line| (ctx.log)(line), &|| ctx.check().is_err())?;
        let _ = GroupFinished { group: group.name.clone(), stopped: false, background: false, failed: failed.clone() }.emit(&handle);
        let total = group.members.len();
        if !failed.is_empty() {
            anyhow::bail!("{} of {total} did not start: {}", failed.len(), failed.join("; "));
        }
        (ctx.log)(format!("{} is running ({total}).", group.name));
        Ok(())
    }))
}

/// Stop a group (what other running groups need, and what was started by hand, stays). Returns the
/// task id.
#[tauri::command(async)]
#[specta::specta]
pub fn group_stop(app: AppHandle, state: State<AppState>, id: String) -> CmdResult<String> {
    let group = find(&state.cfg.lock().unwrap().groups, &id)?;
    let handle = app.clone();
    Ok(state.tasks.spawn_cancellable(&app, &[Data::Groups], move |ctx| {
        run_stop(&handle, &id, &|line| (ctx.log)(line), &|| ctx.check().is_err())?;
        let _ = GroupFinished { group: group.name.clone(), stopped: true, background: false, failed: Vec::new() }.emit(&handle);
        (ctx.log)(format!("{} is stopped.", group.name));
        Ok(())
    }))
}

#[derive(Debug, Clone, Copy, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum MemberAction {
    Start,
    Stop,
    Restart,
}

/// A row's Start / Stop / Restart: like the server's own buttons, but with the version pinned in
/// the group (Restart switches a server running another version to it). An explicit Stop: the
/// member is stopped even if another group shares it.
#[tauri::command]
#[specta::specta]
pub async fn group_member_action(app: AppHandle, group: String, kind: MemberKind, id: String, action: MemberAction) -> CmdResult<()> {
    changing(app, &[Data::Groups], move |app| {
        let state = app.state::<AppState>();
        let all = cleaned(&state);
        let g = find(&all, &group)?;
        let Some(m) = g.members.iter().find(|m| m.kind == kind && m.id == id).cloned() else { anyhow::bail!("{id} is not in the group {}", g.name) };
        if m.kind == MemberKind::Site {
            anyhow::bail!("A site runs while its server runs: start or stop the server's row");
        }
        let key = key_str(&m);
        if matches!(action, MemberAction::Stop | MemberAction::Restart) {
            match m.kind {
                MemberKind::Server => state.servers.stop(&m.id),
                _ => state.svc.lock().unwrap().stop(&m.id),
            }
            state.runs.lock().unwrap().forget(&m.key());
        }
        if let Some(errors) = state.group_errors.lock().unwrap().get_mut(&g.id) {
            errors.remove(&key);
        }
        if matches!(action, MemberAction::Start | MemberAction::Restart) {
            if let Err(e) = start_member(app, &g, &all, &m) {
                state.group_errors.lock().unwrap().entry(g.id.clone()).or_default().insert(key, format!("{e:#}"));
                return Err(e);
            }
        }
        Ok(())
    })
    .await
}

/// A server or project started or stopped by hand (its page, the sidebar): no group stops it later.
pub fn forget(app: &AppHandle, kind: MemberKind, id: &str) {
    if let Some(state) = app.try_state::<AppState>() {
        state.runs.lock().unwrap().forget(&(kind, id.to_string()));
    }
}

/// At start-up: start the groups set to start with Essenv, in the background (not when
/// `ESSENV_NO_STARTUP` is set: the e2e window never starts the user's groups; with
/// `ESSENV_STARTUP_ONLY=<group id>` only that group, for the e2e's own test group).
pub fn start_with_essenv(app: &AppHandle) {
    if std::env::var_os("ESSENV_NO_STARTUP").is_some() {
        return;
    }
    let only = std::env::var("ESSENV_STARTUP_ONLY").ok();
    let ids: Vec<String> = app
        .state::<AppState>()
        .cfg
        .lock()
        .unwrap()
        .groups
        .iter()
        .filter(|g| g.with_essenv && !g.members.is_empty() && only.as_ref().is_none_or(|o| o == &g.id))
        .map(|g| g.id.clone())
        .collect();
    if !ids.is_empty() {
        tracing::info!("groups: starting with Essenv: {}", ids.join(", "));
        run_in_background(app, ids, Run::Start);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Run {
    Start,
    Stop,
}

/// One background run at a time (the start with Essenv, the tray).
static BACKGROUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Start or stop groups in a thread, one after another, with no task to show it: the tray's
/// tooltip and a toast (`GroupFinished.background`) tell how it went.
pub fn run_in_background(app: &AppHandle, ids: Vec<String>, run: Run) {
    use std::sync::atomic::Ordering;
    if BACKGROUND.swap(true, Ordering::SeqCst) {
        tracing::info!("groups: a background run is still going, {run:?} of {} ignored", ids.join(", "));
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut tips = Vec::new();
        for id in ids {
            let Ok(group) = find(&app.state::<AppState>().cfg.lock().unwrap().groups, &id) else { continue };
            crate::tray::set_tooltip(&app, &format!("Essenv: {} {}...", if run == Run::Start { "starting" } else { "stopping" }, group.name));
            let log = |line: String| tracing::info!("group {}: {line}", group.name);
            let failed = match run {
                Run::Start => run_start(&app, &id, &log, &|| false).unwrap_or_else(|e| vec![format!("{e:#}")]),
                Run::Stop => run_stop(&app, &id, &log, &|| false).err().map(|e| vec![format!("{e:#}")]).unwrap_or_default(),
            };
            let total = group.members.len();
            tips.push(match (run, failed.len()) {
                (Run::Start, 0) => format!("{} running", group.name),
                (Run::Start, n) => format!("{}: {n} of {total} did not start", group.name),
                (Run::Stop, 0) => format!("{} stopped", group.name),
                (Run::Stop, _) => format!("{}: stopping failed", group.name),
            });
            let _ = GroupFinished { group: group.name.clone(), stopped: run == Run::Stop, background: true, failed }.emit(&app);
        }
        let mut tip = format!("Essenv: {}", tips.join("; "));
        if tip.chars().count() > 120 {
            tip = tip.chars().take(117).collect::<String>() + "...";
        }
        crate::tray::set_tooltip(&app, &tip);
        BACKGROUND.store(false, Ordering::SeqCst);
    });
}

/// Whether Essenv starts with Windows (the per-user Run key).
#[tauri::command]
#[specta::specta]
pub fn autostart_status() -> crate::autostart::AutostartStatus {
    crate::autostart::status()
}

/// Start Essenv with Windows (hidden in the tray), or not.
#[tauri::command]
#[specta::specta]
pub fn autostart_set(app: AppHandle, on: bool) -> CmdResult<crate::autostart::AutostartStatus> {
    let result = crate::autostart::set(on);
    changed(&app, &[Data::Groups]);
    Ok(result?)
}
