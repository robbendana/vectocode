import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

function logStep(msg) {
  console.log(`[parity] ${msg}`);
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      const port = typeof addr === "object" && addr ? addr.port : 0;
      srv.close(() => resolve(port));
    });
  });
}

function findServerBinary() {
  if (process.env.VECTOCODE_SERVER_BIN && fs.existsSync(process.env.VECTOCODE_SERVER_BIN)) {
    return process.env.VECTOCODE_SERVER_BIN;
  }
  const candidates = [
    path.join(ROOT, "target", "debug", "vectocode-server.exe"),
    path.join(ROOT, "target", "debug", "vectocode-server"),
    path.join(ROOT, "target", "x86_64-pc-windows-gnu", "debug", "vectocode-server.exe"),
    path.join(ROOT, "target", "release", "vectocode-server.exe"),
    path.join(ROOT, "target", "release", "vectocode-server"),
    path.join(ROOT, "target", "x86_64-pc-windows-gnu", "release", "vectocode-server.exe"),
  ];
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  throw new Error(
    `vectocode-server binary not found. Checked: ${candidates.join(", ")}. Build backend first.`
  );
}

async function waitForHealth(baseUrl, timeoutMs = 15000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`${baseUrl}/api/health`);
      if (res.ok) {
        const json = await res.json();
        if (json.ok) return json;
      }
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`Server did not become healthy within ${timeoutMs}ms at ${baseUrl}`);
}

