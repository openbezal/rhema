import {
  IconAdjustmentsHorizontal,
  IconClipboardText,
  IconMicrophone,
  IconMusic,
  IconPalette,
  IconPlug,
  IconScreenShare,
  IconSearch,
  IconSparkles,
} from "@tabler/icons-react";
import { Container } from "../ui/container";
import { FeatureCard } from "../ui/feature-card";
import { Reveal } from "../ui/reveal";
import { SectionHeading } from "./section-heading";

import type { Icon as TablerIcon } from "@tabler/icons-react";

type Feature = {
  icon: TablerIcon;
  title: string;
  body: string;
};

const FEATURES: Feature[] = [
  {
    icon: IconMicrophone,
    title: "Listens to the sermon",
    body: "The words appear as the preacher speaks. Say “John three sixteen” and the verse is there, ready to show.",
  },
  {
    icon: IconSparkles,
    title: "Finds paraphrases too",
    body: "No reference, just the words? “Everything is working together for your good” still brings up Romans 8:28.",
  },
  {
    icon: IconSearch,
    title: "Searches the Bible fast",
    body: "Type a reference or any words you remember. 12 translations in 6 languages, kept on your own computer.",
  },
  {
    icon: IconMusic,
    title: "Songs that follow the singing",
    body: "Rhema listens to the song and changes the slides by itself. Hymnals and playlists are there too.",
  },
  {
    icon: IconClipboardText,
    title: "Paste lyrics, get slides",
    body: "Paste the words and Rhema splits them into verses, choruses and slides. Choose how many lines go on each.",
  },
  {
    icon: IconPalette,
    title: "Themes you design yourself",
    body: "Start from a ready-made theme or make your own, with colours, gradients, pictures or video.",
  },
  {
    icon: IconScreenShare,
    title: "Every screen gets its own look",
    body: "Full screen for the church, lower thirds for the livestream, something else for the overflow room. All at once.",
  },
  {
    icon: IconPlug,
    title: "Works with your live setup",
    body: "Send video to OBS, vMix and others with NDI or OMT. Control Rhema from a Stream Deck or Companion.",
  },
  {
    icon: IconAdjustmentsHorizontal,
    title: "You stay in control",
    body: "See a verse in Preview before it goes on screen. Line up the next ones, go black or clear with one key.",
  },
];

export function FeaturesSection() {
  return (
    <section
      id="features"
      aria-labelledby="features-heading"
      className="py-20 lg:py-[120px]"
    >
      <Container className="flex flex-col gap-10 md:gap-14">
        <Reveal>
          <SectionHeading id="features-heading">
            Everything your media team needs
          </SectionHeading>
        </Reveal>
        <div className="grid grid-cols-1 md:grid-cols-2 md:[&>*]:-ml-px md:[&>*]:-mt-px lg:grid-cols-3">
          {FEATURES.map((f, i) => (
            <Reveal key={f.title} delay={(i % 3) * 80} className="flex">
              <FeatureCard
                icon={f.icon}
                title={f.title}
                body={f.body}
                iconTone="accent"
              />
            </Reveal>
          ))}
        </div>
      </Container>
    </section>
  );
}
