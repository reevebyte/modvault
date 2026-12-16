import { useEffect, useRef, useState, type FormEvent } from "react";
import { useShallow } from "zustand/react/shallow";
import { formatBytes } from "../lib/format";
import { openExternalUrl } from "../lib/openExternal";
import { api, extractErrorMessage } from "../lib/tauri";
import { useAppStore } from "../store/useAppStore";
import type { Game } from "../types/models";
import { AppIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import {
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from "./ui/dropdown-menu";
import { Input } from "./ui/input";

interface GameContextMenuContentProps {
  game: Game;
}

export function GameContextMenuContent({ game }: GameContextMenuContentProps) {
  const {
    gameGroups,
    runningGameIds,
    selectGame,
    requestEacPrompt,
    pollRunningGames,
    refreshGames,
    refreshGameGroups,
    requestDeleteGame,
    requestPurgeGame,
    requestRenameGame,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      gameGroups: s.gameGroups,
      runningGameIds: s.runningGameIds,
      selectGame: s.selectGame,
      requestEacPrompt: s.requestEacPrompt,
      pollRunningGames: s.pollRunningGames,
      refreshGames: s.refreshGames,
      refreshGameGroups: s.refreshGameGroups,
      requestDeleteGame: s.requestDeleteGame,
      requestPurgeGame: s.requestPurgeGame,
      requestRenameGame: s.requestRenameGame,
      pushToast: s.pushToast,
    })),
  );

  const launchPollTimersRef = useRef<number[]>([]);

  useEffect(() => {
    return () => {
      for (const timer of launchPollTimersRef.current) {
        window.clearTimeout(timer);
      }
      launchPollTimersRef.current = [];
    };
  }, []);

  const isRunning = runningGameIds.includes(game.id);

  const handleLaunch = async () => {
    const resolvedMode = game.customLaunchPath.trim()
      ? "custom"
      : game.source === "steam" && game.steamAppId
        ? "steam"
        : "direct";

    if (
      resolvedMode === "steam" &&
      game.hasAntiCheat &&
      game.enabledPatchCount > 0
    ) {
      await selectGame(game.id);
      requestEacPrompt(game.id);
      return;
    }

    try {
      const msg = await api.launchGame(game.id, resolvedMode);
      pushToast("success", msg);
      void pollRunningGames();
      for (const delayMs of [900, 2400]) {
        const timer = window.setTimeout(() => {
          void pollRunningGames();
        }, delayMs);
        launchPollTimersRef.current.push(timer);
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleStop = async () => {
    try {
      await api.stopGame(game.id);
      await pollRunningGames();
      pushToast("info", `已停止「${game.name}」`);
    } catch (err) {
      await pollRunningGames();
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleOpenDir = async () => {
    try {
      await api.openInExplorer(game.installDir, false);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleAssignGroup = async (targetGroupName: string) => {
    try {
      await api.setGameGroup(game.id, targetGroupName);
      await Promise.all([refreshGames(), refreshGameGroups()]);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleRemoveFromWorkspace = async () => {
    try {
      await api.setGameWorkspace(game.id, false);
      await Promise.all([refreshGames(), refreshGameGroups()]);
      pushToast("info", `已将「${game.name}」移出工作台`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleSteamUninstall = async () => {
    if (!game.steamAppId) return;
    try {
      await openExternalUrl(`steam://uninstall/${game.steamAppId}`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  return (
    <DropdownMenuContent
      align="start"
      side="bottom"
      sideOffset={4}
      onCloseAutoFocus={(ev) => ev.preventDefault()}
    >
      {(game.dirExists || isRunning) && (
        <>
          {isRunning ? (
            <DropdownMenuItem onSelect={() => void handleStop()}>
              <AppIcon name="square" size={13} className="text-destructive" />
              <span>停止游戏</span>
            </DropdownMenuItem>
          ) : (
            <DropdownMenuItem onSelect={() => void handleLaunch()}>
              <AppIcon name="play" size={13} className="text-foreground" />
              <span>
                {game.customLaunchPath.trim() ? "运行自定义启动项" : "启动游戏"}
              </span>
            </DropdownMenuItem>
          )}

          {game.dirExists && (
            <DropdownMenuItem onSelect={() => void handleOpenDir()}>
              <AppIcon
                name="folder-open"
                size={13}
                className="text-muted-foreground"
              />
              <span>打开安装目录</span>
            </DropdownMenuItem>
          )}

          <DropdownMenuSeparator />
        </>
      )}

      <DropdownMenuItem onSelect={() => requestRenameGame(game)}>
        <AppIcon
          name="pencil"
          size={13}
          className="text-muted-foreground"
        />
        <span>重命名</span>
      </DropdownMenuItem>

      {(gameGroups.length > 0 || game.groupName.trim()) && (
        <DropdownMenuSub>
          <DropdownMenuSubTrigger>
            <AppIcon
              name="folder-input"
              size={13}
              className="text-muted-foreground"
            />
            <span>移至分组</span>
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent>
            {gameGroups.map((grp) => {
              const isCurrent =
                game.groupName.trim().toLowerCase() === grp.name.toLowerCase();
              return (
                <DropdownMenuItem
                  key={grp.id}
                  onSelect={() => {
                    if (!isCurrent) void handleAssignGroup(grp.name);
                  }}
                >
                  <AppIcon
                    name="folder"
                    size={13}
                    className={
                      isCurrent ? "text-foreground" : "text-muted-foreground"
                    }
                  />
                  <span className="min-w-0 flex-1 truncate">{grp.name}</span>
                  {isCurrent && (
                    <AppIcon
                      name="check"
                      size={13}
                      className="shrink-0 text-foreground"
                    />
                  )}
                </DropdownMenuItem>
              );
            })}
            {game.groupName.trim() && (
              <>
                {gameGroups.length > 0 && <DropdownMenuSeparator />}
                <DropdownMenuItem onSelect={() => void handleAssignGroup("")}>
                  <AppIcon
                    name="x"
                    size={13}
                    className="text-muted-foreground"
                  />
                  <span>移出分组</span>
                </DropdownMenuItem>
              </>
            )}
          </DropdownMenuSubContent>
        </DropdownMenuSub>
      )}

      {game.dirExists && game.source === "steam" && Boolean(game.steamAppId) && (
        <DropdownMenuItem onSelect={() => void handleSteamUninstall()}>
          <AppIcon
            name="external-link"
            size={13}
            className="text-muted-foreground"
          />
          <span>在 Steam 卸载</span>
        </DropdownMenuItem>
      )}

      <DropdownMenuItem onSelect={() => void handleRemoveFromWorkspace()}>
        <AppIcon
          name="log-out"
          size={13}
          className="text-muted-foreground"
        />
        <span>移出工作台</span>
      </DropdownMenuItem>

      {!game.dirExists &&
        game.source === "steam" &&
        (game.patchCount > 0 || game.snapshotCount > 0) && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              onSelect={() => requestPurgeGame(game)}
              className="text-destructive focus:bg-destructive/10 focus:text-destructive"
            >
              <AppIcon
                name="trash-2"
                size={13}
                className="text-destructive"
              />
              <span>清理残留归档...</span>
            </DropdownMenuItem>
          </>
        )}

      {game.source === "manual" && (
        <>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            onSelect={() => requestDeleteGame(game)}
            className="text-destructive focus:bg-destructive/10 focus:text-destructive"
          >
            <AppIcon
              name="trash-2"
              size={13}
              className="text-destructive"
            />
            <span>彻底删除记录...</span>
          </DropdownMenuItem>
        </>
      )}
    </DropdownMenuContent>
  );
}

export function DeleteGameDialog() {
  const {
    pendingDeleteGame,
    requestDeleteGame,
    refreshGames,
    refreshGameGroups,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      pendingDeleteGame: s.pendingDeleteGame,
      requestDeleteGame: s.requestDeleteGame,
      refreshGames: s.refreshGames,
      refreshGameGroups: s.refreshGameGroups,
      pushToast: s.pushToast,
    })),
  );
  const [deleting, setDeleting] = useState(false);

  const handleConfirm = async () => {
    if (!pendingDeleteGame || deleting) return;
    setDeleting(true);
    const removedName = pendingDeleteGame.name;
    try {
      await api.deleteGame(pendingDeleteGame.id);
      await Promise.all([refreshGames(), refreshGameGroups()]);
      requestDeleteGame(null);
      pushToast("success", `已删除「${removedName}」记录`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setDeleting(false);
    }
  };

  return (
    <Dialog
      open={Boolean(pendingDeleteGame)}
      onOpenChange={(v) => !v && !deleting && requestDeleteGame(null)}
    >
      <DialogContent
        className="max-w-sm"
        onOpenAutoFocus={(ev) => ev.preventDefault()}
      >
        <DialogHeader>
          <DialogTitle>彻底删除游戏记录</DialogTitle>
        </DialogHeader>
        <p className="text-xs leading-relaxed text-muted-foreground">
          仅从 ModVault 删除「{pendingDeleteGame?.name}」的记录、封面与快照，不会删除硬盘上的游戏文件。
        </p>
        <DialogFooter>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={deleting}
            onClick={() => requestDeleteGame(null)}
          >
            取消
          </Button>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={deleting}
            onClick={() => void handleConfirm()}
          >
            {deleting ? "删除中..." : "确认删除"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function PurgeGameArchivesDialog() {
  const {
    pendingPurgeGame,
    requestPurgeGame,
    refreshGames,
    refreshStorageStats,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      pendingPurgeGame: s.pendingPurgeGame,
      requestPurgeGame: s.requestPurgeGame,
      refreshGames: s.refreshGames,
      refreshStorageStats: s.refreshStorageStats,
      pushToast: s.pushToast,
    })),
  );
  const [purgePatches, setPurgePatches] = useState(true);
  const [purgeSnapshots, setPurgeSnapshots] = useState(true);
  const [purging, setPurging] = useState(false);

  useEffect(() => {
    if (!pendingPurgeGame) return;
    setPurgePatches(pendingPurgeGame.patchCount > 0);
    setPurgeSnapshots(pendingPurgeGame.snapshotCount > 0);
  }, [pendingPurgeGame]);

  if (!pendingPurgeGame) return null;

  const canDeletePatches = pendingPurgeGame.patchCount > 0 && purgePatches;
  const canDeleteSnapshots =
    pendingPurgeGame.snapshotCount > 0 && purgeSnapshots;

  const handleConfirm = async () => {
    if (purging || (!canDeletePatches && !canDeleteSnapshots)) return;
    setPurging(true);
    try {
      const res = await api.purgeGameArchives(
        pendingPurgeGame.id,
        canDeletePatches,
        canDeleteSnapshots,
      );
      requestPurgeGame(null);
      await refreshGames();
      void refreshStorageStats();
      pushToast(
        "success",
        `已清理归档并释放 ${formatBytes(res.freedBytes)}${
          res.gameRemoved ? "，空壳游戏已移出列表" : ""
        }`,
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setPurging(false);
    }
  };

  return (
    <Dialog
      open={Boolean(pendingPurgeGame)}
      onOpenChange={(v) => !v && !purging && requestPurgeGame(null)}
    >
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>清理已卸载游戏残留归档</DialogTitle>
          <p className="text-xs text-muted-foreground">
            「{pendingPurgeGame.name}」的本地安装目录已不存在，可按需清理 ModVault 为其保留的归档数据。
          </p>
        </DialogHeader>

        <div className="space-y-2.5">
          {pendingPurgeGame.patchCount > 0 && (
            <label className="flex cursor-pointer items-center justify-between gap-3 rounded-lg border border-border/75 bg-secondary/25 px-3.5 py-2.5 text-xs">
              <span className="font-medium text-foreground">
                删除 Mod 与补丁备份（{pendingPurgeGame.patchCount} 项）
              </span>
              <input
                type="checkbox"
                className="checkbox checkbox-xs"
                checked={purgePatches}
                onChange={(e) => setPurgePatches(e.target.checked)}
              />
            </label>
          )}
          {pendingPurgeGame.snapshotCount > 0 && (
            <label className="flex cursor-pointer items-center justify-between gap-3 rounded-lg border border-border/75 bg-secondary/25 px-3.5 py-2.5 text-xs">
              <span className="font-medium text-foreground">
                删除存档快照与回滚备份（{pendingPurgeGame.snapshotCount} 份）
              </span>
              <input
                type="checkbox"
                className="checkbox checkbox-xs"
                checked={purgeSnapshots}
                onChange={(e) => setPurgeSnapshots(e.target.checked)}
              />
            </label>
          )}
          <p className="text-[11px] leading-relaxed text-muted-foreground">
            清理后若该游戏无任何残留 Mod 与快照，将自动从列表中移除。
          </p>
        </div>

        <DialogFooter className="gap-2">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={purging}
            onClick={() => requestPurgeGame(null)}
          >
            取消
          </Button>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={purging || (!canDeletePatches && !canDeleteSnapshots)}
            onClick={() => void handleConfirm()}
          >
            {purging ? "清理中..." : "确认清理"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function RenameGameDialog() {
  const {
    pendingRenameGame,
    requestRenameGame,
    refreshGames,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      pendingRenameGame: s.pendingRenameGame,
      requestRenameGame: s.requestRenameGame,
      refreshGames: s.refreshGames,
      pushToast: s.pushToast,
    })),
  );
  const [nameInput, setNameInput] = useState("");
  const [saving, setSaving] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setNameInput(pendingRenameGame?.name ?? "");
  }, [pendingRenameGame]);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!pendingRenameGame || saving) return;
    const trimmed = nameInput.trim();
    if (!trimmed) {
      pushToast("warning", "游戏名称不能为空");
      return;
    }
    if (trimmed === pendingRenameGame.name) {
      requestRenameGame(null);
      return;
    }
    setSaving(true);
    try {
      await api.renameGame(pendingRenameGame.id, trimmed);
      await refreshGames();
      requestRenameGame(null);
      pushToast("success", `已重命名为「${trimmed}」`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog
      open={Boolean(pendingRenameGame)}
      onOpenChange={(v) => !v && !saving && requestRenameGame(null)}
    >
      <DialogContent
        className="max-w-sm"
        onOpenAutoFocus={(ev) => {
          ev.preventDefault();
          requestAnimationFrame(() => {
            const el = inputRef.current;
            if (!el) return;
            el.focus();
            const len = el.value.length;
            el.setSelectionRange(len, len);
          });
        }}
      >
        <DialogHeader>
          <DialogTitle>重命名游戏</DialogTitle>
        </DialogHeader>
        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-4">
          <Input
            ref={inputRef}
            value={nameInput}
            onChange={(e) => setNameInput(e.target.value)}
            placeholder="输入游戏显示名称"
            className="text-xs"
          />
          <DialogFooter>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={saving}
              onClick={() => requestRenameGame(null)}
            >
              取消
            </Button>
            <Button
              type="submit"
              size="sm"
              disabled={saving || !nameInput.trim()}
            >
              {saving ? "保存中..." : "保存"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
