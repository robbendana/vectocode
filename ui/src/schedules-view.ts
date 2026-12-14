import { spokenField } from "./field-mic";
import { esc, icon, $ } from "./dom";
import { state, on, emit, toast, activeProject, inProject, missingWorktree } from "./state";
import { get, post, patch, del, q, ApiError } from "./api";
import { acts } from "./actions";
import { effectiveByKey } from "./settings-store";
import { loadThreads, openThread } from "./data";
import { askText, confirmBox } from "./overlays";
import type { Schedule } from "./types";

type Freq = "hourly" | "daily" | "weekdays" | "weekly";
type ListFilter = "all" | "active" | "paused";
type DrawerMode = "schedule" | "loop";

interface StarterTemplate {
  id: string;
  name: string;
  blurb: string;
  freq: Freq;
  days: number[];
  hour: number;
  minute: number;
  prompt: string;
}

const STARTERS: StarterTemplate[] = [
  {
    id: "morning",
    name: "Morning project briefing",
    blurb: "Weekdays at 9:00 AM · Summarizes recent changes and open tasks.",
    freq: "weekdays",
    days: [1, 2, 3, 4, 5],
    hour: 9,
    minute: 0,
    prompt: "Review recent changes, open tasks, and anything needing my attention, then give me a short plain-English morning briefing.",
  },
  {
    id: "health",
    name: "Daily health & test check",
    blurb: "Every day at 8:00 AM · Runs checks and flags any broken builds.",
    freq: "daily",
    days: [0, 1, 2, 3, 4, 5, 6],
    hour: 8,
    minute: 0,
    prompt: "Run the project's tests and build checks, and report any failures or warnings in plain English.",
  },
  {
    id: "weekly",
    name: "Weekly progress digest",
    blurb: "Mondays at 9:00 AM · Recaps the week's wins and next steps.",
    freq: "weekly",
    days: [1],
    hour: 9,
    minute: 0,
    prompt: "Summarize everything accomplished in this project over the past week and suggest the top 3 priorities for this week.",
  },
  {
    id: "hourly",
    name: "Hourly watcher",
    blurb: "Every hour · Checks for new issues or failing checks.",
    freq: "hourly",
    days: [0, 1, 2, 3, 4, 5, 6],
    hour: 9,
    minute: 0,
    prompt: "Check project status and alert me only if something needs my attention.",
  },
];

const FREQS: { id: Freq; label: string }[] = [
  { id: "hourly", label: "Every hour" },
  { id: "daily", label: "Daily" },
  { id: "weekdays", label: "Weekdays" },
  { id: "weekly", label: "Weekly" },
];

const DAYS: { n: number; short: string; full: string }[] = [
  { n: 1, short: "Mon", full: "Monday" },
  { n: 2, short: "Tue", full: "Tuesday" },
  { n: 3, short: "Wed", full: "Wednesday" },
  { n: 4, short: "Thu", full: "Thursday" },
  { n: 5, short: "Fri", full: "Friday" },
  { n: 6, short: "Sat", full: "Saturday" },
  { n: 0, short: "Sun", full: "Sunday" },
];

const DAY_NAMES_BY_NUM = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DAY_SHORT_BY_NUM = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const LOOP_PRESETS = [
  { val: "5m", label: "Every 5 min" },
  { val: "15m", label: "Every 15 min" },
  { val: "30m", label: "Every 30 min" },
  { val: "1h", label: "Every hour" },
];

type SavedTask = Schedule & { projectId: string; kind: string; intervalSecs: number };
type Timer = { nextRunAt: string; remaining: number; model: string };
type Activity = { timer?: Timer; history: { id: string; threadId: string; startedAt: number; status: string; model: string }[] };
type ActionReply = { timer?: Timer; owner?: string; run?: { id: string; threadId: string } };

let items: SavedTask[] = [];
let activity: Record<string, Activity> = {};
let loadError = "";
let loadEpoch = 0;
let focusOnLoad = "";
const owners = new Map<string, string>();
const pending = new Set<string>();
let listFilter: ListFilter = "all";
let drawerOpen = false;
let drawerMode: DrawerMode = "schedule";
let editingId: string | null = null;
let loopInterval = "5m";
let loopTaskDraft = "";

let draft = {
  templateId: "morning",
  name: STARTERS[0].name,
  prompt: STARTERS[0].prompt,
  freq: STARTERS[0].freq as Freq,
  days: [...STARTERS[0].days],
  hour: STARTERS[0].hour,
  minute: STARTERS[0].minute,
  cron: "0 9 * * 1-5",
  tz: "",
  maxIterations: 10,
};

function fmtTime12(h: number, m: number): string {
  const hr = ((h % 24) + 24) % 24;
  const min = String(Math.max(0, Math.min(59, m))).padStart(2, "0");
  const suffix = hr >= 12 ? "PM" : "AM";
  const h12 = hr % 12 === 0 ? 12 : hr % 12;
  return `${h12}:${min} ${suffix}`;
}

