"use client";

import {
  IconBrandApple,
  IconBrandUbuntu,
  IconBrandWindows,
  IconDownload,
  type Icon as TablerIcon,
} from "@tabler/icons-react";
import { Button } from "./button";
import { usePlatform } from "../../_lib/use-platform";
import { downloadHref } from "../../_lib/site";

const COPY: Record<
  "mac" | "windows" | "linux" | "other" | "default",
  { label: string; icon: TablerIcon }
> = {
  // "other" covers phones, tablets and anything unrecognised: they land on the release page
  // rather than being handed a file they cannot open.
  mac: { label: "Download for macOS", icon: IconBrandApple },
  windows: { label: "Download for Windows", icon: IconBrandWindows },
  linux: { label: "Download for Linux", icon: IconBrandUbuntu },
  other: { label: "Download", icon: IconDownload },
  default: { label: "Download", icon: IconDownload },
};

export function DownloadButton({
  size = "md",
  className,
}: {
  size?: "md" | "lg";
  className?: string;
}) {
  const platform = usePlatform();
  const copy = COPY[platform ?? "default"];
  const Icon = copy.icon;

  return (
    <Button
      href={downloadHref(platform)}
      variant="primary"
      size={size}
      className={className}
    >
      <Icon size={16} aria-hidden stroke={2} />
      <span suppressHydrationWarning>{copy.label}</span>
    </Button>
  );
}
