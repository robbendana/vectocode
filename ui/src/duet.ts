import { acts } from "./actions";
import { post } from "./api";
import { on, state, toast } from "./state";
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
let sound: HTMLAudioElement | undefined;
let endClip: (() => void) | undefined;
const route = () => JSON.stringify([state.projectId, state.threadId, state.worktree]);
const enabled = () => config()?.readRepliesAfterDictation === true && !busy()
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

function readFinal(answer: Message, thread: string): void {
  if (answer.role !== "assistant" || answer.kind !== "chat" || !answer.content?.trim()
    || (answer.threadId && answer.threadId !== thread)) { stopReading(); return; }
  pending = { thread, route: route(), run: "" };
  const button = document.getElementById("duet-stop");
  if (button) button.hidden = false;
  void read(answer.content, epoch);
}

// Keep Unicode characters intact and prefer a sentence or word break.
function* parts(text: string): Generator<string> {
  const chars = Array.from(text.trim());
  for (let start = 0; start < chars.length; ) {
    let end = Math.min(start + 1200, chars.length);
    if (end < chars.length) {
      let word = end;
      while (word > start + 600 && !/\s/.test(chars[word])) --word;
      if (word > start + 600) end = word;
      for (let i = end; i > start + 600; --i) {
        if (/\s/.test(chars[i]) && /[.!?。！？]/.test(chars[i-1])) { end = i; break; }
      }
    }
    const part = chars.slice(start, end).join("").trim();
    if (part) yield part;
    start = end;
  }
}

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
  try {
    for (const chunk of parts(text)) {
      if (!current()) return;
      const response = await post<{wavBase64:string}>("/api/voice/synthesize", { text: chunk, engine, builtIn: engine === "built_in" });
      if (!current()) return;
      if (!response.wavBase64) throw new Error("No local audio");
      await clip(response.wavBase64, config()?.speed ?? 1);
    }
  } catch {
    if (current()) toast("Couldn’t read this reply. Check local speech and your audio output in Settings → Voice.", true);
  } finally {
    if (ticket === epoch) stopReading();
  }
}

export function initDuet(getConfig: typeof config, liveBusy: () => boolean): void {
  config = getConfig;
  busy = liveBusy;
  acts["duet-stop"] = () => stopReading();
  for (const event of ["thread", "nav", "voice", "project-reset", "worktree-reset"]) on(event, checkAnswer);
  window.addEventListener("pagehide", stopReading);
  document.addEventListener("visibilitychange", checkAnswer);
}
