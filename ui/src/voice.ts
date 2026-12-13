import { micOn, micOff, micLevel } from "./mic-feedback";
import { initFieldMics } from "./field-mic";
import { esc, icon, $ } from "./dom";
import { getLang } from "./i18n";
import { state, emit, persist, on, toast, activeThread, type RpTab } from "./state";
import { get, put, post, tryGet, wsUrl, ApiError } from "./api";
import { acts } from "./actions";
import { voiceControl } from "./voice-controls";
import { openThread, loadProjects, loadWork, loadThreads, refreshMessages, setGear, registerRun, selectProject } from "./data";
import { notifyBrowserResize } from "./browser-pane";
import { openWorkItem, showPanel } from "./panels";
import { openReviewWorkspace } from "./outputs";
import { openExternalUrl } from "./native";
import { dictationNotice, initDictation, micSupported, stopMic } from "./mic";
import { initDuet, stopReading } from "./duet";
import { initReviewVoice, audioReviewActive, stopVoiceReview, cancelVoiceNote, reviewVoiceReady, syncVoiceReview } from "./review-voice";
import { createVoiceReview } from "./review-board";
import { initLocalVoice, localEngine, localSpeaker, localVoiceHtml, refreshLocalPacks } from "./local-voice";
import { previewVoiceFleet, showWorkingModes } from "./fleet";
import { modeLabel } from "./modes";
import { confirmBox } from "./overlays";
import type { Gear, Message, VoiceBridge, VoiceClientAction, VoiceTranscriptCard } from "./types";
import { startPcmCapture, stopPcmCapture, setPcmMicMuted, playPcm24k, flushPcmPlayback, setPcmAgentMuted, isPcmCapturing } from "./audio-pcm";
import { showVisual, type VisualState } from "./voice-visual";
import { voicePlanHtml, fleetResult, type VoiceStepEdit } from "./voice-plan";
import { checkingVoiceDevice, initVoiceReadiness, syncVoiceReadiness, voiceReadinessHtml } from "./voice-readiness";
import "./voice-surface.css";

type Provider = "gemini_live" | "openai_realtime" | "xai_realtime" | "local_whisper_piper";
type SState = "idle" | "listening" | "thinking" | "speaking" | "interrupted";
export interface VoiceConfig {
  enabled: boolean; provider: Provider; duplex: boolean; workspaceCoordinator?: boolean; speaker: string; speed: number;
  localWhisperUrl: string; localPiperUrl: string; keychainConfigured: Record<string, boolean>;
  localVoiceSource?: "built_in" | "http"; localTtsEngine?: "piper" | "kokoro" | "kitten"; localKittenReady?: boolean;
  localKokoroUrl?: string; localKokoroSpeaker?: string; localPackSpeaker?: string; localPiperSpeaker?: string;
  localWhisperReady?: boolean; localKokoroReady?: boolean; localPiperReady?: boolean;
  localOnlyDictation?: boolean; readRepliesAfterDictation?: boolean;
}
interface VoiceStatus { config: VoiceConfig; state: { active: boolean; sessionId: string | null; activeSpeaker?: string | null; sessionState: SState; activeProjectId: string | null; lastTranscript: string; lastReply: string; bargeInCount: number }; bridge?: VoiceBridge }
export interface WorkspaceVoiceStep {
  id: string; action: string; projectId: string; project: string; threadId: string; title: string;
  worktree: string; provider: string; model: string; shieldMode: string; runId?: string; agent?: string;
  prompt: string; status: string; previousPrompt?: string; reviewId?: string;
  gear?: Gear; independentReview?: boolean;
  choices?: { threadId: string; title: string; project: string; worktree: string }[];
}
export interface WorkspaceVoicePlan {
  sessionId: string; planId: string; phase: "briefing" | "choose" | "review" | "result" | "canceled";
  summary: string; steps: WorkspaceVoiceStep[]; isChecked?: boolean;
}
export interface Snapshot { projects: { id: string; name: string; activeThreads: number; needsOkCount: number; activeWorkersCount: number; readyToShipCount: number }[]; needsOkCount: number; activeWorkersCount: number; readyToShipCount: number; quotas?: { plans: any[] }; spokenSummary: string }
interface Result {
  userTurnId?: string; userCreatedAt?: string; replyTurnId?: string; replyCreatedAt?: string; transcript?: string;
  action: string;
  spokenResponse: string;
  threadId?: string;
  triageItem?: { title?: string } | null;
  clientAction?: VoiceClientAction | null;
  client_action?: VoiceClientAction | null;
  steered?: boolean;
}

export const PROVIDERS: [Provider, string][] = [["gemini_live", "Gemini 4 Live"], ["openai_realtime", "OpenAI Realtime"], ["xai_realtime", "xAI Realtime"], ["local_whisper_piper", "Local Whisper"]];
const SPEAKERS: Record<Provider, string[]> = {
  gemini_live: ["Kore", "Puck", "Charon", "Aoede", "Fenrir", "Sulafat", "Zephyr", "Leda", "Orus", "Achernar", "Achird", "Algenib", "Algieba", "Alnilam", "Autonoe", "Callirrhoe", "Despina", "Enceladus", "Erinome", "Gacrux", "Iapetus", "Laomedeia", "Pulcherrima", "Rasalgethi", "Sadachbia", "Sadaltager", "Schedar", "Umbriel", "Vindemiatrix", "Zubenelgenubi"],
  openai_realtime: ["alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse", "marin", "cedar"],
  xai_realtime: ["eve", "ara", "rex", "sal", "leo"],
  local_whisper_piper: ["en_US-amy-medium", "en_US-ryan-medium", "es_ES-davefx-medium", "es_MX-claude-high"],
};
interface VoiceOption {
  id: string;
  name: string;
  gender: string;
  languageCode: string;
  accent: string;
  style: string;
  classic: boolean;
}
interface VoiceCatalog {
  provider: Provider;
  model: string;
  source: string;
  voices: VoiceOption[];
  languages: string[];
}
type DockPosition = { left: number; top: number };
type VoiceSpeaker = "you" | "coordinator";
interface Caption {
  who: VoiceSpeaker;
  text: string;
  turnId: string;
  createdAt: string;
  interim: boolean;
}

export const voice: {
  workspace: WorkspaceVoicePlan | null;
  open: boolean; collapsed: boolean; speedPop: boolean; bubbleExpanded: boolean; originThreadId: string | null; originThreadTitle: string;
  status: VoiceStatus | null; snap: Snapshot | null; feed: Caption[]; interim: string;
  result: Result | null; draft: string; lastActionLabel: string; setupNotice: string; heard: boolean; busy: boolean; speakerOn: boolean; micMuted: boolean; recOn: boolean; pcmOn: boolean; level: number; wsOk: boolean; hold: boolean;
  startedAtMs: number; elapsedSec: number; bubblePos: { left: number; top: number } | null;
} = {
  workspace: null, open: false, collapsed: false, speedPop: false, bubbleExpanded: false, originThreadId: null, originThreadTitle: "Live chat",
  status: null, snap: null, feed: [], interim: "", result: null, draft: "", lastActionLabel: "", setupNotice: "",
  heard: false, busy: false, speakerOn: true, micMuted: false, recOn: false, pcmOn: false, level: 0, wsOk: false, hold: false,
  startedAtMs: 0, elapsedSec: 0, bubblePos: null,
};

export const transcriptCache = new Map<string, VoiceTranscriptCard>();
let ws: WebSocket | null = null;
let wsRetry = 0;
let wsReconnectTimer: number | undefined;
let wsIntentionalClose = false;
let rec: any = null;
let audio: HTMLAudioElement | null = null;
let callTimer: number | undefined;
let bargeLoudStreak = 0;
let callEpoch = 0;
let inputEpoch = 0;
let starting = false;
let stopping = false;
let ownedSession: string | null = null;
let originProjectId: string | null = null;
let originWorktree = "main";
let originOptions: { gear: Gear; model: string; effort: string; shieldMode: string } | null = null;

export const voiceRequestEpoch = () => callEpoch;
const sameOrigin = () => voice.originThreadId === state.threadId && originProjectId === state.projectId && originWorktree === state.worktree;
const ownsCall = () => !!ownedSession && ownedSession === voice.status?.state.sessionId && active() && !stopping;
const mayCapture = () => ownsCall() && !state.demo && state.live && !voice.micMuted && (!!cfg()?.duplex || voice.hold);


