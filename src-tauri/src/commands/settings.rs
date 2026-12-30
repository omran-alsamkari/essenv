//! What belongs to no single module: opening folders, the Settings page.

#[allow(unused_imports)]
use super::*;

/// Open a folder in Explorer. The page may not open paths itself (a path can be a program): only a
/// folder that exists is opened.
#[tauri::command(async)]
#[specta::specta]
pub fn open_folder(path: String) -> CmdResult<()> {
    validate::folder(&path)?;
    tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| anyhow_err(anyhow::anyhow!("opening {path}: {e}")))
}

/// What the Settings page shows at once.
#[derive(Serialize, Type)]
pub struct AppInfo {
    data_dir: String,
    logs_dir: String,
    crash: Option<crate::logging::Crash>,
}

#[tauri::command(async)]
#[specta::specta]
pub fn app_info() -> AppInfo {
    let logs = crate::logging::logs_dir();
    AppInfo { data_dir: paths::data_dir().display().to_string(), crash: crate::logging::last_crash(&logs), logs_dir: logs.display().to_string() }
}

/// The user has read the last crash: the Settings page no longer shows it.
#[tauri::command(async)]
#[specta::specta]
pub fn forget_crash(app: AppHandle) -> CmdResult<()> {
    let result = crate::logging::forget_crash(&crate::logging::logs_dir());
    changed(&app, &[Data::Logs]);
    Ok(result?)
}

/// The page's answer to `InTray`: it holds nothing, so it may be closed to free its memory. `view`: what it
/// shows, for the next one.
#[tauri::command(async)]
#[specta::specta]
pub fn give_up_page(app: AppHandle, view: String) -> CmdResult<()> {
    crate::window::check_view(&view)?;
    crate::window::give_up(&app, view);
    Ok(())
}

/// A folder of Essenv's data folder and what it takes.
#[derive(Debug, Serialize, Type)]
pub struct FolderUse {
    name: String,
    path: String,
    size: f64,
}

/// The folders in Essenv's data folder, the biggest first (slow: it looks at every file).
#[tauri::command]
#[specta::specta]
pub async fn data_folders() -> CmdResult<Vec<FolderUse>> {
    blocking(|| folders_in(&paths::data_dir())).await
}

fn folders_in(dir: &std::path::Path) -> anyhow::Result<Vec<FolderUse>> {
    let folders: Vec<_> = std::fs::read_dir(dir)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    // Side by side: one of them (Go's build cache) can have most of the files.
    let mut all: Vec<FolderUse> = std::thread::scope(|s| {
        let running: Vec<_> = folders.iter().map(|f| s.spawn(move || crate::servers::db::dir_size(f))).collect();
        folders
            .iter()
            .zip(running)
            .map(|(f, size)| FolderUse {
                name: f.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                path: f.display().to_string(),
                size: size.join().unwrap_or(0) as f64,
            })
            .collect()
    });
    all.sort_by(|a, b| b.size.total_cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_measured_biggest_first() {
        let dir = std::env::temp_dir().join("essenv-folder-use");
        let _ = std::fs::remove_dir_all(&dir);
        for (file, size) in [("logs/a.log", 10), ("versions/node/22/node.exe", 300), ("versions/php/8/php.exe", 200), ("config.json", 999)] {
            let file = dir.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, vec![0u8; size]).unwrap();
        }
        std::fs::create_dir_all(dir.join("downloads")).unwrap();
        let found: Vec<_> = folders_in(&dir).unwrap().into_iter().map(|f| (f.name, f.size)).collect();
        assert_eq!(found, [("versions".to_string(), 500.0), ("logs".to_string(), 10.0), ("downloads".to_string(), 0.0)]);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(folders_in(&dir).is_err());
    }

    /// `cargo test --lib real_data_folder -- --ignored --nocapture`
    #[test]
    #[ignore = "measures the user's data folder"]
    fn real_data_folder() {
        let start = Instant::now();
        for f in folders_in(&paths::data_dir()).unwrap() {
            println!("{:>10.1} MB  {}", f.size / 1024.0 / 1024.0, f.name);
        }
        println!("{:?}", start.elapsed());
    }
}
