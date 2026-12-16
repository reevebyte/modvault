import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api, extractErrorMessage } from "../lib/tauri";
import { useAppStore } from "../store/useAppStore";
import type { Game } from "../types/models";
import { GameCoverImage } from "./GameCoverImage";
import { AppIcon, MorphToggleIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Input } from "./ui/input";
import { ScrollArea } from "./ui/scroll-area";
import {
  SegmentedTabs,
  type SegmentedTabItem,
} from "./ui/segmented-tabs";

interface AddGameModalProps {
  openModal: boolean;
  onClose: () => void;
}

type AddMode = "steam" | "local";

export function AddGameModal({ openModal, onClose }: AddGameModalProps) {
  const {
    games,
    selectedGameId,
    refreshGames,
    refreshGameGroups,
    selectGame,
    scanSteam,
    scanningSteam,
    scanDoneFlash,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      games: s.games,
      selectedGameId: s.selectedGameId,
      refreshGames: s.refreshGames,
      refreshGameGroups: s.refreshGameGroups,
      selectGame: s.selectGame,
      scanSteam: s.scanSteam,
      scanningSteam: s.scanningSteam,
      scanDoneFlash: s.scanDoneFlash,
      pushToast: s.pushToast,
    })),
  );

  const [tab, setTab] = useState<AddMode>("steam");
  const [steamQuery, setSteamQuery] = useState("");
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [batchAdding, setBatchAdding] = useState(false);

  const [name, setName] = useState("");
  const [installDir, setInstallDir] = useState("");
  const [coverPath, setCoverPath] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    if (openModal) {
      void refreshGames();
    }
  }, [openModal, refreshGames]);

  const libraryGames = useMemo(() => {
    const q = steamQuery.trim().toLowerCase();
    return games
      .filter(
        (g) =>
          !g.inWorkspace &&
          (g.dirExists || g.patchCount > 0 || g.snapshotCount > 0) &&
          (!q || g.name.toLowerCase().includes(q)),
      )
      .sort((a, b) =>
        a.name.localeCompare(b.name, "zh-Hans-CN", { sensitivity: "base" }),
      );
  }, [games, steamQuery]);

  const installableLibraryCount = useMemo(
    () => libraryGames.filter((g) => g.dirExists).length,
    [libraryGames],
  );

  const handleAddFromLibrary = async (game: Game) => {
    setTogglingId(game.id);
    try {
      await api.setGameWorkspace(game.id, true);
      await Promise.all([refreshGames(), refreshGameGroups()]);
      if (!selectedGameId) {
        await selectGame(game.id);
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setTogglingId(null);
    }
  };

  const handleAddAllFromLibrary = async () => {
    const targets = libraryGames.filter((g) => g.dirExists);
    if (targets.length === 0 || batchAdding) return;
    setBatchAdding(true);
    try {
      for (const g of targets) {
        await api.setGameWorkspace(g.id, true);
      }
      await Promise.all([refreshGames(), refreshGameGroups()]);
      if (!selectedGameId && targets[0]) {
        await selectGame(targets[0].id);
      }
      pushToast("success", `已将 ${targets.length} 款游戏加入工作台`);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setBatchAdding(false);
    }
  };

  const pickDir = async () => {
    const dir = await open({
      directory: true,
      multiple: false,
      title: "选择游戏安装根目录",
    });
    if (typeof dir === "string") {
      setInstallDir(dir);
      if (!name.trim()) {
        const seg = dir.replace(/[/\\]+$/, "").split(/[/\\]/).pop() ?? "";
        setName(seg);
      }
    }
  };

  const pickCover = async () => {
    const img = await open({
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
    if (typeof img === "string") {
      setCoverPath(img);
    }
  };

  const handleSubmitLocal = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    try {
      const suggestions = await api.suggestCustomSavePaths(installDir);
      const created = await api.addManualGame({
        name,
        installDir,
        customSavePaths: suggestions.map((s) => s.path),
        coverPath,
      });
      await Promise.all([refreshGames(), refreshGameGroups()]);
      await selectGame(created.id);
      pushToast("success", `已添加「${created.name}」`);
      setName("");
      setInstallDir("");
      setCoverPath(null);
      onClose();
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setSubmitting(false);
    }
  };

  const modalTabs: SegmentedTabItem<AddMode>[] = [
    { id: "steam", label: "游戏库", icon: "gamepad-2" },
    { id: "local", label: "本地游戏", icon: "folder-plus" },
  ];

  return (
    <Dialog open={openModal} onOpenChange={(v) => !v && onClose()}>
      <DialogContent
        className="max-w-lg"
        onOpenAutoFocus={(ev) => ev.preventDefault()}
      >
        <DialogHeader>
          <DialogTitle>添加游戏</DialogTitle>
        </DialogHeader>

        <div className="space-y-4">
          <SegmentedTabs
            items={modalTabs}
            value={tab}
            onValueChange={setTab}
            layoutId="add-game-tab-pill"
          />

          {tab === "steam" ? (
            <div className="space-y-3">
              <div className="flex items-center gap-2">
                <div className="relative flex-1">
                  <span className="pointer-events-none absolute top-1/2 left-2.5 flex -translate-y-1/2 items-center text-muted-foreground">
                    <AppIcon name="search" size={14} />
                  </span>
                  <Input
                    value={steamQuery}
                    onChange={(e) => setSteamQuery(e.target.value)}
                    placeholder="筛选游戏..."
                    className="h-9 pl-8"
                  />
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-9 shrink-0"
                  onClick={() => void scanSteam()}
                  disabled={scanningSteam || batchAdding}
                >
                  <MorphToggleIcon
                    kind={{ type: "scan", done: scanDoneFlash }}
                    size={14}
                    className={scanningSteam ? "animate-spin" : ""}
                  />
                  扫描 Steam
                </Button>
                {installableLibraryCount > 1 && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-9 shrink-0"
                    disabled={batchAdding}
                    onClick={() => void handleAddAllFromLibrary()}
                  >
                    {batchAdding ? "加入中..." : "全部加入"}
                  </Button>
                )}
              </div>

              <ScrollArea className="h-64 rounded-xl border border-border/70 bg-muted/20 p-1.5">
                {libraryGames.length === 0 ? (
                  <div className="flex h-56 flex-col items-center justify-center gap-2 text-xs text-muted-foreground">
                    <span>
                      {steamQuery.trim()
                        ? "未找到匹配的游戏"
                        : "所有游戏均已加入工作台"}
                    </span>
                  </div>
                ) : (
                  <div className="space-y-1">
                    {libraryGames.map((game) => (
                      <div
                        key={game.id}
                        className="flex items-center gap-2.5 rounded-lg px-2 py-1.5 transition-colors hover:bg-muted/60"
                      >
                        <GameCoverImage
                          coverPath={game.coverPath}
                          alt={game.name}
                          className="h-7 w-7 rounded-md"
                          fallbackIconSize={14}
                          fallbackIconClassName="text-muted-foreground/70"
                        />
                        <span className="min-w-0 flex-1 truncate text-[13px] font-medium text-foreground">
                          {game.name}
                        </span>
                        {!game.dirExists && (
                          <span className="shrink-0 text-[11px] text-muted-foreground">
                            已卸载
                          </span>
                        )}
                        <Button
                          type="button"
                          size="xs"
                          variant="outline"
                          disabled={togglingId === game.id || batchAdding}
                          onClick={() => void handleAddFromLibrary(game)}
                        >
                          <AppIcon name="plus" size={12} />
                          加入
                        </Button>
                      </div>
                    ))}
                  </div>
                )}
              </ScrollArea>
            </div>
          ) : (
            <form onSubmit={handleSubmitLocal}>
              <div className="flex items-start gap-4">
                <div className="w-[96px] shrink-0">
                  <div
                    role="button"
                    tabIndex={0}
                    aria-label={coverPath ? "更换游戏封面" : "添加游戏封面"}
                    onClick={() => void pickCover()}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        void pickCover();
                      }
                    }}
                    className={`group relative flex aspect-[3/4] w-full cursor-pointer flex-col items-center justify-center overflow-hidden rounded-xl transition-colors select-none ${
                      coverPath
                        ? "border border-border bg-muted"
                        : "border border-dashed border-border/80 bg-muted/30 hover:border-accent/60 hover:bg-accent/5"
                    }`}
                  >
                    {coverPath ? (
                      <>
                        <GameCoverImage
                          coverPath={coverPath}
                          alt="游戏封面"
                          className="size-full"
                        />
                        <div className="absolute inset-0 flex items-center justify-center bg-black/45 text-[11px] font-medium text-white opacity-0 transition-opacity group-hover:opacity-100">
                          更换封面
                        </div>
                        <button
                          type="button"
                          aria-label="清除封面"
                          onClick={(e) => {
                            e.stopPropagation();
                            setCoverPath(null);
                          }}
                          className="absolute top-1.5 right-1.5 flex h-5 w-5 cursor-pointer items-center justify-center rounded-md bg-black/55 text-white transition-colors hover:bg-black/75"
                        >
                          <AppIcon name="x" size={11} />
                        </button>
                      </>
                    ) : (
                      <>
                        <AppIcon
                          name="image-plus"
                          size={18}
                          className="text-muted-foreground/75 transition-colors group-hover:text-accent"
                        />
                        <span className="mt-1.5 text-[11px] text-muted-foreground">
                          添加封面
                        </span>
                      </>
                    )}
                  </div>
                </div>

                <div className="min-w-0 flex-1 space-y-3.5">
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-muted-foreground">
                      游戏目录
                    </label>
                    <div className="flex gap-2">
                      <Input
                        value={installDir}
                        onChange={(e) => setInstallDir(e.target.value)}
                        placeholder="选择或粘贴游戏安装目录"
                        className="h-9"
                        required
                      />
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-9 shrink-0"
                        onClick={() => void pickDir()}
                      >
                        <AppIcon name="folder-open" size={14} />
                        浏览
                      </Button>
                    </div>
                  </div>

                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-muted-foreground">
                      游戏名称
                    </label>
                    <Input
                      value={name}
                      onChange={(e) => setName(e.target.value)}
                      placeholder="输入游戏名称"
                      className="h-9"
                      required
                    />
                  </div>
                </div>
              </div>

              <DialogFooter className="mt-5 border-t border-border/60 pt-4">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={onClose}
                >
                  取消
                </Button>
                <Button type="submit" size="sm" disabled={submitting}>
                  {submitting ? "添加中..." : "确认"}
                </Button>
              </DialogFooter>
            </form>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
