import { fileActions } from "./output-files";
import { initProjectChecks } from "./project-checks";
import { esc, icon, $ } from "./dom";
import { state, emit, on, persist, toast, activeProject, projectTriage, needsAttention, selectedWorktree, missingWorktree, type RpTab } from "./state";
import { compactNow, connectorHtml, currentContext, initChatContext, memoryHtml, refreshChatContext } from "./chat-context";
import { get, post, del, q, tryGet, ApiError, wsUrl } from "./api";
import { acts } from "./actions";
import { loadWork, loadThreads, loadArtifacts } from "./data";
import { confirmBox, askText } from "./overlays";
import { focusGuard } from "./guard";
import { sdata, readKey, effectiveByKey } from "./settings-store";
import { runInput, createWorktree } from "./composer";
import type { TriageItem, Lease, HivePost, DiffFile, Checkpoint } from "./types";
import { ox, paneOutputs, initOutputs, loadSessions, fmtBytes } from "./outputs";
import { inlineBlock, rv, loadComments } from "./review";
import { renderMarkdownHtml } from "./markdown";
import { paneBrowser, notifyBrowserResize, openInBrowserTab, openPcScreenInspect, normalizeBrowserUrl, runningPreviewsHtml, refreshPreviewServers } from "./browser-pane";
import { projectGithubStripHtml } from "./github";
import { translated } from "./i18n";
import { renderVoicePlan, visibleVoicePlan } from "./voice";
import { initFleet, renderFleet } from "./fleet";
import { initVerification, renderVerification } from "./verification";
import { shieldLabel } from "./modes";
import { extractClip, initMediaReview, mediaReview, resetMediaReview } from "./media-review";

export const TABS: { id: RpTab; label: string }[] = [
  { id: "work", label: "Work" },
  { id: "files", label: "Files" },
  { id: "changes", label: "Changes" },
  { id: "browser", label: "Browser" },
  { id: "context", label: "Context" },
  { id: "outputs", label: "Review" },
];
const PROVIDER: Record<string, string> = {
  claude: "Claude",
  agy: "Antigravity",
  antigravity: "Antigravity",
  codex: "Codex",
  local: "Local model",
  ollama: "Local model",
  "local-check": "Git check",
};

let leases: Lease[] = [];
let posts: HivePost[] = [];
let diff: { files: DiffFile[]; untrackedCount?: number } | null = null;
let changesRequest = 0;
let checkpointError = "";
let checkpoints: Checkpoint[] = [];
let setupOut: { command: string; exitCode: number; output: string }[] | null = null;
let fileOpen = new Set<string>();
let fileKids = new Map<string, any[] | null>();
let folderGeneration = 0;
let fileFilter = "";
interface FileView { path: string; wt: string; text: string; note?: string; media?: any }
let fileView: FileView | null = null;
let fileMode: "reader" | "source" = "reader";
let fileRequest = 0;
let diffError = "";
let rpLauncherOpen = false;
let rpLaunchQuery = "";
let rpLaunchSel = 0;
const isMdPath = (p: string) => /\.(md|markdown|mdx)$/i.test(p);
const MEDIA_EXT = /\.(mp4|mov|mkv|webm|avi|mp3|wav|m4a|flac|ogg|pdf|png|jpe?g|gif|webp|svg|docx?|pptx?|xlsx?)$/i;

const body = () => document.getElementById("rp-body")!;

const tabIcons: Record<RpTab, string> = {
  work: "hive",
  files: "folder",
  changes: "branch",
  browser: "globe",
  context: "book",
  outputs: "layers",
  voice: "wave",
};

function renderTabs(): void {
  const host = document.getElementById("rp-tabs");
  if (!host) return;
  const needs = projectTriage().filter(needsAttention).length;
  const focusIndex = Array.from(host.querySelectorAll("button")).findIndex((b) => b === document.activeElement);
  const scope = state.projectId ? "This project" : "All projects";
  const tabs = visibleVoicePlan() ? [{ id: "voice" as const, label: "Voice" }, ...TABS] : TABS;
  host.innerHTML = `<div class="rp-tabs-track">${tabs.map((t) =>
    `<button class="rp-tab ${!rpLauncherOpen && state.rpTab === t.id ? "on" : ""}" role="tab" tabindex="${state.rpTab === t.id ? 0 : -1}" aria-selected="${!rpLauncherOpen && state.rpTab === t.id}" title="${esc(translated(t.label))}${t.id === "work" ? " · " + scope : ""}" data-act="rp-tab" data-tab="${t.id}">${icon(tabIcons[t.id], 17)}<span class="rp-label">${t.label}</span>${t.id === "work" && needs ? `<span class="ct">${needs}</span>` : ""}</button>`
  ).join("")}<button class="wb-btn rp-plus ${rpLauncherOpen ? "on" : ""}" data-testid="rp-launcher-btn" data-act="rp-launcher" aria-pressed="${rpLauncherOpen}" title="Quick open tool, file, or webpage" aria-label="Quick open tool, file, or webpage">${icon("plus", 17)}</button></div>` +
    `<span class="rp-tabs-end">
      <button class="wb-btn rp-expand-btn" data-testid="rp-expand" data-act="toggle-rp-expand" aria-pressed="${state.rpExpanded}" title="${state.rpExpanded ? "Show chat (Esc)" : "Open full screen"}" aria-label="${state.rpExpanded ? "Show chat" : "Open full screen"}">${icon(state.rpExpanded ? "back" : "expand", 15)}${state.rpExpanded ? "<span>Show chat</span>" : ""}</button>
      <button class="wb-btn m-only" data-act="close-rp" aria-label="Close panel">${icon("x")}</button>
    </span>`;
  if (focusIndex >= 0) host.querySelectorAll("button")[focusIndex]?.focus({ preventScroll: true });
}

export function renderRight(): void {
  const host = document.getElementById("rp-tabs");
  if (!host) return;
  renderTabs();
  renderPane();
}

function fmtTurnTime(ts?: string): string {
  if (!ts) return "";
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit", hour12: true });
}

function paneTranscript(b: HTMLElement): void {
  const v = state.transcriptViewer!;
  const turns = v.turns ?? [];
  b.innerHTML = `<div class="rp-scroll vt-panel" data-testid="voice-transcript-panel">
    <div class="vt-panel-head">
      <div class="vt-panel-title">Voice transcript</div>
      <div class="vt-panel-acts">
        <button class="x-btn" data-act="copy-transcript" aria-label="Copy transcript" title="Copy transcript">${icon("copy", 14)}</button>
        <button class="x-btn" data-testid="voice-transcript-close" data-act="close-transcript" aria-label="Close transcript" title="Close">${icon("x", 14)}</button>
      </div>
    </div>
    <div class="vt-turns">${turns.length ? turns.map((t) => `<div class="vt-turn ${t.role === "user" ? "user" : "assistant"}">
      <div class="vt-msg">${esc(t.text)}</div>
      ${t.timestamp ? `<div class="vt-ts">${esc(fmtTurnTime(t.timestamp))}</div>` : ""}
    </div>`).join("") : empty("No spoken turns recorded for this session.")}</div>
  </div>`;
}

function isUrlLike(raw: string): boolean {
  const s = raw.trim();
  if (!s || /\s/.test(s)) return false;
  return /^https?:\/\//i.test(s) || /^(localhost|127\.0\.0\.1)(:\d+)?(\/|$)/i.test(s) || /^[a-z0-9-]+(\.[a-z0-9-]+)+(:\d+)?(\/.*)?$/i.test(s);
}

const LAUNCHER_TOOLS: { id: string; ic: string; label: string; sub: string; act: string; arg?: string }[] = [
  { id: "work", ic: "hive", label: "Work", sub: "Approvals, live tasks, and build slots", act: "rp-launch-tab", arg: "work" },
  { id: "files", ic: "folder", label: "Files", sub: "Browse and preview project files", act: "rp-launch-tab", arg: "files" },
  { id: "changes", ic: "branch", label: "Changes", sub: "Inspect diffs and checkpoints", act: "rp-launch-tab", arg: "changes" },
  { id: "browser", ic: "globe", label: "Browser", sub: "Built-in HiDPI browser preview", act: "rp-launch-tab", arg: "browser" },
  { id: "context", ic: "book", label: "Context", sub: "Chat memory, rules, and shield", act: "rp-launch-tab", arg: "context" },
  { id: "outputs", ic: "layers", label: "Review", sub: "Deliverables, previews, and notes", act: "rp-launch-tab", arg: "outputs" },
  { id: "terminal", ic: "term", label: "Terminal", sub: "Open the local command dock", act: "rp-launch-term" },
  { id: "pc", ic: "monitor", label: "Screen snapshot", sub: "Capture your monitor and open app list", act: "rp-launch-pc" },
  { id: "extensions", ic: "grid", label: "Extensions", sub: "Plugins, MCP servers, skills, and agents", act: "rp-launch-ext" },
];

function loadedProjectFiles(wt: string): { path: string; name: string }[] {
  const prefix = `${wt}:`;
  const seen = new Set<string>();
  const out: { path: string; name: string }[] = [];
  for (const [key, list] of fileKids.entries()) {
    if (!key.startsWith(prefix) || !Array.isArray(list)) continue;
    for (const item of list) {
      if (item.kind !== "dir" && item.path && !seen.has(item.path)) {
        seen.add(item.path);
        out.push({ path: item.path, name: item.name || item.path });
      }
    }
  }
  return out;
}

