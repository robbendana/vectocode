import { lsGet, lsSet } from "./dom";
import type {
  Project, Thread, Message, TriageItem, Quota, Artifact, Schedule, Gear, Shield, CommandItem, Steer, SysInfo, Provider, Worktree, ThreadRun, VoiceTranscriptCard,
} from "./types";
import type { SettingDef } from "./generated/parity";
import { PARITY_SETTINGS } from "./generated/parity";

export type View = "chat" | "settings" | "extensions" | "schedules";
export type RpTab = "work" | "files" | "changes" | "browser" | "context" | "outputs";
export type SbGroup = "Project" | "Repo" | "Environment" | "Status" | "None";
export type SbSort = "Last updated" | "Last prompt" | "Manual";

export interface SbPrefs {
  group: SbGroup; sort: SbSort; archivedOnly: boolean; subtitles: boolean; quotaWindow: "week" | "5h"; v?: number;
  filterStatus: string[]; autoPinNeedsOk: boolean; autoPinRunning: boolean; collapsed: Record<string, boolean>; projectsOpen: boolean; extOpen: boolean;
}

export interface State {
  view: View;
  settingsSection: string;
  extTab: string;
  live: boolean;
  demo: boolean;
  projects: Project[];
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
  chips: { kind: string; label: string; value: string; text?: string }[];
  rpTab: RpTab;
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
  group: "Project", sort: "Last updated", archivedOnly: false, subtitles: false, quotaWindow: "week", v: 2, filterStatus: [],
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

export const state: State = {
  view: "chat", settingsSection: "general", extTab: "inherit",
  live: false, demo: false,
  projects: [], projectId: lsGet<string | null>("vc.project", null), worktree: lsGet("vc.worktree", "main"), worktrees: [], busy: false,
  threads: [], threadId: null, messages: [], notes: [], steers: [], runs: [], runExpanded: {}, transcriptViewer: null, triage: [], quota: null, sys: null, providers: [], artifacts: [], commands: [],
  gear: lsGet<Gear>("vc.gear", "Quick"), shield: lsGet<Shield>("vc.shield", "Balanced"),
  model: lsGet("vc.model", "claude-sonnet-4-6"), effort: lsGet("vc.effort", "medium"),
  chips: [],
  rpTab: lsGet<RpTab>("vc.rpTab", "work"), rpOpen: lsGet("vc.rpOpen", true), rpExpanded: false,
  rpWidth: Math.min(900, Math.max(340, lsGet("vc.rpWidth", 400))),
  sbOpen: lsGet("vc.sbOpen", true), termOpen: false,
  underHood: lsGet("vc.underHood", false),
  sb: loadSbPrefs(),
  lastPrompt: lsGet("vc.lastPrompt", {}), manualOrder: lsGet("vc.manualOrder", []),
  settingsScope: "global", draft: "",
};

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
  lsSet("vc.project", state.projectId); lsSet("vc.worktree", state.worktree); lsSet("vc.gear", state.gear);
  lsSet("vc.shield", state.shield); lsSet("vc.model", state.model); lsSet("vc.effort", state.effort);
  lsSet("vc.rpTab", state.rpTab); lsSet("vc.rpOpen", state.rpOpen); lsSet("vc.rpWidth", state.rpWidth);
  lsSet("vc.sbOpen", state.sbOpen); lsSet("vc.underHood", state.underHood); lsSet("vc.sb", state.sb);
  lsSet("vc.lastPrompt", state.lastPrompt); lsSet("vc.manualOrder", state.manualOrder);
}

export const activeThread = (): Thread | undefined => state.threads.find((t) => t.id === state.threadId);
export const activeProject = (): Project | undefined => state.projects.find((p) => p.id === state.projectId);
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



