import { get, post, patch, del, q, tryGet, wsUrl, ApiError } from "./api";
import { state, emit, persist, toast, activeThread, activeProject } from "./state";
import { PARITY_COMMANDS } from "./generated/parity";
import { lsGet } from "./dom";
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

export async function loadProjects(): Promise<void> {
  const savedRaw = (() => { try { return localStorage.getItem("vc.project"); } catch { return null; } })();
  if (state.projectId === "default") state.projectId = null;
  const r = await tryGet<{ projects: Project[] }>("/api/projects", { projects: [] });
  state.projects = r.projects;
  const firstActive = state.projects.find((p) => !p.archived)?.id ?? state.projects[0]?.id ?? null;
  if (state.projectId !== null) {
    if (!state.projects.some((p) => p.id === state.projectId)) state.projectId = firstActive;
  } else if (savedRaw === null && !projectsLoadedOnce) {
    state.projectId = firstActive;
  }
  projectsLoadedOnce = true;
  persist();
  emit("projects");
}

export async function loadThreads(): Promise<void> {
  const r = await tryGet<{ threads: Thread[] }>("/api/threads", { threads: [] });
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
  const liveIds = r.providers.filter((p) => p.installed).flatMap((p) => p.models ?? []);
  const pickedExplicitly = !!localStorage.getItem("vc.modelPicked");
  if (liveIds.length && (!liveIds.includes(state.model) || (!pickedExplicitly && LEGACY_PLACEHOLDER_MODELS.has(state.model)))) {
    state.model = liveIds[0];
    persist();
  }
  emit("composer", "work");
}
export async function loadCommands(): Promise<void> {
  const r = await tryGet<{ commands: CommandItem[] }>(`/api/commands${q({ project_id: state.projectId })}`, { commands: [] });
  if (r.commands.length) {
    // keep the built-in list complete even if the engine returns fewer
    const have = new Set(r.commands.map((c) => c.name));
    const extra = PARITY_COMMANDS.filter((c) => !have.has(c.name)).map((c) => ({ ...c, source: "builtin" }));
    state.commands = [...r.commands, ...extra];
  }
  emit("commands");
}
export async function loadWork(): Promise<void> {
  const r = await tryGet<{ items: TriageItem[] }>(`/api/work/triage${q({ project_id: state.projectId })}`, { items: [] });
  state.triage = r.items;
  emit("work", "threads");
}
export async function loadArtifacts(): Promise<void> {
  const r = await tryGet<{ artifacts: any[] }>(`/api/artifacts${q({ project_id: state.projectId })}`, { artifacts: [] });
  state.artifacts = r.artifacts;
  emit("outputs");
}

export function applyThreadDefaults(): void {
  const m = effectiveByKey("model"); const e = effectiveByKey("effort"); const s = effectiveByKey("shieldMode");
  const liveIds = state.providers.filter((p) => p.installed).flatMap((p) => p.models ?? []);
  if (typeof m === "string" && !localStorage.getItem("vc.model") && (!liveIds.length || (liveIds.includes(m) && !LEGACY_PLACEHOLDER_MODELS.has(m)))) state.model = m;
  if (typeof e === "string" && !localStorage.getItem("vc.effort")) state.effort = e;
  if (typeof s === "string" && !localStorage.getItem("vc.shield")) state.shield = s as any;
}

export async function selectProject(id: string | null): Promise<void> {
  const nextId = !id || id === "default" ? null : id;
  const changed = state.projectId !== nextId;
  state.projectId = nextId;
  if (!nextId || changed) {
    state.worktree = "main";
    if (!nextId) state.worktrees = [];
    emit("project-reset");
  }
  persist();
  await Promise.all([loadSettings(), loadWork(), loadCommands(), loadArtifacts(), loadWorktrees()]);
  emit("projects", "composer", "work", "files", "changes", "context", "outputs");
}

