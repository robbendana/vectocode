# Decisions to carry forward

Use this as a regression guide. Check the current [roadmap](../../../../docs/ROADMAP-CHECKLIST.md), [field guide](../../../../docs/DESKTOP-FIELD-GUIDE.md) and [conversation audit](../../../../docs/THREAD-DISPLAY.md) for live scope and format limits. If an explicit new decision supersedes one below, update the decision and its test in the same milestone.

## Keep work in reach

| Surface | Preserve | How a regression shows up |
| --- | --- | --- |
| Workbench | Silver Platinum, one menu beside history, File, Edit, View and Help. Keep a large reading area, compact chat, workspace summary, Review pins, grouped replies, voice and Fleet. Use the chosen accent for links. | A new header button repeats an existing route. A menu command acts on the wrong text field, terminal or draft. |
| Projects | Pinned once, project chats under projects, general chats separate. Keep Code Review and Security distinct from visual Review. Group lower-frequency tools. Archive is reversible from Settings. Confirm permanent thread deletion and leave project files alone. | A long thread name pushes controls away. A restored chat loses its working copy. A background update changes the active project. |
| Short windows | Reserve the brand and footer on desktop. Between them scroll the sidebar contents as one unit. Keep Settings, voice and EN/ES side by side. Test the top and bottom with Week and 5h expanded. | At 960 × 620 fixed voice and language controls used to float across usage. Verify the content scroller ends above the footer. Check a long list and both languages. |
| Brand | Display exactly one graphic in the open header. Use the standalone V at 860 px and below and the theme-specific wordmark above it. | The light wordmark already includes its own V. Test a light to dark change and both sides of the width breakpoint. |
| Native layout | Keep OS window decorations, resize and maximize for snapping beside other apps. Check a half, quarter, 480 × 360 minimum, full size, restore and a narrow center with Browser open. | Resizing only the browser viewport misses native layout issues. A hidden pane peeks through, a button leaves the window or the draft disappears. At 699, 700, 735 and 860 px check that the composer stays on one baseline and shortcut icons stay in one row. Check 861 px on the way back. Windows Snap requires Windows evidence. |
| Controls | Prefer a small icon and readable label. Treat secondary facts as text. Put sibling actions beside the row. Reserve prominent buttons for genuine decisions. Make hover, keyboard focus and selected states distinguishable. | A badge looks clickable. A pin button sits inside a drop target with button semantics. An inset white outline touches an icon. Never solve that by hiding keyboard focus. |
| Composer | Multiple files become a count with types and one expandable list. Keep clear remove targets, a simple terminal notice, draft and Send. A terminal command with attachments cannot run. Preserve the draft on cancel and delayed pickers. | Three horizontal files clip, an explanation looks like a command button, or the keyboard cannot reach file eight. Check the first visible filename after tabbing to the last row. Try Tab, Shift+Tab, Enter, Escape and changing the window size mid-draft. |
| Image editor | Fit the dialog to the image, leave room for the toolbar and cap both dimensions. Preserve aspect and drawing coordinates. Save a marked copy only after an explicit action. | A small screenshot opens inside a nearly full-screen empty frame. A portrait stretches, the action row falls below the fold or red and blue marks drift after resizing. |
| Review pins | Fixed charcoal disc, white number and a two-tone edge over every image. Preview, board and note agree. A thicker rim marks selection. | Accent or generic pressed styles can hide a marker. Verify draft, saved, selected and focused pins over black, white, accent, charcoal and a busy pattern. Moving a number inside the image must preserve the clicked position. |
| Voice mark | Center the painted V in backing pixels at 1×, 1.25× and 2×. | A centered canvas can contain an off-center drawing. Test the visible bounds. |
| Selection | Underline tabs once. Use an edge mark or accented icon for current rows and a check for saved menu choices. Keep radio controls, switches, actions and focus distinct. | A rounded wrapper behind Week or 5h still looks like a nested button even if its children are flat. Test the parent, both choices and the focused state. |
| Dedicated reviews | The sidebar stays. Use the center for the list and the right for detail. Use one back route. Stack list and detail at narrow widths. | Duplicate pull requests suggest two jobs. Offscreen fix controls, stale reports and a draft overwritten by a fix block release. |
| Timeline | One click to either end, message marks and continuous dragging. Use a small dot in a dedicated gutter. Keep focus on the dot and preserve drafts. | A horizontal accent crowds the text, a new token pulls the reader down, or a short thread shows an empty rail. Check tests/thread-reading.py. |
| Conversation | Make prose easy to skim. Support headings, lists, tables, quotes, code and ready-to-paste plain text. Preserve exact copy. Fold verbose activity, long values and paths. Keep decisions, blockers and errors in view. | Buttons replace links. A live update resets expanded work or restarts media. Enlarging the chat font enlarges every control. Check 19 px interface and 32 px chat independently. If large text demonstrably breaks a layout, check sizing and wrapping first. Reduce a maximum only when the size itself is the cause. Do not change text limits to mask an unrelated spacing or theme bug. |

WebKit can report the same integer width for the viewport and chat but miss an exact CSS equality. Preserve the one-pixel tolerance in both chat and upload rules. Verify the leading icons share a baseline with Send in a real snapped app. A visible Send alone missed a two-row regression. Use `tests/linux-tiling.sh` alongside browser geometry tests.

## Respect the destination

