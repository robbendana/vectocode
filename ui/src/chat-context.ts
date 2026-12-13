import { post, q, tryGet } from "./api";
import { activeThread, emit, on, state, toast } from "./state";
import { esc, fmtTokens } from "./dom";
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
const compacting = new Set<string>();
export function currentContext(): ContextInfo | null | undefined {
  return usage?.scope === scope() ? usage.data : undefined;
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
  if (state.view !== "chat" || state.rpTab !== "context" || !state.rpOpen) { access = undefined; return; }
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
  const title = `Chat memory · ${label} · Open context and connectors`;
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
    ["MCP servers",inventory?.entries.filter(e=>e.kind==="inherited"||e.kind==="custom").map(e=>e.name+" · "+e.state)],
    ["Built-in tools",inventory?.entries.filter(e=>e.kind==="builtin").map(e=>e.name+" · "+e.state)],
    ["Plugins",inventory?.entries.filter(e=>e.kind==="plugin").map(e=>e.name+" · "+e.state)]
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

const kindLabels = { builtin: "Built-in", inherited: "Inherited MCP", custom: "Custom MCP", plugin: "Plugin" };
const stateLabels = { allowed: "Allowed", configured: "Configured", blocked: "Blocked", unavailable: "Unavailable" };
export function connectorHtml(): string {
  const report = access?.scope === accessScope() ? access.data : undefined;
  const route = [report?.provider || provider(), report?.model || state.model].filter(Boolean).join(" · ");
  const entries = report?.entries ?? [];
  const empty = report === undefined ? "Checking connector access…" : !report ? "Access unavailable. Refresh to check again." : "No connectors found for this model.";
  return `<section class="rp-sec ctx-connectors" data-testid="context-connectors">
    <div class="ctx-h"><span>Connectors</span><button class="btn-ghost btn-sm" data-act="open-ext" data-tab="access" aria-label="Manage model access">Manage</button></div>
    <div class="ctx-kv"><span class="k">Next message</span><span class="v">${esc(route)}</span></div>
    ${(report?.warnings ?? []).map((warning) => `<div class="wc-s" role="status">${esc(warning)}</div>`).join("")}
    ${!entries.length ? `<div class="wc-s" role="status">${empty}</div>` : `<div class="wc-s">Allowed tools can be assigned on the next run. The provider controls configured tools. Availability can change.</div>
    ${entries.map((entry) => `<div class="ctx-connector" data-testid="context-connector" data-state="${esc(entry.state)}">
      <div class="ctx-kv"><strong>${esc(entry.name)}</strong><span class="badge ${entry.state === "allowed" ? "green" : "dim"}">${stateLabels[entry.state] ?? "Unavailable"}</span></div>
      <div class="wc-s"><span>${kindLabels[entry.kind] ?? "Connector"}</span>${[entry.source, entry.effectiveScope].filter(Boolean).map((part) => " · " + esc(part)).join("")}</div>
      ${entry.detail ? `<div class="wc-s">${esc(entry.detail)}</div>` : ""}
    </div>`).join("")}`}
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