const fmtClock = (d = new Date()) => d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit", hour12: true });
const fmtTimer = (sec: number) => `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;
export const fmtMinSec = (sec: number) => `${Math.floor(sec / 60)}m ${String(sec % 60).padStart(2, "0")}s`;

function startCallTimer(): void {
  clearInterval(callTimer);
  voice.startedAtMs = Date.now();
  voice.elapsedSec = 0;
  callTimer = window.setInterval(() => {
    if (!active()) { clearInterval(callTimer); return; }
    voice.elapsedSec = Math.max(0, Math.floor((Date.now() - voice.startedAtMs) / 1000));
    const txt = fmtTimer(voice.elapsedSec);
    document.querySelectorAll<HTMLElement>('[data-testid="voice-timer"], [data-testid="voice-bubble-timer"]').forEach((t) => { t.textContent = txt; });
  }, 1000);
}
function stopCallTimer(): number {
  clearInterval(callTimer);
  const dur = voice.startedAtMs ? Math.max(1, Math.round((Date.now() - voice.startedAtMs) / 1000)) : voice.elapsedSec;
  voice.startedAtMs = 0;
  return dur;
}

const sstate = (): SState => voice.status?.state.sessionState ?? "idle";
const active = () => !!voice.status?.state.active;
export const canSetupVoice = () => !!voice.status && !active() && !starting && !stopping;
const cfg = (): VoiceConfig | null => voice.status?.config ?? null;
const dock = () => document.getElementById("voice-dock");
// Keep a reference when the center is rebuilt or the Settings dialog closes.
let miniHost: HTMLElement | null = null;
const bubble = () => miniHost ??= document.getElementById("voice-bubble");

// ---------- data ----------
let voiceCatalog: VoiceCatalog | null = null;
let voiceCatalogLoading = false;
let voiceCatalogRequest = 0;
let pendingProvider: Provider | null = null;

function browserVoices(): SpeechSynthesisVoice[] {
  // Never send local replies to a network-backed system voice.
  return window.speechSynthesis?.getVoices().filter(v => v.localService) ?? [];
}

const usesBrowserVoices = (p: Provider) => !state.demo && p === "local_whisper_piper"
  && !cfg()?.localVoiceSource && cfg()?.provider === p && voice.status?.bridge?.transport === "browser_fallback";

function deviceCatalog(provider: Provider): VoiceCatalog {
  const voices = browserVoices().map(v => ({ id: v.name, name: v.name, gender: "",
    languageCode: v.lang, accent: v.lang, style: "Device voice", classic: true }));
  return { provider, model: "device", source: "browser", voices,
    languages: [...new Set(voices.map(v => v.languageCode))] };
}
let voiceLangFilter = "classic";
let voiceSearch = "";
const langDisplayNames = typeof Intl !== "undefined" && (Intl as any).DisplayNames
  ? new (Intl as any).DisplayNames(["en"], { type: "language" })
  : null;

function languageLabel(code: string): string {
  const manual: Record<string, string> = {
    "es-419": "Spanish (Latin America)",
    "ar-001": "Arabic (Modern Standard)",
  };
  if (manual[code]) return manual[code];
  try {
    return langDisplayNames?.of(code) || code;
  } catch {
    return code;
  }
}

function alignVoiceFilterToSpeaker(cat: VoiceCatalog, speaker: string): void {
  const cur = cat.voices.find((v) => v.id === speaker);
  if (!cur) return;
  if (cur.classic) {
    if (voiceLangFilter !== "classic" && voiceLangFilter !== "all" && !cat.voices.some((v) => v.id === speaker && v.languageCode === voiceLangFilter)) {
      voiceLangFilter = "classic";
    }
  } else {
    voiceLangFilter = cur.languageCode || "all";
  }
}

export async function refreshVoiceCatalog(providerOverride?: Provider, force = false): Promise<void> {
  const p = providerOverride ?? cfg()?.provider ?? "local_whisper_piper";
  const hasKey = !!cfg()?.keychainConfigured?.[p];
  if (
    !force &&
    voiceCatalog &&
    voiceCatalog.provider === p && voiceCatalog.voices.length &&
    (voiceCatalog.source === "browser") === usesBrowserVoices(p) &&
    (p !== "gemini_live" || !hasKey || voiceCatalog.source === "live_api")
  ) {
    return;
  }
  if (pendingProvider === p && !force) return;
  const request = ++voiceCatalogRequest;
  pendingProvider = p;
  voiceCatalogLoading = true;
  try {
    const res = usesBrowserVoices(p) ? deviceCatalog(p) :
      await tryGet<VoiceCatalog | null>(`/api/voice/voices?provider=${encodeURIComponent(p)}`, null);
    if (request === voiceCatalogRequest && res && Array.isArray(res.voices)) {
      voiceCatalog = res;
      if (res.provider === "gemini_live") {
        alignVoiceFilterToSpeaker(res, cfg()?.speaker ?? "");
      } else {
        voiceLangFilter = "classic";
      }
      const activeElId = document.activeElement?.id;
      if (state.view === "settings" && activeElId !== "voice-search" && activeElId !== "voice-speaker" && activeElId !== "voice-lang-filter") {
        emit("settings");
      }
    }
  } finally {
    if (request === voiceCatalogRequest) {
      voiceCatalogLoading = false;
      pendingProvider = null;
      if (voice.speedPop && ownsCall()) paint();
    }
  }
}

function useStatus(status: VoiceStatus): void {
  if (cfg() && (cfg()?.provider !== status.config.provider || cfg()?.localVoiceSource !== status.config.localVoiceSource ||
      cfg()?.localOnlyDictation !== status.config.localOnlyDictation)) stopMic(true);
  if (ownedSession && (!status.state.active || status.state.sessionId !== ownedSession || status.config.provider !== cfg()?.provider)) {
    haltVoiceInput();
    voice.open = false;
    toast("The voice session changed. This window stopped listening.");
  }
  if (ownsCall() && cfg()?.duplex && !status.config.duplex) {
    voice.hold = false;
    voice.micMuted = true;
    stopAudioInput();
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
let snapshotRequest = 0;
async function refreshSnapshot(): Promise<void> {
  const epoch = callEpoch, request = ++snapshotRequest;
  const result = await tryGet<Snapshot | null>("/api/voice/snapshot", null);
  if (epoch !== callEpoch || request !== snapshotRequest || !ownsCall()) return;
  voice.snap = result;
  if (visibleVoicePlan() && state.rpTab === "voice") {
    if (!result) toast("Could not refresh the workspace briefing.", true);
    emit("rp");
  }
  paint();
}
let configQueue = Promise.resolve();
export function saveVoiceConfig(patch: Record<string, unknown>): Promise<boolean> {
  const epoch = callEpoch;
  const provider = cfg()?.provider;
  const pending = configQueue.then(() => persistVoiceConfig(patch, epoch, provider));
  configQueue = pending.then(() => undefined, () => undefined);
  return pending;
}

async function persistVoiceConfig(patch: Record<string, unknown>, epoch: number, prevProv?: Provider): Promise<boolean> {
  try {
    if (epoch !== callEpoch || starting || stopping || prevProv !== cfg()?.provider) return false;
    const playbackOnly = !state.demo && ownsCall() && Object.keys(patch).every(k => k === "speed" || k === "speaker");
    const result = await put<VoiceStatus>("/api/voice/config", playbackOnly
      ? { ...patch, sessionId: ownedSession, expectedProvider: prevProv }
      : patch);
    if (callEpoch !== epoch || starting || stopping) { void refreshVoice(); return false; }
    useStatus(result);
    emit("voice");
    if (voice.status?.config?.provider && (voice.status.config.provider !== prevProv ||
        prevProv === "local_whisper_piper" && ("localVoiceSource" in patch || "localTtsEngine" in patch))) {
      voiceLangFilter = "classic";
      voiceSearch = "";
      void refreshVoiceCatalog(voice.status.config.provider, true);
    }
    return true;
  } catch (e) {
    toast(e instanceof ApiError && e.code === "ssrf_blocked" ? "Local voice servers must run on this computer (127.0.0.1 or localhost)." : e instanceof ApiError && e.status === 0 ? "Voice settings are saved by the engine, which is not running." : (e as Error).message, true);
    emit("voice"); return false;
  }
}

// ---------- speech out ----------
function speak(text: string, workspace = false): void {
  if (!text || !voice.speakerOn || state.demo) return;
  // Workspace results stay on this device. A realtime conversation provider
  // does not receive cross-project names or results for speech synthesis.
  if (!workspace && isRealtimeTransport()) {
    try { window.speechSynthesis?.cancel(); } catch { /* none */ }
    return;
  }
  const c = cfg();
  try {
    const synth = window.speechSynthesis; if (!synth) return;
    synth.cancel();
    const u = new SpeechSynthesisUtterance(text);
    u.rate = c?.speed ?? 1;
    const voices = browserVoices();
    const v = voices.find(x => x.name === c?.speaker)
      ?? voices.find(x => x.lang.toLowerCase().startsWith(localStorage.getItem("vc.lang") === "es" ? "es" : "en"))
      ?? voices[0];
    if (!v) {
      voice.setupNotice = "No on-device voice is available. Read the reply here.";
      paintFeed();
      return;
    }
    u.voice = v;
    u.lang = v?.lang ?? (localStorage.getItem("vc.lang") === "es" ? "es-ES" : "en-US");
    u.onstart = () => { if (active()) setLocalState("speaking"); };
    u.onend = () => { if (sstate() === "speaking") setLocalState("listening"); };
    synth.speak(u);
  } catch { /* silent environments just show the text */ }
}
function stopSpeaking(): void {
  try { window.speechSynthesis?.cancel(); } catch { /* none */ }
  flushPcmPlayback();
  if (audio) { audio.pause(); audio = null; }
}
function setLevel(lvl: number): void {
  voice.level = lvl;
  const fill = document.querySelector<HTMLElement>("[data-meter-fill]");
  if (fill) fill.style.width = `${Math.round(Math.max(0, Math.min(1, lvl)) * 100)}%`;
  if (!isRealtimeTransport() && sstate() === "speaking" && cfg()?.duplex !== false && !voice.micMuted && lvl > 0.18) {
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
  paintState();
}

function bridgeInfo(): VoiceBridge {
  if (voice.status?.bridge) return voice.status.bridge;
  const p = cfg()?.provider ?? "local_whisper_piper";
  const ready = !!cfg()?.keychainConfigured?.[p];
  if (p === "local_whisper_piper") {
    const c = cfg();
    const transport = !c || c.localVoiceSource === "built_in" ? `local_whisper_${c?.localTtsEngine ?? "kokoro"}_pack`
      : localEngine(c) === "Kokoro" ? "local_whisper_kokoro_http" : "local_whisper_piper_http";
    return { transport, ready, sampleRate: 24000, detail: ready ? "Local voice" : "Check local speech in Settings." };
  }
  if (!ready) return { transport: "browser_fallback", ready: true, sampleRate: 24000, detail: "Browser speech active" };
  const map: Record<string, string> = { gemini_live: "gemini_live_ws", openai_realtime: "openai_realtime_ws", xai_realtime: "xai_realtime_ws" };
  return { transport: map[p] ?? "browser_fallback", ready: true, sampleRate: 24000, detail: "Ready for 24 kHz PCM streaming" };
}
function isRealtimeTransport(): boolean {
  const tr = voice.status?.bridge?.transport ?? bridgeInfo().transport;
  return tr === "gemini_live_ws" || tr === "openai_realtime_ws" || tr === "xai_realtime_ws";
}

function openReviewFromVoice(transcript: string): void {
  const match = transcript.trim().replace(/[.!?]+$/, "").match(/^(?:please\s+)?(?:open|show(?:\s+me)?)\s+(?:the\s+)?(.+)$/i);
  if (!match) return;
  const request = match[1];
  const review = "(?:review(?: workspace| panel| pane| tab)?|artifacts)";
  const direct = request.match(new RegExp(`^${review}$`, "i"));
  if (direct) { void executeVoiceClientAction({ type: "open_review" }); return; }
  const named = request.match(new RegExp(`^${review}\\s+(?:for|in)\\s+(.+)$|^(.+)\\s+${review}$`, "i"));
  if (!named) return;
  const target = (named[1] ?? named[2]).trim().replace(/^["“]|["”]$/g, "").toLocaleLowerCase();
  const threads = state.threads.filter((thread) => !thread.archived && thread.title.trim().toLocaleLowerCase() === target);
  const projects = state.projects.filter((project) => !project.archived && project.name.trim().toLocaleLowerCase() === target);
  if (threads.length === 1 && !projects.length) {
    void executeVoiceClientAction({ type: "open_review", threadId: threads[0].id });
  } else if (projects.length === 1 && !threads.length) {
    void executeVoiceClientAction({ type: "open_review", projectId: projects[0].id });
  } else {
    toast(threads.length || projects.length ? "Choose the project or conversation to review." : "No matching project or conversation. Open it first, then say “open review.”");
  }
}

const handledTurns = new Set<string>();
const creationRequests = new Set<string>();
let reviewPause: { sessionId: string; requestId: string; ending?: string; resume?: boolean } | undefined;
let reconnectForSpeech = false;

function pauseForReview(id: string): boolean {
  if (!ownedSession || !ownsCall() || reviewPause) return false;
  ++inputEpoch;
  voice.micMuted = true;
  voice.hold = false;
  voice.interim = "";
  offerBrowser = false;
  stopRec();
  stopSpeaking();
  setPcmMicMuted(true);
  if (!voice.pcmOn) stopPcmCapture();
  paintState();
  reconnectForSpeech = isRealtimeTransport();
  reviewPause = { sessionId:ownedSession, requestId:id };
  if (wsSend({type:"review_note_start", ...reviewPause})) return true;
  reviewPause = undefined;
  return false;
}
function releaseReview(id: string, canceled: boolean): void {
  voice.pcmOn = false;
  if (reviewPause?.requestId !== id) return;
  const type = reviewPause.ending = canceled ? "review_note_cancel" : "review_note_end";
  wsSend({ type, sessionId:reviewPause.sessionId, requestId:id });
  paintState();
}
function resumeListening(): void {
  if (!ownsCall() || state.demo || reviewPause) return;
  if (reconnectForSpeech || !ws) { reconnectForSpeech = false; connectWs(); }
  voice.micMuted = false;
  voice.hold = cfg()?.duplex === false;
  void startAudioInput();
  paint();
}
function handleWsJson(m: any): void {
  if (m.type !== "voice.state" && m.sessionId && m.sessionId !== ownedSession) return;
  if (m.type === "voice.review_note") {
    const pause = reviewPause;
    if (!pause || pause.sessionId !== m.sessionId || pause.requestId !== m.requestId) return;
    if (m.phase === "ready" && !pause.ending) void reviewVoiceReady(m.sessionId, m.requestId);
    if ((m.phase === "ended" || m.phase === "canceled") && pause.ending) {
      reviewPause = undefined;
      if (pause.resume) resumeListening();
    } else if (m.phase === "error") {
      reviewPause = undefined;
      cancelVoiceNote("The call could not switch to local dictation.");
      stopVoiceReview("The call could not switch to local review. Live microphone muted.");
      toast("Voice review is unavailable. End the call and try again.", true);
    }
    return;
  }
  if (reviewPause && m.type !== "voice.state") return;
  switch (m.type) {
    case "voice.state":
      if (ownedSession && (m.active === false || (m.sessionId && m.sessionId !== ownedSession))) {
        haltVoiceInput();
        voice.open = false;
        if (voice.status) Object.assign(voice.status.state, { active: false, sessionId: null, sessionState: "idle" });
        paint();
        void refreshVoice();
        break;
      }
      if (voice.status) voice.status = { ...voice.status, state: { ...voice.status.state, sessionState: m.sessionState, active: m.active ?? voice.status.state.active, bargeInCount: m.bargeInCount ?? voice.status.state.bargeInCount } };
      if (m.sessionState === "interrupted") flushPcmPlayback();
      paintState(); break;
    case "voice.bridge":
      if (voice.status) voice.status = { ...voice.status, bridge: { transport: m.transport, ready: !!m.ready, sampleRate: m.sampleRate ?? 24000, detail: m.detail ?? "" } };
      paintState(); break;
    case "voice.transcript":
      voice.interim = "";
      push("you", m.text, m);
      if (active() && !cfg()?.workspaceCoordinator && isRealtimeTransport() && m.interim !== true && m.final !== false && typeof m.text === "string") openReviewFromVoice(m.text);
      break;
    // Only the requesting socket receives this response. voice.reply is
    // also broadcast for HTTP requests and must never launch a second run.
    case "voice.control": {
      const socket=ws;
      const live=()=>ownsCall() && !reviewPause && ws===socket && ownedSession===m.sessionId && !!cfg()?.workspaceCoordinator;
      if(!live()) break;
      void voiceControl(m.tool,m.args,m.sessionId,live).catch(()=>({status:"unconfirmed"})).then(result=>{
        if(live())wsSend({type:"workspace_result",requestId:m.requestId,sessionId:m.sessionId,result});
      });
      break;
    }
    case "voice.workspace_changed":
      if(ownsCall())void Promise.all([loadProjects(),loadThreads()]).then(()=>{
        if(!ownsCall()||ownedSession!==m.sessionId)return;
        const t=activeThread();
        if(t&&m.threadId===t.id&&t.model){
          state.model=t.model;state.gear=t.gear;persist();
          if(t.id===voice.originThreadId&&originOptions)Object.assign(originOptions,{model:t.model,gear:t.gear});
        }
        emit("projects","threads","composer");
      });
      break;
    case "voice.dispatch":
      if (m.interim === true || m.final === false) break;
      if (ownsCall() && (m.clientAction ?? m.client_action)) {
        if (m.replyTurnId && handledTurns.has(m.replyTurnId)) break;
        if (m.replyTurnId) handledTurns.add(m.replyTurnId);
        void executeVoiceClientAction(m.clientAction ?? m.client_action);
      }
      break;
    case "voice.reply": {
      if (m.action === "realtime_reply") {
        push("coordinator", m.text, m);
        paint();
        break;
      }
      push("coordinator", m.text, m);
      const clientAction: VoiceClientAction | null = m.clientAction ?? m.client_action ?? null;
      voice.result = { action: m.action, spokenResponse: m.text, threadId: m.threadId, clientAction, steered: !!m.steered };
      if (m.steered) {
        setActionLabel("Steered active run");
        void refreshMessages();
        emit("composer");
      }
      if (!m.steered && m.action === "needs_ok_gated") {
        setActionLabel("Waiting for your OK");
      } else if (!m.steered && m.action === "run_canceled") {
        setActionLabel("Stopped active run");
        void refreshMessages();
      }
      // The engine sends exactly one audio or fallback event. A timer here
      // previously played a second voice whenever Piper took over 450 ms.
      void loadWork(); void loadThreads(); paint(); break;
    }
    case "voice.audio_pcm": {
      try { window.speechSynthesis?.cancel(); } catch { /* none */ }
      if (m.dataBase64 && voice.speakerOn) playPcm24k(m.dataBase64, m.sampleRate || 24000, cfg()?.speed ?? 1);
      break;
    }
    case "voice.tts_audio": {
      if (!voice.speakerOn || (m.sessionId && m.sessionId !== ownedSession)) break;
      if (m.piperUnavailable || m.kokoroUnavailable) {
        voice.setupNotice = "Local speech couldn’t use this voice. Trying on-device speech.";
        paintFeed();
      }
      if (m.audioBase64) {
        try {
          const player = new Audio(`data:${m.mime || "audio/wav"};base64,${m.audioBase64}`);
          audio = player;
          player.defaultPlaybackRate = player.playbackRate = cfg()?.speed ?? 1;
          void player.play().catch(() => {
            if (audio === player && ownsCall() && !isRealtimeTransport()) speak(m.text);
          });
        } catch { if (!isRealtimeTransport()) speak(m.text); }
      } else if (m.workspace || !isRealtimeTransport()) speak(m.text, !!m.workspace);
      break;
    }
    case "voice.triage_alert": toast("A voice request needs your OK. It is in Work > Needs OK.", true); void loadWork(); break;
    case "voice.error":
      voice.setupNotice = m.message || "Voice ran into a problem.";
      paintFeed();
      toast(voice.setupNotice, true);
      break;
  }
}

// ---------- websocket ----------
function closeWs(): void {
  wsIntentionalClose = true;
  clearTimeout(wsReconnectTimer);
  wsReconnectTimer = undefined;
  wsRetry = 0;
  const cur = ws;
  ws = null;
  if (cur) {
    try { cur.close(); } catch { /* none */ }
  }
  voice.wsOk = false;
}

function connectWs(): void {
  if (!ownsCall() || state.demo || !state.live) return;
  clearTimeout(wsReconnectTimer);
  wsReconnectTimer = undefined;
  wsIntentionalClose = false;
  const prev = ws;
  ws = null;
  if (prev) {
    try { prev.onclose = null; prev.onerror = null; prev.close(); } catch { /* none */ }
  }
  const sock = new WebSocket(wsUrl("/ws/voice"));
  sock.binaryType = "arraybuffer";
  ws = sock;
  sock.onopen = () => {
    if (ws !== sock) return;
    wsRetry = 0;
    voice.wsOk = true;
    if (reviewPause?.ending) wsSend({type:reviewPause.ending,sessionId:reviewPause.sessionId,requestId:reviewPause.requestId});
    paintState();
  };
  sock.onclose = () => {
    if (ws !== sock) return;
    ws = null;
    voice.wsOk = false;
    paintState();
    if (reviewPause || reconnectForSpeech) {
      cancelVoiceNote("Connection closed. Draft kept. Microphone muted.");
      stopVoiceReview("Connection closed. Review paused. Microphone muted.");
      return;
    }
    if (!wsIntentionalClose && active()) {
      wsRetry = Math.min(wsRetry + 1, 6);
      const delay = Math.min(30000, 800 * 2 ** (wsRetry - 1));
      wsReconnectTimer = window.setTimeout(() => {
        if (!wsIntentionalClose && active()) connectWs();
      }, delay);
    }
  };
  sock.onerror = () => {
    if (ws !== sock) return;
    voice.wsOk = false;
    try { sock.close(); } catch { /* none */ }
  };
  sock.onmessage = (ev) => {
    if (ws !== sock) return;
    if (reviewPause && typeof ev.data !== "string") return;
    if (ev.data instanceof ArrayBuffer) {
      try { window.speechSynthesis?.cancel(); } catch { /* none */ }
      if (voice.speakerOn) playPcm24k(ev.data, voice.status?.bridge?.sampleRate ?? 24000, cfg()?.speed ?? 1);
      return;
    }
    if (ev.data instanceof Blob) {
      try { window.speechSynthesis?.cancel(); } catch { /* none */ }
      void ev.data.arrayBuffer().then((buf) => { if (ws === sock && !reviewPause && voice.speakerOn) playPcm24k(buf, voice.status?.bridge?.sampleRate ?? 24000, cfg()?.speed ?? 1); });
      return;
    }
    let m: any; try { m = JSON.parse(ev.data); } catch { return; }
    handleWsJson(m);
  };
}
function wsSend(o: unknown): boolean { if (ws && ws.readyState === 1) { ws.send(JSON.stringify(o)); return true; } return false; }
// Partials are disposable. Only a final turn belongs in the saved transcript,
// and the same turn can arrive via both the HTTP reply and its socket echo.
let captionIndex = 0;
function push(who: VoiceSpeaker, text: string, details: {
  turnId?: string; createdAt?: string; sessionId?: string; interim?: boolean; final?: boolean;
} = {}): void {
  if (!ownsCall() || (details.sessionId && details.sessionId !== ownedSession) || !text?.trim()) return;
  const interim = details.interim === true || details.final === false;
  const prior = voice.feed.findIndex(c => c.who === who && (details.turnId ? c.turnId === details.turnId : c.interim));
  const old = voice.feed[prior];
  if (old && !old.interim) return;
  const row: Caption = {
    who, text, interim, turnId: details.turnId || old?.turnId || "local-" + ++captionIndex,
    createdAt: old?.createdAt || details.createdAt || new Date().toISOString(),
  };
  // A new utterance supersedes any abandoned partial from the same speaker.
  if (prior >= 0) voice.feed[prior] = row;
  else voice.feed = [...voice.feed.filter(c => c.who !== who || !c.interim), row];
  if (who === "you") voice.interim = "";
  paintFeed();
  emit("voice-lines");
}

export function liveVoiceMessages(): Message[] {
  if (!ownsCall() || !sameOrigin() || !voice.originThreadId) return [];
  const threadId = voice.originThreadId;
  const rows = voice.interim ? [...voice.feed, { who: "you", text: voice.interim, turnId: "recognition",
    interim: true, createdAt: new Date().toISOString() }] : voice.feed;
  return rows.map(row => ({
    id: `voice-${ownedSession}-${row.who}-${row.turnId}`, threadId, kind: "voice_turn",
    role: row.who === "you" ? "user" : "assistant", content: row.text, createdAt: row.createdAt,
    meta: { sessionId: ownedSession, turnId: row.turnId, interim: row.interim },
  }));
}

// ---------- speech in ----------
// A manual tap grants one utterance. Stop only the input after handing the
// completed turn to the transport. Its pending reply stays on the same call.
function finishManualTurn(): void {
  if (!voice.hold) return;
  voice.hold = false;
  voice.micMuted = true;
  voice.interim = "";
  stopAudioInput();
  paint();
}

function startRec(): void {
  const w = window as any; const Ctor = w.SpeechRecognition || w.webkitSpeechRecognition;
  if (!Ctor) { voice.heard = false; finishManualTurn(); return; }
  stopRec();
  rec = new Ctor(); rec.lang = getLang() === "es" ? "es-ES" : "en-US"; rec.continuous = !voice.hold; rec.interimResults = true;
  const session = rec;
  rec.onstart = () => { if (rec === session && mayCapture()) micOn("recognition"); };
  rec.onresult = (e: any) => {
    if (!mayCapture() || rec !== session) return;
    micOn("recognition");
    micLevel("recognition", .65);
    let interim = ""; let fin = "";
    for (let i = e.resultIndex; i < e.results.length; i++) {
      const r = e.results[i];
      if (r.isFinal) {
        fin += r[0].transcript;
        if (voice.hold && fin.trim()) break;
      } else interim += r[0].transcript;
    }
    if ((interim || fin) && (sstate() === "speaking" || sstate() === "thinking")) bargeIn(true);
    voice.interim = interim; paintFeed(); emit("voice-lines");
    if (fin.trim()) {
      try { sendSpoken(fin.trim()); }
      finally { finishManualTurn(); }
    }
  };
  rec.onerror = (e: any) => {
    if (!mayCapture() || rec !== session) return;
    const code = String(e?.error ?? "");
    finishManualTurn();
    if (code === "not-allowed" || code === "service-not-allowed" || code === "network" || code === "audio-capture") {
      stopRec();
      if (code === "network" || code === "service-not-allowed") {
        voice.setupNotice = "Browser speech is unavailable. Type a request or choose local speech in Voice settings.";
        paint();
      } else {
        voice.setupNotice = "Microphone permission was blocked. Allow microphone access in Windows Privacy settings.";
        paintFeed();
        toast(voice.setupNotice, true);
      }
    }
  };
  rec.onend = () => {
    if (rec !== session) return;
    micOff("recognition");
    if (voice.hold) { finishManualTurn(); return; }
    if (voice.recOn && mayCapture()) { try { rec.start(); } catch { /* already running */ } }
    else { voice.recOn = false; paintState(); }
  };
  try { rec.start(); voice.recOn = true; voice.heard = true; }
  catch { stopRec(); finishManualTurn(); voice.setupNotice = "Browser speech is unavailable. Type a request or choose local speech in Voice settings."; paint(); }
  paintState();
}
function stopRec(): void {
  const current = rec;
  rec = null; voice.recOn = false;
  if (!current) return;
  micOff("recognition");
  current.onstart = current.onresult = current.onerror = current.onend = null;
  try { if (current.abort) current.abort(); else current.stop(); } catch { /* already stopped */ }
}

// Pending decisions are opt-in for one utterance. Only the local transcript
// dispatcher accepts a selection, and only inside its originating chat.
function decisionChoices() {
  if (state.demo || !ownsCall() || !sameOrigin() || !state.threadId || voice.collapsed || isRealtimeTransport()) return [];
  return state.triage.filter((item) => item.bucket === "Needs OK" && item.status === "pending"
    && item.threadId === state.threadId && (item.projectId || "default") === (state.projectId || "default")
    && (item.worktree || "main") === state.worktree);
}

function commandTarget() {
  const select = document.querySelector<HTMLSelectElement>("#voice-dock #voice-request");
  const selected = select?.value;
  const reviewToken = select?.selectedOptions[0]?.dataset.reviewToken || undefined;
  const id = selected && select?.getClientRects().length && decisionChoices().some((item) =>
    item.id === selected && (item.reviewToken || undefined) === reviewToken) ? selected : undefined;
  if (select) select.value = "";
  const threadId = (ownedSession ? voice.originThreadId : state.threadId) ?? undefined;
  const original = state.threads.find((thread) => thread.id === threadId);
  const saved = ownedSession ? originOptions : null;
  return {
    projectId: (ownedSession ? originProjectId : state.projectId) ?? "default",
    threadId, gear: original?.gear ?? saved?.gear ?? state.gear, triageItemId: id,
    reviewToken: id ? reviewToken : undefined,
    target: ownedSession ? {
      sessionId: ownedSession, worktree: originWorktree,
      model: original?.model ?? saved?.model, effort: original?.effort ?? saved?.effort,
      shieldMode: original?.shieldMode ?? saved?.shieldMode,
    } : undefined,
  };
}

function sendSpoken(text: string): void {
  if (!mayCapture()) return;
  const target = commandTarget();
  const ok = wsSend({ type: "audio_transcript", text, ...target });
  if (!ok) void dispatch(text, target);
  else setLocalState("thinking");
}

// An unavailable provider is never permission to try a different cloud service.
let offerBrowser = false;
function missingInput(): void {
  const local = cfg()?.provider === "local_whisper_piper";
  offerBrowser = !local && micSupported();
  voice.setupNotice = local
    ? "Set up local speech in Voice settings. The microphone is off."
    : offerBrowser ? "Provider unavailable. Browser speech may send audio to an online recognition service. You can also type."
    : "Provider unavailable. Use local speech or add the provider’s API key in Voice settings. You can also type.";
  paint();
}

async function startAudioInput(): Promise<void> {
  if (!mayCapture()) return;
  stopMic(true);
  const epoch = ++inputEpoch;
  setPcmMicMuted(false);
  voice.setupNotice = "";
  const br = bridgeInfo();
  if (br.ready && br.transport !== "browser_fallback" && !state.demo && state.live) {
    const useServerVad = br.transport === "gemini_live_ws" && (cfg()?.duplex ?? true);
    const ok = await startPcmCapture({
      onFrame: (buf) => { if (epoch === inputEpoch && ws?.readyState === 1 && mayCapture()) ws.send(buf); },
      onLevel: (lvl) => setLevel(lvl),
      onCommit: useServerVad ? undefined : () => {
        if (epoch !== inputEpoch || !mayCapture()) return;
        try {
          if (!wsSend({ type: "audio_commit", ...commandTarget() }) && voice.hold) {
            voice.setupNotice = "Voice disconnected. Reconnect and repeat that turn.";
          }
        } finally { finishManualTurn(); }
      },
      onVoiceActivity: useServerVad ? undefined : () => { if (sstate() === "speaking" || sstate() === "thinking") bargeIn(true); },
    });
    if (epoch !== inputEpoch || !mayCapture()) return;
    voice.pcmOn = ok;
    if (ok) { stopRec(); paintState(); syncVoiceReview(); return; }
    finishManualTurn();
    voice.setupNotice = "Could not open your microphone. Allow microphone access in Windows Privacy settings.";
    paint();
    return;
  }
  missingInput();
}

function stopAudioInput(): void {
  ++inputEpoch;
  bargeLoudStreak = 0;
  if (offerBrowser) voice.setupNotice = "";
  offerBrowser = false;
  stopPcmCapture();
  voice.pcmOn = false;
  setLevel(0);
  stopRec();
}

// ---------- client orchestration actions ----------
function setActionLabel(label: string): void {
  voice.lastActionLabel = label.trim();
  document.querySelectorAll<HTMLElement>('[data-testid="voice-action-status"], [data-testid="voice-bubble-action-status"]').forEach((el) => {
    el.textContent = voice.lastActionLabel;
    el.hidden = !voice.lastActionLabel;
  });
}

function normalizeGear(raw: unknown): Gear | null {
  const k = String(raw ?? "").trim().toLowerCase().replace(/[\s_-]+/g, "");
  if (["quick","vectospark","spark"].includes(k)) return "Quick";
  if (["vectoflow","flow","path","followmyplan"].includes(k)) return "VectoFlow";
  if (["orchestrator","orch","director","vectodirector","vectoconduct","conductor","conduct","adaptasneeded"].includes(k)) return "Orchestrator";
  if (["vectohive","hive","vectofleet","fleet"].includes(k)) return "VectoHive";
  return null;
}

function normalizeBrowserUrl(raw: string): string {
  const s = raw.trim();
  if (!s) return "";
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(s)) return s;
  if (/^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(s)) return `http://${s}`;
  return `https://${s}`;
}

