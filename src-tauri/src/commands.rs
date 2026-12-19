use crate::auto_backup;
use crate::bundle;
use crate::cleanup;
use crate::custom_save;
use crate::db::{self, DbState};
use crate::error::AppError;
use crate::launcher;
use crate::models::{
    AppSettings, ApplyRemoteSyncResult, AutoBackupStatus, CleanupOptions, CleanupReport,
    ConflictItem, CustomSaveSuggestion, DirectoryAuditEntry, DisablePatchResult, EnablePatchResult,
    ExeCaptureSession, ExeCaptureStatus, ExeInstallerWaitResult, ExportGameBundleInput,
    ExportGameBundleResult, FinalizeExeCaptureResult, Game, GameGroup, HardlinkDedupResult,
    ImportGameBundleInput, ImportGameBundleResult, ImportPatchInput, ImportSaveSnapshotInput,
    ImportSaveSnapshotResult, InspectGameBundleResult, InspectPatchResult, IntegrityReport,
    LaunchCandidate, LiveSaveScanResult, NewManualGameInput, Patch, PatchFileDetail,
    PatchOpProgress, PurgeGameArchivesResult, RelocatePatchResult, RestoreResult, SaveSnapshot,
    SteamScanSummary, StorageMigrationResult, StorageStats, SyncVaultReport, TargetDirOption,
    TempCacheCleanupResult,
};
use crate::patch_engine;
use crate::steam;
use crate::storage_migrate;
use crate::sync_vault;
use crate::system;
use crate::webdav;
use rusqlite::params;
use std::path::PathBuf;
use tauri::{Emitter, Manager, State};

fn emit_patch_progress(
    app: &tauri::AppHandle,
    op: &str,
    target_id: &str,
    stage: &str,
    label: &str,
    done: usize,
    total: usize,
) {
    let _ = app.emit(
        "patch-op-progress",
        PatchOpProgress {
            op: op.to_string(),
            target_id: target_id.to_string(),
            stage: stage.to_string(),
            label: label.to_string(),
            done,
            total,
        },
    );
}

fn resolve_covers_dir(app: &tauri::AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| db::default_app_data_dir())
        .join("covers")
}

async fn run_blocking<T, F>(f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Other(format!("后台任务异常: {e}")))?
}

#[tauri::command]
pub async fn list_games(app: tauri::AppHandle) -> Result<Vec<Game>, AppError> {
    run_blocking(move || {
        let covers_dir = resolve_covers_dir(&app);
        let (pruned_ids, games) = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            let pruned_ids = db::prune_empty_uninstalled_games(&conn).unwrap_or_default();
            let games = db::list_games(&conn)?;
            (pruned_ids, games)
        };
        for gid in &pruned_ids {
            db::delete_game_cover_files(&covers_dir, gid);
        }
        Ok(games)
    })
    .await
}

#[tauri::command]
pub fn open_in_explorer(path: String, select: bool) -> Result<(), AppError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("路径不能为空".into()));
    }
    let target = std::path::Path::new(trimmed);
    if !target.exists() {
        return Err(AppError::NotFound(format!("路径不存在: {trimmed}")));
    }

    #[cfg(windows)]
    {
        use std::process::Command;
        let normalized = system::to_explorer_win_path(trimmed);
        if select {
            Command::new("explorer")
                .arg(format!("/select,{normalized}"))
                .spawn()?;
        } else {
            Command::new("explorer").arg(&normalized).spawn()?;
        }
    }

    #[cfg(not(windows))]
    {
        let _ = select;
    }

    Ok(())
}

#[tauri::command]
pub async fn open_folder_and_select_items(
    folder: String,
    item_paths: Vec<String>,
) -> Result<(), AppError> {
    let clean_folder = folder.trim().to_string();
    if clean_folder.is_empty() {
        return Err(AppError::InvalidInput("路径不能为空".into()));
    }
    run_blocking(move || {
        let paths: Vec<PathBuf> = item_paths
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .collect();
        system::open_folder_and_select_items(std::path::Path::new(&clean_folder), &paths)
    })
    .await
}

#[tauri::command]
pub async fn scan_steam_library(app: tauri::AppHandle) -> Result<SteamScanSummary, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let override_opt = if settings.steam_path_override.trim().is_empty() {
            None
        } else {
            Some(settings.steam_path_override.as_str())
        };
        let Some(steam_root) = steam::detect_steam_path(override_opt) else {
            return Err(AppError::NotFound(
                "未检测到本机 Steam 安装路径，请在「设置」中手动指定 Steam 根目录".into(),
            ));
        };
        let covers_dir = resolve_covers_dir(&app);
        steam::sync_steam_games_with_covers(&conn, &steam_root, Some(&covers_dir))
    })
    .await
}

#[tauri::command]
pub fn add_manual_game(
    app: tauri::AppHandle,
    state: State<DbState>,
    input: NewManualGameInput,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    let game = db::insert_manual_game(
        &conn,
        &input.name,
        &input.install_dir,
        input.custom_save_paths.unwrap_or_default(),
    )?;
    if let Some(ref cover) = input.cover_path {
        if !cover.trim().is_empty() {
            let covers_dir = resolve_covers_dir(&app);
            return db::update_game_cover(&conn, &covers_dir, &game.id, Some(cover));
        }
    }
    Ok(game)
}

