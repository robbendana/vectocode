// The header is re-created on navigation. Keep the overlay outside the panes,
// and bind all reads and actions to the exact header and checkout that opened it.
import { acts } from "./actions";
import { q, tryGet } from "./api";
import { readAccess, selectedProvider } from "./chat-context";
import type { ConnectorReport } from "./connector-access";
import { artifactAvailability, loadArtifacts, loadWork, workAvailable } from "./data";
import { $, esc, icon } from "./dom";
import { getLang } from "./i18n";
import { isDesktop, native } from "./native";
import { ox } from "./outputs";
import { openWorkItem, showPanel } from "./panels";
import { activeProject, activeThread, emit, inProject, missingWorktree, needsAttention,
  on, selectedWorktree, state, visibleTriage } from "./state";
import type { DiffFile, ThreadRun } from "./types";
import "./summary.css";

const say = (en: string, es: string) => getLang() === "es" ? es : en;
const name = () => say("Workspace summary", "Resumen del espacio de trabajo");
const scope = () => JSON.stringify([state.projectId, state.worktree, state.threadId, state.model, selectedProvider(), state.shield]);
const pending = () => say("Checking…", "Comprobando…");
const unavailable = () => say("Unavailable", "No disponible");
const count = (n: unknown): n is number => Number.isSafeInteger(n) && Number(n) >= 0;
type Diff = { worktree: string; files: Pick<DiffFile, "added" | "removed">[]; untrackedCount?: number };
interface Summary {
  button: HTMLElement; panel: HTMLElement; observer: ResizeObserver; key: string;
  html?: string; diff?: Diff | null; access?: ConnectorReport | null;
  changes: number; sources: number;
}
let open: Summary | undefined;

export function summaryButton(): string {
  return `<button type="button" class="wb-btn thread-summary" data-act="workspace-summary"
    title="${name()}" aria-label="${name()}" aria-expanded="false" aria-haspopup="dialog">
    <svg class="i" viewBox="0 0 20 20" width="19" height="19" aria-hidden="true">
      <path d="M8 6.5h9M8 13.5h9" stroke-width="1.65" stroke-linecap="round"/>
      <circle cx="3.5" cy="6.5" r="1.28" fill="currentColor" stroke="none"/>
      <circle cx="3.5" cy="13.5" r="1.28" fill="currentColor" stroke="none"/>
    </svg></button>`;
}

function section(heading: string, content: string, action = "", hint = "") {
  return `<section><header><h3>${esc(heading)}${hint ? `<small>${esc(hint)}</small>` : ""}</h3>${action}</header>${content}</section>`;
}
function link(to: string, body: string, title: string, id = "", cls = "") {
  return `<button type="button" data-act="summary-open" data-to="${to}" data-id="${esc(id)}" class="${cls}" title="${esc(title)}">${body}</button>`;
}
function row(to: string, glyph: string, label: string, info = "", id = "", tooltip = label) {
  return link(to, `${icon(glyph, 16)}<span class="ell">${esc(label)}</span>${info ? `<small>${info}</small>` : ""}`, tooltip, id, "ws-row");
}
const empty = (label: string) => `<div class="ws-empty">${esc(label)}</div>`;

function changes(s: Summary) {
  const label = say("Changes", "Cambios");
  if (!state.projectId) return section(label, row("project", "folder", say("Choose project", "Elegir proyecto"), icon("chevr", 13)));
  if (!activeProject() || missingWorktree()) return section(label, row("changes", "folder", say("Working copy unavailable", "Copia de trabajo no disponible")));
  const branch = selectedWorktree()?.branch || state.worktree;
  const d = s.diff;
  let lines = d === undefined ? pending() : unavailable(), hint = "";
  if (d) {
    const files = d.files.length;
    const tracked = files === 1 ? say("1 file", "1 archivo") : say(`${files} files`, `${files} archivos`);
    hint = d.untrackedCount ? `${tracked} · ${d.untrackedCount} ${say("untracked", "sin seguimiento")}` : tracked;
    if (!files && d.untrackedCount === 0) lines = say("Clean", "Sin cambios");
    else if (!files) lines = d.untrackedCount ? say("New files", "Nuevos archivos") : say("No tracked edits", "Sin cambios registrados");
    else if (d.files.every(f => count(f?.added) && count(f?.removed))) {
      const added = d.files.reduce((n, f) => n + f.added, 0);
      const removed = d.files.reduce((n, f) => n + f.removed, 0);
      lines = `<span class="ws-pos">+${added}</span><span class="ws-neg">−${removed}</span>`;
    }
  }
  const copies = state.worktrees.length;
  const copy = copies > 1 ? link("copies", `${copies} ${say("copies", "copias")} ${icon("chevr", 12)}`,
    say("View working copies", "Ver copias de trabajo")) : "";
  return section(label, row("changes", "branch", branch, lines, "", `${label} · ${state.worktree} · ${branch}`), copy, hint);
}

