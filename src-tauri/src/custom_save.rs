use crate::db;
use crate::error::AppError;
use crate::models::{
    CustomSaveSuggestion, Game, ImportSaveSnapshotInput, ImportSaveSnapshotResult, LiveSaveFile,
    LiveSaveRoot, LiveSaveScanResult, RestoreResult, SaveSnapshot,
};
use crate::patch_engine::{normalize_rel_path, sha256_file};
use crate::sl2_patcher;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortableSaveRoot {
    pub index: usize,
    pub anchor: String,
    pub rel_path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotRootManifest {
    index: usize,
    original_path: String,
    is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotFileManifest {
    archive_path: String,
    original_path: String,
    sha256: String,
    size_bytes: u64,
    #[serde(default)]
    root_index: Option<usize>,
    #[serde(default)]
    rel_in_root: Option<String>,
}

fn default_clean_extra_files() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotManifest {
    version: u32,
    game_id: String,
    label: String,
    created_at: i64,
    #[serde(default = "default_clean_extra_files")]
    clean_extra_files: bool,
    roots: Vec<SnapshotRootManifest>,
    #[serde(default)]
    portable_roots: Vec<PortableSaveRoot>,
    files: Vec<SnapshotFileManifest>,
}

#[derive(Debug, Clone, Default)]
pub struct PortableEnv {
    pub game_install_dir: Option<PathBuf>,
    pub steam_root: Option<PathBuf>,
    pub steam_app_id: Option<String>,
    pub roaming_dir: Option<PathBuf>,
    pub local_dir: Option<PathBuf>,
    pub profile_dir: Option<PathBuf>,
}

impl PortableEnv {
    pub fn from_system_for_game(game: Option<&Game>, steam_path_override: Option<&str>) -> Self {
        let override_opt = steam_path_override
            .map(str::trim)
            .filter(|s| !s.is_empty());
        Self {
            game_install_dir: game.map(|g| PathBuf::from(&g.install_dir)),
            steam_root: crate::steam::detect_steam_path(override_opt),
            steam_app_id: game.and_then(|g| g.steam_app_id.clone()),
            roaming_dir: std::env::var("APPDATA").ok().map(PathBuf::from),
            local_dir: std::env::var("LOCALAPPDATA").ok().map(PathBuf::from),
            profile_dir: std::env::var("USERPROFILE").ok().map(PathBuf::from),
        }
    }

    pub fn for_conn_game(conn: &Connection, game_id: &str) -> Self {
        let game = db::get_game(conn, game_id).ok();
        let steam_override = db::get_settings(conn)
            .ok()
            .map(|s| s.steam_path_override)
            .unwrap_or_default();
        Self::from_system_for_game(game.as_ref(), Some(&steam_override))
    }
}

fn strip_prefix_segs(path: &Path, base: &Path) -> Option<Vec<String>> {
    let p_raw = path.to_string_lossy();
    let b_raw = base.to_string_lossy();
    let p_clean = p_raw.strip_prefix(r"\\?\").unwrap_or(&p_raw);
    let b_clean = b_raw.strip_prefix(r"\\?\").unwrap_or(&b_raw);

    let p_segs: Vec<&str> = p_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let b_segs: Vec<&str> = b_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if b_segs.is_empty() || p_segs.len() < b_segs.len() {
        return None;
    }
    if !b_segs
        .iter()
        .zip(p_segs.iter())
        .all(|(b, p)| b.to_lowercase() == p.to_lowercase())
    {
        return None;
    }
    Some(p_segs[b_segs.len()..].iter().map(|s| (*s).to_string()).collect())
}

fn join_rel_tokens_portable(segs: Vec<String>, replace_uid: bool) -> String {
    segs.into_iter()
        .map(|s| {
            if replace_uid && is_save_user_id_dirname(&s) {
                "<STEAM_ID64>".to_string()
            } else {
                s
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub fn encode_portable_root(
    index: usize,
    original_path: &Path,
    is_dir: bool,
    env: &PortableEnv,
) -> PortableSaveRoot {
    if let Some(install) = env.game_install_dir.as_deref() {
        if let Some(segs) = strip_prefix_segs(original_path, install) {
            return PortableSaveRoot {
                index,
                anchor: "game_dir".into(),
                rel_path: join_rel_tokens_portable(segs, true),
                is_dir,
            };
        }
    }

    if let Some(steam) = env.steam_root.as_deref() {
        if let Some(segs) = strip_prefix_segs(original_path, &steam.join("userdata")) {
            if let Some(first) = segs.first() {
                if is_save_user_id_dirname(first) {
                    let rest = segs.into_iter().skip(1).collect::<Vec<_>>().join("/");
                    return PortableSaveRoot {
                        index,
                        anchor: "steam_userdata".into(),
                        rel_path: rest,
                        is_dir,
                    };
                }
            }
        }
    }

    if let Some(roaming) = env.roaming_dir.as_deref() {
        if let Some(segs) = strip_prefix_segs(original_path, roaming) {
            return PortableSaveRoot {
                index,
                anchor: "appdata_roaming".into(),
                rel_path: join_rel_tokens_portable(segs, true),
                is_dir,
            };
        }
    }

    if let Some(profile) = env.profile_dir.as_deref() {
        let locallow = profile.join("AppData").join("LocalLow");
        if let Some(segs) = strip_prefix_segs(original_path, &locallow) {
            return PortableSaveRoot {
                index,
                anchor: "appdata_locallow".into(),
                rel_path: join_rel_tokens_portable(segs, true),
                is_dir,
            };
        }
    }

    if let Some(local) = env.local_dir.as_deref() {
        if let Some(segs) = strip_prefix_segs(original_path, local) {
            return PortableSaveRoot {
                index,
                anchor: "appdata_local".into(),
                rel_path: join_rel_tokens_portable(segs, true),
                is_dir,
            };
        }
    }

    if let Some(profile) = env.profile_dir.as_deref() {
        if let Some(segs) = strip_prefix_segs(original_path, &profile.join("Documents")) {
            return PortableSaveRoot {
                index,
                anchor: "documents".into(),
                rel_path: join_rel_tokens_portable(segs, true),
                is_dir,
            };
        }
        if let Some(segs) = strip_prefix_segs(original_path, &profile.join("Saved Games")) {
            return PortableSaveRoot {
                index,
                anchor: "saved_games".into(),
                rel_path: join_rel_tokens_portable(segs, true),
                is_dir,
            };
        }
    }

    PortableSaveRoot {
        index,
        anchor: "absolute".into(),
        rel_path: original_path.to_string_lossy().into_owned(),
        is_dir,
    }
}

fn find_active_userdata_uid_dir(steam_root: &Path, steam_app_id: Option<&str>) -> Option<PathBuf> {
    let userdata = steam_root.join("userdata");
    let entries = std::fs::read_dir(&userdata).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() && is_save_user_id_dirname(&name) {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    candidates.sort();
    if let Some(app_id) = steam_app_id {
        if let Some(matched) = candidates.iter().find(|p| p.join(app_id).is_dir()) {
            return Some(matched.clone());
        }
    }
    candidates.into_iter().next()
}

fn detect_local_steam_id64_fallback(steam_root: Option<&Path>, steam_app_id: Option<&str>) -> Option<String> {
    let steam = steam_root?;
    let userdata_dir = find_active_userdata_uid_dir(steam, steam_app_id)?;
    let leaf = userdata_dir.file_name()?.to_str()?.trim();
    if !leaf.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if let Ok(uid32) = leaf.parse::<u64>() {
        if let Some(uid64) = uid32.checked_add(76_561_197_960_265_728) {
            if uid64 >= sl2_patcher::STEAM_ID64_MIN && uid64 <= sl2_patcher::STEAM_ID64_MAX {
                return Some(uid64.to_string());
            }
        }
        if uid32 >= sl2_patcher::STEAM_ID64_MIN && uid32 <= sl2_patcher::STEAM_ID64_MAX {
            return Some(uid32.to_string());
        }
    }
    None
}

pub fn resolve_portable_root(pr: &PortableSaveRoot, env: &PortableEnv) -> Option<PathBuf> {
    if pr.anchor == "absolute" {
        return Some(PathBuf::from(&pr.rel_path));
    }

    let mut cur = match pr.anchor.as_str() {
        "game_dir" => env.game_install_dir.clone()?,
        "appdata_roaming" => env.roaming_dir.clone()?,
        "appdata_locallow" => env.profile_dir.as_ref()?.join("AppData").join("LocalLow"),
        "appdata_local" => env.local_dir.clone()?,
        "documents" => env.profile_dir.as_ref()?.join("Documents"),
        "saved_games" => env.profile_dir.as_ref()?.join("Saved Games"),
        "steam_userdata" => {
            let steam = env.steam_root.as_deref()?;
            find_active_userdata_uid_dir(steam, env.steam_app_id.as_deref())?
        }
        _ => return None,
    };

    for seg in pr.rel_path.split('/').filter(|s| !s.is_empty()) {
        if seg == "." || seg == ".." || seg.contains(':') {
            return None;
        }
        if seg == "<STEAM_ID64>" {
            let chosen = detect_single_numeric_save_subdir(&cur)
                .or_else(|| {
                    std::fs::read_dir(&cur).ok().and_then(|rd| {
                        rd.filter_map(Result::ok).find_map(|e| {
                            let p = e.path();
                            let name = e.file_name().to_string_lossy().into_owned();
                            if p.is_dir() && is_save_user_id_dirname(&name) {
                                Some(name)
                            } else {
                                None
                            }
                        })
                    })
                })
                .or_else(|| sl2_patcher::resolve_target_steam_id64(&cur).map(|u| u.to_string()))
                .or_else(|| {
                    detect_local_steam_id64_fallback(
                        env.steam_root.as_deref(),
                        env.steam_app_id.as_deref(),
                    )
                })?;
            cur.push(chosen);
        } else {
            cur.push(seg);
        }
    }
    Some(cur)
}

fn is_preserved_config_file(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "settings.json"
            | "graphicsconfig.xml"
            | "steam_autocloud.vdf"
            | "simplesekirosavegamehelper.xml"
    )
}

fn is_always_noise_save_file(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "steam_autocloud.vdf"
            | ".ds_store"
            | "thumbs.db"
            | "desktop.ini"
            | "player.log"
            | "player-prev.log"
            | "output_log.txt"
    ) || name_lower.ends_with(".log")
        || name_lower.ends_with(".tmp")
        || name_lower.ends_with(".temp")
        || name_lower.ends_with(".lock")
        || name_lower.ends_with(".active")
        || name_lower.ends_with(".necronch")
        || name_lower.ends_with(".necroplay")
        || name_lower.ends_with(".dmp")
        || name_lower.ends_with(".mdmp")
}

fn is_redundant_backup_file(path: &Path, name_lower: &str) -> bool {
    if name_lower.ends_with("_unmodified.bak") {
        return true;
    }
    for suffix in [".bak", ".backup"] {
        if name_lower.ends_with(suffix) {
            if let (Some(parent), Some(fname)) =
                (path.parent(), path.file_name().and_then(|s| s.to_str()))
            {
                if fname.len() > suffix.len() {
                    let primary_name = &fname[..fname.len() - suffix.len()];
                    if parent.join(primary_name).is_file() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn is_secondary_save_file(path: &Path) -> bool {
    let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = fname.to_ascii_lowercase();
    is_always_noise_save_file(&lower)
        || is_preserved_config_file(&lower)
        || is_redundant_backup_file(path, &lower)
}

fn is_excluded_save_dir(name_lower: &str) -> bool {
    matches!(
        name_lower,
        ".git"
            | "node_modules"
            | "_pre_restore"
            | "__macosx"
            | "unity"
            | "cache"
            | "crashes"
            | "il2cpp"
            | "shader_cache"
            | "sentry"
            | "sentrynative"
            | "crashpad"
            | "logs"
            | "temp"
            | "replays"
            | "replay"
            | "overlays"
            | "overlay"
            | "screenshots"
            | "screenshot"
            | "downloadedmods"
            | "shadercache"
            | "dxvk_cache"
            | "crashdumps"
            | "dumps"
    )
}

fn collect_filtered_dir_files_with_meta(
    root: &Path,
    max_depth: Option<usize>,
) -> Vec<(PathBuf, Option<std::fs::Metadata>)> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut primary = Vec::new();
    let mut fallback = Vec::new();
    let walker = match max_depth {
        Some(depth) => WalkDir::new(root).max_depth(depth),
        None => WalkDir::new(root),
    };
    for entry in walker
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
            !is_excluded_save_dir(&lower)
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if is_always_noise_save_file(&lower) {
            continue;
        }
        let meta = entry.metadata().ok();
        if is_secondary_save_file(path) {
            fallback.push((path.to_path_buf(), meta));
        } else {
            primary.push((path.to_path_buf(), meta));
        }
    }
    if primary.is_empty() {
        fallback
    } else {
        primary
    }
}

fn collect_filtered_dir_files(root: &Path, max_depth: Option<usize>) -> Vec<PathBuf> {
    collect_filtered_dir_files_with_meta(root, max_depth)
        .into_iter()
        .map(|(p, _)| p)
        .collect()
}

const MAX_PRE_RESTORE_SAFETY_BACKUPS: usize = 3;

fn is_ignored_live_file(source: &str, name_lower: &str) -> bool {
    if source == "custom" {
        return false;
    }
    is_always_noise_save_file(name_lower)
}

fn is_ignored_live_dir(source: &str, name_lower: &str) -> bool {
    if matches!(name_lower, ".git" | "node_modules" | "_pre_restore") {
        return true;
    }
    if source == "custom" {
        return false;
    }
    is_excluded_save_dir(name_lower)
}

fn norm_path_key(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(|c| c == '\\' || c == '/')
        .to_lowercase()
}

fn is_ignored_install_scan_dir(name_lower: &str) -> bool {
    is_excluded_save_dir(name_lower)
        || name_lower.ends_with("_donotship")
        || matches!(
            name_lower,
            "il2cpp_data"
                | "managed"
                | "resources"
                | "streamingassets"
                | "plugins"
                | "monobleedingedge"
                | "gi"
                | "_commonredist"
                | "redist"
                | "directx"
                | "vcredist"
                | "engine"
                | "movies"
                | "movie"
                | "videos"
                | "video"
                | "audio"
                | "sound"
                | "sounds"
                | "music"
                | "bgm"
                | "se"
                | "voice"
                | "voices"
                | "textures"
                | "texture"
                | "models"
                | "meshes"
                | "shaders"
                | "fonts"
                | "locales"
                | "localization"
                | "paks"
                | "pak"
                | "dlc"
                | "art"
                | "img"
                | "images"
                | "pictures"
                | "sprites"
                | "maps"
                | "tilesets"
                | "bepinex"
                | "melonloader"
        )
}

fn discover_install_dir_save_candidates(install_dir: &Path) -> Vec<(PathBuf, String)> {
    if !install_dir.is_dir() {
        return Vec::new();
    }

    let mut seen = HashSet::new();
    let mut results = Vec::new();

    let mut push_candidate = |candidate: PathBuf, label: String| {
        if !candidate.is_dir() {
            return;
        }
        let resolved = resolve_system_target_dir(&candidate);
        let key = norm_path_key(&resolved);
        if seen.insert(key) {
            results.push((resolved, label));
        }
    };

    // 1. Top-level common save folders inside the install directory
    let extra_candidates = [
        ("savedata", "游戏目录 savedata"),
        ("save", "游戏目录 save"),
        ("saves", "游戏目录 saves"),
        ("SaveData", "游戏目录 SaveData"),
        ("SaveGames", "游戏目录 SaveGames"),
        ("Saved", "游戏目录 Saved"),
        ("UserData", "游戏目录 UserData"),
        ("userdata", "游戏目录 userdata"),
        ("data/save", "游戏目录 data/save"),
        ("data/savedata", "游戏目录 data/savedata"),
        ("data/saves", "游戏目录 data/saves"),
        ("www/save", "游戏目录 www/save"),
        ("game/saves", "游戏目录 game/saves"),
    ];
    for (rel, label) in extra_candidates {
        push_candidate(install_dir.join(rel), label.to_string());
    }

    // 2. Unity *_Data/<save_subdir> (e.g. Dojo NTR_Data/game_data, MassageShop_Data/game_data)
    if let Ok(entries) = std::fs::read_dir(install_dir) {
        let mut data_dirs: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !path.is_dir() {
                    return None;
                }
                let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if lower.ends_with("_data") {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();
        data_dirs.sort();
        for data_dir in data_dirs {
            let data_name = data_dir
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            for sub in [
                "game_data",
                "save",
                "saves",
                "savedata",
                "SaveData",
                "UserData",
                "userdata",
            ] {
                push_candidate(data_dir.join(sub), format!("游戏目录 {data_name}/{sub}"));
            }
        }
    }

    // 3. Universal Steam Cloud save-folder beacon (steam_autocloud.vdf) in subdirectories
    for entry in WalkDir::new(install_dir)
        .max_depth(4)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
            !is_ignored_install_scan_dir(&lower)
        })
        .filter_map(Result::ok)
    {
        if entry.depth() < 2 || !entry.file_type().is_file() {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if lower != "steam_autocloud.vdf" {
            continue;
        }
        let Some(parent) = entry.path().parent() else {
            continue;
        };
        let rel = parent
            .strip_prefix(install_dir)
            .ok()
            .and_then(|p| p.to_str())
            .map(|s| s.replace('\\', "/"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "子目录".to_string());
        push_candidate(parent.to_path_buf(), format!("游戏目录 {rel}"));
    }

    results
}

pub fn suggest_custom_save_paths(install_dir: &Path) -> Vec<CustomSaveSuggestion> {
    let mut seen = std::collections::HashSet::new();
    let mut suggestions = Vec::new();

    for (target, label) in discover_install_dir_save_candidates(install_dir) {
        let key = norm_path_key(&target);
        if !seen.insert(key) {
            continue;
        }
        let matched = collect_filtered_dir_files(&target, Some(6));
        if matched.is_empty() {
            continue;
        }
        let file_count = matched.len();
        let total_bytes: u64 = matched
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .sum();
        suggestions.push(CustomSaveSuggestion {
            path: target.to_string_lossy().into_owned(),
            label,
            file_count,
            total_bytes,
        });
    }

    if let Ok(profile) = std::env::var("USERPROFILE") {
        for (target, _product_root, label) in
            resolve_unity_save_targets(install_dir, Path::new(&profile))
        {
            let key = norm_path_key(&target);
            if !seen.insert(key) {
                continue;
            }
            let mut file_count = 0usize;
            let mut total_bytes = 0u64;
            for entry in WalkDir::new(&target)
                .max_depth(6)
                .into_iter()
                .filter_entry(|e| {
                    if e.depth() == 0 || !e.file_type().is_dir() {
                        return true;
                    }
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    !is_ignored_live_dir("system_appdata", &name)
                })
                .filter_map(Result::ok)
            {
                if !entry.file_type().is_file() {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().to_lowercase();
                if is_ignored_live_file("system_appdata", &fname) {
                    continue;
                }
                file_count += 1;
                total_bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
            if file_count > 0 {
                suggestions.push(CustomSaveSuggestion {
                    path: target.to_string_lossy().into_owned(),
                    label,
                    file_count,
                    total_bytes,
                });
            }
        }
    }

    suggestions
}

fn normalize_name_token(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn is_valid_token(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let is_generic = matches!(
        token,
        "game"
            | "games"
            | "bin"
            | "binaries"
            | "win64"
            | "win32"
            | "x64"
            | "x86"
            | "release"
            | "dist"
            | "app"
            | "data"
            | "common"
    );
    if is_generic {
        return false;
    }
    let has_cjk = token.chars().any(|c| !c.is_ascii());
    if has_cjk {
        token.chars().count() >= 2
    } else {
        token.len() >= 3
    }
}

fn is_ignored_exe_stem(lower: &str) -> bool {
    matches!(
        lower,
        "unitycrashhandler64"
            | "unitycrashhandler32"
            | "unitycrashhandler"
            | "unins000"
            | "setup"
            | "launcher"
            | "config"
            | "dxsetup"
            | "ueprereq"
            | "start_protected_game"
            | "notification_helper"
    ) || lower.contains("unins")
        || lower.contains("crash")
        || lower.contains("redist")
        || lower.contains("easyanticheat")
}

fn push_unique_token(tokens: &mut Vec<String>, token: String, min_ascii_len: usize) {
    if !is_valid_token(&token) {
        return;
    }
    if token.is_ascii() && token.len() < min_ascii_len {
        return;
    }
    if !tokens.contains(&token) {
        tokens.push(token);
    }
}

fn collect_name_tokens(game: &Game) -> Vec<String> {
    let mut tokens = Vec::new();
    push_unique_token(&mut tokens, normalize_name_token(&game.name), 3);

    let install_dir = Path::new(&game.install_dir);
    if let Some(dir_name) = install_dir.file_name().and_then(|s| s.to_str()) {
        push_unique_token(&mut tokens, normalize_name_token(dir_name), 3);
    }

    if install_dir.is_dir() {
        for entry in WalkDir::new(install_dir)
            .max_depth(2)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 || !e.file_type().is_dir() {
                    return true;
                }
                let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
                !is_ignored_install_scan_dir(&lower)
            })
            .filter_map(Result::ok)
        {
            if entry.depth() == 0 {
                continue;
            }
            if entry.file_type().is_dir() {
                let raw = entry.file_name().to_string_lossy();
                let lower = raw.to_ascii_lowercase();
                if let Some(stem) = lower.strip_suffix("_data") {
                    push_unique_token(&mut tokens, normalize_name_token(stem), 4);
                }
            } else if entry.file_type().is_file() {
                let path = entry.path();
                let is_exe = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("exe"))
                    .unwrap_or(false);
                if !is_exe {
                    continue;
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let lower = stem.to_ascii_lowercase();
                    if !is_ignored_exe_stem(&lower) {
                        push_unique_token(&mut tokens, normalize_name_token(stem), 4);
                    }
                }
            }
        }
    }

    tokens
}

fn is_safe_unity_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && !seg.contains("..")
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg.contains(':')
}

fn parse_unity_app_infos(install_dir: &Path) -> Vec<(String, String)> {
    if !install_dir.is_dir() {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    for entry in WalkDir::new(install_dir)
        .max_depth(2)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
            !is_ignored_install_scan_dir(&lower)
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_dir() {
            continue;
        }
        let dir_lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !dir_lower.ends_with("_data") {
            continue;
        }
        let app_info = entry.path().join("app.info");
        if !app_info.is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&app_info) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let cleaned = text.trim_start_matches('\u{feff}');
        let lines: Vec<String> = cleaned
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| l.to_string())
            .collect();
        if lines.len() < 2 {
            continue;
        }
        let company = lines[0].clone();
        let product = lines[1].clone();
        if !is_safe_unity_segment(&company) || !is_safe_unity_segment(&product) {
            continue;
        }
        let key = format!("{}/{}", company.to_lowercase(), product.to_lowercase());
        if seen.insert(key) {
            results.push((company, product));
        }
    }
    results
}

fn dir_has_non_ignored_files(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    for entry in WalkDir::new(dir)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            !is_excluded_save_dir(&name)
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !is_always_noise_save_file(&fname) {
            return true;
        }
    }
    false
}

fn resolve_unity_save_targets(
    install_dir: &Path,
    profile_dir: &Path,
) -> Vec<(PathBuf, PathBuf, String)> {
    let infos = parse_unity_app_infos(install_dir);
    if infos.is_empty() {
        return Vec::new();
    }

    let locallow = profile_dir.join("AppData").join("LocalLow");
    let subdirs = [
        "Data/Saves",
        "Data/Save",
        "Data/SaveData",
        "Saves",
        "Save",
        "SaveData",
        "savedata",
        "save",
        "saves",
        "UserData",
        "userdata",
    ];

    let mut targets = Vec::new();
    let mut seen_paths = HashSet::new();

    for (company, product) in infos {
        let product_root = locallow.join(&company).join(&product);
        if !product_root.is_dir() {
            continue;
        }
        let label = format!("Unity 存档 ({company}/{product})");
        let mut found_sub = false;

        for rel in subdirs {
            let candidate = product_root.join(rel);
            if dir_has_non_ignored_files(&candidate) {
                let resolved = resolve_system_target_dir(&candidate);
                let key = norm_path_key(&resolved);
                if seen_paths.insert(key) {
                    targets.push((resolved, product_root.clone(), label.clone()));
                }
                found_sub = true;
            }
        }

        if !found_sub && dir_has_non_ignored_files(&product_root) {
            let resolved = resolve_system_target_dir(&product_root);
            let key = norm_path_key(&resolved);
            if seen_paths.insert(key) {
                targets.push((resolved, product_root, label));
            }
        }
    }

    targets
}

fn modified_unix_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn is_same_or_nested_root(seen_roots: &HashSet<String>, candidate: &Path) -> bool {
    let cand_key = norm_fingerprint_path(&candidate.to_string_lossy());
    seen_roots.iter().any(|existing| {
        let ex = norm_fingerprint_path(existing);
        ex == cand_key
            || cand_key.starts_with(&format!("{ex}\\"))
            || ex.starts_with(&format!("{cand_key}\\"))
    })
}

fn is_path_ignored_root(ignored_roots: &HashSet<String>, candidate: &Path) -> bool {
    if ignored_roots.is_empty() {
        return false;
    }
    let cand_key = norm_fingerprint_path(&candidate.to_string_lossy());
    ignored_roots.iter().any(|ignored| {
        cand_key == *ignored || cand_key.starts_with(&format!("{ignored}\\"))
    })
}

fn collect_live_root(
    root: &Path,
    source: &str,
    label: &str,
    require_files: bool,
    allow_nested: bool,
    ignored_roots: &HashSet<String>,
    seen_roots: &mut HashSet<String>,
    roots: &mut Vec<LiveSaveRoot>,
    files: &mut Vec<LiveSaveFile>,
) {
    if !root.exists() {
        return;
    }
    if source != "custom" && is_path_ignored_root(ignored_roots, root) {
        return;
    }
    let root_str = root.to_string_lossy().into_owned();
    let key = norm_fingerprint_path(&root_str);
    if !allow_nested && is_same_or_nested_root(seen_roots, root) {
        return;
    }
    if !seen_roots.insert(key) {
        return;
    }

    let mut file_count = 0usize;
    let mut total_bytes = 0u64;
    let mut last_modified = 0i64;
    let mut pending_files = Vec::new();
    let mut seen_in_root = HashSet::new();

    if root.is_file() {
        if let Ok(meta) = std::fs::metadata(root) {
            let bytes = meta.len();
            let modified_at = modified_unix_secs(&meta);
            let f_key = norm_fingerprint_path(&root_str);
            if seen_in_root.insert(f_key) {
                let name = root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&root_str)
                    .to_string();
                pending_files.push(LiveSaveFile {
                    path: root_str.clone(),
                    name,
                    root_path: root_str.clone(),
                    root_label: label.to_string(),
                    bytes,
                    modified_at,
                });
            }
            file_count = 1;
            total_bytes = bytes;
            last_modified = modified_at;
        }
    } else if root.is_dir() {
        for (path, meta_opt) in collect_filtered_dir_files_with_meta(root, Some(6)) {
            let meta = match meta_opt.or_else(|| std::fs::metadata(&path).ok()) {
                Some(m) => m,
                None => continue,
            };
            let bytes = meta.len();
            let modified_at = modified_unix_secs(&meta);
            file_count += 1;
            total_bytes += bytes;
            if modified_at > last_modified {
                last_modified = modified_at;
            }
            let full_path = path.to_string_lossy().into_owned();
            if seen_in_root.insert(norm_fingerprint_path(&full_path)) {
                let rel_name = path
                    .strip_prefix(root)
                    .ok()
                    .and_then(|p| p.to_str())
                    .map(|s| s.replace('\\', "/"))
                    .unwrap_or_else(|| {
                        path.file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| full_path.clone())
                    });
                pending_files.push(LiveSaveFile {
                    path: full_path,
                    name: rel_name,
                    root_path: root_str.clone(),
                    root_label: label.to_string(),
                    bytes,
                    modified_at,
                });
            }
        }
    }

    if require_files && file_count == 0 {
        return;
    }

    roots.push(LiveSaveRoot {
        path: root_str,
        source: source.to_string(),
        label: label.to_string(),
        file_count,
        total_bytes,
        last_modified,
    });
    files.extend(pending_files);
}

pub fn resolve_system_target_dir(candidate: &Path) -> PathBuf {
    if !candidate.is_dir() {
        return candidate.to_path_buf();
    }
    let ue_saves = candidate.join("Saved").join("SaveGames");
    if dir_has_non_ignored_files(&ue_saves) {
        return ue_saves;
    }
    if !target_has_top_level_save_files(candidate) {
        if let Some(uid) = detect_single_numeric_save_subdir(candidate) {
            return candidate.join(uid);
        }
    }
    candidate.to_path_buf()
}

pub fn normalize_manual_save_paths(paths: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(norm_fingerprint_path(trimmed)) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn is_ignored_system_root_subdir(lower: &str) -> bool {
    matches!(
        lower,
        "temp"
            | "tmp"
            | "packages"
            | "microsoft"
            | "google"
            | "mozilla"
            | "programs"
            | "pip"
            | "npm-cache"
            | "cache"
            | "nvidia"
            | "amd"
            | "intel"
            | "jetbrains"
            | "vscode"
            | "discord"
            | "telegram desktop"
            | "wechat"
            | "tencent"
            | "onedrive"
            | "crashdumps"
            | "d3dscache"
            | "squirreltemp"
            | "elevateddiagnostics"
            | "my games"
    )
}

fn scan_system_base_dirs(
    base: &Path,
    source: &str,
    base_label: &str,
    tokens: &[String],
    skip_roots: &HashSet<String>,
    ignored_roots: &HashSet<String>,
    seen_roots: &mut HashSet<String>,
    roots: &mut Vec<LiveSaveRoot>,
    files: &mut Vec<LiveSaveFile>,
) {
    if tokens.is_empty() || !base.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_system_root_subdir(&dir_name.to_ascii_lowercase()) {
            continue;
        }
        let p = entry.path();
        if skip_roots.contains(&norm_path_key(&p)) {
            continue;
        }
        let token = normalize_name_token(&dir_name);
        if tokens.iter().any(|t| *t == token) {
            let target = resolve_system_target_dir(&p);
            collect_live_root(
                &target,
                source,
                &format!("{base_label} {dir_name}"),
                true,
                false,
                ignored_roots,
                seen_roots,
                roots,
                files,
            );
            continue;
        }
        // Also inspect 1-level publisher subfolders (e.g. AppData/LocalLow/<Studio>/<Game>)
        if let Ok(sub_entries) = std::fs::read_dir(&p) {
            for sub in sub_entries.filter_map(Result::ok) {
                let Ok(sub_ft) = sub.file_type() else {
                    continue;
                };
                if !sub_ft.is_dir() {
                    continue;
                }
                let sub_path = sub.path();
                if skip_roots.contains(&norm_path_key(&sub_path)) {
                    continue;
                }
                let sub_name = sub.file_name().to_string_lossy().into_owned();
                let sub_token = normalize_name_token(&sub_name);
                if tokens.iter().any(|t| *t == sub_token) {
                    let target = resolve_system_target_dir(&sub_path);
                    collect_live_root(
                        &target,
                        source,
                        &format!("{base_label} {dir_name}/{sub_name}"),
                        true,
                        false,
                        ignored_roots,
                        seen_roots,
                        roots,
                        files,
                    );
                }
            }
        }
    }
}

fn compute_unique_file_totals(files: &[LiveSaveFile]) -> (usize, u64) {
    let mut seen = HashSet::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    for f in files {
        if seen.insert(norm_fingerprint_path(&f.path)) {
            total_files += 1;
            total_bytes += f.bytes;
        }
    }
    (total_files, total_bytes)
}

pub fn scan_live_saves(game: &Game, steam_root: Option<&Path>) -> LiveSaveScanResult {
    scan_live_saves_inner(game, steam_root, Some(500))
}

pub fn scan_live_saves_full(game: &Game, steam_root: Option<&Path>) -> LiveSaveScanResult {
    scan_live_saves_inner(game, steam_root, None)
}

fn scan_live_saves_inner(
    game: &Game,
    steam_root: Option<&Path>,
    max_files: Option<usize>,
) -> LiveSaveScanResult {
    let roaming = std::env::var("APPDATA").ok().map(PathBuf::from);
    let local = std::env::var("LOCALAPPDATA").ok().map(PathBuf::from);
    let profile = std::env::var("USERPROFILE").ok().map(PathBuf::from);
    scan_live_saves_with_env_limit(
        game,
        steam_root,
        roaming.as_deref(),
        local.as_deref(),
        profile.as_deref(),
        max_files,
    )
}

#[cfg(test)]
fn scan_live_saves_with_env(
    game: &Game,
    steam_root: Option<&Path>,
    roaming_dir: Option<&Path>,
    local_dir: Option<&Path>,
    profile_dir: Option<&Path>,
) -> LiveSaveScanResult {
    scan_live_saves_with_env_limit(game, steam_root, roaming_dir, local_dir, profile_dir, Some(500))
}

fn scan_live_saves_with_env_limit(
    game: &Game,
    steam_root: Option<&Path>,
    roaming_dir: Option<&Path>,
    local_dir: Option<&Path>,
    profile_dir: Option<&Path>,
    max_files: Option<usize>,
) -> LiveSaveScanResult {
    let mut seen_roots = HashSet::new();
    let mut roots = Vec::new();
    let mut files = Vec::new();
    let ignored_roots: HashSet<String> = game
        .ignored_save_paths
        .iter()
        .map(|p| norm_fingerprint_path(p))
        .filter(|k| !k.is_empty())
        .collect();

    // 1. User-configured manual save directory strictly overrides auto-detection (single directory)
    let manual_paths = normalize_manual_save_paths(&game.custom_save_paths);
    if let Some(primary_manual) = manual_paths.first() {
        collect_live_root(
            Path::new(primary_manual),
            "custom",
            "手动指定目录",
            false,
            false,
            &ignored_roots,
            &mut seen_roots,
            &mut roots,
            &mut files,
        );
        files.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
        let (total_files, total_bytes) = compute_unique_file_totals(&files);
        if let Some(limit) = max_files {
            files.truncate(limit);
        }
        return LiveSaveScanResult {
            roots,
            files,
            total_files,
            total_bytes,
        };
    }

    // 2. Game install directory save folders (common paths, Unity *_Data, steam_autocloud.vdf beacons)
    let install_dir = Path::new(&game.install_dir);
    for (resolved, label) in discover_install_dir_save_candidates(install_dir) {
        let is_confirmed_save_dir = resolved.join("steam_autocloud.vdf").is_file()
            || (resolved.ends_with(Path::new("www").join("save"))
                && install_dir.join("www").join("data").is_dir());
        collect_live_root(
            &resolved,
            "game_dir",
            &label,
            !is_confirmed_save_dir,
            false,
            &ignored_roots,
            &mut seen_roots,
            &mut roots,
            &mut files,
        );
    }

    // 3. Exact Unity *_Data/app.info -> AppData/LocalLow/<Company>/<Product>
    let mut covered_parent_roots = HashSet::new();
    if let Some(profile_path) = profile_dir {
        for (target, product_root, label) in resolve_unity_save_targets(install_dir, profile_path)
        {
            covered_parent_roots.insert(norm_path_key(&product_root));
            collect_live_root(
                &target,
                "system_appdata",
                &label,
                true,
                false,
                &ignored_roots,
                &mut seen_roots,
                &mut roots,
                &mut files,
            );
        }
    }

    // 4. Standard Windows AppData / Documents / Saved Games matching game name or main .exe
    let tokens = collect_name_tokens(game);
    if !tokens.is_empty() {
        if let Some(roaming) = roaming_dir {
            scan_system_base_dirs(
                roaming,
                "system_appdata",
                "AppData/Roaming",
                &tokens,
                &covered_parent_roots,
                &ignored_roots,
                &mut seen_roots,
                &mut roots,
                &mut files,
            );
        }
        if let Some(local) = local_dir {
            scan_system_base_dirs(
                local,
                "system_appdata",
                "AppData/Local",
                &tokens,
                &covered_parent_roots,
                &ignored_roots,
                &mut seen_roots,
                &mut roots,
                &mut files,
            );
        }
        if let Some(profile_path) = profile_dir {
            scan_system_base_dirs(
                &profile_path.join("AppData").join("LocalLow"),
                "system_appdata",
                "AppData/LocalLow",
                &tokens,
                &covered_parent_roots,
                &ignored_roots,
                &mut seen_roots,
                &mut roots,
                &mut files,
            );
            scan_system_base_dirs(
                &profile_path.join("Documents").join("My Games"),
                "system_documents",
                "文档/My Games",
                &tokens,
                &covered_parent_roots,
                &ignored_roots,
                &mut seen_roots,
                &mut roots,
                &mut files,
            );
            scan_system_base_dirs(
                &profile_path.join("Documents"),
                "system_documents",
                "文档",
                &tokens,
                &covered_parent_roots,
                &ignored_roots,
                &mut seen_roots,
                &mut roots,
                &mut files,
            );
            scan_system_base_dirs(
                &profile_path.join("Saved Games"),
                "system_documents",
                "保存的游戏",
                &tokens,
                &covered_parent_roots,
                &ignored_roots,
                &mut seen_roots,
                &mut roots,
                &mut files,
            );
        }
    }

    // 5. Steam userdata/<uid>/<appid>/(remote|local) — lowest priority, only when non-empty
    if let (Some(app_id), Some(steam_dir)) = (game.steam_app_id.as_deref(), steam_root) {
        let userdata = steam_dir.join("userdata");
        if userdata.is_dir() {
            if let Ok(users) = std::fs::read_dir(&userdata) {
                for user_entry in users.filter_map(Result::ok) {
                    let user_path = user_entry.path();
                    if !user_path.is_dir() {
                        continue;
                    }
                    let uid = user_entry.file_name().to_string_lossy().into_owned();
                    let app_dir = user_path.join(app_id);
                    if !app_dir.is_dir() {
                        continue;
                    }
                    let remote_dir = app_dir.join("remote");
                    collect_live_root(
                        &remote_dir,
                        "steam_userdata",
                        &format!("Steam 云存档 (UID {uid})"),
                        true,
                        false,
                        &ignored_roots,
                        &mut seen_roots,
                        &mut roots,
                        &mut files,
                    );
                    let local_dir_steam = app_dir.join("local");
                    collect_live_root(
                        &local_dir_steam,
                        "steam_userdata",
                        &format!("Steam 本地存档 (UID {uid})"),
                        true,
                        false,
                        &ignored_roots,
                        &mut seen_roots,
                        &mut roots,
                        &mut files,
                    );
                }
            }
        }
    }

    // Hide empty auto-detected game_dir shell roots (e.g., `savedata/` containing only
    // `steam_autocloud.vdf`) whenever at least one non-empty save root exists elsewhere.
    if roots.iter().any(|r| r.file_count > 0) {
        roots.retain(|r| r.file_count > 0);
    }

    files.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
    let (total_files, total_bytes) = compute_unique_file_totals(&files);
    if let Some(limit) = max_files {
        files.truncate(limit);
    }

    LiveSaveScanResult {
        roots,
        files,
        total_files,
        total_bytes,
    }
}

fn package_paths_to_zip(
    zip_path: &Path,
    game_id: &str,
    label: &str,
    source_paths: &[String],
) -> Result<(usize, u64), AppError> {
    package_paths_to_zip_with_clean(zip_path, game_id, label, source_paths, true, None)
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

fn copy_file_and_hash_to_zip<W: Write + io::Seek>(
    src_path: &Path,
    zip_writer: &mut zip::ZipWriter<W>,
) -> Result<(String, u64), AppError> {
    use sha2::{Digest, Sha256};
    let mut reader = File::open(src_path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        zip_writer.write_all(&buf[..n])?;
        total += n as u64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

fn atomic_replace_file(tmp_path: &Path, dst_path: &Path) -> Result<(), AppError> {
    if dst_path.exists() {
        let _ = crate::patch_engine::remove_file_force(dst_path);
    }
    std::fs::rename(tmp_path, dst_path)?;
    Ok(())
}

fn package_paths_to_zip_with_clean(
    zip_path: &Path,
    game_id: &str,
    label: &str,
    source_paths: &[String],
    clean_extra_files: bool,
    portable_env: Option<&PortableEnv>,
) -> Result<(usize, u64), AppError> {
    if let Some(parent) = zip_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let fallback_env = PortableEnv::from_system_for_game(None, None);
    let env_ref = portable_env.unwrap_or(&fallback_env);

    let mut roots = Vec::new();
    let mut portable_roots = Vec::new();
    let mut files = Vec::new();
    let mut total_bytes = 0u64;

    let tmp_zip = zip_path.with_extension(format!("zip.modvault_tmp_{}", uuid::Uuid::new_v4()));
    let mut tmp_guard = TempFileGuard::new(tmp_zip.clone());

    {
        let file = File::create(&tmp_zip)?;
        let mut zip_writer = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        for (idx, raw_root) in source_paths.iter().enumerate() {
            let root_path = PathBuf::from(raw_root);
            if !root_path.exists() {
                continue;
            }
            let is_dir = root_path.is_dir();
            roots.push(SnapshotRootManifest {
                index: idx,
                original_path: raw_root.clone(),
                is_dir,
            });
            portable_roots.push(encode_portable_root(idx, &root_path, is_dir, env_ref));

            if is_dir {
                for file_path in collect_filtered_dir_files(&root_path, None) {
                    let rel = file_path
                        .strip_prefix(&root_path)
                        .map_err(|e| AppError::Other(e.to_string()))?;
                    let rel_posix = rel.to_string_lossy().replace('\\', "/");
                    let archive_path = format!("files/{idx}/{rel_posix}");
                    zip_writer.start_file(&archive_path, opts)?;
                    let (hash, sz) = copy_file_and_hash_to_zip(&file_path, &mut zip_writer)?;

                    total_bytes += sz;
                    files.push(SnapshotFileManifest {
                        archive_path,
                        original_path: file_path.to_string_lossy().into_owned(),
                        sha256: hash,
                        size_bytes: sz,
                        root_index: Some(idx),
                        rel_in_root: Some(rel_posix),
                    });
                }
            } else if root_path.is_file() {
                let fname = root_path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "save.dat".to_string());
                let archive_path = format!("files/{idx}/{fname}");
                zip_writer.start_file(&archive_path, opts)?;
                let (hash, sz) = copy_file_and_hash_to_zip(&root_path, &mut zip_writer)?;

                total_bytes += sz;
                files.push(SnapshotFileManifest {
                    archive_path,
                    original_path: raw_root.clone(),
                    sha256: hash,
                    size_bytes: sz,
                    root_index: Some(idx),
                    rel_in_root: None,
                });
            }
        }

        if files.is_empty() {
            return Err(AppError::InvalidInput(
                "绑定的自定义存档路径下没有找到任何存档文件".into(),
            ));
        }

        let manifest = SnapshotManifest {
            version: 2,
            game_id: game_id.to_string(),
            label: label.to_string(),
            created_at: chrono::Utc::now().timestamp(),
            clean_extra_files,
            roots,
            portable_roots,
            files,
        };

        let manifest_json =
            serde_json::to_string_pretty(&manifest).map_err(|e| AppError::Other(e.to_string()))?;
        zip_writer.start_file("manifest.json", opts)?;
        zip_writer.write_all(manifest_json.as_bytes())?;
        zip_writer.finish()?;
        let count = manifest.files.len();
        atomic_replace_file(&tmp_zip, zip_path)?;
        tmp_guard.disarm();
        Ok((count, total_bytes))
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn should_skip_import_noise(rel: &str) -> bool {
    let lower = rel.to_lowercase();
    lower == "__macosx"
        || lower.starts_with("__macosx/")
        || lower.ends_with("/.ds_store")
        || lower == ".ds_store"
        || lower.ends_with("/thumbs.db")
        || lower == "thumbs.db"
        || lower.ends_with("/desktop.ini")
        || lower == "desktop.ini"
        || lower.ends_with("/steam_autocloud.vdf")
        || lower == "steam_autocloud.vdf"
        || lower == "_pre_restore"
        || lower.starts_with("_pre_restore/")
}

fn join_safe_rel(base: &Path, rel: &str) -> Result<PathBuf, AppError> {
    let mut out = base.to_path_buf();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            return Err(AppError::InvalidInput(format!("非法相对路径: {rel}")));
        }
        out.push(seg);
    }
    Ok(out)
}

fn detect_import_archive_kind(source: &Path, ext_lower: &str) -> Option<&'static str> {
    if let Ok(mut f) = File::open(source) {
        let mut header = [0u8; 8];
        if let Ok(n) = f.read(&mut header) {
            if n >= 6 && header[..6] == [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C] {
                return Some("7z");
            }
            if n >= 6 && header[..6] == [0x52, 0x61, 0x72, 0x21, 0x1A, 0x07] {
                return Some("rar");
            }
            if n >= 4
                && (header[..4] == [0x50, 0x4B, 0x03, 0x04]
                    || header[..4] == [0x50, 0x4B, 0x05, 0x06])
                && (ext_lower.is_empty() || ext_lower.starts_with("zip"))
            {
                return Some("zip");
            }
        }
    }

    match ext_lower {
        "zip" => Some("zip"),
        "7z" => Some("7z"),
        "rar" => Some("rar"),
        _ => None,
    }
}

fn map_archive_extract_error(err_msg: String, fallback: fn(String) -> AppError) -> AppError {
    let lower = err_msg.to_ascii_lowercase();
    if lower.contains("password") || lower.contains("encrypt") || lower.contains("decrypt") {
        AppError::InvalidInput(
            "该压缩包带有解压密码，请先手动解压后再导入其中的存档文件夹或文件".into(),
        )
    } else {
        fallback(err_msg)
    }
}

fn collect_import_entries(
    source: &Path,
    staging_dir: &Path,
) -> Result<(Vec<(String, PathBuf)>, bool), AppError> {
    collect_import_entries_inner(source, staging_dir, 0)
}

fn collect_import_entries_inner(
    source: &Path,
    staging_dir: &Path,
    depth: usize,
) -> Result<(Vec<(String, PathBuf)>, bool), AppError> {
    if !source.exists() {
        return Err(AppError::NotFound(format!(
            "找不到存档来源: {}",
            source.display()
        )));
    }

    let (entries, from_container) = if source.is_dir() {
        let mut entries = Vec::new();
        for entry in WalkDir::new(source)
            .into_iter()
            .filter_entry(|e| {
                let lower = e.file_name().to_string_lossy().to_lowercase();
                !matches!(lower.as_str(), ".git" | "_pre_restore" | "__macosx")
            })
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let rel_os = entry
                .path()
                .strip_prefix(source)
                .map_err(|e| AppError::Other(e.to_string()))?;
            let rel = normalize_rel_path(&rel_os.to_string_lossy())?;
            if should_skip_import_noise(&rel) {
                continue;
            }
            entries.push((rel, entry.path().to_path_buf()));
        }
        (entries, true)
    } else {
        let ext = source
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        match detect_import_archive_kind(source, &ext) {
            Some("zip") => {
                std::fs::create_dir_all(staging_dir)?;
                let file = File::open(source)?;
                let mut archive = zip::ZipArchive::new(file)?;
                let mut entries = Vec::new();
                for i in 0..archive.len() {
                    let mut entry = archive
                        .by_index(i)
                        .map_err(|e| map_archive_extract_error(e.to_string(), AppError::Other))?;
                    if entry.is_dir() {
                        continue;
                    }
                    let rel = normalize_rel_path(entry.name())?;
                    if should_skip_import_noise(&rel) {
                        continue;
                    }
                    let staged = join_safe_rel(staging_dir, &rel)?;
                    if let Some(parent) = staged.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut out = File::create(&staged)?;
                    io::copy(&mut entry, &mut out)?;
                    entries.push((rel, staged));
                }
                (entries, true)
            }
            Some("7z") => {
                std::fs::create_dir_all(staging_dir)?;
                let mut reader =
                    sevenz_rust2::ArchiveReader::open(source, sevenz_rust2::Password::empty())
                        .map_err(|e| map_archive_extract_error(e.to_string(), AppError::SevenZ))?;
                let mut entries = Vec::new();
                reader
                    .for_each_entries(|entry, r| {
                        if entry.is_directory() {
                            return Ok(true);
                        }
                        let rel = normalize_rel_path(entry.name())
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                        if should_skip_import_noise(&rel) {
                            return Ok(true);
                        }
                        let staged = join_safe_rel(staging_dir, &rel)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                        if let Some(parent) = staged.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        let mut out = File::create(&staged)?;
                        io::copy(r, &mut out)?;
                        entries.push((rel, staged));
                        Ok(true)
                    })
                    .map_err(|e| map_archive_extract_error(e.to_string(), AppError::SevenZ))?;
                (entries, true)
            }
            Some("rar") => {
                std::fs::create_dir_all(staging_dir)?;
                let mut archive = unrar::Archive::new(source)
                    .open_for_processing()
                    .map_err(|e| map_archive_extract_error(e.to_string(), AppError::Rar))?;
                let mut entries = Vec::new();
                while let Some(header) = archive
                    .read_header()
                    .map_err(|e| map_archive_extract_error(e.to_string(), AppError::Rar))?
                {
                    if !header.entry().is_file() {
                        archive = header
                            .skip()
                            .map_err(|e| map_archive_extract_error(e.to_string(), AppError::Rar))?;
                        continue;
                    }
                    let raw_name = header.entry().filename.to_string_lossy().into_owned();
                    let rel = normalize_rel_path(&raw_name)?;
                    if should_skip_import_noise(&rel) {
                        archive = header
                            .skip()
                            .map_err(|e| map_archive_extract_error(e.to_string(), AppError::Rar))?;
                        continue;
                    }
                    let staged = join_safe_rel(staging_dir, &rel)?;
                    if let Some(parent) = staged.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    archive = header
                        .extract_to(&staged)
                        .map_err(|e| map_archive_extract_error(e.to_string(), AppError::Rar))?;
                    entries.push((rel, staged));
                }
                (entries, true)
            }
            _ => {
                let fname = source
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| AppError::InvalidInput("无法识别存档文件名".into()))?;
                let rel = normalize_rel_path(fname)?;
                (vec![(rel, source.to_path_buf())], false)
            }
        }
    };

    if from_container && depth < 2 && entries.len() == 1 {
        let inner_path = &entries[0].1;
        let inner_ext = inner_path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if detect_import_archive_kind(inner_path, &inner_ext).is_some() {
            let nested_stage = staging_dir.join(format!("_nested_{}", depth + 1));
            return collect_import_entries_inner(inner_path, &nested_stage, depth + 1);
        }
    }

    Ok((entries, from_container))
}

fn is_import_companion_doc_file(rel: &str) -> bool {
    let fname = rel.rsplit('/').next().unwrap_or(rel);
    let lower = fname.to_lowercase();
    let Some((stem, ext)) = lower.rsplit_once('.') else {
        return false;
    };
    if matches!(
        ext,
        "url" | "lnk" | "md" | "markdown" | "pdf" | "doc" | "docx" | "rtf" | "nfo" | "htm" | "html"
    ) {
        return true;
    }
    if ext != "txt" {
        return false;
    }
    const DOC_TOKENS: &[&str] = &[
        "readme",
        "read_me",
        "read-me",
        "read me",
        "install",
        "howto",
        "how_to",
        "how-to",
        "how to",
        "guide",
        "instruction",
        "instructions",
        "credits",
        "changelog",
        "license",
        "notice",
        "warning",
        "password",
        "location",
        "save_path",
        "savepath",
        "说明",
        "必看",
        "注意",
        "位置",
        "路径",
        "教程",
        "安装",
        "使用",
        "方法",
        "密码",
        "解压",
        "来源",
        "网站",
        "网址",
        "链接",
        "免责",
        "简介",
        "攻略",
        "提示",
        "放哪",
        "怎么用",
        "怎么放",
        "请看",
        "先看",
        "读我",
        "読んで",
        "よんで",
        "説明",
        "せつめい",
        "導入",
        "使い方",
        "保存先",
    ];
    DOC_TOKENS.iter().any(|tok| stem.contains(tok))
}

fn unwrap_save_wrapper(entries: &mut Vec<(String, PathBuf)>, target_dir: &Path) {
    if entries.is_empty() {
        return;
    }

    let mut top_dirs: HashSet<String> = HashSet::new();
    let mut has_non_doc_top_files = false;
    let mut has_doc_top_files = false;

    for (rel, _) in entries.iter() {
        if let Some((head, _)) = rel.split_once('/') {
            top_dirs.insert(head.to_string());
        } else if is_import_companion_doc_file(rel) {
            has_doc_top_files = true;
        } else {
            has_non_doc_top_files = true;
        }
    }

    if top_dirs.len() != 1 || has_non_doc_top_files {
        return;
    }

    let Some(first_seg) = top_dirs.into_iter().next() else {
        return;
    };

    if is_save_user_id_dirname(&first_seg) || first_seg.bytes().all(|b| b.is_ascii_digit()) {
        if has_doc_top_files {
            entries.retain(|(rel, _)| rel.contains('/'));
        }
        return;
    }

    let target_tail_lower = target_dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let should_unwrap =
        target_tail_lower == first_seg.to_ascii_lowercase() || !target_dir.join(&first_seg).is_dir();
    if !should_unwrap {
        return;
    }

    if has_doc_top_files {
        entries.retain(|(rel, _)| rel.contains('/'));
    }

    for (rel, _) in entries.iter_mut() {
        if let Some((_, rest)) = rel.split_once('/') {
            *rel = rest.to_string();
        }
    }
}

fn is_save_user_id_dirname(name: &str) -> bool {
    (name.len() >= 6 && name.bytes().all(|b| b.is_ascii_digit()))
        || (name.len() == 16
            && name.to_ascii_lowercase().starts_with("01100001")
            && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn detect_single_numeric_save_subdir(target_dir: &Path) -> Option<String> {
    let read = std::fs::read_dir(target_dir).ok()?;
    let mut matches = Vec::new();
    for entry in read.filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_save_user_id_dirname(&name) && dir_has_non_ignored_files(&p) {
            matches.push(name);
            if matches.len() > 1 {
                return None;
            }
        }
    }
    matches.into_iter().next()
}

fn target_has_top_level_save_files(target_dir: &Path) -> bool {
    let Ok(read) = std::fs::read_dir(target_dir) else {
        return false;
    };
    for entry in read.filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !is_always_noise_save_file(&lower) && !is_preserved_config_file(&lower) {
            return true;
        }
    }
    false
}

fn align_save_entries_to_target(entries: &mut Vec<(String, PathBuf)>, target_dir: &Path) {
    if entries.is_empty() {
        return;
    }

    let first_numeric_prefix = entries
        .first()
        .and_then(|(rel, _)| rel.split_once('/'))
        .map(|(head, _)| head.to_string())
        .filter(|head| is_save_user_id_dirname(head));

    // If target_dir itself IS a SteamID directory (e.g. AppData/Roaming/Sekiro/76561199...),
    // unwrap any leading numeric SteamID wrapper in the imported archive so we don't nest two IDs.
    let target_is_numeric_dir = target_dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(is_save_user_id_dirname)
        .unwrap_or(false);

    if target_is_numeric_dir {
        if let Some(uid_prefix) = first_numeric_prefix {
            let all_same_uid = entries.iter().all(|(rel, _)| {
                rel.split_once('/')
                    .map(|(head, _)| head == uid_prefix)
                    .unwrap_or(false)
            });
            if all_same_uid {
                for (rel, _) in entries.iter_mut() {
                    if let Some((_, rest)) = rel.split_once('/') {
                        *rel = rest.to_string();
                    }
                }
            }
        }
        return;
    }

    let Some(local_uid) = detect_single_numeric_save_subdir(target_dir) else {
        return;
    };

    // Case 1: Container holds a foreign SteamID subfolder (e.g. 76561198.../S0000.sl2)
    if let Some(foreign_uid) = first_numeric_prefix {
        let all_same_foreign = entries.iter().all(|(rel, _)| {
            rel.split_once('/')
                .map(|(head, _)| head == foreign_uid)
                .unwrap_or(false)
        });
        if all_same_foreign && foreign_uid != local_uid {
            for (rel, _) in entries.iter_mut() {
                if let Some((_, rest)) = rel.split_once('/') {
                    *rel = format!("{local_uid}/{rest}");
                }
            }
            return;
        }
    }

    // Case 2: Bare save files (e.g. S0000.sl2) imported into a SteamID-nested root (e.g. AppData/Roaming/Sekiro)
    let all_flat = entries.iter().all(|(rel, _)| !rel.contains('/'));
    if all_flat && !target_has_top_level_save_files(target_dir) {
        for (rel, _) in entries.iter_mut() {
            if !is_preserved_config_file(&rel.to_lowercase()) {
                *rel = format!("{local_uid}/{rel}");
            }
        }
    }
}

fn package_mapped_entries_to_zip(
    zip_path: &Path,
    game_id: &str,
    label: &str,
    target_dir_str: &str,
    entries: &[(String, PathBuf)],
    clean_extra_files: bool,
    portable_env: Option<&PortableEnv>,
) -> Result<(usize, u64), AppError> {
    if let Some(parent) = zip_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let fallback_env = PortableEnv::from_system_for_game(None, None);
    let env_ref = portable_env.unwrap_or(&fallback_env);

    let target_dir = Path::new(target_dir_str);
    let roots = vec![SnapshotRootManifest {
        index: 0,
        original_path: target_dir_str.to_string(),
        is_dir: true,
    }];
    let portable_roots = vec![encode_portable_root(0, target_dir, true, env_ref)];

    let tmp_zip = zip_path.with_extension(format!("zip.modvault_tmp_{}", uuid::Uuid::new_v4()));
    let mut tmp_guard = TempFileGuard::new(tmp_zip.clone());

    let mut files = Vec::with_capacity(entries.len());
    let mut total_bytes = 0u64;

    {
        let file = File::create(&tmp_zip)?;
        let mut zip_writer = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        for (rel, src_file) in entries {
            let rel_posix = rel.replace('\\', "/");
            let archive_path = format!("files/0/{rel_posix}");
            zip_writer.start_file(&archive_path, opts)?;
            let (hash, sz) = copy_file_and_hash_to_zip(src_file, &mut zip_writer)?;

            total_bytes += sz;
            files.push(SnapshotFileManifest {
                archive_path,
                original_path: target_dir.join(rel).to_string_lossy().into_owned(),
                sha256: hash,
                size_bytes: sz,
                root_index: Some(0),
                rel_in_root: Some(rel_posix),
            });
        }

        let manifest = SnapshotManifest {
            version: 2,
            game_id: game_id.to_string(),
            label: label.to_string(),
            created_at: chrono::Utc::now().timestamp(),
            clean_extra_files,
            roots,
            portable_roots,
            files,
        };

        let manifest_json =
            serde_json::to_string_pretty(&manifest).map_err(|e| AppError::Other(e.to_string()))?;
        zip_writer.start_file("manifest.json", opts)?;
        zip_writer.write_all(manifest_json.as_bytes())?;
        zip_writer.finish()?;
    }

    let file_count = entries.len();
    atomic_replace_file(&tmp_zip, zip_path)?;
    tmp_guard.disarm();
    Ok((file_count, total_bytes))
}

pub(crate) fn record_custom_snapshot_in_db(
    conn: &Connection,
    game_id: &str,
    snap_id: &str,
    label: &str,
    zip_path: &Path,
    file_count: usize,
    total_bytes: u64,
    created_at: i64,
) -> Result<SaveSnapshot, AppError> {
    let backup_str = zip_path.to_string_lossy().into_owned();
    let fp = compute_snapshot_content_fingerprint(zip_path).unwrap_or_default();
    conn.execute(
        "INSERT INTO save_snapshots (id, game_id, engine, label, backup_path, file_count, total_bytes, content_fingerprint, created_at)
         VALUES (?1, ?2, 'custom', ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            snap_id,
            game_id,
            label,
            backup_str,
            file_count as i64,
            total_bytes as i64,
            fp,
            created_at
        ],
    )?;
    if !fp.is_empty() {
        if let Ok(game) = db::get_game(conn, game_id) {
            let _ = db::clear_sync_tombstone(conn, &game.sync_key, "save", &fp);
        }
    }

    let snapshots = db::list_save_snapshots_for_game(conn, game_id)?;
    snapshots
        .into_iter()
        .find(|s| s.id == snap_id)
        .ok_or_else(|| AppError::Other("快照写入后未找到记录".into()))
}

fn clean_extra_files_in_dir(root_dir: &Path, keep_paths: &HashSet<String>) -> Result<usize, AppError> {
    if !root_dir.is_dir() {
        return Ok(0);
    }
    validate_safe_save_target_dir(root_dir, None)?;

    let mut removed = 0usize;
    for entry in WalkDir::new(root_dir)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
            !is_excluded_save_dir(&lower)
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let fname_lower = entry.file_name().to_string_lossy().to_lowercase();
        if is_ignored_live_file("system_appdata", &fname_lower)
            || is_preserved_config_file(&fname_lower)
        {
            continue;
        }
        let key = norm_fingerprint_path(&entry.path().to_string_lossy());
        if !keep_paths.contains(&key) {
            std::fs::remove_file(entry.path())?;
            removed += 1;
        }
    }

    for entry in WalkDir::new(root_dir)
        .min_depth(1)
        .contents_first(true)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_dir() {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if is_excluded_save_dir(&lower) {
            continue;
        }
        if std::fs::read_dir(entry.path())
            .map(|mut it| it.next().is_none())
            .unwrap_or(false)
        {
            let _ = std::fs::remove_dir(entry.path());
        }
    }

    Ok(removed)
}

fn norm_fingerprint_path(raw: &str) -> String {
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn find_hinted_save_subdir(dir: &Path) -> Option<&'static str> {
    if !dir.is_dir() {
        return None;
    }
    const CANDIDATES: &[&str] = &[
        "www/save",
        "save",
        "saves",
        "savedata",
        "SaveData",
        "SaveGames",
        "data/save",
        "game/saves",
    ];
    for rel in CANDIDATES {
        let mut candidate = dir.to_path_buf();
        for seg in rel.split('/') {
            candidate.push(seg);
        }
        if candidate.is_dir() {
            return Some(rel);
        }
    }
    None
}

fn is_dangerous_system_or_steam_root(target_dir: &Path, target_key: &str) -> bool {
    let mut blocked_exact = HashSet::new();
    for env_key in [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        if let Ok(val) = std::env::var(env_key) {
            let k = norm_fingerprint_path(&val);
            if !k.is_empty() {
                blocked_exact.insert(k);
            }
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = Path::new(&profile);
        for sub in [
            p.join("Documents"),
            p.join("Saved Games"),
            p.join("Desktop"),
            p.join("Downloads"),
            p.join("Documents").join("My Games"),
        ] {
            let k = norm_fingerprint_path(&sub.to_string_lossy());
            if !k.is_empty() {
                blocked_exact.insert(k);
            }
        }
    }
    blocked_exact.insert("c:\\windows".to_string());
    blocked_exact.insert("c:\\users".to_string());

    if blocked_exact.contains(target_key) {
        return true;
    }

    if target_key.ends_with("\\steamapps")
        || target_key.ends_with("\\steamapps\\common")
        || target_key.ends_with("\\steam\\userdata")
    {
        return true;
    }

    if let (Some(parent), Some(grand)) = (
        target_dir
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str()),
        target_dir
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str()),
    ) {
        if parent.eq_ignore_ascii_case("userdata") && grand.eq_ignore_ascii_case("steam") {
            return true;
        }
    }

    false
}

pub fn validate_safe_save_target_dir(
    target_dir: &Path,
    game_install_dir: Option<&Path>,
) -> Result<(), AppError> {
    let target_key = norm_fingerprint_path(&target_dir.to_string_lossy());
    if target_key.is_empty() {
        return Err(AppError::InvalidInput("无效的存档目录路径".into()));
    }
    if target_dir.parent().is_none() {
        return Err(AppError::InvalidInput("不能将磁盘根目录设为存档目录".into()));
    }
    if is_dangerous_system_or_steam_root(target_dir, &target_key) {
        return Err(AppError::InvalidInput(
            "不能将系统目录、用户根目录或 Steam 公共根目录设为存档目录，请选择具体游戏存档子目录"
                .into(),
        ));
    }

    let mut inside_install_dir = false;
    if let Some(install) = game_install_dir {
        let install_key = norm_fingerprint_path(&install.to_string_lossy());
        if !install_key.is_empty() {
            if target_key == install_key || install_key.starts_with(&format!("{target_key}\\")) {
                let msg = match find_hinted_save_subdir(target_dir) {
                    Some(hint) => format!(
                        "不能将游戏安装根目录设为存档目录，请选择具体存档子目录（例如 {hint}）"
                    ),
                    None => "不能将游戏安装根目录设为存档目录，请选择具体的存档子目录".to_string(),
                };
                return Err(AppError::InvalidInput(msg));
            }
            inside_install_dir = target_key.starts_with(&format!("{install_key}\\"));
        }
    }

    if !target_dir.is_dir() {
        return Ok(());
    }

    let target_tail_lower = target_dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut engine_asset_dirs = 0usize;
    let mut has_index_html = false;
    let mut has_package_json = false;
    let mut has_top_exe = false;
    let mut has_unity_data_subdir = false;
    let mut has_unity_data_marker = false;
    let mut has_game_runtime_binary = false;
    let mut has_engine_dir = false;
    let mut has_binaries_dir = false;
    let mut has_content_dir = false;
    let mut has_paks_dir = false;

    if let Ok(read) = std::fs::read_dir(target_dir) {
        for entry in read.filter_map(Result::ok) {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let name_lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if ft.is_dir() {
                if matches!(
                    name_lower.as_str(),
                    "audio"
                        | "img"
                        | "images"
                        | "data"
                        | "js"
                        | "css"
                        | "fonts"
                        | "movies"
                        | "movie"
                        | "videos"
                        | "video"
                        | "locales"
                        | "localization"
                        | "paks"
                        | "managed"
                        | "il2cpp_data"
                        | "streamingassets"
                        | "monobleedingedge"
                        | "resources"
                        | "plugins"
                        | "engine"
                        | "shaders"
                        | "textures"
                        | "models"
                        | "meshes"
                        | "maps"
                        | "tilesets"
                        | "bepinex"
                        | "melonloader"
                        | "www"
                ) {
                    engine_asset_dirs += 1;
                }
                if name_lower.ends_with("_data") {
                    has_unity_data_subdir = true;
                }
                if matches!(
                    name_lower.as_str(),
                    "managed" | "il2cpp_data" | "streamingassets"
                ) {
                    has_unity_data_marker = true;
                }
                match name_lower.as_str() {
                    "engine" => has_engine_dir = true,
                    "binaries" => has_binaries_dir = true,
                    "content" => has_content_dir = true,
                    "paks" => has_paks_dir = true,
                    _ => {}
                }
            } else if ft.is_file() {
                if name_lower == "index.html" {
                    has_index_html = true;
                } else if name_lower == "package.json" {
                    has_package_json = true;
                }
                if name_lower.ends_with(".exe") {
                    has_top_exe = true;
                }
                if matches!(
                    name_lower.as_str(),
                    "globalgamemanagers" | "sharedassets0.assets" | "resources.assets" | "app.info" | "level0"
                ) {
                    has_unity_data_marker = true;
                }
                if matches!(
                    name_lower.as_str(),
                    "unityplayer.dll"
                        | "gameassembly.dll"
                        | "steam_api.dll"
                        | "steam_api64.dll"
                        | "nw.dll"
                        | "nw_elf.dll"
                        | "ffmpeg.dll"
                        | "icudtl.dat"
                        | "resources.pak"
                        | "chrome_100_percent.pak"
                        | "d3dcompiler_47.dll"
                        | "game.rgss3a"
                        | "game.rgss2a"
                        | "game.rgssad"
                        | "data.win"
                        | "globalgamemanagers"
                        | "sharedassets0.assets"
                        | "resources.assets"
                ) || (name_lower.starts_with("rgss") && name_lower.ends_with(".dll"))
                    || name_lower.ends_with(".xp3")
                    || name_lower.ends_with(".rpa")
                {
                    has_game_runtime_binary = true;
                }
            }
        }
    }

    let has_rpgmaker_web_pair = has_index_html && has_package_json;
    let target_is_unity_data_dir = target_tail_lower.ends_with("_data") && has_unity_data_marker;
    let has_unreal_sig = (has_engine_dir && (has_binaries_dir || has_content_dir))
        || (target_tail_lower == "content" && has_paks_dir);

    if engine_asset_dirs >= 2
        || (has_rpgmaker_web_pair && engine_asset_dirs >= 1)
        || (has_top_exe && has_unity_data_subdir)
        || target_is_unity_data_dir
        || has_game_runtime_binary
        || has_unreal_sig
    {
        let msg = match find_hinted_save_subdir(target_dir) {
            Some(hint) => format!(
                "所选目录疑似游戏本体或引擎资源目录（不是存档目录），为避免卡死或误删游戏文件已拦截，请选择其下的 {hint} 等具体存档目录"
            ),
            None => "所选目录疑似游戏本体或引擎资源目录（不是存档目录），为避免卡死或误删游戏文件已拦截，请改选具体的存档子目录".to_string(),
        };
        return Err(AppError::InvalidInput(msg));
    }

    let max_files = if inside_install_dir { 2000usize } else { 5000usize };
    let mut file_count = 0usize;
    for entry in WalkDir::new(target_dir)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_dir() {
                return true;
            }
            let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
            !is_excluded_save_dir(&lower)
        })
        .filter_map(Result::ok)
    {
        if entry.file_type().is_file() {
            file_count += 1;
            if file_count > max_files {
                return Err(AppError::InvalidInput(format!(
                    "所选目录包含超过 {max_files} 个文件，疑似游戏资源目录而非存档目录，已拦截以防止卡死或误删"
                )));
            }
        }
    }

    Ok(())
}

