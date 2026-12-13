import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import http from "node:http";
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

async function testVoiceWebSocket(baseUrl, projectId, threadId, secretVal, sessionId) {
  logStep("5/7 Testing WS /ws/voice full-duplex frames, barge-in, and masking...");
  const wsUrl = baseUrl.replace(/^http/, "ws") + "/ws/voice";
  const events = [];
  await new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    let opening, transcript, interrupted;
    let finished = false;
    const finish = (error) => {
      if (finished) return;
      finished = true;
      clearTimeout(timeout);
      ws.close();
      if (error) reject(error);
      else resolve();
    };
    const timeout = setTimeout(() => finish(new Error(
      "WS /ws/voice timed out. Received " + events.map(e => e.sessionState || e.type).join(", ")
    )), 15000);
    const send = frame => ws.send(JSON.stringify(frame));

    ws.addEventListener("message", ({ data }) => {
      if (finished || typeof data !== "string") return;
      try {
        assert.ok(!data.includes(secretVal), "WS /ws/voice leaked secret value!");
        const event = JSON.parse(data);
        events.push(event);
        if (!opening && event.type === "voice.state" && event.active && event.sessionId === sessionId) {
          opening = event;
          send({ type: "ping" });
          send({ type: "speak_summary" });
          send({ type: "audio_transcript", text: `Check status with token ${secretVal}`, projectId, threadId, gear: "Quick" });
        }
        // Interrupt the actual turn. An initial "listening" event cannot
        // prove the server received the barge-in or returned to listening.
        if (opening && !transcript && event.type === "voice.transcript" && event.sessionId === sessionId) {
          assert.match(event.text, /^Check status with token/);
          assert.ok(event.turnId);
          transcript = event;
          send({ type: "barge_in" });
        }
        if (transcript && event.type === "voice.state" && event.sessionState === "interrupted"
            && event.bargeInCount > opening.bargeInCount) interrupted = event;
        // The direct dispatch reply and broadcast transcript can arrive in
        // either order. Check both before releasing this socket.
        if (interrupted &&
            events.some(e => e.type === "voice.state" && e.sessionState === "listening" && e.bargeInCount === interrupted.bargeInCount) &&
            events.some(e => e.type === "voice.dispatch" && e.userTurnId === transcript.turnId) &&
            events.some(e => e.type === "voice.reply") && events.some(e => e.type === "pong")) finish();
      } catch (error) {
        finish(error);
      }
    });
    ws.addEventListener("error", err => finish(new Error(`WS /ws/voice error: ${err.message || "unknown"}`)));
    ws.addEventListener("close", () => finish(new Error("WS /ws/voice closed before the expected events")));
  });

  assert.ok(events.some((e) => e.type === "pong"), `Missing pong event: ${JSON.stringify(events)}`);
  assert.ok(events.some((e) => e.type === "voice.reply"), `Missing voice.reply event: ${JSON.stringify(events)}`);
  assert.ok(events.some((e) => e.type === "voice.transcript"), `Missing voice.transcript event: ${JSON.stringify(events)}`);
  assert.ok(
    events.some((e) => e.type === "voice.state" && (e.sessionState === "interrupted" || e.sessionState === "listening")),
    `Missing voice.state barge-in event: ${JSON.stringify(events)}`
  );
}

