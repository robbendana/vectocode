import { esc, icon, $, fuzzy, lsGet, lsSet } from "../dom";
import { brandIcon } from "../brand-icons";
import { state, emit, persist, toast, activeThread, activeProject } from "../state";
import { acts } from "../actions";
import { patchThread } from "../data";
import type { BillingKind, ProviderModel, Provider } from "../types";
import { askText } from "../overlays";
import { translated as tr } from "../i18n";
import { isLockedOrchestratorModel } from "../modes";

export const EFFORTS = ["low", "medium", "high", "max"] as const;
export type EffortKey = typeof EFFORTS[number];

type RichProviderModel = ProviderModel;

export interface OrchestratorInfo {
  preset: string;
  planner: string;
  executor: string;
  effortManaged: boolean;
}

export interface ModelVariant {
  id: string;
  rawLabel: string;
  effortDisplay: string;
}

export interface ModelFamily {
  key: string;
  providerId: string;
  providerName: string;
  providerTabId: string;
  providerIconKey: string;
  billingKind: BillingKind;
  upstreamVendor?: string;
  label: string;
  shortLabel?: string;
  role: string;
  tier: "flagship" | "secondary" | "orchestrator";
  orchestrator?: OrchestratorInfo;
  hasVariants: boolean;
  variants: Partial<Record<EffortKey, ModelVariant>>;
  supportedEfforts: EffortKey[];
  defaultId: string;
}

export interface ModelProviderGroup {
  providerId: string;
  tabId: string;
  tabLabel: string;
  sectionTitle: string;
  iconKey: string;
  billingKind: BillingKind;
  flagship: ModelFamily[];
  secondary: ModelFamily[];
  orchestrators: ModelFamily[];
}

export interface ModelPickerHost {
  getEl: () => HTMLElement | null;
  positionPopover: (menu: HTMLElement, trigger?: HTMLElement | null) => void;
  closeMenus: (except?: string) => void;
  pulseControl: (node: HTMLElement | null, cls?: string) => void;
  isKeyboardActivation: (ev?: Event) => boolean;
}

let host: ModelPickerHost = {
  getEl: () => null,
  positionPopover: () => {},
  closeMenus: () => {},
  pulseControl: () => {},
  isKeyboardActivation: (ev?: Event) => !(ev instanceof MouseEvent) || ev.detail === 0,
};

export function bindModelPickerHost(next: ModelPickerHost): void {
  host = next;
}

const EFFORT_LABELS: Record<EffortKey, string> = { low: "Low", medium: "Medium", high: "High", max: "Extra High" };
const BILLING_LABELS: Record<BillingKind, string> = {
  subscription: "Subscription",
  api: "API",
  gateway: "Gateway",
  local: "Local",
};

const MODEL_PINS_KEY = "vc.model.pins.v1";
const MODEL_RECENT_KEY = "vc.model.recent.v1";

function loadPinnedModels(): string[] {
  const raw = lsGet<unknown>(MODEL_PINS_KEY, []);
  return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string" && !!x.trim()).slice(0, 24) : [];
}

function savePinnedModels(keys: string[]): void {
  lsSet(MODEL_PINS_KEY, keys.slice(0, 24));
}

function loadRecentModels(): string[] {
  const raw = lsGet<unknown>(MODEL_RECENT_KEY, []);
  return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string" && !!x.trim()).slice(0, 8) : [];
}

function recordRecentModel(key: string): void {
  if (!key.trim()) return;
  const next = [key, ...loadRecentModels().filter((k) => k !== key)].slice(0, 6);
  lsSet(MODEL_RECENT_KEY, next);
}

function togglePinnedModel(key: string): boolean {
  const cur = loadPinnedModels();
  if (cur.includes(key)) {
    savePinnedModels(cur.filter((k) => k !== key));
    return false;
  }
  savePinnedModels([key, ...cur]);
  return true;
}

function starIcon(filled: boolean): string {
  return `<svg class="i vc-star-ic" width="13" height="13" viewBox="0 0 24 24" fill="${filled ? "currentColor" : "none"}" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3.4l2.6 5.3 5.8.8-4.2 4.1 1 5.8L12 16.6 6.8 19.4l1-5.8-4.2-4.1 5.8-.8z"/></svg>`;
}

function stripProviderPrefix(id: string, providerId?: string): string {
  if (providerId && id.toLowerCase().startsWith(providerId.toLowerCase() + ":")) {
    return id.slice(providerId.length + 1);
  }
  return id.replace(/^(agy|antigravity|codex|claude|local|ollama|lmstudio|lm-studio|llamacpp|llama\.cpp|vllm|openrouter|vercel|vercel-ai-gateway|gateway|together|litellm|openai|anthropic|gemini|google|deepseek|groq|xai|mistral):/i, "");
}

function providerBrandIcon(iconKey: string, billingKind: BillingKind, size = 14): string {
  const fallback = billingKind === "local" ? "server" : billingKind === "gateway" || billingKind === "api" ? "globe" : "model";
  return brandIcon(iconKey, size, fallback);
}

function inferBillingKind(p: Pick<Provider, "id" | "kind" | "billingKind">, item?: RichProviderModel): BillingKind {
  const explicit = item?.billingKind ?? p.billingKind;
  if (explicit === "subscription" || explicit === "api" || explicit === "gateway" || explicit === "local") return explicit;
  const id = (p.id || "").toLowerCase();
  const kind = (p.kind || "").toLowerCase();
  if (kind === "cli_subscription" || ["claude", "agy", "antigravity", "codex"].includes(id)) return "subscription";
  if (kind === "gateway" || ["openrouter", "vercel", "vercel-ai-gateway", "gateway", "together", "litellm"].includes(id)) return "gateway";
  if (kind === "local" || ["local", "ollama", "lmstudio", "lm-studio", "llamacpp", "llama.cpp", "vllm", "localai"].includes(id)) return "local";
  return "api";
}

const VENDOR_META: Record<string, { label: string; iconKey: string; order: number }> = {
  anthropic: { label: "Anthropic", iconKey: "claude", order: 1 },
  openai: { label: "OpenAI", iconKey: "openai", order: 2 },
  google: { label: "Google", iconKey: "gemini", order: 3 },
  deepseek: { label: "DeepSeek", iconKey: "deepseek", order: 4 },
  xai: { label: "xAI", iconKey: "xai", order: 5 },
  mistral: { label: "Mistral", iconKey: "mistral", order: 6 },
  meta: { label: "Meta", iconKey: "model", order: 7 },
  qwen: { label: "Qwen", iconKey: "model", order: 8 },
  other: { label: "Other", iconKey: "globe", order: 99 },
};

function normalizeVendorKey(raw?: string | null): string | undefined {
  if (!raw) return undefined;
  const low = raw.trim().toLowerCase();
  if (!low) return undefined;
  if (low.includes("anthropic") || low.includes("claude")) return "anthropic";
  if (low.includes("openai") || low === "gpt") return "openai";
  if (low.includes("google") || low.includes("gemini") || low.includes("gemma")) return "google";
  if (low.includes("deepseek")) return "deepseek";
  if (low === "x-ai" || low === "xai" || low.includes("grok")) return "xai";
  if (low.includes("mistral") || low.includes("mixtral")) return "mistral";
  if (low.includes("meta") || low.includes("llama")) return "meta";
  if (low.includes("qwen")) return "qwen";
  return "other";
}

function inferUpstreamVendor(billing: BillingKind, bareId: string, rawLabel: string, explicit?: string): string | undefined {
  const fromExplicit = normalizeVendorKey(explicit);
  if (fromExplicit) return fromExplicit;
  const slashIdx = bareId.indexOf("/");
  if (slashIdx > 0) {
    return normalizeVendorKey(bareId.slice(0, slashIdx)) ?? "other";
  }
  if (billing === "gateway") {
    return normalizeVendorKey(bareId) ?? normalizeVendorKey(rawLabel) ?? "other";
  }
  return undefined;
}

function humanizeGatewayLabel(bareId: string, rawLabel: string): string {
  const trimmed = rawLabel.trim();
  const hasSlash = trimmed.includes("/") || trimmed === bareId;
  if (!hasSlash && /[A-Z]/.test(trimmed) && !/^[a-z0-9._/-]+$/.test(trimmed)) return trimmed;
  const tail = (bareId.includes("/") ? bareId.slice(bareId.indexOf("/") + 1) : bareId)
    .replace(/:free$/i, "")
    .replace(/-instruct$/i, "")
    .trim();
  const parsedClaude = parseClaudeVersion(tail);
  if (parsedClaude) return cleanAliasLabel(tail, tail);
  return tail
    .split(/[-_]+/)
    .filter(Boolean)
    .map((tok) => {
      const low = tok.toLowerCase();
      if (low === "gpt") return "GPT";
      if (low === "deepseek") return "DeepSeek";
      if (low === "r1" || low === "v3" || low === "v2") return low.toUpperCase();
      if (/^o\d$/.test(low)) return low;
      if (/^\d+(\.\d+)?[bm]$/i.test(tok)) return tok.toUpperCase();
      if (/^\d+(\.\d+)?$/.test(tok)) return tok;
      return tok.charAt(0).toUpperCase() + tok.slice(1);
    })
    .join(" ")
    .replace(/\bGPT (\d)/g, "GPT-$1")
    .replace(/\bClaude (Opus|Sonnet|Haiku|Fable) (\d) (\d)\b/g, "Claude $1 $2.$3")
    .trim() || trimmed || bareId;
}

function humanizeLocalModel(bareId: string, rawLabel: string, explicitRole?: string): { label: string; role: string } {
  const trimmed = rawLabel.trim();
  const looksRaw = trimmed === bareId || trimmed.includes(":") || /[_-]q\d/i.test(trimmed) || /^[a-z0-9._:/-]+$/.test(trimmed);
  if (!looksRaw && explicitRole?.trim()) {
    return { label: trimmed, role: explicitRole.trim() };
  }
  const source = looksRaw ? bareId : trimmed;
  const colonIdx = source.indexOf(":");
  const rawNamePart = colonIdx >= 0 ? source.slice(0, colonIdx) : source;
  const tagPart = colonIdx >= 0 ? source.slice(colonIdx + 1) : "";
  const namePart = rawNamePart.includes("/") ? rawNamePart.slice(rawNamePart.lastIndexOf("/") + 1) : rawNamePart;
  const combined = `${namePart} ${tagPart}`;
  const sizeMatch = /(?:^|[^a-z0-9])(\d+(?:\.\d+)?)\s*[bB](?:$|[^a-z0-9])/.exec(combined);
  const quantMatch = /(?:^|[^a-z0-9])(q\d+(?:_[a-z0-9]+)?|fp16|bf16|int[48])(?:$|[^a-z0-9])/i.exec(combined);
  const sizeStr = sizeMatch ? `${sizeMatch[1]}B` : "";
  const quantStr = quantMatch ? quantMatch[1].split("_")[0].toUpperCase() : "";

  const cleanBase = namePart
    .replace(/([a-z]{2,})(\d+(?:\.\d+)?)/gi, (_, w: string, n: string) => `${w} ${n}`)
    .split(/[-_/\s]+/)
    .filter((tok) => {
      const low = tok.toLowerCase();
      if (!low) return false;
      if (sizeMatch && low === `${sizeMatch[1].toLowerCase()}b`) return false;
      if (["instruct", "chat", "it", "gguf", "latest"].includes(low)) return false;
      if (/^(q\d+(?:_[a-z0-9]+)?|fp16|bf16|int[48])$/i.test(low)) return false;
      return true;
    })
    .map((tok) => {
      const low = tok.toLowerCase();
      if (low === "qwen") return "Qwen";
      if (low === "llama") return "Llama";
      if (low === "codellama") return "CodeLlama";
      if (low === "starcoder") return "StarCoder";
      if (low === "devstral") return "Devstral";
      if (low === "deepseek") return "DeepSeek";
      if (low === "mistral") return "Mistral";
      if (low === "gemma") return "Gemma";
      if (low === "phi") return "Phi";
      if (low === "r1" || low === "v3" || low === "v2" || low === "vl") return low.toUpperCase();
      if (/^\d+(\.\d+)?$/.test(tok)) return tok;
      return tok.charAt(0).toUpperCase() + tok.slice(1);
    })
    .join(" ")
    .replace(/\s+/g, " ")
    .trim();

  const label = looksRaw ? (cleanBase || trimmed || bareId) : trimmed;
  const roleParts = [sizeStr, quantStr, "Local"].filter(Boolean);
  const role = explicitRole?.trim() || roleParts.join(" · ");
  return { label, role };
}

