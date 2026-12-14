import { inTauri } from "./native";
import { narration } from "./narration";
import { acts } from "./actions";
import { post } from "./api";
import { audioArbiter, type AudioLease } from "./audio-arbiter";
import { isPcmCapturing, stopPcmCapture } from "./audio-pcm";
import { stopMic } from "./mic";
import { emit, on, state, toast } from "./state";
import type { Message } from "./types";
import type { VoiceConfig } from "./voice";

// Ephemeral provenance only. Restored chats, other windows, review fields and
// typed drafts never inherit the spoken origin of a previous composer message.
let spokenDraft = "";
let origin = "";
let config: () => VoiceConfig | null;
let busy: () => boolean;
let epoch = 0;
let pending: { thread: string; run: string; route: string } | undefined;
let manual: Message | undefined;
let sound: HTMLAudioElement | undefined;
let endClip: (() => void) | undefined;
let activeLease: AudioLease | null = null;
const route = () => JSON.stringify([state.projectId, state.threadId, state.worktree]);
const enabled = () => (manual ? state.messages.some(m => m.id === manual?.id &&
  m.kind === manual.kind && m.content === manual.content) : config()?.readRepliesAfterDictation === true) && !busy()
  && !document.hidden && state.view === "chat" && state.live && !state.demo;

export function markDictatedDraft(text: string): void {
  spokenDraft = text.trim();
  origin = route();
}

export function checkDictatedDraft(text: string): void {
  if (!spokenDraft) return;
  const edited = text.trim();
  // Keep light corrections and additions. Replacing the draft, erasing the
  // dictated text or loading another chat ends the spoken request.
  if (!edited || origin !== route()) { spokenDraft = ""; return; }
  let left = 0, right = 0;
  const n = Math.min(edited.length, spokenDraft.length);
  while (left < n && edited[left] === spokenDraft[left]) left++;
  while (right < n - left && edited.at(-1-right) === spokenDraft.at(-1-right)) right++;
  const same = edited.slice(0,left) + edited.slice(edited.length-right);
  spokenDraft = /[\p{L}\p{N}]/u.test(same) ? edited : "";
}

export function stopReading(): void {
  ++epoch;
  pending = undefined;
  const lease = activeLease;
  activeLease = null;
  lease?.release();
  if (manual) { manual = undefined; emit("reading"); }
  cancelScheduled?.();
  cancelScheduled=undefined;
  if (sound) {
    audioArbiter.untrackMedia(sound);
    sound.pause();
  }
  endClip?.();
  const button = document.getElementById("duet-stop");
  if (button) button.hidden = true;
}

// Capture before createThread assigns an ID to a brand-new chat.
export function spokenRequest(text: string): number | undefined {
  stopReading();
  return origin === route() && spokenDraft && spokenDraft === text.trim() && enabled() ? epoch : undefined;
}

export function acceptSpokenRequest(ticket: number | undefined, thread: string, run?: string, answer?: Message): void {
  spokenDraft = "";
  if (ticket !== epoch || !enabled() || state.threadId !== thread) return;
  if (run) {
    pending = { thread, run, route: route() };
    checkAnswer();
  } else if (answer) readFinal(answer, thread);
}

function checkAnswer(): void {
  if (origin !== route()) spokenDraft = "";
  if (!pending) return;
  if (!enabled() || route() !== pending.route) { stopReading(); return; }
  if (!pending.run) return; // The single final answer was claimed already.
  const run = state.runs.find(r => r.id === pending!.run && r.threadId === pending!.thread);
  if (!run || run.status === "running") return;
  if (run.status !== "completed" || !run.finalMessageId) { stopReading(); return; }
  const answer = state.messages.find(m => m.id === run.finalMessageId);
  if (answer) readFinal(answer, pending.thread);
}

export const readingMessage = () => manual?.id;
export function readMessage(answer: Message, text: string) {
  const stopping = manual?.id === answer.id;
  stopReading();
  if (stopping || !state.threadId || answer.role !== "assistant" || !["chat","plan"].includes(answer.kind)
      || (answer.threadId && answer.threadId !== state.threadId) || !text.trim()) return;
  manual = answer;
  if (!config() || !enabled()) {
    stopReading();
    toast("Read aloud needs local speech and an idle voice call. Check Settings → Voice.", true);
    return;
  }
  pending = { thread: state.threadId, route: route(), run: "" };
  emit("reading");
  void read(text, epoch);
}

