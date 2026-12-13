import { esc, icon, $ } from "./dom";
import { state, emit, toast } from "./state";
import { post, tryGet, ApiError, q } from "./api";
import { acts } from "./actions";
import { confirmBox } from "./overlays";
import { openExternalUrl } from "./native";
import type { ConnectorInfo } from "./types";

type CategoryFilter = "all" | "connected" | "workspace" | "automation";

interface ConnectorTestOutcome {
  ok: boolean;
  status: string;
  account?: string | null;
  detail: string;
}

interface ConnectorGuide {
  tip: string;
  links: { label: string; url: string }[];
}

const CONNECTOR_GUIDES: Record<string, ConnectorGuide> = {
  notion: {
    tip: "Click \"New integration\" in Notion, copy the secret token (starts with ntn_), and paste it below.",
    links: [{ label: "Get your key", url: "https://www.notion.so/profile/integrations" }],
  },
  slack: {
    tip: "Open your Slack app, go to OAuth & Permissions, and copy the Bot token (starts with xoxb-).",
    links: [{ label: "Get your key", url: "https://api.slack.com/apps" }],
  },
  linear: {
    tip: "Click \"Create key\" under Personal API keys in Linear and paste it below.",
    links: [{ label: "Get your key", url: "https://linear.app/settings/api" }],
  },
  web_search: {
    tip: "Create a free search API key from Brave or Tavily and paste it below—VectoCode detects the provider automatically.",
    links: [
      { label: "Get Brave key", url: "https://api.search.brave.com/app/keys" },
      { label: "Get Tavily key", url: "https://app.tavily.com/home" },
    ],
  },
  webhooks: {
    tip: "Create a webhook trigger in Zapier, Make, or n8n, then paste its https:// webhook address below.",
    links: [
      { label: "Open Zapier", url: "https://zapier.com/app/zaps" },
      { label: "Open Make", url: "https://www.make.com/en" },
    ],
  },
};

const cState = {
  items: [] as ConnectorInfo[],
  loading: false,
  unavailable: false,
  filter: "all" as CategoryFilter,
  expandedId: null as string | null,
  busyId: null as string | null,
  drafts: new Map<string, Record<string, string>>(),
  results: new Map<string, ConnectorTestOutcome>(),
};

let connRefreshInFlight: Promise<void> | null = null;
let connPatchDeferred = false;

function isConnectorInputFocused(root: HTMLElement): boolean {
  const ae = document.activeElement as HTMLElement | null;
  return !!ae && root.contains(ae) && ae.matches("input, textarea, select");
}

const WORKSPACE_IDS = new Set(["github", "notion", "slack", "linear", "google_workspace"]);
const AUTOMATION_IDS = new Set(["web_search", "webhooks", "mcp_builtin"]);

function displayNameFor(c: ConnectorInfo): string {
  if (c.id === "mcp_builtin") return "Built-in Browser, Vault & Screen Tools";
  return c.name;
}

function displayDescFor(c: ConnectorInfo): string {
  if (c.id === "mcp_builtin") {
    return "Assigned models can navigate the active browser tab. Each computer action, including screen capture, requires separate desktop approval. Deny it or turn off this connector to stop access.";
  }
  return c.description;
}

function displayDetailFor(c: ConnectorInfo): string {
  if (c.id === "mcp_builtin") {
    return c.connected
      ? "Registered. Choose which models may use vectocode-tools in Model access."
      : "Register the built-in tools here, then choose their models in Model access.";
  }
  return c.detail;
}

function connectorIconName(id: string): string {
  switch (id) {
    case "github": return "github";
    case "notion": return "file";
    case "slack": return "hive";
    case "linear": return "layers";
    case "web_search": return "globe";
    case "webhooks": return "link";
    case "google_workspace": return "folder";
    case "mcp_builtin": return "monitor";
    default: return "plug";
  }
}

function matchesFilter(c: ConnectorInfo, filter: CategoryFilter): boolean {
  if (filter === "all") return true;
  if (filter === "connected") return !!c.connected;
  const cat = (c.category || "").trim().toLowerCase();
  if (filter === "workspace") {
    if (cat === "automation") return false;
    return cat === "workspace" || cat === "code" || cat === "docs" || cat === "chat" || cat === "issues" || WORKSPACE_IDS.has(c.id);
  }
  if (cat === "workspace") return false;
  return cat === "automation" || cat === "search" || cat === "tools" || cat === "ai" || cat === "builtin" || AUTOMATION_IDS.has(c.id);
}

