import {fileActions} from "./output-files";
import { checksSection, initProjectChecks } from "./project-checks";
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
import type { TriageItem, Lease, HivePost, DiffFile, Checkpoint, Bucket } from "./types";
import { ox, paneOutputs, initOutputs, loadSessions, fmtBytes } from "./outputs";
import { inlineBlock, rv, loadComments } from "./review";
import { renderMarkdownHtml } from "./markdown";
import { paneBrowser, notifyBrowserResize, openInBrowserTab, openPcScreenInspect, normalizeBrowserUrl } from "./browser-pane";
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
const PROVIDER: Record<string, string> = { claude: "Claude", agy: "Antigravity", antigravity: "Antigravity", codex: "Codex", local: "Local model", ollama: "Local model", "local-check": "Git check" };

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
interface FileView { path: string; wt: string; text: string; note?: string; media?: any }
let fileView: FileView | null = null;
let fileMode: "reader" | "source" = "reader";
let fileRequest = 0;
let diffError = "";
let rpLauncherOpen = false;
let rpLaunchQuery = "";
const isMdPath = (p: string) => /\.(md|markdown|mdx)$/i.test(p);
const MEDIA_EXT = /\.(mp4|mov|mkv|webm|avi|mp3|wav|m4a|flac|ogg|pdf|png|jpe?g|gif|webp|svg|docx?|pptx?|xlsx?)$/i;

const body = () => document.getElementById("rp-body")!;

const tabIcons: Record<RpTab, string> = {
  work: "hive", files: "folder", changes: "branch", browser: "globe", context: "book", outputs: "layers", voice: "wave",
};

