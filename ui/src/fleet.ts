import { acts } from "./actions";
import { ApiError, get, post } from "./api";
import { clearStartedGoal, ensureTaskThread, focusPrompt } from "./composer";
import { loadThreads, loadWork, refreshMessages, registerRun, setGear } from "./data";
import { $, $$ } from "./dom";
import { modelOf, needsHelp, roleGroups, type ModelRef, type Worker, type Assignment } from "./fleet-map";
import { fleetHtml, modesHtml } from "./fleet-view";
import { translated as tr } from "./i18n";
import { consumeOptions, modeOptions, paintWorkPage, validGear, workOwner } from "./modes";
import { confirmBox } from "./overlays";
import { showPanel } from "./panels";
import { activeProject, activeThread, emit, inProject, missingWorktree, on, state, toast } from "./state";
import type { ThreadRun } from "./types";

export interface Limits {
  maxParallel: number; maxCalls: number; maxMinutes: number; localOnly: boolean;
  stopOnBlocker: boolean;
}
interface Team extends Limits {
  projectId: string; threadId: string; goal: string; worktree: string;
  branch: string; baseCommit: string; integrationWorktree: string; ramCap: number;
  independentReview: boolean; reviewer: ModelRef | null; reviewReason: string;
  shieldMode: string; effort: string; workers: Worker[];
}
export interface FleetPreview extends Team {
  reviewVersion?: string;
  approvalId: string | null; expiresAtMs: number | null; ready: boolean; blockers: string[];
  models: (ModelRef & { eligible: boolean; cost: string; reason: string })[];
}
interface FleetRun extends Team { id: string; status: string; integrationStatus?: string; integrationSummary?: string; summary?: string }
export interface FleetState {
  owner: string; goal: string; draftGoal?: string; options: Limits; composerGoal: string;
  preview?: FleetPreview; workers: Worker[]; selected: string; edit?: Assignment;
  reviewer?: ModelRef | null; review: boolean; panel: "map" | "list" | "activity";
  checked: boolean; changed: boolean; runId?: string; run?: FleetRun;
  busy: boolean; message: string; identity: string;
}
function newState(): FleetState {
  return { owner: workOwner(), goal: "", composerGoal: "", workers: [], selected: "", panel: "map", checked: false, changed: false,
    review: false, busy: false, message: "", identity: "",
    options: { maxParallel: 2, maxCalls: 16, maxMinutes: 20, localOnly: false, stopOnBlocker: true } };
}
let fleet: FleetState | undefined;
let preparing = false;
let timer: number | undefined;
let polling: FleetState | null = null;

