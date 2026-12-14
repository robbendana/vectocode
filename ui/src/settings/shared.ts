import { spokenField } from "../field-mic";
import { esc, icon } from "../dom";
import { brandIcon } from "../brand-icons";
import { state, toast, activeProject, activeThread } from "../state";
import { acts } from "../actions";
import { PARITY_SETTINGS, type SettingDef } from "../generated/parity";
import {
  effectiveOf, layerValue, saveSetting, resetSetting, scopeAllowed,
} from "../settings-store";
import type { Scope, Provider, Quota, LocalEndpoint, SysInfo } from "../types";
import { modeLabel } from "../modes";

export interface Sec { id: string; group: string; title: string; blurb: string; ui: string[] }

export const SECTIONS: Sec[] = [
  { id: "general", group: "Core", title: "General", blurb: "Defaults for new chats and archived conversations.", ui: ["general"] },
  { id: "appearance", group: "Core", title: "Appearance", blurb: "Preview your theme, colors, and type before applying them on this computer.", ui: ["appearance"] },
  { id: "voice", group: "Core", title: "Voice", blurb: "Choose how you talk with VectoCode.", ui: [] },
  { id: "providers", group: "Connections", title: "AI Plans & Usage", blurb: "Connected AI plans, usage allowances, and local models.", ui: ["providers"] },
  { id: "connectors", group: "Connections", title: "Connections & Tools", blurb: "Connected apps, AI tool servers, and CLI tool sharing.", ui: ["extensions"] },
  { id: "github", group: "Connections", title: "GitHub", blurb: "Link repositories, sync branches, and open review requests safely.", ui: [] },
  { id: "shield", group: "Workspace & Safety", title: "Safety & Worktrees", blurb: "Approval defaults, safe copies, Git credits, and lifecycle scripts.", ui: ["shield", "git", "worktrees", "hooks"] },
  { id: "vault", group: "Workspace & Safety", title: "Vault & Passwords", blurb: "Saved website logins and sealed API keys stored safely on this computer.", ui: [] },
  { id: "workspace", group: "Workspace & Safety", title: "Workspace & System", blurb: "Project files, built-in browser, chat memory, and system tools.", ui: ["workspace", "environment", "schedules", "browser", "context"] },
];

export const GROUPS = ["Core", "Connections", "Workspace & Safety"];

export const SECTION_ICONS: Record<string, string> = {
  general: "gear",
  appearance: "theme",
  voice: "wave",
  providers: "chart",
  connectors: "plug",
  github: "github",
  shield: "shield",
  vault: "lock",
  workspace: "folder",
  project: "layers",
};

export const LEGACY_SEC: Record<string, string> = {
  extensions: "connectors",
  git: "shield",
  worktrees: "shield",
  hooks: "shield",
  browser: "workspace",
  context: "workspace",
  environment: "workspace",
  schedules: "workspace",
  companion: "workspace",
  parity: "workspace",
};

export const SCOPED_SECTIONS = new Set(SECTIONS.filter((section) => PARITY_SETTINGS.some(
  (d) => section.ui.includes(d.uiSection) && d.scopes.includes("project"),
)).map((s) => s.id));

export type ConnSubTab = "apps" | "mcp" | "cli";

export const settingsState = {
  connSubTab: "apps" as ConnSubTab,
  pendingFoldId: "",
  projectSettingsId: null as string | null,
  providers: [] as Provider[],
  quota: null as Quota | null,
  endpoints: [] as LocalEndpoint[],
  sys: null as SysInfo | null,
  doctor: null as any,
  hookOut: {} as Record<string, string>,
  searchQ: "",
  customModelMode: null as boolean | null,
  usagePeriod: "lastDay" as "lastDay" | "all",
};

let rerenderCallback: () => void = () => {};
export function registerRerender(fn: () => void): void { rerenderCallback = fn; }
export function rerenderSettings(): void { rerenderCallback(); }

export function resolveTargetProject() {
  const id = settingsState.projectSettingsId ?? state.projectId;
  if (!id) return undefined;
  return state.projects.find((p) => p.id === id);
}

export const activeSec = (): string => {
  if (state.settingsSection === "project" && resolveTargetProject()) return "project";
  const s = LEGACY_SEC[state.settingsSection] ?? state.settingsSection;
  return SECTIONS.some((x) => x.id === s) ? s : "general";
};

export function applyLegacyFocusHint(rawSection: string): void {
  if (rawSection === "extensions") settingsState.connSubTab = "cli";
  else if (rawSection === "hooks") settingsState.pendingFoldId = "hooks";
  else if (rawSection === "companion") settingsState.pendingFoldId = "companion";
  else if (rawSection === "parity") settingsState.pendingFoldId = "parity";
}

// The requested scope remains selected even on rows that cannot use it.
// Never widen a project or computer-only edit to all projects.
export const scope = (): Scope => (state.projectId ? state.settingsScope : "global");
export const scopeFor = (_d: SettingDef): Scope => scope();
export const scopeHint = (d: SettingDef): string => (scopeAllowed(d, scope()) ? ""
  : `<span class="prec">${d.scopes.includes("project") ? "Choose this project or all projects" : "All projects only"}</span>`);
