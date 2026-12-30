//! Groups: named stacks of servers and projects (e.g. "Shop" = MariaDB + Nginx + a PHP 8.5 site)
//! that start and stop together, several at a time. A member two running groups share keeps
//! running until the last of them stops; one started by hand is never stopped by a group. The
//! decisions here are pure functions (tested without Tauri); `commands::groups` runs them.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::runtime::{self, Runtime};
use crate::servers::server;

/// At most this many groups, members per group and characters in a name (the WebView is untrusted).
pub const MAX_GROUPS: usize = 32;
pub const MAX_MEMBERS: usize = 64;
pub const MAX_NAME: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum MemberKind {
    /// A server (`nginx`, `mysql`, `rustfs`, ...): its id is the runtime's slug.
    Server,
    /// A site on a server (`config.server_sites`, e.g. shop.localhost on Nginx with PHP 8.5): it
    /// runs while its server runs, so it needs its server in the group.
    Site,
    /// A project from a runtime page (`config.sites`: Node, Python, ...): its id is the site's id.
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Member {
    pub kind: MemberKind,
    pub id: String,
    /// A server's pinned version; None: its default version (sites and projects: always None, they
    /// run the version set on the site / project).
    #[serde(default)]
    pub version: Option<String>,
}

impl Member {
    pub fn server(id: &str) -> Self {
        Member { kind: MemberKind::Server, id: id.to_string(), version: None }
    }
    pub fn key(&self) -> Key {
        (self.kind, self.id.clone())
    }
}

/// A member's identity, without its pinned version.
pub type Key = (MemberKind, String);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub members: Vec<Member>,
    /// Start the group when Essenv opens.
    #[serde(default)]
    pub with_essenv: bool,
}

/// Section 16's single Startup group (`config.startup`), read once into a group.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct Legacy {
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(default)]
    pub with_essenv: bool,
}

/// The old Startup group becomes a group named "Startup" when it had members. True: the config
/// changed (the old value goes either way).
pub fn migrate(groups: &mut Vec<Group>, old: Option<Legacy>) -> bool {
    let Some(old) = old else { return false };
    if !old.members.is_empty() {
        let id = new_id("Startup", groups);
        groups.push(Group { id, name: "Startup".into(), members: old.members, with_essenv: old.with_essenv });
    }
    true
}

/// An id for a new group from its name (`shop-api`), unique among `groups`.
pub fn new_id(name: &str, groups: &[Group]) -> String {
    let mut base: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    base = base.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if base.is_empty() {
        base = "group".into();
    }
    base.truncate(MAX_NAME);
    let taken = |id: &str| groups.iter().any(|g| g.id == id);
    if !taken(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|id| !taken(id)).unwrap()
}

/// A group's name: trimmed, 1 to `MAX_NAME` characters, no control characters, unique (case
/// ignored) among the other groups.
pub fn check_name(name: &str, id: Option<&str>, groups: &[Group]) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("A group needs a name");
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        bail!("A group's name has at most {MAX_NAME} characters (no line breaks)");
    }
    if groups.iter().any(|g| Some(g.id.as_str()) != id && g.name.to_lowercase() == name.to_lowercase()) {
        bail!("There is a group named {name} already");
    }
    Ok(name.to_string())
}

/// Servers in Essenv's WSL distributions: one install each, so no version to pin.
pub fn single_install(rt: Runtime) -> bool {
    server::get(rt).is_some_and(|s| s.wsl().is_some())
}

/// Start order by kind (decided): the servers others need (databases, cache, search engines, object
/// storage) first, then the web servers (they start their own php-cgi pools), then sites and
/// projects.
pub fn rank(kind: MemberKind, rt: Option<Runtime>) -> u8 {
    match (kind, rt) {
        (MemberKind::Site | MemberKind::Project, _) => 2,
        (MemberKind::Server, Some(rt)) if server::get(rt).is_some_and(|s| s.web().is_some()) => 1,
        (MemberKind::Server, _) => 0,
    }
}

/// The members in start order: by kind, and within a kind in the order the user gave (stable).
/// Stored like this, so the table shows the start order and Stop runs it backwards.
pub fn sorted(mut members: Vec<Member>, rt_of: impl Fn(&Member) -> Option<Runtime>) -> Vec<Member> {
    members.sort_by_key(|m| rank(m.kind, rt_of(m)));
    members
}

