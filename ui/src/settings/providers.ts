import { esc, icon } from "../dom";
import { brandIcon } from "../brand-icons";
import { state, emit, on, toast } from "../state";
import { get, post, ApiError } from "../api";
import { acts } from "../actions";
import type { SettingDef } from "../generated/parity";
import type { Provider, Quota, SysInfo } from "../types";
import {
  type Sec, settingsState, activeSec, scopeFoldHtml, settingGroup, rerenderSettings,
} from "./shared";

interface ProviderModelMeta {
  id: string;
  label?: string;
  role?: string;
  tier?: string;
  orchestrator?: {
    preset?: string;
    planner?: string;
    executor?: string;
    effortManaged?: boolean;
  };
}

interface GroupedModels {
  families: { name: string; levels: string[] }[];
  orchestrators: { label: string; pair: string }[];
}

function describeComputerPower(info: SysInfo | null): string {
  if (!info) return "Memory details appear once the local engine connects.";
  const avail = typeof info.availableRamGb === "number" ? info.availableRamGb : 0;
  const total = typeof info.totalRamGb === "number" ? info.totalRamGb : 0;
  const availStr = avail.toFixed(1);
  if (total >= 48 || avail >= 24) {
    return `Your computer has ${availStr} GB free of ${total} GB memory, with plenty of room for offline models alongside your cloud plans.`;
  }
  if (total >= 20 || avail >= 10) {
    return `Your computer has ${availStr} GB free of ${total} GB memory, comfortable for everyday offline models alongside your cloud plans.`;
  }
  return `Your computer has ${availStr} GB free of ${total} GB memory, enough for light offline models alongside your cloud plans.`;
}

// Group effort variants like "Gemini 4 Hydrogen (XHigh)", "(High)", "(Medium)", "(Low)"
// into clean base families while keeping Antigravity Orchestrator presets distinctly labeled.
function groupModelFamilies(p: Provider): GroupedModels {
  const items: ProviderModelMeta[] = p.modelItems?.length
    ? (p.modelItems as ProviderModelMeta[])
    : p.models.map((id) => ({ id, label: id }));
  const map = new Map<string, string[]>();
  const orchestrators: { label: string; pair: string }[] = [];
  const effortSuffix = /^(low|medium|high|xhigh|extra\s*high|max|minimal)$/i;
  for (const item of items) {
    const label = (item.label || item.id || "").trim();
    const isOrch = item.tier === "orchestrator" || !!item.orchestrator || /orchestrator/i.test(item.id) || /^orchestrator\b/i.test(label);
    if (isOrch) {
      const pair = item.orchestrator?.planner && item.orchestrator?.executor
        ? `${item.orchestrator.planner} \u2192 ${item.orchestrator.executor}`
        : "";
      orchestrators.push({ label, pair });
      continue;
    }
    const match = /^(.*?)\s*\(([^)]+)\)\s*$/.exec(label);
    const maybeLevel = match ? match[2].trim() : "";
    const base = match && effortSuffix.test(maybeLevel) ? match[1].trim() : label;
    const level = match && effortSuffix.test(maybeLevel) ? maybeLevel : "";
    if (!map.has(base)) map.set(base, []);
    if (level && !map.get(base)!.includes(level)) map.get(base)!.push(level);
  }
  return {
    families: [...map.entries()].map(([name, levels]) => ({ name, levels })),
    orchestrators,
  };
}

function providerAccountsHtml(): string {
  const list = state.providers.length ? state.providers : settingsState.providers;
  if (!list.length) {
    return '<div class="prov-acct set-row"><span class="prov-acct-meta">Connect the local engine to inspect your AI provider accounts.</span></div>';
  }
  return list.map((p) => {
    const { families, orchestrators } = groupModelFamilies(p);
    const totalCount = p.modelItems?.length || p.models.length;
    const shownCount = families.length + orchestrators.length;
    const statusText = p.authenticated ? "Signed in" : p.installed ? "Sign-in needed" : "Not installed";
    const statusDot = p.authenticated ? "green" : p.installed ? "amber" : "dim";
    const parts: string[] = [];
    if (families.length) parts.push(`${families.length} model ${families.length === 1 ? "family" : "families"}`);
    if (orchestrators.length) parts.push(`${orchestrators.length} orchestrator ${orchestrators.length === 1 ? "preset" : "presets"}`);
    const summaryLine = parts.length
      ? `${parts.join(" · ")}${totalCount > shownCount ? ` (${totalCount} options)` : ""}`
      : p.installed ? "No models reported yet" : "Install this CLI to connect";
    const familyTags = families.map((f) =>
      `<span class="prov-model-tag">${esc(f.name)}${f.levels.length > 1 ? `<small>${f.levels.length} levels</small>` : f.levels.length === 1 ? `<small>${esc(f.levels[0])}</small>` : ""}</span>`
    ).join("");
    const orchTags = orchestrators.map((o) =>
      `<span class="prov-model-tag">${esc(o.label)}${o.pair ? `<small>${esc(o.pair)}</small>` : ""}</span>`
    ).join("");
    const orchNote = orchestrators.length
      ? `<p class="prov-orch-note">Orchestrator presets pair a Planner and Executor automatically. Custom pairs and per-role effort are configured in Antigravity CLI (/model).</p>`
      : "";
    return `<div class="prov-acct set-row" data-provider-acct="${esc(p.id)}">
      <div class="prov-acct-head">
        <div class="prov-acct-id">
          ${brandIcon(p.id, 22)}
          <div class="prov-acct-title">
            <strong>${esc(p.name)}</strong>
            <span class="prov-acct-meta">${esc(summaryLine)}</span>
          </div>
        </div>
        <span class="prov-acct-status ${p.authenticated ? "is-ok" : ""}">
          <span class="dot6 ${statusDot}" aria-hidden="true"></span>
          <span>${esc(statusText)}</span>
        </span>
      </div>
      ${shownCount ? `<details class="adv-fold prov-models-fold"><summary>Show models (${shownCount})</summary><div class="prov-model-list">${familyTags}${orchTags}</div>${orchNote}</details>` : ""}
    </div>`;
  }).join("");
}

