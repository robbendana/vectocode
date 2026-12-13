# Main conversation audit · D18–D26

[Roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) · [Evidence](DESKTOP-VERIFICATION.md) · [Mixed answer](continuity/pre-100/thread.png) · [HTML preview](continuity/pre-100/thread-html.png)

## How to ask for a useful answer

- “Write a short thank-you note. Put only the finished note inside a text block.” Use **Copy text** to paste the note without the explanation.
- “Compare the choices in a table.” Use **Copy table** to paste the headers and rows into a spreadsheet. VectoCode separates columns with tabs and protects formula-like values. Copy the whole message to keep the original Markdown.
- “Give me the HTML in a code block.” Use **Preview** to see the structure. Choose **Source** to go back. **Copy code** always gives the original block.
- “Link the finished files using paths relative to this project.” Select a local recording to show the player. The play button stays under your control. Select the same link to close the player.

## Conversation timeline

[Desktop](continuity/pre-100/thread-timeline.png) · [Small tile](continuity/pre-100/thread-timeline-tile.png)

Show the timeline only when the conversation scrolls. Keep the arrows and the position dot in their own left margin. The track represents scroll distance, so dragging also works within a single long answer. Use the actual message positions for marks. Merge crowded marks visually and keep individual stops available by keyboard. Keep the dot small and center it on the track, including when focused. Keep pointer targets wider than the marks.

Follow new text only when the reader is at the end. Preserve the draft and leave the voice stage clear. Recalculate after changes to message height, viewport or thread. Test a live update just above the end as well as one at the end.

## Reading and activity

[Plain letter](continuity/pre-100/reading.png) · [Large type](continuity/pre-100/large-reading.png) · [Accent links](continuity/pre-100/reading-links.png) · [Work steps](continuity/pre-100/quiet.png)

Keep the answer readable while the model works. A person should be able to keep composing, open a referenced item and return to their draft. Someone inspecting the details should be able to see the entire command, path or value. Keep decisions, errors and Stop separate from routine progress.

- Honor line breaks in addresses, greetings, verse and sign-offs. Limit the measure of prose to 68 characters of the font’s zero width where space permits. Use the first strong character to set text direction. Lists, headings and quotations retain their own hierarchy.
- For an unformatted paragraph of 760 characters or more without line breaks, allow visual spacing at sentence boundaries after 320 characters with at least 150 left. Without a sentence segmenter or a suitable boundary, leave the paragraph alone. Do not rewrite, summarize or invent headings. Whole-message copy and narration use the original source.
- Under Settings → Appearance, **Chat text size** offers 16, 18, 20, 22, 24, 28 and 32 px. Automatic follows the interface size plus one pixel. Existing profiles default to Automatic. Keep control sizing independent. Code and wide tables scroll inside their frames. Preview, Apply, cancel and reset use the existing local appearance preferences.
- Web, project and workbench links share a bold, underlined baseline with no button fill. Derive their ink from the selected accent and adjust for contrast. A label stays readable even if its target is long. Very long unlabeled web addresses, long paths, hashes, number sequences and dense identifiers can expand in place. Leave non-Latin prose, code blocks and user text out of the inline identifier rule.
- Group three or more consecutive quiet command and worker records. New messages, decisions, errors and run boundaries break the group. Fold quiet commands over 68 characters or output over six lines or 640 characters. Dense runs of 96 non-space characters or 24 digits also qualify. Expanding reveals the full command and output.
- A small live run starts open. Four tools, three helpers, fenced code, seven line breaks, a long unbroken value or over 650 characters can fold it. Retain the user’s explicit choice during active updates and show counts, status and Stop. **Conversation steps → Verbose** starts details open. Completed runs normally fold.
- Recheck with `python3 -B tests/thread-reading.py -v` and `python3 -B tests/thread-links.py -v`. Use temporary test profiles. Include a long mixed-language paragraph, a saved accent in both themes, an outstanding approval and the largest interface and chat sizes together. Check control geometry and draft retention across resizes.

## Comparison and decisions

