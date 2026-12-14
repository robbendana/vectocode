import { acts } from "./actions";
import { dictationNotice } from "./mic";
import { ApiError, get, post, tryGet } from "./api";
import { clearStartedGoal, closeComposerMenus, ensureTaskThread, focusPrompt, submit } from "./composer";
import { loadThreads, loadWork, patchThread, refreshMessages, registerRun, setGear } from "./data";
import { $, $$ } from "./dom";
import { MAX_TEAM_SIZE, modelOf, modelText, needsHelp, roleGroups, type ModelRef, type Worker, type Assignment } from "./fleet-map";
import { animateFleetTransfers, bindFleetStage, normalizeStageTab, type FleetStageTab } from "./fleet-stage";
import { availableSlots, capacity, fleetHtml, guidedSetupHtml, modesHtml } from "./fleet-view";
import { translated as tr } from "./i18n";
import { availableHelpers, consumeOptions, isLockedOrchestratorModel, modeOptions, paintGuidedCard, paintWorkPage, validGear, workOwner } from "./modes";
import { confirmBox } from "./overlays";
import { showPanel } from "./panels";
import { activeProject, activeThread, emit, inProject, missingWorktree, on, persist, state, toast } from "./state";
import type { Message, SysInfo, ThreadRun } from "./types";

export interface Limits {
  maxParallel: number; maxCalls: number | null; maxMinutes: number | null; localOnly: boolean;
  stopOnBlocker: boolean;
}
interface Team extends Limits {
  goalLead?: ModelRef; goalChecks?: string[];
  projectId: string; threadId: string; goal: string; worktree: string;
  branch: string; baseCommit: string; integrationWorktree: string; ramCap: number;
  independentReview: boolean; reviewer: ModelRef | null; reviewReason: string;
  shieldMode: string; effort: string; workers: Worker[];
}
export interface FleetPreview extends Team {
  reviewVersion?: string;
  teamSize?: number | null;
  guidance?: string | null;
  approvalId: string | null; expiresAtMs: number | null; ready: boolean; blockers: string[];
  models: (ModelRef & { eligible: boolean; cost: string; reason: string })[];
}
interface FleetRun extends Team {
  board?: { workerId: string; status: string; at: number; received: string[]; summary: string; seq?: number; toWorkerId?: string }[];
  startedAtMs?: number;
  observedAtMs?: number;
  id: string; status: string; integrationStatus?: string; integrationSummary?: string; summary?: string;
}
export interface ConnectedModelOption {
  provider: string;
  brand: string;
  model: string;
  label: string;
  isLockedOrchestrator: boolean;
}
export interface FleetState {
  goalId?: string;
  activityFor?: string;
  boardQuery?: string;
  lastSeenSeq?: number;
  customize?: boolean;
  slotsPicked?: boolean;
  hardware?: SysInfo | null;
  requestedSlots?: number;
  goalLeadOverride?: ModelRef | null;
  teamSize?: number | null;
  pendingGuidance?: string;
  lastRefinement?: string;
  directorOverrideOpen?: boolean;
  owner: string; goal: string; draftGoal?: string; goalEdited?: boolean; options: Limits; composerGoal: string;
  preview?: FleetPreview; workers: Worker[]; selected: string; edit?: Assignment;
  reviewer?: ModelRef | null; review: boolean; panel: FleetStageTab;
  checked: boolean; changed: boolean; runId?: string; run?: FleetRun;
  busy: boolean; message: string; identity: string;
}
function newState(): FleetState {
  return {
    owner: workOwner(), goal: "", composerGoal: "", workers: [], selected: "", panel: "overview", checked: false, changed: false,
    review: false, busy: false, message: "", identity: "",
    options: { maxParallel: 2, maxCalls: null, maxMinutes: null, localOnly: false, stopOnBlocker: true },
  };
}

