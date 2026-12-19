use crate::auto_backup;
use crate::custom_save;
use crate::db;
use crate::error::AppError;
use crate::models::{AppSettings, CleanupOptions, CleanupReport, SaveSnapshot};
use crate::patch_engine;
use rusqlite::{params, Connection};
use std::path::Path;

pub fn prepare_uninstall(
    conn: &Connection,
    settings: &AppSettings,
    game_id: &str,
    options: CleanupOptions,
) -> Result<CleanupReport, AppError> {
    prepare_uninstall_with_progress(conn, settings, game_id, options, |_, _, _, _| {})
}

pub fn prepare_uninstall_with_progress<F>(
    conn: &Connection,
    settings: &AppSettings,
    game_id: &str,
    options: CleanupOptions,
    on_progress: F,
) -> Result<CleanupReport, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    let game = db::get_game(conn, game_id)?;
    let save_root = Path::new(&settings.save_backup_root);
    let repo_root = Path::new(&settings.patch_repo_root);

    let mut created_snapshots: Vec<SaveSnapshot> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    // 1. Disable all active patches in reverse enable_order first so the game dir is pristine
    let mut stmt = conn.prepare(
        "SELECT id FROM patches
         WHERE game_id = ?1 AND enabled = 1
         ORDER BY COALESCE(enable_order, 0) DESC",
    )?;
    let ids: Vec<String> = stmt
        .query_map(params![game.id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut disabled_patches = 0usize;
    let mut removed_files = 0usize;
    let mut restored_originals = 0usize;

    for pid in ids {
        let res = patch_engine::disable_patch_with_progress(conn, repo_root, &pid, |stage, label, done, total| {
            on_progress(stage, label, done, total);
        })?;
        disabled_patches += 1;
        removed_files += res.removed_files;
        restored_originals += res.restored_originals;
    }

    let mut deleted_patches = 0usize;
    let mut deleted_snapshots = 0usize;
    let mut freed_bytes = 0u64;

    // 2. Optionally purge archived Mod / Patch repository packages for this game
    if options.delete_patches {
        let mut patches = db::list_patches_for_game(conn, &game.id)?;
        patches.sort_by(|a, b| {
            b.enable_order
                .unwrap_or(0)
                .cmp(&a.enable_order.unwrap_or(0))
                .then_with(|| b.created_at.cmp(&a.created_at))
        });
        let total_patches = patches.len();
        for (idx, patch) in patches.into_iter().enumerate() {
            on_progress(
                "delete_patches",
                "正在清理补丁仓库归档",
                idx,
                total_patches,
            );
            let sz = patch.total_bytes.max(0) as u64;
            patch_engine::delete_patch(conn, repo_root, &patch.id)?;
            deleted_patches += 1;
            freed_bytes = freed_bytes.saturating_add(sz);
            on_progress(
                "delete_patches",
                "正在清理补丁仓库归档",
                idx + 1,
                total_patches,
            );
        }
    }

    // 3. Mutually exclusive save handling: either delete archived save snapshots OR create a pre-uninstall backup
    if options.delete_snapshots && !options.backup_saves {
        let snaps = db::list_save_snapshots_for_game(conn, &game.id)?;
        let total_snaps = snaps.len();
        for (idx, snap) in snaps.into_iter().enumerate() {
            on_progress(
                "delete_snapshots",
                "正在清理历史存档快照",
                idx,
                total_snaps,
            );
            let p = Path::new(&snap.backup_path);
            let sz = if p.is_file() {
                std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
            } else {
                snap.total_bytes.max(0) as u64
            };
            custom_save::delete_snapshot(conn, &snap.id)?;
            deleted_snapshots += 1;
            freed_bytes = freed_bytes.saturating_add(sz);
            on_progress(
                "delete_snapshots",
                "正在清理历史存档快照",
                idx + 1,
                total_snaps,
            );
        }
        let game_save_dir = save_root.join("custom").join(&game.id);
        if game_save_dir.is_dir() {
            freed_bytes = freed_bytes.saturating_add(crate::system::dir_size_bytes(&game_save_dir));
            custom_save::delete_all_game_save_files(save_root, &game.id);
        }
    } else if options.backup_saves && options.use_custom_save {
        on_progress("backup_saves", "正在备份当前存档", 0, 1);
        let fallback_paths = if game.custom_save_paths.is_empty() {
            let resolved = auto_backup::resolve_save_paths_for_game(settings, &game);
            if resolved.is_empty() {
                None
            } else {
                Some(resolved)
            }
        } else {
            None
        };
        if !game.custom_save_paths.is_empty() || fallback_paths.is_some() {
            match custom_save::create_custom_snapshot(
                conn,
                save_root,
                &game.id,
                "卸载前归档",
                fallback_paths,
            ) {
                Ok(snap) => created_snapshots.push(snap),
                Err(e) => warnings.push(format!("卸载前自动备份存档失败: {e}")),
            }
        }
        on_progress("backup_saves", "正在备份当前存档", 1, 1);
    }

    db::set_game_keep_when_uninstalled(conn, &game.id, options.keep_when_uninstalled)?;

    let remaining_enabled_patches: i64 = conn.query_row(
        "SELECT COUNT(*) FROM patches WHERE game_id = ?1 AND enabled = 1",
        params![game.id],
        |row| row.get(0),
    )?;
    let remaining_original_backups: i64 = conn.query_row(
        "SELECT COUNT(*) FROM original_backups WHERE game_id = ?1",
        params![game.id],
        |row| row.get(0),
    )?;

    let steam_uninstall_url = game
        .steam_app_id
        .as_ref()
        .map(|app_id| format!("steam://uninstall/{app_id}"));

    Ok(CleanupReport {
        game_id: game.id,
        game_name: game.name,
        created_snapshots,
        disabled_patches,
        removed_files,
        restored_originals,
        deleted_patches,
        deleted_snapshots,
        freed_bytes,
        remaining_enabled_patches,
        remaining_original_backups,
        steam_uninstall_url,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ImportPatchInput;
    use std::fs::File;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;

    #[test]
    fn pre_uninstall_cleanup_archives_saves_and_leaves_zero_patch_residuals() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("SenrenGame");
        let save_dir = game_dir.join("savedata");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&save_root).unwrap();
        std::fs::create_dir_all(&save_dir).unwrap();

        std::fs::write(game_dir.join("data.xp3"), b"VANILLA").unwrap();
        std::fs::write(save_dir.join("slot1.dat"), b"MY_SAVE").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let settings = db::update_settings(
            &conn,
            &AppSettings {
                patch_repo_root: repo_root.to_string_lossy().into_owned(),
                save_backup_root: save_root.to_string_lossy().into_owned(),
                steam_path_override: String::new(),
                theme: "light".into(),
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game = db::insert_manual_game(
            &conn,
            "SenrenGame",
            &game_dir.to_string_lossy(),
            vec![save_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        let zip_path = tmp.path().join("patch.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("data.xp3", opts).unwrap();
            w.write_all(b"PATCHED").unwrap();
            w.start_file("adult.xp3", opts).unwrap();
            w.write_all(b"ADULT").unwrap();
            w.finish().unwrap();
        }

        let patch = patch_engine::import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game.id.clone(),
                source_path: zip_path.to_string_lossy().into_owned(),
                name: "Adult Patch".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: None,
            },
        )
        .unwrap();

        patch_engine::enable_patch(&conn, &repo_root, &patch.id, false).unwrap();
        assert!(game_dir.join("adult.xp3").exists());

        let report = prepare_uninstall(
            &conn,
            &settings,
            &game.id,
            CleanupOptions {
                backup_saves: true,
                use_custom_save: true,
                delete_patches: false,
                delete_snapshots: false,
                keep_when_uninstalled: false,
            },
        )
        .unwrap();

        assert_eq!(report.created_snapshots.len(), 1);
        assert_eq!(report.created_snapshots[0].label, "卸载前归档");
        assert_eq!(report.disabled_patches, 1);
        assert_eq!(report.removed_files, 1);
        assert_eq!(report.restored_originals, 1);
        assert_eq!(report.deleted_patches, 0);
        assert_eq!(report.deleted_snapshots, 0);
        assert_eq!(report.remaining_enabled_patches, 0);
        assert_eq!(report.remaining_original_backups, 0);

        // Game directory is pristine again
        assert!(!game_dir.join("adult.xp3").exists());
        assert_eq!(std::fs::read(game_dir.join("data.xp3")).unwrap(), b"VANILLA");

        // Patch package in ModVault repo remains intact for future reinstallation
        assert!(Path::new(&patch.storage_dir).is_dir());
    }

    #[test]
    fn pre_uninstall_cleanup_deletes_patches_and_snapshots_when_selected() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("TestGame");
        let save_dir = game_dir.join("savedata");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&save_root).unwrap();
        std::fs::create_dir_all(&save_dir).unwrap();

        std::fs::write(game_dir.join("data.xp3"), b"VANILLA").unwrap();
        std::fs::write(save_dir.join("slot1.dat"), b"MY_SAVE").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let settings = db::update_settings(
            &conn,
            &AppSettings {
                patch_repo_root: repo_root.to_string_lossy().into_owned(),
                save_backup_root: save_root.to_string_lossy().into_owned(),
                steam_path_override: String::new(),
                theme: "light".into(),
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game = db::insert_manual_game(
            &conn,
            "TestGame",
            &game_dir.to_string_lossy(),
            vec![save_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        let zip_path = tmp.path().join("patch.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("data.xp3", opts).unwrap();
            w.write_all(b"PATCHED").unwrap();
            w.start_file("adult.xp3", opts).unwrap();
            w.write_all(b"ADULT").unwrap();
            w.finish().unwrap();
        }

        let patch = patch_engine::import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game.id.clone(),
                source_path: zip_path.to_string_lossy().into_owned(),
                name: "Adult Patch".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: None,
            },
        )
        .unwrap();
        patch_engine::enable_patch(&conn, &repo_root, &patch.id, false).unwrap();

        let snap = custom_save::create_custom_snapshot(
            &conn,
            &save_root,
            &game.id,
            "手动存档",
            None,
        )
        .unwrap();
        assert!(Path::new(&snap.backup_path).is_file());

        let report = prepare_uninstall(
            &conn,
            &settings,
            &game.id,
            CleanupOptions {
                backup_saves: false,
                use_custom_save: false,
                delete_patches: true,
                delete_snapshots: true,
                keep_when_uninstalled: false,
            },
        )
        .unwrap();

        assert_eq!(report.disabled_patches, 1);
        assert_eq!(report.removed_files, 1);
        assert_eq!(report.restored_originals, 1);
        assert_eq!(report.deleted_patches, 1);
        assert_eq!(report.deleted_snapshots, 1);
        assert!(report.freed_bytes > 0);
        assert_eq!(report.remaining_enabled_patches, 0);
        assert!(report.created_snapshots.is_empty());

        assert!(!game_dir.join("adult.xp3").exists());
        assert_eq!(std::fs::read(game_dir.join("data.xp3")).unwrap(), b"VANILLA");
        assert!(!Path::new(&patch.storage_dir).exists());
        assert!(!Path::new(&snap.backup_path).exists());
        assert!(db::list_patches_for_game(&conn, &game.id).unwrap().is_empty());
        assert!(db::list_save_snapshots_for_game(&conn, &game.id).unwrap().is_empty());
    }
}
