import { esc, icon, timeAgo, lsGet, lsSet } from "./dom";
import { modeLabel } from "./modes";
import { state, emit, persist, on, activeThread, toast, type SbGroup, type SbSort } from "./state";
import type { Project, Thread, PlanQuota } from "./types";
import {
  openThread, newChat, patchThread, deleteThread, selectProject, loadProjects, loadWorktrees,
  patchProject, deleteProject, revealProjectFolder, startProjectChat,
} from "./data";
import { acts } from "./actions";
import { openAddProject, openSshHost, askText, confirmBox } from "./overlays";
import { attentionItems } from "./attention";
import { translated } from "./i18n";

const root = () => document.getElementById("sidebar")!;
let pinnedCollapsed = lsGet<boolean>("vc.sb.pinnedCollapsed", false);
let projectsCollapsed = lsGet<boolean>("vc.sb.projectsCollapsed", false);
let convsCollapsed = lsGet<boolean>("vc.sb.convsCollapsed", false);
let navCollapsed = lsGet<boolean>("vc.sb.navCollapsed", true);
let quotaCollapsed = lsGet<boolean>("vc.sb.quotaCollapsed", false);
let readBeforeTs = lsGet<number>("vc.sb.readBeforeTs", 0);

const scrollTimers = new WeakMap<HTMLElement, number>();
let scrollHelperInstalled = false;

function installOverlayScrollbarHelper(): void {
  if (scrollHelperInstalled) return;
  scrollHelperInstalled = true;
  document.addEventListener("scroll", (event) => {
    const target = event.target;
    const el = target === document ? document.documentElement : target instanceof HTMLElement ? target : null;
    if (!el) return;
    el.classList.add("vc-scrolling");
    const prev = scrollTimers.get(el);
    if (prev !== undefined) window.clearTimeout(prev);
    const id = window.setTimeout(() => {
      el.classList.remove("vc-scrolling");
      scrollTimers.delete(el);
    }, 900);
    scrollTimers.set(el, id);
  }, { capture: true, passive: true });
}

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
  else out.sort((a, b) => {
    const ia = state.manualOrder.indexOf(a.id), ib = state.manualOrder.indexOf(b.id);
    return (ia < 0 ? 1e6 : ia) - (ib < 0 ? 1e6 : ib) || ts(a.createdAt) - ts(b.createdAt);
  });
  return out;
}

const dotFor = (t: Thread) => (t.status === "waiting" ? "amber" : t.status === "running" ? "blue" : "dim");
const baseName = (p?: string) => (p ?? "").split(/[\\/]/).filter(Boolean).pop() ?? "";
type ThreadWithFork = Thread & { parentThreadId?: string | null };

function threadRow(t: Thread, nested: boolean, pinned = false): string {
  const proj = state.projects.find((p) => p.id === t.projectId);
  const showDecor = state.sb.decorations !== false;
  const copyLabel = t.worktree && t.worktree !== "main" ? `Worktree: ${t.worktree}` : "Main folder";
  const isUnreadWaiting = t.status === "waiting" && (!readBeforeTs || (Date.parse(t.updatedAt ?? "") || Date.now()) > readBeforeTs);
  const parentId = ((t as ThreadWithFork).parentThreadId ?? "").trim();
  const parentThread = parentId ? state.threads.find((x) => x.id === parentId) : undefined;
  const forkTip = parentId ? `Forked from ${parentThread?.title || "earlier conversation"}` : "";
  const forkMark = parentId
    ? `<span class="sb-fork-mark" title="${esc(forkTip)}" aria-label="${esc(forkTip)}">${icon("branch", 12)}</span>`
    : "";
  const sub = state.sb.subtitles
    ? `<span class="proj-sub sb-sub"><span>${esc(t.worktree && t.worktree !== "main" ? t.worktree : "main")}</span><span>${esc(modeLabel(t.gear))}</span>${isUnreadWaiting ? '<span class="sb-needs-ok">needs OK</span>' : ""}</span>`
    : "";
  const active = t.id === state.threadId && (state.view === "chat" || state.view === "settings" || state.view === "extensions");
  const tip = `${t.title}${forkTip ? " · " + forkTip : ""}${proj ? " · " + proj.name : ""} · ${copyLabel} · ${modeLabel(t.gear)}`;
  const inlineOk = showDecor && !state.sb.subtitles && isUnreadWaiting ? '<span class="sb-needs-ok">OK</span>' : "";
  const leading = pinned ? icon("pin", 15, "sb-pin") : showDecor ? `<span class="dot6 ${dotFor(t)}"></span>` : "";
  return `<div class="sb-item${nested ? " is-child" : ""}${active ? " active" : ""}" data-thread-item="${esc(t.id)}">
    <button type="button" class="${nested ? "proj-child" : "sb-row"}${state.sb.subtitles ? " has-sub" : ""}${active ? " active" : ""}" data-act="open-thread" data-id="${esc(t.id)}" title="${esc(tip)}">
      <span class="sb-row-l">${leading}<span class="proj-stack"><span class="sb-title-line"><span class="ell">${esc(t.title)}</span>${forkMark}</span>${sub}</span></span>
      <span class="sb-row-r mono">${inlineOk}${showDecor ? esc(timeAgo(t.updatedAt)) : ""}</span>
    </button>
    <button type="button" class="sb-more" data-act="thread-menu" data-id="${esc(t.id)}" aria-label="Chat options" title="Rename, fork, pin, archive, or delete">${icon("more", 12)}</button>
  </div>`;
}

