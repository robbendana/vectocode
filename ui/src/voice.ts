import { ApiError, post, put, tryGet } from "./api";
import { audioArbiter, type AudioLease } from "./audio-arbiter";
import { flushPcmPlayback, isPcmPlaying, playPcm24k, setPcmMicMuted, stopPcmCapture } from "./audio-pcm";
import { loadThreads, loadWork, refreshMessages } from "./data";
import { stopReading } from "./duet";
import { localEngine } from "./local-voice";
import { dictationNotice, stopMic } from "./mic";
import { cancelVoiceNote, stopVoiceReview } from "./review-voice";
import { activeThread, emit, persist, state, toast } from "./state";
import type { Message, VoiceBridge, VoiceClientAction, VoiceTranscriptCard } from "./types";
import "./voice-surface.css";
import { bindVoiceEvents, type ReviewPauseState } from "./voice/bindings";
import { VoiceCaptureController, type VoiceCommandTarget } from "./voice/capture";
import { browserVoices, VoiceCatalogController } from "./voice/catalog";
import { runVoiceClientAction, type OriginOptions } from "./voice/client-actions";
import { VoiceDockView } from "./voice/dock-view";
import { VoicePlanController } from "./voice/plan-ui";
import {
  buildLiveVoiceMessages,
  clearTtsEnd,
  inTtsDecayWindow,
  recordTtsEnd,
  rememberCoordinatorSpeech,
  resetEchoState,
  upsertCaption,
  type PushDetails,
} from "./voice/transcript";
import { handleVoiceWsJson } from "./voice/ws-events";
import {
  fmtClock,
  fmtMinSec,
  fmtTimer,
  PROVIDERS,
  type Caption,
  type PlaybackChoice,
  type Provider,
  type Result,
  type Snapshot,
  type SState,
  type VoiceConfig,
  type VoiceSpeaker,
  type VoiceStatus,
  type WorkspaceVoicePlan,
  type WorkspaceVoiceStep,
} from "./voice/types";
import { VoiceWsClient } from "./voice/ws-client";

export type { Snapshot, VoiceConfig, WorkspaceVoicePlan, WorkspaceVoiceStep };
export { fmtMinSec, PROVIDERS };

export const voice: {
  workspace: WorkspaceVoicePlan | null;
  open: boolean;
  collapsed: boolean;
  speedPop: boolean;
  bubbleExpanded: boolean;
  originThreadId: string | null;
  originThreadTitle: string;
  status: VoiceStatus | null;
  snap: Snapshot | null;
  feed: Caption[];
  interim: string;
  result: Result | null;
  draft: string;
  lastActionLabel: string;
  setupNotice: string;
  heard: boolean;
  busy: boolean;
  speakerOn: boolean;
  micMuted: boolean;
  recOn: boolean;
  pcmOn: boolean;
  level: number;
  wsOk: boolean;
  hold: boolean;
  startedAtMs: number;
  elapsedSec: number;
  bubblePos: { left: number; top: number } | null;
} = {
  workspace: null,
  open: false,
  collapsed: false,
  speedPop: false,
  bubbleExpanded: false,
  originThreadId: null,
  originThreadTitle: "Live chat",
  status: null,
  snap: null,
  feed: [],
  interim: "",
  result: null,
  draft: "",
  lastActionLabel: "",
  setupNotice: "",
  heard: false,
  busy: false,
  speakerOn: true,
  micMuted: false,
  recOn: false,
  pcmOn: false,
  level: 0,
  wsOk: false,
  hold: false,
  startedAtMs: 0,
  elapsedSec: 0,
  bubblePos: null,
};

export const transcriptCache = new Map<string, VoiceTranscriptCard>();

const wsClient = new VoiceWsClient();
let audio: HTMLAudioElement | null = null;
let callLease: AudioLease | null = null;
let callTimer: number | undefined;
let bargeLoudStreak = 0;
let voiceTurnSeq = 0;
let callEpoch = 0;
let starting = false;
let stopping = false;
let ownedSession: string | null = null;
let originProjectId: string | null = null;
let originWorktree = "main";
let originOptions: OriginOptions | null = null;
let playback: PlaybackChoice | null = null;
let snapshotRequest = 0;
let configQueue = Promise.resolve();
let reviewPause: ReviewPauseState | undefined;
let reconnectForSpeech = false;
let returnToVoiceHome: () => Promise<void> = async () => {};
const handledTurns = new Set<string>();
const creationRequests = new Set<string>();

