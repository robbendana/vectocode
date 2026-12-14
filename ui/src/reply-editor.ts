import { acts } from "./actions";
import { sendReply, type ReplyTarget } from "./composer";
import { esc, icon } from "./dom";
import { stopReading } from "./duet";
import { focusGuard } from "./guard";
import { translated as tr } from "./i18n";
import { isDictating, isTranscribing, stopMic, toggleMic } from "./mic";
import { workOwner } from "./modes";
import { createComment } from "./review";
import { activeThread, emit, on, state, toast } from "./state";
import "./reply-editor.css";

interface Point { path: number[]; offset: number }
interface Passage {
  source: ReplyTarget; owner: string; key: string; route: string;
  start: Point; end: Point; original: string;
}
interface Popup extends Passage {
  el: HTMLElement; host: HTMLElement; range: Range; mic: HTMLButtonElement;
  field?: HTMLTextAreaElement; pending: boolean; stale: boolean;
}
const sourceSelector = "#thread-col [data-reply-source]";
const modal = () => document.querySelector("dialog[open], .overlay-bg, #settings-layer:not([hidden])");
const highlight = "vc-reply";
const requestRoute = () => JSON.stringify([state.model, state.gear, state.effort, state.shield]);
let pop: Popup | undefined;
// Retain a few dismissed drafts in this tab only. A draft is restored only
// for a selection in the very same message, copy, chat and source revision.
const drafts = new Map<string, { revision: string; text: string }>();
let observe: ResizeObserver | undefined;
let frame = 0;

function pointIn(root: Node, node: Node, offset: number): Point {
  const path = [];
  while (node !== root && node.parentNode) {
    path.unshift(Array.prototype.indexOf.call(node.parentNode.childNodes, node));
    node = node.parentNode;
  }
  return { path, offset };
}

function sourceRow(node: Node) {
  return (node instanceof Element ? node : node.parentElement)?.closest<HTMLElement>(sourceSelector);
}

function capture(): void {
  if (pop?.field || modal() || !state.threadId || state.view !== "chat") return;
  const sel = window.getSelection();
  if (!sel || sel.rangeCount !== 1 || sel.isCollapsed) { if (pop && !pop.el.contains(document.activeElement)) dismiss(); return; }
  const range = sel.getRangeAt(0).cloneRange();
  const host = sourceRow(range.startContainer);
  const selection = sel.toString().replace(/\r\n?/g, "\n");
  if (!host || host !== sourceRow(range.endContainer) || !selection.trim()) { dismiss(); return; }
  const msg = state.messages.find(m => m.id === host.dataset.replySource);
  if (!msg || (msg.threadId && msg.threadId !== state.threadId)) { dismiss(); return; }
  const start = pointIn(host, range.startContainer, range.startOffset);
  const end = pointIn(host, range.endContainer, range.endOffset);
  const owner = workOwner();
  const key = JSON.stringify([owner, msg.id, start, end, selection]);
  if (pop?.key === key && pop.host === host) return;
  dismiss();
  const source = { messageId: msg.id, expectedContent: msg.content, selection,
    projectId: state.projectId || "default", threadId: state.threadId, worktree: state.worktree };
  const el = document.createElement("div");
  el.id = "reply-pop";
  el.className = "reply-pop";
  el.dataset.testid = "highlight-popover";
  el.setAttribute("role", "group");
  el.setAttribute("aria-label", tr("Selected passage"));
  el.innerHTML = `<button data-act="reply-open" title="Reply to selection (Enter)" aria-keyshortcuts="Enter">
    ${icon("reply",16)} <span>Reply</span></button><i></i>${micButton()}`;
  document.getElementById("pop-host")!.append(el);
  pop = { host, range, el, mic: el.querySelector("button[data-act=reply-mic]")!, pending: false, stale: false,
    source, start, end, key, original: range.toString().replace(/\r\n?/g, "\n"), owner, route: requestRoute() };
  observe?.disconnect();
  observe = new ResizeObserver(schedule);
  observe.observe(el);
  observe.observe(document.getElementById("thread-scroll")!);
  place(pop);
}

const micButton = () => `<button type="button" data-act="reply-mic" aria-label="Dictate reply locally" aria-pressed="false"
  title="Dictate reply locally">${icon("mic",16)}</button>`;