// Review records carry an exact version checkout. For legacy outputs the
// original thread is the only link, so never infer an owner from a title.
function relevant(id?: string | null, project?: string | null, copy?: string | null) {
  if (!inProject(project) || (copy && copy !== state.worktree) || (state.threadId && id !== state.threadId)) return false;
  if (!state.threadId && !state.projectId) return false;
  const t = state.threads.find(t => t.id === id);
  return !!t && !t.archived && inProject(t.projectId) && (t.worktree || "main") === state.worktree;
}
function outputsHere() {
  return state.artifacts.filter(a => (!a.reviewCopy || a.worktree) && relevant(a.threadId, a.projectId, a.worktree));
}
function canCreate() {
  const t = activeThread();
  return t && !missingWorktree() && relevant(t.id, t.projectId, t.worktree);
}
function outputs() {
  const ready = artifactAvailability();
  const entries = ready ? outputsHere() : [];
  const create = canCreate() ? link("create", `${icon("plus", 14)} ${say("Add", "Añadir")}`, say("Add a review copy", "Añadir una copia para revisar")) : "";
  const body = entries.slice(0, 2).map(a => row("output", a.kind === "html" ? "globe" : "file", a.title,
    count(a.version) && a.version ? `v${a.version}` : "", a.id)).join("");
  const more = entries.length > 2 ? row("outputs", "layers", say("View all in Review", "Ver todo en Revisión"), icon("chevr", 13)) : "";
  const missing = !state.threadId && !state.projectId ? say("Open a chat to add an output.", "Abre un chat para añadir una entrega.") :
    ready === undefined ? pending() : ready ? say("No outputs here yet", "Aún no hay entregas") : unavailable();
  return section(say("Outputs", "Entregas"), body + more || empty(missing), create, entries.length ? String(entries.length) : "");
}

function lastTeam() {
  const thread = activeThread();
  if (!thread || !relevant(thread.id, thread.projectId, thread.worktree)) return;
  return state.runs.filter(r => r.threadId === thread.id && r.workerEvents?.length).at(-1);
}
function attention() {
  return workAvailable ? visibleTriage().filter(t => needsAttention(t) && relevant(t.threadId, t.projectId, t.worktree)) : [];
}
function teamRows(run: ThreadRun) {
  const workers = new Map(run.workerEvents?.map(w => [w.worker, w]));
  // Only a direct worker event proves completion. A finished parent can
  // contain a worker whose last available event was still running.
  const buckets = new Map<string, string[]>();
  for (const w of workers.values()) {
    const stateLabel = w.status === "completed" ? say("complete", "completos") :
      w.status === "failed" ? say("failed", "con fallos") :
      w.status === "running" && run.status === "running" ? say("running", "en curso") :
      run.status === "canceled" ? say("stopped", "detenidos") : say("unconfirmed", "sin confirmar");
    const names = buckets.get(stateLabel) ?? [];
    names.push(w.worker); buckets.set(stateLabel, names);
  }
  return Array.from(buckets, ([status, names]) => row("team", status === say("complete", "completos") ? "checkc" : "team",
    names.join(", "), `${names.length} ${status}`, run.id)).join("");
}
function agents() {
  const team = lastTeam();
  const items = attention();
  const target = items[0];
  const decision = target ? row("decision", "inbox", target.title, `<span class="ws-focus">${say("Needs attention", "Requiere atención")}${items.length > 1 ? ` · ${items.length}` : ""}</span>`, target.id) : "";
  const body = (team ? teamRows(team) : "") + decision;
  const work = link("work", `${say("Work", "Trabajo")} ${icon("chevr", 12)}`, say("Open Work", "Abrir Trabajo"));
  return section(say("Subagents", "Subagentes"), body || empty(say("No subagents reported", "Sin subagentes registrados")), work,
    team && team.status !== "running" ? say("Last team", "Último equipo") : "");
}