function inferenceHtml(): string {
  const snapshot = settingsState.quota?.inference;
  const rows = snapshot?.[settingsState.usagePeriod] ?? [];
  const names: Record<string, string> = { claude: "Claude", agy: "Antigravity", codex: "Codex", local: "Local" };
  const fmt = (value: number | null) => (typeof value === "number" && Number.isFinite(value) ? value.toLocaleString() : "-");
  const asOf = snapshot ? new Date(snapshot.asOf) : null;
  return `<section class="provider-card set-row provider-usage" data-testid="provider-inference">
    <div class="pc-h"><span>Recent usage by provider</span>
      <select class="field" id="usage-period" aria-label="Inference period">
        <option value="lastDay" ${settingsState.usagePeriod === "lastDay" ? "selected" : ""}>Last 24 hours</option>
        <option value="all" ${settingsState.usagePeriod === "all" ? "selected" : ""}>All recorded</option>
      </select>
    </div>
    <div class="wc-s">Measured locally on this computer${asOf && Number.isFinite(asOf.getTime()) ? ` · Updated ${esc(asOf.toLocaleString())}` : ""}</div>
    ${rows.length ? `<div class="provider-usage-table" role="region" aria-label="Provider token counts" tabindex="0">
      <table aria-label="VectoCode inference by provider" aria-describedby="usage-note">
      <thead><tr><th scope="col">Provider</th><th scope="col">Runs</th><th scope="col">Input</th><th scope="col">Output</th><th scope="col">Estimated</th></tr></thead>
      <tbody>${rows.map((row) => `<tr><th scope="row"><span class="usage-prov-cell">${brandIcon(row.provider, 16)}<span>${esc(names[row.provider] ?? "Other")}</span></span>
        ${row.active ? `<small>${fmt(row.active)} in progress</small>` : ""}
        ${row.unavailable ? `<small>${fmt(row.unavailable)} without counts</small>` : ""}</th>
        <td>${fmt(row.runs)}</td><td>${fmt(row.inputTokens)}</td><td>${fmt(row.outputTokens)}</td><td>${fmt(row.estimatedTokens)}</td></tr>`).join("")}
      </tbody></table></div>
      <div class="wc-s" id="usage-note">Input and output show tokens reported by your provider. Estimates cover older runs.</div>`
      : `<p class="wc-s">${state.demo ? "Demo mode has no measured usage." : snapshot ? "No runs recorded in this period yet." : "Usage counts appear after your first run."}</p>`}
  </section>`;
}

export function healthCheckHtml(): string {
  const doctor = settingsState.doctor;
  return `<div class="set-health set-row">
    <div class="hrow"><div class="txt"><div class="t">Engine health</div>
      <div class="s">Check local tools and service status.</div></div>
      <div class="ctl"><button type="button" class="btn-sec btn-sm" data-act="run-doctor">Run health check</button></div></div>
    ${doctor ? `<div role="status">${doctor.checks.map((c: { label: string; detail: string; status: string }) => `<div class="prov-acct">
      <div class="prov-acct-head">
        <div class="prov-acct-title"><strong>${esc(c.label)}</strong><span class="prov-acct-meta">${esc(c.detail)}</span></div>
        <span class="prov-acct-status"><span class="dot6 ${c.status === "pass" || c.status === "ok" ? "green" : c.status === "warn" ? "amber" : "red"}" aria-hidden="true"></span><span>${esc(c.status)}</span></span>
      </div>
    </div>`).join("") || "No results returned."}</div>` : ""}
  </div>`;
}

