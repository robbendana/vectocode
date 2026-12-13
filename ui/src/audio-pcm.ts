import { micOn, micOff, micLevel } from "./mic-feedback";
// Web Audio API 16 kHz mono PCM16 mic capture & 24 kHz mono PCM16 speaker playback queue.
// Falls back cleanly when microphone hardware or AudioContext is unavailable.

export interface PcmCaptureOpts {
  field?: HTMLElement;
  onFrame: (buf: ArrayBuffer) => void;
  onLevel: (level: number) => void;
  onCommit?: () => void;
  onVoiceActivity?: () => void;
}

let captureEpoch = 0;
let capCtx: AudioContext | null = null;
let capStream: MediaStream | null = null;
let capSource: MediaStreamAudioSourceNode | null = null;
let capNode: ScriptProcessorNode | null = null;
let redirect: ((opts: PcmCaptureOpts) => void) | null = null;
let micMuted = false;
let inputField: HTMLElement | undefined;
let agentMuted = false;
let vadSpeaking = false;
let vadLastActive = 0;

let playCtx: AudioContext | null = null;
let nextPlayTime = 0;
const activeSources = new Set<AudioBufferSourceNode>();
let capBuf: number[] = [];

function resampleChunk16k(chunk: number[], chunkSamples: number, ratio: number): Int16Array {
  const out = new Int16Array(chunkSamples);
  for (let i = 0; i < chunkSamples; i++) {
    const a = Math.floor(i * ratio);
    const b = Math.max(a + 1, Math.floor((i + 1) * ratio));
    let sum = 0;
    let count = 0;
    for (let j = a; j < b && j < chunk.length; j++) { sum += chunk[j]; count++; }
    const s = Math.max(-1, Math.min(1, count ? sum / count : 0));
    out[i] = s < 0 ? s * 0x8000 : s * 0x7fff;
  }
  return out;
}

export async function startPcmCapture(opts: PcmCaptureOpts): Promise<boolean> {
  stopPcmCapture();
  if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia) return false;
  const Ctor = window.AudioContext || (window as any).webkitAudioContext;
  if (!Ctor) return false;
  const epoch = captureEpoch;
  try {
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    // Permission can resolve after End or after another capture has started.
    if (epoch !== captureEpoch) {
      stream.getTracks().forEach((track) => track.stop());
      return false;
    }
    capStream = stream;
    try { capCtx = new Ctor({ sampleRate: 16000 }); } catch { capCtx = new Ctor(); }
    if (capCtx.state === "suspended") await capCtx.resume();
    if (epoch !== captureEpoch) return false;
    capSource = capCtx.createMediaStreamSource(stream);
    capNode = capCtx.createScriptProcessor(2048, 1, 1);
    redirect = (next) => { capBuf = []; vadSpeaking = false; vadLastActive = 0; opts = next; };
    const muteGain = capCtx.createGain();
    muteGain.gain.value = 0;
    const ratio = (capCtx?.sampleRate ?? 16000) / 16000;
    const chunkSamples = 1600;
    const need = Math.max(chunkSamples, Math.round(chunkSamples * ratio));
    capNode.onaudioprocess = (ev) => {
      if (epoch !== captureEpoch) return;
      if (micMuted) { capBuf = []; opts.onLevel(0); return; }
      const samples = ev.inputBuffer.getChannelData(0);
      for (let i = 0; i < samples.length; i++) capBuf.push(samples[i]);
      const now = performance.now();
      while (capBuf.length >= need) {
        const chunk = capBuf.splice(0, need);
        let sumSq = 0;
        for (let i = 0; i < chunk.length; i++) sumSq += chunk[i] * chunk[i];
        const rms = Math.sqrt(sumSq / Math.max(1, chunk.length));
        micLevel("pcm", Math.min(1, rms * 6));
        opts.onLevel(Math.min(1, rms * 6));
        if (rms > 0.015) {
          if (!vadSpeaking) opts.onVoiceActivity?.();
          vadSpeaking = true;
          vadLastActive = now;
        }
        const pcm16 = resampleChunk16k(chunk, chunkSamples, ratio);
        opts.onFrame(pcm16.buffer as ArrayBuffer);
        if (vadSpeaking && now - vadLastActive > 800) {
          vadSpeaking = false;
          opts.onCommit?.();
        }
      }
    };
    capSource.connect(capNode);
    capNode.connect(muteGain);
    muteGain.connect(capCtx.destination);
    inputField = opts.field;
    if (!micMuted) micOn("pcm", inputField);
    return true;
  } catch {
    if (epoch === captureEpoch) stopPcmCapture();
    return false;
  }
}

