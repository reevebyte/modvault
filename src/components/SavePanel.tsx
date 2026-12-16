import { open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { copyToClipboard, formatBytes, formatTimestamp } from "../lib/format";
import { api, extractErrorMessage } from "../lib/tauri";
import { useFileDropHandler } from "../lib/useFileDropRouter";
import { useAppStore } from "../store/useAppStore";
import type {
  Game,
  LiveSaveFile,
  LiveSaveRoot,
  LiveSaveScanResult,
  SaveSnapshot,
} from "../types/models";
import { CenterUnderline } from "./fancy/text/underline-center";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { FolderTabCard } from "./ui/folder-tab-card";
import { Input } from "./ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "./ui/popover";
import { ScrollArea } from "./ui/scroll-area";
import { SpotlightCard } from "./ui/spotlight-card";
import { Switch } from "./ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "./ui/tabs";

interface SavePanelProps {
  game: Game;
}

const SOURCE_LABELS: Record<string, string> = {
  steam_userdata: "Steam 云存档",
  custom: "手动",
  game_dir: "游戏目录",
  system_appdata: "AppData",
  system_documents: "系统文档",
};

function normalizePathKey(raw: string): string {
  return raw.trim().replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}

function formatBackupGroupLabel(root: LiveSaveRoot): string {
  switch (root.source) {
    case "steam_userdata":
      return root.label.includes("本地") ? "Steam 本地存档" : "Steam 云存档";
    case "system_appdata": {
      const lower = root.path.replace(/\//g, "\\").toLowerCase();
      if (lower.includes("\\appdata\\roaming")) return "AppData / Roaming";
      if (lower.includes("\\appdata\\locallow")) return "AppData / LocalLow";
      if (lower.includes("\\appdata\\local")) return "AppData / Local";
      return "AppData";
    }
    case "system_documents":
      return "系统文档";
    case "game_dir":
      return "游戏目录";
    case "custom":
      return "手动目录";
    default:
      return SOURCE_LABELS[root.source] ?? root.label;
  }
}

const LAST_BACKUP_SELECTION_STORAGE_KEY = "modvault:lastBackupSelection";

function loadLastBackupSelection(gameId: string): string[] | null {
  try {
    const raw = window.localStorage.getItem(LAST_BACKUP_SELECTION_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return null;
    }
    const list = (parsed as Record<string, unknown>)[gameId];
    if (!Array.isArray(list)) return null;
    const keys = list.filter((item): item is string => typeof item === "string");
    return keys.length > 0 ? keys : null;
  } catch {
    return null;
  }
}

function saveLastBackupSelection(
  gameId: string,
  normalizedPaths: string[] | null,
): void {
  try {
    const raw = window.localStorage.getItem(LAST_BACKUP_SELECTION_STORAGE_KEY);
    let map: Record<string, string[]> = {};
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        map = { ...(parsed as Record<string, string[]>) };
      }
    }
    if (normalizedPaths && normalizedPaths.length > 0) {
      map[gameId] = normalizedPaths;
    } else {
      delete map[gameId];
    }
    window.localStorage.setItem(
      LAST_BACKUP_SELECTION_STORAGE_KEY,
      JSON.stringify(map),
    );
  } catch {
    // Ignore storage quota or private mode errors
  }
}

const LIVE_SAVE_CACHE_TTL_MS = 60_000;
const liveSaveCache = new Map<
  string,
  { key: string; result: LiveSaveScanResult; scannedAt: number }
>();

