import { spokenField } from "./field-mic";
import { esc, icon, $, $$ } from "./dom";
import "./settings-usage.css";
import { initializeAppearance, appearanceEditorHtml } from "./appearance";
import "./appearance.css";
import "./settings-dialog.css";
import "./settings-voice.css";
import "./settings-pages.css";
import { state, persist, emit, on, toast, activeProject, activeThread } from "./state";
import { get, post, tryGet, ApiError } from "./api";
import { loadQuota, patchThread, openThread } from "./data";
import { acts } from "./actions";
import { confirmBox } from "./overlays";
import { PARITY_SETTINGS, PARITY_COMMANDS, type SettingDef } from "./generated/parity";
import {
  sdata, effectiveOf, layerValue, saveSetting, saveSettingsBatch, resetSetting, scopeAllowed, scopeLabel, readKey, settingsReady, loadSettings,
} from "./settings-store";
import type { Scope, Provider, Quota, LocalEndpoint, SysInfo } from "./types";
import { getLang, setLang } from "./i18n";
import { voiceSettingsHtml, refreshVoice, resetVoiceSettingsDraft, syncVoiceSettingsDraft } from "./voice";
import { modeLabel } from "./modes";
import { companionSettingsHtml } from "./companion";
import { isDesktop, loadCaps, native } from "./native";
import { githubSettingsHtml, refreshGithubStatus } from "./github";
import { vaultSettingsHtml, refreshVaultData, openVaultTab, concealVaultPasswords } from "./vault-view";
import { connectorAccessHtml, initConnectorAccess } from "./connector-access";
import { connectorsSettingsHtml, refreshConnectors } from "./connectors-view";

interface Sec { id: string; group: string; title: string; blurb: string; ui: string[] }
const SECTIONS: Sec[] = [
  { id: "general", group: "Core", title: "General", blurb: "Choose defaults for new chats. Current conversations keep their own settings.", ui: ["general"] },
  { id: "appearance", group: "Core", title: "Appearance", blurb: "Preview your theme, colors and type before applying them on this device.", ui: ["appearance"] },
  { id: "voice", group: "Core", title: "Voice", blurb: "Choose how you talk with VectoCode.", ui: [] },
  { id: "providers", group: "Connections", title: "AI plans & usage", blurb: "Compare recorded inference with your remaining plan allowances.", ui: ["providers"] },
  { id: "connectors", group: "Connections", title: "Connectors", blurb: "Choose which models can use your tools, then manage individual service connections.", ui: [] },
  { id: "github", group: "Connections", title: "GitHub", blurb: "Link repositories, save changes and open review requests safely.", ui: [] },
  { id: "companion", group: "Connections", title: "Phone Companion", blurb: "Approve work and send quick notes from your phone. Off until you pair.", ui: [] },
  { id: "extensions", group: "Connections", title: "Reuse CLI tools", blurb: "Enable only sources you trust. Reuse can make native tools available to other models from that provider.", ui: ["extensions"] },
  { id: "shield", group: "Workspace & Safety", title: "Safety & Shield", blurb: "Choose when your assistant should ask for approval.", ui: ["shield"] },
  { id: "vault", group: "Workspace & Safety", title: "Vault & passwords", blurb: "Saved website logins and sealed API keys stored safely on your computer.", ui: [] },
  { id: "git", group: "Workspace & Safety", title: "Git & safe copies", blurb: "Files copied into safe workspaces, commit credits and setup steps.", ui: ["git", "worktrees"] },
  { id: "browser", group: "Workspace & Safety", title: "Browser & memory", blurb: "Websites the built-in browser may open, plus chat memory settings.", ui: ["browser", "context"] },
  { id: "workspace", group: "Workspace & Safety", title: "Workspace", blurb: "Schedules, time zone, hidden files and optional project settings.", ui: ["workspace", "environment", "schedules"] },
  { id: "hooks", group: "Advanced (Developers)", title: "Automations", blurb: "Review commands before saving. Automatic commands run in your workspace.", ui: ["hooks"] },
  { id: "parity", group: "Advanced (Developers)", title: "Diagnostics & parity", blurb: "Checks whether settings and commands are listed. Runtime support can vary.", ui: [] },
];
const GROUPS = ["Core", "Connections", "Workspace & Safety", "Advanced (Developers)"];
const SECTION_ICONS: Record<string, string> = {
  general: "gear", appearance: "theme", voice: "wave", providers: "chart",
  connectors: "plug", github: "github", companion: "phone", extensions: "term",
  shield: "shield", vault: "lock", git: "branch", browser: "globe", workspace: "folder",
  hooks: "clock", parity: "speed",
};
const LEGACY_SEC: Record<string, string> = { worktrees: "git", context: "browser", environment: "workspace", schedules: "workspace" };
const SCOPED_SECTIONS = new Set(SECTIONS.filter((section) => PARITY_SETTINGS.some(
  (d) => section.ui.includes(d.uiSection) && d.scopes.includes("project"),
)).map((s) => s.id));

const activeSec = (): string => {
  const s = LEGACY_SEC[state.settingsSection] ?? state.settingsSection;
  return SECTIONS.some((x) => x.id === s) ? s : "general";
};

// The requested scope remains selected even on rows that cannot use it.
// Never widen a project or computer-only edit to all projects.
const scope = (): Scope => state.projectId ? state.settingsScope : "global";
const scopeFor = (_d: SettingDef): Scope => scope();
const scopeHint = (d: SettingDef): string => scopeAllowed(d, scope()) ? ""
  : `<span class="prec">${d.scopes.includes("project") ? "Choose this project or all projects" : "All projects only"}</span>`;
const defs = (ui: string[]) => PARITY_SETTINGS.filter((s) => ui.includes(s.uiSection));
const title = (k: string) => k.replace(/^(hooks|permissions|sandbox|browser|autoCompact|gitAttribution|cliInheritance)\./, "").replace(/([A-Z])/g, " $1").replace(/^./, (c) => c.toUpperCase());

const NICE: Record<string, string> = {
  model: "Default AI model",
  effort: "Reasoning effort",
  shieldMode: "Safety level",
  "permissions.allow": "Always allow",
  "permissions.ask": "Always ask first",
  "permissions.deny": "Always block",
  "sandbox.enabled": "Request a project folder boundary",
  "sandbox.allowWrite": "Extra write locations",
  "sandbox.allowedDomains": "Preferred domains for tools",
  nonWorkspaceFileAccess: "Files outside this project",
  internetAccess: "Internet access",
  "browser.allowlist": "Allowed websites for built-in browser",
  "browser.downloadsPath": "Downloads folder",
  "browser.linkHandling": "When clicking a link",
  "browser.saveHistory": "Save browser history",
  env: "Environment variables",
  worktreeInclude: "Include local files",
  sharedCachePaths: "Shared cache folders",
  "hooks.WorktreeCreate": "When a safe copy is created",
  "hooks.WorktreeRemove": "Before a safe copy is removed",
  "hooks.Setup": "Project setup command",
  "hooks.SessionStart": "When a new chat starts",
  "hooks.PreToolUse": "Before running a tool",
  "hooks.PostToolUse": "After running a tool",
  "hooks.PreInvocation": "Before asking the AI",
  "hooks.PostInvocation": "After the AI replies",
  "hooks.Stop": "When a task finishes",
  "hooks.CwdChanged": "When switching folders",
  "hooks.disableAllHooks": "Pause all automations",
  "autoCompact.enabled": "Auto-summarize long chats",
  "autoCompact.windowPercent": "Summarize when chat reaches (%)",
  "autoCompact.windowTokens": "Custom chat size limit (optional)",
  "gitAttribution.enabled": "Credit VectoCode in saved changes",
  "gitAttribution.commitTrailer": "Commit credit line",
  "gitAttribution.prFooter": "Review request footer",
  respectGitignore: "Hide ignored project files",
  autoMemoryEnabled: "Automatic project memory",
  includeGitInstructions: "Include safe Git guidance",
  cleanupPeriodDays: "Preferred retention (days)",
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
};

