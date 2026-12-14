import "./fleet-visual.css";
import { esc, icon, markSvg } from "./dom";
import { literal } from "./modes";
import { translated as tr } from "./i18n";

export const MAX_TEAM_SIZE = 64;
export interface ModelRef { provider: string; model: string }
export interface Assignment {
  id: string; name: string; role: string; folder: string; task: string; check: string;
  readOnly: boolean; dependsOn: string[]; requiredTools: string[]; pin?: ModelRef | null;
}
export interface Worker extends Assignment {
  received?: string[];
  selected?: ModelRef | null; provider?: string; model?: string; reason?: string;
  blockers?: string[]; cost?: string; tools?: string[]; worktree?: string;
  status?: string; summary?: string; pinned?: boolean; selection?: string;
}

export type WorkerTone = "running" | "waiting" | "blocked" | "done" | "stopped" | "idle";
export type VesselKind = "compass" | "shield" | "code" | "eye" | "check" | "layers" | "terminal" | "radar";
export type FleetViewportTier = "wide" | "medium" | "narrow";

export interface SignalBoardEntry {
  workerId: string;
  status: string;
  at?: number;
  received?: string[];
  summary?: string;
  toWorkerId?: string;
  seq?: number;
}

export interface ConstellationOptions {
  goal?: string;
  status?: string;
  board?: SignalBoardEntry[];
  elapsed?: (w: Worker) => string;
  memberAction?: string;
  live?: boolean;
  recentWorkerIds?: Set<string>;
  tier?: FleetViewportTier;
  selectedCluster?: string;
  reducedMotion?: boolean;
}

export interface SignalsOptions {
  status?: string;
  board?: SignalBoardEntry[];
  elapsed?: (w: Worker) => string;
  memberAction?: string;
  hideInactive?: boolean;
  expandBroadcasts?: boolean;
  live?: boolean;
  recentKey?: string;
  tier?: FleetViewportTier;
  reducedMotion?: boolean;
}

export function modelText(model?: ModelRef | null) {
  if (!model) return tr("Unassigned");
  return model.model.toLowerCase().startsWith(model.provider.toLowerCase() + ":")
    ? model.model : model.model + " · " + model.provider;
}
export const modelOf = (w: Worker) => w.selected ?? (w.provider && w.model ? { provider: w.provider, model: w.model } : null);
export const needsHelp = (w: Worker) => !!w.blockers?.length || ["blocked", "failed"].includes(w.status ?? "");
export const statusOf = (w: Worker) => tr(w.status || (needsHelp(w) ? "Blocked" : modelOf(w) ? "Assigned" : "Unassigned"));
export const workerIcon = (w: Worker) => /test|check|qa/i.test(w.role) ? "checkc" :
  /interface|design|ux|accessib/i.test(w.role) ? "eye" : w.readOnly ? "search" : "code";

export function workerTone(w: Pick<Worker, "status" | "blockers" | "selected" | "provider" | "model">): WorkerTone {
  const s = (w.status ?? "").toLowerCase();
  if (w.blockers?.length || s === "blocked" || s === "failed" || s === "error") return "blocked";
  if (s === "running" || s === "working" || s === "active" || s === "tool") return "running";
  if (s === "completed" || s === "done" || s === "passed") return "done";
  if (s === "canceled" || s === "cancelled" || s === "stopped") return "stopped";
  if (s === "queued" || s === "waiting" || s === "pending" || s === "needs_ok" || s === "approval") return "waiting";
  return "idle";
}

export function toneLabel(tone: WorkerTone, rawStatus?: string): string {
  const raw = (rawStatus ?? "").toLowerCase();
  if (raw === "needs_ok" || raw === "approval") return tr("Needs OK");
  if (raw === "failed") return tr("Failed");
  if (raw === "blocked") return tr("Blocked");
  switch (tone) {
    case "running": return tr("Working");
    case "waiting": return tr("Waiting");
    case "blocked": return tr("Blocked");
    case "done": return tr("Done");
    case "stopped": return tr("Stopped");
    default: return tr("Idle");
  }
}

const VESSEL_PATHS: Record<VesselKind, string> = {
  compass: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18Zm3.6 5.4-2.1 5.1-5.1 2.1 2.1-5.1 5.1-2.1Z",
  shield: "M12 3 19 6v5c0 4.4-3 8.1-7 10-4-1.9-7-5.6-7-10V6l7-3Z",
  code: "M8 8 4 12l4 4M16 8l4 4-4 4M13.5 6l-3 12",
  eye: "M2.5 12s3.8-6.5 9.5-6.5S21.5 12 21.5 12s-3.8 6.5-9.5 6.5S2.5 12 2.5 12Zm9.5-2.8a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6Z",
  check: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18Zm-3.2 9.1 2.2 2.3 4.4-4.8",
  layers: "M12 3.5 20.5 8 12 12.5 3.5 8 12 3.5ZM3.5 12.2 12 16.7l8.5-4.5M3.5 16.2 12 20.7l8.5-4.5",
  terminal: "M4 5.5h16a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-11a1 1 0 0 1 1-1ZM7.5 10l3 2-3 2M12.5 14h4",
  radar: "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16Zm0 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8Zm0-5.5v2M12 19.5v2M2.5 12h2M19.5 12h2",
};

const VESSEL_CYCLE: VesselKind[] = ["code", "layers", "compass", "eye", "check", "shield", "terminal", "radar"];

export function vesselKindFor(w: Pick<Worker, "role" | "readOnly" | "name" | "id">): VesselKind {
  const text = `${w.role} ${w.name}`.toLowerCase();
  if (/test|check|qa|verif|lint|review/.test(text)) return "check";
  if (/secur|audit|auth|guard|policy|vault/.test(text)) return "shield";
  if (/interface|design|ux|ui|visual|accessib|style|css|layout/.test(text)) return "eye";
  if (/architect|plan|lead|director|coord|route|orchestr/.test(text)) return "compass";
  if (/data|db|schema|state|store|infra|layer|sync|migration/.test(text)) return "layers";
  if (/cli|shell|ops|deploy|build|term|script|tool|rust|core/.test(text)) return "terminal";
  if (/research|search|inspect|doc|explor|monitor|read/.test(text) || w.readOnly) return "radar";
  if (/engineer|dev|api|back|front|code|impl/.test(text)) return "code";
  let hash = 0;
  const seed = w.id || w.name || w.role;
  for (let i = 0; i < seed.length; i++) hash = (hash * 31 + seed.charCodeAt(i)) >>> 0;
  return VESSEL_CYCLE[hash % VESSEL_CYCLE.length];
}

export function vesselEmblem(w: Pick<Worker, "role" | "readOnly" | "name" | "id">, size = 16): string {
  const kind = vesselKindFor(w);
  return `<span class="fv-emblem" data-vessel="${kind}" aria-hidden="true"><svg width="${size}" height="${size}" viewBox="0 0 24 24"><path d="${VESSEL_PATHS[kind]}"/></svg></span>`;
}

export function statusDot(tone: WorkerTone): string {
  if (tone === "done") {
    return `<span class="fv-dot" data-tone="done" aria-hidden="true"><svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M2.2 6.3 4.8 8.9 9.8 3.4" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg></span>`;
  }
  return `<span class="fv-dot" data-tone="${tone}" aria-hidden="true"></span>`;
}

/**
 * Derive a readable workstream cluster label for large fleets (> 12 wide or >= 8 medium)
 * while keeping distinct workstreams compact (typically 3-6 clusters).
 */
export function clusterNameFor(w: Pick<Worker, "role" | "folder" | "name" | "readOnly">): string {
  const text = `${w.role} ${w.folder} ${w.name}`.toLowerCase();
  if (/fleet|voice|audio|visual|orbit|waveform|speech/.test(text)) return "Fleet & Voice";
  if (/test|qa|verif|spec|\bbench(?:mark)?\b|perf|a11y|accessib|contrast/.test(text)) return "Quality & QA";
  if (/secur|audit|auth|guard|vault|sandbox|policy/.test(text)) return "Security";
  if (/doc|readme|release|ship|pack|deploy|schema|changelog/.test(text)) return "Docs & Ship";
  if (/crates|rust|core|server|api|db|git|pty|backend|engine/.test(text)) return "Core Engine";
  if (/ui|sidebar|composer|panel|settings|browser|chrome|layout|css|front|design|view/.test(text)) return "Workbench UI";
  const folderSeg = (w.folder || "").replace(/^\.\/?/, "").split(/[\\/]/)[0];
  if (folderSeg && folderSeg !== "." && folderSeg.length <= 16) {
    return folderSeg[0].toUpperCase() + folderSeg.slice(1);
  }
  return w.role.trim() || "Workstream";
}

/**
 * Emit an SVG <animateMotion> pulse dot with a strictly negative begin offset
 * so no stray dot ever appears at (0,0) before its first animation cycle.
 */
