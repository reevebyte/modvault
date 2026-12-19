import { AnimatePresence, motion } from "motion/react";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { ExeFinalizeOverlay } from "./components/ExeFinalizeOverlay";
import {
  DeleteGameDialog,
  PurgeGameArchivesDialog,
  RenameGameDialog,
} from "./components/GameContextMenu";
import { GameDetail } from "./components/GameDetail";
import { Sidebar } from "./components/Sidebar";
import { Titlebar } from "./components/Titlebar";
import { VerticalCutReveal } from "./components/fancy/text/vertical-cut-reveal";
import { AppIcon } from "./components/motion/MorphToggleIcon";
import { AmbientGlowOrbs } from "./components/ui/ambient-glow-orbs";
import { Button } from "./components/ui/button";
import { ScrollArea } from "./components/ui/scroll-area";
import { TooltipProvider } from "./components/ui/tooltip";
import { useInitFileDropRouter } from "./lib/useFileDropRouter";
import {
  applyResolvedTheme,
  normalizeThemeMode,
  useAppStore,
  type TopView,
} from "./store/useAppStore";
import type { PatchOpProgress } from "./types/models";

const AddGameModal = lazy(() =>
  import("./components/AddGameModal").then((m) => ({
    default: m.AddGameModal,
  })),
);
const CleanupWizardModal = lazy(() =>
  import("./components/CleanupWizardModal").then((m) => ({
    default: m.CleanupWizardModal,
  })),
);
const GroupManagerModal = lazy(() =>
  import("./components/GroupManagerModal").then((m) => ({
    default: m.GroupManagerModal,
  })),
);
const GameBundleModal = lazy(() =>
  import("./components/GameBundleModal").then((m) => ({
    default: m.GameBundleModal,
  })),
);
const GroupShelfView = lazy(() =>
  import("./components/GroupShelfView").then((m) => ({
    default: m.GroupShelfView,
  })),
);
const SettingsView = lazy(() =>
  import("./components/SettingsView").then((m) => ({
    default: m.SettingsView,
  })),
);

