//! Downloads done inside a task (`TaskCtx`): progress lines in the task log every 10 MB, Cancel
//! between chunks, and the sha256 check against the published sum.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::tasks::TaskCtx;

/// Download `url` to `dest`, logging progress; stops with "Cancelled" when the user cancels.
pub fn download(ctx: &TaskCtx, url: &str, dest: &Path) -> Result<()> {
    let mut resp = crate::runtime::http()?.get(url).send()?.error_for_status().with_context(|| format!("downloading {url}"))?;
    let total = resp.content_length().unwrap_or(0).max(1);
    let mut file = fs::File::create(dest)?;
    let mut buf = vec![0u8; 256 * 1024];
    const STEP: u64 = 10 * 1048576;
    let (mut done, mut next) = (0u64, STEP);
    (ctx.log)(format!("Downloading {url} ({:.0} MB)", total as f64 / 1048576.0));
    loop {
        ctx.check()?;
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        if done >= next || done == total {
            (ctx.log)(format!("Downloaded {:.0} of {:.0} MB ({}%)", done as f64 / 1048576.0, total as f64 / 1048576.0, done * 100 / total));
            next = done / STEP * STEP + STEP;
        }
    }
    Ok(())
}

pub fn check_sha256(file: &Path, expected: &str) -> Result<()> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut fs::File::open(file)?, &mut hasher)?;
    let actual: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !actual.eq_ignore_ascii_case(expected) {
        bail!("Checksum mismatch: {} is damaged, try again", file.file_name().unwrap_or_default().to_string_lossy());
    }
    Ok(())
}
