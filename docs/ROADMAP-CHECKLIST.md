# VectoCode End-to-End Roadmap Checklist

Mapping every requirement from `private/START-HERE.md`, `private/vectocode-slash-commands.md`, and `private/vectocode-workbench-proposal.md` across Phases 1–4.

## Desktop before the 100-improvement pass

**Resume here first.** Follow [the handoff](WORKBENCH-HANDOFF.md), [desktop queue](DESKTOP-QUEUE.md), [verification record](DESKTOP-VERIFICATION.md) and [Platinum design](PLATINUM-UI.md). The phase checkmarks below describe older milestones. For current acceptance use the queue and the dated evidence. All of the following belong to the pre-100 desktop scope.

| ID | Product commitment | Acceptance check |
| --- | --- | --- |
| D01 | Preserve silver Platinum, compact chat, workspace summary, numbered Review pins, grouped inline replies and voice controls. Keep Fleet and its approval, scope and stop rules. | Rerun the original queue across all modes, recovery, legacy paths, Review and Fleet. Preserve approved references and audit intentional changes. |
| D02 | One desktop menu beside history with File, Edit, View and Help. | Check keyboard, focus, protected drafts, clipboard, terminal, shortcuts, quit and each OS convention. See B09. |
| D03 | Discover supported installed CLIs and reuse existing local sign-ins on launch. | Show each provider’s actual state. No credential copying, new login, paid call or change of billing route on launch. |
| D04 | Offer local speech on first launch. Recommend Kokoro by default, with Kitten and Piper options. Include language, speaker choices, Whisper dictation, licenses, size in KB and MB, free space and estimated time at a stated speed. | No automatic downloads. Require consent, verify integrity, report failure and support retry, removal, voice and speed changes in Settings. Respect previous configuration. |
| D05 | Read aloud and Stop on each finished answer, separate from automatic readback after dictation and live calls. | Check each engine with long prose, headings, lists, units, dates, links, long numbers, tables and code. Keep useful labels, skip noisy strings, prepare the next phrase during playback, cancel on interruption or chat change. Measure on slower hardware and listen before claiming fluent playback. |
| D06 | Compact message actions for copy, reply, pin, timestamp, searchable emoji with recents, reply counts, more, delete and restore. | Test both authors, scoped persistence, cancellation, keyboard, stale edits and recovery. No publishing or rerunning a model on click. Distinguish reversible message removal from thread deletion. |
| D07 | Every sidebar chat can be archived or permanently deleted with confirmation. Settings lists archived chats across projects, with search, restore and resume. | Check pinned, general, project and safe-copy chats, drafts, restart, active jobs, missing copies, cancellation and failure. No deletion of code files. |
| D08 | Detailed Context for each chat. Show used, remaining and cleanup threshold against the model window, colored usage, categories, percentages, source details and available tools. | Separate provider measurements, estimates, overlapping sources, deferred tools and unavailable breakdowns. Never fabricate token totals, memory, skills or buffer amounts. |
| D09 | Native window snapping side by side with other apps, narrow and short tiles, minimize, maximize and restore. | Keep the system title bar, resize and maximize. Check half-screen, quarter-screen and minimum bounds. No collisions, lost focus, inaccessible actions or lost drafts. Confirm Snap Layouts on Windows. |
| D10 | Refine the browser toolbar, address entry, shortcuts and options, independent of the workbench tabs. Distinguish page screenshots, whole-monitor capture and separate-window mode. | Show actual desktop and narrow layouts. Check disabled actions, copy link, page capture, snapshot consent, privacy and dismissals. Review local HTML, viewport and cookie options only against supported behavior. |
| D11 | Real browser tabs with a visible plus, active page, title, close and switch. | Keep history, page state and address drafts isolated. Test two local pages, stale frames, close, resize, stop, agent target and restart. |
| D12 | Workspace agents can navigate and interact with the selected managed browser through approved tools. | Verify connector assignment, scope, screenshots, input, interruption and denied actions without exposing personal browser sessions or secrets. |
| D13 | Separate computer use from browser use. Show how models gain access, which OS actions are supported, scope and how to stop. | Require explicit permission for OS access. Enforce policy in the engine. Check unsupported, denied, revoked and approved actions. Reserve real Windows input and screen testing for the owner. |
| D14 | [Code Review](DESKTOP-REVIEWS.md) with separate inbox, history, rules, recent changes, commits and GitHub pull requests. | Read files, comments and checks. Show partial evidence, clear next steps and optional model advice. Preserve line feedback and never publish automatically. |
| D15 | [Security](DESKTOP-REVIEWS.md) with scans, findings and repositories for a chosen project, folder, changes or commit. | Show scope, skips and time. Keep model advice optional, local history bounded and private data masked. Never claim that no matches proves safety. |
| D16 | Finish the combined checks, rebuild and launch the matching Linux package and record reproducible evidence. | Publish verified milestones only to the workbench backup branch, read back the GitHub tree, preserve main and edits. Separate automated evidence from owner checks for Windows, physical audio and signed-in providers. |
| D17 | Give chats priority in the left panel. Keep pins, project threads and other conversations distinct. Group Workspace tools under two named checks and one compact row. | Exercise a long list with long names, switch active threads and collapse or expand Workspace. At short heights use a single scroll surface. Keep each tool reachable by keyboard and named for accessibility. |
| D18 | [Audit the main conversation](THREAD-DISPLAY.md) against documented ChatGPT, Codex, Claude Code and Antigravity behavior. Make mixed answers easy to skim. Preserve original wording and add separate copy actions for code, ready-to-paste text and tables. Keep noisy work folded. | Check text, lists, links, paths, safe HTML source and static preview, code, tables, audio, video, images, other files, Review, grouped replies, transcripts, worker activity and errors. Verify scope, keyboard, narrow layouts, long strings, partial Markdown, clipboard accuracy and no automatic remote loads or execution. |
| D19 | [Link to the right place from a conversation](THREAD-DISPLAY.md#links-inside-vectocode). Open saved screenshots and other review copies directly on the board. Support starter templates, messages, voice transcripts and workbench views. | Check same-chat ownership, duplicate titles, late or missing results, keyboard and clipboard. Navigation must never apply a template, grant access, submit a task, start a scan or overwrite a draft. Verify the optional format hint with an isolated provider. |
| D20 | [Reading and activity](THREAD-DISPLAY.md#reading-and-activity). Make ordinary answers easy to scan. Keep writing, links and decisions in reach as the model works. Use the chosen accent for inline links. Let users enlarge chat independently and unfold technical detail. | Test a short letter, long prose, mixed scripts, exact copy, dark and light accents, quiet steps, logs, paths, addresses, live updates and Verbose. Test 32 px chat with 19 px interface text down to 480 × 360 and back. Keep inputs, actions, Stop and approvals reachable. |
| D21 | Keep long pastes out of the writing area. Over 4,000 Unicode code points, attach a named TXT, Markdown or HTML snapshot. | Check the boundary, emoji, name collisions, switching chats, sending large text intact and rejecting oversized files without clearing the draft. |
| D22 | [Read local files](THREAD-DISPLAY.md#attachments-and-delivery) including PDFs, exported documents, spreadsheets, slides, EPUB, code, logs, audio and video speech. Use local OCR for scans. | Check typed and scanned pages and slides, ordered chapters, spreadsheet values, supported recordings and export guidance. Review extracted text before sending. Never follow an embedded instruction during conversion. |
| D23 | Preview and mark screenshots in chat. Keep dictation and attachment status clear. | Check a marked copy, undo, re-opening, image consent and provider scope. Avoid overlapping text, file references or speech controls in a narrow window. |
| D24 | Bring existing project files and generated outputs directly into the conversation. Include nested assets, HTML, Markdown, media, archives, executables and APKs. | Verify the exact working copy and path. Open inline, copy text, preview safely and save a new copy without launching it. Check cancellation, missing files, protected paths, traversal, large downloads and refused overwrites. |
| D25 | Review every new component with Impeccable and the approved Platinum references. Prefer a plain icon and label over nested boxes across the desktop. Keep keyboard focus clear of the content. Preserve compact density and the chosen accent. Record decisions, regressions and how to continue in the [project skill](../.agents/skills/vectocode-desktop/SKILL.md). | Check for nested interactive controls. Run the UI linter on every build. Check actual screenshots independently, including the smallest window, split view, enlarged text, long names, active controls, keyboard focus and failed operations. Preserve original references. |
| D26 | [Conversation timeline](THREAD-DISPLAY.md#conversation-timeline) with one-click jumps to the beginning and latest output, selectable message marks and dragging through long answers. | Verify pointer and keyboard, the live position dot, short and long threads, new output while reading, split windows and draft preservation. Keep the left margin clear of text. |
| D27 | [Live Voice coordination](DESKTOP-REVIEWS.md#one-live-conversation) across projects and models. | Verify status before answering. Respect namesakes, edits to plans, interruptions and consent. Check new folders and threads, idle mode changes, navigation and local checks. Keep typed drafts intact. |
| D28 | [VectoCheck](DESKTOP-REVIEWS.md#vectocheck) for project rules, checks after edits and an opt-in built-in tool guard. | Confirm allow, ask and block offline. Do not weaken permissions or treat a rule proof as evidence of enforcement. |
| D29 | [Flat selection cues](PLATINUM-UI.md#component-review) and subtle edge fades for scrolled text. | Use the chosen accent, one cue per selection and separate focus. Keep [image pins](PLATINUM-UI.md#approved-feedback-interactions) dark regardless of accent. Test dark, light, enlarged text, half and quarter windows, including the weekly period labels. |
| D30 | [Fix in chat](DESKTOP-REVIEWS.md#first-run) from Code Review and Security. | Route open items to the exact original local chat. Reject busy, changed, repeated or unmatched requests. Verify the fix separately. |

**Stop point** — Leave phone work parked and stop before the 100-improvement pass. Keep proposed controls distinct from supported features. Every continuation should record tested scope, failures and remaining work in the verification record.

## Phase 1 — Core Workbench (Done)
- [x] Neutral Carbon 3-column dark matte workbench (`Quick` / `VectoFlow` / `VectoHive`, `Needs OK` / `Active` / `Ready to Ship`, plain-English Git actions + `Under the hood` toggle)
- [x] Left navigation sidebar (`+ New Chat`, `Schedules`, `Extensions`, `Pinned`, `Projects` tree with Group/Sort/Archive/Filter, `Conversations`, 3-plan Quota Preview, `Settings` — zero duplicate `Artifacts`/`Swarm` items)
- [x] 5-tab Right Inspector (`Work`, `Files`, `Changes`, `Context`, `Outputs`) + `30px` expandable bottom `Terminal` (`@xterm/xterm` -> ConPTY `portable-pty` WS)
- [x] 5-tier layered Settings (`managed > cli > local > project > global > default`), 50/50 schema parity (`docs/PARITY-SCHEMA.json`), `.worktreeinclude`, shared cache junctions/copies, 10 lifecycle hooks + `disableAllHooks`
- [x] OS Keychain Vault + isolated test encrypted fallback + dynamic `SecretMasker` scrubbing logs/diffs/terminal/streams
- [x] All 36 slash commands + aliases + custom `.vectocode/commands/*.md` + `!cmd` + `@file` gitignore + `?` shortcuts + mid-run steering + real `/autocompact`
- [x] Live 3-plan Quota Meter (`Claude`, `Antigravity`, `Codex`) + RAM-scaled `ramHeavyBuildCap` + local OpenAI-compat probe + SSRF guard
- [x] Automated parity (`tests/parity-check.mjs`) + headless Edge CDP visual QA (`tests/visual-check.mjs`)

## Phase 2 — Interactive Review, Live Preview & Local Media (Done)
- [x] Highlight-to-Reply popover in BOTH middle chat thread and right panel (`Files`, `Changes`, `Outputs`) with `data-mic` dictation + `Quote in chat` + `Add to batch` + `Send`
- [x] Inline comment bubbles on diff hunks/lines (`Changes`) and file lines (`Files`) feeding unified `"Send N comments"` batch bar
- [x] Sandboxed live HTML/app preview (`<iframe sandbox="allow-scripts allow-popups allow-popups-to-escape-sandbox">`, no `allow-same-origin`) + Desktop/Phone (`390px`) toggle
- [x] Numbered visual pin bubbles (`1`, `2`, ...) anchored by normalized `xPct`/`yPct` + sticky `"Send N comments"` batch delivery to thread + `Approve / Request Changes / Reject` decisions
- [x] Preview URL allowlist validation (`POST /api/preview/validate-url`)
- [x] Dual Browser Engine isolated `/browser` session (`POST /api/browser/session`, `GET /api/browser/sessions`) gated by `browser.allowlist`, `browser.downloadsPath`, `browser.saveHistory`, isolated profile (never personal browser profile)
- [x] Zero-cap local media/document metadata inspection & HTTP Range streaming (`POST /api/media/inspect`, `GET /api/media/stream`) with traversal/secret `403` guards
- [x] EN / ES language switcher (cleanly translating UI chrome between English and Spanish)
- [x] Automated Phase 2 API/persistence/security check (`tests/phase2-review-check.mjs`) + CDP visual review checks (`tests/visual-check.mjs`)

## Phase 3 — Live Voice Command Center (Done)
- [x] Realtime Voice Coordinator (`Gemini Live` / `OpenAI Realtime` / `xAI Realtime` BYOK via OS Keychain) with full-duplex barge-in across open projects
- [x] `$0` local offline Whisper STT + Piper TTS fallback
- [x] Cross-project spoken status readout (`Needs OK`, active worktrees, quota pacing) routing code tasks strictly through Shield gates
- [x] `/voice [on|off|speaker|speed|duplex]` end-to-end audio/UI verification

## Phase 4 — Native Tauri v2 Desktop App & Mobile Companion (Done)
- [x] Tauri v2 Windows desktop shell (`tauri-plugin-dialog` native folder picker, native WebView2 preview, tray/run-in-background, keep-awake)
- [x] Headless/remote Phone Companion approval & coordinator steering flow (`390x844` verified)
- [x] Final full-roadmap E2E verification, native `.exe` build check (`vectocode-desktop.exe`), and public-safety release audit

## Phase 5 — Live-Engine Hardening (Done)
- [x] Real async line-by-line stdout NDJSON / SSE streaming runs (`POST /api/threads/:id/runs` + `/cancel` + `WS /ws/events`) with `SecretMasker` and collapsible live run UI (`[data-testid="live-stream-card"]`)
- [x] Real two-phase `VectoFlow` (Planner -> Executor) and concurrent worktree `VectoHive` runner (`POST /api/hive/runs`) bounded by `ramHeavyBuildCap` with disjoint folder leases and `@verifier` promotion
- [x] Real cloud Realtime WS (`tokio-tungstenite`) and local HTTP Whisper STT + Piper 24 kHz PCM audio piping over `WS /ws/voice` + Web Audio mic/playback + Voice Transcript summary & drawer
- [x] Slim `--release` binaries (`target/release/vectocode-desktop.exe` `12.61 MB` and `target/release/vectocode-server.exe` `8.15 MB`)
- [x] Real non-mock live-fire CLI streaming smoke test (`agy / agy:gemini-2.5-flash` -> `VECTOCODE_LIVE_OK`) without `VECTOCODE_TEST_ADAPTER=1`
