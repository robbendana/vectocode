import { esc, icon, timeAgo, lsGet, lsSet } from "./dom";
import { modeLabel } from "./modes";
import { state, emit, persist, on, activeThread, toast, type SbGroup, type SbSort } from "./state";
import type { Thread, PlanQuota } from "./types";
import { openThread, newChat, patchThread, deleteThread, selectProject, loadProjects, loadWorktrees } from "./data";
import { acts } from "./actions";
import { openAddProject, askText, confirmBox } from "./overlays";
import { githubConnected } from "./github";
import { attentionItems } from "./attention";
import { translated } from "./i18n";

const root = () => document.getElementById("sidebar")!;
let navCollapsed = lsGet<boolean>("vc.sb.navCollapsed", false);
let convsCollapsed = lsGet<boolean>("vc.sb.convsCollapsed", false);
let quotaCollapsed = lsGet<boolean>("vc.sb.quotaCollapsed", false);

function visibleThreads(): Thread[] {
  const f = state.sb.filterStatus;
  return state.threads.filter((t) => {
    if (state.sb.archivedOnly ? !t.archived : t.archived) return false;
    if (f.length && !f.includes(t.status ?? "idle")) return false;
    return true;
  });
}
function sortThreads(list: Thread[]): Thread[] {
  const s: SbSort = state.sb.sort;
  const out = [...list];
  const ts = (v?: string) => (v ? Date.parse(v) || 0 : 0);
  if (s === "Last updated") out.sort((a, b) => ts(b.updatedAt) - ts(a.updatedAt));
  else if (s === "Last prompt") out.sort((a, b) => (state.lastPrompt[b.id] ?? ts(b.updatedAt)) - (state.lastPrompt[a.id] ?? ts(a.updatedAt)));
  else out.sort((a, b) => { const ia = state.manualOrder.indexOf(a.id), ib = state.manualOrder.indexOf(b.id); return (ia < 0 ? 1e6 : ia) - (ib < 0 ? 1e6 : ib) || ts(a.createdAt) - ts(b.createdAt); });
  return out;
}
const dotFor = (t: Thread) => (t.status === "waiting" ? "amber" : t.status === "running" ? "blue" : "dim");
const baseName = (p?: string) => (p ?? "").split(/[\\/]/).filter(Boolean).pop() ?? "";

function threadRow(t: Thread, nested: boolean, pinned = false): string {
  const proj = state.projects.find((p) => p.id === t.projectId);
  const copyLabel = t.worktree && t.worktree !== "main" ? `Safe copy: ${t.worktree}` : "Main folder";
  const sub = state.sb.subtitles
    ? `<span class="proj-sub sb-sub"><span>${esc(t.worktree && t.worktree !== "main" ? "Safe copy" : "main")}</span><span>${esc(modeLabel(t.gear))}</span>${t.status === "waiting" ? '<span class="sb-needs-ok">needs OK</span>' : ""}</span>`
    : "";
  const active = t.id === state.threadId && (state.view === "chat" || state.view === "settings" || state.view === "extensions");
  const tip = `${t.title}${proj ? " · " + proj.name : ""} · ${copyLabel} · ${modeLabel(t.gear)}`;
  const inlineOk = !state.sb.subtitles && t.status === "waiting" ? '<span class="sb-needs-ok">OK</span>' : "";
  return `<div class="sb-item${nested ? " is-child" : ""}${active ? " active" : ""}" data-thread-item="${esc(t.id)}">
    <button class="${nested ? "proj-child" : "sb-row"}${state.sb.subtitles ? " has-sub" : ""}${active ? " active" : ""}" data-act="open-thread" data-id="${esc(t.id)}" title="${esc(tip)}">
      <span class="sb-row-l">${pinned ? icon("pin", 16, "sb-pin") : `<span class="dot6 ${dotFor(t)}"></span>`}<span class="proj-stack"><span class="ell">${esc(t.title)}</span>${sub}</span></span>
      <span class="sb-row-r mono">${inlineOk}${esc(timeAgo(t.updatedAt))}</span>
    </button>
    <button type="button" class="sb-more" data-act="thread-menu" data-id="${esc(t.id)}" aria-label="Chat options" title="Rename, pin, archive, or delete">${icon("more", 12)}</button>
  </div>`;
}

