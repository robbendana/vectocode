import "./fleet-visual.css";
import { esc, icon, markSvg } from "./dom";
import { translated as tr } from "./i18n";
import { literal } from "./modes";
import {
  clusterNameFor,
  constellationMap,
  modelOf,
  modelText,
  motionPulseDot,
  roleGroups,
  signalsMap,
  statusDot,
  toneLabel,
  vesselEmblem,
  workerTone,
  type FleetViewportTier,
  type ModelRef,
  type Worker,
  type WorkerTone,
} from "./fleet-map";

export type FleetStageTab = "overview" | "board" | "members" | "graph";
export type FleetPanelAlias = FleetStageTab | "map" | "list" | "activity";
export type { FleetViewportTier };

export interface FleetBoardEvent {
  workerId: string;
  status: string;
  at: number;
  received?: string[];
  summary?: string;
  seq?: number;
  toWorkerId?: string;
}

export interface FleetStageData {
  goal: string;
  title?: string;
  status?: string;
  workers: Worker[];
  selected: string;
  board?: FleetBoardEvent[];
  startedAtMs?: number;
  observedAtMs?: number;
  maxParallel?: number;
  maxMinutes?: number | null;
  maxCalls?: number | null;
  integrationWorktree?: string;
  integrationStatus?: string;
  integrationSummary?: string;
  summary?: string;
  goalLead?: ModelRef | null;
  isRun?: boolean;
  activityFor?: string;
  boardQuery?: string;
  lastSeenSeq?: number;
  elapsed?: (w: Worker) => string;
}

export interface FleetStageRenderOptions {
  tab?: FleetPanelAlias;
  disabled?: boolean;
  showTabs?: boolean;
  tabAction?: string;
  memberAction?: string;
  stopAction?: string;
  tabMetaHtml?: string;
  compact?: boolean;
  tier?: FleetViewportTier;
  expanded?: boolean;
  showExpand?: boolean;
}

export interface FleetStageFilterPatch {
  activityFor?: string;
  boardQuery?: string;
}

export function normalizeStageTab(panel?: string): FleetStageTab {
  switch ((panel ?? "").toLowerCase()) {
    case "board":
    case "activity":
      return "board";
    case "members":
    case "list":
      return "members";
    case "graph":
    case "map":
      return "graph";
    default:
      return "overview";
  }
}

export function detectStageTier(width: number): FleetViewportTier {
  if (width >= 700) return "wide";
  if (width >= 480) return "medium";
  return "narrow";
}

// ---------- Module-scoped interactive UI, ResizeObserver & replay state ----------

interface StageUiState {
  runKey: string;
  boardQuery: string;
  activityFor: string;
  graphMode: "formation" | "signals";
  pacing: "even" | "realtime";
  speed: 1 | 2 | 4;
  hideInactive: boolean;
  expandBroadcasts: boolean;
  selectedCluster: string;
  tier: FleetViewportTier;
  tierObserved: boolean;
  cursor: number | null; // null = Live
  playing: boolean;
  lastData?: FleetStageData;
  lastOpts?: FleetStageRenderOptions;
}

const ui: StageUiState = {
  runKey: "",
  boardQuery: "",
  activityFor: "",
  graphMode: "formation",
  pacing: "even",
  speed: 1,
  hideInactive: false,
  expandBroadcasts: false,
  selectedCluster: "",
  tier: "narrow",
  tierObserved: false,
  cursor: null,
  playing: false,
};

let replayTimer: number | undefined;
let filterCallback: ((patch: FleetStageFilterPatch) => void) | undefined;
let delegatedBound = false;
let stageResizeObserver: ResizeObserver | undefined;
let observedStageEl: HTMLElement | null = null;

function stopReplayTimer() {
  if (replayTimer !== undefined) {
    window.clearTimeout(replayTimer);
    replayTimer = undefined;
  }
}

function stageRunKey(data: FleetStageData): string {
  return `${data.startedAtMs ?? 0}|${data.goal.slice(0, 80)}|${data.workers.map(w => w.id).join(",")}`;
}

function resolveTier(opts?: FleetStageRenderOptions): FleetViewportTier {
  if (opts?.tier) return opts.tier;
  if (ui.tierObserved) return ui.tier;
  if (typeof document !== "undefined") {
    const host = document.querySelector<HTMLElement>("[data-fv-stage], #rp-body .vc-work-page, #rp-body");
    const w = host?.clientWidth ?? 0;
    if (w > 0) return detectStageTier(w);
  }
  return opts?.compact ? "narrow" : "medium";
}

function syncStageContext(data: FleetStageData, opts?: FleetStageRenderOptions) {
  const key = stageRunKey(data);
  if (key !== ui.runKey) {
    stopReplayTimer();
    ui.runKey = key;
    ui.cursor = null;
    ui.playing = false;
    ui.selectedCluster = "";
    ui.boardQuery = data.boardQuery ?? "";
    ui.activityFor = data.activityFor ?? "";
  } else {
    if (data.activityFor !== undefined && data.activityFor !== ui.activityFor) {
      ui.activityFor = data.activityFor;
    }
    if (data.boardQuery !== undefined && data.boardQuery !== ui.boardQuery) {
      ui.boardQuery = data.boardQuery;
    }
  }
  ui.lastData = data;
  ui.lastOpts = opts;
}

// ---------- Formatting & Snapshot Helpers ----------

function formatDuration(ms: number): string {
  const sec = Math.max(0, Math.floor(ms / 1000));
  const pad = (n: number) => String(n).padStart(2, "0");
  if (sec >= 3600) {
    return `${Math.floor(sec / 3600)}:${pad(Math.floor(sec / 60) % 60)}:${pad(sec % 60)}`;
  }
  return `${pad(Math.floor(sec / 60))}:${pad(sec % 60)}`;
}

function formatSpanWords(ms: number): string {
  const sec = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  if (m >= 60) {
    const h = Math.floor(m / 60);
    return `${h}h ${m % 60}m`;
  }
  return m > 0 ? `${m}m ${s}s` : `${s}s`;
}

function computeElapsed(data: FleetStageData, w: Worker, cutoffAt?: number): string {
  if (data.elapsed && cutoffAt === undefined) return data.elapsed(w);
  const board = data.board ?? [];
  const log = board.filter(e => e.workerId === w.id && (cutoffAt === undefined || e.at <= cutoffAt));
  const start = log.find(e => e.status === "running")?.at;
  const end = log.find(e => e.status !== "running" && e.status !== "tool")?.at ?? cutoffAt ?? data.observedAtMs;
  return start && end && end >= start ? " · " + formatDuration(end - start) : "";
}

function normalizedBoard(data: FleetStageData): (FleetBoardEvent & { seq: number })[] {
  const raw = data.board?.length ? data.board : [];
  return raw.map((e, i) => ({ ...e, seq: e.seq ?? i + 1 }));
}

function workerLabel(workers: Worker[], w: Worker): string {
  return workers.some(other => other.id !== w.id && other.role === w.role)
    ? `${w.name}`
    : w.name || w.role;
}

function firstLine(text: string): string {
  const clean = text.trim();
  const idx = clean.search(/\r?\n/);
  return idx >= 0 ? clean.slice(0, idx).trim() : clean;
}

function secondLine(text: string): string {
  const clean = text.trim();
  const idx = clean.search(/\r?\n/);
  return idx >= 0 ? clean.slice(idx).trim() : "";
}

function spinnerSvg(): string {
  return `<span class="fv-spinner" aria-hidden="true"><svg viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="5.8" stroke="currentColor" stroke-opacity="0.22" stroke-width="1.8"/><path d="M8 2.2A5.8 5.8 0 0 1 13.8 8" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/></svg></span>`;
}

