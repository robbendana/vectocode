import { esc, icon, $ } from "./dom";
import { state, emit, on, toast, activeThread, inProject } from "./state";
import { get, post, patch, del, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import type { ReviewComment, CommentKind } from "./types";
import { isDictating, toggleMic, stopMic } from "./mic";
import { focusGuard } from "./guard";
import { refreshMessages, loadThreads, loadArtifacts } from "./data";
import { confirmBox } from "./overlays";
import { initReplyEditor } from "./reply-editor";

export const rv: {
  comments: ReviewComment[];
  receipt?: { id:string; threadId:string; content:string };
  inline: { kind: CommentKind; filePath?: string; hunkId?: string; lineStart?: number; lineEnd?: number; artifactId?: string; body?: string; voice?: string; saving?: boolean } | null;
} = { comments: [], inline: null };

let snap: Snap | null = null;
let selTimer: number | undefined;

interface Snap {
  voice?: string;
  saving?: boolean;
  text: string; kind: CommentKind; filePath?: string; hunkId?: string; lineStart?: number; lineEnd?: number; artifactId?: string; version?: number; rect: DOMRect;
}

// ---------- data ----------
let commentsRequest = 0;
export async function loadComments(): Promise<void> {
  const project = state.projectId, request = ++commentsRequest;
  const r = await tryGet<{ comments: ReviewComment[] }>(`/api/review/comments${q({ project_id: project })}`, { comments: rv.comments });
  if (request !== commentsRequest || state.projectId !== project) return;
  rv.comments = r.comments.filter((c) => inProject(c.projectId));
  emit("review");
}

export async function createComment(c: Partial<ReviewComment>): Promise<ReviewComment | null> {
  const artifact = state.artifacts.find((a) => a.id === c.artifactId);
  if (c.artifactId && (!artifact || !inProject(artifact.projectId) || (artifact.version ?? 1) !== c.version)) {
    toast("The preview changed. Review this version before saving your note.", true);
    return null;
  }
  const owner = artifact?.threadId ? state.threads.find((t) => t.id === artifact.threadId) : activeThread();
  if (artifact?.threadId && (!owner || !inProject(owner.projectId))) {
    toast("Open the original chat to save this note.", true);
    return null;
  }
  try {
    const r = await post<{ comment: ReviewComment }>("/api/review/comments", {
      status: "draft",
      ...c,
      voiceTranscript: undefined,
      projectId: artifact?.projectId || state.projectId || "",
      threadId: artifact?.threadId || state.threadId || "",
      worktree: artifact?.threadId ? owner?.worktree || "main" : state.worktree,
    });
    if (!r.comment) throw new Error("The engine did not return the saved comment.");
    if (!inProject(r.comment.projectId)) return r.comment;
    commentsRequest++;
    rv.comments = [...rv.comments.filter((comment) => comment.id !== r.comment.id), r.comment];
    emit("review");
    return r.comment;
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "Comments need the engine, which is not running." : (e as Error).message, true);
    return null;
  }
}
export async function removeComment(id: string): Promise<boolean> {
  if (!rv.comments.some((c) => c.id === id && c.status === "draft")) return false;
  try { await del(`/api/review/comments/${id}`); commentsRequest++; rv.comments = rv.comments.filter((c) => c.id !== id); emit("review"); return true; }
  catch (e) { toast((e as Error).message, true); return false; }
}
export async function updateComment(id: string, body: Record<string, unknown>): Promise<boolean> {
  try {
    const r = await patch<{ comment: ReviewComment }>(`/api/review/comments/${id}`, body);
    if (r.comment?.id !== id) throw new Error("The engine did not return the saved comment.");
    commentsRequest++; rv.comments = rv.comments.map((c) => (c.id === id ? r.comment : c)); emit("review");
    return true;
  } catch (e) { toast((e as Error).message, true); return false; }
}

export function inChat(c: ReviewComment): boolean {
  return inProject(c.projectId) && (!c.threadId || c.threadId === state.threadId)
    && (!c.worktree || c.worktree === state.worktree);
}
const needsReattaching = (c: ReviewComment) => !c.worktree && !c.artifactId && c.status === "draft" &&
  (c.targetKind === "file_selection" || c.targetKind === "diff_hunk");
export const drafts = (): ReviewComment[] => rv.comments.filter((c) => {
  if (c.status !== "draft" || !inChat(c) || needsReattaching(c)) return false;
  if (!c.artifactId) return true;
  const artifact = state.artifacts.find((a) => a.id === c.artifactId);
  return !!artifact && (!artifact.threadId || artifact.threadId === state.threadId)
    && (c.version ?? 1) === (artifact.version ?? 1);
});

