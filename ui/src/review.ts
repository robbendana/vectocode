import { esc, icon, $ } from "./dom";
import { state, emit, on, toast, activeThread } from "./state";
import { get, post, patch, del, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import type { ReviewComment, CommentKind } from "./types";
import { toggleMic, stopMic } from "./mic";
import { focusGuard } from "./guard";
import { refreshMessages, loadThreads } from "./data";

export const rv: {
  comments: ReviewComment[];
  inline: { kind: CommentKind; filePath?: string; hunkId?: string; lineStart?: number; lineEnd?: number; artifactId?: string } | null;
} = { comments: [], inline: null };

let snap: Snap | null = null;
let selTimer: number | undefined;

interface Snap {
  text: string; kind: CommentKind; filePath?: string; hunkId?: string; lineStart?: number; lineEnd?: number; artifactId?: string; rect: DOMRect;
}

// ---------- data ----------
export async function loadComments(): Promise<void> {
  const r = await tryGet<{ comments: ReviewComment[] }>(`/api/review/comments${q({ project_id: state.projectId })}`, { comments: [] });
  rv.comments = r.comments;
  emit("review");
}

export async function createComment(c: Partial<ReviewComment>): Promise<ReviewComment | null> {
  try {
    const r = await post<{ comment: ReviewComment }>("/api/review/comments", {
      status: "draft",
      ...c,
      projectId: c.projectId || state.projectId || "",
      threadId: c.threadId || state.threadId || "",
    });
    if (!r.comment) throw new Error("The engine did not return the saved comment.");
    rv.comments = [...rv.comments, r.comment];
    emit("review");
    return r.comment;
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "Comments need the engine, which is not running." : (e as Error).message, true);
    return null;
  }
}
export async function removeComment(id: string): Promise<void> {
  try { await del(`/api/review/comments/${id}`); rv.comments = rv.comments.filter((c) => c.id !== id); emit("review"); }
  catch (e) { toast((e as Error).message, true); }
}
export async function updateComment(id: string, body: Record<string, unknown>): Promise<void> {
  try { const r = await patch<{ comment: ReviewComment }>(`/api/review/comments/${id}`, body); rv.comments = rv.comments.map((c) => (c.id === id ? r.comment : c)); emit("review"); }
  catch (e) { toast((e as Error).message, true); }
}

export const drafts = (): ReviewComment[] => rv.comments.filter((c) => c.status === "draft" && (!c.threadId || c.threadId === state.threadId));

export async function sendBatch(ids?: string[]): Promise<boolean> {
  const list = ids ?? drafts().map((c) => c.id);
  if (!list.length) return false;
  if (!state.threadId) { toast("Open a chat first, so your notes have somewhere to go.", true); return false; }
  try {
    const r = await post<{ sentCount: number }>("/api/review/comments/send-batch", { threadId: state.threadId, commentIds: list, intro: "Please address these review notes:" });
    toast(`Sent ${r.sentCount} comment${r.sentCount === 1 ? "" : "s"} to the chat.`);
    await loadComments(); await refreshMessages(); await loadThreads();
    return true;
  } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Sending needs the engine, which is not running." : (e as Error).message, true); return false; }
}

// ---------- shared small views ----------
export function batchBarHtml(extra = ""): string {
  const n = drafts().length;
  if (!n && !extra) return "";
  return `<div class="batch-bar">${n ? `<span class="n">${n} draft comment${n === 1 ? "" : "s"}</span><button class="btn-cta btn-sm" data-testid="send-batch-comments" data-act="send-batch">Send ${n} comment${n === 1 ? "" : "s"}</button><button class="btn-ghost btn-sm" data-act="clear-drafts">Clear</button>` : ""}${extra}</div>`;
}
export function renderDraftBar(): void {
  const el = document.getElementById("draft-bar"); if (!el) return;
  const n = drafts().length;
  const outputsActive = state.view === "chat" && state.rpOpen && state.rpTab === "outputs" && !state.transcriptViewer;
  const show = n > 0 && state.view === "chat" && !outputsActive;
  el.classList.toggle("on", show);
  el.innerHTML = show ? `<span>${n} draft comment${n === 1 ? "" : "s"} ready</span><span class="btn-row" style="gap:4px"><button class="btn-ghost btn-sm" data-act="clear-drafts">Clear</button><button class="btn-cta btn-sm" data-testid="send-batch-comments" data-act="send-batch">Send ${n} comment${n === 1 ? "" : "s"}</button></span>` : "";
}