export const voiceRequestEpoch = () => callEpoch;
const sameOrigin = () =>
  voice.originThreadId === state.threadId && originProjectId === state.projectId && originWorktree === state.worktree;
const ownsCall = () => !!ownedSession && ownedSession === voice.status?.state.sessionId && active() && !stopping;
const mayCapture = () => ownsCall() && !state.demo && state.live && !voice.micMuted && (!!cfg()?.duplex || voice.hold);
const sstate = (): SState => voice.status?.state.sessionState ?? "idle";
const active = () => !!voice.status?.state.active;
export const canSetupVoice = () => !!voice.status && !active() && !starting && !stopping;
const cfg = (): VoiceConfig | null => voice.status?.config ?? null;

const planUi = new VoicePlanController({
  ownsCall,
  ownedSession: () => ownedSession,
  sameOrigin,
  originThreadTitle: () => voice.originThreadTitle,
  isBusy: () => voice.busy,
  setBusy: (b) => {
    voice.busy = b;
  },
  wsOk: () => voice.wsOk,
  isRealtime: () => isRealtimeTransport(),
  isStageExpanded: () => dockView.isStageExpanded(),
  getWorkspace: () => voice.workspace,
  setWorkspace: (plan) => {
    voice.workspace = plan;
  },
  getSnapshot: () => voice.snap,
  pushCoordinator: (text, details) => push("coordinator", text, details),
  speakLocal: (text) => speak(text),
  paint: () => paint(),
});

const catalogUi = new VoiceCatalogController({
  cfg,
  active,
  starting: () => starting,
  ownsCall,
  activeSpeaker: () => voice.status?.state.activeSpeaker,
  bridgeTransport: () => bridgeInfo().transport,
  isRealtimeTransport: () => isRealtimeTransport(),
  voiceRoute: () => dockView.voiceRoute(),
  stateLabel: () => dockView.stateLabel(),
  micMuted: () => voice.micMuted,
  speedPop: () => voice.speedPop,
  paint: () => paint(),
});

const capture = new VoiceCaptureController({
  cfg,
  sstate,
  ownsCall,
  sameOrigin,
  mayCapture,
  isRealtimeTransport,
  bridgeInfo,
  ownedSession: () => ownedSession,
  originThreadId: () => voice.originThreadId,
  originProjectId: () => originProjectId,
  originWorktree: () => originWorktree,
  originOptions: () => originOptions,
  isCollapsed: () => voice.collapsed,
  isSpeakerOn: () => voice.speakerOn,
  isHold: () => voice.hold,
  setHold: (v) => {
    voice.hold = v;
  },
  setMicMuted: (v) => {
    voice.micMuted = v;
  },
  setInterim: (v) => {
    voice.interim = v;
  },
  setSetupNotice: (v) => {
    voice.setupNotice = v;
  },
  setHeard: (v) => {
    voice.heard = v;
  },
  isRecOn: () => voice.recOn,
  setRecOn: (v) => {
    voice.recOn = v;
  },
  isPcmOn: () => voice.pcmOn,
  setPcmOn: (v) => {
    voice.pcmOn = v;
  },
  setLevel,
  resetBargeStreak: () => {
    bargeLoudStreak = 0;
  },
  setLocalState,
  bargeIn,
  sendWsJson: (payload) => wsClient.sendJson(payload),
  sendWsBinary: (buf) => wsClient.sendBinary(buf),
  dispatch,
  paint: () => paint(),
  paintFeed: () => dockView.paintFeed(),
  paintState: () => dockView.paintState(),
});

const dockView = new VoiceDockView({
  voice,
  cfg,
  sstate,
  active,
  starting: () => starting,
  stopping: () => stopping,
  cancelStarting: () => {
    starting = false;
    ++callEpoch;
  },
  ownsCall,
  sameOrigin,
  bridgeInfo,
  isRealtimeTransport,
  originWorktree: () => originWorktree,
  offerBrowser: () => capture.offerBrowser,
  playback: () => playback,
  decisionChoices: () => capture.decisionChoices(),
  visibleVoicePlan: () => planUi.visiblePlan(),
  catalogUi,
  planUi,
});

function startCallTimer(): void {
  clearInterval(callTimer);
  voice.startedAtMs = Date.now();
  voice.elapsedSec = 0;
  callTimer = window.setInterval(() => {
    if (!active()) {
      clearInterval(callTimer);
      return;
    }
    voice.elapsedSec = Math.max(0, Math.floor((Date.now() - voice.startedAtMs) / 1000));
    const txt = fmtTimer(voice.elapsedSec);
    document.querySelectorAll<HTMLElement>('[data-testid="voice-timer"], [data-testid="voice-bubble-timer"]').forEach((t) => {
      t.textContent = txt;
    });
  }, 1000);
}

