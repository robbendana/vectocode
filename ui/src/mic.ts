import { state, toast } from "./state";
import { post } from "./api";
import { setPcmMicMuted, startPcmCapture, stopPcmCapture } from "./audio-pcm";
import type { VoiceConfig } from "./voice";

// All PCM dictation is local. Browser recognition is a separate opt-in since
// WebView2 speech recognition may route audio to an online service.
type Rec = {
  start(): void;
  stop(): void;
  lang: string;
  interimResults: boolean;
  continuous: boolean;
  onresult: ((e: any) => void) | null;
  onend: (() => void) | null;
  onerror: ((e: any) => void) | null;
};

let active: { rec: Rec | null; mode: "speech" | "pcm"; btn: HTMLElement; field: HTMLTextAreaElement | HTMLInputElement; onTranscript?: (t: string) => void; isCurrent?: () => boolean; chunks: Int16Array[]; source?: "local" | "whisper"; waiting?: boolean } | null = null;
let speechApiUnavailable = false;
let config: () => VoiceConfig | null = () => null;
let busy: () => boolean = () => false;
let generation = 0;

export function initDictation(getConfig: typeof config, unavailable: () => boolean): void {
  config = getConfig;
  busy = unavailable;
  window.addEventListener("pagehide", () => stopMic(true));
}

export function isDictating(button?: HTMLElement): boolean { return !!active && (!button || active.btn === button); }
let transcribing: { btn: HTMLElement } | undefined;
export function isTranscribing(button?: HTMLElement): boolean {
  return !!transcribing && (!button || transcribing.btn === button);
}

function clearTranscription(): void {
  transcribing?.btn.removeAttribute("aria-busy");
  transcribing = undefined;
}

export function micSupported(): boolean {
  const w = window as any;
  return !speechApiUnavailable && !!(w.SpeechRecognition || w.webkitSpeechRecognition);
}

