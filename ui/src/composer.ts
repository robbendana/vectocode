import {chooseAttachments,converting,documentChips,imagePayload,importAttachments,pasteText,pictures,rememberPictures,renderAttachments} from "./attachments";
import { esc, icon, $, fuzzy } from "./dom";
import { renderContextButton } from "./chat-context";
import { state, emit, persist, on, toast, activeThread, activeProject, selectedWorktree, missingWorktree, inProject } from "./state";
import { get, post, q, ApiError } from "./api";
import { acts } from "./actions";
import {
  createThread, openThread, refreshThread, refreshMessages, loadThreads, loadWorktrees, selectProject, patchThread, loadWork, registerRun, chatDefaultsPending,
} from "./data";
import type { Shield, CommandItem } from "./types";
import { openShortcuts, openAddProject, askText, openPalette, confirmBox, openCommandResult } from "./overlays";
import { pickFiles } from "./native";
import { openWorkItem, showPanel } from "./panels";
import { openScheduleSection } from "./schedules-view";
import { dictationNotice, stopMic, toggleMic } from "./mic";
import { acceptSpokenRequest, checkDictatedDraft, markDictatedDraft, spokenRequest, stopReading } from "./duet";
import { renderDraftBar } from "./review";
import { abandonVoiceStart, afterVoiceCommand, haltVoiceInput, voiceRequestEpoch } from "./voice";
import { effectiveByKey, loadSettings } from "./settings-store";
import { expandStatusLine } from "./settings-view";
import { draftReload } from "./draft-reload";
import { availableHelpers, consumeOptions, modeFor, modeOptions, validGear } from "./modes";
import { previewFleet, showWorkingModes } from "./fleet";
import { checkCurrentProject } from "./project-checks";
import { openRunPlan, openRunChecks } from "./verification";
import { prepareMediaSend } from "./media-share";
import { getLang, translated as tr } from "./i18n";

type ModeOption<T> = { id: T; label: string; glyph: string; d: string; note?: string };
const SHIELDS: ModeOption<Shield>[] = [
  { id: "Guarded", label: "Careful", glyph: "lock", d: "Ask before edits and commands." },
  { id: "Balanced", label: "Balanced", glyph: "shield", note: "Recommended", d: "Allow edits. Ask before risky or external steps." },
  { id: "Full Auto", label: "Full Auto", glyph: "automatic", note: "YOLO", d: "Run tools and make changes without asking." },
  { id: "Plan", label: "Plan only", glyph: "plan", d: "Inspect files and draft a plan without edits." },
];

function renderModeMenu(kind: "shield", choices: ModeOption<string>[], selected: string): void {
  const menu = $(`#menu-${kind}`, el)!;
  const trigger = $(`#${kind}-btn`, el)!;
  // Background refreshes must not replace a focused option.
  if (menu.dataset.current === selected) return;
  const current = choices.find(c => c.id === selected);
  const title = "Safety Shield";
  menu.dataset.current = selected;
  trigger.dataset[kind] = selected;
  trigger.setAttribute("aria-controls", menu.id);
  trigger.setAttribute("aria-describedby", `${kind}-label`);
  trigger.innerHTML = `${icon(current?.glyph ?? "shield", 16, "mode-icon")}<span id="${kind}-label">${esc(current?.label ?? selected)}</span> ${icon("chev", 11, "car")}`;
  menu.setAttribute("aria-label", title);
  menu.innerHTML = `<div class="mode-title" aria-hidden="true">${title}</div>` + choices.map(c => {
    const active = c.id === selected;
    const attrs = `class="mi ${active ? "cur" : ""}" role="menuitemradio" aria-checked="${active}" data-id="${esc(c.id)}"`;
    const row = `${icon(c.glyph, 18, "mode-icon")}<span class="mode-copy">
      <span class="nm">${esc(c.label)}${c.note ? `<small>${esc(c.note)}</small>` : ""}</span>
      <span class="ds">${esc(c.d)}</span></span>${active ? icon("check", 16, "mode-check") : ""}`;
    return `<button data-act="pick-shield" ${attrs}>${row}</button>`;
  }).join("");
}

export const SHIELD_ORDER = SHIELDS.map((s) => s.id);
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
const draftRoute = () => JSON.stringify([state.projectId, state.threadId, state.worktree]);
const currentDraft = () => ({
  text: ta.value, chips: state.chips, start: ta.selectionStart, end: ta.selectionEnd, direction: ta.selectionDirection,
});
const savedDrafts = new Map<string, ReturnType<typeof currentDraft>>();
let displayedDraft = "";
let draftEpoch = 0;
let mentionRequest = 0;

function draftSnapshot() {
  const drafts = new Map(savedDrafts);
  if (ta.value || state.chips.length) drafts.set(displayedDraft, currentDraft());
  // Images and transcript snapshots never pass through a reload handoff.
  for (const [route, draft] of drafts) {
    const chips = draft.chips.filter(chip => chip.kind !== "media");
    if (!chips.length && !draft.text) drafts.delete(route);
    else if (chips.length !== draft.chips.length) drafts.set(route, { ...draft, chips });
  }
  return drafts.size ? { demo: state.demo, active: displayedDraft, drafts } : null;
}
let previousDrafts: Promise<ReturnType<typeof draftSnapshot>>;

export async function recoverDrafts(): Promise<void> {
  const previous = await previousDrafts;
  if (!previous) return;
  if (previous.demo !== state.demo || !state.live) { previous.drafts.clear(); return; }
  for (const [route, draft] of previous.drafts) {
    const [pid, tid] = JSON.parse(route);
    if (pid && !state.projects.some((p) => p.id === pid && !p.archived)) continue;
    if (tid && !state.threads.some((t) => t.id === tid && !t.archived)) continue;
    if (!savedDrafts.has(route)) savedDrafts.set(route, draft);
  }
  previous.drafts.clear();
  // Never replace work typed or selected while the engine was starting.
  if (ta.value || state.chips.length || state.threadId || state.view !== "chat") {
    savedDrafts.delete(displayedDraft);
    return;
  }
  const [project, thread, worktree] = JSON.parse(previous.active);
  if (thread && savedDrafts.has(previous.active) && project === state.projectId &&
      state.threads.some((t) => t.id === thread && inProject(t.projectId) && (t.worktree || "main") === worktree)) {
    await openThread(thread);
  } else if (savedDrafts.has(displayedDraft)) {
    displayedDraft = "";
    renderComposer();
  }
}

function restoreDraft(): void {
  const route = draftRoute();
  if (displayedDraft === route) return;
  if (displayedDraft && (ta.value || state.chips.length)) {
    savedDrafts.set(displayedDraft, currentDraft());
  }
  if (displayedDraft) stopMic(true);
  closeMenus(); closeSuggest();
  const saved = savedDrafts.get(route);
  savedDrafts.delete(route);
  displayedDraft = route;
  draftEpoch++;
  ta.value = saved?.text ?? "";
  if (saved) ta.setSelectionRange(saved.start, saved.end, saved.direction);
  state.chips = saved?.chips ?? [];
  updateCommandState();
  autosize();
}

export function composerEl(): HTMLElement { return el; }

