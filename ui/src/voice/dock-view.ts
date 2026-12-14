import { esc, icon } from "../dom";
import { localEngine } from "../local-voice";
import { audioReviewActive } from "../review-voice";
import { state } from "../state";
import type { TriageItem, VoiceBridge } from "../types";
import { showVisual, type VisualState } from "../voice-visual";
import type { VoiceCatalogController } from "./catalog";
import type { VoicePlanController } from "./plan-ui";
import { renderFeedIntoDock } from "./transcript";
import { fmtTimer, PROVIDERS, type Caption, type DockPosition, type PlaybackChoice, type SState, type VoiceConfig, type WorkspaceVoicePlan } from "./types";

const minimizer =
  '<svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M21 9V6a3 3 0 0 0-3-3H6a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3h5m3-8h7v7h-7z"/></svg>';
const hangup =
  '<svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 18c-2 0-2-3-1-5 3-6 17-6 20 0 1 2 1 5-1 5l-4-1a2 2 0 0 1-1-2v-2c-2-1-6-1-8 0v2a2 2 0 0 1-1 2Z"/></svg>';
const interruptIcon =
  '<svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M7 4v16M17 4v16"/></svg>';

export interface VoiceDockState {
  open: boolean;
  collapsed: boolean;
  speedPop: boolean;
  bubbleExpanded: boolean;
  originThreadId: string | null;
  originThreadTitle: string;
  feed: Caption[];
  interim: string;
  draft: string;
  lastActionLabel: string;
  setupNotice: string;
  busy: boolean;
  speakerOn: boolean;
  micMuted: boolean;
  recOn: boolean;
  pcmOn: boolean;
  level: number;
  wsOk: boolean;
  elapsedSec: number;
  bubblePos: DockPosition | null;
}

export interface VoiceDockHost {
  voice: VoiceDockState;
  cfg(): VoiceConfig | null;
  sstate(): SState;
  active(): boolean;
  starting(): boolean;
  stopping(): boolean;
  cancelStarting(): void;
  ownsCall(): boolean;
  sameOrigin(): boolean;
  bridgeInfo(): VoiceBridge;
  isRealtimeTransport(): boolean;
  originWorktree(): string;
  offerBrowser(): boolean;
  playback(): PlaybackChoice | null;
  decisionChoices(): TriageItem[];
  visibleVoicePlan(): WorkspaceVoicePlan | null;
  catalogUi: VoiceCatalogController;
  planUi: VoicePlanController;
}

export class VoiceDockView {
  private miniHost: HTMLElement | null = null;
  private dragSuppressUntil = 0;

  constructor(private readonly host: VoiceDockHost) {}

  dock(): HTMLElement | null {
    return document.getElementById("voice-dock");
  }

  bubble(): HTMLElement | null {
    return (this.miniHost ??= document.getElementById("voice-bubble"));
  }

  isDragSuppressed(): boolean {
    return Date.now() < this.dragSuppressUntil;
  }

  voiceRoute(): string {
    if (state.demo) return "Demo · microphone off";
    const transport = this.host.bridgeInfo().transport;
    const c = this.host.cfg();
    if (c?.provider === "local_whisper_piper") return "Local Whisper + " + localEngine(c);
    if (transport === "browser_fallback") return this.host.voice.recOn ? "Browser speech" : "Browser speech · opt-in";
    return PROVIDERS.find(([id]) => id === c?.provider)?.[1] ?? "Voice provider";
  }

  stateLabel(): string {
    const v = this.host.voice;
    if (this.host.stopping()) return "Ending voice…";
    if (!this.host.ownsCall()) return "Microphone off in this window.";
    if (audioReviewActive()) return "Review changes";
    if (v.busy || this.host.sstate() === "thinking") return "Thinking";
    if (this.host.sstate() === "speaking") return v.speakerOn ? "Speaking" : "Replies muted";
    if (this.host.sstate() === "interrupted") return "Interrupted";
    if (state.demo) return "Demo";
    if (v.micMuted) return "Muted";
    if (v.setupNotice && !v.recOn && !v.pcmOn) return "Microphone off";
    if (!v.recOn && !v.pcmOn) return "Starting microphone…";
    if (v.pcmOn && !v.wsOk && this.host.isRealtimeTransport()) return "Reconnecting…";
    return "Listening";
  }

  mode(): VisualState {
    const v = this.host.voice;
    if (!this.host.ownsCall() || this.host.stopping()) return "still";
    if (v.busy || this.host.sstate() === "thinking") return "thinking";
    if (this.host.sstate() === "speaking" && v.speakerOn) return "speaking";
    if (state.demo || v.micMuted || audioReviewActive()) return "still";
    if (v.setupNotice && !v.recOn && !v.pcmOn) return "still";
    return "listening";
  }

