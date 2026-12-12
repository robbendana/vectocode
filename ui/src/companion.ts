import { esc, icon, MARK, $, lsGet, lsSet } from "./dom";
import { state, toast, on, emit } from "./state";
import { api, ApiError, get, post } from "./api";
import { acts, installDispatcher } from "./actions";
import { toggleMic } from "./mic";
import { focusGuard } from "./guard";
import { askText } from "./overlays";

export const isCompanion = (): boolean => new URLSearchParams(location.search).get("view") === "companion" || /\/companion\/?$/.test(location.pathname);

// ---------------- phone side ----------------
interface Overview {
  needsOk: { id: string; projectId?: string; threadId?: string; title: string; summary?: string; bucket?: string; status?: string }[];
  pendingArtifacts: { id: string; title: string; kind?: string; threadId?: string; status?: string }[];
  activeThreads: { id: string; title: string; gear?: string; status?: string; updatedAt?: string }[];
  quotas?: { plans: { label: string; status: string; fiveHourUsedPct: number | null; weeklyUsedPct?: number | null }[] };
}
const cs: { ov: Overview | null; err: string; busy: boolean; thread: string; loading: boolean; readOnly: boolean } = { ov: null, err: "", busy: false, thread: "", loading: false, readOnly: false };
let poll: number | undefined;

const KEY = "vc.companion.cred";
interface Cred { kind: "token" | "code"; value: string }
let memCred: Cred | null = null; let memOnly = false; // the embedded preview keeps its sign-in in memory so it never touches this browser's storage
const cred = (): Cred | null => (memOnly ? memCred : lsGet<Cred | null>(KEY, null));
const setCred = (c: Cred | null): void => { if (memOnly) memCred = c; else lsSet(KEY, c); };
function headers(): Record<string, string> {
  const c = cred(); if (!c) return {};
  return c.kind === "token" ? { Authorization: `Bearer ${c.value}` } : { "X-Companion-Code": c.value };
}
const capi = <T,>(method: string, path: string, body?: unknown) => api<T>(method, path, body, headers());