export function motionPulseDot(
  d: string,
  opts: { tone?: WorkerTone | "sent"; dur?: number; index?: number; radius?: number; enabled?: boolean } = {},
): string {
  if (opts.enabled === false) return "";
  const dur = opts.dur ?? 2.6;
  const idx = opts.index ?? 0;
  const negBegin = -(0.22 + ((idx * 0.47) % Math.max(0.5, dur - 0.35)));
  const r = opts.radius ?? 2.7;
  const toneAttr = opts.tone ? ` data-tone="${esc(opts.tone)}"` : "";
  return `<circle class="fv-motion-dot"${toneAttr} r="${r}"><animateMotion dur="${dur.toFixed(2)}s" begin="${negBegin.toFixed(2)}s" repeatCount="indefinite" path="${esc(d)}"/></circle>`;
}

interface Group { members: Worker[]; depth: number; x: number; y: number }

// Derive levels from the actual predecessors, never from a guessed role name.
// Group repeated roles only at a common level. A cycle remains visible and
// editable in the list rather than being drawn as an acyclic plan.
export function roleGroups(workers: Worker[]): Group[] | null {
  const byId = new Map(workers.map(w => [w.id, w]));
  const depth = new Map<string, number>();
  function level(w: Worker): number {
    if (depth.has(w.id)) return depth.get(w.id)!;
    depth.set(w.id, NaN);
    const current = Math.max(-1, ...(w.dependsOn ?? []).map(d => byId.has(d) ? level(byId.get(d)!) : NaN)) + 1;
    depth.set(w.id, current);
    return current;
  }
  const groups = new Map<string, Group>();
  for (const w of workers) {
    const d = level(w);
    if (!Number.isFinite(d)) return null;
    const key = JSON.stringify([w.role.trim().toLowerCase(), d]);
    const group = groups.get(key) ?? { members: [], depth: d, x: 0, y: 0 };
    group.members.push(w);
    groups.set(key, group);
  }
  return [...groups.values()];
}

export function roleMap(workers: Worker[], selected: string, elapsed: (w: Worker) => string = () => ""): string {
  const groups = roleGroups(workers);
  if (!groups) return `<p role="alert">Fix missing or circular dependencies in Assignments.</p>${assignmentList(workers, selected)}`;
  if (compactMap(workers, groups)) return overview(workers, selected, elapsed);
  const byMember = new Map(groups.flatMap(g => g.members.map(w => [w.id, g] as const)));
  const n = Math.max(0, ...groups.map(g => g.depth)) + 1;
  const independent = n === 1;
  const cols = independent ? Math.min(3, Math.ceil(Math.sqrt(groups.length))) || 1 : n;
  const levels = Array.from({ length: cols }, (_, i) => groups.filter((g, k) => independent ? k % cols === i : g.depth === i));
  const rows = Math.max(...levels.map(level => level.length));
  const cw = 202, ch = 68, pitch = 266, margin = 20;
  const width = (cols - 1) * pitch + cw + 2 * margin;
  const height = rows * 94 + 44;
  const percent = (num: number) => (num * 100 / width).toFixed(4) + "%";
  const headings = levels.map((level, i) => {
    const x = i * pitch + margin;
    level.forEach((group, j) => {
      group.x = x;
      group.y = 32 + (j + 0.5) * rows * 94 / level.length - ch / 2;
    });
    return independent ? "" : `<span class="fleet-level" style="left:${percent(x)};width:${percent(cw)}">${tr("Stage")} ${i + 1}</span>`;
  }).join("");
  const edges = new Map<string, { a: Group; b: Group; highlighted: boolean; blocked: boolean; active: boolean; recipients: string[] }>();
  for (const worker of workers) for (const dep of worker.dependsOn ?? []) {
    const a = byMember.get(dep)!, b = byMember.get(worker.id)!;
    const key = JSON.stringify([a.members[0].id, b.members[0].id]);
    const prior = edges.get(key);
    const recipients = prior?.recipients ?? [];
    if (worker.received?.includes(dep)) recipients.push(worker.id);
    const depWorker = workers.find(w => w.id === dep)!;
    const isActive = workerTone(worker) === "running" || workerTone(depWorker) === "running";
    edges.set(key, {
      a, b, recipients,
      highlighted: dep === selected || worker.id === selected || !!prior?.highlighted,
      blocked: needsHelp(depWorker) || !!prior?.blocked,
      active: isActive || !!prior?.active,
    });
  }
  const paths = [...edges.values()].sort((a, b) => +a.highlighted - +b.highlighted).map(({ a, b, highlighted, blocked, active, recipients }) => {
    const x = a.x + cw, y = a.y + ch / 2, end = b.y + ch / 2;
    // Route long edges through the top gutter, away from intermediate roles.
    const d = b.depth - a.depth > 1
      ? `M${x} ${y} C${x + 25} ${y} ${x + 20} 34 ${x + 36} 34 H${b.x - 32} C${b.x - 16} 34 ${b.x - 23} ${end} ${b.x} ${end}`
      : `M${x} ${y} C${x + 42} ${y} ${b.x - 42} ${end} ${b.x} ${end}`;
    const report = recipients.length && !blocked
      ? `<circle class="fleet-receipt" cx="${x + 7}" cy="${y}" r="4"/><path class="fleet-transfer" pathLength="1" d="${d}" data-receivers="${esc(JSON.stringify(recipients))}"/>` : "";
    const livePulse = active && !blocked && recipients.length
      ? `<path class="fleet-pulse-live" pathLength="1" d="${d}"/>` : "";
    return `<g class="${highlighted ? "focus-path" : ""} ${blocked ? "blocked" : recipients.length ? "delivered" : ""}"><path d="${d}"/>${report}${livePulse}<path d="M${b.x - 6} ${end - 5} l6 5 -6 5"/></g>`;
  }).join("");
  const cards = levels.flat().map(group => {
    const chosen = group.members.find(w => w.id === selected);
    const w = chosen ?? group.members.find(needsHelp) ?? group.members[0];
    const tone = workerTone(w);
    const statuses = [...new Set(group.members.map(statusOf))].join(" · ");
    const count = group.members.length;
    const title = group.members.map(m => m.name + " · " + m.role + " · " + statusOf(m) + elapsed(m)).join("\n");
    return `<button class="fleet-node" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${!!chosen}"
        title="${esc(title)}" aria-label="${esc(title)}" style="left:${percent(group.x)};top:${group.y}px;width:${percent(cw)}">
        <span class="fleet-role-icon">${vesselEmblem(w, 17)}</span>
        <span class="fleet-node-copy"><b class="ell" translate="no">${esc(w.role)}</b>
        <small class="ell fv-node-status ${group.members.some(needsHelp) ? "fleet-warning" : ""}">${statusDot(tone)}<span>${esc(statuses + (count === 1 ? elapsed(w) : ""))}</span></small></span>
        ${count > 1 ? `<span class="fleet-counter">${count}</span>` : ""}</button>`;
  }).join("");
  return `<div class="fleet-map" role="region" tabindex="0" aria-label="Assignment dependencies">
    <div class="fleet-board" style="min-width:${Math.round(width * .82)}px;height:${height}px">
    <svg aria-hidden="true" viewBox="0 0 ${width} ${height}" preserveAspectRatio="none">${paths}</svg>
    ${headings}${cards}</div></div>
    <div class="fleet-legend">${independent ? "<span>Independent assignments</span>" : '<span>Dependency</span><span>Selected path</span>'}${workers.some(w => w.received?.length) ? '<span class="fleet-key-receipt">Report sent</span>' : ""}<span>Select a role to inspect it</span></div>`;
}

// ---------- Shared Geometry Helpers ----------

interface Pt { x: number; y: number }

function orbitalPoint(index: number, count: number, cx: number, cy: number, rx: number, ry: number): Pt {
  if (count === 1) return { x: cx, y: cy - ry * 0.9 };
  if (count === 2) return { x: cx + (index === 0 ? -rx * 0.85 : rx * 0.85), y: cy };
  const angle = -Math.PI / 2 + (index * Math.PI * 2) / count;
  return {
    x: cx + Math.cos(angle) * rx,
    y: cy + Math.sin(angle) * ry,
  };
}

function quadControlPoint(a: Pt, b: Pt, cx: number, cy: number, bow: number): Pt {
  const mx = (a.x + b.x) / 2;
  const my = (a.y + b.y) / 2;
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const len = Math.hypot(dx, dy) || 1;
  let nx = -dy / len;
  let ny = dx / len;
  if ((mx - cx) * nx + (my - cy) * ny < 0) {
    nx = -nx;
    ny = -ny;
  }
  return { x: mx + nx * bow, y: my + ny * bow };
}

function quadMidpoint(a: Pt, c: Pt, b: Pt): Pt {
  return {
    x: 0.25 * a.x + 0.5 * c.x + 0.25 * b.x,
    y: 0.25 * a.y + 0.5 * c.y + 0.25 * b.y,
  };
}