/// The members plus the server of each site that is not in the group yet (a site runs on it).
pub fn with_site_servers(mut members: Vec<Member>, server_of_site: impl Fn(&str) -> Option<String>) -> Vec<Member> {
    let sites: Vec<String> = members.iter().filter(|m| m.kind == MemberKind::Site).map(|m| m.id.clone()).collect();
    for site in sites {
        if let Some(server) = server_of_site(&site) {
            if !members.iter().any(|m| m.kind == MemberKind::Server && m.id == server) {
                members.push(Member::server(&server));
            }
        }
    }
    members
}

/// The members whose server is still installed / site or project still exists, and the ones dropped.
pub fn clean(members: &[Member], exists: impl Fn(&Member) -> bool) -> (Vec<Member>, Vec<Member>) {
    members.iter().cloned().partition(|m| exists(m))
}

/// The version a server starts with: the pinned one (it must be installed), else its default, else
/// the newest installed one (as the server page's Start).
pub fn version_to_start(rt: Runtime, pinned: Option<&str>, default: Option<&str>, installed: &[String]) -> Result<String> {
    if let Some(v) = pinned {
        if installed.iter().any(|i| i == v) {
            return Ok(v.to_string());
        }
        bail!("{} {v} is not installed (pinned in the group): pick another version on its row", rt.name());
    }
    if let Some(v) = default.filter(|d| installed.iter().any(|i| i == d)) {
        return Ok(v.to_string());
    }
    match installed.iter().max_by_key(|v| runtime::version_key(v)) {
        Some(v) => Ok(v.clone()),
        None => {
            let tab = if single_install(rt) { "Distribution" } else { "Versions" };
            bail!("{} is not installed: install it on the {tab} tab", rt.name())
        }
    }
}

/// What a member is to the checks: an installed server (its runtime), a site (its server's id), a
/// project; None when unknown.
#[derive(Debug, Clone, PartialEq)]
pub enum Known {
    Server(Runtime),
    Site(String),
    Project,
}

/// Checks a group's members from the UI: no duplicates, at most `MAX_MEMBERS`, every member known,
/// versions only for servers that can pin one and only installed ones, and every site's server in
/// the group (`with_site_servers` adds it before this).
pub fn check(members: &[Member], known: impl Fn(&Member) -> Option<Known>, installed: impl Fn(Runtime) -> Vec<String>) -> Result<()> {
    if members.len() > MAX_MEMBERS {
        bail!("A group holds at most {MAX_MEMBERS} members");
    }
    for (n, m) in members.iter().enumerate() {
        if members[..n].iter().any(|o| o.key() == m.key()) {
            bail!("{} is in the group twice", m.id);
        }
        let Some(what) = known(m) else {
            bail!("{} is not an installed server, a site or a project", m.id);
        };
        if let Known::Site(server) = &what {
            if !members.iter().any(|o| o.kind == MemberKind::Server && &o.id == server) {
                bail!("The site {} runs on {server}: add {server} to the group too", m.id);
            }
        }
        if let Some(v) = &m.version {
            match what {
                Known::Server(rt) if !single_install(rt) => {
                    if !installed(rt).contains(v) {
                        bail!("{} {v} is not installed", rt.name());
                    }
                }
                _ => bail!("{} has no version to pin", m.id),
            }
        }
    }
    Ok(())
}

/// For each member, the earlier member it shares a port with (index), if any.
pub fn clashes(ports: &[Vec<u16>]) -> Vec<Option<usize>> {
    ports.iter().enumerate().map(|(n, mine)| (0..n).find(|&o| ports[o].iter().any(|p| mine.contains(p)))).collect()
}

/// What Essenv remembers while it runs (in memory: servers and projects end with Essenv anyway):
/// the running groups (started, not stopped yet) and which group started each member.
#[derive(Debug, Default)]
pub struct Runs {
    pub running: BTreeSet<String>,
    pub started: HashMap<Key, String>,
}