function takeFragmentToken(): void {
  const m = /[#&]token=([^&]+)/.exec(location.hash);
  if (m) { memOnly = /[#&]preview=1/.test(location.hash); setCred({ kind: "token", value: decodeURIComponent(m[1]) }); history.replaceState(null, "", location.pathname + location.search); }
}

async function loadOverview(quiet = false): Promise<void> {
  if (!cred()) { render(); return; }
  if (!quiet) { cs.loading = true; render(); }
  try {
    cs.ov = await capi<Overview>("GET", "/api/companion/overview");
    cs.err = ""; cs.readOnly = cred()!.kind === "code";
    if (!cs.thread || !cs.ov.activeThreads.some((t) => t.id === cs.thread)) cs.thread = cs.ov.activeThreads[0]?.id ?? "";
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) { setCred(null); cs.ov = null; cs.err = "This phone is not connected any more. Pair it again from your computer."; }
    else cs.err = e instanceof ApiError && e.status === 0 ? "Cannot reach your computer right now." : (e as Error).message;
  }
  cs.loading = false; render();
}

function quotaStrip(): string {
  const plans = cs.ov?.quotas?.plans ?? [];
  const want = ["Claude", "Antigravity", "Codex"];
  return `<div class="cmp-quota" data-testid="companion-quota">${want.map((n) => { const p = plans.find((x) => x.label.toLowerCase() === n.toLowerCase()); const ok = p && p.status === "ok" && typeof p.fiveHourUsedPct === "number"; const pct = ok ? Math.round(p!.fiveHourUsedPct!) : null; const cls = pct == null ? "na" : pct >= 85 ? "hi" : pct >= 60 ? "mid" : ""; return `<div class="cmp-q"><b>${n}</b><div class="qbar ${cls}"><i style="width:${pct ?? 100}%"></i></div><span class="mono">${pct == null ? "n/a" : pct + "%"}</span></div>`; }).join("")}</div>`;
}
function itemCard(kind: "triage" | "artifact", id: string, title: string, sub: string): string {
  const dis = cs.readOnly ? "disabled" : "";
  return `<div class="cmp-item" data-testid="companion-item" data-id="${esc(id)}" data-kind="${kind}"><div class="cmp-it"><span class="badge vecto">${kind === "artifact" ? "Review" : "Needs OK"}</span><b>${esc(title)}</b></div>${sub ? `<div class="wc-s">${esc(sub)}</div>` : ""}
    <div class="cmp-act"><button class="btn-cta btn-ok" data-testid="companion-approve" data-act="cmp-act" data-a="approve" data-id="${esc(id)}" data-kind="${kind}" ${dis}>Approve</button><button class="btn-sec" data-testid="companion-changes" data-act="cmp-act" data-a="request_changes" data-id="${esc(id)}" data-kind="${kind}" ${dis}>Request Changes</button><button class="btn-sec btn-danger" data-testid="companion-reject" data-act="cmp-act" data-a="reject" data-id="${esc(id)}" data-kind="${kind}" ${dis}>Reject</button></div></div>`;
}

function render(): void {
  const root = document.getElementById("cmp-root"); if (!root) return;
  const c = cred();
  if (!c) {
    root.innerHTML = `<div class="cmp-wrap"><header class="cmp-head"><span class="cmp-mark">${MARK}<span>VectoCode</span></span><span class="badge dim">Companion</span></header>
      <section class="cmp-card" data-testid="companion-pair"><h1>Connect this phone</h1><p>On your computer, open <b>Settings &rarr; Phone Companion</b> and click <b>Connect my phone</b>. Then enter the 6-letter code or paste the link token here.</p>
        <label class="sr" for="cmp-code">Pairing code or token</label><input class="field mono" id="cmp-code" data-testid="companion-code" placeholder="6-letter code or link token" autocomplete="off" autocapitalize="characters" spellcheck="false">
        <button class="btn-cta" data-testid="companion-connect" data-act="cmp-connect">Connect</button>
        ${cs.err ? `<div class="cmp-err" role="alert">${esc(cs.err)}</div>` : ""}
        <div class="rev-note">The 6-letter code is read-only. Opening the full phone link lets you approve work and steer chats.</div></section></div>`;
    return;
  }
  const ov = cs.ov;
  const needs = ov?.needsOk ?? []; const arts = ov?.pendingArtifacts ?? []; const threads = ov?.activeThreads ?? [];
  root.innerHTML = `<div class="cmp-wrap"><header class="cmp-head"><span class="cmp-mark">${MARK}<span>VectoCode</span></span><span class="cmp-status"><i class="${ov ? "ok" : ""}"></i>${ov ? "Connected" : cs.loading ? "Connecting..." : "Offline"}</span><button class="btn-ghost btn-sm" data-act="cmp-refresh" aria-label="Refresh">${icon("refresh", 14)}</button><button class="btn-ghost btn-sm" data-testid="companion-disconnect" data-act="cmp-disconnect">Disconnect</button></header>
    ${cs.err ? `<div class="cmp-err" role="alert">${esc(cs.err)}</div>` : ""}
    ${cs.readOnly ? `<div class="note-box">Read-only. Paste the full token to approve things or steer.</div>` : ""}
    ${quotaStrip()}
    <section data-testid="companion-queue"><div class="rp-sec-label needs"><span>Needs OK</span><span class="n">${needs.length + arts.length}</span></div>
      ${needs.map((n) => itemCard("triage", n.id, n.title, n.summary ?? "")).join("")}${arts.map((a) => itemCard("artifact", a.id, a.title, `${a.kind ?? "preview"} waiting for your review`)).join("")}
      ${needs.length + arts.length ? "" : `<div class="empty-note">Nothing is waiting on you.</div>`}</section>
    <section data-testid="companion-threads"><div class="rp-sec-label"><span>Active chats</span><span class="n">${threads.length}</span></div>
      ${threads.map((t) => `<button class="cmp-thread ${cs.thread === t.id ? "on" : ""}" data-act="cmp-pick" data-id="${esc(t.id)}"><span class="dot6 ${t.status === "running" ? "blue" : t.status === "waiting" ? "amber" : "dim"}"></span><span class="ell">${esc(t.title)}</span><span class="badge">${esc(t.gear ?? "")}</span></button>`).join("") || `<div class="empty-note">No chats are open on your computer.</div>`}</section>
    <div class="cmp-spacer"></div>
    <div class="cmp-steer" data-testid="companion-steer"><label class="sr" for="cmp-thread">Chat to steer</label><select class="field" id="cmp-thread" aria-label="Chat to steer">${threads.map((t) => `<option value="${esc(t.id)}" ${t.id === cs.thread ? "selected" : ""}>${esc(t.title)}</option>`).join("") || '<option value="">No chats</option>'}</select>
      <div class="cmp-steer-row"><label class="sr" for="cmp-steer-text">Steering note</label><textarea class="field" id="cmp-steer-text" data-testid="companion-steer-text" rows="1" placeholder="Steer the coordinator" ${cs.readOnly ? "disabled" : ""}></textarea>
        <button class="btn-sec mic-btn" data-mic data-act="cmp-mic" aria-label="Dictate a steering note" aria-pressed="false" ${cs.readOnly ? "disabled" : ""}>${icon("mic", 15)}</button>
        <button class="btn-cta" data-testid="companion-steer-send" data-act="cmp-steer" ${cs.readOnly || cs.busy ? "disabled" : ""}>Send</button></div></div></div>`;
}

export function mountCompanion(): void {
  document.body.classList.add("companion");
  state.demo = new URLSearchParams(location.search).get("demo") === "1";
  document.getElementById("app")!.innerHTML = `<main class="cmp" id="cmp-root" data-testid="companion-view" aria-label="VectoCode phone companion"></main><div id="overlay-host"></div><div class="toasts" id="toasts" aria-live="polite"></div><div id="pop-host"></div>`;
  installDispatcher(document.body);
  takeFragmentToken();
  acts["cmp-connect"] = async () => {
    const v = $<HTMLInputElement>("#cmp-code")?.value.trim() ?? ""; if (!v) { toast("Enter the code or token from your computer.", true); return; }
    setCred(v.startsWith("vcc_") ? { kind: "token", value: v } : { kind: "code", value: v.toUpperCase() });
    cs.err = ""; await loadOverview();
    if (!cs.ov) { /* error text is already shown */ }
  };
  acts["cmp-disconnect"] = () => { setCred(null); cs.ov = null; cs.err = ""; render(); };
  acts["cmp-refresh"] = () => void loadOverview();
  acts["cmp-pick"] = (b) => { cs.thread = b.dataset.id!; render(); };
  acts["cmp-mic"] = (b) => { const t = $<HTMLTextAreaElement>("#cmp-steer-text"); if (t) toggleMic(b, t); };
  acts["cmp-act"] = async (b) => {
    if (focusGuard()) return;
    const action = b.dataset.a!, id = b.dataset.id!, kind = b.dataset.kind!;
    let note = "";
    if (action === "request_changes") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Send back" }); if (!n) return; note = n; }
    try {
      await capi("POST", `/api/companion/triage/${encodeURIComponent(id)}/action`, { action, note, ...(kind === "artifact" ? { kind: "artifact" } : {}) });
      toast(action === "approve" ? "Approved." : action === "reject" ? "Rejected." : "Sent back with your note.");
      await loadOverview(true);
    } catch (e) { if (e instanceof ApiError && e.status === 401) { cs.err = "Only the full token can approve things. Pair again and paste the token."; render(); } else toast((e as Error).message, true); }
  };
  acts["cmp-steer"] = async () => {
    const t = $<HTMLTextAreaElement>("#cmp-steer-text"); const sel = $<HTMLSelectElement>("#cmp-thread");
    const content = t?.value.trim() ?? ""; const threadId = sel?.value || cs.thread;
    if (!content) { toast("Type a steering note first.", true); return; }
    if (!threadId) { toast("There is no chat to steer right now.", true); return; }
    cs.busy = true; render();
    try { await capi("POST", "/api/companion/steer", { threadId, content }); toast("Sent to the coordinator."); cs.busy = false; await loadOverview(true); const n = $<HTMLTextAreaElement>("#cmp-steer-text"); if (n) n.value = ""; }
    catch (e) { cs.busy = false; render(); toast(e instanceof ApiError && e.status === 401 ? "Only the full token can steer." : (e as Error).message, true); }
  };
  document.addEventListener("change", (e) => { const t = e.target as HTMLSelectElement; if (t.id === "cmp-thread") cs.thread = t.value; });
  document.addEventListener("visibilitychange", () => { if (!document.hidden) void loadOverview(true); });
  render();
  void loadOverview();
  poll = window.setInterval(() => { if (cred() && !document.hidden) void loadOverview(true); }, 10000);
  void poll; void state; void emit; void on; void get; void post;
}

// ---------------- desktop side: Settings > Phone Companion ----------------
interface Pair { pairingCode: string; token: string; expiresAt: string; companionUrl: string }
let status: { paired: boolean; activeTokens: number; lastPairedAt: string | null; pairingCodeHint: string | null } | null = null;
let pairInfo: Pair | null = null;

export async function loadCompanionStatus(): Promise<void> {
  try { status = await get("/api/companion/status"); } catch { status = null; }
  emit("companion");
}

export function companionSettingsHtml(): string {
  const link = pairInfo ? `${location.origin}${pairInfo.companionUrl || "/?view=companion"}#token=${encodeURIComponent(pairInfo.token)}` : "";
  const exp = pairInfo ? new Date(pairInfo.expiresAt).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }) : "";
  return `<div class="hline-card" data-testid="companion-settings">
    <div class="hrow stack">
      <div style="display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap">
        <div class="txt">
          <div class="t">Phone Companion <span class="badge ${status?.paired ? "green" : "dim"}">${status?.paired ? "connected" : "off"}</span></div>
          <div class="s">Approve work, check your plan usage, and guide chats from your phone. Off until you connect a phone.${status ? ` ${status.activeTokens} active phone${status.activeTokens === 1 ? "" : "s"}.` : " Connecting needs the engine."}</div>
        </div>
        <div class="btn-row">
          <button type="button" class="btn-cta btn-sm" data-testid="companion-pair-btn" data-act="cmp-pair">Connect my phone</button>
          <button type="button" class="btn-ghost btn-sm btn-danger" data-testid="companion-revoke" data-act="cmp-revoke">Disconnect all</button>
        </div>
      </div>
      <ol class="guide-steps" data-testid="companion-guide">
        <li class="guide-step">Click <b>Connect my phone</b> to create a private one-time link and 6-letter code.</li>
        <li class="guide-step">Open that link on your phone over your home network or private tunnel.</li>
        <li class="guide-step">Approve work, check remaining limits, and guide your chats from anywhere.</li>
      </ol>
    </div>
    ${pairInfo ? `<div class="hrow stack" data-testid="companion-pair-result">
      <div class="txt"><div class="t">Your one-time phone code</div><div class="s">Shown once and expires ${esc(exp)}. Copy the phone link below for full approvals, or use this code for quick read-only viewing.</div></div>
      <div class="pair-code mono" data-testid="companion-pairing-code">${esc(pairInfo.pairingCode)}</div>
      <div class="btn-row" style="width:100%">
        <input class="field mono" id="cmp-link" readonly value="${esc(link)}" aria-label="Companion link" style="flex:1">
        <button type="button" class="btn-cta btn-sm" data-act="cmp-copy" data-from="cmp-link">Copy phone link</button>
        <a class="btn-sec btn-sm" style="display:inline-grid;place-items:center" href="${esc(link)}" target="_blank" rel="noopener" data-testid="companion-open">Open preview</a>
      </div>
      <details class="adv-fold">
        <summary>Advanced: approval token &amp; network details</summary>
        <div style="display:flex;flex-direction:column;gap:8px;margin-top:8px">
          <div class="btn-row" style="width:100%"><input class="field mono" id="cmp-token" readonly value="${esc(pairInfo.token)}" aria-label="Pairing token" data-testid="companion-token" style="flex:1"><button type="button" class="btn-sec btn-sm" data-act="cmp-copy" data-from="cmp-token">Copy token</button></div>
          <div class="rev-note">VectoCode stays strictly local on this computer and never opens public ports. To open the link on your phone, connect over your private network or tunnel (like Tailscale).</div>
        </div>
      </details>
      <div class="phone-frame"><iframe title="Phone companion preview" src="${esc(link)}&amp;preview=1" loading="lazy"></iframe></div>
    </div>` : ""}</div>`;
}

export function initCompanionSettings(): void {
  on("nav", () => { if (state.view === "settings") void loadCompanionStatus(); });
  on("companion", () => { if (state.view === "settings") emit("settings"); });
  acts["cmp-pair"] = async () => {
    try { pairInfo = await post<Pair>("/api/companion/pair", { label: "My Phone" }); await loadCompanionStatus(); toast("Phone paired. Keep the token private."); }
    catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Pairing needs the engine, which is not running." : (e as Error).message, true); }
  };
  acts["cmp-revoke"] = async () => {
    try { const r = await post<{ revokedCount: number }>("/api/companion/revoke"); pairInfo = null; await loadCompanionStatus(); toast(r.revokedCount ? `Revoked ${r.revokedCount} phone${r.revokedCount === 1 ? "" : "s"}.` : "No phones were paired."); }
    catch (e) { toast((e as Error).message, true); }
  };
  acts["cmp-copy"] = async (b) => {
    const el = document.getElementById(b.dataset.from!) as HTMLInputElement | null; if (!el) return;
    try { await navigator.clipboard.writeText(el.value); toast("Copied."); } catch { el.select(); toast("Press Ctrl+C to copy.", false); }
  };
}


