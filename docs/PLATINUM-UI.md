# VectoCode Platinum

Platinum is the desktop workbench, its Settings dialog and the live voice conversation. The visual reference is a working conversation with both rails open. It must still look like that conversation when a tool, a decision or a call takes focus.

For a visual change, first reproduce the nearest approved view, with the same viewport, theme, zoom, fonts, sample data, pane widths and interaction state. Compare it at actual size. The geometry below is in CSS pixels at default density and 100% zoom. Custom appearance and accessibility preferences take precedence.

## Sources of truth

All paths in this table are relative to `ui/src/`.

| Surface | Implementation | What must stay recognizable |
| --- | --- | --- |
| Frame | `main.ts`, `state.ts`, `styles.css`, `platinum.css` | Three flat surfaces joined by two hairlines. Single aligned header. |
| Navigation | `sidebar.ts`, `.sb-top`, `.sb-scroll`, `.proj-child`, `.sb-foot` | Projects, pinned threads and recent work in a compact tree. Small quiet footer controls. |
| Conversation | `center.ts`, `composer.ts`, `.thread-head`, `.thread-col`, `#comp-host`, `#composer` | Readable uninterrupted text, one bottom composer and explicit destination. |
| Context and tools | `panels.ts`, `chat-context.ts`, `changes.css`, `#rp-tabs`, `#rp-body` | Active tool underlined. Context, review and other tools occupy the same independently resizable space. |
| Settings | `settings-view.ts`, `settings-dialog.css`, `settings-pages.css`, `settings-voice.css`, `settings-usage.css` | Centered searchable dialog, category rail and one detail column. |
| Personalization | `appearance.ts`, `appearance.css` | Per-theme preview, intentional Apply, Cancel and Reset. Text and focus stay legible. |
| Voice | `voice.ts`, `voice-visual.ts`, `voice-surface.css`, `voice-plan.ts` | Animated silver V, waveform, caption, compact playback selector and continuous session across navigation. |
| Artwork and symbols | `dom.ts`, `../public/favicon.svg` and companion brand assets | Original outlined lettering and brushed Platinum V. Use the existing assets at their native aspect ratio. |

Read the **computed** style on the element. `styles.css` provides foundations. `platinum.css` supplies the final workspace dimensions and dark defaults. Component styles control their own surfaces. Preserve the import order in `main.ts`. Extend the owning component before creating any global override.

## Color and type

Use tokens throughout. For orientation these are the effective default dark colors with no saved appearance override.

| Purpose | Token and baseline |
| --- | --- |
| Chat and rails | `--canvas` #0b0c0e, `--panel` #131416, `--right` #111214 |
| Input, elevated content and hover | `--composer` #1c1d20, `--elevated` #24262a, `--hover` #2b2e32 |
| Primary, secondary and supporting text | `--text` #eef2f6, `--text-2` #c3c9d1, `--text-3` #a3acb7 |
| Hairline, outline and strong outline | `--line` #292c30, `--line-2` #383b40, `--line-3` #565c63 |
| Platinum | `--vc-accent` #d4e0ed, `--vc-on-accent` #111317, `--vc-accent-ink` #d4e0ed |
| Semantic success and error | `--green` #79c99c, `--red` #ed918c |

- For a filled action pair `--vc-accent` with `--vc-on-accent`. Use `--vc-accent-ink` for small marks, focus and text. `--vc-accent-edge` supports contrast when the accent approaches the surface. `--vecto` and `--blue` are compatibility aliases. Respect `html[data-vc-appearance]`, light themes, stronger contrast and white or custom highlights.
- A pane boundary uses `--rail-rule`, 13% text mixed into canvas. Selection uses `--rail-active`, 13% accent ink mixed into panel. Hover uses `--interaction`, 6% text over the current surface. A selected row has a quiet fill and legible text. Avoid extra borders, vertical accent strips, saturated backplates and decorative gradients.
- Use bundled Inter Variable via `--font` and Geist Mono Variable via `--mono`. Honor `--workspace-size` and `--vc-size`. The working scale is 14 for navigation and controls, 12–13 for metadata, 16 with 1.6 line height for chat. Use 400 for body, 500–560 for hierarchy. App tracking is −0.012em. Clear it for code, key combinations and monospace content. Use tabular numbers for elapsed time and usage.
- Keep explanatory text short and adjacent to the control it describes. Include text or a recognizable shape for every semantic color. Never apply brand color to diff meaning or recolor the silver logo with a custom highlight.

