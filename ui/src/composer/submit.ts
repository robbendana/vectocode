import { converting, documentChips, imagePayload, pictures, rememberPictures } from "../attachments";
import { $ } from "../dom";
import {
  state, emit, persist, toast, activeThread, activeProject, missingWorktree, inProject,
  isThreadRunning, setPendingSubmit, syncBusyState,
} from "../state";
import { post, ApiError } from "../api";
import { acts } from "../actions";
import {
  createThread, forkThread, openThread, refreshThread, refreshMessages, loadThreads, loadWorktrees, patchThread, loadWork, registerRun, chatDefaultsPending,
} from "../data";
import type { Gear, Shield } from "../types";
import { openShortcuts, openAddProject, askText, openPalette, confirmBox, openCommandResult } from "../overlays";
import { openWorkItem, showPanel } from "../panels";
import { openScheduleSection } from "../schedules-view";
import { dictationNotice } from "../mic";
import { acceptSpokenRequest, spokenRequest } from "../duet";
import { abandonVoiceStart, afterVoiceCommand, haltVoiceInput, voiceRequestEpoch } from "../voice";
import { loadSettings } from "../settings-store";
import { availableHelpers, consumeOptions, isLockedOrchestratorModel, modeOptions, validGear } from "../modes";
import { previewFleet } from "../fleet";
import { checkCurrentProject } from "../project-checks";
import { openRunPlan, openRunChecks } from "../verification";
import { prepareMediaSend } from "../media-share";
import { translated as tr } from "../i18n";
import { clearModelExecutorOnLocked, EFFORTS } from "./model-picker";
import { draftRoute, getDisplayedDraft, insertPluginDraft, savedDrafts, setDisplayedDraft } from "./attachments";
import { sendSteerOrQueue, type RunSendMode } from "./steer-queue";
import { buildChatCreatePrompt, canon, closeSuggest, formatGuidedMarker, localFallback, runForkFlow } from "./slash-commands";

export interface SubmitHost {
  getEl: () => HTMLElement | null;
  getTa: () => HTMLTextAreaElement | null;
  autosize: () => void;
  setDraft: (value: string) => void;
  focusPrompt: () => void;
  updateMenus: () => void;
  updateCommandState: () => void;
  renderComposer: () => void;
  closeMenus: (except?: string) => void;
  shieldOrder: readonly Shield[];
}

let host: SubmitHost = {
  getEl: () => null,
  getTa: () => null,
  autosize: () => {},
  setDraft: () => {},
  focusPrompt: () => {},
  updateMenus: () => {},
  updateCommandState: () => {},
  renderComposer: () => {},
  closeMenus: () => {},
  shieldOrder: ["Guarded", "Balanced", "Full Auto", "Plan"],
};

export function bindSubmitHost(next: SubmitHost): void {
  host = next;
}

const fleetInterviewThreads = new Set<string>();
const FLEET_LAUNCH_INTENT = /\b(make|build|start|launch|create|run)\b.*\bfleet\b/i;
const FLEET_DISCUSSION_INTENT =
  /\?\s*$|^(?:recommend|suggest|advise|brainstorm|discuss|compare|explain|help me (?:pick|choose|plan|decide)|let'?s (?:plan|discuss|talk|brainstorm|figure out))\b|\b(?:recommend|suggest|pick|choose)\s+(?:a\s+|the\s+|best\s+)?(?:team|models?|roles?|agents?|split|setup)\b/i;

export function clearFleetInterview(threadId = state.threadId): void {
  if (threadId) fleetInterviewThreads.delete(threadId);
}

export function isFleetInterviewActive(): boolean {
  if (!state.threadId || state.gear !== "VectoHive") return false;
  if (document.querySelector(".fleet-brief, .fleet-live")) {
    fleetInterviewThreads.delete(state.threadId);
    return false;
  }
  return fleetInterviewThreads.has(state.threadId);
}

export async function openFleetPreview(
  raw: string,
  fromComposer = false,
  voiceReview?: boolean,
  intent?: { id: string; hours: number }
): Promise<boolean> {
  clearFleetInterview();
  showPanel("work", "fleet");
  const ok = await previewFleet(raw, fromComposer, voiceReview, intent);
  if (state.gear === "VectoHive") showPanel("work", "fleet");
  return ok;
}

let updatingTarget = false;
let submitting = false;

export async function updateTarget(change: { shieldMode: Shield } | { worktree: string }): Promise<boolean> {
  if (updatingTarget || submitting) return false;
  const before = getDisplayedDraft();
  const t = activeThread();
  updatingTarget = true;
  try {
    if (t && !await patchThread(t.id, change)) return false;
    if (getDisplayedDraft() !== before || draftRoute() !== before) return false;
    if ("shieldMode" in change) state.shield = change.shieldMode;
    else {
      state.worktree = change.worktree;
      persist();
      emit("worktree-reset", "files", "changes");
    }
    emit("composer", "context");
    return true;
  } finally {
    updatingTarget = false;
  }
}

export async function createWorktree(): Promise<void> {
  host.closeMenus();
  const root = host.getEl();
  const ta = host.getTa();
  const project = activeProject();
  if (!project || project.archived) {
    toast("Choose a project folder first.", true);
    if (!state.projects.some((p) => !p.archived)) openAddProject();
    else if (ta?.isConnected && !state.rpExpanded && !document.body.classList.contains("m-rp") && root) $("#project-btn", root)?.click();
    return;
  }
  const before = draftRoute();
  const raw = await askText(`New worktree in ${project.name}`, `Start from ${project.defaultBranch || "main"}. Configured setup scripts will run in the new worktree. Enter a short name, for example fix-login.`, { okLabel: "Create worktree" });
  if (!raw || before !== draftRoute()) return;
  const name = raw.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 48);
  if (!name || name === "main" || state.worktrees.some((w) => w.name === name)) {
    toast("Choose an unused name with letters, numbers, hyphens or underscores.", true);
    return;
  }
  try {
    const result = await post<{ worktree: { name: string }; hookResults?: { exitCode: number }[] }>(
      `/api/projects/${project.id}/worktrees`, { name, baseBranch: project.defaultBranch || "main", runSetup: true });
    const created = result.worktree?.name;
    if (!created) throw new Error("The engine did not confirm the new worktree.");
    if (state.projectId === project.id) await loadWorktrees();
    if (result.hookResults?.some((hook) => hook.exitCode !== 0)) {
      toast("The worktree was created, but setup failed. Check the setup script before switching.", true);
      return;
    }
    if (before !== draftRoute() || !state.worktrees.some((w) => w.name === created) || !await updateTarget({ worktree: created })) {
      toast("The worktree was created. Select it from the worktree menu when ready.");
      return;
    }
    toast(`Worktree "${created}" is ready.`);
  } catch (error) {
    toast((error as Error).message, true);
  }
}