function buildCron(): string {
  const m = Math.max(0, Math.min(59, draft.minute));
  const h = Math.max(0, Math.min(23, draft.hour));
  if (draft.freq === "hourly") return `${m} * * * *`;
  if (draft.freq === "daily") return `${m} ${h} * * *`;
  if (draft.freq === "weekdays") return `${m} ${h} * * 1-5`;
  const uniq = [...new Set(draft.days)].filter((d) => d >= 0 && d <= 6);
  if (!uniq.length) return `${m} ${h} * * 1`;
  if (uniq.length === 7) return `${m} ${h} * * *`;
  const sorted = [...uniq].sort((a, b) => a - b);
  if (sorted.join(",") === "1,2,3,4,5") return `${m} ${h} * * 1-5`;
  return `${m} ${h} * * ${sorted.join(",")}`;
}

export function cronWords(c: string): string {
  const p = c.trim().split(/\s+/);
  if (p.length !== 5) return "Custom schedule";
  const [m, h, dom, mon, dow] = p;
  if (m.startsWith("*/") && h === "*" && dom === "*" && mon === "*" && dow === "*") {
    return `Every ${m.slice(2)} minutes`;
  }
  if (/^\d+$/.test(m) && h === "*" && dom === "*" && mon === "*" && dow === "*") {
    const mm = Number(m);
    return mm === 0 ? "Every hour on the hour" : `Every hour at :${String(mm).padStart(2, "0")}`;
  }
  if (/^\d+$/.test(m) && /^\d+$/.test(h) && dom === "*" && mon === "*") {
    const t = fmtTime12(Number(h), Number(m));
    if (dow === "*") return `Every day at ${t}`;
    if (dow === "1-5" || dow === "MON-FRI") return `Every weekday at ${t}`;
    if (dow === "0,6" || dow === "6,0") return `Weekends at ${t}`;
    if (/^[0-7]$/.test(dow)) {
      const idx = Number(dow) % 7;
      return `Every ${DAY_NAMES_BY_NUM[idx]} at ${t}`;
    }
    if (/^[0-7](,[0-7])+$/.test(dow)) {
      const nums = [...new Set(dow.split(",").map((x) => Number(x) % 7))];
      if (nums.length === 7) return `Every day at ${t}`;
      const order = [1, 2, 3, 4, 5, 6, 0];
      const names = order.filter((d) => nums.includes(d)).map((d) => DAY_SHORT_BY_NUM[d]);
      return `${names.join(", ")} at ${t}`;
    }
  }
  return "Custom schedule";
}

function parseCronIntoDraft(cron: string): void {
  const p = cron.trim().split(/\s+/);
  if (p.length !== 5) return;
  const [m, h, dom, mon, dow] = p;
  if (/^\d+$/.test(m)) draft.minute = Number(m);
  if (/^\d+$/.test(h)) draft.hour = Number(h);
  if (h === "*" && dom === "*" && mon === "*" && dow === "*") {
    draft.freq = "hourly";
    draft.days = [0, 1, 2, 3, 4, 5, 6];
  } else if (dow === "*") {
    draft.freq = "daily";
    draft.days = [0, 1, 2, 3, 4, 5, 6];
  } else if (dow === "1-5" || dow === "MON-FRI") {
    draft.freq = "weekdays";
    draft.days = [1, 2, 3, 4, 5];
  } else if (/^[0-7](,[0-7])*$/.test(dow)) {
    draft.freq = "weekly";
    draft.days = [...new Set(dow.split(",").map((x) => Number(x) % 7))];
  }
}

function syncDraftFromInputs(): void {
  const nameEl = $<HTMLInputElement>("#sch-name");
  const promptEl = $<HTMLTextAreaElement>("#sch-prompt");
  const tzEl = $<HTMLInputElement>("#sch-tz");
  const maxEl = $<HTMLInputElement>("#sch-max");
  const cronEl = $<HTMLInputElement>("#sch-cron");
  if (nameEl) draft.name = nameEl.value;
  if (promptEl) draft.prompt = promptEl.value;
  if (tzEl) draft.tz = tzEl.value;
  if (cronEl) draft.cron = cronEl.value;
  if (maxEl && Number(maxEl.value) > 0) draft.maxIterations = Number(maxEl.value);
}

function applyTemplate(tpl: StarterTemplate): void {
  editingId = null;
  draft.templateId = tpl.id;
  draft.name = tpl.name;
  draft.prompt = tpl.prompt;
  draft.freq = tpl.freq;
  draft.days = [...tpl.days];
  draft.hour = tpl.hour;
  draft.minute = tpl.minute;
  draft.cron = buildCron();
}

function loadTaskIntoDraft(task: SavedTask): void {
  editingId = task.id;
  drawerMode = "schedule";
  draft.templateId = "";
  draft.name = task.name;
  draft.prompt = task.prompt;
  draft.cron = task.cron || "0 9 * * 1-5";
  draft.tz = task.cronTz || "";
  draft.maxIterations = task.maxIterations ?? 10;
  parseCronIntoDraft(draft.cron);
}

function activeDaysForUi(): number[] {
  if (draft.freq === "daily") return [0, 1, 2, 3, 4, 5, 6];
  if (draft.freq === "weekdays") return [1, 2, 3, 4, 5];
  return draft.days;
}

function hourOptionsHtml(selected: number): string {
  return Array.from({ length: 24 }, (_, h) => {
    const suffix = h >= 12 ? "PM" : "AM";
    const h12 = h % 12 === 0 ? 12 : h % 12;
    return `<option value="${h}" ${selected === h ? "selected" : ""}>${h12} ${suffix}</option>`;
  }).join("");
}