## Desktop geometry

1. At 861 pixels and wider, align the brand, chat header and tool tabs to `--rail-height` of 55. The window bar overlays the header and only its controls take pointer input. Keep the conversation title, destination and back controls reachable with either rail closed.
2. `layoutPanes()` owns widths. At 1490 pixels, with default open panes, the starting widths are about 272 / 776 / 442. Left starts at 18.25% bounded to 218–320, right at 29.65% bounded to 335–560. Preserve saved widths, the center minimum, Fleet’s wider automatic view and existing manual resize limits. Keep both separators keyboard adjustable. An 8-pixel drag target can straddle a 1-pixel line.
3. Navigation uses 11-pixel horizontal insets, 35-pixel rows, 6-pixel corners and a 55-pixel footer. New chat and search have generous unobtrusive targets. Keep active selection visible when sibling actions appear. Let dense views use the existing short-height rules.
4. Center the reading column at a maximum width of 745, with 22 between messages. User text gets a single quiet background. Assistant prose sits directly on the canvas. Show run detail on demand. Use one hairline above a change review. Keep change summaries visible and put less frequent repository actions in More.
5. The composer is at most 765 wide. Keep the environment, attachment state, editable text and controls in one surface. Use a 33-pixel send control and compact 32-pixel selectors. Distinguish work mode from permission. Preserve all permission choices, confirmation steps and ordinary reverse Tab navigation. Changing tools, opening Settings or collapsing voice retains draft text, attachments, cursor and target.
6. Tool content has 18 by 21 padding and 19 between sections. Active tab uses a 2-pixel underline. Compress secondary labels with the existing `tools` container queries before hiding the active label. Keep accessible names. Full-width tools, including Browser, offer **Show chat** and restore prior widths.
7. At 860 and below retain one primary pane with dismissible side surfaces. Keep the underlying conversation mounted. Use container-based layout for narrow panes inside wide windows. Stacked controls and internal scrolling are preferable to truncating a choice or losing a target.

## Settings and voice

**Settings.** `#settings-layer > #page` is at most 1210 × 822, radius 15, over a 68% black scrim. Keep the actual workbench visible behind it and inert. The 62-pixel title row has a close control at right. The 228-pixel navigation column has a persistent search field and a scrolling list. The detail column scrolls independently, with 27 / 34 / 32 padding, a 19-pixel 580-weight heading, flat rows, single dividers and aligned right-hand controls. Use the existing `.switch` with a round white thumb and 15-pixel travel. Keep the component’s neutral surface tokens and theme overrides. Scope must be explicit for project and device settings. On narrow screens follow the dialog’s responsive rules. Focus the search field on entry, contain Tab, support Escape and restore focus on exit.

**Compact conversation.** Respond to the width of `#center`, including a wide browser beside a narrow conversation. At `@container chat (max-width: 699px)` the full-size input sits above a single row of compact icon controls. Keep the chat title and the summary control visible. Supply the full project and title on `#th-title`, the working copy on `.thread-branch`, and accessible names and keyboard tooltips on compact controls. Below 400 pixels the environment controls move above the draft. Keep status, errors and risky permission notices legible. Ellipsize long tool and worker names with the full name available on focus. Preformatted text scrolls within its block. Escape from a maximized browser restores the prior split and draft.

**Workspace summary.** The final control in `.thread-head` is `button.thread-summary`, two horizontal strokes with aligned dots. Its 32-pixel target stays independent of the branch and conversation menus. In `summary.ts` and `summary.css`, align the upper-right edge of `#workspace-summary` below its trigger. The modeless panel is at most 352 pixels wide, with a 12-pixel radius, five flat groups and inset hairlines. Constrain the panel to the viewport with an eight-pixel gutter and internal scrolling. Opening it keeps the chat, composer and tool widths fixed. Escape restores focus to the control. Outside clicks and changing conversations dismiss it.