function arrowHeadPath(from: Pt, to: Pt, size = 6): string {
  const angle = Math.atan2(to.y - from.y, to.x - from.x);
  const a1 = angle - Math.PI * 0.8;
  const a2 = angle + Math.PI * 0.8;
  const x1 = (to.x + Math.cos(a1) * size).toFixed(1);
  const y1 = (to.y + Math.sin(a1) * size).toFixed(1);
  const x2 = (to.x + Math.cos(a2) * size).toFixed(1);
  const y2 = (to.y + Math.sin(a2) * size).toFixed(1);
  return `M${x1} ${y1} L${to.x.toFixed(1)} ${to.y.toFixed(1)} L${x2} ${y2}`;
}

function pointAlong(from: Pt, to: Pt, trimEnd: number): Pt {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const len = Math.hypot(dx, dy) || 1;
  const t = Math.max(0.22, (len - trimEnd) / len);
  return { x: from.x + dx * t, y: from.y + dy * t };
}

function rectEdgePoint(from: Pt, center: Pt, halfW: number, halfH: number, pad = 6): Pt {
  const dx = from.x - center.x;
  const dy = from.y - center.y;
  if (Math.hypot(dx, dy) < 1) return { x: center.x, y: center.y };
  const tx = Math.abs(dx) > 1e-4 ? (halfW + pad) / Math.abs(dx) : Infinity;
  const ty = Math.abs(dy) > 1e-4 ? (halfH + pad) / Math.abs(dy) : Infinity;
  const t = Math.min(1, Math.min(tx, ty));
  return { x: center.x + dx * t, y: center.y + dy * t };
}

interface WorkstreamCluster {
  name: string;
  members: Worker[];
  done: number;
  running: number;
  blocked: number;
  tone: WorkerTone;
}

function buildWorkstreamClusters(workers: Worker[]): WorkstreamCluster[] {
  const byCluster = new Map<string, Worker[]>();
  for (const w of workers) {
    const key = clusterNameFor(w);
    const list = byCluster.get(key) ?? [];
    list.push(w);
    byCluster.set(key, list);
  }
  // Keep at most 6 top-level clusters so the orbital ring never crowds.
  const entries = [...byCluster.entries()].sort((a, b) => b[1].length - a[1].length);
  const merged = entries.length <= 6
    ? entries
    : [
        ...entries.slice(0, 5),
        ["Other Work", entries.slice(5).flatMap(([, list]) => list)] as [string, Worker[]],
      ];
  return merged.map(([name, members]) => {
    const done = members.filter(m => workerTone(m) === "done").length;
    const running = members.filter(m => workerTone(m) === "running").length;
    const blocked = members.filter(m => workerTone(m) === "blocked").length;
    const tone: WorkerTone = blocked ? "blocked" : running ? "running" : done === members.length ? "done" : "waiting";
    return { name, members, done, running, blocked, tone };
  });
}

// ---------- Narrow Tier (< 480px): 360x156 Mini-Orbit + Scannable List ----------

function narrowFormationMap(workers: Worker[], selected: string, opts: ConstellationOptions, isLive: boolean): string {
  const elapsed = opts.elapsed ?? (() => "");
  const doneCount = workers.filter(w => workerTone(w) === "done").length;
  const animOk = isLive && !opts.reducedMotion;
  const W = 360, H = 156, cx = W / 2, cy = H / 2, rx = 132, ry = 56;
  const hubR = 32;
  const hubCirc = 2 * Math.PI * hubR;
  const progDash = `${(hubCirc * (doneCount / Math.max(1, workers.length))).toFixed(1)} ${hubCirc.toFixed(1)}`;

  const orbitItems = workers.length > 12 ? buildWorkstreamClusters(workers) : null;
  const dotCount = orbitItems ? orbitItems.length : workers.length;

  const dotsSvg = (orbitItems ? orbitItems.map(c => ({ id: c.members[0].id, tone: c.tone, isSel: c.members.some(m => m.id === selected) }))
    : workers.map(w => ({ id: w.id, tone: workerTone(w), isSel: w.id === selected }))
  ).map((item, i) => {
    const p = orbitalPoint(i, dotCount, cx, cy, rx, ry);
    const angle = Math.atan2(p.y - cy, p.x - cx);
    const s: Pt = { x: cx + Math.cos(angle) * (hubR + 5), y: cy + Math.sin(angle) * (hubR + 5) };
    const ctrl = quadControlPoint(s, p, cx, cy, (i % 2 === 0 ? 1 : -1) * 10);
    const d = `M${s.x.toFixed(1)} ${s.y.toFixed(1)} Q${ctrl.x.toFixed(1)} ${ctrl.y.toFixed(1)} ${p.x.toFixed(1)} ${p.y.toFixed(1)}`;
    const fill = item.tone === "running" || item.tone === "done" ? "var(--fv-ok)"
      : item.tone === "blocked" ? "var(--fv-err)"
      : item.tone === "waiting" ? "var(--fv-amber)"
      : "var(--fv-muted)";
    const spokeCls = item.tone === "running" ? " is-active" : item.tone === "done" ? " is-done" : "";
    const pulse = animOk && (item.tone === "running" || item.tone === "waiting")
      ? motionPulseDot(d, { tone: item.tone === "waiting" ? "waiting" : "sent", dur: 2.4, index: i, radius: 2.3 })
      : "";
    return `<g>
      <path class="fv-orbit-spoke${spokeCls}" d="${d}"/>
      ${pulse}
      <circle cx="${p.x.toFixed(1)}" cy="${p.y.toFixed(1)}" r="${item.isSel ? 5.5 : 4.2}" fill="${fill}" stroke="${item.isSel ? "var(--fv-accent)" : "var(--canvas)"}" stroke-width="${item.isSel ? 1.8 : 1.2}"/>
    </g>`;
  }).join("");

  const listHtml = workers.length > 8
    ? buildWorkstreamClusters(workers).map(c => {
        const dp = Math.round((c.done / Math.max(1, c.members.length)) * 100);
        const rp = Math.min(100 - dp, Math.round((c.running / Math.max(1, c.members.length)) * 100));
        const activeInCluster = c.members.some(m => m.id === selected);
        const target = c.members.find(m => m.id === selected) ?? c.members.find(m => workerTone(m) === "running") ?? c.members[0];
        return `<button class="fv-mini-status-row" type="button" data-act="fleet-member" data-id="${esc(target.id)}" aria-pressed="${activeInCluster}">
          ${vesselEmblem(c.members[0], 15)}
          <span class="fv-mini-row-copy">
            <span class="fv-mini-row-head">${statusDot(c.tone)}<b class="ell">${esc(c.name)}</b></span>
            <span class="fv-cluster-bar"><span class="fv-progress-done" style="width:${dp}%"></span><span class="fv-progress-active" style="width:${rp}%"></span></span>
          </span>
          <span class="fv-mini-row-right">
            <span class="fv-num">${c.done}/${c.members.length}</span>
            <span>${c.running ? `${c.running} ${esc(tr("working"))}` : c.blocked ? `${c.blocked} ${esc(tr("blocked"))}` : `${c.members.length} ${esc(tr("agents"))}`}</span>
          </span>
        </button>`;
      }).join("")
    : workers.map(w => {
        const tone = workerTone(w);
        const time = elapsed(w).replace(/^ · /, "");
        return `<button class="fv-mini-status-row" type="button" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${w.id === selected}">
          ${vesselEmblem(w, 15)}
          <span class="fv-mini-row-copy">
            <span class="fv-mini-row-head">${statusDot(tone)}<b class="ell" translate="no">${esc(w.name)}</b></span>
            <span class="ell fv-thread-row-sub">${literal(w.role)}</span>
          </span>
          <span class="fv-mini-row-right">
            <span class="fv-state-text" data-tone="${tone}">${esc(toneLabel(tone, w.status))}</span>
            ${time ? `<span class="fv-num">${esc(time)}</span>` : ""}
          </span>
        </button>`;
      }).join("");

  return `<div class="fv-constellation" data-live="${isLive}" data-fv-graph-canvas="formation-narrow">
    <div class="fv-mini-orbit" data-live="${isLive}" role="region" aria-label="${esc(tr("VectoFleet compact orbital view"))}">
      <div class="fv-mini-orbit-wrap">
        <svg class="fv-mini-orbit-svg" viewBox="0 0 ${W} ${H}" aria-hidden="true">
          <ellipse class="fv-orbital-ring-guide" cx="${cx}" cy="${cy}" rx="${rx}" ry="${ry}" stroke-dasharray="3 5"/>
          ${dotsSvg}
        </svg>
        <div class="fv-mini-hub" aria-label="${esc(`Director · ${doneCount} of ${workers.length} done`)}">
          <svg class="fv-hub-ring-overlay" viewBox="0 0 80 80" aria-hidden="true">
            <g transform="rotate(-90 40 40)">
              <circle class="fv-hub-ring-track" cx="40" cy="40" r="${hubR}"/>
              <circle class="fv-hub-ring-progress" cx="40" cy="40" r="${hubR}" stroke-dasharray="${progDash}"/>
            </g>
            <circle class="fv-hub-ring-sweep" cx="40" cy="40" r="36"/>
          </svg>
          ${markSvg(17)}
          <small>${doneCount}/${workers.length}</small>
        </div>
      </div>
    </div>
    <div class="fv-mini-status-list" role="group" aria-label="${esc(tr("Fleet status"))}">${listHtml}</div>
    <div class="fv-legend">
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-done" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h18" fill="none" stroke-width="2" stroke-linecap="round"/></svg>${esc(tr("Tasks done"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-sent" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h16M13 2l4 3-4 3" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("Message sent"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-waiting" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h15" fill="none" stroke-width="1.8" stroke-dasharray="4 3" stroke-linecap="round"/><path d="M13 2l4 3-4 3" fill="none" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("Waiting on"))}</span>
    </div>
  </div>`;
}