pub fn compute_paths_file_fingerprint(
    source_paths: &[String],
) -> Result<Vec<(String, String)>, AppError> {
    let mut primary = Vec::new();
    let mut fallback = Vec::new();
    for path_str in normalize_manual_save_paths(source_paths) {
        let p = Path::new(&path_str);
        if p.is_dir() {
            for file_path in collect_filtered_dir_files(p, None) {
                let path_key = norm_fingerprint_path(&file_path.to_string_lossy());
                let hash = sha256_file(&file_path)?.to_lowercase();
                primary.push((path_key, hash));
            }
        } else if p.is_file() {
            let fname_lower = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if is_always_noise_save_file(&fname_lower) {
                continue;
            }
            let path_key = norm_fingerprint_path(&p.to_string_lossy());
            let hash = sha256_file(p)?.to_lowercase();
            if is_secondary_save_file(p) {
                fallback.push((path_key, hash));
            } else {
                primary.push((path_key, hash));
            }
        }
    }
    let mut fp = if primary.is_empty() {
        fallback
    } else {
        primary
    };
    fp.sort();
    fp.dedup();
    Ok(fp)
}

fn read_snapshot_fingerprint(zip_path: &Path) -> Option<Vec<(String, String)>> {
    let file = File::open(zip_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut mf = archive.by_name("manifest.json").ok()?;
    let mut buf = String::new();
    mf.read_to_string(&mut buf).ok()?;
    let manifest: SnapshotManifest = serde_json::from_str(&buf).ok()?;

    let mut raw_all = Vec::new();
    let mut non_noise = Vec::new();
    let mut non_noise_paths = HashSet::new();

    for f in manifest.files {
        let key = norm_fingerprint_path(&f.original_path);
        let hash = f.sha256.to_lowercase();
        let fname_lower = Path::new(&f.original_path)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        raw_all.push((key.clone(), hash.clone(), fname_lower.clone()));
        if !is_always_noise_save_file(&fname_lower) {
            non_noise_paths.insert(key.clone());
            non_noise.push((key, hash, fname_lower));
        }
    }

    let mut primary = Vec::new();
    let mut fallback = Vec::new();
    for (key, hash, fname_lower) in non_noise {
        let is_backup_duplicate = [".bak", ".backup"].iter().any(|suffix| {
            fname_lower.ends_with(suffix)
                && key.len() > suffix.len()
                && non_noise_paths.contains(&key[..key.len() - suffix.len()])
        });
        if is_preserved_config_file(&fname_lower)
            || fname_lower.ends_with("_unmodified.bak")
            || is_backup_duplicate
        {
            fallback.push((key, hash));
        } else {
            primary.push((key, hash));
        }
    }

    let mut fp = if !primary.is_empty() {
        primary
    } else if !fallback.is_empty() {
        fallback
    } else {
        raw_all.into_iter().map(|(k, h, _)| (k, h)).collect()
    };
    fp.sort();
    fp.dedup();
    Some(fp)
}

pub fn has_matching_custom_snapshot_for_paths(
    conn: &Connection,
    game_id: &str,
    source_paths: &[String],
) -> bool {
    let Ok(live_fp) = compute_paths_file_fingerprint(source_paths) else {
        return false;
    };
    if live_fp.is_empty() {
        return true;
    }
    let Ok(snapshots) = db::list_save_snapshots_for_game(conn, game_id) else {
        return false;
    };
    snapshots
        .iter()
        .filter(|s| s.engine == "custom")
        .any(|s| {
            read_snapshot_fingerprint(Path::new(&s.backup_path)).as_deref()
                == Some(live_fp.as_slice())
        })
}

fn modified_unix_nanos(meta: &std::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn prune_pre_restore_safety_backups(
    safety_dir: &Path,
    max_keep: usize,
    keep_path: Option<&Path>,
) {
    if !safety_dir.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(safety_dir) else {
        return;
    };
    let keep_key = keep_path.map(|p| norm_fingerprint_path(&p.to_string_lossy()));
    let mut items: Vec<(u128, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_zip = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("zip"))
            .unwrap_or(false);
        if !path.is_file() || !is_zip {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().into_owned();
        let mtime = entry
            .metadata()
            .map(|m| modified_unix_nanos(&m))
            .unwrap_or(0);
        items.push((mtime, fname, path));
    }

    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let mut kept = 0usize;
    if let Some(ref kk) = keep_key {
        if items
            .iter()
            .any(|(_, _, p)| norm_fingerprint_path(&p.to_string_lossy()) == *kk)
        {
            kept = 1;
        }
    }

    for (_, _, path) in items {
        let is_protected = keep_key
            .as_ref()
            .map(|kk| norm_fingerprint_path(&path.to_string_lossy()) == *kk)
            .unwrap_or(false);
        if is_protected {
            continue;
        }
        if kept < max_keep {
            kept += 1;
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn create_deduped_safety_backup(
    save_backup_root: &Path,
    game_id: &str,
    source_paths: &[String],
    conn: Option<&Connection>,
) -> Result<String, AppError> {
    let existing: Vec<String> = source_paths
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && Path::new(p).exists())
        .collect();
    if existing.is_empty() {
        return Ok(String::new());
    }

    let live_fp = compute_paths_file_fingerprint(&existing)?;
    if live_fp.is_empty() {
        return Ok(String::new());
    }

    let safety_dir = save_backup_root
        .join("custom")
        .join(game_id)
        .join("_pre_restore");

    if let Some(c) = conn {
        if has_matching_custom_snapshot_for_paths(c, game_id, &existing) {
            prune_pre_restore_safety_backups(&safety_dir, MAX_PRE_RESTORE_SAFETY_BACKUPS, None);
            return Ok(String::new());
        }
    }

    if safety_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&safety_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let is_zip = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("zip"))
                    .unwrap_or(false);
                if p.is_file()
                    && is_zip
                    && read_snapshot_fingerprint(&p).as_deref() == Some(live_fp.as_slice())
                {
                    prune_pre_restore_safety_backups(
                        &safety_dir,
                        MAX_PRE_RESTORE_SAFETY_BACKUPS,
                        Some(&p),
                    );
                    return Ok(p.to_string_lossy().into_owned());
                }
            }
        }
    }

    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let short = &uuid::Uuid::new_v4().to_string()[..6];
    let safety_zip = safety_dir.join(format!("{stamp}_{short}_safety.zip"));

    package_paths_to_zip(&safety_zip, game_id, "还原前自动安全备份", &existing)?;
    prune_pre_restore_safety_backups(
        &safety_dir,
        MAX_PRE_RESTORE_SAFETY_BACKUPS,
        Some(&safety_zip),
    );
    Ok(safety_zip.to_string_lossy().into_owned())
}