export function SavePanel({ game }: SavePanelProps) {
  const {
    snapshots,
    runningGameIds,
    saveRefreshNonce,
    syncReport,
    syncVaultNow,
    refreshSelectedGameData,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      snapshots: s.snapshots,
      runningGameIds: s.runningGameIds,
      saveRefreshNonce: s.saveRefreshNonce,
      syncReport: s.syncReport,
      syncVaultNow: s.syncVaultNow,
      refreshSelectedGameData: s.refreshSelectedGameData,
      pushToast: s.pushToast,
    })),
  );

  const isGameRunning = runningGameIds.includes(game.id);
  const [applyingRemoteSave, setApplyingRemoteSave] = useState(false);

  const syncStatus = useMemo(
    () => syncReport?.gameStatuses.find((s) => s.gameId === game.id) ?? null,
    [syncReport, game.id],
  );

  const handleApplyRemoteSave = async () => {
    if (!syncStatus?.newerRemoteSaveSnapshotId || applyingRemoteSave) return;
    setApplyingRemoteSave(true);
    try {
      const res = await api.applyRemoteSyncPlan(
        game.id,
        syncStatus.newerRemoteSaveSnapshotId,
        false,
      );
      await Promise.all([
        runLiveScan(false, true),
        refreshSelectedGameData(),
      ]);
      void syncVaultNow(game.id, true);
      pushToast(
        "success",
        `已应用来自其他设备的最新存档（${res.appliedSaveFiles} 个文件）`,
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setApplyingRemoteSave(false);
    }
  };

  const [saveTab, setSaveTab] = useState<"live" | "snapshots">("live");
  const [liveSaves, setLiveSaves] = useState<LiveSaveScanResult>({
    roots: [],
    files: [],
    totalFiles: 0,
    totalBytes: 0,
  });
  const [scanningLive, setScanningLive] = useState(false);
  const [panelDragging, setPanelDragging] = useState(false);
  const [expandedRoots, setExpandedRoots] = useState<Record<string, boolean>>(
    {},
  );
  const [expandedSteamRoots, setExpandedSteamRoots] = useState<
    Record<string, boolean>
  >({});

  const [backupPopoverOpen, setBackupPopoverOpen] = useState(false);
  const [snapshotLabel, setSnapshotLabel] = useState("");
  const [selectedBackupFiles, setSelectedBackupFiles] = useState<string[]>([]);
  const [creatingCustom, setCreatingCustom] = useState(false);
  const [customDoneFlash, setCustomDoneFlash] = useState(false);

  const [restoringId, setRestoringId] = useState<string | null>(null);
  const [restoredFlashId, setRestoredFlashId] = useState<string | null>(null);
  const [confirmRestoreId, setConfirmRestoreId] = useState<string | null>(null);
  const [runningRestoreSnap, setRunningRestoreSnap] =
    useState<SaveSnapshot | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [pathsDialogOpen, setPathsDialogOpen] = useState(false);

  const [renamingSnapId, setRenamingSnapId] = useState<string | null>(null);
  const [renameSnapInput, setRenameSnapInput] = useState("");
  const [savingSnapRename, setSavingSnapRename] = useState(false);
  const renameSnapInputRef = useRef<HTMLInputElement>(null);

  const [importDialogOpen, setImportDialogOpen] = useState(false);
  const [importSourcePath, setImportSourcePath] = useState("");
  const [importTargetDir, setImportTargetDir] = useState("");
  const [importLabel, setImportLabel] = useState("");
  const [importApplyNow, setImportApplyNow] = useState(true);
  const [importingSave, setImportingSave] = useState(false);
  const [importDragging, setImportDragging] = useState(false);

  const ignoredSavePaths = useMemo(
    () => game.ignoredSavePaths ?? [],
    [game.ignoredSavePaths],
  );
  const customPathsKey = game.customSavePaths.join("|");
  const ignoredPathsKey = ignoredSavePaths.join("|");
  const exitRefreshCount = saveRefreshNonce[game.id] ?? 0;
  const scanSeqRef = useRef(0);
  const prevScannedGameIdRef = useRef<string | null>(null);
  const lastExitNonceRef = useRef<Record<string, number>>({});

  const isManualSaveDir = game.customSavePaths.length > 0;
  const activeSaveDirs = useMemo(() => {
    if (isManualSaveDir) {
      return [{ path: game.customSavePaths[0], sourceLabel: "手动" }];
    }
    return liveSaves.roots.map((root) => ({
      path: root.path,
      sourceLabel: formatBackupGroupLabel(root),
    }));
  }, [isManualSaveDir, game.customSavePaths, liveSaves.roots]);

  const uniqueLiveFiles = useMemo(() => {
    const seen = new Set<string>();
    const out = [];
    for (const file of liveSaves.files) {
      const key = normalizePathKey(file.path);
      if (seen.has(key)) continue;
      seen.add(key);
      out.push(file);
    }
    return out;
  }, [liveSaves.files]);

  const backupFileGroups = useMemo(() => {
    if (uniqueLiveFiles.length === 0) return [];
    const byRootKey = new Map<string, LiveSaveFile[]>();
    for (const file of uniqueLiveFiles) {
      const key = normalizePathKey(file.rootPath);
      const list = byRootKey.get(key);
      if (list) {
        list.push(file);
      } else {
        byRootKey.set(key, [file]);
      }
    }

    const groups: { key: string; path: string; label: string; files: LiveSaveFile[] }[] = [];
    const consumedKeys = new Set<string>();

    for (const root of liveSaves.roots) {
      const key = normalizePathKey(root.path);
      const groupFiles = byRootKey.get(key);
      if (!groupFiles || groupFiles.length === 0 || consumedKeys.has(key)) continue;
      consumedKeys.add(key);
      groups.push({
        key,
        path: root.path,
        label: formatBackupGroupLabel(root),
        files: groupFiles,
      });
    }

    for (const [key, groupFiles] of byRootKey.entries()) {
      if (consumedKeys.has(key) || groupFiles.length === 0) continue;
      const sample = groupFiles[0];
      groups.push({
        key,
        path: sample.rootPath,
        label: sample.rootLabel || "其他目录",
        files: groupFiles,
      });
    }

    const labelCounts = new Map<string, number>();
    for (const group of groups) {
      labelCounts.set(group.label, (labelCounts.get(group.label) ?? 0) + 1);
    }

    return groups.map((group) => {
      if ((labelCounts.get(group.label) ?? 0) <= 1) return group;
      const leaf = group.path.split(/[\\/]/).filter(Boolean).pop();
      return leaf ? { ...group, label: `${group.label} ${leaf}` } : group;
    });
  }, [liveSaves.roots, uniqueLiveFiles]);

  const hasMultiBackupGroups = backupFileGroups.length > 1;

  const hasMultiBackupFiles = uniqueLiveFiles.length > 1;
  const selectedBackupFileSet = useMemo(
    () => new Set(selectedBackupFiles.map(normalizePathKey)),
    [selectedBackupFiles],
  );
  const selectedBackupBytes = useMemo(
    () =>
      uniqueLiveFiles.reduce(
        (acc, file) =>
          selectedBackupFileSet.has(normalizePathKey(file.path))
            ? acc + file.bytes
            : acc,
        0,
      ),
    [uniqueLiveFiles, selectedBackupFileSet],
  );
  const allBackupFilesSelected =
    uniqueLiveFiles.length > 0 &&
    selectedBackupFiles.length === uniqueLiveFiles.length;

  const runLiveScan = useCallback(
    async (manual = false, force = false) => {
      const targetGameId = game.id;
      const cacheKey = `${game.name}|${customPathsKey}|${ignoredPathsKey}`;
      const seq = ++scanSeqRef.current;

      if (!manual && !force) {
        const cached = liveSaveCache.get(targetGameId);
        if (
          cached &&
          cached.key === cacheKey &&
          Date.now() - cached.scannedAt < LIVE_SAVE_CACHE_TTL_MS
        ) {
          setLiveSaves(cached.result);
          setScanningLive(false);
          return;
        }
      }

      setScanningLive(true);
      try {
        const res = await api.scanLiveSaves(targetGameId);
        if (seq !== scanSeqRef.current) return;
        liveSaveCache.set(targetGameId, {
          key: cacheKey,
          result: res,
          scannedAt: Date.now(),
        });
        setLiveSaves(res);
        if (manual) {
          pushToast("success", `已扫描存档（共 ${res.totalFiles} 个文件）`);
        }
      } catch (err) {
        if (seq !== scanSeqRef.current) return;
        pushToast("error", extractErrorMessage(err));
      } finally {
        if (seq === scanSeqRef.current) {
          setScanningLive(false);
        }
      }
    },
    [game.id, game.name, customPathsKey, ignoredPathsKey, pushToast],
  );

  useEffect(() => {
    const cacheKey = `${game.name}|${customPathsKey}|${ignoredPathsKey}`;
    const isSameGame = prevScannedGameIdRef.current === game.id;
    prevScannedGameIdRef.current = game.id;

    const cached = liveSaveCache.get(game.id);
    if (
      cached &&
      cached.key === cacheKey &&
      Date.now() - cached.scannedAt < LIVE_SAVE_CACHE_TTL_MS
    ) {
      scanSeqRef.current++;
      setLiveSaves(cached.result);
      setScanningLive(false);
      return;
    }

    if (!isSameGame) {
      setLiveSaves({ roots: [], files: [], totalFiles: 0, totalBytes: 0 });
    }
    setScanningLive(true);
    const delayMs = isSameGame ? 0 : 120;
    const timer = window.setTimeout(() => {
      void runLiveScan(false, false);
    }, delayMs);
    return () => {
      window.clearTimeout(timer);
      scanSeqRef.current++;
    };
  }, [game.id, game.name, customPathsKey, ignoredPathsKey, runLiveScan]);

  useEffect(() => {
    setExpandedRoots({});
    setExpandedSteamRoots({});
    setConfirmRestoreId(null);
    setConfirmDeleteId(null);
    setRunningRestoreSnap(null);
    setRenamingSnapId(null);
  }, [game.id]);

  useEffect(() => {
    const prev = lastExitNonceRef.current[game.id] ?? 0;
    if (exitRefreshCount > prev) {
      lastExitNonceRef.current[game.id] = exitRefreshCount;
      void runLiveScan(false, true);
    }
  }, [game.id, exitRefreshCount, runLiveScan]);

  const handlePickOverrideDir = async () => {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "选择存档目录",
    });
    if (typeof picked !== "string") return;
    try {
      await api.updateGameSaveConfig(game.id, [picked]);
      liveSaveCache.delete(game.id);
      await refreshSelectedGameData();
      pushToast("success", "已更新存档目录");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleResetSaveDir = async () => {
    try {
      await api.updateGameSaveConfig(game.id, []);
      liveSaveCache.delete(game.id);
      await refreshSelectedGameData();
      pushToast("success", "已恢复自动识别");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleRemoveSaveDir = async (dirPath: string) => {
    try {
      if (isManualSaveDir) {
        await api.updateGameSaveConfig(game.id, []);
        liveSaveCache.delete(game.id);
        await refreshSelectedGameData();
        pushToast("success", "已移除手动目录，恢复自动识别");
        return;
      }
      const targetKey = normalizePathKey(dirPath);
      const nextIgnored = ignoredSavePaths.some(
        (p) => normalizePathKey(p) === targetKey,
      )
        ? ignoredSavePaths
        : [...ignoredSavePaths, dirPath];
      await api.updateGameIgnoredSavePaths(game.id, nextIgnored);
      liveSaveCache.delete(game.id);
      await refreshSelectedGameData();
      pushToast(
        "success",
        "已移出存档列表（未删除本地文件），可在「存档目录」中恢复",
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleRestoreIgnoredSaveDir = async (dirPath: string) => {
    try {
      const targetKey = normalizePathKey(dirPath);
      const nextIgnored = ignoredSavePaths.filter(
        (p) => normalizePathKey(p) !== targetKey,
      );
      await api.updateGameIgnoredSavePaths(game.id, nextIgnored);
      liveSaveCache.delete(game.id);
      await refreshSelectedGameData();
      pushToast("success", "已恢复该存档目录");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleRestoreAllIgnoredSaveDirs = async () => {
    try {
      await api.updateGameIgnoredSavePaths(game.id, []);
      liveSaveCache.delete(game.id);
      await refreshSelectedGameData();
      pushToast("success", "已恢复全部已移除目录");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleCopySavePath = async (dirPath: string) => {
    await copyToClipboard(dirPath);
    pushToast("success", "已复制存档路径");
  };

  const detectedRootPaths = liveSaves.roots.map((r) => r.path);
  const nonEmptyDetectedRootPaths = liveSaves.roots
    .filter((r) => r.fileCount > 0)
    .map((r) => r.path);
  const canBackupNow = liveSaves.totalFiles > 0;
  const targetDirCandidates = Array.from(
    new Set([...detectedRootPaths, ...game.customSavePaths]),
  );

  const applyImportSource = useCallback((path: string) => {
    setImportSourcePath(path);
    const seg = path.replace(/[/\\]+$/, "").split(/[/\\]/).pop() ?? "";
    const cleaned = seg.replace(/\.(zip|7z|rar)$/i, "");
    if (cleaned) {
      setImportLabel((prev) => (prev.trim() ? prev : cleaned));
    }
  }, []);

  useFileDropHandler({
    id: "save-import-dialog",
    priority: 30,
    enabled: importDialogOpen,
    onDragState: setImportDragging,
    onDrop: (paths) => {
      if (paths.length > 0) {
        applyImportSource(paths[0]);
      }
    },
  });

  const openImportDialog = () => {
    setImportSourcePath("");
    setImportLabel("");
    setImportApplyNow(true);
    setImportTargetDir(detectedRootPaths[0] ?? game.customSavePaths[0] ?? "");
    setImportDialogOpen(true);
  };

  const openImportDialogWithSource = useCallback(
    (sourcePath: string) => {
      const seg = sourcePath.replace(/[/\\]+$/, "").split(/[/\\]/).pop() ?? "";
      const cleaned = seg.replace(/\.(zip|7z|rar)$/i, "");
      setImportSourcePath(sourcePath);
      setImportLabel(cleaned);
      setImportApplyNow(true);
      setImportTargetDir(
        liveSaves.roots[0]?.path ?? game.customSavePaths[0] ?? "",
      );
      setImportDialogOpen(true);
    },
    [liveSaves.roots, game.customSavePaths],
  );

  useFileDropHandler({
    id: "save-panel-drop",
    priority: 10,
    enabled: !importDialogOpen,
    onDragState: setPanelDragging,
    onDrop: (paths) => {
      if (paths.length > 0) {
        openImportDialogWithSource(paths[0]);
      }
    },
  });

  const handlePickImportFolder = async () => {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "选择外部存档文件夹",
    });
    if (typeof picked === "string") {
      applyImportSource(picked);
    }
  };

  const handlePickImportFile = async () => {
    const picked = await open({
      directory: false,
      multiple: false,
      title: "选择存档压缩包或文件",
      filters: [
        {
          name: "存档或压缩包",
          extensions: ["zip", "7z", "rar", "sl2", "nson", "sav", "dat", "*"],
        },
      ],
    });
    if (typeof picked === "string") {
      applyImportSource(picked);
    }
  };

  const handlePickImportTargetDir = async () => {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "选择目标存档目录",
    });
    if (typeof picked === "string") {
      setImportTargetDir(picked);
    }
  };

  const handleImportExternalSave = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!importSourcePath.trim() || !importTargetDir.trim()) return;
    setImportingSave(true);
    try {
      const res = await api.importExternalSaveSnapshot({
        gameId: game.id,
        sourcePath: importSourcePath.trim(),
        targetSaveDir: importTargetDir.trim(),
        label: importLabel.trim() || "导入快照",
        applyNow: importApplyNow,
      });
      setImportDialogOpen(false);
      setSaveTab("snapshots");
      await Promise.all([
        runLiveScan(false, true),
        refreshSelectedGameData(),
      ]);
      pushToast(
        "success",
        res.patchedSteamId
          ? res.appliedFiles > 0
            ? `已导入「${res.snapshot.label}」并自动转换 SteamID（应用 ${res.appliedFiles} 个文件）`
            : `已导入「${res.snapshot.label}」并自动转换 SteamID`
          : res.appliedFiles > 0
            ? `已导入「${res.snapshot.label}」并应用 ${res.appliedFiles} 个文件`
            : `已导入快照「${res.snapshot.label}」`,
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setImportingSave(false);
    }
  };

  const handleBackupPopoverOpenChange = (open: boolean) => {
    if (open) {
      const savedKeys = loadLastBackupSelection(game.id);
      if (savedKeys) {
        const savedSet = new Set(savedKeys);
        const matched = uniqueLiveFiles
          .filter((f) => savedSet.has(normalizePathKey(f.path)))
          .map((f) => f.path);
        setSelectedBackupFiles(
          matched.length > 0 ? matched : uniqueLiveFiles.map((f) => f.path),
        );
      } else {
        setSelectedBackupFiles(uniqueLiveFiles.map((f) => f.path));
      }
    }
    setBackupPopoverOpen(open);
  };

  const toggleBackupFile = (filePath: string) => {
    const targetKey = normalizePathKey(filePath);
    setSelectedBackupFiles((prev) =>
      prev.some((p) => normalizePathKey(p) === targetKey)
        ? prev.filter((p) => normalizePathKey(p) !== targetKey)
        : [...prev, filePath],
    );
  };

  const toggleBackupGroup = (groupFiles: LiveSaveFile[]) => {
    const groupKeySet = new Set(groupFiles.map((f) => normalizePathKey(f.path)));
    const allSelectedInGroup = groupFiles.every((f) =>
      selectedBackupFileSet.has(normalizePathKey(f.path)),
    );
    if (allSelectedInGroup) {
      setSelectedBackupFiles((prev) =>
        prev.filter((p) => !groupKeySet.has(normalizePathKey(p))),
      );
      return;
    }
    setSelectedBackupFiles((prev) => {
      const existing = new Set(prev.map(normalizePathKey));
      const next = [...prev];
      for (const file of groupFiles) {
        const key = normalizePathKey(file.path);
        if (!existing.has(key)) {
          existing.add(key);
          next.push(file.path);
        }
      }
      return next;
    });
  };

  const toggleAllBackupFiles = () => {
    setSelectedBackupFiles(
      allBackupFilesSelected ? [] : uniqueLiveFiles.map((f) => f.path),
    );
  };

  const renderBackupFileRow = (file: LiveSaveFile, indented: boolean) => {
    const checked = selectedBackupFileSet.has(normalizePathKey(file.path));
    return (
      <label
        key={file.path}
        className={
          indented
            ? "flex cursor-pointer items-center gap-2.5 py-1.5 pr-2.5 pl-6 transition-colors hover:bg-muted/45"
            : "flex cursor-pointer items-center gap-2.5 px-2.5 py-1.5 transition-colors hover:bg-muted/45"
        }
      >
        <input
          type="checkbox"
          checked={checked}
          onChange={() => toggleBackupFile(file.path)}
          className="checkbox checkbox-xs checkbox-primary shrink-0"
        />
        <span
          title={file.path}
          className="min-w-0 flex-1 truncate font-mono text-xs text-foreground"
        >
          {file.name}
        </span>
        <span className="shrink-0 text-[11px] text-muted-foreground tabular-nums">
          {formatBytes(file.bytes)}
        </span>
      </label>
    );
  };

  const handleCreateCustomSnapshot = async (e?: React.FormEvent) => {
    e?.preventDefault();
    if (hasMultiBackupFiles && selectedBackupFiles.length === 0) return;
    setCreatingCustom(true);
    try {
      const pickedFiles =
        hasMultiBackupFiles &&
        selectedBackupFiles.length < uniqueLiveFiles.length
          ? selectedBackupFiles
          : undefined;
      const snap = await api.createCustomSnapshot(
        game.id,
        snapshotLabel.trim() || "手动快照",
        game.customSavePaths.length === 0 ? nonEmptyDetectedRootPaths : undefined,
        pickedFiles,
      );
      saveLastBackupSelection(
        game.id,
        pickedFiles ? pickedFiles.map(normalizePathKey) : null,
      );
      setSnapshotLabel("");
      setBackupPopoverOpen(false);
      setCustomDoneFlash(true);
      setTimeout(() => setCustomDoneFlash(false), 1800);
      await refreshSelectedGameData();
      pushToast(
        "success",
        `已创建快照（文件数 ${snap.fileCount}，大小 ${formatBytes(snap.totalBytes)}）`,
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setCreatingCustom(false);
    }
  };

  const handleRestoreSnapshot = async (snapId: string) => {
    setRestoringId(snapId);
    try {
      const res = await api.restoreCustomSnapshot(snapId);
      pushToast("success", `已还原 ${res.restoredFiles} 个存档文件`);
      setRestoredFlashId(snapId);
      setTimeout(() => setRestoredFlashId(null), 1800);
      void runLiveScan(false, true);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setRestoringId(null);
    }
  };

  const handleClickRestore = (snap: SaveSnapshot) => {
    if (isGameRunning) {
      setConfirmRestoreId(null);
      setRunningRestoreSnap(snap);
      return;
    }
    if (confirmRestoreId !== snap.id) {
      setConfirmRestoreId(snap.id);
      setTimeout(() => {
        setConfirmRestoreId((cur) => (cur === snap.id ? null : cur));
      }, 2800);
      return;
    }
    setConfirmRestoreId(null);
    void handleRestoreSnapshot(snap.id);
  };

  const startRenameSnap = (snap: SaveSnapshot) => {
    setRenamingSnapId(snap.id);
    setRenameSnapInput(snap.label);
    requestAnimationFrame(() => {
      const el = renameSnapInputRef.current;
      if (!el) return;
      el.focus();
      const len = el.value.length;
      el.setSelectionRange(len, len);
    });
  };

  const commitRenameSnap = async (snap: SaveSnapshot) => {
    if (savingSnapRename) return;
    const clean = renameSnapInput.trim();
    if (!clean || clean === snap.label) {
      setRenamingSnapId(null);
      return;
    }
    setSavingSnapRename(true);
    try {
      await api.updateSaveSnapshotLabel(snap.id, clean);
      await refreshSelectedGameData();
      setRenamingSnapId(null);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setSavingSnapRename(false);
    }
  };

  const handleDeleteSnapshot = async (snapId: string) => {
    if (confirmDeleteId !== snapId) {
      setConfirmDeleteId(snapId);
      setTimeout(() => {
        setConfirmDeleteId((cur) => (cur === snapId ? null : cur));
      }, 2800);
      return;
    }
    setConfirmDeleteId(null);
    try {
      await api.deleteSaveSnapshot(snapId);
      await refreshSelectedGameData();
      pushToast("success", "已删除快照");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  return (
    <Tabs
      value={saveTab}
      onValueChange={(v) => setSaveTab(v as "live" | "snapshots")}
      className="relative space-y-4"
    >
      {panelDragging && (
        <div className="pointer-events-none absolute -inset-2 z-20 flex items-center justify-center rounded-xl border-2 border-dashed border-accent bg-background/80 backdrop-blur-xs">
          <div className="flex items-center gap-2 rounded-lg bg-card px-4 py-2.5 shadow-sm ring-1 ring-border">
            <AppIcon name="folder-up" size={18} className="text-accent" />
            <span className="text-xs font-semibold text-foreground">
              松开导入外部存档
            </span>
          </div>
        </div>
      )}

      {syncStatus?.newerRemoteSaveSnapshotId && (
        <div className="alert alert-soft text-xs">
          <AppIcon name="arrow-left-right" size={14} className="shrink-0 text-accent" />
          <div className="min-w-0 flex-1">
            <span>
              检测到来自{" "}
              <strong className="font-medium text-foreground">
                {syncStatus.remoteDeviceName || "其他设备"}
              </strong>{" "}
              的较新存档
              {syncStatus.newerRemoteSaveLabel
                ? `（${syncStatus.newerRemoteSaveLabel}）`
                : ""}
            </span>
          </div>
          <Button
            type="button"
            variant="default"
            size="xs"
            disabled={applyingRemoteSave || isGameRunning}
            onClick={() => void handleApplyRemoteSave()}
          >
            {applyingRemoteSave ? "应用中..." : "一键应用"}
          </Button>
        </div>
      )}

      {/* Clean Single-Row Action Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <TabsList variant="underline">
          <TabsTrigger variant="underline" value="live">
            当前存档
            <span className="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground tabular-nums">
              {liveSaves.totalFiles}
            </span>
          </TabsTrigger>
          <TabsTrigger variant="underline" value="snapshots">
            历史快照
            <span className="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground tabular-nums">
              {snapshots.length}
            </span>
          </TabsTrigger>
        </TabsList>

        <div className="flex items-center gap-2">
          {/* Primary CTA: Create Snapshot Popover */}
          <Popover
            open={backupPopoverOpen}
            onOpenChange={handleBackupPopoverOpenChange}
          >
            <PopoverTrigger asChild>
              <Button
                variant="default"
                size="sm"
                disabled={creatingCustom || !canBackupNow}
              >
                <MorphToggleIcon
                  kind={{ type: "archive", done: customDoneFlash }}
                  size={14}
                />
                {creatingCustom ? "打包中..." : "备份存档"}
              </Button>
            </PopoverTrigger>
            <PopoverContent
              align="end"
              className={hasMultiBackupFiles ? "w-96 p-4" : "w-80 p-4"}
            >
              <form
                onSubmit={(e) => void handleCreateCustomSnapshot(e)}
                className="space-y-3"
              >
                <div className="text-xs font-semibold text-foreground">
                  创建当前存档快照
                </div>
                <Input
                  value={snapshotLabel}
                  onChange={(e) => setSnapshotLabel(e.target.value)}
                  placeholder="快照备注，如：进 DLC 前（可选）"
                />
                {hasMultiBackupFiles && (
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between gap-2 text-xs">
                      <div className="flex items-center gap-x-3 text-muted-foreground tabular-nums">
                        <span>
                          已选{" "}
                          <strong className="font-medium text-foreground">
                            {selectedBackupFiles.length}/{uniqueLiveFiles.length}
                          </strong>
                        </span>
                        <span>{formatBytes(selectedBackupBytes)}</span>
                      </div>
                      <button
                        type="button"
                        onClick={toggleAllBackupFiles}
                        className="cursor-pointer text-[11px] font-medium text-muted-foreground transition-colors hover:text-foreground"
                      >
                        {allBackupFilesSelected ? "取消全选" : "全选"}
                      </button>
                    </div>

                    <div className="overflow-hidden rounded-lg border border-border/75 bg-secondary/25">
                      <ScrollArea
                        className={hasMultiBackupGroups ? "max-h-64" : "max-h-48"}
                        viewportClassName={
                          hasMultiBackupGroups ? "max-h-64" : "max-h-48"
                        }
                      >
                        {hasMultiBackupGroups ? (
                          <div className="divide-y divide-border/60">
                            {backupFileGroups.map((group) => {
                              const selectedInGroupCount = group.files.filter((f) =>
                                selectedBackupFileSet.has(normalizePathKey(f.path)),
                              ).length;
                              const allSelectedInGroup =
                                selectedInGroupCount === group.files.length;
                              const groupTotalBytes = group.files.reduce(
                                (sum, f) => sum + f.bytes,
                                0,
                              );
                              return (
                                <div key={group.key}>
                                  <label
                                    title={group.path}
                                    className="flex cursor-pointer items-center gap-2.5 bg-muted/55 px-2.5 py-1.5 transition-colors hover:bg-muted/80"
                                  >
                                    <input
                                      type="checkbox"
                                      checked={allSelectedInGroup}
                                      ref={(el) => {
                                        if (el) {
                                          el.indeterminate =
                                            selectedInGroupCount > 0 &&
                                            !allSelectedInGroup;
                                        }
                                      }}
                                      onChange={() =>
                                        toggleBackupGroup(group.files)
                                      }
                                      className="checkbox checkbox-xs checkbox-primary shrink-0"
                                    />
                                    <span className="min-w-0 flex-1 truncate text-xs font-medium text-foreground">
                                      {group.label}
                                    </span>
                                    <div className="flex shrink-0 items-center gap-x-2.5 text-[11px] text-muted-foreground tabular-nums">
                                      <span>
                                        {selectedInGroupCount}/
                                        {group.files.length}
                                      </span>
                                      <span>{formatBytes(groupTotalBytes)}</span>
                                    </div>
                                  </label>
                                  <div className="divide-y divide-border/40">
                                    {group.files.map((file) =>
                                      renderBackupFileRow(file, true),
                                    )}
                                  </div>
                                </div>
                              );
                            })}
                          </div>
                        ) : (
                          <div className="divide-y divide-border/50">
                            {uniqueLiveFiles.map((file) =>
                              renderBackupFileRow(file, false),
                            )}
                          </div>
                        )}
                      </ScrollArea>
                    </div>
                  </div>
                )}
                <div className="flex justify-end gap-2">
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    onClick={() => setBackupPopoverOpen(false)}
                  >
                    取消
                  </Button>
                  <Button
                    type="submit"
                    size="xs"
                    disabled={
                      creatingCustom ||
                      (hasMultiBackupFiles && selectedBackupFiles.length === 0)
                    }
                  >
                    确认备份
                  </Button>
                </div>
              </form>
            </PopoverContent>
          </Popover>

          {/* Secondary Import Button + Low-Frequency Save Menu */}
          <Button variant="outline" size="sm" onClick={openImportDialog}>
            <AppIcon name="folder-up" size={14} />
            导入存档
          </Button>

          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                variant="outline"
                size="iconSm"
                aria-label="更多存档操作"
                title="更多存档操作"
              >
                <AppIcon name="ellipsis" size={14} />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-44">
              <DropdownMenuItem onSelect={() => setPathsDialogOpen(true)}>
                <AppIcon name="folder-cog" className="h-3.5 w-3.5 text-muted-foreground" />
                <span>存档目录</span>
                {isManualSaveDir ? (
                  <span className="ml-auto text-[11px] text-muted-foreground">
                    手动
                  </span>
                ) : ignoredSavePaths.length > 0 ? (
                  <span className="ml-auto text-[11px] text-muted-foreground tabular-nums">
                    已移除 {ignoredSavePaths.length}
                  </span>
                ) : null}
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                disabled={scanningLive}
                onSelect={() => void runLiveScan(true)}
              >
                <AppIcon name="refresh-cw" className="h-3.5 w-3.5 text-muted-foreground" />
                {scanningLive ? "扫描中..." : "重新扫描"}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>

      {/* Live Local Saves Tab — Unified Root-Grouped Cards */}
      <TabsContent value="live" className="space-y-4">
        {scanningLive && liveSaves.roots.length === 0 ? (
          <div className="flex items-center justify-center rounded-xl border border-border bg-card py-14">
            <span className="loading loading-spinner loading-sm text-accent" />
          </div>
        ) : liveSaves.roots.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-border py-14 text-center">
            <AppIcon
              name="archive"
              size={28}
              className="mb-2.5 h-7 w-7 text-muted-foreground/50"
            />
            <div className="text-sm font-medium text-foreground">
              未自动检测到当前存档
            </div>
            <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
              <Button
                variant="outline"
                size="sm"
                onClick={openImportDialog}
              >
                <AppIcon name="folder-up" className="h-3.5 w-3.5" />
                导入存档
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={() => void handlePickOverrideDir()}
              >
                <AppIcon name="folder-plus" className="h-3.5 w-3.5" />
                选择存档目录
              </Button>
              {!isManualSaveDir && ignoredSavePaths.length > 0 && (
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => void handleRestoreAllIgnoredSaveDirs()}
                >
                  <AppIcon name="rotate-ccw" className="h-3.5 w-3.5" />
                  恢复已移除目录 ({ignoredSavePaths.length})
                </Button>
              )}
              <Button
                variant="ghost"
                size="sm"
                onClick={() => void runLiveScan(true)}
              >
                <MorphToggleIcon kind={{ type: "scan", done: false }} size={14} />
                重新扫描
              </Button>
            </div>
          </div>
        ) : (
          <div className="space-y-4">
            {(() => {
              const hasLocalSaveRoots = liveSaves.roots.some(
                (r) => r.source !== "steam_userdata",
              );
              return liveSaves.roots.map((root) => {
                const rootFiles = liveSaves.files
                  .filter(
                    (f) => f.rootPath.toLowerCase() === root.path.toLowerCase(),
                  )
                  .sort(
                    (a, b) =>
                      b.modifiedAt - a.modifiedAt ||
                      a.name.localeCompare(b.name),
                  );
                const rootTabLabel =
                  root.source === "steam_userdata" &&
                  root.label.includes("本地")
                    ? "Steam 本地存档"
                    : (SOURCE_LABELS[root.source] ?? root.label);
                const isCollapsibleSteamRoot =
                  hasLocalSaveRoots && root.source === "steam_userdata";
                const isSteamRootCollapsed =
                  isCollapsibleSteamRoot && !expandedSteamRoots[root.path];
                if (isSteamRootCollapsed) {
                  return (
                    <div
                      key={root.path}
                      className="flex items-center justify-between gap-3 rounded-xl border border-border/80 bg-card/65 px-3.5 py-2.5 transition-colors hover:border-border hover:bg-card"
                    >
                      <button
                        type="button"
                        onClick={() =>
                          setExpandedSteamRoots((prev) => ({
                            ...prev,
                            [root.path]: true,
                          }))
                        }
                        className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 text-left"
                      >
                        <AppIcon
                          name="chevron-right"
                          size={13}
                          className="shrink-0 text-muted-foreground"
                        />
                        <span className="shrink-0 text-xs font-medium text-foreground">
                          {rootTabLabel}
                        </span>
                        <span className="shrink-0 rounded bg-muted px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground tabular-nums">
                          {root.fileCount}
                        </span>
                        <span
                          title={root.path}
                          className="min-w-0 flex-1 truncate font-mono text-[11px] text-muted-foreground"
                        >
                          {root.path}
                        </span>
                      </button>
                      <div className="flex shrink-0 items-center gap-3">
                        <span className="tabular-nums text-xs text-muted-foreground">
                          {formatBytes(root.totalBytes)}
                        </span>
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedSteamRoots((prev) => ({
                              ...prev,
                              [root.path]: true,
                            }))
                          }
                          className="cursor-pointer text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
                        >
                          展开
                        </button>
                        <button
                          type="button"
                          aria-label="打开目录"
                          title="打开目录"
                          onClick={() =>
                            void api.openInExplorer(root.path, false)
                          }
                          className="flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                        >
                          <AppIcon name="folder-open" size={13} />
                        </button>
                        <button
                          type="button"
                          aria-label="移出存档列表"
                          title="从列表移除此目录（不删本地文件，可在「存档目录」恢复）"
                          onClick={() => void handleRemoveSaveDir(root.path)}
                          className="flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground/65 transition-colors hover:bg-muted hover:text-destructive"
                        >
                          <AppIcon name="x" size={13} />
                        </button>
                      </div>
                    </div>
                  );
                }
                const rootExpanded = Boolean(expandedRoots[root.path]);
                const visibleFiles =
                  rootFiles.length > 8 && !rootExpanded
                    ? rootFiles.slice(0, 8)
                    : rootFiles;
                return (
                  <FolderTabCard
                    key={root.path}
                    tabLabel={rootTabLabel}
                    tabCount={root.fileCount}
                    subtitle={root.path}
                    onSubtitleClick={() => void handleCopySavePath(root.path)}
                    headerRight={
                      <div className="flex shrink-0 items-center gap-3">
                        <span className="tabular-nums text-xs text-muted-foreground">
                          {formatBytes(root.totalBytes)}
                        </span>
                        {isCollapsibleSteamRoot && (
                          <button
                            type="button"
                            onClick={() =>
                              setExpandedSteamRoots((prev) => ({
                                ...prev,
                                [root.path]: false,
                              }))
                            }
                            className="cursor-pointer text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
                          >
                            收起
                          </button>
                        )}
                        <CenterUnderline
                          onClick={() =>
                            void api.openInExplorer(root.path, false)
                          }
                          className="shrink-0 text-xs font-medium text-accent"
                        >
                          <AppIcon name="folder-open" className="h-3.5 w-3.5" />
                          打开目录
                        </CenterUnderline>
                        <button
                          type="button"
                          aria-label={
                            isManualSaveDir ? "移除手动目录" : "移出存档列表"
                          }
                          title={
                            isManualSaveDir
                              ? "移除手动目录并恢复自动识别（不删本地文件）"
                              : "从列表移除此目录（不删本地文件，可在「存档目录」恢复）"
                          }
                          onClick={() => void handleRemoveSaveDir(root.path)}
                          className="flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground/65 transition-colors hover:bg-muted hover:text-destructive"
                        >
                          <AppIcon name="x" size={13} />
                        </button>
                      </div>
                    }
                  >
                  {/* Files belonging to this save root */}
                  {rootFiles.length === 0 ? (
                    <div className="px-4 py-6 text-center text-xs text-muted-foreground">
                      该目录暂无文件
                    </div>
                  ) : (
                    <>
                      <table className="table table-sm w-full">
                        <thead>
                          <tr className="border-b border-border/60 text-xs text-muted-foreground">
                            <th className="font-medium">文件名</th>
                            <th className="w-24 font-medium">大小</th>
                            <th className="w-32 font-medium">修改时间</th>
                            <th className="w-10" aria-label="操作" />
                          </tr>
                        </thead>
                        <tbody>
                          {visibleFiles.map((file) => (
                            <tr
                              key={file.path}
                              className="group border-b border-border/50 last:border-0 hover:bg-muted/30"
                            >
                              <td className="max-w-sm">
                                <div className="flex items-center gap-2">
                                  <AppIcon
                                    name="file-text"
                                    className="h-3.5 w-3.5 shrink-0 text-accent"
                                  />
                                  <span
                                    title={file.path}
                                    className="truncate font-mono text-xs font-medium text-foreground"
                                  >
                                    {file.name}
                                  </span>
                                </div>
                              </td>
                              <td className="tabular-nums text-xs text-muted-foreground">
                                {formatBytes(file.bytes)}
                              </td>
                              <td className="tabular-nums text-xs text-muted-foreground">
                                {file.modifiedAt > 0
                                  ? formatTimestamp(file.modifiedAt)
                                  : "-"}
                              </td>
                              <td className="text-right">
                                <Button
                                  variant="ghost"
                                  size="iconSm"
                                  title="在资源管理器中定位"
                                  className="opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
                                  onClick={() =>
                                    void api.openInExplorer(file.path, true)
                                  }
                                >
                                  <AppIcon name="folder-open" className="h-3.5 w-3.5" />
                                </Button>
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                      {rootFiles.length > 8 && (
                        <div className="border-t border-border/50 bg-muted/20 px-4 py-2 text-center">
                          <button
                            type="button"
                            onClick={() =>
                              setExpandedRoots((prev) => ({
                                ...prev,
                                [root.path]: !rootExpanded,
                              }))
                            }
                            className="cursor-pointer text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
                          >
                            {rootExpanded
                              ? "收起部分文件"
                              : `展开其余 ${rootFiles.length - 8} 个文件（共 ${rootFiles.length} 个）`}
                          </button>
                        </div>
                      )}
                    </>
                  )}
                  </FolderTabCard>
                );
              });
            })()}
          </div>
        )}
      </TabsContent>

      {/* Historical Snapshots Tab */}
      <TabsContent value="snapshots">
        {snapshots.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-border py-14 text-center">
            <AppIcon
              name="archive"
              size={28}
              className="mb-2.5 h-7 w-7 text-muted-foreground/50"
            />
            <div className="text-sm font-medium text-foreground">
              暂无历史快照
            </div>
          </div>
        ) : (
          <div className="space-y-2.5">
            {snapshots.map((snap) => {
              const confirming = confirmDeleteId === snap.id;
              const confirmingRestore = confirmRestoreId === snap.id;
              const restored = restoredFlashId === snap.id;
              const isRenaming = renamingSnapId === snap.id;
              return (
                <SpotlightCard
                  key={snap.id}
                  active={snap.engine === "custom"}
                  className="overflow-hidden"
                >
                  <div className="group flex flex-wrap items-center justify-between gap-3 px-4 py-3">
                    <div className="flex min-w-0 flex-1 items-center gap-3.5">
                      <AppIcon
                        name="history"
                        size={18}
                        className="shrink-0 text-accent"
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-1.5">
                          {isRenaming ? (
                            <input
                              ref={renameSnapInputRef}
                              value={renameSnapInput}
                              onChange={(e) =>
                                setRenameSnapInput(e.target.value)
                              }
                              onBlur={() => void commitRenameSnap(snap)}
                              onKeyDown={(e) => {
                                if (e.key === "Enter") {
                                  e.preventDefault();
                                  void commitRenameSnap(snap);
                                } else if (e.key === "Escape") {
                                  e.preventDefault();
                                  setRenamingSnapId(null);
                                }
                              }}
                              disabled={savingSnapRename}
                              className="h-6 w-52 border-b border-foreground/70 bg-transparent px-0 text-[13px] font-semibold text-foreground outline-none caret-foreground"
                            />
                          ) : (
                            <>
                              <span
                                onDoubleClick={() => startRenameSnap(snap)}
                                title="双击重命名快照"
                                className="cursor-text truncate text-[13px] font-semibold text-foreground"
                              >
                                {snap.label}
                              </span>
                              <button
                                type="button"
                                aria-label="重命名快照"
                                title="重命名快照"
                                onClick={() => startRenameSnap(snap)}
                                className="flex h-5 w-5 cursor-pointer items-center justify-center rounded text-muted-foreground/70 opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 hover:bg-muted hover:text-foreground"
                              >
                                <AppIcon name="pencil" size={11} />
                              </button>
                            </>
                          )}
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-0.5 text-xs">
                          <span className="text-muted-foreground/75">
                            文件数{" "}
                            <span className="tabular-nums text-foreground/75">
                              {snap.fileCount}
                            </span>
                          </span>
                          <span className="text-muted-foreground/75">
                            大小{" "}
                            <span className="tabular-nums text-foreground/75">
                              {formatBytes(snap.totalBytes)}
                            </span>
                          </span>
                          <span className="tabular-nums text-muted-foreground/70">
                            {formatTimestamp(snap.createdAt)}
                          </span>
                        </div>
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5">
                      <Button
                        variant={confirmingRestore ? "default" : "outline"}
                        size="xs"
                        disabled={restoringId === snap.id}
                        onClick={() => handleClickRestore(snap)}
                      >
                        <MorphToggleIcon
                          kind={{ type: "restore", done: restored }}
                          size={13}
                        />
                        {restoringId === snap.id
                          ? "还原中..."
                          : confirmingRestore
                            ? "确认还原"
                            : "还原"}
                      </Button>
                      <Button
                        variant="ghost"
                        size="iconSm"
                        title="在资源管理器中定位"
                        onClick={() =>
                          void api.openInExplorer(snap.backupPath, true)
                        }
                      >
                        <AppIcon name="folder-open" className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        variant={confirming ? "destructive" : "ghost"}
                        size={confirming ? "xs" : "iconSm"}
                        title={confirming ? "再次点击确认删除" : "删除快照"}
                        onClick={() => void handleDeleteSnapshot(snap.id)}
                        className={
                          confirming
                            ? ""
                            : "text-muted-foreground hover:text-destructive"
                        }
                      >
                        <MorphToggleIcon
                          kind={{ type: "trash", confirming }}
                          size={14}
                        />
                      </Button>
                    </div>
                  </div>
                </SpotlightCard>
              );
            })}
          </div>
        )}
      </TabsContent>

      <Dialog open={pathsDialogOpen} onOpenChange={setPathsDialogOpen}>
        <DialogContent
          className="max-w-lg"
          onOpenAutoFocus={(ev) => ev.preventDefault()}
        >
          <DialogHeader>
            <DialogTitle>存档目录</DialogTitle>
          </DialogHeader>

          <div className="min-w-0 space-y-4">
            {activeSaveDirs.length > 0 ? (
              <div className="space-y-2">
                {activeSaveDirs.map((dir) => (
                  <div
                    key={dir.path}
                    className="flex w-full min-w-0 items-center gap-2.5 rounded-xl border border-border/80 bg-muted/45 px-3 py-2.5"
                  >
                    <span className="shrink-0 rounded-md bg-popover px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground ring-1 ring-border/60">
                      {dir.sourceLabel}
                    </span>
                    <span
                      title={dir.path}
                      className="min-w-0 flex-1 truncate font-mono text-[11px] text-foreground"
                    >
                      {dir.path}
                    </span>
                    <button
                      type="button"
                      aria-label="打开目录"
                      title="打开目录"
                      onClick={() => void api.openInExplorer(dir.path, false)}
                      className="shrink-0 cursor-pointer text-muted-foreground transition-colors hover:text-foreground"
                    >
                      <AppIcon name="folder-open" size={14} />
                    </button>
                    <button
                      type="button"
                      aria-label={isManualSaveDir ? "移除手动目录" : "移出列表"}
                      title={
                        isManualSaveDir
                          ? "移除手动目录并恢复自动识别（不删本地文件）"
                          : "移出识别列表（不删本地文件）"
                      }
                      onClick={() => void handleRemoveSaveDir(dir.path)}
                      className="shrink-0 cursor-pointer text-muted-foreground transition-colors hover:text-destructive"
                    >
                      <AppIcon name="x" size={14} />
                    </button>
                  </div>
                ))}
              </div>
            ) : (
              <div className="rounded-xl border border-dashed border-border py-6 text-center text-xs text-muted-foreground">
                未自动识别到存档目录
              </div>
            )}

            {ignoredSavePaths.length > 0 && (
              <div className="space-y-2 border-t border-border/60 pt-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-medium text-muted-foreground">
                    已移除的目录
                  </span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    onClick={() => void handleRestoreAllIgnoredSaveDirs()}
                  >
                    恢复全部
                  </Button>
                </div>
                <div className="space-y-1.5">
                  {ignoredSavePaths.map((path) => (
                    <div
                      key={path}
                      className="flex w-full min-w-0 items-center gap-2.5 rounded-xl border border-border/60 bg-muted/25 px-3 py-2"
                    >
                      <span
                        title={path}
                        className="min-w-0 flex-1 truncate font-mono text-[11px] text-muted-foreground"
                      >
                        {path}
                      </span>
                      <button
                        type="button"
                        aria-label="恢复识别此目录"
                        title="恢复识别此目录"
                        onClick={() => void handleRestoreIgnoredSaveDir(path)}
                        className="shrink-0 cursor-pointer text-muted-foreground transition-colors hover:text-foreground"
                      >
                        <AppIcon name="rotate-ccw" size={13} />
                      </button>
                    </div>
                  ))}
                </div>
              </div>
            )}

            <DialogFooter className="mt-4 justify-end border-t border-border/60 pt-4">
              {isManualSaveDir && (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => void handleResetSaveDir()}
                >
                  恢复自动
                </Button>
              )}
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => void handlePickOverrideDir()}
              >
                <AppIcon name="folder-open" size={14} />
                {activeSaveDirs.length > 0 ? "更改目录" : "选择目录"}
              </Button>
            </DialogFooter>
          </div>
        </DialogContent>
      </Dialog>

      <Dialog open={importDialogOpen} onOpenChange={setImportDialogOpen}>
        <DialogContent
          className="max-w-lg"
          onOpenAutoFocus={(ev) => ev.preventDefault()}
        >
          <DialogHeader>
            <DialogTitle>导入存档</DialogTitle>
          </DialogHeader>

          <form onSubmit={handleImportExternalSave} className="space-y-4">
            <div className="space-y-1.5">
              <label className="text-xs font-medium text-muted-foreground">
                存档来源
              </label>
              {importSourcePath ? (
                <div
                  className={`flex items-center gap-2.5 rounded-xl border px-3 py-2.5 transition-colors ${
                    importDragging
                      ? "border-accent bg-accent/10"
                      : "border-accent/35 bg-accent/5"
                  }`}
                >
                  <AppIcon
                    name="file-archive"
                    size={16}
                    className="shrink-0 text-accent"
                  />
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-xs font-medium text-foreground">
                      {importSourcePath.replace(/[/\\]+$/, "").split(/[/\\]/).pop() ||
                        importSourcePath}
                    </div>
                    <div
                      title={importSourcePath}
                      className="truncate text-[11px] text-muted-foreground"
                    >
                      {importSourcePath}
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    onClick={() => void handlePickImportFile()}
                  >
                    重选
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="iconSm"
                    aria-label="清除来源"
                    onClick={() => setImportSourcePath("")}
                    className="text-muted-foreground hover:text-foreground"
                  >
                    <AppIcon name="x" size={13} />
                  </Button>
                </div>
              ) : (
                <div
                  className={`rounded-xl border border-dashed px-4 py-5 text-center transition-colors ${
                    importDragging
                      ? "border-accent bg-accent/6"
                      : "border-border/80 bg-muted/25"
                  }`}
                >
                  <AppIcon
                    name="folder-up"
                    size={20}
                    className="mx-auto mb-2 text-muted-foreground/75"
                  />
                  <div className="text-xs text-muted-foreground">
                    {importDragging ? "松开即可导入" : "拖入存档文件夹或压缩包"}
                  </div>
                  <div className="mt-3 flex items-center justify-center gap-2">
                    <Button
                      type="button"
                      variant="outline"
                      size="xs"
                      onClick={() => void handlePickImportFolder()}
                    >
                      <AppIcon name="folder-open" size={13} />
                      选择文件夹
                    </Button>
                    <Button
                      type="button"
                      variant="outline"
                      size="xs"
                      onClick={() => void handlePickImportFile()}
                    >
                      <AppIcon name="file-archive" size={13} />
                      选择文件
                    </Button>
                  </div>
                </div>
              )}
            </div>

            <div className="space-y-1.5">
              <label className="text-xs font-medium text-muted-foreground">
                目标目录
              </label>
              {targetDirCandidates.length > 1 && (
                <div className="flex flex-wrap gap-1.5">
                  {targetDirCandidates.map((dir) => (
                    <Button
                      key={dir}
                      type="button"
                      size="xs"
                      variant={importTargetDir === dir ? "default" : "outline"}
                      onClick={() => setImportTargetDir(dir)}
                      className="max-w-full"
                    >
                      <span className="truncate">{dir}</span>
                    </Button>
                  ))}
                </div>
              )}
              <div className="flex gap-2">
                <Input
                  value={importTargetDir}
                  onChange={(e) => setImportTargetDir(e.target.value)}
                  placeholder="选择游戏的存档位置"
                  className="h-9"
                  required
                />
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-9 shrink-0"
                  onClick={() => void handlePickImportTargetDir()}
                >
                  <AppIcon name="folder-open" size={14} />
                  浏览
                </Button>
              </div>
            </div>

            <div className="space-y-1.5">
              <label className="text-xs font-medium text-muted-foreground">
                快照名称
              </label>
              <Input
                value={importLabel}
                onChange={(e) => setImportLabel(e.target.value)}
                placeholder="全CG存档"
                className="h-9"
              />
            </div>

            <DialogFooter className="mt-5 justify-between border-t border-border/60 pt-4">
              <label className="flex cursor-pointer items-center gap-2.5 text-xs text-foreground select-none">
                <Switch
                  checked={importApplyNow}
                  onCheckedChange={setImportApplyNow}
                />
                <span>立即应用到游戏</span>
              </label>

              <div className="flex items-center gap-2">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => setImportDialogOpen(false)}
                >
                  取消
                </Button>
                <Button
                  type="submit"
                  size="sm"
                  disabled={
                    importingSave ||
                    !importSourcePath.trim() ||
                    !importTargetDir.trim()
                  }
                >
                  {importingSave ? "导入中..." : "导入"}
                </Button>
              </div>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Running Game Warning Before Save Restore */}
      <Dialog
        open={Boolean(runningRestoreSnap)}
        onOpenChange={(v) => !v && setRunningRestoreSnap(null)}
      >
        <DialogContent
          className="max-w-sm border-warning/40"
          onOpenAutoFocus={(ev) => ev.preventDefault()}
        >
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2 text-warning">
              <AppIcon name="alert-triangle" size={18} />
              游戏正在运行
            </DialogTitle>
          </DialogHeader>
          <p className="text-xs leading-relaxed text-muted-foreground">
            「{game.name}」当前正在运行，直接还原快照「{runningRestoreSnap?.label}」可能被游戏内存或 Steam 云存档覆盖。建议先退出游戏后再还原。
          </p>
          <DialogFooter>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => setRunningRestoreSnap(null)}
            >
              取消
            </Button>
            <Button
              type="button"
              variant="destructive"
              size="sm"
              disabled={restoringId === runningRestoreSnap?.id}
              onClick={() => {
                const targetId = runningRestoreSnap?.id;
                setRunningRestoreSnap(null);
                if (targetId) void handleRestoreSnapshot(targetId);
              }}
            >
              仍然还原
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Tabs>
  );
}
