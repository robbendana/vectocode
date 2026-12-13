import { spokenField } from "./field-mic";
import { esc, icon } from "./dom";
import type { FleetState } from "./fleet";
import { assignmentList, compactMap, workerIcon, workerPicker, MAX_TEAM_SIZE, modelOf, modelText, needsHelp, roleGroups, roleMap, statusOf, type ModelRef, type Worker } from "./fleet-map";
import { getLang, translated as tr } from "./i18n";
import { availableHelpers, literal, modeFor, modeOptions, MODES, shieldLabel } from "./modes";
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
// Keep the hardware estimate separate from the user's policy and from
// the number of owners who are ready (some need reports from other owners).
export function availableSlots(f: FleetState) {
  const sys = f.hardware === undefined ? state.sys : f.hardware;
  const estimate = sys?.recommendedFleetSlots;
  const policy = f.preview?.ramCap ?? sys?.ramHeavyBuildCap;
  const free = Math.max(0, (policy ?? MAX_TEAM_SIZE) - (sys?.activeHeavyBuilds ?? 0));
  return {sys, estimate, policy, free, suggested: estimate == null ? null : Math.min(estimate, free)};
}

export function capacity(f: FleetState, requested = f.options.maxParallel, preview = false) {
  const {sys,estimate,policy,free,suggested} = availableSlots(f);
  const ready = f.workers.filter(w => !w.dependsOn?.length && !needsHelp(w)).length;
  const initial = Math.min(requested, free, ready);
  const waiting = f.workers.length - initial;
  const text = (en:string, es:string) => getLang()==="es"?es:en;
  const facts = sys && suggested != null
    ? `${sys.totalRamGb} GB RAM · ${sys.availableRamGb} GB ${tr("available")} · ${sys.cpuCount} ${tr("CPU threads")}` : "";
  const advice = suggested == null ? tr("Hardware estimate unavailable")
    : suggested === 0 ? tr("Wait for more resources before starting")
    : text(`Recommended now · ${suggested} at once`, `Recomendación actual · ${suggested} a la vez`);
  const high = estimate != null && estimate>0 && requested>estimate;
  const limit = preview && f.requestedSlots && !f.changed ? f.requestedSlots : requested;
  const capped = policy != null && limit > policy;
  const plan = preview && !f.changed && !f.preview?.blockers.length && waiting > 0
    ? initial===0 ? text("All assignments will wait for a free slot.", "Todas las tareas esperarán un turno.")
      : text(`Up to ${initial} can start together. ${waiting} will wait for space or an earlier task.`,
        `${initial===1?"Puede empezar uno":"Pueden empezar hasta "+initial}. ${waiting} ${waiting===1?"esperará":"esperarán"} un turno o una tarea anterior.`)
    : "";
  return `<div class="fleet-advice">
    <span><b>${advice}</b>${suggested && suggested < requested && !f.edit
      ? `<button data-act="fleet-recommended" ${disabled(f.busy)}>${text(`Use ${suggested}`, `Usar ${suggested}`)}</button>` : ""}</span>
    ${facts?`<small>${esc(facts)}</small>`:""}
    ${estimate!=null && estimate>free?`<small>${text(`Hardware estimate · ${estimate}. Free slots · ${free}.`, `Estimación del equipo · ${estimate}. Turnos libres · ${free}.`)}</small>`:""}
    ${high ? `<small>${tr("More agents can slow down this computer, especially with local models.")}</small>`:""}
    ${capped?`<small>${text(`You asked for ${limit}. Settings allow ${policy} at once.`, `Pediste ${limit}. El límite de tareas simultáneas es ${policy}.`)}</small>`:""}
    ${plan?`<span>${plan}</span>`:""}</div>`;
}

