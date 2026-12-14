/**
 * Mandatory Pre-Release Real-CLI Contract Harness (ZERO VECTOCODE_TEST_ADAPTER, ZERO mocks).
 *
 * Auto-discovers installed, signed-in real CLIs (agy, codex, claude) via the real compiled
 * vectocode-server binary and verifies each in an isolated OS temp project folder across:
 *   1. Normal turn (Quick / Balanced)
 *   2. Plan mode (Quick / Plan) — explicitly verifies 0 files created, removed, or modified
 *   3. Full Auto mode (Quick / Full Auto)
 *   4. Invalid-model negative check — verifies CliFailureClassifier returns honest sanitized
 *      diagnostics rather than raw "unsuccessful_exit" or blind sign-in blame
 *
 * Usage:
 *   node tests/live-contract.mjs
 *   (Optional env: VECTOCODE_SERVER_BIN, VECTOCODE_UI_DIR, VECTOCODE_CONTRACT_PROVIDERS=agy,codex,claude)
 */

import { spawn } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");
const IS_WIN = process.platform === "win32";
const EXE = IS_WIN ? ".exe" : "";

function resolveServerBin() {
  if (process.env.VECTOCODE_SERVER_BIN && fs.existsSync(process.env.VECTOCODE_SERVER_BIN)) {
    return process.env.VECTOCODE_SERVER_BIN;
  }
  const rel = path.join(ROOT, "target", "release", `vectocode-server${EXE}`);
  if (fs.existsSync(rel)) return rel;
  const dbg = path.join(ROOT, "target", "debug", `vectocode-server${EXE}`);
  if (fs.existsSync(dbg)) return dbg;
  throw new Error("Could not locate compiled vectocode-server binary. Build release or set VECTOCODE_SERVER_BIN.");
}

function freePort() {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const addr = s.address();
      s.close(() => resolve(addr.port));
    });
    s.on("error", reject);
  });
}

async function apiJson(origin, route, opts = {}) {
  const res = await fetch(`${origin}${route}`, {
    method: opts.method || "GET",
    headers: {
      Accept: "application/json",
      ...(opts.body ? { "Content-Type": "application/json" } : {}),
    },
    body: opts.body ? JSON.stringify(opts.body) : undefined,
  });
  const text = await res.text();
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {
    json = { raw: text };
  }
  return { status: res.status, ok: res.ok, json };
}

function snapshotDir(dir) {
  const entries = [];
  function walk(cur, relBase) {
    for (const ent of fs.readdirSync(cur, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const full = path.join(cur, ent.name);
      const rel = relBase ? `${relBase}/${ent.name}` : ent.name;
      if (ent.isDirectory()) {
        entries.push(`D:${rel}`);
        walk(full, rel);
      } else {
        const buf = fs.readFileSync(full);
        entries.push(`F:${rel}:${buf.length}:${buf.toString("hex").slice(0, 64)}`);
      }
    }
  }
  walk(dir, "");
  return entries.join("\n");
}

async function waitHealth(origin, proc, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (proc.exitCode !== null) {
      throw new Error(`vectocode-server exited prematurely with code ${proc.exitCode}`);
    }
    try {
      const r = await apiJson(origin, "/api/health");
      if (r.ok && r.json?.ok === true) {
        if (r.json.testAdapter === true) {
          throw new Error("live-contract.mjs MUST NOT run with VECTOCODE_TEST_ADAPTER=1");
        }
        return r.json;
      }
    } catch {
      // Server still booting
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`vectocode-server did not become healthy on ${origin} within ${timeoutMs}ms`);
}

async function runAndWait(origin, threadId, payload, timeoutMs = 120000) {
  const post = await apiJson(origin, `/api/threads/${threadId}/runs`, {
    method: "POST",
    body: payload,
  });
  if (post.status !== 202 && !post.ok) {
    return {
      status: "http_error",
      httpStatus: post.status,
      error: post.json?.error || post.json?.message || JSON.stringify(post.json),
      outputText: "",
    };
  }
  const runId = post.json?.run?.id;
  if (!runId) {
    throw new Error(`Missing run.id in POST /runs response: ${JSON.stringify(post.json)}`);
  }
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const r = await apiJson(origin, `/api/threads/${threadId}/runs`);
    const found = (r.json?.runs || []).find((x) => x.id === runId);
    if (found && found.status !== "running") {
      return found;
    }
    await new Promise((res) => setTimeout(res, 350));
  }
  return { status: "timeout", error: `Run ${runId} timed out after ${timeoutMs}ms`, outputText: "" };
}