function dotClassFor(c: ConnectorInfo): string {
  if (c.connected) return "green";
  const st = (c.status || "").trim().toLowerCase();
  if (st === "error" || st === "invalid") return "red";
  if (st === "partial" || st === "needs_auth" || st === "needs_sign_in" || st === "needs_setup" || st === "needs_allow" || st === "app_created" || st === "setup") return "amber";
  return "dim";
}

const STATUS_LABELS: Record<string, string> = {
  connected: "Connected",
  working: "Connected",
  ready: "Connected",
  not_set_up: "Not set up",
  not_connected: "Not connected",
  disconnected: "Not connected",
  needs_sign_in: "Needs sign-in",
  needs_setup: "Needs setup",
  needs_auth: "Needs setup",
  needs_allow: "Needs approval",
  app_created: "App ready",
  setup: "Needs setup",
  partial: "Partially set up",
  error: "Needs attention",
  invalid: "Needs attention",
};

function statusLabelFor(c: ConnectorInfo): string {
  if (c.id === "mcp_builtin") return c.connected ? "On" : "Off";
  const raw = (c.status || "").trim();
  const low = raw.toLowerCase();
  if (!raw || low === "default") {
    return c.connected ? "Connected" : "Not connected";
  }
  if (STATUS_LABELS[low]) return STATUS_LABELS[low];
  const spaced = raw.replace(/_/g, " ").trim();
  return spaced ? spaced[0].toUpperCase() + spaced.slice(1) : (c.connected ? "Connected" : "Not connected");
}

function getDraft(id: string): Record<string, string> {
  let d = cState.drafts.get(id);
  if (!d) {
    d = {};
    cState.drafts.set(id, d);
  }
  return d;
}

function syncDraftFromDom(id: string): Record<string, string> {
  const d = getDraft(id);
  document.querySelectorAll<HTMLInputElement>(`[data-conn-id="${CSS.escape(id)}"][data-conn-field]`).forEach((inp) => {
    const key = inp.dataset.connField!;
    d[key] = inp.value;
  });
  return d;
}

function connectorFormHtml(c: ConnectorInfo): string {
  if (cState.expandedId !== c.id) return "";
  const draft = getDraft(c.id);
  const busy = cState.busyId === c.id;
  const fields = c.fields ?? [];
  const guide = CONNECTOR_GUIDES[c.id];
  const detailText = guide?.tip || displayDetailFor(c);
  return `<div class="conn-cfg" data-testid="conn-form-${esc(c.id)}">
    <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap">
      ${detailText ? `<div class="s" style="font-size:12px;color:var(--text-2);flex:1;min-width:200px">${esc(detailText)}</div>` : ""}
      ${guide ? `<div class="btn-row">${guide.links.map((lk) => `<button type="button" class="btn-sec btn-sm ext-key-link" data-act="conn-open-url" data-url="${esc(lk.url)}">${esc(lk.label)} &rarr;</button>`).join("")}</div>` : ""}
    </div>
    ${fields.length ? `<div class="form-grid">${fields.map((f) => {
      const inputId = `conn-in-${c.id}-${f.key}`;
      const val = draft[f.key] ?? "";
      return `<div class="${fields.length === 1 ? "full" : ""}">
        <label style="display:block;font-size:11.5px;color:var(--text-2);margin-bottom:4px" for="${esc(inputId)}">${esc(f.label)}</label>
        <input class="field ${f.secret ? "mono" : ""}" id="${esc(inputId)}" data-conn-id="${esc(c.id)}" data-conn-field="${esc(f.key)}" type="${f.secret ? "password" : "text"}" autocomplete="${f.secret ? "new-password" : "off"}" placeholder="${esc(f.placeholder)}" value="${esc(val)}" style="width:100%">
      </div>`;
    }).join("")}</div>` : ""}
    <div class="btn-row" style="justify-content:flex-end">
      <button type="button" class="btn-ghost btn-sm" data-act="conn-close-form" data-id="${esc(c.id)}">Cancel</button>
      ${c.connected ? `<button type="button" class="btn-sec btn-sm" data-act="conn-test" data-id="${esc(c.id)}" ${busy ? "disabled" : ""}>${busy ? "Testing..." : "Test saved connection"}</button>` : ""}
      ${fields.length ? `<button type="button" class="btn-cta btn-sm" data-act="conn-save" data-id="${esc(c.id)}" ${busy ? "disabled" : ""}>${busy ? "Saving..." : "Save &amp; connect"}</button>` : ""}
    </div>
  </div>`;
}