export const defs = (ui: string[]) => PARITY_SETTINGS.filter((s) => ui.includes(s.uiSection));
export const settingsContext = () => JSON.stringify([state.projectId, state.worktree, scope(), settingsState.projectSettingsId]);

const title = (k: string) => k
  .replace(/^(hooks|permissions|sandbox|browser|autoCompact|gitAttribution|cliInheritance)\./, "")
  .replace(/([A-Z])/g, " $1")
  .replace(/^./, (c) => c.toUpperCase());

export const NICE: Record<string, string> = {
  model: "Default AI model",
  effort: "Reasoning effort",
  runSendMode: "While a model is working",
  shieldMode: "Safety level",
  "permissions.allow": "Always allow",
  "permissions.ask": "Always ask first",
  "permissions.deny": "Always block",
  "sandbox.enabled": "Keep tools inside the project folder",
  "sandbox.allowWrite": "Extra writable folders",
  "sandbox.allowedDomains": "Allowed tool websites",
  nonWorkspaceFileAccess: "Files outside this project",
  internetAccess: "Internet access",
  "browser.allowlist": "Allowed websites for built-in browser",
  "browser.downloadsPath": "Downloads folder",
  "browser.linkHandling": "When clicking a link",
  "browser.saveHistory": "Save browser history",
  env: "Environment variables",
  worktreeInclude: "Copy local files into new worktrees",
  sharedCachePaths: "Shared cache folders",
  "hooks.WorktreeCreate": "When a new worktree is created",
  "hooks.WorktreeRemove": "Before a worktree is removed",
  "hooks.Setup": "Project setup command",
  "hooks.SessionStart": "When a new chat starts",
  "hooks.PreToolUse": "Before running a tool",
  "hooks.PostToolUse": "After running a tool",
  "hooks.PreInvocation": "Before asking the AI",
  "hooks.PostInvocation": "After the AI replies",
  "hooks.Stop": "When a task finishes",
  "hooks.CwdChanged": "When switching folders",
  "hooks.disableAllHooks": "Pause all lifecycle scripts",
  "autoCompact.enabled": "Auto-summarize long chats",
  "autoCompact.windowPercent": "Summarize when chat reaches (%)",
  "autoCompact.windowTokens": "Custom chat size limit (optional)",
  "gitAttribution.enabled": "Credit VectoCode in review requests",
  "gitAttribution.commitTrailer": "Commit credit line",
  "gitAttribution.prFooter": "Review request footer",
  respectGitignore: "Hide ignored project files",
  autoMemoryEnabled: "Automatic project memory",
  includeGitInstructions: "Include safe Git guidance",
  cleanupPeriodDays: "Preferred history retention (days)",
  workspaceDensity: "Layout spacing",
  keepAwake: "Keep this computer awake",
  runInBackground: "Keep running in the background",
  notifications: "Desktop notifications",
  statusLine: "Bottom bar layout",
  cronTz: "Schedule time zone",
  ramHeavyBuildCap: "Heavy tasks at once",
  "cliInheritance.claude": "Claude Code",
  "cliInheritance.agy": "Antigravity",
  "cliInheritance.codex": "Codex",
  "cliInheritance.strictMcpConfig": "Only load approved external tools",
  injectWorkbenchContext: "Share VectoCode map with models",
};