#[tauri::command]
pub async fn delete_game(app: tauri::AppHandle, game_id: String) -> Result<(), AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let repo_root = PathBuf::from(&settings.patch_repo_root);
        let save_root = PathBuf::from(&settings.save_backup_root);
        let covers_dir = resolve_covers_dir(&app);
        let mut patches = db::list_patches_for_game(&conn, &game_id)?;
        patches.sort_by(|a, b| {
            b.enable_order
                .unwrap_or(0)
                .cmp(&a.enable_order.unwrap_or(0))
        });
        for p in patches {
            patch_engine::delete_patch(&conn, &repo_root, &p.id)?;
        }
        let _ = patch_engine::remove_dir_all_force(&repo_root.join("patches").join(&game_id));
        let _ = patch_engine::remove_dir_all_force(&repo_root.join("originals").join(&game_id));
        custom_save::delete_all_game_save_files(&save_root, &game_id);
        db::delete_game_cover_files(&covers_dir, &game_id);
        conn.execute("DELETE FROM games WHERE id = ?1", params![game_id])?;
        db::prune_empty_game_groups(&conn)?;
        db::checkpoint_wal_truncate(&conn);
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn update_game_save_config(
    state: State<DbState>,
    game_id: String,
    custom_save_paths: Vec<String>,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    let mut effective = custom_save::normalize_manual_save_paths(&custom_save_paths);
    effective.truncate(1);
    if !effective.is_empty() {
        let game = db::get_game(&conn, &game_id)?;
        for path in &effective {
            custom_save::validate_safe_save_target_dir(
                std::path::Path::new(path),
                Some(std::path::Path::new(&game.install_dir)),
            )?;
        }
    }
    db::update_game_save_config(&conn, &game_id, effective)
}

#[tauri::command]
pub fn update_game_ignored_save_paths(
    state: State<DbState>,
    game_id: String,
    ignored_save_paths: Vec<String>,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    let effective = custom_save::normalize_manual_save_paths(&ignored_save_paths);
    db::update_game_ignored_save_paths(&conn, &game_id, effective)
}

#[tauri::command]
pub fn update_game_launch_config(
    state: State<DbState>,
    game_id: String,
    custom_launch_path: String,
    custom_launch_args: String,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::update_game_launch_config(&conn, &game_id, &custom_launch_path, &custom_launch_args)
}

#[tauri::command]
pub fn update_game_sync_patch_policy(
    state: State<DbState>,
    game_id: String,
    policy: String,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::update_game_sync_patch_policy(&conn, &game_id, &policy)
}

#[tauri::command]
pub fn list_game_groups(state: State<DbState>) -> Result<Vec<GameGroup>, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::list_game_groups(&conn)
}

#[tauri::command]
pub fn create_game_group(state: State<DbState>, name: String) -> Result<GameGroup, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::create_game_group(&conn, &name)
}

#[tauri::command]
pub fn rename_game_group(
    state: State<DbState>,
    group_id: String,
    new_name: String,
) -> Result<GameGroup, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::rename_game_group(&conn, &group_id, &new_name)
}

#[tauri::command]
pub fn delete_game_group(state: State<DbState>, group_id: String) -> Result<(), AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::delete_game_group(&conn, &group_id)
}

#[tauri::command]
pub fn prune_empty_game_groups(state: State<DbState>) -> Result<usize, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::prune_empty_game_groups(&conn)
}

#[tauri::command]
pub fn rename_game(
    state: State<DbState>,
    game_id: String,
    name: String,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::rename_game(&conn, &game_id, &name)
}

#[tauri::command]
pub fn relocate_game_install_dir(
    state: State<DbState>,
    game_id: String,
    new_install_dir: String,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::relocate_game_install_dir(&conn, &game_id, &new_install_dir)
}

#[tauri::command]
pub fn toggle_game_hidden(
    state: State<DbState>,
    game_id: String,
    hidden: bool,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::toggle_game_hidden(&conn, &game_id, hidden)
}

#[tauri::command]
pub fn set_game_workspace(
    state: State<DbState>,
    game_id: String,
    in_workspace: bool,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::set_game_workspace(&conn, &game_id, in_workspace)
}

#[tauri::command]
pub fn set_game_group(
    state: State<DbState>,
    game_id: String,
    group_name: String,
    prune_empty: Option<bool>,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::set_game_group_with_prune(&conn, &game_id, &group_name, prune_empty.unwrap_or(true))
}

#[tauri::command]
pub fn update_game_cover(
    app: tauri::AppHandle,
    state: State<DbState>,
    game_id: String,
    image_path: Option<String>,
) -> Result<Game, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    let covers_dir = resolve_covers_dir(&app);
    let updated = db::update_game_cover(&conn, &covers_dir, &game_id, image_path.as_deref())?;
    if updated.cover_path.is_none() && updated.source == "steam" {
        let settings = db::get_settings(&conn)?;
        let override_opt = if settings.steam_path_override.trim().is_empty() {
            None
        } else {
            Some(settings.steam_path_override.as_str())
        };
        if let Some(steam_root) = steam::detect_steam_path(override_opt) {
            let _ = steam::refresh_missing_covers(&conn, &steam_root);
            return db::get_game(&conn, &game_id);
        }
    }
    Ok(updated)
}

