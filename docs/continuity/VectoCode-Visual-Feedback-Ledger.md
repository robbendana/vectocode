# VectoCode · Human feedback scenario ledger

**Isolated workbench · 12 December 2026**
[Review guide](VectoCode-Visual-Feedback.md) · [Review references](VectoCode-Review-Sources.md) · [Queue](../DESKTOP-QUEUE.md) · [Coverage boundaries](VectoCode-Fleet-Coverage.md)

The 53 scenarios here extend the evidence for the earlier 425 cases and 133 additions. The earlier records retain their original identifiers. Several scenarios share a single test run. **Observed** means the named local fixture exercised the transition. **Simulated** means a consequential component was substituted. **Source** means the behavior was inspected in the implementation. **Open** identifies a remaining case or capability.

## Evidence key

- **Engine** uses tests/review-board.py with a fresh local HTTP server, SQLite, temporary projects and no external routes. **Board** adds Chromium with the actual built UI, a sample checkout and blocked real microphone. The --documents option generates PDF, DOCX and PPTX fixtures. ffmpeg supplies a short synthetic WebM. The WAV is a silent fixture.
- **Core** covers the seven selected Rust review tests in review.rs, review/board.rs and review/pages.rs. **Page tools** additionally covers local conversion fixtures run in Linux isolation. **Voice server** combines tests/phase3-voice-check.mjs and the voice::wireframe local model test. **Voice UI** and **Reply** use Workbench cases in tests/ui-workflows.py with a controlled backend, synthetic media and no hardware capture.
- **Media** uses tests/media-ui.py, the focused media browser cases and the offline extraction and capability checks. These are distinct from importing a small media review copy. **Inspection** uses ui/src/review-board.ts, ui/src/review-voice.ts, ui/src/review.ts and the corresponding review modules on the server. Source inspection alone is never marked as a pass.

## The item and the mark

| ID · queue | Failure or exercise | Expected result and recovery | Evidence |
|---|---|---|---|
| H01 · R02 | Open a saved mockup in its chat | Show the title, target and version. Keep controls scoped to this copy. | Observed · Board |
| H02 · R02 | Open a temporary browser URL instead of a saved copy | Offer a chosen-frame capture. Review before importing. No comment on a live URL mistaken for an immutable version. | Simulated · Board capture and cancellation using generated pixels with a stopped video track. Live URL entry checked in source. |
| H03 · R04 | Click a tiny logo or drag over a payment button | Show a small point with an offset number or a marked rectangle. A new note stays private. | Observed · Board and [point proof](../platinum/examples/point.png) |
| H04 · R04 | Use a keyboard without a pointer | Choose Place pin, use arrows and Enter, then type. Focus reaches the note. | Observed · Board |
| H05 · R04 | Open and close the rail, then resize the window | Keep the same relative location in a stable HTML viewport. The small editor must remain inside the dialog. | Observed · Board at 790, 1100 and 1490 pixels |
| H06 · R13 | Create three marks on one checkout | Distinct numbers survive reopening and take the person back to the corresponding note. | Observed · Board |
| H07 · R14 | Dismiss the small editor with Escape | Return focus to the pending marker. Enter reopens the same draft and preserves the words. | Observed · Board |
| H08 · R14 | Open the small comment list and filter to drafts | Only matching notes appear. Escape dismisses the list before the board. Reopening the discussion retains the draft. | Observed · Board |
| H09 · R14 | Enable Prepare for agent | Default is unchecked. Enabling it fills an empty composer with the one marked request and leaves it unsent. | Observed · Board |
| H10 · R14 | An existing chat draft or attachment is present | Do not overwrite it. Retain the saved note and explain how to try again. | Observed for existing text · Board. Attachment branch checked in source. |
| H11 · R13 | Change selection with text in progress | Require save or clearing the previous target. No stale thread should receive the words. | Source · jump, quote and board-region |
| H12 · R04 | Screen reader, high contrast, extreme zoom and high-DPI desktop | Verify each marker, target, focus return and overlapping regions with assistive technology. | Open · Native accessibility pass |

## Selection and format

