// Single-owner audio arbitrator enforcing strict priority leases across
// Live Voice PCM playback, barge-in, Read Aloud (duet), voice previews, and mic chimes.
// Owns ONE persistent shared playback AudioContext (Bluetooth A2DP safe) and
// ONE AudioWorklet-first capture pipeline (with ScriptProcessorNode fallback).

export type AudioRole =
  | "realtime_call"
  | "user_barge_in"
  | "duet_read_aloud"
  | "preview"
  | "chime";

const ROLE_PRIORITY: Record<AudioRole, number> = {
  realtime_call: 50,
  user_barge_in: 40,
  duet_read_aloud: 30,
  preview: 20,
  chime: 10,
};

export interface AudioLease {
  readonly role: AudioRole;
  readonly id: number;
  isActive(): boolean;
  release(): void;
}

export interface WakeLeadIn {
  endTime: number;
  stop: () => void;
}

export interface CapturePipeline {
  readonly sampleRate: number;
  readonly usesWorklet: boolean;
  redirect(onSamples: (samples: Float32Array) => void): void;
  stop(): void;
}

interface ActiveLeaseRecord {
  id: number;
  role: AudioRole;
  priority: number;
  onRevoke?: () => void;
}

const WORKLET_NAME = "vc-pcm-capture";
const WORKLET_SOURCE = `
class VcPcmCaptureProcessor extends AudioWorkletProcessor {
  process(inputs) {
    const input = inputs[0];
    if (input && input[0] && input[0].length) {
      const copy = new Float32Array(input[0].length);
      copy.set(input[0]);
      this.port.postMessage(copy, [copy.buffer]);
    }
    return true;
  }
}
registerProcessor("${WORKLET_NAME}", VcPcmCaptureProcessor);
`;

