import { spokenField } from "./field-mic";
import { esc, icon } from "./dom";
import { connectedModelOptions, isFlagshipChoice, type FleetState } from "./fleet";
import {
  compactMap,
  MAX_TEAM_SIZE,
  modelOf,
  modelText,
  needsHelp,
  roleGroups,
  statusOf,
  workerIcon,
  workerPicker,
  type ModelRef,
  type Worker,
} from "./fleet-map";
import { fleetStageHtml, type FleetStageData } from "./fleet-stage";
import { getLang, translated as tr } from "./i18n";
import { literal, modeFor, modeOptions, shieldLabel } from "./modes";
import { activeProject, activeThread, state } from "./state";

const checked = (v: boolean) => (v ? "checked" : "");
const disabled = (v: boolean) => (v ? "disabled" : "");
const shield = (id: string) => `<span class="vc-mode-shield" title="${esc(id)}">${icon("shield", 14)} ${esc(shieldLabel(id))}</span>`;
const project = () => literal(activeProject()?.name ?? tr("No project"));
const workLabel = () => `${project()} · ${literal(state.worktree)}`;
const backToWork = `<button type="button" class="vc-subtle" data-act="modes-close">${icon("back", 14)} <span>Work</span></button>`;

function reviewToggle(id: string, enabled: boolean) {
  return `<label class="vc-mode-review"><b>Independent review</b><input type="checkbox" role="switch" aria-label="Independent review"
      id="${id}" ${checked(enabled)}></label>`;
}

// Keep the hardware estimate separate from the user's policy and from
// the number of owners who are ready (some need reports from other owners).
export function availableSlots(f: FleetState) {
  const sys = f.hardware === undefined ? state.sys : f.hardware;
  const estimate = sys?.recommendedFleetSlots;
  const policy = f.preview?.ramCap ?? sys?.ramHeavyBuildCap;
  const free = Math.max(0, (policy ?? MAX_TEAM_SIZE) - (sys?.activeHeavyBuilds ?? 0));
  return { sys, estimate, policy, free, suggested: estimate == null ? null : Math.min(estimate, free) };
}

export function capacity(f: FleetState, requested = f.options.maxParallel, preview = false) {
  const { sys, estimate, policy, free, suggested } = availableSlots(f);
  const ready = f.workers.filter((w) => !w.dependsOn?.length && !needsHelp(w)).length;
  const initial = Math.min(requested, free, ready);
  const waiting = f.workers.length - initial;
  const text = (en: string, es: string) => (getLang() === "es" ? es : en);
  const facts = sys && suggested != null
    ? `${sys.totalRamGb} GB RAM · ${sys.availableRamGb} GB ${tr("available")} · ${sys.cpuCount} ${tr("CPU threads")}` : "";
  const advice = suggested == null ? tr("Hardware estimate unavailable")
    : suggested === 0 ? tr("Wait for more resources before starting")
    : text(`Recommended now · ${suggested} at once`, `Recomendación actual · ${suggested} a la vez`);
  const high = estimate != null && estimate > 0 && requested > estimate;
  const limit = preview && f.requestedSlots && !f.changed ? f.requestedSlots : requested;
  const capped = policy != null && limit > policy;
  const plan = preview && !f.changed && !f.preview?.blockers.length && waiting > 0
    ? initial === 0 ? text("All assignments will wait for a free slot.", "Todas las tareas esperarán un turno.")
      : text(`Up to ${initial} can start together. ${waiting} will wait for space or an earlier task.`,
        `${initial === 1 ? "Puede empezar uno" : "Pueden empezar hasta " + initial}. ${waiting} ${waiting === 1 ? "esperará" : "esperarán"} un turno o una tarea anterior.`)
    : "";
  return `<div class="fleet-advice">
    <span><b>${advice}</b>${suggested && suggested < requested && !f.edit
      ? `<button type="button" data-act="fleet-recommended" ${disabled(f.busy)}>${text(`Use ${suggested}`, `Usar ${suggested}`)}</button>` : ""}</span>
    ${facts ? `<small>${esc(facts)}</small>` : ""}
    ${estimate != null && estimate > free ? `<small>${text(`Hardware estimate · ${estimate}. Free slots · ${free}.`, `Estimación del equipo · ${estimate}. Turnos libres · ${free}.`)}</small>` : ""}
    ${high ? `<small>${tr("More agents can slow down this computer, especially with local models.")}</small>` : ""}
    ${capped ? `<small>${text(`You asked for ${limit}. Settings allow ${policy} at once.`, `Pediste ${limit}. El límite de tareas simultáneas es ${policy}.`)}</small>` : ""}
    ${plan ? `<span>${plan}</span>` : ""}</div>`;
}

