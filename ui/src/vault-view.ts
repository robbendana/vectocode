import { spokenField } from "./field-mic";
import { esc, icon, timeAgo, $, $$ } from "./dom";
import { brandIcon } from "./brand-icons";
import { state, emit, on, toast } from "./state";
import { get, post, put, del, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import { confirmBox } from "./overlays";
import { openExternalUrl } from "./native";
import type { Secret } from "./types";

interface QuickProvider {
  id: string;
  label: string;
  envName: string;
  url: string;
  desc: string;
}

const QUICK_PROVIDERS: QuickProvider[] = [
  {
    id: "gemini",
    label: "Google Gemini",
    envName: "GEMINI_API_KEY",
    url: "https://aistudio.google.com/apikey",
    desc: "Gemini models and Gemini Live voice.",
  },
  {
    id: "openai",
    label: "OpenAI",
    envName: "OPENAI_API_KEY",
    url: "https://platform.openai.com/api-keys",
    desc: "GPT models and OpenAI Realtime voice.",
  },
  {
    id: "anthropic",
    label: "Anthropic",
    envName: "ANTHROPIC_API_KEY",
    url: "https://console.anthropic.com/settings/keys",
    desc: "Claude API models.",
  },
  {
    id: "xai",
    label: "xAI",
    envName: "XAI_API_KEY",
    url: "https://console.x.ai",
    desc: "Grok models and xAI Realtime voice.",
  },
];

interface VaultPasswordItem {
  id: string;
  name: string;
  site: string;
  host: string;
  username: string;
  note: string;
  hasPassword: boolean;
  source: string;
  reviewed: boolean;
  createdAt: string;
  updatedAt: string;
}

interface PasswordVaultStatus {
  unlocked: boolean;
  count: number;
  storage?: string;
}

interface DetectKeyResult {
  id: string;
  envName: string;
  brand: string;
}

interface KeyVerifyResult {
  name: string;
  service?: string | null;
  status: "working" | "invalid" | "untested" | string;
  detail: string;
}

type VaultTab = "passwords" | "keys";

const PASSWORD_ALPHABET =
  "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*-_=+";
const PASSWORD_GROUPS = [
  "ABCDEFGHJKLMNPQRSTUVWXYZ",
  "abcdefghijkmnopqrstuvwxyz",
  "23456789",
  "!@#$%^&*-_=+",
];

const v = {
  tab: "passwords" as VaultTab,
  loading: false,
  pwStatus: null as PasswordVaultStatus | null,
  passwords: [] as VaultPasswordItem[],
  search: "",
  formOpen: false,
  editId: null as string | null,
  formShowPw: false,
  formGenerateOnServer: false,
  formBusy: false,
  form: { name: "", site: "", username: "", password: "", note: "" },
  importOpen: false,
  importBusy: false,
  importResult: "",
  csvText: "",
  revealed: new Map<string, string>(),
  revealingId: null as string | null,

  secrets: [] as Secret[],
  secName: "",
  secVal: "",
  secScope: "global" as "global" | "project",
  secBusy: false,
  quickProvider: null as string | null,
  nameAutoFilled: false,
  detected: null as DetectKeyResult | null,
  detectChecked: false,
  detectTimer: 0 as number | undefined,
  detectSeq: 0,
  verifyingKey: null as string | null,
  verifyResults: new Map<string, KeyVerifyResult>(),
  maskIn: "",
  maskOut: "",
};

let vaultProject: string | null | undefined;
let vaultRequest = 0;
let revealRequest = 0;
let csvRequest = 0;
let keysUnavailable = false;
let passwordsUnavailable = false;

export function concealVaultPasswords(): void {
  if (!v.revealed.size && !v.revealingId) return;
  ++revealRequest;
  v.revealed.clear();
  v.revealingId = null;
  const list = document.getElementById("vp-pw-list");
  if (list) list.innerHTML = passwordListHtml();
}

function clearKeyDraft(): void {
  clearTimeout(v.detectTimer);
  ++v.detectSeq;
  v.secName = v.secVal = "";
  v.quickProvider = null;
  v.nameAutoFilled = false;
  v.detected = null;
  v.detectChecked = false;
}

function syncVaultProject(): void {
  if (vaultProject === state.projectId) return;
  vaultProject = state.projectId;
  ++vaultRequest;
  concealVaultPasswords();
  clearKeyDraft();
  v.secrets = [];
  v.verifyResults.clear();
  v.maskIn = v.maskOut = "";
  v.verifyingKey = null;
  keysUnavailable = false;
}

function hostOfUrl(raw: string): string {
  const s = raw.trim();
  if (!s) return "";
  try {
    const u = new URL(s.includes("://") ? s : `https://${s}`);
    return u.hostname.toLowerCase().replace(/^www\./, "");
  } catch {
    return s.split(/[/?#]/)[0]?.split("@").pop()?.split(":")[0]?.toLowerCase().replace(/^www\./, "") ?? "";
  }
}

function normalizePasswordItem(raw: any): VaultPasswordItem {
  const site = String(raw?.site ?? raw?.siteUrl ?? "");
  const host = String(raw?.host ?? "") || hostOfUrl(site);
  const name = String(raw?.name ?? "") || host || site || "Saved login";
  return {
    id: String(raw?.id ?? ""),
    name,
    site,
    host,
    username: String(raw?.username ?? ""),
    note: String(raw?.note ?? ""),
    hasPassword: raw?.hasPassword !== false,
    source: String(raw?.source ?? "you"),
    reviewed: raw?.reviewed !== false,
    createdAt: String(raw?.createdAt ?? ""),
    updatedAt: String(raw?.updatedAt ?? ""),
  };
}

function randomBytes(len: number): Uint8Array | null {
  if (typeof window === "undefined" || !window.crypto?.getRandomValues) return null;
  const arr = new Uint8Array(len);
  window.crypto.getRandomValues(arr);
  return arr;
}

function generateStrongPassword(length = 24): string | null {
  const bytes = randomBytes(length * 2);
  if (!bytes) return null;
  const pick = (pool: string, byte: number) => pool[byte % pool.length];
  const chars: string[] = [];
  for (let i = 0; i < PASSWORD_GROUPS.length; i++) {
    chars.push(pick(PASSWORD_GROUPS[i], bytes[i]));
  }
  for (let i = PASSWORD_GROUPS.length; i < length; i++) {
    chars.push(pick(PASSWORD_ALPHABET, bytes[i]));
  }
  for (let i = chars.length - 1; i > 0; i--) {
    const j = bytes[length + i] % (i + 1);
    const tmp = chars[i];
    chars[i] = chars[j];
    chars[j] = tmp;
  }
  return chars.join("");
}

function secretVerifyKey(name: string, scope: string, projectId?: string | null): string {
  const sc = (scope || "global").trim().toLowerCase() || "global";
  const pid = sc === "global" ? "" : (projectId || state.projectId || "");
  return `${name}::${sc}::${pid}`;
}

function scopeLabel(rawScope: string): string {
  const s = (rawScope || "").trim().toLowerCase();
  if (s === "project") return "Project";
  if (s === "local") return "Local";
  return "Global";
}

function scopeBadgeClass(rawScope: string): string {
  const s = (rawScope || "").trim().toLowerCase();
  if (s === "project") return "blue";
  if (s === "local") return "vecto";
  return "dim";
}

function filteredPasswords(): VaultPasswordItem[] {
  const needle = v.search.trim().toLowerCase();
  if (!needle) return v.passwords;
  return v.passwords.filter((p) =>
    [p.name, p.site, p.host, p.username, p.note].some((f) => f.toLowerCase().includes(needle))
  );
}

function clearFormState(): void {
  v.formOpen = false;
  v.editId = null;
  v.formShowPw = false;
  v.formGenerateOnServer = false;
  v.formBusy = false;
  v.form = { name: "", site: "", username: "", password: "", note: "" };
}

function loginFormHtml(): string {
  if (!v.formOpen) return "";
  const editing = !!v.editId;
  return `<div class="hline-card vp-vault-form" data-testid="vault-login-form">
    <div class="hrow stack">
      <div class="txt"><div class="t">${editing ? "Edit saved login" : "Add a saved login"}</div>
      <div class="s">${editing ? "Update details or replace the saved password." : "Stored encrypted on this computer. Never shared outside your vault."}</div></div>
      <div class="form-grid">
        <div>
          <label class="sr" for="vp-f-name">Name</label>
          <input class="field" id="vp-f-name" placeholder="Name (e.g. GitHub)" value="${esc(v.form.name)}" style="width:100%">
        </div>
        <div>
          <label class="sr" for="vp-f-site">Site URL</label>
          <input class="field" id="vp-f-site" placeholder="Site URL (e.g. https://github.com)" value="${esc(v.form.site)}" style="width:100%">
        </div>
        <div>
          <label class="sr" for="vp-f-user">Username or email</label>
          <input class="field" id="vp-f-user" placeholder="Username or email" autocomplete="off" value="${esc(v.form.username)}" style="width:100%">
        </div>
        <div class="btn-row" style="flex-wrap:wrap">
          <label class="sr" for="vp-f-pw">Password</label>
          <input class="field mono" id="vp-f-pw" type="${v.formShowPw ? "text" : "password"}" autocomplete="new-password" placeholder="${editing ? "Leave blank to keep current password" : "Password"}" value="${esc(v.form.password)}" style="flex:1 1 150px">
          <button type="button" class="btn-sec btn-sm" data-act="vp-form-toggle-pw" aria-pressed="${v.formShowPw}">${v.formShowPw ? "Hide" : "Show"}</button>
          <button type="button" class="btn-sec btn-sm" data-act="vp-gen-pw" data-testid="vault-generate-pw">Generate</button>
        </div>
        <div class="full">
          <label class="sr" for="vp-f-note">Note</label>
          <input class="field" id="vp-f-note" placeholder="Optional note" value="${esc(v.form.note)}" style="width:100%">
        </div>
      </div>
      <div class="btn-row" style="justify-content:flex-end">
        <button type="button" class="btn-ghost btn-sm" data-act="vp-form-cancel">Cancel</button>
        <button type="button" class="btn-cta btn-sm" data-act="vp-form-save" data-testid="vault-save-login" ${v.formBusy ? "disabled" : ""}>${v.formBusy ? "Saving..." : editing ? "Save changes" : "Save login"}</button>
      </div>
    </div>
  </div>`;
}

function importPanelHtml(): string {
  if (!v.importOpen) return "";
  return `<div class="hline-card vp-vault-import" data-testid="vault-import-panel">
    <div class="hrow stack">
      <div class="txt"><div class="t">Import logins from Chrome, 1Password, or Bitwarden</div>
      <div class="s">Everything stays encrypted on this computer—nothing is ever uploaded to a cloud server.</div></div>
      <ol class="guide-steps">
        <li class="guide-step">In <b>Chrome</b>: Settings &rarr; Google Password Manager &rarr; Settings &rarr; Export passwords (.csv). In <b>1Password</b>: File &rarr; Export &rarr; CSV.</li>
        <li class="guide-step">Pick your exported <span class="mono">.csv</span> file below (or paste the text directly).</li>
        <li class="guide-step">Click <b>Import logins</b>—you can delete the temporary CSV file afterward.</li>
      </ol>
      <input type="file" id="vp-csv-file" accept=".csv,text/csv" class="field" aria-label="Choose CSV file" style="height:auto;padding:6px;width:100%">
      <label class="sr" for="vp-csv-text">CSV logins</label>
      ${spokenField("CSV logins", `<textarea class="field" id="vp-csv-text" rows="4" placeholder="name,url,username,password,note&#10;GitHub,https://github.com,you@example.com,..." aria-label="Paste CSV logins">${esc(v.csvText)}</textarea>`, { local: true })}
      ${v.importResult ? `<div class="s" style="color:var(--green)">${esc(v.importResult)}</div>` : ""}
      <div class="btn-row" style="justify-content:flex-end">
        <button type="button" class="btn-ghost btn-sm" data-act="vp-import-cancel">Cancel</button>
        <button type="button" class="btn-cta btn-sm" data-act="vp-import-submit" ${v.importBusy ? "disabled" : ""}>${v.importBusy ? "Importing..." : "Import logins"}</button>
      </div>
    </div>
  </div>`;
}

function passwordListHtml(): string {
  if (passwordsUnavailable) return '<div class="vp-row" role="status">Saved logins unavailable. <button class="btn-sec btn-sm" data-act="vp-retry">Retry</button></div>';
  const rows = filteredPasswords();
  if (!rows.length) {
    const emptyMsg = v.search.trim()
      ? `No saved logins match "${v.search.trim()}".`
      : v.loading
        ? "Loading saved logins..."
        : "No saved logins yet. Add one above or import a CSV file.";
    return `<div class="vp-row"><div class="s">${esc(emptyMsg)}</div></div>`;
  }
  return rows
    .map((p) => {
      const secret = v.revealed.get(p.id);
      const isShown = secret !== undefined;
      const isRevealing = v.revealingId === p.id;
      const host = p.host || hostOfUrl(p.site);
      const showSubHost = host && host.toLowerCase() !== p.name.toLowerCase();
      return `<div class="vp-row vp-vault-row" style="flex-wrap:wrap" data-testid="vault-login-row" data-id="${esc(p.id)}">
        <div class="txt" style="min-width:180px;flex:1">
          <div class="t" style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:13px;font-weight:500">
            ${icon("lock", 13)}
            <span>${esc(p.name)}</span>
            ${showSubHost ? `<span class="mono" style="font-size:12px;color:var(--text-3);font-weight:400">${esc(host)}</span>` : ""}
            ${!p.reviewed ? `<span class="badge vecto">Needs review</span>` : ""}
          </div>
          <div class="s" style="font-size:12px;color:var(--text-3);margin-top:2px">
            <span>${p.username ? esc(p.username) : "No username"}</span>
            ${p.note ? ` · <span>${esc(p.note)}</span>` : ""}
          </div>
          ${isShown ? `<div class="vp-vault-secret btn-row" style="margin-top:6px">
            <span class="mono" style="font-size:12px;color:var(--text);user-select:all" data-testid="vault-revealed-secret">${esc(secret || "(empty)")}</span>
            <button type="button" class="btn-ghost btn-sm" data-act="vp-copy-secret" data-id="${esc(p.id)}">Copy password</button>
          </div>` : ""}
        </div>
        <div class="ctl btn-row" style="flex-wrap:wrap;justify-content:flex-end;flex-shrink:0">
          <button type="button" class="btn-sec btn-sm" data-act="vp-copy-user" data-id="${esc(p.id)}" ${p.username ? "" : "disabled"}>Copy user</button>
          <button type="button" class="btn-sec btn-sm" data-act="vp-toggle-secret" data-id="${esc(p.id)}" ${isRevealing ? "disabled" : ""}>${isRevealing ? "Loading..." : isShown ? "Hide" : "Show"}</button>
          <button type="button" class="btn-sec btn-sm" data-act="vp-edit-open" data-id="${esc(p.id)}">Edit</button>
          <button type="button" class="x-btn" data-act="vp-pw-del" data-id="${esc(p.id)}" aria-label="Delete ${esc(p.name)}" title="Delete">${icon("trash", 13)}</button>
        </div>
      </div>`;
    })
    .join("");
}

function detectBadgeHtml(): string {
  if (v.detected) {
    return `<span class="badge dim" data-testid="vault-detect-badge">${esc(v.detected.brand)}${v.detected.envName ? ` (${esc(v.detected.envName)})` : ""} · Detected, untested</span>`;
  }
  if (v.detectChecked && v.secVal.trim().length >= 8) {
    return `<span class="badge dim" data-testid="vault-detect-badge">Custom key</span>`;
  }
  return "";
}

function keysListHtml(): string {
  if (keysUnavailable) return '<div class="vp-row" role="status">Saved keys unavailable. <button class="btn-sec btn-sm" data-act="vp-retry">Retry</button></div>';
  if (!v.secrets.length) {
    return `<div class="vp-row"><div class="s">No API keys or tokens stored yet.</div></div>`;
  }
  return v.secrets
    .map((s) => {
      const rowScope = (s.scope || "global").trim().toLowerCase() || "global";
      const rowPid = rowScope === "global" ? "" : (s.projectId ?? "");
      const kKey = secretVerifyKey(s.name, rowScope, rowPid);
      const vr = v.verifyResults.get(kKey);
      const busy = v.verifyingKey === kKey;
      const scopeCls = scopeBadgeClass(rowScope);
      const scopeTxt = scopeLabel(rowScope);
      const when = timeAgo(s.updatedAt);
      const verifyCls = vr?.status === "working" ? "green" : vr?.status === "invalid" ? "red" : "dim";
      const verifyLbl = vr?.status === "working" ? "Working" : vr?.status === "invalid" ? "Invalid" : "Untested";
      return `<div class="vp-row vp-vault-key-row" style="flex-wrap:wrap" data-testid="vault-key-row" data-name="${esc(s.name)}" data-scope="${esc(rowScope)}"${rowPid ? ` data-project-id="${esc(rowPid)}"` : ""}>
        <div class="txt" style="min-width:180px;flex:1">
          <div class="t" style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:13px;font-weight:500">
            ${icon("key", 13)}
            <span class="mono" style="font-size:12.5px">${esc(s.name)}</span>
            <span class="badge ${scopeCls}">${esc(scopeTxt)}</span>
            ${when ? `<span class="s" style="font-size:12px;color:var(--text-3);font-weight:400">${esc(when)}</span>` : ""}
          </div>
          <div class="secret-mask">••••••••••••</div>
          ${vr ? `<div class="btn-row" style="margin-top:4px"><span class="badge ${verifyCls}">${esc(verifyLbl)}</span><span class="s" style="font-size:12px;color:var(--text-3)">${esc(vr.detail)}</span></div>` : ""}
        </div>
        <div class="ctl btn-row" style="flex-wrap:wrap;justify-content:flex-end;flex-shrink:0">
          <button type="button" class="btn-sec btn-sm" data-act="vp-sec-verify" data-name="${esc(s.name)}" data-scope="${esc(rowScope)}"${rowPid ? ` data-project-id="${esc(rowPid)}"` : ""} ${busy ? "disabled" : ""}>${busy ? "Testing..." : "Test key"}</button>
          <button type="button" class="x-btn" data-act="vp-sec-del" data-name="${esc(s.name)}" data-scope="${esc(rowScope)}"${rowPid ? ` data-project-id="${esc(rowPid)}"` : ""} aria-label="Remove ${esc(s.name)}" title="Remove">${icon("trash", 13)}</button>
        </div>
      </div>`;
    })
    .join("");
}

function passwordsPaneHtml(): string {
  const count = v.pwStatus?.count ?? v.passwords.length;
  const countText = `${count} saved · ${v.pwStatus?.storage || "Encrypted on this computer"}`;
  return `<div class="vp-vault-stack" style="display:flex;flex-direction:column;gap:12px;margin-top:12px">
    <p class="vp-vault-explainer s" style="font-size:12.5px;color:var(--text-2);line-height:1.5">Fill saved logins in the built-in browser. Import CSV accepts exports from Chrome, 1Password and Bitwarden.</p>
    <div class="vp-vault-toolbar btn-row" style="justify-content:space-between">
      <div class="btn-row" style="flex:1;min-width:200px">
        <label class="sr" for="vp-pw-search">Search saved logins</label>
        <input class="field" type="search" id="vp-pw-search" placeholder="Search logins by site or username" autocomplete="off" spellcheck="false" value="${esc(v.search)}" style="flex:1;min-width:170px">
      </div>
      <div class="btn-row">
        <span class="s mono" style="font-size:12px;color:var(--text-3)">${esc(countText)}</span>
        <button type="button" class="btn-sec btn-sm" data-act="vp-import-open" data-testid="vault-import-open">Import CSV</button>
        <button type="button" class="btn-cta btn-sm" data-act="vp-add-open" data-testid="vault-add-login">${icon("plus", 13)} Add login</button>
      </div>
    </div>
    ${loginFormHtml()}
    ${importPanelHtml()}
    <div class="vp-vault-list" id="vp-pw-list">${passwordListHtml()}</div>
  </div>`;
}

function activeQuickProvider(): QuickProvider | null {
  if (v.quickProvider) {
    const p = QUICK_PROVIDERS.find((x) => x.id === v.quickProvider);
    if (p) return p;
  }
  const curName = v.secName.trim().toUpperCase();
  if (curName) {
    return QUICK_PROVIDERS.find((x) => x.envName === curName) ?? null;
  }
  return null;
}

function keysPaneHtml(): string {
  const savedNames = new Set(v.secrets.filter((s) => s.scope === v.secScope).map((s) => s.name.toUpperCase()));
  const activeQp = activeQuickProvider();
  return `<div class="vp-vault-stack" style="display:flex;flex-direction:column;gap:12px;margin-top:12px">
    <p class="vp-vault-explainer s" style="font-size:12.5px;color:var(--text-2);line-height:1.5">Choose where to save a key before sealing it. Testing a key can contact the provider. Keep secrets out of prompts and logs.</p>
    <div>
      <div class="set-group-title">Provider keys</div>
      <div class="catalog-grid" data-testid="vault-provider-catalog">
        ${QUICK_PROVIDERS.map((p) => {
          const saved = savedNames.has(p.envName);
          const picked = v.quickProvider === p.id;
          return `<div class="catalog-card ${saved || picked ? "on" : ""}" data-testid="vault-quick-${esc(p.id)}">
            <div class="cli-share-row" style="flex:1;min-width:0">
              ${brandIcon(p.id, 20)}
              <div class="txt">
                <div class="t">${esc(p.label)} ${saved ? '<span class="badge green">Saved</span>' : ""}</div>
                <div class="s">${esc(p.desc)}</div>
              </div>
            </div>
            <div class="btn-row" style="flex-shrink:0">
              <button type="button" class="btn-ghost btn-sm ext-key-link" data-act="vp-open-url" data-url="${esc(p.url)}" data-id="${esc(p.id)}">Get key &rarr;</button>
              <button type="button" class="btn-sec btn-sm ${picked ? "on" : ""}" aria-pressed="${picked}" data-act="vp-quick-pick" data-id="${esc(p.id)}">${saved ? "Update" : "Paste key"}</button>
            </div>
          </div>`;
        }).join("")}
      </div>
    </div>
    <div class="hline-card">
      <div class="hrow stack">
        <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap">
          <div class="txt"><div class="t">${activeQp ? `Add ${esc(activeQp.label)} key` : "Add a key or token"}</div><div class="s">${activeQp ? `Paste your ${esc(activeQp.label)} key below and press Enter to seal it in your keychain.` : "Paste a key first and VectoCode recognizes common providers automatically."}</div></div>
          ${activeQp ? `<button type="button" class="btn-sec btn-sm ext-key-link" data-act="vp-open-url" data-url="${esc(activeQp.url)}" data-id="${esc(activeQp.id)}">Get ${esc(activeQp.label)} key &rarr;</button>` : ""}
        </div>
        <div class="form-grid">
          <div class="full">
            <label class="sr" for="vp-sec-val">Key value</label>
            <input class="field mono" id="vp-sec-val" ${v.secBusy ? "disabled" : ""} type="password" placeholder="${activeQp ? `Paste ${esc(activeQp.label)} key here and press Enter` : "Paste API key or token (hidden, sealed in keychain)"}" aria-label="Secret value" autocomplete="new-password" value="${esc(v.secVal)}" style="width:100%">
            <div id="vp-detect-badge" style="margin-top:6px">${detectBadgeHtml()}</div>
          </div>
          <div>
            <label class="sr" for="vp-sec-name">Key name</label>
            <input class="field mono" id="vp-sec-name" ${v.secBusy ? "disabled" : ""} placeholder="Name, e.g. GEMINI_API_KEY" aria-label="Secret name" autocomplete="off" value="${esc(v.secName)}" style="width:100%">
          </div>
          <div>
            <label class="sr" for="vp-sec-scope">Scope</label>
            <select class="field" id="vp-sec-scope" ${v.secBusy ? "disabled" : ""} aria-label="Secret scope" style="width:100%">
              <option value="global" ${v.secScope === "global" ? "selected" : ""}>All projects (Global)</option>
              <option value="project" ${v.secScope === "project" ? "selected" : ""} ${state.projectId ? "" : "disabled"}>${state.projectId ? "This project" : "Open a project first"}</option>
            </select>
          </div>
        </div>
        <div class="btn-row" style="justify-content:flex-end">
          <button type="button" class="btn-cta btn-sm" data-act="vp-sec-add" data-testid="vault-save-secret" ${v.secBusy ? "disabled" : ""}>${v.secBusy ? "Saving..." : "Seal in keychain"}</button>
        </div>
      </div>
    </div>
    <div class="vp-vault-list" id="vp-keys-list">${keysListHtml()}</div>
    <details class="adv-fold" ${v.maskOut ? "open" : ""}>
      <summary>Test log masking</summary>
      <div class="hline-card" style="margin-top:8px">
        <div class="hrow stack">
          <div class="txt"><div class="t">Check log masking</div><div class="s">This checks only the sample you enter. Transformed values and external logs may behave differently.</div></div>
          <div class="btn-row" style="width:100%">
            <input class="field" id="vp-mask-in" placeholder="Bearer your-secret-here" aria-label="Text to mask" value="${esc(v.maskIn)}" style="flex:1">
            <button type="button" class="btn-sec btn-sm" data-act="vp-mask-check">Check</button>
          </div>
          ${v.maskOut ? `<div class="mono s" id="vp-mask-out" style="color:var(--text-2);overflow-wrap:anywhere">${esc(v.maskOut)}</div>` : ""}
        </div>
      </div>
    </details>
  </div>`;
}

export function openVaultTab(tab: VaultTab): void {
  v.tab = tab;
  if (tab !== "passwords") concealVaultPasswords();
  const root = document.getElementById("vp-vault-root");
  if (!root) return;
  $$(".vp-vault-tabs button", root).forEach((btn) => {
    const onTab = btn.dataset.tab === tab;
    btn.classList.toggle("on", onTab);
    btn.setAttribute("aria-selected", String(onTab));
  });
  const pwPane = $('[data-testid="vault-passwords"]', root);
  const keyPane = $('[data-testid="vault-keys"]', root);
  if (pwPane) pwPane.hidden = tab !== "passwords";
  if (keyPane) keyPane.hidden = tab !== "keys";
  if (tab === "keys") $<HTMLInputElement>("#vp-sec-val", root)?.focus();
}

export function vaultSettingsHtml(): string {
  syncVaultProject();
  return `<div class="vp-vault" data-testid="vault-settings" id="vp-vault-root">
    <div class="snav vp-vault-tabs" role="tablist" aria-label="Vault sections">
      <button type="button" role="tab" aria-selected="${v.tab === "passwords"}" class="${v.tab === "passwords" ? "on" : ""}" data-act="vp-tab" data-tab="passwords">Saved logins</button>
      <button type="button" role="tab" aria-selected="${v.tab === "keys"}" class="${v.tab === "keys" ? "on" : ""}" data-act="vp-tab" data-tab="keys">API keys and tokens</button>
    </div>
    <div class="vp-vault-pane" data-testid="vault-passwords" ${v.tab === "passwords" ? "" : "hidden"}>${passwordsPaneHtml()}</div>
    <div class="vp-vault-pane" data-testid="vault-keys" ${v.tab === "keys" ? "" : "hidden"}>${keysPaneHtml()}</div>
  </div>`;
}

function patchVaultDom(preserveFocus = false): void {
  const root = document.getElementById("vp-vault-root");
  if (!root) return;
  if (preserveFocus && root.contains(document.activeElement)) {
    const pwList = document.getElementById("vp-pw-list");
    if (pwList && v.tab === "passwords") pwList.innerHTML = passwordListHtml();
    const keysList = document.getElementById("vp-keys-list");
    if (keysList && v.tab === "keys") keysList.innerHTML = keysListHtml();
    return;
  }
  const openFolds = Array.from(root.querySelectorAll<HTMLDetailsElement>("details.adv-fold")).map((f) => f.open);
  const ae = document.activeElement as HTMLElement | null;
  let focusSel: string | null = null;
  let focusVal = "";
  let focusIsText = false;
  let focusSelRange: [number | null, number | null] | null = null;
  if (ae && root.contains(ae)) {
    if (ae.id) focusSel = `#${CSS.escape(ae.id)}`;
    else if (ae.dataset.act && ae.dataset.name && ae.dataset.scope) {
      focusSel = `[data-act="${CSS.escape(ae.dataset.act)}"][data-name="${CSS.escape(ae.dataset.name)}"][data-scope="${CSS.escape(ae.dataset.scope)}"]`;
    } else if (ae.dataset.act && ae.dataset.id) {
      focusSel = `[data-act="${CSS.escape(ae.dataset.act)}"][data-id="${CSS.escape(ae.dataset.id)}"]`;
    } else if (ae.dataset.act) {
      focusSel = `[data-act="${CSS.escape(ae.dataset.act)}"]`;
    }
    if (ae instanceof HTMLInputElement || ae instanceof HTMLTextAreaElement) {
      focusIsText = true;
      focusVal = ae.value;
      try { focusSelRange = [ae.selectionStart, ae.selectionEnd]; } catch { focusSelRange = null; }
    }
  }
  root.outerHTML = vaultSettingsHtml();
  const nextRoot = document.getElementById("vp-vault-root");
  if (!nextRoot) return;
  Array.from(nextRoot.querySelectorAll<HTMLDetailsElement>("details.adv-fold")).forEach((f, idx) => {
    if (openFolds[idx]) f.open = true;
  });
  if (focusSel) {
    const el = nextRoot.querySelector<HTMLElement>(focusSel);
    if (el && !el.closest("[hidden]")) {
      if (focusIsText && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) {
        if (el.type !== "file" && !el.readOnly && !el.disabled) el.value = focusVal;
        el.focus({ preventScroll: true });
        if (focusSelRange && focusSelRange[0] !== null && focusSelRange[1] !== null) {
          try { el.setSelectionRange(focusSelRange[0], focusSelRange[1]); } catch { /* ignore */ }
        }
      } else {
        el.focus({ preventScroll: true });
      }
    }
  }
}

function syncFormFromDom(): void {
  const name = $<HTMLInputElement>("#vp-f-name")?.value;
  const site = $<HTMLInputElement>("#vp-f-site")?.value;
  const user = $<HTMLInputElement>("#vp-f-user")?.value;
  const pw = $<HTMLInputElement>("#vp-f-pw")?.value;
  const note = $<HTMLInputElement>("#vp-f-note")?.value;
  if (name !== undefined) v.form.name = name;
  if (site !== undefined) v.form.site = site;
  if (user !== undefined) v.form.username = user;
  if (pw !== undefined) v.form.password = pw;
  if (note !== undefined) v.form.note = note;
}

async function copyText(text: string, label: string): Promise<void> {
  if (!text) { toast(`Nothing to copy for ${label}.`, true); return; }
  try {
    await navigator.clipboard.writeText(text);
    toast(`${label} copied.`);
  } catch {
    toast("Copy was blocked by the browser.", true);
  }
}

async function detectKeyValue(value: string): Promise<void> {
  const trimmed = value.trim();
  const seq = ++v.detectSeq;
  if (trimmed.length < 8) {
    v.detected = null;
    v.detectChecked = false;
    const badge = document.getElementById("vp-detect-badge");
    if (badge) badge.innerHTML = detectBadgeHtml();
    return;
  }
  const r = await (async () => {
    try { return await post<any>("/api/vault/detect", { value: trimmed }); }
    catch { return null; }
  })();
  if (seq !== v.detectSeq) return;
  const det: DetectKeyResult | null = r?.detected
    ? {
        id: String(r.detected.id ?? ""),
        envName: String(r.detected.envName ?? ""),
        brand: String(r.detected.brand ?? ""),
      }
    : (r?.provider || r?.envVar)
      ? {
          id: String(r.provider ?? "custom"),
          envName: String(r.envVar ?? ""),
          brand: String(r.provider ?? "Detected"),
        }
      : null;
  v.detected = det;
  v.detectChecked = r !== null;
  const badge = document.getElementById("vp-detect-badge");
  if (badge) badge.innerHTML = detectBadgeHtml();
  if (v.detected?.envName) {
    const nameEl = $<HTMLInputElement>("#vp-sec-name");
    if (nameEl && (!nameEl.value.trim() || v.nameAutoFilled)) {
      nameEl.value = v.detected.envName;
      v.secName = v.detected.envName;
      v.nameAutoFilled = true;
    }
  }
}

async function saveSecretKey(name: string, value: string, scope: "global" | "project"): Promise<void> {
  const projectId = scope === "global" ? null : state.projectId;
  if (state.demo) {
    await post("/api/vault/secrets", { name, value, scope, projectId });
    return;
  }
  try {
    await put(`/api/vault/secrets/${encodeURIComponent(name)}`, { value, scope, projectId });
  } catch (e) {
    if (e instanceof ApiError && (e.status === 404 || e.status === 405)) {
      await post("/api/vault/secrets", { name, value, scope, projectId });
    } else {
      throw e;
    }
  }
}

export async function refreshVaultData(): Promise<void> {
  syncVaultProject();
  const request = ++vaultRequest;
  const projectId = state.projectId;
  v.loading = true;
  const [stRes, pwRes, secRes] = await Promise.all([
    tryGet<any>("/api/passwords/status", null),
    tryGet<any>("/api/passwords", null),
    tryGet<{ secrets: Secret[] } | null>(`/api/vault/secrets${q({ project_id: projectId })}`, null),
  ]);
  if (request !== vaultRequest || projectId !== state.projectId) return;
  v.pwStatus = stRes?.status && typeof stRes.status === "object" ? stRes.status : stRes;
  const rawList = Array.isArray(pwRes) ? pwRes : pwRes?.entries ?? pwRes?.passwords ?? pwRes?.items;
  passwordsUnavailable = !Array.isArray(rawList);
  keysUnavailable = !Array.isArray(secRes?.secrets);
  v.passwords = passwordsUnavailable ? [] : rawList.map(normalizePasswordItem);
  v.secrets = keysUnavailable ? [] : secRes!.secrets.filter((s) =>
    s.scope === "global" || (!!projectId && (!s.projectId || s.projectId === projectId)));
  v.loading = false;
  if (passwordsUnavailable) concealVaultPasswords();
  patchVaultDom(true);
}

export function initVaultView(): void {
  on("nav", () => {
    syncVaultProject();
    if (state.view !== "settings" || state.settingsSection !== "vault") concealVaultPasswords();
  });
  on("projects", () => {
    syncVaultProject();
    if (state.view === "settings") void refreshVaultData();
  });
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) concealVaultPasswords();
  });
  acts["vp-retry"] = () => refreshVaultData();
  acts["vp-tab"] = (b) => openVaultTab(b.dataset.tab === "keys" ? "keys" : "passwords");

  acts["vp-add-open"] = () => {
    v.importOpen = false;
    v.editId = null;
    v.formOpen = true;
    v.formShowPw = false;
    v.formGenerateOnServer = false;
    v.form = { name: "", site: "", username: "", password: "", note: "" };
    patchVaultDom();
    $<HTMLInputElement>("#vp-f-name")?.focus();
  };

  acts["vp-edit-open"] = (b) => {
    const item = v.passwords.find((x) => x.id === b.dataset.id);
    if (!item) return;
    v.importOpen = false;
    v.editId = item.id;
    v.formOpen = true;
    v.formShowPw = false;
    v.formGenerateOnServer = false;
    v.form = { name: item.name, site: item.site, username: item.username, password: "", note: item.note };
    patchVaultDom();
    $<HTMLInputElement>("#vp-f-name")?.focus();
  };

  acts["vp-form-cancel"] = () => {
    clearFormState();
    patchVaultDom();
  };

  acts["vp-form-toggle-pw"] = () => {
    syncFormFromDom();
    v.formShowPw = !v.formShowPw;
    patchVaultDom();
    $<HTMLInputElement>("#vp-f-pw")?.focus();
  };

  acts["vp-gen-pw"] = () => {
    syncFormFromDom();
    const generated = generateStrongPassword(24);
    if (generated) {
      v.form.password = generated;
      v.formShowPw = true;
      v.formGenerateOnServer = false;
      const pwInput = $<HTMLInputElement>("#vp-f-pw");
      const toggleBtn = $<HTMLButtonElement>('[data-act="vp-form-toggle-pw"]');
      if (pwInput) {
        pwInput.value = generated;
        pwInput.type = "text";
        if (toggleBtn) {
          toggleBtn.textContent = "Hide";
          toggleBtn.setAttribute("aria-pressed", "true");
        } else {
          patchVaultDom();
        }
      } else {
        patchVaultDom();
      }
      toast("Generated a strong password.");
    } else {
      v.formGenerateOnServer = true;
      toast("A strong password will be generated on save.");
    }
  };

  acts["vp-form-save"] = async () => {
    syncFormFromDom();
    const name = v.form.name.trim();
    const site = v.form.site.trim();
    const username = v.form.username.trim();
    const password = v.form.password;
    const note = v.form.note.trim();
    if (!name && !site) {
      toast("Give this login a site address or a name.", true);
      return;
    }
    v.formBusy = true;
    patchVaultDom();
    try {
      const editingId = v.editId;
      if (editingId) {
        await put(`/api/passwords/${encodeURIComponent(editingId)}`, {
          name,
          site,
          username,
          password,
          note,
          keepPassword: password === "",
          ...(v.formGenerateOnServer && !password ? { generatePassword: true } : {}),
        });
        v.revealed.delete(editingId);
        toast("Saved login updated.");
      } else {
        await post("/api/passwords", {
          name,
          site,
          username,
          password,
          note,
          ...(v.formGenerateOnServer && !password ? { generatePassword: true } : {}),
        });
        toast("Login saved in your vault.");
      }
      clearFormState();
      await refreshVaultData();
      patchVaultDom();
    } catch (e) {
      v.formBusy = false;
      patchVaultDom();
      toast(
        e instanceof ApiError && e.status === 0
          ? "Saved logins need the engine, which is not running."
          : (e as Error).message,
        true
      );
    }
  };

  acts["vp-import-open"] = () => {
    ++csvRequest;
    clearFormState();
    v.importOpen = !v.importOpen;
    if (!v.importOpen) v.csvText = "";
    v.importResult = "";
    patchVaultDom();
    if (v.importOpen) $<HTMLTextAreaElement>("#vp-csv-text")?.focus();
  };

  acts["vp-import-cancel"] = () => {
    ++csvRequest;
    v.importOpen = false;
    v.csvText = "";
    v.importResult = "";
    patchVaultDom();
  };

  acts["vp-import-submit"] = async () => {
    if (v.importBusy) return;
    ++csvRequest;
    const ta = $<HTMLTextAreaElement>("#vp-csv-text");
    if (ta) v.csvText = ta.value;
    if (!v.csvText.trim()) {
      toast("Paste CSV text or choose a .csv file first.", true);
      return;
    }
    v.importBusy = true;
    patchVaultDom();
    try {
      const raw = await post<any>("/api/passwords/import", { csv: v.csvText });
      const res = raw?.result ?? raw ?? {};
      const imported = Number(res.imported ?? 0);
      const skipped = Number(res.skipped ?? 0);
      v.importBusy = false;
      v.csvText = "";
      v.importResult = `Imported ${imported} login${imported === 1 ? "" : "s"}${skipped ? `, skipped ${skipped}` : ""}.`;
      toast(v.importResult);
      await refreshVaultData();
      patchVaultDom();
    } catch (e) {
      v.importBusy = false;
      patchVaultDom();
      toast(
        e instanceof ApiError && e.status === 0
          ? "Importing logins needs the engine, which is not running."
          : (e as Error).message,
        true
      );
    }
  };

  acts["vp-copy-user"] = async (b) => {
    const item = v.passwords.find((x) => x.id === b.dataset.id);
    if (!item) return;
    await copyText(item.username, "Username");
  };

  acts["vp-copy-secret"] = async (b) => {
    const pw = v.revealed.get(b.dataset.id ?? "");
    if (pw === undefined) return;
    await copyText(pw, "Password");
  };

  acts["vp-toggle-secret"] = async (b) => {
    const id = b.dataset.id;
    if (!id) return;
    if (v.revealed.has(id)) {
      v.revealed.delete(id);
      patchVaultDom();
      return;
    }
    const request = ++revealRequest;
    v.revealingId = id;
    patchVaultDom();
    try {
      const raw = await get<any>(`/api/passwords/${encodeURIComponent(id)}/secret`);
      if (request !== revealRequest || v.tab !== "passwords" || state.view !== "settings" ||
          !document.querySelector("#sec-vault:not([hidden])") || !v.passwords.some((p) => p.id === id)) return;
      const sec = raw?.secret && typeof raw.secret === "object" ? raw.secret : raw;
      v.revealed.set(id, String(sec?.password ?? ""));
    } catch (e) {
      toast(
        e instanceof ApiError && e.status === 0
          ? "Reading a saved password needs the engine."
          : (e as Error).message,
        true
      );
    } finally {
      if (request === revealRequest) {
        v.revealingId = null;
        patchVaultDom();
      }
    }
  };

  acts["vp-pw-del"] = async (b) => {
    const item = v.passwords.find((x) => x.id === b.dataset.id);
    if (!item) return;
    if (!(await confirmBox("Delete saved login?", `Remove ${item.name} from your encrypted vault?`, "Delete"))) return;
    try {
      await del(`/api/passwords/${encodeURIComponent(item.id)}`);
      v.revealed.delete(item.id);
      if (v.editId === item.id) clearFormState();
      toast("Saved login removed.");
      await refreshVaultData();
      patchVaultDom();
    } catch (e) {
      toast((e as Error).message, true);
    }
  };

  acts["vp-quick-pick"] = (b) => {
    const p = QUICK_PROVIDERS.find((x) => x.id === b.dataset.id);
    if (!p) return;
    v.quickProvider = p.id;
    v.secName = p.envName;
    v.nameAutoFilled = true;
    patchVaultDom();
    const valEl = $<HTMLInputElement>("#vp-sec-val");
    if (valEl) {
      valEl.focus();
      valEl.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
  };

  acts["vp-open-url"] = async (b) => {
    const url = b.dataset.url;
    const pid = b.dataset.id;
    if (pid) {
      const p = QUICK_PROVIDERS.find((x) => x.id === pid);
      if (p) {
        v.quickProvider = p.id;
        v.secName = p.envName;
        v.nameAutoFilled = true;
        patchVaultDom();
      }
    }
    if (!url) return;
    await openExternalUrl(url);
    toast("Opened key page in your browser—copy your key and paste it back here.");
    $<HTMLInputElement>("#vp-sec-val")?.focus();
  };

  acts["vp-sec-add"] = async () => {
    if (v.secBusy) return;
    const projectId = state.projectId;
    if (projectId !== vaultProject) {
      syncVaultProject();
      patchVaultDom();
      toast("The project changed. Check the scope and enter the key again.", true);
      return;
    }
    const nameEl = $<HTMLInputElement>("#vp-sec-name");
    const valEl = $<HTMLInputElement>("#vp-sec-val");
    const scopeEl = $<HTMLSelectElement>("#vp-sec-scope");
    let name = (nameEl?.value ?? v.secName).trim();
    const val = (valEl?.value ?? v.secVal).trim();
    const sc = scopeEl?.value ?? v.secScope;
    if ((sc !== "project" && sc !== "global") || (sc === "project" && !projectId)) {
      toast("Open the intended project or select All projects explicitly.", true);
      scopeEl?.focus();
      return;
    }
    if (!val) {
      toast("Paste or type the API key first.", true);
      valEl?.focus();
      return;
    }
    if (!name) {
      if (v.detected?.envName) name = v.detected.envName;
      else if (val.startsWith("AIza")) name = "GEMINI_API_KEY";
      else if (val.startsWith("sk-ant-")) name = "ANTHROPIC_API_KEY";
      else if (val.startsWith("xai-")) name = "XAI_API_KEY";
      else if (val.startsWith("sk-")) name = "OPENAI_API_KEY";
      if (name && nameEl) nameEl.value = name;
    }
    if (val.startsWith("AIza") && /^(google|gemini|google[\s_-]?api|google[\s_-]?key|gemini[\s_-]?key)$/i.test(name)) {
      name = "GEMINI_API_KEY";
      if (nameEl) nameEl.value = name;
    }
    if (/\s/.test(name)) {
      name = name.replace(/\s+/g, "_").toUpperCase();
      if (nameEl) nameEl.value = name;
    }
    if (!name) {
      toast("Enter a key name (like GEMINI_API_KEY).", true);
      nameEl?.focus();
      return;
    }
    v.secBusy = true;
    const controls = [nameEl, valEl, scopeEl, $<HTMLButtonElement>('[data-act="vp-sec-add"]')];
    for (const control of controls) if (control) control.disabled = true;
    try {
      await saveSecretKey(name, val, sc);
      if (projectId !== state.projectId) return;
      clearKeyDraft();
      v.verifyResults.delete(secretVerifyKey(name, sc, sc === "global" ? null : projectId));
      if (nameEl) nameEl.value = "";
      if (valEl) valEl.value = "";
      toast(`${name} saved in your keychain.`);
      await refreshVaultData();
      emit("vault");
    } catch (e) {
      toast(
        e instanceof ApiError && e.status === 0
          ? "The vault needs the engine, which is not running."
          : (e as Error).message,
        true
      );
    } finally {
      v.secBusy = false;
      for (const control of controls) if (control) control.disabled = false;
      patchVaultDom();
    }
  };

  acts["vp-sec-verify"] = async (b) => {
    const name = b.dataset.name;
    if (!name) return;
    const row = b.closest<HTMLElement>("[data-scope]");
    const rowScope = (b.dataset.scope || row?.dataset.scope || "global").trim().toLowerCase() || "global";
    const rowPid = b.dataset.projectId || row?.dataset.projectId || (rowScope === "global" ? null : state.projectId);
    const kKey = secretVerifyKey(name, rowScope, rowPid);
    v.verifyingKey = kKey;
    patchVaultDom();
    try {
      const qs = q({
        scope: rowScope,
        project_id: rowScope === "global" ? undefined : (rowPid || state.projectId),
      });
      const r = await post<{ result: KeyVerifyResult }>(
        `/api/vault/secrets/${encodeURIComponent(name)}/verify${qs}`
      );
      if (r?.result) v.verifyResults.set(kKey, r.result);
    } catch (e) {
      v.verifyResults.set(kKey, {
        name,
        status: "untested",
        detail: e instanceof ApiError && e.status === 0 ? "Key check needs the engine." : (e as Error).message,
      });
    } finally {
      v.verifyingKey = null;
      patchVaultDom();
    }
  };

  acts["vp-sec-del"] = async (b) => {
    const name = b.dataset.name;
    if (!name) return;
    const row = b.closest<HTMLElement>("[data-scope]");
    const rowScope = (b.dataset.scope || row?.dataset.scope || "global").trim().toLowerCase() || "global";
    const rowPid = b.dataset.projectId || row?.dataset.projectId || (rowScope === "global" ? null : state.projectId);
    const kKey = secretVerifyKey(name, rowScope, rowPid);
    if (!(await confirmBox("Remove key?", `Remove ${name} from ${rowScope === "global" ? "all projects" : "this project"}?`, "Remove"))) return;
    if (rowScope !== "global" && (!rowPid || state.projectId !== rowPid)) {
      toast("The project changed. Select the intended project first.", true);
      return;
    }
    try {
      const qs = q({
        scope: rowScope,
        project_id: rowScope === "global" ? undefined : (rowPid || state.projectId),
      });
      await del(`/api/vault/secrets/${encodeURIComponent(name)}${qs}`);
      v.verifyResults.delete(kKey);
      toast("Key removed.");
      await refreshVaultData();
      emit("vault");
      patchVaultDom();
    } catch (e) {
      toast((e as Error).message, true);
    }
  };

  acts["vp-mask-check"] = async () => {
    const input = $<HTMLInputElement>("#vp-mask-in");
    v.maskIn = input?.value ?? v.maskIn;
    try {
      const r = await post<{ masked: string }>("/api/vault/mask-preview", { text: v.maskIn });
      v.maskOut = r?.masked ?? "";
    } catch (e) {
      v.maskOut = (e as Error).message;
    }
    patchVaultDom();
  };

  document.addEventListener("input", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.id === "vp-pw-search") {
      v.search = (t as HTMLInputElement).value;
      const list = document.getElementById("vp-pw-list");
      if (list) list.innerHTML = passwordListHtml();
    } else if (t.id === "vp-sec-val") {
      ++v.detectSeq;
      v.detected = null;
      v.detectChecked = false;
      v.secVal = (t as HTMLInputElement).value;
      clearTimeout(v.detectTimer);
      v.detectTimer = window.setTimeout(() => void detectKeyValue(v.secVal), 180);
    } else if (t.id === "vp-sec-name") {
      v.secName = (t as HTMLInputElement).value;
      v.nameAutoFilled = false;
    } else if (t.id === "vp-csv-text") {
      ++csvRequest;
      v.csvText = (t as HTMLTextAreaElement).value;
    } else if (t.id === "vp-mask-in") {
      v.maskIn = (t as HTMLInputElement).value;
    } else if (t.id === "vp-f-name" || t.id === "vp-f-site" || t.id === "vp-f-user" || t.id === "vp-f-pw" || t.id === "vp-f-note") {
      syncFormFromDom();
    }
  });

  document.addEventListener("change", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.id === "vp-sec-scope") {
      v.secScope = (t as HTMLSelectElement).value === "project" ? "project" : "global";
      patchVaultDom();
    } else if (t.id === "vp-csv-file") {
      const request = ++csvRequest;
      const file = (t as HTMLInputElement).files?.[0];
      if (!file) return;
      if (file.size > 5_000_000) {
        toast("Pick a CSV file no larger than 5 MB.", true);
        return;
      }
      const reader = new FileReader();
      reader.onload = () => {
        if (request !== csvRequest || !v.importOpen || v.importBusy) return;
        v.csvText = String(reader.result ?? "");
        const ta = $<HTMLTextAreaElement>("#vp-csv-text");
        if (ta) ta.value = v.csvText;
        toast(`Loaded ${file.name}. Click Import logins to finish.`);
      };
      reader.onerror = () => { if (request === csvRequest) toast("Could not read this CSV file.", true); };
      reader.readAsText(file);
    }
  });

  document.addEventListener("keydown", (ev) => {
    const t = ev.target as HTMLElement;
    if (ev.key === "Enter" && (t.id === "vp-sec-val" || t.id === "vp-sec-name")) {
      ev.preventDefault();
      void (acts["vp-sec-add"] as any)();
    }
  });
}
