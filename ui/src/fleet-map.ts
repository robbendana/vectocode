import { esc, icon } from "./dom";
import { literal } from "./modes";
import { translated as tr } from "./i18n";

export const MAX_TEAM_SIZE = 64;
export interface ModelRef { provider: string; model: string }
export interface Assignment {
  id: string; name: string; role: string; folder: string; task: string; check: string;
  readOnly: boolean; dependsOn: string[]; requiredTools: string[]; pin?: ModelRef | null;
}
export interface Worker extends Assignment {
  received?:string[];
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
export const workerIcon = (w: Worker) => /test|check|qa/i.test(w.role) ? "checkc" :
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

export function roleMap(workers: Worker[], selected: string, elapsed:(w:Worker)=>string=()=>""): string {
  const groups = roleGroups(workers);
  if (!groups) return `<p role="alert">Fix missing or circular dependencies in Assignments.</p>${assignmentList(workers, selected)}`;
  if (compactMap(workers, groups)) return overview(workers,selected,elapsed);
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
  const edges = new Map<string, { a: Group; b: Group; highlighted: boolean; blocked: boolean; recipients:string[] }>();
  for (const worker of workers) for (const dep of worker.dependsOn ?? []) {
    const a = byMember.get(dep)!, b = byMember.get(worker.id)!;
    const key = JSON.stringify([a.members[0].id, b.members[0].id]);
    const prior = edges.get(key);
    const recipients=prior?.recipients??[];
    if(worker.received?.includes(dep))recipients.push(worker.id);
    edges.set(key, { a, b, recipients, highlighted: dep === selected || worker.id === selected || !!prior?.highlighted,
      blocked: needsHelp(workers.find(w => w.id === dep)!) || !!prior?.blocked });
  }
  const paths = [...edges.values()].sort((a, b) => +a.highlighted - +b.highlighted).map(({ a, b, highlighted, blocked, recipients }) => {
    const x = a.x + cw, y = a.y + ch / 2, end = b.y + ch / 2;
    // Route long edges through the top gutter, away from intermediate roles.
    const d = b.depth - a.depth > 1
      ? `M${x} ${y} C${x + 25} ${y} ${x + 20} 34 ${x + 36} 34 H${b.x - 32} C${b.x - 16} 34 ${b.x - 23} ${end} ${b.x} ${end}`
      : `M${x} ${y} C${x + 42} ${y} ${b.x - 42} ${end} ${b.x} ${end}`;
    const report=recipients.length && !blocked
      ? `<circle class="fleet-receipt" cx="${x + 7}" cy="${y}" r="4"/><path class="fleet-transfer" pathLength="1" d="${d}" data-receivers="${esc(JSON.stringify(recipients))}"/>` : "";
    return `<g class="${highlighted ? "focus-path" : ""} ${blocked ? "blocked" : recipients.length?"delivered":""}"><path d="${d}"/>${report}<path d="M${b.x - 6} ${end - 5} l6 5 -6 5"/></g>`;
  }).join("");
  const cards = levels.flat().map(group => {
    const chosen = group.members.find(w => w.id === selected);
    const w = chosen ?? group.members.find(needsHelp) ?? group.members[0];
    const statuses = [...new Set(group.members.map(statusOf))].join(" · ");
    const count = group.members.length;
    const title = group.members.map(m => m.name + " · " + m.role + " · " + statusOf(m)+elapsed(m)).join("\n");
    return `<button class="fleet-node" data-act="fleet-member" data-id="${esc(w.id)}" aria-pressed="${!!chosen}"
        title="${esc(title)}" aria-label="${esc(title)}" style="left:${percent(group.x)};top:${group.y}px;width:${percent(cw)}">
        <span class="fleet-role-icon">${icon(workerIcon(w), 17)}</span>
        <span class="fleet-node-copy"><b class="ell" translate="no">${esc(w.role)}</b>
        <small class="ell ${group.members.some(needsHelp) ? "fleet-warning" : ""}">${esc(statuses+(count===1?elapsed(w):""))}</small></span>
        ${count > 1 ? `<span class="fleet-counter">${count}</span>` : ""}</button>`;
  }).join("");
  return `<div class="fleet-map" role="region" tabindex="0" aria-label="Assignment dependencies">
    <div class="fleet-board" style="min-width:${Math.round(width * .82)}px;height:${height}px">
    <svg aria-hidden="true" viewBox="0 0 ${width} ${height}" preserveAspectRatio="none">${paths}</svg>
    ${headings}${cards}</div></div>
    <div class="fleet-legend">${independent ? "<span>Independent assignments</span>" : '<span>Dependency</span><span>Selected path</span>'}${workers.some(w=>w.received?.length)?"<span class=\"fleet-key-receipt\">Report sent</span>":""}<span>Select a role to inspect it</span></div>`;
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
    workers.reduce((count,w) => count + (w.dependsOn?.length??0), 0) > 14);
}

