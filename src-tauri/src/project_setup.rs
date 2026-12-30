//! Between a project's `essenv.json` (`project_file.rs`) and Essenv's config: what the file of a project
//! says, and what the config becomes when a project is set up from its file. No I/O except checks that a folder
//! exists: what is installed and what can be downloaded is passed in.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use specta::Type;

use crate::config::{Config, Process, ServerSite, Site};
use crate::groups::{self, Group, Member, MemberKind};
use crate::project_file::{self as pf, FileSite, ProjectFile, SitePhp};
use crate::runtime::{RemoteVersion, Runtime};
use crate::servers::server;

/// The parts of a folder's path, to compare it as Windows does.
fn parts(path: &str) -> Vec<String> {
    path.replace('\\', "/").split('/').filter(|p| !p.is_empty() && *p != ".").map(str::to_string).collect()
}

/// `path` as seen from `folder`, with `/` (empty: the folder itself); None when it is somewhere else.
pub fn relative(folder: &str, path: &str) -> Option<String> {
    let (folder, path) = (parts(folder), parts(path));
    let within = path.len() >= folder.len() && folder.iter().zip(&path).all(|(a, b)| a.to_lowercase() == b.to_lowercase());
    within.then(|| path[folder.len()..].join("/"))
}

/// The group a project belongs to: of several, the one with its name, else the first.
pub fn group_of<'a>(cfg: &'a Config, project: &Site) -> Option<&'a Group> {
    let of = |g: &&Group| g.members.iter().any(|m| m.kind == MemberKind::Project && m.id == project.id);
    let named = |g: &&Group| g.name.to_lowercase() == project.name.trim().to_lowercase();
    cfg.groups.iter().filter(of).find(named).or_else(|| cfg.groups.iter().find(of))
}

/// The web server's site that serves the project's folder or one in it: of several, the one in its group.
pub fn site_of<'a>(cfg: &'a Config, project: &Site) -> Option<&'a ServerSite> {
    let group = group_of(cfg, project);
    let in_group = |s: &&ServerSite| group.is_some_and(|g| g.members.iter().any(|m| m.kind == MemberKind::Site && m.id == s.id));
    let here = |s: &&ServerSite| relative(&project.root, &s.root).is_some();
    cfg.server_sites.iter().filter(here).find(in_group).or_else(|| cfg.server_sites.iter().find(here))
}

/// What the file of this project says as it is set up now. `old`: the file there is, for what this PC
/// cannot know (a server that is not installed here).
pub fn of_project(cfg: &Config, project: &Site, old: Option<&ProjectFile>, installed: &dyn Fn(Runtime) -> bool) -> ProjectFile {
    let version = cfg.resolve_version(project);
    let site = site_of(cfg, project).and_then(|s| {
        let server = server::runtime_of(&s.server)?;
        let is_php = project.runtime == Runtime::Php;
        Some(FileSite {
            server,
            domain: s.domain.clone(),
            root: relative(&project.root, &s.root)?,
            php: match &s.php {
                Some(_) if is_php && server.own_php() => SitePhp::Project,
                // Any number: these servers have only their own PHP.
                Some(_) if server.own_php() => SitePhp::Version("8".into()),
                Some(v) if is_php && Some(v) == version.as_ref() => SitePhp::Project,
                Some(v) => SitePhp::Version(v.clone()),
                None if is_php => SitePhp::None,
                None => SitePhp::Project,
            },
            port: Some(s.port).filter(|p| *p != 80),
            hosts: s.hosts_entry && pf::local_domain(&s.domain),
            worker: s.worker.as_ref().map(|w| w.replace('\\', "/")),
        })
    });
    let mut servers: Vec<(Runtime, Option<String>)> = group_of(cfg, project)
        .into_iter()
        .flat_map(|g| &g.members)
        .filter(|m| m.kind == MemberKind::Server)
        .filter_map(|m| Some((server::runtime_of(&m.id)?, m.version.clone())))
        // The site names its server already.
        .filter(|(rt, v)| v.is_some() || site.as_ref().is_none_or(|s| s.server != *rt))
        .collect();
    for (rt, v) in old.into_iter().flat_map(|o| &o.servers) {
        if !installed(*rt) && !servers.iter().any(|(r, _)| r == rt) {
            servers.push((*rt, v.clone()));
        }
    }
    ProjectFile {
        name: project.name.trim().to_string(),
        runtime: project.runtime,
        version: project.version.clone(),
        port: Some(project.port),
        command: project.entry.trim().to_string(),
        processes: project
            .processes
            .iter()
            .map(|p| {
                let runtime = p.runtime.filter(|rt| *rt != project.runtime);
                Process { runtime, version: runtime.and(p.version.clone()), command: p.command.trim().to_string(), ..p.clone() }
            })
            .collect(),
        servers,
        site,
    }
}

/// Whether a command names a folder of this PC: it would not work on another one.
pub fn full_path(command: &str) -> bool {
    let c: Vec<char> = command.chars().collect();
    let drive = c.windows(3).enumerate().any(|(n, w)| w[0].is_ascii_alphabetic() && w[1] == ':' && matches!(w[2], '\\' | '/') && (n == 0 || !c[n - 1].is_ascii_alphanumeric()));
    drive || command.contains("\\\\")
}