// Fleet previews and media selections need a real destination before dispatch.
// Carry the unsent draft across this one transition only.
export async function ensureTaskThread(goal: string): Promise<boolean> {
  if (getDisplayedDraft() !== draftRoute() || updatingTarget || (!state.threadId && chatDefaultsPending)) return false;
  if (state.threadId) return true;
  const before = getDisplayedDraft();
  const thread = await createThread(goal);
  if (!thread || getDisplayedDraft() !== before || before !== draftRoute() ||
      !inProject(thread.projectId) || (thread.worktree || "main") !== state.worktree) return false;
  state.threadId = thread.id;
  state.messages = [];
  state.view = "chat";
  setDisplayedDraft(draftRoute());
  emit("nav", "threads", "thread", "projects", "composer");
  return true;
}

export async function submit(runModeOverride?: RunSendMode): Promise<void> {
  if (submitting) return;
  const ta = host.getTa();
  if (!ta) return;
  const pending = dictationNotice();
  if (pending) { toast(pending); return; }
  if (state.projectId && !activeProject()) {
    toast("Project unavailable. Reload the project list or choose a different folder.", true);
    return;
  }
  if (updatingTarget || (!state.threadId && chatDefaultsPending)) {
    toast("Wait for chat settings to finish loading, then send again.", true);
    return;
  }
  if (missingWorktree()) {
    toast("This worktree is unavailable. Choose another folder to continue.", true);
    return;
  }
  const owner = activeThread();
  if (getDisplayedDraft() !== draftRoute() || (state.threadId && (!owner || !inProject(owner.projectId) ||
      (owner.worktree || "main") !== state.worktree))) {
    toast("The chat changed. Check the destination and send again.", true);
    return;
  }
  const raw = ta.value;
  const text = raw.trim();
  if (converting()) { toast("Wait for the files to finish loading.", true); return; }
  const hasQuotes = state.chips.some((c) => ["quote", "document", "picture"].includes(c.kind));
  if (!text && !hasQuotes) {
    if (state.chips.length) toast("Add a message for these references.", true);
    return;
  }
  const command = text.startsWith("/") || text.startsWith("!") || text === "?";
  if (command && state.chips.length) {
    toast("Commands cannot include attachments. Remove them or send a message.", true);
    return;
  }
  const sent = { route: getDisplayedDraft(), chips: [...state.chips] };
  closeSuggest();
  submitting = true;
  let ok = false;
  try {
    if (!command && state.gear === "VectoHive") {
      const directFleetLaunch = FLEET_LAUNCH_INTENT.test(text);
      const discussOnly = !directFleetLaunch && (isFleetInterviewActive() || FLEET_DISCUSSION_INTENT.test(text));
      if (!discussOnly) {
        if (state.chips.length) toast("Fleet accepts a text goal. Keep these attachments for a separate message.", true);
        else await openFleetPreview(text, true);
        return;
      }
    }
    if (command && /^\/(?:goal|lead|director|spark|path|fleet)\s+\S/i.test(text) && !state.threadId) {
      const request = text.replace(/^\/\S+\s+/, "");
      if (/^\/goal\s+(?:resume|pause|edit|clear|status)$/i.test(text)) { toast("Open the chat with your goal first.", true); return; }
      const options = modeOptions();
      if (!await ensureTaskThread(request) || ta.value !== raw) return;
      sent.route = getDisplayedDraft();
      if (options.lead === state.model && options.shield === state.shield) {
        Object.assign(modeOptions(), { helpers: options.helpers, independentReview: options.independentReview, hold: options.hold });
      }
    }
    if (command) ok = await runInput(text);
    else ok = await sendChat(text, sent, undefined, text, undefined, state.gear === "VectoHive" ? "Quick" : undefined, runModeOverride);
  } finally {
    submitting = false;
  }
  const remaining = (chips: typeof state.chips) => chips.filter((chip) => !sent.chips.includes(chip));
  if (getDisplayedDraft() !== sent.route) {
    const draft = savedDrafts.get(sent.route);
    if (ok && draft) {
      if (draft.text === raw) draft.text = "";
      draft.chips = remaining(draft.chips);
      if (!draft.text && !draft.chips.length) savedDrafts.delete(sent.route);
    }
    return;
  }
  if (ok) {
    state.chips = remaining(state.chips);
    host.renderComposer();
    if (ta.value === raw) {
      ta.value = "";
      host.autosize();
      host.updateCommandState();
    }
  } else {
    host.updateMenus();
    ta.focus();
  }
}

