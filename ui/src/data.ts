import { atLatest } from "./thread-travel";
import { showDetailedSteps } from "./appearance";
import { get, post, patch, del, q, tryGet, wsUrl, ApiError } from "./api";
import { modeLabel } from "./modes";
import { state, emit, persist, toast, activeThread, activeProject, inProject, missingWorktree } from "./state";
import { PARITY_COMMANDS } from "./generated/parity";
import type { Thread, Message, CommandItem, Project, TriageItem, Quota, Gear, ThreadRun, Provider } from "./types";
import { loadSettings, effectiveByKey } from "./settings-store";

export async function boot(): Promise<void> {
  const sp = new URLSearchParams(location.search);
  state.demo = sp.get("demo") === "1";
  try {
    await get("/api/health");
    state.live = true;
  } catch { state.live = false; }
  state.commands = PARITY_COMMANDS.map((c) => ({ ...c, source: "builtin" }));
  await loadProjects();
  await Promise.all([loadThreads(), loadQuota(), loadSys(), loadCommands(), loadSettings(), loadProviders()]);
  await Promise.all([loadWork(), loadWorktrees(), loadArtifacts()]);
  applyThreadDefaults();
  emit("projects", "threads", "quota", "composer", "nav");
  connectEvents();
  setInterval(() => { loadQuota(); }, 60000);
}

let projectsLoadedOnce = false;
let projectsRequest = 0, threadsRequest = 0;

export async function loadProjects(): Promise<void> {
  const savedRaw = (() => { try { return localStorage.getItem("vc.project"); } catch { return null; } })();
  if (state.projectId === "default") state.projectId = null;
  const request = ++projectsRequest;
  const r = await tryGet<{ projects: Project[] } | null>("/api/projects", null);
  if (request !== projectsRequest) return;
  if (!Array.isArray(r?.projects)) {
    state.projectList = "unavailable";
    emit("projects", "composer");
    return;
  }
  state.projectList = "ready";
  state.projects = r.projects;
  const firstActive = state.projects.find((p) => !p.archived)?.id ?? null;
  if (state.projectId !== null) {
    if (!state.projects.some((p) => p.id === state.projectId)) {
      // A missing owner must never turn a project draft into a general chat.
      state.worktrees = [];
      state.artifacts = [];
      emit("project-reset");
    }
  } else if (savedRaw === null && !projectsLoadedOnce) {
    state.projectId = firstActive;
  }
  projectsLoadedOnce = true;
  persist();
  emit("projects", "composer");
}

export async function loadThreads(): Promise<void> {
  const request = ++threadsRequest;
  const r = await tryGet<{ threads: Thread[] }>("/api/threads", { threads: state.threads });
  if (request !== threadsRequest) return;
  state.threads = r.threads;
  emit("threads");
}

let quotaInFlight: Promise<void> | null = null;
let lastQuotaFetchAt = 0;

export async function loadQuota(force = true): Promise<void> {
  if (quotaInFlight) return quotaInFlight;
  if (!force && Date.now() - lastQuotaFetchAt < 2000) return;
  quotaInFlight = (async () => {
    try {
      lastQuotaFetchAt = Date.now();
      state.quota = await tryGet<Quota | null>("/api/quota", null);
      emit("quota");
    } finally {
      quotaInFlight = null;
    }
  })();
  return quotaInFlight;
}
export async function loadSys(): Promise<void> {
  state.sys = await tryGet("/api/system/info", null);
  emit("work");
}
const LEGACY_PLACEHOLDER_MODELS = new Set([
  "claude-sonnet-4-6", "claude-opus-4-6", "claude-haiku-4-5",
  "gemini-2.5-pro", "gemini-2.5-flash", "gpt-5-codex", "o4-mini",
]);

