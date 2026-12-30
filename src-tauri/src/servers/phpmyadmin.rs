//! phpMyAdmin for MariaDB and MySQL: the official `-all-languages.zip` (newest from
//! phpmyadmin.net, sha256 checked) in `<data>\tools\phpmyadmin`, shared by every database. It runs
//! on a PHP version from the PHP page with PHP's built-in server (`php -n -S 127.0.0.1:<port>`,
//! only the extensions it needs), as the server `phpmyadmin@<database>`, so it ends with that
//! database's Stop and when Essenv closes. `config.inc.php` logs in as root by itself, reading the
//! port and password from its environment: the password is never written to disk.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use super::ServerSpec;
use crate::proc;
use crate::runtime::Runtime;
use crate::tasks::TaskCtx;

const VERSION_JSON: &str = "https://www.phpmyadmin.net/home_page/version.json";
/// Extensions phpMyAdmin uses (mysqli is required, the others are loaded when the version has them).
const EXTENSIONS: [&str; 5] = ["mysqli", "mbstring", "openssl", "zip", "sodium"];

/// `<data>\tools\phpmyadmin`.
pub fn dir() -> PathBuf {
    crate::paths::data_dir().join("tools").join("phpmyadmin")
}

fn version_file() -> PathBuf {
    dir().join("essenv-version.txt")
}

pub fn installed_version() -> Option<String> {
    std::fs::read_to_string(version_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && dir().join("index.php").is_file())
}

/// The server id phpMyAdmin runs as for a database (`phpmyadmin@mariadb`).
pub fn server_id(database: Runtime) -> String {
    format!("phpmyadmin@{}", database.slug())
}

/// The newest release: (version, zip url).
fn latest() -> Result<(String, String)> {
    let json: serde_json::Value = crate::runtime::http()?.get(VERSION_JSON).send()?.error_for_status()?.json().context("reading phpMyAdmin's version list")?;
    let version = json["version"].as_str().context("phpMyAdmin's version list has no version")?.to_string();
    if !crate::validate::is_version(&version) {
        bail!("unexpected phpMyAdmin version: {version}");
    }
    let url = format!("https://files.phpmyadmin.net/phpMyAdmin/{version}/phpMyAdmin-{version}-all-languages.zip");
    Ok((version, url))
}