let sending = false;
export async function sendBatch(ids?: string[]): Promise<boolean> {
  const eligible = drafts().map((c) => c.id);
  const list = ids ?? eligible;
  if (sending) return false;
  if (!list.length) return false;
  if (!state.threadId) { toast("Open a chat first, so your notes have somewhere to go.", true); return false; }
  if (list.some((id) => !eligible.includes(id))) {
    toast("These notes belong to another chat or version. Open the original review to continue.", true);
    return false;
  }
  sending = true;
  try {
    const r = await post<{ sentCount: number; message?:{id:string;threadId:string;content:string} }>("/api/review/comments/send-batch", { threadId: state.threadId, commentIds: list, intro: "Please address these review notes:" });
    rv.receipt = r.message;
    toast(`Sent ${r.sentCount} comment${r.sentCount === 1 ? "" : "s"} to the chat.`);
    await loadComments(); await refreshMessages(); await loadThreads();
    return true;
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "Sending needs the engine, which is not running." : (e as Error).message, true);
    if (e instanceof ApiError && e.status === 409) await Promise.all([loadComments(), loadArtifacts()]);
    return false;
  } finally { sending = false; }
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
  if (c.targetKind === "artifact_note") return c.replyTo ? "Reply" : "Review note";
  if (c.targetKind === "artifact_pin") return `Pin ${c.pinNumber ?? ""}`;
  if (c.targetKind === "diff_hunk") return `Changed section${c.lineStart ? ` · line ${c.lineStart}${c.lineEnd && c.lineEnd !== c.lineStart ? "-" + c.lineEnd : ""}` : ""}`;
  if (c.targetKind === "file_selection") return `${c.filePath ? c.filePath.split("/").pop() : "Selection"}${c.lineStart ? ` · line ${c.lineStart}${c.lineEnd && c.lineEnd !== c.lineStart ? "-" + c.lineEnd : ""}` : ""}`;
  return "Quote";
};
export function commentCard(c: ReviewComment): string {
  return `<div class="icmt ${c.status}" data-comment="${esc(c.id)}"><div class="icmt-h"><span class="badge ${c.status === "draft" ? "vecto" : "dim"}">${esc(c.status)}</span><span class="mono ell">${esc(where(c))}</span>${c.status === "draft" ? `<button class="x-btn" data-act="del-comment" data-id="${esc(c.id)}" aria-label="Delete comment">${icon("x", 12)}</button>` : ""}</div>
    ${needsReattaching(c) ? '<div class="icmt-q">This older note has no worktree. Copy it to a new note before sending.</div>' : ""}
    ${c.quoteText ? `<div class="icmt-q">${esc(c.quoteText.slice(0, 160))}</div>` : ""}<div class="icmt-b">${esc(c.body)}</div></div>`;
}

// the comment cards and the open composer for one anchor (a hunk, or a file)
export function inlineBlock(kind: CommentKind, filePath: string, hunkId?: string): string {
  const cs = rv.comments.filter((c) => inChat(c) && c.targetKind === kind && c.filePath === filePath && (kind !== "diff_hunk" || c.hunkId === hunkId) && !c.artifactId);
  const i = rv.inline;
  const open = i && i.kind === kind && i.filePath === filePath && i.hunkId === hunkId;
  return `${cs.map(commentCard).join("")}${open ? `<div class="icmt-compose" data-inline><div class="mono" style="font-size:10.5px;color:var(--text-3)">Comment on ${i!.lineStart ? `line ${i!.lineStart}${i!.lineEnd && i!.lineEnd !== i!.lineStart ? "-" + i!.lineEnd : ""} of ` : ""}${esc(filePath)}</div>
    <div class="spoken-editor"><textarea class="field" rows="2" id="inline-text" placeholder="What should change here?" aria-label="Comment">${esc(i?.body ?? "")}</textarea><button type="button" class="field-mic" data-mic data-act="inline-mic" aria-label="Dictate" aria-pressed="false">${icon("mic", 17)}</button></div>
    <div class="btn-row"><button class="btn-cta btn-sm" data-act="inline-save">Save draft</button><button class="btn-ghost btn-sm" data-act="inline-cancel">Cancel</button></div></div>` : ""}`;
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
  if (!text) return null;
  const range = sel.getRangeAt(0);
  const host = (range.commonAncestorContainer instanceof Element ? range.commonAncestorContainer : range.commonAncestorContainer.parentElement)?.closest<HTMLElement>("[data-sel]");
  if (!host) return null;
  if (host.closest(".hl-pop,dialog")) return null;
  const rect = range.getBoundingClientRect();
  if (!rect.width && !rect.height) return null;
  const kind = host.dataset.sel;
  if (kind === "file") {
    const a = lineOf(range.startContainer), b = lineOf(range.endContainer);
    return { text, kind: "file_selection", filePath: host.dataset.path, lineStart: a ?? undefined, lineEnd: b ?? a ?? undefined, rect };
  }
  if (kind === "diff") {
    const dl = (n: Node) => { const e = (n instanceof Element ? n : n.parentElement)?.closest<HTMLElement>(".dl"); return e ? Array.from(host.querySelectorAll(".dl")).indexOf(e) + 1 : undefined; };
    return { text, kind: "diff_hunk", filePath: host.dataset.path, hunkId: host.dataset.hunk, lineStart: dl(range.startContainer), lineEnd: dl(range.endContainer), rect };
  }
  if (kind === "doc") return { text, kind: "file_selection", filePath: host.dataset.path || undefined, artifactId: host.dataset.artifact, version: Number(host.dataset.artifactVersion) || undefined, rect };
  return null;
}

