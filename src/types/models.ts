export type SyncPatchPolicy = "inherit" | "always" | "never";
export type SyncMode = "local" | "webdav";

export interface Game {
  id: string;
  name: string;
  source: "steam" | "manual";
  steamAppId: string | null;
  syncKey: string;
  syncPatchPolicy: SyncPatchPolicy;
  installDir: string;
  dirExists: boolean;
  coverPath: string | null;
  customSavePaths: string[];
  ignoredSavePaths: string[];
  customLaunchPath: string;
  customLaunchArgs: string;
  hasAntiCheat: boolean;
  hidden: boolean;
  inWorkspace: boolean;
  groupName: string;
  createdAt: number;
  patchCount: number;
  enabledPatchCount: number;
  snapshotCount: number;
}

export interface GameGroup {
  id: string;
  name: string;
  sortOrder: number;
  createdAt: number;
}

export interface LaunchCandidate {
  path: string;
  relPath: string;
  label: string;
  kind: "exe" | "script" | string;
}

export interface SteamScanSummary {
  steamRoot: string | null;
  added: number;
  updated: number;
  total: number;
}

export type PatchCategory = "mod" | "patch";

export interface Patch {
  id: string;
  gameId: string;
  name: string;
  version: string;
  notes: string;
  category: PatchCategory;
  storageDir: string;
  enabled: boolean;
  enableOrder: number | null;
  fileCount: number;
  totalBytes: number;
  createdAt: number;
  enabledAt: number | null;
}

export interface InspectFileEntry {
  relPath: string;
  sizeBytes: number;
}

export interface TargetDirOption {
  relPath: string;
  label: string;
}

export interface InspectPatchResult {
  sourcePath: string;
  sourceKind: string;
  suggestedName: string;
  suggestedVersion: string;
  detectedRootFolder: string | null;
  suggestedStripRoot: boolean;
  suggestedTargetSubdir: string;
  suggestedCategory: PatchCategory;
  alignmentReason: string | null;
  targetDirOptions: TargetDirOption[];
  fileCount: number;
  totalBytes: number;
  files: InspectFileEntry[];
}

export interface ConflictItem {
  relPath: string;
  conflictingPatchId: string;
  conflictingPatchName: string;
}

export interface EnablePatchResult {
  applied: boolean;
  conflicts: ConflictItem[];
  backedUpOriginals: number;
  deployedFiles: number;
}

export interface DisablePatchResult {
  removedFiles: number;
  restoredOriginals: number;
  restoredFromLowerPatch: number;
}

export interface RelocatePatchResult {
  patch: Patch;
  reenabled: boolean;
  conflicts: ConflictItem[];
  deployedFiles: number;
}

export interface ExeCaptureSession {
  sessionId: string;
  exePath: string;
  exeName: string;
  suggestedName: string;
  suggestedVersion: string;
  installDir: string;
  mirroredOriginals: boolean;
  gameDirBytes: number;
}

export interface ExeCaptureStatus {
  addedFiles: number;
  modifiedFiles: number;
  totalBytes: number;
}

export interface FinalizeExeCaptureResult {
  patch: Patch;
  addedFiles: number;
  modifiedFiles: number;
  backedUpOriginals: number;
  cleanedJunkEntries: number;
}

export interface ExeInstallerWaitResult {
  exited: boolean;
  hasChanges: boolean;
  addedFiles: number;
  modifiedFiles: number;
  totalBytes: number;
}

export interface PatchOpProgress {
  op:
    | "exe_prepare"
    | "exe_finalize"
    | "enable"
    | "disable"
    | "verify"
    | "redeploy"
    | string;
  targetId: string;
  stage: string;
  label: string;
  done: number;
  total: number;
}

export interface TempCacheCleanupResult {
  removedEntries: number;
  freedBytes: number;
}

export interface IntegrityIssue {
  relPath: string;
  patchId: string;
  patchName: string;
  expectedSha256: string;
  actualSha256: string | null;
  status: "missing" | "modified";
}

export interface IntegrityReport {
  checkedFiles: number;
  healthyFiles: number;
  issues: IntegrityIssue[];
}

export interface PatchFileDetail {
  relPath: string;
  sizeBytes: number;
  hasOriginalBackup: boolean;
  status: "deployed" | "inactive" | "missing" | "modified";
  deployedAbsPath: string;
}

export interface DirectoryAuditEntry {
  relPath: string;
  ownerPatchId: string;
  ownerPatchName: string;
  hasOriginalBackup: boolean;
  sizeBytes: number;
  status: "ok" | "missing" | "modified";
}

export interface SaveSnapshot {
  id: string;
  gameId: string;
  gameName: string | null;
  engine: string;
  label: string;
  backupPath: string;
  fileCount: number;
  totalBytes: number;
  createdAt: number;
}

export interface CustomSaveSuggestion {
  path: string;
  label: string;
  fileCount: number;
  totalBytes: number;
}

export interface LiveSaveRoot {
  path: string;
  source:
    | "custom"
    | "steam_userdata"
    | "game_dir"
    | "system_appdata"
    | "system_documents"
    | string;
  label: string;
  fileCount: number;
  totalBytes: number;
  lastModified: number;
}

export interface LiveSaveFile {
  path: string;
  name: string;
  rootPath: string;
  rootLabel: string;
  bytes: number;
  modifiedAt: number;
}

export interface LiveSaveScanResult {
  roots: LiveSaveRoot[];
  files: LiveSaveFile[];
  totalFiles: number;
  totalBytes: number;
}

