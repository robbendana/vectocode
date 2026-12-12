import { esc, icon, $, fuzzy, fmtTokens } from "./dom";
import { state, emit, persist, on, toast, activeThread, activeProject } from "./state";
import { get, post, del, q, ApiError } from "./api";
import { acts } from "./actions";
import {
  createThread, openThread, refreshThread, refreshMessages, setGear, loadThreads, loadWorktrees, selectProject, newChat, patchThread, loadWork, registerRun,
} from "./data";
import type { Gear, Shield, CommandItem } from "./types";
import { openShortcuts, openAddProject, askText, openPalette } from "./overlays";
import { pickFiles } from "./native";
import { compactNow } from "./panels";
import { toggleMic } from "./mic";
import { renderDraftBar } from "./review";
import { afterVoiceCommand } from "./voice";
import { effectiveByKey } from "./settings-store";
import { expandStatusLine } from "./settings-view";

const GEARS: { id: Gear; d: string }[] = [
  { id: "Quick", d: "Fast direct reply" },
  { id: "VectoFlow", d: "Step-by-step plan" },
  { id: "Orchestrator", d: "Plan, build & verify" },
  { id: "VectoHive", d: "Team of helpers" },
];
const SHIELDS: { id: Shield; label: string; d: string }[] = [
  { id: "Guarded", label: "Careful", d: "Ask before changes" },
  { id: "Balanced", label: "Balanced", d: "Recommended" },
  { id: "Full Auto", label: "Full Auto", d: "YOLO — run without asking" },
  { id: "Plan", label: "Plan only", d: "Read-only plan to review" },
];
export const SHIELD_ORDER = SHIELDS.map((s) => s.id);
const shieldLabel = (s: Shield): string => SHIELDS.find((x) => x.id === s)?.label ?? s;
const EFFORTS = ["low", "medium", "high", "max"];

function modelDisplayLabel(id: string): string {
  for (const p of state.providers) {
    const found = p.modelItems?.find((m) => m.id === id);
    if (found?.label) return found.label;
  }
  return id.replace(/^(agy|antigravity|codex|claude|local|ollama):/i, "");
}

function modelGroupsHtml(): string {
  const itemsById = new Set(state.providers.flatMap((p) => p.models ?? []));
  let groups = `<div class="mh">Thinking effort</div><div style="padding:2px 6px 6px"><div class="seg">${EFFORTS.map((e) => `<button class="${e === state.effort ? "on" : ""}" data-act="pick-effort" data-id="${e}">${e}</button>`).join("")}</div></div>`;
  if (state.model && !itemsById.has(state.model)) {
    groups += `<div class="mh">Current</div><button class="mi cur" data-act="pick-model" data-id="${esc(state.model)}"><span class="nm">${esc(modelDisplayLabel(state.model))}</span></button>`;
  }
  for (const p of state.providers) {
    const entries = p.modelItems?.length
      ? p.modelItems
      : (p.models ?? []).map((id) => ({ id, label: modelDisplayLabel(id) }));
    if (!entries.length) continue;
    groups += `<div class="mh">${esc(p.name)}</div>${entries.map((m) => `<button class="mi ${m.id === state.model ? "cur" : ""}" data-act="pick-model" data-id="${esc(m.id)}" title="${esc(m.id)}"><span class="nm">${esc(m.label)}</span></button>`).join("")}`;
  }
  groups += `<div class="mh">Advanced</div><button class="mi" data-act="pick-custom-model"><span class="nm">+ Custom model name...</span></button>`;
  return groups;
}

let el: HTMLElement;
let ta: HTMLTextAreaElement;
let menuSel = 0;
let menuKind: "" | "slash" | "mention" = "";
let mentionTimer: number | undefined;
let mentionItems: { kind: string; label: string; value: string }[] = [];

export function composerEl(): HTMLElement { return el; }

