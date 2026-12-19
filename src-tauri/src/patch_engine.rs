use crate::db;
use crate::error::AppError;
use crate::models::{
    ConflictItem, DirectoryAuditEntry, DisablePatchResult, EnablePatchResult, ExeCaptureSession,
    ExeCaptureStatus, FinalizeExeCaptureResult, HardlinkDedupResult, ImportPatchInput,
    InspectFileEntry, InspectPatchResult, IntegrityIssue, IntegrityReport, Patch, PatchFileDetail,
    RelocatePatchResult, TargetDirOption,
};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;

pub fn normalize_rel_path(raw: &str) -> Result<String, AppError> {
    let replaced = raw.replace('\\', "/");
    let trimmed = replaced.trim_start_matches("./").trim_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("相对路径不能为空".into()));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return Err(AppError::InvalidInput(format!(
                "检测到不安全的文件路径: {raw}"
            )));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "无效的相对路径: {raw}"
        )));
    }
    Ok(parts.join("/"))
}

pub fn rel_path_key(rel_path: &str) -> String {
    rel_path.to_lowercase()
}

fn should_skip_noise_path(rel: &str) -> bool {
    let lower = rel.to_lowercase();
    lower == "__macosx"
        || lower.starts_with("__macosx/")
        || lower.ends_with("/.ds_store")
        || lower == ".ds_store"
        || lower.ends_with("/thumbs.db")
        || lower == "thumbs.db"
}

fn detect_source_kind(source: &Path) -> Result<&'static str, AppError> {
    if !source.exists() {
        return Err(AppError::NotFound(format!(
            "找不到路径: {}",
            source.display()
        )));
    }
    if source.is_dir() {
        return Ok("folder");
    }
    let ext = source
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "zip" => Ok("zip"),
        "7z" => Ok("7z"),
        "rar" => Ok("rar"),
        _ => Err(AppError::UnsupportedFormat(format!(
            "不支持的补丁格式 (.{ext})，目前支持 .zip、.7z、.rar 与文件夹"
        ))),
    }
}

pub fn sha256_file(path: &Path) -> Result<String, AppError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn copy_reader_and_sha256<R: Read + ?Sized>(reader: &mut R, dst: &Path) -> Result<(String, i64), AppError> {
    let mut writer = File::create(dst)?;
    let mut hasher = Sha256::new();
    let mut total = 0i64;
    let mut buf = [0u8; 65536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
        total += n as i64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

pub fn set_readonly_flag(path: &Path, readonly: bool) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() != readonly {
            perms.set_readonly(readonly);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

pub fn remove_file_force(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            set_readonly_flag(path, false);
            std::fs::remove_file(path)
        }
        Err(err) => Err(err),
    }
}

pub fn remove_dir_all_force(path: &Path) -> io::Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    if !path.exists() {
        return Ok(());
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for entry in WalkDir::new(path).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_dir() {
            dirs.push(entry.into_path());
        } else {
            files.push(entry.into_path());
        }
    }
    if !files.is_empty() {
        let next_idx = AtomicUsize::new(0);
        let workers = parallel_worker_count(files.len());
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= files.len() {
                        break;
                    }
                    let _ = remove_file_force(&files[i]);
                });
            }
        });
    }
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in dirs {
        let _ = std::fs::remove_dir(&d);
    }
    if path.exists() {
        std::fs::remove_dir_all(path)?;
    }
    Ok(())
}

const KNOWN_STRUCTURAL_DIRS: &[&str] = &[
    "game",
    "mods",
    "mod",
    "data",
    "bin",
    "binaries",
    "content",
    "paks",
    "~mods",
    "bepinex",
    "plugins",
    "patchers",
    "core",
    "config",
    "archive",
    "r6",
    "red4ext",
    "engine",
    "scripts",
    "textures",
    "meshes",
    "sound",
    "audio",
    "savedata",
    "nativepc",
    "natives",
    "reframework",
    "ue4ss",
    "logicmods",
    "shaders",
    "localization",
    "ui",
    "assets",
    "resources",
    "movie",
    "movie_dlc",
    "x64",
    "x86",
    "win64",
    "system",
    "plugin",
];

const PROXY_LOADER_FILES: &[&str] = &[
    "dinput8.dll",
    "dxgi.dll",
    "winmm.dll",
    "version.dll",
    "winhttp.dll",
    "bink2w64.dll",
    "xinput1_3.dll",
    "xinput1_4.dll",
    "dsound.dll",
    "opengl32.dll",
    "mod_loader_config.ini",
    "doorstop_config.ini",
];

#[derive(Default)]
struct GameDirProfile {
    install_dir: Option<PathBuf>,
    exe_dir: String,
    root_dirs: HashSet<String>,
    /// Shallowest top-level dirs inside install_dir (depth 1) for targeted first-segment probes
    direct_top_dirs: Vec<String>,
    /// Lowercase directory name -> shallowest parent subdir inside install_dir (depth 1..2, non-empty)
    sub_entry_parents: HashMap<String, (usize, String)>,
    paks_dir: Option<String>,
    bepinex_plugins_dir: Option<String>,
    has_data_dir: bool,
    has_redengine_archive: bool,
    has_mods_dir: Option<String>,
    has_loader_in_exe: bool,
    target_dir_options: Vec<TargetDirOption>,
}

fn is_ignored_game_subdir(name_lower: &str) -> bool {
    matches!(
        name_lower,
        ".git"
            | "crashdumps"
            | "easyanticheat"
            | "_commonredist"
            | "redist"
            | "directx"
            | "shader_cache"
            | "logs"
    )
}

fn is_non_main_exe(name_lower: &str) -> bool {
    name_lower.contains("unins")
        || name_lower.contains("crash")
        || name_lower.contains("redist")
        || name_lower.contains("setup")
        || name_lower.contains("report")
        || name_lower.contains("start_protected_game")
        || name_lower.contains("easyanticheat")
        || name_lower.contains("ueprereq")
}

fn push_dir_option(opts: &mut Vec<TargetDirOption>, seen: &mut HashSet<String>, rel: &str, label: String) {
    let key = rel.trim_matches('/').to_lowercase();
    if seen.insert(key) {
        opts.push(TargetDirOption {
            rel_path: rel.trim_matches('/').to_string(),
            label,
        });
    }
}

fn analyze_game_dir(install_dir: &Path) -> GameDirProfile {
    let mut profile = GameDirProfile {
        install_dir: Some(install_dir.to_path_buf()),
        ..Default::default()
    };
    if !install_dir.is_dir() {
        profile
            .target_dir_options
            .push(TargetDirOption { rel_path: String::new(), label: "游戏根目录".into() });
        return profile;
    }

    let mut best_exe: Option<(u64, String)> = None;
    let mut direct_top_dirs = Vec::new();
    let mut loader_dirs = HashSet::new();

    // Only traverse directories up to depth 3 to avoid indexing 60k+ game assets into memory.
    for entry in WalkDir::new(install_dir)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if !e.file_type().is_dir() {
                return false;
            }
            let lower = e.file_name().to_string_lossy().to_lowercase();
            !is_ignored_game_subdir(&lower)
        })
        .filter_map(Result::ok)
    {
        if entry.depth() == 0 || !entry.file_type().is_dir() {
            continue;
        }
        let Ok(rel_os) = entry.path().strip_prefix(install_dir) else {
            continue;
        };
        let rel = rel_os.to_string_lossy().replace('\\', "/");
        let name_lower = entry.file_name().to_string_lossy().to_lowercase();
        let parent_rel = rel.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        let parent_lower = parent_rel.to_lowercase();

        if entry.depth() == 1 {
            profile.root_dirs.insert(name_lower.clone());
            direct_top_dirs.push(rel.clone());
            if name_lower == "data" {
                profile.has_data_dir = true;
            }
            if name_lower == "mods" && profile.has_mods_dir.is_none() {
                profile.has_mods_dir = Some(rel.clone());
            }
            if name_lower == "bepinex" {
                profile.bepinex_plugins_dir = Some(format!("{rel}/plugins"));
            }
        } else {
            let depth = entry.depth();
            profile
                .sub_entry_parents
                .entry(name_lower.clone())
                .and_modify(|cur| {
                    if depth < cur.0 {
                        *cur = (depth, parent_rel.to_string());
                    }
                })
                .or_insert_with(|| (depth, parent_rel.to_string()));

            if name_lower == "mods" {
                profile.has_mods_dir = Some(rel.clone());
            }
            if name_lower == "paks" && parent_lower.ends_with("content") {
                profile.paks_dir = Some(rel.clone());
            }
            if name_lower == "plugins" && parent_lower.ends_with("bepinex") {
                profile.bepinex_plugins_dir = Some(rel.clone());
            }
            if name_lower == "bepinex" && profile.bepinex_plugins_dir.is_none() {
                profile.bepinex_plugins_dir = Some(format!("{rel}/plugins"));
            }
            if name_lower == "pc" && parent_lower == "archive" {
                profile.has_redengine_archive = true;
            }
        }
    }

    // Shallow scan depth 1..=2 files specifically for primary .exe & proxy loader DLLs,
    // without touching deep asset folders like www/data or Content/Paks.
    let mut file_scan_dirs: Vec<(String, PathBuf)> = vec![(String::new(), install_dir.to_path_buf())];
    for top in &direct_top_dirs {
        let p = install_dir.join(top);
        if p.is_dir() {
            file_scan_dirs.push((top.clone(), p.clone()));
            if let Ok(sub_rd) = std::fs::read_dir(&p) {
                for sub_e in sub_rd.flatten() {
                    if sub_e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        let sub_name = sub_e.file_name().to_string_lossy().into_owned();
                        if !is_ignored_game_subdir(&sub_name.to_lowercase()) {
                            file_scan_dirs.push((format!("{top}/{sub_name}"), sub_e.path()));
                        }
                    }
                }
            }
        }
    }
    for (parent_rel, dir_path) in file_scan_dirs {
        let Ok(rd) = std::fs::read_dir(&dir_path) else {
            continue;
        };
        let parent_lower = parent_rel.to_lowercase();
        for entry in rd.flatten() {
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let name_lower = entry.file_name().to_string_lossy().to_lowercase();
            if PROXY_LOADER_FILES.contains(&name_lower.as_str()) {
                loader_dirs.insert(parent_lower.clone());
            }
            if name_lower.ends_with(".exe") && !is_non_main_exe(&name_lower) {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                match &best_exe {
                    None => best_exe = Some((size, parent_rel.clone())),
                    Some((cur_sz, _)) if size > *cur_sz => {
                        best_exe = Some((size, parent_rel.clone()))
                    }
                    _ => {}
                }
            }
        }
    }

    if let Some((_, dir)) = best_exe {
        profile.exe_dir = dir;
    }
    profile.has_loader_in_exe = loader_dirs.contains(&profile.exe_dir.to_lowercase());
    profile.direct_top_dirs = direct_top_dirs.clone();

    // Build clean prioritized quick-select options
    let mut seen = HashSet::new();
    push_dir_option(&mut profile.target_dir_options, &mut seen, "", "游戏根目录".into());

    if !profile.exe_dir.is_empty() {
        let exe = profile.exe_dir.clone();
        push_dir_option(
            &mut profile.target_dir_options,
            &mut seen,
            &exe,
            format!("{exe} (主程序)"),
        );
        push_dir_option(
            &mut profile.target_dir_options,
            &mut seen,
            &format!("{exe}/mods"),
            format!("{exe}/mods (插件)"),
        );
    } else if let Some(ref mods_dir) = profile.has_mods_dir {
        push_dir_option(
            &mut profile.target_dir_options,
            &mut seen,
            mods_dir,
            format!("{mods_dir} (插件)"),
        );
    }

    if let Some(ref paks) = profile.paks_dir {
        let paks_mods = format!("{paks}/~mods");
        push_dir_option(
            &mut profile.target_dir_options,
            &mut seen,
            &paks_mods,
            format!("{paks_mods} (UE4/5)"),
        );
    }
    if let Some(ref bep) = profile.bepinex_plugins_dir {
        push_dir_option(
            &mut profile.target_dir_options,
            &mut seen,
            bep,
            format!("{bep} (BepInEx)"),
        );
    }
    if profile.has_data_dir {
        push_dir_option(
            &mut profile.target_dir_options,
            &mut seen,
            "Data",
            "Data (模组数据)".into(),
        );
    }
    if profile.has_redengine_archive {
        push_dir_option(
            &mut profile.target_dir_options,
            &mut seen,
            "archive/pc/mod",
            "archive/pc/mod".into(),
        );
    }
    for top in direct_top_dirs {
        if profile.target_dir_options.len() >= 6 {
            break;
        }
        push_dir_option(&mut profile.target_dir_options, &mut seen, &top, top.clone());
    }

    profile
}

fn compute_wrapper_prefix(
    entries: &[InspectFileEntry],
    existing_root_dirs: &HashSet<String>,
) -> Option<String> {
    let mut paths: Vec<&str> = entries.iter().map(|e| e.rel_path.as_str()).collect();
    let mut stripped_segments: Vec<String> = Vec::new();

    loop {
        if paths.is_empty() {
            break;
        }
        let mut common_first: Option<&str> = None;
        let mut all_have_sub = true;

        for p in &paths {
            let Some((first, _rest)) = p.split_once('/') else {
                all_have_sub = false;
                break;
            };
            match common_first {
                None => common_first = Some(first),
                Some(prev) if prev == first => {}
                Some(_) => {
                    all_have_sub = false;
                    break;
                }
            }
        }

        if !all_have_sub {
            break;
        }
        let Some(seg) = common_first else {
            break;
        };
        let lower = seg.to_lowercase();
        // Never strip recognized engine/mod directories or directories already matching the game root
        if KNOWN_STRUCTURAL_DIRS.contains(&lower.as_str()) || existing_root_dirs.contains(&lower) {
            break;
        }
        stripped_segments.push(seg.to_string());
        paths = paths
            .into_iter()
            .filter_map(|p| p.split_once('/').map(|(_, rest)| rest))
            .collect();
    }

    if stripped_segments.is_empty() {
        None
    } else {
        Some(stripped_segments.join("/"))
    }
}

fn strip_prefix_path(rel_path: &str, prefix: &str) -> Option<String> {
    let target = format!("{prefix}/");
    let rest = rel_path.strip_prefix(&target)?;
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

fn apply_target_subdir(rel_path: &str, target_subdir: Option<&str>) -> Result<String, AppError> {
    let clean_rel = normalize_rel_path(rel_path)?;
    let trimmed_sub = target_subdir.unwrap_or("").trim();
    if trimmed_sub.is_empty() {
        return Ok(clean_rel);
    }
    let clean_sub = normalize_rel_path(trimmed_sub)?;
    Ok(format!("{clean_sub}/{clean_rel}"))
}

fn infer_target_subdir(
    effective_paths: &[&str],
    profile: &GameDirProfile,
) -> (String, Option<String>) {
    if effective_paths.is_empty() {
        return (String::new(), None);
    }

    // 1. Archive top-level directory matches an existing directory at game root
    for p in effective_paths {
        if let Some((first, _)) = p.split_once('/') {
            if profile.root_dirs.contains(&first.to_lowercase()) {
                return (String::new(), Some("已对齐游戏根目录结构".into()));
            }
        }
    }

    // 2. Archive first segment (folder or filename) matches an existing entry under a game subfolder
    let mut probed_first_segs: Vec<&str> = Vec::new();
    let mut seen_first = HashSet::new();
    for p in effective_paths {
        let first_raw = p.split_once('/').map(|(f, _)| f).unwrap_or(p);
        let first_lower = first_raw.to_lowercase();
        if let Some((_, parent_dir)) = profile.sub_entry_parents.get(&first_lower) {
            if !parent_dir.is_empty() {
                return (
                    parent_dir.clone(),
                    Some(format!("匹配游戏目录已有结构 ({parent_dir}/)")),
                );
            }
        }
        if seen_first.insert(first_lower) && probed_first_segs.len() < 16 {
            probed_first_segs.push(first_raw);
        }
    }
    if let Some(ref install_dir) = profile.install_dir {
        for top_dir in &profile.direct_top_dirs {
            let sub_base = install_dir.join(top_dir);
            for seg in &probed_first_segs {
                if sub_base.join(seg).exists() {
                    return (
                        top_dir.clone(),
                        Some(format!("匹配游戏目录已有结构 ({top_dir}/)")),
                    );
                }
            }
        }
    }

    // Inspect root-level files in effective_paths
    let root_files: Vec<String> = effective_paths
        .iter()
        .filter(|p| !p.contains('/'))
        .map(|p| p.to_lowercase())
        .collect();

    // 3. Proxy DLL / Mod Loader files belong next to the main .exe
    if !profile.exe_dir.is_empty()
        && root_files
            .iter()
            .any(|f| PROXY_LOADER_FILES.contains(&f.as_str()))
    {
        return (
            profile.exe_dir.clone(),
            Some(format!("自动对齐主程序目录 ({}/)", profile.exe_dir)),
        );
    }

    // 4. Archive starts with `mods/` (e.g. PauseTheGame packaged as `mods/PauseTheGame.dll`)
    if !profile.exe_dir.is_empty()
        && effective_paths
            .iter()
            .any(|p| p.to_lowercase().starts_with("mods/"))
    {
        return (
            profile.exe_dir.clone(),
            Some(format!("自动对齐主程序目录 ({}/)", profile.exe_dir)),
        );
    }

    // 5. Bare `.dll` plugin(s) -> BepInEx/plugins or <exe_dir>/mods
    let has_dll_at_root = root_files.iter().any(|f| f.ends_with(".dll"));
    if has_dll_at_root {
        if let Some(ref bep) = profile.bepinex_plugins_dir {
            return (bep.clone(), Some(format!("自动对齐插件目录 ({bep}/)")));
        }
        if let Some(ref mods_dir) = profile.has_mods_dir {
            return (
                mods_dir.clone(),
                Some(format!("自动对齐 Mod 插件目录 ({mods_dir}/)")),
            );
        }
        if profile.has_loader_in_exe || !profile.exe_dir.is_empty() {
            let target = if profile.exe_dir.is_empty() {
                "mods".to_string()
            } else {
                format!("{}/mods", profile.exe_dir)
            };
            return (
                target.clone(),
                Some(format!("自动对齐 Mod 插件目录 ({target}/)")),
            );
        }
    }

    // 6. Engine-specific package extensions
    if let Some(ref paks) = profile.paks_dir {
        if effective_paths.iter().any(|p| {
            let l = p.to_lowercase();
            l.ends_with(".pak") || l.ends_with(".ucas") || l.ends_with(".utoc")
        }) {
            let target = format!("{paks}/~mods");
            return (target.clone(), Some(format!("自动对齐虚幻引擎包目录 ({target}/)")));
        }
    }
    if profile.has_data_dir
        && effective_paths.iter().any(|p| {
            let l = p.to_lowercase();
            l.ends_with(".esp")
                || l.ends_with(".esm")
                || l.ends_with(".esl")
                || l.ends_with(".ba2")
                || l.ends_with(".bsa")
        })
    {
        return ("Data".into(), Some("自动对齐 Data 数据目录 (Data/)".into()));
    }
    if profile.has_redengine_archive
        && effective_paths
            .iter()
            .any(|p| p.to_lowercase().ends_with(".archive"))
    {
        return (
            "archive/pc/mod".into(),
            Some("自动对齐归档目录 (archive/pc/mod/)".into()),
        );
    }
    if !profile.exe_dir.is_empty()
        && effective_paths.iter().any(|p| {
            let l = p.to_lowercase();
            l.ends_with(".xp3") || l.ends_with(".pfs") || l.ends_with(".arc")
        })
    {
        return (
            profile.exe_dir.clone(),
            Some(format!("自动对齐主程序目录 ({}/)", profile.exe_dir)),
        );
    }

    (String::new(), None)
}

pub fn join_rel_path(base: &Path, rel: &str) -> Result<PathBuf, AppError> {
    let normalized = normalize_rel_path(rel)?;
    let mut out = base.to_path_buf();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            _ => {
                return Err(AppError::InvalidInput(format!(
                    "拒绝越界路径写入: {rel}"
                )))
            }
        }
    }
    Ok(out)
}

fn prune_empty_parents(start_dir: Option<&Path>, stop_root: &Path) {
    let mut current = start_dir.map(|p| p.to_path_buf());
    while let Some(dir) = current {
        if dir == stop_root || !dir.starts_with(stop_root) {
            break;
        }
        let is_empty = match std::fs::read_dir(&dir) {
            Ok(mut entries) => entries.next().is_none(),
            Err(_) => false,
        };
        if is_empty {
            if std::fs::remove_dir(&dir).is_err() {
                break;
            }
            current = dir.parent().map(|p| p.to_path_buf());
        } else {
            break;
        }
    }
}

fn infer_patch_category(name: &str, effective_paths: &[&str], target_subdir: &str) -> String {
    let name_lower = name.to_lowercase();
    let sub_lower = target_subdir.to_lowercase();

    if effective_paths.iter().any(|p| {
        let l = p.to_lowercase();
        l.ends_with(".xp3") || l.ends_with(".pfs") || l.ends_with(".arc")
    }) {
        return "patch".into();
    }

    let patch_keywords = [
        "汉化",
        "补丁",
        "修正",
        "修复",
        "patch",
        "hotfix",
        "adult",
        "uncensor",
        "translate",
        "chs",
        "cht",
        "r18",
    ];
    if patch_keywords.iter().any(|kw| name_lower.contains(kw)) && !name_lower.contains("mod") {
        return "patch".into();
    }

    if !sub_lower.contains("mods")
        && !effective_paths
            .iter()
            .any(|p| p.to_lowercase().starts_with("mods/"))
        && effective_paths.iter().any(|p| {
            let l = p.to_lowercase();
            l.contains("patch") || l.contains("adult") || l.contains("uncensor")
        })
    {
        return "patch".into();
    }

    "mod".into()
}

