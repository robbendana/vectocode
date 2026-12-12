import { esc, icon } from "./dom";
import type { FleetState } from "./fleet";
import { assignmentList, modelOf, modelText, needsHelp, roleGroups, roleMap, statusOf, type ModelRef, type Worker } from "./fleet-map";
import { translated as tr } from "./i18n";
import { literal, modeFor, modeOptions, MODES, shieldLabel } from "./modes";
import { activeProject, activeThread, state } from "./state";

const checked = (v: boolean) => v ? "checked" : "";
const disabled = (v: boolean) => v ? "disabled" : "";
const shield = (id: string) => `<span class="vc-mode-shield" title="${esc(id)}">${icon("shield", 15)} ${esc(shieldLabel(id))}</span>`;
const project = () => literal(activeProject()?.name ?? tr("No project"));
const workLabel = () => `${project()} · ${literal(state.worktree)}`;
const backToWork = `<button class="vc-subtle" data-act="modes-close">${icon("back", 14)} <span>Work</span></button>`;

function reviewToggle(id: string, enabled: boolean) {
  return `<label class="vc-mode-review"><b>Independent review</b><input type="checkbox" role="switch" aria-label="Independent review"
      id="${id}" ${checked(enabled)}></label>`;
}
function limits(f: FleetState) {
  const p = f.options;
  return `<div class="fleet-fields">
    <label><span>Parallel slots</span><input type="number" id="fleet-slots" data-limit="maxParallel" min="1" max="16" value="${p.maxParallel}" required></label>
    <label><span>Model calls</span><input type="number" id="fleet-calls" data-limit="maxCalls" min="1" max="64" value="${p.maxCalls}" required></label>
    <label><span>Minutes</span><input type="number" id="fleet-minutes" data-limit="maxMinutes" min="1" max="1440" value="${p.maxMinutes}" required></label>
    </div>
    <label class="vc-mode-check"><input type="checkbox" id="fleet-local" data-limit="localOnly" ${checked(p.localOnly)}> <span>Local models only</span></label>
    <label class="vc-mode-check"><input type="checkbox" id="fleet-blocker" data-limit="stopOnBlocker" ${checked(p.stopOnBlocker)}> <span>Stop on the first blocker</span></label>
    <small>${p.localOnly ? "Local endpoints can analyze text only." : "Eligible connected providers can receive project context when you start."}</small>`;
}

export function modesHtml(f: FleetState) {
  const active = modeFor(state.gear);
  const isFleet = active?.id === "VectoHive";
  const conduct = active?.id === "Orchestrator";
  const path = state.gear === "VectoFlow";
  const options = modeOptions();
  return `<header class="vc-work-heading"><h2>Working mode</h2>${backToWork}</header>
    <p>Select a mode or say its name.</p>
    <div id="menu-gear" role="radiogroup" aria-label="Working mode">${MODES.map(m => `
      <button data-act="pick-gear" data-id="${m.id}" role="radio" aria-checked="${m === active}" tabindex="${m === active ? 0 : -1}">
        ${icon(m.glyph, 19)}<span><b>${m.label}</b><small translate="no">${m.alias}</small>
        <span>${m.description}</span></span>${m === active ? icon("check", 17) : ""}</button>`).join("")}</div>
    ${conduct ? `<div class="vc-work-block vc-conduct"><b>How should Conductor proceed?</b>
      <div class="vc-segments"><button data-act="pick-gear" data-id="VectoFlow" aria-pressed="${path}">Follow my plan</button>
      <button data-act="pick-gear" data-id="Orchestrator" aria-pressed="${!path}">Adapt as needed</button></div>
      <p>${path ? "Plan the task, then build it." : "The agent can revise the steps within the agreed scope."}</p>
      ${path && state.shield !== "Plan" ? `<label class="vc-mode-check"><input id="mode-hold" type="checkbox" ${checked(options.hold)}> <span>Hold for approval before edits</span></label>` : ""}
    </div>` : ""}
    <div class="vc-work-block">${reviewToggle("mode-review", options.independentReview)}
      <p>Optional for this request. A separate review needs one extra model pass and your confirmation.</p></div>
    <div class="vc-work-block"><b>Checks for every mode</b>
      <p>Inspect lint, build, test, UI and UX evidence from the run. Only recorded checks count.</p></div>
    <div class="vc-work-block"><b>This request</b>
      <small class="vc-mode-context">${shield(state.shield)} ${workLabel()}</small>
      ${isFleet ? `<label class="vc-form-field"><span>Team goal</span><textarea id="fleet-goal" rows="2" maxlength="16000" placeholder="What should the team work on?">${esc(f.draftGoal ?? "")}</textarea></label>
        ${limits(f)}` : `<p>${literal(state.model)} · ${literal(state.effort)}</p>`}
    </div>
    <footer class="vc-work-footer">${isFleet
      ? `<small>${state.demo ? "Assignment routing needs a connected project. Demo mode cannot start a team." : "Review before starting"}</small>
        <button class="btn-cta" data-act="fleet-preview" ${disabled(f.busy || state.demo)}><span>Review assignments</span> ${icon("arrowr", 15)}</button>`
      : `<small>${esc(active?.label)}</small><button class="btn-cta" data-act="modes-compose"><span>Return to chat</span> ${icon("arrowr", 15)}</button>`}</footer>`;
}

