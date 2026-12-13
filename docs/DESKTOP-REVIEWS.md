# Desktop reviews and Live Voice

Open **Code Review** to ask what a change might break and what to test. Open **Security** to check a selected project for common risky settings. Both use the center and right side of the workbench. The sidebar stays available. On small displays, open an item to read it and use the list link to return. **Back to chat** returns to the conversation. Visual feedback on an image or page still belongs in the Review board.

## First run

1. Open the chat that owns the work. Check the project and working copy.
2. Choose **Code Review → Review changes** or **Security → Start scan**. The initial local checks use no model tokens. You can change scope or request a second opinion first.
3. Read the plain-language result and the number of files and lines checked. Expand coverage before relying on it. Recheck important areas yourself, especially skipped files.
4. Open the file location or use **Fix in chat** beside an open finding. Check the chat name and model shown there. This requests real work using that chat’s permissions and plan. Your unsent message stays separate. Run the checks and relevant tests again after the edits.

| Workspace | What it shows | What the result means |
| --- | --- | --- |
| Code Review | Pull requests, History and Rules. Search, switch list density, choose groups and inspect a request’s summary, files, comments and checks. | Local patterns include unfinished changes, conflict markers, disabled tests and debugging code. A model can explain possible regressions. GitHub status belongs to the revision returned by GitHub. No review is posted. |
| Security | Scans, Findings and Repositories. Pick project files, a folder, a commit or recent changes. Filter saved findings and mark each open, reviewed or dismissed. | Local checks flag private key markers, disabled certificate checks, broad workflow permissions and services listening beyond the computer. A match needs context. No matches gives no assurance about untested behavior. |

[Code Review](continuity/pre-100/workspace-review-inbox.png) · [Starting a scan](continuity/pre-100/workspace-security-setup.png) · [Fix in chat](continuity/pre-100/workspace-review-finding.png) · [Small window](continuity/pre-100/workspace-security-tile.png). These are rendered workbench screens with sample records.

## What the workbench actually checks

- The [source reader](../crates/vectocode-server/src/project_checks/source.rs) obtains the selected changes, commit or project files. The changes scope uses added lines from staged and unstaged tracked text. A project scan includes eligible untracked files in Git and supports folders outside Git. It reads up to 500 candidate files and 8 MiB in standard mode, 3,000 and 32 MiB in deep mode, with a 512 KiB per-file limit. Protected, binary, oversized and unreadable content can be omitted. A deeper local scan increases coverage. It does not run project scripts, probe services or check a dependency advisory database.
- The [GitHub adapter](../crates/vectocode-core/src/github/inbox.rs) uses the existing signed-in connection for read-only requests. Authored, requested, team and merged groups depend on available account information. A request can qualify for more than one group. Show it once. Treat limited permissions, missing patches, bounded pages and incomplete checks as partial evidence. Check the repository and revision again before reviewing a selected change.
- Local checks work without a reviewer. For a second opinion choose an available model explicitly. A separate [review session](../crates/vectocode-core/src/verification/review.rs) uses restricted access. Code Review can send masked file names and partial patches up to 12,000 characters, or 24,000 for deeper review. Security sends warning categories and counts only. Both can include the optional instructions you enter. Masking has limits. Leave out secrets. Hosted providers may charge. A failed or unavailable opinion leaves the local result intact.
- [History](../crates/vectocode-server/src/project_checks.rs) keeps ten reports per project, working copy and kind. It records scope, coverage, up to 100 findings, decision state and model receipt. Source patches, raw matched values and the model’s reply are excluded from saved reports. The advice is temporary. The workbench never treats reviewing or dismissing a finding as evidence of a repair.
- [Fix in chat](../crates/vectocode-server/src/project_checks/fix.rs) uses a stored report ID and finding index. It rebuilds the instruction from saved open findings. It checks thread identity, project, copy, mode, model, permissions and file evidence. A report with no origin cannot choose a chat by title. A busy or archived chat, stale file, changed configuration, missing local revision or duplicate submission requires a fresh check. A report can launch once. Use **Fix all open findings** for several at once. Fleet retains its team review step. Requesting a fix, completing a run and verifying the repair are separate events.

## VectoCheck