function renderTabs(): void {
  const host = document.getElementById("rp-tabs");
  if (!host) return;
  const needs = projectTriage().filter(needsAttention).length;
  const focusIndex = Array.from(host.querySelectorAll("button")).findIndex((b) => b === document.activeElement);
  const scope = state.projectId ? "This project" : "All projects";
  const tabs = visibleVoicePlan() ? [{ id: "voice" as const, label: "Voice" }, ...TABS] : TABS;
  host.innerHTML = tabs.map((t) => `<button class="rp-tab ${!rpLauncherOpen && state.rpTab === t.id ? "on" : ""}" role="tab" tabindex="${state.rpTab === t.id ? 0 : -1}" aria-selected="${!rpLauncherOpen && state.rpTab === t.id}" title="${esc(translated(t.label))}${t.id === "work" ? " · " + scope : ""}" data-act="rp-tab" data-tab="${t.id}">${icon(tabIcons[t.id], 17)}<span class="rp-label">${t.label}</span>${t.id === "work" && needs ? `<span class="ct">${needs}</span>` : ""}</button>`).join("") +
    `<button class="wb-btn rp-plus ${rpLauncherOpen ? "on" : ""}" data-testid="rp-launcher-btn" data-act="rp-launcher" aria-pressed="${rpLauncherOpen}" title="Open a tool, file, or webpage" aria-label="Open a tool, file, or webpage">${icon("plus", 18)}</button>` +
    `<span style="margin-left:auto;display:inline-flex;align-items:center;gap:2px;flex-shrink:0">
      <button class="wb-btn" data-testid="rp-expand" data-act="toggle-rp-expand" aria-pressed="${state.rpExpanded}" title="${state.rpExpanded ? "Exit full screen" : "Open full screen"}" aria-label="${state.rpExpanded ? "Exit full screen" : "Open full screen"}">${icon(state.rpExpanded ? "collapse" : "expand", 16)}${state.rpExpanded ? '<span>Show chat</span>' : ""}</button>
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
  { id: "changes", ic: "branch", label: "Review changes", sub: "See updated sections and checkpoints", act: "rp-launch-tab", arg: "changes" },
  { id: "files", ic: "folder", label: "Open a project file", sub: "Browse and read files in your folder", act: "rp-launch-tab", arg: "files" },
  { id: "terminal", ic: "term", label: "Terminal", sub: "Open the local command dock", act: "rp-launch-term" },
  { id: "browser", ic: "globe", label: "Built-in Browser", sub: "Preview websites and live apps", act: "rp-launch-tab", arg: "browser" },
  { id: "pc", ic: "monitor", label: "Take screen snapshot", sub: "Capture the whole Windows monitor and open app names", act: "rp-launch-pc" },
  { id: "work", ic: "hive", label: "Helpers & Work", sub: "Approvals, active folders, and team tasks", act: "rp-launch-tab", arg: "work" },
  { id: "outputs", ic: "layers", label: "Review", sub: "Previews, documents and pinned notes", act: "rp-launch-tab", arg: "outputs" },
  { id: "context", ic: "book", label: "Chat memory & context", sub: "See chat memory and clean up older turns", act: "rp-launch-tab", arg: "context" },
  { id: "extensions", ic: "grid", label: "Extensions & Tools", sub: "Extra tools, playbooks, and house rules", act: "rp-launch-ext" },
];

function launcherListHtml(qv: string): string {
  const qLower = qv.trim().toLowerCase();
  const match = (s: string) => !qLower || s.toLowerCase().includes(qLower);
  const urlRow = isUrlLike(qv)
    ? `<div class="rp-launch-sec">Open webpage</div><div class="rp-launch-list"><button type="button" class="rp-launch-item" data-act="rp-launch-url" data-url="${esc(qv.trim())}">${icon("globe", 14)}<span class="ell">Open ${esc(qv.trim())} in Built-in Browser</span></button></div>`
    : "";
  const tools = LAUNCHER_TOOLS.filter((t) => match(t.label + " " + t.sub) || match(translated(t.label) + " " + translated(t.sub)));
  const exact = (label: string) => Number([label, translated(label)].some((term) => term.toLowerCase() === qLower));
  if (qLower) tools.sort((a, b) => exact(b.label) - exact(a.label));
  const recentArts = state.artifacts.filter((a) => match(a.title + " " + a.kind)).slice(0, 5);
  const activeHelpers = projectTriage().filter((t) => (t.bucket === "Active" || needsAttention(t)) && match(t.title + " " + (t.summary ?? ""))).slice(0, 5);
  let html = urlRow;
  if (tools.length) {
    html += `<div class="rp-launch-sec">Quick open</div><div class="rp-launch-list">${tools.map((t) => `<button type="button" class="rp-launch-item" data-act="${t.act}" ${t.arg ? `data-arg="${esc(t.arg)}"` : ""}>${icon(t.ic, 14)}<span class="ell">${esc(t.label)}</span><span class="rp-launch-meta ell">${esc(t.sub)}</span></button>`).join("")}</div>`;
  }
  if (recentArts.length) {
    html += `<div class="rp-launch-sec">Recent Previews &amp; Docs</div><div class="rp-launch-list">${recentArts.map((a) => `<button type="button" class="rp-launch-item" data-act="rp-launch-art" data-id="${esc(a.id)}">${icon("file", 14)}<span class="ell">${esc(a.title)}</span><span class="rp-launch-meta mono">${esc(a.kind)}</span></button>`).join("")}</div>`;
  }
  if (activeHelpers.length) {
    html += `<div class="rp-launch-sec">Active Helpers</div><div class="rp-launch-list">${activeHelpers.map((h) => `<button type="button" class="rp-launch-item" data-act="rp-launch-tab" data-arg="work">${icon("hive", 14)}<span class="ell">${esc(h.title)}</span><span class="badge ${h.bucket === "Needs OK" ? "vecto" : "blue"}" style="margin-left:auto">${esc(h.bucket === "Needs OK" ? "Needs OK" : "Active")}</span></button>`).join("")}</div>`;
  }
  return html || empty("Nothing matches. Type a website URL like github.com and press Enter.");
}

function paneLauncher(b: HTMLElement): void {
  b.innerHTML = `<div class="rp-scroll rp-launcher" data-testid="rp-launcher">
    <input class="field rp-launch-search" id="rp-launch-q" type="text" placeholder="Search tools, files, or enter a webpage URL..." aria-label="Search tools, files, or enter a webpage URL" value="${esc(rpLaunchQuery)}" autocomplete="off">
    <div id="rp-launch-results">${launcherListHtml(rpLaunchQuery)}</div>
  </div>`;
  const inp = $<HTMLInputElement>("#rp-launch-q", b);
  inp?.addEventListener("input", () => {
    rpLaunchQuery = inp.value;
    const host = document.getElementById("rp-launch-results");
    if (host) host.innerHTML = launcherListHtml(rpLaunchQuery);
  });
  inp?.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      rpLauncherOpen = false;
      renderRight();
      document.querySelector<HTMLElement>('[data-act="rp-launcher"]')?.focus();
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      const v = inp.value.trim();
      if (isUrlLike(v)) {
        rpLauncherOpen = false;
        void openInBrowserTab(normalizeBrowserUrl(v));
        return;
      }
      const first = document.querySelector<HTMLElement>("#rp-launch-results .rp-launch-item");
      first?.click();
    }
  });
}

let lastPaneKey = "";

function renderPane(): void {
  const b = body(); if (!b) return;
  const paneKey = JSON.stringify([state.transcriptViewer ? "tv" : rpLauncherOpen ? "launcher" : state.rpTab,
    state.rpTab === "work" ? state.workPage : null,
    state.projectId, state.threadId, state.worktree, state.rpTab === "outputs" ? [ox.selId, ox.mode] : null,
    state.rpTab === "files" ? [fileView?.wt, fileView?.path] : null]);
  const prevScroll = b.querySelector<HTMLElement>(".rp-scroll");
  const keep = paneKey === lastPaneKey && prevScroll ? prevScroll.scrollTop : 0;
  const focused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const editing = paneKey === lastPaneKey && b.contains(focused) && (focused instanceof HTMLTextAreaElement || focused instanceof HTMLInputElement)
    && ["inline-text", "pin-text", "prev-url", "hive-in", "compact-focus", "rp-launch-q", "voice-step-text"].includes(focused.id) ? focused : null;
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
      work: paneWork, files: paneFiles, changes: paneChanges, browser: paneBrowser, context: paneContext, outputs: paneOutputs, voice: renderVoicePlan,
    };
    (panes[state.rpTab] ?? paneWork)(b);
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
const BUCKET_LABEL: Record<Bucket, string> = {
  "Needs OK": "Decisions",
  Active: "Working now",
  "Ready to Ship": "Ready for review",
};
function card(it: TriageItem): string {
  const needs = needsAttention(it);
  const act = needs
    ? `<div class="wc-act"><button class="btn-sec btn-sm btn-ok" data-act="tri-act" data-id="${esc(it.id)}" data-action="approve" ${it.reviewToken === "unavailable" ? "disabled" : ""}>Approve</button><button class="btn-sec btn-sm" data-act="tri-act" data-id="${esc(it.id)}" data-action="request_changes">Request changes</button><button class="btn-ghost btn-sm btn-danger" data-act="tri-act" data-id="${esc(it.id)}" data-action="reject">Reject</button></div>` : "";
  const wtLabel = it.worktree && it.worktree !== "main" ? `Safe copy: ${it.worktree}` : it.worktree;
  const decision = it.status === "approved" ? "Approved" : it.status === "rejected" ? "Rejected" : it.status === "changes_requested" ? "Changes requested" : "";
  return `<div class="work-card ${needs ? "needs" : ""}" data-work-item="${esc(it.id)}" data-review-token="${esc(it.reviewToken ?? "")}" tabindex="-1" aria-label="${esc(it.title)}"><div class="wc-t">${esc(it.title)}</div>${it.summary ? `<div class="wc-s">${esc(it.summary)}</div>` : ""}
    ${needs && it.reviewToken ? `<div class="wc-s">${it.reviewToken === "unavailable" ? "Cannot verify this working copy. Inspect the files before approving." : "Revision " + esc(it.reviewToken.slice(0, 8))}</div>` : ""}
    <div class="wc-badges">${decision ? `<span class="badge">${decision}</span>` : ""}${it.provider ? `<span class="badge blue">${esc(PROVIDER[it.provider] ?? it.provider)}</span>` : ""}${wtLabel ? `<span class="badge">${icon("branch", 10)}${esc(wtLabel)}</span>` : ""}</div>${act}</div>`;
}

export function showPanel(tab: RpTab, workPage: typeof state.workPage = null): void {
  rpLauncherOpen = false;
  state.workPage = workPage;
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
  if (state.workPage === "modes" || state.workPage === "fleet") return renderFleet(b);
  if (state.workPage === "checks" || state.workPage === "plan") return renderVerification(b);
  const groups: Bucket[] = ["Needs OK", "Active", "Ready to Ship"];
  const sys = state.sys;
  const cap = sys?.ramHeavyBuildCap ?? 0, used = sys?.activeHeavyBuilds ?? 0;
  b.innerHTML = `<div class="rp-scroll">
    ${groups.map((g) => { const items = projectTriage().filter((t) => t.bucket === g && (g === "Active" || needsAttention(t))); return `<div class="wk-bucket"><div class="rp-sec-label ${g === "Needs OK" ? "needs" : ""}"><span>${g === "Needs OK" ? (state.projectId ? "Decisions · This project" : "Decisions · All projects") : BUCKET_LABEL[g]}</span><span class="n">${items.length}</span></div>${items.map(card).join("") || empty(g === "Needs OK" ? "No pending decisions." : g === "Active" ? "No work is running." : "Nothing is ready for review.")}</div>`; }).join("")}
    ${projectTriage().some((item) => item.status === "approved" || item.status === "rejected") ? `<details class="wk-sec"><summary class="wk-sum">Past decisions</summary>${projectTriage().filter((item) => item.status === "approved" || item.status === "rejected").map(card).join("")}</details>` : ""}
    <div class="wk-sec">
      <button class="btn-ghost btn-sm wk-launch-btn" data-testid="hive-launch-toggle" data-act="working-modes">${icon("team", 16)} VectoFleet · <span>Review assignments</span></button>
      ${state.runs.filter(r => r.threadId === state.threadId && r.id.startsWith("run_fleet_")).map(r =>
        `<button class="btn-ghost btn-sm" data-act="fleet-run" data-id="${esc(r.id)}">VectoFleet · ${esc(r.status)} · ${esc(r.id.slice(-6))}</button>`).join("")}
    </div>
    <details class="wk-sec" ${leases.length ? "open" : ""}>
      <summary class="wk-sum"><span>Active folders</span><span class="n mono">${leases.length}</span></summary>
      <div class="wk-body">${leases.map((l) => `<div class="ctx-kv"><span class="k ell">${esc(l.owner)} · <span class="mono">${esc(l.pathPrefix)}</span></span>${l.runId ? '<span class="wc-s" title="This folder is released when the team finishes">Team run</span>' : `<button class="x-btn" style="width:24px;height:24px" data-act="release-lease" data-id="${esc(l.id)}" aria-label="Release folder for ${esc(l.owner)}" title="Release folder">${icon("x", 12)}</button>`}</div>`).join("") || empty("Each helper gets its own folder so nothing gets overwritten.")}</div>
    </details>
    <details class="wk-sec">
      <summary class="wk-sum"><span>Build capacity</span><span class="n mono">${sys ? `${used}/${cap}` : "offline"}</span></summary>
      <div class="wk-body"><div class="slot-row">${Array.from({ length: Math.max(cap, 0) }, (_, i) => `<span class="slot ${i < used ? "used" : ""}"></span>`).join("")}</div>
        <div class="wc-s">${sys ? `${sys.availableRamGb?.toFixed?.(1) ?? "?"} GB of ${sys.totalRamGb ?? "?"} GB computer memory free. Big builds pace themselves automatically.` : "Computer memory details appear when the engine is running."}</div></div>
    </details>
    <details class="wk-sec" ${posts.length ? "open" : ""}>
      <summary class="wk-sum"><span>Helper updates</span><span class="n mono">${posts.length}</span></summary>
      <div class="wk-body">${posts.slice(-4).map((p) => `<div class="wc-s"><b style="color:var(--text-2);font-weight:500">${esc(p.author)}</b> ${esc(p.body)}</div>`).join("") || empty("Helpers post short progress updates here.")}
        <div class="btn-row"><input class="field" id="hive-in" placeholder="Send a note to your helpers" aria-label="Send a note to your helpers" style="flex:1"><button class="btn-sec btn-sm" data-act="hive-post">Post</button></div></div>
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
  if (state.rpTab === "files") renderPane();
}
function treeLevel(wt: string, path: string): string {
  const kids = fileKids.get(`${wt}:${path}`);
  if (kids === null) return `<button class="btn-ghost btn-sm" data-act="retry-folder" data-wt="${esc(wt)}" data-path="${esc(path)}">Could not load this folder. Retry</button>`;
  if (!kids) return `<div class="empty-note" style="padding-left:12px">Loading...</div>`;
  return kids.map((e) => {
    const k = `${wt}:${e.path}`;
    if (e.kind === "dir") { const open = fileOpen.has(k); return `<button class="tree-row ${open ? "open" : ""}" data-act="tree-dir" data-wt="${esc(wt)}" data-path="${esc(e.path)}">${icon("chevr", 10, "tchev")}${icon("folder", 13)}<span class="ell">${esc(e.name)}</span></button>${open ? `<div class="tree-kids">${treeLevel(wt, e.path)}</div>` : ""}`; }
    const on = fileView?.path === e.path && fileView?.wt === wt;
    return `<button class="tree-row ${on ? "on" : ""}" style="padding-left:22px" data-act="tree-file" data-wt="${esc(wt)}" data-path="${esc(e.path)}">${icon("file", 13)}<span class="ell">${esc(e.name)}</span></button>`;
  }).join("") || `<div class="empty-note" style="padding-left:12px">Empty folder.</div>`;
}
function paneFiles(b: HTMLElement): void {
  if (!state.projectId) { b.innerHTML = `<div class="rp-scroll">${empty("Pick a project folder to browse its files.")}<div class="btn-row" style="margin-top:8px"><button class="btn-sec btn-sm" data-act="add-project">${icon("folder", 12)} Pick a folder on my PC</button></div></div>`; return; }
  const wts = state.worktrees.length ? state.worktrees : [{ id: "m", name: "main", branch: "main", isMain: true }];
  b.innerHTML = `<div class="rp-scroll"><div class="tree" role="tree">${wts.map((w) => { const k = `${w.name}:`; const open = fileOpen.has(k); return `<button class="tree-row ${open ? "open" : ""}" data-act="tree-dir" data-wt="${esc(w.name)}" data-path="">${icon("chevr", 10, "tchev")}${icon("branch", 13)}<span class="ell">${esc(w.branch || w.name)}</span><span class="badge dim" style="margin-left:auto">${(w as any).isMain ? "Main folder" : "Safe copy"}</span></button>${open ? `<div class="tree-kids">${treeLevel(w.name, "")}</div>` : ""}`; }).join("")}</div>
    ${fileView ? '<div class="result-tools"></div>'+viewerHtml() : empty("Click any file above to read it here. Select text to leave a note.")}</div>`;
  if(fileView && !state.demo && (!fileView.note || fileView.note==="(binary file)"))
    fileActions(b.querySelector(".result-tools")!,state.projectId,fileView.wt,fileView.path);
}
let extractOut: { path: string; data?: any; error?: string; busy?: boolean } | null = null;
function extractHtml(path: string): string {
  const x = extractOut; if (!x || x.path !== path) return "";
  if (x.busy) return `<div class="wc-s">Reading the file on your computer...</div>`;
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
      ${isPdf ? `<button class="btn-sec btn-sm" data-act="toggle-rp-expand">${icon(state.rpExpanded ? "collapse" : "expand", 12)} ${state.rpExpanded ? "Exit full screen" : "Open full screen"}</button>` : `<button class="btn-sec btn-sm" data-testid="media-extract" data-act="media-extract" data-path="${esc(m.path)}">Extract Keyframes</button>`}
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
    ? `<div class="md-reader" style="padding:12px 14px" ${sel}>${renderMarkdownHtml(v.text) || '<div class="empty-note">Empty document.</div>'}</div>`
    : `<pre class="code" ${sel}>${lines.map((l, i) => `<span class="fl" data-ln="${i + 1}" data-act="line-click" data-kind="file_selection" data-path="${esc(v.path)}">${esc(l) || " "}</span>`).join("")}</pre>`;
  return `<div class="viewer">
    <div class="viewer-h" style="align-items:center">
      <span class="ell">${esc(v.path)}</span>
      <span style="display:inline-flex;align-items:center;gap:6px;flex-shrink:0">
        ${modeSeg}
        ${md ? `<button class="btn-ghost btn-sm" style="height:22px;padding:0 6px" data-act="toggle-rp-expand">${state.rpExpanded ? "Exit full screen" : "Open full screen"}</button>` : ""}
        ${canComment ? `<button class="btn-ghost btn-sm" style="height:22px;padding:0 6px" data-act="cmt-open" data-kind="file_selection" data-path="${esc(v.path)}">Comment</button>` : ""}
      </span>
    </div>
    ${bodyHtml}
    <div class="icmts">${canComment ? inlineBlock("file_selection", v.path) : v.note ? "" : empty("Select this worktree to leave a note.")}</div>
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
    ${icon(current === w ? "check" : "branch")}<span class="ell">${esc(w.branch || w.name)}</span><small>${w.isMain || w.name === "main" ? "Main folder" : "Safe copy"}</small></button>`);
  return `<header class="ch-row ch-branch">
    ${!state.projectId ? `<span class="d3">No project</span>` : folderList.length ? `<details class="ch-menu ch-folders">
      <summary aria-label="Choose main folder or safe copy" title="${esc(branch)}">${icon("branch")}<span class="ell">${esc(branch)}</span>${icon("chev")}</summary>
      <div class="ch-list">${folderList.join("")}</div></details>` : `<span class="ch-row ell">${icon("branch")}${esc(branch)}</span>`}
    <span class="sp"></span>
    <button class="ch-icon" data-act="git" data-id="see" aria-label="Refresh changes" title="Refresh changes" ${state.projectId ? "" : "disabled"}>${icon("refresh")}</button>
    <details class="ch-menu ch-more">
      <summary class="ch-icon" title="More actions" aria-label="More actions" data-testid="changes-more">${icon("more")}</summary>
      <div class="ch-list">
        <button data-act="copy-changes-summary" ${count ? "" : "disabled"}>${icon("copy")}<span>Copy summary</span></button>
        <button data-act="hood" data-v="${state.underHood ? 0 : 1}" aria-pressed="${state.underHood}">${icon("code")}<span>Show Git details</span>${state.underHood ? icon("check") : ""}</button>
        <hr>
        <button data-act="git" data-id="try">${icon("folderPlus")}<span>Create safe copy…</span>${details("git worktree add")}</button>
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
  const chosen = preserve ? prev.querySelector<HTMLSelectElement>("#ckpt-sel")?.value : "";
  const folded = new Set(preserve ? Array.from(prev.querySelectorAll<HTMLElement>(".diff-file:not([open])"), el => el.dataset.file) : []);
  const valid = !!state.projectId && !missingWorktree();
  const count = files.length;
  const label = count === 1 ? translated("1 changed file") : `${count} ${translated("changed files")}`;
  b.innerHTML = `<div class="rp-scroll chdiff" data-folder="${esc(key)}">
    ${checksSection()}
    ${changesToolbar(count)}
    ${state.projectId ? `<div class="ch-row ch-count">
      <b>${diffError ? translated("Changes unavailable") : diff ? label : translated("Checking...")}</b><span class="sp"></span>
      <button class="ch-btn" data-act="git" data-id="save" ${valid ? "" : "disabled"}>${icon("bookmark")}<span>Save checkpoint</span></button>
    </div>` : ""}
    ${diff?.untrackedCount ? `<div class="empty-note">${diff.untrackedCount} new ${diff.untrackedCount === 1 ? "file is" : "files are"} outside the tracked changes.</div>` : ""}
    ${setupOut ? `<div class="viewer"><div class="viewer-h"><span>Setup script</span></div><pre>${esc(setupOut.map(r => `$ ${r.command}\n${r.output}\n[exit ${r.exitCode}]`).join("\n") || "No setup commands ran.")}</pre></div>` : ""}
    ${count ? files.map(changedFile).join("") : empty(diffError || (!state.projectId ? "Pick a project folder to see changes." : diff ? "No tracked changes in this folder." : ""))}
    ${state.projectId ? `<section class="ch-note">
      <b>Checkpoints</b>
      ${checkpoints.length ? `<div class="ch-row ch-ckp">
        ${icon("clock")}
        <select class="field" id="ckpt-sel" aria-label="Checkpoint">${checkpoints.map(c =>
          `<option value="${esc(c.id)}" ${chosen === c.id ? "selected" : ""}>${esc(c.message || c.id)}${state.underHood && c.sha ? " · " + esc(c.sha) : ""}</option>`).join("")}</select>
        <button data-act="git" data-id="undo" ${valid ? "" : "disabled"}>Restore…</button>
      </div>` : empty(checkpointError || "No checkpoints saved in this folder.")}
    </section>` : ""}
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
    const layers = (["global", "project", "local"] as const).filter((s) => { const e = readKey(sdata.layers[s], "env") as Record<string, unknown> | undefined; return e && v.key in e; });
    return `<div class="ctx-kv"><span class="k mono ell">${esc(v.key)}</span><span class="v">${(layers.length ? layers : [v.layer]).map((l) => `<span class="prec ${l === v.layer ? esc(l) : "dim"}" title="${l === v.layer ? "Active setting" : "Overridden"}">${esc(l)}</span>`).join("")}</span></div>`;
  }).join("");
  b.innerHTML = `<div class="rp-scroll">
    ${memoryHtml()}
    ${connectorHtml()}
    ${ctx ? `<div class="rp-sec"><div class="ctx-h"><span>Active rules</span></div>${(ctx.loadedRules ?? []).map((r) => `<div class="ctx-kv"><span class="k mono">${esc(r)}</span><span class="v" style="color:var(--green)">active</span></div>`).join("") || empty("No custom rule files active.")}</div>
      <div class="rp-sec"><div class="ctx-h"><span>Folder variables</span><span class="mono" style="color:var(--text-3)">${esc(ctx.activeWorktree && ctx.activeWorktree !== "main" ? `Safe copy: ${ctx.activeWorktree}` : "Main folder")}</span></div>${envRows || empty("No custom variables set.")}<div class="wc-s">Just on this PC overrides This project, which overrides All projects.</div></div>` : ""}
    <div class="rp-sec"><div class="ctx-h"><span>Safety Shield</span><span class="badge vecto">${esc(shieldLabel(ctx?.shieldMode ?? state.shield))}</span></div><div class="ctx-kv"><span class="k">Always ask</span><span class="v">${ask.length}</span></div><div class="ctx-kv"><span class="k">Allowed</span><span class="v">${allow.length}</span></div><div class="ctx-kv"><span class="k">Blocked</span><span class="v">${deny.length}</span></div>${deny.slice(0, 3).map((d) => `<div class="wc-s mono ell">${esc(d)}</div>`).join("")}</div>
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
    fileView = null; fileOpen.clear(); fileKids.clear(); extractOut = null;
    diff = null; diffError = ""; checkpoints = []; setupOut = null;
    leases = []; posts = [];
    reconnectTermIfOpen();
  });
  on("worktree-reset", () => {
    resetMediaReview();
    folderGeneration++;
    fileRequest++;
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
    if (rpLauncherOpen) rpLaunchQuery = "";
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
    try { await post(`/api/work/triage/${id}/action`, { action, note, reviewToken }); toast(action === "approve" ? "Approved." : action === "reject" ? "Rejected." : "Sent back with your note."); await loadWork(); await loadThreads(); }
    catch (e) { toast((e as Error).message, true); await loadWork(); }
    finally { pendingDecisions.delete(id); }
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
  acts["tree-file"] = async (b) => {
    resetMediaReview();
    const wt = b.dataset.wt!, path = b.dataset.path!;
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
  };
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
        const selected = checkpoints.find((c) => c.id === $<HTMLSelectElement>("#ckpt-sel")?.value);
        if (!selected) { toast(checkpointError || "There is no checkpoint to go back to yet.", true); return; }
        const warning = selected.legacy ? " This older checkpoint has no recorded folder." : "";
        const details = `Restore “${selected.message || selected.id}” in ${worktree}?${warning} Your current work will be saved as a “Before rewind” checkpoint first.`;
        if (!(await confirmBox("Restore checkpoint?", details, "Restore checkpoint"))) return;
        if (state.projectId !== pid || state.worktree !== worktree) return;
        const result = await post<{ recoveryCheckpoint?: Checkpoint }>(`/api/projects/${pid}/rewind`, {
          worktree, checkpointId: selected.id, confirmed: true,
        });
        if (state.projectId !== pid || state.worktree !== worktree) return;
        toast(result.recoveryCheckpoint ? "Restored. Use “Before rewind” to get your previous work back." : "Went back to the checkpoint.");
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
    if (!fileView?.media || ["video","audio"].includes(fileView.media.kind) || fileView.path !== b.dataset.path) return;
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




