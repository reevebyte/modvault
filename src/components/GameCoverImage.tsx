import { memo, useMemo } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { cn } from "../lib/utils";
import { AppIcon } from "./motion/MorphToggleIcon";

function resolveCoverSrc(coverPath: string | null | undefined): string | null {
  if (!coverPath) return null;
  if (/^(https?:|data:|blob:)/i.test(coverPath)) return coverPath;
  if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
    return convertFileSrc(coverPath);
  }
  return coverPath;
}

interface GameCoverImageProps {
  coverPath: string | null | undefined;
  alt: string;
  className?: string;
  imgClassName?: string;
  fallbackIconClassName?: string;
  fallbackIconSize?: number;
}

export const GameCoverImage = memo(function GameCoverImage({
  coverPath,
  alt,
  className,
  imgClassName,
  fallbackIconClassName,
  fallbackIconSize = 16,
}: GameCoverImageProps) {
  const src = useMemo(() => resolveCoverSrc(coverPath), [coverPath]);

  return (
    <div
      className={cn(
        "relative flex shrink-0 items-center justify-center overflow-hidden bg-muted",
        className,
      )}
    >
      {src ? (
        <img
          src={src}
          alt={alt}
          loading="lazy"
          decoding="async"
          className={cn("h-full w-full object-cover", imgClassName)}
        />
      ) : (
        <AppIcon
          name="gamepad-2"
          size={fallbackIconSize}
          className={cn("text-muted-foreground/60", fallbackIconClassName)}
        />
      )}
    </div>
  );
});
