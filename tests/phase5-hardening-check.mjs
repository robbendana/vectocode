import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import crypto from "node:crypto";
import http from "node:http";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

function logStep(msg) {
  console.log(`[phase5] ${msg}`);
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

function findServerBinary({ preferRelease = false } = {}) {
  if (!preferRelease && process.env.VECTOCODE_SERVER_BIN && fs.existsSync(process.env.VECTOCODE_SERVER_BIN)) {
    return process.env.VECTOCODE_SERVER_BIN;
  }
  const releaseCandidates = [
    path.join(ROOT, "target", "release", "vectocode-server.exe"),
    path.join(ROOT, "target", "release", "vectocode-server"),
  ];
  const debugCandidates = [
    path.join(ROOT, "target", "debug", "vectocode-server.exe"),
    path.join(ROOT, "target", "debug", "vectocode-server"),
    path.join(ROOT, "target", "x86_64-pc-windows-gnu", "debug", "vectocode-server.exe"),
  ];
  const list = preferRelease ? [...releaseCandidates, ...debugCandidates] : [...releaseCandidates, ...debugCandidates];
  for (const c of list) {
    if (fs.existsSync(c)) return c;
  }
  throw new Error("vectocode-server binary not found.");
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

function startServer(binPath, port, dataDir, extraEnv = {}) {
  return spawn(binPath, [], {
    cwd: ROOT,
    env: {
      ...process.env,
      VECTOCODE_PORT: String(port),
      VECTOCODE_DATA_DIR: dataDir,
      ...extraEnv,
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

function createTempRepo(tempRoot) {
  const repoDir = path.join(tempRoot, "phase5-repo");
  fs.mkdirSync(path.join(repoDir, "src", "api"), { recursive: true });
  fs.mkdirSync(path.join(repoDir, "docs"), { recursive: true });
  fs.writeFileSync(path.join(repoDir, "README.md"), "# Phase 5 Hardening Repo\n");
  fs.writeFileSync(path.join(repoDir, "src", "api", "mod.rs"), "pub fn ok() -> bool { true }\n");
  fs.writeFileSync(path.join(repoDir, "docs", "guide.md"), "# Guide\n");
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

function makeWav16k(samplesCount = 1600) {
  const dataLen = samplesCount * 2;
  const buf = Buffer.alloc(44 + dataLen);
  buf.write("RIFF", 0);
  buf.writeUInt32LE(36 + dataLen, 4);
  buf.write("WAVE", 8);
  buf.write("fmt ", 12);
  buf.writeUInt32LE(16, 16);
  buf.writeUInt16LE(1, 20); // PCM
  buf.writeUInt16LE(1, 22); // mono
  buf.writeUInt32LE(16000, 24);
  buf.writeUInt32LE(32000, 28);
  buf.writeUInt16LE(2, 32);
  buf.writeUInt16LE(16, 34);
  buf.write("data", 36);
  buf.writeUInt32LE(dataLen, 40);
  for (let i = 0; i < samplesCount; i++) {
    const val = Math.round(Math.sin(i * 0.2) * 8000);
    buf.writeInt16LE(val, 44 + i * 2);
  }
  return buf;
}

function startMockWhisperPiperServer() {
  const requests = [];
  const srv = http.createServer((req, res) => {
    const chunks = [];
    req.on("data", (d) => chunks.push(d));
    req.on("end", () => {
      const body = Buffer.concat(chunks);
      requests.push({ url: req.url, method: req.method, bytes: body.length });
      if (req.url && (req.url.includes("/inference") || req.url.includes("/transcriptions"))) {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ text: "Check local build status" }));
      } else if (req.url && (req.url.includes("/synthesize") || req.url.includes("/tts"))) {
        requests.at(-1).synthesis = JSON.parse(body.toString("utf8"));
        const wav = makeWav16k(1600);
        res.writeHead(200, { "Content-Type": "audio/wav" });
        res.end(wav);
      } else {
        res.writeHead(404);
        res.end("not found");
      }
    });
  });
  return new Promise((resolve) => {
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      resolve({
        server: srv,
        port: addr.port,
        requests,
        close: () => new Promise((r) => srv.close(r)),
      });
    });
  });
}

// Minimal RFC-6455 WebSocket server using only Node built-ins for testing tokio-tungstenite upstream bridge
function startMockUpstreamWsServer() {
  const receivedFrames = [];
  function encodeWsText(str) {
    const payload = Buffer.from(str, "utf8");
    const len = payload.length;
    if (len < 126) {
      return Buffer.concat([Buffer.from([0x81, len]), payload]);
    }
    const hdr = Buffer.alloc(4);
    hdr[0] = 0x81;
    hdr[1] = 126;
    hdr.writeUInt16BE(len, 2);
    return Buffer.concat([hdr, payload]);
  }

  const srv = http.createServer((_req, res) => {
    res.writeHead(426);
    res.end("Upgrade Required");
  });
  srv.on("upgrade", (req, socket) => {
    const key = req.headers["sec-websocket-key"];
    const accept = crypto
      .createHash("sha1")
      .update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write(
      "HTTP/1.1 101 Switching Protocols\r\n" +
        "Upgrade: websocket\r\n" +
        "Connection: Upgrade\r\n" +
        `Sec-WebSocket-Accept: ${accept}\r\n\r\n`
    );

    let buf = Buffer.alloc(0);
    socket.on("data", (chunk) => {
      buf = Buffer.concat([buf, chunk]);
      while (buf.length >= 2) {
        const opcode = buf[0] & 0x0f;
        const masked = (buf[1] & 0x80) !== 0;
        let len = buf[1] & 0x7f;
        let offset = 2;
        if (len === 126) {
          if (buf.length < 4) return;
          len = buf.readUInt16BE(2);
          offset = 4;
        } else if (len === 127) {
          if (buf.length < 10) return;
          len = Number(buf.readBigUInt64BE(2));
          offset = 10;
        }
        const maskLen = masked ? 4 : 0;
        if (buf.length < offset + maskLen + len) return;
        let payload = buf.subarray(offset + maskLen, offset + maskLen + len);
        if (masked) {
          const mask = buf.subarray(offset, offset + 4);
          const unmasked = Buffer.alloc(len);
          for (let i = 0; i < len; i++) unmasked[i] = payload[i] ^ mask[i % 4];
          payload = unmasked;
        }
        buf = buf.subarray(offset + maskLen + len);
        if (opcode === 0x8) {
          socket.end();
          return;
        }
        if (opcode === 0x9) {
          socket.write(Buffer.from([0x8a, 0x00]));
          continue;
        }
        if (opcode === 0x1) {
          const txt = payload.toString("utf8");
          try {
            const msg = JSON.parse(txt);
            receivedFrames.push(msg);
            if (msg.type === "input_audio_buffer.commit") {
              const pcmSample = Buffer.alloc(480);
              for (let i = 0; i < 240; i++) pcmSample.writeInt16LE(Math.round(Math.sin(i * 0.15) * 6000), i * 2);
              for (const frame of [
                {type: "conversation.item.input_audio_transcription.delta", delta: "Tell task Missing to fail"},
                {type: "conversation.item.input_audio_transcription.completed", transcript: "What’s blocked?"},
              ]) socket.write(encodeWsText(JSON.stringify(frame)));
              socket.write(
                encodeWsText(
                  JSON.stringify({
                    type: "response.audio_transcript.done",
                    transcript: "Upstream realtime heard commit",
                  })
                )
              );
              socket.write(
                encodeWsText(
                  JSON.stringify({
                    type: "response.audio.delta",
                    delta: pcmSample.toString("base64"),
                  })
                )
              );
            }
          } catch {
            // ignore non-json
          }
        }
      }
    });
  });

  return new Promise((resolve) => {
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      resolve({
        port: addr.port,
        receivedFrames,
        close: () => new Promise((r) => srv.close(r)),
      });
    });
  });
}

