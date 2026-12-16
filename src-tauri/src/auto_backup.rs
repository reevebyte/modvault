use crate::custom_save;
use crate::db::{self, DbState};
use crate::error::AppError;
use crate::launcher::{self, ProcessMonitorState};
use crate::models::{AppSettings, AutoBackupStatus, Game, SaveSnapshot};
use crate::steam;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

pub const LABEL_SCHEDULED_BACKUP: &str = "定时自动备份";
pub const LABEL_EXIT_BACKUP: &str = "退出自动备份";

pub struct AutoBackupRuntimeState(pub Mutex<AutoBackupStatus>);

pub fn is_auto_backup_label(label: &str) -> bool {
    label == LABEL_SCHEDULED_BACKUP || label == LABEL_EXIT_BACKUP
}

pub fn prune_excess_auto_snapshots(
    conn: &Connection,
    game_id: &str,
    max_keep: u32,
) -> Result<usize, AppError> {
    if max_keep == 0 {
        return Ok(0);
    }
    let snapshots = db::list_save_snapshots_for_game(conn, game_id)?;
    let mut removed = 0usize;
    for snap in snapshots
        .into_iter()
        .filter(|s| is_auto_backup_label(&s.label))
        .skip(max_keep as usize)
    {
        custom_save::delete_snapshot(conn, &snap.id)?;
        removed += 1;
    }
    Ok(removed)
}

pub fn resolve_save_paths_for_game(settings: &AppSettings, game: &Game) -> Vec<String> {
    if !game.custom_save_paths.is_empty() {
        let mut effective = custom_save::normalize_manual_save_paths(&game.custom_save_paths);
        effective.truncate(1);
        return effective;
    }
    let override_opt = if settings.steam_path_override.trim().is_empty() {
        None
    } else {
        Some(settings.steam_path_override.as_str())
    };
    let steam_root = steam::detect_steam_path(override_opt);
    custom_save::scan_live_saves(game, steam_root.as_deref())
        .roots
        .into_iter()
        .filter(|r| r.file_count > 0)
        .map(|r| r.path)
        .collect()
}

pub fn backup_game_if_changed(
    conn: &Connection,
    settings: &AppSettings,
    game: &Game,
    label: &str,
) -> Result<Option<SaveSnapshot>, AppError> {
    let paths = resolve_save_paths_for_game(settings, game);
    if paths.is_empty() {
        return Ok(None);
    }
    if custom_save::has_matching_custom_snapshot_for_paths(conn, &game.id, &paths) {
        return Ok(None);
    }
    let snapshot = custom_save::create_custom_snapshot(
        conn,
        Path::new(&settings.save_backup_root),
        &game.id,
        label,
        Some(paths),
    )?;
    prune_excess_auto_snapshots(conn, &game.id, settings.auto_backup_max_keep)?;
    Ok(Some(snapshot))
}

fn record_backup_event(
    app: &tauri::AppHandle,
    game: &Game,
    label: &str,
    snapshot: &SaveSnapshot,
) {
    if let Some(rt_state) = app.try_state::<AutoBackupRuntimeState>() {
        if let Ok(mut guard) = rt_state.0.lock() {
            guard.last_backup_at = Some(snapshot.created_at);
            guard.last_backup_game = Some(game.name.clone());
            guard.last_backup_trigger = Some(label.to_string());
            guard.total_auto_backups_session = guard.total_auto_backups_session.saturating_add(1);
        }
    }
    let _ = app.emit(
        "auto-backup-created",
        serde_json::json!({
            "gameId": game.id,
            "gameName": game.name,
            "label": label,
            "snapshotId": snapshot.id,
        }),
    );
    crate::sync_vault::spawn_background_game_push(app.clone(), game.id.clone());
}

