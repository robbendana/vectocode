import { spokenField } from "./field-mic";
import { esc, icon, $ } from "./dom";
import { brandIcon } from "./brand-icons";
import { state, emit, on, toast } from "./state";
import { get, post, put, del, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import { pluginsHtml, initPlugins, cancelPluginDraft, installedPluginCount } from "./plugins";
import { connectorAccessHtml } from "./connector-access";
import { confirmBox } from "./overlays";
import { PARITY_SETTINGS } from "./generated/parity";
import { effectiveOf, saveSetting } from "./settings-store";
import type { Scope } from "./types";

type ExtSection = "discover" | "mcp" | "skills" | "agents" | "plugins" | "access";
type DiscoverCategory = "all" | "mcp" | "plugins" | "skills" | "agents";

// Unified 6-section Extensions architecture.
// "Plugins" stays immediately before "Model access" to preserve keyboard navigation and plugin workflows.
const TABS: [ExtSection, string][] = [
  ["discover", "Discover"],
  ["mcp", "MCP Servers"],
  ["skills", "Skills & Rules"],
  ["agents", "Agents"],
  ["plugins", "Plugins"],
  ["access", "Model access"],
];

const DISCOVER_CATS: [DiscoverCategory, string][] = [
  ["all", "All"],
  ["mcp", "MCP Servers"],
  ["plugins", "Plugins"],
  ["skills", "Skills"],
  ["agents", "Custom Agents"],
];

interface CuratedMcpServer {
  id: string;
  name: string;
  brand: string;
  fallbackIcon?: string;
  desc: string;
  authNote: string;
  quickInstall?: { command: string; args: string[]; description: string };
  prefillTarget?: string;
  tags: string;
}

// 28 real-world curated MCP servers with authentic bundled official brand marks.
// Account-backed servers prefer subscription sign-in, CLI sharing, or encrypted Vault (never plaintext keys).
const CURATED_MCP_SERVERS: CuratedMcpServer[] = [
  {
    id: "github",
    name: "GitHub",
    brand: "github",
    desc: "Inspect repositories, issues, review requests, and workflow runs.",
    authNote: "Sign in with GitHub App or CLI",
    prefillTarget: "https://api.githubcopilot.com/mcp/",
    tags: "git repos prs issues code",
  },
  {
    id: "notion",
    name: "Notion",
    brand: "notion",
    desc: "Search workspace pages, product specs, and structured databases.",
    authNote: "OAuth or encrypted Vault token",
    prefillTarget: "https://mcp.notion.com/mcp",
    tags: "docs wiki notes knowledge base",
  },
  {
    id: "google-drive",
    name: "Google Drive",
    brand: "google-drive",
    desc: "Find, read, and organize files and folders in Google Drive.",
    authNote: "Sign in via Google Workspace or CLI",
    prefillTarget: "npx -y @modelcontextprotocol/server-gdrive",
    tags: "google workspace files docs storage",
  },
  {
    id: "gmail",
    name: "Gmail",
    brand: "gmail",
    desc: "Read threads, search messages, and prepare email drafts.",
    authNote: "Sign in via Google Workspace or CLI",
    prefillTarget: "npx -y @gongrzhe/server-gmail-autoauth-mcp",
    tags: "google email inbox mail",
  },
  {
    id: "google-calendar",
    name: "Google Calendar",
    brand: "google-calendar",
    desc: "Check availability, inspect events, and draft meeting updates.",
    authNote: "Sign in via Google Workspace or CLI",
    prefillTarget: "npx -y @cocal/google-calendar-mcp",
    tags: "google schedule meetings events",
  },
  {
    id: "slack",
    name: "Slack",
    brand: "slack",
    desc: "Read project channels, threads, and summarize team discussions.",
    authNote: "Encrypted Vault token or CLI sign-in",
    prefillTarget: "npx -y @modelcontextprotocol/server-slack",
    tags: "chat messaging channels team",
  },
  {
    id: "figma",
    name: "Figma",
    brand: "figma",
    desc: "Inspect frames, layout tokens, and component specs from Figma files.",
    authNote: "OAuth or Figma desktop bridge",
    prefillTarget: "https://mcp.figma.com/mcp",
    tags: "design ui prototypes tokens",
  },
  {
    id: "linear",
    name: "Linear",
    brand: "linear",
    desc: "Browse issues, cycles, projects, and update task status.",
    authNote: "OAuth or encrypted Vault key",
    prefillTarget: "https://mcp.linear.app/mcp",
    tags: "issues tracker roadmap sprints",
  },
  {
    id: "supabase",
    name: "Supabase",
    brand: "supabase",
    desc: "Inspect Postgres schemas, migrations, logs, and edge functions.",
    authNote: "OAuth or CLI sign-in",
    prefillTarget: "https://mcp.supabase.com/mcp",
    tags: "database postgres auth backend",
  },
  {
    id: "postgres",
    name: "PostgreSQL",
    brand: "postgres",
    desc: "Run read-only schema inspection and SQL queries against Postgres.",
    authNote: "Local DB or encrypted Vault URL",
    prefillTarget: "npx -y @modelcontextprotocol/server-postgres",
    tags: "sql database relational db",
  },
  {
    id: "stripe",
    name: "Stripe",
    brand: "stripe",
    desc: "Inspect products, subscriptions, invoices, and payment docs.",
    authNote: "OAuth or encrypted Vault key",
    prefillTarget: "https://mcp.stripe.com",
    tags: "payments billing checkout subscriptions",
  },
  {
    id: "vercel",
    name: "Vercel",
    brand: "vercel",
    desc: "Check deployments, preview URLs, build logs, and domains.",
    authNote: "Vercel OAuth or CLI sign-in",
    prefillTarget: "https://mcp.vercel.com",
    tags: "hosting deploy frontend nextjs",
  },
  {
    id: "cloudflare",
    name: "Cloudflare",
    brand: "cloudflare",
    desc: "Manage Workers, KV, R2 storage, DNS, and deployment logs.",
    authNote: "Cloudflare OAuth or Wrangler CLI",
    prefillTarget: "https://docs.mcp.cloudflare.com/mcp",
    tags: "workers cdn edge dns",
  },
  {
    id: "sentry",
    name: "Sentry",
    brand: "sentry",
    desc: "Investigate stack traces, recent errors, and release health.",
    authNote: "Sentry OAuth or encrypted Vault token",
    prefillTarget: "https://mcp.sentry.dev/mcp",
    tags: "errors monitoring crash debugging",
  },
  {
    id: "playwright",
    name: "Playwright",
    brand: "playwright",
    desc: "Open web pages, click through flows, and verify layouts automatically.",
    authNote: "Runs locally · no key needed",
    quickInstall: {
      command: "npx",
      args: ["-y", "@playwright/mcp@latest"],
      description: "Open web pages, click through flows, and verify layouts automatically.",
    },
    tags: "browser testing automation screenshots qa",
  },
  {
    id: "context7",
    name: "Context7 Live Docs",
    brand: "upstash",
    desc: "Look up up-to-date documentation for popular libraries and frameworks.",
    authNote: "Runs locally · no key needed",
    quickInstall: {
      command: "npx",
      args: ["-y", "@upstash/context7-mcp"],
      description: "Look up up-to-date documentation for popular libraries and frameworks.",
    },
    tags: "docs documentation reference upstash",
  },
  {
    id: "fetch",
    name: "Web Page Reader (Fetch)",
    brand: "",
    fallbackIcon: "globe",
    desc: "Read and summarize live web pages directly inside chat.",
    authNote: "Runs locally · no key needed",
    quickInstall: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-fetch"],
      description: "Read and summarize live web pages directly inside chat.",
    },
    tags: "web http scrape reader url",
  },
  {
    id: "memory",
    name: "Persistent Memory",
    brand: "",
    fallbackIcon: "layers",
    desc: "Remember key facts, decisions, and notes across conversations.",
    authNote: "Runs locally · no key needed",
    quickInstall: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-memory"],
      description: "Remember key facts, decisions, and notes across conversations.",
    },
    tags: "knowledge graph recall notes",
  },
  {
    id: "sequential-thinking",
    name: "Sequential Thinking",
    brand: "",
    fallbackIcon: "flow",
    desc: "Break complex multi-step problems into clear, careful reasoning steps.",
    authNote: "Runs locally · no key needed",
    quickInstall: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-sequential-thinking"],
      description: "Break complex multi-step problems into clear, careful reasoning steps.",
    },
    tags: "reasoning planning analysis",
  },
  {
    id: "filesystem",
    name: "Filesystem",
    brand: "",
    fallbackIcon: "folder",
    desc: "Read and search approved local folders with explicit directory boundaries.",
    authNote: "Local folder permissions · no key needed",
    quickInstall: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-filesystem", "."],
      description: "Read and search approved local folders with explicit directory boundaries.",
    },
    tags: "files local directory folders",
  },
  {
    id: "brave-search",
    name: "Brave Search",
    brand: "brave",
    desc: "Run fast web and news searches with clean source citations.",
    authNote: "Encrypted Vault key (Settings → Vault)",
    prefillTarget: "npx -y @modelcontextprotocol/server-brave-search",
    tags: "web search research internet",
  },
  {
    id: "puppeteer",
    name: "Puppeteer",
    brand: "puppeteer",
    desc: "Automate Chromium pages, evaluate DOM state, and capture screenshots.",
    authNote: "Runs locally · no key needed",
    quickInstall: {
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-puppeteer"],
      description: "Automate Chromium pages, evaluate DOM state, and capture screenshots.",
    },
    tags: "browser headless chrome automation",
  },
  {
    id: "docker",
    name: "Docker",
    brand: "docker",
    desc: "Inspect local containers, images, compose stacks, and container logs.",
    authNote: "Local Docker Engine · no cloud key",
    prefillTarget: "npx -y mcp-server-docker",
    tags: "containers devops local docker",
  },
  {
    id: "jira",
    name: "Atlassian / Jira",
    brand: "jira",
    desc: "Browse Jira issues, sprint boards, and Confluence project docs.",
    authNote: "Atlassian OAuth sign-in",
    prefillTarget: "https://mcp.atlassian.com/v1/sse",
    tags: "atlassian jira confluence tickets agile",
  },
  {
    id: "asana",
    name: "Asana",
    brand: "asana",
    desc: "Track tasks, milestones, and project timelines in Asana.",
    authNote: "Asana OAuth sign-in",
    prefillTarget: "https://mcp.asana.com/sse",
    tags: "tasks project management milestones",
  },
  {
    id: "hubspot",
    name: "HubSpot",
    brand: "hubspot",
    desc: "Look up CRM contacts, deals, notes, and campaign records.",
    authNote: "HubSpot OAuth or encrypted Vault token",
    prefillTarget: "npx -y @hubspot/mcp-server",
    tags: "crm sales contacts marketing",
  },
  {
    id: "blender",
    name: "Blender",
    brand: "blender",
    desc: "Inspect scenes, materials, and automate 3D workflows in Blender.",
    authNote: "Local Blender bridge · no key needed",
    prefillTarget: "uvx blender-mcp",
    tags: "3d modeling render studio",
  },
  {
    id: "canva",
    name: "Canva",
    brand: "canva",
    desc: "Search designs, brand kits, and presentation decks in Canva.",
    authNote: "Canva OAuth or CLI sign-in",
    prefillTarget: "https://mcp.canva.com/mcp",
    tags: "design slides graphics brand",
  },
];

