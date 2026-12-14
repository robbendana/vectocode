import { offerSpeech } from "./voice-setup";
import "./styles.css";
import "./review-workspace.css";
import { MARK, icon, $, lsGet, lsSet } from "./dom";
import { state, emit, on, persist, defaultPanelWidth } from "./state";
import { installDispatcher, acts } from "./actions";
import { boot } from "./data";
import { initSidebar, renderSidebar, closePopover } from "./sidebar";
import { initCenter, renderCenter } from "./center";
import { initComposer, recoverDrafts } from "./composer";
import { initPanels, renderRight, initialPanelLoad } from "./panels";
import { initOverlays } from "./overlays";
import { initSettingsView } from "./settings-view";
import { initExtensions } from "./extensions-view";
import { initSchedules } from "./schedules-view";
import { applyDensity } from "./settings-store";
import { initReview, loadComments } from "./review";
import { initI18n, setLang, getLang } from "./i18n";
import { initVoice, refreshVoice } from "./voice";
import { isCompanion, mountCompanion, initCompanionSettings } from "./companion";
import { inTauri, loadCaps, openExternalUrl } from "./native";
import { fitAll, ox } from "./outputs";
import { initBrowserPane, notifyBrowserResize } from "./browser-pane";
import { initGithub, refreshGithubStatus, handleGithubRedirectOnBoot } from "./github";
import { initVaultView, refreshVaultData } from "./vault-view";
import { initConnectorsView, refreshConnectors } from "./connectors-view";
import { initAttention } from "./attention";
import "./platinum.css";
import "./changes.css";
import "./fleet.css";
import "./compact-chat.css";
import "./selection.css";
import { initDesktopMenu } from "./desktop-menu";

const DYNAMIC_IMPORT_ERR_RE =
  /Failed to fetch dynamically imported module|Importing a module script failed|error loading dynamically imported module|Unable to preload CSS/i;

function isDynamicImportError(reason: unknown): boolean {
  if (!reason) return false;
  if (typeof reason === "string") return DYNAMIC_IMPORT_ERR_RE.test(reason);
  if (typeof reason === "object") {
    const rec = reason as { message?: unknown; name?: unknown };
    const msg = typeof rec.message === "string" ? rec.message : String(reason);
    return DYNAMIC_IMPORT_ERR_RE.test(msg);
  }
  return false;
}

function showReloadRecovery(): void {
  const host = document.getElementById("toasts") ?? document.body;
  if (!host) return;
  let bar = host.querySelector<HTMLElement>('[data-testid="reload-recovery-toast"]');
  if (!bar) {
    bar = document.createElement("div");
    bar.className = "toast warn";
    bar.dataset.testid = "reload-recovery-toast";
    bar.setAttribute("role", "status");
    bar.style.cssText = "pointer-events:auto;display:flex;align-items:center;gap:10px;padding:8px 10px 8px 14px;";
    const msg = document.createElement("span");
    msg.textContent = "A newer version of VectoCode is ready — reload to continue";
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "btn-cta btn-sm";
    btn.dataset.act = "reload-app";
    btn.textContent = "Reload";
    bar.append(msg, btn);
    host.append(bar);
  }
}

window.addEventListener("vite:preloadError", (event) => {
  event.preventDefault();
  showReloadRecovery();
});
window.addEventListener("unhandledrejection", (event) => {
  if (!isDynamicImportError(event.reason)) return;
  event.preventDefault();
  showReloadRecovery();
});
window.addEventListener("error", (event) => {
  if (!isDynamicImportError(event.error ?? event.message)) return;
  event.preventDefault();
  showReloadRecovery();
});