function gatewayCuratedRank(fam: { label: string; baseId: string; upstreamVendor?: string; tier?: string }): number {
  const low = `${fam.baseId} ${fam.label}`.toLowerCase();
  if (fam.tier === "flagship") return 0;
  if (/claude[- ]?(opus|sonnet)[ -]?(5|4\.6|4\.5)/.test(low)) return 1;
  if (/gpt[- ]?(6\.3|6\.2|5|4o)|o[34]-/.test(low)) return 2;
  if (/gemini[- ]?(4|3|2\.5)[- ]?(neon|carbon|pro|flash)/.test(low)) return 3;
  if (/deepseek[- ]?(r1|v3)/.test(low)) return 4;
  if (/grok[- ]?[34]/.test(low)) return 5;
  if (/qwen.*coder|llama[- ]?3\.3|mistral[- ]?large/.test(low)) return 6;
  return 20;
}

function normalizeEffortTag(raw?: string | null): { key: EffortKey; display: string } | null {
  if (!raw) return null;
  const low = raw.trim().toLowerCase();
  if (low === "low" || low === "minimal" || low === "none") return { key: "low", display: "Low" };
  if (low === "medium" || low === "med") return { key: "medium", display: "Medium" };
  if (low === "high") return { key: "high", display: "High" };
  if (low === "xhigh" || low === "max" || low === "ultra" || low === "persistent") return { key: "max", display: "Extra High" };
  return null;
}

function normalizeSupportedEfforts(raw?: string[]): EffortKey[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<EffortKey>();
  for (const item of raw) {
    const norm = normalizeEffortTag(item);
    if (norm) seen.add(norm.key);
  }
  return EFFORTS.filter((e) => seen.has(e));
}

function parseClaudeVersion(bareId: string): { family: "opus" | "sonnet" | "fable" | "haiku"; major: number; minor: number } | null {
  const m = /^claude-(opus|sonnet|fable|haiku)-(\d+)(?:-(\d+))?(?:\[1m\])?$/i.exec(bareId.trim());
  if (!m) return null;
  const family = m[1].toLowerCase() as "opus" | "sonnet" | "fable" | "haiku";
  const major = Number.parseInt(m[2], 10);
  const minor = m[3] ? Number.parseInt(m[3], 10) : 0;
  return { family, major, minor };
}

function cleanAliasLabel(bareId: string, rawLabel: string): string {
  const bare = bareId.trim().toLowerCase();
  const stripped = rawLabel.replace(/\s*\(Claude\s+[^)]*alias\)\s*$/i, "").trim();
  if (bare === "opus" || stripped.toLowerCase() === "opus") return "Claude Opus";
  if (bare === "sonnet" || stripped.toLowerCase() === "sonnet") return "Claude Sonnet";
  if (bare === "fable" || stripped.toLowerCase() === "fable") return "Claude Fable";
  if (bare === "haiku" || stripped.toLowerCase() === "haiku") return "Claude Haiku";
  const parsedClaude = parseClaudeVersion(bare);
  if (parsedClaude && (!stripped || stripped.toLowerCase() === bare)) {
    const famCap = parsedClaude.family.charAt(0).toUpperCase() + parsedClaude.family.slice(1);
    const hasMinor = /^claude-(?:opus|sonnet|fable|haiku)-\d+-\d+/i.test(bare);
    return hasMinor ? `Claude ${famCap} ${parsedClaude.major}.${parsedClaude.minor}` : `Claude ${famCap} ${parsedClaude.major}`;
  }
  return stripped || rawLabel.trim() || bareId;
}

function detectOrchestratorInfo(item: RichProviderModel, bareId: string, rawLabel: string): OrchestratorInfo | undefined {
  if (item.orchestrator) {
    const presetRaw = item.orchestrator.preset || "Carbon";
    const preset = presetRaw.charAt(0).toUpperCase() + presetRaw.slice(1);
    return {
      preset,
      planner: item.orchestrator.planner || `Gemini 4 ${preset}`,
      executor: item.orchestrator.executor || "Gemini 4 Hydrogen",
      effortManaged: item.orchestrator.effortManaged !== false,
    };
  }
  if (item.tier !== "orchestrator" && !/orchestrator/i.test(bareId) && !/^orchestrator\b/i.test(rawLabel.trim())) {
    return undefined;
  }
  const lowId = bareId.toLowerCase();
  const labelMatch = /\(([^)]+)\)/.exec(rawLabel);
  const preset = lowId.endsWith("-neon") || /neon/i.test(labelMatch?.[1] ?? "")
    ? "Neon"
    : lowId.endsWith("-argon") || /argon/i.test(labelMatch?.[1] ?? "")
      ? "Argon"
      : labelMatch?.[1]?.trim() || "Carbon";
  return {
    preset,
    planner: `Gemini 4 ${preset}`,
    executor: "Gemini 4 Hydrogen",
    effortManaged: true,
  };
}

function inferModelRole(providerId: string, bareId: string, cleanLabel: string, explicit?: string, tier?: "flagship" | "secondary" | "orchestrator"): string {
  if (explicit && explicit.trim()) return explicit.trim();
  const low = `${bareId} ${cleanLabel}`.toLowerCase();
  if (/\bfable\b/.test(low)) return "Requires usage credits";
  if (providerId === "claude" && tier === "secondary") return "Previous generation";
  if (/\bopus\b/.test(low)) return "Most capable";
  if (/\bsonnet\b/.test(low)) return "Balanced";
  if (/\bhaiku\b/.test(low)) return "Fast";
  if (/\bneon\b|gemini-2\.5-pro|gemini 2\.5 pro/.test(low)) return "Most capable";
  if (/\bcarbon\b/.test(low)) return "Balanced";
  if (/\bhydrogen\b|gemini-2\.5-flash|gemini 2\.5 flash/.test(low)) return "Fast";
  if (providerId === "codex") {
    if (/gpt-6\.3-astra|gpt-5-codex/.test(low)) return "Most capable";
    if (/gpt-6\.2-sol/.test(low)) return "Coding & daily";
    if (/gpt-6\.1-terra/.test(low)) return "Vision & UI";
    if (/gpt-6-luna|o4-mini/.test(low)) return "Fast & light";
    if (/gpt-6\.2-astra|gpt-6\.1-sol|gpt-6-astra/.test(low)) return "Previous gen";
    if (/gpt-6-sol|gpt-5\.6-/.test(low)) return "Legacy";
  }
  return "";
}

function inferModelTier(providerId: string, bareId: string, role: string, item: RichProviderModel, orchestrator?: OrchestratorInfo): "flagship" | "secondary" | "orchestrator" {
  if (orchestrator || item.tier === "orchestrator") return "orchestrator";
  if (item.tier === "flagship" || item.tier === "secondary") return item.tier;
  if (providerId === "codex") {
    const low = bareId.toLowerCase();
    if (/previous|legacy/i.test(role) || /^(gpt-6\.2-astra|gpt-6\.1-sol|gpt-6-astra|gpt-6-sol|gpt-5\.6-)/.test(low)) {
      return "secondary";
    }
  }
  return "flagship";
}

export function parseModelVariant(id: string, rawLabel: string, providerId?: string): { baseId: string; cleanLabel: string; effort: { key: EffortKey; display: string } | null } {
  const bare = stripProviderPrefix(id, providerId);
  const idMatch = /^(.*)-(none|minimal|low|medium|med|high|xhigh|max)$/i.exec(bare);
  const labelMatch = /^(.*?)\s*\((None|Minimal|Low|Medium|Med|High|XHigh|Max)\)\s*$/i.exec(rawLabel.trim());
  const effort = normalizeEffortTag(idMatch?.[2]) ?? normalizeEffortTag(labelMatch?.[2]);
  const baseId = idMatch ? idMatch[1] : bare;
  const cleanLabel = cleanAliasLabel(baseId, (labelMatch ? labelMatch[1] : rawLabel).trim() || baseId);
  return { baseId, cleanLabel, effort };
}

function providerTabMeta(p: Pick<Provider, "id" | "name" | "kind" | "billingKind">): {
  tabId: string;
  tabLabel: string;
  sectionTitle: string;
  iconKey: string;
  billingKind: BillingKind;
  order: number;
} {
  const id = (p.id || "").toLowerCase();
  const billingKind = inferBillingKind(p);
  if (id === "agy" || id === "antigravity") return { tabId: "agy", tabLabel: "Antigravity", sectionTitle: "Antigravity", iconKey: "antigravity", billingKind, order: 1 };
  if (id === "claude") return { tabId: "claude", tabLabel: "Claude", sectionTitle: "Claude", iconKey: "claude", billingKind, order: 2 };
  if (id === "codex") return { tabId: "codex", tabLabel: "Codex", sectionTitle: "Codex", iconKey: "codex", billingKind, order: 3 };
  if (id === "anthropic") return { tabId: "anthropic", tabLabel: "Anthropic", sectionTitle: "Anthropic", iconKey: "anthropic", billingKind, order: 10 };
  if (id === "openai") return { tabId: "openai", tabLabel: "OpenAI", sectionTitle: "OpenAI", iconKey: "openai", billingKind, order: 11 };
  if (id === "gemini" || id === "google") return { tabId: id, tabLabel: "Gemini", sectionTitle: "Gemini", iconKey: "gemini", billingKind, order: 12 };
  if (id === "deepseek") return { tabId: "deepseek", tabLabel: "DeepSeek", sectionTitle: "DeepSeek", iconKey: "deepseek", billingKind, order: 13 };
  if (id === "groq") return { tabId: "groq", tabLabel: "Groq", sectionTitle: "Groq", iconKey: "groq", billingKind, order: 14 };
  if (id === "xai") return { tabId: "xai", tabLabel: "xAI", sectionTitle: "xAI", iconKey: "xai", billingKind, order: 15 };
  if (id === "mistral") return { tabId: "mistral", tabLabel: "Mistral", sectionTitle: "Mistral", iconKey: "mistral", billingKind, order: 16 };
  if (id === "openrouter") return { tabId: "openrouter", tabLabel: "OpenRouter", sectionTitle: "OpenRouter", iconKey: "openrouter", billingKind, order: 20 };
  if (id === "vercel" || id === "vercel-ai-gateway") return { tabId: "vercel", tabLabel: "Vercel", sectionTitle: "Vercel AI Gateway", iconKey: "vercel", billingKind, order: 21 };
  if (id === "together") return { tabId: "together", tabLabel: "Together", sectionTitle: "Together", iconKey: "together", billingKind, order: 22 };
  if (id === "litellm") return { tabId: "litellm", tabLabel: "LiteLLM", sectionTitle: "LiteLLM", iconKey: "litellm", billingKind, order: 23 };
  if (id === "gateway") return { tabId: "gateway", tabLabel: "Gateway", sectionTitle: p.name || "AI Gateway", iconKey: "gateway", billingKind, order: 24 };
  if (id === "ollama") return { tabId: "ollama", tabLabel: "Ollama", sectionTitle: "Ollama", iconKey: "ollama", billingKind, order: 30 };
  if (id === "lmstudio" || id === "lm-studio") return { tabId: "lmstudio", tabLabel: "LM Studio", sectionTitle: "LM Studio", iconKey: "lmstudio", billingKind, order: 31 };
  if (id === "llamacpp" || id === "llama.cpp") return { tabId: "llamacpp", tabLabel: "llama.cpp", sectionTitle: "llama.cpp", iconKey: "llamacpp", billingKind, order: 32 };
  if (id === "vllm") return { tabId: "vllm", tabLabel: "vLLM", sectionTitle: "vLLM", iconKey: "vllm", billingKind, order: 33 };
  if (id === "local") return { tabId: "local", tabLabel: "Local", sectionTitle: "Local", iconKey: "local", billingKind, order: 34 };
  const clean = (p.name || p.id).replace(/\s+CLI$/i, "").trim() || p.id;
  const order = billingKind === "local" ? 35 : billingKind === "gateway" ? 25 : 18;
  return { tabId: p.id, tabLabel: clean, sectionTitle: clean, iconKey: p.id, billingKind, order };
}

