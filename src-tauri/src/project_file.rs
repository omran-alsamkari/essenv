//! `essenv.json`: a file in a project's folder, meant for git, that says what the project needs (its
//! language, processes, servers and site), so a teammate gets the same setup. Reading, checking and
//! writing it, without the PC's own state: `commands::project_file` compares and applies it.
//!
//! The file may come from a stranger's repository: nothing in it is used before the user confirmed
//! it, and its folders may not leave the project.

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use sha2::{Digest, Sha256};

use crate::config::Process;
use crate::runtime::{self, Runtime};

pub const NAME: &str = "essenv.json";
/// The newest format this Essenv knows (`"essenv": 1`).
const FORMAT: u64 = 1;
const MAX_BYTES: u64 = 64 * 1024;
const MAX_NAME: usize = 100;
/// Lists and objects longer than this are written on several lines.
const MAX_LINE: usize = 100;

/// What the file says. Versions are as written: `8.5` means the newest 8.5.x (`is_version`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectFile {
    pub name: String,
    pub runtime: Runtime,
    pub version: Option<String>,
    pub port: Option<u16>,
    /// The main process's command (`Site.entry`).
    pub command: String,
    pub processes: Vec<Process>,
    /// The servers it needs, with their version (None: the default one).
    pub servers: Vec<(Runtime, Option<String>)>,
    pub site: Option<FileSite>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileSite {
    pub server: Runtime,
    pub domain: String,
    /// Relative to the project's folder, with `/`; empty: the folder itself.
    pub root: String,
    pub php: SitePhp,
    /// None: the port its server listens on (a file that says 80 means that too).
    pub port: Option<u16>,
    /// The domain needs a line in the hosts file (`shop.test`).
    pub hosts: bool,
    /// FrankenPHP's worker script, relative to `root`.
    pub worker: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SitePhp {
    /// Not in the file: the project's own version for a PHP project, else no PHP.
    Project,
    /// `"php": "none"`: static files only.
    None,
    Version(String),
}

/// A file as it was read: what it says, what it was, and the keys this Essenv does not know.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub file: ProjectFile,
    pub text: String,
    pub unknown: Vec<String>,
    json: Json,
}

// ------------------------------------------------------------------ JSON that keeps its order

/// JSON with the keys in the order of the file, so that saving changes only what changed.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Object(Vec<(String, Json)>),
    List(Vec<Json>),
    Value(serde_json::Value),
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Json;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut out: Vec<(String, Json)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, Json>()? {
                    // The review shows one of them: never let another one count.
                    if out.iter().any(|(k, _)| *k == key) {
                        return Err(serde::de::Error::custom(format!("\"{key}\" is there twice")));
                    }
                    out.push((key, value));
                }
                Ok(Json::Object(out))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
                let mut out = Vec::new();
                while let Some(value) = seq.next_element()? {
                    out.push(value);
                }
                Ok(Json::List(out))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
                Ok(Json::Value(v.into()))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
                Ok(Json::Value(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
                Ok(Json::Value(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
                Ok(Json::Value(v.into()))
            }
            fn visit_str<E>(self, v: &str) -> Result<Json, E> {
                Ok(Json::Value(v.into()))
            }
            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Value(serde_json::Value::Null))
            }
        }
        d.deserialize_any(V)
    }
}

impl Json {
    fn text(v: &str) -> Json {
        Json::Value(v.into())
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Set a key where it is, or after the last one. None takes it out, except one that is `null`.
    fn put(&mut self, key: &str, value: Option<Json>) {
        let Json::Object(o) = self else { return };
        match (o.iter().position(|(k, _)| k == key), value) {
            (Some(at), Some(v)) => o[at].1 = v,
            (None, Some(v)) => o.push((key.into(), v)),
            (Some(at), None) if o[at].1 != Json::Value(serde_json::Value::Null) => drop(o.remove(at)),
            _ => {}
        }
    }

    fn line(&self) -> String {
        let quoted = |s: &str| serde_json::Value::from(s).to_string();
        match self {
            Json::Object(o) if o.is_empty() => "{}".into(),
            Json::Object(o) => format!("{{ {} }}", o.iter().map(|(k, v)| format!("{}: {}", quoted(k), v.line())).collect::<Vec<_>>().join(", ")),
            Json::List(l) => format!("[{}]", l.iter().map(Json::line).collect::<Vec<_>>().join(", ")),
            Json::Value(v) => v.to_string(),
        }
    }

    /// Two spaces per level; what is short stays on one line, a list of objects has one per line.
    fn pretty(&self, level: usize) -> String {
        let line = self.line();
        let objects = matches!(self, Json::List(l) if l.iter().any(|v| matches!(v, Json::Object(_))));
        if level > 0 && !objects && level * 2 + line.chars().count() <= MAX_LINE {
            return line;
        }
        let pad = "  ".repeat(level + 1);
        let (open, close, rows): (_, _, Vec<String>) = match self {
            Json::Object(o) if !o.is_empty() => ("{", "}", o.iter().map(|(k, v)| format!("{pad}{}: {}", serde_json::Value::from(k.as_str()), v.pretty(level + 1))).collect()),
            Json::List(l) if !l.is_empty() => ("[", "]", l.iter().map(|v| format!("{pad}{}", v.pretty(level + 1))).collect()),
            _ => return line,
        };
        format!("{open}\n{}\n{}{close}", rows.join(",\n"), "  ".repeat(level))
    }
}

// ------------------------------------------------------------------ reading

/// An object of the file: reads its keys and notes the ones nobody asked for.
struct Object<'a> {
    json: &'a Json,
    /// `site`, `processes: queue`; empty for the file itself.
    at: String,
}

