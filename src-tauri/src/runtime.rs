//! Discovering, downloading and installing PHP / Node.js / Java / Python / Kotlin / Gradle / Go versions.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, specta::Type)]
pub enum Runtime {
    Php,
    Node,
    Java,
    Python,
    Kotlin,
    Gradle,
    Flutter,
    /// Managed by Essenv's rustup: its "versions" are the installed toolchains (stable, 1.99.1, ...).
    Rust,
    Go,
    /// A web server (installed in versions like a runtime, run from the server page, not as projects).
    Nginx,
    Apache,
    FrankenPHP,
    /// Runs in Essenv's own WSL distribution: its one "version" is the OpenLiteSpeed installed there.
    OpenLiteSpeed,
    /// A database server (installed in versions, run from its page with its own data folder).
    MariaDB,
    MySQL,
    PostgreSQL,
    MongoDB,
    /// A cache server in Essenv's own WSL distribution (official Linux build): one version there.
    Redis,
    /// A search engine (official Windows build, one exe per version).
    Meilisearch,
    /// A search engine in Essenv's own WSL distribution (official Linux build): one version there.
    Typesense,
    /// Object storage with an S3 API (official Windows build, one exe per version).
    RustFS,
    /// Object storage with an S3 API: MinIO from Pigsty's fork Silo (decided exception).
    MinIO,
}

impl Runtime {
    pub const ALL: [Runtime; 22] = [
        Runtime::Php,
        Runtime::Node,
        Runtime::Java,
        Runtime::Python,
        Runtime::Kotlin,
        Runtime::Gradle,
        Runtime::Flutter,
        Runtime::Rust,
        Runtime::Go,
        Runtime::Nginx,
        Runtime::Apache,
        Runtime::FrankenPHP,
        Runtime::OpenLiteSpeed,
        Runtime::MariaDB,
        Runtime::MySQL,
        Runtime::PostgreSQL,
        Runtime::MongoDB,
        Runtime::Redis,
        Runtime::Meilisearch,
        Runtime::Typesense,
        Runtime::RustFS,
        Runtime::MinIO,
    ];

    /// Servers run from their own page (Start / Stop), never as projects.
    pub fn is_server(self) -> bool {
        crate::servers::server::get(self).is_some()
    }

    /// Database servers: a server with a data folder, databases and users instead of sites.
    pub fn is_database(self) -> bool {
        crate::servers::server::get(self).is_some_and(|s| s.database().is_some())
    }

    /// Servers with their own PHP (sites say `php: "bundled"`), not the PHP page's php-cgi pools.
    pub fn own_php(self) -> bool {
        crate::servers::server::get(self).and_then(|s| s.web()).is_some_and(|w| w.own_php())
    }

