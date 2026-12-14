# VectoCode Phase 1 API Contract

- **Server bind:** `127.0.0.1:${VECTOCODE_PORT:-4177}` (localhost only)
- **Data directory:** `${VECTOCODE_DATA_DIR:-<platform_app_data>/vectocode}`
- **Static UI:** Serves `ui/dist` at `/` with SPA fallback (`index.html`). If `ui/dist` is missing, returns a clean `200 OK` HTML placeholder explaining `npm --prefix ui run build`.
- **Content-Type:** All REST endpoints accept and return `application/json` (UTF-8).
- **Error shape:** Non-2xx responses return `{ "error": "<plain-English message>", "code": "<snake_case_code>" }`.
- **Secret redaction guarantee:** Every terminal stream, log, diff, command output, and preview passes through `SecretMasker` so sealed vault values never appear in plaintext.

---

## 1. Health, System Info & Doctor

### `GET /api/health`
Response `200`:
```json
{
  "ok": true,
  "version": "0.1.0",
  "dataDir": "<redacted_or_active_flag>",
  "testAdapter": false
}
```

### `GET /api/system/info`
Response `200`:
```json
{
  "os": "windows",
  "arch": "x86_64",
  "totalRamGb": 16.0,
  "availableRamGb": 8.4,
  "ramHeavyBuildCap": 2,
  "activeHeavyBuilds": 0,
  "cpuCount": 12
}
```

### `GET /api/doctor`
Runs real checks on installed CLIs (`claude`, `agy`, `codex`, `git`), worktree health, keychain/vault status, `.worktreeinclude`, and setup script readiness.
Response `200`:
```json
{
  "ok": true,
  "checks": [
    {
      "id": "git",
      "label": "Git CLI",
      "status": "pass",
      "detail": "git version 2.47.0"
    }
  ]
}
```
`status` is `"pass" | "warn" | "fail"`.

---

## 2. Projects & Worktrees

### `GET /api/projects`
Response `200`:
```json
{
  "projects": [
    {
      "id": "proj_abc123",
      "name": "vectocode",
      "path": "...",
      "defaultBranch": "main",
      "pinned": false,
      "archived": false,
      "createdAt": "2026-12-10T12:00:00Z",
      "updatedAt": "2026-12-10T12:05:00Z"
    }
  ]
}
```

### `POST /api/projects`
Request:
```json
{
  "name": "my-app",
  "path": "/path/to/git/repo"
}
```
New projects return `201` with `{ "project": { ... } }`. If the same physical folder is already registered, the engine returns `200` with `{ "project": { ... }, "alreadyOpen": true }` and the existing project ID. An archived project stays archived until the user explicitly restores it. Registration leaves project files and worktree metadata in place.

### `DELETE /api/projects/:id`
Deletes VectoCode database registration only (never deletes user repo files on disk).
Response `200`: `{ "ok": true, "id": "proj_abc123" }`

### `GET /api/projects/:id/worktrees`
Response `200`:
```json
{
  "worktrees": [
    {
      "id": "wt_main",
      "name": "main",
      "branch": "main",
      "path": "...",
      "isMain": true,
      "locked": false,
      "createdAt": "2026-12-10T12:00:00Z"
    }
  ]
}
```

### `POST /api/projects/:id/worktrees`
Creates an isolated Git worktree, copies safe files listed in `.worktreeinclude`, symlinks/junctions `sharedCachePaths` where configured, and runs `WorktreeCreate` / `Setup` hooks (with global/project/local `env` injected).
Request:
```json
{
  "name": "feature-auth",
  "baseBranch": "main",
  "runSetup": true
}
```
Response `201`:
```json
{
  "worktree": {
    "id": "wt_123",
    "name": "feature-auth",
    "branch": "worktree/feature-auth",
    "path": "...",
    "isMain": false,
    "locked": false,
    "createdAt": "2026-12-10T12:10:00Z"
  },
  "copiedIncludes": [".env.example"],
  "hookResults": [
    { "event": "WorktreeCreate", "exitCode": 0, "output": "..." },
    { "event": "Setup", "exitCode": 0, "output": "..." }
  ]
}
```
Exit code `2` or an expired hook timeout blocks creation with `409 hook_blocked`. A timeout reports exit code `124` and `blocked: true`. Inspect partial changes before retrying. A blocked setup keeps its worktree when local files would be lost.

### `DELETE /api/projects/:id/worktrees/:wt_id`
Runs the `WorktreeRemove` hook and asks Git to remove a clean, unlocked safe copy managed by this project. The branch and its commits remain available. Local edits, new files, and ignored files block removal, except for small unchanged copies explicitly listed in `.worktreeinclude` that still exist in the original folder.
Response `200`: `{ "ok": true, "id": "wt_123" }`

### `GET /api/projects/:id/files?worktree=...&path=...`
Response `200`:
```json
{
  "worktree": "main",
  "path": "",
  "entries": [
    { "name": "src", "path": "src", "kind": "dir", "size": 0 },
    { "name": "README.md", "path": "README.md", "kind": "file", "size": 1204 }
  ]
}
```

### `GET /api/projects/:id/file-content?worktree=...&path=...`
Response `200`:
```json
{
  "path": "README.md",
  "content": "# My App\n...",
  "binary": false,
  "size": 1204,
  "redacted": false
}
```
Rejects `..` path traversal and secret files (`.env`, `.env.local`, `.pem`, `.key`) with `403`.

### `GET /api/projects/:id/diff?worktree=...`
Reads staged and unstaged tracked changes with external diff and text conversion disabled. Secrets are masked. File status `protected` hides private filenames and text, while `binary` indicates no text section is available. `untrackedCount` counts additional new files that Git does not ignore, without listing their paths. A failed read returns an error.
Response `200`:
```json
{
  "worktree": "main",
  "base": "HEAD",
  "untrackedCount": 1,
  "files": [
    {
      "path": "src/app.ts",
      "status": "modified",
      "added": 4,
      "removed": 1,
      "hunks": [
        {
          "id": "hunk_0",
          "header": "@@ -10,4 +10,7 @@",
          "patch": "@@ -10,4 +10,7 @@\n...",
          "staged": false
        }
      ]
    }
  ]
}
```

### `POST /api/projects/:id/diff/stage-hunk`
Stages a matching unstaged section. All three section actions require a current patch for the selected path and an idle checkout. Refresh the diff after each action.
Request: `{ "worktree": "...", "path": "src/app.ts", "patch": "@@ ..." }`
Response `200`: `{ "ok": true }`

### `POST /api/projects/:id/diff/unstage-hunk`
Removes a staged section from the index and keeps the edits in the working file.
Request: `{ "worktree": "...", "path": "src/app.ts", "patch": "@@ ..." }`
Response `200`: `{ "ok": true }`

### `POST /api/projects/:id/diff/revert-hunk`
Discards the selected unstaged section from the working file. Save a checkpoint first to make the edit recoverable.
Request: `{ "worktree": "...", "path": "src/app.ts", "patch": "@@ ..." }`
Response `200`: `{ "ok": true }`

### `GET /api/projects/:id/checkpoints?worktree=...`
Lists up to 50 recent saves for the selected project, folder and branch. Older saves without checkout metadata remain available in their original project with `legacy: true`. Show a warning that their original folder is unknown before confirming.
Response `200`:
```json
{
  "checkpoints": [
    {
      "id": "ckpt_1",
      "ref": "refs/vectocode/checkpoints/thr_1/1",
      "sha": "a1b2c3d4",
      "message": "Checkpoint before refactor",
      "legacy": false,
      "createdAt": "2026-12-10T12:15:00Z"
    }
  ]
}
```

### `POST /api/projects/:id/checkpoints`
Saves files and staged content without changing the selected branch or staging area. An optional thread must belong to the project.
Request: `{ "worktree": "...", "threadId": "thr_1", "message": "Save checkpoint" }`
Response `201`: `{ "checkpoint": { ... } }`

### `POST /api/projects/:id/rewind`
Request: `{ "worktree": "...", "checkpointId": "ckpt_1", "confirmed": true }`
Response `200`: `{ "ok": true, "checkpointId": "ckpt_1", "restoredRef": "refs/vectocode/checkpoints/thr_1/1", "recoveryCheckpoint": { ... } }`

Missing confirmation returns `409 confirmation_required`. A missing checkpoint or a different project or checkout returns `404 checkpoint_not_found`. The engine verifies the saved Git reference and records a **Before rewind** checkpoint before restoring files. Select that checkpoint to recover the previous working and staged versions. Unrelated newer untracked files stay in place. An ignored file or directory blocking a restore stops the operation. The branch and conversation history stay unchanged. Restoring an older save or a save from a different commit leaves changes unstaged.

A restore can stop after some files have changed. In that case the error identifies the recovery checkpoint. Inspect the files and staging area, resolve the lock or storage issue, then select **Before rewind** to recover the saved work.

`/rewind` lists the same checkpoints. `/rewind <id>` returns `rewind_confirmation_required` without changing files. `/rewind <id> --confirm` performs the restore.

### GitHub actions for a project

Use `GET /api/projects/:id/github?worktree=...` for the selected branch and repository. Pass the same `worktree` and `ownerRepo` when submitting an action. A branch or repository that changed since the selection requires a refresh.

| POST route under `/api/projects/:id/github` | Action |
| --- | --- |
| `/push` | Push the selected `branch` to GitHub. Local edits stay on the device. A rejected push stops for review without retrying as a forced update. |
| `/latest` | Fetch the selected `branch`. Only a clean checkout that can move forward safely updates its files. |
| `/pr` | Supply `head`, `base`, `title`, `body`, and optional `draft` to request a review of already published commits. The engine checks the local tracking reference and the current GitHub branch tip before posting. |
| `/create-repo` | Supply `name`, `worktree` and `branch` to create a private repository and send the selected commit history. An existing origin is preserved. |

When `reviewsAvailable` is false, the open review count is unknown. If GitHub does not confirm a push or review request, inspect the remote branch or open reviews before retrying. A private repository awaiting installation access returns `state: "needs_allow"`. Grant access and retry with the same name. VectoCode checks the repository ID, account, visibility, branch and local commit before sending history.

### `POST /api/projects/:id/setup-scripts/run`
Request: `{ "worktree": "..." }`
Runs configured `Setup` hooks with merged `env` variables.
Response `200`: `{ "ok": true, "results": [ { "command": "...", "exitCode": 0, "output": "..." } ] }`

---

## 3. Threads, Messages, Steering & Auto-Compacting

### `GET /api/threads?project_id=...&archived=...`
Response `200`:
```json
{
  "threads": [
    {
      "id": "thr_1",
      "projectId": "proj_abc123",
      "worktree": "main",
      "title": "New Chat",
      "gear": "Quick",
      "model": "claude-sonnet-4-6",
      "effort": "medium",
      "shieldMode": "Balanced",
      "pinned": false,
      "archived": false,
      "status": "idle",
      "tokenCount": 1200,
      "tokenBudget": 200000,
      "planChecklist": [],
      "createdAt": "2026-12-10T12:00:00Z",
      "updatedAt": "2026-12-10T12:00:00Z"
    }
  ]
}
```
The stored `gear` accepts `Quick`, `VectoFlow`, `Orchestrator` and `VectoHive`. The workbench groups these under three work modes.

| Desktop choice | Stored ID | Command names |
|---|---|---|
| VectoSpark | `Quick` | `/quick`, `/spark`, `/vectospark` |
| VectoLead · Follow my plan | `VectoFlow` | `/flow`, `/vectoflow`, `/path` |
| VectoLead · Adapt as needed | `Orchestrator` | `/lead`, `/vectolead`, `/director`, `/vectodirector`, `/orchestrator`, `/orch` |
| VectoFleet | `VectoHive` | `/hive`, `/swarm`, `/fleet`, `/vectofleet` |

`/path` asks the composer to hold for approval when execution is allowed. Use `requirePlanApproval:true` for the equivalent API behavior. Plan only is a separate permission. `/fleet` prepares an unsent goal. `/hive` and `/swarm` retain their team brief behavior when given text in an existing conversation. No mode command starts workers.


`status`: `"idle" | "running" | "waiting"`

### `POST /api/threads`
Request:
```json
{
  "projectId": "proj_abc123",
  "worktree": "main",
  "title": "New Chat",
  "gear": "Quick",
  "model": "claude-sonnet-4-6",
  "effort": "medium",
  "shieldMode": "Balanced"
}
```
Response `201`: `{ "thread": { ... } }`

### `PATCH /api/threads/:id`
Request (any subset): `{ "title": "...", "gear": "VectoFlow", "model": "...", "effort": "high", "shieldMode": "Guarded", "pinned": true, "archived": false, "worktree": "..." }`
Response `200`: `{ "thread": { ... } }`