function shortUrlLabel(rawUrl: string): string {
  try {
    const u = new URL(rawUrl);
    return u.host.replace(/^www\./, "") || rawUrl;
  } catch {
    return rawUrl.replace(/^https?:\/\//i, "").replace(/\/.*$/, "");
  }
}

function settingsSectionLabel(section: string): string {
  const map: Record<string, string> = {
    general: "Opened Settings",
    github: "Opened GitHub settings",
    vault: "Opened Password Vault",
    connectors: "Opened Connectors",
    voice: "Opened Voice settings",
    providers: "Opened Providers",
    shield: "Opened Safety Shield",
    browser: "Opened Browser settings",
    hooks: "Opened Hooks",
    companion: "Opened Phone Companion",
  };
  return map[section.toLowerCase()] ?? `Opened Settings · ${section}`;
}

let returnToVoiceHome: () => Promise<void>;

let openingFleet = false;
async function reviewFleetStep(button: HTMLElement): Promise<void> {
  const plan = visibleVoicePlan();
  const step = plan?.steps.find(s => s.id === button.dataset.step);
  if (!plan || !step || !fleetResult(step, plan) || !ownsCall() || openingFleet || state.demo ||
      !state.live || voice.busy || button.dataset.planId !== plan.planId) return;
  const origin = state.threadId;
  openingFleet = true;
  try {
    // A stale cached list cannot authorize a new team proposal.
    const [threads, projects, worktrees] = await Promise.all([
      get<{threads:typeof state.threads}>("/api/threads"),
      get<{projects:typeof state.projects}>("/api/projects"),
      get<{worktrees:typeof state.worktrees}>(`/api/projects/${encodeURIComponent(step.projectId)}/worktrees`),
    ]);
    if (plan !== visibleVoicePlan() || origin !== state.threadId || !ownsCall() || state.view !== "chat") return;
    const task = threads.threads.find(t => t.id === step.threadId && !t.archived);
    if (!task || task.projectId !== step.projectId || task.shieldMode !== step.shieldMode ||
        task.model !== step.model || (task.worktree || "main") !== step.worktree ||
        !projects.projects.some(p => p.id === step.projectId && !p.archived) ||
        !worktrees.worktrees.some(w => w.name === step.worktree)) {
      toast("The task, model or permissions changed. Refresh the voice plan.", true);
      return;
    }
    await openVoiceTarget(plan, step.threadId);
    if (plan !== visibleVoicePlan() || !ownsCall() || state.threadId !== step.threadId ||
        state.model !== step.model || state.shield !== step.shieldMode || state.view !== "chat") return;
    await previewVoiceFleet(step);
  } catch {
    if (plan === visibleVoicePlan()) toast("Couldn’t check this task. Refresh the plan before reviewing the team.", true);
  } finally { openingFleet = false; }
}

async function openVoiceTarget(plan: WorkspaceVoicePlan, id: string): Promise<void> {
  const target = plan.steps.find(s => s.threadId && s.threadId === id);
  if (!target || !ownsCall() || plan !== visibleVoicePlan()) return;
  await loadThreads();
  if (!ownsCall() || plan !== visibleVoicePlan()) return;
  const task = state.threads.find(t => t.id === target.threadId && !t.archived);
  if (!task || (task.projectId || "default") !== target.projectId || (task.worktree || "main") !== target.worktree) {
    toast("This destination changed. Refresh the voice plan.", true);
    return;
  }
  await openThread(task.id);
}

let voiceProgressTimer: number | undefined;
function followWorkspaceResults(plan: WorkspaceVoicePlan): void {
  clearTimeout(voiceProgressTimer);
  if (state.demo || plan.phase !== "result" || !plan.steps.some(step =>
    step.runId && /^(Started|Working)\b/.test(step.status))) return;
  voiceProgressTimer = window.setTimeout(async () => {
    if (plan !== visibleVoicePlan() || !state.live) return;
    if (voice.busy) { followWorkspaceResults(plan); return; }
    try {
      const reply = await post<{ workspace: WorkspaceVoicePlan; replyTurnId?: string; replyCreatedAt?: string }>(
        "/api/voice/workspace", {sessionId: plan.sessionId, planId: plan.planId, action:"progress"});
      if (plan !== visibleVoicePlan()) return;
      const updated = reply.workspace;
      if (updated?.planId !== plan.planId || updated.sessionId !== ownedSession || updated.phase !== "result") return;
      // A simultaneous spoken command or manual refresh can still own this same
      // revision. Keep its identity and accept the server's one-time receipt.
      const changed = updated.summary !== plan.summary;
      Object.assign(plan, updated);
      if (changed) {
        if (reply.replyTurnId) {
          push("coordinator", updated.summary, {turnId:reply.replyTurnId, createdAt:reply.replyCreatedAt, sessionId:updated.sessionId});
          if (!voice.wsOk) speak(updated.summary, true);
        }
        void loadThreads(); void loadWork();
        emit("rp");
        paint();
      }
      followWorkspaceResults(plan);
    } catch {
      if (plan !== visibleVoicePlan()) return;
      plan.summary = "Could not refresh progress. Use Refresh to check these tasks again.";
      emit("rp");
    }
  }, 3000);
}

async function acceptVoicePlan(plan: WorkspaceVoicePlan): Promise<void> {
  if (!ownsCall() || plan?.sessionId !== ownedSession || !plan.planId || !Array.isArray(plan.steps)) return;
  voice.workspace = plan;
  followWorkspaceResults(plan);
  revealVoicePlan();
  paint();
  if (plan.phase === "briefing" && plan.steps.length === 1 && plan.steps[0].action === "open") {
    await openVoiceTarget(plan, plan.steps[0].threadId);
  }
}

async function planControl(button: HTMLElement, action: "apply" | "refresh" | "choose" | "cancel"): Promise<void> {
  const plan = visibleVoicePlan();
  if (voice.busy || !plan || state.demo || !state.live || plan.planId !== button.dataset.planId) return;
  if (action === "apply" && (plan.phase !== "review" || !plan.isChecked || planEdit)) return;
  const step = plan.steps.find(s => s.id === button.dataset.step);
  if (action === "choose" && (!step || !step.choices?.some(c => c.threadId === button.dataset.id))) return;
  voice.busy = true;
  try {
    const result = await post<{workspace: WorkspaceVoicePlan; replyTurnId?: string; replyCreatedAt?: string}>("/api/voice/workspace", {
      sessionId: plan.sessionId, planId: plan.planId, action,
      ...(action === "choose" ? { step: button.dataset.step, threadId: button.dataset.id } : {}),
    });
    if (plan !== visibleVoicePlan()) return;
    await acceptVoicePlan(result.workspace);
    if (result.replyTurnId || !voice.wsOk) push("coordinator", result.workspace.summary,
      { turnId: result.replyTurnId, createdAt: result.replyCreatedAt, sessionId: plan.sessionId });
    if (!voice.wsOk) speak(result.workspace.summary, true);
    if (action === "apply") {
      void loadThreads(); void loadWork();
      if (result.workspace.steps.some(s => s.threadId === state.threadId)) void refreshMessages();
    }
  } catch (e) {
    if (plan !== visibleVoicePlan()) return;
    plan.isChecked = false;
    plan.summary = (e as Error).message || "Could not verify this plan. Check your tasks before retrying.";
    revealVoicePlan();
    toast(plan.summary, true);
  } finally {
    if (ownedSession === plan.sessionId) { voice.busy = false; paint(); }
  }
}

export async function executeVoiceClientAction(action: VoiceClientAction | null | undefined): Promise<void | boolean> {
  if (!action || typeof action.type !== "string") return;
  switch (action.type) {
    case "review_create": {
      const {sessionId,requestId,projectId,threadId,worktree,prompt,model,provider} = action;
      if (typeof sessionId !== "string" || typeof requestId !== "string" || !requestId ||
          typeof projectId !== "string" || typeof threadId !== "string" || !threadId || typeof worktree !== "string" ||
          typeof prompt !== "string" || !prompt.trim() || typeof model !== "string" || typeof provider !== "string" ||
          creationRequests.has(requestId)) return false;
      const epoch = callEpoch;
      const here = () => epoch === callEpoch && ownsCall() && !state.demo && state.live && sameOrigin() &&
        state.view === "chat" && ownedSession === sessionId && (state.projectId || "default") === projectId &&
        state.model === model && originOptions?.model === model && state.worktree === worktree;
      const current = () => here() && state.threadId === threadId && !!activeThread() && !activeThread()?.archived;
      if (!here() || reviewPause || (voice.originThreadId && voice.originThreadId !== threadId)) return false;
      creationRequests.add(requestId);
      try {
        // A first request from a blank chat binds its newly created server
        // thread. Never adopt it after navigation or a changed call.
        if (!voice.originThreadId) {
          await loadThreads();
          if (!here() || voice.originThreadId || reviewPause) return false;
          const target = state.threads.find(t => t.id === threadId && !t.archived);
          if (!target || (target.projectId || "default") !== projectId ||
              (target.worktree || "main") !== worktree || target.model !== model) return false;
          voice.originThreadId = threadId;
          voice.originThreadTitle = target.title;
          await openThread(threadId);
        }
        if (!current() || reviewPause) return false;
        return await createVoiceReview({sessionId,requestId,projectId,threadId,worktree,prompt,model,provider},current);
      }
      catch { if (current()) toast("Couldn’t prepare a wireframe. Check the selected model and review the request.", true); return false; }
    }
    case "voice_workspace":
      await acceptVoicePlan(action.workspace as WorkspaceVoicePlan);
      return;
    case "voice_home":
      if (action.sessionId === ownedSession && ownsCall()) await returnToVoiceHome();
      return;
    case "open_review": {
      const tid = typeof action.threadId === "string" ? action.threadId : undefined;
      const pid = typeof action.projectId === "string" ? action.projectId : undefined;
      if (tid) {
        if (!state.threads.some((thread) => thread.id === tid && !thread.archived)) return;
        if (state.threadId !== tid) await openThread(tid);
        if (state.threadId !== tid) return;
      } else if (pid) {
        if (!state.projects.some((project) => project.id === pid && !project.archived)) return;
        await openThread(null);
        await selectProject(pid);
        if (state.projectId !== pid || state.threadId !== null) return;
      }
      openReviewWorkspace(pid ? undefined : state.threadId ?? undefined);
      setActionLabel("Opened review");
      return;
    }
    case "set_gear": {
      const gear = normalizeGear(action.gear);
      if (!gear) return;
      if (ownedSession && !sameOrigin()) {
        void loadThreads();
        setActionLabel(`Switched ${voice.originThreadTitle} to ${modeLabel(gear)}`);
        return;
      }
      setGear(gear);
      if (gear !== "VectoHive" && state.rpTab === "work" && state.workPage === "fleet") showWorkingModes();
      if (originOptions) originOptions.gear = gear;
      setActionLabel(`Switched to ${modeLabel(gear)}`);
      return;
    }
    case "open_browser": {
      showPanel("browser");
      const raw = typeof action.url === "string" ? action.url.trim() : "";
      if (!raw) { setActionLabel("Opened browser"); return; }
      try {
        const url = new URL(normalizeBrowserUrl(raw));
        if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || raw.includes("***")) throw new Error();
        const input = document.getElementById("brw-url") as HTMLInputElement | null;
        if (!input) throw new Error();
        input.value = url.href;
        input.dispatchEvent(new Event("input", { bubbles: true }));
        queueMicrotask(() => input.focus());
        setActionLabel(`Review ${shortUrlLabel(url.href)} and choose Go`);
      } catch {
        toast("Check the address in Browser. Use HTTP or HTTPS without embedded credentials.", true);
        return false;
      }
      return;
    }
    case "inspect_screen": {
      showPanel("browser");
      const refresh = document.querySelector<HTMLElement>('[data-act="brw-inspect-refresh"]');
      const button = refresh ?? document.querySelector<HTMLElement>('[data-act="brw-inspect-pc"]');
      queueMicrotask(() => button?.focus());
      const label = refresh ? "Choose Refresh to capture a new screen." : "Choose Inspect PC screen to capture your screen.";
      setActionLabel(label);
      toast(label);
      return;
    }
    case "expand_panel": {
      const expanded = !!action.expanded;
      state.view = "chat";
      state.rpOpen = true;
      state.rpExpanded = expanded;
      persist();
      emit("nav", "rp");
      requestAnimationFrame(() => notifyBrowserResize());
      setActionLabel(expanded ? "Expanded right panel" : "Restored split view");
      return;
    }
    case "open_settings": {
      const section = typeof action.section === "string" && action.section.trim() ? action.section.trim() : "general";
      state.view = "settings";
      state.settingsSection = section;
      state.rpExpanded = false;
      persist();
      emit("nav");
      setActionLabel(settingsSectionLabel(section));
      return;
    }
    case "run_thread": {
      const prompt = typeof action.prompt === "string" ? action.prompt.trim() : "";
      const tid = typeof action.threadId === "string" ? action.threadId.trim() : "";
      const epoch = callEpoch;
      const session = ownedSession;
      if (!tid || !prompt || state.demo || !state.live) return false;
      if (session && voice.originThreadId && voice.originThreadId !== tid) {
        toast("The requested chat differs from the original call. Reopen it before starting work.", true);
        return false;
      }
      try {
        // The first task of an unbound call can create the chat on the
        // server. Reuse it for every later turn and the final transcript.
        if (!state.threads.some((thread) => thread.id === tid)) await loadThreads();
        if (epoch !== callEpoch) return false;
        const target = state.threads.find((thread) => thread.id === tid && !thread.archived);
        if (!target || (session && ((target.projectId || "default") !== (originProjectId || "default")
          || (target.worktree || "main") !== originWorktree))) {
          toast("The original chat or working copy is unavailable. Refresh before starting work.", true);
          return false;
        }
        if (session && !voice.originThreadId) {
          const stillHere = sameOrigin();
          voice.originThreadId = tid;
          voice.originThreadTitle = target.title;
          if (stillHere) await openThread(tid);
          if (epoch !== callEpoch) return false;
        }
        if (state.runs.some((run) => run.threadId === tid && run.status === "running")) {
          setActionLabel("This chat is already running. Review the pending task.");
          return false;
        }
        // Resolve the destination's own saved model and gear at the server.
        // The user may be viewing a different chat while voice is docked.
        const res = await post<any>(`/api/threads/${encodeURIComponent(tid)}/runs`, { content: prompt, mentions: [] });
        if (!res?.run?.id) throw new Error("The engine did not confirm a run. Check the chat before retrying.");
        if (epoch === callEpoch) setActionLabel(`Started in ${target.title}`);
        if (res?.run && tid === state.threadId) {
          registerRun({
            ...res.run,
            toolEvents: res.run.toolEvents ?? [],
            workerEvents: res.run.workerEvents ?? [],
            outputText: res.run.outputText ?? "",
          });
          if (res.run.status !== "running") {
            state.busy = false;
            await refreshMessages();
          } else {
            emit("thread", "composer");
          }
        } else if (tid === state.threadId) {
          await refreshMessages();
        }
        void loadThreads();
        void loadWork();
      } catch (error) {
        setActionLabel("Could not confirm this run");
        toast((error as Error).message, true);
        if (tid === state.threadId) await refreshMessages();
        return false;
      }
      return true;
    }
    case "stop_run": {
      setActionLabel("Stopped active run");
      const tid = (typeof action.threadId === "string" && action.threadId.trim()) || state.threadId || voice.originThreadId;
      if (tid && tid === state.threadId) await refreshMessages();
      void loadThreads();
      void loadWork();
      emit("composer");
      return;
    }
    case "select_project": {
      const pid = typeof action.projectId === "string" ? action.projectId.trim() : "";
      if (!pid) return;
      const proj = state.projects.find((p) => p.id === pid);
      setActionLabel(proj ? `Switched to ${proj.name}` : "Switched project");
      void selectProject(pid).then(() => loadThreads());
      return;
    }
  }
}