export async function loadProviders(): Promise<void> {
  const r = await tryGet<{ providers: Provider[] }>("/api/providers", { providers: [] });
  state.providers = r.providers;
  emit("composer", "work");
}
export async function loadCommands(): Promise<void> {
  const project = state.projectId;
  const r = await tryGet<{ commands: CommandItem[] }>(`/api/commands${q({ project_id: project })}`, { commands: [] });
  if (state.projectId !== project) return;
  if (r.commands.length) {
    // keep the built-in list complete even if the engine returns fewer
    const have = new Set(r.commands.map((c) => c.name));
    const extra = PARITY_COMMANDS.filter((c) => !have.has(c.name)).map((c) => ({ ...c, source: "builtin" }));
    state.commands = [...r.commands, ...extra];
  } else state.commands = PARITY_COMMANDS.map((c) => ({ ...c, source: "builtin" }));
  emit("commands");
}
let workRequest = 0;
export let workAvailable: boolean | undefined;
export async function loadWork(): Promise<void> {
  const request = ++workRequest;
  const r = await tryGet<{ items: TriageItem[] } | null>("/api/work/triage", null);
  if (request !== workRequest) return;
  workAvailable = Array.isArray(r?.items);
  if (workAvailable) state.triage = r!.items;
  emit("work", "threads");
}
let artifactRequest = 0;
let artifactResult: { project: string | null; available: boolean } | undefined;
export const artifactAvailability = () => artifactResult?.project === state.projectId ? artifactResult.available : undefined;
export async function loadArtifacts(): Promise<void> {
  const project = state.projectId, request = ++artifactRequest;
  const r = await tryGet<{ artifacts: typeof state.artifacts } | null>(`/api/artifacts${q({ project_id: project })}`, null);
  if (project !== state.projectId || request !== artifactRequest) return;
  artifactResult = { project, available: Array.isArray(r?.artifacts) };
  if (artifactResult.available) state.artifacts = r!.artifacts.filter((a) => inProject(a.projectId));
  emit("outputs");
}

export let chatDefaultsPending = true;
export function applyThreadDefaults(): void {
  chatDefaultsPending = false;
  if (state.threadId) return;
  const m = effectiveByKey("model"); const e = effectiveByKey("effort"); const s = effectiveByKey("shieldMode");
  const liveIds = state.providers.filter((p) => p.installed).flatMap((p) => p.models ?? []);
  state.gear = "Quick";
  state.model = typeof m === "string" && m && (!liveIds.length || liveIds.includes(m) || !LEGACY_PLACEHOLDER_MODELS.has(m))
    ? m : liveIds[0] ?? "claude-sonnet-4-6";
  state.effort = typeof e === "string" ? e : "medium";
  state.executorModel = "";
  state.executorEffort = "";
  state.shield = s === "Guarded" || s === "Full Auto" || s === "Plan" ? s : "Balanced";
}

export async function selectProject(id: string | null): Promise<void> {
  const nextId = !id || id === "default" ? null : id;
  if (nextId && !state.projects.some((p) => p.id === nextId)) {
    toast("Project unavailable. Reload the project list or choose a different folder.", true);
    return;
  }
  const changed = state.projectId !== nextId;
  const clearedThread = changed && state.threadId !== null;
  if (clearedThread) {
    state.threadId = null;
    state.messages = []; state.notes = []; state.steers = []; state.runs = []; state.busy = false;
  }
  state.projectId = nextId;
  if (!nextId || changed) {
    state.worktree = "main";
    state.worktrees = [];
    state.artifacts = [];
    emit("project-reset");
  }
  if (changed) {
    chatDefaultsPending = true;
    state.shield = "Guarded";
  }
  persist();
  if (changed) emit("nav", "thread", "composer");
  await Promise.all([loadSettings(), loadWork(), loadCommands(), loadArtifacts(), loadWorktrees()]);
  if (state.projectId !== nextId) return;
  if (changed) applyThreadDefaults();
  emit("projects", "composer", "work", "files", "changes", "context", "outputs");
}

