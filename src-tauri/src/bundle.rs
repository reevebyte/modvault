use crate::custom_save::{self, PortableEnv};
use crate::db;
use crate::error::AppError;
use crate::models::{
    BundlePatchPreview, BundleSnapshotPreview, ExportGameBundleInput, ExportGameBundleResult,
    Game, ImportGameBundleInput, ImportGameBundleResult, InspectGameBundleResult, Patch,
    SaveSnapshot,
};
use crate::patch_engine::{self, join_rel_path, sha256_file};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundlePatchEntry {
    id: String,
    name: String,
    version: String,
    notes: String,
    category: String,
    enabled: bool,
    enable_order: Option<i64>,
    file_count: usize,
    total_bytes: u64,
    content_sha256: String,
    files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundleSnapshotEntry {
    id: String,
    label: String,
    file_count: usize,
    total_bytes: u64,
    created_at: i64,
    content_fingerprint: String,
    archive_entry: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundleManifest {
    schema_version: u32,
    exported_at: i64,
    source_device_name: String,
    game_name: String,
    sync_key: String,
    steam_app_id: Option<String>,
    patches: Vec<BundlePatchEntry>,
    snapshots: Vec<BundleSnapshotEntry>,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct TempFileGuard(PathBuf, bool);

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self(path, true)
    }
    fn disarm(&mut self) {
        self.1 = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.1 {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

pub fn compute_patch_content_sha256(conn: &Connection, patch_id: &str) -> Result<String, AppError> {
    if let Some(cached) = db::get_patch_content_sha256_cached(conn, patch_id)? {
        return Ok(cached);
    }
    let files = db::list_patch_files(conn, patch_id)?;
    let mut pairs: Vec<(String, String)> = files
        .into_iter()
        .map(|f| (f.rel_path.replace('\\', "/").to_ascii_lowercase(), f.sha256.to_ascii_lowercase()))
        .collect();
    pairs.sort();
    let mut hasher = Sha256::new();
    for (rel, hash) in pairs {
        hasher.update(rel.as_bytes());
        hasher.update(b"=");
        hasher.update(hash.as_bytes());
        hasher.update(b"\n");
    }
    let hex_hash = hex::encode(hasher.finalize());
    let _ = db::set_patch_content_sha256_cached(conn, patch_id, &hex_hash);
    Ok(hex_hash)
}

fn match_local_game(
    games: &[Game],
    steam_app_id: Option<&str>,
    sync_key: &str,
    game_name: &str,
) -> Option<Game> {
    if let Some(app_id) = steam_app_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(g) = games
            .iter()
            .find(|g| g.steam_app_id.as_deref() == Some(app_id))
        {
            return Some(g.clone());
        }
    }
    if !sync_key.trim().is_empty() {
        if let Some(g) = games.iter().find(|g| g.sync_key == sync_key) {
            return Some(g.clone());
        }
    }
    let name_lower = game_name.trim().to_lowercase();
    games
        .iter()
        .find(|g| g.name.trim().to_lowercase() == name_lower)
        .cloned()
}

pub fn export_game_bundle(
    conn: &Connection,
    input: ExportGameBundleInput,
) -> Result<ExportGameBundleResult, AppError> {
    let game = db::get_game(conn, &input.game_id)?;
    let out_raw = input.output_path.trim();
    if out_raw.is_empty() {
        return Err(AppError::InvalidInput("请指定导出文件路径".into()));
    }
    let out_path = PathBuf::from(out_raw);
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let settings = db::get_settings(conn)?;
    let repo_root = PathBuf::from(&settings.patch_repo_root);
    let save_root = PathBuf::from(&settings.save_backup_root);

    let all_patches = db::list_patches_for_game(conn, &game.id)?;
    let selected_patch_set: HashSet<&str> = input.patch_ids.iter().map(String::as_str).collect();
    let patches_to_export: Vec<Patch> = all_patches
        .into_iter()
        .filter(|p| selected_patch_set.contains(p.id.as_str()))
        .collect();

    let all_snaps = db::list_save_snapshots_for_game(conn, &game.id)?;
    let selected_snap_set: HashSet<&str> = input.snapshot_ids.iter().map(String::as_str).collect();
    let snaps_to_export: Vec<SaveSnapshot> = all_snaps
        .into_iter()
        .filter(|s| selected_snap_set.contains(s.id.as_str()))
        .collect();

    if patches_to_export.is_empty() && snaps_to_export.is_empty() {
        return Err(AppError::InvalidInput(
            "请至少选择一个 Mod/补丁 或 存档快照".into(),
        ));
    }

    let stage = TempDirGuard(
        std::env::temp_dir().join(format!("modvault_bundle_exp_{}", uuid::Uuid::new_v4())),
    );
    std::fs::create_dir_all(&stage.0)?;

    let env = PortableEnv::for_conn_game(conn, &game.id);
    let tmp_out = out_path.with_extension(format!("mvpack.modvault_tmp_{}", uuid::Uuid::new_v4()));
    let mut tmp_guard = TempFileGuard::new(tmp_out.clone());
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored_opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    let mut bundle_patches = Vec::with_capacity(patches_to_export.len());
    let mut bundle_snaps = Vec::with_capacity(snaps_to_export.len());
    let mut total_bytes = 0u64;

    {
        let out_file = File::create(&tmp_out)?;
        let mut writer = zip::ZipWriter::new(out_file);

        for p in &patches_to_export {
            let p_storage = db::resolve_stored_path(&repo_root, &p.storage_dir);
            if !p_storage.is_dir() {
                return Err(AppError::NotFound(format!(
                    "找不到补丁仓库目录: {}",
                    p_storage.display()
                )));
            }
            let files = db::list_patch_files(conn, &p.id)?;
            let mut rels = Vec::with_capacity(files.len());
            let mut patch_bytes = 0u64;
            for pf in &files {
                let src_file = join_rel_path(&p_storage, &pf.rel_path)?;
                if !src_file.is_file() {
                    return Err(AppError::NotFound(format!(
                        "补丁文件缺失: {}",
                        src_file.display()
                    )));
                }
                let rel_posix = pf.rel_path.replace('\\', "/");
                let entry_name = format!("patches/{}/files/{}", p.id, rel_posix);
                let sz = std::fs::metadata(&src_file)?.len();
                writer.start_file(&entry_name, opts)?;
                let mut f = File::open(&src_file)?;
                io::copy(&mut f, &mut writer)?;
                patch_bytes = patch_bytes.saturating_add(sz);
                total_bytes = total_bytes.saturating_add(sz);
                rels.push(rel_posix);
            }
            let content_sha256 = compute_patch_content_sha256(conn, &p.id)?;
            bundle_patches.push(BundlePatchEntry {
                id: p.id.clone(),
                name: p.name.clone(),
                version: p.version.clone(),
                notes: p.notes.clone(),
                category: p.category.clone(),
                enabled: p.enabled,
                enable_order: p.enable_order,
                file_count: rels.len(),
                total_bytes: patch_bytes,
                content_sha256,
                files: rels,
            });
        }

        for s in &snaps_to_export {
            let src_zip = db::resolve_stored_path(&save_root, &s.backup_path);
            if !src_zip.is_file() {
                return Err(AppError::NotFound(format!(
                    "找不到存档快照文件: {}",
                    src_zip.display()
                )));
            }
            let upgraded = stage.0.join(format!("{}.zip", s.id));
            custom_save::upgrade_snapshot_zip_to_v2(&src_zip, &upgraded, &env)?;
            let fp = custom_save::compute_snapshot_content_fingerprint(&upgraded)
                .ok_or_else(|| AppError::Other("无法计算存档快照指纹".into()))?;
            let entry_name = format!("saves/{}.zip", s.id);
            let sz = std::fs::metadata(&upgraded)?.len();
            writer.start_file(&entry_name, stored_opts)?;
            let mut f = File::open(&upgraded)?;
            io::copy(&mut f, &mut writer)?;
            total_bytes = total_bytes.saturating_add(sz);
            bundle_snaps.push(BundleSnapshotEntry {
                id: s.id.clone(),
                label: s.label.clone(),
                file_count: s.file_count.max(0) as usize,
                total_bytes: s.total_bytes.max(0) as u64,
                created_at: s.created_at,
                content_fingerprint: fp,
                archive_entry: entry_name,
            });
        }

        let manifest = BundleManifest {
            schema_version: 1,
            exported_at: chrono::Utc::now().timestamp(),
            source_device_name: settings.sync_device_name.clone(),
            game_name: game.name.clone(),
            sync_key: game.sync_key.clone(),
            steam_app_id: game.steam_app_id.clone(),
            patches: bundle_patches.clone(),
            snapshots: bundle_snaps.clone(),
        };
        let json = serde_json::to_string_pretty(&manifest)
            .map_err(|e| AppError::Other(e.to_string()))?;
        writer.start_file("bundle.json", opts)?;
        writer.write_all(json.as_bytes())?;
        writer.finish()?;
    }

    if out_path.exists() {
        let _ = patch_engine::remove_file_force(&out_path);
    }
    std::fs::rename(&tmp_out, &out_path)?;
    tmp_guard.disarm();

    Ok(ExportGameBundleResult {
        output_path: out_path.to_string_lossy().into_owned(),
        patch_count: bundle_patches.len(),
        snapshot_count: bundle_snaps.len(),
        total_bytes,
    })
}

fn read_bundle_manifest(bundle_path: &Path) -> Result<BundleManifest, AppError> {
    if !bundle_path.is_file() {
        return Err(AppError::NotFound(format!(
            "迁移包不存在: {}",
            bundle_path.display()
        )));
    }
    let f = File::open(bundle_path)?;
    let mut archive = zip::ZipArchive::new(f)?;
    let mut entry = archive
        .by_name("bundle.json")
        .map_err(|_| AppError::InvalidInput("无效的 ModVault 迁移包（缺少 bundle.json）".into()))?;
    let mut buf = String::new();
    entry.read_to_string(&mut buf)?;
    serde_json::from_str::<BundleManifest>(&buf)
        .map_err(|e| AppError::InvalidInput(format!("迁移包清单解析失败: {e}")))
}

pub fn inspect_game_bundle(
    conn: &Connection,
    bundle_path: &Path,
) -> Result<InspectGameBundleResult, AppError> {
    let manifest = read_bundle_manifest(bundle_path)?;
    let games = db::list_games(conn)?;
    let matched = match_local_game(
        &games,
        manifest.steam_app_id.as_deref(),
        &manifest.sync_key,
        &manifest.game_name,
    );

    let settings = db::get_settings(conn)?;
    let save_root = PathBuf::from(&settings.save_backup_root);

    let mut local_patch_hashes: HashSet<String> = HashSet::new();
    let mut local_snap_fps: HashSet<String> = HashSet::new();
    if let Some(g) = &matched {
        for p in db::list_patches_for_game(conn, &g.id)? {
            if let Ok(h) = compute_patch_content_sha256(conn, &p.id) {
                local_patch_hashes.insert(h);
            }
        }
        for s in db::list_save_snapshots_for_game(conn, &g.id)? {
            if let Ok(Some(cached)) = db::get_snapshot_fingerprint_cached(conn, &s.id) {
                local_snap_fps.insert(cached);
                continue;
            }
            let p = db::resolve_stored_path(&save_root, &s.backup_path);
            if let Some(fp) = custom_save::compute_snapshot_content_fingerprint(&p) {
                let _ = db::set_snapshot_fingerprint_cached(conn, &s.id, &fp);
                local_snap_fps.insert(fp);
            }
        }
    }

    let mut total_bytes = 0u64;
    let patches: Vec<BundlePatchPreview> = manifest
        .patches
        .into_iter()
        .map(|p| {
            total_bytes = total_bytes.saturating_add(p.total_bytes);
            let exists = local_patch_hashes.contains(&p.content_sha256);
            BundlePatchPreview {
                id: p.id,
                name: p.name,
                version: p.version,
                notes: p.notes,
                category: p.category,
                enabled: p.enabled,
                enable_order: p.enable_order,
                file_count: p.file_count,
                total_bytes: p.total_bytes,
                content_sha256: p.content_sha256,
                already_exists: exists,
            }
        })
        .collect();

    let snapshots: Vec<BundleSnapshotPreview> = manifest
        .snapshots
        .into_iter()
        .map(|s| {
            total_bytes = total_bytes.saturating_add(s.total_bytes);
            let exists = local_snap_fps.contains(&s.content_fingerprint);
            BundleSnapshotPreview {
                id: s.id,
                label: s.label,
                file_count: s.file_count,
                total_bytes: s.total_bytes,
                created_at: s.created_at,
                content_fingerprint: s.content_fingerprint,
                already_exists: exists,
            }
        })
        .collect();

    Ok(InspectGameBundleResult {
        bundle_path: bundle_path.to_string_lossy().into_owned(),
        schema_version: manifest.schema_version,
        exported_at: manifest.exported_at,
        source_device_name: manifest.source_device_name,
        game_name: manifest.game_name,
        sync_key: manifest.sync_key,
        steam_app_id: manifest.steam_app_id,
        matched_game_id: matched.as_ref().map(|g| g.id.clone()),
        matched_game_name: matched.map(|g| g.name),
        patches,
        snapshots,
        total_bytes,
    })
}

pub fn import_game_bundle(
    conn: &Connection,
    input: ImportGameBundleInput,
) -> Result<ImportGameBundleResult, AppError> {
    let bundle_path = PathBuf::from(input.bundle_path.trim());
    let manifest = read_bundle_manifest(&bundle_path)?;
    let target_game = db::get_game(conn, &input.target_game_id)?;
    let settings = db::get_settings(conn)?;
    let repo_root = PathBuf::from(&settings.patch_repo_root);
    let save_root = PathBuf::from(&settings.save_backup_root);

    let mut local_patch_by_hash: HashMap<String, Patch> = HashMap::new();
    for p in db::list_patches_for_game(conn, &target_game.id)? {
        if let Ok(h) = compute_patch_content_sha256(conn, &p.id) {
            local_patch_by_hash.insert(h, p);
        }
    }

    let mut local_snap_by_fp: HashMap<String, SaveSnapshot> = HashMap::new();
    for s in db::list_save_snapshots_for_game(conn, &target_game.id)? {
        if let Ok(Some(cached)) = db::get_snapshot_fingerprint_cached(conn, &s.id) {
            local_snap_by_fp.insert(cached, s);
            continue;
        }
        let p = db::resolve_stored_path(&save_root, &s.backup_path);
        if let Some(fp) = custom_save::compute_snapshot_content_fingerprint(&p) {
            let _ = db::set_snapshot_fingerprint_cached(conn, &s.id, &fp);
            local_snap_by_fp.insert(fp, s);
        }
    }

    let selected_patch_set: HashSet<&str> = input.patch_ids.iter().map(String::as_str).collect();
    let selected_snap_set: HashSet<&str> = input.snapshot_ids.iter().map(String::as_str).collect();

    let f = File::open(&bundle_path)?;
    let mut archive = zip::ZipArchive::new(f)?;

    let mut imported_patches = 0usize;
    let mut skipped_duplicate_patches = 0usize;
    let mut to_enable: Vec<(i64, String)> = Vec::new();

    for bp in &manifest.patches {
        if !selected_patch_set.contains(bp.id.as_str()) {
            continue;
        }
        if let Some(existing) = local_patch_by_hash.get(&bp.content_sha256) {
            skipped_duplicate_patches += 1;
            if bp.enabled {
                to_enable.push((bp.enable_order.unwrap_or(i64::MAX), existing.id.clone()));
            }
            continue;
        }

        let new_patch_id = uuid::Uuid::new_v4().to_string();
        let storage_dir = repo_root
            .join("patches")
            .join(&target_game.id)
            .join(&new_patch_id);
        std::fs::create_dir_all(&storage_dir)?;

        let mut records: Vec<(String, String, i64)> = Vec::with_capacity(bp.files.len());
        let extract_res: Result<(), AppError> = (|| {
            for rel in &bp.files {
                let norm_rel = patch_engine::normalize_rel_path(rel)?;
                let entry_path = format!("patches/{}/files/{}", bp.id, norm_rel);
                let mut zf = archive.by_name(&entry_path)?;
                let dest = join_rel_path(&storage_dir, &norm_rel)?;
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                {
                    let mut out = File::create(&dest)?;
                    io::copy(&mut zf, &mut out)?;
                }
                let sz = std::fs::metadata(&dest)?.len() as i64;
                let hash = sha256_file(&dest)?;
                records.push((norm_rel, hash, sz));
            }
            Ok(())
        })();

        if let Err(err) = extract_res {
            let _ = std::fs::remove_dir_all(&storage_dir);
            return Err(err);
        }

        let now = chrono::Utc::now().timestamp();
        let inserted = match patch_engine::record_extracted_patch(
            conn,
            &target_game.id,
            &new_patch_id,
            &storage_dir,
            &bp.name,
            &bp.version,
            &bp.notes,
            &bp.category,
            &records,
            now,
        ) {
            Ok(p) => p,
            Err(err) => {
                let _ = patch_engine::remove_dir_all_force(&storage_dir);
                return Err(err);
            }
        };
        local_patch_by_hash.insert(bp.content_sha256.clone(), inserted.clone());
        imported_patches += 1;
        if bp.enabled {
            to_enable.push((bp.enable_order.unwrap_or(i64::MAX), inserted.id));
        }
    }

    let mut enabled_patches = 0usize;
    if input.apply_patch_states && target_game.dir_exists && !to_enable.is_empty() {
        to_enable.sort_by_key(|(order, _)| *order);
        for (_, pid) in to_enable {
            let cur = db::get_patch(conn, &pid)?;
            if cur.enabled {
                continue;
            }
            let res = patch_engine::enable_patch(conn, &repo_root, &pid, true)?;
            if res.applied {
                enabled_patches += 1;
            }
        }
    }

    let mut imported_snapshots = 0usize;
    let mut skipped_duplicate_snapshots = 0usize;
    let mut candidate_apply_snaps: Vec<(i64, String)> = Vec::new();

    for bs in &manifest.snapshots {
        if !selected_snap_set.contains(bs.id.as_str()) {
            continue;
        }
        if let Some(existing) = local_snap_by_fp.get(&bs.content_fingerprint) {
            skipped_duplicate_snapshots += 1;
            candidate_apply_snaps.push((bs.created_at, existing.id.clone()));
            continue;
        }

        let new_snap_id = uuid::Uuid::new_v4().to_string();
        let short_id = &new_snap_id[..8];
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let dest_zip = save_root
            .join("custom")
            .join(&target_game.id)
            .join(format!("{stamp}_{short_id}.zip"));
        if let Some(parent) = dest_zip.parent() {
            std::fs::create_dir_all(parent)?;
        }
        {
            let mut zf = archive.by_name(&bs.archive_entry)?;
            let mut out = File::create(&dest_zip)?;
            io::copy(&mut zf, &mut out)?;
        }
        let summary = custom_save::read_snapshot_manifest_summary(&dest_zip);
        let (label, created_at, file_count, total_bytes, _) = summary.unwrap_or((
            bs.label.clone(),
            bs.created_at,
            bs.file_count,
            bs.total_bytes,
            bs.content_fingerprint.clone(),
        ));
        let rec = match custom_save::record_custom_snapshot_in_db(
            conn,
            &target_game.id,
            &new_snap_id,
            &label,
            &dest_zip,
            file_count,
            total_bytes,
            created_at,
        ) {
            Ok(r) => r,
            Err(err) => {
                let _ = std::fs::remove_file(&dest_zip);
                return Err(err);
            }
        };
        local_snap_by_fp.insert(bs.content_fingerprint.clone(), rec.clone());
        candidate_apply_snaps.push((created_at, rec.id));
        imported_snapshots += 1;
    }

    let mut applied_save_files = 0usize;
    if input.apply_latest_save && !candidate_apply_snaps.is_empty() {
        candidate_apply_snaps.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, latest_id)) = candidate_apply_snaps.first() {
            let restore_res = custom_save::restore_custom_snapshot(conn, &save_root, latest_id)?;
            applied_save_files = restore_res.restored_files;
        }
    }

    let _ = db::set_game_workspace(conn, &target_game.id, true);

    Ok(ImportGameBundleResult {
        imported_patches,
        skipped_duplicate_patches,
        enabled_patches,
        imported_snapshots,
        skipped_duplicate_snapshots,
        applied_save_files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppSettings, ImportPatchInput};
    use tempfile::tempdir;

    #[test]
    fn export_inspect_and_import_mvpack_dedupes_restores_order_and_applies_v2_save() {
        let tmp = tempdir().unwrap();

        // Machine A environment
        let db_a = db::init_db(&tmp.path().join("a.db")).unwrap();
        let repo_a = tmp.path().join("repo_a");
        let saves_a = tmp.path().join("saves_a");
        let game_a_dir = tmp.path().join("MachineA").join("MyGame");
        let save_a_dir = game_a_dir.join("www").join("save");
        std::fs::create_dir_all(game_a_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_a_dir).unwrap();
        std::fs::write(game_a_dir.join("game.dat"), b"ORIGINAL_GAME").unwrap();
        std::fs::write(save_a_dir.join("slot1.rpgsave"), b"CLEAR_SAVE").unwrap();

        db::update_settings(
            &db_a,
            &AppSettings {
                patch_repo_root: repo_a.to_string_lossy().into_owned(),
                save_backup_root: saves_a.to_string_lossy().into_owned(),
                sync_device_name: "Desktop-A".into(),
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game_a = db::insert_manual_game(&db_a, "MyGame", &game_a_dir.to_string_lossy(), vec![])
            .unwrap();
        db_a.execute(
            "UPDATE games SET steam_app_id = '999888', sync_key = 'steam_999888' WHERE id = ?1",
            rusqlite::params![game_a.id],
        )
        .unwrap();

        let mod_src1 = tmp.path().join("mod1");
        std::fs::create_dir_all(&mod_src1).unwrap();
        std::fs::write(mod_src1.join("game.dat"), b"MOD_1").unwrap();
        let mod_src2 = tmp.path().join("mod2");
        std::fs::create_dir_all(&mod_src2).unwrap();
        std::fs::write(mod_src2.join("game.dat"), b"MOD_2_FINAL").unwrap();

        let p1 = patch_engine::import_patch(
            &db_a,
            &repo_a,
            ImportPatchInput {
                game_id: game_a.id.clone(),
                source_path: mod_src1.to_string_lossy().into_owned(),
                name: "BaseMod".into(),
                version: Some("1.0".into()),
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("mod".into()),
            },
        )
        .unwrap();
        let p2 = patch_engine::import_patch(
            &db_a,
            &repo_a,
            ImportPatchInput {
                game_id: game_a.id.clone(),
                source_path: mod_src2.to_string_lossy().into_owned(),
                name: "OverrideMod".into(),
                version: Some("2.0".into()),
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("patch".into()),
            },
        )
        .unwrap();
        patch_engine::enable_patch(&db_a, &repo_a, &p1.id, false).unwrap();
        patch_engine::enable_patch(&db_a, &repo_a, &p2.id, true).unwrap();

        let snap = custom_save::create_custom_snapshot(
            &db_a,
            &saves_a,
            &game_a.id,
            "全CG通关",
            Some(vec![save_a_dir.to_string_lossy().into_owned()]),
        )
        .unwrap();

        let bundle_file = tmp.path().join("MyGame.mvpack");
        let exp = export_game_bundle(
            &db_a,
            ExportGameBundleInput {
                game_id: game_a.id.clone(),
                output_path: bundle_file.to_string_lossy().into_owned(),
                patch_ids: vec![p1.id.clone(), p2.id.clone()],
                snapshot_ids: vec![snap.id.clone()],
            },
        )
        .unwrap();
        assert_eq!(exp.patch_count, 2);
        assert_eq!(exp.snapshot_count, 1);
        assert!(bundle_file.is_file());

        // Verify originals/ was NOT packed in .mvpack
        {
            let f = File::open(&bundle_file).unwrap();
            let mut z = zip::ZipArchive::new(f).unwrap();
            for i in 0..z.len() {
                let name = z.by_index(i).unwrap().name().to_string();
                assert!(!name.contains("originals"), "bundle leaked originals: {name}");
            }
        }

        // Machine B environment (different path)
        let db_b = db::init_db(&tmp.path().join("b.db")).unwrap();
        let repo_b = tmp.path().join("repo_b");
        let saves_b = tmp.path().join("saves_b");
        let game_b_dir = tmp.path().join("MachineB").join("MyGame");
        let save_b_dir = game_b_dir.join("www").join("save");
        std::fs::create_dir_all(game_b_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_b_dir).unwrap();
        std::fs::write(game_b_dir.join("game.dat"), b"ORIGINAL_GAME_B").unwrap();

        db::update_settings(
            &db_b,
            &AppSettings {
                patch_repo_root: repo_b.to_string_lossy().into_owned(),
                save_backup_root: saves_b.to_string_lossy().into_owned(),
                sync_device_name: "Handheld-B".into(),
                ..AppSettings::default()
            },
        )
        .unwrap();
        let game_b = db::insert_manual_game(&db_b, "MyGameB", &game_b_dir.to_string_lossy(), vec![])
            .unwrap();
        db_b.execute(
            "UPDATE games SET steam_app_id = '999888', sync_key = 'steam_999888' WHERE id = ?1",
            rusqlite::params![game_b.id],
        )
        .unwrap();

        let inspected = inspect_game_bundle(&db_b, &bundle_file).unwrap();
        assert_eq!(inspected.matched_game_id.as_deref(), Some(game_b.id.as_str()));
        assert_eq!(inspected.patches.len(), 2);
        assert_eq!(inspected.snapshots.len(), 1);
        assert!(!inspected.patches[0].already_exists);

        let imp1 = import_game_bundle(
            &db_b,
            ImportGameBundleInput {
                bundle_path: bundle_file.to_string_lossy().into_owned(),
                target_game_id: game_b.id.clone(),
                patch_ids: vec![p1.id.clone(), p2.id.clone()],
                snapshot_ids: vec![snap.id.clone()],
                apply_patch_states: true,
                apply_latest_save: true,
            },
        )
        .unwrap();
        assert_eq!(imp1.imported_patches, 2);
        assert_eq!(imp1.enabled_patches, 2);
        assert_eq!(imp1.imported_snapshots, 1);
        assert_eq!(imp1.applied_save_files, 1);

        // Second-applied override mod must win on Machine B, and save must land in B's www/save
        assert_eq!(
            std::fs::read(game_b_dir.join("game.dat")).unwrap(),
            b"MOD_2_FINAL"
        );
        assert_eq!(
            std::fs::read(save_b_dir.join("slot1.rpgsave")).unwrap(),
            b"CLEAR_SAVE"
        );

        // Re-inspecting and re-importing must dedupe everything
        let inspected2 = inspect_game_bundle(&db_b, &bundle_file).unwrap();
        assert!(inspected2.patches.iter().all(|p| p.already_exists));
        assert!(inspected2.snapshots.iter().all(|s| s.already_exists));

        let imp2 = import_game_bundle(
            &db_b,
            ImportGameBundleInput {
                bundle_path: bundle_file.to_string_lossy().into_owned(),
                target_game_id: game_b.id,
                patch_ids: vec![p1.id, p2.id],
                snapshot_ids: vec![snap.id],
                apply_patch_states: true,
                apply_latest_save: false,
            },
        )
        .unwrap();
        assert_eq!(imp2.imported_patches, 0);
        assert_eq!(imp2.skipped_duplicate_patches, 2);
        assert_eq!(imp2.imported_snapshots, 0);
        assert_eq!(imp2.skipped_duplicate_snapshots, 1);
    }
}
