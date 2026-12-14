import { renderProjectChecks } from "./project-checks";
import { atLatest, mountThreadTravel } from "./thread-travel";
import { initThreadContent, organizeAnswer, toolStatusMarkHtml, workerStatusMarkHtml, userBubbleHtml, handleUserBubbleClick } from "./thread-content";
import { initMessageActions, messageRow, deletedRow } from "./message-actions";
import { initSummary, summaryButton } from "./summary";
import { showDetailedSteps } from "./appearance";
import { esc, icon, markSvg } from "./dom";
import { state, emit, on, activeThread, activeProject, toast, needsAttention, isThreadRunning, syncBusyState } from "./state";
import { buildComposer, composerEl, renderComposer, setDraft, focusPrompt } from "./composer";
import { acts } from "./actions";
import { openThread, patchThread, deleteThread, refreshThread, loadWork, loadThreads, runOpen, latestWorkers } from "./data";
import { post } from "./api";
import { askText, confirmBox, openAddProject, openRegisteredFolder, openRunHandoff, handoffModels } from "./overlays";
import { canBrowse, pickFolder } from "./native";
import { renderSettings } from "./settings-view";
import { renderExtensions } from "./extensions-view";
import { renderSchedules } from "./schedules-view";
import type { Message, Thread, ThreadRun, VoiceTranscriptCard } from "./types";
import { ox, selected, bigHtml, fitAll, openReviewWorkspace } from "./outputs";
import { showPanel } from "./panels";
import { renderMarkdownHtml, plainWithLinks } from "./markdown";
import { fmtMinSec, liveVoiceMessages } from "./voice";
import { translated, getLang } from "./i18n";
import { renderGuidedSetup } from "./fleet";

function syncGuidedSetup(): void {
  const host = document.getElementById("guided-setup-host");
  if (!host) return;
  const prevPhase = host.dataset.phase ?? "none";
  renderGuidedSetup(host);
  const nextPhase = host.dataset.phase ?? "none";
  if (nextPhase !== "none" && nextPhase !== prevPhase) {
    const sc = document.getElementById("thread-scroll");
    if (sc) sc.scrollTop = sc.scrollHeight;
  }
}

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
      if (m.role === "user") return userBubbleHtml(m, plainWithLinks(m.content ?? ""));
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
    <div class="btn-row">${pending ? `<button class="btn-cta review-approve-btn" data-act="review-act" data-action="approve" data-tri="${esc(tri)}" ${item?.reviewToken === "unavailable" ? 'disabled title="Refresh and inspect this working copy before approving."' : ""}>Approve</button><button class="btn-sec review-changes-btn" data-act="review-act" data-action="request_changes" data-tri="${esc(tri)}">Request changes</button><button class="btn-ghost btn-danger review-reject-btn" data-act="review-act" data-action="reject" data-tri="${esc(tri)}">Reject</button>` : ""}<button class="btn-ghost" data-act="show-changes">See changes</button></div></div>`;
}

type RunWithMeta = ThreadRun & {
  requestMessageId?: string | null;
  gitEvidence?: { status?: string | null } | null;
};

const runStartClock = new Map<string, number>();
let liveElapsedTimer: number | undefined;

function elapsedMsFor(r: ThreadRun): number {
  if (r.status !== "running") {
    if (typeof r.elapsedMs === "number" && r.elapsedMs > 0) return r.elapsedMs;
    const s = r.startedAt ? Date.parse(r.startedAt) : NaN;
    const f = r.finishedAt ? Date.parse(r.finishedAt) : NaN;
    if (Number.isFinite(s) && Number.isFinite(f) && f >= s) return f - s;
    return 0;
  }
  let start = runStartClock.get(r.id);
  if (start === undefined) {
    const parsed = r.startedAt ? Date.parse(r.startedAt) : NaN;
    start = Number.isFinite(parsed) ? parsed : Date.now();
    runStartClock.set(r.id, start);
  }
  return Math.max(0, Date.now() - start);
}

function formatElapsed(ms: number): string {
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}s`;
  const totalSec = Math.floor(ms / 1000);
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return `${mins}m ${secs}s`;
}