// ---------- Clustered Constellation + 2x10 Matrix + Telemetry Relay (>12 wide / >=8 medium) ----------

function clusteredFormationMap(workers: Worker[], selected: string, opts: ConstellationOptions, isLive: boolean): string {
  const animOk = isLive && !opts.reducedMotion;
  const doneCount = workers.filter(w => workerTone(w) === "done").length;
  const clusters = buildWorkstreamClusters(workers);
  const W = 800, H = 470, cx = W / 2, cy = H / 2, rx = 258, ry = 166;

  const pos = new Map<string, Pt>();
  clusters.forEach((c, i) => {
    const p = orbitalPoint(i, clusters.length, cx, cy, rx, ry);
    pos.set(c.name, {
      x: Math.max(118, Math.min(W - 118, p.x)),
      y: Math.max(54, Math.min(H - 54, p.y)),
    });
  });

  const workerCluster = new Map<string, string>();
  for (const c of clusters) for (const m of c.members) workerCluster.set(m.id, c.name);

  const cEdges = new Map<string, { from: string; to: string; sent: number; total: number }>();
  for (const w of workers) {
    const dst = workerCluster.get(w.id);
    if (!dst) continue;
    for (const dep of w.dependsOn ?? []) {
      const src = workerCluster.get(dep);
      if (!src || src === dst) continue;
      const key = `${src}->${dst}`;
      const prev = cEdges.get(key) ?? { from: src, to: dst, sent: 0, total: 0 };
      prev.total += 1;
      if (w.received?.includes(dep)) prev.sent += 1;
      cEdges.set(key, prev);
    }
  }

  const activeWorker = workers.find(w => w.id === selected) ?? workers[0];
  const activeCluster = opts.selectedCluster || "";
  const hubR = 54;
  const hubCirc = 2 * Math.PI * hubR;
  const progDash = `${(hubCirc * (doneCount / Math.max(1, workers.length))).toFixed(1)} ${hubCirc.toFixed(1)}`;

  const spokesSvg = clusters.map((c, i) => {
    const target = pos.get(c.name)!;
    const angle = Math.atan2(target.y - cy, target.x - cx);
    const start: Pt = { x: cx + Math.cos(angle) * 58, y: cy + Math.sin(angle) * 58 };
    const end = rectEdgePoint(start, target, 86, 36, 6);
    const segLen = Math.hypot(end.x - start.x, end.y - start.y);
    const ctrl = quadControlPoint(start, end, cx, cy, (i % 2 === 0 ? 1 : -1) * Math.min(14, segLen * 0.14));
    const d = `M${start.x.toFixed(1)} ${start.y.toFixed(1)} Q${ctrl.x.toFixed(1)} ${ctrl.y.toFixed(1)} ${end.x.toFixed(1)} ${end.y.toFixed(1)}`;
    const pulse = animOk && c.running > 0 ? motionPulseDot(d, { tone: "sent", dur: 2.5, index: i, radius: 2.6 }) : "";
    return `<g><path class="fv-orbit-spoke ${c.running ? "is-active" : c.done === c.members.length ? "is-done" : ""}" d="${d}"/>${pulse}</g>`;
  }).join("");

  const edgesSvg = [...cEdges.values()].map((e, i) => {
    const a = pos.get(e.from)!;
    const b = pos.get(e.to)!;
    const midDist = Math.hypot((a.x + b.x) / 2 - cx, (a.y + b.y) / 2 - cy);
    const bow = midDist < 92 ? (i % 2 === 0 ? 132 : -132) : 44;
    const ctrl = quadControlPoint(a, b, cx, cy, bow);
    const startPt = rectEdgePoint(ctrl, a, 86, 36, 6);
    const endPt = rectEdgePoint(ctrl, b, 86, 36, 9);
    const d = `M${startPt.x.toFixed(1)} ${startPt.y.toFixed(1)} Q${ctrl.x.toFixed(1)} ${ctrl.y.toFixed(1)} ${endPt.x.toFixed(1)} ${endPt.y.toFixed(1)}`;
    const kind = e.sent > 0 ? "sent" : "waiting";
    const pulse = animOk && e.sent > 0 ? motionPulseDot(d, { tone: "sent", dur: 2.4, index: i + 3, radius: 2.6 }) : "";
    return `<g>
      <path class="fv-orbit-edge" data-kind="${kind}" d="${d}"/>
      <path class="fv-orbit-arrow" data-kind="${kind}" d="${arrowHeadPath(ctrl, endPt, 6)}"/>
      ${pulse}
    </g>`;
  }).join("");

  const clusterPodsHtml = clusters.map(c => {
    const p = pos.get(c.name)!;
    const isSel = activeCluster ? activeCluster === c.name : workerCluster.get(activeWorker.id) === c.name;
    const dp = Math.round((c.done / Math.max(1, c.members.length)) * 100);
    const rp = Math.min(100 - dp, Math.round((c.running / Math.max(1, c.members.length)) * 100));
    const statusText = c.running ? `${c.running} ${tr("working")}` : c.blocked ? `${c.blocked} ${tr("blocked")}` : c.done === c.members.length ? tr("All done") : tr("Waiting");
    return `<button class="fv-cluster-pod" type="button" data-fv-cluster="${esc(c.name)}" aria-pressed="${isSel}"
      style="left:${(p.x * 100 / W).toFixed(3)}%;top:${(p.y * 100 / H).toFixed(3)}%">
      <span class="fv-pod-head">${vesselEmblem(c.members[0], 14)}${statusDot(c.tone)}<span class="fv-pod-name ell">${esc(c.name)}</span><span class="fv-pod-count">${c.done}/${c.members.length}</span></span>
      <span class="fv-cluster-bar"><span class="fv-progress-done" style="width:${dp}%"></span><span class="fv-progress-active" style="width:${rp}%"></span></span>
      <span class="fv-cluster-meta"><span>${esc(statusText)}</span><span>${c.members.length} ${esc(tr("agents"))}</span></span>
    </button>`;
  }).join("");

  const parents = workers.filter(other => activeWorker.dependsOn?.includes(other.id));
  const children = workers.filter(other => other.dependsOn?.includes(activeWorker.id));
  const runningCount = workers.filter(w => workerTone(w) === "running").length;
  const waitingCount = workers.filter(w => ["waiting", "idle"].includes(workerTone(w))).length;
  const blockedCount = workers.filter(w => workerTone(w) === "blocked").length;

  const matrixCounts = [
    runningCount ? `<span>${statusDot("running")} ${runningCount} ${esc(tr("working"))}</span>` : "",
    doneCount ? `<span>${statusDot("done")} ${doneCount} ${esc(tr("done"))}</span>` : "",
    waitingCount ? `<span>${statusDot("waiting")} ${waitingCount} ${esc(tr("waiting"))}</span>` : "",
    blockedCount ? `<span>${statusDot("blocked")} ${blockedCount} ${esc(tr("blocked"))}</span>` : "",
  ].filter(Boolean).join("");

  const hubSummary = `${doneCount} ${tr("of")} ${workers.length} ${tr("done")}`;
  return `<div class="fv-constellation" data-live="${isLive}" data-compact="true" data-fv-graph-canvas="formation-clustered">
    <div class="fv-constellation-stage" data-scale="clustered" role="region" aria-label="${esc(tr("VectoFleet clustered formation"))}">
      <svg class="fv-constellation-svg" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true">
        <ellipse class="fv-orbital-ring-guide" cx="${cx}" cy="${cy}" rx="${rx}" ry="${ry}" stroke-dasharray="3 5"/>
        ${spokesSvg}
        ${edgesSvg}
      </svg>
      <div class="fv-hub-center" aria-label="${esc("Director · " + hubSummary)}">
        <svg class="fv-hub-ring-overlay" viewBox="0 0 120 120" aria-hidden="true">
          <g transform="rotate(-90 60 60)">
            <circle class="fv-hub-ring-track" cx="60" cy="60" r="${hubR}"/>
            <circle class="fv-hub-ring-progress" cx="60" cy="60" r="${hubR}" stroke-dasharray="${progDash}"/>
          </g>
          <circle class="fv-hub-ring-sweep" cx="60" cy="60" r="58"/>
        </svg>
        ${markSvg(22)}
        <b>${esc(tr("Director"))}</b>
        <small>${esc(hubSummary)}</small>
      </div>
      ${clusterPodsHtml}
    </div>
    <div class="fv-matrix-shell">
      <div class="fv-matrix-head">
        <div class="fv-matrix-counts fleet-states">${matrixCounts}</div>
        <span>${activeCluster ? `${esc(activeCluster)} · ` : ""}${workers.length} ${esc(tr("agents"))}</span>
      </div>
      <div class="fv-matrix-grid fleet-index" role="group" aria-label="${esc(tr("Agents by assignment number"))}">
        ${workers.map((w, i) => {
          const tone = workerTone(w);
          const inCluster = !activeCluster || workerCluster.get(w.id) === activeCluster;
          const title = `${twoDigits(i)} · ${w.name} · ${workerCluster.get(w.id) ?? w.role} · ${toneLabel(tone, w.status)}`;
          return `<button class="fv-matrix-cell" type="button" data-act="fleet-member" data-id="${esc(w.id)}" data-in-cluster="${inCluster}"
            aria-pressed="${w.id === activeWorker.id}" tabindex="${w.id === activeWorker.id ? 0 : -1}" title="${esc(title)}" aria-label="${esc(title)}">
            ${statusDot(tone)}<span class="fv-cell-num">${twoDigits(i)}</span>
          </button>`;
        }).join("")}
      </div>
      <small class="fleet-range" hidden></small>
      <div class="fv-relay fleet-relay">
        <div class="fv-relay-side">
          <small>${esc(tr("From"))}</small>
          <span class="ell">${parents.length ? esc(parents.length === 1 ? parents[0].name : `${parents.length} ${tr("agents")}`) : esc(tr("Director"))}</span>
        </div>
        <svg class="fv-relay-bridge ${activeWorker.received?.length ? "is-sent" : ""}" viewBox="0 0 64 14" aria-hidden="true">
          <path d="M2 7h58M54 2l6 5-6 5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
        </svg>
        <div class="fv-relay-mid fleet-middle">
          <small>${esc(tr("Agent"))} ${twoDigits(workers.indexOf(activeWorker))}</small>
          <b class="ell" translate="no">${esc(activeWorker.name)}</b>
        </div>
        <svg class="fv-relay-bridge ${children.some(c => c.received?.includes(activeWorker.id)) ? "is-sent" : ""}" viewBox="0 0 64 14" aria-hidden="true">
          <path d="M2 7h58M54 2l6 5-6 5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
        </svg>
        <div class="fv-relay-side">
          <small>${esc(tr("To"))}</small>
          <span class="ell">${children.length ? esc(children.length === 1 ? children[0].name : `${children.length} ${tr("agents")}`) : esc(tr("Integration"))}</span>
        </div>
      </div>
    </div>
    <div class="fv-legend">
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-done" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h18" fill="none" stroke-width="2" stroke-linecap="round"/></svg>${esc(tr("Tasks done"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-sent" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h16M13 2l4 3-4 3" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("Message sent"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-waiting" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h15" fill="none" stroke-width="1.8" stroke-dasharray="4 3" stroke-linecap="round"/><path d="M13 2l4 3-4 3" fill="none" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("Waiting on"))}</span>
      <span class="fv-legend-hint">${esc(tr("Click a workstream pod to filter agents"))}</span>
    </div>
  </div>`;
}