    pub fn name(self) -> &'static str {
        match self {
            Runtime::Php => "PHP",
            Runtime::Node => "Node.js",
            Runtime::Java => "Java",
            Runtime::Python => "Python",
            Runtime::Kotlin => "Kotlin",
            Runtime::Gradle => "Gradle",
            Runtime::Flutter => "Flutter",
            Runtime::Rust => "Rust",
            Runtime::Go => "Go",
            Runtime::Nginx => "Nginx",
            Runtime::Apache => "Apache",
            Runtime::FrankenPHP => "FrankenPHP",
            Runtime::OpenLiteSpeed => "OpenLiteSpeed",
            Runtime::MariaDB => "MariaDB",
            Runtime::MySQL => "MySQL",
            Runtime::PostgreSQL => "PostgreSQL",
            Runtime::MongoDB => "MongoDB",
            Runtime::Redis => "Redis",
            Runtime::Meilisearch => "Meilisearch",
            Runtime::Typesense => "Typesense",
            Runtime::RustFS => "RustFS",
            Runtime::MinIO => "MinIO",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Runtime::Php => "php",
            Runtime::Node => "node",
            Runtime::Java => "java",
            Runtime::Python => "python",
            Runtime::Kotlin => "kotlin",
            Runtime::Gradle => "gradle",
            Runtime::Flutter => "flutter",
            Runtime::Rust => "rust",
            Runtime::Go => "go",
            Runtime::Nginx => "nginx",
            Runtime::Apache => "apache",
            Runtime::FrankenPHP => "frankenphp",
            Runtime::OpenLiteSpeed => "openlitespeed",
            Runtime::MariaDB => "mariadb",
            Runtime::MySQL => "mysql",
            Runtime::PostgreSQL => "postgresql",
            Runtime::MongoDB => "mongodb",
            Runtime::Redis => "redis",
            Runtime::Meilisearch => "meilisearch",
            Runtime::Typesense => "typesense",
            Runtime::RustFS => "rustfs",
            Runtime::MinIO => "minio",
        }
    }

    /// Main executable, relative to the install folder.
    pub fn exe_name(self) -> &'static str {
        match self {
            Runtime::Php => "php.exe",
            Runtime::Node => "node.exe",
            Runtime::Java => "bin\\java.exe",
            Runtime::Python => "python.exe",
            Runtime::Kotlin => "bin\\kotlinc.bat",
            Runtime::Gradle => "bin\\gradle.bat",
            Runtime::Flutter => "bin\\flutter.bat",
            Runtime::Rust => "bin\\cargo.exe",
            Runtime::Go => "bin\\go.exe",
            Runtime::Nginx => "nginx.exe",
            Runtime::Apache => "bin\\httpd.exe",
            Runtime::FrankenPHP => "frankenphp.exe",
            // Not a Windows exe: OpenLiteSpeed lives in WSL (never looked up on disk).
            Runtime::OpenLiteSpeed | Runtime::Redis | Runtime::Typesense => "",
            Runtime::MariaDB => "bin\\mariadbd.exe",
            Runtime::MySQL => "bin\\mysqld.exe",
            Runtime::PostgreSQL => "bin\\postgres.exe",
            Runtime::MongoDB => "bin\\mongod.exe",
            Runtime::Meilisearch => "meilisearch.exe",
            Runtime::RustFS => "rustfs.exe",
            Runtime::MinIO => "silo.exe",
        }
    }

    /// Folder (relative to the install folder) that goes on PATH.
    pub fn bin_subdir(self) -> &'static str {
        match self {
            Runtime::Php | Runtime::Node | Runtime::Python | Runtime::Nginx | Runtime::FrankenPHP | Runtime::OpenLiteSpeed | Runtime::Redis | Runtime::Meilisearch | Runtime::Typesense | Runtime::RustFS | Runtime::MinIO => "",
            Runtime::Java | Runtime::Kotlin | Runtime::Gradle | Runtime::Flutter | Runtime::Rust | Runtime::Go | Runtime::Apache | Runtime::MariaDB | Runtime::MySQL | Runtime::PostgreSQL | Runtime::MongoDB => "bin",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct RemoteVersion {
    pub version: String,
    pub url: String,
    /// Extra info shown in the UI (e.g. "LTS (Jod)", "NTS x64 vs17").
    pub label: String,
    /// Node only: the npm version bundled with this release.
    pub npm: Option<String>,
    /// SHA-256 of the download, checked before extracting (when the source publishes one).
    pub sha256: Option<String>,
}

pub fn exe_path(rt: Runtime, version: &str) -> PathBuf {
    if rt == Runtime::Rust {
        return crate::rust::toolchain_dir(version).join(rt.exe_name());
    }
    paths::install_dir(rt, version).join(rt.exe_name())
}

/// The folder that goes on PATH for this version.
pub fn bin_dir(rt: Runtime, version: &str) -> PathBuf {
    if rt == Runtime::Rust {
        return crate::rust::cargo_bin(); // rustup's proxies: cargo, rustc, rustup
    }
    let dir = paths::install_dir(rt, version);
    match rt.bin_subdir() {
        "" => dir,
        sub => dir.join(sub),
    }
}

/// Parse "8.3.12" / "v22.1.0" / "21.0.5+11" into comparable numeric parts.
/// The version is padded to 6 parts so a `+build` suffix always compares last
/// (`27+35` < `27.0.1+1`).
pub fn version_key(v: &str) -> Vec<u64> {
    let nums = |s: &str| -> Vec<u64> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect()
    };
    let (version, build) = v.trim_start_matches('v').split_once('+').unwrap_or((v.trim_start_matches('v'), ""));
    let mut key = nums(version);
    key.resize(key.len().max(6), 0);
    key.extend(nums(build));
    key
}

/// A folder in `versions\<runtime>` that is an install: not one still being extracted
/// (`.tmp-<version>`) or half deleted (`<version>.removing`, see `paths::remove_folder`).
fn is_install_folder(name: &str) -> bool {
    !name.starts_with('.') && !name.ends_with(".removing")
}

/// Versions installed on disk, newest first.
pub fn installed_versions(rt: Runtime) -> Vec<String> {
    if rt == Runtime::Rust {
        return crate::rust::installed_channels();
    }
    if let Some(wsl) = crate::servers::server::get(rt).and_then(|s| s.wsl()) {
        return (wsl.installed_version)().into_iter().collect();
    }
    let mut out: Vec<String> = fs::read_dir(paths::versions_dir(rt))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(rt.exe_name()).is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| is_install_folder(name))
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
    out
}

pub(crate) fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(concat!("Essenv/", env!("CARGO_PKG_VERSION")))
        .timeout(None)
        .build()?)
}

/// A client for a server on this PC. Never through a proxy: reqwest follows `HTTP_PROXY` for
/// 127.0.0.1 too, which breaks the call and gives the proxy the server's key.
pub(crate) fn local_http() -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder().no_proxy()
}

/// Fetch the list of versions available for download.
pub fn fetch_remote(rt: Runtime) -> Result<Vec<RemoteVersion>> {
    match rt {
        Runtime::Php => fetch_php(),
        Runtime::Node => fetch_node(),
        Runtime::Java => fetch_java(),
        Runtime::Python => fetch_python(),
        Runtime::Kotlin => fetch_kotlin(),
        Runtime::Gradle => fetch_gradle(),
        Runtime::Flutter => crate::flutter::fetch_releases(),
        Runtime::Rust => crate::rust::remote_versions(),
        Runtime::Go => crate::go::fetch_versions(),
        Runtime::Nginx => crate::servers::nginx::fetch_versions(),
        Runtime::Apache => crate::servers::apache::fetch_versions(),
        Runtime::FrankenPHP => crate::servers::frankenphp::fetch_versions(),
        Runtime::OpenLiteSpeed => bail!("OpenLiteSpeed is installed in WSL from its own page"),
        Runtime::MariaDB => crate::servers::mysqld::fetch_mariadb_versions(),
        Runtime::MySQL => crate::servers::mysqld::fetch_mysql_versions(),
        Runtime::PostgreSQL => crate::servers::postgres::fetch_versions(),
        Runtime::MongoDB => crate::servers::mongo::fetch_versions(),
        Runtime::Redis => crate::servers::redis::fetch_versions(),
        Runtime::Meilisearch => crate::servers::meilisearch::fetch_versions(),
        Runtime::Typesense => crate::servers::typesense::fetch_versions(),
        Runtime::RustFS | Runtime::MinIO => crate::servers::objstore::fetch_versions(rt),
    }
}