function launcherListHtml(qv: string): string {
  const qLower = qv.trim().toLowerCase();
  const match = (s: string) => !qLower || s.toLowerCase().includes(qLower);
  const urlRow = isUrlLike(qv)
    ? `<div class="rp-launch-sec-label">Open webpage</div><div class="rp-launch-list"><button type="button" class="rp-launch-item" data-act="rp-launch-url" data-url="${esc(qv.trim())}">${icon("globe", 15)}<span class="ell">Open ${esc(qv.trim())}</span><span class="rp-launch-meta ell">Browser</span></button></div>`
    : "";
  const tools = LAUNCHER_TOOLS.filter((t) => match(t.label + " " + t.sub) || match(translated(t.label) + " " + translated(t.sub)));
  const exact = (label: string) => Number([label, translated(label)].some((term) => term.toLowerCase() === qLower));
  if (qLower) tools.sort((a, b) => exact(b.label) - exact(a.label));
  const wt = selectedWorktree()?.name ?? state.worktree;
  const matchingFiles = state.projectId
    ? loadedProjectFiles(wt).filter((f) => match(f.path + " " + f.name)).slice(0, qLower ? 8 : 4)
    : [];
  const recentArts = state.artifacts.filter((a) => match(a.title + " " + a.kind)).slice(0, 5);
  const activeHelpers = projectTriage().filter((t) => (t.bucket === "Active" || needsAttention(t)) && match(t.title + " " + (t.summary ?? ""))).slice(0, 5);

  let html = urlRow;
  if (tools.length) {
    html += `<div class="rp-launch-sec-label">Panels &amp; tools</div><div class="rp-launch-list">${tools.map((t) =>
      `<button type="button" class="rp-launch-item" data-act="${t.act}" ${t.arg ? `data-arg="${esc(t.arg)}"` : ""}>${icon(t.ic, 15)}<span class="ell">${esc(t.label)}</span><span class="rp-launch-meta ell">${esc(t.sub)}</span></button>`
    ).join("")}</div>`;
  }
  if (matchingFiles.length) {
    html += `<div class="rp-launch-sec-label">Project files</div><div class="rp-launch-list">${matchingFiles.map((f) =>
      `<button type="button" class="rp-launch-item" data-act="rp-launch-file" data-wt="${esc(wt)}" data-path="${esc(f.path)}">${icon("file", 14)}<span class="ell">${esc(f.name)}</span><span class="rp-launch-meta mono ell">${esc(f.path)}</span></button>`
    ).join("")}</div>`;
  }
  if (recentArts.length) {
    html += `<div class="rp-launch-sec-label">Deliverables &amp; previews</div><div class="rp-launch-list">${recentArts.map((a) =>
      `<button type="button" class="rp-launch-item" data-act="rp-launch-art" data-id="${esc(a.id)}">${icon("layers", 14)}<span class="ell">${esc(a.title)}</span><span class="rp-launch-meta mono">${esc(a.kind)}</span></button>`
    ).join("")}</div>`;
  }
  if (activeHelpers.length) {
    html += `<div class="rp-launch-sec-label">Active work</div><div class="rp-launch-list">${activeHelpers.map((h) =>
      `<button type="button" class="rp-launch-item" data-act="rp-launch-tab" data-arg="work">${icon("hive", 14)}<span class="ell">${esc(h.title)}</span><span class="badge ${h.bucket === "Needs OK" ? "vecto" : "blue"}" style="margin-left:auto">${esc(h.bucket === "Needs OK" ? "Decision" : "Working")}</span></button>`
    ).join("")}</div>`;
  }
  return html || empty("Nothing matches. Type a website URL like github.com and press Enter.");
}

function syncLauncherHighlight(host: HTMLElement): void {
  const items = Array.from(host.querySelectorAll<HTMLButtonElement>(".rp-launch-item"));
  if (!items.length) { rpLaunchSel = 0; return; }
  rpLaunchSel = Math.max(0, Math.min(rpLaunchSel, items.length - 1));
  items.forEach((el, idx) => el.classList.toggle("sel", idx === rpLaunchSel));
  items[rpLaunchSel]?.scrollIntoView({ block: "nearest" });
}

function paneLauncher(b: HTMLElement): void {
  if (state.projectId && !fileKids.has(`${state.worktree}:`)) {
    void loadDir(state.worktree, "");
  }
  b.innerHTML = `<div class="rp-scroll rp-launcher" data-testid="rp-launcher">
    <div class="rp-launch-search-box">
      ${icon("search", 15, "rp-launch-ico")}
      <input id="rp-launch-q" type="text" placeholder="Jump to a tab, file, tool, or webpage URL…" aria-label="Search tools, files, or enter a webpage URL" value="${esc(rpLaunchQuery)}" autocomplete="off">
    </div>
    <div id="rp-launch-results">${launcherListHtml(rpLaunchQuery)}</div>
  </div>`;
  const inp = $<HTMLInputElement>("#rp-launch-q", b);
  const results = $<HTMLElement>("#rp-launch-results", b);
  if (results) syncLauncherHighlight(results);
  inp?.addEventListener("input", () => {
    rpLaunchQuery = inp.value;
    rpLaunchSel = 0;
    body()?.classList.remove("vc-launcher-enter");
    const host = document.getElementById("rp-launch-results");
    if (host) {
      host.innerHTML = launcherListHtml(rpLaunchQuery);
      syncLauncherHighlight(host);
    }
  });
  inp?.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      rpLauncherOpen = false;
      renderRight();
      document.querySelector<HTMLElement>('[data-act="rp-launcher"]')?.focus();
      return;
    }
    const host = document.getElementById("rp-launch-results");
    const items = host ? Array.from(host.querySelectorAll<HTMLButtonElement>(".rp-launch-item")) : [];
    if (e.key === "ArrowDown" && items.length) {
      e.preventDefault();
      rpLaunchSel = (rpLaunchSel + 1) % items.length;
      if (host) syncLauncherHighlight(host);
      return;
    }
    if (e.key === "ArrowUp" && items.length) {
      e.preventDefault();
      rpLaunchSel = (rpLaunchSel - 1 + items.length) % items.length;
      if (host) syncLauncherHighlight(host);
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      const v = inp.value.trim();
      if (isUrlLike(v) && rpLaunchSel === 0) {
        rpLauncherOpen = false;
        void openInBrowserTab(normalizeBrowserUrl(v));
        return;
      }
      (items[rpLaunchSel] ?? items[0])?.click();
    }
  });
}

let lastPaneKey = "";
let lastViewKey = "";
let lastTabIndex = -1;
const TAB_ORDER: RpTab[] = ["voice", "work", "files", "changes", "browser", "context", "outputs"];