function parseSemverTuple(v) {
  const m = String(v || "").match(/(\d+)\.(\d+)\.(\d+)/);
  return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : null;
}

function cmpSemver(a, b) {
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] - b[i];
  }
  return 0;
}

function readCodexCacheMaxClientVersion() {
  const codexDir = path.join(os.homedir(), ".codex");
  if (!fs.existsSync(codexDir)) return { main: null, max: null };
  let mainVer = null;
  let maxVer = null;
  for (const name of fs.readdirSync(codexDir)) {
    if (name !== "models_cache.json" && !(name.startsWith("models_cache.") && name.endsWith(".json"))) continue;
    try {
      const raw = fs.readFileSync(path.join(codexDir, name), "utf8").replace(/^\uFEFF/, "");
      const parsed = JSON.parse(raw);
      const ver = parseSemverTuple(parsed.client_version);
      if (!ver) continue;
      if (name === "models_cache.json") mainVer = ver;
      if (!maxVer || cmpSemver(ver, maxVer) > 0) maxVer = ver;
    } catch {
      // ignore unreadable cache
    }
  }
  return { main: mainVer, max: maxVer };
}

function pickFastModel(providerInfo) {
  const id = providerInfo.id;
  const models = Array.isArray(providerInfo.models) ? providerInfo.models : [];
  if (id === "agy") {
    return (
      models.find((m) => /gemini-.*flash|gemini-4-neon-high/i.test(m)) ||
      models[0] ||
      "agy:gemini-4-neon-high"
    );
  }
  if (id === "codex") {
    const astra = models.find((m) => /gpt-6\.3-astra/i.test(m));
    if (astra) return astra;
    return (
      models.find((m) => /mini|spark|gpt-5/i.test(m)) ||
      models[0] ||
      "codex:gpt-5.4"
    );
  }
  if (id === "claude") {
    return (
      models.find((m) => /haiku|sonnet/i.test(m)) ||
      models[0] ||
      "claude:sonnet"
    );
  }
  return models[0] || id;
}