function sources(s: Summary) {
  const report = s.access;
  const entries = (report?.entries ?? []).filter(e => e.state === "allowed" || e.state === "configured");
  const manage = link("manage", say("Manage", "Gestionar"), say("Manage model access", "Gestionar acceso del modelo"));
  const shown = entries.slice().sort((a,b) => Number(a.kind === "builtin") - Number(b.kind === "builtin")).slice(0, 2);
  const rows = shown.map(e => row("sources", e.kind === "builtin" ? "layers" : "plug", e.name,
    e.state === "allowed" ? say("Allowed", "Permitido") : say("CLI managed", "Gestionado por CLI"), e.id)).join("");
  const status = report === undefined ? pending() : !report ? unavailable() : say("No sources assigned", "Sin fuentes asignadas");
  const more = entries.length > shown.length ? row("sources", "more", say("View all in Context", "Ver todo en Contexto"), icon("chevr", 13)) : "";
  return section(say("Sources", "Fuentes"), rows + more || empty(status), manage, entries.length ? String(entries.length) : "");
}
function environment() {
  const project = activeProject()?.name || (state.projectId ? unavailable() : say("No project", "Sin proyecto"));
  const host = isDesktop() ? say("Desktop", "Escritorio") : native.caps?.mode === "server" ? say("Server", "Servidor") : "";
  const os = state.sys?.os;
  const device = [host, os].filter(Boolean).join(" · ") || unavailable();
  return section(say("Environment", "Entorno"), row("environment", "monitor", project, esc(device), "", say("Workspace settings", "Ajustes del espacio de trabajo") + " · " + project));
}

function current(s: Summary) {
  return open === s && s.button.isConnected && s.key === scope() && state.view === "chat" && !state.rpExpanded;
}
function dismiss(focus = false) {
  const s = open;
  if (!s) return;
  open = undefined;
  s.observer.disconnect();
  s.panel.remove();
  s.button.setAttribute("aria-expanded", "false");
  s.button.removeAttribute("aria-controls");
  if (focus && s.button.isConnected) s.button.focus({preventScroll: true});
}
function place() {
  const s = open;
  if (!s) return;
  const anchor = s.button.getBoundingClientRect();
  if (!current(s) || !anchor.width) return dismiss();
  const top = Math.ceil(anchor.bottom) + 7;
  const width = s.panel.offsetWidth;
  s.panel.style.left = Math.round(Math.max(8, Math.min(anchor.right - width, window.innerWidth - width - 8))) + "px";
  s.panel.style.top = top + "px";
  s.panel.style.maxHeight = Math.max(0, window.innerHeight - top - 8) + "px";
}
const buttons = (s: Summary) => Array.from(s.panel.querySelectorAll<HTMLButtonElement>("button"));
function render() {
  const s = open;
  if (!s) return;
  if (!current(s)) return dismiss();
  const html = changes(s) + outputs() + agents() + sources(s) + environment();
  if (s.html === html) return;
  const focus = document.activeElement as HTMLElement;
  const index = buttons(s).findIndex(b => b === focus);
  const scroll = s.panel.scrollTop;
  s.html = html;
  s.panel.innerHTML = html;
  s.panel.scrollTop = scroll;
  if (index !== -1) {
    const all = buttons(s);
    const same = all.filter(b => b.dataset.to === focus.dataset.to && b.dataset.id === focus.dataset.id);
    const target = same.find(b => b.textContent === focus.textContent) ?? same[0] ?? all[index] ?? s.panel;
    target.focus({preventScroll: true});
    target.scrollIntoView({block:"nearest"});
  }
}
async function refreshChanges() {
  const s = open;
  if (!s || !current(s)) return;
  const request = ++s.changes;
  if (!activeProject() || missingWorktree()) {
    s.diff = null;
    render();
    return;
  }
  const result = await tryGet<Diff | null>(`/api/projects/${encodeURIComponent(state.projectId!)}/diff${q({worktree:state.worktree})}`, null);
  if (!current(s) || s.changes !== request) return;
  s.diff = result?.worktree === state.worktree && Array.isArray(result.files) ? result : null;
  render();
}
async function refreshSources() {
  const s = open;
  if (!s || !current(s)) return;
  const request = ++s.sources;
  const report = await readAccess();
  if (!current(s) || s.sources !== request) return;
  const normalize = (id: string) => id.replace(/^(?:claude|codex|antigravity|agy|local|ollama):/i, "");
  const matches = report && (!report.provider || !selectedProvider() || report.provider === selectedProvider())
    && (!report.model || !state.model || normalize(report.model) === normalize(state.model));
  s.access = matches ? report : null;
  render();
}
function refresh() {
  if (!open || !current(open)) return;
  void refreshChanges();
  void refreshSources();
  if (activeProject() || activeThread()) {
    void loadArtifacts();
    void loadWork();
  }
}
function openSummary(button: HTMLElement) {
  if (open) return dismiss(true);
  const panel = document.createElement("div");
  panel.id = "workspace-summary";
  panel.tabIndex = -1;
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-label", [name(), activeProject()?.name, activeThread()?.title].filter(Boolean).join(" · "));
  button.setAttribute("aria-expanded", "true");
  button.setAttribute("aria-controls", panel.id);
  const observer = new ResizeObserver(place);
  open = { button, panel, observer, key: scope(), changes: 0, sources: 0 };
  document.body.append(panel);
  observer.observe(button.parentElement!);
  render();
  place();
  panel.focus({preventScroll: true});
  refresh();
}