const PLAIN_DESC: Record<string, string> = {
  model: "Choose a connected model or enter a custom ID.",
  effort: "Higher effort can take longer. Available levels depend on your model.",
  shieldMode: "Choose whether helpers ask first, handle routine edits, or run on their own.",
  "permissions.allow": "Specific tools or commands helpers can run without asking.",
  "permissions.ask": "Tools or commands that always wait for your OK.",
  "permissions.deny": "Tools or files helpers are never allowed to touch.",
  "sandbox.enabled": "Saved preference. Access still depends on the provider and Shield mode.",
  "sandbox.allowWrite": "Save preferred locations. This list grants no additional file access.",
  "sandbox.allowedDomains": "Saved preference for tools. Use the browser allowlist to control previews.",
  nonWorkspaceFileAccess: "Saved preference. VectoCode does not enforce this across all tools.",
  internetAccess: "Saved preference. This control cannot block network traffic across all tools.",
  "browser.allowlist": "Websites the built-in browser can visit automatically.",
  "browser.downloadsPath": "Saved with the browsing session. The browser may use its own download location.",
  "browser.linkHandling": "Save a preferred destination. Some links follow the app or browser default.",
  "browser.saveHistory": "Keep a local history of pages visited in the built-in browser.",
  env: "Non-secret project settings passed to automated steps. Keep real keys in Vault.",
  worktreeInclude: "Bring selected files into each new safe copy. Keep private credentials out of this list.",
  sharedCachePaths: "Large dependency folders shared across safe copies to save disk space.",
  "hooks.WorktreeCreate": "Runs once whenever a new safe copy of your project is created.",
  "hooks.WorktreeRemove": "Runs right before a safe copy is cleaned up.",
  "hooks.Setup": "Runs after opening a safe copy or when you click Run setup script.",
  "hooks.SessionStart": "Save a chat-start command for manual testing. Automatic dispatch is unavailable.",
  "hooks.PreToolUse": "Runs before a tool that requests review. Exit code 2 blocks the action.",
  "hooks.PostToolUse": "Runs after a tool that requests review. Plain commands match all tool names.",
  "hooks.PreInvocation": "Save a pre-request command for manual testing. Automatic dispatch is unavailable.",
  "hooks.PostInvocation": "Save a post-reply command for manual testing. Automatic dispatch is unavailable.",
  "hooks.Stop": "Save a completion check for manual testing. Automatic dispatch is unavailable.",
  "hooks.CwdChanged": "Save a folder-change command for manual testing. Automatic dispatch is unavailable.",
  "hooks.disableAllHooks": "Pause automatic hooks and setup. Manual test buttons still execute commands.",
  "autoCompact.enabled": "Automatically summarizes older messages so long chats stay fast.",
  "autoCompact.windowPercent": "How full a chat gets before VectoCode summarizes earlier messages.",
  "autoCompact.windowTokens": "Optional fixed limit that overrides the percentage above.",
  "gitAttribution.enabled": "Include a VectoCode credit in review requests.",
  "gitAttribution.commitTrailer": "Saved text for commit credits. Add it to the commit message manually.",
  "gitAttribution.prFooter": "Short footer added to pull request summaries.",
  respectGitignore: "Skip files listed in .gitignore when searching or mentioning project files.",
  autoMemoryEnabled: "Saved preference. Save important project notes manually to keep them across chats.",
  includeGitInstructions: "Save a preference for safe Git guidance. Include critical requirements in your prompt.",
  cleanupPeriodDays: "Save a retention period of at least one day. Automatic deletion is unavailable.",
  workspaceDensity: "Choose a compact workspace or extra breathing room.",
  keepAwake: "Keep a supported desktop awake while VectoCode is running, including idle time.",
  runInBackground: "Keep VectoCode ready in the background when you close the window.",
  notifications: "Show a notification when work needs your OK or finishes.",
  statusLine: "Customize what appears along the bottom status bar.",
  cronTz: "Time zone used when running your scheduled tasks.",
  ramHeavyBuildCap: "How many Fleet agents, builds or tests can run at once. Higher values use more memory.",
  "cliInheritance.claude": "Reuse connectors and plugins already configured in Claude CLI.",
  "cliInheritance.agy": "Reuse connectors and plugins already configured in Antigravity CLI.",
  "cliInheritance.codex": "Reuse connectors and plugins already configured in Codex CLI.",
  "cliInheritance.strictMcpConfig": "Claude Code always uses the approved server list. This protection stays on.",
};

const OPTION_LABELS: Record<string, Record<string, string>> = {
  effort: { low: "Light", medium: "Balanced", high: "Deep", max: "Maximum" },
  nonWorkspaceFileAccess: { allow: "Allow", ask: "Ask me", deny: "Block" },
  internetAccess: { allow: "Allow", ask: "Ask me", deny: "Block" },
  "browser.linkHandling": { ask: "Ask me", internal: "Built-in browser", external: "Default browser", blocked: "Block" },
  workspaceDensity: { engineering: "Standard", focus: "Calm & roomy" },
};

interface SafetyPreset {
  id: "Guarded" | "Balanced" | "Full Auto" | "Plan";
  title: string;
  desc: string;
  toast: string;
}
const SAFETY_PRESETS: SafetyPreset[] = [
  {
    id: "Guarded",
    title: "Careful",
    desc: "Request approval before edits and commands.",
    toast: "Saved Careful as the default for new chats.",
  },
  {
    id: "Balanced",
    title: "Balanced",
    desc: "Edits files freely, asks before risky or external steps.",
    toast: "Saved Balanced as the default for new chats.",
  },
  {
    id: "Full Auto",
    title: "Full Auto",
    desc: "YOLO · Runs tools and computer actions without asking for approval.",
    toast: "Saved Full Auto (YOLO) as the default for new chats.",
  },
  {
    id: "Plan",
    title: "Plan only",
    desc: "Explores and writes a plan for you to review without editing files.",
    toast: "Saved Plan as the default for new chats.",
  },
];

interface SafetyChip {
  id: string;
  label: string;
  key: "permissions.allow" | "permissions.ask" | "permissions.deny";
  rules: string[];
  protectedDefault?: boolean;
}
const SAFETY_CHIPS: SafetyChip[] = [
  { id: "tests", label: "Allow running tests", key: "permissions.allow", rules: ["Bash(npm test *)", "Bash(cargo test *)"] },
  { id: "read", label: "Allow reading project files", key: "permissions.allow", rules: ["Read(**/*)"] },
  { id: "secrets", label: "Block .env in tool review", key: "permissions.deny", rules: ["Read(**/.env)", "Read(**/.env.*)"], protectedDefault: true },
  { id: "git-push", label: "Always ask before pushing to GitHub", key: "permissions.ask", rules: ["Bash(git push *)"] },
];

interface AutoRecipe {
  id: string;
  title: string;
  desc: string;
  key: string;
  command: string;
}
const AUTO_RECIPES: AutoRecipe[] = [
  { id: "tests-stop", title: "Run tests", desc: "Manual completion check", key: "hooks.Stop", command: "npm test" },
  { id: "format-edit", title: "Check formatting", desc: "After a tool requests review", key: "hooks.PostToolUse", command: "npm run lint" },
  { id: "build-stop", title: "Build the project", desc: "Manual completion check", key: "hooks.Stop", command: "npm run build" },
  { id: "setup-install", title: "Install dependencies", desc: "During setup of a safe copy", key: "hooks.Setup", command: "npm install" },
];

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

const nameOf = (d: SettingDef) => NICE[d.key] ?? (d.key.startsWith("hooks.") ? d.key.slice(6) : title(d.key));
const descOf = (d: SettingDef) => PLAIN_DESC[d.key] ?? d.description;
const optLabel = (key: string, opt: string) => OPTION_LABELS[key]?.[opt] ?? opt;

let providers: Provider[] = [], quota: Quota | null = null, endpoints: LocalEndpoint[] = [], sys: SysInfo | null = null;
let doctor: any = null;
let hookOut: Record<string, string> = {};
let searchQ = "";
let customModelMode: boolean | null = null;

function prec(from: string): string {
  if (!from || from === "default") return "";
  const label = from === "global" ? "All projects"
    : from === "project" ? "This project"
    : from === "local" ? "This PC"
    : from === "cli" ? "CLI"
    : from === "managed" ? "Managed"
    : from;
  return `<span class="prec ${esc(from)}" title="Where this setting is saved">${esc(label)}</span>`;
}

function hasLayerOverride(d: SettingDef, sc: Scope): boolean {
  if (sc === "global") return false;
  const own = layerValue(d, sc);
  if (own === undefined || own === null) return false;
  if (Array.isArray(own)) return own.length > 0;
  if (typeof own === "object") return Object.keys(own as object).length > 0;
  return true;
}

function overrideControls(d: SettingDef, sc: Scope): string {
  if (!hasLayerOverride(d, sc)) return "";
  return `<span class="prec ${esc(sc)}">Custom here</span><button type="button" class="btn-ghost btn-sm" data-act="reset-setting" data-sv="${esc(d.key)}" data-scope="${esc(sc)}" title="Remove this override and use the inherited value">Use inherited</button>`;
}

function scopeFoldHtml(s: Sec): string {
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
    <summary>${icon("folder",15)} <span>Editing · ${esc(summaryExtra)}</span> ${icon("chev",12)}</summary>
    <div class="chip-row" style="margin-top:10px" role="group" aria-label="Where changes apply">
      <button type="button" aria-pressed="${sc === "global"}" class="chip-toggle ${sc === "global" ? "on" : ""}" data-act="scope" data-scope="global">All projects</button>
      <button type="button" aria-pressed="${sc === "project"}" class="chip-toggle ${sc === "project" ? "on" : ""}" data-act="scope" data-scope="project">${esc(projName)} only</button>
      <button type="button" aria-pressed="${sc === "local"}" class="chip-toggle ${sc === "local" ? "on" : ""}" data-act="scope" data-scope="local" ${secDefs.some((d) => d.scopes.includes("local")) ? "" : "disabled"}>Just on this PC</button>
    </div>
    <div class="scope-banner ${bannerCls}">${bannerText}</div>
  </details>`;
}

function asStringList(v: unknown): string[] {
  if (!Array.isArray(v)) return [];
  return v.map((x: any) => (typeof x === "string" ? x : x?.command ?? "")).map((s) => s.trim()).filter(Boolean);
}

function describeComputerPower(info: SysInfo | null): string {
  if (!info) return "Memory details appear once the local engine connects.";
  const avail = typeof info.availableRamGb === "number" ? info.availableRamGb : 0;
  const total = typeof info.totalRamGb === "number" ? info.totalRamGb : 0;
  const availStr = avail.toFixed(1);
  if (total >= 48 || avail >= 24) {
    return `Your computer has ${availStr} GB free of ${total} GB memory — plenty of room for strong offline helpers alongside your cloud plans.`;
  }
  if (total >= 20 || avail >= 10) {
    return `Your computer has ${availStr} GB free of ${total} GB memory — comfortable for everyday offline helpers alongside your cloud plans.`;
  }
  return `Your computer has ${availStr} GB free of ${total} GB memory — enough for light offline helpers alongside your cloud plans.`;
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
  const provs = state.providers.length ? state.providers : providers;
  const known = new Set(provs.flatMap((p) => p.modelItems?.length ? p.modelItems.map((m) => m.id) : p.models));
  const useCustom = customModelMode ?? (cur !== "" && known.size > 0 && !known.has(cur));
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
    <details class="adv-fold"><summary>Edit list as text · ${own.length} here, ${eff.length} in effect</summary>
      ${spokenField(label, `<textarea class="field" rows="${Math.max(2, Math.min(6, own.length + 1))}" data-sv="${key}" aria-label="${esc(label)}" placeholder="One per line" ${dis}>${esc(own.join("\n"))}</textarea>`, { local: true })}
    </details>
  </div>`;
}

