import { spokenField } from "./field-mic";
import { brandIcon, matchBrandKey } from "./brand-icons";
interface Rule { mode: "off" | "selected" | "all" | "inherit"; models: string[] }
export interface ConnectorEntry {
  id: string; name: string; kind: "custom" | "inherited" | "builtin" | "plugin";
  source: string; state: "allowed" | "blocked" | "unavailable" | "configured"; detail: string;
  owner?: string | null; sourceEnabled?: boolean; fingerprint?: string;
  globalRule?: Rule | null; projectRule?: Rule | null; effectiveScope?: string;
  compatibleProviders?: string[]; transport?: string;
}
export interface ConnectorReport { provider: string; model: string; entries: ConnectorEntry[]; warnings?: string[] }

import { get, post, put, del, q } from "./api";
import { acts } from "./actions";
import { esc, icon } from "./dom";
import { state, on, emit, toast, activeProject, activeThread } from "./state";
import { saveSetting } from "./settings-store";
import { confirmBox } from "./overlays";
import "./connector-access.css";

type Scope = "global" | "project";
const labels: Record<string, string> = { claude: "Claude Code", codex: "Codex", agy: "Antigravity", local: "Local" };
const states: Record<ConnectorEntry["state"], string> = {
  allowed: "Active",
  blocked: "Paused",
  unavailable: "Needs setup",
  configured: "Ready in CLI",
};
const stateDot: Record<ConnectorEntry["state"], string> = {
  allowed: "green",
  blocked: "dim",
  unavailable: "amber",
  configured: "blue",
};
const normalModel = (value: string) => value.replace(/^(?:claude|codex|antigravity|agy|local|ollama):/i, "");
const byId = (id: string) => report?.entries.find((e) => e.id === id);
let report: ConnectorReport | null = null;
let opened = "", openedFingerprint = "", query = "", preview = "", unavailable = "", busy = false;
let version = 0, scope: Scope = "global";
let project: string | null | undefined;
let chat = "";
let draft: Rule = { mode: "inherit", models: [] };
let create: { name: string; command: string; args: string; url: string; transport: "command" | "http"; scope: Scope } | null = null;

function plainSource(e: ConnectorEntry): string {
  const src = (e.source || "").trim();
  const low = src.toLowerCase();
  if (e.kind === "builtin") return "Built into VectoCode";
  if (e.owner === "agy" || low.includes("antigravity")) return "Signed in via Antigravity CLI";
  if (e.owner === "claude" || low.includes("claude")) return "Configured in Claude Code CLI";
  if (e.owner === "codex" || low.includes("codex")) return "Configured in Codex CLI";
  if (src) return src;
  return "Added in VectoCode";
}

function plainTransport(t?: string): string {
  const raw = (t || "").trim();
  const low = raw.toLowerCase();
  if (!low) return "";
  if (low.includes("http") || low.includes("sse") || low.includes("web")) return "Web server";
  if (low.includes("stdio") || low.includes("command") || low.includes("local")) return "Local tool";
  return raw;
}

function context() {
  const current = JSON.stringify([state.threadId, state.model]);
  if (project === state.projectId && chat === current) return;
  project = state.projectId;
  chat = current;
  ++version;
  report = null;
  opened = query = preview = unavailable = "";
  create = null;
  draft = { mode: "inherit", models: [] };
  scope = project ? "project" : "global";
}
function choices() {
  const targets = new Map<string, string>();
  for (const p of state.providers) {
    for (const item of p.modelItems?.length ? p.modelItems : p.models.map((id) => ({ id, label: id }))) {
      targets.set(p.id + ":" + normalModel(item.id), (labels[p.id] ?? p.name) + " · " + item.label);
    }
  }
  if (report?.model) {
    const id = report.provider + ":" + normalModel(report.model);
    if (!targets.has(id)) targets.set(id, (labels[report.provider] ?? report.provider) + " · " + normalModel(report.model));
  }
  if (opened) for (const model of draft.models) if (!targets.has(model)) targets.set(model, model + " · previously selected");
  return targets;
}
const selected = (a: string, b: string) => (a === b ? "selected" : "");
const disabled = () => (busy ? "disabled" : "");
const projectLabel = () => activeProject()?.name || "This project";
const scopeField = (id: string, value: Scope, projectOnly = false) => `<label>Applies to
  <select class="field" id="${id}" ${disabled()}>
    ${projectOnly ? "" : `<option value="global" ${selected(value, "global")}>All projects</option>`}
    ${project ? `<option value="project" ${selected(value, "project")}>${esc(projectLabel())} only</option>` : ""}
  </select></label>`;