export interface ReplyTarget {
  projectId: string; threadId: string; worktree: string;
  messageId: string; selection: string; expectedContent: string;
}

// An anchored reply is a new turn in the selected conversation. Share the
// send lock and run handling, leaving the composer and its attachments alone.
export async function sendReply(reply: ReplyTarget, note: string): Promise<boolean> {
  const owner = activeThread();
  const source = state.messages.find((m) => m.id === reply.messageId);
  if (submitting || updatingTarget || isThreadRunning(owner?.id)) {
    toast("Wait for the current task to finish before replying.", true); return false;
  }
  if (!owner || owner.archived || !inProject(owner.projectId) || (owner.worktree || "main") !== reply.worktree ||
      reply.projectId !== (state.projectId || "default") || owner.id !== reply.threadId ||
      state.worktree !== reply.worktree || missingWorktree() || (state.projectId && (!activeProject() || activeProject()?.archived)) ||
      !source || source.content !== reply.expectedContent || (source.threadId && source.threadId !== owner.id) ||
      !["assistant", "user"].includes(source.role) || !note.trim() || !reply.selection.trim() || getDisplayedDraft() !== draftRoute()) {
    toast("The message or chat changed. Select the passage again.", true); return false;
  }
  if (state.gear === "VectoHive" || modeOptions().independentReview || modeOptions().helpers.length) {
    toast("Use Quote in chat to include this passage in a team task or review.", true); return false;
  }
  const cleanSelection = reply.selection.replace(/\r\n?/g, "\n");
  const cleanReply: ReplyTarget = { ...reply, selection: cleanSelection };
  const content = "> " + cleanSelection.split("\n").join("\n> ") + "\n\n" + note.trim();
  submitting = true;
  try { return await sendChat(content, { route: getDisplayedDraft(), chips: [] }, cleanReply); }
  finally { submitting = false; }
}