function group(key: string, label: string, count: number, body: string, open: boolean): string {
  const collapsed = state.sb.collapsed[key] === true || (!open && state.sb.collapsed[key] === undefined);
  return `<div class="proj-grp ${collapsed ? "collapsed" : ""}"><button class="proj-head ${collapsed ? "" : "open-proj"}" data-act="toggle-group" data-key="${esc(key)}" aria-expanded="${!collapsed}">
    <span class="proj-head-l"><svg class="proj-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 9l6 6 6-6"/></svg>${key.startsWith("p:") ? icon("folder", 16) : ""}<span class="ell">${esc(label)}</span></span><span class="sb-row-r mono">${count || ""}</span></button>
    <div class="proj-children">${body || '<div class="sb-empty">No chats here yet.</div>'}</div></div>`;
}

function isGeneralThread(t: Thread): boolean {
  const pid = (t.projectId ?? "").trim();
  if (!pid || pid === "default") return true;
  const proj = state.projects.find((p) => p.id === pid);
  if (!proj) return true;
  return !!proj.archived && !state.sb.archivedOnly;
}

function tree(threads: Thread[]): string {
  const g: SbGroup = state.sb.group;
  if (g === "None") return sortThreads(threads).map((t) => threadRow(t, false)).join("") || `<div class="sb-empty">No chats yet. Click New Chat to start.</div>`;
  const withProject = threads.filter((t) => !isGeneralThread(t));
  if (g === "Project" || g === "Repo") {
    const out: string[] = [];
    for (const p of state.projects.filter((p) => state.sb.archivedOnly || !p.archived)) {
      const items = sortThreads(withProject.filter((t) => t.projectId === p.id));
      const label = g === "Repo" ? baseName(p.path) || p.name : p.name;
      out.push(group(`p:${p.id}`, label, items.length, items.map((t) => threadRow(t, true)).join(""), true));
    }
    return out.join("") || `<div class="sb-empty">Open a project folder to start.</div>`;
  }
  const keyOf = (t: Thread) => (g === "Environment" ? (t.worktree && t.worktree !== "main" ? `Safe copy · ${t.worktree}` : "Main folder") : t.status === "waiting" ? "Needs your OK" : t.status === "running" ? "Active" : "Idle");
  const map = new Map<string, Thread[]>();
  for (const t of withProject) { const k = keyOf(t); if (!map.has(k)) map.set(k, []); map.get(k)!.push(t); }
  const order = g === "Status" ? ["Needs your OK", "Active", "Idle"] : [...map.keys()].sort();
  return order.filter((k) => map.has(k)).map((k) => group(`${g}:${k}`, k, map.get(k)!.length, sortThreads(map.get(k)!).map((t) => threadRow(t, true)).join(""), true)).join("") || `<div class="sb-empty">No chats yet.</div>`;
}

function remainingPct(p: PlanQuota | undefined, win: "week" | "5h"): number | null {
  if (!p || p.status !== "ok") return null;
  if (win === "week") {
    if (typeof p.weeklyRemainingPct === "number") return p.weeklyRemainingPct;
    if (typeof p.weeklyUsedPct === "number") return Math.max(0, 100 - p.weeklyUsedPct);
    return null;
  }
  if (typeof p.fiveHourRemainingPct === "number") return p.fiveHourRemainingPct;
  if (typeof p.fiveHourUsedPct === "number") return Math.max(0, 100 - p.fiveHourUsedPct);
  return null;
}

function fmtReset(iso?: string | null, withDay = false): string {
  if (!iso) return "";
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return "";
  return withDay
    ? dt.toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })
    : dt.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