function readFinal(answer: Message, thread: string): void {
  if (answer.role !== "assistant" || answer.kind !== "chat" || !answer.content?.trim()
    || (answer.threadId && answer.threadId !== thread)) { stopReading(); return; }
  pending = { thread, route: route(), run: "" };
  const button = document.getElementById("duet-stop");
  if (button) button.hidden = false;
  void read(answer.content, epoch);
}

let queue = Promise.resolve();
let cancelScheduled:(()=>void)|undefined;
const PREFETCH_AHEAD = 1;
const EDGE_FADE_SEC = 0.006;

function applyEdgeFade(buffer: AudioBuffer, fadeSec = EDGE_FADE_SEC): void {
  if (!buffer || typeof buffer.getChannelData !== "function" || !buffer.numberOfChannels || !buffer.sampleRate) return;
  const len = buffer.length;
  const fade = Math.min(Math.floor(buffer.sampleRate * fadeSec), Math.floor(len / 4));
  if (fade <= 1) return;
  for (let ch = 0; ch < buffer.numberOfChannels; ch++) {
    const data = buffer.getChannelData(ch);
    for (let i = 0; i < fade; i++) {
      const gain = 0.5 * (1 - Math.cos((Math.PI * i) / fade));
      data[i] *= gain;
      data[len - 1 - i] *= gain;
    }
  }
}

function clip(wav: string, speed: number): Promise<void> {
  return new Promise((resolve, reject) => {
    const audio = sound = new Audio("data:audio/wav;base64," + wav);
    audio.playbackRate = speed;
    audioArbiter.trackMedia(audio);
    const finish = (error?: unknown) => {
      audio.onended = audio.onerror = null;
      audioArbiter.untrackMedia(audio);
      if (sound === audio) { sound = undefined; endClip = undefined; }
      if (error) reject(error); else resolve();
    };
    endClip = () => finish();
    audio.onended = endClip;
    audio.onerror = () => finish(new Error("Playback failed"));
    audio.play().catch(finish);
  });
}