async function sendChat(
  textIn: string,
  sent: { route: string; chips: typeof state.chips },
  replyTo?: ReplyTarget,
  commandText = textIn,
  goalId?: string,
  gearOverride?: Gear,
  runModeOverride?: RunSendMode
): Promise<boolean> {
  const ta = host.getTa();
  const { model } = state;
  const pending = !replyTo && dictationNotice();
  if (pending) { toast(pending); return false; }
  const spokenTicket = replyTo ? undefined : spokenRequest(textIn);
  if ((goalId || commandText !== textIn) && (isThreadRunning() || (ta && ta.value.trim() !== commandText))) {
    toast("Check the task and wait for this chat to be idle.", true); return false;
  }
  const options = modeOptions();
  const rawGear = gearOverride ?? state.gear;
  const gear: Gear = rawGear === "Orchestrator" && !goalId && !options.helpers.length ? "Quick" : rawGear;
  const independentReview = options.independentReview;
  const requirePlanApproval = gear === "VectoFlow" && options.hold;
  const prevChips = sent.chips;
  const docs = documentChips(prevChips), photos = pictures(prevChips);
  let text = textIn || (docs.length ? "Read the attached documents." : photos.length ? "Review the attached images." : "");
  let t = activeThread();
  const helpers = options.helpers;
  if (helpers.length && (isThreadRunning(t?.id) || prevChips.length || !!replyTo)) {
    toast("Send a separate text request to the lead and helpers in an idle chat.", true);
    return false;
  }
  const mentions = prevChips.filter((c) => !["quote", "media", "document", "picture"].includes(c.kind)).map((c) => c.value);
  const quotes = prevChips.filter((c) => c.kind === "quote").map((c) => "> " + (c.text ?? c.label).replace(/\r\n?/g, "\n").replace(/\n/g, "\n> "));
  if (quotes.length) text = quotes.join("\n\n") + (text ? "\n\n" + text : "");
  if ((docs.length || photos.length) && isThreadRunning(t?.id)) {
    toast("These files are ready. Send them when the current reply finishes.", true); return false;
  }
  if (photos.length && !t) {
    const nt = await createThread(text);
    if (!nt || getDisplayedDraft() !== sent.route) return false;
    t = nt; state.threadId = nt.id; state.messages = []; state.view = "chat";
    const route = draftRoute();
    sent.route = route;
    setDisplayedDraft(route);
    emit("nav", "threads", "thread", "projects");
  }
  const includesMedia = photos.length > 0 || prevChips.some((c) => c.kind === "media");
  const media = photos.length ? await imagePayload(prevChips, text) : includesMedia ? await prepareMediaSend(prevChips, text) : null;
  if (includesMedia) {
    if (!media || getDisplayedDraft() !== sent.route || (ta && ta.value.trim() !== textIn) ||
        options.independentReview !== independentReview || !t || isThreadRunning(t.id)) return false;
    text = media.content;
  }
  if (t && isThreadRunning(t.id)) {
    if (replyTo) return false;
    if (mentions.length) {
      toast("Follow-up notes only accept text. Your draft is here to send when the run ends.", true);
      return false;
    }
    return sendSteerOrQueue(t.id, text, model, gear, runModeOverride);
  }
  if (!t) {
    if (replyTo) return false;
    const nt = await createThread(text);
    if (!nt) return false;
    t = nt;
    if (getDisplayedDraft() === sent.route) {
      state.threadId = nt.id; state.messages = []; state.view = "chat";
      const route = draftRoute();
      sent.route = route;
      setDisplayedDraft(route);
      emit("nav", "threads", "thread", "projects");
    }
  }
  state.lastPrompt[t.id] = Date.now(); persist();
  let director;
  if (gear === "Orchestrator" && helpers.length) {
    const expected = modeOptions();
    const expectedHelpers = JSON.stringify(expected.helpers);
    const catalog = availableHelpers();
    const leads = catalog.filter((h) => h.model === model);
    if (leads.length !== 1 || !state.projectId || helpers.some((h) => !catalog.some((c) => c.provider === h.provider && c.model === h.model))) {
      toast("The model list changed. Choose the lead and helpers again.", true);
      return false;
    }
    const lead = leads[0];
    const approval = { lead, helpers, maxAssignments: expected.maxAssignments, projectId: state.projectId, threadId: t.id, worktree: state.worktree, shieldMode: state.shield, confirmed: true };
    const detail = [activeProject()?.name, t.title, state.worktree, state.shield].join(" · ") + "\n" +
      lead.model + " → " + helpers.map((h) => h.provider + " / " + h.model).join(", ") + "\n\n" +
      tr("Helpers may read this request and project. Only the lead can edit. Each request uses the selected provider’s allowance.") +
      (approval.maxAssignments ? "\n" + tr("Assignment limit") + " · " + approval.maxAssignments : "") + "\n\n" + text;
    if (!await confirmBox("Allow these helpers for this request?", detail, "Allow and send")) return false;
    if (getDisplayedDraft() !== sent.route || (ta && ta.value.trim() !== commandText) || state.chips.length || state.gear !== gear ||
        state.threadId !== approval.threadId || state.projectId !== approval.projectId || state.shield !== approval.shieldMode ||
        state.worktree !== approval.worktree || state.model !== model || isThreadRunning(approval.threadId) ||
        modeOptions() !== expected || expected.maxAssignments !== approval.maxAssignments || JSON.stringify(expected.helpers) !== expectedHelpers) {
      toast("The task changed. Review the helpers again.", true); return false;
    }
    director = approval;
  }
  const tempId = "local-" + Date.now();
  if (state.threadId === t.id) {
    state.messages = [...state.messages, { id: tempId, role: "user", kind: "chat", content: text, createdAt: new Date().toISOString() }];
    setPendingSubmit(t.id);
    emit("thread", "composer");
  }
  try {
    let r: any;
    try {
      const isGuidedPrompt = text.trimStart().startsWith("[guided:");
      const isFleetInterviewTurn = state.gear === "VectoHive" && gear === "Quick";
      const pairedExec = !isGuidedPrompt && !isFleetInterviewTurn && state.executorModel && !isLockedOrchestratorModel(model) && !isLockedOrchestratorModel(state.executorModel)
        ? { executorModel: state.executorModel, executorEffort: state.executorEffort || state.effort }
        : {};
      r = await post<any>(`/api/threads/${t.id}/runs`, {
        content: text, mentions, gear, model, effort: state.effort, ...pairedExec,
        ...(goalId ? { goalId } : {}),
        ...(director ? { director, provider: director.lead.provider } : {}),
        ...(replyTo ? { replyTo } : {}),
        ...(docs.length ? { documents: docs } : {}),
        ...media?.payload,
        ...(independentReview ? { independentReview } : {}),
        ...(requirePlanApproval ? { requirePlanApproval } : {}),
      });
      if (replyTo && (!r?.run?.id || (r.run.threadId && r.run.threadId !== t.id) || r.ok === false)) {
        throw new Error("Delivery is unconfirmed. Check this chat before retrying.");
      }
    } catch (err) {
      if (!goalId && !director && !docs.length && !replyTo && !includesMedia && !independentReview && !requirePlanApproval && err instanceof ApiError && (err.status === 404 || err.status === 405)) {
        r = await post<any>(`/api/threads/${t.id}/messages`, { content: text, mentions });
      } else {
        throw err;
      }
    }
    if (!replyTo) consumeOptions(options);
    if (state.threadId !== t.id) { void loadThreads(); return true; }
    if (!replyTo) acceptSpokenRequest(spokenTicket, t.id, r.run?.id, r.assistantMessage);
    if (r.userMessage) {
      if (photos.length && media?.payload.mediaFrames) rememberPictures(r.userMessage.id, photos.map((c, i) => ({ name: c.label, text: media.payload.mediaFrames![i].dataUrl })));
      state.messages = state.messages.map((m) => (m.id === tempId ? r.userMessage : m));
    }
    if (r.run) {
      registerRun({ ...r.run, toolEvents: r.run.toolEvents ?? [], workerEvents: r.run.workerEvents ?? [], outputText: r.run.outputText ?? "" });
      setPendingSubmit(null);
      if (requirePlanApproval && r.run.status === "running") openRunPlan(r.run.id);
      if (r.run.status !== "running") {
        syncBusyState();
        await refreshMessages(); await loadThreads(); void loadWork();
      } else {
        emit("thread", "composer");
      }
    } else {
      if (r.thread) { const i = state.threads.findIndex((x) => x.id === t!.id); if (i >= 0) state.threads[i] = r.thread; }
      if (r.autoCompacted) toast("Cleaned up older messages to keep chat memory healthy.");
      setPendingSubmit(null);
      syncBusyState();
      await refreshMessages(); await loadThreads(); void loadWork();
    }
    return true;
  } catch (e) {
    setPendingSubmit(null);
    if (state.threadId === t.id) {
      syncBusyState();
      state.messages = state.messages.filter((m) => m.id !== tempId);
    }
    toast(e instanceof ApiError && e.status === 0 ? "Delivery is unconfirmed. Check this chat before retrying." : (e as Error).message, true);
    // A lost response is not proof that the run failed. Keep its thread and draft.
    if (state.threadId === t.id) await refreshMessages();
    return false;
  } finally {
    setPendingSubmit(null);
    syncBusyState();
    emit("composer", "context", "work");
  }
}

