import { spokenField } from "./field-mic";
import { esc, icon, $ } from "./dom";
import { state, emit, on, toast } from "./state";
import { get, post, put, del, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import { pluginsHtml, initPlugins, cancelPluginDraft } from "./plugins";
import { connectorAccessHtml } from "./connector-access";
import { confirmBox } from "./overlays";
import { PARITY_SETTINGS } from "./generated/parity";
import { effectiveOf, saveSetting } from "./settings-store";
import type { Scope } from "./types";

const TABS: [string, string][] = [
  ["access", "Model access"],
  ["inherit", "Reuse CLI tools"],
  ["mcp", "Extra tools"],
  ["plugins", "Plugins"],
  ["skills", "Playbooks"],
  ["rules", "House rules"],
];

interface PopularTool {
  id: string;
  title: string;
  desc: string;
  config: { command: string; args: string[]; description: string };
}

const POPULAR_TOOLS: PopularTool[] = [
  {
    id: "fetch",
    title: "Web Page Reader (Fetch)",
    desc: "Read and summarize live web pages directly inside chat.",
    config: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-fetch"],
      description: "Read and summarize live web pages directly inside chat.",
    },
  },
  {
    id: "context7",
    title: "Context7 Live Docs",
    desc: "Look up up-to-date documentation for popular tools and frameworks.",
    config: {
      command: "npx",
      args: ["-y", "@upstash/context7-mcp"],
      description: "Look up up-to-date documentation for popular tools and frameworks.",
    },
  },
  {
    id: "playwright",
    title: "Browser Automation (Playwright)",
    desc: "Open web pages, click through flows, and verify layouts automatically.",
    config: {
      command: "npx",
      args: ["-y", "@playwright/mcp@latest"],
      description: "Open web pages, click through flows, and verify layouts automatically.",
    },
  },
  {
    id: "memory",
    title: "Persistent Memory",
    desc: "Remember key facts, decisions, and notes across conversations.",
    config: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-memory"],
      description: "Remember key facts, decisions, and notes across conversations.",
    },
  },
  {
    id: "sequential-thinking",
    title: "Sequential Thinking",
    desc: "Break complex multi-step tasks into clear, careful reasoning steps.",
    config: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-sequential-thinking"],
      description: "Break complex multi-step tasks into clear, careful reasoning steps.",
    },
  },
];

interface StarterPlaybook {
  slug: string;
  name: string;
  description: string;
  instructions: string;
}

const STARTER_PLAYBOOKS: StarterPlaybook[] = [
  {
    slug: "plain-english-summarizer",
    name: "Plain-English Summarizer",
    description: "Turn long notes, threads, or documents into a short plain-English brief.",
    instructions: [
      "# Plain-English Summarizer",
      "",
      "When asked to summarize notes, threads, or documents:",
      "- Start with a 2-sentence takeaway in everyday English.",
      "- Follow with 3 to 5 concise bullets covering decisions and next steps.",
      "- Avoid technical jargon unless explicitly asked.",
    ].join("\n"),
  },
  {
    slug: "pre-launch-checker",
    name: "Pre-Launch Checker",
    description: "Verify pages, links, copy, and mobile layout before publishing.",
    instructions: [
      "# Pre-Launch Checker",
      "",
      "Before publishing or shipping a change:",
      "- Check that headlines, buttons, and copy are clear and typo-free.",
      "- Confirm links, forms, and primary actions work without errors.",
      "- Verify both desktop and mobile screens have no overlapping or cut-off items.",
      "- Return a simple Pass / Needs Fix checklist.",
    ].join("\n"),
  },
  {
    slug: "bug-reproducer",
    name: "Bug Reproducer",
    description: "Pin down the exact steps behind an issue and suggest a safe fix.",
    instructions: [
      "# Bug Reproducer",
      "",
      "When troubleshooting an issue:",
      "- Reproduce the problem step by step before editing files.",
      "- Explain the root cause in plain, everyday English.",
      "- Make the smallest safe fix and confirm the problem is gone.",
    ].join("\n"),
  },
];

interface StarterRule {
  id: string;
  label: string;
  bullet: string;
}

const STARTER_RULES: StarterRule[] = [
  {
    id: "plain-english",
    label: "Always explain in plain English",
    bullet: "- Always explain what you are doing and what changed in plain, everyday English.",
  },
  {
    id: "ask-delete",
    label: "Ask before deleting files",
    bullet: "- Always ask for confirmation before deleting files or making destructive changes.",
  },
  {
    id: "test-finish",
    label: "Test changes before finishing",
    bullet: "- Always test and verify changes before saying a task is finished.",
  },
];

let mcp: any = null, skills: any[] = [], rules: any[] = [], memory = "";
let mcpErr = "";
let mcpAddScope: "global" | "project" | null = null;
let mcpDrafts: Record<"global" | "project", string | null> = { global: null, project: null };
let mcpFoldOpen: Record<"global" | "project", boolean> = { global: false, project: false };
let mcpAddDrafts: Record<"global" | "project", { name: string; target: string; desc: string }> = {
  global: { name: "", target: "", desc: "" },
  project: { name: "", target: "", desc: "" },
};
let skillFormOpen = false;
let skillFormScope: "global" | "project" = "global";
let skillDraft = { name: "", desc: "", body: "" };
let skillBusy = false;
let toolBusyId: string | null = null;
let ruleBusyId: string | null = null;
let loadVersion = 0;
let skillsReady = false;
let rulesReady = false;
let memoryReady = false;
let lastExtView = "";
let lastExtProjectId: string | null = null;

const extScope = (): Scope => (state.projectId ? "project" : "global");

function scopeTag(v?: string | null): string {
  const s = (v ?? "").trim();
  if (!s || s.toLowerCase() === "default") return "";
  return `<span class="prec ${esc(s)}">${esc(s)}</span>`;
}

function slugifyName(name: string): string {
  return name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48);
}

function skillSlug(s: any): string {
  if (typeof s?.slug === "string" && s.slug.trim()) return s.slug.trim();
  const p = String(s?.path ?? "").replace(/\\/g, "/");
  const m = /\/([^/]+)\/SKILL\.md$/i.exec(p);
  if (m?.[1]) return m[1];
  return slugifyName(String(s?.name ?? ""));
}

