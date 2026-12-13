import { renderProjectChecks } from "./project-checks";
import { atLatest, mountThreadTravel } from "./thread-travel";
import { initThreadContent, organizeAnswer } from "./thread-content";
import { initMessageActions, messageRow, deletedRow } from "./message-actions";
import { initSummary, summaryButton } from "./summary";
import { showDetailedSteps } from "./appearance";
import { esc, icon, markSvg } from "./dom";
import { state, emit, on, activeThread, activeProject, toast, needsAttention } from "./state";
import { buildComposer, composerEl, renderComposer, setDraft, focusPrompt } from "./composer";
import { acts } from "./actions";
import { openThread, patchThread, deleteThread, refreshThread, loadWork, loadThreads, runSummaryText, runOpen, latestWorkers } from "./data";
import { post } from "./api";
import { askText, confirmBox, openAddProject, openRegisteredFolder, openRunHandoff, handoffModels } from "./overlays";
import { canBrowse, pickFolder } from "./native";
import { renderSettings } from "./settings-view";
import { renderExtensions } from "./extensions-view";
import { renderSchedules } from "./schedules-view";
import type { Message, ThreadRun, VoiceTranscriptCard } from "./types";
import { ox, selected, bigHtml, fitAll, openReviewWorkspace } from "./outputs";
import { showPanel } from "./panels";
import { renderMarkdownHtml, plainWithLinks } from "./markdown";
import { fmtMinSec, liveVoiceMessages } from "./voice";
import { translated, getLang } from "./i18n";
import { modeFor, modeLabel } from "./modes";

const root = () => document.getElementById("center")!;
let windowFocusedAt = 0;

function voiceTranscriptCardHtml(m: Message): string {
  const card: VoiceTranscriptCard | undefined = m.meta?.transcriptCard;
  const sid = card?.sessionId ?? m.meta?.sessionId ?? "";
  const dur = card ? fmtMinSec(card.durationSec) : "";
  const startClock = card?.startedAt
    ? new Date(card.startedAt).toLocaleTimeString([], { hour: "numeric", minute: "2-digit", hour12: true })
    : "";
  const sub = [startClock, dur].filter(Boolean).join(" · ");
  const title = card?.summaryTitle ?? (m.content || "Voice call summary");
  const bullets = card?.turns?.length ? [] : card?.bullets ?? [];
  return `<div class="vt-card" data-testid="voice-transcript-card" data-session-id="${esc(sid)}">
    <div class="vt-top-row">
      <div class="vt-top-left">
        <span class="vt-ic-box" aria-hidden="true">${icon("transcript", 16)}</span>
        <div class="vt-top-meta">
          <div class="vt-title">${esc(translated("Voice transcript"))}</div>
          ${sub ? `<div class="vt-sub">${esc(sub)}</div>` : ""}
        </div>
      </div>
      <button class="vt-open-pill" data-testid="voice-transcript-open" data-act="open-transcript" data-session-id="${esc(sid)}">${esc(translated("Open"))}</button>
    </div>
    <div class="vt-body">
      <div class="vt-sum">${esc(title)}</div>
      ${bullets.length ? `<ul class="vt-bullets">${bullets.map((b) => `<li>${esc(b)}</li>`).join("")}</ul>` : ""}
    </div>
  </div>`;
}

function needsNotice(m: Message) {
  return !!m.meta?.error || Number(m.meta?.exitCode || 0)!==0 ||
    /error|fail|denied|approval|warning|blocked|exception|permission|rechazado|advertencia|permiso/i.test(String(m.meta?.status||"")+" "+m.content);
}

