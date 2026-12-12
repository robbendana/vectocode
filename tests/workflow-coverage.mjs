// Exercise the guard in UI-only and full distributions. Never change the checkout.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, appendFileSync, cpSync, readFileSync, writeFileSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ui = resolve(dirname(fileURLToPath(import.meta.url)), "../ui");
const root = mkdtempSync(resolve(tmpdir(), "vectocode-workflow-check-"));
const sandbox = resolve(root, "ui");
function run(...options) {
  const p = spawnSync(process.execPath, ["scripts/check-workflows.mjs", ...options], {
    cwd: sandbox,
    encoding: "utf8",
    timeout: 90000,
  });
  if (p.error) throw p.error;
  return p;
}
try {
  for (const name of ["scripts", "tsconfig.json", "src", "package.json"]) {
    cpSync(resolve(ui, name), resolve(sandbox, name), { recursive: true });
  }
  symlinkSync(realpathSync(resolve(ui, "node_modules")), resolve(sandbox, "node_modules"), "junction");
  const clean = run();
  assert.equal(clean.status, 0, clean.stderr);
  assert.match(clean.stdout, /Workflow coverage passed/);

  assert.match(clean.stdout, /reviewed endpoints \(UI-only\)/);
  const noServer = run("--with-server");
  assert.equal(noServer.status, 1);
  assert.match(noServer.stderr, /Missing server source/);

  const server = resolve(ui, "../crates/vectocode-server/src");
  const backend = resolve(root, "crates/vectocode-server/src");
  const full = existsSync(resolve(server, "lib.rs"));
  if (full) {
    cpSync(server, backend, {recursive:true});
    const joined = run("--with-server");
    assert.equal(joined.status, 0, joined.stderr);
    assert.doesNotMatch(joined.stdout, /UI-only/);
    console.log(joined.stdout.trim());
    const routes = resolve(backend, "review_board.rs");
    writeFileSync(routes, readFileSync(routes, "utf8").replace("post(save)", "put(replacement)"));
    appendFileSync(resolve(backend, "probe.rs"), [
      'fn routes() { Router::new().route("/api/fleet/probe", post(probe))',
      '.route(PATH, post(unnamed)) }',
    ].join("\n"));
  }

  const modes = resolve(sandbox, "src/modes.ts");
  writeFileSync(modes, readFileSync(modes, "utf8").replace('label: "VectoSpark"', 'label: "Probe"'));
  const inventory = resolve(sandbox, "scripts/workflows.json");
  const flows = JSON.parse(readFileSync(inventory, "utf8"));
  flows["review-copy"].check = "";
  flows["review-copy"].typo = [];
  writeFileSync(inventory, JSON.stringify(flows));
  appendFileSync(resolve(sandbox, "src/probe.ts"), [
    "const acts: Record<string, unknown> = {};",
    "acts['unmapped-probe'] = () => {};",
    "const html = '<button data-act=\"unknown-probe\">Open</button><input id=\"probe\">';",
    "document.addEventListener('probe-event', () => {});",
    "post('/api/fleet/probe');",
    "fetch('/api/review/revise', { method:'PUT' });",
    "acts[dynamic] = () => {};",
    "window.ononline = () => {};",
    "new ResizeObserver(() => {});",
    "document.createElement('textarea');",
    "const link = '<a href=\"/fixture\">Review</a>';",
  ].join("\n"));
  const parity = resolve(sandbox, "src/generated/parity.ts");
  const schema = readFileSync(parity, "utf8")
    .replace(/("key"\s*:\s*)"[^"]+"/, '$1"probe.setting"')
    .replace(/("aliases"\s*:\s*)\[[^\]]*\]/, '$1["/probe","/probe"]');
  writeFileSync(parity, schema);

  const changed = run();
  assert.equal(changed.status, 1, changed.stderr);
  for (const message of ["Unmapped actions unmapped-probe", "unknown action unknown-probe",
    "Unmapped fields probe.ts input", "Unmapped fields probe.ts creates textarea",
    "Unmapped fields probe.ts a", "Unmapped events probe.ts document probe-event",
    "Unmapped callbacks probe.ts window.ononline", "Unmapped callbacks probe.ts new ResizeObserver",
    "Unmapped settings probe.setting",
    "Unmapped commands", "Missing or renamed settings", "Missing or renamed commands",
    "Duplicate command or alias /probe", "needs a literal action identifier",
    "Unmapped requests probe.ts POST /api/fleet/probe", "has no matching server route for PUT /api/review/revise",
    "Unmapped choices MODES Quick -> Probe", "review-copy needs a title and an acceptance check",
    "review-copy has unknown inventory type typo",
    ...(full ? ["Unmapped endpoints PUT /api/review/assets", "Unmapped endpoints POST /api/fleet/probe",
      "Missing or renamed endpoints POST /api/review/assets", "needs a reviewable route and HTTP method"] : [])]) {
    assert.ok(changed.stderr.includes(message), changed.stderr);
  }
  console.log(clean.stdout.trim());
  console.log("Rejected changes to interactions, modes, requests, schema, command aliases and workflow metadata.");
  if (full) console.log("Rejected unmapped, dynamic, missing and changed server methods in a disposable copy.");
} finally {
  rmSync(root, { recursive: true, force: true });
}
