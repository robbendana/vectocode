<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/vectocode-on-dark.svg">
    <img src="docs/assets/vectocode-on-light.svg" alt="VectoCode" width="370">
  </picture>
</p>

<p align="center"><strong>Work with coding agents in one conversation. Keep your files on your computer.</strong></p>

<p align="center">VectoCode is an open-source workbench built in Rust and Tauri v2. Use Claude Code, Codex, Antigravity, API keys or local models. Give each task its own working copy, inspect changes and comment on exact lines.</p>

<p align="center">
  <a href="#download-vs-build-from-source">Get started</a> ·
  <a href="#bring-your-own-ai-and-compliance-boundaries">Connect a provider</a> ·
  <a href="#option-2-build-manually-from-source">Build from source</a> ·
  <a href="LICENSE">MIT license</a>
</p>

<p align="center">
  <img src="docs/assets/vectocode-workbench.png" width="1024" alt="VectoCode with projects on the left, an agent conversation in the center and a code review on the right.">
  <br>
  <em>Demo project · Review the changes and send a follow-up in the same thread.</em>
</p>

---

## In Plain English

Most AI coding tools trap your workflow inside one vendor app or run multiple chats right on top of the same project folder until edits collide. Meanwhile, trying to steer live runs from your phone, inspect rendered pages visually, or enforce safety brakes across providers usually requires stitching together half a dozen scripts.

**VectoCode puts one quiet, local-first coding workbench on your own machine.** Nothing is hosted in the cloud, Docker is never required, and VectoCode never bundles or proxies someone else's AI subscription. Plug in the official AI coding tools you already pay for, your own API keys, or offline local models, and move from a quick chat to a multi-agent team working inside clean Git folder copies.

| Common Pain Point | Without VectoCode | With VectoCode |
| :--- | :--- | :--- |
| **Vendor lock-in** | Stuck switching windows between Claude Code, Codex, Antigravity, and local models | One neutral workbench driving unmodified local CLIs, API keys, or localhost models |
| **Agents stepping on files** | Parallel tasks overwrite the same working directory and break builds | **Isolated Git worktrees** with `.worktreeinclude`, folder leases, and one-click checkpoints |
| **Leaked keys in terminals** | `.env` tokens spill into logs, diffs, or agent chat transcripts | OS Keychain Vault (`keyring`) plus live masking across PTY terminals, diffs, and previews |
| **Blind code-review walls** | Scroll raw diffs manually or copy-paste line numbers back to the chat | Highlight any chat line, code block, or diff hunk, drop numbered pins on live previews, and batch **Send N comments** |
| **Desks &amp; waiting** | Glued to your terminal while agents work or wait for permission | Full-duplex live voice readout + token-paired **Phone Companion** for `Needs OK` approvals |

---

## How It Works

### 1. Three work modes

* **VectoSpark** runs one model in the current working copy. Choose Spark with `/spark` or `/quick`.
* **VectoConduct** coordinates a task in one working copy. Use `/conduct` or `/orchestrator` to adapt as needed. For a planner followed by a builder, use `/flow`. Choose `/path` to review the plan on screen before execution.
* **VectoFleet** coordinates separate assignments. Use `/fleet` to prepare a goal, check the workers, models, folders and limits, then approve the team. Each worker has a separate working copy. Check the integrated result separately. The earlier `/hive` and `/swarm` commands can post a team brief. Posting a brief never starts workers.

The saved mode IDs remain `Quick`, `Orchestrator`, `VectoFlow` and `VectoHive`. Conduct has two strategies, which is why three desktop choices use four saved IDs.

**Checks** cover lint, build, tests, UI and UX in every mode. VectoCode records which checks apply to the current revision, whether they ran and what still needs attention. Review project scripts before running them. A UX assessment records a human decision. Optional **Independent review** uses a separately confirmed reviewer and can require additional model usage.

**Plan only** is a permission setting available alongside Careful, Balanced and Full Auto. Choose it with `/shield Plan only`. The configuration stores Plan only as `Plan` and Careful as `Guarded`.

### 2. Core Workbench Capabilities