function msgHtml(m: Message): string {
  const c = esc(m.content);
  switch (m.kind) {
    case "compaction": return `<div class="divider-line compact" role="separator">${c}</div>`;
    case "voice_divider": {
      const stop = m.meta?.phase === "stop" || /^Stopped voice chat/i.test(m.content || "");
      return `<div class="divider-line voice-div" role="separator" data-testid="${stop ? "voice-divider-stop" : "voice-divider-start"}"><span class="vd-mid">${stop ? "" : icon("mic", 12)}<span>${c}</span></span></div>`;
    }
    case "voice_transcript": return voiceTranscriptCardHtml(m);
    case "voice_turn": {
      const human = m.role === "user";
      const when = m.createdAt && Number.isFinite(Date.parse(m.createdAt))
        ? new Date(m.createdAt).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : "";
      return `<div class="voice-line ${human ? "user-turn" : ""}" data-voice-line="${esc(m.id)}" data-interim="${!!m.meta?.interim}">
        <div class="voice-byline">${icon(human ? "mic" : "wave", 13)}<b>${human ? esc(translated("You")) : "VectoCode"}</b>
          <span>${esc(translated(m.meta?.interim ? "Transcribing…" : "Voice"))}</span><time>${esc(when)}</time></div>
        <div class="${human ? "user-bubble" : "lead-text"}" data-voice-words>${c}</div>
      </div>`;
    }
    case "worker_trace": {
      const lines = (m.content ?? "").split("\n"); const who = m.meta?.worker && !(lines[0] ?? "").startsWith(m.meta.worker) ? `${esc(m.meta.worker)} ` : "";
      return `<div class="worker-line"><button data-act="toggle-worker" aria-expanded="false">${icon("chevr", 13, "arrow")}<span class="ell">${who}${esc(lines[0])}</span></button><div class="detail">${c}</div></div>`;
    }
    case "shell": {
      const command=String(m.meta?.command || "");
      const output=command.length>68 ? esc(command)+"\n"+c : c;
      if (!showDetailedSteps() && !needsNotice(m) && (command.length>68 || m.content.length > 640 || m.content.split("\n").length > 6 || /\S{96}|\d{24}/.test(m.content))) {
        return `<details class="viewer thread-log"><summary>${icon("term",12)} ${esc(command.length>68 ? command.slice(0,67)+"…" : command || "Command output")} · ${m.content.split("\n").length} lines</summary><pre tabindex="0">${output}</pre></details>`;
      }
      return `<div class="viewer" role="region" aria-label="Command output"><div class="viewer-h"><span class="rf-path">${icon("term", 12)}<span class="ell">${esc(m.meta?.command ?? "command")}</span></span></div><pre>${output}</pre></div>`;
    }
    case "review_checkpoint": return reviewCard(m);
    case "review_feedback": return `<div class="review-note"><div class="rn-h">${icon("pin", 12)}<span>Review notes sent</span></div><div class="rn-b">${c}</div></div>`;
    case "plan": {
      const md = renderMarkdownHtml(m.content ?? "");
      return md ? `<div class="lead-text plan-block" style="white-space:normal">${md}</div>` : `<div class="lead-text plan-block">${c}</div>`;
    }
    default:
      if (m.role === "user") return `<div class="user-turn"><div class="user-bubble">${plainWithLinks(m.content??"")}</div></div>`;
      if (m.role === "system") return `<div class="sys-line">${c}</div>`;
      if (m.role === "worker") return `<div class="worker-line"><button data-act="toggle-worker" aria-expanded="false">${icon("chevr", 13, "arrow")}<span class="ell">${esc((m.content ?? "").split("\n")[0])}</span></button><div class="detail">${c}</div></div>`;
      {
        const md = renderMarkdownHtml(m.content ?? "");
        return md ? `<div class="lead-text" style="white-space:normal">${md}</div>` : `<div class="lead-text">${c}</div>`;
      }
  }
}

const cleanTag = (v?: string | null): string => {
  const s = (v ?? "").trim();
  return !s || s.toLowerCase() === "default" ? "" : s;
};

function reviewCard(m: Message): string {
  if (m.meta?.decision) {
    const d = cleanTag(String(m.meta.decision)) || "reviewed";
    const cls = d === "approved" ? "green" : d === "rejected" ? "red" : "blue";
    return `<div class="review-box"><div class="rev-head"><span class="ell">${esc(m.content)}</span><span class="badge ${cls}">${esc(d.replace(/_/g, " "))}</span></div>${m.meta.note ? `<div class="rev-note">${esc(m.meta.note)}</div>` : ""}<div class="btn-row"><button class="btn-ghost btn-sm" data-act="open-outputs">Open Review</button></div></div>`;
  }
  const files: { path: string; added: number; removed: number }[] = m.meta?.files ?? [];
  const triageId = m.meta?.triageId;
  const item = triageId
    ? state.triage.find((entry) => entry.id === triageId)
    : state.triage.find((entry) => entry.threadId === m.threadId && needsAttention(entry));
  const tri = item?.id ?? "";
  const pending = item && needsAttention(item);
  const status = pending ? "Needs attention" : item?.status === "approved" ? "Approved" : item?.status === "rejected" ? "Rejected" : item?.status === "changes_requested" ? "Changes requested" : "Review";
  return `<div class="review-box armed" data-review="${esc(tri)}" data-review-token="${esc(item?.reviewToken ?? "")}">
    <div class="rev-head"><span class="ell">${esc(m.content || "Review this work")}</span><span class="badge ${pending ? "vecto" : ""}">${status}</span></div>
    ${files.length ? `<div class="rev-files">${files.map((f) => `<div class="rf-row"><span class="rf-path">${icon("file", 13)}<span class="mono ell">${esc(f.path)}</span></span><span class="rf-stat"><span class="rf-plus">+${f.added}</span><span class="rf-minus">-${f.removed}</span></span></div>`).join("")}</div>` : ""}
    ${m.meta?.proof ? `<div class="rev-note">${esc(m.meta.proof)}</div>` : ""}
    <div class="btn-row">${pending ? `<button class="btn-cta btn-ok" data-act="review-act" data-action="approve" data-tri="${esc(tri)}" ${item?.reviewToken === "unavailable" ? 'disabled title="Refresh and inspect this working copy before approving."' : ""}>Approve</button><button class="btn-sec" data-act="review-act" data-action="request_changes" data-tri="${esc(tri)}">Request changes</button><button class="btn-ghost btn-danger" data-act="review-act" data-action="reject" data-tri="${esc(tri)}">Reject</button>` : ""}<button class="btn-ghost" data-act="show-changes">See changes</button></div></div>`;
}

