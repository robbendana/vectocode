import { esc, icon, $ } from "./dom";
import { state, emit, on, persist, toast, activeThread } from "./state";
import { get, post, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import type { Artifact } from "./types";
import { rv, loadComments, createComment, updateComment, removeComment, batchBarHtml, drafts } from "./review";
import { toggleMic, stopMic } from "./mic";
import { focusGuard } from "./guard";
import { askText, closeModal, openNewPreview } from "./overlays";
import { loadArtifacts } from "./data";
import { renderMarkdownHtml } from "./markdown";
import { openInBrowserTab } from "./browser-pane";

type Status = "pending" | "approved" | "changes_requested" | "rejected";
const FILTERS: [string, string][] = [["pending", "Ready to review"], ["approved", "Approved"], ["changes_requested", "Changes requested"], ["rejected", "Rejected"], ["all", "All"]];
const LOGICAL = { desktop: { w: 1280, h: 800 }, phone: { w: 390, h: 780 } };
const SANDBOX = "allow-scripts allow-popups allow-popups-to-escape-sandbox"; // never allow-same-origin

export const ox: {
  filter: string; selId: string | null; mode: "desktop" | "phone"; docMode: "reader" | "source"; pin: boolean; big: boolean; tmp: Artifact | null;
  pop: { id: string | null; x: number; y: number; number: number; body: string; status: string } | null; sessions: any[];
} = { filter: "pending", selId: null, mode: "desktop", docMode: "reader", pin: false, big: false, tmp: null, pop: null, sessions: [] };

const statusOf = (a: Artifact): Status => (a.status as Status) ?? "pending";
export const selected = (): Artifact | null => (ox.tmp && ox.selId === ox.tmp.id ? ox.tmp : state.artifacts.find((a) => a.id === ox.selId) ?? null);
const LABEL: Record<string, string> = { pending: "Ready to review", approved: "Approved", changes_requested: "Changes requested", rejected: "Rejected" };
const BADGE: Record<string, string> = { pending: "vecto", approved: "green", changes_requested: "blue", rejected: "red" };

export function fmtBytes(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(2)} GB`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)} MB`;
  if (n >= 1e3) return `${(n / 1e3).toFixed(0)} KB`;
  return `${n} B`;
}

function rawSrc(a: Artifact): { src?: string; srcdoc?: string } {
  if (a.previewUrl) return { src: a.previewUrl };
  if (state.demo || a.id.startsWith("tmp-")) return { srcdoc: a.content ?? "" };
  return { src: `/api/artifacts/${encodeURIComponent(a.id)}/raw` };
}
const pinsFor = (a: Artifact) => rv.comments.filter((c) => c.targetKind === "artifact_pin" && c.artifactId === a.id && (c.viewport ?? "desktop") === ox.mode);

const isDocArt = (a: Artifact): boolean =>
  ["markdown", "doc", "spec"].includes((a.kind || "").toLowerCase()) || /\.(md|markdown|mdx)$/i.test(a.path || "");

