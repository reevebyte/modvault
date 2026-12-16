use crate::bundle;
use crate::custom_save::{self, PortableEnv};
use crate::db::{self, DbState};
use crate::error::AppError;
use crate::models::{
    AppSettings, ApplyRemoteSyncResult, Game, Patch, SaveSnapshot, SkippedSyncPatch,
    SyncGameStatus, SyncVaultReport,
};
use crate::patch_engine::{self, join_rel_path, sha256_file};
use crate::steam;
use crate::webdav::WebDavTransport;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use tauri::Manager;
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone)]
pub struct SyncEntry {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

/// Abstract remote storage transport for Sync Vault.
/// LocalDirTransport is active today; WebDavTransport can plug into this trait
/// without changing sync_vault business logic.
pub trait SyncTransport: Send + Sync {
    fn ensure_dir(&self, rel: &str) -> Result<(), AppError>;
    fn list_dir(&self, rel: &str) -> Result<Vec<SyncEntry>, AppError>;
    fn exists(&self, rel: &str) -> Result<bool, AppError>;
    fn read_bytes(&self, rel: &str) -> Result<Option<Vec<u8>>, AppError>;
    fn write_atomic(&self, rel: &str, data: &[u8]) -> Result<(), AppError>;
    fn copy_file_to_remote(&self, local: &Path, rel: &str) -> Result<(), AppError>;
    fn copy_file_from_remote(&self, rel: &str, local: &Path) -> Result<(), AppError>;
    fn remove_file(&self, rel: &str) -> Result<(), AppError>;
}

pub struct LocalDirTransport {
    root: PathBuf,
}

impl LocalDirTransport {
    pub fn new(root: PathBuf) -> Result<Self, AppError> {
        if root.as_os_str().is_empty() || root.parent().is_none() {
            return Err(AppError::InvalidInput("请选择有效的非根目录作为同步目录".into()));
        }
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    fn resolve(&self, rel: &str) -> Result<PathBuf, AppError> {
        let mut out = self.root.clone();
        for seg in rel.split(['/', '\\']).filter(|s| !s.is_empty()) {
            if seg == "." || seg == ".." || seg.contains(':') {
                return Err(AppError::InvalidInput(format!("非法同步路径: {rel}")));
            }
            out.push(seg);
        }
        Ok(out)
    }
}

impl SyncTransport for LocalDirTransport {
    fn ensure_dir(&self, rel: &str) -> Result<(), AppError> {
        let target = self.resolve(rel)?;
        std::fs::create_dir_all(target)?;
        Ok(())
    }