export function buildModelGroups(): ModelProviderGroup[] {
  const ranked: { order: number; group: ModelProviderGroup }[] = [];
  const activeLower = (state.model || "").trim().toLowerCase();
  const execLower = (state.executorModel || "").trim().toLowerCase();
  const pinnedSet = new Set(loadPinnedModels());
  const recentSet = new Set(loadRecentModels());

  for (const p of state.providers) {
    const entries: RichProviderModel[] = p.modelItems?.length
      ? (p.modelItems as RichProviderModel[])
      : (p.models ?? []).map((id) => ({ id, label: stripProviderPrefix(id) }));
    if (!entries.length) continue;

    const meta = providerTabMeta(p);
    const isLocal = meta.billingKind === "local";
    const isGateway = meta.billingKind === "gateway";

    // For Claude, hide redundant raw alias entries (opus/sonnet/fable/haiku) when concrete
    // versioned models exist, unless that raw alias is currently active as Planner or Executor.
    const concreteClaude = new Set<string>();
    const highestClaude = new Map<string, [number, number]>();
    if (p.id === "claude") {
      for (const item of entries) {
        const bare = stripProviderPrefix(item.id).toLowerCase();
        const cv = parseClaudeVersion(bare);
        if (cv) {
          concreteClaude.add(cv.family);
          const cur = highestClaude.get(cv.family);
          if (!cur || cv.major > cur[0] || (cv.major === cur[0] && cv.minor > cur[1])) {
            highestClaude.set(cv.family, [cv.major, cv.minor]);
          }
        }
      }
    }

    interface Bucket {
      baseId: string;
      label: string;
      role: string;
      tier: "flagship" | "secondary" | "orchestrator";
      hasExplicitTier: boolean;
      billingKind: BillingKind;
      upstreamVendor?: string;
      orchestrator?: OrchestratorInfo;
      explicitEfforts?: EffortKey[];
      items: { id: string; rawLabel: string; effort: { key: EffortKey; display: string } | null }[];
    }
    const byKey = new Map<string, Bucket>();
    const orderKeys: string[] = [];

    for (const item of entries) {
      const bare = stripProviderPrefix(item.id, p.id);
      const bareLow = bare.toLowerCase();
      if (
        p.id === "claude" &&
        concreteClaude.has(bareLow) &&
        activeLower !== bareLow &&
        activeLower !== `claude:${bareLow}` &&
        execLower !== bareLow &&
        execLower !== `claude:${bareLow}`
      ) {
        continue;
      }

      const itemBilling = inferBillingKind(p, item);
      const rawLabel = item.label || bare;
      const orch = detectOrchestratorInfo(item, bare, rawLabel);
      if (orch) {
        const key = `${p.id}::orch::${bareLow}`;
        if (!byKey.has(key)) {
          byKey.set(key, {
            baseId: bare,
            label: `Orchestrator · ${orch.preset}`,
            role: `${orch.planner} → ${orch.executor}`,
            tier: "orchestrator",
            hasExplicitTier: true,
            billingKind: itemBilling,
            orchestrator: orch,
            explicitEfforts: [],
            items: [{ id: item.id, rawLabel, effort: null }],
          });
          orderKeys.push(key);
        }
        continue;
      }

      const parsed = parseModelVariant(item.id, rawLabel, p.id);
      const key = `${p.id}::${parsed.baseId.toLowerCase()}`;
      const upstreamVendor = inferUpstreamVendor(itemBilling, parsed.baseId, parsed.cleanLabel, item.upstreamVendor);
      let displayLabel = parsed.cleanLabel;
      let effectiveRole = item.role?.trim() || "";
      if (itemBilling === "local") {
        const humanized = humanizeLocalModel(parsed.baseId, parsed.cleanLabel, effectiveRole);
        displayLabel = humanized.label;
        effectiveRole = humanized.role;
      } else if (itemBilling === "gateway") {
        displayLabel = humanizeGatewayLabel(parsed.baseId, parsed.cleanLabel);
      }

      let effectiveTier = inferModelTier(p.id, parsed.baseId, effectiveRole, item);
      if (p.id === "claude" && !item.tier) {
        const cv = parseClaudeVersion(parsed.baseId);
        const top = cv ? highestClaude.get(cv.family) : undefined;
        if (cv && top && (cv.major < top[0] || (cv.major === top[0] && cv.minor < top[1]))) {
          effectiveTier = "secondary";
        }
      }
      const role = effectiveRole || inferModelRole(p.id, parsed.baseId, displayLabel, item.role, effectiveTier);
      const tier = inferModelTier(p.id, parsed.baseId, role, { ...item, tier: item.tier ?? effectiveTier });
      const explicitEfforts = item.supportedEfforts !== undefined ? normalizeSupportedEfforts(item.supportedEfforts) : undefined;
      let bucket = byKey.get(key);
      if (!bucket) {
        bucket = {
          baseId: parsed.baseId,
          label: displayLabel,
          role,
          tier,
          hasExplicitTier: !!item.tier,
          billingKind: itemBilling,
          upstreamVendor,
          explicitEfforts,
          items: [],
        };
        byKey.set(key, bucket);
        orderKeys.push(key);
      } else {
        if (!bucket.role && role) bucket.role = role;
        if (explicitEfforts && !bucket.explicitEfforts) bucket.explicitEfforts = explicitEfforts;
        if (!bucket.upstreamVendor && upstreamVendor) bucket.upstreamVendor = upstreamVendor;
      }
      bucket.items.push({ id: item.id, rawLabel: rawLabel || displayLabel, effort: parsed.effort });
    }

    let flagship: ModelFamily[] = [];
    let secondary: ModelFamily[] = [];
    const orchestrators: ModelFamily[] = [];
    let hadExplicitSecondary = false;

    for (const key of orderKeys) {
      const bucket = byKey.get(key)!;
      const isOrch = bucket.tier === "orchestrator" && !!bucket.orchestrator;
      const hasVariants = !isOrch && bucket.items.some((x) => x.effort !== null);
      const variants: Partial<Record<EffortKey, ModelVariant>> = {};
      if (hasVariants) {
        for (const item of bucket.items) {
          if (!item.effort) continue;
          const existing = variants[item.effort.key];
          const prefer = !existing || item.id.toLowerCase().endsWith("-" + item.effort.key) || item.id.toLowerCase().endsWith("-xhigh");
          if (prefer) {
            variants[item.effort.key] = { id: item.id, rawLabel: item.rawLabel, effortDisplay: EFFORT_LABELS[item.effort.key] };
          }
        }
      }
      const supportedEfforts: EffortKey[] = isOrch
        ? []
        : hasVariants
          ? EFFORTS.filter((e) => !!variants[e])
          : bucket.explicitEfforts !== undefined
            ? bucket.explicitEfforts
            : bucket.billingKind === "local"
              ? []
              : [...EFFORTS];
      const defaultId = hasVariants
        ? (variants.high?.id ?? variants.medium?.id ?? variants.max?.id ?? variants.low?.id ?? bucket.items[0].id)
        : bucket.items[0].id;

      const family: ModelFamily = {
        key,
        providerId: p.id,
        providerName: meta.tabLabel,
        providerTabId: meta.tabId,
        providerIconKey: meta.iconKey,
        billingKind: bucket.billingKind,
        upstreamVendor: bucket.upstreamVendor,
        label: bucket.label,
        shortLabel: bucket.orchestrator?.preset,
        role: bucket.role,
        tier: bucket.tier,
        orchestrator: bucket.orchestrator,
        hasVariants,
        variants,
        supportedEfforts,
        defaultId,
      };
      if (isOrch) orchestrators.push(family);
      else if (bucket.tier === "secondary") {
        hadExplicitSecondary = true;
        secondary.push(family);
      } else {
        flagship.push(family);
      }
    }

    // For gateway aggregators (100-300+ models): curate diverse Top Picks (~7-8) up front
    // and fold the rest cleanly under "Browse by Maker · More <Provider> models".
    if (isGateway && flagship.length > 8) {
      const scored = flagship.map((fam, idx) => {
        const isCurrent = fam.defaultId.toLowerCase() === activeLower || fam.defaultId.toLowerCase() === execLower;
        const boost = isCurrent ? -100 : pinnedSet.has(fam.key) ? -50 : recentSet.has(fam.key) ? -25 : 0;
        const baseRank = gatewayCuratedRank({
          label: fam.label,
          baseId: stripProviderPrefix(fam.defaultId, p.id),
          upstreamVendor: fam.upstreamVendor,
          tier: hadExplicitSecondary ? fam.tier : undefined,
        });
        return { fam, score: boost + baseRank, idx };
      });
      scored.sort((a, b) => a.score - b.score || a.idx - b.idx);
      const topCap = 8;
      const chosen: ModelFamily[] = [];
      const chosenKeys = new Set<string>();
      const seenVendors = new Set<string>();
      // First pass: always keep active/pinned/recent and the top pick per distinct lab.
      for (const s of scored) {
        if (chosen.length >= topCap) break;
        const vendor = s.fam.upstreamVendor || "other";
        if (s.score < 0 || !seenVendors.has(vendor)) {
          chosen.push(s.fam);
          chosenKeys.add(s.fam.key);
          seenVendors.add(vendor);
        }
      }
      // Second pass: fill remaining Top Pick slots by rank.
      for (const s of scored) {
        if (chosen.length >= topCap) break;
        if (!chosenKeys.has(s.fam.key)) {
          chosen.push(s.fam);
          chosenKeys.add(s.fam.key);
        }
      }
      const overflow = flagship.filter((f) => !chosenKeys.has(f.key));
      flagship = chosen;
      secondary = [...overflow, ...secondary];
    } else if (isLocal && !hadExplicitSecondary && flagship.length > 5) {
      // Keep top 5 active/pinned/recent local models up front and fold the rest.
      const prioritized = [...flagship].sort((a, b) => {
        const rank = (f: ModelFamily) => {
          const low = f.defaultId.toLowerCase();
          if (low === activeLower || low === execLower) return 0;
          if (pinnedSet.has(f.key)) return 1;
          if (recentSet.has(f.key)) return 2;
          return 3;
        };
        return rank(a) - rank(b);
      });
      flagship = prioritized.slice(0, 5);
      secondary = prioritized.slice(5);
    } else if (meta.billingKind === "api" && !hadExplicitSecondary && flagship.length > 6) {
      const prioritized = [...flagship].sort((a, b) => {
        const rank = (f: ModelFamily) => {
          const low = f.defaultId.toLowerCase();
          if (low === activeLower || low === execLower) return 0;
          if (pinnedSet.has(f.key)) return 1;
          if (recentSet.has(f.key)) return 2;
          return 3;
        };
        return rank(a) - rank(b);
      });
      flagship = prioritized.slice(0, 6);
      secondary = prioritized.slice(6);
    }

    if (!flagship.length && !secondary.length && !orchestrators.length) continue;

    // Order Orchestrator presets consistently: Neon, Carbon, Argon, then any others.
    const orchRank = (name?: string) => ({ neon: 0, carbon: 1, argon: 2 }[(name || "").toLowerCase()] ?? 3);
    orchestrators.sort((a, b) => orchRank(a.shortLabel) - orchRank(b.shortLabel));

    ranked.push({
      order: meta.order,
      group: {
        providerId: p.id,
        tabId: meta.tabId,
        tabLabel: meta.tabLabel,
        sectionTitle: meta.sectionTitle,
        iconKey: meta.iconKey,
        billingKind: meta.billingKind,
        flagship,
        secondary,
        orchestrators,
      },
    });
  }

  ranked.sort((a, b) => a.order - b.order);
  return ranked.map((r) => r.group);
}

