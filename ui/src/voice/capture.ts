import { setPcmMicMuted, startPcmCapture, stopPcmCapture } from "../audio-pcm";
import { getLang } from "../i18n";
import { micSupported, stopMic } from "../mic";
import { micLevel, micOff, micOn } from "../mic-feedback";
import { syncVoiceReview } from "../review-voice";
import { emit, state, toast } from "../state";
import type { VoiceBridge } from "../types";
import type { OriginOptions } from "./client-actions";
import { inTtsDecayWindow, isLikelySpeakerEcho } from "./transcript";
import type { SState, VoiceConfig } from "./types";

export interface VoiceCommandTarget {
  projectId: string;
  threadId?: string;
  gear: OriginOptions["gear"];
  triageItemId?: string;
  reviewToken?: string;
  target?: {
    sessionId: string;
    worktree: string;
    model?: string;
    effort?: string;
    shieldMode?: string;
  };
}

export interface VoiceCaptureHost {
  cfg(): VoiceConfig | null;
  sstate(): SState;
  ownsCall(): boolean;
  sameOrigin(): boolean;
  mayCapture(): boolean;
  isRealtimeTransport(): boolean;
  bridgeInfo(): VoiceBridge;
  ownedSession(): string | null;
  originThreadId(): string | null;
  originProjectId(): string | null;
  originWorktree(): string;
  originOptions(): OriginOptions | null;
  isCollapsed(): boolean;
  isSpeakerOn(): boolean;
  isHold(): boolean;
  setHold(v: boolean): void;
  setMicMuted(v: boolean): void;
  setInterim(v: string): void;
  setSetupNotice(v: string): void;
  setHeard(v: boolean): void;
  isRecOn(): boolean;
  setRecOn(v: boolean): void;
  isPcmOn(): boolean;
  setPcmOn(v: boolean): void;
  setLevel(lvl: number): void;
  resetBargeStreak(): void;
  setLocalState(s: SState): void;
  bargeIn(auto?: boolean): void;
  sendWsJson(payload: Record<string, unknown>): boolean;
  sendWsBinary(buf: ArrayBuffer): boolean;
  dispatch(text: string, target: VoiceCommandTarget): Promise<boolean>;
  paint(): void;
  paintFeed(): void;
  paintState(): void;
}

export class VoiceCaptureController {
  private rec: any = null;
  private recLevelTimer: number | undefined;
  private inputEpoch = 0;
  public offerBrowser = false;

  constructor(private readonly host: VoiceCaptureHost) {}

  bumpEpoch(): void {
    ++this.inputEpoch;
  }

  finishManualTurn(): void {
    if (!this.host.isHold()) return;
    this.host.setHold(false);
    this.host.setMicMuted(true);
    this.host.setInterim("");
    this.stopAudioInput();
    this.host.paint();
  }

