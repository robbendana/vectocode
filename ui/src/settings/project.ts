import { esc, icon, fmtTokens } from "../dom";
import { brandIcon } from "../brand-icons";
import { state, emit, toast } from "../state";
import { post, tryGet, q, ApiError } from "../api";
import { selectProject } from "../data";
import { acts } from "../actions";
import { openAddProject } from "../overlays";
import { PARITY_SETTINGS, type SettingDef } from "../generated/parity";
import { sdata, readKey } from "../settings-store";
import type { Scope, Worktree } from "../types";
import { settingsState, resolveTargetProject, nameOf, rerenderSettings } from "./shared";

interface ProjectSettingsBundle {
  projectId: string;
  loading: boolean;
  worktrees: Worktree[];
  rules: { source: string; scope: string; content: string }[];
  skills: { name: string; scope: string; description: string; instructions?: string; content?: string }[];
  mcpGlobal: Record<string, any>;
  mcpProject: Record<string, any>;
  layers: { global: Record<string, unknown>; project: Record<string, unknown>; local: Record<string, unknown> } | null;
}

let projBundle: ProjectSettingsBundle | null = null;
let projBundleEpoch = 0;

export async function loadProjectSettingsBundle(projectId: string): Promise<void> {
  const epoch = ++projBundleEpoch;
  projBundle = {
    projectId,
    loading: true,
    worktrees: projectId === state.projectId ? state.worktrees : [],
    rules: [],
    skills: [],
    mcpGlobal: {},
    mcpProject: {},
    layers: projectId === state.projectId ? sdata.layers : null,
  };
  rerenderSettings();
  const [wtRes, rulesRes, skillsRes, mcpRes, setRes] = await Promise.all([
    tryGet<{ worktrees?: Worktree[] }>(`/api/projects/${encodeURIComponent(projectId)}/worktrees`, {}),
    tryGet<{ rules?: { source: string; scope: string; content: string }[] }>(`/api/extensions/rules${q({ project_id: projectId })}`, {}),
    tryGet<{ skills?: { name: string; scope: string; description: string; instructions?: string; content?: string }[] }>(`/api/extensions/skills${q({ project_id: projectId })}`, {}),
    tryGet<{ global?: { mcpServers?: Record<string, any> }; project?: { mcpServers?: Record<string, any> } }>(`/api/extensions/mcp${q({ project_id: projectId })}`, {}),
    tryGet<{ layers?: { global: Record<string, unknown>; project: Record<string, unknown>; local: Record<string, unknown> } }>(`/api/settings${q({ project_id: projectId })}`, {}),
  ]);
  if (epoch !== projBundleEpoch) return;
  projBundle = {
    projectId,
    loading: false,
    worktrees: Array.isArray(wtRes?.worktrees) ? wtRes.worktrees : [],
    rules: Array.isArray(rulesRes?.rules) ? rulesRes.rules : [],
    skills: Array.isArray(skillsRes?.skills) ? skillsRes.skills : [],
    mcpGlobal: mcpRes?.global?.mcpServers ?? {},
    mcpProject: mcpRes?.project?.mcpServers ?? {},
    layers: setRes?.layers ?? (projectId === state.projectId ? sdata.layers : null),
  };
  rerenderSettings();
}

export function openProjectSettings(projectId?: string): void {
  const targetId = projectId || state.projectId || state.projects.find((p) => !p.archived)?.id || null;
  if (!targetId || !state.projects.some((p) => p.id === targetId)) {
    toast("Choose a project folder first to open Project Settings.", true);
    return;
  }
  settingsState.projectSettingsId = targetId;
  state.settingsSection = "project";
  state.settingsScope = "project";
  state.view = "settings";
  document.body.classList.remove("m-sb");
  emit("nav");
  void loadProjectSettingsBundle(targetId);
}

function estimateTokens(text: string): number {
  const len = (text || "").trim().length;
  return len ? Math.max(1, Math.ceil(len / 4)) : 0;
}

function formatOverrideValue(v: unknown): string {
  if (typeof v === "boolean") return v ? "On" : "Off";
  if (Array.isArray(v)) return v.length ? v.map((x) => (typeof x === "string" ? x : x?.command ?? "")).join(", ") : "Empty list";
  if (v && typeof v === "object") {
    const keys = Object.keys(v as object);
    return keys.length ? `${keys.length} ${keys.length === 1 ? "entry" : "entries"} (${keys.slice(0, 3).join(", ")})` : "Empty";
  }
  return String(v ?? "");
}