// ------------------------------------------------------------------ what a file needs

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum NeedState {
    Installed,
    /// Downloaded when the user confirms.
    Download,
    /// Installed only from its own page (Rust's toolchains, the servers in WSL).
    Page,
    /// Neither installed nor in the list of versions.
    Missing,
}

/// A language or server of the file and the version this PC uses for it.
#[derive(Debug, Clone, Serialize, Type)]
pub struct Need {
    pub runtime: Runtime,
    /// As the file says it; None: the default version.
    pub wanted: Option<String>,
    pub version: Option<String>,
    pub state: NeedState,
    /// The download in bytes, when its server says so.
    pub size: Option<f64>,
    #[serde(skip)]
    pub remote: Option<RemoteVersion>,
}

/// Every language and server of a file, each version once.
fn wanted(file: &ProjectFile) -> Vec<(Runtime, Option<String>)> {
    let mut list = vec![(file.runtime, file.version.clone())];
    list.extend(file.processes.iter().filter_map(|p| Some((p.runtime.filter(|rt| *rt != file.runtime)?, p.version.clone()))));
    // They run on the default JDK.
    if list.iter().any(|(rt, _)| matches!(rt, Runtime::Kotlin | Runtime::Gradle)) && !list.iter().any(|(rt, _)| *rt == Runtime::Java) {
        list.push((Runtime::Java, None));
    }
    if let Some(site) = &file.site {
        if let (SitePhp::Version(v), false) = (&site.php, site.server.own_php()) {
            list.push((Runtime::Php, Some(v.clone())));
        }
        if !file.servers.iter().any(|(rt, _)| *rt == site.server) {
            list.push((site.server, None));
        }
    }
    list.extend(file.servers.iter().cloned());
    let mut seen = HashSet::new();
    list.retain(|need| seen.insert(need.clone()));
    list
}

/// The installed version that `wanted` means: the newest one that fits, or the default one.
pub fn installed_for(cfg: &Config, rt: Runtime, wanted: Option<&str>, installed: &[String]) -> Option<String> {
    if groups::single_install(rt) {
        return installed.first().cloned();
    }
    let default = cfg.default_version(rt).filter(|d| wanted.is_none() && installed.contains(d));
    default.or_else(|| pf::newest(wanted, installed)).cloned()
}

/// What the file needs and where it comes from. `remote` is asked only for what is not installed.
pub fn needs(
    cfg: &Config,
    file: &ProjectFile,
    installed: &dyn Fn(Runtime) -> Vec<String>,
    remote: &dyn Fn(Runtime) -> Result<Vec<RemoteVersion>>,
) -> Result<Vec<Need>> {
    let mut out = Vec::new();
    for (rt, wanted) in wanted(file) {
        let version = installed_for(cfg, rt, wanted.as_deref(), &installed(rt));
        let mut need = Need { runtime: rt, wanted, version, state: NeedState::Installed, size: None, remote: None };
        if need.version.is_none() {
            need.state = NeedState::Page;
            if !groups::single_install(rt) && rt != Runtime::Rust {
                let list = remote(rt).with_context(|| format!("reading the versions of {}", rt.name()))?;
                let names: Vec<String> = list.iter().map(|r| r.version.clone()).collect();
                need.version = pf::newest(need.wanted.as_deref(), &names).cloned();
                need.remote = list.into_iter().find(|r| Some(&r.version) == need.version.as_ref());
                need.state = if need.remote.is_some() { NeedState::Download } else { NeedState::Missing };
            }
        }
        out.push(need);
    }
    Ok(out)
}

/// Why the project cannot be set up with these; a server that is missing is only left out.
pub fn problem(needs: &[Need]) -> Option<String> {
    needs.iter().find_map(|n| {
        let (name, wanted) = (n.runtime.name(), n.wanted.as_deref().unwrap_or("(any version)"));
        match n.state {
            NeedState::Missing => Some(format!("There is no {name} {wanted} to download: change the version in {}", pf::NAME)),
            NeedState::Page if !n.runtime.is_server() => Some(format!("Install {name} {wanted} on the {name} page first")),
            _ => None,
        }
    })
}

/// The version to use for a need: the installed one, or the one that will be downloaded.
pub fn chosen(needs: &[Need], rt: Runtime, wanted: Option<&str>) -> Option<String> {
    needs.iter().find(|n| n.runtime == rt && n.wanted.as_deref() == wanted && matches!(n.state, NeedState::Installed | NeedState::Download))?.version.clone()
}

// ------------------------------------------------------------------ what the config becomes

/// The config with the project set up as its file says.
#[derive(Debug)]
pub struct Next {
    pub cfg: Config,
    pub project: Site,
    /// The project was there already.
    pub known: bool,
    pub group: Option<String>,
    /// Servers of the file that are not installed: not in the group (yet).
    pub left_out: Vec<Runtime>,
    /// The web servers whose sites changed.
    pub web: Vec<Runtime>,
    pub notes: Vec<String>,
}