// ---------- VectoFleet Orbital Constellation (Graph: Formation mode) ----------

export function constellationMap(workers: Worker[], selected: string, opts: ConstellationOptions = {}): string {
  const elapsed = opts.elapsed ?? (() => "");
  const tier: FleetViewportTier = opts.tier ?? "wide";
  if (!workers.length) {
    return `<div class="fv-constellation"><div class="fv-board-empty"><span>${esc(tr("No agents assigned yet."))}</span></div></div>`;
  }

  const doneCount = workers.filter(w => workerTone(w) === "done").length;
  const activeCount = workers.filter(w => workerTone(w) === "running").length;
  const isLive = opts.live ?? (activeCount > 0 || (opts.status ?? "").toLowerCase() === "running");

  if (tier === "narrow") {
    return narrowFormationMap(workers, selected, opts, isLive);
  }
  if (workers.length > 12 || (tier === "medium" && workers.length >= 8)) {
    return clusteredFormationMap(workers, selected, opts, isLive);
  }

  const animOk = isLive && !opts.reducedMotion;
  const dense = workers.length >= 7;
  const W = dense ? 920 : 760;
  const H = dense ? 610 : 470;
  const cx = W / 2, cy = H / 2;
  const rx = dense ? 372 : 254;
  const ry = dense ? 238 : 168;

  const pos = new Map<string, Pt>();
  workers.forEach((w, i) => {
    const p = orbitalPoint(i, workers.length, cx, cy, rx, ry);
    const padX = dense ? 82 : 96;
    const padY = dense ? 42 : 46;
    pos.set(w.id, {
      x: Math.max(padX, Math.min(W - padX, p.x)),
      y: Math.max(padY, Math.min(H - padY, p.y)),
    });
  });

  type EdgeKind = "done" | "sent" | "waiting" | "blocked";
  interface OrbitEdge { from: string; to: string; kind: EdgeKind; delivered: boolean; focus: boolean }
  const edgeMap = new Map<string, OrbitEdge>();
  const byId = new Map(workers.map(w => [w.id, w]));

  for (const w of workers) {
    for (const dep of w.dependsOn ?? []) {
      if (!byId.has(dep) || dep === w.id) continue;
      const src = byId.get(dep)!;
      const srcTone = workerTone(src);
      const delivered = !!w.received?.includes(dep);
      const kind: EdgeKind = srcTone === "blocked" ? "blocked"
        : delivered ? "sent"
        : srcTone === "done" ? "done"
        : "waiting";
      edgeMap.set(`${dep}->${w.id}`, {
        from: dep, to: w.id, kind, delivered,
        focus: dep === selected || w.id === selected,
      });
    }
  }
  for (const ev of opts.board ?? []) {
    for (const sender of ev.received ?? []) {
      if (!byId.has(sender) || !byId.has(ev.workerId) || sender === ev.workerId) continue;
      const key = `${sender}->${ev.workerId}`;
      const existing = edgeMap.get(key);
      edgeMap.set(key, {
        from: sender, to: ev.workerId,
        kind: existing?.kind === "blocked" ? "blocked" : "sent",
        delivered: true,
        focus: sender === selected || ev.workerId === selected,
      });
    }
    if (ev.toWorkerId && ev.toWorkerId !== "all" && byId.has(ev.workerId) && byId.has(ev.toWorkerId) && ev.workerId !== ev.toWorkerId) {
      const key = `${ev.workerId}->${ev.toWorkerId}`;
      edgeMap.set(key, {
        from: ev.workerId, to: ev.toWorkerId,
        kind: "sent",
        delivered: true,
        focus: ev.workerId === selected || ev.toWorkerId === selected,
      });
    }
  }

  const hasFocus = !!selected && byId.has(selected);
  const edges = [...edgeMap.values()];
  const connectedToFocus = new Set<string>();
  if (hasFocus) {
    connectedToFocus.add(selected);
    for (const e of edges) {
      if (e.from === selected) connectedToFocus.add(e.to);
      if (e.to === selected) connectedToFocus.add(e.from);
    }
  }

  const hubR = 54;
  const hubCirc = 2 * Math.PI * hubR;
  const progressFrac = workers.length ? doneCount / workers.length : 0;
  const progressDash = `${(hubCirc * progressFrac).toFixed(1)} ${hubCirc.toFixed(1)}`;
  const spokeR = 62;

  const spokesSvg = workers.map((w, i) => {
    const target = pos.get(w.id)!;
    const tone = workerTone(w);
    const angle = Math.atan2(target.y - cy, target.x - cx);
    const start: Pt = { x: cx + Math.cos(angle) * spokeR, y: cy + Math.sin(angle) * spokeR };
    const end = pointAlong(start, target, dense ? 56 : 64);
    const bend = (i % 2 === 0 ? 1 : -1) * 18;
    const ctrl = quadControlPoint(start, end, cx, cy, bend);
    const d = `M${start.x.toFixed(1)} ${start.y.toFixed(1)} Q${ctrl.x.toFixed(1)} ${ctrl.y.toFixed(1)} ${end.x.toFixed(1)} ${end.y.toFixed(1)}`;
    const dim = hasFocus && !connectedToFocus.has(w.id) ? " is-dim" : "";
    const cls = tone === "running" ? " is-active" : tone === "done" ? " is-done" : "";
    const pulse = animOk && (tone === "running" || opts.recentWorkerIds?.has(w.id))
      ? motionPulseDot(d, { tone: tone === "done" ? "done" : "sent", dur: 2.6, index: i, radius: 2.6 })
      : "";
    return `<g data-edge-nodes="${esc(w.id)}"><path class="fv-orbit-spoke${cls}${dim}" d="${d}"/>${pulse}</g>`;
  }).join("");

  const edgesSvg = edges.map((e, i) => {
    const a = pos.get(e.from)!;
    const b = pos.get(e.to)!;
    const dist = Math.hypot(b.x - a.x, b.y - a.y);
    const bow = Math.min(76, Math.max(30, dist * 0.2));
    const ctrl = quadControlPoint(a, b, cx, cy, bow);
    const startPt = pointAlong(ctrl, a, dense ? 52 : 60);
    const endPt = pointAlong(ctrl, b, dense ? 56 : 64);
    const d = `M${startPt.x.toFixed(1)} ${startPt.y.toFixed(1)} Q${ctrl.x.toFixed(1)} ${ctrl.y.toFixed(1)} ${endPt.x.toFixed(1)} ${endPt.y.toFixed(1)}`;
    const dim = hasFocus && !e.focus ? " is-dim" : "";
    const focusCls = e.focus ? " is-focus" : "";
    const arrow = arrowHeadPath(ctrl, endPt, 6);
    const transfer = e.delivered && e.kind !== "blocked"
      ? `<path class="fleet-transfer" pathLength="1" d="${d}" data-receivers="${esc(JSON.stringify([e.to]))}"/>` : "";
    const livePulse = animOk && e.delivered && (opts.recentWorkerIds?.has(e.to) || workerTone(byId.get(e.to)!) === "running")
      ? motionPulseDot(d, { tone: e.kind === "done" ? "done" : "sent", dur: 2.4, index: i + 2, radius: 2.7 }) : "";
    return `<g data-edge-nodes="${esc(e.from)} ${esc(e.to)}">
      <path class="fv-orbit-edge${focusCls}${dim}" data-kind="${e.kind}" d="${d}"/>
      <path class="fv-orbit-arrow${dim}" data-kind="${e.kind}" d="${arrow}"/>
      ${transfer}${livePulse}
    </g>`;
  }).join("");

  const podsHtml = workers.map(w => {
    const p = pos.get(w.id)!;
    const tone = workerTone(w);
    const isSel = w.id === selected;
    const timeText = elapsed(w).replace(/^ · /, "");
    const taskFraction = tone === "done" ? "1/1" : "0/1";
    const meta = timeText || taskFraction;
    const label = `${w.name} · ${w.role} · ${toneLabel(tone, w.status)}${timeText ? " · " + timeText : ""}`;
    return `<button class="fv-pod" type="button" data-act="fleet-member" data-id="${esc(w.id)}" data-tone="${tone}"
      aria-pressed="${isSel}" title="${esc(label)}" aria-label="${esc(label)}"
      style="left:${(p.x * 100 / W).toFixed(3)}%;top:${(p.y * 100 / H).toFixed(3)}%">
      <span class="fv-pod-head">
        ${vesselEmblem(w, 14)}
        ${statusDot(tone)}
        <span class="fv-pod-name ell" translate="no">${esc(w.name)}</span>
      </span>
      <span class="fv-pod-sub">
        <span class="fv-pod-role ell" translate="no">${esc(w.role)}</span>
        <span class="fv-state-text" data-tone="${tone}">${esc(toneLabel(tone, w.status))}</span>
        <span class="fv-pod-count">${esc(meta)}</span>
      </span>
    </button>`;
  }).join("");

  const hubSummary = `${doneCount} ${tr("of")} ${workers.length} ${tr("done")}`;
  return `<div class="fv-constellation" data-live="${isLive}" data-fv-graph-canvas="formation">
    <div class="fv-constellation-stage" data-scale="${dense ? "dense" : "normal"}" role="region" aria-label="${esc(tr("VectoFleet orbital formation"))}">
      <svg class="fv-constellation-svg" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true">
        <ellipse class="fv-orbital-ring-guide" cx="${cx}" cy="${cy}" rx="${rx}" ry="${ry}" stroke-dasharray="3 5"/>
        <path class="fv-orbital-ring-guide" d="M${cx} 12v10M${cx} ${H - 22}v10M14 ${cy}h10M${W - 24} ${cy}h10"/>
        ${spokesSvg}
        ${edgesSvg}
      </svg>
      <div class="fv-hub-center" aria-label="${esc("Director · " + hubSummary)}">
        <svg class="fv-hub-ring-overlay" viewBox="0 0 120 120" aria-hidden="true">
          <g transform="rotate(-90 60 60)">
            <circle class="fv-hub-ring-track" cx="60" cy="60" r="${hubR}"/>
            <circle class="fv-hub-ring-progress" cx="60" cy="60" r="${hubR}" stroke-dasharray="${progressDash}"/>
          </g>
          <circle class="fv-hub-ring-sweep" cx="60" cy="60" r="58"/>
        </svg>
        ${markSvg(22)}
        <b>${esc(tr("Director"))}</b>
        <small>${esc(hubSummary)}</small>
      </div>
      ${podsHtml}
    </div>
    <div class="fv-legend">
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-done" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h18" fill="none" stroke-width="2" stroke-linecap="round"/></svg>${esc(tr("Tasks done"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-sent" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h16M13 2l4 3-4 3" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("Message sent"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-waiting" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h15" fill="none" stroke-width="1.8" stroke-dasharray="4 3" stroke-linecap="round"/><path d="M13 2l4 3-4 3" fill="none" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("Waiting on"))}</span>
      <span class="fv-legend-hint">${esc(tr("Select a pod to inspect"))}</span>
    </div>
  </div>`;
}

