use crate::error::AppError;
use crate::models::SteamScanSummary;
use rusqlite::{params, Connection};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub enum VdfValue {
    Str(String),
    Map(BTreeMap<String, VdfValue>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSteamGame {
    pub app_id: String,
    pub name: String,
    pub install_dir: PathBuf,
    pub cover_path: Option<PathBuf>,
}

pub fn detect_steam_path(override_path: Option<&str>) -> Option<PathBuf> {
    if let Some(ov) = override_path {
        let trimmed = ov.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_dir() {
                return Some(p);
            }
        }
    }

    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;

        if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam") {
            if let Ok(path_str) = hkcu.get_value::<String, _>("SteamPath") {
                let p = PathBuf::from(path_str.replace('/', "\\"));
                if p.is_dir() {
                    return Some(p);
                }
            }
        }

        if let Ok(hklm) =
            RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\Valve\Steam")
        {
            if let Ok(path_str) = hklm.get_value::<String, _>("InstallPath") {
                let p = PathBuf::from(path_str);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }

    let fallback = PathBuf::from(r"C:\Program Files (x86)\Steam");
    if fallback.is_dir() {
        return Some(fallback);
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Str(String),
    OpenBrace,
    CloseBrace,
}

fn tokenize_vdf(input: &str) -> Result<Vec<Token>, AppError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // Skip // line comments
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '{' {
            tokens.push(Token::OpenBrace);
            i += 1;
            continue;
        }
        if ch == '}' {
            tokens.push(Token::CloseBrace);
            i += 1;
            continue;
        }
        if ch == '"' {
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < chars.len() {
                let c = chars[i];
                if c == '\\' && i + 1 < chars.len() {
                    let next = chars[i + 1];
                    match next {
                        '\\' => s.push('\\'),
                        '"' => s.push('"'),
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        other => s.push(other),
                    }
                    i += 2;
                    continue;
                }
                if c == '"' {
                    closed = true;
                    i += 1;
                    break;
                }
                s.push(c);
                i += 1;
            }
            if !closed {
                return Err(AppError::InvalidInput("VDF 引号未闭合".into()));
            }
            tokens.push(Token::Str(s));
            continue;
        }
        // Unquoted bare token
        let mut s = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '{' && chars[i] != '}' {
            s.push(chars[i]);
            i += 1;
        }
        tokens.push(Token::Str(s));
    }

    Ok(tokens)
}

fn parse_map(tokens: &[Token], idx: &mut usize) -> Result<BTreeMap<String, VdfValue>, AppError> {
    let mut map = BTreeMap::new();
    while *idx < tokens.len() {
        match &tokens[*idx] {
            Token::CloseBrace => {
                *idx += 1;
                break;
            }
            Token::Str(key) => {
                let k = key.to_lowercase();
                *idx += 1;
                if *idx >= tokens.len() {
                    break;
                }
                match &tokens[*idx] {
                    Token::Str(val) => {
                        map.insert(k, VdfValue::Str(val.clone()));
                        *idx += 1;
                    }
                    Token::OpenBrace => {
                        *idx += 1;
                        let nested = parse_map(tokens, idx)?;
                        map.insert(k, VdfValue::Map(nested));
                    }
                    Token::CloseBrace => {
                        return Err(AppError::InvalidInput("VDF 缺少键对应的值".into()));
                    }
                }
            }
            Token::OpenBrace => {
                *idx += 1;
                let _ = parse_map(tokens, idx)?;
            }
        }
    }
    Ok(map)
}

pub fn parse_vdf(input: &str) -> Result<BTreeMap<String, VdfValue>, AppError> {
    let tokens = tokenize_vdf(input)?;
    let mut idx = 0;
    parse_map(&tokens, &mut idx)
}

pub fn parse_library_folders(vdf_content: &str, steam_root: &Path) -> Result<Vec<PathBuf>, AppError> {
    let parsed = parse_vdf(vdf_content)?;
    let mut libs = Vec::new();
    let mut seen = HashSet::new();

    let mut push_lib = |p: PathBuf| {
        let key = p.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            libs.push(p);
        }
    };

    push_lib(steam_root.to_path_buf());

    let root_map = match parsed.get("libraryfolders") {
        Some(VdfValue::Map(m)) => m,
        _ => &parsed,
    };

    for (k, v) in root_map {
        if !k.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        match v {
            VdfValue::Str(path_str) => {
                push_lib(PathBuf::from(path_str.replace('/', "\\")));
            }
            VdfValue::Map(entry) => {
                if let Some(VdfValue::Str(path_str)) = entry.get("path") {
                    push_lib(PathBuf::from(path_str.replace('/', "\\")));
                }
            }
        }
    }

    Ok(libs)
}