// Native attachments are references to exact files, not uploads. Browser
// File.name alone cannot distinguish a dropped file from a project namesake.
function attachFilePaths(paths: unknown[]): void {
  if (!paths.length) return;
  const fullPath = (p: unknown): p is string =>
    typeof p === "string" && /^(?:\/|[a-z]:[\\/]|\\\\[^\\]+\\)/i.test(p) &&
    !/[\r\n\0]/.test(p) && !/[\\/]$/.test(p);
  if (!paths.every(fullPath)) {
    toast("No files attached. Use + Attach files or @ to choose the exact file.", true);
    return;
  }
  const before = state.chips.length;
  for (const path of paths) {
    const value = "@" + path;
    if (!state.chips.some(c => c.value === value)) {
      state.chips.push({ kind: "file", label: path.split(/[\\/]/).pop() || path, value });
    }
  }
  const added = state.chips.length - before;
  if (added) renderComposer();
  ta.focus();
  toast(added ? "Attached " + added + (added === 1 ? " file." : " files.") : "Already attached.");
}

export function buildComposer(): HTMLElement {
  el = document.createElement("div");
  el.className = "composer-stack";
  el.id = "composer";
  el.innerHTML = `
    <div class="voice-dock" id="voice-dock" data-testid="voice-dock" hidden></div>
    <div class="draft-bar" id="draft-bar" role="status"></div>
    <div class="steer-banner" id="steer-banner" role="status"></div>
    <div class="composer-box">
      <div class="uploads"></div>
      <div class="env-tray" id="env-tray">
        <span class="env-item env-local" tabindex="0" aria-label="This Computer (Local)" title="Files and commands use this computer. The model may run elsewhere.">${icon("monitor", 13)}<span class="lbl">This Computer (Local)</span></span>
        <span class="env-sep" aria-hidden="true"></span>
        <span class="pf-menu-host"><button class="env-item" id="project-btn" data-act="menu" data-menu="project" aria-haspopup="menu" aria-expanded="false" aria-label="Choose project folder" aria-describedby="project-label">${icon("folder", 13)}<span class="ell" id="project-label" style="max-width:140px">No project</span> ${icon("chev", 10, "car")}</button><div class="menu pop-up env-menu" id="menu-project" role="menu" style="bottom:30px;left:0"></div></span>
        <span class="pf-menu-host"><button class="env-item env-wt mono" id="worktree-btn" data-act="menu" data-menu="worktree" aria-haspopup="menu" aria-expanded="false" aria-label="Choose main folder or safe copy" aria-describedby="worktree-label" title="Work in your main folder or a safe copy">${icon("branch", 13)}<span class="ell" id="worktree-label" style="max-width:140px">main</span> ${icon("chev", 10, "car")}</button><div class="menu pop-up env-menu" id="menu-worktree" role="menu" style="bottom:30px;left:0"></div></span>
        <span id="env-chips" class="env-chips"></span>
      </div>
      <button id="duet-stop" type="button" class="btn-sec btn-sm" data-act="duet-stop" aria-label="Stop reading" title="Stop reading" hidden>${icon("speakerOff", 14)} <span>Stop reading</span></button>
      <div class="prompt-box">
        <div class="mode-pill" id="mode-pill" role="status">${icon("term", 15)}<strong>Terminal</strong><span></span></div>
        <label class="sr" for="prompt">Message</label>
        <textarea id="prompt" rows="1" autocomplete="off" spellcheck="true"></textarea>
        <div id="dictation-state" role="status"></div>
        <div class="prompt-foot">
          <div class="pf-left">
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="menu" data-menu="attach" aria-haspopup="menu" aria-expanded="false" title="Attach files or insert actions" aria-label="Attach or insert">${icon("plus", 14)}</button><div class="menu pop-up" id="menu-attach" role="menu"></div></span>
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="working-modes" id="gear-btn" aria-controls="rp-body" aria-expanded="false" aria-label="Choose working mode" aria-describedby="gear-label"></button></span>
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="menu" data-menu="model" id="model-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Choose AI model and effort" aria-describedby="selected-model"></button><div class="menu pop-up" id="menu-model" role="menu" style="min-width:236px"></div></span>
          </div>
          <div class="pf-right">
            <span class="pf-menu-host"><button class="quiet-ctrl" data-act="menu" data-menu="shield" id="shield-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Choose Safety Shield"></button><div class="menu pop-up" id="menu-shield" role="menu"></div></span>
            <button class="ctx-ring" id="ctx-ring" data-testid="context-indicator" data-act="open-context" aria-controls="rp-body" aria-label="Chat memory"></button>
            <button class="quiet-ctrl dictate-btn" id="dictate-btn" data-testid="dictate-btn" data-act="dictate" title="Dictate into message" aria-label="Dictate into message">${icon("mic", 14)}</button>
            <button class="quiet-ctrl mic-btn" id="mic-btn" data-testid="voice-mic" data-voice-live data-act="voice-toggle" title="Start voice with microphone" aria-label="Start voice with microphone">${icon("wave", 14)}</button>
            <button class="circle-send" id="send-btn" data-act="send" title="Send" aria-label="Send">${icon("up", 14)}</button>
          </div>
        </div>
        <div class="menu up" id="slash-menu" role="listbox" aria-label="Quick actions"></div>
      </div>
    </div>
    <div class="compact-warning" role="status"></div>
    <div class="status-line mono" id="status-line" aria-live="off"></div>`;
  ta = $<HTMLTextAreaElement>("#prompt", el)!;
  ta.addEventListener("beforeinput", () => {
    if (ta.selectionStart === 0 && ta.selectionEnd === ta.value.length) markDictatedDraft("");
  });
  previousDrafts = draftReload(draftSnapshot);
  ta.addEventListener("input", onInput);
  // Divider changes can wrap or unwrap a draft without an input event.
  let promptWidth = 0;
  new ResizeObserver(([entry]) => {
    const width = entry.contentRect.width;
    if (width && width !== promptWidth) { promptWidth = width; autosize(); }
  }).observe(ta);
  ta.addEventListener("keydown", onKey);
  const canAttach=()=>!ta.disabled && !ta.readOnly && displayedDraft===draftRoute();
  ta.addEventListener("vc-paste",e=>{
    if(canAttach() && pasteText((e as CustomEvent<string>).detail)) e.preventDefault();
  });
  ta.addEventListener("paste",e=>{
    const data=e.clipboardData;
    if(!data || !canAttach())return;
    if(data.files.length){
      e.preventDefault();
      const epoch=draftEpoch;
      void importAttachments(Array.from(data.files),()=>epoch===draftEpoch && canAttach());
    } else if(pasteText(data.getData("text/plain") || data.getData("text/html"))) e.preventDefault();
  });
  const mic=el.querySelector<HTMLElement>("#dictate-btn")!;
  new MutationObserver(()=>{
    const busy=mic.getAttribute("aria-busy")==="true";
    const live=mic.classList.contains("live");
    const indicator = el.querySelector("#dictation-state")!;
    if (!indicator.querySelector(".mic-strip")) indicator.textContent = busy ? tr("Transcribing…") : "";
    mic.title=tr(busy?"Transcribing…":live?"Finish dictation":"Dictate into message");
    mic.setAttribute("aria-label",mic.title);
  updateCommandState();
  }).observe(mic,{attributes:true,attributeFilter:["aria-busy","class","data-mic-starting"]});
  const box = $(".composer-box", el)!;
  box.addEventListener("dragover", (e) => { e.preventDefault(); box.classList.add("drag"); });
  box.addEventListener("dragleave", () => box.classList.remove("drag"));
  box.addEventListener("drop", (e) => {
    e.preventDefault();
    box.classList.remove("drag");
    const files = Array.from(e.dataTransfer?.files ?? []);
    const epoch=draftEpoch;
    if(files.length) void importAttachments(files,()=>epoch===draftEpoch && canAttach());
  });
  for (const t of ["composer", "thread", "projects", "threads", "settings"]) on(t, renderComposer);
  on("chat-context", () => renderContextButton($("#ctx-ring", el)!));
  on("commands", () => { if (menuKind === "slash") updateMenus(); });
  renderComposer(); renderDraftBar();
  return el;
}