const PLAN_EXPLAIN: Record<string, string> = {
  claude: "Anthropic Claude subscription",
  antigravity: "Google AI Ultra — Gemini models",
  antigravity_claude: "Google AI Ultra — Claude & GPT models",
  codex: "OpenAI ChatGPT subscription",
};

function quotaTip(p: PlanQuota | undefined, label: string, providerId = ""): string {
  const explain = PLAN_EXPLAIN[providerId || p?.provider || ""];
  const head = explain ? `${label} (${explain})` : label;
  if (!p) return `${head}: usage not available yet`;
  if (p.status !== "ok") return `${head}: ${p.detail || "Usage not available yet"}`;
  const wk = remainingPct(p, "week");
  const fh = remainingPct(p, "5h");
  const parts: string[] = [];
  if (wk !== null) {
    const r = fmtReset(p.weeklyResetAt, true);
    parts.push(`${Math.round(wk)}% left this week${r ? ` (resets ${r})` : ""}`);
  }
  if (fh !== null) {
    const r = fmtReset(p.fiveHourResetAt, false);
    parts.push(`${Math.round(fh)}% left in 5-hour window${r ? ` (resets ${r})` : ""}`);
  }
  if (!parts.length) parts.push(p.detail || "Usage not available yet");
  if (p.paceNote) parts.push(p.paceNote);
  else if (p.pacing && p.pacing !== "ok" && p.pacing !== "on_track") parts.push(p.pacing.replace(/_/g, " "));
  return `${head}: ${parts.join(" · ")}`;
}

function quotaRow(p: PlanQuota | undefined, label: string, win: "week" | "5h", providerId = ""): string {
  const rem = remainingPct(p, win);
  const ok = rem !== null;
  const cls = !ok ? "na" : rem <= 15 ? "hi" : rem <= 40 ? "mid" : "";
  const tip = `${translated("View inference and plan usage")} · ${quotaTip(p, label, providerId)}`;
  return `<button type="button" class="quota-row" data-act="open-set-sec" data-sec="providers" title="${esc(tip)}" aria-label="${esc(tip)}"><b>${esc(label)}</b><div class="qbar ${cls}"><i style="width:${ok ? Math.min(100, Math.max(0, rem)) : 0}%"></i></div><span class="pct">${ok ? Math.round(rem) + "%" : "–"}</span></button>`;
}

// Short desktop windows scroll the navigation together between fixed rails.
function scrollingList(): HTMLElement | null {
  const body = root().querySelector<HTMLElement>(".sb-contents");
  return body && body.clientHeight ? body : root().querySelector<HTMLElement>(".sb-scroll");
}

