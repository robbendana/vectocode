import { inTauri } from "./native";
import { narration } from "./narration";
import { acts } from "./actions";
import { post } from "./api";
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
  if (manual) { manual = undefined; emit("reading"); }
  cancelScheduled?.();
  cancelScheduled=undefined;
  sound?.pause();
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
function clip(wav: string, speed: number): Promise<void> {
  return new Promise((resolve, reject) => {
    const audio = sound = new Audio("data:audio/wav;base64," + wav);
    audio.playbackRate = speed;
    const finish = (error?: unknown) => {
      audio.onended = audio.onerror = null;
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
  try {
    // Schedule at most two decoded clips on the same clock. Requests are
    // serialized even across Stop → Play because one pack holds a CPU lease.
    const ctx=chunks.length>1 && typeof AudioContext!=="undefined" && typeof AudioContext.prototype.decodeAudioData==="function" ? new AudioContext() : null;
    const clips:Promise<void>[]=[];
    const sources=new Map<AudioBufferSourceNode,()=>void>();
    let next=0;
    if(ctx) {
      cancelScheduled=()=>{
        for(const [node,done] of sources) {node.stop(); done();}
        void ctx.close().catch(()=>{});
      };
      await ctx.resume();
    }
    for (const chunk of chunks) {
      if (!valid()) return;
      const job=queue.then(()=>valid()?post<{wavBase64:string}>("/api/voice/synthesize",{text:chunk,engine,builtIn:engine==="built_in"}):undefined);
      queue=job.then(()=>{},()=>{});
      const response=await job;
      if (!valid()) return;
      if (!response?.wavBase64) throw new Error("No local audio");
      if (!ctx) {await clip(response.wavBase64,speed); continue;}
      const bytes=Uint8Array.from(atob(response.wavBase64),v=>v.charCodeAt(0));
      const buffer=await ctx.decodeAudioData(bytes.buffer);
      if (!valid()) return;
      const source=ctx.createBufferSource();
      source.buffer=buffer;
      source.playbackRate.value=speed;
      source.connect(ctx.destination);
      clips.push(new Promise<void>(resolve=>{
        const done=()=>{sources.delete(source); source.disconnect(); resolve();};
        sources.set(source,done);
        source.onended=done;
      }));
      next=Math.max(ctx.currentTime+0.025,next);
      source.start(next);
      next+=buffer.duration/speed;
      if (clips.length===2) await clips.shift();
    }
    await Promise.all(clips);
  } catch {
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