function group(key: string, label: string, count: number, body: string, open: boolean, proj?: Project): string {
  const collapsed = state.sb.collapsed[key] === true || (!open && state.sb.collapsed[key] === undefined);
  const projId = proj?.id ?? "";
  const pinMark = proj?.pinned ? icon("pin", 11, "proj-pin-mark") : "";
  return `<div class="proj-grp ${collapsed ? "collapsed" : ""}"${projId ? ` data-proj-item="${esc(projId)}"` : ""}>
    <div class="proj-row-wrap${proj?.pinned ? " is-pinned" : ""}">
      <button type="button" class="proj-head ${collapsed ? "" : "open-proj"}" data-act="toggle-group" data-key="${esc(key)}" aria-expanded="${!collapsed}" title="${esc(proj?.path || label)}">
        <span class="proj-head-l">${icon("chev", 12, "proj-chev")}${projId ? icon("folder", 15) : ""}<span class="ell">${esc(label)}</span>${pinMark}</span>
        <span class="sb-row-r mono">${count || ""}</span>
      </button>
      ${projId ? `<div class="proj-row-acts">
        <button type="button" class="proj-act-btn" data-act="proj-new-chat" data-project-id="${esc(projId)}" aria-label="New chat in ${esc(label)}" title="New chat in ${esc(label)}">${icon("plus", 13)}</button>
        <button type="button" class="proj-act-btn" data-act="proj-menu" data-project-id="${esc(projId)}" aria-label="Project options for ${esc(label)}" title="Project options" aria-haspopup="menu">${icon("more", 13)}</button>
      </div>` : ""}
    </div>
    <div class="proj-children">${body || '<div class="sb-empty">No chats here yet.</div>'}</div>
  </div>`;
}

function isGeneralThread(t: Thread): boolean {
  const pid = (t.projectId ?? "").trim();
  if (!pid || pid === "default") return true;
  const proj = state.projects.find((p) => p.id === pid);
  if (!proj) return true;
  return !!proj.archived && !state.sb.archivedOnly;
}

function sortedProjects(): Project[] {
  const list = state.projects.filter((p) => state.sb.archivedOnly || !p.archived);
  return [...list].sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned));
}