function minuteOptionsHtml(selected: number): string {
  const opts = [0, 15, 30, 45];
  if (!opts.includes(selected)) opts.push(selected);
  opts.sort((a, b) => a - b);
  return opts.map((m) => `<option value="${m}" ${selected === m ? "selected" : ""}>:${String(m).padStart(2, "0")}</option>`).join("");
}

function frequency(task: SavedTask): string {
  if (task.kind !== "loop") return cronWords(task.cron) + " · " + task.cronTz;
  const n = task.intervalSecs;
  return n % 3600 === 0 ? `Every ${n / 3600} h` : n % 60 === 0 ? `Every ${n / 60} min` : `Every ${n} s`;
}

function isTaskActive(task: SavedTask): boolean {
  const act = activity[task.id];
  return !!(act?.timer || act?.history[0]?.status === "running");
}

function savedRow(task: SavedTask): string {
  const id = esc(task.id);
  const { timer, history } = activity[task.id] ?? { history: [] };
  const running = history[0]?.status === "running";
  const live = !!(timer || running);
  const status = timer ? (running ? "Working" : "Active") : (running ? "Working" : "Paused");
  const next = timer && timer.remaining > 0 ? `Next run ${new Date(timer.nextRunAt).toLocaleString()} · ${timer.remaining} left` : "";
  const disabled = state.demo || pending.has(task.id);
  return `<div class="sch-item${live ? " is-live" : ""}" data-schedule="${id}">
    <div class="sch-item-body">
      <div class="sch-item-head">
        <span class="sch-live-dot${live ? " is-live" : ""}" aria-hidden="true"><span class="dot6 ${live ? "green" : "dim"}"></span></span>
        <span class="sch-item-name">${esc(task.name)}</span>
        <span class="sch-item-status ${live ? "is-live" : ""}">${status}</span>
      </div>
      <div class="sch-item-meta">${esc(frequency(task))} · ${esc(task.worktree || "main")}${next ? ` · ${esc(next)}` : ""}</div>
      <div class="sch-item-prompt">${esc(task.prompt)}</div>
      ${history.length ? `<details class="sch-history" data-id="${id}"><summary>History (${task.runCount ?? history.length} runs · last ${esc(history[0].status)})</summary>
        <div class="sch-history-list">${history.map((entry) => `<button type="button" class="btn-ghost btn-sm" data-act="sch-result" data-id="${esc(entry.threadId)}">${esc(new Date(entry.startedAt).toLocaleString())} · ${esc(entry.model)} · ${esc(entry.status)}</button>`).join("")}</div></details>` : ""}
    </div>
    <div class="sch-item-actions">
      <button type="button" class="btn-sec btn-sm" data-act="sch-run" data-id="${id}" ${disabled || timer || running ? "disabled" : ""}>Run now</button>
      <button type="button" class="btn-sec btn-sm" data-act="sch-toggle" data-id="${id}" aria-pressed="${!!timer}" ${disabled || (running && !timer) ? "disabled" : ""}>${timer ? "Pause" : "Start"}</button>
      ${task.kind !== "loop" ? `<button type="button" class="btn-ghost btn-sm" data-act="sch-edit" data-id="${id}" ${disabled ? "disabled" : ""}>Edit</button>` : ""}
      <button type="button" class="x-btn" data-act="sch-del" data-id="${id}" aria-label="Delete ${esc(task.name)}" title="Delete" ${disabled ? "disabled" : ""}>${icon("trash", 14)}</button>
    </div>
  </div>`;
}

