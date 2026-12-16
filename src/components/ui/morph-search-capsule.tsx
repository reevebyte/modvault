import { AnimatePresence, motion } from "motion/react";

import { cn } from "../../lib/utils";
import { AppIcon } from "../motion/MorphToggleIcon";
import { Tooltip, TooltipContent, TooltipTrigger } from "./tooltip";

interface MorphSearchCapsuleProps {
  value: string;
  onChange: (value: string) => void;
  open: boolean;
  collapsed: boolean;
  placeholder?: string;
  inputRef?: React.RefObject<HTMLInputElement | null>;
  onOpen: () => void;
  onClose: () => void;
  onFocus?: () => void;
  onBlur?: () => void;
  onKeyDown?: (e: React.KeyboardEvent<HTMLInputElement>) => void;
  className?: string;
}

const SNAPPY_EASE = [0.22, 1, 0.36, 1] as const;

export function MorphSearchCapsule({
  value,
  onChange,
  open,
  collapsed,
  placeholder = "搜索游戏...",
  inputRef,
  onOpen,
  onClose,
  onFocus,
  onBlur,
  onKeyDown,
  className,
}: MorphSearchCapsuleProps) {
  const isActive = open && !collapsed;

  const handleContainerClick = () => {
    if (!isActive) {
      onOpen();
      return;
    }
    inputRef?.current?.focus();
  };

  return (
    <Tooltip open={collapsed ? undefined : false}>
      <TooltipTrigger asChild>
        <div
          data-testid="morph-search-capsule"
          role={isActive ? undefined : "button"}
          tabIndex={isActive ? undefined : 0}
          aria-label={isActive ? undefined : "搜索游戏"}
          onClick={handleContainerClick}
          onKeyDown={
            isActive
              ? undefined
              : (e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    onOpen();
                  }
                }
          }
          className={cn(
            "relative flex h-9 w-full cursor-pointer items-center overflow-hidden rounded-lg transition-colors duration-150 select-none",
            isActive
              ? "bg-background/80 text-foreground"
              : "bg-transparent text-muted-foreground hover:bg-muted/55 hover:text-foreground",
            className,
          )}
        >
          {/* Left Search Icon with quick lens focus nudge */}
          <motion.span
            initial={false}
            animate={{ rotate: isActive ? [0, 14, 0] : 0 }}
            transition={{ duration: 0.22, ease: SNAPPY_EASE }}
            className={cn(
              "flex w-[43px] shrink-0 items-center justify-center transition-colors duration-150",
              isActive ? "text-accent" : "text-muted-foreground",
            )}
          >
            <AppIcon name="search" size={15} />
          </motion.span>

          {/* Zero-delay middle slot */}
          <div className="relative flex h-full min-w-0 flex-1 items-center">
            {isActive ? (
              <motion.div
                initial={{ opacity: 0, x: -3 }}
                animate={{ opacity: 1, x: 0 }}
                transition={{ duration: 0.12, ease: "easeOut" }}
                className="flex h-full w-full min-w-0 items-center"
              >
                <input
                  ref={inputRef}
                  data-testid="morph-capsule-input"
                  autoFocus
                  type="text"
                  value={value}
                  onChange={(e) => onChange(e.target.value)}
                  onFocus={onFocus}
                  onBlur={onBlur}
                  onKeyDown={onKeyDown}
                  placeholder={placeholder}
                  className="block h-full w-full min-w-0 cursor-text bg-transparent text-[13px] font-medium text-foreground placeholder:text-muted-foreground/65 outline-none"
                />
              </motion.div>
            ) : (
              <span
                className={cn(
                  "truncate whitespace-nowrap text-[13px]",
                  collapsed
                    ? "pointer-events-none opacity-0 transition-opacity duration-100"
                    : "opacity-100 transition-opacity duration-150 delay-[65ms]",
                )}
              >
                搜索
              </span>
            )}
          </div>

          {/* Right shortcut / close crossfade */}
          <div
            className={cn(
              "relative mr-1.5 flex h-6 shrink-0 items-center justify-end transition-opacity duration-150",
              collapsed ? "pointer-events-none opacity-0" : "opacity-100",
            )}
          >
            <AnimatePresence initial={false}>
              {isActive && (
                <motion.button
                  key="close-btn"
                  type="button"
                  aria-label="关闭搜索"
                  initial={{ opacity: 0, scale: 0.75 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.75 }}
                  transition={{ duration: 0.13, ease: SNAPPY_EASE }}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={(e) => {
                    e.stopPropagation();
                    onClose();
                  }}
                  className="flex h-6 w-6 cursor-pointer items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                >
                  <AppIcon name="x" size={13} />
                </motion.button>
              )}
            </AnimatePresence>
          </div>

          {/* Fast 1.5px bottom accent scanline */}
          <motion.span
            aria-hidden="true"
            initial={false}
            animate={{
              scaleX: isActive ? 1 : 0,
              opacity: isActive ? 1 : 0,
            }}
            transition={{
              duration: isActive ? 0.18 : 0.12,
              ease: SNAPPY_EASE,
            }}
            className="pointer-events-none absolute right-2 bottom-0 left-2 h-[1.5px] origin-left rounded-full bg-accent"
          />
        </div>
      </TooltipTrigger>
      <TooltipContent side="right">搜索游戏</TooltipContent>
    </Tooltip>
  );
}
