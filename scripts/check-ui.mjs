import fs from "node:fs";
import path from "node:path";
import process from "node:process";

const ROOT = process.cwd();
const SRC_DIR = path.join(ROOT, "src");
const STRICT = process.argv.includes("--strict");

const OFFICIAL_REGISTRY_SVG_ALLOWLIST = new Set([
  "src/components/ui/skiper-ui/skiper26.tsx",
]);

const SHADCN_LUCIDE_ALLOWLIST = new Set();

const MORPH_ICON_ENTRY = "src/components/motion/MorphToggleIcon.tsx";

const UNAPPROVED_ICON_LIB_RE =
  /^(?:react-icons(?:\/.*)?|@heroicons\/.+|@tabler\/icons.*|feather-icons|@fortawesome\/.+|phosphor-react|@phosphor-icons\/.+|@radix-ui\/react-icons|@iconify\/.+)$/;

const CLICHE_NAMES = new Set([
  "Sparkles",
  "WandSparkles",
  "Wand2",
  "Bot",
  "BrainCircuit",
]);

const LEGACY_CLICHE_FILES = {};

const LEGACY_LUCIDE_CEILINGS = {};

const LEGACY_ICON_BOX_CEILINGS = {};

function walkTsFiles(dir) {
  const results = [];
  if (!fs.existsSync(dir)) return results;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkTsFiles(full));
    } else if (/\.(?:ts|tsx)$/i.test(entry.name)) {
      results.push(full);
    }
  }
  return results.sort();
}

function toRelPath(absPath) {
  return path.relative(ROOT, absPath).replace(/\\/g, "/");
}