function current(p: Popup) {
  if (p !== pop || p.stale || p.owner !== workOwner() || state.view !== "chat" || !p.host.isConnected) return false;
  const msg = state.messages.find(m => m.id === p.source.messageId);
  return !!msg && msg.content === p.source.expectedContent && (!msg.threadId || msg.threadId === p.source.threadId);
}

function dismiss(keep = false, restore = false) {
  const p = pop;
  if (!p) return;
  pop = undefined;
  observe?.disconnect();
  if (isDictating(p.mic) || isTranscribing(p.mic)) stopMic(true);
  if (p.field) {
    drafts.delete(p.key);
    if (keep && p.field.value.trim()) {
      drafts.set(p.key, { revision: p.source.expectedContent, text: p.field.value });
      if (drafts.size > 8) drafts.delete(drafts.keys().next().value!);
    }
  }
  CSS.highlights?.delete(highlight);
  p.el.remove();
  if (restore && p.host.isConnected) {
    window.getSelection()?.removeAllRanges();
    p.host.focus({ preventScroll: true });
  }
}

function mark(p: Popup) {
  if (CSS.highlights && typeof Highlight !== "undefined") CSS.highlights.set(highlight, new Highlight(p.range));
}

// Rendered markdown spans can be replaced on every run refresh. Restore the
// exact boundary nodes, never search for the first copy of matching text.
function reanchor() {
  const p = pop;
  if (!p) return;
  if (p.owner !== workOwner() || state.view !== "chat" || modal()) { dismiss(true); return; }
  const host = Array.from(document.querySelectorAll<HTMLElement>(sourceSelector))
    .find(row => row.dataset.replySource === p.source.messageId);
  if (host) p.host = host;
  if (host && current(p)) {
    try {
      const at = (point: Point) => point.path.reduce<Node>((n, i) => n.childNodes[i], host);
      const range = document.createRange();
      range.setStart(at(p.start), p.start.offset);
      range.setEnd(at(p.end), p.end.offset);
      if (range.toString().replace(/\r\n?/g, "\n") === p.original) {
        p.range = range;
        if (p.field) mark(p);
        schedule();
        return;
      }
    } catch { /* The new DOM no longer contains the original passage. */ }
  }
  if (!p.field) { dismiss(); return; }
  p.stale = true;
  CSS.highlights?.delete(highlight);
  if (isDictating(p.mic) || isTranscribing(p.mic)) stopMic(true);
  lock(p);
  report(p, "The message or chat changed. Select the passage again.");
}

function schedule() {
  if (!frame) frame = requestAnimationFrame(() => {
    frame = 0;
    if (pop) place(pop);
  });
}

function place(p: Popup) {
  const sc = document.getElementById("thread-scroll")?.getBoundingClientRect();
  if (!sc || sc.width < 1 || sc.height < 1) { dismiss(true); return; }
  const view = window.visualViewport;
  const left = Math.max(view?.offsetLeft ?? 0, sc.left) + 8;
  const right = Math.min((view?.offsetLeft ?? 0) + (view?.width ?? innerWidth), sc.right) - 8;
  const top = Math.max(view?.offsetTop ?? 0, sc.top) + 6;
  const bottom = Math.min((view?.offsetTop ?? 0) + (view?.height ?? innerHeight), sc.bottom) - 6;
  p.el.style.maxWidth = Math.max(0, right - left) + "px";
  p.el.style.maxHeight = Math.max(72, bottom - top) + "px";
  const rects = Array.from(p.range.getClientRects()).filter(r => r.width && r.bottom >= top && r.top <= bottom);
  if (!rects.length && !p.field) { p.el.style.visibility = "hidden"; return; }
  p.el.style.visibility = "";
  const first = rects[0] ?? p.host.getBoundingClientRect();
  const last = rects.at(-1) ?? first;
  const { offsetWidth: w, offsetHeight: h } = p.el;
  const above = first.top - h - 9;
  const below = last.bottom + 9;
  const y = above >= top || (below + h > bottom && first.top - top > bottom - last.bottom) ? above : below;
  // A visually continuous line may contain many text and emphasis nodes.
  // Center on that line rather than the first small word before a bold span.
  const line = rects.filter(r => r.top < first.bottom && r.bottom > first.top);
  const middle = line.length ? (Math.min(...line.map(r => r.left)) + Math.max(...line.map(r => r.right))) / 2
    : first.left + first.width / 2;
  const x = middle - w / 2;
  p.el.style.left = Math.round(Math.max(left, Math.min(x, right - w))) + "px";
  p.el.style.top = Math.round(Math.max(top, Math.min(y, bottom - h))) + "px";
}

