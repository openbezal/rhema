<p align="center">
  <img src="app/packaging/icon.svg" alt="Rhema logo" width="128" height="128" />
</p>

<h1 align="center">Rhema</h1>

<p align="center">Your pastor speaks. Rhema finds the verse.</p>

<p align="center">
  <a href="https://openrhema.com">Website</a> ·
  <a href="https://openrhema.com/docs">Guide</a> ·
  <a href="https://github.com/openbezal/rhema/releases">Downloads</a> ·
  <a href="https://github.com/openbezal/rhema/discussions">Help</a>
</p>

Rhema puts Bible verses and songs on your church's screens. It listens to the
preacher, finds the verses as they are said, and shows them on a projector, a TV
or a livestream. You stay in control of what goes on screen.

![The Bible page during a service: the live transcript, the verses Rhema found, the Bible, and what is on screen](web/public/docs/screenshots/demo.webp)

> [!NOTE]
> Rhema has been rebuilt from the ground up as one native app, written in Rust.
> See [what is new in 0.4.0](https://github.com/openbezal/rhema/releases/tag/v0.4.0).

## What it does

**Bible**

- **Writes down the sermon** as it is preached.
- **Finds the verses.** "John three sixteen" appears in a list straight away.
- **Finds paraphrases too.** "Everything is working together for your good"
  brings up Romans 8:28.
- **Searches** by reference or by words.
- **Lets you check first.** See a verse in Preview before it goes on screen, or
  turn on Auto for the references Rhema is sure about.
- **12 translations in 6 languages:** English, Yoruba, Hausa, Igbo, Spanish and
  Portuguese.

**Songs**

- **Paste the words** and Rhema splits them into slides, with 1 to 4 lines on
  each.
- **Follows the singing** and changes the slides by itself.
- **Hymnals**, playlists, and finding songs online.
- **Brings in your songs** from EasyWorship, ProPresenter, OpenLP and VideoPsalm.

**Screens**

- **Several outputs at once**, each with its own look: the main screen, a
  livestream, an overflow room.
- **NDI and OMT** video for OBS, vMix and other live production software.
- **Themes** you can design yourself, with colours, gradients, pictures and
  video.
- **Remote control** from a Stream Deck, Bitfocus Companion or any tool that
  speaks HTTP or OSC.

![Three outputs showing the same verse, each with its own look](web/public/docs/screenshots/outputs.webp)

## What you need

| | |
|---|---|
| **Mac** | An Apple chip (M1 or later) and macOS 13 or later |
| **Windows** | Windows 10 or 11, 64-bit |
| **Linux** | Ubuntu 22.04, Debian 12 or another 64-bit system from 2022 or later |
| **Listening** | A microphone or mixer, the internet, and your own [Deepgram](https://deepgram.com) key. Deepgram may charge you for using it |

Everything except listening, downloads and online song search works without the
internet. Rhema can write down several languages, but it only finds verses that
are said in English.

The installer is small and comes with the King James Version. The other Bibles,
the hymnals and the files for finding paraphrases are downloaded the first time
you open Rhema.

See [Install Rhema](web/content/docs/getting-started/installation.mdx) for the
steps. If you already use Rhema, it offers to bring your settings
over.

## What goes over the internet

While Rhema is listening, the sound goes to Deepgram to be turned into text.
Finding verses happens on your computer, and your songs, settings and sessions
stay there. [How Rhema works](web/content/docs/how-it-works.mdx) has the full
list.

## Build it yourself

You need [Rust](https://rustup.rs). The right version is installed by itself from
`app/rust-toolchain.toml`. On a Mac, also install Xcode. On
Ubuntu, run `app/packaging/linux-needs.sh` first.

```sh
git clone https://github.com/openbezal/rhema.git
cd rhema/app
RHEMA_LIBRARY=https://rhema-library.t3.tigrisfiles.io cargo run -p rhema-app
```

In PowerShell on Windows, the last line is two:

```powershell
$env:RHEMA_LIBRARY = "https://rhema-library.t3.tigrisfiles.io"
cargo run -p rhema-app
```

`RHEMA_LIBRARY` is where Rhema downloads the Bibles, the hymnals and the files
for finding paraphrases. Anyone can download from it, with no account. Without
it, Rhema opens with a small sample of the King James Version.

Listening needs a Deepgram key: add it in **Settings**, or set
`DEEPGRAM_API_KEY` before you start Rhema.

To look at the app with made-up content and no microphone:

```sh
cargo run -p rhema-app -- --demo
```

Before you send a change:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

### Settings for a build

| Variable | What it does |
|---|---|
| `DEEPGRAM_API_KEY` | The key for listening, instead of the one saved in Settings |
| `RHEMA_BIBLE_DB` | The Bible database to use |
| `RHEMA_LIBRARY` | The `https` address Bibles and hymnals come from |

`app/packaging/mac.sh`, `windows.sh` and `linux.sh` make the installers. GitHub
runs all three: see `.github/workflows/build-release.yml`.

## Where things are

| Folder | What is in it |
|---|---|
| `app/crates` | The app, in parts |
| `app/tools` | Tools that prepare Bibles and the files churches download |
| `app/packaging` | Making the installer |
| `sdk` | The NDI and OMT libraries |
| `web` | [openrhema.com](https://openrhema.com) and the guide |

The app is written in Rust, and its window and outputs are drawn with
[Rune](https://github.com/anomalyco/rune). Every change to the screen goes
through `rhema-core`, whether it comes from a click, a key, the preacher's voice
or a remote control. [How Rhema works](web/content/docs/how-it-works.mdx) lists
what each part does.

To work on the website:

```sh
cd web
bun install
bun run dev
```

## Help and contributing

Ask questions in [Discussions](https://github.com/openbezal/rhema/discussions)
and report problems in [Issues](https://github.com/openbezal/rhema/issues).
To report a security problem, see [SECURITY.md](.github/SECURITY.md). To change
something yourself, read the [contributing guide](.github/CONTRIBUTING.md).

## Licence

[MIT](LICENSE). Bible translations, hymns and the NDI and OMT libraries have
their own terms. Your church is responsible for having the right licence to show
the words of a song.