function openRule(entry: ConnectorEntry) {
  create = null;
  opened = entry.id;
  openedFingerprint = entry.fingerprint ?? "";
  scope = entry.id.startsWith("project:") ? "project" : entry.projectRule && project ? "project" : entry.globalRule ? "global" : project ? "project" : "global";
  readRule(entry);
}
function readRule(entry: ConnectorEntry) {
  const rule = scope === "project" ? entry.projectRule : entry.globalRule;
  draft = rule ? { mode: rule.mode, models: [...rule.models] } : { mode: "inherit", models: [] };
}

function editor(entry: ConnectorEntry) {
  if (entry.kind === "plugin") return `<div class="access-editor">Manage this tool in ${esc(entry.source)}. It stays paired with its CLI plugin.</div>`;
  const options = entry.compatibleProviders ?? [];
  const modelRows = [...choices()].filter(([id]) => options.includes(id.split(":")[0]) || draft.models.includes(id));
  const supported = options.map((p) => labels[p] ?? p).join(", ");
  const source = entry.owner ? labels[entry.owner] ?? entry.owner : "";
  const inherited = scope === "project" && entry.globalRule;
  const isProject = entry.id.startsWith("project:");
  const effective = entry.effectiveScope === "project" ? projectLabel() : entry.effectiveScope === "global" ? "All projects" : entry.owner ? "Following CLI setup" : "Paused by default";
  const needsSource = entry.owner && !entry.sourceEnabled;
  return `<div class="access-editor">
    <p>${esc(entry.detail)} ${esc(plainTransport(entry.transport))} · ${esc(effective)}</p>
    ${needsSource ? `<div class="access-warning">Sharing from ${esc(source)} is currently off. Turning it on lets approved models use tools from ${esc(source)}.
      <button type="button" class="btn-sec btn-sm" data-act="access-reuse" ${disabled()}>Turn on sharing ${project ? "for this project" : "for all projects"}</button></div>` : ""}
    <div class="access-fields">${scopeField("access-scope", scope, isProject)}
      <label>Model access<select class="field" id="access-rule" ${disabled()}>
        <option value="inherit" ${selected(draft.mode, "inherit")}>${inherited ? "Use all-projects rule" : entry.owner ? "Follow CLI default" : "Use default (paused)"}</option>
        <option value="off" ${selected(draft.mode, "off")}>Paused</option>
        <option value="selected" ${selected(draft.mode, "selected")} ${options.length ? "" : "disabled"}>Selected models</option>
        <option value="all" ${selected(draft.mode, "all")} ${options.length ? "" : "disabled"}>All supported models</option>
      </select></label>
    </div>
    ${draft.mode === "selected" ? `<fieldset class="access-targets"><legend>Choose which models can use this tool</legend>
      ${modelRows.map(([id, label]) => `<label><input type="checkbox" data-access-model="${esc(id)}" ${draft.models.includes(id) ? "checked" : ""} ${disabled()}>${esc(label)}</label>`).join("") || "<p>Sign in to a supported AI provider to pick models.</p>"}
    </fieldset>` : ""}
    ${draft.mode === "all" ? `<p>Includes current and future models on ${esc(supported)}. Takes effect on the next run.</p>` : ""}
    ${entry.kind === "builtin" ? "<p>Includes built-in browser, screen snapshot, and saved-login helpers. Screen actions still ask before running.</p>" : ""}
    ${entry.kind === "custom" ? "<p>Local commands run with your computer's permissions. Only enable tools you trust.</p>" : ""}
    ${entry.owner ? "<p>Your CLI sign-in stays in its original app. VectoCode never copies subscription tokens.</p>" : ""}
    <div class="btn-row">
      ${entry.kind === "custom" ? `<button type="button" class="btn-ghost btn-sm btn-danger" data-act="access-remove" ${disabled()}>Remove server</button>` : ""}
      <button type="button" class="btn-ghost btn-sm" data-act="access-open" data-id="">Cancel</button>
      <button type="button" class="btn-cta btn-sm" data-act="access-save" ${disabled()}>Save access</button>
    </div>
  </div>`;
}