function runMetaHtml(r: ThreadRun): string {
  const prov = cleanTag(r.provider);
  const label = [modeLabel(r.gear), prov].filter(Boolean).join(" · ");
  const tooltip = esc([label, r.model].filter(Boolean).join(" · "));
  return `<span class="run-route" title="${tooltip}" aria-label="${tooltip}" tabindex="0">${icon(modeFor(r.gear)?.glyph ?? "quick", 16, "compact-glyph")}${r.handoffSourceId ? '<span class="run-meta-txt" title="Uses the result of an earlier run in this conversation">Follow-up</span>' : ""}<span class="run-meta-txt mono">${esc(label)}</span></span>` +
    (r.id.startsWith("run_fleet_") ? `<button class="compact-action btn-sec btn-sm" data-act="fleet-run" data-id="${esc(r.id)}" title="Map" aria-label="Map">${icon("orchestrate",16,"compact-glyph")}<span>${translated("Map")}</span></button>` : "") +
    (r.gear === "VectoFlow" && r.status === "running" ? `<button class="compact-action btn-sec btn-sm" data-act="run-plan" data-id="${esc(r.id)}" title="Plan" aria-label="Plan">${icon("plan",16,"compact-glyph")}<span>${translated("Plan")}</span></button>` : "") +
    (r.status !== "running" ? `<button class="compact-action btn-sec btn-sm" data-act="run-checks" data-id="${esc(r.id)}" title="Checks" aria-label="Checks">${icon("checkc",16,"compact-glyph")}<span>${translated("Checks")}</span></button>` : "") +
    (r.status === "running" ? `<button class="compact-action btn-sec btn-sm run-cancel" data-testid="run-cancel" data-act="run-cancel" data-id="${esc(r.id)}" title="Stop" aria-label="Stop">${icon("stop",16,"compact-glyph")}<span>Stop</span></button>` : "");
}

function runBodyHtml(r: ThreadRun): string {
  const tools = r.toolEvents ?? [];
  const workers = latestWorkers(r);
  return `${workers.length ? `<div class="live-workers">${workers.map((w) => {
      const meta = [cleanTag(w.provider), cleanTag(w.worktree)].filter(Boolean).join(" · ");
      return `<div class="live-wk" tabindex="0" title="${esc([w.worker,meta,w.summary || w.status].filter(Boolean).join(' · '))}" data-status="${esc(w.status)}"><span class="live-wk-name">${esc(w.worker)}</span>${meta ? `<span class="live-wk-meta">${esc(meta)}</span>` : ""}<span class="ell wk-sum">${esc(w.summary || w.status)}</span></div>`;
    }).join("")}</div>` : ""}` +
    `${tools.length ? `<div class="live-tools">${tools.map((t) => `<div class="live-tool-row" tabindex="0" title="${esc([t.name,t.detail,t.status].filter(Boolean).join(' · '))}" data-testid="live-tool-row" data-status="${esc(t.status)}"><span class="lt-dot" aria-hidden="true"></span><span class="mono lt-name">${esc(t.name)}</span><span class="lt-detail ell">${esc(t.detail)}</span><span class="lt-st">${esc(t.status)}</span></div>`).join("")}</div>` : ""}` +
    `<div class="live-run-delta" data-run-delta="${esc(r.id)}">${esc(r.outputText || (r.status === "running" ? "Working on your reply..." : r.error || "No details recorded yet."))}</div>` +
    `${r.error ? `<div class="live-run-err">${esc(r.error)}</div>` : ""}` +
    `${r.status === "completed" && r.outputText?.trim() && handoffModels(r).length ? `<button class="compact-action btn-sec btn-sm run-handoff" type="button" data-act="run-handoff" data-id="${esc(r.id)}" title="Continue with another model" aria-label="Continue with another model">${icon("arrowr",16,"compact-glyph")}<span>Continue with another model</span></button>` : ""}`;
}

const bodyMarkup=new WeakMap<HTMLElement,string>();
function runCardEl(existing: HTMLElement | undefined, r: ThreadRun, isPrimary: boolean): HTMLElement {
  const open = runOpen(r);
  const card = existing ?? document.createElement("div");
  card.className = `live-run-card ${open ? "open" : ""}`;
  card.dataset.runId = r.id;
  card.dataset.status = r.status;
  if (isPrimary) card.setAttribute("data-testid", "live-stream-card");
  else card.removeAttribute("data-testid");

  const markup=runBodyHtml(r);
  if (!existing) {
    card.innerHTML = `<div class="live-run-head">
        <button class="live-run-toggle" data-act="toggle-run" data-id="${esc(r.id)}" aria-expanded="${open}">
          ${icon("chevr", 13, "arrow")}
          <span class="ell" data-run-summary="${esc(r.id)}">${esc(runSummaryText(r))}</span>
        </button>
        <div class="live-run-meta">${runMetaHtml(r)}</div>
      </div>
      <div class="live-run-body">${markup}</div>`;
  } else {
    const sum = card.querySelector<HTMLElement>(`[data-run-summary="${CSS.escape(r.id)}"]`);
    if (sum) sum.textContent = runSummaryText(r);
    const meta = card.querySelector<HTMLElement>(".live-run-meta");
    if (meta) meta.innerHTML = runMetaHtml(r);
    const body = card.querySelector<HTMLElement>(".live-run-body");
    if (body && bodyMarkup.get(card)!==markup) {
      const scroll = body.scrollTop;
      body.innerHTML = markup;
      body.scrollTop = scroll;
    }
  }
  bodyMarkup.set(card,markup);
  const tog = card.querySelector<HTMLElement>('[data-act="toggle-run"]');
  if (tog) {
    tog.title = runSummaryText(r);
    tog.setAttribute("aria-expanded", String(open));
    if (isPrimary) tog.setAttribute("data-testid", "live-stream-toggle");
    else tog.removeAttribute("data-testid");
  }
  return card;
}