export const PLAIN_DESC: Record<string, string> = {
  model: "Choose a connected model or enter a custom ID.",
  effort: "Higher effort can take longer. Available levels depend on your model.",
  runSendMode: "Choose what Enter does while a reply is running. Press Alt+Enter anytime for the other option.",
  shieldMode: "Choose whether helpers ask first, handle routine edits, or run on their own.",
  "permissions.allow": "Specific tools or commands helpers can run without asking.",
  "permissions.ask": "Tools or commands that always wait for your OK.",
  "permissions.deny": "Tools or files helpers are never allowed to touch.",
  "sandbox.enabled": "Saved preference. Access still depends on the provider and Safety level.",
  "sandbox.allowWrite": "Save extra writable folders. This list grants no additional OS permission.",
  "sandbox.allowedDomains": "Saved preference for tools. Use the browser allowlist to control previews.",
  nonWorkspaceFileAccess: "Saved preference. Enforcement depends on the AI provider.",
  internetAccess: "Saved preference for outbound tool requests.",
  "browser.allowlist": "Websites the built-in browser can visit automatically.",
  "browser.downloadsPath": "Preferred download folder for built-in browser sessions.",
  "browser.linkHandling": "Choose where clicked links open by default.",
  "browser.saveHistory": "Keep a local history of pages visited in the built-in browser.",
  env: "Non-secret project settings passed to automated steps. Keep real keys in Vault.",
  worktreeInclude: "Bring selected local files into each new worktree. Keep private keys out of this list.",
  sharedCachePaths: "Large dependency folders shared across worktrees to save disk space.",
  "hooks.WorktreeCreate": "Runs once whenever a new worktree is created.",
  "hooks.WorktreeRemove": "Runs right before a worktree is cleaned up.",
  "hooks.Setup": "Runs after opening a new worktree or when you click Run setup now.",
  "hooks.SessionStart": "Save a chat-start command for manual testing using Run first command.",
  "hooks.PreToolUse": "Runs before a tool that requests review. Exit code 2 blocks the action.",
  "hooks.PostToolUse": "Runs after a tool that requests review. Plain commands match all tool names.",
  "hooks.PreInvocation": "Save a pre-request command for manual testing using Run first command.",
  "hooks.PostInvocation": "Save a post-reply command for manual testing using Run first command.",
  "hooks.Stop": "Save a completion check for manual testing using Run first command.",
  "hooks.CwdChanged": "Save a folder-change command for manual testing using Run first command.",
  "hooks.disableAllHooks": "Pause automatic scripts and setup. Manual test buttons still run.",
  "autoCompact.enabled": "Automatically summarizes older messages so long chats stay fast.",
  "autoCompact.windowPercent": "How full a chat gets before VectoCode summarizes earlier messages.",
  "autoCompact.windowTokens": "Optional fixed token limit that overrides the percentage above.",
  "gitAttribution.enabled": "Include a short VectoCode credit in review requests.",
  "gitAttribution.commitTrailer": "Saved credit line for commits when you add it manually.",
  "gitAttribution.prFooter": "Short footer added to pull request summaries.",
  respectGitignore: "Skip files listed in .gitignore when searching or mentioning project files.",
  autoMemoryEnabled: "Remember key project preferences across conversations.",
  includeGitInstructions: "Include safe Git worktree and checkpoint guidance for AI helpers.",
  cleanupPeriodDays: "Preferred retention window (at least 1 day). Nothing is deleted automatically.",
  workspaceDensity: "Choose a compact workspace or extra breathing room.",
  keepAwake: "Keep this computer awake while VectoCode is running.",
  runInBackground: "Keep VectoCode ready in the background when you close the window.",
  notifications: "Show a notification when work needs your OK or finishes.",
  statusLine: "Customize what appears along the bottom status bar.",
  cronTz: "Time zone used when running your scheduled routines.",
  ramHeavyBuildCap: "How many parallel builds or tests can run at once. Higher values use more memory.",
  "cliInheritance.claude": "Reuse MCP tool servers already set up in Claude Code.",
  "cliInheritance.agy": "Reuse plugins and tool servers already set up in Antigravity CLI.",
  "cliInheritance.codex": "Reuse MCP tool servers already set up in Codex CLI.",
  "cliInheritance.strictMcpConfig": "Claude Code always checks your approved tool server list. This stays on.",
  injectWorkbenchContext: "Gives coding and voice models a compact map of VectoCode’s panels, tools, and slash commands.",
};

const FALLBACK_ATLAS_DEF: SettingDef = {
  key: "injectWorkbenchContext",
  scopes: ["global", "project", "local"],
  type: "boolean",
  options: null,
  default: true,
  uiSection: "workspace",
  testId: "setting-injectWorkbenchContext",
  mergeStrategy: "override",
  description: "Gives coding and voice models a compact map of VectoCode’s panels, tools, and slash commands.",
};

export function settingDefFor(key: string): SettingDef | undefined {
  return PARITY_SETTINGS.find((s) => s.key === key)
    ?? (key === "injectWorkbenchContext" ? FALLBACK_ATLAS_DEF : undefined);
}

export const OPTION_LABELS: Record<string, Record<string, string>> = {
  effort: { low: "Light", medium: "Balanced", high: "Deep", max: "Maximum" },
  runSendMode: { steer: "Steer immediately", queue: "Queue for next turn" },
  nonWorkspaceFileAccess: { allow: "Allow", ask: "Ask me", deny: "Block" },
  internetAccess: { allow: "Allow", ask: "Ask me", deny: "Block" },
  "browser.linkHandling": { ask: "Ask me", internal: "Built-in browser", external: "Default browser", blocked: "Block" },
  workspaceDensity: { engineering: "Standard", focus: "Calm & roomy" },
};

const CHIP_ARRAY_CFG: Record<string, { presets: string[]; placeholder: string }> = {
  worktreeInclude: { presets: [".env.example", ".nvmrc", ".node-version", ".tool-versions", "config.local.json"], placeholder: "Add file, e.g. .env.example" },
  sharedCachePaths: { presets: ["node_modules", ".venv", "target"], placeholder: "Add folder, e.g. node_modules" },
  "sandbox.allowedDomains": { presets: ["github.com", "npmjs.org", "pypi.org", "crates.io", "localhost"], placeholder: "Add website, e.g. api.example.com" },
  "sandbox.allowWrite": { presets: ["./tmp", "./dist", "./build"], placeholder: "Add folder, e.g. ./output" },
  "browser.allowlist": { presets: ["localhost", "127.0.0.1", "github.com", "npmjs.org", "docs.rs"], placeholder: "Add website, e.g. app.localhost" },
};