fn is_nexus_ver_seg(seg: &str) -> bool {
    let s = seg.strip_prefix('v').or_else(|| seg.strip_prefix('V')).unwrap_or(seg);
    let digits_len = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return false;
    }
    let tail = &s[digits_len..];
    tail.len() <= 3 && tail.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_dotted_version(token: &str) -> bool {
    let s = token
        .strip_prefix('v')
        .or_else(|| token.strip_prefix('V'))
        .unwrap_or(token);
    let mut parts = s.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.is_empty() || !first.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut count = 1;
    for part in parts {
        if part.is_empty() {
            return false;
        }
        let d_len = part.bytes().take_while(|b| b.is_ascii_digit()).count();
        if d_len == 0 || !part[d_len..].bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        count += 1;
    }
    count >= 2
}

fn is_platform_noise_tag(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "win64" | "win32" | "x64" | "x86" | "windows" | "release" | "final" | "portable"
    )
}

pub fn clean_archive_name_and_version(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ("未命名补丁".into(), String::new());
    }

    // Pattern 1: NexusMods suffix `<name>-<modId>-<ver1>[-<ver2>...]-<9..11 digit timestamp>`
    let dash_parts: Vec<&str> = trimmed.split('-').collect();
    if dash_parts.len() >= 3 {
        let last = dash_parts[dash_parts.len() - 1];
        if (9..=11).contains(&last.len()) && last.bytes().all(|b| b.is_ascii_digit()) {
            let core = &dash_parts[..dash_parts.len() - 1];
            let mut split_idx = core.len();
            while split_idx > 1 && is_nexus_ver_seg(core[split_idx - 1]) {
                split_idx -= 1;
            }
            let prefix_parts = &core[..split_idx];
            let trailing_parts = &core[split_idx..];
            let prefix = prefix_parts.join("-").trim_matches(&['-', '_', ' '][..]).to_string();
            if !prefix.is_empty() && !trailing_parts.is_empty() {
                if trailing_parts.len() >= 2
                    && trailing_parts[0].bytes().all(|b| b.is_ascii_digit())
                {
                    let ver = trailing_parts[1..]
                        .iter()
                        .map(|s| s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s))
                        .collect::<Vec<_>>()
                        .join(".");
                    return (prefix, ver);
                } else if trailing_parts.len() == 1
                    && trailing_parts[0].bytes().all(|b| b.is_ascii_digit())
                {
                    return (prefix, String::new());
                }
            }
        }
    }

    // Pattern 2: Standard versioned release (`ModEngine-2.1.0.0-win64`, `CyberEngineTweaks_v1.34.0`)
    let mut candidate = trimmed;
    if let Some(idx) = candidate.rfind(['-', '_']) {
        let tag = &candidate[idx + 1..];
        let before = &candidate[..idx];
        if is_platform_noise_tag(tag) {
            if let Some(v_idx) = before.rfind(['-', '_']) {
                if is_dotted_version(&before[v_idx + 1..]) {
                    candidate = before;
                }
            }
        }
    }
    if let Some(idx) = candidate.rfind(['-', '_']) {
        let token = &candidate[idx + 1..];
        let prefix = candidate[..idx].trim_end_matches(['-', '_', ' ']);
        if !prefix.is_empty() && is_dotted_version(token) {
            let ver = token
                .strip_prefix('v')
                .or_else(|| token.strip_prefix('V'))
                .unwrap_or(token)
                .to_string();
            return (prefix.to_string(), ver);
        }
    }

    (trimmed.to_string(), String::new())
}

pub fn inspect_patch_source(
    source_path: &Path,
    install_dir: Option<&Path>,
) -> Result<InspectPatchResult, AppError> {
    let kind = detect_source_kind(source_path)?;
    let mut files = Vec::new();

    match kind {
        "zip" => {
            let file = File::open(source_path)?;
            let mut archive = zip::ZipArchive::new(file)?;
            for i in 0..archive.len() {
                let entry = archive.by_index(i)?;
                if entry.is_dir() {
                    continue;
                }
                let rel = normalize_rel_path(entry.name())?;
                if should_skip_noise_path(&rel) {
                    continue;
                }
                files.push(InspectFileEntry {
                    rel_path: rel,
                    size_bytes: entry.size(),
                });
            }
        }
        "7z" => {
            let reader = sevenz_rust2::ArchiveReader::open(
                source_path,
                sevenz_rust2::Password::empty(),
            )
            .map_err(|e| AppError::SevenZ(e.to_string()))?;
            for entry in &reader.archive().files {
                if entry.is_directory() {
                    continue;
                }
                let rel = normalize_rel_path(entry.name())?;
                if should_skip_noise_path(&rel) {
                    continue;
                }
                files.push(InspectFileEntry {
                    rel_path: rel,
                    size_bytes: entry.size(),
                });
            }
        }
        "rar" => {
            let archive = unrar::Archive::new(source_path)
                .open_for_listing()
                .map_err(|e| AppError::Rar(e.to_string()))?;
            for entry_res in archive {
                let entry = entry_res.map_err(|e| AppError::Rar(e.to_string()))?;
                if !entry.is_file() {
                    continue;
                }
                let raw_name = entry.filename.to_string_lossy();
                let rel = normalize_rel_path(&raw_name)?;
                if should_skip_noise_path(&rel) {
                    continue;
                }
                files.push(InspectFileEntry {
                    rel_path: rel,
                    size_bytes: entry.unpacked_size,
                });
            }
        }
        "folder" => {
            for entry in WalkDir::new(source_path).into_iter().filter_map(Result::ok) {
                if !entry.file_type().is_file() {
                    continue;
                }
                let rel_os = entry
                    .path()
                    .strip_prefix(source_path)
                    .map_err(|e| AppError::Other(e.to_string()))?;
                let rel = normalize_rel_path(&rel_os.to_string_lossy())?;
                if should_skip_noise_path(&rel) {
                    continue;
                }
                let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                files.push(InspectFileEntry {
                    rel_path: rel,
                    size_bytes,
                });
            }
        }
        _ => unreachable!(),
    }

    if files.is_empty() {
        return Err(AppError::InvalidInput("补丁源中没有任何可用文件".into()));
    }

    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    let total_bytes: u64 = files.iter().map(|f| f.size_bytes).sum();

    let profile = install_dir
        .map(analyze_game_dir)
        .unwrap_or_else(|| GameDirProfile {
            target_dir_options: vec![TargetDirOption {
                rel_path: String::new(),
                label: "游戏根目录".into(),
            }],
            ..Default::default()
        });

    let detected_root_folder = compute_wrapper_prefix(&files, &profile.root_dirs);
    let suggested_strip_root = detected_root_folder.is_some();

    let effective_paths: Vec<String> = files
        .iter()
        .map(|f| {
            if let Some(ref prefix) = detected_root_folder {
                strip_prefix_path(&f.rel_path, prefix).unwrap_or_else(|| f.rel_path.clone())
            } else {
                f.rel_path.clone()
            }
        })
        .collect();
    let effective_refs: Vec<&str> = effective_paths.iter().map(|s| s.as_str()).collect();

    let (suggested_target_subdir, alignment_reason) =
        infer_target_subdir(&effective_refs, &profile);

    let raw_stem = source_path
        .file_stem()
        .or_else(|| source_path.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "未命名补丁".to_string());
    let (suggested_name, suggested_version) = clean_archive_name_and_version(&raw_stem);

    let suggested_category = infer_patch_category(
        &suggested_name,
        &effective_refs,
        &suggested_target_subdir,
    );

    Ok(InspectPatchResult {
        source_path: source_path.to_string_lossy().into_owned(),
        source_kind: kind.to_string(),
        suggested_name,
        suggested_version,
        detected_root_folder,
        suggested_strip_root,
        suggested_target_subdir,
        suggested_category,
        alignment_reason,
        target_dir_options: profile.target_dir_options,
        file_count: files.len(),
        total_bytes,
        files,
    })
}

const EXE_PRESNAP_PREFIX: &str = "ModVault_PreSnap_";
const EXE_PRESNAP_SUBDIR: &str = ".tmp_presnap";
const EXE_CAPTURE_MIRROR_MAX_BYTES: u64 = 3 * 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct FileMetaEntry {
    pub size: u64,
    pub mtime_sec: i64,
    pub mtime_nanos: u32,
}

#[derive(Debug, Clone)]
pub struct ExeCaptureContext {
    pub session_id: String,
    pub game_id: String,
    pub install_dir: PathBuf,
    pub exe_path: PathBuf,
    pub mirror_dir: Option<PathBuf>,
    pub pre_files: HashMap<String, FileMetaEntry>,
    pub pre_top_entries: HashSet<String>,
}

#[derive(Default)]
pub struct ExeCaptureState {
    pub sessions: std::sync::Mutex<HashMap<String, ExeCaptureContext>>,
    pub prepare_cancels:
        std::sync::Mutex<HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    pub active_finalizes: std::sync::atomic::AtomicUsize,
}

fn file_meta_entry(meta: &std::fs::Metadata) -> FileMetaEntry {
    let (mtime_sec, mtime_nanos) = match meta.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
            Err(e) => {
                let d = e.duration();
                (-(d.as_secs() as i64), d.subsec_nanos())
            }
        },
        Err(_) => (0, 0),
    };
    FileMetaEntry {
        size: meta.len(),
        mtime_sec,
        mtime_nanos,
    }
}

fn validate_exe_presnap_dir(dir: &Path) -> Result<PathBuf, AppError> {
    let fname = dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| AppError::InvalidInput("无效的补丁快照目录".into()))?;
    if !fname.starts_with(EXE_PRESNAP_PREFIX) {
        return Err(AppError::InvalidInput("无效的补丁快照目录".into()));
    }
    let tmp_root = std::env::temp_dir();
    let canon_tmp = tmp_root.canonicalize().unwrap_or(tmp_root);
    let canon_dir = if dir.exists() {
        dir.canonicalize()?
    } else {
        let parent = dir
            .parent()
            .ok_or_else(|| AppError::InvalidInput("无效的补丁快照目录".into()))?;
        let canon_parent = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
        canon_parent.join(fname)
    };
    let in_system_tmp = canon_dir.starts_with(&canon_tmp);
    let in_repo_presnap = canon_dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(|s| s == EXE_PRESNAP_SUBDIR)
        .unwrap_or(false);
    if !in_system_tmp && !in_repo_presnap {
        return Err(AppError::InvalidInput("快照目录位置无效".into()));
    }
    Ok(canon_dir)
}

pub fn cleanup_exe_capture_mirror(mirror_dir: Option<&Path>) {
    let Some(dir) = mirror_dir else {
        return;
    };
    if !dir.exists() {
        return;
    }
    if let Ok(valid_dir) = validate_exe_presnap_dir(dir) {
        let _ = std::fs::remove_dir_all(valid_dir);
    }
}

pub fn cleanup_exe_capture_mirror_async(mirror_dir: Option<PathBuf>) {
    let Some(dir) = mirror_dir else {
        return;
    };
    if !dir.exists() {
        return;
    }
    if let Ok(valid_dir) = validate_exe_presnap_dir(&dir) {
        std::thread::spawn(move || {
            let _ = std::fs::remove_dir_all(valid_dir);
        });
    }
}

fn cleanup_stale_mirrors_in(base_dir: &Path, max_age: std::time::Duration) {
    let Ok(rd) = std::fs::read_dir(base_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !fname.starts_with(EXE_PRESNAP_PREFIX) {
            continue;
        }
        let is_stale = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|age| age >= max_age)
            .unwrap_or(false);
        if is_stale {
            if let Ok(valid_dir) = validate_exe_presnap_dir(&path) {
                let _ = std::fs::remove_dir_all(valid_dir);
            }
        }
    }
}

pub fn cleanup_stale_exe_capture_mirrors(max_age_secs: u64, repo_root: Option<&Path>) {
    let max_age = std::time::Duration::from_secs(max_age_secs);
    cleanup_stale_mirrors_in(&std::env::temp_dir(), max_age);
    let _ = cleanup_temp_cache_in(&std::env::temp_dir(), max_age_secs);
    if let Some(root) = repo_root {
        cleanup_stale_mirrors_in(&root.join(EXE_PRESNAP_SUBDIR), max_age);
        let txn_dir = root.join("_txn");
        if max_age_secs == 0 && txn_dir.is_dir() {
            let _ = remove_dir_all_force(&txn_dir);
        }
    }
}

fn parallel_worker_count(item_count: usize) -> usize {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 8);
    item_count.min(threads).max(1)
}

fn ensure_parent_dirs<I, P>(paths: I) -> Result<(), AppError>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let mut created = HashSet::new();
    for p in paths {
        if let Some(parent) = p.as_ref().parent() {
            if created.insert(parent.to_path_buf()) {
                std::fs::create_dir_all(parent)?;
            }
        }
    }
    Ok(())
}

fn copy_and_sha256(src: &Path, dst: &Path) -> Result<String, AppError> {
    let mut reader = File::open(src)?;
    let mut writer = File::create(dst)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
    }
    Ok(hex::encode(hasher.finalize()))
}

struct ThrottledProgress<'a> {
    cb: &'a (dyn Fn(&str, &str, usize, usize) + Sync),
    start: std::time::Instant,
    last_ms: std::sync::atomic::AtomicU64,
}

impl<'a> ThrottledProgress<'a> {
    fn new(cb: &'a (dyn Fn(&str, &str, usize, usize) + Sync)) -> Self {
        Self {
            cb,
            start: std::time::Instant::now(),
            last_ms: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn emit_force(&self, stage: &str, label: &str, done: usize, total: usize) {
        let now_ms = self.start.elapsed().as_millis() as u64;
        self.last_ms
            .store(now_ms, std::sync::atomic::Ordering::Relaxed);
        (self.cb)(stage, label, done, total);
    }

    fn emit_throttled(&self, stage: &str, label: &str, done: usize, total: usize) {
        if done == 0 || done == total {
            self.emit_force(stage, label, done, total);
            return;
        }
        let now_ms = self.start.elapsed().as_millis() as u64;
        let prev = self.last_ms.load(std::sync::atomic::Ordering::Relaxed);
        if now_ms.saturating_sub(prev) >= 80
            && self
                .last_ms
                .compare_exchange(
                    prev,
                    now_ms,
                    std::sync::atomic::Ordering::Relaxed,
                    std::sync::atomic::Ordering::Relaxed,
                )
                .is_ok()
        {
            (self.cb)(stage, label, done, total);
        }
    }
}

fn is_top_level_uninstaller_junk_file(name_lower: &str, has_uninstaller_sibling: bool) -> bool {
    matches!(
        name_lower,
        "uninstall.exe"
            | "uninstall.xml"
            | "uninstall.ini"
            | "uninstall.log"
            | "install.log"
    ) || (name_lower == "lua5.1.dll" && has_uninstaller_sibling)
        || (name_lower.starts_with("unins0")
            && (name_lower.ends_with(".exe")
                || name_lower.ends_with(".dat")
                || name_lower.ends_with(".msg")))
        || (name_lower.starts_with("irimg")
            && (name_lower.ends_with(".jpg")
                || name_lower.ends_with(".bmp")
                || name_lower.ends_with(".png")))
}

fn is_uninstaller_dir_only(dir: &Path) -> bool {
    let dir_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if dir_name != "uninstall" {
        return false;
    }
    for entry in WalkDir::new(dir).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let allowed = is_top_level_uninstaller_junk_file(&lower, true)
            || lower.ends_with(".dat")
            || lower.ends_with(".log")
            || lower.ends_with(".xml")
            || lower.ends_with(".exe");
        if !allowed {
            return false;
        }
    }
    true
}

fn collect_new_uninstaller_junk_top_entries(
    install_dir: &Path,
    pre_top_entries: &HashSet<String>,
) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(install_dir) else {
        return Vec::new();
    };
    let mut new_entries: Vec<(String, String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if !pre_top_entries.contains(&lower) {
            new_entries.push((name, lower, entry.path()));
        }
    }
    let has_uninstaller_sibling = new_entries.iter().any(|(_, lower, path)| {
        (path.is_file()
            && (lower == "uninstall.exe"
                || (lower.starts_with("unins0") && lower.ends_with(".exe"))))
            || (path.is_dir() && is_uninstaller_dir_only(path))
    });
    new_entries
        .into_iter()
        .filter(|(_, lower, path)| {
            if path.is_file() {
                is_top_level_uninstaller_junk_file(lower, has_uninstaller_sibling)
            } else if path.is_dir() {
                is_uninstaller_dir_only(path)
            } else {
                false
            }
        })
        .map(|(_, lower, path)| (lower, path))
        .collect()
}

fn mirror_files_parallel(
    install_dir: &Path,
    mirror_dir: &Path,
    rel_paths: &[String],
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
    progress: Option<&ThrottledProgress<'_>>,
) -> Result<(), AppError> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    let is_cancelled = || cancel_flag.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false);
    if is_cancelled() {
        return Err(AppError::Other("已取消原版快照创建".into()));
    }

    std::fs::create_dir_all(mirror_dir)?;
    let mut pairs = Vec::with_capacity(rel_paths.len());
    for rel in rel_paths {
        let src = join_rel_path(install_dir, rel)?;
        let dst = join_rel_path(mirror_dir, rel)?;
        pairs.push((src, dst));
    }
    ensure_parent_dirs(pairs.iter().map(|(_, dst)| dst))?;

    let total = pairs.len();
    if let Some(p) = progress {
        p.emit_force("mirror", "正在创建原版快照", 0, total);
    }
    if pairs.is_empty() {
        return Ok(());
    }

    let next_idx = AtomicUsize::new(0);
    let done_count = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let cancelled = AtomicBool::new(false);
    let first_err: Mutex<Option<AppError>> = Mutex::new(None);
    let worker_count = parallel_worker_count(total);

    std::thread::scope(|s| {
        for _ in 0..worker_count {
            s.spawn(|| loop {
                if failed.load(Ordering::Relaxed) || cancelled.load(Ordering::Relaxed) {
                    break;
                }
                if is_cancelled() {
                    cancelled.store(true, Ordering::Relaxed);
                    break;
                }
                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= total {
                    break;
                }
                let (src, dst) = &pairs[idx];
                if let Err(err) = std::fs::copy(src, dst) {
                    failed.store(true, Ordering::Relaxed);
                    if let Ok(mut guard) = first_err.lock() {
                        if guard.is_none() {
                            *guard = Some(err.into());
                        }
                    }
                    break;
                }
                let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(p) = progress {
                    p.emit_throttled("mirror", "正在创建原版快照", done, total);
                }
            });
        }
    });

    if cancelled.load(Ordering::Relaxed) || is_cancelled() {
        return Err(AppError::Other("已取消原版快照创建".into()));
    }
    if let Ok(mut guard) = first_err.lock() {
        if let Some(err) = guard.take() {
            return Err(err);
        }
    }
    Ok(())
}

pub fn prepare_exe_capture(
    game_id: &str,
    install_dir: &Path,
    exe_path: &Path,
) -> Result<(ExeCaptureContext, ExeCaptureSession), AppError> {
    prepare_exe_capture_with_options(game_id, install_dir, exe_path, None, None, |_, _, _, _| {})
}

pub fn prepare_exe_capture_with_progress<F>(
    game_id: &str,
    install_dir: &Path,
    exe_path: &Path,
    on_progress: F,
) -> Result<(ExeCaptureContext, ExeCaptureSession), AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    prepare_exe_capture_with_options(game_id, install_dir, exe_path, None, None, on_progress)
}

pub fn prepare_exe_capture_with_options<F>(
    game_id: &str,
    install_dir: &Path,
    exe_path: &Path,
    mirror_parent: Option<&Path>,
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
    on_progress: F,
) -> Result<(ExeCaptureContext, ExeCaptureSession), AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    use std::sync::atomic::Ordering;

    if !exe_path.is_file() {
        return Err(AppError::NotFound(format!(
            "找不到安装程序: {}",
            exe_path.display()
        )));
    }
    if !install_dir.is_dir() {
        return Err(AppError::NotFound(format!(
            "游戏安装目录不存在: {}",
            install_dir.display()
        )));
    }

    let is_cancelled = || cancel_flag.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false);
    let progress = ThrottledProgress::new(&on_progress);
    progress.emit_force("scan", "正在扫描游戏目录", 0, 0);

    let mut pre_top_entries = HashSet::new();
    if let Ok(rd) = std::fs::read_dir(install_dir) {
        for entry in rd.flatten() {
            let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            pre_top_entries.insert(lower);
        }
    }

    let mut pre_files = HashMap::new();
    let mut rel_list = Vec::new();
    let mut total_bytes = 0u64;

    for entry in WalkDir::new(install_dir).into_iter().filter_map(Result::ok) {
        if is_cancelled() {
            return Err(AppError::Other("已取消原版快照创建".into()));
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel_os) = entry.path().strip_prefix(install_dir) else {
            continue;
        };
        let Ok(rel) = normalize_rel_path(&rel_os.to_string_lossy()) else {
            continue;
        };
        if should_skip_noise_path(&rel) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        total_bytes = total_bytes.saturating_add(meta.len());
        pre_files.insert(rel_path_key(&rel), file_meta_entry(&meta));
        rel_list.push(rel);
    }

    if is_cancelled() {
        return Err(AppError::Other("已取消原版快照创建".into()));
    }

    let session_id = uuid::Uuid::new_v4().to_string();
    let short_id = &session_id.replace('-', "")[..6];

    let mirror_dir = if total_bytes <= EXE_CAPTURE_MIRROR_MAX_BYTES {
        let base_dir = match mirror_parent {
            Some(parent) => {
                let p = parent.join(EXE_PRESNAP_SUBDIR);
                std::fs::create_dir_all(&p)?;
                p
            }
            None => std::env::temp_dir(),
        };
        let dir = base_dir.join(format!("{EXE_PRESNAP_PREFIX}{short_id}"));
        if let Err(err) =
            mirror_files_parallel(install_dir, &dir, &rel_list, cancel_flag, Some(&progress))
        {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(err);
        }
        Some(dir)
    } else {
        None
    };

    let exe_name = exe_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "patch.exe".to_string());
    let (suggested_name, suggested_version) = exe_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(clean_archive_name_and_version)
        .unwrap_or_else(|| ("未命名补丁".to_string(), String::new()));
    let suggested_name = if suggested_name.is_empty() {
        exe_name.trim_end_matches(".exe").to_string()
    } else {
        suggested_name
    };

    let mirrored_originals = mirror_dir.is_some();
    let ctx = ExeCaptureContext {
        session_id: session_id.clone(),
        game_id: game_id.to_string(),
        install_dir: install_dir.to_path_buf(),
        exe_path: exe_path.to_path_buf(),
        mirror_dir,
        pre_files,
        pre_top_entries,
    };
    let session = ExeCaptureSession {
        session_id,
        exe_path: exe_path.to_string_lossy().into_owned(),
        exe_name,
        suggested_name,
        suggested_version,
        install_dir: install_dir.to_string_lossy().into_owned(),
        mirrored_originals,
        game_dir_bytes: total_bytes,
    };
    Ok((ctx, session))
}