function tree(threads: Thread[]): string {
  const g: SbGroup = state.sb.group;
  if (g === "None") return sortThreads(threads).map((t) => threadRow(t, false)).join("") || `<div class="sb-empty">No chats yet. Click New Chat to start.</div>`;
  const withProject = threads.filter((t) => !isGeneralThread(t));
  if (g === "Project" || g === "Repo") {
    const out: string[] = [];
    for (const p of sortedProjects()) {
      const items = sortThreads(withProject.filter((t) => t.projectId === p.id));
      const label = g === "Repo" ? baseName(p.path) || p.name : p.name;
      out.push(group(`p:${p.id}`, label, items.length, items.map((t) => threadRow(t, true)).join(""), true, p));
    }
    return out.join("") || `<div class="sb-empty">Open a project folder to start.</div>`;
  }
  const keyOf = (t: Thread) => (g === "Environment" ? (t.worktree && t.worktree !== "main" ? `Worktree · ${t.worktree}` : "Main folder") : t.status === "waiting" ? "Needs your OK" : t.status === "running" ? "Active" : "Idle");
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

function fmtCountdown(iso?: string | null): string {
  if (!iso) return "";
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return "";
  const diffMin = Math.round((ts - Date.now()) / 60000);
  if (diffMin <= 0) return "soon";
  if (diffMin < 60) return `in ${diffMin}m`;
  const hours = Math.floor(diffMin / 60);
  const mins = diffMin % 60;
  if (hours < 24) return mins ? `in ${hours}h ${mins}m` : `in ${hours}h`;
  const days = Math.floor(hours / 24);
  const remH = hours % 24;
  return remH ? `in ${days}d ${remH}h` : `in ${days}d`;
}

function formatResetDetail(iso?: string | null, withDay = false): string {
  const cd = fmtCountdown(iso);
  const at = fmtReset(iso, withDay);
  if (cd && at) return ` (resets ${cd}, ${at})`;
  if (cd) return ` (resets ${cd})`;
  if (at) return ` (resets ${at})`;
  return "";
}

const PLAN_EXPLAIN: Record<string, string> = {
  claude: "Anthropic Claude subscription",
  antigravity: "Google AI Ultra · Gemini models",
  antigravity_claude: "Google AI Ultra · Claude & GPT models",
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
    parts.push(`${Math.round(wk)}% left this week${formatResetDetail(p.weeklyResetAt, true)}`);
  }
  if (fh !== null) {
    parts.push(`${Math.round(fh)}% left in 5-hour window${formatResetDetail(p.fiveHourResetAt, false)}`);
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
  return `<button type="button" class="quota-row" data-act="open-set-sec" data-sec="providers" title="${esc(tip)}" aria-label="${esc(tip)}"><b>${esc(label)}</b><div class="qbar ${cls}"><i style="width:${ok ? Math.min(100, Math.max(0, rem)) : 0}%"></i></div><span class="pct">${ok ? Math.round(rem) + "%" : "-"}</span></button>`;
}

// Short desktop windows scroll the navigation together between fixed rails.
function scrollingList(): HTMLElement | null {
  const body = root().querySelector<HTMLElement>(".sb-contents");
  return body && body.clientHeight ? body : root().querySelector<HTMLElement>(".sb-scroll");
}

function quotaCollapsedSummary(plans: PlanQuota[], win: "week" | "5h"): string {
  const vals = plans.map((p) => remainingPct(p, win)).filter((v): v is number => v !== null);
  if (!vals.length) return "";
  return `${Math.round(Math.min(...vals))}%`;
}

function syncGearAttr(): void {
  const mode = state.gear === "VectoHive" ? "fleet" : state.gear === "Orchestrator" || state.gear === "VectoFlow" ? "director" : "spark";
  if (document.body.dataset.vcGear !== mode) document.body.dataset.vcGear = mode;
}

export function renderSidebar(): void {
  syncGearAttr();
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
  const attentionCount = attentionItems().length;
  const filterActive = state.sb.archivedOnly || state.sb.filterStatus.length > 0;
  const wsActive = state.view === "review" || state.view === "security" || state.view === "schedules" || state.view === "extensions";
  const win: "week" | "5h" = state.sb.quotaWindow === "5h" ? "5h" : "week";
  const collapsedSummary = quotaCollapsed ? quotaCollapsedSummary(pl, win) : "";

  root().innerHTML = `
    <div class="sb-contents">
    <div class="sb-top">
      <button type="button" class="new-conv-btn" data-act="new-chat" aria-keyshortcuts="Control+Alt+n">${icon("compose", 17)}<span>New Chat</span><kbd>Ctrl+Alt+N</kbd></button>
      <button type="button" class="new-conv-btn" data-act="open-palette" aria-keyshortcuts="Control+k" title="Quick Jump: chats, forks, themes, extensions, wizards, modes (Ctrl+K)" aria-label="Search and commands">${icon("search", 17)}<span>Search</span><kbd>Ctrl+K</kbd></button>
    </div>
    <div class="sb-scroll">
      <div class="sb-sec-fold ${pinnedCollapsed ? "collapsed" : ""}">
        <div class="sb-sec">
          <button type="button" class="sb-fold-btn" data-act="toggle-sb-pinned" aria-expanded="${!pinnedCollapsed}" title="${pinnedCollapsed ? "Show pinned chats" : "Collapse pinned chats"}">${icon("chev", 11, "sb-fold-chev")}<span>Pinned</span>${pinned.length ? `<span class="sb-sec-cnt mono">${pinned.length}</span>` : ""}</button>
        </div>
        ${pinnedCollapsed ? "" : (pinned.map((t) => threadRow(t, false, true)).join("") || '<div class="sb-empty">Pin a chat to keep it at the top.</div>')}
      </div>
      <div class="sb-sec-fold ${projectsCollapsed ? "collapsed" : ""}">
        <div class="sb-sec">
          <button type="button" class="sb-fold-btn" data-act="toggle-sb-projects" aria-expanded="${!projectsCollapsed}" title="${projectsCollapsed ? "Show projects" : "Collapse projects"}">${icon("chev", 11, "sb-fold-chev")}<span>Projects${state.sb.archivedOnly ? " · archived" : ""}</span></button>
          <span class="acts">
            <button type="button" data-act="open-sb-filter" title="Group, sort, archive, and display options" aria-label="Group, sort, and filter options" aria-haspopup="menu" class="${filterActive ? "on" : ""}">${icon("filter", 16)}</button>
            <button type="button" data-act="open-proj-add" title="New project or SSH host" aria-label="Add project or SSH host" aria-haspopup="menu">${icon("plus", 16)}</button>
          </span>
        </div>
        ${projectsCollapsed ? "" : `
          ${state.projectList === "loading" ? '<div class="sb-empty">Loading projects...</div>' :
            state.projectList === "unavailable" || (state.projectId && !state.projects.some((p) => p.id === state.projectId)) ?
            '<button type="button" class="sb-link" data-act="retry-projects">Project unavailable · Retry</button>' : ""}
          ${state.projects.length || state.projectList === "ready" ? tree(treeThreads) : ""}
        `}
      </div>
      <div class="sb-sec-fold ${convsCollapsed ? "collapsed" : ""}">
        <div class="sb-sec">
          <button type="button" class="sb-fold-btn" data-act="toggle-sb-convs" aria-expanded="${!convsCollapsed}" title="${convsCollapsed ? "Show conversations" : "Collapse conversations"}">${icon("chev", 11, "sb-fold-chev")}<span>Conversations</span></button>
          <span class="acts"><button type="button" data-act="new-chat" title="Start a new chat" aria-label="New conversation">${icon("plus", 14)}</button></span>
        </div>
        ${convsCollapsed ? "" : (convs.map((t) => threadRow(t, false)).join("") || '<div class="sb-empty">Chats without a project appear here.</div>')}
      </div>
    </div>
    <div class="sb-nav-fold ${navCollapsed ? "collapsed" : ""}">
      <button type="button" class="sb-fold-head${wsActive && navCollapsed ? " has-active" : ""}" data-act="toggle-sb-nav" aria-expanded="${!navCollapsed}" title="${navCollapsed ? "Show workspace tools" : "Collapse workspace tools"}">
        <span class="sb-ws-head-l"><span>Workspace</span>${navCollapsed && attentionCount ? `<span class="sb-ws-badge mono">${attentionCount}</span>` : ""}</span>
        ${icon("chev", 11, "sb-fold-chev")}
      </button>
      <div class="sb-nav" aria-label="Workspace views">
        <div class="sb-ws-list">
          <button type="button" class="sb-link sb-ws-item${attentionCount ? " has-items" : ""}" data-act="open-attention" aria-haspopup="dialog" aria-label="Needs Attention, ${attentionCount} pending across all projects" title="Needs Attention · All projects">${icon("inbox", 16)}<span class="ell">Needs Attention</span>${attentionCount ? `<span class="sb-ws-count mono">${attentionCount}</span>` : ""}</button>
          <button type="button" class="sb-link sb-ws-item${state.view === "review" ? " on" : ""}" data-act="project-checks" data-check="review" title="${esc(translated("Code Review"))}">${icon("branch", 16)}<span class="ell">Code Review</span></button>
          <button type="button" class="sb-link sb-ws-item${state.view === "security" ? " on" : ""}" data-act="project-checks" data-check="security" title="${esc(translated("Security"))}">${icon("shield", 16)}<span class="ell">Security</span></button>
          <button type="button" class="sb-link sb-ws-item${state.view === "schedules" ? " on" : ""}" data-act="nav" data-view="schedules" title="${esc(translated("Schedules"))}">${icon("clock", 16)}<span class="ell">Schedules</span></button>
          <button type="button" class="sb-link sb-ws-item${state.view === "extensions" ? " on" : ""}" data-act="nav" data-view="extensions" title="${esc(translated("Extensions"))}">${icon("grid", 16)}<span class="ell">Extensions</span></button>
        </div>
      </div>
    </div>
    <div class="quota ${quotaCollapsed ? "collapsed" : ""}" aria-label="Plan remaining, ${win === "week" ? "weekly limit" : "5-hour window"}">
      <div class="quota-head">
        <button type="button" class="sb-fold-btn" data-act="toggle-sb-quota" aria-expanded="${!quotaCollapsed}" title="${quotaCollapsed ? "Show plan usage bars" : "Collapse plan usage bars"}">
          ${icon("chev", 11, "sb-fold-chev")}<span>${win === "week" ? "Weekly left" : "5-hour left"}</span>${collapsedSummary ? `<span class="quota-mini mono">${esc(collapsedSummary)}</span>` : ""}
        </button>
        <span class="quota-switch" role="group" aria-label="Usage window"><button type="button" class="quota-tab ${win === "week" ? "on" : ""}" data-act="quota-win" aria-pressed="${win === "week"}" data-win="week" title="Show how much of your weekly allowance is left">Week</button><button type="button" class="quota-tab ${win === "5h" ? "on" : ""}" data-act="quota-win" aria-pressed="${win === "5h"}" data-win="5h" title="Show how much of your 5-hour allowance is left">5h</button></span>
      </div>
      ${quotaRow(find("claude"), "Claude", win, "claude")}${quotaRow(find("antigravity"), "Antigravity", win, "antigravity")}${find("antigravity_claude") ? quotaRow(find("antigravity_claude"), "AGY Claude", win, "antigravity_claude") : ""}${quotaRow(find("codex"), "Codex", win, "codex")}
      ${paceSummary ? `<div class="quota-pace ell" title="${esc(paceSummary)}">${esc(paceSummary)}</div>` : ""}
    </div>
    </div>
    <div class="sb-foot"><button type="button" class="set-btn ${state.view === "settings" ? "on" : ""}" data-act="nav" data-view="settings">${icon("gear", 16)}<span>Settings</span></button></div>`;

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

const GROUP_OPTIONS: { val: SbGroup; label: string; short: string }[] = [
  { val: "Project", label: "Project", short: "Project" },
  { val: "Repo", label: "Repository", short: "Repo" },
  { val: "Environment", label: "Worktree", short: "Worktree" },
  { val: "Status", label: "Status", short: "Status" },
  { val: "None", label: "None", short: "None" },
];

const SORT_OPTIONS: { val: SbSort; label: string; short: string }[] = [
  { val: "Last updated", label: "Last Updated", short: "Updated" },
  { val: "Last prompt", label: "Last Prompt", short: "Prompt" },
  { val: "Manual", label: "Manual Order", short: "Manual" },
];

function positionSubmenu(branch: HTMLElement): void {
  const sub = branch.querySelector<HTMLElement>(".casc-sub");
  if (!sub) return;
  sub.classList.remove("flip-left");
  sub.style.top = "";
  const br = branch.getBoundingClientRect();
  const sr = sub.getBoundingClientRect();
  if (br.right + sr.width + 12 > window.innerWidth) {
    sub.classList.add("flip-left");
  }
  const overflowBottom = br.top + sr.height + 10 - window.innerHeight;
  if (overflowBottom > 0) {
    sub.style.top = `${Math.max(-br.top + 8, -overflowBottom - 6)}px`;
  }
}

function wireMenuKeys(menu: HTMLElement): void {
  menu.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const container = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>(".casc-sub") ?? menu;
    const items = Array.from(container.children).flatMap((child) => {
      if (child.matches("button:not(:disabled)")) return [child as HTMLElement];
      if (child.classList.contains("casc-branch")) {
        const trig = child.querySelector<HTMLElement>(":scope > [data-branch-trigger]");
        return trig ? [trig] : [];
      }
      if (child.classList.contains("casc-row")) {
        const sw = child.querySelector<HTMLElement>(":scope > button:not(:disabled)");
        return sw ? [sw] : [];
      }
      return [];
    });
    if (!items.length) return;
    e.preventDefault();
    const cur = items.indexOf(document.activeElement as HTMLElement);
    const next = e.key === "ArrowDown"
      ? (cur + 1 + items.length) % items.length
      : (cur - 1 + items.length) % items.length;
    items[next]?.focus();
  });
}