const COMMON_TZS = [
  "UTC",
  "America/New_York",
  "America/Chicago",
  "America/Denver",
  "America/Los_Angeles",
  "America/Toronto",
  "America/Mexico_City",
  "Europe/London",
  "Europe/Madrid",
  "Europe/Berlin",
  "Asia/Tokyo",
  "Australia/Sydney",
];

export const nameOf = (d: SettingDef) => NICE[d.key] ?? (d.key.startsWith("hooks.") ? d.key.slice(6) : title(d.key));
export const descOf = (d: SettingDef) => PLAIN_DESC[d.key] ?? d.description;
export const optLabel = (key: string, opt: string) => OPTION_LABELS[key]?.[opt] ?? opt;

export function prec(from: string): string {
  if (!from || from === "default") return "";
  const label = from === "global" ? "All projects"
    : from === "project" ? "This project"
    : from === "local" ? "This PC"
    : from === "cli" ? "CLI"
    : from === "managed" ? "Managed"
    : from;
  return `<span class="prec ${esc(from)}" title="Where this setting is saved">${esc(label)}</span>`;
}

export function hasLayerOverride(d: SettingDef, sc: Scope): boolean {
  if (sc === "global") return false;
  const own = layerValue(d, sc);
  if (own === undefined || own === null) return false;
  if (Array.isArray(own)) return own.length > 0;
  if (typeof own === "object") return Object.keys(own as object).length > 0;
  return true;
}

export function overrideControls(d: SettingDef, sc: Scope): string {
  if (!hasLayerOverride(d, sc)) return "";
  return `<span class="prec ${esc(sc)}">Custom here</span><button type="button" class="btn-ghost btn-sm" data-act="reset-setting" data-sv="${esc(d.key)}" data-scope="${esc(sc)}" title="Remove this override and use the inherited value">Use inherited</button>`;
}

export function scopeFoldHtml(s: Sec): string {
  const proj = activeProject();
  if (!proj || !SCOPED_SECTIONS.has(s.id)) return "";
  const sc = state.settingsScope;
  const secDefs = defs(s.ui);
  const projName = proj.name || "this project";
  const projSecCount = secDefs.filter((d) => hasLayerOverride(d, "project")).length;
  const localSecCount = secDefs.filter((d) => hasLayerOverride(d, "local")).length;
  const totalScopedCount = PARITY_SETTINGS.filter((d) => hasLayerOverride(d, "project") || hasLayerOverride(d, "local")).length;
  const activeCount = sc === "project" ? projSecCount : sc === "local" ? localSecCount : projSecCount + localSecCount;
  const bannerCls = sc === "project" ? "is-project" : sc === "local" ? "is-local" : "is-global";
  const bannerText = sc === "project"
    ? `Editing settings saved inside <strong>${esc(projName)}</strong> (shared with this project folder). ${activeCount} custom ${activeCount === 1 ? "setting" : "settings"} in this section.`
    : sc === "local"
      ? `Editing private overrides for <strong>${esc(projName)}</strong> saved <strong>just on this PC</strong>. ${activeCount} custom ${activeCount === 1 ? "setting" : "settings"} in this section.`
      : `Editing your defaults for <strong>all projects</strong>.${totalScopedCount ? ` ${totalScopedCount} project-specific ${totalScopedCount === 1 ? "override" : "overrides"} active.` : ""}`;
  const summaryExtra = sc === "project" ? projName
    : sc === "local" ? `${projName} on this PC` : "All projects";

  return `<details class="adv-fold scope-fold" ${sc !== "global" ? "open" : ""}>
    <summary>${icon("folder", 15)} <span>Editing · ${esc(summaryExtra)}</span> ${icon("chev", 12)}</summary>
    <div class="chip-row" style="margin-top:10px" role="group" aria-label="Where changes apply">
      <button type="button" aria-pressed="${sc === "global"}" class="chip-toggle ${sc === "global" ? "on" : ""}" data-act="scope" data-scope="global">All projects</button>
      <button type="button" aria-pressed="${sc === "project"}" class="chip-toggle ${sc === "project" ? "on" : ""}" data-act="scope" data-scope="project">${esc(projName)} only</button>
      <button type="button" aria-pressed="${sc === "local"}" class="chip-toggle ${sc === "local" ? "on" : ""}" data-act="scope" data-scope="local" ${secDefs.some((d) => d.scopes.includes("local")) ? "" : "disabled"}>Just on this PC</button>
    </div>
    <div class="scope-banner ${bannerCls}">${bannerText}</div>
  </details>`;
}

export function asStringList(v: unknown): string[] {
  if (!Array.isArray(v)) return [];
  return v.map((x: any) => (typeof x === "string" ? x : x?.command ?? "")).map((s) => s.trim()).filter(Boolean);
}

