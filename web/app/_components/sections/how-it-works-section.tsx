import { IconMicrophone, IconSearch, IconScreenShare } from "@tabler/icons-react";
import { Container } from "../ui/container";
import { FeatureCard } from "../ui/feature-card";
import { Reveal } from "../ui/reveal";
import { SectionHeading } from "./section-heading";

const STEPS = [
  {
    icon: IconMicrophone,
    title: "Listen",
    body: "Connect a microphone or your mixer. Rhema writes down what is said as it is said.",
  },
  {
    icon: IconSearch,
    title: "Detect",
    body: "It finds the verse, whether the preacher gives the reference or only says the words.",
  },
  {
    icon: IconScreenShare,
    title: "Display",
    body: "One click puts it on your projector and your livestream, each with its own look.",
  },
] as const;

export function HowItWorksSection() {
  return (
    <section
      id="how-it-works"
      aria-labelledby="how-it-works-heading"
      className="py-20 lg:py-[120px]"
    >
      <Container className="flex flex-col gap-10 md:gap-14 lg:gap-16">
        <Reveal>
          <SectionHeading id="how-it-works-heading">How it works</SectionHeading>
        </Reveal>
        <div className="grid grid-cols-1 md:grid-cols-3 md:[&>*]:-ml-px md:[&>*]:-mt-px">
          {STEPS.map((s, i) => (
            <Reveal key={s.title} delay={i * 80} className="flex">
              <FeatureCard
                icon={s.icon}
                title={s.title}
                body={s.body}
                iconTone="accent"
              />
            </Reveal>
          ))}
        </div>
      </Container>
    </section>
  );
}