function control(d: SettingDef): string {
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
  const ovCtl = d.key==="cliInheritance.strictMcpConfig" ? '<small>Always on</small>' : overrideControls(d, sc);
  const badge = ovCtl || (merged
    ? (["global", "project", "local"] as Scope[]).filter((s) => { const v = layerValue(d, s); return v !== undefined && v !== null && (Array.isArray(v) ? v.length : Object.keys(v as object).length); }).map(prec).join(" ")
    : prec(eff.from));
  const effNote = merged && Array.isArray(eff.value) && (eff.value as unknown[]).length > 0
    ? `<div class="s">${(eff.value as unknown[]).length} listed across scopes.</div>`
    : "";
  const slPrev = d.key === "statusLine" ? `<div class="s mono" data-testid="statusline-preview">Preview · ${esc(expandStatusLine(String(val ?? "")))}</div>` : "";
  const test = d.type === "hook_array" ? `<div class="btn-row"><button class="btn-sec btn-sm" data-act="hook-test" data-sv="${key}">Run first command</button></div>${hookOut[d.key] ? `<div class="viewer"><pre>${esc(hookOut[d.key])}</pre></div>` : ""}` : "";
  return `<div class="hrow set-row ${stack ? "stack" : ""}" data-setting-key="${key}" data-testid="${esc(d.testId)}">
    <div class="txt"><div class="t">${esc(label)} ${badge}${scopeHint(d)}</div><div class="s">${esc(descOf(d))}</div>${effNote}${slPrev}</div><div class="ctl">${ctl}</div>${test}</div>`;
}

function shieldSectionHtml(items: SettingDef[]): string {
  const shieldDef = items.find((d) => d.key === "shieldMode")!;
  const sc = scopeFor(shieldDef);
  const effShield = String(effectiveOf(shieldDef).value ?? "Balanced");
  const shieldBadge = overrideControls(shieldDef, sc) || prec(effectiveOf(shieldDef).from);
  const dis = scopeAllowed(shieldDef, sc) ? "" : "disabled";

  const presetCards = SAFETY_PRESETS.map((p) => {
    const on = effShield === p.id;
    return `<button type="button" class="preset-card ${on ? "on" : ""}" data-act="safety-preset" data-val="${esc(p.id)}" aria-pressed="${on}" ${dis}>
      <div class="preset-t"><span class="set-radio" aria-hidden="true"></span>${esc(p.title)} ${p.id === "Balanced" ? '<small>Recommended</small>' : ""}</div>
      <div class="preset-s">${esc(p.desc)}</div>
    </button>`;
  }).join("");

  const chipHtml = SAFETY_CHIPS.map((c) => {
    const def = PARITY_SETTINGS.find((s) => s.key === c.key)!;
    const effList = asStringList(effectiveOf(def).value);
    const on = c.rules.some((r) => effList.includes(r));
    return `<button type="button" class="chip-toggle ${on ? "on" : ""}" data-act="safety-chip" data-chip="${esc(c.id)}" aria-pressed="${on}">
      ${on ? icon("check", 12) : icon("plus", 12)}<span>${esc(c.label)}</span>
    </button>`;
  }).join("");

  const ph: Record<"allow" | "ask" | "deny", string> = { allow: "Bash(cargo test *)", ask: "Bash(git push *)", deny: "Read(**/.env)" };
  const col = (k: "allow" | "ask" | "deny") => {
    const d = PARITY_SETTINGS.find((s) => s.key === `permissions.${k}`)!;
    const own = asStringList(layerValue(d, sc));
    const colDis = scopeAllowed(d, sc) ? "" : "disabled";
    return `<div class="rule-col ${k}" data-setting-key="${d.key}" data-testid="${d.testId}">
      <h4>${k === "allow" ? "Always allow" : k === "ask" ? "Always ask" : "Always block"} <span class="prec">${asStringList(effectiveOf(d).value).length} listed</span> ${overrideControls(d, sc)}</h4>
      ${spokenField(`${k} rules`, `<textarea class="field" data-sv="${d.key}" aria-label="${k} rules" placeholder="${ph[k]}" ${colDis}>${esc(own.join("\n"))}</textarea>`, { local: true })}
    </div>`;
  };

  const rest = items.filter((d) => d.key !== "shieldMode" && !d.key.startsWith("permissions."));
  return `<div class="hline-card">
    <div class="hrow set-row stack" data-setting-key="shieldMode" data-testid="${esc(shieldDef.testId)}">
      <div class="txt"><div class="t">Default for new chats ${shieldBadge}</div><div class="s">Approval behavior depends on the provider.</div></div>
      <div class="preset-grid">${presetCards}</div>
    </div>
    <div class="hrow set-row stack">
      <div class="txt"><div class="t">Quick safety rules</div><div class="s">Save permission requests. Tool review checks .env rules, but providers may ignore other rules.</div></div>
      <div class="chip-row">${chipHtml}</div>
      <details class="adv-fold"><summary>Custom permission rules</summary>
        <div class="s" style="margin-bottom:8px">One rule per line, such as <span class="mono">Bash(npm test *)</span> or <span class="mono">Read(**/.env)</span>.</div>
        <div class="rule-cols">${col("allow")}${col("ask")}${col("deny")}</div>
      </details>
    </div>
    ${settingGroup("File and network preferences",rest)}
  </div>`;
}

function hooksSectionHtml(items: SettingDef[]): string {
  const disableDef = items.find((d) => d.key === "hooks.disableAllHooks");
  const hookDefs = items.filter((d) => d.key !== "hooks.disableAllHooks");
  const activeCount = hookDefs.reduce((n, d) => n + asStringList(effectiveOf(d).value).length, 0);

  const recipes = AUTO_RECIPES.map((r) => {
    const def = PARITY_SETTINGS.find((s) => s.key === r.key)!;
    const eff = asStringList(effectiveOf(def).value);
    const on = eff.includes(r.command);
    return `<button type="button" class="set-recipe" data-act="auto-recipe" data-recipe="${esc(r.id)}" aria-pressed="${on}">
      <span><strong>${esc(r.title)}</strong><small>${esc(r.desc)}</small></span>
      <code>${esc(r.command)}</code><span class="set-recipe-action">${on ? icon("check",14)+" Saved" : icon("plus",14)+" Add"}</span>
    </button>`;
  }).join("");

  return `<div class="hline-card">
    <div class="hrow set-row stack">
      <div class="txt"><div class="t">Suggested commands</div><div class="s">Add a command to an event. Manual checks run only when you choose Run first command.</div></div>
      <div class="set-recipes">${recipes}</div>
    </div>
    ${disableDef ? control(disableDef) : ""}
    <div class="hrow stack" style="padding:12px 16px">
      <details class="adv-fold"><summary>Commands by event · ${activeCount} saved</summary>
        <div style="margin-top:8px">${hookDefs.map(control).join("")}</div>
      </details>
    </div>
  </div>`;
}

function settingGroup(name: string, items: SettingDef[]): string {
  return items.length ? `<div class="setting-group"><h3>${esc(name)}</h3>${items.map(control).join("")}</div>` : "";
}

function advancedGroup(name: string, items: SettingDef[], extra = ""): string {
  return items.length ? `<details class="adv-fold set-advanced"><summary>${esc(name)}</summary>${items.map(control).join("")}${extra}</details>` : "";
}

function archivedChats(): string {
  const chats = state.threads.filter(t => t.archived);
  return `<details class="saved-chats"><summary>Archived chats · ${chats.length}</summary>
    ${chats.length ? `<input class="field" type="search" id="archive-filter" placeholder="Search archived chats" aria-label="Search archived chats">
    ${chats.map(t => {
      const project = state.projects.find(p => p.id === t.projectId);
      const label = project ? project.name + " · " + (t.worktree || "main") : t.projectId && t.projectId !== "default" ? "Project unavailable" : "General";
      return `<div class="set-row"><div><strong>${esc(t.title)}</strong><p>${esc(label)}</p></div>
        <button class="btn-sec btn-sm" data-act="restore-chat" data-id="${esc(t.id)}">Restore and open</button>
        <button class="btn-ghost" title="Delete conversation" aria-label="Delete conversation" data-act="ctx-delete" data-id="${esc(t.id)}">${icon("trash",16)}</button></div>`;
    }).join("")}` : "<p>Archived chats appear here. Restoring a chat keeps its history and working copy.</p>"}
  </details>`;
}

function generalSectionHtml(items: SettingDef[]): string {
  const model = String(effectiveOf(items.find(d => d.key === "model")!).value ?? "");
  const source = (state.providers.length ? state.providers : providers).find(p => p.models.includes(model) || p.modelItems?.some(m => m.id === model));
  const status = source ? source.authenticated ? "Signed in" : source.installed ? "Sign-in needed" : "Not installed" : "";
  return `<div class="hline-card">
    ${settingGroup("New chats",items)}
    ${archivedChats()}
    <div class="set-link-row set-row">
      ${icon("chart",19)}<div><strong>${source ? esc(source.name) : "Model availability"}</strong>
      <p>${source ? `${status} · ${esc(model)}` : "Check which providers and models are available on this computer."}</p></div>
      <button type="button" class="btn-sec" data-act="open-set-sec" data-sec="providers">Plans and usage ${icon("arrowr",14)}</button>
    </div>
  </div>`;
}