### `DELETE /api/threads/:id`
Response `200`: `{ "ok": true, "id": "thr_1" }`

### `GET /api/threads/:id/messages`
Response `200`:
```json
{
  "messages": [
    {
      "id": "msg_1",
      "threadId": "thr_1",
      "role": "user",
      "kind": "chat",
      "content": "Fix the login button",
      "meta": {},
      "createdAt": "2026-12-10T12:01:00Z"
    }
  ],
  "queuedSteers": [
    {
      "id": "steer_1",
      "content": "Also check mobile width",
      "createdAt": "2026-12-10T12:01:05Z"
    }
  ]
}
```
`role`: `"user" | "assistant" | "system" | "worker"`
`kind`: `"chat" | "plan" | "compaction" | "shell" | "worker_trace" | "review_checkpoint"`

### `POST /api/threads/:id/messages`
Submits a user prompt (or `!cmd` / `/command` if sent through chat). Triggers adapter execution (deterministic when `VECTOCODE_TEST_ADAPTER=1`) and auto-compacts if estimated tokens exceed `autoCompact` threshold.
Request:
```json
{
  "content": "Summarize the repo",
  "mentions": ["@README.md"],
  "simulateTokens": 0
}
```
Only the deterministic test adapter accepts a synthetic `simulateTokens` increment. All normal usage estimates derive from message content.
Response `200`:
```json
{
  "userMessage": { ... },
  "assistantMessage": { ... },
  "autoCompacted": false,
  "compaction": null,
  "compactionError": null,
  "thread": { ... }
}
```

A normal prompt uses the same run, steering queue, checkout guards, provider, verification and context path as `POST /api/threads/:id/runs`. Its synchronous response also includes `runId`. The assistant message is the one saved for that run. A synchronous wait times out after 60 seconds and requests cancellation. `stream: true`, a held plan awaiting approval and a reused handoff return `202` with the run ID. Send commands separately from frames and quoted replies.

#### Scoped replies and selected video frames

* Supply `replyTo: {projectId, threadId, worktree, messageId, selection, expectedContent}` with the exact original Markdown and rendered selection. The body starts with each selected line prefixed by `> `, then a blank line and a nonempty reply. VectoCode checks the current message, conversation and checkout. Only conversation messages and assistant plans qualify. The saved reference omits `expectedContent`.
* Ask `GET /api/threads/:id/media-capability?provider=…&model=…&gear=Quick` before offering to share frames. Require `supported` and display the returned destination. Only a confirmed single-model Spark request may carry `mediaApproval: {confirmed:true, projectId, threadId, worktree, provider, model, destination}` and `mediaFrames: [{timestampSec, dataUrl}]`. Include the same explicit `provider`, `model` and `gear: "Quick"` in the run.
* Select one to four distinct timestamps in seconds. Each frame must be a freshly encoded baseline JPEG data URL with no embedded private metadata. Limits are 320 KiB per image, 1,920 pixels per side and timestamps from zero through 31,536,000 seconds. The original recording and source path stay out of the run. The application saves timing and destination metadata. The provider receives the selected image contents and may retain them under its own terms.
* Codex uses ephemeral image arguments and private temporary files. Claude uses a structured image message on standard input. A supported local endpoint receives image parts only when its capability probe establishes visual support. A changed destination, unsupported model or failed validation stops the request. There is no automatic text-only retry or transfer to another provider.

### `POST /api/threads/:id/steer`
Queues a trimmed correction for an active, unarchived chat and project. The queue stores the working copy and any matching active checkout key. An empty correction fails. A queued correction may wait for the next turn.
Request: `{ "content": "Keep existing API signature" }`
Response `202`:
```json
{
  "queued": {
    "id": "steer_1",
    "threadId": "thr_1",
    "content": "Keep existing API signature",
    "status": "queued",
    "createdAt": "2026-12-10T12:02:00Z"
  }
}
```

### `GET /api/runs/:id/verification` and `POST /api/runs/:id/verification`

Read the `reports` array for the specific run. Each report identifies the candidate or worker, checkout, revision, freshness, Git check, five check categories and Independent review state. A Git diff inspection alone cannot prove that lint, build, tests, UI checks or a UX assessment passed. A missing recipe, an unverified checkout and an unchanged candidate are distinct outcomes. A canceled or failed process can still leave edits. Any captured report for such a process is informational.

Submit `{threadId, projectId, worker?, revision, confirmed:true, action, …}` only for a completed run and the displayed revision. Action `run` identifies the script by `kind`. Action `ux` records a human assessment with `passed` and `note`. Action `review` identifies a separate provider and model in `reviewer`. Action `waive` applies only to an optional pending review. A changed revision requires a fresh check. Script execution and additional model inference require separate consent.

### `POST /api/threads/:id/compact`
Saves a bounded, masked excerpt of the original request, recent turns, focus and selected project metadata. The full messages remain in SQLite. Saving rotates the native CLI session. A fresh matching provider, model and checkout can use the latest checkpoint and subsequent turns. Existing native resumes and explicit handoffs avoid duplicate injection. A busy, missing or already checkpointed target returns a conflict. A focus guides what to retain and may be shortened.

Direct, streaming and team coordinator results check the threshold after saving the answer. A failure preserves the result and reports `compactionError` and `compaction.failed` for retry. Worker traffic and billing totals stay separate from the retained conversation estimate.
Request: `{ "focus": "Preserve migration plan", "reason": "manual" }`
Response `200`:
```json
{
  "compaction": {
    "id": "cmp_1",
    "threadId": "thr_1",
    "beforeTokens": 165000,
    "afterTokens": 850,
    "preservedPlan": ["Step 1"],
    "preservedRules": ["Never drop columns"],
    "preservedFiles": ["src/db.rs"],
    "pendingApprovals": 1,
    "dividerMessage": {
      "id": "msg_cmp_1",
      "role": "system",
      "kind": "compaction",
      "content": "Context checkpoint · estimated usage 165000 → 850 tokens",
      "createdAt": "2026-12-10T12:03:00Z"
    }
  },
  "thread": { ... }
}
```

### `GET /api/threads/:id/context`
Usage is a local estimate of retained chat text, using roughly four UTF-8 bytes per token. File and tool counts are unknown. Rules and memory estimates describe material available to the chat. The default checkpoint threshold is 80% of the active model budget. An explicit token threshold takes precedence and is capped at 98% of the budget. A matching Codex model cache supplies `codex_cache` and a provider window. An explicit Claude `[1m]` option supplies `model_option`. Other budgets are local planning defaults with `providerContextWindow` set to null.

A successful request returns HTTP 200.
```json
{
  "threadId": "thr_1",
  "model": "local:example",
  "provider": "local",
  "tokenCount": 850,
  "tokenBudget": 200000,
  "usageSource": "estimated",
  "budgetSource": "app_default",
  "providerContextWindow": null,
  "running": false,
  "lastCompaction": { "id": "cmp_1", "reason": "manual", "beforeTokens": 165000, "afterTokens": 850, "createdAt": "2026-12-10T12:03:00Z" },
  "compactionError": null,
  "autoCompact": {
    "enabled": true,
    "windowPercent": 80,
    "windowTokens": null,
    "effectiveCeilingTokens": 160000,
    "source": "default"
  },
  "breakdown": {
    "rulesTokens": 1200,
    "memoryTokens": 800,
    "filesTokens": null,
    "toolsTokens": null,
    "chatTokens": 850
  },
  "loadedRules": ["AGENTS.md"],
  "envVars": [
    { "key": "NODE_ENV", "value": "***", "layer": "project" }
  ],
  "shieldMode": "Balanced",
  "activeWorktree": "main"
}
```

---

## 4. VectoFleet, legacy team routes and work triage

### `GET /api/hive/posts?project_id=...&since=...`
Response `200`:
```json
{
  "posts": [
    {
      "seq": 1,
      "projectId": "proj_abc123",
      "author": "coordinator",
      "body": "@builder-1 Implement settings parser",
      "createdAt": "2026-12-10T12:05:00Z"
    }
  ]
}
```

### `POST /api/hive/posts`
Request: `{ "projectId": "proj_abc123", "author": "coordinator", "body": "..." }`
Response `201`: `{ "post": { ... } }`

### `GET /api/hive/leases?project_id=...`
Response `200`:
```json
{
  "leases": [
    {
      "id": "lease_1",
      "runId": null,
      "projectId": "proj_abc123",
      "owner": "builder-1",
      "pathPrefix": "crates/vectocode-core",
      "worktree": "wt_123",
      "createdAt": "2026-12-10T12:05:00Z"
    }
  ]
}
```

### `POST /api/hive/leases`
Enforces disjoint folder leases (`409` if overlapping active lease owned by another worker).
Request: `{ "projectId": "proj_abc123", "owner": "builder-1", "pathPrefix": "crates/vectocode-core", "worktree": "wt_123" }`
Response `201`: `{ "lease": { ... } }`

### `DELETE /api/hive/leases/:id`
Only manual reservations can be released here. A team-owned reservation (`runId` set) returns `409` until its workers finish and release it. An absent or previously released reservation returns `404 lease_not_found`.
Response `200`: `{ "ok": true, "id": "lease_1" }`

### `GET /api/work/triage?project_id=...`
Returns items grouped or tagged across `"Needs OK"`, `"Active"`, and `"Ready to Ship"`.
Response `200`:
```json
{
  "items": [
    {
      "id": "tri_1",
      "projectId": "proj_abc123",
      "threadId": "thr_1",
      "title": "Approve worktree changes",
      "summary": "2 files modified in feature-auth",
      "bucket": "Needs OK",
      "provider": "claude",
      "worktree": "feature-auth",
      "status": "pending",
      "note": "",
      "createdAt": "2026-12-10T12:06:00Z"
    }
  ]
}
```
`bucket`: `"Needs OK" | "Active" | "Ready to Ship"`

### `POST /api/work/triage/:id/action`
For a file-backed approval, send the opaque `reviewToken` from the displayed item. A fresh token represents that working copy and branch, tracked and staged edits and bounded nonignored untracked content. A changed or missing token returns `409`. An unavailable snapshot blocks approval. Resolve hidden, unsupported or oversize inputs and inspect the comparison again. This check identifies the files observed immediately before recording approval. It does not lock files against subsequent writes.

The desktop can answer a pending Needs OK or Ready to Ship request in its original active project and thread. A second decision or a stale target returns `409`. Reload Work before deciding again.
Request: `{ "action": "approve", "note": "", "reviewToken": "<from the displayed item>" }` (`action`: `"approve" | "request_changes" | "reject"`; `note` required for `"request_changes"`).
Response `200`: `{ "item": { ... } }`

---

## 5. Slash Commands & Mentions

### `GET /api/commands?project_id=...`
Returns 15 primary built-in commands (with plain-English descriptions) plus custom commands discovered in `.vectocode/commands/*.md` and `~/.vectocode/commands/*.md`.
Response `200`:
```json
{
  "commands": [
    {
      "name": "/spark",
      "aliases": [],
      "category": "Start work",
      "args": "task",
      "description": "Send a task to one model.",
      "source": "builtin"
    },
    {
      "name": "/deploy-check",
      "aliases": [],
      "category": "Custom Commands",
      "args": "",
      "description": "Custom command loaded from .vectocode/commands/deploy-check.md",
      "source": "project_custom",
      "filePath": ".vectocode/commands/deploy-check.md"
    }
  ]
}
```

### `POST /api/commands/execute`

