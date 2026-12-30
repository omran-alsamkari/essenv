//! Editing the Windows hosts file. Writing requires administrator rights.

use std::io::ErrorKind;
use std::path::PathBuf;

use anyhow::{Result, anyhow};

use crate::{proc, textfile};

const BEGIN: &str = "# --- Essenv BEGIN (managed, do not edit) ---";
const END: &str = "# --- Essenv END ---";
// Markers written before the rename; their block is replaced by the new one.
const OLD_BEGIN: &str = "# --- RustEnv BEGIN (managed, do not edit) ---";
const OLD_END: &str = "# --- RustEnv END ---";

pub fn hosts_path() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    PathBuf::from(root).join(r"System32\drivers\etc\hosts")
}

pub fn read() -> Result<String> {
    Ok(textfile::read(&hosts_path())?)
}

pub fn write(content: &str) -> Result<()> {
    textfile::write(&hosts_path(), content).map_err(|e| {
        if e.kind() == ErrorKind::PermissionDenied {
            anyhow!("permission denied writing the hosts file: run Essenv as administrator")
        } else {
            e.into()
        }
    })
}

/// Replace the Essenv-managed block with `127.0.0.1 <domain>` lines.
pub fn sync_domains(domains: &[String]) -> Result<()> {
    let current = read()?;
    let text = apply_block(&current, domains);
    if text != current {
        write(&text)?;
    }
    Ok(())
}

/// Return `current` with the managed block replaced (or removed if `domains` is empty).
fn apply_block(current: &str, domains: &[String]) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in current.lines() {
        match line.trim() {
            BEGIN | OLD_BEGIN => inside = true,
            END | OLD_END => inside = false,
            _ if !inside => out.push(line),
            _ => {}
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let mut text = out.join("\r\n");
    if !domains.is_empty() {
        text.push_str("\r\n\r\n");
        text.push_str(BEGIN);
        for d in domains {
            text.push_str(&format!("\r\n127.0.0.1 {d}\r\n::1 {d}"));
        }
        text.push_str("\r\n");
        text.push_str(END);
    }
    text.push_str("\r\n");
    text
}

pub fn is_elevated() -> bool {
    // `net session` only succeeds with admin rights. Asked once: a process never gains or loses them.
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(|| {
        proc::command("net")
            .arg("session")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    })
}

/// Re-launch the current executable with a UAC prompt.
pub fn relaunch_as_admin() -> Result<()> {
    let exe = std::env::current_exe()?;
    proc::command("powershell")
        .args(["-NoProfile", "-Command", "Start-Process", "-Verb", "RunAs", "-FilePath"])
        .arg(crate::cmdline::powershell_quote(&exe))
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_is_replaced_and_removed() {
        let base = "127.0.0.1 localhost\r\n";
        let a = apply_block(base, &["a.test".into()]);
        assert!(a.contains("127.0.0.1 a.test") && a.starts_with("127.0.0.1 localhost"));
        let b = apply_block(&a, &["b.test".into()]);
        assert!(b.contains("b.test") && !b.contains("a.test"));
        assert_eq!(b.matches(BEGIN).count(), 1);
        assert_eq!(apply_block(&b, &[]), base);
    }
}
