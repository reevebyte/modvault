import * as TabsPrimitive from "@radix-ui/react-tabs";
import { motion } from "motion/react";
import { useState } from "react";
import { cn } from "../../lib/utils";
import { NumberTicker } from "../fancy/text/basic-number-ticker";
import { AppIcon, type AppIconName } from "../motion/MorphToggleIcon";
import { TextRoll } from "./skiper-ui/skiper58";

export interface SegmentedTabItem<T extends string> {
  id: T;
  label: string;
  icon?: AppIconName;
  count?: number;
}

interface SegmentedTabsProps<T extends string> {
  items: SegmentedTabItem<T>[];
  value: T;
  onValueChange: (value: T) => void;
  layoutId: string;
  frosted?: boolean;
  className?: string;
}

export function SegmentedTabs<T extends string>({
  items,
  value,
  onValueChange,
  layoutId,
  frosted = false,
  className,
}: SegmentedTabsProps<T>) {
  const [hovered, setHovered] = useState<T | null>(null);

  return (
    <TabsPrimitive.Root
      value={value}
      onValueChange={(v) => onValueChange(v as T)}
      className={className}
    >
      <TabsPrimitive.List
        className={cn(
          "inline-flex h-auto w-fit items-center gap-1 rounded-xl border border-border/75 p-1",
          frosted
            ? "bg-muted/85 shadow-2xs"
            : "bg-muted/65",
        )}
      >
        {items.map((item) => {
          const active = value === item.id;
          return (
            <TabsPrimitive.Trigger
              key={item.id}
              value={item.id}
              onMouseEnter={() => setHovered(item.id)}
              onMouseLeave={() => setHovered(null)}
              className="relative inline-flex cursor-pointer items-center justify-center rounded-lg px-2.5 py-1 text-xs font-medium whitespace-nowrap text-muted-foreground transition-colors outline-none hover:text-foreground data-[state=active]:text-foreground"
            >
              {active && (
                <motion.span
                  layoutId={layoutId}
                  transition={{ type: "spring", stiffness: 460, damping: 34 }}
                  className="absolute inset-0 rounded-lg bg-popover shadow-2xs ring-1 ring-border/80"
                />
              )}
              <span className="relative z-10 flex items-center gap-1.5">
                {item.icon && (
                  <AppIcon
                    name={item.icon}
                    size={13}
                    className={active ? "text-accent" : "text-muted-foreground"}
                  />
                )}
                <TextRoll hovered={hovered === item.id}>{item.label}</TextRoll>
                {typeof item.count === "number" && (
                  <span
                    className={cn(
                      "min-w-[26px] rounded-md px-1.5 py-0.5 text-center text-[10px] tabular-nums transition-colors",
                      active
                        ? "bg-muted text-foreground"
                        : "bg-muted/60 text-muted-foreground",
                    )}
                  >
                    <NumberTicker target={item.count} />
                  </span>
                )}
              </span>
            </TabsPrimitive.Trigger>
          );
        })}
      </TabsPrimitive.List>
    </TabsPrimitive.Root>
  );
}