| ID · queue | Failure or exercise | Expected result and recovery | Evidence |
|---|---|---|---|
| H13 · R03 | Select text in a document and use the shortcut | Ctrl/⌘ + Alt + M opens the editor with the exact excerpt. Check or clear it before saving. | Observed · Board |
| H14 · R03 | Select across lines in code or Markdown | Preserve the quote and first line or paragraph. A selection over 5,000 characters asks for a smaller passage. | Source · captureSelection and quote |
| H15 · R05 | Render a Word document, PDF or deck | Local conversion supplies page text and PNG content. No direct edit control for an Office file. | Observed · Engine and Page tools |
| H16 · R12 | Go from page 1 to 31, 40, then 2 | Each format returns the requested page. Verify the page number in extracted text and the PNG signature. | Observed · Engine on three 40-page or slide files |
| H17 · R12 | Annotate page 40 or submit page 41 | A final-page note is accepted. An impossible page is refused with a clear range error. | Observed · Engine |
| H18 · R12 | Revisit a page after cache eviction | Reload securely from the stored original when local tools are available. Working drafts must remain intact through a failed conversion. | Source · Eight-page cache and preview error branch. Full eviction stress remains open. |
| H19 · R05 | Open ODT, ODP, a macro or an external image reference | The adapter renders supported examples and refuses unsafe fixtures before loading the Office document. | Observed · Page tools in Linux |
| H20 · R05 | A protected file, image-only scan or unavailable converter | Offer an exported image. Scans can be annotated visually. No OCR, editable layers or native slide transitions. | Source · Format and converter checks. Physical Windows and protected-file variants open. |
| H21 · R06 | Mark a WAV from 1.25 to 4.75 seconds | Save the range, seek elsewhere and reopen the note at 1.25. | Observed · Board |
| H22 · R06 | Combine a video point with the 0.75–2.00 second range | Preserve the interval while pinning. Seek to three seconds, reopen the note and verify paused playback at the start. | Observed · Board, synthetic WebM |
| H23 · R06 | End precedes start, or the client requests just the first bytes | Reject reversed time. A ten-byte media request returns exactly those ten bytes. | Observed · Engine |
| H24 · R06 | Comment on an app animation | A still capture represents one instant. Import a recording for time and motion. Exact replay of a live application’s interaction state needs additional support. | Open · Stateful replay |
| H25 · R09 | Select a text or web result for editing | Create a new version while keeping the original available for comparison. A raster, recording or rendered page remains view only. | Observed for HTML · Board. Other format switches in source. |
| H26 · R10 | Inspect a large local recording | Process a bounded window, report timestamps and warnings and seek without disclosing the entire source. | Observed · Media, local generated files |
| H27 · R11 | Choose words and some frames, then change destination or model | Invalidate the old choice. Check capability, text-only consent and exact approved frames. | Simulated · Media UI, local synthetic provider receipts. No paid image request. |

## Delivery, correction and decision

| ID · queue | Failure or exercise | Expected result and recovery | Evidence |
|---|---|---|---|
| H28 · R07 | Retry a save, then alter the text under its old identifier | Replay returns the same note. Reusing the identifier for different text fails. | Observed · Engine |
| H29 · R07 | Submit a hidden speech transcript with a corrected note | Store and deliver only the edited body. Neither the transcript nor discarded words appear in the message. | Observed · Engine |
| H30 · R07 | Save a reply, then remove its parent or a delivered note | Reject deletion that would detach a reply or erase a delivered note. | Observed · Engine |
| H31 · R07 | Pretend an unsent note has been resolved | Reject the status change. A draft cannot become delivered by reopening it. | Observed · Engine |
| H32 · R07 | Include a missing note or the wrong destination in a batch | Reject the whole request. Reload saved notes without partial delivery. | Observed · Engine and Core rollback test |
| H33 · R07 | Attempt a different worktree, chat or out-of-date version | Reject the write or delivery and require the current owner and copy. | Observed · Engine and Core |
| H34 · R08 | Send three drafts together and retry the same batch | One original-chat message contains all selected notes, version and locations. No model run, file update or public comment. Duplicate submission is rejected. | Observed · Board and Engine |
| H35 · R08 | Resolve a delivered note and reopen it | The same thread returns to active discussion. No extra message or agent request. | Observed · Board |
| H36 · R08 | Record a request without a reason, then cancel | Explain the missing reason and retain the current state. | Observed · Board |
| H37 · R08 | Add a version, compare, approve and reopen | The earlier copy is readable. The current revision moves from pending to approved and back. Stale decisions fail. | Observed · Board and Engine |
| H38 · R02 | Try to run imported HTML through the previous preview | The static-copy response restricts scripts and network resources. The existing interactive preview remains a separate route. | Observed · Engine response headers. Real third-party app execution excluded. |
| H39 · R08 | Automatically associate every returned file with the exact original | A generated HTML voice result returns directly. Other revisions need an explicit source file or reply. | Open · Universal adapter handoff |

