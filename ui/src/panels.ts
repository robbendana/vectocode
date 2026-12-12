import { esc, icon, fmtTokens, $ } from "./dom";
import { state, emit, on, persist, toast, activeThread, activeProject, type RpTab } from "./state";
import { get, post, del, q, tryGet, ApiError, wsUrl } from "./api";
import { acts } from "./actions";
import { loadWork, refreshThread, loadThreads, loadWorktrees, loadArtifacts } from "./data";
import { confirmBox, askText } from "./overlays";
import { focusGuard } from "./guard";
import { sdata, readKey, effectiveByKey } from "./settings-store";
import { runInput } from "./composer";
import type { TriageItem, Lease, HivePost, DiffFile, Checkpoint, ContextInfo, Bucket } from "./types";
import { ox, paneOutputs, initOutputs, loadSessions, fmtBytes } from "./outputs";
import { inlineBlock, rv, loadComments } from "./review";
import { renderMarkdownHtml } from "./markdown";
import { paneBrowser, notifyBrowserResize, openInBrowserTab, openPcScreenInspect, normalizeBrowserUrl } from "./browser-pane";
import { projectGithubStripHtml } from "./github";

const TABS: { id: RpTab; label: string }[] = [
  { id: "work", label: "Work" },
  { id: "files", label: "Files" },
  { id: "changes", label: "Changes" },
  { id: "browser", label: "Browser" },
  { id: "context", label: "Context" },
  { id: "outputs", label: "Outputs" },
];
const PROVIDER: Record<string, string> = { claude: "Claude", agy: "Antigravity", antigravity: "Antigravity", codex: "Codex", local: "Local model", ollama: "Local model" };

let leases: Lease[] = [];
let posts: HivePost[] = [];
let hiveLaunchOpen = false;
let hiveGoal = "";
let hiveWorkers: { name: string; provider: string; folder: string }[] = [{ name: "helper-1", provider: "claude", folder: "src" }];
let hiveErr = "";
let hiveBusy = false;
let diff: { files: DiffFile[] } | null = null;
let checkpoints: Checkpoint[] = [];
let setupOut: { command: string; exitCode: number; output: string }[] | null = null;
let ctx: ContextInfo | null = null;
let fileOpen = new Set<string>();
let fileKids = new Map<string, any[]>();
let fileView: { path: string; wt: string; text: string; note?: string; media?: any } | null = null;
let fileMode: "reader" | "source" = "reader";
let diffError = "";
let rpLauncherOpen = false;
let rpLaunchQuery = "";
const isMdPath = (p: string) => /\.(md|markdown|mdx)$/i.test(p);
const MEDIA_EXT = /\.(mp4|mov|mkv|webm|avi|mp3|wav|m4a|flac|ogg|pdf|png|jpe?g|gif|webp|svg|docx?|pptx?|xlsx?)$/i;

const body = () => document.getElementById("rp-body")!;

function renderTabs(): void {
  const host = document.getElementById("rp-tabs");
  if (!host) return;
  const needs = state.triage.filter((t) => t.bucket === "Needs OK").length;
  host.innerHTML = TABS.map((t) => `<button class="rp-tab ${!rpLauncherOpen && state.rpTab === t.id ? "on" : ""}" role="tab" aria-selected="${!rpLauncherOpen && state.rpTab === t.id}" data-act="rp-tab" data-tab="${t.id}">${t.label}${t.id === "work" && needs ? `<span class="ct">${needs}</span>` : ""}</button>`).join("") +
    `<button class="wb-btn rp-plus ${rpLauncherOpen ? "on" : ""}" data-testid="rp-launcher-btn" data-act="rp-launcher" aria-pressed="${rpLauncherOpen}" title="Open a tool, file, or webpage" aria-label="Open a tool, file, or webpage">${icon("plus", 13)}</button>` +
    `<span style="margin-left:auto;display:inline-flex;align-items:center;gap:2px;flex-shrink:0">
      <button class="wb-btn" data-testid="rp-expand" data-act="toggle-rp-expand" aria-pressed="${state.rpExpanded}" title="${state.rpExpanded ? "Exit full screen" : "Open full screen"}" aria-label="${state.rpExpanded ? "Exit full screen" : "Open full screen"}">${icon(state.rpExpanded ? "collapse" : "expand", 13)}</button>
      <button class="wb-btn m-only" data-act="close-rp" aria-label="Close panel">${icon("x")}</button>
    </span>`;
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
  { id: "pc", ic: "monitor", label: "Inspect PC screen", sub: "See your monitor and open apps", act: "rp-launch-pc" },
  { id: "work", ic: "hive", label: "Helpers & Work", sub: "Approvals, active folders, and team tasks", act: "rp-launch-tab", arg: "work" },
  { id: "outputs", ic: "layers", label: "Previews & Docs", sub: "Review pages, docs, and pinned notes", act: "rp-launch-tab", arg: "outputs" },
  { id: "context", ic: "arch", label: "Chat memory & context", sub: "See chat memory and clean up older turns", act: "rp-launch-tab", arg: "context" },
  { id: "extensions", ic: "grid", label: "Extensions & Tools", sub: "Extra tools, playbooks, and house rules", act: "rp-launch-ext" },
];

