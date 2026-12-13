import { esc, icon, MARK, $, lsGet, lsSet } from "./dom";
import { modeLabel } from "./modes";
import { state, toast, on, emit } from "./state";
import { api, ApiError, get, post } from "./api";
import { acts, installDispatcher } from "./actions";
import { stopMic, toggleMic } from "./mic";
import { focusGuard } from "./guard";
import { askText, confirmBox } from "./overlays";

export const isCompanion = (): boolean => new URLSearchParams(location.search).get("view") === "companion" || /\/companion\/?$/.test(location.pathname);

// ---------------- phone side ----------------
interface Overview {
  needsOk: { id: string; reviewToken?: string; projectId?: string; threadId?: string; title: string; summary?: string; bucket?: string; status?: string }[];
  pendingArtifacts: { id: string; version: number; title: string; kind?: string; threadId?: string; status?: string }[];
  activeThreads: { id: string; title: string; gear?: string; status?: string; updatedAt?: string }[];
  quotas?: { plans: { label: string; status: string; fiveHourUsedPct: number | null; weeklyUsedPct?: number | null }[] };
}
const cs: { ov: Overview | null; err: string; busy: boolean; thread: string; loading: boolean; readOnly: boolean } = { ov: null, err: "", busy: false, thread: "", loading: false, readOnly: false };
let poll: number | undefined;
const drafts = new Map<string, string>();
let refresh = 0;
let session = 0;

function disconnect(message = ""): void {
  ++session;
  ++refresh;
  stopMic(true);
  drafts.clear();
  setCred(null);
  Object.assign(cs, { ov: null, err: message, busy: false, thread: "", loading: false, readOnly: false });
  render();
}

function selectChat(id: string): void {
  if (cs.thread !== id) stopMic(true);
  cs.thread = id;
  if (id && cs.err.startsWith("The selected chat")) cs.err = "";
  render();
}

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
  const current = cred();
  const request = ++refresh;
  if (!current) { render(); return; }
  cs.readOnly = current.kind === "code";
  if (!quiet) { cs.loading = true; render(); }
  try {
    const overview = await capi<Overview>("GET", "/api/companion/overview");
    if (request !== refresh || current.value !== cred()?.value) return;
    cs.ov = overview;
    cs.err = "";
    if (cs.thread && !overview.activeThreads.some((t) => t.id === cs.thread)) {
      stopMic(true);
      cs.thread = "";
      cs.err = "The selected chat is unavailable. Choose a chat to continue.";
    }
  } catch (e) {
    if (request !== refresh || current.value !== cred()?.value) return;
    if (e instanceof ApiError && e.status === 401) {
      disconnect("This phone is not connected any more. Pair it again from your computer.");
      return;
    }
    cs.err = e instanceof ApiError && e.status === 0 ? "Cannot reach your computer right now." : (e as Error).message;
  }
  cs.loading = false; render();
}

function quotaStrip(): string {
  const plans = cs.ov?.quotas?.plans ?? [];
  const want = ["Claude", "Antigravity", "Codex"];
  return `<div class="cmp-quota" data-testid="companion-quota">${want.map((n) => { const p = plans.find((x) => x.label.toLowerCase() === n.toLowerCase()); const ok = p && p.status === "ok" && typeof p.fiveHourUsedPct === "number"; const pct = ok ? Math.round(p!.fiveHourUsedPct!) : null; const cls = pct == null ? "na" : pct >= 85 ? "hi" : pct >= 60 ? "mid" : ""; return `<div class="cmp-q"><b>${n}</b><div class="qbar ${cls}"><i style="width:${pct ?? 0}%"></i></div><span class="mono">${pct == null ? "n/a" : pct + "%"}</span></div>`; }).join("")}</div>`;
}
function itemCard(kind: "triage" | "artifact", id: string, title: string, sub: string, version?: number, reviewToken?: string): string {
  const dis = cs.readOnly || (kind === "artifact" && !version) ? "disabled" : "";
  return `<div class="cmp-item" data-testid="companion-item" data-review-token="${esc(reviewToken ?? "")}" data-version="${esc(version ?? "")}" data-id="${esc(id)}" data-kind="${kind}"><div class="cmp-it"><span class="badge vecto">${kind === "artifact" ? "Review" : "Needs OK"}</span><b>${esc(title)}</b></div>${sub ? `<div class="wc-s">${esc(sub)}</div>` : ""}
    <div class="cmp-act"><button class="btn-cta btn-ok" data-testid="companion-approve" data-act="cmp-act" data-a="approve" data-id="${esc(id)}" data-kind="${kind}" ${reviewToken === "unavailable" ? "disabled" : dis}>Approve</button><button class="btn-sec" data-testid="companion-changes" data-act="cmp-act" data-a="request_changes" data-id="${esc(id)}" data-kind="${kind}" ${dis}>Request changes</button><button class="btn-sec btn-danger" data-testid="companion-reject" data-act="cmp-act" data-a="reject" data-id="${esc(id)}" data-kind="${kind}" ${dis}>Reject</button></div></div>`;
}