function connectorRowHtml(c: ConnectorInfo): string {
  const expanded = cState.expandedId === c.id;
  const busy = cState.busyId === c.id;
  const res = cState.results.get(c.id);
  const dotCls = dotClassFor(c);
  const stLabel = statusLabelFor(c);
  const isGithub = c.id === "github";
  const isBuiltin = c.id === "mcp_builtin";
  const hasFields = (c.fields?.length ?? 0) > 0;
  const guide = CONNECTOR_GUIDES[c.id];
  const name = displayNameFor(c);
  const desc = displayDescFor(c);
  const detail = displayDetailFor(c);

  let buttons = "";
  if (isGithub) {
    buttons += `<button type="button" class="btn-sec btn-sm" data-act="conn-open-github" data-testid="conn-open-github">Open GitHub</button>`;
    if (c.connected) {
      buttons += `<button type="button" class="btn-sec btn-sm" data-act="conn-test" data-id="github" ${busy ? "disabled" : ""}>${busy ? "Testing..." : "Test connection"}</button>`;
    }
  } else if (isBuiltin) {
    buttons += `<button type="button" class="switch" role="switch" aria-label="${esc(name)}" aria-checked="${c.connected}" data-act="conn-toggle-builtin" data-testid="conn-toggle-builtin" ${busy ? "disabled" : ""}></button>`;
  } else {
    if (guide && !c.connected && !expanded) {
      const primary = guide.links[0];
      if (primary) {
        buttons += `<button type="button" class="btn-ghost btn-sm ext-key-link" data-act="conn-open-url" data-url="${esc(primary.url)}">${esc(primary.label)} &rarr;</button>`;
      }
    }
    if (hasFields) {
      buttons += `<button type="button" class="${c.connected ? "btn-sec" : "btn-cta"} btn-sm" data-act="conn-toggle-form" data-id="${esc(c.id)}" data-testid="conn-cfg-${esc(c.id)}" aria-expanded="${expanded}">${expanded ? "Close" : c.connected ? "Edit" : "Connect"}</button>`;
    } else if (!c.connected) {
      buttons += `<button type="button" class="btn-cta btn-sm" data-act="conn-quick-connect" data-id="${esc(c.id)}" ${busy ? "disabled" : ""}>${busy ? "Connecting..." : "Connect"}</button>`;
    }
    if (c.connected) {
      buttons += `<button type="button" class="btn-sec btn-sm" data-act="conn-test" data-id="${esc(c.id)}" ${busy ? "disabled" : ""}>${busy ? "Testing..." : "Test connection"}</button>`;
      buttons += `<button type="button" class="btn-ghost btn-sm btn-danger" data-act="conn-disconnect" data-id="${esc(c.id)}" ${busy ? "disabled" : ""}>Disconnect</button>`;
    }
  }

  const subNote = res
    ? `<div class="btn-row" style="margin-top:4px" data-testid="conn-result-${esc(c.id)}"><span class="badge ${res.ok ? "green" : "red"}">${res.ok ? "Working" : "Check failed"}</span><span class="s" style="font-size:12px;color:var(--text-3)">${esc(res.detail)}</span></div>`
    : detail && !expanded
      ? `<div class="s" style="font-size:11.5px;color:var(--text-3);margin-top:2px">${esc(detail)}</div>`
      : "";

  return `<div class="conn-row" data-testid="connector-row-${esc(c.id)}" data-id="${esc(c.id)}">
    <div style="display:flex;align-items:center;gap:12px;min-width:200px;flex:1">
      <span class="conn-ic" aria-hidden="true">${icon(connectorIconName(c.id), 15)}</span>
      <div class="txt" style="min-width:0;flex:1">
        <div class="t" style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:13px;font-weight:500">
          <span>${esc(name)}</span>
          ${!isBuiltin && c.account ? `<span class="mono" style="font-size:11px;color:var(--text-3);font-weight:400">${esc(c.account)}</span>` : ""}
        </div>
        <div class="s" style="font-size:12px;color:var(--text-3)">${esc(desc)}</div>
        ${subNote}
      </div>
    </div>
    <div class="ctl btn-row" style="flex-wrap:wrap;justify-content:flex-end;flex-shrink:0">
      <span class="conn-status" style="display:inline-flex;align-items:center;gap:6px;font-size:12px;color:var(--text-2);margin-right:4px">
        <span class="dot6 ${dotCls}"></span>
        <span>${esc(stLabel)}</span>
      </span>
      ${buttons}
    </div>
  </div>${isBuiltin ? "" : connectorFormHtml(c)}`;
}

