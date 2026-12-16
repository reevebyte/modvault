use crate::error::AppError;
use crate::models::{AppSettings, StorageStats};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use walkdir::WalkDir;

#[cfg(windows)]
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE_NAME: &str = "ModVault";

pub fn sync_auto_start(enabled: bool) -> Result<(), AppError> {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (run_key, _) = hkcu.create_subkey(RUN_KEY_PATH)?;
        if enabled {
            let exe = std::env::current_exe()?;
            let command = format!("\"{}\"", exe.display());
            run_key.set_value(RUN_VALUE_NAME, &command)?;
        } else {
            match run_key.delete_value(RUN_VALUE_NAME) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
    }

    #[cfg(not(windows))]
    {
        let _ = enabled;
    }

    Ok(())
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    if path.is_file() {
        return path.metadata().map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0u64;
    for entry in WalkDir::new(path).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    total
}

fn db_files_size_bytes(app_data_dir: &Path) -> u64 {
    let candidates = [
        app_data_dir.join("modvault.db"),
        app_data_dir.join("modvault.db-wal"),
        app_data_dir.join("modvault.db-shm"),
    ];
    candidates
        .iter()
        .filter(|p| p.is_file())
        .map(|p| p.metadata().map(|m| m.len()).unwrap_or(0))
        .sum()
}

fn extract_win_drive_root(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix("//?/"))
        .unwrap_or(trimmed);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

pub fn compute_storage_stats_detailed(
    app_data_dir: &Path,
    settings: &AppSettings,
    game_install_dirs: &[String],
    active_mirror_dirs: &HashSet<PathBuf>,
) -> StorageStats {
    let repo_root = Path::new(&settings.patch_repo_root);
    let save_root = Path::new(&settings.save_backup_root);

    let patch_repo_bytes = dir_size_bytes(repo_root);
    let patches_bytes = dir_size_bytes(&repo_root.join("patches"));
    let originals_bytes = dir_size_bytes(&repo_root.join("originals"));
    let temp_cache_bytes =
        crate::patch_engine::compute_temp_cache_bytes(Some(repo_root), active_mirror_dirs);

    let mut save_snapshots_bytes = 0u64;
    let mut save_safety_bytes = 0u64;
    if save_root.is_dir() {
        for entry in WalkDir::new(save_root).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let is_safety = entry
                .path()
                .strip_prefix(save_root)
                .ok()
                .map(|rel| {
                    rel.components().any(|c| {
                        c.as_os_str()
                            .to_string_lossy()
                            .eq_ignore_ascii_case("_pre_restore")
                    })
                })
                .unwrap_or(false);
            if is_safety {
                save_safety_bytes = save_safety_bytes.saturating_add(sz);
            } else {
                save_snapshots_bytes = save_snapshots_bytes.saturating_add(sz);
            }
        }
    }
    let save_backup_bytes = save_snapshots_bytes.saturating_add(save_safety_bytes);
    let covers_bytes = dir_size_bytes(&app_data_dir.join("covers"));
    let database_bytes = db_files_size_bytes(app_data_dir);
    let total_bytes = patch_repo_bytes
        .saturating_add(save_backup_bytes)
        .saturating_add(database_bytes)
        .saturating_add(covers_bytes);

    let repo_drive = extract_win_drive_root(&settings.patch_repo_root);
    let mut drive_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for dir in game_install_dirs {
        if !Path::new(dir).is_dir() {
            continue;
        }
        if let Some(d) = extract_win_drive_root(dir) {
            *drive_counts.entry(d).or_insert(0) += 1;
        }
    }
    let majority_drive = drive_counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(d, _)| d);
    let (cross_volume_repo_warning, recommended_repo_drive) =
        match (repo_drive.as_deref(), majority_drive) {
            (Some(r), Some(m)) if !r.eq_ignore_ascii_case(&m) => (true, Some(m)),
            _ => (false, None),
        };

    StorageStats {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        app_data_dir: app_data_dir.to_string_lossy().into_owned(),
        patch_repo_bytes,
        patches_bytes,
        originals_bytes,
        save_backup_bytes,
        save_snapshots_bytes,
        save_safety_bytes,
        covers_bytes,
        temp_cache_bytes,
        database_bytes,
        total_bytes,
        cross_volume_repo_warning,
        recommended_repo_drive,
    }
}

