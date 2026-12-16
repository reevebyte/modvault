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
    let game = db::get_game(conn, game_id)?;
    let save_root = Path::new(&settings.save_backup_root);
    let repo_root = Path::new(&settings.patch_repo_root);

    let mut created_snapshots: Vec<SaveSnapshot> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    if options.backup_saves && options.use_custom_save {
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
    }

    // Disable all active patches in reverse enable_order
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
        let res = patch_engine::disable_patch(conn, repo_root, &pid)?;
        disabled_patches += 1;
        removed_files += res.removed_files;
        restored_originals += res.restored_originals;
    }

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
            },
        )
        .unwrap();

        assert_eq!(report.created_snapshots.len(), 1);
        assert_eq!(report.created_snapshots[0].label, "卸载前归档");
        assert_eq!(report.disabled_patches, 1);
        assert_eq!(report.removed_files, 1);
        assert_eq!(report.restored_originals, 1);
        assert_eq!(report.remaining_enabled_patches, 0);
        assert_eq!(report.remaining_original_backups, 0);

        // Game directory is pristine again
        assert!(!game_dir.join("adult.xp3").exists());
        assert_eq!(std::fs::read(game_dir.join("data.xp3")).unwrap(), b"VANILLA");

        // Patch package in ModVault repo remains intact for future reinstallation
        assert!(Path::new(&patch.storage_dir).is_dir());
    }
}