export function connectorsSettingsHtml(): string {
  const total = cState.items.length;
  const connectedCount = cState.items.filter((c) => c.connected).length;
  const builtin = cState.items.find((c) => c.id === "mcp_builtin");
  const showPipeBtn = !!builtin && !builtin.connected;
  const shown = cState.items.filter((c) => matchesFilter(c, cState.filter));

  const filters: [CategoryFilter, string][] = [
    ["all", "All"],
    ["connected", "Connected"],
    ["workspace", "Workspace"],
    ["automation", "Automation"],
  ];

  const summary = cState.loading ? "Checking service connections…"
    : cState.unavailable ? "Service connections unavailable. Check the engine and refresh."
    : total ? `${connectedCount} of ${total} connected. Keys and tokens stay in your encrypted keychain.`
    : "No services listed. Refresh to check again.";

  return `<div class="conn-hub" data-testid="connectors-settings" id="conn-root">
    <div class="conn-top btn-row" style="justify-content:space-between;margin-bottom:10px">
      <span class="s" style="font-size:12.5px;color:var(--text-3)">${esc(summary)}</span>
      <div class="btn-row">
        ${showPipeBtn ? `<button type="button" class="btn-cta btn-sm" data-act="conn-pipe-builtin" data-testid="conn-pipe-builtin" ${cState.busyId === "mcp_builtin" ? "disabled" : ""}>${cState.busyId === "mcp_builtin" ? "Turning on..." : "Turn on Built-in Browser &amp; Screen Tools"}</button>` : ""}
        <button type="button" class="btn-sec btn-sm" data-act="conn-refresh" data-testid="conn-refresh" ${cState.loading ? "disabled" : ""}>${icon("refresh", 13)} Refresh</button>
      </div>
    </div>
    <div class="filter-bar conn-filters" role="tablist" aria-label="Filter connections" style="margin-bottom:10px" ${total ? "" : "hidden"}>
      ${filters.map(([k, label]) => `<button type="button" role="tab" aria-selected="${cState.filter === k}" class="${cState.filter === k ? "on" : ""}" data-act="conn-filter" data-filter="${k}">${esc(label)}</button>`).join("")}
    </div>
    <div class="conn-list" id="conn-list" ${total ? "" : "hidden"}>
      ${shown.length ? shown.map(connectorRowHtml).join("") : '<div class="conn-row"><div class="s">No connections match this filter.</div></div>'}
    </div>
  </div>`;
}

function patchConnectorsDom(deferIfFocused = false): void {
  const root = document.getElementById("conn-root");
  if (!root) return;
  if (cState.expandedId) syncDraftFromDom(cState.expandedId);
  if (deferIfFocused && isConnectorInputFocused(root)) {
    connPatchDeferred = true;
    return;
  }
  connPatchDeferred = false;
  const ae = document.activeElement as HTMLElement | null;
  let focusSel: string | null = null;
  let focusVal = "";
  let selRange: [number | null, number | null] | null = null;
  if (ae && root.contains(ae)) {
    if (ae.dataset.connId && ae.dataset.connField) {
      focusSel = `[data-conn-id="${CSS.escape(ae.dataset.connId)}"][data-conn-field="${CSS.escape(ae.dataset.connField)}"]`;
    } else if (ae.id) {
      focusSel = `#${CSS.escape(ae.id)}`;
    } else if (ae.dataset.act && ae.dataset.id) {
      focusSel = `[data-act="${CSS.escape(ae.dataset.act)}"][data-id="${CSS.escape(ae.dataset.id)}"]`;
    } else if (ae.dataset.act && ae.dataset.filter) {
      focusSel = `[data-act="${CSS.escape(ae.dataset.act)}"][data-filter="${CSS.escape(ae.dataset.filter)}"]`;
    } else if (ae.dataset.act) {
      focusSel = `[data-act="${CSS.escape(ae.dataset.act)}"]`;
    }
    if (ae instanceof HTMLInputElement || ae instanceof HTMLTextAreaElement) {
      focusVal = ae.value;
      try { selRange = [ae.selectionStart, ae.selectionEnd]; } catch { selRange = null; }
    }
  }
  root.outerHTML = connectorsSettingsHtml();
  if (focusSel) {
    const nextRoot = document.getElementById("conn-root");
    const el = nextRoot?.querySelector<HTMLElement>(focusSel);
    if (el) {
      if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
        if (el.dataset.connId && el.dataset.connField) {
          el.value = cState.drafts.get(el.dataset.connId)?.[el.dataset.connField] ?? focusVal;
        } else if (!el.readOnly && !el.disabled) {
          el.value = focusVal;
        }
        el.focus({ preventScroll: true });
        if (selRange && selRange[0] !== null && selRange[1] !== null && el.value.length >= selRange[1]) {
          try { el.setSelectionRange(selRange[0], selRange[1]); } catch { /* ignore */ }
        }
      } else {
        el.focus({ preventScroll: true });
      }
    }
  }
}