function stopCallTimer(): number {
  clearInterval(callTimer);
  const dur = voice.startedAtMs ? Math.max(1, Math.round((Date.now() - voice.startedAtMs) / 1000)) : voice.elapsedSec;
  voice.startedAtMs = 0;
  return dur;
}

export async function refreshVoiceCatalog(providerOverride?: Provider, force = false): Promise<void> {
  await catalogUi.refreshCatalog(providerOverride, force);
}

function useStatus(status: VoiceStatus): void {
  if (
    cfg() &&
    (cfg()?.provider !== status.config.provider ||
      cfg()?.localVoiceSource !== status.config.localVoiceSource ||
      cfg()?.localOnlyDictation !== status.config.localOnlyDictation)
  ) {
    stopMic(true);
  }
  if (
    ownedSession &&
    (!status.state.active || status.state.sessionId !== ownedSession || status.config.provider !== cfg()?.provider)
  ) {
    haltVoiceInput();
    voice.open = false;
    toast("The voice session changed. This window stopped listening.");
  }
  if (ownsCall() && cfg()?.duplex && !status.config.duplex) {
    voice.hold = false;
    voice.micMuted = true;
    capture.stopAudioInput();
  }
  voice.status = status;
}

export async function refreshVoice(): Promise<void> {
  const epoch = callEpoch;
  const s = await tryGet<VoiceStatus | null>("/api/voice/status", null);
  if (epoch !== callEpoch || starting || stopping) return;
  if (s) useStatus(s);
  emit("voice");
  void refreshVoiceCatalog();
}

async function refreshSnapshot(): Promise<void> {
  const epoch = callEpoch,
    request = ++snapshotRequest;
  const result = await tryGet<Snapshot | null>("/api/voice/snapshot", null);
  if (epoch !== callEpoch || request !== snapshotRequest || !ownsCall()) return;
  voice.snap = result;
  if (visibleVoicePlan() && state.rpTab === "voice") {
    if (!result) toast("Could not refresh the workspace briefing.", true);
    emit("rp");
  }
  paint();
}

export function saveVoiceConfig(patch: Record<string, unknown>): Promise<boolean> {
  const epoch = callEpoch;
  const provider = cfg()?.provider;
  const pending = configQueue.then(() => persistVoiceConfig(patch, epoch, provider));
  configQueue = pending.then(
    () => undefined,
    () => undefined,
  );
  return pending;
}

async function persistVoiceConfig(patch: Record<string, unknown>, epoch: number, prevProv?: Provider): Promise<boolean> {
  try {
    if (epoch !== callEpoch || starting || stopping || prevProv !== cfg()?.provider) return false;
    const playbackOnly = !state.demo && ownsCall() && Object.keys(patch).every((k) => k === "speed" || k === "speaker");
    const result = await put<VoiceStatus>(
      "/api/voice/config",
      playbackOnly ? { ...patch, sessionId: ownedSession, expectedProvider: prevProv } : patch,
    );
    if (callEpoch !== epoch || starting || stopping) {
      void refreshVoice();
      return false;
    }
    useStatus(result);
    emit("voice");
    if (
      voice.status?.config?.provider &&
      (voice.status.config.provider !== prevProv ||
        (prevProv === "local_whisper_piper" && ("localVoiceSource" in patch || "localTtsEngine" in patch)))
    ) {
      catalogUi.resetFilters();
      void refreshVoiceCatalog(voice.status.config.provider, true);
    }
    return true;
  } catch (e) {
    toast(
      e instanceof ApiError && e.code === "ssrf_blocked"
        ? "Local voice servers must run on this computer (127.0.0.1 or localhost)."
        : e instanceof ApiError && e.status === 0
          ? "Voice settings are saved by the engine, which is not running."
          : (e as Error).message,
      true,
    );
    emit("voice");
    return false;
  }
}

