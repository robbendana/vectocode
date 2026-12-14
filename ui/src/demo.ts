// A tiny in-memory stand-in for the engine, used only with ?demo=1 so the UI can be
// looked at (and screenshotted) without a running engine. Everything here is generic sample data.
import { ApiError } from "./api";
import { PARITY_COMMANDS } from "./generated/parity";

const iso = (minsAgo: number) => new Date(Date.now() - minsAgo * 60000).toISOString();
const now = () => new Date().toISOString();
const cleanups = new Map<string, { id: string; reason: string; beforeTokens: number; afterTokens: number; createdAt: string }>();

const projects: any[] = [
  { id: "proj_demo1", name: "northwind-app", path: "~/code/northwind-app", defaultBranch: "main", pinned: false, archived: false, createdAt: iso(9000), updatedAt: iso(1) },
  { id: "proj_demo2", name: "docs-site", path: "~/code/docs-site", defaultBranch: "main", pinned: false, archived: false, createdAt: iso(8000), updatedAt: iso(120) },
];
const demoWorktrees = new Map(projects.map((project) => [project.id, [
  { id: "wt_main", name: "main", branch: "main", isMain: true },
  { id: "wt_2", name: "feature-auth", branch: "worktree/feature-auth", isMain: false },
]]));
const threads: any[] = [
  { id: "thr_d1", projectId: "proj_demo1", worktree: "main", title: "Fix the login button on mobile", gear: "VectoHive", model: "claude-sonnet-4-6", effort: "medium", shieldMode: "Balanced", pinned: true, archived: false, status: "waiting", tokenCount: 118000, tokenBudget: 200000, planChecklist: [], createdAt: iso(300), updatedAt: iso(1) },
  { id: "thr_d2", projectId: "proj_demo1", worktree: "feature-auth", title: "Add refresh-token rotation", gear: "VectoFlow", model: "gemini-2.5-pro", effort: "high", shieldMode: "Guarded", pinned: false, archived: false, status: "running", tokenCount: 44000, tokenBudget: 200000, planChecklist: [], createdAt: iso(200), updatedAt: iso(4) },
  { id: "thr_d3", projectId: "proj_demo2", worktree: "main", title: "Rewrite the install guide", gear: "Quick", model: "claude-sonnet-4-6", effort: "low", shieldMode: "Balanced", pinned: false, archived: false, status: "idle", tokenCount: 9000, tokenBudget: 200000, planChecklist: [], createdAt: iso(2000), updatedAt: iso(180) },
];
const messages: Record<string, any[]> = {
  thr_d1: [
    { id: "m1", role: "user", kind: "chat", content: "The login button is cut off on phones. Fix it, check it in a browser, and keep the change small.", createdAt: iso(40) },
    { id: "m2", role: "assistant", kind: "chat", content: "I split this across three helpers. One edits the button styles, one checks the page at phone width, and one looks for other places the same style is used. I will hold the final patch until you say OK.", createdAt: iso(38) },
    { id: "m3", role: "worker", kind: "worker_trace", content: "builder-1 changed src/login.css (+6 -2)\nRan the style check: clean", meta: { worker: "builder-1" }, createdAt: iso(30) },
    { id: "m4", role: "worker", kind: "worker_trace", content: "ui-check checked 390x844 and 1440x900\nNo horizontal scroll, button fully visible", meta: { worker: "ui-check" }, createdAt: iso(24) },
    { id: "m5", role: "system", kind: "compaction", content: "Auto-compacted at 160000 tokens -> 18000 tokens, active plan preserved", createdAt: iso(20) },
    { id: "m6", role: "assistant", kind: "chat", content: "Everything passes. The change is small and ready for your look.", createdAt: iso(6) },
    { id: "m7", role: "system", kind: "review_checkpoint", content: "Review checkpoint: Login button fix", meta: { triageId: "tri_1", files: [{ path: "src/login.css", added: 6, removed: 2 }, { path: "src/login.test.ts", added: 11, removed: 0 }], proof: "14 of 14 checks passed" }, createdAt: iso(5) },
  ],
  thr_d2: [{ id: "m1", role: "user", kind: "chat", content: "Rotate refresh tokens on every use and keep the old one valid for 30 seconds.", createdAt: iso(60) }, { id: "m2", role: "assistant", kind: "plan", content: "Plan\n1. Read the current token code\n2. Add rotation with a short grace window\n3. Write tests for reuse and expiry", createdAt: iso(58) }],
  thr_d3: [{ id: "m1", role: "user", kind: "chat", content: "Rewrite the install guide for people who have never used a terminal.", createdAt: iso(200) }, { id: "m2", role: "assistant", kind: "chat", content: "Done. The guide now starts with a one-line download and has three screenshots to show where to click.", createdAt: iso(190) }],
};
const triage: any[] = [
  { id: "tri_1", projectId: "proj_demo1", threadId: "thr_d1", title: "Login button fix is ready for your OK", summary: "2 files changed in main · 14 checks passed", bucket: "Needs OK", provider: "claude", worktree: "main", status: "pending", createdAt: iso(5) },
  { id: "tri_2", projectId: "proj_demo1", threadId: "thr_d2", title: "Add refresh-token rotation", summary: "Helper is writing tests", bucket: "Active", provider: "agy", worktree: "feature-auth", status: "running", createdAt: iso(4) },
  { id: "tri_3", projectId: "proj_demo1", threadId: "thr_d2", title: "Look for bugs in the new auth code", summary: "Running locally on a small model", bucket: "Active", provider: "local", worktree: "feature-auth", status: "running", createdAt: iso(3) },
  { id: "tri_4", projectId: "proj_demo2", threadId: "thr_d3", title: "Install guide rewrite", summary: "Reviewed and tested", bucket: "Ready to Ship", provider: "codex", worktree: "main", status: "pending", createdAt: iso(90) },
];
const schedules: any[] = [
  { id: "sch_1", projectId: "proj_demo1", name: "Nightly dependency check", cron: "0 2 * * *", cronTz: "UTC", prompt: "Check for outdated dependencies and list the safe upgrades.", enabled: false, worktree: "main", maxIterations: 10, runCount: 0 },
];
const treeRoot = [
  { name: "src", path: "src", kind: "dir", size: 0 }, { name: "tests", path: "tests", kind: "dir", size: 0 },
  { name: "README.md", path: "README.md", kind: "file", size: 1204 }, { name: "package.json", path: "package.json", kind: "file", size: 612 },
];
const treeKids: Record<string, any[]> = {
  src: [{ name: "login.css", path: "src/login.css", kind: "file", size: 800 }, { name: "login.ts", path: "src/login.ts", kind: "file", size: 1400 }],
  tests: [{ name: "login.test.ts", path: "tests/login.test.ts", kind: "file", size: 900 }],
};
const diff = {
  worktree: "main", base: "HEAD",
  files: [{
    path: "src/login.css", status: "modified", added: 6, removed: 2,
    hunks: [{
      id: "hunk_0", header: "@@ -10,6 +10,10 @@", staged: false,
      patch: "@@ -10,6 +10,10 @@\n .login-button {\n-  width: 420px;\n-  padding: 0 24px;\n+  width: 100%;\n+  max-width: 420px;\n+  padding: 0 16px;\n+  min-height: 44px;\n   border-radius: 8px;\n+  overflow-wrap: anywhere;\n }",
    }],
  }],
};
const artifacts: any[] = [
  { id: "art_1", projectId: "proj_demo1", title: "Login fix notes", kind: "markdown", path: "docs/login-fix.md", content: "# Login fix\n\nThe button now fills its row on phones and stops at 420px on wide screens.\n", createdAt: iso(10) },
  { id: "art_2", projectId: "proj_demo1", title: "Sign-in preview", kind: "html", content: "<body style='font-family:system-ui;padding:16px;background:#fff'><button style='width:100%;max-width:420px;height:44px;border-radius:8px;border:0;background:#111;color:#fff'>Sign in</button></body>", createdAt: iso(9) },
  { id: "art_3", projectId: "proj_demo1", title: "Token rotation flow", kind: "diagram", content: "client -> /refresh -> new token\nold token valid for 30s", createdAt: iso(60) },
];