export function allModelFamilies(): ModelFamily[] {
  return buildModelGroups().flatMap((g) => [...g.flagship, ...g.secondary, ...g.orchestrators]);
}

export function resolveFamilyTarget(family: ModelFamily, preferred: string): { id: string; effort: EffortKey | null } {
  if (family.tier === "orchestrator") return { id: family.defaultId, effort: null };
  const desired = (EFFORTS.includes(preferred as EffortKey) ? preferred : "medium") as EffortKey;
  if (!family.hasVariants) {
    if (!family.supportedEfforts.length) return { id: family.defaultId, effort: null };
    return { id: family.defaultId, effort: family.supportedEfforts.includes(desired) ? desired : family.supportedEfforts[0] };
  }
  const order: EffortKey[] = [desired, "high", "medium", "max", "low"];
  for (const key of order) {
    const v = family.variants[key];
    if (v) return { id: v.id, effort: key };
  }
  return { id: family.defaultId, effort: family.supportedEfforts[0] ?? null };
}

export function inferProviderTabId(modelId: string, family?: ModelFamily | null): string {
  if (family) {
    if (family.billingKind === "gateway" && family.upstreamVendor) {
      return VENDOR_META[family.upstreamVendor]?.iconKey ?? family.providerIconKey;
    }
    return family.providerIconKey;
  }
  const low = (modelId || "").trim().toLowerCase();
  if (/^(agy|antigravity):|gemini/.test(low)) return "antigravity";
  if (/^codex:/.test(low)) return "codex";
  if (/^openrouter:/.test(low)) return "openrouter";
  if (/^vercel:/.test(low)) return "vercel";
  if (/^openai:|^gpt-|^o[134]-/.test(low)) return "openai";
  if (/^deepseek:/.test(low)) return "deepseek";
  if (/^groq:/.test(low)) return "groq";
  if (/^xai:/.test(low)) return "xai";
  if (/^mistral:/.test(low)) return "mistral";
  if (/^ollama:/.test(low)) return "ollama";
  if (/^lmstudio:/.test(low)) return "lmstudio";
  if (/^(local|llamacpp|vllm):/.test(low)) return "local";
  if (/^(anthropic|claude):|^claude|\b(opus|sonnet|fable|haiku)\b/.test(low)) return "claude";
  return "claude";
}

export function inferProviderFromModel(modelId: string): string {
  const info = resolveModelInfo(modelId, state.effort);
  if (info.family?.providerId) return info.family.providerId;
  const raw = (modelId || "").trim();
  const colon = raw.indexOf(":");
  if (colon > 0) {
    const prefix = raw.slice(0, colon).toLowerCase();
    return prefix === "antigravity" ? "agy" : prefix;
  }
  const low = raw.toLowerCase();
  if (/gemini/.test(low)) return "agy";
  if (/^gpt-|^o[134]-/.test(low)) return "codex";
  if (/^claude|\b(opus|sonnet|fable|haiku)\b/.test(low)) return "claude";
  return "claude";
}

export function shortModelName(name: string): string {
  return name.replace(/^Claude\s+/i, "").trim() || name;
}

export function shortEffortName(label: string): string {
  if (label === "Extra High") return "XHigh";
  if (label === "Medium") return "Med";
  return label;
}

export function resolveModelInfo(modelId: string, effortPref: string): {
  family: ModelFamily | null;
  effectiveEffort: EffortKey | null;
  displayName: string;
  effortDisplay: string;
  providerTabId: string;
} {
  const families = allModelFamilies();
  const idLower = (modelId || "").toLowerCase();
  for (const fam of families) {
    if (fam.hasVariants) {
      for (const e of EFFORTS) {
        const v = fam.variants[e];
        if (v && v.id.toLowerCase() === idLower) {
          return {
            family: fam,
            effectiveEffort: e,
            displayName: fam.label,
            effortDisplay: EFFORT_LABELS[e],
            providerTabId: inferProviderTabId(v.id, fam),
          };
        }
      }
    }
    if (fam.defaultId.toLowerCase() === idLower) {
      const eff = fam.supportedEfforts.length
        ? ((fam.supportedEfforts.includes(effortPref as EffortKey) ? effortPref : fam.supportedEfforts[0]) as EffortKey)
        : null;
      return {
        family: fam,
        effectiveEffort: eff,
        displayName: fam.label,
        effortDisplay: eff ? EFFORT_LABELS[eff] : "",
        providerTabId: inferProviderTabId(fam.defaultId, fam),
      };
    }
  }
  if (idLower && !idLower.includes(":")) {
    for (const fam of families) {
      if (stripProviderPrefix(fam.defaultId, fam.providerId).toLowerCase() === idLower) {
        const eff = fam.supportedEfforts.length
          ? ((fam.supportedEfforts.includes(effortPref as EffortKey) ? effortPref : fam.supportedEfforts[0]) as EffortKey)
          : null;
        return {
          family: fam,
          effectiveEffort: eff,
          displayName: fam.label,
          effortDisplay: eff ? EFFORT_LABELS[eff] : "",
          providerTabId: inferProviderTabId(fam.defaultId, fam),
        };
      }
    }
  }
  const rawId = modelId || "";
  const bare = stripProviderPrefix(rawId);
  const orch = detectOrchestratorInfo({ id: rawId, label: modelDisplayLabel(rawId) }, bare, modelDisplayLabel(rawId));
  if (orch) {
    return {
      family: null,
      effectiveEffort: null,
      displayName: `Orchestrator · ${orch.preset}`,
      effortDisplay: "",
      providerTabId: "agy",
    };
  }
  const parsed = parseModelVariant(rawId, modelDisplayLabel(rawId));
  const fallbackEff = parsed.effort?.key ?? (EFFORTS.includes(effortPref as EffortKey) ? (effortPref as EffortKey) : "medium");
  return {
    family: null,
    effectiveEffort: fallbackEff,
    displayName: parsed.cleanLabel,
    effortDisplay: EFFORT_LABELS[fallbackEff],
    providerTabId: inferProviderTabId(rawId, null),
  };
}

export function activeModelInfo() {
  return resolveModelInfo(state.model, state.effort);
}

export function executorModelInfo() {
  if (!state.executorModel || isLockedOrchestratorModel(state.model) || isLockedOrchestratorModel(state.executorModel)) return null;
  return resolveModelInfo(state.executorModel, state.executorEffort || state.effort);
}

export function isLockedPresetActive(): boolean {
  const active = activeModelInfo();
  return active.family?.tier === "orchestrator" || isLockedOrchestratorModel(state.model);
}

export function defaultExecutorSelection(): { id: string; effort: EffortKey } {
  const active = activeModelInfo();
  const candidates = allModelFamilies().filter((f) => f.tier !== "orchestrator");
  const preferred =
    candidates.find((f) => f.key !== active.family?.key && /fast|coding|balanced/i.test(f.role)) ??
    candidates.find((f) => f.key !== active.family?.key) ??
    candidates[0];
  if (preferred) {
    const target = resolveFamilyTarget(preferred, "medium");
    return { id: target.id, effort: target.effort ?? "medium" };
  }
  return { id: state.model, effort: (EFFORTS.includes(state.effort as EffortKey) ? state.effort : "medium") as EffortKey };
}

export function modelDisplayLabel(id: string): string {
  for (const p of state.providers) {
    const found = p.modelItems?.find((m) => m.id === id);
    if (found?.label) return cleanAliasLabel(stripProviderPrefix(id), found.label);
  }
  const bare = stripProviderPrefix(id);
  return cleanAliasLabel(bare, bare);
}

export function latestFlagshipModelsSummary(): string {
  const groups = buildModelGroups();
  const lines: string[] = [];
  for (const g of groups) {
    const picks = g.flagship
      .filter((f) => f.tier === "flagship" && !/\bfable\b/i.test(`${f.label} ${f.defaultId}`))
      .slice(0, 4)
      .map((f) => (f.billingKind === "local" && f.role ? `${f.label} (${f.role})` : f.label));
    if (picks.length) {
      lines.push(`- ${g.sectionTitle} (${BILLING_LABELS[g.billingKind]}): ${picks.join(", ")}`);
    }
  }
  return lines.length ? lines.join("\n") : "- Use the currently active model.";
}

export function activeModelSetupSummary(): { projectLine: string; setupLine: string; lockedPreset: boolean; isPaired: boolean } {
  const proj = activeProject();
  const projectLine = proj ? `${proj.name} (branch/worktree: ${state.worktree || "main"})` : "No project selected yet";
  const planner = activeModelInfo();
  const exec = executorModelInfo();
  const lockedPreset = isLockedPresetActive();
  const plannerText = planner.effortDisplay ? `${planner.displayName} (${planner.effortDisplay})` : planner.displayName;
  if (lockedPreset) {
    return {
      projectLine,
      setupLine: `Locked Antigravity Orchestrator preset — ${planner.displayName} (manages its own internal Planner -> Executor pair)`,
      lockedPreset: true,
      isPaired: false,
    };
  }
  if (exec) {
    const execText = exec.effortDisplay ? `${exec.displayName} (${exec.effortDisplay})` : exec.displayName;
    return {
      projectLine,
      setupLine: `Paired Planner + Executor — Planner: ${plannerText}; Executor: ${execText}`,
      lockedPreset: false,
      isPaired: true,
    };
  }
  return {
    projectLine,
    setupLine: `Single model — ${plannerText}`,
    lockedPreset: false,
    isPaired: false,
  };
}

let modelProviderTab = "all";
let modelPickerTarget: "planner" | "executor" = "planner";
let modelSearchQuery = "";
let compactEffortOpen = false;
let lastModelMenuHtml = "";
let lastModelShellSig = "";
let lastModelListHtml = "";

export function clearModelExecutorOnLocked(): void {
  state.executorModel = "";
  state.executorEffort = "";
  modelPickerTarget = "planner";
}

