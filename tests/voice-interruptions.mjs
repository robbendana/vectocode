// Run with Node 22+ after building vectocode-server, or set VECTOCODE_SERVER_BIN.
// The server and WebSocket are real. Microphone samples, Whisper and Kokoro are local fixtures.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const host = "127.0.0.1";
const root = fileURLToPath(new URL("../", import.meta.url));

function serverBinary() {
  const override = process.env.VECTOCODE_SERVER_BIN;
  const name = process.platform === "win32" ? "vectocode-server.exe" : "vectocode-server";
  const candidates = override ? [path.resolve(override)] :
    ["debug", "release"].map(profile => path.join(root, "target", profile, name));
  const binary = candidates.find(file => fs.existsSync(file));
  assert.ok(binary, "Build vectocode-server or set VECTOCODE_SERVER_BIN to its executable.");
  return binary;
}

async function listen(server) {
  server.listen(0, host);
  await once(server, "listening");
  return server.address().port;
}

async function freePort() {
  const socket = net.createServer();
  const port = await listen(socket);
  await new Promise(resolve => socket.close(resolve));
  return port;
}

async function stopServer(server) {
  if (!server?.pid || server.exitCode !== null || server.signalCode !== null) return;
  const exited = once(server, "exit");
  const timer = setTimeout(() => server.kill("SIGKILL"), 3000);
  try {
    server.kill();
    await exited;
  } finally {
    clearTimeout(timer);
  }
}

// Distinct payloads make delayed, repeated and out-of-order audio observable.
function samples(turn, count) {
  const pcm = Buffer.alloc(count * 2);
  for (let i = 0; i < count; i++) pcm.writeInt16LE(((i % 20) - 10) * turn * 25, i * 2);
  return pcm;
}

// Match synthesized 24 kHz PCM against a turn signature, tolerating the
// 6 ms (144-sample) anti-click edge fade-in/out and 1-LSB float rounding.
function matchTurnSamples(pcm) {
  if (pcm.length !== 2400 * 2) return undefined;
  for (const n of [1, 2, 3, 4]) {
    const ref = samples(n, 2400);
    let ok = true;
    for (let i = 200; i < 2200; i++) {
      if (Math.abs(pcm.readInt16LE(i * 2) - ref.readInt16LE(i * 2)) > 2) {
        ok = false;
        break;
      }
    }
    if (ok) return n;
  }
  return undefined;
}

