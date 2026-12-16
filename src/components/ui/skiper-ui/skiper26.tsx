import { motion } from "motion/react";
import { useCallback, type MouseEvent } from "react";
import { cn } from "@/lib/utils";
import { isThemeDark, useAppStore } from "@/store/useAppStore";

export type AnimationVariant =
  | "circle"
  | "rectangle"
  | "polygon"
  | "circle-blur";

export type AnimationStart =
  | "top-left"
  | "top-right"
  | "bottom-left"
  | "bottom-right"
  | "center"
  | "top-center"
  | "bottom-center"
  | "bottom-up"
  | "top-down"
  | "left-right"
  | "right-left";

interface Animation {
  name: string;
  css: string;
}

const getPositionCoords = (position: AnimationStart) => {
  switch (position) {
    case "top-left":
      return { cx: "0", cy: "0" };
    case "top-right":
      return { cx: "40", cy: "0" };
    case "bottom-left":
      return { cx: "0", cy: "40" };
    case "bottom-right":
      return { cx: "40", cy: "40" };
    case "top-center":
      return { cx: "20", cy: "0" };
    case "bottom-center":
      return { cx: "20", cy: "40" };
    default:
      return { cx: "20", cy: "20" };
  }
};

const generateSVG = (variant: AnimationVariant, start: AnimationStart) => {
  if (variant === "circle-blur") {
    const { cx, cy } =
      start === "center" ? { cx: "20", cy: "20" } : getPositionCoords(start);
    return `data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><defs><filter id="blur"><feGaussianBlur stdDeviation="2"/></filter></defs><circle cx="${cx}" cy="${cy}" r="18" fill="white" filter="url(%23blur)"/></svg>`;
  }
  return "";
};

const getTransformOrigin = (start: AnimationStart) => {
  switch (start) {
    case "top-left":
      return "top left";
    case "top-right":
      return "top right";
    case "bottom-left":
      return "bottom left";
    case "bottom-right":
      return "bottom right";
    case "top-center":
      return "top center";
    case "bottom-center":
      return "bottom center";
    default:
      return "center";
  }
};

export const createAnimation = (
  variant: AnimationVariant,
  start: AnimationStart = "top-left",
  blur = false,
): Animation => {
  const svg = generateSVG(variant, start);
  const transformOrigin = getTransformOrigin(start);

  if (variant === "circle-blur") {
    return {
      name: `${variant}-${start}`,
      css: `
      ::view-transition-group(root) {
        animation-timing-function: cubic-bezier(0.22, 1, 0.36, 1);
      }
      ::view-transition-new(root) {
        mask: url('${svg}') ${start === "center" ? "center" : start.replace("-", " ")} / 0 no-repeat;
        mask-origin: content-box;
        animation: skiper-scale 620ms cubic-bezier(0.22, 1, 0.36, 1) forwards;
        transform-origin: ${transformOrigin};
      }
      ::view-transition-old(root) {
        animation: skiper-scale 620ms cubic-bezier(0.22, 1, 0.36, 1) forwards;
        transform-origin: ${transformOrigin};
        z-index: -1;
      }
      @keyframes skiper-scale {
        to {
          mask-size: 320vmax;
        }
      }
      `,
    };
  }

  return {
    name: `${variant}-${start}${blur ? "-blur" : ""}`,
    css: `
      ::view-transition-old(root),
      ::view-transition-new(root) {
        animation: none;
        mix-blend-mode: normal;
      }
      ::view-transition-new(root) {
        animation: skiper-circle-clip 540ms cubic-bezier(0.22, 1, 0.36, 1) both;
      }
      @keyframes skiper-circle-clip {
        from {
          clip-path: circle(0px at var(--vt-x, 50%) var(--vt-y, 50%));
          ${blur ? "filter: blur(4px);" : ""}
        }
        to {
          clip-path: circle(150vmax at var(--vt-x, 50%) var(--vt-y, 50%));
          ${blur ? "filter: blur(0px);" : ""}
        }
      }
    `,
  };
};

