use crate::error::AppError;
use crate::models::{AppSettings, Game, GameGroup, Patch, PatchFile, SaveSnapshot};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

pub struct DbState(pub Mutex<Connection>);

#[derive(Default)]
pub struct AppRuntimePrefs {
    pub minimize_to_tray: AtomicBool,
}

pub fn default_sync_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "我的电脑".to_string())
}

pub fn compute_game_sync_key(
    _source: &str,
    steam_app_id: Option<&str>,
    name: &str,
    id: &str,
) -> String {
    if let Some(app_id) = steam_app_id.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("steam_{app_id}");
    }
    let mut slug = String::new();
    let mut prev_underscore = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                slug.push(lc);
            }
            prev_underscore = false;
        } else if !prev_underscore && !slug.is_empty() {
            slug.push('_');
            prev_underscore = true;
        }
        if slug.chars().count() >= 32 {
            break;
        }
    }
    let slug_clean = slug.trim_matches('_');
    let short_id: String = id.chars().filter(|c| *c != '-').take(8).collect();
    if slug_clean.is_empty() {
        format!("custom_{short_id}")
    } else {
        format!("custom_{slug_clean}_{short_id}")
    }
}

pub fn resolve_stored_path(base_root: &Path, raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let p = Path::new(trimmed);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_root.join(trimmed.replace('/', std::path::MAIN_SEPARATOR_STR))
    }
}

pub fn to_relative_stored_path(base_root: &Path, full: &Path) -> String {
    let base_raw = base_root.to_string_lossy();
    let full_raw = full.to_string_lossy();
    let base_clean = base_raw.strip_prefix(r"\\?\").unwrap_or(&base_raw);
    let full_clean = full_raw.strip_prefix(r"\\?\").unwrap_or(&full_raw);

    let base_segs: Vec<&str> = base_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let full_segs: Vec<&str> = full_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if !base_segs.is_empty()
        && full_segs.len() > base_segs.len()
        && base_segs
            .iter()
            .zip(full_segs.iter())
            .all(|(b, f)| b.to_lowercase() == f.to_lowercase())
    {
        return full_segs[base_segs.len()..].join("/");
    }
    full_raw.into_owned()
}

pub fn is_drive_online(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        let cleaned = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        let bytes = cleaned.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let root = format!("{}:\\", bytes[0] as char);
            return Path::new(&root).exists();
        }
    }
    true
}