function reducedMotionOn(): boolean {
  return document.documentElement.dataset.vcMotion === "reduced"
    || !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

function applyPaneEntrance(container: HTMLElement, mode: "tab" | "launcher" | "transcript" | "subview", dir: number): void {
  container.classList.remove("vc-rp-enter", "vc-launcher-enter", "vc-sheet-enter");
  if (reducedMotionOn()) return;
  void container.offsetWidth;
  if (mode === "launcher") {
    container.classList.add("vc-launcher-enter");
    return;
  }
  if (mode === "transcript" || mode === "subview") {
    container.classList.add("vc-sheet-enter");
    return;
  }
  container.style.setProperty("--vc-enter-x", dir > 0 ? "8px" : dir < 0 ? "-8px" : "0px");
  container.classList.add("vc-rp-enter");
}

function renderPane(): void {
  const b = body(); if (!b) return;
  const prevPaneKey = lastPaneKey;
  const paneKey = JSON.stringify([
    state.transcriptViewer ? "tv" : rpLauncherOpen ? "launcher" : state.rpTab,
    state.rpTab === "work" ? state.workPage : null,
    state.projectId, state.threadId, state.worktree,
    state.rpTab === "outputs" ? [ox.selId, ox.mode] : null,
    state.rpTab === "files" ? [fileView?.wt, fileView?.path] : null,
  ]);
  const viewKey = state.transcriptViewer
    ? `tv:${state.transcriptViewer.sessionId ?? ""}`
    : rpLauncherOpen
      ? "launcher"
      : `${state.rpTab}:${state.rpTab === "work" ? state.workPage ?? "" : ""}`;
  const prevScroll = b.querySelector<HTMLElement>(".rp-scroll");
  const keep = paneKey === lastPaneKey && prevScroll ? prevScroll.scrollTop : 0;
  const focused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const editing = paneKey === lastPaneKey && b.contains(focused) && (focused instanceof HTMLTextAreaElement || focused instanceof HTMLInputElement)
    && ["inline-text", "pin-text", "prev-url", "hive-in", "compact-focus", "rp-launch-q", "files-filter", "voice-step-text"].includes(focused.id) ? focused : null;
  const focusedItem = paneKey === lastPaneKey && b.contains(focused) ? focused?.closest<HTMLElement>("[data-work-item]") : null;
  const itemId = focusedItem?.dataset.workItem;
  const action = focusedItem ? focused?.dataset.action : undefined;
  const summaryFocus = paneKey === lastPaneKey ? b.querySelector<HTMLInputElement>("#compact-focus")?.value : "";
  const breakdownOpen = paneKey === lastPaneKey && !!b.querySelector(".chat-budget details[open]");
  lastPaneKey = paneKey;
  if (state.transcriptViewer) paneTranscript(b);
  else if (rpLauncherOpen) paneLauncher(b);
  else {
    const panes: Record<RpTab, (el: HTMLElement) => void> = {
      work: paneWork,
      files: paneFiles,
      changes: paneChanges,
      browser: paneBrowser,
      context: paneContext,
      outputs: paneOutputs,
      voice: renderVoicePlan,
    };
    (panes[state.rpTab] ?? paneWork)(b);
    if (state.rpTab === "outputs") {
      const html = runningPreviewsHtml();
      let host = b.querySelector<HTMLElement>('[data-testid="running-previews-host"]');
      if (!host) {
        host = document.createElement("div");
        host.dataset.testid = "running-previews-host";
        const scroll = b.querySelector<HTMLElement>(".rp-scroll");
        if (scroll) scroll.prepend(host);
        else b.prepend(host);
      }
      host.hidden = !html;
      host.innerHTML = html;
      void refreshPreviewServers();
    }
  }
  if (lastViewKey && viewKey !== lastViewKey) {
    if (state.transcriptViewer) {
      applyPaneEntrance(b, "transcript", 1);
    } else if (rpLauncherOpen) {
      applyPaneEntrance(b, "launcher", 0);
    } else if (lastViewKey.startsWith("work:") && viewKey.startsWith("work:")) {
      applyPaneEntrance(b, "subview", 1);
    } else {
      const nextIdx = TAB_ORDER.indexOf(state.rpTab);
      const dir = lastTabIndex >= 0 && nextIdx >= 0 ? Math.sign(nextIdx - lastTabIndex) : 0;
      applyPaneEntrance(b, "tab", dir);
    }
  } else if (lastViewKey === viewKey && state.rpTab === "files" && fileView && paneKey !== prevPaneKey && !reducedMotionOn()) {
    b.querySelector<HTMLElement>(".viewer")?.classList.add("vc-sheet-enter");
  }
  lastViewKey = viewKey;
  if (!state.transcriptViewer && !rpLauncherOpen) {
    lastTabIndex = TAB_ORDER.indexOf(state.rpTab);
  }
  const nextScroll = b.querySelector<HTMLElement>(".rp-scroll");
  const focusInput = b.querySelector<HTMLInputElement>("#compact-focus");
  if (summaryFocus && focusInput) focusInput.value = summaryFocus;
  if (breakdownOpen) b.querySelector(".chat-budget details")?.setAttribute("open", "");
  if (nextScroll) nextScroll.scrollTop = keep;
  if (editing) {
    const replacement = b.querySelector<HTMLInputElement | HTMLTextAreaElement>(`#${editing.id}`);
    if (replacement) {
      replacement.value = editing.value;
      replacement.focus({ preventScroll: true });
      replacement.setSelectionRange(editing.selectionStart, editing.selectionEnd);
    }
  }
  if (itemId) {
    const item = b.querySelector<HTMLElement>(`[data-work-item="${CSS.escape(itemId)}"]`);
    const control = action ? item?.querySelector<HTMLElement>(`[data-action="${CSS.escape(action)}"]`) : null;
    (control ?? item)?.focus({ preventScroll: true });
  }
}

const empty = (t: string) => `<div class="empty-note">${esc(t)}</div>`;

// ---------------- Work ----------------
function card(it: TriageItem): string {
  const needs = needsAttention(it);
  const act = needs
    ? `<div class="wc-act"><button class="btn-sec btn-sm btn-ok" data-act="tri-act" data-id="${esc(it.id)}" data-action="approve" ${it.reviewToken === "unavailable" ? "disabled" : ""}>Approve</button><button class="btn-sec btn-sm" data-act="tri-act" data-id="${esc(it.id)}" data-action="request_changes">Request changes</button><button class="btn-ghost btn-sm btn-danger" data-act="tri-act" data-id="${esc(it.id)}" data-action="reject">Reject</button></div>` : "";
  const wtLabel = it.worktree && it.worktree !== "main" ? `Worktree: ${it.worktree}` : it.worktree;
  const decision = it.status === "approved" ? "Approved" : it.status === "rejected" ? "Rejected" : it.status === "changes_requested" ? "Changes requested" : "";
  return `<div class="work-card ${needs ? "needs" : ""}" data-work-item="${esc(it.id)}" data-review-token="${esc(it.reviewToken ?? "")}" tabindex="-1" aria-label="${esc(it.title)}"><div class="wc-head"><div class="wc-t">${esc(it.title)}</div>${needs ? `<button type="button" class="x-btn wc-dismiss" data-act="tri-act" data-id="${esc(it.id)}" data-action="dismiss" aria-label="Dismiss decision" title="Dismiss">${icon("x", 12)}</button>` : ""}</div>${it.summary ? `<div class="wc-s">${esc(it.summary)}</div>` : ""}
    ${needs && it.reviewToken ? `<div class="wc-s">${it.reviewToken === "unavailable" ? "Cannot verify this worktree. Inspect the files before approving." : "Revision " + esc(it.reviewToken.slice(0, 8))}</div>` : ""}
    <div class="wc-badges">${decision ? `<span class="badge">${decision}</span>` : ""}${it.provider ? `<span class="badge blue">${esc(PROVIDER[it.provider] ?? it.provider)}</span>` : ""}${wtLabel ? `<span class="badge">${icon("branch", 11)}${esc(wtLabel)}</span>` : ""}</div>${act}</div>`;
}

export function showPanel(tab: RpTab, workPage: typeof state.workPage = null): void {
  rpLauncherOpen = false;
  state.workPage = workPage === "modes" ? null : workPage;
  state.transcriptViewer = null;
  state.view = "chat";
  state.rpTab = tab;
  state.rpOpen = true;
  ox.big = false;
  persist();
  document.body.classList.remove("m-sb");
  emit("nav", "rp");
  if (window.matchMedia("(max-width: 860px)").matches) document.body.classList.add("m-rp");
  queueMicrotask(() => document.querySelector<HTMLElement>(".rp-tab.on")?.focus());
}

export function openWorkItem(id: string): void {
  showPanel("work");
  requestAnimationFrame(() => {
    const item = $<HTMLElement>(`[data-work-item="${CSS.escape(id)}"]`);
    item?.scrollIntoView({ block: "nearest" });
    item?.focus({ preventScroll: true });
  });
}

function paneWork(b: HTMLElement): void {
  if (state.workPage === "fleet") return renderFleet(b);
  if (state.workPage === "checks" || state.workPage === "plan") return renderVerification(b);
  const all = projectTriage();
  const decisions = all.filter((t) => t.bucket === "Needs OK" && needsAttention(t));
  const working = all.filter((t) => t.bucket === "Active");
  const ready = all.filter((t) => t.bucket === "Ready to Ship" && needsAttention(t));
  const past = all.filter((t) => t.status === "approved" || t.status === "rejected");
  const fleetRuns = state.runs.filter((r) => r.threadId === state.threadId && r.id.startsWith("run_fleet_"));
  const sys = state.sys;
  const cap = sys?.ramHeavyBuildCap ?? 0;
  const used = sys?.activeHeavyBuilds ?? 0;
  const scopeLabel = state.projectId ? "This project" : "All projects";
  const hasActiveWork = decisions.length > 0 || working.length > 0 || ready.length > 0;

  const bucketHtml = (title: string, items: TriageItem[], emphasize = false, actionHtml = "") =>
    items.length
      ? `<div class="wk-bucket"><div class="rp-sec-label ${emphasize ? "needs" : ""}"><span>${esc(title)}</span><span class="wk-sec-r">${actionHtml}<span class="n">${items.length}</span></span></div>${items.map(card).join("")}</div>`
      : "";

  b.innerHTML = `<div class="rp-scroll">
    <div class="wk-status-bar">
      <div class="wk-status-metrics">
        <span class="wk-metric ${decisions.length ? "needs" : ""}"><span>Decisions</span><b>${decisions.length}</b></span>
        <span aria-hidden="true">·</span>
        <span class="wk-metric"><span>Working</span><b>${working.length}</b></span>
        <span aria-hidden="true">·</span>
        <span class="wk-metric"><span>Ready</span><b>${ready.length}</b></span>
      </div>
      <span class="wk-scope">${esc(scopeLabel)}</span>
    </div>
    ${hasActiveWork
      ? `${bucketHtml("Decisions", decisions, true, decisions.length > 1 ? `<button type="button" class="btn-ghost btn-sm wc-clear-all" data-act="tri-dismiss-all">Clear all</button>` : "")}${bucketHtml("Working now", working)}${bucketHtml("Ready for review", ready)}`
      : `<div class="wk-idle" data-testid="work-idle">
          <div class="wk-idle-ico">${icon("hive", 17)}</div>
          <div class="wk-idle-copy">
            <strong>All quiet</strong>
            <p>Running tasks, VectoFleet teams, and approvals appear here automatically. Mode setup happens in chat.</p>
          </div>
        </div>`}
    ${fleetRuns.length ? `<div class="wk-sec"><div class="rp-sec-label"><span>VectoFleet runs</span><span class="n">${fleetRuns.length}</span></div><div class="wk-runs">${fleetRuns.map((r) =>
      `<button class="wk-run-row" data-act="fleet-run" data-id="${esc(r.id)}">${icon("team", 15)}<span class="ell">VectoFleet · ${esc(r.status)}</span><span class="wk-run-meta mono">${esc(r.id.slice(-6))}</span></button>`
    ).join("")}</div></div>` : ""}
    ${past.length ? `<details class="wk-sec"><summary class="wk-sum"><span class="wk-sum-l">${icon("chevr", 12, "wk-chev")}<span>Past decisions</span></span><span class="n mono">${past.length}</span></summary><div class="wk-body">${past.map(card).join("")}</div></details>` : ""}
    <div class="wk-sec">
      <div class="wk-cap-head">
        <span>Build capacity</span>
        <span class="wk-cap-val mono">${sys ? `${used} / ${cap} slots` : "Engine offline"}</span>
      </div>
      <div class="wk-body">
        ${cap > 0 ? `<div class="slot-row">${Array.from({ length: cap }, (_, i) => `<span class="slot ${i < used ? "used" : ""}"></span>`).join("")}</div>` : ""}
        <div class="wc-s">${sys ? `${sys.availableRamGb?.toFixed?.(1) ?? "?"} GB of ${sys.totalRamGb ?? "?"} GB memory free. Heavy builds pace automatically.` : "Machine memory details appear when the engine is running."}</div>
      </div>
    </div>
    <details class="wk-sec" ${leases.length ? "open" : ""}>
      <summary class="wk-sum"><span class="wk-sum-l">${icon("chevr", 12, "wk-chev")}<span>Active folders</span></span><span class="n mono">${leases.length}</span></summary>
      <div class="wk-body">${leases.map((l) => `<div class="ctx-kv"><span class="k ell">${esc(l.owner)} · <span class="mono">${esc(l.pathPrefix)}</span></span>${l.runId ? '<span class="wc-s" title="This folder is released when the team finishes">Team run</span>' : `<button class="x-btn" style="width:24px;height:24px" data-act="release-lease" data-id="${esc(l.id)}" aria-label="Release folder for ${esc(l.owner)}" title="Release folder">${icon("x", 12)}</button>`}</div>`).join("") || empty("Each helper reserves its own folder so edits never collide.")}</div>
    </details>
    <details class="wk-sec" ${posts.length ? "open" : ""}>
      <summary class="wk-sum"><span class="wk-sum-l">${icon("chevr", 12, "wk-chev")}<span>Helper notes</span></span><span class="n mono">${posts.length}</span></summary>
      <div class="wk-body">${posts.slice(-4).map((p) => `<div class="wk-note-row"><span class="wk-note-author">${esc(p.author)}</span><span class="wc-s">${esc(p.body)}</span></div>`).join("") || empty("Short helper updates appear here.")}
        <div class="btn-row"><input class="field" id="hive-in" placeholder="Send a note to active helpers…" aria-label="Send a note to active helpers" style="flex:1"><button class="btn-sec btn-sm" data-act="hive-post">Post</button></div></div>
    </details>
  </div>`;
}

async function loadExtras(): Promise<void> {
  const pid = state.projectId;
  const [l, p] = await Promise.all([
    tryGet<{ leases: Lease[] }>(`/api/hive/leases${q({ project_id: pid })}`, { leases: [] }),
    tryGet<{ posts: HivePost[] }>(`/api/hive/posts${q({ project_id: pid })}`, { posts: [] }),
  ]);
  if (state.projectId !== pid) return;
  leases = l.leases; posts = p.posts;
  if (state.rpTab === "work") renderPane();
}

// ---------------- Files ----------------
async function loadDir(wt: string, path: string): Promise<void> {
  const pid = state.projectId;
  if (!pid) return;
  const generation = folderGeneration;
  const key = `${wt}:${path}`;
  try {
    const r = await get<{ entries: any[] }>(`/api/projects/${pid}/files${q({ worktree: wt, path })}`);
    if (state.projectId !== pid || generation !== folderGeneration) return;
    fileKids.set(key, r.entries);
  } catch {
    if (state.projectId !== pid || generation !== folderGeneration) return;
    fileKids.set(key, null);
  }
  if (state.rpTab === "files" || rpLauncherOpen) renderPane();
}

function fileItemHtml(wt: string, entry: { path: string; name: string }, subtitle = ""): string {
  const on = fileView?.path === entry.path && fileView?.wt === wt;
  return `<div class="tree-item ${on ? "on" : ""}">
    <button type="button" class="tree-row ${on ? "on" : ""}" data-act="tree-file" data-wt="${esc(wt)}" data-path="${esc(entry.path)}" title="${esc(entry.path)}">${icon("file", 14)}<span class="ell">${esc(entry.name)}</span>${subtitle ? `<span class="badge dim" style="margin-left:auto">${esc(subtitle)}</span>` : ""}</button>
    <button type="button" class="tree-attach" data-act="attach-file-ref" data-wt="${esc(wt)}" data-path="${esc(entry.path)}" title="Attach @${esc(entry.path)} to chat" aria-label="Attach ${esc(entry.name)} to chat">${icon("plus", 12)}<span>@file</span></button>
  </div>`;
}

function treeLevel(wt: string, path: string): string {
  const kids = fileKids.get(`${wt}:${path}`);
  if (kids === null) return `<button class="btn-ghost btn-sm" data-act="retry-folder" data-wt="${esc(wt)}" data-path="${esc(path)}">Could not load this folder. Retry</button>`;
  if (!kids) return `<div class="empty-note" style="padding-left:12px">Loading…</div>`;
  return kids.map((e) => {
    const k = `${wt}:${e.path}`;
    if (e.kind === "dir") {
      const open = fileOpen.has(k);
      return `<button type="button" class="tree-row ${open ? "open" : ""}" data-act="tree-dir" data-wt="${esc(wt)}" data-path="${esc(e.path)}">${icon("chevr", 10, "tchev")}${icon("folder", 14)}<span class="ell">${esc(e.name)}</span></button>${open ? `<div class="tree-kids">${treeLevel(wt, e.path)}</div>` : ""}`;
    }
    return fileItemHtml(wt, e);
  }).join("") || `<div class="empty-note" style="padding-left:12px">Empty folder.</div>`;
}

function filteredFilesHtml(query: string): string {
  const qLower = query.trim().toLowerCase();
  const wt = selectedWorktree()?.name ?? state.worktree;
  const matches = loadedProjectFiles(wt).filter((f) => f.path.toLowerCase().includes(qLower) || f.name.toLowerCase().includes(qLower));
  if (!matches.length) return empty("No matching files in opened folders. Expand a folder to index more files.");
  return matches.slice(0, 60).map((f) => {
    const dir = f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/")) : "";
    return fileItemHtml(wt, f, dir);
  }).join("");
}

function paneFiles(b: HTMLElement): void {
  if (!state.projectId) {
    b.innerHTML = `<div class="rp-scroll">${empty("Pick a project folder to browse its files.")}<div class="btn-row"><button class="btn-sec btn-sm" data-act="add-project">${icon("folder", 14)} Open project folder</button></div></div>`;
    return;
  }
  const wts = state.worktrees.length ? state.worktrees : [{ id: "m", name: "main", branch: "main", isMain: true }];
  const activeWt = selectedWorktree();
  const activeWtLabel = activeWt?.branch || activeWt?.name || state.worktree || "main";
  const filtering = fileFilter.trim().length > 0;
  b.innerHTML = `<div class="rp-scroll files-pane">
    <div class="files-bar">
      <div class="files-search">
        ${icon("search", 14, "files-search-ico")}
        <input id="files-filter" type="text" placeholder="Filter files…" aria-label="Filter files" value="${esc(fileFilter)}" autocomplete="off">
        ${filtering ? `<button type="button" class="files-clear" data-act="clear-files-filter" aria-label="Clear file filter" title="Clear filter">${icon("x", 12)}</button>` : ""}
      </div>
      <span class="files-wt-pill" title="Active worktree: ${esc(activeWtLabel)}">${icon("branch", 13)}<span class="ell">${esc(activeWtLabel)}</span></span>
    </div>
    <div class="tree" role="tree">${filtering
      ? filteredFilesHtml(fileFilter)
      : wts.map((w) => {
          const k = `${w.name}:`;
          const open = fileOpen.has(k);
          return `<button type="button" class="tree-row ${open ? "open" : ""}" data-act="tree-dir" data-wt="${esc(w.name)}" data-path="">${icon("chevr", 10, "tchev")}${icon("branch", 13)}<span class="ell">${esc(w.branch || w.name)}</span><span class="badge dim" style="margin-left:auto">${(w as any).isMain ? "Main" : "Worktree"}</span></button>${open ? `<div class="tree-kids">${treeLevel(w.name, "")}</div>` : ""}`;
        }).join("")}</div>
    ${fileView ? '<div class="result-tools"></div>' + viewerHtml() : empty("Select a file above to preview it here. Highlight text to leave a comment.")}
  </div>`;
  const filterInput = $<HTMLInputElement>("#files-filter", b);
  filterInput?.addEventListener("input", () => {
    fileFilter = filterInput.value;
    renderPane();
  });
  if (fileView && !state.demo && (!fileView.note || fileView.note === "(binary file)")) {
    fileActions(b.querySelector(".result-tools")!, state.projectId, fileView.wt, fileView.path);
  }
}

let extractOut: { path: string; data?: any; error?: string; busy?: boolean } | null = null;
function extractHtml(path: string): string {
  const x = extractOut; if (!x || x.path !== path) return "";
  if (x.busy) return `<div class="wc-s">Reading the file on your computer…</div>`;
  if (x.error) return `<div class="wc-s" style="color:var(--red)">${esc(x.error)}</div>`;
  const d = x.data; if (!d) return "";
  return `<div class="extract" data-testid="media-extract-result"><div class="ctx-kv"><span class="k">Read with</span><span class="v">${esc(d.extractor === "ffmpeg" ? "ffmpeg" : "built-in reader")}</span></div>${d.durationSeconds != null ? `<div class="ctx-kv"><span class="k">Length</span><span class="v">${Math.round(d.durationSeconds)} s</span></div>` : ""}
    <div class="pill-row">${(d.keyframes ?? []).map((k: any) => `<span class="badge" title="${esc(k.path ?? "")}">${esc(k.label ?? k.timestampSec + "s")}</span>`).join("") || ""}</div>
    ${d.transcriptExcerpt ? `<div class="icmt-q">${esc(d.transcriptExcerpt)}</div>` : ""}<div class="wc-s">${esc(d.providerRoutingNote ?? "")}</div></div>`;
}
function mediaCard(m: any): string {
  const recording = m.kind === "video" || m.kind === "audio";
  const url = recording && !state.demo
    ? "/api/media/stream" + q({ project_id: state.projectId, worktree: fileView!.wt, path: fileView!.path })
    : m.streamUrl as string;
  const isPdf = m.kind === "pdf" || m.mime === "application/pdf" || /\.pdf$/i.test(m.name || m.path || "");
  const player = isPdf
    ? `<iframe class="doc-pdf-frame" src="${esc(url)}" title="${esc(m.name)}"></iframe>`
    : m.kind === "video"
      ? `<video controls preload="metadata" src="${esc(url)}" style="width:100%;max-height:200px;background:#000"></video>`
      : m.kind === "audio"
        ? `<audio controls preload="metadata" src="${esc(url)}" style="width:100%"></audio>`
        : m.kind === "image"
          ? `<img src="${esc(url)}" alt="${esc(m.name)}" style="max-width:100%;display:block">`
          : "";
  return `<div class="rp-sec media-card" data-testid="media-card">
    <div class="ctx-h"><span class="ell" title="${esc(m.path)}">${esc(m.name)}</span><span class="badge dim">${esc(fileView?.wt)}</span></div>
    ${player}
    <div class="ctx-kv"><span class="k">Type</span><span class="v">${esc(m.kind)} · ${esc(m.mime)}</span></div>
    <div class="ctx-kv"><span class="k">Size</span><span class="v">${fmtBytes(m.sizeBytes)}</span></div>
    <div class="wc-s">${esc(m.providerRoutingNote ?? "")}</div>
    ${recording ? mediaReview(fileView!.path, fileView!.wt, m.kind === "video") : `<div class="btn-row">
      ${isPdf ? `<button class="btn-sec btn-sm" data-act="toggle-rp-expand">${icon(state.rpExpanded ? "collapse" : "expand", 13)} ${state.rpExpanded ? "Show chat" : "Full screen"}</button>` : `<button class="btn-sec btn-sm" data-testid="media-extract" data-act="media-extract" data-path="${esc(m.path)}">Extract keyframes</button>`}
      <button class="btn-sec btn-sm" data-act="attach-media" data-path="${esc(m.path)}">Attach to chat</button>
    </div>
    ${extractHtml(m.path)}`}
  </div>`;
}
function viewerHtml(): string {
  const v = fileView!;
  if (v.media) return mediaCard(v.media);
  const canComment = v.wt === (selectedWorktree()?.name ?? state.worktree) && !v.note;
  const md = !v.note && isMdPath(v.path);
  const lines = (v.note ?? v.text).split("\n");
  const sel = canComment ? `data-sel="file" data-path="${esc(v.path)}"` : "";
  const modeSeg = md
    ? `<div class="seg" role="group" aria-label="File view"><button class="${fileMode === "reader" ? "on" : ""}" data-act="file-mode" data-m="reader">Reader</button><button class="${fileMode === "source" ? "on" : ""}" data-act="file-mode" data-m="source">Source</button></div>`
    : "";
  const bodyHtml = md && fileMode === "reader"
    ? `<div class="md-reader viewer-md" ${sel}>${renderMarkdownHtml(v.text) || '<div class="empty-note">Empty document.</div>'}</div>`
    : `<pre class="code" ${sel}>${lines.map((l, i) => `<span class="fl" data-ln="${i + 1}" data-act="line-click" data-kind="file_selection" data-path="${esc(v.path)}">${esc(l) || " "}</span>`).join("")}</pre>`;
  return `<div class="viewer">
    <div class="viewer-h">
      <span class="viewer-path ell" title="${esc(v.path)}">${esc(v.path)}</span>
      <span class="viewer-acts">
        ${modeSeg}
        ${canComment ? `<button class="viewer-act-btn" data-act="attach-file-ref" data-wt="${esc(v.wt)}" data-path="${esc(v.path)}" title="Attach @${esc(v.path)} to chat">${icon("plus", 12)}<span>@file</span></button>` : ""}
        ${md ? `<button class="viewer-act-btn" data-act="toggle-rp-expand">${state.rpExpanded ? "Show chat" : "Full screen"}</button>` : ""}
        ${canComment ? `<button class="viewer-act-btn" data-act="cmt-open" data-kind="file_selection" data-path="${esc(v.path)}">${icon("comment", 13)}<span>Comment</span></button>` : ""}
      </span>
    </div>
    ${bodyHtml}
    <div class="icmts">${canComment ? inlineBlock("file_selection", v.path) : v.note ? "" : empty("Select this worktree to leave a comment.")}</div>
  </div>`;
}

// ---------------- Changes ----------------
export async function loadDiff(): Promise<void> {
  const pid = state.projectId;
  const wt = state.worktree;
  const request = ++changesRequest;
  const current = () => state.projectId === pid && state.worktree === wt && request === changesRequest;
  checkpointError = "";
  if (!pid) {
    diff = null; diffError = ""; checkpoints = []; setupOut = null;
    if (state.rpTab === "changes") renderPane();
    return;
  }
  diffError = "";
  try {
    const d = await get(`/api/projects/${pid}/diff${q({ worktree: wt })}`);
    if (!current()) return;
    diff = d;
  } catch (e) {
    if (!current()) return;
    diff = null;
    diffError = e instanceof ApiError && e.status === 0 ? "Changes appear when the engine is running." : (e as Error).message;
  }
  try {
    const ck = (await get<{ checkpoints: Checkpoint[] }>(`/api/projects/${pid}/checkpoints${q({ worktree: wt })}`)).checkpoints;
    if (!current()) return;
    checkpoints = ck;
  } catch {
    if (!current()) return;
    checkpoints = [];
    checkpointError = "Checkpoints are unavailable. Refresh Changes after checking the selected folder.";
  }
  if (state.rpTab === "changes") renderPane();
}

function sectionLabel(header: string): string {
  const range = /\+(\d+)(?:,(\d+))?/.exec(header);
  if (!range) return translated("Changed section");
  const start = Number(range[1]), count = Number(range[2] ?? 1);
  if (!count) return translated("Removed lines");
  return count === 1 ? `${translated("Line")} ${start}` : `${translated("Lines")} ${start}–${start + count - 1}`;
}

function sectionRows(f: DiffFile, h: DiffFile["hunks"][number]): string {
  const lines = h.patch.split("\n");
  const body = lines.slice(lines.findIndex((line) => line.startsWith("@@ ")) + 1);
  if (body.at(-1) === "") body.pop();
  const range = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(h.header);
  let oldLine = Number(range?.[1]), newLine = Number(range?.[2]);
  const path = esc(f.path), id = esc(h.id);
  const rows = body.map((line, index) => {
    const kind = line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "ctx";
    const number = kind === "del" ? oldLine : newLine;
    if (kind !== "add" && !line.startsWith("\\")) oldLine++;
    if (kind !== "del" && !line.startsWith("\\")) newLine++;
    const gutter = Number.isFinite(number) && !line.startsWith("\\") ? String(number) : "";
    // Original patch text and one-based section offsets are used for comment anchors.
    return `<span class="dl ${kind}" data-act="line-click" data-kind="diff_hunk" data-path="${path}" data-hunk="${id}" data-line="${index + 1}" data-gutter="${gutter}">${esc(line) || " "}</span>`;
  }).join("");
  return `<div class="hunk" data-staged="${h.staged}">
    <div class="ch-row ch-section">
      <span class="ell ${state.underHood ? "mono" : ""}" title="${esc(h.header)}">${esc(state.underHood ? h.header : sectionLabel(h.header))}</span>
      <span class="sp"></span>
      <button data-act="cmt-open" data-kind="diff_hunk" data-path="${path}" data-hunk="${id}" aria-label="Comment on this changed section">${icon("comment")}<span>Comment</span></button>
      ${h.staged
        ? `<button data-act="hunk" data-op="unstage" data-path="${path}" data-id="${id}" title="Unstage this section and keep the edits">Unstage</button>`
        : `<button data-act="hunk" data-op="stage" data-path="${path}" data-id="${id}" title="Stage this section for the next commit">Stage</button>
          <details class="ch-menu">
            <summary class="ch-icon" aria-label="Section actions" title="Section actions">${icon("more")}</summary>
            <div class="ch-list"><button class="ch-discard" data-act="hunk" data-op="revert" data-path="${path}" data-id="${id}">${icon("trash")}<span>Discard section…</span></button></div>
          </details>`}
    </div>
    <div class="df-code" data-sel="diff" data-path="${path}" data-hunk="${id}">${rows}</div>
    <div class="icmts">${inlineBlock("diff_hunk", f.path, h.id)}</div>
  </div>`;
}

function changedFile(f: DiffFile): string {
  const folder = f.path.slice(0, f.path.lastIndexOf("/") + 1);
  const name = f.path.slice(folder.length);
  return `<details class="diff-file df-file" open data-file="${esc(f.path)}">
    <summary class="ch-row ch-file" title="${esc(f.path)}">
      ${icon("chev", 13, "diff-chev")}
      ${folder ? `<span class="d3 ell">${esc(folder)}</span>` : ""}
      <b class="ell">${esc(name)}</b><span class="sp"></span>
      <span class="rf-stat"><span class="rf-plus">+${f.added}</span><span class="rf-minus">−${f.removed}</span></span>
    </summary>
    ${f.status === "protected" ? empty("Private file. Review this change locally.") : f.status === "binary" ? empty("Binary file. Open it in its own app to review changes.") : ""}
    ${f.status === "protected" || f.status === "binary" ? "" : f.hunks.map(h => sectionRows(f, h)).join("")}
  </details>`;
}

function changesToolbar(count: number): string {
  const current = selectedWorktree();
  const branch = current?.branch || current?.name || state.worktree;
  const valid = !!state.projectId && !missingWorktree();
  const details = (command: string) => state.underHood ? `<small class="mono">${esc(command)}</small>` : "";
  const folderList = state.worktrees.map(w => `<button data-act="pick-worktree" data-name="${esc(w.name)}" aria-pressed="${current === w}">
    ${icon(current === w ? "check" : "branch")}<span class="ell">${esc(w.branch || w.name)}</span><small>${w.isMain || w.name === "main" ? "Main" : "Worktree"}</small></button>`);
  return `<header class="ch-row ch-branch">
    ${!state.projectId ? `<span class="d3">No project</span>` : folderList.length ? `<details class="ch-menu ch-folders">
      <summary aria-label="Choose worktree" title="${esc(branch)}">${icon("branch")}<span class="ell">${esc(branch)}</span>${icon("chev")}</summary>
      <div class="ch-list">${folderList.join("")}</div></details>` : `<span class="ch-row ell">${icon("branch")}${esc(branch)}</span>`}
    <span class="sp"></span>
    <button class="ch-icon" data-act="git" data-id="see" aria-label="Refresh changes" title="Refresh changes" ${state.projectId ? "" : "disabled"}>${icon("refresh")}</button>
    <details class="ch-menu ch-more">
      <summary class="ch-icon" title="More actions" aria-label="More actions" data-testid="changes-more">${icon("more")}</summary>
      <div class="ch-list">
        <button data-act="copy-changes-summary" ${count ? "" : "disabled"}>${icon("copy")}<span>Copy summary</span></button>
        <button data-act="hood" data-v="${state.underHood ? 0 : 1}" aria-pressed="${state.underHood}">${icon("code")}<span>Show Git details</span>${state.underHood ? icon("check") : ""}</button>
        <hr>
        <button data-act="git" data-id="try">${icon("folderPlus")}<span>New worktree…</span>${details("git worktree add")}</button>
        <button data-act="git" data-id="setup" ${valid ? "" : "disabled"}>${icon("term")}<span>Run setup script…</span>${details("hooks.Setup")}</button>
        <hr>
        <button data-act="git" data-id="live" ${valid && current?.branch && current.branch !== "detached" ? "" : 'disabled title="Select a branch before pushing."'}>${icon("push")}<span>Push branch…</span>${details("git push")}</button>
        ${projectGithubStripHtml()}
      </div>
    </details>
  </header>`;
}

function paneChanges(b: HTMLElement): void {
  const files = diff?.files ?? [];
  const key = JSON.stringify([state.projectId, state.worktree]);
  const prev = b.querySelector<HTMLElement>(".chdiff");
  const preserve = prev?.dataset.folder === key;
  // Git and GitHub arrive independently. Keep an open disclosure and its active
  // command through refreshes of the same checkout, never across destinations.
  const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const menu = preserve ? prev.querySelector<HTMLDetailsElement>(".ch-menu[open]") : null;
  const inside = preserve && prev.contains(active) ? active?.closest(".ch-menu") : null;
  const slot = (el: Element) => el.classList.contains("ch-more") ? ".ch-more" : ".ch-folders";
  const folded = new Set(preserve ? Array.from(prev.querySelectorAll<HTMLElement>(".diff-file:not([open])"), el => el.dataset.file) : []);
  const prevCkpt = preserve ? prev.querySelector<HTMLDetailsElement>("details.ch-note") : null;
  const ckptOpen = prevCkpt ? prevCkpt.open : checkpoints.length > 0;
  const valid = !!state.projectId && !missingWorktree();
  const count = files.length;
  const totalAdded = files.reduce((sum, f) => sum + (f.added || 0), 0);
  const totalRemoved = files.reduce((sum, f) => sum + (f.removed || 0), 0);
  const label = count === 1 ? translated("1 changed file") : `${count} ${translated("changed files")}`;

  b.innerHTML = `<div class="rp-scroll chdiff" data-folder="${esc(key)}">
    ${changesToolbar(count)}
    ${state.projectId ? `<div class="ch-row ch-count">
      <div class="ch-count-meta">
        <b>${diffError ? translated("Changes unavailable") : diff ? label : translated("Checking…")}</b>
        ${count > 0 ? `<span class="ch-totals mono"><span class="rf-plus">+${totalAdded}</span><span class="rf-minus">−${totalRemoved}</span></span>` : ""}
      </div>
      <span class="sp"></span>
      <button class="ch-btn ch-btn-primary" data-act="git" data-id="save" ${valid ? "" : "disabled"}>${icon("bookmark")}<span>Save checkpoint</span></button>
    </div>` : ""}
    ${diff?.untrackedCount ? `<div class="empty-note">${diff.untrackedCount} new ${diff.untrackedCount === 1 ? "file is" : "files are"} outside tracked changes.</div>` : ""}
    ${setupOut ? `<div class="viewer"><div class="viewer-h"><span>Setup script</span></div><pre>${esc(setupOut.map(r => `$ ${r.command}\n${r.output}\n[exit ${r.exitCode}]`).join("\n") || "No setup commands ran.")}</pre></div>` : ""}
    ${count ? files.map(changedFile).join("") : empty(diffError || (!state.projectId ? "Pick a project folder to inspect changes." : diff ? "Working tree is clean." : ""))}
    ${state.projectId ? `<details class="ch-note" ${ckptOpen ? "open" : ""}>
      <summary class="ch-note-sum">
        <span class="ch-note-sum-l">${icon("chevr", 12, "ch-note-chev")}<span>Checkpoints</span></span>
        <span class="ch-note-count mono">${checkpoints.length}</span>
      </summary>
      ${checkpoints.length ? `<div class="ch-ckp-list">${checkpoints.map((c) => `<div class="ch-ckp-row" data-ckpt-id="${esc(c.id)}">
        <span class="ch-ckp-info">
          ${icon("clock", 13)}
          <span class="ch-ckp-msg ell" title="${esc(c.message || c.id)}">${esc(c.message || c.id)}</span>
          ${state.underHood && c.sha ? `<span class="ch-ckp-sha mono">${esc(c.sha.slice(0, 7))}</span>` : ""}
        </span>
        <button class="ch-ckp-restore" data-act="git" data-id="undo" data-ckpt="${esc(c.id)}" ${valid ? "" : "disabled"}>Restore</button>
      </div>`).join("")}</div>` : empty(checkpointError || "No checkpoints saved in this worktree.")}
    </details>` : ""}
  </div>`;

  b.querySelectorAll<HTMLDetailsElement>(".diff-file").forEach(file => { file.open = !folded.has(file.dataset.file); });
  if (menu) b.querySelector(slot(menu))?.setAttribute("open", "");
  if (inside && active) {
    const replacement = b.querySelector<HTMLDetailsElement>(slot(inside));
    const choice = replacement?.open ? Array.from(replacement.querySelectorAll<HTMLButtonElement>("button:enabled"))
      .find(el => el.dataset.act === active.dataset.act && el.dataset.id === active.dataset.id && el.dataset.name === active.dataset.name) : null;
    (choice ?? replacement?.querySelector("summary"))?.focus({ preventScroll: true });
  }
}

function initChangeMenus(): void {
  const close = (menu: HTMLDetailsElement, focus: boolean) => {
    menu.open = false;
    if (focus) menu.querySelector("summary")?.focus({ preventScroll: true });
  };
  const menus = () => body().querySelectorAll<HTMLDetailsElement>(".ch-menu[open]");
  // Capture before the dispatcher so dialogs can restore focus to the visible trigger.
  document.addEventListener("click", event => {
    const target = event.target as Element;
    menus().forEach(menu => {
      if (!menu.contains(target)) close(menu, false);
      else if (target.closest("button[data-act]")) close(menu, true);
    });
  }, true);
  document.addEventListener("focusin", event => menus().forEach(menu => {
    if (!menu.contains(event.target as Node)) close(menu, false);
  }));
  document.addEventListener("keydown", event => {
    const menu = (event.target as Element).closest<HTMLDetailsElement>(".ch-menu");
    if (!menu) return;
    if (event.key === "Escape" && menu.open) {
      event.preventDefault();
      close(menu, true);
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    menu.open = true;
    const choices = Array.from(menu.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
    const index = choices.indexOf(document.activeElement as HTMLButtonElement);
    const next = event.key === "Home" ? 0 : event.key === "End" ? choices.length - 1 :
      event.key === "ArrowDown" ? index + 1 : index > 0 ? index - 1 : choices.length - 1;
    choices[next % choices.length]?.focus();
  });
}

// ---------------- Context ----------------
function paneContext(b: HTMLElement): void {
  const ctx = currentContext();
  const perms = (k: string) => (effectiveByKey(`permissions.${k}`) ?? []) as string[];
  const deny = perms("deny"), ask = perms("ask"), allow = perms("allow");
  const envRows = (ctx?.envVars ?? []).map((v) => {
    const layers = (["global", "project", "local"] as const).filter((s) => {
      const e = readKey(sdata.layers[s], "env") as Record<string, unknown> | undefined;
      return e && v.key in e;
    });
    return `<div class="ctx-kv"><span class="k mono ell">${esc(v.key)}</span><span class="v">${(layers.length ? layers : [v.layer]).map((l) => `<span class="prec ${l === v.layer ? esc(l) : "dim"}" title="${l === v.layer ? "Active setting" : "Overridden"}">${esc(l)}</span>`).join("")}</span></div>`;
  }).join("");
  const wtDisplay = ctx?.activeWorktree && ctx.activeWorktree !== "main" ? `Worktree: ${ctx.activeWorktree}` : "Main";
  b.innerHTML = `<div class="rp-scroll">
    ${memoryHtml()}
    ${connectorHtml()}
    ${ctx ? `<div class="rp-sec"><div class="ctx-h"><span>Active rules</span></div>${(ctx.loadedRules ?? []).map((r) => `<div class="ctx-rule-row"><span class="ctx-rule-name mono ell">${icon("file", 13)}<span class="ell">${esc(r)}</span></span><span class="ctx-rule-state">Active</span></div>`).join("") || empty("No custom rule files loaded.")}</div>
      <div class="rp-sec"><div class="ctx-h"><span>Folder variables</span><span class="mono" style="color:var(--text-3);font-size:12px">${esc(wtDisplay)}</span></div>${envRows || empty("No folder variables configured.")}<div class="wc-s">Local overrides project, which overrides global defaults.</div></div>` : ""}
    <div class="rp-sec">
      <div class="ctx-h"><span>Safety Shield</span><span class="badge vecto">${esc(shieldLabel(ctx?.shieldMode ?? state.shield))}</span></div>
      <div class="ctx-shield-grid">
        <div class="ctx-shield-stat"><span>Always ask</span><strong>${ask.length}</strong></div>
        <div class="ctx-shield-stat"><span>Allowed</span><strong>${allow.length}</strong></div>
        <div class="ctx-shield-stat"><span>Blocked</span><strong>${deny.length}</strong></div>
      </div>
      ${deny.slice(0, 3).map((d) => `<div class="wc-s mono ell">${esc(d)}</div>`).join("")}
    </div>
  </div>`;
}

// ---------------- Terminal ----------------
let term: any = null, fit: any = null, tws: WebSocket | null = null;
async function openTerminal(): Promise<void> {
  const host = document.getElementById("term-body")!;
  if (term) { fit?.fit(); return; }
  const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit")]);
  try { await document.fonts.load('12px "Geist Mono Variable"'); await document.fonts.ready; } catch { /* fall back to the system mono font */ }
  term = new Terminal({ fontFamily: '"Geist Mono Variable", ui-monospace, Consolas, monospace', fontSize: 12, cursorBlink: true, theme: { background: "#070809", foreground: "#c9ccd3", cursor: "#D4E0ED", selectionBackground: "#2b2f3a" }, convertEol: true });
  fit = new FitAddon(); term.loadAddon(fit); term.open(host); fit.fit();
  connectTerm();
  new ResizeObserver(() => { try { fit.fit(); if (tws?.readyState === 1) tws.send(JSON.stringify({ type: "resize", cols: term.cols, rows: term.rows })); } catch { /* hidden */ } }).observe(host);
  term.onData((d: string) => { if (tws?.readyState === 1) tws.send(JSON.stringify({ type: "input", data: d })); });
}
function connectTerm(): void {
  if (!term) return;
  if (state.demo || !state.live) { term.writeln("\x1b[90mThe terminal connects when the\r\nVectoCode engine is running.\x1b[0m"); return; }
  if (tws) {
    try { tws.onclose = null; tws.close(); } catch { /* none */ }
    tws = null;
  }
  const nextWs = new WebSocket(wsUrl(`/ws/terminal${q({ project_id: state.projectId, worktree: state.worktree })}`));
  tws = nextWs;
  nextWs.onopen = () => { if (tws === nextWs) nextWs.send(JSON.stringify({ type: "resize", cols: term.cols, rows: term.rows })); };
  nextWs.onmessage = (ev) => {
    if (tws !== nextWs) return;
    let m: any; try { m = JSON.parse(ev.data); } catch { return; }
    if (m.type === "output") term.write(m.data); else if (m.type === "exit") term.writeln(`\r\n\x1b[90m[${Number.isInteger(m.code) ? `process exited ${m.code}` : "exit status unavailable"}]\x1b[0m`); else if (m.type === "error") term.writeln(`\r\n\x1b[31m${m.message}\x1b[0m`);
  };
  nextWs.onclose = () => { if (tws === nextWs) term?.writeln("\r\n\x1b[90m[terminal closed]\x1b[0m"); };
}
function reconnectTermIfOpen(): void {
  if (!term) return;
  term.writeln("\r\n\x1b[90m[switched workspace]\x1b[0m");
  connectTerm();
}
function setTerm(open: boolean): void {
  state.termOpen = open;
  document.getElementById("term-dock")?.classList.toggle("open", open);
  document.getElementById("term-toggle")?.setAttribute("aria-expanded", String(open));
  if (open) { setTimeout(() => void openTerminal(), 180); setTimeout(() => { try { fit?.fit(); } catch { /* not ready */ } }, 420); }
}

async function openProjectFile(wt: string, path: string): Promise<void> {
  resetMediaReview();
  const projectId = state.projectId, request = ++fileRequest;
  // Invalidate the previous controls immediately, while inspection is pending.
  if (fileView) {
    fileView = null;
    if (state.rpTab === "files") renderPane();
  }
  let next: FileView;
  try {
    if (MEDIA_EXT.test(path)) {
      const media = await post<any>("/api/media/inspect", { projectId, worktree: wt, path });
      if (media?.path !== path) throw new Error(translated("Reopen the recording from the file tree."));
      next = { path, wt, text: "", media };
    } else {
      const r = await get<any>(`/api/projects/${projectId}/file-content${q({ worktree: wt, path })}`);
      next = { path, wt, text: r.content ?? "", note: r.binary ? "(binary file)" : r.redacted ? r.content || "This file is protected, so VectoCode will not show it." : undefined };
    }
  } catch (e) {
    next = { path, wt, text: "", note: e instanceof ApiError && e.status === 403 ? "This file is protected, so VectoCode will not show it." : (e as Error).message };
  }
  if (projectId !== state.projectId || request !== fileRequest) return;
  fileView = next; fileMode = "reader"; extractOut = null;
  if (state.rpTab === "files") renderPane();
}

// ---------------- wiring ----------------
export function initPanels(): void {
  initFleet();
  initVerification();
  initMediaReview();
  on("work-page", () => {
    if (state.rpTab === "work" && !state.transcriptViewer && !rpLauncherOpen) renderPane();
  });
  initChangeMenus();
  initProjectChecks();
  document.getElementById("rp-tabs")!.addEventListener("keydown", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLElement>('[role="tab"]');
    if (!button) return;
    const tabs = Array.from(document.querySelectorAll<HTMLButtonElement>("#rp-tabs [role=tab]"));
    const index = tabs.findIndex((item) => item === button);
    const target = { ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: tabs.length - 1 }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    const next = tabs[(target + tabs.length) % tabs.length];
    next.focus();
    next.click();
  });
  on("project-reset", () => {
    resetMediaReview();
    folderGeneration++;
    fileRequest++;
    fileFilter = "";
    fileView = null; fileOpen.clear(); fileKids.clear(); extractOut = null;
    diff = null; diffError = ""; checkpoints = []; setupOut = null;
    leases = []; posts = [];
    reconnectTermIfOpen();
  });
  on("worktree-reset", () => {
    resetMediaReview();
    folderGeneration++;
    fileRequest++;
    fileFilter = "";
    fileView = null; fileOpen.clear(); fileKids.clear(); extractOut = null;
    diff = null; diffError = ""; checkpoints = []; setupOut = null;
    reconnectTermIfOpen();
  });
  on("work", () => { if (state.rpTab === "work" && !state.transcriptViewer && !rpLauncherOpen) renderRight(); else renderTabs(); void loadExtras(); });
  on("rp", () => { renderRight(); refreshFor(state.rpTab); });
  on("nav", () => { renderRight(); refreshFor(state.rpTab); });
  on("files", () => {
    if (state.rpTab === "files") {
      if (state.projectId && !fileOpen.size) {
        const k = `${state.worktree}:`;
        fileOpen.add(k);
        void loadDir(state.worktree, "");
      }
      renderPane();
    }
  });
  on("changes", () => { void loadDiff(); });
  on("github", () => { if (state.rpTab === "changes") renderPane(); });
  initChatContext();
  on("chat-context", () => { if (state.rpTab === "context" && state.view === "chat" && state.rpOpen && !rpLauncherOpen && !state.transcriptViewer) renderPane(); });
  on("outputs", () => { if (state.rpTab === "outputs" && !state.transcriptViewer && !rpLauncherOpen) renderPane(); });
  on("review", () => { if (state.rpTab === "changes" || state.rpTab === "files") renderPane(); });
  on("inline", () => { renderPane(); setTimeout(() => document.getElementById("inline-text")?.focus(), 20); });
  initOutputs();
  acts["rp-tab"] = (b) => { rpLauncherOpen = false; state.workPage = null; state.transcriptViewer = null; state.rpTab = b.dataset.tab as RpTab; persist(); emit("rp"); if (state.rpTab === "browser") requestAnimationFrame(() => notifyBrowserResize()); };
  acts["rp-launcher"] = () => {
    rpLauncherOpen = !rpLauncherOpen;
    state.transcriptViewer = null;
    if (rpLauncherOpen) { rpLaunchQuery = ""; rpLaunchSel = 0; }
    renderRight();
    if (rpLauncherOpen) setTimeout(() => document.getElementById("rp-launch-q")?.focus(), 20);
  };
  acts["rp-launch-tab"] = (b) => {
    state.workPage = null;
    const tab = b.dataset.arg as RpTab | undefined;
    rpLauncherOpen = false;
    state.transcriptViewer = null;
    if (tab) { state.rpTab = tab; persist(); }
    emit("rp");
    if (state.rpTab === "browser") requestAnimationFrame(() => notifyBrowserResize());
  };
  acts["rp-launch-file"] = (b) => {
    const wt = b.dataset.wt || state.worktree;
    const path = b.dataset.path;
    rpLauncherOpen = false;
    state.transcriptViewer = null;
    state.rpTab = "files";
    persist();
    emit("rp");
    if (path) void openProjectFile(wt, path);
  };
  acts["rp-launch-term"] = () => { rpLauncherOpen = false; renderRight(); setTerm(true); };
  acts["rp-launch-pc"] = () => { rpLauncherOpen = false; openPcScreenInspect(); };
  acts["rp-launch-ext"] = () => { rpLauncherOpen = false; state.view = "extensions"; emit("nav"); };
  acts["rp-launch-url"] = (b) => {
    const u = b.dataset.url || "";
    rpLauncherOpen = false;
    if (u) void openInBrowserTab(normalizeBrowserUrl(u));
  };
  acts["rp-launch-art"] = (b) => {
    const id = b.dataset.id;
    rpLauncherOpen = false;
    if (id) { ox.selId = id; ox.tmp = null; ox.pop = null; ox.pin = false; }
    state.rpTab = "outputs";
    persist();
    emit("rp", "outputs");
    void loadComments();
  };
  acts["clear-files-filter"] = () => {
    fileFilter = "";
    renderPane();
    document.getElementById("files-filter")?.focus({ preventScroll: true });
  };
  acts["attach-file-ref"] = (b) => {
    const path = b.dataset.path;
    const wt = b.dataset.wt || state.worktree;
    if (!path) return;
    if (wt !== (selectedWorktree()?.name ?? state.worktree)) {
      toast("Select this worktree first to attach its file.", true);
      return;
    }
    if (!state.chips.some((c) => c.value === "@" + path)) {
      state.chips.push({ kind: "file", label: path, value: "@" + path });
    }
    emit("composer");
    toast(`Attached @${path.split("/").pop() || path} to your next message.`);
  };
  acts["file-mode"] = (b) => { fileMode = b.dataset.m === "source" ? "source" : "reader"; renderPane(); };
  acts["close-transcript"] = () => { state.transcriptViewer = null; emit("rp"); };
  acts["copy-transcript"] = async () => {
    const v = state.transcriptViewer; if (!v) return;
    const txt = [v.summaryTitle, "", ...(v.turns ?? []).map((t) => `${t.role === "user" ? "You" : "VectoCode"}: ${t.text}`)].join("\n");
    try { await navigator.clipboard.writeText(txt); toast("Transcript copied."); } catch { toast("Could not copy transcript.", true); }
  };
  acts["close-rp"] = () => { document.body.classList.remove("m-rp"); };
  const pendingDecisions = new Set<string>();
  acts["tri-act"] = async (b) => {
    if (focusGuard()) return;
    const action = b.dataset.action!, id = b.dataset.id!;
    if (pendingDecisions.has(id)) return;
    const reviewToken = b.closest<HTMLElement>("[data-review-token]")?.dataset.reviewToken || undefined;
    let note = "";
    if (action === "request_changes") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Send back" }); if (!n) return; note = n; }
    if (!projectTriage().some((item) => item.id === id && needsAttention(item))) {
      toast("This decision is no longer pending.", true);
      return;
    }
    pendingDecisions.add(id);
    if (action === "dismiss") {
      state.triage = state.triage.filter((item) => item.id !== id);
      emit("work", "threads");
    }
    try {
      await post(`/api/work/triage/${id}/action`, { action, note, ...(action === "dismiss" ? {} : { reviewToken }) });
      toast(action === "approve" ? "Approved." : action === "reject" ? "Rejected." : action === "dismiss" ? "Dismissed." : "Sent back with your note.");
      await loadWork();
      await loadThreads();
    }
    catch (e) { toast((e as Error).message, true); await loadWork(); }
    finally { pendingDecisions.delete(id); }
  };
  acts["tri-dismiss-all"] = async () => {
    if (focusGuard()) return;
    const items = projectTriage().filter((t) => t.bucket === "Needs OK" && needsAttention(t) && !pendingDecisions.has(t.id));
    if (!items.length) return;
    const ids = items.map((t) => t.id);
    for (const id of ids) pendingDecisions.add(id);
    state.triage = state.triage.filter((t) => !ids.includes(t.id));
    emit("work", "threads");
    try {
      await Promise.all(ids.map((id) => post(`/api/work/triage/${id}/action`, { action: "dismiss", note: "" })));
      toast("Cleared pending decisions.");
    } catch (e) {
      toast((e as Error).message, true);
    } finally {
      for (const id of ids) pendingDecisions.delete(id);
      await loadWork();
      await loadThreads();
    }
  };
  acts["release-lease"] = async (b) => {
    const lease = leases.find((row) => row.id === b.dataset.id);
    if (!lease || lease.runId) return;
    try { await del(`/api/hive/leases/${lease.id}`); }
    catch (e) { toast((e as Error).message, true); }
    await loadExtras();
  };
  acts["hive-post"] = async () => {
    const i = $<HTMLInputElement>("#hive-in"); const v = i?.value.trim(); if (!v || !state.projectId) { if (!state.projectId) toast("Add a project first.", true); return; }
    try { await post("/api/hive/posts", { projectId: state.projectId, author: "you", body: v }); await loadExtras(); } catch (e) { toast((e as Error).message, true); }
  };
  acts["tree-dir"] = (b) => { const k = `${b.dataset.wt}:${b.dataset.path}`; if (fileOpen.has(k)) fileOpen.delete(k); else { fileOpen.add(k); if (!fileKids.has(k)) void loadDir(b.dataset.wt!, b.dataset.path!); } renderPane(); };
  acts["retry-folder"] = (b) => void loadDir(b.dataset.wt!, b.dataset.path!);
  acts["tree-file"] = (b) => void openProjectFile(b.dataset.wt!, b.dataset.path!);
  acts["hood"] = (b) => {
    state.underHood = b.dataset.v === "1";
    persist();
    renderPane();
    body().querySelector<HTMLElement>("[data-testid=changes-more]")?.focus({ preventScroll: true });
  };
  acts["copy-changes-summary"] = async () => {
    const files = diff?.files ?? [];
    if (!files.length) { toast("No changes to summarize yet."); return; }
    const lines = files.map((f) => `- ${f.path} (+${f.added} / -${f.removed})`);
    const extra = diff?.untrackedCount ?? 0;
    const txt = `Tracked changes (${files.length})\n${lines.join("\n")}${extra ? `\n${extra} untracked ${extra === 1 ? "file" : "files"}` : ""}`;
    try { await navigator.clipboard.writeText(txt); toast("Changes summary copied."); } catch { toast("Could not copy summary.", true); }
  };
  acts["hunk"] = async (b) => {
    const { projectId, threadId, worktree } = state;
    if (!projectId || missingWorktree()) return;
    const op = b.dataset.op!, path = b.dataset.path!; const f = diff?.files.find((x) => x.path === path); const h = f?.hunks.find((x) => x.id === b.dataset.id); if (!h) return;
    if (op !== "stage" && op !== "revert" && op !== "unstage") return;
    if (Boolean(h.staged) !== (op === "unstage")) return;
    if (op === "revert" && !(await confirmBox("Discard this section?", `Discard these edits to ${path} in ${worktree}? Save a checkpoint first if you might want them back.`, "Discard section"))) return;
    if (state.projectId !== projectId || state.threadId !== threadId || state.worktree !== worktree || missingWorktree()) return;
    try {
      await post(`/api/projects/${projectId}/diff/${op}-hunk`, { worktree, path, patch: h.patch });
      toast(op === "stage" ? "Section staged for the next commit." : op === "unstage" ? "Unstaged. Your edits are still in the file." : "Section discarded.");
    } catch (e) { toast((e as Error).message, true); }
    if (state.projectId === projectId && state.worktree === worktree) await loadDiff();
  };
  acts["git"] = async (b) => {
    const id = b.dataset.id!; const pid = state.projectId;
    if (id === "try") return createWorktree();
    if (!pid) { toast("Add a project first.", true); return; }
    if (missingWorktree()) { toast("This worktree is unavailable. Choose another folder to continue.", true); return; }
    try {
      if (id === "see") {
        b.setAttribute("aria-busy", "true");
        const worktree = state.worktree;
        await loadDiff();
        if (pid === state.projectId && worktree === state.worktree && state.rpTab === "changes" && document.activeElement === document.body) {
          body().querySelector<HTMLElement>('[data-act="git"][data-id="see"]')?.focus({ preventScroll: true });
        }
      }
      else if (id === "save") {
        const { worktree, threadId } = state;
        const m = await askText("Save a checkpoint", "What is this checkpoint?", { value: "Checkpoint", okLabel: "Save" });
        if (!m || state.projectId !== pid || state.worktree !== worktree || state.threadId !== threadId) return;
        await post(`/api/projects/${pid}/checkpoints`, { worktree, threadId, message: m });
        toast("Checkpoint saved.");
        await loadDiff();
      }
      else if (id === "undo") {
        const worktree = state.worktree;
        const ckptId = b.dataset.ckpt || checkpoints[0]?.id;
        const selected = checkpoints.find((c) => c.id === ckptId);
        if (!selected) { toast(checkpointError || "There is no checkpoint to restore yet.", true); return; }
        const warning = selected.legacy ? " This older checkpoint has no recorded folder." : "";
        const details = `Restore “${selected.message || selected.id}” in ${worktree}?${warning} Your current work will be saved as a “Before rewind” checkpoint first.`;
        if (!(await confirmBox("Restore checkpoint?", details, "Restore checkpoint"))) return;
        if (state.projectId !== pid || state.worktree !== worktree) return;
        const result = await post<{ recoveryCheckpoint?: Checkpoint }>(`/api/projects/${pid}/rewind`, {
          worktree, checkpointId: selected.id, confirmed: true,
        });
        if (state.projectId !== pid || state.worktree !== worktree) return;
        toast(result.recoveryCheckpoint ? "Restored. Use “Before rewind” to get your previous work back." : "Restored checkpoint.");
        fileView = null;
        emit("files");
        await loadDiff();
      }
      else if (id === "live") {
        const worktree = state.worktree, thread = state.threadId;
        const branch = selectedWorktree()?.branch;
        if (!branch || branch === "detached") { toast("Select a branch before pushing.", true); return; }
        if (!await confirmBox("Push branch?", `Send commits from ${activeProject()?.name} · ${branch} to its Git remote. This may trigger automation on the remote.`, "Push branch")) return;
        if (state.projectId !== pid || state.threadId !== thread || state.worktree !== worktree || selectedWorktree()?.branch !== branch) {
          toast("The destination changed. Check the branch and try again.", true);
          return;
        }
        await runInput("!git push");
      }
      else if (id === "setup") {
        const worktree = state.worktree, thread = state.threadId;
        const sameFolder = () => state.projectId === pid && state.worktree === worktree && !missingWorktree();
        if (!await confirmBox("Run setup script?", `Run the configured setup commands in ${activeProject()?.name} · ${worktree}? They can install dependencies and change files.`, "Run setup script")) return;
        if (!sameFolder() || state.threadId !== thread) return;
        const r = await post<{ results?: typeof setupOut }>(`/api/projects/${pid}/setup-scripts/run`, { worktree });
        if (sameFolder()) {
          setupOut = r.results ?? [];
          if (state.rpTab === "changes") renderPane();
          await loadDiff();
        }
      }
    } catch (e) {
      const offline = e instanceof ApiError && e.status === 0;
      const unclear = offline && id === "undo";
      toast(unclear ? "Restore status unknown. Check your files and Before rewind before retrying." : offline ? "That needs the engine, which is not running." : (e as Error).message, true);
      if (id === "undo" && pid === state.projectId) {
        fileView = null;
        emit("files");
        await loadDiff();
      }
    }
  };
  acts["compact-now"] = () => void compactNow($<HTMLInputElement>("#compact-focus")?.value.trim() ?? "");
  acts["refresh-context"] = () => refreshChatContext(true);
  acts["media-extract"] = async (b) => {
    if (fileView?.media?.kind === "video" || fileView?.media?.kind === "audio") return extractClip();
    const request = fileRequest;
    const path = b.dataset.path!; extractOut = { path, busy: true }; renderPane();
    try { const d = await post<any>("/api/media/extract", { projectId: state.projectId, worktree: fileView?.wt ?? state.worktree, path, maxFrames: 4 }); if (request !== fileRequest) return; extractOut = { path, data: d }; }
    catch (e) { if (request !== fileRequest) return; extractOut = { path, error: e instanceof ApiError && e.status === 403 ? "This file is protected, so VectoCode will not read it." : e instanceof ApiError && e.status === 0 ? "Extracting needs the engine, which is not running." : (e as Error).message }; }
    renderPane();
  };
  acts["attach-media"] = (b) => {
    if (!fileView?.media || ["video", "audio"].includes(fileView.media.kind) || fileView.path !== b.dataset.path) return;
    if (fileView?.wt !== (selectedWorktree()?.name ?? state.worktree)) { toast("Select this worktree to attach the file.", true); return; }
    const p = b.dataset.path!;
    if (!state.chips.some((c) => c.value === "@" + p)) state.chips.push({ kind: "file", label: p, value: "@" + p });
    emit("composer"); toast("Added a file reference to your next message.");
  };
  acts["line-click"] = (el, ev) => {
    if (el.dataset.kind === "file_selection" && (fileView?.note || fileView?.wt !== (selectedWorktree()?.name ?? state.worktree))) return;
    const r = el.getBoundingClientRect(); const e = ev as MouseEvent;
    if (e.clientX - r.left > 38 || window.getSelection()?.toString()) return; // only the number gutter opens a comment
    rv.inline = { kind: el.dataset.kind as any, filePath: el.dataset.path, hunkId: el.dataset.hunk || undefined, lineStart: Number(el.dataset.line ?? el.dataset.ln), lineEnd: Number(el.dataset.line ?? el.dataset.ln) };
    emit("inline");
  };
  acts["term-toggle"] = () => setTerm(!state.termOpen);
  void loadArtifacts;
}

function refreshFor(tab: string): void {
  if (tab === "work") void loadExtras();
  else if (tab === "files") { const k = `${state.worktree}:`; if (!fileOpen.size && state.projectId) { fileOpen.add(k); void loadDir(state.worktree, ""); } }
  else if (tab === "changes") void loadDiff();
  else if (tab === "context") refreshChatContext();
  else if (tab === "outputs") { void loadArtifacts(); void loadComments(); void loadSessions(); }
}

export function initialPanelLoad(): void { refreshFor(state.rpTab); }