function htmlNodes(html: string): Node[] {
  const tpl = document.createElement("template");
  tpl.innerHTML = html;
  return Array.from(tpl.content.childNodes);
}

// A saved card is the canonical, masked version of a finished session.
// Project its turns into the timeline without creating more chat messages.
function conversationWithVoice(messages: Message[]): Message[] {
  const cards = new Set<string>();
  const turns = new Set<string>();
  const inline: Message[] = [];
  for (const message of messages) {
    const meta = message.meta;
    const turnId = meta?.voiceTurnId ?? (message.kind === "voice_turn" && meta?.turnId);
    if (turnId) turns.add(JSON.stringify([meta?.voiceSessionId ?? meta?.sessionId, message.role, turnId]));
    if (message.kind !== "voice_transcript") continue;
    const card: VoiceTranscriptCard | undefined = meta?.transcriptCard;
    if (!card?.sessionId || !Array.isArray(card.turns)) continue;
    cards.add(card.sessionId);
    card.turns.forEach((turn, index) => {
      if (!turn.text || !["user", "assistant"].includes(turn.role)) return;
      const turnId = turn.turnId || String(index);
      inline.push({ id: `voice-${card.sessionId}-${turn.role}-${turnId}`, kind: "voice_turn",
        threadId: message.threadId, role: turn.role, content: turn.text,
        createdAt: turn.timestamp || card.startedAt || message.createdAt,
        meta: { sessionId: card.sessionId, turnId } });
    });
  }
  for (const row of liveVoiceMessages()) if (!cards.has(row.meta?.sessionId)) inline.push(row);
  for (const row of inline) {
    const key = JSON.stringify([row.meta?.sessionId, row.role, row.meta?.turnId]);
    if (!turns.has(key)) { messages.push(row); turns.add(key); }
  }
  return messages;
}

function updateVoiceLines(): void {
  const col = document.getElementById("thread-col");
  if (!col) return;
  const rows = liveVoiceMessages();
  // Leave running code, selections and keyboard focus intact between partials.
  const last = rows.at(-1);
  const partial = last?.meta?.interim && col.querySelector<HTMLElement>(`[data-interim="true"][data-voice-line="${CSS.escape(last.id)}"] [data-voice-words]`);
  if (!partial) { renderThread(); return; }
  const scroll = col.parentElement!;
  const nearBottom = atLatest(scroll);
  partial.textContent = last!.content;
  if (nearBottom) scroll.scrollTop = scroll.scrollHeight;
}

