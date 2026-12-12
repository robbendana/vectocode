import { esc, icon, markSvg } from "./dom";
import { state, emit, on, activeThread, activeProject, toast } from "./state";
import { buildComposer, composerEl, renderComposer, setDraft, submit } from "./composer";
import { acts } from "./actions";
import { patchThread, deleteThread, refreshThread, loadWork, loadThreads, loadProjects, selectProject, runSummaryText } from "./data";
import { post } from "./api";
import { askText, confirmBox, openAddProject } from "./overlays";
import { canBrowse, pickFolder } from "./native";
import { renderSettings } from "./settings-view";
import { renderExtensions } from "./extensions-view";
import { renderSchedules } from "./schedules-view";
import type { Message, ThreadRun, VoiceTranscriptCard } from "./types";
import { ox, selected, bigHtml, fitAll } from "./outputs";
import { renderMarkdownHtml } from "./markdown";
import { fmtMinSec } from "./voice";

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
  const bullets = card?.bullets ?? [];
  return `<div class="vt-card" data-testid="voice-transcript-card" data-session-id="${esc(sid)}">
    <div class="vt-top-row">
      <div class="vt-top-left">
        <span class="vt-ic-box" aria-hidden="true">${icon("transcript", 16)}</span>
        <div class="vt-top-meta">
          <div class="vt-title">Voice transcript</div>
          ${sub ? `<div class="vt-sub">${esc(sub)}</div>` : ""}
        </div>
      </div>
      <button class="vt-open-pill" data-testid="voice-transcript-open" data-act="open-transcript" data-session-id="${esc(sid)}">Open</button>
    </div>
    <div class="vt-body">
      <div class="vt-sum">${esc(title)}</div>
      ${bullets.length ? `<ul class="vt-bullets">${bullets.map((b) => `<li>${esc(b)}</li>`).join("")}</ul>` : ""}
    </div>
  </div>`;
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
    case "worker_trace": {
      const lines = (m.content ?? "").split("\n"); const who = m.meta?.worker && !(lines[0] ?? "").startsWith(m.meta.worker) ? `${esc(m.meta.worker)} ` : "";
      return `<div class="worker-line"><button data-act="toggle-worker" aria-expanded="false"><span class="arrow" aria-hidden="true">&#8627;</span><span class="ell">${who}${esc(lines[0])}</span></button><div class="detail">${esc(lines.slice(1).join("\n") || lines[0])}</div></div>`;
    }
    case "shell": return `<div class="viewer" role="region" aria-label="Command output"><div class="viewer-h"><span class="rf-path">${icon("term", 12)}<span class="ell">${esc(m.meta?.command ?? "command")}</span></span></div><pre>${c}</pre></div>`;
    case "review_checkpoint": return reviewCard(m);
    case "review_feedback": return `<div class="review-note"><div class="rn-h">${icon("pin", 12)}<span>Review notes sent</span></div><div class="rn-b">${c}</div></div>`;
    case "plan": {
      const md = renderMarkdownHtml(m.content ?? "");
      return md ? `<div class="lead-text plan-block" style="white-space:normal">${md}</div>` : `<div class="lead-text plan-block">${c}</div>`;
    }
    default:
      if (m.role === "user") return `<div class="user-turn"><div class="user-bubble">${c}</div></div>`;
      if (m.role === "system") return `<div class="sys-line">${c}</div>`;
      if (m.role === "worker") return `<div class="worker-line"><button data-act="toggle-worker" aria-expanded="false"><span class="arrow" aria-hidden="true">&#8627;</span><span class="ell">${esc((m.content ?? "").split("\n")[0])}</span></button><div class="detail">${c}</div></div>`;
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
    return `<div class="review-box"><div class="rev-head"><span class="ell">${esc(m.content)}</span><span class="badge ${cls}">${esc(d.replace(/_/g, " "))}</span></div>${m.meta.note ? `<div class="rev-note">${esc(m.meta.note)}</div>` : ""}<div class="btn-row"><button class="btn-ghost btn-sm" data-act="open-outputs">Open in Outputs</button></div></div>`;
  }
  const files: { path: string; added: number; removed: number }[] = m.meta?.files ?? [];
  const tri = m.meta?.triageId ?? state.triage.find((t) => t.threadId === state.threadId && t.bucket === "Needs OK")?.id ?? "";
  return `<div class="review-box armed" data-review="${esc(tri)}">
    <div class="rev-head"><span class="ell">${esc(m.content || "Ready for your review")}</span><span class="badge vecto">Needs your OK</span></div>
    ${files.length ? `<div class="rev-files">${files.map((f) => `<div class="rf-row"><span class="rf-path">${icon("file", 13)}<span class="mono ell">${esc(f.path)}</span></span><span class="rf-stat"><span class="rf-plus">+${f.added}</span><span class="rf-minus">-${f.removed}</span></span></div>`).join("")}</div>` : ""}
    ${m.meta?.proof ? `<div class="rev-note">${esc(m.meta.proof)}</div>` : ""}
    <div class="btn-row"><button class="btn-cta btn-ok" data-act="review-act" data-action="approve" data-tri="${esc(tri)}">Approve &amp; apply</button><button class="btn-sec" data-act="review-act" data-action="request_changes" data-tri="${esc(tri)}">Ask for changes</button><button class="btn-ghost btn-danger" data-act="review-act" data-action="reject" data-tri="${esc(tri)}">Reject</button><button class="btn-ghost" data-act="show-changes">See what changed</button></div></div>`;
}

