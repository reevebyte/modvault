import { invoke } from "@tauri-apps/api/core";
import { compareByInitial } from "./format";
import type {
  AppSettings,
  ApplyRemoteSyncResult,
  AutoBackupStatus,
  CleanupOptions,
  CleanupReport,
  ConflictItem,
  CustomSaveSuggestion,
  DirectoryAuditEntry,
  DisablePatchResult,
  EnablePatchResult,
  ExeCaptureSession,
  ExeCaptureStatus,
  ExeInstallerWaitResult,
  ExportGameBundleResult,
  FinalizeExeCaptureResult,
  Game,
  GameGroup,
  HardlinkDedupResult,
  ImportGameBundleResult,
  ImportSaveSnapshotResult,
  InspectGameBundleResult,
  InspectPatchResult,
  IntegrityReport,
  LaunchCandidate,
  LiveSaveScanResult,
  Patch,
  PatchCategory,
  PatchFileDetail,
  PurgeGameArchivesResult,
  RelocatePatchResult,
  RestoreResult,
  SaveSnapshot,
  SteamScanSummary,
  StorageMigrationResult,
  StorageStats,
  SyncPatchPolicy,
  SyncVaultReport,
  TargetDirOption,
  TempCacheCleanupResult,
} from "../types/models";

export function extractErrorMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object" && "message" in err) {
    const msg = (err as { message?: unknown }).message;
    if (typeof msg === "string") return msg;
  }
  return "操作失败，请重试";
}

const isBrowserPreview =
  import.meta.env.DEV &&
  typeof window !== "undefined" &&
  !("__TAURI_INTERNALS__" in window);

const nowSec = Math.floor(Date.now() / 1000);

const previewGames: Game[] = [
  {
    id: "g-senren",
    name: "千恋＊万花 (Senren＊Banka)",
    source: "steam",
    steamAppId: "1144400",
    syncKey: "steam_1144400",
    syncPatchPolicy: "inherit",
    installDir: "D:\\SteamLibrary\\steamapps\\common\\SenrenBanka",
    dirExists: true,
    coverPath: null,
    customSavePaths: ["D:\\SteamLibrary\\steamapps\\common\\SenrenBanka\\savedata"],
    ignoredSavePaths: [],
    customLaunchPath: "",
    customLaunchArgs: "",
    hasAntiCheat: false,
    hidden: false,
    inWorkspace: true,
    groupName: "Galgame",
    createdAt: nowSec - 86400 * 5,
    patchCount: 2,
    enabledPatchCount: 1,
    snapshotCount: 2,
  },
  {
    id: "g-cp2077",
    name: "Cyberpunk 2077",
    source: "steam",
    steamAppId: "1091500",
    syncKey: "steam_1091500",
    syncPatchPolicy: "inherit",
    installDir: "D:\\SteamLibrary\\steamapps\\common\\Cyberpunk 2077",
    dirExists: true,
    coverPath: null,
    customSavePaths: [],
    ignoredSavePaths: [],
    customLaunchPath: "",
    customLaunchArgs: "",
    hasAntiCheat: false,
    hidden: false,
    inWorkspace: true,
    groupName: "开放世界",
    createdAt: nowSec - 86400 * 12,
    patchCount: 1,
    enabledPatchCount: 0,
    snapshotCount: 1,
  },
  {
    id: "g-local",
    name: "魔女的夜宴 (Sabbat of the Witch)",
    source: "manual",
    steamAppId: null,
    syncKey: "custom_sabbat_g_local",
    syncPatchPolicy: "inherit",
    installDir: "F:\\Games\\SabbatOfTheWitch",
    dirExists: true,
    coverPath: null,
    customSavePaths: ["F:\\Games\\SabbatOfTheWitch\\savedata"],
    ignoredSavePaths: [],
    customLaunchPath: "",
    customLaunchArgs: "",
    hasAntiCheat: false,
    hidden: false,
    inWorkspace: false,
    groupName: "",
    createdAt: nowSec - 86400 * 2,
    patchCount: 0,
    enabledPatchCount: 0,
    snapshotCount: 0,
  },
  {
    id: "g-lossless",
    name: "Lossless Scaling",
    source: "steam",
    steamAppId: "993090",
    syncKey: "steam_993090",
    syncPatchPolicy: "inherit",
    installDir: "D:\\SteamLibrary\\steamapps\\common\\Lossless Scaling",
    dirExists: true,
    coverPath: null,
    customSavePaths: [],
    ignoredSavePaths: [],
    customLaunchPath: "",
    customLaunchArgs: "",
    hasAntiCheat: false,
    hidden: false,
    inWorkspace: false,
    groupName: "",
    createdAt: nowSec - 86400 * 20,
    patchCount: 0,
    enabledPatchCount: 0,
    snapshotCount: 0,
  },
];

let previewGameGroups: GameGroup[] = [
  {
    id: "grp-galgame",
    name: "Galgame",
    sortOrder: 0,
    createdAt: nowSec - 86400 * 10,
  },
  {
    id: "grp-openworld",
    name: "开放世界",
    sortOrder: 1,
    createdAt: nowSec - 86400 * 9,
  },
];

let previewPatches: Patch[] = [
  {
    id: "p-adult",
    gameId: "g-senren",
    name: "官方完整内容补丁 (adult.xp3)",
    version: "1.0",
    notes: "Steam 版专用无残留补丁包",
    category: "patch",
    storageDir: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\repo\\patches\\p-adult",
    enabled: true,
    enableOrder: 1,
    fileCount: 2,
    totalBytes: 428_510_208,
    createdAt: nowSec - 7200,
    enabledAt: nowSec - 3600,
  },
  {
    id: "p-ui-hd",
    gameId: "g-senren",
    name: "字体与高分屏 UI 优化补丁",
    version: "1.2",
    notes: "替换为思源黑体并修正 4K 缩放",
    category: "patch",
    storageDir: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\repo\\patches\\p-ui-hd",
    enabled: false,
    enableOrder: null,
    fileCount: 14,
    totalBytes: 18_420_000,
    createdAt: nowSec - 3600,
    enabledAt: null,
  },
  {
    id: "p-cet",
    gameId: "g-cp2077",
    name: "Cyber Engine Tweaks",
    version: "1.34.0",
    notes: "核心前置框架",
    category: "mod",
    storageDir: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\repo\\patches\\p-cet",
    enabled: false,
    enableOrder: null,
    fileCount: 8,
    totalBytes: 12_540_000,
    createdAt: nowSec - 86400,
    enabledAt: null,
  },
];