// ---------- actions ----------
function rememberOrigin(): void {
  voice.originThreadId = state.threadId;
  voice.originThreadTitle = activeThread()?.title || "Live chat";
  originProjectId = state.projectId;
  originWorktree = state.worktree;
  originOptions = { gear: state.gear, model: state.model, effort: state.effort, shieldMode: state.shield };
}

function enterCall(status: VoiceStatus): void {
  if (!status.state?.active || !status.state.sessionId) throw new Error("The engine did not confirm a voice session.");
  stopReading();
  stopMic(true);
  ownedSession = status.state.sessionId;
  voice.status = status;
  starting = false;
  voice.open = true; voice.collapsed = false; voice.speedPop = false; voice.bubbleExpanded = false;
  voice.micMuted = !status.config.duplex || state.demo;
  voice.hold = false;
  voice.setupNotice = "";
  voice.feed = []; voice.interim = ""; voice.lastActionLabel = ""; voice.draft = ""; voice.bubblePos = null;
  startCallTimer(); paint(); connectWs();
  void refreshVoiceCatalog(status.config.provider);
  if (!voice.micMuted) void startAudioInput();
  if (voice.originThreadId) {
    state.notes = [...state.notes, { id: "vd-s-" + ownedSession, threadId: voice.originThreadId, role: "system", kind: "voice_divider", content: `Started voice chat · ${fmtClock()}`, meta: { sessionId: ownedSession, phase: "start" }, createdAt: new Date().toISOString() }];
    void refreshMessages();
  }
  void refreshSnapshot();
}

export async function abandonVoiceStart(status?: VoiceStatus): Promise<void> {
  const sessionId = status?.state?.sessionId;
  if (!sessionId) return;
  try { await post("/api/voice/session/stop", { sessionId }); }
  catch { toast("This window stopped listening. Check the active call before starting another.", true); }
}

async function startSession(): Promise<void> {
  if (starting || stopping || active()) return;
  const notice = dictationNotice();
  if (notice) { toast(notice); return; }
  stopReading();
  stopMic(true);
  const epoch = ++callEpoch;
  starting = true;
  try { window.speechSynthesis?.cancel(); } catch { /* none */ }
  if (!voice.open) openDock();
  rememberOrigin();
  paint();
  try {
    const result = await post<VoiceStatus>("/api/voice/session/start", { projectId: originProjectId ?? undefined, threadId: voice.originThreadId ?? undefined, provider: cfg()?.provider });
    if (epoch !== callEpoch || !sameOrigin() || !voice.open || state.view !== "chat") {
      await abandonVoiceStart(result);
      return;
    }
    enterCall(result);
  } catch (e) {
    if (epoch === callEpoch) toast(e instanceof ApiError && e.status === 0 ? "Voice needs the engine, which is not running." : (e as Error).message, true);
  } finally {
    if (epoch === callEpoch) { starting = false; emit("voice"); }
  }
}

