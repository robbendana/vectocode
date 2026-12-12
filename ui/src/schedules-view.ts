import { esc, icon, $ } from "./dom";
import { state, emit, on, persist, toast } from "./state";
import { get, post, patch, del, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import { effectiveByKey } from "./settings-store";
import { createThread, registerRun, refreshMessages, loadThreads, loadWork, selectProject } from "./data";
import { confirmBox } from "./overlays";
import type { Schedule } from "./types";

type Freq = "hourly" | "daily" | "weekdays" | "weekly";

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

let items: Schedule[] = [];
let loops: { id?: string; interval: string; task: string; at: number }[] = [];
let showForm = true;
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

function syncDraftFromInputs(): void {
  const nameEl = $<HTMLInputElement>("#sch-name");
  const promptEl = $<HTMLTextAreaElement>("#sch-prompt");
  const tzEl = $<HTMLInputElement>("#sch-tz");
  const maxEl = $<HTMLInputElement>("#sch-max");
  if (nameEl) draft.name = nameEl.value;
  if (promptEl) draft.prompt = promptEl.value;
  if (tzEl) draft.tz = tzEl.value;
  if (maxEl && Number(maxEl.value) > 0) draft.maxIterations = Number(maxEl.value);
}

function applyTemplate(tpl: StarterTemplate): void {
  draft.templateId = tpl.id;
  draft.name = tpl.name;
  draft.prompt = tpl.prompt;
  draft.freq = tpl.freq;
  draft.days = [...tpl.days];
  draft.hour = tpl.hour;
  draft.minute = tpl.minute;
  draft.cron = buildCron();
  showForm = true;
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

export function renderSchedules(page: HTMLElement): void {
  const defaultTz = (effectiveByKey("cronTz") as string) || Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  const tz = draft.tz || defaultTz;
  const activeDays = new Set(activeDaysForUi());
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
      for (const attr of ["tpl", "freq", "day", "val", "id"] as const) {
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

  const starterCards = STARTERS.map((t) => {
    const on = showForm && draft.templateId === t.id;
    return `<button type="button" class="preset-card ${on ? "on" : ""}" data-act="sch-tpl" data-tpl="${esc(t.id)}" aria-pressed="${on}">
      <div class="preset-t">${esc(t.name)}</div>
      <div class="preset-s">${esc(t.blurb)}</div>
    </button>`;
  }).join("");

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

  page.innerHTML = `<div class="page-col">
    <div class="view-sticky-head">
      <div class="view-head-row">
        <div class="page-h"><h1>Schedules</h1><p>Pick a ready-made routine or build your own timer. Every task runs in a safe copy and starts paused.</p></div>
        <div class="btn-row"><span class="sched-meta">${esc(tz)}</span><button class="btn-cta btn-sm" data-act="sch-new">${showForm ? "Hide builder" : "New schedule"}</button></div>
      </div>
    </div>

    <div>
      <div class="set-group-title">One-click starter templates</div>
      <div class="preset-grid">${starterCards}</div>
    </div>

    ${showForm ? `<div class="hline-card">
      <div class="hrow stack">
        <div class="sched-builder" data-testid="schedule-builder">
          <div class="form-grid">
            <div class="field-grp full"><label class="field-lbl" for="sch-name">Routine name</label><input class="field" id="sch-name" placeholder="Morning project briefing" aria-label="Schedule name" value="${esc(draft.name)}"></div>
            <div class="field-grp full"><label class="field-lbl" for="sch-prompt">What should VectoCode do?</label><textarea class="field" id="sch-prompt" rows="3" placeholder="Describe the check or summary you want..." aria-label="Task" style="font-family:var(--font);font-size:13px">${esc(draft.prompt)}</textarea></div>
          </div>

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
              <span class="s" id="sch-preview" data-testid="schedule-preview">Runs <strong>${esc(cronWords(draft.cron))}</strong> (${esc(tz)})</span>
            </div>
          </div>

          <details class="adv-fold">
            <summary>Advanced: custom schedule expression</summary>
            <div class="form-grid" style="margin-top:8px">
              <div class="field-grp"><label class="field-lbl" for="sch-cron">Cron expression</label><input class="field mono" id="sch-cron" placeholder="0 9 * * 1-5" aria-label="Cron expression" value="${esc(draft.cron)}"></div>
              <div class="field-grp"><label class="field-lbl" for="sch-tz">Time zone</label><input class="field mono" id="sch-tz" aria-label="Time zone" value="${esc(tz)}"></div>
              <div class="field-grp"><label class="field-lbl" for="sch-max">Run limit</label><input class="field" id="sch-max" type="number" min="1" value="${esc(draft.maxIterations)}" aria-label="Run limit" title="Run limit"></div>
            </div>
          </details>

          <div class="btn-row"><button class="btn-cta btn-sm" data-act="sch-create">Save schedule (starts paused)</button></div>
        </div>
      </div>
    </div>` : ""}

    <div>
      <div class="set-group-title"><span>Saved schedules</span>${items.length ? `<span class="mono" style="opacity:.7"> · ${items.length}</span>` : ""}</div>
      <div class="hline-card">${items.map((s) => `<div class="sched-row">
        <div class="sched-main">
          <div class="sched-title-row"><span class="dot6 ${s.enabled ? "green" : "dim"}" aria-hidden="true"></span><span class="ell" style="font-weight:500">${esc(s.name)}</span><span class="badge ${s.enabled ? "green" : "dim"}">${s.enabled ? "Active" : "Paused"}</span></div>
          <div class="sched-meta" title="Schedule expression: ${esc(s.cron)}">${esc(cronWords(s.cron))} · ${esc(s.cronTz)}</div>
          <div class="wc-s ell">${esc(s.prompt)}</div>
        </div>
        <div class="btn-row">
          <button type="button" class="btn-sec btn-sm" data-act="sch-run" data-id="${esc(s.id)}">Run now</button>
          <button type="button" class="btn-sec btn-sm" data-act="sch-toggle" data-id="${esc(s.id)}" aria-pressed="${s.enabled}">${s.enabled ? "Pause" : "Resume"}</button>
          <button type="button" class="x-btn" data-act="sch-del" data-id="${esc(s.id)}" aria-label="Delete ${esc(s.name)}" title="Delete">${icon("trash", 13)}</button>
        </div></div>`).join("") || '<div class="sched-row"><div class="wc-s">No saved schedules yet. Pick a starter template above to create one in seconds.</div></div>'}</div>
    </div>

    <div>
      <div class="set-group-title">Quick repeaters (while VectoCode is open)</div>
      <div class="hline-card"><div class="hrow stack">
        <div class="chip-row">${loopChips}</div>
        <div class="btn-row" style="width:100%">
          <input class="field mono" id="loop-int" placeholder="5m" aria-label="Interval" value="${esc(loopInterval)}" style="width:84px">
          <input class="field" id="loop-task" placeholder="What should it check each time?" aria-label="Loop task" value="${esc(loopTaskDraft)}" style="flex:1;min-width:160px">
          <button class="btn-sec btn-sm" data-act="loop-add">Start repeater</button>
        </div>
      </div>
      ${loops.map((l) => `<div class="sched-row"><div class="sched-title-row">${icon("clock", 13)}<span class="mono">Every ${esc(l.interval)}</span><span class="ell">${esc(l.task)}</span></div><span class="badge blue">Running</span></div>`).join("")}</div>
    </div>
  </div>`;
  Array.from(page.querySelectorAll<HTMLDetailsElement>("details.adv-fold")).forEach((f, idx) => {
    if (openFolds[idx]) f.open = true;
  });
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

async function load(): Promise<void> {
  const r = await tryGet<{ schedules: Schedule[] }>(`/api/schedules${q({ project_id: state.projectId })}`, { schedules: [] });
  items = r.schedules; rerender();
}
function rerender(): void { const p = document.getElementById("page"); if (p && state.view === "schedules") renderSchedules(p); }

function scheduleProjectId(s: Schedule): string | null {
  const raw = ((s as Schedule & { projectId?: string | null }).projectId ?? "").trim();
  if (!raw || raw === "default" || (raw === "global" && !state.projects.some((p) => p.id === raw))) {
    return null;
  }
  return raw;
}

async function runScheduleNow(s: Schedule): Promise<void> {
  try {
    const targetProjectId = scheduleProjectId(s);
    const targetWorktree = (s.worktree || "").trim() || "main";
    if (state.projectId !== targetProjectId) {
      await selectProject(targetProjectId);
    }
    state.worktree = targetWorktree;
    persist();
    const thr = await createThread(s.name);
    if (!thr) return;
    state.threadId = thr.id;
    state.messages = [{ id: "local-" + Date.now(), role: "user", kind: "chat", content: s.prompt, createdAt: new Date().toISOString() }];
    state.notes = [];
    state.steers = [];
    state.runs = [];
    state.view = "chat";
    state.busy = true;
    emit("nav", "threads", "thread", "composer");
    toast(`Running "${s.name}" now...`);
    const r = await post<any>(`/api/threads/${thr.id}/runs`, { content: s.prompt, gear: state.gear, model: state.model });
    if (r?.run) {
      state.runExpanded[r.run.id] = r.run.status === "running";
      registerRun({ ...r.run, toolEvents: r.run.toolEvents ?? [], workerEvents: r.run.workerEvents ?? [], outputText: r.run.outputText ?? "" });
    }
    if (!r?.run || r.run.status !== "running") {
      state.busy = false;
      await refreshMessages();
      await loadThreads();
      void loadWork();
    }
  } catch (e) {
    state.busy = false;
    emit("thread", "composer");
    toast(e instanceof ApiError && e.status === 0 ? "Starting a task needs the local engine." : (e as Error).message, true);
  }
}

export function initSchedules(): void {
  on("nav", () => { if (state.view === "schedules") void load(); });
  acts["sch-new"] = () => {
    syncDraftFromInputs();
    showForm = !showForm;
    rerender();
  };
  acts["sch-tpl"] = (b) => {
    const tpl = STARTERS.find((t) => t.id === b.dataset.tpl);
    if (!tpl) return;
    applyTemplate(tpl);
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
    let cur = new Set(activeDaysForUi());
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
    const maxIter = Number($<HTMLInputElement>("#sch-max")?.value ?? draft.maxIterations) || 10;
    if (!name || !cron || !prompt) { toast("Add a name, schedule time, and task description.", true); return; }
    if (cron.split(/\s+/).length !== 5) { toast("Custom schedule needs 5 parts, like 0 9 * * 1-5.", true); return; }
    const projectId = state.projectId && state.projectId !== "default" ? state.projectId : "";
    try {
      await post("/api/schedules", { projectId, name, cron, cronTz: tz, prompt, enabled: false, maxIterations: maxIter });
      showForm = false;
      toast("Schedule saved (paused). Click Resume whenever you want it active.");
      await load();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Schedules need the local engine, which is not running." : (e as Error).message, true);
    }
  };
  acts["sch-run"] = async (b) => {
    const s = items.find((x) => x.id === b.dataset.id);
    if (!s) return;
    await runScheduleNow(s);
  };
  acts["sch-toggle"] = async (b) => {
    const cur = items.find((x) => x.id === b.dataset.id);
    const nextEnabled = cur ? !cur.enabled : b.getAttribute("aria-pressed") !== "true";
    try {
      await patch(`/api/schedules/${b.dataset.id}`, { enabled: nextEnabled });
      toast(nextEnabled ? "Schedule resumed." : "Schedule paused.");
      await load();
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  acts["sch-del"] = async (b) => {
    if (!(await confirmBox("Delete schedule?", "It will stop and be removed.", "Delete"))) return;
    try { await del(`/api/schedules/${b.dataset.id}`); await load(); }
    catch (e) { toast((e as Error).message, true); }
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
    try {
      const r = await post<any>("/api/commands/execute", {
        input: `/loop ${i} ${t}`,
        projectId: state.projectId ?? "",
        threadId: state.threadId ?? null,
        worktree: state.worktree || "main",
      });
      if (r?.ok === false) {
        toast(r.message || "Could not start repeater.", true);
        return;
      }
      const created = r?.data;
      loops.push({
        id: typeof created?.id === "string" ? created.id : undefined,
        interval: i,
        task: t,
        at: Date.now(),
      });
      loopTaskDraft = "";
      toast(r?.message || `Started repeater every ${i}.`);
      rerender();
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
    if (t.id === "sch-cron") {
      draft.cron = t.value;
      const prev = document.getElementById("sch-preview");
      const tz = ($<HTMLInputElement>("#sch-tz")?.value ?? draft.tz) || (effectiveByKey("cronTz") as string) || "UTC";
      if (prev) prev.innerHTML = `Runs <strong>${esc(cronWords(draft.cron))}</strong> (${esc(tz)})`;
    } else if (t.id === "sch-tz") {
      draft.tz = t.value;
      const prev = document.getElementById("sch-preview");
      if (prev) prev.innerHTML = `Runs <strong>${esc(cronWords(draft.cron))}</strong> (${esc(draft.tz || "UTC")})`;
    } else if (t.id === "loop-int") {
      loopInterval = t.value;
    } else if (t.id === "loop-task") {
      loopTaskDraft = t.value;
    }
  });
  void get;
}
