import { save } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { formatBytes, formatTimestamp } from "../lib/format";
import { api, extractErrorMessage } from "../lib/tauri";
import { useAppStore } from "../store/useAppStore";
import type {
  Game,
  InspectGameBundleResult,
  Patch,
  SaveSnapshot,
} from "../types/models";
import { AppIcon } from "./motion/MorphToggleIcon";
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
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { ScrollArea } from "./ui/scroll-area";
import { Switch } from "./ui/switch";

interface GameBundleModalProps {
  exportGame: Game | null;
  importPath: string | null;
  onClose: () => void;
}

function sanitizeFilenameStem(name: string): string {
  return name.replace(/[\\/:*?"<>|]/g, "_").trim() || "game_bundle";
}

export function GameBundleModal({
  exportGame,
  importPath,
  onClose,
}: GameBundleModalProps) {
  const { games, refreshGames, refreshSelectedGameData, selectGame, pushToast } =
    useAppStore(
      useShallow((s) => ({
        games: s.games,
        refreshGames: s.refreshGames,
        refreshSelectedGameData: s.refreshSelectedGameData,
        selectGame: s.selectGame,
        pushToast: s.pushToast,
      })),
    );
  const gamesRef = useRef(games);
  gamesRef.current = games;

  const isOpen = Boolean(exportGame || importPath);
  const mode: "export" | "import" = exportGame ? "export" : "import";

  // Export state
  const [loadingExportData, setLoadingExportData] = useState(false);
  const [exportPatches, setExportPatches] = useState<Patch[]>([]);
  const [exportSnapshots, setExportSnapshots] = useState<SaveSnapshot[]>([]);
  const [selectedExportPatchIds, setSelectedExportPatchIds] = useState<string[]>([]);
  const [selectedExportSnapIds, setSelectedExportSnapIds] = useState<string[]>([]);
  const [exporting, setExporting] = useState(false);

  // Import state
  const [inspecting, setInspecting] = useState(false);
  const [inspectError, setInspectError] = useState<string | null>(null);
  const [bundleInfo, setBundleInfo] = useState<InspectGameBundleResult | null>(null);
  const [targetGameId, setTargetGameId] = useState("");
  const [selectedImportPatchIds, setSelectedImportPatchIds] = useState<string[]>([]);
  const [selectedImportSnapIds, setSelectedImportSnapIds] = useState<string[]>([]);
  const [applyPatchStates, setApplyPatchStates] = useState(true);
  const [applyLatestSave, setApplyLatestSave] = useState(true);
  const [importing, setImporting] = useState(false);

  useEffect(() => {
    if (!exportGame) return;
    let active = true;
    setLoadingExportData(true);
    void (async () => {
      try {
        const [patches, snapshots] = await Promise.all([
          api.listPatches(exportGame.id),
          api.listSaveSnapshots(exportGame.id),
        ]);
        if (!active) return;
        setExportPatches(patches);
        setExportSnapshots(snapshots);
        const enabled = patches.filter((p) => p.enabled).map((p) => p.id);
        setSelectedExportPatchIds(
          enabled.length > 0 ? enabled : patches.map((p) => p.id),
        );
        setSelectedExportSnapIds(snapshots.length > 0 ? [snapshots[0].id] : []);
      } catch (err) {
        if (active) pushToast("error", extractErrorMessage(err));
      } finally {
        if (active) setLoadingExportData(false);
      }
    })();
    return () => {
      active = false;
    };
  }, [exportGame, pushToast]);

  useEffect(() => {
    if (!importPath || exportGame) return;
    let active = true;
    setInspecting(true);
    setInspectError(null);
    setBundleInfo(null);
    void (async () => {
      try {
        const res = await api.inspectGameBundle(importPath);
        if (!active) return;
        setBundleInfo(res);
        const currentGames = gamesRef.current;
        setTargetGameId(
          res.matchedGameId ??
            currentGames.find((g) => g.inWorkspace && !g.hidden)?.id ??
            currentGames[0]?.id ??
            "",
        );
        setSelectedImportPatchIds(res.patches.map((p) => p.id));
        setSelectedImportSnapIds(res.snapshots.map((s) => s.id));
        setApplyPatchStates(res.patches.some((p) => p.enabled));
        setApplyLatestSave(res.snapshots.length > 0);
      } catch (err) {
        if (active) setInspectError(extractErrorMessage(err));
      } finally {
        if (active) setInspecting(false);
      }
    })();
    return () => {
      active = false;
    };
  }, [importPath, exportGame]);

  const targetCandidates = useMemo(
    () =>
      [...games]
        .filter((g) => !g.hidden)
        .sort((a, b) => Number(b.inWorkspace) - Number(a.inWorkspace)),
    [games],
  );

  const toggleId = (
    list: string[],
    setter: (next: string[]) => void,
    id: string,
  ) => {
    if (list.includes(id)) {
      setter(list.filter((x) => x !== id));
    } else {
      setter([...list, id]);
    }
  };

  const handleExport = async () => {
    if (!exportGame) return;
    if (selectedExportPatchIds.length === 0 && selectedExportSnapIds.length === 0) {
      pushToast("warning", "请至少选择一项 Mod/补丁 或 存档快照");
      return;
    }
    const defaultName = `${sanitizeFilenameStem(exportGame.name)}.mvpack`;
    const picked = await save({
      title: "导出游戏迁移包",
      defaultPath: defaultName,
      filters: [{ name: "ModVault 迁移包", extensions: ["mvpack"] }],
    });
    if (typeof picked !== "string" || !picked.trim()) return;

    setExporting(true);
    try {
      const res = await api.exportGameBundle({
        gameId: exportGame.id,
        outputPath: picked.trim(),
        patchIds: selectedExportPatchIds,
        snapshotIds: selectedExportSnapIds,
      });
      pushToast(
        "success",
        `已导出迁移包（${res.patchCount} 个补丁，${res.snapshotCount} 份快照，${formatBytes(res.totalBytes)}）`,
      );
      onClose();
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setExporting(false);
    }
  };

  const handleImport = async () => {
    if (!bundleInfo || !targetGameId) return;
    if (selectedImportPatchIds.length === 0 && selectedImportSnapIds.length === 0) {
      pushToast("warning", "请至少勾选一项要导入的内容");
      return;
    }
    setImporting(true);
    try {
      const res = await api.importGameBundle({
        bundlePath: bundleInfo.bundlePath,
        targetGameId,
        patchIds: selectedImportPatchIds,
        snapshotIds: selectedImportSnapIds,
        applyPatchStates,
        applyLatestSave,
      });
      await selectGame(targetGameId);
      await Promise.all([refreshGames(), refreshSelectedGameData()]);
      pushToast(
        "success",
        `导入完成：新增 ${res.importedPatches} 补丁（启用 ${res.enabledPatches}），新增 ${res.importedSnapshots} 快照`,
      );
      onClose();
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setImporting(false);
    }
  };

  return (
    <Dialog open={isOpen} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-w-xl">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <AppIcon name="file-archive" size={16} className="text-accent" />
            {mode === "export"
              ? `导出迁移包 (${exportGame?.name ?? ""})`
              : "导入游戏迁移包 (.mvpack)"}
          </DialogTitle>
        </DialogHeader>

        {mode === "export" && exportGame && (
          <div className="space-y-4">
            {loadingExportData ? (
              <div className="flex items-center justify-center py-10">
                <span className="loading loading-spinner loading-sm text-accent" />
              </div>
            ) : exportPatches.length === 0 && exportSnapshots.length === 0 ? (
              <div className="rounded-lg border border-dashed border-border py-10 text-center text-xs text-muted-foreground">
                当前游戏暂无可导出的 Mod、补丁或存档快照
              </div>
            ) : (
              <>
                <p className="text-xs text-muted-foreground">
                  仅打包所选 Mod/补丁母本与跨设备锚点存档快照，不包含本机原版备份，可在另一台电脑拖入整套复原。
                </p>

                {exportPatches.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between text-xs">
                      <span className="font-medium text-foreground">
                        Mod / 补丁 ({selectedExportPatchIds.length}/{exportPatches.length})
                      </span>
                      <button
                        type="button"
                        className="cursor-pointer text-[11px] text-muted-foreground hover:text-foreground"
                        onClick={() =>
                          setSelectedExportPatchIds(
                            selectedExportPatchIds.length === exportPatches.length
                              ? []
                              : exportPatches.map((p) => p.id),
                          )
                        }
                      >
                        {selectedExportPatchIds.length === exportPatches.length
                          ? "取消全选"
                          : "全选"}
                      </button>
                    </div>
                    <ScrollArea
                      className="max-h-36 rounded-lg border border-border/75 bg-secondary/20"
                      viewportClassName="max-h-36"
                    >
                      <div className="divide-y divide-border/60">
                        {exportPatches.map((p) => {
                          const checked = selectedExportPatchIds.includes(p.id);
                          return (
                            <label
                              key={p.id}
                              className="flex cursor-pointer items-center justify-between gap-3 px-3 py-2 text-xs hover:bg-muted/40"
                            >
                              <div className="flex min-w-0 items-center gap-2.5">
                                <input
                                  type="checkbox"
                                  className="checkbox checkbox-xs"
                                  checked={checked}
                                  onChange={() =>
                                    toggleId(
                                      selectedExportPatchIds,
                                      setSelectedExportPatchIds,
                                      p.id,
                                    )
                                  }
                                />
                                <span className="truncate font-medium text-foreground">
                                  {p.name}
                                </span>
                                {p.enabled && (
                                  <Badge variant="secondary" className="text-[10px]">
                                    已启用
                                  </Badge>
                                )}
                              </div>
                              <span className="shrink-0 tabular-nums text-muted-foreground">
                                {formatBytes(p.totalBytes)}
                              </span>
                            </label>
                          );
                        })}
                      </div>
                    </ScrollArea>
                  </div>
                )}

                {exportSnapshots.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between text-xs">
                      <span className="font-medium text-foreground">
                        存档快照 ({selectedExportSnapIds.length}/{exportSnapshots.length})
                      </span>
                      <button
                        type="button"
                        className="cursor-pointer text-[11px] text-muted-foreground hover:text-foreground"
                        onClick={() =>
                          setSelectedExportSnapIds(
                            selectedExportSnapIds.length === exportSnapshots.length
                              ? []
                              : exportSnapshots.map((s) => s.id),
                          )
                        }
                      >
                        {selectedExportSnapIds.length === exportSnapshots.length
                          ? "取消全选"
                          : "全选"}
                      </button>
                    </div>
                    <ScrollArea
                      className="max-h-36 rounded-lg border border-border/75 bg-secondary/20"
                      viewportClassName="max-h-36"
                    >
                      <div className="divide-y divide-border/60">
                        {exportSnapshots.map((s) => {
                          const checked = selectedExportSnapIds.includes(s.id);
                          return (
                            <label
                              key={s.id}
                              className="flex cursor-pointer items-center justify-between gap-3 px-3 py-2 text-xs hover:bg-muted/40"
                            >
                              <div className="flex min-w-0 items-center gap-2.5">
                                <input
                                  type="checkbox"
                                  className="checkbox checkbox-xs"
                                  checked={checked}
                                  onChange={() =>
                                    toggleId(
                                      selectedExportSnapIds,
                                      setSelectedExportSnapIds,
                                      s.id,
                                    )
                                  }
                                />
                                <span className="truncate font-medium text-foreground">
                                  {s.label}
                                </span>
                              </div>
                              <div className="flex shrink-0 items-center gap-x-3 tabular-nums text-muted-foreground">
                                <span>{formatBytes(s.totalBytes)}</span>
                                <span>{formatTimestamp(s.createdAt)}</span>
                              </div>
                            </label>
                          );
                        })}
                      </div>
                    </ScrollArea>
                  </div>
                )}
              </>
            )}

            <DialogFooter>
              <Button variant="ghost" size="sm" onClick={onClose}>
                取消
              </Button>
              <Button
                variant="default"
                size="sm"
                disabled={
                  exporting ||
                  loadingExportData ||
                  (selectedExportPatchIds.length === 0 &&
                    selectedExportSnapIds.length === 0)
                }
                onClick={() => void handleExport()}
              >
                <AppIcon name="save" size={14} />
                {exporting ? "打包中..." : "选择位置并导出"}
              </Button>
            </DialogFooter>
          </div>
        )}

        {mode === "import" && (
          <div className="space-y-4">
            {inspecting ? (
              <div className="flex items-center justify-center gap-2 py-10 text-xs text-muted-foreground">
                <span className="loading loading-spinner loading-sm text-accent" />
                正在解析迁移包...
              </div>
            ) : inspectError ? (
              <div className="rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-xs text-destructive">
                {inspectError}
              </div>
            ) : bundleInfo ? (
              <>
                <div className="rounded-lg border border-border/75 bg-secondary/25 px-3.5 py-2.5 text-xs">
                  <div className="font-semibold text-foreground">
                    {bundleInfo.gameName}
                  </div>
                  <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-1 text-muted-foreground">
                    <span>
                      来源设备{" "}
                      <strong className="font-medium text-foreground">
                        {bundleInfo.sourceDeviceName || "未知设备"}
                      </strong>
                    </span>
                    <span>
                      导出时间{" "}
                      <strong className="font-medium text-foreground tabular-nums">
                        {formatTimestamp(bundleInfo.exportedAt)}
                      </strong>
                    </span>
                    <span>
                      总体积{" "}
                      <strong className="font-medium text-foreground tabular-nums">
                        {formatBytes(bundleInfo.totalBytes)}
                      </strong>
                    </span>
                  </div>
                </div>

                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    导入到本机游戏
                  </label>
                  <DropdownMenu>
                    <DropdownMenuTrigger asChild>
                      <button
                        type="button"
                        disabled={targetCandidates.length === 0}
                        className="flex h-8 w-full items-center justify-between gap-2 rounded-lg border border-border/80 bg-background px-3 text-left text-xs text-foreground transition-colors hover:bg-muted/40 disabled:cursor-not-allowed disabled:opacity-60"
                      >
                        <span className="truncate">
                          {targetCandidates.length === 0
                            ? "请先在本机添加对应游戏"
                            : (() => {
                                const cur = targetCandidates.find(
                                  (g) => g.id === targetGameId,
                                );
                                if (!cur) return "选择目标游戏";
                                return `${cur.name}${
                                  bundleInfo.matchedGameId === cur.id
                                    ? "（自动匹配）"
                                    : ""
                                }`;
                              })()}
                        </span>
                        <AppIcon
                          name="chevron-down"
                          size={13}
                          className="shrink-0 text-muted-foreground"
                        />
                      </button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent
                      align="start"
                      className="max-h-56 w-[var(--radix-dropdown-menu-trigger-width)] overflow-y-auto"
                    >
                      {targetCandidates.map((g) => (
                        <DropdownMenuItem
                          key={g.id}
                          onSelect={() => setTargetGameId(g.id)}
                          className="flex items-center justify-between gap-2 text-xs"
                        >
                          <span className="truncate">
                            {g.name}
                            {bundleInfo.matchedGameId === g.id
                              ? "（自动匹配）"
                              : ""}
                          </span>
                          {targetGameId === g.id && (
                            <AppIcon
                              name="check"
                              size={12}
                              className="shrink-0 text-foreground"
                            />
                          )}
                        </DropdownMenuItem>
                      ))}
                    </DropdownMenuContent>
                  </DropdownMenu>
                </div>

                {bundleInfo.patches.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="text-xs font-medium text-foreground">
                      Mod / 补丁 ({selectedImportPatchIds.length}/{bundleInfo.patches.length})
                    </div>
                    <ScrollArea
                      className="max-h-32 rounded-lg border border-border/75 bg-secondary/20"
                      viewportClassName="max-h-32"
                    >
                      <div className="divide-y divide-border/60">
                        {bundleInfo.patches.map((p) => (
                          <label
                            key={p.id}
                            className="flex cursor-pointer items-center justify-between gap-3 px-3 py-2 text-xs hover:bg-muted/40"
                          >
                            <div className="flex min-w-0 items-center gap-2.5">
                              <input
                                type="checkbox"
                                className="checkbox checkbox-xs"
                                checked={selectedImportPatchIds.includes(p.id)}
                                onChange={() =>
                                  toggleId(
                                    selectedImportPatchIds,
                                    setSelectedImportPatchIds,
                                    p.id,
                                  )
                                }
                              />
                              <span className="truncate font-medium text-foreground">
                                {p.name}
                              </span>
                              {p.alreadyExists && (
                                <Badge variant="secondary" className="text-[10px]">
                                  本机已存在
                                </Badge>
                              )}
                            </div>
                            <span className="shrink-0 tabular-nums text-muted-foreground">
                              {formatBytes(p.totalBytes)}
                            </span>
                          </label>
                        ))}
                      </div>
                    </ScrollArea>
                  </div>
                )}

                {bundleInfo.snapshots.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="text-xs font-medium text-foreground">
                      存档快照 ({selectedImportSnapIds.length}/{bundleInfo.snapshots.length})
                    </div>
                    <ScrollArea
                      className="max-h-28 rounded-lg border border-border/75 bg-secondary/20"
                      viewportClassName="max-h-28"
                    >
                      <div className="divide-y divide-border/60">
                        {bundleInfo.snapshots.map((s) => (
                          <label
                            key={s.id}
                            className="flex cursor-pointer items-center justify-between gap-3 px-3 py-2 text-xs hover:bg-muted/40"
                          >
                            <div className="flex min-w-0 items-center gap-2.5">
                              <input
                                type="checkbox"
                                className="checkbox checkbox-xs"
                                checked={selectedImportSnapIds.includes(s.id)}
                                onChange={() =>
                                  toggleId(
                                    selectedImportSnapIds,
                                    setSelectedImportSnapIds,
                                    s.id,
                                  )
                                }
                              />
                              <span className="truncate font-medium text-foreground">
                                {s.label}
                              </span>
                              {s.alreadyExists && (
                                <Badge variant="secondary" className="text-[10px]">
                                  本机已存在
                                </Badge>
                              )}
                            </div>
                            <span className="shrink-0 tabular-nums text-muted-foreground">
                              {formatBytes(s.totalBytes)}
                            </span>
                          </label>
                        ))}
                      </div>
                    </ScrollArea>
                  </div>
                )}

                <div className="space-y-2 border-t border-border/60 pt-3">
                  {bundleInfo.patches.some((p) => p.enabled) && (
                    <div className="flex items-center justify-between gap-4 text-xs">
                      <span className="font-medium text-foreground">
                        按原顺序启用补丁
                      </span>
                      <Switch
                        checked={applyPatchStates}
                        onCheckedChange={setApplyPatchStates}
                      />
                    </div>
                  )}
                  {bundleInfo.snapshots.length > 0 && (
                    <div className="flex items-center justify-between gap-4 text-xs">
                      <span className="font-medium text-foreground">
                        立即将最新快照应用到游戏存档目录
                      </span>
                      <Switch
                        checked={applyLatestSave}
                        onCheckedChange={setApplyLatestSave}
                      />
                    </div>
                  )}
                </div>
              </>
            ) : null}

            <DialogFooter>
              <Button variant="ghost" size="sm" onClick={onClose}>
                取消
              </Button>
              {bundleInfo && (
                <Button
                  variant="default"
                  size="sm"
                  disabled={
                    importing ||
                    !targetGameId ||
                    (selectedImportPatchIds.length === 0 &&
                      selectedImportSnapIds.length === 0)
                  }
                  onClick={() => void handleImport()}
                >
                  <AppIcon name="folder-input" size={14} />
                  {importing ? "导入中..." : "确认导入"}
                </Button>
              )}
            </DialogFooter>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