fn is_ignored_steam_app(app_id: &str, name: &str) -> bool {
    if app_id == "228980" {
        return true; // Steamworks Common Redistributables
    }
    let lower = name.to_lowercase();
    lower.starts_with("proton ") || lower.starts_with("steam linux runtime")
}

fn score_cover_filename(file_name_lower: &str) -> i32 {
    let is_image = file_name_lower.ends_with(".jpg")
        || file_name_lower.ends_with(".jpeg")
        || file_name_lower.ends_with(".png")
        || file_name_lower.ends_with(".webp");
    if !is_image {
        return -1;
    }
    if file_name_lower.contains("_blur")
        || file_name_lower.starts_with("logo")
        || file_name_lower.starts_with("markers")
    {
        return -1;
    }
    let stem = file_name_lower
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(file_name_lower);

    if stem == "library_600x900_schinese" {
        return 100;
    }
    if stem == "library_600x900" {
        return 95;
    }
    if stem.starts_with("library_600x900") {
        return 90;
    }
    if stem == "library_capsule_schinese" {
        return 85;
    }
    if stem == "library_capsule" {
        return 80;
    }
    if stem.starts_with("library_capsule") {
        return 75;
    }
    if stem == "header_schinese" || stem == "library_header_schinese" {
        return 70;
    }
    if stem == "header" || stem == "library_header" || stem.starts_with("header_") {
        return 65;
    }
    if stem == "library_hero_schinese" {
        return 50;
    }
    if stem == "library_hero" || stem.starts_with("library_hero") {
        return 45;
    }
    // 40-char hex hash icon/capsule files in Steam cache
    if stem.len() == 40 && stem.chars().all(|c| c.is_ascii_hexdigit()) {
        return 30;
    }
    10
}

pub fn find_local_cover(steam_root: &Path, app_id: &str) -> Option<PathBuf> {
    let cache = steam_root.join("appcache").join("librarycache");
    let mut best: Option<(i32, PathBuf)> = None;

    let app_dir = cache.join(app_id);
    if app_dir.is_dir() {
        for entry in walkdir::WalkDir::new(&app_dir)
            .max_depth(2)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_lowercase();
            let score = score_cover_filename(&fname);
            if score < 0 {
                continue;
            }
            if best.as_ref().map_or(true, |(bs, _)| score > *bs) {
                best = Some((score, entry.path().to_path_buf()));
            }
        }
    }

    if best.is_some() {
        return best.map(|(_, p)| p);
    }

    // Legacy flat librarycache/<appid>_*.jpg fallback
    let legacy_candidates = [
        (100, cache.join(format!("{app_id}_library_600x900_schinese.jpg"))),
        (95, cache.join(format!("{app_id}_library_600x900.jpg"))),
        (80, cache.join(format!("{app_id}_library_capsule.jpg"))),
        (65, cache.join(format!("{app_id}_header.jpg"))),
        (30, cache.join(format!("{app_id}_icon.jpg"))),
    ];
    for (score, p) in legacy_candidates {
        if p.is_file() && best.as_ref().map_or(true, |(bs, _)| score > *bs) {
            best = Some((score, p));
        }
    }

    best.map(|(_, p)| p)
}