pub fn compute_storage_stats(app_data_dir: &Path, settings: &AppSettings) -> StorageStats {
    compute_storage_stats_detailed(app_data_dir, settings, &[], &HashSet::new())
}

pub fn to_explorer_win_path(raw: &str) -> String {
    let replaced = raw.trim().replace('/', "\\");
    let stripped = if let Some(unc) = replaced.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{unc}")
    } else if let Some(rest) = replaced.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else {
        replaced
    };
    let trimmed = stripped.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() && stripped.starts_with('\\') {
        "\\".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(windows)]
mod win_shell {
    use std::ffi::c_void;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    const SW_SHOWNORMAL: i32 = 1;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;

    #[repr(C)]
    pub(super) struct SHELLEXECUTEINFOW {
        cb_size: u32,
        f_mask: u32,
        hwnd: *mut c_void,
        lp_verb: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show: i32,
        h_inst_app: *mut c_void,
        lp_id_list: *mut c_void,
        lp_class: *const u16,
        hkey_class: *mut c_void,
        dw_hot_key: u32,
        h_icon_or_monitor: *mut c_void,
        h_process: *mut c_void,
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *const c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ILCreateFromPathW(psz_path: *const u16) -> *mut c_void;
        fn ILFindLastID(pidl: *const c_void) -> *const c_void;
        fn ILFree(pidl: *mut c_void);
        fn SHOpenFolderAndSelectItems(
            pidl_folder: *const c_void,
            cidl: u32,
            apidl: *const *const c_void,
            dw_flags: u32,
        ) -> i32;
        fn ShellExecuteExW(p_exec_info: *mut SHELLEXECUTEINFOW) -> i32;
    }

    struct OwnedHandle(*mut c_void);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init_sta() -> Self {
            let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED) };
            Self {
                should_uninit: hr == 0 || hr == 1,
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct OwnedPidl(*mut c_void);

    impl Drop for OwnedPidl {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { ILFree(self.0) };
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        Path::new(s).as_os_str().encode_wide().chain(once(0)).collect()
    }

    pub fn select_items_in_folder(folder: &str, items: &[String]) -> bool {
        let _com = ComGuard::init_sta();
        let folder_wide = to_wide_null(folder);
        let folder_pidl = OwnedPidl(unsafe { ILCreateFromPathW(folder_wide.as_ptr()) });
        if folder_pidl.0.is_null() {
            return false;
        }

        let mut owned_items = Vec::with_capacity(items.len());
        let mut child_pidls: Vec<*const c_void> = Vec::with_capacity(items.len());
        for item in items {
            let item_wide = to_wide_null(item);
            let item_pidl = OwnedPidl(unsafe { ILCreateFromPathW(item_wide.as_ptr()) });
            if item_pidl.0.is_null() {
                continue;
            }
            let child = unsafe { ILFindLastID(item_pidl.0) };
            if !child.is_null() {
                child_pidls.push(child);
                owned_items.push(item_pidl);
            }
        }

        if child_pidls.is_empty() {
            return false;
        }

        let hr = unsafe {
            SHOpenFolderAndSelectItems(
                folder_pidl.0,
                child_pidls.len() as u32,
                child_pidls.as_ptr(),
                0,
            )
        };
        hr >= 0
    }

    pub fn shell_execute_and_wait<F: Fn() -> bool>(
        path: &str,
        work_dir: Option<&str>,
        should_cancel: F,
    ) -> Result<bool, u32> {
        let op_wide = to_wide_null("open");
        let file_wide = to_wide_null(path);
        let dir_wide = work_dir.map(to_wide_null);
        let dir_ptr = dir_wide.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());

        let mut sei = SHELLEXECUTEINFOW {
            cb_size: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            f_mask: SEE_MASK_NOCLOSEPROCESS,
            hwnd: std::ptr::null_mut(),
            lp_verb: op_wide.as_ptr(),
            lp_file: file_wide.as_ptr(),
            lp_parameters: std::ptr::null(),
            lp_directory: dir_ptr,
            n_show: SW_SHOWNORMAL,
            h_inst_app: std::ptr::null_mut(),
            lp_id_list: std::ptr::null_mut(),
            lp_class: std::ptr::null(),
            hkey_class: std::ptr::null_mut(),
            dw_hot_key: 0,
            h_icon_or_monitor: std::ptr::null_mut(),
            h_process: std::ptr::null_mut(),
        };

        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok == 0 {
            return Err(unsafe { GetLastError() });
        }

        let handle = OwnedHandle(sei.h_process);
        if handle.0.is_null() {
            return Ok(false);
        }

        loop {
            let wait_res = unsafe { WaitForSingleObject(handle.0, 350) };
            match wait_res {
                WAIT_OBJECT_0 => return Ok(true),
                WAIT_TIMEOUT => {
                    if should_cancel() {
                        return Ok(false);
                    }
                }
                _ => return Ok(true),
            }
        }
    }
}