// ---------- speech out ----------
function speak(text: string, _workspace = false): void {
  if (!text || !voice.speakerOn || state.demo) return;
  rememberCoordinatorSpeech(text);
  // Never invoke browser speechSynthesis during a Realtime Live Voice call.
  if (isRealtimeTransport()) {
    audioArbiter.cancelSpeechSynthesis();
    return;
  }
  const c = cfg();
  try {
    const synth = window.speechSynthesis;
    if (!synth) return;
    audioArbiter.cancelSpeechSynthesis();
    const u = new SpeechSynthesisUtterance(text);
    u.rate = c?.speed ?? 1;
    const voices = browserVoices();
    const v =
      voices.find((x) => x.name === c?.speaker) ??
      voices.find((x) => x.lang.toLowerCase().startsWith(localStorage.getItem("vc.lang") === "es" ? "es" : "en")) ??
      voices[0];
    if (!v) {
      voice.setupNotice = "No on-device voice is available. Read the reply here.";
      dockView.paintFeed();
      return;
    }
    u.voice = v;
    u.lang = v?.lang ?? (localStorage.getItem("vc.lang") === "es" ? "es-ES" : "en-US");
    u.onstart = () => {
      if (active()) setLocalState("speaking");
    };
    u.onend = () => {
      recordTtsEnd();
      if (sstate() === "speaking") setLocalState("listening");
    };
    u.onerror = () => {
      recordTtsEnd();
    };
    synth.speak(u);
  } catch (err) {
    console.warn("[voice] speechSynthesis unavailable:", err);
  }
}

function stopSpeaking(recordDecay = true): void {
  const wasActive = !!audio || isPcmPlaying() || sstate() === "speaking";
  audioArbiter.cancelSpeechSynthesis();
  flushPcmPlayback();
  if (audio) {
    audioArbiter.untrackMedia(audio);
    audio.onended = audio.onerror = null;
    audio.pause();
    audio = null;
  }
  if (recordDecay && wasActive) recordTtsEnd();
}

function setLevel(lvl: number): void {
  voice.level = lvl;
  const fill = document.querySelector<HTMLElement>("[data-meter-fill]");
  if (fill) fill.style.width = `${Math.round(Math.max(0, Math.min(1, lvl)) * 100)}%`;
  if (
    !isRealtimeTransport() &&
    !inTtsDecayWindow() &&
    sstate() === "speaking" &&
    cfg()?.duplex !== false &&
    !voice.micMuted &&
    lvl > 0.18
  ) {
    bargeLoudStreak += 1;
    if (bargeLoudStreak >= 2) {
      bargeLoudStreak = 0;
      bargeIn(true);
    }
  } else {
    bargeLoudStreak = 0;
  }
}

function setLocalState(s: SState): void {
  if (!voice.status) return;
  voice.status = { ...voice.status, state: { ...voice.status.state, sessionState: s } };
  dockView.paintState();
}

function setActionLabel(label: string): void {
  voice.lastActionLabel = label.trim();
  document
    .querySelectorAll<HTMLElement>('[data-testid="voice-action-status"], [data-testid="voice-bubble-action-status"]')
    .forEach((el) => {
      el.textContent = voice.lastActionLabel;
      el.hidden = !voice.lastActionLabel;
    });
}

function bridgeInfo(): VoiceBridge {
  if (voice.status?.bridge) return voice.status.bridge;
  const p = cfg()?.provider ?? "local_whisper_piper";
  const ready = !!cfg()?.keychainConfigured?.[p];
  if (p === "local_whisper_piper") {
    const c = cfg();
    const transport =
      !c || c.localVoiceSource === "built_in"
        ? `local_whisper_${c?.localTtsEngine ?? "kokoro"}_pack`
        : localEngine(c) === "Kokoro"
          ? "local_whisper_kokoro_http"
          : "local_whisper_piper_http";
    return { transport, ready, sampleRate: 24000, detail: ready ? "Local voice" : "Check local speech in Settings." };
  }
  if (!ready) return { transport: "browser_fallback", ready: true, sampleRate: 24000, detail: "Browser speech active" };
  const map: Record<string, string> = {
    gemini_live: "gemini_live_ws",
    openai_realtime: "openai_realtime_ws",
    xai_realtime: "xai_realtime_ws",
  };
  return { transport: map[p] ?? "browser_fallback", ready: true, sampleRate: 24000, detail: "Ready for 24 kHz PCM streaming" };
}

function isRealtimeTransport(): boolean {
  const tr = voice.status?.bridge?.transport ?? bridgeInfo().transport;
  return tr === "gemini_live_ws" || tr === "openai_realtime_ws" || tr === "xai_realtime_ws";
}