function wireCascadingBranches(pop: HTMLElement, initialOpen?: string): void {
  const branches = Array.from(pop.querySelectorAll<HTMLElement>(".casc-branch"));
  const setOpen = (target: HTMLElement | null) => {
    for (const b of branches) {
      const open = b === target;
      b.classList.toggle("open", open);
      b.querySelector<HTMLElement>("[data-branch-trigger]")?.setAttribute("aria-expanded", String(open));
      if (open) positionSubmenu(b);
    }
  };
  for (const b of branches) {
    b.addEventListener("mouseenter", () => {
      if (!window.matchMedia("(max-width: 860px)").matches) setOpen(b);
    });
    const trigger = b.querySelector<HTMLElement>("[data-branch-trigger]");
    trigger?.addEventListener("click", (e) => {
      e.stopPropagation();
      const narrow = window.matchMedia("(max-width: 860px)").matches;
      const willOpen = narrow ? !b.classList.contains("open") : true;
      setOpen(willOpen ? b : null);
      if (willOpen) b.querySelector<HTMLElement>(".casc-sub button")?.focus();
    });
    trigger?.addEventListener("keydown", (e) => {
      if (e.key === "ArrowRight") {
        e.preventDefault();
        setOpen(b);
        b.querySelector<HTMLElement>(".casc-sub button")?.focus();
      }
    });
    b.querySelector<HTMLElement>(".casc-sub")?.addEventListener("keydown", (e) => {
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        setOpen(null);
        trigger?.focus();
      }
    });
  }
  if (initialOpen) {
    const match = branches.find((b) => b.dataset.branch === initialOpen) ?? null;
    if (match) setOpen(match);
  }
}