export function stageHtml(a: Artifact): string {
  const pinnable = a.kind === "html" || a.kind === "image";
  const docArt = !pinnable && isDocArt(a);
  const L = LOGICAL[ox.mode];
  const leftCtl = pinnable
    ? `<div class="seg" role="group" aria-label="Preview size"><button class="${ox.mode === "desktop" ? "on" : ""}" data-act="stage-mode" data-v="desktop">Desktop</button><button class="${ox.mode === "phone" ? "on" : ""}" data-act="stage-mode" data-v="phone">Phone</button></div>
       <button class="btn-sec btn-sm pin-toggle ${ox.pin ? "on" : ""}" data-testid="drop-pin" data-act="pin-toggle" aria-pressed="${ox.pin}">${icon("pin", 13)}${ox.pin ? "Pinning" : "Drop Pin"}</button>`
    : docArt
      ? `<div class="seg" role="group" aria-label="Document view"><button class="${ox.docMode === "reader" ? "on" : ""}" data-act="doc-mode" data-m="reader">Reader</button><button class="${ox.docMode === "source" ? "on" : ""}" data-act="doc-mode" data-m="source">Source</button></div>`
      : "";
  const tools = `<div class="stage-tools">${leftCtl}
    <span style="flex:1"></span>
    <button class="btn-ghost btn-sm" data-act="copy-art-summary" title="Copy a plain summary of this preview">${icon("copy", 12)} Copy summary</button>
    ${a.previewUrl ? `<button class="btn-sec btn-sm" data-testid="open-in-browser-tab" data-act="open-in-browser" data-url="${esc(a.previewUrl)}" style="display:inline-flex;align-items:center;gap:5px">${icon("globe", 12)}<span>Open in Browser</span></button><button class="btn-sec btn-sm" data-act="open-isolated" title="Open in a separate private browser window">Private window</button>` : ""}
    <button class="x-btn" data-act="stage-big" aria-label="${ox.big ? "Exit full screen" : "Open full screen"}" title="${ox.big ? "Exit full screen" : "Open full screen"}">${icon(ox.big ? "x" : "expand", 13)}</button></div>`;
  let body: string;
  if (pinnable) {
    const r = rawSrc(a);
    const media = a.kind === "image"
      ? `<img class="stage-img" alt="${esc(a.title)}" src="${esc(a.content && /^(data:image\/|https?:)/.test(a.content) ? a.content : `/api/artifacts/${encodeURIComponent(a.id)}/raw`)}" draggable="false">`
      : `<iframe class="stage-frame" title="${esc(a.title)}" sandbox="${SANDBOX}" referrerpolicy="no-referrer" ${r.src ? `src="${esc(r.src)}"` : `srcdoc="${esc(r.srcdoc ?? "")}"`} style="width:${L.w}px;height:${L.h}px" scrolling="no"></iframe>`;
    const pins = pinsFor(a).map((c) => `<button class="pin ${c.status}" data-pin-number="${c.pinNumber ?? ""}" data-act="pin-open" data-id="${esc(c.id)}" style="left:${c.xPct}%;top:${c.yPct}%" aria-label="Pin ${c.pinNumber}">${c.pinNumber ?? ""}</button>`).join("");
    const tmpPin = ox.pop && !ox.pop.id ? `<span class="pin draft" data-pin-number="${ox.pop.number}" style="left:${ox.pop.x}%;top:${ox.pop.y}%">${ox.pop.number}</span>` : "";
    body = `<div class="stage-scroll" data-stage="${esc(a.id)}"><div class="stage-box" data-logical="${L.w}x${L.h}">${media}<div class="pin-layer ${ox.pin ? "on" : ""}" data-act="${ox.pin ? "pin-drop" : ""}" ${ox.pin ? 'role="application" aria-label="Click to drop a numbered pin"' : ""}>${pins}${tmpPin}</div>${popHtml(a)}</div></div>
      <div class="rev-note" style="margin-top:6px">${ox.pin ? "Click the page to drop pin " + (nextNumber(a)) + "." : "Pins stick to what you see in the frame."}</div>`;
  } else if (docArt && ox.docMode === "reader") {
    body = `<div class="doc md-reader" style="white-space:normal;${ox.big ? "max-height:none;" : ""}" data-sel="doc" data-artifact="${esc(a.id)}" data-path="${esc(a.path ?? a.title)}">${renderMarkdownHtml(a.content ?? "") || '<div class="empty-note">Empty document.</div>'}</div><div class="rev-note" style="margin-top:6px">Select any text to comment on it. Pins work on web pages and images.</div>`;
  } else {
    body = `<div class="doc" style="${ox.big ? "max-height:none;" : ""}" data-sel="doc" data-artifact="${esc(a.id)}" data-path="${esc(a.path ?? a.title)}">${esc(a.content ?? "")}</div><div class="rev-note" style="margin-top:6px">Select any text to comment on it. Pins work on web pages and images.</div>`;
  }
  return `<div class="stage-wrap">${tools}${body}</div>`;
}

function nextNumber(a: Artifact): number { return Math.max(0, ...rv.comments.filter((c) => c.artifactId === a.id && c.targetKind === "artifact_pin").map((c) => c.pinNumber ?? 0)) + 1; }

function popHtml(a: Artifact): string {
  const p = ox.pop; if (!p) return "";
  const ro = p.id ? rv.comments.find((c) => c.id === p.id)?.status !== "draft" : false;
  return `<div class="pin-pop" data-testid="pin-popover" style="left:clamp(0px, calc(${p.x}% - 122px), calc(100% - 244px));top:calc(${p.y}% + 18px)" role="dialog" aria-label="Pin ${p.number}">
    <div class="mono" style="font-size:10.5px;color:var(--text-3)">Pin ${p.number} · ${ox.mode}</div>
    ${ro ? `<div class="icmt-b">${esc(p.body)}</div>` : `<textarea class="field" id="pin-text" rows="3" placeholder="What should change here?" aria-label="Pin note">${esc(p.body)}</textarea>`}
    <div class="btn-row">${ro ? "" : `<button class="btn-sec btn-sm mic-btn" data-mic data-act="pin-mic" aria-label="Dictate" aria-pressed="false">${icon("mic", 13)}</button><button class="btn-cta btn-sm" data-act="pin-save">Save draft</button>`}<button class="btn-ghost btn-sm btn-danger" data-act="pin-remove">${p.id ? "Remove" : "Cancel"}</button><button class="btn-ghost btn-sm" data-act="pin-close">Close</button></div></div>`;
}