export function setDraft(v: string): void { ta.value = v; autosize(); updateMenus(); }
export function focusPrompt(): void { ta?.focus(); }

// A plugin only prepares text. Keep a later edit or an in-progress command intact.
export function insertPluginDraft(text: string, replaceCommand?: string): boolean {
  if (!ta || !text?.trim() || displayedDraft !== draftRoute()) {
    toast("Return to the original chat before inserting the plugin draft.", true);
    return false;
  }
  const current = ta.value.trim();
  if ((replaceCommand !== undefined && current && current !== replaceCommand) ||
      (replaceCommand === undefined && (/^[!/]/.test(current) || current === "?"))) {
    toast("Your draft was kept. Finish the existing command before inserting another prompt.", true);
    return false;
  }
  state.view = "chat";
  emit("nav", "composer");
  setDraft(current && replaceCommand === undefined ? ta.value + "\n\n" + text : text);
  focusPrompt();
  toast("Draft ready. Review it before sending.");
  return true;
}

function autosize(): void { ta.style.height = "auto"; ta.style.height = Math.min(ta.scrollHeight, 220) + "px"; }

let lastProjMenuHtml = "";
let lastWtMenuHtml = "";
let lastChipsHtml = "";

export function renderComposer(): void {
  if (!el) return;
  restoreDraft();
  const focused = document.activeElement as HTMLElement | null;
  const menu = focused?.closest<HTMLElement>("#composer .menu.pop-up.open");
  const t = activeThread();
  const proj = activeProject();
  const wt = selectedWorktree();
  ta.placeholder = t ? `Ask anything${proj ? " about " + proj.name : ""}...` : "Ask anything, type @ to pick a file, or / for quick actions";
  if (state.draft) { ta.value = state.draft; state.draft = ""; autosize(); ta.focus(); updateMenus(); }

  const projLabel = $("#project-label", el);
  if (projLabel) projLabel.textContent = proj?.name ?? (state.projectId ? "Project unavailable" : "No project");
  const wtLabel = $("#worktree-label", el);
  const rawWt = wt?.branch ?? state.worktree ?? "main";
  if (wtLabel) wtLabel.textContent = missingWorktree() ? `Unavailable · ${rawWt}` : wt?.isMain || rawWt === "main" ? rawWt : `Safe copy · ${rawWt}`;

  $("#project-btn", el)!.title = tr("Choose project folder") + " · " + (projLabel?.textContent ?? "");
  $("#worktree-btn", el)!.title = tr("Choose main folder or safe copy") + " · " + (wtLabel?.textContent ?? "");
  const critical = [
    state.projectId && !proj ? tr("Project unavailable") : "",
    missingWorktree() ? wtLabel?.textContent : "",
    state.shield === "Full Auto" ? tr("Full Auto") + " · " + tr("Run tools and make changes without asking.") : ""
  ].filter(Boolean);
  $(".compact-warning", el)!.textContent = critical.join(" · ");

  renderAttachments(el.querySelector(".uploads")!);
  const chipsHtml = state.chips.map((c, i) => {
    if (c.kind === "document" || c.kind === "picture") return "";
    const quote = c.kind === "quote";
    const name = quote ? c.label : c.value;
    return `<span class="chip${quote ? " quote" : ""}" data-chip="${esc(c.value)}" title="${esc(quote ? c.text ?? name : name)}">
      ${icon(quote ? "reply" : "file", 15)}<span class="ell">${esc(name)}</span>
      <button type="button" data-act="rm-chip" data-i="${i}" aria-label="Remove ${esc(name)}">${icon("x", 12)}</button>
    </span>`;
  }).join("");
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

  const wtMenuHtml = `${(state.worktrees.length ? state.worktrees : [{ id: "m", name: "main", branch: "main", isMain: true }]).map((w) => `<button class="mi ${w.name === state.worktree ? "cur" : ""}" data-act="pick-worktree" data-name="${esc(w.name)}"><span class="nm">${esc(w.branch || w.name)}</span><span class="ds">${(w as any).isMain || w.name === "main" ? "Main folder" : "Safe copy"}</span></button>`).join("")}<button class="mi" data-act="new-worktree"><span class="nm">Create safe copy…</span></button>`;
  if (wtMenuHtml !== lastWtMenuHtml) {
    lastWtMenuHtml = wtMenuHtml;
    $("#menu-worktree", el)!.innerHTML = wtMenuHtml;
  }

  const mode = modeFor(state.gear);
  const gearButton = $("#gear-btn", el)!;
  gearButton.dataset.gear = state.gear;
  gearButton.title = tr("Choose working mode") + " · " + (mode?.label ?? state.gear);
  gearButton.setAttribute("aria-expanded", String(state.rpOpen && state.rpTab === "work" && state.workPage === "modes"));
  gearButton.innerHTML = `${icon(mode?.glyph ?? "quick", 16, "mode-icon")}<span id="gear-label">${esc(mode?.label ?? state.gear)}</span> ${icon("chev", 11, "car")}`;
  const effRaw = state.effort || "medium";
  const eff = effRaw[0].toUpperCase() + effRaw.slice(1);
  const modelLabel = modelDisplayLabel(state.model);
  const modelButton = $("#model-btn", el)!;
  modelButton.title = tr("Choose AI model and effort") + " · " + modelLabel + " · " + eff + (state.model === modelLabel ? "" : " · " + state.model);
  modelButton.innerHTML = `${icon("model", 16, "compact-glyph")}<span class="ell" id="selected-model" style="max-width:170px" title="${esc(state.model)}">${esc(modelLabel)} · ${esc(eff)}</span> ${icon("chev", 10, "car")}`;
  $("#menu-model", el)!.innerHTML = modelGroupsHtml();
  renderModeMenu("shield", SHIELDS, state.shield);
  const shield = SHIELDS.find(s => s.id === state.shield);
  $("#shield-btn", el)!.title = [tr("Safety Shield"), tr(shield?.label ?? state.shield), tr(shield?.d ?? "")].filter(Boolean).join(" · ");
  $("#menu-attach", el)!.innerHTML = `<button class="mi" data-act="import-files"><span class="nm">Add files or screenshots…</span><span class="ds">Read contents</span></button><button class="mi" data-act="attach-files"><span class="nm">Reference a local path…</span><span class="ds">Browse PC</span></button><button class="mi" data-act="ins" data-ch="@"><span class="nm">@ Pick a project file or helper</span><span class="ds">Mention</span></button><button class="mi" data-act="ins" data-ch="/"><span class="nm">/ Quick actions</span><span class="ds">Commands</span></button>`;

  renderContextButton($("#ctx-ring", el)!);

  const sb = $("#steer-banner", el)!;
  if (state.steers.length) { sb.classList.add("on"); sb.innerHTML = `<span>${state.steers.length} follow-up note${state.steers.length > 1 ? "s" : ""} queued. VectoCode will read ${state.steers.length > 1 ? "them" : "it"} at the next safe pause.</span>`; }
  else sb.classList.remove("on");
  const send = $<HTMLButtonElement>("#send-btn", el)!;
  send.classList.toggle("stop", false);
  updateCommandState();
  if (menu && focused && !focused.isConnected) {
    const replacement = Array.from(menu.querySelectorAll("button")).find((b) =>
      b.dataset.act === focused.dataset.act && b.dataset.id === focused.dataset.id && b.dataset.name === focused.dataset.name);
    (replacement ?? menu.querySelector("button"))?.focus({ preventScroll: true });
  }
  const sl = $("#status-line", el);
  if (sl) {
    const raw = String(effectiveByKey("statusLine") ?? "").trim();
    sl.hidden = !raw;
    sl.textContent = raw ? expandStatusLine(raw) : "";
    sl.title = sl.textContent;
    sl.dataset.default = String(raw === "{branch} | {gear} | {shield} | {contextPct}%");
  }
}

