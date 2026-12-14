import { post, q, tryGet } from "./api";
import { activeThread, emit, on, state, toast } from "./state";
import { esc, fmtTokens, icon } from "./dom";
import { refreshThread } from "./data";
import type { ContextInfo } from "./types";
import type { ConnectorReport } from "./connector-access";

// The chat's last route and the model selected for its next turn can differ.
// Refresh them separately so neither response can overwrite another chat.
const scope = () => JSON.stringify([state.projectId, state.threadId, state.worktree, activeThread()?.model]);
const provider = () => {
  const matches = state.providers.filter((p) => p.models?.includes(state.model) || p.modelItems?.some((m) => m.id === state.model));
  if (matches.length === 1) return matches[0].id;
  const t = activeThread();
  return t?.model === state.model ? t.provider : undefined;
};
export const selectedProvider = provider;
const accessScope = () => JSON.stringify([scope(), provider(), state.model, state.shield]);
let usage: { scope: string; signature: string; data?: ContextInfo | null } | undefined;
let access: { scope: string; data?: ConnectorReport | null } | undefined;
let popoverOpen = false;
const compacting = new Set<string>();
export function currentContext(): ContextInfo | null | undefined {
  return usage?.scope === scope() ? usage.data : undefined;
}
export function setContextPopoverOpen(open: boolean): void {
  popoverOpen = open;
  if (open) refreshChatContext(true);
}

async function refreshUsage(force: boolean): Promise<void> {
  const t = activeThread();
  if (!t) { usage = undefined; return; }
  const key = scope();
  const signature = JSON.stringify([t.tokenCount, t.tokenBudget, t.status, t.shieldMode, state.busy,
    state.messages.at(-1)?.id, state.runs.at(-1)?.status]);
  if (!force && usage?.scope === key && signature === usage.signature) return;
  const request = { scope: key, signature, data: currentContext() };
  usage = request;
  const result = await tryGet<ContextInfo | null>(`/api/threads/${encodeURIComponent(t.id)}/context`, null);
  if (usage !== request || scope() !== key) return;
  request.data = result && (!result.threadId || result.threadId === t.id) &&
    (!result.activeWorktree || result.activeWorktree === state.worktree) ? result : null;
  emit("chat-context");
}

// Read the engine's assignment policy only. Opening a summary or Context
// must never start a connector, ask a provider or infer a live connection.
export async function readAccess(): Promise<ConnectorReport | null> {
  const query = q({ project_id: state.projectId, thread_id: state.threadId, provider: provider(), model: state.model });
  const report = await tryGet<ConnectorReport | null>(`/api/extensions/access${query}`, null);
  if (!Array.isArray(report?.entries)) return null;
  // Unsaved chats have no persisted Shield for the engine to check yet.
  const entries = report.entries.map((entry) => state.shield === "Plan" && entry.kind !== "builtin" &&
    (entry.state === "allowed" || entry.state === "configured")
    ? { ...entry, state: "blocked" as const, detail: "Plan mode blocks external tools." } : entry);
  return { ...report, entries };
}

async function refreshAccess(force: boolean): Promise<void> {
  const visible = popoverOpen || (state.view === "chat" && state.rpTab === "context" && state.rpOpen);
  if (!visible) { access = undefined; return; }
  const key = accessScope();
  if (!force && access?.scope === key) return;
  const request: NonNullable<typeof access> = { scope: key };
  access = request;
  emit("chat-context");
  const report = await readAccess();
  if (access !== request || accessScope() !== key) return;
  request.data = report;
  emit("chat-context");
}

export function refreshChatContext(force = false): void {
  void refreshUsage(force);
  void refreshAccess(force);
}

export function initChatContext(): void {
  // Skip repeated reads for token deltas, tool activity and draft edits.
  for (const event of ["thread", "composer", "nav", "rp"]) on(event, () => refreshChatContext());
  on("context", () => void refreshUsage(true));
  on("connector-access", () => void refreshAccess(true));
}

