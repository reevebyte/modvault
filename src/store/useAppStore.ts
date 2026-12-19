import { create } from "zustand";
import { compareByInitial } from "../lib/format";
import { openExternalUrl } from "../lib/openExternal";
import { api, extractErrorMessage } from "../lib/tauri";
import {
  checkForAppUpdate,
  downloadAndInstallAppUpdate,
  type UpdateCheckState,
} from "../lib/updater";
import type {
  AppSettings,
  AutoBackupStatus,
  Game,
  GameGroup,
  Patch,
  PatchCategory,
  PatchOpProgress,
  SaveSnapshot,
  StorageStats,
  SyncVaultReport,
} from "../types/models";

export type TopView = "library" | "settings";
export type GameTab = "mods" | "patches" | "saves";
export type SettingsSection = "general" | "storage" | "sync" | "about";
export type ThemeMode = "light" | "dark" | "system";

export function normalizeThemeMode(raw?: string): ThemeMode {
  if (raw === "system") return "system";
  if (
    raw === "dark" ||
    raw === "modvault-dark" ||
    raw === "dim" ||
    raw === "dracula" ||
    raw === "sunset" ||
    raw === "abyss"
  ) {
    return "dark";
  }
  return "light";
}

export function resolveDaisyTheme(
  raw?: string,
): "modvault-light" | "modvault-dark" {
  const mode = normalizeThemeMode(raw);
  if (mode === "system") {
    return typeof window !== "undefined" &&
      window.matchMedia("(prefers-color-scheme: dark)").matches
      ? "modvault-dark"
      : "modvault-light";
  }
  return mode === "dark" ? "modvault-dark" : "modvault-light";
}

export function isThemeDark(raw?: string): boolean {
  return resolveDaisyTheme(raw) === "modvault-dark";
}

export function applyResolvedTheme(raw?: string): "modvault-light" | "modvault-dark" {
  const theme = resolveDaisyTheme(raw);
  if (typeof document !== "undefined") {
    const root = document.documentElement;
    root.setAttribute("data-theme", theme);
    root.classList.toggle("dark", theme === "modvault-dark");
  }
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(
        "mv_theme_resolved",
        theme === "modvault-dark" ? "dark" : "light",
      );
    }
  } catch {
    // Ignore storage quota / private mode errors
  }
  return theme;
}

export interface ToastItem {
  id: string;
  kind: "success" | "error" | "info" | "warning";
  message: string;
}

export interface BgExeFinalizeTask {
  sessionId: string;
  gameId: string;
  gameName: string;
  patchName: string;
  category: PatchCategory;
  addedFiles: number;
  modifiedFiles: number;
  totalBytes: number;
  minimized: boolean;
  progress: PatchOpProgress | null;
}

interface AppState {
  activeView: TopView;
  activeGameTab: GameTab;
  settingsSection: SettingsSection;
  sidebarCollapsed: boolean;
  searchQuery: string;
  searchTriggerNonce: number;
  pendingEacPromptGameId: string | null;

  games: Game[];
  gameGroups: GameGroup[];
  selectedGameId: string | null;
  selectedGroupKey: string | null;
  pendingRenameGroupId: string | null;
  pendingDeleteGame: Game | null;
  pendingPurgeGame: Game | null;
  pendingUninstallGame: Game | null;
  pendingRenameGame: Game | null;
  groupManagerOpen: boolean;
  groupManagerInitialId: string | null;
  runningGameIds: string[];
  uninstallingGameIds: string[];
  saveRefreshNonce: Record<string, number>;
  patches: Patch[];
  snapshots: SaveSnapshot[];
  settings: AppSettings | null;
  storageStats: StorageStats | null;
  autoBackupStatus: AutoBackupStatus | null;

  loadingInit: boolean;
  scanningSteam: boolean;
  scanDoneFlash: boolean;
  updateState: UpdateCheckState;
  bgExeFinalize: BgExeFinalizeTask | null;
  syncReport: SyncVaultReport | null;
  syncingVault: boolean;
  pendingBundleImportPath: string | null;
  bundleExportGame: Game | null;
  toasts: ToastItem[];

