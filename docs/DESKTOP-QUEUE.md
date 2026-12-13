# Desktop continuity queue

**Pre-100 desktop scope** — Include [D01–D36 in the main roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) alongside the original queue. The new requests belong to this pass. Keep evidence and open items separate. For D21–D24 see [attachments and delivery](THREAD-DISPLAY.md#attachments-and-delivery). D25 applies the [Platinum UI checks](PLATINUM-UI.md#component-review) before shipping any new control. D26 covers the [conversation timeline](THREAD-DISPLAY.md#conversation-timeline). The desktop pass ends at D36.

## Reopened desktop milestone

Use [the guide](DESKTOP-REVIEWS.md) and [dated results](DESKTOP-VERIFICATION.md). Preserve all five workstreams together.

- **D14** Dedicated Code Review. Check local changes or a commit and inspect GitHub pull requests with comments and checks. Keep visual feedback separate.
- **D15** Dedicated Security. Select a project, inspect coverage, triage findings and reopen history. Distinguish local evidence from optional model advice.
- **D27** Live Voice. Check multiple projects without pausing work, route assignments to the intended threads, open a new project, switch idle modes and models, navigate and report confirmed results. Physical and signed-in checks remain separate.
- **D28** VectoCheck. Keep the local verifier and optional built-in tool policy independent of model calls.
- **D29** Flat selections throughout the workbench. Check both the selected element and its parent. Keep the smallest window usable. Numbered review pins retain a [dark surface and two-tone edge](DESKTOP-VERIFICATION.md#review-pins-and-high-density-displays--december-13-2026-utc) across accents.
- **D30** Fix in chat from either workspace. Retain the draft. Reject stale, ambiguous, repeated and mismatched targets.
- **D31–D33** [Three work modes, goals, commands and team capacity](WORK-MODES.md). Preserve approved helpers, separate copies and revision checks.
- **D34–D35** Measure contrast and test active microphones in the full app. Keep speech drafts editable and the stop tone opt-in.
- **D36** Keep [the product tour](../README.md), development installer and evidence aligned with the tested source.

Defer additional visual themes and VectoSpec integration. Neither belongs to this milestone.


[Handoff](WORKBENCH-HANDOFF.md) · [Visual standard](PLATINUM-UI.md) · [Reference gallery](platinum/README.md)
The [field guide](DESKTOP-FIELD-GUIDE.md) describes what is implemented. See [Linux evidence and open acceptance](DESKTOP-VERIFICATION.md) for tested scope. One row per request. **Active** means a requirement under implementation or verification. **Baseline** means preserve the behavior on this branch. **Approved** records design direction. None of those labels certifies the latest combined build. **Verified** applies only to the recorded check. Keep the older Linux evidence distinct from live acceptance.

## Fleet

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| F01 | Active | Recommend the smallest team that covers the goal. Explain every role, including repeated roles or an edge-case analyst. | Preview the selection, inspect each reason and remove a redundant assignment. |
| F02 | Active | Honor model pins, local-only scope, budget, provider and project policies, tools, quota and worker limits. | Wait if a pin is unavailable. Never change model, provider or billing route silently. Recheck after a queue wait. |
| F03 | Active | Confirm a reviewed plan once. Bind it to the project, chat, working copy, revision and assignments. | Test expiry, double submission, wrong target, changed rules and invalidated approvals. No unintended run. Expired and duplicate approvals refused in targeted tests. |
| F04 | Active | Show assignments, ownership, models, dependencies and blockers in a visual right pane with keyboard access. | Review an eight-role example and a 15-agent run. Distinguish concurrency limits from headcount. |
| F05 | Active | Stop one worker or an entire team. Keep completed work and show affected dependents. | Stop a waiting and a running worker separately. Verify unrelated work survives and released folders stay clean. In a 15-worker simulation, 14 completed and one stopped. |
| F06 | Proposed | Pause, resume, redirect, retry, replay handoffs and compare combined results. | Show only controls the engine can execute. Keep offline-only interactions labeled until verified in the app. |
| F07 | Active | Coordinate work across projects without confusing a voice batch with a Fleet team. | Check precise per-project ownership, separate working copies and explicit approval. Verify each result against the combined candidate. The local harness refused a Fleet request for the wrong project. Use separately approved assignments across projects. A single cross-project Fleet run remains unsupported. |

## Modes

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| M01 | Active | VectoSpark handles direct work. VectoDirector coordinates one goal. VectoFleet coordinates independent assignments. | Preserve saved routes and older sessions. Keep Careful, Balanced, Full Auto and Plan only separate. |
| M02 | Active | Director can follow an approved plan or adapt within the agreed scope. Path means hold the plan before editing. | Test initial planning, explicit approval, plan changes and cancellation. Verify no edits before acceptance. |
| M03 | Active | Let the Director lead ask one or several approved helpers for evidence. The lead owns the edit. | Verify scope, model identity, duplicate questions, usage limits, rejection and single-writer behavior. |

## Verification

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| M04 | Active | Require build, lint, tests, interface and usability evidence for AI changes in every mode. | Stale, missing, inapplicable and failed checks remain distinct. Validate actual revision, scope, new files and changed inputs. |
| M05 | Active | Offer an optional second opinion across all modes. Drop Ultra. Keep reviewer independence separate from job time limits. | Show reviewer and reason. No hidden fallback. An unavailable reviewer stays pending. Review the combined Fleet result. |
| M06 | Active | Keep routine checks deterministic and bounded. Use an approved AI only when judgment is needed. | No implicit tool access, billable calls or external actions. A spec or plan alone cannot prove the build. |

## Voice

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| V01 | Active | One call can refer to several projects, revise one assignment and return to the original chat. | A three-project rehearsal passed with local substitutes. Retest the changed engine. The earlier four-step voice batch is independent of Fleet size. Single call, three projects and one revised step passed with simulated speech. |
| V02 | Active | Launch the three work modes by voice. Keep decisions and review targets visible. | Confirm the destination and plan before launch. Test ambiguity, denial, stale sessions, duplicates and cancellation. |
| V03 | Active | Retain the silver V, one movable dock, live captions, original-chat transcript, separate mic and speaker, voice choice and speed. | Ensure no clipping or hidden controls, accidental mic starts, doubled audio or playback continuing after End. |
| V04 | Active | Support key-free local speech recognition and Kokoro output. Preserve existing Piper support. | Demonstrate installed models offline, disclose missing components, handle failed installs, validate licenses and package integrity. |
| V05 | Active | Add a switch to read completed answers to dictated messages automatically. Keep typed replies silent. | Test one playback per submitted turn, edited dictation, streaming, mute, interruption, retry, disabled state, project switch and replay. |
| V06 | Active | Keep local speech local. Never silently send audio to a different provider after a failure. | Test failure, permission denial, cancellation and delayed callbacks with no outbound audio. |
| V07 | Live test pending | Offer a local mic level check and playback tone. Document Windows acceptance. | Validate real Windows microphone, permissions, voice selection, speech timing and output on a clean installation. Owner will test physical voice hardware when a build is available. |
| V08 | Active | Support English and Spanish voice choices, doctor checks for missing packs and a clear installation path. | Record installed versions and languages actually heard on each platform. Check first use, retry and switching voices. Fresh-profile installation and local synthesis passed with Kokoro, Kitten and Piper. The microphone and listening checks remain open. |
| V09 | Active | Keep the active voice call connected to the exact review target. Separate a private spoken note from a command to revise a mockup. | Test a marked logo, a changed version, canceled and partial speech, wrong chat, absent local speech and deliberate resume. Confirm no unintended send. |
| V10 | Active | Request a wireframe or mockup by voice, see it on the board, revise it in the same call without pressing Dictate, then compare. | Rehearse creation, revision, comparison and denial using a controlled model. Keep live provider and microphone results separate from simulation. |
| V11 | Active | Discard the playback and session updates of an interrupted or replaced turn. Keep the saved transcript and let new speech through. | Test interrupt and immediate follow-up, a new call, ending a call, and entering and leaving Review before the old response arrives. The local regression covers interruptions and speaker ownership. Hardware remains a separate check. |
| V12 | Active | Manual input returns to mute after one completed utterance, with no interruption of the call. Automatic input stays available in hands-free mode. | Exercise both PCM and opt-in browser recognition. Reject late callbacks. Check the control description in English and Spanish. |
| V13 | Active | Use the recorded output engine when labeling a saved local voice session. Preserve existing saved titles. | Test Kokoro, Piper, cloud, unknown and legacy events. Confirm real voice availability separately. |

## Human review

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| R01 | Verified | Compare official OpenAI, Claude Code, Claude Projects and Claude Artifacts review workflows. | Cite first-party pages and distinguish documented patterns from VectoCode design decisions. |
| R02 | Active | Use one Review board for designs, app screens, previews and generated artifacts with readable full-size detail. | Identify the active chat, target, review state and version. Keep the last usable view when a replacement fails. |
| R03 | Active | Select text in chat, documents, code and diffs. Type or dictate an inline comment and correct it before sending. | Only the reviewed words are submitted. Preserve the selection and surrounding context on retry. |
| R04 | Active | Place a keyboard or pointer pin on a screenshot, design, app window or preview. | Bind the position to the right version and viewport. Check resizing, zoom and draft recovery. |
| R05 | Active | Render documents and slide decks locally. Reference a passage, page or slide. | Test actual supported files with local tools. State missing converters and format limitations without changing originals. Linux tests reached page 77 in a PDF and page or slide 40 in Word and PowerPoint samples. |
| R06 | Active | Review animations, video and audio at a specific moment or range. | Confirm timeline precision and playback, pause and return to the anchor, and avoid sending an entire source unnecessarily. Timed speech and selected JPEGs reached a stand-in model. Clip timestamps have limited precision. |
| R07 | Active | Separate viewing and commenting from editing, grouped feedback and approvals. | Confirm access, version and exact target. Reject stale, duplicate, cross-thread or partial delivery. Preserve drafts after close. |
| R08 | Active | Return feedback to the right chat. Compare a revision, accept, request changes or reopen an unresolved item. | Verify the complete round trip and distinguish human acceptance from automatic tests or an AI second opinion. |
| R09 | Active | Keep direct editing available only where the underlying format supports it. | Label view-only formats, preserve originals and flag unsupported editing or conversion clearly. Document tests reached slide 31 and checked the view-only copy. Do not expose editing for formats without a supported writer. |
| R10 | Active | Keep long local video usable without uploading the raw file. Process still frames and speech in bounded sections with clear time ranges. | Exercise real speech and frames, large-file seeking, missing tools or audio and continuation beyond the first sample. Check local-only behavior. |
| R11 | Active | Let users inspect and jump to timed frames or words. Provide the exact selected context to the right model within supported limits. | Verify what reaches the actual request. Never substitute a raw upload or claim unsupported provider behavior. |
| R12 | Active | Jump directly to later pages in long documents and slide decks without rejecting the entire file at page 31. | Verify first, boundary and final pages in the assembled board. Check protected files, limits and failures without losing a draft or opening the wrong version. |
| R13 | Active | Redesign the complete feedback flow using the approved Platinum look. Keep the main artifact readable, favor familiar icons and move precise coordinates out of the common path. | Compare the same checkout at 1490 by 920. Test cues for empty, writing, saved, sent, returned, resolved and reopened states. Verify focus, keyboard, narrow and zoomed windows. |
| R14 | Approved direction | From a comment icon, click a point or drag an area. Use distinct markers and a compact note at the selection with optional voice and clear send choice. Let users collapse the thread and find all comments. | Verify multiple markers, click and keyboard placement, reopening, cancel, edge placement, no accidental send, and no obstruction of the selected location. Distinguish private notes, agent delivery and approval. |

## Quality

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| Q01 | Active | Repair the earlier 36 distinct lint warnings and review formatting across 28 files. | Run formatting, strict Clippy, compile and tests on the same candidate. Explain remaining exceptions. |
| Q02 | Active | Keep the original 425 and the separate 133 scenarios linked to their evidence. Add new workflow cases separately. | Validate the new controls, events and API routes. A previous pass stays tied to its build. The 30 earlier ideas are outside the verification total. Original 425 scenarios and 133 later scenarios belong to prior evidence. Additional coverage is tracked separately. |
| Q03 | Active | Rerun combined Rust, desktop, browser, audio, review and recovery suites with disposable data. | Use one source manifest. Check realistic parallel workloads, no abandoned workers and no cross-project drafts or disclosure. |
| Q04 | Live test pending | Verify the desktop on physical Windows, real providers, actual CLI capacity, custom connectors and an approved test project. | Isolate credentials and require separate consent for spending, real publication or sensitive data movement. Keep unverified environments open. Owner will test on Windows when a build is available. |
| Q05 | Active | Preserve source, build, proposals, visual proof, test records and one resumable checklist. | Verify hashes against a frozen copy before delivery. Keep the tested Linux baseline and emerging changes separate. |

## Carry forward

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| B01 | Approved | Approved Platinum three panes, project navigation, independently resizable panes, expanding browser, voice dock, Changes controls, all 15 Settings pages. | Compare the next desktop to the approved reference and recheck narrow layouts, icons, accessibility, focus and customization. |
| B02 | Baseline | Usage by provider, context indicator, real compaction, model selection, connectors, inherited CLI tools, custom MCP, workspace and project plugins. | Retest scopes, project exclusions, grants, revocation and unavailable providers. Preserve honest estimated or unknown usage. |
| B03 | Baseline | Recover interrupted runs and drafts, protect Git and branches, checkpoints, scheduling, shell permissions and background work. | Rerun the recovery, review, consent and late-event checks. Do not claim a full restart preserves an unsent draft. |
| B04 | Approved | Keep brushed Platinum branding, original lettering and configurable Appearance throughout the desktop. | Keep personal choices, custom colors, readable contrast, type and safe reset. Preserve source and branding assets. |

## Deferred

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| L01 | Parked | Phone app. | Desktop first. |
| L02 | Parked | Separate 100-improvement pass. | Wait for the user's explicit decision to start it after this desktop round. |

## Legacy audit

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| A01 | Active | Inventory the existing product across engine, desktop, user interface, tests and documentation. Check previously advertised functions against real behavior. | Record known legacy features, duplicates, substitutes and unsupported promises. Tie each finding to code or a demonstration. |
| A02 | Active | Improve outdated features or consolidate redundant ones where behavior is equivalent. Preserve existing data, shortcuts, contracts and compatibility. | Record what changed and what stays with reasons. Require regression evidence for removals and flag uncertain cases for review. |

## Main chat

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| C01 | Active | Select words in a conversation to reveal a compact Reply and microphone control directly above them. Expand in place with the exact passage, editable reply and send. | Test keyboard and pointer across formatted text, scrolling and repeated phrases, no lost main draft, failure and retry, explicit send, and reply to the correct chat and message. A trimmed selection can open its own reply editor. Keep the main composer intact. |
| C02 | Active | Dictate a reply into the same inline editor. Use edited wording only and leave microphone ownership unambiguous during a call. | Test permission denial, cancellation, voice already in use, changed conversation and late results. Show both steps at full size. |

## Continuity

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| B05 | Checkpoint | Preserve the complete Platinum UI, assets, source, screenshots, interaction examples and reconstruction steps in Git. | Recheck the Git tree, source inventory and both examples after every change. |
| B06 | Approved | Retain numbered point and region pins, compact comments, voice corrections, version comparison and inline typed or spoken replies with batch feedback. | Test narrow views, approvals, stale notes, focus, keyboard and privacy. |
| Q06 | Checkpoint | Keep important progress on an isolated GitHub branch for continuation in another editor. Preserve main. | Pull back the exact commit and verify its tree before making claims about the backup. |

## Layout

| ID | State | Requirement | Check before closing |
| --- | --- | --- | --- |
| B07 | Verified | As the right pane widens, keep the chat readable. At the tightest split, show compact icons around the central composer with room for typing. Keep conversation text readable and long activity content inside the center. | Check the 529-pixel center reference, both extremes, full-screen and return with the draft, the controls, keyboard names and normal widths intact. Chromium confirmed the 529 and 410 px splits, expansion, draft preservation and no overlap. |
| B08 | Verified | Offer a contextual summary dropdown in the header. Group working copies and changes, outputs, agents, sources and available environments. Use real state and clearly identify the active scope. | Test the right chat, nested projects, stale responses, keyboard dismissal, navigation to each section, empty data and the maximum split. Keep private data and credentials out of the menu. Four browser groups passed with controlled responses, including the latest worker status. See the verification record for tested scopes. |
| B09 | Approved | Keep File, Edit, View and Help on desktop. Prefer a single menu button when the header becomes crowded. Keep chat width, summary, project and branch visible. | Test focused text versus terminal commands, disabled actions, accessibility, window close versus quit and platform conventions. Confirm every command in the actual shell. The desktop uses a single button. Verify platform-specific menu behavior separately. |
