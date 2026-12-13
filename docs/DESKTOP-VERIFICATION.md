# Desktop verification record

**Pre-100 desktop scope** — Include [D01–D17 in the main roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) alongside the original queue. The new requests belong to this pass. Keep evidence and open items separate.


December 12, 2026 · Development checkpoint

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
