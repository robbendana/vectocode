import { esc, icon, $ } from "./dom";
import { state, emit, on, persist, toast, activeThread, inProject } from "./state";
import { get, post, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import type { Artifact } from "./types";
import { rv, loadComments, createComment, updateComment, removeComment, batchBarHtml, commentCard, drafts, inChat } from "./review";
import { toggleMic, stopMic } from "./mic";
import { focusGuard } from "./guard";
import { askText, closeModal, openNewPreview } from "./overlays";
import { loadArtifacts, openThread, refreshMessages } from "./data";
import { renderMarkdownHtml } from "./markdown";
import { openInBrowserTab } from "./browser-pane";
import { showPanel } from "./panels";
import { initBoard, boardKinds, boardLauncher } from "./review-board";

type Status = "pending" | "approved" | "changes_requested" | "rejected";
const FILTERS: [string, string][] = [
  ["pending", "Ready for review"],
  ["approved", "Approved"],
  ["changes_requested", "Changes requested"],
  ["rejected", "Rejected"],
  ["all", "All"],
];
const LOGICAL = { desktop: { w: 1280, h: 800 }, phone: { w: 390, h: 780 } };
const SANDBOX = "allow-scripts"; // never allow-same-origin
const LOCAL_PORTS = ["3000", "5173", "8080"];

export const ox: {
  filter: string;
  selId: string | null;
  mode: "desktop" | "phone";
  docMode: "reader" | "source";
  pin: boolean;
  big: boolean;
  tmp: Artifact | null;
  pop: {
    id: string | null;
    x: number;
    y: number;
    number: number;
    body: string;
    status: string;
    requestId?: string;
    artifact: string;
    version: number;
    scope: string;
    saving?: boolean;
    voice?: string;
  } | null;
  sessions: any[];
} = { filter: "pending", selId: null, mode: "desktop", docMode: "reader", pin: false, big: false, tmp: null, pop: null, sessions: [] };

let localPreviewOpen = false;
let localPreviewDraft = "";

const statusOf = (a: Artifact): Status => (a.status as Status) ?? "pending";
export const selected = (): Artifact | null => (ox.tmp && ox.selId === ox.tmp.id ? ox.tmp : state.artifacts.find((a) => a.id === ox.selId) ?? null);
const LABEL: Record<string, string> = { pending: "Ready for review", approved: "Approved", changes_requested: "Changes requested", rejected: "Rejected" };
const BADGE: Record<string, string> = { pending: "vecto", approved: "green", changes_requested: "blue", rejected: "red" };
const ARTIFACT_LABELS: Record<string, string> = { ...boardKinds, html: "Web preview", image: "Image", markdown: "Document", doc: "Document", spec: "Specification" };

export function openReviewWorkspace(threadId?: string): void {
  const current = selected();
  if (!current || (threadId && current.threadId !== threadId)) {
    const artifacts = state.artifacts.filter((artifact) => !threadId || artifact.threadId === threadId);
    ox.selId = (artifacts.find((artifact) => statusOf(artifact) === "pending") ?? artifacts[0])?.id ?? null;
    ox.tmp = null;
    ox.pop = null;
    ox.pin = false;
    ox.docMode = "reader";
  }
  showPanel("outputs");
}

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
const notesFor = (a: Artifact) => {
  const owner = a.threadId && state.threads.find((t) => t.id === a.threadId);
  return rv.comments.filter((c) => c.artifactId === a.id && inProject(c.projectId) &&
    (a.threadId ? c.threadId === a.threadId && (!c.worktree || (owner && c.worktree === (owner.worktree || "main"))) : inChat(c)));
};
const pinScope = (a: Artifact) => JSON.stringify([state.projectId, state.threadId, state.worktree, a.id, ox.mode]);
let dismissedPinScope: string | undefined;
const pendingPins = new Map<string, NonNullable<typeof ox.pop>>();
function parkPin(): void {
  const p = ox.pop;
  if (p) {
    stopMic(true);
    if (p.status === "draft" && p.body.trim()) pendingPins.set(p.scope, p);
    ox.pop = null;
  }
}
const currentVersion = (a: Artifact) => a.version ?? 1;
const pinsFor = (a: Artifact) => notesFor(a).filter((c) => c.targetKind === "artifact_pin" && (c.version ?? 1) === currentVersion(a) && (c.viewport ?? "desktop") === ox.mode);

const isDocArt = (a: Artifact): boolean =>
  ["markdown", "doc", "spec"].includes((a.kind || "").toLowerCase()) || /\.(md|markdown|mdx)$/i.test(a.path || "");

export function stageHtml(a: Artifact): string {
  const scope = pinScope(a);
  if (ox.pop?.scope !== scope) {
    parkPin();
    if (dismissedPinScope !== scope) {
      ox.pop = pendingPins.get(scope) ?? null;
      pendingPins.delete(scope);
    }
  }
  const temporary = a.id.startsWith("tmp-");
  if (temporary) ox.pin = false;
  const pinnable = a.kind === "html" || a.kind === "image";
  const docArt = !pinnable && isDocArt(a);
  const L = LOGICAL[ox.mode];
  const leftCtl = pinnable
    ? `<div class="seg" role="group" aria-label="Preview size"><button class="${ox.mode === "desktop" ? "on" : ""}" data-act="stage-mode" data-v="desktop">Desktop</button><button class="${ox.mode === "phone" ? "on" : ""}" data-act="stage-mode" data-v="phone">Phone</button></div>
       ${temporary ? "" : `<button class="btn-sec btn-sm pin-toggle ${ox.pin ? "on" : ""}" data-testid="drop-pin" data-act="pin-toggle" aria-pressed="${ox.pin}">${icon("pin", 13)}${ox.pin ? "Pinning" : pendingPins.has(scope) ? "Resume pin" : "Add pin"}</button>`}`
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
    // A review copy has a passive thumbnail. Chromium can otherwise deliver
    // the first click after a panel scroll to the frame's previous position.
    // Keep live app previews interactive and all annotation tools outside it.
    const still = a.reviewCopy && !a.previewUrl;
    const media = a.kind === "image"
      ? `<img class="stage-img" alt="${esc(a.title)}" src="${esc(a.content && /^(data:image\/|https?:)/.test(a.content) ? a.content : `/api/artifacts/${encodeURIComponent(a.id)}/raw`)}" draggable="false">`
      : `<iframe class="stage-frame" ${still ? `inert tabindex="-1"` : ""} title="${esc(a.title)}" sandbox="${still ? "" : SANDBOX}" referrerpolicy="no-referrer" ${r.src ? `src="${esc(r.src)}"` : `srcdoc="${esc(r.srcdoc ?? "")}"`} style="width:${L.w}px;height:${L.h}px${still ? ";pointer-events:none" : ""}" scrolling="no"></iframe>`;
    // Only the visible number moves inward. Keep the original review coordinates.
    const pinPosition = (x: number, y: number) =>
      `left:clamp(18px,${x}%,100% - 18px);top:clamp(18px,${y}%,100% - 18px)`;
    const pins = pinsFor(a).map((c) => `<button class="pin ${c.status}" data-pin-number="${c.pinNumber ?? ""}" data-act="pin-open" data-id="${esc(c.id)}" style="${pinPosition(c.xPct ?? 50, c.yPct ?? 50)}" aria-label="Pin ${c.pinNumber}">${c.pinNumber ?? ""}</button>`).join("");
    const tmpPin = ox.pop && ox.pop.artifact === a.id && !ox.pop.id && ox.pop.version === currentVersion(a) ? `<span class="pin draft" data-pin-number="${ox.pop.number}" style="${pinPosition(ox.pop.x, ox.pop.y)}">${ox.pop.number}</span>` : "";
    body = `<div class="stage-scroll" data-stage="${esc(a.id)}"><div class="stage-box" data-logical="${L.w}x${L.h}">${media}<div class="pin-layer ${ox.pin ? "on" : ""}" data-act="${ox.pin ? "pin-drop" : ""}" ${ox.pin ? 'role="button" tabindex="0" aria-label="Place a pin. Use arrow keys to move, Enter to drop."' : ""}></div><div class="pin-markers">${pins}${tmpPin}</div>${popHtml(a)}</div></div>
      <div class="rev-note" style="margin-top:6px">${temporary ? "Temporary preview. Create a saved preview for pins and approvals." : ox.pin ? "Click the page to drop pin " + (nextNumber(a)) + "." : "Pins stick to what you see in the frame."}</div>`;
  } else if (docArt && ox.docMode === "reader") {
    body = `<div class="doc md-reader" style="white-space:normal;${ox.big ? "max-height:none;" : ""}" data-sel="doc" data-artifact="${esc(a.id)}" data-artifact-version="${currentVersion(a)}" data-path="${esc(a.path ?? a.title)}">${renderMarkdownHtml(a.content ?? "") || '<div class="empty-note">Empty document.</div>'}</div><div class="rev-note" style="margin-top:6px">Select a passage to leave feedback.</div>`;
  } else {
    body = `<div class="doc" style="${ox.big ? "max-height:none;" : ""}" data-sel="doc" data-artifact="${esc(a.id)}" data-artifact-version="${currentVersion(a)}" data-path="${esc(a.path ?? a.title)}">${esc(a.content ?? "")}</div><div class="rev-note" style="margin-top:6px">Select a passage to leave feedback.</div>`;
  }
  return `<div class="stage-wrap">${tools}${body}</div>`;
}