async function testLiveStreamingAndCancel(baseUrl, projectId, threadId) {
  logStep("1/5 Testing live streaming runs (POST /api/threads/:id/runs, deltas, tools, cancel)...");
  const events = [];
  const ws = new WebSocket(baseUrl.replace(/^http/, "ws") + "/ws/events");
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", reject, { once: true });
  });
  ws.addEventListener("message", (ev) => {
    try {
      events.push(JSON.parse(ev.data));
    } catch {}
  });

  try {
    const startRes = await apiJson(baseUrl, "POST", `/api/threads/${threadId}/runs`, {
      content: "Inspect src/api/mod.rs and summarize",
      gear: "Quick",
    });
    assert.ok(startRes.status === 202 || startRes.status === 200, `Start run failed: ${startRes.text}`);
    const runId = startRes.json.run.id;

    // Wait up to 8s for run.completed
    const deadline = Date.now() + 8000;
    while (Date.now() < deadline) {
      if (events.some((e) => e.type === "run.completed" && e.runId === runId)) break;
      await new Promise((r) => setTimeout(r, 100));
    }
    const runEvents = events.filter((e) => e.runId === runId);
    assert.ok(runEvents.some((e) => e.type === "run.started"), "Missing run.started event");
    const deltas = runEvents.filter((e) => e.type === "run.delta");
    assert.ok(deltas.length >= 2, `Expected multiple run.delta chunks, got ${deltas.length}`);
    assert.ok(runEvents.some((e) => e.type === "run.tool"), "Missing run.tool event");
    assert.ok(runEvents.some((e) => e.type === "run.completed"), "Missing run.completed event");

    const listRes = await apiJson(baseUrl, "GET", `/api/threads/${threadId}/runs`);
    assert.equal(listRes.status, 200);
    const savedRun = (listRes.json.runs || []).find((r) => r.id === runId);
    assert.ok(savedRun && savedRun.status === "completed", "Persisted run missing or not completed");
    assert.ok(Array.isArray(savedRun.toolEvents) && savedRun.toolEvents.length >= 1);

    // Cancel test
    const cancelTarget = await apiJson(baseUrl, "POST", `/api/threads/${threadId}/runs`, {
      content: "Run a longer stream to test cancel",
      gear: "Quick",
    });
    assert.ok(cancelTarget.status === 202 || cancelTarget.status === 200);
    const cRunId = cancelTarget.json.run.id;
    const cancelRes = await apiJson(baseUrl, "POST", `/api/threads/${threadId}/runs/${cRunId}/cancel`, {});
    assert.equal(cancelRes.status, 200, `Cancel failed: ${cancelRes.text}`);
    assert.equal(cancelRes.json.run.status, "canceled");

    const cDeadline = Date.now() + 4000;
    while (Date.now() < cDeadline) {
      if (events.some((e) => e.type === "run.canceled" && e.runId === cRunId)) break;
      await new Promise((r) => setTimeout(r, 80));
    }
    assert.ok(
      events.some((e) => e.type === "run.canceled" && e.runId === cRunId),
      "Missing run.canceled WS event"
    );

    // 2. VectoFlow two-phase + VectoHive parallel runner
    logStep("2/5 Testing VectoFlow two-phase and VectoHive concurrent worktree runner...");
    const flowRes = await apiJson(baseUrl, "POST", `/api/threads/${threadId}/runs`, {
      content: "Plan and execute README update",
      gear: "VectoFlow",
    });
    assert.ok(flowRes.status === 202 || flowRes.status === 200);
    const flowRunId = flowRes.json.run.id;
    const fDeadline = Date.now() + 8000;
    while (Date.now() < fDeadline) {
      if (events.some((e) => e.type === "run.completed" && e.runId === flowRunId)) break;
      await new Promise((r) => setTimeout(r, 100));
    }
    const flowWorkers = events.filter((e) => e.runId === flowRunId && e.type === "run.worker");
    assert.ok(
      flowWorkers.some((w) => /planner/i.test(w.worker)) && flowWorkers.some((w) => /executor/i.test(w.worker)),
      `VectoFlow should emit Planner and Executor worker events, got: ${JSON.stringify(flowWorkers)}`
    );

    // Overlapping folder leases must return 409
    const overlapRes = await apiJson(baseUrl, "POST", "/api/hive/runs", {
      projectId,
      threadId,
      goal: "Conflict test",
      workers: [
        { name: "w1", provider: "claude", folder: "src" },
        { name: "w2", provider: "agy", folder: "src/api" },
      ],
    });
    assert.equal(overlapRes.status, 409, `Overlapping hive leases must return 409, got ${overlapRes.status}: ${overlapRes.text}`);

    // Valid disjoint VectoHive run
    const hiveRes = await apiJson(baseUrl, "POST", "/api/hive/runs", {
      projectId,
      threadId,
      goal: "Build API and docs cleanly",
      workers: [
        { name: "backend-1", provider: "claude", folder: "src/api" },
        { name: "docs-1", provider: "agy", folder: "docs" },
      ],
    });
    assert.ok(hiveRes.status === 202 || hiveRes.status === 201, `Hive run failed: ${hiveRes.text}`);
    const hiveRunId = hiveRes.json.run.id;

    // Wait for the worker slices to pass their tracked Git diff checks.
    let readyFound = false;
    const hDeadline = Date.now() + 10000;
    while (Date.now() < hDeadline) {
      const triRes = await apiJson(baseUrl, "GET", `/api/work/triage?project_id=${projectId}`);
      const slices = (triRes.json.items || []).filter((i) => i.threadId === threadId && i.summary.includes("2 of 2 worker slices"));
      if (slices.length === 2 && slices.every((i) => i.bucket === "Active")) {
        readyFound = true;
        break;
      }
      await new Promise((r) => setTimeout(r, 150));
    }
    assert.ok(readyFound, "VectoHive run did not record its completed slices as ready for review");

    const postsRes = await apiJson(baseUrl, "GET", `/api/hive/posts?project_id=${projectId}`);
    assert.ok((postsRes.json.posts || []).length >= 2, "VectoHive workers should post updates to hive_posts");
    assert.ok(
      events.some((e) => e.runId === hiveRunId && e.type === "run.worker"),
      "Missing run.worker WS events for VectoHive run"
    );
  } finally {
    ws.close();
  }
}