function launcherListHtml(qv: string): string {
  const qLower = qv.trim().toLowerCase();
  const match = (s: string) => !qLower || s.toLowerCase().includes(qLower);
  const urlRow = isUrlLike(qv)
    ? `<div class="rp-launch-sec">Open webpage</div><div class="rp-launch-list"><button type="button" class="rp-launch-item" data-act="rp-launch-url" data-url="${esc(qv.trim())}">${icon("globe", 14)}<span class="ell">Open ${esc(qv.trim())} in Built-in Browser</span></button></div>`
    : "";
  const tools = LAUNCHER_TOOLS.filter((t) => match(t.label + " " + t.sub));
  const recentArts = state.artifacts.filter((a) => match(a.title + " " + a.kind)).slice(0, 5);
  const activeHelpers = state.triage.filter((t) => (t.bucket === "Active" || t.bucket === "Needs OK") && match(t.title + " " + (t.summary ?? ""))).slice(0, 5);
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
      rpLauncherOpen = false;
      renderRight();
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
  const paneKey = `${state.transcriptViewer ? "tv" : rpLauncherOpen ? "launcher" : state.rpTab}:${state.projectId ?? ""}:${state.threadId ?? ""}`;
  const prevScroll = b.querySelector<HTMLElement>(".rp-scroll");
  const keep = paneKey === lastPaneKey && prevScroll ? prevScroll.scrollTop : 0;
  lastPaneKey = paneKey;
  if (state.transcriptViewer) paneTranscript(b);
  else if (rpLauncherOpen) paneLauncher(b);
  else {
    const panes: Record<RpTab, (el: HTMLElement) => void> = {
      work: paneWork, files: paneFiles, changes: paneChanges, browser: paneBrowser, context: paneContext, outputs: paneOutputs,
    };
    (panes[state.rpTab] ?? paneWork)(b);
  }
  const nextScroll = b.querySelector<HTMLElement>(".rp-scroll");
  if (nextScroll) nextScroll.scrollTop = keep;
}

const empty = (t: string) => `<div class="empty-note">${esc(t)}</div>`;