export function buildComposer(): HTMLElement {
  el = document.createElement("div");
  el.className = "composer-stack";
  el.id = "composer";
  el.innerHTML = `
    <div class="voice-dock" id="voice-dock" data-testid="voice-dock" hidden></div>
    <div class="draft-bar" id="draft-bar" role="status"></div>
    <div class="steer-banner" id="steer-banner" role="status"></div>
    <div class="composer-box">
      <div class="env-tray" id="env-tray">
        <span class="env-item env-local" title="Everything runs on your own computer. Nothing is hosted for you.">${icon("monitor", 13)}<span class="lbl">This Computer (Local)</span></span>
        <span class="env-sep" aria-hidden="true"></span>
        <span class="pf-menu-host"><button class="env-item" id="project-btn" data-act="menu" data-menu="project" aria-haspopup="menu" aria-expanded="false" aria-label="Choose project folder">${icon("folder", 13)}<span class="ell" id="project-label" style="max-width:140px">No project</span> ${icon("chev", 10, "car")}</button><div class="menu pop-up env-menu" id="menu-project" role="menu" style="bottom:30px;left:0"></div></span>
        <span class="pf-menu-host"><button class="env-item env-wt mono" id="worktree-btn" data-act="menu" data-menu="worktree" aria-haspopup="menu" aria-expanded="false" aria-label="Choose main folder or safe copy" title="Work in your main folder or a safe copy">${icon("branch", 13)}<span class="ell" id="worktree-label" style="max-width:140px">main</span> ${icon("chev", 10, "car")}</button><div class="menu pop-up env-menu" id="menu-worktree" role="menu" style="bottom:30px;left:0"></div></span>
        <span id="env-chips" class="env-chips"></span>
      </div>
      <div class="prompt-box">
        <div class="mode-pill" id="mode-pill">${icon("term", 12)}<span>! Terminal command · runs in your project folder</span></div>
        <label class="sr" for="prompt">Message</label>
        <textarea id="prompt" rows="1" autocomplete="off" spellcheck="true"></textarea>
        <div class="prompt-foot">
          <div class="pf-left">
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="menu" data-menu="attach" aria-haspopup="menu" aria-expanded="false" title="Attach files or insert actions" aria-label="Attach or insert">${icon("plus", 14)}</button><div class="menu pop-up" id="menu-attach" role="menu"></div></span>
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="menu" data-menu="gear" id="gear-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Choose working mode"></button><div class="menu pop-up" id="menu-gear" role="menu"></div></span>
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="menu" data-menu="model" id="model-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Choose AI model and effort"></button><div class="menu pop-up" id="menu-model" role="menu" style="min-width:236px"></div></span>
          </div>
          <div class="pf-right">
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="menu" data-menu="shield" id="shield-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Choose Safety Shield"></button><div class="menu pop-up" id="menu-shield" role="menu" style="right:0;left:auto;min-width:254px"></div></span>
            <button class="ctx-ring" id="ctx-ring" data-act="open-context" aria-label="Chat memory"></button>
            <button class="quiet-ctrl dictate-btn" id="dictate-btn" data-testid="dictate-btn" data-act="dictate" title="Dictate into message" aria-label="Dictate into message">${icon("mic", 14)}</button>
            <button class="quiet-ctrl mic-btn" id="mic-btn" data-testid="voice-mic" data-voice-live data-act="voice-toggle" title="Live voice" aria-label="Live voice">${icon("wave", 14)}</button>
            <button class="circle-send" id="send-btn" data-act="send" title="Send" aria-label="Send">${icon("up", 14)}</button>
          </div>
        </div>
        <div class="menu up" id="slash-menu" role="listbox" aria-label="Quick actions"></div>
      </div>
    </div>
    <div class="status-line mono" id="status-line" aria-live="off"></div>`;
  ta = $<HTMLTextAreaElement>("#prompt", el)!;
  ta.addEventListener("input", onInput);
  ta.addEventListener("keydown", onKey);
  const box = $(".composer-box", el)!;
  box.addEventListener("dragover", (e) => { e.preventDefault(); box.classList.add("drag"); });
  box.addEventListener("dragleave", () => box.classList.remove("drag"));
  box.addEventListener("drop", (e) => {
    e.preventDefault();
    box.classList.remove("drag");
    const files = Array.from(e.dataTransfer?.files ?? []);
    if (!files.length) return;
    for (const f of files) {
      const p = (f as any).path || f.name;
      if (!state.chips.some((c) => c.value === "@" + p)) state.chips.push({ kind: "file", label: f.name, value: "@" + p });
    }
    renderComposer();
    toast(`Attached ${files.length} file${files.length === 1 ? "" : "s"}.`);
  });
  for (const t of ["composer", "thread", "projects", "threads", "settings"]) on(t, renderComposer);
  on("commands", () => { if (menuKind === "slash") updateMenus(); });
  renderComposer(); renderDraftBar();
  return el;
}

export function setDraft(v: string): void { ta.value = v; autosize(); updateMenus(); }
export function focusPrompt(): void { ta?.focus(); }

function autosize(): void { ta.style.height = "auto"; ta.style.height = Math.min(ta.scrollHeight, 220) + "px"; }

let lastProjMenuHtml = "";
let lastWtMenuHtml = "";
let lastChipsHtml = "";

