export type Faq = { question: string; answer: string };

export const FAQS: readonly Faq[] = [
  {
    question: "What is Rhema?",
    answer:
      "Rhema is a free, open-source app that puts Bible verses and songs on your church's screens. It listens to the sermon, finds the verses as they are said, including paraphrases, and shows them on a projector, a TV or a livestream. It also shows songs and can follow the singing.",
  },
  {
    question: "Does Rhema work during live sermons?",
    answer:
      "Yes, that is what it is made for. The words appear as the preacher speaks, and the verses appear beside them. You show one with a click, or turn on Auto to show clear references by themselves.",
  },
  {
    question: "What equipment do I need to run Rhema?",
    answer:
      "A computer, a projector or TV, and a microphone or a feed from your sound system. Listening needs the internet and your own Deepgram key. Showing verses and your own songs works without the internet.",
  },
  {
    question: "What Bible translations does Rhema support?",
    answer:
      "12 translations in 6 languages: English, Yoruba, Hausa, Igbo, Spanish and Portuguese. The King James Version comes with the app, and the others are downloaded the first time you open it. They are kept on your computer, so they work without the internet.",
  },
  {
    question: "How do I get started with Rhema?",
    answer:
      "Download the app, open it, and turn on an output for your projector. You can look up verses and show songs straight away. To let Rhema listen, add a Deepgram key and choose your microphone in Settings. The guide on this website shows every step.",
  },
  {
    question: "What happens if the pastor paraphrases a verse?",
    answer:
      "Rhema compares what was said with the Bible, by its words and by its meaning, and lists the verses that fit under Paraphrases. They never go on screen by themselves: you choose.",
  },
  {
    question: "Do we still need a projection or media operator?",
    answer:
      "Yes, but the work is easier. Rhema finds the verse, and the operator decides what goes on screen.",
  },
  {
    question: "Is Rhema difficult to set up or use?",
    answer:
      "No. It is made for church volunteers. Everything you need in a service is on one page, and the guide has pictures of every screen.",
  },
  {
    question: "How much does Rhema cost?",
    answer:
      "Rhema is free and open source, with no subscription. To turn speech into text it uses Deepgram, a separate service. You need your own account there, and Deepgram may charge you for listening time.",
  },
  {
    question: "Does Rhema work with OBS Studio and vMix?",
    answer:
      "Yes. Rhema sends video over your network with NDI or OMT, so OBS Studio, vMix and other live production software can use it. Each output can have its own look, such as lower thirds for the livestream.",
  },
  {
    question: "My computer warns me about Rhema on first launch. Is that normal?",
    answer:
      "Yes. Rhema is unsigned — there is no paid Apple or Windows certificate behind this free project — so both systems warn the first time. On Windows, choose More info, then Run anyway. On macOS, drag Rhema to your Applications folder, then open System Settings, go to Privacy & Security, and choose Open Anyway next to the notice about Rhema. You only do this once. If macOS instead says Rhema is damaged (releases up to v0.3.0), open Terminal and run: xattr -cr /Applications/Rhema.app",
  },
  {
    question: "Can I use Rhema for songs?",
    answer:
      "Yes. Paste the words and Rhema splits them into slides, use the hymnals, or bring your songs over from EasyWorship, ProPresenter, OpenLP or VideoPsalm. Rhema can also follow the singing and change the slides. Your church is responsible for having the right licence to show the words of a song.",
  },
  {
    question: "What are the system requirements?",
    answer:
      "On a Mac: an Apple chip (M1 or later) and macOS 13 or later. On Windows: a 64-bit computer. There is no installer for Macs with an Intel processor or for Linux.",
  },
];