  isOutsideOriginChat(): boolean {
    if (!(this.host.voice.open || this.host.active())) return false;
    if (state.view !== "chat" || state.rpExpanded) return true;
    return !this.host.sameOrigin();
  }

  isStageExpanded(): boolean {
    const d = this.dock();
    const outside = this.isOutsideOriginChat() || !d || (this.host.active() && !this.host.ownsCall());
    return (this.host.voice.open || this.host.active()) && !outside && this.host.active() && !this.host.voice.collapsed;
  }

  voiceDockHtml(): string {
    const c = this.host.cfg();
    const v = this.host.voice;
    if (!this.host.active()) {
      return `<div class="vd-head">
      <span class="vd-spk">${this.host.starting() ? "Starting voice…" : state.demo ? "Demo · microphone off" : "Microphone off"}</span>
      <div class="vd-head-right">
        ${this.host.starting() ? "" : `<button type="button" class="btn-cta btn-sm" data-testid="voice-start" data-act="voice-start">${state.demo ? "Start demo" : c?.duplex === false ? "Start call" : "Start microphone"}</button>`}
        <button type="button" class="btn-sec btn-sm" data-act="voice-close">${this.host.starting() ? "Cancel" : "Close voice"}</button>
      </div></div>`;
    }
    if (v.collapsed) return this.voiceBubbleHtml(true);
    const choices = this.host.decisionChoices();
    const mic = v.micMuted ? "Unmute mic" : "Mute mic";
    const speaker = v.speakerOn ? "Mute replies" : "Enable spoken replies";
    return `<section class="voice-view${v.bubbleExpanded ? " with-transcript" : ""}" aria-label="Live voice">
    <header class="voice-top">
      <span class="voice-brand">${icon("wave", 17)}<span>Live voice</span></span>
      <span class="voice-route">${esc(this.voiceRoute())}</span>
      <span class="mono" data-testid="voice-timer">${fmtTimer(v.elapsedSec)}</span>
      <div class="voice-heading-tools">
        ${this.host.catalogUi.voiceControlsMenuHtml(false, this.host.playback())}
        <button class="voice-icon" data-testid="voice-collapse-toggle" data-act="voice-collapse" aria-label="Minimize voice" title="Minimize voice" aria-expanded="true">${minimizer}</button>
      </div>
    </header>
    <canvas class="voice-mark" aria-hidden="true" data-testid="voice-visual"></canvas>
    <div class="voice-phase" role="status"><i></i><span data-voice-phase>${this.stateLabel()}</span></div>
    <div class="voice-caption" data-feed aria-live="polite" aria-atomic="true" ${v.bubbleExpanded ? "hidden" : ""}>
      <p data-voice-user></p><p data-voice-reply></p>
    </div>
    <div class="voice-log" id="voice-log" role="log" aria-live="polite" aria-label="Live transcript" ${v.bubbleExpanded ? "" : "hidden"}></div>
    ${
      choices.length
        ? `<select id="voice-request" class="field" aria-label="Request to approve or reject with your next reply">
            <option value="">Choose a request to approve or reject</option>
            ${choices.map((item) => `<option value="${esc(item.id)}" data-review-token="${esc(item.reviewToken ?? "")}">${esc(item.title)} · ${esc(item.summary ?? "")} · ${esc(item.id)}</option>`).join("")}
          </select>`
        : ""
    }
    <div class="voice-note" role="status" ${v.setupNotice ? "" : "hidden"}><span></span>
      ${this.host.offerBrowser() ? '<button type="button" class="btn-sec btn-sm" data-act="voice-fallback-consent">Use browser speech</button>' : ""}
      <button type="button" class="btn-sec btn-sm" data-act="voice-settings">Voice settings</button></div>
    <div class="vd-action-status" data-testid="voice-action-status" ${v.lastActionLabel ? "" : "hidden"}>${esc(v.lastActionLabel)}</div>
    <div class="voice-controls">
      <button data-testid="voice-mute-mic" data-act="voice-mute-mic" aria-pressed="${v.micMuted}" aria-label="${mic}" title="${mic}">${icon(v.micMuted ? "micOff" : "mic", 17)}<span>${v.micMuted ? "Unmute" : "Mute"}</span></button>
      <button data-testid="voice-mute-agent" data-act="voice-mute" aria-pressed="${!v.speakerOn}" aria-label="${speaker}" title="${speaker}">${icon(v.speakerOn ? "speaker" : "speakerOff", 17)}</button>
      <button data-act="voice-barge" aria-label="Interrupt" title="Interrupt">${interruptIcon}<span>Interrupt</span></button>
      <button data-act="voice-bubble-expand" aria-expanded="${v.bubbleExpanded}" aria-controls="voice-log">${icon("transcript", 16)}<span>Transcript</span></button>
      <button class="voice-end" data-testid="voice-stop" data-act="voice-stop">${hangup}<span>End voice</span></button>
    </div>
    <div class="voice-form">
      <input autocomplete="off" id="voice-in" aria-label="Type a voice command" placeholder="Type a voice command…" value="${esc(v.draft)}">
      <button data-act="voice-send" aria-label="Send command" title="Send command" ${v.busy || !v.draft.trim() ? "disabled" : ""}>${icon("up", 16)}</button>
    </div>
    <div class="voice-destination ${this.host.visibleVoicePlan() && state.rpTab === "voice" && state.rpOpen && !state.transcriptViewer ? "plan-visible" : ""}">
      <span translate="no">${esc(v.originThreadTitle)}</span><span translate="no">${esc(this.host.originWorktree())}</span>${this.host.planUi.planLinkHtml()}</div>
    ${this.host.planUi.voicePromptsHtml()}
    ${
      !state.demo && !this.host.visibleVoicePlan()
        ? `<details class="voice-examples"><summary>Talk across projects</summary>
            <p translate="no">“Tell task Checkout in project Store to check retries, and tell task Docs to verify links.”</p>
            <p translate="no">“Fleet with independent review, tell task Checkout to check retries.”</p>
            <p>Say Spark for one model or Lead for a lead model. Say Fleet to review team assignments.</p>
            <p translate="no">“Change step two to check only the setup guide.”</p></details>`
        : ""
    }
  </section>`;
  }

