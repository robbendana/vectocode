import type { Gear } from "./types";
import { state } from "./state";
import { esc } from "./dom";
import { translated } from "./i18n";

// Saved chats, slash-command results and server events use the original route names.
export const MODES = [
  { id: "Quick", label: "VectoSpark", glyph: "quick", alias: "/spark", description: "One model handles the whole request." },
  { id: "Orchestrator", label: "VectoDirector", glyph: "orchestrate", alias: "/director", description: "One lead model directs the helpers you allow." },
  { id: "VectoHive", label: "VectoFleet", glyph: "team", alias: "/fleet", description: "A team works on different parts in parallel." },
] as const;
export const validGear = (id: string): id is Gear => id === "VectoFlow" || MODES.some(m => m.id === id);
export const modeFor = (id: string) => MODES.find(m => m.id === (id === "VectoFlow" ? "Orchestrator" : id));
export const modeLabel = (id: string) => modeFor(id)?.label ?? id;
export const shieldLabel = (id: string) => translated(id === "Plan" ? "Plan only" : id === "Guarded" ? "Careful" : id);
export const workOwner = () => JSON.stringify([state.projectId, state.threadId, state.worktree]);
export const literal = (text: unknown) => `<span translate="no">${esc(text)}</span>`;

export type Helper = {provider:string; model:string};
export function availableHelpers(): Helper[] {
  return state.providers.filter(p=> ["claude","codex"].includes(p.id) && p.installed && p.authenticated)
    .flatMap(p=>p.models.map(model=>({provider:p.id,model})));
}

function defaults() {
  return { owner: workOwner(), independentReview: false, hold: false, helpers: [] as Helper[], maxAssignments: null as number | null, lead: state.model, shield: state.shield };
}
let pending: ReturnType<typeof defaults> | undefined;

// These extra passes belong only to this request. Never copy them to a different
// thread, store them in browser preferences or add them to an unrelated command.
export function modeOptions() {
  if (!pending || pending.owner !== workOwner()) pending = defaults();
  if (pending.lead !== state.model || pending.shield !== state.shield || state.gear !== "Orchestrator") {
    pending.helpers = [];
    pending.maxAssignments = null;
    pending.lead = state.model;
    pending.shield = state.shield;
  }
  return pending;
}
export function consumeOptions(sent: ReturnType<typeof defaults>) {
  if (pending === sent) pending = undefined;
}

// Repaint only when the actual feature changed. A quota or triage refresh must
// leave in-progress edits, keyboard focus, native select lists and scroll alone.
let lastWorkHtml = "";
export function paintWorkPage(host: HTMLElement, page: string, html: string) {
  const previous = host.querySelector<HTMLElement>(".vc-work-page");
  const same = previous?.dataset.page === page;
  if (same && lastWorkHtml === html) return;
  const active = same && previous?.contains(document.activeElement) ? document.activeElement as HTMLElement : null;
  const controls = (root: HTMLElement) => Array.from(root.querySelectorAll<HTMLElement>("button,input,textarea,select,summary"));
  const details = same ? Array.from(previous!.querySelectorAll<HTMLDetailsElement>("details[id][open]")).map(d => d.id) : [];
  const left = same ? previous?.querySelector(".fleet-map")?.scrollLeft ?? 0 : 0;
  const top = same ? previous?.querySelector(".fleet-map")?.scrollTop ?? 0 : 0;
  const listTop = same ? previous?.querySelector(".fleet-rows")?.scrollTop ?? 0 : 0;
  const eventTop = same ? previous?.querySelector(".fleet-history")?.scrollTop ?? 0 : 0;
  const pageTop = same ? previous!.scrollTop : 0;
  const index = active ? controls(previous!).indexOf(active) : -1;
  lastWorkHtml = html;
  host.innerHTML = `<section class="vc-work-page rp-scroll" data-page="${esc(page)}">${html}</section>`;
  for (const d of host.querySelectorAll<HTMLDetailsElement>("details[id]")) if (details.includes(d.id)) d.open = true;
  host.querySelector(".fleet-map")?.scrollTo(left, top);
  host.querySelector(".fleet-rows")?.scrollTo(0, listTop);
  host.querySelector(".fleet-history")?.scrollTo(0,eventTop);
  if (same && page==="fleet") host.querySelector(".vc-work-page")?.scrollTo(0,pageTop);
  if (!active) return;
  const replacement = controls(host).filter(c => c.id === active.id && c.dataset.act === active.dataset.act &&
      c.dataset.id === active.dataset.id && c.dataset.kind === active.dataset.kind && c.dataset.worker === active.dataset.worker);
  const control = replacement.length === 1 ? replacement[0] : replacement.find(c => controls(host).indexOf(c) === index);
  control?.focus({ preventScroll: true });
}