function addForm() {
  if (!create) return "";
  return `<div class="access-editor access-new">
    <div class="access-fields"><label>Server name<input class="field" id="access-name" value="${esc(create.name)}" placeholder="Blender"></label>
    ${scopeField("access-new-scope", create.scope)}</div>
    <label>Connection<select class="field" id="access-type">
      <option value="command" ${selected(create.transport, "command")}>Local command</option><option value="http" ${selected(create.transport, "http")}>Web server (HTTP)</option>
    </select></label>
    ${create.transport === "command" ? `<div class="access-fields"><label>Program<input class="field" id="access-command" value="${esc(create.command)}" placeholder="uvx"></label>
      ${spokenField("Arguments · one per line", `<textarea class="field" rows="2" id="access-args" placeholder="blender-mcp">${esc(create.args)}</textarea>`, { id: "access-args", local: true })}</div>` :
      `<label>Web address<input class="field" id="access-url" type="url" value="${esc(create.url)}" placeholder="https://example.org/mcp"></label>`}
    <p>Add only trusted programs and web addresses. Keep private keys in Vault. New servers stay paused until you assign models.</p>
    <div class="btn-row"><button type="button" class="btn-ghost btn-sm" data-act="access-add">Cancel</button>
      <button type="button" class="btn-cta btn-sm" data-act="access-create" ${disabled()}>Save server</button></div>
  </div>`;
}

function rowMatches(e: ConnectorEntry) {
  return [e.name, e.source, plainSource(e), e.transport, e.detail, states[e.state]].join(" ").toLowerCase().includes(query.trim().toLowerCase());
}

export function connectorAccessHtml(): string {
  context();
  const entries = report?.entries ?? [];
  const target = preview || (report ? report.provider + ":" + normalModel(report.model) : "");
  const active = entries.filter((e) => e.state === "allowed").length;
  const current = report?.model ? normalModel(report.model) : "";
  const provider = state.providers.find((p) => p.id === report?.provider);
  const status = provider?.installed === false ? "This provider is not installed." : provider?.authenticated === false ? "This provider needs sign-in." : "";
  return `<div class="access-manager" id="access-manager" data-testid="connector-access">
    <div class="access-head"><div><h3>AI tool servers (MCP)</h3><p>Choose which models can use tools from Antigravity, Claude Code, Codex, and custom servers like Blender or Playwright.</p></div>
      <div class="btn-row"><button type="button" class="btn-sec btn-sm" data-act="access-refresh" ${disabled()} aria-label="Refresh AI tool servers">${icon("refresh", 13)}</button>
      <button type="button" class="btn-sec btn-sm" data-act="access-add" ${busy || !report || state.demo ? "disabled" : ""}>Add MCP server</button></div>
    </div>
    ${addForm()}
    ${unavailable ? `<div role="alert" class="access-warning">${esc(unavailable)}</div>` : ""}
    ${report ? `<div class="access-fields">
      <label>Find a tool<input type="search" id="access-search" class="field" placeholder="Search by name or source" autocomplete="off" spellcheck="false" value="${esc(query)}"></label>
      <label>Preview for model<select id="access-target" class="field" ${disabled()}>${[...choices()].map(([id, label]) => `<option value="${esc(id)}" ${selected(id, target)}>${esc(label)}</option>`).join("")}</select></label>
    </div>
    <p role="status">${active} active for ${esc(current)} · ${esc(status || "Plan mode runs without external tools.")}</p>
    ${(report.warnings ?? []).map((w) => `<p class="access-warning">${esc(w)}</p>`).join("")}
    <div class="access-list">${entries.map((e) => {
      const sub = [plainSource(e), plainTransport(e.transport)].filter(Boolean).join(" · ");
      return `<div class="access-item set-row" data-access-row="${esc(e.id)}" ${rowMatches(e) ? "" : "hidden"}>
      <button class="access-line" type="button" data-act="access-open" data-id="${esc(e.id)}" aria-expanded="${opened === e.id}" ${disabled()}>
        ${brandIcon(matchBrandKey(e.name) ? e.name : `${e.id} ${e.name} ${e.source}`, 20, e.kind === "builtin" ? "monitor" : "plug")}
        <span class="access-line-txt"><strong>${esc(e.name)}</strong><small>${esc(sub)}</small></span>
        <span class="access-state" data-status="${e.state}"><span class="dot6 ${stateDot[e.state]}" aria-hidden="true"></span><span>${states[e.state]}</span></span>${icon("chevr", 13)}
      </button>
      ${opened === e.id ? editor(e) : ""}</div>`;
    }).join("")}</div>
    <p id="access-empty" role="status" ${entries.some(rowMatches) ? "hidden" : ""}>${entries.length ? "No matching tool servers. Clear the search to see all." : "No AI tool servers found yet. Add one above or turn on CLI Tool Sharing."}</p>` :
      unavailable ? "" : '<p role="status">Reading local tool server settings...</p>'}
  </div>`;
}