const valid = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value) && value >= 0;
const tokens = (value: unknown) => valid(value) ? fmtTokens(value) : "—";
const percent = (n: number) => Math.min(100, Math.max(0, n));
function meter(ctx: ContextInfo | null | undefined) {
  if (!ctx || ctx.usageSource === "unavailable" || !valid(ctx.tokenCount) || !valid(ctx.tokenBudget) || !ctx.tokenBudget) return null;
  const pct = 100 * ctx.tokenCount / ctx.tokenBudget;
  const approximate = ctx.usageSource !== "measured";
  const total = pct > 0 && pct < 1 ? "<1%" : (approximate ? "≈" : "") + Math.round(pct) + "%";
  const ceiling = ctx.autoCompact?.enabled ? ctx.autoCompact.effectiveCeilingTokens : null;
  return { pct, total, approximate, near: pct >= 80 || (valid(ceiling) && ceiling > 0 && ctx.tokenCount >= ceiling * 0.95) };
}

export function renderContextButton(button: HTMLElement): void {
  const ctx = currentContext(), meterState = meter(ctx);
  const busy = !!state.threadId && compacting.has(state.threadId);
  const label = busy ? "Summarizing…" : meterState && ctx
    ? `${meterState.approximate ? "Estimated" : "Measured"} ${meterState.total} · ${tokens(ctx.tokenCount)} / ${tokens(ctx.tokenBudget)}`
    : !state.threadId ? "No chat selected" : ctx === undefined ? "Loading…" : "Unavailable";
  const title = `Chat memory · ${label} · Inspect context window`;
  button.setAttribute("aria-label", title);
  button.title = title;
  button.dataset.source = meterState ? meterState.approximate ? "estimated" : "measured" : "unavailable";
  button.classList.toggle("near", !!meterState?.near);
  button.classList.toggle("critical", !!meterState && meterState.pct >= 100);
  button.innerHTML = `<svg viewBox="0 0 18 18" width="16" height="16" aria-hidden="true">
    <circle cx="9" cy="9" r="6.5" fill="none" stroke="var(--line-2)" stroke-width="2"/>
    <circle cx="9" cy="9" r="6.5" fill="none" stroke="currentColor" stroke-width="2" pathLength="100" stroke-dasharray="${percent(meterState?.pct ?? 0)} 100" transform="rotate(-90 9 9)"/></svg>
    <span aria-hidden="true">${busy ? "…" : esc(meterState?.total ?? "—")}</span>`;
}

const accessStateText: Record<string, string> = {
  allowed: "Allowed",
  configured: "Via CLI",
  blocked: "Blocked",
  unavailable: "Unavailable",
};

const KNOWN_TOOL_NAMES: Record<string, string> = {
  auth0: "Auth0",
  blender: "Blender",
  browser: "Browser",
  builtin: "Built-in tools",
  canva: "Canva",
  claude: "Claude",
  codex: "Codex",
  context7: "Context7",
  figma: "Figma",
  filesystem: "File System",
  gcal: "Google Calendar",
  gdocs: "Google Docs",
  gdrive: "Google Drive",
  github: "GitHub",
  gmail: "Gmail",
  "google-workspace": "Google Workspace",
  gsheets: "Google Sheets",
  gworkspace: "Google Workspace",
  linear: "Linear",
  mcp_builtin: "Built-in tools",
  memory: "Memory",
  n8n: "n8n",
  notion: "Notion",
  openai: "OpenAI",
  playwright: "Playwright",
  slack: "Slack",
  stripe: "Stripe",
  supabase: "Supabase",
  terminal: "Terminal",
  vercel: "Vercel",
};

const UPPER_TOKENS = new Set(["ai", "api", "cli", "db", "fs", "git", "http", "id", "mcp", "sql", "ssh", "ui", "url"]);