  setActiveView: (view: TopView) => void;
  setActiveGameTab: (tab: GameTab) => void;
  setSettingsSection: (section: SettingsSection) => void;
  toggleSidebar: () => void;
  setSearchQuery: (q: string) => void;
  triggerSidebarSearch: () => void;
  requestEacPrompt: (gameId: string | null) => void;
  selectGame: (id: string | null) => Promise<void>;
  selectGroup: (key: string | null) => void;
  requestGroupRename: (groupId: string) => void;
  clearPendingGroupRename: () => void;
  requestDeleteGame: (game: Game | null) => void;
  requestPurgeGame: (game: Game | null) => void;
  requestUninstallGame: (game: Game | null) => void;
  requestRenameGame: (game: Game | null) => void;
  openGroupManager: (initialId?: string | null) => void;
  closeGroupManager: () => void;

  pushToast: (kind: ToastItem["kind"], message: string) => void;
  dismissToast: (id: string) => void;

  bootstrap: () => Promise<void>;
  refreshGames: () => Promise<void>;
  refreshGamesListOnly: () => Promise<void>;
  refreshGameGroups: () => Promise<void>;
  refreshSelectedGameData: () => Promise<void>;
  refreshSettings: () => Promise<void>;
  refreshStorageStats: () => Promise<void>;
  refreshAutoBackupStatus: () => Promise<void>;
  syncVaultNow: (gameId?: string, silent?: boolean) => Promise<SyncVaultReport | null>;
  openBundleImport: (path: string) => void;
  closeBundleImport: () => void;
  openBundleExport: (game: Game) => void;
  closeBundleExport: () => void;
  applyRunningGames: (nextIds: string[]) => void;
  pollRunningGames: () => Promise<void>;
  triggerSteamUninstall: (game: Game, customUrl?: string) => Promise<void>;
  scanSteam: () => Promise<void>;
  saveSettings: (next: AppSettings, silent?: boolean) => Promise<void>;
  checkForUpdates: (silent?: boolean) => Promise<void>;
  installAvailableUpdate: () => Promise<void>;
  startExeFinalize: (input: {
    sessionId: string;
    gameId: string;
    gameName: string;
    patchName: string;
    version: string;
    category: PatchCategory;
    addedFiles: number;
    modifiedFiles: number;
    totalBytes: number;
  }) => Promise<void>;
  setExeFinalizeProgress: (progress: PatchOpProgress) => void;
  setExeFinalizeMinimized: (minimized: boolean) => void;
}

const toastTimers = new Map<string, ReturnType<typeof setTimeout>>();
const steamUninstallWatchers = new Map<string, ReturnType<typeof setInterval>>();
let pollingRunningGames = false;
let selectGameSeq = 0;
let gamesListSeq = 0;
const MAX_CACHED_GAMES = 12;
const gameDataCache = new Map<
  string,
  { patches: Patch[]; snapshots: SaveSnapshot[] }
>();

function setGameDataCache(
  id: string,
  entry: { patches: Patch[]; snapshots: SaveSnapshot[] },
) {
  if (gameDataCache.has(id)) {
    gameDataCache.delete(id);
  }
  gameDataCache.set(id, entry);
  while (gameDataCache.size > MAX_CACHED_GAMES) {
    const oldestKey = gameDataCache.keys().next().value;
    if (!oldestKey) break;
    gameDataCache.delete(oldestKey);
  }
}

function sortGroupsByName(groups: GameGroup[]): GameGroup[] {
  return [...groups].sort((a, b) => compareByInitial(a.name, b.name));
}