// ---------- VectoFleet Signals Network (Wide/Medium Ring + Clustered Ring + Narrow Live Signal Lanes) ----------

export function signalsMap(workers: Worker[], selected: string, opts: SignalsOptions = {}): string {
  const tier: FleetViewportTier = opts.tier ?? "wide";
  const hideInactive = !!opts.hideInactive;
  const expandBroadcasts = !!opts.expandBroadcasts;
  const board = opts.board ?? [];
  const byId = new Map(workers.map(w => [w.id, w]));
  const isLive = opts.live ?? workers.some(w => workerTone(w) === "running");
  const animOk = isLive && !opts.reducedMotion;

  const isClustered = tier !== "narrow" && (workers.length > 12 || (tier === "medium" && workers.length >= 8));
  const clusters = isClustered ? buildWorkstreamClusters(workers) : [];
  const workerCluster = new Map<string, string>();
  for (const c of clusters) for (const m of c.members) workerCluster.set(m.id, c.name);
  const nodeIdFor = (wid: string) => isClustered ? `cluster:${workerCluster.get(wid) ?? wid}` : wid;

  interface SigLink { from: string; to: string; count: number; kind: "direct" | "broadcast" | "done" }
  const links = new Map<string, SigLink>();
  const statusNotes = new Map<string, number>();
  const participants = new Set<string>(["__director__"]);

  const bump = (from: string, to: string, kind: SigLink["kind"]) => {
    if (!from || !to || from === to) return;
    participants.add(from);
    participants.add(to);
    const key = `${from}->${to}|${kind}`;
    const prev = links.get(key);
    if (prev) prev.count += 1;
    else links.set(key, { from, to, count: 1, kind });
  };

  if (board.length) {
    const dispatched = new Set<string>();
    for (const ev of board) {
      if (!byId.has(ev.workerId)) continue;
      const me = nodeIdFor(ev.workerId);
      const st = (ev.status ?? "").toLowerCase();
      if (ev.received?.length) {
        if (ev.received.length >= 3 && !expandBroadcasts && !isClustered) {
          bump("__director__", me, "broadcast");
        } else {
          for (const sender of ev.received) {
            if (byId.has(sender)) bump(nodeIdFor(sender), me, "direct");
          }
        }
      } else if (ev.toWorkerId === "all" || st === "broadcast") {
        if (expandBroadcasts) {
          const targets = isClustered ? clusters.map(c => `cluster:${c.name}`) : workers.map(w => w.id);
          for (const targetId of targets) if (targetId !== me) bump(me, targetId, "broadcast");
        } else {
          bump(me, "__director__", "broadcast");
        }
      } else if (ev.toWorkerId && byId.has(ev.toWorkerId)) {
        bump(me, nodeIdFor(ev.toWorkerId), "direct");
      } else if (st === "running") {
        if (!dispatched.has(me)) {
          dispatched.add(me);
          bump("__director__", me, "direct");
        } else {
          statusNotes.set(me, (statusNotes.get(me) ?? 0) + 1);
          participants.add(me);
        }
      } else if (st === "completed" || st === "done") {
        bump(me, "__director__", "done");
      } else {
        statusNotes.set(me, (statusNotes.get(me) ?? 0) + 1);
        participants.add(me);
      }
    }
  } else {
    for (const w of workers) {
      for (const dep of w.dependsOn ?? []) if (byId.has(dep)) bump(nodeIdFor(dep), nodeIdFor(w.id), "direct");
    }
  }

  // Narrow Tier (< 480px): Crisp Live Signal Lanes
  if (tier === "narrow") {
    const allLinks = [...links.values()].filter(l => {
      if (!hideInactive) return true;
      return participants.has(l.from) || participants.has(l.to);
    });
    const renderLaneEnd = (id: string) => {
      if (id === "__director__") {
        return `<span class="fv-lane-pill is-static">${markSvg(13)}<span class="ell">${esc(tr("Director"))}</span></span>`;
      }
      const w = byId.get(id);
      if (!w) return `<span class="fv-lane-pill is-static"><span class="ell">${esc(id)}</span></span>`;
      const tone = workerTone(w);
      return `<button class="fv-lane-pill" type="button" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${w.id === selected}" title="${esc(w.name)}">
        ${vesselEmblem(w, 12)}${statusDot(tone)}<span class="ell" translate="no">${esc(w.name)}</span>
      </button>`;
    };
    const lanesHtml = allLinks.length
      ? allLinks.map((l, i) => {
          const d = "M3 11 H42";
          const stroke = l.kind === "broadcast" ? "var(--fv-amber)" : l.kind === "done" ? "var(--fv-ok)" : "var(--fv-accent)";
          const dash = l.kind === "broadcast" ? ' stroke-dasharray="4 3"' : "";
          const pulse = animOk
            ? motionPulseDot(d, { tone: l.kind === "broadcast" ? "waiting" : l.kind === "done" ? "done" : "sent", dur: 2.1, index: i, radius: 2.4 })
            : "";
          return `<div class="fv-signal-lane">
            ${renderLaneEnd(l.from)}
            <span class="fv-lane-track" aria-label="${esc(`${l.count} ${tr(l.kind === "broadcast" ? "broadcast" : "direct handoff")}`)}">
              <svg viewBox="0 0 48 22" aria-hidden="true">
                <path d="${d}" fill="none" stroke="${stroke}" stroke-width="${Math.min(3.2, 1.4 + Math.log2(l.count + 1) * 0.8).toFixed(1)}"${dash} stroke-linecap="round"/>
                <path d="M37 7 L43 11 L37 15" fill="none" stroke="${stroke}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
                ${pulse}
                <rect class="fv-sig-count-bg" x="14" y="2" width="20" height="18" rx="9"/>
                <text class="fv-sig-count-text" x="24" y="11">${l.count}</text>
              </svg>
            </span>
            ${renderLaneEnd(l.to)}
          </div>`;
        }).join("")
      : `<div class="fv-board-empty" style="padding:14px"><span>${esc(tr("No handoff signals yet"))}</span></div>`;

    return `<div class="fv-constellation" data-live="${isLive}" data-fv-graph-canvas="signals-narrow">
      <div class="fv-signal-lanes" role="region" aria-label="${esc(tr("Live signal lanes"))}">${lanesHtml}</div>
      <div class="fv-legend">
        <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-sent" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h16M13 2l4 3-4 3" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("direct handoff"))}</span>
        <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-waiting" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h15" fill="none" stroke-width="1.8" stroke-dasharray="4 3" stroke-linecap="round"/><path d="M13 2l4 3-4 3" fill="none" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("broadcast"))}</span>
      </div>
    </div>`;
  }

  interface RingItem {
    id: string;
    label: string;
    director?: boolean;
    cluster?: boolean;
    sample?: Worker;
    selectId?: string;
    tone?: WorkerTone;
  }

  let ringItems: RingItem[];
  if (isClustered) {
    ringItems = [
      { id: "__director__", label: tr("Director"), director: true },
      ...clusters.map(c => ({
        id: `cluster:${c.name}`,
        label: `${c.name} (${c.members.length})`,
        cluster: true,
        sample: c.members[0],
        selectId: (c.members.find(m => m.id === selected) ?? c.members[0]).id,
        tone: c.tone,
      })),
    ];
  } else {
    let visibleWorkers = hideInactive
      ? workers.filter(w => participants.has(w.id) || w.id === selected)
      : workers;
    if (!visibleWorkers.length) visibleWorkers = workers;
    ringItems = [
      { id: "__director__", label: tr("Director"), director: true },
      ...visibleWorkers.map(w => ({
        id: w.id,
        label: w.name,
        sample: w,
        selectId: w.id,
        tone: workerTone(w),
      })),
    ];
  }

  const dense = !isClustered && ringItems.length >= 9;
  const W = dense ? 920 : 760;
  const H = dense ? 610 : 480;
  const cx = W / 2, cy = H / 2;
  const rx = dense ? 376 : isClustered ? 252 : 264;
  const ry = dense ? 246 : isClustered ? 174 : 182;

  const nodePos = new Map<string, Pt>();
  ringItems.forEach((n, i) => {
    const angle = -Math.PI / 2 + (i * Math.PI * 2) / ringItems.length;
    const padX = isClustered ? 108 : dense ? 76 : 92;
    nodePos.set(n.id, {
      x: Math.max(padX, Math.min(W - padX, cx + Math.cos(angle) * rx)),
      y: Math.max(36, Math.min(H - 36, cy + Math.sin(angle) * ry)),
    });
  });

  const activeLinks = [...links.values()].filter(l => nodePos.has(l.from) && nodePos.has(l.to));
  const selectedNodeId = isClustered ? nodeIdFor(selected) : selected;
  const hasFocus = !!selectedNodeId && nodePos.has(selectedNodeId);
  const reverseSet = new Set(activeLinks.map(l => `${l.to}->${l.from}`));

  const arcsSvg = activeLinks.map((l, i) => {
    const a = nodePos.get(l.from)!;
    const b = nodePos.get(l.to)!;
    const mx = (a.x + b.x) / 2;
    const my = (a.y + b.y) / 2;
    const hasReverse = reverseSet.has(`${l.from}->${l.to}`);
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const len = Math.hypot(dx, dy) || 1;
    const offset = hasReverse ? 24 : 0;
    const ctrl: Pt = {
      x: mx + (cx - mx) * 0.28 + (-dy / len) * offset,
      y: my + (cy - my) * 0.28 + (dx / len) * offset,
    };
    const trimA = dense ? 46 : isClustered ? 64 : 52;
    const trimB = dense ? 50 : isClustered ? 68 : 56;
    const startPt = pointAlong(ctrl, a, trimA);
    const endPt = pointAlong(ctrl, b, trimB);
    const d = `M${startPt.x.toFixed(1)} ${startPt.y.toFixed(1)} Q${ctrl.x.toFixed(1)} ${ctrl.y.toFixed(1)} ${endPt.x.toFixed(1)} ${endPt.y.toFixed(1)}`;
    const width = Math.min(4.6, 1.35 + Math.log2(l.count + 1) * 1.15).toFixed(2);
    const mid = quadMidpoint(startPt, ctrl, endPt);
    const dim = hasFocus && l.from !== selectedNodeId && l.to !== selectedNodeId ? " is-dim" : "";
    const arrow = arrowHeadPath(ctrl, endPt, 6);
    const sigAttr = l.kind === "broadcast" ? "broadcast" : l.kind === "done" ? "done" : "direct";
    const pulse = animOk && (!dim || opts.recentKey === `${l.from}->${l.to}`)
      ? motionPulseDot(d, { tone: l.kind === "broadcast" ? "waiting" : l.kind === "done" ? "done" : "sent", dur: 2.5, index: i, radius: 2.6 })
      : "";
    return `<g data-edge-nodes="${esc(l.from)} ${esc(l.to)}">
      <path class="fv-sig-arc${dim}" data-sig="${sigAttr}" stroke-width="${width}" d="${d}"/>
      <path class="fv-orbit-arrow${dim}" data-kind="${l.kind === "broadcast" ? "waiting" : l.kind === "done" ? "done" : "sent"}" d="${arrow}"/>
      ${pulse}
      <g class="${dim ? "fv-sig-arc is-dim" : ""}">
        <rect class="fv-sig-count-bg" x="${(mid.x - 11).toFixed(1)}" y="${(mid.y - 9).toFixed(1)}" width="22" height="18" rx="9"/>
        <text class="fv-sig-count-text" x="${mid.x.toFixed(1)}" y="${mid.y.toFixed(1)}">${l.count}</text>
      </g>
    </g>`;
  }).join("");

  const noteHalosSvg = ringItems
    .filter(n => !n.director && (statusNotes.get(n.id) ?? 0) > 0)
    .map(n => {
      const p = nodePos.get(n.id)!;
      return `<ellipse class="fv-sig-note-halo" cx="${p.x.toFixed(1)}" cy="${p.y.toFixed(1)}" rx="${isClustered ? 76 : dense ? 54 : 62}" ry="21"/>`;
    }).join("");

  const nodesHtml = ringItems.map(n => {
    const p = nodePos.get(n.id)!;
    const left = `${(p.x * 100 / W).toFixed(3)}%`;
    const top = `${(p.y * 100 / H).toFixed(3)}%`;
    if (n.director) {
      const dirTone: WorkerTone = isLive ? "running" : "idle";
      return `<div class="fv-sig-node is-director" style="left:${left};top:${top}" title="${esc(tr("VectoLead"))}">
        ${markSvg(14)}
        ${statusDot(dirTone)}
        <span>${esc(n.label)}</span>
      </div>`;
    }
    const sample = n.sample!;
    const tone = n.tone ?? "idle";
    const notes = statusNotes.get(n.id) ?? 0;
    const title = `${n.label} · ${toneLabel(tone, sample.status)}${notes ? ` · ${notes} ${tr("status notes")}` : ""}`;
    return `<button class="fv-sig-node${n.cluster ? " is-cluster" : ""}" type="button" data-act="fleet-member" data-id="${esc(n.selectId!)}" data-edge-id="${esc(n.id)}"
      aria-pressed="${n.id === selectedNodeId}" title="${esc(title)}" aria-label="${esc(title)}"
      style="left:${left};top:${top}">
      ${vesselEmblem(sample, 13)}
      ${statusDot(tone)}
      <span class="ell" translate="no">${esc(n.label)}</span>
    </button>`;
  }).join("");

  return `<div class="fv-constellation" data-live="${isLive}" data-fv-graph-canvas="${isClustered ? "signals-clustered" : "signals"}">
    <div class="fv-signals-stage" data-scale="${dense ? "dense" : "normal"}" role="region" aria-label="${esc(tr("VectoFleet signal network"))}">
      <svg class="fv-constellation-svg" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true">
        <ellipse class="fv-sig-ring" cx="${cx}" cy="${cy}" rx="${rx}" ry="${ry}"/>
        ${noteHalosSvg}
        ${arcsSvg}
      </svg>
      ${!activeLinks.length ? `<div class="fv-sig-empty">${esc(tr("No handoff signals yet"))}</div>` : ""}
      ${nodesHtml}
    </div>
    <div class="fv-legend">
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-sent" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h16M13 2l4 3-4 3" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("direct handoff, width = count"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-waiting" viewBox="0 0 20 10" aria-hidden="true"><path d="M1 5h15" fill="none" stroke-width="1.8" stroke-dasharray="4 3" stroke-linecap="round"/><path d="M13 2l4 3-4 3" fill="none" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>${esc(tr("broadcast"))}</span>
      <span class="fv-legend-item"><svg class="fv-swatch fv-swatch-note" viewBox="0 0 20 10" aria-hidden="true"><circle cx="10" cy="5" r="3.6" fill="none" stroke-width="1.4" stroke-dasharray="2 2"/></svg>${esc(tr("status note"))}</span>
      ${isClustered ? `<span class="fv-legend-hint">${esc(tr("Clustered workstream ring"))}</span>` : ""}
    </div>
  </div>`;
}