function render(): void {
  const root = document.getElementById("cmp-root"); if (!root) return;
  const c = cred();
  if (!c) {
    root.innerHTML = `<div class="cmp-wrap"><header class="cmp-head"><span class="cmp-mark">${MARK}</span><span class="badge dim">Companion</span></header>
      <section class="cmp-card" data-testid="companion-pair"><h1>Connect this phone</h1><p>On your computer, open <b>Settings &rarr; Phone Companion</b> and click <b>Connect my phone</b>. Then enter the 6-letter code or paste the link token here.</p>
        <label class="sr" for="cmp-code">Pairing code or token</label><input class="field mono" id="cmp-code" data-testid="companion-code" placeholder="6-letter code or link token" autocomplete="off" autocapitalize="characters" spellcheck="false">
        <button class="btn-cta" data-testid="companion-connect" data-act="cmp-connect">Connect</button>
        ${cs.err ? `<div class="cmp-err" role="alert">${esc(cs.err)}</div>` : ""}
        <div class="rev-note">The 6-letter code is read-only. Opening the full phone link lets you approve work and steer chats.</div></section></div>`;
    return;
  }
  const ov = cs.ov;
  const needs = ov?.needsOk ?? []; const arts = ov?.pendingArtifacts ?? []; const threads = ov?.activeThreads ?? [];
  // Keep the text field mounted across background updates. Replacing it
  // interrupts a phone keyboard, a composing IME or an active dictation.
  if (!root.querySelector("#cmp-overview")) {
    root.innerHTML = `<div class="cmp-wrap"><div id="cmp-overview" style="display:contents"></div>
    <div class="cmp-steer" data-testid="companion-steer"><label class="sr" for="cmp-thread">Chat to steer</label><select class="field" id="cmp-thread" aria-label="Chat to steer"></select>
      <div class="cmp-steer-row"><label class="sr" for="cmp-steer-text">Steering note</label><div class="spoken-editor"><textarea class="field" id="cmp-steer-text" data-testid="companion-steer-text" rows="1" placeholder="Steer the coordinator"></textarea><button type="button" class="field-mic" data-mic data-act="cmp-mic" aria-label="Dictate a steering note" aria-pressed="false">${icon("mic", 15)}</button></div>
        <button class="btn-cta" data-testid="companion-steer-send" data-act="cmp-steer">Send</button></div></div></div>`;
  }
  const target = $<HTMLSelectElement>("#cmp-thread")!;
  const options = '<option value="">Choose a chat</option>' + threads.map((t) =>
    `<option value="${esc(t.id)}">${esc(t.title)}</option>`).join("");
  if (target.innerHTML !== options) target.innerHTML = options;
  target.value = cs.thread;
  const field = $<HTMLTextAreaElement>("#cmp-steer-text")!;
  if (field.dataset.thread !== cs.thread) {
    field.dataset.thread = cs.thread;
    field.value = drafts.get(cs.thread) ?? "";
  }
  field.disabled = cs.readOnly || !cs.thread;
  $<HTMLButtonElement>('[data-act="cmp-mic"]')!.disabled = field.disabled;
  $<HTMLButtonElement>('[data-act="cmp-steer"]')!.disabled = field.disabled || cs.busy;
  document.getElementById("cmp-overview")!.innerHTML = `<header class="cmp-head"><span class="cmp-mark">${MARK}</span><span class="cmp-status"><i class="${ov ? "ok" : ""}"></i>${ov ? "Connected" : cs.loading ? "Connecting..." : "Offline"}</span><button class="btn-ghost btn-sm" data-act="cmp-refresh" aria-label="Refresh">${icon("refresh", 14)}</button><button class="btn-ghost btn-sm" data-testid="companion-disconnect" data-act="cmp-disconnect">Disconnect</button></header>
    ${cs.err ? `<div class="cmp-err" role="alert">${esc(cs.err)}</div>` : ""}
    ${cs.readOnly ? `<div class="note-box">Read-only. Paste the full token to approve things or steer.</div>` : ""}
    ${quotaStrip()}
    <section data-testid="companion-queue"><div class="rp-sec-label needs"><span>Needs OK</span><span class="n">${needs.length + arts.length}</span></div>
      ${needs.map((n) => itemCard("triage", n.id, n.title, [n.summary, n.reviewToken === "unavailable" ? "Check the working copy on desktop." : n.reviewToken ? "Revision " + n.reviewToken.slice(0,8) : ""].filter(Boolean).join(" · "), undefined, n.reviewToken)).join("")}${arts.map((a) => itemCard("artifact", a.id, a.title, `${a.kind ?? "preview"} · ${a.version ? "Version " + a.version : "Refresh for version"}`, a.version)).join("")}
      ${needs.length + arts.length ? "" : `<div class="empty-note">Nothing is waiting on you.</div>`}</section>
    <section data-testid="companion-threads"><div class="rp-sec-label"><span>Active chats</span><span class="n">${threads.length}</span></div>
      ${threads.map((t) => `<button class="cmp-thread ${cs.thread === t.id ? "on" : ""}" data-act="cmp-pick" data-id="${esc(t.id)}"><span class="dot6 ${t.status === "running" ? "blue" : t.status === "waiting" ? "amber" : "dim"}"></span><span class="ell">${esc(t.title)}</span><span class="badge">${esc(modeLabel(t.gear ?? ""))}</span></button>`).join("") || `<div class="empty-note">No chats are open on your computer.</div>`}</section>
    <div class="cmp-spacer"></div>`;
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
  };
  acts["cmp-disconnect"] = () => disconnect();
  acts["cmp-refresh"] = () => void loadOverview();
  acts["cmp-pick"] = (b) => selectChat(b.dataset.id!);
  acts["cmp-mic"] = (b) => {
    const field = $<HTMLTextAreaElement>("#cmp-steer-text");
    const target = cs.thread;
    if (field && !field.disabled) toggleMic(b, field, undefined, () => field.isConnected && target === cs.thread);
  };
  acts["cmp-act"] = async (b) => {
    if (focusGuard() || cs.readOnly) return;
    const started = session;
    const action = b.dataset.a!, id = b.dataset.id!, kind = b.dataset.kind!;
    const reviewToken = b.closest<HTMLElement>("[data-review-token]")?.dataset.reviewToken || undefined;
    const expectedVersion = Number(b.closest<HTMLElement>("[data-version]")?.dataset.version);
    let note = "";
    if (action === "request_changes") { const n = await askText("What should change?", "Describe what needs to change", { multiline: true, okLabel: "Send back" }); if (!n) return; note = n; }
    if (started !== session) return;
    try {
      await capi("POST", `/api/companion/triage/${encodeURIComponent(id)}/action`, { action, note, ...(kind === "artifact" ? { kind: "artifact", expectedVersion } : { reviewToken }) });
      if (started !== session) return;
      toast(action === "approve" ? "Approved." : action === "reject" ? "Rejected." : "Sent back with your note.");
      await loadOverview(true);
    } catch (e) {
      if (started !== session) return;
      toast((e as Error).message, true);
      await loadOverview(true);
    }
  };
  acts["cmp-steer"] = async () => {
    if (cs.readOnly || cs.busy) return;
    const started = session;
    const field = $<HTMLTextAreaElement>("#cmp-steer-text")!;
    const threadId = cs.thread;
    const content = field.value.trim();
    if (!threadId || field.dataset.thread !== threadId) { toast("Choose a chat first.", true); return; }
    if (!content) { toast("Type a steering note first.", true); return; }
    stopMic(true);
    cs.busy = true; render();
    try {
      await capi("POST", "/api/companion/steer", { threadId, content });
      if (started !== session) return;
      if (drafts.get(threadId)?.trim() === content) {
        drafts.delete(threadId);
        if (cs.thread === threadId) field.value = "";
      }
      toast("Queued for the coordinator.");
    } catch (e) {
      if (started !== session) return;
      toast((e as Error).message, true);
    }
    cs.busy = false; render();
    await loadOverview(true);
  };
  document.addEventListener("input", (e) => {
    const field = e.target as HTMLTextAreaElement;
    if (field.id === "cmp-steer-text" && cs.thread) drafts.set(cs.thread, field.value);
  });
  document.addEventListener("change", (e) => {
    const t = e.target as HTMLSelectElement;
    if (t.id === "cmp-thread") selectChat(t.value);
  });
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
let pairing = false;
let phoneRequest = 0;

