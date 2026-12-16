import { cn } from "@/lib/utils";

interface AmbientGlowOrbsProps {
  className?: string;
}

/** Static soft radial atmosphere with zero idle GPU repaint */
export function AmbientGlowOrbs({ className }: AmbientGlowOrbsProps) {
  return (
    <div
      aria-hidden
      className={cn(
        "pointer-events-none absolute inset-0 overflow-hidden",
        className,
      )}
    >
      <div
        className="absolute -top-24 -left-16 h-64 w-64 rounded-full"
        style={{
          background:
            "radial-gradient(circle, color-mix(in oklab, var(--color-foreground) 5%, transparent) 0%, transparent 70%)",
        }}
      />
      <div
        className="absolute -right-12 -bottom-24 h-72 w-72 rounded-full"
        style={{
          background:
            "radial-gradient(circle, color-mix(in oklab, var(--color-foreground) 3.5%, transparent) 0%, transparent 70%)",
        }}
      />
    </div>
  );
}
