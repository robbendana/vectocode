# Desktop verification record

**Pre-100 desktop scope** — Include [D01–D36 in the main roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) alongside the original queue. The new requests belong to this pass. Keep evidence and open items separate.

## Linux preview dev2 · December 13, 2026 UTC

[Application revision 35dfa8c](https://github.com/robbendana/vectocode/commit/35dfa8c15217c649424ac8d8c09cec2b50110578) includes the 18 previous desktop commits after `15cd953`. See [the complete scope](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) and [the work modes guide](WORK-MODES.md). This report records checks on a Linux preview. The final documentation and checksum update leaves the app sources untouched.

### What went into this build

| Area | Evidence |
| --- | --- |
| Earlier work, D01–D30 | Verified ancestry through `72056de`. Rechecked project and draft recovery, browser tabs, reactions, archive, settings, file delivery, document and slide previews, inline feedback, the timeline, Code Review, Security, VectoCheck and return to the original chat. See [the original tests and boundaries](#dedicated-reviews-and-voice-coordination--december-13-2026-utc). |
| Modes and commands, D31–D32 | Exercised 15 primary commands in each mode and checked compatibility handling. The lead consulted two approved helpers, finished another task alone and rejected stale approvals. An actual failing test overruled a simulated positive review. A retry had to pass. Changed checks, stalled progress, pausing and resuming were tested separately. |
| Fleet, D33 | Checked proposals, distinct reviewer, capacity, queued permissions, stops and dependencies. Forty local stand-in processes overlapped in separate Git copies. A two-slot policy queued the others in preview. The combined copy received the goal checks. The visual fixtures covered 20, 30, 40 and 64 assignments, keyboard controls, elapsed time, real report events and reduced motion. |
| Interface, D34 | Source Impeccable passed. All 85 rendered reports were empty, including advisories. The paired contrast checks returned zero failures. Two sweeps of 240 states exercised chat and Team goal across light, dark, custom colors, accent choices, font sizes and two widths. Thresholds were 4.5 to 1 for regular text and 3 to 1 for meaningful graphics. Checked all 143 source and asset hashes. Replayed both Platinum examples and preserved all 49 original references. |
| Voice and dictation, D35 | The local server exchanged voice tool messages with Gemini, OpenAI and xAI simulators. Verified same-title chats, pending approvals, rejected duplicates, interruptions and mute. Five focused mic cases covered recording, transcription, preserving drafts, reduced motion, live mute and the saved sound preference. The approved default is silent. |
| GitHub tour and delivery, D36 | Checked links and screenshots, the mobile signup example at six widths and two text sizes, and the README with details open and closed. Built the interface again from `git archive 35dfa8c` using the lockfile. All 35 output files matched the extracted installer. Both installed executables matched the release build byte for byte. |

An independent UI review flagged the presentation of Send during dictation and feedback while waiting for transcription. Both were addressed. Impeccable also reported a long explanation below Fleet assignments while returning a successful exit code. The paragraph now wraps at 65ch. The capture check reads the JSON report and rejects any remaining finding.

The first full visual check attempted to send before a project-free chat had loaded its settings. A deliberate 1.2-second delay reproduced the refusal. The test now waits for this profile’s Balanced permissions, submits once and verifies exactly one chat in the correct location. The ordinary and delayed runs both passed with the same packaged binaries. The app’s permission check stayed intact.

### Test results

Formatting and strict workspace Clippy passed. All 195 Rust tests, 100 main UI workflows and 62 focused UI cases passed. The workflow inventory checked 110 paths, 432 actions, 543 controls, 50 settings, 15 primary commands and 195 server endpoints. The package passed launch with an isolated profile, restart, standalone launch, native halves, maximization, restoration, quarter tiling and quit. The standalone app served the same assets. See [reproduction](#reproduction).

| File | SHA-256 |
| --- | --- |
| `vectocode_0.1.0~dev2_amd64.deb` | `bcf9f3eb610d302f3ee70a29df0bfa2c6bd011719d6e1faf2ec3a44041c9101c` |
| `vectocode-desktop` | `cfd9f7ac1893b7270a4cee222943104274f4a7c984cc785030d5af5f5269600f` |
| `vectocode-server` binary | `cd5c3c91d0e19f33523fd5477fb199c0d1563b06292f504ec21e2e6e2aa787a6` |

The package is an unsigned Linux amd64 preview. The Debian package version suffix distinguishes it from dev1. The app version remains 0.1.0. These hashes identify this build. Packaging times and compiler versions can affect a rebuild.

### Remaining checks

Physical microphone and speaker behavior, real-time latency, signed-in model and GitHub workflows, Windows and macOS still need their own tests. A local simulation does not establish provider reliability, the number of full models a particular machine can run, or continuous operation over a 24-hour goal. The build still reports a Vite bundle-size advisory. See [open acceptance](#open-acceptance) for platform and scope details.

## Review pins and high-density displays · December 13, 2026 UTC

Follow-up to `ca72170` for D25 and D29. A shared rule for selected buttons stripped the background from a selected Review board pin. The preview also inherited the workspace accent. The two surfaces now share a fixed charcoal disc, white digits and a two-tone perimeter. The board, preview and note list keep the same number. Selection thickens the rim. Keyboard focus has a separate outline.

[Pin visibility test](continuity/pre-100/pin-contrast.png) shows white, black, charcoal, Glacier blue and patterned image areas. The second pin is selected. A second reviewer verified the markers in both themes. The image edge test checks that the number stays in view while the saved coordinates still identify the original point.

The Live Voice canvas previously positioned the artwork using half the layout width and height even when its backing store was larger. The new test measures the painted mark at 100%, 125% and 200% display scaling. The voice and pin regressions failed on their earlier implementations and passed after correction. The visual pass also clarified the board title and shortened the pull request search prompt.

- Run `python3 -B tests/review-board.py` for the real local server and Playwright checks. In `tests/ui-workflows.py`, run `Workbench.test_review_retries_and_ownership` and `Workbench.test_voice_mark_center_at_display_scales` for the edge and voice regressions.
- The release UI build, Impeccable source lint, 96 main workflows, 55 focused cases and the separate board suite passed. The 64 rendered workbench reports, four board resize captures and two pin contrast checks contained no findings. Checked 49 original reference files, 139 hashes and both example replays. The original reference images are unchanged.
- The extracted desktop, server and UI matched the release build. The packaged app passed launch, recovery, two browser tabs, quit, the seven local end-to-end checks, side-by-side tiling, quarter tiling, maximize, minimize, restore and 480 × 360 alignment on Linux. The updated unsigned `vectocode_0.1.0~dev1_amd64.deb` has SHA-256 `b85a1f0dabf58effd5e9883b9b82eb66e6848bdd458723adaa589e4b21790773`.
- The Vite chunk-size advisory and the device, Windows and provider checks listed below still apply.

## Dedicated reviews and voice coordination · December 13, 2026 UTC

The [desktop guide](DESKTOP-REVIEWS.md) covers D14–D15 and D27–D30. The prior skill checkpoint is `7f524be`. The source, tests and build evidence for this milestone are together on the backup branch. The Linux package is an unsigned development build. No phone changes, release or 100-improvement pass are included.

### Results

| Area | Evidence from disposable profiles |
| --- | --- |
| Review and Security | Checked local changes, a commit, project files and a selected folder. Exercised stored history across restart, separate working copies, scope rejection, decisions and a simulated second opinion. The inbox used synthetic pull requests, files, comments and checks. A second reviewer caught duplicate entries, repeated back navigation, date wrapping, an ambiguous count and a clipped action. The revised view shows one entry per request, one back route, a remainder count and the action in the smallest tile. |
| Fix in chat | Two chats had the same title, project and checkout. Both kinds of report started a simulated run only in the originating thread. Tests refused another thread, stale content, dismissed items, invalid indices and repeat requests. The UI preserved a typed draft through both handoffs. These runs prove routing. They do not certify a model’s repair. |
| VectoCheck | The pinned native validator evaluated a local project rule. The policy rehearsal exercised allow, ask and block. A fresh profile had the guard off. A server with no desktop confirmation could not grant access. No model was called for rule evaluation. |
| Live Voice | The real server exchanged messages with three local WebSocket doubles for Gemini, OpenAI and xAI. The tests exercised all ten tool names, opted-in setup, same-title threads across three projects, pending decisions, rejection of duplicate and missing targets, routing and teardown. The first call applied a reviewed batch. Two simulated jobs launched and Fleet waited for team review. The other calls tested cancellation. Separate Rust checks covered folder choice, existing-folder refusal, thread creation, mode changes and expired calls. Browser tests covered stale navigation handles and returning to a draft. |
| Voice and files | The older audio check looked for the speaker on the previous Realtime message format. The revised check requires the output voice, audio formats, duplex detection and opt-in behavior. An older recovery test expected all file drops to fail. It now verifies exact text from a supported drop, refusal of unsupported content and bare file names, and distinct native paths with identical names. Both corrected suites passed. |
| Visual design | Impeccable source lint and 64 rendered checks returned no findings. The set covers 48 baseline states plus eight review states in each of the two Glacier variants. Tested selected elements and surrounding groups separately. Fixed the spare Vault selection fill and clarified the smallest Security heading. Verified 49 reference files, 139 source and asset checksums and two offline replays. No approved screenshots were replaced. |
| Native tiling | XFCE placed two real applications in separate 735 × 886 halves. VectoCode maximized, restored, minimized, returned, tiled to 735 × 426 and resized to 480 × 360. A width equality missed the WebKit compact rule even when both reported widths were 735. A one-pixel tolerance restored one row. The stricter test rejected both old captures and passed all three native sizes. It measures the two leading icons against the Send control. |
| Combined checks | 190 Rust tests, formatting and Clippy with warnings denied passed. Production UI build, TypeScript, workflow inventory and mutation checks passed. 95 main workflow cases and 55 focused desktop, menu, summary, attachment and reading cases passed. Additional local runs covered the five pack tests, narration, interruptions, document delivery, browser tabs, media, visual review, plugin and Fleet workflows, recovery, parity, the visual walkthrough and the local phase checks. |

### Package and remaining acceptance

`vectocode_0.1.0~dev1_amd64.deb` SHA-256 `10758df15236e3682484518ca468e4e020129b6de86d660c10639e7956954543`. The extracted server, desktop and UI files matched the compiled output. The standalone launch loaded its embedded UI, the packaged server passed recovery and coordination checks and the desktop quit cleanly. The Vite build still reports a bundle-size advisory. This is independent of Impeccable.

Verify Windows Snap Layouts, installed CLI sign-ins, a real GitHub account with team access, physical audio and long provider calls separately. Listen for latency, gaps, interruptions and unexpected responses to side conversations. A local test double cannot check call quality or a provider’s current service behavior. Workspace coordination covers the [listed actions](DESKTOP-REVIEWS.md#one-live-conversation). It cannot operate arbitrary controls or make its own approval decisions.

## Conversation timeline · December 13, 2026 UTC

[Desktop](continuity/pre-100/thread-timeline.png) · [480 × 360 tile](continuity/pre-100/thread-timeline-tile.png) · [How to navigate](DESKTOP-FIELD-GUIDE.md#move-through-a-long-chat)

### Linux evidence for D26

- GitHub returned `8135a2c39c6a9c76e43721119dabb4fcdea4f346` for D21–D25. The fetched tree matched `5163017fbdf0fffaf868d7a60404007e7c1d3bb2`.
- A 21-message conversation supported one-click jumps to the first message, a marked turn and the latest output. At 735 × 426, 480 × 360 and back to 1440 × 900, the draft remained intact and the controls stayed between the header and composer. With a simulated live run the view held 45 px above the end during an update. After jumping to the latest output it followed the next update.
- The Spanish timeline appeared after a short answer grew and disappeared when it fit again. Dragging beyond the track reached the requested position within a single long reply. A 161-message test kept consecutive messages reachable by keyboard in the smallest tile.
- A horizontal accent crowded the text. A second reviewer checked the revised dot at full size and in the smallest tile. The interaction tests independently checked pointer, keyboard and focus behavior. Run `python3 -B tests/thread-reading.py -v` against the built UI to repeat the checks.
- The first combined run failed while decoding a partially written test capture. The local CLI substitute now publishes its capture by renaming a completed file. The full text and stored document comparisons are unchanged.
- The rerun passed both CLI substitutes with complete Unicode input and retained text, the 66 MiB download and refusals, five targeted workflows, parity, narration, interruption and media checks. Seven focused desktop suites passed 51 tests, including 11 reading tests. The inventory covered 110 paths and 410 actions. All 39 rendered Impeccable reports were empty. The offline replay passed along with 49 reference files and 136 source and asset hashes.
- The D26 Debian package SHA-256 is `845ccbab807a1bf3ec34890abe3eb7af94258ca9ae664f5ee71c1f6ee2faaf5b`. Both installed binaries and the UI matched the tested release. Packaged continuity, recovery, two browser tabs, clean quit, all seven end-to-end checks, Linux halves, quarter, minimize, maximize, restore and embedded asset comparison passed.

### Repository handoff

GitHub returned `b64752a2c5d4f119cb1dd87c6c485558a1b42495` for the packaged UI and the fetched tree matched `be9fb0f9f77c36d707636571d1f4790ed46f691d`. The [project skill](../.agents/skills/vectocode-desktop/SKILL.md) was checked in a disposable source archive without private files or installed UI dependencies. Its inventory reported 26 requirements and the history reader flagged missing ancestry. In the full checkout, the 14 patches from the release through D26 were replayed individually in a temporary index. Each result matched its committed tree, including binary changes. These checks cover portability of the material. No specific downstream model was run.

### Open acceptance for D26

Check [hardware and account behavior](#open-acceptance) separately. Linux tiling does not verify the Windows Snap flyout. Browser-based timeline checks used synthetic conversations and run events.

## Files, reading and desktop layout · December 13, 2026 UTC

[Paste](continuity/pre-100/compact-upload.png) · [File list](continuity/pre-100/compact-files.png) · [Large type](continuity/pre-100/compact-files-large.png) · [Markup](continuity/pre-100/marked-image.png) · [Sent image](continuity/pre-100/image-in-thread.png) · [Project file](continuity/pre-100/inline-output.png) · [Sidebar](continuity/pre-100/sidebar-top.png) · [Usage](continuity/pre-100/sidebar-bottom.png)

### Linux evidence

- **D19 and D20.** The backup branch returned `c5926ffa6e68050568a52ea542367f41660e1781` for internal links and `9a960ca444612f4c27a23e2f8d67290a749aa0c6` for reading and activity. The earlier reading package had SHA-256 `c23c2b1271772d4ff9b98771a9bb77953ca37bf15b854571edf3b144a8dc61ef`. Six link cases checked destinations and refusals. Eight reading cases covered 32 px text alongside a 19 px interface, a 410 px chat column, long prose, mixed scripts, folded work and failures. The message and toolbar sizes were measured independently.
- **D21 and D22.** Paste tests covered 4,000 code points, emoji, larger TXT, MD and HTML snapshots, draft switching and refusal to run a terminal command with attachments. Local test documents included DOCX, XLSX, EPUB, PDF and PowerPoint. OCR recovered the sample heading on scanned pages and image-only slides without an external request. Generated WAV and WebM used a transcription substitute. A real server handed a long Unicode document to local Codex and Claude substitutes through standard input and retained the text. No paid accounts were used.
- **D23 and D24.** A 720 × 320 drawing surface fit a 746 × 440 dialog. Landscape, portrait and small images preserved proportions through the minimum tile and restore. The marked JPEG matched the approved send and reopened in chat. The desktop save command was exercised with a dialog substitute, plus a real Rust file-copy test. A synthetic 66 MiB APK transfer preserved the bytes. Missing, protected and out-of-scope files were refused.
- **D25, independent review.** A second reviewer found a nested pin target, cramped file controls and a short-window collision with language and voice. File labels and secondary details now use flat rows. The pin target and markers are siblings. The sidebar scrolls between the brand and Settings footer. Keyboard focus leaves space around labels. A light-theme regression showed both brand assets. The corrected view displays a single V and all three visible filenames after tabbing to file eight. The reviewer rechecked these views separately from lint.
- **[Split composer](continuity/pre-100/split-composer.png).** The rebuilt Debian package (SHA-256 `c700972381141554f4f85ca03ddfa0b49a67062987c2813488a6a41613f6f217`) matched the built binaries and web assets. Linux tiling passed with Send visible at 735 × 426 and 480 × 360. Packaged continuity, recovery, two browser tabs and all seven media checks passed. Seven focused desktop suites passed and all 37 capture checks were clean.
- **Combined checks.** Formatting, strict workspace Clippy and the serial Rust workspace suite passed with 148 core, 6 desktop, 10 server and 22 integration cases. The UI build ran the Impeccable source check, workflow inventory and type checks. The approved examples replayed offline. The test inventory covered 109 paths and 410 actions. The integration pass included 23 targeted workflows, a 22-capture visual walkthrough, provider recovery using substitutes, the parity suite, narration and seven voice and media steps. Two canceled replies stayed silent, the next two played once each and eight transcript entries were retained. Reruns and overlapping fixtures are not additional unique cases.

### Open acceptance and limits

The [owner and platform checks](#open-acceptance) still apply. Confirm the native Save dialog, clipboard, real speech, provider delivery and Windows Snap on the target computer. Test actual listening on slower hardware. Pending warm-up and a long CPU-bound read can still delay audio. The local review and security checks cover the reported changes only. Export older Office files and Google shortcuts before import. OCR can miss text. Video and audio import extract supported speech tracks. Recent sent images remain available in the active session. A project-file link depends on the model locating the correct working copy. See [delivery limits](THREAD-DISPLAY.md#attachments-and-delivery).

### Recheck these changes

Use the build and isolated profile in [Reproduction](#reproduction). The document fixtures also require FFmpeg, Pillow, ReportLab, python-docx, python-pptx and openpyxl. Run the private clipboard check only on a disposable display. For rendered lint, use an isolated test profile and a new capture directory.

```sh
python3 -B .agents/skills/vectocode-desktop/scripts/checkpoint.py
python3 -B tests/attachment-delivery.py "$VECTOCODE_SERVER_BIN"
export VECTOCODE_MENU_SHOTS="$(mktemp -d)"
export VECTOCODE_LINT_SHOTS=1
for suite in desktop-menu desktop-additions attachments thread-reading
do
  python3 -B "tests/$suite.py" -v || exit 1
done
unset VECTOCODE_LINT_SHOTS VECTOCODE_MENU_SHOTS
```

## Main conversation · December 13, 2026 UTC

[Conversation audit and sources](THREAD-DISPLAY.md) · [Mixed answer](continuity/pre-100/thread.png) · [HTML preview](continuity/pre-100/thread-html.png)

### Verified on Linux

- The D18 source is `8ac1438d03a679fd91c50e8e711db0b385bae7d7`. GitHub returned tree `ab561beafecbed6bf590cfc9892cbeb8bad417d7`. The prior D01–D17 evidence below still applies to the unchanged Rust source.
- All eight conversation cases passed with the final production UI and a private display. A real Chromium Copy followed by Ctrl+V returned the intended note, code and tab-separated table. Other cases used a clipboard substitute to check exact whitespace, whole-message Markdown, folded tables, formula-like cells, denied access and keyboard actions. A numbered step initially swallowed an indented text block. The regression test now covers a nested list, a separate Copy text action and an inline pipe inside a table cell.
- Generated PNG, WAV and WebM fixtures opened only on request. Unsupported links stayed inert. Selecting a relative path opened Files in the active working copy. The HTML preview showed the heading, discarded the script and image and made no external request. A live refresh initially closed previews. The tests now check that the same audio element and HTML preview survive polling, with the draft intact. Long code and command output folded. The test resized through 960 × 620, 480 × 360, 683 × 690 and 1440 × 900.
- During integration the complete 94-case workbench suite passed. After the live refresh and reaction changes, all seven desktop additions, six menu scenarios, four workspace summary checks and twelve targeted workflows passed. Review exercised generated 40-page or slide documents and the local media player. Speech normalization, both interruptions and all seven voice and media checks passed. The workflow inventory covered 108 paths. The final reference audit checked 49 files and 129 checksums and replayed both offline examples. All seven parity checks and the visual walkthrough passed.
- The transcript walkthrough now waits for the saved session panel to appear. The voice fixture waits for the intercepted request before replying. A private screenshot folder was read-only inside the isolated display. Captures ran separately from the clipboard test. The expanded 47-case rerun passed after the fixture correction.
- The extracted unsigned Linux amd64 package had SHA-256 `4e38a37385af5bd8758dc2a8d6f3dd1f847fbdfabe66c8632946ccd84b60d5a5`. The release binaries and tested UI matched. Continuity, recovery, two real tabs, menu quit and all seven end-to-end checks passed. An intermediate package had older embedded assets. The final standalone assets matched. Two windows tiled to 735 × 886 each. After maximize, restore and minimize the Send control was visible on the first sample at 735 × 426 and 480 × 360.

### Still to check

Run the [owner and platform checks](#open-acceptance) below. Verify the native clipboard in each desktop webview, platform codecs, assistive technology and long answers from signed-in providers. Test physical speaker timing separately. Static HTML previews intentionally omit supplied styling, scripting and remote resources. Unknown formats remain source.

## Integrated desktop candidate · December 12, 2026

Started at `20de529` after checking the interruption fixes, the [voice test](../tests/voice-interruptions.mjs) and [menu proposal](proposals/desktop-menus/VectoCode-Desktop-Menus.md). The [pre-100 roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) and [field guide](DESKTOP-FIELD-GUIDE.md) cover the current implementation. The earlier entries below are historical.

The verified D01–D17 source is `1f833a1cd76989ec33472de19974a332df875752`. The GitHub readback matched tree `58bb2f571a3d4cea63af650d8f339e5639801874`. Main was unchanged. This checkpoint precedes the D18 thread changes.

### Evidence from Linux

| Scope | Observed with disposable data |
| --- | --- |
| D01–D03, D09, D17, B01–B09, C01–C02 | All six desktop menu scenarios passed, including English and Spanish, shortcuts, terminal focus, disabled actions and a delayed clipboard read. Chat and address drafts survived switches between 480 × 360, 683 × 690, 960 × 620, 1440 × 900 and 640 × 660. With 60 long thread titles, the last thread and tools stayed reachable at heights of 900, 620 and 360. Focused tests used a desktop bridge substitute. |
| D04–D05, V01–V13 | A new test profile installed all four packs from pinned downloads. Kokoro, Kitten and Piper returned nonempty 24 kHz audio. Whisper exercised its decoder with synthetic silence. A simulated player scheduled consecutive clips and canceled them together. Narration fixtures covered prose order, punctuation, headings, dates, lists, units, tables, links, code and long numbers. |
| D06–D08 | UI tests covered reaction search, canceling removal, archive search and reopening. A real SQLite profile persisted pin, reaction and archived state through restart. The server refused stale edits and wrong scopes. Thread deletion left project files intact. Context tested 118,000 estimated tokens against a 200,000 budget with 41% free and unavailable provider detail. |
| D10–D13 | Real headless Chromium and two local pages retained history and a form value. An explicitly registered test connector navigated the current tab. A stale close was rejected. Closing the final tab stopped the browser. Disconnect blocked subsequent tool use. A non-desktop client could not grant itself computer input. |
| D14–D15 | Local changes in a temporary Git repository produced distinct review and security reports. Checks covered staged and unstaged line numbers, excluded new files, invalid kind and scope, last-ten history, persistence after restart and absence of the test source marker. The UI fixture jumped to the matching added line. |
| F01–F05, F07, M01–M02, M04–M06 | Local substitutes covered exact model pins, independent review, stale approvals, scope, dependency stops, policy changes while queued and retained completed work. Stop-all released reservations. The approved Path flow waited for a decision. Rust cases covered verification across modes, separate review, current inputs and stale evidence. Cross-project voice dispatch remains separate from a Fleet run. |
| R01–R14 | Review covered point and area notes, keyboard controls, pinned versions, text selections, media positions, draft protection and cancellation. Document fixtures exercised page and slide navigation, including slide 31. Unsupported formats are view-only. The media test extracted real frames from local samples, bounded long input, avoided provider calls and exercised a sparse file larger than 2 GiB. |
| A01–A02, Q01–Q06, D16 | See [legacy audit](continuity/VectoCode-Desktop-Legacy-Audit.md). Recovery covered failed providers, revoked tools, terminal shutdown, branches, interrupted work and saved instructions. The historical sets of 425 and 133 cases remain separate. This run did not recount them as new tests. |

### Build and regression checks

- Rust formatting and Clippy with warnings denied passed. The serial workspace run passed 148 core, 5 desktop, 9 server and 22 integration tests. A previous parallel run had an intermittent cleanup failure. Serial results above refer to the complete rerun.
- The reference audit verified 49 files including every Settings category and 127 UI source and asset checksums. Both offline examples replayed with no external requests or microphone access. The saved screenshots under [pre-100](continuity/pre-100/) came from the new tests. The Platinum originals are unchanged.
- The two interrupted voice replies stayed silent, each follow-up played once and eight transcript entries were saved. The local voice and media suite passed all seven steps. The hardening run used the four local checks. The live provider step was excluded.
- Review ran against locally generated 40-page PDF, DOCX and PPTX samples, including jumps to pages 31, 40 and 2. The plugin test initially raced the empty list. It now waits for the loaded list and passed on rerun. The final activity toggle regression covers a click before the completed run finishes rendering.

- The 94-case browser suite and visual walkthrough passed. After that run, a native maximize, restore and tile sequence exposed stale WebKitGTK layout rules. The last fix refreshes the stylesheet on Linux when the resize settles. Three narrower workbench tests, all seven desktop additions and six menu tests passed again after the change.
- The extracted unsigned amd64 development package had SHA-256 `78378cb28145609c11134f7aeb2512b301c79f7645d8aaa6d066d916fb8ca38e`. Server, desktop, installed UI and standalone embedded assets matched the release build. Desktop continuity, engine recovery, real browser tabs, menu quit and seven end-to-end checks passed. The tested environment used an isolated Linux display with the GTK and WebKit runtime available. System-wide installation and upgrades were not exercised.
- The XFCE tiling test put two applications in separate 735 × 886 halves, maximized VectoCode to 1490 × 896, restored, minimized, restored again and tiled to 735 × 426. A visual check for the Send control failed before the fix. It passed with the fix at 735 × 426 and 480 × 360. The test uses the default dark palette and ImageMagick to check the bright area of the button.
- Kokoro with the default voice on the idle, CPU-only test machine returned 0.81 seconds of audio for “Hello there.” in 7.477 seconds from cold. The next requests took 1.853, 1.842 and 1.694 seconds. A 66-character sample took 6.009 seconds for 3.831 seconds of sound. These times cover generation through the local API. They exclude speaker output and do not establish continuous playback. Concurrent builds slowed generation substantially.

### Reproduction

Use [the clean build instructions](WORKBENCH-HANDOFF.md#rebuild-from-a-clean-clone) with Playwright Chromium, Git, system Tauri dependencies, FFmpeg, document converters and the test fixture libraries. Use disposable data. Run hosted provider tests only with separate authorization.

```sh
cargo fmt --all --check
cargo test --locked --workspace -- --test-threads=1
cargo clippy --locked --workspace --all-targets -- -D warnings
bash scripts/package-linux.sh
export VECTOCODE_SERVER_BIN="$PWD/target/release/vectocode-server"
export VECTOCODE_DESKTOP_BIN="$PWD/target/release/vectocode-desktop"
python3 -B tests/platinum-references.py --source --capture private/replay
for suite in ui-workflows desktop-continuity browser-tabs voice-packs voice-coordinator recovery-browser plugin-workflow media-ui
do
  python3 -B "tests/$suite.py" || exit 1
done
for suite in engine-recovery recovery-provider recovery-terminal media-windows fleet-engine director-engine workbench-commands fleet-scale
do
  python3 -B "tests/$suite.py" "$VECTOCODE_SERVER_BIN" || exit 1
done
python3 -B tests/review-board.py --documents
python3 -B tests/attachment-delivery.py "$VECTOCODE_SERVER_BIN"
python3 -B tests/signup-example.py
python3 -B tests/theme-contrast.py -v
mkdir -p private/rendered
for suite in desktop-additions desktop-menu workspace-summary attachments thread-reading thread-links fleet-activity fleet-overview mic-feedback
do
  VECTOCODE_MENU_SHOTS="$PWD/private/rendered" VECTOCODE_LINT_SHOTS=1 VECTOCODE_CONTRAST=1 python3 -B "tests/$suite.py" -v || exit 1
done
python3 -B tests/thread-content.py -v
# Optional clipboard round trip in an isolated disposable display only
# VECTOCODE_ISOLATED_CLIPBOARD=1 python3 -B tests/thread-content.py -v
node --experimental-strip-types tests/narration.mjs
for suite in workflow-coverage parity-check phase2-review-check phase3-voice-check voice-interruptions phase4-e2e-check
do
  node "tests/$suite.mjs" || exit 1
done
node tests/phase5-hardening-check.mjs --local-only
EDGE_PATH=$(command -v chromium) node tests/visual-check.mjs --out-dir "$PWD/private/visual"
# Use the XFCE default shortcuts and theme with xvfb, dbus-run-session, xfwm4, xmessage, ImageMagick and xdotool.
bash tests/linux-tiling.sh
```

### Open acceptance

- **Owner hardware and accounts** — Windows native Snap Layouts, close and quit behavior, installed CLI discovery and sign-in reuse, provider-specific connectors, real capacity and quotas, hearing each voice, microphone and speaker switching, latency on slower hardware, and individual computer action grants. Check that denied and expired requests do nothing. Native macOS menus also need a platform test.
- **Coverage limits** — Local rule coverage is limited. No security guarantee or hosted model validation. PR filtering uses the pages returned by GitHub. The connector exercise used local tool requests. Existing HTML, viewport and cookie options in other apps are design references. The browser adds no arbitrary local file access or cookie deletion. Live provider reviews, screen sharing and publish operations were not run.
- **Queue boundaries** — F06 extra individual Fleet controls remain proposed. D31 now implements M03 through approved helper assignments. F07 uses separate approved project assignments. Unsupported direct editing stays unavailable. Phone work and the 100-improvement pass are parked.

## Earlier development checkpoint · December 12, 2026

This record describes the checks performed while integrating the desktop changes. Focused results refer to the fixtures and code available at the time of each run. They do not certify a release. An independent checkout can check the stored UI with [the replay and checksum commands](WORKBENCH-HANDOFF.md).

## Handoff checks

- The previous source at `ab1c007` passed 147 core, 8 server and 22 integration tests, strict TypeScript, reference replay and Clippy. Browser, local engine and fixture checks covered the 14 Review groups, the compact split, summary, three-project call, permissions, Fleet, connectors, media, recovery and interrupted terminals. Synthetic audio and local model substitutes were used for the three-project run.
- Local extraction returned the expected spoken sentence with segment times and four different frames. A separate test reached second 124 over five windows and 25 frames. Silent video produced no speech.
- The voice checkpoint passed 148 core, 8 server and 22 integration tests, formatting and Clippy. The 11 focused voice tests are a subset. Eight targeted Chromium scenarios passed after correcting a test to close Settings before using the language switch and to check the exact Spanish heading. They cover manual mute, hands-free audio, alternate recognition, delayed permission, translation and anchored mockup revision. This is controlled input.
- The rebuilt server passed seven local voice and media checks. In a four-turn replay with synthetic speech, the first and third replies stayed silent, the other two played once and all eight transcript entries survived. The compact menu study also passed keyboard open, selection and dismissal and displayed all four groups at 1400 × 880 and 960 × 620 without external requests.
- Build the matching server before running `node tests/voice-interruptions.mjs` and `node tests/phase3-voice-check.mjs`. Run `python3 tests/ui-workflows.py -v` against a fresh production UI. Repeat the desktop release build and local launch on that same revision. The previous Linux package predates these changes.
- The four desktop menu groups are approved. The interactive [compact menu study](proposals/desktop-menus/VectoCode-Desktop-Menus.md) illustrates the interaction with local samples. Test native menu wiring, platform shortcuts and focus in each supported OS before release.

## Focused results

| Area | Observed result | Limit |
| --- | --- | --- |
| Platinum reference | Both self-contained examples replayed. The second instruction changed while the first and third stayed intact. The visible controls in four stages matched the positions in the original reference. | Sample labels replace identifying data. Compare at the given viewport, with the same fonts and animation state. |
| Voice and Review | A local HTTP and WebSocket exercise produced a pending mockup and an anchored revision. Duplicate and stale instructions were refused. Browser tests also exercised a second correction, paused input, an empty chat and a missing preview. | Synthetic audio and stand-in models. Automatic revisions currently cover eligible static HTML with a supported local, Ollama or Claude route. Other formats can receive notes. |
| Main chat | The five focused reply tests covered formatted selections, keyboard handling, drafts, stale targets and dictated text. A local server test verified the saved source message and selected quote after reload. | At most 6,000 selected characters from a source of up to 256 KiB. Up to eight dismissed reply drafts live in tab memory. Escape cancels the current reply. A live call owns its mic. |
| Fleet | Targeted local tests exercised 15 assignments at two concurrency levels, a selective stop with 14 completions, expiry, double submission, changed grants, model pins and whole-team stops. | Local stand-ins. Provider quota and scheduling across real accounts remain unverified. Additional Fleet controls are proposals unless backed by the engine. |
| Local media | Local FFmpeg and speech fixtures produced real frames and clip timestamps. The adapter received two explicitly approved JPEGs and selected speech. A long-file test reached the end and a sparse file exceeded 2 GiB. | Seekable windows up to 90 seconds, 12 samples per window, speech clips up to 15 seconds. Timestamps refer to clips. Each supported Spark turn takes up to four JPEGs and 6,000 speech characters. |
| Documents and slides | Tested pages 1, 31, 40 and 2 in that order on sample PDF, DOCX and PPTX. A browser check reached slide 31. A separate Linux PDF exercise reached page 77. | Installed local converters required. Viewing, annotating, editing a copy and direct source editing have different availability. |
| Workflow map | The integration check at `ab1c007` covered 103 paths, 382 actions, 491 controls, 259 events, 55 callbacks, 193 fields, 50 settings, 36 commands and 7 choices. It rejected intentionally broken mappings. | Inventory coverage only. Rerun on any change to registrations, handlers or endpoints. |
| Historical cases | Earlier Linux evidence counted 425 original cases and 133 later cases. New Review and Fleet tests are tracked separately. | Never add test counts together as a unique coverage total or reuse previous passes to close a current failure. |

## Live acceptance pending

The owner will run Windows and physical microphone tests on an installable build and check the configured provider accounts. Check OS permissions, local pack availability, voice identity, speed, mic and speaker ownership, cancellation, one call spanning projects, model-specific connectors and real CLI capacity. Use an isolated test project. Keep real credentials, transcripts and device data out of this public branch.