export function renderSidebar(): void {
  const focused = root().contains(document.activeElement) ? document.activeElement as HTMLElement : null;
  const activeId = root().querySelector<HTMLElement>(".sb-item.active")?.dataset.threadItem;
  const scroll = scrollingList()?.scrollTop ?? 0;
  const threads = visibleThreads();
  const autoPinned = (t: Thread) => (state.sb.autoPinNeedsOk && t.status === "waiting") || (state.sb.autoPinRunning && t.status === "running");
  const pinned = sortThreads(threads.filter((t) => t.pinned || autoPinned(t)));
  const convs = sortThreads(threads.filter((t) => !pinned.includes(t) && isGeneralThread(t)));
  const treeThreads = threads.filter((t) => !pinned.includes(t) && !isGeneralThread(t));
  const pl = state.quota?.plans ?? [];
  const find = (id: string) => pl.find((x) => x.provider === id);
  const paceSummary = pl.find((x) => x.paceNote)?.paceNote ?? "";
  const extOpen = state.sb.extOpen || state.view === "extensions";
  const ghOn = githubConnected();
  const attentionCount = attentionItems().length;
  const nav = (view: string, label: string, ic: string) =>
    `<button class="sb-link ${state.view === view ? "on" : ""}" data-act="nav" data-view="${view}" title="${esc(translated(label))}">${icon(ic, 14)}<span>${label}</span></button>`;
  const ext = (tab: string, label: string) =>
    `<button class="sb-link ${state.view === "extensions" && state.extTab === tab ? "on" : ""}" data-act="open-ext" data-tab="${tab}"><span>${label}</span></button>`;
  root().innerHTML = `
    <div class="sb-contents">
    <div class="sb-top">
      <button class="new-conv-btn" data-act="new-chat" aria-keyshortcuts="Control+Alt+n">${icon("compose", 18)}<span>New Chat</span><kbd>Ctrl+Alt+N</kbd></button>
      <button class="new-conv-btn" data-act="open-palette" aria-keyshortcuts="Control+k" title="Search and commands (Ctrl+K)" aria-label="Search and commands">${icon("search", 18)}<span>Search</span><kbd>Ctrl+K</kbd></button>
    </div>
    <button type="button" class="sb-attention ${attentionCount ? "has-items" : ""}" data-act="open-attention" aria-haspopup="dialog" aria-label="Needs attention, ${attentionCount} pending across all projects">${icon("inbox", 18)}<span class="sb-attention-label"><span>Needs attention</span><small>All projects</small></span>${attentionCount ? `<span class="attention-count mono">${attentionCount}</span>` : ""}</button>
    <div class="sb-scroll">
      <div>
        <div class="sb-sec"><span>Pinned</span></div>
        ${pinned.map((t) => threadRow(t, false, true)).join("") || '<div class="sb-empty">Pin a chat to keep it at the top.</div>'}
      </div>
      <div>
        <div class="sb-sec"><span>Projects${state.sb.archivedOnly ? " · archived" : ""}</span><span class="acts"><button data-act="open-sb-filter" title="Group, sort, archive, and display options" aria-label="Group, sort, and filter options" class="${state.sb.archivedOnly || state.sb.filterStatus.length ? "on" : ""}">${icon("filter", 17)}</button><button data-act="add-project" title="Open a project folder" aria-label="Add a project folder">${icon("plus", 17)}</button></span></div>
        ${state.projectList === "loading" ? '<div class="sb-empty">Loading projects...</div>' :
          state.projectList === "unavailable" || (state.projectId && !state.projects.some((p) => p.id === state.projectId)) ?
          '<button class="sb-link" data-act="retry-projects">Project unavailable · Retry</button>' : ""}
        ${state.projects.length || state.projectList === "ready" ? tree(treeThreads) : ""}
      </div>
      <div class="sb-sec-fold ${convsCollapsed ? "collapsed" : ""}">
        <div class="sb-sec"><button type="button" class="sb-fold-btn" data-act="toggle-sb-convs" aria-expanded="${!convsCollapsed}" title="${convsCollapsed ? "Show conversations" : "Collapse conversations"}">${icon("chev", 11, "sb-fold-chev")}<span>Conversations</span></button><span class="acts"><button data-act="new-chat" title="Start a new chat" aria-label="New conversation">${icon("plus", 12)}</button></span></div>
        ${convsCollapsed ? "" : (convs.map((t) => threadRow(t, false)).join("") || '<div class="sb-empty">Chats without a project appear here.</div>')}
      </div>
    </div>
    <div class="sb-nav-fold ${navCollapsed ? "collapsed" : ""}">
      <button type="button" class="sb-fold-head" data-act="toggle-sb-nav" aria-expanded="${!navCollapsed}" title="${navCollapsed ? "Show workspace tools" : "Collapse workspace tools"}">
        <span>Workspace</span>${icon("chev", 11, "sb-fold-chev")}
      </button>
      <div class="sb-nav" aria-label="Workspace views">
        <div class="sb-checks">
        <button class="sb-link ${state.view === 'review' ? "on" : ""}" data-act="project-checks" data-check="review">${icon("branch",15)}<span>Code Review</span></button>
        <button class="sb-link ${state.view === 'security' ? "on" : ""}" data-act="project-checks" data-check="security">${icon("shield",15)}<span>Security</span></button>
        </div>
        <div class="sb-utilities">
        ${nav("schedules", "Schedules", "clock")}
        <button class="sb-link ${state.view === "extensions" ? "on" : ""}" data-act="toggle-ext" title="${esc(translated("Extensions"))}" aria-expanded="${extOpen}">${icon("grid", 14)}<span>Extensions</span><span class="sub">${icon("chev", 11, "sb-ext-chev")}</span></button>
        <button class="sb-link" data-act="open-set-sec" data-sec="providers" title="${esc(translated("View inference and plan usage"))}">${icon("chart", 16)}<span>Usage</span></button>
        <button class="sb-link ${state.view === "settings" && state.settingsSection === "connectors" ? "on" : ""}" data-act="open-set-sec" data-sec="connectors" title="${esc(translated("Connectors"))}">${icon("plug", 14)}<span>Connectors</span></button>
        <button class="sb-link ${state.view === "settings" && state.settingsSection === "github" ? "on" : ""}" data-act="open-set-sec" data-sec="github" title="${ghOn ? "GitHub connected" : "Connect GitHub"}">${icon("github", 14)}<span>GitHub</span><span class="dot6 ${ghOn ? "green" : "dim"}" style="margin-left:auto" aria-hidden="true"></span></button>
        </div>
        <div class="sb-ext ${extOpen ? "open" : ""}">${ext("access", "Model access")}${ext("mcp", "Extra Tools")}${ext("plugins", "Plugins")}${ext("skills", "Playbooks")}${ext("rules", "House Rules")}</div>
      </div>
    </div>
    ${(() => {
      const win: "week" | "5h" = state.sb.quotaWindow === "5h" ? "5h" : "week";
      return `<div class="quota ${quotaCollapsed ? "collapsed" : ""}" aria-label="Plan remaining, ${win === "week" ? "weekly limit" : "5-hour window"}">
        <div class="quota-head">
          <button type="button" class="sb-fold-btn" data-act="toggle-sb-quota" aria-expanded="${!quotaCollapsed}" title="${quotaCollapsed ? "Show plan usage bars" : "Collapse plan usage bars"}">
            ${icon("chev", 11, "sb-fold-chev")}<span>${win === "week" ? "Weekly left" : "5-hour left"}</span>
          </button>
          <span class="quota-switch" role="group" aria-label="Usage window"><button type="button" class="quota-tab ${win === "week" ? "on" : ""}" data-act="quota-win" aria-pressed="${win === "week"}" data-win="week" title="Show how much of your weekly allowance is left">Week</button><button type="button" class="quota-tab ${win === "5h" ? "on" : ""}" data-act="quota-win" aria-pressed="${win === "5h"}" data-win="5h" title="Show how much of your 5-hour allowance is left">5h</button></span>
        </div>
        ${quotaRow(find("claude"), "Claude", win, "claude")}${quotaRow(find("antigravity"), "Antigravity", win, "antigravity")}${find("antigravity_claude") ? quotaRow(find("antigravity_claude"), "AGY Claude", win, "antigravity_claude") : ""}${quotaRow(find("codex"), "Codex", win, "codex")}
        ${paceSummary ? `<div class="quota-pace ell" title="${esc(paceSummary)}">${esc(paceSummary)}</div>` : ""}
      </div>`;
    })()}
    </div>
    <div class="sb-foot"><button class="set-btn ${state.view === "settings" ? "on" : ""}" data-act="nav" data-view="settings">${icon("gear", 14)}<span>Settings</span></button></div>`;
  scrollingList()?.scrollTo({ top: scroll });
  const active = root().querySelector<HTMLElement>(".sb-item.active");
  if (active && active.dataset.threadItem !== activeId) {
    const list = scrollingList()!;
    const row = active.getBoundingClientRect(), bounds = list.getBoundingClientRect();
    if (row.bottom > bounds.bottom) list.scrollTop += row.bottom - bounds.bottom + 6;
    else if (row.top < bounds.top) list.scrollTop += row.top - bounds.top - 6;
  }
  if (focused?.dataset.act) {
    const replacement = Array.from(root().querySelectorAll("button")).find((button) =>
      Object.entries(focused.dataset).every(([name, value]) => button.dataset[name] === value));
    replacement?.focus({ preventScroll: true });
  }
}