function decideBar(a: Artifact): string {
  const st = statusOf(a);
  const dec = `<span class="badge ${BADGE[st]}">${LABEL[st]}</span><button class="btn-cta btn-sm btn-ok" data-testid="decide-approve" data-act="decide" data-d="approved">Approve</button><button class="btn-sec btn-sm" data-testid="decide-changes" data-act="decide" data-d="changes_requested">Request Changes</button><button class="btn-ghost btn-sm btn-danger" data-testid="decide-reject" data-act="decide" data-d="rejected">Reject</button>`;
  return `<div class="decide-row">${dec}</div>`;
}
export function footHtml(): string {
  const a = selected();
  const bb = batchBarHtml();
  const dec = a && !a.id.startsWith("tmp-") ? decideBar(a) : "";
  return bb || dec ? `<div class="rp-foot">${bb}${dec}</div>` : "";
}

function cardHtml(a: Artifact): string {
  const st = statusOf(a);
  const stEl = ox.filter === "all"
    ? `<span class="badge ${BADGE[st]}">${LABEL[st]}</span>`
    : `<span class="st-dot ${BADGE[st]}" title="${LABEL[st]}" aria-label="${LABEL[st]}"></span>`;
  return `<button class="art-thumb ${ox.selId === a.id ? "sel" : ""}" data-act="open-art" data-id="${esc(a.id)}" data-status="${st}"><div class="art-preview"><div class="ttl ell">${esc(a.title)}</div><div class="bar g"></div><div class="bar" style="width:52%"></div></div><div class="art-meta"><span class="ell">${esc(a.kind)}${a.version && a.version > 1 ? " v" + a.version : ""}</span>${stEl}</div></button>`;
}

export function paneOutputs(b: HTMLElement): void {
  const arts = state.artifacts;
  const counts: Record<string, number> = { all: arts.length };
  for (const a of arts) counts[statusOf(a)] = (counts[statusOf(a)] ?? 0) + 1;
  const shown = arts.filter((a) => ox.filter === "all" || statusOf(a) === ox.filter);
  const a = selected();
  b.innerHTML = `<div class="rp-scroll">
    <div class="rp-sec-label"><span>Previews &amp; Docs</span><span class="btn-row" style="gap:4px"><button class="btn-ghost btn-sm" data-act="show-changes">Review changes</button><button class="btn-sec btn-sm" data-testid="new-preview" data-act="new-preview">+ New Preview</button></span></div>
    <div class="filter-bar" role="tablist" aria-label="Filter previews and docs">${FILTERS.map(([k, l]) => `<button role="tab" aria-selected="${ox.filter === k}" class="${ox.filter === k ? "on" : ""}" data-act="art-filter" data-v="${k}">${l}${counts[k] ? `<i>${counts[k]}</i>` : ""}</button>`).join("")}</div>
    <div class="art-grid">${shown.map(cardHtml).join("")}</div>
    ${shown.length ? "" : `<div class="empty-note">${arts.length ? "Nothing in this filter." : "Pages, docs, and diagrams your helpers create appear here for your OK."}</div>`}
    <div><div class="rp-sec-label"><span>Preview</span>${a ? `<span class="n ell">${esc(a.title)}</span>` : ""}</div>
      ${a && !ox.big ? stageHtml(a) : a ? `<div class="empty-note">Open in full screen. <button class="btn-ghost btn-sm" data-act="stage-big">Bring it back</button></div>` : `<div class="preview-frame"><div class="preview-empty">Pick an item above, or open a local web page below.</div></div>`}
      <div class="btn-row" style="margin-top:8px"><input class="field" id="prev-url" placeholder="http://localhost:3000" aria-label="Preview address" style="flex:1"><button class="btn-sec btn-sm" data-act="open-url">Open</button></div>
      ${sessionsHtml()}</div></div>${footHtml()}`;
  requestAnimationFrame(() => fitAll(b));
}

function sessionsHtml(): string {
  if (!ox.sessions.length) return "";
  return `<div class="rp-sec" style="margin-top:8px"><div class="ctx-h"><span>Private browser windows</span></div>${ox.sessions.slice(-3).map((s) => `<div class="ctx-kv"><span class="k mono ell">${esc(s.url)}</span><span class="v">${s.dryRun ? "test run" : esc(s.status)}</span></div>`).join("")}</div>`;
}