impl Runs {
    /// A member started or stopped by hand (its own page, the sidebar, a group's row): no group
    /// started it any more, so no Stop group stops it.
    pub fn forget(&mut self, key: &Key) {
        self.started.remove(key);
    }
}

/// What a group needs running: its members, and the servers its sites run on.
pub fn needs(group: &Group, server_of_site: impl Fn(&str) -> Option<String>) -> BTreeSet<Key> {
    let mut keys: BTreeSet<Key> = group.members.iter().map(Member::key).collect();
    for m in group.members.iter().filter(|m| m.kind == MemberKind::Site) {
        if let Some(server) = server_of_site(&m.id) {
            keys.insert((MemberKind::Server, server));
        }
    }
    keys
}

/// The members Stop group stops, in stop order (backwards): the ones a group started (never one
/// started by hand), that no other running group needs. Sites have nothing of their own to stop
/// (they run while their server runs).
pub fn to_stop(group: &Group, groups: &[Group], runs: &Runs, server_of_site: impl Fn(&str) -> Option<String> + Copy) -> Vec<Member> {
    let needed_elsewhere: BTreeSet<Key> = groups
        .iter()
        .filter(|g| g.id != group.id && runs.running.contains(&g.id))
        .flat_map(|g| needs(g, server_of_site))
        .collect();
    group
        .members
        .iter()
        .rev()
        .filter(|m| m.kind != MemberKind::Site && runs.started.contains_key(&m.key()) && !needed_elsewhere.contains(&m.key()))
        .cloned()
        .collect()
}