function unwrapTestResult(raw: any): ConnectorTestOutcome {
  const r = raw?.result && typeof raw.result === "object" ? raw.result : raw ?? {};
  return {
    ok: !!r.ok,
    status: String(r.status ?? (r.ok ? "connected" : "error")),
    account: r.account ?? null,
    detail: String(r.detail ?? (r.ok ? "Connection verified." : "Could not verify connection.")),
  };
}

export async function refreshConnectors(): Promise<void> {
  if (connRefreshInFlight) return connRefreshInFlight;
  connRefreshInFlight = (async () => {
    cState.loading = true;
    try {
      const r = await tryGet<any>("/api/connectors" + q({project_id:state.projectId}), null);
      const list = Array.isArray(r) ? r : (r?.connectors ?? r?.items);
      cState.unavailable = !Array.isArray(list);
      cState.items = Array.isArray(list) ? list : [];
    } finally {
      cState.loading = false;
      connRefreshInFlight = null;
    }
    patchConnectorsDom(true);
  })();
  return connRefreshInFlight;
}

async function connectWithFields(id: string, fields: Record<string, string>, successMsg: string): Promise<void> {
  cState.busyId = id;
  patchConnectorsDom();
  try {
    const raw = await post<any>(`/api/connectors/${encodeURIComponent(id)}/connect`, { fields });
    const out = unwrapTestResult(raw);
    cState.results.set(id, out);
    if (out.ok) {
      if (id === "mcp_builtin") emit("connector-config");
      cState.drafts.delete(id);
      if (cState.expandedId === id) cState.expandedId = null;
      toast(id === "mcp_builtin" ? successMsg : (out.detail || successMsg));
    } else {
      toast(out.detail || "Check the details and try again.", true);
    }
    await refreshConnectors();
  } catch (e) {
    const msg = e instanceof ApiError && e.status === 0
      ? "Connecting integrations needs the engine, which is not running."
      : (e as Error).message;
    cState.results.set(id, { ok: false, status: "error", detail: msg });
    toast(msg, true);
  } finally {
    cState.busyId = null;
    patchConnectorsDom();
  }
}