export async function openThread(id: string | null): Promise<void> {
  const target = state.threads.find((thread) => thread.id === id);
  if (id && !target) { toast("The original chat is unavailable.", true); return; }
  if (target?.projectId && target.projectId !== "default" && !state.projects.some((p) => p.id === target.projectId)) {
    toast("Project unavailable. Reload the project list or choose a different folder.", true);
    return;
  }
  state.threadId = id;
  state.messages = []; state.notes = []; state.steers = []; state.runs = [];
  state.busy = false;
  state.view = "chat";
  let projectChanged = false;
  let worktreeChanged = false;
  if (id) {
    const t = activeThread();
    if (t) {
      const rawPid = t.projectId?.trim() || "";
      const nextPid = !rawPid || rawPid === "default" ? null : rawPid;
      const nextWt = nextPid ? (t.worktree || "main") : "main";
      projectChanged = state.projectId !== nextPid;
      worktreeChanged = state.worktree !== nextWt;
      state.projectId = nextPid;
      state.worktree = nextWt;
      if (projectChanged) { state.worktrees = []; state.artifacts = []; }
      state.gear = t.gear;
      state.shield = t.shieldMode ?? "Balanced";
      if (t.model) state.model = t.model;
      if (t.effort) state.effort = t.effort;
      state.executorModel = t.executorModel ?? "";
      state.executorEffort = t.executorEffort ?? "";
      persist();
      if (projectChanged) emit("project-reset");
      else if (worktreeChanged) emit("worktree-reset");
      else emit("outputs-exit-big");
    }
  } else {
    applyThreadDefaults();
    emit("outputs-exit-big");
  }
  emit("nav", "threads", "thread", "composer", "work", "context", "projects", "files", "changes", "outputs");
  if (id) {
    if (projectChanged) {
      await Promise.all([refreshMessages(), loadSettings(), loadWork(), loadCommands(), loadArtifacts(), loadWorktrees()]);
    } else if (worktreeChanged) {
      await Promise.all([refreshMessages(), loadWorktrees()]);
    } else {
      await refreshMessages();
    }
  }
}

function mergeRun(local: ThreadRun | undefined, server: ThreadRun): ThreadRun {
  if (!local) return server;
  if (local.status !== "running" && server.status === "running") return local;
  if (local.status === "running" && server.status === "running") {
    const out = (local.outputText?.length ?? 0) > (server.outputText?.length ?? 0) ? local.outputText : server.outputText;
    const thinking = (local.thinkingText?.length ?? 0) > (server.thinkingText?.length ?? 0) ? local.thinkingText : server.thinkingText;
    const tools = (local.toolEvents?.length ?? 0) > (server.toolEvents?.length ?? 0) ? local.toolEvents : server.toolEvents;
    const workers = latestWorkers(local).length > latestWorkers(server).length ? local.workerEvents : server.workerEvents;
    return { ...server, outputText: out, thinkingText: thinking, toolEvents: tools, workerEvents: workers };
  }
  return local.thinkingText && !server.thinkingText ? { ...server, thinkingText: local.thinkingText } : server;
}

let messagesRequest = 0;
export async function refreshMessages(): Promise<void> {
  const id = state.threadId; if (!id) return;
  const request = ++messagesRequest;
  try {
    const [mr, rr] = await Promise.all([
      get<{ messages: Message[]; queuedSteers?: any[] }>(`/api/threads/${id}/messages`),
      tryGet<{ runs: ThreadRun[] }>(`/api/threads/${id}/runs`, { runs: [] }),
    ]);
    if (state.threadId !== id || request !== messagesRequest) return;
    state.messages = mr.messages; state.steers = mr.queuedSteers ?? [];
    const byId = new Map(state.runs.map((r) => [r.id, r]));
    state.runs = rr.runs.map(sr => mergeRun(byId.get(sr.id),sr));
    // keep any optimistic active run that hasn't hit /runs yet
    for (const lr of state.runs.length ? [] : byId.values()) {
      if (lr.status === "running") state.runs.push(lr);
    }
    const stillRunning = state.runs.some((r) => r.status === "running");
    state.busy = stillRunning;
    if (stillRunning) ensureRunPoll(id);
  } catch { /* keep what we have */ }
  emit("thread", "composer");
}

export async function refreshThread(id: string): Promise<void> {
  await loadThreads();
  if (state.threadId === id) { await refreshMessages(); emit("context", "composer"); }
}

