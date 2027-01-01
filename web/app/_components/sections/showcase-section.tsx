import { AppScreen } from "../ui/app-screen";
import { Container } from "../ui/container";
import { Reveal } from "../ui/reveal";
import { SectionHeading } from "./section-heading";

const SCREENS = [
  {
    src: "/screens/songs.webp",
    title: "Songs follow the singing",
    body: "Rhema hears the words being sung and moves to the right slide.",
    alt: "The Songs page: a playlist, the slides of a song with verse 2 on air, and the words heard so far",
    phone: "object-[40%_0]",
  },
  {
    src: "/screens/themes.webp",
    title: "Make it look like your church",
    body: "Pick a ready-made theme or design your own, for verses and for songs.",
    alt: "The Themes page: nine themes, with a large picture of the one chosen",
    phone: "object-left",
  },
  {
    src: "/screens/outputs.webp",
    title: "One verse, a different look on every screen",
    body: "Full screen in the church, lower thirds on the livestream, all at the same time.",
    alt: "The Outputs page: the same verse on the main screen, the livestream and the overflow room, each with its own look",
    phone: "object-left",
  },
] as const;

export function ShowcaseSection() {
  return (
    <section aria-labelledby="showcase-heading" className="py-20 lg:py-[120px]">
      <Container className="flex flex-col gap-16 md:gap-24">
        <Reveal>
          <SectionHeading id="showcase-heading">See Rhema at work</SectionHeading>
        </Reveal>
        {SCREENS.map((s) => (
          <Reveal key={s.src} className="flex flex-col gap-6 md:gap-8">
            <div className="flex flex-col gap-2">
              <h3 className="text-balance text-2xl font-medium tracking-[-0.02em] text-foreground md:text-[32px] md:leading-10">
                {s.title}
              </h3>
              <p className="text-pretty text-lg leading-7 text-muted-foreground">{s.body}</p>
            </div>
            <AppScreen src={s.src} alt={s.alt} className={s.phone} />
          </Reveal>
        ))}
      </Container>
    </section>
  );
}