function drawerHtml(tz: string): string {
  if (!drawerOpen) return "";
  const activeDays = new Set(activeDaysForUi());
  const freqChips = FREQS.map((f) => {
    const on = draft.freq === f.id;
    return `<button type="button" class="chip-toggle ${on ? "on" : ""}" data-act="sch-freq" data-freq="${f.id}" aria-pressed="${on}">${esc(f.label)}</button>`;
  }).join("");
  const dayPills = DAYS.map((d) => {
    const on = activeDays.has(d.n);
    return `<button type="button" class="day-pill ${on ? "on" : ""}" data-act="sch-day" data-day="${d.n}" aria-pressed="${on}" aria-label="${esc(d.full)}">${esc(d.short)}</button>`;
  }).join("");
  const loopChips = LOOP_PRESETS.map((lp) => {
    const on = loopInterval === lp.val;
    return `<button type="button" class="chip-toggle ${on ? "on" : ""}" data-act="loop-preset" data-val="${esc(lp.val)}" aria-pressed="${on}">${esc(lp.label)}</button>`;
  }).join("");
  const starterRows = STARTERS.map((t) => {
    const on = !editingId && draft.templateId === t.id;
    return `<button type="button" class="sch-starter-row" data-act="sch-tpl" data-tpl="${esc(t.id)}" aria-pressed="${on}">
      <span><strong>${esc(t.name)}</strong><small>${esc(t.blurb)}</small></span>
      ${on ? icon("check", 14) : icon("plus", 14)}
    </button>`;
  }).join("");

  const scheduleTabBody = `
    ${!editingId ? `<details class="adv-fold"><summary>Start from a template</summary><div class="sch-starter-list">${starterRows}</div></details>` : ""}
    <div class="sched-builder" data-testid="schedule-builder">
      <div class="field-grp"><label class="field-lbl" for="sch-name">Routine name</label><input class="field" id="sch-name" placeholder="Morning project briefing" aria-label="Schedule name" value="${esc(draft.name)}"></div>
      <div class="field-grp">${spokenField("What should VectoCode do?", `<textarea class="field" id="sch-prompt" rows="4" placeholder="Describe the check or summary you want..." aria-label="Task" style="font-family:var(--font);font-size:13px">${esc(draft.prompt)}</textarea>`, { id: "sch-prompt" })}</div>
      <div class="field-grp">
        <span class="field-lbl">How often</span>
        <div class="chip-row">${freqChips}</div>
      </div>
      ${draft.freq !== "hourly" ? `<div class="field-grp">
        <span class="field-lbl">Days</span>
        <div class="day-pills">${dayPills}</div>
      </div>` : ""}
      <div class="field-grp">
        <span class="field-lbl">${draft.freq === "hourly" ? "At minute past each hour" : "Time of day"}</span>
        <div class="btn-row" style="gap:8px;align-items:center">
          ${draft.freq !== "hourly" ? `<select class="field" id="sch-hour" aria-label="Hour" style="width:104px">${hourOptionsHtml(draft.hour)}</select>` : ""}
          <select class="field" id="sch-min" aria-label="Minute" style="width:84px">${minuteOptionsHtml(draft.minute)}</select>
          <span class="s" id="sch-preview" data-testid="schedule-preview"><strong>${esc(cronWords(draft.cron))}</strong> (${esc(tz)})</span>
        </div>
      </div>
      <details class="adv-fold">
        <summary>Advanced timing &amp; run limit</summary>
        <div class="form-grid" style="margin-top:8px">
          <div class="field-grp"><label class="field-lbl" for="sch-cron">Cron expression</label><input class="field mono" id="sch-cron" placeholder="0 9 * * 1-5" aria-label="Cron expression" value="${esc(draft.cron)}"></div>
          <div class="field-grp"><label class="field-lbl" for="sch-tz">Time zone</label><input class="field mono" id="sch-tz" aria-label="Time zone" value="${esc(tz)}"></div>
          <div class="field-grp"><label class="field-lbl" for="sch-max">Run limit</label><input class="field" id="sch-max" type="number" min="1" max="100" value="${esc(draft.maxIterations)}" aria-label="Run limit" title="Run limit"></div>
        </div>
      </details>
    </div>`;

  const loopTabBody = `
    <div class="sched-builder">
      <p class="s" style="color:var(--text-2);margin:0">Quick repeaters run up to 20 times on an interval while VectoCode stays open.</p>
      <div class="field-grp">
        <span class="field-lbl">Repeat interval</span>
        <div class="chip-row">${loopChips}</div>
      </div>
      <div class="field-grp">
        <label class="field-lbl" for="loop-int">Custom interval</label>
        <input class="field mono" id="loop-int" placeholder="5m" aria-label="Interval" value="${esc(loopInterval)}" style="width:110px">
      </div>
      <div class="field-grp">
        <label class="field-lbl" for="loop-task">What should it check each time?</label>
        <input class="field" id="loop-task" placeholder="e.g. Run tests and report any failures" aria-label="Loop task" value="${esc(loopTaskDraft)}">
      </div>
    </div>`;

  return `<div class="sch-drawer-bg" id="sch-drawer-bg" data-act="sch-close-bg">
    <div class="sch-drawer" role="dialog" aria-modal="true" aria-labelledby="sch-drawer-title">
      <div class="sch-drawer-head">
        <h2 id="sch-drawer-title">${editingId ? "Edit routine" : "New schedule"}</h2>
        <div class="btn-row" style="gap:6px">
          ${!editingId ? `<button type="button" class="btn-ghost btn-sm" data-act="chat-create-flow" data-kind="schedule">${icon("compose", 14)} Set up in chat</button>` : ""}
          <button type="button" class="wb-btn" data-act="sch-close" aria-label="Close routine builder">${icon("x", 18)}</button>
        </div>
      </div>
      <div class="sch-drawer-body">
        ${!editingId ? `<div class="filter-bar sch-drawer-tabs" role="tablist" aria-label="Routine type">
          <button type="button" role="tab" aria-selected="${drawerMode === "schedule"}" class="${drawerMode === "schedule" ? "on" : ""}" data-act="sch-drawer-mode" data-mode="schedule">Scheduled routine</button>
          <button type="button" role="tab" aria-selected="${drawerMode === "loop"}" class="${drawerMode === "loop" ? "on" : ""}" data-act="sch-drawer-mode" data-mode="loop">Quick repeater</button>
        </div>` : ""}
        ${drawerMode === "loop" && !editingId ? loopTabBody : scheduleTabBody}
      </div>
      <div class="sch-drawer-foot">
        <button type="button" class="btn-ghost" data-act="sch-close">Cancel</button>
        ${drawerMode === "loop" && !editingId
          ? `<button type="button" class="btn-cta" data-act="loop-add">Save repeater (starts paused)</button>`
          : `<button type="button" class="btn-cta" data-act="sch-create">${editingId ? "Save changes" : "Save routine (starts paused)"}</button>`}
      </div>
    </div>
  </div>`;
}