/// Tag names of a GitHub repository (all pages, fetched in parallel), cached for 30 minutes so
/// Essenv stays far below GitHub's anonymous rate limit (60 requests per hour).
pub fn github_tags(repo: &str, max_pages: u32) -> Result<Vec<String>> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<HashMap<String, (Instant, Vec<String>)>>> = Mutex::new(None);
    if let Some((at, tags)) = CACHE.lock().unwrap().as_ref().and_then(|c| c.get(repo)) {
        if at.elapsed() < Duration::from_secs(30 * 60) {
            return Ok(tags.clone());
        }
    }
    let client = http()?;
    let pages: Vec<Result<Vec<String>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (1..=max_pages)
            .map(|page| {
                let client = &client;
                scope.spawn(move || -> Result<Vec<String>> {
                    let url = format!("https://api.github.com/repos/{repo}/tags?per_page=100&page={page}");
                    let tags: Vec<serde_json::Value> = client.get(url).send()?.error_for_status()?.json()?;
                    Ok(tags.iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect())
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Ok(Vec::new()))).collect()
    });
    let mut tags = Vec::new();
    for page in pages {
        tags.extend(page?);
    }
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(repo.to_string(), (Instant::now(), tags.clone()));
    Ok(tags)
}

/// Kotlin compiler releases from JetBrains' GitHub (stable only: RC / Beta skipped).
fn fetch_kotlin() -> Result<Vec<RemoteVersion>> {
    let mut out: Vec<RemoteVersion> = github_tags("JetBrains/kotlin", 10)?
        .into_iter()
        .filter_map(|t| {
            let v = t.strip_prefix('v')?;
            (v.split('.').count() == 3 && v.chars().all(|c| c.is_ascii_digit() || c == '.')).then(|| v.to_string())
        })
        .map(|v| RemoteVersion {
            url: format!("https://github.com/JetBrains/kotlin/releases/download/v{v}/kotlin-compiler-{v}.zip"),
            label: String::new(), // the UI shows the source ("JetBrains")
            npm: None,
            sha256: None, // published next to the zip; checked at install time
            version: v,
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    out.dedup_by(|a, b| a.version == b.version);
    Ok(out)
}

/// Gradle distributions from Gradle's own versions list (stable only: snapshots, nightlies, RC and
/// milestones skipped). Each entry carries the sha256 of its `-bin.zip`.
fn fetch_gradle() -> Result<Vec<RemoteVersion>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        version: String,
        snapshot: bool,
        nightly: bool,
        release_nightly: bool,
        broken: bool,
        rc_for: String,
        milestone_for: String,
        download_url: String,
        checksum: Option<String>,
    }
    let all: Vec<Entry> = http()?
        .get("https://services.gradle.org/versions/all")
        .send()?
        .error_for_status()?
        .json()
        .context("reading Gradle's version list")?;
    let mut out: Vec<RemoteVersion> = all
        .into_iter()
        .filter(|e| !(e.snapshot || e.nightly || e.release_nightly || e.broken))
        .filter(|e| e.rc_for.is_empty() && e.milestone_for.is_empty())
        .filter(|e| crate::validate::is_version(&e.version) && e.version.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .map(|e| RemoteVersion {
            version: e.version,
            url: e.download_url,
            label: String::new(), // the UI shows the source ("Gradle")
            npm: None,
            sha256: e.checksum.filter(|c| !c.is_empty()),
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    Ok(out)
}

/// Portable CPython builds (python-build-standalone, the builds uv uses), listed from uv's
/// download metadata: every release for Windows x64, with checksums.
fn fetch_python() -> Result<Vec<RemoteVersion>> {
    const META: &str = "https://raw.githubusercontent.com/astral-sh/uv/main/crates/uv-python-managed/download-metadata.json";
    let meta: serde_json::Map<String, serde_json::Value> = http()?.get(META).send()?.error_for_status()?.json()?;
    let mut out: Vec<RemoteVersion> = meta
        .values()
        .filter(|v| {
            v["name"] == "cpython"
                && v["os"] == "windows"
                && v["arch"]["family"] == "x86_64"
                && v["variant"].is_null() // not free-threaded / debug builds
                && v["prerelease"].as_str().unwrap_or("").is_empty()
                // Older builds are .tar.zst with a different layout; "install_only" .tar.gz is ready to use.
                && v["url"].as_str().is_some_and(|u| u.contains("install_only") && u.ends_with(".tar.gz"))
        })
        .filter_map(|v| {
            let version = format!("{}.{}.{}", v["major"].as_u64()?, v["minor"].as_u64()?, v["patch"].as_u64()?);
            Some(RemoteVersion {
                version,
                url: v["url"].as_str()?.to_string(),
                label: format!("build {}", v["build"].as_str().unwrap_or("?")),
                npm: None,
                sha256: v["sha256"].as_str().map(str::to_string),
            })
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    out.dedup_by(|a, b| a.version == b.version);
    Ok(out)
}

fn fetch_php() -> Result<Vec<RemoteVersion>> {
    let mut out = fetch_php_current()?;
    // Older releases live in the archive folder. Optional: the current list is enough to work.
    if let Ok(archived) = fetch_php_archive() {
        for r in archived {
            if !out.iter().any(|o| o.version == r.version) {
                out.push(r);
            }
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    Ok(out)
}

/// Every non-thread-safe x64 zip in windows.php.net's archive folder.
fn fetch_php_archive() -> Result<Vec<RemoteVersion>> {
    const BASE: &str = "https://downloads.php.net/~windows/releases/archives/";
    let html = http()?.get(BASE).send()?.error_for_status()?.text()?;
    let mut out: Vec<RemoteVersion> = Vec::new();
    // Links look like href="php-8.3.1-nts-Win32-vs16-x64.zip".
    for part in html.split("href=\"").skip(1) {
        let Some(file) = part.split('"').next() else { continue };
        let Some(rest) = file.strip_prefix("php-") else { continue };
        let Some((version, build)) = rest.split_once("-nts-Win32-") else { continue };
        let Some(compiler) = build.strip_suffix("-x64.zip") else { continue };
        if !version.chars().all(|c| c.is_ascii_digit() || c == '.') || out.iter().any(|o| o.version == version) {
            continue;
        }
        out.push(RemoteVersion {
            version: version.to_string(),
            url: format!("{BASE}{file}"),
            label: format!("NTS {} X64", compiler.to_uppercase()),
            npm: None,
            sha256: None,
        });
    }
    Ok(out)
}

fn fetch_php_current() -> Result<Vec<RemoteVersion>> {
    // Lists the latest release of every supported branch, with Windows zip paths.
    let json: serde_json::Value = http()?
        .get("https://windows.php.net/downloads/releases/releases.json")
        .send()?
        .error_for_status()?
        .json()?;
    let obj = json.as_object().ok_or_else(|| anyhow!("unexpected releases.json format"))?;

    let mut out = Vec::new();
    for branch in obj.values() {
        let Some(version) = branch.get("version").and_then(|v| v.as_str()) else {
            continue;
        };
        // Pick the non-thread-safe x64 build (what php-cgi / the built-in server use).
        let Some((key, build)) = branch
            .as_object()
            .into_iter()
            .flatten()
            .find(|(k, _)| k.starts_with("nts-") && k.ends_with("-x64"))
        else {
            continue;
        };
        let Some(path) = build.pointer("/zip/path").and_then(|p| p.as_str()) else {
            continue;
        };
        out.push(RemoteVersion {
            version: version.to_string(),
            url: format!("https://windows.php.net/downloads/releases/{path}"),
            label: key.replace('-', " ").to_uppercase(),
            npm: None,
            sha256: None,
        });
    }
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    Ok(out)
}

#[derive(Deserialize)]
struct NodeRelease {
    version: String,
    lts: serde_json::Value,
    files: Vec<String>,
    npm: Option<String>,
}

fn fetch_node() -> Result<Vec<RemoteVersion>> {
    let releases: Vec<NodeRelease> = http()?
        .get("https://nodejs.org/dist/index.json")
        .send()?
        .error_for_status()?
        .json()?;

    // Every stable release with a Windows zip, newest first. The UI can narrow it to one per major.
    let mut out = Vec::new();
    for r in releases {
        // Skip prereleases (e.g. 27.0.0-alpha) and builds without a Windows zip.
        if r.version.contains('-') || !r.files.iter().any(|f| f == "win-x64-zip") {
            continue;
        }
        let v = r.version.trim_start_matches('v').to_string();
        let label = match r.lts.as_str() {
            Some(name) => format!("LTS ({name})"),
            None => "Current".to_string(),
        };
        out.push(RemoteVersion {
            url: format!("https://nodejs.org/dist/v{v}/node-v{v}-win-x64.zip"),
            version: v,
            label,
            npm: r.npm,
            sha256: None,
        });
    }
    Ok(out)
}

#[derive(Deserialize)]
struct JavaReleases {
    available_releases: Vec<u32>,
    available_lts_releases: Vec<u32>,
}

#[derive(Deserialize)]
struct JavaAsset {
    binaries: Vec<JavaBinary>,
    release_name: String,
}

#[derive(Deserialize)]
struct JavaBinary {
    package: JavaPackage,
}

#[derive(Deserialize)]
struct JavaPackage {
    link: String,
}

/// Eclipse Temurin JDK builds from Adoptium: every GA release of every Java version, newest first.
fn fetch_java() -> Result<Vec<RemoteVersion>> {
    const API: &str = "https://api.adoptium.net/v3";
    let client = http()?;
    let info: JavaReleases = client
        .get(format!("{API}/info/available_releases"))
        .send()?
        .error_for_status()?
        .json()?;

    // One request per Java version, run in parallel.
    let per_feature: Vec<Result<Vec<RemoteVersion>>> = std::thread::scope(|s| {
        let handles: Vec<_> = info
            .available_releases
            .iter()
            .map(|&feature| {
                let client = &client;
                let lts = info.available_lts_releases.contains(&feature);
                s.spawn(move || -> Result<Vec<RemoteVersion>> {
                    let url = format!(
                        "{API}/assets/feature_releases/{feature}/ga?architecture=x64&os=windows&image_type=jdk&jvm_impl=hotspot&vendor=eclipse&page_size=20&sort_order=DESC"
                    );
                    // At most 20 per page, whatever `page_size` asks for.
                    let mut assets: Vec<JavaAsset> = Vec::new();
                    for page in 0..50 {
                        let resp = client.get(format!("{url}&page={page}")).send()?;
                        if resp.status() == reqwest::StatusCode::NOT_FOUND {
                            break; // past the last page, or no Windows build for this version
                        }
                        let found: Vec<JavaAsset> = resp.error_for_status()?.json()?;
                        let last = found.len() < 20;
                        assets.extend(found);
                        if last {
                            break;
                        }
                    }
                    Ok(assets
                        .into_iter()
                        .filter_map(|a| {
                            let link = a.binaries.into_iter().map(|b| b.package.link).find(|l| l.ends_with(".zip"))?;
                            Some(RemoteVersion {
                                version: java_version(&a.release_name),
                                url: link,
                                label: if lts { "LTS".into() } else { String::new() },
                                npm: None,
                                sha256: None,
                            })
                        })
                        .collect())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err(anyhow!("thread panicked"))))
            .collect()
    });

    let mut out = Vec::new();
    for r in per_feature {
        out.extend(r?);
    }
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    Ok(out)
}

/// Release name to version: `jdk-21.0.5+11` -> `21.0.5+11`, `jdk8u345-b01` -> `8.0.345+1`.
fn java_version(release_name: &str) -> String {
    if let Some(rest) = release_name.strip_prefix("jdk8u") {
        let (update, build) = rest.split_once("-b").unwrap_or((rest, "0"));
        return format!("8.0.{update}+{}", build.trim_start_matches('0').parse::<u32>().unwrap_or(0));
    }
    release_name.trim_start_matches("jdk-").to_string()
}

/// What an install is doing, for the progress bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum InstallPhase {
    /// `done` / `total` are bytes.
    Download,
    /// `done` / `total` are files.
    Extract,
}

/// Download and extract a version. `progress(phase, done, total)` reports the download (bytes) and
/// the extraction (files); `cancelled()` is checked between chunks and files. A failed or cancelled
/// install leaves no download or half-extracted folder behind.
pub fn install(
    rt: Runtime,
    remote: &RemoteVersion,
    mut progress: impl FnMut(InstallPhase, u64, Option<u64>),
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let file_name = remote.url.rsplit('/').next().unwrap_or("download.zip").to_string();
    let zip_path = paths::downloads_dir().join(&file_name);
    let tmp = paths::versions_dir(rt).join(format!(".tmp-{}", remote.version));
    let result = install_inner(rt, remote, &zip_path, &tmp, &mut progress, cancelled);
    if result.is_err() {
        let _ = fs::remove_file(&zip_path);
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}

fn install_inner(
    rt: Runtime,
    remote: &RemoteVersion,
    zip_path: &Path,
    tmp: &Path,
    progress: &mut impl FnMut(InstallPhase, u64, Option<u64>),
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let file_name = zip_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if rt == Runtime::Rust {
        bail!("Rust toolchains are installed with rustup (Rust → Versions)");
    }
    let target = paths::install_dir(rt, &remote.version);
    if target.join(rt.exe_name()).is_file() {
        bail!("{} {} is already installed", rt.name(), remote.version);
    }
    tracing::info!("installing {} {} from {}", rt.name(), remote.version, remote.url);

    // MongoDB: only mongod.exe out of the zip (52 of its 996 MB; the rest is debug symbols), plus
    // the shared mongosh.
    if rt == Runtime::MongoDB {
        let _ = fs::remove_dir_all(tmp);
        fs::create_dir_all(tmp.join("bin"))?;
        crate::servers::mongo::download_mongod(&remote.url, &tmp.join(rt.exe_name()), &mut |done, total| progress(InstallPhase::Download, done, total), cancelled)?;
        crate::servers::mongo::ensure_mongosh(&mut |done, total| progress(InstallPhase::Download, done, total), cancelled)?;
        fs::rename(tmp, &target).context("moving mongod.exe into place")?;
        tracing::info!("installed {} {}", rt.name(), remote.version);
        return Ok(());
    }

    // 1. Download
    fs::create_dir_all(paths::downloads_dir())?;
    {
        let mut resp = http()?
            .get(&remote.url)
            .send()?
            .error_for_status()
            .with_context(|| format!("downloading {}", remote.url))?;
        let total = resp.content_length();
        let mut file = File::create(zip_path)?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        loop {
            if cancelled() {
                bail!("Cancelled");
            }
            let n = resp.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            done += n as u64;
            progress(InstallPhase::Download, done, total);
        }
    }

    // 2. Verify the checksum when the source publishes one (in the version list, or as <url>.sha256).
    let published = match (&remote.sha256, rt) {
        (Some(s), _) => Some(s.clone()),
        (None, Runtime::Kotlin) => http()?
            .get(format!("{}.sha256", remote.url))
            .send()
            .ok()
            .filter(|r| r.status().is_success())
            .and_then(|r| r.text().ok())
            .and_then(|t| t.split_whitespace().next().map(str::to_string)),
        _ => None,
    };
    {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        std::io::copy(&mut File::open(zip_path)?, &mut hasher)?;
        let actual: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        match &published {
            Some(expected) if !actual.eq_ignore_ascii_case(expected) => bail!("Checksum mismatch for {file_name}: the download is damaged, try again"),
            Some(_) => {}
            // Nothing to check against (Nginx, MySQL): logged, so the file can be compared later.
            None => tracing::info!("{file_name}: no published checksum, sha256 {actual}"),
        }
    }

    // 3. Extract into a temp folder, then move into place.
    let _ = fs::remove_dir_all(tmp);
    fs::create_dir_all(tmp)?;
    if file_name.ends_with(".exe") {
        // A single exe (Meilisearch): it is the whole version.
        fs::copy(zip_path, tmp.join(rt.exe_name())).context("copying the exe into place")?;
    } else if file_name.ends_with(".tar.gz") || file_name.ends_with(".tgz") {
        let gz = flate2::read::GzDecoder::new(File::open(zip_path)?);
        tar::Archive::new(gz).unpack(tmp).context("extracting archive")?;
    } else {
        extract_zip(zip_path, tmp, progress, cancelled, &|p| skipped_entry(rt, p))?;
    }

    // Node / JDK / Python archives contain a single top-level folder; PHP zips don't. Apache Lounge's
    // has Apache24 next to readme files.
    let root = match rt {
        Runtime::Apache if tmp.join("Apache24").is_dir() => tmp.join("Apache24"),
        _ => single_subdir(tmp)?.unwrap_or_else(|| tmp.to_path_buf()),
    };
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(&root, &target).context("moving extracted files into place")?;
    let _ = fs::remove_dir_all(tmp);
    let _ = fs::remove_file(zip_path);

    if rt == Runtime::Php {
        setup_php_ini(&target)?;
    }
    if rt == Runtime::Python {
        crate::python::ensure_pip_shims(&remote.version)?;
    }
    tracing::info!("installed {} {}", rt.name(), remote.version);
    Ok(())
}

/// Extract file by file so a big archive (Flutter: 1.8 GB) shows progress and can be cancelled.
/// Entries with unsafe paths (`..`, absolute) are skipped, like `ZipArchive::extract` does.
fn extract_zip(
    zip_path: &Path,
    dest: &Path,
    progress: &mut impl FnMut(InstallPhase, u64, Option<u64>),
    cancelled: &dyn Fn() -> bool,
    skip: &dyn Fn(&Path) -> bool,
) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(zip_path)?)?;
    let total = archive.len() as u64;
    for i in 0..archive.len() {
        if cancelled() {
            bail!("Cancelled");
        }
        let mut entry = archive.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else { continue };
        if skip(&rel) {
            continue;
        }
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = File::create(&out).with_context(|| format!("extracting {}", out.display()))?;
            std::io::copy(&mut entry, &mut file)?;
        }
        progress(InstallPhase::Extract, i as u64 + 1, Some(total));
    }
    Ok(())
}

/// Parts of an archive Essenv does not need. EDB's PostgreSQL zip: pgAdmin (Essenv's comes from
/// PyPI), StackBuilder (an installer for add-ons) and the HTML manual.
fn skipped_entry(rt: Runtime, rel: &Path) -> bool {
    rt == Runtime::PostgreSQL
        && rel.components().nth(1).is_some_and(|c| matches!(c.as_os_str().to_str(), Some("pgAdmin 4" | "StackBuilder" | "doc")))
}

fn single_subdir(dir: &Path) -> Result<Option<PathBuf>> {
    let entries: Vec<_> = fs::read_dir(dir)?.flatten().collect();
    if entries.len() == 1 && entries[0].path().is_dir() {
        Ok(Some(entries[0].path()))
    } else {
        Ok(None)
    }
}

/// Create php.ini from php.ini-development with the extension dir and common extensions enabled.
fn setup_php_ini(dir: &Path) -> Result<()> {
    let ini = dir.join("php.ini");
    let template = dir.join("php.ini-development");
    if ini.exists() || !template.exists() {
        return Ok(());
    }
    let content = fs::read_to_string(&template)?;
    fs::write(ini, php_ini(&content, |dll| dir.join("ext").join(dll).exists()))?;
    Ok(())
}

/// php.ini-development with the lines Essenv wants uncommented. Their form differs per PHP version:
/// `; extension_dir` with a space up to 7.2, `php_curl.dll` instead of `curl` before 7.2, `gd2` before 8.
fn php_ini(template: &str, has_dll: impl Fn(&str) -> bool) -> String {
    const EXTENSIONS: &[&str] = &[
        "curl", "fileinfo", "gd", "gd2", "intl", "mbstring", "mysqli", "openssl", "pdo_mysql",
        "pdo_sqlite", "sqlite3", "zip",
    ];
    let wanted = |setting: &str| {
        if setting == "extension_dir = \"ext\"" {
            return true;
        }
        let Some(value) = setting.strip_prefix("extension=") else { return false };
        let name = value.strip_prefix("php_").and_then(|v| v.strip_suffix(".dll")).unwrap_or(value);
        EXTENSIONS.contains(&name) && has_dll(&format!("php_{name}.dll"))
    };
    let lines: Vec<&str> = template
        .lines()
        .map(|line| line.trim().strip_prefix(';').map(str::trim).filter(|s| wanted(s)).unwrap_or(line))
        .collect();
    lines.join("\r\n")
}

pub fn uninstall(rt: Runtime, version: &str) -> Result<()> {
    if rt == Runtime::Rust {
        bail!("Rust toolchains are removed with rustup (Rust → Versions)");
    }
    let dir = paths::install_dir(rt, version);
    tracing::info!("uninstalling {} {version}", rt.name());
    // Refused as a whole while a program runs from it: never half deleted.
    paths::remove_folder(&dir)?;
    // mongosh is shared by the MongoDB versions: it goes with the last one.
    if rt == Runtime::MongoDB && installed_versions(rt).is_empty() {
        crate::servers::mongo::remove_mongosh()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_and_half_deleted_folders_are_not_versions() {
        assert!(is_install_folder("26.13.1") && is_install_folder("17.0.21.1+2"));
        assert!(!is_install_folder(".tmp-26.13.1"));
        assert!(!is_install_folder("26.13.1.removing"));
    }

    #[test]
    fn extract_reports_progress_and_stops_on_cancel() {
        let dir = std::env::temp_dir().join("essenv-extract-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("a.zip");
        {
            let mut w = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            for name in ["top/a.txt", "top/sub/b.txt", "top/c.txt", "../evil.txt"] {
                w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                w.write_all(b"x").unwrap();
            }
            w.finish().unwrap();
        }
        let mut seen = Vec::new();
        extract_zip(&zip_path, &dir.join("out"), &mut |_, d, t| seen.push((d, t)), &|| false, &|_| false).unwrap();
        assert!(dir.join("out/top/sub/b.txt").is_file());
        assert!(!dir.join("evil.txt").exists(), "unsafe paths are skipped");
        assert_eq!(seen.last(), Some(&(3, Some(4))));

        let calls = std::cell::Cell::new(0);
        let cancel = || {
            calls.set(calls.get() + 1);
            calls.get() > 1
        };
        let err = extract_zip(&zip_path, &dir.join("out2"), &mut |_, _, _| {}, &cancel, &|_| false).unwrap_err();
        assert_eq!(err.to_string(), "Cancelled");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_ordering() {
        assert!(version_key("8.10.0") > version_key("8.9.12"));
        assert_eq!(version_key("v22.1.0"), vec![22, 1, 0, 0, 0, 0]);
        assert!(version_key("27.0.1.0.2+1") > version_key("27+35"));
        assert!(version_key("21.0.5+11") > version_key("21.0.5+9"));
    }

    #[test]
    #[ignore = "network"]
    fn remote_lists() {
        // OpenLiteSpeed has no list: its page installs it in WSL.
        for rt in Runtime::ALL.into_iter().filter(|&rt| rt != Runtime::OpenLiteSpeed) {
            let list = fetch_remote(rt).unwrap_or_else(|e| panic!("{}: {e:#}", rt.name()));
            assert!(!list.is_empty(), "{}", rt.name());
            for r in list.iter().take(4) {
                println!("{} {} {} {}", rt.name(), r.version, r.label, r.url);
            }
        }
    }

    #[test]
    #[ignore = "network, downloads ~60MB"]
    fn install_roundtrip() {
        // The small ones; the e2e starts the big downloads and cancels them.
        for rt in [Runtime::Php, Runtime::Node] {
            let rv = fetch_remote(rt).unwrap().into_iter().nth(1).unwrap();
            let fresh = !exe_path(rt, &rv.version).exists();
            if fresh {
                install(rt, &rv, |_, _, _| {}, &|| false).unwrap();
            }
            let out = crate::proc::command(exe_path(rt, &rv.version)).arg(if rt == Runtime::Php { "-m" } else { "-v" }).output().unwrap();
            println!("{} {} ->
{}", rt.name(), rv.version, String::from_utf8_lossy(&out.stdout));
            let listed = installed_versions(rt).contains(&rv.version);
            // Before the checks: a failed one leaves nothing behind.
            if fresh {
                uninstall(rt, &rv.version).unwrap();
            }
            assert!(out.status.success() && listed, "{} {}", rt.name(), rv.version);
        }
    }
}

#[cfg(test)]
mod java_live {
    #[test]
    #[ignore = "network"]
    fn java_list() {
        let list = super::fetch_java().unwrap();
        println!("count {}", list.len());
        for r in list.iter().take(3).chain(list.iter().rev().take(2)) {
            println!("{} [{}] {}", r.version, r.label, r.url);
        }
        assert!(list.iter().any(|r| r.version.starts_with("21.")));
        assert_eq!(super::java_version("jdk8u345-b01"), "8.0.345+1");
        assert_eq!(super::java_version("jdk-27.0.1.0.2+1"), "27.0.1.0.2+1");
    }
}

#[cfg(test)]
mod php_live {
    #[test]
    #[ignore = "network"]
    fn php_list() {
        let list = super::fetch_php().unwrap();
        println!("count {}", list.len());
        for r in list.iter().take(3).chain(list.iter().rev().take(2)) {
            println!("{} [{}] {}", r.version, r.label, r.url);
        }
        assert!(list.iter().any(|r| r.version == "8.3.1"));
    }
}

#[cfg(test)]
mod python_live {
    #[test]
    #[ignore = "network"]
    fn python_list() {
        let list = super::fetch_python().unwrap();
        println!("count {}", list.len());
        for r in list.iter().take(3).chain(list.iter().rev().take(1)) {
            println!("{} [{}] sha={} {}", r.version, r.label, r.sha256.is_some(), r.url);
        }
        assert!(list.iter().all(|r| r.url.ends_with(".tar.gz")));
    }
}

#[cfg(test)]
mod python_install_live {
    use super::*;

    #[test]
    #[ignore = "network; installs and removes a Python version (no PATH / default change)"]
    fn python_install_roundtrip() {
        let rv = fetch_python().unwrap().into_iter().find(|r| r.version.starts_with("3.12.")).unwrap();
        let fresh = !exe_path(Runtime::Python, &rv.version).exists();
        if fresh {
            install(Runtime::Python, &rv, |_, _, _| {}, &|| false).unwrap();
        }
        let py = exe_path(Runtime::Python, &rv.version);
        let v = crate::proc::command(&py).arg("--version").output().unwrap();
        let pip = crate::proc::command(&py).args(["-m", "pip", "--version"]).output().unwrap();
        let scripts = paths::install_dir(Runtime::Python, &rv.version).join("Scripts").is_dir();
        println!("{} | {} | Scripts dir: {scripts}", String::from_utf8_lossy(&v.stdout).trim(), String::from_utf8_lossy(&pip.stdout).trim());
        if fresh {
            uninstall(Runtime::Python, &rv.version).unwrap();
        }
        assert!(v.status.success() && pip.status.success());
    }
}

#[cfg(test)]
mod kotlin_live {
    #[test]
    #[ignore = "network"]
    fn kotlin_list() {
        let t = std::time::Instant::now();
        let list = super::fetch_kotlin().unwrap();
        println!("count {} in {:?}", list.len(), t.elapsed());
        for r in list.iter().take(3).chain(list.iter().rev().take(2)) {
            println!("{} {}", r.version, r.url);
        }
        assert!(list.iter().all(|r| !r.version.contains('-')));
    }
}

#[cfg(test)]
mod gradle_live {
    #[test]
    #[ignore = "network"]
    fn gradle_list() {
        let list = super::fetch_gradle().unwrap();
        println!("{} versions, newest {:?}", list.len(), list.iter().take(5).map(|r| &r.version).collect::<Vec<_>>());
        assert!(list.len() > 100);
        assert!(list.iter().all(|r| r.sha256.is_some() && r.url.starts_with("https://services.gradle.org/")));
    }
}

/// The real install, against a local HTTP server (no network): download, checksum, extract, move
/// into place, and the cleanup after a failure. Uses version 0.0.0 of Node in Essenv's folder.
#[cfg(test)]
mod install_tests {
    use super::*;
    use std::net::TcpListener;

    const VERSION: &str = "0.0.0";

    /// A zip with one top-level folder, like Node's (`node-v0.0.0-win-x64/node.exe`).
    fn node_zip() -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        for name in ["node-v0.0.0-win-x64/node.exe", "node-v0.0.0-win-x64/README.md"] {
            w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b"test").unwrap();
        }
        w.finish().unwrap();
        buf.into_inner()
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Serve `body` once; returns the URL.
    fn serve(body: Vec<u8>, name: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/{name}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut req = [0u8; 4096];
                let _ = s.read(&mut req);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        url
    }

    fn remote(url: String, sha: Option<String>) -> RemoteVersion {
        RemoteVersion { version: VERSION.into(), url, label: String::new(), npm: None, sha256: sha }
    }

    fn nothing_left(name: &str) {
        assert!(!paths::install_dir(Runtime::Node, VERSION).exists(), "install folder left behind");
        assert!(!paths::downloads_dir().join(name).exists(), "download left behind");
        assert!(!paths::versions_dir(Runtime::Node).join(format!(".tmp-{VERSION}")).exists(), "temp folder left behind");
    }

    /// The three cases share version 0.0.0, so they run one after the other.
    #[test]
    fn install_checks_the_download_and_cleans_up() {
        let _ = fs::remove_dir_all(paths::install_dir(Runtime::Node, VERSION));

        // A damaged download (wrong checksum) is refused and removed.
        let name = "essenv-test-bad.zip";
        let err = install(Runtime::Node, &remote(serve(node_zip(), name), Some("00".repeat(32))), |_, _, _| {}, &|| false).unwrap_err();
        assert!(err.to_string().contains("Checksum"), "{err}");
        nothing_left(name);

        // Cancelled during the download: nothing is kept.
        let name = "essenv-test-cancel.zip";
        let err = install(Runtime::Node, &remote(serve(node_zip(), name), None), |_, _, _| {}, &|| true).unwrap_err();
        assert_eq!(err.to_string(), "Cancelled");
        nothing_left(name);

        // A good download: the single top folder becomes the version folder, with progress for both phases.
        let name = "essenv-test-good.zip";
        let zip = node_zip();
        let mut phases = Vec::new();
        install(Runtime::Node, &remote(serve(zip.clone(), name), Some(sha256(&zip).to_uppercase())), |p, _, _| phases.push(p), &|| false).unwrap();
        assert!(exe_path(Runtime::Node, VERSION).is_file());
        assert!(phases.contains(&InstallPhase::Download) && phases.contains(&InstallPhase::Extract));
        assert!(installed_versions(Runtime::Node).contains(&VERSION.to_string()));
        assert!(!paths::downloads_dir().join(name).exists(), "the zip is deleted after the install");

        // Installing it again is refused; uninstall removes the folder.
        let again = install(Runtime::Node, &remote(serve(zip, name), None), |_, _, _| {}, &|| false).unwrap_err();
        assert!(again.to_string().contains("already installed"), "{again}");
        uninstall(Runtime::Node, VERSION).unwrap();
        nothing_left(name);
    }

    #[test]
    fn rust_toolchains_are_left_to_rustup() {
        assert!(install(Runtime::Rust, &remote("http://127.0.0.1:1/x.zip".into(), None), |_, _, _| {}, &|| false).is_err());
        assert!(uninstall(Runtime::Rust, "stable").is_err());
    }
}

#[cfg(test)]
mod php_ini_tests {
    use super::php_ini;

    #[test]
    fn every_php_version_gets_its_extensions() {
        let dlls = ["php_curl.dll", "php_gd.dll", "php_gd2.dll"];
        let ini = |template: &str| php_ini(template, |dll| dlls.contains(&dll));
        // 8, 7.4, 7.1.
        assert_eq!(ini(";extension_dir = \"ext\"\n;extension=curl\n;extension=gd\n;extension=ldap\n"), "extension_dir = \"ext\"\r\nextension=curl\r\nextension=gd\r\n;extension=ldap");
        assert_eq!(ini("; extension_dir = \"ext\"\n;extension=gd2\n;extension=intl"), "extension_dir = \"ext\"\r\nextension=gd2\r\n;extension=intl");
        assert_eq!(ini("; extension_dir = \"./\"\n;extension=php_curl.dll\n;extension=php_gd2.dll"), "; extension_dir = \"./\"\r\nextension=php_curl.dll\r\nextension=php_gd2.dll");
    }
}