#[tauri::command]
pub async fn detect_launch_candidates(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Vec<LaunchCandidate>, AppError> {
    run_blocking(move || {
        let game = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            db::get_game(&conn, &game_id)?
        };
        Ok(launcher::detect_launch_candidates(std::path::Path::new(
            &game.install_dir,
        )))
    })
    .await
}

#[tauri::command]
pub async fn launch_game(
    app: tauri::AppHandle,
    game_id: String,
    mode: String,
) -> Result<String, AppError> {
    let app_for_task = app.clone();
    let (msg, after_launch_action) = run_blocking(move || {
        let (game, after_launch_action) = {
            let state = app_for_task.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            let game = db::get_game(&conn, &game_id)?;
            let settings = db::get_settings(&conn)?;
            (game, settings.after_launch_action)
        };
        let msg = launcher::launch_game(&game, &mode)?;
        Ok((msg, after_launch_action))
    })
    .await?;
    if after_launch_action == "minimize" {
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.minimize();
        }
    }
    Ok(msg)
}

#[tauri::command]
pub async fn list_running_games(app: tauri::AppHandle) -> Result<Vec<String>, AppError> {
    run_blocking(move || {
        let games = {
            let db_state = app.state::<DbState>();
            let conn = db_state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            db::list_games(&conn)?
        };
        let proc_state = app.state::<launcher::ProcessMonitorState>();
        let mut sys = proc_state
            .0
            .lock()
            .map_err(|_| AppError::Other("进程监控锁异常".into()))?;
        Ok(launcher::list_running_game_ids(&mut sys, &games))
    })
    .await
}

#[tauri::command]
pub async fn stop_game(app: tauri::AppHandle, game_id: String) -> Result<usize, AppError> {
    run_blocking(move || {
        let game = {
            let db_state = app.state::<DbState>();
            let conn = db_state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            db::get_game(&conn, &game_id)?
        };
        let proc_state = app.state::<launcher::ProcessMonitorState>();
        let mut sys = proc_state
            .0
            .lock()
            .map_err(|_| AppError::Other("进程监控锁异常".into()))?;
        launcher::stop_game(&mut sys, &game)
    })
    .await
}

#[tauri::command]
pub async fn list_patches(app: tauri::AppHandle, game_id: String) -> Result<Vec<Patch>, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        db::list_patches_for_game(&conn, &game_id)
    })
    .await
}