export function renderSchedules(page: HTMLElement): void {
  const openHistory = new Set(Array.from(page.querySelectorAll<HTMLDetailsElement>("details.sch-history[open]"), (f) => f.dataset.id));
  const defaultTz = (effectiveByKey("cronTz") as string) || Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  const tz = draft.tz || defaultTz;
  const st = page.scrollTop;
  const openFolds = Array.from(page.querySelectorAll<HTMLDetailsElement>("details.adv-fold")).map((f) => f.open);
  const ae = document.activeElement as HTMLElement | null;
  let focusSel: string | null = null;
  let focusVal = "";
  let focusIsText = false;
  let focusRange: [number | null, number | null] | null = null;
  if (ae && page.contains(ae)) {
    if (ae.id) focusSel = `#${CSS.escape(ae.id)}`;
    else if (ae.dataset.act) {
      const parts = [`[data-act="${CSS.escape(ae.dataset.act)}"]`];
      for (const attr of ["tpl", "freq", "day", "val", "id", "filter", "mode"] as const) {
        if (ae.dataset[attr]) parts.push(`[data-${attr}="${CSS.escape(ae.dataset[attr]!)}"]`);
      }
      focusSel = parts.join("");
    }
    if (ae instanceof HTMLInputElement || ae instanceof HTMLTextAreaElement) {
      focusIsText = true;
      focusVal = ae.value;
      try { focusRange = [ae.selectionStart, ae.selectionEnd]; } catch { focusRange = null; }
    }
  }

  const projectItems = items.filter((t) => inProject(t.projectId));
  const activeCount = projectItems.filter(isTaskActive).length;
  const pausedCount = projectItems.length - activeCount;
  const shown = projectItems.filter((t) => {
    if (listFilter === "active") return isTaskActive(t);
    if (listFilter === "paused") return !isTaskActive(t);
    return true;
  });

  const filtersHtml = projectItems.length ? `<div class="filter-bar sch-filters" role="tablist" aria-label="Filter routines">
    <button type="button" role="tab" aria-selected="${listFilter === "all"}" class="${listFilter === "all" ? "on" : ""}" data-act="sch-filter" data-filter="all">All (${projectItems.length})</button>
    <button type="button" role="tab" aria-selected="${listFilter === "active"}" class="${listFilter === "active" ? "on" : ""}" data-act="sch-filter" data-filter="active">Active (${activeCount})</button>
    <button type="button" role="tab" aria-selected="${listFilter === "paused"}" class="${listFilter === "paused" ? "on" : ""}" data-act="sch-filter" data-filter="paused">Paused (${pausedCount})</button>
  </div>` : "";

  const listBody = loadError
    ? `<div class="sch-item" role="alert"><span>${esc(loadError)}</span><button type="button" class="btn-sec btn-sm" data-act="sch-retry">Retry</button></div>`
    : projectItems.length === 0
      ? `<div class="sch-empty">
          <span class="sch-empty-ic" aria-hidden="true">${icon("clock", 26)}</span>
          <h2>No routines scheduled yet</h2>
          <p>Set up recurring briefings, test checks, or interval watchers. Saved routines start paused and run locally while VectoCode stays open.</p>
          <div class="btn-row" style="margin-top:4px">
            <button type="button" class="btn-cta" data-act="chat-create-flow" data-kind="schedule">${icon("compose", 15)} Set up in chat</button>
            <button type="button" class="btn-sec" data-act="sch-new">${icon("plus", 15)} New schedule</button>
          </div>
          <div class="sch-starters-inline">
            <span class="sch-starters-label">Quick start:</span>
            ${STARTERS.map((s) => `<button type="button" class="btn-ghost btn-sm" data-act="sch-tpl" data-tpl="${esc(s.id)}">${esc(s.name)}</button>`).join("")}
          </div>
        </div>`
      : shown.length
        ? `<div class="sch-list">${shown.map(savedRow).join("")}</div>`
        : `<div class="sch-item"><span class="s">No ${listFilter} routines right now.</span></div>`;

  page.innerHTML = `<div class="sch-page">
    <header class="sch-head">
      <div>
        <h1>Schedules</h1>
        <p>${esc(activeProject()?.name ?? "General chat")} · ${esc(state.worktree || "main")} · ${esc(tz)}${state.demo ? " · Runs unavailable in demo" : ""}</p>
      </div>
      <div class="btn-row">
        <button type="button" class="btn-cta" data-act="chat-create-flow" data-kind="schedule">${icon("compose", 15)} Set up in chat</button>
        <button type="button" class="btn-sec" data-act="sch-new">${icon("plus", 15)} New schedule</button>
      </div>
    </header>
    ${filtersHtml}
    ${listBody}
  </div>${drawerHtml(tz)}`;

  Array.from(page.querySelectorAll<HTMLDetailsElement>("details.adv-fold")).forEach((f, idx) => {
    if (openFolds[idx]) f.open = true;
  });
  page.querySelectorAll<HTMLDetailsElement>("details.sch-history").forEach((d) => { d.open = openHistory.has(d.dataset.id); });
  page.scrollTop = st;
  if (focusSel) {
    const el = page.querySelector<HTMLElement>(focusSel);
    if (el) {
      if (focusIsText && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) {
        if (!el.readOnly && !el.disabled) el.value = focusVal;
        el.focus({ preventScroll: true });
        if (focusRange && focusRange[0] !== null && focusRange[1] !== null && el.value.length >= focusRange[1]) {
          try { el.setSelectionRange(focusRange[0], focusRange[1]); } catch { /* ignore */ }
        }
      } else {
        el.focus({ preventScroll: true });
      }
    }
  }
}