export async function loadCompanionStatus(): Promise<void> {
  const request = ++phoneRequest;
  const next = await get<NonNullable<typeof status>>("/api/companion/status").catch(() => null);
  if (request !== phoneRequest) return;
  status = next;
  if (status && !status.paired) pairInfo = null;
  emit("companion");
}

export function companionSettingsHtml(): string {
  const link = pairInfo ? `${location.origin}${pairInfo.companionUrl || "/?view=companion"}#token=${encodeURIComponent(pairInfo.token)}` : "";
  const exp = pairInfo ? new Date(pairInfo.expiresAt).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }) : "";
  const active = status?.activeTokens ?? 0;
  const title = !status ? "Pairing status unavailable" : active ? `${active} active ${active===1 ? "link" : "links"}` : "No active phone links";
  return `<div data-testid="companion-settings">
    <div class="set-service">
      <div class="set-service-icon">${icon("phone",32)}</div>
      <div><strong>${title}</strong><p>${status ? "Each link expires after 24 hours. Disconnect all to revoke access sooner." : "Connect to the engine and reopen Settings to check access."}</p></div>
      <div class="btn-row">
        <button type="button" class="btn-cta" data-testid="companion-pair-btn" data-act="cmp-pair" ${!status || pairing ? "disabled" : ""}>${pairing ? "Working…" : active ? "Create another link" : "Connect my phone"}</button>
        <button type="button" class="btn-ghost btn-danger" data-testid="companion-revoke" data-act="cmp-revoke" ${pairing ? "disabled" : ""} ${active || pairInfo ? "" : "hidden"}>Disconnect all</button>
      </div>
    </div>
    <div class="setting-group" data-testid="companion-guide">
      <h3>How to connect</h3>
      <div class="set-link-row">${icon("globe",18)}<div><strong>Use a private connection</strong>
        <p>Your phone needs a private route to this computer. A localhost address works on this device only.</p></div></div>
      <div class="set-link-row">${icon("lock",18)}<div><strong>Choose what the phone can do</strong>
        <p>Enter the six-character code for read-only access. Open the private link to approve work and steer chats.</p></div></div>
    </div>

    ${pairInfo ? `<div class="hrow stack" data-testid="companion-pair-result">
      <div class="txt"><div class="t">Read-only pairing code</div><div class="s">Expires ${esc(exp)}. Keep the full phone link private. Anyone with it can approve work.</div></div>
      <div class="pair-code mono" data-testid="companion-pairing-code">${esc(pairInfo.pairingCode)}</div>
      <div class="btn-row" style="width:100%">
        <input class="field mono" type="password" id="cmp-link" readonly autocomplete="off" value="${esc(link)}" aria-label="Companion link" style="flex:1">
        <button type="button" class="btn-cta btn-sm" data-act="cmp-copy" data-from="cmp-link">Copy phone link</button>
        <a class="btn-sec btn-sm" style="display:inline-grid;place-items:center" href="${esc(link)}" target="_blank" rel="noopener" data-testid="companion-open">Open preview</a>
      </div>
      <details class="adv-fold">
        <summary>Approval token and network details</summary>
        <div style="display:flex;flex-direction:column;gap:8px;margin-top:8px">
          <div class="btn-row" style="width:100%"><input class="field mono" id="cmp-token" readonly value="${esc(pairInfo.token)}" aria-label="Pairing token" data-testid="companion-token" style="flex:1"><button type="button" class="btn-sec btn-sm" data-act="cmp-copy" data-from="cmp-token">Copy token</button></div>
          <div class="rev-note">VectoCode stays strictly local on this computer and never opens public ports. To open the link on your phone, connect over your private network or tunnel (like Tailscale).</div>
        </div>
      </details>
      <div class="phone-frame"><iframe title="Phone companion preview" src="${esc(link)}&amp;preview=1" loading="lazy"></iframe></div>
    </div>` : ""}</div>`;
}