pub fn scan_exe_capture(ctx: &ExeCaptureContext) -> Result<ExeCaptureStatus, AppError> {
    if !ctx.install_dir.is_dir() {
        return Ok(ExeCaptureStatus {
            added_files: 0,
            modified_files: 0,
            total_bytes: 0,
        });
    }

    let junk_top_lower: HashSet<String> =
        collect_new_uninstaller_junk_top_entries(&ctx.install_dir, &ctx.pre_top_entries)
            .into_iter()
            .map(|(lower, _)| lower)
            .collect();

    let mut added_files = 0usize;
    let mut modified_files = 0usize;
    let mut total_bytes = 0u64;

    for entry in WalkDir::new(&ctx.install_dir)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 1 {
                let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
                if junk_top_lower.contains(&lower) {
                    return false;
                }
            }
            true
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel_os) = entry.path().strip_prefix(&ctx.install_dir) else {
            continue;
        };
        let Ok(rel) = normalize_rel_path(&rel_os.to_string_lossy()) else {
            continue;
        };
        if should_skip_noise_path(&rel) {
            continue;
        }
        let top_seg = rel.split('/').next().unwrap_or("");
        if junk_top_lower.contains(&top_seg.to_ascii_lowercase()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let cur = file_meta_entry(&meta);
        match ctx.pre_files.get(&rel_path_key(&rel)) {
            None => {
                added_files += 1;
                total_bytes = total_bytes.saturating_add(cur.size);
            }
            Some(pre) => {
                if cur.size != pre.size
                    || cur.mtime_sec != pre.mtime_sec
                    || cur.mtime_nanos != pre.mtime_nanos
                {
                    modified_files += 1;
                    total_bytes = total_bytes.saturating_add(cur.size);
                }
            }
        }
    }

    Ok(ExeCaptureStatus {
        added_files,
        modified_files,
        total_bytes,
    })
}

pub fn finalize_exe_capture(
    conn: &Connection,
    repo_root: &Path,
    ctx: &ExeCaptureContext,
    name: &str,
    version: &str,
    notes: &str,
    category: &str,
) -> Result<FinalizeExeCaptureResult, AppError> {
    finalize_exe_capture_with_progress(
        conn,
        repo_root,
        ctx,
        name,
        version,
        notes,
        category,
        false,
        |_, _, _, _| {},
    )
}

pub struct StagedCapturedFile {
    rel: String,
    post_hash: String,
    size: i64,
    was_preexisting: bool,
}

pub struct OrigRollbackRecord {
    orig_dest: PathBuf,
    moved_from_mirror: Option<PathBuf>,
}

pub struct StagedExeFinalize {
    patch_id: String,
    storage_dir: PathBuf,
    originals_root: PathBuf,
    captured: Vec<StagedCapturedFile>,
    added_count: usize,
    modified_count: usize,
    new_originals: Vec<(String, String, String)>,
    orig_rollbacks: Vec<OrigRollbackRecord>,
    junk_paths: Vec<PathBuf>,
}

fn rollback_staged_originals(records: &[OrigRollbackRecord], originals_root: &Path) {
    for rec in records {
        if let Some(mirror_src) = &rec.moved_from_mirror {
            if let Some(mparent) = mirror_src.parent() {
                let _ = std::fs::create_dir_all(mparent);
            }
            if rec.orig_dest.is_file() && std::fs::rename(&rec.orig_dest, mirror_src).is_err() {
                let _ = std::fs::remove_file(&rec.orig_dest);
            }
        } else {
            let _ = std::fs::remove_file(&rec.orig_dest);
        }
        prune_empty_parents(rec.orig_dest.parent(), originals_root);
    }
}

pub fn load_finalize_db_inputs(
    conn: &Connection,
    game_id: &str,
) -> Result<(HashSet<String>, HashSet<String>), AppError> {
    let mut existing_orig_keys = HashSet::new();
    {
        let mut stmt = conn.prepare("SELECT rel_path FROM original_backups WHERE game_id = ?1")?;
        let rows = stmt.query_map(params![game_id], |row| row.get::<_, String>(0))?;
        for r in rows {
            existing_orig_keys.insert(rel_path_key(&r?));
        }
    }

    let mut active_patch_keys = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT pf.rel_path FROM patch_files pf
             JOIN patches p ON p.id = pf.patch_id
             WHERE p.game_id = ?1 AND p.enabled = 1",
        )?;
        let rows = stmt.query_map(params![game_id], |row| row.get::<_, String>(0))?;
        for r in rows {
            active_patch_keys.insert(rel_path_key(&r?));
        }
    }

    Ok((existing_orig_keys, active_patch_keys))
}

pub fn run_finalize_exe_capture_io<F>(
    repo_root: &Path,
    ctx: &ExeCaptureContext,
    mut existing_orig_keys: HashSet<String>,
    active_patch_keys: HashSet<String>,
    on_progress: F,
) -> Result<StagedExeFinalize, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    if !ctx.install_dir.is_dir() {
        return Err(AppError::NotFound(format!(
            "游戏安装目录不存在: {}",
            ctx.install_dir.display()
        )));
    }

    let progress = ThrottledProgress::new(&on_progress);
    progress.emit_force("scan", "正在扫描目录变更", 0, 0);

    let junk_pairs = collect_new_uninstaller_junk_top_entries(&ctx.install_dir, &ctx.pre_top_entries);
    let mut junk_top_lower = HashSet::with_capacity(junk_pairs.len());
    let mut junk_paths = Vec::with_capacity(junk_pairs.len());
    for (lower, p) in junk_pairs {
        junk_top_lower.insert(lower);
        junk_paths.push(p);
    }

    struct HashTask {
        idx: usize,
        is_added: bool,
        rel: String,
        abs_path: PathBuf,
        size: u64,
        mirror_file: Option<PathBuf>,
        size_changed: bool,
        needs_orig_backup: bool,
    }

    let mut hash_tasks: Vec<HashTask> = Vec::new();
    for entry in WalkDir::new(&ctx.install_dir)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel_os) = entry.path().strip_prefix(&ctx.install_dir) else {
            continue;
        };
        let Ok(rel) = normalize_rel_path(&rel_os.to_string_lossy()) else {
            continue;
        };
        if should_skip_noise_path(&rel) {
            continue;
        }
        let top_seg = rel.split('/').next().unwrap_or("");
        if junk_top_lower.contains(&top_seg.to_ascii_lowercase()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let cur = file_meta_entry(&meta);
        let key = rel_path_key(&rel);
        match ctx.pre_files.get(&key) {
            None => {
                let idx = hash_tasks.len();
                hash_tasks.push(HashTask {
                    idx,
                    is_added: true,
                    rel,
                    abs_path: entry.path().to_path_buf(),
                    size: cur.size,
                    mirror_file: None,
                    size_changed: true,
                    needs_orig_backup: false,
                });
            }
            Some(pre) => {
                if cur.size != pre.size
                    || cur.mtime_sec != pre.mtime_sec
                    || cur.mtime_nanos != pre.mtime_nanos
                {
                    let mirror_file = match &ctx.mirror_dir {
                        Some(mirror_root) => {
                            let mf = join_rel_path(mirror_root, &rel)?;
                            if mf.is_file() { Some(mf) } else { None }
                        }
                        None => None,
                    };
                    let needs_orig_backup = mirror_file.is_some()
                        && !existing_orig_keys.contains(&key)
                        && !active_patch_keys.contains(&key);
                    let idx = hash_tasks.len();
                    hash_tasks.push(HashTask {
                        idx,
                        is_added: false,
                        rel,
                        abs_path: entry.path().to_path_buf(),
                        size: cur.size,
                        mirror_file,
                        size_changed: cur.size != pre.size,
                        needs_orig_backup,
                    });
                }
            }
        }
    }

    struct CapturedFile {
        idx: usize,
        is_added: bool,
        rel: String,
        abs_path: PathBuf,
        post_hash: String,
        size: i64,
        mirror_file: Option<PathBuf>,
        pre_hash: Option<String>,
    }

    let hash_total = hash_tasks.len();
    progress.emit_force("hash", "正在校验文件", 0, hash_total);

    let mut captured: Vec<CapturedFile> = Vec::with_capacity(hash_total);
    if !hash_tasks.is_empty() {
        let next_idx = AtomicUsize::new(0);
        let done_count = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let first_err: Mutex<Option<AppError>> = Mutex::new(None);
        let chunks: Mutex<Vec<Vec<CapturedFile>>> = Mutex::new(Vec::new());
        let workers = parallel_worker_count(hash_total);

        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        if failed.load(Ordering::Relaxed) {
                            break;
                        }
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= hash_total {
                            break;
                        }
                        let t = &hash_tasks[idx];
                        let res = (|| -> Result<Option<CapturedFile>, AppError> {
                            let post_hash = sha256_file(&t.abs_path)?;
                            if t.is_added {
                                return Ok(Some(CapturedFile {
                                    idx: t.idx,
                                    is_added: true,
                                    rel: t.rel.clone(),
                                    abs_path: t.abs_path.clone(),
                                    post_hash,
                                    size: t.size as i64,
                                    mirror_file: None,
                                    pre_hash: None,
                                }));
                            }

                            let (mirror_file, pre_hash) = if let Some(mf) = &t.mirror_file {
                                if !t.size_changed || t.needs_orig_backup {
                                    let ph = sha256_file(mf)?;
                                    if ph == post_hash {
                                        return Ok(None);
                                    }
                                    if t.needs_orig_backup {
                                        (Some(mf.clone()), Some(ph))
                                    } else {
                                        (None, None)
                                    }
                                } else {
                                    (None, None)
                                }
                            } else {
                                (None, None)
                            };

                            Ok(Some(CapturedFile {
                                idx: t.idx,
                                is_added: false,
                                rel: t.rel.clone(),
                                abs_path: t.abs_path.clone(),
                                post_hash,
                                size: t.size as i64,
                                mirror_file,
                                pre_hash,
                            }))
                        })();

                        match res {
                            Ok(Some(item)) => local.push(item),
                            Ok(None) => {}
                            Err(err) => {
                                failed.store(true, Ordering::Relaxed);
                                if let Ok(mut guard) = first_err.lock() {
                                    if guard.is_none() {
                                        *guard = Some(err);
                                    }
                                }
                                break;
                            }
                        }

                        let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                        progress.emit_throttled("hash", "正在校验文件", done, hash_total);
                    }
                    if let Ok(mut guard) = chunks.lock() {
                        guard.push(local);
                    }
                });
            }
        });

        if let Ok(mut guard) = first_err.lock() {
            if let Some(err) = guard.take() {
                return Err(err);
            }
        }
        if let Ok(mut guard) = chunks.lock() {
            for chunk in guard.drain(..) {
                captured.extend(chunk);
            }
        }
        captured.sort_by_key(|c| c.idx);
    }

    if captured.is_empty() {
        return Err(AppError::InvalidInput(
            "未检测到游戏目录中有新增或修改的文件，请先完成补丁安装".into(),
        ));
    }

    let added_count = captured.iter().filter(|c| c.is_added).count();
    let modified_count = captured.len() - added_count;

    let patch_id = uuid::Uuid::new_v4().to_string();
    let storage_dir = repo_root
        .join("patches")
        .join(&ctx.game_id)
        .join(&patch_id);
    std::fs::create_dir_all(&storage_dir)?;

    let copy_pairs: Vec<(&PathBuf, PathBuf, i64)> = captured
        .iter()
        .map(|item| Ok((&item.abs_path, join_rel_path(&storage_dir, &item.rel)?, item.size)))
        .collect::<Result<Vec<_>, AppError>>()?;

    let copy_total = copy_pairs.len();
    progress.emit_force("copy_repo", "正在写入补丁库", 0, copy_total);
    let copy_repo_res: Result<(), AppError> = (|| {
        ensure_parent_dirs(copy_pairs.iter().map(|(_, dst, _)| dst))?;
        let next_idx = AtomicUsize::new(0);
        let done_count = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let first_err: Mutex<Option<AppError>> = Mutex::new(None);
        let workers = parallel_worker_count(copy_total);

        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= copy_total {
                        break;
                    }
                    let (src, dst, sz) = &copy_pairs[idx];
                    let linked = (*sz >= HARDLINK_MIN_BYTES as i64)
                        && !is_editable_config_path(src)
                        && std::fs::hard_link(*src, dst).is_ok();
                    if linked {
                        set_readonly_flag(dst, true);
                    } else if let Err(err) = std::fs::copy(*src, dst) {
                        failed.store(true, Ordering::Relaxed);
                        if let Ok(mut guard) = first_err.lock() {
                            if guard.is_none() {
                                *guard = Some(err.into());
                            }
                        }
                        break;
                    }
                    let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                    progress.emit_throttled("copy_repo", "正在写入补丁库", done, copy_total);
                });
            }
        });

        if let Ok(mut guard) = first_err.lock() {
            if let Some(err) = guard.take() {
                return Err(err);
            }
        }
        Ok(())
    })();
    if let Err(err) = copy_repo_res {
        let _ = remove_dir_all_force(&storage_dir);
        return Err(err);
    }

    let originals_root = repo_root.join("originals").join(&ctx.game_id);
    struct OrigTask {
        mirror_file: PathBuf,
        orig_dest: PathBuf,
    }

    let mut orig_tasks: Vec<OrigTask> = Vec::new();
    let mut new_originals: Vec<(String, String, String)> = Vec::new();
    for item in &captured {
        let (Some(mirror_file), Some(pre_hash)) = (&item.mirror_file, &item.pre_hash) else {
            continue;
        };
        let key = rel_path_key(&item.rel);
        if existing_orig_keys.contains(&key) || active_patch_keys.contains(&key) {
            continue;
        }
        let orig_dest = match join_rel_path(&originals_root, &item.rel) {
            Ok(p) => p,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&storage_dir);
                return Err(err);
            }
        };
        existing_orig_keys.insert(key);
        new_originals.push((
            item.rel.clone(),
            orig_dest.to_string_lossy().into_owned(),
            pre_hash.clone(),
        ));
        orig_tasks.push(OrigTask {
            mirror_file: mirror_file.clone(),
            orig_dest,
        });
    }

    let mut orig_rollbacks: Vec<OrigRollbackRecord> = Vec::with_capacity(orig_tasks.len());
    if !orig_tasks.is_empty() {
        let orig_total = orig_tasks.len();
        progress.emit_force("backup_originals", "正在备份原版文件", 0, orig_total);

        let orig_res: Result<(), AppError> = (|| {
            ensure_parent_dirs(orig_tasks.iter().map(|t| &t.orig_dest))?;
            let next_idx = AtomicUsize::new(0);
            let done_count = AtomicUsize::new(0);
            let failed = AtomicBool::new(false);
            let first_err: Mutex<Option<AppError>> = Mutex::new(None);
            let rb_chunks: Mutex<Vec<Vec<OrigRollbackRecord>>> = Mutex::new(Vec::new());
            let workers = parallel_worker_count(orig_total);

            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| {
                        let mut local_rb = Vec::new();
                        loop {
                            if failed.load(Ordering::Relaxed) {
                                break;
                            }
                            let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                            if idx >= orig_total {
                                break;
                            }
                            let t = &orig_tasks[idx];
                            let res = (|| -> Result<OrigRollbackRecord, AppError> {
                                if std::fs::rename(&t.mirror_file, &t.orig_dest).is_ok() {
                                    Ok(OrigRollbackRecord {
                                        orig_dest: t.orig_dest.clone(),
                                        moved_from_mirror: Some(t.mirror_file.clone()),
                                    })
                                } else {
                                    let _ = unlink_if_exists(&t.orig_dest);
                                    if std::fs::rename(&t.mirror_file, &t.orig_dest).is_ok() {
                                        Ok(OrigRollbackRecord {
                                            orig_dest: t.orig_dest.clone(),
                                            moved_from_mirror: Some(t.mirror_file.clone()),
                                        })
                                    } else {
                                        std::fs::copy(&t.mirror_file, &t.orig_dest)?;
                                        Ok(OrigRollbackRecord {
                                            orig_dest: t.orig_dest.clone(),
                                            moved_from_mirror: None,
                                        })
                                    }
                                }
                            })();

                            match res {
                                Ok(rec) => local_rb.push(rec),
                                Err(err) => {
                                    failed.store(true, Ordering::Relaxed);
                                    if let Ok(mut guard) = first_err.lock() {
                                        if guard.is_none() {
                                            *guard = Some(err);
                                        }
                                    }
                                    break;
                                }
                            }

                            let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                            progress.emit_throttled(
                                "backup_originals",
                                "正在备份原版文件",
                                done,
                                orig_total,
                            );
                        }
                        if let Ok(mut guard) = rb_chunks.lock() {
                            guard.push(local_rb);
                        }
                    });
                }
            });

            if let Ok(mut guard) = rb_chunks.lock() {
                for chunk in guard.drain(..) {
                    orig_rollbacks.extend(chunk);
                }
            }
            if let Ok(mut guard) = first_err.lock() {
                if let Some(err) = guard.take() {
                    return Err(err);
                }
            }
            Ok(())
        })();

        if let Err(err) = orig_res {
            let _ = std::fs::remove_dir_all(&storage_dir);
            rollback_staged_originals(&orig_rollbacks, &originals_root);
            return Err(err);
        }
    }

    let staged_files = captured
        .into_iter()
        .map(|item| StagedCapturedFile {
            rel: item.rel,
            post_hash: item.post_hash,
            size: item.size,
            was_preexisting: !item.is_added,
        })
        .collect();

    Ok(StagedExeFinalize {
        patch_id,
        storage_dir,
        originals_root,
        captured: staged_files,
        added_count,
        modified_count,
        new_originals,
        orig_rollbacks,
        junk_paths,
    })
}

pub fn commit_finalize_exe_capture_db<F>(
    conn: &Connection,
    ctx: &ExeCaptureContext,
    staged: StagedExeFinalize,
    name: &str,
    version: &str,
    notes: &str,
    category: &str,
    async_mirror_cleanup: bool,
    on_progress: F,
) -> Result<FinalizeExeCaptureResult, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    let progress = ThrottledProgress::new(&on_progress);
    progress.emit_force("commit", "正在保存记录", 0, 0);

    let patch_name = if name.trim().is_empty() {
        ctx.exe_path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| clean_archive_name_and_version(s).0)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "安装程序补丁".to_string())
    } else {
        name.trim().to_string()
    };
    let clean_category = match category.trim().to_ascii_lowercase().as_str() {
        "mod" => "mod".to_string(),
        _ => "patch".to_string(),
    };
    let clean_version = version.trim().to_string();
    let clean_notes = notes.trim().to_string();
    let now = chrono::Utc::now().timestamp();
    let file_count = staged.captured.len() as i64;
    let total_bytes: i64 = staged.captured.iter().map(|i| i.size).sum();
    let storage_str = staged.storage_dir.to_string_lossy().into_owned();
    let backed_up_originals = staged.new_originals.len();

    let tx_res: Result<(), AppError> = (|| {
        conn.execute("BEGIN IMMEDIATE", [])?;
        {
            let mut orig_stmt = conn.prepare(
                "INSERT OR IGNORE INTO original_backups (game_id, rel_path, backup_file_path, original_sha256, backed_up_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (rel, bpath, hash) in &staged.new_originals {
                orig_stmt.execute(params![ctx.game_id, rel, bpath, hash, now])?;
            }
        }
        let next_order: i64 = conn.query_row(
            "SELECT COALESCE(MAX(enable_order), 0) + 1 FROM patches WHERE game_id = ?1 AND enabled = 1",
            params![ctx.game_id],
            |row| row.get(0),
        )?;
        let content_sha256 = compute_content_sha256_from_triples(
            staged
                .captured
                .iter()
                .map(|c| (c.rel.as_str(), c.post_hash.as_str())),
        );
        conn.execute(
            "INSERT INTO patches (id, game_id, name, version, notes, category, storage_dir, enabled, enable_order, file_count, total_bytes, content_sha256, created_at, enabled_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10, ?11, ?12, ?12)",
            params![
                staged.patch_id,
                ctx.game_id,
                patch_name,
                clean_version,
                clean_notes,
                clean_category,
                storage_str,
                next_order,
                file_count,
                total_bytes,
                content_sha256,
                now
            ],
        )?;
        {
            let mut pf_stmt = conn.prepare(
                "INSERT INTO patch_files (patch_id, rel_path, sha256, size_bytes, was_preexisting)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for item in &staged.captured {
                let pre_flag: i64 = if item.was_preexisting { 1 } else { 0 };
                pf_stmt.execute(params![
                    staged.patch_id,
                    item.rel,
                    item.post_hash,
                    item.size,
                    pre_flag
                ])?;
            }
        }
        conn.execute("COMMIT", [])?;
        Ok(())
    })();

    if let Err(err) = tx_res {
        let _ = conn.execute("ROLLBACK", []);
        let _ = remove_dir_all_force(&staged.storage_dir);
        rollback_staged_originals(&staged.orig_rollbacks, &staged.originals_root);
        return Err(err);
    }
    db::checkpoint_wal_truncate(conn);

    let mut cleaned_junk_entries = 0usize;
    for jp in staged.junk_paths {
        let removed = if jp.is_dir() {
            std::fs::remove_dir_all(&jp).is_ok()
        } else if jp.is_file() {
            std::fs::remove_file(&jp).is_ok()
        } else {
            false
        };
        if removed {
            cleaned_junk_entries += 1;
        }
    }

    if async_mirror_cleanup {
        cleanup_exe_capture_mirror_async(ctx.mirror_dir.clone());
    } else {
        cleanup_exe_capture_mirror(ctx.mirror_dir.as_deref());
    }
    let patch = db::get_patch(conn, &staged.patch_id)?;
    Ok(FinalizeExeCaptureResult {
        patch,
        added_files: staged.added_count,
        modified_files: staged.modified_count,
        backed_up_originals,
        cleaned_junk_entries,
    })
}