function rerender(): void {
  const p = document.getElementById("page");
  if (p && state.view === "schedules") renderSchedules(p);
}

async function load(): Promise<void> {
  const epoch = ++loadEpoch;
  const project = state.projectId ?? "default";
  try {
    const r = await get<{ schedules: SavedTask[]; activity?: Record<string, Activity> }>(`/api/schedules${q({ project_id: project })}`);
    if (epoch !== loadEpoch || !inProject(project)) return;
    items = r.schedules.filter((t) => inProject(t.projectId));
    activity = r.activity ?? {};
    loadError = "";
  } catch {
    if (epoch !== loadEpoch || !inProject(project)) return;
    items = []; activity = {}; loadError = "Could not load schedules. Check your connection.";
  }
  rerender();
  if (focusOnLoad && state.view === "schedules") {
    document.querySelector<HTMLElement>(focusOnLoad)?.focus();
    focusOnLoad = "";
  }
}

const actionPath = (id: string) => `/api/schedules/${encodeURIComponent(id)}/action`;

async function pollTimer(task: SavedTask, owner: string): Promise<void> {
  if (owners.get(task.id) !== owner) return;
  try {
    const r = await post<ActionReply>(actionPath(task.id), { action: "poll", owner });
    if (owners.get(task.id) !== owner) return;
    if (r.run) {
      toast(`Started "${task.name}" in ${task.worktree || "main"}. Open History for the result.`);
      void loadThreads();
    }
    if (r.timer) {
      const untilNext = new Date(r.timer.nextRunAt).getTime() - Date.now();
      window.setTimeout(() => void pollTimer(task, owner), Math.min(15000, Math.max(1000, untilNext)));
    } else {
      owners.delete(task.id);
      toast(`"${task.name}" reached its run limit. The timer stopped.`);
    }
    if (state.view === "schedules" && inProject(task.projectId)) void load();
  } catch (error) {
    if (owners.get(task.id) !== owner) return;
    owners.delete(task.id);
    toast(`Timer stopped for "${task.name}". ${(error as Error).message}`, true);
    if (state.view === "schedules") void load();
  }
}

async function launch(task: SavedTask, timer: boolean): Promise<void> {
  const { projectId, worktree, model, shield } = state;
  if (!inProject(task.projectId) || state.demo || pending.has(task.id)) return;
  const current = () => state.view === "schedules" && state.projectId === projectId && state.worktree === worktree;
  const selected = timer && !/^(local|ollama):.+/i.test(model)
    ? await askText("Local model for this timer", "local:model or ollama:model", { okLabel: "Review timer" })
    : model;
  if (!selected || !current()) return;
  if (timer && !/^(local|ollama):.+/i.test(selected)) { toast("Use a local model such as local:model.", true); return; }
  const scope = `${activeProject()?.name ?? "General chat"} · ${task.worktree || "main"} · ${selected} · ${timer ? "Plan" : shield}`;
  const detail = timer
    ? `${frequency(task)}, up to ${task.maxIterations} times. Closing or reloading this window stops future runs. A run already started can finish.`
    : "Runs once in a new chat. Your selected provider may charge for usage.";
  if (!await confirmBox(`${timer ? "Start timer for" : "Run"} "${task.name}"?`, `${scope}. ${task.prompt} ${detail}`, timer ? "Start timer" : "Run now") || !current()) return;
  pending.add(task.id); rerender();
  try {
    const r = await post<ActionReply>(actionPath(task.id), {
      action: timer ? "start" : "run", expected: task, model: selected, shield, confirmed: true,
    });
    if (timer && r.owner && r.timer) {
      owners.set(task.id, r.owner);
      const owner = r.owner;
      window.setTimeout(() => void pollTimer(task, owner), 1000);
      toast(`Timer started. Next run ${new Date(r.timer.nextRunAt).toLocaleString()}.`);
    } else if (!timer && r.run?.threadId) {
      await loadThreads();
      if (current() && state.threads.some((t) => t.id === r.run?.threadId && inProject(t.projectId))) await openThread(r.run.threadId);
    } else {
      toast("Could not confirm the task. Check History before retrying.", true);
    }
  } catch (error) { toast((error as Error).message, true); }
  finally {
    pending.delete(task.id);
    if (state.view === "schedules") await load();
  }
}

export function revealStarter(id: string): boolean {
  const card = STARTERS.find((t) => t.id === id || t.name === id);
  if (!card) return false;
  applyTemplate(card);
  drawerMode = "schedule";
  drawerOpen = true;
  state.view = "schedules";
  emit("nav");
  $<HTMLInputElement>("#sch-name")?.focus({ preventScroll: true });
  return true;
}

export function openScheduleSection(section?: string, data?: SavedTask): void {
  if (section === "create") {
    editingId = null;
    drawerMode = "schedule";
    drawerOpen = true;
    rerender();
  } else if (section === "loop") {
    editingId = null;
    drawerMode = "loop";
    drawerOpen = true;
    rerender();
  }
  if (section === "resume" && data?.id) { void launch(data, true); return; }
  const field = section === "create" ? "#sch-name" : section === "loop" ? "#loop-int"
    : data?.id ? '[data-act="sch-toggle"][data-id="' + CSS.escape(data.id) + '"]' : '[data-act="sch-new"]';
  const target = document.querySelector<HTMLElement>(field);
  focusOnLoad = target ? "" : field;
  target?.focus();
}