function cliSectionHtml(items: SettingDef[]): string {
  const policy = items.filter(d => d.key === "cliInheritance.strictMcpConfig");
  const sources = items.filter(d => !policy.includes(d));
  return `<div class="hline-card">
    ${settingGroup("Command-line sources",sources)}
    <div class="set-link-row set-row">
      ${icon("plug",19)}<div><strong>Model access</strong>
      <p>Review inherited servers and choose which models may use them. Native connections stay with their provider.</p></div>
      <button class="btn-sec" type="button" data-act="open-set-sec" data-sec="connectors">Manage connectors ${icon("arrowr",14)}</button>
    </div>
    ${policy.map(control).join("")}
  </div>`;
}

function gitSectionHtml(items: SettingDef[]): string {
  const files = items.filter(d => d.key === "worktreeInclude");
  const credits = items.filter(d => ["gitAttribution.enabled","includeGitInstructions"].includes(d.key));
  const advanced = items.filter(d => !files.includes(d) && !credits.includes(d));
  return `<div class="hline-card">
    ${files.map(control).join("")}
    <div class="set-link-row set-row">
      ${icon("term",19)}<div><strong>Project setup</strong><p>${sdata.effective.hooks?.disableAllHooks
        ? "Setup is paused in Automations." : "Run the saved setup commands in this workspace folder."}</p></div>
      <button type="button" class="btn-sec" data-act="run-setup">Run setup now</button>
    </div>
    ${settingGroup("Commits and review requests",credits)}
    ${advancedGroup("Git labels and shared caches",advanced)}
  </div>`;
}

function browserSectionHtml(items: SettingDef[]): string {
  const web = items.filter(d => ["browser.allowlist","browser.linkHandling","browser.saveHistory"].includes(d.key));
  const memory = items.filter(d => ["autoMemoryEnabled","autoCompact.enabled"].includes(d.key));
  const limits = items.filter(d => !web.includes(d) && !memory.includes(d));
  return `<div class="hline-card">
    ${web.map(control).join("")}
    ${settingGroup("Chat memory",memory)}
    ${advancedGroup("Downloads and memory limits",limits)}
  </div>`;
}

function workspaceSectionHtml(items: SettingDef[]): string {
  const envDef = items.find(d => d.key === "env");
  const envCount = envDef ? Object.keys((effectiveOf(envDef).value as Record<string, unknown>) ?? {}).length : 0;
  return `<div class="hline-card">
    ${settingGroup("Project files",items.filter(d => d.key !== "env" && d.key !== "cronTz"))}
    ${settingGroup("Scheduling",items.filter(d => d.key === "cronTz"))}
    ${envDef ? advancedGroup(`Environment variables · ${envCount} in effect`,[envDef],envMerged()) : ""}
  </div>`;
}

function appearanceSectionHtml(items: SettingDef[]): string {
  return `<div class="hline-card">
    ${settingGroup("Window and notifications",items.filter(d => d.key !== "statusLine"))}
    ${advancedGroup("Customize the status bar",items.filter(d => d.key === "statusLine"))}
  </div>${sectionExtras("appearance")}`;
}

function envMerged(): string {
  const rows: { k: string; v: string; layers: Scope[] }[] = [];
  const keys = new Set<string>();
  for (const s of ["global", "project", "local"] as Scope[]) Object.keys((readKey(sdata.layers[s], "env") as object) ?? {}).forEach((k) => keys.add(k));
  for (const k of [...keys].sort()) {
    const layers = (["global", "project", "local"] as Scope[]).filter((s) => k in (((readKey(sdata.layers[s], "env") as object) ?? {}) as object));
    const win = layers[layers.length - 1];
    rows.push({ k, v: String((readKey(sdata.layers[win], "env") as any)[k]), layers });
  }
  return `<div class="hrow set-row stack"><div class="txt"><div class="t">Active variables</div><div class="s">What helpers see when they run commands. Real API keys belong in Vault &amp; passwords instead.</div></div>
    <div class="kv-table">${rows.map((r) => `<div class="ctx-kv"><span class="k mono">${esc(r.k)}</span><span class="v">${esc(/key|token|secret|pass/i.test(r.k) ? "••••••" : r.v)} ${r.layers.map((l, i) => `<span class="prec ${i === r.layers.length - 1 ? l : "dim"}">${esc(scopeLabel(l))}</span>`).join("")}</span></div>`).join("") || '<div class="s">No variables added yet.</div>'}</div></div>`;
}

let usagePeriod: "lastDay" | "all" = "lastDay";
function inferenceHtml(): string {
  const snapshot = quota?.inference;
  const rows = snapshot?.[usagePeriod] ?? [];
  const names: Record<string, string> = { claude: "Claude", agy: "Antigravity", codex: "Codex", local: "Local" };
  const fmt = (value: number | null) => typeof value === "number" && Number.isFinite(value) ? value.toLocaleString() : "—";
  const asOf = snapshot ? new Date(snapshot.asOf) : null;
  return `<section class="provider-card set-row provider-usage" data-testid="provider-inference">
    <div class="pc-h"><span>Inference by provider</span>
      <select class="field" id="usage-period" aria-label="Inference period">
        <option value="lastDay" ${usagePeriod === "lastDay" ? "selected" : ""}>Last 24 hours</option>
        <option value="all" ${usagePeriod === "all" ? "selected" : ""}>All recorded</option>
      </select>
    </div>
    <div class="wc-s">VectoCode runs on this computer · All projects${asOf && Number.isFinite(asOf.getTime()) ? ` · Updated ${esc(asOf.toLocaleString())}` : ""}</div>
    ${rows.length ? `<div class="provider-usage-table" role="region" aria-label="Provider token counts" tabindex="0">
      <table aria-label="VectoCode inference by provider" aria-describedby="usage-note">
      <thead><tr><th scope="col">Provider</th><th scope="col">Runs</th><th scope="col">Input</th><th scope="col">Output</th><th scope="col">Estimated</th></tr></thead>
      <tbody>${rows.map((row) => `<tr><th scope="row">${esc(names[row.provider] ?? "Other")}
        ${row.active ? `<small>${fmt(row.active)} in progress</small>` : ""}
        ${row.unavailable ? `<small>${fmt(row.unavailable)} without counts</small>` : ""}</th>
        <td>${fmt(row.runs)}</td><td>${fmt(row.inputTokens)}</td><td>${fmt(row.outputTokens)}</td><td>${fmt(row.estimatedTokens)}</td></tr>`).join("")}
      </tbody></table></div>
      <div class="wc-s" id="usage-note">Input and output are reported tokens. Estimates cover other steps and older runs that can be attributed to one provider. A dash means no count. One run can use several providers.</div>`
      : `<p class="wc-s">${state.demo ? "Demo mode has no measured inference." : snapshot ? "No attributable runs recorded in this period." : "Provider token counts are unavailable."}</p>`}
  </section>`;
}

function sectionExtras(id: string): string {
  if (id === "appearance") {
    return `<div class="hline-card" style="margin-top:12px">
      <div class="hrow set-row" data-testid="language-switch"><div class="txt"><div class="t">Language</div><div class="s">Show menus and labels in English or Spanish.</div></div><div class="ctl"><div class="seg" role="group" aria-label="Language"><button class="${getLang() === "en" ? "on" : ""}" data-act="set-lang" data-l="en">English</button><button class="${getLang() === "es" ? "on" : ""}" data-act="set-lang" data-l="es">Espa&ntilde;ol</button></div></div></div>
      <div class="hrow set-row" data-testid="runtime-status"><div class="txt"><div class="t">App mode <span class="badge ${isDesktop() ? "green" : "dim"}" data-testid="runtime-badge">${isDesktop() ? "Native Desktop" : "Local Web Server"}</span></div><div class="s">${isDesktop() ? "Running as a desktop app on your computer." : "Running locally in your browser."}${native.caps ? ` System tray ${native.caps.traySupported ? "ready" : "unavailable"}. Keep awake is ${native.caps.keepAwakeActive ? "on" : "off"}.` : ""}</div></div></div>
    </div>`;
  }
  if (id === "providers") {
    const plans = quota?.plans ?? [];
    const meters = plans.map(p => {
      const remaining = (rem?: number | null, used?: number | null) =>
        typeof rem === "number" ? rem : typeof used === "number" ? 100 - used : null;
      return `<div class="set-allowance set-row">
        <div class="pc-h"><strong>${esc(p.label)}</strong><span>${p.status === "ok" ? esc(p.pacing ?? "Ready").replace(/_/g," ") : esc(p.detail || p.status)}</span></div>
        ${meter("Week",remaining(p.weeklyRemainingPct,p.weeklyUsedPct),p.weeklyResetAt)}
        ${meter("5 hours",remaining(p.fiveHourRemainingPct,p.fiveHourUsedPct),p.fiveHourResetAt)}
        ${p.paceNote ? `<p>${esc(p.paceNote)}</p>` : ""}
      </div>`;
    }).join("");
    return `<div class="setting-group set-plans">
      <div class="set-block-heading"><h3>Plan usage remaining</h3>
        <button type="button" class="btn-sec" data-act="refresh-quota">${icon("refresh",14)} Refresh usage</button></div>
      <div class="set-meters">${meters || '<p class="set-row">Plan allowances are unavailable.</p>'}</div>
      <div class="set-billing set-row"><strong>API key spend · Unknown</strong><p>Check provider billing for actual charges. Tokens and plan allowances do not show costs.</p></div>
    </div>
    <div class="setting-group"><h3>Provider accounts</h3>
      ${providers.map(p => `<div class="set-account set-row">
        <strong>${esc(p.name)}</strong>
        <span>${esc((p.modelItems?.length ? p.modelItems.map(m => m.label) : p.models).join(", ") || "No models listed")}</span>
        <span class="set-connection">${p.authenticated ? icon("check",14)+" Signed in" : p.installed ? "Not signed in" : "Not installed"}</span>
      </div>`).join("") || '<p class="set-row">Provider accounts are unavailable.</p>'}
    </div>
    <div class="setting-group"><h3>On this computer</h3>
      <div class="hrow set-row"><div class="txt"><div class="t">Local models</div><div class="s">${esc(describeComputerPower(sys))}</div></div>
        <div class="ctl"><button type="button" class="btn-sec" data-act="detect-local">Find local models</button></div></div>
      ${endpoints.map(e => `<div class="set-account set-row"><strong>${esc(e.name)}</strong>
        <span>${esc(e.url)} · Memory fit ${esc(e.ramRecommendation ?? "unknown")}${e.models.length ? ` · ${esc(e.models.join(", "))}` : ""}</span>
        <span class="set-connection">${e.reachable ? "Running" : "Not running"}</span></div>`).join("")}
      ${healthCheckHtml()}
    </div>`;
  }
  return "";
}

