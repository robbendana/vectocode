import { esc, icon, $, lsGet, lsSet } from "./dom";
import { state, emit, persist, on, toast, activeThread } from "./state";
import { get, put, post, tryGet, wsUrl, ApiError } from "./api";
import { acts } from "./actions";
import { openThread, loadWork, loadThreads, loadWorktrees, refreshMessages, setGear, createThread, registerRun, selectProject } from "./data";
import { openInBrowserTab, notifyBrowserResize } from "./browser-pane";
import { openExternalUrl } from "./native";
import { micSupported } from "./mic";
import { focusGuard } from "./guard";
import type { Gear, VoiceBridge, VoiceClientAction, VoiceTranscriptCard } from "./types";
import { startPcmCapture, stopPcmCapture, setPcmMicMuted, playPcm24k, flushPcmPlayback, setPcmAgentMuted, isPcmCapturing } from "./audio-pcm";

type Provider = "gemini_live" | "openai_realtime" | "xai_realtime" | "local_whisper_piper";
type SState = "idle" | "listening" | "thinking" | "speaking" | "interrupted";
export interface VoiceConfig { enabled: boolean; provider: Provider; duplex: boolean; speaker: string; speed: number; localWhisperUrl: string; localPiperUrl: string; keychainConfigured: Record<string, boolean> }
interface VoiceStatus { config: VoiceConfig; state: { active: boolean; sessionId: string | null; sessionState: SState; activeProjectId: string | null; lastTranscript: string; lastReply: string; bargeInCount: number }; bridge?: VoiceBridge }
interface Snapshot { projects: { id: string; name: string; activeThreads: number; needsOkCount: number; activeWorkersCount: number; readyToShipCount: number }[]; needsOkCount: number; activeWorkersCount: number; readyToShipCount: number; quotas?: { plans: any[] }; spokenSummary: string }
interface Result {
  action: string;
  spokenResponse: string;
  threadId?: string;
  triageItem?: { title?: string } | null;
  clientAction?: VoiceClientAction | null;
  client_action?: VoiceClientAction | null;
  steered?: boolean;
}

export const PROVIDERS: [Provider, string][] = [["gemini_live", "Gemini 4 Live"], ["openai_realtime", "OpenAI Realtime"], ["xai_realtime", "xAI Realtime"], ["local_whisper_piper", "$0 Local Whisper + Piper"]];
const BRIDGE_LABEL: Record<string, string> = {
  gemini_live_ws: "Gemini 4 Live WS",
  openai_realtime_ws: "OpenAI Realtime WS",
  xai_realtime_ws: "xAI Realtime WS",
  local_whisper_piper_http: "$0 Local Whisper+Piper",
  browser_fallback: "Browser Fallback",
};
const SPEED_STEPS = [1, 1.25, 1.5, 0.85];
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
const LABEL: Record<SState, string> = { idle: "Idle", listening: "Listening", thinking: "Thinking", speaking: "Speaking", interrupted: "Interrupted" };

export const voice: {
  open: boolean; collapsed: boolean; speedPop: boolean; bubbleExpanded: boolean; originThreadId: string | null; originThreadTitle: string;
  status: VoiceStatus | null; snap: Snapshot | null; feed: { who: "you" | "coordinator"; text: string }[]; interim: string;
  result: Result | null; draft: string; lastActionLabel: string; setupNotice: string; heard: boolean; busy: boolean; speakerOn: boolean; micMuted: boolean; recOn: boolean; pcmOn: boolean; level: number; wsOk: boolean; hold: boolean;
  startedAtMs: number; elapsedSec: number; bubblePos: { left: number; top: number } | null;
} = {
  open: false, collapsed: false, speedPop: false, bubbleExpanded: false, originThreadId: null, originThreadTitle: "Live chat",
  status: null, snap: null, feed: [], interim: "", result: null, draft: "", lastActionLabel: "", setupNotice: "",
  heard: false, busy: false, speakerOn: true, micMuted: false, recOn: false, pcmOn: false, level: 0, wsOk: false, hold: false,
  startedAtMs: 0, elapsedSec: 0, bubblePos: lsGet<{ left: number; top: number } | null>("vc.vbPos", null),
};

export const transcriptCache = new Map<string, VoiceTranscriptCard>();
let ws: WebSocket | null = null;
let wsRetry = 0;
let wsReconnectTimer: number | undefined;
let wsIntentionalClose = false;
let rec: any = null;
let audio: HTMLAudioElement | null = null;
let ttsTimer: number | undefined;
let callTimer: number | undefined;
let pendingReply = "";
let bargeLoudStreak = 0;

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
const cfg = (): VoiceConfig | null => voice.status?.config ?? null;
const dock = () => document.getElementById("voice-dock");

// ---------- data ----------
let voiceCatalog: VoiceCatalog | null = null;
let voiceCatalogLoading = false;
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
  const p = providerOverride ?? cfg()?.provider ?? "gemini_live";
  const hasKey = !!cfg()?.keychainConfigured?.[p];
  if (
    !force &&
    voiceCatalog &&
    voiceCatalog.provider === p &&
    (p !== "gemini_live" || !hasKey || voiceCatalog.source === "live_api")
  ) {
    return;
  }
  if (voiceCatalogLoading) return;
  voiceCatalogLoading = true;
  try {
    const res = await tryGet<VoiceCatalog | null>(`/api/voice/voices?provider=${encodeURIComponent(p)}`, null);
    if (res && Array.isArray(res.voices)) {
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
    voiceCatalogLoading = false;
  }
}