## One active call and selected text

| ID · queue | Failure or exercise | Expected result and recovery | Evidence |
|---|---|---|---|
| H40 · V09 | Ask for a web mockup during an active call | Exactly one creation action opens an unapproved v1. No workspace command or file edit. | Observed local transport · Voice server, controlled model |
| H41 · V09 | Ask for a change without pressing Dictate | The same already-authorized stream listens for the current item. New HTML returns as v2. | Simulated · Voice UI, hands-free test |
| H42 · V09 | Mark a specific edge and correct it | The next request includes the same target, exact version and area. It returns as v3 in place. | Simulated · Voice UI. Voice server separately tests the area-bound v1-to-v2 exchange. |
| H43 · V09 | Say “Approve it” or “Pause review” | Approval wording cannot approve the copy. Pause stops capture. No ordinary workspace dispatch occurs. | Simulated · Voice UI |
| H44 · V09 | Preview failed or not yet rendered | No new correction can be submitted for a blank page. Retry the preview before continuing. | Simulated · Voice UI, failed preview |
| H45 · V09 | Begin writing a private note or switch selection before final speech | Keep the edit. Discard the stale phrase. Repeat against the visible current target. | Simulated · Voice UI, stale phrase |
| H46 · V09 | A delayed acknowledgment arrives for a different capture | Ignore the wrong acknowledgment. A newly assigned conversation must match the active call. | Simulated · Voice UI, delayed acknowledgment |
| H47 · V09 | Replay a request, change its content or let a newer one supersede it | Refuse unreserved, repeated, altered and superseded responses. Preserve previous versions. | Observed · Core, voice_revisions_commit_once_on_the_same_selected_pending_copy |
| H48 · V09 | A version is approved while a response is in flight | Late content cannot replace the reviewed item. Check current status before another correction. | Observed · Core |
| H49 · V09 | Speech is unavailable, ambiguous or directed at another format | Give a visible pause or safe fallback. Use an explicit editable voice note for other formats. Never infer permission to publish. | Simulated · Voice UI, missing Whisper. Real devices and multilingual intent remain open. |
| H50 · C01 | Select repeated or formatted text and dismiss the editor | Keep the same message and range, restore its draft and reposition on scroll. | Simulated · Reply pointer, keyboard and scroll cases |
| H51 · C01 | The owning message changes or a request fails | Reject stale content and preserve the main draft on retry. Keep the original destination. | Simulated · Reply retry and stale-source cases |
| H52 · C02 | Dictate then edit during an existing call | Respect microphone ownership and use only reviewed words. A late transcript must not replace typed text. | Simulated · Reply local mic and existing-call tests |
| H53 · R12 | Jump to slide 31 inside the actual app | Wait for the intended asset by ID, open the deck and check that slide 31 has its own extracted text with no direct edit control. | Observed · [Board with --documents](../platinum/examples/slide.png), also checked a jump beyond the end and retention of a draft |

## Reproduction and safeguards

The tested route starts a disposable local engine and points Chromium to the built workbench. With the corresponding tools available, run **python tests/review-board.py --documents**, **cargo test --locked -p vectocode-core review:: --lib** and **node tests/workflow-coverage.mjs** from the isolated source root. The browser test can use VECTOCODE_UI_DIR and VECTOCODE_SERVER_BIN for out-of-tree builds. The long-document checks require the libraries named in the test header, installed local rendering tools and supported isolation. The output prints the scenarios actually exercised. A missing optional video fixture does not establish video behavior.

For the speech controls in tests/ui-workflows.py use the cases **test_voice_hands_free_wireframe_version_area_and_pause**, **test_voice_review_no_whisper_mutes_without_cloud_fallback**, **test_voice_review_failed_preview_cannot_receive_speech**, **test_voice_review_rejects_stale_phrase_and_saves_no_draft** and **test_voice_review_waits_for_ack_and_adopts_new_home**. The Reply tests begin **test_chat_reply_**. These use controlled microphone and service substitutes. The independent WS/HTTP test covers the session boundary with a controlled provider. Neither demonstrates acoustic quality on a physical laptop.

A repeated test uncovered a missed click when Chromium scrolled from an old saved web thumbnail to the next item. Saved review copies now have passive thumbnails. Live application previews still accept interaction. Open board also checks the active artifact identifier. The rebuilt engine passed all 14 end-to-end groups, including the transition to slide 31. A separate diagnostic then completed six successive switches while preserving the unsent chat draft.

[Local test excerpts](VectoCode-Review-Checks.txt)