function healthCheckHtml(): string {
  return `<div class="set-health set-row">
    <div class="hrow"><div class="txt"><div class="t">Engine health</div>
      <div class="s">Check local tools and service availability.</div></div>
      <div class="ctl"><button type="button" class="btn-sec" data-act="run-doctor">Run health check</button></div></div>
    ${doctor ? `<div role="status">${doctor.checks.map((c: {label:string;detail:string;status:string}) => `<div class="set-account">
      <strong>${esc(c.label)}</strong><span>${esc(c.detail)}</span><span class="set-connection">${esc(c.status)}</span></div>`).join("") || "No results returned."}</div>` : ""}
  </div>`;
}

function meter(label: string, rem: number | null, reset?: string | null): string {
  const ok = typeof rem === "number" && Number.isFinite(rem) && rem >= 0 && rem <= 100;
  const cls = !ok ? "na" : rem! <= 15 ? "hi" : rem! <= 40 ? "mid" : "";
  const r = reset && Number.isFinite(Date.parse(reset)) ? `resets ${new Date(reset).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })}` : "";
  return `<div class="quota-meter"><span>${label}</span><div class="qbar ${cls}"><i style="width:${ok ? Math.min(100, Math.max(0, rem!)) : 0}%"></i></div><span class="r">${ok ? Math.round(rem!) + "% left" : "n/a"} ${r}</span></div>`;
}

export function parityHtml(): string {
  const present = new Set($$("[data-setting-key]").map((n) => n.dataset.settingKey!));
  const missing = PARITY_SETTINGS.filter((s) => !present.has(s.key));
  const cmds = state.commands.map((c) => c.name);
  const missingCmd = PARITY_COMMANDS.filter((c) => !cmds.includes(c.name));
  const custom = state.commands.filter((c) => c.source && !c.source.startsWith("builtin")).length;
  const total = PARITY_SETTINGS.length;
  const entry = (name: string, count: number, absent: number, description: string) => `<div class="set-audit set-row">
    <div><strong>${esc(name)}</strong><p>${esc(description)}</p></div>
    <div><strong>${count-absent} of ${count}</strong><span>${absent ? `${absent} missing` : icon("check",14)+" Complete"}</span></div>
  </div>`;
  return `<div class="setting-group">
    <h3>Interface coverage</h3>
    ${entry("Settings",total,missing.length,"Registered controls across all settings pages.")}
    ${entry("Slash commands",PARITY_COMMANDS.length,missingCmd.length,`Built-in commands in the / menu.${custom ? ` ${custom} additional custom commands.` : ""}`)}
    ${[...missing.map(m=>m.key),...missingCmd.map(c=>c.name)].map(name => `<p class="set-row">Missing · ${esc(name)}</p>`).join("")}
  </div>
  <div class="setting-group"><h3>Runtime</h3>
    <div class="set-link-row set-row">${icon("monitor",20)}
      <div><strong>Local engine</strong><p>${state.demo ? "Sample data only" : state.live ? "Connected to this computer" : "Start the engine to run checks"}</p></div>
      <strong>${state.demo ? "Demo" : state.live ? "Connected" : "Offline"}</strong>
    </div>${healthCheckHtml()}
  </div>`;
}

function applySearchFilter(page: HTMLElement): void {
  const qv = searchQ.trim().toLowerCase();
  const cur = activeSec();
  page.querySelectorAll<HTMLElement>(".set-pane").forEach((pane) => {
    const rows = Array.from(pane.querySelectorAll<HTMLElement>(".set-row"));
    const folds = Array.from(pane.querySelectorAll<HTMLDetailsElement>("details.adv-fold"));
    if (!qv) {
      pane.hidden = pane.dataset.section !== cur;
      rows.forEach((r) => { r.hidden = false; });
      folds.forEach((f) => {
        f.hidden = false;
        if (f.dataset.searchOpen === "1") {
          f.open = false;
          delete f.dataset.searchOpen;
        }
      });
      return;
    }
    let anyRow = false;
    for (const r of rows) {
      const nestedKeys = Array.from(r.querySelectorAll<HTMLElement>("[data-setting-key]")).map((el) => el.dataset.settingKey ?? "").join(" ");
      const hay = `${r.dataset.settingKey ?? ""} ${nestedKeys} ${r.textContent ?? ""}`.toLowerCase();
      const hit = hay.includes(qv);
      r.hidden = !hit;
      if (hit) anyRow = true;
    }
    for (const f of folds) {
      if (f.classList.contains("scope-fold")) {
        f.hidden = false;
        if (!f.open) { f.open = true; f.dataset.searchOpen = "1"; }
        continue;
      }
      const innerRows = Array.from(f.querySelectorAll<HTMLElement>(".set-row"));
      const innerHit = innerRows.length
        ? innerRows.some((r) => !r.hidden)
        : (f.textContent ?? "").toLowerCase().includes(qv) || Array.from(f.querySelectorAll<HTMLElement>("[data-setting-key]")).some((el) => (el.dataset.settingKey ?? "").toLowerCase().includes(qv));
      if (innerHit) {
        f.hidden = false;
        if (!f.open) { f.open = true; f.dataset.searchOpen = "1"; }
      } else if (innerRows.length) {
        f.hidden = true;
      }
    }
    const secHit = (pane.dataset.title ?? "").toLowerCase().includes(qv) || (!rows.length && (pane.textContent ?? "").toLowerCase().includes(qv));
    if (secHit && !anyRow) rows.forEach((r) => { r.hidden = false; });
    pane.hidden = !(anyRow || secHit);
  });
  const empty = page.querySelector<HTMLElement>("#settings-no-matches");
  if (page.querySelector("#sec-vault[hidden]")) concealVaultPasswords();
  syncVoiceSettingsDraft();
  if (empty) empty.hidden = !qv || !!page.querySelector(".set-pane:not([hidden])");
}

function foldKeyFor(f: HTMLDetailsElement): string | null {
  const sec = f.closest<HTMLElement>("[data-section]")?.dataset.section;
  if (!sec) return null;
  if (f.classList.contains("scope-fold")) return `${sec}::scope-fold`;
  if (f.dataset.forVoice) return `${sec}::local::${f.dataset.forVoice}`;
  const skEl = f.closest<HTMLElement>("[data-setting-key]");
  if (skEl?.dataset.settingKey) {
    const idx = Array.from(skEl.querySelectorAll<HTMLDetailsElement>("details.adv-fold")).indexOf(f);
    return `${sec}::key::${skEl.dataset.settingKey}::${idx}`;
  }
  const secEl = f.closest<HTMLElement>("[data-section]")!;
  const folds = Array.from(secEl.querySelectorAll<HTMLDetailsElement>("details.adv-fold"))
    .filter((x) => !x.classList.contains("scope-fold") && !x.closest("[data-setting-key]"));
  return `${sec}::sec::${folds.indexOf(f)}`;
}

interface FocusSnapshot {
  selector: string | null;
  focusableIdx: number | null;
  foldSummaryKey: string | null;
  isText: boolean;
  val: string;
  sel: [number | null, number | null] | null;
  kvSnap: { sv: string; rows: { k: string; v: string }[]; disabled: boolean } | null;
}