#[tauri::command]
pub async fn inspect_patch_source(
    app: tauri::AppHandle,
    source_path: String,
    game_id: Option<String>,
) -> Result<InspectPatchResult, AppError> {
    run_blocking(move || {
        let install_dir = if let Some(gid) = game_id.as_deref() {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            db::get_game(&conn, gid).ok().map(|g| PathBuf::from(g.install_dir))
        } else {
            None
        };
        patch_engine::inspect_patch_source(
            std::path::Path::new(source_path.trim()),
            install_dir.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn prepare_exe_capture(
    app: tauri::AppHandle,
    game_id: String,
    exe_path: String,
) -> Result<ExeCaptureSession, AppError> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    run_blocking(move || {
        struct PrepareCancelGuard {
            app: tauri::AppHandle,
            game_id: String,
            flag: Arc<AtomicBool>,
        }
        impl Drop for PrepareCancelGuard {
            fn drop(&mut self) {
                let capture_state = self.app.state::<patch_engine::ExeCaptureState>();
                if let Ok(mut guard) = capture_state.prepare_cancels.lock() {
                    if let Some(cur) = guard.get(&self.game_id) {
                        if Arc::ptr_eq(cur, &self.flag) {
                            guard.remove(&self.game_id);
                        }
                    }
                };
            }
        }

        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            let mut guard = capture_state
                .prepare_cancels
                .lock()
                .map_err(|_| AppError::Other("捕获状态锁异常".into()))?;
            if let Some(prev) = guard.insert(game_id.clone(), Arc::clone(&cancel_flag)) {
                prev.store(true, Ordering::Relaxed);
            }
        }
        let _cancel_guard = PrepareCancelGuard {
            app: app.clone(),
            game_id: game_id.clone(),
            flag: Arc::clone(&cancel_flag),
        };

        let (install_dir, repo_root) = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            let settings = db::get_settings(&conn)?;
            let game = db::get_game(&conn, &game_id)?;
            (
                PathBuf::from(game.install_dir),
                PathBuf::from(settings.patch_repo_root),
            )
        };
        let (ctx, session) = patch_engine::prepare_exe_capture_with_options(
            &game_id,
            &install_dir,
            std::path::Path::new(exe_path.trim()),
            Some(&repo_root),
            Some(&cancel_flag),
            |stage, label, done, total| {
                emit_patch_progress(&app, "exe_prepare", &game_id, stage, label, done, total);
            },
        )?;
        let evicted_mirrors: Vec<PathBuf> = {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            let mut guard = capture_state
                .sessions
                .lock()
                .map_err(|_| AppError::Other("捕获状态锁异常".into()))?;
            let stale_keys: Vec<String> = guard
                .iter()
                .filter(|(_, existing)| existing.game_id == game_id)
                .map(|(k, _)| k.clone())
                .collect();
            let mut mirrors = Vec::new();
            for k in stale_keys {
                if let Some(old) = guard.remove(&k) {
                    if let Some(m) = old.mirror_dir {
                        mirrors.push(m);
                    }
                }
            }
            guard.insert(ctx.session_id.clone(), ctx);
            mirrors
        };
        for m in evicted_mirrors {
            patch_engine::cleanup_exe_capture_mirror_async(Some(m));
        }
        Ok(session)
    })
    .await
}

#[tauri::command]
pub fn cancel_exe_prepare(
    state: State<patch_engine::ExeCaptureState>,
    game_id: String,
) -> Result<(), AppError> {
    let guard = state
        .prepare_cancels
        .lock()
        .map_err(|_| AppError::Other("捕获状态锁异常".into()))?;
    if let Some(flag) = guard.get(&game_id) {
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
pub async fn launch_and_wait_exe_installer(
    app: tauri::AppHandle,
    session_id: String,
) -> Result<ExeInstallerWaitResult, AppError> {
    run_blocking(move || {
        let ctx = {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            let guard = capture_state
                .sessions
                .lock()
                .map_err(|_| AppError::Other("捕获状态锁异常".into()))?;
            guard
                .get(&session_id)
                .cloned()
                .ok_or_else(|| AppError::NotFound("补丁捕获会话已失效".into()))?
        };

        let is_session_active = || {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            capture_state
                .sessions
                .lock()
                .map(|g| g.contains_key(&session_id))
                .unwrap_or(false)
        };

        let exited = system::launch_exe_installer_and_wait(&ctx.exe_path, || !is_session_active())?;
        if !exited || !is_session_active() {
            return Ok(ExeInstallerWaitResult {
                exited: false,
                has_changes: false,
                added_files: 0,
                modified_files: 0,
                total_bytes: 0,
            });
        }

        std::thread::sleep(std::time::Duration::from_millis(600));
        if !is_session_active() {
            return Ok(ExeInstallerWaitResult {
                exited: false,
                has_changes: false,
                added_files: 0,
                modified_files: 0,
                total_bytes: 0,
            });
        }

        let mut status = patch_engine::scan_exe_capture(&ctx)?;
        if status.added_files + status.modified_files > 0 {
            for _ in 0..2 {
                std::thread::sleep(std::time::Duration::from_millis(750));
                if !is_session_active() {
                    return Ok(ExeInstallerWaitResult {
                        exited: false,
                        has_changes: false,
                        added_files: 0,
                        modified_files: 0,
                        total_bytes: 0,
                    });
                }
                let next = patch_engine::scan_exe_capture(&ctx)?;
                let settled = next.added_files == status.added_files
                    && next.modified_files == status.modified_files
                    && next.total_bytes == status.total_bytes;
                status = next;
                if settled {
                    break;
                }
            }
        }

        let has_changes = status.added_files + status.modified_files > 0;
        Ok(ExeInstallerWaitResult {
            exited: true,
            has_changes,
            added_files: status.added_files,
            modified_files: status.modified_files,
            total_bytes: status.total_bytes,
        })
    })
    .await
}

#[tauri::command]
pub async fn scan_exe_capture(
    app: tauri::AppHandle,
    session_id: String,
) -> Result<ExeCaptureStatus, AppError> {
    run_blocking(move || {
        let ctx = {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            let guard = capture_state
                .sessions
                .lock()
                .map_err(|_| AppError::Other("捕获状态锁异常".into()))?;
            guard
                .get(&session_id)
                .cloned()
                .ok_or_else(|| AppError::NotFound("补丁捕获会话已失效".into()))?
        };
        patch_engine::scan_exe_capture(&ctx)
    })
    .await
}

#[tauri::command]
pub async fn finalize_exe_capture(
    app: tauri::AppHandle,
    session_id: String,
    name: String,
    version: String,
    notes: String,
    category: String,
) -> Result<FinalizeExeCaptureResult, AppError> {
    use std::sync::atomic::Ordering;

    run_blocking(move || {
        struct ActiveFinalizeGuard(tauri::AppHandle);
        impl Drop for ActiveFinalizeGuard {
            fn drop(&mut self) {
                let cap = self.0.state::<patch_engine::ExeCaptureState>();
                cap.active_finalizes.fetch_sub(1, Ordering::SeqCst);
            }
        }

        {
            let cap = app.state::<patch_engine::ExeCaptureState>();
            cap.active_finalizes.fetch_add(1, Ordering::SeqCst);
        }
        let _active_guard = ActiveFinalizeGuard(app.clone());

        let ctx = {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            let mut guard = capture_state
                .sessions
                .lock()
                .map_err(|_| AppError::Other("捕获状态锁异常".into()))?;
            guard
                .remove(&session_id)
                .ok_or_else(|| AppError::NotFound("补丁捕获会话已失效或正在入库，请勿重复操作".into()))?
        };

        let (repo_root, existing_orig_keys, active_patch_keys) = match (|| -> Result<_, AppError> {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            let settings = db::get_settings(&conn)?;
            let (orig_keys, patch_keys) =
                patch_engine::load_finalize_db_inputs(&conn, &ctx.game_id)?;
            Ok((PathBuf::from(settings.patch_repo_root), orig_keys, patch_keys))
        })() {
            Ok(v) => v,
            Err(e) => {
                if ctx.mirror_dir.as_deref().map(|p| p.is_dir()).unwrap_or(false) {
                    let capture_state = app.state::<patch_engine::ExeCaptureState>();
                    if let Ok(mut guard) = capture_state.sessions.lock() {
                        guard.insert(session_id.clone(), ctx);
                    };
                }
                return Err(e);
            }
        };

        let staged = match patch_engine::run_finalize_exe_capture_io(
            &repo_root,
            &ctx,
            existing_orig_keys,
            active_patch_keys,
            |stage, label, done, total| {
                emit_patch_progress(
                    &app,
                    "exe_finalize",
                    &session_id,
                    stage,
                    label,
                    done,
                    total,
                );
            },
        ) {
            Ok(s) => s,
            Err(e) => {
                if ctx.mirror_dir.as_deref().map(|p| p.is_dir()).unwrap_or(false) {
                    let capture_state = app.state::<patch_engine::ExeCaptureState>();
                    if let Ok(mut guard) = capture_state.sessions.lock() {
                        guard.insert(session_id.clone(), ctx);
                    };
                }
                return Err(e);
            }
        };

        let res = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            patch_engine::commit_finalize_exe_capture_db(
                &conn,
                &ctx,
                staged,
                &name,
                &version,
                &notes,
                &category,
                true,
                |stage, label, done, total| {
                    emit_patch_progress(
                        &app,
                        "exe_finalize",
                        &session_id,
                        stage,
                        label,
                        done,
                        total,
                    );
                },
            )?
        };
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn cancel_exe_capture(app: tauri::AppHandle, session_id: String) -> Result<(), AppError> {
    run_blocking(move || {
        let removed = {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            let mut guard = capture_state
                .sessions
                .lock()
                .map_err(|_| AppError::Other("捕获状态锁异常".into()))?;
            guard.remove(&session_id)
        };
        if let Some(ctx) = removed {
            patch_engine::cleanup_exe_capture_mirror_async(ctx.mirror_dir);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn import_patch(
    app: tauri::AppHandle,
    input: ImportPatchInput,
) -> Result<Patch, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let gid = input.game_id.clone();
        let patch =
            patch_engine::import_patch(&conn, std::path::Path::new(&settings.patch_repo_root), input)?;
        if sync_vault::is_sync_configured(&settings) {
            sync_vault::spawn_background_game_push(app.clone(), gid);
        }
        Ok(patch)
    })
    .await
}

#[tauri::command]
pub fn check_patch_conflicts(
    state: State<DbState>,
    patch_id: String,
) -> Result<Vec<ConflictItem>, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    patch_engine::check_patch_conflicts(&conn, &patch_id)
}

#[tauri::command]
pub async fn enable_patch(
    app: tauri::AppHandle,
    patch_id: String,
    force_override: bool,
) -> Result<EnablePatchResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let gid = db::get_patch(&conn, &patch_id).ok().map(|p| p.game_id);
        let res = patch_engine::enable_patch_with_progress(
            &conn,
            std::path::Path::new(&settings.patch_repo_root),
            &patch_id,
            force_override,
            true,
            |stage, label, done, total| {
                emit_patch_progress(&app, "enable", &patch_id, stage, label, done, total);
            },
        )?;
        if res.applied && sync_vault::is_sync_configured(&settings) {
            if let Some(g) = gid {
                sync_vault::spawn_background_game_push(app.clone(), g);
            }
        }
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn disable_patch(
    app: tauri::AppHandle,
    patch_id: String,
) -> Result<DisablePatchResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let gid = db::get_patch(&conn, &patch_id).ok().map(|p| p.game_id);
        let res = patch_engine::disable_patch_with_progress(
            &conn,
            std::path::Path::new(&settings.patch_repo_root),
            &patch_id,
            |stage, label, done, total| {
                emit_patch_progress(&app, "disable", &patch_id, stage, label, done, total);
            },
        )?;
        if sync_vault::is_sync_configured(&settings) {
            if let Some(g) = gid {
                sync_vault::spawn_background_game_push(app.clone(), g);
            }
        }
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn delete_patch(app: tauri::AppHandle, patch_id: String) -> Result<(), AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let gid = db::get_patch(&conn, &patch_id).ok().map(|p| p.game_id);
        patch_engine::delete_patch(
            &conn,
            std::path::Path::new(&settings.patch_repo_root),
            &patch_id,
        )?;
        if sync_vault::is_sync_configured(&settings) {
            if let Some(g) = gid {
                sync_vault::spawn_background_game_push(app.clone(), g);
            }
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn update_patch_category(
    state: State<DbState>,
    patch_id: String,
    category: String,
) -> Result<Patch, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::update_patch_category(&conn, &patch_id, &category)
}

#[tauri::command]
pub fn update_patch_metadata(
    state: State<DbState>,
    patch_id: String,
    name: String,
    version: String,
    notes: String,
) -> Result<Patch, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::update_patch_metadata(&conn, &patch_id, &name, &version, &notes)
}

#[tauri::command]
pub async fn list_game_target_dir_options(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Vec<TargetDirOption>, AppError> {
    run_blocking(move || {
        let install_dir = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            db::get_game(&conn, &game_id)?.install_dir
        };
        Ok(patch_engine::list_game_target_dir_options_for_dir(
            std::path::Path::new(&install_dir),
        ))
    })
    .await
}

#[tauri::command]
pub async fn relocate_patch(
    app: tauri::AppHandle,
    patch_id: String,
    target_subdir: String,
) -> Result<RelocatePatchResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        patch_engine::relocate_patch(
            &conn,
            std::path::Path::new(&settings.patch_repo_root),
            &patch_id,
            &target_subdir,
        )
    })
    .await
}

#[tauri::command]
pub async fn list_patch_files(
    app: tauri::AppHandle,
    patch_id: String,
) -> Result<Vec<PatchFileDetail>, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        patch_engine::list_patch_files(&conn, &patch_id)
    })
    .await
}

