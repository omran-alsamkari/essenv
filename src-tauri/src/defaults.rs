//! The default version of a runtime: what `node`, `php`, `java`, `python` mean in a terminal.

use anyhow::Result;

use crate::composer;
use crate::config::Config;
use crate::envpath;
use crate::runtime::Runtime;

/// Make `version` the default of `rt` (or clear it with `None`): update the user PATH (and
/// JAVA_HOME), save the config, and refresh what follows the default (the Composer shim runs with
/// the default PHP).
pub fn apply(cfg: &mut Config, rt: Runtime, version: Option<&str>) -> Result<()> {
    if rt == Runtime::Rust {
        anyhow::bail!("The default Rust toolchain is set with rustup (Rust → Versions)");
    }
    envpath::set_default(rt, version)?;
    cfg.set_default_version(rt, version.map(str::to_string));
    cfg.save()?;
    if rt == Runtime::Php {
        let _ = composer::write_shim();
    }
    if matches!(rt, Runtime::Flutter | Runtime::Java) {
        crate::flutter::sync_config();
    }
    Ok(())
}

/// At start-up: clear a default whose version is gone (its folder was deleted by hand), with its PATH
/// entry and variables.
pub fn forget_removed() {
    let mut cfg = Config::load();
    for (rt, version) in gone(&cfg, |rt, v| crate::runtime::installed_versions(rt).iter().any(|i| i == v)) {
        tracing::warn!("the default {} {version} is not installed any more: no default now", rt.name());
        if let Err(e) = apply(&mut cfg, rt, None) {
            tracing::warn!("clearing the default {}: {e:#}", rt.name());
        }
    }
}

fn gone(cfg: &Config, installed: impl Fn(Runtime, &str) -> bool) -> Vec<(Runtime, String)> {
    Runtime::ALL
        .into_iter()
        .filter_map(|rt| Some((rt, cfg.default_version(rt)?.clone())))
        .filter(|(rt, v)| !installed(*rt, v))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_default_whose_version_is_gone_is_cleared() {
        let mut cfg = Config::default();
        cfg.set_default_version(Runtime::Php, Some("8.4.1".into()));
        cfg.set_default_version(Runtime::Node, Some("24.1.0".into()));
        let left = gone(&cfg, |rt, v| rt == Runtime::Node && v == "24.1.0");
        assert_eq!(left, [(Runtime::Php, "8.4.1".to_string())]);
    }
}
