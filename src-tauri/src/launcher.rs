use crate::error::AppError;
use crate::models::{Game, LaunchCandidate};
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use walkdir::WalkDir;

pub struct ProcessMonitorState(pub Mutex<System>);

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn is_ignored_dir(name_lower: &str) -> bool {
    matches!(
        name_lower,
        ".git"
            | "crashdumps"
            | "easyanticheat"
            | "battleye"
            | "_commonredist"
            | "redist"
            | "directx"
            | "shader_cache"
            | "logs"
            | "mods"
    )
}

fn is_excluded_exe(name_lower: &str) -> bool {
    name_lower.contains("unins")
        || name_lower.contains("crash")
        || name_lower.contains("redist")
        || name_lower.contains("setup")
        || name_lower.contains("report")
        || name_lower.contains("start_protected_game")
        || name_lower.contains("easyanticheat")
        || name_lower.contains("battleye")
        || name_lower.contains("ueprereq")
}

pub fn detect_anti_cheat(install_dir: &Path) -> bool {
    if !install_dir.is_dir() {
        return false;
    }
    let markers = [
        "EasyAntiCheat",
        "Game/EasyAntiCheat",
        "BattlEye",
        "Game/BattlEye",
        "start_protected_game.exe",
        "Game/start_protected_game.exe",
    ];
    markers.iter().any(|rel| install_dir.join(rel).exists())
}

pub fn detect_launch_candidates(install_dir: &Path) -> Vec<LaunchCandidate> {
    if !install_dir.is_dir() {
        return Vec::new();
    }

    let mut exes: Vec<(u64, LaunchCandidate)> = Vec::new();
    let mut scripts: Vec<LaunchCandidate> = Vec::new();

    for entry in WalkDir::new(install_dir)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let lower = e.file_name().to_string_lossy().to_lowercase();
                return !is_ignored_dir(&lower);
            }
            true
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let name_lower = entry.file_name().to_string_lossy().to_lowercase();
        let Ok(rel_os) = entry.path().strip_prefix(install_dir) else {
            continue;
        };
        let rel_path = rel_os.to_string_lossy().replace('\\', "/");
        let full_path = entry.path().to_string_lossy().into_owned();

        if name_lower.ends_with(".exe") && !is_excluded_exe(&name_lower) {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            exes.push((
                size,
                LaunchCandidate {
                    path: full_path,
                    rel_path: rel_path.clone(),
                    label: format!("{rel_path} (主程序)"),
                    kind: "exe".into(),
                },
            ));
        } else if name_lower.ends_with(".bat") || name_lower.ends_with(".cmd") {
            scripts.push(LaunchCandidate {
                path: full_path,
                rel_path: rel_path.clone(),
                label: format!("{rel_path} (启动脚本)"),
                kind: "script".into(),
            });
        }
    }

    exes.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<LaunchCandidate> = exes.into_iter().take(4).map(|(_, c)| c).collect();
    out.extend(scripts.into_iter().take(4));
    out
}

fn split_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in raw.trim().chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

fn spawn_file_target(target: &Path, args_raw: &str) -> Result<(), AppError> {
    if !target.is_file() {
        return Err(AppError::NotFound(format!(
            "找不到启动程序: {}",
            target.display()
        )));
    }
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let ext = target
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let parsed_args = split_args(args_raw);

    if ext == "bat" || ext == "cmd" {
        let mut cmd = Command::new("cmd");
        cmd.arg("/C")
            .arg("start")
            .arg("")
            .arg("/D")
            .arg(parent)
            .arg(target)
            .args(&parsed_args);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.spawn()?;
    } else {
        let mut cmd = Command::new(target);
        cmd.current_dir(parent).args(&parsed_args);
        cmd.spawn()?;
    }
    Ok(())
}