function pauseForReview(id: string): boolean {
  if (!ownedSession || !ownsCall() || reviewPause) return false;
  capture.bumpEpoch();
  voice.micMuted = true;
  voice.hold = false;
  voice.interim = "";
  capture.offerBrowser = false;
  capture.stopRec();
  stopSpeaking();
  setPcmMicMuted(true);
  if (!voice.pcmOn) stopPcmCapture();
  dockView.paintState();
  reconnectForSpeech = isRealtimeTransport();
  reviewPause = { sessionId: ownedSession, requestId: id };
  if (wsClient.sendJson({ type: "review_note_start", ...reviewPause })) return true;
  reviewPause = undefined;
  return false;
}

function releaseReview(id: string, canceled: boolean): void {
  voice.pcmOn = false;
  if (reviewPause?.requestId !== id) return;
  const type = (reviewPause.ending = canceled ? "review_note_cancel" : "review_note_end");
  wsClient.sendJson({ type, sessionId: reviewPause.sessionId, requestId: id });
  dockView.paintState();
}

function resumeListening(): void {
  if (!ownsCall() || state.demo || reviewPause) return;
  if (reconnectForSpeech || !wsClient.socket()) {
    reconnectForSpeech = false;
    connectWs();
  }
  voice.micMuted = false;
  voice.hold = cfg()?.duplex === false;
  void capture.startAudioInput();
  paint();
}

function handleWsJson(m: any): void {
  handleVoiceWsJson(
    {
      voice,
      dockView,
      cfg,
      sstate,
      active,
      ownsCall,
      ownedSession: () => ownedSession,
      isRealtimeTransport,
      voiceTurnSeq: () => voiceTurnSeq,
      originOptions: () => originOptions,
      reviewPause: () => reviewPause,
      clearReviewPause: () => {
        reviewPause = undefined;
      },
      handledTurns,
      wsSocket: () => wsClient.socket(),
      sendWsJson: (payload) => wsClient.sendJson(payload),
      getAudio: () => audio,
      setAudio: (next) => {
        audio = next;
      },
      haltVoiceInput,
      refreshVoice,
      resumeListening,
      push,
      speak,
      setActionLabel,
      executeVoiceClientAction,
      paint,
    },
    m,
  );
}

function connectWs(): void {
  wsClient.connect({
    canConnect: () => ownsCall() && !state.demo && state.live,
    isActive: active,
    onStatusChange: (ok) => {
      voice.wsOk = ok;
      dockView.paintState();
    },
    onOpen: () => {
      if (reviewPause?.ending) {
        wsClient.sendJson({ type: reviewPause.ending, sessionId: reviewPause.sessionId, requestId: reviewPause.requestId });
      }
    },
    onClose: () => {
      if (reviewPause || reconnectForSpeech) {
        cancelVoiceNote("Connection closed. Draft kept. Microphone muted.");
        stopVoiceReview("Connection closed. Review paused. Microphone muted.");
      }
    },
    onBinary: (data, isCurrent) => {
      if (reviewPause) return;
      stopReading();
      audioArbiter.cancelSpeechSynthesis();
      if (data instanceof ArrayBuffer) {
        if (voice.speakerOn) playPcm24k(data, voice.status?.bridge?.sampleRate ?? 24000, cfg()?.speed ?? 1);
      } else {
        void data.arrayBuffer().then((buf) => {
          if (isCurrent() && !reviewPause && voice.speakerOn) {
            playPcm24k(buf, voice.status?.bridge?.sampleRate ?? 24000, cfg()?.speed ?? 1);
          }
        });
      }
    },
    onJson: handleWsJson,
  });
}

function push(who: VoiceSpeaker, text: string, details: PushDetails = {}): void {
  if (!ownsCall() || (details.sessionId && details.sessionId !== ownedSession)) return;
  const next = upsertCaption(voice.feed, who, text, details);
  if (!next) return;
  voice.feed = next;
  if (who === "you") voice.interim = "";
  dockView.paintFeed();
  emit("voice-lines");
}

export function liveVoiceMessages(): Message[] {
  if (!ownsCall() || !sameOrigin() || !voice.originThreadId) return [];
  return buildLiveVoiceMessages(ownedSession!, voice.originThreadId, voice.feed, voice.interim);
}

export async function executeVoiceClientAction(action: VoiceClientAction | null | undefined): Promise<void | boolean> {
  return runVoiceClientAction(
    {
      callEpoch: () => callEpoch,
      ownedSession: () => ownedSession,
      ownsCall,
      sameOrigin,
      isReviewPaused: () => !!reviewPause,
      originThreadId: () => voice.originThreadId,
      originThreadTitle: () => voice.originThreadTitle,
      setOriginThread: (id, title) => {
        voice.originThreadId = id;
        voice.originThreadTitle = title;
      },
      originProjectId: () => originProjectId,
      originWorktree: () => originWorktree,
      originOptions: () => originOptions,
      creationRequests,
      setActionLabel,
      acceptPlan: (plan) => planUi.acceptPlan(plan),
      returnToVoiceHome: () => returnToVoiceHome(),
    },
    action,
  );
}