function limits(f: FleetState) {
  const p = f.options;
  return `<div class="fleet-fields fleet-capacity">
    <label><span>Parallel slots</span><input type="number" id="fleet-slots" data-limit="maxParallel" min="1" max="${MAX_TEAM_SIZE}" value="${p.maxParallel}" aria-describedby="fleet-advice" required></label>
    <div id="fleet-advice">${capacity(f)}</div>
    </div>
    <details id="fleet-usage" class="vc-usage-limits" ${p.maxCalls || p.maxMinutes ? "open" : ""}>
      <summary>Usage limits</summary>
      <small>Leave blank to work without a limit.</small>
      <div class="fleet-fields">
        <label><span>Model calls</span><input type="number" id="fleet-calls" data-limit="maxCalls" min="1" max="4294967295" value="${p.maxCalls ?? ""}"></label>
        <label><span>Minutes</span><input type="number" id="fleet-minutes" data-limit="maxMinutes" min="1" max="4294967295" value="${p.maxMinutes ?? ""}"></label>
      </div>
    </details>
    <label class="vc-mode-check"><input type="checkbox" id="fleet-local" data-limit="localOnly" ${checked(p.localOnly)}> <span>Local models only</span></label>
    <label class="vc-mode-check"><input type="checkbox" id="fleet-blocker" data-limit="stopOnBlocker" ${checked(p.stopOnBlocker)}> <span>Stop on the first blocker</span></label>
    <small>${p.localOnly ? "Local endpoints can analyze text only." : "Eligible connected providers can receive project context when you start."}</small>`;
}

function displayModelName(modelId?: string | null): string {
  const raw = (modelId ?? "").trim();
  if (!raw) return tr("Automatic");
  const opt = connectedModelOptions().find((m) => m.model === raw);
  if (opt) return opt.label;
  for (const p of state.providers) {
    const item = p.modelItems?.find((m) => m.id === raw);
    if (item?.label) return item.label;
  }
  return raw;
}

function previewFlagshipModels(f: FleetState, keep?: ModelRef | null): { idx: number; m: NonNullable<FleetState["preview"]>["models"][number] }[] {
  const all = (f.preview?.models ?? []).map((m, idx) => ({ idx, m }));
  const filtered = all.filter(({ m }) =>
    (keep && m.provider === keep.provider && m.model === keep.model) || isFlagshipChoice(m.provider, m.model),
  );
  return filtered.length ? filtered : all;
}

// Wave 5.3 (#225): Zero in-chat setup cards or sticky mode pills — keep the main chat thread 100% pure conversation.
export function guidedSetupHtml(
  _f: FleetState,
  _canStart: boolean,
  _minimized: boolean,
  _entryPending = false,
): { phase: string; html: string } {
  return { phase: "none", html: "" };
}