export function expandStatusLine(tpl: string): string {
  const proj = activeProject();
  const thr = activeThread();
  const wt = state.worktrees.find((w) => w.name === state.worktree);
  const ctxPct = thr && thr.tokenBudget
    ? Math.min(100, Math.round(((thr.tokenCount ?? 0) / thr.tokenBudget) * 100))
    : 0;
  if (!tpl.trim()) return "Hidden";
  return tpl.trim()
    .replace(/\{model\}/g, state.model || "claude-sonnet-4-6")
    .replace(/\{gear\}/g, modeLabel(state.gear))
    .replace(/\{shield\}/g, state.shield)
    .replace(/\{contextPct\}/g, String(ctxPct))
    .replace(/\{worktree\}/g, wt?.branch || state.worktree || "main")
    .replace(/\{branch\}/g, wt?.branch || state.worktree || "main")
    .replace(/\{project\}/g, proj?.name || "No project");
}

function modelControl(val: unknown, dis: string): string {
  const cur = String(val ?? "claude-sonnet-4-6");
  const provs = state.providers.length ? state.providers : settingsState.providers;
  const known = new Set(provs.flatMap((p) => (p.modelItems?.length ? p.modelItems.map((m) => m.id) : p.models)));
  const useCustom = settingsState.customModelMode ?? (cur !== "" && known.size > 0 && !known.has(cur));
  if (useCustom) {
    return `<div class="btn-row" style="gap:6px"><input class="field mono" type="text" data-sv="model" aria-label="Default AI model" value="${esc(cur)}" placeholder="provider:model-id" style="width:200px" ${dis}><button class="btn-ghost btn-sm" data-act="model-mode" data-custom="0" ${dis}>List</button></div>`;
  }
  const groups = provs.map((p) => {
    const entries = p.modelItems?.length ? p.modelItems : p.models.map((id) => ({ id, label: id }));
    return `<optgroup label="${esc(p.name)}">${entries.map((m) => `<option value="${esc(m.id)}" ${cur === m.id ? "selected" : ""}>${esc(m.label)}</option>`).join("")}</optgroup>`;
  }).join("");
  const extraOpt = !known.has(cur) && cur ? `<option value="${esc(cur)}" selected>${esc(cur)}</option>` : "";
  return `<div class="btn-row" style="gap:6px"><select class="field" data-sv="model" aria-label="Default AI model" ${dis}>${extraOpt}${groups}<option value="__custom__">Custom model...</option></select></div>`;
}

function chipArrayControl(d: SettingDef, cfg: { presets: string[]; placeholder: string }): string {
  const sc = scopeFor(d);
  const allowed = scopeAllowed(d, sc);
  const dis = allowed ? "" : "disabled";
  const own = asStringList(layerValue(d, sc));
  const eff = asStringList(effectiveOf(d).value);
  const effSet = new Set(eff);
  const ownSet = new Set(own);
  const allItems = [...cfg.presets, ...eff.filter((x) => !cfg.presets.includes(x))];
  const key = esc(d.key);
  const label = nameOf(d);
  const ovCtl = overrideControls(d, sc);
  const badges = ovCtl || (["global", "project", "local"] as Scope[])
    .filter((s) => asStringList(layerValue(d, s)).length > 0)
    .map(prec).join(" ");

  const chipsHtml = allItems.map((item) => {
    const on = effSet.has(item);
    const inOwn = ownSet.has(item);
    return `<button type="button" class="chip-toggle ${on ? "on" : ""}" data-act="chip-toggle" data-sv="${key}" data-val="${esc(item)}" aria-pressed="${on}" title="${on ? (inOwn ? "Click to remove" : "Active from defaults or another scope") : "Click to include"}" ${dis}>${on ? icon("check", 12) : icon("plus", 12)}<span>${esc(item)}</span></button>`;
  }).join("");

  return `<div class="hrow set-row stack" data-setting-key="${key}" data-testid="${esc(d.testId)}">
    <div class="txt"><div class="t">${esc(label)} ${badges}${scopeHint(d)}</div><div class="s">${esc(descOf(d))}</div></div>
    <div class="chip-row">${chipsHtml}</div>
    <div class="btn-row">
      <input class="field" type="text" data-chip-input="${key}" placeholder="${esc(cfg.placeholder)}" aria-label="Add to ${esc(label)}" style="flex:1;min-width:140px;max-width:260px" ${dis}>
      <button type="button" class="btn-sec btn-sm" data-act="chip-add" data-sv="${key}" ${dis}>+ Add</button>
    </div>
    <details class="adv-fold"><summary>Custom entries (${eff.length} active)</summary>
      ${spokenField(label, `<textarea class="field" rows="${Math.max(2, Math.min(6, own.length + 1))}" data-sv="${key}" aria-label="${esc(label)}" placeholder="One per line" ${dis}>${esc(own.join("\n"))}</textarea>`, { local: true })}
    </details>
  </div>`;
}