function closeMenus(except = ""): void {
  el.querySelectorAll(".menu.pop-up.open").forEach((m) => {
    if (m.id !== except) {
      m.classList.remove("open");
      m.previousElementSibling?.setAttribute("aria-expanded", "false");
      if (m.contains(document.activeElement)) (m.previousElementSibling as HTMLElement | null)?.focus({ preventScroll: true });
    }
  });
}
function closeSuggest(): void {
  clearTimeout(mentionTimer);
  mentionRequest++;
  menuKind = "";
  ta?.removeAttribute("aria-activedescendant");
  $("#slash-menu", el)!.classList.remove("open");
}

function onInput(): void {
  checkDictatedDraft(ta.value);
  autosize();
  updateMenus();
}

function updateCommandState(): void {
  const command=ta.value.trimStart().startsWith("!");
  const blocked=command && state.chips.length>0;
  const es=getLang()==="es";
  const label=$("#mode-pill",el)!;
  label.classList.toggle("on",command);
  const hint=blocked ? (es?"Quita los adjuntos para ejecutar.":"Remove attachments to run.")
    : (es?"Se ejecuta en la carpeta del proyecto.":"Runs in the project folder.");
  const note=label.querySelector("span")!;
  if(note.textContent!==hint) note.textContent=hint;
  const send=$<HTMLButtonElement>("#send-btn",el)!;
  const pending = dictationNotice(el.querySelector<HTMLElement>("#dictate-btn")!);
  send.disabled=blocked || !!pending;
  send.title=pending || (blocked?hint:command?(es?"Enviar comando":"Submit command"):
    tr(state.gear==="VectoHive"?"Review assignments":state.busy || activeThread()?.status==="running"?"Send as a follow-up note":"Send"));
  send.setAttribute("aria-label",send.title);
}

function updateMenus(): void {
  const v = ta.value;
  updateCommandState();
  if (v.startsWith("/") && !/\s/.test(v.slice(0, ta.selectionStart))) { renderSlash(v.slice(1).split(/\s/)[0]); return; }
  const caret = ta.selectionStart;
  const m = /(^|\s)@([\w./:\\-]*)$/.exec(v.slice(0, caret));
  if (m) { renderMention(m[2]); return; }
  closeSuggest();
}

function slashMatches(qv: string): CommandItem[] {
  const scored = state.commands.filter(c=>qv || c.source==="builtin").map((c) => {
    const names = [c.name, ...c.aliases];
    const s = names.includes("/"+qv.toLowerCase()) ? Infinity : Math.max(...names.map((n) => fuzzy(qv, n.slice(1))), fuzzy(qv, c.description) * 0.3);
    return { c, s };
  }).filter((x) => x.s >= 0);
  if (qv) scored.sort((a, b) => b.s - a.s);
  return scored.map((x) => x.c);
}

function renderSlash(qv: string): void {
  const items = slashMatches(qv);
  const m = $("#slash-menu", el)!;
  menuKind = "slash"; menuSel = 0;
  let last = "";
  m.innerHTML = items.map((c, i) => {
    const head = c.category !== last ? `<div class="mh">${esc(c.category)}</div>` : "";
    last = c.category;
    return `${head}<button class="mi ${i===menuSel?"sel":""}" id="vc-command-${i}" role="option" aria-selected="${i===menuSel}" data-act="pick-command" data-command="${esc(c.name)}" data-i="${i}"><span class="nm">${esc(c.name)}</span><span class="ds">${esc(tr(c.description))}</span></button>`;
  }).join("") || '<div class="empty">No quick action matches that.</div>';
  m.classList.add("open");
  if(items.length)ta.setAttribute("aria-activedescendant","vc-command-0");
  else ta.removeAttribute("aria-activedescendant");
  m.scrollTop=0;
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
  const request = ++mentionRequest;
  mentionItems = [];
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
      if (request !== mentionRequest) return;
      mentionItems = r.mentions?.length ? r.mentions.slice(0, 30) : BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase()));
    } catch {
      if (request !== mentionRequest) return;
      mentionItems = BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase()));
    }
    loading = false;
    if (menuKind === "mention") { menuSel = 0; paint(); }
  }, qv ? 110 : 0);
  paint();
}

function pickCommand(c: CommandItem, insertOnly=false): void {
  const tail=ta.value.replace(/^\/\S*/, "");
  ta.value=c.name+(tail||" ");
  autosize(); closeSuggest(); updateCommandState(); ta.focus();
  if(!insertOnly && c.source==="builtin" && !c.args && !tail.trim()) void submit();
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
  if (e.isComposing) return;
  if (menuKind) {
    const items = el.querySelectorAll<HTMLElement>("#slash-menu .mi");
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      menuSel = (menuSel + (e.key === "ArrowDown" ? 1 : -1) + items.length) % Math.max(1, items.length);
      items.forEach((n,i)=>{
        n.classList.toggle("sel",i===menuSel);
        if(menuKind==="slash")n.setAttribute("aria-selected",String(i===menuSel));
      });
      if(menuKind==="slash"&&items.length) ta.setAttribute("aria-activedescendant",items[menuSel].id);
      items[menuSel]?.scrollIntoView({ block: "nearest" });
      return;
    }
    if (e.key === "Escape") { closeSuggest(); e.preventDefault(); return; }
    if ((e.key === "Enter" || e.key === "Tab") && !e.shiftKey && items.length) {
      if (menuKind === "slash") {
        const token=ta.value.split(/\s/)[0].toLowerCase();
        const c=state.commands.find(item=>item.name===items[menuSel]?.dataset.command);
        // Enter on a fully typed name is authoritative. A fuzzy suggestion
        // must never dispatch a different action for an old or unknown name.
        if(c && (e.key==="Tab" || menuSel>0 || token==="/" || c.name!==token && c.name.startsWith(token))){
          e.preventDefault();pickCommand(c,e.key==="Tab"||token==="/");return;
        }
        closeSuggest();
      } else { e.preventDefault(); pickMention(menuSel); return; }
    }
  }
  if (e.key === "Tab") { closeSuggest(); return; }
  if (e.key === "?" && ta.value === "") { e.preventDefault(); openShortcuts(); return; }
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); void submit(); }
  if (e.key === "Backspace" && ta.value === "" && state.chips.length) { state.chips.pop(); renderComposer(); }
}

let updatingTarget = false;
async function updateTarget(change: { shieldMode: Shield } | { worktree: string }): Promise<boolean> {
  if (updatingTarget || submitting) return false;
  const before = displayedDraft;
  const t = activeThread();
  updatingTarget = true;
  try {
    if (t && !await patchThread(t.id, change)) return false;
    if (displayedDraft !== before || draftRoute() !== before) return false;
    if ("shieldMode" in change) state.shield = change.shieldMode;
    else {
      state.worktree = change.worktree;
      persist();
      emit("worktree-reset", "files", "changes");
    }
    emit("composer", "context");
    return true;
  } finally { updatingTarget = false; }
}

