// Exercise the guard against a UI-only distribution. Never change the checkout.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, readFileSync, writeFileSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ui = resolve(dirname(fileURLToPath(import.meta.url)), "../ui");
const sandbox = mkdtempSync(resolve(tmpdir(), "vectocode-workflow-check-"));
function run() {
  const p = spawnSync(process.execPath, ["scripts/check-workflows.mjs"], {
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

  appendFileSync(resolve(sandbox, "src/probe.ts"), [
    "const acts: Record<string, unknown> = {};",
    "acts['unmapped-probe'] = () => {};",
    "const html = '<button data-act=\"unknown-probe\">Open</button><input id=\"probe\">';",
    "document.addEventListener('probe-event', () => {});",
    "window.ononline = () => {};",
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
    "Unmapped callbacks probe.ts window.ononline", "Unmapped settings probe.setting",
    "Unmapped commands", "Missing or renamed settings", "Missing or renamed commands",
    "Duplicate command or alias /probe"]) {
    assert.ok(changed.stderr.includes(message), changed.stderr);
  }
  console.log(clean.stdout.trim());
  console.log("Rejected unmapped UI sites, settings drift, command changes and duplicate aliases in an isolated copy.");
} finally {
  rmSync(sandbox, { recursive: true, force: true });
}