function startShell(): void {
const app = document.getElementById("app")!;
const isMobile = () => window.matchMedia("(max-width: 860px)").matches;

app.innerHTML = `
  <header class="winbar">
    <div class="wb-left">
      <span class="wb-mark">${MARK}</span>
      <span class="engine-pill" id="engine-pill" role="status"><i></i><span></span></span>
      <button class="wb-btn" id="btn-sb" data-act="toggle-sb" title="Toggle sidebar" aria-label="Toggle sidebar">${icon("panelL")}</button>
    </div>
    <div class="wb-right">
      <button class="wb-btn" id="btn-voice" data-testid="voice-toggle" data-voice-live data-act="voice-toggle" title="Start voice with microphone" aria-label="Start voice with microphone">${icon("wave")}</button>
      <button class="wb-btn lang-btn" data-testid="language-toggle" data-lang-toggle data-act="toggle-lang" title="Language" aria-label="Switch language"><b data-l="en" class="on">EN</b>/<b data-l="es">ES</b></button>
      <button class="wb-btn" id="btn-rp" data-act="toggle-rp" title="Toggle right panel (Ctrl+.)" aria-label="Toggle right panel">${icon("panelR")}</button>
    </div>
  </header>
  <div class="workspace">
    <aside class="sidebar" id="sidebar" aria-label="Navigation"></aside>
    <div class="sb-resizer" id="sb-resizer" role="separator" aria-orientation="vertical" aria-label="Resize sidebar" tabindex="0"></div>
    <main class="center" id="center"></main>
    <div class="rp-resizer" id="rp-resizer" role="separator" aria-orientation="vertical" aria-label="Resize right panel" tabindex="0"></div>
    <aside class="right-panel" id="rp" aria-label="Workbench">
      <div class="rp-tabs" id="rp-tabs" role="tablist"></div>
      <div class="rp-pane on" id="rp-body" style="overflow:hidden;display:flex;flex-direction:column;flex:1;min-height:0"></div>
      <div class="term-dock" id="term-dock"><button class="term-head" id="term-toggle" data-act="term-toggle" aria-expanded="false"><span class="l">${icon("term", 13)}Terminal</span><span class="term-chev" aria-hidden="true">${icon("chev", 12)}</span></button><div class="term-body" id="term-body"></div></div>
    </aside>
    <div class="scrim" data-act="close-panels"></div>
  </div>
  <div class="settings-layer" id="settings-layer" hidden></div>
  <div id="pop-host"></div><div id="overlay-host"></div><div id="voice-bubble" class="voice-bubble" data-testid="voice-bubble" hidden></div><div class="toasts" id="toasts" aria-live="polite"></div>`;

installDispatcher(document.body);
initSidebar(); initCenter(); initComposer(); initReview(); initPanels(); initOverlays(); initSettingsView(); initExtensions(); initSchedules(); initVoice(); initCompanionSettings();
initBrowserPane(); initGithub(); initVaultView(); initConnectorsView();
initAttention();

const savedSidebar = lsGet<number>("vc.sbWidth", 0);
let sidebarWidth = Number.isFinite(savedSidebar) ? savedSidebar : 0;
const preferredSidebar = () => Math.round(Math.min(320, Math.max(218, window.innerWidth * .1825)));
const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

function layoutPanes(): void {
  const width = window.innerWidth;
  const mobile = isMobile();
  const sidebar = state.sbOpen && !state.rpExpanded && !mobile;
  const tools = state.rpOpen && !document.body.classList.contains("no-rp") && !mobile;
  const minCenter = clamp(width - 518, 335, 410);
  const leftMax = Math.min(500, width - minCenter - (tools ? 300 : 0));
  const left = clamp(sidebarWidth || preferredSidebar(), 208, leftMax);
  const rightMax = width - (sidebar ? left : 0) - minCenter;
  const chart = state.rpTab === "work" && state.workPage === "fleet";
  const desired = chart && !lsGet<number>("vc.rpManual", 0) ? Math.max(state.rpWidth, Math.min(860, Math.round(width * .46))) : state.rpWidth;
  const right = clamp(desired, 300, rightMax);
  const doc = document.documentElement;
  doc.style.setProperty("--sbw", `${left}px`);
  doc.style.setProperty("--rpw", `${right}px`);
  for (const [name, value, min, max] of [["sb", left, 208, leftMax], ["rp", right, 300, rightMax]] as const) {
    const separator = document.getElementById(name + "-resizer")!;
    separator.setAttribute("aria-valuenow", String(value));
    separator.setAttribute("aria-valuemin", String(min));
    separator.setAttribute("aria-valuemax", String(Math.max(min, max)));
  }
}

function applyChrome(): void {
  if (state.view !== "chat" && state.view !== "settings" && state.view !== "extensions" && state.rpExpanded) { state.rpExpanded = false; persist(); }
  document.body.classList.toggle("sb-closed", !state.sbOpen);
  document.body.classList.toggle("rp-closed", !state.rpOpen);
  document.body.classList.toggle("rp-expanded", state.rpExpanded && state.rpOpen && (state.view === "chat" || state.view === "settings" || state.view === "extensions"));
  layoutPanes();
  const pill = $("#engine-pill")!;
  pill.className = "engine-pill " + (state.demo ? "demo" : state.live ? "live" : "");
  pill.lastElementChild!.textContent = state.demo ? "demo data" : state.live ? "engine on" : "engine off";
}

acts["toggle-sb"] = () => {
  if (isMobile()) document.body.classList.toggle("m-sb");
  else if (state.rpExpanded) { state.rpExpanded = false; state.sbOpen = true; persist(); emit("rp"); requestAnimationFrame(() => { fitAll(); notifyBrowserResize(); }); }
  else { state.sbOpen = !state.sbOpen; persist(); applyChrome(); }
  document.body.classList.remove("m-rp");
};
acts["toggle-rp"] = () => {
  if (state.view !== "chat") return;
  if (isMobile()) { document.body.classList.toggle("m-rp"); document.body.classList.remove("m-sb"); }
  else { state.rpOpen = !state.rpOpen; if (!state.rpOpen) state.rpExpanded = false; persist(); emit("rp"); requestAnimationFrame(() => { fitAll(); notifyBrowserResize(); }); }
};
acts["toggle-rp-expand"] = () => {
  if (state.view !== "chat") { state.view = "chat"; emit("nav"); }
  state.rpOpen = true;
  state.rpExpanded = !state.rpExpanded;
  persist();
  emit("rp");
  if (isMobile()) { document.body.classList.add("m-rp"); document.body.classList.remove("m-sb"); }
  requestAnimationFrame(() => { fitAll(); notifyBrowserResize(); });
};
acts["toggle-lang"] = () => setLang(getLang() === "en" ? "es" : "en");
acts["reload-app"] = () => window.location.reload();
acts["close-panels"] = () => document.body.classList.remove("m-sb", "m-rp");
on("rp", applyChrome);
on("nav", () => { applyChrome(); document.body.classList.remove("m-rp"); });

// A translated off-screen drawer remains keyboard-focusable unless marked inert.
function syncDrawers(): void {
  const mobile = isMobile();
  const left = document.body.classList.contains("m-sb");
  const right = document.body.classList.contains("m-rp");
  if (mobile && !right && state.rpExpanded) {
    state.rpExpanded = false;
    emit("rp");
  }
  $("#sidebar")!.inert = mobile && !left;
  $("#rp")!.inert = mobile && !right;
  $("#center")!.inert = mobile && (left || right);
  $("#btn-sb")!.setAttribute("aria-expanded", String(mobile ? left : state.sbOpen && !state.rpExpanded));
  $("#btn-rp")!.setAttribute("aria-expanded", String(mobile ? right : state.rpOpen && state.view === "chat"));
  $("#btn-rp")!.toggleAttribute("disabled", state.view !== "chat");
}
new MutationObserver(syncDrawers).observe(document.body, { attributes: true, attributeFilter: ["class"] });
window.matchMedia("(max-width: 860px)").addEventListener("change", syncDrawers);
syncDrawers();

// Keep each preferred width independent of temporary constraints on smaller screens.
function initSplitter(side: "sb" | "rp"): void {
  const separator = document.getElementById(side + "-resizer")!;
  const leading = side === "sb";
  const resize = (target: number) => {
    const next = clamp(Math.round(target), Number(separator.ariaValueMin), Number(separator.ariaValueMax));
    if (leading) sidebarWidth = next;
    else { state.rpWidth = next; lsSet("vc.rpManual", 1); }
    layoutPanes(); fitAll(); notifyBrowserResize();
  };
  const saveWidth = () => leading ? lsSet("vc.sbWidth", sidebarWidth) : persist();
  separator.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || separator.classList.contains("drag")) return;
    event.preventDefault();
    separator.setPointerCapture(event.pointerId);
    separator.classList.add("drag");
    const move = (ev: PointerEvent) => {
      if (ev.pointerId === event.pointerId) resize(leading ? ev.clientX : window.innerWidth - ev.clientX);
    };
    const end = () => {
      separator.classList.remove("drag");
      separator.removeEventListener("pointermove", move);
      saveWidth();
    };
    separator.addEventListener("pointermove", move);
    separator.addEventListener("lostpointercapture", end, { once: true });
  });
  separator.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const direction = (event.key === "ArrowRight") === leading ? 1 : -1;
    resize(Number(separator.ariaValueNow) + 16 * direction);
    saveWidth();
  });
  separator.addEventListener("dblclick", () => {
    if (leading) sidebarWidth = 0;
    else { state.rpWidth = defaultPanelWidth(); lsSet("vc.rpManual", 0); }
    saveWidth(); layoutPanes(); fitAll(); notifyBrowserResize();
  });
}
initSplitter("sb"); initSplitter("rp");
// WebKitGTK can keep the previous media rules after tiling, maximizing and
// restoring. Refresh one small sheet when resizing settles. Inline properties
// alone did not refresh the rules. Keep the live DOM, focus and draft intact.
const viewport = inTauri() && navigator.platform.startsWith("Linux")
  ? document.head.appendChild(document.createElement("style")) : null;