impl<'a> Object<'a> {
    fn new(json: &'a Json, at: &str, known: &[&str], unknown: &mut Vec<String>) -> Result<Self> {
        let Json::Object(o) = json else { bail!("{} must be an object: {{ ... }}", if at.is_empty() { "The file" } else { at }) };
        unknown.extend(o.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, _)| if at.is_empty() { k.clone() } else { format!("{at}: {k}") }));
        Ok(Object { json, at: at.into() })
    }

    fn name(&self, key: &str) -> String {
        if self.at.is_empty() { format!("\"{key}\"") } else { format!("\"{key}\" of {}", self.at) }
    }

    /// None: not there, or `null`.
    fn value(&self, key: &str) -> Option<&'a Json> {
        self.json.get(key).filter(|v| **v != Json::Value(serde_json::Value::Null))
    }

    fn text(&self, key: &str) -> Result<Option<String>> {
        match self.value(key) {
            None => Ok(None),
            Some(Json::Value(serde_json::Value::String(s))) if s.chars().any(hidden) => bail!("{} has invisible characters", self.name(key)),
            Some(Json::Value(serde_json::Value::String(s))) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
            Some(_) => bail!("{} must be a text in quotes", self.name(key)),
        }
    }

    fn required(&self, key: &str) -> Result<String> {
        self.text(key)?.with_context(|| format!("{} is missing", self.name(key)))
    }

    fn flag(&self, key: &str) -> Result<bool> {
        match self.value(key) {
            None => Ok(false),
            Some(Json::Value(serde_json::Value::Bool(b))) => Ok(*b),
            Some(_) => bail!("{} must be true or false", self.name(key)),
        }
    }

    fn port(&self, key: &str) -> Result<Option<u16>> {
        let Some(v) = self.value(key) else { return Ok(None) };
        let number = match v {
            Json::Value(n) => n.as_u64().and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0),
            _ => None,
        };
        number.map(Some).with_context(|| format!("{} must be a number from 1 to 65535", self.name(key)))
    }

    fn version(&self, key: &str) -> Result<Option<String>> {
        let v = self.text(key)?;
        if let Some(v) = &v {
            check_version(v).with_context(|| self.name(key))?;
        }
        Ok(v)
    }

    fn language(&self, key: &str) -> Result<Option<Runtime>> {
        let Some(slug) = self.text(key)? else { return Ok(None) };
        match by_slug(&slug) {
            Some(rt) if !rt.is_server() => Ok(Some(rt)),
            Some(rt) => bail!("{}: {} is a server, not a language", self.name(key), rt.name()),
            None => bail!("{}: Essenv has no language \"{slug}\"", self.name(key)),
        }
    }
}

/// Characters that make a text look like another one on the review: no width, or another direction.
fn hidden(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn by_slug(slug: &str) -> Option<Runtime> {
    Runtime::ALL.into_iter().find(|rt| rt.slug() == slug)
}

/// A whole or a short version: `8.5`, `26`, `21.0.5+11`, for Rust also `stable`.
fn check_version(v: &str) -> Result<()> {
    if crate::validate::is_version(v) || crate::rust::valid_toolchain(v) { Ok(()) } else { bail!("\"{v}\" is not a version") }
}

/// A folder or file inside the project, with `/`: never a full path, never out of it.
fn inside(what: &str, path: &str) -> Result<String> {
    let path = path.replace('\\', "/");
    // `:` also catches C:x and a file's hidden streams.
    let full = path.starts_with('/') || path.contains(':');
    let parts: Vec<Component> = Path::new(&path).components().collect();
    if full || parts.iter().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        bail!("{what}: \"{path}\" must be a folder inside the project, like \"public\"");
    }
    let names: Vec<String> = parts.iter().filter(|c| matches!(c, Component::Normal(_))).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    Ok(names.join("/"))
}

