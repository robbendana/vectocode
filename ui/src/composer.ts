import "./composer-revamp.css";
import { esc, icon, $, fuzzy } from "./dom";
import { contextPopoverHtml, renderContextButton, setContextPopoverOpen } from "./chat-context";
import { state, on, activeThread, activeProject, selectedWorktree, missingWorktree, isThreadRunning } from "./state";
import { tryGet } from "./api";
import { acts } from "./actions";
import { loadWorktrees, selectProject } from "./data";
import type { Gear, Shield } from "./types";
import { confirmBox } from "./overlays";
import { showPanel } from "./panels";
import { dictationNotice, toggleMic } from "./mic";
import { checkDictatedDraft, markDictatedDraft, stopReading } from "./duet";
import { renderDraftBar } from "./review";
import { effectiveByKey } from "./settings-store";
import { expandStatusLine } from "./settings-view";
import { modeFor, MODES } from "./modes";
import { getLang, translated as tr } from "./i18n";
import { bindModelPickerHost, executorModelInfo, focusModelMenuOnOpen, handleModelMenuCompactChange, handleModelMenuKeydown, initModelPickerActions, onModelMenuClosed, renderModelButton, resetModelPickerOnOpen, syncTabScrollFades, updateModelMenu, wireModelPickerEvents } from "./composer/model-picker";
import { bindAttachmentHost, clearStartedGoal, draftRoute, getDraftEpoch, initAttachmentActions, initDraftReload, insertPluginDraft, recoverDrafts, renderAttachmentSection, restoreDraft, wireAttachDropAndPaste } from "./composer/attachments";
import { getRunSendMode, initSteerQueueActions, renderSteerBanner } from "./composer/steer-queue";
import { bindSlashHost, closeSuggest, getMenuKind, initSlashCommandActions, onComposerKey, updateSuggestMenus } from "./composer/slash-commands";
import { bindSubmitHost, clearFleetInterview, createWorktree, ensureTaskThread, handleUiAction, initSubmitActions, runInput, sendReply, submit, updateTarget, type ReplyTarget } from "./composer/submit";

export { recoverDrafts, clearStartedGoal, insertPluginDraft };
export { createWorktree, ensureTaskThread, submit, sendReply, runInput, handleUiAction, type ReplyTarget };

type ModeOption<T> = { id: T; label: string; glyph: string; d: string; note?: string };

const SHIELDS: ModeOption<Shield>[] = [
  { id: "Guarded", label: "Careful", glyph: "lock", d: "Ask before edits and commands." },
  { id: "Balanced", label: "Balanced", glyph: "shield", note: "Recommended", d: "Allow edits. Ask before risky or external steps." },
  { id: "Full Auto", label: "Full Auto", glyph: "automatic", note: "YOLO", d: "Run tools and make changes without asking." },
  { id: "Plan", label: "Plan only", glyph: "plan", d: "Inspect files and draft a plan without edits." },
];
export const SHIELD_ORDER = SHIELDS.map((s) => s.id);

interface SshHost {
  alias: string;
  hostName: string | null;
  user: string | null;
  port: number | null;
}

let el: HTMLElement;
let ta: HTMLTextAreaElement;

const isKeyboardActivation = (ev?: Event) => !(ev instanceof MouseEvent) || ev.detail === 0;

function pulseControl(node: HTMLElement | null, cls = "vc-pop-pulse"): void {
  if (!node) return;
  node.classList.remove(cls);
  void node.offsetWidth;
  node.classList.add(cls);
  window.setTimeout(() => node.classList.remove(cls), 230);
}

function renderModeMenu(kind: "shield", choices: ModeOption<string>[], selected: string): void {
  const menu = $(`#menu-${kind}`, el)!;
  const trigger = $(`#${kind}-btn`, el)!;
  // Background refreshes must not replace a focused option.
  if (menu.dataset.current === selected) return;
  const prev = menu.dataset.current;
  const current = choices.find((c) => c.id === selected);
  const title = "Safety Shield";
  menu.dataset.current = selected;
  trigger.dataset[kind] = selected;
  trigger.setAttribute("aria-controls", menu.id);
  trigger.setAttribute("aria-describedby", `${kind}-label`);
  trigger.innerHTML = `${icon(current?.glyph ?? "shield", 16, "mode-icon")}<span id="${kind}-label">${esc(current?.label ?? selected)}</span> ${icon("chev", 11, "car")}`;
  if (prev && prev !== selected) pulseControl(trigger, "vc-pop-pulse");
  menu.setAttribute("aria-label", title);
  menu.innerHTML = `<div class="mode-title" aria-hidden="true">${title}</div>` + choices.map((c) => {
    const active = c.id === selected;
    const attrs = `class="mi ${active ? "cur" : ""}" role="menuitemradio" aria-checked="${active}" data-id="${esc(c.id)}"`;
    const row = `${icon(c.glyph, 18, "mode-icon")}<span class="mode-copy">
      <span class="nm">${esc(c.label)}${c.note ? `<small>${esc(c.note)}</small>` : ""}</span>
      <span class="ds">${esc(c.d)}</span></span>${active ? icon("check", 16, "mode-check") : ""}`;
    return `<button type="button" data-act="pick-shield" ${attrs}>${row}</button>`;
  }).join("");
}

