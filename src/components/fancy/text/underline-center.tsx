import {
  type ElementType,
  useEffect,
  useMemo,
  useRef,
} from "react";
import { motion, type ValueAnimationTransition } from "motion/react";
import { cn } from "@/lib/utils";

interface UnderlineProps {
  children: React.ReactNode;
  as?: ElementType;
  className?: string;
  onClick?: () => void;
  transition?: ValueAnimationTransition;
  underlineHeightRatio?: number;
  underlinePaddingRatio?: number;
}

const CenterUnderline = ({
  children,
  as,
  className,
  onClick,
  transition = { duration: 0.25, ease: "easeInOut" },
  underlineHeightRatio = 0.08,
  underlinePaddingRatio = 0.06,
  ...props
}: UnderlineProps) => {
  const textRef = useRef<HTMLElement>(null);
  const MotionComponent = useMemo(() => motion.create(as ?? "span"), [as]);

  useEffect(() => {
    const updateUnderlineStyles = () => {
      if (textRef.current) {
        const fontSize = parseFloat(getComputedStyle(textRef.current).fontSize);
        const underlineHeight = Math.max(1, fontSize * underlineHeightRatio);
        const underlinePadding = fontSize * underlinePaddingRatio;
        textRef.current.style.setProperty(
          "--underline-height",
          `${underlineHeight}px`,
        );
        textRef.current.style.setProperty(
          "--underline-padding",
          `${underlinePadding}px`,
        );
      }
    };

    updateUnderlineStyles();
    window.addEventListener("resize", updateUnderlineStyles);
    return () => window.removeEventListener("resize", updateUnderlineStyles);
  }, [underlineHeightRatio, underlinePaddingRatio]);

  const underlineVariants = {
    hidden: {
      width: 0,
      originX: 0.5,
    },
    visible: {
      width: "100%",
      transition,
    },
  };

  return (
    <MotionComponent
      className={cn(
        "relative inline-flex cursor-pointer items-center gap-1",
        className,
      )}
      whileHover="visible"
      onClick={onClick}
      ref={textRef}
      {...props}
    >
      <span className="inline-flex items-center gap-1">{children}</span>
      <motion.div
        className="absolute left-1/2 -translate-x-1/2 bg-current"
        style={{
          height: "var(--underline-height)",
          bottom: "calc(-1 * var(--underline-padding))",
        }}
        variants={underlineVariants}
        aria-hidden="true"
      />
    </MotionComponent>
  );
};

CenterUnderline.displayName = "CenterUnderline";

export default CenterUnderline;
export { CenterUnderline };
