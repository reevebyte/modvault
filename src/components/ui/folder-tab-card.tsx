import type { ReactNode } from "react";
import { cn } from "../../lib/utils";
import { NumberTicker } from "../fancy/text/basic-number-ticker";

interface FolderTabCardProps {
  tabLabel: string;
  tabCount?: number;
  headerRight?: ReactNode;
  subtitle?: string;
  onSubtitleClick?: () => void;
  className?: string;
  children: ReactNode;
}

/**
 * RewampUI Folder Tab Card archival silhouette built with pure layout primitives.
 */
export function FolderTabCard({
  tabLabel,
  tabCount,
  headerRight,
  subtitle,
  onSubtitleClick,
  className,
  children,
}: FolderTabCardProps) {
  return (
    <div className={cn("space-y-0", className)}>
      <div className="flex items-end justify-between gap-3 px-1">
        <div className="relative z-10 -mb-px inline-flex shrink-0 items-center gap-2 rounded-t-xl border border-b-0 border-border bg-card px-3.5 py-1.5 text-xs font-semibold text-foreground">
          <span>{tabLabel}</span>
          {typeof tabCount === "number" && (
            <NumberTicker
              target={tabCount}
              className="rounded bg-muted px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground"
            />
          )}
        </div>

        {(subtitle || headerRight) && (
          <div className="flex min-w-0 flex-1 items-center justify-end gap-3 pb-1.5">
            {subtitle &&
              (onSubtitleClick ? (
                <button
                  type="button"
                  onClick={onSubtitleClick}
                  className="min-w-0 cursor-pointer truncate text-left font-mono text-[11px] text-muted-foreground transition-colors hover:text-foreground"
                >
                  {subtitle}
                </button>
              ) : (
                <span className="min-w-0 truncate font-mono text-[11px] text-muted-foreground">
                  {subtitle}
                </span>
              ))}
            {headerRight}
          </div>
        )}
      </div>

      <div className="relative overflow-hidden rounded-xl rounded-tl-none border border-border bg-card shadow-2xs">
        {children}
      </div>
    </div>
  );
}