// Legacy workPage="modes" route now points cleanly to the inline composer & chat setup.
export function modesHtml(_f: FleetState) {
  const active = modeFor(state.gear);
  return `<header class="vc-work-heading"><h2>${esc(active?.label ?? "Working mode")}</h2>${backToWork}</header>
    <div class="vc-work-block">
      <p>Choose VectoSpark (solo or paired Planner + Executor right in the model picker) or VectoFleet directly from the composer menu.</p>
      <small class="vc-mode-context">${shield(state.shield)} ${workLabel()}</small>
    </div>
    <footer class="vc-work-footer">
      <small>${esc(active?.label ?? "VectoSpark")}</small>
      <button type="button" class="btn-cta" data-act="modes-compose"><span>Return to chat</span> ${icon("arrowr", 15)}</button>
    </footer>`;
}

function modelMenu(f: FleetState, pin?: ModelRef | null, review = false) {
  const models = f.preview?.models ?? [];
  const visible = previewFlagshipModels(f, pin);
  const selected = models.findIndex((m) => m.provider === pin?.provider && m.model === pin?.model);
  return `<label class="vc-form-field"><span>${review ? "Review model" : "Assigned model"}</span>
    <select ${review ? 'id="fleet-reviewer"' : 'id="fleet-model" data-assignment="pin"'}>
    <option value="" ${!pin ? "selected" : ""}>Automatic</option>
    ${pin && selected < 0 ? `<option value="missing" disabled selected>${esc(displayModelName(pin.model))} · ${tr("Unavailable")}</option>` : ""}
    ${visible.map(({ idx, m }) => `<option value="${idx}" ${selected === idx ? "selected" : ""} title="${esc(m.reason)}">${esc(displayModelName(m.model))}${m.eligible ? "" : " · " + tr("Unavailable")}</option>`).join("")}</select></label>`;
}

function editor(f: FleetState) {
  const w = f.edit!;
  const input = (id: string, label: string, value: string, n: number, required = true) => `<label class="vc-form-field"><span>${label}</span>
    <input id="fleet-${id}" data-assignment="${id}" value="${esc(value)}" maxlength="${n}" ${required ? "required" : ""}></label>`;
  const others = f.workers.filter((m) => m.id !== w.id);
  return `<div id="fleet-form" role="group" aria-label="Edit assignment">
    <div class="fleet-fields">${input("name", "Owner", w.name, 100)}${input("role", "Role", w.role, 100)}</div>
    ${spokenField("Assignment", `<textarea rows="2" required id="fleet-task" data-assignment="task" maxlength="8000">${esc(w.task)}</textarea>`, { id: "fleet-task" })}
    <div class="fleet-fields">${input("folder", "File or folder", w.folder, 512)}${modelMenu(f, w.pin)}</div>
    ${input("check", "Acceptance check", w.check, 2000)}
    <label class="vc-mode-check"><input type="checkbox" id="fleet-read-only" data-assignment="readOnly" ${checked(w.readOnly)} ${disabled(state.shield === "Plan")}> <span>Read only</span></label>
    ${input("tools", "Required tools, separated by commas", (w.requiredTools ?? []).join(", "), 3200, false)}
    ${others.length ? `<fieldset><legend>Wait for</legend>${others.map((other) =>
      `<label class="vc-mode-check"><input type="checkbox" data-assignment="dependency" value="${esc(other.id)}" ${checked(w.dependsOn?.includes(other.id))}> ${literal(other.name)} · ${literal(other.folder)}</label>`).join("")}</fieldset>` : ""}
    <small>A pinned model stays assigned. If it cannot run, the team waits.</small>
    <div class="vc-work-buttons"><button type="button" class="vc-subtle" data-act="fleet-cancel-edit">Cancel</button><button type="button" class="btn-cta" data-act="fleet-save">Save assignment</button></div></div>`;
}

