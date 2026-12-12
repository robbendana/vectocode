# VectoCode · Review a deliverable

**Start with the work itself.** Open Review in the original conversation. Choose the item, then **Open review board**. The title shows the project, chat, working copy, revision and decision. The same item has two layouts. The comment icon opens the discussion, and the arrow opens a temporary list with filters.

![Three independent notes on a checkout](../platinum/examples/comments.png)

[Open the board tour](../platinum/README.md) · [See the local engine](../platinum/examples/point.png) · [Jump to slide 31](../platinum/examples/slide.png)

## One correction, two ways to make it

**A private comment.** Choose **Place pin**. Click the edge of the logo or drag across a region. The exact location is the small point, and the number links it to the discussion. In full width, the note appears beside the mark. Type or use the microphone, check the wording, then **Save draft**. To use a keyboard, press Enter to place the pin in the center, use arrow keys while placing, and press Enter to write. Escape closes the little editor. Reopen the pending marker to continue.

![A note opens beside a point in full width](../platinum/examples/popover.png)

**A spoken revision.** In a live call, ask for a webpage mockup in the conversation. The selected model returns a static HTML proposal. Once the board names the current version and confirms it is listening, mark the logo and say “Move this symbol a little closer to the wordmark.” The call reuses its microphone. Local recognition produces the instruction. The instruction, existing mockup HTML and target go to the selected model. A matching response becomes the next **In review** version in place. No Dictate click is required on this route. Say “Pause review” or use **Pause** to stop. A private voice note still requires the note microphone.

![A spoken change targets one region](../platinum/examples/voice-region.png)

[See the revised mockup beside the original](../platinum/examples/compare.png) · [Follow the call](../platinum/README.md)

The live revision route applies to a pending HTML mockup in the call’s own chat. It checks the session, project, working copy, version, model and target. Switching targets mid-phrase, editing the note, losing the preview, a superseded response or closing the call can interrupt it. Check the displayed version before repeating. A missing local speech engine requires setup or typing. Other formats use the reviewed note and explicit handoff below.

## What leaves the board

1. **Save draft** stores a private note locally. Closing an unfinished note keeps it in the open app. Save before restarting. Selecting a numbered marker reveals the corresponding conversation. Reply, resolve a sent note or reopen it.
2. **Prepare for agent** on the floating editor puts only that saved note and its location into the empty composer. Check the text before sending. It protects an existing draft.
3. For a group, choose the drafts and use **Send notes to chat**. A single message goes into the original conversation. It includes the asset, version, location, selected passage and reviewed words. No recording, source movie or deck is attached. This step starts no model work.
4. **Prepare change request** fills the composer from the delivery receipt. Review the model, permissions and wording, then **Send**. A later response or local file can be selected as **New version**. Automatic presentation of arbitrary generated files would need a reliable output link from every adapter.
5. **Compare** the two copies. **Request changes** records a reason, **Approve** records acceptance, and **Reopen** returns the item to review. None applies files, publishes a comment, changes a branch or starts a model. Automated checks and an independent reviewer have their own evidence.

## Select the right kind of detail

| Deliverable | Review and change |
|---|---|
| Running app or browser | Use Preview to interact. Capture one chosen window frame, inspect for private content, then save and mark the image. Record motion as a video if timing matters. A still frame cannot restore a running page’s state. |
| Static webpage or wireframe | Use the sandboxed rendering. Pins keep the same logical canvas when the rail opens or the window resizes. Edit the HTML copy or use the live revision route. Scripts and external loading are restricted in review copies. |
| Design, image, logo or screenshot | Point or mark an area on a raster image. Bring in a new export to compare. Native layers and vector object identity are outside this preview. |
| PDF, Word or ODT | Jump to a page, point within it or quote extracted text. Use a region on scans. Native editing and OCR are unavailable. |
| PowerPoint or ODP | Choose a slide and mark an object’s visible area or quote text. Bring in a revised deck. Static pages omit transitions, builds and editable object identity. |
| Video or rendered animation | Pause at an instant or set start and end, add a point on the frame and return to the recorded media time. Precision depends on the decoder. Use video for scrubbing animated images. |
| Audio | Mark a moment or range. Select the saved note to return to its start. |
| Text, Markdown and code | Select a passage and choose **Quote selection**, or use Ctrl/⌘ + Alt + M. Edit an independent copy. Use Changes to review the actual working files and diff hunks. |
| Ordinary chat | Select text for an inline reply or local dictation. Review the words and choose the destination. The source message stays in its conversation. |

The local reader renders the requested page, so page 31 is no longer a cutoff. The review import cap is 24 MiB per file. Rendering requires supported local tools and isolation. If a conversion is unsafe or unavailable, export the relevant pages to images. For larger recordings use the separate timeline in Files to prepare bounded evidence.

## Design basis and verification

[Claude Code desktop review](https://code.claude.com/docs/en/desktop#review-changes-with-diff-view) documents the plus beside a line, Enter to collect feedback, a grouped submission and the next diff. [Claude Projects](https://support.claude.com/en/articles/9519177-how-can-i-create-and-manage-projects) informed the boundary between shared resources and chat-only selections. [Claude Artifacts](https://support.claude.com/en/articles/17153992-what-are-artifacts-and-how-do-i-use-them) and [OpenAI Canvas](https://openai.com/index/introducing-canvas/) informed selected edits, versions and return. [Claude’s keyboard guide](https://support.claude.com/en/articles/17457950) informed keyboard navigation and separate comment delivery. [Codex review](https://developers.openai.com/codex/app/review/) informed comparison scope and private feedback. [OpenAI browser annotations](https://developers.openai.com/codex/app/browser/) informed pointing, area selection and checking the same state. The two layouts also reflect the supplied reference screenshots.

The screenshots use sample data. The engine-backed exercise passed all 14 reported groups, including a simulated picker with generated pixels, a canceled capture, and a real document rendered at slide 31. The tests use a local Linux server, disposable databases and Chromium, plus controlled model and audio substitutes. No paid call, real microphone, public comment or publication was involved. [Scenario ledger](VectoCode-Visual-Feedback-Ledger.md) · [Reference notes](VectoCode-Review-Sources.md) · [Workflow coverage](VectoCode-Fleet-Coverage.md)