const KEYS: &[&str] = &["essenv", "name", "runtime", "version", "port", "command", "processes", "servers", "site"];
const PROCESS_KEYS: &[&str] = &["name", "command", "runtime", "version", "port", "restart"];
const SITE_KEYS: &[&str] = &["server", "domain", "root", "php", "port", "hosts", "worker"];

/// Names only this PC or the local network uses: a file may not point `bank.com` to this PC.
pub fn local_domain(domain: &str) -> bool {
    [".localhost", ".test", ".local", ".internal", ".example"].iter().any(|end| domain.to_ascii_lowercase().ends_with(end))
}

pub fn parse(text: &str) -> Result<Loaded> {
    let json: Json = serde_json::from_str(text).with_context(|| format!("{NAME} is not valid JSON"))?;
    let mut unknown = Vec::new();
    // The format first: a newer one may mean anything by the other keys.
    match json.get("essenv") {
        Some(Json::Value(n)) if n.as_u64().is_some_and(|n| n > FORMAT) => bail!("{NAME} was made by a newer Essenv: update Essenv to open it"),
        Some(Json::Value(n)) if n.as_u64() == Some(FORMAT) => {}
        _ if matches!(json, Json::Object(_)) => bail!("{NAME} needs \"essenv\": {FORMAT}"),
        _ => {}
    }
    let o = Object::new(&json, "", KEYS, &mut unknown)?;
    let mut processes: Vec<Process> = Vec::new();
    match o.value("processes") {
        None => {}
        Some(Json::List(list)) => {
            for (n, p) in list.iter().enumerate() {
                let at = p.get("name").and_then(|v| if let Json::Value(serde_json::Value::String(s)) = v { Some(s.clone()) } else { None });
                let p = Object::new(p, &format!("process {}", at.unwrap_or_else(|| (n + 1).to_string())), PROCESS_KEYS, &mut unknown)?;
                let process = Process {
                    name: p.required("name")?,
                    command: p.required("command")?,
                    runtime: p.language("runtime")?,
                    version: p.version("version")?,
                    port: p.port("port")?,
                    restart: p.flag("restart")?,
                };
                process.check().map_err(anyhow::Error::msg)?;
                if processes.iter().any(|q| q.name.to_lowercase() == process.name.to_lowercase()) {
                    bail!("Two processes are named {}", process.name);
                }
                processes.push(process);
            }
        }
        Some(_) => bail!("\"processes\" must be a list: [ ... ]"),
    }
    let mut servers = Vec::new();
    if let Some(list) = o.value("servers") {
        let Json::Object(pairs) = list else { bail!("\"servers\" must be an object like {{ \"mariadb\": \"12\", \"redis\": null }}") };
        // Every key is a server's name.
        let list = Object { json: list, at: "servers".into() };
        for (slug, _) in pairs {
            match by_slug(slug) {
                Some(rt) if rt.is_server() => servers.push((rt, list.version(slug)?)),
                Some(rt) => bail!("\"servers\": {} is a language, not a server", rt.name()),
                None => bail!("\"servers\": Essenv has no server \"{slug}\""),
            }
        }
    }
    let site = match o.value("site") {
        None => None,
        Some(site) => {
            let s = Object::new(site, "site", SITE_KEYS, &mut unknown)?;
            let slug = s.required("server")?;
            let server = by_slug(&slug)
                .filter(|rt| crate::servers::server::get(*rt).is_some_and(|x| x.web().is_some()))
                .with_context(|| format!("\"site\": \"{slug}\" is not a web server of Essenv"))?;
            let domain = s.required("domain")?.to_ascii_lowercase();
            if !crate::config::valid_domain(&domain) || domain == "localhost" {
                bail!("\"site\": \"{domain}\" is not a domain like shop.localhost");
            }
            let hosts = s.flag("hosts")?;
            if hosts && !local_domain(&domain) {
                bail!("\"site\": {domain} may not go into the hosts file, only names that end in .test, .localhost, .local, .internal or .example");
            }
            let php = match s.text("php")?.as_deref() {
                None => SitePhp::Project,
                Some("none") => SitePhp::None,
                Some(_) => SitePhp::Version(s.version("php")?.unwrap_or_default()),
            };
            let worker = s.text("worker")?.map(|w| inside("\"worker\" of site", &w)).transpose()?;
            Some(FileSite { server, domain, root: inside("\"root\" of site", &s.text("root")?.unwrap_or_default())?, php, port: s.port("port")?.filter(|p| *p != 80), hosts, worker })
        }
    };
    let file = ProjectFile {
        name: o.required("name")?,
        runtime: o.language("runtime")?.context("\"runtime\" is missing")?,
        version: o.version("version")?,
        port: o.port("port")?,
        command: o.text("command")?.unwrap_or_default(),
        processes,
        servers,
        site,
    };
    let ports: Vec<u16> = file.port.into_iter().chain(file.processes.iter().filter_map(|p| p.port)).collect();
    if let Some((_, port)) = ports.iter().enumerate().find(|(n, p)| ports[..*n].contains(p)) {
        bail!("Two processes use port {port}");
    }
    if file.name.chars().count() > MAX_NAME || file.name.chars().any(char::is_control) {
        bail!("\"name\" has at most {} characters", MAX_NAME);
    }
    if file.command.chars().count() > 1000 || file.command.chars().any(char::is_control) {
        bail!("\"command\" must be one line of at most 1000 characters");
    }
    Ok(Loaded { file, text: text.to_string(), unknown, json })
}