async function testLocalAndUpstreamVoicePcm(baseUrl, mockHttp, mockWs, secretApiKey, projectId, threadId) {
  logStep("3/5 Testing raw PCM audio piping over WS /ws/voice (Whisper+Piper HTTP & Upstream Realtime WS)...");
  // Part A: Local Whisper + Piper HTTP
  const cfgLocal = await apiJson(baseUrl, "PUT", "/api/voice/config", {
    enabled: true,
    provider: "local_whisper_piper",
    localVoiceSource: "http",
    localTtsEngine: "piper",
    speaker: "en_US-amy-medium",
    duplex: true,
    localWhisperUrl: `http://127.0.0.1:${mockHttp.port}`,
    localPiperUrl: `http://127.0.0.1:${mockHttp.port}`,
  });
  assert.equal(cfgLocal.status, 200, `Config local_whisper_piper failed: ${cfgLocal.text}`);
  assert.equal(cfgLocal.json.bridge.transport, "local_whisper_piper_http");

  const localCall = await apiJson(baseUrl, "POST", "/api/voice/session/start", {
    provider: "local_whisper_piper", projectId, threadId,
  });
  assert.equal(localCall.status, 200, localCall.text);
  assert.equal(localCall.json.state.activeSpeaker, "en_US-amy-medium");
  const settings = await apiJson(baseUrl, "PUT", "/api/voice/config", {
    sessionId: localCall.json.state.sessionId, expectedProvider: "local_whisper_piper",
    speaker: "en_US-ryan-medium", speed: 1.5,
  });
  assert.equal(settings.status, 200, settings.text);
  assert.equal(settings.json.state.sessionId, localCall.json.state.sessionId);
  assert.equal(settings.json.state.activeSpeaker, "en_US-ryan-medium");

  const localMsgs = [];
  let localBinBytes = 0;
  await new Promise((resolve, reject) => {
    const ws = new WebSocket(baseUrl.replace(/^http/, "ws") + "/ws/voice");
    ws.binaryType = "arraybuffer";
    const t = setTimeout(() => {
      try { ws.close(); } catch {}
      reject(new Error(`Local PCM voice timed out; msgs=${JSON.stringify(localMsgs)} binBytes=${localBinBytes}`));
    }, 6000);
    ws.addEventListener("open", () => {
      const pcm = Buffer.alloc(3200);
      for (let i = 0; i < 1600; i++) pcm.writeInt16LE(Math.round(Math.sin(i * 0.1) * 5000), i * 2);
      ws.send(pcm);
      setTimeout(() => ws.send(JSON.stringify({ type: "audio_commit", projectId, threadId })), 100);
    });
    ws.addEventListener("message", (ev) => {
      if (typeof ev.data === "string") {
        const msg = JSON.parse(ev.data);
        localMsgs.push(msg);
        if (msg.type === "voice.audio_pcm" && msg.dataBase64) {
          localBinBytes += Buffer.from(msg.dataBase64, "base64").length;
        }
      } else {
        localBinBytes += ev.data.byteLength;
      }
      if (localMsgs.some((m) => m.type === "voice.transcript") && localBinBytes > 0) {
        clearTimeout(t);
        setTimeout(() => {
          try { ws.close(); } catch {}
          resolve();
        }, 150);
      }
    });
    ws.addEventListener("error", (err) => {
      clearTimeout(t);
      reject(new Error(`WS /ws/voice local error: ${err.message || "unknown"}`));
    });
  });

  assert.ok(
    localMsgs.some((m) => m.type === "voice.transcript" && m.text.includes("Check local build status")),
    `Missing Whisper STT transcript: ${JSON.stringify(localMsgs)}`
  );
  assert.ok(localBinBytes >= 3200, `Expected resampled 24kHz PCM bytes from Piper, got ${localBinBytes}`);
  const synthesis = mockHttp.requests.filter(r => r.synthesis).map(r => r.synthesis);
  assert.equal(synthesis.length, 1, "Exactly one local synthesis per voice turn");
  assert.equal(synthesis[0].voice, "en_US-ryan-medium");
  assert.equal(synthesis[0].speed, 1, "Playback applies the requested speed once");
  assert.ok(!localMsgs.some(m => m.type === "voice.tts_audio" && m.mode === "browser"),
    "Piper audio must not play on top of browser speech");
  const localStop = await apiJson(baseUrl, "POST", "/api/voice/session/stop", {
    threadId, sessionId: localCall.json.state.sessionId,
  });
  assert.equal(localStop.status, 200, `Voice stop with threadId failed: ${localStop.text}`);
  assert.ok(localStop.json.transcriptCard && localStop.json.transcriptCard.sessionId, "Missing transcriptCard on session/stop");
  assert.ok(Array.isArray(localStop.json.transcriptCard.bullets), "transcriptCard.bullets must be an array");
  assert.ok(Array.isArray(localStop.json.transcriptCard.turns) && localStop.json.transcriptCard.turns.length >= 1, "transcriptCard.turns must contain call turns");

  const sessionId = localStop.json.transcriptCard.sessionId;
  const trGet = await apiJson(baseUrl, "GET", `/api/voice/sessions/${sessionId}/transcript`);
  assert.equal(trGet.status, 200, `GET /api/voice/sessions/${sessionId}/transcript failed: ${trGet.text}`);
  assert.equal(trGet.json.transcriptCard.sessionId, sessionId);
  assert.ok(!trGet.text.includes(secretApiKey), "Transcript endpoint leaked secret!");

  const thrMsgs = await apiJson(baseUrl, "GET", `/api/threads/${threadId}/messages`);
  assert.ok(
    (thrMsgs.json.messages || []).some((m) => m.kind === "voice_divider"),
    "Persisted kind=voice_divider start message missing from thread history"
  );
  assert.ok(
    (thrMsgs.json.messages || []).some((m) => m.kind === "voice_transcript"),
    "Persisted kind=voice_transcript message missing from thread history"
  );

  // Part B: Upstream Realtime WS (tokio-tungstenite) against local mock WS server
  await apiJson(baseUrl, "POST", "/api/vault/secrets", {
    name: "OPENAI_API_KEY",
    value: secretApiKey,
    scope: "global",
  });
  const cfgRt = await apiJson(baseUrl, "PUT", "/api/voice/config", {
    enabled: true,
    provider: "openai_realtime",
    speaker: "alloy",
    duplex: true,
  });
  assert.equal(cfgRt.status, 200);
  assert.equal(cfgRt.json.bridge.transport, "openai_realtime_ws");

  const realtimeCall = await apiJson(baseUrl, "POST", "/api/voice/session/start", { provider: "openai_realtime" });
  assert.equal(realtimeCall.status, 200, realtimeCall.text);
  const deferred = await apiJson(baseUrl, "PUT", "/api/voice/config", {
    sessionId: realtimeCall.json.state.sessionId,
    expectedProvider: "openai_realtime", speaker: "cedar", speed: 1.25,
  });
  assert.equal(deferred.status, 200, deferred.text);
  assert.equal(deferred.json.state.activeSpeaker, "alloy");
  assert.equal(deferred.json.config.speaker, "cedar");
  assert.equal(deferred.json.config.speed, 1.25);

  const rtMsgs = [];
  let rtAudioBytes = 0;
  await new Promise((resolve, reject) => {
    const ws = new WebSocket(baseUrl.replace(/^http/, "ws") + "/ws/voice");
    ws.binaryType = "arraybuffer";
    let deadline, retry, commit, interrupt;
    function finish(error) {
      for (const timer of [deadline, retry, commit, interrupt]) clearTimeout(timer);
      try { ws.close(); } catch {}
      if (error) reject(error);
      else resolve();
    }
    function waitForBridge() {
      if (rtAudioBytes > 0 && rtMsgs.some(m => m.type === "voice.dispatch") &&
          mockWs.receivedFrames.some(f => f.type === "response.cancel")) return finish();
      retry = setTimeout(waitForBridge, 50);
    }
    deadline = setTimeout(() => finish(new Error(
      `Upstream WS voice timed out; events=${rtMsgs.map(m => m.type)} upstream=${mockWs.receivedFrames.map(m => m.type)}`
    )), 10000);
    ws.addEventListener("open", () => {
      ws.send(Buffer.alloc(1600));
      commit = setTimeout(() => ws.send(JSON.stringify({ type: "audio_commit" })), 150);
      interrupt = setTimeout(() => ws.send(JSON.stringify({ type: "barge_in" })), 450);
      waitForBridge();
    });
    ws.addEventListener("message", (ev) => {
      if (typeof ev.data === "string") {
        const msg = JSON.parse(ev.data);
        rtMsgs.push(msg);
        if (msg.type === "voice.audio_pcm" && msg.dataBase64) {
          rtAudioBytes += Buffer.from(msg.dataBase64, "base64").length;
        }
      } else {
        rtAudioBytes += ev.data.byteLength;
      }
    });
    ws.addEventListener("error", (err) => {
      finish(new Error(`WS /ws/voice upstream error: ${err.message || "unknown"}`));
    });
  });

  assert.ok(
    mockWs.receivedFrames.some((f) => f.type === "input_audio_buffer.append"),
    `Mock upstream WS did not receive input_audio_buffer.append: ${JSON.stringify(mockWs.receivedFrames)}`
  );
  assert.ok(
    mockWs.receivedFrames.some((f) => f.type === "input_audio_buffer.commit"),
    `Mock upstream WS did not receive input_audio_buffer.commit: ${JSON.stringify(mockWs.receivedFrames)}`
  );
  assert.ok(
    mockWs.receivedFrames.some((f) => f.type === "response.cancel"),
    `Mock upstream WS did not receive response.cancel on barge_in: ${JSON.stringify(mockWs.receivedFrames)}`
  );
  assert.ok(rtAudioBytes > 0, "Client did not receive audio bytes forwarded from upstream WS");
  const dispatches = rtMsgs.filter(m => m.type === "voice.dispatch");
  assert.equal(dispatches.length, 1, "Only a final user transcription can dispatch workspace actions");
  assert.equal(dispatches[0].action, "workspace");
  assert.equal(dispatches[0].clientAction?.type, "voice_workspace");
  assert.equal(dispatches[0].clientAction.workspace.sessionId, realtimeCall.json.state.sessionId);
  assert.equal(dispatches[0].clientAction.workspace.phase, "briefing");
  assert.ok(!rtMsgs.some(m => m.type === "voice.transcript" && m.text?.includes("Missing")));
  assert.ok(!mockWs.receivedFrames.some(frame =>
    JSON.stringify(frame).includes(dispatches[0].clientAction.workspace.summary)),
    "A workspace briefing must not be forwarded to the upstream voice service");
  // Realtime binds the voice to audio.output at session start. The changed
  // preference is deferred to the next call, even if the socket connects later.
  const setup = mockWs.receivedFrames.find(f => f.type === "session.update")?.session;
  assert.equal(setup?.type, "realtime");
  assert.deepEqual(setup.output_modalities, ["audio"]);
  assert.equal(setup.audio.output.voice, "alloy");
  assert.deepEqual(setup.audio.input.format, { type: "audio/pcm", rate: 24000 });
  assert.deepEqual(setup.audio.output.format, setup.audio.input.format);
  assert.equal(setup.audio.input.turn_detection.type, "server_vad");
  assert.ok(!setup.tools?.length, "Workspace tools must remain opt-in");
  await apiJson(baseUrl, "POST", "/api/voice/session/stop", { sessionId: realtimeCall.json.state.sessionId });
  const nextCall = await apiJson(baseUrl, "POST", "/api/voice/session/start", { provider: "openai_realtime" });
  assert.equal(nextCall.status, 200, nextCall.text);
  assert.equal(nextCall.json.state.activeSpeaker, "cedar");
  await apiJson(baseUrl, "POST", "/api/voice/session/stop", { sessionId: nextCall.json.state.sessionId });
}

