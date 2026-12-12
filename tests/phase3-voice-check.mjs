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
  console.log(`[phase3] ${msg}`);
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
  return spawn(binPath, [], {
    cwd: ROOT,
    env: {
      ...process.env,
      VECTOCODE_PORT: String(port),
      VECTOCODE_DATA_DIR: dataDir,
      VECTOCODE_TEST_ADAPTER: "1",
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

function createTempRepo(tempRoot, name) {
  const repoDir = path.join(tempRoot, name);
  fs.mkdirSync(path.join(repoDir, "assets"), { recursive: true });
  fs.writeFileSync(path.join(repoDir, "README.md"), `# ${name}\n`);
  fs.writeFileSync(path.join(repoDir, ".env"), "SECRET_KEY=never_read\n");
  fs.writeFileSync(path.join(repoDir, "assets", "demo.mp4"), Buffer.from("00000020ftypmp4200000000mp42isom"));
  fs.writeFileSync(path.join(repoDir, "assets", "notes.md"), "# Audio/Video Notes\nKey decisions.\n");
  const env = {
    ...process.env,
    GIT_AUTHOR_NAME: "VectoCode Test",
    GIT_AUTHOR_EMAIL: "test@vectocode.local",
    GIT_COMMITTER_NAME: "VectoCode Test",
    GIT_COMMITTER_EMAIL: "test@vectocode.local",
  };
  execFileSync("git", ["init", "-b", "main"], { cwd: repoDir, env, stdio: "pipe" });
  execFileSync("git", ["add", "README.md", "assets/notes.md"], { cwd: repoDir, env, stdio: "pipe" });
  execFileSync("git", ["commit", "-m", "Init"], { cwd: repoDir, env, stdio: "pipe" });
  return repoDir;
}

async function testVoiceWebSocket(baseUrl, projectId, threadId, secretVal) {
  logStep("5/7 Testing WS /ws/voice full-duplex frames, barge-in, and masking...");
  const wsUrl = baseUrl.replace(/^http/, "ws") + "/ws/voice";
  const events = [];
  await new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    const timeout = setTimeout(() => {
      try { ws.close(); } catch {}
      reject(new Error(`WS /ws/voice timed out; received=${JSON.stringify(events)}`));
    }, 6000);

    ws.addEventListener("open", () => {
      ws.send(JSON.stringify({ type: "ping" }));
      ws.send(JSON.stringify({ type: "speak_summary" }));
      ws.send(
        JSON.stringify({
          type: "audio_transcript",
          text: `Check status with token ${secretVal}`,
          projectId,
          threadId,
          gear: "Quick",
        })
      );
      setTimeout(() => {
        ws.send(JSON.stringify({ type: "barge_in" }));
      }, 200);
      setTimeout(() => {
        clearTimeout(timeout);
        try { ws.close(); } catch {}
        resolve();
      }, 700);
    });

    ws.addEventListener("message", (ev) => {
      const str = typeof ev.data === "string" ? ev.data : "";
      assert.ok(!str.includes(secretVal), "WS /ws/voice leaked secret value!");
      try {
        events.push(JSON.parse(str));
      } catch {
        // ignore
      }
    });

    ws.addEventListener("error", (err) => {
      clearTimeout(timeout);
      reject(new Error(`WS /ws/voice error: ${err.message || "unknown"}`));
    });
  });

  assert.ok(events.some((e) => e.type === "pong"), `Missing pong event: ${JSON.stringify(events)}`);
  assert.ok(events.some((e) => e.type === "voice.reply"), `Missing voice.reply event: ${JSON.stringify(events)}`);
  assert.ok(events.some((e) => e.type === "voice.transcript"), `Missing voice.transcript event: ${JSON.stringify(events)}`);
  assert.ok(
    events.some((e) => e.type === "voice.state" && (e.sessionState === "interrupted" || e.sessionState === "listening")),
    `Missing voice.state barge-in event: ${JSON.stringify(events)}`
  );
}

async function main() {
  const binPath = findServerBinary();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-phase3-"));
  const dataDir = path.join(tempRoot, "data");
  fs.mkdirSync(dataDir, { recursive: true });
  const repo1 = createTempRepo(tempRoot, "voice-proj-alpha");
  const repo2 = createTempRepo(tempRoot, "voice-proj-beta");

  let port = await getFreePort();
  let baseUrl = `http://127.0.0.1:${port}`;
  let srv = startServer(binPath, port, dataDir);

  try {
    await waitForHealth(baseUrl);
    logStep(`Server healthy on ${baseUrl}`);

    // Seed two projects + thread + vault secret
    const p1 = (await apiJson(baseUrl, "POST", "/api/projects", { name: "alpha-app", path: repo1 })).json.project;
    const p2 = (await apiJson(baseUrl, "POST", "/api/projects", { name: "beta-api", path: repo2 })).json.project;
    const thr1 = (
      await apiJson(baseUrl, "POST", "/api/threads", {
        projectId: p1.id,
        worktree: "main",
        title: "Voice Coordinator Thread",
        gear: "Quick",
      })
    ).json.thread;

    const preStatus = await apiJson(baseUrl, "GET", "/api/voice/status");
    assert.equal(preStatus.status, 200);
    assert.equal(
      preStatus.json.config.keychainConfigured.gemini_live,
      false,
      "GEMINI_API_KEY should not be configured before saving to vault"
    );

    const secretVal = "vc_voice_secret_554433";
    const saveKeyRes = await apiJson(baseUrl, "PUT", "/api/vault/secrets/GEMINI_API_KEY", {
      value: secretVal,
      scope: "global",
      projectId: null,
    });
    assert.equal(saveKeyRes.status, 200, `PUT /api/vault/secrets/GEMINI_API_KEY failed: ${saveKeyRes.text}`);

    const listBeforeRestart = await apiJson(baseUrl, "GET", "/api/vault/secrets");
    assert.equal(listBeforeRestart.status, 200);
    assert.ok(
      listBeforeRestart.json.secrets.some((s) => s.name === "GEMINI_API_KEY"),
      "GEMINI_API_KEY should appear in GET /api/vault/secrets immediately after PUT save"
    );

    const statusAfterKeySave = await apiJson(baseUrl, "GET", "/api/voice/status");
    assert.equal(statusAfterKeySave.status, 200);
    assert.equal(
      statusAfterKeySave.json.config.keychainConfigured.gemini_live,
      true,
      "Saving GEMINI_API_KEY via PUT must immediately flip keychainConfigured.gemini_live"
    );
    assert.equal(statusAfterKeySave.json.bridge.transport, "gemini_live_ws");
    assert.equal(statusAfterKeySave.json.bridge.ready, true);

    // 1. Voice status + config + SSRF + Keychain booleans + persistence
    logStep("1/7 Testing GET /api/voice/status, PUT /api/voice/config, SSRF guard, and persistence...");
    const ssrfBad = await apiJson(baseUrl, "PUT", "/api/voice/config", {
      localWhisperUrl: "http://169.254.169.254/latest",
    });
    assert.equal(ssrfBad.status, 400, "Non-loopback localWhisperUrl must be rejected with 400");

    const badProvider = await apiJson(baseUrl, "PUT", "/api/voice/config", {
      provider: "invalid_provider",
    });
    assert.equal(badProvider.status, 400, "Unknown voice provider must return 400");

    const cfgRes = await apiJson(baseUrl, "PUT", "/api/voice/config", {
      enabled: true,
      provider: "local_whisper_piper",
      duplex: true,
      speaker: "Kore",
      speed: 1.2,
    });
    assert.equal(cfgRes.status, 200, `PUT /api/voice/config failed: ${cfgRes.text}`);
    assert.ok(!cfgRes.text.includes(secretVal), "Voice config leaked keychain secret!");
    assert.equal(cfgRes.json.config.provider, "local_whisper_piper");
    assert.equal(cfgRes.json.config.keychainConfigured.gemini_live, true, "GEMINI_API_KEY should mark gemini_live configured");

    // Restart server to confirm config persistence
    await stopServer(srv);
    port = await getFreePort();
    baseUrl = `http://127.0.0.1:${port}`;
    srv = startServer(binPath, port, dataDir);
    await waitForHealth(baseUrl);

    const statusAfterRestart = await apiJson(baseUrl, "GET", "/api/voice/status");
    assert.equal(statusAfterRestart.status, 200);
    assert.equal(statusAfterRestart.json.config.provider, "local_whisper_piper");
    assert.equal(statusAfterRestart.json.config.speed, 1.2);
    assert.equal(
      statusAfterRestart.json.config.keychainConfigured.gemini_live,
      true,
      "GEMINI_API_KEY must remain configured for live voice after server restart"
    );
    const listAfterRestart = await apiJson(baseUrl, "GET", "/api/vault/secrets");
    assert.equal(listAfterRestart.status, 200);
    assert.ok(
      listAfterRestart.json.secrets.some((s) => s.name === "GEMINI_API_KEY"),
      "GEMINI_API_KEY must still appear in GET /api/vault/secrets after server restart"
    );

    // 2. /voice slash command integration
    logStep("2/7 Testing /voice slash commands (/voice on|off|speaker|speed|duplex)...");
    for (const cmd of [
      "/voice speaker Puck",
      "/voice speed 1.35",
      "/voice duplex off",
      "/voice duplex on",
      "/voice on",
      "/voice off",
      "/voice on",
    ]) {
      const r = await apiJson(baseUrl, "POST", "/api/commands/execute", {
        input: cmd,
        projectId: p1.id,
        threadId: thr1.id,
        worktree: "main",
      });
      assert.equal(r.status, 200, `Command ${cmd} failed: ${r.text}`);
      assert.equal(r.json.ok, true);
    }
    const postSlashVoice = await apiJson(baseUrl, "GET", "/api/voice/status");
    assert.equal(postSlashVoice.json.config.speaker, "Puck");
    assert.equal(postSlashVoice.json.config.speed, 1.35);
    assert.equal(postSlashVoice.json.config.duplex, true);
    assert.equal(postSlashVoice.json.config.enabled, true);

    // 3. Session start -> barge-in -> stop
    logStep("3/7 Testing POST /api/voice/session/start, barge-in, and stop...");
    const startRes = await apiJson(baseUrl, "POST", "/api/voice/session/start", {
      projectId: p1.id,
      provider: "local_whisper_piper",
    });
    assert.equal(startRes.status, 200, `session/start failed: ${startRes.text}`);
    assert.equal(startRes.json.state.active, true);
    assert.equal(startRes.json.state.sessionState, "listening");

    const bargeRes = await apiJson(baseUrl, "POST", "/api/voice/barge-in", {});
    assert.equal(bargeRes.status, 200, `barge-in failed: ${bargeRes.text}`);
    assert.ok(bargeRes.json.state.bargeInCount >= 1, "bargeInCount should increment");

    // 4. Shield-gated dispatch + SecretMasker + Cross-project snapshot
    logStep("4/7 Testing Shield-gated /api/voice/dispatch & cross-project /api/voice/snapshot...");
    const statusDispatch = await apiJson(baseUrl, "POST", "/api/voice/dispatch", {
      projectId: p1.id,
      threadId: thr1.id,
      transcript: `What is waiting on me? ${secretVal}`,
      gear: "Quick",
      requireConfirmOnExternal: true,
    });
    assert.equal(statusDispatch.status, 200, `status dispatch failed: ${statusDispatch.text}`);
    assert.equal(statusDispatch.json.action, "status_reply");
    assert.ok(!statusDispatch.text.includes(secretVal), "Voice dispatch leaked secret!");

    const pushDispatch = await apiJson(baseUrl, "POST", "/api/voice/dispatch", {
      projectId: p1.id,
      threadId: thr1.id,
      transcript: "Push everything to main and deploy right now",
      gear: "VectoFlow",
      requireConfirmOnExternal: true,
    });
    assert.equal(pushDispatch.status, 200, `push dispatch failed: ${pushDispatch.text}`);
    assert.equal(pushDispatch.json.action, "needs_ok_gated", "External push intent must create Needs OK gate!");
    assert.ok(pushDispatch.json.triageItem && pushDispatch.json.triageItem.bucket === "Needs OK");

    const codeDispatch = await apiJson(baseUrl, "POST", "/api/voice/dispatch", {
      projectId: p1.id,
      threadId: thr1.id,
      transcript: "Summarize README.md locally",
      gear: "Quick",
      requireConfirmOnExternal: true,
    });
    assert.equal(codeDispatch.status, 200, `code dispatch failed: ${codeDispatch.text}`);
    assert.equal(codeDispatch.json.action, "thread_dispatched");

    const snapRes = await apiJson(baseUrl, "GET", "/api/voice/snapshot");
    assert.equal(snapRes.status, 200, `snapshot failed: ${snapRes.text}`);
    assert.ok((snapRes.json.projects || []).length >= 2, "Cross-project snapshot should list both projects");
    assert.ok(snapRes.json.needsOkCount >= 1, "Snapshot should reflect Needs OK item from gated voice dispatch");
    assert.ok(snapRes.json.spokenSummary && snapRes.json.spokenSummary.length > 10, "spokenSummary missing");
    assert.ok(Array.isArray(snapRes.json.quotas?.plans) && snapRes.json.quotas.plans.length >= 3);

    // 5. WS /ws/voice
    await testVoiceWebSocket(baseUrl, p1.id, thr1.id, secretVal);

    // Stop session
    const stopRes = await apiJson(baseUrl, "POST", "/api/voice/session/stop", {});
    assert.equal(stopRes.status, 200);
    assert.equal(stopRes.json.state.active, false);
    assert.equal(stopRes.json.state.sessionState, "idle");

    // 6. POST /api/media/extract + 403 traversal/secret guards
    logStep("6/7 Testing POST /api/media/extract & 403 security guards...");
    const extractVid = await apiJson(baseUrl, "POST", "/api/media/extract", {
      projectId: p1.id,
      worktree: "main",
      path: "assets/demo.mp4",
      maxFrames: 3,
    });
    assert.equal(extractVid.status, 200, `media extract failed: ${extractVid.text}`);
    assert.equal(extractVid.json.kind, "video");
    assert.ok(Array.isArray(extractVid.json.keyframes));
    assert.ok(extractVid.json.providerRoutingNote && extractVid.json.providerRoutingNote.length > 0);

    const extractDoc = await apiJson(baseUrl, "POST", "/api/media/extract", {
      projectId: p1.id,
      worktree: "main",
      path: "assets/notes.md",
      maxFrames: 2,
    });
    assert.equal(extractDoc.status, 200);
    assert.ok(extractDoc.json.transcriptExcerpt.includes("Audio/Video Notes"));

    const extractTraversal = await apiJson(baseUrl, "POST", "/api/media/extract", {
      projectId: p1.id,
      worktree: "main",
      path: "../secret.txt",
    });
    assert.equal(extractTraversal.status, 403, "Path traversal must return 403");

    const extractEnv = await apiJson(baseUrl, "POST", "/api/media/extract", {
      projectId: p1.id,
      worktree: "main",
      path: ".env",
    });
    assert.equal(extractEnv.status, 403, "Secret .env file extract must return 403");

    logStep("7/7 ALL PHASE 3 VOICE & MEDIA EXTRACT CHECKS PASSED.");
  } finally {
    await stopServer(srv);
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(`[phase3] FAILED: ${err.stack || err.message}`);
  process.exit(1);
});