export async function newChat(clearProject = true): Promise<void> {
  const hadProject = state.projectId !== null;
  state.threadId = null; state.messages = []; state.notes = []; state.steers = []; state.runs = []; state.busy = false; state.view = "chat";
  if (clearProject) {
    state.projectId = null;
    state.worktree = "main";
    state.worktrees = [];
    state.artifacts = [];
    emit("project-reset");
    persist();
  } else {
    emit("outputs-exit-big");
  }
  if (clearProject && hadProject) {
    chatDefaultsPending = true;
    state.shield = "Guarded";
  } else applyThreadDefaults();
  emit("nav", "thread", "composer", "threads", "projects", "work", "files", "changes", "context", "outputs");
  setTimeout(() => document.getElementById("prompt")?.focus(), 30);
  if (clearProject && hadProject) {
    await Promise.all([loadSettings(), loadWork(), loadCommands(), loadArtifacts()]);
    if (!state.projectId) { applyThreadDefaults(); emit("composer"); }
  }
}

function cleanThreadTitle(raw: string): string {
  const guided = /^\[guided:[^|\]]+\|([^\]]+)\](?:\r?\n|$)/.exec(raw.trim());
  const source = guided ? guided[1].trim() : raw.trim();
  return source.slice(0, 60) || "New Chat";
}

export async function createThread(title: string): Promise<Thread | null> {
  try {
    const r = await post<{ thread: Thread }>("/api/threads", {
      projectId: state.projectId ?? "", worktree: state.worktree || "main", title: cleanThreadTitle(title),
      gear: state.gear, model: state.model, effort: state.effort, shieldMode: state.shield,
      ...(state.executorModel ? { executorModel: state.executorModel, executorEffort: state.executorEffort || state.effort } : {}),
    });
    state.threads.unshift(r.thread);
    return r.thread;
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "The engine is not running, so chats cannot start yet." : (e as Error).message, true);
    return null;
  }
}

export async function forkThread(
  threadId: string,
  opts?: { fromMessageId?: string; title?: string; newWorktree?: boolean }
): Promise<Thread | null> {
  if (!threadId?.trim()) {
    toast("Open a conversation before forking.", true);
    return null;
  }
  try {
    const body: Record<string, unknown> = {};
    if (opts?.fromMessageId) body.fromMessageId = opts.fromMessageId;
    if (opts?.title?.trim()) body.title = opts.title.trim();
    if (opts?.newWorktree) body.newWorktree = true;
    const r = await post<{ thread: Thread; messages?: Message[] }>(`/api/threads/${encodeURIComponent(threadId)}/fork`, body);
    if (!r?.thread?.id) throw new Error("The engine did not confirm the forked conversation.");
    const existingIdx = state.threads.findIndex((t) => t.id === r.thread.id);
    if (existingIdx >= 0) state.threads[existingIdx] = r.thread;
    else state.threads.unshift(r.thread);
    await openThread(r.thread.id);
    if (state.threadId === r.thread.id && !state.messages.length && Array.isArray(r.messages) && r.messages.length) {
      state.messages = r.messages;
      emit("thread");
    }
    if (opts?.newWorktree && state.projectId) {
      void loadWorktrees();
    }
    toast(opts?.newWorktree ? "Forked conversation in a new worktree." : "Forked conversation.");
    return r.thread;
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "The engine is not running, so chats cannot be forked yet." : (e as Error).message, true);
    return null;
  }
}

export async function patchThread(id: string, body: Record<string, unknown>): Promise<boolean> {
  try {
    const r = await patch<{ thread: Thread; ok?: boolean }>(`/api/threads/${id}`, body);
    if (r.ok === false || r.thread?.id !== id ||
        (body.archived !== undefined && body.archived !== r.thread.archived) ||
        (body.worktree !== undefined && body.worktree !== r.thread.worktree) ||
        (body.shieldMode !== undefined && body.shieldMode !== r.thread.shieldMode)) {
      toast("The engine did not confirm the chat change.", true);
      return false;
    }
    const i = state.threads.findIndex((t) => t.id === id);
    if (i >= 0) state.threads[i] = r.thread;
    emit("threads", "thread", "composer");
    return true;
  } catch (e) { toast((e as Error).message, true); return false; }
}

