import { lsGet, lsSet } from "./dom";
import type {
  Project, Thread, Message, TriageItem, Quota, Artifact, Gear, Shield, CommandItem, Steer, SysInfo, Provider, Worktree, ThreadRun, VoiceTranscriptCard,
} from "./types";
import type { SettingDef } from "./generated/parity";
import { PARITY_SETTINGS } from "./generated/parity";

export type View = "chat" | "settings" | "extensions" | "schedules" | "security" | "review";
export type RpTab = "work" | "files" | "changes" | "browser" | "context" | "outputs" | "voice";
export type SbGroup = "Project" | "Repo" | "Environment" | "Status" | "None";
export type SbSort = "Last updated" | "Last prompt" | "Manual";

export interface SbPrefs {
  group: SbGroup; sort: SbSort; archivedOnly: boolean; subtitles: boolean; decorations?: boolean; quotaWindow: "week" | "5h"; v?: number;
  filterStatus: string[]; autoPinNeedsOk: boolean; autoPinRunning: boolean; collapsed: Record<string, boolean>; projectsOpen: boolean; extOpen: boolean;
}

export interface State {
  view: View;
  settingsSection: string;
  extTab: string;
  live: boolean;
  demo: boolean;
  projects: Project[];
  projectList: "loading" | "ready" | "unavailable";
  projectId: string | null;
  worktree: string;
  worktrees: Worktree[];
  busy: boolean;
  threads: Thread[];
  threadId: string | null;
  messages: Message[];
  notes: Message[];
  steers: Steer[];
  runs: ThreadRun[];
  runExpanded: Record<string, boolean>;
  transcriptViewer: VoiceTranscriptCard | null;
  triage: TriageItem[];
  quota: Quota | null;
  sys: SysInfo | null;
  providers: Provider[];
  artifacts: Artifact[];
  commands: CommandItem[];
  gear: Gear;
  shield: Shield;
  model: string;
  effort: string;
  executorModel: string;
  executorEffort: string;
  chips: { kind: string; label: string; value: string; text?: string }[];
  rpTab: RpTab;
  workPage: "modes" | "fleet" | "plan" | "checks" | null;
  rpOpen: boolean;
  rpExpanded: boolean;
  rpWidth: number;
  sbOpen: boolean;
  termOpen: boolean;
  underHood: boolean;
  sb: SbPrefs;
  lastPrompt: Record<string, number>;
  manualOrder: string[];
  settingsScope: "global" | "project" | "local";
  draft: string;
}

const defaultSb: SbPrefs = {
  group: "Project", sort: "Last updated", archivedOnly: false, subtitles: false, decorations: true, quotaWindow: "week", v: 2, filterStatus: [],
  autoPinNeedsOk: true, autoPinRunning: false, collapsed: {}, projectsOpen: true, extOpen: false,
};

function loadSbPrefs(): SbPrefs {
  const saved = lsGet<Partial<SbPrefs>>("vc.sb", {});
  const merged: SbPrefs = { ...defaultSb, ...saved };
  if ((saved.v ?? 0) < 2) {
    merged.subtitles = false;
    merged.quotaWindow = "week";
    merged.v = 2;
    lsSet("vc.sb", merged);
  }
  return merged;
}

export const defaultPanelWidth = () => Math.round(Math.min(560, Math.max(335, window.innerWidth * .2965)));
const initialPanelWidth = lsGet<number>("vc.rpWidth", defaultPanelWidth());

export const state: State = {
  view: "chat", settingsSection: "general", extTab: "inherit",
  live: false, demo: false,
  projects: [], projectList: "loading", projectId: lsGet<string | null>("vc.project", null), worktree: lsGet("vc.worktree", "main"), worktrees: [],
  get busy(): boolean {
    return isThreadRunning();
  },
  set busy(value: boolean) {
    // Compatibility shim for legacy callers outside composer/center.
    // Authoritative running state derives from state.runs, active thread status, and pendingSubmitThread.
    if (!value) {
      if (pendingSubmitThread && pendingSubmitThread === state.threadId) {
        pendingSubmitThread = null;
      }
      reconcileThreadIdleStatus(state.threadId);
    }
  },
  threads: [], threadId: null, messages: [], notes: [], steers: [], runs: [], runExpanded: {}, transcriptViewer: null, triage: [], quota: null, sys: null, providers: [], artifacts: [], commands: [],
  gear: "Quick", shield: "Balanced",
  model: "claude-sonnet-4-6", effort: "medium",
  executorModel: "", executorEffort: "",
  chips: [],
  rpTab: lsGet<RpTab>("vc.rpTab", "work"), workPage: null, rpOpen: lsGet("vc.rpOpen", true), rpExpanded: false,
  rpWidth: Number.isFinite(initialPanelWidth) ? Math.max(300, initialPanelWidth) : defaultPanelWidth(),
  sbOpen: lsGet("vc.sbOpen", true), termOpen: false,
  underHood: lsGet("vc.underHood", false),
  sb: loadSbPrefs(),
  lastPrompt: lsGet("vc.lastPrompt", {}), manualOrder: lsGet("vc.manualOrder", []),
  settingsScope: "global", draft: "",
};