function normalizeDisplayGear(gear: Gear): "Quick" | "VectoHive" {
  return gear === "VectoHive" ? "VectoHive" : "Quick";
}

function renderGearMenu(): void {
  const menu = $("#menu-gear", el);
  const trigger = $("#gear-btn", el);
  if (!menu || !trigger) return;
  const displayGear = normalizeDisplayGear(state.gear);
  const visibleModes = MODES.filter((m) => m.id === "Quick" || m.id === "VectoHive");
  const active = modeFor(displayGear) ?? visibleModes.find((m) => m.id === displayGear) ?? visibleModes[0];
  const selectedId = active?.id ?? displayGear;
  const prev = menu.dataset.current;
  trigger.dataset.gear = displayGear;
  trigger.title = tr("Choose working mode") + " · " + (active?.label ?? "VectoSpark");
  trigger.innerHTML = `${icon(active?.glyph ?? "quick", 16, "mode-icon")}<span id="gear-label">${esc(active?.label ?? "VectoSpark")}</span> ${icon("chev", 11, "car")}`;
  if (prev === selectedId) return;
  menu.dataset.current = selectedId;
  if (prev && prev !== selectedId) {
    pulseControl(trigger, "vc-mode-pop");
    if (selectedId === "VectoHive" && state.view === "chat") queueMicrotask(() => focusPrompt());
  }
  menu.innerHTML = `<div class="mode-title" aria-hidden="true">Working mode</div>` + visibleModes.map((m) => {
    const isCur = m.id === selectedId;
    return `<button type="button" data-act="pick-gear" data-id="${esc(m.id)}" class="mi ${isCur ? "cur" : ""}" role="menuitemradio" aria-checked="${isCur}">
      ${icon(m.glyph, 18, "mode-icon")}<span class="mode-copy">
      <span class="nm">${esc(m.label)}<small translate="no">${esc(m.alias)}</small></span>
      <span class="ds">${esc(tr(m.description))}</span></span>${isCur ? icon("check", 16, "mode-check") : ""}</button>`;
  }).join("");
}

export function composerEl(): HTMLElement { return el; }
export function setDraft(v: string): void { ta.value = v; autosize(); updateMenus(); }
export function focusPrompt(): void { ta?.focus(); }
export function closeComposerMenus(): void { if (el) closeMenus(); }

function autosize(): void {
  ta.style.height = "auto";
  ta.style.height = Math.min(ta.scrollHeight, 220) + "px";
}

let lastProjListHtml = "";
let lastWtMenuHtml = "";
let lastEnvMenuHtml = "";
let projectSearchQuery = "";
let sshHosts: SshHost[] = [];
let sshHostsLoaded = false;

async function refreshSshHosts(): Promise<void> {
  const res = await tryGet<{ hosts?: SshHost[] }>("/api/ssh/hosts", { hosts: [] });
  sshHosts = Array.isArray(res?.hosts) ? res.hosts : [];
  sshHostsLoaded = true;
  renderEnvMenu();
}

function renderEnvMenu(): void {
  const menu = $("#menu-env", el);
  if (!menu) return;
  const hostRows = sshHosts.slice(0, 6).map((h) => {
    const target = [h.user ? `${h.user}@${h.hostName || h.alias}` : (h.hostName || ""), h.port ? `:${h.port}` : ""].join("");
    return `<button type="button" class="mi" data-act="open-ssh-host" data-host="${esc(h.alias)}">
      ${icon("term", 14)}
      <span class="vc-mi-stack"><span class="nm">${esc(h.alias)}</span>${target ? `<span class="vc-mi-sub vc-mono">${esc(target)}</span>` : ""}</span>
      ${icon("chevr", 13, "vc-mi-chev")}
    </button>`;
  }).join("");
  const html = `<div class="vc-menu-title" aria-hidden="true">Environment</div>
    <button type="button" class="mi cur" data-act="pick-env" data-id="local" role="menuitemradio" aria-checked="true">
      ${icon("monitor", 15)}
      <span class="vc-mi-stack"><span class="nm">This Computer</span><span class="vc-mi-sub">Local workspace</span></span>
      ${icon("check", 14, "vc-mi-check")}
    </button>
    <hr class="vc-menu-sep">
    ${hostRows ? `<div class="mh">Saved SSH hosts</div>${hostRows}` : ""}
    <button type="button" class="mi vc-menu-action" data-act="open-ssh-host">
      ${icon("globe", 15)}
      <span class="nm">SSH Host</span>
      ${icon("chevr", 13, "vc-mi-chev")}
    </button>`;
  if (html !== lastEnvMenuHtml) {
    lastEnvMenuHtml = html;
    menu.innerHTML = html;
    if (menu.classList.contains("open")) positionPopover(menu);
  }
}

