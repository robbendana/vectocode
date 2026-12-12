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
Response `201`: `{ "project": { ... } }` (runs startup orphan worktree cleanup for the repo).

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
If a hook exits with code `2`, returns `409` `{ "error": "...", "code": "hook_blocked" }`.

### `DELETE /api/projects/:id/worktrees/:wt_id`
Runs `WorktreeRemove` hook and removes the isolated worktree.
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
Executes `git diff --no-ext-diff -c diff.external= -c core.autocrlf=false` against base/HEAD and parses unified hunks (secrets masked).
Response `200`:
```json
{
  "worktree": "main",
  "base": "HEAD",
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
Request: `{ "worktree": "...", "path": "src/app.ts", "patch": "@@ ..." }`
Response `200`: `{ "ok": true }`

### `POST /api/projects/:id/diff/revert-hunk`
Request: `{ "worktree": "...", "path": "src/app.ts", "patch": "@@ ..." }`
Response `200`: `{ "ok": true }`

### `GET /api/projects/:id/checkpoints?worktree=...`
Response `200`:
```json
{
  "checkpoints": [
    {
      "id": "ckpt_1",
      "ref": "refs/vectocode/checkpoints/thr_1/1",
      "sha": "a1b2c3d4",
      "message": "Checkpoint before refactor",
      "createdAt": "2026-12-10T12:15:00Z"
    }
  ]
}
```

### `POST /api/projects/:id/checkpoints`
Request: `{ "worktree": "...", "threadId": "thr_1", "message": "Save checkpoint" }`
Response `201`: `{ "checkpoint": { ... } }`

### `POST /api/projects/:id/rewind`
Request: `{ "worktree": "...", "checkpointId": "ckpt_1" }`
Response `200`: `{ "ok": true, "restoredRef": "refs/vectocode/checkpoints/thr_1/1" }`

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
`gear`: `"Quick" | "VectoFlow" | "VectoHive"`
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
(`simulateTokens` is optional; when provided in test environments or naturally accumulated, triggers real `autoCompact` check against active `autoCompact` window.)
Response `200`:
```json
{
  "userMessage": { ... },
  "assistantMessage": { ... },
  "autoCompacted": false,
  "compaction": null,
  "thread": { ... }
}
```

### `POST /api/threads/:id/steer`
Queues a mid-run steering message safely without dropping keystrokes.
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

### `POST /api/threads/:id/compact`
Request: `{ "focus": "Preserve migration plan", "reason": "manual" }`
Response `200`:
```json
{
  "compaction": {
    "id": "cmp_1",
    "threadId": "thr_1",
    "beforeTokens": 165000,
    "afterTokens": 18000,
    "preservedPlan": ["Step 1"],
    "preservedRules": ["Never drop columns"],
    "preservedFiles": ["src/db.rs"],
    "pendingApprovals": 1,
    "dividerMessage": {
      "id": "msg_cmp_1",
      "role": "system",
      "kind": "compaction",
      "content": "Auto-compacted at 165000 tokens -> 18000 tokens, active plan preserved",
      "createdAt": "2026-12-10T12:03:00Z"
    }
  },
  "thread": { ... }
}
```

### `GET /api/threads/:id/context`
Response `200`:
```json
{
  "threadId": "thr_1",
  "tokenCount": 18000,
  "tokenBudget": 200000,
  "autoCompact": {
    "enabled": true,
    "windowPercent": 80,
    "windowTokens": null,
    "effectiveCeilingTokens": 160000
  },
  "breakdown": {
    "rulesTokens": 1200,
    "memoryTokens": 800,
    "filesTokens": 4200,
    "toolsTokens": 1800,
    "chatTokens": 10000
  },
  "loadedRules": ["AGENTS.md"],
  "envVars": [
    { "key": "NODE_ENV", "value": "development", "layer": "project" }
  ],
  "shieldMode": "Balanced",
  "activeWorktree": "main"
}
```

---

## 4. VectoHive & Work Triage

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
Request: `{ "action": "approve", "note": "" }` (`action`: `"approve" | "request_changes" | "reject"`; `note` required for `"request_changes"`).
Response `200`: `{ "item": { ... } }`

---

## 5. Slash Commands & Mentions

### `GET /api/commands?project_id=...`
Returns all 35 built-in commands (with aliases and plain-English descriptions) plus custom commands discovered in `.vectocode/commands/*.md` and `~/.vectocode/commands/*.md`.
Response `200`:
```json
{
  "commands": [
    {
      "name": "/quick",
      "aliases": [],
      "category": "Execution Modes & Strategy",
      "args": "",
      "description": "Switch to Quick single-pass execution in active worktree.",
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
Returns structured 3-plan subscription quota status (`claude`, `antigravity`, `codex`) plus BYOK totals with non-blocking timeout/fallback.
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
    "todayUsd": 0.0,
    "totalUsd": 0.0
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

### `GET /api/extensions/mcp?project_id=...`
Response `200`: `{ "global": { "mcpServers": {} }, "project": { "mcpServers": {} }, "inherited": { "claude": [], "agy": [], "codex": [] } }`

### `PUT /api/extensions/mcp`
Request: `{ "scope": "global|project", "projectId": "...", "mcpServers": { ... } }`
Response `200`: `{ "ok": true }`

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
Response `200`: `{ "schedules": [ { "id": "sch_1", "projectId": "...", "name": "...", "cron": "0 9 * * *", "cronTz": "UTC", "prompt": "...", "enabled": false, "worktree": "main", "maxIterations": 10, "runCount": 0 } ] }`

### `POST /api/schedules`
Schedules start paused (`enabled: false`) unless explicitly enabled.
Request: `{ "projectId": "...", "name": "...", "cron": "0 9 * * *", "cronTz": "UTC", "prompt": "...", "enabled": false, "maxIterations": 10 }`
Response `201`: `{ "schedule": { ... } }`

### `PATCH /api/schedules/:id`
Request: `{ "enabled": true, "cron": "...", "cronTz": "...", "prompt": "..." }`
Response `200`: `{ "schedule": { ... } }`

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
  - `{ "type": "exit", "code": 0 }`
  - `{ "type": "error", "message": "..." }`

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
`targetKind`: `"thread_quote" | "file_selection" | "diff_hunk" | "artifact_pin"`
`viewport`: `"desktop" | "phone"` (optional for non-pin targets; normalized `xPct` and `yPct` in `0..=100` for `artifact_pin`).

### `POST /api/review/comments`
Creates a draft (or immediately sent) review comment. Text fields (`body`, `quoteText`, `voiceTranscript`) pass through `SecretMasker`. For `artifact_pin`, the backend validates `xPct` and `yPct` (`0..=100`) and auto-assigns sequential `pinNumber` (`1, 2, 3...`) per `artifactId` when omitted.
Request:
```json
{
  "projectId": "proj_abc123",
  "threadId": "thr_1",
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

### `PATCH /api/review/comments/:id`
Updates `body`, `voiceTranscript`, `status` (`"draft" | "sent" | "resolved"`), `xPct`, `yPct`, or `viewport`.
Request: `{ "body": "Updated note", "status": "draft" }`
Response `200`: `{ "comment": { ... } }`

### `DELETE /api/review/comments/:id`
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
    "meta": { "commentIds": ["rc_1", "rc_2"] },
    "createdAt": "2026-12-10T14:36:00Z"
  },
  "comments": [ { ... } ]
}
```
Returns `400` if `commentIds` is empty or `threadId` is missing/not found.

### `POST /api/artifacts/:id/decision`
Records a review decision (`approved`, `changes_requested`, `rejected`) on an artifact, updates `artifacts.status`, inserts a row into `review_decisions`, posts a structured decision message to `threadId` (if provided), and emits WS `artifact.updated`. (`note` is required when `decision` is `"changes_requested"`.)
Request:
```json
{
  "decision": "changes_requested",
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
  "providerRoutingNote": "Zero VectoCode file size cap. Gemini BYOK Files API accepts raw video up to 2 GB/20 GB; CLI adapters use local frame/transcript extraction."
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

All voice transcripts, spoken coordinator replies, summaries, and errors pass through `SecretMasker`. BYOK keys (`GEMINI_API_KEY`, `OPENAI_API_KEY`, `XAI_API_KEY`, etc.) are read exclusively from the OS Keychain vault (`vault.rs`) and NEVER returned over REST or WebSockets. Local Whisper/Piper URLs are SSRF-guarded (`127.0.0.1` / `localhost` / `[::1]` only).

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
Updates any subset of voice config fields (`enabled`, `provider`, `duplex`, `speaker`, `speed`, `localWhisperUrl`, `localPiperUrl`). Rejects non-loopback `localWhisperUrl`/`localPiperUrl` with `400` (`ssrf_blocked`) and unknown `provider` with `400`. Persists across restarts.
Request:
```json
{
  "provider": "local_whisper_piper",
  "duplex": true,
  "speaker": "Kore",
  "speed": 1.15
}
```
Response `200`: Same payload shape as `GET /api/voice/status`.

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
    "byok": { "todayUsd": 0.0, "totalUsd": 0.0 }
  },
  "spokenSummary": "You have 1 open project, 1 Needs OK item waiting for your decision, and Claude 5-hour usage is at 14%."
}
```

### `POST /api/voice/session/start`
Starts a live voice coordinator session (verifying OS Keychain key for realtime providers or `$0` local Whisper+Piper readiness; deterministic under `VECTOCODE_TEST_ADAPTER=1`), records in `voice_sessions`, emits WS `voice.state`.
Request (optional fields): `{ "projectId": "proj_abc123", "provider": "local_whisper_piper" }`
Response `200`: Same payload shape as `GET /api/voice/status` (with `state.active: true`, `state.sessionState: "listening"`, `state.sessionId: "vs_..."`).
(Returns `400` with plain-English message if a BYOK realtime provider is chosen without a Keychain secret and `VECTOCODE_TEST_ADAPTER!=1`.)

### `POST /api/voice/session/stop`
Stops the active voice coordinator session, sets `state.active: false`, `state.sessionState: "idle"`, emits WS `voice.state`.
Response `200`: Same payload shape as `GET /api/voice/status`.

### `POST /api/voice/barge-in`
Triggers full-duplex barge-in on an active session (`speaking`/`thinking` -> `interrupted` -> `listening`), increments `bargeInCount`, logs a `voice_events` row, and emits WS `voice.state` (`interrupted`, then `listening`).
Response `200`: Same payload shape as `GET /api/voice/status`.

### `POST /api/voice/dispatch`
Voice Front Desk -> Coding Brain bridge. Evaluates `transcript` (scrubbed by `SecretMasker`) against live workspace state and active `shieldMode`:
- Status/readout questions (`status`, `what's waiting`, `quota`, `needs ok`, `progress`, etc.) return `action: "status_reply"` straight from `/api/voice/snapshot` without mutating code.
- External/risky intents (`push`, `deploy`, `publish`, `merge`, `delete`, `rm -rf`) or any execution when `shieldMode` is `Guarded` or `requireConfirmOnExternal` is triggered NEVER push/deploy silently: creates a `Needs OK` triage item in `triage_items`, emits `voice.triage_alert`, and returns `action: "needs_ok_gated"`.
- Scoped coding tasks under `Balanced` / `Full Auto` dispatch cleanly to the target thread (`threadId` or creates/uses active project thread) and return `action: "thread_dispatched"`.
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
`action`: `"status_reply" | "thread_dispatched" | "needs_ok_gated"`

### `WS /ws/voice`
Full-duplex real-time voice coordinator control channel.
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
Local document / audio / 500 MB+ video extraction endpoint (for Claude, Codex, and Antigravity adapters when upstream limits apply; Gemini BYOK uses direct ingestion). Rejects `..` path traversal and secret files (`.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa`) with `403`. Runs local `ffprobe`/`ffmpeg` for duration and timestamped keyframes when installed, with graceful pure-Rust metadata fallback when absent.
Request:
```json
{
  "projectId": "proj_abc123",
  "worktree": "main",
  "path": "assets/demo.mp4",
  "maxFrames": 4
}
```
Response `200`:
```json
{
  "path": "assets/demo.mp4",
  "kind": "video",
  "sizeBytes": 36,
  "durationSeconds": null,
  "extractor": "ffmpeg|rust_fallback",
  "keyframes": [
    { "timestampSec": 0.0, "label": "00:00", "path": null }
  ],
  "transcriptExcerpt": "",
  "providerRoutingNote": "Extracted local metadata/keyframes for Claude/Codex/Antigravity; Gemini BYOK supports direct video upload."
}
```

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
      "status": "pending"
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
    "byok": { "todayUsd": 0.0, "totalUsd": 0.0 }
  }
}
```

### `POST /api/companion/triage/:id/action`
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

## 14. Phase 5 Live Streaming Runs, Real Multi-Worker VectoHive & Raw PCM Audio Piping

### 14.1 Live Streaming Runs

#### `POST /api/threads/:id/runs`
Starts an asynchronous live streaming adapter run (`claude`, `agy`, `codex`, local OpenAI-compat SSE, or deterministic multi-chunk `VECTOCODE_TEST_ADAPTER=1`) for the active gear (`Quick`, `VectoFlow` two-phase Planner -> Executor, or `VectoHive`). All emitted chunks, tool calls, and worker summaries pass through `SecretMasker`.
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

### 14.2 Real Multi-Worker VectoHive Runner

#### `POST /api/hive/runs`
Spawns real concurrent background worker tasks bounded by `ramHeavyBuildCap`:
1. Validates all requested worker folder leases against active `folder_leases` and against each other (overlapping prefixes return `409` `{ "error": "...", "code": "lease_conflict" }`).
2. Creates an isolated Git worktree per worker via `git.rs` (`wt-<worker>`), acquires disjoint folder leases, runs each worker's streaming adapter inside its isolated worktree, posts live updates to `hive_posts` and `WS /ws/events` (`run.worker`).
3. Automatically runs an independent non-builder `@verifier` pass before promoting the resulting `triage_items` to `"Ready to Ship"` (and emits `triage.updated`).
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
      { "name": "backend-1", "provider": "claude", "folder": "src/api", "worktree": "wt-backend-1", "leaseId": "lease_1" }
    ]
  }
}
```

---

### 14.3 Real Cloud Realtime & Local Whisper+Piper Raw PCM Audio Piping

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
  - Binary WebSocket frame: resampled `24000` Hz mono signed 16-bit little-endian PCM audio chunks (when upstream WS or Piper produces audio)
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