function details(f: FleetState, w?: Worker) {
  if (f.edit) return `<section class="fleet-detail"><h3>${f.workers.some((worker) => worker.id === f.edit!.id) ? "Edit assignment" : "Add assignment"}</h3>${editor(f)}</section>`;
  if (!w) return "";
  const group = roleGroups(f.workers)?.find((g) => g.members.includes(w))?.members ?? [];
  const large = compactMap(f.workers);
  const agentLabels = large && f.panel === "graph" ? workerPicker(f.workers, w.id) : !large && group.length > 1 ? `<div class="vc-segments">${group.map((other) =>
    `<button type="button" data-act="fleet-member" data-id="${esc(other.id)}" aria-pressed="${other === w}">${literal(other.name)} · ${esc(statusOf(other))}</button>`).join("")}</div>` : "";
  const previous = (w.dependsOn ?? []).map((id) => f.workers.find((m) => m.id === id)?.name ?? id);
  const next = large ? f.workers.filter((m) => m.dependsOn.includes(w.id)) : [];
  const related = (names: string[], label: string) => !names.length ? "" : names.length <= 3
    ? `<p><b>${tr(label)}</b> · ${literal(names.join(", "))}</p>`
    : `<details id="related-${esc(w.id)}-${label === "Wait for" ? "before" : "after"}"><summary>${tr(label)} · ${names.length}</summary><p>${literal(names.join(", "))}</p></details>`;
  const model = w.pin ?? modelOf(w);
  const row = (label: string, value?: string) => (value ? `<div><dt>${label}</dt><dd>${literal(value)}</dd></div>` : "");
  return `<section class="fleet-detail">
    <header class="vc-work-heading"><h3>${literal(w.role)}</h3><small>${large && f.panel === "graph" ? esc(elapsed(f, w).replace(/^ · /, "")) : literal(w.name) + elapsed(f, w)}</small>
      ${f.runId ? "" : `<button type="button" class="vc-subtle" data-act="fleet-edit" ${disabled(f.busy)}>${icon("edit", 14)} <span>Edit assignment</span></button>`}</header>
    ${agentLabels}
    <div class="fleet-scope">
    <div><p class="fleet-task">${literal(w.task)}</p>
      <p>${literal(w.summary || w.reason || tr("Recheck to see eligible models."))}</p>
      ${w.check ? `<p><b>Acceptance check</b> · ${literal(w.check)}</p>` : ""}
      ${!w.received?.length ? related(previous, "Wait for") : ""}
      ${related(next.map((m) => m.name), "Next assignments")}
      ${(w.received?.length ?? 0) > 3 ? `<details class="fleet-reports" id="reports-${esc(w.id)}"><summary>${tr("Reports received")} · ${w.received!.length}</summary>` : ""}
      ${w.received?.map((id) => f.workers.find((a) => a.id === id)).filter(Boolean).map((from) =>
        `<details id="received-${esc(w.id)}-${esc(from!.id)}"><summary>${tr("Report from")} ${literal(from!.role)}${from!.role !== from!.name ? " · " + literal(from!.name) : ""}</summary><p>${literal(Array.from(from!.summary || "").slice(0, 1600).join(""))}</p></details>`).join("") || ""}
      ${(w.received?.length ?? 0) > 3 ? "</details>" : ""}
      <div class="vc-work-buttons">
      ${f.runId ? f.run?.status === "running" && ["running", "queued"].includes(w.status ?? "")
        ? `<button type="button" class="btn-danger" data-act="fleet-stop" data-id="${esc(w.id)}" ${disabled(f.busy || !!f.message)}>${icon("x", 14)} <span>Stop assignment</span></button>` : ""
        : `<button type="button" class="vc-subtle" data-act="fleet-add" ${disabled(f.busy || f.workers.length >= MAX_TEAM_SIZE)}>${icon("plus", 15)} <span>Add assignment</span></button>
        ${f.workers.length > 1 ? `<button type="button" class="btn-danger" data-act="fleet-remove" ${disabled(f.busy)}>${icon("trash", 14)} <span>Remove</span></button>` : ""}`}</div>
    </div>
    <dl>${row(w.pin ? "Pinned model" : "Assigned model", modelText(model))}
      ${row("Scope", [w.folder, tr(w.readOnly ? "Read only" : "May edit")].join(" · "))}
      ${row("Usage", w.cost)}${row("Worktree", w.worktree)}
      ${row("Required tools", w.requiredTools?.join(", "))}${row("Allowed tools", w.tools?.join(", "))}</dl>
    </div></section>`;
}