export async function deleteThread(id: string): Promise<boolean> {
  try {
    const result = await del<{ok:boolean;id:string}>(`/api/threads/${id}`);
    if (!result.ok || result.id !== id) throw new Error("The engine did not confirm deletion.");
    state.threads = state.threads.filter((t) => t.id !== id);
    if (state.threadId === id) {
      await newChat(false);
    } else {
      emit("threads");
    }
    return true;
  } catch (e) {
    toast((e as Error).message, true);
    return false;
  }
}

export function setGear(g: Gear): void {
  state.gear = g; persist();
  const t = activeThread(); if (t) void patchThread(t.id, { gear: g });
  emit("composer");
}

let runPollTimer: number | undefined;
export function ensureRunPoll(threadId: string): void {
  clearTimeout(runPollTimer);
  runPollTimer = window.setTimeout(async () => {
    if (state.threadId !== threadId) return;
    if (!state.runs.some((r) => r.status === "running")) return;
    await refreshMessages();
    if (state.runs.some((r) => r.status === "running")) ensureRunPoll(threadId);
    else { await loadThreads(); void loadWork(); }
  }, 1500);
}

export function registerRun(run: ThreadRun): void {
  const idx = state.runs.findIndex((r) => r.id === run.id);
  if (idx >= 0) state.runs[idx] = mergeRun(state.runs[idx], run);
  else state.runs.push(run);
  state.busy = state.runs.some((r) => r.status === "running");
  if (state.busy && run.threadId) ensureRunPoll(run.threadId);
}

function getOrAddRun(m: any): ThreadRun {
  let r = state.runs.find((x) => x.id === m.runId);
  if (!r) {
    r = {
      id: m.runId, threadId: m.threadId, gear: m.gear ?? state.gear, provider: m.provider, model: m.model,
      status: "running", outputText: "", toolEvents: [], workerEvents: [], startedAt: new Date().toISOString(),
    };
    state.runs.push(r);
  }
  return r;
}

export function notifyIfAllowed(title: string, body: string): void {
  if (effectiveByKey("notifications") === false) return;
  if (typeof document !== "undefined" && !document.hidden) return;
  if (typeof Notification === "undefined") return;
  try {
    if (Notification.permission === "granted") new Notification(title, { body });
    else if (Notification.permission === "default") void Notification.requestPermission().then((p) => { if (p === "granted") new Notification(title, { body }); });
  } catch { /* notification optional */ }
}

