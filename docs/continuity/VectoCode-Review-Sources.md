# VectoCode · Human review references

First-party documentation checked December 12, 2026. The Claude Code desktop workflow and the Claude Projects knowledge model are documented separately. The notes below distinguish product documentation from checks for VectoCode.

## [Claude Code on desktop](https://code.claude.com/docs/en/desktop)

A session begins with an environment, a project folder where applicable, a permission level and a model. The Changes view supports file-by-file review, line comments and sending several notes together. A new diff lets the person check the result. A cloud comparison may leave out local, unpushed changes.

**VectoCode check** · Keep the exact working copy and revision visible when a note is written, sent and revisited.

## [Claude Projects](https://support.claude.com/en/articles/9519177-how-can-i-create-and-manage-projects)

Knowledge and instructions added to a project carry into its chats. This does not mean every conversation automatically contains the contents of all other chats.

**VectoCode check** · Show which attachments are project resources, which belong to this chat and which excerpts will travel with feedback.

## [Claude Artifacts](https://support.claude.com/en/articles/17153992-what-are-artifacts-and-how-do-i-use-them)

In documents and Markdown, a person can select the text to change. Template documents, slides and designs can offer direct editing. Multiple Markdown requests can be collected into the next message. For eligible interactive artifacts, the in-artifact beta supports pointing at part of a page, saving a new version and undoing a change. Availability varies by artifact type.

**VectoCode check** · Separate a note, an edit and a request to the model. A later revision needs a way back to the exact earlier content.

## [Claude keyboard and screen reader guide](https://support.claude.com/en/articles/17457950)

In a deck or design, comment mode lets a keyboard user navigate to a slide, object or artboard. The person can write, post and reply to the comment, and separately choose whether to send it to Claude. Escape moves focus back out in stages. View-only access limits commenting there.

**VectoCode check** · Retain a keyboard route, preserve draft text on dismissal, and make sending to an agent explicit. Keep the original asset intact when the person has no edit rights.

## [OpenAI Codex code review](https://developers.openai.com/codex/app/review/)

The review pane can show the working tree, staged changes, a commit or a branch comparison. People can leave line feedback and inspect findings in the current chat or a separate review. Reviewing in chat by itself does not publish a comment, approve or merge a pull request.

**VectoCode check** · Show comparison scope and destination. Keep internal feedback distinct from publishing or accepting changes.

## [OpenAI browser annotations](https://developers.openai.com/codex/app/browser/)

A reviewer can annotate an element or drag over an area, save notes and then ask for changes in chat. The example returns to the same page and checks the corrected interactive state.

**VectoCode check** · Retain viewport and target context. Recheck the same state when comparing results.

## Additional requirements from this review

Voice feedback on any selected passage, local speech recognition, versioned pins, notes at a specific audio or video time, animation frame review and a shared review board are VectoCode requirements. These sources do not establish that every reference product supports every one of those features.

A review should be traceable from the selected item through the edited comment, delivery receipt and returned revision. Requesting a change and accepting the result are distinct user actions. Unsupported formats, stale notes and missing tools should be visible.


## Review controls and interaction details

[Claude Code Desktop, reviewing a diff](https://code.claude.com/docs/en/desktop#review-changes-with-diff-view) documents the add control beside a line, Enter to collect a comment, then submitting a group of comments. The revised diff can be reviewed again. This is the code workflow. The visual comment bubble, thread, microphone and in-place note are observations from the supplied artifact screenshots.

[OpenAI, Introducing Canvas](https://openai.com/index/introducing-canvas/) describes selecting a specific part of an artifact for a targeted edit, inline feedback, direct editing of text or code, and returning to an earlier version. It does not establish the capabilities of a live voice call.

The comparison will check the same task in VectoCode. Mark one location, add a private note, choose which notes go to the agent, return to the marked spot, inspect the new version, and reopen the same conversation if needed.