function checkReleaseBinaries() {
  logStep("4/5 Verifying slim --release binaries...");
  const srvPath = process.env.VECTOCODE_SERVER_BIN || path.join(ROOT, "target", "release", process.platform === "win32" ? "vectocode-server.exe" : "vectocode-server");
  const deskPath = process.env.VECTOCODE_DESKTOP_BIN || path.join(ROOT, "target", "release", process.platform === "win32" ? "vectocode-desktop.exe" : "vectocode-desktop");
  assert.ok(fs.existsSync(srvPath), `Missing release server binary: ${srvPath}`);
  assert.ok(fs.existsSync(deskPath), `Missing release desktop binary: ${deskPath}`);
  const srvSize = fs.statSync(srvPath).size;
  const deskSize = fs.statSync(deskPath).size;
  const deskMb = (deskSize / (1024 * 1024)).toFixed(2);
  const srvMb = (srvSize / (1024 * 1024)).toFixed(2);
  logStep(`Release sizes: vectocode-server=${srvMb} MB (${srvSize} bytes), vectocode-desktop=${deskMb} MB (${deskSize} bytes)`);
  assert.ok(deskSize < 80 * 1024 * 1024, `vectocode-desktop release binary too large: ${deskMb} MB (>= 80 MB)`);
  return { srvPath, srvMb, deskMb };
}