async function stopSession(): Promise<void> {
  if (stopping) return;
  if (!active()) { haltVoiceInput(); closeDock(); return; }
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
    const res = await post<VoiceStatus & { transcriptCard?: VoiceTranscriptCard }>("/api/voice/session/stop", { threadId: tid ?? undefined, sessionId });
    voice.status = res;
    const card = res.transcriptCard;
    if (card) transcriptCache.set(card.sessionId, card);
    if (!wasOwner || !sameOrigin() || !card) return;
    if (tid) {
      if (state.demo) {
        const cardTs = card.endedAt || new Date().toISOString();
        state.notes = [...state.notes,
          { id: "vd-e-" + card.sessionId, threadId: tid, role: "system", kind: "voice_divider", content: `Stopped voice chat · ${fmtMinSec(card.durationSec)}`, meta: { sessionId: card.sessionId, phase: "stop" }, createdAt: cardTs },
          { id: "vt-n-" + card.sessionId, threadId: tid, role: "system", kind: "voice_transcript", content: card.summaryTitle, meta: { transcriptCard: card }, createdAt: cardTs }];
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
  } catch {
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
  bargeLoudStreak = 0;
  stopSpeaking();
  if (!wsSend({ type: "barge_in" })) {
    void post<VoiceStatus>("/api/voice/barge-in").then((s) => {
      if (epoch !== callEpoch || s.state.sessionId !== ownedSession || !ownsCall()) return;
      useStatus(s); paintState();
    }).catch((e) => { if (!auto && epoch === callEpoch) toast((e as Error).message, true); });
  }
  setLocalState("interrupted");
  setTimeout(() => { if (epoch === callEpoch && sstate() === "interrupted") setLocalState("listening"); }, 600);
}
export async function dispatch(text: string, target = commandTarget()): Promise<boolean> {
  if (!text.trim()) return false;
  const epoch = callEpoch;
  voice.busy = true; paint();
  try {
    const r = await post<Result>("/api/voice/dispatch", { ...target, transcript: text, requireConfirmOnExternal: true });
    if (epoch !== callEpoch) return false;
    voice.result = r;
    if (r.userTurnId || !voice.wsOk) push("you", r.transcript ?? text, {turnId:r.userTurnId, createdAt:r.userCreatedAt});
    if (r.replyTurnId || !voice.wsOk) push("coordinator", r.spokenResponse, {turnId:r.replyTurnId, createdAt:r.replyCreatedAt});
    if (!voice.wsOk) speak(r.spokenResponse, r.action?.startsWith("workspace"));
    if (r.action === "workspace_unavailable") { toast(r.spokenResponse, true); return false; }
    const clientAction = r.clientAction ?? r.client_action ?? null;
    if (r.steered) {
      setActionLabel("Steered active run");
      void refreshMessages();
      emit("composer");
    }
    if (clientAction) {
      if (await executeVoiceClientAction(clientAction) === false) return false;
    } else if (!r.steered && r.action === "needs_ok_gated") {
      setActionLabel("Waiting for your OK");
    } else if (!r.steered && r.action === "run_canceled") {
      setActionLabel("Stopped active run");
      void refreshMessages();
    }
    void loadWork(); void loadThreads();
    return r.action !== "triage_selection_required";
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "Voice needs the engine, which is not running." : (e as Error).message, true);
    return false;
  } finally {
    if (epoch === callEpoch) { voice.busy = false; paint(); }
  }
}

// ---------- rendering ----------
function spdPct(v: number): number { return Math.max(0, Math.min(100, ((v - 0.75) / 1.0) * 100)); }
function spdText(v: number): string { return `${Number(v).toFixed(2).replace(/\.?0+$/, "")}×`; }

interface PlaybackChoice {
  provider: Provider;
  speaker: string;
  speed: number;
  saving: boolean;
  failed: boolean;
}
let playback: PlaybackChoice | null = null;

function playbackOptions(voices: VoiceOption[], choice: PlaybackChoice): string {
  const unavailable = !voices.some(v => v.id === choice.speaker);
  return `<div class="vsp-title" id="voice-list-label">Voice</div>
    <div class="vsp-speakers" id="voice-live-speaker" role="radiogroup" aria-labelledby="voice-list-label">
      ${unavailable && choice.speaker ? `<div class="vsp-missing"><span translate="no">${esc(choice.speaker)}</span> · <span>Unavailable</span></div>` : ""}
      ${voices.map((v, index) => {
        const key = "voice-option-" + index;
        const description = [!v.classic || voiceCatalog?.source === "browser" ? v.accent || v.languageCode : "", v.style].filter(Boolean).join(" · ");
        return `<label class="vsp-speaker" title="${esc(voiceOptionLabel(v))}">
          <input type="radio" name="voice-live-speaker" id="${key}" value="${esc(v.id)}" ${v.id === choice.speaker ? "checked" : ""}
            aria-labelledby="${key}-name" ${description ? `aria-describedby="${key}-tone"` : ""} ${choice.saving ? "disabled" : ""}>
          <span translate="no"><span class="vsp-name" id="${key}-name">${esc(v.name || v.id)}</span>
            ${description ? `<span class="vsp-tone" id="${key}-tone">${esc(description)}</span>` : ""}</span>
          ${icon("check", 16)}
        </label>`;
      }).join("")}
    </div>`;
}

function voiceControlsMenu(mini: boolean) {
  const c = cfg();
  if (!c || !ownsCall()) return "";
  const voices = voiceCatalog?.provider === c.provider ? voiceCatalog.voices : [];
  const speaker = voices.find(v => v.id === c.speaker)?.name || c.speaker;
  const live = voice.status?.state.activeSpeaker;
  const current = live && isRealtimeTransport() ? voices.find(v => v.id === live)?.name || live : speaker;
  const choice = voice.speedPop && playback?.provider === c.provider ? playback : null;
  const disabled = choice?.saving ? "disabled" : "";
  const title = `Voice and speed · ${current} · ${spdText(c.speed)}`;
  return `<div class="vd-speed-host">
    <button type="button" class="voice-icon voice-playback" data-testid="voice-speed-btn" data-act="voice-speed-pop"
      aria-expanded="${!!choice}" aria-haspopup="dialog" aria-label="${esc(title)}" title="${esc(title)}">${icon("speed", 16)}${mini ? "" : `<span translate="no">${esc(current)}</span><span>${spdText(c.speed)}</span>`}${icon("chev", 10)}</button>
    ${choice ? `<div class="vd-speed-pop" data-testid="voice-speed-popover" role="dialog" aria-label="Voice and speed">
      ${playbackOptions(voices, choice)}
      <div class="vsp-speed">
        <label class="vsp-title" for="voice-live-speed">Speed</label>
        <output class="vsp-val" id="vd-spd-read" for="voice-live-speed">${spdText(choice.speed)}</output>
      </div>
      <div class="vsp-range" style="--pct:${spdPct(choice.speed).toFixed(1)}%">
        <input id="voice-live-speed" type="range" min="0.75" max="1.75" step="0.05" value="${choice.speed}" data-testid="voice-speed-slider" data-vcfg="speed" aria-label="Voice speed slider" aria-valuetext="${spdText(choice.speed)}" ${disabled}>
      </div>
      <div class="vsp-scale" aria-hidden="true">${[.75,1,1.25,1.5,1.75].map(n => `<span>${spdText(n)}</span>`).join("")}</div>
      ${current !== speaker ? `<div class="vsp-active"><span>Current call</span> · ${esc(current)}</div>` : ""}
      <p class="vsp-effect">${!voices.length ? voiceCatalogLoading ? "Loading voices…" : "Voice list unavailable. Reopen to retry."
        : state.demo ? "Demo only. Audio is off." : isRealtimeTransport() ? "New audio uses this speed. The voice changes on your next call." : "Changes apply to new replies."}</p>
      ${choice.failed ? '<p role="alert">Could not save. Your choices are here to retry.</p>' : ""}
      <div class="vsp-actions"><button type="button" data-act="voice-speed-pop">Cancel</button>
        <button type="button" data-act="voice-speed-set" ${disabled}>${choice.saving ? "Saving…" : "Apply"}</button></div>
    </div>` : ""}
  </div>`;
}

function alignPlaybackMenu() {
  const pop = document.querySelector<HTMLElement>('[data-testid="voice-speed-popover"]');
  if (!pop) return;
  const trigger = pop.previousElementSibling!.getBoundingClientRect();
  const mini = pop.closest(".voice-mini")?.getBoundingClientRect();
  const area = pop.closest(".voice-stage")?.getBoundingClientRect();
  const canvas = pop.closest(".voice-view")?.querySelector("canvas")?.getBoundingClientRect();
  const markWidth = canvas ? Math.min(canvas.height * .6 / 36, canvas.width * .46 / 46) * 46 : 0;
  const room = area ? (area.width - markWidth) / 2 - 22 : 0;
  pop.style.width = room >= 240 ? `${Math.min(room, 288)}px` : "";
  pop.style.maxHeight = "";
  pop.style.left = pop.style.top = "0px";
  let box = pop.getBoundingClientRect();
  const right = mini ? mini.left + (mini.width + box.width) / 2 :
    room >= 240 && area ? Math.min(area.right - 10, trigger.left + box.width - 10) : trigger.right + 12;
  const left = Math.max(8, Math.min(innerWidth - box.width - 8, right - box.width));
  const above = mini && (mini.top >= box.height + 18 || mini.top > innerHeight - mini.bottom);
  if (mini) {
    pop.style.maxHeight = `${Math.max(96, (above ? mini.top : innerHeight - mini.bottom) - 18)}px`;
    box = pop.getBoundingClientRect();
  }
  const top = Math.max(8, Math.min(innerHeight - box.height - 8, above ? mini.top - box.height - 10 : (mini ?? trigger).bottom + 10));
  pop.style.left = `${left - box.left}px`;
  pop.style.top = `${top - box.top}px`;
}

function closePlaybackMenu(focus = true) {
  voice.speedPop = false;
  playback = null;
  paint();
  if (focus) document.querySelector<HTMLElement>('[data-testid="voice-speed-btn"]')?.focus({ preventScroll: true });
}

function voiceRoute(): string {
  if (state.demo) return "Demo · microphone off";
  const transport = bridgeInfo().transport;
  if (cfg()?.provider === "local_whisper_piper") return "Local Whisper + " + localEngine(cfg()!);
  if (transport === "browser_fallback") return voice.recOn ? "Browser speech" : "Browser speech · opt-in";
  return PROVIDERS.find(([id]) => id === cfg()?.provider)?.[1] ?? "Voice provider";
}

function stateLabel() {
  if (stopping) return "Ending voice…";
  if (!ownsCall()) return "Microphone off in this window.";
  if (audioReviewActive()) return "Review changes";
  if (voice.busy || sstate() === "thinking") return "Thinking";
  if (sstate() === "speaking") return voice.speakerOn ? "Speaking" : "Replies muted";
  if (sstate() === "interrupted") return "Interrupted";
  if (state.demo) return "Demo";
  if (voice.micMuted) return "Muted";
  if (voice.setupNotice && !voice.recOn && !voice.pcmOn) return "Microphone off";
  if (!voice.recOn && !voice.pcmOn) return "Starting microphone…";
  if (voice.pcmOn && !voice.wsOk && isRealtimeTransport()) return "Reconnecting…";
  return "Listening";
}

let planEdit: VoiceStepEdit | null = null;
let previousPanel: { tab: RpTab; open: boolean } | null = null;

export function visibleVoicePlan(): WorkspaceVoicePlan | null {
  return ownsCall() && voice.workspace?.sessionId === ownedSession ? voice.workspace : null;
}

export function renderVoicePlan(el: HTMLElement): void {
  const plan = visibleVoicePlan();
  if (!plan) { el.replaceChildren(); return; }
  const focus = el.contains(document.activeElement) ? document.activeElement as HTMLElement : null;
  el.innerHTML = voicePlanHtml(plan, planEdit, voice.originThreadTitle, sameOrigin(), voice.snap);
  if (!focus?.dataset.act) return;
  const { act, id, step, mode } = focus.dataset;
  const next = Array.from(el.querySelectorAll<HTMLButtonElement>("button")).find(button =>
    button.dataset.act === act && button.dataset.step === step && button.dataset.id === id && button.dataset.mode === mode);
  next?.focus({ preventScroll: true });
}

function rememberPanel(): void {
  if (state.rpTab !== "voice") previousPanel = { tab: state.rpTab, open: state.rpOpen };
}

// An addressed request can arrive while the user is editing another task.
// Reveal it in the home view, otherwise surface a link on the existing dock.
function revealVoicePlan(): void {
  const plan = visibleVoicePlan();
  if (!plan) return;
  if (planEdit?.planId !== plan.planId) planEdit = null;
  if (state.view === "chat" && sameOrigin() && !voice.collapsed && !state.rpExpanded &&
      !state.transcriptViewer && !document.querySelector("#rp :is(input,textarea):focus,.rp-launcher") &&
      !matchMedia("(max-width: 860px)").matches) {
    rememberPanel();
    state.rpTab = "voice";
    state.rpOpen = true;
    document.body.classList.remove("rp-closed");
  }
  emit("rp");
}

function planLink(): string {
  const plan = visibleVoicePlan();
  if (!plan) return "";
  const label = plan.phase === "choose" ? "Choose a task" : plan.phase === "review" ? "Review plan" :
    plan.phase === "briefing" ? "Workspace briefing" : "Workspace plan";
  return `<button type="button" class="voice-plan-link" data-act="voice-plan-show" data-plan-id="${esc(plan.planId)}">
    ${icon("layers", 13)}<span>${label}</span><span>${plan.steps.length}</span>${icon("chevr", 13)}</button>`;
}

function voicePrompts(): string {
  const plan = visibleVoicePlan();
  if (!plan || plan.phase === "canceled") return "";
  const commands = plan.phase === "result" ? [["progress", "Read progress"]] :
    plan.phase === "briefing" ? [["read", "Read my plan"]] :
    [["blocked", "What’s blocked?"], ["read", "Read my plan"]];
  if (plan.phase === "review" && plan.steps.some(step => step.previousPrompt)) commands.push(["undo", "Undo that edit"]);
  return `<div class="voice-prompts">${commands.map(([id, label]) =>
    `<button type="button" data-act="voice-plan-question" data-plan-id="${esc(plan.planId)}" data-query="${id}" ${voice.busy ? "disabled" : ""}>${label}</button>`).join("")}</div>`;
}

function mode(): VisualState {
  if (!ownsCall()) return "still";
  if (voice.busy || sstate() === "thinking") return "thinking";
  if (sstate() === "speaking" && voice.speakerOn) return "speaking";
  if (stateLabel() === "Listening") return "listening";
  return "still";
}

const minimizer = '<svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M21 9V6a3 3 0 0 0-3-3H6a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3h5m3-8h7v7h-7z"/></svg>';
const hangup = '<svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 18c-2 0-2-3-1-5 3-6 17-6 20 0 1 2 1 5-1 5l-4-1a2 2 0 0 1-1-2v-2c-2-1-6-1-8 0v2a2 2 0 0 1-1 2Z"/></svg>';
const interruptIcon = '<svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M7 4v16M17 4v16"/></svg>';

export function voiceDockHtml(): string {
  const c = cfg();
  if (!active()) return `<div class="vd-head">
    <span class="vd-spk">${starting ? "Starting voice…" : state.demo ? "Demo · microphone off" : "Microphone off"}</span>
    <div class="vd-head-right">
      ${starting ? "" : `<button type="button" class="btn-cta btn-sm" data-testid="voice-start" data-act="voice-start">${state.demo ? "Start demo" : c?.duplex === false ? "Start call" : "Start microphone"}</button>`}
      <button type="button" class="btn-sec btn-sm" data-act="voice-close">${starting ? "Cancel" : "Close voice"}</button>
    </div></div>`;
  if (voice.collapsed) return voiceBubbleHtml(true);
  const choices = decisionChoices();
  const mic = voice.micMuted ? "Unmute mic" : "Mute mic";
  const speaker = voice.speakerOn ? "Mute replies" : "Enable spoken replies";
  return `<section class="voice-view" aria-label="Live voice">
    <header class="voice-top">
      <span class="voice-brand">${icon("wave", 17)}<span>Live voice</span></span>
      <span class="voice-route">${esc(voiceRoute())}</span>
      <span class="mono" data-testid="voice-timer">${fmtTimer(voice.elapsedSec)}</span>
      <div class="voice-heading-tools">
        ${voiceControlsMenu(false)}
        <button class="voice-icon" data-testid="voice-collapse-toggle" data-act="voice-collapse" aria-label="Minimize voice" title="Minimize voice" aria-expanded="true">${minimizer}</button>
      </div>
    </header>
    <canvas class="voice-mark" aria-hidden="true" data-testid="voice-visual"></canvas>
    <div class="voice-phase" role="status"><i></i><span data-voice-phase>${stateLabel()}</span></div>
    <div class="voice-caption" data-feed aria-live="polite" aria-atomic="true">
      <p data-voice-user></p><p data-voice-reply></p>
    </div>
    <div class="voice-log" id="voice-log" role="log" aria-label="Recent transcript" ${voice.bubbleExpanded ? "" : "hidden"}></div>
    ${choices.length ? `<select id="voice-request" class="field" aria-label="Request to approve or reject with your next reply">
      <option value="">Choose a request to approve or reject</option>
      ${choices.map((item) => `<option value="${esc(item.id)}" data-review-token="${esc(item.reviewToken ?? "")}">${esc(item.title)} · ${esc(item.summary ?? "")} · ${esc(item.id)}</option>`).join("")}
    </select>` : ""}
    <div class="voice-note" role="status" ${voice.setupNotice ? "" : "hidden"}><span></span>
      ${offerBrowser ? '<button type="button" class="btn-sec btn-sm" data-act="voice-fallback-consent">Use browser speech</button>' : ""}
      <button type="button" class="btn-sec btn-sm" data-act="voice-settings">Voice settings</button></div>
    <div class="vd-action-status" data-testid="voice-action-status" ${voice.lastActionLabel ? "" : "hidden"}>${esc(voice.lastActionLabel)}</div>
    <div class="voice-controls">
      <button data-testid="voice-mute-mic" data-act="voice-mute-mic" aria-pressed="${voice.micMuted}" aria-label="${mic}" title="${mic}">${icon(voice.micMuted ? "micOff" : "mic", 17)}<span>${voice.micMuted ? "Unmute" : "Mute"}</span></button>
      <button data-testid="voice-mute-agent" data-act="voice-mute" aria-pressed="${!voice.speakerOn}" aria-label="${speaker}" title="${speaker}">${icon(voice.speakerOn ? "speaker" : "speakerOff", 17)}</button>
      <button data-act="voice-barge" aria-label="Interrupt" title="Interrupt">${interruptIcon}<span>Interrupt</span></button>
      <button data-act="voice-bubble-expand" aria-expanded="${voice.bubbleExpanded}" aria-controls="voice-log">${icon("transcript", 16)}<span>Transcript</span></button>
      <button class="voice-end" data-testid="voice-stop" data-act="voice-stop">${hangup}<span>End voice</span></button>
    </div>
    <div class="voice-form">
      <input autocomplete="off" id="voice-in" aria-label="Type a voice command" placeholder="Type a voice command…" value="${esc(voice.draft)}">
      <button data-act="voice-send" aria-label="Send command" title="Send command" ${voice.busy || !voice.draft.trim() ? "disabled" : ""}>${icon("up", 16)}</button>
    </div>
    <div class="voice-destination ${visibleVoicePlan() && state.rpTab === "voice" && state.rpOpen && !state.transcriptViewer ? "plan-visible" : ""}">
      <span translate="no">${esc(voice.originThreadTitle)}</span><span translate="no">${esc(originWorktree)}</span>${planLink()}</div>
    ${voicePrompts()}
    ${!state.demo && !visibleVoicePlan() ? `<details class="voice-examples"><summary>Talk across projects</summary>
      <p translate="no">“Tell task Checkout in project Store to check retries, and tell task Docs to verify links.”</p>
      <p translate="no">“Fleet with independent review, tell task Checkout to check retries.”</p>
      <p>Say Spark for one model or Director for a lead model. Say Fleet to review team assignments.</p>
      <p translate="no">“Change step two to check only the setup guide.”</p></details>` : ""}
  </section>`;
}

function isOutsideOriginChat(): boolean {
  if (!(voice.open || active())) return false;
  if (state.view !== "chat" || state.rpExpanded) return true;
  return !sameOrigin();
}

function voiceBubbleHtml(inChat = false): string {
  const mic = voice.micMuted ? "Unmute mic" : "Mute mic", speaker = voice.speakerOn ? "Mute replies" : "Enable spoken replies";
  const origin = esc(voice.originThreadTitle), title = `Return to ${origin}`;
  return `<div class="voice-mini" role="group" aria-label="Live voice">
    <button type="button" class="voice-grip" data-act="voice-reset-dock" data-voice-drag aria-label="Move voice dock with arrow keys. Press Enter to reset." title="Drag to move. Click to reset."><canvas class="voice-mark" aria-hidden="true"></canvas></button>
    <button class="vb-origin" data-act="voice-return-origin" aria-label="${title}" title="${title}">
      <strong>${origin}</strong><small><span data-voice-phase>${stateLabel()}</span><span data-testid="voice-bubble-timer">${fmtTimer(voice.elapsedSec)}</span></small>
    </button>
    <div class="vb-acts">
      <button data-act="voice-mute-mic" aria-pressed="${voice.micMuted}" aria-label="${mic}" title="${mic}">${icon(voice.micMuted ? "micOff" : "mic", 16)}</button>
      <button data-act="voice-mute" aria-pressed="${!voice.speakerOn}" aria-label="${speaker}" title="${speaker}">${icon(voice.speakerOn ? "speaker" : "speakerOff", 16)}</button>
      ${voiceControlsMenu(true)}
      ${inChat ? `<button data-act="voice-collapse" data-testid="voice-collapse-toggle" aria-label="Expand voice" title="Expand voice" aria-expanded="false">${icon("expand", 16)}</button>` :
        `<button data-act="voice-return-origin" aria-label="Return to chat" title="Return to chat">${icon("expand", 16)}</button>`}
      <button class="voice-end" data-act="voice-stop" aria-label="End voice" title="End voice">${hangup}</button>
    </div>
    ${planLink()}
    ${inChat && !voice.originThreadId ? '<div class="voice-draft-caption" role="status" translate="no"></div>' : ""}
  </div>`;
}

function paintFeed(): void {
  const d = dock();
  const last = voice.feed.at(-1);
  const draftCaption = d?.querySelector<HTMLElement>(".voice-draft-caption");
  if (draftCaption) draftCaption.textContent = voice.interim || last?.text || "";
  if (!d?.querySelector(".voice-view")) return;
  const human = last?.who === "you" ? last : voice.feed.at(-2);
  const user = d.querySelector<HTMLElement>("[data-voice-user]")!;
  const reply = d.querySelector<HTMLElement>("[data-voice-reply]")!;
  const words = voice.interim || (human?.who === "you" ? human.text : "");
  const speaking = !voice.interim && last?.who === "coordinator";
  user.innerHTML = words ? `<b>You</b> <span translate="no">${esc(words)}</span>` : "";
  user.dataset.interim = String(!!voice.interim || !!human?.interim);
  reply.dataset.interim = String(speaking && !!last?.interim);
  reply.innerHTML = speaking ? `<b>VectoCode</b> <span translate="no">${esc(last.text)}</span>` : words ? ""
    : state.demo ? "What would you like to check?" : voice.setupNotice ? "" : voice.micMuted ? "Microphone muted."
    : stateLabel() === "Listening" ? "What would you like to check?" : "Type a request below.";
  const notice = d.querySelector<HTMLElement>(".voice-note")!;
  notice.hidden = !voice.setupNotice;
  notice.querySelector("span")!.textContent = voice.setupNotice;
  const log = d.querySelector<HTMLElement>(".voice-log");
  if (log && !log.hidden) {
    log.innerHTML = voice.feed.filter(entry => !entry.interim).map((entry) => `<p><b>${entry.who === "you" ? "You" : "VectoCode"}</b><span translate="no">${esc(entry.text)}</span></p>`).join("") || "No completed turns yet.";
    log.scrollTop = log.scrollHeight;
  }
}

function paintState(): void {
  const d = dock();
  const st = sstate();
  const liveNow = active() || starting;
  if (d) { d.dataset.state = st; d.dataset.active = String(active()); }
  const surface = active() ? (d && !d.hidden ? d : bubble()) : null;
  const phase = surface?.querySelector<HTMLElement>("[data-voice-phase]");
  if (phase) phase.textContent = stateLabel();
  const route = surface?.querySelector<HTMLElement>(".voice-route");
  if (route) route.textContent = voiceRoute();
  const canvas = surface?.querySelector<HTMLCanvasElement>(".voice-mark") ?? null;
  if (canvas) canvas.dataset.mode = mode();
  showVisual(canvas, mode(), () => voice.level);
  document.querySelectorAll<HTMLElement>("[data-voice-live]").forEach((b) => {
    b.classList.toggle("live", liveNow); b.dataset.state = st;
    b.title = liveNow ? "Stop Voice" : state.demo ? "Start voice demo" : "Start voice with microphone";
    b.setAttribute("aria-label", b.title);
  });
  document.querySelectorAll<HTMLButtonElement>('[data-act="voice-mute-mic"]').forEach((b) => {
    b.disabled = state.demo || !ownsCall();
  });
  if (active() && d && !d.hidden) paintFeed();
}

let dragSuppressUntil = 0;
function positionDock(el: HTMLElement): void {
  const pos = voice.bubblePos;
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

function wireDockDrag(el: HTMLElement): void {
  if (el.dataset.dragWired) return;
  el.dataset.dragWired = "1";
  let drag: { id: number; x: number; y: number; origin: DockPosition; moved: boolean } | null = null;
  const place = (position: DockPosition) => {
    voice.bubblePos = position;
    positionDock(el);
  };
  el.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || drag || !(e.target as HTMLElement).closest("[data-voice-drag]")) return;
    const { left, top } = el.getBoundingClientRect();
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY, origin: { left, top }, moved: false };
    (e.target as HTMLElement).closest<HTMLElement>("[data-voice-drag]")?.setPointerCapture?.(e.pointerId);
  });
  window.addEventListener("pointermove", (e) => {
    if (!drag || e.pointerId !== drag.id || el.hidden) return;
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    if (!drag.moved && Math.hypot(dx, dy) < 5) return;
    drag.moved = true;
    el.classList.add("dragging");
    place({ left: drag.origin.left + dx, top: drag.origin.top + dy });
  });
  const finish = (event?: PointerEvent) => {
    if (!drag || event && event.pointerId !== drag.id) return;
    if (drag.moved) dragSuppressUntil = Date.now() + 250;
    drag = null;
    el.classList.remove("dragging");
  };
  window.addEventListener("pointerup", finish);
  window.addEventListener("pointercancel", finish);
  window.addEventListener("blur", () => finish());
  el.addEventListener("keydown", (e) => {
    if (!(e.target as HTMLElement).closest("[data-voice-drag]")) return;
    const steps: Partial<Record<string, [number, number]>> = {
      ArrowLeft: [-16, 0], ArrowRight: [16, 0], ArrowUp: [0, -16], ArrowDown: [0, 16],
    };
    const step = steps[e.key];
    if (!step) return;
    e.preventDefault();
    const { left, top } = el.getBoundingClientRect();
    place({ left: left + step[0], top: top + step[1] });
  });
}