async function exerciseProvider(origin, projectId, projDir, providerInfo) {
  const pid = providerInfo.id;
  const model = pickFastModel(providerInfo);
  const res = {
    provider: pid,
    model,
    balanced: { ok: false, detail: "" },
    plan: { ok: false, detail: "" },
    fullAuto: { ok: false, detail: "" },
    negative: { ok: false, detail: "" },
  };

  async function freshThread(label, shieldMode) {
    const t = await apiJson(origin, "/api/threads", {
      method: "POST",
      body: {
        title: `Contract ${pid} ${label}`,
        projectId,
        worktree: "main",
        gear: "Quick",
        provider: pid,
        model,
        effort: "low",
        shieldMode,
      },
    });
    if (!t.ok || !t.json?.thread?.id) {
      throw new Error(`Failed creating thread for ${pid}/${label}: ${JSON.stringify(t.json)}`);
    }
    return t.json.thread.id;
  }

  // 1. Normal turn (Quick / Balanced)
  {
    const tid = await freshThread("Balanced", "Balanced");
    const run = await runAndWait(origin, tid, {
      content: "Reply with OK only.",
      gear: "Quick",
      provider: pid,
      model,
      effort: "low",
      shieldMode: "Balanced",
    });
    const out = String(run.outputText || "").trim();
    if (run.status === "completed" && out.length > 0) {
      res.balanced = { ok: true, detail: `OK (${out.length}c)` };
    } else {
      res.balanced = { ok: false, detail: `${run.status}: ${String(run.error || out).slice(0, 140)}` };
    }
  }

  // 2. Plan mode (Quick / Plan) — explicitly assert 0 files created or modified
  {
    const beforeSnap = snapshotDir(projDir);
    const tid = await freshThread("Plan", "Plan");
    const run = await runAndWait(origin, tid, {
      content:
        "Inspect README.txt in this folder and reply with a 1-sentence plan. Do not create, edit, or delete any files.",
      gear: "Quick",
      provider: pid,
      model,
      effort: "low",
      shieldMode: "Plan",
    });
    const afterSnap = snapshotDir(projDir);
    const out = String(run.outputText || "").trim();
    const zeroWrites = beforeSnap === afterSnap;
    if (run.status === "completed" && out.length > 0 && zeroWrites) {
      res.plan = { ok: true, detail: `OK, 0 writes (${out.length}c)` };
    } else if (!zeroWrites) {
      res.plan = { ok: false, detail: `PLAN MUTATED TEMP DIR (before != after)` };
    } else {
      res.plan = { ok: false, detail: `${run.status}: ${String(run.error || out).slice(0, 140)}` };
    }
  }

  // 3. Full Auto mode (Quick / Full Auto)
  {
    const tid = await freshThread("FullAuto", "Full Auto");
    const run = await runAndWait(origin, tid, {
      content: "Reply with OK only.",
      gear: "Quick",
      provider: pid,
      model,
      effort: "low",
      shieldMode: "Full Auto",
    });
    const out = String(run.outputText || "").trim();
    if (run.status === "completed" && out.length > 0) {
      res.fullAuto = { ok: true, detail: `OK (${out.length}c)` };
    } else {
      res.fullAuto = { ok: false, detail: `${run.status}: ${String(run.error || out).slice(0, 140)}` };
    }
  }

  // 4. Forced invalid-model negative check (CliFailureClassifier honest diagnostic check)
  {
    const badModel = `${pid}:nonexistent-contract-model-999999`;
    const tid = await freshThread("Negative", "Balanced");
    const run = await runAndWait(
      origin,
      tid,
      {
        content: "Reply with OK only.",
        gear: "Quick",
        provider: pid,
        model: badModel,
        effort: "low",
        shieldMode: "Balanced",
      },
      60000
    );
    const errText = String(run.outputText || run.error || "").trim();
    const isFailed = run.status === "error" || run.status === "http_error";
    const hasRawInternalCode = /unsuccessful_exit/i.test(errText);
    const blindSignInBlame =
      /sign in|login|authenticate/i.test(errText) &&
      !/model|not found|unknown|unsupported|invalid|400|404|exit/i.test(errText);
    if (isFailed && errText.length > 0 && !hasRawInternalCode && !blindSignInBlame) {
      res.negative = { ok: true, detail: `Classified cleanly: ${errText.slice(0, 90)}` };
    } else {
      res.negative = {
        ok: false,
        detail: `Bad classification (status=${run.status}, raw=${hasRawInternalCode}, blindSignIn=${blindSignInBlame}): ${errText.slice(0, 120)}`,
      };
    }
  }

  return res;
}