function closePop(): void {
  const el = document.getElementById("hl-pop");
  const mic = el?.querySelector<HTMLElement>('[data-act="hl-mic"]');
  if (mic && isDictating(mic)) stopMic(true);
  el?.remove(); snap = null;
}

function openPop(s: Snap): void {
  closePop();
  snap = s;
  const el = document.createElement("div");
  el.className = "hl-pop"; el.id = "hl-pop"; el.setAttribute("data-testid", "highlight-popover"); el.setAttribute("role", "dialog"); el.setAttribute("aria-label", "Reply to selected text");
  el.innerHTML = `<div class="hl-quote">${esc(s.text.length > 180 ? s.text.slice(0, 180) + "..." : s.text)}</div>
    <div class="spoken-editor"><textarea class="field" id="hl-text" rows="2" placeholder="Add a note, or leave it empty" aria-label="Your note"></textarea><button type="button" class="field-mic" data-mic data-act="hl-mic" aria-label="Dictate a note" aria-pressed="false">${icon("mic", 17)}</button></div>
    <div class="hl-row">
      <button class="btn-sec btn-sm" data-act="hl-quote">Quote in chat</button><button class="btn-sec btn-sm" data-act="hl-batch">Add to batch</button><button class="btn-cta btn-sm" data-act="hl-send">Send</button><button class="x-btn" data-act="hl-close" aria-label="Close">${icon("x", 12)}</button></div>`;
  document.getElementById("pop-host")!.appendChild(el);
  const w = Math.min(340, window.innerWidth - 16);
  const r = s.rect;
  const mobile = window.innerWidth <= 860;
  if (!mobile) {
    el.style.width = w + "px";
    el.style.left = Math.max(8, Math.min(r.left, window.innerWidth - w - 8)) + "px";
    const below = r.bottom + 10; const h = el.offsetHeight;
    el.style.top = (below + h > window.innerHeight ? Math.max(8, r.top - h - 10) : below) + "px";
  }
}

function pendingFields(c: Snap, body: string, voice: string | null): Partial<ReviewComment> {
  return { targetKind: c.kind, quoteText: c.text, filePath: c.filePath ?? null, hunkId: c.hunkId ?? null, lineStart: c.lineStart ?? null, lineEnd: c.lineEnd ?? null, artifactId: c.artifactId ?? null, version: c.version, body: body || (c.kind === "thread_quote" ? "(quoted)" : "(see selection)"), voiceTranscript: voice };
}

async function saveSelection(send: boolean): Promise<void> {
  const original = snap;
  if (!original || original.saving) return;
  const field = $<HTMLTextAreaElement>("#hl-text");
  const note = field?.value.trim() ?? "";
  original.saving = true;
  if (field) field.readOnly = true;
  const c = await createComment(pendingFields(original, note, original.voice ?? null));
  original.saving = false;
  if (field) field.readOnly = false;
  if (!c || snap !== original) return;
  closePop();
  window.getSelection()?.removeAllRanges();
  if (send) await sendBatch([c.id]);
  else toast(`Saved to your review notes (${drafts().length}).`);
}

