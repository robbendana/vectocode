import { audioArbiter, type CapturePipeline } from "./audio-arbiter";
import { micOn, micOff, micLevel } from "./mic-feedback";
// Web Audio API 16 kHz mono PCM16 mic capture (AudioWorkletNode with graceful
// ScriptProcessorNode fallback) & 24 kHz mono PCM16 speaker playback queue
// routed through the singleton AudioArbitrator.

export interface PcmCaptureOpts {
  field?: HTMLElement;
  onFrame: (buf: ArrayBuffer) => void;
  onLevel: (level: number) => void;
  onCommit?: () => void;
  onVoiceActivity?: () => void;
}

let captureEpoch = 0;
let capturePipeline: CapturePipeline | null = null;
let redirectHandler: ((opts: PcmCaptureOpts) => void) | null = null;
let micMuted = false;
let inputField: HTMLElement | undefined;
let agentMuted = false;
let vadSpeaking = false;
let vadLastActive = 0;

let nextPlayTime = 0;
let pcmPlaybackEndMs = 0;
const activeSources = new Set<AudioBufferSourceNode>();
let capBuf: number[] = [];

function resampleChunk16k(chunk: number[], chunkSamples: number, ratio: number): Int16Array {
  const out = new Int16Array(chunkSamples);
  for (let i = 0; i < chunkSamples; i++) {
    const a = Math.floor(i * ratio);
    const b = Math.max(a + 1, Math.floor((i + 1) * ratio));
    let sum = 0;
    let count = 0;
    for (let j = a; j < b && j < chunk.length; j++) {
      sum += chunk[j];
      count++;
    }
    const s = Math.max(-1, Math.min(1, count ? sum / count : 0));
    out[i] = s < 0 ? s * 0x8000 : s * 0x7fff;
  }
  return out;
}

export async function startPcmCapture(opts: PcmCaptureOpts): Promise<boolean> {
  stopPcmCapture();
  if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia) return false;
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
    let currentOpts = opts;
    let sampleRate = 16000;
    const chunkSamples = 1600;
    const processSamples = (samples: Float32Array) => {
      if (epoch !== captureEpoch) return;
      if (micMuted) {
        capBuf = [];
        currentOpts.onLevel(0);
        return;
      }
      const ratio = sampleRate / 16000;
      const need = Math.max(chunkSamples, Math.round(chunkSamples * ratio));
      for (let i = 0; i < samples.length; i++) capBuf.push(samples[i]);
      const now = performance.now();
      while (capBuf.length >= need) {
        const chunk = capBuf.splice(0, need);
        let sumSq = 0;
        for (let i = 0; i < chunk.length; i++) sumSq += chunk[i] * chunk[i];
        const rms = Math.sqrt(sumSq / Math.max(1, chunk.length));
        micLevel("pcm", Math.min(1, rms * 6));
        currentOpts.onLevel(Math.min(1, rms * 6));
        if (rms > 0.015) {
          if (!vadSpeaking) currentOpts.onVoiceActivity?.();
          vadSpeaking = true;
          vadLastActive = now;
        }
        const pcm16 = resampleChunk16k(chunk, chunkSamples, ratio);
        currentOpts.onFrame(pcm16.buffer as ArrayBuffer);
        if (vadSpeaking && now - vadLastActive > 800) {
          vadSpeaking = false;
          currentOpts.onCommit?.();
        }
      }
    };
    const pipeline = await audioArbiter.createCapturePipeline(
      stream,
      processSamples,
      () => epoch !== captureEpoch,
    );
    if (!pipeline || epoch !== captureEpoch) {
      pipeline?.stop();
      return false;
    }
    sampleRate = pipeline.sampleRate;
    capturePipeline = pipeline;
    redirectHandler = (next) => {
      capBuf = [];
      vadSpeaking = false;
      vadLastActive = 0;
      currentOpts = next;
    };
    inputField = opts.field;
    if (!micMuted) micOn("pcm", inputField);
    return true;
  } catch (err) {
    console.warn("[audio-pcm] failed to start PCM capture:", err);
    if (epoch === captureEpoch) stopPcmCapture();
    return false;
  }
}

export function stopPcmCapture(): void {
  ++captureEpoch;
  redirectHandler = null;
  vadSpeaking = false;
  capBuf = [];
  const pipe = capturePipeline;
  capturePipeline = null;
  pipe?.stop();
  micOff("pcm");
  inputField = undefined;
}

export function setPcmMicMuted(muted: boolean): void {
  micMuted = muted;
  if (muted) {
    vadSpeaking = false;
    micOff("pcm");
  } else if (isPcmCapturing()) {
    micOn("pcm", inputField);
  }
}

export function isPcmCapturing(): boolean {
  return !!capturePipeline;
}

// Transfer the existing stream to a local-only recording, with no overlap,
// sample carryover or second permission request. Resuming starts a fresh input.
export function redirectPcmCapture(next: PcmCaptureOpts): boolean {
  if (!isPcmCapturing() || !redirectHandler) return false;
  redirectHandler(next);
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
  const playCtx = audioArbiter.getPlaybackContext({ sampleRate });
  if (!playCtx) return;
  try {
    if (playCtx.state === "suspended") {
      void playCtx.resume().catch((err) => console.warn("[audio-pcm] resume playback context:", err));
    }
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
    const remainMs = Math.max(0, (nextPlayTime - playCtx.currentTime) * 1000);
    pcmPlaybackEndMs = Math.max(pcmPlaybackEndMs, Date.now() + remainMs);
    activeSources.add(src);
    audioArbiter.trackSource(src);
    src.onended = () => {
      activeSources.delete(src);
      audioArbiter.untrackSource(src);
      if (activeSources.size === 0) pcmPlaybackEndMs = Math.max(pcmPlaybackEndMs, Date.now());
    };
  } catch (err) {
    console.warn("[audio-pcm] PCM playback skipped:", err);
  }
}

export function isPcmPlaying(): boolean {
  return activeSources.size > 0;
}

export function lastPcmPlaybackEndMs(): number {
  return pcmPlaybackEndMs;
}

export function flushPcmPlayback(): void {
  const hadAudio = activeSources.size > 0;
  for (const s of activeSources) {
    audioArbiter.untrackSource(s);
    try {
      s.stop();
    } catch (err) {
      console.warn("[audio-pcm] stop source during flush:", err);
    }
    try {
      s.disconnect();
    } catch (err) {
      console.warn("[audio-pcm] disconnect source during flush:", err);
    }
  }
  activeSources.clear();
  nextPlayTime = 0;
  if (hadAudio) pcmPlaybackEndMs = Date.now();
}

export function setPcmAgentMuted(muted: boolean): void {
  agentMuted = muted;
  if (muted) flushPcmPlayback();
}