export function bigHtml(a: Artifact): string {
  const st = statusOf(a);
  return `<div class="page-scroll" style="padding-top:16px"><div class="page-col" style="max-width:1100px"><div class="rev-head"><span style="font-size:15px">${esc(a.title)} <span class="badge ${BADGE[st]}">${LABEL[st]}</span></span><button class="btn-sec btn-sm" data-act="stage-big">Exit full screen</button></div>${stageHtml(a)}<div class="rp-foot static">${batchBarHtml()}${a.id.startsWith("tmp-") ? "" : decideBar(a)}</div></div></div>`;
}

// scale the logical page (1280 or 390 wide) to the room we have, so pins stay in the same percent spot
export function fitAll(root: ParentNode = document): void {
  root.querySelectorAll<HTMLElement>(".stage-scroll").forEach((sc) => {
    const box = sc.querySelector<HTMLElement>(".stage-box"); if (!box) return;
    const [lw, lh] = (box.dataset.logical ?? "1280x800").split("x").map(Number);
    const avail = sc.clientWidth - 2; if (avail <= 0) return;
    const s = Math.min(1, avail / lw);
    box.style.width = `${lw * s}px`; box.style.height = `${lh * s}px`;
    const f = box.querySelector<HTMLElement>(".stage-frame");
    if (f) { if ("zoom" in document.body.style) { (f.style as any).zoom = String(s); f.style.transform = ""; } else { f.style.transform = `scale(${s})`; f.style.transformOrigin = "0 0"; } }
    const img = box.querySelector<HTMLElement>(".stage-img"); if (img) { img.style.width = "100%"; img.style.height = "100%"; img.style.objectFit = "contain"; }
  });
}

function rerender(): void { emit("outputs"); if (ox.big) emit("nav"); }

async function decide(d: string): Promise<void> {
  const a = selected(); if (!a) return;
  if (focusGuard()) return;
  let note = "";
  if (d === "changes_requested") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Request changes" }); if (!n) return; note = n; }
  else if (d === "rejected") { const n = await askText("Reject this version?", "Why? One line is enough (optional)", { okLabel: "Reject" }); if (n === null) return; note = n; }
  try {
    const r = await post<{ artifact: Artifact }>(`/api/artifacts/${encodeURIComponent(a.id)}/decision`, { decision: d, note, threadId: a.threadId ?? state.threadId ?? undefined });
    const i = state.artifacts.findIndex((x) => x.id === a.id); if (i >= 0 && r.artifact) state.artifacts[i] = { ...state.artifacts[i], ...r.artifact };
    toast(d === "approved" ? "Approved." : d === "rejected" ? "Rejected." : "Sent back with your note.");
    await loadArtifacts(); if (state.threadId) emit("thread");
    rerender();
  } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Decisions need the engine, which is not running." : (e as Error).message, true); }
}

export async function openUrlPreview(url: string, title = ""): Promise<void> {
  try {
    const r = await post<{ allowed: boolean; reason: string; normalizedUrl: string | null }>("/api/preview/validate-url", { projectId: state.projectId, url });
    if (!r.allowed || !r.normalizedUrl) { toast(r.reason || "That web address isn't enabled in Settings > Browser yet.", true); return; }
    ox.tmp = { id: "tmp-url", title: title || r.normalizedUrl, kind: "html", previewUrl: r.normalizedUrl, content: "", status: "pending" } as Artifact;
    ox.selId = ox.tmp.id; ox.pop = null; rerender();
  } catch (e) {
    if (e instanceof ApiError && e.status === 0 && /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(url)) {
      ox.tmp = { id: "tmp-url", title: title || url, kind: "html", previewUrl: url, content: "", status: "pending" } as Artifact; ox.selId = ox.tmp.id; rerender();
    } else toast((e as Error).message, true);
  }
}

export async function loadSessions(): Promise<void> {
  const r = await tryGet<{ sessions: any[] }>(`/api/browser/sessions${q({ project_id: state.projectId })}`, { sessions: [] });
  ox.sessions = r.sessions; if (state.rpTab === "outputs") emit("outputs");
}

