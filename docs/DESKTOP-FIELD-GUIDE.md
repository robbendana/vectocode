# Desktop field guide

Use [the roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) for scope and [the verification record](DESKTOP-VERIFICATION.md) for evidence and unresolved checks. These features belong to the development branch.

The [compact sidebar and browser tabs](continuity/pre-100/tabs.png) and [Security pane](continuity/pre-100/security.png) show the new interface with synthetic data. Reproduce them with `VECTOCODE_MENU_SHOTS=private/desktop python3 -B tests/desktop-additions.py` after building the UI. Keep these captures separate from the approved Platinum gallery.

## Send or retrieve a file

Select **+ → Add files or screenshots** to import a copy, or paste directly. Expand the file count to review individual files. You can draw on screenshots or switch to extracted text. For formats, privacy and size limits, see [attachments and delivery](THREAD-DISPLAY.md#attachments-and-delivery).

## Find a chat or tool

The menu beside Back and Forward contains File, Edit, View and Help. F10 opens it in the desktop app. Arrow keys move between groups. Escape dismisses the current layer. Edit commands follow the focused field or terminal. Closing the window and quitting the background workbench have different effects.

Pins appear once at the top. Projects contain their own chats. Conversations contains chats outside a project. Collapse a project or Workspace if you need more space. The two labeled checks share a row above shortcuts for Schedules, Extensions, Usage, Connectors and GitHub. Hover for a name or use Tab. The sidebar becomes a single scrolling area at short heights. Use the native title bar to tile VectoCode beside another app. The minimum client size is 480 × 360. A narrow layout switches between chat and the side panels.

Use the chat’s options to archive. Open Settings → General → Archived chats to search by name, project or working copy and restore the chat. Resolve missing copies before working there. Permanent thread deletion requires confirmation and leaves the project files alone. Finish active work first.

Under a completed answer, use Copy, Reply, Pin, Read aloud, reactions or More. Search reactions or choose a recent one. Removing one message hides it in the chat and leaves a Restore action. Its original content remains in local storage. This does not retract anything already sent to a model. Context shows where token figures come from. Its free space and cleanup threshold use the displayed budget. Estimated rules and memory can overlap. The tools available to a model can exceed the tools actually loaded.

## Move through a long chat

Use the **up arrow** on the left of the conversation to reach the beginning. The **down arrow** returns to the latest output and follows new replies. The small dot shows where you are. Select a mark to jump to a message, or drag anywhere along the line to skim a long reply. This [timeline](continuity/pre-100/thread-timeline.png) appears when the chat is taller than the available space.

With the timeline focused, use ↑ and ↓ to move between messages, Page Up and Page Down to move by screen, or Home and End to go straight to either end.

## Make a conversation easier to read

Under **Settings → Appearance**, choose **Chat text size** and select **Apply**. Try 20 or 24 px first. The largest choice is 32 px. This changes messages, code, tables and live output while leaving menus, the sidebar and typing area at their own size. **Automatic** follows the interface setting. Use **Text size** for the interface and **Contrast → Strong** for more contrast. These choices stay on this computer.

Underlined words use your highlight color. Follow them to the named file, page or part of VectoCode. Select the arrow beside a long value or group of work steps to inspect it. To see details by default, set **Conversation steps → Verbose** in Appearance.

## Read a mixed answer

Use **Copy text** for a ready-to-send note, **Copy code** for one snippet, or **Copy table** for spreadsheet columns. Use the small disclosure arrow to bring a long block back into view. **Copy message** still copies the original response. HTML starts as source. The optional preview shows structure with scripts and network requests disabled.

Ask the model for the file itself. Select its relative link to open it in the conversation. Use **Save a copy** to keep a second copy or **Open in Files** to inspect the original. Select a local recording to display a player. A web link opens only when selected. The [conversation audit](THREAD-DISPLAY.md) includes examples, limits and the comparison with ChatGPT, Codex, Claude Code and Antigravity.

Use [internal links](THREAD-DISPLAY.md#links-inside-vectocode) in a conversation to open a screenshot on the Review board, jump to a saved message or find a schedule template. To share a reference in the same chat, choose **Copy message link** under More or **Copy review link** beside Open review board. Paste the link into the chat. Template links focus the card and leave the schedule untouched.

## Review a change

1. Select the project and working copy. Open **Code Review** in Workspace. Check the name shown above the run button. GitHub connections can show the repository’s returned open pull requests. Search by title, author, number or link. A matching account name enables the authored group. Opening a request goes to GitHub. No review or approval is published.
2. Use **Check changes** to flag common review issues such as conflict markers, filtered tests, debugging statements and unfinished paths. Open a finding to focus the corresponding added line in the current changes, or the file if the line is absent. Inspect the surrounding code. Select a line for feedback. Use the existing Review board for artifacts.
3. Choose **Security → Scan changes** for a separate local check of private key markers, certificate verification settings, all-interface bindings and broad workflow permissions. Read the suggested remedy and verify the context yourself. After an edit, rerun the check and relevant tests. A finding can be a false positive. A clean result cannot establish that the project is secure.

Both checks read the same masked Git changes as the Changes pane. They inspect additions in staged and unstaged tracked text. Untracked, protected and binary files have no analyzed content. No project scripts run, model calls occur or source lines get stored in reports. The latest ten reports per project, working copy and check type contain counts and at most 100 findings each. File paths remain local. Reports refer to the time of the check. Historical line numbers may have moved. These local patterns have no dependency database, whole-project analysis, exploit validation or independent model judgment.

The [check handler](../crates/vectocode-server/src/project_checks.rs), additive database table, [pane](../ui/src/project-checks.ts) and [restart harness](../tests/desktop-continuity.py) work together. The [API contract](API-CONTRACT.md#desktop-checks-messages-and-tab-selection) defines the routes. Test review scope with a disposable repository containing both staged and unstaged edits. Confirm that a different working copy cannot retrieve the same history.

## Browser and computer access

- Open Browser. Use **+ New tab** inside the browser for another page. Select a tab to return to its history and page state. Stop ends the session. Switching to a separate window restarts the browser after confirmation and loses unsaved page input. The page image and Windows monitor capture are different operations. Inspect what is visible before sharing.
- In Settings → Connectors, enable the built-in tools connector. Review **Extensions → Model access** for the intended model. A provider must support and receive those tools. The managed browser’s current tab is shared with authorized browser tools. Keep unrelated pages closed. Stop the managed session or disconnect the connector to revoke further access.
- The built-in tool endpoint checks registration and the global Plan setting. Computer actions request an individual desktop decision. Review the requested input or capture and the foreground window before allowing it. Deny to refuse. The server expires an unanswered request after 45 seconds. There is no unattended computer grant from the model. System integration depends on the platform. The browser tool harness uses synthetic requests, an isolated profile and loopback pages.
- [Tab management](../crates/vectocode-core/src/browser/tabs.rs) uses the selected browser target. [Browser tests](../tests/browser-tabs.py) cover state, navigation, stale close and revocation. Revalidate real provider tool assignment, native prompts and Windows input before trusting a live session.

## Speech

The first desktop launch checks supported local command-line tools and displays their reported sign-in state. A missing provider stays unavailable. Existing sign-ins are reused locally. Choose Kokoro for US English, Kitten for a smaller English download or Piper for Mexican Spanish. The first-run confirmation includes Whisper for dictation. The notice shows the upper download size, time estimate at 10 Mbps, license information and free-space requirement. Set up later skips download. [Local tools](LOCAL-TOOLS.md) covers changes, verification and removal.

Use the speaker under a reply to start or stop reading. Automatic readback after dictation is a separate preference. Voice calls own the microphone. Preparation can load the selected installed pack before playback. One local reader is retained for up to five idle minutes. Speech uses the original text for display and a normalized copy for narration. A short opening phrase reduces startup work. The player schedules up to two decoded clips on a shared clock where supported. An underpowered CPU can still take longer to produce a clip than to play it. Check both time to first sound and gaps during a long read on the intended machine.

## Design references

- [Codex review](https://developers.openai.com/codex/code-review) and [Codex Security](https://help.openai.com/en/articles/20001107-codex-security) informed the separation of review and security findings. [OpenAI’s description of validation](https://openai.com/index/codex-security-now-in-research-preview/) explains why a pattern match alone is insufficient.
- [ChatGPT message actions](https://help.openai.com/en/articles/8142208-using-the-chatgpt-mobile-app-classic-experience) and [Slack reactions](https://slack.com/help/articles/202931348-Use-emoji-and-reactions) informed compact controls. Sending, sharing and rerunning are never side effects of a local reaction.
- [ElevenLabs guidance](https://elevenlabs.io/docs/overview/capabilities/text-to-speech/best-practices) informed speech normalization and pacing. [Edge Read aloud](https://explore.microsoft.com/en-us/edge/features/read-aloud) illustrates voice and speed controls. These are design references. Local narration has no dependency on these services.