Changes uses only the selected checkout. Outputs and decisions follow the current conversation, project and working copy. Sources describes tools allowed for the selected model or configured by its CLI. Environment reports the actual host mode and OS when available. Show missing measurements as unavailable. Never treat missing diff data as clean, a finished parent run as proof all workers finished, or a configured connector as a live session. Opening this surface issues local reads only. Links lead to the existing review, working-copy, assignment and settings flows. Keep the status visible before a user chooses a destination. Exercise normal, compact and phone layouts using `tests/workspace-summary.py`.

**Live voice.** Keep `#voice-dock.voice-stage` in the original chat. The voice view is at most 620 wide. The mark occupies a responsive `clamp(178px,32vh,306px)` canvas above phase and caption. Preserve the original filament motion, unbroken silhouette, response to audio, silence state and reduced-motion behavior in `voice-visual.ts`. Never simulate audio activity in the product. Keep current project and task identifiable, and show pending cross-project actions in the adjacent tool pane. Preserve separate microphone, speaker, return, end-call and task-stop behaviors.

**Playback.** The voice and speed popover is 288 wide with a 13-pixel radius, 47-pixel minimum speaker rows, readable names, a checkmark and one labeled speed control. Respect available voices. A narrow trigger may collapse to an icon. The open list must show complete names and selected state.

**Mini controller.** When navigating away, retain the live session and its original target. `#voice-bubble.on` or `#voice-dock.on.collapsed` occupies its own row, at most 430 wide, normally 60 high, above the composer or beside the open dialog. The smaller V, original chat name, elapsed time and control cluster must fit. Only deliberate dragging moves it into a floating position. Returning restores the original conversation.

### Dictation feedback

The approved [Team goal example](assets/readme/mic-listening.png) applies to chat, replies, feedback and long editable fields. Put one microphone inside the editor with space reserved for writing. Keep Start and Stop in the same place. Show listening only after capture starts. A visible stop control, elapsed time and one workspace signal identify the active field. Drive the waveform from audio or recognition events. Keep a steady indicator with reduced motion. During transcription show progress and preserve the draft. A late result belongs only to its original editor.

The microphone stop sound is **off by default**. Respect the choice in Settings → Voice across reloads. Microphone feedback must remain understandable in silence, in both appearances and in the smallest tile. Keep live-call controls distinct from field dictation. See [the regression tests](../tests/mic-feedback.py).

## Interaction and regression checks

- Use `icon()` and the shared stroke vocabulary in `dom.ts`. Typical glyph size is 16–18 in a 28–34 desktop target. Enlarge touch targets to about 44. Use a waveform for voice, a chart for provider usage and a speech bubble for comments. Bind an explicit accessible name and tooltip to an icon-only action. Keep text for consequential decisions such as approve, publish and discard.
- Anchor menus to their trigger and constrain the menu inside the viewport. Keyboard focus must reveal contextual actions. Use a visible focus indicator and restore focus when dismissing a layer. Escape dismisses the nearest transient surface first. Preserve IME, text selection, clipboard and keyboard navigation. Respect reduced motion.
- Avoid dashboard tiles, nested cards, repeated row buttons, heavy shadows on permanent surfaces and rounded badges for ordinary metadata. Give a single primary task the strongest contrast. Reserve depth for menus, dialogs and genuinely floating tools.
- Inspect both resting and active states. Compare header baselines, pane widths, wordmark, reading measure, selected rows, composer position, popup anchors and exposed controls against approved references with fonts loaded. Check a short laptop window, normal desktop, 1920 × 1200, a narrow screen and 200% zoom. Test light, dark, strong contrast, a custom accent, both interface languages, long names and keyboard-only use.
- Compare deterministic fixtures separately from changing run data and animation frames. Do not regenerate a baseline to conceal an unexpected difference. Explain intentional changes and keep the prior reference for comparison. No private files, live account data, microphone input or provider calls are needed for a visual test.

## Approval boundary

The Platinum shell, logo, changes menu, Settings direction, live voice stage, mini controller and playback picker establish the visual standard. An illustrative demo shows the intended appearance. Runtime behavior, permissions, available models, estimates and costs must come from the application. New review and multi-agent views inherit this system. Their in-progress layouts, synthetic values and proposed abilities require explicit evaluation before becoming new visual baselines.

