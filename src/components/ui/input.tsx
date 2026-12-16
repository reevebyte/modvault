import * as React from "react";
import { cn } from "@/lib/utils";

export const Input = React.forwardRef<
  HTMLInputElement,
  React.InputHTMLAttributes<HTMLInputElement>
>(({ className, type, ...props }, ref) => (
  <input
    ref={ref}
    type={type}
    className={cn(
      "block h-8 w-full rounded-lg border border-input bg-card px-3 py-1 text-xs text-foreground shadow-2xs transition-colors caret-transparent placeholder:text-muted-foreground/70 focus:border-ring focus:caret-foreground focus:outline-none disabled:cursor-not-allowed disabled:opacity-50",
      className,
    )}
    {...props}
  />
));
Input.displayName = "Input";
