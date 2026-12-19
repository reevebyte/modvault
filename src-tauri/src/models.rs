use serde::{Deserialize, Serialize};

fn default_sync_patch_policy() -> String {
    "inherit".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    pub name: String,
    pub source: String,
    pub steam_app_id: Option<String>,
    #[serde(default)]
    pub sync_key: String,
    #[serde(default = "default_sync_patch_policy")]
    pub sync_patch_policy: String,
    pub install_dir: String,
    pub dir_exists: bool,
    pub cover_path: Option<String>,
    pub custom_save_paths: Vec<String>,
    #[serde(default)]
    pub ignored_save_paths: Vec<String>,
    pub custom_launch_path: String,
    pub custom_launch_args: String,
    pub has_anti_cheat: bool,
    pub hidden: bool,
    pub in_workspace: bool,
    pub group_name: String,
    pub created_at: i64,
    pub patch_count: i64,
    pub enabled_patch_count: i64,
    pub snapshot_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameGroup {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewManualGameInput {
    pub name: String,
    pub install_dir: String,
    pub custom_save_paths: Option<Vec<String>>,
    pub cover_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamScanSummary {
    pub steam_root: Option<String>,
    pub added: usize,
    pub updated: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Patch {
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub version: String,
    pub notes: String,
    pub category: String,
    pub storage_dir: String,
    pub enabled: bool,
    pub enable_order: Option<i64>,
    pub file_count: i64,
    pub total_bytes: i64,
    pub created_at: i64,
    pub enabled_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchFile {
    pub id: i64,
    pub patch_id: String,
    pub rel_path: String,
    pub sha256: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectFileEntry {
    pub rel_path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetDirOption {
    pub rel_path: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectPatchResult {
    pub source_path: String,
    pub source_kind: String,
    pub suggested_name: String,
    pub suggested_version: String,
    pub detected_root_folder: Option<String>,
    pub suggested_strip_root: bool,
    pub suggested_target_subdir: String,
    pub suggested_category: String,
    pub alignment_reason: Option<String>,
    pub target_dir_options: Vec<TargetDirOption>,
    pub file_count: usize,
    pub total_bytes: u64,
    pub files: Vec<InspectFileEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPatchInput {
    pub game_id: String,
    pub source_path: String,
    pub name: String,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub strip_root: bool,
    #[serde(default)]
    pub target_subdir: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictItem {
    pub rel_path: String,
    pub conflicting_patch_id: String,
    pub conflicting_patch_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnablePatchResult {
    pub applied: bool,
    pub conflicts: Vec<ConflictItem>,
    pub backed_up_originals: usize,
    pub deployed_files: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisablePatchResult {
    pub removed_files: usize,
    pub restored_originals: usize,
    pub restored_from_lower_patch: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelocatePatchResult {
    pub patch: Patch,
    pub reenabled: bool,
    pub conflicts: Vec<ConflictItem>,
    pub deployed_files: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityIssue {
    pub rel_path: String,
    pub patch_id: String,
    pub patch_name: String,
    pub expected_sha256: String,
    pub actual_sha256: Option<String>,
    pub status: String, // "missing" | "modified"
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityReport {
    pub checked_files: usize,
    pub healthy_files: usize,
    pub issues: Vec<IntegrityIssue>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchFileDetail {
    pub rel_path: String,
    pub size_bytes: i64,
    pub has_original_backup: bool,
    pub status: String, // "deployed" | "inactive" | "missing" | "modified"
    pub deployed_abs_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryAuditEntry {
    pub rel_path: String,
    pub owner_patch_id: String,
    pub owner_patch_name: String,
    pub has_original_backup: bool,
    pub size_bytes: i64,
    pub status: String, // "ok" | "missing" | "modified"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSnapshot {
    pub id: String,
    pub game_id: String,
    pub game_name: Option<String>,
    pub engine: String,
    pub label: String,
    pub backup_path: String,
    pub file_count: i64,
    pub total_bytes: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomSaveSuggestion {
    pub path: String,
    pub label: String,
    pub file_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSaveRoot {
    pub path: String,
    pub source: String,
    pub label: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub last_modified: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSaveFile {
    pub path: String,
    pub name: String,
    pub root_path: String,
    pub root_label: String,
    pub bytes: u64,
    pub modified_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSaveScanResult {
    pub roots: Vec<LiveSaveRoot>,
    pub files: Vec<LiveSaveFile>,
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub restored_files: usize,
    pub safety_backup_path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSaveSnapshotInput {
    pub game_id: String,
    pub source_path: String,
    pub target_save_dir: String,
    pub label: String,
    pub apply_now: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSaveSnapshotResult {
    pub snapshot: SaveSnapshot,
    pub pre_apply_backup: Option<SaveSnapshot>,
    pub applied_files: usize,
    pub patched_steam_id: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupOptions {
    #[serde(default)]
    pub backup_saves: bool,
    #[serde(default)]
    pub use_custom_save: bool,
    #[serde(default)]
    pub delete_patches: bool,
    #[serde(default)]
    pub delete_snapshots: bool,
    #[serde(default)]
    pub keep_when_uninstalled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupReport {
    pub game_id: String,
    pub game_name: String,
    pub created_snapshots: Vec<SaveSnapshot>,
    pub disabled_patches: usize,
    pub removed_files: usize,
    pub restored_originals: usize,
    pub deleted_patches: usize,
    pub deleted_snapshots: usize,
    pub freed_bytes: u64,
    pub remaining_enabled_patches: i64,
    pub remaining_original_backups: i64,
    pub steam_uninstall_url: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchCandidate {
    pub path: String,
    pub rel_path: String,
    pub label: String,
    pub kind: String,
}

fn default_close_action() -> String {
    "exit".to_string()
}

fn default_after_launch_action() -> String {
    "keep".to_string()
}

fn default_true() -> bool {
    true
}

fn default_auto_backup_interval() -> u32 {
    30
}

fn default_auto_backup_max_keep() -> u32 {
    10
}

fn default_sync_patch_max_mb() -> u32 {
    500
}

fn default_sync_mode() -> String {
    "local".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub patch_repo_root: String,
    pub save_backup_root: String,
    pub steam_path_override: String,
    pub theme: String,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default = "default_close_action")]
    pub close_action: String,
    #[serde(default = "default_after_launch_action")]
    pub after_launch_action: String,
    #[serde(default)]
    pub auto_scan_steam_on_startup: bool,
    #[serde(default)]
    pub auto_backup_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_backup_while_running: bool,
    #[serde(default = "default_auto_backup_interval")]
    pub auto_backup_interval_minutes: u32,
    #[serde(default = "default_true")]
    pub auto_backup_on_game_exit: bool,
    #[serde(default = "default_auto_backup_max_keep")]
    pub auto_backup_max_keep: u32,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub sync_vault_enabled: bool,
    #[serde(default)]
    pub sync_vault_path: String,
    #[serde(default)]
    pub sync_device_id: String,
    #[serde(default)]
    pub sync_device_name: String,
    #[serde(default = "default_true")]
    pub sync_patches_enabled: bool,
    #[serde(default = "default_sync_patch_max_mb")]
    pub sync_patch_max_mb: u32,
    #[serde(default = "default_sync_mode")]
    pub sync_mode: String,
    #[serde(default)]
    pub sync_webdav_url: String,
    #[serde(default)]
    pub sync_webdav_username: String,
    #[serde(default)]
    pub sync_webdav_password: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            patch_repo_root: String::new(),
            save_backup_root: String::new(),
            steam_path_override: String::new(),
            theme: "modvault-light".to_string(),
            auto_start: false,
            close_action: default_close_action(),
            after_launch_action: default_after_launch_action(),
            auto_scan_steam_on_startup: false,
            auto_backup_enabled: false,
            auto_backup_while_running: true,
            auto_backup_interval_minutes: default_auto_backup_interval(),
            auto_backup_on_game_exit: true,
            auto_backup_max_keep: default_auto_backup_max_keep(),
            auto_check_updates: true,
            sync_vault_enabled: false,
            sync_vault_path: String::new(),
            sync_device_id: String::new(),
            sync_device_name: String::new(),
            sync_patches_enabled: true,
            sync_patch_max_mb: default_sync_patch_max_mb(),
            sync_mode: default_sync_mode(),
            sync_webdav_url: String::new(),
            sync_webdav_username: String::new(),
            sync_webdav_password: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStats {
    pub app_version: String,
    pub app_data_dir: String,
    pub patch_repo_bytes: u64,
    pub patches_bytes: u64,
    pub originals_bytes: u64,
    pub save_backup_bytes: u64,
    pub save_snapshots_bytes: u64,
    pub save_safety_bytes: u64,
    pub covers_bytes: u64,
    pub temp_cache_bytes: u64,
    pub database_bytes: u64,
    pub total_bytes: u64,
    pub cross_volume_repo_warning: bool,
    pub recommended_repo_drive: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeGameArchivesResult {
    pub deleted_patches: usize,
    pub deleted_snapshots: usize,
    pub freed_bytes: u64,
    pub game_removed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardlinkDedupResult {
    pub linked_files: usize,
    pub already_linked: usize,
    pub skipped_files: usize,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoBackupStatus {
    pub active: bool,
    pub monitored_running_count: usize,
    pub last_backup_at: Option<i64>,
    pub last_backup_game: Option<String>,
    pub last_backup_trigger: Option<String>,
    pub total_auto_backups_session: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExeCaptureSession {
    pub session_id: String,
    pub exe_path: String,
    pub exe_name: String,
    pub suggested_name: String,
    pub suggested_version: String,
    pub install_dir: String,
    pub mirrored_originals: bool,
    pub game_dir_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExeCaptureStatus {
    pub added_files: usize,
    pub modified_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalizeExeCaptureResult {
    pub patch: Patch,
    pub added_files: usize,
    pub modified_files: usize,
    pub backed_up_originals: usize,
    pub cleaned_junk_entries: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExeInstallerWaitResult {
    pub exited: bool,
    pub has_changes: bool,
    pub added_files: usize,
    pub modified_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchOpProgress {
    pub op: String,
    pub target_id: String,
    pub stage: String,
    pub label: String,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempCacheCleanupResult {
    pub removed_entries: usize,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageMigrationResult {
    pub kind: String,
    pub old_root: String,
    pub new_root: String,
    pub moved_files: usize,
    pub moved_bytes: u64,
    pub updated_records: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportGameBundleInput {
    pub game_id: String,
    pub output_path: String,
    pub patch_ids: Vec<String>,
    pub snapshot_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportGameBundleResult {
    pub output_path: String,
    pub patch_count: usize,
    pub snapshot_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundlePatchPreview {
    pub id: String,
    pub name: String,
    pub version: String,
    pub notes: String,
    pub category: String,
    pub enabled: bool,
    pub enable_order: Option<i64>,
    pub file_count: usize,
    pub total_bytes: u64,
    pub content_sha256: String,
    pub already_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleSnapshotPreview {
    pub id: String,
    pub label: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub created_at: i64,
    pub content_fingerprint: String,
    pub already_exists: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectGameBundleResult {
    pub bundle_path: String,
    pub schema_version: u32,
    pub exported_at: i64,
    pub source_device_name: String,
    pub game_name: String,
    pub sync_key: String,
    pub steam_app_id: Option<String>,
    pub matched_game_id: Option<String>,
    pub matched_game_name: Option<String>,
    pub patches: Vec<BundlePatchPreview>,
    pub snapshots: Vec<BundleSnapshotPreview>,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportGameBundleInput {
    pub bundle_path: String,
    pub target_game_id: String,
    pub patch_ids: Vec<String>,
    pub snapshot_ids: Vec<String>,
    pub apply_patch_states: bool,
    pub apply_latest_save: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportGameBundleResult {
    pub imported_patches: usize,
    pub skipped_duplicate_patches: usize,
    pub enabled_patches: usize,
    pub imported_snapshots: usize,
    pub skipped_duplicate_snapshots: usize,
    pub applied_save_files: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedSyncPatch {
    pub patch_id: String,
    pub name: String,
    pub total_bytes: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncGameStatus {
    pub game_id: String,
    pub sync_key: String,
    pub remote_device_name: Option<String>,
    pub remote_updated_at: Option<i64>,
    pub newer_remote_save_snapshot_id: Option<String>,
    pub newer_remote_save_label: Option<String>,
    pub newer_remote_save_at: Option<i64>,
    pub patch_plan_diff_enable: usize,
    pub patch_plan_diff_disable: usize,
    pub remote_enabled_hashes: Vec<String>,
    pub skipped_patches: Vec<SkippedSyncPatch>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncVaultReport {
    pub synced_at: i64,
    pub pushed_saves: usize,
    pub pulled_saves: usize,
    pub pushed_patches: usize,
    pub pulled_patches: usize,
    pub skipped_patches: usize,
    pub game_statuses: Vec<SyncGameStatus>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyRemoteSyncResult {
    pub applied_save_files: usize,
    pub enabled_patches: usize,
    pub disabled_patches: usize,
}