export function renderComposer(): void {
  if (!el) return;
  const t = activeThread();
  const proj = activeProject();
  const wt = state.worktrees.find((w) => w.name === state.worktree);
  ta.placeholder = t ? `Ask anything${proj ? " about " + proj.name : ""}...` : "Ask anything, type @ to pick a file, or / for quick actions";
  if (state.draft) { ta.value = state.draft; state.draft = ""; autosize(); ta.focus(); updateMenus(); }

  const projLabel = $("#project-label", el);
  if (projLabel) projLabel.textContent = proj?.name ?? "No project";
  const wtLabel = $("#worktree-label", el);
  const rawWt = wt?.branch ?? state.worktree ?? "main";
  if (wtLabel) wtLabel.textContent = (wt as any)?.isMain || rawWt === "main" ? "main" : `Safe copy · ${rawWt}`;

  const chipsHtml = state.chips.map((c, i) => `<span class="chip ${c.kind === "quote" ? "quote" : ""}" data-chip="${esc(c.value)}" ${c.kind === "quote" ? `title="${esc(c.text ?? "")}"` : ""}><span class="ell">${c.kind === "quote" ? "&ldquo;" + esc(c.label) + "&rdquo;" : esc(c.value)}</span><button data-act="rm-chip" data-i="${i}" aria-label="Remove ${esc(c.value)}">&times;</button></span>`).join("");
  if (chipsHtml !== lastChipsHtml) {
    lastChipsHtml = chipsHtml;
    const chipsHost = $("#env-chips", el);
    if (chipsHost) chipsHost.innerHTML = chipsHtml;
  }

  const activeProjects = state.projects.filter((p) => !p.archived);
  const projMenuHtml = `<button class="mi ${state.projectId === null ? "cur" : ""}" data-act="pick-project" data-id=""><span class="nm">No project (general chat)</span></button>` +
    `${activeProjects.map((p) => `<button class="mi ${p.id === state.projectId ? "cur" : ""}" data-act="pick-project" data-id="${esc(p.id)}"><span class="nm">${esc(p.name)}</span></button>`).join("")}` +
    `<button class="mi" data-act="add-project"><span class="nm">+ Pick a folder on your PC</span></button>`;
  if (projMenuHtml !== lastProjMenuHtml) {
    lastProjMenuHtml = projMenuHtml;
    $("#menu-project", el)!.innerHTML = projMenuHtml;
  }

  const wtMenuHtml = `${(state.worktrees.length ? state.worktrees : [{ id: "m", name: "main", branch: "main", isMain: true }]).map((w) => `<button class="mi ${w.name === state.worktree ? "cur" : ""}" data-act="pick-worktree" data-name="${esc(w.name)}"><span class="nm">${esc(w.branch || w.name)}</span><span class="ds">${(w as any).isMain || w.name === "main" ? "Main folder" : "Safe copy"}</span></button>`).join("")}<button class="mi" data-act="new-worktree"><span class="nm">+ Try a change (new safe copy)</span></button>`;
  if (wtMenuHtml !== lastWtMenuHtml) {
    lastWtMenuHtml = wtMenuHtml;
    $("#menu-worktree", el)!.innerHTML = wtMenuHtml;
  }

  $("#gear-btn", el)!.innerHTML = `<strong>${esc(state.gear)}</strong> ${icon("chev", 10, "car")}`;
  $("#menu-gear", el)!.innerHTML = GEARS.map((g) => `<button class="mi ${g.id === state.gear ? "cur" : ""}" data-act="pick-gear" data-id="${g.id}"><span class="nm">${g.id}</span><span class="ds">${esc(g.d)}</span></button>`).join("");
  const effRaw = state.effort || "medium";
  const eff = effRaw[0].toUpperCase() + effRaw.slice(1);
  const modelLabel = modelDisplayLabel(state.model);
  $("#model-btn", el)!.innerHTML = `<span class="ell" style="max-width:170px" title="${esc(state.model)}">${esc(modelLabel)} · ${esc(eff)}</span> ${icon("chev", 10, "car")}`;
  $("#menu-model", el)!.innerHTML = modelGroupsHtml();
  const shieldBtn = $("#shield-btn", el)!;
  shieldBtn.dataset.shield = state.shield;
  shieldBtn.innerHTML = `${icon("shield", 13)}<span>${esc(shieldLabel(state.shield))}</span> ${icon("chev", 10, "car")}`;
  $("#menu-shield", el)!.innerHTML = SHIELDS.map((s) => `<button class="mi ${s.id === state.shield ? "cur" : ""}" data-act="pick-shield" data-id="${s.id}"><span class="nm">${esc(s.label)}</span><span class="ds">${esc(s.d)}</span></button>`).join("");
  $("#menu-attach", el)!.innerHTML = `<button class="mi" data-act="attach-files"><span class="nm">+ Attach files or images...</span><span class="ds">Browse PC</span></button><button class="mi" data-act="ins" data-ch="@"><span class="nm">@ Pick a project file or helper</span><span class="ds">Mention</span></button><button class="mi" data-act="ins" data-ch="/"><span class="nm">/ Quick actions</span><span class="ds">Commands</span></button>`;

  const pct = t && t.tokenBudget ? Math.min(100, ((t.tokenCount ?? 0) / t.tokenBudget) * 100) : 0;
  const circ = 2 * Math.PI * 6.5;
  const ctxTitle = t && t.tokenBudget
    ? `Chat memory: ${Math.round(pct)}% used (${fmtTokens(t.tokenCount ?? 0)} / ${fmtTokens(t.tokenBudget)})`
    : "Chat memory: empty";
  $("#ctx-ring", el)!.innerHTML = `<svg viewBox="0 0 18 18" width="16" height="16" aria-hidden="true"><circle cx="9" cy="9" r="6.5" fill="none" stroke="rgba(255,255,255,0.14)" stroke-width="2"/><circle cx="9" cy="9" r="6.5" fill="none" stroke="${pct > 80 ? "#e8a54b" : "#4f86f7"}" stroke-width="2" stroke-dasharray="${((pct / 100) * circ).toFixed(1)} ${circ.toFixed(1)}" transform="rotate(-90 9 9)"/></svg>`;
  $("#ctx-ring", el)!.setAttribute("title", ctxTitle);

  const sb = $("#steer-banner", el)!;
  if (state.steers.length) { sb.classList.add("on"); sb.innerHTML = `<span>${state.steers.length} follow-up note${state.steers.length > 1 ? "s" : ""} queued. VectoCode will read ${state.steers.length > 1 ? "them" : "it"} at the next safe pause.</span>`; }
  else sb.classList.remove("on");
  const send = $<HTMLButtonElement>("#send-btn", el)!;
  send.classList.toggle("stop", false);
  send.title = state.busy || t?.status === "running" ? "Send as a follow-up note" : "Send";
  const sl = $("#status-line", el);
  if (sl) {
    const raw = String(effectiveByKey("statusLine") ?? "").trim();
    sl.hidden = !raw;
    sl.textContent = raw ? expandStatusLine(raw) : "";
  }
}