// By default reserve a row alongside the current surface, never on top of its actions.
// A dragged position belongs to the current session and viewport only.
function seatBubble(b: HTMLElement) {
  const layer = document.getElementById("settings-layer");
  const center = document.getElementById("center");
  const host = document.getElementById("comp-host");
  const settings = (state.view === "settings" || state.view === "extensions") && layer && !layer.hidden;
  const expanded = !settings && state.rpExpanded && state.view === "chat";
  const parent = settings ? layer : expanded ? document.getElementById("rp") : host?.parentElement ?? center;
  if (!parent || b.parentNode === parent) return;
  voice.bubblePos = null;
  const before = settings ? null : expanded ? document.getElementById("rp-body") : host ?? parent.firstChild;
  parent.insertBefore(b, before);
}

function displaySurface(el: HTMLElement, html: string) {
  const focused = document.activeElement;
  const control = focused instanceof HTMLElement && el.contains(focused) ? focused : null;
  const input = control instanceof HTMLInputElement && control.id === "voice-in" ? control : null;
  const selected = el.querySelector<HTMLSelectElement>("#voice-request")?.selectedOptions[0];
  const old = el.querySelector<HTMLCanvasElement>(".voice-mark");
  const mini = !!el.querySelector(".voice-mini");
  const offset = el.scrollTop;
  const voicesTop = el.querySelector(".vsp-speakers")?.scrollTop;
  const popupTop = el.querySelector(".vd-speed-pop")?.scrollTop;
  const examples = el.querySelector<HTMLDetailsElement>(".voice-examples");
  el.innerHTML = html;
  const example = el.querySelector<HTMLDetailsElement>(".voice-examples");
  if (example && examples?.open) example.open = true;
  const speakers = el.querySelector<HTMLElement>(".vsp-speakers");
  if (speakers) {
    const selected = speakers.querySelector<HTMLElement>(".vsp-speaker:has(input:checked)");
    if (voicesTop !== undefined) speakers.scrollTop = voicesTop;
    else if (selected) speakers.scrollTop = selected.offsetTop - (speakers.clientHeight - selected.offsetHeight) / 2;
    const popup = el.querySelector<HTMLElement>(".vd-speed-pop");
    if (popup && popupTop) popup.scrollTop = popupTop;
  }
  const canvas = el.querySelector<HTMLCanvasElement>(".voice-mark");
  if (old && canvas && mini === !!el.querySelector(".voice-mini")) canvas.replaceWith(old);
  if (selected) {
    const select = el.querySelector<HTMLSelectElement>("#voice-request");
    if (select && Array.from(select.options).some(o =>
      o.value === selected.value && o.dataset.reviewToken === selected.dataset.reviewToken)) select.value = selected.value;
  }
  el.scrollTop = offset;
  if (control) {
    const selector = control.id ? "#" + CSS.escape(control.id) : control.dataset.act ? `[data-act="${CSS.escape(control.dataset.act)}"]` : "";
    const next = selector && el.querySelector<HTMLElement>(selector);
    if (next && !next.matches(":disabled")) next.focus({ preventScroll: true });
    if (input && next instanceof HTMLInputElement) next.setSelectionRange(input.selectionStart, input.selectionEnd);
  }
}

export function paint(): void {
  const d = dock(), b = bubble();
  if (!active() && voice.open && isOutsideOriginChat()) {
    if (starting) { starting = false; ++callEpoch; }
    voice.open = false;
  }
  const show = voice.open || active();
  const outside = isOutsideOriginChat() || !d || (active() && !ownsCall());
  const inline = show && !outside;
  const expanded = inline && active() && !voice.collapsed;
  if (d) {
    d.hidden = !inline;
    d.classList.toggle("on", inline);
    d.classList.toggle("voice-stage", expanded);
    d.classList.toggle("collapsed", inline && active() && voice.collapsed);
    if (inline) {
      displaySurface(d, voiceDockHtml());
      if (d.classList.contains("collapsed")) wireDockDrag(d);
      else voice.bubblePos = null;
      positionDock(d);
    } else d.replaceChildren();
  }
  if (b) {
    const visible = show && outside && !stopping;
    b.hidden = !visible;
    b.classList.toggle("on", visible);
    if (visible) {
      seatBubble(b);
      displaySurface(b, voiceBubbleHtml());
      wireDockDrag(b);
      positionDock(b);
    } else {
      b.replaceChildren();
      if (b.parentElement?.id !== "app") document.getElementById("app")?.append(b);
    }
  }
  if (voice.speedPop) alignPlaybackMenu();
  paintState();
}

export function openDock(): void {
  if (!active()) {
    rememberOrigin();
    voice.feed = []; voice.interim = ""; voice.lastActionLabel = "";
  }
  voice.open = true; voice.collapsed = false; voice.speedPop = false; voice.bubbleExpanded = false;
  if (state.view !== "chat" || state.rpExpanded) {
    state.view = "chat";
    state.rpExpanded = false;
    emit("outputs-exit-big", "nav");
  }
  paint();
  if (!active() && !starting) dock()?.querySelector<HTMLElement>('[data-act="voice-start"]')?.focus();
}
export function closeDock(): void {
  if (starting) { ++callEpoch; starting = false; }
  voice.open = false;
  voice.bubbleExpanded = false;
  if (!active()) {
    voice.originThreadId = null;
    voice.originThreadTitle = "Live chat";
  }
  paint();
}

// Stop local capture immediately, even if the request to end the session fails.
export function haltVoiceInput(): void {
  cancelVoiceNote();
  stopVoiceReview();
  reviewPause = undefined;
  reconnectForSpeech = false;
  creationRequests.clear();
  const hadCall = !!ownedSession;
  const hadPlan = !!voice.workspace;
  ++callEpoch;
  voice.workspace = null;
  voice.snap = null;
  clearTimeout(voiceProgressTimer);
  handledTurns.clear();
  planEdit = null;
  voice.feed = [];
  voice.interim = "";
  starting = false; ownedSession = null; voice.hold = false; voice.micMuted = true; voice.busy = false;
  voice.draft = ""; voice.bubblePos = null; voice.speedPop = false; playback = null; voice.busy = false;
  stopAudioInput(); stopSpeaking(); closeWs(); stopCallTimer();
  if (state.rpTab === "voice") {
    state.rpTab = previousPanel?.tab ?? "work";
    state.rpOpen = previousPanel?.open ?? true;
    document.body.classList.toggle("rp-closed", !state.rpOpen);
  }
  previousPanel = null;
  if (hadPlan) emit("rp");
  if (hadCall) emit("voice-lines");
}