  startRec(): void {
    const w = window as any;
    const Ctor = w.SpeechRecognition || w.webkitSpeechRecognition;
    if (!Ctor) {
      this.host.setHeard(false);
      this.finishManualTurn();
      return;
    }
    this.stopRec();
    this.rec = new Ctor();
    this.rec.lang = getLang() === "es" ? "es-ES" : "en-US";
    this.rec.continuous = !this.host.isHold();
    this.rec.interimResults = true;
    const session = this.rec;
    this.rec.onstart = () => {
      if (this.rec === session && this.host.mayCapture()) micOn("recognition");
    };
    this.rec.onresult = (e: any) => {
      if (!this.host.mayCapture() || this.rec !== session) return;
      micOn("recognition");
      micLevel("recognition", 0.65);
      clearTimeout(this.recLevelTimer);
      this.host.setLevel(0.65);
      this.recLevelTimer = window.setTimeout(() => {
        if (this.host.isRecOn() && !this.host.isPcmOn()) this.host.setLevel(0);
      }, 320);
      let interim = "",
        fin = "";
      for (let i = e.resultIndex; i < e.results.length; i++) {
        const r = e.results[i];
        if (r.isFinal) {
          fin += r[0].transcript;
          if (this.host.isHold() && fin.trim()) break;
        } else interim += r[0].transcript;
      }
      const finalClean = fin.trim();
      if (finalClean && isLikelySpeakerEcho(finalClean, this.host.isSpeakerOn(), this.host.sstate())) {
        this.host.setInterim("");
        return;
      }
      if (!finalClean && interim && (inTtsDecayWindow() || isLikelySpeakerEcho(interim, this.host.isSpeakerOn(), this.host.sstate()))) {
        return;
      }
      if ((interim || finalClean) && !inTtsDecayWindow() && (this.host.sstate() === "speaking" || this.host.sstate() === "thinking")) {
        this.host.bargeIn(true);
      }
      this.host.setInterim(interim);
      this.host.paintFeed();
      emit("voice-lines");
      if (finalClean) {
        try {
          this.sendSpoken(finalClean);
        } finally {
          this.finishManualTurn();
        }
      }
    };
    this.rec.onerror = (e: any) => {
      if (!this.host.mayCapture() || this.rec !== session) return;
      const code = String(e?.error ?? "");
      this.finishManualTurn();
      if (code === "not-allowed" || code === "service-not-allowed" || code === "network" || code === "audio-capture") {
        this.stopRec();
        if (code === "network" || code === "service-not-allowed") {
          this.host.setSetupNotice("Browser speech is unavailable. Type a request or choose local speech in Voice settings.");
          this.host.paint();
        } else {
          const msg = "Microphone permission was blocked. Allow microphone access in Windows Privacy settings.";
          this.host.setSetupNotice(msg);
          this.host.paintFeed();
          toast(msg, true);
        }
      }
    };
    this.rec.onend = () => {
      if (this.rec !== session) return;
      micOff("recognition");
      if (this.host.isHold()) {
        this.finishManualTurn();
        return;
      }
      if (this.host.isRecOn() && this.host.mayCapture()) {
        try {
          this.rec.start();
        } catch (err) {
          console.warn("[voice] restart browser recognition:", err);
        }
      } else {
        this.host.setRecOn(false);
        this.host.paintState();
      }
    };
    try {
      this.rec.start();
      this.host.setRecOn(true);
      this.host.setHeard(true);
    } catch (err) {
      console.warn("[voice] start browser recognition:", err);
      this.stopRec();
      this.finishManualTurn();
      this.host.setSetupNotice("Browser speech is unavailable. Type a request or choose local speech in Voice settings.");
      this.host.paint();
    }
    this.host.paintState();
  }

  stopRec(): void {
    const current = this.rec;
    this.rec = null;
    this.host.setRecOn(false);
    clearTimeout(this.recLevelTimer);
    this.recLevelTimer = undefined;
    if (!current) return;
    micOff("recognition");
    current.onstart = current.onresult = current.onerror = current.onend = null;
    try {
      if (current.abort) current.abort();
      else current.stop();
    } catch (err) {
      console.warn("[voice] stop browser recognition:", err);
    }
  }

  decisionChoices() {
    if (state.demo || !this.host.ownsCall() || !this.host.sameOrigin() || !state.threadId || this.host.isCollapsed() || this.host.isRealtimeTransport()) {
      return [];
    }
    return state.triage.filter(
      (item) =>
        item.bucket === "Needs OK" &&
        item.status === "pending" &&
        item.threadId === state.threadId &&
        (item.projectId || "default") === (state.projectId || "default") &&
        (item.worktree || "main") === state.worktree,
    );
  }

