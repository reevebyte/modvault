import { open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { formatBytes, formatTimestamp } from "../lib/format";
import { api, extractErrorMessage } from "../lib/tauri";
import { useFileDropHandler } from "../lib/useFileDropRouter";
import { useAppStore } from "../store/useAppStore";
import type {
  ConflictItem,
  ExeCaptureSession,
  ExeCaptureStatus,
  Game,
  InspectPatchResult,
  IntegrityReport,
  Patch,
  PatchCategory,
  PatchFileDetail,
  PatchOpProgress,
  TargetDirOption,
} from "../types/models";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { Badge } from "./ui/badge";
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
import { FancyDropzone } from "./ui/FancyDropzone";
import { Input } from "./ui/input";
import { ScrollArea } from "./ui/scroll-area";
import { SegmentedTabs } from "./ui/segmented-tabs";
import { SpotlightCard } from "./ui/spotlight-card";
import { Switch } from "./ui/switch";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";

interface PatchPanelProps {
  game: Game;
  category: PatchCategory;
}

const FILE_STATUS_TEXT: Record<PatchFileDetail["status"], string> = {
  deployed: "已生效",
  inactive: "未启用",
  missing: "文件缺失",
  modified: "已被修改",
};

const FILE_STATUS_CLASS: Record<PatchFileDetail["status"], string> = {
  deployed: "text-accent font-medium",
  inactive: "text-muted-foreground",
  missing: "text-destructive font-medium",
  modified: "text-warning font-medium",
};

function normalizeSubdirInput(raw: string): string {
  return raw
    .trim()
    .replace(/\\/g, "/")
    .replace(/^\/+|\/+$/g, "");
}

function computeCommonDirPrefix(relPaths: string[]): string {
  if (relPaths.length === 0) return "";
  const firstIdx = relPaths[0].lastIndexOf("/");
  if (firstIdx <= 0) return "";
  let prefixSegs = relPaths[0].slice(0, firstIdx).split("/");
  for (let i = 1; i < relPaths.length; i += 1) {
    const idx = relPaths[i].lastIndexOf("/");
    if (idx <= 0) return "";
    const segs = relPaths[i].slice(0, idx).split("/");
    let matchLen = 0;
    const limit = Math.min(prefixSegs.length, segs.length);
    while (
      matchLen < limit &&
      segs[matchLen].toLowerCase() === prefixSegs[matchLen].toLowerCase()
    ) {
      matchLen += 1;
    }
    prefixSegs = prefixSegs.slice(0, matchLen);
    if (prefixSegs.length === 0) return "";
  }
  return prefixSegs.join("/");
}

function stripRelPrefixCi(relPath: string, prefix: string): string {
  if (!prefix) return relPath;
  const parts = relPath.split("/");
  const pParts = prefix.split("/");
  if (parts.length <= pParts.length) return relPath;
  for (let i = 0; i < pParts.length; i += 1) {
    if (parts[i].toLowerCase() !== pParts[i].toLowerCase()) {
      return relPath;
    }
  }
  return parts.slice(pParts.length).join("/");
}

export function PatchPanel({ game, category }: PatchPanelProps) {
  const {
    patches,
    syncReport,
    syncVaultNow,
    refreshGames,
    refreshSelectedGameData,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      patches: s.patches,
      syncReport: s.syncReport,
      syncVaultNow: s.syncVaultNow,
      refreshGames: s.refreshGames,
      refreshSelectedGameData: s.refreshSelectedGameData,
      pushToast: s.pushToast,
    })),
  );
  const [aligningSyncPlan, setAligningSyncPlan] = useState(false);

  const syncStatus =
    syncReport?.gameStatuses.find((s) => s.gameId === game.id) ?? null;

  const handleAlignRemotePatches = async () => {
    if (aligningSyncPlan) return;
    setAligningSyncPlan(true);
    try {
      const res = await api.applyRemoteSyncPlan(game.id, null, true);
      await Promise.all([refreshGames(), refreshSelectedGameData()]);
      void syncVaultNow(game.id, true);
      pushToast(
        "success",
        `已对齐补丁方案（启用 ${res.enabledPatches}，禁用 ${res.disabledPatches}）`,
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setAligningSyncPlan(false);
    }
  };

  const handleSwitchAlwaysSync = async () => {
    try {
      await api.updateGameSyncPatchPolicy(game.id, "always");
      await refreshGames();
      void syncVaultNow(game.id, false);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const [inspecting, setInspecting] = useState(false);
  const [panelDragging, setPanelDragging] = useState(false);
  const [inspectResult, setInspectResult] = useState<InspectPatchResult | null>(
    null,
  );
  const [pendingQueue, setPendingQueue] = useState<string[]>([]);
  const [queueTotal, setQueueTotal] = useState(0);
  const [importName, setImportName] = useState("");
  const [importVersion, setImportVersion] = useState("");
  const [importNotes, setImportNotes] = useState("");
  const [stripRoot, setStripRoot] = useState(true);
  const [targetSubdir, setTargetSubdir] = useState("");
  const [importing, setImporting] = useState(false);

  const [busyPatchId, setBusyPatchId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [conflictModal, setConflictModal] = useState<{
    patch: Patch;
    conflicts: ConflictItem[];
  } | null>(null);

  const [integrityReport, setIntegrityReport] =
    useState<IntegrityReport | null>(null);
  const [verifying, setVerifying] = useState(false);
  const [verifyState, setVerifyState] = useState<"idle" | "ok" | "warn">(
    "idle",
  );
  const [redeploying, setRedeploying] = useState(false);
  const [disablingAll, setDisablingAll] = useState(false);
  const [verifyProgress, setVerifyProgress] =
    useState<PatchOpProgress | null>(null);
  const [cardMenuAnchor, setCardMenuAnchor] = useState<{
    patchId: string;
    x: number;
    y: number;
  } | null>(null);
  const [pendingDeleteModalPatch, setPendingDeleteModalPatch] =
    useState<Patch | null>(null);

  // Auto-appearing filter bar state (shown when categoryPatches.length > 5)
  const [listSearch, setListSearch] = useState("");
  const [onlyEnabled, setOnlyEnabled] = useState(false);

  // Click-to-open Detail & Edit Dialog state
  const [detailPatch, setDetailPatch] = useState<Patch | null>(null);
  const [detailTab, setDetailTab] = useState<"info" | "files">("info");
  const [detailFileLimit, setDetailFileLimit] = useState(100);
  const [editName, setEditName] = useState("");
  const [editVersion, setEditVersion] = useState("");
  const [editNotes, setEditNotes] = useState("");
  const [savingDetail, setSavingDetail] = useState(false);
  const [detailFiles, setDetailFiles] = useState<PatchFileDetail[]>([]);
  const [loadingDetailFiles, setLoadingDetailFiles] = useState(false);
  const [detailFileSearch, setDetailFileSearch] = useState("");
  const [initialDetailSubdir, setInitialDetailSubdir] = useState("");
  const [editTargetSubdir, setEditTargetSubdir] = useState("");
  const [detailDirOptions, setDetailDirOptions] = useState<TargetDirOption[]>(
    [],
  );
  const [optimisticEnabled, setOptimisticEnabled] = useState<
    Record<string, boolean>
  >({});
  const [slowBusyPatchId, setSlowBusyPatchId] = useState<string | null>(null);

  const [exePreparing, setExePreparing] = useState<{ exeName: string } | null>(
    null,
  );
  const [exeCapture, setExeCapture] = useState<ExeCaptureSession | null>(null);
  const [exeCaptureName, setExeCaptureName] = useState("");
  const [exeCaptureVersion, setExeCaptureVersion] = useState("");
  const [exeCaptureStatus, setExeCaptureStatus] = useState<ExeCaptureStatus>({
    addedFiles: 0,
    modifiedFiles: 0,
    totalBytes: 0,
  });
  const [exeLaunched, setExeLaunched] = useState(false);
  const [exeRunning, setExeRunning] = useState(false);
  const [exeNoChangesNotice, setExeNoChangesNotice] = useState(false);
  const [finalizingExe, setFinalizingExe] = useState(false);
  const [exeProgress, setExeProgress] = useState<PatchOpProgress | null>(null);
  const [patchOpProgress, setPatchOpProgress] =
    useState<PatchOpProgress | null>(null);
  const finalizingExeRef = useRef(false);
  const busyPatchIdRef = useRef<string | null>(null);
  busyPatchIdRef.current = busyPatchId;
  const activeExeSessionIdRef = useRef<string | null>(null);
  const exeLaunchedRef = useRef(false);
  exeLaunchedRef.current = exeLaunched;
  const exeRunningRef = useRef(false);
  exeRunningRef.current = exeRunning;
  const stablePollRef = useRef<{ sig: string; count: number } | null>(null);
  const finalizeExeCaptureRef = useRef<(sessionId: string) => Promise<void>>(
    async () => {},
  );
  const exeCaptureNameRef = useRef("");
  exeCaptureNameRef.current = exeCaptureName;
  const exeCaptureVersionRef = useRef("");
  exeCaptureVersionRef.current = exeCaptureVersion;
  const exeCaptureStatusRef = useRef<ExeCaptureStatus>(exeCaptureStatus);
  exeCaptureStatusRef.current = exeCaptureStatus;
  const captureSeqRef = useRef(0);

  const cleanupActiveExeCapture = useCallback(() => {
    captureSeqRef.current += 1;
    const sessionId = activeExeSessionIdRef.current;
    if (!sessionId) return;
    activeExeSessionIdRef.current = null;
    void api.cancelExeCapture(sessionId).catch(() => {});
  }, []);

  useEffect(() => {
    setListSearch("");
    setOnlyEnabled(false);
    setDetailPatch(null);
    setOptimisticEnabled({});
    setExePreparing(null);
    setExeCapture(null);
    setExeRunning(false);
    setExeNoChangesNotice(false);
    setExeProgress(null);
    setPatchOpProgress(null);
    setVerifyProgress(null);
    setCardMenuAnchor(null);
    setPendingDeleteModalPatch(null);
    stablePollRef.current = null;
    cleanupActiveExeCapture();
  }, [game.id, category, cleanupActiveExeCapture]);

  useEffect(() => {
    if (
      typeof window === "undefined" ||
      !("__TAURI_INTERNALS__" in window)
    ) {
      return;
    }
    let unlisten: (() => void) | undefined;
    let mounted = true;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<PatchOpProgress>("patch-op-progress", (event) => {
          if (!mounted || !event.payload) return;
          const payload = event.payload;
          if (payload.op === "exe_prepare" && payload.targetId === game.id) {
            setExeProgress(payload);
          } else if (
            payload.op === "exe_finalize" &&
            payload.targetId === activeExeSessionIdRef.current
          ) {
            setExeProgress(payload);
          } else if (
            (payload.op === "enable" || payload.op === "disable") &&
            payload.targetId === busyPatchIdRef.current
          ) {
            setPatchOpProgress(payload);
          } else if (
            (payload.op === "verify" || payload.op === "redeploy") &&
            payload.targetId === game.id
          ) {
            setVerifyProgress(payload);
          }
        }),
      )
      .then((fn) => {
        if (mounted) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});
    return () => {
      mounted = false;
      unlisten?.();
    };
  }, [game.id]);

  useEffect(() => {
    return () => {
      cleanupActiveExeCapture();
    };
  }, [cleanupActiveExeCapture]);

  useEffect(() => {
    if (!exeCapture || finalizingExe) return;
    let active = true;
    const sessionId = exeCapture.sessionId;

    const pollCapture = () => {
      void api
        .scanExeCapture(sessionId)
        .then((res) => {
          if (!active) return;
          setExeCaptureStatus(res);
          const hasChanges = res.addedFiles + res.modifiedFiles > 0;
          if (!hasChanges) {
            stablePollRef.current = null;
            return;
          }
          setExeNoChangesNotice(false);
          if (
            exeLaunchedRef.current &&
            !exeRunningRef.current &&
            !finalizingExeRef.current
          ) {
            const sig = `${res.addedFiles}:${res.modifiedFiles}:${res.totalBytes}`;
            if (stablePollRef.current?.sig === sig) {
              stablePollRef.current.count += 1;
            } else {
              stablePollRef.current = { sig, count: 1 };
            }
            if (stablePollRef.current.count >= 2) {
              void finalizeExeCaptureRef.current(sessionId);
            }
          } else {
            stablePollRef.current = null;
          }
        })
        .catch(() => {});
    };

    pollCapture();
    const timer = window.setInterval(pollCapture, 2000);
    window.addEventListener("focus", pollCapture);
    return () => {
      active = false;
      window.clearInterval(timer);
      window.removeEventListener("focus", pollCapture);
    };
  }, [exeCapture, finalizingExe]);

  const categoryPatches = patches.filter(
    (p) => (p.category ?? "mod") === category,
  );
  const categoryLabel = category === "patch" ? "补丁" : "Mod";
  const otherCategory: PatchCategory = category === "patch" ? "mod" : "patch";
  const otherLabel = otherCategory === "patch" ? "补丁" : "Mod";

  const openDetailModal = useCallback(
    async (patch: Patch) => {
      setDetailPatch(patch);
      setDetailTab("info");
      setDetailFileLimit(100);
      setEditName(patch.name);
      setEditVersion(patch.version);
      setEditNotes(patch.notes);
      setDetailFileSearch("");
      setDetailFiles([]);
      setInitialDetailSubdir("");
      setEditTargetSubdir("");
      setDetailDirOptions([]);
      setLoadingDetailFiles(true);
      try {
        const [list, options] = await Promise.all([
          api.listPatchFiles(patch.id),
          api.listGameTargetDirOptions(game.id),
        ]);
        setDetailFiles(list);
        setDetailDirOptions(options);
        const prefix = computeCommonDirPrefix(list.map((f) => f.relPath));
        setInitialDetailSubdir(prefix);
        setEditTargetSubdir(prefix);
      } catch (err) {
        pushToast("error", extractErrorMessage(err));
      } finally {
        setLoadingDetailFiles(false);
      }
    },
    [game.id, pushToast],
  );

  const normalizedEditSubdir = normalizeSubdirInput(editTargetSubdir);
  const subdirChanged =
    !loadingDetailFiles &&
    normalizedEditSubdir.toLowerCase() !== initialDetailSubdir.toLowerCase();

  const handleSaveDetail = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!detailPatch) return;
    setSavingDetail(true);
    try {
      const metadataChanged =
        editName.trim() !== detailPatch.name ||
        editVersion.trim() !== detailPatch.version ||
        editNotes.trim() !== detailPatch.notes;

      if (metadataChanged) {
        await api.updatePatchMetadata(
          detailPatch.id,
          editName,
          editVersion,
          editNotes,
        );
      }

      if (subdirChanged) {
        const relocateRes = await api.relocatePatch(
          detailPatch.id,
          normalizedEditSubdir,
        );
        await refreshSelectedGameData();
        setIntegrityReport(null);
        setVerifyState("idle");
        setDetailPatch(null);

        if (!relocateRes.reenabled && relocateRes.conflicts.length > 0) {
          setConflictModal({
            patch: relocateRes.patch,
            conflicts: relocateRes.conflicts,
          });
          pushToast("warning", "部署目录已更改，但新位置存在文件冲突");
        } else {
          pushToast(
            "success",
            relocateRes.reenabled
              ? `已更改部署目录并重新部署（${relocateRes.deployedFiles} 个文件）`
              : "已更改部署目录",
          );
        }
        return;
      }

      if (metadataChanged) {
        await refreshSelectedGameData();
        pushToast("success", "已保存更改");
      }
      setDetailPatch(null);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setSavingDetail(false);
    }
  };

  const handleOpenDetailDeployedDir = async () => {
    if (!game.dirExists) return;
    const base = game.installDir.replace(/[\\/]+$/, "");
    const targetDir = initialDetailSubdir
      ? `${base}\\${initialDetailSubdir.replace(/\//g, "\\")}`
      : base;
    const seen = new Set<string>();
    const itemPaths: string[] = [];
    for (const f of detailFiles) {
      if (f.status !== "deployed" && f.status !== "modified") continue;
      const tail = stripRelPrefixCi(f.relPath, initialDetailSubdir);
      const firstSeg = tail.split("/")[0];
      if (!firstSeg) continue;
      const key = firstSeg.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      itemPaths.push(`${targetDir}\\${firstSeg}`);
    }
    try {
      await api.openFolderAndSelectItems(targetDir, itemPaths);
    } catch {
      try {
        await api.openInExplorer(base, false);
      } catch (err) {
        pushToast("error", extractErrorMessage(err));
      }
    }
  };

  const inspectSingleSource = useCallback(
    async (sourcePath: string, restQueue: string[]) => {
      const cleaned = sourcePath.trim();
      if (cleaned.toLowerCase().endsWith(".exe")) {
        if (useAppStore.getState().bgExeFinalize) {
          pushToast("info", "当前有补丁正在后台入库，请等待完成后再导入新的安装程序");
          return;
        }
        cleanupActiveExeCapture();
        const seq = captureSeqRef.current;
        const exeName = cleaned.split(/[/\\]/).pop() || "patch.exe";
        setExeCapture(null);
        setExeLaunched(false);
        setExeRunning(false);
        setExeNoChangesNotice(false);
        setExeProgress(null);
        stablePollRef.current = null;
        setExeCaptureStatus({ addedFiles: 0, modifiedFiles: 0, totalBytes: 0 });
        setExePreparing({ exeName });
        try {
          const session = await api.prepareExeCapture(game.id, cleaned);
          if (captureSeqRef.current !== seq) {
            void api.cancelExeCapture(session.sessionId).catch(() => {});
            return;
          }
          activeExeSessionIdRef.current = session.sessionId;
          setExeCapture(session);
          setExeCaptureName(session.suggestedName);
          setExeCaptureVersion(session.suggestedVersion || "");
        } catch (err) {
          if (captureSeqRef.current === seq) {
            pushToast("error", extractErrorMessage(err));
            if (restQueue.length > 0) {
              const [next, ...tail] = restQueue;
              setPendingQueue(tail);
              void inspectSingleSource(next, tail);
            } else {
              setPendingQueue([]);
              setQueueTotal(0);
            }
          }
        } finally {
          if (captureSeqRef.current === seq) {
            setExePreparing(null);
            setExeProgress(null);
          }
        }
        return;
      }

      setInspecting(true);
      try {
        const res = await api.inspectPatchSource(sourcePath, game.id);
        setInspectResult(res);
        setImportName(res.suggestedName);
        setImportVersion(res.suggestedVersion || "");
        setImportNotes("");
        setStripRoot(res.suggestedStripRoot);
        setTargetSubdir(res.suggestedTargetSubdir);
      } catch (err) {
        pushToast("error", extractErrorMessage(err));
        if (restQueue.length > 0) {
          const [next, ...tail] = restQueue;
          setPendingQueue(tail);
          void inspectSingleSource(next, tail);
        } else {
          setPendingQueue([]);
          setQueueTotal(0);
        }
      } finally {
        setInspecting(false);
      }
    },
    [game.id, pushToast, cleanupActiveExeCapture],
  );

  const handleSelectSources = useCallback(
    async (paths: string[]) => {
      if (paths.length === 0) return;
      const [first, ...rest] = paths;
      setQueueTotal(paths.length);
      setPendingQueue(rest);
      await inspectSingleSource(first, rest);
    },
    [inspectSingleSource],
  );

  useFileDropHandler({
    id: `patch-panel-${category}`,
    priority: 10,
    enabled:
      categoryPatches.length > 0 &&
      !inspecting &&
      !exePreparing &&
      !exeCapture &&
      game.dirExists,
    onDragState: setPanelDragging,
    onDrop: (paths) => {
      if (paths.length > 0) {
        void handleSelectSources(paths);
      }
    },
  });

  const handlePickArchive = async () => {
    if (inspecting || !game.dirExists) return;
    const selected = await open({
      multiple: true,
      directory: false,
      title: `选择${categoryLabel}压缩包或安装程序`,
      filters: [
        { name: "压缩包与安装程序", extensions: ["zip", "7z", "rar", "exe"] },
      ],
    });
    if (Array.isArray(selected) && selected.length > 0) {
      void handleSelectSources(selected);
    } else if (typeof selected === "string") {
      void handleSelectSources([selected]);
    }
  };

  const handlePickFolder = async () => {
    if (inspecting || !game.dirExists) return;
    const selected = await open({
      multiple: false,
      directory: true,
      title: `选择${categoryLabel}文件夹`,
    });
    if (typeof selected === "string") {
      void handleSelectSources([selected]);
    }
  };

  const advanceOrCloseQueue = useCallback(() => {
    setInspectResult(null);
    cleanupActiveExeCapture();
    if (pendingQueue.length > 0) {
      const [next, ...tail] = pendingQueue;
      setPendingQueue(tail);
      void inspectSingleSource(next, tail);
    } else {
      setQueueTotal(0);
    }
  }, [pendingQueue, inspectSingleSource, cleanupActiveExeCapture]);

  const cancelAllQueue = useCallback(() => {
    setInspectResult(null);
    setPendingQueue([]);
    setQueueTotal(0);
    cleanupActiveExeCapture();
  }, [cleanupActiveExeCapture]);

  const handleCancelExeCapture = () => {
    if (exeRunningRef.current || finalizingExeRef.current) return;
    if (exePreparing) {
      void api.cancelExePrepare(game.id).catch(() => {});
    }
    setExePreparing(null);
    setExeCapture(null);
    setExeRunning(false);
    setExeNoChangesNotice(false);
    setExeProgress(null);
    stablePollRef.current = null;
    advanceOrCloseQueue();
  };

  const finalizeExeCaptureSession = async (
    sessionId: string,
    overrideStatus?: ExeCaptureStatus,
  ) => {
    if (finalizingExeRef.current) return;
    if (activeExeSessionIdRef.current !== sessionId) return;
    if (useAppStore.getState().bgExeFinalize) {
      pushToast("info", "当前有补丁正在后台入库，请等待完成");
      return;
    }
    finalizingExeRef.current = true;
    const status = overrideStatus ?? exeCaptureStatusRef.current;
    const patchName = exeCaptureNameRef.current;
    const version = exeCaptureVersionRef.current;

    activeExeSessionIdRef.current = null;
    stablePollRef.current = null;
    setExeCapture(null);
    setExeRunning(false);
    setExeNoChangesNotice(false);
    setExeProgress(null);
    setFinalizingExe(false);
    setPendingQueue([]);
    setQueueTotal(0);
    finalizingExeRef.current = false;

    void useAppStore.getState().startExeFinalize({
      sessionId,
      gameId: game.id,
      gameName: game.name,
      patchName,
      version,
      category,
      addedFiles: status.addedFiles,
      modifiedFiles: status.modifiedFiles,
      totalBytes: status.totalBytes,
    });
  };

  finalizeExeCaptureRef.current = finalizeExeCaptureSession;

  const handleLaunchExeInstaller = async () => {
    if (!exeCapture || exeRunning || finalizingExeRef.current) return;
    const sessionId = exeCapture.sessionId;
    setExeLaunched(true);
    setExeRunning(true);
    setExeNoChangesNotice(false);
    stablePollRef.current = null;
    try {
      const waitRes = await api.launchAndWaitExeInstaller(sessionId);
      setExeRunning(false);
      if (activeExeSessionIdRef.current !== sessionId) return;
      if (waitRes.exited && waitRes.hasChanges) {
        const nextStatus = {
          addedFiles: waitRes.addedFiles,
          modifiedFiles: waitRes.modifiedFiles,
          totalBytes: waitRes.totalBytes,
        };
        setExeCaptureStatus(nextStatus);
        await finalizeExeCaptureSession(sessionId, nextStatus);
      } else if (waitRes.exited && !waitRes.hasChanges) {
        setExeNoChangesNotice(true);
      }
    } catch (err) {
      setExeRunning(false);
      pushToast("error", extractErrorMessage(err));
    }
  };

  const pickGameSubdir = async (onPicked: (subdir: string) => void) => {
    const picked = await open({
      directory: true,
      multiple: false,
      defaultPath: game.dirExists ? game.installDir : undefined,
      title: "选择游戏内的目标部署子目录",
    });
    if (typeof picked !== "string") return;

    const normGame = game.installDir.replace(/\\/g, "/").replace(/\/+$/, "");
    const normPicked = picked.replace(/\\/g, "/").replace(/\/+$/, "");
    const gameLower = normGame.toLowerCase();
    const pickedLower = normPicked.toLowerCase();

    if (pickedLower === gameLower) {
      onPicked("");
    } else if (pickedLower.startsWith(`${gameLower}/`)) {
      onPicked(normPicked.slice(normGame.length + 1));
    } else {
      pushToast("warning", "请选择当前游戏安装目录内的子文件夹");
    }
  };

  const normalizedSubdir = normalizeSubdirInput(targetSubdir);

  const renderTargetSubdirBox = (
    value: string,
    onChange: (next: string) => void,
    options: TargetDirOption[],
    badgeText?: string | null,
    labelText = "部署目标子目录",
  ) => {
    const cleanValue = normalizeSubdirInput(value);
    return (
      <div className="space-y-2 rounded-xl border border-border/80 bg-secondary/35 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <label className="text-xs font-medium text-foreground">
            {labelText}
          </label>
          {badgeText && <Badge variant="accent">{badgeText}</Badge>}
        </div>

        <div className="flex gap-2">
          <Input
            value={value}
            onChange={(e) => onChange(e.target.value)}
            placeholder="留空部署到游戏根目录，如 Game 或 Game/mods"
            className="text-xs"
          />
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => void pickGameSubdir(onChange)}
          >
            <AppIcon name="folder-open" className="h-3.5 w-3.5" />
            浏览
          </Button>
        </div>

        {options.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {options.map((opt) => {
              const active =
                cleanValue.toLowerCase() === opt.relPath.toLowerCase();
              return (
                <button
                  key={opt.relPath || "__root__"}
                  type="button"
                  onClick={() => onChange(opt.relPath)}
                  className={`cursor-pointer rounded-md border px-2 py-0.5 text-[11px] transition-colors ${
                    active
                      ? "border-accent/60 bg-accent/14 font-medium text-accent"
                      : "border-border bg-card text-muted-foreground hover:text-foreground"
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        )}
      </div>
    );
  };

  const submitImport = async (andEnable: boolean) => {
    if (!inspectResult) return;
    setImporting(true);
    try {
      const created = await api.importPatch({
        gameId: game.id,
        sourcePath: inspectResult.sourcePath,
        name: importName,
        version: importVersion,
        notes: importNotes,
        stripRoot,
        targetSubdir: normalizedSubdir || undefined,
        category,
      });

      if (andEnable) {
        const enRes = await api.enablePatch(created.id, false);
        await refreshSelectedGameData();
        setIntegrityReport(null);
        setVerifyState("idle");
        if (!enRes.applied && enRes.conflicts.length > 0) {
          advanceOrCloseQueue();
          setConflictModal({ patch: created, conflicts: enRes.conflicts });
          return;
        }
        pushToast(
          "success",
          `已导入并启用「${created.name}」（部署 ${enRes.deployedFiles} 个文件）`,
        );
      } else {
        await refreshSelectedGameData();
        pushToast("success", `已导入「${created.name}」`);
      }

      advanceOrCloseQueue();
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setImporting(false);
    }
  };

  const handleConfirmImport = (e: React.FormEvent) => {
    e.preventDefault();
    void submitImport(false);
  };

  const handleTogglePatch = async (patch: Patch) => {
    if (busyPatchId === patch.id || !game.dirExists) return;
    const currentEnabled = optimisticEnabled[patch.id] ?? patch.enabled;
    const nextEnabled = !currentEnabled;

    setOptimisticEnabled((prev) => ({ ...prev, [patch.id]: nextEnabled }));
    busyPatchIdRef.current = patch.id;
    setBusyPatchId(patch.id);
    setPatchOpProgress(null);
    const slowTimer = window.setTimeout(() => {
      setSlowBusyPatchId(patch.id);
    }, 250);

    try {
      if (currentEnabled) {
        await api.disablePatch(patch.id);
        await refreshSelectedGameData();
        setIntegrityReport(null);
        setVerifyState("idle");
      } else {
        const res = await api.enablePatch(patch.id, false);
        if (!res.applied && res.conflicts.length > 0) {
          setOptimisticEnabled((prev) => ({
            ...prev,
            [patch.id]: currentEnabled,
          }));
          setConflictModal({ patch, conflicts: res.conflicts });
        } else {
          await refreshSelectedGameData();
          setIntegrityReport(null);
          setVerifyState("idle");
        }
      }
    } catch (err) {
      setOptimisticEnabled((prev) => ({
        ...prev,
        [patch.id]: currentEnabled,
      }));
      pushToast("error", extractErrorMessage(err));
    } finally {
      window.clearTimeout(slowTimer);
      setSlowBusyPatchId((cur) => (cur === patch.id ? null : cur));
      busyPatchIdRef.current = null;
      setBusyPatchId(null);
      setPatchOpProgress(null);
      setOptimisticEnabled((prev) => {
        const next = { ...prev };
        delete next[patch.id];
        return next;
      });
    }
  };

  const handleForceOverride = async () => {
    if (!conflictModal) return;
    const { patch } = conflictModal;
    busyPatchIdRef.current = patch.id;
    setBusyPatchId(patch.id);
    setPatchOpProgress(null);
    try {
      const res = await api.enablePatch(patch.id, true);
      setConflictModal(null);
      await refreshSelectedGameData();
      setIntegrityReport(null);
      setVerifyState("idle");
      pushToast(
        "success",
        `已覆盖启用「${patch.name}」（${res.deployedFiles} 个文件）`,
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      busyPatchIdRef.current = null;
      setBusyPatchId(null);
      setPatchOpProgress(null);
    }
  };

  const handleDeletePatch = async (patch: Patch) => {
    if (confirmDeleteId !== patch.id) {
      setConfirmDeleteId(patch.id);
      setTimeout(() => {
        setConfirmDeleteId((cur) => (cur === patch.id ? null : cur));
      }, 2800);
      return;
    }
    setConfirmDeleteId(null);
    setBusyPatchId(patch.id);
    try {
      await api.deletePatch(patch.id);
      if (detailPatch?.id === patch.id) {
        setDetailPatch(null);
      }
      await refreshSelectedGameData();
      pushToast("success", `已删除「${patch.name}」`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      busyPatchIdRef.current = null;
      setBusyPatchId(null);
      setPatchOpProgress(null);
    }
  };

  const handleSwitchCategory = async (patch: Patch) => {
    setBusyPatchId(patch.id);
    try {
      await api.updatePatchCategory(patch.id, otherCategory);
      if (detailPatch?.id === patch.id) {
        setDetailPatch(null);
      }
      await refreshSelectedGameData();
      pushToast("success", `已将「${patch.name}」移至 ${otherLabel}`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      busyPatchIdRef.current = null;
      setBusyPatchId(null);
      setPatchOpProgress(null);
    }
  };

  const handleConfirmModalDelete = async () => {
    const target = pendingDeleteModalPatch;
    if (!target) return;
    busyPatchIdRef.current = target.id;
    setBusyPatchId(target.id);
    try {
      await api.deletePatch(target.id);
      if (detailPatch?.id === target.id) {
        setDetailPatch(null);
      }
      setPendingDeleteModalPatch(null);
      await refreshSelectedGameData();
      pushToast("success", `已删除「${target.name}」`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      busyPatchIdRef.current = null;
      setBusyPatchId(null);
      setPatchOpProgress(null);
    }
  };

  const handleVerifyIntegrity = async () => {
    setVerifying(true);
    setVerifyProgress(null);
    try {
      const report = await api.verifyGamePatches(game.id);
      setIntegrityReport(report);
      if (report.issues.length === 0) {
        setVerifyState("ok");
        setTimeout(() => setVerifyState("idle"), 2000);
        pushToast("success", `完整性校验通过（${report.checkedFiles} 个文件）`);
      } else {
        setVerifyState("warn");
        pushToast("warning", `发现 ${report.issues.length} 个文件被修改或缺失`);
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setVerifying(false);
      setVerifyProgress(null);
    }
  };

  const handleRedeploy = async () => {
    setRedeploying(true);
    setVerifyProgress(null);
    try {
      const count = await api.redeployGamePatches(game.id);
      setIntegrityReport(null);
      setVerifyState("ok");
      setTimeout(() => setVerifyState("idle"), 2000);
      pushToast("success", `已重新部署 ${count} 个文件`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setRedeploying(false);
      setVerifyProgress(null);
    }
  };

  const handleDisableCategoryAll = async () => {
    if (disablingAll) return;
    setDisablingAll(true);
    try {
      const active = categoryPatches
        .filter((p) => p.enabled)
        .sort((a, b) => (b.enableOrder ?? 0) - (a.enableOrder ?? 0));
      for (const p of active) {
        await api.disablePatch(p.id);
      }
      await refreshSelectedGameData();
      setIntegrityReport(null);
      setVerifyState("idle");
      pushToast("success", `已禁用全部${categoryLabel}并还原`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setDisablingAll(false);
    }
  };

  const enabledInCategoryCount = categoryPatches.filter((p) => p.enabled).length;
  const anyEnabledInGame = patches.some((p) => p.enabled);

  const showFilterBar = categoryPatches.length > 5;
  const searchLower = listSearch.trim().toLowerCase();
  const displayedPatches = categoryPatches.filter((p) => {
    if (onlyEnabled && !p.enabled) return false;
    if (!searchLower) return true;
    return (
      p.name.toLowerCase().includes(searchLower) ||
      p.version.toLowerCase().includes(searchLower) ||
      p.notes.toLowerCase().includes(searchLower)
    );
  });

  const detailSearchLower = detailFileSearch.trim().toLowerCase();
  const filteredDetailFiles = detailSearchLower
    ? detailFiles.filter((f) =>
        f.relPath.toLowerCase().includes(detailSearchLower),
      )
    : detailFiles;

  return (
    <div className="relative space-y-4">
      {syncStatus &&
        (syncStatus.patchPlanDiffEnable > 0 ||
          syncStatus.patchPlanDiffDisable > 0) && (
          <div className="alert alert-soft text-xs">
            <AppIcon
              name="arrow-left-right"
              size={14}
              className="shrink-0 text-accent"
            />
            <div className="min-w-0 flex-1">
              <span>
                检测到来自{" "}
                <strong className="font-medium text-foreground">
                  {syncStatus.remoteDeviceName || "其他设备"}
                </strong>{" "}
                的补丁方案差异（待启用 {syncStatus.patchPlanDiffEnable} 项，待禁用{" "}
                {syncStatus.patchPlanDiffDisable} 项）
              </span>
            </div>
            <Button
              type="button"
              variant="default"
              size="xs"
              disabled={aligningSyncPlan || !game.dirExists}
              onClick={() => void handleAlignRemotePatches()}
            >
              {aligningSyncPlan ? "对齐中..." : "一键对齐"}
            </Button>
          </div>
        )}

      {syncStatus &&
        syncStatus.skippedPatches.length > 0 &&
        game.syncPatchPolicy === "inherit" && (
          <div className="flex items-center justify-between gap-3 rounded-xl border border-border/75 bg-secondary/25 px-3.5 py-2 text-xs text-muted-foreground">
            <span>
              有 {syncStatus.skippedPatches.length} 个补丁超过自动同步体积上限未同步
            </span>
            <Button
              type="button"
              variant="outline"
              size="xs"
              onClick={() => void handleSwitchAlwaysSync()}
            >
              此游戏改为始终同步
            </Button>
          </div>
        )}

      {categoryPatches.length === 0 ? (
        <FancyDropzone
          onSelectPaths={(paths) => void handleSelectSources(paths)}
          disabled={inspecting || !game.dirExists}
        />
      ) : (
        <>
          {panelDragging && (
            <div className="pointer-events-none absolute -inset-2 z-20 flex items-center justify-center rounded-xl border-2 border-dashed border-accent bg-background/80 backdrop-blur-xs">
              <div className="flex items-center gap-2 rounded-lg bg-card px-4 py-2.5 shadow-sm ring-1 ring-border">
                <AppIcon name="file-archive" size={18} className="text-accent" />
                <span className="text-xs font-semibold text-foreground">
                  松开导入到{categoryLabel}
                </span>
              </div>
            </div>
          )}

          {/* Clean Frameless Toolbar Matching SavePanel */}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-3 text-xs text-muted-foreground">
              <span>
                已启用{" "}
                <strong className="font-semibold text-foreground tabular-nums">
                  {enabledInCategoryCount}
                </strong>{" "}
                / {categoryPatches.length}
              </span>
            </div>

            <div className="flex items-center gap-2">
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={inspecting || !game.dirExists}
                  >
                    <AppIcon name="plus" size={14} />
                    导入{categoryLabel}
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-44">
                  <DropdownMenuItem onSelect={() => void handlePickArchive()}>
                    <AppIcon
                      name="file-archive"
                      className="h-3.5 w-3.5 text-muted-foreground"
                    />
                    导入压缩包 / 安装程序
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handlePickFolder()}>
                    <AppIcon
                      name="folder-up"
                      className="h-3.5 w-3.5 text-muted-foreground"
                    />
                    导入文件夹
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>

              {anyEnabledInGame && (
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button
                      variant="outline"
                      size="iconSm"
                      aria-label="更多操作"
                      title="更多操作"
                    >
                      <AppIcon name="ellipsis" size={14} />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" className="w-40">
                    <DropdownMenuItem
                      disabled={verifying}
                      onSelect={() => void handleVerifyIntegrity()}
                    >
                      <MorphToggleIcon
                        kind={{ type: "verify", state: verifyState }}
                        size={13}
                        className="text-muted-foreground"
                      />
                      {verifying ? "校验中..." : "校验完整性"}
                    </DropdownMenuItem>
                    {enabledInCategoryCount > 0 && (
                      <>
                        <DropdownMenuSeparator />
                        <DropdownMenuItem
                          disabled={disablingAll}
                          onSelect={() => void handleDisableCategoryAll()}
                          className="text-destructive focus:bg-destructive/10 focus:text-destructive"
                        >
                          <AppIcon name="package-x" className="h-3.5 w-3.5" />
                          {disablingAll ? "禁用中..." : "全部禁用"}
                        </DropdownMenuItem>
                      </>
                    )}
                  </DropdownMenuContent>
                </DropdownMenu>
              )}
            </div>
          </div>
        </>
      )}

      {(verifying || redeploying) && verifyProgress && (
        <div className="space-y-2 rounded-xl border border-border/75 bg-secondary/35 px-3.5 py-2.5 text-xs text-muted-foreground">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2">
              <span className="loading loading-spinner loading-xs text-foreground" />
              <span>{verifyProgress.label || (redeploying ? "正在重新部署" : "正在校验文件")}...</span>
            </div>
            {verifyProgress.total > 0 && (
              <span className="font-mono text-[11px] tabular-nums text-foreground/80">
                {verifyProgress.done.toLocaleString()} /{" "}
                {verifyProgress.total.toLocaleString()} (
                {Math.min(
                  100,
                  Math.round(
                    (verifyProgress.done / verifyProgress.total) * 100,
                  ),
                )}
                %)
              </span>
            )}
          </div>
          {verifyProgress.total > 0 && (
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/70">
              <div
                className="h-full rounded-full bg-foreground/75 transition-[width] duration-150"
                style={{
                  width: `${Math.min(100, Math.round((verifyProgress.done / verifyProgress.total) * 100))}%`,
                }}
              />
            </div>
          )}
        </div>
      )}

      {integrityReport && integrityReport.issues.length > 0 && (
        <div className="alert alert-warning alert-soft text-xs">
          <AppIcon name="alert-triangle" className="h-4 w-4 shrink-0" />
          <span>{integrityReport.issues.length} 个文件不一致</span>
          <Button
            size="xs"
            variant="outline"
            onClick={() => void handleRedeploy()}
            disabled={redeploying}
          >
            <AppIcon
              name="refresh-cw"
              className={`h-3 w-3 ${redeploying ? "animate-spin" : ""}`}
            />
            重新部署
          </Button>
        </div>
      )}

      {showFilterBar && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="relative w-56">
            <AppIcon
              name="search"
              className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
            />
            <Input
              value={listSearch}
              onChange={(e) => setListSearch(e.target.value)}
              placeholder={`筛选${categoryLabel}...`}
              className="h-8 pr-7 pl-8 text-xs"
            />
            {listSearch && (
              <button
                type="button"
                onClick={() => setListSearch("")}
                aria-label="清除搜索"
                className="absolute top-1/2 right-2 -translate-y-1/2 cursor-pointer text-muted-foreground hover:text-foreground"
              >
                <MorphToggleIcon
                  kind={{ type: "search", hasQuery: true }}
                  size={13}
                />
              </button>
            )}
          </div>

          <Button
            variant={onlyEnabled ? "default" : "outline"}
            size="xs"
            onClick={() => setOnlyEnabled((v) => !v)}
          >
            仅看已启用 ({enabledInCategoryCount})
          </Button>
        </div>
      )}

      {categoryPatches.length > 0 && displayedPatches.length === 0 ? (
        <div className="flex items-center justify-between rounded-xl border border-dashed border-border px-4 py-6 text-xs text-muted-foreground">
          <span>没有匹配的{categoryLabel}</span>
          <Button
            variant="ghost"
            size="xs"
            onClick={() => {
              setListSearch("");
              setOnlyEnabled(false);
            }}
          >
            重置筛选
          </Button>
        </div>
      ) : (
        displayedPatches.length > 0 && (
          <div className="space-y-2.5">
            {displayedPatches.map((patch) => {
              const busy = busyPatchId === patch.id;
              const slowBusy = slowBusyPatchId === patch.id;
              const confirming = confirmDeleteId === patch.id;
              const isEnabled = optimisticEnabled[patch.id] ?? patch.enabled;
              const cardMenuOpen = cardMenuAnchor?.patchId === patch.id;

              return (
                <DropdownMenu
                  key={patch.id}
                  open={cardMenuOpen}
                  onOpenChange={(open) => {
                    if (!open) setCardMenuAnchor(null);
                  }}
                >
                  <div
                    onContextMenu={(e) => {
                      e.preventDefault();
                      const rect = e.currentTarget.getBoundingClientRect();
                      const x = Math.max(
                        8,
                        Math.min(rect.width - 8, e.clientX - rect.left),
                      );
                      const y = Math.max(
                        8,
                        Math.min(rect.height - 8, e.clientY - rect.top),
                      );
                      setCardMenuAnchor({ patchId: patch.id, x, y });
                    }}
                    className="relative"
                  >
                    <DropdownMenuTrigger asChild>
                      <span
                        aria-hidden="true"
                        style={
                          cardMenuOpen && cardMenuAnchor
                            ? { left: cardMenuAnchor.x, top: cardMenuAnchor.y }
                            : { right: 16, top: "50%" }
                        }
                        className="pointer-events-none absolute h-0 w-0"
                      />
                    </DropdownMenuTrigger>
                    <SpotlightCard
                      active={isEnabled}
                      className="overflow-hidden"
                    >
                      <div className="group flex items-center justify-between gap-3 px-4 py-3 transition-colors hover:bg-muted/30">
                        <button
                          type="button"
                          onClick={() => void openDetailModal(patch)}
                          className="flex min-w-0 flex-1 cursor-pointer items-center gap-3.5 text-left"
                        >
                          <MorphToggleIcon
                            kind={
                              category === "mod"
                                ? { type: "mod", enabled: isEnabled }
                                : { type: "patch", enabled: isEnabled }
                            }
                            size={18}
                            className={`shrink-0 ${
                              isEnabled
                                ? "text-accent"
                                : "text-muted-foreground"
                            }`}
                          />

                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="truncate text-[13px] font-semibold text-foreground">
                                {patch.name}
                              </span>
                              {patch.version && (
                                <Badge className="font-mono text-[10px]">
                                  v{patch.version}
                                </Badge>
                              )}
                            </div>

                            <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-0.5 text-xs">
                              <span className="text-muted-foreground/75">
                                文件数{" "}
                                <span className="tabular-nums text-foreground/75">
                                  {patch.fileCount}
                                </span>
                              </span>
                              <span className="text-muted-foreground/75">
                                大小{" "}
                                <span className="tabular-nums text-foreground/75">
                                  {formatBytes(patch.totalBytes)}
                                </span>
                              </span>
                              <span className="tabular-nums text-muted-foreground/70">
                                {formatTimestamp(patch.createdAt)}
                              </span>
                              {patch.notes && (
                                <span className="truncate text-muted-foreground/80">
                                  {patch.notes}
                                </span>
                              )}
                            </div>
                          </div>
                        </button>

                        <div className="flex shrink-0 items-center gap-2.5">
                          {slowBusy && (
                            <div className="flex items-center gap-1.5">
                              <span className="loading loading-spinner loading-xs text-accent" />
                              {patchOpProgress?.targetId === patch.id &&
                                patchOpProgress.total > 0 && (
                                  <span className="font-mono text-[11px] tabular-nums text-muted-foreground">
                                    {Math.min(
                                      100,
                                      Math.round(
                                        (patchOpProgress.done /
                                          patchOpProgress.total) *
                                          100,
                                      ),
                                    )}
                                    %
                                  </span>
                                )}
                            </div>
                          )}

                          <Tooltip>
                            <TooltipTrigger asChild>
                              <div className="flex items-center">
                                <Switch
                                  checked={isEnabled}
                                  disabled={!game.dirExists}
                                  onCheckedChange={() =>
                                    void handleTogglePatch(patch)
                                  }
                                  aria-label={isEnabled ? "禁用并还原" : "启用"}
                                />
                              </div>
                            </TooltipTrigger>
                            <TooltipContent side="top">
                              {isEnabled
                                ? "已启用，点击禁用并还原"
                                : "未启用，点击部署"}
                            </TooltipContent>
                          </Tooltip>

                          <Button
                            variant={confirming ? "destructive" : "ghost"}
                            size={confirming ? "xs" : "iconSm"}
                            disabled={busy}
                            title={
                              confirming
                                ? "再次点击确认删除"
                                : `删除此${categoryLabel}`
                            }
                            onClick={() => void handleDeletePatch(patch)}
                            className={
                              confirming
                                ? ""
                                : "text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 hover:text-destructive"
                            }
                          >
                            <MorphToggleIcon
                              kind={{ type: "trash", confirming }}
                              size={14}
                            />
                            {confirming && "确认"}
                          </Button>
                        </div>
                      </div>
                      {slowBusy &&
                        patchOpProgress?.targetId === patch.id &&
                        patchOpProgress.total > 0 && (
                          <div className="h-0.5 w-full overflow-hidden bg-border/60">
                            <div
                              className="h-full bg-foreground/70 transition-[width] duration-150"
                              style={{
                                width: `${Math.min(100, Math.round((patchOpProgress.done / patchOpProgress.total) * 100))}%`,
                              }}
                            />
                          </div>
                        )}
                    </SpotlightCard>
                  </div>

                  <DropdownMenuContent
                    align="start"
                    side="bottom"
                    sideOffset={4}
                    onCloseAutoFocus={(ev) => ev.preventDefault()}
                  >
                    <DropdownMenuItem
                      disabled={!game.dirExists || busy}
                      onSelect={() => void handleTogglePatch(patch)}
                    >
                      <AppIcon
                        name={isEnabled ? "package-x" : "play"}
                        size={13}
                        className="text-muted-foreground"
                      />
                      <span>{isEnabled ? "禁用并还原" : "启用"}</span>
                    </DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => void openDetailModal(patch)}>
                      <AppIcon
                        name="pencil"
                        size={13}
                        className="text-muted-foreground"
                      />
                      <span>详情与部署目录</span>
                    </DropdownMenuItem>
                    <DropdownMenuItem
                      disabled={busy}
                      onSelect={() => void handleSwitchCategory(patch)}
                    >
                      <AppIcon
                        name="arrow-left-right"
                        size={13}
                        className="text-muted-foreground"
                      />
                      <span>移至{otherLabel}</span>
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem
                      disabled={busy}
                      onSelect={() => setPendingDeleteModalPatch(patch)}
                      className="text-destructive focus:bg-destructive/10 focus:text-destructive"
                    >
                      <AppIcon
                        name="trash-2"
                        size={13}
                        className="text-destructive"
                      />
                      <span>删除此{categoryLabel}...</span>
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              );
            })}
          </div>
        )
      )}

      {/* Detail & Edit Dialog */}
      <Dialog
        open={Boolean(detailPatch)}
        onOpenChange={(v) => !v && setDetailPatch(null)}
      >
        <DialogContent className="flex max-h-[85vh] max-w-xl flex-col overflow-hidden">
          {detailPatch && (
            <>
              <DialogHeader className="shrink-0">
                <DialogTitle className="flex items-center gap-2">
                  <MorphToggleIcon
                    kind={
                      detailPatch.category === "mod"
                        ? { type: "mod", enabled: detailPatch.enabled }
                        : { type: "patch", enabled: detailPatch.enabled }
                    }
                    size={18}
                    className={
                      detailPatch.enabled
                        ? "text-accent"
                        : "text-muted-foreground"
                    }
                  />
                  <span>
                    {detailPatch.category === "mod" ? "Mod 详情" : "补丁详情"}
                  </span>
                </DialogTitle>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-0.5 text-xs text-muted-foreground">
                  <span
                    className={
                      detailPatch.enabled
                        ? "font-medium text-accent"
                        : "text-muted-foreground"
                    }
                  >
                    {detailPatch.enabled ? "已启用" : "未启用"}
                  </span>
                  <span>
                    文件数{" "}
                    <span className="tabular-nums text-foreground/80">
                      {detailPatch.fileCount}
                    </span>
                  </span>
                  <span>
                    大小{" "}
                    <span className="tabular-nums text-foreground/80">
                      {formatBytes(detailPatch.totalBytes)}
                    </span>
                  </span>
                  <span className="tabular-nums">
                    {formatTimestamp(detailPatch.createdAt)}
                  </span>
                </div>
              </DialogHeader>

              <form
                onSubmit={handleSaveDetail}
                className="flex min-h-0 flex-1 flex-col gap-3.5 overflow-hidden"
              >
                <SegmentedTabs
                  items={[
                    { id: "info", label: "基本信息" },
                    {
                      id: "files",
                      label: "包含文件",
                      count: detailFiles.length || detailPatch.fileCount,
                    },
                  ]}
                  value={detailTab}
                  onValueChange={setDetailTab}
                  layoutId="patch-detail-tab"
                  className="shrink-0"
                />

                <div className="min-h-0 flex-1 overflow-y-auto pr-1">
                  {detailTab === "info" ? (
                    <div className="space-y-3.5">
                      <div className="grid grid-cols-3 gap-3">
                        <div className="col-span-2 space-y-1.5">
                          <label className="text-xs font-medium text-foreground">
                            名称
                          </label>
                          <Input
                            value={editName}
                            onChange={(e) => setEditName(e.target.value)}
                            required
                          />
                        </div>
                        <div className="space-y-1.5">
                          <label className="text-xs font-medium text-foreground">
                            版本
                          </label>
                          <Input
                            value={editVersion}
                            onChange={(e) => setEditVersion(e.target.value)}
                            placeholder="1.0"
                          />
                        </div>
                      </div>

                      <div className="space-y-1.5">
                        <label className="text-xs font-medium text-foreground">
                          备注
                        </label>
                        <Input
                          value={editNotes}
                          onChange={(e) => setEditNotes(e.target.value)}
                          placeholder="可选"
                        />
                      </div>

                      {!loadingDetailFiles &&
                        detailFiles.length > 0 &&
                        renderTargetSubdirBox(
                          editTargetSubdir,
                          setEditTargetSubdir,
                          detailDirOptions,
                          subdirChanged ? "保存后自动迁移" : null,
                          "部署目录",
                        )}
                    </div>
                  ) : (
                    <div className="space-y-2.5">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="text-xs font-medium text-foreground">
                          已匹配 {filteredDetailFiles.length} /{" "}
                          {detailFiles.length || detailPatch.fileCount}
                        </span>

                        <div className="flex items-center gap-2">
                          {detailFiles.length > 8 && (
                            <div className="relative w-44">
                              <AppIcon
                                name="search"
                                className="pointer-events-none absolute top-1/2 left-2.5 h-3 w-3 -translate-y-1/2 text-muted-foreground"
                              />
                              <Input
                                value={detailFileSearch}
                                onChange={(e) => {
                                  setDetailFileSearch(e.target.value);
                                  setDetailFileLimit(100);
                                }}
                                placeholder="筛选文件路径..."
                                className="h-7 pl-7 text-[11px]"
                              />
                            </div>
                          )}
                          {game.dirExists && (
                            <Button
                              type="button"
                              variant="ghost"
                              size="xs"
                              onClick={() => void handleOpenDetailDeployedDir()}
                            >
                              <AppIcon name="folder-open" className="h-3 w-3" />
                              打开目录
                            </Button>
                          )}
                        </div>
                      </div>

                      {loadingDetailFiles ? (
                        <div className="flex items-center justify-center rounded-lg border border-border bg-muted/45 py-8">
                          <span className="loading loading-spinner loading-xs text-accent" />
                        </div>
                      ) : filteredDetailFiles.length === 0 ? (
                        <div className="rounded-lg border border-dashed border-border py-6 text-center text-xs text-muted-foreground">
                          无匹配文件
                        </div>
                      ) : (
                        <div className="overflow-hidden rounded-lg border border-border bg-muted/45">
                          <div className="divide-y divide-border/50">
                            {filteredDetailFiles
                              .slice(0, detailFileLimit)
                              .map((f) => {
                                const canLocate =
                                  !subdirChanged &&
                                  (f.status === "deployed" ||
                                    f.status === "modified");
                                const previewTail = subdirChanged
                                  ? stripRelPrefixCi(
                                      f.relPath,
                                      initialDetailSubdir,
                                    )
                                  : f.relPath;
                                return (
                                  <div
                                    key={f.relPath}
                                    className="flex items-center justify-between gap-3 px-3 py-1.5 text-[11px] hover:bg-muted/40"
                                  >
                                    <div className="flex min-w-0 flex-1 items-center gap-2">
                                      <span
                                        title={
                                          subdirChanged
                                            ? normalizedEditSubdir
                                              ? `${normalizedEditSubdir}/${previewTail}`
                                              : previewTail
                                            : f.relPath
                                        }
                                        className="truncate font-mono text-foreground/90"
                                      >
                                        {subdirChanged ? (
                                          <>
                                            {normalizedEditSubdir && (
                                              <span className="font-medium text-accent">
                                                {normalizedEditSubdir}/
                                              </span>
                                            )}
                                            <span>{previewTail}</span>
                                          </>
                                        ) : (
                                          f.relPath
                                        )}
                                      </span>
                                      {!subdirChanged && f.hasOriginalBackup && (
                                        <Badge
                                          variant="secondary"
                                          className="shrink-0 text-[10px]"
                                        >
                                          已备份原版
                                        </Badge>
                                      )}
                                    </div>

                                    <div className="flex shrink-0 items-center gap-2.5">
                                      <span
                                        className={`text-[10px] ${
                                          subdirChanged
                                            ? "font-medium text-accent"
                                            : FILE_STATUS_CLASS[f.status]
                                        }`}
                                      >
                                        {subdirChanged
                                          ? "将迁移"
                                          : FILE_STATUS_TEXT[f.status]}
                                      </span>
                                      <span className="w-16 text-right tabular-nums text-muted-foreground">
                                        {formatBytes(f.sizeBytes)}
                                      </span>
                                      {canLocate && (
                                        <button
                                          type="button"
                                          title="在游戏目录中定位"
                                          onClick={() =>
                                            void api.openInExplorer(
                                              f.deployedAbsPath,
                                              true,
                                            )
                                          }
                                          className="cursor-pointer rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                                        >
                                          <AppIcon
                                            name="folder-open"
                                            className="h-3.5 w-3.5"
                                          />
                                        </button>
                                      )}
                                    </div>
                                  </div>
                                );
                              })}
                          </div>
                          {filteredDetailFiles.length > detailFileLimit && (
                            <div className="border-t border-border/60 bg-card/50 px-3 py-2 text-center">
                              <Button
                                type="button"
                                variant="ghost"
                                size="xs"
                                onClick={() =>
                                  setDetailFileLimit((n) => n + 200)
                                }
                              >
                                显示更多（已显示{" "}
                                {detailFileLimit} / {filteredDetailFiles.length}
                                ）
                              </Button>
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  )}
                </div>

                <DialogFooter className="mt-0 flex shrink-0 items-center justify-between gap-2 border-t border-border/60 pt-3 sm:justify-between">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={savingDetail || busyPatchId === detailPatch.id}
                    onClick={() => void handleSwitchCategory(detailPatch)}
                    className="text-muted-foreground"
                  >
                    <AppIcon name="arrow-left-right" className="h-3.5 w-3.5" />
                    移至{otherLabel}
                  </Button>

                  <div className="flex items-center gap-2">
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      onClick={() => setDetailPatch(null)}
                    >
                      取消
                    </Button>
                    <Button
                      type="submit"
                      size="sm"
                      disabled={savingDetail || !editName.trim()}
                    >
                      {savingDetail ? "保存中..." : "保存更改"}
                    </Button>
                  </div>
                </DialogFooter>
              </form>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Confirm Delete Modal (Triggered from Card Context Menu) */}
      <Dialog
        open={Boolean(pendingDeleteModalPatch)}
        onOpenChange={(v) => !v && setPendingDeleteModalPatch(null)}
      >
        <DialogContent
          className="max-w-sm"
          onOpenAutoFocus={(ev) => ev.preventDefault()}
        >
          <DialogHeader>
            <DialogTitle>删除{categoryLabel}</DialogTitle>
          </DialogHeader>
          <p className="text-xs leading-relaxed text-muted-foreground">
            确定要删除「{pendingDeleteModalPatch?.name}」吗？若当前处于启用状态，将自动禁用并还原原版文件。
          </p>
          <DialogFooter>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={busyPatchId === pendingDeleteModalPatch?.id}
              onClick={() => setPendingDeleteModalPatch(null)}
            >
              取消
            </Button>
            <Button
              type="button"
              variant="destructive"
              size="sm"
              disabled={busyPatchId === pendingDeleteModalPatch?.id}
              onClick={() => void handleConfirmModalDelete()}
            >
              {busyPatchId === pendingDeleteModalPatch?.id
                ? "删除中..."
                : "确认删除"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Import Preview Dialog (Context-Aware Category, Zero Classifier Tabs) */}
      <Dialog
        open={Boolean(inspectResult)}
        onOpenChange={(v) => !v && cancelAllQueue()}
      >
        <DialogContent className="max-w-xl">
          {inspectResult && (
            <>
              <DialogHeader>
                <div className="flex items-center gap-2">
                  <DialogTitle>
                    {category === "mod" ? "导入 Mod 预览" : "导入补丁预览"}
                  </DialogTitle>
                  {queueTotal > 1 && (
                    <Badge variant="accent" className="tabular-nums">
                      {queueTotal - pendingQueue.length} / {queueTotal}
                    </Badge>
                  )}
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-0.5 text-xs text-muted-foreground">
                  <span>{inspectResult.sourceKind.toUpperCase()}</span>
                  <span>
                    文件数{" "}
                    <span className="tabular-nums text-foreground/80">
                      {inspectResult.fileCount}
                    </span>
                  </span>
                  <span>
                    大小{" "}
                    <span className="tabular-nums text-foreground/80">
                      {formatBytes(inspectResult.totalBytes)}
                    </span>
                  </span>
                </div>
              </DialogHeader>

              <form onSubmit={handleConfirmImport} className="space-y-3.5">
                <div className="grid grid-cols-3 gap-3">
                  <div className="col-span-2 space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      名称
                    </label>
                    <Input
                      value={importName}
                      onChange={(e) => setImportName(e.target.value)}
                      required
                    />
                  </div>
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      版本
                    </label>
                    <Input
                      value={importVersion}
                      onChange={(e) => setImportVersion(e.target.value)}
                      placeholder="1.0"
                    />
                  </div>
                </div>

                {/* Universal Target Subdir Alignment */}
                {renderTargetSubdirBox(
                  targetSubdir,
                  setTargetSubdir,
                  inspectResult.targetDirOptions,
                  inspectResult.alignmentReason,
                )}

                {inspectResult.detectedRootFolder && (
                  <label className="flex cursor-pointer items-center gap-2.5 rounded-lg border border-accent/35 bg-accent/10 p-2.5 text-xs font-medium text-foreground">
                    <input
                      type="checkbox"
                      checked={stripRoot}
                      onChange={(e) => setStripRoot(e.target.checked)}
                      className="checkbox checkbox-xs checkbox-primary"
                    />
                    剥离包装目录「{inspectResult.detectedRootFolder}/」
                  </label>
                )}

                <ScrollArea
                  className="max-h-40 rounded-lg border border-border bg-muted/50"
                  viewportClassName="max-h-40 p-3 font-mono text-[11px]"
                >
                  {inspectResult.files.slice(0, 80).map((f) => {
                    const prefix = inspectResult.detectedRootFolder;
                    const stripped =
                      stripRoot &&
                      prefix &&
                      f.relPath.startsWith(`${prefix}/`)
                        ? f.relPath.slice(prefix.length + 1)
                        : f.relPath;
                    return (
                      <div
                        key={f.relPath}
                        className="flex items-center justify-between gap-2 py-0.5 text-foreground/85"
                      >
                        <span className="truncate">
                          {normalizedSubdir && (
                            <span className="font-medium text-accent">
                              {normalizedSubdir}/
                            </span>
                          )}
                          <span>{stripped}</span>
                        </span>
                        <span className="tabular-nums shrink-0 text-muted-foreground">
                          {formatBytes(f.sizeBytes)}
                        </span>
                      </div>
                    );
                  })}
                  {inspectResult.files.length > 80 && (
                    <div className="pt-1 text-center text-muted-foreground">
                      另有 {inspectResult.files.length - 80} 个文件
                    </div>
                  )}
                </ScrollArea>

                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    备注
                  </label>
                  <Input
                    value={importNotes}
                    onChange={(e) => setImportNotes(e.target.value)}
                    placeholder="可选"
                  />
                </div>

                <DialogFooter className="gap-2">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={
                      pendingQueue.length > 0
                        ? advanceOrCloseQueue
                        : cancelAllQueue
                    }
                  >
                    {pendingQueue.length > 0 ? "跳过此项" : "取消"}
                  </Button>
                  <Button
                    type="submit"
                    variant="outline"
                    size="sm"
                    disabled={importing}
                  >
                    仅导入
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    disabled={importing}
                    onClick={() => void submitImport(true)}
                  >
                    {importing ? "处理中..." : "导入并启用"}
                  </Button>
                </DialogFooter>
              </form>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Conflict Resolution Dialog */}
      <Dialog
        open={Boolean(conflictModal)}
        onOpenChange={(v) => !v && setConflictModal(null)}
      >
        <DialogContent className="max-w-lg border-warning/40">
          {conflictModal && (
            <>
              <DialogHeader>
                <DialogTitle className="flex items-center gap-2 text-warning">
                  <AppIcon name="shield-alert" size={20} className="h-5 w-5" />
                  文件冲突 ({conflictModal.conflicts.length} 项)
                </DialogTitle>
              </DialogHeader>

              <ScrollArea
                className="max-h-52 rounded-lg border border-border bg-muted/60"
                viewportClassName="max-h-52 p-3 font-mono text-[11px]"
              >
                {conflictModal.conflicts.map((c) => (
                  <div
                    key={c.relPath}
                    className="flex items-center justify-between gap-2 py-1"
                  >
                    <span className="truncate text-foreground">{c.relPath}</span>
                    <Badge variant="warning" className="shrink-0">
                      {c.conflictingPatchName}
                    </Badge>
                  </div>
                ))}
              </ScrollArea>

              <DialogFooter>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => setConflictModal(null)}
                >
                  取消
                </Button>
                <Button
                  type="button"
                  size="sm"
                  onClick={() => void handleForceOverride()}
                >
                  覆盖并启用
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* EXE Installer Direct-Capture Dialog */}
      <Dialog
        open={Boolean(exePreparing) || Boolean(exeCapture)}
        onOpenChange={(v) => !v && handleCancelExeCapture()}
      >
        <DialogContent
          hideCloseButton={exeRunning}
          className="max-w-lg"
          onOpenAutoFocus={(ev) => ev.preventDefault()}
          onInteractOutside={(ev) => ev.preventDefault()}
          onPointerDownOutside={(ev) => ev.preventDefault()}
          onEscapeKeyDown={(ev) => {
            if (
              exePreparing ||
              exeRunning ||
              finalizingExe ||
              exeCaptureStatus.addedFiles + exeCaptureStatus.modifiedFiles > 0
            ) {
              ev.preventDefault();
            }
          }}
        >
          {exePreparing && !exeCapture && (
            <>
              <DialogHeader>
                <DialogTitle>导入安装程序补丁</DialogTitle>
                <div className="truncate font-mono text-xs text-muted-foreground">
                  {exePreparing.exeName}
                </div>
              </DialogHeader>

              <div className="space-y-2.5 rounded-xl border border-border/75 bg-secondary/35 px-4 py-4 text-xs text-muted-foreground">
                <div className="flex items-center justify-between gap-3">
                  <div className="flex min-w-0 items-center gap-2.5">
                    <span className="loading loading-spinner loading-sm shrink-0 text-muted-foreground" />
                    <span className="truncate">
                      {exeProgress?.op === "exe_prepare" && exeProgress.label
                        ? `${exeProgress.label}...`
                        : "正在扫描游戏目录并创建原版快照..."}
                    </span>
                  </div>
                  {exeProgress?.op === "exe_prepare" &&
                    exeProgress.total > 0 && (
                      <span className="shrink-0 font-mono text-[11px] tabular-nums text-foreground/80">
                        {exeProgress.done.toLocaleString()} /{" "}
                        {exeProgress.total.toLocaleString()}
                      </span>
                    )}
                </div>
                {exeProgress?.op === "exe_prepare" && exeProgress.total > 0 && (
                  <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/70">
                    <div
                      className="h-full rounded-full bg-foreground/75 transition-[width] duration-150"
                      style={{
                        width: `${Math.min(100, Math.round((exeProgress.done / exeProgress.total) * 100))}%`,
                      }}
                    />
                  </div>
                )}
              </div>

              <DialogFooter className="mt-2">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={handleCancelExeCapture}
                >
                  取消
                </Button>
              </DialogFooter>
            </>
          )}

          {exeCapture && (
            <>
              <DialogHeader>
                <DialogTitle>导入安装程序补丁</DialogTitle>
                <div className="truncate font-mono text-xs text-muted-foreground">
                  {exeCapture.exeName}
                </div>
              </DialogHeader>

              <div className="space-y-4">
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                  <div className="space-y-1.5 sm:col-span-2">
                    <label className="text-xs font-medium text-foreground">
                      名称
                    </label>
                    <Input
                      value={exeCaptureName}
                      onChange={(e) => setExeCaptureName(e.target.value)}
                      placeholder="补丁名称"
                      className="text-xs"
                    />
                  </div>
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      版本
                    </label>
                    <Input
                      value={exeCaptureVersion}
                      onChange={(e) => setExeCaptureVersion(e.target.value)}
                      placeholder="可选"
                      className="text-xs"
                    />
                  </div>
                </div>

                {(finalizingExe || exeRunning) && (
                  <div className="space-y-2.5 rounded-xl border border-border/75 bg-secondary/35 px-3.5 py-2.5 text-xs text-muted-foreground">
                    <div className="flex items-center justify-between gap-3">
                      <div className="flex min-w-0 items-center gap-2.5">
                        <span className="loading loading-spinner loading-xs shrink-0 text-foreground" />
                        <span className="truncate">
                          {finalizingExe
                            ? exeProgress?.op === "exe_finalize" &&
                              exeProgress.label
                              ? `${exeProgress.label}...`
                              : "正在自动捕获并入库..."
                            : "安装程序运行中，关闭后将自动捕获..."}
                        </span>
                      </div>
                      {finalizingExe &&
                        exeProgress?.op === "exe_finalize" &&
                        exeProgress.total > 0 && (
                          <span className="shrink-0 font-mono text-[11px] tabular-nums text-foreground/80">
                            {exeProgress.done.toLocaleString()} /{" "}
                            {exeProgress.total.toLocaleString()} (
                            {Math.min(
                              100,
                              Math.round(
                                (exeProgress.done / exeProgress.total) * 100,
                              ),
                            )}
                            %)
                          </span>
                        )}
                    </div>
                    {finalizingExe &&
                      exeProgress?.op === "exe_finalize" &&
                      exeProgress.total > 0 && (
                        <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/70">
                          <div
                            className="h-full rounded-full bg-foreground/75 transition-[width] duration-150"
                            style={{
                              width: `${Math.min(100, Math.round((exeProgress.done / exeProgress.total) * 100))}%`,
                            }}
                          />
                        </div>
                      )}
                  </div>
                )}

                {exeNoChangesNotice && !exeRunning && !finalizingExe && (
                  <div className="alert alert-warning alert-soft text-xs">
                    <AppIcon name="alert-triangle" size={14} className="shrink-0" />
                    <span>
                      安装程序已关闭，未检测到游戏目录有变化。若此前已装过此补丁，请先在 Steam 验证游戏完整性恢复原版后再导入。
                    </span>
                  </div>
                )}

                {exeCaptureStatus.addedFiles + exeCaptureStatus.modifiedFiles >
                  0 && (
                  <div className="flex items-center justify-between rounded-xl border border-border/75 bg-card/60 px-3.5 py-2.5 text-xs">
                    <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
                      <span className="text-muted-foreground">
                        新增{" "}
                        <strong className="font-semibold text-foreground tabular-nums">
                          {exeCaptureStatus.addedFiles}
                        </strong>
                      </span>
                      <span className="text-muted-foreground">
                        修改{" "}
                        <strong className="font-semibold text-foreground tabular-nums">
                          {exeCaptureStatus.modifiedFiles}
                        </strong>
                      </span>
                      <span className="text-muted-foreground">
                        大小{" "}
                        <strong className="font-semibold text-foreground tabular-nums">
                          {formatBytes(exeCaptureStatus.totalBytes)}
                        </strong>
                      </span>
                    </div>
                  </div>
                )}

                {!exeCapture.mirroredOriginals && (
                  <p className="text-[11px] text-muted-foreground">
                    游戏目录超过 3 GB，已跳过全量原版预备份；新增文件可随时清理，被覆盖原文件可通过 Steam 验证完整性还原
                  </p>
                )}
              </div>

              <DialogFooter className="mt-2 justify-between gap-2 sm:justify-between">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={finalizingExe}
                  onClick={handleCancelExeCapture}
                >
                  取消
                </Button>
                <Button
                  type="button"
                  size="sm"
                  disabled={exeRunning || finalizingExe}
                  onClick={() => void handleLaunchExeInstaller()}
                >
                  <AppIcon name="play" size={13} />
                  {finalizingExe
                    ? "正在入库..."
                    : exeRunning
                      ? "运行中..."
                      : exeLaunched
                        ? "再次启动"
                        : "启动安装程序"}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>
    </div>
  );
}
