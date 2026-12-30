//! Tauri command layer. The backend modules (runtime, services, hosts, envpath,
//! config, paths) are shared with the egui version; this file exposes them to the web UI.
//!
//! TypeScript bindings (`src/lib/bindings.ts`) are generated from this file by
//! tauri-specta every time a debug build starts (`npm run tauri dev`).
//!
//! Commands live in `commands/` (one module per feature); this file declares the modules,
//! registers the commands and events, and sets the app up.

mod android;
mod cargo;
mod cmdline;
mod commands;
mod composer;
mod config;
mod download;
mod defaults;
mod envpath;
mod gradle;
mod go;
mod go_tools;
mod error;
mod events;
mod hosts;
mod logging;
mod migrate;
mod npm;
mod packages;
mod paths;
mod php;
mod php_ext;
mod proc;
mod project_file;
mod project_setup;
mod python;
mod runtime;
mod rust;
mod flutter;
mod flutter_project;
mod pub_global;
mod servers;
mod services;
mod autostart;
mod groups;
mod tray;
mod tasks;
mod textfile;
mod uv;
mod validate;
mod window;
mod wsl;

use std::sync::{Arc, Mutex};

use tauri::{Manager, RunEvent, WindowEvent};
use tauri_specta::{Event, collect_commands, collect_events};

use commands::AppState;
use config::Config;
use events::{LogLine, ServiceChanged};
use runtime::Runtime;
use services::{ServiceEvent, ServiceManager};

fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        .disable_serde_phases()
        .commands(collect_commands![
            commands::versions::get_overview,
            commands::versions::fetch_remote,
            commands::versions::install_version,
            commands::versions::cancel_install,
            commands::versions::running_installs,
            commands::versions::uninstall_version,
            commands::versions::set_default,
            commands::versions::install_dir,
            commands::sites::list_services,
            commands::sites::start_site,
            commands::sites::stop_site,
            commands::sites::restart_site,
            commands::sites::process_action,
            commands::project_file::project_file_preview,
            commands::project_file::project_file_save,
            commands::project_file::project_file_in,
            commands::project_file::project_file_review,
            commands::project_file::project_file_apply,
            commands::project_file::project_files,
            commands::project_file::project_file_keep,
            commands::sites::start_all,
            commands::sites::stop_all,
            commands::sites::site_logs,
            commands::sites::clear_logs,
            commands::sites::new_site,
            commands::sites::save_site,
            commands::sites::delete_site,
            commands::hosts::read_hosts,
            commands::hosts::write_hosts,
            commands::hosts::sync_hosts,
            commands::hosts::relaunch_as_admin,
            commands::node::read_npmrc,
            commands::node::write_npmrc,
            commands::node::npm_overview,
            commands::node::install_npm,
            commands::python::pip_overview,
            commands::python::python_read_config,
            commands::python::python_write_config,
            commands::python::venv_info,
            commands::python::venv_create,
            commands::python::venv_install,
            commands::python::venv_delete,
            commands::python::install_pip,
            commands::packages::list_global_packages,
            commands::packages::outdated_global_packages,
            commands::packages::search_packages,
            commands::packages::package_versions,
            commands::packages::global_packages_task,
            commands::php::php_options,
            commands::php::php_install_certificate,
            commands::php::php_read_ini,
            commands::php::php_write_ini,
            commands::php::php_quick_settings,
            commands::php::php_set_quick_settings,
            commands::php::php_extensions,
            commands::php::php_toggle_extension,
            commands::php::php_available_extensions,
            commands::php::php_install_extension,
            commands::php::php_uninstall_extension,
            commands::php::php_set_xdebug,
            commands::php::php_enable_error_log,
            commands::php::php_error_log,
            commands::php::php_clear_error_log,
            commands::php::php_vc_runtime,
            commands::php::php_install_vc_runtime,
            commands::uv::uv_status,
            commands::uv::uv_overview,
            commands::uv::uv_remove,
            commands::uv::install_uv,
            commands::android::android_status,
            commands::android::android_size,
            commands::android::android_setup,
            commands::android::android_remove,
            commands::android::android_packages,
            commands::android::android_package,
            commands::rust::rust_status,
            commands::rust::rust_size,
            commands::flutter::flutter_status,
            commands::flutter::flutter_doctor,
            commands::flutter::flutter_requirements,
            commands::servers::server_status,
            commands::servers::server_stats,
            commands::servers::stop_server,
            commands::servers::list_servers,
            commands::servers::start_server,
            commands::servers::restart_server,
            commands::servers::server_config,
            commands::servers::save_server_config,
            commands::servers::server_logs,
            commands::servers::clear_server_log,
            commands::servers::list_server_sites,
            commands::servers::new_server_site,
            commands::servers::save_server_site,
            commands::servers::delete_server_site,
            commands::servers::apache_modules,
            commands::servers::set_apache_module,
            commands::servers::apache_vc_runtime,
            commands::servers::frankenphp_php_version,
            commands::servers::frankenphp_extensions,
            commands::servers::frankenphp_toggle_extension,
            commands::servers::frankenphp_read_ini,
            commands::servers::frankenphp_write_ini,
            commands::servers::openlitespeed_status,
            commands::servers::openlitespeed_install,
            commands::servers::openlitespeed_take_password,
            commands::servers::openlitespeed_update,
            commands::servers::openlitespeed_remove,
            commands::servers::openlitespeed_reset_password,
            commands::servers::openlitespeed_php_version,
            commands::databases::database_info,
            commands::databases::database_disk,
            commands::databases::database_list,
            commands::databases::database_create,
            commands::databases::database_drop,
            commands::databases::database_users,
            commands::databases::database_user_create,
            commands::databases::database_user_password,
            commands::databases::database_user_drop,
            commands::databases::database_root_password,
            commands::databases::database_open_shell,
            commands::databases::database_remove_data,
            commands::databases::phpmyadmin_status,
            commands::databases::phpmyadmin_install,
            commands::databases::phpmyadmin_open,
            commands::databases::phpmyadmin_remove,
            commands::databases::postgres_upgrade_data,
            commands::databases::database_remove_old_data,
            commands::databases::database_export,
            commands::databases::database_import,
            commands::databases::pgadmin_status,
            commands::databases::pgadmin_install,
            commands::databases::pgadmin_open,
            commands::databases::pgadmin_remove,
            commands::databases::compass_status,
            commands::databases::compass_install,
            commands::databases::compass_open,
            commands::databases::compass_remove,
            commands::wsl::wsl_status,
            commands::wsl::wsl_distros,
            commands::wsl::wsl_start,
            commands::wsl::wsl_stop,
            commands::wsl::wsl_set_default,
            commands::wsl::wsl_remove,
            commands::wsl::wsl_shutdown,
            commands::wsl::wsl_open_terminal,
            commands::wsl::wsl_open_files,
            commands::wsl::wsl_install,
            commands::wsl::wsl_update,
            commands::wsl::wsl_watch_stats,
            commands::wsl::wsl_read_config,
            commands::wsl::wsl_write_config,
            commands::wsl::wsl_settings,
            commands::wsl::wsl_set_setting,
            commands::rust::rust_setup,
            commands::rust::rust_remove,
            commands::rust::rust_toolchains,
            commands::rust::rust_releases,
            commands::rust::rust_updates,
            commands::rust::rust_toolchain,
            commands::rust::rust_set_default,
            commands::rust::rust_parts,
            commands::rust::rust_part,
            commands::rust::rust_read_config,
            commands::rust::rust_write_config,
            commands::rust::rust_cache_size,
            commands::rust::rust_clean_cache,
            commands::go::go_home_size,
            commands::go::go_remove_home,
            commands::go::go_caches,
            commands::go::go_clean,
            commands::meilisearch::meilisearch_status,
            commands::meilisearch::meilisearch_master_key,
            commands::meilisearch::meilisearch_set_master_key,
            commands::meilisearch::meilisearch_remove_data,
            commands::meilisearch::meilisearch_indexes,
            commands::meilisearch::meilisearch_documents,
            commands::meilisearch::meilisearch_delete_index,
            commands::meilisearch::meilisearch_create_dump,
            commands::objstore::objstore_status,
            commands::objstore::objstore_credentials,
            commands::objstore::objstore_set_credentials,
            commands::objstore::objstore_remove_data,
            commands::objstore::objstore_buckets,
            commands::objstore::objstore_objects,
            commands::objstore::objstore_create_bucket,
            commands::objstore::objstore_delete_bucket,
            commands::objstore::objstore_delete_object,
            commands::objstore::objstore_upload,
            commands::objstore::objstore_download,
            commands::groups::groups_view,
            commands::groups::group_create,
            commands::groups::group_save,
            commands::groups::group_delete,
            commands::groups::group_start,
            commands::groups::group_stop,
            commands::groups::group_member_action,
            commands::groups::autostart_status,
            commands::groups::autostart_set,
            commands::redis::redis_status,
            commands::redis::redis_install,
            commands::redis::redis_change_version,
            commands::redis::redis_set_password,
            commands::redis::redis_password,
            commands::redis::redis_remove_data,
            commands::redis::redis_remove,
            commands::redis::redis_open_shell,
            commands::redis::redis_databases,
            commands::redis::redis_keys,
            commands::redis::redis_value,
            commands::redis::redis_delete_key,
            commands::redis::redis_flush_db,
            commands::typesense::typesense_status,
            commands::typesense::typesense_install,
            commands::typesense::typesense_change_version,
            commands::typesense::typesense_api_key,
            commands::typesense::typesense_renew_key,
            commands::typesense::typesense_remove_data,
            commands::typesense::typesense_remove,
            commands::typesense::typesense_collections,
            commands::typesense::typesense_documents,
            commands::typesense::typesense_delete_collection,
            commands::gradle::gradle_cache,
            commands::gradle::gradle_move_home,
            commands::gradle::gradle_remove_dist,
            commands::gradle::gradle_stop_daemons,
            commands::gradle::gradle_clean_caches,
            commands::gradle::gradle_read_properties,
            commands::gradle::gradle_write_properties,
            commands::composer::composer_status,
            commands::composer::composer_install,
            commands::composer::composer_remove,
            commands::composer::composer_self_update,
            commands::composer::composer_read_config,
            commands::composer::composer_write_config,
            commands::tasks::cancel_task,
            commands::settings::open_folder,
            commands::settings::app_info,
            commands::settings::forget_crash,
            commands::settings::data_folders,
            commands::settings::give_up_page,
        ])
        .events(collect_events![events::InstallProgress, events::ServiceChanged, events::LogLine, events::ServerChanged, events::ServerStats, events::GroupFinished, events::DataChanged, events::InTray, tasks::TaskOutput, tasks::TaskFinished])
}