async function runRealLiveFireCliTest(releaseServerBin) {
  logStep("5/5 Running REAL non-mock live-fire CLI streaming test (VECTOCODE_TEST_ADAPTER unset)...");
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-livefire-"));
  const dataDir = path.join(tempRoot, "data");
  fs.mkdirSync(dataDir, { recursive: true });
  const repoDir = createTempRepo(tempRoot);
  const port = await getFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;

  // Explicitly strip VECTOCODE_TEST_ADAPTER
  const cleanEnv = { ...process.env };
  delete cleanEnv.VECTOCODE_TEST_ADAPTER;
  const proc = spawn(releaseServerBin, [], {
    cwd: ROOT,
    env: {
      ...cleanEnv,
      VECTOCODE_PORT: String(port),
      VECTOCODE_DATA_DIR: dataDir,
    },
    stdio: "ignore",
  });

  try {
    await waitForHealth(baseUrl);
    const doctor = await apiJson(baseUrl, "GET", "/api/doctor");
    assert.equal(doctor.status, 200);
    const quota = await apiJson(baseUrl, "GET", "/api/quota");
    assert.equal(quota.status, 200);
    const providersRes = await apiJson(baseUrl, "GET", "/api/providers");
    assert.equal(providersRes.status, 200);
    const providers = providersRes.json.providers || [];
    logStep(`Live doctor checks=${(doctor.json.checks || []).length}, providers=${providers.map((p) => `${p.id}:${p.installed}/${p.authenticated}`).join(", ")}`);

    // Prefer agy or codex first to conserve Claude quota
    const preferredOrder = ["agy", "codex", "claude"];
    const chosen = preferredOrder
      .map((id) => providers.find((p) => p.id === id && p.installed && p.authenticated))
      .find(Boolean);

    if (!chosen) {
      logStep("LIVE-FIRE SKIPPED: No signed-in external CLI (agy/codex/claude) detected on host.");
      return;
    }

    const proj = (await apiJson(baseUrl, "POST", "/api/projects", { name: "livefire", path: repoDir })).json.project;
    const modelFor = (chosen.models ?? []).find((m) => /carbon-low|flash|mini|haiku|low/i.test(m))
      ?? chosen.models?.[0]
      ?? (chosen.id === "agy" ? "agy:gemini-4-carbon-low" : chosen.id === "codex" ? "codex:gpt-6.1-sol" : "haiku");
    const thr = (
      await apiJson(baseUrl, "POST", "/api/threads", {
        projectId: proj.id,
        worktree: "main",
        title: "Live Fire",
        gear: "Quick",
        model: modelFor,
      })
    ).json.thread;

    const events = [];
    const ws = new WebSocket(baseUrl.replace(/^http/, "ws") + "/ws/events");
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", reject, { once: true });
    });
    ws.addEventListener("message", (ev) => {
      try { events.push(JSON.parse(ev.data)); } catch {}
    });

    try {
      const runRes = await apiJson(baseUrl, "POST", `/api/threads/${thr.id}/runs`, {
        content: "Reply with exactly: VECTOCODE_LIVE_OK",
        gear: "Quick",
        model: modelFor,
      });
      assert.ok(runRes.status === 202 || runRes.status === 200, `Live run start failed: ${runRes.text}`);
      const runId = runRes.json.run.id;

      const deadline = Date.now() + 45000;
      let terminal = null;
      while (Date.now() < deadline) {
        terminal = events.find(
          (e) => e.runId === runId && (e.type === "run.completed" || e.type === "run.error")
        );
        if (terminal) break;
        await new Promise((r) => setTimeout(r, 200));
      }
      assert.ok(terminal, `Live-fire CLI run (${chosen.id}) timed out after 45s`);
      assert.equal(terminal.type, "run.completed", `Live-fire CLI run (${chosen.id}) errored: ${JSON.stringify(terminal)}`);

      const deltas = events.filter((e) => e.runId === runId && e.type === "run.delta");
      const runsList = await apiJson(baseUrl, "GET", `/api/threads/${thr.id}/runs`);
      const finished = (runsList.json.runs || []).find((r) => r.id === runId);
      const outputText = finished?.outputText || deltas.map((d) => d.text).join("");
      logStep(`LIVE-FIRE OK (${chosen.id} / ${modelFor}): deltas=${deltas.length}, elapsedMs=${terminal.elapsedMs}, reply=${JSON.stringify(outputText.slice(0, 140))}`);
      assert.ok(outputText.trim().length > 0, "Live-fire CLI produced empty reply");
    } finally {
      ws.close();
    }
  } finally {
    await stopServer(proc);
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

async function main() {
  const { srvPath } = checkReleaseBinaries();
  const mockHttp = await startMockWhisperPiperServer();
  const mockWs = await startMockUpstreamWsServer();
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-phase5-"));
  const dataDir = path.join(tempRoot, "data");
  fs.mkdirSync(dataDir, { recursive: true });
  const repoDir = createTempRepo(tempRoot);

  const port = await getFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const srv = startServer(srvPath, port, dataDir, {
    VECTOCODE_TEST_ADAPTER: "1",
    VECTOCODE_VOICE_UPSTREAM_URL: `ws://127.0.0.1:${mockWs.port}`,
  });

  try {
    await waitForHealth(baseUrl);
    logStep(`Server healthy on ${baseUrl}`);

    const proj = (await apiJson(baseUrl, "POST", "/api/projects", { name: "phase5-app", path: repoDir })).json.project;
    const thr = (
      await apiJson(baseUrl, "POST", "/api/threads", {
        projectId: proj.id,
        worktree: "main",
        title: "Phase 5 Stream Thread",
        gear: "Quick",
      })
    ).json.thread;

    await testLiveStreamingAndCancel(baseUrl, proj.id, thr.id);
    await testLocalAndUpstreamVoicePcm(baseUrl, mockHttp, mockWs, "sk-test-phase5-openai-key", proj.id, thr.id);
  } finally {
    await stopServer(srv);
    await mockHttp.close();
    await mockWs.close();
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }

  if (process.argv.includes("--local-only")) {
    logStep("Four local checks passed. Skipped the live provider call.");
    return;
  }
  await runRealLiveFireCliTest(srvPath);
  logStep("ALL 5 PHASE 5 HARDENING CHECKS PASSED.");
}

main().catch((err) => {
  console.error(`[phase5] FAILED: ${err.stack || err.message}`);
  process.exit(1);
});