function audioContextCtor(): (typeof AudioContext) | null {
  if (typeof window === "undefined") return null;
  return window.AudioContext || (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext || null;
}

function logAudioWarn(scope: string, err: unknown): void {
  if (typeof console !== "undefined" && typeof console.warn === "function") {
    console.warn(`[audio-arbiter] ${scope}:`, err);
  }
}

class AudioArbitrator {
  private leaseSeq = 0;
  private activeLease: ActiveLeaseRecord | null = null;
  private sharedPlaybackCtx: AudioContext | null = null;
  private sharedPlaybackCtor: unknown = null;
  private trackedSources = new Set<AudioBufferSourceNode>();
  private trackedMedia = new Set<HTMLAudioElement>();
  private pagehideWired = false;

  private ensurePagehideCleanup(): void {
    if (this.pagehideWired || typeof window === "undefined") return;
    this.pagehideWired = true;
    window.addEventListener("pagehide", () => {
      this.shutdown();
    });
  }

  activeRole(): AudioRole | null {
    return this.activeLease?.role ?? null;
  }

  acquire(role: AudioRole, onRevoke?: () => void): AudioLease | null {
    this.ensurePagehideCleanup();
    const prio = ROLE_PRIORITY[role];
    if (this.activeLease && this.activeLease.priority > prio) {
      return null;
    }
    const prev = this.activeLease;
    this.activeLease = null;
    if (prev?.onRevoke) {
      try {
        prev.onRevoke();
      } catch (err) {
        logAudioWarn("lease revoke callback", err);
      }
    }
    if (role !== "chime") {
      this.stopAllPlayback();
    }
    const id = ++this.leaseSeq;
    const rec: ActiveLeaseRecord = { id, role, priority: prio, onRevoke };
    this.activeLease = rec;
    return {
      role,
      id,
      isActive: () => this.activeLease?.id === id,
      release: () => {
        if (this.activeLease?.id === id) {
          this.activeLease = null;
        }
      },
    };
  }

  getPlaybackContext(opts?: { sampleRate?: number; requireDecode?: boolean }): AudioContext | null {
    this.ensurePagehideCleanup();
    const Ctor = audioContextCtor();
    if (!Ctor) return null;
    if (opts?.requireDecode && typeof Ctor.prototype?.decodeAudioData !== "function") {
      return null;
    }
    if (
      !this.sharedPlaybackCtx ||
      this.sharedPlaybackCtx.state === "closed" ||
      this.sharedPlaybackCtor !== Ctor
    ) {
      try {
        this.sharedPlaybackCtx = opts?.sampleRate
          ? new Ctor({ sampleRate: opts.sampleRate })
          : new Ctor();
      } catch {
        try {
          this.sharedPlaybackCtx = new Ctor();
        } catch (err) {
          logAudioWarn("create playback AudioContext", err);
          return null;
        }
      }
      this.sharedPlaybackCtor = Ctor;
    }
    return this.sharedPlaybackCtx;
  }

  /**
   * Synchronously acquires and unlocks the shared playback AudioContext inside a user gesture
   * so multi-second network or synthesis latency never hits WebView2's autoplay gesture expiry.
   */
  ensurePlaybackContext(opts?: { sampleRate?: number; requireDecode?: boolean }): AudioContext | null {
    const ctx = this.getPlaybackContext(opts);
    if (ctx && ctx.state === "suspended") {
      void Promise.resolve(ctx.resume()).catch((err) => logAudioWarn("resume playback AudioContext", err));
    }
    return ctx;
  }

  playWakeLeadIn(ctx: AudioContext, durationSec = 0.12): WakeLeadIn {
    if (typeof ctx.createBuffer !== "function" || typeof ctx.createBufferSource !== "function") {
      return { endTime: 0, stop: () => {} };
    }
    try {
      const sr = ctx.sampleRate || 24000;
      const frames = Math.max(1, Math.round(sr * durationSec));
      const silent = ctx.createBuffer(1, frames, sr);
      const src = ctx.createBufferSource();
      src.buffer = silent;
      src.connect(ctx.destination);
      const startAt = ctx.currentTime + 0.015;
      src.start(startAt);
      const cleanup = () => {
        try {
          src.disconnect();
        } catch (err) {
          logAudioWarn("disconnect wake lead-in", err);
        }
      };
      src.onended = cleanup;
      return {
        endTime: startAt + durationSec,
        stop: () => {
          try {
            src.stop();
          } catch (err) {
            logAudioWarn("stop wake lead-in", err);
          }
          cleanup();
        },
      };
    } catch (err) {
      logAudioWarn("schedule Bluetooth wake lead-in", err);
      return { endTime: 0, stop: () => {} };
    }
  }

  trackSource(node: AudioBufferSourceNode): void {
    this.trackedSources.add(node);
  }

  untrackSource(node: AudioBufferSourceNode): void {
    this.trackedSources.delete(node);
  }

  trackMedia(el: HTMLAudioElement): void {
    this.trackedMedia.add(el);
  }

  untrackMedia(el: HTMLAudioElement): void {
    this.trackedMedia.delete(el);
  }

  cancelSpeechSynthesis(): void {
    if (typeof window === "undefined" || !window.speechSynthesis) return;
    try {
      window.speechSynthesis.cancel();
    } catch (err) {
      logAudioWarn("cancel speechSynthesis", err);
    }
  }

  stopAllPlayback(): void {
    this.cancelSpeechSynthesis();
    for (const node of [...this.trackedSources]) {
      this.trackedSources.delete(node);
      try {
        node.stop();
      } catch (err) {
        logAudioWarn("stop tracked AudioBufferSourceNode", err);
      }
      try {
        node.disconnect();
      } catch (err) {
        logAudioWarn("disconnect tracked AudioBufferSourceNode", err);
      }
    }
    for (const el of [...this.trackedMedia]) {
      this.trackedMedia.delete(el);
      try {
        el.onended = el.onerror = null;
        el.pause();
      } catch (err) {
        logAudioWarn("pause tracked HTMLAudioElement", err);
      }
    }
  }

  interruptPlayback(): void {
    if (this.activeLease && this.activeLease.priority < ROLE_PRIORITY.user_barge_in) {
      const prev = this.activeLease;
      this.activeLease = null;
      if (prev.onRevoke) {
        try {
          prev.onRevoke();
        } catch (err) {
          logAudioWarn("barge-in revoke callback", err);
        }
      }
    }
    this.stopAllPlayback();
  }

  async createCapturePipeline(
    stream: MediaStream,
    initialHandler: (samples: Float32Array) => void,
    isStale: () => boolean,
  ): Promise<CapturePipeline | null> {
    const Ctor = audioContextCtor();
    if (!Ctor) return null;
    let ctx: AudioContext;
    try {
      ctx = new Ctor({ sampleRate: 16000 });
    } catch {
      ctx = new Ctor();
    }
    try {
      if (ctx.state === "suspended") await ctx.resume();
      if (isStale()) {
        void Promise.resolve(ctx.close()).catch((err) => logAudioWarn("close stale capture context", err));
        return null;
      }
      const source = ctx.createMediaStreamSource(stream);
      const muteGain = ctx.createGain();
      muteGain.gain.value = 0;
      let handler = initialHandler;
      let workletNode: AudioWorkletNode | null = null;
      let scriptNode: ScriptProcessorNode | null = null;
      let blobUrl: string | null = null;

      // Prefer modern off-main-thread AudioWorkletNode; gracefully fall back
      // to ScriptProcessorNode when AudioWorklet is unavailable (e.g. test doubles).
      const canWorklet =
        typeof AudioWorkletNode !== "undefined" &&
        !!ctx.audioWorklet &&
        typeof ctx.audioWorklet.addModule === "function" &&
        typeof Blob !== "undefined" &&
        typeof URL !== "undefined" &&
        typeof URL.createObjectURL === "function";

      if (canWorklet) {
        try {
          blobUrl = URL.createObjectURL(new Blob([WORKLET_SOURCE], { type: "application/javascript" }));
          await ctx.audioWorklet.addModule(blobUrl);
          if (isStale()) {
            URL.revokeObjectURL(blobUrl);
            void Promise.resolve(ctx.close()).catch((err) => logAudioWarn("close canceled capture context", err));
            return null;
          }
          const node = new AudioWorkletNode(ctx, WORKLET_NAME, {
            numberOfInputs: 1,
            numberOfOutputs: 1,
            channelCount: 1,
          });
          node.port.onmessage = (ev: MessageEvent) => {
            if (isStale()) return;
            const buf = ev.data;
            if (buf instanceof Float32Array && buf.length) {
              handler(buf);
            }
          };
          source.connect(node);
          node.connect(muteGain);
          muteGain.connect(ctx.destination);
          workletNode = node;
        } catch (err) {
          if (blobUrl) {
            URL.revokeObjectURL(blobUrl);
            blobUrl = null;
          }
          logAudioWarn("AudioWorklet capture unavailable, falling back to ScriptProcessorNode", err);
        }
      }

      let stopped = false;

      if (!workletNode) {
        const node = ctx.createScriptProcessor(2048, 1, 1);
        node.onaudioprocess = (ev) => {
          if (stopped || isStale()) return;
          const samples = ev.inputBuffer.getChannelData(0);
          handler(samples);
        };
        source.connect(node);
        node.connect(muteGain);
        muteGain.connect(ctx.destination);
        scriptNode = node;
      }

      return {
        sampleRate: ctx.sampleRate || 16000,
        usesWorklet: !!workletNode,
        redirect(next) {
          handler = next;
        },
        stop() {
          stopped = true;
          if (workletNode) {
            try {
              workletNode.port.onmessage = null;
              workletNode.port.close();
              workletNode.disconnect();
            } catch (err) {
              logAudioWarn("stop AudioWorkletNode", err);
            }
            workletNode = null;
          }
          if (scriptNode) {
            try {
              scriptNode.disconnect();
            } catch (err) {
              logAudioWarn("stop ScriptProcessorNode", err);
            }
            scriptNode = null;
          }
          if (blobUrl) {
            URL.revokeObjectURL(blobUrl);
            blobUrl = null;
          }
          try {
            source.disconnect();
          } catch (err) {
            logAudioWarn("disconnect capture source", err);
          }
          try {
            muteGain.disconnect();
          } catch (err) {
            logAudioWarn("disconnect capture gain", err);
          }
          try {
            stream.getTracks().forEach((t) => t.stop());
          } catch (err) {
            logAudioWarn("stop capture tracks", err);
          }
          try {
            void Promise.resolve(ctx.close()).catch((err) => logAudioWarn("close capture AudioContext", err));
          } catch (err) {
            logAudioWarn("close capture AudioContext", err);
          }
        },
      };
    } catch (err) {
      logAudioWarn("initialize capture pipeline", err);
      try {
        stream.getTracks().forEach((t) => t.stop());
      } catch (stopErr) {
        logAudioWarn("stop stream after capture error", stopErr);
      }
      try {
        void Promise.resolve(ctx.close()).catch((closeErr) => logAudioWarn("close capture context after error", closeErr));
      } catch (closeErr) {
        logAudioWarn("close capture context after error", closeErr);
      }
      return null;
    }
  }

  shutdown(): void {
    const prev = this.activeLease;
    this.activeLease = null;
    if (prev?.onRevoke) {
      try {
        prev.onRevoke();
      } catch (err) {
        logAudioWarn("shutdown lease revoke", err);
      }
    }
    this.stopAllPlayback();
    const ctx = this.sharedPlaybackCtx;
    this.sharedPlaybackCtx = null;
    this.sharedPlaybackCtor = null;
    if (ctx && ctx.state !== "closed") {
      void Promise.resolve(ctx.close()).catch((err) => logAudioWarn("close shared playback AudioContext", err));
    }
  }
}

export const audioArbiter = new AudioArbitrator();