function rememberOrigin(): void {
  voice.originThreadId = state.threadId;
  voice.originThreadTitle = activeThread()?.title || "Live chat";
  originProjectId = state.projectId;
  originWorktree = state.worktree;
  originOptions = { gear: state.gear, model: state.model, effort: state.effort, shieldMode: state.shield };
}

function enterCall(status: VoiceStatus): void {
  if (!status.state?.active || !status.state.sessionId) throw new Error("The engine did not confirm a voice session.");
  catalogUi.stopPreview();
  stopReading();
  stopMic(true);
  callLease?.release();
  callLease = audioArbiter.acquire("realtime_call", () => {
    if (ownsCall()) haltVoiceInput();
  });
  ownedSession = status.state.sessionId;
  ++voiceTurnSeq;
  resetEchoState();
  voice.status = status;
  starting = false;
  voice.open = true;
  voice.collapsed = false;
  voice.speedPop = false;
  voice.bubbleExpanded = false;
  voice.micMuted = !status.config.duplex || state.demo;
  voice.hold = false;
  voice.setupNotice = "";
  voice.feed = [];
  voice.interim = "";
  voice.lastActionLabel = "";
  voice.draft = "";
  voice.bubblePos = null;
  startCallTimer();
  paint();
  connectWs();
  void refreshVoiceCatalog(status.config.provider);
  if (!voice.micMuted) void capture.startAudioInput();
  if (voice.originThreadId) {
    state.notes = [
      ...state.notes,
      {
        id: "vd-s-" + ownedSession,
        threadId: voice.originThreadId,
        role: "system",
        kind: "voice_divider",
        content: `Started voice chat · ${fmtClock()}`,
        meta: { sessionId: ownedSession, phase: "start" },
        createdAt: new Date().toISOString(),
      },
    ];
    void refreshMessages();
  }
  void refreshSnapshot();
}

export async function abandonVoiceStart(status?: VoiceStatus): Promise<void> {
  const sessionId = status?.state?.sessionId;
  if (!sessionId) return;
  try {
    await post("/api/voice/session/stop", { sessionId });
  } catch (err) {
    console.warn("[voice] abandon voice start failed:", err);
    toast("This window stopped listening. Check the active call before starting another.", true);
  }
}

async function startSession(): Promise<void> {
  if (starting || stopping || active()) return;
  const notice = dictationNotice();
  if (notice) {
    toast(notice);
    return;
  }
  stopReading();
  stopMic(true);
  const epoch = ++callEpoch;
  starting = true;
  audioArbiter.cancelSpeechSynthesis();
  if (!voice.open) openDock();
  rememberOrigin();
  paint();
  try {
    const result = await post<VoiceStatus>("/api/voice/session/start", {
      projectId: originProjectId ?? undefined,
      threadId: voice.originThreadId ?? undefined,
      provider: cfg()?.provider,
    });
    if (epoch !== callEpoch || !sameOrigin() || !voice.open || state.view !== "chat") {
      await abandonVoiceStart(result);
      return;
    }
    enterCall(result);
  } catch (e) {
    if (epoch === callEpoch) {
      toast(
        e instanceof ApiError && e.status === 0 ? "Voice needs the engine, which is not running." : (e as Error).message,
        true,
      );
    }
  } finally {
    if (epoch === callEpoch) {
      starting = false;
      emit("voice");
    }
  }
}