pub fn path(folder: &Path) -> PathBuf {
    folder.join(NAME)
}

/// The folder's file; None when there is none.
pub fn load(folder: &Path) -> Result<Option<Loaded>> {
    let path = path(folder);
    let size = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => bail!("{NAME} is not a file"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if size > MAX_BYTES {
        bail!("{NAME} is too big ({} KB, at most {})", size / 1024, MAX_BYTES / 1024);
    }
    let text = crate::textfile::read(&path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).map(Some)
}

/// What a file says, as a short text to compare later. Git may change its line ends.
pub fn digest(text: &str) -> String {
    let hash = Sha256::digest(text.replace("\r\n", "\n").trim_end().as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

// ------------------------------------------------------------------ versions

/// Whether `version` is what the file's `wanted` means: `8.5` is any 8.5.x, a whole one only itself.
pub fn is_version(wanted: &str, version: &str) -> bool {
    version.strip_prefix(wanted).is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '+', '-']))
}

/// The newest of `versions` that `wanted` means.
pub fn newest<'a>(wanted: Option<&str>, versions: impl IntoIterator<Item = &'a String>) -> Option<&'a String> {
    versions.into_iter().filter(|v| wanted.is_none_or(|w| is_version(w, v))).max_by_key(|v| runtime::version_key(v))
}

/// How a version is written in the file: `8.5.1` as `8.5`, so a teammate with 8.5.3 needs no download.
pub fn short(rt: Runtime, version: &str) -> String {
    let parts = match rt {
        Runtime::Node | Runtime::Java | Runtime::Gradle | Runtime::Typesense | Runtime::PostgreSQL => 1,
        _ => 2,
    };
    let numbers: Vec<&str> = version.split(['+', '-']).next().unwrap_or(version).split('.').collect();
    if numbers.iter().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) { numbers[..parts.min(numbers.len())].join(".") } else { version.to_string() }
}

// ------------------------------------------------------------------ writing