export function openSbPopover(anchor: HTMLElement, keepBranch?: string): void {
  closePopover();
  const r = anchor.getBoundingClientRect();
  const s = state.sb;
  const chk = (on: boolean) => (on ? icon("check", 13, "casc-chk") : '<span class="casc-chk-sp"></span>');
  const groupShort = GROUP_OPTIONS.find((x) => x.val === s.group)?.short ?? s.group;
  const sortShort = SORT_OPTIONS.find((x) => x.val === s.sort)?.short ?? s.sort;
  const decorOn = s.decorations !== false;

  const el = document.createElement("div");
  el.className = "pop casc-pop";
  el.id = "sb-pop";
  el.setAttribute("role", "menu");
  el.style.left = `${window.innerWidth <= 860 ? 8 : Math.min(r.left, window.innerWidth - 236)}px`;
  el.style.top = `${Math.min(r.bottom + 6, window.innerHeight - 220)}px`;

  el.innerHTML = `
    <div class="casc-branch" data-branch="group">
      <button type="button" class="casc-item" role="menuitem" aria-haspopup="menu" aria-expanded="false" data-branch-trigger="group">
        <span class="casc-item-l">${icon("layers", 14)}<span>Group By</span></span>
        <span class="casc-item-r"><span>${esc(groupShort)}</span>${icon("chevr", 12)}</span>
      </button>
      <div class="casc-sub" role="menu">
        ${GROUP_OPTIONS.map((opt) => `<button type="button" class="ctx-mi" role="menuitemradio" aria-checked="${s.group === opt.val}" data-act="sb-set" data-key="group" data-val="${esc(opt.val)}"><span>${esc(opt.label)}</span>${chk(s.group === opt.val)}</button>`).join("")}
      </div>
    </div>
    <div class="casc-branch" data-branch="sort">
      <button type="button" class="casc-item" role="menuitem" aria-haspopup="menu" aria-expanded="false" data-branch-trigger="sort">
        <span class="casc-item-l">${icon("sort", 14)}<span>Sort By</span></span>
        <span class="casc-item-r"><span>${esc(sortShort)}</span>${icon("chevr", 12)}</span>
      </button>
      <div class="casc-sub" role="menu">
        ${SORT_OPTIONS.map((opt) => `<button type="button" class="ctx-mi" role="menuitemradio" aria-checked="${s.sort === opt.val}" data-act="sb-set" data-key="sort" data-val="${esc(opt.val)}"><span>${esc(opt.label)}</span>${chk(s.sort === opt.val)}</button>`).join("")}
      </div>
    </div>
    <div class="casc-row">
      <span class="casc-item-l">${icon("archive", 14)}<span>Archived Only</span></span>
      <button type="button" class="switch" role="switch" aria-checked="${s.archivedOnly}" aria-label="Archived Only" data-act="sb-toggle" data-key="archivedOnly"></button>
    </div>
    <div class="casc-sep" role="separator"></div>
    <div class="casc-branch" data-branch="advanced">
      <button type="button" class="casc-item" role="menuitem" aria-haspopup="menu" aria-expanded="false" data-branch-trigger="advanced">
        <span class="casc-item-l">${icon("sliders", 14)}<span>Advanced</span></span>
        <span class="casc-item-r">${icon("chevr", 12)}</span>
      </button>
      <div class="casc-sub casc-sub-wide" role="menu">
        <div class="casc-sub-title">Filters</div>
        ${(["waiting", "running", "idle"] as const).map((v) => {
          const on = s.filterStatus.includes(v);
          const lbl = v === "waiting" ? "Needs your OK" : v === "running" ? "Active" : "Idle";
          return `<button type="button" class="ctx-mi" role="menuitemcheckbox" aria-checked="${on}" data-act="sb-filter" data-val="${v}"><span>${lbl}</span>${chk(on)}</button>`;
        }).join("")}
        <div class="casc-sep" role="separator"></div>
        <div class="casc-sub-title">Display</div>
        <div class="casc-row"><span>Subtitle (worktree &amp; mode)</span><button type="button" class="switch" role="switch" aria-checked="${s.subtitles}" aria-label="Show worktree and mode subtitle" data-act="sb-toggle" data-key="subtitles"></button></div>
        <div class="casc-row"><span>Decorations (dots &amp; time)</span><button type="button" class="switch" role="switch" aria-checked="${decorOn}" aria-label="Show status dots and timestamps" data-act="sb-toggle" data-key="decorations"></button></div>
        <div class="casc-sep" role="separator"></div>
        <div class="casc-sub-title">Auto Pin</div>
        <div class="casc-row"><span>Pin chats needing OK</span><button type="button" class="switch" role="switch" aria-checked="${s.autoPinNeedsOk}" aria-label="Auto-pin chats needing OK" data-act="sb-toggle" data-key="autoPinNeedsOk"></button></div>
        <div class="casc-row"><span>Pin running chats</span><button type="button" class="switch" role="switch" aria-checked="${s.autoPinRunning}" aria-label="Auto-pin running chats" data-act="sb-toggle" data-key="autoPinRunning"></button></div>
        <div class="casc-sep" role="separator"></div>
        <button type="button" class="ctx-mi" role="menuitem" data-act="sb-mark-all-read"><span class="casc-item-l">${icon("checkc", 13)}<span>Mark All as Read</span></span></button>
      </div>
    </div>`;

  document.getElementById("pop-host")!.appendChild(el);
  wireCascadingBranches(el, keepBranch);
  wireMenuKeys(el);
  el.querySelector("button")?.focus();
}

