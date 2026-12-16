use crate::db;
use crate::error::AppError;
use crate::models::StorageMigrationResult;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

fn norm_win_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn verify_writable_dir(dir: &Path) -> Result<(), AppError> {
    std::fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".modvault_probe_{}", uuid::Uuid::new_v4()));
    std::fs::write(&probe, b"ok")?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

fn count_dir_files_and_bytes(dir: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    if !dir.is_dir() {
        return (0, 0);
    }
    for entry in WalkDir::new(dir).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_file() {
            files += 1;
            if let Ok(meta) = entry.metadata() {
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    (files, bytes)
}

fn move_dir_contents(src_sub: &Path, dst_sub: &Path) -> Result<(usize, u64), AppError> {
    if !src_sub.is_dir() {
        return Ok((0, 0));
    }

    // Fast path: same-volume directory rename when destination doesn't exist yet.
    if !dst_sub.exists() {
        if let Some(parent) = dst_sub.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::rename(src_sub, dst_sub).is_ok() {
            return Ok(count_dir_files_and_bytes(dst_sub));
        }
    }

    std::fs::create_dir_all(dst_sub)?;
    let mut moved_files = 0usize;
    let mut moved_bytes = 0u64;

    for entry in WalkDir::new(src_sub).min_depth(1).into_iter().filter_map(Result::ok) {
        let Ok(rel) = entry.path().strip_prefix(src_sub) else {
            continue;
        };
        let target = dst_sub.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let expected_len = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if target.exists() {
            // Destination already has this file; verify both length AND SHA-256 match before skipping.
            let target_len = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(u64::MAX);
            let same_content = target_len == expected_len
                && match (
                    crate::patch_engine::sha256_file(entry.path()),
                    crate::patch_engine::sha256_file(&target),
                ) {
                    (Ok(src_h), Ok(dst_h)) => src_h == dst_h,
                    _ => false,
                };
            if same_content {
                let _ = crate::patch_engine::remove_file_force(entry.path());
                moved_files += 1;
                moved_bytes = moved_bytes.saturating_add(expected_len);
                continue;
            }
            crate::patch_engine::remove_file_force(&target)?;
        }

        if std::fs::rename(entry.path(), &target).is_err() {
            let tmp_target = target.with_extension(format!(
                "{}.modvault_tmp",
                target
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("part")
            ));
            std::fs::copy(entry.path(), &tmp_target)?;
            let copied_len = std::fs::metadata(&tmp_target)?.len();
            if copied_len != expected_len {
                let _ = std::fs::remove_file(&tmp_target);
                return Err(AppError::Other(format!(
                    "迁移文件校验失败: {}",
                    entry.path().display()
                )));
            }
            if target.exists() {
                let _ = crate::patch_engine::remove_file_force(&target);
            }
            std::fs::rename(&tmp_target, &target)?;
            crate::patch_engine::remove_file_force(entry.path())?;
        }
        moved_files += 1;
        moved_bytes = moved_bytes.saturating_add(expected_len);
    }

    for entry in WalkDir::new(src_sub)
        .contents_first(true)
        .into_iter()
        .filter_map(Result::ok)
    {
        if entry.file_type().is_dir() {
            let _ = std::fs::remove_dir(entry.path());
        }
    }

    Ok((moved_files, moved_bytes))
}

fn rebase_path_under_root(old_root: &Path, new_root: &Path, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw_path = Path::new(trimmed);
    if !raw_path.is_absolute() {
        return Some(
            db::resolve_stored_path(new_root, trimmed)
                .to_string_lossy()
                .into_owned(),
        );
    }
    let old_raw = old_root.to_string_lossy();
    let old_clean = old_raw.strip_prefix(r"\\?\").unwrap_or(&old_raw);
    let raw_clean = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);

    let old_segs: Vec<&str> = old_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let raw_segs: Vec<&str> = raw_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if old_segs.is_empty() || raw_segs.len() < old_segs.len() {
        return None;
    }
    if !old_segs
        .iter()
        .zip(raw_segs.iter())
        .all(|(o, r)| o.to_lowercase() == r.to_lowercase())
    {
        return None;
    }

    let mut out = new_root.to_path_buf();
    for seg in &raw_segs[old_segs.len()..] {
        out.push(seg);
    }
    Some(out.to_string_lossy().into_owned())
}

pub fn migrate_storage_root(
    conn: &Connection,
    kind: &str,
    new_root: &Path,
    move_existing: bool,
) -> Result<StorageMigrationResult, AppError> {
    let clean_kind = match kind.trim() {
        "patch_repo" => "patch_repo",
        "save_backup" => "save_backup",
        other => return Err(AppError::InvalidInput(format!("未知存储类型: {other}"))),
    };

    if new_root.as_os_str().is_empty() || new_root.parent().is_none() {
        return Err(AppError::InvalidInput("请选择有效的非根目录作为目标路径".into()));
    }

    let mut settings = db::get_settings(conn)?;
    let old_root = PathBuf::from(if clean_kind == "patch_repo" {
        settings.patch_repo_root.trim()
    } else {
        settings.save_backup_root.trim()
    });

    let old_norm = norm_win_key(&old_root);
    let new_norm = norm_win_key(new_root);
    if old_norm == new_norm {
        return Ok(StorageMigrationResult {
            kind: clean_kind.to_string(),
            old_root: old_root.to_string_lossy().into_owned(),
            new_root: new_root.to_string_lossy().into_owned(),
            moved_files: 0,
            moved_bytes: 0,
            updated_records: 0,
        });
    }

    if new_norm.starts_with(&format!("{old_norm}\\"))
        || (move_existing && old_norm.starts_with(&format!("{new_norm}\\")))
    {
        return Err(AppError::InvalidInput(
            "目标目录与当前目录存在包含关系，无法直接迁移，请改选独立文件夹".into(),
        ));
    }

    verify_writable_dir(new_root)?;

    let mut moved_files = 0usize;
    let mut moved_bytes = 0u64;
    let mut updated_records = 0usize;

    if move_existing && old_root.is_dir() {
        let managed_subdirs: &[&str] = if clean_kind == "patch_repo" {
            &["patches", "originals"]
        } else {
            &["custom"]
        };
        for sub in managed_subdirs {
            let (cnt, bytes) = move_dir_contents(&old_root.join(sub), &new_root.join(sub))?;
            moved_files += cnt;
            moved_bytes = moved_bytes.saturating_add(bytes);
        }

        conn.execute("BEGIN IMMEDIATE", [])?;
        let tx_res: Result<(), AppError> = (|| {
            if clean_kind == "patch_repo" {
                let patch_rows: Vec<(String, String)> = {
                    let mut stmt = conn.prepare("SELECT id, storage_dir FROM patches")?;
                    let iter = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    iter.filter_map(Result::ok).collect()
                };
                for (pid, sdir) in patch_rows {
                    if let Some(rebased) = rebase_path_under_root(&old_root, new_root, &sdir) {
                        conn.execute(
                            "UPDATE patches SET storage_dir = ?1 WHERE id = ?2",
                            params![rebased, pid],
                        )?;
                        updated_records += 1;
                    }
                }

                let orig_rows: Vec<(String, String, String)> = {
                    let mut stmt = conn.prepare(
                        "SELECT game_id, rel_path, backup_file_path FROM original_backups",
                    )?;
                    let iter = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                    iter.filter_map(Result::ok).collect()
                };
                for (gid, rel, bpath) in orig_rows {
                    if let Some(rebased) = rebase_path_under_root(&old_root, new_root, &bpath) {
                        conn.execute(
                            "UPDATE original_backups SET backup_file_path = ?1 WHERE game_id = ?2 AND rel_path = ?3",
                            params![rebased, gid, rel],
                        )?;
                        updated_records += 1;
                    }
                }
            } else {
                let snap_rows: Vec<(String, String)> = {
                    let mut stmt = conn.prepare("SELECT id, backup_path FROM save_snapshots")?;
                    let iter = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    iter.filter_map(Result::ok).collect()
                };
                for (sid, bpath) in snap_rows {
                    if let Some(rebased) = rebase_path_under_root(&old_root, new_root, &bpath) {
                        conn.execute(
                            "UPDATE save_snapshots SET backup_path = ?1 WHERE id = ?2",
                            params![rebased, sid],
                        )?;
                        updated_records += 1;
                    }
                }
            }
            Ok(())
        })();

        match tx_res {
            Ok(()) => {
                conn.execute("COMMIT", [])?;
            }
            Err(err) => {
                let _ = conn.execute("ROLLBACK", []);
                return Err(err);
            }
        }
    }

    let new_root_str = new_root.to_string_lossy().into_owned();
    if clean_kind == "patch_repo" {
        settings.patch_repo_root = new_root_str.clone();
    } else {
        settings.save_backup_root = new_root_str.clone();
    }
    db::update_settings(conn, &settings)?;
    db::checkpoint_wal_truncate(conn);

    Ok(StorageMigrationResult {
        kind: clean_kind.to_string(),
        old_root: old_root.to_string_lossy().into_owned(),
        new_root: new_root_str,
        moved_files,
        moved_bytes,
        updated_records,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom_save;
    use crate::models::ImportPatchInput;
    use crate::patch_engine;
    use tempfile::tempdir;

    #[test]
    fn migrates_patch_repo_and_save_backup_and_rebases_db_paths() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let old_repo = tmp.path().join("old_repo");
        let new_repo = tmp.path().join("new_repo");
        let old_saves = tmp.path().join("old_saves");
        let new_saves = tmp.path().join("new_saves");
        let game_dir = tmp.path().join("GameDir");
        let save_dir = game_dir.join("savedata");
        std::fs::create_dir_all(&save_dir).unwrap();
        std::fs::write(game_dir.join("core.dat"), b"ORIGINAL").unwrap();
        std::fs::write(save_dir.join("slot1.sav"), b"SAVE_V1").unwrap();

        let mod_src = tmp.path().join("ModFolder");
        std::fs::create_dir_all(&mod_src).unwrap();
        std::fs::write(mod_src.join("core.dat"), b"MODDED").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        db::update_settings(
            &conn,
            &crate::models::AppSettings {
                patch_repo_root: old_repo.to_string_lossy().into_owned(),
                save_backup_root: old_saves.to_string_lossy().into_owned(),
                ..crate::models::AppSettings::default()
            },
        )
        .unwrap();

        let game = db::insert_manual_game(
            &conn,
            "MigrateTest",
            &game_dir.to_string_lossy(),
            vec![save_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        let patch = patch_engine::import_patch(
            &conn,
            &old_repo,
            ImportPatchInput {
                game_id: game.id.clone(),
                source_path: mod_src.to_string_lossy().into_owned(),
                name: "TestMod".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("mod".into()),
            },
        )
        .unwrap();
        patch_engine::enable_patch(&conn, &old_repo, &patch.id, false).unwrap();

        let snap = custom_save::create_custom_snapshot(
            &conn,
            &old_saves,
            &game.id,
            "存档一",
            None,
        )
        .unwrap();

        // Reject nested destination
        assert!(migrate_storage_root(&conn, "patch_repo", &old_repo.join("sub"), true).is_err());

        // Migrate patch_repo
        let rep_res = migrate_storage_root(&conn, "patch_repo", &new_repo, true).unwrap();
        assert_eq!(rep_res.moved_files, 2); // 1 patch file + 1 original backup
        assert!(rep_res.updated_records >= 2);
        let moved_patch = db::get_patch(&conn, &patch.id).unwrap();
        assert!(Path::new(&moved_patch.storage_dir).starts_with(&new_repo));
        assert!(Path::new(&moved_patch.storage_dir).join("core.dat").is_file());

        // Disabling patch must restore original from rebased originals path
        patch_engine::disable_patch(&conn, &new_repo, &patch.id).unwrap();
        assert_eq!(std::fs::read(game_dir.join("core.dat")).unwrap(), b"ORIGINAL");

        // Migrate save_backup
        let sav_res = migrate_storage_root(&conn, "save_backup", &new_saves, true).unwrap();
        assert_eq!(sav_res.moved_files, 1);
        assert_eq!(sav_res.updated_records, 1);
        let snaps = db::list_save_snapshots_for_game(&conn, &game.id).unwrap();
        assert_eq!(snaps[0].id, snap.id);
        assert!(Path::new(&snaps[0].backup_path).starts_with(&new_saves));
        assert!(Path::new(&snaps[0].backup_path).is_file());

        // Restoring save snapshot from migrated path works
        std::fs::write(save_dir.join("slot1.sav"), b"CORRUPT").unwrap();
        custom_save::restore_custom_snapshot(&conn, &new_saves, &snap.id).unwrap();
        assert_eq!(std::fs::read(save_dir.join("slot1.sav")).unwrap(), b"SAVE_V1");
    }
}