function transportIcon(kind: "start" | "prev" | "play" | "pause" | "next"): string {
  const paths: Record<typeof kind, string> = {
    start: "M5 4v8M12 4.5 7 8l5 3.5V4.5Z",
    prev: "M10.5 4.2 6 8l4.5 3.8",
    play: "M6 4.2 12.2 8 6 11.8V4.2Z",
    pause: "M5.5 4v8M10.5 4v8",
    next: "M5.5 4.2 10 8l-4.5 3.8",
  };
  const fill = kind === "play" || kind === "start" ? "currentColor" : "none";
  return `<svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="${paths[kind]}" fill="${fill}" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
}

function reducedMotionActive(): boolean {
  return (
    (typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) ||
    (typeof document !== "undefined" && !!document.querySelector('[data-vc-motion="reduced"]'))
  );
}

interface ReplaySnapshot {
  workers: Worker[];
  board: (FleetBoardEvent & { seq: number })[];
  totalEvents: number;
  cursor: number;
  isLive: boolean;
  spanMs: number;
  currentOffsetMs: number;
  recentWorkerIds: Set<string>;
  recentKey: string;
  cutoffAt?: number;
}

function buildSnapshot(data: FleetStageData): ReplaySnapshot {
  const allBoard = normalizedBoard(data);
  const totalEvents = allBoard.length;
  const origin = data.startedAtMs ?? allBoard[0]?.at ?? 0;
  const lastAt = data.observedAtMs ?? allBoard[allBoard.length - 1]?.at ?? origin;
  const spanMs = Math.max(0, lastAt - origin);

  const isLive = ui.cursor === null || totalEvents === 0 || ui.cursor >= totalEvents;
  const cursor = isLive ? totalEvents : Math.max(0, Math.min(totalEvents, ui.cursor!));
  const board = isLive ? allBoard : allBoard.slice(0, cursor);
  const lastEvent = board[board.length - 1];
  const cutoffAt = isLive ? undefined : (lastEvent?.at ?? origin);
  const currentOffsetMs = lastEvent && origin ? Math.max(0, lastEvent.at - origin) : (isLive ? spanMs : 0);

  const recentWorkerIds = new Set<string>();
  let recentKey = "";
  if (lastEvent) {
    recentWorkerIds.add(lastEvent.workerId);
    if (lastEvent.received?.length) {
      recentKey = `${lastEvent.received[lastEvent.received.length - 1]}->${lastEvent.workerId}`;
    } else if (lastEvent.toWorkerId) {
      recentKey = `${lastEvent.workerId}->${lastEvent.toWorkerId}`;
    } else if (lastEvent.status === "completed") {
      recentKey = `${lastEvent.workerId}->__director__`;
    } else if (lastEvent.status === "running") {
      recentKey = `__director__->${lastEvent.workerId}`;
    }
  }

  if (isLive || !totalEvents) {
    return { workers: data.workers, board, totalEvents, cursor, isLive, spanMs, currentOffsetMs, recentWorkerIds, recentKey, cutoffAt };
  }

  const reconstructed = data.workers.map(w => {
    const mine = board.filter(e => e.workerId === w.id);
    if (!mine.length) {
      return { ...w, status: "queued", summary: "", received: [] as string[] };
    }
    const latest = mine[mine.length - 1];
    const received = [...new Set(mine.flatMap(e => e.received ?? []))];
    return {
      ...w,
      status: latest.status === "tool" ? "running" : latest.status,
      summary: latest.summary || w.summary || "",
      received,
    };
  });

  return { workers: reconstructed, board, totalEvents, cursor, isLive, spanMs, currentOffsetMs, recentWorkerIds, recentKey, cutoffAt };
}

// ---------- 4-Tab Bar (+ 1-Click Expand Button) ----------

export function fleetTabsHtml(
  activeTab: FleetStageTab,
  opts: {
    disabled?: boolean;
    action?: string;
    counts?: { board?: number; members?: number; active?: number };
    metaHtml?: string;
    expanded?: boolean;
    showExpand?: boolean;
  } = {},
): string {
  const dis = opts.disabled ? "disabled" : "";
  const tabs: { id: FleetStageTab; label: string; count?: number }[] = [
    { id: "overview", label: tr("Overview") },
    { id: "board", label: tr("Board"), count: opts.counts?.board },
    { id: "members", label: tr("Members"), count: opts.counts?.members },
    { id: "graph", label: tr("Graph") },
  ];
  const expanded = !!opts.expanded;
  const expandBtn = opts.showExpand !== false
    ? `<button class="fv-expand-btn" type="button" data-act="toggle-rp-expand" aria-pressed="${expanded}" title="${esc(tr(expanded ? "Show chat" : "Expand VectoFleet"))}" aria-label="${esc(tr(expanded ? "Show chat" : "Expand VectoFleet"))}">${icon(expanded ? "collapse" : "expand", 13)}<span class="fv-expand-label">${esc(tr(expanded ? "Compact" : "Expand"))}</span></button>`
    : "";
  return `<div class="fv-tabs-bar">
    <div class="fv-tabs" role="tablist" aria-label="${esc(tr("VectoFleet views"))}">${tabs.map(t => {
      const active = t.id === activeTab;
      const countHtml = t.count !== undefined && t.count > 0
        ? `<span class="fv-tab-count">${t.count}</span>` : "";
      return `<button class="fv-tab" type="button" role="tab" data-act="fleet-view" data-id="${t.id}" aria-selected="${active}" ${dis}>${esc(t.label)}${countHtml}</button>`;
    }).join("")}</div>
    ${opts.metaHtml || expandBtn ? `<span class="fv-tabs-end">${opts.metaHtml ? `<span class="fv-tab-meta">${opts.metaHtml}</span>` : ""}${expandBtn}</span>` : ""}
  </div>`;
}

// ---------- Animated Orbital Vector Formation Stage (Horizontal Wide/Medium + Vertical Narrow) ----------

export function fleetLaunchStageHtml(
  data: FleetStageData,
  opts: { compact?: boolean; memberAction?: string; tier?: FleetViewportTier } = {},
): string {
  const workers = data.workers;
  const compact = !!opts.compact;
  const tier: FleetViewportTier = opts.tier ?? resolveTier({ compact });
  const isClustered = workers.length > 12 || (tier === "narrow" && workers.length > 6);
  const doneCount = workers.filter(w => workerTone(w) === "done").length;
  const runningCount = workers.filter(w => workerTone(w) === "running").length;
  const rawStatus = (data.status ?? "").toLowerCase();
  const isStarting = rawStatus === "starting" || rawStatus === "planning";
  const isLive = runningCount > 0 || rawStatus === "running" || isStarting;
  const animOk = isLive && !reducedMotionActive();

  interface StageItem {
    id: string;
    name: string;
    sub: string;
    tone: WorkerTone;
    sample: Worker;
    right: string;
    selected: boolean;
  }

  let items: StageItem[];
  if (isClustered) {
    const byCluster = new Map<string, Worker[]>();
    for (const w of workers) {
      const k = clusterNameFor(w);
      const list = byCluster.get(k) ?? [];
      list.push(w);
      byCluster.set(k, list);
    }
    items = [...byCluster.entries()].slice(0, 6).map(([name, list]) => {
      const d = list.filter(m => workerTone(m) === "done").length;
      const r = list.filter(m => workerTone(m) === "running").length;
      const b = list.filter(m => workerTone(m) === "blocked").length;
      const tone: WorkerTone = b ? "blocked" : r ? "running" : d === list.length ? "done" : "waiting";
      const target = list.find(m => m.id === data.selected) ?? list.find(m => workerTone(m) === "running") ?? list[0];
      return {
        id: target.id,
        name,
        sub: `${d}/${list.length} ${tr("done")}`,
        tone,
        sample: list[0],
        right: `${list.length} ${tr("agents")}`,
        selected: list.some(m => m.id === data.selected),
      };
    });
  } else {
    items = workers.slice(0, 6).map(w => {
      const tone = workerTone(w);
      const time = computeElapsed(data, w).replace(/^ · /, "");
      return {
        id: w.id,
        name: w.name,
        sub: compact ? "" : w.role,
        tone,
        sample: w,
        right: time || toneLabel(tone, w.status),
        selected: w.id === data.selected,
      };
    });
  }

  const overflow = isClustered ? 0 : Math.max(0, workers.length - 6);
  const nodesHtml = items.map(st => {
    const label = `${st.name}${st.sub ? " · " + st.sub : ""} · ${toneLabel(st.tone)}`;
    return `<button class="fv-vessel-node" type="button" data-act="fleet-member" data-id="${esc(st.id)}"
      aria-pressed="${st.selected}" title="${esc(label)}" aria-label="${esc(label)}">
      ${vesselEmblem(st.sample, 14)}
      ${statusDot(st.tone)}
      <span class="fv-vessel-node-copy">
        <b class="ell" translate="no">${esc(st.name)}</b>
        ${st.sub ? `<small class="ell" translate="no">${esc(st.sub)}</small>` : ""}
      </span>
      <span class="fv-vessel-right">${esc(st.right)}</span>
    </button>`;
  }).join("");

  const overflowNote = overflow > 0
    ? `<small class="fv-replay-summary">+${overflow} ${esc(tr("more agents in fleet"))}</small>` : "";

  // Narrow (< 480px): Clean vertical Director -> Active Workstreams/Tasks flow
  if (tier === "narrow") {
    const vRingR = 20;
    const vCirc = 2 * Math.PI * vRingR;
    const vFrac = workers.length ? doneCount / workers.length : 0;
    const vDash = `${(vCirc * vFrac).toFixed(1)} ${vCirc.toFixed(1)}`;
    const donePct = Math.round(vFrac * 100);
    const activePct = Math.min(100 - donePct, Math.round((runningCount / Math.max(1, workers.length)) * 100));
    const stemPath = "M 12 0 L 12 22";
    return `<div class="fv-orbital-card">
      <div class="fv-vertical-stage" data-live="${isLive}" role="region" aria-label="${esc(tr("VectoFleet formation diagram"))}">
        <div class="fv-vertical-director">
          <div class="fv-vertical-hub-badge">
            <svg class="fv-vertical-hub-ring" viewBox="0 0 48 48" aria-hidden="true">
              <g transform="rotate(-90 24 24)">
                <circle class="fv-hub-ring-track" cx="24" cy="24" r="${vRingR}"/>
                <circle class="fv-hub-ring-progress" cx="24" cy="24" r="${vRingR}" stroke-dasharray="${vDash}"/>
              </g>
              <circle class="fv-hub-ring-sweep" cx="24" cy="24" r="22.5"/>
            </svg>
            ${markSvg(18)}
          </div>
          <div class="fv-vertical-dir-copy">
            <div class="fv-vertical-dir-row">
              <b>${esc(tr("Director"))}</b>
              <span class="fv-num">${doneCount}/${workers.length} ${esc(tr("done"))}</span>
            </div>
            <div class="fv-progress-track">
              <span class="fv-progress-done" style="width:${donePct}%"></span>
              <span class="fv-progress-active" style="width:${activePct}%"></span>
            </div>
          </div>
        </div>
        <div class="fv-vertical-stem" aria-hidden="true">
          <svg viewBox="0 0 24 22">
            <path class="fv-orbital-arc-base" data-tone="${isLive ? "running" : "done"}" d="${stemPath}"/>
            ${animOk ? motionPulseDot(stemPath, { tone: isStarting ? "waiting" : "sent", dur: 1.5, index: 0, radius: 2.4 }) : ""}
          </svg>
        </div>
        <div class="fv-orbital-vessels">${nodesHtml}</div>
      </div>
      ${overflowNote}
    </div>`;
  }

  // Wide / Medium (>= 480px): 3-column horizontal Director -> curved trajectories -> Vessels
  const ringR = 40;
  const circ = 2 * Math.PI * ringR;
  const frac = workers.length ? doneCount / workers.length : 0;
  const progDash = `${(circ * frac).toFixed(1)} ${circ.toFixed(1)}`;

  const count = Math.max(1, items.length);
  const fanH = Math.max(120, count * 44);
  const midY = fanH / 2;

  const pathsSvg = items.map((st, i) => {
    const ty = count === 1 ? midY : ((i + 0.5) / count) * fanH;
    const d = `M 0 ${midY.toFixed(1)} C 42 ${midY.toFixed(1)}, 56 ${ty.toFixed(1)}, 100 ${ty.toFixed(1)}`;
    const activePulse = animOk && (st.tone === "running" || isStarting || (st.tone === "waiting" && rawStatus === "running"));
    return `<g>
      <path class="fv-orbital-arc-base" data-tone="${st.tone}" d="${d}"/>
      ${activePulse ? motionPulseDot(d, { tone: st.tone === "done" ? "done" : st.tone === "waiting" ? "waiting" : "sent", dur: 2.5, index: i, radius: 2.6 }) : ""}
    </g>`;
  }).join("");

  return `<div class="fv-orbital-card">
    <div class="fv-orbital-stage" data-live="${isLive}" role="region" aria-label="${esc(tr("VectoFleet formation diagram"))}">
      <div class="fv-orbital-hub-col">
        <div class="fv-director-hub">
          <svg class="fv-director-hub-ring" viewBox="0 0 92 92" aria-hidden="true">
            <g transform="rotate(-90 46 46)">
              <circle class="fv-hub-ring-track" cx="46" cy="46" r="${ringR}"/>
              <circle class="fv-hub-ring-progress" cx="46" cy="46" r="${ringR}" stroke-dasharray="${progDash}"/>
            </g>
            <circle class="fv-hub-ring-sweep" cx="46" cy="46" r="44"/>
          </svg>
          ${markSvg(compact ? 21 : 24)}
          <small>${esc(tr("Director"))}</small>
        </div>
      </div>
      <div class="fv-orbital-fan-col">
        <svg class="fv-orbital-fan" viewBox="0 0 100 ${fanH}" preserveAspectRatio="none" aria-hidden="true">${pathsSvg}</svg>
      </div>
      <div class="fv-orbital-vessels">${nodesHtml}</div>
    </div>
    ${overflowNote}
  </div>`;
}

// ---------- Bottom Crew Roster Strip ----------

export function fleetCrewStripHtml(
  workers: Worker[],
  selected: string,
  opts: { memberAction?: string; elapsed?: (w: Worker) => string } = {},
): string {
  if (!workers.length) return "";
  const elapsed = opts.elapsed ?? (() => "");
  const runningCount = workers.filter(w => workerTone(w) === "running").length;
  const doneCount = workers.filter(w => workerTone(w) === "done").length;
  return `<div class="fv-crew-strip" role="region" aria-label="${esc(tr("Crew roster"))}">
    <div class="fv-crew-label">
      <span>${esc(tr("Crew"))} · ${workers.length}</span>
      <span class="fv-num">${runningCount ? `${runningCount} ${esc(tr("working"))} · ` : ""}${doneCount}/${workers.length} ${esc(tr("done"))}</span>
    </div>
    <div class="fv-crew-grid">
      ${workers.map(w => {
        const tone = workerTone(w);
        const m = modelOf(w);
        const modelShort = m ? m.model.split("/").pop() ?? m.model : "";
        const time = elapsed(w).replace(/^ · /, "");
        const title = `${w.name} · ${w.role} · ${modelText(m)} · ${toneLabel(tone, w.status)}`;
        return `<button class="fv-crew-chip" type="button" data-act="fleet-member" data-id="${esc(w.id)}"
          aria-pressed="${w.id === selected}" title="${esc(title)}" aria-label="${esc(title)}">
          ${vesselEmblem(w, 13)}
          ${statusDot(tone)}
          <span class="ell" translate="no">${esc(w.name)}</span>
          ${modelShort || time ? `<span class="fv-crew-chip-meta ell fv-num" translate="no">${esc(time || modelShort)}</span>` : ""}
        </button>`;
      }).join("")}
    </div>
  </div>`;
}

// ---------- Tab 1: Overview ----------

export function fleetOverviewHtml(data: FleetStageData, opts: FleetStageRenderOptions = {}): string {
  const tier = resolveTier(opts);
  const workers = data.workers;
  const board = normalizedBoard(data);
  const running = workers.filter(w => workerTone(w) === "running");
  const blocked = workers.filter(w => workerTone(w) === "blocked");
  const done = workers.filter(w => workerTone(w) === "done");
  const waiting = workers.filter(w => {
    const t = workerTone(w);
    return t === "waiting" || t === "idle";
  });

  const isStartingState = !board.length && running.length === 0 && done.length === 0 && blocked.length === 0;
  const headline = data.title || firstLine(data.goal) || tr("VectoFleet mission");
  const sub = data.title ? data.goal : secondLine(data.goal);
  const runElapsed = data.startedAtMs && data.observedAtMs && data.observedAtMs > data.startedAtMs
    ? formatDuration(data.observedAtMs - data.startedAtMs) : "";
  const runActive = running.length > 0 || (data.status ?? "").toLowerCase() === "running";
  const statusTone: WorkerTone = runActive ? "running"
    : blocked.length ? "blocked"
    : done.length === workers.length && workers.length > 0 ? "done"
    : "waiting";
  const statusLabel = runActive ? tr("Running")
    : blocked.length ? tr("Needs attention")
    : data.status ? tr(data.status) : toneLabel(statusTone);

  const goalCard = `<section class="fv-goal-card" aria-label="${esc(tr("Mission goal"))}">
    <div class="fv-goal-head">
      <span class="fv-goal-eyebrow">${esc(tr("Goal"))}</span>
      <span class="fv-goal-status">${statusDot(statusTone)}<span>${esc(statusLabel)}${runElapsed ? " · " + esc(runElapsed) : ""}</span></span>
    </div>
    <div class="fv-goal-title">${literal(headline)}</div>
    ${sub ? `<div class="fv-goal-sub">${literal(sub)}</div>` : ""}
  </section>`;

  const crewStrip = fleetCrewStripHtml(workers, data.selected, {
    elapsed: w => computeElapsed(data, w),
  });

  if (isStartingState) {
    const launchDiagram = fleetLaunchStageHtml(data, { compact: false, tier });
    return `<div class="fv-overview">
      ${goalCard}
      ${launchDiagram}
      <div class="fv-launch-copy">
        <div class="fv-launch-headline">${esc(tr("Coordinating VectoFleet formation"))}</div>
        <ul class="fv-pillars">
          <li><b>${esc(tr("One goal"))}</b><span>${esc(tr("Shared mission routed by the director"))}</span></li>
          <li><b>${esc(tr("Parallel worktrees"))}</b><span>${esc(tr("Isolated Git copies keep edits safe"))}</span></li>
          <li><b>${esc(tr("One live feed"))}</b><span>${esc(tr("Real-time handoffs and status updates"))}</span></li>
        </ul>
      </div>
      ${crewStrip}
    </div>`;
  }

  const liveStage = fleetLaunchStageHtml(data, { compact: true, tier });

  const runningSection = running.length ? `<section class="fv-section-card" aria-label="${esc(tr("Running agents"))}">
    <div class="fv-section-head">
      <span>${esc(tr("Running"))} ${running.length}</span>
      ${data.maxParallel ? `<span class="fv-num">${running.length}/${data.maxParallel} ${esc(tr("slots"))}</span>` : ""}
    </div>
    ${running.map(w => {
      const step = w.summary || `${w.folder} · ${w.readOnly ? tr("Read only") : tr("May edit")}`;
      const time = computeElapsed(data, w).replace(/^ · /, "");
      return `<button class="fv-running-row" type="button" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${w.id === data.selected}">
        ${spinnerSvg()}
        <span class="fv-running-copy">
          <b class="ell">${literal(w.task || w.role)}</b>
          <small class="ell">${literal(step)}${time ? " · " + esc(time) : ""}</small>
        </span>
        <span class="fv-agent-pill">
          ${vesselEmblem(w, 13)}
          <span class="ell" translate="no">${esc(w.name)}</span>
        </span>
      </button>`;
    }).join("")}
  </section>` : "";

  const blockedSection = blocked.length ? `<section class="fv-section-card" aria-label="${esc(tr("Agents needing attention"))}">
    <div class="fv-section-head">
      <span>${esc(tr("Needs attention"))} ${blocked.length}</span>
    </div>
    ${blocked.map(w => {
      const reason = w.blockers?.[0] || w.summary || w.reason || tr("Needs review");
      return `<button class="fv-running-row" type="button" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${w.id === data.selected}">
        ${statusDot("blocked")}
        <span class="fv-running-copy">
          <b class="ell">${literal(w.task || w.role)}</b>
          <small class="ell">${literal(reason)}</small>
        </span>
        <span class="fv-agent-pill">
          ${vesselEmblem(w, 13)}
          <span class="ell" translate="no">${esc(w.name)}</span>
        </span>
      </button>`;
    }).join("")}
  </section>` : "";

  const total = Math.max(1, workers.length);
  const donePct = Math.round((done.length / total) * 100);
  const activePct = Math.min(100 - donePct, Math.round((running.length / total) * 100));
  const progressBar = `<section class="fv-progress-block" aria-label="${esc(tr("Task progress"))}">
    <div class="fv-progress-head">
      <b>${done.length} ${esc(tr("of"))} ${workers.length} ${esc(tr("tasks done"))}</b>
      <small>${running.length} ${esc(tr("working"))} · ${waiting.length} ${esc(tr("waiting"))}${blocked.length ? ` · ${blocked.length} ${esc(tr("blocked"))}` : ""}</small>
    </div>
    <div class="fv-progress-track" role="progressbar" aria-valuenow="${done.length}" aria-valuemin="0" aria-valuemax="${workers.length}">
      <span class="fv-progress-done" style="width:${donePct}%"></span>
      <span class="fv-progress-active" style="width:${activePct}%"></span>
    </div>
  </section>`;

  const groups = roleGroups(workers);
  const byStage = new Map<number, Worker[]>();
  for (const w of workers) {
    const depth = groups?.find(g => g.members.includes(w))?.depth ?? 0;
    const list = byStage.get(depth) ?? [];
    list.push(w);
    byStage.set(depth, list);
  }
  const stages = [...byStage.entries()].sort(([a], [b]) => a - b);
  const threadsHtml = `<div class="fv-threads" role="region" aria-label="${esc(tr("Workstreams"))}">
    ${stages.map(([stageIndex, list], idx) => {
      const stageDone = list.filter(w => workerTone(w) === "done").length;
      const stageTitle = stages.length > 1
        ? `${tr("Workstream")} ${stageIndex + 1}`
        : tr("Workstreams");
      return `<details class="fv-thread-group" id="fv-thread-stage-${stageIndex}" ${idx === 0 ? "open" : ""}>
        <summary>
          <span class="fv-thread-chev" aria-hidden="true">${icon("chevr", 13)}</span>
          <span>${esc(stageTitle)}</span>
          <span class="fv-thread-meta">${stageDone}/${list.length} ${esc(tr("done"))}</span>
        </summary>
        <div class="fv-thread-list">
          ${list.map(w => {
            const tone = workerTone(w);
            const time = computeElapsed(data, w).replace(/^ · /, "");
            return `<button class="fv-thread-row" type="button" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${w.id === data.selected}">
              ${statusDot(tone)}
              <span class="fv-running-copy">
                <span class="fv-thread-row-title ell">${literal(w.role)}${w.name && w.name !== w.role ? ` · ${literal(w.name)}` : ""}</span>
                <span class="fv-thread-row-sub ell">${literal(w.summary || w.task)}</span>
              </span>
              <span class="fv-state-text fv-num" data-tone="${tone}">${esc(time || toneLabel(tone, w.status))}</span>
            </button>`;
          }).join("")}
        </div>
      </details>`;
    }).join("")}
  </div>`;

  return `<div class="fv-overview">
    ${goalCard}
    ${liveStage}
    ${runningSection}
    ${blockedSection}
    ${progressBar}
    ${threadsHtml}
    ${crewStrip}
  </div>`;
}

// ---------- Tab 2: Board (Live Feed) ----------

function renderBoardFeedRows(data: FleetStageData): string {
  const workers = data.workers;
  const byId = new Map(workers.map(w => [w.id, w]));
  const origin = data.startedAtMs ?? 0;
  const allEntries = normalizedBoard(data);
  const query = ui.boardQuery.trim().toLowerCase();
  const filterId = ui.activityFor;

  const entries: (FleetBoardEvent & { seq: number })[] = allEntries.length
    ? allEntries
    : workers.map((w, i) => ({
        workerId: w.id,
        status: w.status || "queued",
        at: 0,
        received: [] as string[],
        summary: w.summary || "",
        seq: i + 1,
      }));

  const filtered = entries.filter(e => {
    if (filterId && e.workerId !== filterId && !e.received?.includes(filterId) && e.toWorkerId !== filterId) {
      return false;
    }
    if (!query) return true;
    const w = byId.get(e.workerId);
    const haystack = [
      w?.name ?? "", w?.role ?? "", e.status, e.summary ?? "",
      ...(e.received ?? []).map(id => byId.get(id)?.name ?? id),
    ].join(" ").toLowerCase();
    return haystack.includes(query);
  });

  if (!filtered.length) {
    const hasFilters = !!(query || filterId);
    return `<div class="fv-board-empty">
      <span>${esc(tr(hasFilters ? "No matching updates on the board." : "No activity yet. Worker handoffs and updates will appear here."))}</span>
      ${hasFilters ? `<button class="fv-link-btn" type="button" data-fv-board-clear>${esc(tr("Clear filters"))}</button>` : ""}
    </div>`;
  }

  let insertedNewDivider = false;
  const lastSeen = data.lastSeenSeq;

  return filtered.map((e, i) => {
    const w = byId.get(e.workerId);
    if (!w) return "";
    const tone = workerTone({ ...w, status: e.status });
    const handed = (e.received?.length ?? 0) > 0;
    const senderNames = (e.received ?? []).map(id => {
      const s = byId.get(id);
      return s ? `@${workerLabel(workers, s)}` : `@${id}`;
    });
    const sourceText = handed && senderNames.length > 3
      ? `${senderNames.length} ${tr("reports")}`
      : senderNames.join(", ");
    const targetName = `@${workerLabel(workers, w)}`;
    const toTarget = e.toWorkerId ? byId.get(e.toWorkerId) : undefined;
    const routeHtml = handed
      ? `<span class="fv-board-route">${literal(sourceText)} <span class="fv-board-arrow" aria-hidden="true">→</span> ${literal(targetName)}</span>`
      : toTarget
        ? `<span class="fv-board-route">${literal(targetName)} <span class="fv-board-arrow" aria-hidden="true">→</span> ${literal("@" + workerLabel(workers, toTarget))}</span>`
        : `<span class="fv-board-route">${literal(targetName)}</span>`;

    const badgeText = handed ? tr("Report sent")
      : e.status === "tool" ? tr("Tool")
      : toneLabel(tone, e.status);
    const timeStr = origin && e.at ? formatDuration(e.at - origin) : "";

    let divider = "";
    if (!insertedNewDivider && lastSeen !== undefined && e.seq > lastSeen && i > 0) {
      insertedNewDivider = true;
      divider = `<div class="fv-board-new" role="separator"><span>${esc(tr("New"))}</span></div>`;
    }

    return `${divider}<button class="fv-board-item fleet-event" type="button" data-kind="event-${i}" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${w.id === data.selected}">
      <span class="fv-board-item-head">
        ${vesselEmblem(w, 14)}
        ${statusDot(tone)}
        ${routeHtml}
        <span class="fv-state-text" data-tone="${tone}">${esc(badgeText)}</span>
        <span class="fv-board-meta">
          ${timeStr ? `<time>${esc(timeStr)}</time>` : ""}
          <span class="fv-mono">#${e.seq}</span>
        </span>
      </span>
      ${e.summary ? `<span class="fv-board-body">${literal(e.summary)}</span>` : ""}
    </button>`;
  }).join("");
}

export function fleetBoardHtml(data: FleetStageData, _opts: FleetStageRenderOptions = {}): string {
  const workers = data.workers;
  const twoDigits = (i: number) => String(i + 1).padStart(2, "0");
  return `<div class="fv-board" data-fv-board>
    <div class="fv-board-bar">
      <label class="fv-search-wrap">
        <span class="sr">${esc(tr("Search board updates"))}</span>
        ${icon("search", 14)}
        <input class="fv-search-input" type="search" autocomplete="off" data-fv-board-search value="${esc(ui.boardQuery)}" placeholder="${esc(tr("Search handoffs, updates, or members…"))}" aria-label="${esc(tr("Search board updates"))}">
      </label>
      <select class="fv-board-select" id="fleet-owner" data-fv-board-filter aria-label="${esc(tr("Filter activity"))}">
        <option value="" ${!ui.activityFor ? "selected" : ""}>${esc(tr("All members"))}</option>
        ${workers.map((w, i) => `<option translate="no" value="${esc(w.id)}" ${ui.activityFor === w.id ? "selected" : ""}>${twoDigits(i)} · ${esc(w.name)}</option>`).join("")}
      </select>
    </div>
    <div class="fv-board-feed fleet-timeline" data-fv-board-feed role="group" aria-label="${esc(tr("Team activity"))}">
      ${renderBoardFeedRows(data)}
    </div>
  </div>`;
}

// ---------- Tab 3: Members (Grouped Flat Hairline Roster) ----------

export function fleetMembersHtml(data: FleetStageData, _opts: FleetStageRenderOptions = {}): string {
  const workers = data.workers;
  const board = normalizedBoard(data);
  const canStopRun = !!data.isRun && (data.status ?? "").toLowerCase() === "running";

  const lastSeqFor = (id: string) => {
    for (let i = board.length - 1; i >= 0; i--) {
      if (board[i].workerId === id) return board[i].seq;
    }
    return 0;
  };

  const groups: { key: string; title: string; items: Worker[] }[] = [
    { key: "active", title: tr("Active"), items: workers.filter(w => workerTone(w) === "running") },
    {
      key: "waiting",
      title: tr("Waiting"),
      items: workers.filter(w => {
        const t = workerTone(w);
        return t === "blocked" || t === "waiting" || t === "idle";
      }),
    },
    {
      key: "done",
      title: tr("Done"),
      items: workers.filter(w => {
        const t = workerTone(w);
        return t === "done" || t === "stopped";
      }),
    },
  ].filter(g => g.items.length > 0);

  if (!groups.length) {
    return `<div class="fv-members"><div class="fv-board-empty">${esc(tr("No fleet members assigned yet."))}</div></div>`;
  }

  return `<div class="fv-members" role="region" aria-label="${esc(tr("Fleet members"))}">
    ${groups.map(g => `<section class="fv-member-group" aria-label="${esc(g.title)} ${g.items.length}">
      <div class="fv-member-group-head">
        <span>${esc(g.title)}</span>
        <span class="fv-num">${g.items.length}</span>
      </div>
      ${g.items.map(w => {
        const tone = workerTone(w);
        const model = w.pin ?? modelOf(w);
        const seq = lastSeqFor(w.id);
        const time = computeElapsed(data, w).replace(/^ · /, "");
        const canStopThis = canStopRun && (tone === "running" || tone === "waiting");
        const scope = [w.folder || ".", w.worktree ? `${tr("worktree")} ${w.worktree}` : "", tr(w.readOnly ? "Read only" : "May edit")].filter(Boolean).join(" · ");
        return `<div class="fv-member-item">
          <button class="fv-member-main" type="button" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${w.id === data.selected}">
            <span class="fv-member-avatar">
              ${vesselEmblem(w, 16)}
              ${statusDot(tone)}
            </span>
            <span class="fv-member-body">
              <span class="fv-member-top">
                <span class="fv-member-name ell" translate="no">@${esc(w.name)}</span>
                <span class="fv-state-text" data-tone="${tone}">${esc(toneLabel(tone, w.status))}</span>
                <span class="fv-member-role ell" translate="no">${esc(w.role)}</span>
              </span>
              <span class="fv-member-scope">
                <span class="fv-mono ell">${esc(scope)}</span>
              </span>
              <span class="fv-member-step">${literal(w.summary || w.task)}</span>
            </span>
            <span class="fv-member-right">
              <span class="fv-member-model ell" translate="no">${esc(modelText(model))}${seq ? ` · #${seq}` : ""}</span>
              ${time ? `<span class="fv-num">${esc(time)}</span>` : ""}
            </span>
          </button>
          ${canStopThis ? `<button class="fv-member-stop" type="button" data-act="fleet-stop" data-id="${esc(w.id)}" aria-label="${esc(tr("Stop") + " " + w.name)}" title="${esc(tr("Stop assignment"))}">${icon("x", 14)}</button>` : ""}
        </div>`;
      }).join("")}
    </section>`).join("")}
  </div>`;
}

// ---------- Tab 4: Graph (Timeline Scrubber + 3-Tier Formation | Signals) ----------

function renderGraphCanvas(data: FleetStageData, snap: ReplaySnapshot, opts: FleetStageRenderOptions): string {
  const tier = resolveTier(opts);
  const elapsedFn = (w: Worker) => computeElapsed(data, w, snap.cutoffAt);
  const isLive = snap.isLive
    ? (snap.workers.some(w => workerTone(w) === "running") || (data.status ?? "").toLowerCase() === "running")
    : ui.playing;
  const reducedMotion = reducedMotionActive();

  if (ui.graphMode === "signals") {
    return signalsMap(snap.workers, data.selected, {
      status: data.status,
      board: snap.board,
      elapsed: elapsedFn,
      hideInactive: ui.hideInactive,
      expandBroadcasts: ui.expandBroadcasts,
      live: isLive,
      recentKey: snap.recentKey,
      tier,
      reducedMotion,
    });
  }
  return constellationMap(snap.workers, data.selected, {
    goal: data.goal,
    status: data.status,
    board: snap.board,
    elapsed: elapsedFn,
    live: isLive,
    recentWorkerIds: snap.recentWorkerIds,
    tier,
    selectedCluster: ui.selectedCluster,
    reducedMotion,
  });
}

function replaySummaryText(snap: ReplaySnapshot): string {
  if (!snap.totalEvents) return tr("No recorded events yet");
  if (snap.isLive) {
    return `${snap.totalEvents} ${tr(snap.totalEvents === 1 ? "event" : "events")} ${tr("over")} ${formatSpanWords(snap.spanMs)}`;
  }
  return `${tr("Event")} ${snap.cursor} ${tr("of")} ${snap.totalEvents} · ${formatSpanWords(snap.currentOffsetMs)}`;
}

export function fleetGraphHtml(data: FleetStageData, opts: FleetStageRenderOptions = {}): string {
  const snap = buildSnapshot(data);
  const max = Math.max(0, snap.totalEvents);
  const pct = max > 0 ? Math.round((snap.cursor / max) * 100) : 100;
  const noEvents = max === 0;
  const runActive = (data.status ?? "").toLowerCase() === "running" || data.workers.some(w => workerTone(w) === "running");
  const liveDotTone: WorkerTone = !snap.isLive ? "idle" : runActive ? "running" : "done";

  return `<div class="fv-graph-shell" data-fv-graph>
    <div class="fv-replay-bar" role="region" aria-label="${esc(tr("Timeline replay controls"))}">
      <div class="fv-replay-top">
        <div class="fv-transport" role="group" aria-label="${esc(tr("Replay transport"))}">
          <button class="fv-transport-btn fv-transport-step" type="button" data-fv-replay="start" aria-label="${esc(tr("Jump to start"))}" title="${esc(tr("Jump to start"))}" ${noEvents ? "disabled" : ""}>${transportIcon("start")}</button>
          <button class="fv-transport-btn fv-transport-step" type="button" data-fv-replay="prev" aria-label="${esc(tr("Previous event"))}" title="${esc(tr("Previous event"))}" ${noEvents || snap.cursor <= 0 ? "disabled" : ""}>${transportIcon("prev")}</button>
          <button class="fv-transport-btn" type="button" data-fv-replay="toggle" aria-pressed="${ui.playing}" aria-label="${esc(tr(ui.playing ? "Pause replay" : "Play replay"))}" title="${esc(tr(ui.playing ? "Pause replay" : "Play replay"))}" ${noEvents ? "disabled" : ""}>${transportIcon(ui.playing ? "pause" : "play")}</button>
          <button class="fv-transport-btn fv-transport-step" type="button" data-fv-replay="next" aria-label="${esc(tr("Next event"))}" title="${esc(tr("Next event"))}" ${noEvents || snap.cursor >= max ? "disabled" : ""}>${transportIcon("next")}</button>
        </div>
        <div class="fv-scrubber-wrap">
          <input class="fv-scrubber" type="range" data-fv-scrubber min="0" max="${max}" value="${snap.cursor}" style="--fv-progress:${pct}%" aria-label="${esc(tr("Timeline scrubber"))}" ${noEvents ? "disabled" : ""}>
        </div>
        <button class="fv-live-btn" type="button" data-fv-replay="live" data-live-state="${snap.isLive ? "live" : "scrub"}" aria-pressed="${snap.isLive}" title="${esc(tr("Jump to live state"))}">
          ${statusDot(liveDotTone)}
          <span>${esc(snap.isLive ? tr("Live") : `#${snap.cursor} · ${tr("Live")}`)}</span>
        </button>
      </div>
      <div class="fv-replay-bottom">
        <span class="fv-replay-summary" data-fv-replay-summary>${esc(replaySummaryText(snap))}</span>
        <div class="fv-replay-controls">
          <div class="fv-graph-mode" role="tablist" aria-label="${esc(tr("Graph layout"))}">
            <button type="button" role="tab" data-fv-graph-mode="formation" aria-selected="${ui.graphMode === "formation"}">${esc(tr("Formation"))}</button>
            <button type="button" role="tab" data-fv-graph-mode="signals" aria-selected="${ui.graphMode === "signals"}">${esc(tr("Signals"))}</button>
          </div>
          ${ui.graphMode === "signals" ? `
            <label class="fv-mini-toggle"><input type="checkbox" data-fv-signals-opt="hideInactive" ${ui.hideInactive ? "checked" : ""}><span>${esc(tr("Hide inactive"))}</span></label>
            <label class="fv-mini-toggle"><input type="checkbox" data-fv-signals-opt="expandBroadcasts" ${ui.expandBroadcasts ? "checked" : ""}><span>${esc(tr("Expand broadcasts"))}</span></label>
          ` : ""}
          <select class="fv-compact-select fv-pacing-select" data-fv-pacing aria-label="${esc(tr("Replay pacing"))}" ${noEvents ? "disabled" : ""}>
            <option value="even" ${ui.pacing === "even" ? "selected" : ""}>${esc(tr("Even pacing"))}</option>
            <option value="realtime" ${ui.pacing === "realtime" ? "selected" : ""}>${esc(tr("Real time"))}</option>
          </select>
          <select class="fv-compact-select" data-fv-speed aria-label="${esc(tr("Replay speed"))}" ${noEvents ? "disabled" : ""}>
            <option value="1" ${ui.speed === 1 ? "selected" : ""}>1x</option>
            <option value="2" ${ui.speed === 2 ? "selected" : ""}>2x</option>
            <option value="4" ${ui.speed === 4 ? "selected" : ""}>4x</option>
          </select>
        </div>
      </div>
    </div>
    <div data-fv-graph-host>
      ${renderGraphCanvas(data, snap, opts)}
    </div>
  </div>`;
}

// ---------- Main 4-Tab Renderer ----------

export function fleetStageHtml(data: FleetStageData, opts: FleetStageRenderOptions = {}): string {
  syncStageContext(data, opts);
  ensureDelegatedHandlers();
  const activeTab = normalizeStageTab(opts.tab);
  const activeTier = resolveTier(opts);
  const showTabs = opts.showTabs !== false;
  const boardCount = data.board?.length ?? 0;
  const activeCount = data.workers.filter(w => workerTone(w) === "running").length;

  const tabsHtml = showTabs
    ? fleetTabsHtml(activeTab, {
        disabled: opts.disabled,
        action: opts.tabAction ?? "fleet-view",
        counts: { board: boardCount, members: data.workers.length, active: activeCount },
        metaHtml: opts.tabMetaHtml,
        expanded: opts.expanded,
        showExpand: opts.showExpand,
      })
    : "";

  const bodyHtml = activeTab === "board"
    ? fleetBoardHtml(data, { ...opts, tier: activeTier })
    : activeTab === "members"
      ? fleetMembersHtml(data, { ...opts, tier: activeTier })
      : activeTab === "graph"
        ? fleetGraphHtml(data, { ...opts, tier: activeTier })
        : fleetOverviewHtml(data, { ...opts, tier: activeTier });

  return `<div class="fv-stage" data-fv-stage data-fv-tab="${activeTab}" data-fv-tier="${activeTier}">
    ${tabsHtml}
    <div class="fv-tab-panel" role="tabpanel">${bodyHtml}</div>
  </div>`;
}

// ---------- In-Place Updates, Tier Observer & Replay Loop ----------

function patchActivePanelForTier(stageEl: HTMLElement) {
  const data = ui.lastData;
  const opts = ui.lastOpts ?? {};
  if (!data) return;
  const tab = normalizeStageTab(stageEl.dataset.fvTab || opts.tab);
  stageEl.dataset.fvTier = ui.tier;
  const panel = stageEl.querySelector<HTMLElement>(".fv-tab-panel");
  if (!panel) return;
  if (tab === "overview") {
    panel.innerHTML = fleetOverviewHtml(data, { ...opts, tier: ui.tier });
  } else if (tab === "graph") {
    const graphHost = stageEl.querySelector<HTMLElement>("[data-fv-graph-host]");
    if (graphHost) {
      const snap = buildSnapshot(data);
      graphHost.innerHTML = renderGraphCanvas(data, snap, { ...opts, tier: ui.tier });
    } else {
      panel.innerHTML = fleetGraphHtml(data, { ...opts, tier: ui.tier });
    }
  }
}

function observeStageElement(root: HTMLElement) {
  const stageEl = root.matches("[data-fv-stage]") ? root : root.querySelector<HTMLElement>("[data-fv-stage]");
  if (!stageEl || typeof ResizeObserver === "undefined") return;
  if (observedStageEl === stageEl) {
    const w = stageEl.clientWidth;
    if (w > 0) {
      const next = detectStageTier(w);
      ui.tierObserved = true;
      if (next !== ui.tier || stageEl.dataset.fvTier !== next) {
        ui.tier = next;
        patchActivePanelForTier(stageEl);
      }
    }
    return;
  }
  stageResizeObserver?.disconnect();
  observedStageEl = stageEl;
  const applyWidth = (w: number) => {
    if (w <= 0) return;
    const next = detectStageTier(w);
    const changed = !ui.tierObserved || next !== ui.tier || stageEl.dataset.fvTier !== next;
    ui.tier = next;
    ui.tierObserved = true;
    if (changed) patchActivePanelForTier(stageEl);
  };
  applyWidth(stageEl.clientWidth);
  stageResizeObserver = new ResizeObserver(entries => {
    const entry = entries[entries.length - 1];
    if (!entry) return;
    applyWidth(entry.contentRect.width);
  });
  stageResizeObserver.observe(stageEl);
}

function patchGraphInPlace(stageEl: HTMLElement) {
  const data = ui.lastData;
  const opts = ui.lastOpts ?? {};
  if (!data) return;
  const snap = buildSnapshot(data);
  const max = Math.max(0, snap.totalEvents);
  const pct = max > 0 ? Math.round((snap.cursor / max) * 100) : 100;

  const host = stageEl.querySelector<HTMLElement>("[data-fv-graph-host]");
  if (host) host.innerHTML = renderGraphCanvas(data, snap, opts);

  const summary = stageEl.querySelector<HTMLElement>("[data-fv-replay-summary]");
  if (summary) summary.textContent = replaySummaryText(snap);

  const scrubber = stageEl.querySelector<HTMLInputElement>("[data-fv-scrubber]");
  if (scrubber) {
    scrubber.max = String(max);
    if (document.activeElement !== scrubber) scrubber.value = String(snap.cursor);
    scrubber.style.setProperty("--fv-progress", `${pct}%`);
  }

  const prevBtn = stageEl.querySelector<HTMLButtonElement>('[data-fv-replay="prev"]');
  if (prevBtn) prevBtn.disabled = max === 0 || snap.cursor <= 0;
  const nextBtn = stageEl.querySelector<HTMLButtonElement>('[data-fv-replay="next"]');
  if (nextBtn) nextBtn.disabled = max === 0 || snap.cursor >= max;

  const playBtn = stageEl.querySelector<HTMLButtonElement>('[data-fv-replay="toggle"]');
  if (playBtn) {
    playBtn.setAttribute("aria-pressed", String(ui.playing));
    const label = tr(ui.playing ? "Pause replay" : "Play replay");
    playBtn.setAttribute("aria-label", label);
    playBtn.title = label;
    playBtn.innerHTML = transportIcon(ui.playing ? "pause" : "play");
  }

  const liveBtn = stageEl.querySelector<HTMLButtonElement>('[data-fv-replay="live"]');
  if (liveBtn) {
    const runActive = (data.status ?? "").toLowerCase() === "running" || data.workers.some(w => workerTone(w) === "running");
    const liveDotTone: WorkerTone = !snap.isLive ? "idle" : runActive ? "running" : "done";
    liveBtn.dataset.liveState = snap.isLive ? "live" : "scrub";
    liveBtn.setAttribute("aria-pressed", String(snap.isLive));
    liveBtn.innerHTML = `${statusDot(liveDotTone)}<span>${esc(snap.isLive ? tr("Live") : `#${snap.cursor} · ${tr("Live")}`)}</span>`;
  }

  if (snap.recentWorkerIds.size && !reducedMotionActive()) {
    animateFleetTransfers(stageEl, snap.recentWorkerIds);
  }
}

function patchGraphFull(stageEl: HTMLElement) {
  const data = ui.lastData;
  const opts = ui.lastOpts ?? {};
  if (!data) return;
  const panel = stageEl.querySelector<HTMLElement>(".fv-tab-panel");
  if (panel && stageEl.dataset.fvTab === "graph") {
    panel.innerHTML = fleetGraphHtml(data, opts);
  }
}

function scheduleReplayStep() {
  stopReplayTimer();
  if (!ui.playing) return;
  const stageEl = document.querySelector<HTMLElement>("[data-fv-stage][data-fv-tab='graph']");
  const data = ui.lastData;
  if (!stageEl || !stageEl.isConnected || !data) {
    ui.playing = false;
    return;
  }
  const board = normalizedBoard(data);
  const total = board.length;
  if (!total) {
    ui.playing = false;
    patchGraphInPlace(stageEl);
    return;
  }
  const cur = ui.cursor ?? total;
  if (cur >= total) {
    ui.playing = false;
    ui.cursor = null;
    patchGraphInPlace(stageEl);
    return;
  }
  let delay = Math.round(1050 / ui.speed);
  if (ui.pacing === "realtime" && cur > 0 && cur < total) {
    const prevAt = board[cur - 1]?.at ?? 0;
    const nextAt = board[cur]?.at ?? prevAt;
    const delta = Math.max(0, nextAt - prevAt);
    delay = Math.max(150, Math.min(2400, Math.round(delta / ui.speed)));
  }
  replayTimer = window.setTimeout(() => {
    if (!ui.playing) return;
    const next = (ui.cursor ?? 0) + 1;
    if (next >= total) {
      ui.cursor = null;
      ui.playing = false;
    } else {
      ui.cursor = next;
    }
    const mounted = document.querySelector<HTMLElement>("[data-fv-stage][data-fv-tab='graph']");
    if (mounted) patchGraphInPlace(mounted);
    if (ui.playing) scheduleReplayStep();
  }, delay);
}

function patchBoardInPlace(stageEl: HTMLElement) {
  const data = ui.lastData;
  if (!data) return;
  const feed = stageEl.querySelector<HTMLElement>("[data-fv-board-feed]");
  if (feed) feed.innerHTML = renderBoardFeedRows(data);
}

function setHoverFocus(stageEl: HTMLElement, memberId: string) {
  const svg = stageEl.querySelector<SVGSVGElement>(".fv-constellation-svg");
  if (!svg) return;
  svg.querySelectorAll<SVGGElement>("g[data-edge-nodes]").forEach(g => {
    const ids = (g.dataset.edgeNodes ?? "").split(" ");
    g.style.opacity = ids.includes(memberId) ? "1" : "0.22";
  });
}

function clearHoverFocus(stageEl: HTMLElement) {
  const svg = stageEl.querySelector<SVGSVGElement>(".fv-constellation-svg");
  if (!svg) return;
  svg.querySelectorAll<SVGGElement>("g[data-edge-nodes]").forEach(g => {
    g.style.removeProperty("opacity");
  });
}

function ensureDelegatedHandlers() {
  if (delegatedBound || typeof document === "undefined") return;
  delegatedBound = true;

  document.addEventListener("input", event => {
    const target = event.target as HTMLElement | null;
    const stageEl = target?.closest<HTMLElement>("[data-fv-stage]");
    if (!stageEl) return;

    if (target instanceof HTMLInputElement && target.hasAttribute("data-fv-board-search")) {
      ui.boardQuery = target.value;
      patchBoardInPlace(stageEl);
      filterCallback?.({ boardQuery: ui.boardQuery });
      return;
    }

    if (target instanceof HTMLInputElement && target.hasAttribute("data-fv-scrubber")) {
      stopReplayTimer();
      ui.playing = false;
      const val = Number(target.value);
      const max = Number(target.max);
      ui.cursor = val >= max ? null : Math.max(0, val);
      const pct = max > 0 ? Math.round((val / max) * 100) : 100;
      target.style.setProperty("--fv-progress", `${pct}%`);
      patchGraphInPlace(stageEl);
    }
  });

  document.addEventListener("change", event => {
    const target = event.target as HTMLElement | null;
    const stageEl = target?.closest<HTMLElement>("[data-fv-stage]");
    if (!stageEl) return;

    if (target instanceof HTMLSelectElement && target.hasAttribute("data-fv-board-filter")) {
      ui.activityFor = target.value;
      patchBoardInPlace(stageEl);
      filterCallback?.({ activityFor: ui.activityFor });
      return;
    }

    if (target instanceof HTMLSelectElement && target.hasAttribute("data-fv-pacing")) {
      ui.pacing = target.value === "realtime" ? "realtime" : "even";
      if (ui.playing) scheduleReplayStep();
      return;
    }

    if (target instanceof HTMLSelectElement && target.hasAttribute("data-fv-speed")) {
      const n = Number(target.value);
      ui.speed = n === 4 ? 4 : n === 2 ? 2 : 1;
      if (ui.playing) scheduleReplayStep();
      return;
    }

    if (target instanceof HTMLInputElement && target.dataset.fvSignalsOpt) {
      if (target.dataset.fvSignalsOpt === "hideInactive") ui.hideInactive = target.checked;
      if (target.dataset.fvSignalsOpt === "expandBroadcasts") ui.expandBroadcasts = target.checked;
      patchGraphInPlace(stageEl);
    }
  });

  document.addEventListener("click", event => {
    const target = (event.target as HTMLElement | null)?.closest<HTMLElement>(
      "[data-fv-replay], [data-fv-graph-mode], [data-fv-board-clear], [data-fv-cluster]",
    );
    if (!target) return;
    const stageEl = target.closest<HTMLElement>("[data-fv-stage]");
    if (!stageEl) return;

    if (target.hasAttribute("data-fv-board-clear")) {
      ui.boardQuery = "";
      ui.activityFor = "";
      const input = stageEl.querySelector<HTMLInputElement>("[data-fv-board-search]");
      if (input) input.value = "";
      const select = stageEl.querySelector<HTMLSelectElement>("[data-fv-board-filter]");
      if (select) select.value = "";
      patchBoardInPlace(stageEl);
      filterCallback?.({ boardQuery: "", activityFor: "" });
      return;
    }

    const cluster = target.dataset.fvCluster;
    if (cluster !== undefined) {
      ui.selectedCluster = ui.selectedCluster === cluster ? "" : cluster;
      patchGraphInPlace(stageEl);
      return;
    }

    const mode = target.dataset.fvGraphMode;
    if (mode === "formation" || mode === "signals") {
      if (ui.graphMode !== mode) {
        ui.graphMode = mode;
        patchGraphFull(stageEl);
        stageEl.querySelector<HTMLElement>(`[data-fv-graph-mode="${mode}"]`)?.focus({ preventScroll: true });
      }
      return;
    }

    const cmd = target.dataset.fvReplay;
    if (cmd && ui.lastData) {
      const total = normalizedBoard(ui.lastData).length;
      if (!total && cmd !== "live") return;
      if (cmd === "start") {
        stopReplayTimer();
        ui.playing = false;
        ui.cursor = 0;
        patchGraphInPlace(stageEl);
      } else if (cmd === "prev") {
        stopReplayTimer();
        ui.playing = false;
        const cur = ui.cursor ?? total;
        ui.cursor = Math.max(0, cur - 1);
        patchGraphInPlace(stageEl);
      } else if (cmd === "next") {
        stopReplayTimer();
        ui.playing = false;
        const cur = ui.cursor ?? total;
        ui.cursor = cur + 1 >= total ? null : cur + 1;
        patchGraphInPlace(stageEl);
      } else if (cmd === "live") {
        stopReplayTimer();
        ui.playing = false;
        ui.cursor = null;
        patchGraphInPlace(stageEl);
      } else if (cmd === "toggle") {
        if (ui.playing) {
          stopReplayTimer();
          ui.playing = false;
          patchGraphInPlace(stageEl);
        } else {
          if (ui.cursor === null || ui.cursor >= total) ui.cursor = 0;
          ui.playing = true;
          patchGraphInPlace(stageEl);
          scheduleReplayStep();
        }
      }
    }
  });

  document.addEventListener("pointerover", event => {
    const node = (event.target as HTMLElement | null)?.closest<HTMLElement>(".fv-pod[data-id], .fv-sig-node[data-id]");
    if (!node) return;
    const stageEl = node.closest<HTMLElement>("[data-fv-stage]");
    const edgeKey = node.dataset.edgeId || node.dataset.id;
    if (stageEl && edgeKey) setHoverFocus(stageEl, edgeKey);
  });

  document.addEventListener("pointerout", event => {
    const node = (event.target as HTMLElement | null)?.closest<HTMLElement>(".fv-pod[data-id], .fv-sig-node[data-id]");
    if (!node) return;
    const related = event.relatedTarget as HTMLElement | null;
    if (related && node.contains(related)) return;
    const stageEl = node.closest<HTMLElement>("[data-fv-stage]");
    if (stageEl) clearHoverFocus(stageEl);
  });
}

export function bindFleetStage(
  root: HTMLElement,
  onFilterChange?: (patch: FleetStageFilterPatch) => void,
): void {
  if (onFilterChange) filterCallback = onFilterChange;
  ensureDelegatedHandlers();
  observeStageElement(root);
}

export function animateFleetTransfers(root: ParentNode, receiverIds: Iterable<string>): void {
  if (reducedMotionActive()) return;
  const changed = new Set(receiverIds);
  if (!changed.size) return;
  for (const path of root.querySelectorAll<SVGPathElement>(".fleet-transfer")) {
    let receivers: string[] = [];
    try {
      receivers = JSON.parse(path.dataset.receivers || "[]") as string[];
    } catch {
      continue;
    }
    if (receivers.some(id => changed.has(id))) {
      path.animate(
        [
          { strokeDashoffset: "0.1", opacity: 0 },
          { opacity: 1, offset: 0.15 },
          { opacity: 1, offset: 0.85 },
          { strokeDashoffset: "-1", opacity: 0 },
        ],
        { duration: 1050, easing: "cubic-bezier(.22,.56,.32,1)" },
      );
    }
  }
}
