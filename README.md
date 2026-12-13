<p align="center">
  <a href="docs/assets/readme/vectocode-cover.png"><img src="docs/assets/readme/vectocode-cover.png" width="880" alt="VectoCode. One conversation. Your AI coding team. The Night Atlas star guide runs beside the chat that built it."></a>
</p>

<h1 align="center">VectoCode</h1>

<p align="center">
  <strong>Talk to your projects. See what changed. Send a fix back to the chat that made it.</strong>
</p>

<p align="center">
  An open-source coding workbench that runs on your computer.<br>
  Bring Claude Code, Codex, Antigravity, an API key or a local model.
</p>

<p align="center">
  <a href="LICENSE"><img src="docs/assets/readme/badge-license.svg" alt="MIT license"></a>
  <a href="#get-started"><img src="docs/assets/readme/badge-desktop.svg" alt="Desktop preview"></a>
  <a href="#connect-a-model"><img src="docs/assets/readme/badge-models.svg" alt="Local and hosted models"></a>
  <a href="#live-voice"><img src="docs/assets/readme/badge-voice.svg" alt="English and Spanish speech options"></a>
</p>

<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="#a-tour-of-the-workbench">Tour</a> ·
  <a href="#live-voice">Live Voice</a> ·
  <a href="#three-ways-to-work">Work modes</a> ·
  <a href="#code-review-and-security">Review &amp; Security</a> ·
  <a href="#guides-and-source-code">Guides</a> ·
  <a href="#brand-kit">Brand kit</a>
</p>

---

## A tour of the workbench

Imagine building a pocket guide to the stars for a camping trip. There's no signal at the campsite. You want to open the guide offline, find Orion and turn off the labels to see if you can still spot it.

> Make a star guide I can use at night without a signal. Start with Orion.

<p align="center">
  <a href="docs/assets/readme/workbench.png"><img src="docs/assets/readme/workbench.png" width="920" alt="The Night Atlas project is selected on the left. The middle chat explains how to find Orion. Two tabs are open in the Browser on the right, with the guide lines turned on."></a>
  <br>
  <em>Open any screenshot at full size. These are real workbench views with sample projects, conversations, calls and review records. The browser is running the included Night Atlas page.</em>
</p>

**Keep the idea, the conversation and the result together.** Pick a project on the left. Ask for a change in the middle. Try it in the browser on the right. Open **+ New tab** to compare a second page without losing the first one.

Now imagine the three stars in Orion’s Belt are hard to see. How do you explain exactly which ones you mean?

### Point to what you want changed

In **Review**, add a review copy of the screenshot. Choose **Place pin**, point to the stars and write a note. Dark numbered pins with a white rim stay visible over bright and dark images. Save it privately, then send the notes you want the model to act on. The pin stays with the version you reviewed.

<p align="center">
  <a href="docs/assets/readme/review-board.png"><img src="docs/assets/readme/review-board.png" width="840" alt="Review board showing a numbered pin over Orion’s Belt and a private note asking for three brighter stars."></a>
  <br>
  <em>“Help me find Orion’s Belt. Could you make these three stars a little brighter?”</em>
</p>