function navigate(button: HTMLElement, event: Event) {
  if (!open?.panel.contains(button) || !current(open)) return dismiss();
  const {to, id} = button.dataset;
  dismiss(true);
  switch (to) {
    case "project": return $("#project-btn")?.click();
    case "changes": return showPanel("changes");
    case "copies":
      showPanel("changes");
      requestAnimationFrame(() => {
        const chooser = $<HTMLDetailsElement>(".ch-folders");
        if (chooser) { chooser.open = true; chooser.querySelector("summary")?.focus(); }
      });
      return;
    case "create":
      if (canCreate()) return acts["board-new"](button, event);
      return;
    case "output":
    case "outputs": {
      const output = outputsHere().find(a => !id || a.id === id);
      if (!output || !artifactAvailability()) return;
      button.dataset.id = output.id;
      ox.filter = "all";
      void acts["open-art"](button, event);
      return showPanel("outputs");
    }
    case "work": return showPanel("work");
    case "decision":
      if (id && attention().some(t => t.id === id)) return openWorkItem(id);
      return;
    case "team": {
      const team = lastTeam();
      if (!team || team.id !== id) return;
      if (id.startsWith("run_fleet_")) return acts["fleet-run"](button, event);
      state.runExpanded[id] = true;
      emit("thread");
      const toggle = $(`[data-run-id="${CSS.escape(id)}"] .live-run-toggle`);
      if (!toggle?.getClientRects().length) return showPanel("work");
      toggle.focus({preventScroll: true});
      toggle.scrollIntoView({block: "center"});
      return;
    }
    case "sources":
      showPanel("context");
      requestAnimationFrame(() => $("[data-testid=context-connectors]")?.scrollIntoView({block: "nearest"}));
      return;
    case "manage":
      button.dataset.tab = "access";
      return acts["open-ext"](button, event);
    case "environment":
      button.dataset.sec = "workspace";
      return acts["open-set-sec"](button, event);
  }
}

export function initSummary() {
  acts["workspace-summary"] = openSummary;
  acts["summary-open"] = navigate;
  on("nav", () => dismiss());
  for (const event of ["projects", "threads", "thread", "work", "outputs", "composer", "native", "rp"]) on(event, render);
  on("changes", () => void refreshChanges());
  on("connector-access", () => void refreshSources());
  window.addEventListener("resize", place);
  window.addEventListener("focus", refresh);
  const outside = (event: Event) => {
    const node = event.target as Node;
    if (open && !open.button.contains(node) && !open.panel.contains(node)) dismiss();
  };
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("focusin", outside);
  document.addEventListener("keydown", e => {
    const s = open;
    if (!s || e.isComposing || e.altKey || e.metaKey || e.ctrlKey) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      dismiss(true);
      return;
    }
    const all = buttons(s);
    const index = all.findIndex(b => b === document.activeElement);
    if (e.key === "Tab") {
      if (e.shiftKey && index <= 0 || !e.shiftKey && index === all.length - 1) {
        e.preventDefault();
        dismiss(true);
      }
      return;
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    const next = e.key === "Home" ? 0 : e.key === "End" ? all.length - 1 :
      e.key === "ArrowDown" ? (index + 1) % all.length : (index <= 0 ? all.length : index) - 1;
    all[next]?.focus();
  }, true);
}