function projectListHtml(query: string): string {
  const qv = query.trim();
  const activeProjects = state.projects.filter((p) => !p.archived);
  const filtered = qv
    ? activeProjects
        .map((p) => ({ p, s: Math.max(fuzzy(qv, p.name), fuzzy(qv, p.path ?? "") * 0.6) }))
        .filter((x) => x.s >= 0)
        .sort((a, b) => b.s - a.s)
        .map((x) => x.p)
    : activeProjects;
  const noProjRow = !qv || fuzzy(qv, "No Project general chat") >= 0
    ? `<button type="button" class="mi ${state.projectId === null ? "cur" : ""}" data-act="pick-project" data-id="">
        ${icon("compose", 14)}
        <span class="nm">No Project</span>
        ${state.projectId === null ? icon("check", 14, "vc-mi-check") : ""}
      </button>`
    : "";
  const projRows = filtered.map((p) => {
    const isCur = p.id === state.projectId;
    return `<button type="button" class="mi ${isCur ? "cur" : ""}" data-act="pick-project" data-id="${esc(p.id)}" title="${esc(p.path || p.name)}">
      ${icon("folder", 14)}
      <span class="nm">${esc(p.name)}</span>
      ${isCur ? icon("check", 14, "vc-mi-check") : ""}
    </button>`;
  }).join("");
  const sep = noProjRow && projRows ? `<hr class="vc-menu-sep">` : "";
  return (noProjRow + sep + projRows) || `<div class="empty">No matching projects.</div>`;
}

function renderProjectMenu(): void {
  const menu = $("#menu-project", el);
  if (!menu) return;
  if (!menu.querySelector("#project-search")) {
    menu.innerHTML = `<div class="vc-menu-search">${icon("search", 14)}<input type="search" id="project-search" placeholder="Search projects…" aria-label="Search projects" autocomplete="off"></div>
      <div class="vc-menu-scroll" id="project-list"></div>
      <div class="vc-menu-foot"><button type="button" class="mi vc-menu-action" data-act="add-project">${icon("plus", 14)}<span class="nm">New Project…</span></button></div>`;
    const input = $<HTMLInputElement>("#project-search", menu)!;
    input.addEventListener("input", () => {
      projectSearchQuery = input.value;
      const list = $("#project-list", menu);
      if (list) {
        const html = projectListHtml(projectSearchQuery);
        lastProjListHtml = html;
        list.innerHTML = html;
      }
    });
    input.addEventListener("keydown", (e) => {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        menu.querySelector<HTMLButtonElement>("#project-list button, .vc-menu-foot button")?.focus();
      } else if (e.key === "Enter") {
        const first = menu.querySelector<HTMLButtonElement>("#project-list button");
        if (first) { e.preventDefault(); first.click(); }
      }
    });
  }
  const listHtml = projectListHtml(projectSearchQuery);
  if (listHtml !== lastProjListHtml) {
    lastProjListHtml = listHtml;
    const list = $("#project-list", menu);
    if (list) list.innerHTML = listHtml;
  }
}

function renderContextPopover(): void {
  const menu = $("#menu-context", el);
  if (!menu || !menu.classList.contains("open")) return;
  const openSummaries = new Set(
    Array.from(menu.querySelectorAll<HTMLDetailsElement>("details.vc-ctx-detail[open]"))
      .map((d) => d.querySelector(".vc-ctx-row-l span")?.textContent ?? "")
  );
  const scroll = menu.querySelector<HTMLElement>(".vc-ctx-body")?.scrollTop ?? 0;
  const activeAct = document.activeElement instanceof HTMLElement && menu.contains(document.activeElement)
    ? document.activeElement.dataset.act : undefined;
  menu.innerHTML = contextPopoverHtml();
  if (openSummaries.size) {
    menu.querySelectorAll<HTMLDetailsElement>("details.vc-ctx-detail").forEach((d) => {
      const name = d.querySelector(".vc-ctx-row-l span")?.textContent ?? "";
      if (openSummaries.has(name)) d.open = true;
    });
  }
  const body = menu.querySelector<HTMLElement>(".vc-ctx-body");
  if (body) body.scrollTop = scroll;
  if (activeAct) menu.querySelector<HTMLElement>(`[data-act="${CSS.escape(activeAct)}"]`)?.focus({ preventScroll: true });
  positionPopover(menu);
}