export function initReview(): void {
  initReplyEditor();
  let currentThread = state.threadId;
  const reset = () => { if (rv.inline) stopMic(true); rv.inline = null; clearTimeout(selTimer); if (snap) closePop(); };
  on("project-reset", () => { rv.receipt = undefined; rv.comments = []; reset(); });
  on("worktree-reset", reset);
  on("nav", () => { if (currentThread !== state.threadId) { currentThread = state.threadId; reset(); } });
  document.addEventListener("input", (event) => {
    const input = event.target as HTMLTextAreaElement;
    if (input.id === "inline-text" && rv.inline) rv.inline.body = input.value;
  });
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
  document.addEventListener("keydown", (e) => { if (e.key === "Escape" && snap && !e.defaultPrevented) { closePop(); e.preventDefault(); } });
  document.addEventListener("mousedown", (e) => { const p = document.getElementById("hl-pop"); if (p && !p.contains(e.target as Node)) { /* selection change will decide */ } });

  acts["hl-close"] = () => closePop();
  acts["hl-mic"] = (b) => {
    const field = $<HTMLTextAreaElement>("#hl-text"), original = snap;
    if (field && original && !original.saving) toggleMic(b, field, (v) => { original.voice = v; }, () => snap === original && field.isConnected);
  };
  acts["hl-quote"] = () => {
    if (!snap) return;
    const note = $<HTMLTextAreaElement>("#hl-text")?.value.trim() ?? "";
    state.chips.push({ kind: "quote", label: snap.text.slice(0, 40), value: "quote:" + Date.now(), text: snap.text } as any);
    if (!document.getElementById("prompt")) emit("outputs-exit-big", "nav");
    document.body.classList.remove("m-rp");
    emit("composer"); closePop();
    const ta = document.getElementById("prompt") as HTMLTextAreaElement | null;
    if (ta) { if (note) ta.value = [ta.value, note].filter(Boolean).join("\n\n"); ta.dispatchEvent(new Event("input")); queueMicrotask(() => ta.focus()); }
    toast("Quote added to your message.");
  };
  acts["hl-batch"] = () => saveSelection(false);
  acts["hl-send"] = async () => {
    if (!snap) return;
    if (focusGuard()) return;
    if (!state.threadId) { toast("Open a chat first, so your note has somewhere to go.", true); return; }
    const owner = state.artifacts.find((a) => a.id === snap?.artifactId)?.threadId;
    if (owner && owner !== state.threadId) { toast("Open the original chat to send this note.", true); return; }
    await saveSelection(true);
  };
  acts["send-batch"] = async () => { if (focusGuard()) return; await sendBatch(); };
  acts["clear-drafts"] = async () => {
    const pending = drafts();
    if (pending.length && await confirmBox("Clear draft notes?", "This deletes the unsent review notes for this chat.", "Clear")) {
      for (const c of pending) if (drafts().some((note) => note.id === c.id)) await removeComment(c.id);
    }
  };
  acts["del-comment"] = (b) => void removeComment(b.dataset.id!);
  acts["cmt-open"] = (b) => {
    rv.inline = { kind: b.dataset.kind as CommentKind, filePath: b.dataset.path, hunkId: b.dataset.hunk || undefined, lineStart: b.dataset.line ? Number(b.dataset.line) : undefined, lineEnd: b.dataset.line ? Number(b.dataset.line) : undefined };
    emit("inline");
    setTimeout(() => document.getElementById("inline-text")?.focus(), 30);
  };
  acts["inline-cancel"] = () => { rv.inline = null; stopMic(true); emit("inline"); };
  acts["inline-mic"] = (b) => {
    const field = $<HTMLTextAreaElement>("#inline-text"), original = rv.inline;
    if (field && original && !original.saving) toggleMic(b, field, (v) => { original.voice = v; }, () => rv.inline === original && field.isConnected);
  };
  acts["inline-save"] = async () => {
    const i = rv.inline; const t = $<HTMLTextAreaElement>("#inline-text"); if (!i || !t) return;
    const body = t.value.trim(); if (!body) { toast("Write a note first.", true); return; }
    if (i.saving) return;
    i.saving = true;
    const c = await createComment({ targetKind: i.kind, filePath: i.filePath ?? null, hunkId: i.hunkId ?? null, lineStart: i.lineStart ?? null, lineEnd: i.lineEnd ?? null, body, voiceTranscript: i.voice ?? null });
    i.saving = false;
    if (c && rv.inline === i && i.body?.trim() === body) { stopMic(true); rv.inline = null; emit("inline"); toast("Saved to your review notes."); }
  };
  void get; void activeThread;
}