// A slash command already started or ended the server session. Do not create
// another session or let a status query turn into microphone permission.
export async function afterVoiceCommand(args: string, status?: VoiceStatus & { transcriptCard?: VoiceTranscriptCard }): Promise<void> {
  const sub = args.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  if (!status?.state) { await refreshVoice(); return; }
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

const CLOUD_KEY_META: Partial<Record<Provider, { label: string; envName: string; url: string }>> = {
  gemini_live: { label: "Google Gemini", envName: "GEMINI_API_KEY", url: "https://aistudio.google.com/apikey" },
  openai_realtime: { label: "OpenAI", envName: "OPENAI_API_KEY", url: "https://platform.openai.com/api-keys" },
  xai_realtime: { label: "xAI", envName: "XAI_API_KEY", url: "https://console.x.ai" },
};
let voiceKeyDraft = "";
let voiceKeyBusy = false;
let voiceKeyError = "";

async function saveVoiceKeyDirect(envName: string, value: string): Promise<void> {
  if (state.demo) {
    await post("/api/vault/secrets", { name: envName, value, scope: "global", projectId: null });
    return;
  }
  try {
    await put(`/api/vault/secrets/${encodeURIComponent(envName)}`, { value, scope: "global", projectId: null });
  } catch (e) {
    if (e instanceof ApiError && (e.status === 404 || e.status === 405)) {
      await post("/api/vault/secrets", { name: envName, value, scope: "global", projectId: null });
    } else {
      throw e;
    }
  }
}

function catalogVoicesFor(c: VoiceConfig): VoiceOption[] {
  if (usesBrowserVoices(c.provider)) return deviceCatalog(c.provider).voices;
  if (voiceCatalog && voiceCatalog.provider === c.provider && voiceCatalog.voices.length) {
    return voiceCatalog.voices;
  }
  const fallback = c.provider === "local_whisper_piper" && (c.localVoiceSource==="built_in" || localEngine(c) === "Kokoro")
    ? [localSpeaker(c)] : SPEAKERS[c.provider];
  return fallback.map((id) => ({
    id,
    name: id,
    gender: "",
    languageCode: id.startsWith("es_MX") ? "es-MX" : id.startsWith("es_") ? "es-ES" : "en-US",
    accent: "",
    style: "",
    classic: true,
  }));
}

function voiceOptionLabel(v: VoiceOption): string {
  const genderCap = v.gender ? v.gender.charAt(0).toUpperCase() + v.gender.slice(1) : "";
  const parts: string[] = [];
  if (genderCap) parts.push(genderCap);
  if (v.style) parts.push(v.style);
  const meta = parts.join(" · ");
  if (v.classic) return meta ? `${v.name} — ${meta}` : v.name;
  const region = v.accent || languageLabel(v.languageCode);
  return meta ? `${v.name} (${region}) — ${meta}` : `${v.name} (${region})`;
}

function filteredVoiceOptions(c: VoiceConfig, qOverride?: string): {
  allVoices: VoiceOption[];
  regionalLanguages: { code: string; count: number }[];
  shown: VoiceOption[];
  groupCount: number;
} {
  const allVoices = catalogVoicesFor(c);
  const regionalVoices = allVoices.filter((v) => !v.classic);
  const classicVoices = allVoices.filter((v) => v.classic);
  const langCounts = new Map<string, number>();
  for (const v of regionalVoices) {
    langCounts.set(v.languageCode, (langCounts.get(v.languageCode) ?? 0) + 1);
  }
  const regionalLanguages = Array.from(langCounts.entries()).map(([code, count]) => ({ code, count }));

  let pool: VoiceOption[];
  if (c.provider !== "gemini_live" || regionalVoices.length === 0) {
    pool = allVoices;
  } else if (voiceLangFilter === "all") {
    pool = allVoices;
  } else if (voiceLangFilter === "classic" || !langCounts.has(voiceLangFilter)) {
    pool = classicVoices.length ? classicVoices : allVoices;
  } else {
    pool = regionalVoices.filter((v) => v.languageCode === voiceLangFilter);
  }

  const groupCount = pool.length;
  const q = (qOverride ?? voiceSearch).trim().toLowerCase();
  let shown = q
    ? pool.filter((v) => `${v.name} ${v.id} ${v.gender} ${v.accent} ${languageLabel(v.languageCode)} ${v.style}`.toLowerCase().includes(q))
    : pool;

  if (!q && !usesBrowserVoices(c.provider) && c.speaker && !shown.some((v) => v.id === c.speaker)) {
    const activeOpt = allVoices.find((v) => v.id === c.speaker) ?? {
      id: c.speaker,
      name: c.speaker,
      gender: "",
      languageCode: "en-US",
      accent: "",
      style: "",
      classic: true,
    };
    shown = [activeOpt, ...shown];
  }
  return { allVoices, regionalLanguages, shown, groupCount };
}

function voiceSpeakerOptionsHtml(shown: VoiceOption[], selected: string): string {
  if (!shown.length) return `<option value="" disabled>No matching voices</option>`;
  return shown
    .map((v) => `<option value="${esc(v.id)}" ${v.id === selected ? "selected" : ""}>${esc(voiceOptionLabel(v))}</option>`)
    .join("");
}

// ---------- voice settings (inside Settings) ----------
function settingsSpeakerOptions(shown: VoiceOption[], selected: string): string {
  // A filter with one match must still let the user select that first result.
  const prompt = shown.length && !shown.some(v => v.id === selected)
    ? '<option value="" disabled selected>Choose a voice</option>' : "";
  return prompt + voiceSpeakerOptionsHtml(shown,selected);
}

// The waveform is a static illustration. Settings never starts audio capture.
const speakerWave = `<svg viewBox="0 0 230 74" aria-hidden="true" focusable="false"><path d="${Array.from({ length: 57 }, (_, i) => {
  const envelope = (x: number, width: number) => Math.exp(-(((i - x) / width) ** 2));
  const h = 1 + Math.round((envelope(8, 4) * 11 + envelope(19, 5) * 31 + envelope(29, 3) * 13
    + envelope(38, 5) * 23 + envelope(48, 4) * 9) * (.63 + .37 * Math.abs(Math.sin(i * 1.6 + .3))));
  return `M${i * 4 + 3} ${37 - h}v${h * 2}`;
}).join("")}" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>`;

export function resetVoiceSettingsDraft(): void {
  voiceKeyDraft = "";
  voiceKeyError = "";
  const input = document.querySelector<HTMLInputElement>("#voice-inline-key");
  if (input) input.value = "";
}

// Keep a pending key out of markup and wipe it when the user leaves Voice.
export function syncVoiceSettingsDraft(): void {
  syncVoiceReadiness();
  const input = document.querySelector<HTMLInputElement>("#voice-inline-key");
  if (!input || input.closest("[hidden]")) resetVoiceSettingsDraft();
  else input.value = voiceKeyDraft;
}

function voiceSetupHtml(c: VoiceConfig): string {
  const cloud = CLOUD_KEY_META[c.provider];
  if (!cloud || c.keychainConfigured?.[c.provider]) return "";
  const busy = voiceKeyBusy ? "disabled" : "";
  return `<div class="sv-key" data-testid="voice-key-setup">
    <div><label for="voice-inline-key">${icon("lock", 15)} ${esc(cloud.label)} API key</label>
      <button class="sv-link" type="button" data-act="voice-open-url" data-url="${esc(cloud.url)}">Get a key ${icon("external", 13)}</button></div>
    <div data-testid="voice-inline-key-bar">
      <input class="field" id="voice-inline-key" type="password" spellcheck="false" autocapitalize="off" autocomplete="new-password" placeholder="Paste your key" aria-label="${esc(cloud.label)} API key" aria-describedby="sv-key-note" ${busy}>
      <button type="button" class="btn-sec" data-act="voice-inline-key-save" data-env="${esc(cloud.envName)}" data-testid="voice-inline-key-save" ${busy}>${voiceKeyBusy ? "Saving…" : "Save key"}</button>
    </div>
    <p id="sv-key-note">${state.demo ? "Demo only. Use sample text and keep real keys out of the demo." : "Stored in your encrypted keychain for all projects."}</p>
    ${voiceKeyError ? `<p role="alert">${esc(voiceKeyError)}</p>` : ""}
  </div>`;
}

export function voiceSettingsHtml(): string {
  const c = cfg();
  if (!c) return `<div class="sv-unavailable" role="status">${icon("micOff",22)}<div><strong>Voice is unavailable</strong><p>Start the engine to choose a provider and speaker.</p></div></div>`;
  const { allVoices, regionalLanguages, shown, groupCount } = filteredVoiceOptions(c);
  const classicCount = allVoices.filter(v => v.classic).length;
  const grouped = c.provider === "gemini_live" && regionalLanguages.length > 0;
  const group = voiceLangFilter === "all" || regionalLanguages.some(r => r.code === voiceLangFilter) ? voiceLangFilter : "classic";
  const controls = grouped ? `<div class="sv-filters">
    <select class="field" id="voice-lang-filter" data-testid="voice-lang-filter" data-vfilter="lang" aria-label="Voice group">
      <option value="classic" ${group === "classic" ? "selected" : ""}>Classic Gemini voices (${classicCount})</option>
      ${regionalLanguages.map(r => `<option value="${esc(r.code)}" ${group === r.code ? "selected" : ""}>${esc(languageLabel(r.code))} (${r.count})</option>`).join("")}
      <option value="all" ${group === "all" ? "selected" : ""}>All voices (${allVoices.length.toLocaleString()})</option>
    </select>
    ${groupCount > 40 ? `<input class="field" id="voice-search" placeholder="Name, style or language" aria-label="Filter voices" value="${esc(voiceSearch)}">` : ""}
  </div>` : "";
  const local = c.provider === "local_whisper_piper";
  const selected = allVoices.find(v => v.id === c.speaker);
  const device = usesBrowserVoices(c.provider);
  const title = selected?.name || (device ? "Device voice" : c.speaker || "Default");
  const current = voice.status?.state.activeSpeaker;
  const provider = PROVIDERS.find(([id]) => id === c.provider)?.[1] ?? "Voice provider";
  const browser = !local && bridgeInfo().transport === "browser_fallback";
  const engine = localEngine(c);
  const route = state.demo ? "Demo only. The microphone stays off."
    : browser ? "Without a key you can type or choose browser speech. Browser recognition may use an online service."
    : local ? `Whisper transcribes audio and ${engine} reads replies on this computer. Your chat model still receives text.`
    : `${provider} processes your audio in the cloud. A detected key doesn’t confirm account access. Provider fees may apply.`;
  const effect = device ? allVoices.length ? "The next reply uses the device voice you choose." : "No on-device voice found. Read replies in chat or start Piper."
    : browser ? `Save a key to use ${provider}. Cloud usage may incur fees.`
    : local ? "Voice and speed apply to the next reply."
    : `${active() && current && current !== c.speaker ? `Current call · ${allVoices.find(v => v.id === current)?.name || current}. ` : ""}Voice changes on the next call. Speed changes on the next playback.`;
  return `<div class="sv-body" data-testid="voice-settings">
    <div class="sv-grid">
      <div class="sv-source">
        <h3 id="sv-providers">Voice provider</h3>
        <div class="sv-providers" role="radiogroup" aria-labelledby="sv-providers">${PROVIDERS.map(([id, label]) => {
          const own = id === c.provider;
          const onDevice = id === "local_whisper_piper";
          const ready = !!c.keychainConfigured?.[id];
          return `<button type="button" role="radio" aria-checked="${own}" tabindex="${own ? 0 : -1}" data-testid="voice-provider-${id}" data-act="voice-provider" data-v="${id}" ${voiceKeyBusy ? "disabled" : ""}>
            <span class="sv-radio" aria-hidden="true"></span><span>${onDevice ? "Whisper + " + engine : esc(label)}</span>
            <small>${onDevice ? ready ? "Local" : "Set up locally" : ready ? "Key detected" : "Needs key"}</small></button>`;
        }).join("")}</div>
        ${voiceSetupHtml(c)}
        <div class="sv-route">${icon(browser ? "globe" : local ? "monitor" : "link",16)}<div>
          <strong>${esc(voiceRoute())}</strong><p>${esc(route)}</p>
        </div></div>
      </div>
      <div class="sv-controls">
        <h3>Voice and speed</h3>
        <div class="sv-signature">
          <div><strong>${esc(title)}</strong><span>${esc(selected?.style || selected?.accent || (local ? engine : provider))}</span></div>
          ${speakerWave}
        </div>
        <div class="sv-field"><div><label for="voice-speaker">Speaker voice</label><span>${allVoices.length.toLocaleString()} voices</span></div>
          ${controls}<select class="field" id="voice-speaker" data-testid="voice-speaker" data-vcfg="speaker" aria-label="Speaker" aria-describedby="sv-effect" ${!allVoices.length ? "disabled" : ""}>${settingsSpeakerOptions(shown,c.speaker)}</select></div>
        <div class="sv-field"><div><label for="sv-speed">Voice speed</label><output for="sv-speed" id="voice-speed-val">${spdText(c.speed)}</output></div>
          <input type="range" id="sv-speed" min="0.75" max="1.75" step="0.05" value="${c.speed}" data-testid="voice-speed" data-vcfg="speed" aria-label="Speaking speed" aria-describedby="sv-effect" aria-valuetext="${spdText(c.speed)}">
          <div class="sv-scale" aria-hidden="true"><span>0.75×</span><span>1×</span><span>1.25×</span><span>1.5×</span><span>1.75×</span></div>
        </div>
        <p id="sv-effect">${esc(effect)}</p>
      </div>
    </div>
    <div class="sv-duplex"><div><strong>Hands-free conversation</strong><p id="sv-hands">Listen between turns and interrupt replies. Turn off to use the microphone one turn at a time.</p></div>
      <button type="button" class="switch" role="switch" aria-label="Hands-free duplex" aria-describedby="sv-hands" aria-checked="${c.duplex}" data-testid="voice-duplex-setting" data-act="voice-duplex-setting"></button>
    </div>
    ${local?"":`<div class="sv-duplex"><div><strong>Coordinate the workspace</strong>
      <p id="sv-workspace">${active()?"End this call to change access. ":""}Share project and chat names, model names, progress and available controls with ${esc(provider)} during live calls. Review assignments before work starts.</p></div>
      <button type="button" class="switch" role="switch" aria-label="Coordinate the workspace" aria-describedby="sv-workspace" aria-checked="${!!c.workspaceCoordinator}" data-act="voice-coordinator-setting" ${active()?"disabled":""}></button>
    </div>`}
    ${localVoiceHtml(c, active())}
    ${voiceReadinessHtml()}
    <div class="sv-start"><span>${icon(ownsCall() && !voice.micMuted ? "mic" : "micOff",16)} ${ownsCall() ? esc(stateLabel()) : "Microphone off. Choose Start when you’re ready."}</span>
      <button type="button" class="btn-cta" data-act="voice-open">${ownsCall() ? "Return to voice" : "Open voice"} ${icon("arrowr",15)}</button></div>
  </div>`;
}

export function initVoice(): void {
  initReviewVoice({
    active: () => active() || starting || stopping,
    session: () => ownsCall() ? ownedSession : null,
    source: () => {
      const c = cfg();
      if (!c || !(c.localWhisperReady ?? c.keychainConfigured?.local_whisper_piper)) return null;
      return c.localVoiceSource === "built_in" ? "whisper" : "local";
    },
    listening: () => mayCapture() && (voice.recOn || voice.pcmOn && isPcmCapturing()),
    matches: target => sameOrigin() && state.view === "chat" && target.threadId === state.threadId &&
      (target.projectId || "default") === (state.projectId || "default") && target.worktree === state.worktree &&
      !!activeThread() && !activeThread()?.archived && state.model === originOptions?.model,
    pause: pauseForReview,
    release: releaseReview,
  });
  initLocalVoice(cfg, saveVoiceConfig, refreshVoice, active);
  on("nav", () => { if (state.view === "settings") void refreshLocalPacks(); });
  initDuet(cfg, () => active() || starting || stopping);
  initFieldMics();
  initDictation(cfg, () => active() || starting || stopping || checkingVoiceDevice());
  initVoiceReadiness(() => !!(active() || starting || stopping || voice.recOn || voice.pcmOn));
  on("nav", syncVoiceReadiness);
  on("voice", () => { paint(); document.dispatchEvent(new CustomEvent("vc-voice")); });
  on("vault", () => { void refreshVoice(); });
  on("nav", paint); on("thread", paint); on("rp", paint);
  const resetPosition = () => {
    voice.bubblePos = null;
    for (const el of [dock(), bubble()]) if (el) positionDock(el);
    if (voice.speedPop) alignPlaybackMenu();
  };
  window.addEventListener("resize", resetPosition);
  acts["voice-reset-dock"] = (_button, event) => {
    if (event instanceof MouseEvent && event.detail && Date.now() < dragSuppressUntil) return;
    resetPosition();
  };
  acts["voice-open"] = () => openDock();
  acts["voice-fallback-consent"] = () => {
    if (!offerBrowser || !mayCapture() || !micSupported() || cfg()?.provider === "local_whisper_piper") return;
    offerBrowser = false;
    voice.setupNotice = "";
    startRec();
    paint();
  };
  acts["voice-close"] = () => closeDock();
  window.speechSynthesis?.addEventListener?.("voiceschanged", () => {
    const provider = cfg()?.provider;
    if (provider && usesBrowserVoices(provider)) void refreshVoiceCatalog(provider, true);
  });
  acts["voice-toggle"] = () => (active() || starting ? void stopSession() : void startSession());
  window.addEventListener("pagehide", () => {
    const sessionId = ownedSession;
    haltVoiceInput();
    if (sessionId && !state.demo) {
      void fetch("/api/voice/session/stop", { method: "POST", keepalive: true, headers: { "Content-Type": "application/json" }, body: JSON.stringify({ sessionId }) }).catch(() => {});
    }
  });
  acts["voice-bubble-expand"] = () => { voice.bubbleExpanded = !voice.bubbleExpanded; paint(); };
  acts["voice-plan-show"] = (button) => {
    const plan = visibleVoicePlan();
    if (!plan || plan.planId !== button.dataset.planId) return;
    rememberPanel();
    showPanel("voice");
  };
  acts["voice-plan-question"] = async (button) => {
    const plan = visibleVoicePlan();
    if (!plan || plan.planId !== button.dataset.planId || voice.busy || !sameOrigin() || !state.live || state.demo) return;
    if (planEdit) { document.getElementById("voice-step-text")?.focus(); return; }
    const query = { blocked: "What's blocked?", read: "Read my plan", undo: "Undo that edit",
      progress: "Read progress" }[button.dataset.query || ""];
    if (!query) return;
    await dispatch(query, { ...commandTarget(), triageItemId: undefined, reviewToken: undefined });
  };
  acts["voice-plan-edit"] = async (button) => {
    const plan = visibleVoicePlan();
    const step = plan?.steps.find(s => s.id === button.dataset.step);
    if (!plan || plan.phase !== "review" || plan.planId !== button.dataset.planId || !step || voice.busy) return;
    const mode = button.dataset.mode;
    if (!mode) {
      if (planEdit) return;
      planEdit = { planId: plan.planId, step: step.id, text: step.prompt };
      emit("rp");
      document.querySelector<HTMLTextAreaElement>("#voice-step-text")?.select();
      return;
    }
    if (planEdit?.planId !== plan.planId || planEdit.step !== step.id) return;
    if (mode === "save") {
      const text = planEdit.text.trim();
      if (!text) { document.getElementById("voice-step-text")?.focus(); return; }
      if (text !== step.prompt) {
        const target = { ...commandTarget(), triageItemId: undefined, reviewToken: undefined };
        if (!await dispatch(`Change step ${step.id} to ${text}`, target)) return;
        if (visibleVoicePlan()?.planId === plan.planId) return;
      }
    }
    planEdit = null;
    emit("rp");
    document.querySelector<HTMLElement>(`[data-act="voice-plan-edit"][data-step="${CSS.escape(step.id)}"]`)?.focus();
  };
  acts["voice-plan-refresh"] = (button) => planControl(button, "refresh");
  acts["voice-plan-apply"] = (button) => planControl(button, "apply");
  acts["voice-plan-cancel"] = (button) => planControl(button, "cancel");
  acts["voice-plan-choose"] = (button) => planControl(button, "choose");
  acts["voice-plan-open"] = async (button) => {
    const plan = visibleVoicePlan();
    if (plan && plan.planId === button.dataset.planId) await openVoiceTarget(plan, button.dataset.id ?? "");
  };
  acts["voice-plan-fleet"] = reviewFleetStep;
  acts["voice-plan-decision"] = async (button) => {
    const plan = visibleVoicePlan();
    const step = plan?.steps.find(s => s.id === button.dataset.step);
    if (!plan || plan.planId !== button.dataset.planId || !step?.reviewId ||
        step.threadId !== button.dataset.id || !ownsCall()) return;
    await openVoiceTarget(plan, step.threadId);
    await loadWork();
    if (plan !== visibleVoicePlan() || state.threadId !== step.threadId) return;
    const item = state.triage.find(row => row.id === step.reviewId && row.status === "pending" &&
      row.threadId === step.threadId && row.projectId === step.projectId && row.worktree === step.worktree);
    if (!item) { toast("That request has changed. Refresh the plan before reviewing it.", true); return; }
    openWorkItem(item.id);
  };
  acts["voice-plan-home"] = async (button) => {
    const plan = visibleVoicePlan();
    if (plan && plan.planId === button.dataset.planId) await returnToVoiceHome();
  };
  acts["voice-return-origin"] = () => returnToVoiceHome();
  returnToVoiceHome = async () => {
    if (!ownsCall()) { toast("Microphone off in this window."); return; }
    const id = voice.originThreadId, project = originProjectId, checkout = originWorktree;
    const epoch = callEpoch;
    const thread = state.threads.find(t => t.id === id);
    if (id && (!thread || thread.archived || (thread.worktree || "main") !== checkout ||
        (thread.projectId || "default") !== (project || "default")) ||
        project && !state.projects.some(p => p.id === project && !p.archived)) {
      toast("The original chat is unavailable.", true);
      return;
    }
    voice.collapsed = false;
    resetPosition();
    state.view = "chat";
    state.rpExpanded = false;
    document.body.classList.remove("m-sb", "m-rp");
    emit("outputs-exit-big");
    if (id && !sameOrigin()) await openThread(id);
    else if (!id && !sameOrigin()) {
      const expectedThread = project === state.projectId ? state.threadId : null;
      await selectProject(project);
      if (epoch !== callEpoch || state.threadId !== expectedThread || state.projectId !== project || state.view !== "chat") return;
      if (checkout !== "main" && !state.worktrees.some(w => w.name === checkout)) {
        toast("The original chat is unavailable.", true);
        return;
      }
      if (state.worktree !== checkout) { state.worktree = checkout; emit("worktree-reset"); }
      await openThread(null);
    }
    if (epoch === callEpoch && sameOrigin()) {
      emit("nav", "rp");
      dock()?.querySelector<HTMLElement>('[data-act="voice-collapse"]')?.focus({ preventScroll: true });
    }
  };
  acts["voice-start"] = () => void startSession();
  acts["voice-stop"] = () => void stopSession();
  acts["voice-barge"] = () => { if (ownsCall()) bargeIn(); };
  acts["voice-mute"] = () => { voice.speakerOn = !voice.speakerOn; setPcmAgentMuted(!voice.speakerOn); if (!voice.speakerOn) stopSpeaking(); paint(); };
  acts["voice-mute-mic"] = () => {
    if (!ownsCall() || state.demo) return;
    if (reviewPause) {
      if (reviewPause.ending) {
        reviewPause.resume = true;
        if (!ws) connectWs();
        else wsSend({type:reviewPause.ending,sessionId:reviewPause.sessionId,requestId:reviewPause.requestId});
      } else { cancelVoiceNote(); stopVoiceReview(); }
      return;
    }
    if (voice.micMuted) { resumeListening(); return; }
    voice.micMuted = true;
    voice.hold = false;
    if (voice.pcmOn) wsSend({ type: "audio_commit", ...commandTarget() });
    stopAudioInput();
    paint();
  };
  acts["voice-speed-pop"] = (_b, ev) => {
    ev.stopPropagation();
    if (voice.speedPop) { closePlaybackMenu(); return; }
    const c = cfg();
    if (!c || !ownsCall()) return;
    playback = { provider: c.provider, speed: c.speed, speaker: c.speaker, saving: false, failed: false };
    voice.speedPop = true;
    if (voiceCatalog?.provider !== c.provider || !voiceCatalog.voices.length) void refreshVoiceCatalog(c.provider, true);
    paint();
    document.getElementById("voice-live-speed")?.focus({ preventScroll: true });
  };
  acts["voice-speed-set"] = async () => {
    const choice = playback, c = cfg();
    if (!choice || choice.saving || !c || choice.provider !== c.provider || !ownsCall()) return;
    const patch: { speaker?: string; speed?: number } = {};
    if (choice.speed !== c.speed) patch.speed = choice.speed;
    if (choice.speaker !== c.speaker) {
      if (voiceCatalog?.provider !== c.provider || !voiceCatalog.voices.some(v => v.id === choice.speaker)) return;
      patch.speaker = choice.speaker;
    }
    if (!Object.keys(patch).length) { closePlaybackMenu(); return; }
    choice.saving = true; choice.failed = false; paint();
    const saved = await saveVoiceConfig(patch);
    if (playback !== choice) return;
    if (saved && cfg()?.provider === choice.provider && cfg()?.speaker === choice.speaker && cfg()?.speed === choice.speed) {
      closePlaybackMenu();
      toast(state.demo ? "Updated this demo session." : isRealtimeTransport() && patch.speaker ?
        "The new voice starts on your next call." : "Voice settings saved.");
    } else {
      choice.saving = false; choice.failed = true; paint();
      document.getElementById("voice-live-speed")?.focus({ preventScroll: true });
    }
  };
  acts["voice-collapse"] = (button) => {
    const restoreFocus = document.activeElement === button;
    resetPosition();
    voice.collapsed = !voice.collapsed;
    voice.speedPop = false;
    paint();
    if (restoreFocus) dock()?.querySelector<HTMLElement>('[data-act="voice-collapse"]')?.focus();
  };
  acts["open-transcript"] = async (b) => {
    const sid = b.dataset.sessionId!;
    const thread = state.threadId, project = state.projectId;
    let card: VoiceTranscriptCard | null = transcriptCache.get(sid) ?? null;
    try {
      const r = await get<any>(`/api/voice/sessions/${encodeURIComponent(sid)}/transcript`);
      if (r?.transcriptCard?.sessionId === sid) card = r.transcriptCard;
      else if (r?.sessionId === sid) card = r;
    } catch { /* fallback to cache or message meta */ }
    if (thread !== state.threadId || project !== state.projectId || state.view !== "chat") return;
    if (!card) {
      const m = [...state.messages, ...state.notes].find((x) => x.kind === "voice_transcript" && x.meta?.transcriptCard?.sessionId === sid);
      card = m?.meta?.transcriptCard ?? null;
    }
    if (!card) { toast("Transcript is not available yet.", true); return; }
    transcriptCache.set(card.sessionId, card);
    state.transcriptViewer = card;
    state.view = "chat";
    state.rpOpen = true;
    persist();
    document.body.classList.remove("rp-closed");
    emit("nav", "rp");
    document.body.classList.add("m-rp");
  };
  document.addEventListener("click", (e) => {
    if (voice.speedPop && !(e.target as HTMLElement).closest(".vd-speed-host")) closePlaybackMenu(false);
  });
  acts["voice-coordinator-setting"] = async b => {
    const c=cfg();
    if(!c||active()||c.provider==="local_whisper_piper")return;
    b.setAttribute("disabled","");
    try{await saveVoiceConfig({expectedProvider:c.provider,workspaceCoordinator:!c.workspaceCoordinator});}
    finally{emit("settings");}
  };
  acts["voice-duplex-setting"] = async (b) => {
    const d = b.getAttribute("aria-checked") !== "true";
    if (b.getAttribute("aria-busy") === "true") return;
    b.setAttribute("aria-busy", "true");
    await saveVoiceConfig({ duplex: d });
    b.removeAttribute("aria-busy");
  };
  acts["voice-refresh"] = () => void refreshSnapshot();
  acts["voice-send"] = async () => {
    const text = voice.draft;
    if (!text.trim() || voice.busy || !ownsCall() || !sameOrigin() || state.view !== "chat" || voice.collapsed) return;
    const epoch = callEpoch;
    if (await dispatch(text.trim()) && epoch === callEpoch && voice.draft === text) {
      voice.draft = "";
      paint();
    }
  };
  acts["voice-settings"] = () => { state.view = "settings"; state.settingsSection = "voice"; emit("nav"); };
  acts["voice-provider"] = async (b) => {
    const p = b.dataset.v as Provider;
    const before = cfg()?.provider;
    if (p === before || voiceKeyBusy || starting || stopping) return;
    if (active()) {
      const session = ownedSession;
      if (!ownsCall()) { toast("End voice in the window that started the call before switching providers.", true); return; }
      if (!await confirmBox("End the current voice call?",
        "Switching providers ends this call and stops the microphone. Start another call when you’re ready.", "End and switch")) return;
      if (session !== ownedSession || !ownsCall() || state.view !== "settings") return;
      await stopSession();
      if (active() || cfg()?.provider !== before || state.view !== "settings") return;
    }
    resetVoiceSettingsDraft();
    const speaker = p === "local_whisper_piper" && cfg() ? localSpeaker(cfg()!) : SPEAKERS[p][0];
    if (await saveVoiceConfig({ provider: p, speaker })) emit("settings");
  };
  acts["voice-open-url"] = async (b) => {
    const url = b.dataset.url;
    if (!url) return;
    await openExternalUrl(url);
    toast("Opened key page in your browser—copy your key and paste it back here.");
    $<HTMLInputElement>("#voice-inline-key")?.focus();
  };
  acts["voice-inline-key-save"] = async (b) => {
    const envName = b.dataset.env ?? "";
    const inp = $<HTMLInputElement>("#voice-inline-key");
    const val = (inp?.value ?? voiceKeyDraft).trim();
    if (!envName || voiceKeyBusy) return;
    if (!val) {
      toast("Paste your API key first.", true);
      inp?.focus();
      return;
    }
    voiceKeyBusy = true;
    voiceKeyError = "";
    emit("settings");
    try {
      await saveVoiceKeyDirect(envName, val);
      voiceKeyDraft = "";
      if (inp) inp.value = "";
      await refreshVoice();
      await refreshVoiceCatalog(cfg()?.provider, true);
      emit("vault");
      toast(state.demo ? "Demo key saved." : "Key saved. Start a call to check voice access.");
    } catch (e) {
      voiceKeyError = e instanceof ApiError && e.status === 0 ? "Reconnect the engine and save again." : "Couldn’t save the key. Check your keychain and try again.";
      toast(voiceKeyError, true);
    } finally {
      voiceKeyBusy = false;
      emit("settings");
    }
  };
  document.addEventListener("keydown", (e) => {
    const id = (e.target as HTMLElement)?.id;
    const provider = (e.target as HTMLElement)?.closest<HTMLButtonElement>('[data-act="voice-provider"]');
    if (provider && ["ArrowRight","ArrowDown","ArrowLeft","ArrowUp","Home","End"].includes(e.key)) {
      e.preventDefault();
      const options = Array.from(provider.parentElement!.querySelectorAll<HTMLButtonElement>("button"));
      const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : -1;
      const next = e.key === "Home" ? options[0] : e.key === "End" ? options.at(-1)! :
        options[(options.indexOf(provider) + options.length + step) % options.length];
      next.focus();
      next.click();
      return;
    }
    if (e.key === "Escape" && voice.speedPop) {
      e.preventDefault(); e.stopPropagation(); closePlaybackMenu();
    } else if (e.key === "Enter" && id === "voice-in" && !e.isComposing && !e.repeat) {
      e.preventDefault();
      (acts["voice-send"] as any)();
    } else if (e.key === "Enter" && id === "voice-inline-key" && !e.isComposing && !e.repeat) {
      e.preventDefault();
      const btn = document.querySelector<HTMLElement>('[data-testid="voice-inline-key-save"]');
      btn?.click();
    }
  }, true);
  document.addEventListener("change", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.name === "voice-live-speaker" || t.id === "voice-live-speed") {
      if (playback && !playback.saving) {
        if (t.name === "voice-live-speaker") playback.speaker = t.value;
        else playback.speed = Number(t.value);
      }
      return;
    }
    if (t.dataset?.vfilter === "lang") {
      voiceLangFilter = t.value || "classic";
      voiceSearch = "";
      emit("settings");
      return;
    }
    const k = t.dataset?.vcfg; if (!k) return;
    const value = k === "speed" ? Number(t.value) : t.value;
    const address = ["localWhisperUrl","localPiperUrl","localKokoroUrl"].includes(k);
    const installing = k === "localVoiceSource" && value === "built_in";
    void saveVoiceConfig({ [k]: value, ...(address ? { localVoiceSource:"http" } : installing ? { localTtsEngine:"kokoro" } : {}) });
  });
  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.id === "voice-step-text" && planEdit) {
      if (t.closest<HTMLElement>("[data-voice-step]")?.dataset.voiceStep === planEdit.step &&
          planEdit.planId === visibleVoicePlan()?.planId) planEdit.text = t.value;
      return;
    }
    if (t.id === "voice-in") {
      voice.draft = t.value;
      const send = dock()?.querySelector<HTMLButtonElement>('[data-act="voice-send"]');
      if (send) send.disabled = voice.busy || !voice.draft.trim();
      return;
    }
    if (t.id === "voice-inline-key") {
      voiceKeyDraft = t.value;
      return;
    }
    if (t.id === "voice-search") {
      voiceSearch = t.value;
      const c = cfg();
      const sel = document.querySelector<HTMLSelectElement>('[data-testid="voice-speaker"]');
      if (c && sel) {
        const { shown } = filteredVoiceOptions(c, t.value);
        sel.innerHTML = settingsSpeakerOptions(shown, c.speaker);
      }
      return;
    }
    if (t.dataset?.vcfg === "speed") {
      const val = Number(t.value);
      if (t.id === "voice-live-speed" && playback && !playback.saving) playback.speed = val;
      if (t.id === "sv-speed") {
        const l = document.getElementById("voice-speed-val"); if (l) l.textContent = spdText(val);
        t.setAttribute("aria-valuetext", spdText(val));
        return;
      }
      const r = document.getElementById("vd-spd-read"); if (r) r.textContent = spdText(val);
      t.setAttribute("aria-valuetext", spdText(val));
      const tr = t.closest<HTMLElement>(".vsp-range"); if (tr) tr.style.setProperty("--pct", `${spdPct(val).toFixed(1)}%`);
    }
  });
}