export function openSbPopover(anchor: HTMLElement): void {
  closePopover();
  const r = anchor.getBoundingClientRect();
  const s = state.sb;
  const pills = <T extends string>(arr: T[], cur: T, key: string) => `<div class="pop-pills">${arr.map((v) => `<button class="pop-chip ${v === cur ? "on" : ""}" data-act="sb-set" data-key="${key}" data-val="${esc(v)}">${esc(v)}</button>`).join("")}</div>`;
  const row = (label: string, key: string, on: boolean) => `<div class="pop-row"><span>${label}</span><button class="switch" role="switch" aria-checked="${on}" aria-label="${label}" data-act="sb-toggle" data-key="${key}"></button></div>`;
  const el = document.createElement("div");
  el.className = "pop"; el.id = "sb-pop"; el.style.left = `${window.innerWidth <= 860 ? 8 : Math.min(r.right + 6, window.innerWidth - 272)}px`; el.style.top = `${r.bottom + 6}px`; el.style.width = "256px";
  el.innerHTML = `
    <div><div class="pop-sec-t">Group by</div>${pills<SbGroup>(["Project", "Repo", "Environment", "Status", "None"], s.group, "group")}</div>
    <div><div class="pop-sec-t">Sort by</div>${pills<SbSort>(["Last updated", "Last prompt", "Manual"], s.sort, "sort")}</div>
    <div><div class="pop-sec-t">Filters</div><div class="pop-pills">${["running", "waiting", "idle"].map((v) => `<button class="pop-chip ${s.filterStatus.includes(v) ? "on" : ""}" data-act="sb-filter" data-val="${v}">${v === "waiting" ? "Needs your OK" : v === "running" ? "Active" : "Idle"}</button>`).join("")}</div></div>
    <div><div class="pop-sec-t">Display</div>${row("Archived only", "archivedOnly", s.archivedOnly)}${row("Show safe copy & mode", "subtitles", s.subtitles)}</div>
    <div><div class="pop-sec-t">Auto-pinning</div>${row("Pin chats that need your OK", "autoPinNeedsOk", s.autoPinNeedsOk)}${row("Pin chats that are running", "autoPinRunning", s.autoPinRunning)}</div>`;
  document.getElementById("pop-host")!.appendChild(el);
  el.querySelector("button")?.focus();
}
export function closePopover(): void {
  document.getElementById("sb-pop")?.remove();
  document.getElementById("thread-ctx-menu")?.remove();
}