export function control(d: SettingDef): string {
  const chipCfg = CHIP_ARRAY_CFG[d.key];
  if (chipCfg) return chipArrayControl(d, chipCfg);

  const sc = scopeFor(d);
  const allowed = scopeAllowed(d, sc);
  const dis = allowed ? "" : "disabled";
  const own = layerValue(d, sc);
  const eff = effectiveOf(d);
  const merged = d.mergeStrategy === "concat_dedup" || d.type === "key_value_map";
  const val = merged ? (own ?? (d.type === "key_value_map" ? {} : [])) : (own !== undefined && own !== null ? own : eff.value);
  const key = esc(d.key);
  const label = nameOf(d);
  let ctl = "";
  if (d.key === "cliInheritance.strictMcpConfig") {
    ctl = `<button class="switch" role="switch" aria-label="${esc(label)}" aria-checked="true" data-sv="${key}" disabled></button>`;
  } else if (d.key === "model") {
    ctl = modelControl(val, dis);
  } else if (d.key === "cronTz") {
    const localTz = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
    const tzChoices = [...new Set([localTz, ...COMMON_TZS])];
    ctl = `<div class="btn-row" style="gap:6px"><input class="field" type="text" list="vc-tz-list" data-sv="cronTz" aria-label="${esc(label)}" value="${esc(val)}" style="width:190px;max-width:100%" ${dis}><datalist id="vc-tz-list">${tzChoices.map((tz) => `<option value="${esc(tz)}"></option>`).join("")}</datalist><button type="button" class="btn-sec btn-sm" data-act="use-local-tz" ${dis}>Use my PC</button></div>`;
  } else {
    switch (d.type) {
      case "boolean":
        ctl = `<button class="switch" role="switch" aria-label="${esc(label)}" aria-checked="${val === true}" data-act="set-bool" data-sv="${key}" ${dis}></button>`;
        break;
      case "enum": {
        const opts = d.options ?? [];
        const totalLabelLen = opts.map((o) => optLabel(d.key, o)).join("").length;
        ctl = opts.length <= 4 && totalLabelLen < 42
          ? `<div class="seg" role="group" aria-label="${esc(label)}" data-sv="${key}">${opts.map((o) => `<button class="${val === o ? "on" : ""}" aria-pressed="${val === o}" data-act="set-enum" data-sv="${key}" data-val="${esc(o)}" ${dis}>${esc(optLabel(d.key, o))}</button>`).join("")}</div>`
          : `<select class="field" data-sv="${key}" aria-label="${esc(label)}" ${dis}>${opts.map((o) => `<option value="${esc(o)}" ${val === o ? "selected" : ""}>${esc(optLabel(d.key, o))}</option>`).join("")}</select>`;
        break;
      }
      case "integer":
        ctl = `<input class="field" type="number" inputmode="numeric" data-sv="${key}" aria-label="${esc(label)}" value="${val ?? ""}" style="width:96px" ${d.key === "autoCompact.windowPercent" ? 'min="10" max="98"' : d.key === "ramHeavyBuildCap" ? 'min="1" max="64"' : 'min="1"'} ${dis}>`;
        break;
      case "integer_nullable":
        ctl = `<input class="field" type="number" inputmode="numeric" data-sv="${key}" aria-label="${esc(label)}" placeholder="Auto (%)" value="${val ?? ""}" style="width:120px" min="4000" ${dis}>`;
        break;
      case "string":
        ctl = `<input class="field" type="text" data-sv="${key}" aria-label="${esc(label)}" value="${esc(val)}" style="width:${d.key === "statusLine" || d.key.includes("Trailer") || d.key.includes("Footer") ? "260px" : "200px"};max-width:100%" ${dis}>`;
        break;
      case "string_array":
      case "hook_array": {
        const lines = asStringList(val).join("\n");
        ctl = spokenField(label, `<textarea class="field" rows="${Math.max(2, Math.min(6, lines.split("\n").length + 1))}" data-sv="${key}" aria-label="${esc(label)}" placeholder="One command per line" ${dis}>${esc(lines)}</textarea>`, { local: true });
        break;
      }
      case "key_value_map": {
        const rows = Object.entries((val ?? {}) as Record<string, unknown>);
        ctl = `<div class="kv-table" data-sv="${key}" data-kv>${rows.map(([k, v], idx) => `<div class="kv-line" data-kv-idx="${idx}"><input class="field mono" data-kv-k value="${esc(k)}" aria-label="Variable name" placeholder="NAME"><input class="field mono" data-kv-v value="${esc(v)}" aria-label="Value" placeholder="value"><button class="x-btn" data-act="kv-del" aria-label="Remove variable" ${dis}>${icon("x", 12)}</button></div>`).join("")}<div class="btn-row"><button class="btn-sec btn-sm" data-act="kv-add" ${dis}>+ Add variable</button></div></div>`;
        break;
      }
    }
  }
  const stack = d.type === "string_array" || d.type === "hook_array" || d.type === "key_value_map";
  const ovCtl = d.key === "cliInheritance.strictMcpConfig" ? '<span class="prec">Always on</span>' : overrideControls(d, sc);
  const badge = ovCtl || (merged
    ? (["global", "project", "local"] as Scope[]).filter((s) => { const v = layerValue(d, s); return v !== undefined && v !== null && (Array.isArray(v) ? v.length : Object.keys(v as object).length); }).map(prec).join(" ")
    : prec(eff.from));
  const effNote = merged && Array.isArray(eff.value) && (eff.value as unknown[]).length > 0
    ? `<div class="s">${(eff.value as unknown[]).length} listed across scopes.</div>`
    : "";
  const slPrev = d.key === "statusLine" ? `<div class="s mono" data-testid="statusline-preview">Preview · ${esc(expandStatusLine(String(val ?? "")))}</div>` : "";
  const test = d.type === "hook_array" ? `<div class="btn-row"><button class="btn-sec btn-sm" data-act="hook-test" data-sv="${key}">Run first command</button></div>${settingsState.hookOut[d.key] ? `<div class="viewer"><pre>${esc(settingsState.hookOut[d.key])}</pre></div>` : ""}` : "";
  const cliBrand = d.key === "cliInheritance.claude" ? brandIcon("claude", 20)
    : d.key === "cliInheritance.agy" ? brandIcon("antigravity", 20)
    : d.key === "cliInheritance.codex" ? brandIcon("codex", 20)
    : d.key === "cliInheritance.strictMcpConfig" ? `<span class="vc-brand-ic is-mono" style="width:20px;height:20px" aria-hidden="true">${icon("shield", 16)}</span>`
    : "";
  const txtBlock = `<div class="txt"><div class="t">${esc(label)} ${badge}${scopeHint(d)}</div><div class="s">${esc(descOf(d))}</div>${effNote}${slPrev}</div>`;
  return `<div class="hrow set-row ${stack ? "stack" : ""}" data-setting-key="${key}" data-testid="${esc(d.testId)}">
    ${cliBrand ? `<div class="cli-share-row">${cliBrand}${txtBlock}</div>` : txtBlock}<div class="ctl">${ctl}</div>${test}</div>`;
}