The native [validator](../crates/vectocode-core/src/vectocheck.rs) is pinned in Cargo and shipped under its [MIT license](licenses/VectoCheck-MIT.txt). **Rules** shows available `.vectocheck/*.air` rules. Checks also run in the existing verification path after agent edits. A rule may verify, produce a counterexample, remain inconclusive or fail to parse. Verification describes the rule itself. It cannot prove the application implements that rule. The bounded reader considers up to eight files, 16 KiB each, and eight functions per file.

**Security → VectoCheck tool guard** is off initially. Inspect the preview before enabling it in the desktop. The [bundled policy](../crates/vectocode-core/src/desktop-gate.air) checks supported built-in browser and computer tool requests locally. Allow passes the request on to normal permission checks. Ask requires a decision. Block denies it. The recent decision list contains metadata. The guard never grants tool access or covers arbitrary third-party tools. Local verification and guard decisions consume no model tokens.

## One live conversation

In **Settings → Voice**, choose a live provider and enable **Coordinate the workspace** if you want to share workspace information with it. Check this choice again when switching providers. Start a live call. Dictation and local read-aloud are separate. [Voice settings](continuity/pre-100/workspace-voice-preferences.png) shows an example.

Try “How are the three projects doing?” Then ask “Have the first chat finish the copy, ask the second to test it, and start a new project for the demo.” Check the destinations and approve the assignments. Ask for progress again without stopping the running jobs. To change the next job, ask to switch an idle chat to Spark, Director or Fleet and choose a connected model. A new folder requires a destination picked on the computer and confirmation. Existing folders are protected. Creating a thread starts no paid work by itself.

The live model interprets speech and asks for actions. A thread’s working model does its own job. The Rust engine resolves destinations, checks permissions and reports actual results. TypeScript shows the same views, confirmations and drafts used by pointer and keyboard. No Python runtime is required for this coordination.

| Request | Workbench response |
| --- | --- |
| `workspace_status`, `workspace_models` | Return current paged project and thread metadata, activity, decisions and connected choices. Never infer completion from elapsed time. |
| `workspace_plan` | Stage up to eight assignments to identified chats. Review before directing, stopping or resuming work. Changed plans need a new decision. Fleet keeps its own review. |
| `workspace_new_thread`, `workspace_configure` | Confirm the destination or next-task change locally. Recheck the live session and target. Never swap a running model. |
| `workspace_view`, `workspace_open_thread` | Navigate to a named workbench surface or exact thread. Preserve the draft. |
| `workspace_controls`, `workspace_use` | Offer supported visible navigation controls with short-lived, single-use handles. Reject stale, hidden or out-of-scope controls. Navigation cannot approve a decision. |
| `workspace_check` | Request a confirmed local review or defensive check and report coverage. A new check does not start a model fix. |

The [provider bridge](../crates/vectocode-core/src/voice/coordinator.rs), [desktop dispatcher](../crates/vectocode-server/src/voice_coordinator.rs) and [navigation controls](../ui/src/voice-controls.ts) define the supported actions. Workspace sharing includes names, model choices, progress and control descriptions. Status requests exclude draft text, files and full chat histories. Audio and anything spoken still go to the selected live provider. Do not assume a microphone can distinguish side conversations reliably. Mute it for private speech.

For quick answers respond directly. Let the model choose a short acknowledgment for a real delay. Ask when the target is ambiguous. Treat a question as a question, a correction as a revision and an unrelated conversation as no instruction. Interrupting spoken output does not cancel a job. Report unconfirmed results honestly. This is a bounded set of actions. The call cannot operate every control, invent a destination or approve its own work.

## Design sources

The owner’s screenshots established the separate workspace and list/detail layout. Public references informed the workflow and wire formats. The implementation uses VectoCode’s own session, permissions, review and storage paths.

- [OpenAI review](https://developers.openai.com/codex/app/review/), [GitHub integration](https://developers.openai.com/codex/third-party/github/) and [Security workbench](https://developers.openai.com/codex/security/plugin/workbench/).
- GitHub [pull requests](https://docs.github.com/en/rest/pulls/pulls), [team membership](https://docs.github.com/en/rest/teams/teams#list-teams-for-the-authenticated-user) and [checks for a revision](https://docs.github.com/en/rest/checks/runs#list-check-runs-for-a-git-reference).
- [OpenAI Realtime](https://developers.openai.com/api/reference/resources/realtime), [Gemini Live tools](https://ai.google.dev/gemini-api/docs/live-api/tools) and [xAI Voice Agent](https://docs.x.ai/developers/model-capabilities/audio/voice-agent).