function formatToolList(avail: string[], inherited: string[], enabled: boolean): string {
  const sample = (arr: string[]) => arr.slice(0, 4).join(", ") + (arr.length > 4 ? ` +${arr.length - 4} more` : "");
  if (enabled) {
    return inherited.length
      ? `${inherited.length} detected (${sample(inherited)})`
      : avail.length
        ? `${avail.length} available (${sample(avail)})`
        : "0 found on this computer";
  }
  return avail.length
    ? `${avail.length} available on this computer (${sample(avail)}) — off for this project`
    : "0 found on this computer";
}

function inheritHtml(): string {
  const keys = PARITY_SETTINGS.filter((s) => s.uiSection === "extensions");
  const labels: Record<string, [string, string]> = {
    "cliInheritance.claude": ["Claude tools & connectors", "Read the servers configured in Claude Code."],
    "cliInheritance.agy": ["Antigravity plugins & tools", "Read tools configured in Antigravity."],
    "cliInheritance.codex": ["Codex tools", "Read the servers configured in Codex."],
    "cliInheritance.strictMcpConfig": ["Strict connector settings", "Claude always filters external servers by the approved model access rules."],
  };
  const inh = mcp?.inherited ?? {};
  const avail = mcp?.available ?? {};
  return `<p class="view-lead">Discover existing tool configurations for ${state.projectId ? "this project" : "all projects"}. Review permissions separately in Model access. Sign-ins stay with their original apps.</p>
    <div class="hline-card">${keys.map((d) => {
      const [t, s] = labels[d.key] ?? [d.key, d.description];
      const v = effectiveOf(d);
      const keyEnd = d.key.split(".").pop()!;
      const hasCount = keyEnd === "claude" || keyEnd === "agy" || keyEnd === "codex";
      const summary = hasCount
        ? formatToolList(Array.isArray(avail[keyEnd]) ? avail[keyEnd] : [], Array.isArray(inh[keyEnd]) ? inh[keyEnd] : [], v.value === true)
        : "";
      const fixed = d.key === "cliInheritance.strictMcpConfig";
      return `<div class="hrow" data-setting-key="${esc(d.key)}" data-testid="${esc(d.testId)}"><div class="txt"><div class="t">${esc(t)}${fixed?" · Always on":scopeTag(v.from)}</div><div class="s">${esc(s)}${summary ? `<br><span class="mono" style="font-size:11px;color:var(--text-3)">${esc(summary)}</span>` : ""}</div></div><div class="ctl"><button class="switch" role="switch" aria-label="${esc(t)}" aria-checked="${fixed||v.value === true}" data-act="ext-toggle" data-sv="${esc(d.key)}" ${fixed?"disabled":""}></button></div></div>`;
    }).join("")}</div>`;
}

function describeServer(cfg: any): { badge: string; detail: string } {
  const url = String(cfg?.url ?? "").trim();
  const cmd = String(cfg?.command ?? "").trim();
  const desc = String(cfg?.description ?? "").trim();
  if (url) {
    const builtin = url.includes("/api/mcp/builtin");
    return { badge: builtin ? "Built-in" : "Web tool", detail: desc || url };
  }
  if (cmd) {
    const args = Array.isArray(cfg?.args) ? cfg.args.join(" ") : "";
    return { badge: "Local tool", detail: desc || `${cmd}${args ? " " + args : ""}` };
  }
  return { badge: "Custom", detail: desc || "Configured tool" };
}

function isCatalogToolAdded(id: string): boolean {
  const g = mcp?.global?.mcpServers ?? {};
  const p = mcp?.project?.mcpServers ?? {};
  return Boolean(g[id] || p[id]);
}

