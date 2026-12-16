export async function copyToClipboard(text: string): Promise<void> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return;
    }
  } catch {
    // Fallback to execCommand in restricted WebView contexts
  }
  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.opacity = "0";
  document.body.appendChild(textarea);
  textarea.select();
  document.execCommand("copy");
  document.body.removeChild(textarea);
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(
    Math.floor(Math.log(bytes) / Math.log(1024)),
    units.length - 1,
  );
  const val = bytes / Math.pow(1024, idx);
  return `${val >= 100 || idx === 0 ? Math.round(val) : val.toFixed(1)} ${units[idx]}`;
}

export function formatTimestamp(unixSeconds: number): string {
  if (!unixSeconds) return "—";
  const d = new Date(unixSeconds * 1000);
  return new Intl.DateTimeFormat("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(d);
}

const PINYIN_INITIAL_BOUNDS: [string, string][] = [
  ["a", "啊"],
  ["b", "芭"],
  ["c", "擦"],
  ["d", "搭"],
  ["e", "蛾"],
  ["f", "发"],
  ["g", "噶"],
  ["h", "哈"],
  ["j", "击"],
  ["k", "喀"],
  ["l", "垃"],
  ["m", "妈"],
  ["n", "拿"],
  ["o", "哦"],
  ["p", "啪"],
  ["q", "期"],
  ["r", "然"],
  ["s", "撒"],
  ["t", "塌"],
  ["w", "挖"],
  ["x", "昔"],
  ["y", "压"],
  ["z", "匝"],
];
const zhPinyinCollator = new Intl.Collator("zh-Hans-CN", {
  sensitivity: "base",
});

function getInitialKey(raw: string): string {
  const ch = raw.trim().charAt(0);
  if (!ch) return "";
  if (/^[a-z0-9]$/i.test(ch)) return ch.toLowerCase();
  if (zhPinyinCollator.compare(ch, "啊") >= 0) {
    for (let i = PINYIN_INITIAL_BOUNDS.length - 1; i >= 0; i--) {
      if (zhPinyinCollator.compare(ch, PINYIN_INITIAL_BOUNDS[i][1]) >= 0) {
        return PINYIN_INITIAL_BOUNDS[i][0];
      }
    }
  }
  return ch.toLowerCase();
}

export function compareByInitial(a: string, b: string): number {
  const ka = getInitialKey(a);
  const kb = getInitialKey(b);
  if (ka !== kb) {
    return ka.localeCompare(kb, "en");
  }
  return zhPinyinCollator.compare(a, b);
}