const twoDigits = (i:number) => String(i+1).padStart(2, "0");
export function workerPicker(workers:Worker[], selected:string, activity=false) {
  return `<select id="fleet-owner" aria-label="${tr(activity?"Filter activity":"Find agent")}">
    ${activity?`<option value="">${tr("All activity")}</option>`:""}
    ${workers.map((other,i) => `<option translate="no" value="${esc(other.id)}" ${selected===other.id?"selected":""}>
      ${twoDigits(i)} · ${esc(other.name)} · ${esc(statusOf(other))}</option>`).join("")}</select>`;
}

function signal(w:Worker) {
  if (needsHelp(w)) return "attention";
  if (!w.status) return modelOf(w) ? "assigned" : "unassigned";
  return w.status;
}

function mark(key:string) {
  const path = key==="attention" ? "M7 2v6M7 11v.2" : key==="completed" ? "M2 7l3 3 7-7" :
    key==="canceled" ? "M3 3l8 8M3 11l8-8" : key==="running" ? "M7 2.5A4.5 4.5 0 1 1 2.5 7" :
    key==="assigned" ? "M4 4h6v6H4z" : "M7 3a4 4 0 1 0 .01 0";
  return `<svg class="fleet-mark" data-state="${esc(key)}" aria-hidden="true" width="14" height="14" viewBox="0 0 14 14">
    <path stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none" d="${path}"/></svg>`;
}

function flowLine(receivers:string[]) {
  const trail = receivers.length ? `<path class="fleet-transfer" d="M1 6H60" pathLength="1"
    data-receivers="${esc(JSON.stringify(receivers))}"/>` : "";
  return `<svg aria-hidden="true" class="fleet-bridge ${trail?"sent":""}" viewBox="0 0 64 12" fill="none" stroke="currentColor">
    <path stroke-width="1.5" d="M1 6H62M57 1l5 5-5 5"/>${trail}</svg>`;
}

function connections(workers:Worker[], w:Worker) {
  const parents=workers.filter(other=>w.dependsOn?.includes(other.id));
  const children=workers.filter(other=>other.dependsOn?.includes(w.id));
  if (!parents.length && !children.length) return "";
  const source=w.received??[];
  const sent=children.filter(other=>other.received?.includes(w.id)).map(other=>other.id);
  function end(side:string, group:Worker[], count:number) {
    if (!group.length) return "";
    const title=group.length===1 ? group[0].name : group.length+" "+tr("agents");
    return `<div><small>${tr(side)}</small><span class="ell" title="${esc(group.map(m=>m.name).join(", "))}">${esc(title)}</span>
      ${count?`<small>${count} ${tr(count===1?"report":"reports")}</small>`:""}</div>`;
  }
  return `<div class="fleet-relay">
    ${parents.length?end("From",parents,source.length)+flowLine(source.length?[w.id]:[]):""}
    <div class="fleet-middle"><small>${tr("Agent")} ${twoDigits(workers.indexOf(w))}</small><b class="ell" title="${esc(w.name)}">${esc(w.name)}</b></div>
    ${children.length?flowLine(sent)+end("To",children,sent.length):""}
  </div>`;
}

function overview(workers:Worker[], selected:string, elapsed:(w:Worker)=>string) {
  const active=workers.find(w=>w.id===selected)??workers[0];
  const labels:Record<string,string>={attention:"need attention",assigned:"Assigned",unassigned:"Unassigned"};
  const keys=[...new Set(workers.map(signal))];
  const counts=keys.map(key=>{
    const count=workers.filter(w=>signal(w)===key).length;
    return `<span>${mark(key)} ${count} ${esc(tr(labels[key]??key))}</span>`;
  }).join("");
  const slots=workers.map((w,i)=>{
    const title=[twoDigits(i),w.name,w.role,statusOf(w)+elapsed(w)].join(" · ");
    return `<button data-act="fleet-member" data-id="${esc(w.id)}" title="${esc(title)}" aria-label="${esc(title)}"
      aria-pressed="${active===w}" tabindex="${active===w?0:-1}">${mark(signal(w))}<span>${twoDigits(i)}</span></button>`;
  }).join("");
  return `<div class="fleet-overview">
    <div class="fleet-states">${counts}</div>
    <div class="fleet-map fleet-index" role="group" aria-label="${tr("Agents by assignment number")}">${slots}</div>
    <small class="fleet-range" hidden></small>
    ${connections(workers,active)}
  </div>`;
}
