# VectoCode desktop handoff

**Pre-100 desktop scope** — Include [D01–D36 in the main roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) alongside the original queue. The new requests belong to this pass. Keep evidence and open items separate. For D21–D24 see [attachments and delivery](THREAD-DISPLAY.md#attachments-and-delivery). D25 applies the [Platinum UI checks](PLATINUM-UI.md#component-review) before shipping any new control.


**Start here when continuing this branch in Antigravity, Codex or another editor.** December 13, 2026 UTC. This is a development checkpoint. Changes belong on the checkpoint branch or a branch based on it. Preserve the default branch. No release, deployment or external account test is part of recovery.

[Visual standard](PLATINUM-UI.md) · [Approved examples and screenshots](platinum/README.md) · [Desktop queue](DESKTOP-QUEUE.md) · [Workflow map](WORKFLOWS.md) · [API contracts](API-CONTRACT.md)

## Current desktop checkpoint

The [Linux dev2 verification record](DESKTOP-VERIFICATION.md#linux-preview-dev2--december-13-2026-utc) identifies the build from `35dfa8c`. D31–D36 follow the earlier tour at `72056de`. Read [Work modes](WORK-MODES.md) for Director delegation, Fleet, optional budgets and goals. The [command menu](WORK-MODES.md#the-command-menu) contains fifteen primary commands. Check [dictation](DESKTOP-FIELD-GUIDE.md#dictation) on each new editor. The approved listening design uses an inset mic and responds to actual capture. Stop sound is opt-in. The public example is [a responsive signup form](examples/signup.html).

Use the [repository skill](../.agents/skills/vectocode-desktop/SKILL.md) and its [decision guide](../.agents/skills/vectocode-desktop/references/decisions.md) to resume. Start with the read-only inventory. Any agent can follow the [workflow guide](../.agents/skills/vectocode-desktop/references/workflows.md) and [milestone history and exact diffs](../.agents/skills/vectocode-desktop/references/history.md) without loading previous conversations. Compare the requested scope with the live branch and the verification record.

The D01–D17 implementation is preserved at `1f833a1`. The [D18 conversation audit](THREAD-DISPLAY.md) is preserved at `8ac1438`. The [D19 internal links](THREAD-DISPLAY.md#links-inside-vectocode) landed at `c5926ff`. [D20 reading, text size and activity](THREAD-DISPLAY.md#reading-and-activity) landed at `9a960ca`. D21–D25 landed at `8135a2c` with attachments, in-chat delivery and Impeccable checks. D26 landed at `b64752a` with the [conversation timeline](THREAD-DISPLAY.md#conversation-timeline). The reopened milestone expands D14 and D15 and adds D27–D36. See [dedicated reviews, VectoCheck and Live Voice](DESKTOP-REVIEWS.md). Stop after these desktop changes. Leave the phone and the 100-improvement pass for their own assignments. Keep the user’s place, unsent draft and pending decisions visible while work continues. Read the [desktop field guide](DESKTOP-FIELD-GUIDE.md) for the browser, speech packs, archives, local checks, scope and permission boundaries. The latest [verification record](DESKTOP-VERIFICATION.md) separates Linux runs from remaining device and account checks. Keep the sidebar compact. The latest layout reserves separate space for conversations and workspace tools.


- Continue from the latest remote backup branch. Verify the presence of [the interruption test](../tests/voice-interruptions.mjs) and [the desktop menu study](proposals/desktop-menus/VectoCode-Desktop-Menus.md). Inspect the working tree before editing. Preserve all unrelated edits.
- [File, Edit, View and Help](proposals/desktop-menus/VectoCode-Desktop-Menus.md) are approved. The four labels beside the title felt crowded. The workbench uses one button. Retain focus, keyboard, terminal and active-work protection when extending the menu. Preserve the cross-platform UI and the separate workspace summary.
- The live coordinator is opt-in per provider. Preserve the call while decisions are pending and verify destinations using IDs. Earlier voice work covers returning to mute after one manual utterance, preserving hands-free capture, suppressing interrupted replies and naming the actual local speech engine. Verify the combined app against the same source revision. Use the [test record](DESKTOP-VERIFICATION.md) to separate earlier passes from remaining checks.
- Triage each active item in the [queue](DESKTOP-QUEUE.md) against current behavior. Fleet controls beyond the supported engine, checks for all work modes, direct editing of unsupported file types and real device coverage remain separate questions. Keep simulation labels and permissions intact.
- Rebuild the Linux desktop with its matching server, rerun launch and recovery, and make a clean, verified handoff. Keep Windows hardware, real microphone and authenticated provider acceptance with the owner. Leave phone development and the 100-improvement pass paused.

## Resume with the current design

1. Check out `backup/vectocode-workbench-2026-12-12` from this repository. In an existing checkout with local edits, use a separate directory. Confirm the branch and commit before changing files.
2. Read [AGENTS.md](../AGENTS.md) and the [UI review guide](../.agents/skills/vectocode-ui-review/SKILL.md). This handoff and the Platinum standard describe the latest desktop decisions. Older concept documents, screenshots, original CLI aliases and demo values may describe earlier behavior.
3. Open the approved desktop example locally, then inspect the matching screen in the application. Reuse the source, icon artwork, typography and theme tokens already present. Keep the original screenshots and record any deliberate differences.
4. Take one open item in the queue. Record the starting commit, owned files, test environment, result and outstanding gaps. Keep proposed interactions and simulated evidence separate from results with actual accounts and hardware.

## Rebuild from a clean clone

Use Git, Python 3.10 or newer, Node 22.12 or newer with npm and stable Rust. See the [project prerequisites](../README.md) for platform-specific Tauri dependencies. The reference checks use Python's standard library. The optional replay and browser suite use Python Playwright with Chromium.

```sh
git clone --single-branch --branch backup/vectocode-workbench-2026-12-12 https://github.com/robbendana/vectocode.git vectocode-desktop-checkpoint
cd vectocode-desktop-checkpoint
git log -1 --oneline
git status --short
python3 tests/platinum-references.py --source
npm --prefix ui ci
npm --prefix ui run build
node tests/workflow-coverage.mjs
cargo test --locked -p vectocode-core -p vectocode-server
cargo test --locked -p vectocode-desktop
cargo build --locked --release -p vectocode-desktop -p vectocode-server
```

For PowerShell use `python` and `npm.cmd` where applicable. Compare checksums before building or modifying generated files. Git may check text out with CRLF on Windows. Use a fresh LF checkout for byte comparisons. To run the desktop after a build, use `cargo run --release --locked -p vectocode-desktop` in a disposable user profile for testing. The gallery and replay need no provider login or microphone.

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
- **Modes and permissions.** VectoSpark handles a direct task. VectoDirector coordinates a goal, follows an approved plan or adapts within scope. VectoFleet manages visible assignments. Preserve legacy identifiers for compatibility. Careful, Balanced, Full Auto and Plan only are independent permission choices. Every editing path requires applicable verification. A fresh read-only second opinion is optional across modes. The old Ultra label was retired.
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
2. Continue the Fleet controls that still lack engine support, review output formats that remain view-only, and check the legacy compatibility routes. Keep unverified controls disabled or clearly labelled. Keep a source copy when issuing a new revision.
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