function report(p: Popup, text: string) {
  const status = p.el.querySelector<HTMLElement>("[role=status]");
  if (status) status.textContent = tr(text);
}

function lock(p: Popup) {
  const disabled = p.stale || p.pending;
  if (p.field) p.field.readOnly = p.pending;
  for (const button of p.el.querySelectorAll("button")) {
    if (button.dataset.act === "reply-close") button.disabled = p.pending;
    else if (button.dataset.act === "reply-send") button.disabled = disabled || !p.field?.value.trim();
    else button.disabled = disabled;
  }
}

function edit(p: Popup) {
  if (!current(p) || p.field) return;
  if ([...p.source.selection].length > 6000 || new TextEncoder().encode(p.source.expectedContent).length > 262144) {
    toast("Select up to 6,000 characters in a message under 256 KiB.", true); return;
  }
  p.el.classList.add("reply-edit");
  p.el.setAttribute("role", "dialog");
  p.el.setAttribute("aria-label", tr("Reply to selected text"));
  p.el.innerHTML = `<div class="reply-top">
      <blockquote tabindex="0" translate="no">${esc(p.source.selection)}</blockquote>
      <button data-act="reply-close" aria-label="Cancel reply" title="Cancel reply (Esc)">${icon("x",15)}</button></div>
    <textarea id="reply-note" rows="2" aria-label="Your reply" placeholder="Write a reply…" autocomplete="off"></textarea>
    <div role="status"></div><div class="mic-slot"></div>
    <div class="reply-actions"><button data-act="reply-quote" title="Quote in chat" aria-label="Quote in chat">${icon("compose",15)}</button>
      <button data-act="reply-batch" title="Add to batch" aria-label="Add to batch">${icon("layers",15)}</button>
      <span></span>${micButton()}
      <button data-act="reply-send" title="Send reply (Enter)" aria-keyshortcuts="Enter" aria-label="Send reply">${icon("up",16)}</button>
    </div>`;
  p.field = p.el.querySelector("textarea")!;
  p.mic = p.el.querySelector("button[data-act=reply-mic]")!;
  const saved = drafts.get(p.key);
  if (saved?.revision === p.source.expectedContent) p.field.value = saved.text;
  lock(p);
  mark(p);
  place(p);
  p.field.focus({ preventScroll: true });
}

function dictate(p: Popup) {
  if (!current(p) || p.pending) return;
  if (!p.field) edit(p);
  if (!p.field) return;
  if (isTranscribing()) { report(p, "Wait for transcription to finish."); return; }
  if (isDictating() && !isDictating(p.mic)) { report(p, "Finish the other dictation first."); return; }
  if (!isDictating(p.mic)) stopReading();
  toggleMic(p.mic, p.field, undefined, () => current(p) && !p.pending, true);
}

async function perform(p: Popup, action: "quote" | "batch" | "send") {
  if (!current(p) || !p.field || p.pending || modal() || focusGuard()) return;
  if (isTranscribing(p.mic)) { report(p, "Wait for transcription to finish."); return; }
  if (isDictating(p.mic)) { report(p, "Stop dictation and review your reply first."); return; }
  const note = p.field.value.trim();
  if (action === "send" && !note) return;
  if (action === "send" && requestRoute() !== p.route) {
    report(p, "The model, mode or permissions changed. Reopen your reply to review."); return;
  }
  if (action === "quote") {
    const prompt = document.querySelector<HTMLTextAreaElement>("#prompt");
    if (!prompt || !activeThread()) return;
    state.chips.push({ kind: "quote", label: p.source.selection.slice(0,40), value: "quote:" + Date.now(), text: p.source.selection });
    emit("composer");
    if (note) { prompt.value = [prompt.value,note].filter(Boolean).join("\n\n"); prompt.dispatchEvent(new Event("input")); }
    dismiss();
    prompt.focus();
    return;
  }
  p.pending = true;
  lock(p);
  report(p, action === "send" ? "Sending…" : "Saving…");
  const ok = action === "send" ? await sendReply(p.source, note) :
    !!await createComment({ targetKind: "thread_quote", quoteText: p.source.selection, body: note || "(quoted)" });
  if (ok && drafts.get(p.key)?.text.trim() === note) drafts.delete(p.key);
  if (pop !== p) return;
  if (ok) {
    dismiss(false, true);
    if (action === "batch") toast("Saved to review notes.");
    return;
  }
  p.pending = false;
  lock(p);
  if (!p.stale) report(p, "Reply kept. Check this chat before retrying.");
  p.field.focus({ preventScroll: true });
}