export function settingGroup(name: string, items: SettingDef[]): string {
  return items.length ? `<div class="setting-group"><h3>${esc(name)}</h3>${items.map(control).join("")}</div>` : "";
}

export function advancedGroup(name: string, items: SettingDef[], extra = "", foldId = ""): string {
  const openAttr = foldId && settingsState.pendingFoldId === foldId ? "open" : "";
  const idAttr = foldId ? ` data-fold-id="${esc(foldId)}"` : "";
  return (items.length || extra) ? `<details class="adv-fold set-advanced"${idAttr} ${openAttr}><summary>${esc(name)}</summary>${items.map(control).join("")}${extra}</details>` : "";
}

export function collect(sv: string): unknown {
  const d = settingDefFor(sv)!;
  const node = document.querySelector<HTMLElement>(`[data-setting-key="${CSS.escape(sv)}"] :is(input,select,textarea,[data-kv])[data-sv="${CSS.escape(sv)}"]`)!;
  switch (d.type) {
    case "string_array":
    case "hook_array":
      return (node as HTMLTextAreaElement).value.split("\n").map((l) => l.trim()).filter(Boolean);
    case "integer":
      return (node as HTMLInputElement).valueAsNumber;
    case "integer_nullable": {
      const v = (node as HTMLInputElement).value.trim();
      return v === "" && !(node as HTMLInputElement).validity.badInput ? null : Number(v);
    }
    case "key_value_map": {
      const o: Record<string, string> = Object.create(null);
      for (const l of Array.from(node.querySelectorAll(".kv-line"))) {
        const k = (l.querySelector("[data-kv-k]") as HTMLInputElement).value.trim();
        if (!k || /[.=\0]/.test(k) || Object.hasOwn(o, k)) {
          toast(k && Object.hasOwn(o, k) ? "Each variable needs a unique name." : "Enter a variable name without dots or equals signs, or remove the row.", true);
          return undefined;
        }
        o[k] = (l.querySelector("[data-kv-v]") as HTMLInputElement).value;
      }
      return o;
    }
    default:
      return (node as HTMLInputElement).value;
  }
}

