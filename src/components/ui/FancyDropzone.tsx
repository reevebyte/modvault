import { open } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import { useFileDropHandler } from "../../lib/useFileDropRouter";
import { AppIcon } from "../motion/MorphToggleIcon";
import { Button } from "./button";
import { SpotlightCard } from "./spotlight-card";

interface FancyDropzoneProps {
  onSelectPath?: (path: string) => void;
  onSelectPaths?: (paths: string[]) => void;
  disabled?: boolean;
}

export function FancyDropzone({
  onSelectPath,
  onSelectPaths,
  disabled,
}: FancyDropzoneProps) {
  const [dragging, setDragging] = useState(false);

  useFileDropHandler({
    id: "fancy-dropzone",
    priority: 10,
    enabled: !disabled,
    onDragState: setDragging,
    onDrop: (paths) => {
      if (paths.length > 0) {
        if (onSelectPaths) {
          onSelectPaths(paths);
        } else {
          onSelectPath?.(paths[0]);
        }
      }
    },
  });

  const handleBrowseFile = async () => {
    if (disabled) return;
    const selected = await open({
      multiple: Boolean(onSelectPaths),
      directory: false,
      title: "选择压缩包或安装程序",
      filters: [
        { name: "压缩包与安装程序", extensions: ["zip", "7z", "rar", "exe"] },
      ],
    });
    if (Array.isArray(selected) && selected.length > 0) {
      if (onSelectPaths) onSelectPaths(selected);
      else onSelectPath?.(selected[0]);
    } else if (typeof selected === "string") {
      if (onSelectPaths) onSelectPaths([selected]);
      else onSelectPath?.(selected);
    }
  };

  const handleBrowseFolder = async () => {
    if (disabled) return;
    const selected = await open({
      multiple: false,
      directory: true,
      title: "选择补丁文件夹",
    });
    if (typeof selected === "string") {
      if (onSelectPaths) onSelectPaths([selected]);
      else onSelectPath?.(selected);
    }
  };

  return (
    <SpotlightCard
      active={dragging}
      className={`border-2 border-dashed px-6 py-10 text-center ${
        dragging
          ? "border-accent bg-accent/8"
          : "border-border bg-secondary/35 hover:border-foreground/25"
      }`}
    >
      <div className="flex flex-col items-center justify-center gap-3">
        <AppIcon
          name="file-archive"
          size={28}
          className={`h-7 w-7 transition-colors ${
            dragging ? "text-accent" : "text-muted-foreground/70"
          }`}
        />
        <div>
          <div className="text-sm font-semibold text-foreground">
            {dragging ? "松开导入" : "拖入压缩包、文件夹或安装程序"}
          </div>
        </div>
        <div className="mt-1 flex items-center gap-2">
          <Button size="sm" onClick={handleBrowseFile} disabled={disabled}>
            <AppIcon name="file-archive" className="h-3.5 w-3.5" />
            选择文件
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={handleBrowseFolder}
            disabled={disabled}
          >
            <AppIcon name="folder-up" className="h-3.5 w-3.5" />
            选择文件夹
          </Button>
        </div>
      </div>
    </SpotlightCard>
  );
}
