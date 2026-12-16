import { motion } from "motion/react";
import React from "react";
import { cn } from "@/lib/utils";

const STAGGER = 0.028;

/** Official Skiper58 TextRoll component adapted for Motion + parent hover control */
export const TextRoll: React.FC<{
  children: string;
  className?: string;
  hoverClassName?: string;
  center?: boolean;
  hovered?: boolean;
}> = ({
  children,
  className,
  hoverClassName = "text-accent",
  center = false,
  hovered,
}) => {
  const chars = Array.from(children);
  const controlled = hovered !== undefined;

  return (
    <motion.span
      initial="initial"
      animate={controlled ? (hovered ? "hovered" : "initial") : undefined}
      whileHover={controlled ? undefined : "hovered"}
      className={cn(
        "relative inline-flex h-[1.35em] items-center overflow-hidden leading-[1.35em] align-middle",
        className,
      )}
    >
      <span className="flex h-full items-center">
        {chars.map((l, i) => {
          const delay = center
            ? STAGGER * Math.abs(i - (chars.length - 1) / 2)
            : STAGGER * i;

          return (
            <motion.span
              variants={{
                initial: { y: 0 },
                hovered: { y: "-100%" },
              }}
              transition={{
                ease: [0.22, 1, 0.36, 1],
                duration: 0.28,
                delay,
              }}
              className="inline-block whitespace-pre"
              key={`a-${i}`}
            >
              {l}
            </motion.span>
          );
        })}
      </span>
      <span
        aria-hidden
        className={cn(
          "pointer-events-none absolute inset-0 flex h-full items-center",
          hoverClassName,
        )}
      >
        {chars.map((l, i) => {
          const delay = center
            ? STAGGER * Math.abs(i - (chars.length - 1) / 2)
            : STAGGER * i;

          return (
            <motion.span
              variants={{
                initial: { y: "100%" },
                hovered: { y: 0 },
              }}
              transition={{
                ease: [0.22, 1, 0.36, 1],
                duration: 0.28,
                delay,
              }}
              className="inline-block whitespace-pre"
              key={`b-${i}`}
            >
              {l}
            </motion.span>
          );
        })}
      </span>
    </motion.span>
  );
};