export function projectSettingsHtml(): string {
  const proj = resolveTargetProject();
  if (!proj) {
    return `<div class="hline-card"><div class="hrow"><div class="txt"><div class="t">No project selected</div><div class="s">Open a project folder to view its folders, customizations, and overrides.</div></div><div class="ctl"><button type="button" class="btn-cta btn-sm" data-act="proj-add-folder">+ Add Folder</button></div></div></div>`;
  }
  const bundle = projBundle?.projectId === proj.id ? projBundle : null;
  const extraWorktrees = (bundle?.worktrees ?? []).filter((w) => !w.isMain && w.name !== "main");

  const rulesList = bundle?.rules ?? [];
  const rulesTokens = rulesList.reduce((sum, r) => sum + estimateTokens(r.content), 0);

  const skillsList = bundle?.skills ?? [];
  const skillsTokens = skillsList.reduce((sum, sk) => sum + estimateTokens(`${sk.name} ${sk.description} ${sk.instructions ?? sk.content ?? ""}`), 0);

  const projectMcpNames = Object.keys(bundle?.mcpProject ?? {});
  const globalMcpNames = Object.keys(bundle?.mcpGlobal ?? {});
  const mcpAll = [
    ...projectMcpNames.map((name) => ({ name, scope: "This project" })),
    ...globalMcpNames.filter((n) => !projectMcpNames.includes(n)).map((name) => ({ name, scope: "All projects" })),
  ];
  const mcpTokens = mcpAll.length * 320;
  const totalTokens = rulesTokens + skillsTokens + mcpTokens;

  const layers = bundle?.layers ?? (proj.id === state.projectId ? sdata.layers : null);
  const overrides: { def: SettingDef; scope: Scope; value: unknown }[] = [];
  if (layers) {
    for (const sc of ["project", "local"] as const) {
      for (const d of PARITY_SETTINGS) {
        const val = readKey(layers[sc], d.key);
        if (val === undefined || val === null) continue;
        if (Array.isArray(val) && !val.length) continue;
        if (typeof val === "object" && !Array.isArray(val) && !Object.keys(val as object).length) continue;
        overrides.push({ def: d, scope: sc, value: val });
      }
    }
  }

  return `<div data-testid="project-settings" data-project-id="${esc(proj.id)}">
    <div class="setting-group">
      <div class="set-block-heading">
        <h3>Project folders</h3>
        <button type="button" class="btn-sec btn-sm" data-act="proj-add-folder">${icon("plus", 14)} Add Folder</button>
      </div>
      <div class="proj-folder-row">
        <div class="proj-folder-id">
          ${icon("folder", 18)}
          <div style="min-width:0">
            <strong>${esc(proj.name)}</strong>
            <div class="proj-folder-path">${esc(proj.path || "Local folder")} · ${esc(proj.defaultBranch || "main")}</div>
          </div>
        </div>
        <button type="button" class="btn-sec btn-sm" data-act="proj-reveal-folder" data-project-id="${esc(proj.id)}">${icon("external", 13)} Show in File Explorer</button>
      </div>
      ${extraWorktrees.map((w) => `<div class="proj-folder-row">
        <div class="proj-folder-id">
          ${icon("branch", 17)}
          <div style="min-width:0">
            <strong>${esc(w.name)}</strong>
            <div class="proj-folder-path">${esc(w.path || w.branch)}</div>
          </div>
        </div>
        <button type="button" class="btn-sec btn-sm" data-act="proj-reveal-folder" data-project-id="${esc(proj.id)}" data-worktree="${esc(w.name)}">${icon("external", 13)} Show in File Explorer</button>
      </div>`).join("")}
    </div>

    <div class="setting-group">
      <div class="proj-budget-head">
        <h3>Customizations &amp; token budget</h3>
        <span class="proj-budget-total">${bundle?.loading ? "Measuring..." : `~${fmtTokens(totalTokens)} tokens estimated`}</span>
      </div>
      <details class="adv-fold proj-budget-fold">
        <summary>
          <span class="proj-budget-label">${icon("edit", 16)} Rules</span>
          <span class="proj-budget-meta">${rulesList.length} ${rulesList.length === 1 ? "file" : "files"} · ~${fmtTokens(rulesTokens)} tokens ${icon("chev", 12)}</span>
        </summary>
        <div class="proj-budget-body">
          ${rulesList.length ? rulesList.map((r) => `<div class="proj-budget-item">
            <span class="proj-budget-item-l"><span class="mono">${esc(r.source)}</span></span>
            <span>${esc(r.scope === "project" ? "This project" : "All projects")} · ~${fmtTokens(estimateTokens(r.content))} tokens</span>
          </div>`).join("") : '<span class="s">No rule files (AGENTS.md) found for this project yet.</span>'}
          <div class="btn-row" style="margin-top:4px"><button type="button" class="btn-ghost btn-sm" data-act="open-ext" data-tab="rules">Edit rules ${icon("arrowr", 13)}</button></div>
        </div>
      </details>

      <details class="adv-fold proj-budget-fold">
        <summary>
          <span class="proj-budget-label">${icon("book", 16)} Skills &amp; Playbooks</span>
          <span class="proj-budget-meta">${skillsList.length} loaded · ~${fmtTokens(skillsTokens)} tokens ${icon("chev", 12)}</span>
        </summary>
        <div class="proj-budget-body">
          ${skillsList.length ? skillsList.map((sk) => `<div class="proj-budget-item">
            <span class="proj-budget-item-l"><span>${esc(sk.name)}</span></span>
            <span>${esc(sk.scope === "project" ? "This project" : "All projects")} · ~${fmtTokens(estimateTokens(`${sk.name} ${sk.description} ${sk.instructions ?? sk.content ?? ""}`))} tokens</span>
          </div>`).join("") : '<span class="s">No playbooks loaded for this project yet.</span>'}
          <div class="btn-row" style="margin-top:4px"><button type="button" class="btn-ghost btn-sm" data-act="open-ext" data-tab="skills">Manage playbooks ${icon("arrowr", 13)}</button></div>
        </div>
      </details>

      <details class="adv-fold proj-budget-fold">
        <summary>
          <span class="proj-budget-label">${icon("plug", 16)} Project MCP Tools</span>
          <span class="proj-budget-meta">${mcpAll.length} ${mcpAll.length === 1 ? "server" : "servers"} · ~${fmtTokens(mcpTokens)} tokens ${icon("chev", 12)}</span>
        </summary>
        <div class="proj-budget-body">
          ${mcpAll.length ? mcpAll.map((m) => `<div class="proj-budget-item">
            <span class="proj-budget-item-l">${brandIcon(m.name, 16)}<span class="mono">${esc(m.name)}</span></span>
            <span>${esc(m.scope)}</span>
          </div>`).join("") : '<span class="s">No custom MCP tool servers added for this project yet.</span>'}
          <div class="btn-row" style="margin-top:4px"><button type="button" class="btn-ghost btn-sm" data-act="sec-jump" data-sec="connectors">Manage connections &amp; tools ${icon("arrowr", 13)}</button></div>
        </div>
      </details>
    </div>

    <div class="setting-group">
      <div class="set-block-heading">
        <h3>Project-scoped overrides</h3>
        <div class="btn-row">
          <button type="button" class="btn-sec btn-sm" data-act="proj-edit-scope" data-sec="general" data-project-id="${esc(proj.id)}">Edit model &amp; defaults</button>
          <button type="button" class="btn-sec btn-sm" data-act="proj-edit-scope" data-sec="shield" data-project-id="${esc(proj.id)}">Edit safety &amp; worktrees</button>
        </div>
      </div>
      ${overrides.length ? overrides.map((ov) => `<div class="proj-override-row">
        <div style="min-width:0;flex:1">
          <div><strong>${esc(nameOf(ov.def))}</strong> <span class="prec ${esc(ov.scope)}">${esc(ov.scope === "project" ? "This project" : "This PC")}</span></div>
          <div class="proj-override-val">${esc(formatOverrideValue(ov.value))}</div>
        </div>
        ${proj.id === state.projectId ? `<button type="button" class="btn-ghost btn-sm" data-act="reset-setting" data-sv="${esc(ov.def.key)}" data-scope="${esc(ov.scope)}">Use default</button>` : ""}
      </div>`).join("") : '<div class="proj-override-row"><span class="s">This project currently inherits all global Settings defaults. Use the buttons above to customize overrides just for this project.</span></div>'}
    </div>
  </div>`;
}

export function registerProjectActions(): void {
  acts["open-project-settings"] = (b) => {
    openProjectSettings(b.dataset.projectId || b.dataset.id);
  };
  acts["proj-add-folder"] = () => openAddProject();
  acts["proj-reveal-folder"] = async (b) => {
    const pid = b.dataset.projectId || resolveTargetProject()?.id;
    if (!pid) return;
    const worktree = b.dataset.worktree || undefined;
    try {
      await post("/api/system/reveal-folder", { projectId: pid, ...(worktree ? { worktree } : {}) });
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Opening File Explorer needs the local engine." : (e as Error).message, true);
    }
  };
  acts["proj-edit-scope"] = async (b) => {
    const sec = b.dataset.sec || "general";
    const pid = b.dataset.projectId;
    if (pid && pid !== state.projectId) await selectProject(pid);
    state.settingsScope = "project";
    state.settingsSection = sec;
    rerenderSettings();
  };
}