/// `file` as text, its versions `short`. With the file that is there now: its order, its unknown keys and
/// its way to write a version that is still right are kept.
pub fn write(file: &ProjectFile, old: Option<&Loaded>) -> String {
    let empty = Json::Object(Vec::new());
    let mut json = old.map_or(empty.clone(), |o| o.json.clone());
    let version = |rt: Runtime, old: Option<&Json>, new: &Option<String>| match (old, new) {
        (Some(Json::Value(serde_json::Value::String(o))), Some(n)) if is_version(o, n) => Some(Json::text(o)),
        (_, n) => n.as_ref().map(|n| Json::text(&short(rt, n))),
    };
    let text = |s: &str| Some(Json::text(s)).filter(|_| !s.is_empty());
    let port = |p: Option<u16>| p.map(|p| Json::Value(p.into()));
    let flag = |o: &Json, key: &str, on: bool| (on || o.get(key).is_some()).then(|| Json::Value(on.into()));

    json.put("essenv", Some(Json::Value(FORMAT.into())));
    json.put("name", text(&file.name));
    json.put("runtime", text(file.runtime.slug()));
    json.put("version", version(file.runtime, json.get("version"), &file.version));
    json.put("port", port(file.port));
    json.put("command", text(&file.command));

    let before: Vec<Json> = match json.get("processes") {
        Some(Json::List(l)) => l.clone(),
        _ => Vec::new(),
    };
    let processes: Vec<Json> = file
        .processes
        .iter()
        .map(|p| {
            let mut o = before.iter().find(|o| o.get("name") == Some(&Json::text(&p.name))).unwrap_or(&empty).clone();
            o.put("name", text(&p.name));
            o.put("command", text(&p.command));
            o.put("runtime", p.runtime.map(|rt| Json::text(rt.slug())));
            o.put("version", version(p.runtime.unwrap_or(file.runtime), o.get("version"), &p.version));
            o.put("port", port(p.port));
            o.put("restart", flag(&o, "restart", p.restart));
            o
        })
        .collect();
    json.put("processes", Some(Json::List(processes)).filter(|_| !file.processes.is_empty() || !before.is_empty()));

    let before = json.get("servers").cloned().unwrap_or(empty.clone());
    let mut servers = match &before {
        // Only the ones it still needs, in its order.
        Json::Object(o) => Json::Object(o.iter().filter(|(k, _)| file.servers.iter().any(|(rt, _)| rt.slug() == k)).cloned().collect()),
        _ => empty.clone(),
    };
    for (rt, v) in &file.servers {
        servers.put(rt.slug(), Some(version(*rt, before.get(rt.slug()), v).unwrap_or(Json::Value(serde_json::Value::Null))));
    }
    json.put("servers", Some(servers).filter(|_| !file.servers.is_empty() || before != empty));

    let site = file.site.as_ref().map(|s| {
        let mut o = json.get("site").filter(|o| matches!(o, Json::Object(_))).unwrap_or(&empty).clone();
        o.put("server", text(s.server.slug()));
        o.put("domain", text(&s.domain));
        let root = o.get("root") == Some(&Json::text(".")) && s.root.is_empty();
        if !root {
            o.put("root", text(&s.root));
        }
        o.put("php", match &s.php {
            SitePhp::Project => None,
            SitePhp::None => Some(Json::text("none")),
            SitePhp::Version(v) => version(Runtime::Php, o.get("php"), &Some(v.clone())),
        });
        o.put("port", port(s.port));
        o.put("hosts", flag(&o, "hosts", s.hosts));
        o.put("worker", s.worker.as_deref().map(Json::text));
        o
    });
    json.put("site", site);

    let mut out = json.pretty(0) + "\n";
    if old.is_some_and(|o| o.text.contains("\r\n")) {
        out = out.replace('\n', "\r\n");
    }
    out
}

// ------------------------------------------------------------------ differences

/// One line of "what is different": None on a side where there is nothing.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct Change {
    pub what: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

fn process_text(p: &Process) -> String {
    let mut out = p.command.clone();
    let mut more = Vec::new();
    if let Some(rt) = p.runtime {
        more.push(format!("{} {}", rt.name(), p.version.as_deref().unwrap_or("(default)")));
    }
    more.extend(p.port.map(|port| format!("port {port}")));
    more.extend(p.restart.then(|| "starts again when it ends".to_string()));
    if !more.is_empty() {
        out = format!("{out} · {}", more.join(", "));
    }
    out
}

/// The same version, also when one side has it short.
fn same_version(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => is_version(a, b) || is_version(b, a),
        _ => a == b,
    }
}

