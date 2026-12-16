import { memo } from "react";
import { setRegionLoader } from "morphicons/dom";
import { MorphIcon, type SpringPreset } from "morphicons/react";
import { MAGE_ICONS, type MageIconKey } from "./mageIcons";

setRegionLoader(() => import("morphicons/region"));

export type MorphKind =
  | { type: "shield"; state: "idle" | "active" | "conflict" }
  | { type: "mod"; enabled: boolean }
  | { type: "patch"; enabled: boolean }
  | { type: "theme"; dark: boolean }
  | { type: "sidebar"; collapsed: boolean }
  | { type: "archive"; done: boolean }
  | { type: "scan"; done: boolean }
  | { type: "verify"; state: "idle" | "ok" | "warn" }
  | { type: "restore"; done: boolean }
  | { type: "search"; hasQuery: boolean }
  | { type: "trash"; confirming: boolean }
  | { type: "chevron"; expanded: boolean }
  | { type: "expandToggle"; expanded: boolean }
  | { type: "save"; done: boolean }
  | { type: "playStop"; running: boolean }
  | { type: "windowMaximize"; maximized: boolean };

interface MorphToggleIconProps {
  kind: MorphKind;
  size?: number;
  strokeWidth?: number;
  spring?: SpringPreset;
  className?: string;
}

function resolveKey(kind: MorphKind): MageIconKey {
  switch (kind.type) {
    case "shield":
      if (kind.state === "active") return "shield-check";
      if (kind.state === "conflict") return "shield-alert";
      return "shield";
    case "mod":
      return kind.enabled ? "package-check" : "blocks";
    case "patch":
      return kind.enabled ? "file-check-2" : "wrench";
    case "theme":
      return kind.dark ? "moon" : "sun";
    case "sidebar":
      return kind.collapsed ? "panel-left-open" : "panel-left-close";
    case "archive":
      return kind.done ? "check-circle-2" : "archive";
    case "scan":
      return kind.done ? "check-circle-2" : "refresh-cw";
    case "verify":
      if (kind.state === "ok") return "shield-check";
      if (kind.state === "warn") return "alert-triangle";
      return "scan-search";
    case "restore":
      return kind.done ? "check-circle-2" : "rotate-ccw";
    case "search":
      return kind.hasQuery ? "x" : "search";
    case "trash":
      return kind.confirming ? "check-circle-2" : "trash-2";
    case "chevron":
      return kind.expanded ? "chevron-down" : "chevron-right";
    case "expandToggle":
      return kind.expanded ? "minus-square" : "plus-square";
    case "save":
      return kind.done ? "check-circle-2" : "save";
    case "playStop":
      return kind.running ? "square" : "play";
    case "windowMaximize":
      return kind.maximized ? "win-restore" : "win-maximize";
  }
}

export const MorphToggleIcon = memo(function MorphToggleIcon({
  kind,
  size = 16,
  strokeWidth = 1.85,
  spring = "snappy",
  className,
}: MorphToggleIconProps) {
  return (
    <MorphIcon
      icon={MAGE_ICONS[resolveKey(kind)]}
      size={size}
      strokeWidth={strokeWidth}
      spring={spring}
      reducedMotion="user"
      className={className}
    />
  );
});

export type AppIconName = Exclude<
  MageIconKey,
  | "moon"
  | "panel-left-close"
  | "panel-left-open"
  | "scan-search"
  | "shield"
  | "sun"
  | "win-maximize"
  | "win-restore"
>;

export interface AppIconProps {
  name: AppIconName;
  size?: number;
  strokeWidth?: number;
  className?: string;
}

export const AppIcon = memo(function AppIcon({
  name,
  size = 16,
  strokeWidth = 1.85,
  className,
}: AppIconProps) {
  return (
    <MorphIcon
      icon={MAGE_ICONS[name]}
      size={size}
      strokeWidth={strokeWidth}
      reducedMotion="user"
      className={className}
    />
  );
});