const BINDINGS_PATH: &str = "../src/lib/bindings.ts";

fn export_bindings(builder: &tauri_specta::Builder<tauri::Wry>) {
    builder
        .export(specta_typescript::Typescript::default().header("// @ts-nocheck\n"), BINDINGS_PATH)
        .expect("failed to export TypeScript bindings");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Before logging: the log lives in the data folder, which may first move from its old name.
    let (data_dir, moved) = paths::init();
    logging::init();
    logging::log_crashes(logging::logs_dir());
    tracing::info!("Essenv {} starting", env!("CARGO_PKG_VERSION"));
    migrate::log(&moved, &data_dir);
    let builder = specta_builder();
    #[cfg(debug_assertions)]
    export_bindings(&builder);

    tauri::Builder::default()
        // First: a second essenv.exe brings this one to the front and exits (it would start the
        // servers twice).
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            tracing::info!("a second essenv.exe was started: showing this window");
            if !autostart::started_by_windows(&args) {
                window::open(app);
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(window::Window::default())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);
            // Keep the composer shim pointing at the current default PHP (and its COMPOSER_HOME),
            // and drop the shared global bin folder older builds put on PATH.
            // Leftovers of a remove that was cut off (env vars and PATH entries to deleted folders).
            rust::forget_if_removed();
            android::forget_if_removed();
            composer::forget_if_removed();
            uv::forget_if_removed();
            gradle::forget_if_removed();
            go::forget_if_removed();
            autostart::forget_if_removed();
            defaults::forget_removed();
            servers::pgadmin::restore_interrupted();
            let _ = composer::write_shim();
            composer::migrate_shared_bin();
            // `pip` in a terminal for every Python version (also ones installed by older builds).
            for v in runtime::installed_versions(Runtime::Python) {
                let _ = python::ensure_pip_shims(&v);
            }
            // Re-apply the default PHP's PATH entries (adds its composer vendor\bin if missing;
            // writes nothing when PATH is already right).
            if let Some(php) = Config::load().default_version(Runtime::Php).cloned() {
                let _ = envpath::set_default(Runtime::Php, Some(&php));
            }
            // Forward service events (status changes, log lines) to the UI.
            let handle = app.handle().clone();
            let notify: services::Notify = Arc::new(move |e| {
                let _ = match e {
                    ServiceEvent::Changed { id } => ServiceChanged { id }.emit(&handle),
                    // On the reader thread of the process, which has nothing left to do.
                    ServiceEvent::Ended { id } => {
                        let _ = ServiceChanged { id: id.clone() }.emit(&handle);
                        std::thread::sleep(services::RESTART_PAUSE);
                        if let Some(state) = handle.try_state::<AppState>() {
                            let cfg = state.cfg.lock().unwrap();
                            state.svc.lock().unwrap().start_again(&id, &cfg);
                        }
                        Ok(())
                    }
                    ServiceEvent::Log { id, line } => LogLine { id, line }.emit(&handle),
                };
            });
            // Servers: state changes and live CPU / RAM samples go to the UI.
            let stats = servers::stats::Stats::default();
            let handle = app.handle().clone();
            stats.spawn_sampler(Arc::new(move |id, sample| {
                let _ = events::ServerStats { id: id.to_string(), sample }.emit(&handle);
            }));
            let handle = app.handle().clone();
            let on_change: servers::OnChange = Arc::new(move |id| {
                let _ = events::ServerChanged { id: id.to_string() }.emit(&handle);
            });
            app.manage(AppState {
                cfg: Mutex::new(Config::load()),
                svc: Mutex::new(ServiceManager::new(notify)),
                tasks: tasks::Tasks::default(),
                servers: servers::Servers::new(stats.clone(), on_change),
                stats,
                group_errors: Mutex::default(),
                runs: Mutex::default(),
            });
            // The size of the servers' data folders, every 30 s.
            let handle = app.handle().clone();
            servers::db::spawn_disk_sampler(move || commands::servers::data_folders(&handle));
            if let Err(e) = tray::create(app.handle()) {
                tracing::warn!("no tray icon ({e}): closing the window quits Essenv");
            }
            // The window is not made by Tauri (`create` in tauri.conf.json) but here, unless Windows started
            // Essenv (`--startup`): then it is only in the tray (when there is one) until it is opened.
            if autostart::started_by_windows(&std::env::args().collect::<Vec<_>>()) && tray::exists(app.handle()) {
                tracing::info!("started with Windows: in the tray");
                window::start_in_tray(app.handle());
            } else {
                window::start(app.handle())?;
            }
            // Section 16's Startup group becomes a group; then the groups set to start with
            // Essenv (in the background).
            commands::groups::migrate(&app.state::<AppState>());
            commands::groups::start_with_essenv(app.handle());
            Ok(())
        })
        // Closing the window hides it to the tray; Quit in the tray's menu ends Essenv.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if tray::exists(window.app_handle()) {
                    api.prevent_close();
                    window::close(window);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            // The last window went. Quit in the tray comes with a code.
            RunEvent::ExitRequested { code: None, api, .. } if window::in_tray(app) => api.prevent_exit(),
            RunEvent::Exit => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.svc.lock().unwrap().stop_all();
                    if let Some(job) = servers::job::projects() {
                        job.release();
                    }
                    state.servers.stop_all();
                }
            }
            _ => {}
        });
}