function closeMenus(except = ""): void {
  el.querySelectorAll(".menu.pop-up.open").forEach((m) => {
    if (m.id !== except) {
      m.classList.remove("open");
      m.previousElementSibling?.setAttribute("aria-expanded", "false");
    }
  });
}
function closeSuggest(): void { menuKind = ""; $("#slash-menu", el)!.classList.remove("open"); }

function onInput(): void {
  autosize();
  updateMenus();
}

function updateMenus(): void {
  const v = ta.value;
  const pill = $("#mode-pill", el)!;
  pill.classList.toggle("on", v.startsWith("!"));
  if (v.startsWith("/") && !/\s/.test(v.slice(0, ta.selectionStart))) { renderSlash(v.slice(1)); return; }
  const caret = ta.selectionStart;
  const m = /(^|\s)@([\w./:\\-]*)$/.exec(v.slice(0, caret));
  if (m) { renderMention(m[2]); return; }
  closeSuggest();
}

function slashMatches(qv: string): CommandItem[] {
  const scored = state.commands.map((c) => {
    const names = [c.name, ...c.aliases];
    const s = Math.max(...names.map((n) => fuzzy(qv, n.slice(1))), fuzzy(qv, c.description) * 0.3);
    return { c, s };
  }).filter((x) => x.s >= 0);
  if (qv) scored.sort((a, b) => b.s - a.s);
  return scored.map((x) => x.c);
}

function renderSlash(qv: string): void {
  const items = slashMatches(qv);
  const m = $("#slash-menu", el)!;
  menuKind = "slash"; menuSel = Math.min(menuSel, Math.max(0, items.length - 1));
  let last = "";
  m.innerHTML = items.map((c, i) => {
    const head = c.category !== last ? `<div class="mh">${esc(c.category)}</div>` : "";
    last = c.category;
    return `${head}<button class="mi ${i === menuSel ? "sel" : ""}" role="option" data-act="pick-command" data-command="${esc(c.name)}" data-i="${i}"><span class="nm">${esc(c.name)}${c.args ? ` <span style="color:var(--text-3)">${esc(c.args)}</span>` : ""}</span><span class="ds">${esc(c.description)}${c.aliases.length ? ` · ${esc(c.aliases.join(" "))}` : ""}</span></button>`;
  }).join("") || '<div class="empty">No quick action matches that.</div>';
  m.classList.add("open");
  m.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
}

