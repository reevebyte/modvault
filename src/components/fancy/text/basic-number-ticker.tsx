import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
} from "react";
import {
  animate,
  type AnimationPlaybackControls,
  motion,
  useMotionValue,
  useTransform,
  type ValueAnimationTransition,
} from "motion/react";

import { cn } from "@/lib/utils";

interface NumberTickerProps {
  from?: number;
  target: number;
  transition?: ValueAnimationTransition;
  className?: string;
  formatter?: (val: number) => string;
  onStart?: () => void;
  onComplete?: () => void;
  autoStart?: boolean;
}

export interface NumberTickerRef {
  startAnimation: () => void;
}

const NumberTicker = forwardRef<NumberTickerRef, NumberTickerProps>(
  (
    {
      from = 0,
      target,
      transition = {
        duration: 0.55,
        type: "tween",
        ease: [0.22, 1, 0.36, 1],
      },
      className,
      formatter,
      onStart,
      onComplete,
      autoStart = true,
      ...props
    },
    ref,
  ) => {
    const count = useMotionValue(from);
    const rounded = useTransform(count, (latest) => {
      const n = Math.round(latest);
      return formatter ? formatter(n) : String(n);
    });
    const controlsRef = useRef<AnimationPlaybackControls | null>(null);
    const initializedRef = useRef(false);

    const startAnimation = useCallback(() => {
      controlsRef.current?.stop();
      onStart?.();
      if (!initializedRef.current) {
        count.set(from);
        initializedRef.current = true;
      }
      controlsRef.current = animate(count, target, {
        ...transition,
        onComplete: () => {
          onComplete?.();
        },
      });
    }, [count, from, onComplete, onStart, target, transition]);

    useImperativeHandle(ref, () => ({
      startAnimation,
    }));

    useEffect(() => {
      if (autoStart) {
        startAnimation();
      }
      return () => controlsRef.current?.stop();
    }, [autoStart, target, startAnimation]);

    return (
      <motion.span className={cn("tabular-nums", className)} {...props}>
        {rounded}
      </motion.span>
    );
  },
);

NumberTicker.displayName = "NumberTicker";

export default NumberTicker;
export { NumberTicker };