/// The project in this folder. Of several, the one set up from the file before, else the one with
/// its name, else the first.
pub fn project_in<'a>(cfg: &'a Config, folder: &str, name: &str) -> Option<&'a Site> {
    let here: Vec<&Site> = cfg.sites.iter().filter(|s| relative(folder, &s.root).as_deref() == Some("")).collect();
    let by = |test: &dyn Fn(&Site) -> bool| here.iter().find(|s| test(s)).copied();
    by(&|s| cfg.seen_files.contains_key(&s.id)).or_else(|| by(&|s| s.name.trim().to_lowercase() == name.to_lowercase())).or(here.first().copied())
}

/// The folder of the site: also a link in the project may not lead out of it.
fn site_folder(folder: &str, root: &str) -> Result<String> {
    if root.is_empty() {
        return Ok(folder.to_string());
    }
    let path = Path::new(folder).join(root.replace('/', "\\"));
    let real = path.canonicalize().ok().filter(|p| p.is_dir()).with_context(|| format!("The site's folder {root} does not exist yet: build the project first, or change it in {}", pf::NAME))?;
    if !real.starts_with(Path::new(folder).canonicalize()?) {
        bail!("The site's folder {root} is a link that leads out of the project");
    }
    Ok(path.to_string_lossy().into_owned())
}

/// A name no other group has: `Shop`, `Shop 2`.
fn free_group_name(name: &str, groups: &[Group]) -> String {
    let base: String = name.chars().take(groups::MAX_NAME - 4).collect::<String>().trim().to_string();
    (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") }).find(|n| groups::check_name(n, None, groups).is_ok()).unwrap_or(base)
}

/// What `next` asks about this PC.
pub struct Pc<'a> {
    /// The version of a language or server that will be used for what the file wants (None: it is not there).
    pub has: &'a dyn Fn(Runtime, Option<&str>) -> Option<String>,
    /// Whether exactly this version is installed.
    pub installed: &'a dyn Fn(Runtime, &str) -> bool,
    /// The port a web server listens on.
    pub web_port: &'a dyn Fn(Runtime) -> u16,
}