pub fn refresh_missing_covers(conn: &Connection, steam_root: &Path) -> Result<(), AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, steam_app_id, cover_path FROM games WHERE source = 'steam' AND steam_app_id IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;

    let mut updates: Vec<(String, String)> = Vec::new();
    for r in rows {
        let (id, app_id, existing) = r?;
        let needs_refresh = match existing {
            None => true,
            Some(ref p) => p.trim().is_empty() || !Path::new(p).is_file(),
        };
        if needs_refresh {
            if let Some(found) = find_local_cover(steam_root, &app_id) {
                updates.push((id, found.to_string_lossy().into_owned()));
            }
        }
    }
    drop(stmt);

    if updates.is_empty() {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> Result<(), AppError> {
        let mut stmt = conn.prepare("UPDATE games SET cover_path = ?1 WHERE id = ?2")?;
        for (id, cover) in updates {
            stmt.execute(params![cover, id])?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

pub fn scan_steam_games(steam_root: &Path) -> Result<Vec<DiscoveredSteamGame>, AppError> {
    scan_steam_games_with_known_covers(steam_root, &HashSet::new())
}

fn scan_steam_games_with_known_covers(
    steam_root: &Path,
    skip_cover_app_ids: &HashSet<String>,
) -> Result<Vec<DiscoveredSteamGame>, AppError> {
    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");
    let libraries = if vdf_path.is_file() {
        let content = std::fs::read_to_string(&vdf_path)?;
        parse_library_folders(&content, steam_root)?
    } else {
        vec![steam_root.to_path_buf()]
    };

    let mut games = Vec::new();
    let mut seen_app_ids = HashSet::new();

    for lib in libraries {
        let steamapps = lib.join("steamapps");
        if !steamapps.is_dir() {
            continue;
        }
        let entries = match std::fs::read_dir(&steamapps) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().to_string();
            if !file_name.starts_with("appmanifest_") || !file_name.ends_with(".acf") {
                continue;
            }
            let content = match std::fs::read_to_string(entry.path()) {
                Ok(c) => c,
                Err(_) => continue,
            };
            let parsed = match parse_vdf(&content) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let app_state = match parsed.get("appstate") {
                Some(VdfValue::Map(m)) => m,
                _ => continue,
            };
            let app_id = match app_state.get("appid") {
                Some(VdfValue::Str(s)) => s.trim().to_string(),
                _ => continue,
            };
            let name = match app_state.get("name") {
                Some(VdfValue::Str(s)) => s.trim().to_string(),
                _ => continue,
            };
            let installdir = match app_state.get("installdir") {
                Some(VdfValue::Str(s)) => s.trim().to_string(),
                _ => continue,
            };

            if app_id.is_empty()
                || name.is_empty()
                || installdir.is_empty()
                || is_ignored_steam_app(&app_id, &name)
            {
                continue;
            }
            if !seen_app_ids.insert(app_id.clone()) {
                continue;
            }

            let game_dir = steamapps.join("common").join(&installdir);
            if !game_dir.is_dir() {
                continue;
            }

            let cover_path = if skip_cover_app_ids.contains(&app_id) {
                None
            } else {
                find_local_cover(steam_root, &app_id)
            };
            games.push(DiscoveredSteamGame {
                app_id,
                name,
                install_dir: game_dir,
                cover_path,
            });
        }
    }

    Ok(games)
}

pub fn sync_steam_games(
    conn: &Connection,
    steam_root: &Path,
) -> Result<SteamScanSummary, AppError> {
    sync_steam_games_with_covers(conn, steam_root, None)
}

pub fn sync_steam_games_with_covers(
    conn: &Connection,
    steam_root: &Path,
    covers_dir: Option<&Path>,
) -> Result<SteamScanSummary, AppError> {
    struct ExistingRow {
        id: String,
        cover_path: Option<String>,
        name: String,
        name_customized: i64,
        install_dir: String,
        has_anti_cheat_cached: Option<i64>,
    }

    let mut existing_map: HashMap<String, ExistingRow> = HashMap::new();
    let mut skip_cover_app_ids = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT steam_app_id, id, cover_path, name, name_customized, install_dir, has_anti_cheat_cached
             FROM games WHERE steam_app_id IS NOT NULL AND TRIM(steam_app_id) != ''",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ExistingRow {
                    id: row.get(1)?,
                    cover_path: row.get(2)?,
                    name: row.get(3)?,
                    name_customized: row.get(4)?,
                    install_dir: row.get(5)?,
                    has_anti_cheat_cached: row.get(6)?,
                },
            ))
        })?;
        for row in rows {
            let (app_id, info) = row?;
            let valid_cover = info
                .cover_path
                .as_deref()
                .map(|p| !p.trim().is_empty() && Path::new(p).is_file())
                .unwrap_or(false);
            if valid_cover {
                skip_cover_app_ids.insert(app_id.clone());
            }
            existing_map.insert(app_id, info);
        }
    }

    let discovered = scan_steam_games_with_known_covers(steam_root, &skip_cover_app_ids)?;
    let anti_cheat_flags: Vec<i64> = discovered
        .iter()
        .map(|g| {
            let install_str = g.install_dir.to_string_lossy();
            if let Some(ex) = existing_map.get(&g.app_id) {
                if let Some(cached) = ex.has_anti_cheat_cached {
                    if ex.install_dir.eq_ignore_ascii_case(&install_str) {
                        return cached;
                    }
                }
            }
            if crate::launcher::detect_anti_cheat(&g.install_dir) {
                1
            } else {
                0
            }
        })
        .collect();

    let now = chrono::Utc::now().timestamp();
    let mut added = 0usize;
    let mut updated = 0usize;

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let tx_res = (|| -> Result<Vec<String>, AppError> {
        let mut update_stmt = conn.prepare(
            "UPDATE games
             SET name = ?1,
                 install_dir = ?2,
                 cover_path = ?3,
                 sync_key = CASE WHEN TRIM(sync_key) = '' THEN ?4 ELSE sync_key END,
                 has_anti_cheat_cached = ?5,
                 keep_when_uninstalled = 0
             WHERE id = ?6",
        )?;
        let mut insert_stmt = conn.prepare(
            "INSERT INTO games (id, name, source, steam_app_id, sync_key, sync_patch_policy, install_dir, cover_path, ludusavi_title, custom_save_paths, has_anti_cheat_cached, created_at)
             VALUES (?1, ?2, 'steam', ?3, ?4, 'inherit', ?5, ?6, NULL, '[]', ?7, ?8)",
        )?;

        for (g, &ac_flag) in discovered.iter().zip(anti_cheat_flags.iter()) {
            let install_str = g.install_dir.to_string_lossy().into_owned();
            let cover_str = g
                .cover_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());

            if let Some(ex) = existing_map.get(&g.app_id) {
                let keep_custom = ex
                    .cover_path
                    .as_deref()
                    .map(|p| !p.trim().is_empty() && Path::new(p).is_file())
                    .unwrap_or(false);
                let final_cover = if keep_custom {
                    ex.cover_path.clone()
                } else {
                    cover_str.or_else(|| ex.cover_path.clone())
                };
                let final_name = if ex.name_customized != 0 {
                    ex.name.as_str()
                } else {
                    g.name.as_str()
                };
                let sync_key = crate::db::compute_game_sync_key(
                    "steam",
                    Some(&g.app_id),
                    final_name,
                    &ex.id,
                );
                update_stmt.execute(params![
                    final_name,
                    install_str,
                    final_cover,
                    sync_key,
                    ac_flag,
                    ex.id
                ])?;
                updated += 1;
            } else {
                let id = uuid::Uuid::new_v4().to_string();
                let sync_key =
                    crate::db::compute_game_sync_key("steam", Some(&g.app_id), &g.name, &id);
                insert_stmt.execute(params![
                    id,
                    g.name,
                    g.app_id,
                    sync_key,
                    install_str,
                    cover_str,
                    ac_flag,
                    now
                ])?;
                added += 1;
            }
        }

        // Auto-delete empty uninstalled Steam games (0 snapshots & 0 mods) so they don't linger
        // as zombie entries, while keeping uninstalled games that still hold save snapshots or mods.
        crate::db::prune_empty_uninstalled_games(conn)
    })();

    let pruned_ids = match tx_res {
        Ok(ids) => {
            conn.execute_batch("COMMIT;")?;
            ids
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    };

    if let Some(cdir) = covers_dir {
        for gid in &pruned_ids {
            crate::db::delete_game_cover_files(cdir, gid);
        }
    }

    Ok(SteamScanSummary {
        steam_root: Some(steam_root.to_string_lossy().into_owned()),
        added,
        updated,
        total: discovered.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_multi_drive_vdf_and_acf_manifests() {
        let root = tempdir().unwrap();
        let steam_root = root.path().join("Steam");
        let drive_d = root.path().join("D_SteamLibrary");

        std::fs::create_dir_all(steam_root.join("steamapps/common/GameOne")).unwrap();
        std::fs::create_dir_all(steam_root.join("appcache/librarycache")).unwrap();
        std::fs::create_dir_all(drive_d.join("steamapps/common/SenrenBanka")).unwrap();
        std::fs::create_dir_all(drive_d.join("steamapps/common/Steamworks Shared")).unwrap();

        std::fs::write(
            steam_root.join("appcache/librarycache/1144400_library_600x900.jpg"),
            b"fake-jpg",
        )
        .unwrap();

        let vdf = format!(
            r#"
            "libraryfolders"
            {{
                "0"
                {{
                    "path" "{}"
                    "label" ""
                }}
                "1"
                {{
                    "path" "{}"
                }}
            }}
            "#,
            steam_root.to_string_lossy().replace('\\', "\\\\"),
            drive_d.to_string_lossy().replace('\\', "\\\\")
        );
        std::fs::write(steam_root.join("steamapps/libraryfolders.vdf"), vdf).unwrap();

        std::fs::write(
            steam_root.join("steamapps/appmanifest_1001.acf"),
            r#"
            "AppState"
            {
                "appid" "1001"
                "name" "Game One"
                "installdir" "GameOne"
            }
            "#,
        )
        .unwrap();

        std::fs::write(
            drive_d.join("steamapps/appmanifest_1144400.acf"),
            r#"
            "AppState"
            {
                "appid" "1144400"
                "name" "Senren * Banka"
                "installdir" "SenrenBanka"
            }
            "#,
        )
        .unwrap();

        // Should be filtered out (228980 = Steamworks Common Redistributables)
        std::fs::write(
            drive_d.join("steamapps/appmanifest_228980.acf"),
            r#"
            "AppState"
            {
                "appid" "228980"
                "name" "Steamworks Common Redistributables"
                "installdir" "Steamworks Shared"
            }
            "#,
        )
        .unwrap();

        let mut games = scan_steam_games(&steam_root).unwrap();
        games.sort_by(|a, b| a.app_id.cmp(&b.app_id));

        assert_eq!(games.len(), 2);
        assert_eq!(games[0].app_id, "1001");
        assert_eq!(games[0].name, "Game One");
        assert!(games[0].cover_path.is_none());

        assert_eq!(games[1].app_id, "1144400");
        assert_eq!(games[1].name, "Senren * Banka");
        assert!(games[1].cover_path.is_some());
    }

    #[test]
    fn finds_schinese_and_nested_hash_steam_covers() {
        let root = tempdir().unwrap();
        let steam_root = root.path().join("Steam");
        let cache = steam_root.join("appcache/librarycache");

        // Case 1: 730 with _schinese, blur, and hash icon
        let dir_730 = cache.join("730");
        std::fs::create_dir_all(&dir_730).unwrap();
        std::fs::write(
            dir_730.join("8dbc71957312bbd3baea65848b545be9eae2a355.jpg"),
            b"icon",
        )
        .unwrap();
        std::fs::write(dir_730.join("library_hero_blur_schinese.jpg"), b"blur").unwrap();
        std::fs::write(dir_730.join("library_600x900_schinese.jpg"), b"capsule").unwrap();

        let cover_730 = find_local_cover(&steam_root, "730").unwrap();
        assert_eq!(
            cover_730.file_name().unwrap().to_string_lossy(),
            "library_600x900_schinese.jpg"
        );

        // Case 2: 1030300 with nested 40-char hash folders
        let dir_1030300 = cache.join("1030300");
        let h_capsule = dir_1030300.join("93637c34351160eaa7d7ff0cce69cb4312abb819");
        let h_logo = dir_1030300.join("98878a81ca9047352403db7e19e3942239ea8bf1");
        let h_blur = dir_1030300.join("70d7e70ae2fd0f8a46661d4a425cd84479dc7a61");
        std::fs::create_dir_all(&h_capsule).unwrap();
        std::fs::create_dir_all(&h_logo).unwrap();
        std::fs::create_dir_all(&h_blur).unwrap();

        std::fs::write(h_logo.join("logo.png"), b"logo").unwrap();
        std::fs::write(h_blur.join("library_hero_blur.jpg"), b"blur").unwrap();
        std::fs::write(h_capsule.join("library_capsule.jpg"), b"capsule").unwrap();

        let cover_1030300 = find_local_cover(&steam_root, "1030300").unwrap();
        assert_eq!(
            cover_1030300.file_name().unwrap().to_string_lossy(),
            "library_capsule.jpg"
        );
    }

    #[test]
    fn sync_steam_games_prunes_empty_uninstalled_but_keeps_games_with_snapshots_and_revives_on_reinstall()
    {
        let root = tempdir().unwrap();
        let db_path = root.path().join("modvault.db");
        let conn = crate::db::init_db(&db_path).unwrap();

        let steam_root = root.path().join("Steam");
        let drive_d = root.path().join("D_SteamLibrary");
        let game_a_dir = steam_root.join("steamapps/common/GameEmpty");
        let game_b_dir = steam_root.join("steamapps/common/GameSaved");
        std::fs::create_dir_all(&game_a_dir).unwrap();
        std::fs::create_dir_all(&game_b_dir).unwrap();
        std::fs::create_dir_all(drive_d.join("steamapps/common")).unwrap();

        let vdf = format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" {{ "path" "{}" }} }}"#,
            steam_root.to_string_lossy().replace('\\', "\\\\"),
            drive_d.to_string_lossy().replace('\\', "\\\\"),
        );
        std::fs::write(steam_root.join("steamapps/libraryfolders.vdf"), vdf).unwrap();

        let acf_a = steam_root.join("steamapps/appmanifest_2001.acf");
        let acf_b = steam_root.join("steamapps/appmanifest_2002.acf");
        std::fs::write(
            &acf_a,
            r#""AppState" { "appid" "2001" "name" "Game Empty" "installdir" "GameEmpty" }"#,
        )
        .unwrap();
        std::fs::write(
            &acf_b,
            r#""AppState" { "appid" "2002" "name" "Game Saved" "installdir" "GameSaved" }"#,
        )
        .unwrap();

        sync_steam_games(&conn, &steam_root).unwrap();
        let all = crate::db::list_games(&conn).unwrap();
        let ga = all.iter().find(|g| g.name == "Game Empty").unwrap().clone();
        let gb = all.iter().find(|g| g.name == "Game Saved").unwrap().clone();

        crate::db::set_game_workspace(&conn, &ga.id, true).unwrap();
        crate::db::set_game_workspace(&conn, &gb.id, true).unwrap();
        crate::db::create_game_group(&conn, "RPG").unwrap();
        crate::db::set_game_group(&conn, &gb.id, "RPG").unwrap();

        // Give Game B a save snapshot
        conn.execute(
            "INSERT INTO save_snapshots (id, game_id, engine, label, backup_path, file_count, total_bytes, created_at)
             VALUES ('snap-b', ?1, 'custom', '进度1', 'C:/fake/snap.zip', 1, 100, 1700000000)",
            params![gb.id],
        )
        .unwrap();

        // Simulate uninstalling both games on Steam while leaving leftover SaveData inside their folders
        std::fs::create_dir_all(game_a_dir.join("SaveData")).unwrap();
        std::fs::write(game_a_dir.join("SaveData/saveTable.sf"), b"LEFTOVER_A").unwrap();
        std::fs::create_dir_all(game_b_dir.join("SaveData")).unwrap();
        std::fs::write(game_b_dir.join("SaveData/saveTable.sf"), b"LEFTOVER_B").unwrap();
        std::fs::remove_file(&acf_a).unwrap();
        std::fs::remove_file(&acf_b).unwrap();

        sync_steam_games(&conn, &steam_root).unwrap();

        assert!(crate::db::get_game(&conn, &ga.id).is_err());
        let gb_after = crate::db::get_game(&conn, &gb.id).unwrap();
        assert!(gb_after.in_workspace);
        assert!(!gb_after.dir_exists);
        assert_eq!(gb_after.group_name, "RPG");
        assert_eq!(gb_after.snapshot_count, 1);

        // Simulate reinstalling Game Empty and Game B onto D: drive -> both are recognized cleanly
        std::fs::write(
            &acf_a,
            r#""AppState" { "appid" "2001" "name" "Game Empty" "installdir" "GameEmpty" }"#,
        )
        .unwrap();
        let game_b_reinstalled = drive_d.join("steamapps/common/GameSaved");
        std::fs::create_dir_all(&game_b_reinstalled).unwrap();
        std::fs::write(
            drive_d.join("steamapps/appmanifest_2002.acf"),
            r#""AppState" { "appid" "2002" "name" "Game Saved" "installdir" "GameSaved" }"#,
        )
        .unwrap();

        sync_steam_games(&conn, &steam_root).unwrap();

        let all_after_reinstall = crate::db::list_games(&conn).unwrap();
        let ga_reinstalled = all_after_reinstall
            .iter()
            .find(|g| g.name == "Game Empty")
            .unwrap();
        assert!(ga_reinstalled.dir_exists);

        let gb_revived = crate::db::get_game(&conn, &gb.id).unwrap();
        assert!(gb_revived.dir_exists);
        assert!(gb_revived.in_workspace);
        assert_eq!(gb_revived.group_name, "RPG");
        assert_eq!(gb_revived.snapshot_count, 1);
        assert_eq!(PathBuf::from(&gb_revived.install_dir), game_b_reinstalled);

        // User-renamed Steam game keeps its custom name across Steam rescans
        crate::db::rename_game(&conn, &gb_revived.id, "自定义译名").unwrap();
        sync_steam_games(&conn, &steam_root).unwrap();
        assert_eq!(crate::db::get_game(&conn, &gb_revived.id).unwrap().name, "自定义译名");
    }
}