#[tauri::command]
pub async fn verify_game_patches(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<IntegrityReport, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        patch_engine::verify_game_patches_with_progress(&conn, &game_id, |stage, label, done, total| {
            emit_patch_progress(&app, "verify", &game_id, stage, label, done, total);
        })
    })
    .await
}

#[tauri::command]
pub async fn redeploy_game_patches(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<usize, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        patch_engine::redeploy_game_patches_with_progress(
            &conn,
            std::path::Path::new(&settings.patch_repo_root),
            &game_id,
            |stage, label, done, total| {
                emit_patch_progress(&app, "redeploy", &game_id, stage, label, done, total);
            },
        )
    })
    .await
}

#[tauri::command]
pub async fn get_directory_audit(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Vec<DirectoryAuditEntry>, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        patch_engine::get_directory_audit(&conn, &game_id)
    })
    .await
}

#[tauri::command]
pub async fn suggest_custom_save_paths(install_dir: String) -> Vec<CustomSaveSuggestion> {
    tauri::async_runtime::spawn_blocking(move || {
        custom_save::suggest_custom_save_paths(std::path::Path::new(install_dir.trim()))
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub async fn scan_live_saves(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<LiveSaveScanResult, AppError> {
    run_blocking(move || {
        let (game, settings) = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            (db::get_game(&conn, &game_id)?, db::get_settings(&conn)?)
        };
        let override_opt = if settings.steam_path_override.trim().is_empty() {
            None
        } else {
            Some(settings.steam_path_override.as_str())
        };
        let steam_root = steam::detect_steam_path(override_opt);
        Ok(custom_save::scan_live_saves(&game, steam_root.as_deref()))
    })
    .await
}

#[tauri::command]
pub async fn create_custom_snapshot(
    app: tauri::AppHandle,
    game_id: String,
    label: String,
    fallback_paths: Option<Vec<String>>,
    selected_files: Option<Vec<String>>,
) -> Result<SaveSnapshot, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let snap = custom_save::create_custom_snapshot_with_files(
            &conn,
            std::path::Path::new(&settings.save_backup_root),
            &game_id,
            &label,
            fallback_paths,
            selected_files,
        )?;
        if sync_vault::is_sync_configured(&settings) {
            sync_vault::spawn_background_game_push(app.clone(), game_id);
        }
        Ok(snap)
    })
    .await
}