| Capability | What It Gives You |
| :--- | :--- |
| **5-Tier Settings &amp; 36 Slash Commands** | Managed defaults, global user config, project config, local overrides, and CLI flags with live precedence badges plus all `36` commands (`/spark`, `/conduct`, `/fleet`, `/plan`, `/compact`, `/autocompact`, `/shield`, `/usage`, `/doctor`, `/voice`, and more). |
| **Safe Local Checkpoints** | Plain-English Git isolation with `.worktreeinclude`, shared dependency links, setup/cleanup hooks, hunk-level staging/reverting, and clean undo checkpoints. |
| **Interactive Visual Review** | In **Review**, choose **Add a review copy** for a file, or **Open review board** for an existing item. Jump to a page, pin a comment, compare versions and send selected notes to the active chat. HTML previews, images, local video and audio also support review. |
| **Live Voice** | Ask for a workspace briefing, address specific projects or tasks, and review a plan before applying it. Keep the call and transcript in the original chat. Connect Gemini Live, OpenAI Realtime, xAI Realtime or local Whisper with Kokoro or Piper. |
| **Native Desktop + Phone Companion** | Single-file Tauri v2 desktop wrapper around the local engine with native OS folder picker, optional background tray, keep-awake toggle, and paired mobile steering at `/?view=companion`. |

---

### Dictate and hear replies without a speech key

Open **Settings → Voice → Local speech** and choose **Local packs**. Install **Whisper** for dictation. To hear a completed answer after a dictated message, install **Kokoro** and enable **Read replies aloud after dictation**. Existing local server users can keep their Whisper and Piper setup. Dictation and playback run locally. Sending a message still shares its text with the selected chat model.