export async function commit(sv: string, value: unknown): Promise<void> {
  if (value === undefined) return;
  const d = settingDefFor(sv)!;
  if (sv === "model" && typeof value === "string") {
    if (!value.trim()) { toast("Enter a model ID or choose a model from the list.", true); rerenderSettings(); return; }
    value = value.trim();
  }
  if ((d.type === "integer" || d.type === "integer_nullable") && value !== null && !Number.isSafeInteger(value)) {
    toast("Enter a whole number.", true); rerenderSettings(); return;
  }
  if (d.key === "autoCompact.windowTokens" && typeof value === "number" && value < 4000) {
    toast("Enter at least 4,000 tokens or leave it blank.", true); rerenderSettings(); return;
  }
  if (d.key === "cleanupPeriodDays" && (typeof value !== "number" || value < 1)) { toast("Keep old history for at least 1 day.", true); rerenderSettings(); return; }
  if (d.key === "ramHeavyBuildCap" && (typeof value !== "number" || value < 1 || value > 64)) { toast("Choose between 1 and 64 heavy tasks.", true); rerenderSettings(); return; }
  if (d.key === "autoCompact.windowPercent" && (typeof value !== "number" || value < 10 || value > 98)) { toast("Pick a percentage between 10 and 98.", true); rerenderSettings(); return; }
  if (d.type === "hook_array" && Array.isArray(value)) {
    const saved = layerValue(d, scopeFor(d));
    if (Array.isArray(saved)) {
      const unused = [...saved];
      const lines = value;
      const matches = lines.map((command) => {
        const index = unused.findIndex((item) => (typeof item === "string" ? item : item?.command)?.trim() === command);
        return index < 0 ? undefined : unused.splice(index, 1)[0];
      });
      const changed = matches.filter((entry) => entry === undefined).length;
      if (changed && unused.some((entry) => typeof entry === "object")) {
        if (changed !== 1 || unused.length !== 1) {
          toast("Edit one custom command at a time to preserve its tool filter, timeout and enabled state.", true);
          return;
        }
        value = matches.map((entry, i) => entry ?? { ...unused[0], command: lines[i] });
      } else {
        value = matches.map((entry, i) => entry ?? lines[i]);
      }
    }
  }
  await saveSetting(scopeFor(d), sv, value);
  rerenderSettings();
}

export async function addChipValue(sv: string, rawVal: string): Promise<void> {
  const val = rawVal.trim();
  if (!val) return;
  const d = PARITY_SETTINGS.find((s) => s.key === sv);
  if (!d) return;
  const sc = scopeFor(d);
  const own = asStringList(layerValue(d, sc));
  if (own.includes(val)) { toast(`"${val}" is already in this list.`); return; }
  await saveSetting(sc, sv, [...own, val]);
  rerenderSettings();
}

export function registerCoreSettingActions(onProjectReset: (projectId: string) => void): void {
  acts["scope"] = (b) => { state.settingsScope = b.dataset.scope as Scope; rerenderSettings(); };
  acts["reset-setting"] = async (b) => {
    const sv = b.dataset.sv;
    if (!sv) return;
    const d = settingDefFor(sv);
    const sc = (b.dataset.scope as Scope | undefined) || (d ? scopeFor(d) : scope());
    if (!sc || sc === "global") return;
    await resetSetting(sc, sv);
    const target = resolveTargetProject();
    if (activeSec() === "project" && target) onProjectReset(target.id);
    else rerenderSettings();
  };
  acts["model-mode"] = (b) => { settingsState.customModelMode = b.dataset.custom !== "0"; rerenderSettings(); };
  acts["set-bool"] = (b) => { const isOn = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(isOn)); void commit(b.dataset.sv!, isOn); };
  acts["set-enum"] = (b) => void commit(b.dataset.sv!, b.dataset.val);
  acts["chip-toggle"] = async (b) => {
    const sv = b.dataset.sv!;
    const val = b.dataset.val!;
    const def = PARITY_SETTINGS.find((s) => s.key === sv);
    if (!def) return;
    const sc = scopeFor(def);
    const own = asStringList(layerValue(def, sc));
    const eff = asStringList(effectiveOf(def).value);
    if (own.includes(val)) {
      await saveSetting(sc, sv, own.filter((x) => x !== val));
    } else if (eff.includes(val)) {
      toast(`"${val}" is already included by default or another scope.`);
      return;
    } else {
      await saveSetting(sc, sv, [...own, val]);
    }
    rerenderSettings();
  };
  acts["chip-add"] = async (b) => {
    const sv = b.dataset.sv!;
    const inp = document.querySelector<HTMLInputElement>(`input[data-chip-input="${CSS.escape(sv)}"]`);
    if (!inp) return;
    const val = inp.value.trim();
    if (!val) { inp.focus(); return; }
    inp.value = "";
    await addChipValue(sv, val);
  };
  acts["use-local-tz"] = async () => {
    const localTz = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
    const def = PARITY_SETTINGS.find((s) => s.key === "cronTz");
    await saveSetting(def ? scopeFor(def) : scope(), "cronTz", localTz);
    rerenderSettings();
  };
  acts["kv-add"] = (b) => {
    const t = b.closest("[data-kv]")!;
    const idx = t.querySelectorAll(".kv-line").length;
    const row = document.createElement("div");
    row.className = "kv-line";
    row.dataset.kvIdx = String(idx);
    row.innerHTML = `<input class="field mono" data-kv-k aria-label="Variable name" placeholder="NAME"><input class="field mono" data-kv-v aria-label="Value" placeholder="value"><button class="x-btn" data-act="kv-del" aria-label="Remove variable">${icon("x", 12)}</button>`;
    t.insertBefore(row, b.parentElement);
    (row.firstElementChild as HTMLElement).focus();
  };
  acts["kv-del"] = (b) => {
    const host = b.closest("[data-kv]") as HTMLElement;
    const sv = host.dataset.sv!;
    b.closest(".kv-line")!.remove();
    host.querySelectorAll<HTMLElement>(".kv-line").forEach((line, idx) => { line.dataset.kvIdx = String(idx); });
    void commit(sv, collect(sv));
  };
}
