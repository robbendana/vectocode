<p align="center">
  <a href="docs/assets/readme/vectocode-cover.png"><img src="docs/assets/readme/vectocode-cover.png" width="880" alt="VectoCode. Desktop workbench showing a sign-up form beside the conversation that fixed it."></a>
</p>

<h1 align="center">VectoCode</h1>

<p align="center">
  <strong>Build software with the models you already use.</strong>
</p>

<p align="center">
  An open-source coding workbench that runs on your computer.<br>
  Use Claude Code, Codex, Antigravity, an API key or a local model.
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

> I can see the signup button on my laptop. Why is it missing on my phone?

The email field was too wide. It pushed the button off the screen.

Open [Studio Sessions](docs/examples/signup.html) in the built-in browser. Drag the edge of the preview. At phone width **Join the list** drops below the field. Widen the page and the two sit side by side again. Try an invalid email, then use **Tab** and **Enter** to submit a valid one. This example keeps everything on your computer.

<p align="center">
  <a href="docs/assets/readme/workbench.png"><img src="docs/assets/readme/workbench.png" width="920" alt="Studio Sessions in the built-in browser. The conversation and the working page stay side by side."></a>
</p>

[The test for this page](tests/signup-example.py) covers six widths from 320 to 1,440 pixels at normal and double text size. It checks that the button stays on screen and that you can submit the form with the keyboard.

The screenshots here show the working interface with sample projects, conversations, model responses and review results. Select an image to see it at full size.

## Get started