## Approved feedback interactions

See the [reference gallery](platinum/README.md) and [rebuild steps](WORKBENCH-HANDOFF.md). The compact pin editor, grouped comments, side-by-side revision and inline reply are the approved direction. Preserve the relationship between the mark and the note, the message selection and its separate reply, and each request and its exact version.

- In chat, use `reply-editor.ts` and `reply-editor.css` for the selection, microphone and independent text box. Keep Quote in chat, Add to batch and Send distinct, with accessible names. Preserve the main draft.
- In the Review board, use `review-board.ts`, `review-board.css`, `review-workspace.css` and `review-voice.ts`. Keep the small point visible beside its number and the editor clear of the target. Place advanced position fields behind a disclosure. A resolved thread can reopen. Saving feedback, preparing an instruction and approving a version are different actions.

- Every numbered review pin uses an opaque charcoal surface (`#171A20`), white digits, a white rim and a dark outer edge. Selection changes the edge. Keep focus separate. This applies to saved and pending marks on the preview and Review board, including their matching comment numbers. [Check the marker against five backgrounds](continuity/pre-100/pin-contrast.png). A point near the edge must keep its original coordinates even when the label moves inward.
- Check the painted voice symbol at 100%, 125% and 200% display scaling. Canvas translations use backing pixels. Measuring the canvas box alone misses an off-center drawing.

## Component review

Use one accent cue for a selection. Tabs, including Week and 5h, get a thin underline. Rows get a short edge mark and clearer type. Menus use a checkmark for a saved choice. Keep actual switches and radio choices recognizable. Never add a second fill, border or shadow behind the selected item or its enclosing strip. Do not move content on selection. Actions can still look like buttons. Preserve a separate keyboard focus outline with breathing room. Exercise [rendered selection lint](../tests/selection-lint.js) via `tests/desktop-additions.py` alongside Impeccable. Inspect both themes and the user’s chosen accent.

Use [Impeccable](https://github.com/pbakaus/impeccable) in refinement mode alongside the local review guide. The existing Platinum references set the visual direction. Start from an existing control, text style and spacing pattern. Keep the conversation readable and place secondary actions where they are used.

- Use a small icon and plain label for file references, quotes and secondary details. Group long lists behind one descriptive row. Keep the title and each action separate. Avoid nested interactive elements, including buttons inside a clickable row.
- Keep a clear primary action, explicit decisions and visible selected states. For file lists, tint the keyboard-focused row, accent its icon and underline its label. Leave space at both edges for the icon, disclosure arrow and high-contrast focus outline. Check expanded rows and the last action at minimum height.

1. Run `npm --prefix ui run lint:ui`. The pinned detector also runs before `npm --prefix ui run build`. Fix findings at their source. Never hide them with a broad exclusion.
2. Source lint uses pattern matching on TypeScript and CSS. It cannot see the final layout or grade a PNG. Inspect live fixtures and their screenshots independently. Use the installed detector against an isolated local fixture for rendered checks. Keep production profiles and credentials out of captures.
3. Inspect the full path at 480 × 360, side by side, maximized and restored. Check regular and enlarged text, translated labels, keyboard, hover, empty, progress, confirmation and failure states. Verify adjacent controls, attachment and message alignment, clipping, contrast and draft preservation.
4. Record the evidence separately from open checks. If verification is requested from a second reviewer, give them the actual captures and the reference gallery. Leave the approved reference gallery intact.

### Small desktop regressions

- Keep only the standalone V at 860 px and below. The full wordmark includes a V already. Check light and dark themes after a resize.
- In short desktop windows, keep Settings, voice and EN/ES together below a single scrolling area. Scroll to both ends with usage expanded. Keep the brand clear above it.
- Verify the first and last visible filenames, remove controls and Send after tabbing through eight files at 480 × 360. Check the 19 px interface separately from the 32 px reading preference. Do not lower the reading limit to mask unrelated layout defects.
- Size image markup to the image and tools, within the window. Preserve the aspect ratio and stroke positions on resize. Check a small image, a landscape capture and a tall portrait before approving it.