function runMetaHtml(r: ThreadRun): string {
  const prov = cleanTag(r.provider);
  const label = [cleanTag(r.gear) || r.gear, prov].filter(Boolean).join(" · ");
  return `<span class="run-meta-txt mono">${esc(label)}</span>` +
    (r.status === "running" ? `<button class="btn-sec btn-sm run-cancel" data-testid="run-cancel" data-act="run-cancel" data-id="${esc(r.id)}">Stop</button>` : "");
}

function runBodyHtml(r: ThreadRun): string {
  const tools = r.toolEvents ?? [];
  const workers = r.workerEvents ?? [];
  return `${workers.length ? `<div class="live-workers">${workers.map((w) => {
      const meta = [cleanTag(w.provider), cleanTag(w.worktree)].filter(Boolean).join(" · ");
      return `<div class="live-wk" data-status="${esc(w.status)}"><span class="live-wk-name">${esc(w.worker)}</span>${meta ? `<span class="live-wk-meta">${esc(meta)}</span>` : ""}<span class="ell wk-sum">${esc(w.summary || w.status)}</span></div>`;
    }).join("")}</div>` : ""}` +
    `${tools.length ? `<div class="live-tools">${tools.map((t) => `<div class="live-tool-row" data-testid="live-tool-row" data-status="${esc(t.status)}"><span class="lt-dot" aria-hidden="true"></span><span class="mono lt-name">${esc(t.name)}</span><span class="lt-detail ell">${esc(t.detail)}</span><span class="lt-st">${esc(t.status)}</span></div>`).join("")}</div>` : ""}` +
    `<div class="live-run-delta" data-run-delta="${esc(r.id)}">${esc(r.outputText || (r.status === "running" ? "Working on your reply..." : r.error || "No details recorded yet."))}</div>` +
    `${r.error ? `<div class="live-run-err">${esc(r.error)}</div>` : ""}`;
}

