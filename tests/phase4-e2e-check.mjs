import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { runStandaloneDesktopCheck } from "./standalone-desktop-check.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

function logStep(msg) {
  console.log(`[phase4] ${msg}`);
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
  ];
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  throw new Error("vectocode-server binary not found. Build backend first.");
}

async function waitForHealth(baseUrl, timeoutMs = 15000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`${baseUrl}/api/health`);
      if (res.ok) return;
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`Server did not become healthy at ${baseUrl}`);
}

function startServer(binPath, port, dataDir, pickFolder) {
  return spawn(binPath, [], {
    cwd: ROOT,
    env: {
      ...process.env,
      VECTOCODE_PORT: String(port),
      VECTOCODE_DATA_DIR: dataDir,
      VECTOCODE_TEST_ADAPTER: "1",
      VECTOCODE_TEST_PICK_FOLDER: pickFolder,
    },
    stdio: "ignore",
  });
}

async function stopServer(proc) {
  if (!proc || proc.killed) return;
  proc.kill("SIGTERM");
  await new Promise((resolve) => {
    const t = setTimeout(() => {
      try { proc.kill("SIGKILL"); } catch {}
      resolve();
    }, 3000);
    proc.once("exit", () => {
      clearTimeout(t);
      resolve();
    });
  });
}