pub fn launch_game(game: &Game, mode: &str) -> Result<String, AppError> {
    let effective = match mode {
        "steam" | "custom" | "direct" => mode,
        _ => {
            if !game.custom_launch_path.trim().is_empty() {
                "custom"
            } else if game.source == "steam" && game.steam_app_id.is_some() {
                "steam"
            } else {
                "direct"
            }
        }
    };

    match effective {
        "steam" => {
            let app_id = game
                .steam_app_id
                .as_deref()
                .ok_or_else(|| AppError::InvalidInput("该游戏未绑定 Steam AppID".into()))?;
            let url = format!("steam://rungameid/{app_id}");
            let mut cmd = Command::new("cmd");
            cmd.arg("/C").arg("start").arg("").arg(&url);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn()?;
            Ok(format!("已通过 Steam 启动「{}」", game.name))
        }
        "custom" => {
            let raw = game.custom_launch_path.trim();
            if raw.is_empty() {
                return Err(AppError::InvalidInput("尚未配置自定义启动程序".into()));
            }
            let target = Path::new(raw);
            spawn_file_target(target, &game.custom_launch_args)?;
            let fname = target
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(raw);
            Ok(format!("已启动自定义程序：{fname}"))
        }
        "direct" => {
            let candidates = detect_launch_candidates(Path::new(&game.install_dir));
            let first_exe = candidates
                .into_iter()
                .find(|c| c.kind == "exe")
                .ok_or_else(|| {
                    AppError::NotFound("游戏目录中未自动识别到主程序 .exe，请配置自定义启动项".into())
                })?;
            let target = Path::new(&first_exe.path);
            spawn_file_target(target, &game.custom_launch_args)?;
            Ok(format!("已直接启动：{}", first_exe.rel_path))
        }
        other => Err(AppError::InvalidInput(format!("未知启动模式: {other}"))),
    }
}

fn normalize_win_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn is_shell_binary(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "cmd.exe" | "powershell.exe" | "pwsh.exe" | "conhost.exe" | "wt.exe" | "explorer.exe"
    )
}

pub fn exe_matches_game(exe_path: &Path, game: &Game) -> bool {
    let Some(exe_name) = exe_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
    else {
        return false;
    };
    if exe_name.is_empty() || is_excluded_exe(&exe_name) {
        return false;
    }

    let exe_norm = normalize_win_path(exe_path);

    if !game.install_dir.trim().is_empty() {
        let dir_norm = normalize_win_path(Path::new(game.install_dir.trim()));
        if !dir_norm.is_empty() && exe_norm.starts_with(&format!("{dir_norm}\\")) {
            return true;
        }
    }

    if !game.custom_launch_path.trim().is_empty() {
        let custom_norm = normalize_win_path(Path::new(game.custom_launch_path.trim()));
        if custom_norm.ends_with(".exe") && !is_shell_binary(&exe_name) && exe_norm == custom_norm {
            return true;
        }
    }

    false
}

fn refresh_process_exes(sys: &mut System) {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
}

pub fn list_running_game_ids(sys: &mut System, games: &[Game]) -> Vec<String> {
    let targets: Vec<(String, String, String)> = games
        .iter()
        .map(|g| {
            (
                g.id.clone(),
                g.install_dir.clone(),
                g.custom_launch_path.clone(),
            )
        })
        .collect();
    list_running_game_ids_light(sys, &targets)
}

pub fn list_running_game_ids_light(
    sys: &mut System,
    targets: &[(String, String, String)],
) -> Vec<String> {
    refresh_process_exes(sys);
    let normalized_exes: Vec<(String, String)> = sys
        .processes()
        .values()
        .filter_map(|p| p.exe())
        .filter_map(|exe| {
            let exe_name = exe
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())?;
            if exe_name.is_empty() || is_excluded_exe(&exe_name) {
                return None;
            }
            Some((exe_name, normalize_win_path(exe)))
        })
        .collect();

    if normalized_exes.is_empty() {
        return Vec::new();
    }

    targets
        .iter()
        .filter(|(_, install_dir, custom_launch_path)| {
            let dir_prefix = if !install_dir.trim().is_empty() {
                let d = normalize_win_path(Path::new(install_dir.trim()));
                if d.is_empty() {
                    None
                } else {
                    Some(format!("{d}\\"))
                }
            } else {
                None
            };
            let custom_norm = if !custom_launch_path.trim().is_empty() {
                let c = normalize_win_path(Path::new(custom_launch_path.trim()));
                if c.ends_with(".exe") {
                    Some(c)
                } else {
                    None
                }
            } else {
                None
            };

            normalized_exes.iter().any(|(exe_name, exe_norm)| {
                if let Some(ref prefix) = dir_prefix {
                    if exe_norm.starts_with(prefix) {
                        return true;
                    }
                }
                if let Some(ref cnorm) = custom_norm {
                    if !is_shell_binary(exe_name) && exe_norm == cnorm {
                        return true;
                    }
                }
                false
            })
        })
        .map(|(id, _, _)| id.clone())
        .collect()
}

