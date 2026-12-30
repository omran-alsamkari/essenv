//! Essenv's own WSL distributions (`Essenv-OpenLiteSpeed`, `Essenv-Redis`): each made from Ubuntu
//! 24.04's official WSL image for one Linux-only server, with no systemd, root as the user and no
//! Windows PATH inside. Removing the server unregisters its distribution (everything inside goes);
//! the user's own distributions are never touched.
//!
//! Essenv reaches a distribution's files through `\\wsl$\<name>` and runs commands in it as root.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};

use crate::tasks::TaskCtx;

const UBUNTU: &str = "https://releases.ubuntu.com/noble/";

/// Settings of Essenv's distributions: no systemd (Essenv starts the server), root, and no Windows
/// PATH inside (faster start).
const WSL_CONF: &str = "[boot]\nsystemd=false\n\n[user]\ndefault=root\n\n[interop]\nappendWindowsPath=false\n";

#[derive(Debug, Clone, Copy)]
pub struct Distro {
    pub name: &'static str,
}

/// The distribution being created. A second install of the same one is refused: when it fails, its
/// cleanup would delete what the first one made.
struct Creating(&'static str);

static CREATING: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

impl Creating {
    fn begin(name: &'static str) -> Result<Self> {
        let mut all = CREATING.lock().unwrap();
        if all.contains(&name) {
            bail!("{name} is already being installed");
        }
        all.push(name);
        Ok(Self(name))
    }
}

impl Drop for Creating {
    fn drop(&mut self) {
        CREATING.lock().unwrap().retain(|n| *n != self.0);
    }
}

impl Distro {
    pub const fn new(name: &'static str) -> Self {
        Self { name }
    }

    /// Where its virtual disk lives: `Essenv\wsl\<name>`.
    pub fn disk_dir(self) -> PathBuf {
        crate::paths::data_dir().join("wsl").join(self.name)
    }

    /// Whether it exists (registry only: does not start it).
    pub fn exists(self) -> bool {
        crate::wsl::registered(self.name)
    }

    /// A path inside the distribution, seen from Windows.
    pub fn unc(self, linux: &str) -> PathBuf {
        PathBuf::from(format!(r"\\wsl$\{}{}", self.name, linux.replace('/', r"\")))
    }

    /// A command in the distribution, as root.
    pub fn root(self, args: &[&str]) -> Command {
        let mut c = crate::wsl::wsl();
        c.args(["--distribution", self.name, "--user", "root", "--exec"]).args(args);
        c
    }

    /// Write a file inside the distribution (LF line endings, folders created).
    pub fn write(self, path: &str, text: &str) -> Result<()> {
        let p = self.unc(path);
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        fs::write(&p, text.replace("\r\n", "\n")).with_context(|| format!("writing {path} in {}", self.name))
    }

    /// Write a script into `/root/.essenv` and run it with sh, as root. Returns its output.
    pub fn run_script(self, name: &str, script: &str) -> Result<String> {
        let path = format!("/root/.essenv/{name}");
        self.write(&path, script)?;
        let out = self.root(&["sh", &path]).stdin(Stdio::null()).output().context("running wsl.exe")?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() {
            bail!("{name} failed: {}{}", text.trim(), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(text)
    }

    /// Download Ubuntu 24.04's newest WSL image (sha256 checked), import it as this distribution and
    /// set its wsl.conf. The image is deleted afterwards; on failure nothing is left registered.
    pub fn create(self, ctx: &TaskCtx) -> Result<()> {
        if !crate::wsl::status().installed {
            bail!("WSL is not installed: install it on the WSL page first");
        }
        let _one = Creating::begin(self.name)?;
        if self.exists() {
            bail!("{} already exists: remove it first to install again", self.name);
        }
        (ctx.log)("Looking up Ubuntu 24.04's WSL image...".into());
        let (file, sha) = ubuntu_image()?;
        ctx.check()?;
        fs::create_dir_all(crate::paths::downloads_dir())?;
        // Its own file: two servers can be installed at the same time.
        let image = crate::paths::downloads_dir().join(format!("{}-{file}", self.name));
        let downloaded = crate::download::download(ctx, &format!("{UBUNTU}{file}"), &image).and_then(|_| crate::download::check_sha256(&image, &sha));
        if let Err(e) = downloaded {
            let _ = fs::remove_file(&image);
            return Err(e);
        }
        let result = (|| -> Result<()> {
            (ctx.log)(format!("Creating the WSL distribution {}...", self.name));
            fs::create_dir_all(self.disk_dir())?;
            let mut import = crate::wsl::wsl();
            import.args(["--import", self.name]).arg(self.disk_dir()).arg(&image).args(["--version", "2"]);
            ctx.run(import)?;
            ctx.check()?;
            self.write("/etc/wsl.conf", WSL_CONF)?;
            // Restart it so wsl.conf applies (no systemd, root).
            let _ = crate::wsl::wsl().args(["--terminate", self.name]).output();
            Ok(())
        })();
        let _ = fs::remove_file(&image);
        if result.is_err() {
            let _ = self.unregister();
        }
        result
    }

    /// Delete the distribution and everything in it, and its disk folder.
    pub fn unregister(self) -> Result<()> {
        if self.exists() {
            let out = crate::wsl::wsl().args(["--unregister", self.name]).stdin(Stdio::null()).output().context("running wsl.exe")?;
            if !out.status.success() {
                bail!("wsl --unregister {} failed: {}", self.name, String::from_utf8_lossy(&out.stdout).trim());
            }
        }
        let _ = fs::remove_dir_all(self.disk_dir());
        tracing::info!("removed {}", self.name);
        Ok(())
    }
}

/// Ubuntu's newest WSL image for 24.04: (file name, sha256).
pub fn ubuntu_image() -> Result<(String, String)> {
    let sums = crate::runtime::http()?.get(format!("{UBUNTU}SHA256SUMS")).send()?.error_for_status()?.text()?;
    newest_image(&sums).context("Ubuntu's SHA256SUMS lists no WSL image")
}

fn newest_image(sums: &str) -> Option<(String, String)> {
    sums.lines()
        .filter_map(|l| {
            let (sha, file) = l.split_once(char::is_whitespace)?;
            let file = file.trim().trim_start_matches('*');
            (file.ends_with("-wsl-amd64.wsl") && sha.len() == 64).then(|| (file.to_string(), sha.to_string()))
        })
        .max_by_key(|(file, _)| crate::runtime::version_key(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_install_of_a_distribution_at_a_time() {
        let first = Creating::begin("e2e-one").unwrap();
        assert!(Creating::begin("e2e-one").is_err());
        let _other = Creating::begin("e2e-two").unwrap();
        drop(first);
        Creating::begin("e2e-one").unwrap();
    }

    #[test]
    fn picks_the_newest_wsl_image() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let sums = format!("{a} *ubuntu-24.04.3-wsl-amd64.wsl\n{b} *ubuntu-24.04.10-wsl-amd64.wsl\n{a} *ubuntu-24.04.5-desktop-amd64.iso\n");
        assert_eq!(newest_image(&sums), Some(("ubuntu-24.04.10-wsl-amd64.wsl".into(), b)));
        assert_eq!(newest_image("nothing"), None);
    }

    #[test]
    fn paths_inside_are_reached_through_wsl_dollar() {
        let d = Distro::new("Essenv-Test");
        assert_eq!(d.unc("/etc/redis/redis.conf"), PathBuf::from(r"\\wsl$\Essenv-Test\etc\redis\redis.conf"));
    }
}
