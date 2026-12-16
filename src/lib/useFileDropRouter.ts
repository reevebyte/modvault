import { useEffect, useRef } from "react";

export interface FileDropHandlerOptions {
  id: string;
  priority: number;
  enabled: boolean;
  onDragState?: (dragging: boolean) => void;
  onDrop: (paths: string[]) => void;
}

const registeredTargets = new Map<string, FileDropHandlerOptions>();
let currentHoveredId: string | null = null;

function pickTopTarget(): FileDropHandlerOptions | null {
  let best: FileDropHandlerOptions | null = null;
  for (const target of registeredTargets.values()) {
    if (!target.enabled) continue;
    if (!best || target.priority > best.priority) {
      best = target;
    }
  }
  return best;
}

function clearAllHover() {
  if (currentHoveredId) {
    const prev = registeredTargets.get(currentHoveredId);
    prev?.onDragState?.(false);
    currentHoveredId = null;
  }
}

export function useInitFileDropRouter(onBundleDrop: (path: string) => void) {
  const bundleDropRef = useRef(onBundleDrop);
  bundleDropRef.current = onBundleDrop;

  useEffect(() => {
    if (
      typeof window === "undefined" ||
      !("__TAURI_INTERNALS__" in window)
    ) {
      return;
    }
    let mounted = true;
    let unlisten: (() => void) | undefined;

    void import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) =>
        getCurrentWebview().onDragDropEvent((event) => {
          if (!mounted) return;
          const kind = event.payload.type;
          if (kind === "enter" || kind === "over") {
            const top = pickTopTarget();
            if (currentHoveredId && currentHoveredId !== top?.id) {
              registeredTargets.get(currentHoveredId)?.onDragState?.(false);
            }
            if (top) {
              currentHoveredId = top.id;
              top.onDragState?.(true);
            } else {
              currentHoveredId = null;
            }
            return;
          }
          if (kind === "leave") {
            clearAllHover();
            return;
          }
          if (kind === "drop") {
            clearAllHover();
            const paths = event.payload.paths ?? [];
            if (paths.length === 0) return;
            if (paths[0].toLowerCase().endsWith(".mvpack")) {
              bundleDropRef.current(paths[0]);
              return;
            }
            const top = pickTopTarget();
            top?.onDrop(paths);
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
      clearAllHover();
      unlisten?.();
    };
  }, []);
}

export function useFileDropHandler(options: FileDropHandlerOptions) {
  const latestRef = useRef(options);
  latestRef.current = options;

  useEffect(() => {
    const proxy: FileDropHandlerOptions = {
      id: options.id,
      get priority() {
        return latestRef.current.priority;
      },
      get enabled() {
        return latestRef.current.enabled;
      },
      onDragState: (dragging) => latestRef.current.onDragState?.(dragging),
      onDrop: (paths) => latestRef.current.onDrop(paths),
    };
    registeredTargets.set(options.id, proxy);
    if (!options.enabled && currentHoveredId === options.id) {
      clearAllHover();
    }
    return () => {
      if (currentHoveredId === options.id) {
        clearAllHover();
      }
      registeredTargets.delete(options.id);
    };
  }, [options.id, options.enabled, options.priority]);
}