function mcpHtml(): string {
  const catalogHtml = `<div>
    <div class="set-group-title">Popular tools · Add to all projects</div>
    <div class="catalog-grid" data-testid="popular-tools-catalog">
      ${POPULAR_TOOLS.map((tool) => {
        const added = isCatalogToolAdded(tool.id);
        const busy = toolBusyId === tool.id;
        return `<div class="catalog-card ${added ? "on" : ""}" data-testid="catalog-tool-${esc(tool.id)}">
          <div class="txt">
            <div class="t">${esc(tool.title)}</div>
            <div class="s">${esc(tool.desc)}</div>
          </div>
          <button type="button" class="${added ? "btn-sec on" : "btn-cta"} btn-sm" data-act="mcp-catalog-toggle" data-id="${esc(tool.id)}" ${toolBusyId ? "disabled" : ""}>${busy ? "Saving..." : added ? "Manage" : "+ Add"}</button>
        </div>`;
      }).join("")}
    </div>
  </div>`;

  const section = (sc: "global" | "project") => {
    const dis = sc === "project" && !state.projectId;
    const servers: Record<string, any> = mcp?.[sc]?.mcpServers ?? {};
    const names = Object.keys(servers);
    const adding = mcpAddScope === sc && !dis;
    return `<div class="hrow stack">
      <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;width:100%">
        <div class="txt"><div class="t">${sc === "global" ? "Available everywhere" : "This project only"}</div><div class="s">${sc === "global" ? "Extra tools VectoCode can use across all of your projects." : dis ? "Open a project folder first to add tools just for that project." : "Only active while working in this project."}</div></div>
        <button type="button" class="btn-sec btn-sm" data-act="mcp-add-open" data-scope="${sc}" ${dis ? "disabled" : ""}>${adding ? "Cancel" : "+ Add custom tool"}</button>
      </div>
      ${adding ? `<div class="mcp-add-form">
        <div class="form-grid">
          <div><label class="s" for="mcp-new-name-${sc}" style="display:block;margin-bottom:4px">Short name</label><input class="field" id="mcp-new-name-${sc}" placeholder="e.g. my-notes" value="${esc(mcpAddDrafts[sc].name)}" style="width:100%"></div>
          <div><label class="s" for="mcp-new-target-${sc}" style="display:block;margin-bottom:4px">Web link (https://...) or app command</label><input class="field mono" id="mcp-new-target-${sc}" placeholder="https://example.com/mcp or npx ..." value="${esc(mcpAddDrafts[sc].target)}" style="width:100%"></div>
        </div>
        <div><label class="s" for="mcp-new-desc-${sc}" style="display:block;margin-bottom:4px">What does it do? (optional)</label><input class="field" id="mcp-new-desc-${sc}" placeholder="e.g. Search company docs" value="${esc(mcpAddDrafts[sc].desc)}" style="width:100%"></div>
        <div class="btn-row" style="justify-content:flex-end"><button type="button" class="btn-cta btn-sm" data-act="mcp-add-save" data-scope="${sc}">Add tool</button></div>
      </div>` : ""}
      <div class="mcp-list">${names.length ? names.map((name) => {
        const meta = describeServer(servers[name]);
        return `<div class="mcp-card">
          <div style="min-width:0;flex:1">
            <div style="display:flex;align-items:center;gap:7px;flex-wrap:wrap"><span class="mono" style="font-size:12.5px;font-weight:500;color:var(--text)">${esc(name)}</span><span class="badge dim">${esc(meta.badge)}</span></div>
            <div class="s ell" style="margin-top:2px" title="${esc(meta.detail)}">${esc(meta.detail)}</div>
          </div>
          <button type="button" class="btn-ghost btn-sm btn-danger" data-act="mcp-remove" data-scope="${sc}" data-name="${esc(name)}" ${dis ? "disabled" : ""}>Remove</button>
        </div>`;
      }).join("") : `<div class="s" style="padding:2px 0">${sc === "global" ? "No extra tools added yet. Click + Add on any popular tool above, or turn on built-in browser tools in Settings -> Connectors." : "No project-only tools added yet."}</div>`}</div>
      <details class="adv-fold" data-mcp-fold="${sc}" ${mcpFoldOpen[sc] ? "open" : ""}><summary>Advanced: edit raw config (JSON)</summary>
        <div style="display:flex;flex-direction:column;gap:8px;margin-top:8px">
          ${spokenField(`${sc} MCP`, `<textarea class="field" rows="6" id="mcp-${sc}" aria-label="${sc} MCP servers" ${dis ? "disabled" : ""}>${esc(mcpDrafts[sc] ?? JSON.stringify(servers, null, 2))}</textarea>`, { local: true })}
          <div class="btn-row"><button class="btn-sec btn-sm" data-act="mcp-save" data-scope="${sc}" ${dis ? "disabled" : ""}>Save ${sc} JSON</button></div>
        </div>
      </details>
    </div>`;
  };
  return `<p class="view-lead">Add a tool, then choose which models can use it in Model access.</p>
    ${mcpErr ? `<div class="inline-err" role="alert">${esc(mcpErr)}</div>` : ""}
    ${catalogHtml}
    <div>
      <div class="set-group-title">Installed tools</div>
      <div class="hline-card">${section("global")}${section("project")}</div>
    </div>`;
}

function findInstalledPlaybook(slug: string): any | null {
  return skills.find((s) => skillSlug(s).toLowerCase() === slug.toLowerCase()) ?? null;
}

function skillsHtml(): string {
  const starterHtml = `<div>
    <div class="set-group-title">Starter playbooks</div>
    <div class="catalog-grid" data-testid="starter-playbooks">
      ${STARTER_PLAYBOOKS.map((pb) => {
        const installed = findInstalledPlaybook(pb.slug);
        return `<div class="catalog-card ${installed ? "on" : ""}" data-testid="starter-playbook-${esc(pb.slug)}">
          <div class="txt">
            <div class="t">${esc(pb.name)}</div>
            <div class="s">${esc(pb.description)}</div>
          </div>
          <button type="button" class="${installed ? "btn-sec on" : "btn-cta"} btn-sm" data-act="skill-starter-toggle" data-slug="${esc(pb.slug)}" ${skillBusy ? "disabled" : ""}>${installed ? "Remove…" : "+ Add"}</button>
        </div>`;
      }).join("")}
    </div>
  </div>`;

  const createFormHtml = skillFormOpen
    ? `<div class="hrow stack" data-testid="skill-create-form">
        <div class="txt"><div class="t">Create a Playbook</div><div class="s">Write repeatable instructions once. VectoCode saves and loads it automatically whenever a task fits.</div></div>
        <div class="form-grid">
          <div>
            <label class="s" for="skill-new-name" style="display:block;margin-bottom:4px">Title</label>
            <input class="field" id="skill-new-name" placeholder="e.g. Weekly Client Update" value="${esc(skillDraft.name)}" style="width:100%">
          </div>
          <div>
            <label class="s" for="skill-new-scope" style="display:block;margin-bottom:4px">Where to save</label>
            <select class="field" id="skill-new-scope" style="width:100%">
              <option value="global" ${skillFormScope === "global" ? "selected" : ""}>All projects (Global)</option>
              <option value="project" ${skillFormScope === "project" ? "selected" : ""} ${state.projectId ? "" : "disabled"}>This project only</option>
            </select>
          </div>
          <div class="full">
            <label class="s" for="skill-new-desc" style="display:block;margin-bottom:4px">Short description</label>
            <input class="field" id="skill-new-desc" placeholder="e.g. Draft a friendly weekly progress update in plain English" value="${esc(skillDraft.desc)}" style="width:100%">
          </div>
          <div class="full">
            ${spokenField("Instructions", `<textarea class="field" id="skill-new-body" rows="5" placeholder="Describe the steps, tone, or checklist your AI helper should follow..." style="font-family:var(--font);font-size:13px">${esc(skillDraft.body)}</textarea>`, { id: "skill-new-body" })}
          </div>
        </div>
        <div class="btn-row" style="justify-content:flex-end">
          <button type="button" class="btn-ghost btn-sm" data-act="skill-create-cancel">Cancel</button>
          <button type="button" class="btn-cta btn-sm" data-act="skill-create-save" ${skillBusy ? "disabled" : ""}>${skillBusy ? "Saving..." : "Save Playbook"}</button>
        </div>
      </div>`
    : "";

  const rows = skills
    .map((s) => {
      const slug = skillSlug(s);
      const sc = s.scope === "project" ? "project" : "global";
      return `<div class="hrow" data-testid="skill-row-${esc(slug)}">
        <div class="txt">
          <div class="t">${esc(s.name)}${scopeTag(s.scope)}</div>
          <div class="s">${esc(s.description)}</div>
        </div>
        <div class="ctl">
          <button type="button" class="btn-ghost btn-sm btn-danger" data-act="skill-remove" data-scope="${esc(sc)}" data-slug="${esc(slug)}" data-name="${esc(s.name)}" ${skillBusy ? "disabled" : ""}>Remove</button>
        </div>
      </div>`;
    })
    .join("");

  return `<p class="view-lead">Save a repeatable process for an assistant to follow when it applies.</p>
    ${starterHtml}
    <div>
      <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;margin-bottom:7px">
        <div class="set-group-title" style="margin:0">Your playbooks</div>
        <button type="button" class="btn-cta btn-sm" data-act="skill-create-open" data-testid="skill-create-open">${skillFormOpen ? "Close form" : "+ Create a Playbook"}</button>
      </div>
      <div class="hline-card">
        ${createFormHtml}
        ${rows || (skillFormOpen ? "" : '<div class="hrow"><div class="txt"><div class="s">No playbooks yet. Add a starter playbook above or click + Create a Playbook.</div></div></div>')}
      </div>
    </div>`;
}

function targetRuleDoc(): { source: string; content: string } {
  if (state.projectId) {
    const existing = rules.find((r) => r.source === "AGENTS.md") ?? rules.find((r) => r.scope === "project");
    return { source: existing?.source ?? "AGENTS.md", content: existing?.content ?? "" };
  }
  const globalDoc = rules.find((r) => r.source === "global/AGENTS.md") ?? rules.find((r) => r.scope === "global");
  return { source: globalDoc?.source ?? "global/AGENTS.md", content: globalDoc?.content ?? "" };
}

function ruleStarterActive(starter: StarterRule): boolean {
  const doc = targetRuleDoc();
  return doc.content.split(/\r?\n/).some((line) => line.trim() === starter.bullet);
}

function rulesHtml(): string {
  const target = targetRuleDoc();
  const starterChips = `<div>
    <div class="set-group-title">One-click rule starters</div>
    <p class="s" style="margin-bottom:8px;color:var(--text-3)">Click any rule to add or remove it in <span class="mono">${esc(target.source)}</span>.</p>
    <div class="chip-row" data-testid="rule-starter-chips">
      ${STARTER_RULES.map((sr) => {
        const on = ruleStarterActive(sr);
        const busy = ruleBusyId === sr.id;
        return `<button type="button" class="chip-toggle ${on ? "on" : ""}" data-act="rule-chip-toggle" data-id="${esc(sr.id)}" aria-pressed="${on}" ${busy ? "disabled" : ""}>${on ? "&#10003; " : "+ "}${esc(sr.label)}</button>`;
      }).join("")}
    </div>
  </div>`;

  const ruleRows = rules.map((r, i) => `<div class="hrow stack"><div class="txt"><div class="t mono">${esc(r.source)} ${scopeTag(r.scope)}</div></div>${spokenField(r.source, `<textarea class="field" rows="6" id="rule-${i}" aria-label="${esc(r.source)}">${esc(r.content)}</textarea>`, { local: true })}<div class="btn-row"><button class="btn-sec btn-sm" data-act="rule-save" data-i="${i}">Save ${esc(r.source)}</button></div></div>`).join("");
  return `<p class="view-lead">Set project conventions and shared instructions for your assistants.</p>
    ${starterChips}
    <div><div class="set-group-title">Rule files</div><div class="hline-card">${ruleRows || '<div class="hrow"><div class="txt"><div class="s">No rule files yet. Click any starter rule above to create one automatically.</div></div></div>'}</div></div>
    <div><div class="set-group-title">Shared project memory</div>
    <div class="hline-card"><div class="hrow stack"><div class="txt"><div class="s">${state.projectId ? memoryReady ? "Notes saved for this project." : "Could not load project memory. Reopen Extensions to retry." : "Open a project folder to save project-specific memory notes."}</div></div>${spokenField("Project memory", `<textarea class="field" rows="5" id="mem" aria-label="Project memory" ${memoryReady ? "" : "disabled"}>${esc(memory)}</textarea>`, { local: true })}<div class="btn-row"><button class="btn-sec btn-sm" data-act="mem-save" ${memoryReady ? "" : "disabled"}>Save memory</button></div></div></div></div>`;
}

function syncExtDraftsFromDom(page: HTMLElement): void {
  page.querySelectorAll<HTMLDetailsElement>("details.adv-fold[data-mcp-fold]").forEach((f) => {
    const sc = f.dataset.mcpFold as "global" | "project";
    if (sc === "global" || sc === "project") mcpFoldOpen[sc] = f.open;
  });
  for (const sc of ["global", "project"] as const) {
    const nameEl = $<HTMLInputElement>(`#mcp-new-name-${sc}`, page);
    const targetEl = $<HTMLInputElement>(`#mcp-new-target-${sc}`, page);
    const descEl = $<HTMLInputElement>(`#mcp-new-desc-${sc}`, page);
    if (nameEl || targetEl || descEl) {
      mcpAddDrafts[sc] = {
        name: nameEl?.value ?? mcpAddDrafts[sc].name,
        target: targetEl?.value ?? mcpAddDrafts[sc].target,
        desc: descEl?.value ?? mcpAddDrafts[sc].desc,
      };
    }
  }
  const sName = $<HTMLInputElement>("#skill-new-name", page);
  const sDesc = $<HTMLInputElement>("#skill-new-desc", page);
  const sBody = $<HTMLTextAreaElement>("#skill-new-body", page);
  const sScope = $<HTMLSelectElement>("#skill-new-scope", page);
  if (sName || sDesc || sBody) {
    skillDraft = {
      name: sName?.value ?? skillDraft.name,
      desc: sDesc?.value ?? skillDraft.desc,
      body: sBody?.value ?? skillDraft.body,
    };
  }
  if (sScope) skillFormScope = sScope.value === "project" ? "project" : "global";
}

export function renderExtensions(page: HTMLElement): void {
  if (page.getAttribute("aria-label") !== "Extensions") return;
  const old = page.querySelector<HTMLElement>("#ext-content");
  const tabChanged = old?.dataset.tab !== state.extTab;
  const railLeft = page.querySelector<HTMLElement>(".sr-nav")?.scrollLeft ?? 0;
  const railTop = page.querySelector<HTMLElement>(".sr-nav")?.scrollTop ?? 0;
  if (lastExtProjectId === state.projectId) syncExtDraftsFromDom(page);
  const st = tabChanged ? 0 : old?.scrollTop ?? 0;
  const ae = document.activeElement as HTMLElement | null;
  let focusSel: string | null = null;
  let focusVal = "";
  let focusIsText = false;
  let focusRange: [number | null, number | null] | null = null;
  if (ae && page.contains(ae)) {
    if (ae.id) focusSel = `#${CSS.escape(ae.id)}`;
    else if (ae.dataset.act) {
      const parts = [`[data-act="${CSS.escape(ae.dataset.act)}"]`];
      for (const attr of ["tab", "scope", "id", "slug", "sv", "i"] as const) {
        if (ae.dataset[attr]) parts.push(`[data-${attr}="${CSS.escape(ae.dataset[attr]!)}"]`);
      }
      focusSel = parts.join("");
    }
    if (ae instanceof HTMLInputElement || ae instanceof HTMLTextAreaElement) {
      focusIsText = true;
      focusVal = ae.value;
      try { focusRange = [ae.selectionStart, ae.selectionEnd]; } catch { focusRange = null; }
    }
  }

  const t = state.extTab;
  const unavailable = (t !== "access" && lastExtProjectId !== state.projectId) || (t === "mcp" && !mcp) ||
    (t === "skills" && !skillsReady) || (t === "rules" && !rulesReady);
  const body = unavailable
    ? '<div role="status">Could not read these settings yet. <button class="btn-sec btn-sm" data-act="ext-retry">Retry</button></div>'
    : t === "access" ? connectorAccessHtml() : t === "mcp" ? mcpHtml() : t === "plugins" ? pluginsHtml() : t === "skills" ? skillsHtml() : t === "rules" ? rulesHtml() : inheritHtml();
  const countFor = (id: string) => (id === "skills" && skills.length ? ` <span class="ext-count">${skills.length}</span>` : id === "rules" && rules.length ? ` <span class="ext-count">${rules.length}</span>` : "");
const tabName = TABS.find(([id]) => id === t)?.[1] ?? "Extensions";
  const symbols: Record<string, string> = {plugins:"plug",access:"layers",inherit:"term",mcp:"grid",skills:"book",rules:"edit"};
  const section = (keys: string[]) => `<div class="sr-grp">${keys.map((id) => {
    const label = TABS.find(([key]) => key === id)?.[1] ?? id;
    return `<button type="button" class="sr-btn${id === t ? " on" : ""}" data-act="ext-tab" data-tab="${id}" role="tab" aria-selected="${t === id}" aria-controls="ext-content" id="ext-tab-${id}" tabindex="${t === id ? 0 : -1}">${icon(symbols[id],16)}<span>${esc(label)}</span>${countFor(id)}</button>`;
  }).join("")}</div>`;
  const heading = t === "plugins" || t === "access" ? "" : `<div class="set-pane-head"><h2>${esc(tabName)}</h2></div>`;
  page.innerHTML = `<div class="settings-bar"><h1>Extensions</h1>
      <button class="wb-btn" data-act="ext-close" aria-label="Close extensions" title="Close extensions (Esc)">${icon("x",18)}</button>
    </div>
    <div class="settings-shell ext-shell">
      <aside class="settings-rail">
        <nav class="sr-nav" role="tablist" aria-label="Extensions" aria-orientation="${window.matchMedia("(max-width:860px)").matches ? "horizontal" : "vertical"}">
          ${section(["plugins","access"])}${section(["inherit","mcp"])}${section(["skills","rules"])}
        </nav>
      </aside>
      <div class="settings-main" id="ext-content" role="tabpanel" aria-labelledby="ext-tab-${esc(t)}" tabindex="0" data-tab="${esc(t)}">
        <div class="ext-detail" data-extension="${esc(t)}">${heading}${body}</div>
      </div>
    </div>`;
  const scroll = page.querySelector<HTMLElement>("#ext-content")!;
  scroll.scrollTop = st;
  const rail = page.querySelector<HTMLElement>(".sr-nav")!;
  rail.scrollLeft = railLeft;
  rail.scrollTop = railTop;
  const selectedTab = page.querySelector<HTMLElement>('.sr-btn[aria-selected="true"]');
  if (tabChanged) selectedTab?.scrollIntoView({block:"nearest",inline:"nearest"});
  if ((!focusSel && !page.contains(ae)) || tabChanged) {
    selectedTab?.focus({preventScroll:true});
    if (tabChanged) return;
  }
  if (focusSel) {
    const el = page.querySelector<HTMLElement>(focusSel);
    if (el) {
      if (focusIsText && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) {
        if (!el.readOnly && !el.disabled) el.value = focusVal;
        el.focus({ preventScroll: true });
        if (focusRange && focusRange[0] !== null && focusRange[1] !== null && el.value.length >= focusRange[1]) {
          try { el.setSelectionRange(focusRange[0], focusRange[1]); } catch { /* ignore */ }
        }
      } else {
        el.focus({ preventScroll: true });
      }
    }
  }
}

async function load(): Promise<void> {
  const pid = state.projectId;
  const version = ++loadVersion;
  const [m, s, r, mem] = await Promise.all([
    tryGet<any>(`/api/extensions/mcp${q({ project_id: pid })}`, null),
    tryGet<any>(`/api/extensions/skills${q({ project_id: pid })}`, null),
    tryGet<any>(`/api/extensions/rules${q({ project_id: pid })}`, null),
    pid ? tryGet<any>(`/api/extensions/memory${q({ project_id: pid })}`, null) : Promise.resolve({ content: "" }),
  ]);
  if (version !== loadVersion || pid !== state.projectId || state.view !== "extensions") return;
  skillsReady = Array.isArray(s?.skills);
  rulesReady = Array.isArray(r?.rules);
  memoryReady = !!pid && typeof mem?.content === "string";
  mcp = m; skills = skillsReady ? s.skills : []; rules = rulesReady ? r.rules : []; memory = memoryReady ? mem.content : "";
  rerender();
}
function rerender(): void { const p = document.getElementById("page"); if (p && state.view === "extensions") renderExtensions(p); }

export function initExtensions(): void {
  let restoreTab = "";
  const close = () => {
    if (state.view !== "extensions") return;
    state.view = "chat";
    emit("nav");
    const entry = restoreTab ? document.querySelector<HTMLElement>(`#sidebar [data-act="open-ext"][data-tab="${CSS.escape(restoreTab)}"]`) : null;
    const opener = entry?.getClientRects().length ? entry : document.querySelector<HTMLElement>("#prompt");
    restoreTab = "";
    opener?.focus({preventScroll:true});
  };
  acts["ext-close"] = close;
  document.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    if (target.id === "settings-layer" && state.view === "extensions") close();
    else if (state.view !== "extensions") restoreTab = target.closest<HTMLElement>('#sidebar [data-act="open-ext"]')?.dataset.tab ?? "";
  }, true);
  document.addEventListener("keydown",(event) => {
    if (state.view !== "extensions" || event.defaultPrevented || event.isComposing ||
        document.querySelector(".overlay-bg,dialog[open],.pop,.menu.open")) return;
    const page = document.querySelector<HTMLElement>('#settings-layer #page[aria-label="Extensions"]');
    if (!page) return;
    if (event.key === "Escape") {
      event.preventDefault();
      close();
    } else if (event.key === "Tab") {
      const focusable = Array.from(page.querySelectorAll<HTMLElement>("button,input,textarea,select,summary,a[href],[tabindex]"))
        .filter(node => node.tabIndex >= 0 && !node.matches(":disabled") && node.getClientRects().length);
      const first=focusable[0], last=focusable.at(-1);
      if (!page.contains(document.activeElement) || document.activeElement === (event.shiftKey ? first : last)) {
        event.preventDefault();
        (event.shiftKey ? last : first)?.focus();
      }
    } else if ((event.target as HTMLElement)?.matches(".sr-btn") &&
               ["ArrowDown","ArrowRight","ArrowUp","ArrowLeft","Home","End"].includes(event.key)) {
      const tabs = Array.from(page.querySelectorAll<HTMLElement>(".sr-btn"));
      const at = tabs.indexOf(event.target as HTMLElement);
      if (at < 0) return;
      event.preventDefault();
      const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 :
        (at + (["ArrowDown","ArrowRight"].includes(event.key) ? 1 : -1) + tabs.length) % tabs.length;
      tabs[next]?.click();
    }
  });

  on("plugins",rerender);
  on("connector-definitions",()=>{ if(state.view==="extensions")void load(); });
  initPlugins();
  acts["ext-retry"] = () => load();
  on("nav", () => {
    const enteredFresh = lastExtView !== "extensions" || lastExtProjectId !== state.projectId;
    lastExtView = state.view;
    lastExtProjectId = state.projectId;
    if (state.view === "extensions") {
      if (enteredFresh) {
        mcp = null; skills = []; rules = []; memory = "";
        skillsReady = rulesReady = memoryReady = false;
        mcpAddScope = null;
        mcpAddDrafts = { global: { name: "", target: "", desc: "" }, project: { name: "", target: "", desc: "" } };
        skillFormOpen = false;
        skillDraft = { name: "", desc: "", body: "" };
        mcpErr = "";
        mcpDrafts = { global: null, project: null };
        mcpFoldOpen = { global: false, project: false };
      }
      rerender();
      void load();
    } else {
      ++loadVersion;
      mcpErr = "";
      mcpDrafts = { global: null, project: null };
      mcpFoldOpen = { global: false, project: false };
    }
  });
  on("settings", rerender);
  acts["ext-tab"] = (b) => {
    if (state.extTab !== b.dataset.tab) cancelPluginDraft();
    state.extTab = b.dataset.tab!;
    rerender();
  };
  acts["ext-toggle"] = async (b) => { const on = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(on)); await saveSetting(extScope(), b.dataset.sv!, on); await load(); };

  acts["mcp-catalog-toggle"] = async (b) => {
    const tool = POPULAR_TOOLS.find((t) => t.id === b.dataset.id);
    if (!tool || toolBusyId || !mcp) return;
    if (isCatalogToolAdded(tool.id)) {
      const row = document.querySelector<HTMLElement>(`[data-act="mcp-remove"][data-name="${CSS.escape(tool.id)}"]`);
      row?.scrollIntoView({ block: "center" });
      row?.focus({ preventScroll: true });
      toast("Choose the copy to remove under Installed tools.");
      return;
    }
    if (mcpDrafts.global !== null) { toast("Save your pending global JSON changes first.", true); return; }
    toolBusyId = tool.id;
    rerender();
    try {
      const next = { ...(mcp.global?.mcpServers ?? {}), [tool.id]: tool.config };
      await put("/api/extensions/mcp", { scope: "global", projectId: state.projectId, mcpServers: next });
      emit("connector-config");
      toast(`Added ${tool.title} for all projects.`);
      await load();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving tools needs the engine." : (e as Error).message, true);
    } finally {
      toolBusyId = null;
      rerender();
    }
  };

  acts["mcp-add-open"] = (b) => {
    const sc = b.dataset.scope as "global" | "project";
    if (mcpAddScope === sc) {
      mcpAddScope = null;
      mcpAddDrafts[sc] = { name: "", target: "", desc: "" };
    } else {
      mcpAddScope = sc;
    }
    rerender();
  };
  acts["mcp-add-save"] = async (b) => {
    const sc = b.dataset.scope as "global" | "project";
    const name = ($<HTMLInputElement>(`#mcp-new-name-${sc}`)?.value ?? "").trim();
    const target = ($<HTMLInputElement>(`#mcp-new-target-${sc}`)?.value ?? "").trim();
    const desc = ($<HTMLInputElement>(`#mcp-new-desc-${sc}`)?.value ?? "").trim();
    if (!name) { toast("Enter a short name first.", true); return; }
    if (!target) { toast("Enter a web link or app command first.", true); return; }
    if (mcpDrafts[sc] !== null) { toast("Save your pending JSON changes first.", true); return; }
    const existing = { ...(mcp?.[sc]?.mcpServers ?? {}) };
    if (Object.hasOwn(existing, name)) { toast("That name is already in use. Choose another or edit the existing tool.", true); return; }
    if (/^https?:\/\//i.test(target)) {
      existing[name] = { type: "http", transport: "http", url: target, ...(desc ? { description: desc } : {}) };
    } else {
      const parts = target.split(/\s+/);
      existing[name] = { command: parts[0], args: parts.slice(1), ...(desc ? { description: desc } : {}) };
    }
    try {
      await put("/api/extensions/mcp", { scope: sc, projectId: state.projectId, mcpServers: existing });
      mcpAddScope = null;
      mcpAddDrafts[sc] = { name: "", target: "", desc: "" };
      mcpDrafts[sc] = null;
      emit("connector-config");
      toast(`Added ${name}.`);
      await load();
    } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Saving needs the engine." : (e as Error).message, true); }
  };
  acts["mcp-remove"] = async (b) => {
    const sc = b.dataset.scope as "global" | "project";
    const name = b.dataset.name!;
    const projectId = state.projectId;
    if (mcpDrafts[sc] !== null) { toast("Save your pending JSON changes first.", true); return; }
    if (!(await confirmBox("Remove tool?", `Remove "${name}" from ${sc === "global" ? "all projects" : "this project"}? Other copies will stay installed.`, "Remove"))) return;
    if (projectId !== state.projectId || state.view !== "extensions") return;
    const existing = { ...(mcp?.[sc]?.mcpServers ?? {}) };
    delete existing[name];
    try {
      await put("/api/extensions/mcp", { scope: sc, projectId: state.projectId, mcpServers: existing });
      mcpDrafts[sc] = null;
      emit("connector-config");
      toast(`Removed ${name}.`);
      await load();
    } catch (e) { toast((e as Error).message, true); }
  };
  acts["mcp-save"] = async (b) => {
    const sc = b.dataset.scope as "global" | "project";
    const ta = $<HTMLTextAreaElement>(`#mcp-${sc}`);
    const raw = ta?.value ?? mcpDrafts[sc] ?? "";
    mcpDrafts[sc] = raw;
    const fold = ta?.closest<HTMLDetailsElement>("details.adv-fold");
    if (fold) mcpFoldOpen[sc] = fold.open;
    let parsed: unknown;
    try {
      parsed = JSON.parse(raw);
    } catch {
      mcpErr = "That is not valid JSON yet. Check commas and quotes.";
      mcpFoldOpen[sc] = true;
      rerender();
      $<HTMLTextAreaElement>(`#mcp-${sc}`)?.focus();
      return;
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      mcpErr = "Enter an object with a name and configuration for each tool.";
      mcpFoldOpen[sc] = true;
      rerender();
      $<HTMLTextAreaElement>(`#mcp-${sc}`)?.focus();
      return;
    }
    const projectId = state.projectId;
    const removed = Object.keys(mcp?.[sc]?.mcpServers ?? {}).filter((name) => !Object.hasOwn(parsed as object, name));
    if (removed.length && !(await confirmBox("Remove tools?", `Remove ${removed.join(", ")} from ${sc === "global" ? "all projects" : "this project"}?`, "Remove and save"))) return;
    if (projectId !== state.projectId || state.view !== "extensions") return;
    mcpErr = "";
    try {
      await put("/api/extensions/mcp", { scope: sc, projectId, mcpServers: parsed });
      mcpDrafts[sc] = null;
      emit("connector-config");
      toast(`Saved ${sc} tools.`);
      await load();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving needs the engine." : (e as Error).message, true);
    }
  };

  acts["skill-create-open"] = () => {
    skillFormOpen = !skillFormOpen;
    if (skillFormOpen) {
      skillFormScope = state.projectId ? "project" : "global";
    } else {
      skillDraft = { name: "", desc: "", body: "" };
    }
    rerender();
    if (skillFormOpen) $<HTMLInputElement>("#skill-new-name")?.focus();
  };
  acts["skill-create-cancel"] = () => {
    skillFormOpen = false;
    skillDraft = { name: "", desc: "", body: "" };
    rerender();
  };
  acts["skill-create-save"] = async () => {
    const name = ($<HTMLInputElement>("#skill-new-name")?.value ?? "").trim();
    const description = ($<HTMLInputElement>("#skill-new-desc")?.value ?? "").trim();
    const instructions = ($<HTMLTextAreaElement>("#skill-new-body")?.value ?? "").trim();
    const scopeSel = $<HTMLSelectElement>("#skill-new-scope")?.value;
    const scope: "global" | "project" = scopeSel === "project" && state.projectId ? "project" : "global";
    skillFormScope = scope;
    skillDraft = { name, desc: description, body: instructions };
    if (!name) { toast("Give your playbook a title first.", true); $<HTMLInputElement>("#skill-new-name")?.focus(); return; }
    if (!instructions) { toast("Add instructions for your playbook.", true); $<HTMLTextAreaElement>("#skill-new-body")?.focus(); return; }
    skillBusy = true;
    rerender();
    try {
      const r = await post<{ skill?: any; skills?: any[] }>("/api/extensions/skills", {
        scope,
        projectId: scope === "project" ? state.projectId : undefined,
        name,
        description: description || name,
        instructions,
      });
      skillFormOpen = false;
      skillDraft = { name: "", desc: "", body: "" };
      if (Array.isArray(r?.skills)) skills = r.skills;
      else await load();
      toast(`Saved playbook "${name}".`);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving playbooks needs the engine." : (e as Error).message, true);
    } finally {
      skillBusy = false;
      rerender();
    }
  };

  document.addEventListener("input", (ev) => {
    if (state.view !== "extensions") return;
    const t = ev.target as HTMLInputElement | HTMLTextAreaElement;
    if (t.id === "mcp-global") mcpDrafts.global = t.value;
    else if (t.id === "mcp-project") mcpDrafts.project = t.value;
    else if (t.id === "mcp-new-name-global") mcpAddDrafts.global.name = t.value;
    else if (t.id === "mcp-new-target-global") mcpAddDrafts.global.target = t.value;
    else if (t.id === "mcp-new-desc-global") mcpAddDrafts.global.desc = t.value;
    else if (t.id === "mcp-new-name-project") mcpAddDrafts.project.name = t.value;
    else if (t.id === "mcp-new-target-project") mcpAddDrafts.project.target = t.value;
    else if (t.id === "mcp-new-desc-project") mcpAddDrafts.project.desc = t.value;
    else if (t.id === "skill-new-name") skillDraft.name = t.value;
    else if (t.id === "skill-new-desc") skillDraft.desc = t.value;
    else if (t.id === "skill-new-body") skillDraft.body = t.value;
  });

  acts["skill-starter-toggle"] = async (b) => {
    const slug = b.dataset.slug;
    const pb = STARTER_PLAYBOOKS.find((x) => x.slug === slug);
    if (!pb) return;
    const installed = findInstalledPlaybook(pb.slug);
    const projectId = state.projectId;
    if (installed && !(await confirmBox("Remove playbook?", `Remove "${installed.name || pb.name}" from your ${installed.scope === "project" ? "project" : "global"} playbooks?`, "Remove"))) return;
    if (projectId !== state.projectId || state.view !== "extensions") return;
    skillBusy = true;
    rerender();
    try {
      if (installed) {
        const sc = installed.scope === "project" ? "project" : "global";
        const realSlug = skillSlug(installed);
        const r = await del<{ deleted?: boolean; skills?: any[] }>(
          `/api/extensions/skills/${encodeURIComponent(sc)}/${encodeURIComponent(realSlug)}${q({ project_id: state.projectId })}`
        );
        if (Array.isArray(r?.skills)) skills = r.skills;
        else await load();
        toast(`Removed "${pb.name}".`);
      } else {
        const scope: "global" | "project" = state.projectId ? "project" : "global";
        const r = await post<{ skill?: any; skills?: any[] }>("/api/extensions/skills", {
          scope,
          projectId: scope === "project" ? state.projectId : undefined,
          name: pb.name,
          description: pb.description,
          instructions: pb.instructions,
        });
        if (Array.isArray(r?.skills)) skills = r.skills;
        else await load();
        toast(`Added "${pb.name}" playbook.`);
      }
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving playbooks needs the engine." : (e as Error).message, true);
    } finally {
      skillBusy = false;
      rerender();
    }
  };

  acts["skill-remove"] = async (b) => {
    const scope = b.dataset.scope === "project" ? "project" : "global";
    const slug = b.dataset.slug ?? "";
    const name = b.dataset.name ?? slug;
    if (!slug) return;
    const projectId = state.projectId;
    if (!(await confirmBox("Remove playbook?", `Remove "${name}" from your ${scope === "project" ? "project" : "global"} playbooks?`, "Remove"))) return;
    if (projectId !== state.projectId || state.view !== "extensions") return;
    skillBusy = true;
    rerender();
    try {
      const r = await del<{ deleted?: boolean; skills?: any[] }>(
        `/api/extensions/skills/${encodeURIComponent(scope)}/${encodeURIComponent(slug)}${q({ project_id: state.projectId })}`
      );
      if (Array.isArray(r?.skills)) skills = r.skills;
      else await load();
      toast(`Removed "${name}".`);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Removing playbooks needs the engine." : (e as Error).message, true);
    } finally {
      skillBusy = false;
      rerender();
    }
  };

  acts["rule-chip-toggle"] = async (b) => {
    const starter = STARTER_RULES.find((x) => x.id === b.dataset.id);
    if (!starter || ruleBusyId) return;
    if (rules.some((r, i) => $<HTMLTextAreaElement>(`#rule-${i}`)?.value !== r.content)) {
      toast("Save your rule file edits first.", true);
      return;
    }
    ruleBusyId = starter.id;
    rerender();
    try {
      const target = targetRuleDoc();
      const lines = target.content ? target.content.split(/\r?\n/) : [];
      const existsIdx = lines.findIndex(
        (l) => l.trim() === starter.bullet
      );
      let nextContent: string;
      let added: boolean;
      if (existsIdx >= 0) {
        lines.splice(existsIdx, 1);
        nextContent = lines.join("\n").replace(/\n{3,}/g, "\n\n").trimEnd() + "\n";
        added = false;
      } else {
        const base = target.content.trimEnd();
        nextContent = base ? `${base}\n${starter.bullet}\n` : `# House Rules\n\n${starter.bullet}\n`;
        added = true;
      }
      await put("/api/extensions/rules", { projectId: state.projectId, source: target.source, content: nextContent });
      toast(added ? `Added rule to ${target.source}.` : `Removed rule from ${target.source}.`);
      await load();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving house rules needs the engine." : (e as Error).message, true);
    } finally {
      ruleBusyId = null;
      rerender();
    }
  };

  acts["rule-save"] = async (b) => { const r = rules[Number(b.dataset.i)]; try { await put("/api/extensions/rules", { projectId: state.projectId, source: r.source, content: $<HTMLTextAreaElement>(`#rule-${b.dataset.i}`)!.value }); toast(`Saved ${r.source}.`); await load(); } catch (e) { toast((e as Error).message, true); } };
  acts["mem-save"] = async () => { try { await put("/api/extensions/memory", { projectId: state.projectId, content: $<HTMLTextAreaElement>("#mem")!.value }); toast("Project memory saved."); } catch (e) { toast((e as Error).message, true); } };
  void get;
}