export function renderModelButton(root: HTMLElement): void {
  const activeModel = activeModelInfo();
  const execModel = executorModelInfo();
  const modelButton = $("#model-btn", root)!;
  if (execModel) {
    const pDetail = activeModel.effortDisplay ? `${activeModel.displayName} (${activeModel.effortDisplay})` : activeModel.displayName;
    const eDetail = execModel.effortDisplay ? `${execModel.displayName} (${execModel.effortDisplay})` : execModel.displayName;
    modelButton.title = `Planner: ${pDetail} → Executor: ${eDetail}`;
    modelButton.innerHTML = `${icon("model", 16, "compact-glyph")}<span class="ell vc-model-pair-lbl" id="selected-model">${brandIcon(activeModel.providerTabId, 13, "model")}<span class="vc-mp-name">${esc(shortModelName(activeModel.displayName))}</span><span class="vc-mp-arrow" aria-hidden="true">→</span>${brandIcon(execModel.providerTabId, 13, "model")}<span class="vc-mp-name">${esc(shortModelName(execModel.displayName))}</span></span> ${icon("chev", 10, "car")}`;
  } else {
    const btnText = activeModel.effortDisplay ? `${activeModel.displayName} · ${activeModel.effortDisplay}` : activeModel.displayName;
    modelButton.title = tr("Choose AI model and effort") + " · " + btnText + (state.model === activeModel.displayName ? "" : " · " + state.model);
    modelButton.innerHTML = `${icon("model", 16, "compact-glyph")}<span class="ell" id="selected-model" style="max-width:220px" title="${esc(state.model)}">${esc(btnText)}</span> ${icon("chev", 10, "car")}`;
  }
}

export function focusModelMenuOnOpen(menu: HTMLElement, viaKeyboard: boolean): void {
  syncTabScrollFades(menu);
  requestAnimationFrame(() => syncTabScrollFades(menu));
  const curRow = menu.querySelector<HTMLButtonElement>(".vc-model-list button.cur:not(:disabled)");
  if (viaKeyboard) {
    (curRow ?? menu.querySelector<HTMLButtonElement>(".vc-model-list button.vc-model-row:not(:disabled)") ?? menu.querySelector<HTMLButtonElement>("button:not(:disabled)"))?.focus({ preventScroll: true });
  }
  curRow?.scrollIntoView({ block: "center" });
}

export function handleModelMenuKeydown(menu: HTMLElement, e: KeyboardEvent): boolean {
  if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
    const strip = (e.target as HTMLElement).closest<HTMLElement>(".vc-model-tabs, .vc-effort-seg, .vc-pair-roles, .vc-model-item");
    if (strip) {
      const btns = Array.from(strip.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
      const idx = btns.findIndex((b) => b === document.activeElement);
      if (idx >= 0 && btns.length > 1) {
        e.preventDefault();
        btns[(idx + (e.key === "ArrowRight" ? 1 : -1) + btns.length) % btns.length].focus();
        return true;
      }
    }
  }
  if (e.key === "ArrowUp" && (document.activeElement as HTMLElement)?.closest(".vc-model-list")) {
    const listBtns = Array.from(menu.querySelectorAll<HTMLButtonElement>(".vc-model-list button:not(:disabled):not(.vc-pin-btn)"));
    if (listBtns[0] === document.activeElement) {
      const search = $<HTMLInputElement>("#vc-model-search", menu);
      if (search) { e.preventDefault(); search.focus(); return true; }
    }
  }
  return false;
}

export function resetModelPickerOnOpen(): void {
  modelProviderTab = "all";
  modelPickerTarget = "planner";
  modelSearchQuery = "";
  compactEffortOpen = false;
  updateModelMenu(true, true);
}

export function onModelMenuClosed(): void {
  compactEffortOpen = false;
}

export function handleModelMenuCompactChange(menu: HTMLElement, isCompact: boolean): void {
  const wasCompact = menu.dataset.compact === "true";
  if (isCompact) menu.dataset.compact = "true";
  else {
    delete menu.dataset.compact;
    compactEffortOpen = false;
  }
  if (wasCompact !== isCompact) {
    syncEffortHeaderInPlace(menu);
  }
}

function isModelMenuCompact(maxH?: number): boolean {
  const root = host.getEl();
  const menu = root ? $("#menu-model", root) : null;
  if (menu?.dataset.compact === "true") return true;
  if (maxH !== undefined && maxH < 380) return true;
  return window.innerHeight < 520;
}

export function syncEffortHeaderInPlace(menu: HTMLElement): void {
  const head = $("#vc-effort-head", menu);
  if (!head) return;
  const cur = activeTargetInfo();
  const isPaired = !!executorModelInfo() && !isLockedPresetActive();
  const roleLabel = isPaired
    ? (cur.role === "executor" ? "Executor thinking effort" : "Planner thinking effort")
    : "Thinking effort";
  head.innerHTML = effortHeaderHtml(cur.info.family, cur.info.effectiveEffort, false, roleLabel, cur.rawId, menu.dataset.compact === "true");
}

export function syncTabScrollFades(menu?: HTMLElement | null): void {
  const root = host.getEl();
  const target = menu ?? (root ? $("#menu-model", root) : null);
  if (!target) return;
  const tabs = target.querySelector<HTMLElement>(".vc-model-tabs");
  const wrap = tabs?.parentElement;
  if (!tabs || !wrap || !wrap.classList.contains("vc-model-tabs-wrap")) return;
  const overflow = tabs.scrollWidth - tabs.clientWidth > 2;
  wrap.classList.toggle("has-scroll-l", overflow && tabs.scrollLeft > 2);
  wrap.classList.toggle("has-scroll-r", overflow && tabs.scrollLeft + tabs.clientWidth < tabs.scrollWidth - 2);
}

function activeTargetInfo() {
  const exec = executorModelInfo();
  if (exec && modelPickerTarget === "executor") {
    return { role: "executor" as const, info: exec, rawId: state.executorModel, effortPref: state.executorEffort || state.effort };
  }
  return { role: "planner" as const, info: activeModelInfo(), rawId: state.model, effortPref: state.effort };
}

function effortHeaderHtml(
  targetFamily: ModelFamily | null,
  effectiveEffort: EffortKey | null,
  previewing = false,
  roleLabel = "Thinking effort",
  rawModelId = state.model,
  compact = isModelMenuCompact()
): string {
  const isOrch = targetFamily?.tier === "orchestrator" || (!targetFamily && isLockedOrchestratorModel(rawModelId));
  const supported = isOrch ? [] : targetFamily ? targetFamily.supportedEfforts : [...EFFORTS];
  if (!isOrch && !supported.length) {
    const flatTip = previewing && targetFamily
      ? `${targetFamily.label} · Thinking effort handled by model`
      : "Thinking effort handled by model";
    return `<div class="vc-effort-top vc-effort-flat">
      <span class="vc-effort-title">${esc(roleLabel)}</span>
      <span class="vc-effort-note" title="${esc(flatTip)}">Thinking effort handled by model</span>
    </div>`;
  }
  if (compact && isOrch) {
    return `<div class="vc-effort-top vc-effort-flat">
      <span class="vc-effort-title">${esc(roleLabel)}</span>
      <span class="vc-effort-note" title="Planner & executor effort is managed in Antigravity CLI (/model)">Managed by agy /model</span>
    </div>`;
  }
  const segHtml = `<div class="seg vc-effort-seg" role="group" aria-label="${esc(roleLabel)}">${EFFORTS.map((e) => {
    const allowed = supported.includes(e);
    const active = allowed && e === effectiveEffort;
    return `<button type="button" class="${active ? "on" : ""}" aria-pressed="${active}" data-act="pick-effort" data-id="${e}" ${allowed ? "" : "disabled"}>${esc(EFFORT_LABELS[e])}</button>`;
  }).join("")}</div>`;
  if (compact) {
    const activeEffortLabel = effectiveEffort ? EFFORT_LABELS[effectiveEffort] : EFFORT_LABELS[supported[0] ?? "medium"];
    const shortTitle = roleLabel === "Thinking effort" ? "Thinking" : roleLabel.replace(/\s+thinking effort$/i, " thinking");
    return `<button type="button" class="vc-effort-compact-toggle" data-act="toggle-compact-effort" aria-expanded="${compactEffortOpen}">
        <span class="vc-effort-title">${esc(shortTitle)}: <strong class="vc-effort-val">${esc(activeEffortLabel)}</strong></span>
        <span class="vc-effort-toggle-r">
          ${previewing && targetFamily ? `<span class="vc-effort-note">${esc(targetFamily.label)}</span>` : ""}
          ${icon("chev", 11, compactEffortOpen ? "vc-effort-chev open" : "vc-effort-chev")}
        </span>
      </button>${compactEffortOpen ? segHtml : ""}`;
  }
  const note = isOrch
    ? "Managed by agy /model"
    : previewing && targetFamily
      ? targetFamily.label
      : targetFamily?.hasVariants
        ? "Synced to model"
        : "Applies to next turn";
  return `<div class="vc-effort-top">
      <span class="vc-effort-title">${esc(roleLabel)}</span>
      <span class="vc-effort-note" title="${esc(isOrch ? "Planner & executor effort is managed in Antigravity CLI (/model)" : note)}">${esc(note)}</span>
    </div>
    ${segHtml}`;
}

function modelRowHtml(
  fam: ModelFamily,
  targetInfo: ReturnType<typeof resolveModelInfo>,
  effortPref: string,
  pinnedSet: Set<string>,
  opts: { showBrand?: boolean; showVia?: boolean; showBilling?: boolean } = {}
): string {
  const isCur = targetInfo.family?.key === fam.key;
  const isPinned = pinnedSet.has(fam.key);
  const target = resolveFamilyTarget(fam, targetInfo.effectiveEffort ?? effortPref);
  const brandKey = fam.billingKind === "gateway" && fam.upstreamVendor
    ? (VENDOR_META[fam.upstreamVendor]?.iconKey ?? fam.providerIconKey)
    : fam.providerIconKey;
  const brandHtml = opts.showBrand
    ? `<span class="vc-row-brand">${providerBrandIcon(brandKey, fam.billingKind, 14)}</span>`
    : "";
  let caption = fam.role;
  if (opts.showVia && fam.billingKind === "gateway") {
    caption = `via ${fam.providerName}`;
  } else if (opts.showBilling) {
    const tag = BILLING_LABELS[fam.billingKind];
    if (fam.billingKind === "gateway") {
      caption = `via ${fam.providerName}`;
    } else if (!caption.toLowerCase().includes(tag.toLowerCase())) {
      caption = `${fam.providerName} · ${tag}`;
    }
  }
  const titleText = [fam.label, fam.role, fam.billingKind === "gateway" ? `via ${fam.providerName}` : ""].filter(Boolean).join(" · ");
  return `<div class="vc-model-item ${isCur ? "cur" : ""} ${isPinned ? "pinned" : ""}">
    <button type="button" class="mi vc-model-row ${isCur ? "cur" : ""}" data-act="pick-model" data-id="${esc(target.id)}" data-family="${esc(fam.key)}" title="${esc(titleText)}">
      ${brandHtml}
      <span class="nm">${esc(fam.label)}</span>
      ${caption ? `<span class="vc-model-role">${esc(caption)}</span>` : ""}
      ${isCur ? icon("check", 14, "vc-mi-check") : ""}
    </button>
    <button type="button" class="vc-pin-btn ${isPinned ? "on" : ""}" data-act="toggle-model-pin" data-family="${esc(fam.key)}" aria-pressed="${isPinned}" aria-label="${esc(isPinned ? `Unpin ${fam.label}` : `Pin ${fam.label}`)}" title="${esc(isPinned ? "Unpin model" : "Pin model")}">
      ${starIcon(isPinned)}
    </button>
  </div>`;
}