export function initOutputs(): void {
  on("project-reset", () => { ox.selId = null; ox.tmp = null; ox.pop = null; ox.pin = false; ox.big = false; ox.sessions = []; });
  on("outputs-exit-big", () => { ox.big = false; });
  on("review", () => { if (state.rpTab === "outputs" || ox.big) rerender(); });
  window.addEventListener("resize", () => fitAll());
  acts["art-filter"] = (b) => { ox.filter = b.dataset.v!; emit("outputs"); };
  acts["open-art"] = (b) => { ox.selId = b.dataset.id!; ox.tmp = null; ox.pop = null; ox.pin = false; ox.docMode = "reader"; emit("outputs"); void loadComments(); };
  acts["doc-mode"] = (b) => { ox.docMode = b.dataset.m === "source" ? "source" : "reader"; rerender(); };
  acts["stage-mode"] = (b) => { ox.mode = b.dataset.v as "desktop" | "phone"; ox.pop = null; rerender(); };
  acts["pin-toggle"] = () => { ox.pin = !ox.pin; ox.pop = null; rerender(); };
  acts["stage-big"] = () => { ox.big = !ox.big; if (ox.big && state.rpExpanded) { state.rpExpanded = false; persist(); } emit("nav", "rp", "outputs"); };
  acts["open-in-browser"] = (b) => { const u = b.dataset.url || selected()?.previewUrl; if (u) { ox.big = false; void openInBrowserTab(u); } };
  acts["pin-drop"] = (b, ev) => {
    const a = selected(); if (!a) return;
    const r = b.getBoundingClientRect(); const e = ev as MouseEvent;
    const x = Math.min(100, Math.max(0, Math.round(((e.clientX - r.left) / r.width) * 1000) / 10));
    const y = Math.min(100, Math.max(0, Math.round(((e.clientY - r.top) / r.height) * 1000) / 10));
    ox.pop = { id: null, x, y, number: nextNumber(a), body: "", status: "draft" }; rerender();
    setTimeout(() => { document.querySelector(".pin-pop")?.scrollIntoView({ block: "nearest" }); document.getElementById("pin-text")?.focus({ preventScroll: true }); }, 30);
  };
  acts["pin-open"] = (b, ev) => {
    ev.stopPropagation();
    const c = rv.comments.find((x) => x.id === b.dataset.id); if (!c) return;
    ox.pop = { id: c.id, x: c.xPct ?? 0, y: c.yPct ?? 0, number: c.pinNumber ?? 0, body: c.body, status: c.status }; rerender();
  };
  acts["pin-mic"] = (b) => { const t = $<HTMLTextAreaElement>("#pin-text"); if (t) toggleMic(b, t, (v) => { voice = v; }); };
  let voice: string | null = null;
  acts["pin-close"] = () => { stopMic(); ox.pop = null; rerender(); };
  acts["pin-remove"] = async () => { const p = ox.pop; stopMic(); ox.pop = null; if (p?.id) await removeComment(p.id); else rerender(); };
  acts["pin-save"] = async () => {
    const a = selected(); const p = ox.pop; const t = $<HTMLTextAreaElement>("#pin-text"); if (!a || !p || !t) return;
    const body = t.value.trim(); if (!body) { toast("Write a note for the pin first.", true); return; }
    stopMic();
    if (p.id) await updateComment(p.id, { body, voiceTranscript: voice });
    else await createComment({ targetKind: "artifact_pin", artifactId: a.id.startsWith("tmp-") ? null : a.id, xPct: p.x, yPct: p.y, viewport: ox.mode, version: a.version ?? 1, body, voiceTranscript: voice, threadId: (a.threadId || state.threadId) ?? "" });
    voice = null; ox.pop = null; rerender();
  };
  acts["decide"] = (b) => void decide(b.dataset.d!);
  acts["new-preview"] = () => openNewPreview();
  acts["open-url"] = () => { const v = $<HTMLInputElement>("#prev-url")?.value.trim() ?? ""; if (!v) { toast("Type a local address, like http://localhost:3000.", true); return; } void openUrlPreview(v); };
  acts["copy-art-summary"] = async () => {
    const a = selected(); if (!a) return;
    const body = a.previewUrl ? `${a.title}\n${a.previewUrl}` : `${a.title}\n\n${(a.content ?? "").slice(0, 1200)}`;
    try { await navigator.clipboard.writeText(body.trim()); toast("Summary copied."); } catch { toast("Could not copy summary.", true); }
  };
  acts["open-isolated"] = async () => {
    const a = selected(); if (!a?.previewUrl) return;
    try {
      const r = await post<{ session: any }>("/api/browser/session", { projectId: state.projectId ?? "", url: a.previewUrl, task: `Review ${a.title}`, viewport: ox.mode });
      toast(r.session.dryRun ? "Private browser session recorded (test run)." : "Private browser window opened. It never touches your regular browser.");
      await loadSessions();
    } catch (e) { toast(e instanceof ApiError && e.status === 403 ? "That web address isn't enabled in Settings > Browser yet." : (e as Error).message, true); }
  };
  void get; void drafts; void closeModal; void activeThread;
}