async function apiJson(baseUrl, method, route, body, extraHeaders = {}) {
  const res = await fetch(`${baseUrl}${route}`, {
    method,
    headers: {
      ...(body !== undefined ? { "Content-Type": "application/json" } : {}),
      ...extraHeaders,
    },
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

function createTempRepo(tempRoot) {
  const repoDir = path.join(tempRoot, "phase4-repo");
  fs.mkdirSync(repoDir, { recursive: true });
  fs.writeFileSync(path.join(repoDir, "README.md"), "# Phase 4 E2E Repo\n");
  const env = {
    ...process.env,
    GIT_AUTHOR_NAME: "VectoCode Test",
    GIT_AUTHOR_EMAIL: "test@vectocode.local",
    GIT_COMMITTER_NAME: "VectoCode Test",
    GIT_COMMITTER_EMAIL: "test@vectocode.local",
  };
  execFileSync("git", ["init", "-b", "main"], { cwd: repoDir, env, stdio: "pipe" });
  execFileSync("git", ["add", "."], { cwd: repoDir, env, stdio: "pipe" });
  execFileSync("git", ["commit", "-m", "Init"], { cwd: repoDir, env, stdio: "pipe" });
  return repoDir;
}

function walkFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (["node_modules", "target", ".git", "dist", "private", ".vectocode"].includes(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkFiles(full, out);
    else out.push(full);
  }
  return out;
}

function runRepoPublicSafetyAndBrandingScan() {
  logStep("6/6 Running repo-wide public-safety and brand-hygiene scan...");
  const files = [];
  for (const rel of ["README.md", "BRAND.md", "LICENSE", "Cargo.toml", "AGENTS.md"]) {
    const p = path.join(ROOT, rel);
    if (fs.existsSync(p)) files.push(p);
  }
  for (const dir of ["crates", "docs", "tests", path.join("ui", "src")]) {
    walkFiles(path.join(ROOT, dir), files);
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
    {
      name: "Personal email",
      re: /\b(?!git@github\.com\b)[A-Za-z0-9._%+-]+@(?!vectocode\.local\b|example\.com\b|example\.org\b|example\.net\b|users\.noreply\.github\.com\b)[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g,
    },
  ];

  const brandLeakRe = /\b(megabots|vectobots|superbot-rb)\b/i;

  const violations = [];
  for (const file of files) {
    const ext = path.extname(file).toLowerCase();
    if ([".png", ".jpg", ".jpeg", ".webp", ".ico", ".woff2", ".sqlite", ".db"].includes(ext)) continue;
    const text = fs.readFileSync(file, "utf8");
    const rel = path.relative(ROOT, file).replace(/\\/g, "/");
    for (const pat of forbiddenPatterns) {
      const m = text.match(pat.re);
      if (m && m.length > 0) violations.push(`${rel}: ${pat.name} (${m[0]})`);
    }
    // Check brand copy hygiene in public product code, docs, and README/LICENSE
    if (!rel.startsWith("tests/phase4-e2e-check.mjs") && rel !== "AGENTS.md") {
      // The suite table credits one sibling project. Keep checking all other copy,
      // including duplicate mentions, other URLs and the rest of the same row.
      const copy = rel === "README.md" || rel === "BRAND.md"
        ? text.replace(/^\| \[VectoBots\]\(https:\/\/github\.com\/robbendana\/vectobots\) \|/m, "| |")
        : text;
      const bm = copy.match(brandLeakRe);
      if (bm) violations.push(`${rel}: leftover brand token (${bm[0]})`);
    }
  }
  assert.equal(violations.length, 0, `Repo public-safety/branding scan failed:\n${violations.join("\n")}`);
  logStep(`Repo-wide public-safety & brand scan clean across ${files.length} files.`);
}

async function main() {
  const binPath = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-phase4-"));
  const dataDir = path.join(tempRoot, "data");
  fs.mkdirSync(dataDir, { recursive: true });
  const repoDir = createTempRepo(tempRoot);

  let port = await getFreePort();
  let baseUrl = `http://127.0.0.1:${port}`;
  let srv = startServer(binPath, port, dataDir, repoDir);

  try {
    await waitForHealth(baseUrl);
    logStep(`Server healthy on ${baseUrl}`);

    const proj = (await apiJson(baseUrl, "POST", "/api/projects", { name: "phase4-app", path: repoDir })).json.project;
    const thr = (
      await apiJson(baseUrl, "POST", "/api/threads", {
        projectId: proj.id,
        worktree: "main",
        title: "Phase 4 Thread",
        gear: "VectoFlow",
      })
    ).json.thread;

    // 1. /voice off persistence polish
    logStep("1/6 Verifying /voice on -> /voice off persisted enabled=false across restart...");
    await apiJson(baseUrl, "POST", "/api/commands/execute", {
      input: "/voice on",
      projectId: proj.id,
      threadId: thr.id,
      worktree: "main",
    });
    const voiceOff = await apiJson(baseUrl, "POST", "/api/commands/execute", {
      input: "/voice off",
      projectId: proj.id,
      threadId: thr.id,
      worktree: "main",
    });
    assert.equal(voiceOff.status, 200);
    const vsBefore = await apiJson(baseUrl, "GET", "/api/voice/status");
    assert.equal(vsBefore.json.config.enabled, false, "/voice off must set config.enabled=false");

    // 2. Desktop capabilities, pick-folder override, and keep-awake
    logStep("2/6 Testing GET /api/desktop/capabilities, POST /api/system/pick-folder, POST /api/desktop/keep-awake...");
    const caps = await apiJson(baseUrl, "GET", "/api/desktop/capabilities");
    assert.equal(caps.status, 200);
    assert.ok(["desktop", "server"].includes(caps.json.mode));
    assert.equal(typeof caps.json.nativeDialog, "boolean");
    assert.equal(typeof caps.json.keepAwakeActive, "boolean");

    const picked = await apiJson(baseUrl, "POST", "/api/system/pick-folder", { title: "Select repo" });
    assert.equal(picked.status, 200);
    assert.equal(picked.json.canceled, false);
    assert.equal(path.resolve(picked.json.path), path.resolve(repoDir));

    const awakeOn = await apiJson(baseUrl, "POST", "/api/desktop/keep-awake", { enabled: true });
    assert.equal(awakeOn.status, 200);
    assert.equal(awakeOn.json.enabled, true);
    assert.equal(awakeOn.json.applied, true);

    const capsAwake = await apiJson(baseUrl, "GET", "/api/desktop/capabilities");
    assert.equal(capsAwake.json.keepAwakeActive, true);

    await apiJson(baseUrl, "POST", "/api/desktop/keep-awake", { enabled: false });

    // 3. Phone Companion auth rejection (401 without token)
    logStep("3/6 Testing Phone Companion auth enforcement (401 without token)...");
    const initStatus = await apiJson(baseUrl, "GET", "/api/companion/status");
    assert.equal(initStatus.status, 200);
    assert.equal(initStatus.json.paired, false);

    assert.equal((await apiJson(baseUrl, "GET", "/api/companion/overview")).status, 401);
    assert.equal(
      (await apiJson(baseUrl, "POST", "/api/companion/triage/tri_missing/action", { action: "approve" })).status,
      401
    );
    assert.equal(
      (await apiJson(baseUrl, "POST", "/api/companion/steer", { threadId: thr.id, content: "nope" })).status,
      401
    );

    // 4. Pair, verify overview + vault secret exclusion, approve Needs OK, steer, persist across restart
    logStep("4/6 Testing Phone Companion pair, overview, Needs OK approve, and mid-run steer...");
    const secretVal = "vc_companion_secret_112233";
    await apiJson(baseUrl, "POST", "/api/vault/secrets", {
      name: "COMPANION_SECRET_TEST",
      value: secretVal,
      scope: "global",
    });
    // Create a Needs OK triage item via voice dispatch push intent
    const gated = await apiJson(baseUrl, "POST", "/api/voice/dispatch", {
      projectId: proj.id,
      threadId: thr.id,
      transcript: "Push directly to main branch",
      gear: "VectoFlow",
      requireConfirmOnExternal: true,
    });
    assert.equal(gated.json.action, "needs_ok_gated");
    const triageId = gated.json.triageItem.id;

    const pairRes = await apiJson(baseUrl, "POST", "/api/companion/pair", { label: "Test Phone" });
    assert.equal(pairRes.status, 201, `companion/pair failed: ${pairRes.text}`);
    const token = pairRes.json.token;
    assert.ok(pairRes.json.pairingCode && token);

    const pairedStatus = await apiJson(baseUrl, "GET", "/api/companion/status");
    assert.equal(pairedStatus.status, 200);
    assert.equal(pairedStatus.json.paired, true);
    assert.ok(!pairedStatus.text.includes(token), "GET /api/companion/status must never leak token");

    const authHeaders = { Authorization: `Bearer ${token}` };
    const overview = await apiJson(baseUrl, "GET", "/api/companion/overview", undefined, authHeaders);
    assert.equal(overview.status, 200, `companion/overview failed: ${overview.text}`);
    assert.ok(!overview.text.includes(secretVal), "companion/overview leaked vault secret!");
    assert.ok(overview.json.needsOk.some((i) => i.id === triageId), "Needs OK item missing from companion overview");
    assert.ok(overview.json.activeThreads.some((t) => t.id === thr.id), "Thread missing from companion overview");
    assert.ok(Array.isArray(overview.json.quotas?.plans) && overview.json.quotas.plans.length >= 3);

    const approveRes = await apiJson(
      baseUrl,
      "POST",
      `/api/companion/triage/${triageId}/action`,
      { action: "approve", note: "Approved from phone", reviewToken: overview.json.needsOk.find(i => i.id === triageId).reviewToken },
      authHeaders
    );
    assert.equal(approveRes.status, 200, `companion triage approve failed: ${approveRes.text}`);

    const steerRes = await apiJson(
      baseUrl,
      "POST",
      "/api/companion/steer",
      { threadId: thr.id, content: "Focus on unit tests from phone" },
      authHeaders
    );
    assert.ok(steerRes.status === 202 || steerRes.status === 200, `companion steer failed: ${steerRes.text}`);
    const msgs = await apiJson(baseUrl, "GET", `/api/threads/${thr.id}/messages`);
    assert.ok(
      (msgs.json.queuedSteers || []).some((s) => s.content.includes("Focus on unit tests from phone")),
      "Companion steer missing from thread queuedSteers"
    );

    // Restart server to verify /voice off and companion token hash persistence
    await stopServer(srv);
    port = await getFreePort();
    baseUrl = `http://127.0.0.1:${port}`;
    srv = startServer(binPath, port, dataDir, repoDir);
    await waitForHealth(baseUrl);

    const vsAfter = await apiJson(baseUrl, "GET", "/api/voice/status");
    assert.equal(vsAfter.json.config.enabled, false, "/voice off must persist across restart");
    const overviewAfterRestart = await apiJson(baseUrl, "GET", "/api/companion/overview", undefined, authHeaders);
    assert.equal(overviewAfterRestart.status, 200, "Companion token must survive restart");

    // 5. Revoke companion token and confirm 401
    logStep("5/6 Testing POST /api/companion/revoke invalidates token...");
    const revokeRes = await apiJson(baseUrl, "POST", "/api/companion/revoke", {});
    assert.equal(revokeRes.status, 200);
    assert.ok(revokeRes.json.revokedCount >= 1);

    const afterRevoke = await apiJson(baseUrl, "GET", "/api/companion/overview", undefined, authHeaders);
    assert.equal(afterRevoke.status, 401, "Revoked token must return 401");

    // 6. Repo-wide public-safety and brand scan
    runRepoPublicSafetyAndBrandingScan();

    // 7. Standalone single-file desktop binary verification
    logStep("7/7 Verifying standalone single-file vectocode-desktop release binary...");
    const desktopInfo = await runStandaloneDesktopCheck();
    logStep(
      `Standalone desktop verified (${desktopInfo.deskMb} MB, ${desktopInfo.jsCount} JS + ${desktopInfo.cssCount} CSS embedded assets).`
    );

    logStep("ALL 7 PHASE 4 E2E CHECKS PASSED.");
  } finally {
    await stopServer(srv);
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(`[phase4] FAILED: ${err.stack || err.message}`);
  process.exit(1);
});