function duration(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  const pad = (n: number) => String(n).padStart(2, "0");
  return (seconds >= 3600 ? Math.floor(seconds / 3600) + ":" : "") + pad(Math.floor(seconds / 60) % 60) + ":" + pad(seconds % 60);
}

function elapsed(f: FleetState, w: Worker) {
  const log = f.run?.board?.filter((e) => e.workerId === w.id);
  const start = log?.find((e) => e.status === "running")?.at;
  const end = log?.find((e) => e.status !== "running" && e.status !== "tool")?.at ?? f.run?.observedAtMs;
  return start && end ? " · " + duration(end - start) : "";
}

function modelDetails(f: FleetState) {
  const p = f.preview;
  if (!p) return "";
  return `<details id="fleet-eligibility" class="vc-work-block"><summary>Models and eligibility</summary>
    <p>Eligibility also depends on each assignment’s scope and required tools.</p>
    ${p.models.map((m) => `<div class="fleet-model"><b>${literal(modelText(m))}</b><span class="${!m.eligible ? "fleet-warning" : ""}">${m.eligible ? "Eligible" : "Unavailable"}</span>
      <small>${literal(m.reason)} · ${literal(m.cost)}</small></div>`).join("") || "<p>No eligible models were returned.</p>"}</details>
    <details class="vc-work-block" id="fleet-limits"><summary>Limits and review</summary>
      ${limits(f)}${reviewToggle("fleet-review", f.review)}
      ${f.review ? modelMenu(f, f.reviewer, true) : ""}
    </details>`;
}