pub fn finalize_exe_capture_with_progress<F>(
    conn: &Connection,
    repo_root: &Path,
    ctx: &ExeCaptureContext,
    name: &str,
    version: &str,
    notes: &str,
    category: &str,
    async_mirror_cleanup: bool,
    on_progress: F,
) -> Result<FinalizeExeCaptureResult, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    let (existing_orig_keys, active_patch_keys) = load_finalize_db_inputs(conn, &ctx.game_id)?;
    let staged = run_finalize_exe_capture_io(
        repo_root,
        ctx,
        existing_orig_keys,
        active_patch_keys,
        &on_progress,
    )?;
    commit_finalize_exe_capture_db(
        conn,
        ctx,
        staged,
        name,
        version,
        notes,
        category,
        async_mirror_cleanup,
        &on_progress,
    )
}

pub fn import_patch(
    conn: &Connection,
    repo_root: &Path,
    input: ImportPatchInput,
) -> Result<Patch, AppError> {
    let game = db::get_game(conn, &input.game_id)?;
    let source_path = PathBuf::from(input.source_path.trim());
    let inspect = inspect_patch_source(&source_path, Some(Path::new(&game.install_dir)))?;
    let wrapper_prefix = if input.strip_root {
        inspect.detected_root_folder.as_deref()
    } else {
        None
    };

    let patch_id = uuid::Uuid::new_v4().to_string();
    let storage_dir = repo_root
        .join("patches")
        .join(&input.game_id)
        .join(&patch_id);
    std::fs::create_dir_all(&storage_dir)?;

    let extract_result: Result<Vec<(String, String, i64)>, AppError> = (|| {
        let mut collected = Vec::new();
        match inspect.source_kind.as_str() {
            "zip" => {
                let file = File::open(&source_path)?;
                let mut archive = zip::ZipArchive::new(file)?;
                for i in 0..archive.len() {
                    let mut entry = archive.by_index(i)?;
                    if entry.is_dir() {
                        continue;
                    }
                    let mut rel = normalize_rel_path(entry.name())?;
                    if should_skip_noise_path(&rel) {
                        continue;
                    }
                    if let Some(prefix) = wrapper_prefix {
                        rel = strip_prefix_path(&rel, prefix).ok_or_else(|| {
                            AppError::InvalidInput(format!("无法剥离包装目录: {rel}"))
                        })?;
                    }
                    rel = apply_target_subdir(&rel, input.target_subdir.as_deref())?;
                    let dest = join_rel_path(&storage_dir, &rel)?;
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let (hash, size) = copy_reader_and_sha256(&mut entry, &dest)?;
                    collected.push((rel, hash, size));
                }
            }
            "7z" => {
                let mut reader = sevenz_rust2::ArchiveReader::open(
                    &source_path,
                    sevenz_rust2::Password::empty(),
                )
                .map_err(|e| AppError::SevenZ(e.to_string()))?;

                reader
                    .for_each_entries(|entry, r| {
                        if entry.is_directory() {
                            return Ok(true);
                        }
                        let mut rel = normalize_rel_path(entry.name())
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                        if should_skip_noise_path(&rel) {
                            return Ok(true);
                        }
                        if let Some(prefix) = wrapper_prefix {
                            rel = strip_prefix_path(&rel, prefix).ok_or_else(|| {
                                io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    format!("无法剥离包装目录: {rel}"),
                                )
                            })?;
                        }
                        rel = apply_target_subdir(&rel, input.target_subdir.as_deref())
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                        let dest = join_rel_path(&storage_dir, &rel)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                        if let Some(parent) = dest.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        let (hash, size) = copy_reader_and_sha256(r, &dest)
                            .map_err(|e| io::Error::other(e.to_string()))?;
                        collected.push((rel, hash, size));
                        Ok(true)
                    })
                    .map_err(|e| AppError::SevenZ(e.to_string()))?;
            }
            "rar" => {
                let mut archive = unrar::Archive::new(&source_path)
                    .open_for_processing()
                    .map_err(|e| AppError::Rar(e.to_string()))?;
                while let Some(header) = archive
                    .read_header()
                    .map_err(|e| AppError::Rar(e.to_string()))?
                {
                    if !header.entry().is_file() {
                        archive = header.skip().map_err(|e| AppError::Rar(e.to_string()))?;
                        continue;
                    }
                    let raw_name = header.entry().filename.to_string_lossy().into_owned();
                    let mut rel = normalize_rel_path(&raw_name)?;
                    if should_skip_noise_path(&rel) {
                        archive = header.skip().map_err(|e| AppError::Rar(e.to_string()))?;
                        continue;
                    }
                    if let Some(prefix) = wrapper_prefix {
                        rel = strip_prefix_path(&rel, prefix).ok_or_else(|| {
                            AppError::InvalidInput(format!("无法剥离包装目录: {rel}"))
                        })?;
                    }
                    rel = apply_target_subdir(&rel, input.target_subdir.as_deref())?;
                    let dest = join_rel_path(&storage_dir, &rel)?;
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    archive = header
                        .extract_to(&dest)
                        .map_err(|e| AppError::Rar(e.to_string()))?;
                    let size = std::fs::metadata(&dest)?.len() as i64;
                    let hash = sha256_file(&dest)?;
                    collected.push((rel, hash, size));
                }
            }
            "folder" => {
                for entry in WalkDir::new(&source_path).into_iter().filter_map(Result::ok) {
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    let rel_os = entry
                        .path()
                        .strip_prefix(&source_path)
                        .map_err(|e| AppError::Other(e.to_string()))?;
                    let mut rel = normalize_rel_path(&rel_os.to_string_lossy())?;
                    if should_skip_noise_path(&rel) {
                        continue;
                    }
                    if let Some(prefix) = wrapper_prefix {
                        rel = strip_prefix_path(&rel, prefix).ok_or_else(|| {
                            AppError::InvalidInput(format!("无法剥离包装目录: {rel}"))
                        })?;
                    }
                    rel = apply_target_subdir(&rel, input.target_subdir.as_deref())?;
                    let dest = join_rel_path(&storage_dir, &rel)?;
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0) as i64;
                    let hash = copy_and_sha256(entry.path(), &dest)?;
                    collected.push((rel, hash, size));
                }
            }
            _ => unreachable!(),
        }
        // Deduplicate case-insensitively keeping the last written entry on Windows/NTFS.
        let mut dedup_idx: HashMap<String, usize> = HashMap::with_capacity(collected.len());
        for (idx, (rel, _, _)) in collected.iter().enumerate() {
            dedup_idx.insert(rel_path_key(rel), idx);
        }
        let mut keep: Vec<usize> = dedup_idx.into_values().collect();
        keep.sort_unstable();
        let deduped: Vec<(String, String, i64)> = keep
            .into_iter()
            .map(|i| collected[i].clone())
            .collect();
        Ok(deduped)
    })();

    let records = match extract_result {
        Ok(r) if !r.is_empty() => r,
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&storage_dir);
            return Err(AppError::InvalidInput("导入后没有有效文件".into()));
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&storage_dir);
            return Err(e);
        }
    };

    let patch_name = if input.name.trim().is_empty() {
        inspect.suggested_name
    } else {
        input.name.trim().to_string()
    };
    let category = match input
        .category
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .as_deref()
    {
        Some("patch") => "patch".to_string(),
        Some("mod") => "mod".to_string(),
        _ => inspect.suggested_category,
    };
    let version = input.version.unwrap_or_default().trim().to_string();
    let notes = input.notes.unwrap_or_default().trim().to_string();
    let now = chrono::Utc::now().timestamp();
    let res = record_extracted_patch(
        conn,
        &input.game_id,
        &patch_id,
        &storage_dir,
        &patch_name,
        &version,
        &notes,
        &category,
        &records,
        now,
    );
    if res.is_err() {
        let _ = std::fs::remove_dir_all(&storage_dir);
    }
    res
}

pub fn compute_content_sha256_from_triples<'a, I>(items: I) -> String
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut pairs: Vec<(String, String)> = items
        .into_iter()
        .map(|(r, h)| (r.replace('\\', "/").to_ascii_lowercase(), h.to_ascii_lowercase()))
        .collect();
    pairs.sort();
    let mut hasher = Sha256::new();
    for (rel, hash) in pairs {
        hasher.update(rel.as_bytes());
        hasher.update(b"=");
        hasher.update(hash.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

#[allow(clippy::too_many_arguments)]
pub fn record_extracted_patch(
    conn: &Connection,
    game_id: &str,
    patch_id: &str,
    storage_dir: &Path,
    name: &str,
    version: &str,
    notes: &str,
    category: &str,
    records: &[(String, String, i64)],
    created_at: i64,
) -> Result<Patch, AppError> {
    let clean_category = if category.eq_ignore_ascii_case("patch") {
        "patch"
    } else {
        "mod"
    };
    let file_count = records.len() as i64;
    let total_bytes: i64 = records.iter().map(|(_, _, sz)| *sz).sum();
    let storage_str = storage_dir.to_string_lossy().into_owned();
    let content_sha256 = compute_content_sha256_from_triples(
        records.iter().map(|(r, h, _)| (r.as_str(), h.as_str())),
    );

    let tx_res: Result<(), AppError> = (|| {
        conn.execute("BEGIN IMMEDIATE", [])?;
        conn.execute(
            "INSERT INTO patches (id, game_id, name, version, notes, category, storage_dir, enabled, enable_order, file_count, total_bytes, content_sha256, created_at, enabled_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, ?8, ?9, ?10, ?11, NULL)",
            params![
                patch_id,
                game_id,
                name.trim(),
                version.trim(),
                notes.trim(),
                clean_category,
                storage_str,
                file_count,
                total_bytes,
                content_sha256,
                created_at
            ],
        )?;
        {
            let mut pf_stmt = conn.prepare(
                "INSERT INTO patch_files (patch_id, rel_path, sha256, size_bytes)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (rel, hash, sz) in records {
                pf_stmt.execute(params![patch_id, rel, hash, sz])?;
            }
        }
        if let Ok(game) = db::get_game(conn, game_id) {
            let _ = db::clear_sync_tombstone(conn, &game.sync_key, "patch", &content_sha256);
        }
        conn.execute("COMMIT", [])?;
        Ok(())
    })();

    if let Err(e) = tx_res {
        let _ = conn.execute("ROLLBACK", []);
        return Err(e);
    }
    if file_count >= 500 {
        db::checkpoint_wal_truncate(conn);
    }

    db::get_patch(conn, patch_id)
}

pub fn check_patch_conflicts(
    conn: &Connection,
    patch_id: &str,
) -> Result<Vec<ConflictItem>, AppError> {
    let target_patch = db::get_patch(conn, patch_id)?;
    let target_files = db::list_patch_files(conn, patch_id)?;

    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, p.enable_order, pf.rel_path
         FROM patches p
         JOIN patch_files pf ON pf.patch_id = p.id
         WHERE p.game_id = ?1 AND p.enabled = 1 AND p.id != ?2
         ORDER BY COALESCE(p.enable_order, 0) ASC",
    )?;
    let rows = stmt.query_map(params![target_patch.game_id, patch_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(3)?,
        ))
    })?;

    // Last writer (highest enable_order) wins
    let mut owners: HashMap<String, (String, String)> = HashMap::new();
    for row in rows {
        let (pid, pname, rel) = row?;
        owners.insert(rel_path_key(&rel), (pid, pname));
    }

    let mut conflicts = Vec::new();
    for tf in target_files {
        if let Some((pid, pname)) = owners.get(&rel_path_key(&tf.rel_path)) {
            conflicts.push(ConflictItem {
                rel_path: tf.rel_path,
                conflicting_patch_id: pid.clone(),
                conflicting_patch_name: pname.clone(),
            });
        }
    }
    Ok(conflicts)
}

fn is_editable_config_path(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "ini"
            | "cfg"
            | "conf"
            | "json"
            | "jsonc"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "txt"
            | "lua"
            | "bat"
            | "cmd"
            | "log"
            | "csv"
            | "sav"
            | "rpgsave"
            | "sl2"
            | "db"
            | "sqlite"
            | "sqlite3"
    )
}

fn unlink_if_exists(path: &Path) -> Result<(), AppError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            set_readonly_flag(path, false);
            match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.into()),
            }
        }
        Err(err) => Err(err.into()),
    }
}

const HARDLINK_MIN_BYTES: u64 = 4096;

#[cfg(windows)]
fn file_id_pair(path: &Path) -> Option<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileTime {
        low_date_time: u32,
        high_date_time: u32,
    }
    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    const _: [(); 52] = [(); std::mem::size_of::<ByHandleFileInformation>()];

    extern "system" {
        fn GetFileInformationByHandle(
            hfile: *mut std::ffi::c_void,
            lpfileinformation: *mut ByHandleFileInformation,
        ) -> i32;
    }

    let file = File::open(path).ok()?;
    let mut info = unsafe { std::mem::zeroed::<ByHandleFileInformation>() };
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as *mut _, &mut info) };
    if ok == 0 {
        None
    } else {
        Some((
            info.volume_serial_number,
            info.file_index_high,
            info.file_index_low,
        ))
    }
}

#[cfg(not(windows))]
fn file_id_pair(path: &Path) -> Option<(u64, u64, u32)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some((m.dev(), m.ino(), 0))
}

pub fn are_same_file_id(a: &Path, b: &Path) -> bool {
    match (file_id_pair(a), file_id_pair(b)) {
        (Some(id_a), Some(id_b)) => id_a == id_b,
        _ => false,
    }
}

pub struct HardlinkDedupTask {
    pub repo_file: PathBuf,
    pub game_file: PathBuf,
    pub expected_sha256: String,
    pub size_bytes: i64,
}

pub fn collect_dedup_tasks(
    conn: &Connection,
    repo_root: &Path,
) -> Result<Vec<HardlinkDedupTask>, AppError> {
    let mut stmt = conn.prepare("SELECT id, install_dir FROM games WHERE TRIM(install_dir) != ''")?;
    let games: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
        .filter_map(Result::ok)
        .collect();
    drop(stmt);

    let mut tasks = Vec::new();
    for (game_id, install_dir) in games {
        let game_dir = Path::new(&install_dir);
        if !game_dir.is_dir() {
            continue;
        }
        let effective = collect_effective_files(conn, &game_id)?;
        for ef in effective.into_values() {
            if ef.size_bytes < HARDLINK_MIN_BYTES as i64
                || is_editable_config_path(Path::new(&ef.rel_path))
            {
                continue;
            }
            let sdir = db::resolve_stored_path(repo_root, &ef.storage_dir);
            let Ok(repo_file) = join_rel_path(&sdir, &ef.rel_path) else {
                continue;
            };
            let Ok(game_file) = join_rel_path(game_dir, &ef.rel_path) else {
                continue;
            };
            tasks.push(HardlinkDedupTask {
                repo_file,
                game_file,
                expected_sha256: ef.expected_sha256,
                size_bytes: ef.size_bytes,
            });
        }
    }
    Ok(tasks)
}

