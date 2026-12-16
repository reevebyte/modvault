import { motion } from "motion/react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api, extractErrorMessage } from "../lib/tauri";
import { cn } from "../lib/utils";
import { useAppStore } from "../store/useAppStore";
import type { GameGroup } from "../types/models";
import { GameCoverImage } from "./GameCoverImage";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogTitle,
} from "./ui/dialog";
import { Input } from "./ui/input";
import { ScrollArea } from "./ui/scroll-area";

interface GroupManagerModalProps {
  openModal: boolean;
  initialGroupId?: string | null;
  onClose: () => void;
}

export function GroupManagerModal({
  openModal,
  initialGroupId,
  onClose,
}: GroupManagerModalProps) {
  const {
    games,
    gameGroups,
    refreshGames,
    refreshGameGroups,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      games: s.games,
      gameGroups: s.gameGroups,
      refreshGames: s.refreshGames,
      refreshGameGroups: s.refreshGameGroups,
      pushToast: s.pushToast,
    })),
  );

  const [selectedGroupId, setSelectedGroupId] = useState<string | null>(null);
  const [newGroupName, setNewGroupName] = useState("");
  const [creating, setCreating] = useState(false);

  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameInput, setRenameInput] = useState("");
  const [savingRename, setSavingRename] = useState(false);
  const renameInputRef = useRef<HTMLInputElement>(null);

  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [busyGameId, setBusyGameId] = useState<string | null>(null);

  useEffect(() => {
    if (!openModal) {
      setRenamingId(null);
      setConfirmDeleteId(null);
      setNewGroupName("");
      return;
    }
    const preferred =
      initialGroupId && gameGroups.some((g) => g.id === initialGroupId)
        ? initialGroupId
        : (gameGroups[0]?.id ?? null);
    setSelectedGroupId(preferred);
  }, [openModal, initialGroupId]);

  useEffect(() => {
    if (!openModal) return;
    if (
      selectedGroupId &&
      gameGroups.some((g) => g.id === selectedGroupId)
    ) {
      return;
    }
    setSelectedGroupId(gameGroups[0]?.id ?? null);
  }, [openModal, selectedGroupId, gameGroups]);

  useEffect(() => {
    if (!confirmDeleteId) return;
    const timer = window.setTimeout(() => setConfirmDeleteId(null), 2600);
    return () => window.clearTimeout(timer);
  }, [confirmDeleteId]);

  const workspaceGames = useMemo(
    () =>
      games
        .filter((g) => g.inWorkspace && !g.hidden)
        .sort((a, b) =>
          a.name.localeCompare(b.name, "zh-Hans-CN", { sensitivity: "base" }),
        ),
    [games],
  );

  const countByGroupKey = useMemo(() => {
    const counts = new Map<string, number>();
    for (const g of workspaceGames) {
      const key = g.groupName.trim().toLowerCase();
      if (key) {
        counts.set(key, (counts.get(key) ?? 0) + 1);
      }
    }
    return counts;
  }, [workspaceGames]);

  const activeGroup = useMemo(
    () => gameGroups.find((g) => g.id === selectedGroupId) ?? null,
    [gameGroups, selectedGroupId],
  );

  const activeGroupKey = activeGroup?.name.trim().toLowerCase() ?? "";
  const activeMemberCount = activeGroupKey
    ? (countByGroupKey.get(activeGroupKey) ?? 0)
    : 0;

  const handleCreateGroup = async (e: React.FormEvent) => {
    e.preventDefault();
    const clean = newGroupName.trim();
    if (!clean || creating) return;
    setCreating(true);
    try {
      const created = await api.createGameGroup(clean);
      setNewGroupName("");
      await refreshGameGroups();
      setSelectedGroupId(created.id);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setCreating(false);
    }
  };

  const startRename = (group: GameGroup) => {
    setRenamingId(group.id);
    setRenameInput(group.name);
    setConfirmDeleteId(null);
    requestAnimationFrame(() => {
      const el = renameInputRef.current;
      if (!el) return;
      el.focus();
      const len = el.value.length;
      el.setSelectionRange(len, len);
    });
  };

  const commitRename = async () => {
    if (!activeGroup || savingRename) return;
    const clean = renameInput.trim();
    if (!clean || clean === activeGroup.name) {
      setRenamingId(null);
      return;
    }
    setSavingRename(true);
    try {
      await api.renameGameGroup(activeGroup.id, clean);
      await Promise.all([refreshGames(), refreshGameGroups()]);
      setRenamingId(null);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setSavingRename(false);
    }
  };

  const handleDeleteGroup = async (group: GameGroup) => {
    if (confirmDeleteId !== group.id) {
      setConfirmDeleteId(group.id);
      return;
    }
    try {
      await api.deleteGameGroup(group.id);
      setConfirmDeleteId(null);
      await Promise.all([refreshGames(), refreshGameGroups()]);
      pushToast("info", `已删除分组「${group.name}」`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleToggleMembership = async (gameId: string, inGroup: boolean) => {
    if (!activeGroup || busyGameId === gameId) return;
    setBusyGameId(gameId);
    try {
      await api.setGameGroup(gameId, inGroup ? "" : activeGroup.name, false);
      await Promise.all([refreshGames(), refreshGameGroups()]);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setBusyGameId(null);
    }
  };

  return (
    <Dialog open={openModal} onOpenChange={(v) => !v && onClose()}>
      <DialogContent
        className="flex max-w-[580px] gap-0 overflow-hidden p-0"
        onOpenAutoFocus={(ev) => ev.preventDefault()}
      >
        {/* Left Rail — Group List & Ordering */}
        <div className="flex w-[212px] shrink-0 flex-col border-r border-border/65 bg-muted/35">
          <div className="px-4 pt-4 pb-3">
            <DialogTitle className="text-sm font-semibold text-foreground">
              分组管理
            </DialogTitle>
          </div>

          <form onSubmit={handleCreateGroup} className="px-3 pb-2.5">
            <div className="relative">
              <Input
                value={newGroupName}
                onChange={(e) => setNewGroupName(e.target.value)}
                placeholder="新建分组..."
                className="h-8 bg-background/85 pr-8 text-xs"
              />
              <button
                type="submit"
                aria-label="创建分组"
                disabled={!newGroupName.trim() || creating}
                className="absolute top-1/2 right-1 flex h-6 w-6 -translate-y-1/2 cursor-pointer items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:pointer-events-none disabled:opacity-35"
              >
                <AppIcon name="plus" size={14} />
              </button>
            </div>
          </form>

          <ScrollArea className="h-[310px] px-2 pb-2">
            {gameGroups.length === 0 ? (
              <div className="flex h-44 items-center justify-center px-3 text-center text-xs text-muted-foreground/70">
                输入名称并回车创建首个分组
              </div>
            ) : (
              <div className="space-y-0.5">
                {gameGroups.map((grp) => {
                  const isSelected = grp.id === selectedGroupId;
                  const count =
                    countByGroupKey.get(grp.name.trim().toLowerCase()) ?? 0;

                  return (
                    <div
                      key={grp.id}
                      onClick={() => {
                        setSelectedGroupId(grp.id);
                        setRenamingId(null);
                        setConfirmDeleteId(null);
                      }}
                      className={cn(
                        "group relative flex h-9 cursor-pointer items-center gap-2 rounded-lg px-2.5 transition-colors select-none",
                        isSelected
                          ? "bg-card/95 font-medium text-foreground shadow-2xs"
                          : "text-foreground/80 hover:bg-card/55 hover:text-foreground",
                      )}
                    >
                      {isSelected && (
                        <motion.span
                          layoutId="group-manager-active"
                          transition={{
                            type: "spring",
                            stiffness: 500,
                            damping: 36,
                          }}
                          className="absolute top-2 bottom-2 left-0 w-[3px] rounded-full bg-accent"
                        />
                      )}

                      <AppIcon
                        name="folder"
                        size={13}
                        className={
                          isSelected
                            ? "shrink-0 text-accent"
                            : "shrink-0 text-muted-foreground/75"
                        }
                      />
                      <span className="min-w-0 flex-1 truncate text-[12px]">
                        {grp.name}
                      </span>

                      <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground/70">
                        {count}
                      </span>
                    </div>
                  );
                })}
              </div>
            )}
          </ScrollArea>
        </div>

        {/* Right Pane — Active Group Rename, Delete & Member Checklist */}
        <div className="flex min-w-0 flex-1 flex-col bg-card">
          {activeGroup ? (
            <>
              <div className="flex h-[52px] shrink-0 items-center justify-between gap-2 border-b border-border/55 px-4 pr-11">
                {renamingId === activeGroup.id ? (
                  <Input
                    ref={renameInputRef}
                    value={renameInput}
                    onChange={(e) => setRenameInput(e.target.value)}
                    onBlur={() => void commitRename()}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        void commitRename();
                      } else if (e.key === "Escape") {
                        e.preventDefault();
                        setRenamingId(null);
                      }
                    }}
                    disabled={savingRename}
                    className="h-7 flex-1 text-xs"
                  />
                ) : (
                  <div className="flex min-w-0 items-baseline gap-2.5">
                    <button
                      type="button"
                      onDoubleClick={() => startRename(activeGroup)}
                      title="双击重命名分组"
                      className="cursor-text truncate text-left text-sm font-semibold text-foreground"
                    >
                      {activeGroup.name}
                    </button>
                    <span className="shrink-0 text-xs tabular-nums text-muted-foreground">
                      {activeMemberCount} 款
                    </span>
                  </div>
                )}

                <div className="flex shrink-0 items-center gap-1">
                  {renamingId !== activeGroup.id && (
                    <Button
                      type="button"
                      variant="ghost"
                      size="iconSm"
                      aria-label="重命名分组"
                      title="重命名分组"
                      onClick={() => startRename(activeGroup)}
                      className="text-muted-foreground hover:text-foreground"
                    >
                      <AppIcon name="pencil" size={13} />
                    </Button>
                  )}

                  <Button
                    type="button"
                    variant={
                      confirmDeleteId === activeGroup.id
                        ? "destructive"
                        : "ghost"
                    }
                    size={confirmDeleteId === activeGroup.id ? "xs" : "iconSm"}
                    aria-label={
                      confirmDeleteId === activeGroup.id
                        ? "确认删除分组"
                        : "删除分组"
                    }
                    title={
                      confirmDeleteId === activeGroup.id
                        ? "再次点击确认删除分组"
                        : "删除分组"
                    }
                    onClick={() => void handleDeleteGroup(activeGroup)}
                    className={
                      confirmDeleteId === activeGroup.id
                        ? ""
                        : "text-muted-foreground hover:text-destructive"
                    }
                  >
                    <MorphToggleIcon
                      kind={{
                        type: "trash",
                        confirming: confirmDeleteId === activeGroup.id,
                      }}
                      size={13}
                    />
                  </Button>
                </div>
              </div>

              <ScrollArea className="h-[346px] px-2.5 py-2">
                {workspaceGames.length === 0 ? (
                  <div className="flex h-64 items-center justify-center text-xs text-muted-foreground">
                    工作台暂无游戏
                  </div>
                ) : (
                  <div className="space-y-1">
                    {workspaceGames.map((game) => {
                      const trimmedGroup = game.groupName.trim();
                      const inThisGroup =
                        trimmedGroup.toLowerCase() === activeGroupKey;
                      const otherGroup =
                        trimmedGroup && !inThisGroup ? trimmedGroup : null;

                      return (
                        <button
                          key={game.id}
                          type="button"
                          disabled={busyGameId === game.id}
                          onClick={() =>
                            void handleToggleMembership(game.id, inThisGroup)
                          }
                          className={cn(
                            "group flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors",
                            inThisGroup
                              ? "bg-accent/8 hover:bg-accent/12"
                              : "hover:bg-muted/50",
                          )}
                        >
                          <GameCoverImage
                            coverPath={game.coverPath}
                            alt={game.name}
                            className="h-7 w-7 rounded-lg ring-1 ring-border/45"
                            fallbackIconSize={14}
                            fallbackIconClassName="text-muted-foreground/75"
                          />

                          <span
                            className={cn(
                              "min-w-0 flex-1 truncate text-[13px]",
                              inThisGroup
                                ? "font-medium text-foreground"
                                : "text-foreground/85",
                            )}
                          >
                            {game.name}
                          </span>

                          {otherGroup && (
                            <span className="max-w-[84px] shrink-0 truncate text-[11px] text-muted-foreground/65">
                              {otherGroup}
                            </span>
                          )}

                          {inThisGroup ? (
                            <AppIcon
                              name="check"
                              size={15}
                              className="shrink-0 text-accent"
                            />
                          ) : (
                            <span className="size-[15px] shrink-0 rounded-full border border-border/90 transition-colors group-hover:border-muted-foreground/60" />
                          )}
                        </button>
                      );
                    })}
                  </div>
                )}
              </ScrollArea>
            </>
          ) : (
            <div className="flex h-[398px] flex-col items-center justify-center gap-2 text-xs text-muted-foreground/70">
              <AppIcon
                name="folder-cog"
                size={26}
                className="text-muted-foreground/35"
              />
              <span>暂无分组</span>
            </div>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
