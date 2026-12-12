import { esc, icon, $ } from "./dom";
import { state, emit, on, persist, toast } from "./state";
import { get, post, q, tryGet, ApiError, wsUrl } from "./api";
import { acts } from "./actions";
import type { LiveBrowserStatus, PasswordSummary } from "./types";

interface BrowserState {
  running: boolean;
  visible: boolean;
  chromiumAvailable: boolean;
  chromiumPath: string | null;
  url: string;
  title: string;
  width: number;
  height: number;
  loading: boolean;
  statusChecked: boolean;
  note: string;
}

interface PcWindow {
  title: string;
  processName: string;
  pid: number;
}

interface PcInspectState {
  open: boolean;
  loading: boolean;
  error: string;
  width: number;
  height: number;
  pngBase64: string;
  windows: PcWindow[];
}

const QUICK_URLS: { label: string; url: string }[] = [
  { label: "GitHub", url: "https://github.com" },
  { label: "Claude", url: "https://claude.ai" },
  { label: "Local app (localhost:3000)", url: "http://localhost:3000" },
];

export function normalizeBrowserUrl(raw: string): string {
  const s = raw.trim();
  if (!s) return "";
  if (/^https?:\/\//i.test(s)) return s;
  if (/^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(s)) return `http://${s}`;
  return `https://${s}`;
}

const brw: BrowserState = {
  running: false,
  visible: false,
  chromiumAvailable: false,
  chromiumPath: null,
  url: "https://example.com",
  title: "",
  width: 1280,
  height: 800,
  loading: false,
  statusChecked: false,
  note: "",
};

const pc: PcInspectState = {
  open: false,
  loading: false,
  error: "",
  width: 0,
  height: 0,
  pngBase64: "",
  windows: [],
};

let matches: PasswordSummary[] = [];
let fillMenuOpen = false;
let lastMatchedUrl = "";
let bws: WebSocket | null = null;
let wsReconnectTimer: number | undefined;
let ro: ResizeObserver | null = null;
let resizeTimer: number | undefined;
let addressDraft: string | null = null;
let matchesRequest = 0;
let browserRequest = 0, inspectionRequest = 0;
let lastSentSize = "";
let moveAt = 0;
let lastFrameImg: HTMLImageElement | null = null;
let pendingFrameSrc: string | null = null;
let decodingFrame = false;
let viewRect = { left: 0, top: 0, width: 1280, height: 800 };

function clearStream(): void {
  ++matchesRequest;
  pendingFrameSrc = null;
  lastFrameImg = null;
  lastSentSize = "";
  const canvas = document.getElementById("brw-canvas") as HTMLCanvasElement | null;
  if (canvas) canvas.getContext("2d")?.clearRect(0, 0, canvas.width, canvas.height);
  matches = []; lastMatchedUrl = ""; fillMenuOpen = false;
  updateFillControl();
}

function sendWs(payload: Record<string, unknown>): boolean {
  if (!bws || bws.readyState !== WebSocket.OPEN) return false;
  try {
    bws.send(JSON.stringify(payload));
    return true;
  } catch {
    return false;
  }
}

function drawFrameToCanvas(): void {
  const canvas = document.getElementById("brw-canvas") as HTMLCanvasElement | null;
  const img = lastFrameImg;
  if (!canvas || !img || !img.naturalWidth || !img.naturalHeight) return;
  const cw = canvas.clientWidth;
  const ch = canvas.clientHeight;
  if (cw <= 0 || ch <= 0) return;

  const dpr = Math.min(2, window.devicePixelRatio || 1);
  const pw = Math.max(1, Math.round(cw * dpr));
  const ph = Math.max(1, Math.round(ch * dpr));
  if (canvas.width !== pw || canvas.height !== ph) {
    canvas.width = pw;
    canvas.height = ph;
  }

  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.save();
  ctx.fillStyle = "#0b0c0e";
  ctx.fillRect(0, 0, pw, ph);

  const scale = Math.min(pw / img.naturalWidth, ph / img.naturalHeight);
  const dw = img.naturalWidth * scale;
  const dh = img.naturalHeight * scale;
  const dx = (pw - dw) / 2;
  const dy = (ph - dh) / 2;
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(img, dx, dy, dw, dh);
  ctx.restore();

  viewRect = {
    left: dx / dpr,
    top: dy / dpr,
    width: dw / dpr,
    height: dh / dpr,
  };
}

function loadNextFrame(): void {
  if (decodingFrame || !pendingFrameSrc) return;
  const src = pendingFrameSrc;
  pendingFrameSrc = null;
  decodingFrame = true;
  const img = new Image();
  const socket = bws;
  img.onload = () => {
    decodingFrame = false;
    if (socket && socket === bws && brw.running) {
      lastFrameImg = img;
      drawFrameToCanvas();
    }
    if (pendingFrameSrc) loadNextFrame();
  };
  img.onerror = () => {
    decodingFrame = false;
    if (pendingFrameSrc) loadNextFrame();
  };
  img.src = src;
}

function queueFrame(rawData: string): void {
  if (!rawData) return;
  pendingFrameSrc = rawData.startsWith("data:") ? rawData : `data:image/jpeg;base64,${rawData}`;
  loadNextFrame();
}

function applyStatus(st: Partial<LiveBrowserStatus> & Record<string, any>): void {
  const prevRunning = brw.running;
  const prevUrl = brw.url;
  brw.running = Boolean(st.running);
  brw.visible = Boolean(st.visible);
  brw.chromiumAvailable = Boolean(st.chromiumAvailable ?? st.available ?? brw.chromiumAvailable);
  if (st.chromiumPath !== undefined) brw.chromiumPath = st.chromiumPath ?? null;
  if (typeof st.url === "string" && st.url) brw.url = st.url;
  if (typeof st.title === "string") brw.title = st.title;
  if (typeof st.width === "number" && st.width > 0) brw.width = st.width;
  if (typeof st.height === "number" && st.height > 0) brw.height = st.height;
  if (typeof st.note === "string") brw.note = st.note;
  brw.statusChecked = true;

  if (brw.running !== prevRunning) {
    if (!brw.running) {
      clearStream();
    }
    refreshPaneIfVisible();
  } else {
    syncUrlInput();
    syncToolbarStates();
  }
  if (brw.running && brw.url && brw.url !== prevUrl) {
    void refreshVaultMatches(brw.url);
  }
}

function syncUrlInput(): void {
  const inp = document.getElementById("brw-url") as HTMLInputElement | null;
  if (inp && addressDraft === null && document.activeElement !== inp && brw.url) {
    inp.value = brw.url;
  }
}

function syncToolbarStates(): void {
  const pane = document.querySelector<HTMLElement>('[data-testid="browser-pane"]');
  if (!pane) return;
  const idle = pane.querySelector<HTMLElement>(".brw-idle");
  if (idle) idle.classList.toggle("hidden", brw.running);
  const pop = pane.querySelector<HTMLElement>('[data-act="brw-popout"]');
  if (pop) {
    pop.setAttribute("aria-pressed", String(brw.visible));
    pop.classList.toggle("on", brw.visible);
  }
  const toggleBtn = pane.querySelector<HTMLElement>("[data-brw-power]");
  if (toggleBtn) {
    toggleBtn.dataset.act = brw.running ? "brw-stop" : "brw-start";
    toggleBtn.textContent = brw.running ? "Stop" : "Start";
  }
  const titleEl = pane.querySelector<HTMLElement>(".brw-status-title");
  if (titleEl) titleEl.textContent = brw.running ? (brw.title || brw.url || "Running") : "Idle";
}

function refreshPaneIfVisible(): void {
  if (state.view === "chat" && state.rpTab === "browser" && !state.transcriptViewer) {
    const body = document.getElementById("rp-body");
    if (body) paneBrowser(body);
  }
}

function connectBrowserWs(): void {
  if (state.demo || !state.live) return;
  if (bws && (bws.readyState === WebSocket.OPEN || bws.readyState === WebSocket.CONNECTING)) return;
  clearTimeout(wsReconnectTimer);
  try {
    bws = new WebSocket(wsUrl("/ws/browser"));
  } catch {
    return;
  }
  const socket = bws;
  bws.onopen = () => {
    if (socket !== bws) return;
    notifyBrowserResize();
  };
  bws.onmessage = (ev) => {
    if (socket !== bws) return;
    let m: any;
    try { m = JSON.parse(ev.data); } catch { return; }
    if (m.type === "meta") {
      applyStatus(m);
    } else if (m.type === "frame") {
      if (typeof m.width === "number" && m.width > 0) brw.width = m.width;
      if (typeof m.height === "number" && m.height > 0) brw.height = m.height;
      if (typeof m.url === "string" && m.url && m.url !== brw.url) {
        brw.url = m.url;
        syncUrlInput();
        void refreshVaultMatches(m.url);
      }
      if (typeof m.title === "string") brw.title = m.title;
      if (!brw.running) {
        brw.running = true;
        refreshPaneIfVisible();
      }
      queueFrame(String(m.data ?? ""));
    }
  };
  bws.onclose = () => {
    if (socket !== bws) return;
    bws = null;
    clearStream();
    if (brw.running && state.live && !state.demo) {
      clearTimeout(wsReconnectTimer);
      wsReconnectTimer = window.setTimeout(() => {
        if (brw.running) connectBrowserWs();
      }, 1200);
    }
  };
}

function closeBrowserWs(): void {
  clearTimeout(wsReconnectTimer);
  clearTimeout(resizeTimer);
  clearStream();
  try { bws?.close(); } catch { /* ignore */ }
  bws = null;
}

async function refreshStatus(): Promise<void> {
  const request = ++browserRequest;
  const st = await tryGet<LiveBrowserStatus & Record<string, any>>("/api/browser/live/status", {
    running: false,
    chromiumAvailable: false,
    url: brw.url,
  });
  if (request !== browserRequest) return;
  applyStatus(st);
  if (brw.running) {
    connectBrowserWs();
    void refreshVaultMatches(brw.url);
  }
}

async function refreshVaultMatches(targetUrl: string): Promise<void> {
  const request = ++matchesRequest;
  const clean = (targetUrl || "").trim();
  if (clean !== lastMatchedUrl) { matches = []; fillMenuOpen = false; updateFillControl(); }
  lastMatchedUrl = clean;
  if (!brw.running || !/^https?:\/\//i.test(clean)) return;
  let origin: string;
  try { origin = new URL(clean).origin; } catch { return; }
  const r = await tryGet<{ matches?: PasswordSummary[]; entries?: PasswordSummary[] } | PasswordSummary[]>(
    `/api/passwords/match${q({ url: origin })}`,
    { matches: [] }
  );
  if (request !== matchesRequest || !brw.running || lastMatchedUrl !== clean || brw.url !== clean) return;
  const list = Array.isArray(r) ? r : (r?.matches ?? r?.entries ?? []);
  matches = Array.isArray(list) ? list : [];
  if (!matches.length) fillMenuOpen = false;
  updateFillControl();
}

function fillControlHtml(): string {
  if (!matches.length || brw.loading || !brw.running || addressDraft !== null || lastMatchedUrl !== brw.url) return "";
  return `<div class="brw-fill-wrap" id="brw-fill-wrap" style="position:relative;display:inline-flex">
    <button class="btn-sec btn-sm brw-fill-btn" data-testid="brw-fill-login" data-act="brw-fill-toggle" aria-expanded="${fillMenuOpen}" title="Fill a saved login from your encrypted Password Vault" style="display:inline-flex;align-items:center;gap:5px">
      ${icon("key", 12)}<span>Fill saved login</span><span class="mono" style="font-size:10.5px;color:var(--vecto)">${matches.length}</span>
    </button>
    ${fillMenuOpen ? `<div class="menu open brw-fill-menu" role="menu" aria-label="Saved logins for this site" style="top:calc(100% + 4px);right:0;left:auto;min-width:220px">
      <div class="mh">Saved logins (passwords stay private)</div>
      ${matches.map((m) => {
        const siteLabel = (m as any).host || (m as any).site || m.siteUrl || "";
        return `<button class="mi" role="menuitem" data-act="brw-vault-fill" data-id="${esc(m.id)}">
          <span class="nm ell">${esc(m.name || siteLabel)}</span>
          <span class="ds ell">${esc(m.username || siteLabel)}</span>
        </button>`;
      }).join("")}
    </div>` : ""}
  </div>`;
}

function updateFillControl(): void {
  const host = document.getElementById("brw-fill-host");
  if (host) host.innerHTML = fillControlHtml();
}

function pcDrawerHtml(): string {
  if (!pc.open) return "";
  return `<div class="brw-inspect brw-pc-drawer" data-testid="brw-pc-drawer">
    <div class="brw-pc-head">
      <span class="brw-pc-title" style="min-width:0">${icon("monitor", 13)}<span class="ell">Computer Use · Desktop Preview</span>${pc.width && pc.height ? `<span class="mono" style="color:var(--text-3);font-size:11px;flex-shrink:0">${pc.width}×${pc.height}</span>` : ""}</span>
      <span class="btn-row" style="gap:4px;flex-shrink:0">
        <button class="btn-sec btn-sm" data-act="brw-inspect-refresh" ${pc.loading ? "disabled" : ""}>Refresh</button>
        <button class="btn-ghost btn-sm" data-act="brw-inspect-close" aria-label="Close Desktop Preview">${icon("x", 12)} Close</button>
      </span>
    </div>
    <div class="brw-pc-note">Shows a snapshot of your entire Windows monitor plus open apps — move another app into view or put VectoCode side-by-side to preview what Computer Use sees.</div>
    ${pc.loading ? `<div class="empty-note">Capturing your screen and open apps...</div>` : ""}
    ${pc.error ? `<div class="wc-s" style="color:var(--red)">${esc(pc.error)}</div>` : ""}
    <div class="brw-pc-body">
      ${pc.pngBase64 ? `<div><img class="brw-pc-shot" src="data:image/png;base64,${esc(pc.pngBase64)}" alt="Current desktop screen"></div>` : ""}
      <div class="brw-pc-wins" style="min-width:0">
        <div class="brw-pc-sub">Open apps (${pc.windows.length})</div>
        ${pc.windows.length ? pc.windows.slice(0, 10).map((w) => `<div class="brw-pc-win"><span class="ell">${esc(w.title || "(untitled)")}</span><span class="mono" style="color:var(--text-3);flex-shrink:0">${esc(w.processName)}</span></div>`).join("") : `<div class="empty-note">No open app windows returned.</div>`}
      </div>
    </div>
  </div>`;
}

function updatePcDrawer(): void {
  const host = document.getElementById("brw-pc-host");
  if (host) host.innerHTML = pcDrawerHtml();
}

function forgetInspection(): void {
  ++inspectionRequest;
  Object.assign(pc, { open: false, loading: false, error: "", width: 0, height: 0, pngBase64: "", windows: [] });
  updatePcDrawer();
}

async function fetchPcInspection(): Promise<void> {
  if (!pc.open) return;
  const request = ++inspectionRequest;
  pc.pngBase64 = ""; pc.windows = []; pc.width = pc.height = 0;
  pc.loading = true;
  pc.error = "";
  updatePcDrawer();
  try {
    const [shot, wins] = await Promise.all([
      get<{ width: number; height: number; pngBase64: string }>("/api/computer/screenshot"),
      tryGet<{ windows: PcWindow[] }>("/api/computer/windows", { windows: [] }),
    ]);
    if (request !== inspectionRequest || !pc.open) return;
    pc.width = shot?.width ?? 0;
    pc.height = shot?.height ?? 0;
    pc.pngBase64 = shot?.pngBase64 ?? "";
    pc.windows = Array.isArray(wins?.windows) ? wins.windows : [];
  } catch (e) {
    if (request !== inspectionRequest || !pc.open) return;
    pc.error = e instanceof ApiError && e.status === 0
      ? "Screen inspection needs the VectoCode engine running."
      : (e as Error).message;
  } finally {
    if (request === inspectionRequest) { pc.loading = false; updatePcDrawer(); }
  }
}

function mapCanvasPoint(canvas: HTMLCanvasElement, clientX: number, clientY: number): { x: number; y: number } {
  const r = canvas.getBoundingClientRect();
  const cx = clientX - r.left;
  const cy = clientY - r.top;
  const vr = brw.running && lastFrameImg ? viewRect : { left: 0, top: 0, width: Math.max(1, r.width), height: Math.max(1, r.height) };
  const nx = Math.max(0, Math.min(1, (cx - vr.left) / Math.max(1, vr.width)));
  const ny = Math.max(0, Math.min(1, (cy - vr.top) / Math.max(1, vr.height)));
  return {
    x: Math.round(nx * brw.width * 10) / 10,
    y: Math.round(ny * brw.height * 10) / 10,
  };
}

function keyModifiers(e: KeyboardEvent): number {
  return (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);
}

function bindCanvasEvents(canvas: HTMLCanvasElement): void {
  if (canvas.dataset.bound === "1") return;
  canvas.dataset.bound = "1";

  const btnName = (b: number) => (b === 1 ? "middle" : b === 2 ? "right" : "left");

  canvas.addEventListener("pointerdown", (e) => {
    if (!brw.running) return;
    e.preventDefault();
    canvas.focus({ preventScroll: true });
    if (!bws || bws.readyState !== WebSocket.OPEN) connectBrowserWs();
    const { x, y } = mapCanvasPoint(canvas, e.clientX, e.clientY);
    sendWs({ type: "mouse", event: "mousePressed", x, y, button: btnName(e.button), clickCount: e.detail || 1 });
  });

  canvas.addEventListener("pointerup", (e) => {
    if (!brw.running) return;
    const { x, y } = mapCanvasPoint(canvas, e.clientX, e.clientY);
    sendWs({ type: "mouse", event: "mouseReleased", x, y, button: btnName(e.button), clickCount: e.detail || 1 });
  });

  canvas.addEventListener("pointermove", (e) => {
    if (!brw.running) return;
    const now = performance.now();
    if (now - moveAt < 32) return;
    moveAt = now;
    const { x, y } = mapCanvasPoint(canvas, e.clientX, e.clientY);
    sendWs({ type: "mouse", event: "mouseMoved", x, y, button: "none", clickCount: 0 });
  });

  canvas.addEventListener("wheel", (e) => {
    if (!brw.running) return;
    e.preventDefault();
    const { x, y } = mapCanvasPoint(canvas, e.clientX, e.clientY);
    sendWs({ type: "mouse", event: "mouseWheel", x, y, button: "none", clickCount: 0, deltaX: e.deltaX, deltaY: e.deltaY });
  }, { passive: false });

  canvas.addEventListener("contextmenu", (e) => {
    if (brw.running) e.preventDefault();
  });

  canvas.addEventListener("keydown", (e) => {
    if (!brw.running) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v") return; // let paste event send text
    if (e.key === "Escape" && state.rpExpanded) return; // allow Esc to exit expanded view
    e.preventDefault();
    const text = e.key === "Enter" ? "\r" : e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey ? e.key : "";
    sendWs({ type: "key", event: "keyDown", key: e.key, code: e.code, text, modifiers: keyModifiers(e) });
  });

  canvas.addEventListener("keyup", (e) => {
    if (!brw.running) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v") return;
    e.preventDefault();
    sendWs({ type: "key", event: "keyUp", key: e.key, code: e.code, text: "", modifiers: keyModifiers(e) });
  });

  canvas.addEventListener("paste", (e) => {
    if (!brw.running) return;
    const txt = e.clipboardData?.getData("text");
    if (txt) {
      e.preventDefault();
      sendWs({ type: "text", text: txt });
    }
  });
}

function observeCanvasWrap(wrap: HTMLElement): void {
  ro?.disconnect();
  ro = new ResizeObserver(() => {
    drawFrameToCanvas();
    notifyBrowserResize();
  });
  ro.observe(wrap);
}

export function notifyBrowserResize(): void {
  if (!brw.running) return;
  const wrap = document.getElementById("brw-canvas-wrap");
  if (!wrap) return;
  const w = Math.max(320, Math.min(2560, Math.round(wrap.clientWidth)));
  const h = Math.max(240, Math.min(1600, Math.round(wrap.clientHeight)));
  if (w < 100 || h < 100) return;
  const key = `${w}x${h}`;
  if (key === lastSentSize) return;
  clearTimeout(resizeTimer);
  resizeTimer = window.setTimeout(() => {
    lastSentSize = key;
    sendWs({ type: "resize", width: w, height: h });
  }, 180);
}

async function startBrowser(targetUrl?: string, visibleOverride?: boolean): Promise<void> {
  if (brw.loading) return;
  const request = ++browserRequest;
  const raw = (targetUrl ?? ($<HTMLInputElement>("#brw-url")?.value.trim() || brw.url || "https://example.com")).trim();
  const url = normalizeBrowserUrl(raw) || "https://example.com";
  addressDraft = url;
  const wrap = document.getElementById("brw-canvas-wrap");
  const width = wrap && wrap.clientWidth >= 320 ? Math.min(2560, Math.round(wrap.clientWidth)) : brw.width || 1280;
  const height = wrap && wrap.clientHeight >= 240 ? Math.min(1600, Math.round(wrap.clientHeight)) : brw.height || 800;
  brw.loading = true;
  refreshPaneIfVisible();
  try {
    const st = await post<LiveBrowserStatus & Record<string, any>>("/api/browser/live/start", {
      url,
      width,
      height,
      visible: visibleOverride ?? brw.visible,
    });
    if (request !== browserRequest) return;
    if (addressDraft === url) addressDraft = null;
    lastSentSize = "";
    applyStatus(st);
    connectBrowserWs();
    void refreshVaultMatches(st.url || url);
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "The VectoCode engine is not running." : (e as Error).message, true);
  } finally {
    brw.loading = false;
    refreshPaneIfVisible();
  }
}

async function stopBrowser(): Promise<void> {
  ++browserRequest;
  brw.loading = true;
  refreshPaneIfVisible();
  try {
    await post("/api/browser/live/stop", {});
    closeBrowserWs();
    applyStatus({ running: false, visible: false });
  } catch (e) {
    toast((e as Error).message, true);
  } finally {
    brw.loading = false;
    refreshPaneIfVisible();
  }
}

async function navigateBrowser(rawUrl: string): Promise<void> {
  const url = normalizeBrowserUrl(rawUrl);
  if (!url) { toast("Type a web address first.", true); return; }
  addressDraft = url;
  updateFillControl();
  if (!brw.running) {
    await startBrowser(url);
    return;
  }
  const request = ++browserRequest;
  try {
    const st = await post<LiveBrowserStatus & Record<string, any>>("/api/browser/live/navigate", { url });
    if (request !== browserRequest) return;
    if (addressDraft === url) addressDraft = null;
    applyStatus(st);
    connectBrowserWs();
    void refreshVaultMatches(st.url || url);
  } catch (e) {
    toast((e as Error).message, true);
  }
}

export async function openInBrowserTab(url: string): Promise<void> {
  state.view = "chat";
  state.rpTab = "browser";
  state.rpOpen = true;
  state.transcriptViewer = null;
  document.body.classList.remove("rp-closed");
  persist();
  emit("nav", "rp");
  await navigateBrowser(url);
}

export function openPcScreenInspect(): void {
  state.view = "chat";
  state.rpTab = "browser";
  state.rpOpen = true;
  state.transcriptViewer = null;
  document.body.classList.remove("rp-closed");
  pc.open = true;
  persist();
  emit("nav", "rp");
  void fetchPcInspection();
}

export function paneBrowser(b: HTMLElement): void {
  if (!brw.statusChecked && !state.demo && !brw.loading) {
    void refreshStatus();
  } else if (brw.running && (!bws || bws.readyState !== WebSocket.OPEN)) {
    connectBrowserWs();
  }
  const detectionLine = brw.chromiumAvailable
    ? "Ready on this computer"
    : brw.statusChecked
      ? "Install Chrome or Edge on this computer to use the built-in browser."
      : "Checking browser availability on this computer...";

  b.innerHTML = `<div class="brw-wrap" data-testid="browser-pane">
    <div class="brw-bar">
      <button class="x-btn" data-act="brw-back" aria-label="Back" title="Back" ${brw.running ? "" : "disabled"}>${icon("back", 14)}</button>
      <button class="x-btn" data-act="brw-forward" aria-label="Forward" title="Forward" ${brw.running ? "" : "disabled"}>${icon("forward", 14)}</button>
      <button class="x-btn" data-act="brw-reload" aria-label="Reload" title="Reload" ${brw.running ? "" : "disabled"}>${icon("refresh", 13)}</button>
      <button class="btn-ghost btn-sm" data-act="brw-home" aria-label="Home" title="Go to start page">Home</button>
      <input class="field mono" id="brw-url" type="text" value="${esc(addressDraft ?? brw.url)}" placeholder="Type a website address, e.g. github.com or example.com" aria-label="Website address">
      <button class="btn-sec btn-sm" data-act="brw-go">Go</button>
      <span id="brw-fill-host">${fillControlHtml()}</span>
      <button class="btn-sec btn-sm ${brw.visible ? "on" : ""}" data-act="brw-popout" aria-pressed="${brw.visible}" title="Open in a separate browser window" style="display:inline-flex;align-items:center;gap:5px">${icon("external", 12)}<span>Separate window</span></button>
      <button class="btn-sec btn-sm ${pc.open ? "on" : ""}" data-testid="brw-inspect-pc" data-act="brw-inspect-pc" aria-pressed="${pc.open}" title="See your PC screen and open apps" style="display:inline-flex;align-items:center;gap:5px">${icon("monitor", 12)}<span>Inspect PC screen</span></button>
      <button class="btn-sec btn-sm" data-act="toggle-rp-expand" title="${state.rpExpanded ? "Exit full screen" : "Open full screen"}" style="display:inline-flex;align-items:center;gap:5px">${icon(state.rpExpanded ? "collapse" : "expand", 12)}<span>${state.rpExpanded ? "Exit full screen" : "Open full screen"}</span></button>
      <button class="${brw.running ? "btn-ghost btn-sm btn-danger" : "btn-cta btn-sm"}" data-brw-power data-act="${brw.running ? "brw-stop" : "brw-start"}" ${brw.loading ? "disabled" : ""}>${brw.running ? "Stop" : "Start"}</button>
    </div>
    <div id="brw-pc-host">${pcDrawerHtml()}</div>
    <div class="brw-stage" id="brw-canvas-wrap">
      <canvas id="brw-canvas" class="brw-canvas" tabindex="${brw.running ? 0 : -1}" aria-label="Live built-in browser view" style="${brw.running ? "width:100%;height:100%" : "position:absolute;inset:0;width:100%;height:100%;opacity:0;pointer-events:none"}"></canvas>
      <div class="brw-idle ${brw.running ? "hidden" : ""}" data-testid="browser-idle">
        <div style="color:var(--text-3)">${icon("globe", 26)}</div>
        <div style="font-size:15px;font-weight:600;color:var(--text)">Built-in Browser</div>
        <p>Preview websites, fill saved logins from your vault, and let helpers check live pages right inside VectoCode.</p>
        <div class="btn-row" style="justify-content:center">
          <button class="btn-cta" data-testid="brw-start-btn" data-act="brw-start" ${brw.loading ? "disabled" : ""}>${brw.loading ? "Starting..." : "Start browser"}</button>
        </div>
        <div class="pill-row" style="justify-content:center">
          ${QUICK_URLS.map((u) => `<button class="pop-chip" data-act="brw-quick" data-url="${esc(u.url)}" title="${esc(u.url)}">${esc(u.label)}</button>`).join("")}
        </div>
        <div style="font-size:11.5px;color:var(--text-3);overflow-wrap:anywhere">${esc(detectionLine)}</div>
      </div>
    </div>
  </div>`;

  const canvas = document.getElementById("brw-canvas") as HTMLCanvasElement | null;
  const wrap = document.getElementById("brw-canvas-wrap");
  if (canvas) {
    bindCanvasEvents(canvas);
    if (brw.running && lastFrameImg) drawFrameToCanvas();
  }
  if (wrap) observeCanvasWrap(wrap);
  const urlInput = document.getElementById("brw-url") as HTMLInputElement | null;
  urlInput?.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void navigateBrowser(urlInput.value);
    }
  });
}