async function stopSession(): Promise<void> {
  if (stopping) return;
  if (!active()) {
    haltVoiceInput();
    closeDock();
    return;
  }
  const wasOwner = ownsCall();
  stopping = true;
  const tid = voice.originThreadId;
  const sessionId = voice.status?.state.sessionId;
  haltVoiceInput();
  voice.speedPop = false;
  voice.bubbleExpanded = false;
  voice.lastActionLabel = "";
  voice.interim = "";
  voice.open = false;
  paint();
  try {
    const res = await post<VoiceStatus & { transcriptCard?: VoiceTranscriptCard }>("/api/voice/session/stop", {
      threadId: tid ?? undefined,
      sessionId,
    });
    voice.status = res;
    const card = res.transcriptCard;
    if (card) transcriptCache.set(card.sessionId, card);
    if (!wasOwner || !sameOrigin() || !card) return;
    if (tid) {
      if (state.demo) {
        const cardTs = card.endedAt || new Date().toISOString();
        state.notes = [
          ...state.notes,
          {
            id: "vd-e-" + card.sessionId,
            threadId: tid,
            role: "system",
            kind: "voice_divider",
            content: `Stopped voice chat · ${fmtMinSec(card.durationSec)}`,
            meta: { sessionId: card.sessionId, phase: "stop" },
            createdAt: cardTs,
          },
          {
            id: "vt-n-" + card.sessionId,
            threadId: tid,
            role: "system",
            kind: "voice_transcript",
            content: card.summaryTitle,
            meta: { transcriptCard: card },
            createdAt: cardTs,
          },
        ];
      }
      await refreshMessages();
    } else if (state.view === "chat") {
      state.transcriptViewer = card;
      state.rpOpen = true;
      persist();
      document.body.classList.remove("rp-closed");
      emit("nav", "rp");
      document.body.classList.add("m-rp");
    }
  } catch (err) {
    console.warn("[voice] stop session failed:", err);
    toast("Microphone stopped. Could not confirm the call ended. Check Live Voice and try End again.", true);
  } finally {
    stopping = false;
    voice.originThreadId = null;
    voice.originThreadTitle = "Live chat";
    emit("voice");
  }
}

export function bargeIn(auto = false): void {
  if (!ownsCall()) return;
  const epoch = callEpoch;
  ++voiceTurnSeq;
  bargeLoudStreak = 0;
  audioArbiter.interruptPlayback();
  stopSpeaking(false);
  clearTtsEnd();
  if (!wsClient.sendJson({ type: "barge_in" })) {
    void post<VoiceStatus>("/api/voice/barge-in")
      .then((s) => {
        if (epoch !== callEpoch || s.state.sessionId !== ownedSession || !ownsCall()) return;
        useStatus(s);
        dockView.paintState();
      })
      .catch((e) => {
        if (!auto && epoch === callEpoch) toast((e as Error).message, true);
      });
  }
  setLocalState("interrupted");
  setTimeout(() => {
    if (epoch === callEpoch && sstate() === "interrupted") setLocalState("listening");
  }, 600);
}

export async function dispatch(text: string, target: VoiceCommandTarget = capture.commandTarget()): Promise<boolean> {
  if (!text.trim()) return false;
  const epoch = callEpoch;
  const turn = voiceTurnSeq;
  voice.busy = true;
  paint();
  try {
    const r = await post<Result>("/api/voice/dispatch", { ...target, transcript: text, requireConfirmOnExternal: true });
    if (epoch !== callEpoch || turn !== voiceTurnSeq) return false;
    voice.result = r;
    if (r.userTurnId || !voice.wsOk) push("you", r.transcript ?? text, { turnId: r.userTurnId, createdAt: r.userCreatedAt });
    if (r.replyTurnId || !voice.wsOk) push("coordinator", r.spokenResponse, { turnId: r.replyTurnId, createdAt: r.replyCreatedAt });
    if (!voice.wsOk && !isRealtimeTransport()) speak(r.spokenResponse);
    if (r.action === "workspace_unavailable") {
      toast(r.spokenResponse, true);
      return false;
    }
    const clientAction = r.clientAction ?? r.client_action ?? null;
    if (r.steered) {
      setActionLabel("Steered active run");
      void refreshMessages();
      emit("composer");
    }
    if (clientAction) {
      if ((await executeVoiceClientAction(clientAction)) === false) return false;
    } else if (!r.steered && r.action === "needs_ok_gated") {
      setActionLabel("Waiting for your OK");
    } else if (!r.steered && r.action === "run_canceled") {
      setActionLabel("Stopped active run");
      void refreshMessages();
    }
    void loadWork();
    void loadThreads();
    return r.action !== "triage_selection_required";
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "Voice needs the engine, which is not running." : (e as Error).message, true);
    return false;
  } finally {
    if (epoch === callEpoch) {
      voice.busy = false;
      paint();
    }
  }
}

function closePlaybackMenu(focus = true): void {
  voice.speedPop = false;
  playback = null;
  catalogUi.resetPopFilters();
  paint();
  if (focus) document.querySelector<HTMLElement>('[data-testid="voice-speed-btn"]')?.focus({ preventScroll: true });
}

export function visibleVoicePlan(): WorkspaceVoicePlan | null {
  return planUi.visiblePlan();
}