const BUILTIN_HELPER_MENTIONS = [
  { kind: "helper", label: "claude", value: "@claude" },
  { kind: "helper", label: "agy", value: "@agy" },
  { kind: "helper", label: "codex", value: "@codex" },
  { kind: "helper", label: "orchestrator", value: "@orchestrator" },
];

function renderMention(qv: string): void {
  menuKind = "mention";
  clearTimeout(mentionTimer);
  let loading = true;
  const paint = () => {
    const m = $("#slash-menu", el)!;
    const rows = mentionItems.length ? mentionItems : (loading ? [] : BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase())));
    m.innerHTML = rows.map((x, i) => `<button class="mi ${i === menuSel ? "sel" : ""}" data-act="pick-mention" data-i="${i}" data-mention="${esc(x.value)}"><span class="nm">${esc(x.label)}</span><span class="ds">${esc(x.kind)}</span></button>`).join("") || `<div class="empty">${loading ? "Loading project files &amp; helpers..." : "No matching project files. Use + Attach files to browse your PC."}</div>`;
    m.classList.add("open");
  };
  mentionTimer = window.setTimeout(async () => {
    try {
      const r = await get<{ mentions: any[] }>(`/api/mentions${q({ project_id: state.projectId, worktree: state.worktree, q: qv })}`);
      mentionItems = r.mentions?.length ? r.mentions.slice(0, 30) : BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase()));
    } catch {
      mentionItems = BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase()));
    }
    loading = false;
    if (menuKind === "mention") { menuSel = 0; paint(); }
  }, qv ? 110 : 0);
  paint();
}

function pickCommand(c: CommandItem): void {
  ta.value = c.name + " "; autosize(); closeSuggest(); ta.focus();
}
function pickMention(i: number): void {
  const m = mentionItems[i]; if (!m) return;
  const caret = ta.selectionStart;
  const before = ta.value.slice(0, caret).replace(/@([\w./:\\-]*)$/, "");
  ta.value = before + ta.value.slice(caret);
  if (!state.chips.some((c) => c.value === m.value)) state.chips.push({ kind: m.kind, label: m.label, value: m.value });
  closeSuggest(); renderComposer(); autosize(); ta.focus();
}

function onKey(e: KeyboardEvent): void {
  if (menuKind) {
    const items = el.querySelectorAll<HTMLElement>("#slash-menu .mi");
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      menuSel = (menuSel + (e.key === "ArrowDown" ? 1 : -1) + items.length) % Math.max(1, items.length);
      items.forEach((n, i) => n.classList.toggle("sel", i === menuSel));
      items[menuSel]?.scrollIntoView({ block: "nearest" });
      return;
    }
    if (e.key === "Escape") { closeSuggest(); e.preventDefault(); return; }
    if ((e.key === "Enter" || e.key === "Tab") && !e.shiftKey && items.length) {
      if (menuKind === "slash") {
        const c = slashMatches(ta.value.slice(1).trim())[menuSel];
        const exact = c && (ta.value.trim() === c.name || c.aliases.includes(ta.value.trim()));
        if (c && !(e.key === "Enter" && exact)) { e.preventDefault(); pickCommand(c); return; }
        closeSuggest();
      } else { e.preventDefault(); pickMention(menuSel); return; }
    }
  }
  if (e.key === "Tab" && e.shiftKey) { e.preventDefault(); cycleShield(); return; }
  if (e.key === "?" && ta.value === "") { e.preventDefault(); openShortcuts(); return; }
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); void submit(); }
  if (e.key === "Backspace" && ta.value === "" && state.chips.length) { state.chips.pop(); renderComposer(); }
}

export function cycleShield(): void {
  const i = SHIELD_ORDER.indexOf(state.shield);
  setShield(SHIELD_ORDER[(i + 1) % SHIELD_ORDER.length]);
  toast(`Safety Shield: ${shieldLabel(state.shield)}`);
}
function setShield(s: Shield): void {
  state.shield = s; persist();
  const t = activeThread(); if (t) void patchThread(t.id, { shieldMode: s });
  emit("composer", "context");
}

