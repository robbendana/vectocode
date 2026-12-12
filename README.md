<p align="center">
  <img src="docs/assets/vectocode-hero.png" alt="VectoCode: Local-First Multi-Agent AI Coding App supporting Claude Code, Codex, Antigravity, API Keys, Local Models, Orchestration Swarms, and Live Voice" width="760">
</p>

<p align="center">
  <img src="docs/assets/vectocode-logo.png" alt="VectoCode Logo" width="56" height="56">
</p>

<h1 align="center">VectoCode</h1>

<p align="center">
  <strong>An open-source, local-first AI coding workbench built in Rust and Tauri v2.</strong><br>
  Bring your own signed-in Claude Code, Codex, or Antigravity binaries, API keys, or local models with isolated Git worktrees, visual review, and live voice.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-F59E0B?style=flat-square" alt="MIT License"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/core-Rust_%2B_Tauri_v2-161E2E?style=flat-square" alt="Rust and Tauri v2"></a>
  <a href="#bring-your-own-ai-and-compliance-boundaries"><img src="https://img.shields.io/badge/BYOA-Claude_%C2%B7_Codex_%C2%B7_Antigravity_%C2%B7_Local-38BDF8?style=flat-square" alt="Bring Your Own AI"></a>
  <a href="#download-vs-build-from-source-windows-and-macos"><img src="https://img.shields.io/badge/platforms-Windows_%C2%B7_macOS_(Source)-10B981?style=flat-square" alt="Windows and macOS"></a>
</p>

<p align="center">
  <a href="#in-plain-english">In Plain English</a> ·
  <a href="#how-it-works">How It Works</a> ·
  <a href="#bring-your-own-ai-and-compliance-boundaries">Providers &amp; Policies</a> ·
  <a href="#download-vs-build-from-source-windows-and-macos">Download &amp; Setup</a> ·
  <a href="#automated-verification">Verification</a> ·
  <a href="#the-vecto-open-source-suite">Vecto Suite</a> ·
  <a href="#brand-kit-and-license">Brand Kit</a>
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

### 1. Three Execution Gears (`Quick` · `VectoFlow` · `VectoHive`)

* **Quick:** Single-pass streaming directly in your active folder or isolated worktree with live tool cards and instant cancellation.
* **VectoFlow:** Two-stage **Planner → Builder** workflow that reviews scope before writing code in an isolated worktree.
* **VectoHive:** Multi-AI team orchestration where workers claim disjoint folder leases, write updates to a shared board, and pass an independent verifier check before landing changes.

### 2. Core Workbench Capabilities

| Capability | What It Gives You |
| :--- | :--- |
| **5-Tier Settings &amp; 35 Slash Commands** | Managed defaults, global user config, project config, local overrides, and CLI flags with live precedence badges plus all `35` commands (`/quick`, `/flow`, `/hive`, `/plan`, `/compact`, `/autocompact`, `/shield`, `/usage`, `/doctor`, `/voice`, and more). |
| **Safe Local Checkpoints** | Plain-English Git isolation with `.worktreeinclude`, shared dependency links, setup/cleanup hooks, hunk-level staging/reverting, and clean undo checkpoints. |
| **Interactive Visual Review** | Sandboxed Desktop (`1440×900`) &amp; Mobile (`390×844`) HTML previews, numbered visual pin bubbles, zero-cap local Range video/audio inspection, isolated `/browser` profile sessions, and `Approve / Request Changes / Reject` decisions. |
| **Live Voice Command Center** | Cross-project spoken briefing (`Needs OK`, active work, and plan quota pacing) via `Gemini Live`, `OpenAI Realtime`, `xAI Realtime`, or `$0` local **Whisper + Piper** over 24 kHz PCM WebSockets with Safety Shield gating. |
| **Native Desktop + Phone Companion** | Single-file Tauri v2 desktop wrapper around the local engine with native OS folder picker, optional background tray, keep-awake toggle, and paired mobile steering at `/?view=companion`. |

---

## Bring Your Own AI and Compliance Boundaries

VectoCode is built to respect every AI provider's terms and your privacy from commit 1:

| Connection Type | How VectoCode Connects | Token &amp; Compliance Boundary |
| :--- | :--- | :--- |
| **Claude Code (`claude`)** | Spawns the user's unmodified local `claude` CLI directly (`claude -p --output-format stream-json`), stripping conflicting API key env vars. | **Never reads `~/.claude/` OAuth tokens** or proxies consumer subscriptions. Intended for individual local use with your own signed-in CLI; use an API key under Anthropic's Commercial Terms for commercial or unattended automated workloads. |
| **OpenAI Codex (`codex`)** | Spawns the user's unmodified local `codex exec --json` CLI and reads passive local Codex session rollout logs for quota display. | Uses only the official `codex` binary and local session files; never scrapes ChatGPT web sessions or shares credentials. |
| **Google Antigravity (`agy`)** | Spawns the user's unmodified local `agy --print=... --output-format stream-json` CLI and `agy usage --json` (cached). | Invokes only the official `agy` binary locally; never copies or extracts OAuth credential files and avoids background tight-polling loops. |
| **Local Models &amp; API Keys** | Probes loopback-only OpenAI-compatible servers (`127.0.0.1` Ollama, LM Studio, llama.cpp, vLLM) and stores optional BYOK/voice keys in your OS Keychain. | Loopback SSRF enforcement blocks remote SSRF; plaintext secrets never touch `.env`, settings JSON, or GET responses. |

---

## Download vs. Build From Source (Windows and macOS)

### What Users Download

| Platform | What You Get | Notes |
| :--- | :--- | :--- |
| **Windows (x64)** | Standalone **`vectocode-desktop.exe`** (from Releases when published) or build from source below | True single-file Windows app (embeds both the web UI and the WebView2 loader DLL). Unsigned open-source builds trigger Windows SmartScreen once: click **More info → Run anyway**. |
| **macOS (Apple Silicon / Intel)** | **Download the source repository and compile natively on your Mac** *(until signed `.dmg` releases are added)* | macOS `.app`/`.dmg` bundles **cannot** be cross-compiled from Windows because Tauri requires Apple's macOS/Xcode SDK. The Rust &amp; Tauri codebase already supports macOS Keychain (`apple-native`) and AppleScript folder pickers—simply build it on a Mac (see below). |
| **Browser / Linux** | Run **`vectocode-server`** locally and open `http://127.0.0.1:4177` | Full workbench UI in Chrome, Edge, Safari, or Firefox on Windows, macOS, and Linux. |

### Option 1: Let Your AI Harness Build It for You (macOS, Windows, or Linux)

**No manual build juggling needed:** paste this single prompt into **Claude Code**, **OpenAI Codex**, or **Google Antigravity** on your Mac or Windows machine, and your AI harness will clone VectoCode, check your local toolchain, build the web UI and desktop app, and launch it for you:

```text
Clone https://github.com/robbendana/vectocode into ~/vectocode (or C:\Tools\vectocode on Windows), read README.md, verify Node.js 22+, Git, and Rust (plus Xcode Command Line Tools on macOS or MinGW/MSVC on Windows), build the UI with npm --prefix ui install && npm --prefix ui run build, run cargo test --workspace, and launch VectoCode Desktop (cargo run --release -p vectocode-desktop) for my OS.
```

### Option 2: Build Manually From Source

#### Prerequisites

* **Rust** (stable toolchain; on **macOS**, install Apple Xcode Command Line Tools via `xcode-select --install`; on **Windows**, install either MSVC C++ Build Tools or the GNU toolchain with MSYS2 MinGW `gcc`)
* **Node.js 22+** and **npm**
* **Git**
* **Optional Provider CLIs:** Sign into `claude`, `codex`, or `agy` locally (or start Ollama / LM Studio on localhost)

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

## Automated Verification

```bash
cargo test --workspace
node tests/parity-check.mjs
node tests/phase2-review-check.mjs
node tests/phase3-voice-check.mjs
node tests/phase4-e2e-check.mjs
node tests/phase5-hardening-check.mjs
node tests/visual-check.mjs
```

<details>
<summary>Repository Layout</summary>

| Path | Contents |
| :--- | :--- |
| `crates/vectocode-core/` | Local SQLite DB + additive migrations, 5-tier settings, OS Keychain vault &amp; masker, Git worktrees/checkpoints, 35 slash commands, CLI streaming adapters, quota tracker, review engine, voice bridge, schedules, and PTY shell |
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

Official VectoCode Pulse Monolith logos, hero banners, color hex values, and attribution rules live in [`BRAND.md`](BRAND.md) and [`docs/assets/`](docs/assets):

| Asset | SVG | PNG / Binary |
| :--- | :---: | :---: |
| **Pulse Monolith App Icon** | [`vectocode-logo.svg`](docs/assets/vectocode-logo.svg) | [`vectocode-logo.png`](docs/assets/vectocode-logo.png) |
| **Hero Architecture Card** | · | [`vectocode-hero.png`](docs/assets/vectocode-hero.png) |
| **Desktop Bundle Icons** | · | [`icon.ico` · `icon.icns` · `icon.png`](crates/vectocode-desktop/icons) |

Released under the [MIT License](LICENSE) (Copyright © 2026 Roberto J. Bendana). When sharing VectoCode visuals, include: `VectoCode by Roberto J. Bendana | https://github.com/robbendana/vectocode (MIT License)`.