pub fn import_external_save_snapshot(
    conn: &Connection,
    save_backup_root: &Path,
    input: ImportSaveSnapshotInput,
) -> Result<ImportSaveSnapshotResult, AppError> {
    let game = db::get_game(conn, &input.game_id)?;
    let source_path = PathBuf::from(input.source_path.trim());
    let raw_target_dir_str = input.target_save_dir.trim();
    if raw_target_dir_str.is_empty() {
        return Err(AppError::InvalidInput("请先指定目标存档目录".into()));
    }
    let target_dir = PathBuf::from(raw_target_dir_str);
    validate_safe_save_target_dir(&target_dir, Some(Path::new(&game.install_dir)))?;
    let target_dir_str = target_dir.to_string_lossy().into_owned();

    let stage_id = uuid::Uuid::new_v4().to_string();
    let staging_guard = TempDirGuard(std::env::temp_dir().join(format!("modvault_save_import_{stage_id}")));
    let (mut entries, from_container) = collect_import_entries(&source_path, &staging_guard.0)?;
    if entries.is_empty() {
        return Err(AppError::InvalidInput("所选来源中没有找到任何存档文件".into()));
    }

    if from_container {
        for _ in 0..6 {
            let prev_len = entries.len();
            let prev_first = entries.first().map(|(rel, _)| rel.clone());
            unwrap_save_wrapper(&mut entries, &target_dir);
            if entries.len() == prev_len
                && entries.first().map(|(rel, _)| rel.as_str()) == prev_first.as_deref()
            {
                break;
            }
        }
        if entries
            .iter()
            .any(|(rel, _)| rel.contains('/') || !is_import_companion_doc_file(rel))
        {
            entries.retain(|(rel, _)| rel.contains('/') || !is_import_companion_doc_file(rel));
        }
    }
    align_save_entries_to_target(&mut entries, &target_dir);
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut patched_steam_id = false;
    if let Some(target_uid) = sl2_patcher::resolve_target_steam_id64(&target_dir) {
        let sl2_stage_dir = staging_guard.0.join("_sl2_patched");
        for (idx, (rel, src_file)) in entries.iter_mut().enumerate() {
            let lower = rel.to_ascii_lowercase();
            if !(lower.ends_with(".sl2") || lower.ends_with(".co2")) {
                continue;
            }
            let Ok(mut bytes) = std::fs::read(&*src_file) else {
                continue;
            };
            let local_ref = std::fs::read(target_dir.join(rel.as_str())).ok();
            if sl2_patcher::patch_bnd4_sl2_steam_id(&mut bytes, target_uid, local_ref.as_deref())
                .is_some()
            {
                std::fs::create_dir_all(&sl2_stage_dir)?;
                let staged_file = sl2_stage_dir.join(format!("patched_{idx}.sl2"));
                std::fs::write(&staged_file, &bytes)?;
                *src_file = staged_file;
                patched_steam_id = true;
            }
        }
    }

    let clean_label = if input.label.trim().is_empty() {
        source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("导入快照")
            .to_string()
    } else {
        input.label.trim().to_string()
    };

    let snap_id = uuid::Uuid::new_v4().to_string();
    let short_id = &snap_id[..8];
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let zip_path = save_backup_root
        .join("custom")
        .join(&game.id)
        .join(format!("{stamp}_{short_id}.zip"));

    let portable_env = PortableEnv::for_conn_game(conn, &game.id);
    let (file_count, total_bytes) = package_mapped_entries_to_zip(
        &zip_path,
        &game.id,
        &clean_label,
        &target_dir_str,
        &entries,
        from_container,
        Some(&portable_env),
    )?;

    let snap_ts = chrono::Utc::now().timestamp();
    let snapshot = match record_custom_snapshot_in_db(
        conn,
        &game.id,
        &snap_id,
        &clean_label,
        &zip_path,
        file_count,
        total_bytes,
        snap_ts,
    ) {
        Ok(s) => s,
        Err(err) => {
            let _ = std::fs::remove_file(&zip_path);
            return Err(err);
        }
    };

    let mut applied_files = 0usize;
    if input.apply_now {
        if dir_has_non_ignored_files(&target_dir) {
            let _ = create_deduped_safety_backup(
                save_backup_root,
                &game.id,
                &[target_dir_str.clone()],
                Some(conn),
            )?;
        }
        // Stage and verify all source files first before modifying or pruning target_dir.
        let mut verified_copies: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(entries.len());
        let apply_stage = staging_guard.0.join("_apply_verify");
        std::fs::create_dir_all(&apply_stage)?;
        for (idx, (rel, src_file)) in entries.iter().enumerate() {
            if !src_file.is_file() {
                return Err(AppError::NotFound(format!(
                    "待导入存档文件缺失: {}",
                    src_file.display()
                )));
            }
            let staged_file = apply_stage.join(format!("item_{idx}.bin"));
            std::fs::copy(src_file, &staged_file)?;
            let dest = join_safe_rel(&target_dir, rel)?;
            verified_copies.push((staged_file, dest));
        }

        std::fs::create_dir_all(&target_dir)?;
        for (staged_file, dest) in &verified_copies {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(staged_file, dest)?;
            applied_files += 1;
        }
        if from_container {
            let keep_paths: HashSet<String> = verified_copies
                .iter()
                .map(|(_, dest)| norm_fingerprint_path(&dest.to_string_lossy()))
                .collect();
            clean_extra_files_in_dir(&target_dir, &keep_paths)?;
        }
    }

    Ok(ImportSaveSnapshotResult {
        snapshot,
        pre_apply_backup: None,
        applied_files,
        patched_steam_id,
    })
}