You can also comment on a line of code, a passage, a document page or a moment in a recording. The [Review board](docs/DESKTOP-FIELD-GUIDE.md#mark-a-detail-on-an-image) is for feedback on something you can see or hear. [Code Review and Security](#code-review-and-security) check the project behind it.

### Try the guide yourself

The [Night Atlas example](docs/examples/night-atlas.html) is one self-contained HTML file. On GitHub, choose **Download raw file** and open it in a browser. Turn off **Guide lines**. The names and lines disappear while the stars stay in place. It’s an illustration, so it works without location access, a network connection or a model.

<details>
<summary>Run this example in VectoCode’s browser</summary>

After [building the workbench](#get-started), open the repository as a project. If you have Python 3, run this from the repository root in a separate terminal. It serves only the example folder on your computer.

```sh
python3 -m http.server 3000 --bind 127.0.0.1 --directory docs/examples
```

On Windows you can use `py -3` in place of `python3`. Open **Browser** in VectoCode and enter `http://127.0.0.1:3000/night-atlas.html`. The built-in browser uses a local installation of Chrome, Chromium or Edge. Stop the example server with Ctrl+C.

For a first change, ask “In `docs/examples/night-atlas.html`, make only the three belt stars brighter. Keep the guide switch working.” Refresh, toggle the switch and inspect the edit in **Changes**.

</details>

## Live Voice

Ask about three projects in the middle of a task. Give two of them new instructions. Come back to the first conversation with your draft still there.

> “What’s running, and what needs me?”<br>
> “Check that Night Atlas opens offline on a phone. In Field Notes, write a short guide to finding Orion’s Belt.”<br>
> “Actually, make the guide just three sentences.”

<p align="center">
  <a href="docs/assets/readme/vectocode-voice-flow.png"><img src="docs/assets/readme/vectocode-voice-flow.png" width="840" alt="The live model turns a spoken request into a plan for approval. Two separate chats work on Night Atlas and Field Notes. The workbench returns each job’s status."></a>
</p>

The **live model** follows the conversation. Each **working model** handles its own assignment. When you ask for progress, the live model can request fresh status from the workbench, including which jobs are running or waiting for you.

1. In **Settings → Voice**, connect Gemini Live, OpenAI Realtime or xAI Realtime with your own key. Enable **Coordinate the workspace** for that provider.
2. Start a call with the waveform beside Send. Ask for an update or name the projects you want to work on.
3. Check the chat, model and permissions for each step. Edit or discard the plan, or choose **Apply** on the desktop. A changed plan needs a fresh decision.

<p align="center">
  <a href="docs/assets/readme/voice.png"><img src="docs/assets/readme/voice.png" width="900" alt="Live Voice with a two-step plan waiting for approval. One step goes to Draw Orion in Night Atlas and another to Write the field guide in Field Notes."></a>
  <br>
  <em>Two assignments ready for review. Neither job has started yet.</em>
</p>

You can prepare up to eight assignments, open a chat, request a local check or change an idle chat’s model and work mode. To create a project folder, choose its parent on your computer and confirm the destination. **Interrupt** quiets the voice. Stopping a running job is a separate action.

**What leaves your computer?** A live provider receives audio. Workspace coordination also shares information such as project names, model choices and progress. A status request excludes draft text, file contents and full chat histories. Mute the microphone for private conversations. [Supported actions and limits](docs/DESKTOP-REVIEWS.md#one-live-conversation)

<details>
<summary>Prefer to dictate or listen locally?</summary>

In **Settings → Voice → Local speech**, select **Local packs**. Use **Whisper** to turn speech into an editable draft. Choose **Kokoro** for US English, **Kitten** for a smaller English download or **Piper** for Mexican Spanish. The speaker below a finished reply reads it aloud.

The local reader can stay ready for up to five idle minutes to shorten the next start. Speed depends on your computer. These optional packs require a supported 64-bit Python installation. After setup, dictation and playback can run offline. Sending the draft shares its text with your selected chat model. [Downloads, licenses and verification](docs/LOCAL-TOOLS.md#speech-packs)

</details>

## Three ways to work

<p align="center">
  <a href="docs/assets/readme/vectocode-modes.png"><img src="docs/assets/readme/vectocode-modes.png" width="840" alt="Spark uses one model. Conduct coordinates steps in one working copy. Fleet splits work across separate copies and brings the results together for review."></a>
</p>

**VectoSpark · `/spark`**<br>
“Make the stars brighter.” One model works in the current folder.

**VectoConduct · `/conduct`**<br>
“Plan a night mode, build it and check it.” The work happens in one copy of the project. Choose `/path` to review the plan first or `/flow` for a planner followed by a builder.

**VectoFleet · `/fleet`**<br>
“Work on the guide, tests and docs at the same time.” Review the proposed team, models, limits and folders. Once approved, each worker gets a separate Git working copy. Check the combined result before merging.

**Start small.** Choose **Plan only** if you want to see a proposal first. Work mode controls how a task is organized. Permissions control what the tools may do. Before an experiment, open **Changes → Save checkpoint** so you have a place to return to.

## Code Review and Security

Start in the chat that owns the work. Pick **Code Review → Review changes** or **Security → Start scan**. Each opens a dedicated workspace. Both start with local checks that use **zero model tokens**. A second opinion from a model is optional.

### Code Review

**What changed, what could break and what should I test?** Check your edits for things like a disabled test or unfinished merge. Open **History** to revisit a check. With GitHub connected, browse pull requests, inspect changed files, read comments and see which checks ran. The inbox is read-only.

<p align="center">
  <a href="docs/assets/readme/code-review.png"><img src="docs/assets/readme/code-review.png" width="880" alt="Light theme Code Review workspace with a sample pull request to hide star labels and tabs for Overview, Files, Comments and Checks."></a>
  <br>
  <em>A pull request is a proposed change. Here, two checks passed. You can still open the files to see exactly what changed.</em>
</p>

### Security

**What needs attention before I share this project?** Choose the project, working copy and scope. Check recent changes, a commit, a folder or project files. **Scans** keeps the history. **Findings** shows open, reviewed and dismissed items. **Repositories** lets you switch projects.

<p align="center">
  <a href="docs/assets/readme/security.png"><img src="docs/assets/readme/security.png" width="880" alt="Security shows a sample preview server that may be reachable from another computer, the file and line, coverage and the Fix in chat action."></a>
  <br>
  <em>The example scan checked 12 files and skipped two. Open Coverage and limits to see what the scan missed.</em>
</p>

[See the scan setup](docs/assets/readme/new-scan.png) · [See a disabled test in Code Review](docs/assets/readme/review-fix.png)

### Fix in chat

<p align="center">
  <a href="docs/assets/readme/vectocode-fix-flow.png"><img src="docs/assets/readme/vectocode-fix-flow.png" width="840" alt="A Code Review or Security finding goes to the original chat through Fix in chat. After the model edits the files, test the new version."></a>
</p>

Open a finding and check the chat name and file location. **Fix in chat** sends a repair request to that exact chat, keeping your unsent draft separate. If the file changed, the chat is busy or the original destination can’t be verified, run a fresh check. After the model finishes, review the edits and rerun the relevant tests.

### VectoCheck built in

- **Project rules.** Open **Code Review → Rules** to see local `.vectocheck/*.air` rules. Verification after agent edits can identify a counterexample or tell you when the result is inconclusive. A valid rule still needs a test showing the application follows it.
- **Tool guard.** In **Security**, preview the policy before turning it on. For supported built-in browser and computer requests, it can allow the normal permission checks to continue, ask you for a decision or block the action. It starts off. Both the verifier and guard run locally without model tokens.

<details>
<summary>What do the checks cover, and what does a reviewer receive?</summary>

The recent changes check reads added lines in tracked files. A project scan also includes eligible untracked files. The standard scan considers up to 500 candidates and 8 MiB. Deep scan raises those limits to 3,000 and 32 MiB. Binary, protected, unreadable and oversized files can be skipped. A clear result only describes the files and patterns checked. Keep running tests and checking dependencies.

If you request a model opinion, Code Review can send masked file names and parts of the changes. Security sends warning categories and counts. Both can include your extra instructions. Masking can miss secrets. Check your inputs before sharing them. A model review or a repair can use your plan.

[Scope, history, supported tools and privacy](docs/DESKTOP-REVIEWS.md#what-the-workbench-actually-checks) · [Native VectoCheck integration](crates/vectocode-core/src/vectocheck.rs)

</details>

## Files and conversations

| When you want to… | Try this |
| --- | --- |
| Give the model a reference | Drop a file, paste a screenshot or choose **+ → Add files or screenshots**. Select an image to enlarge it, draw a note or extract its text. |
| Send a long brief | Paste more than 4,000 characters. The composer attaches a text, Markdown or HTML file so you have room to write your request. |
| Get a file back | Ask “Bring me the HTML page we made.” Open the returned project link in the conversation. Choose **Save a copy** for another location, including for videos, archives, installers and APKs. Saving never launches the file. |
| Revisit a decision | Use the timeline on the left of a long chat. Jump to the first message, skim between turns or return to the latest output. Follow in-app links to a specific message, review or template. |
| Keep a second app in view | Tile the desktop window beside it. Switch between the conversation and its tools at narrow widths. Your draft stays in place. |
| Return to old work | Go to **Settings → General → Archived chats**. Search by project, chat or working copy and restore the conversation. |

<details>
<summary>Supported documents, images, audio and video</summary>

| Material | What you can share in chat |
| --- | --- |
| Text, code, logs, diffs, CSV, TSV, JSON, Markdown and HTML | An editable request alongside text snapshots |
| PDF, EPUB, DOCX, PPTX, XLSX, ODT, ODP and ODS | Extracted text. Export Google Docs, Slides, Sheets or older Office files to one of these formats first. |
| Scanned PDFs and image-only PowerPoint slides | Local English and Spanish text recognition on up to 25 images per import worker. Check names and numbers. |
| PNG, JPEG, WebP and GIF | Up to four reviewed still images for a supported model. You can mark up the copy before sending. |
| WAV, MP3, M4A, FLAC, OGG, MP4, MOV, WebM and MKV | Up to five minutes of timed speech when the audio can be decoded and local Whisper is ready. For a visual detail, attach a frame. |

For page layout and slide comments, create a review copy. Page rendering uses [optional local conversion tools](docs/LOCAL-TOOLS.md#document-and-slide-previews). Sending an attachment shares the reviewed content with the selected model. [Format limits, previews and delivery](docs/THREAD-DISPLAY.md#attachments-and-delivery)

</details>

## Get started

**This branch is a desktop preview.** Build from source for the features shown here. You can try the [star guide](docs/examples/night-atlas.html) on its own first. VectoCode runs locally without Docker or a hosted VectoCode account.

### Build the desktop app

Install [Git](https://git-scm.com/downloads), [stable Rust](https://rustup.rs/) and [Node.js](https://nodejs.org/) 22.12 or newer with npm. Then prepare your platform.

| System | What you need |
| --- | --- |
| Windows | Visual Studio Build Tools with Desktop development with C++, the Windows SDK, WebView2 and the Rust MSVC toolchain. Use `npm.cmd` in PowerShell if needed. |
| macOS | Xcode Command Line Tools. Run `xcode-select --install` and build on the Mac. |
| Linux | WebKitGTK, GTK and development headers. See the package list below. |

<details>
<summary>Linux packages for Debian 13 and Ubuntu 24.04</summary>

```sh
sudo apt update
sudo apt install build-essential pkg-config libdbus-1-dev libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev librsvg2-dev
```

</details>

From a terminal, clone the **workbench branch** into a new folder. If you already have this branch checked out, start with the npm commands at the repository root.

```sh
git clone --branch backup/vectocode-workbench-2026-12-12 https://github.com/robbendana/vectocode.git
cd vectocode
npm --prefix ui ci
npm --prefix ui run build
cargo run --locked --release -p vectocode-desktop
```

On first launch, choose **Set up later** to skip speech downloads. Connect one model, open a project folder and start a chat. Try “Tell me what this project does and how to try it. Leave the files unchanged.”

<details>
<summary>Use the local server or build a Debian package</summary>

After building the UI, you can run the local server separately.

```sh
cargo run --locked --release -p vectocode-server
```

Open `http://127.0.0.1:4177` on the same computer. Set `VECTOCODE_PORT` to change the port or `VECTOCODE_DATA_DIR` for a separate profile. Some native features, including desktop confirmation prompts, require the desktop app.

On Debian or Ubuntu, run `bash scripts/package-linux.sh` from the repository root to produce an unsigned development package in `target/package/`. Review the [build and verification notes](docs/DESKTOP-VERIFICATION.md) before distributing a build.

</details>

### Connect a model

| If you already have… | How to connect |
| --- | --- |
| Claude Code, OpenAI Codex or Google Antigravity | Install and sign in to the official `claude`, `codex` or `agy` command on this computer. VectoCode runs the tool locally using its existing sign-in. |
| A supported provider API key | Add your key in the workbench. Keys use your operating system’s credential store. Provider charges and limits apply. |
| A local model | Start an OpenAI-compatible server such as Ollama or LM Studio on this computer. Select the local connection and a model it offers. |

VectoCode keeps the workbench and project files on your computer. Hosted models still receive the requests and context you send them. Each provider has its own terms, account limits and pricing. Live Voice uses a separate connection. You can check usage with `/usage` and troubleshoot connections with `/doctor`.

<details>
<summary>Let a model use the browser or request computer actions</summary>

Open **Settings → Connectors**, enable the built-in tools connector and check **Extensions → Model access**. The selected model needs tool support. Browser actions use the current managed tab. Keep unrelated pages closed. Stop the session or disconnect the connector to end access.

Computer actions require an individual desktop decision. Check the foreground window before allowing an action. The optional VectoCheck guard adds a policy check. [Browser sessions, permissions and platform limits](docs/DESKTOP-FIELD-GUIDE.md#browser-and-computer-access)

</details>

## Guides and source code

| I want to… | Where to start |
| --- | --- |
| Learn the desktop shortcuts, panels and workspace settings | [Desktop field guide](docs/DESKTOP-FIELD-GUIDE.md) |
| Understand how files and rich answers work | [Reading, links, attachments and downloads](docs/THREAD-DISPLAY.md) |
| Configure speech or preview a long document | [Local tools](docs/LOCAL-TOOLS.md) |
| See how a voice request, review or repair is handled | [Review and Live Voice guide](docs/DESKTOP-REVIEWS.md) |
| See what has been tested and what still needs a real device | [Desktop verification](docs/DESKTOP-VERIFICATION.md) |
| Contribute or pick up work in another coding tool | [Project guide](AGENTS.md) · [Roadmap](docs/ROADMAP-CHECKLIST.md) · [Desktop handoff](docs/WORKBENCH-HANDOFF.md) |

<details>
<summary>How the workbench fits together</summary>

The [Rust engine](crates/vectocode-core) manages local data, credentials, permissions, Git working copies, checkpoints and provider connections. The [local server](crates/vectocode-server) carries commands and events between the engine and the [TypeScript interface](ui/src). The [Tauri desktop shell](crates/vectocode-desktop) adds native folders, window controls and tray behavior.

The same project, thread and permissions follow a request from its [voice tool](crates/vectocode-core/src/voice/coordinator.rs) to the [workspace dispatcher](crates/vectocode-server/src/voice_coordinator.rs). The [review engine](crates/vectocode-server/src/project_checks.rs) saves local reports. The [repair handler](crates/vectocode-server/src/project_checks/fix.rs) checks the evidence again before sending work to a model.

The [phone companion](docs/API-CONTRACT.md#13-phase-4-native-desktop-shell--phone-companion) can show progress and send new instructions after pairing.

Use `/agents` in a chat to inspect runs and model choices. `/agents auto` and `/agents plan` need recent usage readings. For advanced setup, see the [API contract](docs/API-CONTRACT.md), [background coordination](docs/API-CONTRACT.md#background-coordination) and [settings and commands](docs/PARITY-SCHEMA.json).

</details>

<details>
<summary>Build and check a local change</summary>

Install the prerequisites above. Run these from the repository root with the UI dependencies installed. The UI build includes Impeccable source lint, workflow checks and TypeScript checks.

```sh
npm --prefix ui run build
cargo build --locked --release --workspace
cargo test --locked --workspace
node tests/parity-check.mjs
node tests/phase2-review-check.mjs
node tests/phase3-voice-check.mjs
node tests/phase4-e2e-check.mjs
node tests/phase5-hardening-check.mjs --local-only
```

Keep `--local-only` to avoid a call to a signed-in provider in the last check. For interface changes, use the [desktop test setup](docs/WORKBENCH-HANDOFF.md) and compare rendered screens with the [approved examples](docs/platinum/README.md). Use disposable projects for tests. A local rehearsal can check the wiring, while long live calls, physical audio, Windows Snap and account-specific permissions still need hands-on testing.

</details>

## The Vecto open-source suite

<p align="center">
  <a href="docs/assets/readme/vecto-suite.png"><img src="docs/assets/readme/vecto-suite.png" width="840" alt="The four Vecto projects, from self-hosted AI teammates to a local coding workbench."></a>
</p>

| Project | Where it helps |
| --- | --- |
| [VectoBots](https://github.com/robbendana/vectobots) | Give named AI teammates a shared home on a server you run. |
| [VectoCheck](https://github.com/robbendana/vectocheck) | Verify rules and govern tool requests. VectoCode uses its native validator. The standalone gateway is available separately. |
| [VectoSpec](https://github.com/robbendana/vectospec) | Carry project decisions, build plans and human checkpoints across coding tools. |
| **VectoCode** | Work on local projects, coordinate models by voice and review changes before shipping. |

## Brand kit

<p align="center">
  <a href="BRAND.md"><img src="docs/assets/readme/vectocode-brand-sheet.png" width="780" alt="VectoCode Platinum stacked and horizontal logos on dark and light surfaces, with the six core color swatches."></a>
</p>

| Asset | Files |
| --- | --- |
| App icon | [Vector](docs/assets/vectocode-logo.svg) · [1024 px PNG](docs/assets/vectocode-logo.png) |
| Horizontal logo | [Dark background](docs/assets/vectocode-on-dark.svg) · [Light background](docs/assets/vectocode-on-light.svg) |
| Stacked logo | [Dark background](docs/assets/vectocode-stacked-on-dark.svg) · [Light background](docs/assets/vectocode-stacked-on-light.svg) |
| Single-color mark | [Platinum](docs/assets/vectocode-mono-on-dark.svg) · [Ink](docs/assets/vectocode-mono-on-light.svg) |
| Press images | [Cover](docs/assets/readme/vectocode-cover.png) · [Screenshots and diagrams](docs/assets/readme) · [Usage and credits](BRAND.md) |

VectoCode is available under the [MIT License](LICENSE). Please credit shared visuals as **VectoCode by Roberto J. Bendana** and link to [the repository](https://github.com/robbendana/vectocode).

<p align="center"><a href="#get-started"><strong>Build VectoCode</strong></a> · <a href="#a-tour-of-the-workbench">Return to the tour</a></p>