export function humanToolName(raw: string): string {
  const trimmed = (raw ?? "").trim();
  if (!trimmed) return "";
  const exact = KNOWN_TOOL_NAMES[trimmed.toLowerCase()];
  if (exact) return exact;
  if (/[A-Z]/.test(trimmed)) return trimmed;
  return trimmed
    .split(/[-_\s]+/)
    .filter(Boolean)
    .map((word) => UPPER_TOKENS.has(word) ? word.toUpperCase() : word[0].toUpperCase() + word.slice(1))
    .join(" ");
}

function popoverRow(dotClass: string, label: string, primary: string, secondary = "", items?: { name: string; meta?: string }[]): string {
  const right = `<span class="vc-ctx-row-r"><span>${esc(primary)}</span>${secondary ? `<small>${esc(secondary)}</small>` : ""}</span>`;
  if (items && items.length > 0) {
    return `<details class="vc-ctx-detail">
      <summary class="vc-ctx-row">
        <span class="vc-ctx-row-l"><i class="vc-ctx-dot ${dotClass}" aria-hidden="true"></i><span>${esc(label)}</span>${icon("chevr", 11, "vc-ctx-chev")}</span>
        ${right}
      </summary>
      <div class="vc-ctx-sub">${items.map((it) =>
        `<div class="vc-ctx-sub-item"><span title="${esc(it.name)}">${esc(it.name)}</span>${it.meta ? `<span>${esc(it.meta)}</span>` : ""}</div>`).join("")}
      </div>
    </details>`;
  }
  return `<div class="vc-ctx-row"><span class="vc-ctx-row-l"><i class="vc-ctx-dot ${dotClass}" aria-hidden="true"></i><span>${esc(label)}</span></span>${right}</div>`;
}

