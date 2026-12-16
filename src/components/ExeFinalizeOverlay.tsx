import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { formatBytes } from "../lib/format";
import { useAppStore } from "../store/useAppStore";
import { AppIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";

export function ExeFinalizeOverlay() {
  const { bgExeFinalize, setExeFinalizeMinimized } = useAppStore(
    useShallow((s) => ({
      bgExeFinalize: s.bgExeFinalize,
      setExeFinalizeMinimized: s.setExeFinalizeMinimized,
    })),
  );
  const [closeWarningOpen, setCloseWarningOpen] = useState(false);

  useEffect(() => {
    if (!bgExeFinalize) {
      setCloseWarningOpen(false);
    }
  }, [bgExeFinalize]);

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
        listen("close-blocked-by-finalize", () => {
          if (!mounted) return;
          setCloseWarningOpen(true);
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
  }, []);

  if (!bgExeFinalize) return null;

  const progress = bgExeFinalize.progress;
  const stageLabel = progress?.label
    ? `${progress.label}...`
    : "正在自动捕获并入库...";
  const hasCounts = Boolean(progress && progress.total > 0);
  const pct =
    hasCounts && progress
      ? Math.min(100, Math.round((progress.done / progress.total) * 100))
      : 0;

  const handleHideToTray = async () => {
    setCloseWarningOpen(false);
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().hide();
    } catch {
      // Ignore in non-Tauri preview
    }
  };

  const handleForceExit = async () => {
    setCloseWarningOpen(false);
    try {
      const { exit } = await import("@tauri-apps/plugin-process");
      await exit(0);
    } catch {
      // Ignore in non-Tauri preview
    }
  };

  return (
    <>
      {!bgExeFinalize.minimized ? (
        <Dialog open onOpenChange={() => {}}>
          <DialogContent
            hideCloseButton
            className="max-w-lg"
            onOpenAutoFocus={(ev) => ev.preventDefault()}
            onInteractOutside={(ev) => ev.preventDefault()}
            onPointerDownOutside={(ev) => ev.preventDefault()}
            onEscapeKeyDown={(ev) => ev.preventDefault()}
          >
            <DialogHeader>
              <DialogTitle>正在入库安装程序补丁</DialogTitle>
              <div className="truncate font-mono text-xs text-muted-foreground">
                {bgExeFinalize.patchName}
              </div>
            </DialogHeader>

            <div className="space-y-3">
              <div className="space-y-2.5 rounded-xl border border-border/75 bg-secondary/35 px-3.5 py-3 text-xs text-muted-foreground">
                <div className="flex items-center justify-between gap-3">
                  <div className="flex min-w-0 items-center gap-2.5">
                    <span className="loading loading-spinner loading-xs shrink-0 text-foreground" />
                    <span className="truncate">{stageLabel}</span>
                  </div>
                  {hasCounts && progress && (
                    <span className="shrink-0 font-mono text-[11px] tabular-nums text-foreground/80">
                      {progress.done.toLocaleString()} /{" "}
                      {progress.total.toLocaleString()} ({pct}%)
                    </span>
                  )}
                </div>
                {hasCounts && (
                  <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/70">
                    <div
                      className="h-full rounded-full bg-foreground/75 transition-[width] duration-150"
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                )}
              </div>

              {bgExeFinalize.addedFiles + bgExeFinalize.modifiedFiles > 0 && (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 rounded-xl border border-border/75 bg-card/60 px-3.5 py-2.5 text-xs">
                  <span className="text-muted-foreground">
                    新增{" "}
                    <strong className="font-semibold text-foreground tabular-nums">
                      {bgExeFinalize.addedFiles}
                    </strong>
                  </span>
                  <span className="text-muted-foreground">
                    修改{" "}
                    <strong className="font-semibold text-foreground tabular-nums">
                      {bgExeFinalize.modifiedFiles}
                    </strong>
                  </span>
                  <span className="text-muted-foreground">
                    大小{" "}
                    <strong className="font-semibold text-foreground tabular-nums">
                      {formatBytes(bgExeFinalize.totalBytes)}
                    </strong>
                  </span>
                </div>
              )}
            </div>

            <DialogFooter className="mt-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => setExeFinalizeMinimized(true)}
              >
                后台继续
              </Button>
              <Button type="button" size="sm" disabled>
                正在入库...
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      ) : (
        <div className="fixed bottom-4 left-1/2 z-40 w-[min(92vw,440px)] -translate-x-1/2 rounded-xl border border-border bg-card/95 px-4 py-2.5 shadow-lg backdrop-blur-xs">
          <div className="flex items-center justify-between gap-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <span className="loading loading-spinner loading-xs shrink-0 text-accent" />
              <div className="min-w-0 flex-1">
                <div className="truncate text-xs font-medium text-foreground">
                  正在入库「{bgExeFinalize.patchName}」
                </div>
                <div className="truncate text-[11px] text-muted-foreground tabular-nums">
                  {stageLabel}
                  {hasCounts && progress
                    ? `  ${progress.done.toLocaleString()} / ${progress.total.toLocaleString()} (${pct}%)`
                    : ""}
                </div>
              </div>
            </div>
            <Button
              type="button"
              variant="ghost"
              size="xs"
              className="shrink-0"
              onClick={() => setExeFinalizeMinimized(false)}
            >
              展开
            </Button>
          </div>
          {hasCounts && (
            <div className="mt-2 h-1 w-full overflow-hidden rounded-full bg-border/70">
              <div
                className="h-full rounded-full bg-foreground/75 transition-[width] duration-150"
                style={{ width: `${pct}%` }}
              />
            </div>
          )}
        </div>
      )}

      <Dialog open={closeWarningOpen} onOpenChange={setCloseWarningOpen}>
        <DialogContent
          className="max-w-md"
          onOpenAutoFocus={(ev) => ev.preventDefault()}
        >
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <AppIcon
                name="alert-triangle"
                size={16}
                className="shrink-0 text-warning"
              />
              <span>补丁正在入库中</span>
            </DialogTitle>
          </DialogHeader>

          <p className="text-xs leading-relaxed text-muted-foreground">
            正在将「{bgExeFinalize.patchName}
            」写入仓库并备份原版文件，直接退出会导致本次捕获失败且游戏目录保持已修改状态。
          </p>

          <DialogFooter className="mt-4 flex-wrap justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="text-destructive hover:bg-destructive/10 hover:text-destructive"
              onClick={() => void handleForceExit()}
            >
              强制退出
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void handleHideToTray()}
            >
              转入托盘继续
            </Button>
            <Button
              type="button"
              size="sm"
              onClick={() => setCloseWarningOpen(false)}
            >
              继续等待
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
