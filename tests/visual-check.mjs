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
  console.log(`[visual] ${msg}`);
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

function findEdgeBinary() {
  if (process.env.EDGE_PATH && fs.existsSync(process.env.EDGE_PATH)) {
    return process.env.EDGE_PATH;
  }
  const candidates = [
    path.join(process.env["ProgramFiles(x86)"] || "", "Microsoft", "Edge", "Application", "msedge.exe"),
    path.join(process.env.ProgramFiles || "", "Microsoft", "Edge", "Application", "msedge.exe"),
    path.join(process.env.LOCALAPPDATA || "", "Microsoft", "Edge", "Application", "msedge.exe"),
    "/usr/bin/microsoft-edge",
    "/usr/bin/chromium",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
  ].filter(Boolean);
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  throw new Error("Microsoft Edge executable not found. Set EDGE_PATH.");
}

function resolveOutDir() {
  const idx = process.argv.indexOf("--out-dir");
  if (idx !== -1 && process.argv[idx + 1]) {
    return path.resolve(process.argv[idx + 1]);
  }
  if (process.env.SCREENSHOT_DIR) {
    return path.resolve(process.env.SCREENSHOT_DIR);
  }
  return path.join(os.tmpdir(), "vectocode-visual-shots");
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

async function waitForCdpTarget(cdpPort, timeoutMs = 15000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${cdpPort}/json/list`);
      if (res.ok) {
        const list = await res.json();
        const page = list.find((t) => t.type === "page" && t.webSocketDebuggerUrl);
        if (page) return page.webSocketDebuggerUrl;
      }
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`CDP target not ready on port ${cdpPort}`);
}

class CdpClient {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.nextId = 1;
    this.pending = new Map();
    this.events = [];
  }

  async connect() {
    await new Promise((resolve, reject) => {
      this.ws.addEventListener("open", resolve, { once: true });
      this.ws.addEventListener("error", reject, { once: true });
    });
    this.ws.addEventListener("message", (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(`${msg.error.code}: ${msg.error.message}`));
        else resolve(msg.result);
      } else if (msg.method) {
        this.events.push(msg);
      }
    });
  }

  send(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  async eval(expression) {
    const res = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (res.exceptionDetails) {
      throw new Error(`Eval exception: ${JSON.stringify(res.exceptionDetails)}`);
    }
    return res.result ? res.result.value : undefined;
  }

  close() {
    try {
      this.ws.close();
    } catch {
      // ignore
    }
  }
}

async function stopProc(proc) {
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

function createTempRepo(tempRoot) {
  const repoDir = path.join(tempRoot, "visual-repo");
  fs.mkdirSync(path.join(repoDir, "src"), { recursive: true });
  fs.writeFileSync(path.join(repoDir, "README.md"), "# VectoCode Visual Test\n");
  fs.writeFileSync(path.join(repoDir, "src", "app.ts"), "export const version = '0.1.0';\n");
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
  fs.writeFileSync(path.join(repoDir, "src", "app.ts"), "export const version = '0.1.1';\n");
  return repoDir;
}

async function saveShot(cdp, outDir, filename) {
  const { data } = await cdp.send("Page.captureScreenshot", { format: "png" });
  const target = path.join(outDir, filename);
  fs.writeFileSync(target, Buffer.from(data, "base64"));
  logStep(`Saved screenshot: ${target}`);
  return target;
}

function loadRegisteredActs() {
  const uiSrcDir = path.join(ROOT, "ui", "src");
  const reg = new Set();
  for (const name of fs.readdirSync(uiSrcDir)) {
    if (!name.endsWith(".ts")) continue;
    const src = fs.readFileSync(path.join(uiSrcDir, name), "utf8");
    for (const m of src.matchAll(/acts\[["']([^"']+)["']\]\s*=/g)) reg.add(m[1]);
    for (const m of src.matchAll(/acts\.([a-zA-Z0-9_]+)\s*=/g)) reg.add(m[1]);
  }
  return reg;
}

async function collectRenderedActs(cdp, seenActs) {
  const found = await cdp.eval(`(() => Array.from(document.querySelectorAll('[data-act]')).map((el) => el.getAttribute('data-act')).filter(Boolean))()`);
  for (const a of found || []) seenActs.add(a);
}

async function pressEscape(cdp) {
  await cdp.send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
    nativeVirtualKeyCode: 27,
  });
  await cdp.send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
    nativeVirtualKeyCode: 27,
  });
}

async function main() {
  const schema = JSON.parse(fs.readFileSync(path.join(ROOT, "docs", "PARITY-SCHEMA.json"), "utf8"));
  const registeredActs = loadRegisteredActs();
  assert.ok(registeredActs.size > 100, `Expected > 100 registered acts, found ${registeredActs.size}`);
  const seenActs = new Set();
  const binPath = findServerBinary();
  const edgePath = findEdgeBinary();
  const outDir = resolveOutDir();
  fs.mkdirSync(outDir, { recursive: true });

  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-visual-"));
  const dataDir = path.join(tempRoot, "data");
  const edgeProfile = path.join(tempRoot, "edge-profile");
  fs.mkdirSync(dataDir, { recursive: true });
  fs.mkdirSync(edgeProfile, { recursive: true });
  const repoDir = createTempRepo(tempRoot);

  const serverPort = await getFreePort();
  const cdpPort = await getFreePort();
  const baseUrl = `http://127.0.0.1:${serverPort}`;

  const serverProc = spawn(binPath, [], {
    cwd: ROOT,
    env: {
      ...process.env,
      VECTOCODE_PORT: String(serverPort),
      VECTOCODE_DATA_DIR: dataDir,
      VECTOCODE_TEST_ADAPTER: "1",
    },
    stdio: "ignore",
  });

  let edgeProc = null;
  let cdp = null;

  try {
    await waitForHealth(baseUrl);

    // Seed project, thread, artifact
    const projRes = await fetch(`${baseUrl}/api/projects`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: "vectocode-demo", path: repoDir }),
    });
    assert.equal(projRes.status, 201);
    const { project } = await projRes.json();

    const thrRes = await fetch(`${baseUrl}/api/threads`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ projectId: project.id, worktree: "main", title: "Phase 1 Review", gear: "VectoFlow" }),
    });
    assert.equal(thrRes.status, 201);
    const { thread } = await thrRes.json();

    const messageResponse = await fetch(`${baseUrl}/api/threads/${thread.id}/messages`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ content: "Inspect layout and verify tabs" }),
    });

    assert.ok(messageResponse.ok, "Message setup failed " + messageResponse.status);
    await fetch(`${baseUrl}/api/artifacts`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        projectId: project.id,
        threadId: thread.id,
        title: "Landing Preview",
        kind: "html",
        content: "<!doctype html><html><body style='margin:0;padding:24px;font-family:sans-serif;background:#111;color:#eee'><h1>VectoCode Live Preview</h1><p>Interactive review stage ready.</p><button style='padding:10px 18px;border-radius:8px;background:#f59e0b;color:#111;border:0'>Get Started</button></body></html>",
      }),
    });

    await fetch(`${baseUrl}/api/artifacts`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        projectId: project.id,
        threadId: thread.id,
        title: "Phase 1 Summary",
        kind: "markdown",
        content: "# VectoCode\n\nWorkbench ready for verification.",
      }),
    });

    edgeProc = spawn(
      edgePath,
      [
        "--headless=new",
        "--disable-gpu",
        "--disable-extensions", // Keep host extension errors out of the isolated test profile.
        "--no-first-run",
        "--no-default-browser-check",
        `--remote-debugging-port=${cdpPort}`,
        `--user-data-dir=${edgeProfile}`,
        "--window-size=1440,900",
        "about:blank",
      ],
      { stdio: "ignore" }
    );

    const wsUrl = await waitForCdpTarget(cdpPort);
    cdp = new CdpClient(wsUrl);
    await cdp.connect();

    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 1440,
      height: 900,
      deviceScaleFactor: 1,
      mobile: false,
    });

    await cdp.send("Page.navigate", { url: baseUrl });
    await new Promise((r) => setTimeout(r, 1500));

    // Check zero runtime errors / console errors
    const runtimeErrors = cdp.events.filter(
      (e) =>
        e.method === "Runtime.exceptionThrown" ||
        (e.method === "Runtime.consoleAPICalled" && e.params?.type === "error")
    );
    assert.equal(
      runtimeErrors.length,
      0,
      `Browser console/runtime errors detected: ${JSON.stringify(runtimeErrors)}`
    );

    // Verify 3-column layout, 6 right-panel tabs (incl. Browser), expand button, & 30px terminal bar
    const layoutReport = await cdp.eval(`(() => {
      const text = document.body.innerText || '';
      const tabLabels = ['Work', 'Files', 'Changes', 'Browser', 'Context', 'Review'];
      const foundTabs = tabLabels.filter((lbl) => {
        return Array.from(document.querySelectorAll('button, [role="tab"]')).some(
          (el) => (el.textContent || '').trim() === lbl
        );
      });
      const overflow = document.documentElement.scrollWidth > window.innerWidth + 1;
      const hasTerminalBar = Array.from(document.querySelectorAll('button, [role="button"], div')).some(
        (el) => (el.textContent || '').trim().startsWith('Terminal') && el.getBoundingClientRect().height >= 24
      );
      const gearCardCount = document.querySelectorAll('.gear-card').length;
      const nestedCardCount = document.querySelectorAll('.ctx-card .ctx-card, .set-card .set-card').length;
      const defaultBadges = Array.from(document.querySelectorAll('.badge')).filter(
        (el) => (el.textContent || '').trim().toLowerCase() === 'default'
      ).length;
      const termText = (document.querySelector('#term-dock, #term-bar')?.innerText || '');
      const hasWsTerminalText = termText.includes('/ws/terminal');
      const hasComposer = !!document.querySelector('textarea');
      const statusLineText = (document.querySelector('.status-line')?.innerText || '').trim();
      const unexpandedStatusTokens = statusLineText.match(/\{[a-zA-Z0-9_]+\}/g) || [];
      const rp = document.querySelector('#rp');
      const rpRect = rp ? rp.getBoundingClientRect() : null;
      const rpExpandBtn = document.querySelector('[data-testid="rp-expand"]');
      const hasRpExpand = !!rpExpandBtn;
      const rpTabsClipped = !!(rpRect && [...document.querySelectorAll('#rp-tabs .rp-tab'), rpExpandBtn].some((el) => {
        if (!el) return false;
        const r = el.getBoundingClientRect();
        return r.width > 0 && r.right > rpRect.right + 1;
      }));
      return {
        bodyLen: text.trim().length,
        foundTabs,
        overflow,
        hasTerminalBar,
        gearCardCount,
        nestedCardCount,
        defaultBadges,
        hasWsTerminalText,
        hasComposer,
        statusLineText,
        unexpandedStatusTokens,
        hasRpExpand,
        rpTabsClipped,
        scrollWidth: document.documentElement.scrollWidth,
        innerWidth: window.innerWidth,
      };
    })()`);

    assert.ok(layoutReport.bodyLen > 40, "App rendered blank body");
    assert.deepEqual(
      layoutReport.foundTabs,
      ["Work", "Files", "Changes", "Browser", "Context", "Review"],
      `Missing right-panel tabs. Found: ${JSON.stringify(layoutReport.foundTabs)}`
    );
    assert.equal(layoutReport.overflow, false, `Desktop horizontal overflow: ${JSON.stringify(layoutReport)}`);
    assert.ok(layoutReport.hasTerminalBar, "Expandable Terminal bar not found");
    assert.equal(layoutReport.gearCardCount, 0, `Launch screen must have 0 .gear-card slop tiles, found ${layoutReport.gearCardCount}`);
    assert.equal(layoutReport.nestedCardCount, 0, `Found nested double-card containers: ${layoutReport.nestedCardCount}`);
    assert.equal(layoutReport.defaultBadges, 0, `Found 'default' badge pills on workbench: ${layoutReport.defaultBadges}`);
    assert.equal(layoutReport.hasWsTerminalText, false, "Bottom Terminal bar must NOT display raw '/ws/terminal' route text");
    assert.ok(layoutReport.hasComposer, "Prompt composer textarea not found");
    assert.equal(
      layoutReport.unexpandedStatusTokens.length,
      0,
      `Bottom .status-line has unexpanded template tokens (${layoutReport.statusLineText}): ${JSON.stringify(layoutReport.unexpandedStatusTokens)}`
    );
    assert.ok(layoutReport.hasRpExpand, "[data-testid='rp-expand'] button not found");
    assert.equal(
      layoutReport.rpTabsClipped,
      false,
      "Right-panel tabs or [data-testid='rp-expand'] clipped past #rp right edge"
    );

    // Click each right-panel tab to verify live rendering; inspect Browser tab & full-workspace expansion
    let browserAudit = null;
    let expandAudit = null;
    let rpExpandedShot = null;
    for (const tabName of ["Files", "Changes", "Browser", "Context", "Review", "Work"]) {
      await cdp.eval(`(() => {
        const btn = Array.from(document.querySelectorAll('button, [role="tab"]')).find(
          (el) => (el.textContent || '').trim() === ${JSON.stringify(tabName)}
        );
        if (btn) btn.click();
      })()`);
      await new Promise((r) => setTimeout(r, 280));
      if (tabName === "Browser") {
        browserAudit = await cdp.eval(`(() => {
          const pane = document.querySelector('[data-testid="browser-pane"]');
          const urlInput = document.querySelector('#brw-url');
          const canvas = document.querySelector('#brw-canvas, [data-testid="browser-pane"] canvas');
          const inspectBtn = pane
            ? pane.querySelector('.brw-options [data-testid="brw-inspect-pc"]')
            : null;
          return {
            hasPane: !!pane,
            hasUrl: !!urlInput,
            hasCanvas: !!canvas,
            hasInspectBtn: /screen snapshot/i.test(inspectBtn?.textContent || '') &&
              /whole monitor/i.test(inspectBtn?.textContent || ''),
            hasNewTab: !!pane?.querySelector('[data-act="brw-new-tab"]'),
          };
        })()`);
        assert.ok(
          browserAudit.hasPane && browserAudit.hasUrl && browserAudit.hasCanvas && browserAudit.hasInspectBtn && browserAudit.hasNewTab,
          `Browser tab incomplete: ${JSON.stringify(browserAudit)}`
        );

        // Expand right panel to full workspace width and verify >= 85% viewport width
        await cdp.eval(`(() => {
          const btn = document.querySelector('[data-testid="rp-expand"]');
          if (btn) btn.click();
        })()`);
        await new Promise((r) => setTimeout(r, 280));
        expandAudit = await cdp.eval(`(() => {
          const rp = document.querySelector('#rp');
          const rpWidth = rp ? Math.round(rp.getBoundingClientRect().width) : 0;
          const vw = window.innerWidth;
          return {
            hasBodyClass: document.body.classList.contains('rp-expanded'),
            rpWidth,
            vw,
            ratio: vw > 0 ? rpWidth / vw : 0,
          };
        })()`);
        assert.ok(expandAudit.hasBodyClass, "body.rp-expanded class not set after clicking [data-testid='rp-expand']");
        assert.ok(
          expandAudit.ratio >= 0.85,
          `Expanded right panel must be >= 85% of viewport width, got ${expandAudit.rpWidth}/${expandAudit.vw} (${(expandAudit.ratio * 100).toFixed(1)}%)`
        );
        rpExpandedShot = await saveShot(cdp, outDir, "desktop-rp-expanded.png");

        // Collapse right panel back to split view
        await cdp.eval(`(() => {
          const btn = document.querySelector('[data-testid="rp-expand"]');
          if (btn) btn.click();
        })()`);
        await new Promise((r) => setTimeout(r, 220));
        const restored = await cdp.eval(`(() => !document.body.classList.contains('rp-expanded'))()`);
        assert.ok(restored, "Clicking [data-testid='rp-expand'] again must restore split view");
      }
    }

    const desktopShot = await saveShot(cdp, outDir, "desktop-workbench.png");
    await collectRenderedActs(cdp, seenActs);

    // Test expandable terminal bar
    await cdp.eval(`(() => {
      const btn = Array.from(document.querySelectorAll('button, [role="button"]')).find(
        (el) => (el.textContent || '').trim().startsWith('Terminal')
      );
      if (btn) btn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 350));
    // Collapse back
    await cdp.eval(`(() => {
      const btn = Array.from(document.querySelectorAll('button, [role="button"]')).find(
        (el) => (el.textContent || '').trim().startsWith('Terminal')
      );
      if (btn) btn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 200));

    // Verify the three branded modes and the legacy Director routing aliases.
    const gearMenuAudit = await cdp.eval(`(() => {
      const btn = document.querySelector('#gear-btn');
      if (btn) btn.click();
      return new Promise((resolve) => {
        setTimeout(() => {
          const menu = document.querySelector('#menu-gear');
          const items = Array.from(menu?.querySelectorAll('[data-act="pick-gear"]') || []).map(
            (el) => el.getAttribute('data-id') || (el.textContent || '').trim()
          );
          const text = menu?.innerText || '';
          if (btn) btn.click();
          resolve({ foundBtn: !!btn, foundMenu: !!menu, items, text });
        }, 120);
      });
    })()`);
    assert.ok(gearMenuAudit.foundBtn && gearMenuAudit.foundMenu, `Composer gear button/menu missing: ${JSON.stringify(gearMenuAudit)}`);
    assert.ok(
      ["VectoSpark", "VectoFleet"].every(label => gearMenuAudit.text.includes(label)) && gearMenuAudit.items.length === 2 && !gearMenuAudit.items.includes("Orchestrator"),
      `Composer gear picker (#menu-gear) should expose strictly 2 modes (VectoSpark, VectoFleet): ${JSON.stringify(gearMenuAudit)}`
    );

    // Open '/' command menu
    const slashCount = await cdp.eval(`(() => {
      const ta = document.querySelector('textarea');
      if (!ta) return 0;
      const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
      setter.call(ta, '/');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      return new Promise((resolve) => {
        setTimeout(() => {
          resolve(document.querySelectorAll('[data-command]').length);
        }, 200);
      });
    })()`);
    assert.ok(slashCount === 15, `Expected 15 [data-command] entries in / menu, got ${slashCount}`);
    const slashShot = await saveShot(cdp, outDir, "desktop-slash-menu.png");

    // Clear '/' and open Settings view
    await cdp.eval(`(() => {
      const ta = document.querySelector('textarea');
      if (ta) {
        const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
        setter.call(ta, '');
        ta.dispatchEvent(new Event('input', { bubbles: true }));
      }
      const settingsBtn = Array.from(document.querySelectorAll('button, [role="button"], a')).find(
        (el) => (el.textContent || '').trim().includes('Settings')
      );
      if (settingsBtn) settingsBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 400));

    const settingsShellAudit = await cdp.eval(`(() => {
      const shell = document.querySelector('.settings-shell');
      const rail = document.querySelector('.settings-rail');
      const search = document.querySelector('#settings-search');
      const visiblePanes = Array.from(document.querySelectorAll('.set-pane')).filter(
        (el) => !el.hidden && getComputedStyle(el).display !== 'none'
      );
      const nestedCards = document.querySelectorAll('.settings-page .ctx-card .ctx-card, .settings-page .set-card .set-card').length;
      return {
        hasShell: !!shell,
        hasRail: !!rail,
        hasSearch: !!search,
        visiblePaneCount: visiblePanes.length,
        nestedCards,
      };
    })()`);
    assert.ok(
      settingsShellAudit.hasShell && settingsShellAudit.hasRail && settingsShellAudit.hasSearch,
      `Settings 2-column shell/rail/search missing: ${JSON.stringify(settingsShellAudit)}`
    );
    assert.equal(
      settingsShellAudit.visiblePaneCount,
      1,
      `Settings with empty search must display only 1 visible .set-pane, found ${settingsShellAudit.visiblePaneCount}`
    );
    assert.equal(
      settingsShellAudit.nestedCards,
      0,
      `Settings must have 0 nested double-card boxes, found ${settingsShellAudit.nestedCards}`
    );

    const settingsKeysFound = await cdp.eval(`(() => {
      return Array.from(document.querySelectorAll('[data-setting-key]')).map((el) =>
        el.getAttribute('data-setting-key')
      );
    })()`);
    const foundSet = new Set(settingsKeysFound);
    const missingInDom = schema.settings.map((s) => s.key).filter((k) => !foundSet.has(k));
    assert.equal(
      missingInDom.length,
      0,
      `Settings DOM missing [data-setting-key] controls for: ${missingInDom.join(", ")}`
    );
    const voiceSettingsAudit = await cdp.eval(`(() => ({
      hasSection: !!document.querySelector('[data-testid="voice-settings"]'),
      hasGemini: !!document.querySelector('[data-testid="voice-provider-gemini_live"]'),
      hasOpenai: !!document.querySelector('[data-testid="voice-provider-openai_realtime"]'),
      hasXai: !!document.querySelector('[data-testid="voice-provider-xai_realtime"]'),
      hasLocal: !!document.querySelector('[data-testid="voice-provider-local_whisper_piper"]'),
      hasSpeaker: !!document.querySelector('[data-testid="voice-speaker"]'),
      hasSpeed: !!document.querySelector('[data-testid="voice-speed"]'),
    }))()`);
    assert.ok(
      voiceSettingsAudit.hasSection &&
        voiceSettingsAudit.hasGemini &&
        voiceSettingsAudit.hasOpenai &&
        voiceSettingsAudit.hasXai &&
        voiceSettingsAudit.hasLocal &&
        voiceSettingsAudit.hasSpeaker &&
        voiceSettingsAudit.hasSpeed,
      `Settings Live voice controls incomplete: ${JSON.stringify(voiceSettingsAudit)}`
    );
    const defaultPillCount = await cdp.eval(`(() => {
      return Array.from(document.querySelectorAll('.settings-page .badge, .settings-page .prov, .settings-page [class*="prov"], .left-panel .badge, #center .badge, #rp .badge')).filter(
        (el) => (el.textContent || '').trim().toLowerCase() === 'default'
      ).length;
    })()`);
    assert.equal(defaultPillCount, 0, `Settings must show 0 'default' provenance pills, found ${defaultPillCount}`);
    const settingsShot = await saveShot(cdp, outDir, "desktop-settings.png");
    await collectRenderedActs(cdp, seenActs);

    // Navigate Settings rail to GitHub, Connectors, and Vault sections and verify each mounts visibly
    async function openSettingsSectionAndVerify(labelRe, dataSecNames, testIdSelector) {
      await cdp.eval(`(() => {
        const rail = document.querySelector('.settings-rail');
        if (!rail) return;
        const btns = Array.from(rail.querySelectorAll('button, [role="tab"], [data-sec], [data-settings-sec]'));
        const wanted = ${JSON.stringify(dataSecNames)};
        const btn = btns.find((b) => {
          const sec = b.getAttribute('data-sec') || b.getAttribute('data-settings-sec') || '';
          if (wanted.includes(sec)) return true;
          return ${labelRe}.test((b.textContent || '').trim());
        });
        if (btn) btn.click();
      })()`);
      await new Promise((r) => setTimeout(r, 300));
      const vis = await cdp.eval(`(() => {
        const el = document.querySelector(${JSON.stringify(testIdSelector)});
        return {
          found: !!el,
          visible: !!(el && el.offsetParent !== null && getComputedStyle(el).display !== 'none'),
        };
      })()`);
      assert.ok(vis.found && vis.visible, `Settings section ${testIdSelector} not visible: ${JSON.stringify(vis)}`);
    }

    await openSettingsSectionAndVerify("/github/i", ["github"], '[data-testid="github-settings"]');
    const settingsGithubShot = await saveShot(cdp, outDir, "desktop-settings-github.png");

    await openSettingsSectionAndVerify("/connectors/i", ["connectors"], '[data-testid="connectors-settings"]');
    const connRawStatus = await cdp.eval(`(() => {
      const txt = document.querySelector('[data-testid="connectors-settings"]')?.innerText || '';
      return txt.includes('not_set_up');
    })()`);
    assert.equal(connRawStatus, false, "Connectors view must not display raw snake_case 'not_set_up'");
    const settingsConnectorsShot = await saveShot(cdp, outDir, "desktop-settings-connectors.png");

    await openSettingsSectionAndVerify("/vault|passwords|logins/i", ["vault"], '[data-testid="vault-passwords"]');
    const settingsVaultShot = await saveShot(cdp, outDir, "desktop-settings-vault.png");

    // Only synthetic credentials. Keep every vault request inside the page and
    // hold one reveal until the user has left the login list.
    const vaultBoundaryAudit = await cdp.eval(`(async () => {
      const savedFetch = window.fetch;
      const q = selector => document.querySelector(selector);
      const settings = () => q('#sidebar [data-act="nav"][data-view="settings"]').click();
      const show = '[data-act="vp-toggle-secret"][data-id="visual-fixture"]';
      const tick = () => new Promise(resolve => setTimeout(resolve, 25));
      const until = async condition => {
        for (let i = 0; i < 80; i++) { if (condition()) return; await tick(); }
        throw new Error('Vault fixture did not settle');
      };
      let releaseReveal, releaseSave, saves = 0;
      window.fetch = async (input, init) => {
        const path = new URL(input.url || input, location.href).pathname;
        if (path === '/api/passwords') return Response.json({entries:[{id:'visual-fixture', name:'Sample login'}]});
        if (path === '/api/passwords/visual-fixture/secret') {
          await new Promise(resolve => { releaseReveal = resolve; });
          return Response.json({password:'synthetic'});
        }
        if (path === '/api/vault/secrets/VISUAL_SAMPLE') {
          saves++;
          await new Promise(resolve => { releaseSave = resolve; });
          return Response.json({ok:true});
        }
        if (path.startsWith('/api/passwords') || path.startsWith('/api/vault/')) return Response.json({secrets:[]});
        return savedFetch(input, init);
      };
      try {
        settings();
        await until(() => !!q(show));
        q(show).click();
        await until(() => !!releaseReveal);
        q('[data-act="vp-tab"][data-tab="keys"]').click();
        releaseReveal();
        await tick();
        q('[data-act="vp-tab"][data-tab="passwords"]').click();
        const hidden = !q('[data-testid="vault-revealed-secret"]');
        q('[data-act="vp-tab"][data-tab="keys"]').click();
        for (const [id, value] of [['#vp-sec-name','VISUAL_SAMPLE'], ['#vp-sec-val','sample']]) {
          q(id).value = value;
          q(id).dispatchEvent(new Event('input', {bubbles:true}));
        }
        for (let i = 0; i < 2; i++) q('#vp-sec-val').dispatchEvent(new KeyboardEvent('keydown', {key:'Enter', bubbles:true}));
        await until(() => !!releaseSave);
        releaseSave();
        await until(() => !q('#vp-sec-val').disabled);
        return {hidden, savedOnce:saves === 1, cleared:q('#vp-sec-val').value === ''};
      } finally {
        releaseReveal?.();
        releaseSave?.();
        window.fetch = savedFetch;
        q('[data-act="vp-tab"][data-tab="passwords"]')?.click();
        settings();
      }
    })()`);
    assert.ok(Object.values(vaultBoundaryAudit).every(Boolean), `Vault audit failed: ${JSON.stringify(vaultBoundaryAudit)}`);

    // Verify #settings-search live filtering narrows rows and clearing restores 1 visible pane
    const searchFilterAudit = await cdp.eval(`(() => {
      const input = document.querySelector('#settings-search');
      if (!input) return { found: false };
      const allRows = Array.from(document.querySelectorAll('.set-row')).length;
      const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
      setter.call(input, 'shield');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      return new Promise((resolve) => {
        setTimeout(() => {
          const visRows = Array.from(document.querySelectorAll('.set-row')).filter(
            (el) => !el.hidden && getComputedStyle(el).display !== 'none' && el.offsetParent !== null
          ).length;
          setter.call(input, '');
          input.dispatchEvent(new Event('input', { bubbles: true }));
          setTimeout(() => {
            const visPanesAfterClear = Array.from(document.querySelectorAll('.set-pane')).filter(
              (el) => !el.hidden && getComputedStyle(el).display !== 'none'
            ).length;
            resolve({ found: true, allRows, visRows, visPanesAfterClear });
          }, 150);
        }, 150);
      });
    })()`);
    assert.ok(searchFilterAudit.found, "#settings-search input missing");
    assert.ok(
      searchFilterAudit.visRows > 0 && searchFilterAudit.visRows < searchFilterAudit.allRows,
      `#settings-search filtering failed: ${JSON.stringify(searchFilterAudit)}`
    );
    assert.equal(
      searchFilterAudit.visPanesAfterClear,
      1,
      `Clearing #settings-search must restore 1 visible pane, got ${searchFilterAudit.visPanesAfterClear}`
    );

    // --- Phase 2 Interactive Review Checks ---
    logStep("Running Phase 2 interactive review CDP checks...");
    // Navigate back to active thread in center column
    const chatReady = await cdp.eval(`(async () => {
      const chatBtn = document.querySelector('#sidebar [data-act="open-thread"][data-id="${thread.id}"]');
      if (!chatBtn) return "missing chat";
      chatBtn.click();
      for (let i=0; i<80; i++) {
        if (document.querySelector('#thread-col .lead-text')?.innerText.trim().length >= 8) return "ready";
        await new Promise(resolve => setTimeout(resolve,100));
      }
      return document.querySelector("#thread-col")?.innerText?.slice(0,120) || "no messages";
    })()`);
    assert.equal(chatReady,"ready","Opening stored chat failed · " + chatReady);

    // 1) Highlight-to-reply popover in center thread
    const highlightState = await cdp.eval(`(() => {
      const candidates = Array.from(document.querySelectorAll('#thread-col .lead-text'));
      let textNode = null;
      for (const el of candidates) {
        const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        let n;
        while ((n = walker.nextNode())) {
          if (n.textContent && n.textContent.trim().length >= 8) {
            textNode = n;
            break;
          }
        }
        if (textNode) break;
      }
      if (!textNode) return { foundText: false, popoverVisible: false };
      const range = document.createRange();
      range.setStart(textNode, 0);
      range.setEnd(textNode, Math.min(textNode.textContent.length, 16));
      const sel = window.getSelection();
      sel.removeAllRanges();
      sel.addRange(range);
      document.dispatchEvent(new Event('selectionchange', { bubbles: true }));
      const targetEl = textNode.parentElement;
      if (targetEl) {
        const rect = targetEl.getBoundingClientRect();
        targetEl.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, clientX: rect.left + 20, clientY: rect.top + 10 }));
      }
      return new Promise((resolve) => {
        setTimeout(() => {
          const pop = document.querySelector('[data-testid="highlight-popover"]');
          resolve({ foundText: true, popoverVisible: !!pop });
        }, 450);
      });
    })()`);
    assert.ok(highlightState.foundText, "Could not find selectable assistant/thread text for highlight test");
    assert.ok(highlightState.popoverVisible, "[data-testid='highlight-popover'] did not appear on text selection");
    const highlightShot = await saveShot(cdp, outDir, "desktop-phase2-highlight.png");

    // Click "Quote in chat" or dismiss popover cleanly
    await cdp.eval(`(() => {
      const pop = document.querySelector('[data-testid="highlight-popover"]');
      if (!pop) return;
      const quoteBtn = Array.from(pop.querySelectorAll('button')).find((b) =>
        /quote/i.test(b.textContent || '')
      );
      if (quoteBtn) quoteBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 200));

    // 2) Inline diff comment bubble in Changes tab
    await cdp.eval(`(() => {
      const btn = Array.from(document.querySelectorAll('button, [role="tab"]')).find(
        (el) => (el.textContent || '').trim() === 'Changes'
      );
      if (btn) btn.click();
    })()`);

    const diffCommentReady = await cdp.eval(`(() => {
      return new Promise((resolve) => {
        let tries = 0;
        const tick = () => {
          const commentBtn = document.querySelector('[data-act="cmt-open"][data-kind="diff_hunk"]') ||
            document.querySelector('[data-act="cmt-open"]');
          if (commentBtn) {
            commentBtn.click();
            resolve({ found: true });
            return;
          }
          if (++tries >= 20) {
            resolve({ found: false, rpText: (document.querySelector('#right-col, .rp-scroll')?.textContent || '').slice(0, 200) });
            return;
          }
          setTimeout(tick, 100);
        };
        tick();
      });
    })()`);
    assert.ok(diffCommentReady.found, `Inline diff comment trigger not found in Changes tab: ${JSON.stringify(diffCommentReady)}`);
    await new Promise((r) => setTimeout(r, 250));
    const changesCommentShot = await saveShot(cdp, outDir, "desktop-phase2-changes-comment.png");

    // 3) Outputs live sandboxed HTML preview + Desktop/Phone toggle + numbered pins + Send batch + Approve/Changes/Reject
    await cdp.eval(`(() => {
      const btn = Array.from(document.querySelectorAll('button, [role="tab"]')).find(
        (el) => (el.textContent || '').trim() === 'Review'
      );
      if (btn) btn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 500));

    const previewAudit = await cdp.eval(`(async () => {
      // Select the specific artifact button, even when the Markdown fixture
      // sorts first. A parent container with matching text is not clickable.
      const started = performance.now();
      let iframe;
      while (performance.now() - started < 5000) {
        iframe = document.querySelector('iframe[title="Landing Preview"][sandbox]');
        if (iframe) break;
        const item = Array.from(document.querySelectorAll('button[data-act="open-art"]')).find(
          el => el.querySelector('strong')?.textContent.trim() === 'Landing Preview'
        );
        if (item && item.getAttribute('aria-pressed') !== 'true') item.click();
        await new Promise(r => setTimeout(r, 60));
      }
      const sandbox = iframe ? (iframe.getAttribute('sandbox') || '') : '';
      const hasPhoneToggle = Array.from(document.querySelectorAll('button')).some((b) =>
        /phone|mobile/i.test(b.textContent || '')
      );
      const hasApprove = Array.from(document.querySelectorAll('button')).some((b) =>
        /^approve$/i.test((b.textContent || '').trim())
      );
      const hasChanges = Array.from(document.querySelectorAll('button')).some((b) =>
        /request changes/i.test((b.textContent || '').trim())
      );
      const hasReject = Array.from(document.querySelectorAll('button')).some((b) =>
        /^reject$/i.test((b.textContent || '').trim())
      );
      return {
        hasIframe: !!iframe,
        sandbox,
        unsafeSameOrigin: sandbox.includes('allow-same-origin'),
        hasPhoneToggle,
        hasApprove,
        hasChanges,
        hasReject,
      };
    })()`);
    assert.ok(previewAudit.hasIframe, "Outputs live HTML preview must render inside <iframe sandbox>");
    assert.equal(previewAudit.unsafeSameOrigin, false, "Preview iframe must NEVER include allow-same-origin");
    assert.ok(previewAudit.hasPhoneToggle, "Desktop/Phone toggle missing in Outputs");
    assert.ok(previewAudit.hasApprove && previewAudit.hasChanges && previewAudit.hasReject, "Approve / Request Changes / Reject buttons missing in Outputs");

    // Toggle Phone preview briefly, then back to Desktop, then enable Drop Pin mode and drop 2 pins
    await cdp.eval(`(() => {
      const phoneBtn = Array.from(document.querySelectorAll('button')).find((b) =>
        /phone|mobile/i.test(b.textContent || '')
      );
      if (phoneBtn) phoneBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 200));
    await cdp.eval(`(() => {
      const desktopBtn = Array.from(document.querySelectorAll('button')).find((b) =>
        /^desktop$/i.test((b.textContent || '').trim())
      );
      if (desktopBtn) desktopBtn.click();
      const pinBtn = document.querySelector('[data-testid="drop-pin"]') ||
        Array.from(document.querySelectorAll('button')).find((b) =>
          /^drop pin$/i.test((b.textContent || '').trim())
        );
      if (pinBtn) pinBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 250));

    // Drop 2 pins on the preview overlay/stage
    for (const [idx, coords] of [[1, [0.35, 0.30]], [2, [0.65, 0.55]]]) {
      await cdp.eval(`(() => {
        const stage = document.querySelector('.pin-layer.on') ||
          document.querySelector('[data-testid="pin-overlay"], [data-testid="preview-stage"]') ||
          (document.querySelector('iframe[sandbox]') ? document.querySelector('iframe[sandbox]').parentElement : null);
        if (!stage) return false;
        const rect = stage.getBoundingClientRect();
        const x = rect.left + rect.width * ${coords[0]};
        const y = rect.top + rect.height * ${coords[1]};
        stage.dispatchEvent(new MouseEvent('click', { bubbles: true, clientX: x, clientY: y }));
        return true;
      })()`);
      await new Promise((r) => setTimeout(r, 250));
      await cdp.eval(`(() => {
        const input = document.querySelector('#pin-text, [data-testid="pin-popover"] textarea, [data-testid="pin-popover"] input');
        if (input) {
          const proto = input.tagName === 'TEXTAREA' ? window.HTMLTextAreaElement.prototype : window.HTMLInputElement.prototype;
          const setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
          setter.call(input, 'Pin feedback #' + ${idx});
          input.dispatchEvent(new Event('input', { bubbles: true }));
        }
        const saveBtn = document.querySelector('[data-act="pin-save"]') ||
          Array.from(document.querySelectorAll('button')).find((b) =>
            /save|add pin|add draft|keep/i.test((b.textContent || '').trim())
          );
        if (saveBtn) saveBtn.click();
      })()`);
      await new Promise((r) => setTimeout(r, 350));
    }

    const pinAudit = await cdp.eval(`(() => {
      const pins = Array.from(document.querySelectorAll('[data-pin-number]')).map((el) =>
        el.getAttribute('data-pin-number')
      );
      const batchBtns = Array.from(document.querySelectorAll('[data-testid="send-batch-comments"]')).filter(
        (el) => el.offsetParent !== null
      );
      return {
        pins,
        visibleBatchCount: batchBtns.length,
        hasBatchBtn: batchBtns.length > 0,
        batchText: batchBtns[0] ? (batchBtns[0].textContent || '').trim() : '',
      };
    })()`);
    assert.ok(pinAudit.pins.includes("1") && pinAudit.pins.includes("2"), `Expected pins 1 and 2, got: ${JSON.stringify(pinAudit.pins)}`);
    assert.ok(pinAudit.hasBatchBtn, "[data-testid='send-batch-comments'] button missing");
    assert.ok(pinAudit.visibleBatchCount <= 1, `Expected at most 1 visible 'Send N comments' bar, found ${pinAudit.visibleBatchCount}`);

    const outputsPinsShot = await saveShot(cdp, outDir, "desktop-phase2-outputs-pins.png");

    // Click Send batch comments and verify thread updates
    await cdp.eval(`(() => {
      const batchBtn = document.querySelector('[data-testid="send-batch-comments"]');
      if (batchBtn) batchBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 450));

    const batchSentInThread = await cdp.eval(`(() => {
      return (document.body.innerText || '').includes('Pin feedback #1');
    })()`);
    assert.ok(batchSentInThread, "Sent batch pin feedback did not appear in center thread");

    // Click Approve decision and verify status updates
    await cdp.eval(`(() => {
      const approveBtn = document.querySelector('[data-testid="decide-approve"]');
      if (approveBtn) approveBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 350));

    // Verify EN <-> ES language switcher (including #sidebar New Chat <-> Nuevo chat & Settings <-> Ajustes)
    const langSwitch = await cdp.eval(`(() => {
      const toggle = document.querySelector('[data-testid="language-toggle"]');
      if (!toggle) return { found: false };
      toggle.click();
      return new Promise((resolve) => {
        const t0 = Date.now();
        const waitEs = () => {
          const docLang = document.documentElement.lang;
          const sbText = document.querySelector('#sidebar')?.innerText || '';
          const rpTabs = document.querySelector('#rp-tabs')?.innerText || '';
          const esOk = docLang === 'es' && sbText.includes('Nuevo chat') && sbText.includes('Ajustes') && rpTabs.includes('Trabajo');
          if (esOk || Date.now() - t0 >= 1200) {
            toggle.click();
            const t1 = Date.now();
            const waitEn = () => {
              const sbEn = document.querySelector('#sidebar')?.innerText || '';
              const enOk = document.documentElement.lang === 'en' && sbEn.includes('New Chat') && sbEn.includes('Settings');
              if (enOk || Date.now() - t1 >= 1200) {
                resolve({ found: true, docLang, sbText: sbText.slice(0, 140), rpTabs, esOk, enOk, esMs: Date.now() - t0 });
                return;
              }
              setTimeout(waitEn, 50);
            };
            setTimeout(waitEn, 50);
            return;
          }
          setTimeout(waitEs, 50);
        };
        setTimeout(waitEs, 50);
      });
    })()`);
    assert.ok(langSwitch.found, "[data-testid='language-toggle'] missing");
    assert.ok(langSwitch.esOk && langSwitch.enOk, `EN/ES switch check failed: ${JSON.stringify(langSwitch)}`);

    // --- Phase 3/5 Clean Minimalist Voice Dock & Transcript Checks ---
    logStep("Running clean Voice Dock & Transcript CDP checks...");
    const voiceDockState = await cdp.eval(`(() => {
      const trigger = document.querySelector('[data-testid="voice-toggle"], [data-testid="voice-mic"]') ||
        Array.from(document.querySelectorAll('button')).find((b) =>
          /voice|live voice/i.test(b.getAttribute('aria-label') || b.getAttribute('title') || b.textContent || '')
        );
      let dock = document.querySelector('[data-testid="voice-dock"]');
      if ((!dock || dock.offsetParent === null) && trigger) trigger.click();
      return new Promise((resolve) => {
        setTimeout(async () => {
          dock = document.querySelector('[data-testid="voice-dock"]');
          const startBtn = dock?.querySelector('[data-testid="voice-start"]');
          if (startBtn) startBtn.click();
          // Trigger one real backend voice dispatch so transcript summary & drawer have turns
          try {
            await fetch('/api/voice/dispatch', {
              method: 'POST',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({
                projectId: ${JSON.stringify(project.id)},
                threadId: ${JSON.stringify(thread.id)},
                transcript: "So, what is waiting?",
                gear: "Quick",
                requireConfirmOnExternal: true,
              }),
            });
          } catch {}
          setTimeout(() => {
            dock = document.querySelector('[data-testid="voice-dock"]');
            const micBtn = dock?.querySelector('[data-testid="voice-mute-mic"]');
            const spkBtn = dock?.querySelector('[data-testid="voice-mute-agent"]');
            const spdBtn = dock?.querySelector('[data-testid="voice-speed-btn"]');
            const colBtn = dock?.querySelector('[data-testid="voice-collapse-toggle"]');
            const endBtn = dock?.querySelector('[data-testid="voice-stop"]');
            const dockText = dock ? (dock.innerText || '') : '';
            const controlNames = [micBtn, spkBtn, spdBtn, colBtn, endBtn].map((b) => (b?.getAttribute('aria-label') || b?.innerText || '').trim());
            const forbidden = ['Hands-free', 'Push to speak', 'Status & tools', 'Mute Mic', 'Mute AI', 'Gemini Live WS', 'Readout', 'MIC', 'COORDINATOR']
              .filter((w) => w === 'MIC' ? /\bMIC\b/.test(dockText) : dockText.toLowerCase().includes(w.toLowerCase()));
            const hasListeningPill = Array.from(dock?.querySelectorAll('.badge, .vd-pill, .pill') || [])
              .some((el) => /listening/i.test(el.textContent || ''));
            // Clear toasts so screenshots are unobstructed
            document.querySelectorAll('#toasts > *').forEach((n) => n.remove());
            const dockWidth = dock ? Math.round(dock.getBoundingClientRect().width) : 0;
            const centerWidth = Math.round(document.querySelector('#center')?.getBoundingClientRect().width || 0);
            const width = Math.round(dock?.querySelector('.voice-view')?.getBoundingClientRect().width || 0);
            const mark = dock?.querySelector('.voice-mark');
            resolve({
              dockFound: !!dock,
              dockWidth,
              centerWidth,
              width,
              visual: !!(mark && mark.width && mark.height),
              canInterrupt: !!dock?.querySelector('[data-act="voice-barge"]'),
              hasTranscript: !!dock?.querySelector('[aria-controls="voice-log"]'),
              dockHeight: dock ? Math.round(dock.getBoundingClientRect().height) : 0,
              hasAll5: !!(micBtn && spkBtn && spdBtn && colBtn && endBtn),
              controlNames,
              forbidden,
              hasListeningPill,
              dockText: dockText.slice(0, 220),
            });
          }, 450);
        }, 350);
      });
    })()`);
    assert.ok(voiceDockState.dockFound, "[data-testid='voice-dock'] not found or failed to open");
    assert.ok(
      voiceDockState.width > 0 && voiceDockState.width <= 620 &&
        voiceDockState.dockWidth <= voiceDockState.centerWidth && voiceDockState.visual &&
        voiceDockState.canInterrupt && voiceDockState.hasTranscript,
      `Expanded voice must fit its chat and show the voice mark, Interrupt and Transcript: ${JSON.stringify(voiceDockState)}`
    );
    assert.ok(voiceDockState.hasAll5, `Voice dock missing one of the 5 required header controls: ${JSON.stringify(voiceDockState)}`);
    assert.ok(voiceDockState.controlNames.every(Boolean), "Every voice control must have an accessible name");
    assert.equal(
      voiceDockState.forbidden.length,
      0,
      `Voice dock contains forbidden clutter text: ${JSON.stringify(voiceDockState.forbidden)} in ${voiceDockState.dockText}`
    );
    assert.equal(voiceDockState.hasListeningPill, false, "Voice dock must not show a Listening pill badge");

    // Open Voice speed popover and capture clean Voice Dock screenshot
    const speedPopOk = await cdp.eval(`(() => {
      const btn = document.querySelector('[data-testid="voice-speed-btn"]');
      if (btn) btn.click();
      return new Promise((resolve) => {
        setTimeout(() => {
          document.querySelectorAll('#toasts > *').forEach((n) => n.remove());
          const pop = document.querySelector('[data-testid="voice-speed-popover"]');
          resolve({ hasPopover: !!pop && !!pop.querySelector('#voice-live-speaker') &&
            !!pop.querySelector('[data-testid="voice-speed-slider"]'), popText: pop?.innerText || '' });
        }, 150);
      });
    })()`);
    assert.ok(speedPopOk.hasPopover, "[data-testid='voice-speed-popover'] did not open");
    const voiceCleanShot = await saveShot(cdp, outDir, "desktop-voice-clean.png");

    // Collapse Voice Dock to slim bar and capture desktop-voice-collapsed.png, then expand back
    const collapseState = await cdp.eval(`(() => {
      const c1 = document.querySelector('[data-testid="voice-collapse-toggle"]');
      if (c1) c1.click();
      return new Promise((resolve) => {
        setTimeout(() => {
          document.querySelectorAll('#toasts > *').forEach((n) => n.remove());
          const hCollapsed = Math.round(document.querySelector('[data-testid="voice-dock"]')?.getBoundingClientRect().height || 0);
          resolve({ hCollapsed });
        }, 150);
      });
    })()`);
    assert.ok(collapseState.hCollapsed > 0 && collapseState.hCollapsed <= 68, `Collapsed voice dock should be <= 68px, got ${collapseState.hCollapsed}px`);
    const voiceCollapsedShot = await saveShot(cdp, outDir, "desktop-voice-collapsed.png");

    await cdp.eval(`(() => {
      const c2 = document.querySelector('[data-testid="voice-collapse-toggle"]');
      if (c2) c2.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));

    // Navigate to Settings while voice is active -> verify persistent floating Voice Bubble appears & dock hides
    const bubbleState = await cdp.eval(`(() => {
      const settingsBtn = Array.from(document.querySelectorAll('#sidebar button, #sidebar [role="button"], #sidebar a')).find(
        (el) => (el.textContent || '').trim().includes('Settings')
      );
      if (settingsBtn) settingsBtn.click();
      return new Promise((resolve) => {
        setTimeout(() => {
          document.querySelectorAll('#toasts > *').forEach((n) => n.remove());
          const bubble = document.querySelector('[data-testid="voice-bubble"]');
          const dock = document.querySelector('[data-testid="voice-dock"]');
          const br = bubble ? bubble.getBoundingClientRect() : null;
          const bubbleVisible = !!(bubble && !bubble.hidden && getComputedStyle(bubble).display !== 'none' && br && br.width > 0 && br.height > 0);
          const dr = dock ? dock.getBoundingClientRect() : null;
          const dockHidden = !dock || dock.hidden || getComputedStyle(dock).display === 'none' || !dr || dr.width === 0 || dr.height === 0;
          const returnBtn = bubble?.querySelector('[data-act="voice-return-origin"]');
          const timerEl = bubble?.querySelector('[data-testid="voice-bubble-timer"]');
          resolve({
            bubbleVisible,
            dockHidden,
            hasReturnBtn: !!returnBtn,
            hasTimer: !!timerEl,
            bubbleText: (bubble?.innerText || '').trim(),
          });
        }, 250);
      });
    })()`);
    assert.ok(bubbleState.bubbleVisible, `[data-testid='voice-bubble'] not visible in Settings: ${JSON.stringify(bubbleState)}`);
    assert.ok(bubbleState.dockHidden, `#voice-dock should hide outside originating chat: ${JSON.stringify(bubbleState)}`);
    assert.ok(bubbleState.hasReturnBtn && bubbleState.hasTimer, `Voice bubble missing origin/timer controls: ${JSON.stringify(bubbleState)}`);
    const voiceBubbleShot = await saveShot(cdp, outDir, "desktop-voice-bubble.png");

    // Click origin return pill -> assert returns to chat with voice bubble hidden and voice dock visible again
    const returnedState = await cdp.eval(`(() => {
      const btn = document.querySelector('[data-act="voice-return-origin"]');
      if (btn) btn.click();
      return new Promise((resolve) => {
        setTimeout(() => {
          const bubble = document.querySelector('[data-testid="voice-bubble"]');
          const dock = document.querySelector('[data-testid="voice-dock"]');
          const bubbleHidden = !bubble || bubble.hidden || getComputedStyle(bubble).display === 'none' || bubble.offsetParent === null;
          const dockVisible = !!(dock && !dock.hidden && getComputedStyle(dock).display !== 'none' && dock.offsetParent !== null);
          resolve({ bubbleHidden, dockVisible });
        }, 250);
      });
    })()`);
    assert.ok(returnedState.bubbleHidden, `[data-testid='voice-bubble'] stayed visible after returning to origin chat: ${JSON.stringify(returnedState)}`);
    assert.ok(returnedState.dockVisible, `#voice-dock did not reappear after returning to origin chat: ${JSON.stringify(returnedState)}`);

    // End voice session via × End -> verify dock closes cleanly + dividers + Voice transcript card -> Open -> Right-Panel drawer
    await cdp.eval(`(() => {
      const stopBtn = document.querySelector('[data-testid="voice-stop"]');
      if (stopBtn) stopBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 500));

    const transcriptAudit = await cdp.eval(`(() => {
      const dock = document.querySelector('[data-testid="voice-dock"]');
      const dockHiddenAfterEnd = !dock || dock.hidden || dock.offsetParent === null;
      const divStart = document.querySelector('[data-testid="voice-divider-start"]');
      const divStop = document.querySelector('[data-testid="voice-divider-stop"]');
      const card = document.querySelector('[data-testid="voice-transcript-card"]');
      const openBtn = document.querySelector('[data-testid="voice-transcript-open"]');
      if (openBtn) openBtn.click();
      return new Promise((resolve) => {
        // Opening the drawer waits for the saved transcript from the local engine.
        const deadline = performance.now() + 5000;
        function checkPanel() {
          document.querySelectorAll('#toasts > *').forEach((n) => n.remove());
          const panel = document.querySelector('[data-testid="voice-transcript-panel"]');
          if (!panel && performance.now() < deadline) return setTimeout(checkPanel, 75);
          const hasPanelBullets = !!panel?.querySelector('ul, .vt-bullets');
          resolve({
            dockHiddenAfterEnd,
            hasDivStart: !!divStart,
            hasDivStop: !!divStop,
            hasCard: !!card,
            hasOpenBtn: !!openBtn,
            hasPanel: !!panel,
            hasPanelBullets,
            panelText: (panel?.innerText || '').slice(0, 200),
          });
        }
        checkPanel();
      });
    })()`);
    assert.ok(transcriptAudit.dockHiddenAfterEnd, "Voice dock must hide/close after clicking × End");
    assert.ok(transcriptAudit.hasDivStart && transcriptAudit.hasDivStop, `Voice start/stop dividers missing: ${JSON.stringify(transcriptAudit)}`);
    assert.ok(transcriptAudit.hasCard && transcriptAudit.hasOpenBtn, `Voice transcript summary card missing: ${JSON.stringify(transcriptAudit)}`);
    assert.ok(transcriptAudit.hasPanel, "[data-testid='voice-transcript-panel'] did not open");
    assert.equal(transcriptAudit.hasPanelBullets, false, "Right-panel Voice transcript drawer must NOT duplicate top bullet list");
    const voiceTranscriptShot = await saveShot(cdp, outDir, "desktop-voice-transcript.png");

    // Close transcript panel before live streaming check
    await cdp.eval(`(() => {
      const closeBtn = document.querySelector('[data-testid="voice-transcript-close"]');
      if (closeBtn) closeBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 200));

    // --- Phase 5 Collapsible Live Run Box & VectoHive Launcher Checks ---
    logStep("Running Phase 5 collapsible live stream & VectoHive CDP checks...");
    // Switch right tab to Work and expand VectoHive launcher toggle
    await cdp.eval(`(() => {
      const workTab = Array.from(document.querySelectorAll('button, [role="tab"]')).find(
        (el) => (el.textContent || '').trim() === 'Work'
      );
      if (workTab) workTab.click();
      setTimeout(() => {
        const hiveToggle = document.querySelector('[data-testid="hive-launch-toggle"]');
        if (hiveToggle) hiveToggle.click();
      }, 150);
    })()`);
    await new Promise((r) => setTimeout(r, 300));

    // Wait for the tool event on the new run itself. A previous card may
    // survive the send, and streaming updates can replace its DOM nodes.
    const streamAudit = await cdp.eval(`(async () => {
      const previous = new Set(Array.from(document.querySelectorAll('[data-run-id]'), el => el.dataset.runId));
      const ta = document.querySelector('textarea#prompt');
      const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
      setter.call(ta, 'Analyze src/app.ts and run checks');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      document.querySelector('#send-btn').click();
      const cardNow = () => document.querySelector('[data-testid="live-stream-card"]');
      const toggleNow = () => cardNow()?.querySelector('[data-testid="live-stream-toggle"]');
      const started = performance.now();
      while (performance.now() - started < 10000) {
        const card = cardNow();
        const toggle = toggleNow();
        if (card && toggle && !previous.has(card.dataset.runId) &&
            card.querySelector('[data-testid="live-tool-row"]')) {
          if (toggle.getAttribute('aria-expanded') !== 'true') toggle.click();
          await new Promise(r => requestAnimationFrame(r));
          if (cardNow()?.dataset.runId !== card.dataset.runId ||
              toggleNow()?.getAttribute('aria-expanded') !== 'true') continue;
          const initialText = cardNow().innerText;
          toggleNow().click();
          const collapsed = toggleNow().getAttribute('aria-expanded') === 'false' &&
            !cardNow().classList.contains('open');
          const toggledText = cardNow().innerText;
          toggleNow().click();
          return {
            foundCard: true, foundToggle: true,
            hasToolRow: !!cardNow().querySelector('[data-testid="live-tool-row"]'),
            hasHiveLaunch: /vectofleet/i.test(document.querySelector('#rp')?.innerText || ''),
            overflow: document.documentElement.scrollWidth > window.innerWidth + 1,
            collapsedChanged: collapsed && initialText !== toggledText &&
              toggleNow().getAttribute('aria-expanded') === 'true',
            collapsed, initial: initialText.slice(0,100), summaryLine: toggledText.slice(0, 120),
          };
        }
        await new Promise(r => setTimeout(r, 60));
      }
      return { foundCard: !!cardNow(), foundToggle: !!toggleNow(), summaryLine: cardNow()?.innerText.slice(0, 160) };
    })()`);
    assert.ok(streamAudit.foundCard && streamAudit.foundToggle, `Live stream card/toggle missing: ${JSON.stringify(streamAudit)}`);
    assert.ok(streamAudit.collapsedChanged, `Live stream toggle did not change state: ${JSON.stringify(streamAudit)}`);
    assert.ok(streamAudit.hasToolRow, `Missing [data-testid='live-tool-row']: ${JSON.stringify(streamAudit)}`);
    assert.ok(streamAudit.hasHiveLaunch, `Missing VectoFleet launcher in Work tab: ${JSON.stringify(streamAudit)}`);
    assert.equal(streamAudit.overflow, false, "Horizontal overflow during live stream");
    const streamShot = await saveShot(cdp, outDir, "desktop-phase5-streaming.png");
    await collectRenderedActs(cdp, seenActs);

    // --- Regression Checks for User-Reported Bugs (Non-Developer One-Click Pass) ---
    logStep("Running regression checks for sidebar folds, focus density, New Chat, pin/unpin, Shield, modals, Browser API & Computer Action...");

    // 1) Left panel .sb-fold-btn width (> 80px, NOT 20x20 crushed) + Workspace / Conversations / Weekly left collapse & expand
    const sidebarFoldAudit = await cdp.eval(`(() => {
      const btns = Array.from(document.querySelectorAll('#sidebar .sb-fold-btn')).map((el) => {
        const r = el.getBoundingClientRect();
        return {
          act: el.getAttribute('data-act') || '',
          text: (el.textContent || '').trim(),
          width: Math.round(r.width),
          height: Math.round(r.height),
        };
      });
      return { btns };
    })()`);
    assert.ok(
      sidebarFoldAudit.btns.length >= 2,
      `Expected >= 2 .sb-fold-btn elements in sidebar, got: ${JSON.stringify(sidebarFoldAudit)}`
    );
    for (const b of sidebarFoldAudit.btns) {
      assert.ok(
        b.width > 80 && b.height >= 16,
        `Sidebar fold button crushed (${b.width}x${b.height}): ${JSON.stringify(b)}`
      );
    }

    const foldCycleAudit = await cdp.eval(`(() => {
      const clickToggle = (act, hostSel, bodySel) => {
        const findHost = (btn) => (btn && btn.closest(hostSel)) || document.querySelector(hostSel);
        const b0 = document.querySelector('#sidebar [data-act="' + act + '"]');
        if (!b0) return { found: false };
        const startedCollapsed = !!findHost(b0)?.classList.contains('collapsed');
        if (startedCollapsed) b0.click();
        const b1 = document.querySelector('#sidebar [data-act="' + act + '"]');
        if (!b1) return { found: false };
        b1.click();
        const bAfterCollapse = document.querySelector('#sidebar [data-act="' + act + '"]');
        const hostAfterCollapse = findHost(bAfterCollapse);
        const collapsed = !!hostAfterCollapse?.classList.contains('collapsed');
        const expandedAfterCollapse = bAfterCollapse?.getAttribute('aria-expanded');
        const bodyHidden = bodySel
          ? (() => {
              const el = document.querySelector(bodySel);
              return !el || getComputedStyle(el).display === 'none';
            })()
          : true;
        const b2 = document.querySelector('#sidebar [data-act="' + act + '"]');
        if (b2) b2.click();
        const bAfterExpand = document.querySelector('#sidebar [data-act="' + act + '"]');
        const hostAfterExpand = findHost(bAfterExpand);
        const reExpanded = !hostAfterExpand?.classList.contains('collapsed');
        const expandedAfterRestore = bAfterExpand?.getAttribute('aria-expanded');
        const bodyVisible = bodySel
          ? (() => {
              const el = document.querySelector(bodySel);
              return !!(el && getComputedStyle(el).display !== 'none');
            })()
          : true;
        if (startedCollapsed) {
          const b3 = document.querySelector('#sidebar [data-act="' + act + '"]');
          if (b3) b3.click();
        }
        return { found: true, collapsed, expandedAfterCollapse, bodyHidden, reExpanded, expandedAfterRestore, bodyVisible };
      };
      return {
        nav: clickToggle('toggle-sb-nav', '#sidebar .sb-nav-fold', '#sidebar .sb-nav'),
        convs: clickToggle('toggle-sb-convs', '#sidebar .sb-sec-fold', null),
        quota: clickToggle('toggle-sb-quota', '#sidebar .quota', '#sidebar .quota .quota-row'),
      };
    })()`);
    for (const [k, v] of Object.entries(foldCycleAudit)) {
      assert.ok(
        v.found && v.collapsed && v.expandedAfterCollapse === "false" && v.bodyHidden && v.reExpanded && v.expandedAfterRestore === "true" && v.bodyVisible,
        `Sidebar fold toggle '${k}' failed: ${JSON.stringify(v)}`
      );
    }

    // 2) Pin & unpin active chat via .thread-head [data-act="pin-thread"]
    const threadPinAudit = await cdp.eval(`(() => {
      document.querySelectorAll('#toasts > *').forEach((n) => n.remove());
      const pinBtn = document.querySelector('.thread-head [data-act="pin-thread"]');
      if (!pinBtn) return { found: false };
      pinBtn.click();
      return new Promise((resolve) => {
        setTimeout(() => {
          const btn1 = document.querySelector('.thread-head [data-act="pin-thread"]');
          const onAfterPin = !!btn1?.classList.contains('on');
          const pressedAfterPin = btn1?.getAttribute('aria-pressed');
          const toastAfterPin = (document.querySelector('#toasts')?.innerText || '').trim();
          const pinnedSection = document.querySelector('#sidebar .sb-scroll > div:first-child');
          const inPinnedAfterPin = (pinnedSection?.innerText || '').includes('Phase 1 Review');
          document.querySelectorAll('#toasts > *').forEach((n) => n.remove());
          btn1?.click();
          setTimeout(() => {
            const btn2 = document.querySelector('.thread-head [data-act="pin-thread"]');
            const onAfterUnpin = !!btn2?.classList.contains('on');
            const pressedAfterUnpin = btn2?.getAttribute('aria-pressed');
            const toastAfterUnpin = (document.querySelector('#toasts')?.innerText || '').trim();
            const pinnedSection2 = document.querySelector('#sidebar .sb-scroll > div:first-child');
            const inPinnedAfterUnpin = (pinnedSection2?.innerText || '').includes('Phase 1 Review');
            const projectsSection = document.querySelector('#sidebar .sb-scroll > div:nth-child(2)');
            const restoredInProjects = (projectsSection?.innerText || '').includes('Phase 1 Review');
            resolve({
              found: true,
              onAfterPin,
              pressedAfterPin,
              toastAfterPin,
              inPinnedAfterPin,
              onAfterUnpin,
              pressedAfterUnpin,
              toastAfterUnpin,
              inPinnedAfterUnpin,
              restoredInProjects,
            });
          }, 350);
        }, 350);
      });
    })()`);
    assert.ok(threadPinAudit.found, ".thread-head [data-act='pin-thread'] not found");
    assert.ok(
      threadPinAudit.onAfterPin && threadPinAudit.pressedAfterPin === "true" && /pinned/i.test(threadPinAudit.toastAfterPin) && threadPinAudit.inPinnedAfterPin,
      `Pinning active chat failed: ${JSON.stringify(threadPinAudit)}`
    );
    assert.ok(
      !threadPinAudit.onAfterUnpin && threadPinAudit.pressedAfterUnpin === "false" && /unpinned/i.test(threadPinAudit.toastAfterUnpin) && !threadPinAudit.inPinnedAfterUnpin && threadPinAudit.restoredInProjects,
      `Unpinning active chat failed: ${JSON.stringify(threadPinAudit)}`
    );

    // 3) Safety Shield wording in Composer (#menu-shield) + Add-Project modal (#ap-gh hidden) + Escape closes dialogs cleanly
    const composerShieldAudit = await cdp.eval(`(() => {
      const btn = document.querySelector('#shield-btn');
      if (!btn) return { found: false };
      btn.click();
      const menu = document.querySelector('#menu-shield');
      const text = (menu?.innerText || '').trim();
      btn.click();
      return {
        found: true,
        text,
        hasFullAuto: text.includes('Full Auto'),
        hasYolo: text.includes('YOLO'),
        hasFast: /\bFast\b/.test(text),
        hasOldDesc: /Auto-approve safe work/i.test(text),
      };
    })()`);
    assert.ok(
      composerShieldAudit.found && composerShieldAudit.hasFullAuto && composerShieldAudit.hasYolo && !composerShieldAudit.hasFast && !composerShieldAudit.hasOldDesc,
      `Composer Safety Shield wording invalid: ${JSON.stringify(composerShieldAudit)}`
    );

    await cdp.eval(`(() => {
      const btn = document.querySelector('[data-act="add-project"]');
      if (btn) btn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 200));
    await collectRenderedActs(cdp, seenActs);
    const addProjectModalAudit = await cdp.eval(`(() => {
      const modal = document.querySelector('#overlay-host .modal');
      const localEl = document.querySelector('#ap-local');
      const ghEl = document.querySelector('#ap-gh');
      return {
        open: !!modal,
        localDisplay: localEl ? getComputedStyle(localEl).display : null,
        ghDisplay: ghEl ? getComputedStyle(ghEl).display : null,
        ghHidden: ghEl ? !!ghEl.hidden : null,
      };
    })()`);
    assert.ok(
      addProjectModalAudit.open && addProjectModalAudit.localDisplay !== "none" && addProjectModalAudit.ghDisplay === "none" && addProjectModalAudit.ghHidden === true,
      `Add-Project modal initial state invalid: ${JSON.stringify(addProjectModalAudit)}`
    );
    await pressEscape(cdp);
    await new Promise((r) => setTimeout(r, 150));
    const afterAddProjEsc = await cdp.eval(`(() => document.querySelector('#overlay-host')?.childElementCount ?? -1)()`);
    assert.equal(afterAddProjEsc, 0, "Pressing Escape did not close Add-Project modal");

    // Verify Promise-based askText dialog also settles & closes cleanly on Escape without hanging
    await cdp.eval(`(() => {
      const renameBtn = document.querySelector('.thread-head [data-act="rename-thread"]');
      if (renameBtn) renameBtn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 150));
    const askOpen = await cdp.eval(`(() => !!document.querySelector('#overlay-host #ask-in'))()`);
    assert.ok(askOpen, "Rename conversation askText modal did not open");
    await pressEscape(cdp);
    await new Promise((r) => setTimeout(r, 150));
    const afterAskEsc = await cdp.eval(`(() => document.querySelector('#overlay-host')?.childElementCount ?? -1)()`);
    assert.equal(afterAskEsc, 0, "Pressing Escape did not close askText modal cleanly");

    // 4) Clicking New Chat after selecting a project clears active project -> general chat in sidebar Conversations + sends cleanly without 422
    const newChatResetAudit = await cdp.eval(`(async () => {
      document.querySelector('#sidebar .new-conv-btn[data-act="new-chat"]').click();
      const label = () => document.querySelector('#project-label')?.textContent.trim();
      const shield = () => document.querySelector('#shield-btn')?.dataset.shield;
      // New Chat clears the label immediately. This profile switches from
      // Guarded to Balanced only after the general chat settings have loaded.
      const ready = () => label() === "No project" && shield() === "Balanced";
      const until = performance.now() + 8000;
      while (!ready() && performance.now() < until) {
        await new Promise(resolve => setTimeout(resolve, 50));
      }
      if (!ready()) return { projLabel: label(), shield: shield() };
      document.querySelector('#project-btn').click();
      await new Promise(resolve => requestAnimationFrame(resolve));
      const curItem = document.querySelector('#menu-project .mi.cur');
      const curText = (curItem?.textContent || '').trim();
      const curId = curItem?.getAttribute('data-id');
      document.querySelector('#project-btn').click();
      return { projLabel: label(), shield: shield(), curText, curId };
    })()`);
    assert.equal(newChatResetAudit.shield, "Balanced", "New Chat failed to load this profile's permissions");
    assert.equal(newChatResetAudit.projLabel.toLowerCase(), "no project", `New Chat did not clear project label: ${JSON.stringify(newChatResetAudit)}`);
    assert.ok(
      newChatResetAudit.curId === "" && /No project \(general chat\)/i.test(newChatResetAudit.curText),
      `New Chat did not select 'No project (general chat)': ${JSON.stringify(newChatResetAudit)}`
    );

    const generalChatSendAudit = await cdp.eval(`(() => {
      const ta = document.querySelector('textarea#prompt');
      if (!ta) return { sent: false };
      const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
      setter.call(ta, 'General chat without project check');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      const sendBtn = document.querySelector('#send-btn');
      if (!sendBtn || sendBtn.disabled) return { sent: false };
      sendBtn.click();
      return new Promise((resolve) => {
        let tries = 0;
        const tick = () => {
          const convsText = (document.querySelector('#sidebar .sb-sec-fold')?.innerText || '').trim();
          const threadText = (document.querySelector('#thread-col')?.innerText || '').trim();
          const hasUserMsg = threadText.includes('General chat without project check');
          const inConvs = convsText.includes('General chat without project');
          if (hasUserMsg && inConvs) {
            resolve({ sent: true, hasUserMsg, inConvs, convsSnippet: convsText.slice(0, 140) });
            return;
          }
          if (++tries >= 35) {
            resolve({ sent: true, hasUserMsg, inConvs, convsSnippet: convsText.slice(0, 140), threadSnippet: threadText.slice(0, 140) });
            return;
          }
          setTimeout(tick, 120);
        };
        tick();
      });
    })()`);
    assert.ok(
      generalChatSendAudit.sent && generalChatSendAudit.hasUserMsg && generalChatSendAudit.inConvs,
      `General project-free chat failed to send or show in sidebar Conversations: ${JSON.stringify(generalChatSendAudit)}`
    );
    const generalThreadsRes = await fetch(`${baseUrl}/api/threads`);
    assert.equal(generalThreadsRes.status, 200);
    const generalThreadsJson = await generalThreadsRes.json();
    const generalMatches = (generalThreadsJson.threads || []).filter((t) =>
      String(t.title || "").includes("General chat without project")
    );
    assert.equal(generalMatches.length, 1, "One submission should create exactly one general chat");
    const [createdGeneralThread] = generalMatches;
    assert.ok(
      createdGeneralThread && (!createdGeneralThread.projectId || createdGeneralThread.projectId === ""),
      `Expected general thread with empty/null projectId in backend, got: ${JSON.stringify(createdGeneralThread)}`
    );

    // 5) Settings: Safety & Shield wording + Focus density ("Calm & roomy") keeps Weekly left visible
    await cdp.eval(`(() => {
      const btn = document.querySelector('#sidebar [data-act="nav"][data-view="settings"]');
      if (btn) btn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 300));
    await openSettingsSectionAndVerify("/safety|shield/i", ["shield"], '[data-setting-key="shieldMode"]');
    await collectRenderedActs(cdp, seenActs);
    const settingsShieldAudit = await cdp.eval(`(() => {
      const fullAutoCard = document.querySelector('[data-act="safety-preset"][data-val="Full Auto"]');
      const pane = document.querySelector('[data-setting-key="shieldMode"]');
      const fullAutoText = (fullAutoCard?.innerText || '').trim();
      const paneText = (pane?.innerText || '').trim();
      const presetTitles = Array.from(document.querySelectorAll('[data-act="safety-preset"] .preset-t')).map((el) =>
        (el.textContent || '').trim()
      );
      return {
        hasCard: !!fullAutoCard,
        fullAutoText,
        presetTitles,
        hasFullAuto: fullAutoText.includes('Full Auto'),
        hasYolo: fullAutoText.includes('YOLO'),
        hasFastPreset: presetTitles.some((t) => /^fast\b/i.test(t)),
        hasOldDesc: /Auto-approve safe work/i.test(paneText),
      };
    })()`);
    assert.ok(
      settingsShieldAudit.hasCard && settingsShieldAudit.hasFullAuto && settingsShieldAudit.hasYolo && !settingsShieldAudit.hasFastPreset && !settingsShieldAudit.hasOldDesc,
      `Settings Safety & Shield wording invalid: ${JSON.stringify(settingsShieldAudit)}`
    );
    await cdp.eval(`document.querySelectorAll('#toasts > *').forEach((n) => n.remove())`);
    const settingsShieldShot = await saveShot(cdp, outDir, "desktop-settings-shield.png");

    // Inference is independent of subscription meters. Changing the time range
    // should work without refreshing a plan or asking any model to run.
    await openSettingsSectionAndVerify("/plans.*usage/i", ["providers"], '[data-testid="provider-inference"]');
    const usageAudit = await cdp.eval(`(() => {
      const period = () => document.getElementById('usage-period');
      const select = value => {
        period().value = value;
        period().dispatchEvent(new Event('change', { bubbles: true }));
        return period().value;
      };
      const bothPeriods = select('all') === 'all' && select('lastDay') === 'lastDay';
      const pane = document.getElementById('sec-providers');
      const text = pane.innerText;
      return {
        bothPeriods,
        hasInference: text.includes('Inference by provider'),
        unknownCost: text.includes('API key spend') && text.includes('Unknown') && !text.includes('$0.00')
      };
    })()`);
    assert.ok(Object.values(usageAudit).every(Boolean), `Usage audit failed: ${JSON.stringify(usageAudit)}`);
    await saveShot(cdp, outDir, "desktop-settings-usage.png");

    // Use the disposable browser profile to exercise preview, validation,
    // persistence, cancellation and an explicit reset to the original workspace.
    await openSettingsSectionAndVerify("/appearance/i", ["appearance"], '[data-testid="appearance-editor"]');
    await saveShot(cdp, outDir, "desktop-settings-appearance.png");
    const appearanceAudit = await cdp.eval(`(() => {
      const q = selector => document.querySelector('[data-testid="appearance-editor"] ' + selector);
      const click = selector => q(selector).click();
      const change = (selector, value) => {
        const el = q(selector);
        el.value = value;
        el.dispatchEvent(new Event('input', { bubbles: true }));
      };
      const root = document.documentElement;
      const stored = () => localStorage.getItem('vc.appearance.v1');
      const initial = stored();
      const originalMode = root.dataset.vcAppearance;
      const result = {};
      try {
        click('[data-vap-mode=light]');
        result.previewOnly = !!q('[data-vap-preview] [data-vc-appearance=light]')
          && root.dataset.vcAppearance === originalMode && stored() === initial;
        change('[data-vap-hex=foreground]', q('[data-vap-hex=background]').value);
        result.blocksUnreadable = q('[data-vap-action=apply]').disabled;
        click('[data-vap-action=cancel]');
        result.cancelled = stored() === initial && root.dataset.vcAppearance === originalMode;
        click('[data-vap-mode=dark]');
        change('[data-vap-field=preset]', 'Graphite');
        change('[data-vap-field=font]', 'System');
        change('[data-vap-field=size]', '16');
        change('[data-vap-field=contrast]', 'strong');
        click('[data-vap-swatch="#FFFFFF"]');
        click('[data-vap-action=apply]');
        const saved = JSON.parse(stored() || '{}');
        result.persisted = saved.mode === 'dark' && saved.dark?.accent === '#FFFFFF'
          && saved.font === 'System' && saved.size === 16 && saved.contrast === 'strong'
          && root.style.getPropertyValue('--vc-size') === '16px' && root.dataset.vcAppearance === 'dark';
        click('[data-vap-action=reset]');
        result.resetStaged = stored() !== null;
        click('[data-vap-action=apply]');
        result.restored = stored() === null && !root.dataset.vcAppearance;
      } finally {
        if (initial === null) localStorage.removeItem('vc.appearance.v1');
        else localStorage.setItem('vc.appearance.v1', initial);
        window.dispatchEvent(new StorageEvent('storage', {key:'vc.appearance.v1', newValue:initial}));
        click('[data-vap-action=cancel]');
      }
      return result;
    })()`);
    assert.ok(Object.values(appearanceAudit).every(Boolean), `Appearance audit failed: ${JSON.stringify(appearanceAudit)}`);

    // Switch Appearance -> workspaceDensity to "focus" ("Calm & roomy") and confirm Weekly left stays visible
    await openSettingsSectionAndVerify("/appearance/i", ["appearance"], '[data-setting-key="workspaceDensity"]');
    const focusDensityAudit = await cdp.eval(`(async () => {
      // Saves are serialized and the settings panel is rebuilt on acknowledgement.
      // Wait for the rendered choice and the shell to agree before measuring or switching back.
      const focused = () => document.body.classList.contains('focus-density');
      async function selectDensity(value) {
        const selector = '[data-act="set-enum"][data-sv="workspaceDensity"][data-val="' + value + '"]';
        const button = document.querySelector(selector);
        if (!button || button.disabled) return false;
        button.click();
        const deadline = performance.now() + 10000;
        while (performance.now() < deadline) {
          if (document.querySelector(selector)?.getAttribute('aria-pressed') === 'true'
              && focused() === (value === 'focus')) return true;
          await new Promise(resolve => setTimeout(resolve, 40));
        }
        throw new Error('Density did not settle on ' + value + '. Body classes: ' + document.body.className);
      }
      if (!await selectDensity('focus')) return { found: false };
      const hasFocusClass = focused();
      const quotaEl = document.querySelector('#sidebar .quota');
      const foldBtn = document.querySelector('#sidebar [data-act="toggle-sb-quota"]');
      const qRect = quotaEl ? quotaEl.getBoundingClientRect() : null;
      const bRect = foldBtn ? foldBtn.getBoundingClientRect() : null;
      const quotaVisible = !!(quotaEl && quotaEl.offsetParent !== null && getComputedStyle(quotaEl).display !== 'none' && qRect && qRect.height > 20);
      const weeklyText = (foldBtn?.textContent || '').trim();
      const btnWidth = bRect ? Math.round(bRect.width) : 0;
      const restoredStd = await selectDensity('engineering') && !focused();
      return { found: true, hasFocusClass, quotaVisible, weeklyText, btnWidth, restoredStd };
    })()`);
    assert.ok(
      focusDensityAudit.found && focusDensityAudit.hasFocusClass && focusDensityAudit.quotaVisible && /Weekly left|5-hour left/i.test(focusDensityAudit.weeklyText) && focusDensityAudit.btnWidth > 80 && focusDensityAudit.restoredStd,
      `Focus ('Calm & roomy') density quota visibility check failed: ${JSON.stringify(focusDensityAudit)}`
    );

    // Visit Schedules & Extensions views to verify zero missing [data-act] handlers and capture clean screenshots
    await cdp.eval(`(() => {
      const btn = document.querySelector('#sidebar [data-act="nav"][data-view="schedules"]');
      if (btn) btn.click();
    })()`);
    await new Promise((r) => setTimeout(r, 350));
    await collectRenderedActs(cdp, seenActs);
    await cdp.eval(`document.querySelectorAll('#toasts > *').forEach((n) => n.remove())`);
    const schedulesShot = await saveShot(cdp, outDir, "desktop-schedules.png");

    await cdp.eval(`(() => {
      const btn = document.querySelector('#sidebar [data-act="toggle-ext"]');
      if (btn) btn.click();
      setTimeout(() => {
        const mcpBtn = document.querySelector('#sidebar [data-act="open-ext"][data-tab="mcp"]');
        if (mcpBtn) mcpBtn.click();
      }, 100);
    })()`);
    await new Promise((r) => setTimeout(r, 400));
    await collectRenderedActs(cdp, seenActs);
    await cdp.eval(`document.querySelectorAll('#toasts > *').forEach((n) => n.remove())`);
    const extensionsShot = await saveShot(cdp, outDir, "desktop-extensions.png");

    // 6) Built-in Browser lifecycle API test + Computer Action under Full Auto
    logStep("Running Built-in Browser lifecycle & Full Auto computer-action API checks...");
    const brwStatusRes = await fetch(`${baseUrl}/api/browser/live/status`);
    assert.equal(brwStatusRes.status, 200, "GET /api/browser/live/status must return 200");
    const brwStatus = await brwStatusRes.json();
    if (brwStatus.chromiumAvailable) {
      const start1 = await fetch(`${baseUrl}/api/browser/live/start`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({}),
      });
      assert.equal(start1.status, 200, `First POST /api/browser/live/start failed: ${start1.status}`);
      const start1Json = await start1.json();
      assert.equal(start1Json.running, true, `First browser start did not report running=true: ${JSON.stringify(start1Json)}`);

      const stop1 = await fetch(`${baseUrl}/api/browser/live/stop`, { method: "POST" });
      assert.equal(stop1.status, 200, `First POST /api/browser/live/stop failed: ${stop1.status}`);
      const stop1Json = await stop1.json();
      assert.equal(stop1Json.status?.running, false, `First browser stop did not report running=false: ${JSON.stringify(stop1Json)}`);

      const start2 = await fetch(`${baseUrl}/api/browser/live/start`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({}),
      });
      assert.equal(start2.status, 200, `Second POST /api/browser/live/start failed: ${start2.status}`);
      const start2Json = await start2.json();
      assert.equal(start2Json.running, true, `Second browser start did not report running=true: ${JSON.stringify(start2Json)}`);

      const stop2 = await fetch(`${baseUrl}/api/browser/live/stop`, { method: "POST" });
      assert.equal(stop2.status, 200, `Second POST /api/browser/live/stop failed: ${stop2.status}`);
      const stop2Json = await stop2.json();
      assert.equal(stop2Json.status?.running, false, `Second browser stop did not report running=false: ${JSON.stringify(stop2Json)}`);
    } else {
      logStep("chromiumAvailable=false; skipping live browser start/stop cycle.");
    }

    // Computer action: Balanced requires confirmation, Full Auto bypasses confirmation (reaches validation without real click)
    const putAutoRes = await fetch(`${baseUrl}/api/settings/global`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ values: { shieldMode: "Full Auto" } }),
    });
    assert.ok(putAutoRes.ok, `PUT /api/settings/global shieldMode=Full Auto failed: ${putAutoRes.status}`);
    const compAutoRes = await fetch(`${baseUrl}/api/computer/action`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ action: "click" }),
    });
    assert.equal(compAutoRes.status, 400, `POST /api/computer/action under Full Auto should reach validation (400), got ${compAutoRes.status}`);
    const compAutoJson = await compAutoRes.json();
    assert.equal(compAutoJson.code, "computer_action_failed", `Unexpected Full Auto computer action response: ${JSON.stringify(compAutoJson)}`);
    assert.notEqual(compAutoJson.needsConfirmation, true, "Full Auto must NOT return needsConfirmation=true");
    // Restore default Balanced shieldMode
    const putBalRes = await fetch(`${baseUrl}/api/settings/global`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ values: { shieldMode: "Balanced" } }),
    });
    assert.ok(putBalRes.ok, `Restoring shieldMode=Balanced failed: ${putBalRes.status}`);

    // 7) Verify ZERO missing acts[...] handlers across all rendered [data-act] elements
    const missingActs = [...seenActs].filter((a) => !registeredActs.has(a));
    assert.equal(
      missingActs.length,
      0,
      `Rendered [data-act] attributes missing registered acts[...] handlers: ${JSON.stringify(missingActs)}`
    );
    logStep(`Verified ${seenActs.size} rendered [data-act] attributes against ${registeredActs.size} registered acts[...] handlers.`);

    // Mobile 390x844 check
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 2,
      mobile: true,
    });
    await cdp.send("Page.navigate", { url: baseUrl });
    await new Promise((r) => setTimeout(r, 1200));

    const mobileCheck = await cdp.eval(`(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
      overflow: document.documentElement.scrollWidth > window.innerWidth + 1,
      gearCardCount: document.querySelectorAll('.gear-card').length,
      nestedCardCount: document.querySelectorAll('.ctx-card .ctx-card, .set-card .set-card').length,
    }))()`);
    assert.equal(mobileCheck.overflow, false, `Mobile 390x844 horizontal overflow: ${JSON.stringify(mobileCheck)}`);
    assert.equal(mobileCheck.gearCardCount, 0, `Mobile workbench must have 0 .gear-card tiles, found ${mobileCheck.gearCardCount}`);
    assert.equal(mobileCheck.nestedCardCount, 0, `Mobile workbench must have 0 nested cards, found ${mobileCheck.nestedCardCount}`);
    const mobileShot = await saveShot(cdp, outDir, "mobile-workbench.png");

    // --- Phase 4 Phone Companion Mobile 390x844 Check ---
    logStep("Running Phase 4 Phone Companion 390x844 CDP checks...");
    // Seed a Needs OK item and generate a pairing token
    await fetch(`${baseUrl}/api/voice/dispatch`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        projectId: project.id,
        threadId: thread.id,
        transcript: "Push release to production",
        gear: "VectoFlow",
        requireConfirmOnExternal: true,
      }),
    });
    const pairResp = await fetch(`${baseUrl}/api/companion/pair`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ label: "Visual Phone" }),
    });
    assert.equal(pairResp.status, 201);
    const pairJson = await pairResp.json();

    await cdp.send("Page.navigate", { url: `${baseUrl}/?view=companion` });
    await new Promise((r) => setTimeout(r, 900));

    // Verify pairing form works when unpaired, then enter token to unlock Companion Workbench
    const compState = await cdp.eval(`(() => {
      const root = document.querySelector('[data-testid="companion-view"]');
      if (!root) return { found: false };
      const input = root.querySelector('input');
      if (input) {
        const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
        setter.call(input, ${JSON.stringify(pairJson.token)});
        input.dispatchEvent(new Event('input', { bubbles: true }));
      }
      const pairBtn = Array.from(root.querySelectorAll('button')).find((b) =>
        /connect|pair|unlock|save/i.test(b.textContent || '')
      );
      if (pairBtn) pairBtn.click();
      return new Promise((resolve) => {
        setTimeout(() => {
          const text = root.innerText || '';
          const overflow = document.documentElement.scrollWidth > window.innerWidth + 1;
          const smallBtns = Array.from(root.querySelectorAll('button')).filter((b) => {
            const r = b.getBoundingClientRect();
            return r.width > 0 && r.height > 0 && (r.height < 44 || r.width < 44);
          }).map((b) => ({ text: (b.textContent || '').trim(), h: Math.round(b.getBoundingClientRect().height), w: Math.round(b.getBoundingClientRect().width) }));
          const hasQuota = /claude/i.test(text) && /antigravity/i.test(text);
          const hasNeedsOk = /needs ok|approve/i.test(text);
          const hasSteer = !!root.querySelector('[data-testid="companion-steer-text"], textarea, input[placeholder*="steer" i], input[placeholder*="message" i]');
          resolve({
            found: true,
            overflow,
            smallBtns,
            hasQuota,
            hasNeedsOk,
            hasSteer,
            textSnippet: text.slice(0, 240),
          });
        }, 600);
      });
    })()`);
    assert.ok(compState.found, "[data-testid='companion-view'] not found on /?view=companion");
    assert.equal(compState.overflow, false, `Companion mobile 390x844 overflow: ${JSON.stringify(compState)}`);
    assert.equal(compState.smallBtns.length, 0, `Companion tap targets < 44px: ${JSON.stringify(compState.smallBtns)}`);
    assert.ok(compState.hasQuota && compState.hasNeedsOk && compState.hasSteer, `Companion workbench incomplete: ${JSON.stringify(compState)}`);
    const companionShot = await saveShot(cdp, outDir, "mobile-phase4-companion.png");

    const postErrors = cdp.events.filter(
      (e) =>
        e.method === "Runtime.exceptionThrown" ||
        (e.method === "Runtime.consoleAPICalled" && e.params?.type === "error")
    );
    assert.equal(postErrors.length, 0, `Browser errors after interactions: ${JSON.stringify(postErrors)}`);

    logStep("VISUAL CHECK PASSED.");
    console.log(
      `SCREENSHOTS:${JSON.stringify([
        desktopShot,
        rpExpandedShot,
        slashShot,
        settingsShot,
        settingsGithubShot,
        settingsConnectorsShot,
        settingsVaultShot,
        settingsShieldShot,
        schedulesShot,
        extensionsShot,
        highlightShot,
        changesCommentShot,
        outputsPinsShot,
        voiceCleanShot,
        voiceCollapsedShot,
        voiceBubbleShot,
        voiceTranscriptShot,
        streamShot,
        mobileShot,
        companionShot,
      ])}`
    );
  } finally {
    if (cdp) cdp.close();
    await stopProc(edgeProc);
    await stopProc(serverProc);
    fs.rmSync(tempRoot, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(`[visual] FAILED: ${err.stack || err.message}`);
  process.exit(1);
});