function modelMenu(f: FleetState, pin?: ModelRef | null, review = false) {
  const models = f.preview?.models ?? [];
  const selected = models.findIndex(m => m.provider === pin?.provider && m.model === pin?.model);
  return `<label class="vc-form-field"><span>${review ? "Review model" : "Assigned model"}</span>
    <select ${review ? 'id="fleet-reviewer"' : 'id="fleet-model" data-assignment="pin"'}>
    <option value="" ${!pin ? "selected" : ""}>Automatic</option>
    ${pin && selected < 0 ? `<option value="missing" disabled selected>${esc(modelText(pin))} · ${tr("Unavailable")}</option>` : ""}
    ${models.map((m, i) => `<option value="${i}" ${selected === i ? "selected" : ""} title="${esc(m.reason)}">${esc(modelText(m))}${m.eligible ? "" : " · " + tr("Unavailable")}</option>`).join("")}</select></label>`;
}

function editor(f: FleetState) {
  const w = f.edit!;
  const input = (id: string, label: string, value: string, n: number, required = true) => `<label class="vc-form-field"><span>${label}</span>
    <input id="fleet-${id}" data-assignment="${id}" value="${esc(value)}" maxlength="${n}" ${required ? "required" : ""}></label>`;
  const others = f.workers.filter(m => m.id !== w.id);
  return `<div id="fleet-form" role="group" aria-label="Edit assignment">
    <div class="fleet-fields">${input("name", "Owner", w.name, 100)}${input("role", "Role", w.role, 100)}</div>
    <label class="vc-form-field"><span>Assignment</span><textarea rows="2" required id="fleet-task" data-assignment="task" maxlength="8000">${esc(w.task)}</textarea></label>
    <div class="fleet-fields">${input("folder", "File or folder", w.folder, 512)}${modelMenu(f, w.pin)}</div>
    ${input("check", "Acceptance check", w.check, 2000)}
    <label class="vc-mode-check"><input type="checkbox" id="fleet-read-only" data-assignment="readOnly" ${checked(w.readOnly)} ${disabled(state.shield === "Plan")}> <span>Read only</span></label>
    ${input("tools", "Required tools, separated by commas", (w.requiredTools ?? []).join(", "), 3200, false)}
    ${others.length ? `<fieldset><legend>Wait for</legend>${others.map(other =>
      `<label class="vc-mode-check"><input type="checkbox" data-assignment="dependency" value="${esc(other.id)}" ${checked(w.dependsOn?.includes(other.id))}> ${literal(other.name)} · ${literal(other.folder)}</label>`).join("")}</fieldset>` : ""}
    <small>A pinned model stays assigned. If it cannot run, the team waits.</small>
    <div class="vc-work-buttons"><button class="vc-subtle" data-act="fleet-cancel-edit">Cancel</button><button class="btn-cta" data-act="fleet-save">Save assignment</button></div></div>`;
}