pub fn run_dedup_tasks(tasks: &[HardlinkDedupTask]) -> HardlinkDedupResult {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    if tasks.is_empty() {
        return HardlinkDedupResult {
            linked_files: 0,
            already_linked: 0,
            skipped_files: 0,
            freed_bytes: 0,
        };
    }

    let linked_files = AtomicUsize::new(0);
    let already_linked = AtomicUsize::new(0);
    let skipped_files = AtomicUsize::new(0);
    let freed_bytes = AtomicU64::new(0);
    let next_idx = AtomicUsize::new(0);
    let workers = parallel_worker_count(tasks.len());

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= tasks.len() {
                    break;
                }
                let task = &tasks[idx];
                let expected_sz = task.size_bytes.max(0) as u64;
                let Ok(repo_meta) = std::fs::metadata(&task.repo_file) else {
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                let Ok(game_meta) = std::fs::metadata(&task.game_file) else {
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                if !repo_meta.is_file()
                    || !game_meta.is_file()
                    || repo_meta.len() != expected_sz
                    || game_meta.len() != expected_sz
                {
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if are_same_file_id(&task.repo_file, &task.game_file) {
                    already_linked.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let game_hash = match sha256_file(&task.game_file) {
                    Ok(h) => h,
                    Err(_) => {
                        skipped_files.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };
                let repo_hash = match sha256_file(&task.repo_file) {
                    Ok(h) => h,
                    Err(_) => {
                        skipped_files.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };
                if game_hash != task.expected_sha256 || repo_hash != task.expected_sha256 {
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                }

                let Some(parent) = task.game_file.parent() else {
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                let suffix = uuid::Uuid::new_v4().to_string();
                let tmp_link = parent.join(format!(".mv_hl_tmp_{suffix}"));
                let bak_old = parent.join(format!(".mv_hl_bak_{suffix}"));

                set_readonly_flag(&task.repo_file, true);
                if std::fs::hard_link(&task.repo_file, &tmp_link).is_err() {
                    let _ = remove_file_force(&tmp_link);
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                set_readonly_flag(&task.game_file, false);
                if std::fs::rename(&task.game_file, &bak_old).is_err() {
                    let _ = remove_file_force(&tmp_link);
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if std::fs::rename(&tmp_link, &task.game_file).is_err() {
                    let _ = std::fs::rename(&bak_old, &task.game_file);
                    let _ = remove_file_force(&tmp_link);
                    skipped_files.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let _ = remove_file_force(&bak_old);
                linked_files.fetch_add(1, Ordering::Relaxed);
                freed_bytes.fetch_add(expected_sz, Ordering::Relaxed);
            });
        }
    });

    HardlinkDedupResult {
        linked_files: linked_files.load(Ordering::Relaxed),
        already_linked: already_linked.load(Ordering::Relaxed),
        skipped_files: skipped_files.load(Ordering::Relaxed),
        freed_bytes: freed_bytes.load(Ordering::Relaxed),
    }
}

pub fn deduplicate_repo_hardlinks(
    conn: &Connection,
    repo_root: &Path,
) -> Result<HardlinkDedupResult, AppError> {
    let tasks = collect_dedup_tasks(conn, repo_root)?;
    Ok(run_dedup_tasks(&tasks))
}

fn deploy_file_smart_prepared(src: &Path, dst: &Path, size_bytes: u64) -> Result<(), AppError> {
    // Always unlink existing destination first so hardlinked repo files are never mutated in place.
    unlink_if_exists(dst)?;
    if size_bytes >= HARDLINK_MIN_BYTES
        && !is_editable_config_path(src)
        && std::fs::hard_link(src, dst).is_ok()
    {
        set_readonly_flag(dst, true);
        return Ok(());
    }
    set_readonly_flag(src, false);
    std::fs::copy(src, dst)?;
    Ok(())
}

struct RollbackCopy {
    target_path: PathBuf,
    temp_prev: Option<PathBuf>,
    created_backup_path: Option<PathBuf>,
}

pub fn enable_patch(
    conn: &Connection,
    repo_root: &Path,
    patch_id: &str,
    force_override: bool,
) -> Result<EnablePatchResult, AppError> {
    enable_patch_with_progress(conn, repo_root, patch_id, force_override, false, |_, _, _, _| {})
}

pub fn enable_patch_with_progress<F>(
    conn: &Connection,
    repo_root: &Path,
    patch_id: &str,
    force_override: bool,
    async_temp_cleanup: bool,
    on_progress: F,
) -> Result<EnablePatchResult, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    let patch = db::get_patch(conn, patch_id)?;
    if patch.enabled {
        return Ok(EnablePatchResult {
            applied: true,
            conflicts: vec![],
            backed_up_originals: 0,
            deployed_files: 0,
        });
    }

    let game = db::get_game(conn, &patch.game_id)?;
    let game_dir = PathBuf::from(&game.install_dir);
    if !game_dir.is_dir() {
        return Err(AppError::NotFound(format!(
            "游戏安装目录不存在: {}",
            game_dir.display()
        )));
    }

    let conflicts = check_patch_conflicts(conn, patch_id)?;
    if !conflicts.is_empty() && !force_override {
        return Ok(EnablePatchResult {
            applied: false,
            conflicts,
            backed_up_originals: 0,
            deployed_files: 0,
        });
    }

    let progress = ThrottledProgress::new(&on_progress);
    let patch_files = db::list_patch_files(conn, patch_id)?;
    let patch_storage = db::resolve_stored_path(repo_root, &patch.storage_dir);
    let originals_root = repo_root.join("originals").join(&game.id);

    // Existing original backup keys (case-insensitive)
    let mut existing_orig_keys = HashSet::new();
    {
        let mut stmt =
            conn.prepare("SELECT rel_path FROM original_backups WHERE game_id = ?1")?;
        let rows = stmt.query_map(params![game.id], |row| row.get::<_, String>(0))?;
        for r in rows {
            existing_orig_keys.insert(rel_path_key(&r?));
        }
    }

    // Files already owned by other enabled patches (cannot treat them as pristine original!)
    let mut active_patch_keys = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT pf.rel_path FROM patch_files pf
             JOIN patches p ON p.id = pf.patch_id
             WHERE p.game_id = ?1 AND p.enabled = 1 AND p.id != ?2",
        )?;
        let rows = stmt.query_map(params![game.id, patch.id], |row| row.get::<_, String>(0))?;
        for r in rows {
            active_patch_keys.insert(rel_path_key(&r?));
        }
    }

    // Deduplicate case-insensitively keeping last entry so parallel targets are strictly disjoint
    let mut deduped_indices: HashMap<String, usize> = HashMap::with_capacity(patch_files.len());
    for (i, pf) in patch_files.iter().enumerate() {
        deduped_indices.insert(rel_path_key(&pf.rel_path), i);
    }
    let mut ordered_indices: Vec<usize> = deduped_indices.into_values().collect();
    ordered_indices.sort_unstable();

    struct EnableTask {
        idx: usize,
        rel_path: String,
        src: PathBuf,
        target: PathBuf,
        size_bytes: u64,
        target_exists: bool,
        orig_dest: Option<PathBuf>,
    }

    let temp_dir = repo_root
        .join("_txn")
        .join(format!("{}_{}", patch.id, uuid::Uuid::new_v4()));
    let mut needs_temp_dir = false;
    let mut tasks = Vec::with_capacity(ordered_indices.len());

    for (task_idx, pf_idx) in ordered_indices.into_iter().enumerate() {
        let pf = &patch_files[pf_idx];
        let src = join_rel_path(&patch_storage, &pf.rel_path)?;
        if !src.is_file() {
            return Err(AppError::NotFound(format!(
                "仓库缺少补丁文件: {}",
                src.display()
            )));
        }
        let target = join_rel_path(&game_dir, &pf.rel_path)?;
        let target_exists = target.is_file();
        let key = rel_path_key(&pf.rel_path);
        let orig_dest = if target_exists
            && !existing_orig_keys.contains(&key)
            && !active_patch_keys.contains(&key)
        {
            existing_orig_keys.insert(key);
            Some(join_rel_path(&originals_root, &pf.rel_path)?)
        } else {
            if target_exists {
                needs_temp_dir = true;
            }
            None
        };

        tasks.push(EnableTask {
            idx: task_idx,
            rel_path: pf.rel_path.clone(),
            src,
            target,
            size_bytes: pf.size_bytes.max(0) as u64,
            target_exists,
            orig_dest,
        });
    }

    if needs_temp_dir {
        std::fs::create_dir_all(&temp_dir)?;
    }

    let total = tasks.len();
    progress.emit_force("deploy", "正在部署文件", 0, total);

    let mut rollback_stack: Vec<RollbackCopy> = Vec::with_capacity(total);
    let mut new_originals: Vec<(String, String, String)> = Vec::new();

    let copy_step: Result<(), AppError> = (|| {
        ensure_parent_dirs(
            tasks
                .iter()
                .map(|t| t.target.as_path())
                .chain(tasks.iter().filter_map(|t| t.orig_dest.as_deref())),
        )?;
        if tasks.is_empty() {
            return Ok(());
        }

        let next_idx = AtomicUsize::new(0);
        let done_count = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let first_err: Mutex<Option<AppError>> = Mutex::new(None);
        let rb_chunks: Mutex<Vec<Vec<RollbackCopy>>> = Mutex::new(Vec::new());
        let orig_chunks: Mutex<Vec<Vec<(String, String, String)>>> = Mutex::new(Vec::new());
        let workers = parallel_worker_count(total);

        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    let mut local_rb = Vec::new();
                    let mut local_orig = Vec::new();
                    loop {
                        if failed.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = next_idx.fetch_add(1, Ordering::Relaxed);
                        if i >= total {
                            break;
                        }
                        let t = &tasks[i];
                        let step_res: Result<(), AppError> = (|| {
                            let mut temp_prev = None;
                            let mut created_backup_path = None;

                            if t.target_exists {
                                if let Some(orig_dest) = &t.orig_dest {
                                    let _ = unlink_if_exists(orig_dest);
                                    let orig_hash = match copy_and_sha256(&t.target, orig_dest) {
                                        Ok(h) => h,
                                        Err(e) => {
                                            let _ = std::fs::remove_file(orig_dest);
                                            prune_empty_parents(orig_dest.parent(), &originals_root);
                                            return Err(e);
                                        }
                                    };
                                    local_orig.push((
                                        t.rel_path.clone(),
                                        orig_dest.to_string_lossy().into_owned(),
                                        orig_hash,
                                    ));
                                    created_backup_path = Some(orig_dest.clone());
                                } else {
                                    let tmp_file = temp_dir.join(format!("{}.bak", t.idx));
                                    std::fs::copy(&t.target, &tmp_file)?;
                                    temp_prev = Some(tmp_file);
                                }
                            }

                            local_rb.push(RollbackCopy {
                                target_path: t.target.clone(),
                                temp_prev,
                                created_backup_path,
                            });
                            deploy_file_smart_prepared(&t.src, &t.target, t.size_bytes)?;
                            Ok(())
                        })();

                        if let Err(err) = step_res {
                            failed.store(true, Ordering::Relaxed);
                            if let Ok(mut guard) = first_err.lock() {
                                if guard.is_none() {
                                    *guard = Some(err);
                                }
                            }
                            break;
                        }

                        let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                        progress.emit_throttled("deploy", "正在部署文件", done, total);
                    }
                    if let Ok(mut guard) = rb_chunks.lock() {
                        guard.push(local_rb);
                    }
                    if let Ok(mut guard) = orig_chunks.lock() {
                        guard.push(local_orig);
                    }
                });
            }
        });

        if let Ok(mut guard) = rb_chunks.lock() {
            for chunk in guard.drain(..) {
                rollback_stack.extend(chunk);
            }
        }
        if let Ok(mut guard) = orig_chunks.lock() {
            for chunk in guard.drain(..) {
                new_originals.extend(chunk);
            }
        }
        if let Ok(mut guard) = first_err.lock() {
            if let Some(err) = guard.take() {
                return Err(err);
            }
        }
        Ok(())
    })();

    if let Err(err) = copy_step {
        // Rollback filesystem changes
        for rb in rollback_stack.into_iter().rev() {
            if let Some(prev) = rb.temp_prev {
                let _ = unlink_if_exists(&rb.target_path);
                let _ = std::fs::copy(&prev, &rb.target_path);
            } else if let Some(orig) = rb.created_backup_path {
                let _ = unlink_if_exists(&rb.target_path);
                if orig.is_file() && std::fs::rename(&orig, &rb.target_path).is_err() {
                    let _ = std::fs::copy(&orig, &rb.target_path);
                    let _ = remove_file_force(&orig);
                }
                prune_empty_parents(orig.parent(), &originals_root);
            } else {
                let _ = remove_file_force(&rb.target_path);
                prune_empty_parents(rb.target_path.parent(), &game_dir);
            }
        }
        if needs_temp_dir {
            let _ = std::fs::remove_dir_all(&temp_dir);
        }
        return Err(AppError::Io(io::Error::other(format!(
            "部署失败（文件可能正被游戏进程占用，已自动回滚本次操作）: {err}"
        ))));
    }

    let now = chrono::Utc::now().timestamp();
    let backed_up_count = new_originals.len();
    let deployed_count = total;

    conn.execute("BEGIN IMMEDIATE", [])?;
    let db_res: Result<(), AppError> = (|| {
        {
            let mut orig_stmt = conn.prepare(
                "INSERT OR IGNORE INTO original_backups (game_id, rel_path, backup_file_path, original_sha256, backed_up_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (rel, bpath, hash) in &new_originals {
                orig_stmt.execute(params![game.id, rel, bpath, hash, now])?;
            }
        }
        let next_order: i64 = conn.query_row(
            "SELECT COALESCE(MAX(enable_order), 0) + 1 FROM patches WHERE game_id = ?1 AND enabled = 1",
            params![game.id],
            |row| row.get(0),
        )?;
        conn.execute(
            "UPDATE patches SET enabled = 1, enable_order = ?1, enabled_at = ?2 WHERE id = ?3",
            params![next_order, now, patch.id],
        )?;
        conn.execute("COMMIT", [])?;
        Ok(())
    })();

    if let Err(e) = db_res {
        let _ = conn.execute("ROLLBACK", []);
        for rb in rollback_stack.into_iter().rev() {
            if let Some(prev) = rb.temp_prev {
                let _ = unlink_if_exists(&rb.target_path);
                let _ = std::fs::copy(&prev, &rb.target_path);
            } else if let Some(orig) = rb.created_backup_path {
                let _ = unlink_if_exists(&rb.target_path);
                if orig.is_file() && std::fs::rename(&orig, &rb.target_path).is_err() {
                    let _ = std::fs::copy(&orig, &rb.target_path);
                    let _ = remove_file_force(&orig);
                }
                prune_empty_parents(orig.parent(), &originals_root);
            } else {
                let _ = remove_file_force(&rb.target_path);
                prune_empty_parents(rb.target_path.parent(), &game_dir);
            }
        }
        if needs_temp_dir {
            let _ = std::fs::remove_dir_all(&temp_dir);
        }
        return Err(e);
    }

    if needs_temp_dir {
        if async_temp_cleanup {
            std::thread::spawn(move || {
                let _ = std::fs::remove_dir_all(temp_dir);
            });
        } else {
            let _ = std::fs::remove_dir_all(&temp_dir);
        }
    }

    Ok(EnablePatchResult {
        applied: true,
        conflicts,
        backed_up_originals: backed_up_count,
        deployed_files: deployed_count,
    })
}

pub fn disable_patch(
    conn: &Connection,
    repo_root: &Path,
    patch_id: &str,
) -> Result<DisablePatchResult, AppError> {
    disable_patch_with_progress(conn, repo_root, patch_id, |_, _, _, _| {})
}

pub fn disable_patch_with_progress<F>(
    conn: &Connection,
    repo_root: &Path,
    patch_id: &str,
    on_progress: F,
) -> Result<DisablePatchResult, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    let patch = db::get_patch(conn, patch_id)?;
    if !patch.enabled {
        return Ok(DisablePatchResult {
            removed_files: 0,
            restored_originals: 0,
            restored_from_lower_patch: 0,
        });
    }

    let progress = ThrottledProgress::new(&on_progress);
    let game = db::get_game(conn, &patch.game_id)?;
    let game_dir = PathBuf::from(&game.install_dir);
    let originals_root = repo_root.join("originals").join(&game.id);
    let patch_files = db::list_patch_files(conn, patch_id)?;

    // Build fallback map from remaining enabled patches (highest enable_order wins)
    let mut fallback_owners: HashMap<String, (PathBuf, u64)> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT p.storage_dir, pf.rel_path, pf.size_bytes
             FROM patches p
             JOIN patch_files pf ON pf.patch_id = p.id
             WHERE p.game_id = ?1 AND p.enabled = 1 AND p.id != ?2
             ORDER BY COALESCE(p.enable_order, 0) ASC",
        )?;
        let rows = stmt.query_map(params![game.id, patch.id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        for r in rows {
            let (sdir, rel, sz) = r?;
            let resolved_sdir = db::resolve_stored_path(repo_root, &sdir);
            if let Ok(src) = join_rel_path(&resolved_sdir, &rel) {
                fallback_owners.insert(rel_path_key(&rel), (src, sz.max(0) as u64));
            }
        }
    }

    // Track pre-existing modified files (>3 GiB EXE capture without full mirror) so disable never deletes vanilla files!
    let mut preexisting_keys: HashSet<String> = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT rel_path FROM patch_files WHERE patch_id = ?1 AND was_preexisting != 0",
        )?;
        let rows = stmt.query_map(params![patch_id], |row| row.get::<_, String>(0))?;
        for r in rows {
            preexisting_keys.insert(rel_path_key(&r?));
        }
    }

    // Load original backups map (case-insensitive key -> (stored_rel_path, backup_file_path))
    let mut orig_map: HashMap<String, (String, String)> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT rel_path, backup_file_path FROM original_backups WHERE game_id = ?1",
        )?;
        let rows = stmt.query_map(params![game.id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for r in rows {
            let (rel, bpath) = r?;
            orig_map.insert(rel_path_key(&rel), (rel, bpath));
        }
    }

    // Deduplicate case-insensitively keeping last entry so parallel targets are strictly disjoint
    let mut deduped_indices: HashMap<String, usize> = HashMap::with_capacity(patch_files.len());
    for (i, pf) in patch_files.iter().enumerate() {
        deduped_indices.insert(rel_path_key(&pf.rel_path), i);
    }
    let mut ordered_indices: Vec<usize> = deduped_indices.into_values().collect();
    ordered_indices.sort_unstable();

    enum DisableAction {
        RestoreFromLower {
            lower_src: PathBuf,
            size_bytes: u64,
            target: PathBuf,
        },
        RestoreOriginal {
            stored_rel: String,
            bpath: PathBuf,
            target: PathBuf,
        },
        RemoveAdded {
            target: PathBuf,
        },
        PreserveUnbackedVanilla,
    }

    let mut tasks = Vec::with_capacity(ordered_indices.len());
    let mut ensure_dirs: Vec<PathBuf> = Vec::new();
    let mut prune_orig_dirs: HashSet<PathBuf> = HashSet::new();
    let mut prune_game_dirs: HashSet<PathBuf> = HashSet::new();

    for pf_idx in ordered_indices {
        let pf = &patch_files[pf_idx];
        let key = rel_path_key(&pf.rel_path);
        let target = join_rel_path(&game_dir, &pf.rel_path)?;

        if let Some((lower_src, size_bytes)) = fallback_owners.get(&key) {
            if !lower_src.is_file() {
                return Err(AppError::NotFound(format!(
                    "下层已启用补丁缺少源文件，无法安全回退: {}",
                    lower_src.display()
                )));
            }
            ensure_dirs.push(target.clone());
            tasks.push(DisableAction::RestoreFromLower {
                lower_src: lower_src.clone(),
                size_bytes: *size_bytes,
                target,
            });
        } else if let Some((stored_rel, bpath_str)) = orig_map.get(&key) {
            let bpath = db::resolve_stored_path(repo_root, bpath_str);
            if !bpath.is_file() {
                return Err(AppError::NotFound(format!(
                    "原版备份文件丢失，无法安全还原: {}",
                    bpath.display()
                )));
            }
            ensure_dirs.push(target.clone());
            if let Some(p) = bpath.parent() {
                prune_orig_dirs.insert(p.to_path_buf());
            }
            tasks.push(DisableAction::RestoreOriginal {
                stored_rel: stored_rel.clone(),
                bpath,
                target,
            });
        } else if preexisting_keys.contains(&key) {
            // Captured without full pre-mirror (>3 GiB game): never delete pre-existing vanilla files!
            tasks.push(DisableAction::PreserveUnbackedVanilla);
        } else {
            if let Some(p) = target.parent() {
                prune_game_dirs.insert(p.to_path_buf());
            }
            tasks.push(DisableAction::RemoveAdded { target });
        }
    }

    ensure_parent_dirs(&ensure_dirs)?;

    let total = tasks.len();
    progress.emit_force("restore", "正在还原文件", 0, total);

    let removed_files = AtomicUsize::new(0);
    let restored_originals = AtomicUsize::new(0);
    let restored_from_lower_patch = AtomicUsize::new(0);
    let mut restored_orig_items: Vec<(String, PathBuf)> = Vec::new();

    if !tasks.is_empty() {
        let next_idx = AtomicUsize::new(0);
        let done_count = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let first_err: Mutex<Option<AppError>> = Mutex::new(None);
        let delete_chunks: Mutex<Vec<Vec<(String, PathBuf)>>> = Mutex::new(Vec::new());
        let workers = parallel_worker_count(total);

        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    let mut local_del_items = Vec::new();
                    loop {
                        if failed.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = next_idx.fetch_add(1, Ordering::Relaxed);
                        if i >= total {
                            break;
                        }
                        let res: Result<(), AppError> = match &tasks[i] {
                            DisableAction::RestoreFromLower {
                                lower_src,
                                size_bytes,
                                target,
                            } => deploy_file_smart_prepared(lower_src, target, *size_bytes).map(|()| {
                                restored_from_lower_patch.fetch_add(1, Ordering::Relaxed);
                            }),
                            DisableAction::RestoreOriginal {
                                stored_rel,
                                bpath,
                                target,
                            } => (|| -> Result<(), AppError> {
                                // Link (same NTFS volume) or copy original back first without removing backup from originals/ until DB commits.
                                unlink_if_exists(target)?;
                                set_readonly_flag(bpath, false);
                                if std::fs::hard_link(bpath, target).is_err() {
                                    std::fs::copy(bpath, target)?;
                                }
                                restored_originals.fetch_add(1, Ordering::Relaxed);
                                local_del_items.push((stored_rel.clone(), bpath.clone()));
                                Ok(())
                            })(),
                            DisableAction::RemoveAdded { target } => (|| -> Result<(), AppError> {
                                if target.symlink_metadata().is_ok() {
                                    remove_file_force(target)?;
                                    removed_files.fetch_add(1, Ordering::Relaxed);
                                }
                                Ok(())
                            })(),
                            DisableAction::PreserveUnbackedVanilla => Ok(()),
                        };

                        if let Err(err) = res {
                            failed.store(true, Ordering::Relaxed);
                            if let Ok(mut guard) = first_err.lock() {
                                if guard.is_none() {
                                    *guard = Some(err);
                                }
                            }
                            break;
                        }

                        let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                        progress.emit_throttled("restore", "正在还原文件", done, total);
                    }
                    if let Ok(mut guard) = delete_chunks.lock() {
                        guard.push(local_del_items);
                    }
                });
            }
        });

        if let Ok(mut guard) = delete_chunks.lock() {
            for chunk in guard.drain(..) {
                restored_orig_items.extend(chunk);
            }
        }
        let err_opt = first_err.lock().ok().and_then(|mut g| g.take());
        if let Some(err) = err_opt {
            return Err(err);
        }
    }

    conn.execute("BEGIN IMMEDIATE", [])?;
    let db_res: Result<(), AppError> = (|| {
        {
            let mut del_stmt = conn.prepare(
                "DELETE FROM original_backups WHERE game_id = ?1 AND rel_path = ?2",
            )?;
            for (rel, _) in &restored_orig_items {
                del_stmt.execute(params![game.id, rel])?;
            }
        }
        conn.execute(
            "UPDATE patches SET enabled = 0, enable_order = NULL, enabled_at = NULL WHERE id = ?1",
            params![patch.id],
        )?;
        conn.execute("COMMIT", [])?;
        Ok(())
    })();

    if let Err(e) = db_res {
        let _ = conn.execute("ROLLBACK", []);
        return Err(e);
    }

    if !restored_orig_items.is_empty() {
        let next_del = AtomicUsize::new(0);
        let del_workers = parallel_worker_count(restored_orig_items.len());
        std::thread::scope(|s| {
            for _ in 0..del_workers {
                s.spawn(|| loop {
                    let i = next_del.fetch_add(1, Ordering::Relaxed);
                    if i >= restored_orig_items.len() {
                        break;
                    }
                    let _ = remove_file_force(&restored_orig_items[i].1);
                });
            }
        });
    }

    let mut sorted_orig_dirs: Vec<PathBuf> = prune_orig_dirs.into_iter().collect();
    sorted_orig_dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in sorted_orig_dirs {
        prune_empty_parents(Some(d.as_path()), &originals_root);
    }

    let mut sorted_game_dirs: Vec<PathBuf> = prune_game_dirs.into_iter().collect();
    sorted_game_dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in sorted_game_dirs {
        prune_empty_parents(Some(d.as_path()), &game_dir);
    }

    Ok(DisablePatchResult {
        removed_files: removed_files.load(Ordering::Relaxed),
        restored_originals: restored_originals.load(Ordering::Relaxed),
        restored_from_lower_patch: restored_from_lower_patch.load(Ordering::Relaxed),
    })
}

pub fn delete_patch(
    conn: &Connection,
    repo_root: &Path,
    patch_id: &str,
) -> Result<(), AppError> {
    let patch = db::get_patch(conn, patch_id)?;
    let content_sha = db::get_patch_content_sha256_cached(conn, patch_id)?
        .or_else(|| crate::bundle::compute_patch_content_sha256(conn, patch_id).ok())
        .unwrap_or_default();
    let game_sync_key = db::get_game(conn, &patch.game_id)
        .ok()
        .map(|g| g.sync_key)
        .unwrap_or_default();
    if patch.enabled {
        let _ = disable_patch(conn, repo_root, patch_id)?;
    }
    let storage = db::resolve_stored_path(repo_root, &patch.storage_dir);
    if storage.exists() {
        remove_dir_all_force(&storage)?;
    }
    prune_empty_parents(storage.parent(), &repo_root.join("patches"));
    conn.execute("DELETE FROM patches WHERE id = ?1", params![patch_id])?;
    if !game_sync_key.is_empty() && !content_sha.is_empty() {
        let _ = db::record_sync_tombstone(conn, &game_sync_key, "patch", &content_sha);
    }
    if patch.file_count >= 500 {
        db::checkpoint_wal_truncate(conn);
    }
    Ok(())
}

fn common_dir_prefix(rel_paths: &[String]) -> String {
    let Some(first) = rel_paths.first() else {
        return String::new();
    };
    let first_dirs: Vec<&str> = first
        .rsplit_once('/')
        .map(|(d, _)| d.split('/').collect())
        .unwrap_or_default();
    if first_dirs.is_empty() {
        return String::new();
    }
    let mut common_len = first_dirs.len();
    for path in &rel_paths[1..] {
        let dirs: Vec<&str> = path
            .rsplit_once('/')
            .map(|(d, _)| d.split('/').collect())
            .unwrap_or_default();
        common_len = common_len.min(dirs.len());
        let mut matched = 0usize;
        while matched < common_len && dirs[matched].eq_ignore_ascii_case(first_dirs[matched]) {
            matched += 1;
        }
        common_len = matched;
        if common_len == 0 {
            return String::new();
        }
    }
    first_dirs[..common_len].join("/")
}

fn strip_rel_prefix_ci(rel_path: &str, prefix: &str) -> String {
    if prefix.is_empty() {
        return rel_path.to_string();
    }
    let mut parts = rel_path.split('/');
    for p_seg in prefix.split('/') {
        match parts.next() {
            Some(seg) if seg.eq_ignore_ascii_case(p_seg) => {}
            _ => return rel_path.to_string(),
        }
    }
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        rel_path.to_string()
    } else {
        rest.join("/")
    }
}

pub fn list_game_target_dir_options_for_dir(install_dir: &Path) -> Vec<TargetDirOption> {
    if !install_dir.is_dir() {
        return vec![TargetDirOption {
            rel_path: String::new(),
            label: "游戏根目录".into(),
        }];
    }
    analyze_game_dir(install_dir).target_dir_options
}

pub fn list_game_target_dir_options(
    conn: &Connection,
    game_id: &str,
) -> Result<Vec<TargetDirOption>, AppError> {
    let game = db::get_game(conn, game_id)?;
    Ok(list_game_target_dir_options_for_dir(Path::new(
        &game.install_dir,
    )))
}