let viewportTimer = 0;
window.addEventListener("resize", () => {
  layoutPanes();
  if (!viewport) return;
  clearTimeout(viewportTimer);
  viewportTimer = window.setTimeout(() => {
    viewport.textContent = `#app{--client-width:${innerWidth}px;--client-height:${innerHeight}px}`;
    layoutPanes();
  }, 60);
});
document.addEventListener("keydown", (e) => {
  if (e.defaultPrevented || e.isComposing || document.querySelector("dialog[open], .overlay-bg, #settings-layer:not([hidden])")) return;
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "." || e.key === ">")) {
    e.preventDefault(); (acts["toggle-rp-expand"] as any)(document.body, e);
  } else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key === ".") {
    e.preventDefault(); (acts["toggle-rp"] as any)(document.body, e);
  } else if (e.key === "Escape") {
    if (document.querySelector(".pop, .menu.open")) return;
    const activeEl = document.activeElement as HTMLElement | null;
    const busyEl = !!activeEl && /^(INPUT|TEXTAREA|SELECT)$/.test(activeEl.tagName);
    if (state.rpExpanded && !busyEl) {
      state.rpExpanded = false; persist(); emit("rp");
      requestAnimationFrame(() => { fitAll(); notifyBrowserResize(); });
    } else if (isMobile() && document.body.matches(".m-sb, .m-rp")) {
      const target = document.body.classList.contains("m-sb") ? "#btn-sb" : "#btn-rp";
      document.body.classList.remove("m-sb", "m-rp");
      $(target)?.focus();
    } else if (state.view !== "chat" && (!busyEl || activeEl?.id === "settings-search")) {
      state.view = "chat";
      emit("nav");
      $("#prompt")?.focus();
    } else if (state.view === "chat" && ox.big && !busyEl) {
      ox.big = false;
      emit("nav", "rp");
      $("#prompt")?.focus();
    }
  }
});
document.addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  if (!t.closest("#sb-pop") && !t.closest('[data-act="open-sb-filter"]')) closePopover();
  const extLink = t.closest<HTMLAnchorElement>('a[target="_blank"][href^="http"]');
  if (extLink && !extLink.closest(".phone-frame")) {
    e.preventDefault();
    void openExternalUrl(extLink.href);
  }
});
document.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  if (t.closest("input, textarea, [contenteditable], .sb-row, .proj-child, .phone-frame")) return;
  if (window.getSelection()?.toString()?.trim()) return;
  e.preventDefault();
});

applyChrome();
renderSidebar(); renderCenter(); renderRight(); initI18n(); initDesktopMenu();
void boot().then(async () => {
  await recoverDrafts();
  void loadComments(); void refreshVoice().then(offerSpeech); void loadCaps();
  void handleGithubRedirectOnBoot(); void refreshGithubStatus(); void refreshVaultData(); void refreshConnectors();
  applyChrome(); applyDensity(); renderSidebar(); renderCenter(); renderRight(); initialPanelLoad(); emit("composer");
});
}

{
  const sp = new URLSearchParams(location.search);
  if (sp.has("v")) {
    sp.delete("v");
    const q = sp.toString();
    history.replaceState(null, "", location.pathname + (q ? `?${q}` : "") + location.hash);
  }
}

if (isCompanion()) { initI18n(); mountCompanion(); } else startShell();

