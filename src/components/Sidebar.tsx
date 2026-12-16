import { convertFileSrc } from "@tauri-apps/api/core";
import { AnimatePresence, motion, useMotionValue } from "motion/react";
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { createPortal } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import {
  SIDEBAR_LABEL_CLOSED,
  SIDEBAR_LABEL_OPEN,
  SIDEBAR_WIDTH_CLASS,
} from "../lib/motion";
import { api, extractErrorMessage } from "../lib/tauri";
import { cn } from "../lib/utils";
import { useAppStore, type TopView } from "../store/useAppStore";
import type { Game, GameGroup } from "../types/models";
import { GameContextMenuContent } from "./GameContextMenu";
import { GameCoverImage } from "./GameCoverImage";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { MorphSearchCapsule } from "./ui/morph-search-capsule";
import { ScrollArea } from "./ui/scroll-area";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";

interface SidebarProps {
  onNavigate?: (view: TopView) => void;
  onOpenAddGame?: () => void;
}

const STORAGE_EXPANDED_GROUPS = "mv.sidebar.expandedGroups";

function readExpandedGroups(): Record<string, boolean> {
  try {
    const raw = localStorage.getItem(STORAGE_EXPANDED_GROUPS);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

function compareByName(a: Game, b: Game): number {
  return a.name.localeCompare(b.name, "zh-Hans-CN", { sensitivity: "base" });
}

const DRAG_CARD_W = 68;
const DRAG_CARD_H = 96;
const DRAG_OFFSET_X = DRAG_CARD_W / 2;
const DRAG_OFFSET_Y = 16;

interface SidebarDragState {
  sessionId: number;
  game: Game;
  originX: number;
  originY: number;
  overKey: string | null;
  overGroupName: string | null;
}

interface CachedDropZone {
  key: string;
  groupName: string;
  left: number;
  right: number;
  top: number;
  bottom: number;
}

interface SidebarClosingGhost {
  sessionId: number;
  game: Game;
  kind: "dropped" | "cancelled";
  startX: number;
  startY: number;
  startRotate: number;
  endX: number;
  endY: number;
}

export function Sidebar({ onNavigate, onOpenAddGame }: SidebarProps) {
  const {
    games,
    gameGroups,
    selectedGameId,
    selectedGroupKey,
    runningGameIds,
    selectGame,
    selectGroup,
    openGroupManager,
    requestGroupRename,
    searchQuery,
    setSearchQuery,
    searchTriggerNonce,
    sidebarCollapsed,
    toggleSidebar,
    activeView,
    setActiveView,
    refreshGames,
    refreshGameGroups,
    pollRunningGames,
    requestEacPrompt,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      games: s.games,
      gameGroups: s.gameGroups,
      selectedGameId: s.selectedGameId,
      selectedGroupKey: s.selectedGroupKey,
      runningGameIds: s.runningGameIds,
      selectGame: s.selectGame,
      selectGroup: s.selectGroup,
      openGroupManager: s.openGroupManager,
      requestGroupRename: s.requestGroupRename,
      searchQuery: s.searchQuery,
      setSearchQuery: s.setSearchQuery,
      searchTriggerNonce: s.searchTriggerNonce,
      sidebarCollapsed: s.sidebarCollapsed,
      toggleSidebar: s.toggleSidebar,
      activeView: s.activeView,
      setActiveView: s.setActiveView,
      refreshGames: s.refreshGames,
      refreshGameGroups: s.refreshGameGroups,
      pollRunningGames: s.pollRunningGames,
      requestEacPrompt: s.requestEacPrompt,
      pushToast: s.pushToast,
    })),
  );

  const asideRef = useRef<HTMLElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const pendingFocusSearchRef = useRef(false);
  const launchPollTimersRef = useRef<number[]>([]);
  const dragX = useMotionValue(0);
  const dragY = useMotionValue(0);
  const dragSessionCounterRef = useRef(0);
  const dragPendingRef = useRef<{
    game: Game;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
  } | null>(null);
  const dragStateRef = useRef<SidebarDragState | null>(null);
  const dropZonesRef = useRef<CachedDropZone[]>([]);
  const measureDropZonesRef = useRef<() => void>(() => {});
  const pointerPosRef = useRef({ x: 0, y: 0 });
  const rafIdRef = useRef<number | null>(null);
  const lastScrollTimeRef = useRef(0);
  const hoverExpandTimerRef = useRef<number | null>(null);
  const hoverExpandKeyRef = useRef<string | null>(null);
  const closingGhostTimerRef = useRef<number | null>(null);
  const justMovedTimerRef = useRef<number | null>(null);
  const suppressClickRef = useRef(false);
  const handleDropMoveGameRef = useRef<
    (game: Game, targetKey: string, targetGroupName: string) => Promise<void>
  >(async () => {});
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchFocused, setSearchFocused] = useState(false);
  const [highlightIndex, setHighlightIndex] = useState(0);
  const [expandedGroups, setExpandedGroups] = useState<
    Record<string, boolean>
  >(readExpandedGroups);
  const expandedGroupsRef = useRef(expandedGroups);
  expandedGroupsRef.current = expandedGroups;
  const [dragState, setDragState] = useState<SidebarDragState | null>(null);
  const [closingGhost, setClosingGhost] =
    useState<SidebarClosingGhost | null>(null);
  const [justMovedGameId, setJustMovedGameId] = useState<string | null>(null);
  const [menuAnchor, setMenuAnchor] = useState<{
    id: string;
    x: number;
    y: number;
  } | null>(null);
  const [groupMenuAnchor, setGroupMenuAnchor] = useState<{
    group: GameGroup;
    x: number;
    y: number;
  } | null>(null);

  const isSearchVisible = searchOpen || searchQuery.length > 0;

  const navigateTo = (view: TopView) => {
    if (onNavigate) {
      onNavigate(view);
    } else {
      setActiveView(view);
    }
  };

  const openSearch = () => {
    if (sidebarCollapsed) {
      pendingFocusSearchRef.current = true;
      toggleSidebar();
      return;
    }
    setSearchOpen(true);
    requestAnimationFrame(() => {
      const el = searchInputRef.current;
      if (!el) return;
      el.focus();
      const len = el.value.length;
      el.setSelectionRange(len, len);
    });
  };
  const openSearchRef = useRef(openSearch);
  openSearchRef.current = openSearch;

  useEffect(() => {
    if (searchTriggerNonce > 0) {
      openSearchRef.current();
    }
  }, [searchTriggerNonce]);

  const closeSearch = () => {
    setSearchQuery("");
    setSearchOpen(false);
    searchInputRef.current?.blur();
  };

  useEffect(() => {
    if (!sidebarCollapsed && pendingFocusSearchRef.current) {
      pendingFocusSearchRef.current = false;
      setSearchOpen(true);
      requestAnimationFrame(() => {
        const el = searchInputRef.current;
        if (!el) return;
        el.focus();
        const len = el.value.length;
        el.setSelectionRange(len, len);
      });
    }
  }, [sidebarCollapsed]);

  useEffect(() => {
    return () => {
      for (const timer of launchPollTimersRef.current) {
        window.clearTimeout(timer);
      }
      launchPollTimersRef.current = [];
    };
  }, []);

  handleDropMoveGameRef.current = async (
    game: Game,
    targetKey: string,
    targetGroupName: string,
  ) => {
    try {
      await api.setGameGroup(game.id, targetGroupName);
      setExpandedGroups((prev) => {
        const next = { ...prev, [targetKey]: true };
        localStorage.setItem(STORAGE_EXPANDED_GROUPS, JSON.stringify(next));
        return next;
      });
      await Promise.all([refreshGames(), refreshGameGroups()]);
      if (justMovedTimerRef.current !== null) {
        window.clearTimeout(justMovedTimerRef.current);
      }
      setJustMovedGameId(game.id);
      justMovedTimerRef.current = window.setTimeout(() => {
        setJustMovedGameId(null);
        justMovedTimerRef.current = null;
      }, 950);
      pushToast(
        "success",
        targetGroupName
          ? `已将「${game.name}」移至「${targetGroupName}」`
          : `已将「${game.name}」移出分组`,
      );
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  measureDropZonesRef.current = () => {
    const aside = asideRef.current;
    if (!aside) {
      dropZonesRef.current = [];
      return;
    }
    const vp = aside.querySelector<HTMLElement>(
      '[data-slot="scroll-area-viewport"]',
    );
    const vpRect = vp?.getBoundingClientRect();
    const clipTop = vpRect ? vpRect.top : 0;
    const clipBottom = vpRect ? vpRect.bottom : window.innerHeight;
    const els = aside.querySelectorAll<HTMLElement>("[data-drop-group-key]");
    const zones: CachedDropZone[] = [];
    for (const el of els) {
      const key = el.getAttribute("data-drop-group-key");
      if (!key) continue;
      const groupName = el.getAttribute("data-drop-group-name") ?? "";
      const r = el.getBoundingClientRect();
      const top = Math.max(r.top, clipTop);
      const bottom = Math.min(r.bottom, clipBottom);
      if (bottom <= top) continue;
      zones.push({
        key,
        groupName,
        left: r.left,
        right: r.right,
        top,
        bottom,
      });
    }
    dropZonesRef.current = zones;
  };

  useEffect(() => {
    const clearHoverExpandTimer = () => {
      if (hoverExpandTimerRef.current !== null) {
        window.clearTimeout(hoverExpandTimerRef.current);
        hoverExpandTimerRef.current = null;
      }
      hoverExpandKeyRef.current = null;
    };

    const stopRaf = () => {
      if (rafIdRef.current !== null) {
        window.cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = null;
      }
    };

    const triggerClosingGhost = (ghost: SidebarClosingGhost) => {
      if (closingGhostTimerRef.current !== null) {
        window.clearTimeout(closingGhostTimerRef.current);
      }
      setClosingGhost(ghost);
      closingGhostTimerRef.current = window.setTimeout(() => {
        setClosingGhost((prev) =>
          prev?.sessionId === ghost.sessionId ? null : prev,
        );
        closingGhostTimerRef.current = null;
      }, 360);
    };

    const runFrame = (now: number) => {
      const current = dragStateRef.current;
      if (!current) {
        rafIdRef.current = null;
        return;
      }

      const { x, y } = pointerPosRef.current;
      dragX.set(x - DRAG_OFFSET_X);
      dragY.set(y - DRAG_OFFSET_Y);

      const dt = lastScrollTimeRef.current
        ? Math.min(0.05, (now - lastScrollTimeRef.current) / 1000)
        : 0.016;
      lastScrollTimeRef.current = now;

      const viewport = asideRef.current?.querySelector<HTMLElement>(
        '[data-slot="scroll-area-viewport"]',
      );
      if (viewport) {
        const vpRect = viewport.getBoundingClientRect();
        if (x >= vpRect.left && x <= vpRect.right) {
          let delta = 0;
          if (y < vpRect.top + 36) {
            const ratio = Math.min(
              1,
              Math.max(0.2, (vpRect.top + 36 - y) / 36),
            );
            delta = -280 * ratio * dt;
          } else if (y > vpRect.bottom - 36) {
            const ratio = Math.min(
              1,
              Math.max(0.2, (y - (vpRect.bottom - 36)) / 36),
            );
            delta = 280 * ratio * dt;
          }
          if (delta !== 0) {
            const prevTop = viewport.scrollTop;
            viewport.scrollTop += delta;
            if (viewport.scrollTop !== prevTop) {
              measureDropZonesRef.current();
            }
          }
        }
      }

      let overKey: string | null = null;
      let overGroupName: string | null = null;
      const sourceGroupLower = current.game.groupName.trim().toLowerCase();
      for (const z of dropZonesRef.current) {
        if (x >= z.left && x <= z.right && y >= z.top && y <= z.bottom) {
          if (z.groupName.trim().toLowerCase() !== sourceGroupLower) {
            overKey = z.key;
            overGroupName = z.groupName;
          }
          break;
        }
      }

      if (overKey !== hoverExpandKeyRef.current) {
        clearHoverExpandTimer();
        if (
          overKey &&
          overKey !== "__ungrouped" &&
          !(expandedGroupsRef.current[overKey] ?? true)
        ) {
          hoverExpandKeyRef.current = overKey;
          const keyToExpand = overKey;
          hoverExpandTimerRef.current = window.setTimeout(() => {
            setExpandedGroups((prev) => {
              if (prev[keyToExpand]) return prev;
              const next = { ...prev, [keyToExpand]: true };
              localStorage.setItem(
                STORAGE_EXPANDED_GROUPS,
                JSON.stringify(next),
              );
              return next;
            });
            hoverExpandTimerRef.current = null;
          }, 500);
        }
      }

      if (
        overKey !== current.overKey ||
        overGroupName !== current.overGroupName
      ) {
        const next: SidebarDragState = {
          ...current,
          overKey,
          overGroupName,
        };
        dragStateRef.current = next;
        setDragState(next);
      }

      rafIdRef.current = window.requestAnimationFrame(runFrame);
    };

    const startRaf = () => {
      if (rafIdRef.current === null) {
        lastScrollTimeRef.current = 0;
        rafIdRef.current = window.requestAnimationFrame(runFrame);
      }
    };

    const cancelDrag = () => {
      dragPendingRef.current = null;
      stopRaf();
      clearHoverExpandTimer();
      document.documentElement.classList.remove("mv-dragging");
      const current = dragStateRef.current;
      if (current) {
        dragStateRef.current = null;
        setDragState(null);
        triggerClosingGhost({
          sessionId: current.sessionId,
          game: current.game,
          kind: "cancelled",
          startX: dragX.get(),
          startY: dragY.get(),
          startRotate: current.overKey ? 0 : -2,
          endX: current.originX,
          endY: current.originY,
        });
      }
    };

    const onPointerMove = (e: PointerEvent) => {
      pointerPosRef.current = { x: e.clientX, y: e.clientY };
      if (dragStateRef.current) {
        return;
      }

      const pending = dragPendingRef.current;
      if (!pending) return;
      if (
        Math.hypot(e.clientX - pending.startX, e.clientY - pending.startY) < 6
      ) {
        return;
      }

      if (closingGhostTimerRef.current !== null) {
        window.clearTimeout(closingGhostTimerRef.current);
        closingGhostTimerRef.current = null;
      }
      window.getSelection()?.removeAllRanges();
      setClosingGhost(null);
      setMenuAnchor(null);
      setGroupMenuAnchor(null);
      document.documentElement.classList.add("mv-dragging");
      dragX.set(e.clientX - DRAG_OFFSET_X);
      dragY.set(e.clientY - DRAG_OFFSET_Y);

      const started: SidebarDragState = {
        sessionId: ++dragSessionCounterRef.current,
        game: pending.game,
        originX: pending.originX,
        originY: pending.originY,
        overKey: null,
        overGroupName: null,
      };
      dragStateRef.current = started;
      setDragState(started);
      measureDropZonesRef.current();
      startRaf();
    };

    const onPointerUp = () => {
      dragPendingRef.current = null;
      stopRaf();
      clearHoverExpandTimer();
      document.documentElement.classList.remove("mv-dragging");
      const finished = dragStateRef.current;
      if (!finished) return;
      dragStateRef.current = null;
      setDragState(null);
      suppressClickRef.current = true;
      window.setTimeout(() => {
        suppressClickRef.current = false;
      }, 0);

      const curX = dragX.get();
      const curY = dragY.get();
      const startRotate = finished.overKey ? 0 : -2;

      if (finished.overKey !== null && finished.overGroupName !== null) {
        triggerClosingGhost({
          sessionId: finished.sessionId,
          game: finished.game,
          kind: "dropped",
          startX: curX,
          startY: curY,
          startRotate,
          endX: curX,
          endY: curY,
        });
        void handleDropMoveGameRef.current(
          finished.game,
          finished.overKey,
          finished.overGroupName,
        );
      } else {
        triggerClosingGhost({
          sessionId: finished.sessionId,
          game: finished.game,
          kind: "cancelled",
          startX: curX,
          startY: curY,
          startRotate,
          endX: finished.originX,
          endY: finished.originY,
        });
      }
    };

    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        cancelDrag();
      }
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", cancelDrag);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", cancelDrag);
      window.removeEventListener("keydown", onKeyDown);
      stopRaf();
      clearHoverExpandTimer();
      if (closingGhostTimerRef.current !== null) {
        window.clearTimeout(closingGhostTimerRef.current);
      }
      if (justMovedTimerRef.current !== null) {
        window.clearTimeout(justMovedTimerRef.current);
      }
      document.documentElement.classList.remove("mv-dragging");
    };
  }, [dragX, dragY]);

  const query = searchQuery.trim().toLowerCase();

  const {
    workspaceGames,
    groupedEntries,
    ungroupedGames,
    uninstalledGames,
    searchResults,
  } = useMemo(() => {
    const workspace = games.filter((g) => g.inWorkspace && !g.hidden);
    const installed = workspace.filter((g) => g.dirExists);
    const uninstalled = workspace
      .filter((g) => !g.dirExists)
      .sort(compareByName);

    const byGroupKey = new Map<string, Game[]>();
    const ungrouped: Game[] = [];
    for (const g of installed) {
      const grp = g.groupName.trim();
      if (grp) {
        const key = grp.toLowerCase();
        const list = byGroupKey.get(key) ?? [];
        list.push(g);
        byGroupKey.set(key, list);
      } else {
        ungrouped.push(g);
      }
    }

    const entries: {
      key: string;
      group: GameGroup | null;
      label: string;
      items: Game[];
    }[] = [];
    const seenKeys = new Set<string>();

    for (const grp of gameGroups) {
      const key = grp.name.trim().toLowerCase();
      seenKeys.add(key);
      const items = byGroupKey.get(key) ?? [];
      if (items.length === 0) continue;
      entries.push({
        key: grp.id,
        group: grp,
        label: grp.name,
        items: [...items].sort(compareByName),
      });
    }

    const orphanEntries: {
      key: string;
      group: GameGroup | null;
      label: string;
      items: Game[];
    }[] = [];
    for (const [key, items] of byGroupKey.entries()) {
      if (seenKeys.has(key) || items.length === 0) continue;
      orphanEntries.push({
        key: `orphan:${key}`,
        group: null,
        label: items[0].groupName.trim(),
        items: [...items].sort(compareByName),
      });
    }
    orphanEntries.sort((a, b) =>
      a.label.localeCompare(b.label, "zh-Hans-CN", { sensitivity: "base" }),
    );
    entries.push(...orphanEntries);

    ungrouped.sort(compareByName);

    const matched = query
      ? workspace
          .filter(
            (g) =>
              g.name.toLowerCase().includes(query) ||
              (g.steamAppId?.toLowerCase().includes(query) ?? false),
          )
          .sort((a, b) =>
            a.dirExists !== b.dirExists
              ? a.dirExists
                ? -1
                : 1
              : compareByName(a, b),
          )
      : [];

    return {
      workspaceGames: workspace,
      groupedEntries: entries,
      ungroupedGames: ungrouped,
      uninstalledGames: uninstalled,
      searchResults: matched,
    };
  }, [games, gameGroups, query]);

  const hasSections = groupedEntries.length > 0;

  useEffect(() => {
    if (!dragState) {
      dropZonesRef.current = [];
      return;
    }
    measureDropZonesRef.current();
    const timer = window.setTimeout(() => {
      measureDropZonesRef.current();
    }, 200);
    return () => window.clearTimeout(timer);
  }, [dragState?.sessionId, expandedGroups, ungroupedGames.length]);

  const isGroupExpanded = (key: string) =>
    sidebarCollapsed
      ? true
      : (expandedGroups[key] ?? key !== "__uninstalled");

  const toggleGroupExpanded = (key: string) => {
    setExpandedGroups((prev) => {
      const current = prev[key] ?? key !== "__uninstalled";
      const next = { ...prev, [key]: !current };
      localStorage.setItem(STORAGE_EXPANDED_GROUPS, JSON.stringify(next));
      return next;
    });
  };

  const navigableGames = useMemo(() => {
    if (query) return searchResults;
    const list: Game[] = [];
    if (!hasSections) {
      list.push(...ungroupedGames);
    } else {
      for (const entry of groupedEntries) {
        if (isGroupExpanded(entry.key)) list.push(...entry.items);
      }
      if (isGroupExpanded("__ungrouped")) list.push(...ungroupedGames);
    }
    if (isGroupExpanded("__uninstalled")) list.push(...uninstalledGames);
    return list;
  }, [
    query,
    searchResults,
    hasSections,
    groupedEntries,
    ungroupedGames,
    uninstalledGames,
    expandedGroups,
    sidebarCollapsed,
  ]);

  useEffect(() => {
    setHighlightIndex(0);
  }, [query]);

  useEffect(() => {
    if (
      navigableGames.length > 0 &&
      highlightIndex >= navigableGames.length
    ) {
      setHighlightIndex(navigableGames.length - 1);
    }
  }, [navigableGames.length, highlightIndex]);

  const handleSearchKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      if (navigableGames.length === 0) return;
      e.preventDefault();
      setHighlightIndex((i) => (i + 1) % navigableGames.length);
      return;
    }
    if (e.key === "ArrowUp") {
      if (navigableGames.length === 0) return;
      e.preventDefault();
      setHighlightIndex(
        (i) => (i - 1 + navigableGames.length) % navigableGames.length,
      );
      return;
    }
    if (e.key === "Enter") {
      const target = navigableGames[highlightIndex];
      if (!target) return;
      e.preventDefault();
      void selectGame(target.id);
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      closeSearch();
    }
  };

  const handleQuickLaunch = async (game: Game, e?: MouseEvent) => {
    e?.stopPropagation();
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

  const handleQuickStop = async (game: Game, e?: MouseEvent) => {
    e?.stopPropagation();
    try {
      await api.stopGame(game.id);
      await pollRunningGames();
      pushToast("info", `已停止「${game.name}」`);
    } catch (err) {
      await pollRunningGames();
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleDeleteSidebarGroup = async (group: GameGroup) => {
    try {
      await api.deleteGameGroup(group.id);
      await Promise.all([refreshGames(), refreshGameGroups()]);
      pushToast("info", `已删除分组「${group.name}」`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const renderGameRow = (
    game: Game,
    keyboardHighlighted: boolean,
    isRowVisible = true,
  ) => {
    const isActive =
      activeView === "library" &&
      !selectedGroupKey &&
      selectedGameId === game.id;
    const isRunning = runningGameIds.includes(game.id);
    const menuOpen = menuAnchor?.id === game.id;
    const isDraggingThis = dragState?.game.id === game.id;
    const isJustMoved = !isDraggingThis && justMovedGameId === game.id;
    const canDrag = !sidebarCollapsed && !query && game.dirExists && hasSections;

    return (
      <DropdownMenu
        key={game.id}
        open={menuOpen}
        onOpenChange={(open) => {
          if (!open) setMenuAnchor(null);
        }}
      >
        <div
          onPointerDown={(e) => {
            if (e.button !== 0 || !canDrag) return;
            if ((e.target as HTMLElement).closest("[data-no-drag]")) return;
            e.preventDefault();
            const rect = e.currentTarget.getBoundingClientRect();
            dragPendingRef.current = {
              game,
              startX: e.clientX,
              startY: e.clientY,
              originX: rect.left + 21 - DRAG_OFFSET_X,
              originY: rect.top + rect.height / 2 - DRAG_CARD_H / 2,
            };
          }}
          onContextMenu={(e) => {
            if (sidebarCollapsed) return;
            e.preventDefault();
            const rect = e.currentTarget.getBoundingClientRect();
            const x = Math.max(8, Math.min(rect.width - 8, e.clientX - rect.left));
            const y = Math.max(4, Math.min(rect.height - 4, e.clientY - rect.top));
            setMenuAnchor({ id: game.id, x, y });
          }}
          className={cn(
            "group relative flex h-10 items-center overflow-hidden rounded-lg transition-[background-color,box-shadow,opacity] duration-200",
            isDraggingThis && "opacity-40",
            isJustMoved
              ? "bg-accent/14 ring-1 ring-accent/45 text-foreground"
              : isActive
                ? "bg-muted/85 text-foreground"
                : keyboardHighlighted
                  ? "bg-muted/65 ring-1 ring-border text-foreground"
                  : dragState
                    ? "text-foreground/85"
                    : "text-foreground/85 hover:bg-muted/55 hover:text-foreground",
          )}
        >
          <DropdownMenuTrigger asChild>
            <span
              aria-hidden="true"
              style={
                menuOpen && menuAnchor
                  ? { left: menuAnchor.x, top: menuAnchor.y }
                  : { right: 8, top: "50%" }
              }
              className="pointer-events-none absolute h-0 w-0"
            />
          </DropdownMenuTrigger>
          {isActive && game.coverPath && !sidebarCollapsed && (
            <img
              src={convertFileSrc(game.coverPath)}
              alt=""
              aria-hidden
              decoding="async"
              className="pointer-events-none absolute inset-0 h-full w-full object-cover opacity-12 blur-md dark:opacity-16"
            />
          )}

          {isActive && isRowVisible && (
            <motion.span
              layoutId="sidebar-active-indicator"
              transition={{ type: "spring", stiffness: 500, damping: 36 }}
              className="absolute top-2 bottom-2 left-0 z-20 w-[3px] rounded-full bg-accent"
            />
          )}

          <Tooltip open={sidebarCollapsed ? undefined : false}>
            <TooltipTrigger asChild>
              <button
                type="button"
                onClick={() => {
                  if (suppressClickRef.current) return;
                  void selectGame(game.id);
                }}
                className="relative z-10 flex h-full w-full items-center text-left"
              >
                <span className="flex w-[43px] shrink-0 items-center justify-center">
                  <GameCoverImage
                    coverPath={game.coverPath}
                    alt=""
                    className={cn(
                      "h-7 w-7 rounded-lg",
                      isActive
                        ? "ring-1 ring-accent/50"
                        : "ring-1 ring-border/45",
                    )}
                    imgClassName={cn(
                      "pointer-events-none select-none",
                      !game.dirExists && "grayscale opacity-65",
                    )}
                    fallbackIconSize={14}
                    fallbackIconClassName="text-muted-foreground/75"
                  />
                </span>

                <span
                  className={cn(
                    "min-w-0 flex-1 truncate pr-2 text-[13px]",
                    isActive ? "font-semibold" : "font-normal",
                    !game.dirExists && !isActive && "text-muted-foreground",
                    sidebarCollapsed ? SIDEBAR_LABEL_CLOSED : SIDEBAR_LABEL_OPEN,
                  )}
                >
                  {game.name}
                </span>
              </button>
            </TooltipTrigger>
            <TooltipContent side="right">{game.name}</TooltipContent>
          </Tooltip>

          {!sidebarCollapsed && !dragState && (game.dirExists || isRunning) && (
            <div
              data-no-drag="true"
              className={cn(
                "absolute top-1/2 right-1.5 z-20 -translate-y-1/2 transition-opacity duration-150",
                isRunning
                  ? "pointer-events-auto opacity-100"
                  : "pointer-events-none opacity-0 group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100",
              )}
            >
              <Tooltip>
                <TooltipTrigger asChild>
                  <button
                    type="button"
                    aria-label={isRunning ? `停止 ${game.name}` : `启动 ${game.name}`}
                    onClick={(e) =>
                      void (isRunning
                        ? handleQuickStop(game, e)
                        : handleQuickLaunch(game, e))
                    }
                    className={cn(
                      "flex h-6 w-6 cursor-pointer items-center justify-center rounded-md border border-border/60 bg-popover/92 shadow-2xs backdrop-blur-sm transition-colors",
                      isRunning
                        ? "text-destructive hover:bg-destructive/15"
                        : "text-muted-foreground hover:bg-accent/15 hover:text-accent",
                    )}
                  >
                    <MorphToggleIcon
                      kind={{ type: "playStop", running: isRunning }}
                      size={11}
                    />
                  </button>
                </TooltipTrigger>
                <TooltipContent side="top">
                  {isRunning
                    ? "停止游戏"
                    : game.customLaunchPath.trim()
                      ? "运行自定义启动项"
                      : "启动游戏"}
                </TooltipContent>
              </Tooltip>
            </div>
          )}
        </div>

        <GameContextMenuContent game={game} />
      </DropdownMenu>
    );
  };

  const renderGroupSection = (
    key: string,
    label: string,
    items: Game[],
    highlightedId: string | null,
    group: GameGroup | null,
  ) => {
    if (!group && items.length === 0) return null;
    if (sidebarCollapsed && items.length === 0) return null;

    const expanded = isGroupExpanded(key);
    const selectTargetKey = group ? group.id : key;
    const isUninstalledSection = key === "__uninstalled";
    const isGroupSelected =
      activeView === "library" && selectedGroupKey === selectTargetKey;
    const groupMenuOpen =
      Boolean(group) && groupMenuAnchor?.group.id === group?.id;

    const headerRow = (
      <div
        onContextMenu={(e) => {
          if (sidebarCollapsed || !group) return;
          e.preventDefault();
          const rect = e.currentTarget.getBoundingClientRect();
          const x = Math.max(
            8,
            Math.min(rect.width - 8, e.clientX - rect.left),
          );
          const y = Math.max(
            4,
            Math.min(rect.height - 4, e.clientY - rect.top),
          );
          setGroupMenuAnchor({ group, x, y });
        }}
        className={cn(
          "group relative flex h-9 items-center overflow-hidden rounded-lg transition-colors duration-150",
          isGroupSelected
            ? "bg-muted/85 text-foreground"
            : "text-foreground/85 hover:bg-muted/55 hover:text-foreground",
        )}
      >
        {group && (
          <DropdownMenuTrigger asChild>
            <span
              aria-hidden="true"
              style={
                groupMenuOpen && groupMenuAnchor
                  ? { left: groupMenuAnchor.x, top: groupMenuAnchor.y }
                  : { right: 8, top: "50%" }
              }
              className="pointer-events-none absolute h-0 w-0"
            />
          </DropdownMenuTrigger>
        )}

        {isGroupSelected && !sidebarCollapsed && (
          <motion.span
            layoutId="sidebar-active-indicator"
            transition={{ type: "spring", stiffness: 500, damping: 36 }}
            className="absolute top-2 bottom-2 left-0 z-20 w-[3px] rounded-full bg-accent"
          />
        )}

        <button
          type="button"
          aria-label={expanded ? `收起 ${label}` : `展开 ${label}`}
          onClick={(e) => {
            e.stopPropagation();
            toggleGroupExpanded(key);
          }}
          className="relative z-20 ml-1 flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted-foreground/80 transition-colors hover:bg-background/70 hover:text-foreground"
        >
          <MorphToggleIcon
            kind={{ type: "expandToggle", expanded }}
            size={14}
          />
        </button>

        <button
          type="button"
          onClick={() => selectGroup(selectTargetKey)}
          className="relative z-10 flex h-full min-w-0 flex-1 cursor-pointer items-center gap-1.5 pr-2.5 pl-1 text-left"
        >
          <span
            className={cn(
              "truncate text-[13px] font-semibold tracking-tight",
              isUninstalledSection && !isGroupSelected && "text-muted-foreground",
            )}
          >
            {label}
          </span>
          <span className="shrink-0 text-[12px] font-normal tabular-nums text-muted-foreground/45">
            ({items.length})
          </span>
        </button>
      </div>
    );

    const headerContainer = (
      <div
        className={cn(
          "grid transition-[grid-template-rows,opacity] ease-[cubic-bezier(0.22,1,0.36,1)]",
          sidebarCollapsed
            ? "pointer-events-none grid-rows-[0fr] opacity-0 duration-100"
            : "grid-rows-[1fr] opacity-100 duration-150 delay-[55ms]",
        )}
      >
        <div className="overflow-hidden">{headerRow}</div>
      </div>
    );

    const dropTargetName = key === "__ungrouped" ? "" : label;
    const isValidDropZone =
      Boolean(dragState) &&
      !isUninstalledSection &&
      dropTargetName.trim().toLowerCase() !==
        (dragState?.game.groupName.trim().toLowerCase() ?? "");
    const isDropTarget = isValidDropZone && dragState?.overKey === key;

    return (
      <div
        key={key}
        {...(!isUninstalledSection
          ? {
              "data-drop-group-key": key,
              "data-drop-group-name": dropTargetName,
            }
          : {})}
        className={cn(
          "rounded-xl border transition-[border-color,background-color,box-shadow] duration-150",
          isDropTarget
            ? "border-solid border-accent/75 bg-accent/10 shadow-xs"
            : isValidDropZone
              ? "border-dashed border-foreground/22 bg-muted/15"
              : "border-transparent",
        )}
      >
        {group ? (
          <DropdownMenu
            open={groupMenuOpen}
            onOpenChange={(open) => {
              if (!open) setGroupMenuAnchor(null);
            }}
          >
            {headerContainer}
            <DropdownMenuContent
              align="start"
              side="bottom"
              sideOffset={4}
              onCloseAutoFocus={(ev) => ev.preventDefault()}
            >
              <DropdownMenuItem
                onSelect={() => requestGroupRename(group.id)}
              >
                <AppIcon
                  name="pencil"
                  size={13}
                  className="text-muted-foreground"
                />
                <span>重命名分组</span>
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                onSelect={() => void handleDeleteSidebarGroup(group)}
                className="text-destructive focus:bg-destructive/10 focus:text-destructive"
              >
                <AppIcon
                  name="trash-2"
                  size={13}
                  className="text-destructive"
                />
                <span>删除分组</span>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : (
          headerContainer
        )}

        <div
          className={cn(
            "grid",
            sidebarCollapsed
              ? "grid-rows-[1fr] opacity-100 transition-opacity duration-150"
              : cn(
                  "transition-[grid-template-rows,opacity] duration-[190ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
                  expanded && items.length > 0
                    ? "grid-rows-[1fr] opacity-100"
                    : "pointer-events-none grid-rows-[0fr] opacity-0",
                ),
          )}
        >
          <div
            className={cn(
              "overflow-hidden transition-opacity",
              sidebarCollapsed || expanded
                ? "opacity-100 duration-150"
                : "opacity-0 duration-75",
            )}
          >
            <div
              className={cn(
                "space-y-0.5 transition-[margin,padding,border-color] duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
                sidebarCollapsed
                  ? "ml-0 border-l border-transparent pt-0 pl-0"
                  : "ml-[17px] border-l border-border/50 pt-1 pl-2",
              )}
            >
              {items.map((game) =>
                renderGameRow(game, highlightedId === game.id, expanded),
              )}
            </div>
          </div>
        </div>
      </div>
    );
  };

  const highlightedId = searchFocused
    ? (navigableGames[highlightIndex]?.id ?? null)
    : null;

  return (
    <>
      <aside
        ref={asideRef}
        style={{ width: sidebarCollapsed ? 56 : 240 }}
        className={cn(
          "relative flex shrink-0 flex-col overflow-hidden border-r border-border/80 bg-secondary/45 select-none",
          SIDEBAR_WIDTH_CLASS,
        )}
      >
        <div className="flex h-12 shrink-0 items-center border-b border-border/50 px-1.5">
          <MorphSearchCapsule
            value={searchQuery}
            onChange={setSearchQuery}
            open={isSearchVisible}
            collapsed={sidebarCollapsed}
            inputRef={searchInputRef}
            onOpen={openSearch}
            onClose={closeSearch}
            onFocus={() => setSearchFocused(true)}
            onBlur={() => {
              setSearchFocused(false);
              if (!searchQuery.trim()) setSearchOpen(false);
            }}
            onKeyDown={handleSearchKeyDown}
            className="min-w-0 flex-1"
          />
          <div
            className={cn(
              "shrink-0 overflow-hidden transition-[width,margin,opacity] duration-[180ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
              sidebarCollapsed || isSearchVisible
                ? "pointer-events-none ml-0 w-0 opacity-0"
                : "ml-1 w-8 opacity-100",
            )}
          >
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  aria-label="分组管理"
                  onClick={() => openGroupManager(null)}
                  className="flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg text-muted-foreground transition-colors hover:bg-muted/65 hover:text-foreground"
                >
                  <AppIcon name="folder-cog" size={15} />
                </button>
              </TooltipTrigger>
              <TooltipContent side="bottom">分组管理</TooltipContent>
            </Tooltip>
          </div>
        </div>

        <ScrollArea className="min-h-0 flex-1 px-1.5 py-2">
          {query && !sidebarCollapsed ? (
            <div className="space-y-0.5">
              {searchResults.length === 0 ? (
                <div className="px-2 py-6 text-center text-xs text-muted-foreground">
                  未找到匹配的游戏
                </div>
              ) : (
                searchResults.map((game) =>
                  renderGameRow(game, highlightedId === game.id),
                )
              )}
            </div>
          ) : workspaceGames.length === 0 ? (
            <div className="flex flex-col items-center py-6">
              <Tooltip open={sidebarCollapsed ? undefined : false}>
                <TooltipTrigger asChild>
                  <Button
                    variant="ghost"
                    size={sidebarCollapsed ? "icon" : "sm"}
                    onClick={onOpenAddGame}
                    className="h-9 gap-1.5 text-xs text-muted-foreground hover:text-foreground"
                  >
                    <AppIcon name="plus" size={15} />
                    {!sidebarCollapsed && <span>添加游戏</span>}
                  </Button>
                </TooltipTrigger>
                <TooltipContent side="right">添加游戏</TooltipContent>
              </Tooltip>
            </div>
          ) : !hasSections ? (
            <div className="space-y-1">
              {ungroupedGames.map((game) =>
                renderGameRow(game, highlightedId === game.id),
              )}
              {uninstalledGames.length > 0 && (
                <div
                  className={cn(
                    "border-t border-border/50",
                    sidebarCollapsed ? "mt-1.5 pt-1.5" : "mt-2 pt-2",
                  )}
                >
                  {renderGroupSection(
                    "__uninstalled",
                    "已卸载",
                    uninstalledGames,
                    highlightedId,
                    null,
                  )}
                </div>
              )}
            </div>
          ) : (
            <div
              className={cn(
                "transition-[gap] duration-[220ms]",
                sidebarCollapsed ? "space-y-0.5" : "space-y-1.5",
              )}
            >
              {groupedEntries.map((entry) =>
                renderGroupSection(
                  entry.key,
                  entry.label,
                  entry.items,
                  highlightedId,
                  entry.group,
                ),
              )}
              {renderGroupSection(
                "__ungrouped",
                "未分组",
                ungroupedGames,
                highlightedId,
                null,
              )}
              <AnimatePresence initial={false}>
                {dragState &&
                  dragState.game.groupName.trim() !== "" &&
                  ungroupedGames.length === 0 &&
                  !sidebarCollapsed && (
                    <motion.div
                      key="ungroup-drop-zone"
                      data-drop-group-key="__ungrouped"
                      data-drop-group-name=""
                      initial={{ opacity: 0, height: 0 }}
                      animate={{ opacity: 1, height: 36 }}
                      exit={{ opacity: 0, height: 0 }}
                      transition={{ duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
                      className={cn(
                        "flex items-center justify-center gap-1.5 overflow-hidden rounded-xl border text-xs transition-[border-color,background-color,color,box-shadow] duration-150",
                        dragState.overKey === "__ungrouped"
                          ? "border-solid border-accent/75 bg-accent/10 font-medium text-foreground shadow-xs"
                          : "border-dashed border-foreground/22 bg-muted/15 text-muted-foreground",
                      )}
                    >
                      <AppIcon name="folder-input" size={13} />
                      <span>拖到此处移出分组</span>
                    </motion.div>
                  )}
              </AnimatePresence>
              {uninstalledGames.length > 0 && (
                <div
                  className={cn(
                    "border-t border-border/50",
                    sidebarCollapsed ? "mt-1.5 pt-1.5" : "mt-2 pt-2",
                  )}
                >
                  {renderGroupSection(
                    "__uninstalled",
                    "已卸载",
                    uninstalledGames,
                    highlightedId,
                    null,
                  )}
                </div>
              )}
            </div>
          )}
        </ScrollArea>

        <div className="shrink-0 border-t border-border/70 p-1.5">
          <Tooltip open={sidebarCollapsed ? undefined : false}>
            <TooltipTrigger asChild>
              <button
                type="button"
                aria-label="设置"
                onClick={() => navigateTo("settings")}
                className={cn(
                  "relative flex h-9 w-full items-center rounded-lg text-[13px] transition-colors",
                  activeView === "settings"
                    ? "bg-muted/85 font-medium text-foreground"
                    : "text-muted-foreground hover:bg-muted/55 hover:text-foreground",
                )}
              >
                {activeView === "settings" && (
                  <motion.span
                    layoutId="sidebar-active-indicator"
                    transition={{ type: "spring", stiffness: 500, damping: 36 }}
                    className="absolute top-1.5 bottom-1.5 left-0 w-[3px] rounded-full bg-accent"
                  />
                )}
                <span className="flex w-[43px] shrink-0 items-center justify-center">
                  <AppIcon
                    name="settings"
                    size={15}
                    className={cn(
                      activeView === "settings" ? "text-accent" : "",
                    )}
                  />
                </span>
                <span
                  className={cn(
                    "truncate whitespace-nowrap",
                    sidebarCollapsed ? SIDEBAR_LABEL_CLOSED : SIDEBAR_LABEL_OPEN,
                  )}
                >
                  设置
                </span>
              </button>
            </TooltipTrigger>
            <TooltipContent side="right">设置</TooltipContent>
          </Tooltip>
        </div>
      </aside>
      {(dragState || closingGhost) &&
        createPortal(
          <>
            {dragState && (
              <div
                aria-hidden="true"
                className="fixed inset-0 z-[115] cursor-grabbing select-none"
              />
            )}
            {dragState && (
              <motion.div
                key={`drag-${dragState.sessionId}`}
                aria-hidden="true"
                style={{ x: dragX, y: dragY }}
                initial={{ scale: 0.72, opacity: 0, rotate: -2 }}
                animate={{
                  scale: dragState.overKey ? 0.95 : 1,
                  opacity: 1,
                  rotate: dragState.overKey ? 0 : -2,
                }}
                transition={{ type: "spring", stiffness: 540, damping: 34 }}
                className="pointer-events-none fixed top-0 left-0 z-[120] will-change-transform select-none"
              >
                {renderDragGhostCard(dragState.game)}
              </motion.div>
            )}
            {closingGhost && (
              <motion.div
                key={`ghost-${closingGhost.sessionId}-${closingGhost.kind}`}
                aria-hidden="true"
                initial={{
                  x: closingGhost.startX,
                  y: closingGhost.startY,
                  scale: 1,
                  opacity: 0.96,
                  rotate: closingGhost.startRotate,
                }}
                animate={
                  closingGhost.kind === "dropped"
                    ? {
                        x: closingGhost.endX,
                        y: closingGhost.endY,
                        scale: 0.42,
                        opacity: 0,
                        rotate: 0,
                      }
                    : {
                        x: closingGhost.endX,
                        y: closingGhost.endY,
                        scale: 0.45,
                        opacity: 0,
                        rotate: 0,
                      }
                }
                transition={
                  closingGhost.kind === "dropped"
                    ? { duration: 0.16, ease: [0.22, 1, 0.36, 1] }
                    : { type: "spring", stiffness: 460, damping: 34, mass: 0.8 }
                }
                onAnimationComplete={() => {
                  if (closingGhostTimerRef.current !== null) {
                    window.clearTimeout(closingGhostTimerRef.current);
                    closingGhostTimerRef.current = null;
                  }
                  setClosingGhost((prev) =>
                    prev?.sessionId === closingGhost.sessionId ? null : prev,
                  );
                }}
                className="pointer-events-none fixed top-0 left-0 z-[120] will-change-transform select-none"
              >
                {renderDragGhostCard(closingGhost.game)}
              </motion.div>
            )}
          </>,
          document.body,
        )}
    </>
  );
}

function renderDragGhostCard(game: Game) {
  return game.coverPath ? (
    <img
      src={convertFileSrc(game.coverPath)}
      alt=""
      className="h-[96px] w-[68px] rounded-lg object-cover shadow-xl ring-1 ring-border/70"
    />
  ) : (
    <div className="flex h-[96px] w-[68px] flex-col items-center justify-center gap-1.5 rounded-lg border border-border bg-card/95 p-2 text-center shadow-xl backdrop-blur-sm">
      <AppIcon name="gamepad-2" size={18} className="text-muted-foreground" />
      <span className="line-clamp-2 text-[10px] leading-tight font-medium text-foreground">
        {game.name}
      </span>
    </div>
  );
}