function captureFocusSnapshot(page: HTMLElement): FocusSnapshot | null {
  const curFocus = document.activeElement as HTMLElement | null;
  if (!curFocus || !page.contains(curFocus)) return null;

  let selector: string | null = null;
  let focusableIdx: number | null = null;
  let foldSummaryKey: string | null = null;
  let kvSnap: FocusSnapshot["kvSnap"] = null;

  const kvHost = curFocus.closest<HTMLElement>("[data-kv][data-sv]");
  const kvLine = curFocus.closest<HTMLElement>(".kv-line");
  if (kvHost?.dataset.sv) {
    const sv = kvHost.dataset.sv;
    const lines = Array.from(kvHost.querySelectorAll<HTMLElement>(".kv-line"));
    const idx = kvLine ? (kvLine.dataset.kvIdx ?? String(lines.indexOf(kvLine))) : "0";
    const addBtn = kvHost.querySelector<HTMLButtonElement>('[data-act="kv-add"]');
    kvSnap = {
      sv,
      disabled: !!addBtn?.disabled,
      rows: lines.map((line) => ({
        k: (line.querySelector<HTMLInputElement>("[data-kv-k]")?.value ?? ""),
        v: (line.querySelector<HTMLInputElement>("[data-kv-v]")?.value ?? ""),
      })),
    };
    const fieldSel = curFocus.hasAttribute("data-kv-k")
      ? "[data-kv-k]"
      : curFocus.hasAttribute("data-kv-v")
        ? "[data-kv-v]"
        : curFocus.dataset.act
          ? `[data-act="${CSS.escape(curFocus.dataset.act)}"]`
          : "";
    if (kvLine && fieldSel) {
      selector = `[data-kv][data-sv="${CSS.escape(sv)}"] .kv-line[data-kv-idx="${CSS.escape(idx)}"] ${fieldSel}`;
    }
  }

  if (!selector) {
    if (curFocus.id) {
      selector = `#${CSS.escape(curFocus.id)}`;
    } else if (curFocus.closest("[data-appearance-editor]")) {
      const attr = curFocus.getAttributeNames().find((key) => key.startsWith("data-vap-"));
      if (attr) selector = `[data-appearance-editor] [${attr}="${CSS.escape(curFocus.getAttribute(attr)!)}"]`;
      else if (curFocus.tagName === "SUMMARY") selector = "[data-appearance-editor] summary";
    } else if (curFocus.dataset.connId && curFocus.dataset.connField) {
      selector = `[data-conn-id="${CSS.escape(curFocus.dataset.connId)}"][data-conn-field="${CSS.escape(curFocus.dataset.connField)}"]`;
    } else if (curFocus.dataset.chipInput) {
      selector = `input[data-chip-input="${CSS.escape(curFocus.dataset.chipInput)}"]`;
    } else if (curFocus.dataset.vcfg) {
      selector = `[data-vcfg="${CSS.escape(curFocus.dataset.vcfg)}"]`;
    } else if (curFocus.dataset.act) {
      const parts = [`[data-act="${CSS.escape(curFocus.dataset.act)}"]`];
      for (const attr of ["sv", "sec", "scope", "val", "chip", "recipe", "tab", "v", "id", "name", "pack", "action"] as const) {
        const val = curFocus.dataset[attr];
        if (val) parts.push(`[data-${attr}="${CSS.escape(val)}"]`);
      }
      const secEl = curFocus.closest<HTMLElement>("[data-section]");
      selector = (secEl?.dataset.section ? `[data-section="${CSS.escape(secEl.dataset.section)}"] ` : "") + parts.join("");
    } else if (curFocus.dataset.sv) {
      const skEl = curFocus.closest<HTMLElement>("[data-setting-key]");
      const svSel = `${curFocus.localName}[data-sv="${CSS.escape(curFocus.dataset.sv)}"]`;
      selector = skEl?.dataset.settingKey
        ? `[data-setting-key="${CSS.escape(skEl.dataset.settingKey)}"] ${svSel}`
        : svSel;
    } else if (curFocus.tagName === "SUMMARY") {
      const fold = curFocus.closest<HTMLDetailsElement>("details.adv-fold");
      foldSummaryKey = fold ? foldKeyFor(fold) : null;
    } else {
      const skEl = curFocus.closest<HTMLElement>("[data-setting-key]");
      if (skEl?.dataset.settingKey) {
        const focusables = Array.from(skEl.querySelectorAll<HTMLElement>("input,textarea,select,button,summary,[tabindex]"));
        const idx = focusables.indexOf(curFocus);
        if (idx >= 0) {
          selector = `[data-setting-key="${CSS.escape(skEl.dataset.settingKey)}"]`;
          focusableIdx = idx;
        }
      }
    }
  }

  const isText = curFocus instanceof HTMLInputElement || curFocus instanceof HTMLTextAreaElement;
  let val = "";
  let sel: [number | null, number | null] | null = null;
  if (isText) {
    val = (curFocus as HTMLInputElement | HTMLTextAreaElement).value;
    try {
      sel = [
        (curFocus as HTMLInputElement | HTMLTextAreaElement).selectionStart,
        (curFocus as HTMLInputElement | HTMLTextAreaElement).selectionEnd,
      ];
    } catch {
      sel = null;
    }
  }
  return { selector, focusableIdx, foldSummaryKey, isText, val, sel, kvSnap };
}

const settingsContext = () => JSON.stringify([state.projectId, state.worktree, scope()]);

export function renderSettings(page: HTMLElement): void {
  const cur = activeSec();
  const before = page.querySelector<HTMLElement>(".settings-main");
  const nav = page.querySelector<HTMLElement>(".sr-nav");
  const sameSection = page.dataset.settingsSection === cur;
  const scroll = sameSection ? before?.scrollTop ?? 0 : 0;
  const railTop = nav?.scrollTop ?? 0, railLeft = nav?.scrollLeft ?? 0;
  page.dataset.settingsSection = cur;
  // Sidebar and command shortcuts open the requested section even if a previous
  // settings page had a search filter.
  if (!page.dataset.settingsContext || !sameSection) searchQ = "";
  const context = settingsContext();
  const sameContext = page.dataset.settingsContext === context;
  page.dataset.settingsContext = context;
  if (!sameContext) { hookOut = {}; customModelMode = null; }
  const covered = new Set(SECTIONS.flatMap((s) => s.ui));
  const orphans = [...new Set(PARITY_SETTINGS.map((s) => s.uiSection))].filter((u) => !covered.has(u));
  const secs = orphans.length
    ? [...SECTIONS.slice(0, -1), { id: "other", group: "Advanced (Developers)", title: "More settings", blurb: "", ui: orphans }, SECTIONS[SECTIONS.length - 1]]
    : SECTIONS;

  const sectionHtml = (s: Sec) => {
    let inner = "";
    if (s.id === "connectors") inner = connectorAccessHtml() + `<div class="setting-group set-services"><h3>Service connections</h3><p>Connecting a service and granting a model access are separate actions.</p>${connectorsSettingsHtml()}</div>`;
    else if (s.id === "github") inner = githubSettingsHtml();
    else if (s.id === "voice") inner = voiceSettingsHtml();
    else if (s.id === "companion") inner = companionSettingsHtml();
    else if (s.id === "vault") inner = vaultSettingsHtml();
    else if (s.id === "parity") inner = `<div id="parity-box"></div>`;
    else {
      const items = defs(s.ui);
      if (s.id === "general") inner = generalSectionHtml(items);
      else if (s.id === "extensions") inner = cliSectionHtml(items);
      else if (s.id === "shield") inner = shieldSectionHtml(items);
      else if (s.id === "hooks") inner = hooksSectionHtml(items);
      else if (s.id === "git") inner = gitSectionHtml(items);
      else if (s.id === "browser") inner = browserSectionHtml(items);
      else if (s.id === "workspace") inner = workspaceSectionHtml(items);
      else if (s.id === "appearance") inner = appearanceSectionHtml(items);
      else if (s.id === "providers") inner = `${inferenceHtml()}${sectionExtras(s.id)}${scopeFoldHtml(s)}${settingGroup("Build capacity",items)}`;
      else inner = `<div class="hline-card">${items.map(control).join("")}</div>${sectionExtras(s.id)}`;
    }
    const appearance = s.id === "appearance" ? `<div class="set-row" data-appearance-editor>${appearanceEditorHtml()}</div>` : "";
    const headingInfo = s.id === "appearance" ? `<span class="settings-device">${icon("monitor",15)} This computer</span>`
      : s.id === "voice" ? `<span class="settings-device">${icon("monitor",15)} All projects</span>`
      : s.id !== "providers" ? scopeFoldHtml(s) : "";
    const scopeAfter = s.id === "appearance" ? scopeFoldHtml(s) : "";
    return `<section class="set-pane" id="sec-${s.id}" aria-labelledby="settings-h-${s.id}" data-section="${s.id}" data-title="${esc(s.title)}" ${!searchQ.trim() && cur !== s.id ? "hidden" : ""}>
      <div class="set-pane-head"><h2 id="settings-h-${s.id}">${esc(s.title)}</h2>${headingInfo}<p>${esc(s.blurb)}</p></div>${appearance}${scopeAfter}${inner}</section>`;
  };

  const railHtml = GROUPS.map((g) => {
    const items = secs.filter((s) => s.group === g);
    return items.length ? `<div class="sr-grp" role="group" aria-label="${esc(g)}">${items.map((s) => `<button type="button" class="sr-btn ${cur === s.id ? "on" : ""}" data-act="sec-jump" aria-controls="sec-${s.id}" aria-current="${cur === s.id}" data-sec="${s.id}">${icon(SECTION_ICONS[s.id] ?? "grid",17)}${esc(s.title)}</button>`).join("")}</div>` : "";
  }).join("");

  const savedFolds = new Map<string, boolean>();
  page.querySelectorAll<HTMLDetailsElement>("details.adv-fold").forEach((f) => {
    const fk = foldKeyFor(f);
    if (fk && f.dataset.searchOpen !== "1") savedFolds.set(fk, f.open);
  });
  const chipDrafts = new Map<string, string>();
  if (sameContext) page.querySelectorAll<HTMLInputElement>("input[data-chip-input]").forEach((inp) => {
    if (inp.dataset.chipInput && inp.value) chipDrafts.set(inp.dataset.chipInput, inp.value);
  });
  const focusSnap = sameContext ? captureFocusSnapshot(page) : null;

  page.innerHTML = `<header class="settings-bar"><h1>Settings</h1>
    <button type="button" class="wb-btn" data-act="settings-close" aria-label="Close settings" title="Close settings (Esc)">${icon("x",22)}</button>
    </header><div class="settings-page settings-shell">
    <aside class="settings-rail" aria-label="Settings categories">
      <div class="sr-search-wrap">${icon("search", 17)}<input class="field" id="settings-search" type="search" placeholder="Search settings" aria-label="Search settings" value="${esc(searchQ)}"></div>
      <div class="sr-nav">${railHtml}</div>
    </aside>
    <div class="settings-main">
      ${settingsReady() ? "" : '<div role="status">Settings unavailable. <button class="btn-sec btn-sm" data-act="reload-settings">Reload settings</button></div>'}
      <div role="status" id="settings-no-matches" hidden>No matching settings. Try another name or clear the search.</div>
      ${secs.map(sectionHtml).join("")}
    </div></div>`;
  const pb = $("#parity-box", page); if (pb) pb.innerHTML = parityHtml();

  if (focusSnap?.kvSnap) {
    const kvHost = page.querySelector<HTMLElement>(`[data-kv][data-sv="${CSS.escape(focusSnap.kvSnap.sv)}"]`);
    if (kvHost) {
      const addBtnRow = kvHost.querySelector(".btn-row");
      kvHost.querySelectorAll(".kv-line").forEach((n) => n.remove());
      const disAttr = focusSnap.kvSnap.disabled ? "disabled" : "";
      focusSnap.kvSnap.rows.forEach((r, idx) => {
        const row = document.createElement("div");
        row.className = "kv-line";
        row.dataset.kvIdx = String(idx);
        row.innerHTML = `<input class="field mono" data-kv-k value="${esc(r.k)}" aria-label="Variable name" placeholder="NAME"><input class="field mono" data-kv-v value="${esc(r.v)}" aria-label="Value" placeholder="value"><button class="x-btn" data-act="kv-del" aria-label="Remove variable" ${disAttr}>${icon("x", 12)}</button>`;
        kvHost.insertBefore(row, addBtnRow);
      });
    }
  }
  chipDrafts.forEach((val, sv) => {
    const inp = page.querySelector<HTMLInputElement>(`input[data-chip-input="${CSS.escape(sv)}"]`);
    if (inp) inp.value = val;
  });
  if (savedFolds.size) {
    page.querySelectorAll<HTMLDetailsElement>("details.adv-fold").forEach((f) => {
      const fk = foldKeyFor(f);
      if (fk && savedFolds.has(fk)) f.open = savedFolds.get(fk)!;
    });
  }

  applySearchFilter(page);
  const details = page.querySelector<HTMLElement>(".settings-main")!;
  const rail = page.querySelector<HTMLElement>(".sr-nav")!;
  details.scrollTop = scroll;
  rail.scrollTop = railTop;
  rail.scrollLeft = railLeft;
  if(!sameSection) rail.querySelector(".sr-btn.on")?.scrollIntoView({block:"nearest",inline:"nearest"});

  if (focusSnap) {
    let el: HTMLElement | null = null;
    if (focusSnap.foldSummaryKey) {
      for (const f of Array.from(page.querySelectorAll<HTMLDetailsElement>("details.adv-fold"))) {
        if (foldKeyFor(f) === focusSnap.foldSummaryKey) {
          el = f.querySelector("summary");
          break;
        }
      }
    } else if (focusSnap.selector) {
      const target = page.querySelector<HTMLElement>(focusSnap.selector);
      if (target && focusSnap.focusableIdx !== null) {
        const focusables = Array.from(target.querySelectorAll<HTMLElement>("input,textarea,select,button,summary,[tabindex]"));
        el = focusables[focusSnap.focusableIdx] ?? null;
      } else {
        el = target;
      }
    }
    if (el && page.contains(el) && !el.closest("[hidden]")) {
      if (focusSnap.isText && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) {
        if (!el.readOnly && !el.disabled && el.id !== "voice-inline-key" && el.type !== "file" && el.type !== "checkbox" && el.type !== "radio") {
          el.value = focusSnap.val;
        }
        el.focus({ preventScroll: true });
        if (focusSnap.sel && focusSnap.sel[0] !== null && focusSnap.sel[1] !== null && el.value.length >= focusSnap.sel[1]) {
          try { el.setSelectionRange(focusSnap.sel[0], focusSnap.sel[1]); } catch { /* input type may disallow selection */ }
        }
      } else {
        el.focus({ preventScroll: true });
      }
    }
  }
}