// ---------- sending ----------
let submitting = false;
export async function submit(): Promise<void> {
  if (submitting) return;
  const raw = ta.value;
  const text = raw.trim();
  const hasQuotes = state.chips.some((c) => c.kind === "quote");
  if (!text && !hasQuotes) return;
  closeSuggest();
  submitting = true;
  let ok = false;
  try {
    if (text.startsWith("/") || text.startsWith("!") || text === "?") ok = await runInput(text);
    else ok = await sendChat(text);
  } finally {
    submitting = false;
  }
  if (ok) {
    if (ta.value === raw) {
      ta.value = "";
      autosize();
      $("#mode-pill", el)?.classList.remove("on");
    }
  } else {
    if (!ta.value.trim()) {
      ta.value = raw;
      autosize();
    }
    updateMenus();
    ta.focus();
  }
}

async function sendChat(textIn: string): Promise<boolean> {
  const prevChips = [...state.chips];
  let text = textIn;
  let t = activeThread();
  const mentions = prevChips.filter((c) => c.kind !== "quote").map((c) => c.value);
  const quotes = prevChips.filter((c) => c.kind === "quote").map((c) => "> " + (c.text ?? c.label).replace(/\n/g, "\n> "));
  if (quotes.length) text = quotes.join("\n\n") + (text ? "\n\n" + text : "");
  if (t && (state.busy || t.status === "running")) {
    try {
      await post(`/api/threads/${t.id}/steer`, { content: text });
      state.chips = [];
      toast("Queued. The coordinator will read it at the next safe moment.");
      await refreshMessages(); emit("composer");
      return true;
    } catch (e) { toast((e as Error).message, true); return false; }
  }
  let createdNew = false;
  if (!t) {
    const nt = await createThread(text);
    if (!nt) return false;
    t = nt; createdNew = true; state.threadId = nt.id; state.messages = []; state.view = "chat";
    emit("nav", "threads", "thread", "projects");
  }
  state.lastPrompt[t.id] = Date.now(); persist();
  const tempId = "local-" + Date.now();
  state.messages = [...state.messages, { id: tempId, role: "user", kind: "chat", content: text, createdAt: new Date().toISOString() }];
  state.busy = true;
  emit("thread", "composer");
  try {
    let r: any;
    try {
      r = await post<any>(`/api/threads/${t.id}/runs`, { content: text, mentions, gear: state.gear, model: state.model });
    } catch (err) {
      if (err instanceof ApiError && (err.status === 404 || err.status === 405)) {
        r = await post<any>(`/api/threads/${t.id}/messages`, { content: text, mentions });
      } else {
        throw err;
      }
    }
    state.chips = [];
    if (r.userMessage) {
      state.messages = state.messages.map((m) => (m.id === tempId ? r.userMessage : m));
    }
    if (r.run) {
      state.runExpanded[r.run.id] = r.run.status === "running";
      registerRun({ ...r.run, toolEvents: r.run.toolEvents ?? [], workerEvents: r.run.workerEvents ?? [], outputText: r.run.outputText ?? "" });
      if (r.run.status !== "running") {
        state.busy = false;
        await refreshMessages(); await loadThreads(); void loadWork();
      } else {
        emit("thread", "composer");
      }
    } else {
      if (r.thread) { const i = state.threads.findIndex((x) => x.id === t!.id); if (i >= 0) state.threads[i] = r.thread; }
      if (r.autoCompacted) toast("Cleaned up older messages to keep chat memory healthy.");
      state.busy = false;
      await refreshMessages(); await loadThreads(); void loadWork();
    }
    return true;
  } catch (e) {
    state.busy = false;
    state.chips = prevChips;
    toast(e instanceof ApiError && e.status === 0 ? "The engine is not reachable. Your message was not sent." : (e as Error).message, true);
    if (createdNew) {
      const deadId = t.id;
      state.threads = state.threads.filter((x) => x.id !== deadId);
      if (state.threadId === deadId) { state.threadId = null; state.messages = []; }
      void del(`/api/threads/${deadId}`).catch(() => {});
      emit("nav", "threads", "thread", "projects");
    } else {
      await refreshMessages();
    }
    return false;
  } finally {
    emit("composer", "context", "work");
  }
}