function render(focusId?: string) {
  const root = document.getElementById("access-manager");
  if (!root) return;
  const active = document.activeElement as HTMLElement | null;
  const id = focusId ?? (active && root.contains(active) ? active.id : "");
  root.outerHTML = connectorAccessHtml();
  if (id) document.getElementById(id)?.focus({ preventScroll: true });
}

async function reload() {
  context();
  const request = ++version, pid = project;
  const model = preview || state.model;
  const provider = preview ? preview.split(":")[0] : activeThread()?.model === model ? activeThread()?.provider : state.providers.find((p) => p.models.includes(model))?.id;
  try {
    const r = await get<ConnectorReport>("/api/extensions/access" + q({ project_id: pid, provider, model }));
    if (request !== version || pid !== state.projectId) return;
    if (!Array.isArray(r?.entries)) throw new Error("The engine does not support AI tool servers yet.");
    report = r; unavailable = "";
    if (opened && byId(opened)?.fingerprint !== openedFingerprint) {
      opened = "";
      unavailable = "This tool server changed. Open its updated details to review access.";
    }
  } catch (e) {
    if (request !== version || pid !== state.projectId) return;
    report = null;
    unavailable = state.demo ? "AI tool servers require the local engine." : (e as Error).message;
  }
  render();
}

async function save(operation: () => Promise<string | void>) {
  if (busy) return;
  busy = true;
  const pid = project;
  render();
  try {
    const next = await operation();
    if (pid !== state.projectId) return;
    create = null; opened = "";
    if (next) emit("connector-definitions");
    emit("connector-access");
    await reload();
    if (pid !== state.projectId) return;
    if (next) {
      const entry = byId(next);
      if (entry) { query = ""; openRule(entry); }
      toast("Server added. Choose which models can use it.");
    } else { toast("Tool access saved for future runs."); }
  } catch (e) { if (pid === state.projectId) toast((e as Error).message, true); }
  finally { busy = false; render(); }
}