function openThreadMenu(threadId: string, anchorX: number, anchorY: number): void {
  closePopover();
  const t = state.threads.find((x) => x.id === threadId);
  if (!t) return;
  const menu = document.createElement("div");
  menu.id = "thread-ctx-menu";
  menu.className = "pop ctx-pop";
  menu.setAttribute("role", "menu");
  const left = Math.max(8, Math.min(anchorX, window.innerWidth - 196));
  const top = Math.max(8, Math.min(anchorY, window.innerHeight - 170));
  menu.style.left = `${left}px`;
  menu.style.top = `${top}px`;
  menu.innerHTML = `
    <button type="button" class="ctx-mi" role="menuitem" data-act="ctx-rename" data-id="${esc(t.id)}">${icon("edit", 13)}<span>Rename</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="ctx-pin" data-id="${esc(t.id)}">${icon("pin", 13)}<span>${t.pinned ? "Unpin chat" : "Pin chat"}</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="ctx-archive" data-id="${esc(t.id)}">${icon("archive", 13)}<span>${t.archived ? "Restore from archive" : "Archive"}</span></button>
    <button type="button" class="ctx-mi danger" role="menuitem" data-act="ctx-delete" data-id="${esc(t.id)}">${icon("trash", 13)}<span>Delete conversation</span></button>`;
  document.getElementById("pop-host")!.appendChild(menu);
  menu.querySelector("button")?.focus();
}