function lineNumberAt(text, index) {
  let line = 1;
  for (let i = 0; i < index; i += 1) {
    if (text.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

function extractImports(text) {
  const imports = [];
  const importRe =
    /(?:^|\n)[ \t]*import\s+(?:type\s+)?([\s\S]*?)\s+from\s+["']([^"']+)["']\s*;?/g;
  let m;
  while ((m = importRe.exec(text)) !== null) {
    const clause = m[1];
    const source = m[2];
    const line = lineNumberAt(text, m.index + (m[0].startsWith("\n") ? 1 : 0));
    const namedMatch = clause.match(/\{([\s\S]*?)\}/);
    const named = namedMatch
      ? namedMatch[1]
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean)
          .map((s) => s.replace(/^type\s+/, "").split(/\s+as\s+/)[0].trim())
      : [];
    imports.push({ clause, source, named, line });
  }
  return imports;
}

function scanDivOpeningTags(text) {
  const tags = [];
  let i = 0;
  const len = text.length;

  while (i < len) {
    const idx = text.indexOf("<div", i);
    if (idx === -1) break;
    const nextChar = text[idx + 4];
    if (!nextChar || !/[\s>]/.test(nextChar)) {
      i = idx + 4;
      continue;
    }

    const line = lineNumberAt(text, idx);
    let pos = idx + 4;
    const stack = ["tag"];
    let quote = null;

    while (pos < len) {
      const ch = text[pos];
      const top = stack[stack.length - 1];

      if (quote) {
        if (ch === "\\" && quote !== "`") {
          pos += 2;
          continue;
        }
        if (quote === "`") {
          if (ch === "\\") {
            pos += 2;
            continue;
          }
          if (ch === "$" && text[pos + 1] === "{") {
            stack.push("expr");
            quote = null;
            pos += 2;
            continue;
          }
        }
        if (ch === quote) {
          quote = null;
          if (top === "template") stack.pop();
        }
        pos += 1;
        continue;
      }

      if (ch === "'" || ch === '"') {
        quote = ch;
        pos += 1;
        continue;
      }
      if (ch === "`") {
        quote = "`";
        stack.push("template");
        pos += 1;
        continue;
      }
      if (ch === "{") {
        stack.push("expr");
        pos += 1;
        continue;
      }
      if (ch === "}") {
        if (top === "expr") {
          stack.pop();
          if (stack[stack.length - 1] === "template") {
            quote = "`";
          }
        }
        pos += 1;
        continue;
      }
      if (ch === ">" && stack.length === 1 && top === "tag") {
        pos += 1;
        break;
      }
      pos += 1;
    }

    tags.push({
      tagText: text.slice(idx, pos),
      line,
    });
    i = pos;
  }

  return tags;
}

function isTintedIconBoxTag(tagText) {
  return (
    /\bh-(?:7|8|9|10|11|12)\b/.test(tagText) &&
    /\bw-(?:7|8|9|10|11|12)\b/.test(tagText) &&
    /\brounded-(?:md|lg|xl|2xl)\b/.test(tagText) &&
    /\bbg-(?:accent|emerald|green|teal|primary|sky|blue|violet|purple|indigo)(?:-\d+)?\/\d+/.test(
      tagText,
    )
  );
}

const errors = [];
const legacyNotes = [];

function addError(rule, file, line, message) {
  errors.push({ rule, file, line, message });
}

for (const absFile of walkTsFiles(SRC_DIR)) {
  const rel = toRelPath(absFile);
  const text = fs.readFileSync(absFile, "utf8");
  const imports = extractImports(text);

  // 1. no-inline-svg
  if (!OFFICIAL_REGISTRY_SVG_ALLOWLIST.has(rel)) {
    const svgRe = /<svg\b|data:image\/svg\+xml/gi;
    let m;
    while ((m = svgRe.exec(text)) !== null) {
      addError(
        "no-inline-svg",
        rel,
        lineNumberAt(text, m.index),
        "禁止手写 <svg> 或 SVG data URI，请改用 Morphicons 或白名单组件库。",
      );
    }
  }

  // 2. no-unapproved-icon-libs
  for (const imp of imports) {
    if (UNAPPROVED_ICON_LIB_RE.test(imp.source)) {
      addError(
        "no-unapproved-icon-libs",
        rel,
        imp.line,
        `禁止引入未在白名单内的图标库 "${imp.source}"。`,
      );
    }
    if (imp.source === "lucide" && rel !== MORPH_ICON_ENTRY) {
      addError(
        "no-unapproved-icon-libs",
        rel,
        imp.line,
        `原始 "lucide" 图标数据仅允许在 ${MORPH_ICON_ENTRY} 内引入。`,
      );
    }
  }

  // 3. no-ai-cliche-icons
  const clicheMatches = [];
  for (const imp of imports) {
    if (
      imp.source === "lucide-react" ||
      imp.source === "lucide" ||
      UNAPPROVED_ICON_LIB_RE.test(imp.source)
    ) {
      for (const name of imp.named) {
        if (CLICHE_NAMES.has(name)) {
          clicheMatches.push({
            line: imp.line,
            detail: `禁止导入 AI 刻板装饰图标 "${name}"`,
          });
        }
      }
    }
  }
  const jsxClicheRe = /<(Sparkles|WandSparkles|Wand2|Bot|BrainCircuit)\b/g;
  let cm;
  while ((cm = jsxClicheRe.exec(text)) !== null) {
    clicheMatches.push({
      line: lineNumberAt(text, cm.index),
      detail: `禁止使用 AI 刻板装饰图标 <${cm[1]}>`,
    });
  }

  if (clicheMatches.length > 0) {
    const baseline = LEGACY_CLICHE_FILES[rel] ?? 0;
    if (STRICT || baseline === 0 || clicheMatches.length > baseline) {
      const startIdx = !STRICT && baseline > 0 ? baseline : 0;
      for (const item of clicheMatches.slice(startIdx)) {
        addError("no-ai-cliche-icons", rel, item.line, item.detail);
      }
    } else {
      legacyNotes.push(
        `no-ai-cliche-icons: ${rel} (${clicheMatches.length}/${baseline} 存量)`,
      );
    }
  }

  // 4. no-direct-lucide-react
  if (!SHADCN_LUCIDE_ALLOWLIST.has(rel)) {
    const lucideImports = imports.filter((imp) => imp.source === "lucide-react");
    if (lucideImports.length > 0) {
      const symbolCount = lucideImports.reduce(
        (sum, imp) => sum + (imp.named.length > 0 ? imp.named.length : 1),
        0,
      );
      const ceiling = LEGACY_LUCIDE_CEILINGS[rel] ?? 0;
      const firstLine = lucideImports[0].line;
      if (STRICT || ceiling === 0) {
        addError(
          "no-direct-lucide-react",
          rel,
          firstLine,
          `禁止直接导入 "lucide-react"（共 ${symbolCount} 个图标），请统一改用 ${MORPH_ICON_ENTRY}。`,
        );
      } else if (symbolCount > ceiling) {
        addError(
          "no-direct-lucide-react",
          rel,
          firstLine,
          `存量文件 "lucide-react" 导入数量超出基线（当前 ${symbolCount} > 允许上限 ${ceiling}），请改用 ${MORPH_ICON_ENTRY}。`,
        );
      } else {
        legacyNotes.push(
          `no-direct-lucide-react: ${rel} (${symbolCount}/${ceiling} 个图标)`,
        );
      }
    }
  }

  // 5. no-tinted-icon-box
  const iconBoxHits = scanDivOpeningTags(text).filter((t) =>
    isTintedIconBoxTag(t.tagText),
  );
  if (iconBoxHits.length > 0) {
    const ceiling = LEGACY_ICON_BOX_CEILINGS[rel] ?? 0;
    if (STRICT || ceiling === 0 || iconBoxHits.length > ceiling) {
      const startIdx = !STRICT && ceiling > 0 ? ceiling : 0;
      for (const hit of iconBoxHits.slice(startIdx)) {
        addError(
          "no-tinted-icon-box",
          rel,
          hit.line,
          "禁止给图标套浅色半透明圆角方框底色（AI 味徽章盒），请直接展示干净图标，禁止使用徽章底框或状态圆点。",
        );
      }
    } else {
      legacyNotes.push(
        `no-tinted-icon-box: ${rel} (${iconBoxHits.length}/${ceiling} 处存量)`,
      );
    }
  }

  // 6. no-status-dot
  const statusDotRe =
    /\bstatus-(?:xs|sm|md|lg|xl|success|info|warning|error|accent|neutral|primary)\b/g;
  let sd;
  while ((sd = statusDotRe.exec(text)) !== null) {
    addError(
      "no-status-dot",
      rel,
      lineNumberAt(text, sd.index),
      `禁止使用装饰性状态小圆点 "${sd[0]}"，请直接用干净图标或留白排版表达状态。`,
    );
  }

  // 7. no-middle-dot-separator (UI components only)
  if (rel.startsWith("src/components/") || rel === "src/App.tsx") {
    const midDotRe = / · /g;
    let md;
    while ((md = midDotRe.exec(text)) !== null) {
      addError(
        "no-middle-dot-separator",
        rel,
        lineNumberAt(text, md.index),
        '禁止使用中文间隔号 " · " 拼接元数据，请改用 gap-x-4 留白与弱标签/强数值排版。',
      );
    }
  }
}

if (!STRICT && legacyNotes.length > 0) {
  console.log(
    `[LEGACY] 当前共有 ${legacyNotes.length} 项存量待清理（运行 "npm run check:ui:strict" 可严格拦截全部存量）：`,
  );
  for (const note of legacyNotes) {
    console.log(`  - ${note}`);
  }
}

if (errors.length > 0) {
  for (const err of errors) {
    console.error(`[ERROR] ${err.rule} ${err.file}:${err.line} — ${err.message}`);
  }
  console.error(`\n[FAIL] UI & icon check failed (${errors.length} error(s)).`);
  process.exit(1);
}

console.log("[OK] UI & icon check passed (0 errors).");
