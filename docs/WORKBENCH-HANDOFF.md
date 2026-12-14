# VectoCode desktop handoff

## Start in Antigravity

Open the **`backup/vectocode-workbench-2026-12-12`** branch of `robbendana/vectocode`. The initial open-source release on `main` predates these desktop changes. This guide also works in another editor without access to the original conversation.

**First job on the original computer** — [Refresh the existing desktop from GitHub](BUILD.md#refresh-an-existing-desktop). The computer already has a local build. Identify the running copy and protect the profile before updating. Rebuild the UI first, compile the native app, then verify the shortcut, existing chats and working copies before starting refinements.

**For the next refinement session** use Neon High to coordinate and Neon Extra High for difficult reproductions, fixes and review. That is the preferred setup in Antigravity. It leaves VectoCode’s own model choices alone. Start with the desktop that already exists. Keep the phone app, the separate 100-improvement pass, additional themes and VectoSpec parked.

### Opening request for Neon

> This computer already has VectoCode. Fetch the backup branch without changing my files. Read the fetched AGENTS.md, desktop skill, docs/WORKBENCH-HANDOFF.md and docs/BUILD.md. Preserve the original build, local changes and profile. Rebuild the fetched version on this computer and verify which executable and interface open through the shortcut. Show me the revision and confirm my existing chats and projects are present. Then walk through a real voice session across several test projects. Record the first repeatable failure and the exact destination involved. Keep drafts, permissions and running work intact. Reproduce the failure before changing code and show the same case passing afterward. Stay on the desktop refinement task. Leave main and releases alone.

### Identify the version

| Checkpoint | Meaning |
| --- | --- |
| [`15cd953`](https://github.com/robbendana/vectocode/commit/15cd9539bfe719b8b815b23d6be1afd8d8e6660f) | Original release and start of the [complete desktop history](../.agents/skills/vectocode-desktop/references/history.md#change-sequence). |
| [`35dfa8c`](https://github.com/robbendana/vectocode/commit/35dfa8c15217c649424ac8d8c09cec2b50110578) | Application sources for the unsigned Linux amd64 preview `0.1.0~dev2`. The version inside the app still reads `0.1.0`. Use the [package checksum](DESKTOP-VERIFICATION.md#linux-preview-dev2--december-13-2026-utc) to identify the file. |
| [`553626a`](https://github.com/robbendana/vectocode/commit/553626a779c3fb9a7f2730f4cf642dcd81e72d92) | Verified checkpoint after the test and evidence update. The first 20 desktop commits end here. Later handoff commits can advance the branch without changing the application. |

In a full Git clone, run these read-only checks at the root. For a new checkout use [the clone instructions](#rebuild-from-a-clean-clone). A downloaded source ZIP has no Git history. Use the linked commit pages or a full clone for the patches.

```sh
git status -sb
git log -1 --oneline
git merge-base --is-ancestor 553626a HEAD
git diff --stat 35dfa8c HEAD -- Cargo.toml Cargo.lock crates ui scripts/package-linux.sh
python3 -B .agents/skills/vectocode-desktop/scripts/checkpoint.py
python3 -B .agents/skills/vectocode-desktop/scripts/history.py
```

The ancestry check succeeds silently when the verified checkpoint is present. If it fails, check the remote, branch and clone depth before relying on this history. The diff lists subsequent changes to the app and build inputs. Review uncommitted work separately. The [history reader](../.agents/skills/vectocode-desktop/references/history.md#inspect-only-what-you-need) can retrieve a single patch, one file across commits or all binary and text diffs. Start with the relevant file to conserve context.

## First session on a real computer

Use a disposable project and test profile. The [Linux record](DESKTOP-VERIFICATION.md#linux-preview-dev2--december-13-2026-utc) covers 195 Rust tests, 100 interface workflows, 62 focused cases, 85 rendered Impeccable reports and 480 contrast states. Provider simulations exercised the local engine. They cannot establish microphone quality, signed-in access, cost, real concurrency or a full day of operation.

1. **Start and recover.** Identify the OS and build. Follow [platform setup](BUILD.md) if necessary. Windows needs its own native build. Leave a distinctive unsent draft in a test chat. Switch projects, resize to a narrow tile, restore and restart. Check the draft, working copy, model and pending decisions. Try a general chat immediately after leaving a project. A previous automated check clicked Send while permissions were loading. Once ready, one Send must create exactly one conversation.
2. **Listen before delegating.** Follow [the Windows audio checklist](continuity/VectoCode-Windows-Voice.md) where applicable. Dictate in chat and Team goal. Check that only the intended field changes, the indicator follows capture, and the stop sound starts off. Switch fields during transcription. Time Read aloud from click to first audible word on the first use and again with the same loaded voice. Record engine, device and language. Interrupt playback and check that the running task continues.
3. **Try one continuous conversation.** Use an enabled live provider and explicit workspace sharing. Give three test projects chats with the same title. Leave one job running, one waiting for approval and one finished. Ask “How are all three doing?” Compare each spoken result with the workbench. Ask for different tasks, correct one before dispatch and ask again while work continues. Prepare a fourth thread, cancel its folder prompt, then try again with a new empty destination. Confirm the actual folder and thread. Verify a mode change applies to the intended next task. Return to the original draft. An ambiguous destination or unrelated side conversation must never launch work.
4. **Exercise the three modes.** Use [one signup task](WORK-MODES.md#a-signup-form-that-works-on-phones) to compare direct work, a lead consulting allowed helpers and a team in separate Git copies. Run a goal with a failing check. Inspect the actual test result and retry. Check pause, resume and stale approvals. A 40-worker simulation demonstrates scheduling. Start small on real hardware and compare the recommendation with the observed load.
5. **Close the loop.** Start a local Code Review and Security scan in a disposable checkout. Reopen their histories. Confirm a finding names its original chat. Try a stale finding after changing the file. For an approved live fix, verify the correct chat starts work once and retains its draft. Inspect the resulting change and rerun the check. See [review scope and limitations](DESKTOP-REVIEWS.md#first-run).

Record each finding with the roadmap ID, commit, OS, locale, viewport or audio device, simulated or live provider, steps, expected result, observed result and repeat test. Use sanitized project labels and small fixtures. Leave credentials, personal speech, raw transcripts and identifying logs out of the repository. Update [the queue](DESKTOP-QUEUE.md) and [the verification record](DESKTOP-VERIFICATION.md) with what was actually observed.

## How the workbench is connected

[Product tour](../README.md) · [Field guide](DESKTOP-FIELD-GUIDE.md) · [D01–D36 acceptance criteria](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) · [File and test map](../.agents/skills/vectocode-desktop/references/workflows.md) · [Engineering decisions](../.agents/skills/vectocode-desktop/references/decisions.md)

The [native shell](../crates/vectocode-desktop/src/main.rs) hosts the desktop and built interface. The [TypeScript UI](../ui/src/main.ts) collects intent and shows actual state. The [server](../crates/vectocode-server/src/lib.rs) exposes [HTTP and WebSocket operations](API-CONTRACT.md). The [Rust engine](../crates/vectocode-core/src/orchestrator.rs) runs the work through [provider adapters](../crates/vectocode-core/src/adapters.rs). [SQLite](../crates/vectocode-core/src/db.rs) preserves work across restarts. Keep model advice, an approved action and a verified result distinct. Recheck project, thread, working copy and run identity whenever an asynchronous operation returns.

| Area | Follow the request through the code | First regression checks |
| --- | --- | --- |
| Desktop, menus, providers, speech, chat actions and context · D01–D09, D17 | [Sidebar](../ui/src/sidebar.ts), [menu](../ui/src/desktop-menu.ts), [summary](../ui/src/summary.ts), [context](../ui/src/chat-context.ts), [routing](../crates/vectocode-core/src/routing.rs), [speech packs](../crates/vectocode-core/src/voice/packs.rs). The desktop menu and workspace summary are separate. | [Desktop controls](../tests/desktop-additions.py), [speech](../tests/voice-packs.py), [tiling](../tests/linux-tiling.sh) |
| Browser and computer access · D10–D13 | [Browser pane](../ui/src/browser-pane.ts) → [managed tabs](../crates/vectocode-core/src/browser/tabs.rs). Check [desktop control](../crates/vectocode-core/src/computer.rs) and [grants](../crates/vectocode-core/src/connector_grants.rs) separately. | [Tab isolation](../tests/browser-tabs.py), [recovery](../tests/recovery-browser.py) |
| Dedicated reviews, rules and fixes · D14–D15, D28, D30 | [Review views](../ui/src/check-views.ts) → [scoped checks](../crates/vectocode-server/src/project_checks.rs) → [original chat](../crates/vectocode-server/src/project_checks/fix.rs). [VectoCheck](../crates/vectocode-core/src/vectocheck.rs) checks rules locally. Its tool guard starts off. The [visual board](../ui/src/review-board.ts) handles feedback on an artifact. | [Restart and ownership](../tests/desktop-continuity.py), [board](../tests/review-board.py), [guard](../crates/vectocode-server/src/project_checks/guard.rs) |
| Conversation, files and timeline · D18–D26 | [Composer](../ui/src/composer.ts) → [document handling](../crates/vectocode-server/src/documents.rs) → [thread content](../ui/src/thread-content.ts), [navigation](../ui/src/thread-travel.ts) and [output delivery](../ui/src/output-files.ts). See [rendering decisions](THREAD-DISPLAY.md). | [Mixed output](../tests/thread-content.py), [links](../tests/thread-links.py), [attachments](../tests/attachments.py), [delivery](../tests/attachment-delivery.py) |
| Live Voice and dictation · D27, D35 | [Call](../ui/src/voice.ts) → [provider tools](../crates/vectocode-core/src/voice/coordinator.rs) → [dispatcher](../crates/vectocode-server/src/voice_coordinator.rs) → [workspace actions](../crates/vectocode-core/src/voice/workspace.rs). [Field dictation](../ui/src/field-mic.ts) and [mic feedback](../ui/src/mic-feedback.ts) have separate jobs. | [Three simulated providers](../tests/voice-coordinator.py), [interruption](../tests/voice-interruptions.mjs), [mic](../tests/mic-feedback.py) |
| Selection and accessibility · D29, D34 | [Appearance](../ui/src/appearance.ts), [selection cues](../ui/src/selection.css) and [Platinum rules](PLATINUM-UI.md#component-review). One cue per selection. Check the parent container as well as the label. | [Selection](../tests/selection-lint.js), [contrast](../tests/theme-contrast.py), [approved views](platinum/README.md) |
| Modes, commands, goals and team activity · D31–D33 | [Commands](../crates/vectocode-core/src/commands/workbench.rs), [Director](../crates/vectocode-core/src/orchestrator/director.rs), [goal loop](../crates/vectocode-core/src/orchestrator/director/horizon.rs), [Fleet runtime](../crates/vectocode-core/src/fleet/runtime.rs) and [map](../ui/src/fleet-map.ts). [Mode and command guide](WORK-MODES.md). | [Helpers and retries](../tests/director-engine.py), [15 commands](../tests/workbench-commands.py), [Fleet](../tests/fleet-engine.py), [40 workers](../tests/fleet-scale.py) |
| Build, assurance and delivery · D16, D36 | [Build guide](BUILD.md), [packaging](../scripts/package-linux.sh), [workflow coverage](WORKFLOWS.md) and [test commands](DESKTOP-VERIFICATION.md#reproduction). Build the UI before the desktop so the embedded assets match. | [Workflow checks](../tests/workflow-coverage.mjs), [reference replay](../tests/platinum-references.py), [signup example](../tests/signup-example.py) |

### What the live model knows

The live model interprets speech and requests a supported action. Each thread’s selected model does that thread’s work. The engine returns current facts about that work. A status question should leave a running task alone. An interruption stops playback. Canceling work requires a separate, targeted action. The call’s home chat and the visible chat can differ.

Use [the ten supported operations](DESKTOP-REVIEWS.md#one-live-conversation) as the current boundary. The long-term aim is full voice control. Verify a new action all the way from tool declaration through the dispatcher, permission decision, execution and result before describing it as available. Keep acknowledgments natural and avoid claiming a job started when the app has only proposed it.

## Resume with the current design

1. Check out `backup/vectocode-workbench-2026-12-12` from this repository. In an existing checkout with local edits, use a separate directory. Confirm the branch and commit before changing files.
2. Read [AGENTS.md](../AGENTS.md) and the [UI review guide](../.agents/skills/vectocode-ui-review/SKILL.md). This handoff and the Platinum standard describe the latest desktop decisions. Older concept documents, screenshots, original CLI aliases and demo values may describe earlier behavior.
3. Open the approved desktop example locally, then inspect the matching screen in the application. Reuse the source, icon artwork, typography and theme tokens already present. Keep the original screenshots and record any deliberate differences.
4. Take one open item in the queue. Record the starting commit, owned files, test environment, result and outstanding gaps. Keep proposed interactions and simulated evidence separate from results with actual accounts and hardware.

## Rebuild from a clean clone

For an existing installation [check the source folder, app and profile first](BUILD.md#refresh-an-existing-desktop). Use these steps for a fresh checkout in a separate folder.

Use Git, Python 3.10 or newer, Node 22.12 or newer with npm and stable Rust. See the [project prerequisites](BUILD.md) for platform-specific Tauri dependencies. The reference checks use Python's standard library. The optional replay and browser suite use Python Playwright with Chromium.

```sh
git clone --config core.autocrlf=false --single-branch --branch backup/vectocode-workbench-2026-12-12 https://github.com/robbendana/vectocode.git vectocode-desktop-checkpoint
cd vectocode-desktop-checkpoint
git log -1 --oneline
git status --short
python3 tests/platinum-references.py --source
npm --prefix ui ci
npm --prefix ui run build
node tests/workflow-coverage.mjs
cargo test --locked --workspace -- --test-threads=1
cargo build --locked --release -p vectocode-desktop -p vectocode-server
```

For PowerShell use `python` and `npm.cmd` where applicable. For an existing desktop use the [isolated launch and profile checks](BUILD.md#rebuild-and-verify-locally) before returning to the original profile. Compare checksums before building or modifying generated files. Git may check text out with CRLF on Windows. Use a fresh LF checkout for byte comparisons. To run the desktop after a build, use `cargo run --release --locked -p vectocode-desktop` in a disposable user profile for testing. The gallery and replay need no provider login or microphone.

```sh
python3 -m venv .venv
. .venv/bin/activate
python -m pip install playwright websockets pillow reportlab openpyxl python-docx python-pptx
python -m playwright install chromium
python tests/platinum-references.py --capture private/replay
python tests/ui-workflows.py -v
```

On Windows activate the virtual environment with `.venv\Scripts\Activate.ps1`. Set `CHROMIUM` to an existing Chromium executable if needed. The replay writes sample views into a separate directory. It checks that only step two changes and that the example makes no mic requests or external connections. Compare the screens visually at 100%. Font rasterization, scrolling and animation timing can vary. A hash checks stored files, while a behavioral test checks interactions.

## Decisions to preserve

- **Desktop first.** Use the original brushed silver V and traced lettering. Use the neutral Platinum system throughout, including all 15 Settings pages. Respect user theme, accent, contrast, font and size. Keep both side panes independently collapsible and resizable. Expanded browser and Review must have a clear route back to the same chat and draft.
- **Main chat.** Selecting words shows Reply and a mic beside the selection. Expand in place with the exact quote. The pencil puts a quote into the main composer. Layers adds a note to a feedback batch. The arrow sends the inline reply. Preserve the main draft and reject an outdated message, model, mode, permission or destination. Dictation produces editable text. Send only the edited words.
- **One Review board.** A pin marks a point. Dragging marks an area. Keep the editor beside the mark or in the comments rail. Preserve one number per note, keyboard access, private drafts, an explicit handoff, grouped delivery, replies, resolution and reopening. Keep approval separate from feedback. Attach the exact version plus the text range, page, slide, region, frame or time range. The compact note, grouped feedback and side-by-side revisions are approved. The earlier coordinate-heavy layout is obsolete.
- **Voice.** One microphone per session, explicit Start, separate mic and speaker, speed and speaker choice in context. A call keeps its home chat when the visible project changes. Confirm the destination and scope for each assignment. Support corrections and undo before Apply. Keep the silver V, dock and captions. Show transcripts in context. A visible mockup can receive a spoken revision in the same call. On ambiguity, stale scope, an unloaded preview or lost approval, stop and clarify. Never reroute audio silently. Local recognition and Kokoro output are separate from inference. A cloud model may receive the instructed content even when speech is local.
- **Modes and permissions.** VectoSpark handles a direct task. VectoLead can consult several approved read-only helpers. One lead retains edit authority. VectoFleet assigns parallel work in separate copies and checks the combined result. `/goal` keeps the chosen mode. Leave time and call budgets empty unless requested. Preserve legacy identifiers for compatibility (`/director`, `/vectodirector`, `VectoDirector`). Careful, Balanced, Full Auto and Plan only are independent permission choices. Every editing path requires applicable verification. A fresh read-only second opinion is optional across modes. The old Ultra label was retired.
- **Fleet.** Propose the smallest eligible team and explain assignments. Respect model pins, budget, local-only constraints, tools, provider, scope, worktrees and concurrency. Require fresh approval for the same plan and working copy. A two-minute timeout, changed inputs, reuse or an invalidated grant must prevent launch. Several agents can share the same role. The test engineer owns edge cases. Add a read-only analyst where appropriate. Selective stop preserves other workers. Distinguish a multi-project voice plan from a Fleet scoped to one project.
- **Context and extensions.** Show per-chat usage and compaction honestly, including estimates and unknowns. Check what an adapter actually receives. Separate inherited CLI tools, custom MCP servers and plugins. Keep model selection, workspace availability, project exclusions, consent for changed configurations and revocation. Usage and Voice must stay visually distinct.
- **Data safety.** Preserve unsaved work, staged edits and unrelated files on restore. Keep scoped recovery, Git branch checks, shell permissions and schedule consent. Preserve images and timed speech when reviewing local video. Work in seekable windows, disclose sampling limits and show what reaches the model.

## Latest split view and summary

The [compact chat and summary captures](platinum/README.md#split-view-and-workspace-summary) show the current implementation with synthetic content. Keep these interactions as part of the desktop baseline.

- The conversation shrinks with its pane. At 699 CSS pixels and below, use icon controls with accessible names. At 700 pixels and above, labels return. Keep the message body readable and preserve permission warnings. At widths below 400 pixels, the location controls have their own line. Long tool output scrolls inside the conversation. Expanding and restoring a browser must preserve the draft and panel sizes.
- The two-line icon in the conversation header opens **Workspace summary**. Show changes for the selected working copy and let the user open the other copies. Show relevant outputs, agents, pending decisions, configured sources and the actual environment. A source listed by a CLI can still require authorization. Preserve the current working copy on a saved Review revision. Never reuse another chat's data while a request is pending or unavailable.
- In a chat, show work for its current project, conversation and copy. A fresh chat may show project information for that copy. Count each worker once using its latest reported status. Recheck the same project with a different working copy, delayed responses, keyboard navigation, empty projects, a failed read and a narrow split.

Run these after building the UI. The commands use local browser fixtures.

```sh
python3 tests/ui-workflows.py -v -k compact
python3 tests/ui-workflows.py -v -k draft_handoff
python3 tests/workspace-summary.py -v
```

## Evidence and next work

The initial code checkpoint is `02f2202`. Read the [verification record](DESKTOP-VERIFICATION.md) for the latest combined checks. The [queue](DESKTOP-QUEUE.md) also records pending functionality and the conditions for closing it. The earlier Linux record includes 425 original cases, 133 additional verified scenarios and other tracked scenarios. See the historical register for their individual status. A mapped path or an earlier test does not certify a newer build.

1. Keep the coverage guard green and triage any failures on the exact revision being shipped. For UI work, test focus, disclosure, narrow layouts, keyboard, failed and delayed operations, draft preservation and cross-chat isolation.
2. Recheck the supported Fleet controls, view-only formats and legacy routes. Extra Fleet actions in F06 remain proposals. Keep unverified controls disabled or clearly labelled. Keep a source copy when issuing a new revision.
3. The owner will perform live Windows, physical device, microphone and signed-in provider tests when an installable build is ready. No test should assume access to private accounts or perform a real publish.
4. Keep the separate phone application and the 100-improvement review parked until explicitly requested. Keep the current desktop handoff, queue and evidence together on future checkpoints.

## Field notes and evidence

These files describe the snapshot each specialist checked. Review the current code and the combined results above before treating any feature as ready.

- [VectoFleet implementation and remaining decisions](continuity/VectoCode-Fleet-Implementation.md)
- [VectoFleet controls](continuity/VectoCode-Fleet-Controls.md)
- [What the workflow checks cover](continuity/VectoCode-Fleet-Coverage.md)
- [VectoCode Desktop · Verification and independent review](continuity/VectoCode-Verification-Proposal.md)
- [Review a deliverable](continuity/VectoCode-Visual-Feedback.md)
- [Human feedback scenario ledger](continuity/VectoCode-Visual-Feedback-Ledger.md)
- [Human review references](continuity/VectoCode-Review-Sources.md)
- [Local voice verification](continuity/VectoCode-Local-Voice.md)
- [Document and slide previews](continuity/VectoCode-Document-Previews.md)
- [VectoCode Review](continuity/VectoCode-Review-Design.md)
- [VectoCode voice on Windows](continuity/VectoCode-Windows-Voice.md)
- [Historical case register](continuity/historical-cases.json)

- [Legacy inventory and replacement map](continuity/VectoCode-Desktop-Legacy-Audit.md)
- [Review and summary test excerpts](continuity/VectoCode-Review-Checks.txt)