This comparison uses published product documentation and the supplied examples. It does not depend on access to a signed-in service. The layout keeps VectoCode’s Platinum typography, compact chat and existing Review tools.

| Reference | Published behavior | VectoCode choice |
| --- | --- | --- |
| [ChatGPT release notes](https://help.openai.com/en/articles/6825453-chatgpt-release-notes) and [search](https://help.openai.com/en/articles/9237897-searching-the-web-with-chatgpt) | Code blocks support interaction and previews. Citations lead to sources. | Put Copy next to the requested material. Keep destinations inspectable. Treat an ordinary web link as a link, with no claim that the source was checked. |
| [Codex review](https://developers.openai.com/codex/code-review) and [review guidance](https://developers.openai.com/codex/learn/best-practices) | Changes can be inspected in a dedicated diff panel. | A concise response stays in the thread. Use the working copy’s Files, Changes and Review panes for deeper work. |
| [Claude Code desktop](https://code.claude.com/docs/en/desktop#switch-view-modes) and [interactive controls](https://code.claude.com/docs/en/interactive-mode) | Normal view keeps full answers and summarizes tool calls. A transcript exposes details. | Keep the primary answer readable. Fold lengthy command output, retain the activity controls and leave approvals and failures visible. |
| [Antigravity artifacts](https://antigravity.google/docs/artifacts/) and [walkthroughs](https://antigravity.google/docs/walkthrough/) | Short summaries connect to plans, diffs, images and recordings. | Keep summaries in the conversation. Let a person choose when to load a referenced project image, video or recording. Keep versions and annotations in Review. |

## Content inventory

| Content | Rendering, interaction and fallback |
| --- | --- |
| Ordinary answers and plans | Headings, paragraphs, emphasis, lists, checkboxes, inline code, quotes and separators. Indent a text block or table to the start of a numbered step’s text to keep it under that step. Copy removes the list indentation and keeps the spacing within the block. Original Markdown remains available through Copy message. Unknown markup remains text. |
| User messages and voice turns | Keep the original words. User chat bubbles preserve line breaks and recognize web addresses. Voice turns keep speaker, time and interim state. Session cards open the transcript. |
| Text to paste | A fenced `text`, `txt`, `plain`, `plaintext` or `copy` block uses wrapped prose. Copy preserves indentation, line breaks and punctuation inside the fences. Unlabeled blocks also offer Copy text. |
| Code and structured data | Use a language fence such as `js`, `json`, `sql`, `diff` or `sh`. Code scrolls within the block. Blocks over 14 lines or 1,200 characters start folded. Code over 140 characters with an unbroken run of 100 also folds. Copy works while folded. Source is never run. A longer fence can contain shorter fences. An incomplete fence displays the remaining source. |
| Tables | A Markdown header and separator define the columns. Escaped pipes and pipes inside inline code stay in their cells. Header cells stay visible during vertical scrolling. More than 14 body rows start folded. Plain spreadsheet export replaces tabs and newlines inside cells with spaces. It prefixes formula-like strings with an apostrophe and preserves signed decimal numbers. |
| HTML | Fenced `html` and `htm` offer a static structural preview up to 200,000 characters. It rebuilds only selected text and layout elements, discards supplied attributes and scripts, and uses an isolated frame with network requests blocked. Styling, forms and app behavior need a separate reviewed preview. Raw HTML outside a fence stays text. |
| Links and file references | Use `[Guide](docs/guide.md)` for a file and `[Site](https://example.invalid)` for the web. Long external addresses shorten visually with a full destination on hover. Web images remain links until selected. Local file links resolve inside the current project and working copy. Quoted relative paths like `src/ui.ts` expand in the conversation. Open in Files is optional. Absolute paths and unsupported schemes stay inert. Line suffixes on quoted paths open the file without a line jump. |
| Images, audio and video | Use `![Result](shots/result.png)`, `[Listen](clips/summary.wav)` or `[Watch](clips/demo.webm)`. The main thread loads supported local media on request through the existing scoped media stream. No autoplay, remote embedding or capture. Unsupported codecs or missing media show an availability message. PDF and office documents use the existing file and Review flows. |
| Thread activity and recovery | Worker traces retain disclosure controls. Long commands and routine output fold under a summary. See the thresholds below. Ongoing runs retain status, stop, tool and helper details. A refresh can replace a changed answer or clear it on navigation. Unchanged saved answers keep their open controls during polling. |
| Review, feedback and replies | Preserve checkpoints, approval state, versioned pins and grouped replies. Keep the selected quote tied to the original saved message. Copy message and Read aloud use the stored response so controls do not become part of the answer. |
| Other content | Preserve system notices, compaction dividers and the Restore action for removed messages. Treat unsupported formats such as specialist diagram languages as source. Do not infer a file attachment from ordinary prose. |

## Links inside VectoCode

[Example answer](continuity/pre-100/internal-links.png) · [Linked Review board](continuity/pre-100/linked-review.png)

Click a labeled link or press Enter on it. An answer can say `Compare the [saved screenshot](vectocode://review/Recovery%20screen) with [Changes](vectocode://changes).` The screenshot opens in the board. Close it to return to the draft. For a precise reference, use **Copy review link** on a saved item in the Review panel or **More → Copy message link** on a saved message. Paste the address into this chat. Links inside code blocks are literal text.

| Link destination | Result |
| --- | --- |
| `vectocode://review` | Open the Review panel. |
| `vectocode://review/ID` | Refresh the project list and open the matching saved item directly on the board. A unique, exact, URL-encoded title also works. This shows the current version, including for images, documents, audio and video. It does not capture the screen. |
| `vectocode://message/ID` | Scroll to the original visible message in this chat and focus it. |
| `vectocode://transcript/ID` | Open the voice transcript through an existing call card in this chat. Use the session ID. |
| `vectocode://template/weekly` | Reveal a schedule card without applying it. Other identifiers are `morning`, `health` and `hourly`. An exact, URL-encoded starter title also works. |
| `vectocode://work`, `vectocode://files`, `vectocode://changes`, `vectocode://context`, `vectocode://browser` | Open the corresponding workbench panel. Use ordinary relative Markdown links to open a specific project file. |
| `vectocode://fleet`, `vectocode://plan`, `vectocode://checks`, `vectocode://modes` | Open the corresponding Work section. Existing visibility and permission rules still apply. |
| `vectocode://code-review` and `vectocode://security` | Open the project check view without requesting a new scan. |
| `vectocode://schedules`, `vectocode://extensions`, `vectocode://settings` | Open the corresponding view. A Settings link may add `/general`, `/appearance`, `/voice`, `/providers`, `/connectors`, `/github`, `/workspace`, `/git`, `/browser` or `/shield`. |

Use percent encoding for target names. Review links require the same active chat, project and working copy. Missing, ambiguous, temporary and external preview targets cannot launch the board. The ID refers to the item, so an updated version can be shown. A newer link or a change of chat invalidates a pending lookup. No OS protocol is registered. Links do not grant permission, execute arbitrary commands, switch projects, publish work or send data to a provider. Ordinary web links retain their existing behavior.

Fresh interactive model sessions receive a short display hint. It includes the link syntax and static examples only. No inventory of private files, chats or screenshots is appended. Resumed CLI sessions, handoffs, approval-bound plans and the echo fixture skip the hint. The model can choose which links to offer. VectoCode does not infer destinations from arbitrary prose. Read aloud speaks the label and skips the internal address.

For further work, consider version-specific Review pins, exact changes and pull requests, previous runs and saved schedule entries only with validated identifiers and scope. Avoid inferred actions or cross-project jumps. Recheck `python3 -B tests/thread-links.py -v` and `python3 -B tests/recovery-provider.py "$VECTOCODE_SERVER_BIN"` using disposable data.

## Recheck after changes

Run `python3 -B tests/thread-content.py -v` against the built UI with Playwright Chromium and FFmpeg. Set `VECTOCODE_MENU_SHOTS` to a private folder for new captures. The test creates media locally, uses a private clipboard substitute and exercises keyboard copy, source and preview, refresh during a running task, spreadsheet safety, inaccessible paths, file handoff, long code, narrow windows and unsent drafts. To exercise Copy followed by Ctrl+V with Chromium’s own clipboard, run the suite in a disposable, isolated display with `VECTOCODE_ISOLATED_CLIPBOARD=1`. This additional case writes sample text to that display’s clipboard. Use the [desktop verification commands](DESKTOP-VERIFICATION.md#reproduction) for the wider regression suite.

Keep signed-in provider formatting, system clipboard behavior, platform codecs, physical audio, accessibility hardware and native Windows layout checks separate from browser automation.

## Attachments and delivery

**Bring a file back.** Ask “Bring me the opening page from last week” or “Show me the project brief.” The model should check the matching files in its current working copy and return a named relative link such as `[Opening page](builds/old/Opening.html)`. Encode spaces as `%20`. If names collide, show the folder for each match. The model has to locate the file. A bare explanation of where to browse cannot create a file link.

- Select the link to open the file under its sentence. Select it again to close it. The path remains visible. Copy text preserves the source. Static HTML preview strips scripts, scripts' attributes, styles, forms and external resources. The first 512 KiB is the preview limit. Partial text never offers a whole-file copy button.
- Local builds already exist on the computer in the selected working copy. **Save a copy** lets the user choose another location without launching anything. For an APK, installer, archive, video or other binary the copy contains the original bytes. A new file is required in the desktop dialog. Choose another name if it already exists. In a browser, download location and duplicate handling belong to the browser. The web text path masks secrets and has a 64 MiB limit. The desktop copy is the original file, including any private contents. Check it before sharing.
- Use **Open in Files** to work with the original. A link points to the current file, so a later edit changes what opens. A saved Review copy is more appropriate for a fixed revision. Remote URLs, folders and missing or protected files cannot be retrieved as local results.

**Send material.** Use the plus menu, drop files or paste a screenshot. A project reference points to an existing path. An imported document sends a text snapshot. When more than one file is attached, expand the file count to see names, open previews and remove individual items. Select a name to check the content. A terminal command cannot carry attachments. Remove them to run a command or remove the leading exclamation mark to ask the model instead. The original stays on disk. Pasting more than 4,000 Unicode code points creates a TXT, MD or HTML attachment without writing into the project. Ordinary pastes stay editable. Up to eight documents share a 512 KiB UTF-8 text budget. Each input file is limited to 32 MiB. Provider context and transport limits still apply.

| Input | What the model receives |
| --- | --- |
| Plain text, Markdown, HTML, CSV, TSV, JSON, logs, code, diffs, captions and supported config files | UTF-8 text. HTML is data. |
| PDF, DOCX, PPTX, XLSX, EPUB, ODT, ODS and ODP | Extracted text. Slides follow presentation order. Spreadsheets include cell coordinates for XLSX. This does not preserve page design, decode every chart or recalculate formulas. Export older Office files and Google Drive shortcuts to a supported format first. |
| Scanned PDF pages or image-only PPTX slides | Local English and Spanish OCR where there is no text layer. Up to 25 OCR images per import worker. Check numbers, names and layout before sending. |
| WAV, MP3, M4A, FLAC, OGG, MP4, MOV, WebM and MKV | Timed speech from the soundtrack when the webview can decode it and local Whisper is ready. Up to five minutes. For longer recordings or selected video frames, use Files. |
| PNG, JPEG, WebP and GIF | Select the thumbnail to expand. Draw, choose red or blue, undo and use the result. Use text instead replaces the draft image with OCR text. Images send as up to four reviewed still JPEGs, each at most 1,920 pixels on its longest side and 320 KiB. Send separately to one supported model. |

Drafts and recent image previews are local to the app session. The last 20 image sends can reopen in their own chat while held in memory. After restart, image history shows a count. The chat retains the masked text of sent document snapshots. Local extraction does not send the file. Sending the message shares the reviewed content with the selected provider.