#[tauri::command]
pub async fn import_external_save_snapshot(
    app: tauri::AppHandle,
    input: ImportSaveSnapshotInput,
) -> Result<ImportSaveSnapshotResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let gid = input.game_id.clone();
        let res = custom_save::import_external_save_snapshot(
            &conn,
            std::path::Path::new(&settings.save_backup_root),
            input,
        )?;
        if sync_vault::is_sync_configured(&settings) {
            sync_vault::spawn_background_game_push(app.clone(), gid);
        }
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn restore_custom_snapshot(
    app: tauri::AppHandle,
    snapshot_id: String,
) -> Result<RestoreResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        custom_save::restore_custom_snapshot(
            &conn,
            std::path::Path::new(&settings.save_backup_root),
            &snapshot_id,
        )
    })
    .await
}

#[tauri::command]
pub async fn list_save_snapshots(
    app: tauri::AppHandle,
    game_id: String,
) -> Result<Vec<SaveSnapshot>, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        db::list_save_snapshots_for_game(&conn, &game_id)
    })
    .await
}

#[tauri::command]
pub async fn list_all_save_snapshots(app: tauri::AppHandle) -> Result<Vec<SaveSnapshot>, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        db::list_all_save_snapshots(&conn)
    })
    .await
}

#[tauri::command]
pub async fn delete_save_snapshot(
    app: tauri::AppHandle,
    snapshot_id: String,
) -> Result<(), AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        custom_save::delete_snapshot(&conn, &snapshot_id)
    })
    .await
}

#[tauri::command]
pub fn update_save_snapshot_label(
    state: State<DbState>,
    snapshot_id: String,
    label: String,
) -> Result<SaveSnapshot, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::update_save_snapshot_label(&conn, &snapshot_id, &label)
}

