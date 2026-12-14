import { spokenField } from "../field-mic";
import { esc, icon, $$ } from "../dom";
import { state, toast } from "../state";
import { post } from "../api";
import { acts } from "../actions";
import { confirmBox } from "../overlays";
import { PARITY_SETTINGS, PARITY_COMMANDS, type SettingDef } from "../generated/parity";
import {
  sdata, effectiveOf, layerValue, saveSetting, saveSettingsBatch, scopeAllowed, scopeLabel, readKey,
} from "../settings-store";
import type { Scope } from "../types";
import { companionSettingsHtml } from "../companion";
import { connectorAccessHtml } from "../connector-access";
import { connectorsSettingsHtml } from "../connectors-view";
import {
  type ConnSubTab, settingsState, scope, scopeFor, settingsContext, settingDefFor,
  asStringList, prec, overrideControls, control, settingGroup, advancedGroup, collect, rerenderSettings,
} from "./shared";
import { healthCheckHtml } from "./providers";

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
    desc: "Ask for approval before editing files or running commands.",
    toast: "Saved Careful as the default for new chats.",
  },
  {
    id: "Balanced",
    title: "Balanced",
    desc: "Edits project files freely, asks before risky or external steps.",
    toast: "Saved Balanced as the default for new chats.",
  },
  {
    id: "Full Auto",
    title: "Full Auto",
    desc: "Runs tools and computer actions without stopping for approval.",
    toast: "Saved Full Auto as the default for new chats.",
  },
  {
    id: "Plan",
    title: "Plan only",
    desc: "Explores and writes a plan for you to review without editing files.",
    toast: "Saved Plan only as the default for new chats.",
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
  { id: "setup-install", title: "Install dependencies", desc: "When setting up a new worktree", key: "hooks.Setup", command: "npm install" },
];

export function connectorsSectionHtml(items: SettingDef[]): string {
  const policy = items.filter((d) => d.key === "cliInheritance.strictMcpConfig");
  const sources = items.filter((d) => !policy.includes(d));
  const tabs: { id: ConnSubTab; label: string }[] = [
    { id: "apps", label: "Connected Apps" },
    { id: "mcp", label: "AI Tool Servers (MCP)" },
    { id: "cli", label: "CLI Tool Sharing" },
  ];
  return `<div class="conn-tabs" role="tablist" aria-label="Connections and tools sections">
    ${tabs.map((t) => `<button type="button" role="tab" aria-selected="${settingsState.connSubTab === t.id}" class="${settingsState.connSubTab === t.id ? "on" : ""}" data-act="conn-subtab" data-tab="${t.id}">${esc(t.label)}</button>`).join("")}
  </div>
  <div class="conn-tab-panel" data-conn-panel="apps" ${settingsState.connSubTab === "apps" ? "" : "hidden"}>
    ${connectorsSettingsHtml()}
  </div>
  <div class="conn-tab-panel" data-conn-panel="mcp" ${settingsState.connSubTab === "mcp" ? "" : "hidden"}>
    ${connectorAccessHtml()}
  </div>
  <div class="conn-tab-panel" data-conn-panel="cli" ${settingsState.connSubTab === "cli" ? "" : "hidden"}>
    <div class="hline-card">
      ${settingGroup("Reuse tools from your signed-in CLIs", sources)}
      ${policy.map(control).join("")}
    </div>
  </div>`;
}