pub fn create_custom_snapshot(
    conn: &Connection,
    save_backup_root: &Path,
    game_id: &str,
    label: &str,
    fallback_paths: Option<Vec<String>>,
) -> Result<SaveSnapshot, AppError> {
    create_custom_snapshot_with_files(conn, save_backup_root, game_id, label, fallback_paths, None)
}

pub fn create_custom_snapshot_with_files(
    conn: &Connection,
    save_backup_root: &Path,
    game_id: &str,
    label: &str,
    fallback_paths: Option<Vec<String>>,
    selected_files: Option<Vec<String>>,
) -> Result<SaveSnapshot, AppError> {
    let game = db::get_game(conn, game_id)?;

    let picked_files: Option<Vec<String>> = match selected_files {
        Some(raw_files) => {
            let mut seen = HashSet::new();
            let mut files = Vec::new();
            for raw in raw_files {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let p = Path::new(trimmed);
                if p.is_file() && seen.insert(norm_fingerprint_path(trimmed)) {
                    files.push(trimmed.to_string());
                }
            }
            if files.is_empty() {
                return Err(AppError::InvalidInput("请至少选择一个有效的存档文件".into()));
            }
            Some(files)
        }
        None => None,
    };

    let (source_paths, clean_extra_files) = match picked_files {
        Some(files) => (files, false),
        None => {
            let dirs = if !game.custom_save_paths.is_empty() {
                let mut effective = normalize_manual_save_paths(&game.custom_save_paths);
                effective.truncate(1);
                effective
            } else if let Some(paths) = fallback_paths.filter(|p| !p.is_empty()) {
                normalize_manual_save_paths(&paths)
            } else {
                return Err(AppError::InvalidInput(
                    "未检测到可用存档目录，请先指定存档目录".into(),
                ));
            };
            let install_path = Path::new(&game.install_dir);
            for dir in &dirs {
                let p = Path::new(dir);
                if p.is_dir() {
                    validate_safe_save_target_dir(p, Some(install_path))?;
                }
            }
            (dirs, true)
        }
    };

    let snap_id = uuid::Uuid::new_v4().to_string();
    let short_id = &snap_id[..8];
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let clean_label = if label.trim().is_empty() {
        "手动快照"
    } else {
        label.trim()
    };

    let zip_path = save_backup_root
        .join("custom")
        .join(&game.id)
        .join(format!("{stamp}_{short_id}.zip"));

    let portable_env = PortableEnv::for_conn_game(conn, &game.id);
    let (file_count, total_bytes) = package_paths_to_zip_with_clean(
        &zip_path,
        &game.id,
        clean_label,
        &source_paths,
        clean_extra_files,
        Some(&portable_env),
    )?;

    let now = chrono::Utc::now().timestamp();
    match record_custom_snapshot_in_db(
        conn,
        &game.id,
        &snap_id,
        clean_label,
        &zip_path,
        file_count,
        total_bytes,
        now,
    ) {
        Ok(s) => Ok(s),
        Err(err) => {
            let _ = std::fs::remove_file(&zip_path);
            Err(err)
        }
    }
}

pub fn restore_custom_snapshot(
    conn: &Connection,
    save_backup_root: &Path,
    snapshot_id: &str,
) -> Result<RestoreResult, AppError> {
    restore_custom_snapshot_with_env(conn, save_backup_root, snapshot_id, None)
}

