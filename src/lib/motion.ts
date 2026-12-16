export const SIDEBAR_TRANSITION = {
  duration: 0.22,
  ease: [0.22, 1, 0.36, 1] as const,
};

export const SIDEBAR_WIDTH_CLASS =
  "transition-[width] duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)] will-change-[width]";

export const SIDEBAR_LABEL_OPEN =
  "opacity-100 transition-opacity duration-150 delay-[65ms]";

export const SIDEBAR_LABEL_CLOSED =
  "pointer-events-none opacity-0 transition-opacity duration-100";