/// What changes from `before` to `after`. A port that only one side names is no difference.
pub fn changes(before: &ProjectFile, after: &ProjectFile) -> Vec<Change> {
    let mut out = Vec::new();
    let mut add = |what: &str, before: Option<String>, after: Option<String>| out.push(Change { what: what.into(), before, after });
    let version = |v: &Option<String>| Some(v.clone().unwrap_or_else(|| "default".into()));
    let shown = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty());
    if before.name != after.name {
        add("Name", shown(&before.name), shown(&after.name));
    }
    if before.runtime != after.runtime {
        add("Language", shown(before.runtime.name()), shown(after.runtime.name()));
    }
    if !same_version(&before.version, &after.version) {
        add(&format!("{} version", after.runtime.name()), version(&before.version), version(&after.version));
    }
    if before.command != after.command {
        add("Command", shown(&before.command), shown(&after.command));
    }
    let ports = |a: Option<u16>, b: Option<u16>| a.is_some() && b.is_some() && a != b;
    if ports(before.port, after.port) {
        add("Port", before.port.map(|p| p.to_string()), after.port.map(|p| p.to_string()));
    }
    for p in &after.processes {
        match before.processes.iter().find(|q| q.name == p.name) {
            None => add(&format!("Process {}", p.name), None, Some(process_text(p))),
            Some(q) => {
                let same = q.command == p.command && q.runtime == p.runtime && q.restart == p.restart && q.port == p.port && same_version(&q.version, &p.version);
                if !same {
                    add(&format!("Process {}", p.name), Some(process_text(q)), Some(process_text(p)));
                }
            }
        }
    }
    for q in before.processes.iter().filter(|q| !after.processes.iter().any(|p| p.name == q.name)) {
        add(&format!("Process {}", q.name), Some(process_text(q)), None);
    }
    for (rt, v) in &after.servers {
        match before.servers.iter().find(|(r, _)| r == rt) {
            None => add(rt.name(), None, version(v)),
            Some((_, old)) if !same_version(old, v) => add(rt.name(), version(old), version(v)),
            _ => {}
        }
    }
    for (rt, v) in before.servers.iter().filter(|(rt, _)| !after.servers.iter().any(|(r, _)| r == rt)) {
        add(rt.name(), version(v), None);
    }
    let same_php = |a: &SitePhp, b: &SitePhp| match (a, b) {
        (SitePhp::Version(a), SitePhp::Version(b)) => same_version(&Some(a.clone()), &Some(b.clone())),
        _ => a == b,
    };
    let same_site = match (&before.site, &after.site) {
        (Some(a), Some(b)) => same_php(&a.php, &b.php) && !ports(a.port, b.port) && a == &FileSite { php: a.php.clone(), port: a.port, ..b.clone() },
        (a, b) => a.is_none() && b.is_none(),
    };
    if !same_site {
        add("Site", before.site.as_ref().map(site_text), after.site.as_ref().map(site_text));
    }
    out
}