export async function runInput(input: string): Promise<boolean> {
  const t = activeThread();
  const name = input.split(/\s+/)[0];
  const args = input.slice(name.length).trim();
  if (t) state.lastPrompt[t.id] = Date.now();
  try {
    const r = await post<any>("/api/commands/execute", { input, projectId: state.projectId, threadId: t?.id ?? null, worktree: state.worktree });
    const msg: string = r.message ?? "";
    if (t && (msg || input.startsWith("!"))) {
      state.notes = [...state.notes, { id: "cmd-" + Date.now(), role: "system", kind: input.startsWith("!") ? "shell" : "chat", content: msg || "(no output)", createdAt: new Date().toISOString(), meta: { command: input } }];
      emit("thread");
    } else if (msg) toast(msg.length > 140 ? msg.slice(0, 140) + "..." : msg);
    handleUiAction(r.uiAction);
    afterLocalEffect(name, args);
    if (canon(name) === "/voice") await afterVoiceCommand(args);
    await loadThreads();
    if (t) await refreshThread(t.id);
    emit("composer", "context", "work");
    return true;
  } catch (e) {
    if (e instanceof ApiError && e.status === 0) {
      if (localFallback(name, args)) return true;
      toast("That command needs the engine, which is not running.", true);
    } else toast((e as Error).message, true);
    return false;
  }
}

export function handleUiAction(a: any): void {
  if (!a) return;
  if (a.type === "open_tab" && a.tab) { state.rpTab = String(a.tab).toLowerCase() as any; state.rpOpen = true; state.view = "chat"; document.body.classList.remove("rp-closed"); emit("nav", "rp"); }
  else if (a.type === "open_view" && a.view) { state.view = a.view; if (a.section) state.settingsSection = a.section; emit("nav"); }
  else if (a.type === "set_gear" && a.gear) { state.gear = a.gear as Gear; persist(); emit("composer"); }
  else if (a.type === "open_shortcuts") openShortcuts();
}

// reflect mode-style commands in the composer immediately; the engine also records them on the thread
function afterLocalEffect(name: string, args: string): void {
  const n = canon(name);
  if (n === "/quick") state.gear = "Quick"; else if (n === "/flow") state.gear = "VectoFlow"; else if (n === "/orchestrator" || n === "/orch") state.gear = "Orchestrator"; else if (n === "/hive") state.gear = "VectoHive";
  else if (n === "/shield" && SHIELD_ORDER.includes(args as Shield)) state.shield = args as Shield;
  else if (n === "/effort" && EFFORTS.includes(args)) state.effort = args;
  else if (n === "/model" && args) { state.model = args.trim(); localStorage.setItem("vc.modelPicked", "1"); }
  else if (n === "/clear") void newChat();
  persist();
}
function canon(name: string): string {
  const c = state.commands.find((x) => x.name === name || x.aliases.includes(name));
  return c?.name ?? name;
}

function localFallback(name: string, args: string): boolean {
  const n = canon(name);
  afterLocalEffect(name, args);
  const tab = (t: string) => { state.rpTab = t as any; state.rpOpen = true; state.view = "chat"; document.body.classList.remove("rp-closed"); emit("nav", "rp"); };
  const view = (v: string, extra?: () => void) => { state.view = v as any; extra?.(); emit("nav"); };
  switch (n) {
    case "/quick": case "/flow": case "/orchestrator": case "/orch": case "/hive": setGear(state.gear); return true;
    case "/shield": case "/effort": case "/model": emit("composer"); return true;
    case "/diff": case "/review": case "/rewind": tab("changes"); return true;
    case "/context": case "/compact": case "/autocompact": tab("context"); if (n === "/compact") void compactNow(args); return true;
    case "/agents": case "/status": tab("work"); return true;
    case "/settings": view("settings", () => { if (args) state.settingsSection = args; }); return true;
    case "/hooks": view("settings", () => { state.settingsSection = "hooks"; }); return true;
    case "/usage": case "/doctor": view("settings", () => { state.settingsSection = "providers"; }); return true;
    case "/mcp": case "/plugins": view("extensions", () => { state.extTab = n === "/mcp" ? "mcp" : "plugins"; }); return true;
    case "/schedule": case "/loop": view("schedules"); return true;
    case "/memory": view("extensions", () => { state.extTab = "rules"; }); return true;
    case "/clear": return true;
    case "/resume": openPalette(); return true;
    default: return false;
  }
}