export function initBrowserPane(): void {
  on("project-reset", forgetInspection);
  on("worktree-reset", forgetInspection);
  on("rp", () => { if (!state.rpOpen || state.rpTab !== "browser" || state.transcriptViewer) forgetInspection(); });
  on("nav", () => { if (state.view !== "chat" || state.rpTab !== "browser") forgetInspection(); });
  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.id === "brw-url") {
      addressDraft = t.value === brw.url ? null : t.value;
      fillMenuOpen = false;
      updateFillControl();
    }
  });
  document.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    if (fillMenuOpen && !target.closest("#brw-fill-wrap")) {
      fillMenuOpen = false;
      updateFillControl();
    }
  });

  acts["brw-start"] = () => void startBrowser();
  acts["brw-stop"] = () => void stopBrowser();
  acts["brw-go"] = () => {
    const v = $<HTMLInputElement>("#brw-url")?.value ?? brw.url;
    void navigateBrowser(v);
  };
  acts["brw-home"] = () => {
    const homeUrl = "https://example.com";
    brw.url = homeUrl;
    syncUrlInput();
    if (brw.running) void navigateBrowser(homeUrl);
    else void startBrowser(homeUrl);
  };
  acts["brw-quick"] = (b) => {
    const u = b.dataset.url;
    if (u) {
      brw.url = u;
      void startBrowser(u);
    }
  };
  acts["brw-back"] = async () => {
    if (!brw.running) return;
    if (!sendWs({ type: "back" })) {
      try { await post("/api/browser/live/action", { action: "back", source: "user" }); } catch (e) { toast((e as Error).message, true); }
    }
  };
  acts["brw-forward"] = async () => {
    if (!brw.running) return;
    if (!sendWs({ type: "forward" })) {
      try { await post("/api/browser/live/action", { action: "forward", source: "user" }); } catch (e) { toast((e as Error).message, true); }
    }
  };
  acts["brw-reload"] = async () => {
    if (!brw.running) return;
    if (!sendWs({ type: "reload" })) {
      try { await post("/api/browser/live/action", { action: "reload", source: "user" }); } catch (e) { toast((e as Error).message, true); }
    }
  };
  acts["brw-popout"] = () => {
    if (!brw.running) {
      brw.visible = !brw.visible;
      syncToolbarStates();
      return;
    }
    void startBrowser(brw.url, !brw.visible);
  };
  acts["brw-fill-toggle"] = () => {
    fillMenuOpen = !fillMenuOpen;
    updateFillControl();
  };
  acts["brw-vault-fill"] = async (b) => {
    const entryId = b.dataset.id;
    fillMenuOpen = false;
    updateFillControl();
    if (!entryId || brw.loading || addressDraft !== null || lastMatchedUrl !== brw.url || !matches.some((m) => m.id === entryId)) return;
    if (!brw.running) { toast("Start the built-in browser first.", true); return; }
    try {
      const r = await post<{ ok: boolean; filledUsername: boolean; filledPassword: boolean; submitted: boolean }>(
        "/api/browser/live/vault-fill",
        { entryId, submit: false }
      );
      if (r.filledUsername || r.filledPassword) {
        toast(r.filledUsername && r.filledPassword ? "Filled login details. Review them before signing in." :
          r.filledUsername ? "Filled username only. Review it before signing in." : "Filled password only. Review it before signing in.");
      } else {
        toast("No visible login form found on this page.", true);
      }
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  acts["brw-inspect-pc"] = () => {
    pc.open = !pc.open;
    if (!pc.open) forgetInspection();
    const btn = document.querySelector<HTMLElement>('[data-testid="brw-inspect-pc"]');
    if (btn) {
      btn.classList.toggle("on", pc.open);
      btn.setAttribute("aria-pressed", String(pc.open));
    }
    updatePcDrawer();
    requestAnimationFrame(() => notifyBrowserResize());
    if (pc.open) void fetchPcInspection();
  };
  acts["brw-inspect-refresh"] = () => void fetchPcInspection();
  acts["brw-inspect-close"] = () => {
    forgetInspection();
    const btn = document.querySelector<HTMLElement>('[data-testid="brw-inspect-pc"]');
    if (btn) {
      btn.classList.remove("on");
      btn.setAttribute("aria-pressed", "false");
    }
    updatePcDrawer();
    requestAnimationFrame(() => notifyBrowserResize());
  };
}