function meter(label: string, rem: number | null, reset?: string | null): string {
  const ok = typeof rem === "number" && Number.isFinite(rem) && rem >= 0 && rem <= 100;
  const cls = !ok ? "na" : rem! <= 15 ? "hi" : rem! <= 40 ? "mid" : "";
  const r = reset && Number.isFinite(Date.parse(reset)) ? `resets ${new Date(reset).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })}` : "";
  return `<div class="quota-meter"><span>${label}</span><div class="qbar ${cls}"><i style="width:${ok ? Math.min(100, Math.max(0, rem!)) : 0}%"></i></div><span class="r">${ok ? Math.round(rem!) + "% left" : "n/a"} ${r}</span></div>`;
}

export function providersSectionHtml(s: Sec, items: SettingDef[]): string {
  const plans = settingsState.quota?.plans ?? [];
  const meters = plans.map((p) => {
    const remaining = (rem?: number | null, used?: number | null) =>
      typeof rem === "number" ? rem : typeof used === "number" ? 100 - used : null;
    const statusText = p.status === "ok"
      ? (p.pacing ? p.pacing.replace(/_/g, " ") : "Ready")
      : (p.detail || "Check account");
    return `<div class="set-allowance set-row">
      <div class="pc-h">
        <span class="pc-h-id">${brandIcon(p.provider, 18)}<strong>${esc(p.label)}</strong></span>
        <span>${esc(statusText)}</span>
      </div>
      ${meter("Week", remaining(p.weeklyRemainingPct, p.weeklyUsedPct), p.weeklyResetAt)}
      ${meter("5 hours", remaining(p.fiveHourRemainingPct, p.fiveHourUsedPct), p.fiveHourResetAt)}
      ${p.paceNote ? `<p>${esc(p.paceNote)}</p>` : ""}
    </div>`;
  }).join("");

  return `<div class="setting-group set-plans">
    <div class="set-block-heading"><h3>Plan usage remaining</h3>
      <button type="button" class="btn-sec btn-sm" data-act="refresh-quota">${icon("refresh", 14)} Refresh usage</button></div>
    <div class="set-meters">${meters || '<div class="set-allowance set-row"><p>Usage allowances appear once your AI accounts connect.</p></div>'}</div>
    <div class="set-billing set-row"><strong>API key billing</strong><p>Check your provider dashboard for pay-as-you-go charges. Plan bars track subscription allowances only.</p></div>
  </div>
  <div class="setting-group"><h3>Provider accounts</h3>
    ${providerAccountsHtml()}
  </div>
  ${inferenceHtml()}
  <div class="setting-group"><h3>Local models</h3>
    <div class="hrow set-row"><div class="txt"><div class="t">Offline models on this computer</div><div class="s">${esc(describeComputerPower(settingsState.sys))}</div></div>
      <div class="ctl"><button type="button" class="btn-sec btn-sm" data-act="detect-local">Find local models</button></div></div>
    ${settingsState.endpoints.map((e) => `<div class="prov-acct set-row">
      <div class="prov-acct-head">
        <div class="prov-acct-id">
          ${brandIcon(e.name || "local", 20, "monitor")}
          <div class="prov-acct-title">
            <strong>${esc(e.name)}</strong>
            <span class="prov-acct-meta">${esc(e.url)} · Memory fit ${esc(e.ramRecommendation ?? "unknown")}${e.models.length ? ` · ${esc(e.models.join(", "))}` : ""}</span>
          </div>
        </div>
        <span class="prov-acct-status ${e.reachable ? "is-ok" : ""}">
          <span class="dot6 ${e.reachable ? "green" : "dim"}" aria-hidden="true"></span>
          <span>${e.reachable ? "Running" : "Not running"}</span>
        </span>
      </div>
    </div>`).join("")}
    ${healthCheckHtml()}
  </div>
  ${scopeFoldHtml(s)}
  ${settingGroup("Build capacity", items)}`;
}

export function registerProviderActions(): void {
  on("quota", () => {
    settingsState.quota = state.quota;
    if (activeSec() === "providers" || settingsState.searchQ) rerenderSettings();
  });
  acts["detect-local"] = async () => {
    try {
      settingsState.endpoints = (await post<any>("/api/providers/detect-local")).endpoints;
      rerenderSettings();
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  acts["refresh-quota"] = async () => {
    try {
      const r = await post<Quota>("/api/quota/refresh", {});
      settingsState.quota = r;
      state.quota = r;
      emit("quota");
      rerenderSettings();
      toast("Plan usage refreshed.");
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  acts["run-doctor"] = async () => {
    try {
      settingsState.doctor = await get("/api/doctor");
      rerenderSettings();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "The health check needs the engine." : (e as Error).message, true);
    }
  };
}
