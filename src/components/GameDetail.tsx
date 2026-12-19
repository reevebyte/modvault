import { convertFileSrc } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useMotionValue } from "motion/react";
import {
  useEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type MouseEvent,
} from "react";
import { useShallow } from "zustand/react/shallow";
import { copyToClipboard } from "../lib/format";
import { api, extractErrorMessage } from "../lib/tauri";
import { cn } from "../lib/utils";
import { useAppStore, type GameTab } from "../store/useAppStore";
import type { Game, LaunchCandidate, SyncPatchPolicy } from "../types/models";
import { PatchPanel } from "./PatchPanel";
import { SavePanel } from "./SavePanel";
import { CenterUnderline } from "./fancy/text/underline-center";
import { VerticalCutReveal } from "./fancy/text/vertical-cut-reveal";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { AmbientGlowOrbs } from "./ui/ambient-glow-orbs";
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
import { Input } from "./ui/input";
import { PosterTiltCard } from "./ui/poster-tilt-card";
import { ScrollArea } from "./ui/scroll-area";
import { SegmentedTabs } from "./ui/segmented-tabs";
import { TextRoll } from "./ui/skiper-ui/skiper58";
import { SpotlightGrid } from "./ui/spotlight-grid";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";

interface GameDetailProps {
  game: Game;
}

function computeVisualNameLength(name: string): number {
  let weight = 0;
  for (const ch of name) {
    weight += (ch.codePointAt(0) ?? 0) > 0x2e7f ? 1.8 : 1;
  }
  return weight;
}