function limits(f: FleetState) {
  const p = f.options;
  return `<div class="fleet-fields fleet-capacity">
    <label><span>Parallel slots</span><input type="number" id="fleet-slots" data-limit="maxParallel" min="1" max="${MAX_TEAM_SIZE}" value="${p.maxParallel}" aria-describedby="fleet-advice" required></label>
    <div id="fleet-advice">${capacity(f)}</div>
    </div>
    <details id="fleet-usage" class="vc-usage-limits" ${p.maxCalls||p.maxMinutes?"open":""}>
      <summary>Usage limits</summary>
      <small>Leave blank to work without a limit.</small>
      <div class="fleet-fields">
        <label><span>Model calls</span><input type="number" id="fleet-calls" data-limit="maxCalls" min="1" max="4294967295" value="${p.maxCalls??""}"></label>
        <label><span>Minutes</span><input type="number" id="fleet-minutes" data-limit="maxMinutes" min="1" max="4294967295" value="${p.maxMinutes??""}"></label>
      </div>
    </details>
    <label class="vc-mode-check"><input type="checkbox" id="fleet-local" data-limit="localOnly" ${checked(p.localOnly)}> <span>Local models only</span></label>
    <label class="vc-mode-check"><input type="checkbox" id="fleet-blocker" data-limit="stopOnBlocker" ${checked(p.stopOnBlocker)}> <span>Stop on the first blocker</span></label>
    <small>${p.localOnly ? "Local endpoints can analyze text only." : "Eligible connected providers can receive project context when you start."}</small>`;
}

function helperChoices() {
  const choices = availableHelpers();
  const helpers = modeOptions().helpers;
  const canLead = choices.filter(m=>m.model===state.model).length === 1;
  const others = choices.filter(m=>m.model !== state.model);
  return `<details class="vc-work-block" id="director-helpers">
    <summary>${tr("Helpers for this request")}${helpers.length ? ` · ${helpers.length}` : ""}</summary>
    ${!canLead || !others.length || !state.projectId
      ? `<p>Connect a project and two supported models in Claude Code or Codex to allow helpers.</p>`
      : `<p>Helpers can read your request and project. Only the lead can edit.</p>
      ${others.map(h=>{
        const picked=helpers.some(x=>x.provider===h.provider && h.model===x.model);
        return `<label class="vc-mode-check"><input type="checkbox" data-director-helper="${esc(h.provider)}" value="${esc(h.model)}" ${checked(picked)}>${literal(modelText(h))}</label>`;
      }).join("")}
      <small>Each helper uses its provider’s allowance. The lead decides when it has enough evidence.</small>
      ${helpers.length?`<label class="vc-form-field"><span>Optional assignment limit</span><input type="number" min="1" max="4294967295" id="director-assignments" value="${modeOptions().maxAssignments??""}"></label>`:""}`}
    </details>`;
}