pub fn stop_game(sys: &mut System, game: &Game) -> Result<usize, AppError> {
    refresh_process_exes(sys);
    let matching_pids: Vec<_> = sys
        .processes()
        .iter()
        .filter(|(_, proc_info)| {
            proc_info
                .exe()
                .map(|exe| exe_matches_game(exe, game))
                .unwrap_or(false)
        })
        .map(|(pid, _)| *pid)
        .collect();

    if matching_pids.is_empty() {
        return Err(AppError::NotFound("未检测到正在运行的游戏进程".into()));
    }

    let mut killed = 0usize;
    for pid in &matching_pids {
        if let Some(proc_info) = sys.process(*pid) {
            if proc_info.kill() {
                killed += 1;
            }
        }
    }

    if killed == 0 {
        return Err(AppError::Other(
            "无法结束游戏进程（可能需要管理员权限）".into(),
        ));
    }

    for _ in 0..7 {
        std::thread::sleep(Duration::from_millis(50));
        refresh_process_exes(sys);
        let still_running = sys
            .processes()
            .values()
            .any(|p| p.exe().map(|exe| exe_matches_game(exe, game)).unwrap_or(false));
        if !still_running {
            break;
        }
    }

    Ok(killed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn detects_anti_cheat_and_ranks_launch_candidates() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let game_sub = root.join("Game");
        let eac = game_sub.join("EasyAntiCheat");
        std::fs::create_dir_all(&eac).unwrap();
        std::fs::write(game_sub.join("eldenring.exe"), vec![0u8; 2048]).unwrap();
        std::fs::write(game_sub.join("start_protected_game.exe"), vec![0u8; 4096]).unwrap();
        std::fs::write(root.join("launchmod_eldenring.bat"), b"@echo off").unwrap();

        assert!(detect_anti_cheat(root));
        let candidates = detect_launch_candidates(root);
        assert!(candidates.iter().any(|c| c.rel_path == "Game/eldenring.exe"));
        assert!(!candidates
            .iter()
            .any(|c| c.rel_path.contains("start_protected_game")));
        assert!(candidates
            .iter()
            .any(|c| c.rel_path == "launchmod_eldenring.bat" && c.kind == "script"));
    }

    #[test]
    fn exe_matches_game_install_dir_and_custom_launch_safely() {
        let game = Game {
            id: "g-1".into(),
            name: "ELDEN RING".into(),
            source: "steam".into(),
            steam_app_id: Some("1245620".into()),
            sync_key: "steam_1245620".into(),
            sync_patch_policy: "inherit".into(),
            install_dir: r"F:\Games\ELDEN RING".into(),
            dir_exists: true,
            cover_path: None,
            custom_save_paths: vec![],
            ignored_save_paths: vec![],
            custom_launch_path: r"D:\Tools\ModEngine2\modengine2_launcher.exe".into(),
            custom_launch_args: String::new(),
            has_anti_cheat: true,
            hidden: false,
            in_workspace: true,
            group_name: String::new(),
            created_at: 0,
            patch_count: 0,
            enabled_patch_count: 0,
            snapshot_count: 0,
        };

        assert!(exe_matches_game(
            Path::new(r"F:\Games\ELDEN RING\Game\eldenring.exe"),
            &game
        ));
        assert!(exe_matches_game(
            Path::new(r"\\?\f:/Games/ELDEN RING/Game/eldenring.exe"),
            &game
        ));
        assert!(exe_matches_game(
            Path::new(r"D:\Tools\ModEngine2\modengine2_launcher.exe"),
            &game
        ));

        // Sibling directory must never false-match
        assert!(!exe_matches_game(
            Path::new(r"F:\Games\ELDEN RING 2\Game\foo.exe"),
            &game
        ));
        // Excluded helpers/crash handlers/uninstallers and shell binaries must not match
        assert!(!exe_matches_game(
            Path::new(r"F:\Games\ELDEN RING\Game\UnityCrashHandler64.exe"),
            &game
        ));
        assert!(!exe_matches_game(
            Path::new(r"F:\Games\ELDEN RING\unins000.exe"),
            &game
        ));
        assert!(!exe_matches_game(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &game
        ));
    }
}
