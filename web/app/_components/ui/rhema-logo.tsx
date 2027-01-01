import { cn } from "../../_lib/utils";

export function RhemaLogo({
  className,
  wordmarkClassName,
  size = "md",
}: {
  className?: string;
  wordmarkClassName?: string;
  size?: "sm" | "md" | "lg";
}) {
  const iconSize =
    size === "sm" ? "size-6" : size === "lg" ? "size-10" : "size-8";
  const textSize =
    size === "sm"
      ? "text-lg tracking-[-0.6px] leading-6"
      : size === "lg"
        ? "text-[28px] tracking-[-1px] leading-[36px]"
        : "text-2xl tracking-[-0.8px] leading-[32px]";

  return (
    <span className={cn("inline-flex items-center gap-2", className)}>
      {/* The app's own icon, app/icon.svg. */}
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img src="/icon.svg" alt="" className={cn("shrink-0", iconSize)} />
      <span className={cn("font-medium text-foreground", textSize, wordmarkClassName)}>
        Rhema
      </span>
    </span>
  );
}
