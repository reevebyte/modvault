import { useCallback, useEffect, useState, type MouseEvent } from "react";
import { useShallow } from "zustand/react/shallow";
import {
  SIDEBAR_LABEL_CLOSED,
  SIDEBAR_LABEL_OPEN,
  SIDEBAR_WIDTH_CLASS,
} from "../lib/motion";
import { cn } from "../lib/utils";
import {
  applyResolvedTheme,
  isThemeDark,
  useAppStore,
  type SettingsSection,
} from "../store/useAppStore";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import { MagneticPillBar, MagneticPillItem } from "./ui/magnetic-pill-bar";
import { triggerSkiperThemeTransition } from "./ui/skiper-ui/skiper26";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";

interface TitlebarProps {
  onOpenAddGame: () => void;
  isMaximized: boolean;
  onMaximizedChange: (next: boolean) => void;
}

const SETTINGS_SECTION_LABELS: Record<SettingsSection, string> = {
  general: "常规",
  storage: "存储",
  sync: "同步",
  about: "关于",
};

const isTauriEnv =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export function Titlebar({
  onOpenAddGame,
  isMaximized,
  onMaximizedChange,
}: TitlebarProps) {
  const {
    activeView,
    settingsSection,
    sidebarCollapsed,
    toggleSidebar,
    gameGroups,
    selectedGroupKey,
    settings,
    saveSettings,
  } = useAppStore(
    useShallow((s) => ({
      activeView: s.activeView,
      settingsSection: s.settingsSection,
      sidebarCollapsed: s.sidebarCollapsed,
      toggleSidebar: s.toggleSidebar,
      gameGroups: s.gameGroups,
      selectedGroupKey: s.selectedGroupKey,
      settings: s.settings,
      saveSettings: s.saveSettings,
    })),
  );

  const isDark = isThemeDark(settings?.theme);

  const [alwaysOnTop, setAlwaysOnTop] = useState(false);

  const selectedGroupLabel = selectedGroupKey
    ? selectedGroupKey === "__ungrouped"
      ? "未分组"
      : selectedGroupKey === "__uninstalled"
        ? "已卸载"
        : (gameGroups.find((g) => g.id === selectedGroupKey)?.name ?? "分组")
    : null;

  useEffect(() => {
    if (!isTauriEnv) return;
    let unlisten: (() => void) | undefined;
    let mounted = true;

    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        const [maxState, topState] = await Promise.all([
          win.isMaximized(),
          win.isAlwaysOnTop(),
        ]);
        if (mounted) {
          onMaximizedChange(maxState);
          setAlwaysOnTop(topState);
        }
        unlisten = await win.onResized(async () => {
          if (!mounted) return;
          const max = await win.isMaximized();
          onMaximizedChange(max);
        });
      } catch {
        // Ignore in non-Tauri browser preview
      }
    })();

    return () => {
      mounted = false;
      unlisten?.();
    };
  }, [onMaximizedChange]);

  const handleMinimize = useCallback(async () => {
    if (!isTauriEnv) return;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().minimize();
  }, []);

  const handleToggleMaximize = useCallback(async () => {
    if (!isTauriEnv) return;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const win = getCurrentWindow();
    await win.toggleMaximize();
    onMaximizedChange(await win.isMaximized());
  }, [onMaximizedChange]);

  const handleClose = useCallback(async () => {
    if (!isTauriEnv) return;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().close();
  }, []);

  const handleToggleAlwaysOnTop = useCallback(async () => {
    const next = !alwaysOnTop;
    setAlwaysOnTop(next);
    if (!isTauriEnv) return;
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().setAlwaysOnTop(next);
    } catch {
      setAlwaysOnTop(!next);
    }
  }, [alwaysOnTop]);

  const handleToggleTheme = (e: MouseEvent<HTMLButtonElement>) => {
    const nextMode = isDark ? "light" : "dark";
    triggerSkiperThemeTransition(
      e,
      () => {
        applyResolvedTheme(nextMode);
        if (settings) {
          void saveSettings({ ...settings, theme: nextMode }, true);
        }
      },
      "circle",
      "top-right",
    );
  };

  return (
    <header className="flex h-[42px] shrink-0 select-none items-center border-b border-border/75 bg-background/95">
      {/* Left Zone — synced with Sidebar width (240px <-> 56px) */}
      <div
        style={{ width: sidebarCollapsed ? 56 : 240 }}
        className={cn(
          "flex h-full shrink-0 items-center overflow-hidden border-r border-border/65 bg-secondary/45 px-1.5",
          SIDEBAR_WIDTH_CLASS,
        )}
      >
        <div className="flex w-[43px] shrink-0 items-center justify-center">
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="iconSm"
                onClick={toggleSidebar}
                aria-label={sidebarCollapsed ? "展开侧栏" : "收起侧栏"}
              >
                <MorphToggleIcon
                  kind={{ type: "sidebar", collapsed: sidebarCollapsed }}
                  size={16}
                />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">
              {sidebarCollapsed ? "展开侧栏" : "收起侧栏"}
            </TooltipContent>
          </Tooltip>
        </div>

        <div
          data-tauri-drag-region
          onDoubleClick={() => void handleToggleMaximize()}
          className={cn(
            "flex h-full min-w-0 flex-1 items-center gap-1.5 pl-1",
            sidebarCollapsed ? SIDEBAR_LABEL_CLOSED : SIDEBAR_LABEL_OPEN,
          )}
        >
          <img
            src={isDark ? "/app-icon-light.png" : "/app-icon.png"}
            alt=""
            className="pointer-events-none size-5 shrink-0 object-contain"
          />
          <span className="pointer-events-none whitespace-nowrap text-[13px] font-semibold tracking-tight text-foreground/90">
            ModVault
          </span>
        </div>
      </div>

      {/* Center Zone — Dynamic Breadcrumb & Draggable Window Region */}
      <div
        data-tauri-drag-region
        onDoubleClick={() => void handleToggleMaximize()}
        className="flex h-full min-w-0 flex-1 items-center gap-1.5 px-4 text-xs"
      >
        {activeView === "library" ? (
          selectedGroupLabel ? (
            <>
              <span className="pointer-events-none shrink-0 text-muted-foreground">
                分组
              </span>
              <span className="pointer-events-none text-muted-foreground/45">
                /
              </span>
              <span className="pointer-events-none truncate font-medium text-foreground">
                {selectedGroupLabel}
              </span>
            </>
          ) : null
        ) : (
          <>
            <span className="pointer-events-none shrink-0 text-muted-foreground">
              设置
            </span>
            <span className="pointer-events-none text-muted-foreground/45">
              /
            </span>
            <span className="pointer-events-none truncate font-medium text-foreground">
              {SETTINGS_SECTION_LABELS[settingsSection]}
            </span>
          </>
        )}
      </div>

      {/* Right Zone — Magnetic Pill Tools + Edge-to-Edge Windows 11 Caption Controls */}
      <div className="flex h-full shrink-0 items-center">
        <MagneticPillBar className="mr-1.5">
          <MagneticPillItem
            ariaLabel="添加游戏"
            tooltip="添加游戏"
            onClick={onOpenAddGame}
          >
            <AppIcon name="plus" size={15} />
          </MagneticPillItem>

          <MagneticPillItem
            ariaLabel={alwaysOnTop ? "取消置顶" : "窗口置顶"}
            tooltip={alwaysOnTop ? "取消置顶" : "窗口置顶"}
            active={alwaysOnTop}
            onClick={() => void handleToggleAlwaysOnTop()}
          >
            <AppIcon
              name="pin"
              size={15}
              className={
                alwaysOnTop
                  ? "-rotate-12 transition-transform duration-150"
                  : "transition-transform duration-150"
              }
            />
          </MagneticPillItem>

          <MagneticPillItem
            ariaLabel={isDark ? "切换亮色" : "切换深色"}
            tooltip={isDark ? "切换亮色" : "切换深色"}
            onClick={handleToggleTheme}
          >
            <MorphToggleIcon
              kind={{ type: "theme", dark: isDark }}
              size={15}
            />
          </MagneticPillItem>
        </MagneticPillBar>

        <div className="h-4 w-px bg-border/75" />

        <div className="flex h-full items-stretch">
          <button
            type="button"
            onClick={() => void handleMinimize()}
            aria-label="最小化"
            className="-mb-px flex h-[42px] w-[46px] cursor-pointer items-center justify-center text-muted-foreground transition-colors duration-150 hover:bg-foreground/8 hover:text-foreground active:bg-foreground/12"
          >
            <AppIcon name="win-minimize" size={14} strokeWidth={1.6} />
          </button>
          <button
            type="button"
            onClick={() => void handleToggleMaximize()}
            aria-label={isMaximized ? "还原窗口" : "最大化"}
            className="-mb-px flex h-[42px] w-[46px] cursor-pointer items-center justify-center text-muted-foreground transition-colors duration-150 hover:bg-foreground/8 hover:text-foreground active:bg-foreground/12"
          >
            <MorphToggleIcon
              kind={{ type: "windowMaximize", maximized: isMaximized }}
              size={13}
              strokeWidth={1.6}
            />
          </button>
          <button
            type="button"
            onClick={() => void handleClose()}
            aria-label="关闭窗口"
            className="-mb-px flex h-[42px] w-[46px] cursor-pointer items-center justify-center text-muted-foreground transition-colors duration-150 hover:bg-[#e81123] hover:text-white active:bg-[#c50f1f] active:text-white"
          >
            <AppIcon name="win-close" size={14} strokeWidth={1.6} />
          </button>
        </div>
      </div>
    </header>
  );
}