export function inProject(id?: string | null): boolean {
  return (!id || id === "default" ? null : id) === state.projectId;
}

export function visibleTriage(): TriageItem[] {
  return state.triage.filter((item) =>
    !state.projects.some((project) => project.id === item.projectId && project.archived)
    && !state.threads.some((thread) => thread.id === item.threadId && thread.archived));
}

export function projectTriage(): TriageItem[] {
  return visibleTriage().filter((item) => !state.projectId || inProject(item.projectId));
}

export function needsAttention(item: TriageItem): boolean {
  if (item.status === "dismissed" || item.bucket === "Dismissed") return false;
  return (!item.status || item.status === "pending") && (item.bucket === "Needs OK" || item.bucket === "Ready to Ship");
}

type Fn = () => void;
const subs = new Map<string, Set<Fn>>();
export function on(topic: string, fn: Fn): void {
  if (!subs.has(topic)) subs.set(topic, new Set());
  subs.get(topic)!.add(fn);
}
export function emit(...topics: string[]): void {
  for (const t of topics) subs.get(t)?.forEach((f) => f());
}
export function persist(): void {
  // A thread's permissions and model are never defaults for another chat.
  lsSet("vc.project", state.projectId); lsSet("vc.worktree", state.worktree);
  if (state.rpTab !== "voice") {
    lsSet("vc.rpTab", state.rpTab); lsSet("vc.rpOpen", state.rpOpen);
  }
  lsSet("vc.rpWidth", state.rpWidth);
  lsSet("vc.sbOpen", state.sbOpen); lsSet("vc.underHood", state.underHood); lsSet("vc.sb", state.sb);
  lsSet("vc.lastPrompt", state.lastPrompt); lsSet("vc.manualOrder", state.manualOrder);
}

let pendingSubmitThread: string | null = null;

function reconcileThreadIdleStatus(threadId: string | null): void {
  if (!threadId) return;
  const threadRuns = state.runs.filter((r) => !r.threadId || r.threadId === threadId);
  if (threadRuns.length > 0 && !threadRuns.some((r) => r.status === "running")) {
    const t = state.threads.find((x) => x.id === threadId);
    if (t && t.status === "running") t.status = "idle";
  }
}

export function setPendingSubmit(threadId: string | null): void {
  pendingSubmitThread = threadId;
}

export function isThreadRunning(threadId: string | null = state.threadId): boolean {
  if (!threadId) return false;
  if (pendingSubmitThread === threadId) return true;
  if (state.runs.some((r) => r.status === "running" && (!r.threadId || r.threadId === threadId))) return true;
  const t = state.threads.find((x) => x.id === threadId);
  return t?.status === "running";
}

export function syncBusyState(): boolean {
  if (pendingSubmitThread && pendingSubmitThread === state.threadId) {
    const hasRunning = state.runs.some((r) => r.status === "running" && (!r.threadId || r.threadId === state.threadId));
    if (hasRunning) pendingSubmitThread = null;
  }
  reconcileThreadIdleStatus(state.threadId);
  return isThreadRunning();
}

export const activeThread = (): Thread | undefined => state.threads.find((t) => t.id === state.threadId);
export const activeProject = (): Project | undefined => state.projects.find((p) => p.id === state.projectId);
export const selectedWorktree = () => state.worktrees.find((w) => [w.name, w.id, w.branch].includes(state.worktree));
export const missingWorktree = () => state.worktree !== "main" && !selectedWorktree();
export const defOf = (key: string): SettingDef | undefined => PARITY_SETTINGS.find((s) => s.key === key);

export function toast(msg: string, warn = false): void {
  const host = document.getElementById("toasts");
  if (!host) return;
  const t = document.createElement("div");
  t.className = "toast" + (warn ? " warn" : "");
  t.textContent = msg;
  host.appendChild(t);
  setTimeout(() => t.remove(), 3200);
}