export async function runInput(input: string, shellConfirmed = false): Promise<boolean> {
  const ta = host.getTa();
  const t = activeThread();
  const { projectId, threadId, worktree } = state;
  const current = () => projectId === state.projectId && threadId === state.threadId && worktree === state.worktree;
  const name = input.split(/\s+/)[0];
  const args = input.slice(name.length).trim();
  const command = canon(name);
  const modeAction = ["/spark", "/lead", "/director", "/path", "/fleet"].includes(command);
  const destination = () => JSON.stringify([state.model, state.gear, state.shield, state.effort]);
  const before = destination();
  if (modeAction && isThreadRunning(t?.id)) {
    toast("Let the current job finish before switching modes.", true); return false;
  }
  const endingCall = command === "/voice" && /^(off|stop)$/i.test(args);
  if (endingCall) haltVoiceInput();
  const requestedCall = voiceRequestEpoch();
  if (command === "/autocompact" && args && !projectId) {
    if (!await confirmBox("Change automatic checkpoints for all projects?", "This updates the global default to " + args + ". Project overrides still apply.", "Save default") || !current()) return false;
  }
  try {
    const result = await post<any>("/api/commands/execute", {
      input, projectId, threadId, worktree,
      ...(input.startsWith("!") ? { composerShield: state.shield, shellConfirmed } : {}),
    });
    const ok = result?.ok === true;
    const message = String(result?.message ?? "");
    if (command === "/voice" && requestedCall !== voiceRequestEpoch()) {
      if (result?.kind === "voice_started") await abandonVoiceStart(result.data);
      return ok;
    }
    if (endingCall && ok) await afterVoiceCommand(args, result.data);
    if (!current() || (result?.kind === "voice_started" && state.view !== "chat")) {
      // The command still belongs to its original chat. Never navigate or start
      // capturing audio in a new project because a previous response arrived late.
      if (result?.kind === "voice_started") {
        await abandonVoiceStart(result.data);
      }
      if (ok) void loadThreads();
      toast(ok ? "The command completed in the previous chat." : "The command failed in the previous chat.", !ok);
      return ok;
    }
    if (ok && result.kind === "start_local_check") return checkCurrentProject(result.data.kind);
    if (ok && result.kind === "run_checks" && result.data?.id) {
      const id = result.data.id;
      if (!state.runs.some((r) => r.id === id)) await refreshMessages();
      if (!current() || !state.runs.some((r) => r.id === id && r.threadId === threadId)) {
        toast("Refresh this chat to see its checks.", true); return false;
      }
      openRunChecks(id); return true;
    }
    if (ok && result.kind === "goal_ready") {
      const g = result.data;
      const ready = () => current() && destination() === before && state.view === "chat" && !state.chips.length &&
        !isThreadRunning() && g.gear === state.gear && g.model === state.model &&
        g.shield === state.shield && (!!ta && ta.value.trim() === input) && !!g.goalId && !!g.objective;
      if (!ready()) { toast("Check the chat, model and permissions before starting this goal.", true); return false; }
      const fleet = state.gear === "VectoHive";
      if (g.hours || g.checks?.length) {
        const scope = fleet ? tr("Workers use separate copies. The lead can correct the combined copy within approved paths.") :
          tr("The model plans, edits, tests and reviews the result until the checks pass or it needs your help.");
        const details = [activeProject()?.name, t?.title, worktree, g.model, g.shield].join(" · ") + "\n\n" + g.objective + "\n\n" +
          scope + "\n\n" + tr("Allow repeated checks only in a trusted project. They run project code and may change files. Model usage counts against your plan.") + "\n" + g.checks.join("\n");
        if (!await confirmBox(!g.hours ? tr("Work until the checks pass?") : tr("Work for up to {hours} hours?").replace("{hours}", String(g.hours)), details, fleet ? "Review team" : "Start goal")) return false;
        if (!ready()) { toast("The goal or its destination changed. Review it again.", true); return false; }
      }
      if (fleet) return openFleetPreview(g.objective, false, undefined, { id: g.goalId, hours: g.hours });
      return sendChat(g.objective, { route: getDisplayedDraft(), chips: [] }, undefined, input, g.goalId);
    }
    if (ok && modeAction && args) {
      if ((ta && ta.value.trim() !== input) || state.chips.length || destination() !== before || state.view !== "chat") {
        if (threadId) await refreshThread(threadId);
        toast("The mode was selected. Check the draft before sending.", true); return false;
      }
      await handleUiAction(result.uiAction, result.data);
      if (!current()) return false;
      if (command === "/fleet") return openFleetPreview(args, true);
      return sendChat(args, { route: getDisplayedDraft(), chips: [] }, undefined, input);
    }
    if (ok && result.kind === "plugin_draft") {
      return insertPluginDraft(result.data?.draft, input);
    }
    if (ok && result.kind === "shell_confirmation_required") {
      if (shellConfirmed || !await confirmBox("Run this shell command?", message, "Run command") || !current()) return false;
      return runInput(input, true);
    }
    if (ok && t) state.lastPrompt[t.id] = Date.now();
    const action = result?.uiAction;
    const switching = action?.type === "select_thread";
    const isGuidedAuto = action?.type === "chat_guided_interview" && (action.autoSend === true || action.auto_send === true);
    const isFork = action?.type === "fork_thread";
    if (t && message && !switching && !isGuidedAuto && !isFork) {
      state.notes = [...state.notes, {
        id: "cmd-" + Date.now(), threadId: t.id, role: "system", kind: input.startsWith("!") ? "shell" : "chat",
        content: ok ? message : "Command failed\n" + message, createdAt: new Date().toISOString(), meta: { command: input.startsWith("!") ? "!" : name },
      }];
      emit("thread");
    }
    if (!ok) {
      if (message.length > 140 && !t) openCommandResult(name, message);
      else toast(message || "The command did not complete. Check the connection and try again.", true);
      return false;
    }
    if (switching || action?.type === "open_thread_picker") {
      await loadThreads();
      if (!current()) return true;
    }
    if (result.kind === "review_requested" || result.kind === "review_pending") {
      await loadWork();
      if (!current()) return true;
    }
    if (command === "/voice" && !endingCall) await afterVoiceCommand(args, result.data);
    if (!current()) return true;
    if (result.kind === "autocompact_updated") void loadSettings();
    if (result.kind === "quota_report" && result.data?.plans) { state.quota = result.data; emit("quota"); }
    if (result.data?.draft && ta && (!ta.value.trim() || ta.value.trim() === input)) host.setDraft(result.data.draft);
    if (result.kind === "rewind_confirmation_required" && result.data?.confirmCommand) {
      if (!await confirmBox("Restore this checkpoint?", message, "Restore files") || !current()) return false;
      return runInput(result.data.confirmCommand);
    }
    await handleUiAction(action, result.data);
    if (!current()) return true;
    if (message && !isGuidedAuto && !isFork && (!t || action?.type === "open_view")) {
      if (message.length > 140 || result.kind === "init_draft") openCommandResult(name, message);
      else toast(message);
    }
    if (threadId && !switching && !isGuidedAuto && !isFork && action?.type !== "open_thread_picker") await refreshThread(threadId);
    if (current()) emit("composer", "context", "work");
    return true;
  } catch (e) {
    if (e instanceof ApiError && e.status === 0) {
      if (current() && localFallback(command, args)) return true;
      toast(endingCall ? "Local audio stopped. Reconnect to check the Live Voice session." : "Disconnected. Check the command result before trying again.", true);
    } else toast((e as Error).message, true);
    return false;
  }
}