// Keep unchanged, saved answer nodes mounted while a run is polling. Even
// reattaching the same iframe or player resets its document or playback.
const answerKeys = new WeakMap<HTMLElement,string>();
export function renderThread(): void {
  const col = document.getElementById("thread-col");
  if (!col) return;
  const sc = col.parentElement!;
  const nearBottom = atLatest(sc);
  const groups = new Map(Array.from(col.querySelectorAll<HTMLDetailsElement>("details.thread-activity"),el=>[el.dataset.log,el.open]));
  const openLogs = new Set(Array.from(col.querySelectorAll<HTMLElement>("details[data-log][open], .worker-line.open[data-log]"),el=>el.dataset.log));
  const previousAnswers = new Map<string,HTMLElement>();
  for (const row of col.querySelectorAll<HTMLElement>(":scope > .answer[data-message]")) {
    previousAnswers.set(row.dataset.message!,row);
  }
  const owner = [state.projectId, state.worktree, state.threadId, activeThread()?.archived, state.demo, getLang(), showDetailedSteps()];
  const existingCards = new Map<string, HTMLElement>();
  col.querySelectorAll<HTMLElement>(".live-run-card[data-run-id]").forEach((el) => { existingCards.set(el.dataset.runId!, el); });
  const seenVt = new Set<string>();
  const seenVd = new Set<string>();
  const raw = [...state.messages, ...state.notes].filter((m) => {
    if (m.kind?.startsWith("voice_") && m.threadId && m.threadId !== state.threadId) return false;
    if (m.kind === "voice_transcript") {
      const sid = m.meta?.transcriptCard?.sessionId ?? m.meta?.sessionId ?? m.id;
      if (seenVt.has(sid)) return false;
      seenVt.add(sid); return true;
    }
    if (m.kind === "voice_divider") {
      const ph = m.meta?.phase ?? (/^Stopped/i.test(m.content || "") ? "stop" : "start");
      const key = `${m.meta?.sessionId ?? m.content}:${ph}`;
      if (seenVd.has(key)) return false;
      seenVd.add(key); return true;
    }
    return true;
  });
  const rank = (m: Message) => m.kind === "voice_divider" ? (m.meta?.phase === "stop" || m.meta?.event === "stop" || /^Stopped/i.test(m.content) ? 2 : -1)
    : m.kind === "voice_transcript" ? 3 : 0;
  const all = conversationWithVoice(raw).sort((a, b) =>
    (Date.parse(a.createdAt ?? "") || 0) - (Date.parse(b.createdAt ?? "") || 0) || rank(a) - rank(b));
  const runs = state.runs;
  const primaryId = [...runs].reverse().find((r) => r.status === "running")?.id ?? runs[runs.length - 1]?.id ?? "";
  const placed = new Set<string>();
  const nodes: Node[] = [];
  const authored = new Set(state.messages);
  const replies = new Map<string, Message[]>();
  for (const msg of state.messages) {
    const id = msg.meta?.replyTo?.messageId;
    if (id && (!msg.threadId || msg.threadId === state.threadId)) {
      if (!replies.has(id)) replies.set(id, []);
      replies.get(id)!.push(msg);
    }
  }
  for (const m of all) {
    const before = runs.filter((r) => !placed.has(r.id) && (r.finalMessageId === m.id ||
      (m.kind === "voice_turn" && Date.parse(r.startedAt ?? "") <= Date.parse(m.createdAt ?? ""))));
    for (const r of before) { placed.add(r.id); nodes.push(runCardEl(existingCards.get(r.id), r, r.id === primaryId)); }
    if (m.kind === "deleted" && authored.has(m)) {
      nodes.push(deletedRow(m));
      continue;
    }
    const key = authored.has(m) && m.role==="assistant" && m.id
      ? JSON.stringify([owner,m.id,m.role,m.kind,m.content,m.createdAt,m.threadId,m.meta?.pinned,m.meta?.reaction,replies.get(m.id)?.length]) : "";
    const previous=previousAnswers.get(m.id);
    if (key && previous && answerKeys.get(previous)===key) {
      nodes.push(previous);
      previousAnswers.delete(m.id);
      continue;
    }
    const parts = htmlNodes(msgHtml(m));
    if ((m.kind==="shell" || m.kind==="worker_trace") && parts[0] instanceof HTMLElement) {
      const log=parts[0];
      log.dataset.log=JSON.stringify([state.threadId,m.id]);
      if (!needsNotice(m)) log.dataset.quiet="true";
      if (log instanceof HTMLDetailsElement && openLogs.has(log.dataset.log)) log.open=true;
      if (log.matches(".worker-line") && (showDetailedSteps() || needsNotice(m) || openLogs.has(log.dataset.log))) {
        log.classList.add("open");
        log.querySelector("button")?.setAttribute("aria-expanded","true");
      }
    }
    if ((m.role === "assistant" || m.role === "user") && (m.kind === "chat" || m.kind === "plan")) {
      for (const part of parts) if (part instanceof HTMLElement) organizeAnswer(part);
    }
    // Bind only saved author messages, never a live delta, tool trace, voice
    // transcript or locally optimistic post that lacks a stable message ID.
    if (authored.has(m) && m.id && !m.id.startsWith("local-") && (!m.threadId || m.threadId === state.threadId)
        && (m.role === "assistant" || m.role === "user") && (m.kind === "chat" || m.kind === "plan")) {
      const row = parts.find(n => n instanceof HTMLElement) as HTMLElement | undefined;
      const text = row?.matches(".lead-text") ? row : row?.querySelector<HTMLElement>(".user-bubble");
      if (row && text) {
        const wrapper = messageRow(m, row, replies.get(m.id) ?? []);
        parts[parts.indexOf(row)] = wrapper;
        if (key) answerKeys.set(wrapper,key);
        text.dataset.replySource = m.id;
        text.tabIndex = 0;
        text.translate = false;
        text.setAttribute("aria-keyshortcuts", "Enter");
        text.setAttribute("aria-description", translated("Select a passage or press Enter to reply to this message."));
      }
    }
    nodes.push(...parts);
  }
  const trailing = runs.filter((r) => !placed.has(r.id));
  for (const r of trailing) nodes.push(runCardEl(existingCards.get(r.id), r, r.id === primaryId));
  if (state.busy && !runs.some((r) => r.status === "running")) nodes.push(...htmlNodes('<div class="sys-line" aria-live="polite">Working...</div>'));
  // Group only consecutive routine records. A reply, approval, error or run
  // boundary always ends a group. Keep a reader’s disclosure open on polls.
  if (!showDetailedSteps()) {
    const quiet=(n:Node)=>n instanceof HTMLElement && n.dataset.quiet==="true";
    for (let i=0; i<nodes.length;) {
      if (!quiet(nodes[i])) { i++; continue; }
      let end=i+1;
      while (end<nodes.length && quiet(nodes[end])) end++;
      if (end-i<3) { i=end; continue; }
      const group=document.createElement("details");
      group.className="thread-activity";
      group.dataset.log="group:"+ (nodes[i] as HTMLElement).dataset.log;
      group.open=groups.get(group.dataset.log) ?? nodes.slice(i,end).some(n=>
        n instanceof HTMLElement && openLogs.has(n.dataset.log));
      const summary=document.createElement("summary");
      summary.textContent=getLang()==="es" ? `${end-i} pasos de trabajo` : `${end-i} work steps`;
      group.append(summary,...nodes.splice(i,end-i,group));
      i++;
    }
  }
  const retained = new Set(nodes);
  for (const old of Array.from(col.childNodes)) if (!retained.has(old)) old.remove();
  let cursor = col.firstChild;
  for (const node of nodes) {
    if (node === cursor) cursor = cursor.nextSibling;
    else col.insertBefore(node,cursor);
  }
  if (nearBottom) sc.scrollTop = sc.scrollHeight;
  const t = activeThread();
  if (t) {
    const head = document.getElementById("th-title");
    if (head) { head.title = headLabel(); head.innerHTML = headTitle(); }
    const pinBtn = document.querySelector<HTMLElement>('.thread-head [data-act="pin-thread"]');
    if (pinBtn) {
      const pinLbl = `${t.pinned ? "Unpin" : "Pin"} this chat`;
      pinBtn.querySelector("span")!.textContent = t.pinned ? "Unpin" : "Pin";
      pinBtn.classList.toggle("on", !!t.pinned);
      pinBtn.setAttribute("aria-pressed", String(!!t.pinned));
      pinBtn.setAttribute("title", pinLbl);
      pinBtn.setAttribute("aria-label", pinLbl);
    }
    const archBtn = document.querySelector<HTMLElement>('.thread-head [data-act="archive-thread"]');
    if (archBtn) {
      const archLbl = `${t.archived ? "Restore" : "Archive"} this chat`;
      archBtn.querySelector("span")!.textContent = t.archived ? "Restore" : "Archive";
      archBtn.classList.toggle("on", !!t.archived);
      archBtn.setAttribute("aria-pressed", String(!!t.archived));
      archBtn.setAttribute("title", archLbl);
      archBtn.setAttribute("aria-label", archLbl);
    }
  }
}