export function initConnectorAccess(): void {
  on("nav", () => {
    context();
    if (state.view === "settings" || state.view === "extensions") void reload();
    else {
      ++version;
      create = null; report = null;
      opened = query = preview = unavailable = "";
    }
  });
  on("settings", () => { if (state.view === "settings" || state.view === "extensions") { emit("connector-access"); void reload(); } });
  on("connector-config", () => { emit("connector-access"); void reload(); });
  acts["access-refresh"] = () => reload();
  acts["access-open"] = (b) => {
    const entry = byId(b.dataset.id ?? "");
    if (entry && entry.id !== opened) openRule(entry);
    else opened = "";
    render();
    const selectedEl = document.querySelector<HTMLElement>(`[data-act="access-open"][data-id="${CSS.escape(entry?.id ?? "")}"]`);
    selectedEl?.focus({ preventScroll: true });
  };
  acts["access-add"] = () => {
    if (busy || state.demo || !report) return;
    create = create ? null : { name: "", command: "", args: "", url: "", transport: "command", scope: project ? "project" : "global" };
    opened = ""; render("access-name");
  };
  acts["access-create"] = async () => {
    const f = create;
    if (!f || busy) return;
    if (!f.name.trim() || !(f.transport === "http" ? f.url : f.command).trim()) { toast("Enter a name and a program or web address.", true); return; }
    const config = f.transport === "http" ? { url: f.url.trim(), type: "http" } : { command: f.command.trim(), args: f.args.split("\n").map((arg) => arg.trim()).filter(Boolean) };
    await save(async () => (await post<{ id: string }>("/api/extensions/access/custom", { projectId: project, scope: f.scope, name: f.name.trim(), config })).id);
  };
  acts["access-save"] = async () => {
    const entry = byId(opened); if (!entry || busy) return;
    if (draft.mode === "selected" && !draft.models.length) { toast("Select at least one model.", true); return; }
    const body = { id: entry.id, scope, projectId: project, fingerprint: entry.fingerprint, mode: draft.mode, models: draft.mode === "selected" ? draft.models : [] };
    await save(async () => { await put("/api/extensions/access", body); });
  };
  acts["access-remove"] = async () => {
    const entry = byId(opened); const pid = project;
    if (!entry || entry.kind !== "custom" || busy) return;
    if (!await confirmBox("Remove MCP server?", `Remove ${entry.name} from ${entry.source} and forget its model assignments?`, "Remove")) return;
    if (pid !== state.projectId) return;
    await save(async () => {
      await del("/api/extensions/access/custom" + q({ id: entry.id, project_id: pid, fingerprint: entry.fingerprint }));
      emit("connector-definitions");
    });
  };
  acts["access-reuse"] = async () => {
    const e = byId(opened); const pid = project;
    if (!e?.owner || busy) return;
    if (!await confirmBox("Turn on CLI tool sharing?", `Allow tools from ${labels[e.owner]} for ${pid ? projectLabel() : "all projects"}? Review model rules after turning on.`, "Turn on")) return;
    if (pid === state.projectId) await saveSetting(pid ? "project" : "global", "cliInheritance." + e.owner, true);
  };
  document.addEventListener("input", (event) => {
    const el = event.target as HTMLInputElement;
    if (el.id === "access-search") {
      query = el.value;
      const entries = report?.entries ?? [];
      document.querySelectorAll<HTMLElement>("[data-access-row]").forEach((r) => {
        const item = byId(r.dataset.accessRow!);
        r.hidden = !item || !rowMatches(item);
      });
      const empty = document.getElementById("access-empty"); if (empty) empty.hidden = entries.some(rowMatches);
    } else if (create) {
      if (el.id === "access-name") create.name = el.value;
      if (el.id === "access-command") create.command = el.value;
      if (el.id === "access-args") create.args = el.value;
      if (el.id === "access-url") create.url = el.value;
    }
  });
  document.addEventListener("change", (event) => {
    const el = event.target as HTMLInputElement;
    const entry = byId(opened);
    if (el.id === "access-target") { preview = el.value; void reload(); }
    if (el.id === "access-rule") { draft.mode = el.value as Rule["mode"]; render(el.id); }
    if (el.id === "access-scope" && entry) { scope = el.value as Scope; readRule(entry); render(el.id); }
    if (el.id === "access-new-scope" && create) create.scope = el.value as Scope;
    if (el.id === "access-type" && create) { create.transport = el.value as "http" | "command"; render(el.id); }
    const model = el.dataset?.accessModel;
    if (model) draft.models = el.checked ? [...new Set([...draft.models, model])] : draft.models.filter((id) => id !== model);
  });
}
