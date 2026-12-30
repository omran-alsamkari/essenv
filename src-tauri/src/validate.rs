//! Checks for values that come from the UI. The WebView is the least trusted part of the app,
//! so every command validates its arguments here before they reach paths, downloads or processes.
//! Failures are `Invalid`, which reaches the UI as an `ErrorKind::Validation` error.

use crate::error::Invalid;

/// A runtime version used as a folder name: "22.11.0", "21.0.5+11", "8.4.28".
/// Must start with a digit, use only `[0-9A-Za-z.+_-]`, contain no "..", and be short.
pub fn is_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.starts_with(|c: char| c.is_ascii_digit())
        && v.chars().all(|c| c.is_ascii_alphanumeric() || ".+_-".contains(c))
        && !v.contains("..")
}

pub fn version(v: &str) -> Result<(), Invalid> {
    if is_version(v) { Ok(()) } else { Err(Invalid(format!("'{v}' is not a valid version"))) }
}

/// A version of this runtime: a Rust toolchain may also be a channel (`stable`).
pub fn version_of(rt: crate::runtime::Runtime, v: &str) -> Result<(), Invalid> {
    if rt == crate::runtime::Runtime::Rust && crate::rust::valid_toolchain(v) { Ok(()) } else { version(v) }
}

/// Download URLs come from our own version lists, but pass through the UI: only accept HTTPS
/// links on the hosts those lists use.
const DOWNLOAD_HOSTS: &[&str] = &[
    "nodejs.org",
    "windows.php.net",
    "downloads.php.net",
    "github.com",
    "nginx.org",
    "www.apachelounge.com",
    "downloads.mariadb.org",
    "cdn.mysql.com",
    "get.enterprisedb.com",
    "fastdl.mongodb.org",
    "api.adoptium.net",
    "services.gradle.org",
    "go.dev",
    "storage.googleapis.com",
];

pub fn download_url(url: &str) -> Result<(), Invalid> {
    let parsed = reqwest::Url::parse(url).map_err(|_| Invalid(format!("'{url}' is not a valid URL")))?;
    let host_ok = parsed.host_str().is_some_and(|h| DOWNLOAD_HOSTS.contains(&h));
    if parsed.scheme() != "https" || !host_ok {
        return Err(Invalid(format!("Downloads from {} are not allowed", parsed.host_str().unwrap_or(url))));
    }
    Ok(())
}

/// A project folder: an existing absolute directory.
pub fn folder(path: &str) -> Result<(), Invalid> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() || !p.is_dir() {
        return Err(Invalid(format!("Folder not found: {path}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        for ok in ["22.11.0", "21.0.5+11", "8.4.28", "27+35", "3.13.18", "8.0.345+1"] {
            assert!(is_version(ok), "{ok}");
        }
        for bad in ["", "..", "..\\..\\x", "../x", "8.4/../../x", "C:\\Windows", "abc", "8.4 28", "1;del", &"9".repeat(65)] {
            assert!(!is_version(bad), "{bad}");
        }
    }

    #[test]
    fn a_rust_project_may_use_a_channel() {
        use crate::runtime::Runtime;
        for ok in ["stable", "nightly", "nightly-2026-12-01", "1.99.1"] {
            assert!(version_of(Runtime::Rust, ok).is_ok(), "{ok}");
        }
        assert!(version_of(Runtime::Rust, "../stable").is_err());
        assert!(version_of(Runtime::Node, "stable").is_err());
    }

    #[test]
    fn urls() {
        assert!(download_url("https://nodejs.org/dist/v22.0.0/node-v22.0.0-win-x64.zip").is_ok());
        assert!(download_url("https://github.com/astral-sh/python-build-standalone/releases/download/x.tar.gz").is_ok());
        assert!(download_url("https://services.gradle.org/distributions/gradle-9.9.3-bin.zip").is_ok());
        assert!(download_url("http://nodejs.org/x.zip").is_err());
        assert!(download_url("https://evil.example.com/x.zip").is_err());
        assert!(download_url("https://nodejs.org.evil.com/x.zip").is_err());
        assert!(download_url("file:///C:/Windows/x.zip").is_err());
    }
}