export function stopPcmCapture(): void {
  ++captureEpoch;
  redirect = null;
  vadSpeaking = false;
  capBuf = [];
  try { capNode?.disconnect(); } catch { /* none */ }
  try { capSource?.disconnect(); } catch { /* none */ }
  try { capStream?.getTracks().forEach((t) => t.stop()); } catch { /* none */ }
  try { void capCtx?.close(); } catch { /* none */ }
  micOff("pcm");
  inputField = undefined;
  capNode = null; capSource = null; capStream = null; capCtx = null;
}

export function setPcmMicMuted(muted: boolean): void {
  micMuted = muted;
  if (muted) { vadSpeaking = false; micOff("pcm"); }
  else if (isPcmCapturing()) micOn("pcm", inputField);
}

export function isPcmCapturing(): boolean {
  return !!capStream && !!capNode;
}

// Transfer the existing stream to a local-only recording, with no overlap,
// sample carryover or second permission request. Resuming starts a fresh input.
export function redirectPcmCapture(next: PcmCaptureOpts): boolean {
  if (!isPcmCapturing() || !redirect) return false;
  redirect(next);
  inputField = next.field;
  if (!micMuted) micOn("pcm", inputField);
  return true;
}

function decodeBase64(b64: string): ArrayBuffer {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes.buffer;
}

export function playPcm24k(data: ArrayBuffer | string, sampleRate = 24000, speed = 1): void {
  if (agentMuted) return;
  const buf = typeof data === "string" ? decodeBase64(data) : data;
  if (buf.byteLength < 2) return;
  const Ctor = typeof window !== "undefined" ? (window.AudioContext || (window as any).webkitAudioContext) : null;
  if (!Ctor) return;
  try {
    if (!playCtx || playCtx.state === "closed") {
      try { playCtx = new Ctor({ sampleRate }); } catch { playCtx = new Ctor(); }
      nextPlayTime = 0;
    }
    if (playCtx.state === "suspended") void playCtx.resume();
    const n = Math.floor(buf.byteLength / 2);
    const view = new DataView(buf);
    const ab = playCtx.createBuffer(1, n, sampleRate);
    const ch = ab.getChannelData(0);
    for (let i = 0; i < n; i++) ch[i] = view.getInt16(i * 2, true) / 32768;
    const rate = Math.max(0.75, Math.min(1.75, Number.isFinite(speed) ? speed : 1));
    const src = playCtx.createBufferSource();
    src.buffer = ab;
    src.playbackRate.value = rate;
    src.connect(playCtx.destination);
    const at = Math.max(playCtx.currentTime + 0.02, nextPlayTime);
    src.start(at);
    nextPlayTime = at + ab.duration / rate;
    activeSources.add(src);
    src.onended = () => activeSources.delete(src);
  } catch { /* audio playback optional in headless environments */ }
}

export function flushPcmPlayback(): void {
  for (const s of activeSources) {
    try { s.stop(); } catch { /* already stopped */ }
    try { s.disconnect(); } catch { /* none */ }
  }
  activeSources.clear();
  nextPlayTime = 0;
}

export function setPcmAgentMuted(muted: boolean): void {
  agentMuted = muted;
  if (muted) flushPcmPlayback();
}