function openProjAddPopover(anchor: HTMLElement): void {
  closePopover();
  const r = anchor.getBoundingClientRect();
  const menu = document.createElement("div");
  menu.id = "proj-add-pop";
  menu.className = "pop ctx-pop";
  menu.setAttribute("role", "menu");
  const left = Math.max(8, Math.min(r.left, window.innerWidth - 204));
  const top = Math.max(8, Math.min(r.bottom + 6, window.innerHeight - 104));
  menu.style.left = `${left}px`;
  menu.style.top = `${top}px`;
  menu.innerHTML = `
    <button type="button" class="ctx-mi" role="menuitem" data-act="proj-add-new">${icon("folderPlus", 14)}<span>New Project</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="proj-add-ssh">${icon("server", 14)}<span>SSH Host...</span></button>`;
  document.getElementById("pop-host")!.appendChild(menu);
  wireMenuKeys(menu);
  menu.querySelector("button")?.focus();
}

function openProjectMenu(projectId: string, anchorX: number, anchorY: number): void {
  closePopover();
  const p = state.projects.find((x) => x.id === projectId);
  if (!p) return;
  const wrap = root().querySelector<HTMLElement>(`[data-proj-item="${CSS.escape(projectId)}"] .proj-row-wrap`);
  wrap?.classList.add("menu-open");
  const menu = document.createElement("div");
  menu.id = "proj-ctx-menu";
  menu.className = "pop ctx-pop";
  menu.setAttribute("role", "menu");
  menu.dataset.projectId = p.id;
  const left = Math.max(8, Math.min(anchorX, window.innerWidth - 220));
  const top = Math.max(8, Math.min(anchorY, window.innerHeight - 230));
  menu.style.left = `${left}px`;
  menu.style.top = `${top}px`;
  menu.innerHTML = `
    <button type="button" class="ctx-mi" role="menuitem" data-act="proj-ctx-pin" data-project-id="${esc(p.id)}">${icon("pin", 14)}<span>${p.pinned ? "Unpin Project" : "Pin Project"}</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="proj-ctx-copy" data-project-id="${esc(p.id)}">${icon("copy", 14)}<span>Copy Project Name</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="proj-ctx-settings" data-project-id="${esc(p.id)}">${icon("gear", 14)}<span>Project Settings</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="proj-ctx-reveal" data-project-id="${esc(p.id)}">${icon("folderOpen", 14)}<span>Show in File Explorer</span></button>
    <div class="casc-sep" role="separator"></div>
    <button type="button" class="ctx-mi danger" role="menuitem" data-act="proj-ctx-remove" data-project-id="${esc(p.id)}">${icon("trash", 14)}<span>Remove Project</span></button>`;
  document.getElementById("pop-host")!.appendChild(menu);
  wireMenuKeys(menu);
  menu.querySelector("button")?.focus();
}

export function closePopover(): void {
  document.getElementById("sb-pop")?.remove();
  document.getElementById("proj-add-pop")?.remove();
  document.getElementById("proj-ctx-menu")?.remove();
  document.getElementById("thread-ctx-menu")?.remove();
  document.querySelectorAll(".proj-row-wrap.menu-open").forEach((el) => el.classList.remove("menu-open"));
}

function openThreadMenu(threadId: string, anchorX: number, anchorY: number): void {
  closePopover();
  const t = state.threads.find((x) => x.id === threadId);
  if (!t) return;
  const menu = document.createElement("div");
  menu.id = "thread-ctx-menu";
  menu.className = "pop ctx-pop";
  menu.setAttribute("role", "menu");
  const left = Math.max(8, Math.min(anchorX, window.innerWidth - 208));
  const top = Math.max(8, Math.min(anchorY, window.innerHeight - 210));
  menu.style.left = `${left}px`;
  menu.style.top = `${top}px`;
  menu.innerHTML = `
    <button type="button" class="ctx-mi" role="menuitem" data-act="ctx-rename" data-id="${esc(t.id)}">${icon("edit", 13)}<span>Rename</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="fork-thread" data-id="${esc(t.id)}">${icon("branch", 13)}<span>Fork conversation</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="ctx-pin" data-id="${esc(t.id)}">${icon("pin", 13)}<span>${t.pinned ? "Unpin chat" : "Pin chat"}</span></button>
    <button type="button" class="ctx-mi" role="menuitem" data-act="ctx-archive" data-id="${esc(t.id)}">${icon("archive", 13)}<span>${t.archived ? "Restore from archive" : "Archive"}</span></button>
    <button type="button" class="ctx-mi danger" role="menuitem" data-act="ctx-delete" data-id="${esc(t.id)}">${icon("trash", 13)}<span>Delete conversation</span></button>`;
  document.getElementById("pop-host")!.appendChild(menu);
  wireMenuKeys(menu);
  menu.querySelector("button")?.focus();
}