// Only real chats enter this window's history. A blank draft is never recreated in
// another project when navigating between previously opened conversations.
const visited: string[] = [];
let position = -1;
function recordVisit(id: string): void {
  if (visited[position] === id) return;
  visited.splice(position + 1, Infinity, id);
  if (visited.length > 80) visited.shift();
  position = visited.length - 1;
}
function historyIndex(direction: number): number {
  if (!state.threadId && direction > 0) return -1;
  const start = state.threadId ? position + direction : position;
  for (let index = start; index >= 0 && index < visited.length; index += direction) {
    if (visited[index] !== state.threadId && state.threads.some(t => t.id === visited[index])) return index;
  }
  return -1;
}
function arrows(): string {
  return `<div class="chat-history">${[-1, 1].map(direction => {
    const index = historyIndex(direction);
    const title = direction < 0 ? "Previous chat" : "Next chat";
    const target = state.threads.find(t => t.id === visited[index]);
    return `<button type="button" class="wb-btn" data-act="chat-history" data-direction="${direction}" aria-label="${title}" title="${esc(target ? title + " · " + target.title : title)}" ${index < 0 ? "disabled" : ""}>${icon(direction < 0 ? "back" : "forward", 15)}</button>`;
  }).join("")}</div>`;
}

function headLabel(): string {
  return [activeProject()?.name, activeThread()?.title || "New Chat"].filter(Boolean).join(" / ");
}

function headTitle(): string {
  const t = activeThread(); const p = activeProject();
  return `${p ? `<span class="th-sub ell" title="${esc(p.name)}">${esc(p.name)}</span><span class="th-slash" aria-hidden="true">/</span>` : ""}
    <span class="ell" title="${esc(headLabel())}">${esc(t?.title || "New Chat")}</span>`;
}

function quickPillsHtml(): string {
  if (!activeProject()) {
    return `<div class="quick-pills" data-testid="quick-pills" role="group" aria-label="Quick start">
      <button type="button" class="quick-pill" data-act="quick-pick-folder" title="Pick a folder on my PC" aria-label="Pick a folder on my PC">${icon("folder", 13)}<span>Pick a folder on my PC</span></button>
      <button type="button" class="quick-pill" data-act="open-set-sec" data-sec="github" title="Connect GitHub" aria-label="Connect GitHub">${icon("github", 13)}<span>Connect GitHub</span></button>
      <button type="button" class="quick-pill" data-act="voice-toggle" title="Start a voice check-in" aria-label="Start a voice check-in">${icon("wave", 13)}<span>Start a voice check-in</span></button>
      <button type="button" class="quick-pill" data-act="open-set-sec" data-sec="connectors" title="Explore connectors" aria-label="Explore connectors">${icon("plug", 13)}<span>Explore connectors</span></button>
    </div>`;
  }
  return `<div class="quick-pills" data-testid="quick-pills" role="group" aria-label="Quick start">
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Review my recent changes and explain what was updated in plain English." title="Review my recent changes" aria-label="Review my recent changes">${icon("checkc", 13)}<span>Review my recent changes</span></button>
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Explain what this project does and how it is organized in plain everyday English." title="Explain this project plainly" aria-label="Explain this project plainly">${icon("help", 13)}<span>Explain this project plainly</span></button>
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Help me plan a new feature step by step. Start by asking me what I want to build." title="Plan a new feature" aria-label="Plan a new feature">${icon("layers", 13)}<span>Plan a new feature</span></button>
    <button type="button" class="quick-pill" data-act="voice-toggle" title="Start a voice check-in" aria-label="Start a voice check-in">${icon("wave", 13)}<span>Start a voice check-in</span></button>
  </div>`;
}

let disposeTravel: (() => void) | undefined;