let previewSnapshots: SaveSnapshot[] = [
  {
    id: "s-1",
    gameId: "g-senren",
    gameName: "千恋＊万花 (Senren＊Banka)",
    engine: "custom",
    label: "芳乃线通线前存档",
    backupPath: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\saves\\custom\\20261211_1400.zip",
    fileCount: 12,
    totalBytes: 2_450_000,
    createdAt: nowSec - 5400,
  },
  {
    id: "s-2",
    gameId: "g-senren",
    gameName: "千恋＊万花 (Senren＊Banka)",
    engine: "custom",
    label: "初始存档归档",
    backupPath: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\saves\\custom\\20261210_1000.zip",
    fileCount: 8,
    totalBytes: 1_820_000,
    createdAt: nowSec - 86400,
  },
  {
    id: "s-3",
    gameId: "g-cp2077",
    gameName: "Cyberpunk 2077",
    engine: "custom",
    label: "狗镇前主线备份",
    backupPath: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\saves\\custom\\20261209_1800.zip",
    fileCount: 24,
    totalBytes: 48_200_000,
    createdAt: nowSec - 172800,
  },
];

let previewSettings: AppSettings = {
  patchRepoRoot: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\repo",
  saveBackupRoot: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\saves",
  steamPathOverride: "",
  theme: "modvault-light",
  autoStart: false,
  closeAction: "exit",
  afterLaunchAction: "keep",
  autoScanSteamOnStartup: false,
  autoBackupEnabled: false,
  autoBackupWhileRunning: true,
  autoBackupIntervalMinutes: 30,
  autoBackupOnGameExit: true,
  autoBackupMaxKeep: 10,
  autoCheckUpdates: true,
  syncVaultEnabled: false,
  syncVaultPath: "",
  syncDeviceId: "preview-device-1",
  syncDeviceName: "预览设备",
  syncPatchesEnabled: true,
  syncPatchMaxMb: 500,
  syncMode: "local",
  syncWebdavUrl: "",
  syncWebdavUsername: "",
  syncWebdavPassword: "",
};

const previewRunningGameIds = new Set<string>();

function prunePreviewEmptyGroups(): number {
  const before = previewGameGroups.length;
  previewGameGroups = previewGameGroups.filter((grp) => {
    const grpLower = grp.name.trim().toLowerCase();
    return previewGames.some(
      (g) =>
        g.inWorkspace &&
        !g.hidden &&
        g.groupName.trim().toLowerCase() === grpLower,
    );
  });
  return before - previewGameGroups.length;
}