export async function openThread(id: string | null): Promise<void> {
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
      const nextPid = !rawPid || rawPid === "default" || !state.projects.some((p) => p.id === rawPid) ? null : rawPid;
      const nextWt = nextPid ? (t.worktree || "main") : "main";
      projectChanged = state.projectId !== nextPid;
      worktreeChanged = state.worktree !== nextWt;
      state.projectId = nextPid;
      state.worktree = nextWt;
      if (!nextPid) state.worktrees = [];
      state.gear = t.gear; if (t.shieldMode) state.shield = t.shieldMode; if (t.model) state.model = t.model; if (t.effort) state.effort = t.effort;
      persist();
      if (projectChanged) emit("project-reset");
      else if (worktreeChanged) emit("worktree-reset");
      else emit("outputs-exit-big");
    }
  } else {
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
    const tools = (local.toolEvents?.length ?? 0) > (server.toolEvents?.length ?? 0) ? local.toolEvents : server.toolEvents;
    const workers = (local.workerEvents?.length ?? 0) > (server.workerEvents?.length ?? 0) ? local.workerEvents : server.workerEvents;
    return { ...server, outputText: out, toolEvents: tools, workerEvents: workers };
  }
  return server;
}

export async function refreshMessages(): Promise<void> {
  const id = state.threadId; if (!id) return;
  try {
    const [mr, rr] = await Promise.all([
      get<{ messages: Message[]; queuedSteers?: any[] }>(`/api/threads/${id}/messages`),
      tryGet<{ runs: ThreadRun[] }>(`/api/threads/${id}/runs`, { runs: [] }),
    ]);
    if (state.threadId !== id) return;
    state.messages = mr.messages; state.steers = mr.queuedSteers ?? [];
    const byId = new Map(state.runs.map((r) => [r.id, r]));
    state.runs = rr.runs.map((sr) => {
      const merged = mergeRun(byId.get(sr.id), sr);
      if (state.runExpanded[merged.id] === undefined) state.runExpanded[merged.id] = merged.status === "running";
      return merged;
    });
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
  state.threadId = null; state.messages = []; state.notes = []; state.steers = []; state.runs = []; state.busy = false; state.view = "chat"; state.chips = [];
  if (clearProject) {
    state.projectId = null;
    state.worktree = "main";
    state.worktrees = [];
    emit("project-reset");
    persist();
  } else {
    emit("outputs-exit-big");
  }
  emit("nav", "thread", "composer", "threads", "projects", "work", "files", "changes", "context", "outputs");
  setTimeout(() => document.getElementById("prompt")?.focus(), 30);
  if (clearProject && hadProject) {
    await Promise.all([loadSettings(), loadWork(), loadCommands(), loadArtifacts()]);
  }
}

export async function createThread(title: string): Promise<Thread | null> {
  try {
    const r = await post<{ thread: Thread }>("/api/threads", {
      projectId: state.projectId ?? "", worktree: state.worktree || "main", title: title.slice(0, 60) || "New Chat",
      gear: state.gear, model: state.model, effort: state.effort, shieldMode: state.shield,
    });
    state.threads.unshift(r.thread);
    return r.thread;
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "The engine is not running, so chats cannot start yet." : (e as Error).message, true);
    return null;
  }
}

export async function patchThread(id: string, body: Record<string, unknown>): Promise<boolean> {
  try {
    const r = await patch<{ thread: Thread }>(`/api/threads/${id}`, body);
    const i = state.threads.findIndex((t) => t.id === id);
    if (i >= 0 && r.thread) state.threads[i] = r.thread;
    emit("threads", "thread", "composer");
    return true;
  } catch (e) { toast((e as Error).message, true); return false; }
}