function startServer(binPath, port, dataDir, extraEnv = {}) {
  const logs = [];
  const child = spawn(binPath, [], {
    cwd: ROOT,
    env: {
      ...process.env,
      VECTOCODE_PORT: String(port),
      VECTOCODE_DATA_DIR: dataDir,
      VECTOCODE_TEST_ADAPTER: "1",
      ...extraEnv,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout.on("data", (d) => logs.push(d.toString()));
  child.stderr.on("data", (d) => logs.push(d.toString()));
  return { child, logs };
}

async function stopServer(proc) {
  if (!proc || proc.killed) return;
  proc.kill("SIGTERM");
  await new Promise((resolve) => {
    const t = setTimeout(() => {
      try {
        proc.kill("SIGKILL");
      } catch {
        // ignore
      }
      resolve();
    }, 3000);
    proc.once("exit", () => {
      clearTimeout(t);
      resolve();
    });
  });
}

async function apiJson(baseUrl, method, route, body) {
  const res = await fetch(`${baseUrl}${route}`, {
    method,
    headers: body !== undefined ? { "Content-Type": "application/json" } : {},
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {
    json = { raw: text };
  }
  return { status: res.status, ok: res.ok, json, text };
}

function createTempGitRepo(baseDir) {
  const repoDir = path.join(baseDir, "sample-repo");
  fs.mkdirSync(path.join(repoDir, "src"), { recursive: true });
  fs.mkdirSync(path.join(repoDir, ".vectocode", "commands"), { recursive: true });

  fs.writeFileSync(path.join(repoDir, "README.md"), "# Sample Repo\n\nVectoCode parity test.\n");
  fs.writeFileSync(path.join(repoDir, "AGENTS.md"), "# Rules\n- Never skip verification.\n");
  fs.writeFileSync(path.join(repoDir, "src", "index.ts"), "export const hello = () => 'world';\n");
  fs.writeFileSync(path.join(repoDir, ".gitignore"), "ignored-secret.txt\nconfig.local.json\ndist-ignored/\n");
  fs.writeFileSync(path.join(repoDir, ".env.example"), "SAMPLE_VAR=example\n");
  fs.writeFileSync(
    path.join(repoDir, ".vectocode", "commands", "smoke-custom.md"),
    "# Smoke Custom\nCustom verification command for {{args}}.\n"
  );

  const gitEnv = {
    ...process.env,
    GIT_AUTHOR_NAME: "VectoCode Test",
    GIT_AUTHOR_EMAIL: "test@vectocode.local",
    GIT_COMMITTER_NAME: "VectoCode Test",
    GIT_COMMITTER_EMAIL: "test@vectocode.local",
  };
  execFileSync("git", ["init", "-b", "main"], { cwd: repoDir, env: gitEnv, stdio: "pipe" });
  execFileSync("git", ["add", "."], { cwd: repoDir, env: gitEnv, stdio: "pipe" });
  execFileSync("git", ["commit", "-m", "Initial commit"], { cwd: repoDir, env: gitEnv, stdio: "pipe" });

  // Gitignored files created after commit
  fs.writeFileSync(path.join(repoDir, "ignored-secret.txt"), "do-not-mention\n");
  fs.writeFileSync(path.join(repoDir, "config.local.json"), JSON.stringify({ included: true }));

  return repoDir;
}

function walkFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (["node_modules", "target", ".git", "dist", "private"].includes(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkFiles(full, out);
    else out.push(full);
  }
  return out;
}

async function checkUiCoverage(schema) {
  logStep("Checking UI source coverage for settings keys and slash commands...");
  const uiSrcDir = path.join(ROOT, "ui", "src");
  assert.ok(fs.existsSync(uiSrcDir), "ui/src directory must exist");
  const files = walkFiles(uiSrcDir);
  const combined = files.map((f) => fs.readFileSync(f, "utf8")).join("\n");

  assert.ok(combined.includes("data-setting-key"), "ui/src must bind data-setting-key attributes");
  assert.ok(combined.includes("data-command"), "ui/src must bind data-command attributes");

  const missingSettings = [];
  for (const s of schema.settings) {
    const hasExactAttr = combined.includes(`data-setting-key="${s.key}"`) || combined.includes(`data-setting-key='${s.key}'`);
    const hasKeyString = combined.includes(`"${s.key}"`) || combined.includes(`'${s.key}'`);
    if (!hasExactAttr && !hasKeyString) {
      missingSettings.push(s.key);
    }
  }
  assert.equal(
    missingSettings.length,
    0,
    `Missing UI coverage in ui/src for settings keys: ${missingSettings.join(", ")}`
  );

  const missingCommands = [];
  for (const c of schema.slashCommands) {
    const hasCmdAttr = combined.includes(`data-command="${c.name}"`) || combined.includes(`data-command='${c.name}'`);
    const hasCmdString = combined.includes(`"${c.name}"`) || combined.includes(`'${c.name}'`);
    if (!hasCmdAttr && !hasCmdString) {
      missingCommands.push(c.name);
    }
  }
  assert.equal(
    missingCommands.length,
    0,
    `Missing UI coverage in ui/src for slash commands: ${missingCommands.join(", ")}`
  );
  logStep(`UI source coverage passed (${schema.settings.length} settings, ${schema.slashCommands.length} commands).`);
}

function checkPublicSafety() {
  logStep("Running public-safety scan across tracked/source files...");
  let files = [];
  try {
    const listed = execFileSync("git", ["ls-files"], { cwd: ROOT, encoding: "utf8" })
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean);
    files = listed
      .filter((rel) => !rel.startsWith("private/") && !rel.startsWith("ui/dist/"))
      .map((rel) => path.join(ROOT, rel))
      .filter((f) => fs.existsSync(f) && fs.statSync(f).isFile());
  } catch {
    files = [];
  }
  // Also include untracked source files in crates/, docs/, tests/, ui/src/
  for (const dir of ["crates", "docs", "tests", path.join("ui", "src")]) {
    for (const f of walkFiles(path.join(ROOT, dir))) {
      if (!files.includes(f)) files.push(f);
    }
  }

  const forbiddenPatterns = [
    { name: "Windows user path", re: /[A-Za-z]:\\Users\\(?!\.\.\.)[A-Za-z0-9._-]+/gi },
    { name: "Forward-slash Windows user path", re: /[A-Za-z]:\/Users\/(?!\.\.\.)[A-Za-z0-9._-]+/gi },
    { name: "macOS user path", re: /\/Users\/(?!\.\.\.)[A-Za-z0-9._-]+\//g },
    { name: "GitHub PAT", re: /\bghp_[A-Za-z0-9]{20,}\b/g },
    { name: "GitHub fine PAT", re: /\bgithub_pat_[A-Za-z0-9_]{20,}\b/g },
    { name: "Anthropic/OpenAI key", re: /\bsk-(?:ant|proj)-[A-Za-z0-9_-]{20,}\b/g },
    { name: "Google API key", re: /\bAIza[A-Za-z0-9_-]{25,}\b/g },
    { name: "AWS key", re: /\bAKIA[0-9A-Z]{16}\b/g },
    { name: "Personal email", re: /\b(?!git@github\.com\b)[A-Za-z0-9._%+-]+@(?!vectocode\.local\b|example\.com\b|example\.org\b|example\.net\b|users\.noreply\.github\.com\b)[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g },
  ];

  const violations = [];
  for (const file of files) {
    const ext = path.extname(file).toLowerCase();
    if ([".png", ".jpg", ".jpeg", ".webp", ".ico", ".woff2", ".sqlite", ".db"].includes(ext)) continue;
    const text = fs.readFileSync(file, "utf8");
    const rel = path.relative(ROOT, file);
    for (const pat of forbiddenPatterns) {
      const matches = text.match(pat.re);
      if (matches && matches.length > 0) {
        violations.push(`${rel}: ${pat.name} (${matches[0]})`);
      }
    }
  }
  assert.equal(violations.length, 0, `Public-safety scan found leaks:\n${violations.join("\n")}`);
  logStep(`Public-safety scan clean across ${files.length} files.`);
}

async function testTerminalSecretMasking(baseUrl, projectId, secretValue) {
  logStep("Verifying dynamic secret masking on WS /ws/terminal...");
  const wsUrl = baseUrl.replace(/^http/, "ws") + `/ws/terminal?project_id=${encodeURIComponent(projectId)}&worktree=main`;
  const outputChunks = [];
  await new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    const timer = setTimeout(() => {
      try { ws.close(); } catch {}
      resolve();
    }, 3500);

    ws.addEventListener("open", () => {
      ws.send(JSON.stringify({ type: "input", data: `echo MASK_CHECK_${secretValue}\r\n` }));
      setTimeout(() => {
        ws.send(JSON.stringify({ type: "input", data: "exit\r\n" }));
      }, 600);
    });
    ws.addEventListener("message", (ev) => {
      const str = typeof ev.data === "string" ? ev.data : "";
      outputChunks.push(str);
      if (str.includes("MASK_CHECK_")) {
        clearTimeout(timer);
        setTimeout(() => {
          try { ws.close(); } catch {}
          resolve();
        }, 300);
      }
    });
    ws.addEventListener("error", (err) => {
      clearTimeout(timer);
      reject(new Error(`Terminal WebSocket error: ${err.message || "unknown"}`));
    });
  });
  const combined = outputChunks.join("");
  assert.ok(!combined.includes(secretValue), "Terminal WS stream leaked plaintext secret!");
  logStep("Terminal WS stream masked secret cleanly.");
}

async function main() {
  const schema = JSON.parse(fs.readFileSync(path.join(ROOT, "docs", "PARITY-SCHEMA.json"), "utf8"));
  const binPath = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-parity-"));
  const dataDir = path.join(tempRoot, "data");
  fs.mkdirSync(dataDir, { recursive: true });
  const repoDir = createTempGitRepo(tempRoot);

  let port = await getFreePort();
  let baseUrl = `http://127.0.0.1:${port}`;
  let srv = startServer(binPath, port, dataDir);

  try {
    await waitForHealth(baseUrl);
    logStep(`Server healthy on ${baseUrl}`);

    // Register project
    const projRes = await apiJson(baseUrl, "POST", "/api/projects", {
      name: "parity-sample",
      path: repoDir,
    });
    assert.equal(projRes.status, 201, `Create project failed: ${projRes.text}`);
    const projectId = projRes.json.project.id;

    // 1. Settings schema, precedence, validation, persistence
    logStep("1/7 Checking Settings schema, precedence, validation, and restart persistence...");
    const schemaRes = await apiJson(baseUrl, "GET", "/api/settings/schema");
    assert.equal(schemaRes.status, 200, "GET /api/settings/schema failed");
    const backendKeys = new Set((schemaRes.json.settings || []).map((s) => s.key));
    for (const s of schema.settings) {
      assert.ok(backendKeys.has(s.key), `Backend schema missing key: ${s.key}`);
    }

    const zeroRes = await apiJson(baseUrl, "PUT", "/api/settings/global", {
      values: { cleanupPeriodDays: 0 },
    });
    assert.equal(zeroRes.status, 400, "cleanupPeriodDays=0 MUST be rejected with HTTP 400");

    assert.equal(
      (
        await apiJson(baseUrl, "PUT", "/api/settings/global", {
          values: {
            model: "claude-opus-4-6",
            cleanupPeriodDays: 45,
            "permissions.allow": ["Bash(git status)"],
            env: { GLOBAL_VAR: "g1", OVERRIDE_VAR: "from_global" },
          },
        })
      ).status,
      200
    );
    assert.equal(
      (
        await apiJson(baseUrl, "PUT", "/api/settings/project", {
          projectId,
          values: {
            "permissions.allow": ["Bash(cargo test *)"],
            "permissions.deny": ["Bash(curl *)"],
            env: { PROJECT_VAR: "p1", OVERRIDE_VAR: "from_project" },
            worktreeInclude: [".env.example", "config.local.json"],
            "hooks.WorktreeCreate": [
              process.platform === "win32"
                ? "echo %PROJECT_VAR%>.wc-ran.txt"
                : 'printf "%s" "$PROJECT_VAR" > .wc-ran.txt',
            ],
            "hooks.Setup": [
              process.platform === "win32"
                ? "echo %OVERRIDE_VAR%>.setup-ran.txt"
                : 'printf "%s" "$OVERRIDE_VAR" > .setup-ran.txt',
            ],
          },
        })
      ).status,
      200
    );
    assert.equal(
      (
        await apiJson(baseUrl, "PUT", "/api/settings/local", {
          projectId,
          values: {
            effort: "high",
            "permissions.allow": ["Bash(git status)", "Bash(npm test)"],
            env: { OVERRIDE_VAR: "from_local" },
          },
        })
      ).status,
      200
    );

    const effRes = await apiJson(baseUrl, "GET", `/api/settings?project_id=${projectId}`);
    assert.equal(effRes.status, 200);
    const eff = effRes.json.effective;
    assert.equal(eff.model, "claude-opus-4-6");
    assert.equal(eff.cleanupPeriodDays, 45);
    assert.equal(eff.effort, "high");
    assert.equal(effRes.json.provenance.model, "global");
    assert.equal(effRes.json.provenance.effort, "local");
    assert.equal(eff.env.GLOBAL_VAR, "g1");
    assert.equal(eff.env.PROJECT_VAR, "p1");
    assert.equal(eff.env.OVERRIDE_VAR, "from_local");
    const allowList = eff.permissions.allow;
    assert.ok(allowList.includes("Bash(git status)"));
    assert.ok(allowList.includes("Bash(cargo test *)"));
    assert.ok(allowList.includes("Bash(npm test)"));
    assert.equal(
      allowList.filter((x) => x === "Bash(git status)").length,
      1,
      "permissions.allow must deduplicate across layers"
    );
    assert.ok(eff.permissions.deny.includes("Bash(curl *)"));

    // Create thread & triage item before restart
    const thrRes = await apiJson(baseUrl, "POST", "/api/threads", {
      projectId,
      worktree: "main",
      title: "Parity Thread",
      gear: "Quick",
    });
    assert.equal(thrRes.status, 201);
    const threadId = thrRes.json.thread.id;

    // Restart server to prove persistence
    logStep("Restarting vectocode-server to verify persistence...");
    await stopServer(srv.child);
    port = await getFreePort();
    baseUrl = `http://127.0.0.1:${port}`;
    srv = startServer(binPath, port, dataDir);
    await waitForHealth(baseUrl);

    const afterRestart = await apiJson(baseUrl, "GET", `/api/settings?project_id=${projectId}`);
    assert.equal(afterRestart.status, 200);
    assert.equal(afterRestart.json.effective.cleanupPeriodDays, 45);
    assert.equal(afterRestart.json.effective.effort, "high");
    assert.equal(afterRestart.json.effective.env.OVERRIDE_VAR, "from_local");

    // 2. All 15 slash commands + aliases + custom .vectocode/commands/*.md + !cmd + @file + steer
    logStep("2/7 Executing all 15 slash commands, aliases, custom commands, !cmd, @file, and mid-run steer...");
    const cmdListRes = await apiJson(baseUrl, "GET", `/api/commands?project_id=${projectId}`);
    assert.equal(cmdListRes.status, 200);
    const registeredNames = new Set((cmdListRes.json.commands || []).map((c) => c.name));
    assert.equal(schema.slashCommands.length, 15);
    assert.equal(cmdListRes.json.commands.filter((c) => c.source === "builtin").length, 15);
    const catalog = schema.slashCommands.flatMap((c) => [c.name, ...c.aliases]);
    assert.equal(catalog.length, new Set(catalog).size, "Built-in names and aliases must be unique");
    for (const c of schema.slashCommands) {
      assert.ok(registeredNames.has(c.name), `Command registry missing ${c.name}`);
    }
    assert.ok(registeredNames.has("/smoke-custom"), "Custom command /smoke-custom not discovered");

    const sampleArgs = new Map([
      ["/hive", "build verification check"],
      ["/plan", "verify settings flow"],
      ["/goal", "complete parity checks"],
      ["/boost", "audit diff paths"],
      ["/grill", "voice command center"],
      ["/compact", "keep rules"],
      ["/autocompact", "50"],
      ["/resume", threadId],
      ["/rename", "Parity Renamed"],
      ["/memory", "Always run GNU toolchain on Windows."],
      ["/learn", "Prefer plain English"],
      ["/shield", "Balanced"],
      ["/model", "claude-sonnet-4-6"],
      ["/effort", "high"],
      ["/voice", "off"],
      ["/browser", "http://127.0.0.1:4177"],
      ["/schedule", "list"],
      ["/loop", "5m check health"],
      ["/settings", "hooks"],
    ]);

    const invocations = [];
    for (const c of [...schema.slashCommands,...schema.compatibilityActions]) {
      const arg = sampleArgs.get(c.name) || "";
      invocations.push(arg ? `${c.name} ${arg}` : c.name);
      for (const alias of c.aliases || []) {
        invocations.push(arg ? `${alias} ${arg}` : alias);
      }
    }
    invocations.push("/smoke-custom hello");

    for (const input of invocations) {
      const res = await apiJson(baseUrl, "POST", "/api/commands/execute", {
        input,
        projectId,
        threadId,
        worktree: "main",
      });
      assert.equal(res.status, 200, `Command "${input}" failed with ${res.status}: ${res.text}`);
      assert.equal(res.json.ok, true, `Command "${input}" returned ok=false: ${res.text}`);
      assert.ok(res.json.message && res.json.message.trim().length > 0, `Command "${input}" empty message`);
      assert.ok(
        !/not implemented|todo|stub/i.test(res.json.message),
        `Command "${input}" returned stub message: ${res.json.message}`
      );
    }

    // The catalog exercise includes /fleet. Restore single-model chat before
    // testing plain messages. A Fleet chat requires an approved team.
    const single = await apiJson(baseUrl, "POST", "/api/commands/execute", {
      input: "/spark", projectId, threadId, worktree: "main",
    });
    assert.equal(single.status, 200);
    assert.equal(single.json.ok, true);

    // !cmd direct worktree execution
    const bangRes = await apiJson(baseUrl, "POST", "/api/commands/execute", {
      input: "!echo bang_exec_ok",
      projectId,
      threadId,
      worktree: "main",
    });
    assert.equal(bangRes.status, 200);
    assert.ok(bangRes.json.message.includes("bang_exec_ok"), `!cmd output missing expected text: ${bangRes.text}`);

    // @file gitignore filtering
    const mentionRes = await apiJson(baseUrl, "GET", `/api/mentions?project_id=${projectId}&worktree=main`);
    assert.equal(mentionRes.status, 200);
    const mentionLabels = (mentionRes.json.mentions || []).map((m) => m.label);
    assert.ok(mentionLabels.some((l) => l.includes("README.md")), "Mentions should include README.md");
    assert.ok(
      !mentionLabels.some((l) => l.includes("ignored-secret.txt")),
      "Mentions must filter out gitignored ignored-secret.txt"
    );

    // Mid-run message queueing
    const steerRes = await apiJson(baseUrl, "POST", `/api/threads/${threadId}/steer`, {
      content: "Keep API backward compatible",
    });
    assert.ok(steerRes.status === 202 || steerRes.status === 200, `Steer failed: ${steerRes.text}`);
    const msgsAfterSteer = await apiJson(baseUrl, "GET", `/api/threads/${threadId}/messages`);
    assert.ok(
      (msgsAfterSteer.json.queuedSteers || []).some((s) => s.content.includes("Keep API backward compatible")),
      "Queued steer message missing from thread messages response"
    );

    // 3. Auto-compacting + restart persistence + state preservation
    logStep("3/7 Verifying /autocompact trigger, state preservation, and restart persistence...");
    // Modify a tracked file so compaction preserves modified files
    fs.writeFileSync(path.join(repoDir, "src", "index.ts"), "export const hello = () => 'modified';\n");
    const sendHighTokenMsg = await apiJson(baseUrl, "POST", `/api/threads/${threadId}/messages`, {
      content: "Analyze architecture and preserve plan checklist",
      simulateTokens: 130000,
    });
    assert.equal(sendHighTokenMsg.status, 200, `Message post failed: ${sendHighTokenMsg.text}`);
    assert.equal(sendHighTokenMsg.json.autoCompacted, true, "Expected autoCompacted=true above 50% ceiling");
    assert.ok(sendHighTokenMsg.json.compaction, "Compaction object missing");
    assert.ok(
      sendHighTokenMsg.json.compaction.afterTokens < sendHighTokenMsg.json.compaction.beforeTokens,
      "Compaction must reduce token count"
    );
    assert.ok(
      Array.isArray(sendHighTokenMsg.json.compaction.preservedRules) &&
        sendHighTokenMsg.json.compaction.preservedRules.some((r) => r.includes("Never skip verification")),
      `Compaction must preserve active rules, got: ${JSON.stringify(sendHighTokenMsg.json.compaction.preservedRules)}`
    );
    assert.ok(
      Array.isArray(sendHighTokenMsg.json.compaction.preservedFiles) &&
        sendHighTokenMsg.json.compaction.preservedFiles.some((f) => f.includes("src/index.ts")),
      `Compaction must preserve modified files, got: ${JSON.stringify(sendHighTokenMsg.json.compaction.preservedFiles)}`
    );
    assert.ok(
      Array.isArray(sendHighTokenMsg.json.compaction.preservedPlan) &&
        sendHighTokenMsg.json.compaction.preservedPlan.length > 0,
      "Compaction must preserve active plan checklist"
    );

    // Restart and confirm compaction divider & autocompact threshold persisted
    await stopServer(srv.child);
    port = await getFreePort();
    baseUrl = `http://127.0.0.1:${port}`;
    srv = startServer(binPath, port, dataDir);
    await waitForHealth(baseUrl);

    const ctxAfterRestart = await apiJson(baseUrl, "GET", `/api/threads/${threadId}/context`);
    assert.equal(ctxAfterRestart.status, 200);
    assert.equal(ctxAfterRestart.json.autoCompact.windowPercent, 50, "autoCompact.windowPercent must persist");
    const msgsAfterRestart = await apiJson(baseUrl, "GET", `/api/threads/${threadId}/messages`);
    assert.ok(
      (msgsAfterRestart.json.messages || []).some((m) => m.kind === "compaction"),
      "Compaction divider message must persist across restart"
    );

    // 4. Worktree creation + .worktreeinclude + env vars + hooks
    logStep("4/7 Verifying worktree creation, .worktreeinclude, env vars, and Setup/WorktreeCreate hooks...");
    const wtRes = await apiJson(baseUrl, "POST", `/api/projects/${projectId}/worktrees`, {
      name: "wt-verify",
      baseBranch: "main",
      runSetup: true,
    });
    assert.equal(wtRes.status, 201, `Worktree creation failed: ${wtRes.text}`);
    const wtPath = wtRes.json.worktree.path;
    assert.ok(fs.existsSync(path.join(wtPath, "config.local.json")), ".worktreeinclude failed to copy config.local.json");
    assert.ok(
      fs.existsSync(path.join(wtPath, ".wc-ran.txt")),
      `.wc-ran.txt missing; hookResults=${JSON.stringify(wtRes.json.hookResults)}`
    );
    assert.equal(
      fs.readFileSync(path.join(wtPath, ".wc-ran.txt"), "utf8").trim(),
      "p1",
      "WorktreeCreate hook did not receive PROJECT_VAR env"
    );
    assert.equal(
      fs.readFileSync(path.join(wtPath, ".setup-ran.txt"), "utf8").trim(),
      "from_local",
      "Setup hook did not receive overridden local env"
    );

    // 5. Vault + Dynamic secret masking
    logStep("5/7 Verifying OS Vault safety and dynamic secret masking...");
    const secretVal = "vc_test_secret_987654321";
    const secCreate = await apiJson(baseUrl, "POST", "/api/vault/secrets", {
      name: "PARITY_TEST_SECRET",
      value: secretVal,
      scope: "global",
    });
    assert.ok(secCreate.status === 201 || secCreate.status === 200, `Vault store failed: ${secCreate.text}`);
    assert.ok(!secCreate.text.includes(secretVal), "Vault POST response leaked secret value");

    const secList = await apiJson(baseUrl, "GET", "/api/vault/secrets");
    assert.equal(secList.status, 200);
    assert.ok(!secList.text.includes(secretVal), "Vault GET response leaked secret value");
    assert.ok(
      (secList.json.secrets || []).some((s) => s.name === "PARITY_TEST_SECRET" && s.set === true),
      "Vault GET missing PARITY_TEST_SECRET"
    );

    const maskPrev = await apiJson(baseUrl, "POST", "/api/vault/mask-preview", {
      text: `Authorization: Bearer ${secretVal}`,
    });
    assert.equal(maskPrev.status, 200);
    assert.ok(!maskPrev.text.includes(secretVal), "mask-preview leaked secret");
    assert.ok(maskPrev.json.masked.includes("***"), "mask-preview did not insert ***");

    // Masking in diff
    fs.writeFileSync(path.join(wtPath, "README.md"), `# Sample Repo\nLEAK=${secretVal}\n`);
    const diffRes = await apiJson(baseUrl, "GET", `/api/projects/${projectId}/diff?worktree=wt-verify`);
    assert.equal(diffRes.status, 200);
    assert.ok(!diffRes.text.includes(secretVal), "Diff API leaked secret value!");

    // A stale chat cannot run a shell command in a different checkout.
    const stale = await apiJson(baseUrl, "POST", "/api/commands/execute", {
      input: "!echo stale_target", projectId, threadId, worktree: "wt-verify",
    });
    assert.equal(stale.status, 400);
    assert.match(stale.json.error, /worktree changed/i);

    const isolated = await apiJson(baseUrl, "POST", "/api/threads", {
      projectId, worktree: "wt-verify", title: "Masking in isolated worktree",
    });
    assert.equal(isolated.status, 201);
    const bangLeakRes = await apiJson(baseUrl, "POST", "/api/commands/execute", {
      input: `!echo ${secretVal}`,
      projectId,
      threadId: isolated.json.thread.id,
      worktree: "wt-verify",
    });
    assert.equal(bangLeakRes.status, 200);
    assert.equal(bangLeakRes.json.data.exitCode, 0);
    assert.ok(bangLeakRes.json.message.includes("***"), "The shell did not mask its output");
    assert.ok(bangLeakRes.json.data.stdout.includes("***"), "The shell did not mask stdout");
    assert.ok(!bangLeakRes.text.includes(secretVal), "The shell response leaked its input");
    assert.ok(!bangLeakRes.json.message.includes(secretVal), `!cmd message leaked secret value: ${bangLeakRes.json.message}`);
    assert.ok(
      !JSON.stringify(bangLeakRes.json.data || {}).includes(secretVal),
      "!cmd data leaked secret value!"
    );

    // Masking in live PTY WebSocket
    await testTerminalSecretMasking(baseUrl, projectId, secretVal);

    // 6. Quota 3-plan check
    logStep("6/7 Verifying /api/quota 3-plan status...");
    const quotaRes = await apiJson(baseUrl, "GET", "/api/quota");
    assert.equal(quotaRes.status, 200);
    const planIds = new Set((quotaRes.json.plans || []).map((p) => p.provider));
    for (const p of ["claude", "antigravity", "codex"]) {
      assert.ok(planIds.has(p), `/api/quota missing plan ${p}`);
    }

    // 7. UI coverage + Public-safety scan
    if (!process.argv.includes("--skip-ui")) {
      await checkUiCoverage(schema);
    } else {
      logStep("Skipping UI source coverage check (--skip-ui passed).");
    }
    checkPublicSafety();

    logStep("ALL 7 PARITY CHECKS PASSED.");
  } finally {
    await stopServer(srv.child);
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(`[parity] FAILED: ${err.stack || err.message}`);
  process.exit(1);
});
