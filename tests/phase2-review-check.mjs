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
  console.log(`[phase2] ${msg}`);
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

function startServer(binPath, port, dataDir) {
  const child = spawn(binPath, [], {
    cwd: ROOT,
    env: {
      ...process.env,
      VECTOCODE_PORT: String(port),
      VECTOCODE_DATA_DIR: dataDir,
      VECTOCODE_TEST_ADAPTER: "1",
    },
    stdio: "ignore",
  });
  return child;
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
  return { status: res.status, ok: res.ok, json, text, headers: res.headers };
}

function createTempRepo(tempRoot) {
  const repoDir = path.join(tempRoot, "phase2-repo");
  fs.mkdirSync(path.join(repoDir, "src"), { recursive: true });
  fs.mkdirSync(path.join(repoDir, "assets"), { recursive: true });
  fs.writeFileSync(path.join(repoDir, "README.md"), "# Phase 2 Review Repo\n");
  fs.writeFileSync(path.join(repoDir, "src", "app.ts"), "export const title = 'old';\n");
  fs.writeFileSync(path.join(repoDir, ".env"), "LOCAL_SECRET=should_never_stream\n");
  fs.writeFileSync(path.join(repoDir, "assets", "demo.mp4"), Buffer.from("0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
  fs.writeFileSync(path.join(repoDir, "assets", "notes.md"), "# Walkthrough Notes\nLine two.\n");

  const env = {
    ...process.env,
    GIT_AUTHOR_NAME: "VectoCode Test",
    GIT_AUTHOR_EMAIL: "test@vectocode.local",
    GIT_COMMITTER_NAME: "VectoCode Test",
    GIT_COMMITTER_EMAIL: "test@vectocode.local",
  };
  execFileSync("git", ["init", "-b", "main"], { cwd: repoDir, env, stdio: "pipe" });
  execFileSync("git", ["add", "README.md", "src/app.ts", "assets/notes.md"], { cwd: repoDir, env, stdio: "pipe" });
  execFileSync("git", ["commit", "-m", "Initial commit"], { cwd: repoDir, env, stdio: "pipe" });
  fs.writeFileSync(path.join(repoDir, "src", "app.ts"), "export const title = 'updated';\n");
  return repoDir;
}

async function main() {
  const binPath = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-phase2-"));
  const dataDir = path.join(tempRoot, "data");
  fs.mkdirSync(dataDir, { recursive: true });
  const repoDir = createTempRepo(tempRoot);

  let port = await getFreePort();
  let baseUrl = `http://127.0.0.1:${port}`;
  let srv = startServer(binPath, port, dataDir);
  let wsEvents = null;

  try {
    await waitForHealth(baseUrl);
    logStep(`Server healthy on ${baseUrl}`);

    // Connect /ws/events to observe review.batch_sent and artifact.updated
    const receivedEvents = [];
    wsEvents = new WebSocket(baseUrl.replace(/^http/, "ws") + "/ws/events");
    await new Promise((resolve, reject) => {
      wsEvents.addEventListener("open", resolve, { once: true });
      wsEvents.addEventListener("error", reject, { once: true });
    });
    wsEvents.addEventListener("message", (ev) => {
      try {
        receivedEvents.push(JSON.parse(ev.data));
      } catch {
        // ignore
      }
    });

    // Seed project, thread, secret, and HTML artifact
    const projRes = await apiJson(baseUrl, "POST", "/api/projects", {
      name: "phase2-review-app",
      path: repoDir,
    });
    assert.equal(projRes.status, 201, `Create project failed: ${projRes.text}`);
    const projectId = projRes.json.project.id;

    const thrRes = await apiJson(baseUrl, "POST", "/api/threads", {
      projectId,
      worktree: "main",
      title: "Interactive Review Thread",
      gear: "VectoFlow",
    });
    assert.equal(thrRes.status, 201);
    const threadId = thrRes.json.thread.id;

    const secretVal = "vc_phase2_raw_secret_778899";
    const secRes = await apiJson(baseUrl, "POST", "/api/vault/secrets", {
      name: "PHASE2_HTML_SECRET",
      value: secretVal,
      scope: "global",
    });
    assert.ok(secRes.status === 201 || secRes.status === 200);

    const artRes = await apiJson(baseUrl, "POST", "/api/artifacts", {
      projectId,
      threadId,
      title: "Landing Preview",
      kind: "html",
      content: `<!doctype html><html><body><h1>VectoCode Preview</h1><p>${secretVal}</p></body></html>`,
    });
    assert.equal(artRes.status, 201, `Create artifact failed: ${artRes.text}`);
    const artifactId = artRes.json.artifact.id;
    assert.equal(artRes.json.artifact.status || "pending", "pending");

    // 1. Review comments CRUD across all 4 target kinds
    logStep("1/6 Creating thread_quote, file_selection, diff_hunk, and numbered artifact_pin comments...");
    const quoteRes = await apiJson(baseUrl, "POST", "/api/review/comments", {
      projectId,
      threadId,
      targetKind: "thread_quote",
      quoteText: "Check contrast ratio",
      body: "Use higher contrast neutral slate",
      status: "draft",
    });
    assert.equal(quoteRes.status, 201, `thread_quote create failed: ${quoteRes.text}`);

    const fileRes = await apiJson(baseUrl, "POST", "/api/review/comments", {
      projectId,
      threadId,
      targetKind: "file_selection",
      filePath: "src/app.ts",
      lineStart: 1,
      lineEnd: 1,
      quoteText: "export const title = 'updated';",
      body: "Rename to appTitle",
      status: "draft",
    });
    assert.equal(fileRes.status, 201, `file_selection create failed: ${fileRes.text}`);

    const diffRes = await apiJson(baseUrl, "POST", "/api/review/comments", {
      projectId,
      threadId,
      targetKind: "diff_hunk",
      filePath: "src/app.ts",
      hunkId: "hunk_0",
      lineStart: 1,
      body: "Confirm export break isn't used elsewhere",
      status: "draft",
    });
    assert.equal(diffRes.status, 201, `diff_hunk create failed: ${diffRes.text}`);

    const pin1Res = await apiJson(baseUrl, "POST", "/api/review/comments", {
      projectId,
      threadId,
      targetKind: "artifact_pin",
      artifactId,
      xPct: 35.5,
      yPct: 22.0,
      viewport: "desktop",
      version: 1,
      body: "Tighten hero headline spacing",
      status: "draft",
    });
    assert.equal(pin1Res.status, 201, `pin1 create failed: ${pin1Res.text}`);
    assert.equal(pin1Res.json.comment.pinNumber, 1, "First pin must receive pinNumber=1");

    const pin2Res = await apiJson(baseUrl, "POST", "/api/review/comments", {
      projectId,
      threadId,
      targetKind: "artifact_pin",
      artifactId,
      xPct: 68.0,
      yPct: 74.2,
      viewport: "phone",
      version: 1,
      body: "Increase CTA tap target on mobile",
      status: "draft",
    });
    assert.equal(pin2Res.status, 201, `pin2 create failed: ${pin2Res.text}`);
    assert.equal(pin2Res.json.comment.pinNumber, 2, "Second pin must receive pinNumber=2");

    // Create + patch + delete a disposable draft comment
    const tempCommentRes = await apiJson(baseUrl, "POST", "/api/review/comments", {
      projectId,
      threadId,
      targetKind: "thread_quote",
      quoteText: "temp",
      body: "initial",
      status: "draft",
    });
    assert.equal(tempCommentRes.status, 201);
    const tempId = tempCommentRes.json.comment.id;
    const patchRes = await apiJson(baseUrl, "PATCH", `/api/review/comments/${tempId}`, {
      body: "edited note",
    });
    assert.equal(patchRes.status, 200);
    assert.equal(patchRes.json.comment.body, "edited note");
    const delRes = await apiJson(baseUrl, "DELETE", `/api/review/comments/${tempId}`);
    assert.equal(delRes.status, 200);

    // Restart server to verify review comments persistence
    logStep("Restarting server to verify Phase 2 review draft persistence...");
    wsEvents.close();
    await stopServer(srv);
    port = await getFreePort();
    baseUrl = `http://127.0.0.1:${port}`;
    srv = startServer(binPath, port, dataDir);
    await waitForHealth(baseUrl);

    wsEvents = new WebSocket(baseUrl.replace(/^http/, "ws") + "/ws/events");
    await new Promise((resolve, reject) => {
      wsEvents.addEventListener("open", resolve, { once: true });
      wsEvents.addEventListener("error", reject, { once: true });
    });
    wsEvents.addEventListener("message", (ev) => {
      try {
        receivedEvents.push(JSON.parse(ev.data));
      } catch {
        // ignore
      }
    });

    const listAfterRestart = await apiJson(
      baseUrl,
      "GET",
      `/api/review/comments?project_id=${projectId}&status=draft`
    );
    assert.equal(listAfterRestart.status, 200);
    assert.equal(listAfterRestart.json.comments.length, 5, "All 5 draft comments must survive restart");

    // 2. Send batch to thread
    logStep("2/6 Testing POST /api/review/comments/send-batch...");
    const commentIds = listAfterRestart.json.comments.map((c) => c.id);
    const batchRes = await apiJson(baseUrl, "POST", "/api/review/comments/send-batch", {
      threadId,
      commentIds,
      intro: "Review batch feedback:",
    });
    assert.equal(batchRes.status, 200, `send-batch failed: ${batchRes.text}`);
    assert.equal(batchRes.json.ok, true);
    assert.equal(batchRes.json.sentCount, 5);
    assert.ok(batchRes.json.message.content.includes("Tighten hero headline spacing"));
    assert.ok(batchRes.json.message.content.includes("Increase CTA tap target on mobile"));

    const msgsRes = await apiJson(baseUrl, "GET", `/api/threads/${threadId}/messages`);
    assert.equal(msgsRes.status, 200);
    assert.ok(
      msgsRes.json.messages.some((m) => m.id === batchRes.json.message.id),
      "Batch feedback message must appear in thread messages"
    );

    // 3. Artifact decisions: changes_requested (note required), rejected, approved
    logStep("3/6 Testing POST /api/artifacts/:id/decision...");
    const emptyChangesRes = await apiJson(baseUrl, "POST", `/api/artifacts/${artifactId}/decision`, {
      expectedVersion: 1,
      decision: "changes_requested",
      note: "",
      threadId,
    });
    assert.equal(emptyChangesRes.status, 400, "changes_requested without note must return 400");

    const changesRes = await apiJson(baseUrl, "POST", `/api/artifacts/${artifactId}/decision`, {
      expectedVersion: 1,
      decision: "changes_requested",
      note: "Apply pin #1 and #2 fixes",
      threadId,
    });
    assert.equal(changesRes.status, 200, `decision changes_requested failed: ${changesRes.text}`);
    assert.equal(changesRes.json.artifact.status, "changes_requested");

    const approveRes = await apiJson(baseUrl, "POST", `/api/artifacts/${artifactId}/decision`, {
      expectedVersion: 1,
      decision: "approved",
      note: "Looks crisp on desktop and phone",
      threadId,
    });
    assert.equal(approveRes.status, 200, `decision approved failed: ${approveRes.text}`);
    assert.equal(approveRes.json.artifact.status, "approved");

    // Verify WS events fired
    await new Promise((r) => setTimeout(r, 250));
    assert.ok(
      receivedEvents.some((e) => e.type === "review.batch_sent"),
      `Expected review.batch_sent WS event, got: ${JSON.stringify(receivedEvents)}`
    );
    assert.ok(
      receivedEvents.some((e) => e.type === "artifact.updated" && e.status === "approved"),
      `Expected artifact.updated WS event, got: ${JSON.stringify(receivedEvents)}`
    );

    // 4. Raw artifact endpoint + secret masking + headers
    logStep("4/6 Testing GET /api/artifacts/:id/raw masking and security headers...");
    const rawResp = await fetch(`${baseUrl}/api/artifacts/${artifactId}/raw`);
    assert.equal(rawResp.status, 200);
    const rawHtml = await rawResp.text();
    assert.ok(!rawHtml.includes(secretVal), "/api/artifacts/:id/raw leaked sealed vault secret!");
    assert.ok(rawHtml.includes("***"), "/api/artifacts/:id/raw should mask secret with ***");
    assert.ok((rawResp.headers.get("content-type") || "").includes("text/html"));
    assert.equal(rawResp.headers.get("x-content-type-options"), "nosniff");
    assert.ok(rawResp.headers.get("content-security-policy"), "CSP header missing on /raw");

    // 5. Preview URL allowlist validation
    logStep("5/6 Testing POST /api/preview/validate-url allowlist gating...");
    const localOk = await apiJson(baseUrl, "POST", "/api/preview/validate-url", {
      projectId,
      url: "http://127.0.0.1:3000",
    });
    assert.equal(localOk.status, 200);
    assert.equal(localOk.json.allowed, true);

    const fileBlocked = await apiJson(baseUrl, "POST", "/api/preview/validate-url", {
      projectId,
      url: "file:///etc/passwd",
    });
    assert.equal(fileBlocked.status, 200);
    assert.equal(fileBlocked.json.allowed, false);

    const jsBlocked = await apiJson(baseUrl, "POST", "/api/preview/validate-url", {
      projectId,
      url: "javascript:alert(1)",
    });
    assert.equal(jsBlocked.status, 200);
    assert.equal(jsBlocked.json.allowed, false);

    const extBlocked = await apiJson(baseUrl, "POST", "/api/preview/validate-url", {
      projectId,
      url: "https://untrusted.example.org/app",
    });
    assert.equal(extBlocked.status, 200);
    assert.equal(extBlocked.json.allowed, false);

    // Add domain to browser.allowlist and verify allowed
    await apiJson(baseUrl, "PUT", "/api/settings/project", {
      projectId,
      values: { "browser.allowlist": ["preview.example.com"] },
    });
    const extAllowed = await apiJson(baseUrl, "POST", "/api/preview/validate-url", {
      projectId,
      url: "https://preview.example.com/demo",
    });
    assert.equal(extAllowed.status, 200);
    assert.equal(extAllowed.json.allowed, true);

    // 6. Zero-cap local media inspect + Range streaming + 403 security
    logStep("6/6 Testing POST /api/media/inspect and GET /api/media/stream Range & 403 guards...");
    const inspectRes = await apiJson(baseUrl, "POST", "/api/media/inspect", {
      projectId,
      worktree: "main",
      path: "assets/demo.mp4",
    });
    assert.equal(inspectRes.status, 200, `media inspect failed: ${inspectRes.text}`);
    assert.equal(inspectRes.json.kind, "video");
    assert.equal(inspectRes.json.sizeBytes, 36);
    assert.equal(inspectRes.json.localOnlyCap, false);

    const streamFull = await fetch(
      `${baseUrl}/api/media/stream?project_id=${encodeURIComponent(projectId)}&worktree=main&path=assets%2Fdemo.mp4`
    );
    assert.equal(streamFull.status, 200);
    assert.equal(await streamFull.text(), "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ");

    const streamRange = await fetch(
      `${baseUrl}/api/media/stream?project_id=${encodeURIComponent(projectId)}&worktree=main&path=assets%2Fdemo.mp4`,
      { headers: { Range: "bytes=0-9" } }
    );
    assert.equal(streamRange.status, 206, "Range request must return 206 Partial Content");
    assert.equal(streamRange.headers.get("content-range"), "bytes 0-9/36");
    assert.equal(await streamRange.text(), "0123456789");

    const traversalRes = await apiJson(baseUrl, "POST", "/api/media/inspect", {
      projectId,
      worktree: "main",
      path: "../outside.txt",
    });
    assert.equal(traversalRes.status, 403, "Path traversal must return 403");

    const envBlocked = await fetch(
      `${baseUrl}/api/media/stream?project_id=${encodeURIComponent(projectId)}&worktree=main&path=.env`
    );
    assert.equal(envBlocked.status, 403, "Secret .env file stream must return 403");

    // 7. Dual Browser Engine isolated /browser session endpoint
    logStep("7/7 Testing POST /api/browser/session and GET /api/browser/sessions...");
    const brwBlocked = await apiJson(baseUrl, "POST", "/api/browser/session", {
      projectId,
      url: "https://blocked-outside.example.org",
      task: "Should be blocked",
      viewport: "desktop",
    });
    assert.equal(brwBlocked.status, 403, `Disallowed browser URL must return 403, got ${brwBlocked.status}`);

    const brwOk = await apiJson(baseUrl, "POST", "/api/browser/session", {
      projectId,
      url: baseUrl,
      task: "Inspect workbench",
      viewport: "desktop",
    });
    assert.equal(brwOk.status, 201, `Allowed browser session failed: ${brwOk.text}`);
    assert.equal(brwOk.json.session.dryRun, true, "Test adapter mode should launch dry-run session");
    assert.ok(brwOk.json.session.isolatedProfileDir, "Isolated profile dir must be populated");

    const brwList = await apiJson(baseUrl, "GET", `/api/browser/sessions?project_id=${encodeURIComponent(projectId)}`);
    assert.equal(brwList.status, 200);
    assert.ok((brwList.json.sessions || []).some((s) => s.id === brwOk.json.session.id));

    logStep("ALL 7 PHASE 2 REVIEW CHECKS PASSED.");
  } finally {
    if (wsEvents) {
      try { wsEvents.close(); } catch {}
    }
    await stopServer(srv);
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(`[phase2] FAILED: ${err.stack || err.message}`);
  process.exit(1);
});