- An internal link opens the named item in the right project and working copy. Validate identifiers, refuse stale destinations, and leave unsent edits intact. A click may navigate. It cannot imply approval, execution, sending or publishing.
- Pastes over 4,000 Unicode code points become named text snapshots. Detect Markdown and HTML without executing them. Check emoji at the boundary. Import exported documents, slides, sheets, EPUB, PDFs and supported media locally. Label OCR and transcripts. Explain unsupported formats and incomplete extraction.
- Bring the requested asset into chat with a verified relative link. Offer inline preview or an explicit save. Check scope and protected paths on the server. Check the native copy destination, cancellation, byte count and collisions. Never launch a downloaded executable. Keep image consent distinct from transcription or OCR.
- Review feedback belongs to a specific version and source. Preserve pin position, grouped replies, open decisions and edit ownership. Separate model approval, applying a change, committing it and publishing it. In Fleet honor model pins, resources, permissions, dependencies and stop scope.
- Show measured and estimated context separately. Expose actual usage, cleanup, sources, tools and limits when available. Leave unsupported categories unknown. Code Review and Security state what was inspected, omitted or unavailable. A clean local check cannot establish complete security.
- Browser has its own visible plus and tab strip. Protect per-tab history, draft address and form state. Check stale targets, close, stop and connector revocation. Browser tools stay scoped to the managed browser. Computer actions go through separate desktop decisions. Never grant model access silently.

## Make speech dependable

Kokoro is the default recommendation. Keep Kitten and Piper available and Whisper distinct for dictation. Explain size, time estimate, disk, license and language before a download. Reuse the selected installed engine while warm. Measure cold startup, repeat requests, first audio and long passages separately. Start with a short phrase, queue ahead, and interrupt stale output cleanly. Normalize a narration copy for headings, punctuation, lists, units, links, long numbers and code. Preserve original text and meaningful prose. Separate Read aloud, dictated-turn readback and live call microphone ownership. Label simulated playback and never infer speaker quality from generated bytes.

For [Live Voice](../../../../docs/DESKTOP-REVIEWS.md#one-live-conversation) separate conversational intent, the engine’s observed facts and each destination model’s own work. Ask for current status without pausing a job. Keep quick replies direct. Avoid canned acknowledgments. Distinguish questions, corrections and side conversations. Require consent before sharing workspace details. Test duplicate titles, missing destinations, stale plans, voice interruptions, ended calls and idle-only mode changes. Never report an unconfirmed tool request as completed.

## Keep one owner and one visible state

- Give VectoSpark direct work. In VectoDirector the lead chooses when to consult approved helpers, reads their answers and owns the change. In VectoFleet, show assignments, their dependencies and which reports arrived. Helpers and assignments are different responsibilities.
- Keep the fifteen commands tied to actions. `/goal` adds completion criteria to any mode. Default time and call limits stay empty. Treat provider limits, permission and available slots separately. Let failed tests take precedence over optimistic model output.
- Use an inset microphone for long editable fields. See the [approved feedback](../../../../docs/PLATINUM-UI.md#dictation-feedback). Preserve a silent default and a single input owner. Test keyboard use, the narrowest tile and a quiet input.
- Keep [the signup example](../../../../docs/examples/signup.html) usable. Show a builder what changes on a narrow phone, how to check the result and how to get the app.

## Choose the test

Run from the repository root against a matching production build in an isolated profile. See [verification](../../../../docs/DESKTOP-VERIFICATION.md#reproduction) for dependencies and setup.

| Change | Start with tests under tests/ |
| --- | --- |
| Header, short footer, archive, browser, setup, minimum tile | desktop-menu.py, desktop-additions.py, workspace-summary.py, linux-tiling.sh |
| Copy, replies, links, activity, type size, context | thread-content.py, thread-links.py, thread-reading.py, ui-workflows.py |
| Files, OCR, marks, save | attachments.py, attachment-delivery.py, media-ui.py |
| Selection, Week and 5h, Settings, Vault, narrow findings | desktop-additions.py with selection-lint.js, desktop-menu.py, thread-links.py, rendered Impeccable |
| Live coordinator, model assignment and folder creation | voice-coordinator.py, ui-workflows.py, Rust voice_coordinator and voice::workspace tests |
| Review history, fixing, VectoCheck | desktop-continuity.py, desktop-additions.py, Rust vectocheck tests, engine-recovery.py |
| Director, goals, commands and teams | director-engine.py, workbench-commands.py, fleet-engine.py, fleet-scale.py, fleet-overview.py, fleet-activity.py |
| Field dictation, contrast and signup | mic-feedback.py, theme-contrast.py, signup-example.py |
| Speech | narration.mjs, voice-interruptions.mjs, phase3-voice-check.mjs |
| Review, Fleet, recovery and tools | review-board.py, phase2-review-check.mjs, ui-workflows.py, browser-tabs.py, desktop-continuity.py, engine-recovery.py |
| Desktop integration | workflow-coverage.mjs, parity-check.mjs, visual-check.mjs, platinum-references.py, phase4-e2e-check.mjs, Rust workspace tests |

For focused rendered checks, create a fresh ignored folder under private, set VECTOCODE_MENU_SHOTS to its absolute path and VECTOCODE_LINT_SHOTS to 1. Run the relevant suites including desktop-menu.py, desktop-additions.py, attachments.py and thread-reading.py. Read the JSON results and open the matching PNGs. Compare the same viewport, scroll position and focus state. Preserve screenshots only after reviewing their contents. Keep fixture results separate from owner tests.