async function startGuidedInterview(opts: {
  command: string;
  label: string;
  prompt: string;
  autoSend?: boolean;
}): Promise<void> {
  const ta = host.getTa();
  const promptBody = opts.prompt.trim();
  if (!promptBody) return;
  host.closeMenus();
  closeSuggest();
  state.view = "chat";
  emit("outputs-exit-big", "nav");
  const marked = formatGuidedMarker(opts.command, opts.label, promptBody);
  const running = isThreadRunning();
  if (opts.autoSend && !running) {
    if (ta && /^\/\S*/.test(ta.value.trim())) {
      ta.value = "";
      host.autosize();
      host.updateCommandState();
    }
    const gearOverride: Gear | undefined = state.gear === "VectoHive" ? "Quick" : undefined;
    const sentOk = await sendChat(marked, { route: getDisplayedDraft(), chips: [] }, undefined, marked, undefined, gearOverride);
    if (sentOk) {
      if (opts.command.trim().toLowerCase() === "/fleet-setup" && state.threadId && state.gear === "VectoHive") {
        fleetInterviewThreads.add(state.threadId);
      }
      return;
    }
  }
  if (opts.autoSend && running) {
    toast("A task is still running. Your guided prompt is ready in the composer when it finishes.");
  }
  const draftText = opts.autoSend ? marked : promptBody;
  if (ta) {
    host.setDraft(draftText);
    requestAnimationFrame(() => {
      const liveTa = host.getTa();
      if (!liveTa) return;
      liveTa.focus();
      liveTa.setSelectionRange(liveTa.value.length, liveTa.value.length);
    });
  } else {
    state.draft = draftText;
    emit("composer");
  }
}