function nextNumber(a: Artifact): number {
  return Math.max(0, ...rv.comments.filter((c) => c.artifactId === a.id && c.targetKind === "artifact_pin").map((c) => c.pinNumber ?? 0)) + 1;
}

function popHtml(a: Artifact): string {
  const p = ox.pop; if (!p || p.artifact !== a.id) return "";
  const ro = p.id ? rv.comments.find((c) => c.id === p.id)?.status !== "draft" : false;
  return `<div class="pin-pop" data-testid="pin-popover" style="left:clamp(0px, calc(${p.x}% - 122px), calc(100% - 244px));top:calc(${p.y}% + 18px)" role="dialog" aria-label="Pin ${p.number}">
    <div class="mono" style="font-size:11px;color:var(--text-3)">Pin ${p.number} · ${ox.mode}</div>
    ${ro ? `<div class="icmt-b">${esc(p.body)}</div>` : `<div class="spoken-editor"><textarea class="field" id="pin-text" rows="3" placeholder="What should change here?" aria-label="Pin note">${esc(p.body)}</textarea><button type="button" class="field-mic" data-mic data-act="pin-mic" aria-label="Dictate" aria-pressed="false">${icon("mic", 17)}</button></div>`}
    ${p.version !== currentVersion(a) ? '<p role="alert">The preview changed. Copy your note and place a new pin.</p>' : ""}
    <div class="btn-row">${ro ? "" : `<button class="btn-cta btn-sm" data-act="pin-save" ${p.saving || p.version !== currentVersion(a) ? "disabled" : ""}>Save draft</button><button class="btn-ghost btn-sm btn-danger" data-act="pin-remove">${p.id ? "Remove" : "Cancel"}</button>`}<button class="btn-ghost btn-sm" data-act="pin-close">Close</button></div></div>`;
}