export function assignmentList(workers: Worker[], selected: string) {
  return `<div class="fleet-rows" role="group" aria-label="Assignments">${workers.map((w, i) => `<button data-act="fleet-member" data-id="${esc(w.id)}"
    aria-pressed="${selected === w.id}" title="${esc(w.task)}"><small>${String(i + 1).padStart(2, "0")}</small>
    <b>${literal(w.role)}</b>${literal(w.name)}${literal(modelText(modelOf(w)))}<span class="${needsHelp(w) ? "fleet-warning" : ""}">${esc(statusOf(w))}</span></button>`).join("")}</div>`;
}
// Each assignment has a stable position during a run. Never merge two
// unrelated handoffs just because the assignees have the same job title.
export function compactMap(workers: Worker[], groups = roleGroups(workers)) {
  return !!groups && (workers.length > 15 || groups.length > 8 ||
    groups.some(g => g.depth >= 4 || g.members.length > 5) ||
    workers.reduce((count, w) => count + (w.dependsOn?.length ?? 0), 0) > 14);
}

const twoDigits = (i: number) => String(i + 1).padStart(2, "0");
export function workerPicker(workers: Worker[], selected: string, activity = false) {
  return `<select id="fleet-owner" aria-label="${tr(activity ? "Filter activity" : "Find agent")}">
    ${activity ? `<option value="">${tr("All activity")}</option>` : ""}
    ${workers.map((other, i) => `<option translate="no" value="${esc(other.id)}" ${selected === other.id ? "selected" : ""}>
      ${twoDigits(i)} · ${esc(other.name)} · ${esc(statusOf(other))}</option>`).join("")}</select>`;
}

