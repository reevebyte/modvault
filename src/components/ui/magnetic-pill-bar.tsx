import { motion, useMotionValue, useSpring } from "motion/react";
import {
  createContext,
  useContext,
  useId,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";
import { cn } from "../../lib/utils";
import { Tooltip, TooltipContent, TooltipTrigger } from "./tooltip";

interface MagneticPillContextValue {
  hoveredId: string | null;
  setHoveredId: (id: string | null) => void;
}

const MagneticPillContext = createContext<MagneticPillContextValue>({
  hoveredId: null,
  setHoveredId: () => {},
});

interface MagneticPillBarProps {
  children: ReactNode;
  className?: string;
}

export function MagneticPillBar({ children, className }: MagneticPillBarProps) {
  const [hoveredId, setHoveredId] = useState<string | null>(null);

  return (
    <MagneticPillContext.Provider value={{ hoveredId, setHoveredId }}>
      <div
        onMouseLeave={() => setHoveredId(null)}
        className={cn(
          "inline-flex items-center gap-0.5 rounded-full border border-border/70 bg-secondary/60 p-0.5",
          className,
        )}
      >
        {children}
      </div>
    </MagneticPillContext.Provider>
  );
}

interface MagneticPillItemProps {
  children: ReactNode;
  tooltip?: string;
  active?: boolean;
  disabled?: boolean;
  ariaLabel: string;
  className?: string;
  onClick?: (e: MouseEvent<HTMLButtonElement>) => void;
}

export function MagneticPillItem({
  children,
  tooltip,
  active = false,
  disabled = false,
  ariaLabel,
  className,
  onClick,
}: MagneticPillItemProps) {
  const id = useId();
  const { hoveredId, setHoveredId } = useContext(MagneticPillContext);
  const isHovered = hoveredId === id;

  const rawX = useMotionValue(0);
  const rawY = useMotionValue(0);
  const springConfig = { stiffness: 360, damping: 20, mass: 0.4 };
  const x = useSpring(rawX, springConfig);
  const y = useSpring(rawY, springConfig);

  const handleMouseEnter = () => {
    if (!disabled) setHoveredId(id);
  };

  const handleMouseMove = (e: MouseEvent<HTMLButtonElement>) => {
    if (disabled) return;
    const rect = e.currentTarget.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const dx = ((e.clientX - rect.left) / rect.width - 0.5) * 5;
    const dy = ((e.clientY - rect.top) / rect.height - 0.5) * 5;
    rawX.set(dx);
    rawY.set(dy);
  };

  const handleMouseLeave = () => {
    rawX.set(0);
    rawY.set(0);
    if (hoveredId === id) setHoveredId(null);
  };

  const button = (
    <button
      type="button"
      disabled={disabled}
      aria-label={ariaLabel}
      onClick={onClick}
      onMouseEnter={handleMouseEnter}
      onMouseMove={handleMouseMove}
      onMouseLeave={handleMouseLeave}
      className={cn(
        "relative flex h-7 w-7 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition-colors outline-none disabled:pointer-events-none disabled:opacity-45",
        isHovered ? "text-foreground" : "",
        active ? "bg-accent/12 text-accent" : "",
        className,
      )}
    >
      {isHovered && (
        <motion.span
          layoutId="titlebar-magnetic-pill"
          transition={{ type: "spring", stiffness: 520, damping: 32, mass: 0.6 }}
          className="pointer-events-none absolute inset-0 rounded-full bg-card shadow-xs ring-1 ring-border/70"
        />
      )}
      <motion.span
        style={{ x, y }}
        className="relative z-10 flex items-center justify-center"
      >
        {children}
      </motion.span>
    </button>
  );

  if (!tooltip) return button;

  return (
    <Tooltip>
      <TooltipTrigger asChild>{button}</TooltipTrigger>
      <TooltipContent side="bottom">{tooltip}</TooltipContent>
    </Tooltip>
  );
}