function keyboard(e: KeyboardEvent) {
  if (e.defaultPrevented || e.isComposing || modal()) return;
  const target = e.target as HTMLElement;
  if (e.key === "Escape" && pop && !pop.pending) {
    e.preventDefault(); dismiss(false, true); return;
  }
  const host = target.matches(sourceSelector) ? target : null;
  const sel = window.getSelection();
  if (host && sel && e.shiftKey && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
    e.preventDefault();
    const right = e.key === "ArrowRight";
    if (!sel.anchorNode || !host.contains(sel.anchorNode)) {
      const range = document.createRange(); range.selectNodeContents(host); range.collapse(right);
      sel.removeAllRanges(); sel.addRange(range);
    }
    const previous = sel.getRangeAt(0).cloneRange();
    sel.modify("extend", right ? "forward" : "backward", e.ctrlKey || e.metaKey ? "word" : "character");
    if (!host.contains(sel.focusNode)) { sel.removeAllRanges(); sel.addRange(previous); }
    capture();
    return;
  }
  if (e.shiftKey || e.ctrlKey || e.altKey || e.metaKey || e.repeat) return;
  if (pop && target === pop.field && e.key === "Enter") {
    e.preventDefault();
    void perform(pop, "send"); return;
  }
  if (!host && target !== document.body && target !== document.documentElement) return;
  if (e.key === "Tab" && pop && !pop.field && !pop.el.style.visibility) {
    e.preventDefault(); pop.el.querySelector("button")?.focus(); return;
  }
  if (e.key !== "Enter" || pop?.field) return;
  if (host && sel && (sel.isCollapsed || !sel.anchorNode || !host.contains(sel.anchorNode))) {
    const range = document.createRange(); range.selectNodeContents(host);
    sel.removeAllRanges(); sel.addRange(range);
  }
  if (sel?.isCollapsed) return;
  capture();
  if (pop && !pop.el.style.visibility) { e.preventDefault(); edit(pop); }
}

export function replyToMessage(host: HTMLElement) {
  const sel = window.getSelection();
  if (!sel || !host.isConnected || modal() || pop?.pending) return;
  dismiss(true);
  const range = document.createRange();
  range.selectNodeContents(host);
  sel.removeAllRanges();
  sel.addRange(range);
  capture();
  if (pop && pop.host === host) edit(pop);
}

export function initReplyEditor() {
  acts["reply-open"] = () => { if (pop) edit(pop); };
  acts["reply-mic"] = () => { if (pop) dictate(pop); };
  acts["reply-close"] = () => { if (!pop?.pending) dismiss(false, true); };
  acts["reply-send"] = async () => { if (pop) await perform(pop, "send"); };
  acts["reply-quote"] = async () => { if (pop) await perform(pop, "quote"); };
  acts["reply-batch"] = async () => { if (pop) await perform(pop, "batch"); };
  let selecting = false;
  document.addEventListener("pointerdown", e => {
    if (pop?.el.contains(e.target as Node)) return;
    dismiss(true);
    selecting = true;
  });
  document.addEventListener("pointerup", () => { if (selecting) capture(); selecting = false; });
  document.addEventListener("pointercancel", () => { selecting = false; });
  document.addEventListener("selectionchange", () => { if (!selecting && !pop?.el.contains(document.activeElement)) capture(); });
  document.addEventListener("input", e => { if (pop && pop.field === e.target) { lock(pop); report(pop, ""); } });
  document.addEventListener("keydown", keyboard);
  document.addEventListener("scroll", () => { if (pop) schedule(); }, true);
  window.addEventListener("resize", schedule);
  window.visualViewport?.addEventListener("resize", schedule);
  window.addEventListener("pagehide", () => { dismiss(); drafts.clear(); });
  on("thread", reanchor);
  on("nav", reanchor);
  on("project-reset", () => dismiss(true));
  on("worktree-reset", () => dismiss(true));
}
