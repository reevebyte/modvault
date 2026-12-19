import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { formatBytes } from "../lib/format";
import { api, extractErrorMessage } from "../lib/tauri";
import { useAppStore } from "../store/useAppStore";
import type { CleanupReport, Game, PatchOpProgress } from "../types/models";
import { NumberTicker } from "./fancy/text/basic-number-ticker";
import { AppIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Switch } from "./ui/switch";

interface CleanupWizardModalProps {
  game: Game;
  openModal: boolean;
  onClose: () => void;
}

export function CleanupWizardModal({
  game,
  openModal,
  onClose,
}: CleanupWizardModalProps) {
  const {
    games,
    uninstallingGameIds,
    triggerSteamUninstall,
    refreshGames,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      games: s.games,
      uninstallingGameIds: s.uninstallingGameIds,
      triggerSteamUninstall: s.triggerSteamUninstall,
      refreshGames: s.refreshGames,
      pushToast: s.pushToast,
    })),
  );

  const isSteamGame = game.source === "steam" && Boolean(game.steamAppId);

  const [patchCount, setPatchCount] = useState(game.patchCount);
  const [enabledCount, setEnabledCount] = useState(game.enabledPatchCount);
  const [patchesBytes, setPatchesBytes] = useState(0);
  const [snapshotCount, setSnapshotCount] = useState(game.snapshotCount);
  const [snapshotsBytes, setSnapshotsBytes] = useState(0);

  const [deletePatches, setDeletePatches] = useState(true);
  const [deleteSnapshots, setDeleteSnapshots] = useState(true);
  const [backupSaves, setBackupSaves] = useState(false);
  const [keepWhenUninstalled, setKeepWhenUninstalled] = useState(false);
  const [running, setRunning] = useState(false);
  const [cleanupProgress, setCleanupProgress] = useState<PatchOpProgress | null>(
    null,
  );
  const [report, setReport] = useState<CleanupReport | null>(null);

  useEffect(() => {
    if (!openModal) return;
    let active = true;
    setPatchCount(game.patchCount);
    setEnabledCount(game.enabledPatchCount);
    setSnapshotCount(game.snapshotCount);
    setPatchesBytes(0);
    setSnapshotsBytes(0);
    setDeletePatches(true);
    setDeleteSnapshots(true);
    setBackupSaves(false);
    setKeepWhenUninstalled(false);
    setCleanupProgress(null);
    setReport(null);

    void Promise.all([
      api.listPatches(game.id),
      api.listSaveSnapshots(game.id),
    ])
      .then(([patchList, snapList]) => {
        if (!active) return;
        setPatchCount(patchList.length);
        setEnabledCount(patchList.filter((p) => p.enabled).length);
        setPatchesBytes(
          patchList.reduce((acc, p) => acc + Math.max(0, p.totalBytes), 0),
        );
        setSnapshotCount(snapList.length);
        setSnapshotsBytes(
          snapList.reduce((acc, s) => acc + Math.max(0, s.totalBytes), 0),
        );
      })
      .catch(() => {});

    return () => {
      active = false;
    };
  }, [
    openModal,
    game.id,
    game.patchCount,
    game.enabledPatchCount,
    game.snapshotCount,
  ]);

  useEffect(() => {
    if (
      !openModal ||
      typeof window === "undefined" ||
      !("__TAURI_INTERNALS__" in window)
    ) {
      return;
    }
    let mounted = true;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<PatchOpProgress>("patch-op-progress", (event) => {
          if (!mounted || !event.payload) return;
          const payload = event.payload;
          if (payload.op === "cleanup" && payload.targetId === game.id) {
            setCleanupProgress(payload);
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
  }, [openModal, game.id]);

  const willDeletePatches = patchCount > 0 && deletePatches;
  const willDeleteSnapshots =
    snapshotCount > 0 && deleteSnapshots && !backupSaves;
  const willDeleteArchives = willDeletePatches || willDeleteSnapshots;
  const willKeepData =
    (patchCount > 0 && !deletePatches) ||
    (snapshotCount > 0 && (!deleteSnapshots || backupSaves)) ||
    backupSaves;
  const willStayUninstalled = willKeepData || keepWhenUninstalled;
  const deleteBytes =
    (willDeletePatches ? patchesBytes : 0) +
    (willDeleteSnapshots ? snapshotsBytes : 0);

  const handleClose = () => {
    setCleanupProgress(null);
    setReport(null);
    onClose();
  };

  const handleRunUninstall = async () => {
    setCleanupProgress(null);
    setRunning(true);
    try {
      const res = await api.prepareUninstall(game.id, {
        backupSaves,
        useCustomSave: backupSaves,
        deletePatches: willDeletePatches,
        deleteSnapshots: willDeleteSnapshots,
        keepWhenUninstalled: willStayUninstalled,
      });
      await refreshGames();
      setReport(res);
      if (res.steamUninstallUrl) {
        void triggerSteamUninstall(game, res.steamUninstallUrl);
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setRunning(false);
      setCleanupProgress(null);
    }
  };

  const liveGame = games.find((g) => g.id === game.id);
  const removedFromList = Boolean(report && !liveGame);
  const movedToUninstalled = Boolean(report && liveGame && !liveGame.dirExists);
  const uninstalledConfirmed = removedFromList || movedToUninstalled;
  const waitingUninstall = uninstallingGameIds.includes(game.id);

  const primaryActionLabel = running
    ? "清理中..."
    : isSteamGame && (enabledCount > 0 || willDeleteArchives || backupSaves)
      ? "清理并在 Steam 卸载"
      : isSteamGame
        ? "在 Steam 卸载"
        : "开始清理";

  const showBackupStat =
    Boolean(report && report.createdSnapshots.length > 0) &&
    report!.deletedPatches === 0 &&
    report!.deletedSnapshots === 0;

  return (
    <Dialog open={openModal} onOpenChange={(v) => !v && handleClose()}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <AppIcon name="package-x" className="h-4 w-4 text-accent" />
            {isSteamGame ? "卸载游戏" : "卸载前清理"} — {game.name}
          </DialogTitle>
        </DialogHeader>

        {!report ? (
          <div className="space-y-4">
            <div className="divide-y divide-border/60 rounded-xl border border-border bg-secondary/35 px-4 text-xs">
              <div className="flex items-center justify-between gap-3 py-3">
                <div className="min-w-0 space-y-0.5">
                  <div className="font-medium text-foreground">
                    撤回已部署 Mod / 补丁
                  </div>
                  <div className="text-[11px] text-muted-foreground">
                    先还原游戏原生文件，避免卸载时目录残留
                  </div>
                </div>
                <span className="shrink-0 tabular-nums font-medium text-foreground">
                  {enabledCount > 0 ? `${enabledCount} 个将还原` : "无需撤回"}
                </span>
              </div>

              <div className="flex items-center justify-between gap-3 py-3">
                <div className="min-w-0 space-y-0.5">
                  <div className="font-medium text-foreground">
                    清理 Mod / 补丁仓库归档
                  </div>
                  <div className="text-[11px] text-muted-foreground">
                    取消勾选将保留已入库的 Mod 与补丁
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-x-3">
                  <span className="flex items-center gap-x-2 text-[11px] tabular-nums text-muted-foreground">
                    {patchCount > 0 ? (
                      <>
                        <span>{patchCount} 个</span>
                        {patchesBytes > 0 && (
                          <span>{formatBytes(patchesBytes)}</span>
                        )}
                      </>
                    ) : (
                      <span>无归档</span>
                    )}
                  </span>
                  <Switch
                    checked={patchCount > 0 && deletePatches}
                    disabled={running || patchCount === 0}
                    onCheckedChange={setDeletePatches}
                  />
                </div>
              </div>

              <div className="flex items-center justify-between gap-3 py-3">
                <div className="min-w-0 space-y-0.5">
                  <div className="font-medium text-foreground">
                    清理历史存档快照
                  </div>
                  <div className="text-[11px] text-muted-foreground">
                    取消勾选将保留本地历史存档快照
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-x-3">
                  <span className="flex items-center gap-x-2 text-[11px] tabular-nums text-muted-foreground">
                    {snapshotCount > 0 ? (
                      <>
                        <span>{snapshotCount} 份</span>
                        {snapshotsBytes > 0 && (
                          <span>{formatBytes(snapshotsBytes)}</span>
                        )}
                      </>
                    ) : (
                      <span>无快照</span>
                    )}
                  </span>
                  <Switch
                    checked={willDeleteSnapshots}
                    disabled={running || snapshotCount === 0}
                    onCheckedChange={(checked) => {
                      setDeleteSnapshots(checked);
                      if (checked) {
                        setBackupSaves(false);
                      }
                    }}
                  />
                </div>
              </div>

              <div className="flex items-center justify-between gap-3 py-3">
                <div className="min-w-0 space-y-0.5">
                  <div className="font-medium text-foreground">
                    卸载前备份当前存档
                  </div>
                  <div className="text-[11px] text-muted-foreground">
                    适合无 Steam 云存档的游戏，将保留在「已卸载」中
                  </div>
                </div>
                <Switch
                  checked={backupSaves}
                  disabled={running}
                  onCheckedChange={(checked) => {
                    setBackupSaves(checked);
                    if (checked) {
                      setDeleteSnapshots(false);
                    }
                  }}
                />
              </div>

              <div className="flex items-center justify-between gap-3 py-3">
                <div className="min-w-0 space-y-0.5">
                  <div className="font-medium text-foreground">
                    卸载后保留在「已卸载」列表
                  </div>
                  <div className="text-[11px] text-muted-foreground">
                    保留封面、名称与分组，重装或转移目录后可直接恢复
                  </div>
                </div>
                <Switch
                  checked={willStayUninstalled}
                  disabled={running || willKeepData}
                  onCheckedChange={setKeepWhenUninstalled}
                />
              </div>
            </div>

            {running ? (
              <div className="space-y-2 rounded-xl border border-border bg-secondary/45 px-3.5 py-2.5 text-xs">
                <div className="flex items-center justify-between gap-3">
                  <div className="flex min-w-0 items-center gap-2 text-foreground">
                    <span className="loading loading-spinner loading-xs shrink-0" />
                    <span className="truncate font-medium">
                      {cleanupProgress?.label ?? "正在清理..."}
                    </span>
                  </div>
                  {cleanupProgress && cleanupProgress.total > 0 && (
                    <span className="shrink-0 tabular-nums text-[11px] text-muted-foreground">
                      {cleanupProgress.done.toLocaleString()} /{" "}
                      {cleanupProgress.total.toLocaleString()} (
                      {Math.min(
                        100,
                        Math.round(
                          (cleanupProgress.done / cleanupProgress.total) * 100,
                        ),
                      )}
                      %)
                    </span>
                  )}
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                  <div
                    className="h-full rounded-full bg-foreground transition-[width] duration-150"
                    style={{
                      width:
                        cleanupProgress && cleanupProgress.total > 0
                          ? `${Math.min(100, Math.round((cleanupProgress.done / cleanupProgress.total) * 100))}%`
                          : "12%",
                    }}
                  />
                </div>
              </div>
            ) : willDeleteArchives ? (
              <div className="alert alert-warning alert-soft text-xs">
                <AppIcon name="alert-triangle" className="h-4 w-4 shrink-0" />
                <span>
                  将永久删除所选归档
                  {deleteBytes > 0 ? `（${formatBytes(deleteBytes)}）` : ""}，
                  {willStayUninstalled
                    ? isSteamGame
                      ? "卸载完成后该游戏将保留在「已卸载」列表"
                      : "游戏记录将保留在「已卸载」列表"
                    : isSteamGame
                      ? "卸载完成后该游戏将自动移出列表"
                      : "如需重装请提前导出迁移包"}
                </span>
              </div>
            ) : willStayUninstalled ? (
              <div className="alert alert-soft text-xs">
                <AppIcon
                  name="info"
                  className="h-4 w-4 shrink-0 text-muted-foreground"
                />
                <span>
                  {isSteamGame
                    ? willKeepData
                      ? "卸载完成后该游戏将移至「已卸载」，保留所选数据"
                      : "卸载完成后该游戏将保留在「已卸载」列表（保留封面与分组）"
                    : "已启用补丁将还原为纯净目录，游戏记录与已保留数据不会移除"}
                </span>
              </div>
            ) : (
              <div className="alert alert-soft text-xs">
                <AppIcon
                  name="info"
                  className="h-4 w-4 shrink-0 text-muted-foreground"
                />
                <span>
                  {isSteamGame
                    ? "卸载完成后该游戏将自动移出列表"
                    : "将还原游戏目录中所有已部署的 Mod 与补丁"}
                </span>
              </div>
            )}

            <DialogFooter>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={handleClose}
              >
                取消
              </Button>
              <Button
                type="button"
                variant={willDeleteArchives ? "destructive" : "default"}
                size="sm"
                disabled={running}
                onClick={() => void handleRunUninstall()}
              >
                <AppIcon
                  name={isSteamGame ? "external-link" : "package-x"}
                  className="h-3.5 w-3.5"
                />
                {primaryActionLabel}
              </Button>
            </DialogFooter>
          </div>
        ) : (
          <div className="space-y-4">
            {removedFromList ? (
              <div className="alert alert-success alert-soft text-xs">
                <AppIcon name="check-circle-2" className="h-4 w-4 shrink-0" />
                <span className="font-medium">
                  「{game.name}」已在 Steam 卸载完成，已自动移出列表
                </span>
              </div>
            ) : movedToUninstalled ? (
              <div className="alert alert-success alert-soft text-xs">
                <AppIcon name="check-circle-2" className="h-4 w-4 shrink-0" />
                <span className="font-medium">
                  「{game.name}」已在 Steam 卸载完成，已保留在「已卸载」列表
                </span>
              </div>
            ) : waitingUninstall ? (
              <div className="alert alert-soft text-xs">
                <span className="loading loading-spinner loading-xs shrink-0" />
                <span className="font-medium">
                  清理完成，正在等待 Steam 完成卸载（若未弹出请切至 Steam 确认；可直接点「完成」关闭，后台会自动刷新）
                </span>
              </div>
            ) : (
              <div className="alert alert-success alert-soft text-xs">
                <AppIcon name="check-circle-2" className="h-4 w-4 shrink-0" />
                <span className="font-medium">清理完成，游戏目录已恢复纯净</span>
              </div>
            )}

            <div className="stats stats-horizontal w-full border border-border bg-secondary/40 text-center">
              <div className="stat px-3 py-3">
                <div className="stat-title text-xs">撤回补丁</div>
                <div className="stat-value text-xl">
                  <NumberTicker target={report.disabledPatches} />
                </div>
              </div>
              <div className="stat px-3 py-3">
                <div className="stat-title text-xs">
                  {showBackupStat ? "归档存档" : "清理归档"}
                </div>
                <div className="stat-value text-xl">
                  <NumberTicker
                    target={
                      showBackupStat
                        ? report.createdSnapshots.length
                        : report.deletedPatches + report.deletedSnapshots
                    }
                  />
                </div>
              </div>
              <div className="stat px-3 py-3">
                <div className="stat-title text-xs">释放空间</div>
                <div className="stat-value text-xl tabular-nums">
                  {formatBytes(report.freedBytes)}
                </div>
              </div>
            </div>

            {report.warnings && report.warnings.length > 0 && (
              <div className="alert alert-warning alert-soft text-xs">
                <AppIcon name="alert-triangle" className="h-4 w-4 shrink-0" />
                <span>{report.warnings.join("；")}</span>
              </div>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
              {!uninstalledConfirmed ? (
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => void api.openInExplorer(game.installDir, false)}
                >
                  <AppIcon name="folder-open" className="h-3.5 w-3.5" />
                  打开目录
                </Button>
              ) : (
                <div />
              )}

              <div className="flex items-center gap-2">
                {report.steamUninstallUrl && !uninstalledConfirmed && (
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={waitingUninstall}
                    onClick={() =>
                      void triggerSteamUninstall(game, report.steamUninstallUrl!)
                    }
                  >
                    {waitingUninstall ? (
                      <>
                        <span className="loading loading-spinner loading-xs" />
                        等待卸载完成...
                      </>
                    ) : (
                      <>
                        <AppIcon name="external-link" className="h-3.5 w-3.5" />
                        重新拉起 Steam 卸载
                      </>
                    )}
                  </Button>
                )}
                <Button
                  variant={uninstalledConfirmed ? "default" : "ghost"}
                  size="sm"
                  onClick={handleClose}
                >
                  完成
                </Button>
              </div>
            </div>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