async function loadSettingsExtras(): Promise<void> {
  const [p, s] = await Promise.all([
    tryGet<{ providers: Provider[] }>("/api/providers", { providers: [] }),
    tryGet<SysInfo | null>("/api/system/info", null),
  ]);
  providers = p.providers; quota = state.quota; sys = s;
  if (state.view === "settings") rerender();
}
function rerender(): void { const page = document.getElementById("page"); if (page && state.view === "settings") { const st = page.scrollTop; renderSettings(page); page.scrollTop = st; } }

function collect(sv: string): unknown {
  const d = PARITY_SETTINGS.find((s) => s.key === sv)!;
  // Reset and preset buttons also carry data-sv. Only read the actual field.
  const node = document.querySelector<HTMLElement>(`[data-setting-key="${CSS.escape(sv)}"] :is(input,select,textarea,[data-kv])[data-sv="${CSS.escape(sv)}"]`)!;
  switch (d.type) {
    case "string_array":
    case "hook_array":
      return (node as HTMLTextAreaElement).value.split("\n").map((l) => l.trim()).filter(Boolean);
    case "integer": {
      return (node as HTMLInputElement).valueAsNumber;
    }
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

async function commit(sv: string, value: unknown): Promise<void> {
  if (value === undefined) return;
  const d = PARITY_SETTINGS.find((s) => s.key === sv)!;
  if (sv === "model" && typeof value === "string") {
    if (!value.trim()) { toast("Enter a model ID or choose a model from the list.", true); rerender(); return; }
    value = value.trim();
  }
  if ((d.type === "integer" || d.type === "integer_nullable") && value !== null && !Number.isSafeInteger(value)) {
    toast("Enter a whole number.", true); rerender(); return;
  }
  if (d.key === "autoCompact.windowTokens" && typeof value === "number" && value < 4000) {
    toast("Enter at least 4,000 tokens or leave it blank.", true); rerender(); return;
  }
  if (d.key === "cleanupPeriodDays" && (typeof value !== "number" || value < 1)) { toast("Keep old history for at least 1 day.", true); rerender(); return; }
  if (d.key === "ramHeavyBuildCap" && (typeof value !== "number" || value < 1 || value > 64)) { toast("Choose between 1 and 64 heavy tasks.", true); rerender(); return; }
  if (d.key === "autoCompact.windowPercent" && (typeof value !== "number" || value < 10 || value > 98)) { toast("Pick a percentage between 10 and 98.", true); rerender(); return; }
  if (d.type === "hook_array" && Array.isArray(value)) {
    // A line edit must not strip a saved matcher, timeout or disabled state.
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
        // A single changed line can be paired with its original command.
        value = matches.map((entry, i) => entry ?? { ...unused[0], command: lines[i] });
      } else {
        value = matches.map((entry, i) => entry ?? lines[i]);
      }
    }
  }
  await saveSetting(scopeFor(d), sv, value);
  rerender();
}

async function addChipValue(sv: string, rawVal: string): Promise<void> {
  const val = rawVal.trim();
  if (!val) return;
  const d = PARITY_SETTINGS.find((s) => s.key === sv);
  if (!d) return;
  const sc = scopeFor(d);
  const own = asStringList(layerValue(d, sc));
  if (own.includes(val)) { toast(`"${val}" is already in this list.`); return; }
  await saveSetting(sc, sv, [...own, val]);
  rerender();
}