function decideBar(a: Artifact): string {
  const st = statusOf(a);
  const dec = `<span class="badge ${BADGE[st]}">${LABEL[st]}</span><button class="btn-cta btn-sm btn-ok" data-testid="decide-approve" data-act="decide" data-d="approved">Approve</button><button class="btn-sec btn-sm" data-testid="decide-changes" data-act="decide" data-d="changes_requested">Request changes</button><button class="btn-ghost btn-sm btn-danger" data-testid="decide-reject" data-act="decide" data-d="rejected">Reject</button>`;
  return `<div class="decide-row" data-artifact="${esc(a.id)}" data-version="${currentVersion(a)}" data-status="${st}">${dec}</div>`;
}
export function footHtml(): string {
  const a = selected();
  if (ox.big) return "";
  const bb = a?.threadId && a.threadId !== state.threadId ? "" : batchBarHtml();
  const dec = a && !a.id.startsWith("tmp-") ? decideBar(a) : "";
  return bb || dec ? `<div class="rp-foot">${bb}${dec}</div>` : "";
}

function cardHtml(a: Artifact): string {
  const st = statusOf(a);
  const noteCount = notesFor(a).length;
  const noteText = noteCount ? ` · ${noteCount} ${noteCount === 1 ? "note" : "notes"}` : "";
  const glyph = a.kind === "html" ? "monitor" : a.kind === "pages" || a.kind === "slides" ? "layers" : "file";
  return `<button class="art-thumb review-artifact ${ox.selId === a.id ? "sel" : ""}" data-act="open-art" data-id="${esc(a.id)}" data-status="${st}" aria-pressed="${ox.selId === a.id}">
    <span class="review-artifact-icon">${icon(glyph, 15)}</span>
    <span class="review-artifact-text"><strong class="ell">${esc(a.title)}</strong><span class="ell">${esc(ARTIFACT_LABELS[a.kind] ?? a.kind)} · ${LABEL[st]}${noteText}</span></span>
    <span class="review-version mono">v${currentVersion(a)}</span>
  </button>`;
}