/// Set the project in `folder` up as `file` says.
pub fn next(cfg: &Config, folder: &str, file: &ProjectFile, pc: &Pc) -> Result<Next> {
    let Pc { has, web_port, .. } = pc;
    let old = project_in(cfg, folder, &file.name).cloned();
    // Folders stay as they are written: `c:/shop` is `C:\Shop`.
    let folder = old.as_ref().map_or(folder, |o| &o.root);
    let old_site = old.as_ref().and_then(|o| site_of(cfg, o)).cloned();
    let old_group = old.as_ref().and_then(|o| group_of(cfg, o)).cloned();
    let mut next = cfg.clone();
    let mut notes = Vec::new();
    let mut left_out: Vec<Runtime> = Vec::new();

    // A version as it is stored: the one it has while that fits, None for the default one.
    let pin = |rt: Runtime, wanted: Option<&str>, now: Option<&String>| -> Result<Option<String>> {
        match wanted {
            Some(w) => {
                if let Some(now) = now.filter(|n| pf::is_version(w, n) && (pc.installed)(rt, n)) {
                    return Ok(Some(now.clone()));
                }
                has(rt, Some(w)).map(Some).with_context(|| format!("{} {w} is not installed", rt.name()))
            }
            // Rust: rustup's choice.
            None if rt == Runtime::Rust => Ok(None),
            // Without a default one, the version is named: nothing else would pick it.
            None => Ok(has(rt, None).filter(|v| cfg.default_version(rt) != Some(v))),
        }
    };

    let blank = cfg.new_site();
    let mut used: HashSet<u16> = cfg.sites.iter().filter(|s| old.as_ref().is_none_or(|o| o.id != s.id)).flat_map(Site::ports).collect();
    // Another project may have the port on this PC: the one it got the last time, else the next free one.
    let mut port = |what: &str, wanted: u16, now: Option<u16>| -> u16 {
        let port = if !used.contains(&wanted) {
            wanted
        } else {
            let other = now.filter(|p| !used.contains(p)).or_else(|| (wanted..=u16::MAX).find(|p| !used.contains(p))).unwrap_or(wanted);
            notes.push(format!("Another project uses port {wanted}: {what} gets {other} on this PC"));
            other
        };
        used.insert(port);
        port
    };
    let mut project = old.clone().unwrap_or(Site { root: folder.to_string(), ..blank });
    project.name = file.name.clone();
    project.port = port("the project", file.port.unwrap_or(project.port), Some(project.port));
    project.version = pin(file.runtime, file.version.as_deref(), old.as_ref().filter(|o| o.runtime == file.runtime).and_then(|o| o.version.as_ref()))?;
    project.runtime = file.runtime;
    project.entry = file.command.clone();
    project.processes = file
        .processes
        .iter()
        .map(|p| {
            let now = old.as_ref().and_then(|o| o.processes.iter().find(|q| q.name == p.name));
            let runtime = p.runtime.filter(|rt| *rt != file.runtime);
            let version = match runtime {
                Some(rt) => pin(rt, p.version.as_deref(), now.filter(|q| q.runtime == Some(rt)).and_then(|q| q.version.as_ref()))?,
                None => None,
            };
            Ok(Process { runtime, version, port: p.port.map(|wanted| port(&p.name, wanted, now.and_then(|q| q.port))), ..p.clone() })
        })
        .collect::<Result<_>>()?;
    next.validate(&project).map_err(anyhow::Error::msg)?;
    match next.sites.iter_mut().find(|s| s.id == project.id) {
        Some(s) => *s = project.clone(),
        None => next.sites.push(project.clone()),
    }

    let mut web = Vec::new();
    let mut site_id = None;
    if let Some(s) = file.site.as_ref().filter(|s| has(s.server, None).is_some() || file.servers.iter().any(|(rt, v)| *rt == s.server && has(*rt, v.as_deref()).is_some())) {
        let now = old_site.as_ref();
        let php = |wanted: Option<&str>| pin(Runtime::Php, wanted, now.and_then(|n| n.php.as_ref())).map(|v| v.or_else(|| has(Runtime::Php, wanted)));
        let php = match &s.php {
            SitePhp::None => None,
            SitePhp::Project if file.runtime != Runtime::Php => None,
            _ if s.server.own_php() => Some(crate::servers::frankenphp::BUNDLED.to_string()),
            SitePhp::Version(v) => php(Some(v))?,
            SitePhp::Project => php(file.version.as_deref())?,
        };
        let root = site_folder(folder, &s.root)?;
        let same_root = now.map(|n| &n.root).filter(|r| parts(r).join("/").to_lowercase() == parts(&root).join("/").to_lowercase());
        let site = ServerSite {
            id: now.map_or_else(|| format!("{}-site", project.id), |n| n.id.clone()),
            server: s.server.slug().into(),
            domain: s.domain.clone(),
            root: same_root.cloned().unwrap_or(root),
            php,
            port: s.port.or(now.filter(|n| n.server == s.server.slug()).map(|n| n.port)).unwrap_or_else(|| web_port(s.server)),
            hosts_entry: s.hosts,
            worker: s.worker.clone(),
        };
        next.validate_server_site(&site).map_err(anyhow::Error::msg)?;
        if now != Some(&site) {
            web.extend(now.and_then(|n| server::runtime_of(&n.server)).filter(|rt| *rt != s.server));
            web.push(s.server);
        }
        site_id = Some(site.id.clone());
        match next.server_sites.iter_mut().find(|x| x.id == site.id) {
            Some(x) => *x = site,
            None => next.server_sites.push(site),
        }
    }

    // The servers, the site and the project as one group. Nothing is taken out of the group there is.
    let mut servers = file.servers.clone();
    if let Some(s) = file.site.as_ref().filter(|s| !servers.iter().any(|(rt, _)| *rt == s.server)) {
        servers.push((s.server, None));
    }
    let mut group_name = None;
    if !servers.is_empty() {
        let new = old_group.is_none();
        let mut group = old_group.unwrap_or_else(|| {
            let name = free_group_name(&file.name, &cfg.groups);
            Group { id: groups::new_id(&name, &cfg.groups), name, members: Vec::new(), with_essenv: false }
        });
        for (rt, wanted) in &servers {
            if has(*rt, wanted.as_deref()).is_none() {
                left_out.push(*rt);
                continue;
            }
            let at = group.members.iter().position(|m| m.kind == MemberKind::Server && m.id == rt.slug());
            let now = at.and_then(|n| group.members[n].version.clone());
            let named = file.servers.iter().any(|(r, _)| r == rt);
            let version = match wanted {
                Some(_) if !groups::single_install(*rt) => pin(*rt, wanted.as_deref(), now.as_ref())?,
                // Only there for its site: as the user has it.
                None if !named => now,
                _ => None,
            };
            let member = Member { version, ..Member::server(rt.slug()) };
            match at {
                Some(n) => group.members[n] = member,
                None => group.members.push(member),
            }
        }
        for (kind, id) in site_id.iter().map(|id| (MemberKind::Site, id)).chain([(MemberKind::Project, &project.id)]) {
            if !group.members.iter().any(|m| m.kind == kind && m.id == *id) {
                group.members.push(Member { kind, id: id.clone(), version: None });
            }
        }
        group.members = groups::sorted(group.members, |m| if m.kind == MemberKind::Server { server::runtime_of(&m.id) } else { None });
        if group.members.len() > groups::MAX_MEMBERS || (new && cfg.groups.len() >= groups::MAX_GROUPS) {
            bail!("There are at most {} groups with {} members each", groups::MAX_GROUPS, groups::MAX_MEMBERS);
        }
        group_name = Some(group.name.clone());
        match next.groups.iter_mut().find(|g| g.id == group.id) {
            Some(g) => *g = group,
            None => next.groups.push(group),
        }
    }
    for rt in &left_out {
        notes.push(format!("{} is not installed here: install it on its page, then open the project's {} again to add it", rt.name(), pf::NAME));
    }
    Ok(Next { cfg: next, project, known: old.is_some(), group: group_name, left_out, web, notes })
}

