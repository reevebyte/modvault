import * as React from "react";
import * as SwitchPrimitive from "@radix-ui/react-switch";
import { motion } from "motion/react";
import { cn } from "@/lib/utils";

export const Switch = React.forwardRef<
  React.ComponentRef<typeof SwitchPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof SwitchPrimitive.Root>
>(
  (
    {
      className,
      checked,
      defaultChecked,
      onCheckedChange,
      onPointerDown,
      onPointerUp,
      onPointerLeave,
      onPointerCancel,
      disabled,
      ...props
    },
    ref,
  ) => {
    const [uncontrolled, setUncontrolled] = React.useState(
      Boolean(defaultChecked),
    );
    const [pressed, setPressed] = React.useState(false);

    const isControlled = checked !== undefined;
    const isChecked = isControlled ? Boolean(checked) : uncontrolled;

    const handleCheckedChange = (next: boolean) => {
      if (!isControlled) {
        setUncontrolled(next);
      }
      onCheckedChange?.(next);
    };

    return (
      <SwitchPrimitive.Root
        ref={ref}
        checked={checked}
        defaultChecked={defaultChecked}
        disabled={disabled}
        onCheckedChange={handleCheckedChange}
        onPointerDown={(e) => {
          if (!disabled) setPressed(true);
          onPointerDown?.(e);
        }}
        onPointerUp={(e) => {
          setPressed(false);
          onPointerUp?.(e);
        }}
        onPointerLeave={(e) => {
          setPressed(false);
          onPointerLeave?.(e);
        }}
        onPointerCancel={(e) => {
          setPressed(false);
          onPointerCancel?.(e);
        }}
        className={cn(
          "peer inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-0 bg-base-300 p-[2px] transition-colors duration-200 ease-out focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 data-[state=checked]:bg-primary",
          className,
        )}
        {...props}
      >
        <SwitchPrimitive.Thumb asChild>
          <motion.span
            initial={false}
            animate={{
              x: isChecked ? (pressed ? 13 : 16) : 0,
              width: pressed ? 19 : 16,
            }}
            transition={{
              type: "spring",
              stiffness: 540,
              damping: 32,
              mass: 0.65,
            }}
            className={cn(
              "pointer-events-none block h-4 rounded-full shadow-xs transition-colors duration-200",
              isChecked ? "bg-primary-foreground" : "bg-[#faf9f6]",
            )}
          />
        </SwitchPrimitive.Thumb>
      </SwitchPrimitive.Root>
    );
  },
);
Switch.displayName = "Switch";