fn is_spawned_installer_child(
    name_lower: &str,
    exe_path_lower: &str,
    exe_name_lower: &str,
    temp_prefix_lower: &str,
) -> bool {
    if name_lower == "irsetup.exe" {
        return true;
    }
    if !temp_prefix_lower.is_empty() && exe_path_lower.starts_with(temp_prefix_lower) {
        return name_lower.ends_with(".tmp")
            || (!exe_name_lower.is_empty() && name_lower == exe_name_lower)
            || name_lower.contains("setup")
            || name_lower.contains("install");
    }
    false
}

#[cfg(windows)]
fn snapshot_matching_installer_pids(
    sys: &mut System,
    exe_name_lower: &str,
    temp_prefix_lower: &str,
) -> HashSet<u32> {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
    let mut pids = HashSet::new();
    for (pid, proc_info) in sys.processes() {
        let name_lower = proc_info.name().to_string_lossy().to_ascii_lowercase();
        let exe_path_lower = proc_info
            .exe()
            .map(|p| to_explorer_win_path(&p.to_string_lossy()).to_ascii_lowercase())
            .unwrap_or_default();
        if is_spawned_installer_child(&name_lower, &exe_path_lower, exe_name_lower, temp_prefix_lower)
        {
            pids.insert(pid.as_u32());
        }
    }
    pids
}

pub fn launch_exe_installer_and_wait<F: Fn() -> bool>(
    exe_path: &Path,
    should_cancel: F,
) -> Result<bool, AppError> {
    if !exe_path.is_file() {
        return Err(AppError::NotFound(format!(
            "找不到安装程序: {}",
            exe_path.display()
        )));
    }
    let norm = to_explorer_win_path(&exe_path.to_string_lossy());
    let work_dir = exe_path
        .parent()
        .map(|p| to_explorer_win_path(&p.to_string_lossy()));

    #[cfg(windows)]
    {
        const ERROR_CANCELLED: u32 = 1223;
        let exe_name_lower = exe_path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let temp_canon = std::env::temp_dir()
            .canonicalize()
            .unwrap_or_else(|_| std::env::temp_dir());
        let mut temp_prefix_lower =
            to_explorer_win_path(&temp_canon.to_string_lossy()).to_ascii_lowercase();
        if !temp_prefix_lower.ends_with('\\') {
            temp_prefix_lower.push('\\');
        }

        let mut sys = System::new();
        let pre_pids =
            snapshot_matching_installer_pids(&mut sys, &exe_name_lower, &temp_prefix_lower);

        let exited = match win_shell::shell_execute_and_wait(&norm, work_dir.as_deref(), &should_cancel)
        {
            Ok(exited) => exited,
            Err(ERROR_CANCELLED) => return Err(AppError::InvalidInput("已取消启动安装程序".into())),
            Err(_) => {
                return Err(AppError::Other(format!(
                    "无法启动安装程序: {}",
                    exe_path.display()
                )))
            }
        };
        if !exited || should_cancel() {
            return Ok(false);
        }

        // Bootstrapper installers (Setup Factory `irsetup.exe`, Inno `.tmp`) often exit right after
        // unpacking and hand the real UI/copying off to a newly spawned child process.
        std::thread::sleep(std::time::Duration::from_millis(300));
        loop {
            if should_cancel() {
                return Ok(false);
            }
            let cur_pids =
                snapshot_matching_installer_pids(&mut sys, &exe_name_lower, &temp_prefix_lower);
            let has_spawned_child = cur_pids.iter().any(|pid| !pre_pids.contains(pid));
            if !has_spawned_child {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(450));
        }
        Ok(true)
    }

    #[cfg(not(windows))]
    {
        let _ = (
            norm,
            work_dir,
            should_cancel,
            System::new(),
            ProcessRefreshKind::nothing(),
            ProcessesToUpdate::All,
            UpdateKind::OnlyIfNotSet,
        );
        Ok(false)
    }
}