const where = (c: ReviewComment): string => {
  if (c.targetKind === "artifact_pin") return `Pin ${c.pinNumber ?? ""}`;
  if (c.targetKind === "diff_hunk") return `Changed section${c.lineStart ? ` · line ${c.lineStart}${c.lineEnd && c.lineEnd !== c.lineStart ? "-" + c.lineEnd : ""}` : ""}`;
  if (c.targetKind === "file_selection") return `${c.filePath ? c.filePath.split("/").pop() : "Selection"}${c.lineStart ? ` · line ${c.lineStart}${c.lineEnd && c.lineEnd !== c.lineStart ? "-" + c.lineEnd : ""}` : ""}`;
  return "Quote";
};
export function commentCard(c: ReviewComment): string {
  return `<div class="icmt ${c.status}" data-comment="${esc(c.id)}"><div class="icmt-h"><span class="badge ${c.status === "draft" ? "vecto" : "dim"}">${esc(c.status)}</span><span class="mono ell">${esc(where(c))}</span>${c.status === "draft" ? `<button class="x-btn" data-act="del-comment" data-id="${esc(c.id)}" aria-label="Delete comment">${icon("x", 12)}</button>` : ""}</div>
    ${c.quoteText ? `<div class="icmt-q">${esc(c.quoteText.slice(0, 160))}</div>` : ""}<div class="icmt-b">${esc(c.body)}</div></div>`;
}

// the comment cards and the open composer for one anchor (a hunk, or a file)
export function inlineBlock(kind: CommentKind, filePath: string, hunkId?: string): string {
  const cs = rv.comments.filter((c) => c.targetKind === kind && c.filePath === filePath && (kind !== "diff_hunk" || c.hunkId === hunkId) && !c.artifactId);
  const i = rv.inline;
  const open = i && i.kind === kind && i.filePath === filePath && i.hunkId === hunkId;
  return `${cs.map(commentCard).join("")}${open ? `<div class="icmt-compose" data-inline><div class="mono" style="font-size:10.5px;color:var(--text-3)">Comment on ${i!.lineStart ? `line ${i!.lineStart}${i!.lineEnd && i!.lineEnd !== i!.lineStart ? "-" + i!.lineEnd : ""} of ` : ""}${esc(filePath)}</div>
    <textarea class="field" rows="2" id="inline-text" placeholder="What should change here?" aria-label="Comment"></textarea>
    <div class="btn-row"><button class="btn-sec btn-sm mic-btn" data-mic data-act="inline-mic" aria-label="Dictate" aria-pressed="false">${icon("mic", 13)}</button><button class="btn-cta btn-sm" data-act="inline-save">Save draft</button><button class="btn-ghost btn-sm" data-act="inline-cancel">Cancel</button></div></div>` : ""}`;
}