export function modesHtml(f: FleetState) {
  const active = modeFor(state.gear);
  const isFleet = active?.id === "VectoHive";
  const director = active?.id === "Orchestrator";
  const path = state.gear === "VectoFlow";
  const options = modeOptions();
  return `<header class="vc-work-heading"><h2>Working mode</h2>${backToWork}</header>
    ${isFleet?"":"<p>Select a mode or say its name.</p>"}
    <div id="menu-gear" role="radiogroup" aria-label="Working mode">${MODES.map(m => `
      <button data-act="pick-gear" data-id="${m.id}" role="radio" aria-checked="${m === active}" tabindex="${m === active ? 0 : -1}">
        ${icon(m.glyph, 19)}<span><b>${m.label}</b><small translate="no">${m.alias}</small>
        <span>${m.description}</span></span>${m === active ? icon("check", 17) : ""}</button>`).join("")}</div>
    ${director ? `<div class="vc-work-block vc-director"><b>How should the lead work?</b>
      <div class="vc-segments"><button data-act="pick-gear" data-id="VectoFlow" aria-pressed="${path}">Follow my plan</button>
      <button data-act="pick-gear" data-id="Orchestrator" aria-pressed="${!path}">Adapt as needed</button></div>
      <p>${path ? "The lead writes a plan before making changes." : "The lead can change the approach as it learns more."}</p>
      ${path && state.shield !== "Plan" ? `<label class="vc-mode-check"><input id="mode-hold" type="checkbox" ${checked(options.hold)}> <span>Hold for approval before edits</span></label>` : ""}
    </div>` : ""}
    ${director && !path ? helperChoices() : ""}
    ${isFleet ? `<div class="fleet-request">
      ${spokenField("Team goal", `<textarea id="fleet-goal" rows="2" maxlength="16000" placeholder="What should the team work on?">${esc(f.draftGoal ?? "")}</textarea>`, { id: "fleet-goal" })}
      <details class="vc-work-block" id="fleet-setup"><summary>Team options</summary>
        ${limits(f)}${reviewToggle("mode-review",options.independentReview)}
        ${options.independentReview?"<small>Independent review uses another model call.</small>":""}
      </details>
      ${state.demo?"<small>Assignment routing needs a connected project. Demo mode cannot start a team.</small>":""}
      </div>` : `<div class="vc-work-block">${reviewToggle("mode-review", options.independentReview)}
      <p>Optional for this request. A separate review needs one extra model pass and your confirmation.</p></div>
    <div class="vc-work-block"><b>Checks for every mode</b>
      <p>Open Checks after a run to see what passed, failed or still needs testing.</p></div>
    <div class="vc-work-block"><b>This request</b>
      <small class="vc-mode-context">${shield(state.shield)} ${workLabel()}</small>
      <p>${literal(state.model)} · ${literal(state.effort)}</p>
    </div>`}
    <footer class="vc-work-footer${isFleet?" fleet-continue":""}">${isFleet
      ? `<small class="vc-mode-context">${shield(state.shield)} ${workLabel()}</small>
        <button class="btn-cta" data-act="fleet-preview" ${disabled(f.busy || state.demo)}><span>Review team</span> ${icon("arrowr", 15)}</button>`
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
    ${spokenField("Assignment", `<textarea rows="2" required id="fleet-task" data-assignment="task" maxlength="8000">${esc(w.task)}</textarea>`, { id: "fleet-task" })}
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
  const large=compactMap(f.workers);
  const agentLabels = large && f.panel==="map" ? workerPicker(f.workers,w.id) : !large && group.length > 1 ? `<div class="vc-segments">${group.map(other =>
    `<button data-act="fleet-member" data-id="${esc(other.id)}" aria-pressed="${other === w}">${literal(other.name)} · ${esc(statusOf(other))}</button>`).join("")}</div>` : "";
  const previous = (w.dependsOn ?? []).map(id => f.workers.find(m => m.id === id)?.name ?? id);
  const next = large ? f.workers.filter(m=>m.dependsOn.includes(w.id)) : [];
  const related = (names:string[],label:string) => !names.length ? "" : names.length<=3
    ? `<p><b>${tr(label)}</b> · ${literal(names.join(", "))}</p>`
    : `<details id="related-${esc(w.id)}-${label==="Wait for"?"before":"after"}"><summary>${tr(label)} · ${names.length}</summary><p>${literal(names.join(", "))}</p></details>`;
  const model = w.pin ?? modelOf(w);
  const row = (label: string, value?: string) => value ? `<div><dt>${label}</dt><dd>${literal(value)}</dd></div>` : "";
  return `<section class="fleet-detail">
    <header class="vc-work-heading"><h3>${literal(w.role)}</h3><small>${large && f.panel==="map"?esc(elapsed(f,w).replace(/^ · /,"")):literal(w.name)+elapsed(f,w)}</small>
      ${f.runId ? "" : `<button class="vc-subtle" data-act="fleet-edit" ${disabled(f.busy)}>${icon("edit", 14)} <span>Edit assignment</span></button>`}</header>
    ${agentLabels}
    <div class="fleet-scope">
    <div><p class="fleet-task">${literal(w.task)}</p>
      <p>${literal(w.summary || w.reason || tr("Recheck to see eligible models."))}</p>
      ${w.check ? `<p><b>Acceptance check</b> · ${literal(w.check)}</p>` : ""}
      ${!w.received?.length ? related(previous,"Wait for") : ""}
      ${related(next.map(m=>m.name),"Next assignments")}
      ${(w.received?.length??0)>3?`<details class="fleet-reports" id="reports-${esc(w.id)}"><summary>${tr("Reports received")} · ${w.received!.length}</summary>`:""}
      ${w.received?.map(id=>f.workers.find(a=>a.id===id)).filter(Boolean).map(from=>
        `<details id="received-${esc(w.id)}-${esc(from!.id)}"><summary>${tr("Report from")} ${literal(from!.role)}${from!.role!==from!.name?" · "+literal(from!.name):""}</summary><p>${literal(Array.from(from!.summary||"").slice(0,1600).join(""))}</p></details>`).join("")||""}
      ${(w.received?.length??0)>3?"</details>":""}
      <div class="vc-work-buttons">
      ${f.runId ? f.run?.status === "running" && ["running", "queued"].includes(w.status ?? "")
        ? `<button class="vc-subtle" data-act="fleet-stop" data-id="${esc(w.id)}" ${disabled(f.busy || !!f.message)}>${icon("x", 14)} <span>Stop assignment</span></button>` : ""
        : `<button class="vc-subtle" data-act="fleet-add" ${disabled(f.busy || f.workers.length >= MAX_TEAM_SIZE)}>${icon("plus", 15)} <span>Add assignment</span></button>
        ${f.workers.length > 1 ? `<button class="vc-subtle" data-act="fleet-remove" ${disabled(f.busy)}>${icon("trash", 14)} <span>Remove</span></button>` : ""}`}</div>
    </div>
    <dl>${row(w.pin ? "Pinned model" : "Assigned model", modelText(model))}
      ${row("Scope", [w.folder, tr(w.readOnly ? "Read only" : "May edit")].join(" · "))}
      ${row("Usage", w.cost)}${row("Working copy", w.worktree)}
      ${row("Required tools", w.requiredTools?.join(", "))}${row("Allowed tools", w.tools?.join(", "))}</dl>
    </div></section>`;
}
function duration(ms:number){
  const seconds=Math.max(0,Math.floor(ms/1000));
  const pad=(n:number)=>String(n).padStart(2,"0");
  return (seconds>=3600?Math.floor(seconds/3600)+":":"")+pad(Math.floor(seconds/60)%60)+":"+pad(seconds%60);
}
function elapsed(f:FleetState,w:Worker) {
  const log=f.run?.board?.filter(e=>e.workerId===w.id);
  const start=log?.find(e=>e.status==="running")?.at;
  const end=log?.find(e=>e.status!=="running"&&e.status!=="tool")?.at??f.run?.observedAtMs;
  return start&&end?" · "+duration(end-start):"";
}
function timeline(f:FleetState){
  const run=f.run;
  const origin=run?.startedAtMs;
  // Keep map labels stable on the timeline. For grouped roles the
  // individual assignment name distinguishes each worker.
  const who=(w:Worker)=>f.workers.some(other=>other.id!==w.id && other.role===w.role)
    ? w.role+" ("+w.name+")" : w.role;
  const names=(ids:string[])=>ids.map(id=>{
    const sender=f.workers.find(other=>other.id===id);
    return sender?who(sender):id;
  }).join(", ");
  const entries=run?.board?.length?run.board:f.workers.map(w=>({
      workerId:w.id,status:w.status||"queued",at:0,received:[] as string[],summary:w.summary||""
  }));
  const compact = compactMap(f.workers) || entries.length > 18;
  const rows = f.activityFor ? entries.filter(e=>e.workerId===f.activityFor || e.received?.includes(f.activityFor!)) : entries;
  return `${compact ? workerPicker(f.workers,f.activityFor??"",true) : ""}
    <div class="fleet-timeline ${compact?"fleet-history":""}" role="group" aria-label="Team activity">
    ${!rows.length?`<small>${tr("No activity yet for this agent.")}</small>`:""}
    ${rows.map((e,i)=>{
    const w=f.workers.find(v=>v.id===e.workerId);
    if(!w)return "";
    const handed=e.received?.length>0;
    const sources=handed && e.received.length>3? e.received.length+" "+tr("reports") : names(e.received??[]);
    const title=handed?sources+" → "+who(w):who(w);
    const detail=handed?tr("Report sent"):e.status==="tool"?tr("Tool"):tr(e.status);
    const at=origin&&e.at?duration(e.at-origin):"";
    return `<button class="fleet-event" data-kind="event-${i}" aria-pressed="${w.id===f.selected}" data-act="fleet-member" data-id="${esc(w.id)}">
        <time>${esc(at)}</time><span><b>${literal(title)}</b> · ${esc(detail)}</span>
        ${e.summary?`<small>${literal(e.summary)}</small>`:""}</button>`;
  }).join("")}</div>`;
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

// Read the assignment, scope and provider together. Keep the full editor
// one step away, without requiring the user to configure every worker.
function teamBrief(f:FleetState) {
  const p=f.preview!;
  const {suggested, free}=availableSlots(f);
  const slots=Math.min(f.options.maxParallel, p.ramCap, f.workers.length);
  const hardwareWarning=suggested!=null && slots>suggested;
  const initial=Math.min(slots,free,f.workers.filter(w=>!w.dependsOn?.length && !needsHelp(w)).length);
  const group=roleGroups(f.workers);
  const owners=f.workers;
  const count=owners.length+" "+tr(owners.length===1?"agent":"agents");
  const summary=`<div class="fleet-brief-title">
    <b class="fleet-status">${count} · ${slots} ${tr("at once")}</b>
    <button class="vc-subtle" data-act="fleet-customize" ${disabled(f.busy)}>${icon("edit",14)} <span>Customize</span></button>
  </div>`;
  const models=new Set(owners.map(w=>modelText(w.pin??modelOf(w))));
  const primary=owners[0];
  const same=models.size===1 && !f.changed;
  function row(w:Worker) {
    const label=owners.some(other=>other!==w && other.role===w.role)?w.name:w.role;
    const path=w.folder==="."?tr("Project"):w.folder;
    const task=w.task===f.goal?"":w.task;
    return `<li><span class="fleet-brief-icon">${icon(workerIcon(w),17)}</span>
        <div><b>${literal(label)}</b>${task?`<span class="fleet-purpose">${literal(task)}</span>`:""}
        ${same?"":`<small>${literal(modelText(w.pin??modelOf(w)))}</small>`}</div>
        <small class="fleet-access">${tr(w.readOnly?"Read only":"May edit")} · ${literal(path)}</small></li>`;
  }
  const levels = new Map<number,Worker[]>();
  for (const w of owners) {
    const depth=group?.find(g=>g.members.includes(w))?.depth??0;
    if (!levels.has(depth)) levels.set(depth,[]);
    levels.get(depth)!.push(w);
  }
  const roster=[...levels.entries()].sort(([a],[b])=>a-b).map(([i,team])=>
    `${levels.size>1?`<small class="fleet-stage-title">${tr("Stage")} ${i+1}</small>`:""}
    <ul class="fleet-brief-list">${team.map(row).join("")}</ul>`).join("");
  const editors=owners.filter(w=>!w.readOnly).length;
  const permissions=editors?`${editors} ${tr("may edit")} · ${owners.length-editors} ${tr("read only")}`:tr("Read only");
  const connections=same?literal(modelText(modelOf(primary))):literal([...models].join(", "));
  const billing=[...new Set(owners.map(w=>w.cost).filter(Boolean))].join(" · ");
  const options=[p.independentReview?tr("Independent review")+" · "+modelText(p.reviewer):"",
    f.options.maxMinutes?f.options.maxMinutes+" "+tr("min limit"):"",
    f.options.maxCalls?f.options.maxCalls+" "+tr("calls maximum"):""].filter(Boolean);
  return `<div class="fleet-brief">${summary}
    ${owners.length>5?`<details id="fleet-all"><summary>${tr("Assignments")} · ${permissions}</summary>${roster}</details>`:roster}
    ${!f.changed && hardwareWarning?capacity(f,slots,true):
      !f.changed && !p.blockers.length && owners.length>5 && initial<owners.length ? `<small>${initial} ${tr("ready to start")} · ${owners.length-initial} ${tr("waiting")}</small>`:""}
    ${!f.changed?`<div class="fleet-brief-note"><small>${icon("model",15)}<span>${connections}${billing?" · "+literal(billing):""}</span></small>
    <small class="fleet-disclosure">${icon("branch",15)}<span>${workLabel()} · ${literal(p.baseCommit.slice(0,12))} · ${esc(shieldLabel(p.shieldMode))}</span></small>
    ${options.length?`<small>${icon("checkc",15)}${literal(options.join(" · "))}</small>`:""}
    <small>${tr("Agents work in separate copies and share brief reports. Uncommitted edits stay in your original folder.")}</small></div>`:""}
  </div>`;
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
  const brief = !isRun && !f.customize && !f.edit;
  const noState = isRun ? !run : !p;
  const count = `${workers.length} ${tr(workers.length === 1 ? "agent" : "agents")}`;
  const tab = (id: string, label: string) => `<button data-act="fleet-view" data-id="${id}" aria-pressed="${f.panel === id}" ${disabled(!!f.edit)}>${label}</button>`;
  const large = compactMap(workers);
  const body = f.panel === "map" ? roleMap(workers, f.selected, w=>elapsed(f,w)) : f.panel === "list" ? assignmentList(workers, f.selected)
    : timeline(f);
  return `<header class="vc-work-heading"><h2>VectoFleet</h2><small class="ell">${literal(activeThread()?.title)}</small>
    ${isRun ? `<button class="vc-subtle" data-act="fleet-refresh" aria-label="Refresh team status">${icon("refresh", 15)}</button>
        ${run?.status === "running" ? `<button class="vc-subtle" data-act="fleet-stop" ${disabled(f.busy || !!f.message)}>${icon("x", 14)} <span>Stop all</span></button>` : ""}${backToWork}` :
      `<button class="vc-subtle" data-act="working-modes" ${disabled(f.busy || !!f.edit)}>${icon("back", 15)} <span>Modes</span></button>`}</header>
    ${f.goal ? `<p class="fleet-goal">${literal(f.goal)}</p>` : ""}
    ${p?.goalLead?`<small>${tr("After the team finishes")} · ${literal(modelText(p.goalLead))} · ${tr("Combined copy")} · ${literal(p.goalChecks?.join(" · "))}</small>`:""}
    ${f.message ? `<p class="vc-work-error" role="alert">${esc(tr(f.message))}</p>` : ""}
    ${noState ? `<div class="vc-work-block"><p>${f.busy || (isRun && !f.message) ? "Checking the team…" : "Review the goal, project and chat settings."}</p>
      ${!f.busy && !isRun ? '<div><button class="btn-sec" data-act="fleet-recheck">Recheck team</button></div>' : ""}</div>` : `
    ${brief ? teamBrief(f) : `
    ${!isRun && !f.edit ? `<div class="fleet-brief-title"><button class="vc-subtle" data-act="fleet-customize" ${disabled(f.busy)}>${icon("back",14)} <span>Team summary</span></button></div>`:""}
    <small class="fleet-status">${count}${run && large && f.panel==="map" && limits.maxParallel>=workers.length?"":` · ${run ? running + " / " : ""}${limits.maxParallel} ${tr("parallel slots")}`}${limits.maxCalls?` · ${limits.maxCalls} ${tr("calls maximum")}`:""}
      ${run ? `${large && f.panel==="map"?"":` · ${queued} ${tr("queued")}`} · ${esc(run.status)}${run.startedAtMs&&run.observedAtMs?" · "+duration(run.observedAtMs-run.startedAtMs):""}` : ""}
      ${warnings && !(large && f.panel==="map") ? ` · <span class="fleet-warning">${warnings} ${tr("need attention")}</span>` : ""}</small>
    ${!isRun && !f.edit ?capacity(f, f.options.maxParallel, true):""}
    <div class="vc-fleet-tabs" role="group" aria-label="Team details">${tab("map", "Map")}${tab("list", "Assignments")}
      ${isRun ? `${tab("activity", "Activity")}` : ""}
      ${limits.maxMinutes?`<small>${icon("clock", 14)} ${limits.maxMinutes} ${tr("min limit")}</small>`:""}</div>
    ${body}
    ${details(f, w)}
    ${f.edit ? "" : `<details id="fleet-run-facts" class="vc-work-block"><summary>${tr(isRun?"Run details":"Working copy")}</summary>
       <small class="vc-mode-context">${shield(p!.shieldMode)} ${workLabel()}${p!.branch === state.worktree ? "" : " · " + literal(p!.branch)} · ${literal(p!.baseCommit?.slice(0, 10))}</small>
       <small>${tr("Settings limit")} · ${p!.ramCap} · ${limits.localOnly ? tr("Local models only") : tr("Connected providers allowed")} · ${limits.stopOnBlocker ? tr("Stop on the first blocker") : tr("Continue independent assignments")}</small>
       ${p!.integrationWorktree ? `<small>${tr("Combined copy")} · ${literal(p!.integrationWorktree)}${run?.integrationStatus ? " · " + literal(run.integrationStatus) : ""}</small>` : ""}

       ${f.review || p!.independentReview ? `<small>${tr("Independent review")} · ${literal(modelText(p!.reviewer))} · ${literal(p!.reviewReason)}</small>` : ""}
     </details>
     ${run?.integrationSummary ? `<p>${literal(run.integrationSummary)}</p>` : ""}
     ${run?.summary ? `<p>${literal(run.summary)}</p>` : ""}
     ${!isRun ? modelDetails(f) : ""}`}`}
    ${f.edit ? "" : `
     ${!isRun && !f.changed && f.preview?.blockers?.length ? `<div class="vc-work-error" role="alert">${f.preview.blockers.map(b => `<p>${literal(b)}</p>`).join("")}</div>` : ""}
     ${!isRun && !brief ? `<p class="fleet-disclosure"><b>${tr("Base commit")} ${literal(p!.baseCommit?.slice(0, 12))}</b> · <span>Fleet starts from this commit in separate copies. Uncommitted edits stay in the original folder. Workers share their assignments and brief reports on this team’s board.</span></p>` : ""}
     <footer class="vc-work-footer${brief?" fleet-continue":""}">
       ${isRun ? `<small>${tr("Recorded status")} · ${literal(run?.status)}</small>
       <button class="vc-subtle" data-act="run-checks" data-id="${esc(f.runId)}"><span>View checks</span> ${icon("forward", 14)}</button>` :
       `<small role="status">${f.busy ? "Checking the team…" : f.changed ? "Changes need a new check." : ""}</small>
       <div class="vc-work-buttons">
       ${!brief || !canStart && !f.busy?`<button class="vc-subtle" data-act="fleet-recheck" ${disabled(f.busy)}>${icon("refresh", 15)} <span>Recheck team</span></button>`:""}
       <button class="btn-cta" data-act="fleet-start" ${disabled(!canStart)}>Start Fleet</button></div>`}</footer>`}`}`;
}
