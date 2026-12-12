# VectoCode Review

The first thing a reviewer sees is the work. The title ties it to a version, a conversation and a working copy. The comments column can disappear entirely. A numbered mark on the canvas and the matching number in the conversation keep one location identifiable when the layout changes.

## A review from the checkout example

1. **Look.** The current version fills most of the window. The speech bubble hides or shows the conversation. Its arrow opens a filterable comment list without changing the viewing width.
2. **Point.** Choose **Place pin**. Click a spot or drag a rectangle around the payment button. Keyboard users can move the point with the arrow keys and press Enter. Exact position is available behind a target icon. For a passage, select the text and use **Quote selection** or Ctrl + Alt + M.
3. **Comment.** Type or dictate beside the mark when the rail is closed. With the rail open, use its bottom composer. **Save draft** keeps feedback private. Ctrl or Cmd + Enter saves. The ordinary Enter key preserves multiline text. Escape dismisses the floating editor and the pending mark reopens it.
4. **Discuss.** Select a saved pin to read its conversation, reply, resolve or reopen it. Hover, keyboard focus and touch expose contextual actions. The filter can show drafts, sent comments or resolved items. A selected thread omits the send action for unrelated drafts.
5. **Request a revision.** Choose which saved notes to send to the named chat. **Prepare for agent** in the floating composer stages a request for inspection. A saved note, a request in the composer, a chat message and a running task are separate events. The app protects an existing composer draft.
6. **Check.** Compare a previous version with the current one. Approval and a request for changes are explicit, version-specific decisions. They do not publish a remote review.

## Why the controls moved

The first 1490 × 920 example presented four position fields and repeated actions while a person was writing. In the revised example, the active note exposes just two adjustments beside its target and three controls inside the composer. These are the precision control, clear target, text, microphone and **Save draft**. The ordinary composer exposes zero coordinate fields. The active call shows separate controls when needed.

The panel’s header and composer stay put on desktop while earlier comments scroll between them. A compact numbered button is the single keyboard stop for jumping to a marked location. A thin selection border shows the full area. A point has a small end mark and leader so its number sits beside the evidence. The same location stays attached when the rail opens or closes because the static web preview has a stable 1280 × 720 layout.

**Voice.** The active call reports the selected version and pin alongside the editor, with a pause action. Manual voice notes fill a draft. Hands-free revisions of an eligible web mockup can send the instruction, selected area and HTML to the selected model. The disclosure names that destination. Speech recognition can run locally while the coding model runs elsewhere.

## Evidence and limits

Browser checks found no horizontal overflow of the board, rail, comment list or composer at 1920 × 1200, 1490 × 920, 1050 × 810, 745 × 460 and 390 × 844. The last two check reflow in smaller CSS viewports. A visual audit identified 15-pixel checkbox glyphs. Their clickable labels are at least 25 × 26 pixels.

The Fieldwork examples use the production Review UI with synthetic API responses, sample comments and a static checkout mockup. They exercise actual layout and browser interactions without a payment service, user data or microphone. A separate engine-backed test checks persisted versions, notes and decisions. A simulated command and audio fixture exercises the active voice path. Native screen reader, microphone hardware and payment processing were outside this visual check.

The reference for the compact comment bubble, dropdown, contextual thread and bottom composer was the supplied Claude artifact sequence. [Claude Code desktop](https://code.claude.com/docs/en/desktop#review-changes-with-diff-view) informed location-specific comments, collecting them before delivery and rechecking the resulting change. [Claude keyboard guidance](https://support.claude.com/en/articles/17457950) informed layered dismissal and a separate agent action. [Codex browser annotations](https://developers.openai.com/codex/app/browser/) informed point and area selection. [OpenAI Canvas](https://openai.com/index/introducing-canvas/) informed focused feedback on a passage and returning to earlier work. The specific pin numbering, local speech and version controls are VectoCode decisions.