function handleRunEvent(m: any): void {
  if (!m.runId) return;
  if (m.threadId && m.threadId !== state.threadId) {
    if (m.type === "run.completed" || m.type === "run.canceled" || m.type === "run.error") void loadThreads();
    if (m.type === "run.worker") void loadWork();
    return;
  }
  const previous = state.runs.find((run) => run.id === m.runId);
  if (previous && previous.status !== "running") return;
  const r = getOrAddRun(m);
  if (m.type === "run.started") {
    r.status = "running"; r.gear = m.gear ?? r.gear; r.provider = m.provider ?? r.provider; r.model = m.model ?? r.model;
    r.handoffSourceId = m.handoffSourceId ?? r.handoffSourceId;
    state.busy = true;
    ensureRunPoll(r.threadId);
    emit("thread", "composer");
  } else if (m.type === "run.plan_ready") {
    emit("plan-ready", "thread");
  } else if (m.type === "run.thinking") {
    r.thinkingText = (r.thinkingText ?? "") + (m.text ?? "");
    emit("run-thinking");
  } else if (m.type === "run.delta") {
    r.outputText = (r.outputText ?? "") + (m.text ?? "");
    const el = document.querySelector<HTMLElement>(`[data-run-delta="${CSS.escape(r.id)}"]`);
    if (el) {
      if (el.closest(".live-run-card")?.classList.contains("open") !== runOpen(r)) {
        emit("thread");
        return;
      }
      const sc = document.getElementById("thread-scroll");
      const follow = sc && atLatest(sc);
      el.textContent = r.outputText || "";
      const sum = document.querySelector<HTMLElement>(`[data-run-summary="${CSS.escape(r.id)}"]`);
      if (sum) sum.textContent = runSummaryText(r);
      if (sc && follow) sc.scrollTop = sc.scrollHeight;
    } else emit("thread");
  } else if (m.type === "run.tool") {
    r.toolEvents ??= [];
    const detail = m.detail ?? "";
    const cur = [...r.toolEvents].reverse().find((t) => t.name === m.name && (t.detail === detail || t.status === "running"));
    if (cur) cur.status = m.status ?? "done";
    else r.toolEvents.push({ name: m.name, detail, status: m.status ?? "running" });
    emit("thread");
  } else if (m.type === "run.worker") {
    r.workerEvents ??= [];
    const cur = [...r.workerEvents].reverse().find((w) => w.worker === m.worker);
    if (cur) { cur.status = m.status; cur.summary = m.summary ?? cur.summary; cur.worktree = m.worktree ?? cur.worktree; cur.provider = m.provider ?? cur.provider; cur.model = m.model ?? cur.model; cur.effort = m.effort ?? cur.effort; }
    else r.workerEvents.push({ worker: m.worker, provider: m.provider, model: m.model, effort: m.effort, worktree: m.worktree, status: m.status, summary: m.summary });
    emit("thread"); void loadWork();
  } else if (m.type === "run.completed") {
    r.status = "completed"; r.finalMessageId = m.messageId ?? r.finalMessageId; r.tokensEstimate = m.tokensEstimate; r.elapsedMs = m.elapsedMs;
    state.runExpanded[r.id] = showDetailedSteps() && state.runExpanded[r.id] !== false;
    state.busy = state.runs.some((x) => x.status === "running");
    notifyIfAllowed("VectoCode finished", `${modeLabel(r.gear)} run completed`);
    void refreshThread(m.threadId); void loadWork();
  } else if (m.type === "run.canceled") {
    r.status = "canceled";
    state.runExpanded[r.id] = showDetailedSteps() && state.runExpanded[r.id] !== false;
    state.busy = state.runs.some((x) => x.status === "running");
    void refreshThread(m.threadId);
  } else if (m.type === "run.error") {
    r.status = "error"; r.error = m.message ?? "Run failed";
    state.busy = state.runs.some((x) => x.status === "running");
    toast(r.error || "Run failed", true);
    notifyIfAllowed("VectoCode run error", r.error || "Run failed");
    void refreshThread(m.threadId);
  }
}

// Saved runs can include several progress events per worker. Keep the first
// display order and the last reported state, matching a live run.worker update.
export function latestWorkers(r: ThreadRun) {
  return Array.from(new Map(r.workerEvents?.map(w => [w.worker, w])).values());
}