export function contextPopoverHtml(): string {
  const ctx = currentContext(), t = activeThread(), m = meter(ctx);
  const inventory = access?.scope === accessScope() ? access.data : null;
  const entries = inventory?.entries ?? [];
  const mcpEntries = entries.filter((e) => e.kind === "inherited" || e.kind === "custom" || e.kind === "plugin");
  const sysEntries = entries.filter((e) => e.kind === "builtin");
  const activeMcp = mcpEntries.filter((e) => e.state === "allowed" || e.state === "configured");
  const activeSys = sysEntries.filter((e) => e.state === "allowed" || e.state === "configured");
  const processing = !!t && compacting.has(t.id);
  const running = !!ctx?.running || state.busy || t?.status === "running";
  const settings = ctx?.autoCompact;
  const threshold = settings?.effectiveCeilingTokens;
  const thresholdPct = settings?.enabled && valid(threshold) && threshold > 0 && ctx?.tokenBudget
    ? Math.round((100 * threshold) / ctx.tokenBudget)
    : settings?.enabled && valid(settings.windowPercent) ? settings.windowPercent : null;
  const marker = settings?.enabled && valid(threshold) && threshold > 0 && m && ctx && threshold <= ctx.tokenBudget
    ? `<u style="left:${Math.min(99, percent((100 * threshold) / ctx.tokenBudget))}%" title="Auto-compact threshold"></u>` : "";
  const route = [ctx?.provider || provider(), ctx?.model || t?.model || state.model].filter(Boolean).join(" · ");
  const ratio = (value: unknown) => valid(value) && m && ctx?.tokenBudget ? ((100 * value) / ctx.tokenBudget).toFixed(1) + "%" : "";
  const parts = ctx?.breakdown;
  const msgTokens = valid(parts?.chatTokens)
    ? parts!.chatTokens + (valid(parts?.filesTokens) ? parts!.filesTokens! : 0)
    : null;
  const msgItems: { name: string; meta?: string }[] = [];
  if (valid(parts?.chatTokens) && valid(parts?.filesTokens) && parts!.filesTokens! > 0) {
    msgItems.push({ name: "Conversation turns", meta: tokens(parts!.chatTokens) });
    msgItems.push({ name: "Attached files", meta: tokens(parts!.filesTokens) });
  }
  const ruleItems: { name: string; meta?: string }[] = ctx?.ruleEstimates?.length
    ? ctx.ruleEstimates.map((r) => ({ name: r.name, meta: `≈${tokens(r.tokens)}` }))
    : (ctx?.loadedRules ?? []).map((name) => ({ name, meta: "Active" }));
  const skillItems = (ctx?.availableSkills ?? []).map((name) => ({ name, meta: "Available" }));
  const mcpItems = mcpEntries.map((e) => ({ name: humanToolName(e.name), meta: accessStateText[e.state] ?? "Unavailable" }));
  const sysItems = sysEntries.map((e) => ({ name: humanToolName(e.name), meta: accessStateText[e.state] ?? "Unavailable" }));
  const free = ctx && m ? Math.max(0, ctx.tokenBudget - ctx.tokenCount) : null;
  const pctClass = m && m.pct >= 100 ? "critical" : m?.near ? "near" : "";

  const meterSection = !t
    ? `<div class="vc-ctx-compact-note">Start or open a conversation to see live token usage.</div>`
    : !ctx
      ? `<div class="vc-ctx-compact-note" role="status">${ctx === undefined ? "Loading context usage…" : "Context usage unavailable. Check the engine and refresh."}</div>`
      : `<div class="vc-ctx-meter-wrap">
          <div class="vc-ctx-meter-meta">
            <span>${m ? `${tokens(ctx.tokenCount)} / ${tokens(ctx.tokenBudget)} tokens` : "Usage unavailable"}</span>
            <span class="vc-ctx-dim">${settings?.enabled && thresholdPct != null ? `Auto-compact at ${thresholdPct}%` : "Auto-compact off"}</span>
          </div>
          <div class="vc-ctx-bar ${m && m.pct >= 100 ? "critical" : ""}" aria-hidden="true"><i style="width:${percent(m?.pct ?? 0)}%"></i>${marker}</div>
          ${ctx.compactionError ? `<div class="vc-ctx-err" role="alert">${esc(ctx.compactionError)}</div>` : ""}
          <div class="vc-ctx-compact-row">
            <span class="vc-ctx-compact-note">${processing ? "Summarizing older turns…" : running ? "Wait for current run to finish" : settings?.enabled && m && valid(threshold) && ctx.tokenCount >= threshold ? "Cleanup threshold reached" : "Summarize older turns to free room"}</span>
            <button type="button" class="btn-sec btn-sm" data-act="compact-now" ${processing || running || !m ? "disabled" : ""}>Compact now</button>
          </div>
        </div>`;

  const breakdownRows = ctx ? `<div class="vc-ctx-rows">
    ${popoverRow("vc-ctx-dot-msg", "Messages", valid(msgTokens) ? tokens(msgTokens) : "Unavailable", ratio(msgTokens), msgItems)}
    ${popoverRow("vc-ctx-dot-mcp", "MCP tools", mcpEntries.length ? `${activeMcp.length} active` : "0 active", mcpEntries.length ? `${mcpEntries.length} total` : "", mcpItems)}
    ${popoverRow("vc-ctx-dot-sys", "System tools", valid(parts?.toolsTokens) ? tokens(parts!.toolsTokens) : `${activeSys.length} active`, valid(parts?.toolsTokens) ? ratio(parts!.toolsTokens) : "", sysItems)}
    ${popoverRow("vc-ctx-dot-prompt", "System prompt", "Included", "", [{ name: "Provider instructions", meta: "Managed by model" }])}
    ${popoverRow("vc-ctx-dot-skills", "Skills", `${skillItems.length} available`, "", skillItems)}
    ${popoverRow("vc-ctx-dot-rules", "Rules", valid(parts?.rulesTokens) ? tokens(parts!.rulesTokens) : `${ruleItems.length} active`, ratio(parts?.rulesTokens), ruleItems)}
    ${popoverRow("vc-ctx-dot-mem", "Memory", valid(parts?.memoryTokens) ? tokens(parts!.memoryTokens) : "0", ratio(parts?.memoryTokens))}
    ${popoverRow("vc-ctx-dot-free", "Free space", valid(free) ? tokens(free) : "Unavailable", ratio(free))}
  </div>` : "";

  return `<div class="vc-ctx-head">
      <div class="vc-ctx-head-l">
        <span class="vc-ctx-title">Context window</span>
        ${route ? `<span class="vc-ctx-model">${esc(route)}</span>` : ""}
      </div>
      <div class="vc-ctx-head-r">
        <span class="vc-ctx-pct ${pctClass}">${busyText(processing, m?.total)}</span>
        <button type="button" class="vc-ctx-icon-btn" data-act="refresh-context" title="Refresh context" aria-label="Refresh context">${icon("refresh", 14)}</button>
      </div>
    </div>
    <div class="vc-ctx-body">
      ${meterSection}
      ${breakdownRows}
    </div>
    <div class="vc-ctx-foot">
      <button type="button" class="vc-ctx-foot-btn" data-act="open-context-pane">Context pane</button>
      <button type="button" class="vc-ctx-foot-btn" data-act="open-set-sec" data-sec="connectors">Manage Connections ${icon("arrowr", 12)}</button>
    </div>`;
}

