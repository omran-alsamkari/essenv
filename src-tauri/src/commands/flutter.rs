//! Flutter: what a Flutter build needs from outside Flutter.

#[allow(unused_imports)]
use super::*;
use crate::flutter as flutter_mod;

/// Git, Essenv's Android SDK and the C++ build tools (for the page's banners).
#[tauri::command]
#[specta::specta]
pub async fn flutter_status() -> CmdResult<flutter_mod::FlutterStatus> {
    blocking(|| Ok(flutter_mod::status())).await
}

/// `flutter doctor -v` of the default version, as sections (takes a few seconds).
#[tauri::command]
#[specta::specta]
pub async fn flutter_doctor() -> CmdResult<Vec<flutter_mod::DoctorSection>> {
    blocking(flutter_mod::doctor).await
}

/// What one Flutter project's Android build needs, and what is missing.
#[tauri::command]
#[specta::specta]
pub async fn flutter_requirements(site_id: String) -> CmdResult<crate::flutter_project::ProjectRequirements> {
    let site = super::sites::find_site(&crate::config::Config::load(), &site_id)?;
    blocking(move || Ok(crate::flutter_project::requirements(&site))).await
}