Pack installation requires standard 64-bit CPython 3.10–3.14 on the system PATH, or 3.11–3.14 on Windows ARM64. The two downloads together are at most 292 MB. Allow 650 MiB free during installation. **Verify** checks the files and tests the engine offline. See [the local speech guide](docs/LOCAL-TOOLS.md#speech-packs) for supported languages and licensing.

### Review a long document

Import a PDF, Word DOCX, PowerPoint PPTX, ODT or ODP file up to 24 MiB. Enter a page or slide number to jump straight there, including beyond page 30. VectoCode stores a review copy while preserving the original. [Isolated page conversion](docs/LOCAL-TOOLS.md#document-and-slide-previews) needs Linux tools or an existing Windows WSL 2 environment. On other systems, import page images. Markdown and plain text open directly.

### Direct multiple tasks by voice

1. Start a call from an open chat and ask “What’s blocked, and what’s running across my projects?”
2. Name each destination. For example, “Tell task Checkout in project Store to check retries and tell task Guide in project Docs to verify links.” Choose an exact match if more than one task has the same name.
3. Say “Change step two to check local anchors” or “Undo that edit.” Use **Recheck plan** and then **Apply** on screen. Each task uses its own working copy, model and permissions. Provider calls may use quota. Requests that need human review stay pending.
4. Say “Read progress” or “Go back to my chat.” A queued update reaches the next eligible step. A single-pass provider may already be processing its input. Ending the call leaves running tasks alone.

A briefing counts projects with accessible conversations. It reads up to three priorities and lists up to 20 tasks. You can address another task directly by name. A review holds up to four instructions and expires after two minutes. A provider must supply a final input transcript for spoken workspace commands. Typed voice commands use the same dispatcher. Check the workbench for confirmed results.

In **Changes**, the working copy and refresh controls share the top row with **More actions**. Use **Save checkpoint** above the file list. Select a checkpoint for **Restore**. Open section actions to comment, stage or unstage, or review a discard. Setup, push and recovery require explicit confirmation.

## Bring Your Own AI and Compliance Boundaries

VectoCode is built to respect every AI provider's terms and your privacy from commit 1:

| Connection Type | How VectoCode Connects | Token &amp; Compliance Boundary |
| :--- | :--- | :--- |
| **Claude Code (`claude`)** | Spawns the user's unmodified local `claude` CLI directly (`claude -p --output-format stream-json`), stripping conflicting API key env vars. | **Never reads `~/.claude/` OAuth tokens** or proxies consumer subscriptions. Intended for individual local use with your own signed-in CLI; use an API key under Anthropic's Commercial Terms for commercial or unattended automated workloads. |
| **OpenAI Codex (`codex`)** | Spawns the user's unmodified local `codex exec --json` CLI and reads passive local Codex session rollout logs for quota display. | Uses only the official `codex` binary and local session files; never scrapes ChatGPT web sessions or shares credentials. |
| **Google Antigravity (`agy`)** | Spawns the user's unmodified local `agy --print=... --output-format stream-json` CLI and `agy usage --json` (cached). | Invokes only the official `agy` binary locally; never copies or extracts OAuth credential files and avoids background tight-polling loops. |
| **Local Models &amp; API Keys** | Probes loopback-only OpenAI-compatible servers (`127.0.0.1` Ollama, LM Studio, llama.cpp, vLLM) and stores optional BYOK/voice keys in your OS Keychain. | Loopback SSRF enforcement blocks remote SSRF; plaintext secrets never touch `.env`, settings JSON, or GET responses. |

---

## Download vs. Build From Source

### What Users Download

| Platform | What You Get | Notes |
| :--- | :--- | :--- |
| **Windows (x64)** | Standalone **`vectocode-desktop.exe`** (from Releases when published) or build from source below | True single-file Windows app (embeds both the web UI and the WebView2 loader DLL). Unsigned open-source builds trigger Windows SmartScreen once: click **More info → Run anyway**. |
| **macOS (Apple Silicon / Intel)** | **Download the source repository and compile natively on your Mac** *(until signed `.dmg` releases are added)* | macOS `.app`/`.dmg` bundles **cannot** be cross-compiled from Windows because Tauri requires Apple's macOS/Xcode SDK. The Rust &amp; Tauri codebase already supports macOS Keychain (`apple-native`) and AppleScript folder pickers—simply build it on a Mac (see below). |
| **Linux** | Build the native desktop app or run **`vectocode-server`** locally | The desktop app uses WebKitGTK. The server opens the full workbench in your browser at `http://127.0.0.1:4177`. |

### Option 1: Let Your AI Harness Build It for You (macOS, Windows, or Linux)

Paste this prompt into **Claude Code**, **OpenAI Codex**, or **Google Antigravity** on your machine to build and launch VectoCode:

```text
Clone https://github.com/robbendana/vectocode into ~/vectocode (or C:\Tools\vectocode on Windows), read the build prerequisites in README.md for my OS, build the UI with npm --prefix ui install && npm --prefix ui run build, run cargo test --workspace, and launch VectoCode Desktop (cargo run --release -p vectocode-desktop).
```

### Option 2: Build Manually From Source

#### Prerequisites

* **Rust** (stable toolchain; on **macOS**, install Apple Xcode Command Line Tools via `xcode-select --install`; on **Windows**, install either MSVC C++ Build Tools or the GNU toolchain with MSYS2 MinGW `gcc`)
* **Node.js 22+** and **npm**
* **Git**
* **Optional Provider CLIs:** Sign into `claude`, `codex`, or `agy` locally (or start Ollama / LM Studio on localhost)

On Debian 13 or Ubuntu 24.04, install the Linux build tools and D-Bus headers for the server:

```bash
sudo apt install build-essential pkg-config libdbus-1-dev
```

For the native desktop app and the full workspace test suite, also install the desktop libraries:

```bash
sudo apt install libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev librsvg2-dev
```

<details open>
<summary><b>macOS / Linux Build &amp; Launch Commands</b></summary>

```bash
git clone https://github.com/robbendana/vectocode.git
cd vectocode

# 1. Build the Web UI bundle
npm --prefix ui install
npm --prefix ui run build

# 2a. Launch the Native Desktop App (Tauri v2)
cargo run --release -p vectocode-desktop

# 2b. Or build a macOS .app / .dmg bundle on your Mac (with Tauri CLI installed)
# cargo install tauri-cli
# cargo tauri build

# 3. Or run the local browser engine directly on http://127.0.0.1:4177
cargo run --release -p vectocode-server
```

</details>

<details>
<summary><b>Windows (PowerShell) Build &amp; Launch Commands</b></summary>

```powershell
git clone https://github.com/robbendana/vectocode.git
cd vectocode

# 1. Build the Web UI bundle (use npm.cmd if PowerShell execution policy blocks npm.ps1)
npm.cmd --prefix ui install
npm.cmd --prefix ui run build

# 2. Build standalone single-file Windows desktop & server executables
#    (If using MSYS2 MinGW GNU toolchain: cargo +stable-x86_64-pc-windows-gnu build --release --workspace)
cargo build --release --workspace

# 3. Launch the standalone desktop app
.\target\release\vectocode-desktop.exe
```

Override the local port with `VECTOCODE_PORT` and the data folder with `VECTOCODE_DATA_DIR`.

</details>

---

## Background coordination

Use `/agents` in an existing conversation for run details, available model IDs and command examples. `/agents auto` selects an eligible connection from your list for one task. `/agents plan` can send a plan from one provider to a builder on another. Both require recent five-hour and weekly usage readings. Ordinary model selection stays manual. [Command syntax, recovery and Git checks](docs/API-CONTRACT.md#background-coordination)

## Automated Verification

```bash
cargo test --workspace
node tests/parity-check.mjs
node tests/phase2-review-check.mjs
node tests/phase3-voice-check.mjs
node tests/phase4-e2e-check.mjs
node tests/phase5-hardening-check.mjs --local-only
node tests/visual-check.mjs
```

The Phase 5 check needs release builds of the desktop and server. Omitting `--local-only` also calls a signed-in CLI and can use provider allowance. On POSIX systems, `python3 tests/engine-recovery.py target/release/vectocode-server` exercises restart, task isolation, usage routing, and cross-provider work using temporary local CLI fixtures.

<details>
<summary>Repository Layout</summary>

| Path | Contents |
| :--- | :--- |
| `crates/vectocode-core/` | Local SQLite DB + additive migrations, 5-tier settings, OS Keychain vault &amp; masker, Git worktrees/checkpoints, 36 slash commands, CLI streaming adapters, quota tracker, review engine, voice bridge, schedules, and PTY shell |
| `crates/vectocode-server/` | Axum local HTTP &amp; WebSocket server (`127.0.0.1` loopback), terminal/events/voice WS bridges, and embedded static UI serving |
| `crates/vectocode-desktop/` | Tauri v2 desktop wrapper, embedded `ui/dist` extraction, Windows standalone WebView2 loader stub, single-instance focus handoff, tray menu, and native OS folder picker |
| `ui/` | Lean TypeScript + Vite + xterm workbench UI (`Desktop`, `Mobile`, and `Phone Companion` views) |
| `docs/` | `API-CONTRACT.md`, `PARITY-SCHEMA.json`, `ROADMAP-CHECKLIST.md`, `STATUS.md`, and brand assets in `docs/assets/` |
| `tests/` | Contract parity, Phase 2–5 integration checks, standalone single-file desktop check, public-safety scanner, and headless Edge visual suite |

</details>

---

## The Vecto Open-Source Suite

VectoCode belongs to an ecosystem of free, MIT-licensed developer tools built around local control and bring-your-own AI intelligence with zero vendor markups:

| Tool | What It Does | Link |
| :--- | :--- | :--- |
| **VectoSpec** | Express and Full Mode AI build guardrails, four human checkpoints, plus portable `AGENTS.md` / `docs/STATUS.md` memory across AI coding tools | [github.com/robbendana/vectospec](https://github.com/robbendana/vectospec) |
| **VectoCheck** | Zero-dependency rule checker plus self-hosted **Allow / Ask Human / Block** MCP safety gateway with tamper-evident audit logs | [github.com/robbendana/vectocheck](https://github.com/robbendana/vectocheck) · [vectocheck.vercel.app](https://vectocheck.vercel.app) |
| **VectoCode** *(This Repo)* | Local-first AI coding workbench in Rust and Tauri v2 for your own `claude`, `codex`, and `agy` CLIs, API keys, or local models | Standalone Repo |

---

## Brand Kit and License

The [brand kit](BRAND.md) includes the Platinum mark, colors and usage guidelines.

| Asset | Vector | Other formats |
| :--- | :--- | :--- |
| App icon | [SVG](docs/assets/vectocode-logo.svg) | [1024 px PNG](docs/assets/vectocode-logo.png) |
| VectoCode wordmark | [On dark](docs/assets/vectocode-on-dark.svg) · [On light](docs/assets/vectocode-on-light.svg) | [Banner](docs/assets/vectocode-hero.png) |
| Desktop icons | [Compact mark](docs/assets/vectocode-compact.svg) | [ICO, ICNS and PNG](crates/vectocode-desktop/icons) |

Released under the [MIT License](LICENSE). Copyright © 2026 Roberto J. Bendana.

Please credit shared visuals with the following line.

```text
VectoCode by Roberto J. Bendana | https://github.com/robbendana/vectocode (MIT License)
```