pub fn site_text(s: &FileSite) -> String {
    let mut out = format!("{} on {}, folder {}", s.domain, s.server.name(), if s.root.is_empty() { "of the project" } else { &s.root });
    match &s.php {
        SitePhp::Project => {}
        SitePhp::None => out += ", static files",
        SitePhp::Version(v) => out += &format!(", PHP {v}"),
    }
    if let Some(p) = s.port {
        out += &format!(", port {p}");
    }
    if s.hosts {
        out += ", with a line in the hosts file";
    }
    if let Some(w) = &s.worker {
        out += &format!(", worker {w}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An essenv.json using every field.
    const EXAMPLE: &str = r#"{
  "essenv": 1,
  "name": "Shop",
  "runtime": "php",
  "version": "8.5",
  "port": 8000,
  "processes": [
    { "name": "queue", "command": "php artisan queue:work", "restart": true },
    { "name": "vite", "command": "npm run dev", "runtime": "node", "version": "26" }
  ],
  "servers": { "mariadb": "12", "redis": null },
  "site": { "server": "nginx", "domain": "shop.localhost", "root": "public" }
}
"#;

    fn error(text: &str) -> String {
        format!("{:#}", parse(text).map(|l| l.file).unwrap_err())
    }

    /// The example with one part replaced.
    fn with(from: &str, to: &str) -> String {
        assert!(EXAMPLE.contains(from), "{from}");
        EXAMPLE.replace(from, to)
    }

    #[test]
    fn the_example_is_read_and_written_again_unchanged() {
        let read = parse(EXAMPLE).unwrap();
        let f = &read.file;
        assert_eq!((f.name.as_str(), f.runtime, f.version.as_deref(), f.port, f.command.as_str()), ("Shop", Runtime::Php, Some("8.5"), Some(8000), ""));
        assert_eq!(f.processes[0], Process { name: "queue".into(), command: "php artisan queue:work".into(), restart: true, ..Default::default() });
        assert_eq!(f.processes[1], Process { name: "vite".into(), command: "npm run dev".into(), runtime: Some(Runtime::Node), version: Some("26".into()), ..Default::default() });
        assert_eq!(f.servers, [(Runtime::MariaDB, Some("12".into())), (Runtime::Redis, None)]);
        assert_eq!(f.site, Some(FileSite { server: Runtime::Nginx, domain: "shop.localhost".into(), root: "public".into(), php: SitePhp::Project, port: None, hosts: false, worker: None }));
        assert!(read.unknown.is_empty());
        assert_eq!(write(f, Some(&read)), EXAMPLE);
        // Also without the file that was there.
        assert_eq!(write(f, None), EXAMPLE);
        assert!(changes(f, &parse(&write(f, None)).unwrap().file).is_empty());
    }

    #[test]
    fn saving_keeps_the_order_the_unknown_keys_the_line_ends_and_a_version_that_still_fits() {
        let old = r#"{
  "name": "Shop",
  "essenv": 1,
  "color": { "accent": [1, 2] },
  "version": "8.5.1",
  "runtime": "php",
  "processes": [
    { "command": "old", "name": "queue", "restart": false, "note": "the worker" },
    { "name": "gone", "command": "x" }
  ],
  "servers": { "redis": null, "mariadb": "12.1" }
}
"#
        .replace('\n', "\r\n");
        let read = parse(&old).unwrap();
        assert_eq!(read.unknown, ["color", "process queue: note"]);
        let mut f = read.file.clone();
        assert_eq!(write(&f, Some(&read)), old);
        f.processes.pop();
        f.processes[0].command = "new".into();
        f.port = Some(8001);
        f.servers = vec![(Runtime::MariaDB, Some("12.1.2".into())), (Runtime::Nginx, None)];
        let expected = r#"{
  "name": "Shop",
  "essenv": 1,
  "color": { "accent": [1, 2] },
  "version": "8.5.1",
  "runtime": "php",
  "processes": [
    { "command": "new", "name": "queue", "restart": false, "note": "the worker" }
  ],
  "servers": { "mariadb": "12.1", "nginx": null },
  "port": 8001
}
"#
        .replace('\n', "\r\n");
        assert_eq!(write(&f, Some(&read)), expected);
        // An exact version stays exact, also when the project says which one it is.
        assert!(write(&ProjectFile { version: Some("8.5.1".into()), ..read.file.clone() }, Some(&read)).contains("\"8.5.1\""));
        assert!(write(&ProjectFile { version: Some("8.5.2".into()), ..read.file.clone() }, Some(&read)).contains("\"8.5\""));
        // Nothing left of what is not needed any more.
        f.processes.clear();
        f.servers.clear();
        f.version = None;
        f.site = None;
        let text = write(&f, None);
        assert!(!text.contains("processes") && !text.contains("servers") && !text.contains("version") && !text.contains("site"), "{text}");
    }

    #[test]
    fn a_bad_file_says_what_is_wrong() {
        for (text, why) in [
            ("{ \"essenv\": 1,".to_string(), "not valid JSON"),
            ("[]".into(), "The file must be an object"),
            ("{}".into(), "needs \"essenv\": 1"),
            (with("\"essenv\": 1", "\"essenv\": 2"), "made by a newer Essenv"),
            (with("\"essenv\": 1", "\"essenv\": \"1\""), "needs \"essenv\": 1"),
            (with("\"name\": \"Shop\"", "\"name\": \" \""), "\"name\" is missing"),
            (with("\"Shop\"", &format!("\"{}\"", "x".repeat(101))), "at most 100"),
            (with("npm run dev", "npm run dev\\u202e x"), "\"command\" of process vite has invisible characters"),
            (with("\"name\": \"Shop\"", "\"name\": 5"), "\"name\" must be a text"),
            (with("\"port\": 8000", "\"port\": 70000"), "\"port\" must be a number from 1 to 65535"),
            (with("\"port\": 8000", "\"port\": 1, \"port\": 2"), "\"port\" is there twice"),
            (with("\"runtime\": \"php\"", "\"runtime\": \"cobol\""), "no language \"cobol\""),
            (with("\"runtime\": \"php\"", "\"runtime\": \"redis\""), "Redis is a server"),
            (with("\"8.5\"", "\"../x\""), "\"../x\" is not a version"),
            (with("\"name\": \"vite\"", "\"name\": \"Queue\""), "Two processes are named Queue"),
            (with("\"name\": \"vite\"", "\"name\": \"a/b\""), "A process name is"),
            (with("\"version\": \"26\"", "\"port\": 8000"), "Two processes use port 8000"),
            (with("\"command\": \"npm run dev\", ", ""), "\"command\" of process vite is missing"),
            (with("\"restart\": true", "\"restart\": \"yes\""), "\"restart\" of process queue must be true or false"),
            (with("\"runtime\": \"node\"", "\"runtime\": \"nginx\""), "Nginx is a server"),
            (with("\"mariadb\": \"12\"", "\"oracle\": \"12\""), "no server \"oracle\""),
            (with("\"mariadb\": \"12\"", "\"php\": \"8\""), "PHP is a language"),
            (with("\"server\": \"nginx\"", "\"server\": \"mariadb\""), "not a web server"),
            (with("shop.localhost", "shop localhost"), "is not a domain"),
            (with("\"domain\": \"shop.localhost\"", "\"domain\": \"bank.com\", \"hosts\": true"), "bank.com may not go into the hosts file"),
        ] {
            let e = error(&text);
            assert!(e.contains(why), "expected {why:?}: {e}");
        }
        for root in ["C:/Users", "C:\\\\Users", "/etc", "\\\\\\\\server\\\\share", "../other", "public/../../x", "C:x", "public:stream"] {
            let e = error(&with("\"public\"", &format!("\"{root}\"")));
            assert!(e.contains("must be a folder inside the project"), "{root}: {e}");
        }
        for (root, is) in [(".", ""), ("./web/dist/", "web/dist"), ("web\\\\dist", "web/dist")] {
            assert_eq!(parse(&with("\"public\"", &format!("\"{root}\""))).unwrap().file.site.unwrap().root, is);
        }
    }

    #[test]
    fn a_missing_a_big_and_a_real_file() {
        let dir = std::env::temp_dir().join(format!("essenv-project-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(load(&dir).unwrap().is_none());
        std::fs::write(path(&dir), format!("\u{feff}{EXAMPLE}")).unwrap();
        let read = load(&dir).unwrap().unwrap();
        assert_eq!(read.file.name, "Shop");
        std::fs::write(path(&dir), " ".repeat(70 * 1024)).unwrap();
        assert!(load(&dir).unwrap_err().to_string().contains("too big (70 KB, at most 64)"));
        std::fs::remove_dir_all(&dir).unwrap();
        // Git may check it out with other line ends: the same file.
        assert_eq!(digest(EXAMPLE), digest(&EXAMPLE.replace('\n', "\r\n")));
        assert_ne!(digest(EXAMPLE), digest(&with("8000", "8001")));
    }

    #[test]
    fn short_versions() {
        for (wanted, version, fits) in [("8.5", "8.5.1", true), ("8.5", "8.5", true), ("8.5", "8.51.0", false), ("8.5.1", "8.5", false), ("21", "21.0.5+11", true), ("21.0.5", "21.0.5+11", true), ("stable", "stable", true)] {
            assert_eq!(is_version(wanted, version), fits, "{wanted} {version}");
        }
        let all: Vec<String> = ["8.4.20", "8.5.9", "8.5.10", "8.6.0"].map(String::from).into();
        assert_eq!(newest(Some("8.5"), &all).unwrap(), "8.5.10");
        assert_eq!(newest(None, &all).unwrap(), "8.6.0");
        assert_eq!(newest(Some("7"), &all), None);
        for (rt, version, is) in [(Runtime::Php, "8.5.1", "8.5"), (Runtime::Node, "26.13.1", "26"), (Runtime::Java, "21.0.5+11", "21"), (Runtime::Java, "27+35", "27"), (Runtime::PostgreSQL, "18.1", "18"), (Runtime::Go, "1.27.0", "1.27"), (Runtime::Rust, "stable", "stable")] {
            assert_eq!(short(rt, version), is, "{rt:?} {version}");
            assert!(is_version(is, version));
        }
    }

    #[test]
    fn the_differences_between_two_files() {
        let before = parse(EXAMPLE).unwrap().file;
        let mut after = before.clone();
        after.version = Some("8.5.1".into()); // what 8.5 means
        after.port = None; // not named: any port
        assert!(changes(&before, &after).is_empty());
        after.name = "Store".into();
        after.version = None;
        after.port = Some(8003);
        after.command = "server.php".into();
        after.processes.remove(1);
        after.processes[0].restart = false;
        after.processes.push(Process { name: "logs".into(), command: "tail".into(), port: Some(9001), ..Default::default() });
        after.servers = vec![(Runtime::MariaDB, Some("11".into())), (Runtime::Nginx, None)];
        after.site.as_mut().unwrap().root = String::new();
        let shown: Vec<String> = changes(&before, &after).into_iter().map(|c| format!("{}: {} -> {}", c.what, c.before.unwrap_or("-".into()), c.after.unwrap_or("-".into()))).collect();
        assert_eq!(
            shown,
            [
                "Name: Shop -> Store",
                "PHP version: 8.5 -> default",
                "Command: - -> server.php",
                "Port: 8000 -> 8003",
                "Process queue: php artisan queue:work · starts again when it ends -> php artisan queue:work",
                "Process logs: - -> tail · port 9001",
                "Process vite: npm run dev · Node.js 26 -> -",
                "MariaDB: 12 -> 11",
                "Nginx: - -> default",
                "Redis: default -> -",
                "Site: shop.localhost on Nginx, folder public -> shop.localhost on Nginx, folder of the project",
            ]
        );
    }
}