// ---------- highlight-to-reply ----------
function lineOf(node: Node | null): number | null {
  const el = (node instanceof Element ? node : node?.parentElement)?.closest<HTMLElement>("[data-ln]");
  return el ? Number(el.dataset.ln) : null;
}
function takeSnapshot(): Snap | null {
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || sel.rangeCount === 0) return null;
  const text = sel.toString().trim();
  if (text.length < 3) return null;
  const range = sel.getRangeAt(0);
  const host = (range.commonAncestorContainer instanceof Element ? range.commonAncestorContainer : range.commonAncestorContainer.parentElement)?.closest<HTMLElement>("[data-sel], .lead-text");
  if (!host) return null;
  if (host.closest(".hl-pop")) return null;
  const rect = range.getBoundingClientRect();
  if (!rect.width && !rect.height) return null;
  if (host.classList.contains("lead-text") && host.closest("#thread-col")) return { text, kind: "thread_quote", rect };
  const kind = host.dataset.sel;
  if (kind === "file") {
    const a = lineOf(range.startContainer), b = lineOf(range.endContainer);
    return { text, kind: "file_selection", filePath: host.dataset.path, lineStart: a ?? undefined, lineEnd: b ?? a ?? undefined, rect };
  }
  if (kind === "diff") {
    const dl = (n: Node) => { const e = (n instanceof Element ? n : n.parentElement)?.closest<HTMLElement>(".dl"); return e ? Array.from(host.querySelectorAll(".dl")).indexOf(e) + 1 : undefined; };
    return { text, kind: "diff_hunk", filePath: host.dataset.path, hunkId: host.dataset.hunk, lineStart: dl(range.startContainer), lineEnd: dl(range.endContainer), rect };
  }
  if (kind === "doc") return { text, kind: "file_selection", filePath: host.dataset.path || undefined, artifactId: host.dataset.artifact, rect };
  return null;
}

function closePop(): void { stopMic(); document.getElementById("hl-pop")?.remove(); snap = null; }

function openPop(s: Snap): void {
  closePop();
  snap = s;
  const el = document.createElement("div");
  el.className = "hl-pop"; el.id = "hl-pop"; el.setAttribute("data-testid", "highlight-popover"); el.setAttribute("role", "dialog"); el.setAttribute("aria-label", "Reply to selected text");
  el.innerHTML = `<div class="hl-quote">${esc(s.text.length > 180 ? s.text.slice(0, 180) + "..." : s.text)}</div>
    <textarea class="field" id="hl-text" rows="2" placeholder="Add a note, or leave it empty" aria-label="Your note"></textarea>
    <div class="hl-row"><button class="btn-sec btn-sm mic-btn" data-mic data-act="hl-mic" aria-label="Dictate a note" aria-pressed="false">${icon("mic", 13)}</button>
      <button class="btn-sec btn-sm" data-act="hl-quote">Quote in chat</button><button class="btn-sec btn-sm" data-act="hl-batch">Add to batch</button><button class="btn-cta btn-sm" data-act="hl-send">Send</button><button class="x-btn" data-act="hl-close" aria-label="Close">${icon("x", 12)}</button></div>`;
  document.getElementById("pop-host")!.appendChild(el);
  const w = Math.min(340, window.innerWidth - 16);
  const r = s.rect;
  const mobile = window.innerWidth <= 860;
  if (!mobile) {
    el.style.width = w + "px";
    el.style.left = Math.max(8, Math.min(r.left, window.innerWidth - w - 8)) + "px";
    const below = r.bottom + 10; const h = 168;
    el.style.top = (below + h > window.innerHeight ? Math.max(8, r.top - h - 10) : below) + "px";
  }
}

function pendingFields(c: Snap, body: string, voice: string | null): Partial<ReviewComment> {
  return { targetKind: c.kind, quoteText: c.text, filePath: c.filePath ?? null, hunkId: c.hunkId ?? null, lineStart: c.lineStart ?? null, lineEnd: c.lineEnd ?? null, artifactId: c.artifactId ?? null, body: body || (c.kind === "thread_quote" ? "(quoted)" : "(see selection)"), voiceTranscript: voice };
}

let lastVoice: string | null = null;