function ensurePreviewGroupForGame(g: Game): void {
  const clean = g.groupName.trim();
  if (!g.inWorkspace || g.hidden || !clean) return;
  const exists = previewGameGroups.some(
    (grp) => grp.name.trim().toLowerCase() === clean.toLowerCase(),
  );
  if (!exists) {
    const nextOrder =
      previewGameGroups.reduce((m, x) => Math.max(m, x.sortOrder), -1) + 1;
    previewGameGroups.push({
      id: `grp-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name: clean,
      sortOrder: nextOrder,
      createdAt: Math.floor(Date.now() / 1000),
    });
  }
}

function call<T>(cmd: string, args: Record<string, unknown> | undefined, mockFn: () => T | Promise<T>): Promise<T> {
  if (isBrowserPreview) {
    return Promise.resolve(mockFn());
  }
  return invoke<T>(cmd, args);
}

export const api = {
  openInExplorer: (path: string, select = false) =>
    call<void>("open_in_explorer", { path, select }, () => {}),

  openFolderAndSelectItems: (folder: string, itemPaths: string[]) =>
    call<void>("open_folder_and_select_items", { folder, itemPaths }, () => {}),

  listGames: () =>
    call<Game[]>("list_games", undefined, () =>
      previewGames.map((g) => ({
        ...g,
        patchCount: previewPatches.filter((p) => p.gameId === g.id).length,
        enabledPatchCount: previewPatches.filter((p) => p.gameId === g.id && p.enabled).length,
        snapshotCount: previewSnapshots.filter((s) => s.gameId === g.id).length,
      })),
    ),

  scanSteamLibrary: () =>
    call<SteamScanSummary>("scan_steam_library", undefined, () => ({
      steamRoot: "C:\\Program Files (x86)\\Steam",
      added: 0,
      updated: 2,
      total: 2,
    })),

  addManualGame: (input: {
    name: string;
    installDir: string;
    customSavePaths?: string[];
    coverPath?: string | null;
  }) =>
    call<Game>("add_manual_game", { input }, () => {
      const normKey = input.installDir
        .trim()
        .replace(/\//g, "\\")
        .replace(/\\+$/, "")
        .toLowerCase();
      const existing = previewGames.find(
        (x) =>
          x.installDir
            .trim()
            .replace(/\//g, "\\")
            .replace(/\\+$/, "")
            .toLowerCase() === normKey,
      );
      if (existing) {
        existing.name = input.name.trim() || existing.name;
        existing.inWorkspace = true;
        existing.hidden = false;
        if (input.coverPath) existing.coverPath = input.coverPath;
        if (existing.customSavePaths.length === 0 && input.customSavePaths?.length) {
          existing.customSavePaths = [...input.customSavePaths];
        }
        ensurePreviewGroupForGame(existing);
        return { ...existing };
      }
      const g: Game = {
        id: `g-${Date.now()}`,
        name: input.name,
        source: "manual",
        steamAppId: null,
        syncKey: `manual_${Date.now()}`,
        syncPatchPolicy: "inherit",
        installDir: input.installDir,
        dirExists: true,
        coverPath: input.coverPath ?? null,
        customSavePaths: input.customSavePaths ?? [],
        ignoredSavePaths: [],
        customLaunchPath: "",
        customLaunchArgs: "",
        hasAntiCheat: false,
        hidden: false,
        inWorkspace: true,
        groupName: "",
        createdAt: Math.floor(Date.now() / 1000),
        patchCount: 0,
        enabledPatchCount: 0,
        snapshotCount: 0,
      };
      previewGames.push(g);
      return g;
    }),

  deleteGame: (gameId: string) =>
    call<void>("delete_game", { gameId }, () => {
      const idx = previewGames.findIndex((g) => g.id === gameId);
      if (idx >= 0) previewGames.splice(idx, 1);
      prunePreviewEmptyGroups();
    }),

  renameGame: (gameId: string, name: string) =>
    call<Game>("rename_game", { gameId, name }, () => {
      const trimmed = name.trim();
      const g = previewGames.find((x) => x.id === gameId);
      if (!g) throw new Error("找不到该游戏");
      g.name = trimmed;
      return { ...g };
    }),

  relocateGameInstallDir: (gameId: string, newInstallDir: string) =>
    call<Game>("relocate_game_install_dir", { gameId, newInstallDir }, () => {
      const trimmed = newInstallDir.trim();
      const g = previewGames.find((x) => x.id === gameId);
      if (!g) throw new Error("找不到该游戏");
      g.installDir = trimmed;
      g.dirExists = true;
      return { ...g };
    }),

  updateGameSaveConfig: (gameId: string, customSavePaths: string[]) =>
    call<Game>(
      "update_game_save_config",
      { gameId, customSavePaths },
      () => {
        const g = previewGames.find((x) => x.id === gameId)!;
        g.customSavePaths = customSavePaths.slice(0, 1);
        return { ...g };
      },
    ),

  updateGameIgnoredSavePaths: (gameId: string, ignoredSavePaths: string[]) =>
    call<Game>(
      "update_game_ignored_save_paths",
      { gameId, ignoredSavePaths },
      () => {
        const g = previewGames.find((x) => x.id === gameId)!;
        g.ignoredSavePaths = [...ignoredSavePaths];
        return { ...g };
      },
    ),

  updateGameLaunchConfig: (
    gameId: string,
    customLaunchPath: string,
    customLaunchArgs: string,
  ) =>
    call<Game>(
      "update_game_launch_config",
      { gameId, customLaunchPath, customLaunchArgs },
      () => {
        const g = previewGames.find((x) => x.id === gameId)!;
        g.customLaunchPath = customLaunchPath;
        g.customLaunchArgs = customLaunchArgs;
        return { ...g };
      },
    ),

  setGameWorkspace: (gameId: string, inWorkspace: boolean) =>
    call<Game>("set_game_workspace", { gameId, inWorkspace }, () => {
      const g = previewGames.find((x) => x.id === gameId)!;
      g.inWorkspace = inWorkspace;
      if (inWorkspace) {
        g.hidden = false;
        ensurePreviewGroupForGame(g);
      } else {
        prunePreviewEmptyGroups();
      }
      return { ...g };
    }),

  listGameGroups: () =>
    call<GameGroup[]>("list_game_groups", undefined, () =>
      [...previewGameGroups].sort((a, b) => compareByInitial(a.name, b.name)),
    ),

  createGameGroup: (name: string) =>
    call<GameGroup>("create_game_group", { name }, () => {
      const clean = name.trim();
      if (!clean) throw new Error("分组名称不能为空");
      if (
        previewGameGroups.some(
          (grp) => grp.name.toLowerCase() === clean.toLowerCase(),
        )
      ) {
        throw new Error("分组名称已存在");
      }
      const nextOrder =
        previewGameGroups.reduce((m, x) => Math.max(m, x.sortOrder), -1) + 1;
      const created: GameGroup = {
        id: `grp-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
        name: clean,
        sortOrder: nextOrder,
        createdAt: Math.floor(Date.now() / 1000),
      };
      previewGameGroups.push(created);
      return { ...created };
    }),

  renameGameGroup: (groupId: string, newName: string) =>
    call<GameGroup>("rename_game_group", { groupId, newName }, () => {
      const clean = newName.trim();
      if (!clean) throw new Error("分组名称不能为空");
      const target = previewGameGroups.find((grp) => grp.id === groupId);
      if (!target) throw new Error("未找到分组");
      if (
        previewGameGroups.some(
          (grp) =>
            grp.id !== groupId &&
            grp.name.toLowerCase() === clean.toLowerCase(),
        )
      ) {
        throw new Error("分组名称已存在");
      }
      const oldLower = target.name.toLowerCase();
      target.name = clean;
      for (const g of previewGames) {
        if (g.groupName.trim().toLowerCase() === oldLower) {
          g.groupName = clean;
        }
      }
      return { ...target };
    }),

  deleteGameGroup: (groupId: string) =>
    call<void>("delete_game_group", { groupId }, () => {
      const idx = previewGameGroups.findIndex((grp) => grp.id === groupId);
      if (idx < 0) return;
      const [removed] = previewGameGroups.splice(idx, 1);
      const oldLower = removed.name.toLowerCase();
      for (const g of previewGames) {
        if (g.groupName.trim().toLowerCase() === oldLower) {
          g.groupName = "";
        }
      }
    }),

  pruneEmptyGameGroups: () =>
    call<number>("prune_empty_game_groups", undefined, () =>
      prunePreviewEmptyGroups(),
    ),

  setGameGroup: (gameId: string, groupName: string, pruneEmpty = true) =>
    call<Game>("set_game_group", { gameId, groupName, pruneEmpty }, () => {
      const g = previewGames.find((x) => x.id === gameId)!;
      const clean = groupName.trim();
      if (!clean) {
        g.groupName = "";
        if (pruneEmpty) prunePreviewEmptyGroups();
        return { ...g };
      }
      let existing = previewGameGroups.find(
        (grp) => grp.name.toLowerCase() === clean.toLowerCase(),
      );
      if (!existing) {
        const nextOrder =
          previewGameGroups.reduce((m, x) => Math.max(m, x.sortOrder), -1) + 1;
        existing = {
          id: `grp-${Date.now()}`,
          name: clean,
          sortOrder: nextOrder,
          createdAt: Math.floor(Date.now() / 1000),
        };
        previewGameGroups.push(existing);
      }
      g.groupName = existing.name;
      if (pruneEmpty) prunePreviewEmptyGroups();
      return { ...g };
    }),

  updateGameCover: (gameId: string, imagePath: string | null) =>
    call<Game>("update_game_cover", { gameId, imagePath }, () => {
      const g = previewGames.find((x) => x.id === gameId)!;
      g.coverPath = imagePath && imagePath.trim() ? imagePath.trim() : null;
      return { ...g };
    }),

  toggleGameHidden: (gameId: string, hidden: boolean) =>
    call<Game>("toggle_game_hidden", { gameId, hidden }, () => {
      const g = previewGames.find((x) => x.id === gameId)!;
      g.hidden = hidden;
      if (hidden) {
        prunePreviewEmptyGroups();
      } else {
        ensurePreviewGroupForGame(g);
      }
      return { ...g };
    }),

  detectLaunchCandidates: (gameId: string) =>
    call<LaunchCandidate[]>("detect_launch_candidates", { gameId }, () => []),

  launchGame: (gameId: string, mode: "auto" | "steam" | "custom" | "direct") =>
    call<string>("launch_game", { gameId, mode }, () => {
      previewRunningGameIds.add(gameId);
      const g = previewGames.find((x) => x.id === gameId);
      return `已启动「${g?.name ?? gameId}」（${mode}）`;
    }),

  listRunningGames: () =>
    call<string[]>("list_running_games", undefined, () =>
      Array.from(previewRunningGameIds),
    ),

  stopGame: (gameId: string) =>
    call<number>("stop_game", { gameId }, () =>
      previewRunningGameIds.delete(gameId) ? 1 : 0,
    ),

  listPatches: (gameId: string) =>
    call<Patch[]>("list_patches", { gameId }, () =>
      previewPatches.filter((p) => p.gameId === gameId),
    ),

  inspectPatchSource: (sourcePath: string, gameId?: string) =>
    call<InspectPatchResult>(
      "inspect_patch_source",
      { sourcePath, gameId: gameId ?? null },
      () => ({
        sourcePath,
        sourceKind: "zip",
        suggestedName: "预览补丁",
        suggestedVersion: "",
        detectedRootFolder: "PatchRoot",
        suggestedStripRoot: true,
        suggestedTargetSubdir: gameId === "g-cp2077" ? "archive/pc/mod" : "",
        suggestedCategory: gameId === "g-senren" ? "patch" : "mod",
        alignmentReason:
          gameId === "g-cp2077" ? "自动对齐归档目录 (archive/pc/mod/)" : null,
        targetDirOptions:
          gameId === "g-cp2077"
            ? [
                { relPath: "", label: "游戏根目录" },
                { relPath: "bin/x64", label: "bin/x64 (主程序)" },
                { relPath: "archive/pc/mod", label: "archive/pc/mod" },
              ]
            : [{ relPath: "", label: "游戏根目录" }],
        fileCount: 1,
        totalBytes: 1024,
        files: [{ relPath: "PatchRoot/adult.xp3", sizeBytes: 1024 }],
      }),
    ),

  prepareExeCapture: (gameId: string, exePath: string) =>
    call<ExeCaptureSession>(
      "prepare_exe_capture",
      { gameId, exePath },
      () => {
        const g = previewGames.find((x) => x.id === gameId);
        const exeName = exePath.split(/[/\\]/).pop() || "patch.exe";
        return {
          sessionId: `cap-${Date.now()}`,
          exePath,
          exeName,
          suggestedName: exeName.replace(/\.exe$/i, ""),
          suggestedVersion: "",
          installDir: g?.installDir ?? "D:\\Games\\Demo",
          mirroredOriginals: true,
          gameDirBytes: 460 * 1024 * 1024,
        };
      },
    ),

  cancelExePrepare: (gameId: string) =>
    call<void>("cancel_exe_prepare", { gameId }, () => undefined),

  launchAndWaitExeInstaller: (sessionId: string) =>
    call<ExeInstallerWaitResult>(
      "launch_and_wait_exe_installer",
      { sessionId },
      () => ({
        exited: true,
        hasChanges: false,
        addedFiles: 0,
        modifiedFiles: 0,
        totalBytes: 0,
      }),
    ),

  scanExeCapture: (sessionId: string) =>
    call<ExeCaptureStatus>(
      "scan_exe_capture",
      { sessionId },
      () => ({ addedFiles: 0, modifiedFiles: 0, totalBytes: 0 }),
    ),

  finalizeExeCapture: (input: {
    sessionId: string;
    name: string;
    version: string;
    notes: string;
    category: PatchCategory;
  }) =>
    call<FinalizeExeCaptureResult>("finalize_exe_capture", input, () => {
      const p: Patch = {
        id: `p-${Date.now()}`,
        gameId: previewGames[0].id,
        name: input.name,
        version: input.version,
        notes: input.notes,
        category: input.category,
        storageDir: "",
        enabled: true,
        enableOrder: 1,
        fileCount: 1,
        totalBytes: 1024,
        createdAt: Math.floor(Date.now() / 1000),
        enabledAt: Math.floor(Date.now() / 1000),
      };
      previewPatches.push(p);
      return {
        patch: p,
        addedFiles: 1,
        modifiedFiles: 0,
        backedUpOriginals: 0,
        cleanedJunkEntries: 0,
      };
    }),

  cancelExeCapture: (sessionId: string) =>
    call<void>("cancel_exe_capture", { sessionId }, () => undefined),

  importPatch: (input: {
    gameId: string;
    sourcePath: string;
    name: string;
    version?: string;
    notes?: string;
    stripRoot: boolean;
    targetSubdir?: string;
    category?: PatchCategory;
  }) =>
    call<Patch>("import_patch", { input }, () => {
      const p: Patch = {
        id: `p-${Date.now()}`,
        gameId: input.gameId,
        name: input.name,
        version: input.version ?? "",
        notes: input.notes ?? "",
        category: input.category ?? "mod",
        storageDir: "",
        enabled: false,
        enableOrder: null,
        fileCount: 1,
        totalBytes: 1024,
        createdAt: Math.floor(Date.now() / 1000),
        enabledAt: null,
      };
      previewPatches.push(p);
      return p;
    }),

  checkPatchConflicts: (patchId: string) =>
    call<ConflictItem[]>("check_patch_conflicts", { patchId }, () => []),

  enablePatch: (patchId: string, _forceOverride: boolean) =>
    call<EnablePatchResult>(
      "enable_patch",
      { patchId, forceOverride: _forceOverride },
      () => {
        const p = previewPatches.find((x) => x.id === patchId);
        if (p) {
          p.enabled = true;
          p.enableOrder = 2;
        }
        return {
          applied: true,
          conflicts: [],
          backedUpOriginals: 1,
          deployedFiles: p?.fileCount ?? 1,
        };
      },
    ),

  disablePatch: (patchId: string) =>
    call<DisablePatchResult>("disable_patch", { patchId }, () => {
      const p = previewPatches.find((x) => x.id === patchId);
      if (p) {
        p.enabled = false;
        p.enableOrder = null;
      }
      return {
        removedFiles: 1,
        restoredOriginals: 1,
        restoredFromLowerPatch: 0,
      };
    }),

  deletePatch: (patchId: string) =>
    call<void>("delete_patch", { patchId }, () => {
      previewPatches = previewPatches.filter((p) => p.id !== patchId);
    }),

  updatePatchCategory: (patchId: string, category: PatchCategory) =>
    call<Patch>("update_patch_category", { patchId, category }, () => {
      const p = previewPatches.find((x) => x.id === patchId)!;
      p.category = category;
      return { ...p };
    }),

  updatePatchMetadata: (
    patchId: string,
    name: string,
    version: string,
    notes: string,
  ) =>
    call<Patch>(
      "update_patch_metadata",
      { patchId, name, version, notes },
      () => {
        const p = previewPatches.find((x) => x.id === patchId)!;
        p.name = name.trim();
        p.version = version.trim();
        p.notes = notes.trim();
        return { ...p };
      },
    ),

  listGameTargetDirOptions: (gameId: string) =>
    call<TargetDirOption[]>(
      "list_game_target_dir_options",
      { gameId },
      () => [{ relPath: "", label: "游戏根目录" }],
    ),

  relocatePatch: (patchId: string, targetSubdir: string) =>
    call<RelocatePatchResult>(
      "relocate_patch",
      { patchId, targetSubdir },
      () => {
        const p = previewPatches.find((x) => x.id === patchId)!;
        return {
          patch: { ...p },
          reenabled: p.enabled,
          conflicts: [],
          deployedFiles: p.enabled ? p.fileCount : 0,
        };
      },
    ),

  listPatchFiles: (patchId: string) =>
    call<PatchFileDetail[]>("list_patch_files", { patchId }, () => {
      const p = previewPatches.find((x) => x.id === patchId);
      if (!p) return [];
      const st = p.enabled ? "deployed" : "inactive";
      if (p.id === "p-adult") {
        return [
          {
            relPath: "adult.xp3",
            sizeBytes: 428_000_000,
            hasOriginalBackup: false,
            status: st,
            deployedAbsPath: "D:\\SteamLibrary\\steamapps\\common\\SenrenBanka\\adult.xp3",
          },
          {
            relPath: "data.xp3",
            sizeBytes: 510_208,
            hasOriginalBackup: true,
            status: st,
            deployedAbsPath: "D:\\SteamLibrary\\steamapps\\common\\SenrenBanka\\data.xp3",
          },
        ];
      }
      return [
        {
          relPath: `${p.name}.dll`,
          sizeBytes: Math.max(1024, Math.floor(p.totalBytes / Math.max(1, p.fileCount))),
          hasOriginalBackup: false,
          status: st,
          deployedAbsPath: `D:\\SteamLibrary\\steamapps\\common\\Demo\\${p.name}.dll`,
        },
      ];
    }),

  verifyGamePatches: (gameId: string) =>
    call<IntegrityReport>("verify_game_patches", { gameId }, () => ({
      checkedFiles: 2,
      healthyFiles: 2,
      issues: [],
    })),

  redeployGamePatches: (gameId: string) =>
    call<number>("redeploy_game_patches", { gameId }, () => 0),

  getDirectoryAudit: (gameId: string) =>
    call<DirectoryAuditEntry[]>("get_directory_audit", { gameId }, () =>
      gameId === "g-senren"
        ? [
            {
              relPath: "adult.xp3",
              ownerPatchId: "p-adult",
              ownerPatchName: "官方完整内容补丁 (adult.xp3)",
              hasOriginalBackup: false,
              sizeBytes: 428_000_000,
              status: "ok",
            },
            {
              relPath: "data.xp3",
              ownerPatchId: "p-adult",
              ownerPatchName: "官方完整内容补丁 (adult.xp3)",
              hasOriginalBackup: true,
              sizeBytes: 510_208,
              status: "ok",
            },
          ]
        : [],
    ),

  suggestCustomSavePaths: (installDir: string) =>
    call<CustomSaveSuggestion[]>(
      "suggest_custom_save_paths",
      { installDir },
      () => [],
    ),

  scanLiveSaves: (gameId: string) =>
    call<LiveSaveScanResult>("scan_live_saves", { gameId }, () => {
      const g = previewGames.find((x) => x.id === gameId);
      if (!g) {
        return { roots: [], files: [], totalFiles: 0, totalBytes: 0 };
      }
      const norm = (raw: string) =>
        raw.trim().replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
      const ignoredSet = new Set((g.ignoredSavePaths ?? []).map(norm));
      const filterResult = (res: LiveSaveScanResult): LiveSaveScanResult => {
        if (g.customSavePaths.length > 0 || ignoredSet.size === 0) return res;
        const roots = res.roots.filter((r) => {
          const rk = norm(r.path);
          for (const ig of ignoredSet) {
            if (rk === ig || rk.startsWith(`${ig}\\`)) return false;
          }
          return true;
        });
        const keptRoots = new Set(roots.map((r) => norm(r.path)));
        const files = res.files.filter((f) => keptRoots.has(norm(f.rootPath)));
        return {
          roots,
          files,
          totalFiles: files.length,
          totalBytes: files.reduce((sum, f) => sum + f.bytes, 0),
        };
      };
      if (g.id === "g-senren") {
        const rootSteam = "D:\\Steam\\userdata\\88421019\\1144400\\remote";
        const rootGame = "D:\\SteamLibrary\\steamapps\\common\\SenrenBanka\\savedata";
        return filterResult({
          roots: [
            {
              path: rootGame,
              source: "custom",
              label: "自定义存档目录",
              fileCount: 2,
              totalBytes: 1_280_400,
              lastModified: nowSec - 3200,
            },
            {
              path: rootSteam,
              source: "steam_userdata",
              label: "Steam 云存档 (UID 88421019)",
              fileCount: 3,
              totalBytes: 412_800,
              lastModified: nowSec - 1800,
            },
          ],
          files: [
            {
              path: `${rootSteam}\\data01.sav`,
              name: "data01.sav",
              rootPath: rootSteam,
              rootLabel: "Steam 云存档 (UID 88421019)",
              bytes: 184_320,
              modifiedAt: nowSec - 1800,
            },
            {
              path: `${rootSteam}\\data02.sav`,
              name: "data02.sav",
              rootPath: rootSteam,
              rootLabel: "Steam 云存档 (UID 88421019)",
              bytes: 162_400,
              modifiedAt: nowSec - 2400,
            },
            {
              path: `${rootGame}\\global.dat`,
              name: "global.dat",
              rootPath: rootGame,
              rootLabel: "自定义存档目录",
              bytes: 892_400,
              modifiedAt: nowSec - 3200,
            },
            {
              path: `${rootGame}\\quick01.sav`,
              name: "quick01.sav",
              rootPath: rootGame,
              rootLabel: "自定义存档目录",
              bytes: 388_000,
              modifiedAt: nowSec - 5400,
            },
            {
              path: `${rootSteam}\\config.ini`,
              name: "config.ini",
              rootPath: rootSteam,
              rootLabel: "Steam 云存档 (UID 88421019)",
              bytes: 66_080,
              modifiedAt: nowSec - 7200,
            },
          ],
          totalFiles: 5,
          totalBytes: 1_693_200,
        });
      }
      if (g.id === "g-cp2077") {
        const rootSys = "C:\\Users\\demo\\Saved Games\\CD Projekt Red\\Cyberpunk 2077";
        return filterResult({
          roots: [
            {
              path: rootSys,
              source: "system_documents",
              label: "保存的游戏 / CD Projekt Red/Cyberpunk 2077",
              fileCount: 2,
              totalBytes: 14_250_000,
              lastModified: nowSec - 9400,
            },
          ],
          files: [
            {
              path: `${rootSys}\\AutoSave-0\\sav.dat`,
              name: "AutoSave-0/sav.dat",
              rootPath: rootSys,
              rootLabel: "保存的游戏 / CD Projekt Red/Cyberpunk 2077",
              bytes: 7_420_000,
              modifiedAt: nowSec - 9400,
            },
            {
              path: `${rootSys}\\ManualSave-3\\sav.dat`,
              name: "ManualSave-3/sav.dat",
              rootPath: rootSys,
              rootLabel: "保存的游戏 / CD Projekt Red/Cyberpunk 2077",
              bytes: 6_830_000,
              modifiedAt: nowSec - 42000,
            },
          ],
          totalFiles: 2,
          totalBytes: 14_250_000,
        });
      }
      return { roots: [], files: [], totalFiles: 0, totalBytes: 0 };
    }),

  createCustomSnapshot: (
    gameId: string,
    label: string,
    fallbackPaths?: string[],
    selectedFiles?: string[],
  ) =>
    call<SaveSnapshot>(
      "create_custom_snapshot",
      {
        gameId,
        label,
        fallbackPaths: fallbackPaths ?? null,
        selectedFiles:
          selectedFiles && selectedFiles.length > 0 ? selectedFiles : null,
      },
      () => {
        const g = previewGames.find((x) => x.id === gameId);
        const fileCount =
          selectedFiles && selectedFiles.length > 0 ? selectedFiles.length : 5;
        const s: SaveSnapshot = {
          id: `s-${Date.now()}`,
          gameId,
          gameName: g?.name ?? null,
          engine: "custom",
          label: label.trim() || "手动快照",
          backupPath:
            "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\saves\\custom\\snapshot.zip",
          fileCount,
          totalBytes: fileCount * 338_640,
          createdAt: Math.floor(Date.now() / 1000),
        };
        previewSnapshots.unshift(s);
        return s;
      },
    ),

  restoreCustomSnapshot: (snapshotId: string) =>
    call<RestoreResult>("restore_custom_snapshot", { snapshotId }, () => ({
      restoredFiles: 12,
      safetyBackupPath: "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\saves\\safety.zip",
    })),

  importExternalSaveSnapshot: (input: {
    gameId: string;
    sourcePath: string;
    targetSaveDir: string;
    label: string;
    applyNow: boolean;
  }) =>
    call<ImportSaveSnapshotResult>(
      "import_external_save_snapshot",
      { input },
      () => {
        const g = previewGames.find((x) => x.id === input.gameId);
        const now = Math.floor(Date.now() / 1000);
        const snapshot: SaveSnapshot = {
          id: `s-${Date.now() + 1}`,
          gameId: input.gameId,
          gameName: g?.name ?? null,
          engine: "custom",
          label: input.label.trim() || "导入快照",
          backupPath:
            "C:\\Users\\demo\\AppData\\Roaming\\ModVault\\saves\\custom\\imported.zip",
          fileCount: 6,
          totalBytes: 2_048_000,
          createdAt: now + 1,
        };
        previewSnapshots.unshift(snapshot);
        return {
          snapshot,
          preApplyBackup: null,
          appliedFiles: input.applyNow ? 6 : 0,
          patchedSteamId: false,
        };
      },
    ),

  listSaveSnapshots: (gameId: string) =>
    call<SaveSnapshot[]>("list_save_snapshots", { gameId }, () =>
      previewSnapshots.filter((s) => s.gameId === gameId),
    ),

  listAllSaveSnapshots: () =>
    call<SaveSnapshot[]>("list_all_save_snapshots", undefined, () => [
      ...previewSnapshots,
    ]),

  deleteSaveSnapshot: (snapshotId: string) =>
    call<void>("delete_save_snapshot", { snapshotId }, () => {
      previewSnapshots = previewSnapshots.filter((s) => s.id !== snapshotId);
    }),

  updateSaveSnapshotLabel: (snapshotId: string, label: string) =>
    call<SaveSnapshot>("update_save_snapshot_label", { snapshotId, label }, () => {
      const trimmed = label.trim() || "未命名快照";
      let updated: SaveSnapshot | undefined;
      previewSnapshots = previewSnapshots.map((s) => {
        if (s.id !== snapshotId) return s;
        updated = { ...s, label: trimmed };
        return updated;
      });
      if (!updated) {
        throw new Error(`未找到存档快照: ${snapshotId}`);
      }
      return updated;
    }),

  cleanupTempCache: (includeSafetyBackups = false) =>
    call<TempCacheCleanupResult>(
      "cleanup_temp_cache",
      { includeSafetyBackups },
      () => ({
        removedEntries: 0,
        freedBytes: 0,
      }),
    ),

  deduplicateRepoHardlinks: () =>
    call<HardlinkDedupResult>("deduplicate_repo_hardlinks", undefined, () => ({
      linkedFiles: 0,
      alreadyLinked: 0,
      skippedFiles: 0,
      freedBytes: 0,
    })),

  purgeGameArchives: (
    gameId: string,
    deletePatches: boolean,
    deleteSnapshots: boolean,
  ) =>
    call<PurgeGameArchivesResult>(
      "purge_game_archives",
      { gameId, deletePatches, deleteSnapshots },
      () => {
        let deletedPatches = 0;
        let deletedSnapshots = 0;
        let freedBytes = 0;
        if (deletePatches) {
          for (const p of previewPatches) {
            if (p.gameId === gameId) {
              deletedPatches += 1;
              freedBytes += p.totalBytes;
            }
          }
          previewPatches = previewPatches.filter((p) => p.gameId !== gameId);
        }
        if (deleteSnapshots) {
          for (const s of previewSnapshots) {
            if (s.gameId === gameId) {
              deletedSnapshots += 1;
              freedBytes += s.totalBytes;
            }
          }
          previewSnapshots = previewSnapshots.filter((s) => s.gameId !== gameId);
        }
        const remPatches = previewPatches.some((p) => p.gameId === gameId);
        const remSnaps = previewSnapshots.some((s) => s.gameId === gameId);
        const idx = previewGames.findIndex((g) => g.id === gameId);
        let gameRemoved = false;
        if (idx >= 0) {
          const g = previewGames[idx];
          if (!remPatches && !remSnaps && !g.dirExists) {
            previewGames.splice(idx, 1);
            prunePreviewEmptyGroups();
            gameRemoved = true;
          } else {
            previewGames[idx] = {
              ...g,
              patchCount: deletePatches ? 0 : g.patchCount,
              enabledPatchCount: deletePatches ? 0 : g.enabledPatchCount,
              snapshotCount: deleteSnapshots ? 0 : g.snapshotCount,
            };
          }
        }
        return {
          deletedPatches,
          deletedSnapshots,
          freedBytes,
          gameRemoved,
        };
      },
    ),

  prepareUninstall: (gameId: string, options: CleanupOptions) =>
    call<CleanupReport>("prepare_uninstall", { gameId, options }, () => {
      const g = previewGames.find((x) => x.id === gameId);
      const activeCount = previewPatches.filter(
        (p) => p.gameId === gameId && p.enabled,
      ).length;
      previewPatches = previewPatches.map((p) =>
        p.gameId === gameId ? { ...p, enabled: false, enableOrder: null } : p,
      );
      let deletedPatches = 0;
      let deletedSnapshots = 0;
      let freedBytes = 0;
      if (options.deletePatches) {
        const toDel = previewPatches.filter((p) => p.gameId === gameId);
        deletedPatches = toDel.length;
        freedBytes += toDel.reduce((acc, p) => acc + p.totalBytes, 0);
        previewPatches = previewPatches.filter((p) => p.gameId !== gameId);
      }
      if (options.deleteSnapshots && !options.backupSaves) {
        const toDel = previewSnapshots.filter((s) => s.gameId === gameId);
        deletedSnapshots = toDel.length;
        freedBytes += toDel.reduce((acc, s) => acc + s.totalBytes, 0);
        previewSnapshots = previewSnapshots.filter((s) => s.gameId !== gameId);
      }
      previewGames.forEach((item, idx) => {
        if (item.id === gameId) {
          previewGames[idx] = {
            ...item,
            enabledPatchCount: 0,
            patchCount: previewPatches.filter((p) => p.gameId === gameId).length,
            snapshotCount: previewSnapshots.filter((s) => s.gameId === gameId)
              .length,
          };
        }
      });
      return {
        gameId,
        gameName: g?.name ?? "",
        createdSnapshots: [],
        disabledPatches: activeCount,
        removedFiles: activeCount,
        restoredOriginals: activeCount,
        deletedPatches,
        deletedSnapshots,
        freedBytes,
        remainingEnabledPatches: 0,
        remainingOriginalBackups: 0,
        steamUninstallUrl: g?.steamAppId ? `steam://uninstall/${g.steamAppId}` : null,
      };
    }),

  getSettings: () =>
    call<AppSettings>("get_settings", undefined, () => ({ ...previewSettings })),

  updateSettings: (settings: AppSettings) =>
    call<AppSettings>("update_settings", { settings }, () => {
      previewSettings = { ...settings };
      return { ...previewSettings };
    }),

  getStorageStats: () =>
    call<StorageStats>("get_storage_stats", undefined, () => {
      const saveSnapshotsBytes = previewSnapshots.reduce(
        (acc, s) => acc + s.totalBytes,
        0,
      );
      const saveSafetyBytes = 256 * 1024;
      const saveBackupBytes = saveSnapshotsBytes + saveSafetyBytes;
      const patchesBytes = previewPatches.reduce(
        (acc, p) => acc + p.totalBytes,
        0,
      );
      const originalsBytes = Math.round(patchesBytes * 0.35);
      const tempCacheBytes = 128 * 1024;
      const patchRepoBytes = patchesBytes + originalsBytes + tempCacheBytes;
      const coversBytes = 512 * 1024;
      const databaseBytes = 384 * 1024;
      return {
        appVersion: "0.1.1",
        appDataDir: "C:\\Users\\demo\\AppData\\Roaming\\com.modvault.app",
        patchRepoBytes,
        patchesBytes,
        originalsBytes,
        saveBackupBytes,
        saveSnapshotsBytes,
        saveSafetyBytes,
        coversBytes,
        tempCacheBytes,
        databaseBytes,
        totalBytes:
          patchRepoBytes + saveBackupBytes + databaseBytes + coversBytes,
        crossVolumeRepoWarning: false,
        recommendedRepoDrive: null,
      };
    }),

  getAutoBackupStatus: () =>
    call<AutoBackupStatus>("get_auto_backup_status", undefined, () => ({
      active: previewSettings.autoBackupEnabled,
      monitoredRunningCount: previewRunningGameIds.size,
      lastBackupAt: null,
      lastBackupGame: null,
      lastBackupTrigger: null,
      totalAutoBackupsSession: 0,
    })),

  openAppDataDir: () =>
    call<void>("open_app_data_dir", undefined, () => {}),

  migrateStorageRoot: (
    kind: "patch_repo" | "save_backup",
    newRoot: string,
    moveExisting: boolean,
  ) =>
    call<StorageMigrationResult>(
      "migrate_storage_root",
      { kind, newRoot, moveExisting },
      () => {
        const oldRoot =
          kind === "patch_repo"
            ? previewSettings.patchRepoRoot
            : previewSettings.saveBackupRoot;
        previewSettings = {
          ...previewSettings,
          ...(kind === "patch_repo"
            ? { patchRepoRoot: newRoot }
            : { saveBackupRoot: newRoot }),
        };
        return {
          kind,
          oldRoot,
          newRoot,
          movedFiles: moveExisting ? 4 : 0,
          movedBytes: moveExisting ? 2_048_000 : 0,
          updatedRecords: moveExisting ? 2 : 0,
        };
      },
    ),

  updateGameSyncPatchPolicy: (gameId: string, policy: SyncPatchPolicy) =>
    call<Game>(
      "update_game_sync_patch_policy",
      { gameId, policy },
      () => {
        let updated: Game | undefined;
        previewGames.forEach((g, idx) => {
          if (g.id === gameId) {
            updated = { ...g, syncPatchPolicy: policy };
            previewGames[idx] = updated;
          }
        });
        if (!updated) throw new Error("未找到游戏");
        return updated;
      },
    ),

  exportGameBundle: (input: {
    gameId: string;
    outputPath: string;
    patchIds: string[];
    snapshotIds: string[];
  }) =>
    call<ExportGameBundleResult>("export_game_bundle", { input }, () => ({
      outputPath: input.outputPath,
      patchCount: input.patchIds.length,
      snapshotCount: input.snapshotIds.length,
      totalBytes: 12_400_000,
    })),

  inspectGameBundle: (bundlePath: string) =>
    call<InspectGameBundleResult>("inspect_game_bundle", { bundlePath }, () => ({
      bundlePath,
      schemaVersion: 1,
      exportedAt: Math.floor(Date.now() / 1000) - 300,
      sourceDeviceName: "台式机",
      gameName: previewGames[0].name,
      syncKey: previewGames[0].syncKey,
      steamAppId: previewGames[0].steamAppId,
      matchedGameId: previewGames[0].id,
      matchedGameName: previewGames[0].name,
      patches: previewPatches
        .filter((p) => p.gameId === previewGames[0].id)
        .map((p) => ({
          id: p.id,
          name: p.name,
          version: p.version,
          notes: p.notes,
          category: p.category,
          enabled: p.enabled,
          enableOrder: p.enableOrder,
          fileCount: p.fileCount,
          totalBytes: p.totalBytes,
          contentSha256: `hash-${p.id}`,
          alreadyExists: false,
        })),
      snapshots: previewSnapshots
        .filter((s) => s.gameId === previewGames[0].id)
        .map((s) => ({
          id: s.id,
          label: s.label,
          fileCount: s.fileCount,
          totalBytes: s.totalBytes,
          createdAt: s.createdAt,
          contentFingerprint: `fp-${s.id}`,
          alreadyExists: false,
        })),
      totalBytes: 451_200_208,
    })),

  importGameBundle: (input: {
    bundlePath: string;
    targetGameId: string;
    patchIds: string[];
    snapshotIds: string[];
    applyPatchStates: boolean;
    applyLatestSave: boolean;
  }) =>
    call<ImportGameBundleResult>("import_game_bundle", { input }, () => ({
      importedPatches: input.patchIds.length,
      skippedDuplicatePatches: 0,
      enabledPatches: input.applyPatchStates ? input.patchIds.length : 0,
      importedSnapshots: input.snapshotIds.length,
      skippedDuplicateSnapshots: 0,
      appliedSaveFiles: input.applyLatestSave ? 4 : 0,
    })),

  syncVaultNow: (gameId?: string) =>
    call<SyncVaultReport>("sync_vault_now", { gameId: gameId ?? null }, () => ({
      syncedAt: Math.floor(Date.now() / 1000),
      pushedSaves: 0,
      pulledSaves: 0,
      pushedPatches: 0,
      pulledPatches: 0,
      skippedPatches: 0,
      gameStatuses: [],
    })),

  applyRemoteSyncPlan: (
    gameId: string,
    applySaveSnapshotId: string | null,
    alignPatchStates: boolean,
  ) =>
    call<ApplyRemoteSyncResult>(
      "apply_remote_sync_plan",
      { gameId, applySaveSnapshotId, alignPatchStates },
      () => ({
        appliedSaveFiles: applySaveSnapshotId ? 4 : 0,
        enabledPatches: alignPatchStates ? 1 : 0,
        disabledPatches: 0,
      }),
    ),

  testWebdavConnection: (url: string, username: string, password: string) =>
    call<string>(
      "test_webdav_connection",
      { url, username, password },
      () => {
        if (!url.trim().startsWith("http")) {
          throw new Error("WebDAV 地址格式无效，需以 http:// 或 https:// 开头");
        }
        return "WebDAV 连接成功（预览模拟）";
      },
    ),
};