function artifactNotesHtml(a: Artifact): string {
  const notes = notesFor(a);
  if (!notes.length) return "";
  const current = notes.filter((c) => (c.version ?? 1) === currentVersion(a));
  const earlier = notes.filter((c) => (c.version ?? 1) !== currentVersion(a));
  return `<section class="review-notes" aria-label="Review notes">
    ${current.length ? `<h3>Review notes <span class="mono">${current.length}</span></h3>${current.map(commentCard).join("")}` : ""}
    ${earlier.length ? `<details class="review-earlier"><summary>Earlier version notes <span class="mono">${earlier.length}</span></summary>${earlier.map(commentCard).join("")}</details>` : ""}
  </section>`;
}

function localPreviewPopHtml(): string {
  if (!localPreviewOpen) return "";
  return `<div class="review-preview-pop" data-testid="local-preview-popover" role="region" aria-label="Preview a local app">
    <div class="review-preview-head">
      <span>Preview a local app</span>
      <button type="button" class="x-btn" data-act="toggle-local-preview" aria-label="Close local app preview">${icon("x", 13)}</button>
    </div>
    <div class="review-preview-row">
      <input class="field mono" id="prev-url" value="${esc(localPreviewDraft)}" placeholder="http://localhost:3000" aria-label="Local app address" autocomplete="off" spellcheck="false">
      <button class="btn-cta btn-sm" data-act="open-url">Open</button>
    </div>
    <div class="review-preview-foot">
      <div class="review-ports">
        ${LOCAL_PORTS.map((port) => `<button type="button" class="review-port-btn" data-act="preview-port" data-port="${port}">:${port}</button>`).join("")}
      </div>
      <button type="button" class="btn-ghost btn-sm" data-testid="new-preview" data-act="new-preview">Saved preview…</button>
    </div>
  </div>`;
}