async function testStrictLocalSpeech(baseUrl, secretVal) {
  logStep("Testing strict local Whisper and Kokoro with a disposable loopback transport...");
  const wav = Buffer.alloc(364);
  wav.write("RIFF"); wav.writeUInt32LE(wav.length - 8, 4); wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(24000, 24); wav.writeUInt32LE(48000, 28); wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34); wav.write("data",36); wav.writeUInt32LE(wav.length - 44, 40);
  const seen = [];
  const mock = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const piece of req) chunks.push(piece);
    const body = Buffer.concat(chunks);
    seen.push({path:req.url, body});
    if (req.url === "/v1/audio/speech") {
      res.writeHead(200,{"Content-Type":"audio/wav"}); res.end(wav);
    } else if (req.url === "/inference") {
      res.writeHead(200,{"Content-Type":"application/json"}); res.end(JSON.stringify({text:"Local transcript"}));
    } else if (req.url === "/unexpected") {
      res.writeHead(200); res.end("Redirects must stay blocked");
    } else {
      res.writeHead(307,{Location:"/unexpected"}); res.end();
    }
  });
  await new Promise((resolve,reject)=>mock.once("error",reject).listen(0,"127.0.0.1",resolve));
  const address = `http://127.0.0.1:${mock.address().port}`;
  const config = options=>apiJson(baseUrl,"PUT","/api/voice/config",options);
  const speak = options=>apiJson(baseUrl,"POST","/api/voice/synthesize",options);
  const record = (engine="local")=>apiJson(baseUrl,"POST",`/api/voice/transcribe?engine=${engine}`,
     {wavBase64:wav.toString("base64"),localOnly:true});
  try {
    const first=await config({localVoiceSource:"http",localTtsEngine:"kokoro",localKokoroUrl:address,localWhisperUrl:address,
      localKokoroSpeaker:"af_sky",localPackSpeaker:"af_bella",readRepliesAfterDictation:true,speed:1.35});
    assert.equal(first.status,200,first.text);
    assert.equal(first.json.config.localOnlyDictation,true);
    assert.equal(first.json.config.readRepliesAfterDictation,true);
    assert.equal(first.json.config.speaker,"af_sky");
    const heard=await record();
    assert.equal(heard.json.text,"Local transcript",heard.text);
    assert.deepEqual(seen[0].body,wav);
    const said=await speak({text:`Read the result ${secretVal}`});
    assert.equal(said.status,200,said.text);
    assert.equal(said.json.speaker,"af_sky");
    assert.equal(said.json.engine,"kokoro");
    assert.deepEqual(Buffer.from(said.json.wavBase64,"base64"),wav);
    const payload=JSON.parse(seen[1].body);
    assert.ok(!payload.input.includes(secretVal));
    assert.equal(payload.voice,"af_sky");
    assert.equal(payload.speed,1,"The player, not the server, applies playback speed");
    assert.equal((await speak({text:"X".repeat(1201)})).status,400);
    assert.equal((await speak({text:"test",engine:"http",builtIn:true})).status,400);
    const installed=await config({localVoiceSource:"built_in"});
    assert.equal(installed.json.config.speaker,"af_bella");
    assert.equal(installed.json.config.localKokoroSpeaker,"af_sky");
    assert.equal((await record("whisper")).status,503);
    assert.equal((await speak({text:"test",engine:"built_in"})).status,503);
    assert.equal(seen.length,2,"Missing packs must not send recordings or text to another service");
    assert.equal((await config({localKokoroUrl:"https://not-a-loopback.invalid/"})).status,400);
    await config({localVoiceSource:"http",localWhisperUrl:address+"/redirect",localKokoroUrl:address+"/redirect"});
    assert.equal((await record()).status,503);
    assert.equal((await speak({text:"test"})).status,503);
    assert.ok(!seen.some(row=>row.path==="/unexpected"),"Never follow an unapproved redirect");
  } finally {mock.closeAllConnections(); await new Promise(resolve=>mock.close(resolve));}
}