// ---------------- Work ----------------
const BUCKET_LABEL: Record<Bucket, string> = {
  "Needs OK": "Needs your OK",
  Active: "Working now",
  "Ready to Ship": "Ready to finish",
};
function card(it: TriageItem): string {
  const needs = it.bucket === "Needs OK";
  const act = needs || it.bucket === "Ready to Ship"
    ? `<div class="wc-act"><button class="btn-sec btn-sm ${needs ? "btn-ok" : ""}" data-act="tri-act" data-id="${esc(it.id)}" data-action="approve">${it.bucket === "Ready to Ship" ? "Approve & finish" : "Approve & apply"}</button><button class="btn-sec btn-sm" data-act="tri-act" data-id="${esc(it.id)}" data-action="request_changes">Ask for changes</button><button class="btn-ghost btn-sm btn-danger" data-act="tri-act" data-id="${esc(it.id)}" data-action="reject">Reject</button></div>` : "";
  const wtLabel = it.worktree && it.worktree !== "main" ? `Safe copy: ${it.worktree}` : it.worktree;
  return `<div class="work-card ${needs ? "needs" : ""}"><div class="wc-t">${esc(it.title)}</div>${it.summary ? `<div class="wc-s">${esc(it.summary)}</div>` : ""}
    <div class="wc-badges">${it.provider ? `<span class="badge blue">${esc(PROVIDER[it.provider] ?? it.provider)}</span>` : ""}${wtLabel ? `<span class="badge">${icon("branch", 10)}${esc(wtLabel)}</span>` : ""}</div>${act}</div>`;
}
function paneWork(b: HTMLElement): void {
  const groups: Bucket[] = ["Needs OK", "Active", "Ready to Ship"];
  const sys = state.sys;
  const cap = sys?.ramHeavyBuildCap ?? 0, used = sys?.activeHeavyBuilds ?? 0;
  b.innerHTML = `<div class="rp-scroll">
    ${groups.map((g) => { const items = state.triage.filter((t) => t.bucket === g); return `<div class="wk-bucket"><div class="rp-sec-label ${g === "Needs OK" ? "needs" : ""}"><span>${BUCKET_LABEL[g]}</span><span class="n">${items.length}</span></div>${items.map(card).join("") || empty(g === "Needs OK" ? "Nothing is waiting for your OK." : g === "Active" ? "No helpers are working right now." : "Nothing is ready to finish yet.")}</div>`; }).join("")}
    <div class="wk-sec">
      <button class="btn-ghost btn-sm wk-launch-btn" data-testid="hive-launch-toggle" data-act="toggle-hive-launch" aria-expanded="${hiveLaunchOpen}">${hiveLaunchOpen ? "Hide team task form" : "+ Start a team task"}</button>
      ${hiveLaunchOpen ? `<div class="rp-sec" data-testid="hive-launch-card" style="margin-top:8px"><div class="ctx-h"><span>Start a team task</span><button class="btn-ghost btn-sm" data-act="hive-add-worker" style="height:24px;padding:0 8px">+ Helper</button></div>
        <input class="field" id="hive-goal" data-testid="hive-goal" placeholder="What should the team work on?" aria-label="Team goal" value="${esc(hiveGoal)}">
        <div class="hw-list">${hiveWorkers.map((w, i) => `<div class="hw-row">
          <input class="field mono" data-hw="name" data-i="${i}" placeholder="helper-${i + 1}" aria-label="Helper name" value="${esc(w.name)}">
          <select class="field" data-hw="provider" data-i="${i}" aria-label="Helper AI provider">${["claude", "agy", "codex", "local"].map((p) => `<option value="${p}" ${w.provider === p ? "selected" : ""}>${esc(PROVIDER[p] ?? p)}</option>`).join("")}</select>
          <input class="field mono" data-hw="folder" data-i="${i}" placeholder="Folder (e.g. docs)" aria-label="Assigned folder" value="${esc(w.folder)}">
          ${hiveWorkers.length > 1 ? `<button class="x-btn" style="width:26px;height:28px" data-act="hive-rm-worker" data-i="${i}" aria-label="Remove helper">${icon("x", 12)}</button>` : ""}
        </div>`).join("")}</div>
        ${hiveErr ? `<div class="wc-s" data-testid="hive-launch-err" style="color:var(--red)">${esc(hiveErr)}</div>` : ""}
        <div class="btn-row"><button class="btn-cta btn-sm" data-testid="launch-vectohive" data-act="hive-launch" ${hiveBusy ? "disabled" : ""}>Launch team</button></div></div>` : ""}
    </div>
    <details class="wk-sec" ${leases.length ? "open" : ""}>
      <summary class="wk-sum"><span>Active folders</span><span class="n mono">${leases.length}</span></summary>
      <div class="wk-body">${leases.map((l) => `<div class="ctx-kv"><span class="k ell">${esc(l.owner)} · <span class="mono">${esc(l.pathPrefix)}</span></span><button class="x-btn" style="width:24px;height:24px" data-act="release-lease" data-id="${esc(l.id)}" aria-label="Release folder for ${esc(l.owner)}" title="Release folder">${icon("x", 12)}</button></div>`).join("") || empty("Each helper gets its own folder so nothing gets overwritten.")}</div>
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
  const key = `${wt}:${path}`;
  try {
    const r = await get<{ entries: any[] }>(`/api/projects/${pid}/files${q({ worktree: wt, path })}`);
    if (state.projectId !== pid) return;
    fileKids.set(key, r.entries);
  } catch {
    if (state.projectId !== pid) return;
    fileKids.set(key, []);
  }
  renderPane();
}
function treeLevel(wt: string, path: string): string {
  const kids = fileKids.get(`${wt}:${path}`);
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
    ${fileView ? viewerHtml() : empty("Click any file above to read it here. Select text to leave a note.")}</div>`;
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
  const url = m.streamUrl as string;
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
    <div class="ctx-h"><span class="ell">${esc(m.name)}</span><span class="badge green" title="VectoCode reads this straight from disk">No size limit</span></div>
    ${player}
    <div class="ctx-kv"><span class="k">Type</span><span class="v">${esc(m.kind)} · ${esc(m.mime)}</span></div>
    <div class="ctx-kv"><span class="k">Size</span><span class="v">${fmtBytes(m.sizeBytes)}</span></div>
    <div class="wc-s">${esc(m.providerRoutingNote ?? "")}</div>
    <div class="btn-row">
      ${isPdf ? `<button class="btn-sec btn-sm" data-act="toggle-rp-expand">${icon(state.rpExpanded ? "collapse" : "expand", 12)} ${state.rpExpanded ? "Exit full screen" : "Open full screen"}</button>` : `<button class="btn-sec btn-sm" data-testid="media-extract" data-act="media-extract" data-path="${esc(m.path)}">Extract Keyframes</button>`}
      <button class="btn-sec btn-sm" data-act="attach-media" data-path="${esc(m.path)}">Attach to chat</button>
    </div>
    ${extractHtml(m.path)}
  </div>`;
}
function viewerHtml(): string {
  const v = fileView!;
  if (v.media) return mediaCard(v.media);
  const md = !v.note && isMdPath(v.path);
  const lines = (v.note ?? v.text).split("\n");
  const sel = v.note ? "" : `data-sel="file" data-path="${esc(v.path)}"`;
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
        <button class="btn-ghost btn-sm" style="height:22px;padding:0 6px" data-act="cmt-open" data-kind="file_selection" data-path="${esc(v.path)}">Comment</button>
      </span>
    </div>
    ${bodyHtml}
    <div class="icmts">${v.note ? "" : inlineBlock("file_selection", v.path)}</div>
  </div>`;
}

