import { useMotionValue } from "motion/react";
import { useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { useShallow } from "zustand/react/shallow";
import { api, extractErrorMessage } from "../lib/tauri";
import { cn } from "../lib/utils";
import { useAppStore } from "../store/useAppStore";
import type { Game } from "../types/models";
import { GameContextMenuContent } from "./GameContextMenu";
import { GameCoverImage } from "./GameCoverImage";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { AmbientGlowOrbs } from "./ui/ambient-glow-orbs";
import { Button } from "./ui/button";
import { DropdownMenu, DropdownMenuTrigger } from "./ui/dropdown-menu";
import { PosterTiltCard } from "./ui/poster-tilt-card";
import { ScrollArea } from "./ui/scroll-area";
import { SpotlightGrid } from "./ui/spotlight-grid";

interface GroupShelfViewProps {
  groupKey: string;
}

export function GroupShelfView({ groupKey }: GroupShelfViewProps) {
  const {
    games,
    gameGroups,
    runningGameIds,
    pendingRenameGroupId,
    selectGame,
    clearPendingGroupRename,
    openGroupManager,
    refreshGames,
    refreshGameGroups,
    pollRunningGames,
    requestEacPrompt,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      games: s.games,
      gameGroups: s.gameGroups,
      runningGameIds: s.runningGameIds,
      pendingRenameGroupId: s.pendingRenameGroupId,
      selectGame: s.selectGame,
      clearPendingGroupRename: s.clearPendingGroupRename,
      openGroupManager: s.openGroupManager,
      refreshGames: s.refreshGames,
      refreshGameGroups: s.refreshGameGroups,
      pollRunningGames: s.pollRunningGames,
      requestEacPrompt: s.requestEacPrompt,
      pushToast: s.pushToast,
    })),
  );

  const spotX = useMotionValue(240);
  const spotY = useMotionValue(70);
  const [spotActive, setSpotActive] = useState(false);

  const [renaming, setRenaming] = useState(false);
  const [renameInput, setRenameInput] = useState("");
  const [savingRename, setSavingRename] = useState(false);
  const renameInputRef = useRef<HTMLInputElement>(null);
  const renameFocusTimerRef = useRef<number | null>(null);

  const [cardMenuAnchor, setCardMenuAnchor] = useState<{
    gameId: string;
    x: number;
    y: number;
  } | null>(null);

  const launchPollTimersRef = useRef<number[]>([]);

  useEffect(() => {
    return () => {
      if (renameFocusTimerRef.current !== null) {
        window.clearTimeout(renameFocusTimerRef.current);
      }
      for (const timer of launchPollTimersRef.current) {
        window.clearTimeout(timer);
      }
      launchPollTimersRef.current = [];
    };
  }, []);

  const isUninstalledShelf = groupKey === "__uninstalled";
  const isCustomGroup = groupKey !== "__ungrouped" && !isUninstalledShelf;
  const group = useMemo(
    () => (isCustomGroup ? gameGroups.find((g) => g.id === groupKey) ?? null : null),
    [isCustomGroup, gameGroups, groupKey],
  );

  useEffect(() => {
    setRenaming(false);
  }, [groupKey]);

  useEffect(() => {
    if (!group || pendingRenameGroupId !== group.id) return;
    clearPendingGroupRename();
    setRenaming(true);
    setRenameInput(group.name);
    if (renameFocusTimerRef.current !== null) {
      window.clearTimeout(renameFocusTimerRef.current);
    }
    renameFocusTimerRef.current = window.setTimeout(() => {
      const el = renameInputRef.current;
      if (!el) return;
      el.focus();
      const len = el.value.length;
      el.setSelectionRange(len, len);
    }, 40);
  }, [group, pendingRenameGroupId, clearPendingGroupRename]);

  const title = isUninstalledShelf
    ? "已卸载"
    : isCustomGroup
      ? (group?.name ?? "")
      : "未分组";

  const groupGames = useMemo(() => {
    const workspace = games.filter((g) => g.inWorkspace && !g.hidden);
    const list = isUninstalledShelf
      ? workspace.filter((g) => !g.dirExists)
      : isCustomGroup
        ? group
          ? workspace.filter(
              (g) =>
                g.dirExists &&
                g.groupName.trim().toLowerCase() ===
                  group.name.trim().toLowerCase(),
            )
          : []
        : workspace.filter((g) => g.dirExists && !g.groupName.trim());

    return [...list].sort((a, b) =>
      a.name.localeCompare(b.name, "zh-Hans-CN", { sensitivity: "base" }),
    );
  }, [games, isUninstalledShelf, isCustomGroup, group]);

  const handleHeaderMouseMove = (e: MouseEvent<HTMLElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    spotX.set(e.clientX - rect.left);
    spotY.set(e.clientY - rect.top);
    if (!spotActive) setSpotActive(true);
  };

  const startRename = () => {
    if (!group) return;
    setRenaming(true);
    setRenameInput(group.name);
    requestAnimationFrame(() => {
      const el = renameInputRef.current;
      if (!el) return;
      el.focus();
      const len = el.value.length;
      el.setSelectionRange(len, len);
    });
  };

  const commitRename = async () => {
    if (!group || savingRename) return;
    const clean = renameInput.trim();
    if (!clean || clean === group.name) {
      setRenaming(false);
      return;
    }
    setSavingRename(true);
    try {
      await api.renameGameGroup(group.id, clean);
      await Promise.all([refreshGames(), refreshGameGroups()]);
      setRenaming(false);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setSavingRename(false);
    }
  };

  const handleQuickLaunch = async (game: Game, e: MouseEvent) => {
    e.stopPropagation();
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

  const handleQuickStop = async (game: Game, e: MouseEvent) => {
    e.stopPropagation();
    try {
      await api.stopGame(game.id);
      await pollRunningGames();
      pushToast("info", `已停止「${game.name}」`);
    } catch (err) {
      await pollRunningGames();
      pushToast("error", extractErrorMessage(err));
    }
  };

  return (
    <ScrollArea className="h-full w-full">
      <div className="flex min-h-full flex-col">
        <header
          onMouseMove={handleHeaderMouseMove}
          onMouseLeave={() => setSpotActive(false)}
          className="relative shrink-0 overflow-hidden border-b border-border/70 bg-secondary/25"
        >
          <AmbientGlowOrbs />
          <SpotlightGrid
            mouseX={spotX}
            mouseY={spotY}
            active={spotActive}
            className="opacity-55"
          />

          <div className="relative z-10 mx-auto max-w-5xl px-7 py-5">
            <div className="flex h-9 items-center gap-2">
              {renaming && group ? (
                <input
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
                      setRenaming(false);
                    }
                  }}
                  disabled={savingRename}
                  className="h-9 w-64 border-b-2 border-foreground/75 bg-transparent px-0 py-0 text-2xl leading-9 font-bold tracking-tight text-foreground outline-none caret-foreground"
                />
              ) : (
                <>
                  <h1
                    onDoubleClick={isCustomGroup ? startRename : undefined}
                    title={isCustomGroup ? "双击重命名分组" : undefined}
                    className={cn(
                      "truncate text-2xl leading-9 font-bold tracking-tight text-foreground",
                      isCustomGroup && "cursor-text",
                    )}
                  >
                    {title || "分组"}
                  </h1>
                  {isCustomGroup && group && (
                    <Button
                      type="button"
                      variant="ghost"
                      size="iconSm"
                      aria-label="重命名分组"
                      title="重命名分组"
                      onClick={startRename}
                      className="text-muted-foreground/75 hover:text-foreground"
                    >
                      <AppIcon name="pencil" size={14} />
                    </Button>
                  )}
                </>
              )}
            </div>
          </div>
        </header>

        <div className="mx-auto w-full max-w-5xl flex-1 px-7 py-6">
          {groupGames.length === 0 ? (
            <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-border/75 bg-muted/20 py-16 text-center">
              <AppIcon
                name="folder-open"
                size={28}
                className="mb-3 text-muted-foreground/45"
              />
              <div className="text-sm font-medium text-foreground">
                {isUninstalledShelf ? "暂无已卸载的游戏" : "该分组暂无游戏"}
              </div>
              {!isUninstalledShelf && (
                <Button
                  type="button"
                  size="sm"
                  className="mt-4"
                  onClick={() => openGroupManager(group?.id ?? null)}
                >
                  <AppIcon name="plus" size={14} />
                  添加游戏到此分组
                </Button>
              )}
            </div>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(142px,1fr))] gap-5">
              {groupGames.map((game) => {
                const isRunning = runningGameIds.includes(game.id);
                const menuOpen = cardMenuAnchor?.gameId === game.id;

                return (
                  <DropdownMenu
                    key={game.id}
                    open={menuOpen}
                    onOpenChange={(open) => {
                      if (!open) setCardMenuAnchor(null);
                    }}
                  >
                    <div
                      role="button"
                      tabIndex={0}
                      onClick={() => void selectGame(game.id)}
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
                        setCardMenuAnchor({ gameId: game.id, x, y });
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Enter" || e.key === " ") {
                          e.preventDefault();
                          void selectGame(game.id);
                        }
                      }}
                      className="group relative flex cursor-pointer flex-col text-left outline-none"
                    >
                      <DropdownMenuTrigger asChild>
                        <span
                          aria-hidden="true"
                          style={
                            menuOpen && cardMenuAnchor
                              ? {
                                  left: cardMenuAnchor.x,
                                  top: cardMenuAnchor.y,
                                }
                              : { left: "50%", top: "50%" }
                          }
                          className="pointer-events-none absolute h-0 w-0"
                        />
                      </DropdownMenuTrigger>
                      <PosterTiltCard
                        containerClassName="w-full"
                        className="aspect-[2/3] h-auto w-full rounded-xl"
                      >
                        {game.coverPath ? (
                          <>
                            <GameCoverImage
                              coverPath={game.coverPath}
                              alt=""
                              className="size-full"
                              imgClassName={cn(
                                !game.dirExists && "grayscale opacity-75",
                              )}
                            />
                            <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/80 via-black/35 to-transparent px-2.5 pt-8 pb-2.5 opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-within:opacity-100">
                              <div className="truncate pr-9 text-xs font-medium text-white">
                                {game.name}
                              </div>
                            </div>
                          </>
                        ) : (
                          <div
                            className={cn(
                              "flex size-full flex-col items-center justify-center gap-2 bg-gradient-to-br from-muted to-muted/50 px-3 text-center",
                              !game.dirExists && "opacity-75",
                            )}
                          >
                            <AppIcon
                              name="gamepad-2"
                              size={20}
                              className="text-muted-foreground/45"
                            />
                            <span className="line-clamp-2 text-xs font-medium text-foreground/80">
                              {game.name}
                            </span>
                          </div>
                        )}

                        {isRunning && (
                          <span className="absolute top-2 left-2 rounded-md bg-black/75 px-2 py-0.5 text-[11px] font-medium text-white">
                            运行中
                          </span>
                        )}

                        {(game.dirExists || isRunning) && (
                          <button
                            type="button"
                            aria-label={
                              isRunning
                                ? `停止 ${game.name}`
                                : `启动 ${game.name}`
                            }
                            onClick={(e) =>
                              void (isRunning
                                ? handleQuickStop(game, e)
                                : handleQuickLaunch(game, e))
                            }
                            className={cn(
                              "absolute right-2 bottom-2 flex h-8 w-8 cursor-pointer items-center justify-center rounded-full shadow-md transition-all duration-150",
                              isRunning
                                ? "bg-destructive text-destructive-foreground opacity-100 hover:opacity-90"
                                : "bg-primary text-primary-foreground opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 hover:scale-105",
                            )}
                          >
                            <MorphToggleIcon
                              kind={{ type: "playStop", running: isRunning }}
                              size={13}
                            />
                          </button>
                        )}
                      </PosterTiltCard>
                    </div>

                    <GameContextMenuContent game={game} />
                  </DropdownMenu>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </ScrollArea>
  );
}
