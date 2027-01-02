import Image from "next/image";
import { cn } from "../../_lib/utils";

/** A picture of the whole Rhema window, at its full size. On a phone it shows the part that matters. */
export function AppScreen({
  src,
  alt,
  priority = false,
  className,
}: {
  src: string;
  alt: string;
  priority?: boolean;
  className?: string;
}) {
  return (
    <Image
      src={src}
      alt={alt}
      width={3024}
      height={1890}
      priority={priority}
      className={cn(
        "aspect-[4/5] w-full rounded-lg border border-border-strong object-cover sm:aspect-auto sm:h-auto lg:rounded-2xl",
        className
      )}
    />
  );
}