pub fn relocate_patch(
    conn: &Connection,
    repo_root: &Path,
    patch_id: &str,
    new_target_subdir: &str,
) -> Result<RelocatePatchResult, AppError> {
    let patch = db::get_patch(conn, patch_id)?;
    let patch_files = db::list_patch_files(conn, patch_id)?;
    if patch_files.is_empty() {
        return Ok(RelocatePatchResult {
            patch,
            reenabled: false,
            conflicts: vec![],
            deployed_files: 0,
        });
    }

    let raw_trimmed = new_target_subdir
        .trim()
        .replace('\\', "/")
        .trim_matches('/')
        .to_string();
    let new_prefix = if raw_trimmed.is_empty() {
        String::new()
    } else {
        normalize_rel_path(&raw_trimmed)?
    };

    let rel_paths: Vec<String> = patch_files.iter().map(|f| f.rel_path.clone()).collect();
    let old_prefix = common_dir_prefix(&rel_paths);

    if old_prefix.eq_ignore_ascii_case(&new_prefix) {
        return Ok(RelocatePatchResult {
            reenabled: patch.enabled,
            patch,
            conflicts: vec![],
            deployed_files: 0,
        });
    }

    let mut remapped: Vec<(String, String, String, i64)> = Vec::with_capacity(patch_files.len());
    let mut seen_new_keys = HashSet::new();
    let subdir_opt = if new_prefix.is_empty() {
        None
    } else {
        Some(new_prefix.as_str())
    };
    for pf in &patch_files {
        let tail = strip_rel_prefix_ci(&pf.rel_path, &old_prefix);
        let new_rel = apply_target_subdir(&tail, subdir_opt)?;
        if !seen_new_keys.insert(rel_path_key(&new_rel)) {
            return Err(AppError::InvalidInput(format!(
                "迁移后存在重复文件路径: {new_rel}"
            )));
        }
        remapped.push((
            pf.rel_path.clone(),
            new_rel,
            pf.sha256.clone(),
            pf.size_bytes,
        ));
    }

    let was_enabled = patch.enabled;
    let prev_enable_order = patch.enable_order;
    let prev_enabled_at = patch.enabled_at;
    if was_enabled {
        let _ = disable_patch(conn, repo_root, patch_id)?;
    }

    let storage_dir = db::resolve_stored_path(repo_root, &patch.storage_dir);
    let txn_root = repo_root
        .join("_txn")
        .join(format!("relocate_{patch_id}_{}", uuid::Uuid::new_v4()));
    let stage_dir = txn_root.join("new");
    let old_backup_dir = txn_root.join("old");
    std::fs::create_dir_all(&stage_dir)?;

    let copy_res: Result<(), AppError> = (|| {
        for (old_rel, new_rel, _, _) in &remapped {
            let src = join_rel_path(&storage_dir, old_rel)?;
            if !src.is_file() {
                return Err(AppError::NotFound(format!(
                    "仓库缺少补丁文件: {}",
                    src.display()
                )));
            }
            let dst = join_rel_path(&stage_dir, new_rel)?;
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            set_readonly_flag(&src, false);
            if std::fs::hard_link(&src, &dst).is_err() {
                std::fs::copy(&src, &dst)?;
            }
        }
        Ok(())
    })();

    if let Err(e) = copy_res {
        let _ = remove_dir_all_force(&txn_root);
        if was_enabled {
            let _ = enable_patch(conn, repo_root, patch_id, true);
        }
        return Err(e);
    }

    let mut moved_old = false;
    if storage_dir.exists() {
        if let Err(e) = std::fs::rename(&storage_dir, &old_backup_dir) {
            let _ = remove_dir_all_force(&txn_root);
            return Err(e.into());
        }
        moved_old = true;
    }

    if let Some(parent) = storage_dir.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::rename(&stage_dir, &storage_dir) {
        if moved_old && old_backup_dir.exists() {
            let _ = std::fs::rename(&old_backup_dir, &storage_dir);
        }
        let _ = remove_dir_all_force(&txn_root);
        return Err(e.into());
    }

    let new_content_sha256 = compute_content_sha256_from_triples(
        remapped
            .iter()
            .map(|(_, rel, hash, _)| (rel.as_str(), hash.as_str())),
    );
    let db_res: Result<(), AppError> = (|| {
        conn.execute("BEGIN IMMEDIATE", [])?;
        conn.execute(
            "DELETE FROM patch_files WHERE patch_id = ?1",
            params![patch_id],
        )?;
        {
            let mut pf_stmt = conn.prepare(
                "INSERT INTO patch_files (patch_id, rel_path, sha256, size_bytes)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (_, new_rel, hash, sz) in &remapped {
                pf_stmt.execute(params![patch_id, new_rel, hash, sz])?;
            }
        }
        conn.execute(
            "UPDATE patches SET content_sha256 = ?1 WHERE id = ?2",
            params![new_content_sha256, patch_id],
        )?;
        conn.execute("COMMIT", [])?;
        Ok(())
    })();

    if let Err(e) = db_res {
        let _ = conn.execute("ROLLBACK", []);
        if storage_dir.exists() {
            let _ = remove_dir_all_force(&storage_dir);
        }
        if moved_old && old_backup_dir.exists() {
            let _ = std::fs::rename(&old_backup_dir, &storage_dir);
        }
        let _ = remove_dir_all_force(&txn_root);
        return Err(e);
    }

    let _ = remove_dir_all_force(&txn_root);

    if was_enabled {
        let en = enable_patch(conn, repo_root, patch_id, false)?;
        if en.applied {
            if let Some(orig_order) = prev_enable_order {
                let _ = conn.execute(
                    "UPDATE patches SET enable_order = ?1, enabled_at = COALESCE(?2, enabled_at) WHERE id = ?3",
                    params![orig_order, prev_enabled_at, patch_id],
                );
            }
        }
        let updated_patch = db::get_patch(conn, patch_id)?;
        return Ok(RelocatePatchResult {
            patch: updated_patch,
            reenabled: en.applied,
            conflicts: en.conflicts,
            deployed_files: en.deployed_files,
        });
    }

    let updated_patch = db::get_patch(conn, patch_id)?;
    Ok(RelocatePatchResult {
        patch: updated_patch,
        reenabled: false,
        conflicts: vec![],
        deployed_files: 0,
    })
}

struct EffectiveFile {
    rel_path: String,
    patch_id: String,
    patch_name: String,
    storage_dir: String,
    expected_sha256: String,
    size_bytes: i64,
}

fn collect_effective_files(
    conn: &Connection,
    game_id: &str,
) -> Result<BTreeMap<String, EffectiveFile>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, p.storage_dir, pf.rel_path, pf.sha256, pf.size_bytes
         FROM patches p
         JOIN patch_files pf ON pf.patch_id = p.id
         WHERE p.game_id = ?1 AND p.enabled = 1
         ORDER BY COALESCE(p.enable_order, 0) ASC, pf.rel_path ASC",
    )?;
    let rows = stmt.query_map(params![game_id], |row| {
        Ok(EffectiveFile {
            patch_id: row.get(0)?,
            patch_name: row.get(1)?,
            storage_dir: row.get(2)?,
            rel_path: row.get(3)?,
            expected_sha256: row.get(4)?,
            size_bytes: row.get(5)?,
        })
    })?;

    let mut effective = BTreeMap::new();
    for r in rows {
        let item = r?;
        effective.insert(rel_path_key(&item.rel_path), item);
    }
    Ok(effective)
}

pub fn verify_game_patches(conn: &Connection, game_id: &str) -> Result<IntegrityReport, AppError> {
    verify_game_patches_with_progress(conn, game_id, |_, _, _, _| {})
}

pub fn verify_game_patches_with_progress<F>(
    conn: &Connection,
    game_id: &str,
    on_progress: F,
) -> Result<IntegrityReport, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    let game = db::get_game(conn, game_id)?;
    let game_dir = PathBuf::from(&game.install_dir);
    let effective = collect_effective_files(conn, game_id)?;
    let entries: Vec<EffectiveFile> = effective.into_values().collect();
    let checked_files = entries.len();

    let progress = ThrottledProgress::new(&on_progress);
    progress.emit_force("verify", "正在校验文件", 0, checked_files);

    if entries.is_empty() {
        return Ok(IntegrityReport {
            checked_files: 0,
            healthy_files: 0,
            issues: vec![],
        });
    }

    let next_idx = AtomicUsize::new(0);
    let done_count = AtomicUsize::new(0);
    let healthy_count = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let first_err: Mutex<Option<AppError>> = Mutex::new(None);
    let issue_chunks: Mutex<Vec<Vec<IntegrityIssue>>> = Mutex::new(Vec::new());
    let workers = parallel_worker_count(checked_files);

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let mut local_issues = Vec::new();
                loop {
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= checked_files {
                        break;
                    }
                    let ef = &entries[idx];
                    let res = (|| -> Result<(), AppError> {
                        let target = join_rel_path(&game_dir, &ef.rel_path)?;
                        if !target.is_file() {
                            local_issues.push(IntegrityIssue {
                                rel_path: ef.rel_path.clone(),
                                patch_id: ef.patch_id.clone(),
                                patch_name: ef.patch_name.clone(),
                                expected_sha256: ef.expected_sha256.clone(),
                                actual_sha256: None,
                                status: "missing".into(),
                            });
                            return Ok(());
                        }
                        let actual = sha256_file(&target)?;
                        if actual != ef.expected_sha256 {
                            local_issues.push(IntegrityIssue {
                                rel_path: ef.rel_path.clone(),
                                patch_id: ef.patch_id.clone(),
                                patch_name: ef.patch_name.clone(),
                                expected_sha256: ef.expected_sha256.clone(),
                                actual_sha256: Some(actual),
                                status: "modified".into(),
                            });
                        } else {
                            healthy_count.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(())
                    })();

                    if let Err(err) = res {
                        failed.store(true, Ordering::Relaxed);
                        if let Ok(mut guard) = first_err.lock() {
                            if guard.is_none() {
                                *guard = Some(err);
                            }
                        }
                        break;
                    }

                    let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                    progress.emit_throttled("verify", "正在校验文件", done, checked_files);
                }
                if let Ok(mut guard) = issue_chunks.lock() {
                    guard.push(local_issues);
                }
            });
        }
    });

    if let Some(err) = first_err.lock().ok().and_then(|mut g| g.take()) {
        return Err(err);
    }

    let mut issues = Vec::new();
    if let Ok(mut guard) = issue_chunks.lock() {
        for chunk in guard.drain(..) {
            issues.extend(chunk);
        }
    }
    issues.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    Ok(IntegrityReport {
        checked_files,
        healthy_files: healthy_count.load(Ordering::Relaxed),
        issues,
    })
}

pub fn redeploy_game_patches(
    conn: &Connection,
    repo_root: &Path,
    game_id: &str,
) -> Result<usize, AppError> {
    redeploy_game_patches_with_progress(conn, repo_root, game_id, |_, _, _, _| {})
}

pub fn redeploy_game_patches_with_progress<F>(
    conn: &Connection,
    repo_root: &Path,
    game_id: &str,
    on_progress: F,
) -> Result<usize, AppError>
where
    F: Fn(&str, &str, usize, usize) + Sync,
{
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    let game = db::get_game(conn, game_id)?;
    let game_dir = PathBuf::from(&game.install_dir);
    if !game_dir.is_dir() {
        return Err(AppError::NotFound("游戏目录不存在".into()));
    }
    let effective = collect_effective_files(conn, game_id)?;
    let entries: Vec<EffectiveFile> = effective.into_values().collect();
    let total = entries.len();

    let progress = ThrottledProgress::new(&on_progress);
    progress.emit_force("redeploy", "正在重新部署", 0, total);
    if entries.is_empty() {
        return Ok(0);
    }

    let mut targets = Vec::with_capacity(total);
    let mut sources = Vec::with_capacity(total);
    for ef in &entries {
        let target = join_rel_path(&game_dir, &ef.rel_path)?;
        let sdir = db::resolve_stored_path(repo_root, &ef.storage_dir);
        let src = join_rel_path(&sdir, &ef.rel_path)?;
        targets.push(target);
        sources.push(src);
    }
    ensure_parent_dirs(&targets)?;

    let next_idx = AtomicUsize::new(0);
    let done_count = AtomicUsize::new(0);
    let redeployed = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let first_err: Mutex<Option<AppError>> = Mutex::new(None);
    let workers = parallel_worker_count(total);

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                if failed.load(Ordering::Relaxed) {
                    break;
                }
                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= total {
                    break;
                }
                let ef = &entries[idx];
                let target = &targets[idx];
                let src = &sources[idx];
                let res = (|| -> Result<(), AppError> {
                    let needs_copy = match std::fs::metadata(target) {
                        Ok(meta) if meta.is_file() => {
                            if ef.size_bytes >= 0 && meta.len() != ef.size_bytes as u64 {
                                true
                            } else {
                                sha256_file(target)? != ef.expected_sha256
                            }
                        }
                        _ => true,
                    };
                    if needs_copy {
                        if !src.is_file() {
                            return Err(AppError::NotFound(format!(
                                "仓库源文件丢失: {}",
                                src.display()
                            )));
                        }
                        deploy_file_smart_prepared(src, target, ef.size_bytes.max(0) as u64)?;
                        redeployed.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(())
                })();

                if let Err(err) = res {
                    failed.store(true, Ordering::Relaxed);
                    if let Ok(mut guard) = first_err.lock() {
                        if guard.is_none() {
                            *guard = Some(err);
                        }
                    }
                    break;
                }

                let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                progress.emit_throttled("redeploy", "正在重新部署", done, total);
            });
        }
    });

    if let Some(err) = first_err.lock().ok().and_then(|mut g| g.take()) {
        return Err(err);
    }

    Ok(redeployed.load(Ordering::Relaxed))
}

pub fn get_directory_audit(
    conn: &Connection,
    game_id: &str,
) -> Result<Vec<DirectoryAuditEntry>, AppError> {
    let game = db::get_game(conn, game_id)?;
    let game_dir = PathBuf::from(&game.install_dir);
    let effective = collect_effective_files(conn, game_id)?;

    let mut orig_keys = HashSet::new();
    let mut stmt = conn.prepare("SELECT rel_path FROM original_backups WHERE game_id = ?1")?;
    let rows = stmt.query_map(params![game_id], |row| row.get::<_, String>(0))?;
    for r in rows {
        orig_keys.insert(rel_path_key(&r?));
    }

    let mut out = Vec::new();
    for (key, ef) in effective {
        let target = join_rel_path(&game_dir, &ef.rel_path)?;
        let status = if !target.is_file() {
            "missing"
        } else if sha256_file(&target)? == ef.expected_sha256 {
            "ok"
        } else {
            "modified"
        };
        out.push(DirectoryAuditEntry {
            rel_path: ef.rel_path,
            owner_patch_id: ef.patch_id,
            owner_patch_name: ef.patch_name,
            has_original_backup: orig_keys.contains(&key),
            size_bytes: ef.size_bytes,
            status: status.to_string(),
        });
    }
    Ok(out)
}

pub fn list_patch_files(
    conn: &Connection,
    patch_id: &str,
) -> Result<Vec<PatchFileDetail>, AppError> {
    let patch = db::get_patch(conn, patch_id)?;
    let game = db::get_game(conn, &patch.game_id)?;
    let game_dir = PathBuf::from(&game.install_dir);
    let files = db::list_patch_files(conn, patch_id)?;

    let mut orig_keys = HashSet::new();
    let mut stmt = conn.prepare("SELECT rel_path FROM original_backups WHERE game_id = ?1")?;
    let rows = stmt.query_map(params![game.id], |row| row.get::<_, String>(0))?;
    for r in rows {
        orig_keys.insert(rel_path_key(&r?));
    }

    let mut out = Vec::with_capacity(files.len());
    for pf in files {
        let key = rel_path_key(&pf.rel_path);
        let target = join_rel_path(&game_dir, &pf.rel_path)?;
        let status = if !patch.enabled {
            "inactive"
        } else if !target.is_file() {
            "missing"
        } else {
            match std::fs::metadata(&target) {
                Ok(meta) if meta.len() as i64 == pf.size_bytes => "deployed",
                Ok(_) => "modified",
                Err(_) => "missing",
            }
        };
        out.push(PatchFileDetail {
            rel_path: pf.rel_path,
            size_bytes: pf.size_bytes,
            has_original_backup: orig_keys.contains(&key),
            status: status.to_string(),
            deployed_abs_path: target.to_string_lossy().into_owned(),
        });
    }
    Ok(out)
}

const EXE_PATCH_TMP_PREFIX: &str = "ModVault_Patch_";
const RUNTIME_TMP_PREFIXES: &[&str] = &[
    EXE_PRESNAP_PREFIX,
    EXE_PATCH_TMP_PREFIX,
    "modvault_save_import_",
    "modvault_bundle_exp_",
    "modvault_sync_",
];

fn is_managed_temp_name(fname: &str) -> bool {
    let lower = fname.to_ascii_lowercase();
    RUNTIME_TMP_PREFIXES
        .iter()
        .any(|p| lower.starts_with(&p.to_ascii_lowercase()))
}

fn dir_or_file_size(path: &Path) -> u64 {
    if path.is_file() {
        return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    WalkDir::new(path)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

pub fn compute_temp_cache_bytes(
    repo_root: Option<&Path>,
    active_mirror_dirs: &HashSet<PathBuf>,
) -> u64 {
    let mut total = 0u64;
    if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
        for entry in rd.flatten() {
            let p = entry.path();
            if active_mirror_dirs.contains(&p) {
                continue;
            }
            if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                if is_managed_temp_name(fname) {
                    total = total.saturating_add(dir_or_file_size(&p));
                }
            }
        }
    }
    if let Some(root) = repo_root {
        let presnap_dir = root.join(EXE_PRESNAP_SUBDIR);
        if let Ok(rd) = std::fs::read_dir(&presnap_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if active_mirror_dirs.contains(&p) {
                    continue;
                }
                if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                    if is_managed_temp_name(fname) {
                        total = total.saturating_add(dir_or_file_size(&p));
                    }
                }
            }
        }
        let txn_dir = root.join("_txn");
        if txn_dir.is_dir() {
            total = total.saturating_add(dir_or_file_size(&txn_dir));
        }
    }
    total
}

pub fn cleanup_temp_cache_in(
    tmp_root: &Path,
    min_age_secs: u64,
) -> Result<crate::models::TempCacheCleanupResult, AppError> {
    cleanup_temp_cache_in_excluding(tmp_root, min_age_secs, &HashSet::new())
}

fn cleanup_temp_cache_in_excluding(
    tmp_root: &Path,
    min_age_secs: u64,
    exclude_canon: &HashSet<PathBuf>,
) -> Result<crate::models::TempCacheCleanupResult, AppError> {
    let canon_tmp = tmp_root.canonicalize().unwrap_or_else(|_| tmp_root.to_path_buf());
    let Ok(rd) = std::fs::read_dir(tmp_root) else {
        return Ok(crate::models::TempCacheCleanupResult {
            removed_entries: 0,
            freed_bytes: 0,
        });
    };
    let now = std::time::SystemTime::now();
    let min_age = std::time::Duration::from_secs(min_age_secs);
    let mut removed_entries = 0usize;
    let mut freed_bytes = 0u64;

    for entry in rd.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_managed_temp_name(fname) {
            continue;
        }
        let Ok(canon_path) = path.canonicalize() else {
            continue;
        };
        if !canon_path.starts_with(&canon_tmp) || exclude_canon.contains(&canon_path) {
            continue;
        }
        if min_age_secs > 0 {
            let is_fresh = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .map(|age| age < min_age)
                .unwrap_or(false);
            if is_fresh {
                continue;
            }
        }
        let sz = dir_or_file_size(&canon_path);
        let removed = if canon_path.is_dir() {
            remove_dir_all_force(&canon_path).is_ok()
        } else if canon_path.is_file() {
            remove_file_force(&canon_path).is_ok()
        } else {
            false
        };
        if removed {
            removed_entries += 1;
            freed_bytes = freed_bytes.saturating_add(sz);
        }
    }

    Ok(crate::models::TempCacheCleanupResult {
        removed_entries,
        freed_bytes,
    })
}

pub fn cleanup_temp_cache(
    repo_root: Option<&Path>,
) -> Result<crate::models::TempCacheCleanupResult, AppError> {
    let mut res = cleanup_temp_cache_in(&std::env::temp_dir(), 60)?;
    if let Some(root) = repo_root {
        let presnap = cleanup_temp_cache_in(&root.join(EXE_PRESNAP_SUBDIR), 60)?;
        res.removed_entries = res.removed_entries.saturating_add(presnap.removed_entries);
        res.freed_bytes = res.freed_bytes.saturating_add(presnap.freed_bytes);
    }
    Ok(res)
}