export const useAppStore = create<AppState>((set, get) => ({
  activeView: "library",
  activeGameTab: "mods",
  settingsSection: "general",
  sidebarCollapsed: false,
  searchQuery: "",
  searchTriggerNonce: 0,
  pendingEacPromptGameId: null,

  games: [],
  gameGroups: [],
  selectedGameId: null,
  selectedGroupKey: null,
  pendingRenameGroupId: null,
  pendingDeleteGame: null,
  pendingPurgeGame: null,
  pendingUninstallGame: null,
  pendingRenameGame: null,
  groupManagerOpen: false,
  groupManagerInitialId: null,
  runningGameIds: [],
  uninstallingGameIds: [],
  saveRefreshNonce: {},
  patches: [],
  snapshots: [],
  settings: null,
  storageStats: null,
  autoBackupStatus: null,

  loadingInit: true,
  scanningSteam: false,
  scanDoneFlash: false,
  updateState: { status: "idle" },
  bgExeFinalize: null,
  syncReport: null,
  syncingVault: false,
  pendingBundleImportPath: null,
  bundleExportGame: null,
  toasts: [],

  setActiveView: (view) => set({ activeView: view }),
  setActiveGameTab: (tab) => set({ activeGameTab: tab }),
  setSettingsSection: (section) => set({ settingsSection: section }),
  toggleSidebar: () =>
    set((s) => ({ sidebarCollapsed: !s.sidebarCollapsed })),
  setSearchQuery: (q) => set({ searchQuery: q }),
  triggerSidebarSearch: () =>
    set((s) => ({ searchTriggerNonce: s.searchTriggerNonce + 1 })),
  requestEacPrompt: (gameId) => set({ pendingEacPromptGameId: gameId }),

  pushToast: (kind, message) => {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const ttl = kind === "warning" || kind === "error" ? 3200 : 1800;
    set((s) => {
      const removed = s.toasts.filter(
        (t) => t.kind === kind && t.message === message,
      );
      const kept = s.toasts.filter(
        (t) => !(t.kind === kind && t.message === message),
      );
      const next = [...kept, { id, kind, message }];
      const trimmed = next.length > 2 ? next.slice(next.length - 2) : next;
      const dropped = [
        ...removed,
        ...(next.length > 2 ? next.slice(0, next.length - 2) : []),
      ];
      for (const old of dropped) {
        const timer = toastTimers.get(old.id);
        if (timer) {
          clearTimeout(timer);
          toastTimers.delete(old.id);
        }
      }
      return { toasts: trimmed };
    });
    const timer = setTimeout(() => {
      toastTimers.delete(id);
      get().dismissToast(id);
    }, ttl);
    toastTimers.set(id, timer);
  },

  dismissToast: (id) => {
    const timer = toastTimers.get(id);
    if (timer) {
      clearTimeout(timer);
      toastTimers.delete(id);
    }
    set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
  },

  selectGame: async (id) => {
    const seq = ++selectGameSeq;
    if (!id) {
      set({
        selectedGameId: null,
        selectedGroupKey: null,
        activeView: "library",
        patches: [],
        snapshots: [],
      });
      return;
    }
    const cached = gameDataCache.get(id);
    set({
      selectedGameId: id,
      selectedGroupKey: null,
      activeView: "library",
      patches: cached?.patches ?? [],
      snapshots: cached?.snapshots ?? [],
    });
    try {
      const [patches, snapshots] = await Promise.all([
        api.listPatches(id),
        api.listSaveSnapshots(id),
      ]);
      setGameDataCache(id, { patches, snapshots });
      if (seq !== selectGameSeq || get().selectedGameId !== id) return;
      set({ patches, snapshots });
    } catch (err) {
      if (seq !== selectGameSeq || get().selectedGameId !== id) return;
      get().pushToast("error", extractErrorMessage(err));
    }
  },

  selectGroup: (key) => set({ selectedGroupKey: key, activeView: "library" }),

  requestGroupRename: (groupId) =>
    set({
      selectedGroupKey: groupId,
      activeView: "library",
      pendingRenameGroupId: groupId,
    }),

  clearPendingGroupRename: () => set({ pendingRenameGroupId: null }),

  requestDeleteGame: (game) => set({ pendingDeleteGame: game }),

  requestPurgeGame: (game) => set({ pendingPurgeGame: game }),

  requestUninstallGame: (game) => set({ pendingUninstallGame: game }),

  requestRenameGame: (game) => set({ pendingRenameGame: game }),

  openGroupManager: (initialId = null) =>
    set({ groupManagerOpen: true, groupManagerInitialId: initialId }),

  closeGroupManager: () => {
    set({ groupManagerOpen: false });
    void (async () => {
      try {
        await api.pruneEmptyGameGroups();
        await get().refreshGameGroups();
      } catch {
        // Ignore prune failure on modal close
      }
    })();
  },

  bootstrap: async () => {
    set({ loadingInit: true });
    try {
      const seq = ++gamesListSeq;
      const [games, settings, runningGameIds] = await Promise.all([
        api.listGames(),
        api.getSettings(),
        api.listRunningGames().catch(() => [] as string[]),
      ]);
      const gameGroups = await api.listGameGroups();
      if (seq !== gamesListSeq) return;
      applyResolvedTheme(settings.theme);
      const firstId =
        games.find((g) => g.inWorkspace && !g.hidden && g.dirExists)?.id ??
        games.find((g) => g.inWorkspace && !g.hidden)?.id ??
        null;
      set({
        games,
        gameGroups: sortGroupsByName(gameGroups),
        settings,
        runningGameIds,
        selectedGameId: firstId,
      });
      if (firstId) {
        const gameSeq = ++selectGameSeq;
        const [patches, snapshots] = await Promise.all([
          api.listPatches(firstId),
          api.listSaveSnapshots(firstId),
        ]);
        setGameDataCache(firstId, { patches, snapshots });
        if (gameSeq === selectGameSeq && get().selectedGameId === firstId) {
          set({ patches, snapshots });
        }
      }
      if (settings.autoScanSteamOnStartup) {
        void (async () => {
          try {
            await api.scanSteamLibrary();
            await Promise.all([
              get().refreshGamesListOnly(),
              get().refreshGameGroups(),
            ]);
          } catch {
            // Silent startup scan ignores missing Steam installation
          }
        })();
      }
      const syncConfigured =
        settings.syncVaultEnabled &&
        (settings.syncMode === "webdav"
          ? Boolean(settings.syncWebdavUrl.trim())
          : Boolean(settings.syncVaultPath.trim()));
      if (syncConfigured) {
        void get().syncVaultNow(undefined, true);
      }
    } catch (err) {
      get().pushToast("error", extractErrorMessage(err));
    } finally {
      set({ loadingInit: false });
    }
  },

  refreshGamesListOnly: async () => {
    const seq = ++gamesListSeq;
    const prevGames = get().games;
    const games = await api.listGames();
    if (seq !== gamesListSeq) return;
    const pruned =
      games.length < prevGames.length ||
      prevGames.some((prev) => !games.some((g) => g.id === prev.id));
    const cur = get().selectedGameId;
    const stillVisible =
      cur && games.some((g) => g.id === cur && g.inWorkspace && !g.hidden);
    const nextId = stillVisible
      ? cur
      : games.find((g) => g.inWorkspace && !g.hidden && g.dirExists)?.id ??
        games.find((g) => g.inWorkspace && !g.hidden)?.id ??
        null;
    const hasUngrouped = games.some(
      (g) =>
        g.inWorkspace && !g.hidden && g.dirExists && !g.groupName.trim(),
    );
    const hasUninstalled = games.some(
      (g) => g.inWorkspace && !g.hidden && !g.dirExists,
    );
    const curGroupKey = get().selectedGroupKey;
    const resetGroupSelection =
      (curGroupKey === "__ungrouped" && !hasUngrouped) ||
      (curGroupKey === "__uninstalled" && !hasUninstalled);
    set(
      resetGroupSelection
        ? { games, selectedGameId: nextId, selectedGroupKey: null }
        : { games, selectedGameId: nextId },
    );
    if (pruned) {
      void get().refreshGameGroups();
    }
    if (!nextId) {
      set({ patches: [], snapshots: [] });
    }
  },

  refreshGames: async () => {
    await get().refreshGamesListOnly();
    if (get().selectedGameId) {
      await get().refreshSelectedGameData();
    }
  },

  refreshGameGroups: async () => {
    const gameGroups = sortGroupsByName(await api.listGameGroups());
    const curGroupKey = get().selectedGroupKey;
    const resetGroupKey =
      curGroupKey &&
      curGroupKey !== "__ungrouped" &&
      curGroupKey !== "__uninstalled" &&
      !gameGroups.some((g) => g.id === curGroupKey);
    set(
      resetGroupKey
        ? { gameGroups, selectedGroupKey: null }
        : { gameGroups },
    );
  },

  refreshSelectedGameData: async () => {
    const id = get().selectedGameId;
    if (!id) return;
    const [patches, snapshots, games] = await Promise.all([
      api.listPatches(id),
      api.listSaveSnapshots(id),
      api.listGames(),
    ]);
    if (get().selectedGameId !== id) {
      set({ games });
      return;
    }
    if (!games.some((g) => g.id === id)) {
      gameDataCache.delete(id);
      const nextId =
        games.find((g) => g.inWorkspace && !g.hidden && g.dirExists)?.id ??
        games.find((g) => g.inWorkspace && !g.hidden)?.id ??
        null;
      const hasUninstalled = games.some(
        (g) => g.inWorkspace && !g.hidden && !g.dirExists,
      );
      const resetUninstalledGroup =
        get().selectedGroupKey === "__uninstalled" && !hasUninstalled;
      set(
        resetUninstalledGroup
          ? {
              games,
              selectedGameId: nextId,
              selectedGroupKey: null,
              patches: [],
              snapshots: [],
            }
          : { games, selectedGameId: nextId, patches: [], snapshots: [] },
      );
      await get().refreshGameGroups();
      if (nextId) {
        const [nextPatches, nextSnapshots] = await Promise.all([
          api.listPatches(nextId),
          api.listSaveSnapshots(nextId),
        ]);
        setGameDataCache(nextId, {
          patches: nextPatches,
          snapshots: nextSnapshots,
        });
        if (get().selectedGameId === nextId) {
          set({ patches: nextPatches, snapshots: nextSnapshots });
        }
      }
      return;
    }
    const prevGames = get().games;
    const pruned =
      games.length < prevGames.length ||
      prevGames.some((prev) => !games.some((g) => g.id === prev.id));
    gameDataCache.set(id, { patches, snapshots });
    set({ patches, snapshots, games });
    if (pruned) {
      void get().refreshGameGroups();
    }
  },

  refreshSettings: async () => {
    const settings = await api.getSettings();
    set({ settings });
  },

  refreshStorageStats: async () => {
    const storageStats = await api.getStorageStats();
    set({ storageStats });
  },

  refreshAutoBackupStatus: async () => {
    const autoBackupStatus = await api.getAutoBackupStatus();
    set({ autoBackupStatus });
  },

  syncVaultNow: async (gameId, silent = false) => {
    if (get().syncingVault) return null;
    set({ syncingVault: true });
    try {
      const report = await api.syncVaultNow(gameId);
      set({ syncReport: report });
      if (report.pulledSaves > 0 || report.pulledPatches > 0) {
        await Promise.all([
          get().refreshGames(),
          get().refreshSelectedGameData(),
        ]);
      }
      if (!silent) {
        const changes =
          report.pushedSaves +
          report.pulledSaves +
          report.pushedPatches +
          report.pulledPatches;
        if (changes > 0) {
          get().pushToast(
            "success",
            `同步完成：上传 ${report.pushedSaves} 档 / ${report.pushedPatches} 补丁，拉取 ${report.pulledSaves} 档 / ${report.pulledPatches} 补丁`,
          );
        } else {
          get().pushToast("success", "同步完成，两端已一致");
        }
        if (report.warnings && report.warnings.length > 0) {
          get().pushToast("warning", report.warnings[0]);
        }
      } else if (report.warnings && report.warnings.length > 0) {
        get().pushToast("warning", report.warnings[0]);
      }
      return report;
    } catch (err) {
      if (!silent) {
        get().pushToast("error", extractErrorMessage(err));
      }
      return null;
    } finally {
      set({ syncingVault: false });
    }
  },

  openBundleImport: (path) => set({ pendingBundleImportPath: path }),
  closeBundleImport: () => set({ pendingBundleImportPath: null }),
  openBundleExport: (game) => set({ bundleExportGame: game }),
  closeBundleExport: () => set({ bundleExportGame: null }),

  applyRunningGames: (nextIds) => {
    const prevIds = get().runningGameIds;
    const nextSet = new Set(nextIds);
    const exitedIds = prevIds.filter((id) => !nextSet.has(id));
    const sameLength = prevIds.length === nextIds.length;
    const sameItems = sameLength && prevIds.every((id) => nextSet.has(id));

    if (!sameItems || exitedIds.length > 0) {
      set((s) => {
        const nextNonce =
          exitedIds.length > 0 ? { ...s.saveRefreshNonce } : s.saveRefreshNonce;
        for (const id of exitedIds) {
          nextNonce[id] = (nextNonce[id] ?? 0) + 1;
        }
        return {
          runningGameIds: nextIds,
          saveRefreshNonce: nextNonce,
        };
      });
    }
  },

  pollRunningGames: async () => {
    if (pollingRunningGames) return;
    pollingRunningGames = true;
    try {
      const nextIds = await api.listRunningGames();
      get().applyRunningGames(nextIds);
    } catch {
      // Background polling ignores transient IPC errors
    } finally {
      pollingRunningGames = false;
    }
  },

  scanSteam: async () => {
    if (get().scanningSteam) return;
    set({ scanningSteam: true, scanDoneFlash: false });
    try {
      const summary = await api.scanSteamLibrary();
      await Promise.all([get().refreshGames(), get().refreshGameGroups()]);
      set({ scanDoneFlash: true });
      setTimeout(() => set({ scanDoneFlash: false }), 1600);
      get().pushToast(
        "success",
        `Steam 扫描完成：共 ${summary.total} 款（新增 ${summary.added}，更新 ${summary.updated}）`,
      );
    } catch (err) {
      get().pushToast("error", extractErrorMessage(err));
    } finally {
      set({ scanningSteam: false });
    }
  },

  saveSettings: async (next, silent = false) => {
    const saved = await api.updateSettings(next);
    applyResolvedTheme(saved.theme);
    set({ settings: saved });
    await get().refreshAutoBackupStatus();
    if (!silent) {
      get().pushToast("success", "设置已保存");
    }
  },

  checkForUpdates: async (silent = false) => {
    const current = get().updateState.status;
    if (
      current === "checking" ||
      current === "downloading" ||
      current === "installing"
    ) {
      return;
    }
    set({ updateState: { status: "checking" } });
    try {
      const res = await checkForAppUpdate();
      set({ updateState: res });
      if (silent) {
        if (res.status === "available") {
          get().pushToast(
            "info",
            `发现新版本 v${res.info.version}，可在「设置 → 关于」中更新`,
          );
        }
        return;
      }
      if (res.status === "unconfigured") {
        get().pushToast("info", "尚未配置 GitHub 仓库与更新公钥，发版配置后即可使用");
      } else if (res.status === "up-to-date") {
        get().pushToast("success", "当前已是最新版本");
      } else if (res.status === "available") {
        get().pushToast("info", `发现新版本 v${res.info.version}`);
      }
    } catch (err) {
      if (silent) {
        set({ updateState: { status: "idle" } });
        return;
      }
      const message = extractErrorMessage(err);
      set({ updateState: { status: "error", message } });
      get().pushToast("error", message);
    }
  },

  installAvailableUpdate: async () => {
    const current = get().updateState.status;
    if (current === "downloading" || current === "installing") {
      return;
    }
    try {
      await downloadAndInstallAppUpdate((next) => set({ updateState: next }));
    } catch (err) {
      const message = extractErrorMessage(err);
      set({ updateState: { status: "error", message } });
      get().pushToast("error", message);
    }
  },

  startExeFinalize: async (input) => {
    if (get().bgExeFinalize) return;
    set({
      bgExeFinalize: {
        sessionId: input.sessionId,
        gameId: input.gameId,
        gameName: input.gameName,
        patchName: input.patchName,
        category: input.category,
        addedFiles: input.addedFiles,
        modifiedFiles: input.modifiedFiles,
        totalBytes: input.totalBytes,
        minimized: false,
        progress: null,
      },
    });
    try {
      const res = await api.finalizeExeCapture({
        sessionId: input.sessionId,
        name: input.patchName,
        version: input.version,
        notes: "",
        category: input.category,
      });
      set({ bgExeFinalize: null });
      await get().refreshGames();
      const totalCaptured = res.addedFiles + res.modifiedFiles;
      const origHint =
        res.backedUpOriginals > 0
          ? `，已备份 ${res.backedUpOriginals} 个原版文件`
          : "";
      get().pushToast(
        "success",
        `已捕获并启用「${res.patch.name}」（共 ${totalCaptured} 个文件${origHint}）`,
      );
    } catch (err) {
      set({ bgExeFinalize: null });
      get().pushToast("error", extractErrorMessage(err));
    }
  },

  setExeFinalizeProgress: (progress) => {
    set((s) => {
      if (!s.bgExeFinalize || s.bgExeFinalize.sessionId !== progress.targetId) {
        return s;
      }
      return {
        bgExeFinalize: {
          ...s.bgExeFinalize,
          progress,
        },
      };
    });
  },

  setExeFinalizeMinimized: (minimized) => {
    set((s) => {
      if (!s.bgExeFinalize) return s;
      return {
        bgExeFinalize: {
          ...s.bgExeFinalize,
          minimized,
        },
      };
    });
  },

  triggerSteamUninstall: async (game, customUrl) => {
    const targetUrl =
      customUrl?.trim() ||
      (game.steamAppId ? `steam://uninstall/${game.steamAppId}` : "");
    if (!targetUrl) return;

    try {
      await openExternalUrl(targetUrl);
    } catch (err) {
      get().pushToast("error", extractErrorMessage(err));
      return;
    }

    const existing = steamUninstallWatchers.get(game.id);
    if (existing) {
      clearInterval(existing);
      steamUninstallWatchers.delete(game.id);
    }

    set((s) => ({
      uninstallingGameIds: s.uninstallingGameIds.includes(game.id)
        ? s.uninstallingGameIds
        : [...s.uninstallingGameIds, game.id],
    }));
    get().pushToast(
      "info",
      `已拉起 Steam 卸载「${game.name}」，完成后将自动通知`,
    );

    const stopWatching = () => {
      const timer = steamUninstallWatchers.get(game.id);
      if (timer) {
        clearInterval(timer);
        steamUninstallWatchers.delete(game.id);
      }
      set((s) => ({
        uninstallingGameIds: s.uninstallingGameIds.filter(
          (id) => id !== game.id,
        ),
      }));
    };

    const deadline = Date.now() + 300_000;
    let inFlight = false;
    const timer = setInterval(() => {
      if (inFlight) return;
      inFlight = true;
      void (async () => {
        try {
          const games = await api.listGames();
          const found = games.find((g) => g.id === game.id);
          if (!found) {
            stopWatching();
            await get().refreshGames();
            get().pushToast(
              "success",
              `「${game.name}」已在 Steam 卸载完成，已自动移出列表`,
            );
            return;
          }
          if (!found.dirExists) {
            stopWatching();
            await get().refreshGames();
            get().pushToast(
              "success",
              `「${game.name}」已在 Steam 卸载完成，已保留备份至「已卸载」`,
            );
            return;
          }
          if (Date.now() >= deadline) {
            stopWatching();
          }
        } catch {
          if (Date.now() >= deadline) {
            stopWatching();
          }
        } finally {
          inFlight = false;
        }
      })();
    }, 1500);
    steamUninstallWatchers.set(game.id, timer);
  },
}));