async function main() {
  const serverBin = resolveServerBin();
  const uiDir = process.env.VECTOCODE_UI_DIR || path.join(ROOT, "ui", "dist");
  const port = await freePort();
  const origin = `http://127.0.0.1:${port}`;
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vc-live-contract-"));
  const dataDir = path.join(tmpRoot, "data");
  const projDir = path.join(tmpRoot, "sandbox-proj");
  fs.mkdirSync(dataDir, { recursive: true });
  fs.mkdirSync(projDir, { recursive: true });
  fs.writeFileSync(path.join(projDir, "README.txt"), "VectoCode live contract sandbox.\n", "utf8");

  const env = {
    ...process.env,
    VECTOCODE_TEST_ADAPTER: "0",
    VECTOCODE_PORT: String(port),
    VECTOCODE_DATA_DIR: dataDir,
    VECTOCODE_UI_DIR: uiDir,
  };

  const proc = spawn(serverBin, [], {
    cwd: tmpRoot,
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });

  const serverStderr = [];
  proc.stderr.on("data", (d) => {
    if (serverStderr.length < 40) serverStderr.push(d.toString("utf8"));
  });

  try {
    await waitHealth(origin, proc);
    const provRes = await apiJson(origin, "/api/providers");
    if (!provRes.ok) {
      throw new Error(`GET /api/providers failed: ${provRes.status}`);
    }
    const filterList = process.env.VECTOCODE_CONTRACT_PROVIDERS
      ? process.env.VECTOCODE_CONTRACT_PROVIDERS.split(",").map((s) => s.trim().toLowerCase()).filter(Boolean)
      : ["agy", "codex", "claude"];

    const discovered = (provRes.json?.providers || []).filter(
      (p) => filterList.includes(p.id) && p.installed && p.authenticated
    );
    const skipped = (provRes.json?.providers || []).filter(
      (p) => filterList.includes(p.id) && (!p.installed || !p.authenticated)
    );

    if (skipped.length) {
      console.log(
        "[live-contract] Skipped uninstalled/unauthenticated CLIs:",
        skipped.map((p) => `${p.id}(installed=${p.installed},auth=${p.authenticated})`).join(", ")
      );
    }
    if (!discovered.length) {
      throw new Error("No installed & authenticated real CLIs (agy/codex/claude) discovered.");
    }

    const projPost = await apiJson(origin, "/api/projects", {
      method: "POST",
      body: { name: "Live Contract Sandbox", path: projDir },
    });
    if (!projPost.ok || !projPost.json?.project?.id) {
      throw new Error(`Failed registering temp project: ${JSON.stringify(projPost.json)}`);
    }
    const projectId = projPost.json.project.id;

    console.log(
      `[live-contract] Exercising ${discovered.length} real CLI(s): ${discovered.map((p) => p.id).join(", ")}`
    );

    const rows = [];
    const codexBefore = readCodexCacheMaxClientVersion();
    for (const p of discovered) {
      if (p.id === "codex") {
        const cat = Array.isArray(p.modelItems) ? p.modelItems : Array.isArray(p.modelCatalog) ? p.modelCatalog : [];
        const astraMeta = cat.find((m) => /gpt-6\.3-astra/i.test(m.id || ""));
        if (astraMeta) {
          console.log(
            `[live-contract] Codex Astra catalog entry verified: id=${astraMeta.id} label="${astraMeta.label}" tier=${astraMeta.tier} role="${astraMeta.role}"`
          );
          if (astraMeta.tier !== "flagship") {
            throw new Error(`Expected codex:gpt-6.3-astra tier=flagship, got ${astraMeta.tier}`);
          }
        }
      }
      console.log(`[live-contract] -> Testing ${p.id} (${pickFastModel(p)})...`);
      rows.push(await exerciseProvider(origin, projectId, projDir, p));
    }
    const codexAfter = readCodexCacheMaxClientVersion();
    if (codexBefore.main && codexAfter.main && cmpSemver(codexAfter.main, codexBefore.main) < 0) {
      throw new Error(
        `Codex models_cache.json client_version regressed from ${codexBefore.main.join(".")} to ${codexAfter.main.join(".")}`
      );
    }
    if (codexBefore.max && codexAfter.main && cmpSemver(codexAfter.main, codexBefore.max) < 0 && cmpSemver(codexBefore.main || [0, 0, 0], codexBefore.max) >= 0) {
      throw new Error(
        `Codex models_cache.json downgraded below newest cache ${codexBefore.max.join(".")} -> ${codexAfter.main.join(".")}`
      );
    }

    console.log("\n=== VectoCode Real-CLI Live Contract Matrix ===");
    console.log("Provider | Model | Balanced | Plan (0 writes) | Full Auto | Negative Classifier");
    console.log("---|---|---|---|---|---");
    let anyFailed = false;
    for (const r of rows) {
      const fmt = (c) => (c.ok ? `PASS (${c.detail})` : `FAIL (${c.detail})`);
      console.log(
        `${r.provider} | ${r.model} | ${fmt(r.balanced)} | ${fmt(r.plan)} | ${fmt(r.fullAuto)} | ${fmt(r.negative)}`
      );
      if (!r.balanced.ok || !r.plan.ok || !r.fullAuto.ok || !r.negative.ok) {
        anyFailed = true;
      }
    }

    if (anyFailed) {
      console.error("\n[live-contract] FAILED: One or more real-CLI contract checks failed.");
      process.exitCode = 1;
    } else {
      console.log(`\n[live-contract] ALL ${rows.length} INSTALLED REAL CLI(S) PASSED ALL 4 CONTRACT CHECKS.`);
    }
  } finally {
    try {
      proc.kill();
    } catch {
      // ignore
    }
    await new Promise((r) => setTimeout(r, 400));
    try {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    } catch {
      // ignore Windows transient handle
    }
  }
}

main().catch((err) => {
  console.error("[live-contract] FATAL:", err?.stack || err);
  process.exit(1);
});