function details(f: FleetState, w?: Worker) {
  if (f.edit) return `<section class="fleet-detail"><h3>${f.workers.some(worker => worker.id === f.edit!.id) ? "Edit assignment" : "Add assignment"}</h3>${editor(f)}</section>`;
  if (!w) return "";
  const group = roleGroups(f.workers)?.find(g => g.members.includes(w))?.members ?? [];
  const agentLabels = group.length > 1 ? `<div class="vc-segments">${group.map(other =>
    `<button data-act="fleet-member" data-id="${esc(other.id)}" aria-pressed="${other === w}">${literal(other.name)} · ${esc(statusOf(other))}</button>`).join("")}</div>` : "";
  const previous = (w.dependsOn ?? []).map(id => f.workers.find(m => m.id === id)?.name ?? id);
  const model = w.pin ?? modelOf(w);
  const row = (label: string, value?: string) => value ? `<div><dt>${label}</dt><dd>${literal(value)}</dd></div>` : "";
  return `<section class="fleet-detail">
    <header class="vc-work-heading"><h3>${literal(w.role)}</h3><small>${literal(w.name)}</small>
      ${f.runId ? "" : `<button class="vc-subtle" data-act="fleet-edit" ${disabled(f.busy)}>${icon("edit", 14)} <span>Edit assignment</span></button>`}</header>
    ${agentLabels}
    <div class="fleet-scope">
    <div><p class="fleet-task">${literal(w.task)}</p>
      <p>${literal(w.summary || w.reason || tr("Recheck to see eligible models."))}</p>
      ${w.check ? `<p><b>Acceptance check</b> · ${literal(w.check)}</p>` : ""}
      ${previous.length ? `<p><b>Wait for</b> · ${literal(previous.join(", "))}</p>` : ""}
      <div class="vc-work-buttons">
      ${f.runId ? f.run?.status === "running" && ["running", "queued"].includes(w.status ?? "")
        ? `<button class="vc-subtle" data-act="fleet-stop" data-id="${esc(w.id)}" ${disabled(f.busy || !!f.message)}>${icon("x", 14)} <span>Stop assignment</span></button>` : ""
        : `<button class="vc-subtle" data-act="fleet-add" ${disabled(f.busy || f.workers.length >= 32)}>${icon("plus", 15)} <span>Add assignment</span></button>
        ${f.workers.length > 1 ? `<button class="vc-subtle" data-act="fleet-remove" ${disabled(f.busy)}>${icon("trash", 14)} <span>Remove</span></button>` : ""}`}</div>
    </div>
    <dl>${row(w.pin ? "Pinned model" : "Assigned model", modelText(model))}
      ${row("Scope", [w.folder, tr(w.readOnly ? "Read only" : "May edit")].join(" · "))}
      ${row("Usage", w.cost)}${row("Working copy", w.worktree)}
      ${row("Required tools", w.requiredTools?.join(", "))}${row("Allowed tools", w.tools?.join(", "))}</dl>
    </div></section>`;
}
function modelDetails(f: FleetState) {
  const p = f.preview;
  if (!p) return "";
  return `<details id="fleet-eligibility" class="vc-work-block"><summary>Models and eligibility</summary>
    <p>Eligibility also depends on each assignment’s scope and required tools.</p>
    ${p.models.map(m => `<div class="fleet-model"><b>${literal(modelText(m))}</b><span class="${!m.eligible ? "fleet-warning" : ""}">${m.eligible ? "Eligible" : "Unavailable"}</span>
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
  const w = workers.find(w => w.id === f.selected) ?? workers[0];
  const running = workers.filter(w => w.status === "running").length;
  const queued = workers.filter(w => w.status === "queued").length;
  const warnings = workers.filter(needsHelp).length;
  const limits = run ?? f.options;
  const isRun = !!f.runId;
  const noState = isRun ? !run : !p;
  const count = `${workers.length} ${tr(workers.length === 1 ? "agent" : "agents")}`;
  const tab = (id: string, label: string) => `<button data-act="fleet-view" data-id="${id}" aria-pressed="${f.panel === id}" ${disabled(!!f.edit)}>${label}</button>`;
  const body = f.panel === "map" ? roleMap(workers, f.selected) : f.panel === "list" ? assignmentList(workers, f.selected)
    : `<div class="vc-work-block">${workers.map(w => `<button class="fleet-event" data-act="fleet-member" data-id="${esc(w.id)}"><b>${literal(w.name)} · ${esc(statusOf(w))}</b><span>${literal(w.summary || "—")}</span></button>`).join("")}</div>`;
  return `<header class="vc-work-heading"><h2>VectoFleet</h2><small class="ell">${literal(activeThread()?.title)}</small>
    ${isRun ? `<button class="vc-subtle" data-act="fleet-refresh" aria-label="Refresh team status">${icon("refresh", 15)}</button>
        ${run?.status === "running" ? `<button class="vc-subtle" data-act="fleet-stop" ${disabled(f.busy || !!f.message)}>${icon("x", 14)} <span>Stop all</span></button>` : ""}${backToWork}` :
      `<button class="vc-subtle" data-act="working-modes" ${disabled(f.busy || !!f.edit)}>${icon("back", 15)} <span>Modes</span></button>`}</header>
    ${f.goal ? `<p class="fleet-goal">${literal(f.goal)}</p>` : ""}
    ${f.message ? `<p class="vc-work-error" role="alert">${esc(tr(f.message))}</p>` : ""}
    ${noState ? `<div class="vc-work-block"><p>${f.busy || (isRun && !f.message) ? "Checking the team…" : "Review the goal, project and chat settings."}</p>
      ${!f.busy && !isRun ? '<div><button class="btn-sec" data-act="fleet-recheck">Recheck team</button></div>' : ""}</div>` : `
    <small class="fleet-status">${count} · ${run ? running + " / " : ""}${limits.maxParallel} ${tr("parallel slots")} · ${limits.maxCalls} ${tr("calls maximum")}
      ${run ? ` · ${queued} ${tr("queued")} · ${esc(run.status)}` : ""}
      ${warnings ? ` · <span class="fleet-warning">${warnings} ${tr("need attention")}</span>` : ""}</small>
    <div class="vc-fleet-tabs" role="group" aria-label="Team details">${tab("map", "Map")}${tab("list", "Assignments")}
      ${isRun ? `${tab("activity", "Activity")}<button data-act="run-checks" data-id="${esc(f.runId)}">Checks</button>` : ""}
      <small>${icon("clock", 14)} ${limits.maxMinutes} ${tr("min limit")}</small></div>
    ${body}
    ${details(f, w)}
    ${f.edit ? "" : `<div class="vc-work-block">
       <small class="vc-mode-context">${shield(p!.shieldMode)} ${workLabel()}${p!.branch === state.worktree ? "" : " · " + literal(p!.branch)} · ${literal(p!.baseCommit?.slice(0, 10))}</small>
       <small>${tr("Parallel capacity")} · ${p!.ramCap} · ${limits.localOnly ? tr("Local models only") : tr("Connected providers allowed")} · ${limits.stopOnBlocker ? tr("Stop on the first blocker") : tr("Continue independent assignments")}</small>
       ${p!.integrationWorktree ? `<small>${tr("Combined copy")} · ${literal(p!.integrationWorktree)}${run?.integrationStatus ? " · " + literal(run.integrationStatus) : ""}</small>` : ""}
       ${run?.integrationSummary ? `<p>${literal(run.integrationSummary)}</p>` : ""}
       ${f.review || p!.independentReview ? `<small>${tr("Independent review")} · ${literal(modelText(p!.reviewer))} · ${literal(p!.reviewReason)}</small>` : ""}
       ${run?.summary ? `<p>${literal(run.summary)}</p>` : ""}
     </div>
     ${!isRun ? modelDetails(f) : ""}
     ${!isRun && !f.changed && f.preview?.blockers?.length ? `<div class="vc-work-error" role="alert">${f.preview.blockers.map(b => `<p>${literal(b)}</p>`).join("")}</div>` : ""}
     ${!isRun ? `<p class="fleet-disclosure"><b>${tr("Base commit")} ${literal(p!.baseCommit?.slice(0, 12))}</b> · <span>Fleet starts from this commit in separate copies. Uncommitted edits stay in the original folder. Nothing is published.</span></p>` : ""}
     <footer class="vc-work-footer">
       ${isRun ? `<small>${tr("Recorded status")} · ${literal(run?.status)}</small>
       <button class="vc-subtle" data-act="run-checks" data-id="${esc(f.runId)}"><span>View checks</span> ${icon("forward", 14)}</button>` :
       `<small role="status">${f.busy ? "Checking the team…" : canStart ? "Checked. Approval lasts up to two minutes." : f.changed ? "Changes need a new check." : "Review the assignments before starting."}</small>
       <div class="vc-work-buttons">
       <button class="vc-subtle" data-act="fleet-recheck" ${disabled(f.busy)}>${icon("refresh", 15)} <span>Recheck team</span></button>
       <button class="btn-cta" data-act="fleet-start" ${disabled(!canStart)}>Start Fleet</button></div>`}</footer>`}`}`;
}