  commandTarget(): VoiceCommandTarget {
    const select = document.querySelector<HTMLSelectElement>("#voice-dock #voice-request");
    const selected = select?.value;
    const reviewToken = select?.selectedOptions[0]?.dataset.reviewToken || undefined;
    const id =
      selected &&
      select?.getClientRects().length &&
      this.decisionChoices().some((item) => item.id === selected && (item.reviewToken || undefined) === reviewToken)
        ? selected
        : undefined;
    if (select) select.value = "";
    const owned = this.host.ownedSession();
    const threadId = (owned ? this.host.originThreadId() : state.threadId) ?? undefined;
    const original = state.threads.find((thread) => thread.id === threadId);
    const saved = owned ? this.host.originOptions() : null;
    return {
      projectId: (owned ? this.host.originProjectId() : state.projectId) ?? "default",
      threadId,
      gear: original?.gear ?? saved?.gear ?? state.gear,
      triageItemId: id,
      reviewToken: id ? reviewToken : undefined,
      target: owned
        ? {
            sessionId: owned,
            worktree: this.host.originWorktree(),
            model: original?.model ?? saved?.model,
            effort: original?.effort ?? saved?.effort,
            shieldMode: original?.shieldMode ?? saved?.shieldMode,
          }
        : undefined,
    };
  }

  sendSpoken(text: string): void {
    if (!this.host.mayCapture()) return;
    const target = this.commandTarget();
    const ok = this.host.sendWsJson({ type: "audio_transcript", text, ...target });
    if (!ok) void this.host.dispatch(text, target);
    else this.host.setLocalState("thinking");
  }

  missingInput(): void {
    const local = this.host.cfg()?.provider === "local_whisper_piper";
    this.offerBrowser = !local && micSupported();
    this.host.setSetupNotice(
      local
        ? "Set up local speech in Voice settings. The microphone is off."
        : this.offerBrowser
          ? "Provider unavailable. Browser speech may send audio to an online recognition service. You can also type."
          : "Provider unavailable. Use local speech or add the provider’s API key in Voice settings. You can also type.",
    );
    this.host.paint();
  }

  async startAudioInput(): Promise<void> {
    if (!this.host.mayCapture()) return;
    stopMic(true);
    const epoch = ++this.inputEpoch;
    setPcmMicMuted(false);
    this.host.setSetupNotice("");
    const br = this.host.bridgeInfo();
    if (br.ready && br.transport !== "browser_fallback" && !state.demo && state.live) {
      const useServerVad = br.transport === "gemini_live_ws" && (this.host.cfg()?.duplex ?? true);
      const ok = await startPcmCapture({
        onFrame: (buf) => {
          if (epoch === this.inputEpoch && this.host.mayCapture()) this.host.sendWsBinary(buf);
        },
        onLevel: (lvl) => this.host.setLevel(lvl),
        onCommit: useServerVad
          ? undefined
          : () => {
              if (epoch !== this.inputEpoch || !this.host.mayCapture()) return;
              try {
                if (!this.host.sendWsJson({ type: "audio_commit", ...this.commandTarget() }) && this.host.isHold()) {
                  this.host.setSetupNotice("Voice disconnected. Reconnect and repeat that turn.");
                }
              } finally {
                this.finishManualTurn();
              }
            },
        onVoiceActivity: useServerVad
          ? undefined
          : () => {
              if (inTtsDecayWindow()) return;
              if (this.host.sstate() === "speaking" || this.host.sstate() === "thinking") this.host.bargeIn(true);
            },
      });
      if (epoch !== this.inputEpoch || !this.host.mayCapture()) return;
      this.host.setPcmOn(ok);
      if (ok) {
        this.stopRec();
        this.host.paintState();
        syncVoiceReview();
        return;
      }
      this.finishManualTurn();
      this.host.setSetupNotice("Could not open your microphone. Allow microphone access in Windows Privacy settings.");
      this.host.paint();
      return;
    }
    this.missingInput();
  }

  stopAudioInput(): void {
    ++this.inputEpoch;
    this.host.resetBargeStreak();
    if (this.offerBrowser) this.host.setSetupNotice("");
    this.offerBrowser = false;
    stopPcmCapture();
    this.host.setPcmOn(false);
    this.host.setLevel(0);
    this.stopRec();
  }
}