function signal(w: Worker) {
  if (needsHelp(w)) return "attention";
  if (!w.status) return modelOf(w) ? "assigned" : "unassigned";
  return w.status;
}

function mark(key: string) {
  const path = key === "attention" ? "M7 2v6M7 11v.2" : key === "completed" ? "M2 7l3 3 7-7" :
    key === "canceled" ? "M3 3l8 8M3 11l8-8" : key === "running" ? "M7 2.5A4.5 4.5 0 1 1 2.5 7" :
    key === "assigned" ? "M4 4h6v6H4z" : "M7 3a4 4 0 1 0 .01 0";
  return `<svg class="fleet-mark" data-state="${esc(key)}" aria-hidden="true" width="14" height="14" viewBox="0 0 14 14">
    <path stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none" d="${path}"/></svg>`;
}

function flowLine(receivers: string[]) {
  const trail = receivers.length ? `<path class="fleet-transfer" d="M1 6H60" pathLength="1"
    data-receivers="${esc(JSON.stringify(receivers))}"/>` : "";
  return `<svg aria-hidden="true" class="fleet-bridge ${trail ? "sent" : ""}" viewBox="0 0 64 12" fill="none" stroke="currentColor">
    <path stroke-width="1.5" d="M1 6H62M57 1l5 5-5 5"/>${trail}</svg>`;
}

function connections(workers: Worker[], w: Worker) {
  const parents = workers.filter(other => w.dependsOn?.includes(other.id));
  const children = workers.filter(other => other.dependsOn?.includes(w.id));
  if (!parents.length && !children.length) return "";
  const source = w.received ?? [];
  const sent = children.filter(other => other.received?.includes(w.id)).map(other => other.id);
  function end(side: string, group: Worker[], count: number) {
    if (!group.length) return "";
    const title = group.length === 1 ? group[0].name : group.length + " " + tr("agents");
    return `<div><small>${tr(side)}</small><span class="ell" title="${esc(group.map(m => m.name).join(", "))}">${esc(title)}</span>
      ${count ? `<small>${count} ${tr(count === 1 ? "report" : "reports")}</small>` : ""}</div>`;
  }
  return `<div class="fleet-relay">
    ${parents.length ? end("From", parents, source.length) + flowLine(source.length ? [w.id] : []) : ""}
    <div class="fleet-middle"><small>${tr("Agent")} ${twoDigits(workers.indexOf(w))}</small><b class="ell" title="${esc(w.name)}">${esc(w.name)}</b></div>
    ${children.length ? flowLine(sent) + end("To", children, sent.length) : ""}
  </div>`;
}

function overview(workers: Worker[], selected: string, elapsed: (w: Worker) => string) {
  const active = workers.find(w => w.id === selected) ?? workers[0];
  const labels: Record<string, string> = { attention: "need attention", assigned: "Assigned", unassigned: "Unassigned" };
  const keys = [...new Set(workers.map(signal))];
  const counts = keys.map(key => {
    const count = workers.filter(w => signal(w) === key).length;
    return `<span>${mark(key)} ${count} ${esc(tr(labels[key] ?? key))}</span>`;
  }).join("");
  const slots = workers.map((w, i) => {
    const title = [twoDigits(i), w.name, w.role, statusOf(w) + elapsed(w)].join(" · ");
    return `<button data-act="fleet-member" data-id="${esc(w.id)}" title="${esc(title)}" aria-label="${esc(title)}"
      aria-pressed="${active === w}" tabindex="${active === w ? 0 : -1}">${mark(signal(w))}<span>${twoDigits(i)}</span></button>`;
  }).join("");
  return `<div class="fleet-overview">
    <div class="fleet-states">${counts}</div>
    <div class="fleet-map fleet-index" role="group" aria-label="${tr("Agents by assignment number")}">${slots}</div>
    <small class="fleet-range" hidden></small>
    ${connections(workers, active)}
  </div>`;
}

export { icon };