function current(): FleetState {
  if (!fleet || fleet.owner !== workOwner()) {
    window.clearTimeout(timer);
    fleet = newState();
  }
  return fleet;
}
const owns = (f: FleetState) => f === fleet && f.owner === workOwner();
const workVisible = () => state.rpOpen && state.rpTab === "work" && !state.transcriptViewer && state.view === "chat";
const activeFleet = () => workVisible() && state.workPage === "fleet";
const assignedIdentity = () => JSON.stringify([workOwner(), state.shield, state.effort, state.model, state.gear]);
function ownerAvailable() {
  const t = activeThread();
  return !!t && !t.archived && !!activeProject() && !activeProject()?.archived && inProject(t.projectId) &&
    (t.worktree || "main") === state.worktree && !missingWorktree();
}
const running = () => state.busy || activeThread()?.status === "running" || state.runs.some(r => r.status === "running");
const update = () => emit("work-page");
function redrawFocus(selector: string) {
  update();
  const item = document.querySelector<HTMLElement>(selector);
  item?.focus({ preventScroll: true });
  item?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

export function showWorkingModes() {
  const f = current();
  if (f.draftGoal == null) f.draftGoal = f.runId ? "" : f.goal || $<HTMLTextAreaElement>("#prompt")?.value.trim() || "";
  showPanel("work", "modes");
  queueMicrotask(() => $("#menu-gear [aria-checked=true]")?.focus({ preventScroll: true }));
}

export async function previewVoiceFleet(input: {projectId: string; threadId: string; prompt: string; independentReview?: boolean; worktree?: string}): Promise<boolean> {
  if (!ownerAvailable() || state.projectId !== input.projectId || state.threadId !== input.threadId ||
      (input.worktree && input.worktree !== state.worktree)) {
    toast("The voice target changed. Return to the original chat and try again.", true);
    return false;
  }
  return previewFleet(input.prompt, false, input.independentReview ?? false);
}

export async function previewFleet(raw: string, fromComposer = false, voiceReview?: boolean): Promise<boolean> {
  const goal = raw.trim();
  const original = current();
  if (preparing || original.busy) return false;
  if (state.demo) { toast("Assignment routing needs a connected project. Demo mode cannot start a team.", true); return false; }
  if (!goal) { toast("Add a goal for the team.", true); $("#fleet-goal")?.focus(); return false; }
  if (!activeProject() || activeProject()?.archived || missingWorktree()) { toast("Choose an active Git project and working copy.", true); return false; }
  if (running()) { toast("Wait for this task to finish before preparing another team.", true); return false; }
  const independentReview = voiceReview ?? modeOptions().independentReview;
  const options = { ...original.options };
  const identity = assignedIdentity();
  const thread = state.threadId;
  preparing = true;
  try {
    if (original.preview && !original.runId && goal === original.goal && voiceReview === undefined && !original.edit) {
      showPanel("work", "fleet");
      if (original.changed || !original.checked) return checkTeam(original, true);
      return true;
    }
    if (original.edit || (original.preview && !original.runId)) {
      if (!await confirmBox("Replace the proposed team?", "This creates a fresh proposal. Unsaved assignment changes will be lost.", "Replace team") ||
          !owns(original) || identity !== assignedIdentity()) return false;
    }
    if (!await ensureTaskThread(goal) || !ownerAvailable() || (thread && identity !== assignedIdentity())) {
      toast("Check the destination and wait for chat settings to finish loading.", true);
      return false;
    }
    const f = newState();
    Object.assign(f, { options, goal, review: independentReview, composerGoal: fromComposer ? goal : "" });
    modeOptions().independentReview = independentReview;
    fleet = f;
    showPanel("work", "fleet");
    return await checkTeam(f, false);
  } finally { preparing = false; }
}

// Only send editable assignment inputs. A server-selected model stays automatic
// until the user deliberately pins it. Include the pin even if eligibility changed.
function assignment(w: Worker): Assignment {
  return { id: w.id, name: w.name, role: w.role, folder: w.folder, task: w.task, check: w.check,
    dependsOn: w.dependsOn ?? [], readOnly: !!w.readOnly, requiredTools: w.requiredTools ?? [], pin: w.pin ?? null };
}
function decision(p: FleetPreview): string {
  // New previews reserve new checkout names. Compare the source checkout,
  // scopes and actual routing choices, not the random future checkout suffix.
  return JSON.stringify([p.projectId, p.threadId, p.worktree, p.branch, p.baseCommit, p.reviewVersion, p.shieldMode, p.effort, p.goal,
    p.maxParallel, p.ramCap, p.maxCalls, p.maxMinutes, p.localOnly, p.independentReview, p.stopOnBlocker, p.reviewer,
    p.workers.map(w => [assignment(w), w.selected, w.cost, w.tools])]);
}
const selectedModel = (w: Worker) => modelOf(w);
function safePreview(p: FleetPreview) {
  return !!p?.ready && !!p.approvalId && !!p.expiresAtMs && p.expiresAtMs > Date.now() && !p.blockers.length &&
    p.workers.length > 0 && !!roleGroups(p.workers) && p.workers.every(w => {
      const m = selectedModel(w);
      return !needsHelp(w) && !!m && (!p.localOnly || m.provider === "local") &&
        (!w.pin || (w.pin.provider === m.provider && w.pin.model === m.model)) &&
        p.models.some(c => c.provider === m.provider && c.model === m.model && c.eligible);
    }) && (!p.independentReview || (!!p.reviewer && (!p.localOnly || p.reviewer.provider === "local")));
}
function matches(team: Team) {
  return team?.projectId === state.projectId && team.threadId === state.threadId &&
    (team.worktree || "main") === state.worktree && Array.isArray(team.workers) && ownerAvailable();
}

async function checkTeam(f: FleetState, recheck: boolean) {
  if (!owns(f) || f.busy || f.runId || f.edit || !ownerAvailable() || running()) return false;
  const identity = assignedIdentity();
  const before = f.preview;
  const compare = !!before && !f.changed;
  f.busy = true; f.checked = false; f.message = ""; window.clearTimeout(timer);
  update();
  try {
    const p = await post<FleetPreview>("/api/fleet/preview", {
      projectId: state.projectId, threadId: state.threadId, goal: f.goal, ...f.options, independentReview: f.review,
      reviewer: f.review ? f.reviewer ?? null : null, workers: f.workers.map(assignment),
    });
    if (!owns(f)) return false;
    if (assignedIdentity() !== identity || !matches(p) || p.goal !== f.goal || !p.workers.length || !Array.isArray(p.models) ||
        !Array.isArray(p.blockers) || p.localOnly !== f.options.localOnly || p.independentReview !== f.review) {
      throw new Error("The destination or request changed. Prepare the team again.");
    }
    f.preview = p; f.workers = p.workers; f.identity = identity;
    f.options = { maxCalls: p.maxCalls, maxMinutes: p.maxMinutes, maxParallel: p.maxParallel, localOnly: p.localOnly, stopOnBlocker: p.stopOnBlocker };
    if (!p.workers.some(w => w.id === f.selected)) f.selected = (p.workers.find(needsHelp) ?? p.workers[0]).id;
    const drift = compare && decision(before!) !== decision(p);
    f.changed = false;
    f.checked = recheck && !drift && safePreview(p);
    if (drift) f.message = "The routing or checkout changed. Review the updated team and recheck.";
    else if (p.ready && !safePreview(p)) f.message = "The proposed team could not be validated. Recheck the models and permissions.";
    if (f.checked) timer = window.setTimeout(() => {
      if (owns(f) && f.checked && !f.runId) { f.checked = false; f.message = "Approval expired. Recheck the team."; update(); }
    }, Math.max(0, p.expiresAtMs! - Date.now()));
    return true;
  } catch (error) {
    if (owns(f)) f.message = (error as Error).message;
    return false;
  } finally {
    f.busy = false;
    if (owns(f)) update();
  }
}

function canStart(f: FleetState): boolean {
  const p = f.preview;
  return !!p && !f.busy && !f.runId && !f.edit && !f.changed && f.checked && matches(p) &&
    f.identity === assignedIdentity() && safePreview(p) && !running() && !state.demo;
}
async function startFleet(f: FleetState) {
  if (!owns(f) || !activeFleet() || !canStart(f)) { update(); return; }
  const p = f.preview!;
  const sentOptions = modeOptions();
  f.busy = true; f.checked = false; f.message = "";
  window.clearTimeout(timer);
  update();
  try {
    const { run } = await post<{ run: ThreadRun }>("/api/fleet/start",
      { projectId: p.projectId, threadId: p.threadId, approvalId: p.approvalId, confirmed: true });
    if (!run?.id?.startsWith("run_fleet_") || (run.threadId && run.threadId !== p.threadId)) throw new Error("Start unconfirmed. Check this chat before trying again.");
    consumeOptions(sentOptions);
    if (!owns(f)) { void loadThreads(); return; }
    f.runId = run.id; f.draftGoal = "";
    if (f.composerGoal) clearStartedGoal(f.composerGoal);
    registerRun({ ...run, threadId: p.threadId, gear: "VectoHive", status: run.status || "running",
      outputText: run.outputText ?? "", toolEvents: run.toolEvents ?? [], workerEvents: run.workerEvents ?? [] });
    emit("thread", "composer");
    void loadThreads(); void loadWork();
  } catch (error) {
    if (owns(f)) {
      f.message = error instanceof ApiError && !error.status ? "Start unconfirmed. Check this chat before trying again." : (error as Error).message;
      void refreshMessages();
    }
  } finally {
    f.busy = false;
    if (owns(f)) { update(); if (f.runId) void refreshRun(f); }
  }
}

async function refreshRun(f: FleetState) {
  if (!owns(f) || !f.runId || polling === f || f.busy) return;
  polling = f;
  window.clearTimeout(timer);
  try {
    const run = await get<FleetRun>(`/api/fleet/runs/${encodeURIComponent(f.runId)}`);
    if (!owns(f)) return;
    if (!matches(run) || run.id !== f.runId) throw new Error("This team belongs to another chat or working copy.");
    f.run = run; f.workers = run.workers; f.goal = run.goal;
    if (!f.workers.some(w => w.id === f.selected)) f.selected = (f.workers.find(needsHelp) ?? f.workers[0])?.id ?? "";
    f.message = "";
  } catch (error) {
    if (owns(f)) f.message = (error as Error).message;
  } finally {
    if (polling === f) polling = null;
    if (owns(f)) {
      update();
      if (activeFleet() && !f.message && f.run?.status === "running") timer = window.setTimeout(() => void refreshRun(f), 2000);
    }
  }
}

async function stopTeam(f: FleetState, id?: string) {
  const run = f.run;
  const worker = id && run?.workers.find(w => w.id === id);
  if (f.busy || !run || !matches(run) || run.status !== "running" || (id && !worker)) return;
  const target = worker ? worker.name + " · " + worker.folder : run.goal;
  if (!await confirmBox(worker ? "Stop this assignment?" : "Stop the entire team?", target, worker ? "Stop assignment" : "Stop all") ||
      !owns(f) || !activeFleet() || !f.run || f.run.id !== run.id || !matches(f.run) || f.run.status !== "running" ||
      (worker && !f.run.workers.some(w => w.id === id && w.name === worker.name && w.folder === worker.folder && ["running", "queued"].includes(w.status ?? "")))) return;
  f.busy = true; update();
  try {
    if (worker) {
      const reply = await post(`/api/fleet/runs/${encodeURIComponent(run.id)}/workers/${encodeURIComponent(worker.id)}/stop`,
        { projectId: run.projectId, threadId: run.threadId, confirmed: true });
      if (!reply?.ok) throw new Error("Stop unconfirmed. Refresh team status.");
    } else await post(`/api/threads/${encodeURIComponent(run.threadId)}/runs/${encodeURIComponent(run.id)}/cancel`, {});
    if (owns(f)) toast("Stop requested. Refreshing team status.");
  } catch (e) { toast((e as Error).message, true); }
  finally { f.busy = false; if (owns(f)) { update(); void refreshRun(f); } }
}

function invalidate(f: FleetState) {
  if (!f.runId) {
    f.checked = false;
    f.changed = true;
    f.message = "";
    window.clearTimeout(timer);
  }
}

function beginEdit(f: FleetState, worker?: Worker) {
  if (!activeFleet() || f.busy || f.runId || f.edit) return;
  if (!worker && f.workers.length >= 32) return;
  const id = "agent-" + crypto.randomUUID().slice(0, 12);
  f.edit = worker ? assignment(worker) : {
    id, name: "", role: "", folder: "", task: "", check: "", readOnly: f.options.localOnly || state.shield === "Plan",
    requiredTools: [], dependsOn: [], pin: null,
  };
  f.checked = false;
  redrawFocus(worker ? "#fleet-task" : "#fleet-name");
}

function saveEdit(f: FleetState) {
  const edit = f.edit;
  if (!edit || !activeFleet() || f.busy || f.runId) return;
  for (const input of $$<HTMLInputElement>("#fleet-form [required]")) {
    input.setCustomValidity(input.value.trim() ? "" : tr("Complete this field."));
    if (!input.reportValidity()) return;
  }
  const worker = { ...edit };
  for (const k of ["name", "role", "folder", "task", "check"] as const) worker[k] = worker[k].trim();
  if (f.workers.some(w => w.id !== edit.id && w.name.toLowerCase() === worker.name.toLowerCase())) {
    toast("Use a unique owner name.", true); $("#fleet-name")?.focus(); return;
  }
  const exists = f.workers.some(w => w.id === edit.id);
  const workers = exists ? f.workers.map(w => w.id === edit.id ? worker : w) : [...f.workers, worker];
  if (!roleGroups(workers)) { toast("Choose dependencies that do not form a cycle.", true); return; }
  f.workers = workers; f.selected = worker.id; f.edit = undefined;
  invalidate(f);
  redrawFocus("[data-act=fleet-recheck]");
}

function selectModel(f: FleetState, value: string): ModelRef | null {
  if (!value) return null;
  const model = f.preview?.models[Number(value)];
  return model ? { provider: model.provider, model: model.model } : null;
}
function fieldChanged(event: Event) {
  const el = event.target as HTMLInputElement;
  if (!el.closest?.(".vc-work-page") || !["modes", "fleet"].includes(state.workPage ?? "")) return;
  const f = current();
  if (f.busy) return;
  if (el.id === "fleet-goal") { f.draftGoal = el.value; return; }
  if (el.id === "mode-hold") { modeOptions().hold = el.checked; return; }
  if (el.id === "mode-review" || el.id === "fleet-review") {
    modeOptions().independentReview = el.checked;
    f.review = el.checked;
    if (f.preview && !f.runId) invalidate(f);
    update(); return;
  }
  const limit = el.dataset.limit as keyof Limits;
  if (limit) {
    if (el.type === "number" && event.type !== "change") return;
    if (limit === "localOnly" || limit === "stopOnBlocker") f.options[limit] = el.checked;
    else if (el.validity.valid && Number.isInteger(el.valueAsNumber)) f.options[limit] = el.valueAsNumber;
    else { el.value = String(f.options[limit]); toast("Use a whole number within the allowed range.", true); }
    if (f.preview) invalidate(f);
    update(); return;
  }
  if (el.id === "fleet-reviewer") {
    f.reviewer = selectModel(f, el.value);
    invalidate(f); update(); return;
  }
  if (!f.edit) return;
  const key = el.dataset.assignment;
  switch (key) {
    case "name": case "role": case "task": case "folder": case "check":
      f.edit[key] = el.value; el.setCustomValidity(""); break;
    case "readOnly": f.edit.readOnly = el.checked; break;
    case "tools": f.edit.requiredTools = el.value.split(",").map(t => t.trim()).filter(Boolean); break;
    case "pin": f.edit.pin = selectModel(f, el.value); break;
    case "dependency":
      f.edit.dependsOn = $$<HTMLInputElement>("#fleet-form [data-assignment=dependency]:checked").map(v => v.value); break;
  }
}

function leaveWorkingModes(focus = false) {
  showPanel("work");
  if (focus) {
    state.rpExpanded = false;
    document.body.classList.remove("m-rp");
    emit("nav");
    queueMicrotask(() => focusPrompt());
  }
}
export function initFleet() {
  document.addEventListener("input", fieldChanged);
  document.addEventListener("change", e => {
    const input = e.target as HTMLInputElement;
    if (input.type === "number" || input.tagName === "SELECT") fieldChanged(e);
  });
  document.addEventListener("keydown", e => {
    if (e.defaultPrevented || e.isComposing || document.querySelector(".overlay-bg, dialog[open]")) return;
    const el = e.target as HTMLElement;
    if (!el.closest(".vc-work-page")) return;
    if (el.closest("#menu-gear")) {
      const buttons = $$("#menu-gear [role=radio]");
      const n = buttons.indexOf(el);
      const next = { ArrowDown: n + 1, ArrowUp: n - 1, ArrowLeft: n - 1, ArrowRight: n + 1, Home: 0, End: buttons.length - 1 }[e.key];
      if (next !== undefined && buttons.length) {
        e.preventDefault();
        const b = buttons[(next + buttons.length) % buttons.length];
        b.focus(); b.click();
      }
    }
    if (e.key === "Escape" && !el.matches("select")) {
      e.preventDefault();
      if (current().edit && activeFleet()) { current().edit = undefined; redrawFocus("[data-act=fleet-edit]"); }
      else { leaveWorkingModes(); queueMicrotask(() => $("#gear-btn")?.focus()); }
    }
  });
  let owner = workOwner();
  const sync = () => {
    if (workOwner() !== owner) {
      owner = workOwner();
      state.workPage = null;
      window.clearTimeout(timer); fleet = undefined;
    }
    if (state.rpTab !== "work") state.workPage = null;
    $("#gear-btn")?.setAttribute("aria-expanded", String(workVisible() && state.workPage === "modes"));
    if (activeFleet() && fleet?.runId && !fleet.busy && !polling) void refreshRun(fleet);
  };
  on("nav", sync); on("rp", sync);
  on("composer", () => {
    if (fleet?.preview && !fleet.runId && fleet.identity !== assignedIdentity() && !fleet.busy) {
      fleet.checked = false;
      fleet.message = "The chat settings changed. Review the team and recheck.";
    }
    if (workVisible() && (state.workPage === "modes" || state.workPage === "fleet")) update();
  });
  acts["pick-gear"] = b => {
    if (current().busy) return;
    const id = b.dataset.id!;
    if (!validGear(id)) return;
    if (id !== state.gear) setGear(id);
    update();
    const choice = b.closest(".vc-conduct") ? ".vc-conduct" : "#menu-gear";
    $(`${choice} [data-id="${id}"]`)?.focus({ preventScroll: true });
  };
  acts["modes-close"] = () => leaveWorkingModes();
  acts["modes-compose"] = () => leaveWorkingModes(true);
  acts["fleet-preview"] = async () => {
    const f = current();
    if (f.busy || state.gear !== "VectoHive") return;
    await previewFleet(f.draftGoal ?? "");
  };
  acts["fleet-recheck"] = async () => { if (activeFleet()) await checkTeam(current(), true); };
  acts["fleet-start"] = () => startFleet(current());
  acts["fleet-view"] = b => {
    const f = current();
    const id = b.dataset.id;
    if (!f.edit && (id === "map" || id === "activity" || id === "list")) {
      f.panel = id; redrawFocus(`[data-act=fleet-view][data-id="${id}"]`);
    }
  };
  acts["fleet-member"] = b => {
    const f = current(), w = f.workers.find(w => w.id === b.dataset.id);
    if (!w || f.edit) return;
    f.selected = w.id; update();
    $(".fleet-detail")?.scrollIntoView({ block: "nearest" });
  };
  acts["fleet-edit"] = () => { const f = current(); beginEdit(f, f.workers.find(w => w.id === f.selected)); };
  acts["fleet-add"] = () => beginEdit(current());
  acts["fleet-save"] = () => saveEdit(current());
  acts["fleet-cancel-edit"] = () => { current().edit = undefined; redrawFocus("[data-act=fleet-edit]"); };
  acts["fleet-remove"] = async () => {
    const f = current(), w = f.workers.find(w => w.id === f.selected);
    if (!w || f.busy || f.edit || f.runId || f.workers.length <= 1) return;
    if (f.workers.some(other => other.dependsOn?.includes(w.id))) {
      toast("Remove this assignment from its dependents first.", true); return;
    }
    if (!await confirmBox("Remove this assignment?", w.name + " · " + w.task, "Remove") || !owns(f) || f.busy || f.runId) return;
    f.workers = f.workers.filter(v => v.id !== w.id); f.selected = f.workers[0].id;
    invalidate(f); redrawFocus("[data-act=fleet-edit]");
  };
  acts["fleet-run"] = b => {
    const runId = b.dataset.id;
    if (!ownerAvailable() || !runId?.startsWith("run_fleet_") ||
        !state.runs.some(r => r.id === runId && r.threadId === state.threadId)) return;
    const f = newState(); f.runId = runId; fleet = f;
    showPanel("work", "fleet");
    void refreshRun(f);
  };
  acts["fleet-refresh"] = () => refreshRun(current());
  acts["fleet-stop"] = b => stopTeam(current(), b.dataset.id);
}

export function renderFleet(host: HTMLElement) {
  const f = current();
  const modes = state.workPage === "modes";
  const page = modes ? "modes" : "fleet";
  if (f.edit && host.querySelector("#fleet-form") && activeFleet()) return;
  if (!f.runId && f.checked && f.identity !== assignedIdentity()) f.checked = false;
  paintWorkPage(host, page, modes ? modesHtml(f) : fleetHtml(f, canStart(f)));
}