pub fn restore_custom_snapshot_with_env(
    conn: &Connection,
    save_backup_root: &Path,
    snapshot_id: &str,
    env_override: Option<&PortableEnv>,
) -> Result<RestoreResult, AppError> {
    let (game_id, engine, backup_path_str): (String, String, String) = conn
        .query_row(
            "SELECT game_id, engine, backup_path FROM save_snapshots WHERE id = ?1",
            params![snapshot_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("未找到存档快照: {snapshot_id}")))?;

    if engine != "custom" {
        return Err(AppError::InvalidInput(
            "暂不支持还原旧版外部引擎快照".into(),
        ));
    }

    let zip_path = db::resolve_stored_path(save_backup_root, &backup_path_str);
    if !zip_path.is_file() {
        return Err(AppError::NotFound(format!(
            "快照文件不存在: {}",
            zip_path.display()
        )));
    }

    let file = File::open(&zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

    let manifest: SnapshotManifest = {
        let mut mf = archive.by_name("manifest.json")?;
        let mut buf = String::new();
        mf.read_to_string(&mut buf)?;
        serde_json::from_str(&buf).map_err(|e| AppError::Other(e.to_string()))?
    };

    let sys_env = PortableEnv::for_conn_game(conn, &game_id);
    let env = env_override.unwrap_or(&sys_env);
    let install_dir_opt = env
        .game_install_dir
        .clone()
        .or_else(|| db::get_game(conn, &game_id).ok().map(|g| PathBuf::from(g.install_dir)));

    let mut resolved_roots: std::collections::HashMap<usize, (PathBuf, bool)> =
        std::collections::HashMap::new();
    for root in &manifest.roots {
        resolved_roots.insert(
            root.index,
            (PathBuf::from(&root.original_path), root.is_dir),
        );
    }
    if manifest.version >= 2 && !manifest.portable_roots.is_empty() {
        for pr in &manifest.portable_roots {
            if let Some(resolved) = resolve_portable_root(pr, env) {
                resolved_roots.insert(pr.index, (resolved, pr.is_dir));
            } else if pr.rel_path.contains("<STEAM_ID64>") {
                return Err(AppError::InvalidInput(
                    "未能定位本机对应的 Steam 用户存档目录，请先运行一次游戏或手动指定存档目录后再恢复"
                        .into(),
                ));
            }
        }
    }

    let mut resolved_dir_paths: Vec<PathBuf> = Vec::new();
    let mut all_resolved_paths: Vec<String> = Vec::new();
    for (resolved, is_dir) in resolved_roots.values() {
        if *is_dir {
            validate_safe_save_target_dir(resolved, install_dir_opt.as_deref())?;
            resolved_dir_paths.push(resolved.clone());
        }
        all_resolved_paths.push(resolved.to_string_lossy().into_owned());
    }

    let mut dest_pairs: Vec<(usize, PathBuf)> = Vec::with_capacity(manifest.files.len());
    for (idx, item) in manifest.files.iter().enumerate() {
        let dest = if let Some(root_idx) = item.root_index {
            if let Some((root_path, is_dir)) = resolved_roots.get(&root_idx) {
                if *is_dir {
                    let rel = item
                        .rel_in_root
                        .as_deref()
                        .or_else(|| {
                            let prefix = format!("files/{root_idx}/");
                            item.archive_path.strip_prefix(&prefix)
                        })
                        .ok_or_else(|| AppError::InvalidInput("快照清单缺少相对路径".into()))?;
                    join_safe_rel(root_path, rel)?
                } else {
                    root_path.clone()
                }
            } else {
                PathBuf::from(&item.original_path)
            }
        } else {
            PathBuf::from(&item.original_path)
        };
        dest_pairs.push((idx, dest));
    }

    // 1. Extract & verify ALL archive entries into a staging directory BEFORE touching live saves!
    let stage_guard = TempDirGuard(
        std::env::temp_dir().join(format!("modvault_save_import_rst_{}", uuid::Uuid::new_v4())),
    );
    std::fs::create_dir_all(&stage_guard.0)?;
    let mut staged_transfers: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(dest_pairs.len());
    for (seq, (idx, dest)) in dest_pairs.iter().enumerate() {
        let item = &manifest.files[*idx];
        let mut entry = archive.by_name(&item.archive_path)?;
        let staged_path = stage_guard.0.join(format!("f_{seq}.bin"));
        let fname_lower = dest
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if (fname_lower.ends_with(".sl2") || fname_lower.ends_with(".co2"))
            && dest
                .parent()
                .and_then(sl2_patcher::resolve_target_steam_id64)
                .is_some()
        {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            if let Some(uid) = dest.parent().and_then(sl2_patcher::resolve_target_steam_id64) {
                let local_ref = std::fs::read(dest).ok();
                let _ = sl2_patcher::patch_bnd4_sl2_steam_id(
                    &mut bytes,
                    uid,
                    local_ref.as_deref(),
                );
            }
            std::fs::write(&staged_path, &bytes)?;
        } else {
            let mut out = File::create(&staged_path)?;
            io::copy(&mut entry, &mut out)?;
        }
        staged_transfers.push((staged_path, dest.clone()));
    }

    // 2. Automatic silent pre-restore safety backup (deduped + rolling max 3); abort if backup fails
    let existing_roots: Vec<String> = all_resolved_paths
        .into_iter()
        .filter(|p| Path::new(p).exists())
        .collect();

    let safety_backup_path =
        create_deduped_safety_backup(save_backup_root, &game_id, &existing_roots, Some(conn))?;

    // 3. Deploy verified staged files into live locations, then clean extras last
    let mut restored_files = 0usize;
    for (staged_path, dest) in &staged_transfers {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(staged_path, dest)?;
        restored_files += 1;
    }

    if manifest.clean_extra_files {
        let keep_paths: HashSet<String> = dest_pairs
            .iter()
            .map(|(_, d)| norm_fingerprint_path(&d.to_string_lossy()))
            .collect();
        for dir_path in &resolved_dir_paths {
            clean_extra_files_in_dir(dir_path, &keep_paths)?;
        }
    }

    Ok(RestoreResult {
        restored_files,
        safety_backup_path,
    })
}

pub fn upgrade_snapshot_zip_to_v2(
    src_zip: &Path,
    dst_zip: &Path,
    env: &PortableEnv,
) -> Result<(), AppError> {
    if let Some(parent) = dst_zip.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::open(src_zip)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut manifest: SnapshotManifest = {
        let mut mf = archive.by_name("manifest.json")?;
        let mut buf = String::new();
        mf.read_to_string(&mut buf)?;
        serde_json::from_str(&buf).map_err(|e| AppError::Other(e.to_string()))?
    };

    if manifest.version >= 2 && !manifest.portable_roots.is_empty() {
        drop(archive);
        let tmp = dst_zip.with_extension(format!("zip.modvault_tmp_{}", uuid::Uuid::new_v4()));
        let mut guard = TempFileGuard::new(tmp.clone());
        std::fs::copy(src_zip, &tmp)?;
        atomic_replace_file(&tmp, dst_zip)?;
        guard.disarm();
        return Ok(());
    }

    let mut root_lookup: Vec<(usize, PathBuf, bool)> = Vec::new();
    manifest.portable_roots.clear();
    for r in &manifest.roots {
        let rp = PathBuf::from(&r.original_path);
        manifest
            .portable_roots
            .push(encode_portable_root(r.index, &rp, r.is_dir, env));
        root_lookup.push((r.index, rp, r.is_dir));
    }

    for f in &mut manifest.files {
        if f.root_index.is_some() {
            continue;
        }
        if let Some(rest) = f.archive_path.strip_prefix("files/") {
            if let Some((idx_str, tail)) = rest.split_once('/') {
                if let Ok(idx) = idx_str.parse::<usize>() {
                    f.root_index = Some(idx);
                    if let Some((_, _, is_dir)) = root_lookup.iter().find(|(i, _, _)| *i == idx) {
                        if *is_dir {
                            f.rel_in_root = Some(tail.replace('\\', "/"));
                        }
                    }
                    continue;
                }
            }
        }
    }
    manifest.version = 2;

    let tmp = dst_zip.with_extension(format!("zip.modvault_tmp_{}", uuid::Uuid::new_v4()));
    let mut guard = TempFileGuard::new(tmp.clone());
    {
        let out_file = File::create(&tmp)?;
        let mut writer = zip::ZipWriter::new(out_file);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name().to_string();
            if name == "manifest.json" || entry.is_dir() {
                continue;
            }
            writer.start_file(&name, opts)?;
            io::copy(&mut entry, &mut writer)?;
        }
        let mjson = serde_json::to_string_pretty(&manifest)
            .map_err(|e| AppError::Other(e.to_string()))?;
        writer.start_file("manifest.json", opts)?;
        writer.write_all(mjson.as_bytes())?;
        writer.finish()?;
    }
    atomic_replace_file(&tmp, dst_zip)?;
    guard.disarm();
    Ok(())
}