pub fn spawn_scheduler(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut prev_running: HashSet<String> = HashSet::new();
        let mut last_interval_at: HashMap<String, Instant> = HashMap::new();
        let mut initialized = false;

        std::thread::sleep(Duration::from_secs(2));

        loop {
            let (settings, targets) = {
                let Some(db_state) = app.try_state::<DbState>() else {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                let Ok(conn) = db_state.0.lock() else {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                let Ok(settings) = db::get_settings(&conn) else {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                let Ok(targets) = db::list_game_monitor_targets(&conn) else {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                (settings, targets)
            };

            let running_ids: Vec<String> = {
                let Some(proc_state) = app.try_state::<ProcessMonitorState>() else {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                let Ok(mut sys) = proc_state.0.lock() else {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                launcher::list_running_game_ids_light(&mut sys, &targets)
            };

            let current_running: HashSet<String> = running_ids.iter().cloned().collect();
            if initialized && current_running != prev_running {
                let _ = app.emit("running-games-changed", &running_ids);
            } else if !initialized && !running_ids.is_empty() {
                let _ = app.emit("running-games-changed", &running_ids);
            }

            if let Some(rt_state) = app.try_state::<AutoBackupRuntimeState>() {
                if let Ok(mut guard) = rt_state.0.lock() {
                    guard.active = settings.auto_backup_enabled;
                    guard.monitored_running_count = if settings.auto_backup_enabled {
                        current_running.len()
                    } else {
                        0
                    };
                }
            }

            if settings.auto_backup_enabled {
                let now = Instant::now();
                let interval_dur = Duration::from_secs(
                    u64::from(settings.auto_backup_interval_minutes.clamp(1, 1440)) * 60,
                );

                for id in &current_running {
                    last_interval_at.entry(id.clone()).or_insert(now);
                }

                if settings.auto_backup_while_running {
                    for id in &current_running {
                        let due = last_interval_at
                            .get(id)
                            .map(|t| now.duration_since(*t) >= interval_dur)
                            .unwrap_or(false);
                        if !due {
                            continue;
                        }
                        last_interval_at.insert(id.clone(), now);
                        if let Some(db_state) = app.try_state::<DbState>() {
                            if let Ok(conn) = db_state.0.lock() {
                                if let Ok(game) = db::get_game(&conn, id) {
                                    if let Ok(Some(snap)) = backup_game_if_changed(
                                        &conn,
                                        &settings,
                                        &game,
                                        LABEL_SCHEDULED_BACKUP,
                                    ) {
                                        drop(conn);
                                        record_backup_event(
                                            &app,
                                            &game,
                                            LABEL_SCHEDULED_BACKUP,
                                            &snap,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                let exited: Vec<String> =
                    prev_running.difference(&current_running).cloned().collect();
                for id in &exited {
                    last_interval_at.remove(id);
                }

                if settings.auto_backup_on_game_exit && initialized && !exited.is_empty() {
                    std::thread::sleep(Duration::from_millis(1500));
                    for id in exited {
                        if let Some(db_state) = app.try_state::<DbState>() {
                            if let Ok(conn) = db_state.0.lock() {
                                if let Ok(game) = db::get_game(&conn, &id) {
                                    if let Ok(Some(snap)) = backup_game_if_changed(
                                        &conn,
                                        &settings,
                                        &game,
                                        LABEL_EXIT_BACKUP,
                                    ) {
                                        drop(conn);
                                        record_backup_event(&app, &game, LABEL_EXIT_BACKUP, &snap);
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                last_interval_at.clear();
            }

            prev_running = current_running;
            initialized = true;

            let sleep_secs = if !prev_running.is_empty() {
                4
            } else if app
                .get_webview_window("main")
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(true)
            {
                5
            } else {
                8
            };
            std::thread::sleep(Duration::from_secs(sleep_secs));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use tempfile::tempdir;

    #[test]
    fn test_settings_new_fields_roundtrip_and_defaults() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        let defaults = db::get_settings(&conn).unwrap();
        assert!(!defaults.auto_start);
        assert_eq!(defaults.close_action, "exit");
        assert_eq!(defaults.after_launch_action, "keep");
        assert!(!defaults.auto_scan_steam_on_startup);
        assert!(!defaults.auto_backup_enabled);
        assert!(defaults.auto_backup_while_running);
        assert_eq!(defaults.auto_backup_interval_minutes, 30);
        assert!(defaults.auto_backup_on_game_exit);
        assert_eq!(defaults.auto_backup_max_keep, 10);
        assert!(defaults.auto_check_updates);
        assert_eq!(defaults.sync_mode, "local");
        assert!(defaults.sync_webdav_password.is_empty());

        let updated = db::update_settings(
            &conn,
            &AppSettings {
                patch_repo_root: tmp.path().join("repo").to_string_lossy().into_owned(),
                save_backup_root: tmp.path().join("saves").to_string_lossy().into_owned(),
                auto_start: true,
                close_action: "minimize_to_tray".into(),
                after_launch_action: "minimize".into(),
                auto_scan_steam_on_startup: true,
                auto_backup_enabled: true,
                auto_backup_while_running: true,
                auto_backup_interval_minutes: 0, // should clamp to 1
                auto_backup_on_game_exit: false,
                auto_backup_max_keep: 20,
                auto_check_updates: false,
                sync_mode: "webdav".into(),
                sync_webdav_url: "https://dav.jianguoyun.com/dav/ModVault/".into(),
                sync_webdav_username: "user@example.com".into(),
                sync_webdav_password: "app-secret-password".into(),
                ..AppSettings::default()
            },
        )
        .unwrap();

        assert!(updated.auto_start);
        assert_eq!(updated.close_action, "minimize_to_tray");
        assert_eq!(updated.after_launch_action, "minimize");
        assert!(updated.auto_scan_steam_on_startup);
        assert!(updated.auto_backup_enabled);
        assert!(updated.auto_backup_while_running);
        assert_eq!(updated.auto_backup_interval_minutes, 1);
        assert!(!updated.auto_backup_on_game_exit);
        assert_eq!(updated.auto_backup_max_keep, 20);
        assert!(!updated.auto_check_updates);
        assert_eq!(updated.sync_mode, "webdav");
        assert_eq!(updated.sync_webdav_url, "https://dav.jianguoyun.com/dav/ModVault/");
        assert_eq!(updated.sync_webdav_username, "user@example.com");
        assert_eq!(updated.sync_webdav_password, "app-secret-password");

        #[cfg(windows)]
        {
            let raw_stored: String = conn
                .query_row(
                    "SELECT value FROM settings WHERE key = 'sync_webdav_password'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(raw_stored.starts_with("dpapi:"));
            assert!(!raw_stored.contains("app-secret-password"));
        }
    }

    #[test]
    fn test_auto_backup_dedup_and_rolling_retention_preserves_manual_snapshots() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("game");
        let save_dir = game_dir.join("savedata");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&save_root).unwrap();
        std::fs::create_dir_all(&save_dir).unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let settings = db::update_settings(
            &conn,
            &AppSettings {
                patch_repo_root: repo_root.to_string_lossy().into_owned(),
                save_backup_root: save_root.to_string_lossy().into_owned(),
                auto_backup_enabled: true,
                auto_backup_max_keep: 2,
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game = db::insert_manual_game(
            &conn,
            "AutoBackupGame",
            &game_dir.to_string_lossy(),
            vec![save_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        std::fs::write(save_dir.join("slot1.dat"), b"SAVE_V1").unwrap();
        let manual = custom_save::create_custom_snapshot(
            &conn,
            &save_root,
            &game.id,
            "手动里程碑",
            None,
        )
        .unwrap();

        // Identical live files -> should dedup and skip
        let dup = backup_game_if_changed(&conn, &settings, &game, LABEL_SCHEDULED_BACKUP).unwrap();
        assert!(dup.is_none());

        // V2, V3, V4 save updates -> create 3 auto backups, cap keeps newest 2 auto + manual
        std::fs::write(save_dir.join("slot1.dat"), b"SAVE_V2").unwrap();
        let auto1 = backup_game_if_changed(&conn, &settings, &game, LABEL_SCHEDULED_BACKUP)
            .unwrap()
            .unwrap();
        conn.execute(
            "UPDATE save_snapshots SET created_at = ?1 WHERE id = ?2",
            params![100i64, auto1.id],
        )
        .unwrap();

        std::fs::write(save_dir.join("slot1.dat"), b"SAVE_V3").unwrap();
        let auto2 = backup_game_if_changed(&conn, &settings, &game, LABEL_EXIT_BACKUP)
            .unwrap()
            .unwrap();
        conn.execute(
            "UPDATE save_snapshots SET created_at = ?1 WHERE id = ?2",
            params![200i64, auto2.id],
        )
        .unwrap();

        std::fs::write(save_dir.join("slot1.dat"), b"SAVE_V4").unwrap();
        let auto3 = backup_game_if_changed(&conn, &settings, &game, LABEL_SCHEDULED_BACKUP)
            .unwrap()
            .unwrap();

        let remaining = db::list_save_snapshots_for_game(&conn, &game.id).unwrap();
        let remaining_ids: Vec<String> = remaining.iter().map(|s| s.id.clone()).collect();
        assert!(remaining_ids.contains(&manual.id));
        assert!(remaining_ids.contains(&auto2.id));
        assert!(remaining_ids.contains(&auto3.id));
        assert!(!remaining_ids.contains(&auto1.id));
        assert_eq!(remaining.len(), 3);
    }
}
