import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import process from "node:process";
import { svgToIcon } from "morphicons/adapters";

const require = createRequire(import.meta.url);
const mageSet = require("@iconify-json/mage/icons.json");

/**
 * Semantic app icon key -> verified Mage Icons key in `@iconify-json/mage`.
 * 100% unified `-fill` variants across every control in ModVault.
 */
const ICON_MAP = {
  "alert-triangle": "exclamation-triangle-fill",
  archive: "archive-fill",
  "arrow-left-right": "double-arrow-circle-fill",
  blocks: "box-3d-fill",
  check: "check-circle-fill",
  "check-circle-2": "check-circle-fill",
  "chevron-down": "caret-down-fill",
  "chevron-right": "caret-right-fill",
  copy: "copy-fill",
  ellipsis: "dots-horizontal-circle-fill",
  "external-link": "arrow-up-right-square-fill",
  "file-archive": "package-box-fill",
  "file-check-2": "file-check-fill",
  "file-text": "file-records-fill",
  folder: "folder-fill",
  "folder-cog": "folder-2-fill",
  "folder-input": "folder-plus-fill",
  "folder-open": "folder-open-fill",
  "folder-plus": "folder-plus-fill",
  "folder-up": "inbox-upload-fill",
  "gamepad-2": "gameboy-fill",
  "hard-drive": "server-2-fill",
  history: "clock-fill",
  "image-plus": "image-fill",
  info: "information-circle-fill",
  "log-out": "arrow-right-square-fill",
  "minus-square": "minus-square-fill",
  moon: "moon-fill",
  "package-check": "box-3d-check-fill",
  "package-x": "box-3d-cross-fill",
  "panel-left-close": "layout-left-fill",
  "panel-left-open": "layout-right-fill",
  pencil: "edit-pen-fill",
  pin: "pin-fill",
  play: "play-fill",
  plus: "plus-circle-fill",
  "plus-square": "plus-square-fill",
  "refresh-cw": "reload",
  "rotate-ccw": "arrow-left-circle-fill",
  save: "save-floppy-fill",
  "scan-search": "search-square-fill",
  search: "search-fill",
  settings: "settings-fill",
  "settings-2": "filter-2-fill",
  shield: "security-shield-fill",
  "shield-alert": "shield-cross-fill",
  "shield-check": "shield-check-fill",
  square: "stop-fill",
  sun: "sun-fill",
  terminal: "chevron-right-square-fill",
  "trash-2": "trash-fill",
  "win-close": "multiply",
  "win-maximize": "stop",
  "win-minimize": "minus",
  "win-restore": "copy",
  wrench: "wrench-fill",
  x: "multiply-circle-fill",
};

const STROKE_ALLOWED_KEYS = new Set([
  "win-minimize",
  "win-maximize",
  "win-restore",
  "win-close",
  "refresh-cw",
]);

const defaultWidth = mageSet.width ?? 24;
const defaultHeight = mageSet.height ?? 24;

const converted = {};
for (const [appKey, mageKey] of Object.entries(ICON_MAP)) {
  if (!STROKE_ALLOWED_KEYS.has(appKey) && !mageKey.endsWith("-fill")) {
    throw new Error(`Expected -fill Mage icon for "${appKey}", got "${mageKey}"`);
  }
  const entry = mageSet.icons[mageKey];
  if (!entry) {
    throw new Error(`Missing Mage icon "${mageKey}" for app key "${appKey}"`);
  }
  const w = entry.width ?? defaultWidth;
  const h = entry.height ?? defaultHeight;
  const markup = `<svg viewBox="0 0 ${w} ${h}">${entry.body}</svg>`;
  converted[appKey] = svgToIcon(markup);
}

const outPath = path.resolve(process.cwd(), "src/components/motion/mageIcons.ts");
const banner = `// Auto-generated from @iconify-json/mage via scripts/sync-mage-icons.mjs\nimport type { IconInput } from "morphicons/react";\n\n`;
const body = `export const MAGE_ICONS = ${JSON.stringify(converted, null, 2)} as unknown as Record<MageIconKey, IconInput>;\n\n`;
const typeDef = `export type MageIconKey =\n${Object.keys(ICON_MAP)
  .map((k) => `  | ${JSON.stringify(k)}`)
  .join("\n")};\n`;

fs.writeFileSync(outPath, banner + body + typeDef, "utf8");
console.log(`[OK] Synced ${Object.keys(converted).length} Mage icons to ${path.relative(process.cwd(), outPath)}`);