function rerenderPop(): void { const b = document.querySelector<HTMLElement>('[data-act="open-sb-filter"]'); if (document.getElementById("sb-pop") && b) openSbPopover(b); }

async function togglePinThread(t: Thread): Promise<void> {
  const nextPinned = !t.pinned;
  const ok = await patchThread(t.id, { pinned: nextPinned });
  if (!ok) return;
  let needRender = false;
  if (convsCollapsed && (nextPinned || isGeneralThread(t))) {
    convsCollapsed = false;
    lsSet("vc.sb.convsCollapsed", convsCollapsed);
    needRender = true;
  }
  if (!nextPinned && !isGeneralThread(t) && t.projectId && state.sb.collapsed[`p:${t.projectId}`]) {
    state.sb.collapsed[`p:${t.projectId}`] = false;
    persist();
    needRender = true;
  }
  if (needRender) renderSidebar();
  if (nextPinned) {
    const sc = scrollingList();
    if (sc) sc.scrollTop = 0;
  }
  toast(nextPinned ? `Pinned "${t.title}".` : `Unpinned "${t.title}".`);
}

async function toggleArchiveThread(t: Thread): Promise<void> {
  const nextArchived = !t.archived;
  const ok = await patchThread(t.id, { archived: nextArchived });
  if (!ok) return;
  if (!nextArchived && isGeneralThread(t) && convsCollapsed) {
    convsCollapsed = false;
    lsSet("vc.sb.convsCollapsed", convsCollapsed);
    renderSidebar();
  }
  toast(nextArchived ? `Archived "${t.title}".` : `Restored "${t.title}" from archive.`);
}

