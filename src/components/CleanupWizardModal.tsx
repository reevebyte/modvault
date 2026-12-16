import { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { openExternalUrl } from "../lib/openExternal";
import { api, extractErrorMessage } from "../lib/tauri";
import { useAppStore } from "../store/useAppStore";
import type { CleanupReport, Game } from "../types/models";
import { NumberTicker } from "./fancy/text/basic-number-ticker";
import { AppIcon } from "./motion/MorphToggleIcon";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Switch } from "./ui/switch";

interface CleanupWizardModalProps {
  game: Game;
  openModal: boolean;
  onClose: () => void;
}

export function CleanupWizardModal({
  game,
  openModal,
  onClose,
}: CleanupWizardModalProps) {
  const { refreshSelectedGameData, pushToast } = useAppStore(
    useShallow((s) => ({
      refreshSelectedGameData: s.refreshSelectedGameData,
      pushToast: s.pushToast,
    })),
  );

  const [backupSaves, setBackupSaves] = useState(true);
  const [running, setRunning] = useState(false);
  const [report, setReport] = useState<CleanupReport | null>(null);

  const handleRunCleanup = async () => {
    setRunning(true);
    try {
      const res = await api.prepareUninstall(game.id, {
        backupSaves,
        useCustomSave: backupSaves,
      });
      await refreshSelectedGameData();
      setReport(res);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setRunning(false);
    }
  };

  const handleClose = () => {
    setReport(null);
    onClose();
  };

  return (
    <Dialog open={openModal} onOpenChange={(v) => !v && handleClose()}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <AppIcon name="package-x" className="h-4 w-4 text-accent" />
            卸载前清理 — {game.name}
          </DialogTitle>
        </DialogHeader>

        <ul className="steps steps-horizontal mb-5 w-full text-xs">
          <li className={`step ${running || report ? "step-primary" : ""}`}>
            归档存档
          </li>
          <li className={`step ${running || report ? "step-primary" : ""}`}>
            撤回补丁
          </li>
          <li className={`step ${report ? "step-primary" : ""}`}>清理完成</li>
        </ul>

        {!report ? (
          <div className="space-y-4">
            <div className="divide-y divide-border/60 rounded-xl border border-border bg-secondary/35 px-4 text-xs">
              <div className="flex items-center justify-between py-3.5">
                <span className="font-medium text-foreground">
                  清理前归档最终存档
                </span>
                <Switch
                  checked={backupSaves}
                  onCheckedChange={setBackupSaves}
                />
              </div>
              <div className="flex items-center justify-between py-3.5">
                <span className="text-muted-foreground">待撤回启用补丁</span>
                <strong className="tabular-nums font-semibold text-foreground">
                  {game.enabledPatchCount} 个
                </strong>
              </div>
            </div>

            <DialogFooter>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={handleClose}
              >
                取消
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={running}
                onClick={() => void handleRunCleanup()}
              >
                <AppIcon name="package-x" className="h-3.5 w-3.5" />
                {running ? "清理中..." : "开始清理"}
              </Button>
            </DialogFooter>
          </div>
        ) : (
          <div className="space-y-4">
            <div className="alert alert-success alert-soft text-xs">
              <AppIcon name="check-circle-2" className="h-4 w-4 shrink-0" />
              <span className="font-medium">目录已恢复纯净</span>
            </div>

            <div className="stats stats-horizontal w-full border border-border bg-secondary/40 text-center">
              <div className="stat px-3 py-3">
                <div className="stat-title text-xs">归档存档</div>
                <div className="stat-value text-xl">
                  <NumberTicker target={report.createdSnapshots.length} />
                </div>
              </div>
              <div className="stat px-3 py-3">
                <div className="stat-title text-xs">撤回补丁</div>
                <div className="stat-value text-xl">
                  <NumberTicker target={report.disabledPatches} />
                </div>
              </div>
              <div className="stat px-3 py-3">
                <div className="stat-title text-xs">清除文件</div>
                <div className="stat-value text-xl">
                  <NumberTicker target={report.removedFiles} />
                </div>
              </div>
            </div>

            {report.warnings && report.warnings.length > 0 && (
              <div className="alert alert-warning alert-soft text-xs">
                <AppIcon name="alert-triangle" className="h-4 w-4 shrink-0" />
                <span>{report.warnings.join("；")}</span>
              </div>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
              <Button
                variant="outline"
                size="sm"
                onClick={() => void api.openInExplorer(game.installDir, false)}
              >
                <AppIcon name="folder-open" className="h-3.5 w-3.5" />
                打开目录
              </Button>

              <div className="flex items-center gap-2">
                {report.steamUninstallUrl && (
                  <Button
                    variant="destructive"
                    size="sm"
                    onClick={() => void openExternalUrl(report.steamUninstallUrl!)}
                  >
                    <AppIcon name="external-link" className="h-3.5 w-3.5" />
                    在 Steam 卸载
                  </Button>
                )}
                <Button variant="ghost" size="sm" onClick={handleClose}>
                  完成
                </Button>
              </div>
            </div>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