#[tauri::command]
pub async fn cleanup_temp_cache(
    app: tauri::AppHandle,
    include_safety_backups: Option<bool>,
) -> Result<TempCacheCleanupResult, AppError> {
    run_blocking(move || {
        let active_mirrors: Vec<PathBuf> = {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            capture_state
                .sessions
                .lock()
                .map(|g| g.values().filter_map(|c| c.mirror_dir.clone()).collect())
                .unwrap_or_default()
        };
        let data_dir = app
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| db::default_app_data_dir());
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        patch_engine::cleanup_storage_full(
            &conn,
            &data_dir,
            std::path::Path::new(&settings.patch_repo_root),
            std::path::Path::new(&settings.save_backup_root),
            &active_mirrors,
            include_safety_backups.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn purge_game_archives(
    app: tauri::AppHandle,
    game_id: String,
    delete_patches: bool,
    delete_snapshots: bool,
) -> Result<PurgeGameArchivesResult, AppError> {
    run_blocking(move || {
        if !delete_patches && !delete_snapshots {
            return Ok(PurgeGameArchivesResult {
                deleted_patches: 0,
                deleted_snapshots: 0,
                freed_bytes: 0,
                game_removed: false,
            });
        }
        let covers_dir = resolve_covers_dir(&app);
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let game = db::get_game(&conn, &game_id)?;
        let repo_root = PathBuf::from(&settings.patch_repo_root);
        let save_root = PathBuf::from(&settings.save_backup_root);

        let mut deleted_patches = 0usize;
        let mut deleted_snapshots = 0usize;
        let mut freed_bytes = 0u64;

        if delete_patches {
            let mut patches = db::list_patches_for_game(&conn, &game_id)?;
            patches.sort_by(|a, b| {
                b.enable_order
                    .unwrap_or(0)
                    .cmp(&a.enable_order.unwrap_or(0))
            });
            for p in patches {
                let sz = if std::path::Path::new(&p.storage_dir).exists() {
                    system::dir_size_bytes(std::path::Path::new(&p.storage_dir))
                } else {
                    p.total_bytes.max(0) as u64
                };
                patch_engine::delete_patch(&conn, &repo_root, &p.id)?;
                deleted_patches += 1;
                freed_bytes = freed_bytes.saturating_add(sz);
            }
            for sub in ["patches", "originals"] {
                let dir = repo_root.join(sub).join(&game_id);
                if dir.is_dir() {
                    freed_bytes = freed_bytes.saturating_add(system::dir_size_bytes(&dir));
                    let _ = patch_engine::remove_dir_all_force(&dir);
                }
            }
        }

        if delete_snapshots {
            let snaps = db::list_save_snapshots_for_game(&conn, &game_id)?;
            for snap in snaps {
                let sz = if std::path::Path::new(&snap.backup_path).is_file() {
                    std::path::Path::new(&snap.backup_path)
                        .metadata()
                        .map(|m| m.len())
                        .unwrap_or(0)
                } else {
                    snap.total_bytes.max(0) as u64
                };
                custom_save::delete_snapshot(&conn, &snap.id)?;
                deleted_snapshots += 1;
                freed_bytes = freed_bytes.saturating_add(sz);
            }
            let game_save_dir = save_root.join("custom").join(&game_id);
            if game_save_dir.is_dir() {
                freed_bytes = freed_bytes.saturating_add(system::dir_size_bytes(&game_save_dir));
                custom_save::delete_all_game_save_files(&save_root, &game_id);
            }
        }

        let rem_patches: i64 = conn.query_row(
            "SELECT COUNT(*) FROM patches WHERE game_id = ?1",
            params![game_id],
            |row| row.get(0),
        )?;
        let rem_snaps: i64 = conn.query_row(
            "SELECT COUNT(*) FROM save_snapshots WHERE game_id = ?1",
            params![game_id],
            |row| row.get(0),
        )?;

        let mut game_removed = false;
        if rem_patches == 0 && rem_snaps == 0 && !game.dir_exists {
            db::delete_game_cover_files(&covers_dir, &game_id);
            conn.execute("DELETE FROM games WHERE id = ?1", params![game_id])?;
            db::prune_empty_game_groups(&conn)?;
            game_removed = true;
        } else if (deleted_patches > 0 || deleted_snapshots > 0)
            && sync_vault::is_sync_configured(&settings)
        {
            sync_vault::spawn_background_game_push(app.clone(), game_id);
        }
        if deleted_patches > 0 || game_removed {
            db::checkpoint_wal_truncate(&conn);
        }

        Ok(PurgeGameArchivesResult {
            deleted_patches,
            deleted_snapshots,
            freed_bytes,
            game_removed,
        })
    })
    .await
}

#[tauri::command]
pub async fn deduplicate_repo_hardlinks(
    app: tauri::AppHandle,
) -> Result<HardlinkDedupResult, AppError> {
    run_blocking(move || {
        let tasks = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            let settings = db::get_settings(&conn)?;
            patch_engine::collect_dedup_tasks(
                &conn,
                std::path::Path::new(&settings.patch_repo_root),
            )?
        };
        Ok(patch_engine::run_dedup_tasks(&tasks))
    })
    .await
}

#[tauri::command]
pub async fn prepare_uninstall(
    app: tauri::AppHandle,
    game_id: String,
    options: CleanupOptions,
) -> Result<CleanupReport, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let app_for_progress = app.clone();
        let gid_for_progress = game_id.clone();
        let report = cleanup::prepare_uninstall_with_progress(
            &conn,
            &settings,
            &game_id,
            options,
            |stage, label, done, total| {
                emit_patch_progress(
                    &app_for_progress,
                    "cleanup",
                    &gid_for_progress,
                    stage,
                    label,
                    done,
                    total,
                );
            },
        )?;
        if report.deleted_patches > 0 || report.deleted_snapshots > 0 {
            db::checkpoint_wal_truncate(&conn);
            if sync_vault::is_sync_configured(&settings) {
                sync_vault::spawn_background_game_push(app.clone(), game_id);
            }
        }
        Ok(report)
    })
    .await
}