let reviewScroll: { thread: string | null; top: number } | undefined;
export function renderCenter(): void {
  const r = root();
  const comp = composerEl();
  const layer = document.getElementById("settings-layer")!;
  const settingsOpen = state.view === "settings" || state.view === "extensions";
  document.querySelectorAll<HTMLElement>("#app > .winbar, #app > .workspace").forEach(el => { el.inert = settingsOpen; });
  if (settingsOpen) {
    if (layer.hidden) {
      // Preserve the current conversation, scroll position and draft behind the dialog.
      r.querySelector("#page")?.removeAttribute("id");
      layer.innerHTML = `<div class="page-scroll" id="page" role="dialog" aria-modal="true" aria-label="Settings"></div>`;
      layer.hidden = false;
    }
    const surface = layer.firstElementChild as HTMLElement;
    surface.setAttribute("aria-label", state.view === "extensions" ? "Extensions" : "Settings");
    if (state.view === "extensions") renderExtensions(surface);
    else renderSettings(surface);
    return;
  }
  disposeTravel?.();
  disposeTravel = undefined;
  const restoreScroll = !layer.hidden ? document.getElementById("thread-scroll")?.scrollTop : undefined;
  if (!layer.hidden) {
    layer.hidden = true;
    layer.replaceChildren();
  }
  document.body.classList.toggle("no-rp", state.view !== "chat");
  if (state.view !== "chat") {
    comp.remove();
    if (state.view === "review" || state.view === "security") {
      const scroll = document.getElementById("thread-scroll");
      if (scroll) reviewScroll = { thread: state.threadId, top: scroll.scrollTop };
      r.innerHTML = '<div id="project-checks"></div>';
      renderProjectChecks(state.view);
      return;
    }
    r.innerHTML = `<div class="page-scroll" id="page"></div>`;
    const page = document.getElementById("page")!;
    renderSchedules(page);
    return;
  }
  const bigArt = ox.big ? selected() : null;
  if (bigArt) { comp.remove(); r.innerHTML = bigHtml(bigArt); requestAnimationFrame(() => fitAll(r)); return; }
  const t = activeThread();
  if (!t) {
    r.innerHTML = `<div class="thread-head">${arrows()}<div class="th-title" id="th-title" title="${esc(headLabel())}">${headTitle()}</div>${summaryButton()}</div><div class="center-void"><div class="hero-lockup">${markSvg(32, "hero-glyph")}
      <h1 class="hero-title">What should we build today?</h1>
      <div class="hero-hint">${icon("monitor", 14)}<span>Choose a project or start a chat without one.</span></div></div>
      <div id="comp-host" class="comp-host" style="width:100%;display:flex;justify-content:center"></div>
      <div id="quick-pills-host" style="width:100%;display:flex;justify-content:center">${quickPillsHtml()}</div>
      <div class="hero-keys" aria-hidden="true"><span><kbd>/</kbd> quick actions</span><span><kbd>@</kbd> files</span><span><kbd>!</kbd> terminal command</span><span><kbd>Ctrl+K</kbd> search</span></div></div>`;
    document.getElementById("comp-host")!.appendChild(comp);
  } else {
    recordVisit(t.id);
    r.innerHTML = `<div class="thread-head">${arrows()}<div class="th-title" id="th-title" title="${esc(headLabel())}">${headTitle()}</div>
      <details class="chat-options">
        <summary class="wb-btn" aria-label="Conversation options" title="Conversation options">${icon("more", 17)}</summary>
        <div class="chat-actions">
          <button class="wb-btn ${t.pinned ? "on" : ""}" data-act="pin-thread" aria-pressed="${!!t.pinned}" aria-label="${t.pinned ? "Unpin" : "Pin"} this chat">${icon("pin", 16)}<span>${t.pinned ? "Unpin" : "Pin"}</span></button>
          <button class="wb-btn" data-act="rename-thread" aria-label="Rename conversation">${icon("edit", 16)}<span>Rename</span></button>
          <button class="wb-btn ${t.archived ? "on" : ""}" data-act="archive-thread" aria-pressed="${!!t.archived}" aria-label="${t.archived ? "Restore" : "Archive"} this chat">${icon("archive", 16)}<span>${t.archived ? "Restore" : "Archive"}</span></button>
          <button class="wb-btn danger" data-act="delete-thread" aria-label="Delete conversation">${icon("trash", 16)}<span>Delete</span></button>
        </div>
      </details>
      ${t.projectId && t.projectId !== "default" ? `<span class="thread-branch" title="${esc(t.worktree && t.worktree !== "main" ? "Safe copy · " + t.worktree : "Main folder · main")}">${icon("branch", 16)}<span class="ell">${esc(t.worktree || "main")}</span></span>` : ""}
      ${summaryButton()}
    </div>
      <div class="thread-stage"><div class="thread-scroll" id="thread-scroll"><div class="thread-col" id="thread-col"></div></div></div>
      <div class="thread-dock" id="comp-host"></div>`;
    document.getElementById("comp-host")!.appendChild(comp);
    renderThread();
    const sc = document.getElementById("thread-scroll")!; sc.scrollTop = restoreScroll ?? (reviewScroll?.thread === t.id ? reviewScroll.top : sc.scrollHeight);
    reviewScroll = undefined;
    disposeTravel = mountThreadTravel(sc);
  }
  renderComposer();
}