function wav(pcm, rate) {
  const header = Buffer.alloc(44);
  header.write("RIFF");
  header.writeUInt32LE(pcm.length + 36, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(pcm.length, 40);
  return Buffer.concat([header, pcm]);
}

async function replay() {
  const binary = serverBinary();
  const port = await freePort();
  const base = `http://${host}:${port}`;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-voice-interruptions-"));
  const heard = [], speech = [], frames = [], counts = [], delivered = [];
  let server, socket, failure;

  async function until(label, condition) {
    const deadline = Date.now() + 20_000;
    while (!failure && !await condition()) {
      if (Date.now() >= deadline) {
        const seen = frames.map(e => e.sessionState || e.type);
        throw new Error(`Timed out waiting for ${label}. Events: ${seen.join(", ")}. Audio: ${delivered}`);
      }
      await delay(15);
    }
    if (failure) throw failure;
  }

  async function request(method, route, body) {
    const response = await fetch(base + route, {
      method, headers: { "Content-Type": "application/json" }, body: JSON.stringify(body),
      signal: AbortSignal.timeout(20_000), redirect: "error",
    });
    assert.ok(response.ok, `${route} returned HTTP ${response.status}`);
    return response.json();
  }

  // Hold each synthesis response until the test explicitly releases it.
  // The interruption acknowledgment, never a timer, determines release order.
  const local = http.createServer(async (req, res) => {
    try {
      assert.equal(req.method, "POST");
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const body = Buffer.concat(chunks);
      if (req.url === "/inference") {
        const turn = heard.length + 1;
        assert.ok(body.equals(wav(samples(turn, 8000), 16000)), `Incorrect input WAV for turn ${turn}`);
        const text = `What is waiting on me? Spoken turn ${turn}`;
        heard.push(text);
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ text }));
        return;
      }
      assert.equal(req.url, "/v1/audio/speech");
      const { input, voice } = JSON.parse(body.toString());
      assert.equal(voice, "af_heart");
      assert.ok(input.trim());
      const turn = speech.length + 1;
      speech.push({
        input,
        release() {
          assert.ok(!res.writableEnded, `Repeated synthesis release for turn ${turn}`);
          res.writeHead(200, { "Content-Type": "audio/wav" });
          res.end(wav(samples(turn, 2400), 24000));
        },
      });
    } catch (error) {
      failure = error;
      res.writeHead(400);
      res.end();
    }
  });

  try {
    const endpoint = `http://${host}:${await listen(local)}`;
    server = spawn(binary, [], {
      cwd: dir,
      stdio: "ignore",
      env: {
        PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, WINDIR: process.env.WINDIR,
        HOME: dir, USERPROFILE: dir, APPDATA: dir, LOCALAPPDATA: dir, XDG_CONFIG_HOME: dir,
        TMP: dir, TEMP: dir, TMPDIR: dir,
        VECTOCODE_TEST_ADAPTER: "1", VECTOCODE_PORT: String(port), VECTOCODE_DATA_DIR: dir,
      },
    });
    server.on("error", error => { failure = error; });
    await until("local server", async () => {
      assert.equal(server.exitCode, null, "Server exited during startup");
      try {
        const r = await fetch(base + "/api/health", { signal: AbortSignal.timeout(1000), redirect: "error" });
        await r.body?.cancel();
        return r.ok;
      } catch {
        return false;
      }
    });

    const projectId = "default";
    const { thread } = await request("POST", "/api/threads", {
      projectId, title: "Voice replay", worktree: "main", gear: "Quick",
    });
    const provider = "local_whisper_piper";
    await request("PUT", "/api/voice/config", {
      provider, enabled: true, duplex: true, localVoiceSource: "http", localTtsEngine: "kokoro",
      localWhisperUrl: endpoint, localKokoroUrl: endpoint, localPiperUrl: endpoint, localKokoroSpeaker: "af_heart",
    });
    const { state } = await request("POST", "/api/voice/session/start", { projectId, threadId: thread.id, provider });
    assert.ok(state.sessionId);
    socket = new WebSocket(`ws://${host}:${port}/ws/voice`);
    socket.binaryType = "arraybuffer";
    const send = message => socket.send(JSON.stringify(message));
    socket.onerror = () => { failure = new Error("Voice socket error"); };
    socket.onmessage = ({ data }) => {
      try {
        if (typeof data !== "string") {
          const pcm = Buffer.from(data);
          const turn = matchTurnSamples(pcm);
          assert.ok(turn, `Unexpected speech payload (${pcm.length} bytes)`);
          assert.equal(turn % 2, 0, `Interrupted turn ${turn} reached playback`);
          assert.ok(!delivered.includes(turn), `Duplicate playback of turn ${turn}`);
          delivered.push(turn);
          return;
        }
        const event = JSON.parse(data);
        assert.notEqual(event.type, "voice.error", event.message);
        if (event.type === "voice.state") {
          const count = event.bargeInCount;
          assert.ok(Number.isSafeInteger(count) && count >= (counts.at(-1) ?? 0), "Interruption count decreased");
          counts.push(count);
        }
        frames.push(event);
      } catch (error) {
        failure = error;
      }
    };
    await until("active session", () => frames.some(e => e.type === "voice.state" && e.active && e.sessionId === state.sessionId));
    assert.equal(counts[0], 0);

    const expectedTranscript = [];
    for (let turn = 1; turn <= 4; turn++) {
      const offset = frames.length;
      const event = type => frames.slice(offset).find(frame => frame.type === type);
      socket.send(samples(turn, 8000));
      send({ type: "audio_commit", projectId, threadId: thread.id, gear: thread.gear });
      await until(`turn ${turn}`, () => speech.length === turn && heard.length === turn &&
        event("voice.transcript") && event("voice.dispatch") && event("voice.reply"));
      const question = event("voice.transcript"), answer = event("voice.reply"), dispatch = event("voice.dispatch");
      assert.equal(question.text, heard[turn - 1]);
      assert.equal(dispatch.userTurnId, question.turnId);
      assert.equal(dispatch.replyTurnId, answer.turnId);
      assert.equal(dispatch.action, "status_reply");
      assert.equal(answer.text, speech[turn - 1].input);
      expectedTranscript.push([question.turnId, "user", question.text], [answer.turnId, "assistant", answer.text]);

      if (turn % 2) {
        const count = (turn + 1) / 2;
        send({ type: "barge_in" });
        const acknowledged = phase => frames.slice(offset).some(e =>
          e.type === "voice.state" && e.sessionState === phase && e.bargeInCount === count);
        await until(`interruption ${count}`, () => acknowledged("interrupted") && acknowledged("listening"));
        speech[turn - 1].release();
        console.log(`Turn ${turn} interrupted. Released delayed speech after acknowledgment.`);
      } else {
        speech[turn - 1].release();
        await until(`follow-up audio ${turn}`, () => delivered.includes(turn));
        assert.deepEqual(delivered, turn === 2 ? [2] : [2, 4]);
        console.log(`Turn ${turn} returned its matching speech exactly once.`);
      }
    }

    send({ type: "ping" });
    await until("final socket acknowledgment", () => frames.some(e => e.type === "pong"));
    const stopped = await request("POST", "/api/voice/session/stop", { sessionId: state.sessionId });
    assert.equal(stopped.state.active, false);
    assert.equal(stopped.state.bargeInCount, 2);
    assert.equal(counts.at(-1), 2);
    assert.equal(speech.length, 4);
    assert.equal(heard.length, 4);
    assert.deepEqual(delivered, [2, 4]);
    assert.deepEqual(stopped.transcriptCard.turns.map(t => [t.turnId, t.role, t.text]), expectedTranscript);
    if (failure) throw failure;
    console.log("PASS · Two interruptions, two valid follow-ups, eight saved transcript entries.");
  } finally {
    socket?.close();
    local.closeAllConnections();
    if (local.listening) await new Promise(resolve => local.close(resolve));
    await stopServer(server);
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
  }
}

await replay();