function busyText(processing: boolean, total?: string): string {
  return processing ? "…" : esc(total ?? "—");
}

export function memoryHtml(): string {
  const ctx = currentContext(), t = activeThread(), m = meter(ctx);
  const heading = `<div class="ctx-h"><span>Chat memory</span><button class="btn-ghost btn-sm" data-act="refresh-context" aria-label="Refresh context and connectors">Refresh</button></div>`;
  if (!t || !ctx) {
    const note = !t ? "Open or start a chat to see live chat memory." : ctx === undefined ? "Loading…" : "Chat memory unavailable. Check the engine and refresh.";
    return `<div class="rp-sec" data-testid="chat-budget">${heading}<div class="wc-s" role="status">${note}</div></div>`;
  }
  const settings = ctx.autoCompact;
  const threshold = settings?.effectiveCeilingTokens;
  const marker = settings?.enabled && valid(threshold) && threshold > 0 && m && threshold <= ctx.tokenBudget
    ? `<u style="left:${Math.min(99, percent(100 * threshold / ctx.tokenBudget))}%"></u>` : "";
  const parts = ctx.breakdown;
  const details = parts ? [["Rules", parts.rulesTokens], ["Memory", parts.memoryTokens], ["Files", parts.filesTokens],
    ["Tools", parts.toolsTokens], ["Chat", parts.chatTokens]] as const : [];
  const ratio=(value:unknown)=>valid(value)&&m ? (100*value/ctx.tokenBudget).toFixed(1)+"%" : "—";
  const free=Math.max(0,ctx.tokenBudget-ctx.tokenCount);
  const until=settings?.enabled && valid(threshold) ? Math.max(0,Math.min(threshold,ctx.tokenBudget)-ctx.tokenCount) : null;
  const palette=["#cf9258","#44aa99","#79869e","#ad8fce","#599ede"];
  const inventory=access?.scope===accessScope()?access.data:null;
  const groups:[string,string[]|undefined][]=[
    ["Rule sources",ctx.ruleEstimates?.map(v=>v.name+" · ≈"+tokens(v.tokens))],
    ["Available skills",ctx.availableSkills],
    ["MCP servers",inventory?.entries.filter(e=>e.kind==="inherited"||e.kind==="custom").map(e=>humanToolName(e.name)+" · "+(accessStateText[e.state]??e.state))],
    ["Built-in tools",inventory?.entries.filter(e=>e.kind==="builtin").map(e=>humanToolName(e.name)+" · "+(accessStateText[e.state]??e.state))],
    ["Plugins",inventory?.entries.filter(e=>e.kind==="plugin").map(e=>humanToolName(e.name)+" · "+(accessStateText[e.state]??e.state))]
  ];
  const processing = compacting.has(t.id);
  const running = ctx.running || state.busy || t.status === "running";
  const last = ctx.lastCompaction;
  const basis = ctx.budgetSource === "codex_cache" ? "Cached model window" : ctx.budgetSource === "model_option" ? "Configured model window" : "Local chat budget";
  const stamp = last?.createdAt && Date.parse(last.createdAt) ? new Date(last.createdAt).toLocaleString() : "";
  const route = [ctx.provider, ctx.model || t.model].filter(Boolean).join(" · ");
  return `<section class="rp-sec chat-budget" data-testid="chat-budget">
    ${heading}
    ${route ? `<div class="ctx-kv"><span class="k">Chat model</span><span class="v">${esc(route)}</span></div>` : ""}
    ${m ? `<div class="ctx-kv"><strong>${m.approximate ? "Estimated" : "Measured"}</strong><span class="v">${esc(m.total)} · ${tokens(ctx.tokenCount)} / ${tokens(ctx.tokenBudget)} tokens</span></div>
      <div class="ctx-meter" aria-hidden="true"><i style="width:${percent(m.pct)}%"></i>${marker}</div>
      <div class="ctx-kv"><span class="k">${basis}</span><span class="v">${ctx.providerContextWindow ? tokens(ctx.providerContextWindow) : "Provider limit unknown"}</span></div>
      ${m.approximate ? '<div class="wc-s">Local estimate of saved context. The provider may include additional instructions or tools.</div>' : ""}`
      : '<div class="wc-s">Token usage unavailable.</div>'}
    ${m?`<div class="ctx-kv"><span class="k">Free space</span><span class="v">${tokens(free)} · ${ratio(free)}</span></div>
      ${valid(until)?`<div class="ctx-kv"><span class="k">Before cleanup</span><span class="v">${tokens(until)} · ${ratio(until)}</span></div>`:""}`:""}
    ${details.length ? `<details class="ctx-ledger"><summary>Token breakdown</summary>${details.map(([name, amount],i) =>
      `<div class="ctx-kv"><span class="k"><i style="background:${palette[i]}"></i>${name}</span><span class="v">${valid(amount) ? tokens(amount) : "Unavailable"}</span><small>${ratio(amount)}</small></div>`).join("")}
      <p class="wc-s">Rules and memory are separate estimates and may overlap the chat total. Each percentage uses the full window.</p>
      </details>` : ""}
    ${groups.map(([label,items])=>items?.length?`<details><summary>${label} · ${items.length}</summary>${items.map(item=>`<div class="wc-s">${esc(item)}</div>`).join("")}</details>`:"").join("")}
    <div class="wc-s">Available tools and skills may stay unloaded. Provider instructions, deferred tools and reserved tokens are not itemized by this engine.</div>
    </section>
    <section class="rp-sec" data-testid="chat-compact">
      <div class="ctx-h"><span>Automatic memory cleanup</span><span class="badge ${settings?.enabled ? "green" : "dim"}">${!settings ? "Unavailable" : settings.enabled ? "On" : "Off"}</span></div>
      ${settings?.enabled && valid(threshold) && threshold > 0 ? `<div class="ctx-kv"><span class="k">Cleanup threshold</span><span class="v">${tokens(threshold)} tokens${m ? " · " + Math.round(100 * threshold / ctx.tokenBudget) + "%" : ""}</span></div>` : ""}
      ${settings?.enabled && m && valid(threshold) && threshold > 0 && ctx.tokenCount >= threshold ? '<div class="wc-s">Cleanup threshold reached.</div>' : ""}
      ${ctx.compactionError ? `<div class="wc-s" role="alert">${esc(ctx.compactionError)}</div>` : ""}
      ${last ? `<div class="ctx-kv"><span class="k">Last cleanup</span><span class="v">${tokens(last.beforeTokens)} → ${tokens(last.afterTokens)}</span></div>
        <div class="wc-s">${esc([last.reason, stamp].filter(Boolean).join(" · "))}</div>` : ""}
      <div class="wc-s" role="status">${processing ? "Summarizing…" : running ? "Wait for this run to finish before cleaning up." : "Summarize older messages to make room in this chat."}</div>
      <div class="btn-row"><input class="field" id="compact-focus" placeholder="Summary focus (optional)" aria-label="Summarize with this focus" style="flex:1;min-width:0">
        <button class="btn-sec btn-sm" data-act="compact-now" ${processing || running ? "disabled" : ""}>Clean up chat memory</button></div>
    </section>`;
}