async function read(text: string, ticket: number): Promise<void> {
  const engine = config()?.localVoiceSource ?? "built_in";
  const current = () => epoch === ticket && enabled() && pending?.route === route()
    && (config()?.localVoiceSource ?? "built_in") === engine;
  const c=config();
  const selected=()=>JSON.stringify([config()?.localTtsEngine,config()?.localPackSpeaker,config()?.localPiperSpeaker,config()?.localKokoroSpeaker]);
  const voice=selected();
  const chunks=narration(text,c?.localTtsEngine==="piper" && (engine==="built_in" || c.localPiperSpeaker?.startsWith("es")));
  const speed=c?.speed ?? 1;
  const valid=()=>current() && selected()===voice;
  if (!chunks.length) { toast("No readable prose in this message."); stopReading(); return; }
  const lease = audioArbiter.acquire("duet_read_aloud", () => {
    if (ticket === epoch) stopReading();
  });
  if (!lease) {
    stopReading();
    return;
  }
  activeLease = lease;
  // Guarantee Read Aloud never holds an open microphone stream so Windows
  // keeps Bluetooth audio in 48 kHz Hi-Fi A2DP stereo (never 8 kHz HFP mono).
  stopMic(true);
  if (isPcmCapturing()) stopPcmCapture();
  try {
    // 2-chunk lookahead prefetch pipeline scheduled gaplessly on the singleton
    // AudioArbitrator playback clock (0ms pauses + 6ms cosine edge fades + 120ms
    // Bluetooth wake lead-in). Requests stay serialized through `queue`.
    const ctx = audioArbiter.getPlaybackContext({ requireDecode: true });
    const clips:Promise<void>[]=[];
    const sources=new Map<AudioBufferSourceNode,()=>void>();
    const prefetched=new Map<number,Promise<{wavBase64:string}|undefined>>();
    let nextStartTime=0;
    let stopWakeLead:(() => void) | null = null;
    const enqueueChunk=(idx:number)=>{
      if (idx>=chunks.length || prefetched.has(idx) || !valid()) return;
      const chunkText=chunks[idx];
      const job=queue.then(()=>valid()?post<{wavBase64:string}>("/api/voice/synthesize",{text:chunkText,engine,builtIn:engine==="built_in"}):undefined);
      queue=job.then(()=>{},()=>{});
      prefetched.set(idx,job);
    };
    const primeLookahead=(fromIdx:number)=>{
      const end=Math.min(chunks.length-1, fromIdx+PREFETCH_AHEAD);
      for (let k=fromIdx; k<=end; k++) enqueueChunk(k);
    };
    if(ctx) {
      cancelScheduled=()=>{
        prefetched.clear();
        stopWakeLead?.();
        stopWakeLead=null;
        for(const [node,done] of sources) {
          audioArbiter.untrackSource(node);
          try { node.stop(); } catch (err) { console.warn("[duet] stop source:", err); }
          done();
        }
      };
      await ctx.resume();
      if (!valid()) return;
      const wake = audioArbiter.playWakeLeadIn(ctx);
      stopWakeLead = wake.stop;
      nextStartTime = wake.endTime;
    }
    primeLookahead(0);
    for (let i=0; i<chunks.length; i++) {
      if (!valid()) return;
      enqueueChunk(i);
      const job=prefetched.get(i);
      prefetched.delete(i);
      const response=await job;
      if (!valid()) return;
      if (!response?.wavBase64) throw new Error("No local audio");
      if (!ctx) {
        await clip(response.wavBase64,speed);
        continue;
      }
      const bytes=Uint8Array.from(atob(response.wavBase64),v=>v.charCodeAt(0));
      const buffer=await ctx.decodeAudioData(bytes.buffer);
      if (!valid()) return;
      applyEdgeFade(buffer);
      const source=ctx.createBufferSource();
      source.buffer=buffer;
      source.playbackRate.value=speed;
      source.connect(ctx.destination);
      audioArbiter.trackSource(source);
      clips.push(new Promise<void>(resolve=>{
        const done=()=>{
          sources.delete(source);
          audioArbiter.untrackSource(source);
          try { source.disconnect(); } catch (err) { console.warn("[duet] disconnect source:", err); }
          resolve();
        };
        sources.set(source,done);
        source.onended=done;
      }));
      nextStartTime=Math.max(ctx.currentTime+0.025,nextStartTime);
      source.start(nextStartTime);
      nextStartTime+=buffer.duration/speed;
      if (clips.length>PREFETCH_AHEAD) await clips.shift();
      // Keep the next chunk prefetched and scheduled while the current chunk plays.
      if (valid()) enqueueChunk(i+1);
    }
    await Promise.all(clips);
  } catch (err) {
    console.warn("[duet] read aloud failed:", err);
    if (current()) toast("Couldn’t read this reply. Check local speech and your audio output in Settings → Voice.", true);
  } finally {
    if (ticket === epoch) stopReading();
  }
}

export function initDuet(getConfig: typeof config, liveBusy: () => boolean): void {
  config = getConfig;
  let lastPrime=0, engine="";
  const prepare = () => {
    const c=config();
    if (!inTauri() || state.demo || !state.live || document.hidden || !c || c.localVoiceSource!=="built_in" ||
        busy() || state.view!=="chat" || (engine===c.localTtsEngine && Date.now()-lastPrime<240_000)) return;
    const ready=c.localTtsEngine==="piper"?c.localPiperReady:c.localTtsEngine==="kitten"?c.localKittenReady:c.localKokoroReady;
    if (!ready) return;
    lastPrime=Date.now();
    engine=c.localTtsEngine??"kokoro";
    void post("/api/voice/prepare",{}).catch(()=>{ lastPrime=0; });
  };
  on("voice",prepare);
  on("thread",prepare);
  window.addEventListener("focus",prepare);
  busy = liveBusy;
  acts["duet-stop"] = () => stopReading();
  for (const event of ["thread", "nav", "voice", "project-reset", "worktree-reset"]) on(event, checkAnswer);
  window.addEventListener("pagehide", stopReading);
  document.addEventListener("visibilitychange", checkAnswer);
}