export async function refreshVoice(): Promise<void> {
  const s = await tryGet<VoiceStatus | null>("/api/voice/status", null);
  if (s) voice.status = s;
  emit("voice");
  void refreshVoiceCatalog();
}
async function refreshSnapshot(): Promise<void> {
  voice.snap = await tryGet<Snapshot | null>("/api/voice/snapshot", null);
  paint();
}
export async function saveVoiceConfig(patch: Record<string, unknown>): Promise<boolean> {
  const prevProv = cfg()?.provider;
  try {
    voice.status = await put<VoiceStatus>("/api/voice/config", patch);
    emit("voice");
    if (voice.status?.config?.provider && voice.status.config.provider !== prevProv) {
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
function speak(text: string): void {
  if (!text || !voice.speakerOn) return;
  if (isRealtimeTransport()) {
    try { window.speechSynthesis?.cancel(); } catch { /* none */ }
    return;
  }
  const c = cfg();
  try {
    const synth = window.speechSynthesis; if (!synth) return;
    synth.cancel();
    const u = new SpeechSynthesisUtterance(text);
    u.rate = c?.speed ?? 1;
    const want = (c?.speaker ?? "").toLowerCase();
    const v = synth.getVoices().find((x) => want && x.name.toLowerCase().includes(want)) ?? synth.getVoices().find((x) => x.lang.toLowerCase().startsWith(localStorage.getItem("vc.lang") === "es" ? "es" : "en"));
    if (v) u.voice = v;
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
  const p = cfg()?.provider ?? "gemini_live";
  const ready = !!cfg()?.keychainConfigured?.[p];
  if (!ready) return { transport: "browser_fallback", ready: true, sampleRate: 24000, detail: "Browser speech active" };
  const map: Record<string, string> = { gemini_live: "gemini_live_ws", openai_realtime: "openai_realtime_ws", xai_realtime: "xai_realtime_ws", local_whisper_piper: "local_whisper_piper_http" };
  return { transport: map[p] ?? "browser_fallback", ready: true, sampleRate: 24000, detail: "Ready for 24 kHz PCM streaming" };
}
function isRealtimeTransport(): boolean {
  const tr = voice.status?.bridge?.transport ?? bridgeInfo().transport;
  return tr === "gemini_live_ws" || tr === "openai_realtime_ws" || tr === "xai_realtime_ws";
}

function handleWsJson(m: any): void {
  switch (m.type) {
    case "voice.state":
      if (voice.status) voice.status = { ...voice.status, state: { ...voice.status.state, sessionState: m.sessionState, active: m.active ?? voice.status.state.active, bargeInCount: m.bargeInCount ?? voice.status.state.bargeInCount } };
      if (m.sessionState === "interrupted") flushPcmPlayback();
      paintState(); break;
    case "voice.bridge":
      if (voice.status) voice.status = { ...voice.status, bridge: { transport: m.transport, ready: !!m.ready, sampleRate: m.sampleRate ?? 24000, detail: m.detail ?? "" } };
      paintState(); break;
    case "voice.transcript": voice.interim = ""; push("you", m.text); break;
    case "voice.reply": {
      if (m.action === "realtime_reply") {
        clearTimeout(ttsTimer);
        pendingReply = "";
        push("coordinator", m.text);
        paint();
        break;
      }
      pendingReply = m.text; push("coordinator", m.text);
      const clientAction: VoiceClientAction | null = m.clientAction ?? m.client_action ?? null;
      voice.result = { action: m.action, spokenResponse: m.text, threadId: m.threadId, clientAction, steered: !!m.steered };
      if (m.steered) {
        setActionLabel("Steered active run");
        void refreshMessages();
        emit("composer");
      }
      if (clientAction) {
        void executeVoiceClientAction(clientAction);
      } else if (!m.steered && m.action === "needs_ok_gated") {
        setActionLabel("Waiting for your OK");
      } else if (!m.steered && m.action === "run_canceled") {
        setActionLabel("Stopped active run");
        void refreshMessages();
      }
      clearTimeout(ttsTimer);
      if (isRealtimeTransport()) {
        pendingReply = "";
      } else {
        ttsTimer = window.setTimeout(() => { if (pendingReply && !isRealtimeTransport()) { speak(pendingReply); } pendingReply = ""; }, 450);
      }
      void loadWork(); void loadThreads(); paint(); break;
    }
    case "voice.audio_pcm": {
      clearTimeout(ttsTimer); pendingReply = "";
      try { window.speechSynthesis?.cancel(); } catch { /* none */ }
      if (m.dataBase64 && voice.speakerOn) playPcm24k(m.dataBase64, m.sampleRate || 24000, cfg()?.speed ?? 1);
      break;
    }
    case "voice.tts_audio": {
      clearTimeout(ttsTimer); pendingReply = "";
      if (m.audioBase64 && voice.speakerOn) { try { audio = new Audio(`data:${m.mime || "audio/wav"};base64,${m.audioBase64}`); void audio.play(); } catch { if (!isRealtimeTransport()) speak(m.text); } }
      else if (!isRealtimeTransport()) speak(m.text);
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
  if (state.demo || !state.live) return;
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
    paintState();
  };
  sock.onclose = () => {
    if (ws !== sock) return;
    ws = null;
    voice.wsOk = false;
    paintState();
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
    if (ev.data instanceof ArrayBuffer) {
      clearTimeout(ttsTimer); pendingReply = "";
      try { window.speechSynthesis?.cancel(); } catch { /* none */ }
      if (voice.speakerOn) playPcm24k(ev.data, voice.status?.bridge?.sampleRate ?? 24000, cfg()?.speed ?? 1);
      return;
    }
    if (ev.data instanceof Blob) {
      clearTimeout(ttsTimer); pendingReply = "";
      try { window.speechSynthesis?.cancel(); } catch { /* none */ }
      void ev.data.arrayBuffer().then((buf) => { if (voice.speakerOn) playPcm24k(buf, voice.status?.bridge?.sampleRate ?? 24000, cfg()?.speed ?? 1); });
      return;
    }
    let m: any; try { m = JSON.parse(ev.data); } catch { return; }
    handleWsJson(m);
  };
}
function wsSend(o: unknown): boolean { if (ws && ws.readyState === 1) { ws.send(JSON.stringify(o)); return true; } return false; }
function push(who: "you" | "coordinator", text: string): void { if (!text) return; voice.feed = [...voice.feed.slice(-5), { who, text }]; paintFeed(); }

// ---------- speech in ----------
function startRec(): void {
  const w = window as any; const Ctor = w.SpeechRecognition || w.webkitSpeechRecognition;
  if (!Ctor) { voice.heard = false; return; }
  stopRec();
  rec = new Ctor(); rec.lang = localStorage.getItem("vc.lang") === "es" ? "es-ES" : "en-US"; rec.continuous = true; rec.interimResults = true;
  rec.onresult = (e: any) => {
    let interim = ""; let fin = "";
    for (let i = e.resultIndex; i < e.results.length; i++) { const r = e.results[i]; if (r.isFinal) fin += r[0].transcript; else interim += r[0].transcript; }
    if ((interim || fin) && (sstate() === "speaking" || sstate() === "thinking")) bargeIn(true);
    voice.interim = interim; paintFeed();
    if (fin.trim()) sendSpoken(fin.trim());
  };
  rec.onerror = (e: any) => {
    const code = String(e?.error ?? "");
    if (code === "not-allowed" || code === "service-not-allowed" || code === "network" || code === "audio-capture") {
      stopRec();
      if (code === "network" || code === "service-not-allowed") {
        void tryFallbackPcmStt();
      } else {
        voice.setupNotice = "Microphone permission was blocked. Allow microphone access in Windows Privacy settings.";
        paintFeed();
        toast(voice.setupNotice, true);
      }
    }
  };
  rec.onend = () => { if (voice.recOn && active() && (cfg()?.duplex || voice.hold)) { try { rec.start(); } catch { /* already running */ } } else { voice.recOn = false; paintState(); } };
  try { rec.start(); voice.recOn = true; voice.heard = true; } catch { voice.recOn = false; }
  paintState();
}
function stopRec(): void { voice.recOn = false; try { rec?.stop(); } catch { /* none */ } rec = null; }

function sendSpoken(text: string): void {
  const t = activeThread();
  const ok = wsSend({ type: "audio_transcript", text, projectId: state.projectId, threadId: t?.id ?? undefined, gear: state.gear });
  if (!ok) void dispatch(text);
  else setLocalState("thinking");
}

let pcmSttChunks: Int16Array[] = [];

function encodeWavFromChunks(chunks: Int16Array[], sampleRate = 16000): string {
  const totalSamples = chunks.reduce((s, c) => s + c.length, 0);
  const dataBytes = totalSamples * 2;
  const buf = new ArrayBuffer(44 + dataBytes);
  const v = new DataView(buf);
  const str = (off: number, s: string) => { for (let i = 0; i < s.length; i++) v.setUint8(off + i, s.charCodeAt(i)); };
  str(0, "RIFF"); v.setUint32(4, 36 + dataBytes, true); str(8, "WAVE");
  str(12, "fmt "); v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
  v.setUint32(24, sampleRate, true); v.setUint32(28, sampleRate * 2, true);
  v.setUint16(32, 2, true); v.setUint16(34, 16, true);
  str(36, "data"); v.setUint32(40, dataBytes, true);
  let off = 44;
  for (const ch of chunks) {
    for (let i = 0; i < ch.length; i++) { v.setInt16(off, ch[i], true); off += 2; }
  }
  const bytes = new Uint8Array(buf);
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(bin);
}

async function tryFallbackPcmStt(): Promise<void> {
  const c = cfg();
  const hasWhisperOrOpenAi = !!c?.keychainConfigured?.local_whisper_piper || !!c?.keychainConfigured?.openai_realtime;
  if (!hasWhisperOrOpenAi) {
    voice.setupNotice = "No local voice model or cloud API key is configured yet. Add a Gemini, OpenAI, or xAI key in Secrets Vault, or connect Local Whisper + Piper in Voice settings.";
    paint();
    return;
  }
  pcmSttChunks = [];
  const ok = await startPcmCapture({
    onFrame: (buf) => { if (!voice.micMuted) pcmSttChunks.push(new Int16Array(buf.slice(0))); },
    onLevel: (lvl) => setLevel(lvl),
    onVoiceActivity: () => { if (sstate() === "speaking" || sstate() === "thinking") bargeIn(true); },
    onCommit: () => {
      const taken = pcmSttChunks;
      pcmSttChunks = [];
      if (taken.reduce((s, x) => s + x.length, 0) < 3200) return;
      const wavBase64 = encodeWavFromChunks(taken, 16000);
      void post<{ text?: string }>("/api/voice/transcribe", { wavBase64 })
        .then((r) => { const txt = (r?.text ?? "").trim(); if (txt) sendSpoken(txt); })
        .catch((e) => { voice.setupNotice = (e as Error).message; paintFeed(); });
    },
  });
  voice.pcmOn = ok;
  if (!ok) {
    voice.setupNotice = "Could not start the microphone. Check Windows microphone privacy permissions.";
    paint();
  }
}

async function startAudioInput(): Promise<void> {
  if (voice.micMuted) return;
  voice.setupNotice = "";
  const br = bridgeInfo();
  if (br.transport !== "browser_fallback" && !state.demo && state.live) {
    const useServerVad = br.transport === "gemini_live_ws" && (cfg()?.duplex ?? true);
    const ok = await startPcmCapture({
      onFrame: (buf) => { if (ws && ws.readyState === 1 && !voice.micMuted) ws.send(buf); },
      onLevel: (lvl) => setLevel(lvl),
      onCommit: useServerVad ? undefined : () => { wsSend({ type: "audio_commit" }); },
      onVoiceActivity: useServerVad ? undefined : () => { if (sstate() === "speaking" || sstate() === "thinking") bargeIn(true); },
    });
    voice.pcmOn = ok;
    if (ok) { stopRec(); return; }
    voice.setupNotice = "Could not open your microphone. Allow microphone access in Windows Privacy settings.";
    paint();
    return;
  }
  if (micSupported()) { startRec(); return; }
  await tryFallbackPcmStt();
}

function stopAudioInput(): void {
  bargeLoudStreak = 0;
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
  const k = String(raw ?? "").trim().toLowerCase();
  if (k === "quick") return "Quick";
  if (k === "vectoflow" || k === "flow") return "VectoFlow";
  if (k === "orchestrator" || k === "orch") return "Orchestrator";
  if (k === "vectohive" || k === "hive") return "VectoHive";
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

export async function executeVoiceClientAction(action: VoiceClientAction | null | undefined): Promise<void> {
  if (!action || typeof action.type !== "string") return;
  switch (action.type) {
    case "set_gear": {
      const gear = normalizeGear(action.gear);
      if (!gear) return;
      setGear(gear);
      setActionLabel(`Switched to ${gear}`);
      return;
    }
    case "open_browser": {
      const rawUrl = typeof action.url === "string" ? action.url.trim() : "";
      if (rawUrl) {
        const normalized = normalizeBrowserUrl(rawUrl);
        setActionLabel(`Opened ${shortUrlLabel(normalized)}`);
        void openInBrowserTab(normalized);
      } else {
        state.view = "chat";
        state.rpTab = "browser";
        state.rpOpen = true;
        state.transcriptViewer = null;
        persist();
        emit("nav", "rp");
        setActionLabel("Opened browser");
      }
      return;
    }
    case "inspect_screen": {
      state.view = "chat";
      state.rpTab = "browser";
      state.rpOpen = true;
      state.transcriptViewer = null;
      persist();
      emit("nav", "rp");
      setActionLabel("Inspecting PC screen");
      requestAnimationFrame(() => {
        const refreshBtn = document.querySelector<HTMLElement>('[data-act="brw-inspect-refresh"]');
        if (refreshBtn) { refreshBtn.click(); return; }
        const inspectBtn = document.querySelector<HTMLElement>('[data-act="brw-inspect-pc"]');
        if (inspectBtn) { inspectBtn.click(); return; }
        const fn = acts["brw-inspect-pc"];
        if (fn) void fn(document.body, new MouseEvent("click"));
      });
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
      let tid = (typeof action.threadId === "string" && action.threadId.trim()) || state.threadId || voice.originThreadId;
      setActionLabel(`Running in ${state.gear}`);
      if (state.demo || !state.live) return;
      if (!prompt) {
        if (tid && tid === state.threadId) await refreshMessages();
        return;
      }
      if (!tid) {
        const nt = await createThread(prompt);
        if (!nt) return;
        tid = nt.id;
        state.threadId = nt.id;
        state.messages = [];
        state.view = "chat";
        emit("nav", "threads", "thread", "projects");
      }
      if (state.runs.some((r) => r.threadId === tid && r.status === "running")) {
        if (tid === state.threadId) await refreshMessages();
        return;
      }
      try {
        const res = await post<any>(`/api/threads/${tid}/runs`, {
          content: prompt,
          mentions: [],
          gear: state.gear,
          model: state.model,
        });
        if (res?.run && tid === state.threadId) {
          state.runExpanded[res.run.id] = res.run.status === "running";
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
      } catch {
        // Guard cleanly when engine already handled or declined a concurrent run
      }
      return;
    }
    case "stop_run": {
      setActionLabel("Stopped active run");
      const tid = (typeof action.threadId === "string" && action.threadId.trim()) || state.threadId || voice.originThreadId;
      state.busy = false;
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
async function startSession(): Promise<void> {
  try { window.speechSynthesis?.cancel(); } catch { /* none */ }
  voice.busy = true;
  if (voice.originThreadId === null && state.threadId) voice.originThreadId = state.threadId;
  if (activeThread()?.title) voice.originThreadTitle = activeThread()!.title;
  paint();
  const tid = voice.originThreadId ?? state.threadId;
  try {
    voice.status = await post<VoiceStatus>("/api/voice/session/start", { projectId: state.projectId ?? undefined, threadId: tid ?? undefined, provider: cfg()?.provider });
    startCallTimer();
    const sid = voice.status?.state?.sessionId ?? "live";
    if (tid) {
      state.notes = [...state.notes, { id: "vd-s-" + sid, threadId: tid, role: "system", kind: "voice_divider", content: `Started voice chat · ${fmtClock()}`, meta: { sessionId: sid, phase: "start" }, createdAt: new Date().toISOString() }];
      await refreshMessages();
    }
    connectWs();
    if ((cfg()?.duplex ?? true) && !voice.micMuted) await startAudioInput();
    await refreshSnapshot();
  } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Voice needs the engine, which is not running." : (e as Error).message, true); }
  voice.busy = false; emit("voice");
}
async function stopSession(): Promise<void> {
  wsIntentionalClose = true;
  clearTimeout(wsReconnectTimer);
  wsReconnectTimer = undefined;
  stopAudioInput(); stopSpeaking();
  const dur = stopCallTimer();
  const tid = voice.originThreadId ?? state.threadId;
  const prevSid = voice.status?.state?.sessionId ?? "";
  voice.speedPop = false;
  voice.bubbleExpanded = false;
  voice.lastActionLabel = "";
  closeDock();
  let card: VoiceTranscriptCard | null = null;
  try {
    const res = await post<any>("/api/voice/session/stop", tid ? { threadId: tid } : {});
    voice.status = res;
    card = res?.transcriptCard ?? null;
  } catch (e) { toast((e as Error).message, true); }
  closeWs();
  voice.interim = "";
  if (card) transcriptCache.set(card.sessionId, card);
  const sid = card?.sessionId ?? prevSid ?? "live";
  if (tid) {
    const sec = card?.durationSec ?? dur;
    const stopTs = card?.endedAt ? new Date(Date.parse(card.endedAt) - 10).toISOString() : new Date().toISOString();
    const cardTs = card?.endedAt ?? new Date(Date.parse(stopTs) + 10).toISOString();
    state.notes = [...state.notes, { id: "vd-e-" + sid, threadId: tid, role: "system", kind: "voice_divider", content: `Stopped voice chat · ${fmtMinSec(sec)}`, meta: { sessionId: sid, phase: "stop" }, createdAt: stopTs }];
    if (card) {
      state.notes = [...state.notes, { id: "vt-n-" + card.sessionId, threadId: tid, role: "system", kind: "voice_transcript", content: card.summaryTitle, meta: { transcriptCard: card }, createdAt: cardTs }];
    }
    await refreshMessages();
  } else if (card) {
    state.transcriptViewer = card;
    state.view = "chat";
    state.rpOpen = true;
    persist();
    document.body.classList.remove("rp-closed");
    emit("nav", "rp");
    document.body.classList.add("m-rp");
  }
  voice.originThreadId = null;
  voice.originThreadTitle = "Live chat";
  emit("voice");
}
export function bargeIn(auto = false): void {
  bargeLoudStreak = 0;
  stopSpeaking();
  if (!wsSend({ type: "barge_in" })) { void post<VoiceStatus>("/api/voice/barge-in").then((s) => { voice.status = s; paintState(); }).catch((e) => { if (!auto) toast((e as Error).message, true); }); }
  setLocalState("interrupted"); setTimeout(() => { if (sstate() === "interrupted") setLocalState("listening"); }, 600);
}
export async function dispatch(text: string): Promise<void> {
  if (!text.trim()) return;
  voice.busy = true; push("you", text); paint();
  try {
    const t = activeThread();
    const r = await post<Result>("/api/voice/dispatch", { projectId: state.projectId ?? undefined, threadId: t?.id ?? undefined, transcript: text, gear: state.gear, requireConfirmOnExternal: true });
    voice.result = r; push("coordinator", r.spokenResponse); speak(r.spokenResponse);
    const clientAction = r.clientAction ?? r.client_action ?? null;
    if (r.steered) {
      setActionLabel("Steered active run");
      void refreshMessages();
      emit("composer");
    }
    if (clientAction) {
      void executeVoiceClientAction(clientAction);
    } else if (!r.steered && r.action === "needs_ok_gated") {
      setActionLabel("Waiting for your OK");
    } else if (!r.steered && r.action === "run_canceled") {
      setActionLabel("Stopped active run");
      void refreshMessages();
    }
    void loadWork(); void loadThreads();
  } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Voice needs the engine, which is not running." : (e as Error).message, true); }
  voice.busy = false; paint();
}

// ---------- rendering ----------
function miniBars(): string { return `<span class="vbars-mini" aria-hidden="true"><i></i><i></i><i></i></span>`; }
function spdPct(v: number): number { return Math.max(0, Math.min(100, ((v - 0.75) / 1.0) * 100)); }
function spdText(v: number): string { return `${Number(v).toFixed(2).replace(/\.?0+$/, "")}x`; }

export function voiceDockHtml(): string {
  const c = cfg(); const st = sstate(); const on = active();
  const spd = c?.speed ?? 1;
  const assistantTalking = st === "speaking" || st === "thinking";
  const activeSpeaker = assistantTalking ? "VectoCode" : "You";
  const leadIcon = assistantTalking ? miniBars() : icon(voice.micMuted ? "micOff" : "mic", 14, "vd-lead-ic");
  return `<div class="vd-head">
      <div class="vd-head-left">
        ${leadIcon}
        <span class="vd-spk" data-testid="voice-speaker-active">${activeSpeaker}</span>
        <span class="vd-timer mono" data-testid="voice-timer">${fmtTimer(on ? voice.elapsedSec : 0)}</span>
      </div>
      <div class="vd-head-right">
        <button class="vd-ic-btn ${voice.micMuted ? "muted" : "live"}" data-testid="voice-mute-mic" data-act="voice-mute-mic" aria-pressed="${voice.micMuted}" aria-label="${voice.micMuted ? "Unmute mic" : "Mute mic"}" title="${voice.micMuted ? "Unmute mic" : "Mute mic"}">${icon(voice.micMuted ? "micOff" : "mic", 15)}</button>
        <button class="vd-ic-btn ${voice.speakerOn ? "" : "muted"}" data-testid="voice-mute-agent" data-act="voice-mute" aria-pressed="${!voice.speakerOn}" aria-label="${voice.speakerOn ? "Mute VectoCode" : "Unmute VectoCode"}" title="${voice.speakerOn ? "Mute VectoCode" : "Unmute VectoCode"}">${icon(voice.speakerOn ? "speaker" : "speakerOff", 15)}</button>
        <span class="vd-speed-host">
          <button class="vd-spd-pill ${voice.speedPop ? "on" : ""}" data-testid="voice-speed-btn" data-act="voice-speed-pop" aria-expanded="${voice.speedPop}" aria-label="Voice speed" title="Voice speed">${icon("speed", 14)}${icon("chev", 11, "vd-caret")}</button>
          ${voice.speedPop ? `<div class="vd-speed-pop" data-testid="voice-speed-popover" role="dialog" aria-label="Voice speed">
            <div class="vsp-title">Voice speed</div>
            <div class="vsp-row">
              <div class="vsp-track" style="--pct:${spdPct(spd).toFixed(1)}%">
                <div class="vsp-dots" aria-hidden="true">${"<i></i>".repeat(5)}</div>
                <input type="range" min="0.75" max="1.75" step="0.05" value="${spd}" data-testid="voice-speed-slider" data-vcfg="speed" aria-label="Voice speed slider">
              </div>
              <span class="vsp-val" id="vd-spd-read">${spdText(spd)}</span>
            </div>
          </div>` : ""}
        </span>
        <button class="vd-chev-btn" data-testid="voice-collapse-toggle" data-act="voice-collapse" aria-expanded="${!voice.collapsed}" aria-label="${voice.collapsed ? "Expand voice tray" : "Collapse voice tray"}" title="${voice.collapsed ? "Expand" : "Collapse"}">${icon("chev", 14)}</button>
        <button class="btn-end" data-testid="voice-stop" data-act="voice-stop">&times; End</button>
      </div>
    </div>
    <div class="vd-body" ${voice.collapsed ? "hidden" : ""}>
      ${voice.setupNotice ? `<div class="vd-setup-note" role="status"><span>${esc(voice.setupNotice)}</span><button type="button" class="btn-sec btn-sm" data-act="voice-settings">Voice settings</button></div>` : ""}
      <div class="vd-action-status" data-testid="voice-action-status" style="margin-bottom:6px" ${voice.lastActionLabel ? "" : "hidden"}>${esc(voice.lastActionLabel)}</div>
      <div class="vd-feed" data-feed role="log" aria-live="polite"></div>
    </div>`;
}
function captionText(): string {
  if (voice.setupNotice && !voice.feed.length && !voice.interim) return voice.setupNotice;
  const last = voice.feed.slice(-2).map((m) => m.text).filter(Boolean).join(" ");
  return voice.interim ? (last ? `${last} ${voice.interim}` : voice.interim) : last;
}

function isOutsideOriginChat(): boolean {
  if (!(voice.open || active())) return false;
  if (state.view !== "chat" || state.rpExpanded) return true;
  return voice.originThreadId !== null && state.threadId !== voice.originThreadId;
}

function voiceBubbleHtml(): string {
  const st = sstate(); const on = active();
  const assistantTalking = st === "speaking" || st === "thinking";
  const activeSpeaker = assistantTalking ? "VectoCode" : "You";
  const cap = captionText() || "Listening. Ask anything.";
  return `${voice.bubbleExpanded ? `<div class="vb-caption-pop" data-testid="voice-bubble-caption" role="region" aria-label="Live captions">
      <div class="vb-cap-head"><span>${activeSpeaker}</span><button class="x-btn" data-act="voice-bubble-expand" aria-label="Hide captions">${icon("x", 12)}</button></div>
      <div class="vb-action-status" data-testid="voice-bubble-action-status" ${voice.lastActionLabel ? "" : "hidden"}>${esc(voice.lastActionLabel)}</div>
      <div class="vb-caption-text">${esc(cap)}</div>
    </div>` : ""}
    <div class="vb-pill">
      ${miniBars()}
      <button class="vb-origin" data-act="voice-return-origin" title="Return to ${esc(voice.originThreadTitle)}"><span class="ell">Live voice &middot; ${esc(voice.originThreadTitle)}</span></button>
      <span class="vb-timer mono" data-testid="voice-bubble-timer">${fmtTimer(on ? voice.elapsedSec : 0)}</span>
      <div class="vb-acts">
        <button class="vd-ic-btn ${voice.micMuted ? "muted" : "live"}" data-act="voice-mute-mic" aria-pressed="${voice.micMuted}" aria-label="${voice.micMuted ? "Unmute mic" : "Mute mic"}" title="${voice.micMuted ? "Unmute mic" : "Mute mic"}">${icon(voice.micMuted ? "micOff" : "mic", 14)}</button>
        <button class="vd-ic-btn ${voice.speakerOn ? "" : "muted"}" data-act="voice-mute" aria-pressed="${!voice.speakerOn}" aria-label="${voice.speakerOn ? "Mute VectoCode" : "Unmute VectoCode"}" title="${voice.speakerOn ? "Mute VectoCode" : "Unmute VectoCode"}">${icon(voice.speakerOn ? "speaker" : "speakerOff", 14)}</button>
        <button class="vd-ic-btn ${voice.bubbleExpanded ? "on" : ""}" data-act="voice-bubble-expand" aria-expanded="${voice.bubbleExpanded}" aria-label="Toggle live captions" title="Live captions">${icon("transcript", 14)}</button>
        <button class="btn-end" data-act="voice-stop" aria-label="End voice call">&times; End</button>
      </div>
    </div>`;
}

function paintFeed(): void {
  const txt = captionText() || "Listening. Ask anything.";
  const f = document.querySelector("#voice-dock [data-feed]");
  if (f) {
    f.innerHTML = `<div class="vd-caption ${voice.interim ? "live" : ""}">${esc(txt)}</div>`;
    f.scrollTop = f.scrollHeight;
  }
  const bc = document.querySelector("#voice-bubble .vb-caption-text");
  if (bc) bc.textContent = txt;
}
function paintState(): void {
  const d = dock();
  const st = sstate();
  const liveNow = active() || voice.open;
  if (d) {
    d.dataset.state = st; d.dataset.active = String(active());
    d.classList.toggle("collapsed", voice.collapsed);
    const spk = d.querySelector<HTMLElement>('[data-testid="voice-speaker-active"]');
    if (spk) spk.textContent = st === "speaking" || st === "thinking" ? "VectoCode" : "You";
  }
  document.querySelectorAll<HTMLElement>("[data-voice-live]").forEach((b) => { b.classList.toggle("live", liveNow); b.dataset.state = st; });
}
let vbDragSuppressClickUntil = 0;

function applyBubblePos(b: HTMLElement | null): void {
  if (!b) return;
  const pos = voice.bubblePos;
  if (!pos) {
    b.style.left = "";
    b.style.top = "";
    b.style.right = "";
    b.style.bottom = "";
    return;
  }
  const rect = b.getBoundingClientRect();
  const maxL = Math.max(8, window.innerWidth - (rect.width || 300) - 8);
  const maxT = Math.max(8, window.innerHeight - (rect.height || 52) - 8);
  const left = Math.max(8, Math.min(pos.left, maxL));
  const top = Math.max(8, Math.min(pos.top, maxT));
  b.style.left = `${Math.round(left)}px`;
  b.style.top = `${Math.round(top)}px`;
  b.style.right = "auto";
  b.style.bottom = "auto";
}

function wireBubbleDrag(): void {
  const b = document.getElementById("voice-bubble");
  if (!b || b.dataset.dragWired === "1") return;
  b.dataset.dragWired = "1";
  let drag: { sx: number; sy: number; ox: number; oy: number; moved: boolean } | null = null;
  b.addEventListener("pointerdown", (e) => {
    const pill = (e.target as HTMLElement).closest<HTMLElement>(".vb-pill");
    if (!pill || e.button !== 0) return;
    if ((e.target as HTMLElement).closest("button")) return;
    const rect = b.getBoundingClientRect();
    drag = { sx: e.clientX, sy: e.clientY, ox: rect.left, oy: rect.top, moved: false };
    try { pill.setPointerCapture(e.pointerId); } catch { /* optional */ }
  });
  b.addEventListener("pointermove", (e) => {
    if (!drag) return;
    const dx = e.clientX - drag.sx;
    const dy = e.clientY - drag.sy;
    if (!drag.moved && Math.hypot(dx, dy) < 5) return;
    drag.moved = true;
    b.classList.add("dragging");
    voice.bubblePos = { left: drag.ox + dx, top: drag.oy + dy };
    applyBubblePos(b);
  });
  const endDrag = () => {
    if (!drag) return;
    const moved = drag.moved;
    drag = null;
    b.classList.remove("dragging");
    if (moved) {
      vbDragSuppressClickUntil = Date.now() + 250;
      const rect = b.getBoundingClientRect();
      voice.bubblePos = { left: Math.round(rect.left), top: Math.round(rect.top) };
      lsSet("vc.vbPos", voice.bubblePos);
    }
  };
  b.addEventListener("pointerup", endDrag);
  b.addEventListener("pointercancel", endDrag);
  b.addEventListener("dblclick", (e) => {
    if ((e.target as HTMLElement).closest("button")) return;
    voice.bubblePos = null;
    lsSet("vc.vbPos", null);
    applyBubblePos(b);
  });
  window.addEventListener("resize", () => applyBubblePos(document.getElementById("voice-bubble")));
}

export function paint(): void {
  const d = dock();
  const b = document.getElementById("voice-bubble");
  const show = voice.open || active();
  const outside = isOutsideOriginChat();
  if (d) {
    const showDock = show && !outside;
    d.hidden = !showDock;
    d.classList.toggle("on", showDock);
    if (showDock) { d.innerHTML = voiceDockHtml(); paintFeed(); }
  }
  if (b) {
    const showBubble = show && outside;
    b.hidden = !showBubble;
    b.classList.toggle("on", showBubble);
    b.innerHTML = showBubble ? voiceBubbleHtml() : "";
    if (showBubble) {
      wireBubbleDrag();
      applyBubblePos(b);
    }
  }
  paintState();
}

export function openDock(): void {
  voice.open = true; voice.collapsed = false; voice.speedPop = false; voice.bubbleExpanded = false;
  voice.originThreadId = state.threadId;
  voice.originThreadTitle = activeThread()?.title || "Live chat";
  voice.feed = []; voice.interim = ""; voice.lastActionLabel = "";
  paint();
  if (!active() && !voice.busy) void startSession();
  else void refreshVoice().then(() => refreshSnapshot());
}
export function closeDock(): void {
  voice.open = false;
  voice.bubbleExpanded = false;
  if (!active()) {
    voice.originThreadId = null;
    voice.originThreadTitle = "Live chat";
  }
  paint();
}

// /voice on|off|speaker|speed|duplex keeps the dock in step with the engine
export async function afterVoiceCommand(args: string): Promise<void> {
  const sub = args.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  await refreshVoice();
  if (sub === "on" || sub === "") { openDock(); }
  else if (sub === "off") { if (cfg()?.enabled) await saveVoiceConfig({ enabled: false }); stopAudioInput(); stopSpeaking(); closeWs(); closeDock(); }
  else paint();
}

const CLOUD_KEY_META: Partial<Record<Provider, { label: string; envName: string; url: string }>> = {
  gemini_live: { label: "Google Gemini", envName: "GEMINI_API_KEY", url: "https://aistudio.google.com/apikey" },
  openai_realtime: { label: "OpenAI", envName: "OPENAI_API_KEY", url: "https://platform.openai.com/api-keys" },
  xai_realtime: { label: "xAI", envName: "XAI_API_KEY", url: "https://console.x.ai" },
};
let voiceKeyDraft = "";
let voiceKeyBusy = false;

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
  if (voiceCatalog && voiceCatalog.provider === c.provider && voiceCatalog.voices.length) {
    return voiceCatalog.voices;
  }
  return SPEAKERS[c.provider].map((id) => ({
    id,
    name: id,
    gender: "",
    languageCode: id.startsWith("es_") ? "es-ES" : "en-US",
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

  if (!q && c.speaker && !shown.some((v) => v.id === c.speaker)) {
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
export function voiceSettingsHtml(): string {
  const c = cfg();
  if (!c) return `<div class="hline-card"><div class="hrow"><div class="txt"><div class="t">Live voice</div><div class="s">Voice settings appear when the engine is running.</div></div></div></div>`;
  const missingKey = !c.keychainConfigured?.[c.provider];
  const cloudMeta = CLOUD_KEY_META[c.provider];
  const keyNoticeHtml = !missingKey
    ? ""
    : c.provider === "local_whisper_piper"
      ? `<div class="rev-note">Offline voice (Whisper + Piper) is not installed or running on this computer yet. Voice will automatically use your browser's built-in voice, or pick a cloud voice provider above.</div>`
      : cloudMeta
        ? `<div class="rev-note" data-testid="voice-key-setup">
            <div style="margin-bottom:8px;color:var(--text-2)">Paste your ${esc(cloudMeta.label)} key once to turn on live voice—it saves straight to your computer's encrypted keychain.</div>
            <div class="inline-key-bar" data-testid="voice-inline-key-bar">
              <input class="field mono" id="voice-inline-key" type="password" autocomplete="new-password" placeholder="Paste ${esc(cloudMeta.label)} API key here..." aria-label="${esc(cloudMeta.label)} API key" value="${esc(voiceKeyDraft)}">
              <button type="button" class="btn-cta btn-sm" data-act="voice-inline-key-save" data-env="${esc(cloudMeta.envName)}" data-testid="voice-inline-key-save" ${voiceKeyBusy ? "disabled" : ""}>${voiceKeyBusy ? "Saving..." : "Save &amp; Enable Voice"}</button>
              <button type="button" class="btn-sec btn-sm ext-key-link" data-act="voice-open-url" data-url="${esc(cloudMeta.url)}">Get key &rarr;</button>
            </div>
          </div>`
        : "";
  const { allVoices, regionalLanguages, shown, groupCount } = filteredVoiceOptions(c);
  const classicCount = allVoices.filter((v) => v.classic).length;
  const regionalCount = allVoices.length - classicCount;
  const hasRegionalGroups = c.provider === "gemini_live" && regionalLanguages.length > 0;
  const activeGroup = hasRegionalGroups && (voiceLangFilter === "classic" || voiceLangFilter === "all" || regionalLanguages.some((r) => r.code === voiceLangFilter))
    ? voiceLangFilter
    : "classic";
  const needsSearch = hasRegionalGroups && groupCount > 40;
  const voiceSub = c.provider === "gemini_live"
    ? (regionalCount > 0
        ? `Gemini 4 Live · ${classicCount} classic voices + ${regionalCount.toLocaleString()} regional API voices.`
        : `Gemini 4 Live · ${classicCount} classic HD voices.`)
    : `Choose from ${allVoices.length} available ${c.provider === "openai_realtime" ? "OpenAI" : c.provider === "xai_realtime" ? "xAI" : "offline"} voices.`;
  const groupOptsHtml = hasRegionalGroups
    ? `<option value="classic" ${activeGroup === "classic" ? "selected" : ""}>Classic Gemini Voices (${classicCount})</option>` +
      regionalLanguages
        .map((r) => `<option value="${esc(r.code)}" ${activeGroup === r.code ? "selected" : ""}>${esc(languageLabel(r.code))} (${r.count})</option>`)
        .join("") +
      `<option value="all" ${activeGroup === "all" ? "selected" : ""}>All API Voices (${allVoices.length.toLocaleString()})</option>`
    : "";
  const speakerOptsHtml = voiceSpeakerOptionsHtml(shown, c.speaker);
  return `<div class="hline-card" data-testid="voice-settings">
    <div class="hrow stack"><div class="txt"><div class="t">Voice provider</div><div class="s">Cloud providers give fast, natural two-way conversation using a key sealed in your keychain. The local option stays 100% on this computer.</div></div>
      <div class="vp-list" role="radiogroup" aria-label="Voice provider">${PROVIDERS.map(([id, label]) => `<button class="vp ${c.provider === id ? "on" : ""}" role="radio" aria-checked="${c.provider === id}" data-testid="voice-provider-${id}" data-act="voice-provider" data-v="${id}"><span>${esc(label)}</span><span class="badge ${c.keychainConfigured?.[id] ? "green" : "dim"}">${id === "local_whisper_piper" ? (c.keychainConfigured?.[id] ? "ready" : "not installed") : c.keychainConfigured?.[id] ? "key in keychain" : "no key yet"}</span></button>`).join("")}</div>
      ${keyNoticeHtml}</div>
    ${hasRegionalGroups
      ? `<div class="hrow stack"><div class="txt"><div class="t">Voice</div><div class="s">${esc(voiceSub)}</div></div><div class="ctl" style="flex-wrap:wrap;gap:8px"><select class="field" id="voice-lang-filter" data-testid="voice-lang-filter" data-vfilter="lang" aria-label="Voice group" style="min-width:205px">${groupOptsHtml}</select>${needsSearch ? `<input class="field" id="voice-search" placeholder="Filter voices (e.g. warm, male, Spanish)..." aria-label="Filter voices" value="${esc(voiceSearch)}" style="flex:1 1 200px;min-width:160px">` : ""}<select class="field" id="voice-speaker" data-testid="voice-speaker" data-vcfg="speaker" aria-label="Speaker" style="flex:2 1 280px;max-width:100%">${speakerOptsHtml}</select></div></div>`
      : `<div class="hrow"><div class="txt"><div class="t">Voice</div><div class="s">${esc(voiceSub)}</div></div><div class="ctl" style="min-width:260px"><select class="field" id="voice-speaker" data-testid="voice-speaker" data-vcfg="speaker" aria-label="Speaker" style="width:100%">${speakerOptsHtml}</select></div></div>`}
    <div class="hrow"><div class="txt"><div class="t">Speaking speed <span class="mono" id="voice-speed-val" style="color:var(--text-3);font-weight:400">${c.speed.toFixed(2)}x</span></div><div class="s">From 0.75x to 1.75x.</div></div><div class="ctl"><input type="range" min="0.75" max="1.75" step="0.05" value="${c.speed}" data-testid="voice-speed" data-vcfg="speed" aria-label="Speaking speed" style="width:180px;accent-color:var(--vecto)"></div></div>
    <div class="hrow"><div class="txt"><div class="t">Hands-free conversation</div><div class="s">Listen continuously and let you interrupt mid-sentence. Turn off to hold a button while speaking.</div></div><div class="ctl"><button class="switch" role="switch" aria-label="Hands-free duplex" aria-checked="${c.duplex}" data-testid="voice-duplex-setting" data-act="voice-duplex-setting"></button></div></div>
    <div class="hrow stack">
      <details class="adv-fold" ${c.provider === "local_whisper_piper" ? "open" : ""}>
        <summary>Advanced: offline voice server addresses</summary>
        <div style="display:flex;flex-direction:column;gap:8px;margin-top:8px">
          <div class="form-grid">
            <div><div class="s" style="margin-bottom:4px">Local Whisper address</div><input class="field mono" data-vcfg="localWhisperUrl" aria-label="Local Whisper address" value="${esc(c.localWhisperUrl)}" style="width:100%"></div>
            <div><div class="s" style="margin-bottom:4px">Local Piper address</div><input class="field mono" data-vcfg="localPiperUrl" aria-label="Local Piper address" value="${esc(c.localPiperUrl)}" style="width:100%"></div>
          </div>
          <div class="s">Only local addresses on this computer are allowed (127.0.0.1 or localhost).</div>
        </div>
      </details>
    </div>
    <div class="hrow"><div class="txt"><div class="t">Voice bar</div><div class="s">Open the live voice bar next to the chat box.</div></div><div class="ctl"><button class="btn-sec btn-sm" data-act="voice-open">Open voice</button></div></div></div>`;
}

export function initVoice(): void {
  on("voice", () => { paint(); document.dispatchEvent(new CustomEvent("vc-voice")); });
  on("vault", () => { void refreshVoice(); });
  on("nav", paint); on("thread", paint); on("rp", paint);
  acts["voice-open"] = () => openDock();
  acts["voice-close"] = () => closeDock();
  acts["voice-toggle"] = () => (voice.open || active() ? (active() ? void stopSession() : closeDock()) : openDock());
  acts["voice-bubble-expand"] = () => { voice.bubbleExpanded = !voice.bubbleExpanded; paint(); };
  acts["voice-return-origin"] = () => {
    if (Date.now() < vbDragSuppressClickUntil) return;
    state.view = "chat";
    state.rpExpanded = false;
    if (voice.originThreadId && state.threadId !== voice.originThreadId) void openThread(voice.originThreadId);
    else emit("nav", "rp");
  };
  acts["voice-start"] = () => void startSession();
  acts["voice-stop"] = () => void stopSession();
  acts["voice-barge"] = () => bargeIn();
  acts["voice-mute"] = () => { voice.speakerOn = !voice.speakerOn; setPcmAgentMuted(!voice.speakerOn); if (!voice.speakerOn) stopSpeaking(); paint(); };
  acts["voice-mute-mic"] = () => {
    voice.micMuted = !voice.micMuted;
    setPcmMicMuted(voice.micMuted);
    if (voice.micMuted) { stopRec(); setLevel(0); if (voice.pcmOn) wsSend({ type: "audio_commit" }); }
    else if (active() && ((cfg()?.duplex ?? true) || voice.hold)) { void startAudioInput(); }
    paint();
  };
  acts["voice-speed-pop"] = (_b, ev) => { ev.stopPropagation(); voice.speedPop = !voice.speedPop; paint(); };
  acts["voice-speed-set"] = async (b) => { const s = Number(b.dataset.v); if (await saveVoiceConfig({ speed: s })) { voice.speedPop = false; paint(); } };
  acts["voice-collapse"] = () => { voice.collapsed = !voice.collapsed; voice.speedPop = false; paint(); };
  acts["open-transcript"] = async (b) => {
    const sid = b.dataset.sessionId!;
    let card: VoiceTranscriptCard | null = transcriptCache.get(sid) ?? null;
    try {
      const r = await get<any>(`/api/voice/sessions/${encodeURIComponent(sid)}/transcript`);
      if (r?.transcriptCard) card = r.transcriptCard;
      else if (r?.sessionId) card = r;
    } catch { /* fallback to cache or message meta */ }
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
    if (voice.speedPop && !(e.target as HTMLElement).closest(".vd-speed-host")) { voice.speedPop = false; paint(); }
  });
  acts["voice-speed-cycle"] = async () => {
    const cur = cfg()?.speed ?? 1;
    const idx = SPEED_STEPS.findIndex((s) => Math.abs(s - cur) < 0.03);
    const next = SPEED_STEPS[(idx + 1) % SPEED_STEPS.length];
    if (await saveVoiceConfig({ speed: next })) paint();
  };
  acts["voice-duplex"] = async (b) => { const d = b.dataset.v === "1"; if (await saveVoiceConfig({ duplex: d })) { if (active()) { if (d && !voice.micMuted) await startAudioInput(); else stopAudioInput(); } paint(); } };
  acts["voice-duplex-setting"] = async (b) => { const d = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(d)); await saveVoiceConfig({ duplex: d }); };
  acts["voice-hold"] = () => { voice.hold = !voice.hold; if (voice.hold && !voice.micMuted) void startAudioInput(); else { if (voice.pcmOn) wsSend({ type: "audio_commit" }); stopAudioInput(); } paint(); };
  acts["voice-summary"] = async () => { if (!wsSend({ type: "speak_summary" })) { await refreshSnapshot(); speak(voice.snap?.spokenSummary ?? ""); } else if (voice.snap?.spokenSummary) push("coordinator", voice.snap.spokenSummary); };
  acts["voice-refresh"] = () => void refreshSnapshot();
  acts["voice-send"] = () => { const i = document.getElementById("voice-in") as HTMLInputElement | null; const t = i?.value.trim() ?? ""; if (!t) return; voice.draft = ""; if (i) i.value = ""; void dispatch(t); };
  acts["voice-open-work"] = () => { state.view = "chat"; state.rpTab = "work"; state.rpOpen = true; document.body.classList.remove("rp-closed"); emit("nav", "rp"); };
  acts["voice-open-thread"] = (b) => { void openThread(b.dataset.id!); };
  acts["voice-settings"] = () => { state.view = "settings"; state.settingsSection = "voice"; emit("nav"); };
  acts["voice-provider"] = async (b) => {
    const p = b.dataset.v as Provider;
    voiceKeyDraft = "";
    if (await saveVoiceConfig({ provider: p, speaker: SPEAKERS[p][0] })) emit("settings");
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
    if (!envName) return;
    if (!val) {
      toast("Paste your API key first.", true);
      inp?.focus();
      return;
    }
    voiceKeyBusy = true;
    emit("settings");
    try {
      await saveVoiceKeyDirect(envName, val);
      voiceKeyDraft = "";
      if (inp) inp.value = "";
      await refreshVoice();
      await refreshVoiceCatalog(cfg()?.provider, true);
      emit("vault");
      toast("Key saved to your keychain—live voice is ready.");
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Saving keys needs the engine, which is not running." : (e as Error).message, true);
    } finally {
      voiceKeyBusy = false;
      emit("settings");
    }
  };
  document.addEventListener("keydown", (e) => {
    const id = (e.target as HTMLElement)?.id;
    if (e.key === "Enter" && id === "voice-in") {
      e.preventDefault();
      (acts["voice-send"] as any)();
    } else if (e.key === "Enter" && id === "voice-inline-key") {
      e.preventDefault();
      const btn = document.querySelector<HTMLElement>('[data-testid="voice-inline-key-save"]');
      btn?.click();
    }
  });
  document.addEventListener("change", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.dataset?.vfilter === "lang") {
      voiceLangFilter = t.value || "classic";
      voiceSearch = "";
      emit("settings");
      return;
    }
    const k = t.dataset?.vcfg; if (!k) return;
    void saveVoiceConfig({ [k]: k === "speed" ? Number(t.value) : t.value });
  });
  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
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
        sel.innerHTML = voiceSpeakerOptionsHtml(shown, c.speaker);
      }
      return;
    }
    if (t.dataset?.vcfg === "speed") {
      const val = Number(t.value);
      const l = document.getElementById("voice-speed-val"); if (l) l.textContent = `${val.toFixed(2)}x`;
      const r = document.getElementById("vd-spd-read"); if (r) r.textContent = spdText(val);
      const tr = t.closest<HTMLElement>(".vsp-track"); if (tr) tr.style.setProperty("--pct", `${spdPct(val).toFixed(1)}%`);
    }
  });
  void get; void focusGuard; void loadWorktrees; void $; void isPcmCapturing; void BRIDGE_LABEL; void LABEL; void SPEED_STEPS;
}