/// Download the newest phpMyAdmin and put it in place (replacing an older one). Returns its version.
pub fn install(ctx: &TaskCtx) -> Result<String> {
    (ctx.log)("Looking up the newest phpMyAdmin...".into());
    let (version, url) = latest()?;
    let sums = crate::runtime::http()?.get(format!("{url}.sha256")).send()?.error_for_status()?.text()?;
    let sha = sums.split_whitespace().next().filter(|s| s.len() == 64).context("phpMyAdmin's .sha256 file is empty")?.to_string();
    std::fs::create_dir_all(crate::paths::downloads_dir())?;
    let zip = crate::paths::downloads_dir().join(format!("phpMyAdmin-{version}-all-languages.zip"));
    let tmp = dir().with_file_name(".phpmyadmin-tmp");
    let result = (|| -> Result<()> {
        crate::download::download(ctx, &url, &zip)?;
        crate::download::check_sha256(&zip, &sha)?;
        ctx.check()?;
        (ctx.log)("Extracting...".into());
        let _ = std::fs::remove_dir_all(&tmp);
        zip::ZipArchive::new(std::fs::File::open(&zip)?)?.extract(&tmp).context("extracting phpMyAdmin")?;
        let top = std::fs::read_dir(&tmp)?.flatten().find(|e| e.path().join("index.php").is_file()).map(|e| e.path()).context("the zip has no phpMyAdmin folder")?;
        if dir().exists() {
            crate::paths::remove_folder(&dir())?;
        }
        std::fs::rename(&top, dir()).context("moving phpMyAdmin into place")?;
        std::fs::create_dir_all(dir().join("tmp"))?;
        std::fs::write(dir().join("config.inc.php"), config_inc(&secret()))?;
        std::fs::write(version_file(), &version)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_dir_all(&tmp);
    result?;
    tracing::info!("installed phpMyAdmin {version}");
    (ctx.log)(format!("phpMyAdmin {version} is installed."));
    Ok(version)
}

/// 32 characters for `blowfish_secret` (phpMyAdmin wants one; with `auth_type config` it only signs
/// its own cookies).
fn secret() -> String {
    use sha2::{Digest, Sha256};
    let seed = format!("{:?}{}{}", std::time::SystemTime::now(), std::process::id(), crate::paths::data_dir().display());
    Sha256::digest(seed.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn config_inc(secret: &str) -> String {
    format!(
        r#"<?php
// Written by Essenv. phpMyAdmin is started from a database's page (MariaDB, MySQL), which passes
// that server's port and root password in the environment: the password is not stored here.
$cfg['blowfish_secret'] = '{secret}';
$i = 1;
$cfg['Servers'][$i]['verbose'] = (string) getenv('ESSENV_DB_NAME');
$cfg['Servers'][$i]['auth_type'] = 'config';
$cfg['Servers'][$i]['host'] = '127.0.0.1';
$cfg['Servers'][$i]['port'] = (string) getenv('ESSENV_DB_PORT');
$cfg['Servers'][$i]['user'] = 'root';
$cfg['Servers'][$i]['password'] = (string) getenv('ESSENV_DB_PASSWORD');
$cfg['Servers'][$i]['AllowNoPassword'] = true;
$cfg['TempDir'] = __DIR__ . '/tmp';
$cfg['VersionCheck'] = false;
$cfg['SendErrorReports'] = 'never';
"#
    )
}

/// The first free port of 8890-8989.
fn free_port() -> Result<u16> {
    (8890..8990).find(|p| super::ports::owner(*p).is_none()).context("no free port in 8890-8989 for phpMyAdmin")
}

/// phpMyAdmin for `database` (listening on `db_port`) on PHP `php`.
pub fn spec(database: Runtime, php: &str, db_port: u16, password: Option<String>) -> Result<ServerSpec> {
    let Some(version) = installed_version() else { bail!("phpMyAdmin is not installed") };
    let php_dir = crate::paths::install_dir(Runtime::Php, php);
    let ext = php_dir.join("ext");
    if !ext.join("php_mysqli.dll").is_file() {
        bail!("PHP {php} has no mysqli extension, which phpMyAdmin needs");
    }
    let port = free_port()?;
    let mut main = proc::command(php_dir.join("php.exe"));
    // -n: not the version's php.ini (the user's settings stay the user's); just what phpMyAdmin needs.
    main.arg("-n").arg("-d").arg(format!("extension_dir={}", ext.display()));
    for e in EXTENSIONS {
        if ext.join(format!("php_{e}.dll")).is_file() {
            main.arg("-d").arg(format!("extension={e}"));
        }
    }
    // phpMyAdmin 5.2 predates PHP 8.4: its deprecation notices are hidden, not shown on the pages.
    for (k, v) in [
        ("error_reporting", "E_ALL & ~E_DEPRECATED & ~E_USER_DEPRECATED"),
        ("display_errors", "0"),
        ("log_errors", "1"),
        ("memory_limit", "512M"),
        ("upload_max_filesize", "512M"),
        ("post_max_size", "512M"),
        ("max_execution_time", "600"),
    ] {
        main.arg("-d").arg(format!("{k}={v}"));
    }
    main.arg("-S").arg(format!("127.0.0.1:{port}")).arg("-t").arg(dir()).current_dir(dir());
    main.env("ESSENV_DB_PORT", db_port.to_string()).env("ESSENV_DB_NAME", database.name());
    match password {
        Some(p) => main.env("ESSENV_DB_PASSWORD", p),
        None => main.env_remove("ESSENV_DB_PASSWORD"),
    };
    Ok(ServerSpec { id: server_id(database), version, main, helpers: Vec::new(), ports: vec![port], stop: None, reported: false, log_file: None })
}

/// Delete phpMyAdmin (its runs must be stopped first).
pub fn remove() -> Result<()> {
    if dir().exists() {
        crate::paths::remove_folder(&dir())?;
    }
    tracing::info!("removed phpMyAdmin");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_logs_in_from_the_environment_only() {
        let c = config_inc("0123456789abcdef0123456789abcdef");
        assert!(c.contains("getenv('ESSENV_DB_PASSWORD')") && c.contains("getenv('ESSENV_DB_PORT')"));
        assert!(c.contains("'auth_type'] = 'config'") && c.contains("'AllowNoPassword'] = true"));
        assert!(c.contains("'0123456789abcdef0123456789abcdef'"));
    }

    #[test]
    fn the_secret_is_32_characters() {
        let s = secret();
        assert_eq!(s.len(), 32);
        assert!(s.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