export function fleetHtml(f: FleetState, canStart: boolean) {
  const run = f.run;
  const p = run ?? f.preview;
  const workers = f.workers;
  const w = workers.find((x) => x.id === f.selected) ?? workers[0];
  const lim = run ?? f.options;
  const isRun = !!f.runId;
  const noState = isRun ? !run : !p;

  const stageData: FleetStageData = {
    goal: f.goal,
    title: activeThread()?.title,
    status: run?.status ?? (f.preview?.ready ? "ready" : "draft"),
    workers,
    selected: f.selected || w?.id || "",
    board: run?.board,
    startedAtMs: run?.startedAtMs,
    observedAtMs: run?.observedAtMs,
    maxParallel: lim.maxParallel,
    maxMinutes: lim.maxMinutes,
    maxCalls: lim.maxCalls,
    integrationWorktree: p?.integrationWorktree,
    integrationStatus: run?.integrationStatus,
    integrationSummary: run?.integrationSummary,
    summary: run?.summary,
    goalLead: p?.goalLead ?? null,
    isRun,
    activityFor: f.activityFor,
    boardQuery: f.boardQuery,
    lastSeenSeq: f.lastSeenSeq,
    elapsed: (worker) => elapsed(f, worker).replace(/^ · /, ""),
  };

  const tabMeta = lim.maxMinutes ? `<small>${icon("clock", 14)} ${lim.maxMinutes} ${tr("min limit")}</small>` : "";

  return `<header class="vc-work-heading"><h2>VectoFleet</h2><small class="ell">${literal(activeThread()?.title)}</small>
    ${isRun ? `<button type="button" class="vc-subtle" data-act="fleet-refresh" aria-label="Refresh team status">${icon("refresh", 15)}</button>
        ${run?.status === "running" ? `<button type="button" class="btn-danger" data-act="fleet-stop" ${disabled(f.busy || !!f.message)}>${icon("x", 14)} <span>Stop all</span></button>` : ""}${backToWork}`
      : `${backToWork}`}</header>
    ${p?.goalLead ? `<small>${tr("After the team finishes")} · ${literal(modelText(p.goalLead))} · ${tr("Combined copy")} · ${literal(p.goalChecks?.join(" · "))}</small>` : ""}
    ${f.message ? `<p class="vc-work-error" role="alert">${esc(tr(f.message))}</p>` : ""}
    ${noState ? `<div class="vc-work-block fleet-request">
      ${f.busy || (isRun && !f.message) ? `<p>Checking the team…</p>` : `
      <p>Start a VectoFleet conversation in chat, or configure a custom team goal here.</p>
      ${spokenField("Team goal", `<textarea id="fleet-goal" rows="3" maxlength="16000" placeholder="${esc(tr("What should the team work on?"))}">${esc(f.draftGoal ?? "")}</textarea>`, { id: "fleet-goal" })}
      <details id="fleet-setup" class="vc-work-block">
        <summary>${esc(tr("Options"))}</summary>
        ${limits(f)}
        ${reviewToggle("mode-review", modeOptions().independentReview)}
        ${modeOptions().independentReview ? `<small>Independent review uses one additional model call.</small>` : ""}
      </details>
      <div class="vc-work-buttons">
        <button type="button" class="btn-sec" data-act="modes-compose">Return to chat</button>
        <button type="button" class="btn-cta" data-act="fleet-preview" ${disabled(f.busy || state.demo)}><span>${esc(tr(f.busy ? "Preparing team…" : "Review team"))}</span> ${icon("arrowr", 14)}</button>
      </div>`}</div>` : `
    ${!isRun && !f.edit ? capacity(f, f.options.maxParallel, true) : ""}
    ${fleetStageHtml(stageData, {
      tab: f.panel,
      disabled: !!f.edit,
      showTabs: true,
      tabAction: "fleet-view",
      memberAction: "fleet-member",
      stopAction: "fleet-stop",
      tabMetaHtml: tabMeta,
      expanded: state.rpExpanded,
      showExpand: true,
    })}
    ${details(f, w)}
    ${f.edit ? "" : `<details id="fleet-run-facts" class="vc-work-block"><summary>${tr(isRun ? "Run details" : "Worktree")}</summary>
       <small class="vc-mode-context">${shield(p!.shieldMode)} ${workLabel()}${p!.branch === state.worktree ? "" : " · " + literal(p!.branch)} · ${literal(p!.baseCommit?.slice(0, 10))}</small>
       <small>${tr("Settings limit")} · ${p!.ramCap} · ${lim.localOnly ? tr("Local models only") : tr("Connected providers allowed")} · ${lim.stopOnBlocker ? tr("Stop on the first blocker") : tr("Continue independent assignments")}</small>
       ${p!.integrationWorktree ? `<small>${tr("Combined copy")} · ${literal(p!.integrationWorktree)}${run?.integrationStatus ? " · " + literal(run.integrationStatus) : ""}</small>` : ""}
       ${f.review || p!.independentReview ? `<small>${tr("Independent review")} · ${literal(modelText(p!.reviewer))} · ${literal(p!.reviewReason)}</small>` : ""}
     </details>
     ${!isRun ? modelDetails(f) : ""}
     ${!isRun && !f.changed && f.preview?.blockers?.length ? `<div class="vc-work-error" role="alert">${f.preview.blockers.map((b) => `<p>${literal(b)}</p>`).join("")}</div>` : ""}
     <footer class="vc-work-footer">
       ${isRun ? `<small>${tr("Recorded status")} · ${literal(run?.status)}</small>
       <button type="button" class="vc-subtle" data-act="run-checks" data-id="${esc(f.runId)}"><span>View checks</span> ${icon("forward", 14)}</button>` :
       `<small role="status">${f.busy ? "Checking the team…" : f.changed ? "Changes need a new check." : ""}</small>
       <div class="vc-work-buttons">
       <button type="button" class="btn-sec" data-act="fleet-recheck" ${disabled(f.busy)}>${icon("refresh", 15)} <span>Recheck team</span></button>
       <button type="button" class="btn-cta" data-act="fleet-start" ${disabled(!canStart)}>Approve &amp; Start</button></div>`}</footer>`}`}`;
}
void workerIcon;