export function initConnectorsView(): void {
  acts["conn-refresh"] = () => void refreshConnectors();

  acts["conn-filter"] = (b) => {
    cState.filter = (b.dataset.filter as CategoryFilter) || "all";
    patchConnectorsDom();
  };

  acts["conn-open-url"] = async (b) => {
    const url = b.dataset.url;
    if (!url) return;
    await openExternalUrl(url);
    toast("Opened key page in your browser—copy your key and paste it back here.");
  };

  acts["conn-pipe-builtin"] = async () => {
    await connectWithFields("mcp_builtin", {}, "Built-in Browser, Vault & Screen Tools turned on.");
  };

  acts["conn-toggle-builtin"] = async () => {
    const builtin = cState.items.find((x) => x.id === "mcp_builtin");
    if (!builtin?.connected) {
      await connectWithFields("mcp_builtin", {}, "Built-in Browser, Vault & Screen Tools turned on.");
      return;
    }
    cState.busyId = "mcp_builtin";
    patchConnectorsDom();
    try {
      await post("/api/connectors/mcp_builtin/disconnect");
      cState.results.delete("mcp_builtin");
      emit("connector-config");
      toast("Built-in Browser, Vault & Screen Tools turned off.");
      await refreshConnectors();
    } catch (e) {
      toast((e as Error).message, true);
    } finally {
      cState.busyId = null;
      patchConnectorsDom();
    }
  };

  acts["conn-quick-connect"] = async (b) => {
    const id = b.dataset.id;
    if (!id) return;
    await connectWithFields(id, {}, "Connected.");
  };

  acts["conn-toggle-form"] = (b) => {
    const id = b.dataset.id;
    if (!id) return;
    if (cState.expandedId && cState.expandedId !== id) {
      syncDraftFromDom(cState.expandedId);
    }
    if(cState.expandedId === id) cState.drafts.delete(id);
    cState.expandedId = cState.expandedId === id ? null : id;
    patchConnectorsDom();
    if (cState.expandedId) {
      $<HTMLInputElement>(`[data-conn-id="${CSS.escape(id)}"][data-conn-field]`)?.focus();
    }
  };

  acts["conn-close-form"] = (b) => {
    const id = b.dataset.id;
    if (id) cState.drafts.delete(id);
    cState.expandedId = null;
    patchConnectorsDom();
  };

  acts["conn-save"] = async (b) => {
    const id = b.dataset.id;
    if (!id) return;
    const fields = syncDraftFromDom(id);
    const cleaned: Record<string, string> = {};
    for (const [k, val] of Object.entries(fields)) {
      if (val.trim()) cleaned[k] = val.trim();
    }
    await connectWithFields(id, cleaned, "Saved and connected.");
  };

  acts["conn-test"] = async (b) => {
    const id = b.dataset.id;
    if (!id) return;
    cState.busyId = id;
    patchConnectorsDom();
    try {
      const raw = await post<any>(`/api/connectors/${encodeURIComponent(id)}/test`);
      const out = unwrapTestResult(raw);
      cState.results.set(id, out);
      toast(out.detail || (out.ok ? "Connection working." : "Connection check failed."), !out.ok);
      await refreshConnectors();
    } catch (e) {
      const msg = e instanceof ApiError && e.status === 0
        ? "Testing connections needs the engine."
        : (e as Error).message;
      cState.results.set(id, { ok: false, status: "error", detail: msg });
      toast(msg, true);
    } finally {
      cState.busyId = null;
      patchConnectorsDom();
    }
  };

  acts["conn-disconnect"] = async (b) => {
    const id = b.dataset.id;
    if (!id) return;
    const item = cState.items.find((x) => x.id === id);
    const label = item ? displayNameFor(item) : id;
    if (!(await confirmBox("Disconnect integration?", `Disconnect ${label} and remove its stored credentials?`, "Disconnect"))) return;
    cState.busyId = id;
    patchConnectorsDom();
    try {
      await post(`/api/connectors/${encodeURIComponent(id)}/disconnect`);
      cState.results.delete(id);
      cState.drafts.delete(id);
      if (cState.expandedId === id) cState.expandedId = null;
      toast(`Disconnected ${label}.`);
      await refreshConnectors();
    } catch (e) {
      toast((e as Error).message, true);
    } finally {
      cState.busyId = null;
      patchConnectorsDom();
    }
  };

  acts["conn-open-github"] = () => {
    const railBtn = document.querySelector<HTMLElement>('.settings-rail [data-sec="github"]');
    if (railBtn) {
      railBtn.click();
      return;
    }
    state.view = "settings";
    state.settingsSection = "github";
    emit("nav");
  };

  document.addEventListener("focusout", (ev) => {
    if (!connPatchDeferred) return;
    const t = ev.target as HTMLElement | null;
    const root = document.getElementById("conn-root");
    if (!root || !t || !root.contains(t)) {
      connPatchDeferred = false;
      return;
    }
    const next = ev.relatedTarget as HTMLElement | null;
    if (next && root.contains(next) && next.matches("input, textarea, select")) return;
    queueMicrotask(() => {
      const curRoot = document.getElementById("conn-root");
      if (!connPatchDeferred || !curRoot) return;
      if (!isConnectorInputFocused(curRoot)) {
        patchConnectorsDom(false);
      }
    });
  });

  document.addEventListener("input", (ev) => {
    const t = ev.target as HTMLInputElement;
    const id = t.dataset?.connId;
    const field = t.dataset?.connField;
    if (!id || !field) return;
    getDraft(id)[field] = t.value;
  });

  document.addEventListener("keydown", (ev) => {
    const t = ev.target as HTMLInputElement;
    if (ev.key === "Enter" && t.dataset?.connId && t.dataset?.connField) {
      ev.preventDefault();
      const saveBtn = document.querySelector<HTMLElement>(`[data-act="conn-save"][data-id="${CSS.escape(t.dataset.connId)}"]`);
      saveBtn?.click();
    }
  });
}