  voiceBubbleHtml(inChat = false): string {
    const v = this.host.voice;
    const mic = v.micMuted ? "Unmute mic" : "Mute mic";
    const speaker = v.speakerOn ? "Mute replies" : "Enable spoken replies";
    const origin = esc(v.originThreadTitle);
    const title = `Return to ${origin}`;
    return `<div class="voice-mini" role="group" aria-label="Live voice">
    <button type="button" class="voice-grip" data-act="voice-reset-dock" data-voice-drag aria-label="Move voice dock with arrow keys. Press Enter to reset." title="Drag to move. Click to reset."><canvas class="voice-mark" aria-hidden="true"></canvas></button>
    <button class="vb-origin" data-act="voice-return-origin" aria-label="${title}" title="${title}">
      <strong>${origin}</strong><small><span data-voice-phase>${this.stateLabel()}</span><span data-testid="voice-bubble-timer">${fmtTimer(v.elapsedSec)}</span></small>
    </button>
    <div class="vb-acts">
      <button data-act="voice-mute-mic" aria-pressed="${v.micMuted}" aria-label="${mic}" title="${mic}">${icon(v.micMuted ? "micOff" : "mic", 16)}</button>
      <button data-act="voice-mute" aria-pressed="${!v.speakerOn}" aria-label="${speaker}" title="${speaker}">${icon(v.speakerOn ? "speaker" : "speakerOff", 16)}</button>
      ${this.host.catalogUi.voiceControlsMenuHtml(true, this.host.playback())}
      ${
        inChat
          ? `<button data-act="voice-collapse" data-testid="voice-collapse-toggle" aria-label="Expand voice" title="Expand voice" aria-expanded="false">${icon("expand", 16)}</button>`
          : `<button data-act="voice-return-origin" aria-label="Return to chat" title="Return to chat">${icon("expand", 16)}</button>`
      }
      <button class="voice-end" data-act="voice-stop" aria-label="End voice" title="End voice">${hangup}</button>
    </div>
    ${this.host.planUi.inlineBannerActive() ? "" : this.host.planUi.planLinkHtml()}
    ${inChat && !v.originThreadId ? '<div class="voice-draft-caption" role="status" translate="no"></div>' : ""}
  </div>`;
  }

  paintFeed(): void {
    const v = this.host.voice;
    renderFeedIntoDock(this.dock(), {
      feed: v.feed,
      interim: v.interim,
      setupNotice: v.setupNotice,
      micMuted: v.micMuted,
      demo: state.demo,
      stateLabel: this.stateLabel(),
    });
  }

