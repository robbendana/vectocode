import { esc, icon } from "./dom";
import { literal } from "./modes";
import { translated as tr } from "./i18n";

export interface ModelRef { provider: string; model: string }
export interface Assignment {
  id: string; name: string; role: string; folder: string; task: string; check: string;
  readOnly: boolean; dependsOn: string[]; requiredTools: string[]; pin?: ModelRef | null;
}
export interface Worker extends Assignment {
  selected?: ModelRef | null; provider?: string; model?: string; reason?: string;
  blockers?: string[]; cost?: string; tools?: string[]; worktree?: string;
  status?: string; summary?: string; pinned?: boolean; selection?: string;
}

export function modelText(model?: ModelRef | null) {
  if (!model) return tr("Unassigned");
  return model.model.toLowerCase().startsWith(model.provider.toLowerCase() + ":")
    ? model.model : model.model + " · " + model.provider;
}
export const modelOf = (w: Worker) => w.selected ?? (w.provider && w.model ? { provider: w.provider, model: w.model } : null);
export const needsHelp = (w: Worker) => !!w.blockers?.length || ["blocked", "failed"].includes(w.status ?? "");
export const statusOf = (w: Worker) => tr(w.status || (needsHelp(w) ? "Blocked" : modelOf(w) ? "Assigned" : "Unassigned"));
const workerIcon = (w: Worker) => /test|check|qa/i.test(w.role) ? "checkc" :
  /interface|design|ux|accessib/i.test(w.role) ? "eye" : w.readOnly ? "search" : "code";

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

export function roleMap(workers: Worker[], selected: string): string {
  const groups = roleGroups(workers);
  if (!groups) return `<p role="alert">Fix missing or circular dependencies in Assignments.</p>${assignmentList(workers, selected)}`;
  const byMember = new Map(groups.flatMap(g => g.members.map(w => [w.id, g] as const)));
  const n = Math.max(0, ...groups.map(g => g.depth)) + 1;
  const independent = n === 1;
  const cols = independent ? Math.min(3, Math.ceil(Math.sqrt(groups.length))) || 1 : n;
  const levels = Array.from({ length: cols }, (_, i) => groups.filter((g, k) => independent ? k % cols === i : g.depth === i));
  const rows = Math.max(...levels.map(level => level.length));
  const cw = 202, ch = 68, pitch = 266, margin = 20;
  const width = (cols - 1) * pitch + cw + 2 * margin;
  const height = rows * 94 + 44;
  const percent = (n: number) => (n * 100 / width).toFixed(4) + "%";
  const headings = levels.map((level, i) => {
    const x = i * pitch + margin;
    level.forEach((group, j) => {
      group.x = x;
      group.y = 32 + (j + 0.5) * rows * 94 / level.length - ch / 2;
    });
    return independent ? "" : `<span class="fleet-level" style="left:${percent(x)};width:${percent(cw)}">${tr("Stage")} ${i + 1}</span>`;
  }).join("");
  const edges = new Map<string, { a: Group; b: Group; highlighted: boolean; blocked: boolean }>();
  for (const worker of workers) for (const dep of worker.dependsOn ?? []) {
    const a = byMember.get(dep)!, b = byMember.get(worker.id)!;
    const key = JSON.stringify([a.members[0].id, b.members[0].id]);
    const prior = edges.get(key);
    edges.set(key, { a, b, highlighted: dep === selected || worker.id === selected || !!prior?.highlighted,
      blocked: needsHelp(workers.find(w => w.id === dep)!) || !!prior?.blocked });
  }
  const paths = [...edges.values()].sort((a, b) => +a.highlighted - +b.highlighted).map(({ a, b, highlighted, blocked }) => {
    const x = a.x + cw, y = a.y + ch / 2, end = b.y + ch / 2;
    // Route long edges through the top gutter, away from intermediate roles.
    const d = b.depth - a.depth > 1
      ? `M${x} ${y} C${x + 25} ${y} ${x + 20} 34 ${x + 36} 34 H${b.x - 32} C${b.x - 16} 34 ${b.x - 23} ${end} ${b.x} ${end}`
      : `M${x} ${y} C${x + 42} ${y} ${b.x - 42} ${end} ${b.x} ${end}`;
    return `<g class="${highlighted ? "focus-path" : ""} ${blocked ? "blocked" : ""}"><path d="${d}"/><path d="M${b.x - 6} ${end - 5} l6 5 -6 5"/></g>`;
  }).join("");
  const cards = levels.flat().map(group => {
    const chosen = group.members.find(w => w.id === selected);
    const w = chosen ?? group.members.find(needsHelp) ?? group.members[0];
    const statuses = [...new Set(group.members.map(statusOf))].join(" · ");
    const count = group.members.length;
    const title = group.members.map(m => m.name + " · " + m.role + " · " + statusOf(m)).join("\n");
    return `<button class="fleet-node" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${!!chosen}"
        title="${esc(title)}" aria-label="${esc(title)}" style="left:${percent(group.x)};top:${group.y}px;width:${percent(cw)}">
        <span class="fleet-role-icon">${icon(workerIcon(w), 17)}</span>
        <span class="fleet-node-copy"><b class="ell" translate="no">${esc(w.role)}</b>
        <small class="ell ${group.members.some(needsHelp) ? "fleet-warning" : ""}">${esc(statuses)}</small></span>
        ${count > 1 ? `<span class="fleet-counter">${count}</span>` : ""}</button>`;
  }).join("");
  return `<div class="fleet-map" role="region" tabindex="0" aria-label="Assignment dependencies">
    <div class="fleet-board" style="min-width:${Math.round(width * .71)}px;height:${height}px">
    <svg aria-hidden="true" viewBox="0 0 ${width} ${height}" preserveAspectRatio="none">${paths}</svg>
    ${headings}${cards}</div></div>
    <div class="fleet-legend">${independent ? "<span>Independent assignments</span>" : '<span>Dependency</span><span>Selected path</span>'}<span>Select a role to inspect it</span></div>`;
}

export function assignmentList(workers: Worker[], selected: string) {
  return `<div class="fleet-rows" role="group" aria-label="Assignments">${workers.map((w, i) => `<button data-act="fleet-member" data-id="${esc(w.id)}"
    aria-pressed="${selected === w.id}" title="${esc(w.task)}"><small>${String(i + 1).padStart(2, "0")}</small>
    <b>${literal(w.role)}</b>${literal(w.name)}${literal(modelText(modelOf(w)))}<span class="${needsHelp(w) ? "fleet-warning" : ""}">${esc(statusOf(w))}</span></button>`).join("")}</div>`;
}