function encodeWavFromPcm16(chunks: Int16Array[], sampleRate = 16000): string {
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

export async function localTranscript(chunks: Int16Array[], source: "whisper" | "local"): Promise<string> {
  const result = await post<{text?:string}>("/api/voice/transcribe?engine=" + source, {
    wavBase64: encodeWavFromPcm16(chunks), localOnly: true, builtIn: source === "whisper",
  });
  return result.text?.trim() ?? "";
}

async function finishPcmDictation(cur: NonNullable<typeof active>): Promise<void> {
  stopPcmCapture();
  cur.btn.classList.remove("live");
  cur.btn.setAttribute("aria-pressed", "false");
  const total = cur.chunks.reduce((s, c) => s + c.length, 0);
  if (total < 3200) {
    toast("Recording was too short. Speak after clicking the mic, then click again to stop.", true);
    return;
  }
  toast("Transcribing your speech...");
  transcribing = cur;
  cur.btn.setAttribute("aria-busy", "true");
  const token = generation;
  const initial = cur.field.value;
  try {
    const txt = await localTranscript(cur.chunks, cur.source!);
    if (generation !== token || cur.isCurrent?.() === false || !cur.field.isConnected || cur.field.value !== initial) return;
    if (!txt) {
      toast("No speech was detected in that recording.", true);
      return;
    }
    const base = cur.field.value ? cur.field.value.replace(/\s*$/, " ") : "";
    cur.field.value = base + txt;
    cur.field.dispatchEvent(new Event("input", { bubbles: true }));
    cur.onTranscript?.(txt);
    cur.field.focus();
  } catch (e) {
    if (generation === token && cur.isCurrent?.() !== false) toast((e as Error).message || "Local transcription failed.", true);
  } finally {
    if (transcribing === cur) clearTranscription();
  }
}

export function stopMic(discard = false): void {
  if (discard) {
    ++generation;
    clearTranscription();
  }
  if (!active) return;
  const cur = active;
  active = null;
  if ((discard || cur.waiting) && cur.mode === "pcm") {
    stopPcmCapture();
    cur.btn.classList.remove("live");
    cur.btn.setAttribute("aria-pressed", "false");
    return;
  }
  if (cur.mode === "speech") {
    if (discard && cur.rec) { cur.rec.onresult = null; cur.rec.onerror = null; }
    try { cur.rec?.stop(); } catch { /* already stopped */ }
    cur.btn.classList.remove("live");
    cur.btn.setAttribute("aria-pressed", "false");
  } else {
    void finishPcmDictation(cur);
  }
}

async function startPcmDictation(btn: HTMLElement, field: HTMLTextAreaElement | HTMLInputElement, onTranscript?: (t: string) => void, isCurrent?: () => boolean): Promise<void> {
  const cfg = config();
  if (!cfg || cfg.localWhisperReady === false) {
    toast("Set up local transcription in Settings → Voice. The microphone stayed off.", true);
    return;
  }
  const source = cfg.localVoiceSource === "built_in" ? "whisper" : "local";
  const chunks: Int16Array[] = [];
  const recState: NonNullable<typeof active> = { rec: null, mode: "pcm", btn, field, onTranscript, isCurrent, chunks, source, waiting: true };
  active = recState;
  setPcmMicMuted(false);
  const ok = await startPcmCapture({
    onFrame: (buf) => { chunks.push(new Int16Array(buf.slice(0))); },
    onLevel: () => {},
  });
  if (active !== recState) return;
  if (isCurrent?.() === false || !btn.isConnected || busy()) { stopMic(true); return; }
  if (!ok) {
    active = null;
    toast("Could not access microphone. Allow microphone access in Windows Privacy settings, or press Win + H for Windows Voice Typing.", true);
    return;
  }
  recState.waiting = false;
  btn.classList.add("live");
  btn.setAttribute("aria-pressed", "true");
  field.focus();
  toast("Listening — speak now, then click the mic button again to convert to text.");
}

export function toggleMic(btn: HTMLElement, field: HTMLTextAreaElement | HTMLInputElement, onTranscript?: (t: string) => void, isCurrent?: () => boolean, forceLocal = false): void {
  if (active && active.btn === btn) { stopMic(); return; }
  stopMic(true);
  if (state.demo || !state.live) { toast("Dictation needs the local engine. The microphone stayed off."); return; }
  if (busy()) { toast("Finish voice or the device test before dictating."); return; }
  const cfg = config();
  const w = window as any;
  const Ctor = !forceLocal && cfg?.localOnlyDictation === false && cfg.provider !== "local_whisper_piper" && !speechApiUnavailable &&
    (w.SpeechRecognition || w.webkitSpeechRecognition);
  if (!Ctor) {
    void startPcmDictation(btn, field, onTranscript, isCurrent);
    return;
  }
  const rec: Rec = new Ctor();
  rec.lang = localStorage.getItem("vc.lang") === "es" ? "es-ES" : "en-US";
  rec.interimResults = true;
  rec.continuous = true;
  const base = field.value ? field.value.replace(/\s*$/, " ") : "";
  let lastWritten = field.value;
  let finalText = "";
  let gotResult = false;
  rec.onresult = (e: any) => {
    if (active?.rec !== rec || isCurrent?.() === false) return;
    if (field.value !== lastWritten) {
      stopMic(true);
      toast("Dictation stopped to keep your edit.");
      return;
    }
    gotResult = true;
    let interim = "";
    for (let i = e.resultIndex; i < e.results.length; i++) {
      const r = e.results[i];
      if (r.isFinal) finalText += r[0].transcript; else interim += r[0].transcript;
    }
    field.value = lastWritten = base + finalText + interim;
    field.dispatchEvent(new Event("input", { bubbles: true }));
    if (finalText && !interim) onTranscript?.(finalText.trim());
  };
  rec.onerror = (e: any) => {
    if (active?.rec !== rec || isCurrent?.() === false) return;
    const code = String(e?.error ?? "");
    if (!gotResult && (code === "network" || code === "service-not-allowed" || code === "language-not-supported")) {
      speechApiUnavailable = true;
      if (active?.rec === rec) {
        active = null;
        btn.classList.remove("live");
        btn.setAttribute("aria-pressed", "false");
      }
      void startPcmDictation(btn, field, onTranscript, isCurrent);
      return;
    }
    if (code === "not-allowed" || code === "audio-capture") {
      toast("Microphone access was blocked. Allow microphone permission in Windows settings.", true);
    } else if (code && code !== "aborted" && code !== "no-speech") {
      toast(`Dictation error (${code}).`, true);
    }
    stopMic();
  };
  rec.onend = () => {
    if (active?.rec === rec) {
      active = null;
      btn.classList.remove("live");
      btn.setAttribute("aria-pressed", "false");
    }
  };
  try { rec.start(); } catch {
    speechApiUnavailable = true;
    void startPcmDictation(btn, field, onTranscript, isCurrent);
    return;
  }
  active = { rec, mode: "speech", btn, field, onTranscript, isCurrent, chunks: [] };
  btn.classList.add("live");
  btn.setAttribute("aria-pressed", "true");
  field.focus();
}
