import { motion, useMotionTemplate, useMotionValue } from "motion/react";
import type { MouseEvent, ReactNode } from "react";
import { cn } from "../../lib/utils";

interface SpotlightCardProps {
  children: ReactNode;
  active?: boolean;
  className?: string;
}

/**
 * Skiper UI / RewampUI-inspired cursor spotlight card with subtle active accent rail.
 */
export function SpotlightCard({
  children,
  active = false,
  className,
}: SpotlightCardProps) {
  const mouseX = useMotionValue(0);
  const mouseY = useMotionValue(0);

  const spotBg = useMotionTemplate`radial-gradient(280px circle at ${mouseX}px ${mouseY}px, color-mix(in oklab, var(--color-accent) 10%, transparent), transparent 72%)`;

  const handleMouseMove = (e: MouseEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    mouseX.set(e.clientX - rect.left);
    mouseY.set(e.clientY - rect.top);
  };

  return (
    <div
      onMouseMove={handleMouseMove}
      className={cn(
        "group/spot relative rounded-xl border bg-card transition-colors duration-200",
        active ? "border-accent/40" : "border-border",
        className,
      )}
    >
      <motion.span
        aria-hidden
        initial={false}
        animate={{
          scaleY: active ? 1 : 0,
          opacity: active ? 1 : 0,
        }}
        transition={{ type: "spring", stiffness: 480, damping: 32 }}
        style={{ originY: 0.5 }}
        className="pointer-events-none absolute top-3 bottom-3 left-0 z-10 w-[3px] rounded-r-full bg-accent"
      />

      <motion.div
        aria-hidden
        style={{ background: spotBg }}
        className="pointer-events-none absolute inset-0 rounded-[inherit] opacity-0 transition-opacity duration-300 group-hover/spot:opacity-100"
      />

      <div className="relative z-10">{children}</div>
    </div>
  );
}