  paintState(): void {
    const d = this.dock();
    const st = this.host.sstate();
    const liveNow = this.host.active() || this.host.starting();
    if (d) {
      d.dataset.state = st;
      d.dataset.active = String(this.host.active());
    }
    const surface = this.host.active() ? (d && !d.hidden ? d : this.bubble()) : null;
    const phase = surface?.querySelector<HTMLElement>("[data-voice-phase]");
    if (phase) phase.textContent = this.stateLabel();
    const route = surface?.querySelector<HTMLElement>(".voice-route");
    if (route) route.textContent = this.voiceRoute();
    const canvas = surface?.querySelector<HTMLCanvasElement>(".voice-mark") ?? null;
    if (canvas) canvas.dataset.mode = this.mode();
    showVisual(canvas, this.mode(), () => this.host.voice.level);
    document.querySelectorAll<HTMLElement>("[data-voice-live]").forEach((b) => {
      b.classList.toggle("live", liveNow);
      b.dataset.state = st;
      b.title = liveNow ? "Stop Voice" : state.demo ? "Start voice demo" : "Start voice with microphone";
      b.setAttribute("aria-label", b.title);
    });
    document.querySelectorAll<HTMLButtonElement>('[data-act="voice-mute-mic"]').forEach((b) => {
      b.disabled = state.demo || !this.host.ownsCall();
    });
    if (this.host.active() && d && !d.hidden) this.paintFeed();
  }

  positionDock(el: HTMLElement): void {
    const pos = this.host.voice.bubblePos;
    el.classList.toggle("floating", !!pos);
    if (!pos) {
      el.style.removeProperty("left");
      el.style.removeProperty("top");
      return;
    }
    const rect = el.getBoundingClientRect();
    const left = Math.max(8, Math.min(pos.left, window.innerWidth - rect.width - 8));
    const top = Math.max(8, Math.min(pos.top, window.innerHeight - rect.height - 8));
    el.style.left = `${Math.round(left)}px`;
    el.style.top = `${Math.round(top)}px`;
  }