export function initCompanionSettings(): void {
  on("nav", () => {
    if (state.view === "settings") void loadCompanionStatus();
    else pairInfo = null;
  });
  on("companion", () => { if (state.view === "settings") emit("settings"); });
  acts["cmp-pair"] = async () => {
    if (pairing || !status) return;
    pairing = true;
    emit("companion");
    try {
      const result = await post<Pair>("/api/companion/pair", { label: "My Phone" });
      if (state.view === "settings") pairInfo = result;
      await loadCompanionStatus();
      toast("Phone link created. Keep it private.");
    }
    catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Pairing needs the engine, which is not running." : (e as Error).message, true); }
    finally { pairing = false; emit("companion"); }
  };
  acts["cmp-revoke"] = async () => {
    if (pairing || !await confirmBox("Disconnect all phones?", "All current pairing codes and phone links will stop working.", "Disconnect all")) return;
    pairing = true;
    emit("companion");
    try { const r = await post<{ revokedCount: number }>("/api/companion/revoke"); pairInfo = null; await loadCompanionStatus(); toast(r.revokedCount ? `Revoked ${r.revokedCount} phone${r.revokedCount === 1 ? "" : "s"}.` : "No phones were paired."); }
    catch (e) { toast((e as Error).message, true); }
    finally { pairing = false; emit("companion"); }
  };
  acts["cmp-copy"] = async (b) => {
    const el = document.getElementById(b.dataset.from!) as HTMLInputElement | null; if (!el) return;
    try { await navigator.clipboard.writeText(el.value); toast("Copied."); } catch { el.select(); toast("Press Ctrl+C to copy.", false); }
  };
}


