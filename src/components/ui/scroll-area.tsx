import * as React from "react";
import * as ScrollAreaPrimitive from "@radix-ui/react-scroll-area";
import { cn } from "../../lib/utils";

type ScrollAreaProps = React.ComponentProps<typeof ScrollAreaPrimitive.Root> & {
  viewportClassName?: string;
};

export function ScrollArea({
  className,
  viewportClassName,
  children,
  type = "scroll",
  scrollHideDelay = 550,
  ...props
}: ScrollAreaProps) {
  return (
    <ScrollAreaPrimitive.Root
      type={type}
      scrollHideDelay={scrollHideDelay}
      className={cn("relative overflow-hidden", className)}
      {...props}
    >
      <ScrollAreaPrimitive.Viewport
        data-slot="scroll-area-viewport"
        className={cn(
          "h-full w-full rounded-[inherit] [&>div]:!block",
          viewportClassName,
        )}
      >
        {children}
      </ScrollAreaPrimitive.Viewport>
      <ScrollBar orientation="vertical" />
      <ScrollAreaPrimitive.Corner />
    </ScrollAreaPrimitive.Root>
  );
}

export function ScrollBar({
  className,
  orientation = "vertical",
  ...props
}: React.ComponentProps<typeof ScrollAreaPrimitive.ScrollAreaScrollbar>) {
  return (
    <ScrollAreaPrimitive.ScrollAreaScrollbar
      forceMount
      orientation={orientation}
      className={cn(
        "z-30 flex touch-none select-none opacity-0 transition-opacity duration-200",
        "data-[state=visible]:opacity-100 hover:opacity-100 active:opacity-100",
        orientation === "vertical"
          ? "h-full w-2.5 p-[3px]"
          : "h-2.5 flex-col p-[3px]",
        className,
      )}
      {...props}
    >
      <ScrollAreaPrimitive.ScrollAreaThumb className="relative flex-1 rounded-full bg-foreground/22 hover:bg-foreground/40 transition-colors" />
    </ScrollAreaPrimitive.ScrollAreaScrollbar>
  );
}