const POP_TOP_MARGIN = 58;
const POP_BOTTOM_MARGIN = 12;
const POP_SIDE_MARGIN = 10;
const POP_GAP = 8;

function positionPopover(menu: HTMLElement, trigger?: HTMLElement | null): void {
  const anchor = trigger ?? (menu.previousElementSibling as HTMLElement | null);
  if (!anchor || !menu.classList.contains("open")) return;
  const rect = anchor.getBoundingClientRect();
  if (!rect.width && !rect.height) return;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  menu.style.maxWidth = `${Math.max(220, vw - POP_SIDE_MARGIN * 2)}px`;
  menu.style.maxHeight = "";
  const maxCap = menu.id === "menu-model" ? (executorModelInfo() ? 576 : 532) : 460;
  const naturalH = Math.min(Math.max(menu.scrollHeight || 0, menu.offsetHeight || 0, 220), maxCap);
  const isTallPop = menu.id === "menu-model" || menu.id === "menu-context" || menu.id === "menu-project";
  const topMargin = menu.id === "menu-model" ? (vh <= 760 ? 16 : 36) : POP_TOP_MARGIN;
  const spaceAbove = Math.max(0, rect.top - topMargin - POP_GAP);
  const spaceBelow = Math.max(0, vh - rect.bottom - POP_BOTTOM_MARGIN - POP_GAP);
  const floatViewport = isTallPop && spaceAbove < 320 && spaceBelow < 320;
  let appliedMaxH: number;
  if (floatViewport) {
    appliedMaxH = Math.max(220, Math.min(maxCap, Math.floor(vh - 16)));
    menu.dataset.popDir = "float";
    menu.style.top = "8px";
    menu.style.bottom = "auto";
    menu.style.maxHeight = `${appliedMaxH}px`;
  } else {
    const openDown = spaceAbove < Math.min(naturalH, 320) && spaceBelow > spaceAbove;
    menu.dataset.popDir = openDown ? "down" : "up";
    if (openDown) {
      appliedMaxH = Math.max(150, Math.min(maxCap, Math.floor(spaceBelow)));
      menu.style.top = `${Math.round(rect.bottom + POP_GAP)}px`;
      menu.style.bottom = "auto";
      menu.style.maxHeight = `${appliedMaxH}px`;
    } else {
      appliedMaxH = Math.max(150, Math.min(maxCap, Math.floor(spaceAbove)));
      menu.style.bottom = `${Math.round(vh - rect.top + POP_GAP)}px`;
      menu.style.top = "auto";
      menu.style.maxHeight = `${appliedMaxH}px`;
    }
  }
  if (menu.id === "menu-model") {
    handleModelMenuCompactChange(menu, appliedMaxH < 380 || vh < 520);
  }
  const menuW = Math.min(menu.offsetWidth || 280, Math.max(220, vw - POP_SIDE_MARGIN * 2));
  const alignRight = menu.id === "menu-shield" || menu.id === "menu-context";
  const preferredLeft = alignRight ? rect.right - menuW : rect.left;
  const left = Math.round(Math.max(POP_SIDE_MARGIN, Math.min(preferredLeft, vw - menuW - POP_SIDE_MARGIN)));
  menu.style.left = `${left}px`;
  menu.style.right = "auto";
  if (menu.id === "menu-model") syncTabScrollFades(menu);
}

function repositionOpenMenus(): void {
  if (!el) return;
  el.querySelectorAll<HTMLElement>(".menu.pop-up.open").forEach((m) => positionPopover(m));
}

function closeMenus(except = ""): void {
  el.querySelectorAll<HTMLElement>(".menu.pop-up.open").forEach((m) => {
    if (m.id !== except) {
      m.classList.remove("open");
      delete m.dataset.popDir;
      delete m.dataset.compact;
      m.style.top = "";
      m.style.bottom = "";
      m.style.left = "";
      m.style.right = "";
      m.style.maxHeight = "";
      m.style.maxWidth = "";
      if (m.id === "menu-model") onModelMenuClosed();
      if (m.id === "menu-context") setContextPopoverOpen(false);
      m.previousElementSibling?.setAttribute("aria-expanded", "false");
      if (m.contains(document.activeElement)) (m.previousElementSibling as HTMLElement | null)?.focus({ preventScroll: true });
    }
  });
}

function onInput(): void {
  checkDictatedDraft(ta.value);
  autosize();
  updateMenus();
}