function runCardEl(existing: HTMLElement | undefined, r: ThreadRun, isPrimary: boolean): HTMLElement {
  const open = state.runExpanded[r.id] ?? (r.status === "running");
  const card = existing ?? document.createElement("div");
  card.className = `live-run-card ${open ? "open" : ""}`;
  card.dataset.runId = r.id;
  card.dataset.status = r.status;
  if (isPrimary) card.setAttribute("data-testid", "live-stream-card");
  else card.removeAttribute("data-testid");

  if (!existing) {
    card.innerHTML = `<div class="live-run-head">
        <button class="live-run-toggle" data-act="toggle-run" data-id="${esc(r.id)}" aria-expanded="${open}">
          <span class="arrow" aria-hidden="true">&#8627;</span>
          <span class="ell" data-run-summary="${esc(r.id)}">${esc(runSummaryText(r))}</span>
        </button>
        <div class="live-run-meta">${runMetaHtml(r)}</div>
      </div>
      <div class="live-run-body">${runBodyHtml(r)}</div>`;
  } else {
    const sum = card.querySelector<HTMLElement>(`[data-run-summary="${CSS.escape(r.id)}"]`);
    if (sum) sum.textContent = runSummaryText(r);
    const meta = card.querySelector<HTMLElement>(".live-run-meta");
    if (meta) meta.innerHTML = runMetaHtml(r);
    const body = card.querySelector<HTMLElement>(".live-run-body");
    if (body) body.innerHTML = runBodyHtml(r);
  }
  const tog = card.querySelector<HTMLElement>('[data-act="toggle-run"]');
  if (tog) {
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

export function renderThread(): void {
  const col = document.getElementById("thread-col");
  if (!col) return;
  const sc = col.parentElement!;
  const nearBottom = sc.scrollHeight - sc.scrollTop - sc.clientHeight < 80;
  const existingCards = new Map<string, HTMLElement>();
  col.querySelectorAll<HTMLElement>(".live-run-card[data-run-id]").forEach((el) => { existingCards.set(el.dataset.runId!, el); });
  const seenVt = new Set<string>();
  const seenVd = new Set<string>();
  const raw = [...state.messages, ...state.notes].filter((m) => {
    if (m.kind === "voice_transcript") {
      const sid = m.meta?.transcriptCard?.sessionId ?? m.id;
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
  const all = raw.sort((a, b) => (Date.parse(a.createdAt ?? "") || 0) - (Date.parse(b.createdAt ?? "") || 0));
  const runs = state.runs;
  const primaryId = [...runs].reverse().find((r) => r.status === "running")?.id ?? runs[runs.length - 1]?.id ?? "";
  const placed = new Set<string>();
  const nodes: Node[] = [];
  for (const m of all) {
    const before = runs.filter((r) => r.finalMessageId && r.finalMessageId === m.id && !placed.has(r.id));
    for (const r of before) { placed.add(r.id); nodes.push(runCardEl(existingCards.get(r.id), r, r.id === primaryId)); }
    nodes.push(...htmlNodes(msgHtml(m)));
  }
  const trailing = runs.filter((r) => !placed.has(r.id));
  for (const r of trailing) nodes.push(runCardEl(existingCards.get(r.id), r, r.id === primaryId));
  if (state.busy && !runs.some((r) => r.status === "running")) nodes.push(...htmlNodes('<div class="sys-line" aria-live="polite">Working...</div>'));
  col.replaceChildren(...nodes);
  if (nearBottom) sc.scrollTop = sc.scrollHeight;
  const t = activeThread();
  if (t) {
    const head = document.getElementById("th-title");
    if (head) head.innerHTML = headTitle();
    const gearBadge = document.querySelector<HTMLElement>(".thread-head .gear-badge");
    if (gearBadge) gearBadge.textContent = t.gear;
    const pinBtn = document.querySelector<HTMLElement>('.thread-head [data-act="pin-thread"]');
    if (pinBtn) {
      const pinLbl = `${t.pinned ? "Unpin" : "Pin"} this chat`;
      pinBtn.classList.toggle("on", !!t.pinned);
      pinBtn.setAttribute("aria-pressed", String(!!t.pinned));
      pinBtn.setAttribute("title", pinLbl);
      pinBtn.setAttribute("aria-label", pinLbl);
    }
    const archBtn = document.querySelector<HTMLElement>('.thread-head [data-act="archive-thread"]');
    if (archBtn) {
      const archLbl = `${t.archived ? "Restore" : "Archive"} this chat`;
      archBtn.classList.toggle("on", !!t.archived);
      archBtn.setAttribute("aria-pressed", String(!!t.archived));
      archBtn.setAttribute("title", archLbl);
      archBtn.setAttribute("aria-label", archLbl);
    }
  }
}

function headTitle(): string {
  const t = activeThread(); const p = activeProject();
  if (!t) return "";
  const wt = t.worktree && t.worktree !== "main" ? `<span class="th-sub ell">· Safe copy: ${esc(t.worktree)}</span>` : "";
  return `${icon("folder", 14)}<span class="ell">${esc(t.title)}</span><span class="th-sub ell">· ${esc(p?.name ?? "No project")}</span>${wt}`;
}

function quickPillsHtml(): string {
  if (!activeProject()) {
    return `<div class="quick-pills" data-testid="quick-pills" role="group" aria-label="Quick start">
      <button type="button" class="quick-pill" data-act="quick-pick-folder">${icon("folder", 13)}<span>Pick a folder on my PC</span></button>
      <button type="button" class="quick-pill" data-act="open-set-sec" data-sec="github">${icon("github", 13)}<span>Connect GitHub</span></button>
      <button type="button" class="quick-pill" data-act="voice-toggle">${icon("wave", 13)}<span>Start a voice check-in</span></button>
      <button type="button" class="quick-pill" data-act="open-set-sec" data-sec="connectors">${icon("plug", 13)}<span>Explore connectors</span></button>
    </div>`;
  }
  return `<div class="quick-pills" data-testid="quick-pills" role="group" aria-label="Quick start">
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Review my recent changes and explain what was updated in plain English.">${icon("checkc", 13)}<span>Review my recent changes</span></button>
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Explain what this project does and how it is organized in plain everyday English.">${icon("help", 13)}<span>Explain this project plainly</span></button>
    <button type="button" class="quick-pill" data-act="quick-prompt" data-prompt="Help me plan a new feature step by step. Start by asking me what I want to build.">${icon("layers", 13)}<span>Plan a new feature</span></button>
    <button type="button" class="quick-pill" data-act="voice-toggle">${icon("wave", 13)}<span>Start a voice check-in</span></button>
  </div>`;
}

export function renderCenter(): void {
  const r = root();
  const comp = composerEl();
  document.body.classList.toggle("no-rp", state.view !== "chat");
  if (state.view !== "chat") {
    comp.remove();
    r.innerHTML = `<div class="page-scroll" id="page"></div>`;
    const page = document.getElementById("page")!;
    if (state.view === "settings") renderSettings(page); else if (state.view === "extensions") renderExtensions(page); else renderSchedules(page);
    return;
  }
  const bigArt = ox.big ? selected() : null;
  if (bigArt) { comp.remove(); r.innerHTML = bigHtml(bigArt); requestAnimationFrame(() => fitAll(r)); return; }
  const t = activeThread();
  if (!t) {
    r.innerHTML = `<div class="center-void"><div class="hero-lockup">${markSvg(32, "hero-glyph")}
      <h1 class="hero-title">What should we build today?</h1>
      <div class="hero-hint">${icon("monitor", 14)}<span>Everything runs on your computer. No cloud account needed.</span></div></div>
      <div id="comp-host" class="comp-host" style="width:100%;display:flex;justify-content:center"></div>
      <div id="quick-pills-host" style="width:100%;display:flex;justify-content:center">${quickPillsHtml()}</div>
      <div class="hero-keys" aria-hidden="true"><span><kbd>/</kbd> quick actions</span><span><kbd>@</kbd> files</span><span><kbd>!</kbd> terminal command</span><span><kbd>Ctrl+K</kbd> search</span></div></div>`;
    document.getElementById("comp-host")!.appendChild(comp);
  } else {
    r.innerHTML = `<div class="thread-head"><div class="th-title" id="th-title">${headTitle()}</div>
      <div class="wb-right" style="gap:2px"><span class="gear-badge">${esc(t.gear)}</span>
        <button class="wb-btn ${t.pinned ? "on" : ""}" data-act="pin-thread" aria-pressed="${!!t.pinned}" title="${t.pinned ? "Unpin" : "Pin"} this chat" aria-label="${t.pinned ? "Unpin" : "Pin"} this chat">${icon("pin", 14)}</button>
        <button class="wb-btn" data-act="rename-thread" title="Rename conversation" aria-label="Rename conversation">${icon("edit", 14)}</button>
        <button class="wb-btn ${t.archived ? "on" : ""}" data-act="archive-thread" aria-pressed="${!!t.archived}" title="${t.archived ? "Restore" : "Archive"} this chat" aria-label="${t.archived ? "Restore" : "Archive"} this chat">${icon("archive", 14)}</button>
        <button class="wb-btn danger" data-act="delete-thread" title="Delete conversation" aria-label="Delete conversation">${icon("trash", 14)}</button></div></div>
      <div class="thread-scroll" id="thread-scroll"><div class="thread-col" id="thread-col"></div></div>
      <div class="thread-dock" id="comp-host"></div>`;
    document.getElementById("comp-host")!.appendChild(comp);
    renderThread();
    const sc = document.getElementById("thread-scroll")!; sc.scrollTop = sc.scrollHeight;
  }
  renderComposer();
}

export function initCenter(): void {
  const comp = buildComposer();
  void comp;
  on("nav", renderCenter);
  on("thread", renderThread);
  on("projects", () => {
    const host = document.getElementById("quick-pills-host");
    if (host && state.view === "chat" && !activeThread()) host.innerHTML = quickPillsHtml();
  });
  on("outputs", () => { if (ox.big) renderCenter(); });
  acts["quick-pick-folder"] = async () => {
    if (!canBrowse()) { openAddProject(); return; }
    const p = await pickFolder();
    if (!p) return;
    const n = p.split(/[\\/]/).filter(Boolean).pop() || "project";
    try {
      const res = await post<{ project: { id: string } }>("/api/projects", { name: n, path: p });
      await loadProjects();
      await selectProject(res.project.id);
      toast(`Added ${n}.`);
    } catch (e) {
      toast((e as Error).message || "Could not add that folder.", true);
    }
  };
  acts["quick-prompt"] = (b) => {
    const prompt = b.dataset.prompt || "";
    if (!prompt) return;
    setDraft(prompt);
    void submit();
  };
  window.addEventListener("blur", () => { windowFocusedAt = Number.MAX_SAFE_INTEGER; });
  window.addEventListener("focus", () => { windowFocusedAt = Date.now(); });
  acts["toggle-worker"] = (b) => { const w = b.closest(".worker-line")!; const o = w.classList.toggle("open"); b.setAttribute("aria-expanded", String(o)); };
  acts["toggle-run"] = (b) => {
    const id = b.dataset.id!; const card = b.closest<HTMLElement>(".live-run-card");
    const open = !(state.runExpanded[id] ?? card?.classList.contains("open"));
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
  acts["rename-thread"] = async () => { const t = activeThread(); if (!t) return; const n = await askText("Rename conversation", "New name", { value: t.title, okLabel: "Save" }); if (n) await patchThread(t.id, { title: n }); renderCenter(); };
  acts["delete-thread"] = async () => { const t = activeThread(); if (!t) return; if (await confirmBox("Delete conversation?", `Delete "${t.title}" permanently from this device? Your project files stay untouched.`, "Delete")) await deleteThread(t.id); };
  acts["open-outputs"] = () => { state.rpTab = "outputs"; state.rpOpen = true; document.body.classList.remove("rp-closed"); emit("nav", "rp"); };
  acts["show-changes"] = () => { state.rpTab = "changes"; state.rpOpen = true; document.body.classList.remove("rp-closed"); emit("nav", "rp"); };
  acts["review-act"] = async (b) => {
    // Window-focus protection: the click that brings the window back to the front must never approve anything.
    if (Date.now() - windowFocusedAt < 700) { toast("Click again to confirm. That click only brought the window forward."); return; }
    const action = b.dataset.action!; const id = b.dataset.tri || "";
    if (!id) { toast("Open the Work tab to answer this one.", true); state.rpTab = "work"; state.rpOpen = true; emit("rp", "nav"); return; }
    let note = "";
    if (action === "request_changes") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Send back" }); if (!n) return; note = n; }
    try {
      await post(`/api/work/triage/${id}/action`, { action, note });
      toast(action === "approve" ? "Approved and applied." : action === "reject" ? "Rejected." : "Sent back with your note.");
      await loadWork(); await loadThreads(); if (state.threadId) await refreshThread(state.threadId);
    } catch (e) { toast((e as Error).message, true); }
  };
}