// Replacing a loaded preview during a click can route the pointer to a new
// iframe or detach a pending artifact button. Keep unchanged panes mounted.
const renderedOutputs = new WeakMap<HTMLElement, { owner: string; first: Element; html: string }>();
export function paneOutputs(b: HTMLElement): void {
  const arts = state.artifacts;
  const counts: Record<string, number> = { all: arts.length };
  for (const a of arts) counts[statusOf(a)] = (counts[statusOf(a)] ?? 0) + 1;
  const shown = arts.filter((a) => ox.filter === "all" || statusOf(a) === ox.filter);
  const a = selected();
  const canOpenBoard = !!(a && !a.id.startsWith("tmp-") && !a.previewUrl && (!a.threadId || a.threadId === state.threadId));
  const scrollTop = b.querySelector(".review-workspace")?.scrollTop ?? 0;
  const html = `<div class="rp-scroll review-workspace" data-testid="review-workspace">
    ${a ? `<section class="review-current">
      <div class="review-heading"><div><span class="review-version-label">Version ${currentVersion(a)}</span><h2 title="${esc(a.title)}">${esc(a.title)}</h2></div><span class="badge ${BADGE[statusOf(a)]}">${LABEL[statusOf(a)]}</span></div>
      ${a.threadId && a.threadId !== state.threadId ? `<button class="btn-ghost btn-sm" data-act="review-owner" data-id="${esc(a.threadId)}">Open original chat</button>` : ""}
      ${boardLauncher(a)}
      ${ox.big ? `<div class="empty-note">Open in full screen. <button class="btn-ghost btn-sm" data-act="stage-big">Bring it back</button></div>` : boardKinds[a.kind] ? "" : stageHtml(a)}
      ${artifactNotesHtml(a)}
    </section>` : ""}
    <section class="review-library">
      <div class="review-section-heading">
        <h2>Deliverables &amp; Previews${arts.length ? `<span class="mono review-count">${arts.length}</span>` : ""}</h2>
        <button class="btn-ghost btn-sm" data-act="show-changes">Review changes</button>
      </div>
      <div class="review-actions">
        ${canOpenBoard
          ? `<button class="btn-cta btn-sm" data-act="board-open" data-id="${esc(a!.id)}">${icon("layers", 14)} Open Review Board</button>`
          : `<button class="btn-cta btn-sm" data-act="board-new">${icon("layers", 14)} Open Review Board</button>`}
        <button class="btn-sec btn-sm" data-testid="preview-local-btn" data-act="toggle-local-preview" aria-expanded="${localPreviewOpen}">${icon("globe", 14)} Preview local app…</button>
      </div>
      ${localPreviewPopHtml()}
      ${arts.length ? `<div class="filter-bar" role="tablist" aria-label="Filter deliverables">${FILTERS.map(([k, l]) => `<button role="tab" aria-selected="${ox.filter === k}" class="${ox.filter === k ? "on" : ""}" data-act="art-filter" data-v="${k}">${l}${counts[k] ? `<i>${counts[k]}</i>` : ""}</button>`).join("")}</div>` : ""}
      ${shown.length ? `<div class="review-artifacts">${shown.map(cardHtml).join("")}</div>` : `<div class="review-empty"><strong>${arts.length ? "Nothing in this filter" : "No deliverables yet"}</strong><p>${arts.length ? "Switch filters above to view approved or earlier items." : "Open the Review Board to add a document, image, or capture, or preview a running local app."}</p></div>`}
    </section>
    ${sessionsHtml()}
  </div>${footHtml()}`;
  const owner = JSON.stringify([state.projectId, state.threadId, state.worktree, ox.selId, localPreviewOpen]);
  const previous = renderedOutputs.get(b);
  if (previous?.first === b.firstElementChild && previous?.owner === owner && previous?.html === html) {
    fitAll(b);
    return;
  }
  b.innerHTML = html;
  if (b.firstElementChild) renderedOutputs.set(b, { owner, first: b.firstElementChild, html });
  // Size the logical frame before restoring scroll. Waiting until the next
  // paint moved the artifact list by hundreds of pixels on narrow panels.
  fitAll(b);
  b.querySelector(".review-workspace")?.scrollTo({ top: scrollTop });
}

function sessionsHtml(): string {
  if (!ox.sessions.length) return "";
  return `<div class="rp-sec" style="margin-top:8px"><div class="ctx-h"><span>Private browser windows</span></div>${ox.sessions.slice(-3).map((s) => `<div class="ctx-kv"><span class="k mono ell">${esc(s.url)}</span><span class="v">${s.dryRun ? "test run" : esc(s.status)}</span></div>`).join("")}</div>`;
}