export function GameDetail({ game }: GameDetailProps) {
  const {
    activeGameTab,
    setActiveGameTab,
    patches,
    snapshots,
    runningGameIds,
    pendingEacPromptGameId,
    requestEacPrompt,
    requestDeleteGame,
    requestPurgeGame,
    requestUninstallGame,
    requestRenameGame,
    refreshGames,
    refreshGameGroups,
    refreshSelectedGameData,
    openBundleExport,
    openBundleImport,
    pollRunningGames,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      activeGameTab: s.activeGameTab,
      setActiveGameTab: s.setActiveGameTab,
      patches: s.patches,
      snapshots: s.snapshots,
      runningGameIds: s.runningGameIds,
      pendingEacPromptGameId: s.pendingEacPromptGameId,
      requestEacPrompt: s.requestEacPrompt,
      requestDeleteGame: s.requestDeleteGame,
      requestPurgeGame: s.requestPurgeGame,
      requestUninstallGame: s.requestUninstallGame,
      requestRenameGame: s.requestRenameGame,
      refreshGames: s.refreshGames,
      refreshGameGroups: s.refreshGameGroups,
      refreshSelectedGameData: s.refreshSelectedGameData,
      openBundleExport: s.openBundleExport,
      openBundleImport: s.openBundleImport,
      pollRunningGames: s.pollRunningGames,
      pushToast: s.pushToast,
    })),
  );

  const [launchHovered, setLaunchHovered] = useState(false);
  const [launching, setLaunching] = useState(false);
  const [stopping, setStopping] = useState(false);
  const pollTimersRef = useRef<number[]>([]);
  const titleHeadingRef = useRef<HTMLHeadingElement>(null);
  const titleInnerRef = useRef<HTMLSpanElement>(null);
  const [titleOverflow, setTitleOverflow] = useState(false);
  const [eacGuardOpen, setEacGuardOpen] = useState(false);
  const [disablingAndLaunching, setDisablingAndLaunching] = useState(false);
  const isRunning = runningGameIds.includes(game.id);

  useEffect(() => {
    return () => {
      for (const timer of pollTimersRef.current) {
        window.clearTimeout(timer);
      }
      pollTimersRef.current = [];
    };
  }, []);
  const spotX = useMotionValue(240);
  const spotY = useMotionValue(80);
  const [spotActive, setSpotActive] = useState(false);

  const handleHeaderMouseMove = (e: MouseEvent<HTMLElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    spotX.set(e.clientX - rect.left);
    spotY.set(e.clientY - rect.top);
    if (!spotActive) setSpotActive(true);
  };

  const [launchConfigOpen, setLaunchConfigOpen] = useState(false);
  const [launchPathInput, setLaunchPathInput] = useState(game.customLaunchPath);
  const [launchArgsInput, setLaunchArgsInput] = useState(game.customLaunchArgs);
  const [launchCandidates, setLaunchCandidates] = useState<LaunchCandidate[]>([]);
  const [savingLaunchConfig, setSavingLaunchConfig] = useState(false);

  useEffect(() => {
    setLaunchPathInput(game.customLaunchPath);
    setLaunchArgsInput(game.customLaunchArgs);
  }, [game.id, game.customLaunchPath, game.customLaunchArgs]);

  useEffect(() => {
    if (pendingEacPromptGameId === game.id) {
      setEacGuardOpen(true);
      requestEacPrompt(null);
    }
  }, [game.id, pendingEacPromptGameId, requestEacPrompt]);

  const handleOpenGameDir = async () => {
    try {
      await api.openInExplorer(game.installDir, false);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleCopyInstallDir = async () => {
    await copyToClipboard(game.installDir);
    pushToast("success", "已复制游戏路径");
  };

  const handleTitleCopy = (e: ClipboardEvent<HTMLElement>) => {
    const selection = window.getSelection();
    const heading = titleHeadingRef.current;
    if (
      !heading ||
      !selection ||
      selection.isCollapsed ||
      selection.rangeCount === 0
    ) {
      return;
    }
    const range = selection.getRangeAt(0);
    if (!range.intersectsNode(heading)) {
      return;
    }

    const clipped = range.cloneRange();
    if (!heading.contains(range.startContainer)) {
      const outsideBefore = document.createRange();
      outsideBefore.setStart(range.startContainer, range.startOffset);
      outsideBefore.setEnd(heading, 0);
      if (outsideBefore.toString().trim().length > 0) {
        return;
      }
      clipped.setStart(heading, 0);
    }
    if (!heading.contains(range.endContainer)) {
      const outsideAfter = document.createRange();
      outsideAfter.setStart(heading, heading.childNodes.length);
      outsideAfter.setEnd(range.endContainer, range.endOffset);
      if (outsideAfter.toString().trim().length > 0) {
        return;
      }
      clipped.setEnd(heading, heading.childNodes.length);
    }

    const fragment = clipped.cloneContents();
    let srFallback = "";
    for (const srNode of fragment.querySelectorAll(".sr-only")) {
      if (!srFallback) {
        srFallback = (srNode.textContent ?? "").replace(/\r?\n/g, "");
      }
      srNode.remove();
    }
    for (const ellipsisNode of fragment.querySelectorAll(
      "[data-title-ellipsis]",
    )) {
      ellipsisNode.remove();
    }

    const visibleText = (fragment.textContent ?? "").replace(/\r?\n/g, "");
    const cleanText = visibleText || srFallback;
    if (!cleanText) return;
    e.preventDefault();
    e.clipboardData.setData("text/plain", cleanText);
  };

  const handlePickCover = async () => {
    const picked = await open({
      directory: false,
      multiple: false,
      title: "选择游戏封面",
      filters: [
        {
          name: "图片",
          extensions: ["png", "jpg", "jpeg", "webp", "bmp", "gif"],
        },
      ],
    });
    if (typeof picked !== "string") return;
    try {
      await api.updateGameCover(game.id, picked);
      await refreshGames();
      pushToast("success", "已更新游戏封面");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleResetCover = async () => {
    try {
      await api.updateGameCover(game.id, null);
      await refreshGames();
      pushToast("success", "已恢复默认封面");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handlePickBundleImport = async () => {
    const picked = await open({
      directory: false,
      multiple: false,
      title: "选择 ModVault 迁移包 (.mvpack)",
      filters: [{ name: "ModVault 迁移包", extensions: ["mvpack"] }],
    });
    if (typeof picked === "string" && picked.trim()) {
      openBundleImport(picked.trim());
    }
  };

  const handleCycleSyncPolicy = async () => {
    const order: SyncPatchPolicy[] = ["inherit", "always", "never"];
    const idx = order.indexOf(game.syncPatchPolicy ?? "inherit");
    const next = order[(idx + 1) % order.length];
    const labels: Record<SyncPatchPolicy, string> = {
      inherit: "跟随全局设置",
      always: "始终同步补丁",
      never: "仅同步存档",
    };
    try {
      await api.updateGameSyncPatchPolicy(game.id, next);
      await refreshGames();
      pushToast("success", `已切换补丁同步策略为「${labels[next]}」`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const enabledPatchCount = patches.filter((p) => p.enabled).length;
  const modCount = patches.filter((p) => p.category !== "patch").length;
  const patchCount = patches.filter((p) => p.category === "patch").length;

  const openLaunchConfig = async () => {
    setLaunchPathInput(game.customLaunchPath);
    setLaunchArgsInput(game.customLaunchArgs);
    setLaunchConfigOpen(true);
    try {
      const list = await api.detectLaunchCandidates(game.id);
      setLaunchCandidates(list);
    } catch {
      setLaunchCandidates([]);
    }
  };

  const executeLaunch = async (mode: "auto" | "steam" | "custom" | "direct") => {
    setLaunching(true);
    try {
      const msg = await api.launchGame(game.id, mode);
      pushToast("success", msg);
      void pollRunningGames();
      for (const delayMs of [900, 2400]) {
        const timer = window.setTimeout(() => {
          void pollRunningGames();
        }, delayMs);
        pollTimersRef.current.push(timer);
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setLaunching(false);
    }
  };

  const handleStopGame = async () => {
    setStopping(true);
    try {
      await api.stopGame(game.id);
      await pollRunningGames();
      pushToast("info", `已停止「${game.name}」`);
    } catch (err) {
      await pollRunningGames();
      pushToast("error", extractErrorMessage(err));
    } finally {
      setStopping(false);
    }
  };

  const handleLaunchRequest = (mode: "auto" | "steam" | "custom" | "direct") => {
    const resolvedMode =
      mode === "auto"
        ? game.customLaunchPath.trim()
          ? "custom"
          : game.source === "steam" && game.steamAppId
            ? "steam"
            : "direct"
        : mode;

    if (
      resolvedMode === "steam" &&
      game.hasAntiCheat &&
      enabledPatchCount > 0
    ) {
      setEacGuardOpen(true);
      return;
    }
    void executeLaunch(resolvedMode);
  };

  const handleDisableAllAndLaunchSteam = async () => {
    setDisablingAndLaunching(true);
    try {
      const active = patches
        .filter((p) => p.enabled)
        .sort((a, b) => (b.enableOrder ?? 0) - (a.enableOrder ?? 0));
      for (const p of active) {
        await api.disablePatch(p.id);
      }
      await refreshSelectedGameData();
      setEacGuardOpen(false);
      await executeLaunch("steam");
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setDisablingAndLaunching(false);
    }
  };

  const handleBrowseLaunchExe = async () => {
    const picked = await open({
      directory: false,
      multiple: false,
      defaultPath: game.dirExists ? game.installDir : undefined,
      title: "选择启动程序或脚本",
      filters: [{ name: "可执行文件或脚本", extensions: ["exe", "bat", "cmd"] }],
    });
    if (typeof picked === "string") {
      setLaunchPathInput(picked);
    }
  };

  const handleSaveLaunchConfig = async (clear = false) => {
    setSavingLaunchConfig(true);
    try {
      const nextPath = clear ? "" : launchPathInput.trim();
      const nextArgs = clear ? "" : launchArgsInput.trim();
      await api.updateGameLaunchConfig(game.id, nextPath, nextArgs);
      await refreshGames();
      setLaunchConfigOpen(false);
      pushToast(
        "success",
        nextPath ? "已保存自定义启动项" : "已恢复默认启动方式",
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setSavingLaunchConfig(false);
    }
  };

  const handleRelocateInstallDir = async () => {
    const picked = await open({
      directory: true,
      multiple: false,
      defaultPath: game.dirExists ? game.installDir : undefined,
      title: "选择新的游戏安装目录",
    });
    if (typeof picked === "string" && picked.trim()) {
      try {
        await api.relocateGameInstallDir(game.id, picked.trim());
        await Promise.all([refreshGames(), refreshGameGroups()]);
        pushToast("success", "已重新定位游戏目录");
      } catch (err) {
        pushToast("error", extractErrorMessage(err));
      }
    }
  };

  const tabs: { id: GameTab; label: string; count: number }[] = [
    { id: "mods", label: "Mod", count: modCount },
    { id: "patches", label: "补丁", count: patchCount },
    { id: "saves", label: "存档", count: snapshots.length },
  ];

  const visualLen = computeVisualNameLength(game.name);
  const titleFontClass =
    visualLen <= 28
      ? "text-[22px] sm:text-2xl"
      : visualLen <= 52
        ? "text-[18px] sm:text-[19px]"
        : "text-[16px] sm:text-[17px]";

  useEffect(() => {
    const el = titleInnerRef.current;
    if (!el) return;
    const check = () => {
      setTitleOverflow(el.scrollWidth > el.clientWidth + 1);
    };
    check();
    const raf = window.requestAnimationFrame(check);
    const ro = new ResizeObserver(check);
    ro.observe(el);
    return () => {
      window.cancelAnimationFrame(raf);
      ro.disconnect();
    };
  }, [game.id, game.name, titleFontClass]);

  return (
    <div className="flex h-full min-h-0 flex-col overflow-hidden">
      {/* Hero Banner: Cover-Adaptive Atmosphere + RewampUI SpotlightGrid + 3D PosterTiltCard */}
      <header
        onMouseMove={handleHeaderMouseMove}
        onMouseLeave={() => setSpotActive(false)}
        onCopy={handleTitleCopy}
        className="relative shrink-0 overflow-hidden border-b border-border/80 bg-secondary/30"
      >
        {game.coverPath ? (
          <>
            <img
              src={convertFileSrc(game.coverPath)}
              alt=""
              aria-hidden
              decoding="async"
              className="pointer-events-none absolute inset-0 h-full w-full scale-105 object-cover opacity-18 blur-lg dark:opacity-22"
            />
            <div
              aria-hidden
              className="pointer-events-none absolute inset-0 bg-gradient-to-b from-background/20 via-background/70 to-background"
            />
          </>
        ) : (
          <AmbientGlowOrbs />
        )}

        <SpotlightGrid mouseX={spotX} mouseY={spotY} active={spotActive} />

        <div className="relative z-10 mx-auto max-w-5xl px-7 py-5">
          <div className="flex items-stretch gap-5">
            <PosterTiltCard>
              <div className="group/cover relative size-full">
                {game.coverPath ? (
                  <img
                    src={convertFileSrc(game.coverPath)}
                    alt=""
                    className={`size-full object-cover ${
                      !game.dirExists ? "grayscale opacity-80" : ""
                    }`}
                  />
                ) : (
                  <div className="flex size-full items-center justify-center bg-gradient-to-br from-muted to-card text-2xl font-bold text-muted-foreground">
                    {game.name.slice(0, 1).toUpperCase()}
                  </div>
                )}

                <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-center justify-center gap-1 bg-gradient-to-t from-black/70 via-black/35 to-transparent px-1.5 pt-4 pb-1.5 opacity-0 transition-opacity duration-150 group-hover/cover:pointer-events-auto group-hover/cover:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100">
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <button
                        type="button"
                        aria-label="更换封面"
                        onClick={() => void handlePickCover()}
                        className="flex h-6 w-6 cursor-pointer items-center justify-center rounded-md bg-white/15 text-white backdrop-blur-xs transition-colors hover:bg-white/30"
                      >
                        <AppIcon name="image-plus" size={13} />
                      </button>
                    </TooltipTrigger>
                    <TooltipContent side="bottom">更换封面</TooltipContent>
                  </Tooltip>

                  {game.coverPath && (
                    <Tooltip>
                      <TooltipTrigger asChild>
                        <button
                          type="button"
                          aria-label="恢复默认封面"
                          onClick={() => void handleResetCover()}
                          className="flex h-6 w-6 cursor-pointer items-center justify-center rounded-md bg-white/15 text-white backdrop-blur-xs transition-colors hover:bg-white/30"
                        >
                          <AppIcon name="rotate-ccw" size={12} />
                        </button>
                      </TooltipTrigger>
                      <TooltipContent side="bottom">恢复默认</TooltipContent>
                    </Tooltip>
                  )}
                </div>
              </div>
            </PosterTiltCard>

            <div className="flex h-[124px] min-w-0 flex-1 flex-col justify-between">
              <div className="flex flex-col gap-1.5">
                <div className="group/title flex h-8 min-w-0 items-center gap-1.5">
                  <h1
                    ref={titleHeadingRef}
                    title={game.name}
                    className={cn(
                      "flex h-8 min-w-0 items-center font-bold tracking-tight text-foreground",
                      titleFontClass,
                    )}
                  >
                    <span
                      ref={titleInnerRef}
                      className="block min-w-0 overflow-hidden"
                    >
                      <VerticalCutReveal
                        key={`${game.id}:${game.name}`}
                        splitBy="characters"
                        staggerDuration={Math.min(
                          0.018,
                          0.22 / Math.max(game.name.length, 1),
                        )}
                        containerClassName="flex-nowrap whitespace-nowrap"
                        wordLevelClassName="shrink-0 pb-0.5"
                      >
                        {game.name}
                      </VerticalCutReveal>
                    </span>
                    {titleOverflow && (
                      <span
                        aria-hidden="true"
                        data-title-ellipsis="true"
                        className="shrink-0 pl-0.5 text-muted-foreground"
                      >
                        ...
                      </span>
                    )}
                  </h1>
                  <button
                    type="button"
                    aria-label="重命名游戏"
                    title="重命名游戏"
                    onClick={() => requestRenameGame(game)}
                    className="flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted-foreground/70 opacity-0 transition-opacity group-hover/title:opacity-100 focus-visible:opacity-100 hover:bg-muted/70 hover:text-foreground"
                  >
                    <AppIcon name="pencil" size={13} />
                  </button>
                </div>

                {/* Lightweight Frameless Meta Line */}
                <div className="flex h-6 min-w-0 items-center gap-x-3 text-xs text-muted-foreground">
                  <span className="shrink-0 text-[11px] text-muted-foreground/85">
                    {game.source === "steam" ? "Steam" : "本地"}
                  </span>

                  {game.dirExists ? (
                    <>
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <CenterUnderline
                            onClick={() => void handleOpenGameDir()}
                            className="shrink-0 text-xs font-medium text-foreground/80 hover:text-foreground"
                          >
                            <AppIcon name="folder-open" className="h-3.5 w-3.5" />
                            打开目录
                          </CenterUnderline>
                        </TooltipTrigger>
                        <TooltipContent
                          side="bottom"
                          className="max-w-md break-all font-mono"
                        >
                          {game.installDir}
                        </TooltipContent>
                      </Tooltip>

                      <Tooltip>
                        <TooltipTrigger asChild>
                          <button
                            type="button"
                            aria-label="复制游戏路径"
                            onClick={() => void handleCopyInstallDir()}
                            className="flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground/75 transition-colors hover:bg-muted/60 hover:text-foreground"
                          >
                            <AppIcon name="copy" size={12} />
                          </button>
                        </TooltipTrigger>
                        <TooltipContent side="bottom">复制游戏路径</TooltipContent>
                      </Tooltip>
                    </>
                  ) : (
                    <span className="text-[11px] text-muted-foreground/80">
                      未检测到安装目录
                    </span>
                  )}
                </div>
              </div>

              {/* Compact Bottom Baseline Row: Frosted Segmented Tabs + Actions */}
              <div className="flex shrink-0 items-center justify-between gap-2.5">
                <SegmentedTabs
                  items={tabs}
                  value={activeGameTab}
                  onValueChange={setActiveGameTab}
                  layoutId="game-detail-tab-pill"
                  frosted
                />

                <div className="flex shrink-0 items-center gap-2">
                  <div className="inline-flex items-center overflow-hidden rounded-lg shadow-xs">
                    <Tooltip
                      open={
                        !isRunning && game.customLaunchPath.trim()
                          ? undefined
                          : false
                      }
                    >
                      <TooltipTrigger asChild>
                        <Button
                          variant={isRunning ? "destructive" : "default"}
                          size="sm"
                          disabled={
                            launching || stopping || (!game.dirExists && !isRunning)
                          }
                          onClick={() =>
                            isRunning
                              ? void handleStopGame()
                              : handleLaunchRequest("auto")
                          }
                          onMouseEnter={() => setLaunchHovered(true)}
                          onMouseLeave={() => setLaunchHovered(false)}
                          className="rounded-r-none pr-2.5"
                        >
                          <MorphToggleIcon
                            kind={{ type: "playStop", running: isRunning }}
                            size={13}
                            className="fill-current"
                          />
                          <TextRoll
                            hovered={launchHovered}
                            hoverClassName="text-current"
                          >
                            {isRunning
                              ? stopping
                                ? "停止中..."
                                : "停止游戏"
                              : !game.dirExists
                                ? "已卸载"
                                : game.customLaunchPath.trim()
                                  ? "自定义启动"
                                  : "启动游戏"}
                          </TextRoll>
                        </Button>
                      </TooltipTrigger>
                      {!isRunning && game.customLaunchPath.trim() && (
                        <TooltipContent
                          side="bottom"
                          className="max-w-sm break-all font-mono"
                        >
                          {game.customLaunchPath}
                        </TooltipContent>
                      )}
                    </Tooltip>

                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <Button
                          variant={isRunning ? "destructive" : "default"}
                          size="sm"
                          disabled={launching || stopping}
                          aria-label="选择启动方式"
                          className={
                            isRunning
                              ? "rounded-l-none border-l border-destructive-foreground/20 px-1.5"
                              : "rounded-l-none border-l border-primary-foreground/20 px-1.5"
                          }
                        >
                          <AppIcon name="chevron-down" className="h-3.5 w-3.5" />
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end" className="w-48">
                        {game.customLaunchPath.trim() && (
                          <DropdownMenuItem
                            onSelect={() => handleLaunchRequest("custom")}
                          >
                            <AppIcon name="terminal" className="h-3.5 w-3.5 text-accent" />
                            运行自定义启动项
                          </DropdownMenuItem>
                        )}
                        {game.steamAppId && (
                          <DropdownMenuItem
                            onSelect={() => handleLaunchRequest("steam")}
                          >
                            <AppIcon name="play" className="h-3.5 w-3.5 text-muted-foreground" />
                            通过 Steam 启动
                          </DropdownMenuItem>
                        )}
                        {game.dirExists && (
                          <DropdownMenuItem
                            onSelect={() => handleLaunchRequest("direct")}
                          >
                            <AppIcon name="folder-open" className="h-3.5 w-3.5 text-muted-foreground" />
                            直接运行主程序
                          </DropdownMenuItem>
                        )}
                        <DropdownMenuSeparator />
                        <DropdownMenuItem
                          onSelect={() => void openLaunchConfig()}
                        >
                          <AppIcon name="settings-2" className="h-3.5 w-3.5 text-muted-foreground" />
                          配置自定义启动项...
                        </DropdownMenuItem>
                        {game.source === "manual" && (
                          <DropdownMenuItem
                            onSelect={() => void handleRelocateInstallDir()}
                          >
                            <AppIcon
                              name="folder-cog"
                              className="h-3.5 w-3.5 text-muted-foreground"
                            />
                            重新定位目录...
                          </DropdownMenuItem>
                        )}
                        <DropdownMenuSeparator />
                        <DropdownMenuItem onSelect={() => openBundleExport(game)}>
                          <AppIcon name="file-archive" className="h-3.5 w-3.5 text-muted-foreground" />
                          导出迁移包 (.mvpack)
                        </DropdownMenuItem>
                        <DropdownMenuItem onSelect={() => void handlePickBundleImport()}>
                          <AppIcon name="folder-input" className="h-3.5 w-3.5 text-muted-foreground" />
                          导入迁移包 (.mvpack)
                        </DropdownMenuItem>
                        <DropdownMenuItem onSelect={() => void handleCycleSyncPolicy()}>
                          <AppIcon name="arrow-left-right" className="h-3.5 w-3.5 text-muted-foreground" />
                          <span>
                            补丁同步：
                            {game.syncPatchPolicy === "always"
                              ? "始终同步"
                              : game.syncPatchPolicy === "never"
                                ? "仅同步存档"
                                : "跟随全局"}
                          </span>
                        </DropdownMenuItem>
                        {game.dirExists && (
                          <>
                            <DropdownMenuSeparator />
                            <DropdownMenuItem
                              onSelect={() => requestUninstallGame(game)}
                            >
                              <AppIcon
                                name="package-x"
                                className="h-3.5 w-3.5 text-muted-foreground"
                              />
                              {game.source === "steam" && Boolean(game.steamAppId)
                                ? "卸载游戏..."
                                : "卸载前清理..."}
                            </DropdownMenuItem>
                          </>
                        )}
                        {!game.dirExists &&
                          (game.patchCount > 0 || game.snapshotCount > 0) && (
                            <>
                              <DropdownMenuSeparator />
                              <DropdownMenuItem
                                onSelect={() => requestPurgeGame(game)}
                                className="text-destructive focus:bg-destructive/10 focus:text-destructive"
                              >
                                <AppIcon name="trash-2" className="h-3.5 w-3.5" />
                                清理残留归档...
                              </DropdownMenuItem>
                            </>
                          )}
                        {((game.source === "manual" && game.dirExists) ||
                          (!game.dirExists &&
                            game.patchCount === 0 &&
                            game.snapshotCount === 0)) && (
                          <>
                            <DropdownMenuSeparator />
                            <DropdownMenuItem
                              onSelect={() => requestDeleteGame(game)}
                              className="text-destructive focus:bg-destructive/10 focus:text-destructive"
                            >
                              <AppIcon name="trash-2" className="h-3.5 w-3.5" />
                              彻底删除记录...
                            </DropdownMenuItem>
                          </>
                        )}
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </header>

      {/* Scrollable Tab Content Area */}
      <ScrollArea className="min-h-0 flex-1">
        <div className="mx-auto max-w-5xl px-7 py-5">
          {!game.dirExists && activeGameTab !== "saves" && (
            <div className="alert alert-soft mb-4 text-xs">
              <AppIcon name="info" size={14} className="shrink-0 text-muted-foreground" />
              <span>
                未检测到安装目录，当前无法部署 Mod 或补丁，历史存档仍可随时备份或还原。
              </span>
              <div className="flex items-center gap-2">
                {game.source === "manual" && (
                  <Button
                    type="button"
                    variant="outline"
                    size="xs"
                    onClick={() => void handleRelocateInstallDir()}
                  >
                    <AppIcon name="folder-cog" size={12} />
                    重新定位目录
                  </Button>
                )}
                {(game.patchCount > 0 || game.snapshotCount > 0) && (
                    <Button
                      type="button"
                      variant="outline"
                      size="xs"
                      onClick={() => requestPurgeGame(game)}
                    >
                      <AppIcon name="trash-2" size={12} />
                      清理残留归档
                    </Button>
                  )}
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  onClick={() => setActiveGameTab("saves")}
                >
                  查看存档
                </Button>
              </div>
            </div>
          )}
          {activeGameTab === "mods" && (
            <PatchPanel game={game} category="mod" />
          )}
          {activeGameTab === "patches" && (
            <PatchPanel game={game} category="patch" />
          )}
          {activeGameTab === "saves" && <SavePanel game={game} />}
        </div>
      </ScrollArea>

      {/* Custom Launcher Config Dialog */}
      <Dialog open={launchConfigOpen} onOpenChange={setLaunchConfigOpen}>
        <DialogContent className="max-w-lg">
          <DialogHeader>
            <DialogTitle>配置启动方式</DialogTitle>
            <p className="text-xs text-muted-foreground">
              可绑定 ModEngine2 启动脚本（.bat）、主程序或离线启动器。
            </p>
          </DialogHeader>

          <div className="space-y-4">
            {launchCandidates.length > 0 && (
              <div className="space-y-1.5">
                <label className="text-xs font-medium text-foreground">
                  已探测到游戏目录启动项
                </label>
                <div className="flex flex-wrap gap-1.5">
                  {launchCandidates.map((cand) => {
                    const active =
                      launchPathInput.trim().toLowerCase() ===
                      cand.path.toLowerCase();
                    return (
                      <button
                        key={cand.path}
                        type="button"
                        onClick={() => setLaunchPathInput(cand.path)}
                        className={`cursor-pointer rounded-lg border px-2.5 py-1 font-mono text-[11px] transition-colors ${
                          active
                            ? "border-accent/60 bg-accent/14 font-medium text-accent"
                            : "border-border bg-muted/50 text-foreground/85 hover:bg-muted"
                        }`}
                      >
                        {cand.label}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="space-y-1.5">
              <label className="text-xs font-medium text-foreground">
                启动程序 / 脚本路径
              </label>
              <div className="flex gap-2">
                <Input
                  value={launchPathInput}
                  onChange={(e) => setLaunchPathInput(e.target.value)}
                  placeholder="留空则使用默认方式启动"
                  className="text-xs"
                />
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => void handleBrowseLaunchExe()}
                >
                  浏览
                </Button>
              </div>
            </div>

            <div className="space-y-1.5">
              <label className="text-xs font-medium text-foreground">
                附加启动参数（可选）
              </label>
              <Input
                value={launchArgsInput}
                onChange={(e) => setLaunchArgsInput(e.target.value)}
                placeholder="例如：-offline"
                className="text-xs"
              />
            </div>
          </div>

          <DialogFooter className="gap-2">
            {game.customLaunchPath.trim() && (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={savingLaunchConfig}
                onClick={() => void handleSaveLaunchConfig(true)}
                className="mr-auto text-muted-foreground"
              >
                恢复默认
              </Button>
            )}
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => setLaunchConfigOpen(false)}
            >
              取消
            </Button>
            <Button
              type="button"
              size="sm"
              disabled={savingLaunchConfig}
              onClick={() => void handleSaveLaunchConfig(false)}
            >
              {savingLaunchConfig ? "保存中..." : "保存配置"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Anti-Cheat Safety Guard Dialog */}
      <Dialog open={eacGuardOpen} onOpenChange={setEacGuardOpen}>
        <DialogContent className="max-w-md border-warning/40">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2 text-warning">
              <AppIcon name="shield-alert" size={20} className="h-5 w-5" />
              反作弊与联机安全提醒
            </DialogTitle>
          </DialogHeader>

          <p className="text-xs leading-relaxed text-muted-foreground">
            检测到「{game.name}」包含反作弊组件，且当前仍有{" "}
            <strong className="text-foreground">{enabledPatchCount}</strong>{" "}
            个补丁处于启用状态。直接通过 Steam 启动可能被拦截或触发联机风险。
          </p>

          <div className="flex flex-col gap-2 pt-1">
            <Button
              size="sm"
              disabled={disablingAndLaunching}
              onClick={() => void handleDisableAllAndLaunchSteam()}
            >
              {disablingAndLaunching
                ? "正在恢复纯净目录..."
                : "禁用全部补丁后从 Steam 启动（推荐联机）"}
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={disablingAndLaunching}
              onClick={() => {
                setEacGuardOpen(false);
                void openLaunchConfig();
              }}
            >
              绑定 ModEngine2 / 离线启动项
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={disablingAndLaunching}
              onClick={() => {
                setEacGuardOpen(false);
                void executeLaunch("steam");
              }}
              className="text-muted-foreground"
            >
              仍然直接通过 Steam 启动
            </Button>
          </div>
        </DialogContent>
      </Dialog>
    </div>
  );
}