function AppShell() {
  const {
    activeView,
    setActiveView,
    games,
    selectedGameId,
    selectedGroupKey,
    groupManagerOpen,
    groupManagerInitialId,
    closeGroupManager,
    bundleExportGame,
    pendingBundleImportPath,
    pendingUninstallGame,
    requestUninstallGame,
    openBundleImport,
    closeBundleExport,
    closeBundleImport,
    themeSetting,
    autoCheckUpdates,
    loadingInit,
    bootstrap,
    applyRunningGames,
    pollRunningGames,
    refreshGames,
    refreshSelectedGameData,
    refreshAutoBackupStatus,
    toasts,
    dismissToast,
  } = useAppStore(
    useShallow((s) => ({
      activeView: s.activeView,
      setActiveView: s.setActiveView,
      games: s.games,
      selectedGameId: s.selectedGameId,
      selectedGroupKey: s.selectedGroupKey,
      groupManagerOpen: s.groupManagerOpen,
      groupManagerInitialId: s.groupManagerInitialId,
      closeGroupManager: s.closeGroupManager,
      bundleExportGame: s.bundleExportGame,
      pendingBundleImportPath: s.pendingBundleImportPath,
      pendingUninstallGame: s.pendingUninstallGame,
      requestUninstallGame: s.requestUninstallGame,
      openBundleImport: s.openBundleImport,
      closeBundleExport: s.closeBundleExport,
      closeBundleImport: s.closeBundleImport,
      themeSetting: s.settings?.theme,
      autoCheckUpdates: Boolean(s.settings?.autoCheckUpdates),
      loadingInit: s.loadingInit,
      bootstrap: s.bootstrap,
      applyRunningGames: s.applyRunningGames,
      pollRunningGames: s.pollRunningGames,
      refreshGames: s.refreshGames,
      refreshSelectedGameData: s.refreshSelectedGameData,
      refreshAutoBackupStatus: s.refreshAutoBackupStatus,
      toasts: s.toasts,
      dismissToast: s.dismissToast,
    })),
  );

  useInitFileDropRouter(openBundleImport);

  const [addGameOpen, setAddGameOpen] = useState(false);
  const [isMaximized, setIsMaximized] = useState(false);
  const lastFocusRefreshRef = useRef(0);
  const hasAutoCheckedUpdatesRef = useRef(false);

  useEffect(() => {
    void bootstrap();
  }, [bootstrap]);

  useEffect(() => {
    if (loadingInit || !autoCheckUpdates || hasAutoCheckedUpdatesRef.current) {
      return;
    }
    hasAutoCheckedUpdatesRef.current = true;
    const timer = window.setTimeout(() => {
      void useAppStore.getState().checkForUpdates(true);
    }, 2500);
    return () => window.clearTimeout(timer);
  }, [loadingInit, autoCheckUpdates]);

  useEffect(() => {
    const handleGlobalKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey) {
        const key = e.key.toLowerCase();
        if (key === "f" || key === "k") {
          e.preventDefault();
          useAppStore.getState().triggerSidebarSearch();
        }
      }
    };
    window.addEventListener("keydown", handleGlobalKeyDown);
    return () => window.removeEventListener("keydown", handleGlobalKeyDown);
  }, []);

  useEffect(() => {
    const handleContextMenu = (e: MouseEvent) => {
      const target = e.target instanceof Element ? e.target : null;
      if (
        target?.closest(
          'input, textarea, [contenteditable="true"], [data-allow-native-menu="true"]',
        )
      ) {
        return;
      }
      e.preventDefault();
    };
    document.addEventListener("contextmenu", handleContextMenu);
    return () => document.removeEventListener("contextmenu", handleContextMenu);
  }, []);

  useEffect(() => {
    if (loadingInit) return;
    void pollRunningGames();

    const refreshOnReturn = () => {
      void pollRunningGames();
      const now = Date.now();
      if (now - lastFocusRefreshRef.current >= 2500) {
        lastFocusRefreshRef.current = now;
        void refreshGames();
      }
    };

    const onWindowFocus = () => {
      refreshOnReturn();
    };
    const onVisibilityChange = () => {
      if (!document.hidden) {
        refreshOnReturn();
      }
    };

    window.addEventListener("focus", onWindowFocus);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("focus", onWindowFocus);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [loadingInit, pollRunningGames, refreshGames]);

  useEffect(() => {
    if (
      typeof window === "undefined" ||
      !("__TAURI_INTERNALS__" in window)
    ) {
      return;
    }
    let unlistenBackup: (() => void) | undefined;
    let unlistenRunning: (() => void) | undefined;
    let unlistenPatchProgress: (() => void) | undefined;
    let mounted = true;
    void (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const [fnBackup, fnRunning, fnPatchProgress] = await Promise.all([
          listen<{
            gameId: string;
            gameName: string;
            label: string;
          }>("auto-backup-created", (event) => {
            if (!mounted) return;
            void refreshGames();
            void refreshSelectedGameData();
            void refreshAutoBackupStatus();
            if (event.payload?.gameName) {
              useAppStore
                .getState()
                .pushToast("info", `自动备份已保存：${event.payload.gameName}`);
            }
          }),
          listen<string[]>("running-games-changed", (event) => {
            if (!mounted || !Array.isArray(event.payload)) return;
            applyRunningGames(event.payload);
          }),
          listen<PatchOpProgress>("patch-op-progress", (event) => {
            if (!mounted || !event.payload) return;
            if (event.payload.op === "exe_finalize") {
              useAppStore.getState().setExeFinalizeProgress(event.payload);
            }
          }),
        ]);
        if (mounted) {
          unlistenBackup = fnBackup;
          unlistenRunning = fnRunning;
          unlistenPatchProgress = fnPatchProgress;
        } else {
          fnBackup();
          fnRunning();
          fnPatchProgress();
        }
      } catch {
        // Ignore in non-Tauri environments
      }
    })();
    return () => {
      mounted = false;
      unlistenBackup?.();
      unlistenRunning?.();
      unlistenPatchProgress?.();
    };
  }, [
    applyRunningGames,
    refreshGames,
    refreshSelectedGameData,
    refreshAutoBackupStatus,
  ]);

  useEffect(() => {
    const apply = () => {
      applyResolvedTheme(themeSetting);
    };
    apply();
    if (normalizeThemeMode(themeSetting) !== "system") {
      return;
    }
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [themeSetting]);

  const handleNavigate = (next: TopView) => {
    if (next === activeView) return;
    setActiveView(next);
  };

  const selectedGame = games.find((g) => g.id === selectedGameId) ?? null;

  return (
    <TooltipProvider delayDuration={180}>
      <div className="flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground">
        <Titlebar
          onOpenAddGame={() => setAddGameOpen(true)}
          isMaximized={isMaximized}
          onMaximizedChange={setIsMaximized}
        />

        <div className="flex min-h-0 flex-1 overflow-hidden">
          <Sidebar
            onNavigate={handleNavigate}
            onOpenAddGame={() => setAddGameOpen(true)}
          />

          <main className="relative flex flex-1 flex-col overflow-hidden bg-background">
            {loadingInit ? (
              <div className="flex h-full items-center justify-center">
                <span className="loading loading-spinner loading-md text-accent" />
              </div>
            ) : activeView === "settings" ? (
              <ScrollArea className="h-full w-full">
                <Suspense
                  fallback={
                    <div className="flex h-48 items-center justify-center">
                      <span className="loading loading-spinner loading-sm text-accent" />
                    </div>
                  }
                >
                  <SettingsView />
                </Suspense>
              </ScrollArea>
            ) : selectedGroupKey ? (
              <Suspense
                fallback={
                  <div className="flex h-full items-center justify-center">
                    <span className="loading loading-spinner loading-sm text-accent" />
                  </div>
                }
              >
                <GroupShelfView groupKey={selectedGroupKey} />
              </Suspense>
            ) : selectedGame ? (
              <GameDetail game={selectedGame} />
            ) : (
              <div className="relative flex h-full flex-col items-center justify-center p-10 text-center">
                <AmbientGlowOrbs />
                <div className="relative z-10 flex flex-col items-center">
                  <AppIcon
                    name="gamepad-2"
                    size={28}
                    className="mb-4 text-accent"
                  />
                  <h2 className="text-xl font-semibold tracking-tight text-foreground">
                    <VerticalCutReveal
                      splitBy="characters"
                      staggerDuration={0.02}
                    >
                      工作台暂无游戏
                    </VerticalCutReveal>
                  </h2>
                  <div className="mt-5 flex items-center justify-center">
                    <Button onClick={() => setAddGameOpen(true)}>
                      <AppIcon name="plus" className="h-3.5 w-3.5" />
                      添加游戏
                    </Button>
                  </div>
                </div>
              </div>
            )}
          </main>
        </div>

        <Suspense fallback={null}>
          {addGameOpen && (
            <AddGameModal
              openModal={addGameOpen}
              onClose={() => setAddGameOpen(false)}
            />
          )}

          {groupManagerOpen && (
            <GroupManagerModal
              openModal={groupManagerOpen}
              initialGroupId={groupManagerInitialId}
              onClose={closeGroupManager}
            />
          )}

          {(bundleExportGame || pendingBundleImportPath) && (
            <GameBundleModal
              exportGame={bundleExportGame}
              importPath={pendingBundleImportPath}
              onClose={() => {
                closeBundleExport();
                closeBundleImport();
              }}
            />
          )}

          {pendingUninstallGame && (
            <CleanupWizardModal
              game={pendingUninstallGame}
              openModal={Boolean(pendingUninstallGame)}
              onClose={() => requestUninstallGame(null)}
            />
          )}
        </Suspense>

        <DeleteGameDialog />
        <PurgeGameArchivesDialog />
        <RenameGameDialog />
        <ExeFinalizeOverlay />

        {/* DaisyUI Toast Stack */}
        <div className="toast toast-end toast-bottom z-50 max-w-sm">
          <AnimatePresence initial={false}>
            {toasts.map((t) => (
              <motion.div
                key={t.id}
                layout
                initial={{ opacity: 0, y: 10, scale: 0.96 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: 6, scale: 0.96 }}
                transition={{ duration: 0.16, ease: "easeOut" }}
                className={`alert alert-soft text-xs shadow-lg ${
                  t.kind === "error"
                    ? "alert-error"
                    : t.kind === "warning"
                      ? "alert-warning"
                      : t.kind === "success"
                        ? "alert-success"
                        : "alert-info"
                }`}
              >
                <span>{t.message}</span>
                <button
                  type="button"
                  onClick={() => dismissToast(t.id)}
                  className="btn btn-ghost btn-xs btn-square"
                >
                  <AppIcon name="x" className="h-3.5 w-3.5" />
                </button>
              </motion.div>
            ))}
          </AnimatePresence>
        </div>
      </div>
    </TooltipProvider>
  );
}

export default function App() {
  return <AppShell />;
}