export function bigHtml(a: Artifact): string {
  const st = statusOf(a);
  const batch = a.threadId && a.threadId !== state.threadId ? "" : batchBarHtml();
  return `<div class="page-scroll" style="padding-top:16px"><div class="page-col review-workspace" style="max-width:1100px"><div class="review-heading"><div><span class="review-version-label">Version ${currentVersion(a)}</span><h2>${esc(a.title)}</h2></div><span class="badge ${BADGE[st]}">${LABEL[st]}</span></div>${stageHtml(a)}${artifactNotesHtml(a)}<div class="rp-foot static">${batch}${a.id.startsWith("tmp-") ? "" : decideBar(a)}</div></div></div>`;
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

async function decide(button: HTMLElement): Promise<void> {
  const d = button.dataset.d!;
  const a = selected(), row = button.closest<HTMLElement>(".decide-row");
  if (!a || !row || a.id !== row.dataset.artifact || !inProject(a.projectId)) return;
  const expectedVersion = Number(row.dataset.version), expectedStatus = row.dataset.status;
  const threadId = a.threadId || state.threadId || undefined;
  if (focusGuard()) return;
  let note = "";
  if (d === "changes_requested") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Request changes" }); if (!n) return; note = n; }
  else if (d === "rejected") { const n = await askText("Reject this version?", "Why? One line is enough (optional)", { okLabel: "Reject", optional: true }); if (n === null) return; note = n; }
  if (selected()?.id !== a.id || !inProject(a.projectId)) return;
  const buttons = row.querySelectorAll("button");
  buttons.forEach((item) => { item.disabled = true; });
  try {
    const r = await post<{ artifact: Artifact }>(`/api/artifacts/${encodeURIComponent(a.id)}/decision`, { decision: d, note, threadId, expectedVersion, expectedStatus });
    if (!inProject(a.projectId)) return;
    const i = state.artifacts.findIndex((x) => x.id === a.id); if (i >= 0 && r.artifact) state.artifacts[i] = { ...state.artifacts[i], ...r.artifact };
    toast(d === "approved" ? "Approved." : d === "rejected" ? "Rejected." : "Sent back with your note.");
    await loadArtifacts(); if (state.threadId === threadId) await refreshMessages();
    rerender();
  } catch (e) {
    if (e instanceof ApiError && e.status === 409) await loadArtifacts();
    toast(e instanceof ApiError && e.status === 0 ? "Decisions need the engine, which is not running." : (e as Error).message, true);
  } finally { buttons.forEach((item) => { item.disabled = false; }); }
}

let previewRequest = 0;
export async function openUrlPreview(url: string, title = "", active = () => true): Promise<boolean> {
  const request = ++previewRequest, { projectId, threadId, worktree } = state;
  const current = () => active() && request === previewRequest && projectId === state.projectId &&
    threadId === state.threadId && worktree === state.worktree;
  let address = url;
  try {
    const r = await post<{ allowed: boolean; reason: string; normalizedUrl: string | null }>("/api/preview/validate-url", { projectId: state.projectId, url });
    if (!current()) return false;
    if (!r.allowed || !r.normalizedUrl) { toast(r.reason || "That web address isn't enabled in Settings > Browser yet.", true); return false; }
    address = r.normalizedUrl;
  } catch (e) {
    if (!current()) return false;
    if (!(e instanceof ApiError && e.status === 0 && /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(url))) {
      toast((e as Error).message, true);
      return false;
    }
  }
  parkPin();
  localPreviewOpen = false;
  ox.tmp = { id: "tmp-url", title: title || address, kind: "html", previewUrl: address, content: "", status: "pending" };
  ox.selId = ox.tmp.id; rerender();
  return true;
}

export async function loadSessions(): Promise<void> {
  const pid = state.projectId;
  const r = await tryGet<{ sessions: any[] }>(`/api/browser/sessions${q({ project_id: state.projectId })}`, { sessions: [] });
  if (pid !== state.projectId) return;
  ox.sessions = r.sessions.filter((session) => inProject(session.projectId)); if (state.rpTab === "outputs") emit("outputs");
}

export function initOutputs(): void {
  initBoard();
  document.addEventListener("input", (event) => {
    const t = event.target as HTMLTextAreaElement | HTMLInputElement;
    if (t.id === "pin-text" && ox.pop) ox.pop.body = t.value;
    if (t.id === "prev-url") localPreviewDraft = t.value;
  });
  acts["review-owner"] = async (button) => {
    const thread = state.threads.find((t) => t.id === button.dataset.id && inProject(t.projectId));
    if (!thread) { toast("The original chat is unavailable.", true); return; }
    await openThread(thread.id);
    if (state.threadId === thread.id) openReviewWorkspace(thread.id);
  };
  on("project-reset", () => {
    parkPin(); pendingPins.clear();
    localPreviewOpen = false; localPreviewDraft = "";
    ox.selId = null; ox.tmp = null; ox.pin = false; ox.big = false; ox.sessions = [];
  });
  on("outputs-exit-big", () => { ox.big = false; });
  on("review", () => { if (state.rpTab === "outputs" || ox.big) rerender(); });
  window.addEventListener("resize", () => fitAll());
  acts["art-filter"] = (b) => { ox.filter = b.dataset.v!; emit("outputs"); };
  acts["open-art"] = (b) => {
    parkPin(); ox.selId = b.dataset.id!; ox.tmp = null; ox.pin = false; ox.docMode = "reader";
    emit("outputs");
    const heading = document.querySelector<HTMLElement>(".review-heading h2");
    heading?.scrollIntoView({ block: "nearest" });
    void loadComments();
  };
  acts["toggle-local-preview"] = () => {
    localPreviewOpen = !localPreviewOpen;
    emit("outputs");
    if (localPreviewOpen) setTimeout(() => document.getElementById("prev-url")?.focus(), 20);
    else document.querySelector<HTMLElement>('[data-testid="preview-local-btn"]')?.focus({ preventScroll: true });
  };
  acts["preview-port"] = (b) => {
    const port = b.dataset.port;
    if (!port) return;
    localPreviewDraft = `http://localhost:${port}`;
    void openUrlPreview(localPreviewDraft);
  };
  acts["doc-mode"] = (b) => { ox.docMode = b.dataset.m === "source" ? "source" : "reader"; rerender(); };
  acts["stage-mode"] = (b) => { ox.mode = b.dataset.v as "desktop" | "phone"; rerender(); };
  acts["pin-toggle"] = () => { dismissedPinScope = undefined; ox.pin = !ox.pin; rerender(); if (ox.pin) document.querySelector<HTMLElement>(".pin-layer.on")?.focus(); };
  acts["stage-big"] = () => { ox.big = !ox.big; if (ox.big && state.rpExpanded) { state.rpExpanded = false; persist(); } emit("nav", "rp", "outputs"); };
  acts["open-in-browser"] = (b) => { const u = b.dataset.url || selected()?.previewUrl; if (u) { ox.big = false; void openInBrowserTab(u); } };
  document.addEventListener("keydown", (event) => {
    const target = event.target as HTMLElement;
    if (target.id === "prev-url") {
      if (event.key === "Enter") {
        event.preventDefault();
        const v = (target as HTMLInputElement).value.trim();
        if (v) void openUrlPreview(v);
        return;
      }
      if (event.key === "Escape" && localPreviewOpen) {
        event.preventDefault();
        localPreviewOpen = false;
        emit("outputs");
        document.querySelector<HTMLElement>('[data-testid="preview-local-btn"]')?.focus({ preventScroll: true });
        return;
      }
    }
    const layer = target.closest<HTMLElement>(".pin-layer.on");
    if (!layer || layer !== target || !["ArrowRight", "ArrowLeft", "ArrowUp", "ArrowDown", "Enter", " "].includes(event.key)) return;
    event.preventDefault();
    const position = (axis: "x" | "y", key1: string, key2: string) => {
      const value = Number(layer.dataset[axis] ?? 50) + (event.key === key1 ? -1 : event.key === key2 ? 1 : 0) * (event.shiftKey ? 1 : 5);
      const pct = Math.max(0, Math.min(100, value));
      layer.dataset[axis] = String(pct);
      layer.style.setProperty("--pin-" + axis, pct + "%");
      return pct;
    };
    const x = position("x", "ArrowLeft", "ArrowRight"), y = position("y", "ArrowUp", "ArrowDown");
    layer.setAttribute("aria-label", `Place pin at ${x}% across and ${y}% down. Enter to drop.`);
    if (event.key === "Enter" || event.key === " ") {
      const r = layer.getBoundingClientRect();
      layer.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: r.left + r.width * x / 100, clientY: r.top + r.height * y / 100 }));
    }
  });
  acts["pin-drop"] = (b, ev) => {
    const a = selected(); if (!a || a.id.startsWith("tmp-")) return;
    if (ox.pop?.status === "draft" && ox.pop.body.trim()) { document.getElementById("pin-text")?.focus(); return; }
    const r = b.getBoundingClientRect(); const e = ev as MouseEvent;
    const x = Math.min(100, Math.max(0, Math.round(((e.clientX - r.left) / r.width) * 1000) / 10));
    const y = Math.min(100, Math.max(0, Math.round(((e.clientY - r.top) / r.height) * 1000) / 10));
    ox.pop = { id: null, x, y, number: nextNumber(a), body: "", status: "draft", artifact: a.id, version: currentVersion(a), scope: pinScope(a) }; rerender();
    setTimeout(() => { document.querySelector(".pin-pop")?.scrollIntoView({ block: "nearest" }); document.getElementById("pin-text")?.focus({ preventScroll: true }); }, 30);
  };
  acts["pin-open"] = (b, ev) => {
    ev.stopPropagation();
    const a = selected(); if (!a) return;
    const c = pinsFor(a).find((x) => x.id === b.dataset.id); if (!c) return;
    if (ox.pop?.status === "draft" && ox.pop.body.trim()) { document.getElementById("pin-text")?.focus(); return; }
    ox.pop = { id: c.id, x: c.xPct ?? 0, y: c.yPct ?? 0, number: c.pinNumber ?? 0, body: c.body, status: c.status, artifact: c.artifactId!, version: c.version ?? 1, scope: pinScope(a) }; rerender();
  };
  acts["pin-mic"] = (b) => { const t = $<HTMLTextAreaElement>("#pin-text"); const p = ox.pop; if (t && p && !p.saving) toggleMic(b, t, (v) => { p.voice = v; }, () => p === ox.pop && t.isConnected); };
  acts["pin-close"] = () => { dismissedPinScope = ox.pop?.scope; parkPin(); ox.pin = false; rerender(); };
  acts["pin-remove"] = async () => {
    const p = ox.pop; stopMic();
    if (p?.saving || (p?.id && !await removeComment(p.id))) return;
    if (ox.pop === p) { ox.pop = null; rerender(); }
  };
  acts["pin-save"] = async () => {
    const a = selected(); const p = ox.pop; const t = $<HTMLTextAreaElement>("#pin-text"); if (!a || !p || !t) return;
    const body = t.value.trim(); if (!body) { toast("Write a note for the pin first.", true); return; }
    if (p.saving || p.artifact !== a.id || p.scope !== pinScope(a) || p.version !== currentVersion(a) || a.id.startsWith("tmp-")) return;
    stopMic();
    p.body = t.value;
    p.requestId ??= crypto.randomUUID();
    p.saving = true;
    const saved = p.id ? await updateComment(p.id, { body })
      : await createComment({
          targetKind: "artifact_pin", artifactId: a.id, requestId: p.requestId,
          xPct: p.x, yPct: p.y, viewport: ox.mode, version: p.version, body,
        });
    p.saving = false;
    if (saved && typeof saved !== "boolean") p.id = saved.id;
    const completed = saved && p.body.trim() === body;
    if (completed && pendingPins.get(p.scope) === p) pendingPins.delete(p.scope);
    if (ox.pop !== p) return;
    if (completed) ox.pop = null;
    rerender();
  };
  acts["decide"] = (b) => void decide(b);
  acts["new-preview"] = () => { localPreviewOpen = false; emit("outputs"); openNewPreview(); };
  acts["open-url"] = () => { const v = ($<HTMLInputElement>("#prev-url")?.value ?? localPreviewDraft).trim(); if (!v) { toast("Type a local address, like http://localhost:3000.", true); return; } void openUrlPreview(v); };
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