// Only explicit user choices override automatic folding during a live run.
export function runOpen(r: ThreadRun): boolean {
  const choice=state.runExpanded[r.id];
  if (choice!==undefined) return choice;
  if (showDetailedSteps() || r.status==="error" || r.error) return true;
  if (r.status!=="running") return false;
  if (r.toolEvents?.some(t=>/error|fail|denied/i.test(t.status)) ||
      r.workerEvents?.some(w=>/error|fail|denied/i.test(w.status))) return true;
  const text=r.outputText ?? "";
  return (r.toolEvents?.length ?? 0)<4 && latestWorkers(r).length<3 &&
    text.length<=650 && !/\S{96}|\d{24}|```|~~~|(?:[^\n]*\n){7}/.test(text);
}

export function runSummaryText(r: ThreadRun): string {
  const tools = r.toolEvents?.length ?? 0;
  const workers = latestWorkers(r).length;
  const steps = tools ? `${tools} ${tools === 1 ? "step" : "steps"}` : "";
  const team = workers ? `${workers} ${workers === 1 ? "helper" : "helpers"}` : "";
  const open = runOpen(r);
  const status = r.status === "running" ? "Working" : r.status === "canceled" ? "Stopped" :
    r.status === "error" ? "Error" : "Finished";
  const attention = r.toolEvents?.some(t=>/error|fail|denied/i.test(t.status)) ||
    latestWorkers(r).some(w=>/error|fail|denied/i.test(w.status));
  const duration = r.status !== "running" && r.elapsedMs ? `${(r.elapsedMs / 1000).toFixed(1)}s` : "";
  return [status,attention?"Check details":"",steps,team,duration,
    open ? (r.status === "running" ? "" : "Hide details") : "Show details"].filter(Boolean).join(" · ");
}

let ws: WebSocket | null = null;
let retry = 0;
function connectEvents(): void {
  if (!state.live || state.demo) return;
  try {
    ws = new WebSocket(wsUrl("/ws/events"));
  } catch { return; }
  ws.onopen = () => { retry = 0; };
  ws.onmessage = (ev) => {
    let m: any; try { m = JSON.parse(ev.data); } catch { return; }
    if (String(m.type ?? "").startsWith("run.")) handleRunEvent(m);
    else if (m.type === "thread.updated") void refreshThread(m.threadId);
    else if (m.type === "triage.updated") { void loadWork(); notifyIfAllowed("VectoCode Needs OK", "Work is ready for your review."); }
    else if (m.type === "compaction.done") void refreshThread(m.threadId);
    else if (m.type === "quota.updated") void loadQuota(false);
    else if (m.type === "hive.post") emit("work");
    else if (m.type === "plugins.updated" && (m.scope === "workspace" || m.projectId === state.projectId)) {
      void loadCommands();
      emit("plugins-updated");
    }
  };
  ws.onclose = () => { retry = Math.min(retry + 1, 6); setTimeout(connectEvents, 800 * 2 ** retry); };
  ws.onerror = () => ws?.close();
}

export function currentProjectName(): string { return activeProject()?.name ?? "No project"; }

export async function patchProject(id: string, body: Record<string, unknown>): Promise<Project | null> {
  try {
    const r = await patch<{ project: Project }>(`/api/projects/${encodeURIComponent(id)}`, body);
    if (!r.project || r.project.id !== id) {
      toast("The engine did not confirm the project change.", true);
      return null;
    }
    const i = state.projects.findIndex((p) => p.id === id);
    if (i >= 0) state.projects[i] = r.project;
    else state.projects.push(r.project);
    emit("projects", "composer");
    return r.project;
  } catch (e) {
    toast((e as Error).message, true);
    return null;
  }
}

export async function deleteProject(id: string): Promise<boolean> {
  try {
    const r = await del<{ ok?: boolean; id?: string }>(`/api/projects/${encodeURIComponent(id)}`);
    if (r && r.ok === false) throw new Error("The engine did not confirm project removal.");
    const wasActive = state.projectId === id;
    state.projects = state.projects.filter((p) => p.id !== id);
    if (wasActive) {
      await newChat(true);
    }
    await Promise.all([loadProjects(), loadThreads()]);
    return true;
  } catch (e) {
    toast((e as Error).message, true);
    return false;
  }
}

export async function revealProjectFolder(projectId: string, path?: string): Promise<boolean> {
  try {
    await post<{ ok: boolean; path?: string }>("/api/system/reveal-folder", {
      projectId,
      ...(path ? { path } : {}),
    });
    return true;
  } catch (e) {
    toast((e as Error).message || "Could not open this folder in File Explorer.", true);
    return false;
  }
}

export async function startProjectChat(projectId: string): Promise<void> {
  if (!state.projects.some((p) => p.id === projectId)) {
    toast("Project unavailable. Reload the project list or choose a different folder.", true);
    return;
  }
  state.sb.collapsed[`p:${projectId}`] = false;
  persist();
  if (state.projectId !== projectId) {
    await selectProject(projectId);
  }
  await newChat(false);
}

export async function loadWorktrees(): Promise<void> {
  if (!activeProject()) { state.worktrees = []; emit("composer", "files", "changes"); return; }
  const project = state.projectId;
  const r = await tryGet<{ worktrees: typeof state.worktrees }>(`/api/projects/${project}/worktrees`, { worktrees: [] });
  if (state.projectId !== project) return;
  state.worktrees = r.worktrees;
  if (missingWorktree()) toast("This worktree is unavailable. Choose another folder to continue.", true);
  emit("composer", "files", "changes");
}