function updateCommandState(): void {
  const command = ta.value.trimStart().startsWith("!");
  const blocked = command && state.chips.length > 0;
  const es = getLang() === "es";
  const label = $("#mode-pill", el)!;
  label.classList.toggle("on", command);
  const hint = blocked ? (es ? "Quita los adjuntos para ejecutar." : "Remove attachments to run.")
    : (es ? "Se ejecuta en la carpeta del proyecto." : "Runs in the project folder.");
  const note = label.querySelector("span")!;
  if (note.textContent !== hint) note.textContent = hint;
  const send = $<HTMLButtonElement>("#send-btn", el)!;
  const pending = dictationNotice(el.querySelector<HTMLElement>("#dictate-btn")!);
  const streaming = isThreadRunning();
  const sendMode = getRunSendMode();
  send.disabled = blocked || !!pending;
  send.title = pending || (blocked ? hint : command ? (es ? "Enviar comando" : "Submit command") :
    streaming ? tr(sendMode === "steer" ? "Steer now" : "Queue follow-up") :
    tr(state.gear === "VectoHive" ? "Review assignments" : "Send"));
  send.setAttribute("aria-label", send.title);
}

function updateMenus(): void {
  updateSuggestMenus();
}

export function renderComposer(): void {
  if (!el) return;
  if (state.threadId && state.gear !== "VectoHive") clearFleetInterview(state.threadId);
  restoreDraft();
  const focused = document.activeElement as HTMLElement | null;
  const focusedVisible = !!focused && (focused.tagName === "INPUT" || focused.matches(":focus-visible"));
  const menu = focused?.closest<HTMLElement>("#composer .menu.pop-up.open");
  const t = activeThread();
  const proj = activeProject();
  const wt = selectedWorktree();
  const streaming = isThreadRunning();
  const sendMode = getRunSendMode();
  ta.placeholder = streaming
    ? (sendMode === "steer" ? "Steer the model now… (Alt+Enter to queue)" : "Queue for next turn… (Alt+Enter to steer)")
    : state.gear === "VectoHive"
      ? "Describe what you want VectoFleet to build, or ask me to recommend a team…"
      : t ? `Ask anything${proj ? " about " + proj.name : ""}...` : "Ask anything, type @ to pick a file, or / for quick actions";
  if (state.draft) { ta.value = state.draft; state.draft = ""; autosize(); ta.focus(); updateMenus(); }

  const projLabel = $("#project-label", el);
  if (projLabel) projLabel.textContent = proj?.name ?? (state.projectId ? "Project unavailable" : "No Project");
  const wtLabel = $("#worktree-label", el);
  const rawWt = wt?.branch ?? state.worktree ?? "main";
  if (wtLabel) wtLabel.textContent = missingWorktree() ? `Unavailable · ${rawWt}` : rawWt;

  $("#project-btn", el)!.title = tr("Choose project folder") + " · " + (projLabel?.textContent ?? "");
  $("#worktree-btn", el)!.title = (wt?.isMain || rawWt === "main" ? "Main worktree" : "Worktree") + " · " + rawWt;
  const critical = [
    state.projectId && !proj ? tr("Project unavailable") : "",
    missingWorktree() ? `Worktree unavailable · ${rawWt}` : "",
    state.shield === "Full Auto" ? tr("Full Auto") + " · " + tr("Run tools and make changes without asking.") : "",
  ].filter(Boolean);
  $(".compact-warning", el)!.textContent = critical.join(" · ");

  renderAttachmentSection(el);
  renderEnvMenu();
  renderProjectMenu();

  const wts = state.worktrees.length ? state.worktrees : [{ id: "m", name: "main", branch: "main", isMain: true }];
  const wtMenuHtml = `<div class="vc-menu-title" aria-hidden="true">Worktree</div>` +
    wts.map((w) => {
      const isCur = w.name === state.worktree;
      const isMain = (w as any).isMain || w.name === "main";
      return `<button type="button" class="mi ${isCur ? "cur" : ""}" data-act="pick-worktree" data-name="${esc(w.name)}">
        ${icon("branch", 14)}
        <span class="nm vc-mono">${esc(w.branch || w.name)}</span>
        <span class="ds">${isMain ? "Main" : "Worktree"}</span>
        ${isCur ? icon("check", 14, "vc-mi-check") : ""}
      </button>`;
    }).join("") +
    `<hr class="vc-menu-sep"><button type="button" class="mi vc-menu-action" data-act="new-worktree">${icon("folderPlus", 14)}<span class="nm">New worktree…</span></button>`;
  if (wtMenuHtml !== lastWtMenuHtml) {
    lastWtMenuHtml = wtMenuHtml;
    $("#menu-worktree", el)!.innerHTML = wtMenuHtml;
  }

  renderGearMenu();
  renderModelButton(el);
  updateModelMenu();

  renderModeMenu("shield", SHIELDS, state.shield);
  const shield = SHIELDS.find((s) => s.id === state.shield);
  $("#shield-btn", el)!.title = [tr("Safety Shield"), tr(shield?.label ?? state.shield), tr(shield?.d ?? "")].filter(Boolean).join(" · ");

  renderContextButton($("#ctx-ring", el)!);
  renderContextPopover();
  repositionOpenMenus();
  renderSteerBanner(el, streaming);

  el.classList.toggle("is-streaming", streaming);
  $(".composer-box", el)?.classList.toggle("is-streaming", streaming);
  el.dataset.gear = normalizeDisplayGear(state.gear);
  const send = $<HTMLButtonElement>("#send-btn", el)!;
  send.classList.toggle("stop", false);
  updateCommandState();
  if (menu && focused && !focused.isConnected && focusedVisible) {
    const replacement = Array.from(menu.querySelectorAll("button")).find((b) =>
      b.dataset.act === focused.dataset.act && b.dataset.id === focused.dataset.id &&
      b.dataset.name === focused.dataset.name && b.dataset.provider === focused.dataset.provider &&
      b.dataset.family === focused.dataset.family && b.dataset.role === focused.dataset.role);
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

const sharedHost = {
  getEl: () => el ?? null,
  getTa: () => ta ?? null,
  autosize,
  setDraft,
  focusPrompt,
  updateMenus,
  updateCommandState,
  renderComposer,
  closeMenus,
  closeSuggest,
};
bindModelPickerHost({ getEl: sharedHost.getEl, positionPopover, closeMenus, pulseControl, isKeyboardActivation });
bindAttachmentHost(sharedHost);
bindSlashHost({ ...sharedHost, submit, handleUiAction, isKeyboardActivation });
bindSubmitHost({ ...sharedHost, shieldOrder: SHIELD_ORDER });

export function buildComposer(): HTMLElement {
  el = document.createElement("div");
  el.className = "composer-stack";
  el.id = "composer";
  el.innerHTML = `
    <div class="voice-dock" id="voice-dock" data-testid="voice-dock" hidden></div>
    <div class="vc-voice-plan-slot" id="vc-voice-plan-slot" data-testid="voice-plan-slot" role="region" aria-label="Voice plan" aria-live="polite"></div>
    <div class="draft-bar" id="draft-bar" role="status"></div>
    <div class="steer-banner" id="steer-banner" role="region" aria-label="Queued follow-ups"></div>
    <div class="composer-box">
      <span class="vc-stream-sheen" aria-hidden="true"></span>
      <div class="uploads"></div>
      <div class="env-tray" id="env-tray">
        <span class="pf-menu-host"><button type="button" class="env-item env-local" id="env-btn" data-act="menu" data-menu="env" aria-haspopup="menu" aria-expanded="false" aria-label="This Computer (Local)" title="Choose environment · This Computer (Local)">${icon("monitor", 13)}<span class="lbl">This Computer</span> ${icon("chev", 10, "car")}</button><div class="menu pop-up env-menu" id="menu-env" role="menu" style="bottom:30px;left:0"></div></span>
        <span class="env-sep" aria-hidden="true"></span>
        <span class="pf-menu-host"><button type="button" class="env-item" id="project-btn" data-act="menu" data-menu="project" aria-haspopup="menu" aria-expanded="false" aria-label="Choose project folder" aria-describedby="project-label">${icon("folder", 13)}<span class="ell" id="project-label" style="max-width:140px">No Project</span> ${icon("chev", 10, "car")}</button><div class="menu pop-up env-menu" id="menu-project" role="menu" style="bottom:30px;left:0"></div></span>
        <span class="pf-menu-host"><button type="button" class="env-item env-wt mono" id="worktree-btn" data-act="menu" data-menu="worktree" aria-haspopup="menu" aria-expanded="false" aria-label="Choose branch or worktree" aria-describedby="worktree-label" title="Choose main branch or worktree">${icon("branch", 13)}<span class="ell" id="worktree-label" style="max-width:140px">main</span> ${icon("chev", 10, "car")}</button><div class="menu pop-up env-menu" id="menu-worktree" role="menu" style="bottom:30px;left:0"></div></span>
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
            <span class="pf-menu-host"><button type="button" class="quiet-ctrl" data-act="menu" data-menu="attach" aria-haspopup="menu" aria-expanded="false" title="Add context or actions" aria-label="Add context or actions">${icon("plus", 14)}</button><div class="menu pop-up" id="menu-attach" role="menu" aria-label="Add Context"></div></span>
            <span class="pf-menu-host"><button type="button" class="quiet-ctrl" data-act="working-modes" id="gear-btn" aria-haspopup="menu" aria-controls="menu-gear" aria-expanded="false" aria-label="Choose working mode" aria-describedby="gear-label"></button><div class="menu pop-up" id="menu-gear" role="menu" aria-label="Working mode"></div></span>
            <span class="pf-menu-host"><button type="button" class="quiet-ctrl" data-act="menu" data-menu="model" id="model-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Choose AI model and effort" aria-describedby="selected-model"></button><div class="menu pop-up" id="menu-model" role="menu" aria-label="AI model and thinking effort"></div></span>
          </div>
          <div class="pf-right">
            <span class="pf-menu-host"><button type="button" class="quiet-ctrl" data-act="menu" data-menu="shield" id="shield-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Choose Safety Shield"></button><div class="menu pop-up" id="menu-shield" role="menu"></div></span>
            <span class="pf-menu-host pf-ctx-host"><button type="button" class="ctx-ring" id="ctx-ring" data-testid="context-indicator" data-act="open-context" aria-haspopup="dialog" aria-controls="menu-context" aria-expanded="false" aria-label="Chat memory"></button><div class="menu pop-up" id="menu-context" role="dialog" aria-label="Context window"></div></span>
            <button type="button" class="quiet-ctrl dictate-btn" id="dictate-btn" data-testid="dictate-btn" data-act="dictate" title="Dictate into message" aria-label="Dictate into message">${icon("mic", 14)}</button>
            <button type="button" class="quiet-ctrl mic-btn" id="mic-btn" data-testid="voice-mic" data-voice-live data-act="voice-toggle" title="Start voice with microphone" aria-label="Start voice with microphone">${icon("wave", 14)}</button>
            <button type="button" class="circle-send" id="send-btn" data-act="send" title="Send" aria-label="Send">${icon("up", 14)}</button>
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
  initDraftReload();
  ta.addEventListener("input", onInput);
  // Divider changes can wrap or unwrap a draft without an input event.
  let promptWidth = 0;
  new ResizeObserver(([entry]) => {
    const width = entry.contentRect.width;
    if (width && width !== promptWidth) { promptWidth = width; autosize(); }
  }).observe(ta);
  ta.addEventListener("keydown", onComposerKey);
  const box = $(".composer-box", el)!;
  wireAttachDropAndPaste(ta, box);
  const mic = el.querySelector<HTMLElement>("#dictate-btn")!;
  new MutationObserver(() => {
    const busy = mic.getAttribute("aria-busy") === "true";
    const live = mic.classList.contains("live");
    const indicator = el.querySelector("#dictation-state")!;
    if (!indicator.querySelector(".mic-strip")) indicator.textContent = busy ? tr("Transcribing…") : "";
    mic.title = tr(busy ? "Transcribing…" : live ? "Finish dictation" : "Dictate into message");
    mic.setAttribute("aria-label", mic.title);
    updateCommandState();
  }).observe(mic, { attributes: true, attributeFilter: ["aria-busy", "class", "data-mic-starting"] });
  for (const t of ["composer", "thread", "projects", "threads", "settings"]) on(t, renderComposer);
  on("chat-context", () => {
    renderContextButton($("#ctx-ring", el)!);
    renderContextPopover();
  });
  on("commands", () => { if (getMenuKind() === "slash") updateMenus(); });
  wireModelPickerEvents($("#menu-model", el)!);
  renderComposer();
  renderDraftBar();
  return el;
}

export function initComposer(): void {
  const openPopMenu = (btn: HTMLElement, id: string, ev?: Event) => {
    const m = document.getElementById(id);
    if (!m) return;
    const isOpen = m.classList.contains("open");
    closeMenus();
    closeSuggest();
    if (!isOpen) {
      const viaKeyboard = isKeyboardActivation(ev);
      if (id === "menu-worktree" && state.projectId) void loadWorktrees();
      if (id === "menu-env") { if (!sshHostsLoaded) renderEnvMenu(); void refreshSshHosts(); }
      if (id === "menu-project") {
        projectSearchQuery = "";
        const search = $<HTMLInputElement>("#project-search", m);
        if (search) search.value = "";
        lastProjListHtml = "";
        renderProjectMenu();
      }
      if (id === "menu-model") {
        resetModelPickerOnOpen();
      }
      if (id === "menu-context") {
        m.classList.add("open");
        btn.setAttribute("aria-expanded", "true");
        setContextPopoverOpen(true);
        renderContextPopover();
        positionPopover(m, btn);
        if (viaKeyboard) m.querySelector<HTMLElement>("button:not(:disabled), summary")?.focus({ preventScroll: true });
        return;
      }
      m.classList.add("open");
      btn.setAttribute("aria-expanded", "true");
      positionPopover(m, btn);
      if (id === "menu-project") {
        $<HTMLInputElement>("#project-search", m)?.focus({ preventScroll: true });
      } else if (id === "menu-model") {
        focusModelMenuOnOpen(m, viaKeyboard);
      } else if (viaKeyboard) {
        (m.querySelector<HTMLButtonElement>("button.cur:not(:disabled)") ?? m.querySelector<HTMLButtonElement>("button:not(:disabled)"))?.focus({ preventScroll: true });
      }
    }
  };
  window.addEventListener("resize", repositionOpenMenus);
  document.addEventListener("scroll", (e) => {
    const target = e.target as Node | null;
    if (target instanceof HTMLElement && target.classList.contains("vc-model-tabs")) {
      syncTabScrollFades(target.closest("#menu-model"));
      return;
    }
    if (target instanceof HTMLElement && target.closest("#composer .menu.pop-up.open")) return;
    repositionOpenMenus();
  }, true);
  acts["menu"] = async (btn, ev) => {
    ev.stopPropagation();
    openPopMenu(btn, "menu-" + btn.dataset.menu, ev);
  };
  document.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest('[data-act="fleet-preview"]')) clearFleetInterview();
    if (t.closest('#menu-gear [data-act="pick-gear"][data-id="VectoHive"]')) queueMicrotask(() => focusPrompt());
    if (!t.closest(".pf-menu-host") || t.closest('[data-act="add-project"], [data-act="open-ssh-host"], [data-act="open-set-sec"]')) closeMenus();
    if (!t.closest("#composer")) closeSuggest();
  });
  document.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || document.querySelector(".overlay-bg, dialog[open]")) return;
    const menu = el.querySelector<HTMLElement>(".menu.pop-up.open");
    if (e.key === "Escape" && (menu || getMenuKind())) {
      closeMenus(); closeSuggest(); e.preventDefault();
    } else if (menu && menu.contains(e.target as Node)) {
      const targetId = (e.target as HTMLElement).id;
      if (targetId === "project-search" || targetId === "vc-model-search") return;
      if (menu.id === "menu-model" && handleModelMenuKeydown(menu, e)) return;
      const items = Array.from(
        menu.querySelectorAll(menu.id === "menu-model" ? "button:not(:disabled):not(.vc-pin-btn):not(.vc-search-clear)" : "button:not(:disabled)")
      ) as HTMLButtonElement[];
      const i = items.findIndex((item) => item === document.activeElement);
      const next = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: items.length - 1 }[e.key];
      if (next !== undefined && items.length) {
        if (menu.id === "menu-project" && e.key === "ArrowUp" && i === 0) {
          e.preventDefault();
          $<HTMLInputElement>("#project-search", menu)?.focus();
          return;
        }
        e.preventDefault();
        items[(next + items.length) % items.length].focus();
      }
      if (e.key === "Tab" && !["menu-project", "menu-model", "menu-context"].includes(menu.id)) closeMenus();
    }
  });
  acts["working-modes"] = (btn, ev) => {
    ev?.stopPropagation();
    const trigger = btn?.id === "gear-btn" ? btn : $("#gear-btn", el);
    if (trigger) openPopMenu(trigger, "menu-gear", ev);
  };
  acts["pick-env"] = () => { closeMenus(); };
  acts["pick-shield"] = async (b) => {
    closeMenus();
    const shieldMode = b.dataset.id as Shield;
    if (shieldMode === state.shield) return;
    const before = draftRoute();
    if (shieldMode === "Full Auto" && !await confirmBox("Enable Full Auto?", "This chat can run tools and make changes without asking first.", "Enable Full Auto")) return;
    if (before === draftRoute()) await updateTarget({ shieldMode });
  };
  acts["pick-project"] = (b) => { closeMenus(); void selectProject(b.dataset.id || null); };
  acts["pick-worktree"] = async (b) => {
    const nextWt = b.dataset.name!;
    closeMenus();
    if (nextWt !== state.worktree && state.worktrees.some((w) => w.name === nextWt)) await updateTarget({ worktree: nextWt });
  };
  acts["dictate"] = () => {
    closeMenus();
    stopReading();
    const startedIn = getDraftEpoch();
    const startsDraft = !ta.value.trim();
    toggleMic(document.getElementById("dictate-btn") || document.getElementById("mic-btn")!, ta, (text) => {
      if (startsDraft && text.trim() === ta.value.trim()) markDictatedDraft(text);
    }, () => getDraftEpoch() === startedIn);
  };
  acts["open-context"] = (btn, ev) => {
    ev?.stopPropagation();
    const trigger = btn?.id === "ctx-ring" ? btn : $("#ctx-ring", el);
    if (trigger) openPopMenu(trigger, "menu-context", ev);
  };
  acts["open-context-pane"] = () => {
    closeMenus();
    showPanel("context");
  };
  initModelPickerActions();
  initAttachmentActions();
  initSteerQueueActions();
  initSlashCommandActions();
  initSubmitActions();
}