export function renderVoicePlan(el: HTMLElement): void {
  planUi.renderPanel(el);
}

export function voiceDockHtml(): string {
  return dockView.voiceDockHtml();
}

export function paint(): void {
  dockView.paint();
}

export function openDock(): void {
  if (!active()) {
    rememberOrigin();
    voice.feed = [];
    voice.interim = "";
    voice.lastActionLabel = "";
  }
  voice.open = true;
  voice.collapsed = false;
  voice.speedPop = false;
  voice.bubbleExpanded = false;
  if (state.view !== "chat" || state.rpExpanded) {
    state.view = "chat";
    state.rpExpanded = false;
    emit("outputs-exit-big", "nav");
  }
  paint();
  if (!active() && !starting) dockView.dock()?.querySelector<HTMLElement>('[data-act="voice-start"]')?.focus();
}

export function closeDock(): void {
  if (starting) {
    ++callEpoch;
    starting = false;
  }
  voice.open = false;
  voice.bubbleExpanded = false;
  if (!active()) {
    voice.originThreadId = null;
    voice.originThreadTitle = "Live chat";
  }
  paint();
}

export function haltVoiceInput(): void {
  cancelVoiceNote();
  stopVoiceReview();
  reviewPause = undefined;
  reconnectForSpeech = false;
  creationRequests.clear();
  const hadCall = !!ownedSession;
  const hadPlan = !!voice.workspace;
  ++callEpoch;
  ++voiceTurnSeq;
  resetEchoState();
  const lease = callLease;
  callLease = null;
  lease?.release();
  voice.workspace = null;
  voice.snap = null;
  handledTurns.clear();
  voice.feed = [];
  voice.interim = "";
  starting = false;
  ownedSession = null;
  voice.hold = false;
  voice.micMuted = true;
  voice.busy = false;
  voice.draft = "";
  voice.bubblePos = null;
  voice.speedPop = false;
  playback = null;
  capture.stopAudioInput();
  stopSpeaking();
  wsClient.close((ok) => {
    voice.wsOk = ok;
  });
  stopCallTimer();
  planUi.reset(true);
  if (hadPlan) emit("rp");
  if (hadCall) emit("voice-lines");
}

export async function afterVoiceCommand(args: string, status?: VoiceStatus & { transcriptCard?: VoiceTranscriptCard }): Promise<void> {
  const sub = args.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  if (!status?.state) {
    await refreshVoice();
    return;
  }
  if (sub === "off" || sub === "stop") {
    haltVoiceInput();
    voice.status = status;
    if (status.transcriptCard) transcriptCache.set(status.transcriptCard.sessionId, status.transcriptCard);
    closeDock();
  } else if (sub === "on" || sub === "start") {
    ++callEpoch;
    rememberOrigin();
    enterCall(status);
  } else useStatus(status);
  emit("voice");
}

export function resetVoiceSettingsDraft(): void {
  catalogUi.resetSettingsDraft();
}

export function syncVoiceSettingsDraft(): void {
  catalogUi.syncSettingsDraft();
}

export function voiceSettingsHtml(): string {
  return catalogUi.voiceSettingsHtml();
}

export function initVoice(): void {
  returnToVoiceHome = bindVoiceEvents({
    voice,
    transcriptCache,
    dockView,
    capture,
    catalogUi,
    planUi,
    cfg,
    active,
    starting: () => starting,
    stopping: () => stopping,
    ownsCall,
    mayCapture,
    sameOrigin,
    isRealtimeTransport,
    callEpoch: () => callEpoch,
    ownedSession: () => ownedSession,
    originProjectId: () => originProjectId,
    originWorktree: () => originWorktree,
    originOptions: () => originOptions,
    reviewPause: () => reviewPause,
    setHold: (v) => {
      voice.hold = v;
    },
    playback: () => playback,
    setPlayback: (next) => {
      playback = next;
    },
    closePlaybackMenu,
    visibleVoicePlan,
    openDock,
    closeDock,
    haltVoiceInput,
    startSession,
    stopSession,
    bargeIn,
    stopSpeaking,
    resumeListening,
    connectWs,
    hasWsSocket: () => !!wsClient.socket(),
    sendWsJson: (payload) => wsClient.sendJson(payload),
    pauseForReview,
    releaseReview,
    refreshVoice,
    refreshSnapshot,
    refreshVoiceCatalog,
    saveVoiceConfig,
    resetVoiceSettingsDraft,
    dispatch,
    paint,
  });
}