export function initSettingsView(): void {
  document.addEventListener("input", e => {
    const field = e.target as HTMLInputElement;
    if (field.id !== "archive-filter") return;
    const query = field.value.trim().toLocaleLowerCase();
    for (const row of $$(".saved-chats .set-row")) row.hidden = !row.firstElementChild?.textContent?.toLocaleLowerCase().includes(query);
  });
  on("threads", () => {
    if (state.view === "settings" && $(".saved-chats")) rerender();
  });
  acts["restore-chat"] = async b => {
    const t = state.threads.find(t => t.id === b.dataset.id && t.archived);
    if (!t || b.hasAttribute("disabled")) return;
    const project = state.projects.find(p => p.id === t.projectId);
    if (project?.archived) { toast("Restore the project first to reopen this chat.", true); return; }
    b.setAttribute("disabled","");
    const before = state.threadId;
    const ok = await patchThread(t.id, {archived:false});
    b.removeAttribute("disabled");
    if (!ok || state.view !== "settings" || before !== state.threadId || activeSec() !== "general") return;
    state.sb.archivedOnly = false;
    persist();
    await openThread(t.id);
  };
  initializeAppearance();
  initConnectorAccess();
  let returnTo: HTMLElement | null = null;
  let showing = false;
  const close = (restoreComposer = false) => {
    if(state.view !== "settings")return;
    state.view = "chat";
    emit("nav");
    const opener = !restoreComposer && returnTo?.isConnected && !returnTo.closest("[inert]") && returnTo.getClientRects().length ? returnTo : $("#prompt");
    opener?.focus({preventScroll:true});
    returnTo = null;
  };
  acts["settings-close"] = () => close();
  document.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    if(target.id === "settings-layer")close();
    else if(state.view !== "settings")returnTo = target.closest<HTMLElement>('[data-act="open-set-sec"],[data-act="nav"][data-view="settings"]');
  },true);
  document.addEventListener("keydown",(event)=>{
    if(state.view!=="settings" || event.defaultPrevented || event.isComposing ||
      document.querySelector(".overlay-bg,dialog[open],.pop,.menu.open"))return;
    const layer = document.getElementById("settings-layer");
    if(!layer || layer.hidden)return;
    if(event.key === "Escape"){
      event.preventDefault();
      close(true);
    }else if(event.key === "Tab"){
      const focusable=Array.from(layer.querySelectorAll<HTMLElement>('button,input,textarea,select,summary,a[href],[tabindex]'))
        .filter(node=>node.tabIndex>=0 && !node.matches(":disabled") && node.getClientRects().length);
      const first=focusable[0],last=focusable.at(-1);
      if(!layer.contains(document.activeElement) || document.activeElement===(event.shiftKey?first:last)){
        event.preventDefault();
        (event.shiftKey?last:first)?.focus();
      }
    }
  });
  on("nav", () => {
    if (state.view === "settings") {
      if(!showing) {
        showing=true;
        const selector = window.matchMedia("(pointer:coarse)").matches ? '[data-act="settings-close"]' : "#settings-search";
        document.querySelector<HTMLElement>(selector)?.focus({preventScroll:true});
      }
      state.settingsSection = activeSec();
      if (activeSec() === "providers") void loadQuota(false);
      void loadSettingsExtras(); void refreshVoice(); void loadCaps();
      void refreshGithubStatus(); void refreshVaultData(); void refreshConnectors();
    }else {
      showing=false;
      resetVoiceSettingsDraft();
    }
  });
  for (const t of ["settings", "commands", "voice", "native", "github", "vault", "connectors"]) on(t, rerender);
  on("quota", () => { quota = state.quota; if (activeSec() === "providers" || searchQ) rerender(); });
  acts["reload-settings"] = () => loadSettings();
  acts["set-lang"] = (b) => { setLang(b.dataset.l as "en" | "es"); rerender(); };
  acts["scope"] = (b) => { state.settingsScope = b.dataset.scope as Scope; rerender(); };
  acts["reset-setting"] = async (b) => {
    const sv = b.dataset.sv;
    if (!sv) return;
    const d = PARITY_SETTINGS.find((s) => s.key === sv);
    const sc = (b.dataset.scope as Scope | undefined) || (d ? scopeFor(d) : scope());
    if (!sc || sc === "global") return;
    await resetSetting(sc, sv);
    rerender();
  };
  acts["sec-jump"] = (b) => {
    state.settingsSection = b.dataset.sec!;
    if (activeSec() === "providers") void loadQuota(false);
    searchQ = "";
    const inp = document.getElementById("settings-search") as HTMLInputElement | null;
    if (inp) inp.value = "";
    const page = document.getElementById("page");
    if (page) {
      page.querySelectorAll<HTMLElement>(".sr-btn").forEach((x) => {
        const active = x.dataset.sec === b.dataset.sec;
        x.classList.toggle("on", active);
        x.setAttribute("aria-current",String(active));
      });
      page.dataset.settingsSection = activeSec();
      applySearchFilter(page);
      page.scrollTop = 0;
      page.querySelector<HTMLElement>(".settings-main")!.scrollTop = 0;
    }
    const vtab = b.dataset.vaultTab;
    if (vtab === "keys" || vtab === "passwords") openVaultTab(vtab);
  };
  acts["model-mode"] = (b) => { customModelMode = b.dataset.custom !== "0"; rerender(); };
  acts["set-bool"] = (b) => { const isOn = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(isOn)); void commit(b.dataset.sv!, isOn); };
  acts["set-enum"] = (b) => void commit(b.dataset.sv!, b.dataset.val);

  acts["safety-preset"] = async (b) => {
    const preset = SAFETY_PRESETS.find((p) => p.id === b.dataset.val);
    if (!preset) return;
    const shieldDef = PARITY_SETTINGS.find((s) => s.key === "shieldMode");
    const sc = shieldDef ? scopeFor(shieldDef) : scope();
    if (preset.id === "Full Auto") {
      const context = settingsContext();
      const target = sc === "global" ? "all projects" : sc === "project" ? "this project" : "this project on this computer";
      if (!await confirmBox("Make Full Auto the default?", `New chats in ${target} can run tools and change files without asking for approval.`, "Enable Full Auto")) return;
      if (state.view !== "settings" || context !== settingsContext()) return;
    }
    await saveSettingsBatch(sc, { shieldMode: preset.id }, preset.toast);
    rerender();
  };

  acts["safety-chip"] = async (b) => {
    const chip = SAFETY_CHIPS.find((c) => c.id === b.dataset.chip);
    if (!chip) return;
    const def = PARITY_SETTINGS.find((s) => s.key === chip.key)!;
    const sc = scopeFor(def);
    const own = asStringList(layerValue(def, sc));
    const eff = asStringList(effectiveOf(def).value);
    const isActive = chip.rules.some((r) => eff.includes(r));
    if (isActive) {
      if (chip.protectedDefault) {
        toast("The built-in .env rule stays in the tool review list.");
        return;
      }
      const next = own.filter((x) => !chip.rules.includes(x));
      if (next.length === own.length) {
        toast("That rule is set in another scope. Switch scope above to change it.");
        return;
      }
      await saveSetting(sc, chip.key, next);
    } else {
      const next = [...new Set([...own, ...chip.rules])];
      await saveSetting(sc, chip.key, next);
    }
    rerender();
  };

  acts["auto-recipe"] = async (b) => {
    const recipe = AUTO_RECIPES.find((r) => r.id === b.dataset.recipe);
    if (!recipe) return;
    const def = PARITY_SETTINGS.find((s) => s.key === recipe.key)!;
    const sc = scopeFor(def);
    const entries = layerValue(def, sc);
    const own = Array.isArray(entries) ? entries : [];
    const eff = asStringList(effectiveOf(def).value);
    if (eff.includes(recipe.command)) {
      const next = own.filter((x) => (typeof x === "string" ? x : x?.command) !== recipe.command);
      if (next.length === own.length) {
        toast("That automation is saved in another scope. Switch scope above to remove it.");
        return;
      }
      await saveSetting(sc, recipe.key, next);
    } else {
      await saveSetting(sc, recipe.key, [...own, recipe.command]);
    }
    rerender();
  };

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
    rerender();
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
    rerender();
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
  acts["hook-test"] = async (b) => {
    const sv = b.dataset.sv!; const cmd = (collect(sv) as string[])[0];
    if (!cmd) { toast("Add a command first.", true); return; }
    const context = settingsContext();
    try {
      const r = await post<any>("/api/hooks/test", { projectId: state.projectId, worktree: state.worktree, event: sv.replace("hooks.", ""), command: cmd });
      if (context !== settingsContext()) return;
      hookOut[sv] = `exit ${r.exitCode}${r.blocked ? " (blocked)" : ""}\n${r.stdout ?? ""}${r.stderr ?? ""}`;
    } catch (e) {
      if (context !== settingsContext()) return;
      hookOut[sv] = (e as Error).message;
    }
    rerender();
  };
  acts["run-setup"] = async (button) => {
    if (!state.projectId) { toast("Open a project folder first.", true); return; }
    if (sdata.effective.hooks?.disableAllHooks) { toast("Setup is paused in Automations.", true); return; }
    button.setAttribute("disabled", "");
    try {
      const r = await post<{ results: { exitCode: number }[] }>(`/api/projects/${state.projectId}/setup-scripts/run`, { worktree: state.worktree });
      const failed = r.results.filter((result) => result.exitCode !== 0).length;
      if (!r.results.length) toast("No setup commands ran. Check Automations.", true);
      else if (failed) toast(`${failed} of ${r.results.length} setup steps failed. Check Automations.`, true);
      else toast(`Setup finished (${r.results.length} step${r.results.length === 1 ? "" : "s"}).`);
    } catch (e) { toast((e as Error).message, true); }
    finally { button.removeAttribute("disabled"); }
  };
  acts["detect-local"] = async () => { try { endpoints = (await post<any>("/api/providers/detect-local")).endpoints; rerender(); } catch (e) { toast((e as Error).message, true); } };
  acts["refresh-quota"] = async () => { try { const r = await post<Quota>("/api/quota/refresh", {}); quota = r; state.quota = r; emit("quota"); rerender(); toast("Plan usage refreshed."); } catch (e) { toast((e as Error).message, true); } };
  acts["run-doctor"] = async () => { try { doctor = await get("/api/doctor"); rerender(); } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "The health check needs the engine." : (e as Error).message, true); } };

  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.id === "settings-search") {
      searchQ = t.value;
      const page = document.getElementById("page");
      if (page && state.view === "settings") {
        applySearchFilter(page);
        page.querySelector<HTMLElement>(".settings-main")!.scrollTop = 0;
      }
    } else if (t.dataset?.sv === "statusLine" && state.view === "settings") {
      const p = document.querySelector<HTMLElement>('[data-testid="statusline-preview"]');
      if (p) p.textContent = `Preview: ${expandStatusLine(t.value)}`;
    }
  });
  document.addEventListener("change", (e) => {
    if ((e.target as HTMLElement).id === "usage-period" && state.view === "settings") {
      usagePeriod = (e.target as HTMLSelectElement).value === "all" ? "all" : "lastDay";
      rerender();
      return;
    }
    const t = e.target as HTMLElement; const sv = t.dataset?.sv ?? (t.closest("[data-kv]") as HTMLElement | null)?.dataset.sv;
    if (!sv || state.view !== "settings" || t.matches("button")) return;
    if (sv === "model" && (t as HTMLSelectElement).value === "__custom__") { customModelMode = true; rerender(); return; }
    if (sv === "model") customModelMode = null;
    void commit(sv, collect(sv));
  });
  document.addEventListener("keydown", (e) => {
    const t = e.target as HTMLElement;
    if (e.key === "Enter" && state.view === "settings") {
      if (t.matches("input[data-chip-input]")) {
        e.preventDefault();
        const inp = t as HTMLInputElement;
        const sv = inp.dataset.chipInput!;
        const val = inp.value.trim();
        if (val) { inp.value = ""; void addChipValue(sv, val); }
      } else if (t.matches("input[data-sv],input[data-kv-k],input[data-kv-v]")) {
        (t as HTMLInputElement).blur();
      }
    }
  });
}
