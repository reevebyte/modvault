pub mod auto_backup;
pub mod bundle;
pub mod cleanup;
pub mod commands;
pub mod custom_save;
pub mod db;
pub mod error;
pub mod launcher;
pub mod models;
pub mod patch_engine;
pub mod sl2_patcher;
pub mod steam;
pub mod storage_migrate;
pub mod sync_vault;
pub mod system;
pub mod webdav;

use db::{default_app_data_dir, init_db, DbState};
use models::AutoBackupStatus;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let minimize = window
                        .app_handle()
                        .try_state::<db::AppRuntimePrefs>()
                        .map(|p| {
                            p.minimize_to_tray
                                .load(std::sync::atomic::Ordering::Relaxed)
                        })
                        .unwrap_or(false);
                    if minimize {
                        api.prevent_close();
                        let _ = window.hide();
                        return;
                    }
                    if let Some(cap) = window
                        .app_handle()
                        .try_state::<patch_engine::ExeCaptureState>()
                    {
                        if cap
                            .active_finalizes
                            .load(std::sync::atomic::Ordering::SeqCst)
                            > 0
                        {
                            api.prevent_close();
                            let _ = window.emit("close-blocked-by-finalize", ());
                        }
                    }
                }
            }
        })
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| default_app_data_dir());
            let db_path = data_dir.join("modvault.db");
            let conn = init_db(&db_path).expect("无法初始化 ModVault SQLite 数据库");
            let startup_settings = db::get_settings(&conn).ok();
            let startup_repo_root = startup_settings
                .as_ref()
                .map(|s| std::path::PathBuf::from(&s.patch_repo_root));
            let minimize_pref = startup_settings
                .as_ref()
                .map(|s| s.close_action == "minimize_to_tray")
                .unwrap_or(false);
            app.manage(db::AppRuntimePrefs {
                minimize_to_tray: std::sync::atomic::AtomicBool::new(minimize_pref),
            });
            app.manage(DbState(Mutex::new(conn)));
            app.manage(launcher::ProcessMonitorState(Mutex::new(
                sysinfo::System::new(),
            )));
            app.manage(auto_backup::AutoBackupRuntimeState(Mutex::new(
                AutoBackupStatus::default(),
            )));
            app.manage(patch_engine::ExeCaptureState::default());

            if let Some(window) = app.get_webview_window("main") {
                if let Some(icon) = app.default_window_icon() {
                    let _ = window.set_icon(icon.clone());
                }
            }

            let show_item =
                MenuItem::with_id(app, "tray_show", "显示主窗口", true, None::<&str>)?;
            let quit_item =
                MenuItem::with_id(app, "tray_quit", "退出 ModVault", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &quit_item])?;
            let mut tray_builder = TrayIconBuilder::with_id("modvault-tray")
                .tooltip("ModVault")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "tray_show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.unminimize();
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "tray_quit" => {
                        if let Some(cap) = app.try_state::<patch_engine::ExeCaptureState>() {
                            if cap
                                .active_finalizes
                                .load(std::sync::atomic::Ordering::SeqCst)
                                > 0
                            {
                                if let Some(win) = app.get_webview_window("main") {
                                    let _ = win.unminimize();
                                    let _ = win.show();
                                    let _ = win.set_focus();
                                    let _ = win.emit("close-blocked-by-finalize", ());
                                }
                                return;
                            }
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(win) = tray.app_handle().get_webview_window("main") {
                            let _ = win.unminimize();
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _ = tray_builder.build(app)?;

            auto_backup::spawn_scheduler(app.handle().clone());
            let bg_app = app.handle().clone();
            let bg_data_dir = data_dir.clone();
            std::thread::spawn(move || {
                patch_engine::cleanup_stale_exe_capture_mirrors(
                    0,
                    startup_repo_root.as_deref(),
                );
                if let Some(db_state) = bg_app.try_state::<DbState>() {
                    if let Ok(conn) = db_state.0.lock() {
                        if let Ok(pruned_ids) = db::prune_empty_uninstalled_games(&conn) {
                            if !pruned_ids.is_empty() {
                                let covers_dir = bg_data_dir.join("covers");
                                for gid in &pruned_ids {
                                    db::delete_game_cover_files(&covers_dir, gid);
                                }
                            }
                        }
                        if let Ok(settings) = db::get_settings(&conn) {
                            let override_opt = if settings.steam_path_override.trim().is_empty() {
                                None
                            } else {
                                Some(settings.steam_path_override.as_str())
                            };
                            if let Some(steam_root) = steam::detect_steam_path(override_opt) {
                                let _ = steam::refresh_missing_covers(&conn, &steam_root);
                            }
                        }
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_games,
            commands::open_in_explorer,
            commands::open_folder_and_select_items,
            commands::scan_steam_library,
            commands::add_manual_game,
            commands::delete_game,
            commands::rename_game,
            commands::relocate_game_install_dir,
            commands::update_game_save_config,
            commands::update_game_ignored_save_paths,
            commands::update_game_launch_config,
            commands::toggle_game_hidden,
            commands::set_game_workspace,
            commands::set_game_group,
            commands::list_game_groups,
            commands::create_game_group,
            commands::rename_game_group,
            commands::delete_game_group,
            commands::prune_empty_game_groups,
            commands::update_game_cover,
            commands::detect_launch_candidates,
            commands::launch_game,
            commands::list_running_games,
            commands::stop_game,
            commands::list_patches,
            commands::inspect_patch_source,
            commands::prepare_exe_capture,
            commands::cancel_exe_prepare,
            commands::launch_and_wait_exe_installer,
            commands::scan_exe_capture,
            commands::finalize_exe_capture,
            commands::cancel_exe_capture,
            commands::import_patch,
            commands::check_patch_conflicts,
            commands::enable_patch,
            commands::disable_patch,
            commands::delete_patch,
            commands::update_patch_category,
            commands::update_patch_metadata,
            commands::list_game_target_dir_options,
            commands::relocate_patch,
            commands::list_patch_files,
            commands::verify_game_patches,
            commands::redeploy_game_patches,
            commands::get_directory_audit,
            commands::suggest_custom_save_paths,
            commands::scan_live_saves,
            commands::create_custom_snapshot,
            commands::import_external_save_snapshot,
            commands::restore_custom_snapshot,
            commands::list_save_snapshots,
            commands::list_all_save_snapshots,
            commands::delete_save_snapshot,
            commands::update_save_snapshot_label,
            commands::cleanup_temp_cache,
            commands::deduplicate_repo_hardlinks,
            commands::purge_game_archives,
            commands::prepare_uninstall,
            commands::get_settings,
            commands::update_settings,
            commands::migrate_storage_root,
            commands::update_game_sync_patch_policy,
            commands::export_game_bundle,
            commands::inspect_game_bundle,
            commands::import_game_bundle,
            commands::sync_vault_now,
            commands::apply_remote_sync_plan,
            commands::test_webdav_connection,
            commands::get_storage_stats,
            commands::get_auto_backup_status,
            commands::open_app_data_dir,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