export async function createWorktree(): Promise<void> {
  closeMenus();
  const project = activeProject();
  if (!project || project.archived) {
    toast("Choose a project folder first.", true);
    if (!state.projects.some((p) => !p.archived)) openAddProject();
    else if (ta.isConnected && !state.rpExpanded && !document.body.classList.contains("m-rp")) $("#project-btn", el)?.click();
    return;
  }
  const before = draftRoute();
  const raw = await askText(`Create a safe copy in ${project.name}`, `Start from ${project.defaultBranch || "main"}. Configured setup scripts will run in the new folder. Enter a short name, for example fix-login.`, { okLabel: "Create safe copy" });
  if (!raw || before !== draftRoute()) return;
  const name = raw.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 48);
  if (!name || name === "main" || state.worktrees.some((w) => w.name === name)) {
    toast("Choose an unused name with letters, numbers, hyphens or underscores.", true);
    return;
  }
  try {
    const result = await post<{ worktree: { name: string }; hookResults?: { exitCode: number }[] }>(
      `/api/projects/${project.id}/worktrees`, { name, baseBranch: project.defaultBranch || "main", runSetup: true });
    const created = result.worktree?.name;
    if (!created) throw new Error("The engine did not confirm the new worktree.");
    if (state.projectId === project.id) await loadWorktrees();
    if (result.hookResults?.some((hook) => hook.exitCode !== 0)) {
      toast("The safe copy was created, but setup failed. Check the setup script before switching.", true);
      return;
    }
    if (before !== draftRoute() || !state.worktrees.some((w) => w.name === created) || !await updateTarget({ worktree: created })) {
      toast("The safe copy was created. Select it from the worktree menu when ready.");
      return;
    }
    toast(`Safe copy "${created}" is ready.`);
  } catch (error) { toast((error as Error).message, true); }
}

// ---------- sending ----------
let submitting = false;

// Fleet previews and media selections need a real destination before dispatch.
// Carry the unsent draft across this one transition only.
export async function ensureTaskThread(goal: string): Promise<boolean> {
  if (displayedDraft !== draftRoute() || updatingTarget || (!state.threadId && chatDefaultsPending)) return false;
  if (state.threadId) return true;
  const before = displayedDraft;
  const thread = await createThread(goal);
  if (!thread || displayedDraft !== before || before !== draftRoute() ||
      !inProject(thread.projectId) || (thread.worktree || "main") !== state.worktree) return false;
  state.threadId = thread.id;
  state.messages = [];
  state.view = "chat";
  displayedDraft = draftRoute();
  emit("nav", "threads", "thread", "projects", "composer");
  return true;
}

export function clearStartedGoal(goal: string) {
  if (displayedDraft === draftRoute() && ta.value.trim() === goal && !state.chips.length) setDraft("");
}

export async function submit(): Promise<void> {
  if (submitting) return;
  const pending = dictationNotice();
  if (pending) { toast(pending); return; }
  if (state.projectId && !activeProject()) {
    toast("Project unavailable. Reload the project list or choose a different folder.", true);
    return;
  }
  if (updatingTarget || (!state.threadId && chatDefaultsPending)) {
    toast("Wait for chat settings to finish loading, then send again.", true);
    return;
  }
  if (missingWorktree()) {
    toast("This worktree is unavailable. Choose another folder to continue.", true);
    return;
  }
  const owner = activeThread();
  if (displayedDraft !== draftRoute() || (state.threadId && (!owner || !inProject(owner.projectId) ||
      (owner.worktree || "main") !== state.worktree))) {
    toast("The chat changed. Check the destination and send again.", true);
    return;
  }
  const raw = ta.value;
  const text = raw.trim();
  if(converting()) {toast("Wait for the files to finish loading.",true);return;}
  const hasQuotes = state.chips.some((c) => ["quote","document","picture"].includes(c.kind));
  if (!text && !hasQuotes) {
    if (state.chips.length) toast("Add a message for these references.", true);
    return;
  }
  const command = text.startsWith("/") || text.startsWith("!") || text === "?";
  if (command && state.chips.length) {
    toast("Commands cannot include attachments. Remove them or send a message.", true);
    return;
  }
  const sent = { route: displayedDraft, chips: [...state.chips] };
  closeSuggest();
  submitting = true;
  let ok = false;
  try {
    if (!command && state.gear === "VectoHive") {
      if (state.chips.length) toast("Fleet accepts a text goal. Keep these attachments for a separate message.", true);
      else await previewFleet(text, true);
      return;
    }
    if(command && /^\/(?:goal|director|spark|path|fleet)\s+\S/i.test(text) && !state.threadId){
      const request=text.replace(/^\/\S+\s+/,"");
      if(/^\/goal\s+(?:resume|pause|edit|clear|status)$/i.test(text)){toast("Open the chat with your goal first.",true);return;}
      const options=modeOptions();
      if(!await ensureTaskThread(request)||ta.value!==raw)return;
      sent.route=displayedDraft;
      if(options.lead===state.model && options.shield===state.shield){
        Object.assign(modeOptions(),{helpers:options.helpers,independentReview:options.independentReview,hold:options.hold});
      }
    }
    if (command) ok = await runInput(text);
    else ok = await sendChat(text, sent);
  } finally {
    submitting = false;
  }
  const remaining = (chips: typeof state.chips) => chips.filter((chip) => !sent.chips.includes(chip));
  if (displayedDraft !== sent.route) {
    const draft = savedDrafts.get(sent.route);
    if (ok && draft) {
      if (draft.text === raw) draft.text = "";
      draft.chips = remaining(draft.chips);
      if (!draft.text && !draft.chips.length) savedDrafts.delete(sent.route);
    }
    return;
  }
  if (ok) {
    state.chips = remaining(state.chips);
    renderComposer();
    if (ta.value === raw) {
      ta.value = "";
      autosize();
      updateCommandState();
    }
  } else {
    updateMenus();
    ta.focus();
  }
}

export interface ReplyTarget {
  projectId: string; threadId: string; worktree: string;
  messageId: string; selection: string; expectedContent: string;
}

// An anchored reply is a new turn in the selected conversation. Share the
// send lock and run handling, leaving the composer and its attachments alone.
export async function sendReply(reply: ReplyTarget, note: string): Promise<boolean> {
  const owner = activeThread();
  const source = state.messages.find(m => m.id === reply.messageId);
  if (submitting || updatingTarget || state.busy || owner?.status === "running") {
    toast("Wait for the current task to finish before replying.", true); return false;
  }
  if (!owner || owner.archived || !inProject(owner.projectId) || (owner.worktree || "main") !== reply.worktree ||
      reply.projectId !== (state.projectId || "default") || owner.id !== reply.threadId ||
      state.worktree !== reply.worktree || missingWorktree() || (state.projectId && (!activeProject() || activeProject()?.archived)) ||
      !source || source.content !== reply.expectedContent || (source.threadId && source.threadId !== owner.id) ||
      !["assistant","user"].includes(source.role) || !note.trim() || !reply.selection.trim() || displayedDraft !== draftRoute()) {
    toast("The message or chat changed. Select the passage again.", true); return false;
  }
  if (state.gear === "VectoHive" || modeOptions().independentReview || modeOptions().helpers.length) {
    toast("Use Quote in chat to include this passage in a team task or review.", true); return false;
  }
  const content = "> " + reply.selection.split("\n").join("\n> ") + "\n\n" + note.trim();
  submitting = true;
  try { return await sendChat(content, { route: displayedDraft, chips: [] }, reply); }
  finally { submitting = false; }
}