export interface RestoreResult {
  restoredFiles: number;
  safetyBackupPath: string;
}

export interface ImportSaveSnapshotResult {
  snapshot: SaveSnapshot;
  preApplyBackup: SaveSnapshot | null;
  appliedFiles: number;
  patchedSteamId: boolean;
}

export interface CleanupOptions {
  backupSaves: boolean;
  useCustomSave: boolean;
  deletePatches?: boolean;
  deleteSnapshots?: boolean;
  keepWhenUninstalled?: boolean;
}

export interface CleanupReport {
  gameId: string;
  gameName: string;
  createdSnapshots: SaveSnapshot[];
  disabledPatches: number;
  removedFiles: number;
  restoredOriginals: number;
  deletedPatches: number;
  deletedSnapshots: number;
  freedBytes: number;
  remainingEnabledPatches: number;
  remainingOriginalBackups: number;
  steamUninstallUrl: string | null;
  warnings?: string[];
}

export interface AppSettings {
  patchRepoRoot: string;
  saveBackupRoot: string;
  steamPathOverride: string;
  theme: string;
  autoStart: boolean;
  closeAction: "exit" | "minimize_to_tray";
  afterLaunchAction: "keep" | "minimize";
  autoScanSteamOnStartup: boolean;
  autoBackupEnabled: boolean;
  autoBackupWhileRunning: boolean;
  autoBackupIntervalMinutes: number;
  autoBackupOnGameExit: boolean;
  autoBackupMaxKeep: number;
  autoCheckUpdates: boolean;
  syncVaultEnabled: boolean;
  syncVaultPath: string;
  syncDeviceId: string;
  syncDeviceName: string;
  syncPatchesEnabled: boolean;
  syncPatchMaxMb: number;
  syncMode: SyncMode;
  syncWebdavUrl: string;
  syncWebdavUsername: string;
  syncWebdavPassword: string;
}

export interface StorageStats {
  appVersion: string;
  appDataDir: string;
  patchRepoBytes: number;
  patchesBytes: number;
  originalsBytes: number;
  saveBackupBytes: number;
  saveSnapshotsBytes: number;
  saveSafetyBytes: number;
  coversBytes: number;
  tempCacheBytes: number;
  databaseBytes: number;
  totalBytes: number;
  crossVolumeRepoWarning: boolean;
  recommendedRepoDrive: string | null;
}

export interface PurgeGameArchivesResult {
  deletedPatches: number;
  deletedSnapshots: number;
  freedBytes: number;
  gameRemoved: boolean;
}

export interface HardlinkDedupResult {
  linkedFiles: number;
  alreadyLinked: number;
  skippedFiles: number;
  freedBytes: number;
}

export interface AutoBackupStatus {
  active: boolean;
  monitoredRunningCount: number;
  lastBackupAt: number | null;
  lastBackupGame: string | null;
  lastBackupTrigger: string | null;
  totalAutoBackupsSession: number;
}

export interface StorageMigrationResult {
  kind: "patch_repo" | "save_backup" | string;
  oldRoot: string;
  newRoot: string;
  movedFiles: number;
  movedBytes: number;
  updatedRecords: number;
}

export interface ExportGameBundleResult {
  outputPath: string;
  patchCount: number;
  snapshotCount: number;
  totalBytes: number;
}

export interface BundlePatchPreview {
  id: string;
  name: string;
  version: string;
  notes: string;
  category: string;
  enabled: boolean;
  enableOrder: number | null;
  fileCount: number;
  totalBytes: number;
  contentSha256: string;
  alreadyExists: boolean;
}

export interface BundleSnapshotPreview {
  id: string;
  label: string;
  fileCount: number;
  totalBytes: number;
  createdAt: number;
  contentFingerprint: string;
  alreadyExists: boolean;
}

export interface InspectGameBundleResult {
  bundlePath: string;
  schemaVersion: number;
  exportedAt: number;
  sourceDeviceName: string;
  gameName: string;
  syncKey: string;
  steamAppId: string | null;
  matchedGameId: string | null;
  matchedGameName: string | null;
  patches: BundlePatchPreview[];
  snapshots: BundleSnapshotPreview[];
  totalBytes: number;
}

export interface ImportGameBundleResult {
  importedPatches: number;
  skippedDuplicatePatches: number;
  enabledPatches: number;
  importedSnapshots: number;
  skippedDuplicateSnapshots: number;
  appliedSaveFiles: number;
}

export interface SkippedSyncPatch {
  patchId: string;
  name: string;
  totalBytes: number;
  reason: string;
}

export interface SyncGameStatus {
  gameId: string;
  syncKey: string;
  remoteDeviceName: string | null;
  remoteUpdatedAt: number | null;
  newerRemoteSaveSnapshotId: string | null;
  newerRemoteSaveLabel: string | null;
  newerRemoteSaveAt: number | null;
  patchPlanDiffEnable: number;
  patchPlanDiffDisable: number;
  remoteEnabledHashes: string[];
  skippedPatches: SkippedSyncPatch[];
}

export interface SyncVaultReport {
  syncedAt: number;
  pushedSaves: number;
  pulledSaves: number;
  pushedPatches: number;
  pulledPatches: number;
  skippedPatches: number;
  gameStatuses: SyncGameStatus[];
  warnings?: string[];
}

export interface ApplyRemoteSyncResult {
  appliedSaveFiles: number;
  enabledPatches: number;
  disabledPatches: number;
}