export function safetyAndWorktreesHtml(items: SettingDef[]): string {
  const shieldDef = items.find((d) => d.key === "shieldMode")!;
  const sc = scopeFor(shieldDef);
  const effShield = String(effectiveOf(shieldDef).value ?? "Balanced");
  const shieldBadge = overrideControls(shieldDef, sc) || prec(effectiveOf(shieldDef).from);
  const dis = scopeAllowed(shieldDef, sc) ? "" : "disabled";

  const presetCards = SAFETY_PRESETS.map((p) => {
    const on = effShield === p.id;
    return `<button type="button" class="preset-card ${on ? "on" : ""}" data-act="safety-preset" data-val="${esc(p.id)}" aria-pressed="${on}" ${dis}>
      <div class="preset-t"><span class="set-radio" aria-hidden="true"></span>${esc(p.title)} ${p.id === "Balanced" ? "<small>Recommended</small>" : ""}</div>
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

  const sandboxRest = items.filter((d) => d.uiSection === "shield" && d.key !== "shieldMode" && !d.key.startsWith("permissions."));
  const worktreePrimary = items.filter((d) => d.key === "worktreeInclude");
  const gitCredits = items.filter((d) => ["gitAttribution.enabled", "includeGitInstructions"].includes(d.key));
  const gitAdvanced = items.filter((d) => (d.uiSection === "git" || d.uiSection === "worktrees") && !worktreePrimary.includes(d) && !gitCredits.includes(d));
  const hookItems = items.filter((d) => d.uiSection === "hooks");
  const disableDef = hookItems.find((d) => d.key === "hooks.disableAllHooks");
  const hookDefs = hookItems.filter((d) => d.key !== "hooks.disableAllHooks");
  const activeHookCount = hookDefs.reduce((n, d) => n + asStringList(effectiveOf(d).value).length, 0);

  const recipes = AUTO_RECIPES.map((r) => {
    const def = PARITY_SETTINGS.find((s) => s.key === r.key)!;
    const eff = asStringList(effectiveOf(def).value);
    const on = eff.includes(r.command);
    return `<button type="button" class="set-recipe" data-act="auto-recipe" data-recipe="${esc(r.id)}" aria-pressed="${on}">
      <span><strong>${esc(r.title)}</strong><small>${esc(r.desc)}</small></span>
      <code>${esc(r.command)}</code><span class="set-recipe-action">${on ? icon("check", 14) + " Saved" : icon("plus", 14) + " Add"}</span>
    </button>`;
  }).join("");

  const hooksInner = `<div class="hline-card">
    <div class="hrow set-row stack">
      <div class="txt"><div class="t">Suggested commands</div><div class="s">Save a quick command to a workspace event. Manual checks run when you click Run first command.</div></div>
      <div class="set-recipes">${recipes}</div>
    </div>
    ${disableDef ? control(disableDef) : ""}
    <div class="hrow stack" style="padding:12px 0">
      <details class="adv-fold"><summary>Commands by event (${activeHookCount} saved)</summary>
        <div style="margin-top:8px">${hookDefs.map(control).join("")}</div>
      </details>
    </div>
  </div>`;

  return `<div class="hline-card">
    <div class="hrow set-row stack" data-setting-key="shieldMode" data-testid="${esc(shieldDef.testId)}">
      <div class="txt"><div class="t">Default for new chats ${shieldBadge}</div><div class="s">Choose how much freedom helpers get before asking for your OK.</div></div>
      <div class="preset-grid">${presetCards}</div>
    </div>
    <div class="hrow set-row stack">
      <div class="txt"><div class="t">Quick safety rules</div><div class="s">Tool review checks .env rules automatically. Other rules are passed as preferences to your provider.</div></div>
      <div class="chip-row">${chipHtml}</div>
      <details class="adv-fold"><summary>Custom permission rules</summary>
        <div class="s" style="margin-bottom:8px">One rule per line, such as <span class="mono">Bash(npm test *)</span> or <span class="mono">Read(**/.env)</span>.</div>
        <div class="rule-cols">${col("allow")}${col("ask")}${col("deny")}</div>
      </details>
    </div>
    ${settingGroup("Worktrees & setup", worktreePrimary)}
    <div class="set-link-row set-row">
      ${icon("term", 18)}<div><strong>Project setup script</strong><p>${sdata.effective.hooks?.disableAllHooks
        ? "Setup scripts are currently paused in Automations below." : "Run the saved setup commands in this project folder."}</p></div>
      <button type="button" class="btn-sec btn-sm" data-act="run-setup">Run setup now</button>
    </div>
    ${settingGroup("Git commits & review requests", gitCredits)}
    ${advancedGroup("File & network boundaries", sandboxRest)}
    ${advancedGroup("Git labels & shared caches", gitAdvanced)}
    ${advancedGroup(`Automations & lifecycle scripts (${activeHookCount} saved)`, [], hooksInner, "hooks")}
  </div>`;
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
  return `<div class="hrow set-row stack"><div class="txt"><div class="t">Active variables</div><div class="s">What helpers see when they run commands. Real API keys belong in Vault &amp; Passwords instead.</div></div>
    <div class="kv-table">${rows.map((r) => `<div class="ctx-kv"><span class="k mono">${esc(r.k)}</span><span class="v">${esc(/key|token|secret|pass/i.test(r.k) ? "••••••" : r.v)} ${r.layers.map((l, i) => `<span class="prec ${i === r.layers.length - 1 ? l : "dim"}">${esc(scopeLabel(l))}</span>`).join("")}</span></div>`).join("") || '<div class="s">No variables added yet.</div>'}</div></div>`;
}

export function workspaceSystemHtml(items: SettingDef[]): string {
  const projFiles = items.filter((d) => ["respectGitignore", "cleanupPeriodDays"].includes(d.key));
  const schedItems = items.filter((d) => d.key === "cronTz");
  const envDef = items.find((d) => d.key === "env");
  const envCount = envDef ? Object.keys((effectiveOf(envDef).value as Record<string, unknown>) ?? {}).length : 0;
  const webPrimary = items.filter((d) => ["browser.allowlist", "browser.linkHandling", "browser.saveHistory"].includes(d.key));
  const atlasDef = items.find((d) => d.key === "injectWorkbenchContext") ?? settingDefFor("injectWorkbenchContext")!;
  const memoryPrimary = [atlasDef, ...items.filter((d) => ["autoCompact.enabled", "autoMemoryEnabled"].includes(d.key))];
  const browserMemoryAdv = items.filter((d) => ["browser.downloadsPath", "autoCompact.windowPercent", "autoCompact.windowTokens"].includes(d.key));

  return `<div class="hline-card">
    ${settingGroup("Project files", projFiles)}
    ${settingGroup("Scheduling", schedItems)}
    ${settingGroup("Built-in browser", webPrimary)}
    ${settingGroup("AI context & chat memory", memoryPrimary)}
    ${advancedGroup("Downloads & memory limits", browserMemoryAdv)}
    ${envDef ? advancedGroup(`Environment variables (${envCount} active)`, [envDef], envMerged()) : ""}
    ${advancedGroup("Labs · Coming soon (Phone Companion)", [], `<div style="padding-top:8px">${companionSettingsHtml()}</div>`, "companion")}
    ${advancedGroup("Developer diagnostics", [], `<div id="parity-box" style="padding-top:8px"></div>`, "parity")}
  </div>`;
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
    <div><strong>${count - absent} of ${count}</strong><span>${absent ? `${absent} missing` : icon("check", 14) + " All registered"}</span></div>
  </div>`;
  return `<div class="setting-group">
    <h3>System check</h3>
    ${entry("Settings", total, missing.length, "All registered settings controls across the 9 Settings pages.")}
    ${entry("Quick actions", PARITY_COMMANDS.length, missingCmd.length, `Built-in commands in the / menu.${custom ? ` ${custom} custom commands added.` : ""}`)}
    ${[...missing.map((m) => m.key), ...missingCmd.map((c) => c.name)].map((name) => `<p class="set-row">Missing · ${esc(name)}</p>`).join("")}
  </div>
  <div class="setting-group"><h3>Local engine</h3>
    <div class="set-link-row set-row">${icon("monitor", 19)}
      <div><strong>Engine status</strong><p>${state.demo ? "Sample demo data" : state.live ? "Connected on this computer" : "Start the local engine to run checks"}</p></div>
      <span class="prov-acct-status ${state.live ? "is-ok" : ""}"><span class="dot6 ${state.live ? "green" : "dim"}" aria-hidden="true"></span><span>${state.demo ? "Demo" : state.live ? "Connected" : "Offline"}</span></span>
    </div>${healthCheckHtml()}
  </div>`;
}

export function registerSafetyActions(): void {
  acts["conn-subtab"] = (b) => {
    const next = b.dataset.tab as ConnSubTab;
    if (next === "apps" || next === "mcp" || next === "cli") {
      settingsState.connSubTab = next;
      rerenderSettings();
    }
  };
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
    rerenderSettings();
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
    rerenderSettings();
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
        toast("That script is saved in another scope. Switch scope above to remove it.");
        return;
      }
      await saveSetting(sc, recipe.key, next);
    } else {
      await saveSetting(sc, recipe.key, [...own, recipe.command]);
    }
    rerenderSettings();
  };
  acts["hook-test"] = async (b) => {
    const sv = b.dataset.sv!;
    const cmd = (collect(sv) as string[])[0];
    if (!cmd) { toast("Add a command first.", true); return; }
    const context = settingsContext();
    try {
      const r = await post<any>("/api/hooks/test", { projectId: state.projectId, worktree: state.worktree, event: sv.replace("hooks.", ""), command: cmd });
      if (context !== settingsContext()) return;
      settingsState.hookOut[sv] = `exit ${r.exitCode}${r.blocked ? " (blocked)" : ""}\n${r.stdout ?? ""}${r.stderr ?? ""}`;
    } catch (e) {
      if (context !== settingsContext()) return;
      settingsState.hookOut[sv] = (e as Error).message;
    }
    rerenderSettings();
  };
  acts["run-setup"] = async (button) => {
    if (!state.projectId) { toast("Open a project folder first.", true); return; }
    if (sdata.effective.hooks?.disableAllHooks) { toast("Setup is paused in Automations.", true); return; }
    button.setAttribute("disabled", "");
    try {
      const r = await post<{ results: { exitCode: number }[] }>(`/api/projects/${state.projectId}/setup-scripts/run`, { worktree: state.worktree });
      const failed = r.results.filter((result) => result.exitCode !== 0).length;
      if (!r.results.length) toast("No setup commands ran. Add one under Automations below.", true);
      else if (failed) toast(`${failed} of ${r.results.length} setup steps failed. Check Automations below.`, true);
      else toast(`Setup finished (${r.results.length} step${r.results.length === 1 ? "" : "s"}).`);
    } catch (e) {
      toast((e as Error).message, true);
    } finally {
      button.removeAttribute("disabled");
    }
  };
}