interface StarterPluginIdea {
  id: string;
  name: string;
  brand?: string;
  desc: string;
}

const STARTER_PLUGIN_IDEAS: StarterPluginIdea[] = [
  { id: "release-checklist", name: "Release Readiness Checklist", brand: "github", desc: "Slash command that verifies tests, changelog, and security hygiene before shipping." },
  { id: "pr-reviewer", name: "Plain-English Code Reviewer", desc: "Summarizes diffs, flags risky edge cases, and drafts clean review notes." },
  { id: "weekly-digest", name: "Weekly Stakeholder Digest", brand: "notion", desc: "Turns recent commits and completed tasks into an executive update." },
  { id: "design-token-audit", name: "Design Token Sync", brand: "figma", desc: "Checks spacing, typography, and contrast drift between specs and UI." },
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

interface StarterAgentPreset {
  slug: string;
  name: string;
  role: string;
  ic: string;
  description: string;
  instructions: string;
}

const STARTER_AGENTS: StarterAgentPreset[] = [
  {
    slug: "agent-qa-verifier",
    name: "Visual & QA Verifier",
    role: "Testing & UI craft",
    ic: "checkc",
    description: "Audits layouts, responsive breakpoints, accessibility, and edge cases before sign-off.",
    instructions: "# Custom Agent: Visual & QA Verifier\n\nRole: Independent QA and visual craft verifier.\n- Verify changes in a real browser across desktop and narrow widths.\n- Check contrast, spacing, keyboard focus, and zero console errors.\n- Report concrete pass/fail findings with exact file references.",
  },
  {
    slug: "agent-docs-writer",
    name: "Plain-English Docs Writer",
    role: "Documentation & guides",
    ic: "book",
    description: "Writes clear READMEs, onboarding guides, and release notes without jargon.",
    instructions: "# Custom Agent: Plain-English Docs Writer\n\nRole: Documentation and release communication specialist.\n- Lead with what changed and why it matters in everyday language.\n- Keep steps scannable, accurate to the actual code, and free of filler.",
  },
  {
    slug: "agent-security-auditor",
    name: "Privacy & Security Reviewer",
    role: "Safety & secret hygiene",
    ic: "shield",
    description: "Checks for leaked paths, exposed secrets, unsafe permissions, and missing validation.",
    instructions: "# Custom Agent: Privacy & Security Reviewer\n\nRole: Local-first security and public-safety auditor.\n- Confirm no personal paths, emails, tokens, or secrets appear in tracked files.\n- Flag unsafe shell commands, unescaped HTML, or overly broad permissions.",
  },
  {
    slug: "agent-architect",
    name: "Architecture & Refactor Lead",
    role: "Structure & performance",
    ic: "layers",
    description: "Reviews module boundaries, reduces complexity, and keeps builds lean and fast.",
    instructions: "# Custom Agent: Architecture & Refactor Lead\n\nRole: Clean architecture and performance specialist.\n- Spot duplicated logic, brittle coupling, and avoidable runtime overhead.\n- Propose minimal, well-scoped refactors with clear trade-offs.",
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
let accessEntries: any[] = [];
let mcpErr = "";
let mcpAddScope: "global" | "project" | null = null;
let mcpDrafts: Record<"global" | "project", string | null> = { global: null, project: null };
let mcpFoldOpen: Record<"global" | "project", boolean> = { global: false, project: false };
let mcpAddDrafts: Record<"global" | "project", { name: string; target: string; desc: string }> = {
  global: { name: "", target: "", desc: "" },
  project: { name: "", target: "", desc: "" },
};
let discoverQuery = "";
let discoverCat: DiscoverCategory = "all";
let mcpDirQuery = "";
let customFormOpen = false;
let customFormNote = "";
let cliImportOpen = false;
let scrollToRules = false;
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
let enteredViaSidebarNav = false;

const extScope = (): Scope => (state.projectId ? "project" : "global");

// Map legacy deep-link section IDs cleanly into the unified 6-section Extensions hub.
function canonicalTab(raw?: string | null): ExtSection {
  const k = (raw ?? "").trim().toLowerCase();
  if (k === "discover") return "discover";
  if (k === "mcp" || k === "inherit") return "mcp";
  if (k === "skills" || k === "rules") return "skills";
  if (k === "agents") return "agents";
  if (k === "plugins" || k === "installed") return "plugins";
  if (k === "access") return "access";
  return "discover";
}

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

function isCustomAgentSkill(s: any): boolean {
  const slug = skillSlug(s).toLowerCase();
  const name = String(s?.name ?? "").trim().toLowerCase();
  const body = String(s?.instructions ?? s?.content ?? "");
  return slug.startsWith("agent-")
    || /^#\s*Custom Agent:/i.test(body.trim())
    || STARTER_AGENTS.some((a) => slug === a.slug || slug === slugifyName(a.name) || name === a.name.toLowerCase());
}

function findInstalledAgent(ag: StarterAgentPreset): any | null {
  const nameSlug = slugifyName(ag.name);
  return skills.find((s) => {
    const slug = skillSlug(s).toLowerCase();
    return slug === ag.slug || slug === nameSlug || String(s?.name ?? "").trim().toLowerCase() === ag.name.toLowerCase();
  }) ?? null;
}

function savedCustomAgents(): any[] {
  return skills.filter(isCustomAgentSkill);
}

function savedPlaybooks(): any[] {
  return skills.filter((s) => !isCustomAgentSkill(s));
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
    ? `${avail.length} available on this computer (${sample(avail)}). Off for this project.`
    : "0 found on this computer";
}

function plinthHtml(inner: string): string {
  return `<span class="ext-plinth" aria-hidden="true">${inner}</span>`;
}

type CliOrigin = "agy" | "claude" | "codex";

interface InheritedConnectorStatus {
  name: string;
  cli: CliOrigin;
  cliLabel: "Antigravity" | "Claude" | "Codex";
  needsAuth: boolean;
  statusText: string;
}

function normalizeCliOrigin(raw?: string | null): CliOrigin | null {
  const s = String(raw ?? "").trim().toLowerCase();
  if (!s) return null;
  if (s === "agy" || s.includes("antigravity")) return "agy";
  if (s === "claude" || s.includes("claude")) return "claude";
  if (s === "codex" || s.includes("codex")) return "codex";
  return null;
}

function cliDisplayLabel(cli: CliOrigin): "Antigravity" | "Claude" | "Codex" {
  return cli === "agy" ? "Antigravity" : cli === "claude" ? "Claude" : "Codex";
}

function isProviderUnauthenticated(cli: CliOrigin): boolean {
  const p = state.providers.find((x) => x.id === cli);
  return !!p && p.authenticated === false;
}

function isNeedsAuthValue(authStatus?: string | null, entryState?: string | null, cli?: CliOrigin): boolean {
  const a = String(authStatus ?? "").trim().toLowerCase();
  if (a === "needs_auth" || a === "needs_sign_in" || a === "needs-sign-in" || a === "unauthenticated" || a === "expired" || a === "signed_out") return true;
  if (a === "connected" || a === "authenticated" || a === "signed_in" || a === "ready" || a === "ok") return false;
  if (entryState === "unavailable") return true;
  return cli ? isProviderUnauthenticated(cli) : false;
}

function inheritedConnectorStatuses(): InheritedConnectorStatus[] {
  const out: InheritedConnectorStatus[] = [];
  const seen = new Set<string>();
  const add = (name: string, cli: CliOrigin, needsAuth: boolean) => {
    const clean = name.trim();
    if (!clean) return;
    const key = `${cli}:${clean.toLowerCase()}`;
    if (seen.has(key)) return;
    seen.add(key);
    const cliLabel = cliDisplayLabel(cli);
    out.push({
      name: clean,
      cli,
      cliLabel,
      needsAuth,
      statusText: needsAuth ? "Needs sign-in" : `Connected via ${cliLabel}`,
    });
  };

  for (const e of accessEntries) {
    const cli = normalizeCliOrigin(e?.inheritedFrom ?? e?.owner ?? (e?.kind === "inherited" ? e?.source : ""));
    if (!cli || e?.sourceEnabled === false) continue;
    const needsAuth = isNeedsAuthValue(e?.authStatus, e?.state, cli);
    add(String(e?.name ?? ""), cli, needsAuth);
  }

  const richConnectors = Array.isArray(mcp?.connectors) ? mcp.connectors : [];
  for (const c of richConnectors) {
    const cli = normalizeCliOrigin(c?.inheritedFrom ?? c?.owner ?? c?.source);
    if (!cli) continue;
    const needsAuth = isNeedsAuthValue(c?.authStatus, c?.state, cli);
    add(String(c?.name ?? c?.id ?? ""), cli, needsAuth);
  }

  const inh = mcp?.inherited ?? {};
  for (const cli of ["agy", "claude", "codex"] as const) {
    const list = Array.isArray(inh[cli]) ? inh[cli] : [];
    for (const item of list) {
      if (typeof item === "string") {
        add(item, cli, isProviderUnauthenticated(cli));
      } else if (item && typeof item === "object") {
        const name = String(item.name ?? item.id ?? "");
        add(name, cli, isNeedsAuthValue(item.authStatus, item.state, cli));
      }
    }
  }
  return out;
}

function matchInheritedForServer(srv: CuratedMcpServer): InheritedConnectorStatus | null {
  const all = inheritedConnectorStatuses();
  if (!all.length) return null;
  const targets = new Set([srv.id.toLowerCase(), srv.name.toLowerCase(), (srv.brand ?? "").toLowerCase()].filter(Boolean));
  return all.find((c) => {
    const n = c.name.toLowerCase();
    return targets.has(n) || n.includes(srv.id.toLowerCase()) || srv.id.toLowerCase().includes(n);
  }) ?? null;
}

function inheritedStatusPillHtml(c: InheritedConnectorStatus): string {
  return `<span class="ext-conn-pill ${c.needsAuth ? "is-warn" : "is-ok"}" data-testid="mcp-status-${esc(slugifyName(c.name))}"><span class="dot6 ${c.needsAuth ? "amber" : "green"}" aria-hidden="true"></span>${esc(c.statusText)}</span>`;
}

function inheritedConnectorListHtml(items: InheritedConnectorStatus[]): string {
  if (!items.length) return "";
  return `<div class="ext-inh-list" data-testid="mcp-inherited-status-list">${items.map((c) => `<div class="ext-inh-row">
    <div class="ext-inh-left">
      ${brandIcon(c.name, 18)}
      <strong class="ext-inh-name">${esc(c.name)}</strong>
      ${inheritedStatusPillHtml(c)}
    </div>
    <div class="btn-row">
      ${c.needsAuth
        ? `<button type="button" class="btn-sec btn-sm" data-act="chat-create-flow" data-kind="mcp" data-subject="${esc(`Reconnect ${c.name} via ${c.cliLabel}`)}" data-testid="mcp-reconnect-${esc(slugifyName(c.name))}">${icon("compose", 13)} Reconnect</button>`
        : `<button type="button" class="btn-ghost btn-sm" data-act="ext-tab" data-tab="access">Model access</button>`}
    </div>
  </div>`).join("")}</div>`;
}

function cliImportsInnerHtml(): string {
  const keys = PARITY_SETTINGS.filter((s) => s.uiSection === "extensions");
  const labels: Record<string, [string, string]> = {
    "cliInheritance.claude": ["Claude Code MCP servers", "Import servers already configured in Claude Code."],
    "cliInheritance.agy": ["Antigravity plugins & tools", "Import plugins and MCP tools configured in Antigravity."],
    "cliInheritance.codex": ["Codex MCP servers", "Import servers configured in Codex CLI."],
    "cliInheritance.strictMcpConfig": ["Strict connector filtering", "Claude always filters external servers by your approved Model access rules."],
  };
  const inh = mcp?.inherited ?? {};
  const avail = mcp?.available ?? {};

  return `<p class="ext-section-note">Discover tools already signed in through your CLIs for ${state.projectId ? "this project" : "all projects"}. Your sign-ins stay inside their original apps.</p>
    <div class="hline-card">${keys.map((d) => {
      const [t, s] = labels[d.key] ?? [d.key, d.description];
      const v = effectiveOf(d);
      const keyEnd = d.key.split(".").pop()!;
      const hasCount = keyEnd === "claude" || keyEnd === "agy" || keyEnd === "codex";
      const summary = hasCount
        ? formatToolList(Array.isArray(avail[keyEnd]) ? avail[keyEnd] : [], Array.isArray(inh[keyEnd]) ? inh[keyEnd] : [], v.value === true)
        : "";
      const fixed = d.key === "cliInheritance.strictMcpConfig";
      const rowIcon = keyEnd === "claude" ? plinthHtml(brandIcon("claude", 22))
        : keyEnd === "agy" ? plinthHtml(brandIcon("antigravity", 22))
        : keyEnd === "codex" ? plinthHtml(brandIcon("codex", 22))
        : plinthHtml(`<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon("shield", 17)}</span>`);
      return `<div class="hrow" data-setting-key="${esc(d.key)}" data-testid="${esc(d.testId)}"><div class="cli-share-row">${rowIcon}<div class="txt"><div class="t">${esc(t)}${fixed ? " · Always on" : scopeTag(v.from)}</div><div class="s">${esc(s)}${summary ? `<br><span class="mono" style="font-size:12px;color:var(--text-3)">${esc(summary)}</span>` : ""}</div></div></div><div class="ctl"><button type="button" class="switch" role="switch" aria-label="${esc(t)}" aria-checked="${fixed || v.value === true}" data-act="ext-toggle" data-sv="${esc(d.key)}" ${fixed ? "disabled" : ""}></button></div></div>`;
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

function customMcpFormHtml(sc: "global" | "project", note = ""): string {
  const dis = sc === "project" && !state.projectId;
  return `<div class="mcp-add-form" data-testid="mcp-custom-form">
    ${note ? `<p class="s" style="margin:0;color:var(--text-2)">${esc(note)}</p>` : ""}
    <div class="form-grid">
      <div><label class="s" for="mcp-new-name-${sc}" style="display:block;margin-bottom:4px">Short name</label><input class="field" id="mcp-new-name-${sc}" placeholder="e.g. my-notes" autocomplete="off" spellcheck="false" value="${esc(mcpAddDrafts[sc].name)}" style="width:100%"></div>
      <div><label class="s" for="mcp-new-target-${sc}" style="display:block;margin-bottom:4px">Web link (https://...) or app command</label><input class="field mono" id="mcp-new-target-${sc}" placeholder="https://example.com/mcp or npx ..." autocomplete="off" spellcheck="false" value="${esc(mcpAddDrafts[sc].target)}" style="width:100%"></div>
    </div>
    <div><label class="s" for="mcp-new-desc-${sc}" style="display:block;margin-bottom:4px">What does it do? (optional)</label><input class="field" id="mcp-new-desc-${sc}" placeholder="e.g. Search company docs" value="${esc(mcpAddDrafts[sc].desc)}" style="width:100%"></div>
    <p class="s" style="margin:0;color:var(--text-3)">Prefer subscription OAuth sign-in or encrypted keys in Settings → Vault &amp; Passwords. Never paste plaintext API keys here.</p>
    <div class="btn-row" style="justify-content:flex-end">
      <button type="button" class="btn-ghost btn-sm" data-act="ext-import-custom-mcp">Cancel</button>
      <button type="button" class="btn-cta btn-sm" data-act="mcp-add-save" data-scope="${sc}" ${dis ? "disabled" : ""}>Add MCP server</button>
    </div>
  </div>`;
}

function mcpDirectoryCardHtml(srv: CuratedMcpServer, idx: number): string {
  const added = isCatalogToolAdded(srv.id);
  const inherited = matchInheritedForServer(srv);
  const busy = toolBusyId === srv.id;
  const delay = Math.min(idx, 7) * 24;
  const localBtn = srv.quickInstall
    ? `<button type="button" class="btn-sec btn-sm${added ? " on" : ""}" data-act="mcp-catalog-toggle" data-id="${esc(srv.id)}" ${toolBusyId ? "disabled" : ""}>${busy ? "Saving..." : added ? "Installed" : "+ Quick add"}</button>`
    : `<button type="button" class="btn-sec btn-sm${added ? " on" : ""}" data-act="ext-mcp-quick-cfg" data-id="${esc(srv.id)}">${added ? "Installed" : "Add locally"}</button>`;
  const primaryAction = inherited?.needsAuth
    ? `<button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="mcp" data-subject="${esc(`Reconnect ${srv.name} via ${inherited.cliLabel}`)}">${icon("compose", 13)} Reconnect</button>`
    : `<button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="mcp" data-subject="${esc(srv.name)}">${icon("compose", 13)} Set up in chat</button>`;
  const statusChip = inherited
    ? inheritedStatusPillHtml(inherited)
    : added
      ? '<span class="ext-status-inline"><span class="dot6 green" aria-hidden="true"></span> Added</span>'
      : "";
  return `<article class="ext-card${added || (inherited && !inherited.needsAuth) ? " is-active" : ""}" style="--vc-stagger:${delay}ms" data-testid="discover-mcp-${esc(srv.id)}">
    <div class="ext-card-top">
      ${plinthHtml(brandIcon(srv.brand || srv.id, 22, srv.fallbackIcon || "plug"))}
      <div class="ext-card-head">
        <div class="ext-card-title">
          <strong>${esc(srv.name)}</strong>
          ${statusChip}
        </div>
        <p class="ext-card-desc">${esc(srv.desc)}</p>
        <div class="ext-auth-note">${esc(srv.authNote)}</div>
      </div>
    </div>
    <div class="ext-card-foot">
      ${localBtn}
      ${primaryAction}
    </div>
  </article>`;
}

function discoverResultsHtml(): string {
  const qv = discoverQuery.trim().toLowerCase();
  const hit = (hay: string) => !qv || hay.toLowerCase().includes(qv);

  const mcpMatches = CURATED_MCP_SERVERS.filter((s) =>
    hit(`${s.id} ${s.name} ${s.desc} ${s.authNote} ${s.tags}`)
  );
  const pluginMatches = STARTER_PLUGIN_IDEAS.filter((p) => hit(`${p.id} ${p.name} ${p.desc} plugin`));
  const skillMatches = STARTER_PLAYBOOKS.filter((pb) => hit(`${pb.slug} ${pb.name} ${pb.description} skill playbook`));
  const agentMatches = STARTER_AGENTS.filter((a) => hit(`${a.slug} ${a.name} ${a.role} ${a.description} agent`));

  const sections: string[] = [];

  if (discoverCat === "all" || discoverCat === "mcp") {
    const cards = mcpMatches.map((srv, idx) => mcpDirectoryCardHtml(srv, idx)).join("");
    sections.push(`<section class="ext-hub-sec" data-testid="discover-mcp-directory">
      <div class="ext-sec-head">
        <div>
          <h3>Curated MCP Servers <span>${mcpMatches.length}</span></h3>
          <p>Connect everyday tools safely via guided chat setup, CLI sign-in, or zero-key local servers.</p>
        </div>
        <button type="button" class="btn-sec btn-sm" data-act="ext-import-custom-mcp">${icon("plus", 14)} Import / Add Custom MCP</button>
      </div>
      ${customFormOpen ? customMcpFormHtml("global", customFormNote) : ""}
      ${cards ? `<div class="ext-card-grid">${cards}</div>` : '<div class="ext-empty-row">No MCP servers match that search.</div>'}
    </section>`);
  }

  if (discoverCat === "all" || discoverCat === "plugins") {
    const cards = pluginMatches.map((p, idx) => `<article class="ext-card" style="--vc-stagger:${idx * 28}ms" data-testid="discover-plugin-${esc(p.id)}">
      <div class="ext-card-top">
        ${plinthHtml(p.brand ? brandIcon(p.brand, 22) : `<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon("plug", 18)}</span>`)}
        <div class="ext-card-head">
          <div class="ext-card-title"><strong>${esc(p.name)}</strong></div>
          <p class="ext-card-desc">${esc(p.desc)}</p>
        </div>
      </div>
      <div class="ext-card-foot">
        <button type="button" class="btn-sec btn-sm" data-act="ext-tab" data-tab="plugins">Open Plugins</button>
        <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="plugin" data-subject="${esc(p.name)}">${icon("compose", 13)} Create in chat</button>
      </div>
    </article>`).join("");

    sections.push(`<section class="ext-hub-sec" data-testid="discover-plugins">
      <div class="ext-sec-head">
        <div>
          <h3>Featured Plugins <span>${pluginMatches.length}</span></h3>
          <p>Bundle reusable slash commands and skills into shareable workspace plugins.</p>
        </div>
        <button type="button" class="btn-sec btn-sm" data-act="ext-tab" data-tab="plugins">Manage Plugins ${icon("arrowr", 13)}</button>
      </div>
      ${cards ? `<div class="ext-card-grid">${cards}</div>` : '<div class="ext-empty-row">No plugin starters match that search.</div>'}
    </section>`);
  }

  if (discoverCat === "all" || discoverCat === "skills") {
    const cards = skillMatches.map((pb, idx) => {
      const installed = findInstalledPlaybook(pb.slug);
      return `<article class="ext-card${installed ? " is-active" : ""}" style="--vc-stagger:${idx * 28}ms" data-testid="discover-skill-${esc(pb.slug)}">
        <div class="ext-card-top">
          ${plinthHtml(`<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon("book", 18)}</span>`)}
          <div class="ext-card-head">
            <div class="ext-card-title">
              <strong>${esc(pb.name)}</strong>
              ${installed ? '<span class="ext-status-inline"><span class="dot6 green" aria-hidden="true"></span> Installed</span>' : ""}
            </div>
            <p class="ext-card-desc">${esc(pb.description)}</p>
          </div>
        </div>
        <div class="ext-card-foot">
          <button type="button" class="btn-sec btn-sm${installed ? " on" : ""}" data-act="skill-starter-toggle" data-slug="${esc(pb.slug)}" ${skillBusy ? "disabled" : ""}>${installed ? "Remove" : "+ Add"}</button>
          <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="skill" data-subject="${esc(pb.name)}">${icon("compose", 13)} Customize in chat</button>
        </div>
      </article>`;
    }).join("");

    sections.push(`<section class="ext-hub-sec" data-testid="discover-skills">
      <div class="ext-sec-head">
        <div>
          <h3>Starter Skills <span>${skillMatches.length}</span></h3>
          <p>Reusable instructions VectoCode loads automatically whenever a task fits.</p>
        </div>
        <button type="button" class="btn-sec btn-sm" data-act="ext-tab" data-tab="skills">Skills &amp; Rules ${icon("arrowr", 13)}</button>
      </div>
      ${cards ? `<div class="ext-card-grid">${cards}</div>` : '<div class="ext-empty-row">No skills match that search.</div>'}
    </section>`);
  }

  if (discoverCat === "all" || discoverCat === "agents") {
    const cards = agentMatches.map((ag, idx) => {
      const installed = findInstalledAgent(ag);
      return `<article class="ext-card${installed ? " is-active" : ""}" style="--vc-stagger:${idx * 28}ms" data-testid="discover-agent-${esc(ag.slug)}">
        <div class="ext-card-top">
          ${plinthHtml(`<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon(ag.ic, 18)}</span>`)}
          <div class="ext-card-head">
            <div class="ext-card-title">
              <strong>${esc(ag.name)}</strong>
              ${installed ? '<span class="ext-status-inline"><span class="dot6 green" aria-hidden="true"></span> Saved</span>' : `<span class="prec">${esc(ag.role)}</span>`}
            </div>
            <p class="ext-card-desc">${esc(ag.description)}</p>
          </div>
        </div>
        <div class="ext-card-foot">
          <button type="button" class="btn-sec btn-sm${installed ? " on" : ""}" data-act="ext-agent-preset-add" data-slug="${esc(ag.slug)}" ${skillBusy ? "disabled" : ""}>${installed ? "Remove" : "+ Save preset"}</button>
          <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="agent" data-subject="${esc(ag.name)}">${icon("compose", 13)} Customize in chat</button>
        </div>
      </article>`;
    }).join("");

    sections.push(`<section class="ext-hub-sec" data-testid="discover-agents">
      <div class="ext-sec-head">
        <div>
          <h3>Custom Agents <span>${agentMatches.length}</span></h3>
          <p>Specialized assistant roles for visual testing, documentation, security, and architecture.</p>
        </div>
        <button type="button" class="btn-sec btn-sm" data-act="ext-tab" data-tab="agents">Open Agents ${icon("arrowr", 13)}</button>
      </div>
      ${cards ? `<div class="ext-card-grid">${cards}</div>` : '<div class="ext-empty-row">No custom agents match that search.</div>'}
    </section>`);
  }

  return sections.join("");
}

function discoverHtml(): string {
  return `<div class="ext-discover" data-testid="extensions-discover">
    <div class="set-pane-head">
      <h2>Discover</h2>
      <p>Browse curated MCP servers, plugins, skills, and custom agents, or build your own in chat.</p>
    </div>

    <div class="ext-build-strip" data-testid="build-with-agent-strip">
      <div class="ext-build-copy">
        <strong>Build with Agent in Chat</strong>
        <span>Describe what you need in plain English. VectoCode designs, wires, and verifies it for you.</span>
      </div>
      <div class="btn-row ext-build-actions">
        <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="plugin">${icon("compose", 14)} Create Plugin</button>
        <button type="button" class="btn-sec btn-sm" data-act="chat-create-flow" data-kind="mcp">${icon("plug", 14)} Create MCP Server</button>
        <button type="button" class="btn-sec btn-sm" data-act="chat-create-flow" data-kind="skill">${icon("book", 14)} Generate Skill</button>
        <button type="button" class="btn-sec btn-sm" data-act="chat-create-flow" data-kind="agent">${icon("team", 14)} New Custom Agent</button>
      </div>
    </div>

    <div class="ext-discover-controls">
      <div class="ext-search-box">
        ${icon("search", 16)}
        <input class="field" id="ext-discover-search" type="search" placeholder="Search 28 MCP servers, plugins, skills, and agents..." aria-label="Search extensions and MCP servers" autocomplete="off" spellcheck="false" value="${esc(discoverQuery)}">
      </div>
      <div class="filter-bar ext-cat-tabs" role="tablist" aria-label="Filter extensions by category">
        ${DISCOVER_CATS.map(([id, label]) =>
          `<button type="button" role="tab" aria-selected="${discoverCat === id}" class="${discoverCat === id ? "on" : ""}" data-act="ext-discover-cat" data-cat="${id}">${esc(label)}</button>`
        ).join("")}
      </div>
    </div>

    <div id="ext-discover-results">${discoverResultsHtml()}</div>
  </div>`;
}

function mcpDirectoryResultsHtml(): string {
  const qv = mcpDirQuery.trim().toLowerCase();
  const list = CURATED_MCP_SERVERS.filter((s) =>
    !qv || `${s.id} ${s.name} ${s.desc} ${s.authNote} ${s.tags}`.toLowerCase().includes(qv)
  );
  return list.length
    ? `<div class="ext-card-grid">${list.map((srv, idx) => mcpDirectoryCardHtml(srv, idx)).join("")}</div>`
    : '<div class="ext-empty-row">No curated MCP servers match that search.</div>';
}

function mcpServersHtml(): string {
  const inheritedItems = inheritedConnectorStatuses();
  const cliCount = inheritedItems.length;
  const needsAuthCount = inheritedItems.filter((c) => c.needsAuth).length;

  const scopeBlock = (sc: "global" | "project") => {
    const dis = sc === "project" && !state.projectId;
    const servers: Record<string, any> = mcp?.[sc]?.mcpServers ?? {};
    const names = Object.keys(servers);
    const adding = mcpAddScope === sc && !dis;
    return `<div class="ext-scope-block">
      <div class="ext-sec-head">
        <div>
          <h3>${sc === "global" ? "All projects" : "This project only"} <span>${names.length}</span></h3>
          <p>${sc === "global" ? "MCP servers available across every project in VectoCode." : dis ? "Open a project folder to add project-only MCP servers." : "Active only while working inside this project."}</p>
        </div>
        <button type="button" class="btn-sec btn-sm" data-act="mcp-add-open" data-scope="${sc}" ${dis ? "disabled" : ""}>${adding ? "Cancel" : "+ Add custom MCP"}</button>
      </div>
      ${adding ? `<div class="mcp-add-form">
        <div class="form-grid">
          <div><label class="s" for="mcp-new-name-${sc}" style="display:block;margin-bottom:4px">Short name</label><input class="field" id="mcp-new-name-${sc}" placeholder="e.g. my-notes" autocomplete="off" spellcheck="false" value="${esc(mcpAddDrafts[sc].name)}" style="width:100%"></div>
          <div><label class="s" for="mcp-new-target-${sc}" style="display:block;margin-bottom:4px">Web link (https://...) or app command</label><input class="field mono" id="mcp-new-target-${sc}" placeholder="https://example.com/mcp or npx ..." autocomplete="off" spellcheck="false" value="${esc(mcpAddDrafts[sc].target)}" style="width:100%"></div>
        </div>
        <div><label class="s" for="mcp-new-desc-${sc}" style="display:block;margin-bottom:4px">What does it do? (optional)</label><input class="field" id="mcp-new-desc-${sc}" placeholder="e.g. Search company docs" value="${esc(mcpAddDrafts[sc].desc)}" style="width:100%"></div>
        <div class="btn-row" style="justify-content:flex-end"><button type="button" class="btn-cta btn-sm" data-act="mcp-add-save" data-scope="${sc}">Add MCP server</button></div>
      </div>` : ""}
      ${names.length ? `<div class="ext-card-grid">${names.map((name, idx) => {
        const meta = describeServer(servers[name]);
        return `<article class="ext-card is-active" style="--vc-stagger:${Math.min(idx, 5) * 24}ms">
          <div class="ext-card-top">
            ${plinthHtml(brandIcon(name, 22))}
            <div class="ext-card-head">
              <div class="ext-card-title">
                <strong class="mono">${esc(name)}</strong>
                <span class="ext-status-inline"><span class="dot6 green" aria-hidden="true"></span> ${esc(meta.badge)}</span>
              </div>
              <p class="ext-card-desc" title="${esc(meta.detail)}">${esc(meta.detail)}</p>
            </div>
          </div>
          <div class="ext-card-foot">
            <button type="button" class="btn-sec btn-sm" data-act="chat-create-flow" data-kind="mcp" data-subject="${esc(name)}">${icon("compose", 13)} Configure in chat</button>
            <button type="button" class="btn-ghost btn-sm btn-danger" data-act="mcp-remove" data-scope="${sc}" data-name="${esc(name)}" ${dis ? "disabled" : ""}>Remove</button>
          </div>
        </article>`;
      }).join("")}</div>` : `<div class="ext-empty-row">${sc === "global" ? "No custom MCP servers added yet. Add one from the directory below or create one in chat." : "No project-only MCP servers added yet."}</div>`}
      <details class="adv-fold" data-mcp-fold="${sc}" ${mcpFoldOpen[sc] ? "open" : ""}><summary>Advanced: edit raw config (JSON)</summary>
        <div style="display:flex;flex-direction:column;gap:8px;margin-top:8px">
          ${spokenField(`${sc} MCP`, `<textarea class="field" rows="6" id="mcp-${sc}" aria-label="${sc} MCP servers" ${dis ? "disabled" : ""}>${esc(mcpDrafts[sc] ?? JSON.stringify(servers, null, 2))}</textarea>`, { local: true })}
          <div class="btn-row"><button type="button" class="btn-sec btn-sm" data-act="mcp-save" data-scope="${sc}" ${dis ? "disabled" : ""}>Save ${sc} JSON</button></div>
        </div>
      </details>
    </div>`;
  };

  return `<div class="ext-mcp-hub" data-testid="extensions-mcp">
    <div class="set-pane-head">
      <h2>MCP Servers</h2>
      <div class="btn-row">
        <button type="button" class="btn-sec btn-sm" data-act="ext-import-custom-mcp">${icon("plus", 14)} Import / Add Custom MCP</button>
        <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="mcp">${icon("compose", 14)} Create MCP in Chat</button>
      </div>
      <p>Connect local and cloud MCP servers, reuse tools from your signed-in CLIs, and control access per model.</p>
    </div>

    ${mcpErr ? `<div class="inline-err" role="alert">${esc(mcpErr)}</div>` : ""}
    ${customFormOpen ? customMcpFormHtml("global", customFormNote) : ""}

    <details class="ext-acc" data-testid="mcp-cli-imports" ${cliImportOpen ? "open" : ""}>
      <summary>
        <span class="ext-acc-l">${icon("term", 16)}<span>Imported from CLIs</span></span>
        <span class="ext-acc-r">${cliCount ? `${cliCount} inherited${needsAuthCount ? ` · ${needsAuthCount} needs sign-in` : ""}` : "Claude · Antigravity · Codex"} ${icon("chev", 13)}</span>
      </summary>
      <div class="ext-acc-body">${cliImportsInnerHtml()}</div>
    </details>

    ${inheritedItems.length ? `<section class="ext-hub-sec ext-inh-summary" data-testid="mcp-inherited-summary">
      <div class="ext-sec-head">
        <div>
          <h3>Inherited from your CLIs <span>${inheritedItems.length}</span></h3>
          <p>Sign-ins stay inside your installed CLIs. Reconnect any tool that needs sign-in in one click.</p>
        </div>
      </div>
      ${inheritedConnectorListHtml(inheritedItems)}
    </section>` : ""}

    ${scopeBlock("global")}
    ${scopeBlock("project")}

    <section class="ext-hub-sec" data-testid="popular-tools-catalog">
      <div class="ext-sec-head">
        <div>
          <h3>Curated Directory <span>${CURATED_MCP_SERVERS.length}</span></h3>
          <p>Quick-add zero-key local tools or launch guided chat setup for account-backed integrations.</p>
        </div>
      </div>
      <div class="ext-search-box" style="margin-bottom:14px">
        ${icon("search", 16)}
        <input class="field" id="ext-mcp-search" type="search" placeholder="Filter 28 curated MCP servers..." aria-label="Filter curated MCP servers" autocomplete="off" spellcheck="false" value="${esc(mcpDirQuery)}">
      </div>
      <div id="ext-mcp-dir-results">${mcpDirectoryResultsHtml()}</div>
    </section>
  </div>`;
}

function findInstalledPlaybook(slug: string): any | null {
  return skills.find((s) => skillSlug(s).toLowerCase() === slug.toLowerCase()) ?? null;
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

function skillsAndRulesHtml(): string {
  const playbooks = savedPlaybooks();
  const target = targetRuleDoc();

  const createFormHtml = skillFormOpen
    ? `<div class="mcp-add-form" data-testid="skill-create-form">
        <div class="txt"><div class="t">Create a Skill</div><div class="s">Write repeatable instructions once. VectoCode loads it automatically whenever a task fits.</div></div>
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
          <button type="button" class="btn-cta btn-sm" data-act="skill-create-save" ${skillBusy ? "disabled" : ""}>${skillBusy ? "Saving..." : "Save Skill"}</button>
        </div>
      </div>`
    : "";

  const savedSkillCards = playbooks.map((s, idx) => {
    const slug = skillSlug(s);
    const sc = s.scope === "project" ? "project" : "global";
    return `<article class="ext-card is-active" style="--vc-stagger:${Math.min(idx, 5) * 24}ms" data-testid="skill-row-${esc(slug)}">
      <div class="ext-card-top">
        ${plinthHtml(`<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon("book", 18)}</span>`)}
        <div class="ext-card-head">
          <div class="ext-card-title"><strong>${esc(s.name)}</strong>${scopeTag(s.scope)}</div>
          <p class="ext-card-desc">${esc(s.description)}</p>
        </div>
      </div>
      <div class="ext-card-foot">
        <button type="button" class="btn-sec btn-sm" data-act="chat-create-flow" data-kind="skill" data-subject="${esc(s.name)}">${icon("compose", 13)} Refine in chat</button>
        <button type="button" class="btn-ghost btn-sm btn-danger" data-act="skill-remove" data-scope="${esc(sc)}" data-slug="${esc(slug)}" data-name="${esc(s.name)}" ${skillBusy ? "disabled" : ""}>Remove</button>
      </div>
    </article>`;
  }).join("");

  const starterSkillCards = STARTER_PLAYBOOKS.map((pb, idx) => {
    const installed = findInstalledPlaybook(pb.slug);
    return `<article class="ext-card${installed ? " is-active" : ""}" style="--vc-stagger:${idx * 24}ms" data-testid="starter-playbook-${esc(pb.slug)}">
      <div class="ext-card-top">
        ${plinthHtml(`<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon("book", 18)}</span>`)}
        <div class="ext-card-head">
          <div class="ext-card-title">
            <strong>${esc(pb.name)}</strong>
            ${installed ? '<span class="ext-status-inline"><span class="dot6 green" aria-hidden="true"></span> Installed</span>' : ""}
          </div>
          <p class="ext-card-desc">${esc(pb.description)}</p>
        </div>
      </div>
      <div class="ext-card-foot">
        <button type="button" class="${installed ? "btn-sec on" : "btn-sec"} btn-sm" data-act="skill-starter-toggle" data-slug="${esc(pb.slug)}" ${skillBusy ? "disabled" : ""}>${installed ? "Remove…" : "+ Add"}</button>
        <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="skill" data-subject="${esc(pb.name)}">${icon("compose", 13)} Customize in chat</button>
      </div>
    </article>`;
  }).join("");

  const ruleRows = rules.map((r, i) => `<div class="hrow stack"><div class="txt"><div class="t mono">${esc(r.source)} ${scopeTag(r.scope)}</div></div>${spokenField(r.source, `<textarea class="field" rows="6" id="rule-${i}" aria-label="${esc(r.source)}">${esc(r.content)}</textarea>`, { local: true })}<div class="btn-row"><button type="button" class="btn-sec btn-sm" data-act="rule-save" data-i="${i}">Save ${esc(r.source)}</button></div></div>`).join("");

  return `<div class="ext-skills-rules" data-testid="extensions-skills-rules">
    <div class="set-pane-head">
      <h2>Skills &amp; Rules</h2>
      <div class="btn-row">
        <button type="button" class="btn-sec btn-sm" data-act="skill-create-open" data-testid="skill-create-open">${skillFormOpen ? "Close form" : "+ Create Skill"}</button>
        <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="skill">${icon("compose", 14)} Create in Chat</button>
      </div>
      <p>Save repeatable skills, project conventions, and shared memory notes for your assistants.</p>
    </div>

    ${createFormHtml}

    <section class="ext-hub-sec">
      <div class="ext-sec-head">
        <div><h3>Installed Skills <span>${playbooks.length}</span></h3></div>
      </div>
      ${savedSkillCards ? `<div class="ext-card-grid">${savedSkillCards}</div>` : '<div class="ext-empty-row">No skills installed yet. Add a starter below, generate one in chat, or click + Create Skill.</div>'}
    </section>

    <section class="ext-hub-sec" data-testid="starter-playbooks">
      <div class="ext-sec-head">
        <div><h3>Starter Skills <span>${STARTER_PLAYBOOKS.length}</span></h3></div>
      </div>
      <div class="ext-card-grid">${starterSkillCards}</div>
    </section>

    <section class="ext-hub-sec" id="ext-rules-section">
      <div class="ext-sec-head">
        <div>
          <h3>Rules <span>${rules.length}</span></h3>
          <p>Toggle quick conventions into <span class="mono">${esc(target.source)}</span> or edit your rule files directly.</p>
        </div>
      </div>
      <div class="chip-row" data-testid="rule-starter-chips" style="margin-bottom:14px">
        ${STARTER_RULES.map((sr) => {
          const on = ruleStarterActive(sr);
          const busy = ruleBusyId === sr.id;
          return `<button type="button" class="chip-toggle ${on ? "on" : ""}" data-act="rule-chip-toggle" data-id="${esc(sr.id)}" aria-pressed="${on}" ${busy ? "disabled" : ""}>${on ? icon("check", 12) : icon("plus", 12)}<span>${esc(sr.label)}</span></button>`;
        }).join("")}
      </div>
      <div class="hline-card">${ruleRows || '<div class="hrow"><div class="txt"><div class="s">No rule files yet. Click any starter rule above to create one automatically.</div></div></div>'}</div>
    </section>

    <section class="ext-hub-sec">
      <div class="ext-sec-head">
        <div>
          <h3>Shared Project Memory</h3>
          <p>${state.projectId ? memoryReady ? "Persistent notes saved for this project." : "Could not load project memory. Reopen Extensions to retry." : "Open a project folder to save project-specific memory notes."}</p>
        </div>
      </div>
      <div class="hline-card"><div class="hrow stack">${spokenField("Project memory", `<textarea class="field" rows="5" id="mem" aria-label="Project memory" ${memoryReady ? "" : "disabled"}>${esc(memory)}</textarea>`, { local: true })}<div class="btn-row"><button type="button" class="btn-sec btn-sm" data-act="mem-save" ${memoryReady ? "" : "disabled"}>Save memory</button></div></div></div>
    </section>
  </div>`;
}

function agentsHtml(): string {
  const agents = savedCustomAgents();
  const savedCards = agents.map((a, idx) => {
    const slug = skillSlug(a);
    const sc = a.scope === "project" ? "project" : "global";
    return `<article class="ext-card is-active" style="--vc-stagger:${Math.min(idx, 5) * 24}ms" data-testid="custom-agent-row-${esc(slug)}">
      <div class="ext-card-top">
        ${plinthHtml(`<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon("team", 18)}</span>`)}
        <div class="ext-card-head">
          <div class="ext-card-title"><strong>${esc(a.name)}</strong>${scopeTag(a.scope)}</div>
          <p class="ext-card-desc">${esc(a.description)}</p>
        </div>
      </div>
      <div class="ext-card-foot">
        <button type="button" class="btn-sec btn-sm" data-act="chat-create-flow" data-kind="agent" data-subject="${esc(a.name)}">${icon("compose", 13)} Edit in chat</button>
        <button type="button" class="btn-ghost btn-sm btn-danger" data-act="skill-remove" data-scope="${esc(sc)}" data-slug="${esc(slug)}" data-name="${esc(a.name)}" ${skillBusy ? "disabled" : ""}>Remove</button>
      </div>
    </article>`;
  }).join("");

  const starterCards = STARTER_AGENTS.map((ag, idx) => {
    const installed = findInstalledAgent(ag);
    return `<article class="ext-card${installed ? " is-active" : ""}" style="--vc-stagger:${idx * 28}ms" data-testid="agent-starter-${esc(ag.slug)}">
      <div class="ext-card-top">
        ${plinthHtml(`<span class="vc-brand-ic is-mono" style="width:20px;height:20px">${icon(ag.ic, 18)}</span>`)}
        <div class="ext-card-head">
          <div class="ext-card-title">
            <strong>${esc(ag.name)}</strong>
            ${installed ? '<span class="ext-status-inline"><span class="dot6 green" aria-hidden="true"></span> Saved</span>' : `<span class="prec">${esc(ag.role)}</span>`}
          </div>
          <p class="ext-card-desc">${esc(ag.description)}</p>
        </div>
      </div>
      <div class="ext-card-foot">
        <button type="button" class="btn-sec btn-sm${installed ? " on" : ""}" data-act="ext-agent-preset-add" data-slug="${esc(ag.slug)}" ${skillBusy ? "disabled" : ""}>${installed ? "Remove" : "+ Save preset"}</button>
        <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="agent" data-subject="${esc(ag.name)}">${icon("compose", 13)} Customize in chat</button>
      </div>
    </article>`;
  }).join("");

  return `<div class="ext-agents" data-testid="extensions-agents">
    <div class="set-pane-head">
      <h2>Agents</h2>
      <div class="btn-row">
        <button type="button" class="btn-cta btn-sm" data-act="chat-create-flow" data-kind="agent">${icon("compose", 14)} Create Agent in Chat</button>
      </div>
      <p>Specialized custom agent personas you can save for reviews, testing, documentation, or security audits.</p>
    </div>

    <section class="ext-hub-sec">
      <div class="ext-sec-head">
        <div><h3>Saved Custom Agents <span>${agents.length}</span></h3></div>
      </div>
      ${savedCards ? `<div class="ext-card-grid">${savedCards}</div>` : '<div class="ext-empty-row">No custom agents saved yet. Click Create Agent in Chat or save a specialist preset below.</div>'}
    </section>

    <section class="ext-hub-sec">
      <div class="ext-sec-head">
        <div>
          <h3>Specialist Presets <span>${STARTER_AGENTS.length}</span></h3>
          <p>Ready-to-use agent roles you can add in one click or tailor in chat.</p>
        </div>
      </div>
      <div class="ext-card-grid">${starterCards}</div>
    </section>
  </div>`;
}

function modelAccessSectionHtml(): string {
  return `<div class="ext-access" data-testid="extensions-access">
    <div class="set-pane-head">
      <h2>Model access</h2>
      <p>Control which AI models can run tools from your connected CLIs and custom MCP servers.</p>
    </div>
    ${connectorAccessHtml()}
    <div class="ext-access-cli-bar">
      <span>Looking for tools already configured in Claude Code, Antigravity, or Codex?</span>
      <button type="button" class="btn-sec btn-sm" data-act="ext-tab" data-tab="inherit">Imported from CLIs ${icon("arrowr", 13)}</button>
    </div>
  </div>`;
}

function syncExtDraftsFromDom(page: HTMLElement): void {
  page.querySelectorAll<HTMLDetailsElement>("details.adv-fold[data-mcp-fold]").forEach((f) => {
    const sc = f.dataset.mcpFold as "global" | "project";
    if (sc === "global" || sc === "project") mcpFoldOpen[sc] = f.open;
  });
  const cliFold = page.querySelector<HTMLDetailsElement>('details.ext-acc[data-testid="mcp-cli-imports"]');
  if (cliFold) cliImportOpen = cliFold.open;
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
  const dSearch = $<HTMLInputElement>("#ext-discover-search", page);
  if (dSearch) discoverQuery = dSearch.value;
  const mSearch = $<HTMLInputElement>("#ext-mcp-search", page);
  if (mSearch) mcpDirQuery = mSearch.value;
}

export function renderExtensions(page: HTMLElement): void {
  if (page.getAttribute("aria-label") !== "Extensions") return;
  const t = canonicalTab(state.extTab);
  const old = page.querySelector<HTMLElement>("#ext-content");
  const tabChanged = old?.dataset.tab !== t;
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
      for (const attr of ["tab", "scope", "id", "slug", "sv", "i", "cat", "kind"] as const) {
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

  const unavailable = (t === "mcp" && !mcp && lastExtProjectId !== state.projectId)
    || (t === "skills" && !skillsReady && !rulesReady && lastExtProjectId !== state.projectId)
    || (t === "agents" && !skillsReady && lastExtProjectId !== state.projectId);
  const body = unavailable
    ? '<div role="status">Could not read these settings yet. <button type="button" class="btn-sec btn-sm" data-act="ext-retry">Retry</button></div>'
    : t === "discover" ? discoverHtml()
    : t === "mcp" ? mcpServersHtml()
    : t === "skills" ? skillsAndRulesHtml()
    : t === "agents" ? agentsHtml()
    : t === "plugins" ? pluginsHtml()
    : modelAccessSectionHtml();

  const mcpCount = Object.keys(mcp?.global?.mcpServers ?? {}).length + Object.keys(mcp?.project?.mcpServers ?? {}).length;
  const countFor = (id: ExtSection) =>
    id === "mcp" && mcpCount ? ` <span class="ext-count" aria-hidden="true">${mcpCount}</span>`
    : id === "skills" && (savedPlaybooks().length + rules.length) ? ` <span class="ext-count" aria-hidden="true">${savedPlaybooks().length + rules.length}</span>`
    : id === "agents" && savedCustomAgents().length ? ` <span class="ext-count" aria-hidden="true">${savedCustomAgents().length}</span>`
    : id === "plugins" && installedPluginCount() ? ` <span class="ext-count" aria-hidden="true">${installedPluginCount()}</span>`
    : "";

  const symbols: Record<ExtSection, string> = {
    discover: "search",
    mcp: "grid",
    skills: "book",
    agents: "team",
    plugins: "plug",
    access: "layers",
  };
  const section = (groupLabel: string, keys: ExtSection[]) => `<div class="sr-grp"><div class="sr-grp-label">${esc(groupLabel)}</div>${keys.map((id) => {
    const label = TABS.find(([key]) => key === id)?.[1] ?? id;
    return `<button type="button" class="sr-btn${id === t ? " on" : ""}" data-act="ext-tab" data-tab="${id}" role="tab" aria-selected="${t === id}" aria-controls="ext-content" id="ext-tab-${id}" tabindex="${t === id ? 0 : -1}">${icon(symbols[id],16)}<span>${esc(label)}</span>${countFor(id)}</button>`;
  }).join("")}</div>`;

  page.innerHTML = `<div class="settings-bar">
      <div class="settings-bar-title">
        <h1>Extensions</h1>
      </div>
      <button type="button" class="wb-btn" data-act="ext-close" aria-label="Close extensions" title="Close extensions (Esc)">${icon("x",18)}</button>
    </div>
    <div class="settings-shell ext-shell">
      <aside class="settings-rail">
        <nav class="sr-nav" role="tablist" aria-label="Extensions" aria-orientation="${window.matchMedia("(max-width:860px)").matches ? "horizontal" : "vertical"}">
          ${section("Explore", ["discover"])}${section("Library", ["mcp", "skills", "agents"])}${section("Workspace", ["plugins", "access"])}
        </nav>
      </aside>
      <div class="settings-main" id="ext-content" role="tabpanel" aria-labelledby="ext-tab-${esc(t)}" tabindex="0" data-tab="${esc(t)}">
        <div class="ext-detail${tabChanged ? " is-entering" : ""}" data-extension="${esc(t)}">${body}</div>
      </div>
    </div>`;

  const scroll = page.querySelector<HTMLElement>("#ext-content")!;
  scroll.scrollTop = st;
  const rail = page.querySelector<HTMLElement>(".sr-nav")!;
  rail.scrollLeft = railLeft;
  rail.scrollTop = railTop;
  if (scrollToRules && t === "skills") {
    scrollToRules = false;
    page.querySelector<HTMLElement>("#ext-rules-section")?.scrollIntoView({ block: "start" });
  }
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
  const [m, s, r, mem, acc] = await Promise.all([
    tryGet<any>(`/api/extensions/mcp${q({ project_id: pid })}`, null),
    tryGet<any>(`/api/extensions/skills${q({ project_id: pid })}`, null),
    tryGet<any>(`/api/extensions/rules${q({ project_id: pid })}`, null),
    pid ? tryGet<any>(`/api/extensions/memory${q({ project_id: pid })}`, null) : Promise.resolve({ content: "" }),
    tryGet<any>(`/api/extensions/access${q({ project_id: pid })}`, null),
  ]);
  if (version !== loadVersion || pid !== state.projectId || state.view !== "extensions") return;
  skillsReady = Array.isArray(s?.skills);
  rulesReady = Array.isArray(r?.rules);
  memoryReady = !!pid && typeof mem?.content === "string";
  mcp = m; skills = skillsReady ? s.skills : []; rules = rulesReady ? r.rules : []; memory = memoryReady ? mem.content : "";
  accessEntries = Array.isArray(acc?.entries) ? acc.entries : [];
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
    else if (state.view !== "extensions") {
      restoreTab = target.closest<HTMLElement>('#sidebar [data-act="open-ext"]')?.dataset.tab ?? "";
      if (target.closest('[data-act="nav"][data-view="extensions"]')) enteredViaSidebarNav = true;
    }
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
      if (enteredViaSidebarNav) {
        enteredViaSidebarNav = false;
        if (state.extTab === "inherit") state.extTab = "discover";
      }
      if (state.extTab === "inherit") cliImportOpen = true;
      if (state.extTab === "rules") scrollToRules = true;
      state.extTab = canonicalTab(state.extTab);
      if (enteredFresh) {
        mcp = null; skills = []; rules = []; memory = ""; accessEntries = [];
        skillsReady = rulesReady = memoryReady = false;
        mcpAddScope = null;
        mcpAddDrafts = { global: { name: "", target: "", desc: "" }, project: { name: "", target: "", desc: "" } };
        customFormOpen = false;
        customFormNote = "";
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
    const raw = b.dataset.tab ?? "discover";
    const next = canonicalTab(raw);
    if (raw === "inherit") cliImportOpen = true;
    if (raw === "rules") scrollToRules = true;
    if (state.extTab !== next) cancelPluginDraft();
    state.extTab = next;
    rerender();
  };
  acts["ext-discover-cat"] = (b) => {
    const c = b.dataset.cat as DiscoverCategory;
    if (DISCOVER_CATS.some(([id]) => id === c)) {
      discoverCat = c;
      rerender();
    }
  };
  acts["ext-import-custom-mcp"] = () => {
    customFormOpen = !customFormOpen;
    if (!customFormOpen) {
      customFormNote = "";
      mcpAddDrafts.global = { name: "", target: "", desc: "" };
    }
    rerender();
    if (customFormOpen) $<HTMLInputElement>("#mcp-new-name-global")?.focus({ preventScroll: true });
  };
  acts["ext-mcp-quick-cfg"] = (b) => {
    const srv = CURATED_MCP_SERVERS.find((s) => s.id === b.dataset.id);
    if (!srv) return;
    if (isCatalogToolAdded(srv.id)) {
      state.extTab = "mcp";
      rerender();
      toast(`${srv.name} is already added under MCP Servers.`);
      return;
    }
    mcpAddDrafts.global = {
      name: srv.id,
      target: srv.prefillTarget ?? "",
      desc: srv.desc,
    };
    customFormNote = `${srv.name}: ${srv.authNote}. Review the command or URL below, or use Set up in chat for guided configuration.`;
    customFormOpen = true;
    rerender();
    $<HTMLInputElement>("#mcp-new-target-global")?.focus({ preventScroll: true });
  };
  acts["ext-toggle"] = async (b) => { const on = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(on)); await saveSetting(extScope(), b.dataset.sv!, on); await load(); };

  acts["mcp-catalog-toggle"] = async (b) => {
    const tool = CURATED_MCP_SERVERS.find((t) => t.id === b.dataset.id && !!t.quickInstall);
    if (!tool || !tool.quickInstall || toolBusyId || !mcp) return;
    if (isCatalogToolAdded(tool.id)) {
      const row = document.querySelector<HTMLElement>(`[data-act="mcp-remove"][data-name="${CSS.escape(tool.id)}"]`);
      if (row) {
        row.scrollIntoView({ block: "center" });
        row.focus({ preventScroll: true });
        toast("Choose the copy to remove under MCP Servers.");
      } else {
        state.extTab = "mcp";
        rerender();
        toast(`${tool.name} is already installed under MCP Servers.`);
      }
      return;
    }
    if (mcpDrafts.global !== null) { toast("Save your pending global JSON changes first.", true); return; }
    toolBusyId = tool.id;
    rerender();
    try {
      const next = { ...(mcp.global?.mcpServers ?? {}), [tool.id]: tool.quickInstall };
      await put("/api/extensions/mcp", { scope: "global", projectId: state.projectId, mcpServers: next });
      emit("connector-config");
      toast(`Added ${tool.name} for all projects.`);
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
      customFormOpen = false;
      customFormNote = "";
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
    if (!(await confirmBox("Remove MCP server?", `Remove "${name}" from ${sc === "global" ? "all projects" : "this project"}? Other copies will stay installed.`, "Remove"))) return;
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
      mcpErr = "Enter an object with a name and configuration for each server.";
      mcpFoldOpen[sc] = true;
      rerender();
      $<HTMLTextAreaElement>(`#mcp-${sc}`)?.focus();
      return;
    }
    const projectId = state.projectId;
    const removed = Object.keys(mcp?.[sc]?.mcpServers ?? {}).filter((name) => !Object.hasOwn(parsed as object, name));
    if (removed.length && !(await confirmBox("Remove servers?", `Remove ${removed.join(", ")} from ${sc === "global" ? "all projects" : "this project"}?`, "Remove and save"))) return;
    if (projectId !== state.projectId || state.view !== "extensions") return;
    mcpErr = "";
    try {
      await put("/api/extensions/mcp", { scope: sc, projectId, mcpServers: parsed });
      mcpDrafts[sc] = null;
      emit("connector-config");
      toast(`Saved ${sc} MCP servers.`);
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
    if (!name) { toast("Give your skill a title first.", true); $<HTMLInputElement>("#skill-new-name")?.focus(); return; }
    if (!instructions) { toast("Add instructions for your skill.", true); $<HTMLTextAreaElement>("#skill-new-body")?.focus(); return; }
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
      toast(`Saved skill "${name}".`);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving skills needs the engine." : (e as Error).message, true);
    } finally {
      skillBusy = false;
      rerender();
    }
  };

  document.addEventListener("input", (ev) => {
    if (state.view !== "extensions") return;
    const t = ev.target as HTMLInputElement | HTMLTextAreaElement;
    if (t.id === "ext-discover-search") {
      discoverQuery = t.value;
      const box = document.getElementById("ext-discover-results");
      if (box) box.innerHTML = discoverResultsHtml();
    } else if (t.id === "ext-mcp-search") {
      mcpDirQuery = t.value;
      const box = document.getElementById("ext-mcp-dir-results");
      if (box) box.innerHTML = mcpDirectoryResultsHtml();
    } else if (t.id === "mcp-global") mcpDrafts.global = t.value;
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

  acts["ext-agent-preset-add"] = async (b) => {
    const slug = b.dataset.slug;
    const ag = STARTER_AGENTS.find((x) => x.slug === slug);
    if (!ag) return;
    const installed = findInstalledAgent(ag);
    const projectId = state.projectId;
    if (installed && !(await confirmBox("Remove custom agent?", `Remove "${installed.name || ag.name}" from your saved custom agents?`, "Remove"))) return;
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
        toast(`Removed "${ag.name}".`);
      } else {
        const scope: "global" | "project" = state.projectId ? "project" : "global";
        const r = await post<{ skill?: any; skills?: any[] }>("/api/extensions/skills", {
          scope,
          projectId: scope === "project" ? state.projectId : undefined,
          name: ag.name,
          description: ag.description,
          instructions: ag.instructions,
        });
        if (Array.isArray(r?.skills)) skills = r.skills;
        else await load();
        toast(`Saved custom agent "${ag.name}".`);
      }
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving custom agents needs the engine." : (e as Error).message, true);
    } finally {
      skillBusy = false;
      rerender();
    }
  };

  acts["skill-starter-toggle"] = async (b) => {
    const slug = b.dataset.slug;
    const pb = STARTER_PLAYBOOKS.find((x) => x.slug === slug);
    if (!pb) return;
    const installed = findInstalledPlaybook(pb.slug);
    const projectId = state.projectId;
    if (installed && !(await confirmBox("Remove skill?", `Remove "${installed.name || pb.name}" from your ${installed.scope === "project" ? "project" : "global"} skills?`, "Remove"))) return;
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
        toast(`Added "${pb.name}" skill.`);
      }
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving skills needs the engine." : (e as Error).message, true);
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
    if (!(await confirmBox("Remove item?", `Remove "${name}" from your ${scope === "project" ? "project" : "global"} list?`, "Remove"))) return;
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
      toast(e instanceof ApiError && e.status === 0 ? "Removing items needs the engine." : (e as Error).message, true);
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
      const existsIdx = lines.findIndex((l) => l.trim() === starter.bullet);
      let nextContent: string;
      let added: boolean;
      if (existsIdx >= 0) {
        lines.splice(existsIdx, 1);
        nextContent = lines.join("\n").replace(/\n{3,}/g, "\n\n").trimEnd() + "\n";
        added = false;
      } else {
        const base = target.content.trimEnd();
        nextContent = base ? `${base}\n${starter.bullet}\n` : `# Project Rules\n\n${starter.bullet}\n`;
        added = true;
      }
      await put("/api/extensions/rules", { projectId: state.projectId, source: target.source, content: nextContent });
      toast(added ? `Added rule to ${target.source}.` : `Removed rule from ${target.source}.`);
      await load();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving rules needs the engine." : (e as Error).message, true);
    } finally {
      ruleBusyId = null;
      rerender();
    }
  };

  acts["rule-save"] = async (b) => { const r = rules[Number(b.dataset.i)]; try { await put("/api/extensions/rules", { projectId: state.projectId, source: r.source, content: $<HTMLTextAreaElement>(`#rule-${b.dataset.i}`)!.value }); toast(`Saved ${r.source}.`); await load(); } catch (e) { toast((e as Error).message, true); } };
  acts["mem-save"] = async () => { try { await put("/api/extensions/memory", { projectId: state.projectId, content: $<HTMLTextAreaElement>("#mem")!.value }); toast("Project memory saved."); } catch (e) { toast((e as Error).message, true); } };
  void get;
}