export async function deleteThread(id: string): Promise<boolean> {
  try {
    await del(`/api/threads/${id}`);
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
  if (state.runExpanded[run.id] === undefined) state.runExpanded[run.id] = run.status === "running";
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
  if (state.runExpanded[r.id] === undefined) state.runExpanded[r.id] = true;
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
  const r = getOrAddRun(m);
  if (m.type === "run.started") {
    r.status = "running"; r.gear = m.gear ?? r.gear; r.provider = m.provider ?? r.provider; r.model = m.model ?? r.model;
    state.runExpanded[r.id] = true; state.busy = true;
    ensureRunPoll(r.threadId);
    emit("thread", "composer");
  } else if (m.type === "run.delta") {
    r.outputText = (r.outputText ?? "") + (m.text ?? "");
    const el = document.querySelector<HTMLElement>(`[data-run-delta="${CSS.escape(r.id)}"]`);
    if (el) {
      el.textContent = r.outputText || "";
      const sum = document.querySelector<HTMLElement>(`[data-run-summary="${CSS.escape(r.id)}"]`);
      if (sum) sum.textContent = runSummaryText(r);
      const sc = document.getElementById("thread-scroll");
      if (sc && sc.scrollHeight - sc.scrollTop - sc.clientHeight < 120) sc.scrollTop = sc.scrollHeight;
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
    const cur = r.workerEvents.find((w) => w.worker === m.worker);
    if (cur) { cur.status = m.status; cur.summary = m.summary ?? cur.summary; cur.worktree = m.worktree ?? cur.worktree; cur.provider = m.provider ?? cur.provider; }
    else r.workerEvents.push({ worker: m.worker, provider: m.provider, worktree: m.worktree, status: m.status, summary: m.summary });
    emit("thread"); void loadWork();
  } else if (m.type === "run.completed") {
    r.status = "completed"; r.finalMessageId = m.messageId ?? r.finalMessageId; r.tokensEstimate = m.tokensEstimate; r.elapsedMs = m.elapsedMs;
    state.runExpanded[r.id] = false;
    state.busy = state.runs.some((x) => x.status === "running");
    notifyIfAllowed("VectoCode finished", `${r.gear} run completed`);
    void refreshThread(m.threadId); void loadWork();
  } else if (m.type === "run.canceled") {
    r.status = "canceled";
    state.runExpanded[r.id] = false;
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

export function runSummaryText(r: ThreadRun): string {
  const tools = r.toolEvents?.length ?? 0;
  const workers = r.workerEvents?.length ?? 0;
  const chars = r.outputText?.length ?? 0;
  const toolLabel = tools ? `${tools} ${tools === 1 ? "tool" : "tools"}` : workers ? `${workers} ${workers === 1 ? "helper" : "helpers"}` : "working";
  const open = !!state.runExpanded[r.id];
  if (r.status === "running") return `Working · ${toolLabel}${chars ? ` · ${chars} chars` : ""}${open ? "" : " · Show details"}`;
  if (r.status === "canceled") return `Stopped · ${toolLabel} · ${open ? "Hide details" : "Show details"}`;
  if (r.status === "error") return `Error · ${toolLabel} · ${open ? "Hide details" : "Show details"}`;
  const dur = r.elapsedMs ? ` · ${(r.elapsedMs / 1000).toFixed(1)}s` : "";
  return `Thought & ran ${tools} ${tools === 1 ? "tool" : "tools"}${dur} · ${open ? "Hide details" : "Show details"}`;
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
  };
  ws.onclose = () => { retry = Math.min(retry + 1, 6); setTimeout(connectEvents, 800 * 2 ** retry); };
  ws.onerror = () => ws?.close();
}

export function currentProjectName(): string { return activeProject()?.name ?? "No project"; }

export async function loadWorktrees(): Promise<void> {
  if (!state.projectId) { state.worktrees = []; emit("composer", "files", "changes"); return; }
  const r = await tryGet<{ worktrees: any[] }>(`/api/projects/${state.projectId}/worktrees`, { worktrees: [] });
  state.worktrees = r.worktrees;
  if (state.worktrees.length && !state.worktrees.some((w) => w.name === state.worktree)) state.worktree = state.worktrees[0].name;
  emit("composer", "files", "changes");
}