export function initSidebar(): void {
  document.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.isComposing || document.querySelector(".overlay-bg, dialog[open], #settings-layer:not([hidden])")) return;
    if (event.ctrlKey && event.altKey && !event.shiftKey && event.key.toLowerCase() === "n" && !event.getModifierState("AltGraph")) {
      event.preventDefault();
      closePopover();
      document.body.classList.remove("m-sb", "m-rp");
      void newChat();
      return;
    }
    if (event.key !== "Escape") return;
    const pop = document.querySelector("#sb-pop, #thread-ctx-menu");
    if (!pop) return;
    const thread = pop.querySelector<HTMLElement>("[data-id]")?.dataset.id;
    const selector = thread ? `[data-act="thread-menu"][data-id="${CSS.escape(thread)}"]` : '[data-act="open-sb-filter"]';
    closePopover();
    root().querySelector<HTMLElement>(selector)?.focus();
    event.preventDefault();
  });
  for (const t of ["threads", "projects", "nav", "quota", "github"]) on(t, renderSidebar);
  acts["new-chat"] = () => { document.body.classList.remove("m-sb"); void newChat(); };
  acts["nav"] = (el) => { state.view = el.dataset.view as any; document.body.classList.remove("m-sb"); emit("nav"); };
  acts["open-set-sec"] = (el) => { state.view = "settings"; state.settingsSection = el.dataset.sec!; document.body.classList.remove("m-sb"); emit("nav"); };
  acts["quota-win"] = (el) => { state.sb.quotaWindow = el.dataset.win === "5h" ? "5h" : "week"; persist(); renderSidebar(); };
  acts["toggle-sb-nav"] = () => { navCollapsed = !navCollapsed; lsSet("vc.sb.navCollapsed", navCollapsed); renderSidebar(); };
  acts["toggle-sb-convs"] = () => { convsCollapsed = !convsCollapsed; lsSet("vc.sb.convsCollapsed", convsCollapsed); renderSidebar(); };
  acts["toggle-sb-quota"] = () => { quotaCollapsed = !quotaCollapsed; lsSet("vc.sb.quotaCollapsed", quotaCollapsed); renderSidebar(); };
  acts["toggle-ext"] = () => { state.sb.extOpen = !state.sb.extOpen; persist(); renderSidebar(); };
  acts["open-ext"] = (el) => { state.view = "extensions"; state.extTab = el.dataset.tab!; document.body.classList.remove("m-sb"); emit("nav"); };
  acts["open-thread"] = (el) => { closePopover(); document.body.classList.remove("m-sb"); void openThread(el.dataset.id!); };
  acts["thread-menu"] = (el, ev) => {
    ev.stopPropagation();
    const r = el.getBoundingClientRect();
    openThreadMenu(el.dataset.id!, r.right + 4, r.top);
  };
  acts["ctx-rename"] = async (el) => {
    const id = el.dataset.id!;
    const t = state.threads.find((x) => x.id === id);
    closePopover();
    if (!t) return;
    const n = await askText("Rename conversation", "New name", { value: t.title, okLabel: "Save" });
    if (n) await patchThread(t.id, { title: n });
  };
  acts["ctx-pin"] = (el) => {
    const id = el.dataset.id!;
    const t = state.threads.find((x) => x.id === id);
    closePopover();
    if (t) void togglePinThread(t);
  };
  acts["ctx-archive"] = (el) => {
    const id = el.dataset.id!;
    const t = state.threads.find((x) => x.id === id);
    closePopover();
    if (t) void toggleArchiveThread(t);
  };
  acts["ctx-delete"] = async (el) => {
    const id = el.dataset.id!;
    const t = state.threads.find((x) => x.id === id);
    closePopover();
    if (!t) return;
    const ok = await confirmBox("Delete conversation?", `Delete "${t.title}" permanently from this computer? Your code files stay untouched.`, "Delete");
    if (ok) await deleteThread(t.id);
  };
  root().addEventListener("contextmenu", (e) => {
    const item = (e.target as HTMLElement).closest<HTMLElement>("[data-thread-item]");
    if (!item) return;
    e.preventDefault();
    e.stopPropagation();
    openThreadMenu(item.dataset.threadItem!, (e as MouseEvent).clientX, (e as MouseEvent).clientY);
  });
  document.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    if (!target.closest("#thread-ctx-menu") && !target.closest('[data-act="thread-menu"]')) {
      document.getElementById("thread-ctx-menu")?.remove();
    }
  });
  acts["toggle-group"] = (el) => { const k = el.dataset.key!; const cur = el.parentElement!.classList.contains("collapsed"); state.sb.collapsed[k] = !cur; persist(); renderSidebar(); };
  acts["add-project"] = () => openAddProject();
  acts["retry-projects"] = async () => { await loadProjects(); await loadWorktrees(); };
  acts["open-sb-filter"] = (el) => { if (document.getElementById("sb-pop")) closePopover(); else openSbPopover(el); };
  acts["sb-set"] = (el) => { (state.sb as any)[el.dataset.key!] = el.dataset.val; persist(); renderSidebar(); rerenderPop(); };
  acts["sb-toggle"] = (el) => { const k = el.dataset.key as "archivedOnly" | "subtitles" | "autoPinNeedsOk" | "autoPinRunning"; state.sb[k] = !state.sb[k]; persist(); renderSidebar(); rerenderPop(); };
  acts["sb-filter"] = (el) => { const v = el.dataset.val!; const f = state.sb.filterStatus; state.sb.filterStatus = f.includes(v) ? f.filter((x) => x !== v) : [...f, v]; persist(); renderSidebar(); rerenderPop(); };
  acts["pin-thread"] = () => { const t = activeThread(); if (t) void togglePinThread(t); };
  acts["archive-thread"] = () => { const t = activeThread(); if (t) void toggleArchiveThread(t); };
  void selectProject;
}


