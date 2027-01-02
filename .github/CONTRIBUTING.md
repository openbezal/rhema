# Rhema Contributing Guide

Hi! We're really excited that you're interested in contributing to Rhema. Before submitting your contribution, please read through this guide.

Rhema is one native app written in Rust. Its window and outputs are drawn with [Rune](https://github.com/anomalyco/rune). The website and the guide are in `web`.

## Table of contents

1. [Getting started](#getting-started)
2. [Repository layout](#repository-layout)
3. [Development workflow](#development-workflow)
4. [Commit message format](#commit-message-format)
5. [Quality gates](#quality-gates)
6. [Code standards](#code-standards)
7. [How to pick up an issue](#how-to-pick-up-an-issue)
8. [Pull request expectations](#pull-request-expectations)
9. [Getting help](#getting-help)
10. [Code of Conduct](#code-of-conduct)

## Getting started

1. Install [Rust](https://rustup.rs). The right version is installed by itself from `app/rust-toolchain.toml`. On a Mac, also install Xcode. On Ubuntu, run `app/packaging/linux-needs.sh`.

2. [Fork](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/working-with-forks/fork-a-repo) the repository and clone your fork.

3. Start Rhema from the `app` folder:

   ```sh
   RHEMA_LIBRARY=https://rhema-library.t3.tigrisfiles.io cargo run -p rhema-app
   ```

   In PowerShell on Windows:

   ```powershell
   $env:RHEMA_LIBRARY = "https://rhema-library.t3.tigrisfiles.io"
   cargo run -p rhema-app
   ```

   The first build takes a while. Later ones only build what changed.

If Rhema is also installed on your computer, both use the same songs, settings and sessions. To keep your work apart, set `RUNE_DIRS_ROOT` to an empty folder before you start it.

### Bibles, hymnals and the online library

The Bibles, the hymnals and the files for finding paraphrases are not in this repository. Rhema downloads them from the address in `RHEMA_LIBRARY` the first time it opens. Anyone can download from it, with no account or password. Without it, Rhema opens with a small sample of the King James Version, which is enough for work on screens, themes and outputs.

Only the maintainers can add or change files there, because every church's Rhema downloads from it. To suggest a Bible or a hymnal, [open an issue](https://github.com/openbezal/rhema/issues/new/choose) that says where the text comes from and who allows it to be shared.

### Listening

Listening needs your own [Deepgram](https://deepgram.com) key. Add it in **Settings**, or set `DEEPGRAM_API_KEY` before you start Rhema. Never put a key in a commit, an issue or a screenshot.

To look at the app with made-up content and no microphone:

```sh
cargo run -p rhema-app -- --demo
```

## Repository layout

| Folder | What is in it |
|---|---|
| `app/crates/rhema-app` | The app itself: starts everything and connects it |
| `app/crates/rhema-ui` | The pages, panels and settings |
| `app/crates/rhema-core` | What Rhema knows and how it changes. No files, network or drawing |
| `app/crates/rhema-audio`, `rhema-stt` | Microphones, and turning speech into text |
| `app/crates/rhema-detect`, `rhema-meaning` | Finding verses: references and paraphrases |
| `app/crates/rhema-bible`, `rhema-songs` | Bibles, and songs and hymnals |
| `app/crates/rhema-program`, `rhema-output` | Themes, and drawing each output |
| `app/crates/rhema-ndi`, `rhema-omt` | NDI and OMT |
| `app/crates/rhema-remote` | Remote control over HTTP and OSC |
| `app/crates/rhema-store`, `rhema-library` | Saving, and downloading from the online library |
| `app/tools` | Tools that prepare Bibles and the files churches download |
| `app/packaging` | Making the installers |
| `web` | [openrhema.com](https://openrhema.com) and the guide |

Every change to the screen goes through `rhema-core`. [How Rhema works](../web/content/docs/how-it-works.mdx) explains the parts.

## Development workflow

Run these from `app`:

| Command | What it does |
|---|---|
| `cargo check --workspace` | Quickly check that everything compiles |
| `cargo test -p rhema-detect` | Test one part |
| `cargo test --workspace` | Test everything |
| `cargo clippy --workspace --all-targets -- -D warnings` | Look for common mistakes |

For the website, run `bun install` and then `bun run dev` in `web`.

## Commit message format

Commits must follow [Conventional Commits](https://www.conventionalcommits.org/):

```
<type>: <description>
```

### Types

| Type       | When to use                                      |
|------------|--------------------------------------------------|
| `feat`     | A new feature or capability                      |
| `fix`      | A bug fix                                        |
| `refactor` | Code restructuring with no behavior change       |
| `chore`    | Build, tooling, CI, or maintenance tasks         |
| `docs`     | Documentation only                               |
| `test`     | Adding or updating tests                         |
| `perf`     | Performance improvement                          |
| `style`    | Formatting, whitespace — no logic change         |

### Rules

- Use the imperative mood ("add", "fix", "remove" — not "added", "fixes", "removed").
- Keep the first line under 72 characters.
- Describe **what the commit does and why**, not the files it touches — `git diff` shows the files.
- No emoji, no gitmoji. Plain text.
- Don't reference internal planning artifacts, phase numbers, or AI tooling. The history is for the project.

### Examples

```
feat: add verse bookmarking with offline sync
fix: prevent crash when Bible translation has missing chapters
refactor: extract audio playback into shared service
perf: lazy-load translation files to reduce startup time
fix: voice navigation skipping last verse in chapter (fix #42)
```

## Quality gates

Run these before you open a PR. There are no pre-commit hooks wired up, so the responsibility is on you.

From `app`:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

If you changed the website, run `bun run build` in `web`.

**Manual**

- If the change affects UI, start Rhema and use the feature. Tests don't catch everything you can see.
- If you touch audio, STT, or detection, run at least one end-to-end pass with a real audio input — the pipelines are timing-sensitive and easy to break subtly.
- If you touch the NDI or OMT output, verify the output in a receiver (OBS NDI plugin, Studio Monitor, etc.) on the platform you changed.

## Code standards

- **Rust**: treat clippy warnings as errors. Follow the ownership and error patterns already in the code; don't introduce a new async runtime, error-handling crate, or serialization library without discussing it first.
- **Formatting**: match the code around your change. Don't reformat whole files.
- **File names** in `web` are in kebab-case.
- **Comments**: write them only when the *why* is non-obvious. Don't restate what the code does. Don't reference the issue, PR, or AI tooling — that context belongs in the PR description.
- **Stylistic refactors**: PRs that rearrange code purely for "readability" are usually declined. Readability is subjective, the diffs are noisy, and `git blame` suffers. Refactors that fix a bug, unblock a feature, or measurably improve performance are welcome — ideally as a separate PR.
- **Dependencies**: adding a new runtime dependency is a commitment. Prefer a few lines of direct code over a transitive dependency tree. If a dep genuinely belongs, call it out in the PR description with the reason.
- **Security**: see [SECURITY.md](./SECURITY.md). Keys belong in the computer's own key store, never in files or logs.

## How to pick up an issue

- You don't need permission to work on an open issue. Browse the [issue list](https://github.com/openbezal/rhema/issues) and start.
- If an issue looks good but you want to confirm the approach before spending time, leave a comment describing the direction you plan to take. A one-line "I'm picking this up" is not required and doesn't reserve the issue.
- If two people end up working on the same thing, the later PR can still be useful as a second pair of eyes — review, validate, or merge ideas.
- For non-trivial features, open a discussion or issue **before** the PR. Getting alignment on scope first saves rewrites later.

## Pull request expectations

- Branch from `main` and merge back into `main`.
- Make the PR about **one thing**. If you spot unrelated cleanup while working, save it for a follow-up PR.
- Fill in the [PR template](./PULL_REQUEST_TEMPLATE.md). "Areas affected" and "Tested on" are load-bearing for reviewers — don't skip them.
- **New features** need a convincing reason. If there isn't an issue with maintainer agreement that the feature is wanted, open one (or a discussion) before writing code.
- **Bug fixes**: reference the issue in the PR title if one exists, e.g. `fix: handle missing NDI library on Linux (fix #123)`. Include reproduction steps. Add test coverage when practical.
- **UI changes**: include a screenshot or a short recording. The PR template has a slot for it.
- **Cross-platform work**: Rhema ships on macOS, Windows, and Linux. If you only tested on one, say so — the "Tested on" checklist is how we know.
- **PR title** must follow the [Commit message format](#commit-message-format). It becomes the merge commit message and shows up in release notes.
- Multiple small commits during review are fine; they'll be squashed on merge.

### Things we're unlikely to merge

- Large stylistic refactors with no behavior change.
- Non-trivial changes with no tests and no manual test plan.
- Features that haven't been agreed on ahead of time.
- AI-generated PRs the author doesn't understand — see below.

### AI tool policy

AI coding assistants are fine — many contributors (and maintainers) use them. The expectations are:

- **You are responsible for everything you submit**, regardless of how it was generated. Read it, understand it, and test it before opening the PR.
- **Don't use AI to write PR descriptions or reply to review comments.** Reviewers spend real time on PRs; auto-generated replies waste that time.
- **Don't ship "vibe-coded" PRs** — plausible-looking diffs that you couldn't explain or modify yourself. These are the fastest way to have a PR closed.
- **Commit messages**: no references to AI tooling, agents, or prompt metadata. The history is for the project, not the workflow that produced it.

## Getting help

- **Questions, ideas, general discussion** — [GitHub Discussions](https://github.com/openbezal/rhema/discussions).
- **Bugs and feature requests** — use the [issue templates](https://github.com/openbezal/rhema/issues/new/choose). A reproduction (short recording, minimal repo, or precise steps) speeds triage considerably.
- **Security vulnerabilities** — don't open a public issue. Follow the process in [SECURITY.md](./SECURITY.md).

## Code of Conduct

By participating in this project, you agree to abide by the [Code of Conduct](./CODE_OF_CONDUCT.md).

Thanks for contributing!