const comments: any[] = [];
const companion = { on: typeof location !== "undefined" && new URLSearchParams(location.search).get("view") === "companion" };
const voiceCfg: any = { enabled: false, provider: "local_whisper_piper", localVoiceSource: "built_in", localTtsEngine: "kokoro", localOnlyDictation: true, localPackSpeaker: "af_heart", duplex: true, speaker: "af_heart", speed: 1.0, localWhisperUrl: "http://127.0.0.1:8178", localPiperUrl: "http://127.0.0.1:5000", keychainConfigured: { gemini_live: false, openai_realtime: false, xai_realtime: false, local_whisper_piper: true } };
const voiceState: any = { active: false, sessionId: null, sessionState: "idle", activeProjectId: null, lastTranscript: "", lastReply: "", bargeInCount: 0 };
const voiceBridge: any = { transport: "local_whisper_kokoro_pack", ready: true, sampleRate: 24000, detail: "Local speech (demo)" };
const voiceStatus = () => ({ config: voiceCfg, state: voiceState, bridge: voiceBridge });
const demoTranscripts: Record<string, any> = {};
let demoVoiceTurns: any[] = [];
let demoVoiceStartedAt = 0;
const demoRuns: Record<string, any[]> = {
  thr_d1: [{
    id: "run_d1", threadId: "thr_d1", gear: "VectoHive", provider: "claude", model: "claude-sonnet-4-6", status: "completed",
    outputText: "Checked src/login.css, updated max-width and tap height, verified 390x844 and 1440x900.",
    toolEvents: [{ name: "read_file", detail: "src/login.css", status: "done" }, { name: "edit_file", detail: "src/login.css", status: "done" }],
    workerEvents: [{ worker: "builder-1", provider: "claude", worktree: "main", status: "completed", summary: "Updated button layout" }, { worker: "ui-check", provider: "agy", worktree: "main", status: "completed", summary: "Verified 390x844 mobile & 1440x900 desktop" }],
    tokensEstimate: 412, elapsedMs: 1420, finalMessageId: "m6", startedAt: iso(7), finishedAt: iso(6),
  }],
  thr_d2: [{
    id: "run_d2", threadId: "thr_d2", gear: "VectoFlow", provider: "agy", model: "gemini-2.5-pro", status: "running",
    outputText: "Planner mapped token storage in src/auth/refresh.ts. Builder is adding the 30-second grace window...",
    toolEvents: [{ name: "read_file", detail: "src/auth/refresh.ts", status: "done" }, { name: "write_tests", detail: "tests/refresh.test.ts", status: "running" }],
    workerEvents: [{ worker: "planner", provider: "agy", worktree: "feature-auth", status: "completed", summary: "Read token rotation flow" }, { worker: "executor", provider: "claude", worktree: "feature-auth", status: "running", summary: "Implementing rotation + grace window" }],
    tokensEstimate: 184, elapsedMs: 620, finalMessageId: null, startedAt: iso(2),
  }],
};
const demoSteers: Record<string, any[]> = {
  thr_d2: [{ id: "s1", content: "Also keep the old token for 30 seconds", status: "queued", createdAt: iso(1) }],
};
export async function demoApi(method: string, path: string, body: any): Promise<any> {
  await new Promise((r) => setTimeout(r, 30));
  const url = new URL(path, "http://x");
  const p = url.pathname;
  const sp = url.searchParams;
  const m = (re: RegExp) => p.match(re);
  if (method === "GET") {
    if (p === "/api/desktop/capabilities") return { mode: "server", nativeDialog: true, traySupported: true, keepAwakeActive: false, version: "0.1.0" };
    if (p === "/api/companion/status") return { paired: companion.on, activeTokens: companion.on ? 1 : 0, lastPairedAt: companion.on ? now() : null, pairingCodeHint: null };
    if (p === "/api/companion/overview") { if (!companion.on) throw new ApiError("Pair a phone first.", 401, "unauthorized"); return { needsOk: triage.filter((t) => t.bucket === "Needs OK").map((t) => ({ id: t.id, projectId: t.projectId, threadId: t.threadId, title: t.title, summary: t.summary, bucket: t.bucket, status: t.status })), pendingArtifacts: artifacts.filter((a) => (a.status ?? "pending") === "pending").map((a) => ({ id: a.id, title: a.title, kind: a.kind, status: "pending" })), activeThreads: threads.filter((t) => !t.archived).map((t) => ({ id: t.id, title: t.title, gear: t.gear, status: t.status, updatedAt: t.updatedAt })), quotas: { plans: [{ label: "Claude", status: "ok", fiveHourUsedPct: 12 }, { label: "Antigravity", status: "ok", fiveHourUsedPct: 58 }, { label: "Codex", status: "unavailable", fiveHourUsedPct: null }] } }; }
    if (p === "/api/voice/status") return voiceStatus();
    if (p === "/api/voice/voices") {
      const prov = sp.get("provider") || voiceCfg.provider;
      if (prov === "local_whisper_piper") return {
        provider: prov, model: "kokoro", source: "builtin", languages: ["en-US"],
        voices: [{ id: "af_heart", name: "Heart", gender: "", languageCode: "en-US", accent: "", style: "Demo", classic: true }]
      };
      return {
        provider: prov,
        model: prov === "gemini_live" ? "models/gemini-4-live" : prov,
        source: "builtin",
        voices: [{ id: "Kore", name: "Kore", gender: "female", languageCode: "en-US", accent: "General American", style: "Firm, direct", classic: true }, { id: "Puck", name: "Puck", gender: "male", languageCode: "en-US", accent: "General American", style: "Upbeat, energetic", classic: true }, { id: "Charon", name: "Charon", gender: "male", languageCode: "en-US", accent: "General American", style: "Informative, steady", classic: true }],
        languages: ["en-US"],
      };
    }
    if (m(/^\/api\/voice\/sessions\/[^/]+\/transcript$/)) {
      const sid = p.split("/")[4];
      const card = demoTranscripts[sid] ?? { sessionId: sid, startedAt: now(), endedAt: now(), durationSec: 12, summaryTitle: "Voice status check", bullets: ["Reviewed open Needs OK item", "Checked Claude 5h quota pacing"], turns: [{ role: "user", text: "What's waiting?", timestamp: now() }, { role: "assistant", text: "You have 1 Needs OK item and 2 helpers working.", timestamp: now() }] };
      return { transcriptCard: card };
    }
    if (p === "/api/voice/snapshot") return { projects: [{ id: "proj_demo1", name: "northwind-app", activeThreads: 2, needsOkCount: 1, activeWorkersCount: 2, readyToShipCount: 0 }, { id: "proj_demo2", name: "docs-site", activeThreads: 1, needsOkCount: 0, activeWorkersCount: 0, readyToShipCount: 1 }], needsOkCount: 1, activeWorkersCount: 2, readyToShipCount: 1, quotas: { plans: [{ label: "Claude", status: "ok", fiveHourUsedPct: 12 }, { label: "Antigravity", status: "ok", fiveHourUsedPct: 58 }, { label: "Codex", status: "unavailable", fiveHourUsedPct: null }] }, spokenSummary: "You have 2 open projects, 1 Needs OK item waiting for your decision, 2 helpers working, and Claude 5-hour usage is at 12%." };
    if (p === "/api/review/comments") return { comments };
    if (p === "/api/browser/sessions") return { sessions: [] };
    if (p === "/api/health") return { ok: true, version: "0.1.0", testAdapter: true };
    if (p === "/api/system/info") return { os: "windows", arch: "x86_64", totalRamGb: 16, availableRamGb: 8.4, ramHeavyBuildCap: 2, activeHeavyBuilds: 1, cpuCount: 12 };
    if (p === "/api/projects") return { projects };
    if (m(/^\/api\/projects\/[^/]+\/worktrees$/)) return { worktrees: demoWorktrees.get(p.split("/")[3]) ?? [] };
    if (m(/^\/api\/projects\/[^/]+\/files$/)) { const d = sp.get("path") ?? ""; return { worktree: sp.get("worktree"), path: d, entries: d ? (treeKids[d] ?? []) : treeRoot }; }
    if (m(/^\/api\/projects\/[^/]+\/file-content$/)) { const fp = sp.get("path") ?? ""; if (fp.includes(".env")) throw new ApiError("That file is protected.", 403, "forbidden"); return { path: fp, content: fp.endsWith(".css") ? ".login-button {\n  width: 100%;\n  max-width: 420px;\n}\n" : "# northwind-app\n\nSample project used for the demo.\n", binary: false, size: 100, redacted: false }; }
    if (m(/^\/api\/projects\/[^/]+\/diff$/)) return diff;
    if (m(/^\/api\/projects\/[^/]+\/checkpoints$/)) return { checkpoints: [{ id: "ckpt_1", ref: "refs/vectocode/checkpoints/thr_d1/1", sha: "a1b2c3d4", message: "Before the login fix", createdAt: iso(45) }] };
    if (p === "/api/threads") return { threads };
    if (m(/^\/api\/threads\/[^/]+\/runs$/)) { const id = p.split("/")[3]; return { runs: demoRuns[id] ?? [] }; }
    if (m(/^\/api\/threads\/[^/]+\/messages$/)) { const id = p.split("/")[3]; return { messages: messages[id] ?? [], queuedSteers: demoSteers[id] ?? [] }; }
    if (m(/^\/api\/threads\/[^/]+\/context$/)) {
      const id = p.split("/")[3]; const t = threads.find((x) => x.id === id);
      const total = t?.tokenCount ?? 0;
      const rules = Math.min(6200, total), memory = Math.min(3100, total - rules);
      return { threadId: id, model: t?.model, tokenCount: total, tokenBudget: 200000, usageSource: "estimated",
        budgetSource: "app_default", providerContextWindow: null, running: t?.status === "running", lastCompaction: cleanups.get(id) ?? null,
        autoCompact: { enabled: true, windowPercent: 80, windowTokens: null, effectiveCeilingTokens: 160000 },
        breakdown: { rulesTokens: rules, memoryTokens: memory, filesTokens: null, toolsTokens: null, chatTokens: total - rules - memory },
        loadedRules: ["AGENTS.md", ".vectocode/rules/style.md"], envVars: [{ key: "NODE_ENV", layer: "project" }, { key: "API_BASE", layer: "local" }, { key: "LOG_LEVEL", layer: "global" }], shieldMode: t?.shieldMode ?? "Balanced", activeWorktree: t?.worktree ?? "main" };
    }
    if (p === "/api/work/triage") return { items: triage };
    if (p === "/api/hive/leases") return { leases: [{ id: "l1", owner: "builder-1", pathPrefix: "src/auth", worktree: "feature-auth" }, { id: "l2", owner: "ui-check", pathPrefix: "src/login", worktree: "main" }] };
    if (p === "/api/hive/posts") return { posts: [{ seq: 1, author: "coordinator", body: "@builder-1 take src/auth, @ui-check take src/login", createdAt: iso(40) }, { seq: 2, author: "builder-1", body: "Rotation is in. Writing tests now.", createdAt: iso(8) }] };
    if (p === "/api/commands") return { commands: [...PARITY_COMMANDS.map((c) => ({ ...c, source: "builtin" })), { name: "/deploy-check", aliases: [], category: "Custom Commands", args: "", description: "Custom command loaded from .vectocode/commands/deploy-check.md", source: "project_custom", filePath: ".vectocode/commands/deploy-check.md" }] };
    if (p === "/api/mentions") { const s = (sp.get("q") ?? "").toLowerCase(); return { mentions: [{ kind: "file", label: "README.md", value: "@README.md" }, { kind: "file", label: "src/login.css", value: "@src/login.css" }, { kind: "worker", label: "builder-1", value: "@builder-1" }, { kind: "rule", label: "AGENTS.md", value: "@rule:AGENTS.md" }].filter((x) => x.label.toLowerCase().includes(s)) }; }
    if (p === "/api/quota") return { plans: [
      { provider: "claude", label: "Claude", status: "ok", fiveHourUsedPct: 12, fiveHourResetAt: new Date(Date.now() + 3 * 3600e3).toISOString(), weeklyUsedPct: 24, weeklyResetAt: new Date(Date.now() + 4 * 86400e3).toISOString(), pacing: "on_track" },
      { provider: "antigravity", label: "Antigravity", status: "ok", fiveHourUsedPct: 58, fiveHourResetAt: null, weeklyUsedPct: 41, weeklyResetAt: null, pacing: "fast" },
      { provider: "codex", label: "Codex", status: "unavailable", fiveHourUsedPct: null, weeklyUsedPct: null, pacing: "unknown", detail: "Not signed in" },
    ], byok: { todayUsd: null, totalUsd: null }, inference: null };
    if (p === "/api/providers") return { providers: [
      { id: "claude", name: "Claude CLI", kind: "cli_subscription", installed: true, authenticated: true, models: ["claude-sonnet-4-6", "claude-opus-4-6"] },
      { id: "agy", name: "Antigravity CLI", kind: "cli_subscription", installed: true, authenticated: true, models: ["gemini-2.5-pro", "gemini-2.5-flash"] },
      { id: "codex", name: "Codex CLI", kind: "cli_subscription", installed: false, authenticated: false, models: ["gpt-5-codex"] }], localEndpoints: [] };
    if (p === "/api/artifacts") return { artifacts };
    if (p === "/api/schedules") return { schedules };
    if (p === "/api/vault/secrets") return { secrets: [{ name: "OPENAI_API_KEY", scope: "global", projectId: null, set: true, updatedAt: iso(500) }] };
    if (p === "/api/extensions/access") return {
      provider: sp.get("provider") ?? "claude", model: sp.get("model") ?? "claude-sonnet-4-6",
      entries: [], warnings: ["Demo mode. Start the local engine to discover and manage MCP servers."],
    };
    if (p === "/api/extensions/mcp") return { global: { mcpServers: {} }, project: { mcpServers: { github: { command: "npx", args: ["-y", "@modelcontextprotocol/server-github"] } } }, inherited: { claude: [], agy: [], codex: [] } };
    if (p === "/api/extensions/skills") return { skills: [{ name: "release-notes", description: "Turns merged changes into plain release notes.", path: ".vectocode/skills/release-notes/SKILL.md", scope: "project" }] };
    if (p === "/api/extensions/rules") return { rules: [{ source: "AGENTS.md", scope: "project", content: "# Rules\n- Keep answers short.\n- Never touch main directly.\n" }] };
    if (p === "/api/extensions/memory") return { projectId: sp.get("project_id"), content: "Shared notes for this project." };
    if (p === "/api/doctor") return { ok: true, checks: [{ id: "git", label: "Git", status: "pass", detail: "git 2.47" }, { id: "claude", label: "Claude CLI", status: "pass", detail: "signed in" }, { id: "codex", label: "Codex CLI", status: "warn", detail: "not installed" }] };
    if (p === "/api/github/status") return { configured: false, connected: false, login: null, reposCount: 0, repos: [] };
    if (p === "/api/passwords/status") return { unlocked: true, count: 1 };
    if (p === "/api/passwords") return { entries: [{ id: "pw_demo", name: "Local Dev Login", siteUrl: "http://localhost:3000", host: "localhost:3000", username: "dev@example.com", note: null }] };
    if (p === "/api/passwords/match") return { entries: [] };
    if (p === "/api/browser/live/status") return { available: true, running: false, url: null, title: null, canGoBack: false, canGoForward: false };
    if (p === "/api/computer/status") return { available: true, platform: "windows", screenWidth: 1440, screenHeight: 900, note: "Demo mode" };
    if (p === "/api/connectors") return { connectors: [
      { id: "github", name: "GitHub", category: "Workspace", description: "Connect repositories, push branches and create pull requests.", connected: false, status: "disconnected", account: null, detail: "Not signed in", fields: [], actions: [] },
      { id: "mcp_builtin", name: "VectoCode Built-in MCP", category: "Automation", description: "Expose browser, computer use, vault login and connectors to AI helpers.", connected: false, status: "disconnected", account: null, detail: "Ready to register", fields: [], actions: [] },
    ] };
  } else if (method === "POST") {
    if (m(/^\/api\/projects\/[^/]+\/worktrees$/)) {
      const id = p.split("/")[3];
      const worktree = { id: "wt_" + body.name, name: body.name, branch: "worktree/" + body.name, isMain: false };
      const worktrees = demoWorktrees.get(id) ?? [{ id: "wt_main", name: "main", branch: "main", isMain: true }];
      demoWorktrees.set(id, [...worktrees, worktree]);
      return { worktree, hookResults: [] };
    }
    if (p === "/api/system/pick-folder") return { canceled: false, path: "~/code/picked-project" };
    if (p === "/api/desktop/keep-awake") return { enabled: !!body.enabled, applied: true };
    if (p === "/api/companion/pair") { companion.on = true; return { pairingCode: "VC4829", token: "vcc_demo_token_0123456789", expiresAt: new Date(Date.now() + 86400e3).toISOString(), companionUrl: "/?view=companion" }; }
    if (p === "/api/companion/revoke") { const n = companion.on ? 1 : 0; companion.on = false; return { ok: true, revokedCount: n }; }
    if (m(/^\/api\/companion\/triage\/[^/]+\/action$/)) { const it = triage.find((x) => x.id === p.split("/")[4]); if (it) it.bucket = body.action === "approve" ? "Ready to Ship" : "Active"; return { ok: true, item: it }; }
    if (p === "/api/companion/steer") return { ok: true, queued: { id: "s1", threadId: body.threadId, content: body.content, status: "queued" } };
    if (p === "/api/voice/session/start") {
      const sid = "vs_" + Math.random().toString(36).slice(2, 7);
      voiceState.active = true; voiceState.sessionState = "listening"; voiceState.sessionId = sid;
      demoVoiceStartedAt = Date.now(); demoVoiceTurns = [];
      if (body?.threadId && messages[body.threadId]) {
        const tm = new Date().toLocaleTimeString([], { hour: "numeric", minute: "2-digit", hour12: true });
        messages[body.threadId].push({ id: "vd_s_" + sid, threadId: body.threadId, role: "system", kind: "voice_divider", content: `Started voice chat · ${tm}`, meta: { sessionId: sid, phase: "start" }, createdAt: now() });
      }
      return voiceStatus();
    }
    if (p === "/api/voice/session/stop") {
      const sid = voiceState.sessionId ?? "vs_demo";
      const ended = now();
      const dur = Math.max(1, Math.round((Date.now() - (demoVoiceStartedAt || Date.now() - 8000)) / 1000));
      const turns = demoVoiceTurns.length ? demoVoiceTurns : [
        { role: "user", text: "What is waiting for me?", timestamp: ended },
        { role: "assistant", text: "You have 1 Needs OK item waiting in northwind-app and 2 active helpers.", timestamp: ended },
      ];
      const card = {
        sessionId: sid, startedAt: new Date(demoVoiceStartedAt || Date.now() - dur * 1000).toISOString(), endedAt: ended, durationSec: dur,
        summaryTitle: "Voice coordinator check-in",
        bullets: ["Reviewed 1 pending Needs OK item", "Confirmed helper progress across active worktrees"],
        turns,
      };
      demoTranscripts[sid] = card;
      if (body?.threadId && messages[body.threadId]) {
        messages[body.threadId].push({ id: "vt_" + sid, threadId: body.threadId, role: "system", kind: "voice_transcript", content: card.summaryTitle, meta: { transcriptCard: card }, createdAt: ended });
      }
      voiceState.active = false; voiceState.sessionState = "idle";
      return { ...voiceStatus(), transcriptCard: card };
    }
    if (p === "/api/voice/barge-in") { voiceState.bargeInCount++; return voiceStatus(); }
    if (p === "/api/voice/dispatch") {
      const t: string = String(body.transcript ?? "");
      const ts = now();
      if (voiceState.active) demoVoiceTurns.push({ role: "user", text: t, timestamp: ts });
      let res: any;
      if (/push|deploy|publish|merge|delete/i.test(t)) res = { action: "needs_ok_gated", spokenResponse: "Paused for your OK. I created a Needs OK card before any push or deploy.", threadId: body.threadId, triageItem: { id: "tri_v1", bucket: "Needs OK", title: "Voice request needs approval", status: "pending" } };
      else if (/status|waiting|quota|progress/i.test(t)) res = { action: "status_reply", spokenResponse: "You have 1 Needs OK item and 2 helpers working. Claude is at 12 percent.", threadId: null, triageItem: null };
      else res = { action: "thread_dispatched", spokenResponse: "Sent to your chat. I will report back.", threadId: body.threadId ?? "thr_d1", triageItem: null };
      if (voiceState.active) demoVoiceTurns.push({ role: "assistant", text: res.spokenResponse, timestamp: now() });
      return res;
    }
    if (p === "/api/media/extract") return { path: body.path, kind: "video", sizeBytes: 542180400, durationSeconds: 94, extractor: "ffmpeg", keyframes: [{ timestampSec: 0, label: "00:00", path: null }, { timestampSec: 31, label: "00:31", path: null }, { timestampSec: 62, label: "01:02", path: null }], transcriptExcerpt: "", providerRoutingNote: "Sample timestamps. The demo does not read files or contact a model." };
    if (p === "/api/review/comments") { const c = { id: "rc_" + Math.random().toString(36).slice(2, 7), status: "draft", createdAt: now(), updatedAt: now(), ...body }; if (c.targetKind === "artifact_pin" && !c.pinNumber) c.pinNumber = comments.filter((x) => x.artifactId === c.artifactId && x.targetKind === "artifact_pin").length + 1; comments.push(c); return { comment: c }; }
    if (p === "/api/review/comments/send-batch") { const ids: string[] = body.commentIds ?? []; comments.forEach((c) => { if (ids.includes(c.id)) c.status = "sent"; }); const m = { id: "m" + Math.random(), role: "user", kind: "review_feedback", content: "Please address these review notes:\n" + comments.filter((c) => ids.includes(c.id)).map((c) => `- ${c.targetKind === "artifact_pin" ? "Pin #" + c.pinNumber : "Note"}: ${c.body}`).join("\n"), createdAt: now() }; (messages[body.threadId] ??= []).push(m); return { ok: true, sentCount: ids.length, message: m, comments }; }
    if (m(/^\/api\/artifacts\/[^/]+\/decision$/)) { const a: any = artifacts.find((x) => x.id === p.split("/")[3]); if (a) a.status = body.decision; return { artifact: a, decision: { decision: body.decision, note: body.note } }; }
    if (p === "/api/preview/validate-url") { const ok = /^https?:\/\/(localhost|127\.0\.0\.1)/.test(body.url); return { allowed: ok, reason: ok ? "Localhost preview URL permitted." : "That address is not on your allowlist.", normalizedUrl: ok ? body.url : null }; }
    if (p === "/api/artifacts") { const a = { id: "art_" + Math.random().toString(36).slice(2, 6), status: "pending", version: 1, createdAt: now(), ...body }; artifacts.push(a); return { artifact: a }; }
    if (p === "/api/media/inspect") return { path: body.path, name: body.path.split("/").pop(), sizeBytes: 542180400, mime: "video/mp4", kind: "video", localOnlyCap: false, streamUrl: "about:blank", providerRoutingNote: "Sample recording. Open a real project to review a local clip." };
    if (p === "/api/browser/session") return { session: { id: "brw_1", url: body.url, dryRun: true, status: "running" } };
    if (p === "/api/threads") { const t = { id: "thr_" + Math.random().toString(36).slice(2, 7), pinned: false, archived: false, status: "idle", tokenCount: 0, tokenBudget: 200000, planChecklist: [], createdAt: now(), updatedAt: now(), ...body }; threads.unshift(t); messages[t.id] = []; return { thread: t }; }
    if (m(/^\/api\/threads\/[^/]+\/runs\/[^/]+\/cancel$/)) {
      const parts = p.split("/"); const id = parts[3], rid = parts[5];
      const r = (demoRuns[id] ?? []).find((x) => x.id === rid);
      if (r) { r.status = "canceled"; r.finishedAt = now(); }
      const thread = threads.find((t) => t.id === id);
      if (thread && !(demoRuns[id] ?? []).some((run) => run.status === "running")) thread.status = "idle";
      return { ok: true, run: { id: rid, status: "canceled" } };
    }
    if (m(/^\/api\/threads\/[^/]+\/runs$/)) {
      const id = p.split("/")[3]; const list = (messages[id] ??= []);
      const u = { id: "m" + Math.random(), role: "user", kind: "chat", content: body.content, createdAt: now() };
      const a = { id: "m" + Math.random(), role: "assistant", kind: "chat", content: "Got it. Finished in demo streaming mode.", createdAt: now() };
      const run = { id: "run_" + Math.random().toString(36).slice(2, 6), threadId: id, gear: body.gear ?? "Quick", provider: "claude", model: body.model ?? "claude-sonnet-4-6", status: "completed", outputText: "Read workspace files and prepared response.", toolEvents: [{ name: "read_file", detail: "README.md", status: "done" }], workerEvents: [], tokensEstimate: 96, elapsedMs: 180, finalMessageId: a.id, startedAt: now(), finishedAt: now() };
      (demoRuns[id] ??= []).push(run); list.push(u, a);
      return { run, userMessage: u };
    }
    if (p === "/api/hive/runs") {
      const ws = (body.workers ?? []).map((w: any, i: number) => ({ name: w.name, provider: w.provider, folder: w.folder, worktree: "wt-" + w.name, leaseId: "lease_d" + i }));
      triage.unshift({ id: "tri_h" + Math.random().toString(36).slice(2, 5), projectId: body.projectId, threadId: body.threadId, title: body.goal || "VectoHive parallel run", summary: `${ws.length} simulated workers`, bucket: "Ready to Ship", provider: ws[0]?.provider ?? "claude", worktree: ws[0]?.worktree ?? "main", status: "pending", createdAt: now() });
      return { run: { id: "run_hive_" + Math.random().toString(36).slice(2, 5), projectId: body.projectId, threadId: body.threadId, gear: "VectoHive", status: "running", workers: ws } };
    }
    if (m(/^\/api\/threads\/[^/]+\/messages$/)) {
      const id = p.split("/")[3]; const list = (messages[id] ??= []);
      const u = { id: "m" + Math.random(), role: "user", kind: "chat", content: body.content, createdAt: now() };
      const a = { id: "m" + Math.random(), role: "assistant", kind: "chat", content: "Got it. I will work on that and report back here. (Demo reply)", createdAt: now() };
      list.push(u, a); const t = threads.find((x) => x.id === id); if (t) t.updatedAt = now();
      return { userMessage: u, assistantMessage: a, autoCompacted: false, compaction: null, thread: t };
    }
    if (m(/^\/api\/threads\/[^/]+\/steer$/)) {
      const id = p.split("/")[3];
      const mode = String(body.mode ?? "queue");
      const queue = (demoSteers[id] ??= []);
      if (mode === "steer" || mode === "send") {
        let text = String(body.content ?? "").trim();
        if (body.steerId) {
          const idx = queue.findIndex((s) => s.id === body.steerId);
          if (idx < 0) throw new ApiError("Queued note not found.", 404, "not_found");
          text = String(queue.splice(idx, 1)[0].content ?? "").trim();
        }
        if (!text) throw new ApiError("Message is empty.", 400, "empty");
        const runs = (demoRuns[id] ??= []);
        for (const r of runs) {
          if (r.status === "running") { r.status = "canceled"; r.finishedAt = now(); }
        }
        const list = (messages[id] ??= []);
        const u = { id: "m" + Math.random().toString(36).slice(2, 7), role: "user", kind: "chat", content: text, createdAt: now() };
        const a = { id: "m" + Math.random().toString(36).slice(2, 7), role: "assistant", kind: "chat", content: mode === "steer" ? "Pivoted right away in demo mode." : "Sent queued note in demo mode.", createdAt: now() };
        const run = {
          id: "run_" + Math.random().toString(36).slice(2, 6), threadId: id, gear: body.gear ?? "Quick",
          provider: body.provider ?? "claude", model: body.model ?? "claude-sonnet-4-6", status: "completed",
          outputText: a.content, toolEvents: [], workerEvents: [], tokensEstimate: 64, elapsedMs: 120,
          finalMessageId: a.id, startedAt: now(), finishedAt: now(),
        };
        runs.push(run);
        list.push(u, a);
        const th = threads.find((t) => t.id === id);
        if (th) { th.status = "idle"; th.updatedAt = now(); }
        return { ok: true, mode, run, message: u };
      }
      const item = { id: "s" + Math.random().toString(36).slice(2, 7), content: String(body.content ?? ""), status: "queued", createdAt: now() };
      queue.push(item);
      return { queued: item };
    }
    if (m(/^\/api\/threads\/[^/]+\/compact$/)) {
      const id = p.split("/")[3], t = threads.find((x) => x.id === id);
      if (!t || t.status === "running") throw new ApiError("Wait for an idle chat.", 409, "busy");
      const beforeTokens = t.tokenCount ?? 0, afterTokens = Math.min(beforeTokens, 18000);
      const compaction = { id: "c" + Math.random(), reason: "manual", beforeTokens, afterTokens, createdAt: now() };
      const dm = { id: compaction.id, role: "system", kind: "compaction", content: `Compacted from ${beforeTokens} to ${afterTokens} tokens`, createdAt: compaction.createdAt };
      t.tokenCount = afterTokens;
      cleanups.set(id, compaction);
      (messages[id] ??= []).push(dm);
      return { compaction: { ...compaction, dividerMessage: dm }, thread: t };
    }
    if (m(/^\/api\/work\/triage\/[^/]+\/action$/)) {
      const it = triage.find((x) => x.id === p.split("/")[4]);
      if (it) {
        if (body.action === "dismiss") { it.bucket = "Dismissed"; it.status = "dismissed"; }
        else { it.bucket = body.action === "approve" ? "Ready to Ship" : "Active"; it.status = body.action; }
      }
      return { item: it };
    }
    if (p === "/api/commands/execute") {
      const input: string = body.input ?? "";
      if (input.startsWith("!")) return { ok: true, command: "!", kind: "shell", message: `$ ${input.slice(1).trim()}\n(demo shell output)`, uiAction: null };
      if (input.startsWith("/diff")) return { ok: true, command: "/diff", kind: "command_result", message: "Opening changes.", uiAction: { type: "open_tab", tab: "Changes" } };
      if (input.startsWith("/settings")) return { ok: true, command: "/settings", kind: "command_result", message: "Opening settings.", uiAction: { type: "open_view", view: "settings", section: "general" } };
      if (input.startsWith("?")) return { ok: true, command: "?", kind: "command_result", message: "", uiAction: { type: "open_shortcuts" } };
      return { ok: true, command: input.split(" ")[0], kind: "command_result", message: `Ran ${input} (demo).`, uiAction: null, data: {} };
    }
    if (p === "/api/schedules") { const s = { id: "sch_" + Math.random().toString(36).slice(2, 6), enabled: false, runCount: 0, ...body }; schedules.push(s); return { schedule: s }; }
    if (p === "/api/projects") { const pr = { id: "proj_" + Math.random().toString(36).slice(2, 6), name: body.name, path: body.path, defaultBranch: "main", createdAt: now(), updatedAt: now() }; projects.push(pr); return { project: pr }; }
    if (m(/^\/api\/projects\/[^/]+\/checkpoints$/)) return { checkpoint: { id: "ckpt_" + Math.random().toString(36).slice(2, 5), ref: "refs/vectocode/checkpoints/demo/2", message: body.message } };
    if (m(/diff\/(stage|revert)-hunk$/) || m(/rewind$/)) return { ok: true };
    if (m(/setup-scripts\/run$/)) return { ok: true, results: [{ command: "npm ci", exitCode: 0, output: "added 212 packages" }] };
    if (p === "/api/providers/detect-local") return { endpoints: [{ name: "Ollama", url: "http://127.0.0.1:11434", reachable: false, models: [], ramRecommendation: "Up to 4B quantized models recommended on 16 GB RAM" }] };
    if (p === "/api/hooks/test") return { exitCode: 0, blocked: false, stdout: "ok\n", stderr: "" };
    if (p === "/api/vault/secrets") return { secret: { name: body.name, scope: body.scope, projectId: body.projectId, set: true, updatedAt: now() } };
    if (p === "/api/quota/refresh") return demoApi("GET", "/api/quota", undefined);
    if (p === "/api/vault/detect") return { provider: "openai", envVar: "OPENAI_API_KEY" };
    if (m(/^\/api\/connectors\/[^/]+\/connect$/)) return { ok: true, status: "connected", account: "demo", detail: "Connected (demo)" };
    if (p === "/api/passwords") return { entry: { id: "pw_" + Math.random().toString(36).slice(2, 6), ...body } };
    return { ok: true };
  } else if (method === "PATCH") {
    if (m(/^\/api\/review\/comments\/[^/]+$/)) { const c = comments.find((x) => x.id === p.split("/")[4]); Object.assign(c ?? {}, body); return { comment: c }; }
    if (m(/^\/api\/threads\/[^/]+$/)) { const t = threads.find((x) => x.id === p.split("/")[3]); Object.assign(t ?? {}, body); return { thread: t }; }
    if (m(/^\/api\/schedules\/[^/]+$/)) { const s = schedules.find((x) => x.id === p.split("/")[3]); Object.assign(s ?? {}, body); return { schedule: s }; }
    return { ok: true };
  } else if (method === "DELETE") {
    if (m(/^\/api\/threads\/[^/]+\/steer\/[^/]+$/)) {
      const parts = p.split("/");
      const id = parts[3], sid = decodeURIComponent(parts[5] ?? "");
      const queue = demoSteers[id] ?? [];
      const i = queue.findIndex((s) => s.id === sid);
      if (i >= 0) queue.splice(i, 1);
      return { ok: true, deleted: i >= 0 };
    }
    if (/^\/api\/threads\/[^/]+$/.test(p)) {
      const id = p.split("/")[3];
      const i = threads.findIndex(t => t.id === id);
      if (i >= 0) { threads.splice(i, 1); delete messages[id]; delete demoSteers[id]; }
      return {ok:i >= 0, id};
    }
    if (m(/^\/api\/review\/comments\/[^/]+$/)) { const i = comments.findIndex((x) => x.id === p.split("/")[4]); if (i >= 0) comments.splice(i, 1); }
    if (m(/^\/api\/schedules\/[^/]+$/)) { const i = schedules.findIndex((x) => x.id === p.split("/")[3]); if (i >= 0) schedules.splice(i, 1); }
    return { ok: true };
  } else if (method === "PUT") {
    if (p === "/api/voice/config") { Object.assign(voiceCfg, body); return voiceStatus(); }
    return { ok: true };
  }
  throw new ApiError("Not available in demo mode.", 0, "offline");
}






