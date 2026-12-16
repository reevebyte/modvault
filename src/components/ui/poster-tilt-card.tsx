import {
  motion,
  useMotionTemplate,
  useMotionValue,
  useSpring,
} from "motion/react";
import type { MouseEvent, ReactNode } from "react";
import { cn } from "../../lib/utils";

interface PosterTiltCardProps {
  children: ReactNode;
  className?: string;
  containerClassName?: string;
}

/**
 * Physics-driven 3D tilt poster card with cursor specular sheen and inner glass rim.
 */
export function PosterTiltCard({
  children,
  className,
  containerClassName,
}: PosterTiltCardProps) {
  const rawRotateX = useMotionValue(0);
  const rawRotateY = useMotionValue(0);
  const rawGlareX = useMotionValue(50);
  const rawGlareY = useMotionValue(25);
  const rawGlareOpacity = useMotionValue(0);

  const springConfig = { stiffness: 280, damping: 24, mass: 0.6 };
  const rotateX = useSpring(rawRotateX, springConfig);
  const rotateY = useSpring(rawRotateY, springConfig);
  const glareOpacity = useSpring(rawGlareOpacity, {
    stiffness: 240,
    damping: 26,
  });

  const glareBg = useMotionTemplate`radial-gradient(130px circle at ${rawGlareX}% ${rawGlareY}%, rgba(255,255,255,0.44), transparent 72%)`;

  const handleMouseMove = (e: MouseEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const px = (e.clientX - rect.left) / rect.width;
    const py = (e.clientY - rect.top) / rect.height;

    rawRotateY.set((px - 0.5) * 16);
    rawRotateX.set((0.5 - py) * 16);
    rawGlareX.set(px * 100);
    rawGlareY.set(py * 100);
    rawGlareOpacity.set(1);
  };

  const handleMouseLeave = () => {
    rawRotateX.set(0);
    rawRotateY.set(0);
    rawGlareOpacity.set(0);
  };

  return (
    <div style={{ perspective: 720 }} className={cn("shrink-0", containerClassName)}>
      <motion.div
        onMouseMove={handleMouseMove}
        onMouseLeave={handleMouseLeave}
        style={{
          rotateX,
          rotateY,
          transformStyle: "preserve-3d",
        }}
        whileHover={{ scale: 1.03 }}
        transition={{ type: "spring", stiffness: 320, damping: 24 }}
        className={cn(
          "relative h-[124px] w-[86px] overflow-hidden rounded-xl border border-border/80 bg-card shadow-md ring-1 ring-white/25 transition-shadow hover:shadow-lg dark:ring-white/15",
          className,
        )}
      >
        {children}

        <motion.div
          aria-hidden
          style={{ background: glareBg, opacity: glareOpacity }}
          className="pointer-events-none absolute inset-0 mix-blend-overlay"
        />
      </motion.div>
    </div>
  );
}