export function triggerSkiperThemeTransition(
  eventOrPoint:
    | MouseEvent<HTMLElement>
    | { clientX: number; clientY: number }
    | null,
  applyTheme: () => void,
  variant: AnimationVariant = "circle",
  start: AnimationStart = "top-left",
) {
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const doc = document as Document & {
    startViewTransition?: (cb: () => void | Promise<void>) => {
      finished: Promise<void>;
    };
  };

  if (reduced || typeof doc.startViewTransition !== "function") {
    applyTheme();
    return;
  }

  const styleId = "skiper26-theme-transition";
  let styleEl = document.getElementById(styleId) as HTMLStyleElement | null;
  if (!styleEl) {
    styleEl = document.createElement("style");
    styleEl.id = styleId;
    document.head.appendChild(styleEl);
  }
  const anim = createAnimation(variant, start, true);
  styleEl.textContent = anim.css;

  const x = eventOrPoint ? eventOrPoint.clientX : window.innerWidth / 2;
  const y = eventOrPoint ? eventOrPoint.clientY : window.innerHeight / 2;
  document.documentElement.style.setProperty("--vt-x", `${x}px`);
  document.documentElement.style.setProperty("--vt-y", `${y}px`);

  doc.startViewTransition(() => {
    applyTheme();
  });
}

/** Official Skiper26 ThemeToggleButton adapted for ModVault DaisyUI themes */
export const ThemeToggleButton = ({
  className = "",
  variant = "circle",
  start = "top-left",
}: {
  className?: string;
  variant?: AnimationVariant;
  start?: AnimationStart;
}) => {
  const { settings, saveSettings } = useAppStore();
  const isDark = isThemeDark(settings?.theme);

  const toggleTheme = useCallback(
    (e: MouseEvent<HTMLButtonElement>) => {
      if (!settings) return;
      const nextTheme = isDark ? "modvault-light" : "modvault-dark";
      triggerSkiperThemeTransition(
        e,
        () => {
          document.documentElement.setAttribute("data-theme", nextTheme);
          void saveSettings({ ...settings, theme: nextTheme }, true);
        },
        variant,
        start,
      );
    },
    [isDark, saveSettings, settings, start, variant],
  );

  return (
    <button
      type="button"
      className={cn(
        "flex size-7 cursor-pointer items-center justify-center rounded-full border border-base-300 bg-base-100 p-1 shadow-xs transition-transform duration-200 hover:scale-105 active:scale-95",
        className,
      )}
      onClick={toggleTheme}
      title={isDark ? "切换浅色模式" : "切换深色模式"}
      aria-label="Toggle theme"
    >
      <span className="sr-only">Toggle theme</span>
      <svg
        viewBox="0 0 240 240"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        className="size-full"
      >
        <motion.g
          animate={{ rotate: isDark ? -180 : 0 }}
          transition={{ ease: "easeInOut", duration: 0.45 }}
          style={{ transformOrigin: "120px 120px" }}
        >
          <path
            d="M120 67.5C149.25 67.5 172.5 90.75 172.5 120C172.5 149.25 149.25 172.5 120 172.5"
            fill="#ffffff"
          />
          <path
            d="M120 67.5C90.75 67.5 67.5 90.75 67.5 120C67.5 149.25 90.75 172.5 120 172.5"
            fill="#18181b"
          />
        </motion.g>
        <motion.path
          animate={{ rotate: isDark ? 180 : 0 }}
          transition={{ ease: "easeInOut", duration: 0.45 }}
          style={{ transformOrigin: "120px 120px" }}
          d="M120 3.75C55.5 3.75 3.75 55.5 3.75 120C3.75 184.5 55.5 236.25 120 236.25C184.5 236.25 236.25 184.5 236.25 120C236.25 55.5 184.5 3.75 120 3.75ZM120 214.5V172.5C90.75 172.5 67.5 149.25 67.5 120C67.5 90.75 90.75 67.5 120 67.5V25.5C172.5 25.5 214.5 67.5 214.5 120C214.5 172.5 172.5 214.5 120 214.5Z"
          fill="currentColor"
        />
      </svg>
    </button>
  );
};