export function connectorHtml(): string {
  const report = access?.scope === accessScope() ? access.data : undefined;
  const entries = report?.entries ?? [];
  const active = entries.filter((e) => e.state === "allowed" || e.state === "configured");
  const uniqueNames: string[] = [];
  const seen = new Set<string>();
  for (const e of active) {
    const label = humanToolName(e.name);
    const key = label.toLowerCase();
    if (label && !seen.has(key)) { seen.add(key); uniqueNames.push(label); }
  }
  const blockedByPlan = state.shield === "Plan" && entries.some((e) => e.kind !== "builtin" && e.state === "blocked");
  const countLabel = report === undefined
    ? "Checking…"
    : !report
      ? "Unavailable"
      : `${uniqueNames.length} active`;
  const previewNames = uniqueNames.slice(0, 3).join(", ") + (uniqueNames.length > 3 ? ` +${uniqueNames.length - 3} more` : "");
  const summaryLine = report === undefined
    ? "Checking connected tools for this model…"
    : !report
      ? "Tool access unavailable. Refresh to check again."
      : blockedByPlan
        ? "Plan mode blocks external tools."
        : uniqueNames.length
          ? previewNames
          : "No active external tools for this model.";
  return `<section class="rp-sec ctx-connectors" data-testid="context-connectors">
    <div class="ctx-conn-summary">
      <div class="ctx-conn-head">
        <span class="ctx-conn-title">Connected Tools</span>
        <span class="ctx-conn-count">${esc(countLabel)}</span>
      </div>
      <button type="button" class="btn-ghost btn-sm" data-act="open-set-sec" data-sec="connectors" aria-label="Manage Connections and Tools">Manage ${icon("arrowr", 12)}</button>
    </div>
    <div class="ctx-conn-names" role="status">${esc(summaryLine)}</div>
    ${(report?.warnings ?? []).map((warning) => `<div class="wc-s" role="status">${esc(warning)}</div>`).join("")}
  </section>`;
}

export async function compactNow(focus = ""): Promise<void> {
  const t = activeThread();
  if (!t || !currentContext() || compacting.has(t.id)) return;
  if (currentContext()?.running || state.busy || t.status === "running") {
    toast("Wait for this run to finish before cleaning up.", true);
    return;
  }
  compacting.add(t.id);
  emit("chat-context");
  try {
    const r = await post<{ compaction?: ContextInfo["lastCompaction"] }>(`/api/threads/${encodeURIComponent(t.id)}/compact`, { focus: focus || undefined, reason: "manual" });
    if (!r.compaction) throw new Error("Cleanup was not confirmed. Refresh this chat.");
    if (state.threadId === t.id) {
      const field = document.getElementById("compact-focus") as HTMLInputElement | null;
      if (field?.value.trim() === focus) field.value = "";
      toast("Chat memory cleaned up.");
    }
    await refreshThread(t.id);
    if (state.threadId === t.id) await refreshUsage(true);
  } catch (error) {
    if (state.threadId === t.id) toast((error as Error).message, true);
  } finally { compacting.delete(t.id); emit("chat-context"); }
}