async function testWireframe(baseUrl, projectId, thread, sessionId) {
  logStep("Testing bound live voice, wireframe creation and a scoped correction in the same call...");
  const socket = new WebSocket(baseUrl.replace(/^http/, "ws") + "/ws/voice");
  const events = [];
  const send = frame => socket.send(JSON.stringify(frame));
  const wait = async test => {
    const deadline = Date.now() + 6000;
    while (!events.some(test) && Date.now() < deadline) await new Promise(r => setTimeout(r, 30));
    const match = events.find(test);
    assert.ok(match, `Expected a wireframe event. Received ${events.map(e=>e.type).join(", ")}`);
    return match;
  };
  socket.onmessage = ({ data }) => {
    if (typeof data === "string") events.push(JSON.parse(data));
  };
  try {
    await wait(e => e.type === "voice.state" && e.sessionId === sessionId);
    const frame = {type:"audio_transcript", projectId, threadId:thread.id, gear:thread.gear,
      target:{sessionId, worktree:thread.worktree, model:thread.model, effort:thread.effort, shieldMode:thread.shieldMode}};
    const first = "Create a landing page wireframe in Review.";
    send({...frame, text:first, interim:true, final:false});
    send({...frame, text:first, final:true});
    const {clientAction:r} = await wait(e => e.type === "voice.dispatch" && e.clientAction?.type === "review_create");
    assert.equal(r.threadId,thread.id);
    assert.equal(r.sessionId,sessionId);
    assert.equal(r.model,thread.model);
    const revise = body=>apiJson(baseUrl,"POST","/api/review/revise",body);
    const base = {sessionId,projectId,threadId:thread.id,worktree:thread.worktree,model:r.model,provider:r.provider};
    const create = {...base, requestId:r.requestId, instruction:r.prompt};
    const init = await revise(create);
    assert.equal(init.status,200,init.text);
    assert.equal(init.json.generation.simulated,true);
    const item=init.json.artifact;
    assert.equal(item.version,1);
    assert.equal(item.status,"pending");
    assert.equal((await revise(create)).status,409,"A duplicate must not invoke a model");
    const note={sessionId, requestId:"same-call-paused-1"};
    send({...note,type:"review_note_start"});
    await wait(e=>e.type==="voice.review_note"&&e.requestId===note.requestId&&e.phase==="ready");
    send({...frame,text:"Run the unwanted command"});
    const change={...base,noteRequestId:note.requestId,requestId:"second-turn-2",artifactId:item.id,
      expectedStatus:"pending",expectedVersion:1,instruction:"Move the headline above the photo",anchor:{region:[10,10,80,30]}};
    assert.equal((await revise({...change,noteRequestId:"previous"})).status,409);
    const next=await revise(change);
    assert.equal(next.status,200,next.text);
    assert.equal(next.json.artifact.id,item.id);
    assert.equal(next.json.artifact.version,2);
    assert.equal(next.json.artifact.status,"pending");
    assert.equal((await revise({...change,requestId:"late-version-1"})).status,409);
    send({...note,type:"review_note_end"});
    await wait(e=>e.type==="voice.review_note"&&e.phase==="ended");
    assert.equal((await revise({...change,requestId:"already-ended",expectedVersion:2})).status,409);
    assert.equal(events.filter(e=>e.type==="voice.dispatch").length,1);
    assert.ok(!events.some(e=>e.type==="voice.reply"&&e.clientAction?.type==="review_create"));
    const versions=await apiJson(baseUrl,"GET",`/api/artifacts/${item.id}/versions`);
    assert.deepEqual(versions.json.versions.map(v=>v.version),[2,1]);
    assert.equal(versions.json.decisions.length,0);
  } finally {socket.close();}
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
    assert.equal(preStatus.json.config.provider, "local_whisper_piper");
    assert.equal(preStatus.json.config.localVoiceSource, "built_in");
    assert.equal(preStatus.json.config.localTtsEngine, "kokoro");
    assert.equal(preStatus.json.config.speaker, "af_heart");
    assert.equal(preStatus.json.state.active, false);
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
    assert.equal(statusAfterKeySave.json.bridge.transport, "local_whisper_kokoro_pack");
    const selectedCloud = await apiJson(baseUrl, "PUT", "/api/voice/config", {provider: "gemini_live"});
    assert.equal(selectedCloud.json.bridge.transport, "gemini_live_ws");
    assert.equal(selectedCloud.json.config.speaker, "Kore");
    assert.equal(selectedCloud.json.bridge.ready, true);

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
      speaker: "af_heart",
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
      "/voice speaker af_bella",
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
    assert.equal(postSlashVoice.json.config.speaker, "af_bella");
    assert.equal(postSlashVoice.json.config.speed, 1.35);
    assert.equal(postSlashVoice.json.config.duplex, true);
    assert.equal(postSlashVoice.json.config.enabled, true);

    // 3. Session start -> barge-in -> stop
    logStep("3/7 Testing POST /api/voice/session/start, barge-in, and stop...");
    const duplicate = await apiJson(baseUrl, "POST", "/api/voice/session/start", { projectId: p1.id });
    assert.equal(duplicate.status, 400, "Starting twice would detach the first live call");
    const ended = await apiJson(baseUrl, "POST", "/api/voice/session/stop", { sessionId: postSlashVoice.json.state.sessionId });
    assert.equal(ended.status, 200);
    assert.equal((await apiJson(baseUrl,"POST","/api/voice/barge-in",{})).status,400,"An interrupted idle call cannot become active");
    const startRes = await apiJson(baseUrl, "POST", "/api/voice/session/start", {
      projectId: p1.id, threadId: thr1.id,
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
    await testVoiceWebSocket(baseUrl, p1.id, thr1.id, secretVal, startRes.json.state.sessionId);
    await testWireframe(baseUrl, p1.id, thr1, startRes.json.state.sessionId);

    // Stop session
    const stopRes = await apiJson(baseUrl, "POST", "/api/voice/session/stop", {});
    assert.equal(stopRes.status, 200);
    assert.equal(stopRes.json.state.active, false);
    assert.equal(stopRes.json.state.sessionState, "idle");
    await testStrictLocalSpeech(baseUrl, secretVal);

    // 6. POST /api/media/extract + 403 traversal/secret guards
    logStep("6/7 Testing POST /api/media/extract & 403 security guards...");
    const extractVid = await apiJson(baseUrl, "POST", "/api/media/extract", {
      projectId: p1.id,
      worktree: "main",
      path: "assets/demo.mp4",
      maxFrames: 3,
    });
    // The fixture is only a container signature. It contains no decodable frames.
    // tests/media-windows.py separately verifies extraction from real video.
    assert.equal(extractVid.status, 400, `Invalid video should be rejected: ${extractVid.text}`);
    assert.match(extractVid.text, /decoder|ffprobe|format/i);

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