export function initCenter(): void {
  initMessageActions();
  initThreadContent();
  const comp = buildComposer();
  void comp;
  on("nav", renderCenter);
  initSummary();
  acts["chat-history"] = async (button) => {
    const index = historyIndex(button.dataset.direction === "-1" ? -1 : 1);
    if (index < 0) return;
    const previous = position;
    position = index;
    const id = visited[index];
    const navigation = openThread(id);
    if (state.threadId !== id) position = previous;
    await navigation;
  };
  const openOptions = () => root().querySelector<HTMLDetailsElement>(".chat-options[open]");
  document.addEventListener("click", (event) => {
    const options = openOptions();
    if (!options || (event.target as Element).closest(".chat-options summary")) return;
    options.open = false;
  });
  document.addEventListener("keydown", (event) => {
    const options = openOptions();
    if (event.key !== "Escape" || !options) return;
    event.preventDefault();
    options.open = false;
    options.querySelector("summary")?.focus();
  });
  on("thread", renderThread);
  on("voice-lines", updateVoiceLines);
  on("projects", () => {
    const host = document.getElementById("quick-pills-host");
    if (host && state.view === "chat" && !activeThread()) {
      host.innerHTML = quickPillsHtml();
      const title = document.getElementById("th-title");
      if (title) { title.title = headLabel(); title.innerHTML = headTitle(); }
    }
  });
  on("outputs", () => { if (ox.big) renderCenter(); });
  acts["quick-pick-folder"] = async () => {
    if (!canBrowse()) { openAddProject(); return; }
    const p = await pickFolder();
    if (!p) return;
    const n = p.split(/[\\/]/).filter(Boolean).pop() || "project";
    try {
      await openRegisteredFolder(n, p);
    } catch (e) {
      toast((e as Error).message || "Could not add that folder.", true);
    }
  };
  acts["quick-prompt"] = (b) => {
    const prompt = b.dataset.prompt || "";
    if (!prompt) return;
    const current = document.querySelector<HTMLTextAreaElement>("#prompt")?.value ?? "";
    setDraft(current ? `${current}\n\n${prompt}` : prompt);
    focusPrompt();
  };
  window.addEventListener("blur", () => { windowFocusedAt = Number.MAX_SAFE_INTEGER; });
  window.addEventListener("focus", () => { windowFocusedAt = Date.now(); });
  acts["toggle-worker"] = (b) => { const w = b.closest(".worker-line")!; const o = w.classList.toggle("open"); b.setAttribute("aria-expanded", String(o)); };
  acts["toggle-run"] = (b) => {
    const id = b.dataset.id!; const card = b.closest<HTMLElement>(".live-run-card");
    // A completion event can change the stored default while the refreshed
    // transcript is in flight. Toggle the state the user can see.
    const open = b.getAttribute("aria-expanded") !== "true";
    state.runExpanded[id] = open;
    card?.classList.toggle("open", open);
    b.setAttribute("aria-expanded", String(open));
    const r = state.runs.find((x) => x.id === id);
    const sum = card?.querySelector<HTMLElement>(`[data-run-summary="${CSS.escape(id)}"]`);
    if (r && sum) sum.textContent = runSummaryText(r);
  };
  acts["run-cancel"] = async (b) => {
    const id = b.dataset.id!; const tid = state.threadId;
    if (!tid || !id) return;
    b.setAttribute("disabled", "true");
    try {
      await post(`/api/threads/${tid}/runs/${id}/cancel`, {});
      const r = state.runs.find((x) => x.id === id);
      if (r) r.status = "canceled";
      state.busy = state.runs.some((x) => x.status === "running");
      toast("Stopped.");
      await refreshThread(tid);
    } catch (e) {
      b.removeAttribute("disabled");
      toast((e as Error).message, true);
    }
  };
  acts["run-handoff"] = (button) => {
    const run = state.runs.find((entry) => entry.id === button.dataset.id);
    if (run && run.status === "completed") openRunHandoff(run);
  };
  acts["rename-thread"] = async () => { const t = activeThread(); if (!t) return; const n = await askText("Rename conversation", "New name", { value: t.title, okLabel: "Save" }); if (n) await patchThread(t.id, { title: n }); renderCenter(); };
  acts["delete-thread"] = async () => { const t = activeThread(); if (!t) return; if (await confirmBox("Delete conversation?", `Delete "${t.title}" permanently from this device? Your project files stay untouched.`, "Delete")) await deleteThread(t.id); };
  acts["open-outputs"] = () => openReviewWorkspace(state.threadId ?? undefined);
  acts["show-changes"] = () => showPanel("changes");
  acts["review-act"] = async (b) => {
    // Window-focus protection: the click that brings the window back to the front must never approve anything.
    if (Date.now() - windowFocusedAt < 700) { toast("Click again to confirm. That click only brought the window forward."); return; }
    const action = b.dataset.action!; const id = b.dataset.tri || "";
    const reviewToken = b.closest<HTMLElement>("[data-review-token]")?.dataset.reviewToken || undefined;
    if (!id) { toast("Open the Work tab to answer this one.", true); state.rpTab = "work"; state.rpOpen = true; emit("rp", "nav"); return; }
    let note = "";
    if (action === "request_changes") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Send back" }); if (!n) return; note = n; }
    try {
      await post(`/api/work/triage/${id}/action`, { action, note, reviewToken });
      toast(action === "approve" ? "Approved." : action === "reject" ? "Rejected." : "Sent back with your note.");
      await loadWork(); await loadThreads(); if (state.threadId) await refreshThread(state.threadId);
    } catch (e) { toast((e as Error).message, true); await loadWork(); }
  };
}