  wireDockDrag(el: HTMLElement): void {
    if (el.dataset.dragWired) return;
    el.dataset.dragWired = "1";
    let drag: { id: number; x: number; y: number; origin: DockPosition; moved: boolean } | null = null;
    const place = (position: DockPosition) => {
      this.host.voice.bubblePos = position;
      this.positionDock(el);
    };
    el.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || drag || !(e.target as HTMLElement).closest("[data-voice-drag]")) return;
      const { left, top } = el.getBoundingClientRect();
      drag = { id: e.pointerId, x: e.clientX, y: e.clientY, origin: { left, top }, moved: false };
      (e.target as HTMLElement).closest<HTMLElement>("[data-voice-drag]")?.setPointerCapture?.(e.pointerId);
    });
    window.addEventListener("pointermove", (e) => {
      if (!drag || e.pointerId !== drag.id || el.hidden) return;
      const dx = e.clientX - drag.x,
        dy = e.clientY - drag.y;
      if (!drag.moved && Math.hypot(dx, dy) < 5) return;
      drag.moved = true;
      el.classList.add("dragging");
      place({ left: drag.origin.left + dx, top: drag.origin.top + dy });
    });
    const finish = (event?: PointerEvent) => {
      if (!drag || (event && event.pointerId !== drag.id)) return;
      if (drag.moved) this.dragSuppressUntil = Date.now() + 250;
      drag = null;
      el.classList.remove("dragging");
    };
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
    window.addEventListener("blur", () => finish());
    el.addEventListener("keydown", (e) => {
      if (!(e.target as HTMLElement).closest("[data-voice-drag]")) return;
      const steps: Partial<Record<string, [number, number]>> = {
        ArrowLeft: [-16, 0],
        ArrowRight: [16, 0],
        ArrowUp: [0, -16],
        ArrowDown: [0, 16],
      };
      const step = steps[e.key];
      if (!step) return;
      e.preventDefault();
      const { left, top } = el.getBoundingClientRect();
      place({ left: left + step[0], top: top + step[1] });
    });
  }

  private seatBubble(b: HTMLElement): void {
    const layer = document.getElementById("settings-layer");
    const center = document.getElementById("center");
    const host = document.getElementById("comp-host");
    const settings = (state.view === "settings" || state.view === "extensions") && layer && !layer.hidden;
    const expanded = !settings && state.rpExpanded && state.view === "chat";
    const parent = settings ? layer : expanded ? document.getElementById("rp") : host?.parentElement ?? center;
    if (!parent || b.parentNode === parent) return;
    this.host.voice.bubblePos = null;
    const before = settings ? null : expanded ? document.getElementById("rp-body") : host ?? parent.firstChild;
    parent.insertBefore(b, before);
  }

  private displaySurface(el: HTMLElement, html: string): void {
    const focused = document.activeElement;
    const control = focused instanceof HTMLElement && el.contains(focused) ? focused : null;
    const input = control instanceof HTMLInputElement && control.id === "voice-in" ? control : null;
    const selected = el.querySelector<HTMLSelectElement>("#voice-request")?.selectedOptions[0];
    const old = el.querySelector<HTMLCanvasElement>(".voice-mark");
    const mini = !!el.querySelector(".voice-mini");
    const offset = el.scrollTop;
    const oldLog = el.querySelector<HTMLElement>(".voice-log:not([hidden])");
    const logPinned = !oldLog || oldLog.scrollHeight - oldLog.scrollTop - oldLog.clientHeight < 64;
    const logTop = oldLog?.scrollTop ?? 0;
    const voicesTop = el.querySelector(".vsp-speakers")?.scrollTop;
    const popupTop = el.querySelector(".vd-speed-pop")?.scrollTop;
    const examples = el.querySelector<HTMLDetailsElement>(".voice-examples");
    el.innerHTML = html;
    const newLog = el.querySelector<HTMLElement>(".voice-log:not([hidden])");
    if (newLog) {
      newLog.dataset.pinned = logPinned ? "1" : "0";
      newLog.dataset.prevTop = String(logTop);
    }
    const example = el.querySelector<HTMLDetailsElement>(".voice-examples");
    if (example && examples?.open) example.open = true;
    const speakers = el.querySelector<HTMLElement>(".vsp-speakers");
    if (speakers) {
      const picked = speakers.querySelector<HTMLElement>(".vsp-speaker:has(input:checked)");
      if (voicesTop !== undefined) speakers.scrollTop = voicesTop;
      else if (picked) speakers.scrollTop = picked.offsetTop - (speakers.clientHeight - picked.offsetHeight) / 2;
      const popup = el.querySelector<HTMLElement>(".vd-speed-pop");
      if (popup && popupTop) popup.scrollTop = popupTop;
    }
    const canvas = el.querySelector<HTMLCanvasElement>(".voice-mark");
    if (old && canvas && mini === !!el.querySelector(".voice-mini")) canvas.replaceWith(old);
    if (selected) {
      const select = el.querySelector<HTMLSelectElement>("#voice-request");
      if (select && Array.from(select.options).some((o) => o.value === selected.value && o.dataset.reviewToken === selected.dataset.reviewToken)) {
        select.value = selected.value;
      }
    }
    el.scrollTop = offset;
    if (control) {
      const selector = control.id ? "#" + CSS.escape(control.id) : control.dataset.act ? `[data-act="${CSS.escape(control.dataset.act)}"]` : "";
      const next = selector && el.querySelector<HTMLElement>(selector);
      if (next && !next.matches(":disabled")) next.focus({ preventScroll: true });
      if (input && next instanceof HTMLInputElement) next.setSelectionRange(input.selectionStart, input.selectionEnd);
    }
  }

  paint(): void {
    const d = this.dock(),
      b = this.bubble();
    const v = this.host.voice;
    if (!this.host.active() && v.open && this.isOutsideOriginChat()) {
      if (this.host.starting()) this.host.cancelStarting();
      v.open = false;
    }
    const show = v.open || this.host.active();
    const outside = this.isOutsideOriginChat() || !d || (this.host.active() && !this.host.ownsCall());
    const inline = show && !outside;
    const expanded = inline && this.host.active() && !v.collapsed;
    if (d) {
      d.hidden = !inline;
      d.classList.toggle("on", inline);
      d.classList.toggle("voice-stage", expanded);
      d.classList.toggle("collapsed", inline && this.host.active() && v.collapsed);
      if (inline) {
        this.displaySurface(d, this.voiceDockHtml());
        if (d.classList.contains("collapsed")) this.wireDockDrag(d);
        else v.bubblePos = null;
        this.positionDock(d);
      } else d.replaceChildren();
    }
    if (b) {
      const visible = show && outside && !this.host.stopping();
      b.hidden = !visible;
      b.classList.toggle("on", visible);
      if (visible) {
        this.seatBubble(b);
        this.displaySurface(b, this.voiceBubbleHtml());
        this.wireDockDrag(b);
        this.positionDock(b);
      } else {
        b.replaceChildren();
        if (b.parentElement?.id !== "app") document.getElementById("app")?.append(b);
      }
    }
    if (v.speedPop) {
      this.host.catalogUi.alignPlaybackMenu();
      requestAnimationFrame(() => {
        if (this.host.voice.speedPop) this.host.catalogUi.alignPlaybackMenu();
      });
    }
    this.host.planUi.renderBanner();
    this.paintState();
  }
}