pub fn read_snapshot_manifest_summary(zip_path: &Path) -> Option<(String, i64, usize, u64, String)> {
    let file = File::open(zip_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut mf = archive.by_name("manifest.json").ok()?;
    let mut buf = String::new();
    mf.read_to_string(&mut buf).ok()?;
    let manifest: SnapshotManifest = serde_json::from_str(&buf).ok()?;
    let fp = compute_manifest_content_fingerprint(&manifest);
    let total_bytes: u64 = manifest.files.iter().map(|f| f.size_bytes).sum();
    Some((
        manifest.label,
        manifest.created_at,
        manifest.files.len(),
        total_bytes,
        fp,
    ))
}

fn compute_manifest_content_fingerprint(manifest: &SnapshotManifest) -> String {
    use sha2::{Digest, Sha256};
    let mut pairs: Vec<(String, String)> = manifest
        .files
        .iter()
        .map(|f| {
            let key = f
                .rel_in_root
                .clone()
                .unwrap_or_else(|| {
                    f.archive_path
                        .strip_prefix("files/")
                        .and_then(|r| r.split_once('/').map(|(_, tail)| tail.to_string()))
                        .unwrap_or_else(|| f.archive_path.clone())
                })
                .replace('\\', "/")
                .to_ascii_lowercase();
            (key, f.sha256.to_ascii_lowercase())
        })
        .collect();
    pairs.sort();
    let mut hasher = Sha256::new();
    for (k, h) in pairs {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(h.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

pub fn compute_snapshot_content_fingerprint(zip_path: &Path) -> Option<String> {
    let file = File::open(zip_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut mf = archive.by_name("manifest.json").ok()?;
    let mut buf = String::new();
    mf.read_to_string(&mut buf).ok()?;
    let manifest: SnapshotManifest = serde_json::from_str(&buf).ok()?;
    Some(compute_manifest_content_fingerprint(&manifest))
}

pub fn delete_snapshot(conn: &Connection, snapshot_id: &str) -> Result<(), AppError> {
    let info: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT s.game_id, s.engine, s.backup_path, s.content_fingerprint
             FROM save_snapshots s WHERE s.id = ?1",
            params![snapshot_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;

    let Some((game_id, engine, backup_path, cached_fp)) = info else {
        return Err(AppError::NotFound(format!("未找到存档快照: {snapshot_id}")));
    };

    let fp = if !cached_fp.trim().is_empty() {
        cached_fp
    } else if engine == "custom" {
        let p = Path::new(&backup_path);
        if p.is_file() {
            compute_snapshot_content_fingerprint(p).unwrap_or_default()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    if engine == "custom" {
        let p = Path::new(&backup_path);
        if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
        if let Some(parent) = p.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
    conn.execute("DELETE FROM save_snapshots WHERE id = ?1", params![snapshot_id])?;
    if !fp.is_empty() {
        if let Ok(game) = db::get_game(conn, &game_id) {
            let _ = db::record_sync_tombstone(conn, &game.sync_key, "save", &fp);
        }
    }
    Ok(())
}

pub fn delete_all_game_save_files(save_backup_root: &Path, game_id: &str) {
    let game_save_dir = save_backup_root.join("custom").join(game_id);
    if game_save_dir.exists() {
        let _ = std::fs::remove_dir_all(&game_save_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn custom_snapshot_restores_and_creates_pre_restore_safety_backup() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("Galgame");
        let save_dir = game_dir.join("savedata");
        std::fs::create_dir_all(&save_dir).unwrap();

        let slot1 = save_dir.join("slot1.sav");
        std::fs::write(&slot1, b"PROGRESS_CHAPTER_5").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(
            &conn,
            "Galgame",
            &game_dir.to_string_lossy(),
            vec![save_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        let suggestions = suggest_custom_save_paths(&game_dir);
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].file_count, 1);

        let snap =
            create_custom_snapshot(&conn, &save_root, &game.id, "第五章存档", None).unwrap();
        assert_eq!(snap.file_count, 1);
        assert!(Path::new(&snap.backup_path).is_file());

        // Overwrite active save and add an extra file that did not exist in snapshot
        std::fs::write(&slot1, b"CORRUPTED_OR_NEW_RUN").unwrap();
        let extra_slot2 = save_dir.join("slot2.sav");
        std::fs::write(&extra_slot2, b"EXTRA_SLOT_2").unwrap();

        let res = restore_custom_snapshot(&conn, &save_root, &snap.id).unwrap();
        assert_eq!(res.restored_files, 1);
        assert!(!res.safety_backup_path.is_empty());
        assert!(Path::new(&res.safety_backup_path).is_file());
        assert_eq!(std::fs::read(&slot1).unwrap(), b"PROGRESS_CHAPTER_5");
        assert!(!extra_slot2.exists());

        // Legacy v1 manifests without cleanExtraFiles must default to true
        let legacy_json = r#"{
            "version": 1,
            "gameId": "g",
            "label": "legacy",
            "createdAt": 1,
            "roots": [],
            "files": []
        }"#;
        let parsed: SnapshotManifest = serde_json::from_str(legacy_json).unwrap();
        assert!(parsed.clean_extra_files);
    }

    #[test]
    fn live_save_scanner_finds_steam_userdata_and_game_savedata() {
        let tmp = tempdir().unwrap();
        let steam_root = tmp.path().join("Steam");
        let steam_remote = steam_root
            .join("userdata")
            .join("12345678")
            .join("2109460")
            .join("remote");
        std::fs::create_dir_all(&steam_remote).unwrap();
        std::fs::write(steam_remote.join("cloud_slot.sav"), b"CLOUD_SAVE_DATA").unwrap();

        let game_dir = tmp.path().join("TestGame");
        let local_save = game_dir.join("savedata");
        std::fs::create_dir_all(&local_save).unwrap();
        std::fs::write(local_save.join("auto01.dat"), b"LOCAL_SAVE").unwrap();

        let game = Game {
            id: "g1".into(),
            name: "Test Game".into(),
            source: "steam".into(),
            steam_app_id: Some("2109460".into()),
            sync_key: "steam_2109460".into(),
            sync_patch_policy: "inherit".into(),
            install_dir: game_dir.to_string_lossy().into_owned(),
            dir_exists: true,
            cover_path: None,
            custom_save_paths: vec![],
            ignored_save_paths: vec![],
            custom_launch_path: String::new(),
            custom_launch_args: String::new(),
            has_anti_cheat: false,
            hidden: false,
            in_workspace: true,
            group_name: String::new(),
            created_at: 0,
            patch_count: 0,
            enabled_patch_count: 0,
            snapshot_count: 0,
        };

        let result = scan_live_saves_with_env(&game, Some(&steam_root), None, None, None);
        assert_eq!(result.roots.len(), 2);
        assert_eq!(result.total_files, 2);
        assert_eq!(result.roots[0].source, "game_dir");
        assert_eq!(result.roots[1].source, "steam_userdata");
        assert!(result.files.iter().any(|f| f.name == "cloud_slot.sav"));
        assert!(result.files.iter().any(|f| f.name == "auto01.dat"));
    }

    #[test]
    fn live_save_scanner_detects_unity_app_info_and_exe_tokens() {
        let tmp = tempdir().unwrap();

        // 1. Unity game with Chinese title & generic "GAME" directory
        let unity_game_dir = tmp.path().join("夏色四叶草").join("GAME");
        std::fs::create_dir_all(unity_game_dir.join("SummerClover_Data")).unwrap();
        std::fs::write(unity_game_dir.join("SummerClover.exe"), b"EXE").unwrap();
        std::fs::write(
            unity_game_dir.join("SummerClover_Data").join("app.info"),
            b"Connection\nSummerClover\n",
        )
        .unwrap();

        let profile_dir = tmp.path().join("UserProfile");
        let unity_saves = profile_dir
            .join("AppData")
            .join("LocalLow")
            .join("Connection")
            .join("SummerClover")
            .join("Data")
            .join("Saves");
        std::fs::create_dir_all(&unity_saves).unwrap();
        std::fs::write(unity_saves.join("GameSave001.nson"), b"SAVE_1").unwrap();
        std::fs::write(unity_saves.join("Settings.json"), b"{}").unwrap();
        std::fs::write(
            profile_dir
                .join("AppData")
                .join("LocalLow")
                .join("Connection")
                .join("SummerClover")
                .join("Player.log"),
            b"LOG",
        )
        .unwrap();

        let unity_game = Game {
            id: "g-unity".into(),
            name: "夏色四叶草".into(),
            source: "manual".into(),
            steam_app_id: None,
            sync_key: "custom_unity_1".into(),
            sync_patch_policy: "inherit".into(),
            install_dir: unity_game_dir.to_string_lossy().into_owned(),
            dir_exists: true,
            cover_path: None,
            custom_save_paths: vec![],
            ignored_save_paths: vec![],
            custom_launch_path: String::new(),
            custom_launch_args: String::new(),
            has_anti_cheat: false,
            hidden: false,
            in_workspace: true,
            group_name: String::new(),
            created_at: 0,
            patch_count: 0,
            enabled_patch_count: 0,
            snapshot_count: 0,
        };

        let unity_res = scan_live_saves_with_env(
            &unity_game,
            None,
            None,
            None,
            Some(&profile_dir),
        );
        assert_eq!(unity_res.roots.len(), 1);
        assert_eq!(unity_res.roots[0].label, "Unity 存档 (Connection/SummerClover)");
        assert!(unity_res.roots[0].path.ends_with("Saves"));
        assert_eq!(unity_res.total_files, 1);
        assert_eq!(unity_res.files[0].name, "GameSave001.nson");
        assert!(!unity_res.files.iter().any(|f| f.name == "Player.log"));
        assert!(!unity_res.files.iter().any(|f| f.name == "Settings.json"));

        // 2. Non-Unity localized game matched by main .exe stem
        let vn_game_dir = tmp.path().join("LocalizedTitle").join("GAME");
        std::fs::create_dir_all(&vn_game_dir).unwrap();
        std::fs::write(vn_game_dir.join("MyVisualNovel.exe"), b"EXE").unwrap();

        let roaming_dir = tmp.path().join("Roaming");
        std::fs::create_dir_all(roaming_dir.join("MyVisualNovel")).unwrap();
        std::fs::write(roaming_dir.join("MyVisualNovel").join("save01.dat"), b"DAT").unwrap();

        let vn_game = Game {
            id: "g-vn".into(),
            name: "中文译名".into(),
            source: "manual".into(),
            steam_app_id: None,
            sync_key: "custom_vn_1".into(),
            sync_patch_policy: "inherit".into(),
            install_dir: vn_game_dir.to_string_lossy().into_owned(),
            dir_exists: true,
            cover_path: None,
            custom_save_paths: vec![],
            ignored_save_paths: vec![],
            custom_launch_path: String::new(),
            custom_launch_args: String::new(),
            has_anti_cheat: false,
            hidden: false,
            in_workspace: true,
            group_name: String::new(),
            created_at: 0,
            patch_count: 0,
            enabled_patch_count: 0,
            snapshot_count: 0,
        };

        let vn_res = scan_live_saves_with_env(&vn_game, None, Some(&roaming_dir), None, None);
        assert_eq!(vn_res.roots.len(), 1);
        assert_eq!(vn_res.total_files, 1);
        assert_eq!(vn_res.files[0].name, "save01.dat");

        // 3. Unity game with SteamID3 numeric subfolder (Silksong style: Player.log at root + 1616173957/user1.dat)
        let silksong_game_dir = tmp.path().join("Hollow Knight Silksong");
        std::fs::create_dir_all(silksong_game_dir.join("Hollow Knight Silksong_Data")).unwrap();
        std::fs::write(
            silksong_game_dir
                .join("Hollow Knight Silksong_Data")
                .join("app.info"),
            b"Team Cherry\nHollow Knight Silksong\n",
        )
        .unwrap();

        let silksong_root = profile_dir
            .join("AppData")
            .join("LocalLow")
            .join("Team Cherry")
            .join("Hollow Knight Silksong");
        let silksong_uid_dir = silksong_root.join("1616173957");
        std::fs::create_dir_all(&silksong_uid_dir).unwrap();
        std::fs::write(silksong_root.join("Player.log"), b"LOG").unwrap();
        std::fs::write(silksong_root.join("Player-prev.log"), b"PREV_LOG").unwrap();
        std::fs::write(silksong_root.join("steam_autocloud.vdf"), b"VDF").unwrap();
        std::fs::write(silksong_uid_dir.join("user1.dat"), b"SILKSONG_SLOT_1").unwrap();

        let resolved_targets = resolve_unity_save_targets(&silksong_game_dir, &profile_dir);
        assert_eq!(resolved_targets.len(), 1);
        assert_eq!(resolved_targets[0].0, silksong_uid_dir);

        let silksong_game = Game {
            id: "g-silksong".into(),
            name: "Hollow Knight: Silksong".into(),
            source: "steam".into(),
            steam_app_id: Some("1030300".into()),
            sync_key: "steam_1030300".into(),
            sync_patch_policy: "inherit".into(),
            install_dir: silksong_game_dir.to_string_lossy().into_owned(),
            dir_exists: true,
            cover_path: None,
            custom_save_paths: vec![],
            ignored_save_paths: vec![],
            custom_launch_path: String::new(),
            custom_launch_args: String::new(),
            has_anti_cheat: false,
            hidden: false,
            in_workspace: true,
            group_name: String::new(),
            created_at: 0,
            patch_count: 0,
            enabled_patch_count: 0,
            snapshot_count: 0,
        };
        let silksong_res = scan_live_saves_with_env(
            &silksong_game,
            None,
            None,
            None,
            Some(&profile_dir),
        );
        assert_eq!(silksong_res.roots.len(), 1);
        assert_eq!(PathBuf::from(&silksong_res.roots[0].path), silksong_uid_dir);
        assert_eq!(silksong_res.total_files, 1);
        assert_eq!(silksong_res.files[0].name, "user1.dat");
    }

    #[test]
    fn import_external_save_snapshot_unwraps_and_applies_with_safety_backup() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("SummerGame");
        let live_save_dir = tmp.path().join("LocalLow").join("Connection").join("SummerClover").join("Data").join("Saves");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(&live_save_dir).unwrap();
        std::fs::write(live_save_dir.join("GameSave001.nson"), b"OLD_PROGRESS").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(&conn, "夏色四叶草", &game_dir.to_string_lossy(), vec![]).unwrap();

        // 1. Import external .zip with wrapper `Saves/` into `.../Data/Saves` with apply_now = true
        let cg_zip = tmp.path().join("全CG存档.zip");
        {
            let f = File::create(&cg_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("Saves/GameSave001.nson", opts).unwrap();
            w.write_all(b"ALL_CG_DATA").unwrap();
            w.start_file("Saves/GlobalSave.nson", opts).unwrap();
            w.write_all(b"ALL_CG_GLOBAL").unwrap();
            w.finish().unwrap();
        }

        let res = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: cg_zip.to_string_lossy().into_owned(),
                target_save_dir: live_save_dir.to_string_lossy().into_owned(),
                label: "全CG".into(),
                apply_now: true,
            },
        )
        .unwrap();

        assert_eq!(res.snapshot.label, "全CG");
        assert_eq!(res.snapshot.file_count, 2);
        assert_eq!(res.applied_files, 2);
        assert!(res.pre_apply_backup.is_none());

        let visible_snaps = db::list_save_snapshots_for_game(&conn, &game.id).unwrap();
        assert_eq!(visible_snaps.len(), 1);
        assert_eq!(visible_snaps[0].label, "全CG");

        // Silent _pre_restore backup captured OLD_PROGRESS before overwrite
        let safety_dir = save_root.join("custom").join(&game.id).join("_pre_restore");
        let safety_zips: Vec<PathBuf> = std::fs::read_dir(&safety_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(safety_zips.len(), 1);
        let silent_backup_zip = safety_zips[0].clone();

        // Wrapper `Saves/` stripped so files applied directly inside `live_save_dir`
        assert_eq!(std::fs::read(live_save_dir.join("GameSave001.nson")).unwrap(), b"ALL_CG_DATA");
        assert_eq!(std::fs::read(live_save_dir.join("GlobalSave.nson")).unwrap(), b"ALL_CG_GLOBAL");
        assert!(!live_save_dir.join("Saves").exists());

        // Restoring the silent _pre_restore archive recovers OLD_PROGRESS
        {
            let f = File::open(&silent_backup_zip).unwrap();
            let mut ar = zip::ZipArchive::new(f).unwrap();
            let mut old_entry = ar.by_name("files/0/GameSave001.nson").unwrap();
            let mut buf = Vec::new();
            old_entry.read_to_end(&mut buf).unwrap();
            assert_eq!(buf, b"OLD_PROGRESS");
        }

        // 2. Import standalone file with apply_now = false -> only stores snapshot without modifying target
        let single_file = tmp.path().join("ER0000.sl2");
        std::fs::write(&single_file, b"ELDEN_SAVE_FILE").unwrap();
        let res2 = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: single_file.to_string_lossy().into_owned(),
                target_save_dir: live_save_dir.to_string_lossy().into_owned(),
                label: "单文件导入".into(),
                apply_now: false,
            },
        )
        .unwrap();
        assert_eq!(res2.applied_files, 0);
        assert!(res2.pre_apply_backup.is_none());
        assert!(!live_save_dir.join("ER0000.sl2").exists());

        // Subsequent restore writes the imported single file without wiping sibling GameSave001.nson
        let restore2 = restore_custom_snapshot(&conn, &save_root, &res2.snapshot.id).unwrap();
        // Live dir currently matched "全CG" snapshot, so no new _pre_restore duplicate needed
        assert!(restore2.safety_backup_path.is_empty());
        assert_eq!(std::fs::read(live_save_dir.join("ER0000.sl2")).unwrap(), b"ELDEN_SAVE_FILE");
        assert!(live_save_dir.join("GameSave001.nson").exists());

        // 3. Re-apply an existing state with apply_now = true:
        // restoring "全CG" automatically deletes extra ER0000.sl2 so live_save_dir matches "全CG" cleanly
        let restore3 = restore_custom_snapshot(&conn, &save_root, &res.snapshot.id).unwrap();
        assert!(!restore3.safety_backup_path.is_empty());
        assert!(!live_save_dir.join("ER0000.sl2").exists());

        let another_zip = tmp.path().join("另一份存档.zip");
        {
            let f = File::create(&another_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("GameSave001.nson", opts).unwrap();
            w.write_all(b"ANOTHER_SAVE").unwrap();
            w.finish().unwrap();
        }
        let res3 = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: another_zip.to_string_lossy().into_owned(),
                target_save_dir: live_save_dir.to_string_lossy().into_owned(),
                label: "无新变化导入".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert!(res3.pre_apply_backup.is_none());
        assert!(!live_save_dir.join("GlobalSave.nson").exists());

        // 4. Modify live save so it no longer matches any snapshot, then import with apply_now = true
        // -> stays clean in DB (no "替换前备份"), silently records safety backup in _pre_restore
        std::fs::write(live_save_dir.join("GameSave001.nson"), b"UNSAVED_NEW_PROGRESS").unwrap();
        let before_count = std::fs::read_dir(&safety_dir).unwrap().count();
        let res4 = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: cg_zip.to_string_lossy().into_owned(),
                target_save_dir: live_save_dir.to_string_lossy().into_owned(),
                label: "覆盖未备份进度".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert!(res4.pre_apply_backup.is_none());
        assert_eq!(std::fs::read_dir(&safety_dir).unwrap().count(), before_count + 1);
        assert!(
            db::list_save_snapshots_for_game(&conn, &game.id)
                .unwrap()
                .iter()
                .all(|s| s.label != "替换前备份")
        );

        // 5. Preserved config files (e.g. Settings.json) survive container import & restore
        std::fs::write(live_save_dir.join("Settings.json"), br#"{"SelectedLocale":"zh-CN"}"#).unwrap();
        restore_custom_snapshot(&conn, &save_root, &res.snapshot.id).unwrap();
        assert_eq!(
            std::fs::read(live_save_dir.join("Settings.json")).unwrap(),
            br#"{"SelectedLocale":"zh-CN"}"#
        );
    }

    #[test]
    fn import_external_save_aligns_steam_id_subfolder_for_sekiro_style_saves() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("Sekiro");
        let save_root = tmp.path().join("saves");
        let roamed_sekiro = tmp.path().join("RoamingSekiro");
        let local_uid_dir = roamed_sekiro.join("76561198000000001");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(&local_uid_dir).unwrap();

        std::fs::write(roamed_sekiro.join("GraphicsConfig.xml"), b"<config />").unwrap();
        std::fs::write(local_uid_dir.join("S0000.sl2"), b"MY_ORIGINAL_SEKIRO_SAVE").unwrap();

        let game = db::insert_manual_game(
            &conn,
            "Sekiro",
            &game_dir.to_string_lossy(),
            vec![roamed_sekiro.to_string_lossy().into_owned()],
        )
        .unwrap();

        // Case 1: Zip containing nested wrapper + foreign SteamID folder remaps to local SteamID folder
        let foreign_zip = tmp.path().join("全成就存档.zip");
        {
            let f = File::create(&foreign_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("Sekiro全成就/76561198999999999/S0000.sl2", opts)
                .unwrap();
            w.write_all(b"FOREIGN_ALL_ACHIEVEMENTS_SL2").unwrap();
            w.finish().unwrap();
        }

        let res1 = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: foreign_zip.to_string_lossy().into_owned(),
                target_save_dir: roamed_sekiro.to_string_lossy().into_owned(),
                label: "全成就".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert_eq!(res1.applied_files, 1);
        assert!(res1.pre_apply_backup.is_none());
        assert_eq!(
            std::fs::read_dir(save_root.join("custom").join(&game.id).join("_pre_restore"))
                .unwrap()
                .count(),
            1
        );
        assert_eq!(
            std::fs::read(local_uid_dir.join("S0000.sl2")).unwrap(),
            b"FOREIGN_ALL_ACHIEVEMENTS_SL2"
        );
        assert!(!roamed_sekiro.join("76561198999999999").exists());
        assert_eq!(
            std::fs::read(roamed_sekiro.join("GraphicsConfig.xml")).unwrap(),
            b"<config />"
        );

        // Case 2: Bare S0000.sl2 file lands inside local SteamID subfolder rather than root
        let bare_sl2 = tmp.path().join("S0000.sl2");
        std::fs::write(&bare_sl2, b"BARE_SINGLE_SL2").unwrap();
        let res2 = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: bare_sl2.to_string_lossy().into_owned(),
                target_save_dir: roamed_sekiro.to_string_lossy().into_owned(),
                label: "单文件SL2".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert_eq!(res2.applied_files, 1);
        assert_eq!(
            std::fs::read(local_uid_dir.join("S0000.sl2")).unwrap(),
            b"BARE_SINGLE_SL2"
        );
        assert!(!roamed_sekiro.join("S0000.sl2").exists());
    }

    #[test]
    fn scan_live_saves_auto_drills_steam_id_but_preserves_manual_parent_dir() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("Sekiro");
        std::fs::create_dir_all(&game_dir).unwrap();

        let roaming = tmp.path().join("Roaming");
        let roamed_sekiro = roaming.join("Sekiro");
        let uid_dir = roamed_sekiro.join("76561199521423560");
        std::fs::create_dir_all(&uid_dir).unwrap();
        std::fs::write(roamed_sekiro.join("GraphicsConfig.xml"), b"<config />").unwrap();
        std::fs::write(roamed_sekiro.join("steam_autocloud.vdf"), b"vdf").unwrap();
        std::fs::write(uid_dir.join("S0000.sl2"), b"SEKIRO_SAVE").unwrap();
        std::fs::write(uid_dir.join("S0000.sl2.bak"), b"SEKIRO_BAK").unwrap();
        std::fs::write(uid_dir.join("S0000_unmodified.bak"), b"SEKIRO_ORIG").unwrap();
        std::fs::write(uid_dir.join("SimpleSekiroSavegameHelper.xml"), b"<helper/>").unwrap();
        std::fs::write(uid_dir.join("steam_autocloud.vdf"), b"vdf").unwrap();

        // 1. Auto-scan without custom paths drills into <SteamID64> subfolder and filters redundant .bak/metadata
        let game_auto =
            db::insert_manual_game(&conn, "Sekiro", &game_dir.to_string_lossy(), vec![]).unwrap();
        let auto_scan =
            scan_live_saves_with_env(&game_auto, None, Some(&roaming), None, None);
        assert_eq!(auto_scan.roots.len(), 1);
        assert_eq!(PathBuf::from(&auto_scan.roots[0].path), uid_dir);
        assert_eq!(auto_scan.roots[0].file_count, 1);
        assert_eq!(auto_scan.total_files, 1);
        assert_eq!(auto_scan.files[0].name, "S0000.sl2");

        // 2. Manual path selection strictly keeps the exact parent directory chosen by user (no auto-drill)
        let roamed_str = roamed_sekiro.to_string_lossy().into_owned();
        assert_eq!(
            normalize_manual_save_paths(std::slice::from_ref(&roamed_str)),
            vec![roamed_str.clone()]
        );
        let mut game_manual = game_auto.clone();
        game_manual.custom_save_paths = vec![roamed_str];
        let manual_scan =
            scan_live_saves_with_env(&game_manual, None, Some(&roaming), None, None);
        assert_eq!(manual_scan.roots.len(), 1);
        assert_eq!(manual_scan.roots[0].source, "custom");
        assert_eq!(PathBuf::from(&manual_scan.roots[0].path), roamed_sekiro);
        assert_eq!(manual_scan.roots[0].file_count, 1);
        assert_eq!(manual_scan.total_files, 1);
        assert_eq!(manual_scan.files[0].name, "76561199521423560/S0000.sl2");

        // 3. Creating a custom snapshot packs ONLY primary save file S0000.sl2 (not .bak/xml/vdf)
        let save_root = tmp.path().join("saves");
        let snap = create_custom_snapshot(
            &conn,
            &save_root,
            &game_auto.id,
            "只狼精简快照",
            Some(vec![roamed_sekiro.to_string_lossy().into_owned()]),
        )
        .unwrap();
        assert_eq!(snap.file_count, 1);

        // 4. Standalone .bak without primary sibling is preserved; settings-only dir still falls back gracefully
        let legacy_dir = tmp.path().join("LegacyGame").join("Saves");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::write(legacy_dir.join("legacy.bak"), b"LEGACY_ONLY_SAVE").unwrap();
        let legacy_files = collect_filtered_dir_files(&legacy_dir, None);
        assert_eq!(legacy_files.len(), 1);
        assert_eq!(legacy_files[0].file_name().unwrap(), "legacy.bak");

        let cfg_only_dir = tmp.path().join("ConfigOnly").join("Saves");
        std::fs::create_dir_all(&cfg_only_dir).unwrap();
        std::fs::write(cfg_only_dir.join("Settings.json"), b"{}").unwrap();
        let cfg_files = collect_filtered_dir_files(&cfg_only_dir, None);
        assert_eq!(cfg_files.len(), 1);
        assert_eq!(cfg_files[0].file_name().unwrap(), "Settings.json");
    }

    fn build_bnd4_sl2_for_custom_save_test(steam_id: u64) -> Vec<u8> {
        let header_size = 0x40usize;
        let entry_header_size = 0x20usize;
        let file_count = 11usize;
        let name_block_start = header_size + file_count * entry_header_size;
        let mut name_bytes = Vec::new();
        let mut name_offsets = Vec::with_capacity(file_count);
        for i in 0..file_count {
            name_offsets.push(name_block_start + name_bytes.len());
            for code in format!("USER_DATA{i:02}\0").encode_utf16() {
                name_bytes.extend_from_slice(&code.to_le_bytes());
            }
        }
        let mut data_offset = (name_block_start + name_bytes.len() + 15) & !15;
        let mut buf = vec![0u8; data_offset];
        buf[0..4].copy_from_slice(b"BND4");
        buf[0x0C..0x10].copy_from_slice(&(file_count as u32).to_le_bytes());
        buf[0x10..0x18].copy_from_slice(&(header_size as u64).to_le_bytes());
        buf[0x20..0x28].copy_from_slice(&(entry_header_size as u64).to_le_bytes());
        buf[0x30] = 1;
        buf[name_block_start..name_block_start + name_bytes.len()].copy_from_slice(&name_bytes);

        for i in 0..file_count {
            let mut payload = vec![0u8; 256];
            if i == 0 || i == 10 {
                payload[0x20..0x28].copy_from_slice(&steam_id.to_le_bytes());
            }
            let entry_size = payload.len() + 16;
            let hbase = header_size + i * entry_header_size;
            buf[hbase + 8..hbase + 16].copy_from_slice(&(entry_size as u64).to_le_bytes());
            buf[hbase + 16..hbase + 20].copy_from_slice(&(data_offset as u32).to_le_bytes());
            buf[hbase + 20..hbase + 24]
                .copy_from_slice(&(name_offsets[i] as u32).to_le_bytes());
            let hash = sl2_patcher::md5_digest(&payload);
            buf.extend_from_slice(&hash);
            buf.extend_from_slice(&payload);
            data_offset += entry_size;
        }
        buf
    }

    #[test]
    fn import_external_sl2_auto_patches_steam_id_and_md5_without_mutating_source() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("Sekiro");
        let save_root = tmp.path().join("saves");
        let my_uid = 76561199521423560u64;
        let foreign_uid = 76561198000001234u64;
        let local_uid_dir = tmp.path().join("RoamingSekiro").join(my_uid.to_string());
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(&local_uid_dir).unwrap();

        std::fs::write(
            local_uid_dir.join("S0000.sl2"),
            build_bnd4_sl2_for_custom_save_test(my_uid),
        )
        .unwrap();

        let game = db::insert_manual_game(
            &conn,
            "Sekiro",
            &game_dir.to_string_lossy(),
            vec![local_uid_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        // Import foreign BND4 zip targeting local_uid_dir directly
        let foreign_zip = tmp.path().join("大佬全成就.zip");
        let foreign_sl2_bytes = build_bnd4_sl2_for_custom_save_test(foreign_uid);
        {
            let f = File::create(&foreign_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file(format!("{foreign_uid}/S0000.sl2"), opts).unwrap();
            w.write_all(&foreign_sl2_bytes).unwrap();
            w.finish().unwrap();
        }

        let res = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: foreign_zip.to_string_lossy().into_owned(),
                target_save_dir: local_uid_dir.to_string_lossy().into_owned(),
                label: "大佬全成就".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert!(res.patched_steam_id);
        assert_eq!(res.applied_files, 1);

        let mut applied = std::fs::read(local_uid_dir.join("S0000.sl2")).unwrap();
        assert!(!applied.windows(8).any(|w| w == foreign_uid.to_le_bytes()));
        assert!(applied.windows(8).any(|w| w == my_uid.to_le_bytes()));
        // Re-running patcher confirms MD5 checksums are intact and ID is already my_uid
        assert!(sl2_patcher::patch_bnd4_sl2_steam_id(&mut applied, my_uid, None).is_none());

        // Standalone .sl2 file import leaves source file untouched on disk
        let standalone = tmp.path().join("S0000.sl2");
        std::fs::write(&standalone, &foreign_sl2_bytes).unwrap();
        let res2 = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id,
                source_path: standalone.to_string_lossy().into_owned(),
                target_save_dir: local_uid_dir.to_string_lossy().into_owned(),
                label: "裸SL2".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert!(res2.patched_steam_id);
        assert_eq!(std::fs::read(&standalone).unwrap(), foreign_sl2_bytes);
    }

    #[test]
    fn pre_restore_safety_backups_dedup_ignore_config_and_cap_at_three() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("SekiroCapTest");
        let save_root = tmp.path().join("saves");
        let covers_dir = tmp.path().join("covers");
        let live_uid_dir = tmp.path().join("RoamingSekiro").join("76561199521423560");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(&live_uid_dir).unwrap();
        std::fs::create_dir_all(&covers_dir).unwrap();

        let save_file = live_uid_dir.join("S0000.sl2");
        std::fs::write(&save_file, b"BASE_STATE").unwrap();

        let game = db::insert_manual_game(
            &conn,
            "SekiroCapTest",
            &game_dir.to_string_lossy(),
            vec![live_uid_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        // Snapshot with only S0000.sl2
        let snap = create_custom_snapshot(&conn, &save_root, &game.id, "基准档", None).unwrap();

        // Adding steam_autocloud.vdf / GraphicsConfig.xml must still match "基准档" snapshot
        std::fs::write(live_uid_dir.join("steam_autocloud.vdf"), b"AUTOCLOUD").unwrap();
        std::fs::write(live_uid_dir.join("GraphicsConfig.xml"), b"<xml />").unwrap();
        assert!(has_matching_custom_snapshot_for_paths(
            &conn,
            &game.id,
            &[live_uid_dir.to_string_lossy().into_owned()],
        ));

        let restore_clean = restore_custom_snapshot(&conn, &save_root, &snap.id).unwrap();
        assert!(restore_clean.safety_backup_path.is_empty());
        let safety_dir = save_root.join("custom").join(&game.id).join("_pre_restore");
        assert!(!safety_dir.exists());

        // Trigger 5 distinct safety backups -> _pre_restore must stay capped at 3 files
        for idx in 1..=5 {
            std::fs::write(&save_file, format!("UNSAVED_PROGRESS_{idx}")).unwrap();
            let res = restore_custom_snapshot(&conn, &save_root, &snap.id).unwrap();
            assert!(!res.safety_backup_path.is_empty());
            std::thread::sleep(std::time::Duration::from_millis(15));
        }

        let remaining_zips: Vec<PathBuf> = std::fs::read_dir(&safety_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(remaining_zips.len(), 3);

        // Deduped _pre_restore: writing the same content again reuses existing safety backup without adding a 4th
        std::fs::write(&save_file, b"UNSAVED_PROGRESS_5").unwrap();
        let dedup_res = restore_custom_snapshot(&conn, &save_root, &snap.id).unwrap();
        assert!(!dedup_res.safety_backup_path.is_empty());
        assert_eq!(std::fs::read_dir(&safety_dir).unwrap().count(), 3);

        // Full disk cleanup for deleted game removes saves dir and only that game's cover files
        let my_cover = covers_dir.join(format!("{}_12345.png", game.id));
        let other_cover = covers_dir.join("other-game_999.png");
        std::fs::write(&my_cover, b"PNG1").unwrap();
        std::fs::write(&other_cover, b"PNG2").unwrap();

        delete_all_game_save_files(&save_root, &game.id);
        db::delete_game_cover_files(&covers_dir, &game.id);

        assert!(!save_root.join("custom").join(&game.id).exists());
        assert!(!my_cover.exists());
        assert!(other_cover.exists());
    }

    #[test]
    fn create_custom_snapshot_with_selected_files_restores_without_deleting_siblings() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("SilksongTest");
        let save_root = tmp.path().join("saves");
        let save_dir = tmp.path().join("LocalLow").join("1616173957");
        let restore_pts = save_dir.join("Restore_Points1");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(&restore_pts).unwrap();

        let user1 = save_dir.join("user1.dat");
        let shared = save_dir.join("shared.dat");
        let versioned = save_dir.join("user1_1.0.29315.dat");
        let restore_pt = restore_pts.join("restoreData2.dat");

        std::fs::write(&user1, b"SLOT_1_ORIG").unwrap();
        std::fs::write(&shared, b"SHARED_ORIG").unwrap();
        std::fs::write(&versioned, b"VERSIONED_ORIG").unwrap();
        std::fs::write(&restore_pt, b"RESTORE_PT_ORIG").unwrap();

        let game = db::insert_manual_game(
            &conn,
            "Hollow Knight: Silksong",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        let snap = create_custom_snapshot_with_files(
            &conn,
            &save_root,
            &game.id,
            "只备主槽位",
            Some(vec![save_dir.to_string_lossy().into_owned()]),
            Some(vec![
                user1.to_string_lossy().into_owned(),
                shared.to_string_lossy().into_owned(),
            ]),
        )
        .unwrap();
        assert_eq!(snap.file_count, 2);

        // Mutate tracked files, modify unselected restore point, and add an extra slot
        let user2 = save_dir.join("user2.dat");
        std::fs::write(&user1, b"SLOT_1_NEW").unwrap();
        std::fs::write(&shared, b"SHARED_NEW").unwrap();
        std::fs::write(&restore_pt, b"RESTORE_PT_NEW").unwrap();
        std::fs::write(&user2, b"SLOT_2_EXTRA").unwrap();

        let restored = restore_custom_snapshot(&conn, &save_root, &snap.id).unwrap();
        assert_eq!(restored.restored_files, 2);
        assert!(!restored.safety_backup_path.is_empty());
        assert_eq!(std::fs::read(&user1).unwrap(), b"SLOT_1_ORIG");
        assert_eq!(std::fs::read(&shared).unwrap(), b"SHARED_ORIG");
        // Unselected siblings must remain untouched
        assert_eq!(std::fs::read(&versioned).unwrap(), b"VERSIONED_ORIG");
        assert_eq!(std::fs::read(&restore_pt).unwrap(), b"RESTORE_PT_NEW");
        assert_eq!(std::fs::read(&user2).unwrap(), b"SLOT_2_EXTRA");

        // Snapshot/import fallback does not lock an auto-detected game into manual override
        assert!(db::get_game(&conn, &game.id).unwrap().custom_save_paths.is_empty());
    }

    #[test]
    fn manual_save_directory_strictly_overrides_auto_detection() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("MyRPG");
        std::fs::create_dir_all(&game_dir).unwrap();

        let roaming = tmp.path().join("Roaming");
        let auto_dir = roaming.join("MyRPG");
        std::fs::create_dir_all(&auto_dir).unwrap();
        std::fs::write(auto_dir.join("wrong_auto.sav"), b"AUTO").unwrap();

        let manual_dir = tmp.path().join("CustomSaves");
        std::fs::create_dir_all(&manual_dir).unwrap();
        std::fs::write(manual_dir.join("real_manual.sav"), b"MANUAL").unwrap();

        let game =
            db::insert_manual_game(&conn, "MyRPG", &game_dir.to_string_lossy(), vec![]).unwrap();

        // Auto mode picks up Roaming/MyRPG
        let auto_res = scan_live_saves_with_env(&game, None, Some(&roaming), None, None);
        assert_eq!(auto_res.roots.len(), 1);
        assert_eq!(auto_res.files[0].name, "wrong_auto.sav");

        // Setting a manual save directory strictly replaces auto-detection (only 1 root shown)
        let manual_game = db::update_game_save_config(
            &conn,
            &game.id,
            vec![manual_dir.to_string_lossy().into_owned()],
        )
        .unwrap();
        let manual_res = scan_live_saves_with_env(&manual_game, None, Some(&roaming), None, None);
        assert_eq!(manual_res.roots.len(), 1);
        assert_eq!(manual_res.roots[0].source, "custom");
        assert_eq!(PathBuf::from(&manual_res.roots[0].path), manual_dir);
        assert_eq!(manual_res.total_files, 1);
        assert_eq!(manual_res.files[0].name, "real_manual.sav");
    }

    #[test]
    fn scan_live_saves_detects_unity_data_game_data_and_steam_autocloud_in_install_dir() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        // 1. Unity game with *_Data/game_data + steam_autocloud.vdf
        let dojo_dir = tmp.path().join("Self Defense Dojo");
        let dojo_save_dir = dojo_dir.join("Dojo NTR_Data").join("game_data");
        std::fs::create_dir_all(&dojo_save_dir).unwrap();
        std::fs::write(dojo_dir.join("Dojo NTR.exe"), b"MZ").unwrap();
        std::fs::write(dojo_save_dir.join("storage_index.es3"), b"ES3_DOJO").unwrap();
        std::fs::write(dojo_save_dir.join("steam_autocloud.vdf"), b"AUTOCLOUD").unwrap();

        let dojo_game = db::insert_manual_game(
            &conn,
            "Self Defense Dojo",
            &dojo_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();
        let dojo_scan = scan_live_saves_with_env(&dojo_game, None, None, None, None);
        assert_eq!(dojo_scan.roots.len(), 1);
        assert_eq!(dojo_scan.roots[0].source, "game_dir");
        assert_eq!(dojo_scan.total_files, 1);
        assert_eq!(dojo_scan.files[0].name, "storage_index.es3");

        // 2. Non-Steam Unity game with *_Data/game_data and NO steam_autocloud.vdf
        let parlor_dir = tmp.path().join("Massage Parlor");
        let parlor_save_dir = parlor_dir.join("MassageShop_Data").join("game_data");
        std::fs::create_dir_all(&parlor_save_dir).unwrap();
        std::fs::write(parlor_save_dir.join("user_data0.es3"), b"ES3_PARLOR").unwrap();

        let parlor_game = db::insert_manual_game(
            &conn,
            "Yakuza Rogue: Yokohama massage parlor chapter",
            &parlor_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();
        let parlor_scan = scan_live_saves_with_env(&parlor_game, None, None, None, None);
        assert_eq!(parlor_scan.roots.len(), 1);
        assert_eq!(parlor_scan.total_files, 1);
        assert_eq!(parlor_scan.files[0].name, "user_data0.es3");

        // 3. Arbitrary custom subfolder with steam_autocloud.vdf beacon + root decoy
        let custom_dir = tmp.path().join("CustomBeaconGame");
        let custom_slot_dir = custom_dir.join("Profiles").join("SlotA");
        std::fs::create_dir_all(&custom_slot_dir).unwrap();
        // Root-level steam_autocloud.vdf alongside game.exe must NOT mark install_dir itself
        std::fs::write(custom_dir.join("game.exe"), b"EXE").unwrap();
        std::fs::write(custom_dir.join("steam_autocloud.vdf"), b"ROOT_CLOUD").unwrap();
        std::fs::write(custom_slot_dir.join("steam_autocloud.vdf"), b"SLOT_CLOUD").unwrap();
        std::fs::write(custom_slot_dir.join("slot.sav"), b"SLOT_DATA").unwrap();
        // Verify sibling .backup mirror exclusion + standalone .backup retention
        std::fs::write(custom_slot_dir.join("local.txt"), b"PRIMARY").unwrap();
        std::fs::write(custom_slot_dir.join("local.txt.backup"), b"MIRROR").unwrap();
        std::fs::write(custom_slot_dir.join("orphan.backup"), b"STANDALONE").unwrap();

        let custom_game = db::insert_manual_game(
            &conn,
            "CustomBeaconGame",
            &custom_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();
        let custom_scan = scan_live_saves_with_env(&custom_game, None, None, None, None);
        assert_eq!(custom_scan.roots.len(), 1);
        assert_eq!(PathBuf::from(&custom_scan.roots[0].path), custom_slot_dir);
        let names: Vec<&str> = custom_scan.files.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"slot.sav"));
        assert!(names.contains(&"local.txt"));
        assert!(names.contains(&"orphan.backup"));
        assert!(!names.contains(&"local.txt.backup"));
        assert!(!names.contains(&"steam_autocloud.vdf"));
        assert!(!names.contains(&"game.exe"));
    }

    #[test]
    fn import_external_save_extracts_disguised_zip1_and_deep_wrappers_without_touching_native_sav()
    {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("Massage Parlor");
        let save_root = tmp.path().join("saves");
        let target_dir = game_dir.join("MassageShop_Data").join("game_data");
        std::fs::create_dir_all(&target_dir).unwrap();
        std::fs::write(target_dir.join("storage_index.es3"), b"OLD_INDEX").unwrap();

        let game = db::insert_manual_game(
            &conn,
            "Massage Parlor",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        // 1. Disguised .zip1 archive with 3 wrapper directories
        let zip1_path = tmp.path().join("极道无赖存档.zip1");
        {
            let f = File::create(&zip1_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file(
                "外层目录/MassageShop_Data/game_data/user_data0.es3",
                opts,
            )
            .unwrap();
            w.write_all(b"NEW_USER_DATA").unwrap();
            w.start_file(
                "外层目录/MassageShop_Data/game_data/storage_index.es3",
                opts,
            )
            .unwrap();
            w.write_all(b"NEW_INDEX").unwrap();
            w.finish().unwrap();
        }

        let res = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id,
                source_path: zip1_path.to_string_lossy().into_owned(),
                target_save_dir: target_dir.to_string_lossy().into_owned(),
                label: "通关存档".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert_eq!(res.applied_files, 2);
        assert_eq!(
            std::fs::read(target_dir.join("user_data0.es3")).unwrap(),
            b"NEW_USER_DATA"
        );
        assert_eq!(
            std::fs::read(target_dir.join("storage_index.es3")).unwrap(),
            b"NEW_INDEX"
        );
        assert!(!target_dir.join("极道无赖存档.zip1").exists());

        // 2. Native zip-formatted save (.sav with PK header) must NOT be treated as an archive
        let sav_zip = tmp.path().join("native_zip_save.sav");
        std::fs::copy(&zip1_path, &sav_zip).unwrap();
        assert_eq!(detect_import_archive_kind(&sav_zip, "sav"), None);

        // 3. Disguised 7z header (.7z1) must be detected as 7z
        let fake_7z1 = tmp.path().join("存档.7z1");
        std::fs::write(&fake_7z1, [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0x00, 0x03]).unwrap();
        assert_eq!(detect_import_archive_kind(&fake_7z1, "7z1"), Some("7z"));
    }

    #[test]
    fn import_external_save_recursively_extracts_nested_archive() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("Massage Parlor");
        let save_root = tmp.path().join("saves");
        let target_dir = game_dir.join("MassageShop_Data").join("game_data");
        std::fs::create_dir_all(&target_dir).unwrap();

        let game = db::insert_manual_game(
            &conn,
            "Massage Parlor",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        let inner_zip_path = tmp.path().join("极道无赖：横滨按摩店 存档.zip");
        {
            let f = File::create(&inner_zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("古式按摩店全回忆存档/storage_index.es3", opts)
                .unwrap();
            w.write_all(b"NESTED_INDEX").unwrap();
            w.start_file("古式按摩店全回忆存档/user_data0.es3", opts)
                .unwrap();
            w.write_all(b"NESTED_USER_0").unwrap();
            w.finish().unwrap();
        }

        let outer_zip1_path = tmp.path().join("极道无赖：横滨按摩店 存档.zip1");
        {
            let f = File::create(&outer_zip1_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("极道无赖：横滨按摩店 存档.zip", opts)
                .unwrap();
            w.write_all(&std::fs::read(&inner_zip_path).unwrap())
                .unwrap();
            w.finish().unwrap();
        }

        let res = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id,
                source_path: outer_zip1_path.to_string_lossy().into_owned(),
                target_save_dir: target_dir.to_string_lossy().into_owned(),
                label: "嵌套存档".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert_eq!(res.applied_files, 2);
        assert_eq!(
            std::fs::read(target_dir.join("storage_index.es3")).unwrap(),
            b"NESTED_INDEX"
        );
        assert_eq!(
            std::fs::read(target_dir.join("user_data0.es3")).unwrap(),
            b"NESTED_USER_0"
        );
        assert!(!target_dir.join("极道无赖：横滨按摩店 存档.zip").exists());
        assert!(!target_dir.join("极道无赖：横滨按摩店 存档.zip1").exists());
    }

    #[test]
    fn scan_live_saves_ignores_unity_sentry_crash_telemetry_in_locallow() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        let game_dir = tmp.path().join("Kaiju Princess 2");
        let data_dir = game_dir.join("Kaiju Princess 2_Data");
        let save_dir = data_dir.join("SaveData");
        std::fs::create_dir_all(&save_dir).unwrap();
        std::fs::write(data_dir.join("app.info"), b"PanyuParrot\nKaiju Princess 2\n").unwrap();
        std::fs::write(save_dir.join("saveTable.sf"), b"REAL_SAVE_TABLE").unwrap();
        std::fs::write(save_dir.join("steam_autocloud.vdf"), b"CLOUD").unwrap();

        let profile_dir = tmp.path().join("Profile");
        let locallow_product = profile_dir
            .join("AppData")
            .join("LocalLow")
            .join("PanyuParrot")
            .join("Kaiju Princess 2");
        std::fs::create_dir_all(locallow_product.join("Sentry").join("run")).unwrap();
        std::fs::create_dir_all(locallow_product.join("SentryNative")).unwrap();
        std::fs::create_dir_all(locallow_product.join("Unity").join("Analytics")).unwrap();
        std::fs::write(locallow_product.join("Player.log"), b"LOG").unwrap();
        std::fs::write(locallow_product.join("sentry-unity.lock"), b"LOCK").unwrap();
        std::fs::write(
            locallow_product.join("Sentry").join("run").join(".session"),
            b"SESSION",
        )
        .unwrap();
        std::fs::write(
            locallow_product.join("SentryNative").join("settings.dat"),
            b"CRASH_SETTINGS",
        )
        .unwrap();
        std::fs::write(
            locallow_product
                .join("Unity")
                .join("Analytics")
                .join("values"),
            b"ANALYTICS",
        )
        .unwrap();

        let game = db::insert_manual_game(
            &conn,
            "Kaiju Princess 2",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        let res = scan_live_saves_with_env(&game, None, None, None, Some(&profile_dir));
        assert_eq!(res.roots.len(), 1);
        assert_eq!(res.roots[0].source, "game_dir");
        assert_eq!(res.total_files, 1);
        assert_eq!(res.files[0].name, "saveTable.sf");
    }

    #[test]
    fn scan_live_saves_filters_replays_overlays_and_necrodancer_cache() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        let game_dir = tmp.path().join("Crypt of the NecroDancer");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(game_dir.join("NecroDancer.exe"), b"EXE").unwrap();

        let steam_root = tmp.path().join("Steam");
        let steam_remote = steam_root
            .join("userdata")
            .join("123456789")
            .join("247080")
            .join("remote");
        std::fs::create_dir_all(&steam_remote).unwrap();
        std::fs::write(steam_remote.join("SynchronyUser_123.lua"), b"SAVE_LUA").unwrap();
        std::fs::write(steam_remote.join("userconfig.json"), b"{}").unwrap();

        let local_appdata = tmp.path().join("Local");
        let necro_local = local_appdata.join("NecroDancer");
        std::fs::create_dir_all(necro_local.join("replays").join("bundles").join("2026-12")).unwrap();
        std::fs::create_dir_all(necro_local.join("overlays")).unwrap();
        std::fs::create_dir_all(necro_local.join("screenshots")).unwrap();
        std::fs::create_dir_all(necro_local.join("downloadedMods")).unwrap();
        std::fs::write(
            necro_local
                .join("replays")
                .join("bundles")
                .join("2026-12")
                .join("2026-12-11.necroplay"),
            b"REPLAY",
        )
        .unwrap();
        std::fs::write(
            necro_local.join("overlays").join("Overlay-4.2.1.active"),
            b"1",
        )
        .unwrap();
        std::fs::write(necro_local.join("periodic.necronch"), b"CACHE").unwrap();
        std::fs::write(necro_local.join("screenshots").join("cap.png"), b"PNG").unwrap();
        std::fs::write(
            necro_local.join("downloadedMods").join("mod_cache.dat"),
            b"MODCACHE",
        )
        .unwrap();

        let conn_game = {
            conn.execute(
                "INSERT INTO games (id, name, source, steam_app_id, install_dir, cover_path, ludusavi_title, custom_save_paths, in_workspace, created_at)
                 VALUES ('g-necro', 'Crypt of the NecroDancer', 'steam', '247080', ?1, NULL, NULL, '[]', 1, 100)",
                params![game_dir.to_string_lossy().as_ref()],
            )
            .unwrap();
            db::get_game(&conn, "g-necro").unwrap()
        };

        let res = scan_live_saves_with_env(
            &conn_game,
            Some(&steam_root),
            None,
            Some(&local_appdata),
            None,
        );
        assert_eq!(res.roots.len(), 1);
        assert_eq!(res.roots[0].source, "steam_userdata");
        assert_eq!(res.total_files, 2);
        assert!(res.files.iter().any(|f| f.name == "SynchronyUser_123.lua"));
        assert!(res.files.iter().any(|f| f.name == "userconfig.json"));
    }

    #[test]
    fn scan_live_saves_respects_ignored_save_paths_and_manual_override() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        let game_dir = tmp.path().join("AlphaGame");
        std::fs::create_dir_all(&game_dir).unwrap();

        let steam_root = tmp.path().join("Steam");
        let steam_remote = steam_root
            .join("userdata")
            .join("999888")
            .join("555111")
            .join("remote");
        std::fs::create_dir_all(&steam_remote).unwrap();
        std::fs::write(steam_remote.join("cloud.sav"), b"CLOUD").unwrap();

        let local_appdata = tmp.path().join("Local");
        let local_save = local_appdata.join("AlphaGame");
        std::fs::create_dir_all(&local_save).unwrap();
        std::fs::write(local_save.join("local.sav"), b"LOCAL").unwrap();

        conn.execute(
            "INSERT INTO games (id, name, source, steam_app_id, install_dir, cover_path, ludusavi_title, custom_save_paths, in_workspace, created_at)
             VALUES ('g-alpha', 'AlphaGame', 'steam', '555111', ?1, NULL, NULL, '[]', 1, 100)",
            params![game_dir.to_string_lossy().as_ref()],
        )
        .unwrap();

        let slash_variant = local_save.to_string_lossy().replace('\\', "/").to_uppercase();
        let game_ignored = db::update_game_ignored_save_paths(
            &conn,
            "g-alpha",
            normalize_manual_save_paths(&[slash_variant]),
        )
        .unwrap();
        assert_eq!(game_ignored.ignored_save_paths.len(), 1);

        let res_filtered = scan_live_saves_with_env(
            &game_ignored,
            Some(&steam_root),
            None,
            Some(&local_appdata),
            None,
        );
        assert_eq!(res_filtered.roots.len(), 1);
        assert_eq!(res_filtered.roots[0].source, "steam_userdata");
        assert_eq!(res_filtered.total_files, 1);

        let game_restored =
            db::update_game_ignored_save_paths(&conn, "g-alpha", vec![]).unwrap();
        let res_restored = scan_live_saves_with_env(
            &game_restored,
            Some(&steam_root),
            None,
            Some(&local_appdata),
            None,
        );
        assert_eq!(res_restored.roots.len(), 2);
        assert_eq!(res_restored.total_files, 2);

        let mut game_manual = game_ignored;
        game_manual.custom_save_paths = vec![local_save.to_string_lossy().into_owned()];
        let res_manual = scan_live_saves_with_env(
            &game_manual,
            Some(&steam_root),
            None,
            Some(&local_appdata),
            None,
        );
        assert_eq!(res_manual.roots.len(), 1);
        assert_eq!(res_manual.roots[0].source, "custom");
        assert_eq!(res_manual.files[0].name, "local.sav");
    }

    #[test]
    fn scan_live_saves_skips_empty_steam_remote_and_prioritizes_local_roots() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        let game_dir = tmp.path().join("BetaGame");
        std::fs::create_dir_all(&game_dir).unwrap();

        let steam_root = tmp.path().join("Steam");
        let steam_remote = steam_root
            .join("userdata")
            .join("112233")
            .join("778899")
            .join("remote");
        std::fs::create_dir_all(&steam_remote).unwrap();
        std::fs::write(steam_remote.join("steam_autocloud.vdf"), b"VDF").unwrap();

        let local_appdata = tmp.path().join("Local");
        let local_save = local_appdata.join("BetaGame");
        std::fs::create_dir_all(&local_save).unwrap();
        std::fs::write(local_save.join("slot1.sav"), b"LOCAL").unwrap();

        conn.execute(
            "INSERT INTO games (id, name, source, steam_app_id, install_dir, cover_path, ludusavi_title, custom_save_paths, in_workspace, created_at)
             VALUES ('g-beta', 'BetaGame', 'steam', '778899', ?1, NULL, NULL, '[]', 1, 100)",
            params![game_dir.to_string_lossy().as_ref()],
        )
        .unwrap();
        let game = db::get_game(&conn, "g-beta").unwrap();

        let res_no_cloud_files = scan_live_saves_with_env(
            &game,
            Some(&steam_root),
            None,
            Some(&local_appdata),
            None,
        );
        assert_eq!(res_no_cloud_files.roots.len(), 1);
        assert_eq!(res_no_cloud_files.roots[0].source, "system_appdata");
        assert_eq!(res_no_cloud_files.total_files, 1);

        std::fs::write(steam_remote.join("cloud_slot.sav"), b"CLOUD").unwrap();
        let res_both = scan_live_saves_with_env(
            &game,
            Some(&steam_root),
            None,
            Some(&local_appdata),
            None,
        );
        assert_eq!(res_both.roots.len(), 2);
        assert_eq!(res_both.roots[0].source, "system_appdata");
        assert_eq!(res_both.roots[1].source, "steam_userdata");
        assert_eq!(res_both.total_files, 2);
    }

    #[test]
    fn scan_live_saves_surfaces_empty_confirmed_game_save_dir_with_autocloud_or_rpgmaker() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        // 1. Winter Memories-style Steam game: www/save/steam_autocloud.vdf with 0 save files
        let winter_dir = tmp.path().join("Winter Memories");
        let winter_save = winter_dir.join("www").join("save");
        std::fs::create_dir_all(winter_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&winter_save).unwrap();
        std::fs::write(winter_save.join("steam_autocloud.vdf"), b"CLOUD").unwrap();
        let g_winter = db::insert_manual_game(
            &conn,
            "Winter Memories",
            &winter_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();
        let res_winter = scan_live_saves_with_env(&g_winter, None, None, None, None);
        assert_eq!(res_winter.roots.len(), 1);
        assert_eq!(res_winter.roots[0].source, "game_dir");
        assert_eq!(PathBuf::from(&res_winter.roots[0].path), winter_save);
        assert_eq!(res_winter.roots[0].file_count, 0);
        assert_eq!(res_winter.total_files, 0);

        // 2. Non-Steam RPG Maker MV game: www/data + empty www/save (no steam_autocloud.vdf)
        let rpg_dir = tmp.path().join("RpgGame");
        let rpg_save = rpg_dir.join("www").join("save");
        std::fs::create_dir_all(rpg_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&rpg_save).unwrap();
        let g_rpg =
            db::insert_manual_game(&conn, "RpgGame", &rpg_dir.to_string_lossy(), vec![]).unwrap();
        let res_rpg = scan_live_saves_with_env(&g_rpg, None, None, None, None);
        assert_eq!(res_rpg.roots.len(), 1);
        assert_eq!(PathBuf::from(&res_rpg.roots[0].path), rpg_save);
        assert_eq!(res_rpg.roots[0].file_count, 0);

        // 3. Generic game with unconfirmed empty savedata dir stays hidden
        let plain_dir = tmp.path().join("PlainGame");
        std::fs::create_dir_all(plain_dir.join("savedata")).unwrap();
        let g_plain =
            db::insert_manual_game(&conn, "PlainGame", &plain_dir.to_string_lossy(), vec![])
                .unwrap();
        let res_plain = scan_live_saves_with_env(&g_plain, None, None, None, None);
        assert!(res_plain.roots.is_empty());
    }

    #[test]
    fn scan_live_saves_hides_empty_autocloud_game_dir_when_nonempty_root_exists() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();

        let game_dir = tmp.path().join("SenrenBanka");
        let empty_savedata = game_dir.join("savedata");
        std::fs::create_dir_all(&empty_savedata).unwrap();
        std::fs::write(empty_savedata.join("steam_autocloud.vdf"), b"CLOUD").unwrap();

        let roaming = tmp.path().join("Roaming");
        let appdata_save = roaming.join("YuzuSoft").join("SenrenBanka");
        std::fs::create_dir_all(&appdata_save).unwrap();
        std::fs::write(appdata_save.join("data_anchor.ksd"), b"ANCHOR").unwrap();

        let game = db::insert_manual_game(
            &conn,
            "SenrenBanka",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        let res = scan_live_saves_with_env(&game, None, Some(&roaming), None, None);
        assert_eq!(res.roots.len(), 1);
        assert_eq!(res.roots[0].source, "system_appdata");
        assert_eq!(PathBuf::from(&res.roots[0].path), appdata_save);
    }

    #[test]
    fn validate_safe_save_target_dir_blocks_install_dir_and_rpgmaker_www_without_deleting_files() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("Winter Memories");
        let www_dir = game_dir.join("www");
        let www_save = www_dir.join("save");
        std::fs::create_dir_all(www_dir.join("audio")).unwrap();
        std::fs::create_dir_all(www_dir.join("data")).unwrap();
        std::fs::create_dir_all(www_dir.join("img")).unwrap();
        std::fs::create_dir_all(www_dir.join("js")).unwrap();
        std::fs::create_dir_all(&www_save).unwrap();
        std::fs::write(game_dir.join("Game.exe"), b"EXE").unwrap();
        std::fs::write(game_dir.join("nw.dll"), b"NW").unwrap();
        std::fs::write(www_dir.join("index.html"), b"<html></html>").unwrap();
        std::fs::write(www_dir.join("package.json"), b"{}").unwrap();
        let hero_img = www_dir.join("img").join("hero.png");
        let system_json = www_dir.join("data").join("System.json");
        std::fs::write(&hero_img, b"PNG_HERO").unwrap();
        std::fs::write(&system_json, b"SYSTEM_JSON").unwrap();
        std::fs::write(www_save.join("file1.rpgsave"), b"EXISTING_SAVE").unwrap();

        assert!(validate_safe_save_target_dir(&game_dir, Some(&game_dir)).is_err());
        assert!(validate_safe_save_target_dir(&www_dir, Some(&game_dir)).is_err());
        assert!(validate_safe_save_target_dir(&www_save, Some(&game_dir)).is_ok());

        let save_zip = tmp.path().join("save_pack.zip");
        {
            let f = File::create(&save_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("file2.rpgsave", opts).unwrap();
            w.write_all(b"NEW_SAVE_2").unwrap();
            w.finish().unwrap();
        }

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(
            &conn,
            "Winter Memories",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        let err = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: save_zip.to_string_lossy().into_owned(),
                target_save_dir: www_dir.to_string_lossy().into_owned(),
                label: "误选www".into(),
                apply_now: true,
            },
        )
        .unwrap_err();
        let err_msg = err.to_string();
        assert!(err_msg.contains("游戏本体") || err_msg.contains("引擎资源"));
        assert!(db::list_save_snapshots_for_game(&conn, &game.id)
            .unwrap()
            .is_empty());
        assert_eq!(std::fs::read(&hero_img).unwrap(), b"PNG_HERO");
        assert_eq!(std::fs::read(&system_json).unwrap(), b"SYSTEM_JSON");

        assert!(clean_extra_files_in_dir(&www_dir, &HashSet::new()).is_err());
        assert!(hero_img.is_file());

        // A pre-existing or tampered snapshot pointing at `www` must also be blocked on restore
        let tampered_zip = tmp.path().join("tampered_snapshot.zip");
        {
            let f = File::create(&tampered_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            let manifest = SnapshotManifest {
                version: 1,
                game_id: game.id.clone(),
                label: "tampered".into(),
                created_at: 1,
                clean_extra_files: true,
                roots: vec![SnapshotRootManifest {
                    index: 0,
                    original_path: www_dir.to_string_lossy().into_owned(),
                    is_dir: true,
                }],
                portable_roots: vec![],
                files: vec![],
            };
            w.start_file("manifest.json", opts).unwrap();
            w.write_all(serde_json::to_string(&manifest).unwrap().as_bytes())
                .unwrap();
            w.finish().unwrap();
        }
        conn.execute(
            "INSERT INTO save_snapshots (id, game_id, engine, label, backup_path, file_count, total_bytes, created_at)
             VALUES ('tampered_snap', ?1, 'custom', 'tampered', ?2, 0, 0, 1)",
            params![game.id, tampered_zip.to_string_lossy().as_ref()],
        )
        .unwrap();
        assert!(restore_custom_snapshot(&conn, &save_root, "tampered_snap").is_err());
        assert!(hero_img.is_file());
        assert!(system_json.is_file());
    }

    #[test]
    fn import_external_save_snapshot_unwraps_save_dir_with_readme_and_skips_foreign_autocloud() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("Winter Memories");
        let www_save = game_dir.join("www").join("save");
        std::fs::create_dir_all(game_dir.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&www_save).unwrap();
        std::fs::write(www_save.join("steam_autocloud.vdf"), b"LOCAL").unwrap();

        let archive_zip = tmp.path().join("存档.zip");
        {
            let f = File::create(&archive_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("存档/save/common.rpgsave", opts).unwrap();
            w.write_all(b"COMMON").unwrap();
            w.start_file("存档/save/file1.rpgsave", opts).unwrap();
            w.write_all(b"FILE1").unwrap();
            w.start_file("存档/save/file2.rpgsave", opts).unwrap();
            w.write_all(b"FILE2").unwrap();
            w.start_file("存档/save/steam_autocloud.vdf", opts).unwrap();
            w.write_all(b"FOREIGN").unwrap();
            w.start_file("存档/存档位置.txt", opts).unwrap();
            w.write_all("放在www/save".as_bytes()).unwrap();
            w.finish().unwrap();
        }

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(
            &conn,
            "Winter Memories",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();

        let res = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: game.id.clone(),
                source_path: archive_zip.to_string_lossy().into_owned(),
                target_save_dir: www_save.to_string_lossy().into_owned(),
                label: "存档".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert_eq!(res.applied_files, 3);
        assert_eq!(std::fs::read(www_save.join("common.rpgsave")).unwrap(), b"COMMON");
        assert_eq!(std::fs::read(www_save.join("file1.rpgsave")).unwrap(), b"FILE1");
        assert_eq!(std::fs::read(www_save.join("file2.rpgsave")).unwrap(), b"FILE2");
        assert!(!www_save.join("save").exists());
        assert!(!www_save.join("存档位置.txt").exists());
        assert_eq!(std::fs::read(www_save.join("steam_autocloud.vdf")).unwrap(), b"LOCAL");

        // SteamID archive accompanied by 使用说明.txt should unwrap outer wrapper and remap SteamID
        let sekiro_dir = tmp.path().join("SekiroGame");
        let sekiro_roaming = tmp.path().join("SekiroSaves");
        let local_uid_dir = sekiro_roaming.join("76561199999999999");
        std::fs::create_dir_all(&sekiro_dir).unwrap();
        std::fs::create_dir_all(&local_uid_dir).unwrap();
        std::fs::write(local_uid_dir.join("S0000.sl2"), b"LOCAL_SL2").unwrap();

        let sekiro_zip = tmp.path().join("sekiro_save.zip");
        {
            let f = File::create(&sekiro_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            w.start_file("存档/76561198123456789/S0000.sl2", opts).unwrap();
            w.write_all(b"FOREIGN_SL2").unwrap();
            w.start_file("存档/使用说明.txt", opts).unwrap();
            w.write_all("使用前请先备份".as_bytes()).unwrap();
            w.finish().unwrap();
        }

        let sekiro_game = db::insert_manual_game(
            &conn,
            "Sekiro",
            &sekiro_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();
        let sekiro_res = import_external_save_snapshot(
            &conn,
            &save_root,
            ImportSaveSnapshotInput {
                game_id: sekiro_game.id.clone(),
                source_path: sekiro_zip.to_string_lossy().into_owned(),
                target_save_dir: sekiro_roaming.to_string_lossy().into_owned(),
                label: "只狼全成就".into(),
                apply_now: true,
            },
        )
        .unwrap();
        assert_eq!(sekiro_res.applied_files, 1);
        assert_eq!(
            std::fs::read(local_uid_dir.join("S0000.sl2")).unwrap(),
            b"FOREIGN_SL2"
        );
        assert!(!sekiro_roaming.join("76561198123456789").exists());
        assert!(!sekiro_roaming.join("使用说明.txt").exists());
    }

    #[test]
    fn portable_manifest_v2_restores_across_different_drives_users_and_steam_ids() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let save_root = tmp.path().join("saves");
        let conn = db::init_db(&db_path).unwrap();

        // 1. Game-dir save: Machine A (E_Drive) -> v1 zip upgraded to v2 -> restored to Machine B (D_Drive)
        let game_a = tmp.path().join("E_Drive").join("Winter Memories");
        let save_a = game_a.join("www").join("save");
        std::fs::create_dir_all(game_a.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_a).unwrap();
        std::fs::write(save_a.join("file1.rpgsave"), b"WINTER_SLOT_1").unwrap();

        let env_a = PortableEnv {
            game_install_dir: Some(game_a.clone()),
            ..PortableEnv::default()
        };

        let legacy_v1_zip = tmp.path().join("legacy_v1.zip");
        {
            let f = File::create(&legacy_v1_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            let fpath = save_a.join("file1.rpgsave");
            let hash = sha256_file(&fpath).unwrap();
            w.start_file("files/0/file1.rpgsave", opts).unwrap();
            w.write_all(b"WINTER_SLOT_1").unwrap();
            let m = SnapshotManifest {
                version: 1,
                game_id: "g_w".into(),
                label: "v1".into(),
                created_at: 100,
                clean_extra_files: true,
                roots: vec![SnapshotRootManifest {
                    index: 0,
                    original_path: save_a.to_string_lossy().into_owned(),
                    is_dir: true,
                }],
                portable_roots: vec![],
                files: vec![SnapshotFileManifest {
                    archive_path: "files/0/file1.rpgsave".into(),
                    original_path: fpath.to_string_lossy().into_owned(),
                    sha256: hash,
                    size_bytes: 13,
                    root_index: None,
                    rel_in_root: None,
                }],
            };
            w.start_file("manifest.json", opts).unwrap();
            w.write_all(serde_json::to_string(&m).unwrap().as_bytes())
                .unwrap();
            w.finish().unwrap();
        }

        let upgraded_v2_zip = tmp.path().join("upgraded_v2.zip");
        upgrade_snapshot_zip_to_v2(&legacy_v1_zip, &upgraded_v2_zip, &env_a).unwrap();
        assert!(compute_snapshot_content_fingerprint(&upgraded_v2_zip).is_some());

        let game_b = tmp.path().join("D_Drive").join("Steam").join("Winter Memories");
        let save_b = game_b.join("www").join("save");
        std::fs::create_dir_all(game_b.join("www").join("data")).unwrap();
        std::fs::create_dir_all(&save_b).unwrap();
        std::fs::write(save_b.join("stale.rpgsave"), b"STALE").unwrap();

        let gb = db::insert_manual_game(&conn, "Winter", &game_b.to_string_lossy(), vec![]).unwrap();
        conn.execute(
            "INSERT INTO save_snapshots (id, game_id, engine, label, backup_path, file_count, total_bytes, created_at)
             VALUES ('snap-v2', ?1, 'custom', '升级档', ?2, 1, 13, 200)",
            params![gb.id, upgraded_v2_zip.to_string_lossy().as_ref()],
        )
        .unwrap();

        let env_b = PortableEnv {
            game_install_dir: Some(game_b.clone()),
            ..PortableEnv::default()
        };
        let restore_b = restore_custom_snapshot_with_env(&conn, &save_root, "snap-v2", Some(&env_b)).unwrap();
        assert_eq!(restore_b.restored_files, 1);
        assert_eq!(
            std::fs::read(save_b.join("file1.rpgsave")).unwrap(),
            b"WINTER_SLOT_1"
        );
        assert!(!save_b.join("stale.rpgsave").exists());
        // Original Machine A file untouched
        assert_eq!(
            std::fs::read(save_a.join("file1.rpgsave")).unwrap(),
            b"WINTER_SLOT_1"
        );

        // 2. AppData + SteamID64 + .sl2 auto-patch across Windows users (Alice -> Bob)
        let roaming_alice = tmp.path().join("Users").join("Alice").join("AppData").join("Roaming");
        let sekiro_alice_uid: u64 = 76561198111111111;
        let save_alice = roaming_alice.join("Sekiro").join(sekiro_alice_uid.to_string());
        std::fs::create_dir_all(&save_alice).unwrap();
        let alice_sl2 = build_bnd4_sl2_for_custom_save_test(sekiro_alice_uid);
        std::fs::write(save_alice.join("S0000.sl2"), &alice_sl2).unwrap();

        let env_alice = PortableEnv {
            roaming_dir: Some(roaming_alice.clone()),
            ..PortableEnv::default()
        };
        let sekiro_zip = save_root.join("sekiro_alice_v2.zip");
        package_paths_to_zip_with_clean(
            &sekiro_zip,
            "g_sekiro",
            "只狼跨机",
            &[save_alice.to_string_lossy().into_owned()],
            true,
            Some(&env_alice),
        )
        .unwrap();

        let roaming_bob = tmp.path().join("Users").join("Bob").join("AppData").join("Roaming");
        let sekiro_bob_uid: u64 = 76561199222222222;
        let save_bob = roaming_bob.join("Sekiro").join(sekiro_bob_uid.to_string());
        std::fs::create_dir_all(&save_bob).unwrap();
        std::fs::write(save_bob.join("S0000.sl2"), b"OLD_BOB").unwrap();

        let sekiro_install_b = tmp.path().join("BobGames").join("Sekiro");
        std::fs::create_dir_all(&sekiro_install_b).unwrap();
        let g_sekiro_b = db::insert_manual_game(
            &conn,
            "Sekiro",
            &sekiro_install_b.to_string_lossy(),
            vec![],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO save_snapshots (id, game_id, engine, label, backup_path, file_count, total_bytes, created_at)
             VALUES ('snap-sekiro-v2', ?1, 'custom', '只狼跨机', ?2, 1, ?3, 300)",
            params![g_sekiro_b.id, sekiro_zip.to_string_lossy().as_ref(), alice_sl2.len() as i64],
        )
        .unwrap();

        let env_bob = PortableEnv {
            game_install_dir: Some(sekiro_install_b.clone()),
            roaming_dir: Some(roaming_bob.clone()),
            ..PortableEnv::default()
        };
        restore_custom_snapshot_with_env(&conn, &save_root, "snap-sekiro-v2", Some(&env_bob)).unwrap();
        let mut patched_bob_bytes = std::fs::read(save_bob.join("S0000.sl2")).unwrap();
        assert_ne!(patched_bob_bytes, b"OLD_BOB");
        assert!(!patched_bob_bytes.windows(8).any(|w| w == sekiro_alice_uid.to_le_bytes()));
        assert!(patched_bob_bytes.windows(8).any(|w| w == sekiro_bob_uid.to_le_bytes()));
        assert!(sl2_patcher::patch_bnd4_sl2_steam_id(&mut patched_bob_bytes, sekiro_bob_uid, None).is_none());
    }

    #[test]
    fn strip_prefix_segs_handles_unicode_case_expansion_without_panic() {
        // Turkish capital I with dot above ('İ' = 2 bytes -> "i\u{307}" = 3 bytes in lowercase)
        let base = PathBuf::from(r"C:\İsmail\AppData");
        let target = PathBuf::from(r"C:\İsmail\AppData\Game\slot1.sav");
        let segs = strip_prefix_segs(&target, &base).unwrap();
        assert_eq!(segs, vec!["Game".to_string(), "slot1.sav".to_string()]);
    }

    #[test]
    fn corrupt_snapshot_zip_never_wipes_live_saves_on_restore() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let save_root = tmp.path().join("saves");
        let game_dir = tmp.path().join("Galgame");
        let save_dir = game_dir.join("savedata");
        std::fs::create_dir_all(&save_dir).unwrap();
        std::fs::write(save_dir.join("slot1.sav"), b"LIVE_GOOD_SAVE").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(
            &conn,
            "Galgame",
            &game_dir.to_string_lossy(),
            vec![save_dir.to_string_lossy().into_owned()],
        )
        .unwrap();

        // Create snapshot, then corrupt its zip payload entry while keeping manifest.json
        let snap = create_custom_snapshot(&conn, &save_root, &game.id, "good", None).unwrap();
        std::fs::write(save_dir.join("slot1.sav"), b"MODIFIED_LIVE_SAVE").unwrap();

        // Rewrite snapshot ZIP with missing archive entry referenced by manifest
        let bad_zip = PathBuf::from(&snap.backup_path);
        {
            let m = SnapshotManifest {
                version: 2,
                game_id: game.id.clone(),
                label: "bad".into(),
                created_at: 100,
                clean_extra_files: true,
                roots: vec![SnapshotRootManifest {
                    index: 0,
                    original_path: save_dir.to_string_lossy().into_owned(),
                    is_dir: true,
                }],
                portable_roots: vec![],
                files: vec![SnapshotFileManifest {
                    archive_path: "files/0/missing.sav".into(),
                    original_path: save_dir.join("missing.sav").to_string_lossy().into_owned(),
                    sha256: "deadbeef".into(),
                    size_bytes: 10,
                    root_index: Some(0),
                    rel_in_root: Some("missing.sav".into()),
                }],
            };
            let f = File::create(&bad_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            w.start_file("manifest.json", SimpleFileOptions::default()).unwrap();
            w.write_all(serde_json::to_string(&m).unwrap().as_bytes()).unwrap();
            w.finish().unwrap();
        }

        let err = restore_custom_snapshot(&conn, &save_root, &snap.id).unwrap_err();
        let _ = err;
        // Live save file MUST still exist and be completely untouched!
        assert_eq!(
            std::fs::read(save_dir.join("slot1.sav")).unwrap(),
            b"MODIFIED_LIVE_SAVE"
        );
    }
}