pub fn open_folder_and_select_items(folder: &Path, item_paths: &[PathBuf]) -> Result<(), AppError> {
    if !folder.exists() {
        return Err(AppError::NotFound(format!("路径不存在: {}", folder.display())));
    }
    let norm_folder = to_explorer_win_path(&folder.to_string_lossy());
    if norm_folder.is_empty() {
        return Err(AppError::InvalidInput("路径不能为空".into()));
    }

    let mut seen = HashSet::new();
    let mut existing_items = Vec::new();
    for item in item_paths {
        if !item.exists() {
            continue;
        }
        let win_path = to_explorer_win_path(&item.to_string_lossy());
        if !win_path.is_empty() && seen.insert(win_path.to_ascii_lowercase()) {
            existing_items.push(win_path);
        }
    }

    #[cfg(windows)]
    {
        use std::process::Command;
        if existing_items.is_empty() {
            Command::new("explorer").arg(&norm_folder).spawn()?;
            return Ok(());
        }
        if win_shell::select_items_in_folder(&norm_folder, &existing_items) {
            return Ok(());
        }
        if existing_items.len() == 1 {
            Command::new("explorer")
                .arg(format!("/select,{}", existing_items[0]))
                .spawn()?;
        } else {
            Command::new("explorer").arg(&norm_folder).spawn()?;
        }
    }

    #[cfg(not(windows))]
    {
        let _ = existing_items;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::to_explorer_win_path;

    #[test]
    fn to_explorer_win_path_normalizes_slashes_and_verbatim_prefix() {
        assert_eq!(
            to_explorer_win_path(r"\\?\D:\Games\EldenRing\ModEngine2/"),
            r"D:\Games\EldenRing\ModEngine2"
        );
        assert_eq!(to_explorer_win_path("C:/"), r"C:\");
        assert_eq!(
            to_explorer_win_path(r"\\?\UNC\server\share\dir\"),
            r"\\server\share\dir"
        );
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn shell_execute_info_matches_win64_abi_size() {
        assert_eq!(std::mem::size_of::<super::win_shell::SHELLEXECUTEINFOW>(), 112);
    }

    #[test]
    fn detects_setup_factory_and_inno_temp_installer_children() {
        let temp_prefix = r"c:\users\demo\appdata\local\temp\";
        assert!(super::is_spawned_installer_child(
            "irsetup.exe",
            r"c:\users\demo\appdata\local\temp\ir_ext_temp_0\irsetup.exe",
            "patch.exe",
            temp_prefix,
        ));
        assert!(super::is_spawned_installer_child(
            "patch.tmp",
            r"c:\users\demo\appdata\local\temp\is-abc12.tmp\patch.tmp",
            "patch.exe",
            temp_prefix,
        ));
        assert!(!super::is_spawned_installer_child(
            "notepad.exe",
            r"c:\windows\system32\notepad.exe",
            "patch.exe",
            temp_prefix,
        ));
    }
}