pub fn is_game_installed(source: &str, steam_app_id: Option<&str>, install_dir: &Path) -> bool {
    if !install_dir.is_dir() {
        return false;
    }
    if source == "steam" {
        if let Some(app_id) = steam_app_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(common_dir) = install_dir.parent() {
                let is_common = common_dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("common"))
                    .unwrap_or(false);
                if is_common {
                    if let Some(steamapps_dir) = common_dir.parent() {
                        if !steamapps_dir
                            .join(format!("appmanifest_{app_id}.acf"))
                            .is_file()
                        {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}

pub fn default_app_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.modvault.app")
}

pub fn checkpoint_wal_truncate(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
}

pub fn init_db(db_path: &Path) -> Result<Connection, AppError> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(db_path)?;
    conn.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;
        PRAGMA journal_mode = WAL;
        PRAGMA journal_size_limit = 8388608;
        PRAGMA synchronous = NORMAL;
        PRAGMA cache_size = -2000;
        PRAGMA temp_store = MEMORY;

        CREATE TABLE IF NOT EXISTS games (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          source TEXT NOT NULL,
          steam_app_id TEXT,
          install_dir TEXT NOT NULL,
          cover_path TEXT,
          ludusavi_title TEXT,
          custom_save_paths TEXT NOT NULL DEFAULT '[]',
          ignored_save_paths TEXT NOT NULL DEFAULT '[]',
          created_at INTEGER NOT NULL
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_games_steam_app_id
          ON games(steam_app_id) WHERE steam_app_id IS NOT NULL;

        CREATE TABLE IF NOT EXISTS patches (
          id TEXT PRIMARY KEY,
          game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
          name TEXT NOT NULL,
          version TEXT NOT NULL DEFAULT '',
          notes TEXT NOT NULL DEFAULT '',
          storage_dir TEXT NOT NULL,
          enabled INTEGER NOT NULL DEFAULT 0,
          enable_order INTEGER,
          file_count INTEGER NOT NULL DEFAULT 0,
          total_bytes INTEGER NOT NULL DEFAULT 0,
          created_at INTEGER NOT NULL,
          enabled_at INTEGER
        );

        CREATE INDEX IF NOT EXISTS idx_patches_game_enabled
          ON patches(game_id, enabled);

        CREATE TABLE IF NOT EXISTS patch_files (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          patch_id TEXT NOT NULL REFERENCES patches(id) ON DELETE CASCADE,
          rel_path TEXT NOT NULL,
          sha256 TEXT NOT NULL,
          size_bytes INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_patch_files_patch_id
          ON patch_files(patch_id);

        CREATE TABLE IF NOT EXISTS original_backups (
          game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
          rel_path TEXT NOT NULL,
          backup_file_path TEXT NOT NULL,
          original_sha256 TEXT NOT NULL,
          backed_up_at INTEGER NOT NULL,
          PRIMARY KEY (game_id, rel_path)
        );

        CREATE TABLE IF NOT EXISTS save_snapshots (
          id TEXT PRIMARY KEY,
          game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
          engine TEXT NOT NULL,
          label TEXT NOT NULL,
          backup_path TEXT NOT NULL,
          file_count INTEGER NOT NULL DEFAULT 0,
          total_bytes INTEGER NOT NULL DEFAULT 0,
          created_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_save_snapshots_game_created
          ON save_snapshots(game_id, created_at DESC);

        CREATE TABLE IF NOT EXISTS settings (
          key TEXT PRIMARY KEY,
          value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS game_groups (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL UNIQUE COLLATE NOCASE,
          sort_order INTEGER NOT NULL DEFAULT 0,
          created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sync_tombstones (
          game_sync_key TEXT NOT NULL,
          kind TEXT NOT NULL,
          item_key TEXT NOT NULL,
          deleted_at INTEGER NOT NULL,
          PRIMARY KEY (game_sync_key, kind, item_key)
        );
        ",
    )?;

    ensure_default_settings(&conn, db_path.parent().unwrap_or_else(|| Path::new(".")))?;
    // Idempotent column migrations for existing databases
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN custom_launch_path TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN custom_launch_args TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let has_workspace_col: bool = {
        let mut stmt = conn.prepare("PRAGMA table_info(games)")?;
        let cols: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .collect();
        cols.iter().any(|c| c == "in_workspace")
    };
    if !has_workspace_col {
        conn.execute(
            "ALTER TABLE games ADD COLUMN in_workspace INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
        conn.execute(
            "UPDATE games
             SET in_workspace = 1
             WHERE hidden = 0
               AND (
                 pinned = 1
                 OR source = 'manual'
                 OR EXISTS (SELECT 1 FROM patches p WHERE p.game_id = games.id)
                 OR EXISTS (SELECT 1 FROM save_snapshots s WHERE s.game_id = games.id)
               )",
            [],
        )?;
    }
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN group_name TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN name_customized INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN ignored_save_paths TEXT NOT NULL DEFAULT '[]'",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE patches ADD COLUMN category TEXT NOT NULL DEFAULT 'mod'",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN sync_key TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN sync_patch_policy TEXT NOT NULL DEFAULT 'inherit'",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN has_anti_cheat_cached INTEGER",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE games ADD COLUMN keep_when_uninstalled INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE patch_files ADD COLUMN was_preexisting INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE patches ADD COLUMN content_sha256 TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE save_snapshots ADD COLUMN content_fingerprint TEXT NOT NULL DEFAULT ''",
        [],
    );
    backfill_game_sync_keys(&conn)?;
    deduplicate_games_by_install_dir(&conn)?;
    seed_game_groups_from_games(&conn)?;
    prune_empty_game_groups(&conn)?;
    checkpoint_wal_truncate(&conn);
    Ok(conn)
}

fn seed_game_groups_from_games(conn: &Connection) -> Result<(), AppError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT TRIM(group_name)
         FROM games
         WHERE in_workspace = 1
           AND hidden = 0
           AND TRIM(group_name) != ''
         ORDER BY TRIM(group_name) COLLATE NOCASE ASC",
    )?;
    let names: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .filter_map(Result::ok)
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let mut next_order: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(sort_order), -1) FROM game_groups",
            [],
            |row| row.get(0),
        )
        .unwrap_or(-1);
    let now = chrono::Utc::now().timestamp();
    for gname in names {
        let exists: Option<String> = conn
            .query_row(
                "SELECT id FROM game_groups WHERE LOWER(name) = LOWER(?1) LIMIT 1",
                params![gname],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            next_order += 1;
            conn.execute(
                "INSERT INTO game_groups (id, name, sort_order, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![uuid::Uuid::new_v4().to_string(), gname, next_order, now],
            )?;
        }
    }
    Ok(())
}

fn normalize_dir_key(raw: &str) -> String {
    raw.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

struct DupGameRow {
    id: String,
    install_dir: String,
    cover_path: Option<String>,
    in_workspace: bool,
    group_name: String,
    created_at: i64,
    child_count: i64,
}

fn deduplicate_games_by_install_dir(conn: &Connection) -> Result<(), AppError> {
    let mut stmt = conn.prepare(
        "SELECT
           g.id, g.install_dir, g.cover_path, g.in_workspace, g.group_name, g.created_at,
           (SELECT COUNT(*) FROM patches p WHERE p.game_id = g.id) +
           (SELECT COUNT(*) FROM save_snapshots s WHERE s.game_id = g.id) AS child_count
         FROM games g",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(DupGameRow {
                id: row.get(0)?,
                install_dir: row.get(1)?,
                cover_path: row.get(2)?,
                in_workspace: row.get::<_, i64>(3)? != 0,
                group_name: row.get(4)?,
                created_at: row.get(5)?,
                child_count: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut groups: std::collections::HashMap<String, Vec<DupGameRow>> =
        std::collections::HashMap::new();
    for row in rows {
        let key = normalize_dir_key(&row.install_dir);
        if key.is_empty() {
            continue;
        }
        groups.entry(key).or_default().push(row);
    }

    for (_, mut group) in groups {
        if group.len() < 2 {
            continue;
        }
        group.sort_by(|a, b| {
            b.child_count
                .cmp(&a.child_count)
                .then_with(|| {
                    let a_has_cov = a
                        .cover_path
                        .as_deref()
                        .map(|p| !p.trim().is_empty())
                        .unwrap_or(false);
                    let b_has_cov = b
                        .cover_path
                        .as_deref()
                        .map(|p| !p.trim().is_empty())
                        .unwrap_or(false);
                    b_has_cov.cmp(&a_has_cov)
                })
                .then_with(|| a.created_at.cmp(&b.created_at))
        });

        let any_in_workspace = group.iter().any(|r| r.in_workspace);
        let best_cover = group
            .iter()
            .find_map(|r| r.cover_path.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));
        let best_group = group
            .iter()
            .find_map(|r| {
                let s = r.group_name.trim();
                if s.is_empty() {
                    None
                } else {
                    Some(s.to_string())
                }
            });

        let keeper_id = group[0].id.clone();
        let keeper_lacks_cover = group[0]
            .cover_path
            .as_deref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        let keeper_lacks_group = group[0].group_name.trim().is_empty();

        conn.execute("BEGIN IMMEDIATE", [])?;
        let tx_res: Result<(), AppError> = (|| {
            for dup in group.into_iter().skip(1) {
                conn.execute(
                    "UPDATE patches SET game_id = ?1 WHERE game_id = ?2",
                    params![keeper_id, dup.id],
                )?;
                conn.execute(
                    "UPDATE OR IGNORE original_backups SET game_id = ?1 WHERE game_id = ?2",
                    params![keeper_id, dup.id],
                )?;
                conn.execute(
                    "DELETE FROM original_backups WHERE game_id = ?1",
                    params![dup.id],
                )?;
                conn.execute(
                    "UPDATE save_snapshots SET game_id = ?1 WHERE game_id = ?2",
                    params![keeper_id, dup.id],
                )?;
                conn.execute("DELETE FROM games WHERE id = ?1", params![dup.id])?;
            }

            if any_in_workspace {
                conn.execute(
                    "UPDATE games SET in_workspace = 1, hidden = 0 WHERE id = ?1",
                    params![keeper_id],
                )?;
            }
            if keeper_lacks_cover {
                if let Some(cov) = best_cover {
                    conn.execute(
                        "UPDATE games SET cover_path = ?1 WHERE id = ?2",
                        params![cov, keeper_id],
                    )?;
                }
            }
            if keeper_lacks_group {
                if let Some(grp) = best_group {
                    conn.execute(
                        "UPDATE games SET group_name = ?1 WHERE id = ?2",
                        params![grp, keeper_id],
                    )?;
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

    Ok(())
}

fn backfill_game_sync_keys(conn: &Connection) -> Result<(), AppError> {
    let rows: Vec<(String, String, Option<String>, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, source, steam_app_id, name FROM games WHERE TRIM(sync_key) = ''",
        )?;
        let iter = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut list = Vec::new();
        for r in iter {
            list.push(r?);
        }
        list
    };
    for (id, source, steam_app_id, name) in rows {
        let key = compute_game_sync_key(&source, steam_app_id.as_deref(), &name, &id);
        conn.execute(
            "UPDATE games SET sync_key = ?1 WHERE id = ?2",
            params![key, id],
        )?;
    }
    Ok(())
}

#[cfg(windows)]
mod win_dpapi {
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut core::ffi::c_void,
            p_prompt_struct: *mut core::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut core::ffi::c_void,
            p_prompt_struct: *mut core::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    pub fn protect(raw: &str) -> Result<String, crate::error::AppError> {
        if raw.is_empty() {
            return Ok(String::new());
        }
        let mut bytes = raw.as_bytes().to_vec();
        let in_blob = DataBlob {
            cb_data: bytes.len() as u32,
            pb_data: bytes.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok != 0 && !out_blob.pb_data.is_null() {
            let enc =
                unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
            let out = format!("dpapi:{}", hex::encode(enc));
            unsafe {
                LocalFree(out_blob.pb_data as *mut core::ffi::c_void);
            }
            Ok(out)
        } else {
            Err(crate::error::AppError::Other(
                "Windows DPAPI 凭据加密失败，已拒绝以明文写入密码".into(),
            ))
        }
    }

    pub fn unprotect(stored: &str) -> (String, bool) {
        let Some(hex_part) = stored.strip_prefix("dpapi:") else {
            return (stored.to_string(), false);
        };
        let Ok(mut cipher) = hex::decode(hex_part) else {
            return (String::new(), true);
        };
        if cipher.is_empty() {
            return (String::new(), true);
        }
        let in_blob = DataBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok != 0 && !out_blob.pb_data.is_null() {
            let plain =
                unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
            let text = String::from_utf8_lossy(plain).into_owned();
            unsafe {
                LocalFree(out_blob.pb_data as *mut core::ffi::c_void);
            }
            (text, false)
        } else {
            (String::new(), true)
        }
    }
}

fn protect_secret(raw: &str) -> Result<String, AppError> {
    #[cfg(windows)]
    {
        win_dpapi::protect(raw)
    }
    #[cfg(not(windows))]
    {
        Ok(raw.to_string())
    }
}

fn unprotect_secret(stored: &str) -> (String, bool) {
    #[cfg(windows)]
    {
        win_dpapi::unprotect(stored)
    }
    #[cfg(not(windows))]
    {
        (stored.to_string(), false)
    }
}

fn ensure_default_settings(conn: &Connection, base_dir: &Path) -> Result<(), AppError> {
    let device_id = uuid::Uuid::new_v4().to_string();
    let device_name = default_sync_device_name();
    let defaults = [
        (
            "patch_repo_root",
            base_dir.join("repo").to_string_lossy().into_owned(),
        ),
        (
            "save_backup_root",
            base_dir.join("saves").to_string_lossy().into_owned(),
        ),
        ("steam_path_override", String::new()),
        ("theme", "modvault-light".to_string()),
        ("sync_vault_enabled", "false".to_string()),
        ("sync_vault_path", String::new()),
        ("sync_device_id", device_id),
        ("sync_device_name", device_name),
        ("sync_patches_enabled", "true".to_string()),
        ("sync_patch_max_mb", "500".to_string()),
        ("sync_mode", "local".to_string()),
        ("sync_webdav_url", String::new()),
        ("sync_webdav_username", String::new()),
        ("sync_webdav_password", String::new()),
    ];

    for (key, value) in defaults {
        conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
    }
    Ok(())
}

pub fn get_settings(conn: &Connection) -> Result<AppSettings, AppError> {
    let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;

    let base = default_app_data_dir();
    let mut settings = AppSettings {
        patch_repo_root: base.join("repo").to_string_lossy().into_owned(),
        save_backup_root: base.join("saves").to_string_lossy().into_owned(),
        ..AppSettings::default()
    };

    for row in rows {
        let (k, v) = row?;
        match k.as_str() {
            "patch_repo_root" => settings.patch_repo_root = v,
            "save_backup_root" => settings.save_backup_root = v,
            "steam_path_override" => settings.steam_path_override = v,
            "theme" => settings.theme = v,
            "auto_start" => settings.auto_start = v == "true",
            "close_action" => {
                if v == "minimize_to_tray" || v == "exit" {
                    settings.close_action = v;
                }
            }
            "after_launch_action" => {
                if v == "minimize" || v == "keep" {
                    settings.after_launch_action = v;
                }
            }
            "auto_scan_steam_on_startup" => settings.auto_scan_steam_on_startup = v == "true",
            "auto_backup_enabled" => settings.auto_backup_enabled = v == "true",
            "auto_backup_while_running" => settings.auto_backup_while_running = v != "false",
            "auto_backup_interval_minutes" => {
                if let Ok(mins) = v.parse::<u32>() {
                    settings.auto_backup_interval_minutes = mins.clamp(1, 1440);
                }
            }
            "auto_backup_on_game_exit" => settings.auto_backup_on_game_exit = v != "false",
            "auto_backup_max_keep" => {
                if let Ok(cap) = v.parse::<u32>() {
                    settings.auto_backup_max_keep = cap.min(500);
                }
            }
            "auto_check_updates" => settings.auto_check_updates = v != "false",
            "sync_vault_enabled" => settings.sync_vault_enabled = v == "true",
            "sync_vault_path" => settings.sync_vault_path = v,
            "sync_device_id" => settings.sync_device_id = v,
            "sync_device_name" => settings.sync_device_name = v,
            "sync_patches_enabled" => settings.sync_patches_enabled = v != "false",
            "sync_patch_max_mb" => {
                if let Ok(mb) = v.parse::<u32>() {
                    settings.sync_patch_max_mb = mb.min(102_400);
                }
            }
            "sync_mode" => {
                if v == "webdav" || v == "local" {
                    settings.sync_mode = v;
                }
            }
            "sync_webdav_url" => settings.sync_webdav_url = v,
            "sync_webdav_username" => settings.sync_webdav_username = v,
            "sync_webdav_password" => {
                let (plain, _failed) = unprotect_secret(&v);
                settings.sync_webdav_password = plain;
            }
            _ => {}
        }
    }
    if settings.sync_device_id.trim().is_empty() {
        let generated = uuid::Uuid::new_v4().to_string();
        let _ = conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES ('sync_device_id', ?1)",
            params![generated],
        );
        settings.sync_device_id = generated;
    }
    if settings.sync_device_name.trim().is_empty() {
        settings.sync_device_name = default_sync_device_name();
    }
    Ok(settings)
}

pub fn update_settings(conn: &Connection, settings: &AppSettings) -> Result<AppSettings, AppError> {
    if settings.patch_repo_root.trim().is_empty() || settings.save_backup_root.trim().is_empty() {
        return Err(AppError::InvalidInput(
            "补丁仓库路径与存档备份路径不能为空".into(),
        ));
    }
    let close_action = if settings.close_action == "minimize_to_tray" {
        "minimize_to_tray"
    } else {
        "exit"
    };
    let after_launch_action = if settings.after_launch_action == "minimize" {
        "minimize"
    } else {
        "keep"
    };
    let auto_start_str = if settings.auto_start { "true" } else { "false" };
    let auto_scan_str = if settings.auto_scan_steam_on_startup {
        "true"
    } else {
        "false"
    };
    let auto_backup_str = if settings.auto_backup_enabled {
        "true"
    } else {
        "false"
    };
    let while_running_str = if settings.auto_backup_while_running {
        "true"
    } else {
        "false"
    };
    let on_exit_str = if settings.auto_backup_on_game_exit {
        "true"
    } else {
        "false"
    };
    let auto_check_updates_str = if settings.auto_check_updates {
        "true"
    } else {
        "false"
    };
    let interval_str = settings.auto_backup_interval_minutes.clamp(1, 1440).to_string();
    let max_keep_str = settings.auto_backup_max_keep.min(500).to_string();
    let sync_vault_enabled_str = if settings.sync_vault_enabled {
        "true"
    } else {
        "false"
    };
    let sync_patches_enabled_str = if settings.sync_patches_enabled {
        "true"
    } else {
        "false"
    };
    let sync_patch_max_mb_str = settings.sync_patch_max_mb.min(102_400).to_string();
    let existing_device_id: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'sync_device_id'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let sync_device_id = if !settings.sync_device_id.trim().is_empty() {
        settings.sync_device_id.trim().to_string()
    } else if let Some(eid) = existing_device_id.filter(|s| !s.trim().is_empty()) {
        eid
    } else {
        uuid::Uuid::new_v4().to_string()
    };
    let sync_device_name = if settings.sync_device_name.trim().is_empty() {
        default_sync_device_name()
    } else {
        settings.sync_device_name.trim().to_string()
    };
    let sync_mode = if settings.sync_mode == "webdav" {
        "webdav"
    } else {
        "local"
    };
    let existing_raw_webdav_pass: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'sync_webdav_password'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let existing_pass_decrypt_failed = existing_raw_webdav_pass
        .as_deref()
        .map(|s| unprotect_secret(s).1)
        .unwrap_or(false);
    let preserve_unreadable_pass =
        existing_pass_decrypt_failed && settings.sync_webdav_password.is_empty();
    let protected_webdav_password = if preserve_unreadable_pass {
        existing_raw_webdav_pass.unwrap_or_default()
    } else {
        protect_secret(settings.sync_webdav_password.as_str())?
    };

    let pairs = [
        ("patch_repo_root", settings.patch_repo_root.trim()),
        ("save_backup_root", settings.save_backup_root.trim()),
        ("steam_path_override", settings.steam_path_override.trim()),
        ("theme", settings.theme.trim()),
        ("auto_start", auto_start_str),
        ("close_action", close_action),
        ("after_launch_action", after_launch_action),
        ("auto_scan_steam_on_startup", auto_scan_str),
        ("auto_backup_enabled", auto_backup_str),
        ("auto_backup_while_running", while_running_str),
        ("auto_backup_interval_minutes", interval_str.as_str()),
        ("auto_backup_on_game_exit", on_exit_str),
        ("auto_backup_max_keep", max_keep_str.as_str()),
        ("auto_check_updates", auto_check_updates_str),
        ("sync_vault_enabled", sync_vault_enabled_str),
        ("sync_vault_path", settings.sync_vault_path.trim()),
        ("sync_device_id", sync_device_id.as_str()),
        ("sync_device_name", sync_device_name.as_str()),
        ("sync_patches_enabled", sync_patches_enabled_str),
        ("sync_patch_max_mb", sync_patch_max_mb_str.as_str()),
        ("sync_mode", sync_mode),
        ("sync_webdav_url", settings.sync_webdav_url.trim()),
        ("sync_webdav_username", settings.sync_webdav_username.trim()),
        ("sync_webdav_password", protected_webdav_password.as_str()),
    ];
    conn.execute("BEGIN IMMEDIATE", [])?;
    let tx_res: Result<(), AppError> = (|| {
        let mut stmt = conn.prepare(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?;
        for (k, v) in pairs {
            stmt.execute(params![k, v])?;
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
    get_settings(conn)
}

pub fn list_games(conn: &Connection) -> Result<Vec<Game>, AppError> {
    let mut stmt = conn.prepare(
        "
        SELECT
          g.id, g.name, g.source, g.steam_app_id, g.install_dir,
          g.cover_path, g.custom_save_paths,
          g.custom_launch_path, g.custom_launch_args, g.hidden,
          g.in_workspace, g.group_name, g.created_at,
          (SELECT COUNT(*) FROM patches p WHERE p.game_id = g.id) AS patch_count,
          (SELECT COUNT(*) FROM patches p WHERE p.game_id = g.id AND p.enabled = 1) AS enabled_patch_count,
          (SELECT COUNT(*) FROM save_snapshots s WHERE s.game_id = g.id) AS snapshot_count,
          g.ignored_save_paths, g.sync_key, g.sync_patch_policy, g.has_anti_cheat_cached
        FROM games g
        ORDER BY g.hidden ASC, enabled_patch_count DESC, g.name COLLATE NOCASE ASC
        ",
    )?;

    let mut anti_cheat_updates: Vec<(String, i64)> = Vec::new();
    let rows = stmt.query_map([], |row| {
        let custom_json: String = row.get(6)?;
        let custom_save_paths: Vec<String> =
            serde_json::from_str(&custom_json).unwrap_or_default();
        let ignored_json: String = row.get(16)?;
        let ignored_save_paths: Vec<String> =
            serde_json::from_str(&ignored_json).unwrap_or_default();
        let id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let source: String = row.get(2)?;
        let steam_app_id: Option<String> = row.get(3)?;
        let raw_sync_key: String = row.get(17)?;
        let sync_key = if raw_sync_key.trim().is_empty() {
            compute_game_sync_key(&source, steam_app_id.as_deref(), &name, &id)
        } else {
            raw_sync_key
        };
        let sync_patch_policy: String = row.get(18)?;
        let cached_ac: Option<i64> = row.get(19)?;
        let install_dir: String = row.get(4)?;
        let install_path = Path::new(&install_dir);
        let dir_exists = is_game_installed(&source, steam_app_id.as_deref(), install_path);
        let has_anti_cheat = if !dir_exists {
            false
        } else if let Some(v) = cached_ac {
            v != 0
        } else {
            let detected = crate::launcher::detect_anti_cheat(install_path);
            anti_cheat_updates.push((id.clone(), if detected { 1 } else { 0 }));
            detected
        };
        Ok(Game {
            id,
            name,
            source,
            steam_app_id,
            sync_key,
            sync_patch_policy,
            install_dir,
            dir_exists,
            cover_path: row.get(5)?,
            custom_save_paths,
            ignored_save_paths,
            custom_launch_path: row.get(7)?,
            custom_launch_args: row.get(8)?,
            has_anti_cheat,
            hidden: row.get::<_, i64>(9)? != 0,
            in_workspace: row.get::<_, i64>(10)? != 0,
            group_name: row.get(11)?,
            created_at: row.get(12)?,
            patch_count: row.get(13)?,
            enabled_patch_count: row.get(14)?,
            snapshot_count: row.get(15)?,
        })
    })?;

    let mut games = Vec::new();
    for r in rows {
        games.push(r?);
    }
    drop(stmt);

    if !anti_cheat_updates.is_empty() {
        for (gid, val) in anti_cheat_updates {
            let _ = conn.execute(
                "UPDATE games SET has_anti_cheat_cached = ?1 WHERE id = ?2",
                params![val, gid],
            );
        }
    }
    Ok(games)
}

pub fn get_game(conn: &Connection, game_id: &str) -> Result<Game, AppError> {
    let mut stmt = conn.prepare(
        "
        SELECT
          g.id, g.name, g.source, g.steam_app_id, g.install_dir,
          g.cover_path, g.custom_save_paths,
          g.custom_launch_path, g.custom_launch_args, g.hidden,
          g.in_workspace, g.group_name, g.created_at,
          (SELECT COUNT(*) FROM patches p WHERE p.game_id = g.id) AS patch_count,
          (SELECT COUNT(*) FROM patches p WHERE p.game_id = g.id AND p.enabled = 1) AS enabled_patch_count,
          (SELECT COUNT(*) FROM save_snapshots s WHERE s.game_id = g.id) AS snapshot_count,
          g.ignored_save_paths, g.sync_key, g.sync_patch_policy, g.has_anti_cheat_cached
        FROM games g
        WHERE g.id = ?1
        ",
    )?;
    let mut ac_backfill: Option<i64> = None;
    let res = stmt
        .query_row(params![game_id], |row| {
            let custom_json: String = row.get(6)?;
            let custom_save_paths: Vec<String> =
                serde_json::from_str(&custom_json).unwrap_or_default();
            let ignored_json: String = row.get(16)?;
            let ignored_save_paths: Vec<String> =
                serde_json::from_str(&ignored_json).unwrap_or_default();
            let id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let source: String = row.get(2)?;
            let steam_app_id: Option<String> = row.get(3)?;
            let raw_sync_key: String = row.get(17)?;
            let sync_key = if raw_sync_key.trim().is_empty() {
                compute_game_sync_key(&source, steam_app_id.as_deref(), &name, &id)
            } else {
                raw_sync_key
            };
            let sync_patch_policy: String = row.get(18)?;
            let cached_ac: Option<i64> = row.get(19)?;
            let install_dir: String = row.get(4)?;
            let install_path = Path::new(&install_dir);
            let dir_exists = is_game_installed(&source, steam_app_id.as_deref(), install_path);
            let has_anti_cheat = if !dir_exists {
                false
            } else if let Some(v) = cached_ac {
                v != 0
            } else {
                let detected = crate::launcher::detect_anti_cheat(install_path);
                ac_backfill = Some(if detected { 1 } else { 0 });
                detected
            };
            Ok(Game {
                id,
                name,
                source,
                steam_app_id,
                sync_key,
                sync_patch_policy,
                install_dir,
                dir_exists,
                cover_path: row.get(5)?,
                custom_save_paths,
                ignored_save_paths,
                custom_launch_path: row.get(7)?,
                custom_launch_args: row.get(8)?,
                has_anti_cheat,
                hidden: row.get::<_, i64>(9)? != 0,
                in_workspace: row.get::<_, i64>(10)? != 0,
                group_name: row.get(11)?,
                created_at: row.get(12)?,
                patch_count: row.get(13)?,
                enabled_patch_count: row.get(14)?,
                snapshot_count: row.get(15)?,
            })
        })
        .optional()?;
    drop(stmt);
    if let (Some(val), Some(g)) = (ac_backfill, res.as_ref()) {
        let _ = conn.execute(
            "UPDATE games SET has_anti_cheat_cached = ?1 WHERE id = ?2",
            params![val, g.id],
        );
    }
    res.ok_or_else(|| AppError::NotFound(format!("未找到游戏: {game_id}")))
}

pub fn list_game_monitor_targets(
    conn: &Connection,
) -> Result<Vec<(String, String, String)>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, install_dir, custom_launch_path
         FROM games
         WHERE in_workspace = 1 AND hidden = 0",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn list_game_install_dirs(conn: &Connection) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare("SELECT install_dir FROM games WHERE TRIM(install_dir) != ''")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_patch_content_sha256_cached(
    conn: &Connection,
    patch_id: &str,
) -> Result<Option<String>, AppError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT content_sha256 FROM patches WHERE id = ?1",
            params![patch_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

pub fn set_patch_content_sha256_cached(
    conn: &Connection,
    patch_id: &str,
    sha256: &str,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE patches SET content_sha256 = ?1 WHERE id = ?2",
        params![sha256.trim(), patch_id],
    )?;
    Ok(())
}

pub fn get_snapshot_fingerprint_cached(
    conn: &Connection,
    snapshot_id: &str,
) -> Result<Option<String>, AppError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT content_fingerprint FROM save_snapshots WHERE id = ?1",
            params![snapshot_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

pub fn set_snapshot_fingerprint_cached(
    conn: &Connection,
    snapshot_id: &str,
    fp: &str,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE save_snapshots SET content_fingerprint = ?1 WHERE id = ?2",
        params![fp.trim(), snapshot_id],
    )?;
    Ok(())
}

pub fn record_sync_tombstone(
    conn: &Connection,
    game_sync_key: &str,
    kind: &str,
    item_key: &str,
) -> Result<(), AppError> {
    let gk = game_sync_key.trim();
    let ik = item_key.trim().to_ascii_lowercase();
    if gk.is_empty() || ik.is_empty() {
        return Ok(());
    }
    let now = chrono::Utc::now().timestamp();
    conn.execute(
        "INSERT INTO sync_tombstones (game_sync_key, kind, item_key, deleted_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(game_sync_key, kind, item_key) DO UPDATE SET deleted_at = excluded.deleted_at",
        params![gk, kind, ik, now],
    )?;
    Ok(())
}

pub fn clear_sync_tombstone(
    conn: &Connection,
    game_sync_key: &str,
    kind: &str,
    item_key: &str,
) -> Result<(), AppError> {
    let gk = game_sync_key.trim();
    let ik = item_key.trim().to_ascii_lowercase();
    if gk.is_empty() || ik.is_empty() {
        return Ok(());
    }
    conn.execute(
        "DELETE FROM sync_tombstones WHERE game_sync_key = ?1 AND kind = ?2 AND item_key = ?3",
        params![gk, kind, ik],
    )?;
    Ok(())
}

pub fn list_sync_tombstones(
    conn: &Connection,
    game_sync_key: &str,
    kind: &str,
) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT item_key FROM sync_tombstones WHERE game_sync_key = ?1 AND kind = ?2",
    )?;
    let rows = stmt.query_map(params![game_sync_key.trim(), kind], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn set_game_workspace(
    conn: &Connection,
    game_id: &str,
    in_workspace: bool,
) -> Result<Game, AppError> {
    let changed = if in_workspace {
        conn.execute(
            "UPDATE games SET in_workspace = 1, hidden = 0 WHERE id = ?1",
            params![game_id],
        )?
    } else {
        conn.execute(
            "UPDATE games SET in_workspace = 0 WHERE id = ?1",
            params![game_id],
        )?
    };
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到游戏: {game_id}")));
    }
    if in_workspace {
        seed_game_groups_from_games(conn)?;
    } else {
        prune_empty_game_groups(conn)?;
    }
    get_game(conn, game_id)
}

pub fn prune_empty_game_groups(conn: &Connection) -> Result<usize, AppError> {
    let removed = conn.execute(
        "DELETE FROM game_groups
         WHERE NOT EXISTS (
           SELECT 1 FROM games g
           WHERE g.in_workspace = 1
             AND g.hidden = 0
             AND LOWER(TRIM(g.group_name)) = LOWER(game_groups.name)
         )",
        [],
    )?;
    Ok(removed)
}

pub fn prune_empty_uninstalled_games(conn: &Connection) -> Result<Vec<String>, AppError> {
    let candidates: Vec<(String, String, Option<String>, String)> = {
        let mut stmt = conn.prepare(
            "SELECT g.id, g.source, g.steam_app_id, g.install_dir
             FROM games g
             WHERE g.keep_when_uninstalled = 0
               AND NOT EXISTS (SELECT 1 FROM save_snapshots s WHERE s.game_id = g.id)
               AND NOT EXISTS (SELECT 1 FROM patches p WHERE p.game_id = g.id)",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        out
    };

    let mut pruned_ids = Vec::new();
    for (gid, source, steam_app_id, install_dir) in candidates {
        let path = Path::new(&install_dir);
        // Never prune a game if its drive root (e.g. disconnected external USB drive) is offline.
        if !is_drive_online(path) {
            continue;
        }
        if !is_game_installed(&source, steam_app_id.as_deref(), path) {
            conn.execute("DELETE FROM games WHERE id = ?1", params![gid])?;
            pruned_ids.push(gid);
        }
    }

    if !pruned_ids.is_empty() {
        let _ = prune_empty_game_groups(conn);
    }
    Ok(pruned_ids)
}

pub fn list_game_groups(conn: &Connection) -> Result<Vec<GameGroup>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, sort_order, created_at
         FROM game_groups
         ORDER BY name COLLATE NOCASE ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(GameGroup {
            id: row.get(0)?,
            name: row.get(1)?,
            sort_order: row.get(2)?,
            created_at: row.get(3)?,
        })
    })?;
    let mut groups = Vec::new();
    for r in rows {
        groups.push(r?);
    }
    Ok(groups)
}

pub fn create_game_group(conn: &Connection, name: &str) -> Result<GameGroup, AppError> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(AppError::InvalidInput("分组名称不能为空".into()));
    }
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM game_groups WHERE LOWER(name) = LOWER(?1) LIMIT 1",
            params![clean],
            |row| row.get(0),
        )
        .optional()?;
    if existing.is_some() {
        return Err(AppError::InvalidInput("分组名称已存在".into()));
    }
    let next_order: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM game_groups",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let now = chrono::Utc::now().timestamp();
    let group = GameGroup {
        id: uuid::Uuid::new_v4().to_string(),
        name: clean.to_string(),
        sort_order: next_order,
        created_at: now,
    };
    conn.execute(
        "INSERT INTO game_groups (id, name, sort_order, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![group.id, group.name, group.sort_order, group.created_at],
    )?;
    Ok(group)
}

pub fn rename_game_group(
    conn: &Connection,
    group_id: &str,
    new_name: &str,
) -> Result<GameGroup, AppError> {
    let clean = new_name.trim();
    if clean.is_empty() {
        return Err(AppError::InvalidInput("分组名称不能为空".into()));
    }
    let old = conn
        .query_row(
            "SELECT id, name, sort_order, created_at FROM game_groups WHERE id = ?1",
            params![group_id],
            |row| {
                Ok(GameGroup {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    sort_order: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("未找到分组: {group_id}")))?;

    if !old.name.eq_ignore_ascii_case(clean) && old.name.to_lowercase() != clean.to_lowercase() {
        let conflict: Option<String> = conn
            .query_row(
                "SELECT id FROM game_groups WHERE LOWER(name) = LOWER(?1) AND id != ?2 LIMIT 1",
                params![clean, group_id],
                |row| row.get(0),
            )
            .optional()?;
        if conflict.is_some() {
            return Err(AppError::InvalidInput("分组名称已存在".into()));
        }
    }

    conn.execute("BEGIN IMMEDIATE", [])?;
    let tx_res: Result<(), AppError> = (|| {
        conn.execute(
            "UPDATE game_groups SET name = ?1 WHERE id = ?2",
            params![clean, group_id],
        )?;
        conn.execute(
            "UPDATE games SET group_name = ?1 WHERE LOWER(TRIM(group_name)) = LOWER(?2)",
            params![clean, old.name],
        )?;
        Ok(())
    })();
    match tx_res {
        Ok(()) => conn.execute("COMMIT", [])?,
        Err(err) => {
            let _ = conn.execute("ROLLBACK", []);
            return Err(err);
        }
    };

    Ok(GameGroup {
        id: old.id,
        name: clean.to_string(),
        sort_order: old.sort_order,
        created_at: old.created_at,
    })
}

pub fn delete_game_group(conn: &Connection, group_id: &str) -> Result<(), AppError> {
    let old_name: String = conn
        .query_row(
            "SELECT name FROM game_groups WHERE id = ?1",
            params![group_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("未找到分组: {group_id}")))?;

    conn.execute("BEGIN IMMEDIATE", [])?;
    let tx_res: Result<(), AppError> = (|| {
        conn.execute(
            "UPDATE games SET group_name = '' WHERE LOWER(TRIM(group_name)) = LOWER(?1)",
            params![old_name],
        )?;
        conn.execute("DELETE FROM game_groups WHERE id = ?1", params![group_id])?;
        Ok(())
    })();
    match tx_res {
        Ok(()) => {
            conn.execute("COMMIT", [])?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute("ROLLBACK", []);
            Err(err)
        }
    }
}

pub fn set_game_group(
    conn: &Connection,
    game_id: &str,
    group_name: &str,
) -> Result<Game, AppError> {
    set_game_group_with_prune(conn, game_id, group_name, true)
}

pub fn set_game_group_with_prune(
    conn: &Connection,
    game_id: &str,
    group_name: &str,
    prune_empty: bool,
) -> Result<Game, AppError> {
    let clean = group_name.trim();
    let canonical = if clean.is_empty() {
        String::new()
    } else {
        let existing: Option<String> = conn
            .query_row(
                "SELECT name FROM game_groups WHERE LOWER(name) = LOWER(?1) LIMIT 1",
                params![clean],
                |row| row.get(0),
            )
            .optional()?;
        match existing {
            Some(name) => name,
            None => create_game_group(conn, clean)?.name,
        }
    };
    let changed = conn.execute(
        "UPDATE games SET group_name = ?1 WHERE id = ?2",
        params![canonical, game_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到游戏: {game_id}")));
    }
    if prune_empty {
        prune_empty_game_groups(conn)?;
    }
    get_game(conn, game_id)
}

pub fn delete_game_cover_files(covers_dir: &Path, game_id: &str) {
    let prefix = format!("{game_id}_");
    if covers_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(covers_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with(&prefix) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
}

pub fn update_game_cover(
    conn: &Connection,
    covers_dir: &Path,
    game_id: &str,
    source_image_path: Option<&str>,
) -> Result<Game, AppError> {
    let _existing = get_game(conn, game_id)?;

    delete_game_cover_files(covers_dir, game_id);

    let cleaned = source_image_path.map(str::trim).filter(|s| !s.is_empty());
    let next_cover: Option<String> = match cleaned {
        Some(src_str) => {
            let src = Path::new(src_str);
            if !src.is_file() {
                return Err(AppError::NotFound(format!("找不到封面图片: {src_str}")));
            }
            let ext = src
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif") {
                return Err(AppError::UnsupportedFormat(
                    "不支持的图片格式，请选择 png / jpg / webp / bmp / gif".into(),
                ));
            }
            std::fs::create_dir_all(covers_dir)?;
            let ts = chrono::Utc::now().timestamp_millis();
            let dest = covers_dir.join(format!("{game_id}_{ts}.{ext}"));
            std::fs::copy(src, &dest)?;
            Some(dest.to_string_lossy().into_owned())
        }
        None => None,
    };

    conn.execute(
        "UPDATE games SET cover_path = ?1 WHERE id = ?2",
        params![next_cover, game_id],
    )?;
    get_game(conn, game_id)
}

pub fn toggle_game_hidden(
    conn: &Connection,
    game_id: &str,
    hidden: bool,
) -> Result<Game, AppError> {
    let changed = if hidden {
        conn.execute(
            "UPDATE games SET hidden = 1 WHERE id = ?1",
            params![game_id],
        )?
    } else {
        conn.execute(
            "UPDATE games SET hidden = 0 WHERE id = ?1",
            params![game_id],
        )?
    };
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到游戏: {game_id}")));
    }
    if hidden {
        prune_empty_game_groups(conn)?;
    } else {
        seed_game_groups_from_games(conn)?;
    }
    get_game(conn, game_id)
}

pub fn insert_manual_game(
    conn: &Connection,
    name: &str,
    install_dir: &str,
    custom_save_paths: Vec<String>,
) -> Result<Game, AppError> {
    let trimmed_name = name.trim();
    let trimmed_dir = install_dir.trim();
    if trimmed_name.is_empty() {
        return Err(AppError::InvalidInput("游戏名称不能为空".into()));
    }
    if !Path::new(trimmed_dir).is_dir() {
        return Err(AppError::InvalidInput("所选游戏目录不存在".into()));
    }

    let target_key = normalize_dir_key(trimmed_dir);
    let existing: Option<(String, String)> = {
        let mut stmt = conn.prepare("SELECT id, install_dir, custom_save_paths FROM games")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .filter_map(Result::ok);
        let found = rows
            .into_iter()
            .find(|(_, dir, _)| normalize_dir_key(dir) == target_key)
            .map(|(id, _, save_json)| (id, save_json));
        found
    };

    if let Some((existing_id, existing_save_json)) = existing {
        let ac = if crate::launcher::detect_anti_cheat(Path::new(trimmed_dir)) {
            1
        } else {
            0
        };
        conn.execute(
            "UPDATE games SET name = ?1, name_customized = 1, in_workspace = 1, hidden = 0, has_anti_cheat_cached = ?2 WHERE id = ?3",
            params![trimmed_name, ac, existing_id],
        )?;
        let existing_saves: Vec<String> =
            serde_json::from_str(&existing_save_json).unwrap_or_default();
        if existing_saves.is_empty() && !custom_save_paths.is_empty() {
            let custom_json = serde_json::to_string(&custom_save_paths)
                .map_err(|e| AppError::Other(e.to_string()))?;
            conn.execute(
                "UPDATE games SET custom_save_paths = ?1 WHERE id = ?2",
                params![custom_json, existing_id],
            )?;
        }
        seed_game_groups_from_games(conn)?;
        return get_game(conn, &existing_id);
    }

    let id = uuid::Uuid::new_v4().to_string();
    let sync_key = compute_game_sync_key("manual", None, trimmed_name, &id);
    let now = chrono::Utc::now().timestamp();
    let custom_json = serde_json::to_string(&custom_save_paths)
        .map_err(|e| AppError::Other(e.to_string()))?;
    let ac = if crate::launcher::detect_anti_cheat(Path::new(trimmed_dir)) {
        1
    } else {
        0
    };

    conn.execute(
        "INSERT INTO games (id, name, source, steam_app_id, sync_key, sync_patch_policy, install_dir, cover_path, ludusavi_title, custom_save_paths, in_workspace, has_anti_cheat_cached, created_at)
         VALUES (?1, ?2, 'manual', NULL, ?3, 'inherit', ?4, NULL, NULL, ?5, 1, ?6, ?7)",
        params![id, trimmed_name, sync_key, trimmed_dir, custom_json, ac, now],
    )?;

    get_game(conn, &id)
}

pub fn update_game_sync_patch_policy(
    conn: &Connection,
    game_id: &str,
    policy: &str,
) -> Result<Game, AppError> {
    let clean = match policy.trim().to_ascii_lowercase().as_str() {
        "inherit" => "inherit",
        "always" => "always",
        "never" => "never",
        other => {
            return Err(AppError::InvalidInput(format!("未知同步策略: {other}")));
        }
    };
    let changed = conn.execute(
        "UPDATE games SET sync_patch_policy = ?1 WHERE id = ?2",
        params![clean, game_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到游戏: {game_id}")));
    }
    get_game(conn, game_id)
}

pub fn rename_game(conn: &Connection, game_id: &str, new_name: &str) -> Result<Game, AppError> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("游戏名称不能为空".into()));
    }
    let changed = conn.execute(
        "UPDATE games SET name = ?1, name_customized = 1 WHERE id = ?2",
        params![trimmed, game_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("找不到该游戏: {game_id}")));
    }
    get_game(conn, game_id)
}

pub fn update_game_save_config(
    conn: &Connection,
    game_id: &str,
    custom_save_paths: Vec<String>,
) -> Result<Game, AppError> {
    let custom_json = serde_json::to_string(&custom_save_paths)
        .map_err(|e| AppError::Other(e.to_string()))?;

    let changed = conn.execute(
        "UPDATE games SET custom_save_paths = ?1 WHERE id = ?2",
        params![custom_json, game_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到游戏: {game_id}")));
    }
    get_game(conn, game_id)
}

pub fn update_game_ignored_save_paths(
    conn: &Connection,
    game_id: &str,
    ignored_save_paths: Vec<String>,
) -> Result<Game, AppError> {
    let ignored_json = serde_json::to_string(&ignored_save_paths)
        .map_err(|e| AppError::Other(e.to_string()))?;

    let changed = conn.execute(
        "UPDATE games SET ignored_save_paths = ?1 WHERE id = ?2",
        params![ignored_json, game_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到游戏: {game_id}")));
    }
    get_game(conn, game_id)
}

pub fn update_game_launch_config(
    conn: &Connection,
    game_id: &str,
    custom_launch_path: &str,
    custom_launch_args: &str,
) -> Result<Game, AppError> {
    let changed = conn.execute(
        "UPDATE games SET custom_launch_path = ?1, custom_launch_args = ?2 WHERE id = ?3",
        params![
            custom_launch_path.trim(),
            custom_launch_args.trim(),
            game_id
        ],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到游戏: {game_id}")));
    }
    get_game(conn, game_id)
}

pub fn set_game_keep_when_uninstalled(
    conn: &Connection,
    game_id: &str,
    keep: bool,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE games SET keep_when_uninstalled = ?1 WHERE id = ?2",
        params![if keep { 1 } else { 0 }, game_id],
    )?;
    Ok(())
}

fn norm_win_path_key(raw: &str) -> String {
    raw.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn rebase_path_under(old_root: &str, new_root: &str, candidate: &str) -> String {
    let old_key = norm_win_path_key(old_root);
    let cand_trimmed = candidate.trim();
    if old_key.is_empty() || cand_trimmed.is_empty() {
        return candidate.to_string();
    }
    let cand_norm = cand_trimmed.replace('/', "\\");
    let cand_key = cand_norm.trim_end_matches('\\').to_lowercase();
    let new_clean = new_root.trim().trim_end_matches(&['\\', '/'][..]);
    if cand_key == old_key {
        return new_clean.to_string();
    }
    let prefix = format!("{old_key}\\");
    if cand_key.starts_with(&prefix) {
        let suffix = &cand_norm[prefix.len()..];
        let sep = if new_clean.contains('/') && !new_clean.contains('\\') {
            '/'
        } else {
            '\\'
        };
        let suffix_clean = if sep == '/' {
            suffix.replace('\\', "/")
        } else {
            suffix.to_string()
        };
        return format!("{new_clean}{sep}{suffix_clean}");
    }
    candidate.to_string()
}

pub fn relocate_game_install_dir(
    conn: &Connection,
    game_id: &str,
    new_install_dir: &str,
) -> Result<Game, AppError> {
    let clean_dir = new_install_dir
        .trim()
        .trim_end_matches(&['\\', '/'][..])
        .to_string();
    if clean_dir.is_empty() || !Path::new(&clean_dir).is_dir() {
        return Err(AppError::InvalidInput("所选游戏目录不存在".into()));
    }
    let game = get_game(conn, game_id)?;
    let new_key = norm_win_path_key(&clean_dir);

    {
        let mut stmt = conn.prepare("SELECT id, install_dir FROM games WHERE id != ?1")?;
        let mut rows = stmt.query(params![game_id])?;
        while let Some(row) = rows.next()? {
            let other_dir: String = row.get(1)?;
            if norm_win_path_key(&other_dir) == new_key {
                return Err(AppError::InvalidInput("该目录已被其他游戏占用".into()));
            }
        }
    }

    let next_launch = if game.custom_launch_path.trim().is_empty() {
        String::new()
    } else {
        rebase_path_under(&game.install_dir, &clean_dir, &game.custom_launch_path)
    };
    let next_custom_saves: Vec<String> = game
        .custom_save_paths
        .iter()
        .map(|p| rebase_path_under(&game.install_dir, &clean_dir, p))
        .collect();
    let next_ignored_saves: Vec<String> = game
        .ignored_save_paths
        .iter()
        .map(|p| rebase_path_under(&game.install_dir, &clean_dir, p))
        .collect();

    let custom_json =
        serde_json::to_string(&next_custom_saves).map_err(|e| AppError::Other(e.to_string()))?;
    let ignored_json =
        serde_json::to_string(&next_ignored_saves).map_err(|e| AppError::Other(e.to_string()))?;

    conn.execute(
        "UPDATE games
         SET install_dir = ?1,
             custom_launch_path = ?2,
             custom_save_paths = ?3,
             ignored_save_paths = ?4,
             has_anti_cheat_cached = NULL,
             keep_when_uninstalled = 0,
             in_workspace = 1,
             hidden = 0
         WHERE id = ?5",
        params![clean_dir, next_launch, custom_json, ignored_json, game_id],
    )?;
    let _ = prune_empty_game_groups(conn);
    get_game(conn, game_id)
}

pub fn update_patch_category(
    conn: &Connection,
    patch_id: &str,
    category: &str,
) -> Result<Patch, AppError> {
    let clean = match category.trim().to_lowercase().as_str() {
        "patch" => "patch",
        "mod" => "mod",
        other => {
            return Err(AppError::InvalidInput(format!("未知分类: {other}")));
        }
    };
    let changed = conn.execute(
        "UPDATE patches SET category = ?1 WHERE id = ?2",
        params![clean, patch_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到补丁: {patch_id}")));
    }
    get_patch(conn, patch_id)
}

pub fn update_patch_metadata(
    conn: &Connection,
    patch_id: &str,
    name: &str,
    version: &str,
    notes: &str,
) -> Result<Patch, AppError> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err(AppError::InvalidInput("名称不能为空".into()));
    }
    let clean_version = version.trim();
    let clean_notes = notes.trim();
    let changed = conn.execute(
        "UPDATE patches SET name = ?1, version = ?2, notes = ?3 WHERE id = ?4",
        params![clean_name, clean_version, clean_notes, patch_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到补丁: {patch_id}")));
    }
    get_patch(conn, patch_id)
}

pub fn list_patches_for_game(conn: &Connection, game_id: &str) -> Result<Vec<Patch>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, game_id, name, version, notes, category, storage_dir, enabled, enable_order,
                file_count, total_bytes, created_at, enabled_at
         FROM patches
         WHERE game_id = ?1
         ORDER BY created_at DESC, id ASC",
    )?;
    let rows = stmt.query_map(params![game_id], |row| {
        Ok(Patch {
            id: row.get(0)?,
            game_id: row.get(1)?,
            name: row.get(2)?,
            version: row.get(3)?,
            notes: row.get(4)?,
            category: row.get(5)?,
            storage_dir: row.get(6)?,
            enabled: row.get::<_, i64>(7)? != 0,
            enable_order: row.get(8)?,
            file_count: row.get(9)?,
            total_bytes: row.get(10)?,
            created_at: row.get(11)?,
            enabled_at: row.get(12)?,
        })
    })?;
    let mut patches = Vec::new();
    for r in rows {
        patches.push(r?);
    }
    Ok(patches)
}

pub fn get_patch(conn: &Connection, patch_id: &str) -> Result<Patch, AppError> {
    conn.query_row(
        "SELECT id, game_id, name, version, notes, category, storage_dir, enabled, enable_order,
                file_count, total_bytes, created_at, enabled_at
         FROM patches WHERE id = ?1",
        params![patch_id],
        |row| {
            Ok(Patch {
                id: row.get(0)?,
                game_id: row.get(1)?,
                name: row.get(2)?,
                version: row.get(3)?,
                notes: row.get(4)?,
                category: row.get(5)?,
                storage_dir: row.get(6)?,
                enabled: row.get::<_, i64>(7)? != 0,
                enable_order: row.get(8)?,
                file_count: row.get(9)?,
                total_bytes: row.get(10)?,
                created_at: row.get(11)?,
                enabled_at: row.get(12)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| AppError::NotFound(format!("未找到补丁: {patch_id}")))
}

pub fn list_patch_files(conn: &Connection, patch_id: &str) -> Result<Vec<PatchFile>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, patch_id, rel_path, sha256, size_bytes
         FROM patch_files WHERE patch_id = ?1 ORDER BY rel_path ASC",
    )?;
    let rows = stmt.query_map(params![patch_id], |row| {
        Ok(PatchFile {
            id: row.get(0)?,
            patch_id: row.get(1)?,
            rel_path: row.get(2)?,
            sha256: row.get(3)?,
            size_bytes: row.get(4)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn list_save_snapshots_for_game(
    conn: &Connection,
    game_id: &str,
) -> Result<Vec<SaveSnapshot>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.game_id, g.name, s.engine, s.label, s.backup_path, s.file_count, s.total_bytes, s.created_at
         FROM save_snapshots s
         JOIN games g ON g.id = s.game_id
         WHERE s.game_id = ?1
         ORDER BY s.created_at DESC, s.rowid DESC",
    )?;
    let rows = stmt.query_map(params![game_id], |row| {
        Ok(SaveSnapshot {
            id: row.get(0)?,
            game_id: row.get(1)?,
            game_name: Some(row.get(2)?),
            engine: row.get(3)?,
            label: row.get(4)?,
            backup_path: row.get(5)?,
            file_count: row.get(6)?,
            total_bytes: row.get(7)?,
            created_at: row.get(8)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn list_all_save_snapshots(conn: &Connection) -> Result<Vec<SaveSnapshot>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.game_id, g.name, s.engine, s.label, s.backup_path, s.file_count, s.total_bytes, s.created_at
         FROM save_snapshots s
         JOIN games g ON g.id = s.game_id
         ORDER BY s.created_at DESC, s.rowid DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(SaveSnapshot {
            id: row.get(0)?,
            game_id: row.get(1)?,
            game_name: Some(row.get(2)?),
            engine: row.get(3)?,
            label: row.get(4)?,
            backup_path: row.get(5)?,
            file_count: row.get(6)?,
            total_bytes: row.get(7)?,
            created_at: row.get(8)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn update_save_snapshot_label(
    conn: &Connection,
    snapshot_id: &str,
    label: &str,
) -> Result<SaveSnapshot, AppError> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("快照名称不能为空".into()));
    }
    let changed = conn.execute(
        "UPDATE save_snapshots SET label = ?1 WHERE id = ?2",
        params![trimmed, snapshot_id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("未找到存档快照: {snapshot_id}")));
    }
    conn.query_row(
        "SELECT s.id, s.game_id, g.name, s.engine, s.label, s.backup_path, s.file_count, s.total_bytes, s.created_at
         FROM save_snapshots s
         JOIN games g ON g.id = s.game_id
         WHERE s.id = ?1",
        params![snapshot_id],
        |row| {
            Ok(SaveSnapshot {
                id: row.get(0)?,
                game_id: row.get(1)?,
                game_name: Some(row.get(2)?),
                engine: row.get(3)?,
                label: row.get(4)?,
                backup_path: row.get(5)?,
                file_count: row.get(6)?,
                total_bytes: row.get(7)?,
                created_at: row.get(8)?,
            })
        },
    )
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn readding_same_install_dir_revives_game_and_preserves_cover_and_snapshots() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let game_dir = tmp.path().join("SummerGame");
        let covers_dir = tmp.path().join("covers");
        let save_dir = tmp.path().join("saves");
        let cover_img = tmp.path().join("cover.png");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(&save_dir).unwrap();
        std::fs::write(&cover_img, b"PNG").unwrap();
        std::fs::write(save_dir.join("slot1.dat"), b"SAVE").unwrap();

        let conn = init_db(&db_path).unwrap();
        let created =
            insert_manual_game(&conn, "夏色四叶草", &game_dir.to_string_lossy(), vec![]).unwrap();
        update_game_cover(
            &conn,
            &covers_dir,
            &created.id,
            Some(&cover_img.to_string_lossy()),
        )
        .unwrap();
        crate::custom_save::create_custom_snapshot(
            &conn,
            &save_dir,
            &created.id,
            "全CG",
            Some(vec![save_dir.to_string_lossy().into_owned()]),
        )
        .unwrap();

        let removed = set_game_workspace(&conn, &created.id, false).unwrap();
        assert!(!removed.in_workspace);

        let dir_with_slash = format!("{}\\", game_dir.to_string_lossy());
        let revived = insert_manual_game(&conn, "夏色四叶草", &dir_with_slash, vec![]).unwrap();
        assert_eq!(revived.id, created.id);
        assert!(revived.in_workspace);
        assert!(revived.cover_path.is_some());
        assert_eq!(revived.snapshot_count, 1);
    }

    #[test]
    fn init_db_merges_duplicate_install_dir_rows_and_preserves_data() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let game_dir = tmp.path().join("SummerGame");
        let covers_dir = tmp.path().join("covers");
        let save_dir = tmp.path().join("saves");
        let cover_img = tmp.path().join("cover.png");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(&save_dir).unwrap();
        std::fs::write(&cover_img, b"PNG").unwrap();
        std::fs::write(save_dir.join("slot1.dat"), b"SAVE").unwrap();

        {
            let conn = init_db(&db_path).unwrap();
            let old_game =
                insert_manual_game(&conn, "夏色四叶草", &game_dir.to_string_lossy(), vec![])
                    .unwrap();
            update_game_cover(
                &conn,
                &covers_dir,
                &old_game.id,
                Some(&cover_img.to_string_lossy()),
            )
            .unwrap();
            crate::custom_save::create_custom_snapshot(
                &conn,
                &save_dir,
                &old_game.id,
                "全CG",
                Some(vec![save_dir.to_string_lossy().into_owned()]),
            )
            .unwrap();
            set_game_workspace(&conn, &old_game.id, false).unwrap();

            // Simulate historical duplicate insert at same path
            conn.execute(
                "INSERT INTO games (id, name, source, steam_app_id, install_dir, cover_path, ludusavi_title, custom_save_paths, in_workspace, created_at)
                 VALUES ('dup-new', '夏色四叶草', 'manual', NULL, ?1, NULL, NULL, '[]', 1, 9999999999)",
                params![game_dir.to_string_lossy().as_ref()],
            )
            .unwrap();
        }

        let conn = init_db(&db_path).unwrap();
        let games = list_games(&conn).unwrap();
        assert_eq!(games.len(), 1);
        assert!(games[0].in_workspace);
        assert!(games[0].cover_path.is_some());
        assert_eq!(games[0].snapshot_count, 1);
    }

    #[test]
    fn game_groups_crud_alphabetical_cascade_rename_safe_delete_and_legacy_seed() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let dir_a = tmp.path().join("GameA");
        let dir_b = tmp.path().join("GameB");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        {
            let conn = init_db(&db_path).unwrap();
            let g1 = insert_manual_game(&conn, "GameA", &dir_a.to_string_lossy(), vec![]).unwrap();
            let _g2 = insert_manual_game(&conn, "GameB", &dir_b.to_string_lossy(), vec![]).unwrap();
            // Simulate legacy string group written directly without game_groups row
            conn.execute(
                "UPDATE games SET group_name = 'Galgame' WHERE id = ?1",
                params![g1.id],
            )
            .unwrap();
        }

        // Re-opening DB seeds game_groups from existing games.group_name idempotently
        let conn = init_db(&db_path).unwrap();
        let initial_groups = list_game_groups(&conn).unwrap();
        assert_eq!(initial_groups.len(), 1);
        assert_eq!(initial_groups[0].name, "Galgame");

        // Duplicate create (case-insensitive) must fail
        assert!(create_game_group(&conn, "galgame").is_err());

        let souls = create_game_group(&conn, "Action").unwrap();
        let ordered = list_game_groups(&conn).unwrap();
        assert_eq!(ordered.len(), 2);
        assert_eq!(ordered[0].id, souls.id);
        assert_eq!(ordered[1].id, initial_groups[0].id);

        // Cascade rename updates games.group_name
        let renamed = rename_game_group(&conn, &initial_groups[0].id, "视觉小说").unwrap();
        assert_eq!(renamed.name, "视觉小说");
        let games = list_games(&conn).unwrap();
        let game_a = games.iter().find(|g| g.name == "GameA").unwrap();
        assert_eq!(game_a.group_name, "视觉小说");

        // Safe delete unassigns games instead of deleting them
        delete_game_group(&conn, &renamed.id).unwrap();
        assert_eq!(list_game_groups(&conn).unwrap().len(), 1);
        let game_a_after = get_game(&conn, &game_a.id).unwrap();
        assert_eq!(game_a_after.group_name, "");
    }

    #[test]
    fn empty_game_groups_auto_prune_and_revive_behavior() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let dir_a = tmp.path().join("GameA");
        let dir_b = tmp.path().join("GameB");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        let game_a_id: String;
        {
            let conn = init_db(&db_path).unwrap();
            let game_a =
                insert_manual_game(&conn, "GameA", &dir_a.to_string_lossy(), vec![]).unwrap();
            let game_b =
                insert_manual_game(&conn, "GameB", &dir_b.to_string_lossy(), vec![]).unwrap();
            game_a_id = game_a.id.clone();

            set_game_group(&conn, &game_a.id, "Galgame").unwrap();
            set_game_group(&conn, &game_b.id, "RPG").unwrap();
            assert_eq!(list_game_groups(&conn).unwrap().len(), 2);

            // 1. Moving sole game out with prune_empty = true immediately removes empty group
            set_game_group_with_prune(&conn, &game_a.id, "RPG", true).unwrap();
            let groups = list_game_groups(&conn).unwrap();
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].name, "RPG");

            // 2. Deferring prune keeps empty group alive until prune_empty_game_groups is called
            set_game_group_with_prune(&conn, &game_a.id, "Indie", false).unwrap();
            set_game_group_with_prune(&conn, &game_a.id, "", false).unwrap();
            assert!(list_game_groups(&conn)
                .unwrap()
                .iter()
                .any(|g| g.name == "Indie"));
            let removed = prune_empty_game_groups(&conn).unwrap();
            assert_eq!(removed, 1);
            assert!(!list_game_groups(&conn)
                .unwrap()
                .iter()
                .any(|g| g.name == "Indie"));

            // 3. Workspace removal & hide auto-prune, and re-add & unhide restore group
            set_game_group(&conn, &game_a.id, "Galgame").unwrap();
            assert_eq!(list_game_groups(&conn).unwrap().len(), 2);

            set_game_workspace(&conn, &game_a.id, false).unwrap();
            assert_eq!(list_game_groups(&conn).unwrap().len(), 1);

            set_game_workspace(&conn, &game_a.id, true).unwrap();
            assert_eq!(list_game_groups(&conn).unwrap().len(), 2);

            toggle_game_hidden(&conn, &game_a.id, true).unwrap();
            assert_eq!(list_game_groups(&conn).unwrap().len(), 1);

            toggle_game_hidden(&conn, &game_a.id, false).unwrap();
            assert_eq!(list_game_groups(&conn).unwrap().len(), 2);

            // Create an empty group before re-opening DB
            create_game_group(&conn, "StaleEmpty").unwrap();
            assert_eq!(list_game_groups(&conn).unwrap().len(), 3);
        }

        // 4. Re-opening DB cleans stale empty groups
        let conn = init_db(&db_path).unwrap();
        let groups_reopened = list_game_groups(&conn).unwrap();
        assert_eq!(groups_reopened.len(), 2);
        assert!(!groups_reopened.iter().any(|g| g.name == "StaleEmpty"));
        assert_eq!(get_game(&conn, &game_a_id).unwrap().group_name, "Galgame");
    }

    #[test]
    fn rename_game_persists_custom_name_and_rejects_blank() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let game_dir = tmp.path().join("LongTitle");
        std::fs::create_dir_all(&game_dir).unwrap();
        let conn = init_db(&db_path).unwrap();
        let game = insert_manual_game(
            &conn,
            "Original Long Title",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        let err = rename_game(&conn, &game.id, "   ").unwrap_err();
        assert!(matches!(err, AppError::InvalidInput(_)));

        let err_missing = rename_game(&conn, "nonexistent", "Valid").unwrap_err();
        assert!(matches!(err_missing, AppError::NotFound(_)));

        let renamed = rename_game(&conn, &game.id, "  自定义中文名  ").unwrap();
        assert_eq!(renamed.name, "自定义中文名");
        assert_eq!(get_game(&conn, &game.id).unwrap().name, "自定义中文名");
    }

    #[test]
    fn update_save_snapshot_label_updates_and_rejects_blank() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let game_dir = tmp.path().join("SaveGame");
        std::fs::create_dir_all(&game_dir).unwrap();
        let conn = init_db(&db_path).unwrap();
        let game =
            insert_manual_game(&conn, "SaveGame", &game_dir.to_string_lossy(), vec![]).unwrap();

        conn.execute(
            "INSERT INTO save_snapshots (id, game_id, engine, label, backup_path, file_count, total_bytes, created_at)
             VALUES ('snap-1', ?1, 'custom', '手动快照', 'C:\\tmp\\snap.zip', 2, 1024, 1700000000)",
            params![game.id],
        )
        .unwrap();

        let err_blank = update_save_snapshot_label(&conn, "snap-1", "   ").unwrap_err();
        assert!(matches!(err_blank, AppError::InvalidInput(_)));

        let err_missing = update_save_snapshot_label(&conn, "nope", "新名称").unwrap_err();
        assert!(matches!(err_missing, AppError::NotFound(_)));

        let updated = update_save_snapshot_label(&conn, "snap-1", "  全CG前备份  ").unwrap();
        assert_eq!(updated.label, "全CG前备份");
        assert_eq!(updated.game_name.as_deref(), Some("SaveGame"));
    }

    #[test]
    fn prune_empty_uninstalled_games_removes_only_empty_missing_games_and_prunes_empty_groups() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let installed_dir = tmp.path().join("GameInstalled");
        let missing_dir = tmp.path().join("GameDeletedEmpty");
        let steam_root = tmp.path().join("Steam");
        let steam_empty_dir = steam_root.join("steamapps/common/SteamEmpty");
        let steam_saved_dir = steam_root.join("steamapps/common/SteamWithSnap");
        std::fs::create_dir_all(&installed_dir).unwrap();
        std::fs::create_dir_all(&missing_dir).unwrap();
        std::fs::create_dir_all(&steam_empty_dir).unwrap();
        std::fs::create_dir_all(&steam_saved_dir).unwrap();

        let conn = init_db(&db_path).unwrap();
        let g_installed =
            insert_manual_game(&conn, "GameInstalled", &installed_dir.to_string_lossy(), vec![])
                .unwrap();
        let g_deleted_empty =
            insert_manual_game(&conn, "GameDeletedEmpty", &missing_dir.to_string_lossy(), vec![])
                .unwrap();
        set_game_group(&conn, &g_deleted_empty.id, "SoloGroup").unwrap();

        conn.execute(
            "INSERT INTO games (id, name, source, steam_app_id, install_dir, cover_path, ludusavi_title, custom_save_paths, in_workspace, created_at)
             VALUES ('steam-empty', 'SteamEmpty', 'steam', '9001', ?1, NULL, NULL, '[]', 1, 100)",
            params![steam_empty_dir.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO games (id, name, source, steam_app_id, install_dir, cover_path, ludusavi_title, custom_save_paths, in_workspace, created_at)
             VALUES ('steam-snap', 'SteamWithSnap', 'steam', '9002', ?1, NULL, NULL, '[]', 1, 100)",
            params![steam_saved_dir.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO save_snapshots (id, game_id, engine, label, backup_path, file_count, total_bytes, created_at)
             VALUES ('snap-keep', 'steam-snap', 'custom', '保留档', 'C:\\tmp\\keep.zip', 1, 64, 1700000000)",
            [],
        )
        .unwrap();

        // Simulate uninstalling/removing folders without running Steam scan:
        // - missing_dir removed from disk
        // - SteamEmpty and SteamWithSnap have no appmanifest_*.acf (even with leftover folder)
        std::fs::remove_dir_all(&missing_dir).unwrap();

        let pruned = prune_empty_uninstalled_games(&conn).unwrap();
        assert_eq!(pruned.len(), 2);
        assert!(pruned.contains(&g_deleted_empty.id));
        assert!(pruned.contains(&"steam-empty".to_string()));

        assert!(get_game(&conn, &g_installed.id).is_ok());
        assert!(get_game(&conn, &g_deleted_empty.id).is_err());
        assert!(get_game(&conn, "steam-empty").is_err());
        assert!(get_game(&conn, "steam-snap").is_ok());
        assert!(list_game_groups(&conn).unwrap().is_empty());
    }

    #[test]
    fn relocate_game_install_dir_rebases_paths_and_keep_when_uninstalled_prevents_pruning() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let old_dir = tmp.path().join("DriveD").join("SummerClover");
        let new_dir = tmp.path().join("DriveE").join("Games").join("SummerClover");
        let external_save = tmp.path().join("AppData").join("SummerClover");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        std::fs::create_dir_all(&external_save).unwrap();

        let conn = init_db(&db_path).unwrap();
        let internal_save = old_dir.join("www").join("save").to_string_lossy().into_owned();
        let external_save_str = external_save.to_string_lossy().into_owned();
        let game = insert_manual_game(
            &conn,
            "夏色四叶草",
            &old_dir.to_string_lossy(),
            vec![internal_save, external_save_str.clone()],
        )
        .unwrap();
        let launch_in_old = old_dir.join("Game.exe").to_string_lossy().into_owned();
        update_game_launch_config(&conn, &game.id, &launch_in_old, "--fullscreen").unwrap();
        set_game_keep_when_uninstalled(&conn, &game.id, true).unwrap();

        // Simulate moving folder from old_dir to new_dir
        std::fs::remove_dir_all(&old_dir).unwrap();

        // Because keep_when_uninstalled = 1, empty uninstalled game is preserved
        let pruned = prune_empty_uninstalled_games(&conn).unwrap();
        assert!(pruned.is_empty());
        let missing = get_game(&conn, &game.id).unwrap();
        assert!(!missing.dir_exists);

        // Relocate to new_dir: re-validates dir_exists, rebases internal paths, preserves external paths
        let relocated =
            relocate_game_install_dir(&conn, &game.id, &new_dir.to_string_lossy()).unwrap();
        assert!(relocated.dir_exists);
        assert_eq!(relocated.install_dir, new_dir.to_string_lossy().as_ref());
        assert_eq!(
            relocated.custom_launch_path,
            new_dir.join("Game.exe").to_string_lossy().as_ref()
        );
        assert_eq!(
            relocated.custom_save_paths,
            vec![
                new_dir.join("www").join("save").to_string_lossy().into_owned(),
                external_save_str,
            ]
        );
    }
}