async function sendChat(textIn: string, sent: { route: string; chips: typeof state.chips }, replyTo?: ReplyTarget, commandText=textIn, goalId?:string): Promise<boolean> {
  const { gear, model } = state;
  const pending = !replyTo && dictationNotice();
  if (pending) { toast(pending); return false; }
  const spokenTicket = replyTo ? undefined : spokenRequest(textIn);
  if ((goalId||commandText!==textIn)&&(state.busy||activeThread()?.status==="running"||ta.value.trim()!==commandText)){
    toast("Check the task and wait for this chat to be idle.",true);return false;
  }
  const options = modeOptions();
  const independentReview = options.independentReview;
  const requirePlanApproval = gear === "VectoFlow" && options.hold;
  const prevChips = sent.chips;
  const docs=documentChips(prevChips), photos=pictures(prevChips);
  let text = textIn || (docs.length ? "Read the attached documents." : photos.length ? "Review the attached images." : "");
  let t = activeThread();
  const helpers = options.helpers;
  if (helpers.length && (state.busy || t?.status==="running" || prevChips.length || !!replyTo)) {
    toast("Send a separate text request to the lead and helpers in an idle chat.",true);
    return false;
  }
  const mentions = prevChips.filter((c) => !["quote","media","document","picture"].includes(c.kind)).map((c) => c.value);
  const quotes = prevChips.filter((c) => c.kind === "quote").map((c) => "> " + (c.text ?? c.label).replace(/\n/g, "\n> "));
  if (quotes.length) text = quotes.join("\n\n") + (text ? "\n\n" + text : "");
  if ((docs.length || photos.length) && (state.busy || t?.status==="running")) {
    toast("These files are ready. Send them when the current reply finishes.",true);return false;
  }
  if (photos.length && !t) {
    const nt=await createThread(text);
    if (!nt || displayedDraft!==sent.route) return false;
    t=nt;state.threadId=nt.id;state.messages=[];state.view="chat";
    sent.route=displayedDraft=draftRoute();
    emit("nav","threads","thread","projects");
  }
  const includesMedia = photos.length>0 || prevChips.some(c => c.kind === "media");
  const media = photos.length ? await imagePayload(prevChips,text) : includesMedia ? await prepareMediaSend(prevChips, text) : null;
  if (includesMedia) {
    if (!media || displayedDraft !== sent.route || ta.value.trim() !== textIn ||
        options.independentReview !== independentReview || state.busy || !t || t.status === "running") return false;
    text = media.content;
  }
  if (t && (state.busy || t.status === "running")) {
    if (replyTo) return false;
    if (mentions.length) {
      toast("Follow-up notes only accept text. Your draft is here to send when the run ends.", true);
      return false;
    }
    try {
      await post(`/api/threads/${t.id}/steer`, { content: text });
      toast("Queued. The coordinator will read it at the next safe moment.");
      await refreshMessages(); emit("composer");
      return true;
    } catch (e) { toast((e as Error).message, true); return false; }
  }
  if (!t) {
    if (replyTo) return false;
    const nt = await createThread(text);
    if (!nt) return false;
    t = nt;
    if (displayedDraft === sent.route) {
      state.threadId = nt.id; state.messages = []; state.view = "chat";
      sent.route = displayedDraft = draftRoute();
      emit("nav", "threads", "thread", "projects");
    }
  }
  state.lastPrompt[t.id] = Date.now(); persist();
  let director;
  if (gear === "Orchestrator" && helpers.length) {
    const expected=modeOptions();
    const expectedHelpers=JSON.stringify(expected.helpers);
    const catalog = availableHelpers();
    const leads = catalog.filter(h=>h.model===model);
    if (leads.length!==1 || !state.projectId || helpers.some(h=>!catalog.some(c=>c.provider===h.provider && c.model===h.model))) {
      toast("The model list changed. Choose the lead and helpers again.",true);
      return false;
    }
    const lead=leads[0];
    const approval={lead,helpers,maxAssignments:expected.maxAssignments,projectId:state.projectId,threadId:t.id,worktree:state.worktree,shieldMode:state.shield,confirmed:true};
    const detail = [activeProject()?.name, t.title, state.worktree, state.shield].join(" · ") + "\n" +
      lead.model + " → " + helpers.map(h=>h.provider+" / "+h.model).join(", ") + "\n\n" +
      tr("Helpers may read this request and project. Only the lead can edit. Each request uses the selected provider’s allowance.") +
      (approval.maxAssignments?"\n"+tr("Assignment limit")+" · "+approval.maxAssignments:"") + "\n\n" + text;
    if (!await confirmBox("Allow these helpers for this request?",detail,"Allow and send")) return false;
    if (displayedDraft!==sent.route || ta.value.trim()!==commandText || state.chips.length || state.gear!==gear ||
        state.threadId!==approval.threadId || state.projectId!==approval.projectId || state.shield!==approval.shieldMode ||
        state.worktree!==approval.worktree || state.model!==model || state.busy || activeThread()?.status==="running" ||
        modeOptions()!==expected || expected.maxAssignments!==approval.maxAssignments || JSON.stringify(expected.helpers)!==expectedHelpers) {
      toast("The task changed. Review the helpers again.",true); return false;
    }
    director=approval;
  }
  const tempId = "local-" + Date.now();
  if (state.threadId === t.id) {
    state.messages = [...state.messages, { id: tempId, role: "user", kind: "chat", content: text, createdAt: new Date().toISOString() }];
    state.busy = true;
    emit("thread", "composer");
  }
  try {
    let r: any;
    try {
      r = await post<any>(`/api/threads/${t.id}/runs`, { content: text, mentions, gear, model,
        ...(goalId?{goalId}:{}),
        ...(director ? {director,provider:director.lead.provider} : {}),
        ...(replyTo ? { replyTo } : {}),
        ...(docs.length ? { documents:docs } : {}),
        ...media?.payload,
        ...(independentReview ? { independentReview } : {}), ...(requirePlanApproval ? { requirePlanApproval } : {}) });
      if (replyTo && (!r?.run?.id || r.run.threadId && r.run.threadId !== t.id || r.ok === false)) {
        throw new Error("Delivery is unconfirmed. Check this chat before retrying.");
      }
    } catch (err) {
      if (!goalId && !director && !docs.length && !replyTo && !includesMedia && !independentReview && !requirePlanApproval && err instanceof ApiError && (err.status === 404 || err.status === 405)) {
        r = await post<any>(`/api/threads/${t.id}/messages`, { content: text, mentions });
      } else {
        throw err;
      }
    }
    if (!replyTo) consumeOptions(options);
    if (state.threadId !== t.id) { void loadThreads(); return true; }
    if (!replyTo) acceptSpokenRequest(spokenTicket, t.id, r.run?.id, r.assistantMessage);
    if (r.userMessage) {
      if(photos.length && media?.payload.mediaFrames) rememberPictures(r.userMessage.id,photos.map((c,i)=>({name:c.label,text:media.payload.mediaFrames![i].dataUrl})));
      state.messages = state.messages.map((m) => (m.id === tempId ? r.userMessage : m));
    }
    if (r.run) {
      registerRun({ ...r.run, toolEvents: r.run.toolEvents ?? [], workerEvents: r.run.workerEvents ?? [], outputText: r.run.outputText ?? "" });
      if (requirePlanApproval && r.run.status === "running") openRunPlan(r.run.id);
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
    if (state.threadId === t.id) {
      state.busy = false;
      state.messages = state.messages.filter((m) => m.id !== tempId);
    }
    toast(e instanceof ApiError && e.status === 0 ? "Delivery is unconfirmed. Check this chat before retrying." : (e as Error).message, true);
    // A lost response is not proof that the run failed. Keep its thread and draft.
    if (state.threadId === t.id) await refreshMessages();
    return false;
  } finally {
    emit("composer", "context", "work");
  }
}

export async function runInput(input: string, shellConfirmed = false): Promise<boolean> {
  const t = activeThread();
  const { projectId, threadId, worktree } = state;
  const current = () => projectId === state.projectId && threadId === state.threadId && worktree === state.worktree;
  const name = input.split(/\s+/)[0];
  const args = input.slice(name.length).trim();
  const command = canon(name);
  const modeAction=["/spark","/director","/path","/fleet"].includes(command);
  const destination=()=>JSON.stringify([state.model,state.gear,state.shield,state.effort]);
  const before=destination();
  if(modeAction && (state.busy || t?.status==="running")){
    toast("Let the current job finish before switching modes.",true);return false;
  }
  const endingCall = command === "/voice" && /^(off|stop)$/i.test(args);
  if (endingCall) haltVoiceInput();
  const requestedCall = voiceRequestEpoch();
  if (command === "/autocompact" && args && !projectId) {
    if (!await confirmBox("Change automatic checkpoints for all projects?", "This updates the global default to " + args + ". Project overrides still apply.", "Save default") || !current()) return false;
  }
  try {
    const result = await post<any>("/api/commands/execute", {
      input, projectId, threadId, worktree,
      ...(input.startsWith("!") ? { composerShield: state.shield, shellConfirmed } : {}),
    });
    const ok = result?.ok === true;
    const message = String(result?.message ?? "");
    if (command === "/voice" && requestedCall !== voiceRequestEpoch()) {
      if (result?.kind === "voice_started") await abandonVoiceStart(result.data);
      return ok;
    }
    if (endingCall && ok) await afterVoiceCommand(args, result.data);
    if (!current() || (result?.kind === "voice_started" && state.view !== "chat")) {
      // The command still belongs to its original chat. Never navigate or start
      // capturing audio in a new project because a previous response arrived late.
      if (result?.kind === "voice_started") {
        await abandonVoiceStart(result.data);
      }
      if (ok) void loadThreads();
      toast(ok ? "The command completed in the previous chat." : "The command failed in the previous chat.", !ok);
      return ok;
    }
    if(ok && result.kind==="start_local_check")return checkCurrentProject(result.data.kind);
    if(ok && result.kind==="run_checks" && result.data?.id){
      const id=result.data.id;
      if(!state.runs.some(r=>r.id===id)) await refreshMessages();
      if(!current()||!state.runs.some(r=>r.id===id&&r.threadId===threadId)){
        toast("Refresh this chat to see its checks.",true);return false;
      }
      openRunChecks(id);return true;
    }
    if(ok && result.kind==="goal_ready"){
      const g=result.data;
      const ready=()=>current() && destination()===before && state.view==="chat" && !state.chips.length &&
        !state.busy && activeThread()?.status!=="running" && g.gear===state.gear && g.model===state.model &&
        g.shield===state.shield && ta.value.trim()===input && !!g.goalId && !!g.objective;
      if(!ready()){toast("Check the chat, model and permissions before starting this goal.",true);return false;}
      const fleet=state.gear==="VectoHive";
      if(g.hours || g.checks?.length){
        const scope=fleet?tr("Workers use separate copies. The lead can correct the combined copy within approved paths."):
          tr("The model plans, edits, tests and reviews the result until the checks pass or it needs your help.");
        const details=[activeProject()?.name,t?.title,worktree,g.model,g.shield].join(" · ")+"\n\n"+g.objective+"\n\n"+
          scope+"\n\n"+tr("Allow repeated checks only in a trusted project. They run project code and may change files. Model usage counts against your plan.")+"\n"+g.checks.join("\n");
        if(!await confirmBox(!g.hours?tr("Work until the checks pass?"):tr("Work for up to {hours} hours?").replace("{hours}",String(g.hours)),details,fleet?"Review team":"Start goal"))return false;
        if(!ready()){toast("The goal or its destination changed. Review it again.",true);return false;}
      }
      if(fleet)return previewFleet(g.objective,false,undefined,{id:g.goalId,hours:g.hours});
      return sendChat(g.objective,{route:displayedDraft,chips:[]},undefined,input,g.goalId);
    }
    if(ok && modeAction && args){
      if(ta.value.trim()!==input || state.chips.length || destination()!==before || state.view!=="chat"){
        if(threadId)await refreshThread(threadId);
        toast("The mode was selected. Check the draft before sending.",true);return false;
      }
      await handleUiAction(result.uiAction,result.data);
      if(!current())return false;
      if(command==="/fleet")return previewFleet(args);
      return sendChat(args,{route:displayedDraft,chips:[]},undefined,input);
    }
    if (ok && result.kind === "plugin_draft") {
      return insertPluginDraft(result.data?.draft, input);
    }
    if (ok && result.kind === "shell_confirmation_required") {
      if (shellConfirmed || !await confirmBox("Run this shell command?", message, "Run command") || !current()) return false;
      return runInput(input, true);
    }
    if (ok && t) state.lastPrompt[t.id] = Date.now();
    const action = result?.uiAction;
    const switching = action?.type === "select_thread";
    if (t && message && !switching) {
      state.notes = [...state.notes, {
        id: "cmd-" + Date.now(), threadId: t.id, role: "system", kind: input.startsWith("!") ? "shell" : "chat",
        content: ok ? message : "Command failed\n" + message, createdAt: new Date().toISOString(), meta: { command: input.startsWith("!") ? "!" : name },
      }];
      emit("thread");
    }
    if (!ok) {
      if (message.length > 140 && !t) openCommandResult(name, message);
      else toast(message || "The command did not complete. Check the connection and try again.", true);
      return false;
    }
    if (switching || action?.type === "open_thread_picker") {
      await loadThreads();
      if (!current()) return true;
    }
    if (result.kind === "review_requested" || result.kind === "review_pending") {
      await loadWork();
      if (!current()) return true;
    }
    if (command === "/voice" && !endingCall) await afterVoiceCommand(args, result.data);
    if (!current()) return true;
    if (result.kind === "autocompact_updated") void loadSettings();
    if (result.kind === "quota_report" && result.data?.plans) { state.quota = result.data; emit("quota"); }
    if (result.data?.draft && ta && (!ta.value.trim() || ta.value.trim() === input)) setDraft(result.data.draft);
    if (result.kind === "rewind_confirmation_required" && result.data?.confirmCommand) {
      if (!await confirmBox("Restore this checkpoint?", message, "Restore files") || !current()) return false;
      return runInput(result.data.confirmCommand);
    }
    await handleUiAction(action, result.data);
    if (!current()) return true;
    if (message && (!t || action?.type === "open_view")) {
      if (message.length > 140 || result.kind === "init_draft") openCommandResult(name, message);
      else toast(message);
    }
    if (threadId && !switching && action?.type !== "open_thread_picker") await refreshThread(threadId);
    if (current()) emit("composer", "context", "work");
    return true;
  } catch (e) {
    if (e instanceof ApiError && e.status === 0) {
      if (current() && localFallback(command, args)) return true;
      toast(endingCall ? "Local audio stopped. Reconnect to check the Live Voice session." : "Disconnected. Check the command result before trying again.", true);
    } else toast((e as Error).message, true);
    return false;
  }
}

// Apply the server's normalized action once. Never reinterpret a successful command
// from its spelling or issue a second change to the chat or its defaults.
export async function handleUiAction(a: any, data?: any): Promise<void> {
  if (!a) return;
  if (a.type === "select_thread" || a.type === "open_thread_picker") {
    if (!inProject(a.projectId)) throw new Error("Reopen the project to find this conversation.");
    const candidates = state.threads.filter((t) => !t.archived && inProject(t.projectId));
    if (a.type === "select_thread") {
      const target = candidates.find((t) => t.id === a.threadId);
      if (!target || (data?.worktree && target.worktree !== data.worktree)) {
        throw new Error("Could not confirm the saved conversation. Refresh the chat list before trying again.");
      }
      await openThread(target.id);
      if (state.threadId === target.id) focusPrompt();
    } else {
      const ids = new Set(data?.threads?.map((item: { id: string }) => item.id));
      openPalette(candidates.filter((t) => ids.has(t.id)));
    }
    return;
  }
  if (a.type === "set_gear" && validGear(a.gear)) {
    state.gear = a.gear;
    if (a.gear === "VectoFlow" && a.requirePlanApproval && state.shield !== "Plan") modeOptions().hold = true;
  }
  else if (a.type === "set_shield" && SHIELD_ORDER.includes(a.shieldMode)) state.shield = a.shieldMode;
  else if (a.type === "set_effort" && EFFORTS.includes(a.effort)) state.effort = a.effort;
  else if (a.type === "set_model" && a.model) state.model = a.model;
  if ((a.type === "open_tab" || a.type === "set_gear") && a.tab) {
    if (data?.triageItem?.id) openWorkItem(data.triageItem.id);
    else showPanel(a.tab.toLowerCase());
    if (state.rpTab === "browser" && a.address) {
      const field = document.getElementById("brw-url") as HTMLInputElement | null;
      if (field) { field.value = a.address; field.focus(); field.dispatchEvent(new Event("input", { bubbles: true })); }
    }
  } else if (a.type === "open_view" && a.view) {
    state.view = a.view;
    if (a.view === "extensions" && a.section) state.extTab = a.section;
    if (a.view === "settings" && a.section) state.settingsSection = a.section;
    emit("outputs-exit-big", "nav");
    if (a.view === "schedules") openScheduleSection(a.section, data);
  } else if (a.type === "open_shortcuts") openShortcuts();
  else if (a.type === "open_model_picker") {
    state.view = "chat";
    emit("outputs-exit-big", "nav");
    closeMenus();
    document.getElementById("model-btn")?.click();
  }
  persist();
  emit("composer");
}

function canon(name: string): string {
  const raw = name.toLowerCase();
  const item = state.commands.find((c) => c.name === raw) ?? state.commands.find((c) => c.aliases.includes(raw));
  return item?.name ?? raw;
}

function localFallback(command: string, args: string): boolean {
  if (args) return false;
  if (command === "?") { openShortcuts(); return true; }
  if (command === "/settings" || command === "/hooks" || command === "/voice") {
    const section = command === "/settings" ? "general" : command.slice(1);
    void handleUiAction({ type: "open_view", view: "settings", section });
    toast("Disconnected. Settings may be out of date.", true);
    return true;
  }
  return false;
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
      (m.querySelector<HTMLButtonElement>("button.cur") ?? m.querySelector("button"))?.focus();
    }
  };
  document.addEventListener("click", (e) => { if (!(e.target as HTMLElement).closest(".pf-menu-host")) closeMenus(); if (!(e.target as HTMLElement).closest("#composer")) closeSuggest(); });
  document.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || document.querySelector(".overlay-bg, dialog[open]")) return;
    const menu = el.querySelector<HTMLElement>(".menu.pop-up.open");
    if (e.key === "Escape" && (menu || menuKind)) {
      closeMenus(); closeSuggest(); e.preventDefault();
    } else if (menu && menu.contains(e.target as Node)) {
      const items = Array.from(menu.querySelectorAll("button:not(:disabled)")) as HTMLButtonElement[];
      const i = items.findIndex((item) => item === document.activeElement);
      const next = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: items.length - 1 }[e.key];
      if (next !== undefined && items.length) { e.preventDefault(); items[(next + items.length) % items.length].focus(); }
      if (e.key === "Tab") closeMenus();
    }
  });
  acts["working-modes"] = () => { closeMenus(); closeSuggest(); showWorkingModes(); };
  acts["pick-shield"] = async (b) => {
    closeMenus();
    const shieldMode = b.dataset.id as Shield;
    if (shieldMode === state.shield) return;
    const before = draftRoute();
    if (shieldMode === "Full Auto" && !await confirmBox("Enable Full Auto?", "This chat can run tools and make changes without asking first.", "Enable Full Auto")) return;
    if (before === draftRoute()) await updateTarget({ shieldMode });
  };
  acts["pick-model"] = (b) => { state.model = b.dataset.id!; const t = activeThread(); if (t) void patchThread(t.id, { model: state.model }); emit("composer"); closeMenus(); };
  acts["pick-custom-model"] = async () => {
    closeMenus();
    const chosen = await askText("Custom model name", "Enter a model name (for example: opus, agy:gemini-4-neon-high, or codex:gpt-6.2-sol)", { okLabel: "Use model" });
    if (!chosen || !chosen.trim()) return;
    state.model = chosen.trim();
    const t = activeThread();
    if (t) void patchThread(t.id, { model: state.model });
    emit("composer");
  };
  acts["pick-effort"] = (b) => { state.effort = b.dataset.id!; persist(); const t = activeThread(); if (t) void patchThread(t.id, { effort: state.effort }); emit("composer"); };
  acts["pick-project"] = (b) => { closeMenus(); void selectProject(b.dataset.id || null); };
  acts["pick-worktree"] = async (b) => {
    const nextWt = b.dataset.name!;
    closeMenus();
    if (nextWt !== state.worktree && state.worktrees.some((w) => w.name === nextWt)) await updateTarget({ worktree: nextWt });
  };
  acts["new-worktree"] = createWorktree;
  acts["rm-chip"] = (b) => { state.chips.splice(Number(b.dataset.i), 1); renderComposer(); };
  acts["pick-command"] = (b) => { const c = state.commands.find((x) => x.name === b.dataset.command); if (c) pickCommand(c); };
  acts["pick-mention"] = (b) => pickMention(Number(b.dataset.i));
  acts["import-files"]=(_b,e)=>{
    e.stopPropagation();closeMenus();
    const epoch=draftEpoch;
    chooseAttachments(()=>epoch===draftEpoch && displayedDraft===draftRoute());
  };
  acts["attach-files"] = async (_b, ev) => {
    ev.stopPropagation();
    closeMenus();
    const startedIn = draftEpoch;
    const paths = await pickFiles();
    if (draftEpoch === startedIn) attachFilePaths(paths);
  };
  acts["ins"] = (b, ev) => { ev.stopPropagation(); closeMenus(); ta.value = (ta.value ? ta.value + " " : "") + b.dataset.ch!; autosize(); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); updateMenus(); };
  acts["send"] = () => void submit();
  acts["dictate"] = () => {
    closeMenus();
    stopReading();
    const startedIn = draftEpoch;
    const startsDraft = !ta.value.trim();
    toggleMic(document.getElementById("dictate-btn") || document.getElementById("mic-btn")!, ta, text => {
      if (startsDraft && text.trim() === ta.value.trim()) markDictatedDraft(text);
    }, () => draftEpoch === startedIn);
  };
  acts["open-context"] = () => showPanel("context");
}