function orchestratorSectionHtml(presets: ModelFamily[], active: ReturnType<typeof resolveModelInfo>): string {
  if (!presets.length) return "";
  const rows = presets.map((fam) => {
    const isCur = active.family?.key === fam.key;
    const presetName = fam.shortLabel || fam.label;
    const pair = fam.orchestrator ? `${fam.orchestrator.planner} → ${fam.orchestrator.executor}` : fam.role;
    return `<button type="button" class="mi vc-orch-row ${isCur ? "cur" : ""}" data-act="pick-model" data-id="${esc(fam.defaultId)}" data-family="${esc(fam.key)}" title="${esc(`${fam.label} · ${pair}`)}">
      <span class="vc-mi-stack">
        <span class="nm">${esc(presetName)}</span>
        <span class="vc-orch-pair">${esc(pair)}</span>
      </span>
      ${isCur ? icon("check", 14, "vc-mi-check") : ""}
    </button>`;
  }).join("");
  return `<div class="vc-orch-block">
    <div class="vc-orch-head">
      <span class="vc-orch-head-l">${icon("orchestrate", 13)}<span>Orchestrator</span></span>
      <span class="vc-orch-head-r">Planner → Executor</span>
    </div>
    <div class="vc-orch-rows">${rows}</div>
    <div class="vc-orch-note">Effort and custom pairs are configured in Antigravity CLI (<span class="vc-mono">/model</span>).</div>
  </div>`;
}

function shouldShowModelSearch(visibleGroups: ModelProviderGroup[]): boolean {
  if (modelSearchQuery.trim()) return true;
  const totalCount = visibleGroups.reduce((sum, g) => sum + g.flagship.length + g.secondary.length + g.orchestrators.length, 0);
  if (modelProviderTab === "all") return totalCount > 12;
  return visibleGroups.some((g) => g.billingKind === "gateway") || totalCount > 10;
}

function gatewayBrowseByMakerHtml(
  g: ModelProviderGroup,
  currentTarget: ReturnType<typeof resolveModelInfo>,
  currentEffortPref: string,
  pinnedSet: Set<string>
): string {
  const byVendor = new Map<string, ModelFamily[]>();
  for (const fam of g.secondary) {
    const vk = fam.upstreamVendor && VENDOR_META[fam.upstreamVendor] ? fam.upstreamVendor : "other";
    const arr = byVendor.get(vk);
    if (arr) arr.push(fam);
    else byVendor.set(vk, [fam]);
  }
  const orderedKeys = Array.from(byVendor.keys()).sort((a, b) => (VENDOR_META[a]?.order ?? 99) - (VENDOR_META[b]?.order ?? 99));
  const makerSections = orderedKeys.map((vk) => {
    const vm = VENDOR_META[vk] ?? VENDOR_META.other;
    const items = byVendor.get(vk)!;
    return `<div class="vc-maker-group" data-maker="${esc(vk)}">
      <div class="vc-maker-head">
        ${providerBrandIcon(vm.iconKey, "api", 13)}
        <span>${esc(vm.label)}</span>
        <span class="vc-maker-cnt">${items.length}</span>
      </div>
      ${items.map((fam) => modelRowHtml(fam, currentTarget, currentEffortPref, pinnedSet, { showBrand: false, showVia: false })).join("")}
    </div>`;
  }).join("");
  const hasActiveSecondary = g.secondary.some((fam) => currentTarget.family?.key === fam.key);
  return `<details class="vc-model-more" data-more-group="${esc(g.providerId)}" ${hasActiveSecondary ? "open" : ""}>
    <summary class="vc-model-more-sum">
      ${icon("chevr", 13, "vc-more-chev")}
      <span>Browse by Maker · More ${esc(g.tabLabel)} models</span>
      <span class="vc-model-more-cnt">${g.secondary.length}</span>
    </summary>
    <div class="vc-model-more-list vc-maker-list">${makerSections}</div>
  </details>`;
}

interface ModelMenuParts {
  shellSig: string;
  listHtml: string;
  fullHtml: string;
  hasSearch: boolean;
}

function buildModelMenuParts(): ModelMenuParts {
  const groups = buildModelGroups();
  const planner = activeModelInfo();
  const exec = executorModelInfo();
  const locked = isLockedPresetActive();
  const isPaired = !!exec && !locked;
  if (!isPaired) modelPickerTarget = "planner";
  const editingRole: "planner" | "executor" = isPaired ? modelPickerTarget : "planner";
  const currentTarget = editingRole === "executor" ? exec! : planner;
  const currentRawId = editingRole === "executor" ? state.executorModel : state.model;
  const currentEffortPref = editingRole === "executor" ? (state.executorEffort || state.effort) : state.effort;

  // When choosing an Executor, exclude locked Antigravity Orchestrator presets.
  const filteredGroups = groups
    .map((g) => editingRole === "executor" ? { ...g, orchestrators: [] } : g)
    .filter((g) => g.flagship.length || g.secondary.length || g.orchestrators.length);

  if (modelProviderTab !== "all" && !filteredGroups.some((g) => g.tabId === modelProviderTab)) {
    modelProviderTab = "all";
  }
  const knownIds = new Set(state.providers.flatMap((p) => p.models ?? []));
  for (const p of state.providers) for (const m of p.modelItems ?? []) knownIds.add(m.id);

  const pairHeaderHtml = isPaired
    ? `<div class="vc-pair-panel">
        <div class="vc-pair-head">
          <span class="vc-pair-head-l">${icon("orchestrate", 13)}<span>Planner + Executor</span></span>
          <div class="vc-pair-head-r">
            <button type="button" class="vc-pair-toggle on" role="switch" aria-checked="true" data-act="toggle-executor-pair" title="Switch back to single model">
              <span>Paired</span><span class="vc-sw-track" aria-hidden="true"></span>
            </button>
          </div>
        </div>
        <div class="vc-pair-roles" role="tablist" aria-label="Choose role to configure">
          <button type="button" role="tab" class="vc-pair-role ${editingRole === "planner" ? "on" : ""}" aria-selected="${editingRole === "planner"}" data-act="pick-pair-role" data-role="planner" title="${esc(`Planner: ${planner.displayName}${planner.effortDisplay ? ` · ${planner.effortDisplay}` : ""}`)}">
            <span class="vc-pair-role-k">Planner</span>
            <span class="vc-pair-role-v">${brandIcon(planner.providerTabId, 13, "model")}<span class="vc-pair-role-nm">${esc(shortModelName(planner.displayName))}${planner.effortDisplay ? ` · ${esc(shortEffortName(planner.effortDisplay))}` : ""}</span></span>
          </button>
          <button type="button" role="tab" class="vc-pair-role ${editingRole === "executor" ? "on" : ""}" aria-selected="${editingRole === "executor"}" data-act="pick-pair-role" data-role="executor" title="${esc(`Executor: ${exec!.displayName}${exec!.effortDisplay ? ` · ${exec!.effortDisplay}` : ""}`)}">
            <span class="vc-pair-role-k">Executor</span>
            <span class="vc-pair-role-v">${brandIcon(exec!.providerTabId, 13, "model")}<span class="vc-pair-role-nm">${esc(shortModelName(exec!.displayName))}${exec!.effortDisplay ? ` · ${esc(shortEffortName(exec!.effortDisplay))}` : ""}</span></span>
          </button>
        </div>
      </div>`
    : "";

  const tabsHtml = filteredGroups.length > 0
    ? `<div class="vc-model-tabs-wrap">
        <div class="vc-model-tabs" role="tablist" aria-label="Model providers">
          <button type="button" role="tab" class="vc-model-tab ${modelProviderTab === "all" ? "on" : ""}" aria-selected="${modelProviderTab === "all"}" data-act="pick-model-tab" data-provider="all"><span>All</span></button>
          ${filteredGroups.map((g) => {
            const on = modelProviderTab === g.tabId;
            return `<button type="button" role="tab" class="vc-model-tab ${on ? "on" : ""}" aria-selected="${on}" data-act="pick-model-tab" data-provider="${esc(g.tabId)}" title="${esc(`${g.sectionTitle} · ${BILLING_LABELS[g.billingKind]}`)}">${providerBrandIcon(g.iconKey, g.billingKind, 14)}<span>${esc(g.tabLabel)}</span></button>`;
          }).join("")}
        </div>
      </div>`
    : "";

  const visibleGroups = modelProviderTab === "all" ? filteredGroups : filteredGroups.filter((g) => g.tabId === modelProviderTab);
  const hasSearch = shouldShowModelSearch(visibleGroups);
  const searchPlaceholder = modelProviderTab === "all" || visibleGroups.length !== 1
    ? "Search models…"
    : `Search ${visibleGroups[0].tabLabel} models…`;
  const searchHtml = hasSearch
    ? `<div class="vc-model-search-wrap">
        <div class="vc-model-search">
          ${icon("search", 13)}
          <input type="search" id="vc-model-search" value="${esc(modelSearchQuery)}" placeholder="${esc(searchPlaceholder)}" aria-label="Search models" autocomplete="off" spellcheck="false">
          <button type="button" class="vc-search-clear" data-act="clear-model-search" aria-label="Clear model search" ${modelSearchQuery ? "" : "hidden"}>${icon("x", 12)}</button>
        </div>
      </div>`
    : "";

  const pinnedKeys = loadPinnedModels();
  const recentKeys = loadRecentModels();
  const pinnedSet = new Set(pinnedKeys);
  const qv = modelSearchQuery.trim();
  const totalVisibleModels = visibleGroups.reduce((sum, g) => sum + g.flagship.length + g.secondary.length + g.orchestrators.length, 0);

  let list = "";
  if (qv) {
    const allVisible = visibleGroups.flatMap((g) => [...g.flagship, ...g.secondary, ...g.orchestrators]);
    const scored: { fam: ModelFamily; score: number }[] = [];
    const seenKeys = new Set<string>();
    for (const fam of allVisible) {
      if (seenKeys.has(fam.key)) continue;
      seenKeys.add(fam.key);
      const bareId = stripProviderPrefix(fam.defaultId, fam.providerId);
      const vendorLabel = fam.upstreamVendor ? (VENDOR_META[fam.upstreamVendor]?.label ?? fam.upstreamVendor) : "";
      const best = Math.max(
        fuzzy(qv, fam.label) * 1.25,
        fuzzy(qv, bareId) * 1.05,
        fuzzy(qv, `${vendorLabel} ${fam.label}`.trim()) * 1.1,
        fuzzy(qv, `${fam.providerName} ${fam.label}`) * 0.9,
        fuzzy(qv, fam.role) * 0.65,
        fuzzy(qv, BILLING_LABELS[fam.billingKind]) * 0.5
      );
      if (best >= 0) {
        const tieBoost = (currentTarget.family?.key === fam.key ? 0.5 : 0) + (pinnedSet.has(fam.key) ? 0.25 : 0);
        scored.push({ fam, score: best + tieBoost });
      }
    }
    scored.sort((a, b) => b.score - a.score || a.fam.label.localeCompare(b.fam.label));
    const shown = scored.slice(0, 60);
    if (shown.length) {
      list += `<div class="mh vc-search-meta">${shown.length} ${shown.length === 1 ? "match" : "matches"}${scored.length > shown.length ? ` of ${scored.length}` : ""}</div>`;
      for (const { fam } of shown) {
        list += modelRowHtml(fam, currentTarget, currentEffortPref, pinnedSet, {
          showBrand: true,
          showVia: fam.billingKind === "gateway",
          showBilling: modelProviderTab === "all",
        });
      }
    } else {
      list = `<div class="empty">No matching models. Try a shorter name or switch provider tabs.</div>`;
    }
  } else {
    if (modelProviderTab === "all" && currentRawId && !currentTarget.family && !knownIds.has(currentRawId)) {
      list += `<div class="mh">Current</div><button type="button" class="mi vc-model-row cur" data-act="pick-model" data-id="${esc(currentRawId)}"><span class="nm">${esc(currentTarget.displayName)}</span>${icon("check", 14, "vc-mi-check")}</button>`;
    }

    // Surface Pinned & Recent at the top of All and large/gateway catalogs.
    // On non-gateway single tabs (e.g. Ollama), avoid echoing row #1 twice unless pinned or from overflow.
    const isAllOrGateway = modelProviderTab === "all" || visibleGroups.some((g) => g.billingKind === "gateway");
    const showPinnedSection = isAllOrGateway || totalVisibleModels > 10;
    if (showPinnedSection && (pinnedKeys.length || recentKeys.length)) {
      const famByKey = new Map<string, ModelFamily>();
      const flagshipKeys = new Set<string>();
      for (const g of visibleGroups) {
        for (const fam of g.flagship) {
          famByKey.set(fam.key, fam);
          flagshipKeys.add(fam.key);
        }
        for (const fam of g.secondary) famByKey.set(fam.key, fam);
      }
      const quickList: ModelFamily[] = [];
      const quickSeen = new Set<string>();
      for (const k of pinnedKeys) {
        if (quickList.length >= 6) break;
        const fam = famByKey.get(k);
        if (fam && !quickSeen.has(fam.key)) {
          quickList.push(fam);
          quickSeen.add(fam.key);
        }
      }
      let addedRecent = 0;
      for (const k of recentKeys) {
        if (quickList.length >= 6 || addedRecent >= 3) break;
        const fam = famByKey.get(k);
        if (fam && !quickSeen.has(fam.key) && (isAllOrGateway || !flagshipKeys.has(fam.key))) {
          quickList.push(fam);
          quickSeen.add(fam.key);
          addedRecent++;
        }
      }
      if (quickList.length) {
        if (list) list += `<hr class="vc-menu-sep">`;
        list += `<div class="mh vc-section-head"><span>Pinned &amp; Recent</span></div>`;
        for (const fam of quickList) {
          list += modelRowHtml(fam, currentTarget, currentEffortPref, pinnedSet, {
            showBrand: true,
            showVia: fam.billingKind === "gateway",
            showBilling: modelProviderTab === "all",
          });
        }
      }
    }

    for (let idx = 0; idx < visibleGroups.length; idx++) {
      const g = visibleGroups[idx];
      if (idx > 0 || list) list += `<hr class="vc-menu-sep">`;
      const isSingleTab = modelProviderTab !== "all";
      list += `<div class="mh vc-model-group-head${isSingleTab ? " vc-tab-meta-bar" : ""}">${providerBrandIcon(g.iconKey, g.billingKind, 14)}<span class="vc-group-name">${esc(g.sectionTitle)}</span><span class="vc-billing-tag" data-billing="${esc(g.billingKind)}">${esc(BILLING_LABELS[g.billingKind])}</span></div>`;
      const isGateway = g.billingKind === "gateway";
      if (isGateway && g.secondary.length) {
        list += `<div class="mh vc-sub-head">Top Picks</div>`;
      }
      for (const fam of g.flagship) {
        list += modelRowHtml(fam, currentTarget, currentEffortPref, pinnedSet, {
          showBrand: isGateway,
          showVia: isGateway,
        });
      }
      if (g.secondary.length) {
        if (isGateway) {
          list += gatewayBrowseByMakerHtml(g, currentTarget, currentEffortPref, pinnedSet);
        } else {
          const hasActiveSecondary = g.secondary.some((fam) => currentTarget.family?.key === fam.key);
          list += `<details class="vc-model-more" data-more-group="${esc(g.providerId)}" ${hasActiveSecondary ? "open" : ""}>
            <summary class="vc-model-more-sum">
              ${icon("chevr", 13, "vc-more-chev")}
              <span>More ${esc(g.tabLabel)} models</span>
              <span class="vc-model-more-cnt">${g.secondary.length}</span>
            </summary>
            <div class="vc-model-more-list">${g.secondary.map((fam) => modelRowHtml(fam, currentTarget, currentEffortPref, pinnedSet)).join("")}</div>
          </details>`;
        }
      }
      if (editingRole === "planner" && g.orchestrators.length) {
        list += orchestratorSectionHtml(g.orchestrators, planner);
      }
    }

    if (!list) {
      list = `<div class="empty">No models discovered yet.</div>`;
    }
  }

  const effortTitle = isPaired
    ? (editingRole === "executor" ? "Executor thinking effort" : "Planner thinking effort")
    : "Thinking effort";
  const effortHtml = effortHeaderHtml(currentTarget.family, currentTarget.effectiveEffort, false, effortTitle, currentRawId);

  const pairEntryHtml = !isPaired && !locked
    ? `<button type="button" class="mi vc-pair-entry" role="switch" aria-checked="false" data-act="toggle-executor-pair">
        ${icon("orchestrate", 14)}
        <span class="vc-mi-stack"><span class="nm">Pair with Executor</span><span class="vc-mi-sub">Use a second model for edits</span></span>
        <span class="vc-sw-track" aria-hidden="true"></span>
      </button>
      <hr class="vc-menu-sep">`
    : "";

  const customLabel = isPaired && editingRole === "executor" ? "Custom executor model…" : "Custom model…";
  const footHtml = `<div class="vc-menu-foot vc-model-foot">${pairEntryHtml}<div class="vc-model-foot-row"><button type="button" class="mi vc-menu-action vc-model-custom-btn" data-act="pick-custom-model">${icon("plus", 14)}<span class="nm">${customLabel}</span></button><button type="button" class="vc-model-done" data-act="close-model-menu">Done</button></div></div>`;

  const shellSig = `${pairHeaderHtml}|${tabsHtml}|${hasSearch ? searchPlaceholder : ""}|${effortHtml}|${footHtml}`;
  const fullHtml = `${pairHeaderHtml}
    ${tabsHtml}
    ${searchHtml}
    <div class="vc-effort-head effort-box" id="vc-effort-head">${effortHtml}</div>
    <div class="vc-model-list">${list}</div>
    ${footHtml}`;

  return { shellSig, listHtml: list, fullHtml, hasSearch };
}

