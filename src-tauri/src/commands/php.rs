//! PHP: options (certificate, Xdebug, error log), php.ini, extensions, VC++ runtime.

#[allow(unused_imports)]
use super::*;

/// Optional features (certificate, ...) of every installed PHP version.
#[tauri::command]
#[specta::specta]
pub async fn php_options() -> CmdResult<Vec<php_mod::PhpOptions>> {
    blocking(|| Ok(php_mod::all_options())).await
}

/// Download the CA certificate bundle for one PHP version and enable it in php.ini.
#[tauri::command]
#[specta::specta]
pub async fn php_install_certificate(app: AppHandle, version: String) -> CmdResult<()> {
    validate::version(&version)?;
    changing(app, &[Data::Php], move |_| php_mod::install_certificate(&version)).await
}

#[tauri::command]
#[specta::specta]
pub fn php_read_ini(version: String) -> CmdResult<TextFile> {
    validate::version(&version)?;
    let (path, text) = php_mod::read_ini_file(&version).map_err(anyhow_err)?;
    Ok(TextFile { path, text })
}

#[tauri::command]
#[specta::specta]
pub fn php_write_ini(app: AppHandle, version: String, text: String) -> CmdResult<()> {
    validate::version(&version)?;
    let result = php_mod::write_ini_file(&version, &text).map_err(anyhow_err);
    changed(&app, &[Data::Php]);
    result
}

/// Current values of the php.ini quick settings (memory_limit, upload_max_filesize, ...).
#[tauri::command]
#[specta::specta]
pub fn php_quick_settings(version: String) -> CmdResult<Vec<php_mod::IniSetting>> {
    validate::version(&version)?;
    php_mod::quick_settings(&version).map_err(anyhow_err)
}

#[tauri::command]
#[specta::specta]
pub fn php_set_quick_settings(app: AppHandle, version: String, settings: Vec<php_mod::IniSetting>) -> CmdResult<()> {
    validate::version(&version)?;
    let result = php_mod::set_quick_settings(&version, &settings).map_err(anyhow_err);
    changed(&app, &[Data::Php]);
    result
}

/// Extensions of one PHP version: built in, active, inactive.
#[tauri::command]
#[specta::specta]
pub async fn php_extensions(version: String) -> CmdResult<Vec<php_ext::PhpExtension>> {
    validate::version(&version)?;
    blocking(move || php_ext::list(&version)).await
}

/// Enable / disable an installed extension. Returns a warning if PHP no longer starts cleanly.
#[tauri::command]
#[specta::specta]
pub async fn php_toggle_extension(app: AppHandle, version: String, name: String, enabled: bool) -> CmdResult<Option<String>> {
    validate::version(&version)?;
    changing(app, &[Data::Php], move |_| php_ext::toggle(&version, &name, enabled)).await
}

/// Popular extensions downloadable for a PHP version, with the version that would be installed.
#[tauri::command]
#[specta::specta]
pub async fn php_available_extensions(version: String) -> CmdResult<Vec<php_ext::AvailableExtension>> {
    validate::version(&version)?;
    blocking(move || php_ext::available(&version)).await
}

/// Download, install and enable an extension. Returns a warning if PHP no longer starts cleanly.
#[tauri::command]
#[specta::specta]
pub async fn php_install_extension(app: AppHandle, version: String, name: String) -> CmdResult<Option<String>> {
    validate::version(&version)?;
    changing(app, &[Data::Php], move |_| php_ext::install(&version, &name)).await
}

/// Remove an extension Essenv downloaded.
#[tauri::command]
#[specta::specta]
pub async fn php_uninstall_extension(app: AppHandle, version: String, name: String) -> CmdResult<()> {
    validate::version(&version)?;
    changing(app, &[Data::Php], move |_| php_ext::uninstall(&version, &name)).await
}

/// Turn Xdebug on (downloading it the first time) or off for one PHP version.
#[tauri::command]
#[specta::specta]
pub async fn php_set_xdebug(app: AppHandle, version: String, on: bool) -> CmdResult<Option<String>> {
    validate::version(&version)?;
    changing(app, &[Data::Php], move |_| php_mod::set_xdebug(&version, on)).await
}

/// Log PHP errors of one version to Essenv's log file.
#[tauri::command]
#[specta::specta]
pub fn php_enable_error_log(app: AppHandle, version: String) -> CmdResult<()> {
    validate::version(&version)?;
    let result = php_mod::enable_error_log(&version).map_err(anyhow_err);
    changed(&app, &[Data::Php]);
    result
}

/// Last lines of a PHP version's error log.
#[tauri::command]
#[specta::specta]
pub fn php_error_log(version: String) -> CmdResult<Vec<String>> {
    validate::version(&version)?;
    Ok(php_mod::read_error_log(&version, 2000))
}

#[tauri::command]
#[specta::specta]
pub fn php_clear_error_log(app: AppHandle, version: String) -> CmdResult<()> {
    validate::version(&version)?;
    let result = php_mod::clear_error_log(&version).map_err(anyhow_err);
    changed(&app, &[Data::Logs]);
    result
}

/// Whether the Visual C++ runtime PHP needs is installed (and which PHP versions fail without it).
#[tauri::command]
#[specta::specta]
pub async fn php_vc_runtime() -> CmdResult<php_mod::VcRuntime> {
    blocking(|| Ok(php_mod::vc_runtime())).await
}

/// Download and run Microsoft's Visual C++ Redistributable installer (asks for admin rights).
#[tauri::command]
#[specta::specta]
pub async fn php_install_vc_runtime(app: AppHandle) -> CmdResult<()> {
    changing(app, &[Data::VcRuntime], |_| php_mod::install_vc_runtime()).await
}