#[allow(clippy::too_many_arguments)]
pub fn cleanup_storage_full(
    conn: &Connection,
    app_data_dir: &Path,
    repo_root: &Path,
    save_root: &Path,
    active_mirror_dirs: &[PathBuf],
    include_safety_backups: bool,
) -> Result<crate::models::TempCacheCleanupResult, AppError> {
    let exclude_canon: HashSet<PathBuf> = active_mirror_dirs
        .iter()
        .filter_map(|p| p.canonicalize().ok())
        .collect();

    let mut res = cleanup_temp_cache_in_excluding(&std::env::temp_dir(), 60, &exclude_canon)?;
    let presnap = cleanup_temp_cache_in_excluding(
        &repo_root.join(EXE_PRESNAP_SUBDIR),
        0,
        &exclude_canon,
    )?;
    res.removed_entries = res.removed_entries.saturating_add(presnap.removed_entries);
    res.freed_bytes = res.freed_bytes.saturating_add(presnap.freed_bytes);

    // 1. Clean repo/_txn leftovers
    let txn_dir = repo_root.join("_txn");
    if txn_dir.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&txn_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let sz = dir_or_file_size(&p);
                let ok = if p.is_dir() {
                    remove_dir_all_force(&p).is_ok()
                } else {
                    remove_file_force(&p).is_ok()
                };
                if ok {
                    res.removed_entries += 1;
                    res.freed_bytes = res.freed_bytes.saturating_add(sz);
                }
            }
        }
    }

    // 2. Clean orphaned original backup files that have no DB row
    let mut tracked_originals: HashSet<String> = HashSet::new();
    {
        let mut stmt = conn.prepare("SELECT backup_file_path FROM original_backups")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for r in rows {
            let p = db::resolve_stored_path(repo_root, &r?);
            let canon = p.canonicalize().unwrap_or(p);
            tracked_originals.insert(canon.to_string_lossy().to_lowercase());
        }
    }
    let originals_root = repo_root.join("originals");
    if originals_root.is_dir() {
        for entry in WalkDir::new(&originals_root)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let canon = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            let key = canon.to_string_lossy().to_lowercase();
            if !tracked_originals.contains(&key) {
                let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if remove_file_force(p).is_ok() {
                    res.removed_entries += 1;
                    res.freed_bytes = res.freed_bytes.saturating_add(sz);
                }
            }
        }
        for entry in WalkDir::new(&originals_root)
            .min_depth(1)
            .contents_first(true)
            .into_iter()
            .filter_map(Result::ok)
        {
            if entry.file_type().is_dir() {
                let _ = std::fs::remove_dir(entry.path());
            }
        }
    }

    // 3. Clean empty subdirectories under repo/patches
    let patches_root = repo_root.join("patches");
    if patches_root.is_dir() {
        for entry in WalkDir::new(&patches_root)
            .min_depth(1)
            .contents_first(true)
            .into_iter()
            .filter_map(Result::ok)
        {
            if entry.file_type().is_dir() {
                let _ = std::fs::remove_dir(entry.path());
            }
        }
    }

    // 4. Clean orphaned cover files for games no longer in DB
    let covers_dir = app_data_dir.join("covers");
    if covers_dir.is_dir() {
        let mut live_game_ids: HashSet<String> = HashSet::new();
        if let Ok(mut stmt) = conn.prepare("SELECT id FROM games") {
            if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
                for r in rows.flatten() {
                    live_game_ids.insert(r);
                }
            }
        }
        if let Ok(rd) = std::fs::read_dir(&covers_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().into_owned();
                let owned = fname
                    .split_once('_')
                    .map(|(gid, _)| live_game_ids.contains(gid))
                    .unwrap_or(false);
                if !owned {
                    let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if remove_file_force(&p).is_ok() {
                        res.removed_entries += 1;
                        res.freed_bytes = res.freed_bytes.saturating_add(sz);
                    }
                }
            }
        }
    }

    // 5. Optional: clean _pre_restore/*.zip safety backups
    if include_safety_backups {
        let custom_saves_dir = save_root.join("custom");
        if custom_saves_dir.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&custom_saves_dir) {
                for game_entry in rd.flatten() {
                    let safety_dir = game_entry.path().join("_pre_restore");
                    if !safety_dir.is_dir() {
                        continue;
                    }
                    let sz = dir_or_file_size(&safety_dir);
                    if remove_dir_all_force(&safety_dir).is_ok() && sz > 0 {
                        res.removed_entries += 1;
                        res.freed_bytes = res.freed_bytes.saturating_add(sz);
                    }
                }
            }
        }
    }

    // 6. Compact SQLite database and truncate WAL
    let db_size_before = [
        app_data_dir.join("modvault.db"),
        app_data_dir.join("modvault.db-wal"),
        app_data_dir.join("modvault.db-shm"),
    ]
    .iter()
    .filter(|p| p.is_file())
    .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
    .sum::<u64>();
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA optimize;");
    let db_size_after = [
        app_data_dir.join("modvault.db"),
        app_data_dir.join("modvault.db-wal"),
        app_data_dir.join("modvault.db-shm"),
    ]
    .iter()
    .filter(|p| p.is_file())
    .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
    .sum::<u64>();
    res.freed_bytes = res
        .freed_bytes
        .saturating_add(db_size_before.saturating_sub(db_size_after));

    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let f = File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        for (name, data) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    fn setup_env() -> (tempfile::TempDir, Connection, PathBuf, PathBuf, String) {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let game_dir = tmp.path().join("GameRoot");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(game_dir.join("game.exe"), b"exe").unwrap();
        std::fs::write(game_dir.join("data.xp3"), b"ORIGINAL_DATA").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(
            &conn,
            "TestGame",
            &game_dir.to_string_lossy(),
            vec![],
        )
        .unwrap();
        (tmp, conn, repo_root, game_dir, game.id)
    }

    fn crc32_ieee(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn make_stored_rar4(path: &Path, entries: &[(&str, &[u8])]) {
        let mut out = vec![0x52, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x00];

        let mut main_body = Vec::with_capacity(11);
        main_body.push(0x73);
        main_body.extend_from_slice(&0u16.to_le_bytes());
        main_body.extend_from_slice(&13u16.to_le_bytes());
        main_body.extend_from_slice(&0u16.to_le_bytes());
        main_body.extend_from_slice(&0u32.to_le_bytes());
        let main_crc = (crc32_ieee(&main_body) & 0xFFFF) as u16;
        out.extend_from_slice(&main_crc.to_le_bytes());
        out.extend_from_slice(&main_body);

        for (name, data) in entries {
            let name_bytes = name.as_bytes();
            let head_size = (32 + name_bytes.len()) as u16;
            let data_crc = crc32_ieee(data);
            let mut body = Vec::with_capacity(head_size as usize - 2);
            body.push(0x74);
            body.extend_from_slice(&0x8000u16.to_le_bytes());
            body.extend_from_slice(&head_size.to_le_bytes());
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.push(2);
            body.extend_from_slice(&data_crc.to_le_bytes());
            body.extend_from_slice(&0x5421_0000u32.to_le_bytes());
            body.push(20);
            body.push(0x30);
            body.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            body.extend_from_slice(&0x20u32.to_le_bytes());
            body.extend_from_slice(name_bytes);
            let hdr_crc = (crc32_ieee(&body) & 0xFFFF) as u16;
            out.extend_from_slice(&hdr_crc.to_le_bytes());
            out.extend_from_slice(&body);
            out.extend_from_slice(data);
        }

        let end_body = [0x7Bu8, 0x00, 0x40, 0x07, 0x00];
        let end_crc = (crc32_ieee(&end_body) & 0xFFFF) as u16;
        out.extend_from_slice(&end_crc.to_le_bytes());
        out.extend_from_slice(&end_body);

        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn inspects_and_imports_rar_archive_or_errors_on_corrupt() {
        let (tmp, conn, repo_root, game_dir, game_id) = setup_env();
        let corrupt_rar = tmp.path().join("broken.rar");
        std::fs::write(&corrupt_rar, b"not a valid rar").unwrap();
        let err = inspect_patch_source(&corrupt_rar, None).unwrap_err();
        assert!(matches!(err, AppError::Rar(_)));

        let rar_path = tmp.path().join("ModPack.rar");
        make_stored_rar4(
            &rar_path,
            &[("Wrapper/mods/hello.dll", b"RAR_MOD_BYTES")],
        );
        let inspected = inspect_patch_source(&rar_path, Some(&game_dir)).unwrap();
        assert_eq!(inspected.source_kind, "rar");
        assert!(inspected.suggested_strip_root);
        assert_eq!(inspected.file_count, 1);

        let patch = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game_id.clone(),
                source_path: rar_path.to_string_lossy().into_owned(),
                name: "RarMod".into(),
                version: None,
                notes: None,
                strip_root: true,
                target_subdir: None,
                category: Some("mod".into()),
            },
        )
        .unwrap();
        enable_patch(&conn, &repo_root, &patch.id, false).unwrap();
        assert_eq!(
            std::fs::read(game_dir.join("mods/hello.dll")).unwrap(),
            b"RAR_MOD_BYTES"
        );
    }

    #[test]
    fn rejects_zip_slip_paths() {
        let tmp = tempdir().unwrap();
        let zip_path = tmp.path().join("evil.zip");
        make_zip(&zip_path, &[("../evil.txt", b"bad")]);
        let err = inspect_patch_source(&zip_path, None).unwrap_err();
        assert!(matches!(err, AppError::InvalidInput(_)));
    }

    #[test]
    fn strips_single_wrapper_dir_and_restores_zero_residual_stack() {
        let (tmp, conn, repo_root, game_dir, game_id) = setup_env();

        let zip_a = tmp.path().join("PatchA.zip");
        make_zip(
            &zip_a,
            &[
                ("SenrenPatch/data.xp3", b"PATCH_A_DATA"),
                ("SenrenPatch/sub/adult.xp3", b"ADULT_CONTENT"),
            ],
        );

        let inspect_a = inspect_patch_source(&zip_a, Some(&game_dir)).unwrap();
        assert!(inspect_a.suggested_strip_root);
        assert_eq!(inspect_a.detected_root_folder.as_deref(), Some("SenrenPatch"));

        let patch_a = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game_id.clone(),
                source_path: zip_a.to_string_lossy().into_owned(),
                name: "Patch A".into(),
                version: Some("1.0".into()),
                notes: None,
                strip_root: true,
                target_subdir: None,
                category: None,
            },
        )
        .unwrap();

        let res_a = enable_patch(&conn, &repo_root, &patch_a.id, false).unwrap();
        assert!(res_a.applied);
        assert_eq!(res_a.backed_up_originals, 1);
        assert_eq!(
            std::fs::read(game_dir.join("data.xp3")).unwrap(),
            b"PATCH_A_DATA"
        );
        assert_eq!(
            std::fs::read(game_dir.join("sub/adult.xp3")).unwrap(),
            b"ADULT_CONTENT"
        );

        // Patch B conflicts on DATA.XP3 (case-insensitive test)
        let zip_b = tmp.path().join("PatchB.zip");
        make_zip(&zip_b, &[("DATA.XP3", b"PATCH_B_DATA")]);
        let patch_b = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game_id.clone(),
                source_path: zip_b.to_string_lossy().into_owned(),
                name: "Patch B".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: None,
            },
        )
        .unwrap();

        let blocked = enable_patch(&conn, &repo_root, &patch_b.id, false).unwrap();
        assert!(!blocked.applied);
        assert_eq!(blocked.conflicts.len(), 1);
        assert_eq!(blocked.conflicts[0].conflicting_patch_id, patch_a.id);

        // Force enable B
        let forced = enable_patch(&conn, &repo_root, &patch_b.id, true).unwrap();
        assert!(forced.applied);
        assert_eq!(forced.backed_up_originals, 0); // Must NOT overwrite pristine original backup
        assert_eq!(
            std::fs::read(game_dir.join("data.xp3")).unwrap(),
            b"PATCH_B_DATA"
        );

        // Disable B -> must restore Patch A's file
        let dis_b = disable_patch(&conn, &repo_root, &patch_b.id).unwrap();
        assert_eq!(dis_b.restored_from_lower_patch, 1);
        assert_eq!(
            std::fs::read(game_dir.join("data.xp3")).unwrap(),
            b"PATCH_A_DATA"
        );

        // Integrity check detects external Steam overwrite, redeploy fixes it
        std::fs::write(game_dir.join("data.xp3"), b"STEAM_VERIFY_CLOBBER").unwrap();
        let report = verify_game_patches(&conn, &game_id).unwrap();
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].status, "modified");
        let fixed = redeploy_game_patches(&conn, &repo_root, &game_id).unwrap();
        assert_eq!(fixed, 1);
        assert_eq!(
            std::fs::read(game_dir.join("data.xp3")).unwrap(),
            b"PATCH_A_DATA"
        );

        // Disable A -> must restore pristine original data.xp3, delete sub/adult.xp3 & empty sub/
        let dis_a = disable_patch(&conn, &repo_root, &patch_a.id).unwrap();
        assert_eq!(dis_a.restored_originals, 1);
        assert_eq!(dis_a.removed_files, 1);
        assert_eq!(
            std::fs::read(game_dir.join("data.xp3")).unwrap(),
            b"ORIGINAL_DATA"
        );
        assert!(!game_dir.join("sub/adult.xp3").exists());
        assert!(!game_dir.join("sub").exists());
    }

    #[test]
    fn auto_aligns_nested_exe_subdir_and_unreal_paks_with_zero_residual() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let elden_root = tmp.path().join("EldenRoot");
        let elden_game = elden_root.join("Game");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&elden_game).unwrap();
        std::fs::write(elden_game.join("eldenring.exe"), b"MAIN_EXE_BYTES").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let elden = db::insert_manual_game(
            &conn,
            "ELDEN RING",
            &elden_root.to_string_lossy(),
            vec![],
        )
        .unwrap();

        // 1. Proxy DLL mod loader without Game/ wrapper -> auto-aligns to "Game"
        let loader_zip = tmp.path().join("EldenModLoader.zip");
        make_zip(
            &loader_zip,
            &[
                ("dinput8.dll", b"LOADER_DLL"),
                ("mod_loader_config.ini", b"[config]"),
            ],
        );
        let inspect_loader = inspect_patch_source(&loader_zip, Some(&elden_root)).unwrap();
        assert!(!inspect_loader.suggested_strip_root);
        assert_eq!(inspect_loader.suggested_target_subdir, "Game");

        let p_loader = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: elden.id.clone(),
                source_path: loader_zip.to_string_lossy().into_owned(),
                name: "EldenModLoader".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: Some(inspect_loader.suggested_target_subdir.clone()),
                category: None,
            },
        )
        .unwrap();
        let en_loader = enable_patch(&conn, &repo_root, &p_loader.id, false).unwrap();
        assert!(en_loader.applied);
        assert_eq!(std::fs::read(elden_game.join("dinput8.dll")).unwrap(), b"LOADER_DLL");

        // 2. Mod packaged with multi-level junk + structural `mods/` -> unwraps wrapper, keeps `mods/`, aligns to "Game"
        let pause_zip = tmp.path().join("PauseMod.zip");
        make_zip(
            &pause_zip,
            &[
                ("Pause_v1/Release/mods/PauseTheGame.dll", b"PAUSE_DLL"),
                ("Pause_v1/Release/mods/Pause/config.ini", b"key=P"),
            ],
        );
        let inspect_pause = inspect_patch_source(&pause_zip, Some(&elden_root)).unwrap();
        assert!(inspect_pause.suggested_strip_root);
        assert_eq!(inspect_pause.detected_root_folder.as_deref(), Some("Pause_v1/Release"));
        assert_eq!(inspect_pause.suggested_target_subdir, "Game");

        let p_pause = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: elden.id.clone(),
                source_path: pause_zip.to_string_lossy().into_owned(),
                name: "PauseTheGame".into(),
                version: None,
                notes: None,
                strip_root: true,
                target_subdir: Some("Game".into()),
                category: None,
            },
        )
        .unwrap();
        let en_pause = enable_patch(&conn, &repo_root, &p_pause.id, false).unwrap();
        assert!(en_pause.applied);
        assert_eq!(
            std::fs::read(elden_game.join("mods/PauseTheGame.dll")).unwrap(),
            b"PAUSE_DLL"
        );

        // Disable pause -> removes nested mods/PauseTheGame.dll cleanly
        let dis_pause = disable_patch(&conn, &repo_root, &p_pause.id).unwrap();
        assert_eq!(dis_pause.removed_files, 2);
        assert!(!elden_game.join("mods/PauseTheGame.dll").exists());

        // 3. Unreal Engine .pak auto-aligns to Demo/Content/Paks/~mods
        let ue_root = tmp.path().join("UnrealGame");
        std::fs::create_dir_all(ue_root.join("Demo/Content/Paks")).unwrap();
        let pak_zip = tmp.path().join("SkinMod.zip");
        make_zip(&pak_zip, &[("MySkin_P.pak", b"PAK_DATA")]);
        let inspect_pak = inspect_patch_source(&pak_zip, Some(&ue_root)).unwrap();
        assert_eq!(inspect_pak.suggested_target_subdir, "Demo/Content/Paks/~mods");

        // 4. Category inference, file inspector & pin persistence
        assert_eq!(inspect_loader.suggested_category, "mod");
        assert_eq!(inspect_pause.suggested_category, "mod");
        assert_eq!(p_loader.category, "mod");

        let xp3_zip = tmp.path().join("ChsPatch.zip");
        make_zip(&xp3_zip, &[("adult.xp3", b"PATCH_XP3")]);
        let inspect_xp3 = inspect_patch_source(&xp3_zip, Some(&elden_root)).unwrap();
        assert_eq!(inspect_xp3.suggested_category, "patch");

        let switched = db::update_patch_category(&conn, &p_loader.id, "patch").unwrap();
        assert_eq!(switched.category, "patch");

        let details = list_patch_files(&conn, &p_loader.id).unwrap();
        assert_eq!(details.len(), 2);
        assert!(details.iter().all(|d| d.status == "deployed"));

        let hidden_game = db::toggle_game_hidden(&conn, &elden.id, true).unwrap();
        assert!(hidden_game.hidden);

        let unhidden_game = db::toggle_game_hidden(&conn, &elden.id, false).unwrap();
        assert!(!unhidden_game.hidden);

        // 5. NexusMods & versioned archive name/version cleaner + metadata editing
        assert_eq!(
            clean_archive_name_and_version("PauseTheGame-43-9-0-1676839161"),
            ("PauseTheGame".into(), "9.0".into())
        );
        assert_eq!(
            clean_archive_name_and_version("EldenModLoader-117-1-0-2-1648123456"),
            ("EldenModLoader".into(), "1.0.2".into())
        );
        assert_eq!(
            clean_archive_name_and_version("ModEngine-2.1.0.0-win64"),
            ("ModEngine".into(), "2.1.0.0".into())
        );
        assert_eq!(
            clean_archive_name_and_version("官方完整内容补丁"),
            ("官方完整内容补丁".into(), String::new())
        );
        assert_eq!(
            clean_archive_name_and_version("12345"),
            ("12345".into(), String::new())
        );

        let edited = db::update_patch_metadata(
            &conn,
            &p_pause.id,
            "暂停游戏",
            "9.0",
            "暂停快捷键 P",
        )
        .unwrap();
        assert_eq!(edited.name, "暂停游戏");
        assert_eq!(edited.version, "9.0");
        assert_eq!(edited.notes, "暂停快捷键 P");

        // 6. Option B workspace toggle, custom group, and custom cover persistence
        let grouped = db::set_game_group(&conn, &elden.id, "魂系").unwrap();
        assert_eq!(grouped.group_name, "魂系");

        let removed = db::set_game_workspace(&conn, &elden.id, false).unwrap();
        assert!(!removed.in_workspace);

        let readded = db::set_game_workspace(&conn, &elden.id, true).unwrap();
        assert!(readded.in_workspace);

        let covers_dir = tmp.path().join("covers");
        let custom_img = tmp.path().join("custom_cover.png");
        std::fs::write(&custom_img, b"PNG_DATA").unwrap();
        let with_cover = db::update_game_cover(
            &conn,
            &covers_dir,
            &elden.id,
            Some(&custom_img.to_string_lossy()),
        )
        .unwrap();
        let saved_cover = with_cover.cover_path.clone().unwrap();
        assert!(Path::new(&saved_cover).is_file());
        assert_eq!(std::fs::read(&saved_cover).unwrap(), b"PNG_DATA");

        let cleared_cover = db::update_game_cover(&conn, &covers_dir, &elden.id, None).unwrap();
        assert!(cleared_cover.cover_path.is_none());
        assert!(!Path::new(&saved_cover).exists());
    }

    #[test]
    fn smart_hardlink_isolates_configs_and_preserves_repo_on_override() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let game_dir = tmp.path().join("game");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(&conn, "LinkTest", &game_dir.to_string_lossy(), vec![]).unwrap();

        let pak_a = vec![0xAAu8; 1_100_000];
        let pak_b = vec![0xBBu8; 1_100_000];
        let zip_a = tmp.path().join("mod_a.zip");
        make_zip(
            &zip_a,
            &[
                ("data.pak", &pak_a),
                ("config.ini", b"setting=from_repo"),
            ],
        );
        let zip_b = tmp.path().join("mod_b.zip");
        make_zip(&zip_b, &[("data.pak", &pak_b)]);

        let patch_a = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game.id.clone(),
                source_path: zip_a.to_string_lossy().into_owned(),
                name: "Mod A".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("mod".into()),
            },
        )
        .unwrap();
        let patch_b = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game.id.clone(),
                source_path: zip_b.to_string_lossy().into_owned(),
                name: "Mod B".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("mod".into()),
            },
        )
        .unwrap();

        enable_patch(&conn, &repo_root, &patch_a.id, false).unwrap();

        std::fs::write(game_dir.join("config.ini"), b"setting=modified_by_game").unwrap();
        assert_eq!(
            std::fs::read(Path::new(&patch_a.storage_dir).join("config.ini")).unwrap(),
            b"setting=from_repo"
        );

        enable_patch(&conn, &repo_root, &patch_b.id, true).unwrap();
        assert_eq!(std::fs::read(game_dir.join("data.pak")).unwrap(), pak_b);
        assert_eq!(
            std::fs::read(Path::new(&patch_a.storage_dir).join("data.pak")).unwrap(),
            pak_a
        );

        disable_patch(&conn, &repo_root, &patch_b.id).unwrap();
        assert_eq!(std::fs::read(game_dir.join("data.pak")).unwrap(), pak_a);
        disable_patch(&conn, &repo_root, &patch_a.id).unwrap();
        assert!(!game_dir.join("data.pak").exists());
        assert!(!game_dir.join("config.ini").exists());
    }

    #[test]
    fn relocate_patch_moves_enabled_mod_cleanly_with_zero_residual() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let conn = db::init_db(&db_path).unwrap();
        let game_dir = tmp.path().join("GameRoot");
        let repo_root = tmp.path().join("repo");
        std::fs::create_dir_all(game_dir.join("BepInEx").join("plugins")).unwrap();

        let game =
            db::insert_manual_game(&conn, "BepInExGame", &game_dir.to_string_lossy(), vec![])
                .unwrap();

        let src_dir = tmp.path().join("mod_src");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("MyMod.dll"), b"DLL_PAYLOAD").unwrap();

        // Initially imported to root by mistake and enabled
        let patch = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game.id.clone(),
                source_path: src_dir.to_string_lossy().into_owned(),
                name: "MyMod".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("mod".into()),
            },
        )
        .unwrap();
        enable_patch(&conn, &repo_root, &patch.id, false).unwrap();
        assert!(game_dir.join("MyMod.dll").is_file());

        // Relocate in-place to BepInEx/plugins
        let res1 = relocate_patch(&conn, &repo_root, &patch.id, "BepInEx/plugins").unwrap();
        assert!(res1.reenabled);
        assert!(res1.conflicts.is_empty());
        assert_eq!(res1.deployed_files, 1);
        assert!(!game_dir.join("MyMod.dll").exists());
        assert_eq!(
            std::fs::read(game_dir.join("BepInEx").join("plugins").join("MyMod.dll")).unwrap(),
            b"DLL_PAYLOAD"
        );
        let integrity = verify_game_patches(&conn, &game.id).unwrap();
        assert_eq!(integrity.checked_files, 1);
        assert!(integrity.issues.is_empty());

        // Relocate back to root -> removes from BepInEx/plugins and deploys at root
        let res2 = relocate_patch(&conn, &repo_root, &patch.id, "").unwrap();
        assert!(res2.reenabled);
        assert_eq!(res2.deployed_files, 1);
        assert!(!game_dir.join("BepInEx").join("plugins").join("MyMod.dll").exists());
        assert!(game_dir.join("MyMod.dll").is_file());
    }

    #[test]
    fn exe_direct_capture_diffs_backs_up_originals_strips_junk_and_disables_cleanly() {
        let (tmp, conn, repo_root, game_dir, game_id) = setup_env();
        // Prepare existing unmodified file & a file that will be rewritten with identical bytes
        std::fs::create_dir_all(game_dir.join("www/data")).unwrap();
        std::fs::write(game_dir.join("www/data/Unchanged.json"), b"KEEP_ME").unwrap();
        std::fs::write(game_dir.join("www/data/RewrittenSame.json"), b"IDENTICAL").unwrap();
        let fake_exe = tmp.path().join("Natsu no Sagashimono CN Patch_v1.02.exe");
        std::fs::write(&fake_exe, b"MZ").unwrap();

        let (ctx, session) = prepare_exe_capture(&game_id, &game_dir, &fake_exe).unwrap();
        assert!(session.mirrored_originals);
        assert_eq!(session.suggested_name, "Natsu no Sagashimono CN Patch");
        assert_eq!(session.suggested_version, "1.02");
        let mirror_path = ctx.mirror_dir.clone().unwrap();
        assert!(mirror_path.is_dir());

        // Simulate Setup Factory installing directly into game_dir:
        // 1) modifies data.xp3, 2) rewrites RewrittenSame.json with identical bytes & changed size? no, touch mtime via write + wait/older mtime,
        // 3) adds Cosplay DLC/img01.jpg, 4) drops uninstall.exe & Uninstall/
        std::fs::write(game_dir.join("data.xp3"), b"CN_PATCHED_DATA").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(game_dir.join("www/data/RewrittenSame.json"), b"IDENTICAL").unwrap();
        std::fs::create_dir_all(game_dir.join("Cosplay DLC")).unwrap();
        std::fs::write(game_dir.join("Cosplay DLC/img01.jpg"), b"DLC_JPG").unwrap();
        std::fs::write(game_dir.join("uninstall.exe"), b"UNINS").unwrap();
        std::fs::write(game_dir.join("lua5.1.dll"), b"LUA").unwrap();
        std::fs::create_dir_all(game_dir.join("Uninstall")).unwrap();
        std::fs::write(game_dir.join("Uninstall/uninstall.xml"), b"<xml/>").unwrap();
        std::fs::write(game_dir.join("Uninstall/IRIMG1.JPG"), b"JPG").unwrap();

        let status = scan_exe_capture(&ctx).unwrap();
        assert_eq!(status.added_files, 1);
        assert!(status.modified_files >= 1);

        let res = finalize_exe_capture(
            &conn,
            &repo_root,
            &ctx,
            "汉化补丁",
            "1.02",
            "",
            "patch",
        )
        .unwrap();
        assert!(res.patch.enabled);
        assert_eq!(res.added_files, 1);
        assert_eq!(res.modified_files, 1); // Identical-hash RewrittenSame.json skipped!
        assert_eq!(res.backed_up_originals, 1);
        assert_eq!(res.cleaned_junk_entries, 3);
        assert!(!game_dir.join("uninstall.exe").exists());
        assert!(!game_dir.join("lua5.1.dll").exists());
        assert!(!game_dir.join("Uninstall").exists());
        assert!(!mirror_path.exists());

        // Disabling restores ORIGINAL_DATA and deletes added Cosplay DLC cleanly
        let dis = disable_patch(&conn, &repo_root, &res.patch.id).unwrap();
        assert_eq!(dis.restored_originals, 1);
        assert_eq!(dis.removed_files, 1);
        assert_eq!(std::fs::read(game_dir.join("data.xp3")).unwrap(), b"ORIGINAL_DATA");
        assert!(!game_dir.join("Cosplay DLC").exists());
        assert_eq!(
            std::fs::read(game_dir.join("www/data/Unchanged.json")).unwrap(),
            b"KEEP_ME"
        );

        // Re-enabling redeploys both modified and added files
        let en = enable_patch(&conn, &repo_root, &res.patch.id, false).unwrap();
        assert!(en.applied);
        assert_eq!(std::fs::read(game_dir.join("data.xp3")).unwrap(), b"CN_PATCHED_DATA");
        assert_eq!(
            std::fs::read(game_dir.join("Cosplay DLC/img01.jpg")).unwrap(),
            b"DLC_JPG"
        );
    }

    #[test]
    fn parallel_exe_capture_and_toggle_preserve_integrity_and_emit_progress() {
        use std::sync::Mutex;

        let (tmp, conn, repo_root, game_dir, game_id) = setup_env();
        for i in 0..200usize {
            let rel = format!("www/sub_{}/file_{i:04}.dat", i % 5);
            let p = game_dir.join(&rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("ORIG_{i:04}").as_bytes()).unwrap();
        }
        let fake_exe = tmp.path().join("MassivePack_v2.0.exe");
        std::fs::write(&fake_exe, b"MZ").unwrap();

        let prep_stages: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let (ctx, session) = prepare_exe_capture_with_progress(
            &game_id,
            &game_dir,
            &fake_exe,
            |stage, _label, _done, _total| {
                prep_stages.lock().unwrap().push(stage.to_string());
            },
        )
        .unwrap();
        assert!(session.mirrored_originals);
        let mirror_path = ctx.mirror_dir.clone().unwrap();
        assert!(prep_stages.lock().unwrap().iter().any(|s| s == "mirror"));

        // Modify 100 files, rewrite 50 files identically after mtime delta, add 30 files + junk
        std::thread::sleep(std::time::Duration::from_millis(25));
        for i in 0..100usize {
            let p = game_dir.join(format!("www/sub_{}/file_{i:04}.dat", i % 5));
            std::fs::write(&p, format!("PATCHED_LONG_{i:04}").as_bytes()).unwrap();
        }
        for i in 100..150usize {
            let p = game_dir.join(format!("www/sub_{}/file_{i:04}.dat", i % 5));
            std::fs::write(&p, format!("ORIG_{i:04}").as_bytes()).unwrap();
        }
        for j in 0..30usize {
            let p = game_dir.join(format!("added/sub_{}/extra_{j:02}.dat", j % 3));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("EXTRA_{j:02}").as_bytes()).unwrap();
        }
        std::fs::write(game_dir.join("uninstall.exe"), b"UNINS").unwrap();

        let fin_stages: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let res = finalize_exe_capture_with_progress(
            &conn,
            &repo_root,
            &ctx,
            "汉化合集",
            "2.0",
            "",
            "patch",
            false,
            |stage, _label, _done, _total| {
                fin_stages.lock().unwrap().push(stage.to_string());
            },
        )
        .unwrap();

        assert_eq!(res.added_files, 30);
        assert_eq!(res.modified_files, 100);
        assert_eq!(res.backed_up_originals, 100);
        assert!(!game_dir.join("uninstall.exe").exists());
        assert!(!mirror_path.exists());
        {
            let stages = fin_stages.lock().unwrap();
            assert!(stages.iter().any(|s| s == "hash"));
            assert!(stages.iter().any(|s| s == "copy_repo"));
            assert!(stages.iter().any(|s| s == "backup_originals"));
        }

        let dis_stages: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let dis = disable_patch_with_progress(
            &conn,
            &repo_root,
            &res.patch.id,
            |stage, _label, _done, _total| {
                dis_stages.lock().unwrap().push(stage.to_string());
            },
        )
        .unwrap();
        assert_eq!(dis.restored_originals, 100);
        assert_eq!(dis.removed_files, 30);
        assert!(dis_stages.lock().unwrap().iter().any(|s| s == "restore"));
        assert!(!game_dir.join("added").exists());
        for i in 0..200usize {
            let p = game_dir.join(format!("www/sub_{}/file_{i:04}.dat", i % 5));
            assert_eq!(
                std::fs::read(&p).unwrap(),
                format!("ORIG_{i:04}").as_bytes()
            );
        }

        let en_stages: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let en = enable_patch_with_progress(
            &conn,
            &repo_root,
            &res.patch.id,
            false,
            false,
            |stage, _label, _done, _total| {
                en_stages.lock().unwrap().push(stage.to_string());
            },
        )
        .unwrap();
        assert!(en.applied);
        assert_eq!(en.deployed_files, 130);
        assert!(en_stages.lock().unwrap().iter().any(|s| s == "deploy"));
        for i in 0..100usize {
            let p = game_dir.join(format!("www/sub_{}/file_{i:04}.dat", i % 5));
            assert_eq!(
                std::fs::read(&p).unwrap(),
                format!("PATCHED_LONG_{i:04}").as_bytes()
            );
        }
        for j in 0..30usize {
            let p = game_dir.join(format!("added/sub_{}/extra_{j:02}.dat", j % 3));
            assert_eq!(
                std::fs::read(&p).unwrap(),
                format!("EXTRA_{j:02}").as_bytes()
            );
        }

        let report = verify_game_patches(&conn, &game_id).unwrap();
        assert_eq!(report.checked_files, 130);
        assert!(report.issues.is_empty());
    }

    #[test]
    fn fast_list_patch_files_parallel_verify_redeploy_and_temp_cleanup_work() {
        use std::sync::Mutex;

        let (tmp, conn, repo_root, game_dir, game_id) = setup_env();
        let src_dir = tmp.path().join("patch_src");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("data.xp3"), b"PATCH_BYTES_1").unwrap();
        std::fs::write(src_dir.join("extra.dll"), b"EXTRA_DLL_1").unwrap();

        let patch = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game_id.clone(),
                source_path: src_dir.to_string_lossy().into_owned(),
                name: "FastDetailTest".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("patch".into()),
            },
        )
        .unwrap();

        // Inactive before enabling
        let inactive_list = list_patch_files(&conn, &patch.id).unwrap();
        assert_eq!(inactive_list.len(), 2);
        assert!(inactive_list.iter().all(|f| f.status == "inactive"));

        enable_patch(&conn, &repo_root, &patch.id, false).unwrap();
        let deployed_list = list_patch_files(&conn, &patch.id).unwrap();
        assert!(deployed_list.iter().all(|f| f.status == "deployed"));

        // Mutate size of data.xp3 and delete extra.dll
        std::fs::write(game_dir.join("data.xp3"), b"CORRUPTED_DIFFERENT_SIZE").unwrap();
        std::fs::remove_file(game_dir.join("extra.dll")).unwrap();

        let degraded_list = list_patch_files(&conn, &patch.id).unwrap();
        let data_item = degraded_list.iter().find(|f| f.rel_path == "data.xp3").unwrap();
        let extra_item = degraded_list.iter().find(|f| f.rel_path == "extra.dll").unwrap();
        assert_eq!(data_item.status, "modified");
        assert_eq!(extra_item.status, "missing");

        let verify_stages: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let report = verify_game_patches_with_progress(&conn, &game_id, |stage, _, _, _| {
            verify_stages.lock().unwrap().push(stage.to_string());
        })
        .unwrap();
        assert_eq!(report.checked_files, 2);
        assert_eq!(report.issues.len(), 2);
        assert!(verify_stages.lock().unwrap().iter().any(|s| s == "verify"));

        let redeploy_stages: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let fixed = redeploy_game_patches_with_progress(
            &conn,
            &repo_root,
            &game_id,
            |stage, _, _, _| {
                redeploy_stages.lock().unwrap().push(stage.to_string());
            },
        )
        .unwrap();
        assert_eq!(fixed, 2);
        assert!(redeploy_stages.lock().unwrap().iter().any(|s| s == "redeploy"));
        assert_eq!(std::fs::read(game_dir.join("data.xp3")).unwrap(), b"PATCH_BYTES_1");
        assert_eq!(std::fs::read(game_dir.join("extra.dll")).unwrap(), b"EXTRA_DLL_1");

        // Temp cache cleanup removes ModVault prefix dirs without touching unrelated folders
        let fake_tmp = tmp.path().join("fake_tmp");
        let stale_snap = fake_tmp.join("ModVault_PreSnap_abc123");
        let stale_patch = fake_tmp.join("ModVault_Patch_def456");
        let unrelated = fake_tmp.join("OtherApp_Keep");
        std::fs::create_dir_all(&stale_snap).unwrap();
        std::fs::create_dir_all(&stale_patch).unwrap();
        std::fs::create_dir_all(&unrelated).unwrap();
        std::fs::write(stale_snap.join("a.bin"), vec![1u8; 64]).unwrap();
        std::fs::write(stale_patch.join("b.bin"), vec![2u8; 32]).unwrap();
        std::fs::write(unrelated.join("keep.txt"), b"keep").unwrap();

        let cleaned = cleanup_temp_cache_in(&fake_tmp, 0).unwrap();
        assert_eq!(cleaned.removed_entries, 2);
        assert_eq!(cleaned.freed_bytes, 96);
        assert!(!stale_snap.exists());
        assert!(!stale_patch.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn prepare_exe_capture_supports_same_volume_repo_mirror_and_cancellation() {
        use std::sync::atomic::AtomicBool;

        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let game_dir = tmp.path().join("WinterGame");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game =
            db::insert_manual_game(&conn, "WinterGame", &game_dir.to_string_lossy(), vec![])
                .unwrap();

        std::fs::write(game_dir.join("data.bin"), b"ORIGINAL_BYTES").unwrap();
        let fake_exe = tmp.path().join("patch.exe");
        std::fs::write(&fake_exe, b"MZ").unwrap();

        // 1. Pre-cancelled prepare aborts cleanly and leaves no ModVault_PreSnap_* residue
        let cancelled_flag = AtomicBool::new(true);
        let cancel_res = prepare_exe_capture_with_options(
            &game.id,
            &game_dir,
            &fake_exe,
            Some(&repo_root),
            Some(&cancelled_flag),
            |_, _, _, _| {},
        );
        assert!(cancel_res.is_err());
        let presnap_dir = repo_root.join(EXE_PRESNAP_SUBDIR);
        let leftover_presnaps: Vec<_> = if presnap_dir.is_dir() {
            std::fs::read_dir(&presnap_dir)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(EXE_PRESNAP_PREFIX)
                })
                .collect()
        } else {
            Vec::new()
        };
        assert!(leftover_presnaps.is_empty());

        // 2. Active prepare places mirror in repo_root/.tmp_presnap and finalization moves originals cleanly
        let active_flag = AtomicBool::new(false);
        let (ctx, session) = prepare_exe_capture_with_options(
            &game.id,
            &game_dir,
            &fake_exe,
            Some(&repo_root),
            Some(&active_flag),
            |_, _, _, _| {},
        )
        .unwrap();
        assert!(session.mirrored_originals);
        let mirror_dir = ctx.mirror_dir.clone().unwrap();
        assert!(mirror_dir.starts_with(&presnap_dir));

        std::fs::write(game_dir.join("data.bin"), b"PATCHED_BYTES_LONGER").unwrap();
        let finalized = finalize_exe_capture_with_progress(
            &conn,
            &repo_root,
            &ctx,
            "CN Patch",
            "1.04",
            "",
            "patch",
            false,
            |_, _, _, _| {},
        )
        .unwrap();
        assert_eq!(finalized.modified_files, 1);
        assert_eq!(finalized.backed_up_originals, 1);
        assert!(!mirror_dir.exists());

        let orig_backup = repo_root
            .join("originals")
            .join(&game.id)
            .join("data.bin");
        assert_eq!(std::fs::read(orig_backup).unwrap(), b"ORIGINAL_BYTES");

        // 3. cleanup_temp_cache_in cleans stale .tmp_presnap mirrors
        let stale_in_repo = presnap_dir.join("ModVault_PreSnap_stale99");
        std::fs::create_dir_all(&stale_in_repo).unwrap();
        std::fs::write(stale_in_repo.join("leftover.dat"), vec![7u8; 40]).unwrap();
        let cleaned = cleanup_temp_cache_in(&presnap_dir, 0).unwrap();
        assert_eq!(cleaned.removed_entries, 1);
        assert_eq!(cleaned.freed_bytes, 40);
        assert!(!stale_in_repo.exists());
    }

    #[test]
    fn exe_capture_without_mirror_never_deletes_preexisting_vanilla_files_on_disable() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let game_dir = tmp.path().join("HugeGame");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(game_dir.join("game.exe"), b"exe").unwrap();
        std::fs::write(game_dir.join("vanilla_script.bin"), b"VANILLA_SCRIPT").unwrap();
        let fake_exe = tmp.path().join("installer.exe");
        std::fs::write(&fake_exe, b"MZ").unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game = db::insert_manual_game(&conn, "HugeGame", &game_dir.to_string_lossy(), vec![]).unwrap();
        let (mut ctx, _) = prepare_exe_capture_with_options(
            &game.id,
            &game_dir,
            &fake_exe,
            Some(&repo_root),
            None,
            |_, _, _, _| {},
        )
        .unwrap();
        // Simulate skipping mirror as done for >3 GiB games
        if let Some(m) = ctx.mirror_dir.take() {
            let _ = std::fs::remove_dir_all(m);
        }

        // Installer modifies an existing vanilla file AND adds a new DLC file
        std::fs::write(game_dir.join("vanilla_script.bin"), b"PATCHED_VANILLA_SCRIPT").unwrap();
        std::fs::write(game_dir.join("new_dlc.pak"), b"NEW_DLC").unwrap();

        let fin = finalize_exe_capture_with_progress(
            &conn,
            &repo_root,
            &ctx,
            "Large Game Patch",
            "1.0",
            "",
            "patch",
            false,
            |_, _, _, _| {},
        )
        .unwrap();
        assert_eq!(fin.added_files, 1);
        assert_eq!(fin.modified_files, 1);
        assert_eq!(fin.backed_up_originals, 0);

        let dis = disable_patch(&conn, &repo_root, &fin.patch.id).unwrap();
        // Newly added file is cleanly removed, while pre-existing modified vanilla file is preserved instead of deleted!
        assert_eq!(dis.removed_files, 1);
        assert!(!game_dir.join("new_dlc.pak").exists());
        assert!(game_dir.join("vanilla_script.bin").is_file());
    }

    #[test]
    fn deduplicate_repo_hardlinks_links_identical_deployed_files_and_skips_configs_or_modified() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("modvault.db");
        let repo_root = tmp.path().join("repo");
        let game_dir = tmp.path().join("game");
        std::fs::create_dir_all(&repo_root).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let game =
            db::insert_manual_game(&conn, "DedupTest", &game_dir.to_string_lossy(), vec![])
                .unwrap();

        let asset_bytes = vec![0xCDu8; 8192];
        let modified_bytes = vec![0xEFu8; 8192];
        let cfg_bytes = vec![b';'; 6000];
        let zip_path = tmp.path().join("patch.zip");
        make_zip(
            &zip_path,
            &[
                ("www/img/cg.rpgmvp", &asset_bytes),
                ("www/img/edited.rpgmvp", &modified_bytes),
                ("settings.ini", &cfg_bytes),
            ],
        );

        let patch = import_patch(
            &conn,
            &repo_root,
            ImportPatchInput {
                game_id: game.id,
                source_path: zip_path.to_string_lossy().into_owned(),
                name: "Dedup Patch".into(),
                version: None,
                notes: None,
                strip_root: false,
                target_subdir: None,
                category: Some("patch".into()),
            },
        )
        .unwrap();

        enable_patch(&conn, &repo_root, &patch.id, false).unwrap();

        let repo_cg = Path::new(&patch.storage_dir).join("www/img/cg.rpgmvp");
        let game_cg = game_dir.join("www/img/cg.rpgmvp");
        let repo_edited = Path::new(&patch.storage_dir).join("www/img/edited.rpgmvp");
        let game_edited = game_dir.join("www/img/edited.rpgmvp");

        // Break the hardlink on game_cg by replacing it with an independent copy (simulating cross-volume migration)
        unlink_if_exists(&game_cg).unwrap();
        std::fs::write(&game_cg, &asset_bytes).unwrap();
        assert!(!are_same_file_id(&repo_cg, &game_cg));

        // Corrupt/customize game_edited so dedup must NOT overwrite user changes
        unlink_if_exists(&game_edited).unwrap();
        std::fs::write(&game_edited, vec![0x11u8; 8192]).unwrap();

        let first = deduplicate_repo_hardlinks(&conn, &repo_root).unwrap();
        assert_eq!(first.linked_files, 1);
        assert_eq!(first.freed_bytes, asset_bytes.len() as u64);
        assert_eq!(first.skipped_files, 1);
        assert!(are_same_file_id(&repo_cg, &game_cg));
        assert!(!are_same_file_id(&repo_edited, &game_edited));
        assert_eq!(std::fs::read(&game_edited).unwrap(), vec![0x11u8; 8192]);

        // Second pass finds zero remaining duplicates
        let second = deduplicate_repo_hardlinks(&conn, &repo_root).unwrap();
        assert_eq!(second.linked_files, 0);
        assert_eq!(second.already_linked, 1);
        assert_eq!(second.skipped_files, 1);
        assert_eq!(second.freed_bytes, 0);
    }
}
