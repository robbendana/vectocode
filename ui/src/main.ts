import "./styles.css";
import { MARK, icon, $ } from "./dom";
import { state, emit, on, persist } from "./state";
import { installDispatcher, acts } from "./actions";
import { boot } from "./data";
import { initSidebar, renderSidebar, closePopover } from "./sidebar";
import { initCenter, renderCenter } from "./center";
import { initComposer } from "./composer";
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
import { loadCaps, openExternalUrl } from "./native";
import { fitAll } from "./outputs";
import { initBrowserPane, notifyBrowserResize } from "./browser-pane";
import { initGithub, refreshGithubStatus, handleGithubRedirectOnBoot } from "./github";
import { initVaultView, refreshVaultData } from "./vault-view";
import { initConnectorsView, refreshConnectors } from "./connectors-view";

function startShell(): void {
const app = document.getElementById("app")!;
const isMobile = () => window.matchMedia("(max-width: 860px)").matches;

app.innerHTML = `
  <header class="winbar">
    <div class="wb-left">
      <span class="wb-mark">${MARK}<span class="nm">VectoCode</span></span>
      <button class="wb-btn" id="btn-sb" data-act="toggle-sb" title="Toggle sidebar" aria-label="Toggle sidebar">${icon("panelL")}</button>
      <button class="wb-btn" data-act="open-palette" title="Search and commands (Ctrl+K)" aria-label="Search and commands">${icon("search")}</button>
    </div>
    <div class="wb-right">
      <button class="wb-btn" id="btn-voice" data-testid="voice-toggle" data-voice-live data-act="voice-toggle" title="Live voice" aria-label="Live voice">${icon("mic")}</button>
      <button class="wb-btn lang-btn" data-testid="language-toggle" data-lang-toggle data-act="toggle-lang" title="Language" aria-label="Switch language"><b data-l="en" class="on">EN</b>/<b data-l="es">ES</b></button>
      <span class="engine-pill" id="engine-pill" role="status"><i></i><span></span></span>
      <button class="wb-btn" id="btn-rp" data-act="toggle-rp" title="Toggle right panel (Ctrl+.)" aria-label="Toggle right panel">${icon("panelR")}</button>
    </div>
  </header>
  <div class="workspace">
    <aside class="sidebar" id="sidebar" aria-label="Navigation"></aside>
    <main class="center" id="center"></main>
    <div class="rp-resizer" id="rp-resizer" role="separator" aria-orientation="vertical" aria-label="Resize right panel" tabindex="0"></div>
    <aside class="right-panel" id="rp" aria-label="Workbench">
      <div class="rp-tabs" id="rp-tabs" role="tablist"></div>
      <div class="rp-pane on" id="rp-body" style="overflow:hidden;display:flex;flex-direction:column;flex:1;min-height:0"></div>
      <div class="term-dock" id="term-dock"><button class="term-head" id="term-toggle" data-act="term-toggle" aria-expanded="false"><span class="l">${icon("term", 13)}Terminal</span><span class="term-chev" aria-hidden="true">${icon("chev", 12)}</span></button><div class="term-body" id="term-body"></div></div>
    </aside>
    <div class="scrim" data-act="close-panels"></div>
  </div>
  <div id="pop-host"></div><div id="overlay-host"></div><div id="voice-bubble" class="voice-bubble" data-testid="voice-bubble" hidden></div><div class="toasts" id="toasts" aria-live="polite"></div>`;

installDispatcher(document.body);
initSidebar(); initCenter(); initComposer(); initPanels(); initOverlays(); initSettingsView(); initExtensions(); initSchedules(); initReview(); initVoice(); initCompanionSettings();
initBrowserPane(); initGithub(); initVaultView(); initConnectorsView();

function applyChrome(): void {
  if (state.view !== "chat" && state.rpExpanded) { state.rpExpanded = false; persist(); }
  document.body.classList.toggle("sb-closed", !state.sbOpen);
  document.body.classList.toggle("rp-closed", !state.rpOpen);
  document.body.classList.toggle("rp-expanded", state.rpExpanded && state.rpOpen && state.view === "chat");
  document.documentElement.style.setProperty("--rpw", `${state.rpWidth}px`);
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
  if (isMobile()) { document.body.classList.toggle("m-rp"); document.body.classList.remove("m-sb"); }
  else { state.rpOpen = !state.rpOpen; if (!state.rpOpen) state.rpExpanded = false; persist(); emit("rp"); requestAnimationFrame(() => { fitAll(); notifyBrowserResize(); }); }
};
acts["toggle-rp-expand"] = () => {
  state.rpOpen = true;
  state.rpExpanded = !state.rpExpanded;
  persist();
  emit("rp");
  requestAnimationFrame(() => { fitAll(); notifyBrowserResize(); });
};
acts["toggle-lang"] = () => setLang(getLang() === "en" ? "es" : "en");
acts["close-panels"] = () => document.body.classList.remove("m-sb", "m-rp");
on("rp", applyChrome);
on("nav", () => { applyChrome(); document.body.classList.remove("m-rp"); });

// resizable right panel, 300px to full viewport - 320px, remembered on this device
const maxRp = () => Math.max(460, window.innerWidth - 320);
const rz = $("#rp-resizer")!;
rz.addEventListener("pointerdown", (e) => {
  e.preventDefault(); rz.setPointerCapture(e.pointerId); rz.classList.add("drag");
  const move = (ev: PointerEvent) => {
    state.rpWidth = Math.round(Math.min(maxRp(), Math.max(300, window.innerWidth - ev.clientX)));
    document.documentElement.style.setProperty("--rpw", `${state.rpWidth}px`);
    fitAll(); notifyBrowserResize();
  };
  const up = () => { rz.classList.remove("drag"); rz.removeEventListener("pointermove", move); rz.removeEventListener("pointerup", up); persist(); fitAll(); notifyBrowserResize(); };
  rz.addEventListener("pointermove", move); rz.addEventListener("pointerup", up);
});
rz.addEventListener("keydown", (e) => {
  if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
  state.rpWidth = Math.min(maxRp(), Math.max(300, state.rpWidth + (e.key === "ArrowLeft" ? 16 : -16)));
  document.documentElement.style.setProperty("--rpw", `${state.rpWidth}px`); persist();
  fitAll(); notifyBrowserResize();
});
document.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "." || e.key === ">")) {
    e.preventDefault(); (acts["toggle-rp-expand"] as any)(document.body, e);
  } else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key === ".") {
    e.preventDefault(); (acts["toggle-rp"] as any)(document.body, e);
  } else if (e.key === "Escape" && state.rpExpanded) {
    const activeEl = document.activeElement as HTMLElement | null;
    const busyEl = !!activeEl && /^(INPUT|TEXTAREA|SELECT)$/.test(activeEl.tagName);
    if (!busyEl && !document.querySelector(".overlay-bg, .pop, .menu.open")) {
      state.rpExpanded = false; persist(); emit("rp");
      requestAnimationFrame(() => { fitAll(); notifyBrowserResize(); });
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
renderSidebar(); renderCenter(); renderRight(); initI18n();
void boot().then(() => {
  void loadComments(); void refreshVoice(); void loadCaps();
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