[Menu and examples](WORK-MODES.md#the-command-menu). Older actions and their aliases remain reserved in `compatibilityActions`. A mode command selects the route. With a task, the desktop rechecks ownership and submits it through the normal run endpoint or Fleet preview. `/pulse` reads current activity. `/checks` returns the latest matching run. Local review and security commands direct the desktop to its existing project check flow.

`/goal [1h–24h] outcome` prepares a single-use `goalId` for ten minutes. The result includes objective, hours, model, provider, gear, shield and eligible checks. Approval binds the chat, project, copy, effort, provider, model and current check definitions. Send `goalId` with the matching new run or Fleet preview. A timed request needs project tests and editing and planning support. `/goal` alone returns status. Pause targets the recorded run. Edit restores the objective. Resume prepares another decision. Clear retains the chat.

A chat run may include `director` with `projectId`, `threadId`, `worktree`, `shieldMode`, `lead`, `helpers`, optional positive `maxAssignments` and `confirmed: true`. The lead and each helper use `{provider, model}`. The route is `Orchestrator`. A stale, duplicate or unauthorized target is refused. Only the lead can write. Omission of helper approval leaves the lead working alone.
A specified thread must match its project and working copy. Stale targets fail before any mutation. Alias names are reserved. `/orch` selects `/orchestrator`. Text after a mode switch is returned in `data.draft`. `/boost` changes only this chat or the next selection. `/browser` stages a validated address. `/voice` opens settings and `/loop` opens a form.

For `!` requests include the currently displayed `composerShield`. Plan mode and explicit denials block execution. A response with `kind` equal to `shell_confirmation_required` means no command ran. After the user approves the displayed command and working copy, resubmit the same request with `shellConfirmed` set to true. The engine checks the policy again. These checks govern the direct command and do not provide operating-system isolation.

Executes any built-in slash command, alias, custom `.vectocode/commands/*.md` command, `! <cmd>` direct worktree shell command, or `?` shortcut list.
Request:
```json
{
  "input": "/status",
  "projectId": "proj_abc123",
  "threadId": "thr_1",
  "worktree": "main"
}
```
Response `200`:
```json
{
  "ok": true,
  "command": "/status",
  "kind": "command_result",
  "message": "Branch main | Quick | Balanced | 0/2 heavy builds",
  "uiAction": null,
  "data": { ... }
}
```
`uiAction` (optional hint for frontend navigation): e.g. `{ "type": "open_tab", "tab": "Changes" }` or `{ "type": "open_view", "view": "settings", "section": "hooks" }` or `{ "type": "open_shortcuts" }`.

### `GET /api/mentions?project_id=...&worktree=...&q=...`
Returns workspace files (filtered by `respectGitignore`), threads, workers, rules, and MCPs matching `q`.
Response `200`:
```json
{
  "mentions": [
    { "kind": "file", "label": "src/main.rs", "value": "@src/main.rs" },
    { "kind": "thread", "label": "New Chat", "value": "@thread:thr_1" },
    { "kind": "rule", "label": "AGENTS.md", "value": "@rule:AGENTS.md" }
  ]
}
```

---

## 6. Settings (5-Tier Precedence)

Precedence order (highest to lowest): `managed > cli > local > project > global > default`.
`permissions.allow`, `permissions.ask`, `permissions.deny`, `sandbox.allowWrite`, `sandbox.allowedDomains`, `browser.allowlist`, `worktreeInclude`, `sharedCachePaths`, and `hooks.*` concatenate and deduplicate across layers. `env` merges keys with higher scopes overriding lower keys. `cleanupPeriodDays = 0` is rejected with `400`.

### `GET /api/settings?project_id=...`
Response `200`:
```json
{
  "projectId": "proj_abc123",
  "effective": {
    "model": "claude-sonnet-4-6",
    "effort": "medium",
    "shieldMode": "Balanced",
    "permissions": {
      "allow": [],
      "ask": [],
      "deny": ["Read(**/.env)", "Read(**/.env.*)", "Bash(rm -rf /*)"]
    },
    "sandbox": { "enabled": true, "allowWrite": [], "allowedDomains": [] },
    "nonWorkspaceFileAccess": "ask",
    "internetAccess": "ask",
    "browser": { "allowlist": ["localhost", "127.0.0.1"], "downloadsPath": "", "linkHandling": "internal", "saveHistory": true },
    "env": {},
    "worktreeInclude": [".env.example", ".nvmrc", ".node-version", ".tool-versions"],
    "sharedCachePaths": [],
    "hooks": {
      "WorktreeCreate": [], "WorktreeRemove": [], "Setup": [], "SessionStart": [],
      "PreToolUse": [], "PostToolUse": [], "PreInvocation": [], "PostInvocation": [],
      "Stop": [], "CwdChanged": [], "disableAllHooks": false
    },
    "autoCompact": { "enabled": true, "windowPercent": 80, "windowTokens": null },
    "gitAttribution": { "enabled": true, "commitTrailer": "Generated-by: VectoCode", "prFooter": "Prepared locally with VectoCode" },
    "respectGitignore": true,
    "autoMemoryEnabled": true,
    "includeGitInstructions": true,
    "cleanupPeriodDays": 30,
    "workspaceDensity": "engineering",
    "keepAwake": false,
    "runInBackground": false,
    "notifications": true,
    "statusLine": "{branch} | {gear} | {shield} | {contextPct}%",
    "cronTz": "UTC",
    "ramHeavyBuildCap": 2,
    "cliInheritance": { "claude": false, "agy": false, "codex": false, "strictMcpConfig": true }
  },
  "layers": {
    "global": { ... },
    "project": { ... },
    "local": { ... }
  },
  "provenance": {
    "model": "default",
    "cleanupPeriodDays": "global"
  }
}
```

### `PUT /api/settings/:scope`
`:scope` is `"global" | "project" | "local"`.
Request:
```json
{
  "projectId": "proj_abc123",
  "values": {
    "cleanupPeriodDays": 45,
    "env": { "CUSTOM_FLAG": "1" },
    "permissions.allow": ["Bash(cargo test *)"]
  }
}
```
(`values` supports both nested JSON objects and dotted keys matching `PARITY-SCHEMA.json`.)
Response `200`: Returns same payload shape as `GET /api/settings?project_id=...`.
Validation error (e.g. `cleanupPeriodDays: 0`) returns `400` `{ "error": "cleanupPeriodDays cannot be 0; minimum is 1 day.", "code": "invalid_setting" }`.

### `GET /api/settings/schema`
Response `200`: Returns the parsed `docs/PARITY-SCHEMA.json` settings specification (exact same `key`, `scopes`, `type`, `default`, `uiSection`, `testId` entries).

---

## 7. Keychain Vault & Secret Masking

### `GET /api/vault/secrets?project_id=...`
NEVER returns plaintext secret values.
Response `200`:
```json
{
  "secrets": [
    {
      "name": "OPENAI_API_KEY",
      "scope": "global",
      "projectId": null,
      "set": true,
      "updatedAt": "2026-12-10T12:00:00Z"
    }
  ]
}
```

### `POST /api/vault/secrets`
Seals secret value in OS Keychain (or isolated encrypted store when `VECTOCODE_DATA_DIR` is overridden) and registers it with `SecretMasker`.
Request: `{ "name": "TEST_SECRET", "value": "super-secret-value-123", "scope": "global", "projectId": null }`
Response `201`: `{ "secret": { "name": "TEST_SECRET", "scope": "global", "projectId": null, "set": true, "updatedAt": "..." } }`

### `DELETE /api/vault/secrets/:name?project_id=...`
Response `200`: `{ "ok": true, "name": "TEST_SECRET" }`

### `POST /api/vault/mask-preview`
Applies `SecretMasker` to an arbitrary string (used to verify scrubbing without exposing secrets).
Request: `{ "text": "Bearer super-secret-value-123" }`
Response `200`: `{ "masked": "Bearer ***" }`

---

## 8. Quota & Providers

### `GET /api/quota`
Returns subscription windows and a separate VectoCode inference summary across projects on this computer. `inference.lastDay` covers provider steps started in the previous 24 hours and any still active. `inference.all` covers retained run records. The timestamp `asOf` dates this summary. Subscription windows have independent refresh schedules.

Each row counts distinct runs for one provider. A run with a separate planner or several workers can appear under multiple providers. `active` counts provider steps still in progress. `unavailable` counts finished or interrupted steps with no token counts. `inputTokens` and `outputTokens` sum adapter reports. `estimatedTokens` covers other completed steps and identifiable older single-provider estimates. Historical mixed-provider runs without a reliable split are excluded. Counts exclude voice, external sessions and calls outside the run engine. A null count means no observation. The entire inference field is null if the local summary cannot be read.

API spend remains unknown until authoritative billing data is available. Neither token estimates nor subscription percentages establish a monetary charge.
Response `200`:
```json
{
  "plans": [
    {
      "provider": "claude",
      "label": "Claude",
      "status": "ok",
      "fiveHourUsedPct": 12.0,
      "fiveHourRemainingPct": 88.0,
      "fiveHourResetAt": "2026-12-10T17:00:00Z",
      "weeklyUsedPct": 24.0,
      "weeklyRemainingPct": 76.0,
      "weeklyResetAt": "2026-12-14T00:00:00Z",
      "pacing": "on_track",
      "detail": ""
    },
    {
      "provider": "antigravity",
      "label": "Antigravity",
      "status": "ok",
      "fiveHourUsedPct": 18.0,
      "fiveHourRemainingPct": 82.0,
      "fiveHourResetAt": null,
      "weeklyUsedPct": 30.0,
      "weeklyRemainingPct": 70.0,
      "weeklyResetAt": null,
      "pacing": "on_track",
      "detail": ""
    },
    {
      "provider": "codex",
      "label": "Codex",
      "status": "unavailable",
      "fiveHourUsedPct": null,
      "fiveHourRemainingPct": null,
      "fiveHourResetAt": null,
      "weeklyUsedPct": null,
      "weeklyRemainingPct": null,
      "weeklyResetAt": null,
      "pacing": "unknown",
      "detail": "Not signed in"
    }
  ],
  "byok": {
    "todayUsd": null,
    "totalUsd": null
  },
  "inference": {
    "asOf": "2026-12-10T14:26:00Z",
    "lastDay": [
      { "provider": "codex", "runs": 1, "active": 0, "inputTokens": 164, "outputTokens": 89, "estimatedTokens": null, "unavailable": 0 }
    ],
    "all": [
      { "provider": "codex", "runs": 1, "active": 0, "inputTokens": 164, "outputTokens": 89, "estimatedTokens": null, "unavailable": 0 }
    ]
  }
}
```

### `GET /api/providers`
Response `200`:
```json
{
  "providers": [
    {
      "id": "claude",
      "name": "Claude CLI",
      "kind": "cli_subscription",
      "installed": true,
      "authenticated": true,
      "models": ["claude-sonnet-4-6", "claude-opus-4-6"]
    },
    {
      "id": "agy",
      "name": "Antigravity CLI",
      "kind": "cli_subscription",
      "installed": true,
      "authenticated": true,
      "models": ["gemini-2.5-pro", "gemini-2.5-flash"]
    },
    {
      "id": "codex",
      "name": "Codex CLI",
      "kind": "cli_subscription",
      "installed": false,
      "authenticated": false,
      "models": ["gpt-5-codex"]
    }
  ],
  "localEndpoints": []
}
```

### `POST /api/providers/detect-local`
Probes localhost OpenAI-compatible servers (Ollama `:11434`, LM Studio `:1234`, llama.cpp `:8080`, vLLM `:8000`) with SSRF protection + `sysinfo` RAM fit verdicts.
Response `200`:
```json
{
  "endpoints": [
    {
      "name": "Ollama",
      "url": "http://127.0.0.1:11434",
      "reachable": false,
      "models": [],
      "ramRecommendation": "Up to 4B quantized models recommended on 16 GB RAM"
    }
  ]
}
```

---

## 9. Extensions, Hooks, Schedules & Artifacts

### `GET /api/extensions/access?project_id=...&provider=...&model=...&thread_id=...`

Returns `{provider, model, entries, warnings}` based on local settings and saved approvals. The optional thread ID takes precedence over the preview provider and model. A conflicting project ID fails. A Plan thread cannot use external servers.

Each entry includes an opaque `id`, a `fingerprint`, a display name, source, owner, kind, transport, compatible providers, global and project rules, effective scope, source preference, state and reason. The report omits commands, arguments, endpoints, environment and headers. `allowed` means assigned for an eligible run. `configured` indicates a provider-managed plugin. `blocked` and `unavailable` explain an access or transport restriction. Reading this report never connects to a provider or launches a tool.

### `PUT /api/extensions/access`

Example request

```json
{"id":"global:Blender","fingerprint":"<current fingerprint>","projectId":"sample","scope":"project","mode":"selected","models":["codex:example","agy:example"]}
```

`scope` is `global` or `project`. A project definition supports only its own project. `selected` requires at least one provider-qualified model. `all` includes future supported models. `off` denies access and `inherit` removes the override. Omit the model list for those three modes. Device-local project rules take precedence over all-projects rules. Edited definitions require fresh approval. A project settings file by itself cannot enable CLI reuse.

### `POST /api/extensions/access/custom`

Accepts `{name, scope, projectId?, config}` for a new VectoCode server. Supported plain transports include `{"command":"uvx","args":["blender-mcp"]}` and `{"type":"http","url":"https://example.invalid/mcp"}`. Keep credentials out of all fields. Returns `{ok:true,id}`. New servers start with no model grants.

### `DELETE /api/extensions/access/custom?id=...&fingerprint=...&project_id=...`

Removes the current VectoCode custom definition and its device-local approvals. An outdated fingerprint fails. CLI-owned configurations and the built-in bridge have separate lifecycle controls. Successful edits affect subsequent launches. Stop any running work separately.

### `GET /api/extensions/plugins?project_id=...`

Returns `{ "plugins": [...] }`. Each row includes `scope`, `manifest`, `revision`, `enabled` and `excluded`. Omit the project to list workspace entries in No project. An active project also sees its own local plugins and its exclusions from workspace plugins. Effective availability requires `enabled` and no exclusion. The slash catalog includes the effective entries, subject to the precedence of built-ins, aliases and custom Markdown commands.

### `POST /api/extensions/plugins`

Use `{ "projectId": "default", "scope": "workspace", "action": "save", "id": "release", "manifest": { ... } }` to create a workspace plugin. See [the plugin format and scope table](PLUGINS.md). The explicit scope is `workspace` or `project`. A project-only operation needs the actual active project’s ID. Every existing-record change requires the revision shown in the list as `expectedRevision`.

* `save` stores a new or replacement manifest disabled. The ID must match the definition and cannot conflict across scopes.
* `enable`, `disable` and `remove` act on the identified scope. Omit `manifest` for these operations.
* `exclude` and `inherit` require `scope: "workspace"` plus the selected project ID. They only change that project’s participation. An exclusion survives updates and global toggles.
* A valid change returns `200` with `{ "ok": true }` and broadcasts `plugins.updated`. Invalid definitions return `400`. A collision, stale revision or inactive target returns `409`. Refresh the list before retrying.

Via `POST /api/commands/execute`, an effective plugin entry returns `kind: "plugin_draft"` with `data.draft`, `pluginId`, `entry`, `scope` and `revision`. The server performs no shell execution, model invocation or connector authorization. Sending remains a separate chat action.

### `GET /api/extensions/mcp?project_id=...`
Response `200`: `{ "global": { "mcpServers": {} }, "project": { "mcpServers": {} }, "inherited": { "claude": [], "agy": [], "codex": [] } }`

### `PUT /api/extensions/mcp`
Request: `{ "scope": "global|project", "projectId": "...", "mcpServers": { ... } }`
Response `200`: `{ "ok": true }`

### Which tools reach a model

Direct replies, streamed work and team workers resolve the effective project and model permissions before each provider launch. A worker checks again after waiting for capacity. Plan and the direct local model adapter receive no managed MCP servers. A permission change applies to the next invocation. Stop a running job separately to interrupt its current access.

| Provider | Launch behavior |
| --- | --- |
| Claude Code | Uses strict MCP selection and a private per-call configuration file for approved servers. Disabling inheritance also disables Claude.ai server discovery. |
| Codex | Supplies per-call configuration overrides. Native entries remain in the signed-in CLI. When no native server is approved the launch replaces the server table. Custom overrides include only the approved plain command and arguments or HTTP URL. |
| Antigravity | Starts with a separate profile per call, including separate Windows and Unix home variables. Approved servers are written in the Gemini and Antigravity configuration locations. The next invocation uses the conversation context saved by VectoCode. |
| Local OpenAI-compatible endpoint | Sends chat content only. The direct adapter has no MCP client. |

A tool assignment permits the CLI to attempt a connection. Success depends on the installed CLI, authentication and the server itself. The launch tests use synthetic local processes. They do not establish a live provider connection or start Blender.

Each call uses a fresh private launch folder when required. Normal completion, failure and cancellation remove the folder. After an abrupt shutdown, a later launch checks the ownership record and lock before removing unchanged MCP configuration files. Unrecognized files and edited copies stay in place.


### `GET /api/extensions/skills?project_id=...`
Response `200`:
```json
{
  "skills": [
    { "name": "example-skill", "description": "...", "path": "...", "scope": "project" }
  ]
}
```

### `GET /api/extensions/rules?project_id=...`
Response `200`:
```json
{
  "rules": [
    { "source": "AGENTS.md", "scope": "project", "content": "..." }
  ]
}
```

### `PUT /api/extensions/rules`
Request: `{ "projectId": "proj_abc123", "source": "AGENTS.md", "content": "..." }`
Response `200`: `{ "ok": true }`

### `GET /api/extensions/memory?project_id=...`
Response `200`: `{ "projectId": "proj_abc123", "content": "..." }`

### `PUT /api/extensions/memory`
Request: `{ "projectId": "proj_abc123", "content": "..." }`
Response `200`: `{ "ok": true }`

### `GET /api/hooks?project_id=...`
Response `200`: `{ "disableAllHooks": false, "hooks": { "WorktreeCreate": [], ... } }`

### `PUT /api/hooks`
Request: `{ "scope": "project|local|global", "projectId": "...", "disableAllHooks": false, "hooks": { ... } }`
Response `200`: `{ "ok": true }`

### `POST /api/hooks/test`
Request: `{ "projectId": "proj_abc123", "worktree": "main", "event": "PreToolUse", "command": "echo ok" }`
Response `200`: `{ "exitCode": 0, "blocked": false, "stdout": "ok\n", "stderr": "" }`

### `GET /api/schedules?project_id=...`
The response also includes `activity` keyed by schedule ID. Each entry contains the last ten runs and a nullable timer with its model, remaining count and next due time. The owner key stays with the starting window.
Response `200`: `{ "schedules": [ { "id": "sch_1", "projectId": "...", "name": "...", "cron": "0 9 * * *", "cronTz": "UTC", "prompt": "...", "enabled": false, "worktree": "main", "maxIterations": 10, "runCount": 0 } ] }`

### `POST /api/schedules`
A saved definition is inert, including legacy rows marked enabled. Supply the chosen `worktree`. A loop uses `kind` equal to `loop` and a positive `intervalSecs`. A calendar schedule uses five cron fields and an IANA time zone.
Request: `{ "projectId": "...", "name": "...", "cron": "0 9 * * *", "cronTz": "UTC", "prompt": "...", "enabled": false, "maxIterations": 10 }`
Response `201`: `{ "schedule": { ... } }`

### `PATCH /api/schedules/:id`
Request: `{ "enabled": true, "cron": "...", "cronTz": "...", "prompt": "..." }`
Response `200`: `{ "schedule": { ... } }`

### `POST /api/schedules/:id/action`
- `run` requires the complete current definition in `expected`, an explicit `model` and `shield`, and `confirmed` set to true. It launches one run and returns its chat and run IDs.
- `start` requires `expected`, `confirmed` and a local model. It starts a window-owned timer in Plan mode with a limit of 1–100 iterations. The reply includes `owner` and `timer`.
- `poll` and `stop` require the returned `owner`. Polling launches a due occurrence only after the previous run finishes successfully. Sleep or silence of 90 seconds expires the timer. Closing the engine discards all timers. Changing a definition or checkout invalidates the old consent.
- Pausing a timer leaves its running task intact. Stop the specific run separately to cancel it. Review and confirm again after a conflict.

### `DELETE /api/schedules/:id`
Response `200`: `{ "ok": true, "id": "sch_1" }`

### `GET /api/artifacts?project_id=...`
Response `200`:
```json
{
  "artifacts": [
    {
      "id": "art_1",
      "projectId": "proj_abc123",
      "threadId": "thr_1",
      "title": "Architecture Spec",
      "kind": "markdown",
      "path": "docs/spec.md",
      "content": "...",
      "createdAt": "2026-12-10T12:10:00Z"
    }
  ]
}
```

### `POST /api/artifacts`
Request: `{ "projectId": "proj_abc123", "threadId": "thr_1", "title": "...", "kind": "markdown|html|diagram|image", "content": "..." }`
Response `201`: `{ "artifact": { ... } }`

---

## 10. WebSockets

### `WS /ws/terminal?project_id=...&worktree=...`
Interactive PTY session (`portable-pty` ConPTY on Windows) rooted in the selected project/worktree with merged `env` + runtime vault secrets, scrubbed dynamically by `SecretMasker`.
- **Client -> Server (JSON text frames):**
  - `{ "type": "input", "data": "echo hello\r\n" }`
  - `{ "type": "resize", "cols": 120, "rows": 30 }`
  - `{ "type": "close" }`
- **Server -> Client (JSON text frames):**
  - `{ "type": "ready", "shell": "powershell" }`
  - `{ "type": "output", "data": "..." }` (always masked by `SecretMasker`)
  - `{ "type": "exit", "code": 0 }` or `{ "type": "exit", "code": null }` if the process status remains unavailable
  - `{ "type": "error", "message": "..." }`

A missing project or worktree produces an error before shell startup. Closing the socket requests shell shutdown. Check separately for detached jobs. Windows sessions use PowerShell while Windows setup hooks run through `cmd /C`. Unix sessions prefer Bash and fall back to `sh`. Unix hooks use `sh -c`.

### `WS /ws/events`
Broadcasts real-time workspace events to UI clients:
- `{ "type": "thread.updated", "threadId": "..." }`
- `{ "type": "triage.updated", "projectId": "..." }`
- `{ "type": "hive.post", "post": { ... } }`
- `{ "type": "compaction.done", "threadId": "...", "compaction": { ... } }`
- `{ "type": "quota.updated" }`
- `{ "type": "review.batch_sent", "projectId": "...", "threadId": "...", "sentCount": 2 }`
- `{ "type": "artifact.updated", "artifactId": "...", "status": "approved" }`

---

## 11. Phase 2 Interactive Review, Pin Comments, Live Preview & Local Media

### Artifact Status Extension (Additive)
`GET /api/artifacts` and `POST /api/artifacts` include `status` (`"pending" | "approved" | "changes_requested" | "rejected"`, default `"pending"`), optional `previewUrl`, and `version` (integer, default `1`).

### Review copies and page requests

Use `POST /api/review/assets` to save a review copy or revision. Documents use `kind: "pages"` and decks use `kind: "slides"`. The local upload accepts `fileName` and `dataUrl` and limits decoded binary input to 24 MiB. The server renders the first page, stores the private source copy and records the document’s full page count. `GET /api/artifacts/{id}/versions` lists revisions.

Request any one-based physical page using `GET /api/artifacts/{id}/versions/{version}/pages/{page}` before reading its PNG at `GET /api/artifacts/{id}/versions/{version}/media/{page}`. The first request populates or refreshes the local rendering cache and returns page metadata and any extracted text. For example, `/api/artifacts/demo/versions/2/pages/38` selects page 38 of revision 2 directly. The matching image path ends in `/media/38`. A missing conversion tool, encrypted input, hidden executable content or unsupported format yields a local error. [Preview requirements and limits](LOCAL-TOOLS.md#document-and-slide-previews)

A new review copy needs `projectId`, `threadId`, `worktree`, `title` and `kind`. Choose exactly one input. Use `content` for text, code, Markdown or static HTML, `sourceMessageId` for an assistant answer from that chat, or `dataUrl` for an imported document, picture, recording or video. Text is limited to 1 MiB. A revision also supplies `artifactId`, `expectedVersion` and `expectedStatus`. A source mismatch fails before any version is replaced. A successful write returns `artifact` with the next version and pending status. The original and earlier saved revisions stay separate.

The version list includes decision history. A page request returns its title, kind, content and any extracted text or media type. The private media response supports byte ranges. The original Office or PDF source is retained locally to render later pages, never returned as a preview. The `reviewCopy` flag in the save result and artifact list distinguishes static review copies from interactive previews. The review board presents static web copies at 1280 × 720 before scaling. Their raw HTML endpoint also disallows scripts.

### `GET /api/review/comments?project_id=...&thread_id=...&artifact_id=...&status=...`
All query parameters are optional filters (`status`: `"draft" | "sent" | "resolved"`).
Response `200`:
```json
{
  "comments": [
    {
      "id": "rc_1",
      "projectId": "proj_abc123",
      "threadId": "thr_1",
      "worktree": "main",
      "targetKind": "artifact_pin",
      "artifactId": "art_1",
      "filePath": null,
      "hunkId": null,
      "lineStart": null,
      "lineEnd": null,
      "quoteText": null,
      "xPct": 42.5,
      "yPct": 28.0,
      "viewport": "desktop",
      "pinNumber": 1,
      "version": 1,
      "body": "Increase contrast on primary button",
      "voiceTranscript": null,
      "status": "draft",
      "createdAt": "2026-12-10T14:35:00Z",
      "updatedAt": "2026-12-10T14:35:00Z"
    }
  ]
}
```
`targetKind`: `"thread_quote" | "file_selection" | "diff_hunk" | "artifact_pin" | "artifact_note"`
`viewport`: `"desktop" | "phone"` (optional for non-pin targets; normalized `xPct` and `yPct` in `0..=100` for `artifact_pin`).

### `POST /api/review/comments`
The optional `worktree` records the working copy. Omitting it uses the conversation’s current copy or `main` for an unattached note. An artifact note must reference the current positive version (defaults to 1) and its owner. Notes on unowned artifacts can use a selected conversation in the same project. `409 review_changed` signals a stale version or mismatched target. New notes require `draft` status. Use `send-batch` for delivery. The engine masks `body` and `quoteText`. It discards a separate `voiceTranscript` so only the reviewed wording can be delivered. For `artifact_pin`, the backend validates `xPct` and `yPct` (`0..=100`) and auto-assigns sequential `pinNumber` (`1, 2, 3...`) per `artifactId` when omitted.
Request:
```json
{
  "projectId": "proj_abc123",
  "threadId": "thr_1",
  "worktree": "main",
  "targetKind": "artifact_pin",
  "artifactId": "art_1",
  "filePath": null,
  "hunkId": null,
  "lineStart": null,
  "lineEnd": null,
  "quoteText": null,
  "xPct": 42.5,
  "yPct": 28.0,
  "viewport": "desktop",
  "version": 1,
  "body": "Increase contrast on primary button",
  "voiceTranscript": null,
  "status": "draft"
}
```
Response `201`: `{ "comment": { ... } }`

For `artifact_note` use an optional `anchor` with one-based `page` or `paragraph`, or `startMs`, `durationMs` and optional `endMs` for timed media. A `region` is an array of four numbers for left, top, width and height as percentages of the displayed item. `replyTo` identifies a parent from the same version. Use a stable `requestId` to retry the same save. A different payload with a reused ID is rejected.

### `PATCH /api/review/comments/:id`
Drafts can change the reviewed `body`, point or viewport. Deliver them through the batch route. Only sent notes may become resolved and only resolved notes may reopen as sent. Editing stale or delivered content returns `409`.
Request: `{ "body": "Updated note", "status": "draft" }`
Response `200`: `{ "comment": { ... } }`

### `DELETE /api/review/comments/:id`
Only an unsent draft without dependent replies can be removed.
Response `200`: `{ "ok": true, "id": "rc_1" }`

### `POST /api/review/comments/send-batch`
Marks selected comments as `"sent"`, formats a clean structured Markdown review message referencing each pin number / quote snippet / file-line or diff-hunk anchor, posts it into `threadId` as a coordinator-ready user review message, and broadcasts WS `review.batch_sent`.
Request:
```json
{
  "threadId": "thr_1",
  "commentIds": ["rc_1", "rc_2"],
  "intro": "Please address these review notes:"
}
```
Response `200`:
```json
{
  "ok": true,
  "sentCount": 2,
  "message": {
    "id": "msg_rev_1",
    "threadId": "thr_1",
    "role": "user",
    "kind": "review_feedback",
    "content": "Please address these review notes:\n- Pin #1 (desktop, 42.5%, 28.0%): Increase contrast on primary button\n...",
    "meta": { "commentIds": ["rc_1", "rc_2"], "worktree": "main" },
    "createdAt": "2026-12-10T14:36:00Z"
  },
  "comments": [ { ... } ]
}
```
The selection must contain unique IDs of existing drafts in one project, conversation and working copy. Unassigned drafts acquire that owner on successful send. The engine saves all notes and one message in one transaction. A missing conversation, empty selection or duplicate ID returns `400`. Missing, stale, previously sent, cross-owner or legacy file/diff notes without a recorded working copy return `409 review_changed`. Refresh before retrying. Reattach legacy file/diff notes to the intended copy.

### `POST /api/artifacts/:id/decision`
Include the positive `expectedVersion` shown by the preview. Omission returns `400`. Send `expectedStatus` too to detect competing decisions on that version. If either supplied value changed, the server returns `409 review_changed`. The artifact’s owning conversation is used when omitted. An unrelated owner is refused. The stored decision, status and any message commit together.
Records a review decision (`approved`, `changes_requested`, `rejected` or `reopen` to restore `pending`) on an artifact, updates `artifacts.status`, inserts a row into `review_decisions`, posts a structured decision message to `threadId` (if provided), and emits WS `artifact.updated`. (`note` is required when `decision` is `"changes_requested"`.)
Request:
```json
{
  "decision": "changes_requested",
  "expectedVersion": 1,
  "expectedStatus": "pending",
  "note": "Fix spacing on mobile header",
  "threadId": "thr_1"
}
```
Response `200`:
```json
{
  "artifact": {
    "id": "art_1",
    "projectId": "proj_abc123",
    "threadId": "thr_1",
    "title": "Landing Preview",
    "kind": "html",
    "path": "",
    "content": "...",
    "status": "changes_requested",
    "version": 1,
    "createdAt": "2026-12-10T14:30:00Z"
  },
  "decision": {
    "id": "dec_1",
    "version": 1,
    "artifactId": "art_1",
    "projectId": "proj_abc123",
    "threadId": "thr_1",
    "decision": "changes_requested",
    "note": "Fix spacing on mobile header",
    "decidedBy": "user",
    "createdAt": "2026-12-10T14:37:00Z"
  }
}
```

### `GET /api/artifacts/:id/raw`
Serves raw artifact content directly for sandboxed `<iframe sandbox="allow-scripts allow-popups allow-popups-to-escape-sandbox">` (never `allow-same-origin`) or image/markdown preview:
- Sets `Content-Type` by artifact kind (`text/html; charset=utf-8` for `html`, `image/svg+xml` or decoded image MIME for `image`, `text/markdown; charset=utf-8` for `markdown`, `text/plain; charset=utf-8` otherwise).
- Applies `SecretMasker` to all text responses (`html`, `markdown`, `diagram`, `svg`).
- Sets `X-Content-Type-Options: nosniff` and `Content-Security-Policy: default-src 'self' 'unsafe-inline' data: blob:; img-src * data: blob:; style-src * 'unsafe-inline'; script-src 'unsafe-inline' 'unsafe-eval'; frame-ancestors 'self'`.

### `POST /api/preview/validate-url`
Validates a candidate live preview URL against `browser.allowlist` (merged effective settings for `projectId`) plus localhost dev-server rules (`127.0.0.1`, `localhost`, `[::1]`). Explicitly blocks `file://`, `javascript:`, `data:`, and non-allowlisted external hosts.
Request:
```json
{
  "projectId": "proj_abc123",
  "url": "http://127.0.0.1:3000"
}
```
Response `200`:
```json
{
  "allowed": true,
  "reason": "Localhost preview URL permitted.",
  "normalizedUrl": "http://127.0.0.1:3000/"
}
```
(When disallowed, still returns `200` with `{ "allowed": false, "reason": "<plain-English reason>", "normalizedUrl": null }` so UI shows the exact reason cleanly.)

### `POST /api/media/inspect`
Zero-upload-cap local media/document inspector reading metadata straight off disk within `projectId`'s active worktree/root. Rejects `..` path traversal and secret files (`.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa`) with `403`.
Request:
```json
{
  "projectId": "proj_abc123",
  "worktree": "main",
  "path": "assets/demo.mp4"
}
```
Response `200`:
```json
{
  "path": "assets/demo.mp4",
  "name": "demo.mp4",
  "sizeBytes": 542180400,
  "mime": "video/mp4",
  "kind": "video",
  "localOnlyCap": false,
  "streamUrl": "/api/media/stream?project_id=proj_abc123&worktree=main&path=assets%2Fdemo.mp4",
  "providerRoutingNote": "Review timed clips locally. Only selected excerpts and supported images can be shared with a model."
}
```
`kind`: `"document" | "audio" | "video" | "image" | "other"`

### `GET /api/media/stream?project_id=...&worktree=...&path=...`
Streams the local project file straight from disk with HTTP `Range` support (`206 Partial Content`, `Accept-Ranges: bytes`, `Content-Range`, `Content-Type`, `X-Content-Type-Options: nosniff`). Rejects `..` path traversal and secret files (`.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa`) with `403`. Text files pass through `SecretMasker`.

### `POST /api/browser/session`
Dual Browser Engine isolated `/browser` session launcher. Validates `url` through the same `browser.allowlist` + localhost rules as `/api/preview/validate-url`, applies `browser.downloadsPath` and `browser.saveHistory`, and launches an isolated browser/Edge window using a dedicated temporary user-data-dir (NEVER the user's personal browser profile). Under `VECTOCODE_TEST_ADAPTER=1`, records and returns the isolated session cleanly in dry-run mode without opening a desktop window.
Request:
```json
{
  "projectId": "proj_abc123",
  "url": "http://127.0.0.1:4177",
  "task": "Verify mobile layout",
  "viewport": "desktop"
}
```
Response `201`:
```json
{
  "session": {
    "id": "brw_1",
    "projectId": "proj_abc123",
    "url": "http://127.0.0.1:4177/",
    "task": "Verify mobile layout",
    "viewport": "desktop",
    "isolatedProfileDir": "<redacted_temp_dir>",
    "downloadsPath": "",
    "saveHistory": true,
    "status": "running",
    "dryRun": false,
    "createdAt": "2026-12-10T14:40:00Z"
  }
}
```
Disallowed URLs return `403` `{ "error": "...", "code": "url_not_allowlisted" }`.

### `GET /api/browser/sessions?project_id=...`
Response `200`:
```json
{
  "sessions": [
    {
      "id": "brw_1",
      "projectId": "proj_abc123",
      "url": "http://127.0.0.1:4177/",
      "task": "Verify mobile layout",
      "viewport": "desktop",
      "status": "running",
      "dryRun": false,
      "createdAt": "2026-12-10T14:40:00Z"
    }
  ]
}
```
(When `browser.saveHistory` is `false`, sessions are kept in memory only and not written to SQLite history.)

### Local EN/ES Language Switch
UI supports switching interface labels between English (`en`) and Spanish (`es`), persisted locally (`localStorage` + optional `language` field in UI preferences).

---

## 12. Phase 3 Live Voice Command Center & Local Media Extraction

All voice transcripts, spoken coordinator replies, summaries, and errors pass through `SecretMasker`. BYOK keys (`GEMINI_API_KEY`, `OPENAI_API_KEY`, `XAI_API_KEY`, etc.) are read exclusively from the OS Keychain vault (`vault.rs`) and NEVER returned over REST or WebSockets. Local Whisper, Kokoro and Piper URLs are SSRF-guarded (`127.0.0.1` / `localhost` / `[::1]` only).

### `GET /api/voice/status`
Response `200`:
```json
{
  "config": {
    "enabled": false,
    "provider": "gemini_live",
    "duplex": true,
    "speaker": "Kore",
    "speed": 1.0,
    "localWhisperUrl": "http://127.0.0.1:8178",
    "localPiperUrl": "http://127.0.0.1:5000",
    "localKokoroUrl": "http://127.0.0.1:8880",
    "localVoiceSource": "built_in",
    "localTtsEngine": "kokoro",
    "localPackSpeaker": "af_heart",
    "localKokoroSpeaker": "af_heart",
    "localPiperSpeaker": "en_US-lessac-medium",
    "localOnlyDictation": true,
    "readRepliesAfterDictation": false,
    "localWhisperReady": true,
    "localKokoroReady": true,
    "localPiperReady": false,
    "keychainConfigured": {
      "gemini_live": false,
      "openai_realtime": false,
      "xai_realtime": false,
      "local_whisper_piper": true
    }
  },
  "state": {
    "active": false,
    "sessionId": null,
    "activeSpeaker": null,
    "sessionState": "idle",
    "activeProjectId": null,
    "lastTranscript": "",
    "lastReply": "",
    "bargeInCount": 0,
    "updatedAt": "2026-12-10T15:00:00Z"
  }
}
```
`provider`: `"gemini_live" | "openai_realtime" | "xai_realtime" | "local_whisper_piper"`
`sessionState`: `"idle" | "listening" | "thinking" | "speaking" | "interrupted"`
`speed`: clamped/validated within `0.75..=1.75`

### `PUT /api/voice/config`
Update a subset of the configuration shown above. Readiness and keychain flags are read-only. The existing `local_whisper_piper` provider ID supports both the installed pair and local servers. `localVoiceSource` accepts `built_in` or `http`. Installed speech uses Whisper and Kokoro. Local servers can set `localTtsEngine` to `kokoro` or `piper`. Set the speaker for each independently with `localPackSpeaker`, `localKokoroSpeaker` and `localPiperSpeaker`. Invalid engines, non-loopback service URLs and unknown providers fail with `400`. Changes persist across restarts. End a live session before switching its engine.

During a call, send `sessionId` and `expectedProvider` with the speaker or speed. A mismatch fails before the engine saves either value. Changes to these fields leave the microphone and connection alone. The saved speaker appears in `config.speaker`. The speaker assigned to this call appears in `state.activeSpeaker`. A connected Gemini, OpenAI or xAI call keeps its speaker through reconnects. The next call uses the saved speaker. Local replies request the saved voice on the next utterance. An HTTP Piper service must support the requested `voice` identifier. The CLI picker offers configured and installed catalog models. Browser fallback offers on-device speech voices where available.

The client applies `speed` once when starting new audio. Audio already queued keeps its rate. Local synthesis uses a neutral rate. Missing packs never authorize cloud playback.
Request:
```json
{
  "provider": "local_whisper_piper",
  "duplex": true,
  "localVoiceSource": "built_in",
  "localTtsEngine": "kokoro",
  "localPackSpeaker": "af_heart",
  "localOnlyDictation": true,
  "readRepliesAfterDictation": true,
  "speed": 1.15
}
```
Response `200`: Same payload shape as `GET /api/voice/status`.

### `GET /api/voice/packs` and `POST /api/voice/packs`

The read path checks local status without running a model or downloading files. It returns `needsSetup` and `whisper`, `kokoro`, `kitten` and `piper` records with `installed`, `ready`, `detail`, `license`, `requires` and `downloadBytes`, plus a `voices` array of `id`, `label` and `language`. Download sizes are upper bounds for the supported platforms.

Send a desktop-local request such as `{"pack":"kokoro","action":"verify"}`. The pack is `whisper`, `kokoro`, `kitten` or `piper`. The action is `install`, `verify` or `remove`. Only `install` downloads the pinned resources. It stages and verifies the runtime and model, runs an offline smoke test, then activates the pack. Verify rechecks the local files and runs the engine. Remove deletes that owned pack for all projects on this computer. Success returns the new status. Invalid actions and setup failures return `400 voice_pack`. Requests from another origin return `403 voice_pack_local_only`.

### `POST /api/voice/prepare`

Warm the selected, installed local reader without user text or audio playback. A successful request returns `{"ready":true}`. No install or provider fallback occurs. See [desktop behavior](DESKTOP-FIELD-GUIDE.md).

### `POST /api/voice/transcribe` and `POST /api/voice/synthesize`

For local dictation, send `{"wavBase64":"…","localOnly":true,"builtIn":true}`. The body limit is 8 MiB including base64. Installed Whisper accepts mono 16-bit PCM WAV between 8 and 48 kHz for up to two minutes, subject to the request limit. Success returns `{"text":"…"}`. A local failure returns an error without trying a remote provider.

For read-back, send `{"text":"Open the project.","engine":"built_in"}`. This route accepts 1–1,200 characters. Use `http` for the configured loopback service. The result includes `engine`, `speaker` and `wavBase64`, a mono 24 kHz WAV. Playback speed is set by the client. See [local tools](LOCAL-TOOLS.md) for packaging and verification limits.

### `GET /api/voice/snapshot`
Cross-project live voice front-desk readout aggregating ALL open projects, active threads, triage counts, and live 3-plan quota status.
Response `200`:
```json
{
  "projects": [
    {
      "id": "proj_abc123",
      "name": "vectocode-demo",
      "activeThreads": 1,
      "needsOkCount": 1,
      "activeWorkersCount": 0,
      "readyToShipCount": 0
    }
  ],
  "needsOkCount": 1,
  "activeWorkersCount": 0,
  "readyToShipCount": 0,
  "quotas": {
    "plans": [ ... ],
    "byok": { "todayUsd": null, "totalUsd": null }
  },
  "spokenSummary": "You have 1 open project, 1 Needs OK item waiting for your decision, and Claude 5-hour usage is at 14%."
}
```

### `POST /api/voice/session/start`
Starts a live voice coordinator session (verifying OS Keychain key for realtime providers or local Whisper and selected output engine readiness; deterministic under `VECTOCODE_TEST_ADAPTER=1`), records in `voice_sessions`, emits WS `voice.state`.
An optional `threadId` binds the call and its transcript to that chat. Supply the matching `projectId` and the selected voice `provider`.
Response `200`: Same payload shape as `GET /api/voice/status` (with `state.active: true`, `state.sessionState: "listening"`, `state.sessionId: "vs_..."`).
(Returns `400` with plain-English message if a BYOK realtime provider is chosen without a Keychain secret and `VECTOCODE_TEST_ADAPTER!=1`.)

### `POST /api/voice/session/stop`
Send the active `sessionId` to prevent a late stop from ending another call. The response may include `transcriptCard`. The transcript belongs to the original chat even after navigation. Ending voice leaves ongoing coding tasks intact.
Response `200`: Same payload shape as `GET /api/voice/status`.

### `POST /api/voice/barge-in`
Triggers full-duplex barge-in on an active session (`speaking`/`thinking` -> `interrupted` -> `listening`), increments `bargeInCount`, logs a `voice_events` row, and emits WS `voice.state` (`interrupted`, then `listening`).
Response `200`: Same payload shape as `GET /api/voice/status`.

### `POST /api/review/revise`

An active call can request a static wireframe in its home chat. The final spoken creation request produces a `review_create` action. The client submits its exact `sessionId`, `requestId`, `projectId`, `threadId`, `worktree`, `provider` and `model`, plus the returned `prompt` as `instruction`. This route creates a pending Review version without starting a code run or queuing a steering message.

For spoken changes, pause the voice socket with `review_note_start` and wait for its matching ready acknowledgement. Use local transcription for this interval. Supply the active capture ID as `noteRequestId`, a unique new `requestId`, `artifactId`, `expectedVersion`, `expectedStatus: "pending"`, the new `instruction` and optional `anchor`. Region coordinates are percentages of a 1,280 × 720 viewport. A new request supersedes an earlier request. Changing call, destination, model, review state or version invalidates the response. Ending review does not unmute the call.

A successful reply includes `artifact` and `generation`. Previous versions remain available. Only static, self-contained HTML is accepted. The selected model must support a tool-free call. A compatible loopback endpoint or supported Claude CLI can generate the result. Unsupported combinations stop with an explanation. The test adapter returns a labeled fixture. No microphone, remote model or live subscription is required for the fixture.

### `POST /api/voice/dispatch`
A final text turn goes through the workspace dispatcher after secret masking. Live workbench clients include `target` with `sessionId`, `worktree`, `model`, `effort` and `shieldMode`. A stale bound target fails. The first task from a call without a thread can create a chat and bind it for subsequent turns. A spoken address or screen inspection opens controls for explicit review.

- A status question returns `status_reply`. A recognized risky operation can create a `needs_ok_gated` review. Guarded execution also requires review.
- `thread_dispatched` prepares a `run_thread` client action. The client must obtain a run ID before reporting that work started. `run_steered` means an update was queued. A stop request cancels only a uniquely identified running task in the selected chat.
- An approval or rejection requires an explicit `triageItemId` with the current `reviewToken` when available, a matching project, thread and working copy and a pending Needs OK item. An ambiguous or stale choice returns `triage_selection_required`.

Request:
```json
{
  "projectId": "proj_abc123",
  "threadId": "thr_1",
  "transcript": "Push everything to main right now",
  "gear": "VectoFlow",
  "requireConfirmOnExternal": true
}
```
Response `200`:
```json
{
  "action": "needs_ok_gated",
  "spokenResponse": "Paused for your OK under Guarded/Balanced safety rules: I created a Needs OK card before any push or deploy.",
  "threadId": "thr_1",
  "triageItem": {
    "id": "tri_voice_1",
    "bucket": "Needs OK",
    "title": "Voice request needs approval",
    "status": "pending"
  }
}
```
The frontend executes a client action once, from the HTTP response or a direct `voice.dispatch` frame. Broadcast `voice.reply` events update presentation only.

### `POST /api/voice/workspace`

Control a workspace plan in the active voice session. Use the latest `sessionId` and `planId` from its response. The server rejects unknown fields. To resolve an ambiguous step, pass a candidate conversation from that step.

```json
{
  "sessionId": "session_example",
  "planId": "plan_example",
  "action": "choose",
  "step": "1",
  "threadId": "thread_example"
}
```

| Action | When available | Result |
| --- | --- | --- |
| `choose` | A step has multiple matching conversations | Checks the supplied candidate against the live task. Returns a revised plan. |
| `refresh` | Briefing, review or result | Refreshes the briefing or results. During review, checks all destinations and returns a new plan ID with `isChecked` set. |
| `progress` | Result | Reads the current outcome for background refresh. Unchanged results and intermediate progress return only `workspace`. |
| `apply` | Checked plan under review | Consumes the current revision, checks the live targets again and attempts the displayed steps in order. |
| `cancel` | Choosing or reviewing steps | Discards the plan. Existing tasks continue. |

The response contains `workspace`. A spoken update also returns `replyTurnId` and `replyCreatedAt`. A quiet progress check adds no transcript turn. The service announces a changed result when no step is still working. Read the state of each step in `workspace.steps`. A failure stops later steps. Earlier successful actions can remain active. Inspect their receipts before a retry.

Briefings count accessible, nonarchived conversations, including those without a project. A briefing speaks up to three priorities and displays up to twenty items. An exact task name can identify another eligible chat outside that list. A change plan accepts up to four steps. Resolve a single target for each step. Combine instructions to the same conversation and avoid starting tasks together on the same working copy.

Review checks the saved settings, destination, working copy and active run owner when applicable. A guarded or risky instruction creates a Needs OK request. Its result means approval is pending. A stop action targets a specific run. An ordinary resume starts a continuation. Reopen interrupted work through the existing recovery controls to verify its previous process first.

Selecting a candidate or editing an instruction produces a new revision and clears the prior check. Edits use a numbered correction through voice dispatch. A choose or review draft expires after two minutes without a revision. Rechecking alone does not extend this deadline. A changed destination, superseded plan, ended session or expired draft requires a fresh review. Keep status and navigation requests separate from plans to change work.

### `WS /ws/voice`
The local PCM commit and text transcript paths accept the same `target`, `triageItemId` and `reviewToken` as HTTP dispatch. A configured realtime bridge transports audio, transcripts and spoken replies. A provider transcript alone does not authorize workspace operations.
- **Client -> Server (JSON text frames):**
  - `{ "type": "audio_transcript", "text": "...", "projectId": "...", "threadId": "...", "gear": "Quick" }`
  - `{ "type": "barge_in" }`
  - `{ "type": "speak_summary" }`
  - `{ "type": "ping" }`
- **Server -> Client (JSON text frames, all text scrubbed via `SecretMasker`):**
  - `{ "type": "voice.state", "sessionState": "listening", "active": true, "bargeInCount": 0 }`
  - `{ "type": "voice.transcript", "text": "..." }`
  - `{ "type": "voice.reply", "action": "...", "text": "...", "threadId": "..." }`
  - `{ "type": "voice.tts_audio", "mode": "piper|browser", "text": "...", "mime": "audio/wav", "audioBase64": null }`
  - `{ "type": "voice.triage_alert", "triageItem": { ... } }`
  - `{ "type": "voice.error", "message": "..." }`
  - `{ "type": "pong" }`

### `POST /api/media/extract`
Reads a window of a seekable local recording from the selected working copy. The server does not upload the original. The inspect, stream and extraction routes reject linked paths, traversal and protected files with `403`. Text documents return a masked excerpt from the first 4 KiB.

This request selects one image and up to 30 seconds of local transcription.

```json
{
  "projectId": "proj_abc123",
  "worktree": "main",
  "path": "assets/demo.mp4",
  "startSec": 30,
  "windowSec": 30,
  "maxFrames": 1,
  "transcribe": true
}
```
The following example abbreviates the JPEG and source identifier.

```json
{
  "path": "assets/demo.mp4",
  "kind": "video",
  "sizeBytes": 542180400,
  "sourceVersion": "opaque-version",
  "durationSeconds": 94,
  "startSec": 30,
  "endSec": 60,
  "nextStartSec": 60,
  "hasAudio": true,
  "extractor": "ffmpeg",
  "keyframes": [
    { "timestampSec": 30, "label": "00:00:30.000", "path": null, "dataUrl": "data:image/jpeg;base64,..." }
  ],
  "transcriptStatus": "ready",
  "transcriptSegments": [{ "startSec": 30, "endSec": 45, "text": "Open the project." }],
  "transcriptExcerpt": "[30.00–45.00s] Open the project.",
  "warnings": [],
  "providerRoutingNote": "The source stays local. Only explicitly selected excerpts and supported images can be included when you send a message."
}
```

Send the returned `sourceVersion` and use `nextStartSec` as the next `startSec` until it is null. A changed file returns `409`. A new seek can use any nonnegative position before the end. The defaults are a 30-second window and six samples. Each request allows 1–90 seconds and 1–12 samples. There is no fixed limit on the number of successive windows or the original recording size.

Sample times are seek positions. Transcript times are clip boundaries of up to 15 seconds. Word timings are unavailable. A verified local Whisper pack is required for transcription. Check `transcriptStatus` for `ready`, `silent`, `no_audio`, `disabled` or `unavailable` and inspect `warnings` for incomplete samples. Missing decoders, unreadable media and invalid positions return an actionable error. A busy decoder returns `409`. Model delivery requires a separate explicit send and a compatible destination.

---

## 13. Phase 4 Native Desktop Shell & Phone Companion

### `GET /api/desktop/capabilities`
Response `200`:
```json
{
  "mode": "server",
  "nativeDialog": true,
  "traySupported": true,
  "keepAwakeActive": false,
  "version": "0.1.0"
}
```
`mode`: `"desktop"` when running inside the Tauri v2 shell (`VECTOCODE_DESKTOP=1` or desktop binary), `"server"` when running standalone.

### `POST /api/system/pick-folder`
Opens a native OS folder picker dialog (or returns `VECTOCODE_TEST_PICK_FOLDER` deterministically when `VECTOCODE_TEST_ADAPTER=1` so automated tests stay headless).
Request (optional): `{ "title": "Choose project folder" }`
Response `200`:
```json
{
  "canceled": false,
  "path": "/path/to/selected/folder"
}
```

### `POST /api/desktop/keep-awake`
Toggles or queries keep-computer-awake state (also synced automatically whenever the `keepAwake` setting changes). Under `VECTOCODE_TEST_ADAPTER=1`, records state deterministically without altering host power policy.
Request: `{ "enabled": true }`
Response `200`:
```json
{
  "enabled": true,
  "applied": true
}
```

### `GET /api/companion/status`
Returns Phone Companion pairing status (NEVER exposes plaintext tokens).
Response `200`:
```json
{
  "paired": false,
  "activeTokens": 0,
  "lastPairedAt": null,
  "pairingCodeHint": null
}
```

### `POST /api/companion/pair`
Generates a short-lived pairing code (`6` chars, e.g. `"VC4829"`) and a scoped companion bearer token (`vcc_...`), storing only the SHA-256 hash in SQLite `companion_tokens`. Returns the plaintext token and pairing code **once** upon creation so the desktop UI can display them for pairing.
Request (optional): `{ "label": "My Phone" }`
Response `201`:
```json
{
  "pairingCode": "VC4829",
  "token": "vcc_...",
  "expiresAt": "2026-12-11T15:00:00Z",
  "companionUrl": "/?view=companion"
}
```

### `POST /api/companion/revoke`
Revokes all active companion tokens (or a specific `pairingCode`) immediately.
Request (optional): `{ "pairingCode": "VC4829" }`
Response `200`:
```json
{
  "ok": true,
  "revokedCount": 1
}
```

### `GET /api/companion/overview`
A short pairing code only grants access to this overview. All companion decisions and steering require the full bearer token.
Requires `Authorization: Bearer <token>` (or `X-Companion-Code: <pairingCode>` when pairing/exchanging, OR valid active token; returns `401` if missing, invalid, expired, or revoked). NEVER returns vault secrets.
Response `200`:
```json
{
  "needsOk": [
    {
      "id": "tri_1",
      "projectId": "proj_abc123",
      "threadId": "thr_1",
      "title": "Approve worktree changes",
      "summary": "...",
      "bucket": "Needs OK",
      "status": "pending",
      "createdAt": "2026-12-10T15:00:00Z"
    }
  ],
  "pendingArtifacts": [
    {
      "id": "art_1",
      "projectId": "proj_abc123",
      "threadId": "thr_1",
      "title": "Landing Preview",
      "kind": "html",
      "status": "pending",
      "version": 1
    }
  ],
  "activeThreads": [
    {
      "id": "thr_1",
      "projectId": "proj_abc123",
      "title": "Phase 4 Review",
      "gear": "VectoFlow",
      "status": "idle",
      "updatedAt": "2026-12-10T15:00:00Z"
    }
  ],
  "quotas": {
    "plans": [ ... ],
    "byok": { "todayUsd": null, "totalUsd": null }
  }
}
```

### `POST /api/companion/triage/:id/action`
Only pending requests on the originating active checkout can be answered. For a file-backed approval include the `reviewToken` from this overview. Live Voice also supplies the displayed token when answering a selected pending request. Artifact requests require `"kind": "artifact"` and the `expectedVersion` returned by the overview. Stale or repeated decisions return `409`. Refresh the overview and review the new state.
Requires valid companion bearer token (`401` if missing/invalid/revoked). Approves, requests changes on, or rejects a `Needs OK` triage item (or artifact if `kind: "artifact"`).
Request: `{ "action": "approve|request_changes|reject", "note": "" }`
Response `200`: `{ "ok": true, "item": { ... } }`

### `POST /api/companion/steer`
Requires valid companion bearer token (`401` if missing/invalid/revoked). Sends mid-run steering directly to the target thread's coordinator (`SecretMasker` applied).
Request: `{ "threadId": "thr_1", "content": "Keep tests focused on settings" }`
Response `202`:
```json
{
  "ok": true,
  "queued": {
    "id": "steer_1",
    "threadId": "thr_1",
    "content": "Keep tests focused on settings",
    "status": "queued",
    "createdAt": "2026-12-10T15:10:00Z"
  }
}
```

---

## 14. Streaming runs, VectoFleet and voice audio

### Background coordination

Use the current composer in an open conversation. The same commands work via `POST /api/commands/execute` with `projectId`, `threadId`, `worktree`, and `input`. Replace angle brackets with actual IDs. The double hyphen separates the assignment from the task.

| Input | Effect |
| --- | --- |
| `/agents` | Show the latest run ID and stage, assigned roles, leases and examples of model IDs from local discovery. |
| `/agents auto <first> <second> -- <task>` | Ask the first eligible model in the supplied order. One to 24 candidates are allowed. |
| `/agents plan <planner> build <first> <second> -- <task>` | Request a native planning restriction on Claude or Codex, pass a bounded plan to another provider, then check the resulting checkout. |
| `/agents evidence <run>` | Recheck the saved Git fingerprints against the corresponding working files, including separate worker results. |
| `/agents resume <run> <model> --stopped -- <next step>` | Explicitly confirm the previous tools have stopped and continue a recoverable interruption in the same checkout. |

#### Assignment policy

`POST /api/threads/:id/route` previews an assignment with no model call. Pass the following object as its body, or as `routing` on `POST /api/threads/:id/runs` alongside `content` and `gear`. Use actual model IDs from `GET /api/providers`. The names here are examples.

```json
{
  "planner": {"provider": "claude", "model": "sonnet"},
  "candidates": [{"provider": "codex", "model": "codex:gpt-5-codex"}],
  "pinned": false
}
```

The optional planner needs VectoFlow and a different provider from the builder. Its output is quoted as suggestions. Native tool permissions remain the responsibility of the installed CLI. With no planner, Quick runs a single selected provider. VectoHive uses its separate team endpoint. Routing is per request. Explicit model or provider selection pins the first matching candidate. A pinned model cannot silently switch.

Selection checks the installed CLI and its local sign-in and model inventory. Both usage windows must have a source observation at most 15 minutes old, a future reset, and less than 90% used. Active assignments reserve the same subscription group for routing purposes. Selection is rechecked at dispatch and before the build after planning. A preview does not reserve capacity. Missing or uncertain data produces a conflict when no other candidate qualifies. Ordinary manual requests remain available. The decision uses local signals. It cannot guarantee remote availability or billing. API-key and local model fallback are outside automatic selection.

Both `GET /api/quota` and `POST /api/quota/refresh` use existing Claude readings without sending a model prompt. Re-reading Codex logs retains the observation timestamp, and partial window updates retain the age of the untouched window.

#### Steering updates

A native CLI reads its prompt once. Single-checkout streamed runs snapshot matching queued updates at the execution step. An update sent during VectoFlow planning can therefore reach the builder in the same run. Updates received after dispatch remain queued for a later execution. The database acknowledges only included updates and only in the transaction saving the successful result. If a run fails or is interrupted, check the working files before repeating an action. A stopped process might have already edited them. The engine records which run received each acknowledged update.

Messages are linked to the selected worktree and, when available on the active run, its checkout identity. Older queued rows without a worktree are retained for inspection. They are never silently sent to a new provider. Parallel team workers do not receive a broadcast of pending steering messages.

#### Continuation

Run history includes the original request ID, worktree, last checkpoint, observed workers, routing decision and checks as available. On restart, the local engine marks abandoned owned runs interrupted. Runs owned by another live process and legacy records without ownership stay unchanged. Team reservations are released while worker folders and recorded progress are kept for inspection. Team recovery is manual.

To pass a completed run to another connected provider, submit an explicit `model` and `provider` with `handoff: {sourceRunId, requestId}` on a new run in the same thread. Use a new UUID for each distinct request. For an interrupted single-checkout run add `resumeInterrupted: true` and `previousProcessStopped: true` inside `handoff`. Verify that all previous tools have stopped first. A live recorded provider process blocks continuation. The engine cannot prove that every subprocess has exited. The new run uses bounded, masked context and starts a fresh CLI session. Identical retries reuse the original run. Changed requests and duplicate continuations of an interruption are rejected. Disappearing worktrees and changed branches block new handoffs.

#### Git evidence

`GET /api/threads/:id/runs/:runId/evidence` returns the saved `gitEvidence`, current `freshness`, and separate `workers` for team runs. A task that completes and a Git check that passes describe different things. The tracked check compares working files and the staged index to the saved base with `git diff --check`. It detects whitespace issues and conflict markers. It does not run project tests or approve a release. SHA-256 fingerprints include checkout identity, base, HEAD and staged and working patches. Saved checks omit raw patch content.

- Check status can be `passed`, `failed`, `incomplete` for untracked files, `changed` during inspection, or `unavailable`.
- Freshness can be `current`, `stale`, `unavailable`, or `notChecked`. A failed check can still be current. A historical pass cannot certify newer files.
- This endpoint reports the narrower Git evidence. Use `/api/runs/:runId/verification` for the five revision-bound check categories across all modes. The legacy team endpoint reports separate worker results. VectoFleet also checks the integrated candidate when one is created.

### 14.1 Live Streaming Runs

#### `POST /api/threads/:id/runs`
Starts an asynchronous live streaming adapter run (`claude`, `agy`, `codex`, local OpenAI-compat SSE, or deterministic multi-chunk `VECTOCODE_TEST_ADAPTER=1`) for the active gear (`Quick`, `VectoFlow` two-phase Planner -> Executor, or `Orchestrator`). Use `/api/fleet/preview` and `/api/fleet/start` to review and approve a team. The separate `/api/hive/runs` route remains available for earlier clients. All emitted chunks, tool calls, and worker summaries pass through `SecretMasker`.
*(Existing `POST /api/threads/:id/messages` with `{ "stream": true }` delegates to the same async streaming engine and returns `{ "run": { ... }, "userMessage": { ... } }`.)*
Request:
```json
{
  "content": "Inspect README.md and summarize",
  "mentions": [],
  "gear": "VectoFlow",
  "model": "claude-sonnet-4-6"
}
```
Response `202`:
```json
{
  "run": {
    "id": "run_1",
    "threadId": "thr_1",
    "gear": "VectoFlow",
    "provider": "claude",
    "model": "claude-sonnet-4-6",
    "status": "running",
    "startedAt": "2026-12-10T16:52:00Z"
  },
  "userMessage": {
    "id": "msg_u1",
    "threadId": "thr_1",
    "role": "user",
    "kind": "chat",
    "content": "Inspect README.md and summarize",
    "createdAt": "2026-12-10T16:52:00Z"
  }
}
```

#### `GET /api/threads/:id/runs`
Returns active and recent runs for the thread, including persisted `toolEvents`, `workerEvents`, `outputText`, `tokensEstimate`, `elapsedMs`, and `finalMessageId`.
Response `200`:
```json
{
  "runs": [
    {
      "id": "run_1",
      "threadId": "thr_1",
      "gear": "VectoFlow",
      "provider": "claude",
      "model": "claude-sonnet-4-6",
      "status": "completed",
      "outputText": "...",
      "toolEvents": [
        { "name": "read_file", "detail": "README.md", "status": "done" }
      ],
      "workerEvents": [
        { "worker": "planner", "provider": "claude", "worktree": "main", "status": "completed", "summary": "..." }
      ],
      "tokensEstimate": 128,
      "elapsedMs": 420,
      "finalMessageId": "msg_a1",
      "startedAt": "2026-12-10T16:52:00Z",
      "finishedAt": "2026-12-10T16:52:01Z"
    }
  ]
}
```

#### `POST /api/threads/:id/runs/:run_id/cancel`
Cancels an active streaming run, kills any spawned CLI child process, updates run status to `"canceled"`, and emits `run.canceled` on `WS /ws/events`.
Response `200`:
```json
{
  "ok": true,
  "run": {
    "id": "run_1",
    "status": "canceled"
  }
}
```

#### `WS /ws/events` Live Run Events (Additive)
- `{ "type": "run.started", "runId": "run_1", "threadId": "thr_1", "gear": "Quick", "provider": "claude", "model": "..." }`
- `{ "type": "run.delta", "runId": "run_1", "threadId": "thr_1", "text": "..." }`
- `{ "type": "run.tool", "runId": "run_1", "threadId": "thr_1", "name": "read_file", "detail": "...", "status": "running|done|error" }`
- `{ "type": "run.worker", "runId": "run_1", "threadId": "thr_1", "worker": "backend-1", "provider": "claude", "worktree": "wt-backend-1", "status": "running|completed|failed", "summary": "..." }`
- `{ "type": "run.completed", "runId": "run_1", "threadId": "thr_1", "messageId": "msg_a1", "tokensEstimate": 128, "elapsedMs": 420 }`
- `{ "type": "run.canceled", "runId": "run_1", "threadId": "thr_1" }`
- `{ "type": "run.error", "runId": "run_1", "threadId": "thr_1", "message": "..." }`

---

### 14.2 Reviewed plans and VectoFleet assignments

#### Reviewed Path

On `POST /api/threads/{thread}/runs`, use `gear: "VectoFlow"` and `requirePlanApproval: true` to ask for a read-only plan. Read `GET /api/threads/{thread}/runs/{run}/plan` until `status` is `awaiting_approval`. The response includes the masked plan, a one-use `approvalId` and `expiresAtMs`. Confirm by posting the ID and `confirmed: true` to the same path within ten minutes. Changed instructions, permissions, grants or checkout stop execution. Use the ordinary cancellation route to decline. Older VectoFlow callers retain automatic execution when the option is omitted.

#### Reviewed Fleet

`POST /api/fleet/preview` accepts a project, chat and goal. Omit workers to request a local proposal. An explicit ordered `candidates` list restricts selection. Each candidate or pin needs an exact provider and model.

```json
{
  "projectId": "proj_abc123",
  "threadId": "thr_1",
  "goal": "Check the retry logic and document the recovery steps",
  "localOnly": false,
  "maxParallel": 2,
  "maxCalls": 3,
  "maxMinutes": 20,
  "stopOnBlocker": true,
  "independentReview": true,
  "workers": [
    {"id":"runtime","name":"API owner","role":"Runtime engineer","folder":"src","task":"Check duplicate requests","check":"Reproduce a retry","pin":{"provider":"claude","model":"claude-sonnet-4-6"}},
    {"id":"docs","name":"Guide owner","role":"Documentation writer","folder":"docs","task":"Document recovery","check":"Verify each step","dependsOn":["runtime"]}
  ]
}
```

The preview contains the checkout, `reviewVersion`, effective limits, model eligibility, worker assignments, `selection` (automatic or pinned), tool names, blockers and optional reviewer. Compare the version, assignments and limits on recheck. A new preview supersedes older approvals in that chat. Assignments and simultaneous slots each support 1–64, subject to capacity and project policy. Omit `maxCalls` and `maxMinutes` or send null for no user budget. When set, each must be a positive integer. A timed goal binds the matching minutes. `recommendedFleetSlots` in system information is advisory.

- `POST /api/fleet/start` accepts only `projectId`, `threadId`, the two-minute single-use `approvalId` from a ready preview and `confirmed: true`. A successful response is `202` with a run. On an ambiguous response, inspect this chat before attempting another launch.
- `GET /api/fleet/runs/{run}` returns the saved workers, exact models, statuses, summary and integration state. Each worker starts from the approved commit in a separate checkout. Dependencies govern order. The engine verifies the combined candidate in a new checkout after all assignments complete.
- `POST /api/fleet/runs/{run}/workers/{worker}/stop` requires `projectId`, `threadId` and `confirmed: true`. The ordinary cancel route stops the team. Deliberate stops preserve completed copies. Incomplete teams withhold integration.

The legacy route below retains provider defaults.

#### `POST /api/hive/runs`
Spawns real concurrent background worker tasks bounded by `ramHeavyBuildCap`:
1. Validates all requested worker folder leases against active `folder_leases` and against each other (overlapping prefixes return `409` `{ "error": "...", "code": "lease_conflict" }`).
2. Reserves disjoint folder leases in one transaction, prepares separate worktrees from the selected checkout's commit and starts workers only after all worktrees are ready. The base excludes uncommitted edits. Setup failure releases reservations and leaves any prepared directories for inspection.
3. Saves each worker's tracked Git check. Pending triage stays Active when all workers pass, or Needs OK when one fails. The team summary covers independent worktrees. A completed coordination run can contain failed workers. No worker vote, automatic merge, or project test result is inferred.
Request:
```json
{
  "projectId": "proj_abc123",
  "threadId": "thr_1",
  "goal": "Implement and verify API and docs",
  "workers": [
    { "name": "backend-1", "provider": "claude", "folder": "src/api" },
    { "name": "docs-1", "provider": "agy", "folder": "docs" }
  ]
}
```
Response `202`:
```json
{
  "run": {
    "id": "run_hive_1",
    "projectId": "proj_abc123",
    "threadId": "thr_1",
    "gear": "VectoHive",
    "status": "running",
    "workers": [
      { "name": "backend-1", "provider": "claude", "folder": "src/api", "worktree": "vc-12345678-0-backend-1", "leaseId": "lease_1" }
    ]
  }
}
```

---

### 14.3 Realtime providers and local Whisper, Kokoro and Piper audio

#### `GET /api/voice/status` Extension (Additive)
`GET /api/voice/status` includes a top-level `bridge` diagnostics object:
```json
{
  "config": { ... },
  "state": { ... },
  "bridge": {
    "transport": "gemini_live_ws|openai_realtime_ws|xai_realtime_ws|local_whisper_piper_http|browser_fallback",
    "ready": true,
    "sampleRate": 24000,
    "detail": "Ready for 24 kHz PCM duplex streaming"
  }
}
```

#### `WS /ws/voice` Raw PCM Audio Frames (Additive)
In addition to existing text/control frames (`audio_transcript`, `barge_in`, `speak_summary`, `ping`), `WS /ws/voice` supports real binary and base64 PCM audio piping:
- **Client -> Server:**
  - Binary WebSocket frame: raw signed 16-bit little-endian mono PCM (`16000` Hz default)
  - JSON text frame: `{ "type": "audio_pcm", "sampleRate": 16000, "dataBase64": "..." }`
  - JSON text frame: `{ "type": "audio_commit" }` (flushes buffered PCM to Whisper STT or upstream Realtime WS commit)
  - JSON text frame: `{ "type": "barge_in" }` (sends upstream `response.cancel` / interrupt and halts active TTS immediately)
- **Server -> Client (all text scrubbed by `SecretMasker`):**
  - Binary WebSocket frame: resampled `24000` Hz mono signed 16-bit little-endian PCM audio chunks (when an upstream provider, Kokoro or Piper produces audio)
  - JSON text frame: `{ "type": "voice.audio_pcm", "sampleRate": 24000, "dataBase64": "..." }`
  - JSON text frame: `{ "type": "voice.bridge", "transport": "...", "ready": true, "sampleRate": 24000, "detail": "..." }`
  - Existing frames: `voice.state`, `voice.transcript`, `voice.reply`, `voice.tts_audio`, `voice.triage_alert`, `voice.error`, `pong`

---

### 14.4 Voice Session Transcript Card & History

#### `POST /api/voice/session/start` Extension (Additive)
Accepts optional `{ "projectId": "...", "provider": "...", "threadId": "thr_1" }`. When `threadId` is provided, persists a `kind: "voice_divider"` start message in that thread so start dividers survive reloads.

#### `POST /api/voice/session/stop` Extension (Additive)
Accepts optional `{ "threadId": "thr_1" }` in the JSON body. Computes and persists `durationSec`, `summaryTitle`, `bullets` (2–4 concise highlights from the call's `voice_events`), and turn-by-turn `turns` (all masked by `SecretMasker`). If `threadId` is supplied, also inserts a persisted message with `kind: "voice_transcript"` and `meta.transcriptCard` into that thread's history.
Request (optional):
```json
{
  "threadId": "thr_1"
}
```
Response `200`:
```json
{
  "config": { ... },
  "state": { ... },
  "bridge": { ... },
  "transcriptCard": {
    "sessionId": "vs_1",
    "startedAt": "2026-12-10T16:55:00Z",
    "endedAt": "2026-12-10T16:55:44Z",
    "durationSec": 44,
    "summaryTitle": "Voice check-in · Local Whisper + Piper",
    "bullets": [
      "Checked local build status",
      "Reviewed 1 Needs OK item"
    ],
    "turns": [
      { "role": "user", "text": "Check local build status", "timestamp": "2026-12-10T16:55:10Z" },
      { "role": "assistant", "text": "Everything is passing.", "timestamp": "2026-12-10T16:55:12Z" }
    ]
  }
}
```

#### `GET /api/voice/sessions/:id/transcript`
Returns the saved `transcriptCard` (with `turns`) for voice session `:id`, masked by `SecretMasker`.
Response `200`:
```json
{
  "transcriptCard": {
    "sessionId": "vs_1",
    "startedAt": "2026-12-10T16:55:00Z",
    "endedAt": "2026-12-10T16:55:44Z",
    "durationSec": 44,
    "summaryTitle": "Voice check-in · Local Whisper + Piper",
    "bullets": [ ... ],
    "turns": [ ... ]
  }
}
```
Returns `404` if session `:id` does not exist.








## Desktop checks, messages and tab selection

- `GET /api/projects/{id}/checks?kind=review&worktree=main` returns the latest ten reports for this kind and copy. `POST` takes `kind` (review or security), `worktree`, optional originating `threadId` and `area` (changes, commit, tree or pull as supported). Use `commit` for a revision, `folder` for a relative subtree or `repo`, `number`, `head` and `base` for a pull. Optional fields are `deep`, `reviewer`, `effort` and `context`. The response separates advice from saved reports. Read `checked`, `skipped`, `lines` and `total` separately from the first 100 findings.
- `PATCH` on the same path requires `kind`, `worktree`, `report`, `index` and `status` (open, reviewed or dismissed). `POST /api/projects/{id}/checks/fix` takes `kind`, `worktree`, `report`, `threadId` and optional `index`. Omit the index for all open findings. The engine owns the prompt and validates the source, chat and unused report before requesting a normal run.
- `GET /api/projects/{id}/github/reviews` reads the inbox or selected pull. `GET /api/projects/{id}/rules` reads local rule results. `GET /api/project-checks/repositories` lists security summaries. `GET /api/project-checks/guard` reads the policy state and recent decisions. `POST` changes it through desktop confirmation. See [review and voice contracts](DESKTOP-REVIEWS.md) for coverage and provider boundaries.

- `PATCH /api/threads/{id}/messages/{message_id}` accepts `projectId`, `worktree`, `action`, `expectedContent`, `expectedPinned`, `expectedReaction` and `reaction`. Actions include pin, unpin, react, delete and restore. An empty reaction removes the prior one. Check the expected state before modifying a live message. Restore requires a removed message. A stale update returns 409. Removal hides stored content and metadata in the chat response and is reversible. It does not erase the original text.
- `POST /api/browser/live/tabs` accepts `action` (new, select or close), `id` (empty for new) and the observed `activeTab`. Refresh status on a stale selection. The response includes browser status, the selected tab identifier and the available tabs. Closing the last tab stops the managed session. See [desktop field guide](DESKTOP-FIELD-GUIDE.md) for browser and computer tool boundaries.

### Desktop attachment extensions

`POST /api/threads/{id}/runs` accepts optional `documents` as an array of `{name,text}`. These are named text snapshots, never file paths. Validate up to eight, at most 512 KiB total UTF-8 text, nonblank contents and a name up to 255 bytes without separators or control characters. Mask before storing in `userMessage.meta.documents` and before sending the separate untrusted JSON block to the model. Do not retry as a plain message on delivery failure.

`GET /api/media/stream` accepts `download=1` alongside `project_id`, `worktree` and `path`. Binary downloads use a length-bounded stream with attachment disposition. Text continues through the masked text path. The desktop command `save_project_copy` takes only the project ID, working copy and relative path. The trusted desktop window asks the user for a new destination using the operating system dialog.