async function startChatCreateFlow(
  kind: string,
  subject?: string,
  customPrompt?: string,
  opts?: { autoSend?: boolean; command?: string; label?: string; mode?: string }
): Promise<void> {
  const k = kind.trim().toLowerCase();
  if (k === "director") {
    host.closeMenus();
    closeSuggest();
    host.focusPrompt();
    return;
  }
  const prompt = buildChatCreatePrompt(kind, subject, customPrompt, opts?.mode);
  if (opts?.autoSend) {
    const defaultCmd: Record<string, [string, string]> = {
      fleet: ["/fleet-setup", "VectoFleet Setup"],
      mcp: ["/setup-mcp", "Setup MCP Server"],
      plugin: ["/create-plugin", "Create Plugin"],
      skill: ["/create-skill", "Create Skill"],
      agent: ["/setup-agent", "Setup Agent"],
      schedule: ["/automation", "Setup Schedule"],
      connector: ["/setup-connector", "Setup Connector"],
    };
    const [cmd, lbl] = defaultCmd[k] ?? ["/setup", subject?.trim() ? `Setup ${subject.trim()}` : "Guided Setup"];
    await startGuidedInterview({
      command: opts.command || cmd,
      label: opts.label || lbl,
      prompt,
      autoSend: true,
    });
    return;
  }
  host.closeMenus();
  closeSuggest();
  state.view = "chat";
  emit("outputs-exit-big", "nav");
  const ta = host.getTa();
  if (ta) {
    host.setDraft(prompt);
    requestAnimationFrame(() => {
      const liveTa = host.getTa();
      if (!liveTa) return;
      liveTa.focus();
      liveTa.setSelectionRange(liveTa.value.length, liveTa.value.length);
    });
  } else {
    state.draft = prompt;
    emit("composer");
  }
}