export function initReview(): void {
  on("project-reset", () => { rv.inline = null; closePop(); });
  on("review", () => { renderDraftBar(); });
  on("nav", () => renderDraftBar());
  on("rp", () => renderDraftBar());
  on("outputs", () => renderDraftBar());
  on("thread", () => renderDraftBar());
  on("projects", () => { void loadComments(); });
  document.addEventListener("selectionchange", () => {
    clearTimeout(selTimer);
    selTimer = window.setTimeout(() => {
      const pop = document.getElementById("hl-pop");
      if (pop && (document.activeElement && pop.contains(document.activeElement))) return;
      const s = takeSnapshot();
      if (s) openPop(s); else if (pop && !pop.contains(document.activeElement)) closePop();
    }, 260);
  });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") closePop(); });
  document.addEventListener("mousedown", (e) => { const p = document.getElementById("hl-pop"); if (p && !p.contains(e.target as Node)) { /* selection change will decide */ } });

  acts["hl-close"] = () => closePop();
  acts["hl-mic"] = (b) => { const t = $<HTMLTextAreaElement>("#hl-text"); if (t) toggleMic(b, t, (v) => { lastVoice = v; }); };
  acts["hl-quote"] = () => {
    if (!snap) return;
    const note = $<HTMLTextAreaElement>("#hl-text")?.value.trim() ?? "";
    state.chips.push({ kind: "quote", label: snap.text.slice(0, 40), value: "quote:" + Date.now(), text: snap.text } as any);
    emit("composer"); closePop();
    const ta = document.getElementById("prompt") as HTMLTextAreaElement | null;
    if (ta) { if (note) ta.value = note; ta.dispatchEvent(new Event("input")); ta.focus(); }
    toast("Quote added to your message.");
  };
  acts["hl-batch"] = async () => {
    if (!snap) return;
    const note = $<HTMLTextAreaElement>("#hl-text")?.value.trim() ?? "";
    const c = await createComment(pendingFields(snap, note, lastVoice)); lastVoice = null;
    if (c) { closePop(); window.getSelection()?.removeAllRanges(); toast(`Saved to your review notes (${drafts().length}).`); }
  };
  acts["hl-send"] = async () => {
    if (!snap) return;
    if (focusGuard()) return;
    if (!state.threadId) { toast("Open a chat first, so your note has somewhere to go.", true); return; }
    const note = $<HTMLTextAreaElement>("#hl-text")?.value.trim() ?? "";
    const c = await createComment(pendingFields(snap, note, lastVoice)); lastVoice = null;
    if (c) { closePop(); window.getSelection()?.removeAllRanges(); await sendBatch([c.id]); }
  };
  acts["send-batch"] = async () => { if (focusGuard()) return; await sendBatch(); };
  acts["clear-drafts"] = async () => { for (const c of drafts()) await removeComment(c.id); };
  acts["del-comment"] = (b) => void removeComment(b.dataset.id!);
  acts["cmt-open"] = (b) => {
    rv.inline = { kind: b.dataset.kind as CommentKind, filePath: b.dataset.path, hunkId: b.dataset.hunk || undefined, lineStart: b.dataset.line ? Number(b.dataset.line) : undefined, lineEnd: b.dataset.line ? Number(b.dataset.line) : undefined };
    emit("inline");
    setTimeout(() => document.getElementById("inline-text")?.focus(), 30);
  };
  acts["inline-cancel"] = () => { rv.inline = null; stopMic(); emit("inline"); };
  acts["inline-mic"] = (b) => { const t = $<HTMLTextAreaElement>("#inline-text"); if (t) toggleMic(b, t, (v) => { lastVoice = v; }); };
  acts["inline-save"] = async () => {
    const i = rv.inline; const t = $<HTMLTextAreaElement>("#inline-text"); if (!i || !t) return;
    const body = t.value.trim(); if (!body) { toast("Write a note first.", true); return; }
    const c = await createComment({ targetKind: i.kind, filePath: i.filePath ?? null, hunkId: i.hunkId ?? null, lineStart: i.lineStart ?? null, lineEnd: i.lineEnd ?? null, body, voiceTranscript: lastVoice });
    lastVoice = null; stopMic();
    if (c) { rv.inline = null; emit("inline"); toast("Saved to your review notes."); }
  };
  void get; void activeThread;
}