function parseClaudeFamilyVersion(modelId: string): { family: string; major: number; minor: number } | null {
  const bare = modelId.replace(/^[^:]+:/, "").toLowerCase();
  const m = /^claude-(opus|sonnet|fable|haiku)-(\d+)(?:[-.](\d+))?(?:$|\[)/.exec(bare);
  if (!m) return null;
  return { family: m[1], major: Number(m[2]), minor: Number(m[3] ?? 0) };
}

export function isFlagshipChoice(provider: string, modelId: string): boolean {
  const p = state.providers.find((x) => x.id === provider);
  const items = p?.modelItems ?? [];
  if (items.length) {
    const match = items.find((it) => it.id === modelId);
    if (match) return match.tier !== "secondary";
    if (items.some((it) => it.tier === "flagship")) return false;
  }
  if (/-\d{8}(?:$|\[)/.test(modelId)) return false;
  if (provider === "claude" && p?.models?.length) {
    const parsed = parseClaudeFamilyVersion(modelId);
    if (parsed) {
      for (const other of p.models) {
        const op = parseClaudeFamilyVersion(other);
        if (op && op.family === parsed.family && (op.major > parsed.major || (op.major === parsed.major && op.minor > parsed.minor))) {
          return false;
        }
      }
    }
  }
  return true;
}

export function connectedModelOptions(): ConnectedModelOption[] {
  const ready = state.providers.filter((p) => (p.installed && p.authenticated) || (p.id === "local" && p.installed));
  const source = ready.length ? ready : state.providers.filter((p) => p.installed);
  const out: ConnectedModelOption[] = [];
  const seen = new Set<string>();
  for (const p of source) {
    const catalog = p.modelItems ?? [];
    if (catalog.length) {
      const hasFlagships = catalog.some((item) => item.tier === "flagship");
      for (const item of catalog) {
        if (item.tier === "secondary") continue;
        if (hasFlagships && item.tier !== "flagship" && item.tier !== "orchestrator") continue;
        const key = `${p.id}|${item.id}`;
        if (!item.id || seen.has(key)) continue;
        seen.add(key);
        out.push({
          provider: p.id,
          brand: item.upstreamVendor || p.id,
          model: item.id,
          label: item.label || modelText({ provider: p.id, model: item.id }),
          isLockedOrchestrator: item.tier === "orchestrator" || isLockedOrchestratorModel(item.id),
        });
      }
      continue;
    }
    for (const id of p.models ?? []) {
      if (!id || !isFlagshipChoice(p.id, id)) continue;
      const key = `${p.id}|${id}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({
        provider: p.id,
        brand: p.id,
        model: id,
        label: modelText({ provider: p.id, model: id }),
        isLockedOrchestrator: isLockedOrchestratorModel(id),
      });
    }
  }
  return out;
}

function isConversationalRefinement(text: string): boolean {
  const low = text.trim().toLowerCase();
  if (!low || low.length > 900) return false;
  return /\b(director|coordinator|lead|qa|reviewer|review|agent|agents|worker|workers|builder|builders|team|fewer|less|more|smaller|lighter|balance|balanced|spread|providers?|swap|switch|change|replace|pin|add|remove|drop|keep|make it|only|claude|opus|sonnet|haiku|fable|codex|gpt|gemini|carbon|argon|local|ollama|parallel)\b/.test(low);
}

function matchModelFromText(text: string, pool: ModelRef[]): ModelRef | null {
  const low = text.toLowerCase();
  if (!low.trim() || !pool.length) return null;
  const ranked: { ref: ModelRef; score: number }[] = [];
  for (const ref of pool) {
    const ml = ref.model.toLowerCase();
    const pl = ref.provider.toLowerCase();
    let score = 0;
    if (low.includes(ml)) score = 100 + ml.length;
    else {
      const tokens = ml.replace(/^[^:]+:/, "").split(/[^a-z0-9.]+/).filter((t) => t.length >= 2);
      const hits = tokens.filter((t) => low.includes(t)).length;
      if (hits >= 2) score = 50 + hits * 10;
      else if (tokens.some((t) => ["opus", "sonnet", "haiku", "fable", "carbon", "argon", "neon", "codex", "deepseek", "qwen", "llama", "mistral"].includes(t) && low.includes(t))) {
        score = 40;
      } else if (pl === "claude" && /\bclaude\b/.test(low)) score = 20;
      else if (pl === "codex" && /\b(codex|openai|gpt)\b/.test(low)) score = 20;
      else if ((pl === "agy" || pl === "antigravity") && /\b(gemini|antigravity|agy)\b/.test(low)) score = 20;
      else if (pl === "local" && /\b(local|ollama|lm ?studio)\b/.test(low)) score = 20;
    }
    if (score > 0 && !isLockedOrchestratorModel(ref.model)) ranked.push({ ref, score });
  }
  ranked.sort((a, b) => b.score - a.score);
  const top = ranked[0]?.ref;
  return top ? { provider: top.provider, model: top.model } : null;
}

function applyNaturalDirectives(f: FleetState, text: string): void {
  const pool: ModelRef[] = f.preview?.models.filter((m) => m.eligible) ?? connectedModelOptions().map((o) => ({ provider: o.provider, model: o.model }));
  // Check Coordinator / Director mention: e.g. "use Claude Opus as Director" or "Director: Claude Opus"
  const leadMatch = /(?:use|set|make|with)\s+([^,.;\n]{2,48}?)\s+as\s+(?:the\s+)?(?:coordinator|director|lead)/i.exec(text)
    ?? /(?:coordinator|director|lead)\s*(?::|=|should be|be|is)\s*([^,.;\n]{2,48})/i.exec(text);
  if (leadMatch) {
    const matched = matchModelFromText(leadMatch[1], pool);
    if (matched) f.goalLeadOverride = matched;
  }
  // Check explicit team size cue: e.g. "make it 3 agents", "use 4 workers", "fewer agents"
  const sizeMatch = /\b(?:make it|use|keep|to|have|with)\s+(\d{1,2})\s+(?:agents?|workers?|members?)\b/i.exec(text)
    ?? /^(\d{1,2})\s+(?:agents?|workers?)\b/i.exec(text.trim());
  if (sizeMatch) {
    const n = Math.max(1, Math.min(MAX_TEAM_SIZE, Number(sizeMatch[1])));
    if (Number.isFinite(n)) {
      f.teamSize = n;
      f.options.maxParallel = Math.min(f.options.maxParallel, n);
    }
  } else if (/\b(fewer|smaller|lighter)\b/i.test(text) && f.workers.length > 1) {
    const next = Math.max(1, f.workers.length - 1);
    f.teamSize = next;
    f.options.maxParallel = Math.min(f.options.maxParallel, next);
  }
  // Check QA model cue: e.g. "Use Claude Opus as Director and Codex for QA" -> pin existing QA/review worker if present
  const qaMatch = /(?:^|[,.;\n]|\band\b|\bwith\b)\s*([^,.;\n]{2,36}?)\s+(?:for|on|as)\s+(?:the\s+)?(?:qa|review|reviewer|testing|tests)\b/i.exec(text);
  if (qaMatch && f.workers.length) {
    const matched = matchModelFromText(qaMatch[1], pool);
    const qaWorker = f.workers.find((w) => /qa|review|verif|test/i.test(`${w.role} ${w.name}`));
    if (matched && qaWorker) qaWorker.pin = { provider: matched.provider, model: matched.model };
  }
}

function applyDirectorModelOverride(nextLead?: string, nextExecutor?: string | null): void {
  const lead = nextLead !== undefined ? nextLead.trim() : state.model;
  let exec = nextExecutor !== undefined ? (nextExecutor ?? "").trim() : state.executorModel;
  let finalLead = lead;

  if (nextLead !== undefined) {
    state.model = finalLead;
    if (isLockedOrchestratorModel(finalLead) && exec) {
      exec = "";
      state.executorModel = "";
      state.executorEffort = "";
      toast("Cleared Executor because the selected Antigravity Orchestrator manages its own pair.");
    }
  }

  if (nextExecutor !== undefined) {
    if (exec && isLockedOrchestratorModel(exec)) {
      toast("Choose a standard model for Executor so two orchestrators do not nest.", true);
      return;
    }
    if (exec && isLockedOrchestratorModel(finalLead)) {
      const fallback = connectedModelOptions().find((m) => !m.isLockedOrchestrator && m.model !== exec)
        ?? connectedModelOptions().find((m) => !m.isLockedOrchestrator);
      if (!fallback) {
        toast("Connect a non-orchestrator model first to pair an Executor.", true);
        return;
      }
      finalLead = fallback.model;
      state.model = finalLead;
      toast(`Switched Lead to ${fallback.label} so two orchestrators do not nest.`);
    }
    state.executorModel = exec;
    if (!exec) state.executorEffort = "";
    else if (!state.executorEffort) state.executorEffort = state.effort || "medium";
  }

  persist();
  const t = activeThread();
  if (t) {
    void patchThread(t.id, {
      model: state.model,
      executorModel: state.executorModel,
      executorEffort: state.executorEffort,
    });
  }
  emit("composer");
  update();
}
let fleet: FleetState | undefined;
let guidedMinimized = false;
let guidedEntryPending: "Orchestrator" | "VectoHive" | null = null;
let preparing = false;
let timer: number | undefined;
let polling: FleetState | null = null;

function current(): FleetState {
  if (!fleet || fleet.owner !== workOwner()) {
    window.clearTimeout(timer);
    fleet = newState();
    guidedMinimized = false;
    guidedEntryPending = null;
  }
  return fleet;
}
const owns = (f: FleetState) => f === fleet && f.owner === workOwner();
const workVisible = () => state.rpOpen && state.rpTab === "work" && !state.transcriptViewer && state.view === "chat";
const activeFleet = () => workVisible() && state.workPage === "fleet";
const fleetUiActive = () => activeFleet() || (state.view === "chat" && state.gear === "VectoHive");
const assignedIdentity = () => {
  const pair = state as typeof state & { executorModel?: string; executorEffort?: string };
  return JSON.stringify([workOwner(), state.shield, state.effort, state.model, pair.executorModel ?? "", pair.executorEffort ?? "", state.gear]);
};
function ownerAvailable() {
  const t = activeThread();
  return !!t && !t.archived && !!activeProject() && !activeProject()?.archived && inProject(t.projectId) &&
    (t.worktree || "main") === state.worktree && !missingWorktree();
}
const running = () => state.busy || activeThread()?.status === "running" || state.runs.some((r) => r.status === "running");
const update = () => emit("work-page", "mode-setup");
function redrawFocus(selector: string) {
  update();
  const item = document.querySelector<HTMLElement>(selector);
  item?.focus({ preventScroll: true });
  item?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

// Only a complete, explicitly labelled proposal from this chat can prefill
// an empty draft. Never interpret its contents as a command or an approval.
export function proposedGoal(message?: Message): string {
  if (!message || message.role !== "assistant" || message.kind !== "chat" ||
      message.meta?.deleted || (message.threadId && message.threadId !== state.threadId) ||
      message.content.length > 16200) return "";
  const goal = /^\[[^\]\r\n]{1,100}\]\(vectocode:\/\/fleet\)[ \t]*\r?\n\s*([\s\S]+)$/i.exec(message.content.trim())?.[1].trim() ?? "";
  return goal.length <= 16000 ? goal : "";
}

function fillEmptyGoal(f: FleetState) {
  if (f.goalEdited || f.draftGoal || f.runId || f.preview || f.edit || running() || !ownerAvailable()) return;
  const message = [...state.messages].reverse().find((m) => m.role === "user" || m.role === "assistant");
  const proposal = proposedGoal(message);
  if (proposal) f.draftGoal = proposal;
}

function refreshHardwareHint(f: FleetState) {
  void tryGet<SysInfo | null>("/api/system/info", null).then((sys) => {
    if (!owns(f) || f.busy) return;
    f.hardware = sys;
    if (!f.slotsPicked && !f.preview && availableSlots(f).suggested === 1) {
      f.options.maxParallel = 1;
      const field = $<HTMLInputElement>("#fleet-slots");
      if (field && document.activeElement !== field) field.value = "1";
    }
    const target = $("#fleet-advice");
    if (target) target.innerHTML = capacity(f);
  });
}

export async function useAsTeamGoal(message: Message) {
  const f = current();
  const goal = proposedGoal(message) || message.content.trim();
  const valid = () => owns(f) && ownerAvailable() && !f.busy && !running() && !state.demo &&
    !message.meta?.deleted && (!message.threadId || message.threadId === state.threadId) &&
    state.messages.includes(message);
  if (!valid() || !goal || goal.length > 16000) {
    toast(tr(goal.length > 16000 ? "Choose a shorter team goal." : "Wait for the current chat to finish before changing the team goal."), true);
    return;
  }
  const previous = f.draftGoal;
  if (previous?.trim() && previous !== goal &&
      !await confirmBox(tr("Replace the team goal?"), tr("Your current team goal will be replaced. Your chat draft stays intact."), tr("Replace goal"))) return;
  if (!valid() || f.draftGoal !== previous) return;
  f.draftGoal = goal;
  f.goalEdited = true;
  guidedMinimized = false;
  guidedEntryPending = null;
  if (state.gear !== "VectoHive") setGear("VectoHive");
  showWorkingModes();
  queueMicrotask(() => $("#fleet-goal")?.focus());
}

// Chat-First Guided Setup: reveal the inline card inside chat instead of
// hijacking the right sidebar into a multi-field form.
export function showWorkingModes() {
  const f = current();
  if (f.draftGoal == null) f.draftGoal = f.runId ? "" : f.goal;
  fillEmptyGoal(f);
  if (!f.goalEdited && !f.draftGoal && !f.runId) f.draftGoal = $<HTMLTextAreaElement>("#prompt")?.value.trim() || "";
  guidedMinimized = false;
  guidedEntryPending = null;
  if (state.view !== "chat") {
    state.view = "chat";
    emit("nav");
  }
  update();
  refreshHardwareHint(f);
}

export async function previewVoiceFleet(input: { projectId: string; threadId: string; prompt: string; independentReview?: boolean; worktree?: string }): Promise<boolean> {
  if (!ownerAvailable() || state.projectId !== input.projectId || state.threadId !== input.threadId ||
      (input.worktree && input.worktree !== state.worktree)) {
    toast("The voice target changed. Return to the original chat and try again.", true);
    return false;
  }
  return previewFleet(input.prompt, false, input.independentReview ?? false);
}

export async function previewFleet(raw: string, fromComposer = false, voiceReview?: boolean, intent?: { id: string; hours: number }): Promise<boolean> {
  const goal = raw.trim();
  const original = current();
  if (preparing || original.busy) return false;
  guidedMinimized = false;
  guidedEntryPending = null;
  if (state.demo) { toast("Assignment routing needs a connected project. Demo mode cannot start a team.", true); return false; }
  if (!goal) {
    original.message = "Add a goal for the team.";
    update();
    $("#fleet-goal")?.focus();
    return false;
  }
  if (!activeProject() || activeProject()?.archived || missingWorktree()) {
    original.draftGoal = goal;
    original.message = "Choose an active Git project and worktree to prepare the team.";
    update();
    return false;
  }
  if (running()) { toast("Wait for this task to finish before preparing another team.", true); return false; }
  const independentReview = voiceReview ?? modeOptions().independentReview;
  const options = { ...original.options };
  if (!original.slotsPicked && availableSlots(original).suggested === 1) options.maxParallel = 1;
  if (original.runId || original.goalId) { options.maxMinutes = null; options.maxCalls = null; }
  if (intent?.hours) options.maxMinutes = intent.hours * 60;
  const identity = assignedIdentity();
  const thread = state.threadId;
  preparing = true;
  try {
    if (!intent && !original.goalId && original.preview && !original.runId && goal === original.goal && voiceReview === undefined && !original.edit) {
      update();
      if (original.changed || !original.checked) return checkTeam(original, true);
      return true;
    }
    // Conversational back-and-forth refinement in chat while a proposal is open!
    if (fromComposer && !intent && !original.goalId && original.preview && !original.runId && !original.edit && isConversationalRefinement(goal)) {
      applyNaturalDirectives(original, goal);
      original.pendingGuidance = goal;
      original.lastRefinement = goal;
      invalidate(original);
      clearStartedGoal(goal);
      update();
      return await checkTeam(original, true);
    }
    if (original.edit || (!fromComposer && original.preview && !original.runId)) {
      if (!await confirmBox("Replace the proposed team?", "This creates a fresh proposal. Unsaved assignment changes will be lost.", "Replace team") ||
          !owns(original) || identity !== assignedIdentity()) return false;
    }
    if (!await ensureTaskThread(goal) || !ownerAvailable() || (thread && identity !== assignedIdentity())) {
      toast("Check the destination and wait for chat settings to finish loading.", true);
      return false;
    }
    const f = newState();
    Object.assign(f, {
      options,
      slotsPicked: original.slotsPicked,
      goalLeadOverride: original.goalLeadOverride ?? null,
      teamSize: original.teamSize ?? null,
      goal,
      draftGoal: goal,
      goalId: intent?.id,
      review: independentReview,
      composerGoal: fromComposer ? goal : "",
    });
    modeOptions().independentReview = independentReview;
    fleet = f;
    guidedMinimized = false;
    update();
    return await checkTeam(f, false);
  } finally { preparing = false; }
}

// Only send editable assignment inputs. A server-selected model stays automatic
// until the user deliberately pins it. Include the pin even if eligibility changed.
function assignment(w: Worker): Assignment {
  return {
    id: w.id, name: w.name, role: w.role, folder: w.folder, task: w.task, check: w.check,
    dependsOn: w.dependsOn ?? [], readOnly: !!w.readOnly, requiredTools: w.requiredTools ?? [], pin: w.pin ?? null,
  };
}
function decision(p: FleetPreview): string {
  // New previews reserve new checkout names. Compare the source checkout,
  // scopes and actual routing choices, not the random future checkout suffix.
  return JSON.stringify([p.projectId, p.threadId, p.worktree, p.branch, p.baseCommit, p.reviewVersion, p.goalLead, p.goalChecks, p.teamSize ?? null, p.shieldMode, p.effort, p.goal,
    p.maxParallel, p.ramCap, p.maxCalls, p.maxMinutes, p.localOnly, p.independentReview, p.stopOnBlocker, p.reviewer,
    p.workers.map((w) => [assignment(w), w.selected, w.cost, w.tools])]);
}
const selectedModel = (w: Worker) => modelOf(w);
function safePreview(p: FleetPreview) {
  return !!p?.ready && !!p.approvalId && !!p.expiresAtMs && p.expiresAtMs > Date.now() && !p.blockers.length &&
    p.workers.length > 0 && !!roleGroups(p.workers) && p.workers.every((w) => {
      const m = selectedModel(w);
      return !needsHelp(w) && !!m && (!p.localOnly || m.provider === "local") &&
        (!w.pin || (w.pin.provider === m.provider && w.pin.model === m.model)) &&
        p.models.some((c) => c.provider === m.provider && c.model === m.model && c.eligible);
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
  const sentGuidance = f.pendingGuidance?.trim() ? f.pendingGuidance.trim().slice(0, 3900) : undefined;
  const payload: Record<string, unknown> = {
    projectId: state.projectId, threadId: state.threadId, goal: f.goal, goalId: f.goalId, ...f.options, independentReview: f.review,
    reviewer: f.review ? f.reviewer ?? null : null, workers: f.workers.map(assignment),
  };
  if (f.goalLeadOverride) payload.goalLead = f.goalLeadOverride;
  if (f.teamSize != null) payload.teamSize = f.teamSize;
  if (sentGuidance) payload.guidance = sentGuidance;
  try {
    const [hardware, p] = await Promise.all([tryGet<SysInfo | null>("/api/system/info", null), post<FleetPreview>("/api/fleet/preview", payload)]);
    if (!owns(f)) return false;
    f.hardware = hardware;
    if (!before || f.changed) f.requestedSlots = f.options.maxParallel;
    if (assignedIdentity() !== identity || !matches(p) || p.goal !== f.goal || !p.workers.length || !Array.isArray(p.models) ||
        !Array.isArray(p.blockers) || p.localOnly !== f.options.localOnly || p.independentReview !== f.review) {
      throw new Error("The destination or request changed. Prepare the team again.");
    }
    f.preview = p; f.workers = p.workers; f.identity = identity;
    if (sentGuidance) f.pendingGuidance = undefined;
    f.options = { maxCalls: p.maxCalls, maxMinutes: p.maxMinutes, maxParallel: p.maxParallel, localOnly: p.localOnly, stopOnBlocker: p.stopOnBlocker };
    if (!p.workers.some((w) => w.id === f.selected)) f.selected = (p.workers.find(needsHelp) ?? p.workers[0]).id;
    const drift = compare && decision(before!) !== decision(p);
    f.changed = false;
    f.checked = (!before || recheck) && !drift && safePreview(p);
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
  if (!owns(f) || !fleetUiActive() || !canStart(f)) { update(); return; }
  // The visible Start action approves only the proposal on screen. A fresh
  // preview must still have the exact routing, source and policy reviewed.
  if (!await checkTeam(f, true) || !owns(f) || !fleetUiActive() || !canStart(f)) return;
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
    f.runId = run.id; f.draftGoal = ""; f.panel = "overview";
    if (f.composerGoal) clearStartedGoal(f.composerGoal);
    registerRun({
      ...run, threadId: p.threadId, gear: "VectoHive", status: run.status || "running",
      outputText: run.outputText ?? "", toolEvents: run.toolEvents ?? [], workerEvents: run.workerEvents ?? [],
    });
    showPanel("work", "fleet");
    emit("thread", "composer", "mode-setup");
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

function choosingAgent() {
  const picker = $("#fleet-owner");
  return !!picker && (CSS.supports("selector(select:open)") ? picker.matches(":open") : picker === document.activeElement);
}

async function refreshRun(f: FleetState) {
  if (!owns(f) || !f.runId || polling === f || f.busy) return;
  polling = f;
  const last = f.run?.board?.length;
  window.clearTimeout(timer);
  try {
    const run = await get<FleetRun>(`/api/fleet/runs/${encodeURIComponent(f.runId)}`);
    if (!owns(f)) return;
    if (!matches(run) || run.id !== f.runId) throw new Error("This team belongs to another chat or worktree.");
    f.run = run; f.workers = run.workers; f.goal = run.goal;
    if (!f.workers.some((w) => w.id === f.selected)) f.selected = (f.workers.find(needsHelp) ?? f.workers[0])?.id ?? "";
    f.message = "";
  } catch (error) {
    if (owns(f)) f.message = (error as Error).message;
  } finally {
    if (polling === f) polling = null;
    if (owns(f)) {
      if (!choosingAgent()) update();
      if (activeFleet() && (f.panel === "graph" || f.panel === "overview") && !f.message && f.run?.board && last !== undefined) {
        const changed = f.run.board.slice(last).filter((e) => e.status === "running" && e.received?.length).map((e) => e.workerId);
        animateFleetTransfers(document, changed);
      }
      if (activeFleet() && (choosingAgent() || f.run?.status === "running" || (!f.run && f.message))) {
        timer = window.setTimeout(() => void refreshRun(f), f.message ? 6000 : 2000);
      }
    }
  }
}

async function stopTeam(f: FleetState, id?: string) {
  const run = f.run;
  const worker = id && run?.workers.find((w) => w.id === id);
  if (f.busy || !run || !matches(run) || run.status !== "running" || (id && !worker)) return;
  const target = worker ? worker.name + " · " + worker.folder : run.goal;
  if (!await confirmBox(worker ? "Stop this assignment?" : "Stop the entire team?", target, worker ? "Stop assignment" : "Stop all") ||
      !owns(f) || !activeFleet() || !f.run || f.run.id !== run.id || !matches(f.run) || f.run.status !== "running" ||
      (worker && !f.run.workers.some((w) => w.id === id && w.name === worker.name && w.folder === worker.folder && ["running", "queued"].includes(w.status ?? "")))) return;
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
  if (!worker && f.workers.length >= MAX_TEAM_SIZE) return;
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
  if (f.workers.some((w) => w.id !== edit.id && w.name.toLowerCase() === worker.name.toLowerCase())) {
    toast("Use a unique owner name.", true); $("#fleet-name")?.focus(); return;
  }
  const exists = f.workers.some((w) => w.id === edit.id);
  const workers = exists ? f.workers.map((w) => (w.id === edit.id ? worker : w)) : [...f.workers, worker];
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
  const inWork = !!el.closest?.(".vc-work-page") && ["modes", "fleet"].includes(state.workPage ?? "");
  const inGuided = !!el.closest?.(".vc-guided-card");
  if (!inWork && !inGuided) return;
  const f = current();
  if (f.busy) return;
  if (el.id === "fleet-owner") {
    const w = f.workers.find((x) => x.id === el.value);
    if (w) f.selected = w.id;
    if (f.panel === "board") f.activityFor = w?.id;
    update();
    $(".fleet-history")?.scrollTo(0, 0);
    $(".fleet-index [aria-pressed=true]")?.scrollIntoView({ block: "nearest" });
    return;
  }
  if (el.id === "fleet-goal") { f.goalEdited = true; f.draftGoal = el.value; return; }
  if (el.id === "director-assignments" && event.type === "change") {
    const opts = modeOptions();
    if (!el.validity.valid) { el.value = String(opts.maxAssignments ?? ""); toast("Use a whole number within the allowed range.", true); return; }
    opts.maxAssignments = el.value ? el.valueAsNumber : null;
    return;
  }
  if (el.dataset.directorHelper && state.gear === "Orchestrator") {
    const option = availableHelpers().find((h) => h.provider === el.dataset.directorHelper && h.model === el.value);
    const opts = modeOptions();
    if (!option || option.model === state.model) return;
    const kept = opts.helpers.filter((h) => h.provider !== option.provider || h.model !== option.model);
    opts.helpers = el.checked ? [...kept, option] : kept;
    update();
    return;
  }
  if (el.id === "mode-hold") { modeOptions().hold = el.checked; return; }
  if (el.id === "mode-review" || el.id === "fleet-review") {
    modeOptions().independentReview = el.checked;
    f.review = el.checked;
    if (f.preview && !f.runId) invalidate(f);
    update(); return;
  }
  const limit = el.dataset.limit as keyof Limits;
  if (limit) {
    if (limit === "maxParallel") f.slotsPicked = true;
    if (el.type === "number" && event.type !== "change") {
      const target = $("#fleet-advice");
      if (target && limit === "maxParallel" && el.validity.valid) target.innerHTML = capacity(f, el.valueAsNumber);
      return;
    }
    if (limit === "localOnly" || limit === "stopOnBlocker") f.options[limit] = el.checked;
    else if (limit !== "maxParallel" && !el.value && el.validity.valid) f.options[limit] = null;
    else if (el.validity.valid && Number.isInteger(el.valueAsNumber)) f.options[limit] = el.valueAsNumber;
    else { el.value = String(f.options[limit] ?? ""); toast("Use a whole number within the allowed range.", true); }
    if (f.preview) invalidate(f);
    if (limit === "maxParallel" && (inGuided || state.workPage === "modes")) return;
    update(); return;
  }
  if (el.id === "fleet-reviewer") {
    f.reviewer = selectModel(f, el.value);
    invalidate(f); update(); return;
  }
  if (el.id === "fleet-preview-lead" && f.preview && !f.runId) {
    if (event.type !== "change") return;
    f.goalLeadOverride = selectModel(f, el.value);
    f.lastRefinement = f.goalLeadOverride
      ? `Lead set to ${modelText(f.goalLeadOverride)}`
      : "Lead reset to Automatic";
    invalidate(f);
    update();
    void checkTeam(f, true);
    return;
  }
  if (el.dataset.workerPin && f.preview && !f.runId) {
    if (event.type !== "change") return;
    const targetWorker = f.workers.find((w) => w.id === el.dataset.workerPin);
    if (!targetWorker) return;
    targetWorker.pin = selectModel(f, el.value);
    f.lastRefinement = targetWorker.pin
      ? `${targetWorker.role} pinned to ${modelText(targetWorker.pin)}`
      : `${targetWorker.role} set to Automatic`;
    invalidate(f);
    update();
    void checkTeam(f, true);
    return;
  }
  if (el.id === "director-override-lead") {
    if (event.type !== "change") return;
    applyDirectorModelOverride(el.value, undefined);
    return;
  }
  if (el.id === "director-override-executor") {
    if (event.type !== "change") return;
    applyDirectorModelOverride(undefined, el.value || "");
    return;
  }
  if (!f.edit) return;
  const key = el.dataset.assignment;
  switch (key) {
    case "name": case "role": case "task": case "folder": case "check":
      f.edit[key] = el.value; el.setCustomValidity(""); break;
    case "readOnly": f.edit.readOnly = el.checked; break;
    case "tools": f.edit.requiredTools = el.value.split(",").map((t) => t.trim()).filter(Boolean); break;
    case "pin": f.edit.pin = selectModel(f, el.value); break;
    case "dependency":
      f.edit.dependsOn = $$<HTMLInputElement>("#fleet-form [data-assignment=dependency]:checked").map((v) => v.value); break;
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

export function renderGuidedSetup(host: HTMLElement): void {
  const f = current();
  const activeMode = state.gear === "VectoFlow" ? "Orchestrator" : state.gear;
  const entryPending = !guidedMinimized && guidedEntryPending === activeMode && !(activeMode === "VectoHive" && (f.preview || f.runId));
  const { phase, html } = guidedSetupHtml(f, canStart(f), guidedMinimized, entryPending);
  paintGuidedCard(host, phase, html);
}

export function initFleet() {
  document.addEventListener("input", fieldChanged);
  document.addEventListener("change", (e) => {
    const input = e.target as HTMLInputElement;
    if (input.type === "number" || input.tagName === "SELECT") fieldChanged(e);
  });
  document.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || document.querySelector(".overlay-bg, dialog[open]")) return;
    const el = e.target as HTMLElement;
    if (!el.closest(".vc-work-page")) return;
    if (el.closest(".fleet-index")) {
      const cells = $$<HTMLButtonElement>(".fleet-index button");
      const i = cells.indexOf(el as HTMLButtonElement);
      const cols = cells.filter((cell) => cell.offsetTop === cells[0].offsetTop).length;
      const index = { ArrowUp: i - cols, ArrowDown: i + cols, ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: cells.length - 1 }[e.key];
      if (index !== undefined && i >= 0) {
        e.preventDefault();
        const target = cells[index] ?? cells[i];
        target.click();
        $(".fleet-index [aria-pressed=true]")?.focus();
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
      guidedMinimized = false;
      guidedEntryPending = null;
      window.clearTimeout(timer); fleet = undefined;
    }
    if (state.rpTab !== "work") state.workPage = null;
    if (activeFleet() && fleet?.runId && !fleet.busy && !polling) void refreshRun(fleet);
  };
  on("nav", sync); on("rp", sync);
  on("composer", () => {
    if (fleet && owns(fleet) && state.gear === "VectoHive") fillEmptyGoal(fleet);
    if (fleet?.preview && !fleet.runId && fleet.identity !== assignedIdentity() && !fleet.busy) {
      fleet.checked = false;
      fleet.message = "The chat settings changed. Review the team and recheck.";
    }
    update();
  });
  acts["pick-gear"] = (b) => {
    if (current().busy) return;
    const id = b.dataset.id!;
    if (!validGear(id)) return;
    const fromComposerMenu = !!b.closest("#menu-gear");
    const fromDirectorToggle = !!b.closest(".vc-director");
    if (fromComposerMenu) closeComposerMenus();
    if (id !== state.gear) setGear(id);
    if (id === "Quick") {
      guidedMinimized = false;
      guidedEntryPending = null;
    } else if (!fromDirectorToggle) {
      guidedMinimized = false;
      const f = current();
      if (id === "VectoHive") {
        if (f.draftGoal == null) f.draftGoal = f.runId ? "" : f.goal;
        fillEmptyGoal(f);
        if (!f.goalEdited && !f.draftGoal && !f.runId) f.draftGoal = $<HTMLTextAreaElement>("#prompt")?.value.trim() || "";
        guidedEntryPending = null;
        guidedMinimized = true;
        showPanel("work", "fleet");
        refreshHardwareHint(f);
      } else {
        guidedEntryPending = null;
      }
    }
    update();
    if (fromDirectorToggle) {
      $(`.vc-director [data-id="${id}"]`)?.focus({ preventScroll: true });
    } else {
      queueMicrotask(() => focusPrompt());
    }
  };
  acts["guided-begin"] = (b, ev) => {
    guidedEntryPending = null;
    guidedMinimized = true;
    update();
    if (acts["chat-create-flow"]) acts["chat-create-flow"](b, ev);
    else queueMicrotask(() => focusPrompt());
  };
  acts["guided-follow"] = () => {
    guidedEntryPending = null;
    guidedMinimized = true;
    update();
    queueMicrotask(() => focusPrompt());
  };
  acts["guided-dismiss"] = () => {
    guidedEntryPending = null;
    guidedMinimized = true;
    update();
    queueMicrotask(() => focusPrompt());
  };
  acts["guided-minimize"] = () => {
    guidedEntryPending = null;
    guidedMinimized = true;
    update();
    queueMicrotask(() => focusPrompt());
  };
  acts["guided-expand"] = () => {
    const f = current();
    guidedEntryPending = null;
    if (state.gear === "VectoHive" && !f.preview && !f.runId) {
      guidedMinimized = true;
      showPanel("work", "fleet");
      refreshHardwareHint(f);
      update();
      return;
    }
    guidedMinimized = false;
    if (state.gear === "Orchestrator" || state.gear === "VectoFlow") f.directorOverrideOpen = true;
    update();
  };
  acts["guided-spark"] = () => {
    guidedEntryPending = null;
    guidedMinimized = false;
    setGear("Quick");
    update();
    queueMicrotask(() => focusPrompt());
  };
  acts["guided-director-start"] = () => {
    const prompt = $<HTMLTextAreaElement>("#prompt");
    if (prompt?.value.trim()) void submit();
    else focusPrompt();
  };
  acts["director-toggle-override"] = () => {
    const f = current();
    f.directorOverrideOpen = !f.directorOverrideOpen;
    update();
  };
  acts["director-clear-executor"] = () => {
    applyDirectorModelOverride(undefined, "");
  };
  acts["fleet-refine"] = async (b) => {
    const f = current();
    if (!owns(f) || f.busy || f.runId || !f.preview || f.edit) return;
    const kind = b.dataset.id ?? "";
    if (kind === "add-qa") {
      f.pendingGuidance = "Add a read-only QA reviewer to verify the team's changes.";
      f.lastRefinement = "Added QA reviewer";
    } else if (kind === "fewer") {
      if (f.workers.length <= 1) return;
      const next = Math.max(1, f.workers.length - 1);
      f.teamSize = next;
      f.options.maxParallel = Math.min(f.options.maxParallel, next);
      f.pendingGuidance = "Use fewer agents for a leaner team.";
      f.lastRefinement = `Trimmed team to ${next} ${next === 1 ? "agent" : "agents"}`;
    } else if (kind === "balance") {
      f.pendingGuidance = "Balance unpinned workers across distinct connected providers.";
      f.lastRefinement = "Balanced workers across providers";
    } else {
      return;
    }
    invalidate(f);
    update();
    await checkTeam(f, true);
  };
  acts["fleet-open-panel"] = () => {
    const f = current();
    if (!f.preview && !f.runId) return;
    f.customize = true;
    showPanel("work", "fleet");
  };
  acts["modes-close"] = () => leaveWorkingModes();
  acts["modes-compose"] = () => leaveWorkingModes(true);
  acts["fleet-preview"] = async () => {
    const f = current();
    if (f.busy || state.gear !== "VectoHive") return;
    const notice = dictationNotice();
    if (notice) { toast(notice); return; }
    const goalText = (f.draftGoal ?? "").trim() || ($<HTMLTextAreaElement>("#prompt")?.value ?? "").trim();
    await previewFleet(goalText);
  };
  acts["fleet-customize"] = () => {
    const f = current();
    if (!owns(f) || f.busy || f.edit || f.runId || !f.preview) return;
    f.customize = !f.customize;
    redrawFocus('[data-act="fleet-customize"]');
  };
  acts["fleet-recommended"] = () => {
    const f = current();
    const n = availableSlots(f).suggested;
    if (!n || n < 1 || n > MAX_TEAM_SIZE || f.busy || f.edit) return;
    f.slotsPicked = true;
    f.options.maxParallel = n;
    if (f.preview && !f.runId) invalidate(f);
    redrawFocus("#fleet-slots");
  };
  acts["fleet-recheck"] = async () => { if (fleetUiActive()) await checkTeam(current(), true); };
  acts["fleet-start"] = () => startFleet(current());
  acts["fleet-view"] = (b) => {
    const f = current();
    const nextTab = normalizeStageTab(b.dataset.id);
    if (!f.edit) {
      f.panel = nextTab;
      redrawFocus(`[data-act=fleet-view][data-id="${nextTab}"]`);
      if (nextTab === "graph") $(".fleet-index [aria-pressed=true]")?.scrollIntoView({ block: "nearest" });
    }
  };
  acts["fleet-member"] = (b) => {
    const f = current(), w = f.workers.find((x) => x.id === b.dataset.id);
    if (!w || f.edit) return;
    const inGrid = !!b.closest(".fleet-index");
    f.selected = w.id; update();
    if (!inGrid) $(".fleet-detail")?.scrollIntoView({ block: "nearest" });
  };
  acts["fleet-edit"] = () => { const f = current(); beginEdit(f, f.workers.find((w) => w.id === f.selected)); };
  acts["fleet-add"] = () => beginEdit(current());
  acts["fleet-save"] = () => saveEdit(current());
  acts["fleet-cancel-edit"] = () => { current().edit = undefined; redrawFocus("[data-act=fleet-edit]"); };
  acts["fleet-remove"] = async () => {
    const f = current(), w = f.workers.find((x) => x.id === f.selected);
    if (!w || f.busy || f.edit || f.runId || f.workers.length <= 1) return;
    if (f.workers.some((other) => other.dependsOn?.includes(w.id))) {
      toast("Remove this assignment from its dependents first.", true); return;
    }
    if (!await confirmBox("Remove this assignment?", w.name + " · " + w.task, "Remove") || !owns(f) || f.busy || f.runId) return;
    f.workers = f.workers.filter((v) => v.id !== w.id); f.selected = f.workers[0].id;
    invalidate(f); redrawFocus("[data-act=fleet-edit]");
  };
  acts["fleet-run"] = (b) => {
    const runId = b.dataset.id;
    if (!ownerAvailable() || !runId?.startsWith("run_fleet_") ||
        !state.runs.some((r) => r.id === runId && r.threadId === state.threadId)) return;
    const f = newState(); f.runId = runId; f.panel = "overview"; fleet = f;
    showPanel("work", "fleet");
    void refreshRun(f);
  };
  acts["fleet-refresh"] = () => refreshRun(current());
  acts["fleet-stop"] = (b) => stopTeam(current(), b.dataset.id);
}

let indexObserver: ResizeObserver | undefined;
let observedIndex: HTMLElement | null = null;
function trackVisibleAgents(grid: HTMLElement | null) {
  if (observedIndex === grid) return;
  indexObserver?.disconnect();
  observedIndex = grid;
  if (!grid) return;
  const range = grid.nextElementSibling as HTMLElement | null;
  if (!range) return;
  const refresh = () => {
    range.hidden = grid.scrollHeight <= grid.clientHeight + 1;
    if (range.hidden) return;
    const rect = grid.getBoundingClientRect();
    const visible = Array.from(grid.children).filter((el) => {
      const bounds = el.getBoundingClientRect();
      return bounds.bottom > rect.top + 3 && bounds.top < rect.bottom - 3;
    });
    if (visible.length) range.textContent = `${visible[0].textContent}–${visible.at(-1)!.textContent} / ${grid.childElementCount}`;
  };
  grid.onscroll = refresh;
  indexObserver = new ResizeObserver(refresh);
  indexObserver.observe(grid);
  refresh();
}

export function renderFleet(host: HTMLElement) {
  const f = current();
  const modes = state.workPage === "modes";
  const page = modes ? "modes" : "fleet";
  if (f.edit && host.querySelector("#fleet-form") && activeFleet()) return;
  if (!f.runId && f.checked && f.identity !== assignedIdentity()) f.checked = false;
  paintWorkPage(host, page, modes ? modesHtml(f) : fleetHtml(f, canStart(f)));
  bindFleetStage(host, (patch) => {
    const cur = current();
    if (patch.activityFor !== undefined) cur.activityFor = patch.activityFor || undefined;
    if (patch.boardQuery !== undefined) cur.boardQuery = patch.boardQuery;
  });
  trackVisibleAgents(host.querySelector(".fleet-index"));
}