// Apply the server's normalized action once. Never reinterpret a successful command
// from its spelling or issue a second change to the chat or its defaults.
export async function handleUiAction(a: any, data?: any): Promise<void> {
  if (!a) return;
  if (a.type === "select_thread" || a.type === "open_thread_picker") {
    if (!inProject(a.projectId)) throw new Error("Reopen the project to find this conversation.");
    const candidates = state.threads.filter((t) => !t.archived && inProject(t.projectId));
    if (a.type === "select_thread") {
      const target = candidates.find((t) => t.id === a.threadId);
      if (!target || (data?.worktree && target.worktree !== data.worktree)) {
        throw new Error("Could not confirm the saved conversation. Refresh the chat list before trying again.");
      }
      await openThread(target.id);
      if (state.threadId === target.id) host.focusPrompt();
    } else {
      const ids = new Set(data?.threads?.map((item: { id: string }) => item.id));
      openPalette(candidates.filter((t) => ids.has(t.id)));
    }
    return;
  }
  if (a.type === "set_gear" && validGear(a.gear)) {
    state.gear = a.gear === "Orchestrator" ? "Quick" : a.gear;
    if (state.gear !== "VectoHive") clearFleetInterview();
    if (a.gear === "VectoFlow" && a.requirePlanApproval && state.shield !== "Plan") modeOptions().hold = true;
  } else if (a.type === "set_shield" && host.shieldOrder.includes(a.shieldMode)) {
    state.shield = a.shieldMode;
  } else if (a.type === "set_effort" && (EFFORTS as readonly string[]).includes(a.effort)) {
    state.effort = a.effort;
  } else if (a.type === "set_model" && a.model) {
    state.model = a.model;
    if (isLockedOrchestratorModel(state.model)) {
      clearModelExecutorOnLocked();
    }
  }
  if ((a.type === "open_tab" || a.type === "set_gear") && a.tab) {
    if (data?.triageItem?.id) openWorkItem(data.triageItem.id);
    else showPanel(a.tab.toLowerCase());
    if (a.type === "set_gear" && state.view === "chat") requestAnimationFrame(() => host.focusPrompt());
    if (state.rpTab === "browser" && a.address) {
      const field = document.getElementById("brw-url") as HTMLInputElement | null;
      if (field) { field.value = a.address; field.focus(); field.dispatchEvent(new Event("input", { bubbles: true })); }
    }
  } else if (a.type === "open_view" && a.view) {
    state.view = a.view;
    if (a.view === "extensions" && a.section) state.extTab = a.section;
    if (a.view === "settings" && a.section) state.settingsSection = a.section;
    emit("outputs-exit-big", "nav");
    if (a.view === "schedules") openScheduleSection(a.section, data);
  } else if (a.type === "open_shortcuts") openShortcuts();
  else if (a.type === "open_model_picker") {
    state.view = "chat";
    emit("outputs-exit-big", "nav");
    host.closeMenus();
    document.getElementById("model-btn")?.click();
  } else if (a.type === "fork_thread") {
    const tid = typeof a.threadId === "string" && a.threadId ? a.threadId : state.threadId;
    const mid = typeof a.fromMessageId === "string" && a.fromMessageId ? a.fromMessageId : undefined;
    if (typeof a.newWorktree === "boolean") {
      if (tid) {
        await forkThread(tid, {
          ...(mid ? { fromMessageId: mid } : {}),
          newWorktree: a.newWorktree,
          ...(typeof a.title === "string" ? { title: a.title } : {}),
        });
      } else {
        toast("Open a conversation before forking.", true);
      }
    } else {
      await runForkFlow(tid, mid);
    }
  } else if (a.type === "chat_guided_interview") {
    await startGuidedInterview({
      command: String(a.command || data?.command || "/guide"),
      label: String(a.label || data?.label || ""),
      prompt: String(a.prompt || data?.prompt || ""),
      autoSend: a.autoSend === true || a.auto_send === true,
    });
  } else if (a.type === "chat_create_flow") {
    await startChatCreateFlow(
      String(a.kind ?? ""),
      typeof a.subject === "string" ? a.subject : "",
      typeof a.prompt === "string" ? a.prompt : undefined,
      {
        autoSend: a.autoSend === true || a.auto_send === true || a.autosend === true,
        command: typeof a.command === "string" ? a.command : undefined,
        label: typeof a.label === "string" ? a.label : undefined,
        mode: typeof a.mode === "string" ? a.mode : undefined,
      }
    );
  }
  persist();
  emit("composer");
}

export function initSubmitActions(): void {
  acts["chat-create-flow"] = (b, ev) => {
    ev?.stopPropagation();
    void startChatCreateFlow(b.dataset.kind || "", b.dataset.subject || "", b.dataset.prompt || undefined, {
      autoSend: b.dataset.autosend === "true" || b.dataset.autoSend === "true",
      command: b.dataset.command || undefined,
      label: b.dataset.label || undefined,
      mode: b.dataset.mode || undefined,
    });
  };
  acts["new-worktree"] = createWorktree;
  acts["send"] = () => void submit();
}