export function refreshModelListOnly(menu: HTMLElement): void {
  const parts = buildModelMenuParts();
  const listEl = menu.querySelector<HTMLElement>(".vc-model-list");
  if (listEl) {
    listEl.innerHTML = parts.listHtml;
    listEl.scrollTop = 0;
  }
  const clearBtn = menu.querySelector<HTMLButtonElement>(".vc-search-clear");
  if (clearBtn) clearBtn.hidden = !modelSearchQuery;
  lastModelListHtml = parts.listHtml;
  lastModelMenuHtml = parts.fullHtml;
  lastModelShellSig = parts.shellSig;
  if (menu.classList.contains("open")) host.positionPopover(menu);
}

export function updateModelMenu(force = false, resetScroll = false): void {
  const root = host.getEl();
  const menu = root ? $("#menu-model", root) : null;
  if (!menu) return;
  const parts = buildModelMenuParts();
  if (!force && parts.fullHtml === lastModelMenuHtml) return;
  const searchInput = menu.querySelector<HTMLInputElement>("#vc-model-search");
  const searchFocused = !!searchInput && document.activeElement === searchInput;
  const selStart = searchFocused ? searchInput.selectionStart : null;
  const selEnd = searchFocused ? searchInput.selectionEnd : null;

  // Never disrupt typing focus in #vc-model-search when only the list changed.
  if (searchFocused && !resetScroll && parts.hasSearch && parts.shellSig === lastModelShellSig) {
    const listEl = menu.querySelector<HTMLElement>(".vc-model-list");
    if (listEl && parts.listHtml !== lastModelListHtml) {
      const prevScroll = listEl.scrollTop;
      listEl.innerHTML = parts.listHtml;
      listEl.scrollTop = prevScroll;
    }
    lastModelListHtml = parts.listHtml;
    lastModelMenuHtml = parts.fullHtml;
    return;
  }

  const preserveMore = !resetScroll && menu.classList.contains("open");
  const openMore = preserveMore
    ? new Set(
        Array.from(menu.querySelectorAll<HTMLDetailsElement>("details.vc-model-more[open]"))
          .map((d) => d.dataset.moreGroup || "")
          .filter(Boolean)
      )
    : new Set<string>();
  const prevScroll = resetScroll ? 0 : (menu.querySelector<HTMLElement>(".vc-model-list")?.scrollTop ?? 0);
  const prevTabScroll = menu.classList.contains("open") ? (menu.querySelector<HTMLElement>(".vc-model-tabs")?.scrollLeft ?? 0) : 0;

  lastModelMenuHtml = parts.fullHtml;
  lastModelShellSig = parts.shellSig;
  lastModelListHtml = parts.listHtml;
  menu.innerHTML = parts.fullHtml;

  if (openMore.size) {
    menu.querySelectorAll<HTMLDetailsElement>("details.vc-model-more").forEach((d) => {
      if (d.dataset.moreGroup && openMore.has(d.dataset.moreGroup)) d.open = true;
    });
  }
  const listEl = menu.querySelector<HTMLElement>(".vc-model-list");
  if (listEl) listEl.scrollTop = prevScroll;
  const tabsEl = menu.querySelector<HTMLElement>(".vc-model-tabs");
  if (tabsEl) {
    tabsEl.scrollLeft = prevTabScroll;
    if (resetScroll) {
      tabsEl.querySelector<HTMLElement>(".vc-model-tab.on")?.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }
  if (searchFocused) {
    const nextInput = menu.querySelector<HTMLInputElement>("#vc-model-search");
    if (nextInput) {
      nextInput.focus({ preventScroll: true });
      if (selStart !== null && selEnd !== null) nextInput.setSelectionRange(selStart, selEnd);
    }
  }
  syncTabScrollFades(menu);
  requestAnimationFrame(() => syncTabScrollFades(menu));
}

export function wireModelPickerEvents(modelMenu: HTMLElement): void {
  let previewFamilyKey: string | null = null;
  const effortTitleForCurrent = () => {
    const isPaired = !!executorModelInfo();
    if (!isPaired) return "Thinking effort";
    return modelPickerTarget === "executor" ? "Executor thinking effort" : "Planner thinking effort";
  };
  const resetPreviewEffort = () => {
    if (previewFamilyKey === null) return;
    previewFamilyKey = null;
    const head = $("#vc-effort-head", modelMenu);
    if (!head) return;
    const cur = activeTargetInfo();
    head.innerHTML = effortHeaderHtml(cur.info.family, cur.info.effectiveEffort, false, effortTitleForCurrent(), cur.rawId);
  };
  const syncPreviewEffort = (target: EventTarget | null) => {
    const node = target as HTMLElement | null;
    if (!node) return;
    if (node.closest("#vc-effort-head, .vc-model-tabs-wrap, .vc-model-search-wrap, .vc-pair-panel, .vc-model-foot")) {
      resetPreviewEffort();
      return;
    }
    const row = node.closest<HTMLElement>("[data-family]");
    if (!row) return;
    const key = row.dataset.family || "";
    if (!key || key === previewFamilyKey) return;
    const head = $("#vc-effort-head", modelMenu);
    if (!head) return;
    const fam = allModelFamilies().find((f) => f.key === key);
    if (!fam) return;
    previewFamilyKey = key;
    const cur = activeTargetInfo();
    const isSame = cur.info.family?.key === fam.key;
    const eff = isSame ? cur.info.effectiveEffort : resolveFamilyTarget(fam, cur.info.effectiveEffort ?? cur.effortPref).effort;
    head.innerHTML = effortHeaderHtml(fam, eff, !isSame, effortTitleForCurrent(), fam.defaultId);
  };
  modelMenu.addEventListener("mouseover", (e) => syncPreviewEffort(e.target));
  modelMenu.addEventListener("focusin", (e) => syncPreviewEffort(e.target));
  modelMenu.addEventListener("mouseleave", resetPreviewEffort);
  modelMenu.addEventListener("input", (e) => {
    const target = e.target as HTMLElement | null;
    if (target instanceof HTMLInputElement && target.id === "vc-model-search") {
      modelSearchQuery = target.value;
      refreshModelListOnly(modelMenu);
    }
  });
  modelMenu.addEventListener("keydown", (e) => {
    const target = e.target as HTMLElement | null;
    if (!(target instanceof HTMLInputElement) || target.id !== "vc-model-search") return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      modelMenu.querySelector<HTMLButtonElement>(".vc-model-list button.vc-model-row, .vc-model-list button.vc-orch-row, .vc-model-foot button")?.focus();
    } else if (e.key === "Enter") {
      const first = modelMenu.querySelector<HTMLButtonElement>(".vc-model-list button.vc-model-row, .vc-model-list button.vc-orch-row");
      if (first) { e.preventDefault(); first.click(); }
    } else if (e.key === "Escape" && modelSearchQuery) {
      e.preventDefault();
      e.stopPropagation();
      modelSearchQuery = "";
      target.value = "";
      refreshModelListOnly(modelMenu);
    }
  });
  modelMenu.addEventListener("toggle", () => {
    if (modelMenu.classList.contains("open")) host.positionPopover(modelMenu);
  }, true);
}

