# VectoCode desktop menus

**Approved direction** · Keep File, Edit, View and Help on desktop. The four labels beside the title felt crowded. The updated study starts with one menu button beside the navigation arrows. It opens the four groups on demand and preserves the project, title, branch and summary. Keep the workbench at full height. Use the system menu bar on macOS. The four-label and extra-row views remain for comparison.

[See the quiet header](VectoCode-Desktop-Menus-Closed.png) · [Open the four groups](VectoCode-Desktop-Menus-Grouped.png)

![Four groups from one button](VectoCode-Desktop-Menus-Grouped.png)

The direction is approved. The revised placement is an offline prototype. The live desktop command wiring and platform checks remain open under B09. Download the HTML file and open it locally to try the controls.

[Compare placements offline](VectoCode-Desktop-Menus.html) · [Integrated](VectoCode-Desktop-Menus.png) · [Separate row](VectoCode-Desktop-Menus-Row.png) · [Minimum window](VectoCode-Desktop-Menus-Compact.png) · [Launch size](VectoCode-Desktop-Menus-Default.png)

The study uses actual workbench captures with synthetic local data. Menus, focus, layout choices and sample editing work in the page. Selected commands show captured destinations or explain the action. The sample clipboard stays in memory. The study does not open files, start a terminal, contact providers or modify VectoCode.

## What already exists

The desktop shell in `crates/vectocode-desktop/src/main.rs` builds a tray menu with **Show VectoCode**, **Open Phone Companion** and **Quit VectoCode**. Its normal and fallback windows start at 1400 × 880 with a 960 × 620 minimum. The workbench in `ui/src/main.ts` has panel, voice and language controls. Search and commands is accessible from the sidebar and Ctrl+K. Neither the workbench nor its Windows or Linux shell registers a custom application menu. On macOS the pinned Tauri 2.13.0 default supplies application, File, Edit, View, Window and Help menus. The stock entries cover system functions. The project and review commands below still need wiring.

## Command map

| Menu | Entries, in display order | Implementation path |
|---|---|---|
| File | New chat · Open project folder… | `new-chat`, `add-project` and the existing folder dialog. New chat already supports Ctrl+Alt+N. |
| | Attach files… · Add review copy… | `attach-files` preserves the draft owner. `board-new` opens Review for the active chat and working copy. Disable it when that target is unavailable. |
| | Settings… · Quit VectoCode | `nav` to Settings. Route Quit through the desktop’s `request_exit` and its active-work confirmation. Never bypass it with a raw process exit. |
| Edit | Undo · Redo · Cut · Copy · Paste · Select all | Use platform editing commands for the focused field and selection. The new menu needs context-aware enablement and focus routing. Undo only changes text in that field. |
| View | Workspace summary · Needs attention | `workspace-summary` uses the visible header button as its anchor. `open-attention` covers all projects. Retain the scope label on the destination. |
| | Sidebar · Right panel · Expand right panel | `toggle-sb`, `toggle-rp`, `toggle-rp-expand`. Show current visibility with checks. Change Expand to Show chat when maximized. |
| | Work · Files · Changes · Browser · Context · Review · Terminal | Use `showPanel` with the existing tab IDs, `open-outputs` for the current chat’s Review and `term-toggle` for the terminal. Reveal the right pane first. Only deliberate selection can start a terminal. |
| Help | Search and commands… · Keyboard shortcuts | `open-palette` and `open-shortcuts`. The existing `?` trigger is specific to an empty composer. |
| | VectoCode guide · About VectoCode | Add a packaged local guide and a version and licenses view. About can use native metadata. Neither requires project data. |

## Interaction rules

- Measure the actual header, using the active font, language and zoom. At the launch size the chat is about 702 pixels wide. At the minimum it is about 410. Switch to one control before truncating core targets. A 32-pixel row consumes 5.2% of a 620-pixel window. Keep the menu reachable beside the existing shell controls even with either pane collapsed or the right tool maximized.
- On Windows and Linux, F10 focuses the menu. Support arrow keys, Enter, Escape, visible focus and localized Alt mnemonics where the window manager permits. Preserve Ctrl+K, Ctrl+. and Ctrl+Shift+. Use one accelerator owner. Keep the browser build’s native browser shortcuts. Avoid binding app-wide Ctrl+W, Ctrl+F, Alt+F4 or Ctrl+C to workbench actions.
- Preserve the prior focused field, selection and draft. Escape returns focus. Disable actions with no valid target. Leave terminal, embedded browser, IME, AltGr and modal keyboard handling intact. Editing a passage never changes repository history. Revalidate project, chat and checkout after asynchronous dialogs.
- On macOS put Settings, About and Quit in the VectoCode application menu, keep Services and Window, and use native Command shortcuts. Route Quit through the same active-work guard. Closing a window must still respect Run in background. Keep the companion and tray separate.
- Dispatch allowlisted command IDs to the actual originating workbench window. Verify the normal and fallback window labels. Menu opening, hovering and focus changes must stay read-only. Native OS behavior still needs device validation before any implementation ships.
