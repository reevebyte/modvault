import {
  motion,
  useMotionTemplate,
  useMotionValue,
  type MotionValue,
} from "motion/react";
import { cn } from "../../lib/utils";

interface SpotlightGridProps {
  mouseX?: MotionValue<number>;
  mouseY?: MotionValue<number>;
  active?: boolean;
  className?: string;
}

/**
 * RewampUI-inspired geometric micro-grid with cursor-tracked radial spotlight mask.
 */
export function SpotlightGrid({
  mouseX,
  mouseY,
  active = false,
  className,
}: SpotlightGridProps) {
  const fallbackX = useMotionValue(240);
  const fallbackY = useMotionValue(80);
  const x = mouseX ?? fallbackX;
  const y = mouseY ?? fallbackY;

  const gridBg =
    "linear-gradient(to right, currentColor 1px, transparent 1px), linear-gradient(to bottom, currentColor 1px, transparent 1px)";

  const spotMask = useMotionTemplate`radial-gradient(240px circle at ${x}px ${y}px, black, transparent 78%)`;

  return (
    <div
      aria-hidden
      className={cn(
        "pointer-events-none absolute inset-0 overflow-hidden text-foreground",
        className,
      )}
    >
      {/* Subtle passive grid faded smoothly toward bottom */}
      <div
        className="absolute inset-0 opacity-[0.04] dark:opacity-[0.06]"
        style={{
          backgroundImage: gridBg,
          backgroundSize: "24px 24px",
          maskImage: "linear-gradient(to bottom, black 18%, transparent 96%)",
          WebkitMaskImage:
            "linear-gradient(to bottom, black 18%, transparent 96%)",
        }}
      />

      {/* Cursor-illuminated radial spotlight layer */}
      <motion.div
        className={cn(
          "absolute inset-0 transition-opacity duration-300",
          active ? "opacity-[0.15] dark:opacity-[0.2]" : "opacity-0",
        )}
        style={{
          backgroundImage: gridBg,
          backgroundSize: "24px 24px",
          maskImage: spotMask,
          WebkitMaskImage: spotMask,
        }}
      />
    </div>
  );
}
