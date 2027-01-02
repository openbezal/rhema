export const SITE = {
  name: "Rhema",
  legalName: "openbezal",
  tagline: "Your Pastor speaks. Your choir sings. Rhema finds the words.",
  shortDescription:
    "Bible verses and songs on your church's screens. Rhema finds the verses as they are said, and follows the singing. Free and open source.",
  description:
    "Bible verses and songs on your projector, TV or livestream. Rhema listens to the sermon and finds the verses as they are said. It follows the singing and moves the song slides for you.",
  url: "https://openrhema.com",
  locale: "en_US",
  twitterHandle: "@FOjebiyi",
  founded: "2025",
  category: "ChurchSoftware",
  operatingSystems: ["Windows", "macOS", "Linux"],
  repo: {
    owner: "openbezal",
    name: "rhema",
    url: "https://github.com/openbezal/rhema",
    releases: "https://github.com/openbezal/rhema/releases",
    latestRelease: "https://github.com/openbezal/rhema/releases/latest",
    // `/releases/latest` resolves to the newest published, non-prerelease
    // release, so these track each release by themselves. Keep them in sync
    // with the file names in .github/workflows/build-release.yml, or these
    // links 404.
    downloadWindows:
      "https://github.com/openbezal/rhema/releases/latest/download/Rhema-windows-x64-setup.exe",
    // Apple Silicon only — the build matrix has no Mac with Intel.
    downloadMac:
      "https://github.com/openbezal/rhema/releases/latest/download/Rhema-macos-arm64.dmg",
    downloadLinux:
      "https://github.com/openbezal/rhema/releases/latest/download/Rhema-linux-x86_64.AppImage",
    discussions: "https://github.com/openbezal/rhema/discussions",
    stars: { fallback: 221 },
  },
  socials: {
    github: "https://github.com/openbezal/rhema",
    twitter: "https://x.com/FOjebiyi",
    linkedin: "https://www.linkedin.com/in/faithful-ojebiyi-909644145/",
    email: "mailto:faithfulojebiyi@gmail.com",
  },
  stats: {
    languages: "6",
    translations: "12",
  },
} as const;

/**
 * Where a "Download" CTA should point: straight at the installer for the
 * visitor's platform. Church volunteers should not have to pick a file out of a
 * GitHub release page. Unrecognised platforms still land on the release list,
 * where every file is available.
 */
export function downloadHref(platform: string | null | undefined): string {
  switch (platform) {
    case "windows":
      return SITE.repo.downloadWindows;
    case "mac":
      return SITE.repo.downloadMac;
    case "linux":
      return SITE.repo.downloadLinux;
    default:
      return SITE.repo.latestRelease;
  }
}

export async function getGitHubStars(): Promise<number> {
  try {
    const headers: Record<string, string> = {
      Accept: "application/vnd.github+json",
    };
    const token = process.env.GITHUB_TOKEN;
    if (token) headers.Authorization = `Bearer ${token}`;

    const res = await fetch(
      `https://api.github.com/repos/${SITE.repo.owner}/${SITE.repo.name}`,
      { headers }
    );
    if (!res.ok) return SITE.repo.stars.fallback;
    const data = (await res.json()) as { stargazers_count?: number };
    return typeof data.stargazers_count === "number"
      ? data.stargazers_count
      : SITE.repo.stars.fallback;
  } catch {
    return SITE.repo.stars.fallback;
  }
}