#[tauri::command]
pub fn get_settings(state: State<DbState>) -> Result<AppSettings, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    db::get_settings(&conn)
}

#[tauri::command]
pub fn update_settings(
    app: tauri::AppHandle,
    state: State<DbState>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
    let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
    let prev = db::get_settings(&conn)?;
    let changed_auto_start = prev.auto_start != settings.auto_start;
    if changed_auto_start {
        system::sync_auto_start(settings.auto_start)?;
    }
    let saved = match db::update_settings(&conn, &settings) {
        Ok(s) => s,
        Err(e) => {
            if changed_auto_start {
                let _ = system::sync_auto_start(prev.auto_start);
            }
            return Err(e);
        }
    };
    if let Some(prefs) = app.try_state::<db::AppRuntimePrefs>() {
        prefs.minimize_to_tray.store(
            saved.close_action == "minimize_to_tray",
            std::sync::atomic::Ordering::Relaxed,
        );
    }
    Ok(saved)
}

#[tauri::command]
pub async fn migrate_storage_root(
    app: tauri::AppHandle,
    kind: String,
    new_root: String,
    move_existing: bool,
) -> Result<StorageMigrationResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        storage_migrate::migrate_storage_root(
            &conn,
            &kind,
            std::path::Path::new(new_root.trim()),
            move_existing,
        )
    })
    .await
}

#[tauri::command]
pub async fn export_game_bundle(
    app: tauri::AppHandle,
    input: ExportGameBundleInput,
) -> Result<ExportGameBundleResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        bundle::export_game_bundle(&conn, input)
    })
    .await
}

#[tauri::command]
pub async fn inspect_game_bundle(
    app: tauri::AppHandle,
    bundle_path: String,
) -> Result<InspectGameBundleResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        bundle::inspect_game_bundle(&conn, std::path::Path::new(bundle_path.trim()))
    })
    .await
}

#[tauri::command]
pub async fn import_game_bundle(
    app: tauri::AppHandle,
    input: ImportGameBundleInput,
) -> Result<ImportGameBundleResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        bundle::import_game_bundle(&conn, input)
    })
    .await
}

#[tauri::command]
pub async fn sync_vault_now(
    app: tauri::AppHandle,
    game_id: Option<String>,
) -> Result<SyncVaultReport, AppError> {
    run_blocking(move || sync_vault::sync_vault_now_detached(&app, game_id.as_deref(), true))
        .await
}

#[tauri::command]
pub async fn apply_remote_sync_plan(
    app: tauri::AppHandle,
    game_id: String,
    apply_save_snapshot_id: Option<String>,
    align_patch_states: bool,
) -> Result<ApplyRemoteSyncResult, AppError> {
    run_blocking(move || {
        let state = app.state::<DbState>();
        let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
        let settings = db::get_settings(&conn)?;
        let res = sync_vault::apply_remote_sync_plan(
            &conn,
            &settings,
            &game_id,
            apply_save_snapshot_id.as_deref(),
            align_patch_states,
        )?;
        if sync_vault::is_sync_configured(&settings) {
            sync_vault::spawn_background_game_push(app.clone(), game_id);
        }
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn test_webdav_connection(
    url: String,
    username: String,
    password: String,
) -> Result<String, AppError> {
    run_blocking(move || {
        let transport = webdav::WebDavTransport::new(&url, &username, &password)?;
        transport.test_connection()
    })
    .await
}

#[tauri::command]
pub async fn get_storage_stats(app: tauri::AppHandle) -> Result<StorageStats, AppError> {
    run_blocking(move || {
        let active_mirrors: std::collections::HashSet<PathBuf> = {
            let capture_state = app.state::<patch_engine::ExeCaptureState>();
            capture_state
                .sessions
                .lock()
                .map(|g| g.values().filter_map(|c| c.mirror_dir.clone()).collect())
                .unwrap_or_default()
        };
        let (settings, install_dirs) = {
            let state = app.state::<DbState>();
            let conn = state.0.lock().map_err(|_| AppError::Other("数据库锁异常".into()))?;
            let settings = db::get_settings(&conn)?;
            let dirs = db::list_game_install_dirs(&conn)?;
            (settings, dirs)
        };
        let data_dir = app
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| db::default_app_data_dir());
        Ok(system::compute_storage_stats_detailed(
            &data_dir,
            &settings,
            &install_dirs,
            &active_mirrors,
        ))
    })
    .await
}

#[tauri::command]
pub fn get_auto_backup_status(
    state: State<auto_backup::AutoBackupRuntimeState>,
) -> Result<AutoBackupStatus, AppError> {
    let guard = state
        .0
        .lock()
        .map_err(|_| AppError::Other("自动备份状态锁异常".into()))?;
    Ok(guard.clone())
}

#[tauri::command]
pub fn open_app_data_dir(app: tauri::AppHandle) -> Result<(), AppError> {
    let data_dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| db::default_app_data_dir());
    if !data_dir.exists() {
        std::fs::create_dir_all(&data_dir)?;
    }
    open_in_explorer(data_dir.to_string_lossy().into_owned(), false)
}