    fn list_dir(&self, rel: &str) -> Result<Vec<SyncEntry>, AppError> {
        let target = self.resolve(rel)?;
        if !target.is_dir() {
            return Ok(Vec::new());
        }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&target)?.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".modvault_tmp_") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let rel_path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel.trim_end_matches('/'), name)
            };
            entries.push(SyncEntry {
                name,
                rel_path,
                is_dir: meta.is_dir(),
                size_bytes: meta.len(),
            });
        }
        Ok(entries)
    }

    fn exists(&self, rel: &str) -> Result<bool, AppError> {
        Ok(self.resolve(rel)?.exists())
    }

    fn read_bytes(&self, rel: &str) -> Result<Option<Vec<u8>>, AppError> {
        let target = self.resolve(rel)?;
        if !target.is_file() {
            return Ok(None);
        }
        Ok(Some(std::fs::read(target)?))
    }

    fn write_atomic(&self, rel: &str, data: &[u8]) -> Result<(), AppError> {
        let target = self.resolve(rel)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = target
            .parent()
            .unwrap_or(&self.root)
            .join(format!(".modvault_tmp_{}", uuid::Uuid::new_v4()));
        let mut guard = TempFileGuard::new(tmp.clone());
        std::fs::write(&tmp, data)?;
        if target.exists() {
            let _ = std::fs::remove_file(&target);
        }
        std::fs::rename(&tmp, &target)?;
        guard.disarm();
        Ok(())
    }

    fn copy_file_to_remote(&self, local: &Path, rel: &str) -> Result<(), AppError> {
        let target = self.resolve(rel)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = target
            .parent()
            .unwrap_or(&self.root)
            .join(format!(".modvault_tmp_{}", uuid::Uuid::new_v4()));
        let mut guard = TempFileGuard::new(tmp.clone());
        std::fs::copy(local, &tmp)?;
        if target.exists() {
            let _ = std::fs::remove_file(&target);
        }
        std::fs::rename(&tmp, &target)?;
        guard.disarm();
        Ok(())
    }

    fn copy_file_from_remote(&self, rel: &str, local: &Path) -> Result<(), AppError> {
        let src = self.resolve(rel)?;
        if !src.is_file() {
            return Err(AppError::NotFound(format!("同步目录缺少文件: {rel}")));
        }
        if let Some(parent) = local.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = local
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!(".modvault_pull_{}", uuid::Uuid::new_v4()));
        let mut guard = TempFileGuard::new(tmp.clone());
        std::fs::copy(&src, &tmp)?;
        if local.exists() {
            let _ = std::fs::remove_file(local);
        }
        std::fs::rename(&tmp, local)?;
        guard.disarm();
        Ok(())
    }

    fn remove_file(&self, rel: &str) -> Result<(), AppError> {
        let target = self.resolve(rel)?;
        if target.is_file() {
            std::fs::remove_file(target)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VaultRootMeta {
    schema_version: u32,
    created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncedPatchRef {
    content_sha256: String,
    name: String,
    version: String,
    category: String,
    total_bytes: u64,
    uploaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncedPatchMeta {
    content_sha256: String,
    name: String,
    version: String,
    notes: String,
    category: String,
    files: Vec<String>,
    total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceSyncState {
    device_id: String,
    device_name: String,
    updated_at: i64,
    game_name: String,
    steam_app_id: Option<String>,
    sync_key: String,
    latest_save_fingerprint: Option<String>,
    latest_save_label: Option<String>,
    latest_save_at: Option<i64>,
    enabled_patches: Vec<SyncedPatchRef>,
    #[serde(default)]
    deleted_saves: Vec<String>,
    #[serde(default)]
    deleted_patches: Vec<String>,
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

pub enum DbHandle<'a> {
    Direct(&'a Connection),
    App(&'a tauri::AppHandle),
}

impl<'a> DbHandle<'a> {
    fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        match self {
            DbHandle::Direct(conn) => f(conn),
            DbHandle::App(app) => {
                let state = app.state::<DbState>();
                let conn = state
                    .0
                    .lock()
                    .map_err(|_| AppError::Other("数据库锁异常".into()))?;
                f(&conn)
            }
        }
    }
}

pub fn check_patch_sync_policy(
    settings: &AppSettings,
    game: &Game,
    patch_bytes: u64,
) -> Result<(), &'static str> {
    match game.sync_patch_policy.as_str() {
        "never" => Err("该游戏设置为仅同步存档"),
        "always" => Ok(()),
        _ => {
            if !settings.sync_patches_enabled {
                return Err("已关闭 Mod/补丁自动同步");
            }
            if settings.sync_patch_max_mb > 0 {
                let limit = (settings.sync_patch_max_mb as u64) * 1024 * 1024;
                if patch_bytes > limit {
                    return Err("超过单包体积上限");
                }
            }
            Ok(())
        }
    }
}

fn live_save_fingerprint_and_mtime(
    game: &Game,
    steam_path_override: Option<&str>,
) -> Option<(String, i64)> {
    let steam_root = steam::detect_steam_path(
        Some(steam_path_override.unwrap_or("")).filter(|s| !s.trim().is_empty()),
    );
    let scan = custom_save::scan_live_saves_full(game, steam_root.as_deref());
    if scan.files.is_empty() {
        return None;
    }
    let max_mtime = scan.files.iter().map(|f| f.modified_at).max().unwrap_or(0);
    let mut pairs: Vec<(String, String)> = Vec::new();
    for f in &scan.files {
        let file_path = Path::new(&f.path);
        let root_path = Path::new(&f.root_path);
        let rel = file_path
            .strip_prefix(root_path)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| f.name.clone())
            .to_ascii_lowercase();
        let Ok(hash) = sha256_file(file_path) else {
            continue;
        };
        pairs.push((rel, hash.to_ascii_lowercase()));
    }
    if pairs.is_empty() {
        return None;
    }
    pairs.sort();
    let mut hasher = Sha256::new();
    for (k, h) in pairs {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(h.as_bytes());
        hasher.update(b"\n");
    }
    Some((hex::encode(hasher.finalize()), max_mtime))
}

fn package_patch_to_sync_zip(
    conn: &Connection,
    repo_root: &Path,
    patch: &Patch,
    content_sha256: &str,
    out_zip: &Path,
) -> Result<SyncedPatchMeta, AppError> {
    let storage_dir = db::resolve_stored_path(repo_root, &patch.storage_dir);
    let files = db::list_patch_files(conn, &patch.id)?;
    let f = File::create(out_zip)?;
    let mut writer = zip::ZipWriter::new(f);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut rels = Vec::with_capacity(files.len());
    let mut total_bytes = 0u64;

    for pf in &files {
        let src = join_rel_path(&storage_dir, &pf.rel_path)?;
        if !src.is_file() {
            return Err(AppError::NotFound(format!("补丁文件缺失: {}", src.display())));
        }
        let rel_posix = pf.rel_path.replace('\\', "/");
        writer.start_file(&format!("files/{rel_posix}"), opts)?;
        let mut r = File::open(&src)?;
        io::copy(&mut r, &mut writer)?;
        total_bytes = total_bytes.saturating_add(std::fs::metadata(&src)?.len());
        rels.push(rel_posix);
    }
    writer.finish()?;

    Ok(SyncedPatchMeta {
        content_sha256: content_sha256.to_string(),
        name: patch.name.clone(),
        version: patch.version.clone(),
        notes: patch.notes.clone(),
        category: patch.category.clone(),
        files: rels,
        total_bytes,
    })
}

pub fn is_sync_configured(settings: &AppSettings) -> bool {
    if !settings.sync_vault_enabled {
        return false;
    }
    if settings.sync_mode == "webdav" {
        !settings.sync_webdav_url.trim().is_empty()
    } else {
        !settings.sync_vault_path.trim().is_empty()
    }
}

pub fn build_sync_transport(settings: &AppSettings) -> Result<Box<dyn SyncTransport>, AppError> {
    if settings.sync_mode == "webdav" {
        let transport = WebDavTransport::new(
            &settings.sync_webdav_url,
            &settings.sync_webdav_username,
            &settings.sync_webdav_password,
        )?;
        Ok(Box::new(transport))
    } else {
        let vault_path = settings.sync_vault_path.trim();
        if vault_path.is_empty() {
            return Err(AppError::InvalidInput("请先在设置中指定同步目录".into()));
        }
        Ok(Box::new(LocalDirTransport::new(PathBuf::from(vault_path))?))
    }
}

pub fn sync_vault_now(
    conn: &Connection,
    settings: &AppSettings,
    only_game_id: Option<&str>,
    pull_remote: bool,
) -> Result<SyncVaultReport, AppError> {
    let transport = build_sync_transport(settings)?;
    sync_vault_with_transport(conn, settings, transport.as_ref(), only_game_id, pull_remote)
}

pub fn sync_vault_now_detached(
    app: &tauri::AppHandle,
    only_game_id: Option<&str>,
    pull_remote: bool,
) -> Result<SyncVaultReport, AppError> {
    let settings = {
        let state = app.state::<DbState>();
        let conn = state
            .0
            .lock()
            .map_err(|_| AppError::Other("数据库锁异常".into()))?;
        db::get_settings(&conn)?
    };
    let transport = build_sync_transport(&settings)?;
    sync_vault_with_handle(
        DbHandle::App(app),
        &settings,
        transport.as_ref(),
        only_game_id,
        pull_remote,
    )
}

pub fn sync_vault_with_transport(
    conn: &Connection,
    settings: &AppSettings,
    transport: &dyn SyncTransport,
    only_game_id: Option<&str>,
    pull_remote: bool,
) -> Result<SyncVaultReport, AppError> {
    sync_vault_with_handle(
        DbHandle::Direct(conn),
        settings,
        transport,
        only_game_id,
        pull_remote,
    )
}

fn sync_vault_with_handle(
    dbh: DbHandle<'_>,
    settings: &AppSettings,
    transport: &dyn SyncTransport,
    only_game_id: Option<&str>,
    pull_remote: bool,
) -> Result<SyncVaultReport, AppError> {
    let now = chrono::Utc::now().timestamp();
    if !transport.exists("vault.json")? {
        let root_meta = VaultRootMeta {
            schema_version: 1,
            created_at: now,
        };
        let bytes = serde_json::to_vec_pretty(&root_meta)
            .map_err(|e| AppError::Other(e.to_string()))?;
        transport.write_atomic("vault.json", &bytes)?;
    }

    let repo_root = PathBuf::from(&settings.patch_repo_root);
    let save_root = PathBuf::from(&settings.save_backup_root);

    let all_games = dbh.with_conn(db::list_games)?;
    let target_games: Vec<Game> = match only_game_id {
        Some(gid) => all_games.into_iter().filter(|g| g.id == gid).collect(),
        None => all_games
            .into_iter()
            .filter(|g| g.in_workspace && !g.hidden)
            .collect(),
    };

    let stage = TempDirGuard(
        std::env::temp_dir().join(format!("modvault_sync_{}", uuid::Uuid::new_v4())),
    );
    std::fs::create_dir_all(&stage.0)?;

    let mut pushed_saves = 0usize;
    let mut pulled_saves = 0usize;
    let mut pushed_patches = 0usize;
    let mut pulled_patches = 0usize;
    let mut skipped_patches_total = 0usize;
    let mut game_statuses = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    for game in target_games {
        if game.sync_key.trim().is_empty() {
            continue;
        }
        let game_rel = format!("games/{}", game.sync_key);
        let saves_rel = format!("{game_rel}/saves");
        let patches_rel = format!("{game_rel}/patches");
        let devices_rel = format!("{game_rel}/devices");
        transport.ensure_dir(&saves_rel)?;
        transport.ensure_dir(&patches_rel)?;
        transport.ensure_dir(&devices_rel)?;

        let (
            env,
            local_snaps,
            local_patches,
            local_del_saves,
            local_del_patches,
        ) = dbh.with_conn(|conn| {
            let env = PortableEnv::for_conn_game(conn, &game.id);
            let snaps = db::list_save_snapshots_for_game(conn, &game.id)?;
            let patches = db::list_patches_for_game(conn, &game.id)?;
            let del_saves = db::list_sync_tombstones(conn, &game.sync_key, "save")?;
            let del_patches = db::list_sync_tombstones(conn, &game.sync_key, "patch")?;
            Ok((env, snaps, patches, del_saves, del_patches))
        })?;

        let mut tomb_save_fps: HashSet<String> =
            local_del_saves.iter().map(|s| s.to_ascii_lowercase()).collect();
        let mut tomb_save_fp12: HashSet<String> =
            tomb_save_fps.iter().map(|s| s.chars().take(12).collect()).collect();
        let mut tomb_patch_hashes: HashSet<String> =
            local_del_patches.iter().map(|s| s.to_ascii_lowercase()).collect();

        // 1. Index existing remote saves & purge any deleted/pruned saves on this device
        let remote_save_entries_raw = transport.list_dir(&saves_rel)?;
        let mut remote_save_entries = Vec::with_capacity(remote_save_entries_raw.len());
        let mut remote_fp12: HashSet<String> = HashSet::new();
        for entry in remote_save_entries_raw {
            let fp_part_opt = entry
                .name
                .strip_suffix(".zip")
                .and_then(|stem| stem.rsplit_once('_').map(|(_, fp)| fp.to_ascii_lowercase()));
            if let Some(ref fp_part) = fp_part_opt {
                if !entry.is_dir && tomb_save_fp12.contains(fp_part) {
                    if let Err(err) = transport.remove_file(&entry.rel_path) {
                        warnings.push(format!("{}: 清理远端旧存档失败: {err}", game.name));
                    } else {
                        continue;
                    }
                }
                remote_fp12.insert(fp_part.clone());
            }
            remote_save_entries.push(entry);
        }

        let mut local_snap_by_fp: HashMap<String, SaveSnapshot> = HashMap::new();
        let mut latest_local_snap: Option<(i64, String, String)> = None;

        for s in &local_snaps {
            let p = db::resolve_stored_path(&save_root, &s.backup_path);
            if !p.is_file() {
                continue;
            }
            let cached_fp = dbh.with_conn(|conn| db::get_snapshot_fingerprint_cached(conn, &s.id))?;
            let fp = match cached_fp {
                Some(v) => v,
                None => {
                    let Some(computed) = custom_save::compute_snapshot_content_fingerprint(&p) else {
                        continue;
                    };
                    let _ = dbh.with_conn(|conn| db::set_snapshot_fingerprint_cached(conn, &s.id, &computed));
                    computed
                }
            };
            local_snap_by_fp.insert(fp.clone(), s.clone());
            if latest_local_snap
                .as_ref()
                .map(|(ts, _, _)| s.created_at > *ts)
                .unwrap_or(true)
            {
                latest_local_snap = Some((s.created_at, fp.clone(), s.label.clone()));
            }
            let fp12: String = fp.chars().take(12).collect();
            if !remote_fp12.contains(&fp12) {
                let upgraded = stage.0.join(format!("up_{fp12}.zip"));
                let _up_guard = TempFileGuard::new(upgraded.clone());
                match custom_save::upgrade_snapshot_zip_to_v2(&p, &upgraded, &env) {
                    Ok(()) => {
                        let remote_name = format!("{}_{fp12}.zip", s.created_at.max(0));
                        let dest_rel = format!("{saves_rel}/{remote_name}");
                        match transport.copy_file_to_remote(&upgraded, &dest_rel) {
                            Ok(()) => {
                                remote_fp12.insert(fp12);
                                pushed_saves += 1;
                            }
                            Err(err) => warnings.push(format!("{}「{}」上传存档失败: {err}", game.name, s.label)),
                        }
                    }
                    Err(err) => warnings.push(format!("{}「{}」准备同步存档失败: {err}", game.name, s.label)),
                }
            }
        }

        // 2. Push qualifying patches & collect device patch order (cache remote_patch_entries once!)
        let remote_patch_entries_raw = transport.list_dir(&patches_rel)?;
        let mut remote_patch_entries = Vec::with_capacity(remote_patch_entries_raw.len());
        let mut remote_patch_files: HashSet<String> = HashSet::new();
        for entry in remote_patch_entries_raw {
            let hash_stem = entry
                .name
                .strip_suffix(".zip")
                .or_else(|| entry.name.strip_suffix(".json"))
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !entry.is_dir && !hash_stem.is_empty() && tomb_patch_hashes.contains(&hash_stem) {
                let _ = transport.remove_file(&entry.rel_path);
                continue;
            }
            remote_patch_files.insert(entry.name.to_ascii_lowercase());
            remote_patch_entries.push(entry);
        }

        let mut local_patch_by_hash: HashMap<String, Patch> = HashMap::new();
        let mut skipped_for_game: Vec<SkippedSyncPatch> = Vec::new();
        let mut enabled_pairs: Vec<(i64, SyncedPatchRef)> = Vec::new();

        for p in &local_patches {
            let Ok(hash) = dbh.with_conn(|conn| bundle::compute_patch_content_sha256(conn, &p.id)) else {
                continue;
            };
            local_patch_by_hash.insert(hash.clone(), p.clone());

            let policy_res = check_patch_sync_policy(
                settings,
                &game,
                p.total_bytes.max(0) as u64,
            );
            let mut uploaded = remote_patch_files.contains(&format!("{hash}.zip"));
            if policy_res.is_ok() {
                if !uploaded {
                    let zip_tmp = stage.0.join(format!("patch_{hash}.zip"));
                    let _zip_guard = TempFileGuard::new(zip_tmp.clone());
                    let pkg_res = dbh.with_conn(|conn| {
                        package_patch_to_sync_zip(conn, &repo_root, p, &hash, &zip_tmp)
                    });
                    match pkg_res {
                        Ok(meta) => {
                            let zip_rel = format!("{patches_rel}/{hash}.zip");
                            let meta_rel = format!("{patches_rel}/{hash}.json");
                            match transport.copy_file_to_remote(&zip_tmp, &zip_rel) {
                                Ok(()) => {
                                    if let Ok(mbytes) = serde_json::to_vec_pretty(&meta) {
                                        if let Err(err) = transport.write_atomic(&meta_rel, &mbytes) {
                                            warnings.push(format!("{}「{}」写入补丁元数据失败: {err}", game.name, p.name));
                                        }
                                    }
                                    uploaded = true;
                                    pushed_patches += 1;
                                }
                                Err(err) => warnings.push(format!("{}「{}」上传补丁失败: {err}", game.name, p.name)),
                            }
                        }
                        Err(err) => warnings.push(format!("{}「{}」打包同步补丁失败: {err}", game.name, p.name)),
                    }
                }
            } else if let Err(reason) = policy_res {
                skipped_patches_total += 1;
                skipped_for_game.push(SkippedSyncPatch {
                    patch_id: p.id.clone(),
                    name: p.name.clone(),
                    total_bytes: p.total_bytes.max(0) as u64,
                    reason: reason.to_string(),
                });
            }

            if p.enabled {
                enabled_pairs.push((
                    p.enable_order.unwrap_or(i64::MAX),
                    SyncedPatchRef {
                        content_sha256: hash,
                        name: p.name.clone(),
                        version: p.version.clone(),
                        category: p.category.clone(),
                        total_bytes: p.total_bytes.max(0) as u64,
                        uploaded,
                    },
                ));
            }
        }
        enabled_pairs.sort_by_key(|(o, _)| *o);
        let enabled_patch_refs: Vec<SyncedPatchRef> =
            enabled_pairs.into_iter().map(|(_, r)| r).collect();

        // Publish this device's state file (including deletion tombstones)
        let my_device_state = DeviceSyncState {
            device_id: settings.sync_device_id.clone(),
            device_name: settings.sync_device_name.clone(),
            updated_at: now,
            game_name: game.name.clone(),
            steam_app_id: game.steam_app_id.clone(),
            sync_key: game.sync_key.clone(),
            latest_save_fingerprint: latest_local_snap.as_ref().map(|(_, fp, _)| fp.clone()),
            latest_save_label: latest_local_snap.as_ref().map(|(_, _, lb)| lb.clone()),
            latest_save_at: latest_local_snap.as_ref().map(|(ts, _, _)| *ts),
            enabled_patches: enabled_patch_refs,
            deleted_saves: local_del_saves,
            deleted_patches: local_del_patches,
        };
        let dev_rel = format!("{devices_rel}/{}.json", settings.sync_device_id);
        let dev_bytes = serde_json::to_vec_pretty(&my_device_state)
            .map_err(|e| AppError::Other(e.to_string()))?;
        transport.write_atomic(&dev_rel, &dev_bytes)?;

        if !pull_remote {
            continue;
        }

        // 3. Read peer device states first so tombstones prevent resurrecting deleted/pruned items
        let mut peer_states: Vec<DeviceSyncState> = Vec::new();
        for entry in transport.list_dir(&devices_rel)? {
            if entry.is_dir || !entry.name.ends_with(".json") {
                continue;
            }
            if let Some(bytes) = transport.read_bytes(&entry.rel_path)? {
                if let Ok(st) = serde_json::from_slice::<DeviceSyncState>(&bytes) {
                    if st.device_id != settings.sync_device_id {
                        for ds in &st.deleted_saves {
                            let low = ds.to_ascii_lowercase();
                            tomb_save_fp12.insert(low.chars().take(12).collect());
                            tomb_save_fps.insert(low);
                        }
                        for dp in &st.deleted_patches {
                            tomb_patch_hashes.insert(dp.to_ascii_lowercase());
                        }
                        peer_states.push(st);
                    }
                }
            }
        }
        peer_states.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));

        // 4. Pull remote saves missing locally (skipping any tombstoned/pruned saves)
        let local_fp12: HashSet<String> = local_snap_by_fp
            .keys()
            .map(|fp| fp.chars().take(12).collect())
            .collect();
        for entry in remote_save_entries {
            if entry.is_dir || !entry.name.ends_with(".zip") {
                continue;
            }
            let stem = entry.name.trim_end_matches(".zip");
            let fp12 = stem
                .rsplit_once('_')
                .map(|(_, f)| f.to_ascii_lowercase())
                .unwrap_or_default();
            if !fp12.is_empty() && (local_fp12.contains(&fp12) || tomb_save_fp12.contains(&fp12)) {
                continue;
            }
            let pulled_tmp = stage.0.join(format!("pull_{}", entry.name));
            let _pull_guard = TempFileGuard::new(pulled_tmp.clone());
            if let Err(err) = transport.copy_file_from_remote(&entry.rel_path, &pulled_tmp) {
                warnings.push(format!("{}: 下载远端存档 {} 失败: {err}", game.name, entry.name));
                continue;
            }
            let Some((label, created_at, file_count, total_bytes, exact_fp)) =
                custom_save::read_snapshot_manifest_summary(&pulled_tmp)
            else {
                warnings.push(format!("{}: 解析远端存档清单 {} 失败", game.name, entry.name));
                continue;
            };
            if local_snap_by_fp.contains_key(&exact_fp)
                || tomb_save_fps.contains(&exact_fp.to_ascii_lowercase())
            {
                continue;
            }
            let new_snap_id = uuid::Uuid::new_v4().to_string();
            let short_id = &new_snap_id[..8];
            let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            let dest_zip = save_root
                .join("custom")
                .join(&game.id)
                .join(format!("{stamp}_{short_id}.zip"));
            if let Some(parent) = dest_zip.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::rename(&pulled_tmp, &dest_zip).is_err() {
                if let Err(err) = std::fs::copy(&pulled_tmp, &dest_zip) {
                    warnings.push(format!("{}: 保存远端存档失败: {err}", game.name));
                    continue;
                }
            }
            match dbh.with_conn(|conn| {
                custom_save::record_custom_snapshot_in_db(
                    conn,
                    &game.id,
                    &new_snap_id,
                    &label,
                    &dest_zip,
                    file_count,
                    total_bytes,
                    created_at,
                )
            }) {
                Ok(rec) => {
                    local_snap_by_fp.insert(exact_fp, rec);
                    pulled_saves += 1;
                }
                Err(err) => {
                    let _ = std::fs::remove_file(&dest_zip);
                    warnings.push(format!("{}: 写入远端存档记录失败: {err}", game.name));
                }
            }
        }

        // 5. Pull remote patches missing locally (reusing remote_patch_entries; skipping tombstones)
        for entry in remote_patch_entries {
            if entry.is_dir || !entry.name.ends_with(".zip") {
                continue;
            }
            let hash = entry.name.trim_end_matches(".zip").to_ascii_lowercase();
            if local_patch_by_hash.contains_key(&hash) || tomb_patch_hashes.contains(&hash) {
                continue;
            }
            let meta_rel = format!("{patches_rel}/{hash}.json");
            let meta_opt = transport
                .read_bytes(&meta_rel)?
                .and_then(|b| serde_json::from_slice::<SyncedPatchMeta>(&b).ok());
            let zip_tmp = stage.0.join(format!("pull_patch_{hash}.zip"));
            let _zip_guard = TempFileGuard::new(zip_tmp.clone());
            if let Err(err) = transport.copy_file_from_remote(&entry.rel_path, &zip_tmp) {
                warnings.push(format!("{}: 下载远端补丁失败: {err}", game.name));
                continue;
            }

            let new_patch_id = uuid::Uuid::new_v4().to_string();
            let storage_dir = repo_root.join("patches").join(&game.id).join(&new_patch_id);
            let extract_res: Result<Vec<(String, String, i64)>, AppError> = (|| {
                std::fs::create_dir_all(&storage_dir)?;
                let f = File::open(&zip_tmp)?;
                let mut z = zip::ZipArchive::new(f)?;
                let mut recs = Vec::new();
                for i in 0..z.len() {
                    let mut ze = z.by_index(i)?;
                    if ze.is_dir() {
                        continue;
                    }
                    let raw_name = ze.name().to_string();
                    let rel_raw = raw_name.strip_prefix("files/").unwrap_or(&raw_name);
                    let norm_rel = patch_engine::normalize_rel_path(rel_raw)?;
                    let dest = join_rel_path(&storage_dir, &norm_rel)?;
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    {
                        let mut out = File::create(&dest)?;
                        io::copy(&mut ze, &mut out)?;
                    }
                    let sz = std::fs::metadata(&dest)?.len() as i64;
                    let fhash = sha256_file(&dest)?;
                    recs.push((norm_rel, fhash, sz));
                }
                Ok(recs)
            })();

            match extract_res {
                Ok(recs) if !recs.is_empty() => {
                    let short_hash: String = hash.chars().take(6).collect();
                    let meta = meta_opt.unwrap_or_else(|| SyncedPatchMeta {
                        content_sha256: hash.clone(),
                        name: format!("同步补丁 {short_hash}"),
                        version: String::new(),
                        notes: String::new(),
                        category: "mod".into(),
                        files: vec![],
                        total_bytes: 0,
                    });
                    match dbh.with_conn(|conn| {
                        patch_engine::record_extracted_patch(
                            conn,
                            &game.id,
                            &new_patch_id,
                            &storage_dir,
                            &meta.name,
                            &meta.version,
                            &meta.notes,
                            &meta.category,
                            &recs,
                            now,
                        )
                    }) {
                        Ok(rec) => {
                            local_patch_by_hash.insert(hash, rec);
                            pulled_patches += 1;
                        }
                        Err(err) => {
                            let _ = patch_engine::remove_dir_all_force(&storage_dir);
                            warnings.push(format!("{}「{}」入库同步补丁失败: {err}", game.name, meta.name));
                        }
                    }
                }
                Ok(_) => {
                    let _ = patch_engine::remove_dir_all_force(&storage_dir);
                }
                Err(err) => {
                    let _ = patch_engine::remove_dir_all_force(&storage_dir);
                    warnings.push(format!("{}: 解压远端补丁失败: {err}", game.name));
                }
            }
        }

        // 6. Compute actionable remote diffs
        let mut game_status = SyncGameStatus {
            game_id: game.id.clone(),
            sync_key: game.sync_key.clone(),
            remote_device_name: peer_states.first().map(|s| s.device_name.clone()),
            remote_updated_at: peer_states.first().map(|s| s.updated_at),
            newer_remote_save_snapshot_id: None,
            newer_remote_save_label: None,
            newer_remote_save_at: None,
            patch_plan_diff_enable: 0,
            patch_plan_diff_disable: 0,
            remote_enabled_hashes: Vec::new(),
            skipped_patches: skipped_for_game,
        };

        if let Some(peer) = peer_states.first() {
            if let (Some(r_fp), Some(r_at)) =
                (&peer.latest_save_fingerprint, peer.latest_save_at)
            {
                if let Some(local_snap) = local_snap_by_fp.get(r_fp) {
                    let live_info = live_save_fingerprint_and_mtime(
                        &game,
                        Some(&settings.steam_path_override),
                    );
                    let already_live = live_info
                        .as_ref()
                        .map(|(fp, _)| fp == r_fp)
                        .unwrap_or(false);
                    let live_is_newer = live_info
                        .as_ref()
                        .map(|(_, mt)| *mt > r_at + 2)
                        .unwrap_or(false);
                    if !already_live && !live_is_newer {
                        game_status.newer_remote_save_snapshot_id = Some(local_snap.id.clone());
                        game_status.newer_remote_save_label =
                            peer.latest_save_label.clone().or_else(|| Some(local_snap.label.clone()));
                        game_status.newer_remote_save_at = Some(r_at);
                    }
                }
            }

            let remote_hashes: Vec<String> = peer
                .enabled_patches
                .iter()
                .map(|r| r.content_sha256.clone())
                .collect();
            let remote_hash_set: HashSet<&str> =
                remote_hashes.iter().map(String::as_str).collect();
            let mut diff_enable = 0usize;
            for r in &peer.enabled_patches {
                if let Some(lp) = local_patch_by_hash.get(&r.content_sha256) {
                    if !lp.enabled {
                        diff_enable += 1;
                    }
                }
            }
            let mut diff_disable = 0usize;
            for (h, lp) in &local_patch_by_hash {
                if lp.enabled && !remote_hash_set.contains(h.as_str()) {
                    diff_disable += 1;
                }
            }
            game_status.patch_plan_diff_enable = diff_enable;
            game_status.patch_plan_diff_disable = diff_disable;
            game_status.remote_enabled_hashes = remote_hashes;
        }

        if game_status.remote_device_name.is_some() || !game_status.skipped_patches.is_empty() {
            game_statuses.push(game_status);
        }
    }

    Ok(SyncVaultReport {
        synced_at: now,
        pushed_saves,
        pulled_saves,
        pushed_patches,
        pulled_patches,
        skipped_patches: skipped_patches_total,
        game_statuses,
        warnings,
    })
}

pub fn apply_remote_sync_plan(
    conn: &Connection,
    settings: &AppSettings,
    game_id: &str,
    apply_save_snapshot_id: Option<&str>,
    align_patch_states: bool,
) -> Result<ApplyRemoteSyncResult, AppError> {
    let game = db::get_game(conn, game_id)?;
    let repo_root = PathBuf::from(&settings.patch_repo_root);
    let save_root = PathBuf::from(&settings.save_backup_root);

    let mut applied_save_files = 0usize;
    if let Some(snap_id) = apply_save_snapshot_id.map(str::trim).filter(|s| !s.is_empty()) {
        let res = custom_save::restore_custom_snapshot(conn, &save_root, snap_id)?;
        applied_save_files = res.restored_files;
    }

    let mut enabled_patches = 0usize;
    let mut disabled_patches = 0usize;
    if align_patch_states {
        let transport = build_sync_transport(settings)?;
        let devices_rel = format!("games/{}/devices", game.sync_key);
        let mut peers: Vec<DeviceSyncState> = Vec::new();
        for entry in transport.list_dir(&devices_rel)? {
            if entry.is_dir || !entry.name.ends_with(".json") {
                continue;
            }
            if let Some(bytes) = transport.read_bytes(&entry.rel_path)? {
                if let Ok(st) = serde_json::from_slice::<DeviceSyncState>(&bytes) {
                    if st.device_id != settings.sync_device_id {
                        peers.push(st);
                    }
                }
            }
        }
        peers.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        let Some(latest_peer) = peers.first() else {
            return Err(AppError::NotFound("未找到其他设备的补丁状态记录".into()));
        };

        let remote_set: HashSet<&str> = latest_peer
            .enabled_patches
            .iter()
            .map(|r| r.content_sha256.as_str())
            .collect();

        let local_patches = db::list_patches_for_game(conn, game_id)?;
        let mut by_hash: HashMap<String, Patch> = HashMap::new();
        let mut to_disable: Vec<(i64, String)> = Vec::new();
        for p in &local_patches {
            let Ok(h) = bundle::compute_patch_content_sha256(conn, &p.id) else {
                continue;
            };
            if p.enabled && !remote_set.contains(h.as_str()) {
                to_disable.push((p.enable_order.unwrap_or(0), p.id.clone()));
            }
            by_hash.insert(h, p.clone());
        }
        to_disable.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, pid) in to_disable {
            patch_engine::disable_patch(conn, &repo_root, &pid)?;
            disabled_patches += 1;
        }

        for r in &latest_peer.enabled_patches {
            if let Some(lp) = by_hash.get(&r.content_sha256) {
                let latest_p = db::get_patch(conn, &lp.id)?;
                if !latest_p.enabled {
                    let res = patch_engine::enable_patch(conn, &repo_root, &lp.id, true)?;
                    if res.applied {
                        enabled_patches += 1;
                    }
                }
            }
        }
    }

    Ok(ApplyRemoteSyncResult {
        applied_save_files,
        enabled_patches,
        disabled_patches,
    })
}

/// Coalesces per-game background push requests into a single debounced worker thread
/// so rapid UI toggles never spawn a storm of concurrent OS threads or contend on `DbState`.
pub fn spawn_background_game_push(app: tauri::AppHandle, game_id: String) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    struct PushQueueState {
        pending: Mutex<HashSet<String>>,
        worker_active: AtomicBool,
    }

    static PUSH_QUEUE: OnceLock<PushQueueState> = OnceLock::new();
    let q = PUSH_QUEUE.get_or_init(|| PushQueueState {
        pending: Mutex::new(HashSet::new()),
        worker_active: AtomicBool::new(false),
    });

    if let Ok(mut guard) = q.pending.lock() {
        guard.insert(game_id);
    }

    if q.worker_active
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    std::thread::spawn(move || {
        loop {
            // Coalesce burst operations for 1.2s before draining
            std::thread::sleep(std::time::Duration::from_millis(1200));
            let batch: Vec<String> = match q.pending.lock() {
                Ok(mut guard) => {
                    if guard.is_empty() {
                        q.worker_active.store(false, Ordering::SeqCst);
                        // Re-check once after clearing flag to prevent lost wakeup
                        if guard.is_empty() {
                            break;
                        }
                        if q.worker_active
                            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                            .is_err()
                        {
                            break;
                        }
                        guard.drain().collect()
                    } else {
                        guard.drain().collect()
                    }
                }
                Err(_) => {
                    q.worker_active.store(false, Ordering::SeqCst);
                    break;
                }
            };
            let configured = app
                .try_state::<DbState>()
                .and_then(|s| s.0.lock().ok().and_then(|c| db::get_settings(&c).ok()))
                .map(|cfg| is_sync_configured(&cfg))
                .unwrap_or(false);
            if !configured {
                continue;
            }
            for gid in batch {
                let _ = sync_vault_now_detached(&app, Some(&gid), false);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ImportPatchInput;
    use tempfile::tempdir;

    #[test]
    fn two_devices_sync_saves_and_selective_patches_without_conflicts() {
        let tmp = tempdir().unwrap();
        let vault_dir = tmp.path().join("OneDrive_Vault");

        // Machine A ("Desktop-A"): game with 1 small mod (10 B) + 1 large mod (2 MB) + 1 save snapshot
        let db_a = db::init_db(&tmp.path().join("a.db")).unwrap();
        let repo_a = tmp.path().join("repo_a");
        let saves_a = tmp.path().join("saves_a");
        let game_a_dir = tmp.path().join("A_Games").join("TestGame");
        let save_a_dir = game_a_dir.join("www").join("save");
        std::fs::create_dir_all(game_a_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_a_dir).unwrap();
        std::fs::write(game_a_dir.join("base.bin"), b"BASE").unwrap();
        std::fs::write(save_a_dir.join("file1.rpgsave"), b"SAVE_FROM_A").unwrap();

        let settings_a = db::update_settings(
            &db_a,
            &AppSettings {
                patch_repo_root: repo_a.to_string_lossy().into_owned(),
                save_backup_root: saves_a.to_string_lossy().into_owned(),
                sync_vault_enabled: true,
                sync_vault_path: vault_dir.to_string_lossy().into_owned(),
                sync_device_id: "device-a".into(),
                sync_device_name: "台式机".into(),
                sync_patches_enabled: true,
                sync_patch_max_mb: 1, // 1 MB threshold
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game_a = db::insert_manual_game(&db_a, "TestGame", &game_a_dir.to_string_lossy(), vec![])
            .unwrap();
        db_a.execute(
            "UPDATE games SET steam_app_id = '777111', sync_key = 'steam_777111' WHERE id = ?1",
            rusqlite::params![game_a.id],
        )
        .unwrap();

        let small_src = tmp.path().join("small_mod");
        std::fs::create_dir_all(&small_src).unwrap();
        std::fs::write(small_src.join("base.bin"), b"SMALL_MOD").unwrap();
        let p_small = patch_engine::import_patch(
            &db_a,
            &repo_a,
            ImportPatchInput {
                game_id: game_a.id.clone(),
                source_path: small_src.to_string_lossy().into_owned(),
                name: "SmallMod".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("mod".into()),
            },
        )
        .unwrap();
        patch_engine::enable_patch(&db_a, &repo_a, &p_small.id, true).unwrap();

        let big_src = tmp.path().join("big_mod");
        std::fs::create_dir_all(&big_src).unwrap();
        std::fs::write(big_src.join("huge.pak"), vec![0xABu8; 2 * 1024 * 1024]).unwrap();
        let _p_big = patch_engine::import_patch(
            &db_a,
            &repo_a,
            ImportPatchInput {
                game_id: game_a.id.clone(),
                source_path: big_src.to_string_lossy().into_owned(),
                name: "BigMod2MB".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("patch".into()),
            },
        )
        .unwrap();

        custom_save::create_custom_snapshot(
            &db_a,
            &saves_a,
            &game_a.id,
            "台式机进度",
            Some(vec![save_a_dir.to_string_lossy().into_owned()]),
        )
        .unwrap();

        let rep_a = sync_vault_now(&db_a, &settings_a, None, true).unwrap();
        assert_eq!(rep_a.pushed_saves, 1);
        assert_eq!(rep_a.pushed_patches, 1);
        assert_eq!(rep_a.skipped_patches, 1); // BigMod2MB exceeded 1 MB cap
        assert!(!vault_dir.join("modvault.db").exists());
        assert!(vault_dir
            .join("games/steam_777111/devices/device-a.json")
            .is_file());

        // Second sync on A is idempotent (0 duplicate uploads)
        let rep_a2 = sync_vault_now(&db_a, &settings_a, None, true).unwrap();
        assert_eq!(rep_a2.pushed_saves, 0);
        assert_eq!(rep_a2.pushed_patches, 0);

        // Machine B ("ROG Ally"): pulls A's save + SmallMod, detects diff, applies safely
        let db_b = db::init_db(&tmp.path().join("b.db")).unwrap();
        let repo_b = tmp.path().join("repo_b");
        let saves_b = tmp.path().join("saves_b");
        let game_b_dir = tmp.path().join("B_Games").join("TestGame");
        let save_b_dir = game_b_dir.join("www").join("save");
        std::fs::create_dir_all(game_b_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_b_dir).unwrap();
        std::fs::write(game_b_dir.join("base.bin"), b"BASE_B").unwrap();

        let settings_b = db::update_settings(
            &db_b,
            &AppSettings {
                patch_repo_root: repo_b.to_string_lossy().into_owned(),
                save_backup_root: saves_b.to_string_lossy().into_owned(),
                sync_vault_enabled: true,
                sync_vault_path: vault_dir.to_string_lossy().into_owned(),
                sync_device_id: "device-b".into(),
                sync_device_name: "掌机B".into(),
                sync_patches_enabled: true,
                sync_patch_max_mb: 1,
                ..AppSettings::default()
            },
        )
        .unwrap();

        let game_b = db::insert_manual_game(&db_b, "TestGame", &game_b_dir.to_string_lossy(), vec![])
            .unwrap();
        db_b.execute(
            "UPDATE games SET steam_app_id = '777111', sync_key = 'steam_777111' WHERE id = ?1",
            rusqlite::params![game_b.id],
        )
        .unwrap();

        let rep_b = sync_vault_now(&db_b, &settings_b, None, true).unwrap();
        assert_eq!(rep_b.pulled_saves, 1);
        assert_eq!(rep_b.pulled_patches, 1);
        assert_eq!(rep_b.game_statuses.len(), 1);
        let st_b = &rep_b.game_statuses[0];
        assert_eq!(st_b.remote_device_name.as_deref(), Some("台式机"));
        assert!(st_b.newer_remote_save_snapshot_id.is_some());
        assert_eq!(st_b.patch_plan_diff_enable, 1);

        // Before applying, Machine B's local files must remain untouched
        assert_eq!(std::fs::read(game_b_dir.join("base.bin")).unwrap(), b"BASE_B");
        assert!(!save_b_dir.join("file1.rpgsave").exists());

        // Apply remote sync plan on Machine B
        let apply_res = apply_remote_sync_plan(
            &db_b,
            &settings_b,
            &game_b.id,
            st_b.newer_remote_save_snapshot_id.as_deref(),
            true,
        )
        .unwrap();
        assert_eq!(apply_res.applied_save_files, 1);
        assert_eq!(apply_res.enabled_patches, 1);
        assert_eq!(
            std::fs::read(save_b_dir.join("file1.rpgsave")).unwrap(),
            b"SAVE_FROM_A"
        );
        assert_eq!(
            std::fs::read(game_b_dir.join("base.bin")).unwrap(),
            b"SMALL_MOD"
        );

        // After applying, a subsequent sync reports no pending diff
        let rep_b2 = sync_vault_now(&db_b, &settings_b, None, true).unwrap();
        assert!(rep_b2.game_statuses[0].newer_remote_save_snapshot_id.is_none());
        assert_eq!(rep_b2.game_statuses[0].patch_plan_diff_enable, 0);

        // Per-game "always" override on Machine A pushes BigMod2MB too
        db::update_game_sync_patch_policy(&db_a, &game_a.id, "always").unwrap();
        let rep_a_always = sync_vault_now(&db_a, &settings_a, None, false).unwrap();
        assert_eq!(rep_a_always.pushed_patches, 1);
        assert_eq!(rep_a_always.skipped_patches, 0);
    }

    #[test]
    fn deleted_snapshot_tombstone_prevents_resurrection_across_devices() {
        let tmp = tempdir().unwrap();
        let vault_dir = tmp.path().join("Vault");

        let db_a = db::init_db(&tmp.path().join("a.db")).unwrap();
        let repo_a = tmp.path().join("repo_a");
        let save_a_root = tmp.path().join("saves_a");
        let game_a_dir = tmp.path().join("GameA");
        let save_a_dir = game_a_dir.join("savedata");
        std::fs::create_dir_all(&save_a_dir).unwrap();
        std::fs::write(save_a_dir.join("slot1.sav"), b"SAVE_V1").unwrap();

        let settings_a = db::update_settings(
            &db_a,
            &AppSettings {
                patch_repo_root: repo_a.to_string_lossy().into_owned(),
                save_backup_root: save_a_root.to_string_lossy().into_owned(),
                sync_vault_enabled: true,
                sync_vault_path: vault_dir.to_string_lossy().into_owned(),
                sync_device_id: "dev-a".into(),
                sync_device_name: "PC-A".into(),
                ..AppSettings::default()
            },
        )
        .unwrap();
        let game_a = db::insert_manual_game(&db_a, "TombGame", &game_a_dir.to_string_lossy(), vec![]).unwrap();
        db_a.execute(
            "UPDATE games SET steam_app_id = '888111', sync_key = 'steam_888111' WHERE id = ?1",
            rusqlite::params![game_a.id],
        )
        .unwrap();

        let snap = custom_save::create_custom_snapshot(
            &db_a,
            &save_a_root,
            &game_a.id,
            "定时自动备份",
            Some(vec![save_a_dir.to_string_lossy().into_owned()]),
        )
        .unwrap();
        let rep1 = sync_vault_now(&db_a, &settings_a, None, true).unwrap();
        assert_eq!(rep1.pushed_saves, 1);

        // User deletes (or auto-prune removes) the snapshot on Device A, then syncs again
        custom_save::delete_snapshot(&db_a, &snap.id).unwrap();
        let rep2 = sync_vault_now(&db_a, &settings_a, None, true).unwrap();
        assert_eq!(rep2.pulled_saves, 0);
        assert!(db::list_save_snapshots_for_game(&db_a, &game_a.id)
            .unwrap()
            .is_empty());

        // Device B syncs from the same vault: tombstone ensures deleted save is NOT pulled
        let db_b = db::init_db(&tmp.path().join("b.db")).unwrap();
        let game_b_dir = tmp.path().join("GameB");
        std::fs::create_dir_all(&game_b_dir).unwrap();
        let settings_b = db::update_settings(
            &db_b,
            &AppSettings {
                patch_repo_root: tmp.path().join("repo_b").to_string_lossy().into_owned(),
                save_backup_root: tmp.path().join("saves_b").to_string_lossy().into_owned(),
                sync_vault_enabled: true,
                sync_vault_path: vault_dir.to_string_lossy().into_owned(),
                sync_device_id: "dev-b".into(),
                sync_device_name: "PC-B".into(),
                ..AppSettings::default()
            },
        )
        .unwrap();
        let game_b = db::insert_manual_game(&db_b, "TombGame", &game_b_dir.to_string_lossy(), vec![]).unwrap();
        db_b.execute(
            "UPDATE games SET steam_app_id = '888111', sync_key = 'steam_888111' WHERE id = ?1",
            rusqlite::params![game_b.id],
        )
        .unwrap();
        let rep_b = sync_vault_now(&db_b, &settings_b, None, true).unwrap();
        assert_eq!(rep_b.pulled_saves, 0);
    }
}