function rerenderPop(): void {
  const existing = document.getElementById("sb-pop");
  const b = document.querySelector<HTMLElement>('[data-act="open-sb-filter"]');
  if (!existing || !b) return;
  const openBranch = existing.querySelector<HTMLElement>(".casc-branch.open")?.dataset.branch;
  openSbPopover(b, openBranch);
}

async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch { /* fallback below */ }
  return false;
}

async function togglePinThread(t: Thread): Promise<void> {
  const nextPinned = !t.pinned;
  const ok = await patchThread(t.id, { pinned: nextPinned });
  if (!ok) return;
  let needRender = false;
  if (pinnedCollapsed && nextPinned) {
    pinnedCollapsed = false;
    lsSet("vc.sb.pinnedCollapsed", pinnedCollapsed);
    needRender = true;
  }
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
  installOverlayScrollbarHelper();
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
    const pop = document.querySelector<HTMLElement>("#sb-pop, #proj-add-pop, #proj-ctx-menu, #thread-ctx-menu");
    if (!pop) return;
    if (pop.id === "sb-pop") {
      const openSub = pop.querySelector<HTMLElement>(".casc-branch.open");
      if (openSub && openSub.querySelector(".casc-sub")?.contains(document.activeElement)) {
        openSub.classList.remove("open");
        const trig = openSub.querySelector<HTMLElement>("[data-branch-trigger]");
        trig?.setAttribute("aria-expanded", "false");
        trig?.focus();
        event.preventDefault();
        return;
      }
    }
    let selector = '[data-act="open-sb-filter"]';
    if (pop.id === "proj-add-pop") selector = '[data-act="open-proj-add"]';
    else if (pop.id === "proj-ctx-menu") {
      const pid = pop.dataset.projectId;
      selector = pid ? `[data-act="proj-menu"][data-project-id="${CSS.escape(pid)}"]` : '[data-act="open-proj-add"]';
    } else if (pop.id === "thread-ctx-menu") {
      const tid = pop.querySelector<HTMLElement>("[data-id]")?.dataset.id;
      selector = tid ? `[data-act="thread-menu"][data-id="${CSS.escape(tid)}"]` : '[data-act="open-sb-filter"]';
    }
    closePopover();
    root().querySelector<HTMLElement>(selector)?.focus();
    event.preventDefault();
  });

  for (const t of ["threads", "projects", "nav", "quota", "github", "work", "composer"]) {
    on(t, t === "composer" ? syncGearAttr : renderSidebar);
  }

  acts["new-chat"] = () => { document.body.classList.remove("m-sb"); void newChat(); };
  acts["nav"] = (el) => { state.view = el.dataset.view as any; document.body.classList.remove("m-sb"); emit("nav"); };
  acts["open-set-sec"] = (el) => { state.view = "settings"; state.settingsSection = el.dataset.sec!; document.body.classList.remove("m-sb"); emit("nav"); };
  acts["open-ext"] = (el) => { state.view = "extensions"; state.extTab = el.dataset.tab!; document.body.classList.remove("m-sb"); emit("nav"); };
  acts["quota-win"] = (el) => { state.sb.quotaWindow = el.dataset.win === "5h" ? "5h" : "week"; persist(); renderSidebar(); };
  acts["toggle-sb-pinned"] = () => { pinnedCollapsed = !pinnedCollapsed; lsSet("vc.sb.pinnedCollapsed", pinnedCollapsed); renderSidebar(); };
  acts["toggle-sb-projects"] = () => { projectsCollapsed = !projectsCollapsed; lsSet("vc.sb.projectsCollapsed", projectsCollapsed); renderSidebar(); };
  acts["toggle-sb-convs"] = () => { convsCollapsed = !convsCollapsed; lsSet("vc.sb.convsCollapsed", convsCollapsed); renderSidebar(); };
  acts["toggle-sb-nav"] = () => { navCollapsed = !navCollapsed; lsSet("vc.sb.navCollapsed", navCollapsed); renderSidebar(); };
  acts["toggle-sb-quota"] = () => { quotaCollapsed = !quotaCollapsed; lsSet("vc.sb.quotaCollapsed", quotaCollapsed); renderSidebar(); };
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
    const ok = await confirmBox("Delete conversation?", `Delete "${t.title}" permanently from this computer? Your code files stay untouched.`, "Delete", undefined, { danger: true });
    if (ok) await deleteThread(t.id);
  };

  acts["open-proj-add"] = (el, ev) => {
    ev.stopPropagation();
    if (document.getElementById("proj-add-pop")) closePopover();
    else openProjAddPopover(el);
  };
  acts["proj-add-new"] = () => { closePopover(); openAddProject(); };
  acts["proj-add-ssh"] = () => { closePopover(); openSshHost(); };
  acts["add-project"] = () => openAddProject();

  acts["proj-new-chat"] = async (el, ev) => {
    ev.stopPropagation();
    closePopover();
    const pid = el.dataset.projectId;
    if (!pid) return;
    document.body.classList.remove("m-sb");
    await startProjectChat(pid);
  };
  acts["proj-menu"] = (el, ev) => {
    ev.stopPropagation();
    const pid = el.dataset.projectId;
    if (!pid) return;
    const existing = document.getElementById("proj-ctx-menu");
    if (existing && existing.dataset.projectId === pid) {
      closePopover();
      return;
    }
    const r = el.getBoundingClientRect();
    openProjectMenu(pid, r.right + 4, r.top);
  };
  acts["proj-ctx-pin"] = async (el) => {
    const pid = el.dataset.projectId;
    const p = state.projects.find((x) => x.id === pid);
    closePopover();
    if (!p) return;
    const nextPinned = !p.pinned;
    const updated = await patchProject(p.id, { pinned: nextPinned });
    if (updated) toast(nextPinned ? `Pinned "${p.name}" to the top.` : `Unpinned "${p.name}".`);
  };
  acts["proj-ctx-copy"] = async (el) => {
    const pid = el.dataset.projectId;
    const p = state.projects.find((x) => x.id === pid);
    closePopover();
    if (!p) return;
    const ok = await copyText(p.name);
    toast(ok ? `Copied "${p.name}".` : `Project name: ${p.name}`);
  };
  acts["proj-ctx-settings"] = async (el, ev) => {
    const pid = el.dataset.projectId;
    closePopover();
    if (!pid) return;
    document.body.classList.remove("m-sb");
    if (acts["open-project-settings"]) {
      await acts["open-project-settings"](el, ev);
      return;
    }
    await selectProject(pid);
    state.view = "settings";
    state.settingsSection = "workspace";
    emit("nav");
  };
  acts["proj-ctx-reveal"] = async (el) => {
    const pid = el.dataset.projectId;
    const p = state.projects.find((x) => x.id === pid);
    closePopover();
    if (!p) return;
    const ok = await revealProjectFolder(p.id, p.path);
    if (ok) toast(`Opened "${p.name}" in File Explorer.`);
  };
  acts["proj-ctx-remove"] = async (el) => {
    const pid = el.dataset.projectId;
    const p = state.projects.find((x) => x.id === pid);
    closePopover();
    if (!p) return;
    const ok = await confirmBox(
      `Remove "${p.name}" from VectoCode?`,
      `This removes "${p.name}" from your sidebar list. Your files and folders on disk are NEVER deleted or modified.`,
      "Remove project",
      undefined,
      { danger: true },
    );
    if (!ok) return;
    const removed = await deleteProject(p.id);
    if (removed) toast(`Removed "${p.name}" from VectoCode. Files on disk were kept untouched.`);
  };

  root().addEventListener("contextmenu", (e) => {
    const target = e.target as HTMLElement;
    const threadItem = target.closest<HTMLElement>("[data-thread-item]");
    if (threadItem) {
      e.preventDefault();
      e.stopPropagation();
      openThreadMenu(threadItem.dataset.threadItem!, (e as MouseEvent).clientX, (e as MouseEvent).clientY);
      return;
    }
    const projHead = target.closest<HTMLElement>(".proj-row-wrap")?.closest<HTMLElement>("[data-proj-item]");
    if (projHead) {
      e.preventDefault();
      e.stopPropagation();
      openProjectMenu(projHead.dataset.projItem!, (e as MouseEvent).clientX, (e as MouseEvent).clientY);
    }
  });

  document.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    if (!target.closest("#thread-ctx-menu") && !target.closest('[data-act="thread-menu"]')) {
      document.getElementById("thread-ctx-menu")?.remove();
    }
    if (!target.closest("#proj-ctx-menu") && !target.closest('[data-act="proj-menu"]')) {
      if (document.getElementById("proj-ctx-menu")) {
        document.getElementById("proj-ctx-menu")?.remove();
        document.querySelectorAll(".proj-row-wrap.menu-open").forEach((el) => el.classList.remove("menu-open"));
      }
    }
    if (!target.closest("#proj-add-pop") && !target.closest('[data-act="open-proj-add"]')) {
      document.getElementById("proj-add-pop")?.remove();
    }
  });

  acts["toggle-group"] = (el) => {
    const k = el.dataset.key!;
    const grp = el.closest(".proj-grp");
    const cur = !!grp?.classList.contains("collapsed");
    state.sb.collapsed[k] = !cur;
    persist();
    renderSidebar();
  };
  acts["retry-projects"] = async () => { await loadProjects(); await loadWorktrees(); };
  acts["open-sb-filter"] = (el) => { if (document.getElementById("sb-pop")) closePopover(); else openSbPopover(el); };
  acts["sb-set"] = (el) => { (state.sb as any)[el.dataset.key!] = el.dataset.val; persist(); renderSidebar(); rerenderPop(); };
  acts["sb-toggle"] = (el) => {
    const k = el.dataset.key as "archivedOnly" | "subtitles" | "decorations" | "autoPinNeedsOk" | "autoPinRunning";
    if (k === "decorations") state.sb.decorations = state.sb.decorations === false;
    else state.sb[k] = !state.sb[k];
    persist();
    renderSidebar();
    rerenderPop();
  };
  acts["sb-filter"] = (el) => {
    const v = el.dataset.val!;
    const f = state.sb.filterStatus;
    state.sb.filterStatus = f.includes(v) ? f.filter((x) => x !== v) : [...f, v];
    persist();
    renderSidebar();
    rerenderPop();
  };
  acts["sb-mark-all-read"] = () => {
    readBeforeTs = Date.now();
    lsSet("vc.sb.readBeforeTs", readBeforeTs);
    closePopover();
    renderSidebar();
    toast("Marked all chats as read.");
  };
  acts["pin-thread"] = () => { const t = activeThread(); if (t) void togglePinThread(t); };
  acts["archive-thread"] = () => { const t = activeThread(); if (t) void toggleArchiveThread(t); };
}