function shortBasename(detail?: string): string {
  const s = (detail ?? "").trim();
  if (!s || s.includes("\n") || s.length > 180) return "";
  const token = s.split(/\s+/)[0]?.replace(/^["'`]|["'`,;:]$/g, "") ?? "";
  if (!/[\\/.]/.test(token)) return "";
  const base = token.split(/[\\/]/).filter(Boolean).pop() ?? "";
  return base && base.length <= 36 ? base : "";
}

function humanizeToolAction(name: string, detail?: string): string {
  const es = getLang() === "es";
  const combined = `${name} ${detail ?? ""}`.toLowerCase();
  const services: [RegExp, string][] = [
    [/\bnotion\b/, "Notion"],
    [/\bgithub\b/, "GitHub"],
    [/\b(google[_ -]?drive|gdrive)\b/, "Google Drive"],
    [/\bgmail\b/, "Gmail"],
    [/\b(google[_ -]?calendar|gcal)\b/, "Google Calendar"],
    [/\bgoogle\b/, "Google Workspace"],
    [/\bfigma\b/, "Figma"],
    [/\bcanva\b/, "Canva"],
    [/\blinear\b/, "Linear"],
    [/\bslack\b/, "Slack"],
    [/\bsupabase\b/, "Supabase"],
    [/\bvercel\b/, "Vercel"],
    [/\bstripe\b/, "Stripe"],
    [/\bcloudflare\b/, "Cloudflare"],
    [/\b(jira|atlassian)\b/, "Jira"],
  ];
  for (const [re, label] of services) {
    if (re.test(combined)) return es ? `Consultando ${label}…` : `Checking ${label}…`;
  }
  const low = name.toLowerCase();
  const mcpMatch = /^mcp__([a-z0-9_-]+)__/i.exec(name);
  if (mcpMatch) {
    const srv = mcpMatch[1].replace(/[-_]+/g, " ").replace(/\b\w/g, (c) => c.toUpperCase());
    return es ? `Consultando ${srv}…` : `Checking ${srv}…`;
  }
  if (/browser|playwright|puppeteer|chrome/.test(low)) return es ? "Revisando el navegador…" : "Checking browser…";
  if (/web[_-]?search|fetch|browse|tavily|brave|exa/.test(low)) return es ? "Buscando en la web…" : "Searching the web…";
  if (/read|view|cat|open_file/.test(low)) {
    const file = shortBasename(detail);
    return file ? (es ? `Leyendo ${file}…` : `Reading ${file}…`) : (es ? "Leyendo archivos…" : "Reading files…");
  }
  if (/edit|write|replace|patch|create_file|apply/.test(low)) {
    const file = shortBasename(detail);
    return file ? (es ? `Actualizando ${file}…` : `Updating ${file}…`) : (es ? "Actualizando archivos…" : "Updating files…");
  }
  if (/command|shell|bash|terminal|exec|run/.test(low)) return es ? "Ejecutando comando…" : "Running command…";
  if (/grep|search|find|glob|list/.test(low)) return es ? "Buscando en el proyecto…" : "Searching workspace…";
  const cleaned = name.replace(/[_.-]+/g, " ").trim();
  return cleaned ? `${cleaned.charAt(0).toUpperCase()}${cleaned.slice(1)}…` : (es ? "Trabajando…" : "Working…");
}

function compactOneLine(raw: string, maxLen = 120): string {
  const cleaned = raw
    .replace(/\r?\n+/g, " ")
    .replace(/^[#>*\-\s]+/, "")
    .replace(/\s{2,}/g, " ")
    .trim();
  if (!cleaned) return "";
  return cleaned.length > maxLen ? `${cleaned.slice(0, maxLen - 1).trimEnd()}…` : cleaned;
}

function liveActivityHeadline(r: ThreadRun): string {
  const es = getLang() === "es";
  const workers = latestWorkers(r);
  const helperSuffix = workers.length
    ? ` · ${workers.length} ${workers.length === 1 ? (es ? "ayudante" : "helper") : (es ? "ayudantes" : "helpers")}`
    : "";
  const activeWorker = [...workers].reverse().find((w) => w.status === "running");
  if (activeWorker?.worker === "planner") return `${es ? "Planeando" : "Planning"}${helperSuffix}`;
  if (activeWorker?.worker === "executor") return `${es ? "Construyendo" : "Building"}${helperSuffix}`;
  const activeTool = [...(r.toolEvents ?? [])].reverse().find((t) => t.status === "running");
  if (activeTool || activeWorker || r.outputText?.trim()) {
    return `${es ? "Trabajando" : "Working"}${helperSuffix}`;
  }
  return `${es ? "Pensando" : "Thinking"}${helperSuffix}`;
}

function liveDetailSubtitle(r: ThreadRun): string {
  const es = getLang() === "es";
  const activeTool = [...(r.toolEvents ?? [])].reverse().find((t) => t.status === "running");
  if (activeTool) return humanizeToolAction(activeTool.name, activeTool.detail);
  const activeWorker = [...latestWorkers(r)].reverse().find((w) => w.status === "running");
  if (activeWorker) {
    const line = compactOneLine(activeWorker.summary ?? "", 76);
    if (line) return line.endsWith("…") || line.endsWith("...") ? line : `${line}…`;
  }
  if (r.thinkingText?.trim() && !r.outputText?.trim()) {
    const lines = r.thinkingText.trim().split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
    const tail = compactOneLine(lines[lines.length - 1] ?? "", 76);
    return tail || (es ? "Pensando…" : "Thinking…");
  }
  if (r.outputText?.trim()) return es ? "Escribiendo respuesta…" : "Writing reply…";
  return es ? "Pensando…" : "Thinking…";
}

function completedRunSummary(r: ThreadRun): string {
  const es = getLang() === "es";
  const tools = r.toolEvents?.length ?? 0;
  const status = r.status === "canceled"
    ? (es ? "Detenido" : "Stopped")
    : r.status === "error"
      ? "Error"
      : (es ? "Listo" : "Finished");
  const steps = r.status !== "error" && tools > 0
    ? `${tools} ${tools === 1 ? (es ? "paso" : "step") : (es ? "pasos" : "steps")}`
    : "";
  const ms = elapsedMsFor(r);
  const duration = ms > 0 ? formatElapsed(ms) : "";
  return [status, steps, duration].filter(Boolean).join(" · ");
}

function runCardOpen(r: ThreadRun): boolean {
  const choice = state.runExpanded[r.id];
  if (choice !== undefined) return choice;
  if (showDetailedSteps()) return true;
  if (r.status === "error") return false;
  return runOpen(r);
}

function requestMessageForRun(r: ThreadRun): Message | undefined {
  const reqId = (r as RunWithMeta).requestMessageId;
  if (reqId) {
    const exact = state.messages.find((m) => m.id === reqId);
    if (exact) return exact;
  }
  if (r.finalMessageId) {
    const idx = state.messages.findIndex((m) => m.id === r.finalMessageId);
    for (let i = idx - 1; i >= 0; i--) {
      if (state.messages[i].role === "user") return state.messages[i];
    }
  }
  const runTs = Date.parse(r.startedAt ?? "");
  if (Number.isFinite(runTs)) {
    for (let i = state.messages.length - 1; i >= 0; i--) {
      const m = state.messages[i];
      if (m.role !== "user") continue;
      const mTs = Date.parse(m.createdAt ?? "");
      if (Number.isFinite(mTs) && mTs <= runTs) return m;
    }
  }
  return undefined;
}

function isGuidedRun(r: ThreadRun): boolean {
  const req = requestMessageForRun(r);
  return !!req?.content?.trimStart().startsWith("[guided:");
}

function shouldShowRunChecks(r: ThreadRun): boolean {
  if (r.status === "running") return false;
  const pid = activeThread()?.projectId ?? state.projectId;
  if (!pid || pid === "default") return false;
  if (isGuidedRun(r)) return false;
  const hasReview = state.messages.some((m) => m.kind === "review_checkpoint" && m.meta?.runId === r.id);
  const gitStatus = (r as RunWithMeta).gitEvidence?.status;
  if (r.status === "completed" && gitStatus === "unavailable" && !hasReview && r.gear !== "VectoFlow") {
    return false;
  }
  if (r.gear === "Orchestrator" || r.gear === "VectoFlow" || r.gear === "VectoHive") return true;
  if (r.id.startsWith("run_fleet_") || r.id.startsWith("run_goal_")) return true;
  if ((r.toolEvents?.length ?? 0) > 0 || latestWorkers(r).length > 0) return true;
  return hasReview;
}

function syncLiveTimers(): void {
  const running = state.runs.filter((r) => r.status === "running");
  const hasMountedRunning = running.length > 0 && !!document.querySelector('#thread-col .live-run-card[data-status="running"]');
  if (!hasMountedRunning) {
    if (liveElapsedTimer !== undefined) {
      clearInterval(liveElapsedTimer);
      liveElapsedTimer = undefined;
    }
    return;
  }
  if (liveElapsedTimer !== undefined) return;
  liveElapsedTimer = window.setInterval(() => {
    const activeCards = document.querySelectorAll<HTMLElement>('#thread-col .live-run-card[data-status="running"]');
    if (!activeCards.length) {
      clearInterval(liveElapsedTimer);
      liveElapsedTimer = undefined;
      return;
    }
    for (const card of activeCards) {
      const id = card.dataset.runId;
      const run = id ? state.runs.find((x) => x.id === id) : undefined;
      if (!run || !id) continue;
      const el = card.querySelector<HTMLElement>(`[data-run-elapsed="${CSS.escape(id)}"]`);
      if (el) el.textContent = formatElapsed(elapsedMsFor(run));
      const act = card.querySelector<HTMLElement>(`[data-run-activity="${CSS.escape(id)}"]`);
      if (act) {
        const next = liveActivityHeadline(run);
        if (act.textContent !== next) act.textContent = next;
      }
      const sub = card.querySelector<HTMLElement>(`[data-run-sub="${CSS.escape(id)}"]`);
      if (sub) {
        const nextSub = liveDetailSubtitle(run);
        if (sub.textContent !== nextSub) sub.textContent = nextSub;
      }
    }
  }, 100);
}

function syncLiveThinking(): void {
  const col = document.getElementById("thread-col");
  if (!col) return;
  let needsFullRender = false;
  for (const r of state.runs) {
    if (r.status !== "running") continue;
    const card = col.querySelector<HTMLElement>(`.live-run-card[data-run-id="${CSS.escape(r.id)}"]`);
    if (!card) { needsFullRender = true; break; }
    const act = card.querySelector<HTMLElement>(`[data-run-activity="${CSS.escape(r.id)}"]`);
    if (act) act.textContent = liveActivityHeadline(r);
    const elap = card.querySelector<HTMLElement>(`[data-run-elapsed="${CSS.escape(r.id)}"]`);
    if (elap) elap.textContent = formatElapsed(elapsedMsFor(r));
    const sub = card.querySelector<HTMLElement>(`[data-run-sub="${CSS.escape(r.id)}"]`);
    if (sub) sub.textContent = liveDetailSubtitle(r);
    if (r.thinkingText?.trim()) {
      const box = card.querySelector<HTMLElement>(`[data-run-thinking="${CSS.escape(r.id)}"]`);
      if (box) box.textContent = r.thinkingText.trim();
      else needsFullRender = true;
    }
  }
  if (needsFullRender) renderThread();
  else syncLiveTimers();
}

function runMetaHtml(r: ThreadRun): string {
  return (r.id.startsWith("run_fleet_") ? `<button class="compact-action btn-ghost btn-sm" data-act="fleet-run" data-id="${esc(r.id)}" title="Map" aria-label="Map">${icon("orchestrate",15,"compact-glyph")}<span>${translated("Map")}</span></button>` : "") +
    (r.gear === "VectoFlow" && r.status === "running" ? `<button class="compact-action btn-ghost btn-sm" data-act="run-plan" data-id="${esc(r.id)}" title="Plan" aria-label="Plan">${icon("plan",15,"compact-glyph")}<span>${translated("Plan")}</span></button>` : "") +
    (shouldShowRunChecks(r) ? `<button class="compact-action btn-ghost btn-sm run-checks-btn" data-act="run-checks" data-id="${esc(r.id)}" title="Checks" aria-label="Checks">${icon("checkc",15,"compact-glyph")}<span>${translated("Checks")}</span></button>` : "") +
    (r.status === "running" ? `<button class="compact-action btn-ghost btn-sm run-cancel" data-testid="run-cancel" data-act="run-cancel" data-id="${esc(r.id)}" title="Stop" aria-label="Stop">${icon("stop",15,"compact-glyph")}<span>Stop</span></button>` : "");
}

function workerLabelFor(w: ReturnType<typeof latestWorkers>[number]): string {
  const es = getLang() === "es";
  if (w.worker === "planner") return w.status === "running" ? (es ? "Planeando" : "Planning") : (es ? "Planeado" : "Planned");
  if (w.worker === "executor") return w.status === "running" ? (es ? "Construyendo" : "Building") : (es ? "Construido" : "Built");
  return w.worker;
}

function runBodyHtml(r: ThreadRun, settledTools?: Set<string>, settledWorkers?: Set<string>): string {
  const tools = r.toolEvents ?? [];
  const workers = latestWorkers(r);
  const thinking = r.thinkingText?.trim() ?? "";
  const rawOutput = r.outputText?.trim() ?? "";
  const deltaText = r.status === "running" || !r.finalMessageId ? rawOutput : "";
  return `${workers.length ? `<div class="live-workers">${workers.map((w) => {
      const isPairRole = w.worker === "planner" || w.worker === "executor";
      const label = workerLabelFor(w);
      const wt = cleanTag(w.worktree);
      const meta = isPairRole
        ? (cleanTag(w.model) || cleanTag(w.provider))
        : [cleanTag(w.provider), cleanTag(w.model), cleanTag(w.effort), wt && wt !== "main" ? wt : ""].filter(Boolean).join(" · ");
      const sum = compactOneLine(w.summary || (isPairRole ? "" : w.status), 120);
      const wkSettled = w.status === "completed" && !!settledWorkers?.has(w.worker);
      return `<div class="live-wk" tabindex="0" title="${esc([label, meta, sum || w.status].filter(Boolean).join(" · "))}" data-status="${esc(w.status)}">${workerStatusMarkHtml(w.status, wkSettled)}<span class="live-wk-name">${esc(label)}</span>${meta ? `<span class="live-wk-meta">${esc(meta)}</span>` : ""}${sum ? `<span class="ell wk-sum">${esc(isPairRole ? `— ${sum}` : sum)}</span>` : ""}</div>`;
    }).join("")}</div>` : ""}` +
    `${tools.length ? `<div class="live-tools">${tools.map((t, idx) => {
      const toolKey = `${idx}:${t.name}:${t.detail}`;
      const toolSettled = t.status === "done" && !!settledTools?.has(toolKey);
      return `<div class="live-tool-row" tabindex="0" title="${esc([t.name,t.detail,t.status].filter(Boolean).join(' · '))}" data-testid="live-tool-row" data-status="${esc(t.status)}">${toolStatusMarkHtml(t.status, toolSettled)}<span class="mono lt-name">${esc(t.name)}</span><span class="lt-detail ell">${esc(compactOneLine(t.detail ?? "", 96))}</span><span class="lt-st">${esc(t.status)}</span></div>`;
    }).join("")}</div>` : ""}` +
    `${thinking ? `<div class="vc-live-thinking"><div class="vc-live-thinking-head">${esc(getLang() === "es" ? "Razonamiento" : "Thinking")}</div><div class="vc-live-thinking-body" data-run-thinking="${esc(r.id)}">${esc(thinking)}</div></div>` : ""}` +
    `<div class="live-run-delta" data-run-delta="${esc(r.id)}">${esc(deltaText)}</div>` +
    `${r.status === "completed" && rawOutput && handoffModels(r).length ? `<button class="compact-action btn-ghost btn-sm run-handoff" type="button" data-act="run-handoff" data-id="${esc(r.id)}" title="Continue with another model" aria-label="Continue with another model">${icon("arrowr",15,"compact-glyph")}<span>Continue with another model</span></button>` : ""}`;
}

function runToggleInnerHtml(r: ThreadRun): string {
  if (r.status === "running") {
    return `${icon("chevr", 12, "arrow")}<span class="vc-live-dot" aria-hidden="true"></span><span class="ell vc-live-activity" data-run-activity="${esc(r.id)}">${esc(liveActivityHeadline(r))}</span><span class="vc-live-sep" aria-hidden="true">·</span><span class="vc-live-elapsed mono" data-run-elapsed="${esc(r.id)}">${esc(formatElapsed(elapsedMsFor(r)))}</span>`;
  }
  return `${icon("chevr", 12, "arrow")}<span class="ell" data-run-summary="${esc(r.id)}">${esc(completedRunSummary(r))}</span>`;
}

const bodyMarkup = new WeakMap<HTMLElement, string>();
const cardSettledTools = new WeakMap<HTMLElement, Set<string>>();
const cardSettledWorkers = new WeakMap<HTMLElement, Set<string>>();

function runCardEl(existing: HTMLElement | undefined, r: ThreadRun, isPrimary: boolean): HTMLElement {
  const open = runCardOpen(r);
  const card = existing ?? document.createElement("div");
  card.className = `live-run-card ${open ? "open" : ""}`;
  card.dataset.runId = r.id;
  card.dataset.status = r.status;
  if (isPrimary) card.setAttribute("data-testid", "live-stream-card");
  else card.removeAttribute("data-testid");

  const workers = latestWorkers(r);
  const settledTools = cardSettledTools.get(card) ?? new Set<string>();
  const settledWorkers = cardSettledWorkers.get(card) ?? new Set<string>();
  const markup = runBodyHtml(r, settledTools, settledWorkers);
  const liveSub = r.status === "running" ? liveDetailSubtitle(r) : "";
  const blockerText = r.status === "error" ? (r.error?.trim() || r.outputText?.trim() || "") : "";

  if (!existing) {
    card.innerHTML = `<div class="live-run-head">
        <button class="live-run-toggle" data-act="toggle-run" data-id="${esc(r.id)}" aria-expanded="${open}">
          ${runToggleInnerHtml(r)}
        </button>
        <div class="live-run-meta">${runMetaHtml(r)}</div>
      </div>
      <div class="vc-live-sub ell" data-run-sub="${esc(r.id)}"${liveSub ? "" : " hidden"}>${esc(liveSub)}</div>
      <div class="vc-run-blocker" role="alert" data-run-blocker="${esc(r.id)}"${blockerText ? "" : " hidden"}>${esc(blockerText)}</div>
      <div class="live-run-body">${markup}</div>`;
  } else {
    const tog = card.querySelector<HTMLElement>('[data-act="toggle-run"]');
    if (tog) {
      if (r.status === "running") {
        const act = tog.querySelector<HTMLElement>(`[data-run-activity="${CSS.escape(r.id)}"]`);
        const elap = tog.querySelector<HTMLElement>(`[data-run-elapsed="${CSS.escape(r.id)}"]`);
        if (act && elap) {
          act.textContent = liveActivityHeadline(r);
          elap.textContent = formatElapsed(elapsedMsFor(r));
        } else {
          tog.innerHTML = runToggleInnerHtml(r);
        }
      } else {
        const sum = tog.querySelector<HTMLElement>(`[data-run-summary="${CSS.escape(r.id)}"]`);
        if (sum) sum.textContent = completedRunSummary(r);
        else tog.innerHTML = runToggleInnerHtml(r);
      }
    }
    const meta = card.querySelector<HTMLElement>(".live-run-meta");
    if (meta) meta.innerHTML = runMetaHtml(r);
    const sub = card.querySelector<HTMLElement>(`[data-run-sub="${CSS.escape(r.id)}"]`);
    if (sub) {
      sub.textContent = liveSub;
      sub.hidden = !liveSub;
    }
    const blocker = card.querySelector<HTMLElement>(`[data-run-blocker="${CSS.escape(r.id)}"]`);
    if (blocker) {
      blocker.textContent = blockerText;
      blocker.hidden = !blockerText;
    }
    const body = card.querySelector<HTMLElement>(".live-run-body");
    if (body && bodyMarkup.get(card) !== markup) {
      const scroll = body.scrollTop;
      body.innerHTML = markup;
      body.scrollTop = scroll;
    }
  }
  const nextSettledTools = new Set<string>();
  (r.toolEvents ?? []).forEach((t, idx) => {
    if (t.status === "done") nextSettledTools.add(`${idx}:${t.name}:${t.detail}`);
  });
  const nextSettledWorkers = new Set<string>();
  for (const w of workers) {
    if (w.status === "completed") nextSettledWorkers.add(w.worker);
  }
  cardSettledTools.set(card, nextSettledTools);
  cardSettledWorkers.set(card, nextSettledWorkers);
  bodyMarkup.set(card, markup);
  const tog = card.querySelector<HTMLElement>('[data-act="toggle-run"]');
  if (tog) {
    tog.title = r.status === "running" ? `${liveActivityHeadline(r)} · ${formatElapsed(elapsedMsFor(r))}` : completedRunSummary(r);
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
  const bubbleScrolls = new Map<string, number>();
  for (const b of col.querySelectorAll<HTMLElement>(".user-bubble.is-expanded[data-fold-body]")) {
    const c = b.querySelector<HTMLElement>(".user-bubble-content");
    if (c && c.scrollTop > 0 && b.dataset.foldBody) bubbleScrolls.set(b.dataset.foldBody, c.scrollTop);
  }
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
  const runs: RunWithMeta[] = [...state.runs].sort((a, b) => {
    const ta = Date.parse(a.startedAt ?? "");
    const tb = Date.parse(b.startedAt ?? "");
    if (Number.isFinite(ta) && Number.isFinite(tb) && ta !== tb) return ta - tb;
    return 0;
  });
  const messageIds = new Set(all.map((m) => m.id).filter(Boolean));
  const hasFinalAnchor = (r: RunWithMeta) => !!r.finalMessageId && messageIds.has(r.finalMessageId);
  const hasRequestAnchor = (r: RunWithMeta) => !!r.requestMessageId && messageIds.has(r.requestMessageId);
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
    const msgTs = Date.parse(m.createdAt ?? "");
    const before = runs.filter((r) => {
      if (placed.has(r.id)) return false;
      if (r.finalMessageId === m.id) return true;
      const runTs = Date.parse(r.startedAt ?? "");
      if (m.kind === "voice_turn" && Number.isFinite(runTs) && Number.isFinite(msgTs) && runTs <= msgTs) {
        return true;
      }
      if (!hasFinalAnchor(r) && !hasRequestAnchor(r) && Number.isFinite(runTs) && Number.isFinite(msgTs) && msgTs > runTs) {
        return true;
      }
      return false;
    });
    for (const r of before) { placed.add(r.id); nodes.push(runCardEl(existingCards.get(r.id), r, r.id === primaryId)); }
    const key = authored.has(m) && m.role==="assistant" && m.id
      ? JSON.stringify([owner,m.id,m.role,m.kind,m.content,m.createdAt,m.threadId,m.meta?.pinned,m.meta?.reaction,replies.get(m.id)?.length]) : "";
    const previous=previousAnswers.get(m.id);
    if (m.kind === "deleted" && authored.has(m)) {
      nodes.push(deletedRow(m));
    } else if (key && previous && answerKeys.get(previous)===key) {
      nodes.push(previous);
      previousAnswers.delete(m.id);
    } else {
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
    if (m.id) {
      const after = runs.filter((r) => !placed.has(r.id) && !hasFinalAnchor(r) && r.requestMessageId === m.id);
      for (const r of after) { placed.add(r.id); nodes.push(runCardEl(existingCards.get(r.id), r, r.id === primaryId)); }
    }
  }
  const trailing = runs.filter((r) => !placed.has(r.id));
  for (const r of trailing) nodes.push(runCardEl(existingCards.get(r.id), r, r.id === primaryId));
  if (isThreadRunning() && !runs.some((r) => r.status === "running")) nodes.push(...htmlNodes('<div class="sys-line" aria-live="polite">Working...</div>'));
  // Group only consecutive routine records. A reply, approval, error or run
  // boundary always ends a group. Keep a reader’s disclosure open on polls.
  if (!showDetailedSteps()) {
    const quiet=(n:Node)=>n instanceof HTMLElement && n.dataset.quiet==="true";
    for (let i=0; i<nodes.length;) {
      if (!quiet(nodes[i])) { i++; continue; }
      let end=i+1;
      while (end<nodes.length && quiet(nodes[end])) end++;
      if (end-i<1) { i=end; continue; }
      const group=document.createElement("details");
      group.className="thread-activity";
      group.dataset.log="group:"+ (nodes[i] as HTMLElement).dataset.log;
      group.open=groups.get(group.dataset.log) ?? nodes.slice(i,end).some(n=>
        n instanceof HTMLElement && openLogs.has(n.dataset.log));
      const summary=document.createElement("summary");
      const count = end - i;
      summary.textContent=getLang()==="es"
        ? (count === 1 ? "1 paso de trabajo" : `${count} pasos de trabajo`)
        : (count === 1 ? "1 work step" : `${count} work steps`);
      group.append(summary,...nodes.splice(i,count,group));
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
  if (bubbleScrolls.size) {
    for (const b of col.querySelectorAll<HTMLElement>(".user-bubble.is-expanded[data-fold-body]")) {
      const top = b.dataset.foldBody ? bubbleScrolls.get(b.dataset.foldBody) : undefined;
      const c = top ? b.querySelector<HTMLElement>(".user-bubble-content") : null;
      if (c && top) c.scrollTop = top;
    }
  }
  if (nearBottom) sc.scrollTop = sc.scrollHeight;
  syncLiveTimers();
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

type ForkThreadLike = Thread & { parentThreadId?: string; forkedFromMessageId?: string; forkLabel?: string };
const parentThreadIdOf = (t: Thread): string => ((t as ForkThreadLike).parentThreadId ?? "").trim();

function forkBarHtml(t: Thread): string {
  const es = getLang() === "es";
  const parentId = parentThreadIdOf(t);
  const parent = parentId ? state.threads.find((x) => x.id === parentId) : undefined;
  const children = state.threads.filter((x) => !x.archived && parentThreadIdOf(x) === t.id);
  if (!parentId && !children.length) return "";

  const parentHtml = parentId
    ? (parent
      ? `<button type="button" class="vc-fork-parent" data-testid="fork-breadcrumb" data-act="open-thread" data-id="${esc(parent.id)}" title="${esc((es ? "Abrir conversación original · " : "Open parent conversation · ") + parent.title)}">${icon("branch", 13)}<span class="vc-fork-prefix">${esc(es ? "Bifurcado de" : "Forked from")}</span><span class="vc-fork-title ell">${esc(parent.title)}</span></button>`
      : `<span class="vc-fork-parent is-missing" data-testid="fork-breadcrumb">${icon("branch", 13)}<span class="vc-fork-prefix">${esc(es ? "Conversación bifurcada" : "Forked conversation")}</span></span>`)
    : "";

  const forkNoun = children.length === 1 ? (es ? "bifurcación" : "fork") : (es ? "bifurcaciones" : "forks");
  const switcherHtml = children.length
    ? `<details class="vc-fork-switcher" data-testid="fork-switcher">
        <summary class="vc-fork-pill" aria-label="${esc(`${children.length} ${forkNoun}`)}">${icon("branch", 13)}<span>${children.length} ${esc(forkNoun)}</span>${icon("chev", 12, "vc-fork-chev")}</summary>
        <div class="vc-fork-menu" role="menu">
          ${children.map((child) => `<button type="button" class="vc-fork-opt" role="menuitem" data-act="open-thread" data-id="${esc(child.id)}" title="${esc(child.title)}">${icon("branch", 13)}<span class="ell">${esc(child.title)}</span>${child.worktree && child.worktree !== "main" ? `<span class="vc-fork-wt mono">${esc(child.worktree)}</span>` : ""}</button>`).join("")}
        </div>
      </details>`
    : "";

  return `${parentHtml}${switcherHtml}`;
}

function syncForkBar(): void {
  const bar = document.getElementById("fork-bar");
  if (!bar) return;
  const t = activeThread();
  if (!t || state.view !== "chat") {
    bar.hidden = true;
    bar.innerHTML = "";
    return;
  }
  const html = forkBarHtml(t);
  if (!html) {
    bar.hidden = true;
    bar.innerHTML = "";
    return;
  }
  bar.hidden = false;
  bar.innerHTML = html;
}

function quickPillsHtml(): string {
  if (!activeProject()) {
    return `<div class="quick-pills" data-testid="quick-pills" role="group" aria-label="Quick start">
      <button type="button" class="quick-pill" data-act="quick-pick-folder" title="Pick a folder on my PC" aria-label="Pick a folder on my PC">${icon("folder", 14)}<span>Add folder</span></button>
      <button type="button" class="quick-pill" data-act="open-set-sec" data-sec="github" title="Connect GitHub" aria-label="Connect GitHub">${icon("github", 14)}<span>GitHub</span></button>
      <button type="button" class="quick-pill" data-act="voice-toggle" title="Start a voice check-in" aria-label="Start a voice check-in">${icon("wave", 14)}<span>Voice</span></button>
      <button type="button" class="quick-pill" data-act="open-set-sec" data-sec="connectors" title="Explore connectors" aria-label="Explore connectors">${icon("plug", 14)}<span>Connectors</span></button>
    </div>`;
  }
  return `<div class="quick-pills" data-testid="quick-pills" role="group" aria-label="Quick start">
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Review my recent changes and explain what was updated in plain English." title="Review my recent changes" aria-label="Review my recent changes">${icon("checkc", 14)}<span>Review changes</span></button>
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Explain what this project does and how it is organized in plain everyday English." title="Explain this project plainly" aria-label="Explain this project plainly">${icon("help", 14)}<span>Explain project</span></button>
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Help me plan a new feature step by step. Start by asking me what I want to build." title="Plan a new feature" aria-label="Plan a new feature">${icon("layers", 14)}<span>Plan feature</span></button>
    <button type="button" class="quick-pill" data-act="voice-toggle" title="Start a voice check-in" aria-label="Start a voice check-in">${icon("wave", 14)}<span>Voice</span></button>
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
      <div id="guided-setup-host" class="vc-guided-host"></div>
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
      ${t.projectId && t.projectId !== "default" ? `<span class="thread-branch" title="${esc(t.worktree && t.worktree !== "main" ? "Worktree · " + t.worktree : "Main worktree · main")}">${icon("branch", 16)}<span class="ell">${esc(t.worktree || "main")}</span></span>` : ""}
      ${!t.archived ? `<button type="button" class="wb-btn thread-fork-btn" data-testid="thread-fork-btn" data-act="fork-thread" data-id="${esc(t.id)}" title="${esc(getLang() === "es" ? "Bifurcar conversación" : "Fork conversation")}" aria-label="${esc(getLang() === "es" ? "Bifurcar conversación" : "Fork conversation")}">${icon("branch", 15)}<span>${esc(getLang() === "es" ? "Bifurcar" : "Fork")}</span></button>` : ""}
      ${summaryButton()}
    </div>
      <div class="vc-fork-bar" id="fork-bar" hidden></div>
      <div class="thread-stage"><div class="thread-scroll" id="thread-scroll"><div class="thread-col" id="thread-col"></div><div id="guided-setup-host" class="vc-guided-host" style="margin-top:18px"></div></div></div>
      <div class="thread-dock" id="comp-host"></div>`;
    document.getElementById("comp-host")!.appendChild(comp);
    syncForkBar();
    renderThread();
    const sc = document.getElementById("thread-scroll")!; sc.scrollTop = restoreScroll ?? (reviewScroll?.thread === t.id ? reviewScroll.top : sc.scrollHeight);
    reviewScroll = undefined;
    disposeTravel = mountThreadTravel(sc);
  }
  syncGuidedSetup();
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
  const openForkSwitcher = () => root().querySelector<HTMLDetailsElement>(".vc-fork-switcher[open]");
  document.addEventListener("click", (event) => {
    const options = openOptions();
    if (options && !(event.target as Element).closest(".chat-options summary")) {
      options.open = false;
    }
    const switcher = openForkSwitcher();
    if (switcher && !(event.target as Element).closest(".vc-fork-switcher")) {
      switcher.open = false;
    }
    handleUserBubbleClick(event);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    const switcher = openForkSwitcher();
    if (switcher) {
      event.preventDefault();
      switcher.open = false;
      switcher.querySelector("summary")?.focus();
      return;
    }
    const options = openOptions();
    if (!options) return;
    event.preventDefault();
    options.open = false;
    options.querySelector("summary")?.focus();
  });
  on("thread", () => { renderThread(); syncGuidedSetup(); syncForkBar(); });
  on("run-thinking", syncLiveThinking);
  on("threads", syncForkBar);
  on("mode-setup", syncGuidedSetup);
  on("voice-lines", updateVoiceLines);
  on("projects", () => {
    const host = document.getElementById("quick-pills-host");
    if (host && state.view === "chat" && !activeThread()) {
      host.innerHTML = quickPillsHtml();
      const title = document.getElementById("th-title");
      if (title) { title.title = headLabel(); title.innerHTML = headTitle(); }
    }
    syncGuidedSetup();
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
    if (r && sum) sum.textContent = completedRunSummary(r);
  };
  acts["run-cancel"] = async (b) => {
    const id = b.dataset.id!; const tid = state.threadId;
    if (!tid || !id) return;
    b.setAttribute("disabled", "true");
    try {
      await post(`/api/threads/${tid}/runs/${id}/cancel`, {});
      const r = state.runs.find((x) => x.id === id);
      if (r) r.status = "canceled";
      syncBusyState();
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