/// The reason a group cannot use a server that runs in another version than it pins (decided:
/// refused). `owner`: the group that started it, None when started by hand.
pub fn version_conflict(name: &str, running: &str, pinned: Option<&str>, owner: Option<&str>) -> Option<String> {
    let pinned = pinned?;
    if running == pinned {
        return None;
    }
    let by = owner.map_or("started by hand".to_string(), |g| format!("for group {g}"));
    Some(format!("{name} {running} is running ({by}), this group pins {pinned}: pick the same version, or stop it first"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum GroupState {
    Running,
    /// Started, but a member is not running (did not start, or was stopped by hand).
    Partly,
    Stopped,
}

pub fn state_of(running: bool, up: usize, total: usize) -> GroupState {
    match (running, up == total) {
        (false, _) => GroupState::Stopped,
        (true, true) => GroupState::Running,
        (true, false) => GroupState::Partly,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(id: &str) -> Member {
        Member::server(id)
    }
    fn site(id: &str) -> Member {
        Member { kind: MemberKind::Site, id: id.into(), version: None }
    }
    fn project(id: &str) -> Member {
        Member { kind: MemberKind::Project, id: id.into(), version: None }
    }
    fn group(id: &str, members: Vec<Member>) -> Group {
        Group { id: id.into(), name: id.to_uppercase(), members, with_essenv: false }
    }
    fn rt_of(m: &Member) -> Option<Runtime> {
        (m.kind == MemberKind::Server).then(|| crate::servers::server::runtime_of(&m.id)).flatten()
    }
    fn server_of_site(site: &str) -> Option<String> {
        Some(if site.starts_with("apache-") { "apache" } else { "nginx" }.to_string())
    }

    #[test]
    fn start_order_is_by_kind_then_the_users_order() {
        let order = sorted(vec![project("app"), server("nginx"), site("shop"), server("mysql"), project("api"), server("redis"), server("apache")], rt_of);
        let ids: Vec<&str> = order.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["mysql", "redis", "nginx", "apache", "app", "shop", "api"]);
    }

    #[test]
    fn the_old_startup_group_becomes_a_group() {
        let mut groups = vec![group("startup", vec![])];
        let old = Legacy { members: vec![server("mysql"), project("app")], with_essenv: true };
        assert!(migrate(&mut groups, Some(old)));
        assert_eq!(groups[1].name, "Startup");
        assert_eq!(groups[1].id, "startup-2");
        assert_eq!(groups[1].members, [server("mysql"), project("app")]);
        assert!(groups[1].with_essenv);
        // An empty one makes nothing (the old value still goes); none at all changes nothing.
        let mut groups = Vec::new();
        assert!(migrate(&mut groups, Some(Legacy::default())));
        assert!(groups.is_empty());
        assert!(!migrate(&mut groups, None));
        // Configs from section 16 and older read.
        let cfg: crate::config::Config = serde_json::from_str(r#"{"default_php":null,"default_node":null,"sites":[],"startup":{"members":[{"kind":"server","id":"mysql","version":"8.4.3"}],"with_essenv":true}}"#).unwrap();
        assert_eq!(cfg.startup.as_ref().unwrap().members[0].version.as_deref(), Some("8.4.3"));
        assert!(cfg.groups.is_empty());
        let old: crate::config::Config = serde_json::from_str(r#"{"default_php":null,"default_node":null,"sites":[]}"#).unwrap();
        assert!(old.startup.is_none() && old.groups.is_empty());
    }

    #[test]
    fn ids_and_names() {
        let groups = vec![group("shop", vec![]), group("shop-2", vec![])];
        assert_eq!(new_id("API stack", &groups), "api-stack");
        assert_eq!(new_id("Shop!", &groups), "shop-3");
        assert_eq!(new_id("ÄÖ", &groups), "group");
        assert_eq!(check_name("  New one ", None, &groups).unwrap(), "New one");
        assert!(check_name("shop", None, &groups).unwrap_err().to_string().contains("already"));
        assert_eq!(check_name("SHOP", Some("shop"), &groups).unwrap(), "SHOP");
        assert!(check_name(" ", None, &groups).is_err());
        assert!(check_name("a\nb", None, &groups).is_err());
        assert!(check_name(&"x".repeat(MAX_NAME + 1), None, &groups).is_err());
    }

    #[test]
    fn a_site_brings_its_server() {
        let members = with_site_servers(vec![site("shop"), site("apache-blog"), server("mysql")], server_of_site);
        let ids: Vec<&str> = members.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["shop", "apache-blog", "mysql", "nginx", "apache"]);
        // Already there (pinned): kept as it is, not added twice.
        let pinned = Member { version: Some("1.27.0".into()), ..server("nginx") };
        let members = with_site_servers(vec![site("shop"), pinned.clone()], server_of_site);
        assert_eq!(members, [site("shop"), pinned]);
    }

    #[test]
    fn gone_members_are_dropped() {
        let (kept, dropped) = clean(&[server("mysql"), project("gone"), server("nginx")], |m| m.id != "gone");
        assert_eq!(kept.len(), 2);
        assert_eq!(dropped, [project("gone")]);
    }

    #[test]
    fn the_version_a_server_starts_with() {
        let installed = vec!["8.0.40".to_string(), "8.4.3".to_string(), "9.1.0".to_string()];
        assert_eq!(version_to_start(Runtime::MySQL, Some("8.0.40"), Some("8.4.3"), &installed).unwrap(), "8.0.40");
        assert_eq!(version_to_start(Runtime::MySQL, None, Some("8.4.3"), &installed).unwrap(), "8.4.3");
        // A default that was uninstalled: the newest.
        assert_eq!(version_to_start(Runtime::MySQL, None, Some("5.7.1"), &installed).unwrap(), "9.1.0");
        let err = version_to_start(Runtime::MySQL, Some("8.0.1"), Some("8.4.3"), &installed).unwrap_err().to_string();
        assert!(err.contains("MySQL 8.0.1 is not installed (pinned in the group)"), "{err}");
        assert!(version_to_start(Runtime::Redis, None, None, &[]).unwrap_err().to_string().contains("Distribution tab"));
    }

    #[test]
    fn members_from_the_ui_are_checked() {
        let known = |m: &Member| match m.id.as_str() {
            "mysql" => Some(Known::Server(Runtime::MySQL)),
            "redis" => Some(Known::Server(Runtime::Redis)),
            "nginx" => Some(Known::Server(Runtime::Nginx)),
            "shop" => Some(Known::Site("nginx".into())),
            "app" => Some(Known::Project),
            _ => None,
        };
        let installed = |_: Runtime| vec!["8.4.3".to_string()];
        assert!(check(&[server("mysql"), project("app"), site("shop"), server("nginx")], known, installed).is_ok());
        assert!(check(&[Member { version: Some("8.4.3".into()), ..server("mysql") }], known, installed).is_ok());
        for (bad, reason) in [
            (vec![server("mysql"), server("mysql")], "twice"),
            (vec![server("nope")], "not an installed server"),
            (vec![site("shop")], "add nginx to the group"),
            (vec![Member { version: Some("5.0".into()), ..server("mysql") }], "not installed"),
            (vec![Member { version: Some("8.4.3".into()), ..server("redis") }], "no version to pin"),
            (vec![Member { version: Some("1".into()), ..project("app") }], "no version to pin"),
            (vec![Member { version: Some("1".into()), ..site("shop") }, server("nginx")], "no version to pin"),
        ] {
            let err = check(&bad, known, installed).unwrap_err().to_string();
            assert!(err.contains(reason), "{err}");
        }
        let many: Vec<Member> = (0..=MAX_MEMBERS).map(|n| project(&format!("p{n}"))).collect();
        assert!(check(&many, |_| Some(Known::Project), installed).is_err());
    }

    #[test]
    fn port_clashes_name_the_earlier_member() {
        assert_eq!(clashes(&[vec![3306], vec![9000, 9001], vec![3306], vec![9001], vec![]]), [None, None, Some(0), Some(1), None]);
    }

    /// The plan's example: Shop = MariaDB + Nginx + a PHP site + a worker project, API = PostgreSQL +
    /// Nginx + an app project.
    #[test]
    fn stop_leaves_what_another_running_group_needs() {
        let shop = group("shop", vec![server("mariadb"), server("nginx"), site("shop-site"), project("worker")]);
        let api = group("api", vec![server("postgresql"), server("nginx"), project("api-app")]);
        let groups = vec![shop.clone(), api.clone()];
        let mut runs = Runs::default();
        runs.running.extend(["shop".to_string(), "api".to_string()]);
        for (key, by) in [("mariadb", "shop"), ("nginx", "shop"), ("postgresql", "api")] {
            runs.started.insert((MemberKind::Server, key.into()), by.into());
        }
        runs.started.insert((MemberKind::Project, "worker".into()), "shop".into());
        runs.started.insert((MemberKind::Project, "api-app".into()), "api".into());
        let ids = |ms: Vec<Member>| ms.into_iter().map(|m| m.id).collect::<Vec<_>>();
        // Stop Shop: Nginx stays (API needs it), backwards, the site has nothing to stop.
        assert_eq!(ids(to_stop(&shop, &groups, &runs, server_of_site)), ["worker", "mariadb"]);
        // Then Stop API: Nginx too, though Shop started it.
        runs.running.remove("shop");
        assert_eq!(ids(to_stop(&api, &groups, &runs, server_of_site)), ["api-app", "nginx", "postgresql"]);
        // A member started by hand (not in `started`) is never stopped.
        runs.forget(&(MemberKind::Server, "postgresql".into()));
        assert_eq!(ids(to_stop(&api, &groups, &runs, server_of_site)), ["api-app", "nginx"]);
        // A running group that needs Nginx only through its site keeps it too.
        let blog = group("blog", vec![site("blog-site")]);
        let groups = vec![shop.clone(), api.clone(), blog];
        runs.running.insert("blog".into());
        assert_eq!(ids(to_stop(&api, &groups, &runs, server_of_site)), ["api-app"]);
    }

    #[test]
    fn a_server_in_another_version_is_refused() {
        assert_eq!(version_conflict("Nginx", "1.27.0", None, Some("Shop")), None);
        assert_eq!(version_conflict("Nginx", "1.27.0", Some("1.27.0"), Some("Shop")), None);
        let err = version_conflict("Nginx", "1.27.0", Some("1.29.0"), Some("Shop")).unwrap();
        assert!(err.starts_with("Nginx 1.27.0 is running (for group Shop), this group pins 1.29.0"), "{err}");
        assert!(version_conflict("Nginx", "1.27.0", Some("1.29.0"), None).unwrap().contains("(started by hand)"));
    }

    #[test]
    fn group_state() {
        assert_eq!(state_of(false, 3, 3), GroupState::Stopped);
        assert_eq!(state_of(true, 3, 3), GroupState::Running);
        assert_eq!(state_of(true, 2, 3), GroupState::Partly);
    }
}