export function initModelPickerActions(): void {
  const getMenu = () => {
    const root = host.getEl();
    return root ? $("#menu-model", root) : null;
  };
  acts["pick-model-tab"] = (b, ev) => {
    ev?.stopPropagation();
    const next = b.dataset.provider || "all";
    if (next === modelProviderTab) return;
    modelProviderTab = next;
    modelSearchQuery = "";
    updateModelMenu(true, true);
    const menu = getMenu();
    if (host.isKeyboardActivation(ev)) {
      menu?.querySelector<HTMLButtonElement>(`.vc-model-tab[data-provider="${CSS.escape(modelProviderTab)}"]`)?.focus({ preventScroll: true });
    }
    if (menu?.classList.contains("open")) host.positionPopover(menu);
  };
  acts["toggle-model-pin"] = (b, ev) => {
    ev?.stopPropagation();
    const famKey = b.dataset.family || "";
    if (!famKey) return;
    togglePinnedModel(famKey);
    const menu = getMenu();
    if (menu?.classList.contains("open")) {
      updateModelMenu(true, false);
      host.positionPopover(menu);
      if (host.isKeyboardActivation(ev)) {
        menu.querySelector<HTMLButtonElement>(`.vc-pin-btn[data-family="${CSS.escape(famKey)}"]`)?.focus({ preventScroll: true });
      }
    }
  };
  acts["clear-model-search"] = (_b, ev) => {
    ev?.stopPropagation();
    modelSearchQuery = "";
    const menu = getMenu();
    const input = menu ? $<HTMLInputElement>("#vc-model-search", menu) : null;
    if (input) {
      input.value = "";
      refreshModelListOnly(menu!);
      input.focus({ preventScroll: true });
    } else if (menu?.classList.contains("open")) {
      updateModelMenu(true, true);
    }
  };
  acts["toggle-executor-pair"] = (_b, ev) => {
    ev?.stopPropagation();
    if (isLockedPresetActive()) {
      clearModelExecutorOnLocked();
      emit("composer");
      return;
    }
    const wasPaired = !!executorModelInfo();
    if (wasPaired) {
      state.executorModel = "";
      state.executorEffort = "";
      modelPickerTarget = "planner";
    } else {
      const def = defaultExecutorSelection();
      state.executorModel = def.id;
      state.executorEffort = def.effort;
      modelPickerTarget = "executor";
      modelProviderTab = "all";
      modelSearchQuery = "";
    }
    persist();
    const t = activeThread();
    if (t) void patchThread(t.id, { model: state.model, effort: state.effort, executorModel: state.executorModel, executorEffort: state.executorEffort });
    emit("composer");
    const root = host.getEl();
    if (root) host.pulseControl($("#model-btn", root), "vc-pop-pulse");
    const menu = getMenu();
    if (menu?.classList.contains("open")) {
      updateModelMenu(true, true);
      if (!wasPaired) host.pulseControl(menu.querySelector<HTMLElement>(".vc-pair-panel"), "vc-pair-enter");
      host.positionPopover(menu);
      if (host.isKeyboardActivation(ev)) {
        const focusEl = wasPaired
          ? menu.querySelector<HTMLElement>('[data-act="toggle-executor-pair"]')
          : menu.querySelector<HTMLElement>('.vc-pair-role[data-role="executor"]');
        focusEl?.focus({ preventScroll: true });
      }
    }
  };
  acts["pick-pair-role"] = (b, ev) => {
    ev?.stopPropagation();
    const next = b.dataset.role === "executor" ? "executor" : "planner";
    if (next === modelPickerTarget) return;
    modelPickerTarget = next;
    modelSearchQuery = "";
    updateModelMenu(true, true);
    const menu = getMenu();
    if (host.isKeyboardActivation(ev)) {
      menu?.querySelector<HTMLButtonElement>(`.vc-pair-role[data-role="${next}"]`)?.focus({ preventScroll: true });
    }
    if (menu?.classList.contains("open")) host.positionPopover(menu);
  };
  acts["close-model-menu"] = (_b, ev) => {
    ev?.stopPropagation();
    host.closeMenus();
  };
  acts["toggle-compact-effort"] = (_b, ev) => {
    ev?.stopPropagation();
    compactEffortOpen = !compactEffortOpen;
    const menu = getMenu();
    if (menu?.classList.contains("open")) {
      syncEffortHeaderInPlace(menu);
      host.positionPopover(menu);
      if (host.isKeyboardActivation(ev)) {
        menu.querySelector<HTMLButtonElement>(".vc-effort-compact-toggle")?.focus({ preventScroll: true });
      }
    }
  };
  acts["pick-model"] = (b, ev) => {
    ev?.stopPropagation();
    const famKey = b.dataset.family;
    const fam = famKey ? allModelFamilies().find((f) => f.key === famKey) : undefined;
    const editingExecutor = !!executorModelInfo() && modelPickerTarget === "executor";
    if (editingExecutor) {
      const rawId = fam?.defaultId ?? b.dataset.id ?? "";
      if (fam?.tier === "orchestrator" || isLockedOrchestratorModel(rawId)) {
        toast("Antigravity Orchestrator presets cannot be paired as an Executor.", true);
        return;
      }
      if (fam) {
        const target = resolveFamilyTarget(fam, state.executorEffort || state.effort);
        state.executorModel = target.id;
        if (target.effort) state.executorEffort = target.effort;
        recordRecentModel(fam.key);
      } else {
        state.executorModel = rawId;
        const parsed = parseModelVariant(state.executorModel, modelDisplayLabel(state.executorModel));
        if (parsed.effort) state.executorEffort = parsed.effort.key;
      }
      persist();
      const t = activeThread();
      if (t) void patchThread(t.id, { executorModel: state.executorModel, executorEffort: state.executorEffort });
    } else {
      if (fam) {
        const target = resolveFamilyTarget(fam, state.effort);
        state.model = target.id;
        if (target.effort) state.effort = target.effort;
        recordRecentModel(fam.key);
        if (fam.tier === "orchestrator") {
          clearModelExecutorOnLocked();
        }
      } else {
        state.model = b.dataset.id!;
        const parsed = parseModelVariant(state.model, modelDisplayLabel(state.model));
        if (parsed.effort) state.effort = parsed.effort.key;
        if (isLockedOrchestratorModel(state.model)) {
          clearModelExecutorOnLocked();
        }
      }
      persist();
      const t = activeThread();
      if (t) {
        const patchBody: Record<string, unknown> = fam?.tier === "orchestrator" || isLockedOrchestratorModel(state.model)
          ? { model: state.model, executorModel: "", executorEffort: "" }
          : { model: state.model, effort: state.effort };
        void patchThread(t.id, patchBody);
      }
    }
    emit("composer");
    const menu = getMenu();
    if (menu?.classList.contains("open")) {
      host.positionPopover(menu);
      if (host.isKeyboardActivation(ev)) {
        const curRow = menu.querySelector<HTMLButtonElement>(`.vc-model-list button[data-family="${CSS.escape(famKey || "")}"]`) ??
          menu.querySelector<HTMLButtonElement>(".vc-model-list button.cur");
        curRow?.focus({ preventScroll: true });
      }
    }
  };
  acts["pick-custom-model"] = async () => {
    const editingExecutor = !!executorModelInfo() && modelPickerTarget === "executor";
    host.closeMenus();
    const chosen = await askText(
      editingExecutor ? "Custom executor model name" : "Custom model name",
      "Enter a model name (for example: opus, agy:gemini-4-neon-high, or codex:gpt-6.2-sol)",
      { okLabel: "Use model" }
    );
    if (!chosen || !chosen.trim()) return;
    const val = chosen.trim();
    if (editingExecutor) {
      if (isLockedOrchestratorModel(val)) {
        toast("Antigravity Orchestrator presets cannot be used as an Executor. Choose a single model instead.", true);
        return;
      }
      state.executorModel = val;
      const parsed = parseModelVariant(val, modelDisplayLabel(val));
      if (parsed.effort) state.executorEffort = parsed.effort.key;
      const t = activeThread();
      if (t) void patchThread(t.id, { executorModel: state.executorModel, executorEffort: state.executorEffort });
    } else {
      state.model = val;
      const cleared = isLockedOrchestratorModel(val);
      if (cleared) clearModelExecutorOnLocked();
      const t = activeThread();
      if (t) void patchThread(t.id, cleared ? { model: state.model, executorModel: "", executorEffort: "" } : { model: state.model });
    }
    persist();
    emit("composer");
  };
  acts["pick-effort"] = (b, ev) => {
    ev?.stopPropagation();
    const nextEff = b.dataset.id as EffortKey;
    if (!(EFFORTS as readonly string[]).includes(nextEff)) return;
    const cur = activeTargetInfo();
    if (cur.info.family && !cur.info.family.supportedEfforts.includes(nextEff)) return;
    if (cur.role === "executor") {
      state.executorEffort = nextEff;
      if (cur.info.family?.hasVariants && cur.info.family.variants[nextEff]) {
        state.executorModel = cur.info.family.variants[nextEff]!.id;
      }
      persist();
      const t = activeThread();
      if (t) void patchThread(t.id, { executorModel: state.executorModel, executorEffort: state.executorEffort });
    } else {
      state.effort = nextEff;
      if (cur.info.family?.hasVariants && cur.info.family.variants[nextEff]) {
        state.model = cur.info.family.variants[nextEff]!.id;
      }
      persist();
      const t = activeThread();
      if (t) void patchThread(t.id, { model: state.model, effort: state.effort });
    }
    emit("composer");
  };
}