// ---------------- Changes ----------------
async function loadDiff(): Promise<void> {
  const pid = state.projectId;
  const wt = state.worktree;
  if (!pid) {
    diff = null; diffError = ""; checkpoints = []; setupOut = null;
    if (state.rpTab === "changes") renderPane();
    return;
  }
  diffError = "";
  try {
    const d = await get(`/api/projects/${pid}/diff${q({ worktree: wt })}`);
    if (state.projectId !== pid || state.worktree !== wt) return;
    diff = d;
  } catch (e) {
    if (state.projectId !== pid || state.worktree !== wt) return;
    diff = null;
    diffError = e instanceof ApiError && e.status === 0 ? "Changes appear when the engine is running." : (e as Error).message;
  }
  try {
    const ck = (await get<{ checkpoints: Checkpoint[] }>(`/api/projects/${pid}/checkpoints${q({ worktree: wt })}`)).checkpoints;
    if (state.projectId !== pid || state.worktree !== wt) return;
    checkpoints = ck;
  } catch {
    if (state.projectId !== pid || state.worktree !== wt) return;
    checkpoints = [];
  }
  if (state.rpTab === "changes") renderPane();
}
function hunkRange(h: string): string {
  const m = /\+(\d+)(?:,(\d+))?/.exec(h); if (!m) return "Changed section";
  const s = Number(m[1]), n = Number(m[2] ?? 1); return n > 1 ? `Changed section · Lines ${s}–${s + n - 1}` : `Changed section · Line ${s}`;
}
function paneChanges(b: HTMLElement): void {
  const uh = state.underHood;
  const g = (id: string, plain: string, real: string) => `<button class="btn-sec" data-act="git" data-id="${id}">${plain}${uh ? `<small>${real}</small>` : ""}</button>`;
  const files = diff?.files ?? [];
  b.innerHTML = `<div class="rp-scroll">
    ${projectGithubStripHtml()}
    <div class="rp-sec-label"><span>Changes, in plain English</span><span class="seg" role="group"><button class="${uh ? "" : "on"}" data-act="hood" data-v="0">Plain</button><button class="${uh ? "on" : ""}" data-act="hood" data-v="1" aria-label="Under the hood">Under the hood</button></span></div>
    <div class="git-btns">${g("try", "Try a change", "git worktree add")}${g("save", "Save a checkpoint", "refs/vectocode/checkpoints")}${g("see", "Review changes", "git diff --no-ext-diff")}${g("live", "Send live", "git push")}${g("undo", "Undo safely", "rewind to checkpoint ref")}<button class="btn-sec" data-act="git" data-id="setup">Run setup script${uh ? "<small>Setup hooks + env</small>" : ""}</button></div>
    ${files.length ? `<div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost btn-sm" data-act="copy-changes-summary">${icon("copy", 12)} Copy summary</button></div>` : ""}
    ${checkpoints.length ? `<div class="btn-row"><select class="field" id="ckpt-sel" aria-label="Checkpoint" style="flex:1">${checkpoints.map((c) => `<option value="${esc(c.id)}">${esc(c.message || c.id)}${uh ? " · " + esc(c.sha ?? "") : ""}</option>`).join("")}</select></div>` : ""}
    ${setupOut ? `<div class="viewer"><div class="viewer-h"><span>Setup script</span></div><pre>${esc(setupOut.map((r) => `$ ${r.command}\n${r.output}\n[exit ${r.exitCode}]`).join("\n"))}</pre></div>` : ""}
    ${files.length ? files.map((f) => `<details class="diff-file df-file" open><summary class="df-head" style="cursor:pointer;list-style:none"><span style="display:inline-flex;align-items:center;gap:6px;min-width:0">${icon("chev", 11, "diff-chev")}<span class="mono ell">${esc(f.path)}</span></span><span class="rf-stat"><span class="rf-plus">+${f.added}</span><span class="rf-minus">-${f.removed}</span></span></summary>
      ${f.hunks.map((h) => { const lines = h.patch.split("\n"); const body = lines.slice(lines[0]?.startsWith("@@") ? 1 : 0); return `<div class="hunk"><div class="hunk-h"><span class="ell">${uh ? esc(h.header) : esc(hunkRange(h.header))}${h.staged ? " · kept" : ""}</span><span class="acts"><button data-act="cmt-open" data-kind="diff_hunk" data-path="${esc(f.path)}" data-hunk="${esc(h.id)}" aria-label="Comment on this changed section">Comment</button><button data-act="hunk" data-op="stage" data-path="${esc(f.path)}" data-id="${esc(h.id)}">Keep section</button><button data-act="hunk" data-op="revert" data-path="${esc(f.path)}" data-id="${esc(h.id)}">Undo section</button></span></div>
        <div class="df-code" data-sel="diff" data-path="${esc(f.path)}" data-hunk="${esc(h.id)}">${body.map((l, i) => `<span class="dl ${l.startsWith("+") ? "add" : l.startsWith("-") ? "del" : "ctx"}" data-act="line-click" data-kind="diff_hunk" data-path="${esc(f.path)}" data-hunk="${esc(h.id)}" data-line="${i + 1}">${esc(l) || " "}</span>`).join("")}</div><div class="icmts">${inlineBlock("diff_hunk", f.path, h.id)}</div></div>`; }).join("")}</details>`).join("")
      : empty(diffError || (state.projectId ? "No changes yet in this folder." : "Pick a project folder to see changes."))}
  </div>`;
}

// ---------------- Context ----------------
async function loadContext(): Promise<void> {
  const t = activeThread();
  ctx = t ? await tryGet<ContextInfo | null>(`/api/threads/${t.id}/context`, null) : null;
  if (state.rpTab === "context") renderPane();
}
const masked = (k: string, v: string) => (/key|token|secret|pass/i.test(k) ? "••••••" : v);
function paneContext(b: HTMLElement): void {
  const t = activeThread();
  const perms = (k: string) => (effectiveByKey(`permissions.${k}`) ?? []) as string[];
  const deny = perms("deny"), ask = perms("ask"), allow = perms("allow");
  if (!t || !ctx) {
    b.innerHTML = `<div class="rp-scroll">${empty(t ? "Chat memory details appear when the engine is running." : "Open or start a chat to see live chat memory.")}
      <div class="rp-sec"><div class="ctx-h"><span>Safety Shield</span><span class="badge">${esc(state.shield)}</span></div><div class="ctx-kv"><span class="k">Always ask</span><span class="v">${ask.length}</span></div><div class="ctx-kv"><span class="k">Allowed</span><span class="v">${allow.length}</span></div><div class="ctx-kv"><span class="k">Blocked</span><span class="v">${deny.length}</span></div></div></div>`;
    return;
  }
  const bd = ctx.breakdown ?? { rulesTokens: 0, memoryTokens: 0, filesTokens: 0, toolsTokens: 0, chatTokens: 0 };
  const parts: [string, number, string][] = [["Rules", bd.rulesTokens, "#4f86f7"], ["Memory", bd.memoryTokens, "#46b879"], ["Files", bd.filesTokens, "#e8a54b"], ["Tools", bd.toolsTokens, "#8b93a7"], ["Chat", bd.chatTokens, "#d6d8de"]];
  const total = ctx.tokenCount || 1, budget = ctx.tokenBudget || 1;
  const ceil = ctx.autoCompact?.effectiveCeilingTokens ?? Math.round(budget * 0.8);
  const envRows = (ctx.envVars ?? []).map((v) => {
    const layers = (["global", "project", "local"] as const).filter((s) => { const e = readKey(sdata.layers[s], "env") as Record<string, unknown> | undefined; return e && v.key in e; });
    return `<div class="ctx-kv"><span class="k mono ell">${esc(v.key)}</span><span class="v">${esc(masked(v.key, v.value))} ${(layers.length ? layers : [v.layer]).map((l) => `<span class="prec ${l === v.layer ? l : "dim"}" title="${l === v.layer ? "Active setting" : "Overridden"}">${esc(l)}</span>`).join("")}</span></div>`;
  }).join("");
  b.innerHTML = `<div class="rp-scroll">
    <div class="rp-sec" style="border-top:0;padding-top:0"><div class="ctx-h"><span>Chat memory${ctx.model || t.model ? ` · <span class="mono" style="font-weight:400;color:var(--text-3)">${esc(ctx.model || t.model)}</span>` : ""}</span><span class="mono" style="color:var(--text-3)">${fmtTokens(ctx.tokenCount)} / ${fmtTokens(budget)}</span></div>
      <div class="seg-bar">${parts.map(([n, v, c]) => `<i title="${n}" style="width:${(v / budget) * 100}%;background:${c}"></i>`).join("")}</div>
      ${parts.map(([n, v, c]) => `<div class="ctx-kv"><span class="k"><span class="dot6" style="background:${c};margin-right:6px"></span>${n}</span><span class="v">${fmtTokens(v)}</span></div>`).join("")}</div>
    <div class="rp-sec"><div class="ctx-h"><span>Automatic memory cleanup</span><span class="badge ${ctx.autoCompact?.enabled === false ? "dim" : "green"}">${ctx.autoCompact?.enabled === false ? "off" : "on"}</span></div>
      <div class="ctx-meter"><i style="width:${Math.min(100, (ctx.tokenCount / budget) * 100)}%"></i><u style="left:${Math.min(99, (ceil / budget) * 100)}%"></u></div>
      <div class="wc-s">Automatically summarizes older messages at ${Math.round((ceil / budget) * 100)}% full. Your plan, rules, and approvals are always kept.</div>
      <div class="btn-row"><input class="field" id="compact-focus" placeholder="Anything to keep word-for-word (optional)" aria-label="Keep word-for-word" style="flex:1"><button class="btn-cta btn-sm" data-act="compact-now">Clean up chat memory</button></div></div>
    <div class="rp-sec"><div class="ctx-h"><span>Active rules</span></div>${(ctx.loadedRules ?? []).map((r) => `<div class="ctx-kv"><span class="k mono">${esc(r)}</span><span class="v" style="color:var(--green)">active</span></div>`).join("") || empty("No custom rule files active.")}</div>
    <div class="rp-sec"><div class="ctx-h"><span>Folder variables</span><span class="mono" style="color:var(--text-3)">${esc(ctx.activeWorktree && ctx.activeWorktree !== "main" ? `Safe copy: ${ctx.activeWorktree}` : "Main folder")}</span></div>${envRows || empty("No custom variables set.")}<div class="wc-s">Just on this PC overrides This project, which overrides All projects.</div></div>
    <div class="rp-sec"><div class="ctx-h"><span>Safety Shield</span><span class="badge vecto">${esc(ctx.shieldMode ?? state.shield)}</span></div><div class="ctx-kv"><span class="k">Always ask</span><span class="v">${ask.length}</span></div><div class="ctx-kv"><span class="k">Allowed</span><span class="v">${allow.length}</span></div><div class="ctx-kv"><span class="k">Blocked</span><span class="v">${deny.length}</span></div>${deny.slice(0, 3).map((d) => `<div class="wc-s mono ell">${esc(d)}</div>`).join("")}</div>
  </div>`;
  void total;
}
export async function compactNow(focus = ""): Promise<void> {
  const t = activeThread(); if (!t) { toast("Open a chat first.", true); return; }
  try {
    const r = await post<any>(`/api/threads/${t.id}/compact`, { focus: focus || undefined, reason: "manual" });
    toast(`Chat memory cleaned up (${fmtTokens(r.compaction?.beforeTokens ?? 0)} to ${fmtTokens(r.compaction?.afterTokens ?? 0)}).`);
    await loadThreads(); await refreshThread(t.id); await loadContext();
  } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Cleaning up chat memory needs the engine, which is not running." : (e as Error).message, true); }
}


// ---------------- Terminal ----------------
let term: any = null, fit: any = null, tws: WebSocket | null = null;
async function openTerminal(): Promise<void> {
  const host = document.getElementById("term-body")!;
  if (term) { fit?.fit(); return; }
  const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit")]);
  try { await document.fonts.load('12px "Geist Mono Variable"'); await document.fonts.ready; } catch { /* fall back to the system mono font */ }
  term = new Terminal({ fontFamily: '"Geist Mono Variable", ui-monospace, Consolas, monospace', fontSize: 12, cursorBlink: true, theme: { background: "#070809", foreground: "#c9ccd3", cursor: "#e8a54b", selectionBackground: "#2b2f3a" }, convertEol: true });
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
    if (m.type === "output") term.write(m.data); else if (m.type === "exit") term.writeln(`\r\n\x1b[90m[process exited ${m.code}]\x1b[0m`); else if (m.type === "error") term.writeln(`\r\n\x1b[31m${m.message}\x1b[0m`);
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
  on("project-reset", () => {
    fileView = null; fileOpen.clear(); fileKids.clear(); extractOut = null;
    diff = null; diffError = ""; checkpoints = []; setupOut = null;
    ctx = null; leases = []; posts = [];
    reconnectTermIfOpen();
  });
  on("worktree-reset", () => {
    fileView = null; fileOpen.clear(); fileKids.clear(); extractOut = null;
    diff = null; diffError = ""; checkpoints = []; setupOut = null;
    reconnectTermIfOpen();
  });
  on("work", () => { if (state.rpTab === "work" && !state.transcriptViewer && !rpLauncherOpen) renderRight(); else renderTabs(); void loadExtras(); });
  on("rp", () => { renderRight(); refreshFor(state.rpTab); });
  on("nav", () => { renderRight(); refreshFor(state.rpTab); });
  on("files", () => {
    fileKids.clear();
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
  on("context", () => void loadContext());
  on("outputs", () => { if (state.rpTab === "outputs" && !state.transcriptViewer && !rpLauncherOpen) renderPane(); });
  on("review", () => { if (state.rpTab === "changes" || state.rpTab === "files") renderPane(); });
  on("inline", () => { renderPane(); setTimeout(() => document.getElementById("inline-text")?.focus(), 20); });
  initOutputs();
  on("thread", () => { if (state.rpTab === "context") void loadContext(); });
  acts["rp-tab"] = (b) => { rpLauncherOpen = false; state.transcriptViewer = null; state.rpTab = b.dataset.tab as RpTab; persist(); emit("rp"); if (state.rpTab === "browser") requestAnimationFrame(() => notifyBrowserResize()); };
  acts["rp-launcher"] = () => {
    rpLauncherOpen = !rpLauncherOpen;
    state.transcriptViewer = null;
    if (rpLauncherOpen) rpLaunchQuery = "";
    renderRight();
    if (rpLauncherOpen) setTimeout(() => document.getElementById("rp-launch-q")?.focus(), 20);
  };
  acts["rp-launch-tab"] = (b) => {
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
  acts["tri-act"] = async (b) => {
    if (focusGuard()) return;
    const action = b.dataset.action!, id = b.dataset.id!;
    let note = "";
    if (action === "request_changes") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Send back" }); if (!n) return; note = n; }
    try { await post(`/api/work/triage/${id}/action`, { action, note }); toast(action === "approve" ? "Approved." : action === "reject" ? "Rejected." : "Sent back with your note."); await loadWork(); await loadThreads(); }
    catch (e) { toast((e as Error).message, true); }
  };
  acts["release-lease"] = async (b) => { try { await del(`/api/hive/leases/${b.dataset.id}`); await loadExtras(); } catch (e) { toast((e as Error).message, true); } };
  acts["hive-post"] = async () => {
    const i = $<HTMLInputElement>("#hive-in"); const v = i?.value.trim(); if (!v || !state.projectId) { if (!state.projectId) toast("Add a project first.", true); return; }
    try { await post("/api/hive/posts", { projectId: state.projectId, author: "you", body: v }); await loadExtras(); } catch (e) { toast((e as Error).message, true); }
  };
  acts["toggle-hive-launch"] = () => { hiveLaunchOpen = !hiveLaunchOpen; renderPane(); };
  acts["hive-add-worker"] = () => {
    hiveWorkers.push({ name: `helper-${hiveWorkers.length + 1}`, provider: "agy", folder: `docs` });
    hiveErr = ""; renderPane();
  };
  acts["hive-rm-worker"] = (b) => {
    const i = Number(b.dataset.i); if (hiveWorkers.length > 1) hiveWorkers.splice(i, 1);
    hiveErr = ""; renderPane();
  };
  acts["hive-launch"] = async () => {
    if (!state.projectId) { toast("Pick a project folder first.", true); return; }
    const workers = hiveWorkers.map((w) => ({ name: w.name.trim(), provider: w.provider, folder: w.folder.trim() })).filter((w) => w.name && w.folder);
    const goal = hiveGoal.trim() || "Team task";
    if (!workers.length) { hiveErr = "Add at least one helper with a name and folder."; renderPane(); return; }
    hiveBusy = true; hiveErr = ""; renderPane();
    try {
      await post("/api/hive/runs", { projectId: state.projectId, threadId: state.threadId ?? undefined, goal, workers });
      toast("Team started.");
      hiveGoal = "";
      await Promise.all([loadWork(), loadExtras()]);
    } catch (e) {
      hiveErr = e instanceof ApiError && e.status === 0 ? "The engine is not running." : (e as Error).message;
      toast(hiveErr, true);
    } finally {
      hiveBusy = false; renderPane();
    }
  };
  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.id === "hive-goal") hiveGoal = t.value;
    else if (t.dataset?.hw) { const w = hiveWorkers[Number(t.dataset.i)]; if (w) (w as any)[t.dataset.hw] = t.value; }
  });
  document.addEventListener("change", (e) => {
    const t = e.target as HTMLSelectElement;
    if (t.dataset?.hw) { const w = hiveWorkers[Number(t.dataset.i)]; if (w) (w as any)[t.dataset.hw] = t.value; }
  });
  acts["tree-dir"] = (b) => { const k = `${b.dataset.wt}:${b.dataset.path}`; if (fileOpen.has(k)) fileOpen.delete(k); else { fileOpen.add(k); if (!fileKids.has(k)) void loadDir(b.dataset.wt!, b.dataset.path!); } renderPane(); };
  acts["tree-file"] = async (b) => {
    const wt = b.dataset.wt!, path = b.dataset.path!;
    fileMode = "reader";
    if (MEDIA_EXT.test(path)) {
      try { const m = await post<any>("/api/media/inspect", { projectId: state.projectId, worktree: wt, path }); fileView = { path, wt, text: "", media: m }; }
      catch (e) { fileView = { path, wt, text: "", note: e instanceof ApiError && e.status === 403 ? "This file is protected, so VectoCode will not show it." : (e as Error).message }; }
      renderPane(); return;
    }
    try { const r = await get<any>(`/api/projects/${state.projectId}/file-content${q({ worktree: wt, path })}`); fileView = { path, wt, text: r.binary ? "(binary file)" : r.content, note: r.redacted ? r.content : undefined }; }
    catch (e) { fileView = { path, wt, text: "", note: e instanceof ApiError && e.status === 403 ? "This file is protected, so VectoCode will not show it." : (e as Error).message }; }
    renderPane();
  };
  acts["hood"] = (b) => { state.underHood = b.dataset.v === "1"; persist(); renderPane(); };
  acts["copy-changes-summary"] = async () => {
    const files = diff?.files ?? [];
    if (!files.length) { toast("No changes to summarize yet."); return; }
    const lines = files.map((f) => `- ${f.path} (+${f.added} / -${f.removed})`);
    const txt = `Changed files (${files.length}):\n${lines.join("\n")}`;
    try { await navigator.clipboard.writeText(txt); toast("Changes summary copied."); } catch { toast("Could not copy summary.", true); }
  };
  acts["hunk"] = async (b) => {
    const op = b.dataset.op!, path = b.dataset.path!; const f = diff?.files.find((x) => x.path === path); const h = f?.hunks.find((x) => x.id === b.dataset.id); if (!h) return;
    if (op === "revert" && !(await confirmBox("Undo this changed section?", "This discards this part of the change in your project folder. Save a checkpoint first if you might want it back.", "Undo section"))) return;
    try { await post(`/api/projects/${state.projectId}/diff/${op}-hunk`, { worktree: state.worktree, path, patch: h.patch }); toast(op === "stage" ? "Changed section kept." : "Changed section undone."); await loadDiff(); } catch (e) { toast((e as Error).message, true); }
  };
  acts["git"] = async (b) => {
    const id = b.dataset.id!; const pid = state.projectId;
    if (!pid) { toast("Add a project first.", true); return; }
    try {
      if (id === "see") { await loadDiff(); }
      else if (id === "try") { const n = await askText("Try a change", "Name for the safe copy, for example fix-login", { okLabel: "Create safe copy" }); if (!n) return; await post(`/api/projects/${pid}/worktrees`, { name: n, baseBranch: activeProject()?.defaultBranch ?? "main", runSetup: true }); state.worktree = n; await loadWorktrees(); toast(`Safe copy "${n}" is ready.`); }
      else if (id === "save") { const m = await askText("Save a checkpoint", "What is this checkpoint?", { value: "Checkpoint", okLabel: "Save" }); if (!m) return; await post(`/api/projects/${pid}/checkpoints`, { worktree: state.worktree, threadId: state.threadId, message: m }); toast("Checkpoint saved."); await loadDiff(); }
      else if (id === "undo") { const sel = $<HTMLSelectElement>("#ckpt-sel")?.value || checkpoints[0]?.id; if (!sel) { toast("There is no checkpoint to go back to yet.", true); return; } if (!(await confirmBox("Undo safely?", "Your files go back to the selected checkpoint. Newer work is kept in Git history so it can be found again.", "Undo safely"))) return; await post(`/api/projects/${pid}/rewind`, { worktree: state.worktree, checkpointId: sel }); toast("Went back to the checkpoint."); await loadDiff(); }
      else if (id === "live") { if (!(await confirmBox("Send live?", "This pushes your current branch to its remote. Your Shield still decides whether it asks first.", "Send live"))) return; await runInput("!git push"); }
      else if (id === "setup") { const r = await post<any>(`/api/projects/${pid}/setup-scripts/run`, { worktree: state.worktree }); setupOut = r.results ?? []; renderPane(); }
    } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "That needs the engine, which is not running." : (e as Error).message, true); }
  };
  acts["compact-now"] = () => void compactNow($<HTMLInputElement>("#compact-focus")?.value.trim() ?? "");
  acts["media-extract"] = async (b) => {
    const path = b.dataset.path!; extractOut = { path, busy: true }; renderPane();
    try { const d = await post<any>("/api/media/extract", { projectId: state.projectId, worktree: fileView?.wt ?? state.worktree, path, maxFrames: 4 }); extractOut = { path, data: d }; }
    catch (e) { extractOut = { path, error: e instanceof ApiError && e.status === 403 ? "This file is protected, so VectoCode will not read it." : e instanceof ApiError && e.status === 0 ? "Extracting needs the engine, which is not running." : (e as Error).message }; }
    renderPane();
  };
  acts["attach-media"] = (b) => { const p = b.dataset.path!; if (!state.chips.some((c) => c.value === "@" + p)) state.chips.push({ kind: "file", label: p, value: "@" + p }); emit("composer"); toast("Attached. It goes with your next message."); };
  acts["line-click"] = (el, ev) => {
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
  else if (tab === "context") void loadContext();
  else if (tab === "outputs") { void loadArtifacts(); void loadComments(); void loadSessions(); }
}
export function initialPanelLoad(): void { refreshFor(state.rpTab); }