**Desktop preview** · [Check GitHub Releases for installers](https://github.com/robbendana/vectocode/releases)

This branch is still in testing. There is no public installer for this revision yet. We’re testing a development package for Debian and Ubuntu. Windows needs a native build and launch check. On macOS you can [build on a Mac](docs/BUILD.md) with Xcode Command Line Tools.

If you already have the desktop app, open a project folder and choose **New Chat**. Start with a small request you can verify, like “Show me the page where someone joins the list.” Speech downloads are optional.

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

## Three ways to work

<p align="center">
  <a href="docs/assets/readme/vectocode-modes.png"><img src="docs/assets/readme/vectocode-modes.png" width="920" alt="Spark handles the task directly. Director asks approved specialists for evidence. Fleet combines work from separate copies."></a>
</p>

| Mode | Who does what | Try it on the signup form |
| --- | --- | --- |
| **VectoSpark** | One model works directly in your selected copy. | `/spark Fix the form and test it at 320 pixels.` |
| **VectoDirector** | You pick the lead and any helpers it may consult. The lead can ask several specialists, change direction after a reply and make the edits itself. | `/director Find why the button disappears. Have someone check keyboard access too.` |
| **VectoFleet** | Review a team before it starts. Workers with independent assignments can work at the same time in their own copies. A worker can wait for another worker’s report. | `/fleet Fix the form in src and add phone coverage in tests. Check the combined result.` |

Open **Helpers for this request** in Director to allow other models. A helper can read the request and project and propose a change. The lead owns the final edit. If you want to approve the plan before the first edit, use `/path`.

### Follow a Fleet run

Describe the result in **Team goal** or use the microphone inside the field. If a reply already spells out the task, choose **Use as team goal** on that message. Select **Review team** to check the assignments and the starting commit, then **Start Fleet**.

[See the setup](docs/assets/readme/fleet-start-panel.png) · [See how forty assignments fit](docs/assets/readme/forty-mixed-panel.png)

The map shows which assignments depend on each other. A mark moves along the line when a report goes to the next worker. **Activity** shows the handoff time, the worker’s update and who received it. Select the recipient to read its incoming reports. Reduced motion keeps the same information visible.

<p align="center">
  <a href="docs/assets/readme/fleet-map.png"><img src="docs/assets/readme/fleet-map.png" width="920" alt="Two parallel workers hand their findings to a reviewer. Each role shows elapsed time."></a>
</p>

[Open the activity timeline](docs/assets/readme/fleet-activity.png) · [See how assignments and working copies work](docs/WORK-MODES.md)

Fleet starts from a Git commit. Save the changes you want workers to see in a commit first. Review the combined copy before applying it to the original project.

### Give the team a finish line

```text
/goal Keep the signup button visible at 320 and 390 pixels.
Make sure Tab reaches it. Reject an invalid address.
Run the tests and tell me what you verified.
```

`/goal` keeps your chat’s mode. When the project has supported checks and an editable model, VectoCode shows you what it will run. After you agree, it plans the next change, makes it, runs the checks and reviews the evidence. A failed test sends it back to work. It pauses if it needs a decision or repeats the same unsuccessful changes. In Fleet the checks run on the combined copy.

There’s no default request limit. If you want a time limit, start with `/goal 5h`. You can set an optional assignment limit for Director or open **Usage limits** in Fleet. Your provider’s quotas still apply.

Use `/goal` to check progress, `/goal pause` to stop the work and `/goal resume` to try again. If VectoCode can’t run project checks, an untimed goal goes through the selected mode once and the result needs your review. A timed goal requires checks.

[All 15 commands and examples](docs/WORK-MODES.md#the-command-menu)

## Live Voice

> How’s the signup fix going? While they test it, have Studio Mail draft the welcome email.

The live model follows the conversation. It can ask the workbench for fresh status, including which jobs are waiting on you. Each chat keeps its own working model, files and permissions.

<p align="center">
  <a href="docs/assets/readme/voice.png"><img src="docs/assets/readme/voice.png" width="920" alt="Review a voice request for two projects before dispatching work."></a>
</p>

1. Open **Settings → Voice**. Connect Gemini Live, OpenAI Realtime or xAI Realtime with your own key. Enable **Coordinate the workspace** for that provider.
2. Start a call with the waveform beside Send. Name the projects and what you want each one to do.
3. Review the destinations and choose **Apply**. You can correct a plan before starting. Changing the plan requires a new decision.

<p align="center">
  <a href="docs/assets/readme/vectocode-voice-flow.png"><img src="docs/assets/readme/vectocode-voice-flow.png" width="920" alt="The live model prepares assignments. VectoCode reports each job’s status back to the call."></a>
</p>

You can prepare up to eight assignments, open a chat, request a local check or change an idle chat’s model and work mode. To create a project folder, choose its parent on your computer and confirm the destination. **Interrupt** quiets the voice. Stopping a running job is a separate action.

**What leaves your computer?** A live provider receives audio. Workspace coordination also shares information such as project names, model choices and progress. A status request excludes draft text, file contents and full chat histories. Mute the microphone for private conversations. [Supported actions and limits](docs/DESKTOP-REVIEWS.md#one-live-conversation)

### Dictate a draft

The microphone inside a text box writes into that field. The waveform responds as you speak. Stop recording, wait for the text and edit it before you send. The stop sound is off by default. Turn on **Settings → Voice → Microphone off sound** if you want a short tone.

<p align="center">
  <a href="docs/assets/readme/mic-listening.png"><img src="docs/assets/readme/mic-listening.png" width="570" alt="Dictating a team goal. The listening indicator, waveform, elapsed time and stop control sit inside the field."></a>
</p>

<details>
<summary>Prefer to dictate or listen locally?</summary>

In **Settings → Voice → Local speech**, select **Local packs**. Use **Whisper** to turn speech into an editable draft. Choose **Kokoro** for US English, **Kitten** for a smaller English download or **Piper** for Mexican Spanish. The speaker below a finished reply reads it aloud.

The local reader can stay ready for up to five idle minutes to shorten the next start. Speed depends on your computer. These optional packs require a supported 64-bit Python installation. After setup, dictation and playback can run offline. Sending the draft shares its text with your selected chat model. [Downloads, licenses and verification](docs/LOCAL-TOOLS.md#speech-packs)

</details>

## Code Review and Security

### Code Review

What could this change break? Choose a pull request, inspect the changed files and see the comments and checks. Run **Review changes** on your own work to catch problems like a test someone disabled. Expand a finding for the file and line.

<p align="center">
  <a href="docs/assets/readme/code-review.png"><img src="docs/assets/readme/code-review.png" width="920" alt="Code Review showing a mobile signup change and the pull request list."></a>
</p>

### Security

Pick a project and select **Start scan**. The report explains the scope and any files it skipped. **Findings** keeps issues together across scans. **Repositories** helps you return to the project that needs attention.

<p align="center">
  <a href="docs/assets/readme/security.png"><img src="docs/assets/readme/security.png" width="920" alt="A sample finding explains why a preview is available outside this computer."></a>
</p>

[Open the scan setup](docs/assets/readme/new-scan.png) · [See what the checks cover](docs/DESKTOP-REVIEWS.md#what-the-workbench-actually-checks)

Local rules run without model tokens. You can ask a model for a second opinion. A report with no findings only tells you what the selected checks found in the files they could read.

### Fix in chat

Open a local finding and check the chat name. **Fix in chat** sends the issue to that chat’s model and keeps your draft. A changed file, busy chat or missing original thread can block the handoff. Run the check again after reviewing the patch.

<p align="center">
  <a href="docs/assets/readme/vectocode-fix-flow.png"><img src="docs/assets/readme/vectocode-fix-flow.png" width="920" alt="A local finding can start a repair in the original chat. Run the check again to verify the change."></a>
</p>

[See the Fix in chat action](docs/assets/readme/review-fix.png)

### VectoCheck built in

- **Project rules.** Open **Code Review → Rules** to see local `.vectocheck/*.air` rules. Verification after agent edits can identify a counterexample or tell you when the result is inconclusive. A valid rule still needs a test showing the application follows it.
- **Tool guard.** In **Security**, preview the policy before turning it on. For supported built-in browser and computer requests, it can allow the normal permission checks to continue, ask you for a decision or block the action. It starts off. Both the verifier and guard run locally without model tokens.

<details>
<summary>What do the checks cover, and what does a reviewer receive?</summary>

The recent changes check reads added lines in tracked files. A project scan also includes eligible untracked files. The standard scan considers up to 500 candidates and 8 MiB. Deep scan raises those limits to 3,000 and 32 MiB. Binary, protected, unreadable and oversized files can be skipped. A clear result only describes the files and patterns checked. Keep running tests and checking dependencies.

If you request a model opinion, Code Review can send masked file names and parts of the changes. Security sends warning categories and counts. Both can include your extra instructions. Masking can miss secrets. Check your inputs before sharing them. A model review or a repair can use your plan.

[Scope, history, supported tools and privacy](docs/DESKTOP-REVIEWS.md#what-the-workbench-actually-checks) · [Native VectoCheck integration](crates/vectocode-core/src/vectocheck.rs)

</details>

## Review the page itself

Open a screenshot on the review board and pin a comment where you see a problem. Another person can open the same version and see exactly which part you meant.

<p align="center">
  <a href="docs/assets/readme/review-board.png"><img src="docs/assets/readme/review-board.png" width="920" alt="A pin on the workshop signup page attaches feedback to that spot."></a>
</p>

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

## Guides and source code

| I want to… | Where to start |
| --- | --- |
| Learn the desktop shortcuts, panels and workspace settings | [Desktop field guide](docs/DESKTOP-FIELD-GUIDE.md) |
| Understand how files and rich answers work | [Reading, links, attachments and downloads](docs/THREAD-DISPLAY.md) |
| Configure speech or preview a long document | [Local tools](docs/LOCAL-TOOLS.md) |
| See how a voice request, review or repair is handled | [Review and Live Voice guide](docs/DESKTOP-REVIEWS.md) |
| See what has been tested and what still needs a real device | [Desktop verification](docs/DESKTOP-VERIFICATION.md) |
| Contribute or pick up work in another coding tool | [Project guide](AGENTS.md) · [Roadmap](docs/ROADMAP-CHECKLIST.md) · [Desktop handoff](docs/WORKBENCH-HANDOFF.md) · [Change history](.agents/skills/vectocode-desktop/references/history.md#change-sequence) |

<details>
<summary>How the workbench fits together</summary>

The [Rust engine](crates/vectocode-core) manages local data, credentials, permissions, Git working copies, checkpoints and provider connections. The [local server](crates/vectocode-server) carries commands and events between the engine and the [TypeScript interface](ui/src). The [Tauri desktop shell](crates/vectocode-desktop) adds native folders, window controls and tray behavior.

The same project, thread and permissions follow a request from its [voice tool](crates/vectocode-core/src/voice/coordinator.rs) to the [workspace dispatcher](crates/vectocode-server/src/voice_coordinator.rs). The [review engine](crates/vectocode-server/src/project_checks.rs) saves local reports. The [repair handler](crates/vectocode-server/src/project_checks/fix.rs) checks the evidence again before sending work to a model.

The [phone companion](docs/API-CONTRACT.md#13-phase-4-native-desktop-shell--phone-companion) can show progress and send new instructions after pairing.

[Build and test instructions](docs/BUILD.md) · [API contract](docs/API-CONTRACT.md) · [Work modes and limits](docs/WORK-MODES.md)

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

<p align="center"><a href="#get-started"><strong>Get started</strong></a> · <a href="#a-tour-of-the-workbench">Return to the tour</a></p>