/// What setting the project up again would change (nothing for a new one).
pub fn changes(cfg: &Config, next: &Next) -> Vec<pf::Change> {
    let Some(old) = cfg.sites.iter().find(|s| s.id == next.project.id) else { return Vec::new() };
    let file = |cfg: &Config, project: &Site| of_project(cfg, project, None, &|_| true);
    pf::changes(&file(cfg, old), &file(&next.cfg, &next.project))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(root: &str) -> Site {
        Site {
            id: "p".into(),
            name: "Shop".into(),
            domain: String::new(),
            root: root.into(),
            runtime: Runtime::Php,
            version: Some("8.5.1".into()),
            port: 8000,
            entry: String::new(),
            hosts_entry: false,
            processes: vec![
                Process { name: "queue".into(), command: "php artisan queue:work".into(), restart: true, ..Default::default() },
                Process { name: "vite".into(), command: "npm run dev".into(), runtime: Some(Runtime::Node), version: Some("26.13.1".into()), ..Default::default() },
            ],
        }
    }

    fn web(id: &str, domain: &str, root: &str) -> ServerSite {
        ServerSite { id: id.into(), server: "nginx".into(), domain: domain.into(), root: root.into(), php: Some("8.5.1".into()), port: 80, hosts_entry: false, worker: None }
    }

    fn member(kind: MemberKind, id: &str, version: Option<&str>) -> Member {
        Member { kind, id: id.into(), version: version.map(Into::into) }
    }

    /// The project of the plan's example, set up.
    fn shop(root: &str) -> Config {
        let group = Group {
            id: "shop".into(),
            name: "Shop".into(),
            members: vec![
                member(MemberKind::Server, "mariadb", Some("12.1.2")),
                member(MemberKind::Server, "nginx", None),
                member(MemberKind::Site, "s", None),
                member(MemberKind::Project, "p", None),
            ],
            with_essenv: false,
        };
        let public = format!("{root}\\public");
        Config { default_php: Some("8.4.2".into()), sites: vec![project(root)], server_sites: vec![web("other", "x.localhost", "C:\\x"), web("s", "shop.localhost", &public)], groups: vec![group], ..Default::default() }
    }

    #[test]
    fn a_folder_seen_from_another_one() {
        for (folder, path, is) in [
            ("C:\\code\\Shop", "c:/Code/shop/Public/", Some("Public")),
            ("C:\\code\\shop\\", "C:\\code\\shop", Some("")),
            ("C:\\code\\shop", "C:\\code\\shop\\web\\dist", Some("web/dist")),
            ("C:\\code\\shop", "C:\\code\\shop2", None),
            ("C:\\code\\shop", "C:\\code", None),
            ("C:\\code\\shop", "D:\\code\\shop", None),
        ] {
            assert_eq!(relative(folder, path).as_deref(), is, "{path} from {folder}");
        }
    }

    #[test]
    fn a_command_with_a_folder_of_this_pc() {
        for (command, full) in [("C:\\tools\\x.exe run", true), ("node \"D:/a b/x.js\"", true), ("type \\\\server\\share", true), ("npm run dev", false), ("php artisan serve --host=a:1", false), ("npm run build:css/all", false)] {
            assert_eq!(full_path(command), full, "{command}");
        }
    }

    #[test]
    fn the_file_of_a_project_has_its_processes_site_and_the_servers_of_its_group() {
        let cfg = shop("C:\\code\\shop");
        let all = |_: Runtime| true;
        let file = of_project(&cfg, &cfg.sites[0], None, &all);
        let expected = r#"{
  "essenv": 1,
  "name": "Shop",
  "runtime": "php",
  "version": "8.5",
  "port": 8000,
  "processes": [
    { "name": "queue", "command": "php artisan queue:work", "restart": true },
    { "name": "vite", "command": "npm run dev", "runtime": "node", "version": "26" }
  ],
  "servers": { "mariadb": "12.1" },
  "site": { "server": "nginx", "domain": "shop.localhost", "root": "public" }
}
"#;
        assert_eq!(pf::write(&file, None), expected);
        // The file asks for Redis too: not installed here, so this PC does not take it out.
        let old = pf::parse(&expected.replace("\"mariadb\": \"12.1\"", "\"mariadb\": \"12\", \"redis\": null, \"mongodb\": null")).unwrap();
        let file = of_project(&cfg, &cfg.sites[0], Some(&old.file), &|rt| rt != Runtime::Redis);
        assert_eq!(pf::write(&file, Some(&old)), expected.replace("\"mariadb\": \"12.1\"", "\"mariadb\": \"12\", \"redis\": null"));
    }

    #[test]
    fn the_sites_php_in_the_file() {
        let mut cfg = shop("C:\\code\\shop");
        let mut php = |server: &str, php: Option<&str>, runtime: Runtime| {
            cfg.server_sites[1].server = server.into();
            cfg.server_sites[1].php = php.map(Into::into);
            cfg.sites[0].runtime = runtime;
            of_project(&cfg, &cfg.sites[0], None, &|_| true).site.unwrap().php
        };
        assert_eq!(php("nginx", Some("8.5.1"), Runtime::Php), SitePhp::Project);
        assert_eq!(php("nginx", Some("8.4.2"), Runtime::Php), SitePhp::Version("8.4.2".into()));
        assert_eq!(php("nginx", None, Runtime::Php), SitePhp::None);
        assert_eq!(php("nginx", None, Runtime::Node), SitePhp::Project);
        assert_eq!(php("frankenphp", Some("bundled"), Runtime::Php), SitePhp::Project);
        assert_eq!(php("frankenphp", Some("bundled"), Runtime::Node), SitePhp::Version("8".into()));
    }

    #[test]
    fn of_several_groups_and_sites_the_ones_that_belong_together() {
        let mut cfg = shop("C:\\code\\shop");
        let all = Group { id: "all".into(), name: "All".into(), members: vec![member(MemberKind::Server, "redis", None), member(MemberKind::Project, "p", None)], with_essenv: false };
        cfg.groups.insert(0, all);
        cfg.server_sites.insert(0, web("docs", "docs.localhost", "C:\\code\\shop\\docs"));
        assert_eq!(group_of(&cfg, &cfg.sites[0]).unwrap().id, "shop");
        assert_eq!(site_of(&cfg, &cfg.sites[0]).unwrap().id, "s");
        cfg.groups.pop();
        assert_eq!(group_of(&cfg, &cfg.sites[0]).unwrap().id, "all");
        assert_eq!(site_of(&cfg, &cfg.sites[0]).unwrap().id, "docs");
        cfg.groups.clear();
        assert!(group_of(&cfg, &cfg.sites[0]).is_none());
    }

    // -------------------------------------------------------------- setting up

    const FILE: &str = r#"{ "essenv": 1, "name": "Shop", "runtime": "php", "version": "8.5", "port": 8000,
      "processes": [ { "name": "queue", "command": "php artisan queue:work", "restart": true },
        { "name": "vite", "command": "npm run dev", "runtime": "node", "version": "26", "port": 5173 } ],
      "servers": { "mariadb": "12", "redis": null },
      "site": { "server": "nginx", "domain": "shop.localhost", "root": "public" } }"#;

    fn file(text: &str) -> ProjectFile {
        pf::parse(text).unwrap().file
    }

    fn remote(versions: &[&str]) -> Vec<RemoteVersion> {
        versions.iter().map(|v| RemoteVersion { version: v.to_string(), url: format!("https://nodejs.org/{v}.zip"), label: String::new(), npm: None, sha256: None }).collect()
    }

    /// A PC with PHP 8.5.1 and 8.4.2, Node 24 and 26, MariaDB 12.1.2 and Nginx; Redis is not installed.
    fn on_this_pc(rt: Runtime) -> Vec<String> {
        let list: &[&str] = match rt {
            Runtime::Php => &["8.5.1", "8.4.2"],
            Runtime::Node => &["26.13.1", "24.1.0"],
            Runtime::MariaDB => &["12.1.2", "11.8.3"],
            Runtime::Nginx => &["1.29.4"],
            _ => &[],
        };
        list.iter().map(|v| v.to_string()).collect()
    }

    fn with_project_folder<T>(name: &str, test: impl FnOnce(&str) -> T) -> T {
        let dir = std::env::temp_dir().join(format!("essenv-setup-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("public")).unwrap();
        let out = test(&dir.to_string_lossy());
        std::fs::remove_dir_all(&dir).unwrap();
        out
    }

    fn set_up(cfg: &Config, folder: &str, text: &str) -> Result<Next> {
        let has = |rt: Runtime, wanted: Option<&str>| installed_for(cfg, rt, wanted, &on_this_pc(rt));
        next(cfg, folder, &file(text), &Pc { has: &has, installed: &|rt, v| on_this_pc(rt).iter().any(|i| i == v), web_port: &|_| 8080 })
    }

    #[test]
    fn what_is_installed_what_is_downloaded_and_what_has_its_own_page() {
        let cfg = Config { default_node: Some("24.1.0".into()), ..Default::default() };
        let text = FILE.replace("\"8.5\"", "\"8.3\"").replace("\"version\": \"26\", ", "").replace("\"mariadb\": \"12\"", "\"mariadb\": \"12\", \"mongodb\": \"9\"");
        let asked = std::cell::RefCell::new(Vec::new());
        let list = |rt: Runtime| {
            asked.borrow_mut().push(rt);
            Ok(remote(if rt == Runtime::Php { &["8.5.3", "8.3.9", "8.3.28", "8.30.1"] } else { &["8.2.0"] }))
        };
        let all = needs(&cfg, &file(&text), &on_this_pc, &list).unwrap();
        let shown: Vec<String> = all.iter().map(|n| format!("{} {:?} {:?}", n.runtime.name(), n.version.as_deref().unwrap_or("-"), n.state)).collect();
        assert_eq!(
            shown,
            ["PHP \"8.3.28\" Download", "Node.js \"24.1.0\" Installed", "Nginx \"1.29.4\" Installed", "MariaDB \"12.1.2\" Installed", "MongoDB \"-\" Missing", "Redis \"-\" Page"]
        );
        assert_eq!(*asked.borrow(), [Runtime::Php, Runtime::MongoDB], "only what is not installed is looked up");
        assert_eq!(all[0].remote.as_ref().unwrap().version, "8.3.28");
        assert!(problem(&all).unwrap().contains("There is no MongoDB 9 to download"));
        assert!(problem(&all[..4]).is_none() && problem(&all[5..]).is_none(), "a server on its own page is only left out");
        // A language that has its own way to be installed must be there.
        let rust = needs(&cfg, &file(r#"{ "essenv": 1, "name": "x", "runtime": "rust", "version": "1.99" }"#), &on_this_pc, &list).unwrap();
        assert!(problem(&rust).unwrap().contains("Install Rust 1.99 on the Rust page first"));
        // Kotlin and Gradle run on a JDK.
        let kotlin = wanted(&file(r#"{ "essenv": 1, "name": "x", "runtime": "gradle", "command": "gradlew bootRun" }"#));
        assert_eq!(kotlin, [(Runtime::Gradle, None), (Runtime::Java, None)]);
    }

    #[test]
    fn a_new_project_gets_its_site_and_a_group() {
        with_project_folder("new", |folder| {
            let cfg = Config { default_php: Some("8.4.2".into()), ..Default::default() };
            let n = set_up(&cfg, folder, FILE).unwrap();
            assert!(!n.known && changes(&cfg, &n).is_empty());
            let p = &n.cfg.sites[0];
            assert_eq!((p.name.as_str(), p.root.as_str(), p.version.as_deref(), p.port), ("Shop", folder, Some("8.5.1"), 8000));
            assert_eq!((p.processes[1].version.as_deref(), p.processes[1].port, p.processes[0].restart), (Some("26.13.1"), Some(5173), true));
            let s = &n.cfg.server_sites[0];
            assert_eq!((s.server.as_str(), s.domain.as_str(), s.php.as_deref(), s.port), ("nginx", "shop.localhost", Some("8.5.1"), 8080));
            assert_eq!(s.root, format!("{folder}\\public"));
            assert_eq!(n.web, [Runtime::Nginx]);
            let g = &n.cfg.groups[0];
            assert_eq!((g.name.as_str(), n.group.as_deref()), ("Shop", Some("Shop")));
            let members: Vec<(&str, Option<&str>)> = g.members.iter().map(|m| (m.id.as_str(), m.version.as_deref())).collect();
            // In start order, without Redis, which is not installed here.
            assert_eq!(members, [("mariadb", Some("12.1.2")), ("nginx", None), (s.id.as_str(), None), (p.id.as_str(), None)]);
            assert_eq!(n.left_out, [Runtime::Redis]);
            assert!(n.notes.iter().any(|t| t.contains("Redis is not installed here")), "{:?}", n.notes);
            // The same file again: nothing to do, and the same config.
            let again = set_up(&n.cfg, &folder.to_uppercase(), FILE).unwrap();
            assert!(again.known && again.web.is_empty());
            assert_eq!(changes(&n.cfg, &again), []);
            assert_eq!(serde_json::to_value(&again.cfg).unwrap(), serde_json::to_value(&n.cfg).unwrap());
            // And its own file is the one it came from (Redis too, as it is not installed).
            let back = of_project(&n.cfg, p, Some(&file(FILE)), &|rt| rt != Runtime::Redis);
            assert_eq!(pf::changes(&file(FILE), &back), []);
        });
    }

    #[test]
    fn a_changed_file_changes_only_what_it_says() {
        with_project_folder("changed", |folder| {
            let mut cfg = set_up(&Config::default(), folder, FILE).unwrap().cfg;
            // Added by the user: stays.
            cfg.groups[0].members.push(member(MemberKind::Server, "meilisearch", None));
            cfg.groups[0].with_essenv = true;
            cfg.default_php = Some("8.4.2".into());
            let text = FILE.replace("queue:work", "horizon").replace("\"mariadb\": \"12\"", "\"mariadb\": \"11\"").replace("\"version\": \"8.5\", ", "").replace("shop.localhost", "store.localhost");
            let n = set_up(&cfg, folder, &text).unwrap();
            let shown: Vec<String> = changes(&cfg, &n).into_iter().map(|c| format!("{}: {} -> {}", c.what, c.before.unwrap_or("-".into()), c.after.unwrap_or("-".into()))).collect();
            assert_eq!(
                shown,
                [
                    "PHP version: 8.5.1 -> default",
                    "Process queue: php artisan queue:work · starts again when it ends -> php artisan horizon · starts again when it ends",
                    "MariaDB: 12.1.2 -> 11.8.3",
                    "Site: shop.localhost on Nginx, folder public, port 8080 -> store.localhost on Nginx, folder public, port 8080",
                ]
            );
            assert_eq!((n.cfg.sites.len(), n.cfg.server_sites.len(), n.cfg.groups.len()), (1, 1, 1));
            assert_eq!(n.cfg.sites[0].id, cfg.sites[0].id);
            assert_eq!(n.cfg.server_sites[0].php.as_deref(), Some("8.4.2"), "the site follows the project's PHP");
            assert!(n.cfg.groups[0].with_essenv && n.cfg.groups[0].members.iter().any(|m| m.id == "meilisearch"));
            assert_eq!(n.web, [Runtime::Nginx]);
        });
    }

    #[test]
    fn a_version_that_still_fits_stays_while_it_is_installed() {
        with_project_folder("versions", |folder| {
            let mut cfg = set_up(&Config::default(), folder, FILE).unwrap().cfg;
            let loose = FILE.replace("\"8.5\"", "\"8\"");
            cfg.sites[0].version = Some("8.4.2".into());
            assert_eq!(set_up(&cfg, folder, &loose).unwrap().project.version.as_deref(), Some("8.4.2"));
            // Uninstalled since: the newest one that fits.
            cfg.sites[0].version = Some("8.3.1".into());
            assert_eq!(set_up(&cfg, folder, &loose).unwrap().project.version.as_deref(), Some("8.5.1"));
        });
    }

    #[test]
    fn a_port_of_another_project_is_replaced_and_stays() {
        with_project_folder("ports", |folder| {
            let other = Site { id: "other".into(), port: 8000, processes: vec![Process { name: "v".into(), command: "x".into(), port: Some(5173), ..Default::default() }], ..project("C:\\other") };
            let cfg = Config { sites: vec![other], ..Default::default() };
            let n = set_up(&cfg, folder, FILE).unwrap();
            assert_eq!((n.project.port, n.project.processes[1].port), (8001, Some(5174)));
            assert!(n.notes[0].contains("Another project uses port 8000: the project gets 8001"), "{:?}", n.notes);
            let again = set_up(&n.cfg, folder, FILE).unwrap();
            assert_eq!((again.project.port, again.project.processes[1].port), (8001, Some(5174)));
            assert_eq!(changes(&n.cfg, &again), []);
        });
    }

    #[test]
    fn what_cannot_be_set_up_is_refused_as_a_whole() {
        with_project_folder("refused", |folder| {
            let cfg = Config::default();
            for (from, to, why) in [
                ("\"8.5\"", "\"8.1\"", "PHP 8.1 is not installed"),
                ("\"public\"", "\"dist\"", "folder dist does not exist yet"),
                ("\"runtime\": \"php\", \"version\": \"8.5\"", "\"runtime\": \"node\"", "need a command"),
            ] {
                assert!(FILE.contains(from));
                let e = set_up(&cfg, folder, &FILE.replace(from, to)).map(|n| n.project).unwrap_err();
                assert!(format!("{e:#}").contains(why), "expected {why:?}: {e:#}");
            }
            // Another project's domain on the same server and port.
            let taken = Config { server_sites: vec![ServerSite { port: 8080, ..web("x", "shop.localhost", "C:\\Windows") }], ..Default::default() };
            assert!(set_up(&taken, folder, FILE).map(|n| n.project).unwrap_err().to_string().contains("already a site"));
            // A link out of the project (a junction needs no administrator).
            let link = Path::new(folder).join("out");
            crate::cmdline::shell(&format!("mklink /J \"{}\" C:\\Windows", link.display())).output().unwrap();
            let e = set_up(&cfg, folder, &FILE.replace("\"public\"", "\"out\"")).map(|n| n.project).unwrap_err();
            std::fs::remove_dir(&link).unwrap(); // only the link
            assert!(e.to_string().contains("leads out of the project"), "{e}");
        });
    }

    #[test]
    fn a_project_without_servers_needs_no_group_and_names_are_free() {
        with_project_folder("alone", |folder| {
            let text = r#"{ "essenv": 1, "name": "Api", "runtime": "node", "command": "server.js" }"#;
            let n = set_up(&Config::default(), folder, text).unwrap();
            assert!(n.group.is_none() && n.cfg.groups.is_empty() && n.cfg.server_sites.is_empty());
            // No default Node here, so the newest installed one is set.
            assert_eq!(n.project.version.as_deref(), Some("26.13.1"));
            let n = set_up(&Config { default_node: Some("24.1.0".into()), ..Default::default() }, folder, text).unwrap();
            assert_eq!(n.project.version, None);
            let taken = Config { groups: vec![Group { id: "shop".into(), name: "shop".into(), ..Default::default() }], ..Default::default() };
            let n = set_up(&taken, folder, FILE).unwrap();
            assert_eq!((n.group.as_deref(), n.cfg.groups[1].id.as_str()), (Some("Shop 2"), "shop-2"));
        });
        let sites = vec![Site { id: "a".into(), name: "A".into(), ..project("C:\\x") }, Site { id: "b".into(), name: "B".into(), ..project("c:/X/") }];
        let mut cfg = Config { sites, ..Default::default() };
        assert_eq!(project_in(&cfg, "C:\\x", "b").unwrap().id, "b");
        assert_eq!(project_in(&cfg, "C:\\x", "?").unwrap().id, "a");
        cfg.seen_files.insert("a".into(), String::new());
        assert_eq!(project_in(&cfg, "C:\\x", "b").unwrap().id, "a");
        assert!(project_in(&cfg, "C:\\y", "b").is_none());
    }
}
