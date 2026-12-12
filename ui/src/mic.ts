import { toast } from "./state";
import { post } from "./api";
import { startPcmCapture, stopPcmCapture } from "./audio-pcm";

// Dictation (Speech-to-Text) into text fields.
// Tries browser SpeechRecognition first; in desktop WebView2 or when browser STT fails,
// records 16 kHz microphone audio and sends it to POST /api/voice/transcribe.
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

let active: { rec: Rec | null; mode: "speech" | "pcm"; btn: HTMLElement; field: HTMLTextAreaElement | HTMLInputElement; onTranscript?: (t: string) => void; chunks: Int16Array[] } | null = null;
let speechApiUnavailable = false;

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
  try {
    const wavBase64 = encodeWavFromPcm16(cur.chunks, 16000);
    const r = await post<{ text?: string }>("/api/voice/transcribe", { wavBase64 });
    const txt = (r?.text ?? "").trim();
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
    toast((e as Error).message || "Speech-to-text failed.", true);
  }
}

export function stopMic(): void {
  if (!active) return;
  const cur = active;
  active = null;
  if (cur.mode === "speech") {
    try { cur.rec?.stop(); } catch { /* already stopped */ }
    cur.btn.classList.remove("live");
    cur.btn.setAttribute("aria-pressed", "false");
  } else {
    void finishPcmDictation(cur);
  }
}

async function startPcmDictation(btn: HTMLElement, field: HTMLTextAreaElement | HTMLInputElement, onTranscript?: (t: string) => void): Promise<void> {
  const chunks: Int16Array[] = [];
  const recState: NonNullable<typeof active> = { rec: null, mode: "pcm", btn, field, onTranscript, chunks };
  const ok = await startPcmCapture({
    onFrame: (buf) => { chunks.push(new Int16Array(buf.slice(0))); },
    onLevel: () => {},
  });
  if (!ok) {
    toast("Could not access microphone. Allow microphone access in Windows Privacy settings, or press Win + H for Windows Voice Typing.", true);
    return;
  }
  active = recState;
  btn.classList.add("live");
  btn.setAttribute("aria-pressed", "true");
  field.focus();
  toast("Listening — speak now, then click the mic button again to convert to text.");
}

export function toggleMic(btn: HTMLElement, field: HTMLTextAreaElement | HTMLInputElement, onTranscript?: (t: string) => void): void {
  if (active && active.btn === btn) { stopMic(); return; }
  stopMic();
  const w = window as any;
  const Ctor = !speechApiUnavailable && (w.SpeechRecognition || w.webkitSpeechRecognition);
  if (!Ctor) {
    void startPcmDictation(btn, field, onTranscript);
    return;
  }
  const rec: Rec = new Ctor();
  rec.lang = localStorage.getItem("vc.lang") === "es" ? "es-ES" : "en-US";
  rec.interimResults = true;
  rec.continuous = true;
  const base = field.value ? field.value.replace(/\s*$/, " ") : "";
  let finalText = "";
  let gotResult = false;
  rec.onresult = (e: any) => {
    gotResult = true;
    let interim = "";
    for (let i = e.resultIndex; i < e.results.length; i++) {
      const r = e.results[i];
      if (r.isFinal) finalText += r[0].transcript; else interim += r[0].transcript;
    }
    field.value = base + finalText + interim;
    field.dispatchEvent(new Event("input", { bubbles: true }));
    onTranscript?.((finalText + interim).trim());
  };
  rec.onerror = (e: any) => {
    const code = String(e?.error ?? "");
    if (!gotResult && (code === "network" || code === "service-not-allowed" || code === "language-not-supported")) {
      speechApiUnavailable = true;
      if (active?.rec === rec) {
        active = null;
        btn.classList.remove("live");
        btn.setAttribute("aria-pressed", "false");
      }
      void startPcmDictation(btn, field, onTranscript);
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
    void startPcmDictation(btn, field, onTranscript);
    return;
  }
  active = { rec, mode: "speech", btn, field, onTranscript, chunks: [] };
  btn.classList.add("live");
  btn.setAttribute("aria-pressed", "true");
  field.focus();
}