// ---------- wiring ----------
export function initComposer(): void {
  acts["menu"] = async (btn, ev) => {
    ev.stopPropagation();
    const id = "menu-" + btn.dataset.menu;
    const m = document.getElementById(id)!;
    const open = m.classList.contains("open");
    closeMenus(); closeSuggest();
    if (!open) {
      if (btn.dataset.menu === "worktree" && state.projectId) { void loadWorktrees(); }
      m.classList.add("open");
      btn.setAttribute("aria-expanded", "true");
    }
  };
  document.addEventListener("click", (e) => { if (!(e.target as HTMLElement).closest(".pf-menu-host")) closeMenus(); if (!(e.target as HTMLElement).closest("#composer")) closeSuggest(); });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") { closeMenus(); closeSuggest(); } });
  acts["pick-gear"] = (b) => { setGear(b.dataset.id as Gear); closeMenus(); };
  acts["pick-shield"] = (b) => { setShield(b.dataset.id as Shield); closeMenus(); };
  acts["pick-model"] = (b) => { state.model = b.dataset.id!; localStorage.setItem("vc.modelPicked", "1"); persist(); const t = activeThread(); if (t) void patchThread(t.id, { model: state.model }); emit("composer"); closeMenus(); };
  acts["pick-custom-model"] = async () => {
    closeMenus();
    const chosen = await askText("Custom model name", "Enter a model name (for example: opus, agy:gemini-4-neon-high, or codex:gpt-6.2-sol)", { okLabel: "Use model" });
    if (!chosen || !chosen.trim()) return;
    state.model = chosen.trim();
    localStorage.setItem("vc.modelPicked", "1");
    persist();
    const t = activeThread();
    if (t) void patchThread(t.id, { model: state.model });
    emit("composer");
  };
  acts["pick-effort"] = (b) => { state.effort = b.dataset.id!; persist(); const t = activeThread(); if (t) void patchThread(t.id, { effort: state.effort }); emit("composer"); };
  acts["pick-project"] = (b) => { closeMenus(); void selectProject(b.dataset.id || null); };
  acts["pick-worktree"] = (b) => {
    const nextWt = b.dataset.name!;
    const changed = state.worktree !== nextWt;
    state.worktree = nextWt; persist();
    const t = activeThread(); if (t) void patchThread(t.id, { worktree: state.worktree });
    closeMenus();
    if (changed) emit("worktree-reset");
    emit("composer", "files", "changes", "context");
  };
  acts["new-worktree"] = async () => {
    closeMenus();
    const pid = state.projectId ?? state.projects[0]?.id ?? null;
    if (!pid) { toast("Add a project folder first.", true); openAddProject(); return; }
    const raw = await askText("Try a change (new safe copy)", "Short name, for example fix-login", { okLabel: "Create safe copy" });
    if (!raw) return;
    const slug = raw.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 48);
    if (!slug) { toast("Use letters or numbers for the safe copy name, like fix-login.", true); return; }
    try {
      const res = await post<{ worktree?: { name?: string } }>(`/api/projects/${pid}/worktrees`, { name: slug, baseBranch: activeProject()?.defaultBranch ?? "main", runSetup: true });
      const created = res?.worktree?.name || slug;
      state.worktree = created;
      persist();
      const t = activeThread();
      if (t) void patchThread(t.id, { worktree: created });
      await loadWorktrees();
      emit("composer", "files", "changes", "context");
      toast(`Safe copy "${created}" is ready.`);
    } catch (e) {
      toast((e as Error).message || "Could not create safe copy.", true);
    }
  };
  acts["rm-chip"] = (b) => { state.chips.splice(Number(b.dataset.i), 1); renderComposer(); };
  acts["pick-command"] = (b) => { const c = state.commands.find((x) => x.name === b.dataset.command); if (c) pickCommand(c); };
  acts["pick-mention"] = (b) => pickMention(Number(b.dataset.i));
  acts["attach-files"] = async (_b, ev) => {
    ev.stopPropagation();
    closeMenus();
    const paths = await pickFiles();
    if (!paths.length) return;
    for (const p of paths) {
      const label = p.split(/[\\/]/).filter(Boolean).pop() || p;
      const val = "@" + p;
      if (!state.chips.some((c) => c.value === val)) {
        state.chips.push({ kind: "file", label, value: val });
      }
    }
    renderComposer();
    ta.focus();
    toast(`Attached ${paths.length} file${paths.length === 1 ? "" : "s"}.`);
  };
  acts["ins"] = (b, ev) => { ev.stopPropagation(); closeMenus(); ta.value = (ta.value ? ta.value + " " : "") + b.dataset.ch!; autosize(); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); updateMenus(); };
  acts["send"] = () => void submit();
  acts["dictate"] = () => { closeMenus(); toggleMic(document.getElementById("dictate-btn") || document.getElementById("mic-btn")!, ta); };
  acts["open-context"] = () => { state.rpTab = "context"; state.rpOpen = true; state.view = "chat"; document.body.classList.remove("rp-closed"); emit("nav", "rp"); };
  document.addEventListener("keydown", (e) => {
    if (e.key === "Tab" && e.shiftKey && document.activeElement?.tagName !== "TEXTAREA" && state.view === "chat" && !document.querySelector(".overlay-bg") && !(document.activeElement as HTMLElement)?.closest?.(".menu")) { /* leave normal focus order outside the composer */ }
  });
  void openThread; void openAddProject;
}