export function initSchedules(): void {
  on("nav", () => {
    focusOnLoad = "";
    if (state.view === "schedules") void load();
    else drawerOpen = false;
  });
  on("project-reset", () => {
    items = []; activity = {}; loadError = ""; ++loadEpoch;
    loopTaskDraft = ""; loopInterval = "5m"; draft.tz = "";
    editingId = null; drawerOpen = false;
    applyTemplate(STARTERS[0]);
  });
  window.addEventListener("pagehide", () => {
    for (const [id, owner] of owners) {
      void fetch(actionPath(id), { method: "POST", keepalive: true, headers: { "Content-Type": "application/json" }, body: JSON.stringify({ action: "stop", owner }) }).catch(() => {});
    }
    owners.clear();
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && state.view === "schedules" && drawerOpen && !document.querySelector(".overlay-bg, dialog[open]")) {
      e.preventDefault();
      drawerOpen = false;
      editingId = null;
      rerender();
      document.querySelector<HTMLElement>('[data-act="sch-new"]')?.focus({ preventScroll: true });
    }
  });

  acts["sch-retry"] = load;
  acts["sch-filter"] = (b) => {
    const f = b.dataset.filter as ListFilter;
    if (f === "all" || f === "active" || f === "paused") {
      listFilter = f;
      rerender();
    }
  };
  acts["sch-result"] = async (b) => {
    const id = b.dataset.id;
    await loadThreads();
    if (state.view !== "schedules") return;
    if (id && state.threads.some((t) => t.id === id && !t.archived && inProject(t.projectId))) await openThread(id);
    else toast("This chat is no longer available in this project.", true);
  };
  acts["sch-new"] = () => {
    editingId = null;
    drawerMode = "schedule";
    drawerOpen = true;
    rerender();
    $<HTMLInputElement>("#sch-name")?.focus({ preventScroll: true });
  };
  acts["sch-edit"] = (b) => {
    const task = items.find((x) => x.id === b.dataset.id);
    if (!task) return;
    loadTaskIntoDraft(task);
    drawerOpen = true;
    rerender();
    $<HTMLInputElement>("#sch-name")?.focus({ preventScroll: true });
  };
  acts["sch-close"] = () => {
    drawerOpen = false;
    editingId = null;
    rerender();
  };
  acts["sch-close-bg"] = (_b, ev) => {
    if ((ev.target as HTMLElement)?.id === "sch-drawer-bg") {
      drawerOpen = false;
      editingId = null;
      rerender();
    }
  };
  acts["sch-drawer-mode"] = (b) => {
    syncDraftFromInputs();
    drawerMode = b.dataset.mode === "loop" ? "loop" : "schedule";
    rerender();
  };
  acts["sch-tpl"] = (b) => {
    const tpl = STARTERS.find((t) => t.id === b.dataset.tpl);
    if (!tpl) return;
    applyTemplate(tpl);
    drawerMode = "schedule";
    drawerOpen = true;
    rerender();
    $<HTMLInputElement>("#sch-name")?.focus();
  };
  acts["sch-freq"] = (b) => {
    syncDraftFromInputs();
    const f = b.dataset.freq as Freq;
    draft.freq = f;
    draft.templateId = "";
    if (f === "weekdays") draft.days = [1, 2, 3, 4, 5];
    else if (f === "daily") draft.days = [0, 1, 2, 3, 4, 5, 6];
    else if (f === "weekly" && (!draft.days.length || draft.days.length === 7)) draft.days = [1];
    draft.cron = buildCron();
    rerender();
  };
  acts["sch-day"] = (b) => {
    syncDraftFromInputs();
    const day = Number(b.dataset.day);
    const cur = new Set(activeDaysForUi());
    if (cur.has(day)) {
      if (cur.size > 1) cur.delete(day);
    } else {
      cur.add(day);
    }
    draft.days = [...cur];
    draft.freq = cur.size === 7 ? "daily" : [...cur].sort((a, b2) => a - b2).join(",") === "1,2,3,4,5" ? "weekdays" : "weekly";
    draft.templateId = "";
    draft.cron = buildCron();
    rerender();
  };
  acts["sch-create"] = async () => {
    syncDraftFromInputs();
    const name = ($<HTMLInputElement>("#sch-name")?.value ?? draft.name).trim();
    const cron = ($<HTMLInputElement>("#sch-cron")?.value ?? draft.cron).trim();
    const defaultTz = (effectiveByKey("cronTz") as string) || "UTC";
    const tz = ($<HTMLInputElement>("#sch-tz")?.value ?? draft.tz ?? defaultTz).trim() || "UTC";
    const prompt = ($<HTMLTextAreaElement>("#sch-prompt")?.value ?? draft.prompt).trim();
    const maxIter = Number($<HTMLInputElement>("#sch-max")?.value ?? draft.maxIterations);
    if (!Number.isInteger(maxIter) || maxIter < 1 || maxIter > 100) { toast("Choose a run limit from 1 to 100.", true); return; }
    if (missingWorktree()) { toast("Choose an available worktree first.", true); return; }
    if (!name || !cron || !prompt) { toast("Add a name, schedule time, and task description.", true); return; }
    if (cron.split(/\s+/).length !== 5) { toast("Custom schedule needs 5 parts, like 0 9 * * 1-5.", true); return; }
    const projectId = state.projectId ?? "default";
    const worktree = state.worktree || "main";
    try {
      if (editingId) {
        await patch(`/api/schedules/${editingId}`, { name, cron, cronTz: tz, prompt, maxIterations: maxIter });
        if (!inProject(projectId) || state.worktree !== worktree) return;
        editingId = null;
        drawerOpen = false;
        toast("Routine updated.");
      } else {
        await post("/api/schedules", { projectId, worktree, name, cron, cronTz: tz, prompt, enabled: false, maxIterations: maxIter });
        if (!inProject(projectId) || state.worktree !== worktree) return;
        drawerOpen = false;
        toast("Routine saved. Start its timer or run it once whenever you're ready.");
      }
      await load();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Schedules need the local engine, which is not running." : (e as Error).message, true);
    }
  };
  acts["sch-run"] = async (b) => {
    const task = items.find((x) => x.id === b.dataset.id);
    if (task) await launch(task, false);
  };
  acts["sch-toggle"] = async (b) => {
    const task = items.find((x) => x.id === b.dataset.id);
    if (!task || !inProject(task.projectId)) return;
    if (!activity[task.id]?.timer) return launch(task, true);
    owners.delete(task.id);
    try {
      await patch(`/api/schedules/${task.id}`, { enabled: false });
      toast("Timer paused. A run already started can finish.");
    } catch (error) { toast((error as Error).message, true); }
    await load();
  };
  acts["sch-del"] = async (b) => {
    const task = items.find((x) => x.id === b.dataset.id);
    if (!task || !inProject(task.projectId)) return;
    if (!await confirmBox(`Delete "${task.name}"?`, `This removes the saved routine for ${task.worktree || "main"}. Existing chats stay available.`, "Delete")) return;
    if (!inProject(task.projectId)) return;
    try {
      await del(`/api/schedules/${task.id}`);
      owners.delete(task.id); await load();
    } catch (e) { toast((e as Error).message, true); }
  };
  acts["loop-preset"] = (b) => {
    loopTaskDraft = $<HTMLInputElement>("#loop-task")?.value ?? loopTaskDraft;
    loopInterval = b.dataset.val || "5m";
    rerender();
  };
  acts["loop-add"] = async () => {
    const i = ($<HTMLInputElement>("#loop-int")?.value ?? loopInterval).trim();
    const t = ($<HTMLInputElement>("#loop-task")?.value ?? "").trim();
    loopInterval = i || loopInterval;
    loopTaskDraft = t;
    if (!i || !t) { toast("Pick how often to repeat and describe what to check.", true); return; }
    if (missingWorktree()) { toast("Choose an available worktree first.", true); return; }
    const { projectId, worktree } = state;
    try {
      const r = await post<any>("/api/commands/execute", {
        input: `/loop ${i} ${t}`,
        projectId: state.projectId ?? "",
        threadId: state.threadId ?? null,
        worktree: state.worktree || "main",
      });
      if (!r?.ok || !r?.data?.id || r.data.enabled !== false) {
        toast("Could not confirm a paused task. Check your saved routines before retrying.", true);
        return;
      }
      if (projectId !== state.projectId || worktree !== state.worktree) return;
      if (loopTaskDraft === t) loopTaskDraft = "";
      drawerOpen = false;
      toast(r.message);
      await load();
    } catch (e) {
      toast(
        e instanceof ApiError && e.status === 0
          ? "Repeaters need the local engine, which is not running."
          : (e as Error).message,
        true
      );
    }
  };

  document.addEventListener("change", (e) => {
    if (state.view !== "schedules") return;
    const t = e.target as HTMLSelectElement | HTMLInputElement;
    if (t.id === "sch-hour") {
      syncDraftFromInputs();
      draft.hour = Number(t.value) || 0;
      draft.templateId = "";
      draft.cron = buildCron();
      rerender();
    } else if (t.id === "sch-min") {
      syncDraftFromInputs();
      draft.minute = Number(t.value) || 0;
      draft.templateId = "";
      draft.cron = buildCron();
      rerender();
    }
  });
  document.addEventListener("input", (e) => {
    if (state.view !== "schedules") return;
    const t = e.target as HTMLInputElement;
    if (t.id === "sch-name") draft.name = t.value;
    else if (t.id === "sch-prompt") draft.prompt = t.value;
    else if (t.id === "sch-max" && Number.isInteger(Number(t.value))) draft.maxIterations = Number(t.value);
    else if (t.id === "sch-cron") {
      draft.cron = t.value;
      const prev = document.getElementById("sch-preview");
      const tz = ($<HTMLInputElement>("#sch-tz")?.value ?? draft.tz) || (effectiveByKey("cronTz") as string) || "UTC";
      if (prev) prev.innerHTML = `<strong>${esc(cronWords(draft.cron))}</strong> (${esc(tz)})`;
    } else if (t.id === "sch-tz") {
      draft.tz = t.value;
      const prev = document.getElementById("sch-preview");
      if (prev) prev.innerHTML = `<strong>${esc(cronWords(draft.cron))}</strong> (${esc(draft.tz || "UTC")})`;
    } else if (t.id === "loop-int") {
      loopInterval = t.value;
    } else if (t.id === "loop-task") {
      loopTaskDraft = t.value;
    }
  });
}
