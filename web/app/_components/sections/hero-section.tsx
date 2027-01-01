import { IconBrandGithub } from "@tabler/icons-react";
import { AppScreen } from "../ui/app-screen";
import { Button } from "../ui/button";
import { Container } from "../ui/container";
import { DownloadButton } from "../ui/download-button";
import { SITE } from "../../_lib/site";

export function HeroSection({ stars }: { stars: number }) {
  return (
    <section
      id="top"
      className="relative overflow-hidden"
      aria-label="Rhema introduction"
    >
      <Container
        as="div"
        className="relative flex flex-col items-center gap-12 py-20 text-center md:py-24 lg:py-28"
      >
        <div className="flex max-w-[830px] flex-col items-center gap-6">
          <h1 className="text-balance font-medium tracking-[-0.035em] text-foreground text-[44px] leading-[1.05] sm:text-[56px] md:text-[72px] lg:text-[84px] lg:tracking-[-0.05em]">
            <span>Your Pastor speaks. </span>
            <span className="text-accent">Rhema finds the verse.</span>
          </h1>
          <p className="text-pretty text-base leading-[1.5] text-muted-foreground sm:text-lg md:text-xl lg:text-2xl lg:leading-8">
            Rhema listens to the sermon, finds the Bible verses as they are
            said, and puts them on your screens. It shows your songs too, and
            follows the singing.
          </p>
        </div>

        <div className="flex flex-col items-center gap-4">
          <div className="flex flex-wrap items-center justify-center gap-3">
            <DownloadButton />
            <Button
              href={SITE.repo.url}
              variant="secondary"
              size="md"
              aria-label={`Star Rhema on GitHub, ${stars} stars`}
            >
              <IconBrandGithub size={16} aria-hidden stroke={2} />
              <span>
                Star on GitHub{" "}
                <span className="text-muted-foreground">• {stars}</span>
              </span>
            </Button>
          </div>
          <p className="text-[15px] leading-6 text-muted-foreground">
            Available for Windows, macOS and Linux
          </p>
        </div>

        <AppScreen
          src="/screens/bible.webp"
          alt="Rhema during a sermon: the live transcript, the verses it found, the Bible, and Genesis 1:9 on the main screen"
          priority
          className="object-left"
        />
      </Container>
    </section>
  );
}
