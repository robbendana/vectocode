import { redirectPcmCapture, setPcmMicMuted, startPcmCapture, stopPcmCapture, type PcmCaptureOpts } from "./audio-pcm";
import { localTranscript } from "./mic";
import { state } from "./state";

// Manual note capture only changes the selected draft. Hands-free revisions
// use the board's narrowly scoped callback. Neither path starts a chat run.
interface Target {
  key: string;
  label: string;
  field: HTMLTextAreaElement;
  current: () => boolean;
  apply: (text: string) => void;
  replace?: boolean;
  onStatus?: (message: string) => void;
  onEnd?: () => void;
  onListening?: (listening: boolean) => void;
}
interface Runtime {
  active: () => boolean;
  session: () => string | null;
  source: () => "whisper" | "local" | null;
  pause: (id: string) => boolean;
  release: (id: string, canceled: boolean) => void;
  listening: () => boolean;
  matches: (target: ReviewVoiceTarget) => boolean;
}
interface Capture {
  target: Target;
  original: string;
  session: string;
  route: string;
  id: string;
  phase: "arming" | "waiting" | "listening" | "transcribing";
  chunks: Int16Array[];
  spoken: boolean;
  timer?: number;
  expires: number;
}
let runtime: Runtime;
let capture: Capture | undefined;
let seq = 0;
const route = () => JSON.stringify([state.projectId, state.threadId, state.worktree]);
export function initReviewVoice(driver: Runtime): void {
  runtime = driver;
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) { cancelVoiceNote(); stopVoiceReview(); }
  });
}
export function canVoiceNote(): boolean { return !!runtime?.active(); }
export function voiceNoteActive(): boolean { return !!capture; }

function valid(item: Capture): boolean {
  const t = item.target;
  return item === capture && runtime.session() === item.session && state.live && !state.demo && !document.hidden
    && route() === item.route && t.field.isConnected && !t.field.disabled && !t.field.readOnly
    && t.field.value === item.original && t.current();
}
function close(item: Capture, message: string, text?: string): void {
  if (capture !== item) return;
  clearInterval(item.timer);
  capture = undefined;
  stopPcmCapture();
  item.chunks = [];
  runtime.release(item.id, text === undefined);
  try {
    if (text !== undefined && item.target.current() && item.target.field.isConnected &&
        item.target.field.value === item.original) item.target.apply(text);
    item.target.onStatus?.(message);
  } finally { item.target.onEnd?.(); }
}

export function cancelVoiceNote(reason = "Note canceled. Live microphone muted."): void {
  if (capture) close(capture, reason);
}

export function captureVoiceNote(target: Target): void {
  if (capture) { target.onStatus?.("Finish or cancel the current note first."); return; }
  const session = runtime?.session();
  const refuse = (text: string) => { target.onStatus?.(text); target.onEnd?.(); };
  if (!session || state.demo || !state.live) { refuse("This window has no active call. Type a note instead."); return; }
  if (!target.key || !target.current() || !target.field.isConnected || target.field.disabled || target.field.readOnly) {
    refuse("Select the current version and mark again."); return;
  }
  const live = automatic;
  if (live && live.phase !== "idle") { refuse("Wait for the current spoken correction to finish."); return; }
  if (live) {
    automatic = undefined;
    clearTimeout(live.timer);
    setPcmMicMuted(true);
  }
  const item: Capture = { target, original:target.field.value, route:route(), session,
    id:live?.id || "note-" + Date.now() + "-" + ++seq, chunks:[], phase:"arming", spoken:false, expires:Date.now()+8000 };
  capture = item;
  item.timer = window.setInterval(() => {
    if (item !== capture) return;
    if (!valid(item)) { close(item, "Target or text changed. Your edit was kept. Live microphone muted."); return; }
    if (Date.now() > item.expires) close(item, "Note timed out. Draft unchanged. Live microphone muted.");
  }, 100);
  target.onStatus?.("Pausing the live microphone. Wait for the listening prompt.");
  if (live) void reviewVoiceReady(session, item.id);
  else if (!runtime.pause(item.id)) close(item,"Couldn’t pause the call. Microphone muted. Type a note or try again.");
}

// Only a matching server acknowledgment authorizes recording. Late callbacks
// and old session messages cannot arm a new target.
export async function reviewVoiceReady(session: string, id: string): Promise<void> {
  if (automatic?.id === id && automatic.session === session) {
    if (automatic.phase === "arming") armCorrections(automatic);
    return;
  }
  const item = capture;
  if (!item || item.id !== id || item.session !== session || item.phase !== "arming") return;
  if (!valid(item)) { close(item, "Target changed. Draft unchanged."); return; }
  if (!runtime.source()) { close(item, "Set up Whisper in Settings → Voice to dictate locally. Live microphone muted."); return; }
  item.phase = "waiting";
  item.expires = Date.now() + 20000;
  item.target.onStatus?.("Waiting for microphone access. Your note stays on this computer.");
  const input: PcmCaptureOpts = {
    field: item.target.field,
    onFrame: buf => {
      if (item !== capture || item.phase !== "listening") return;
      if (!valid(item)) { close(item, "Target changed. Draft unchanged."); return; }
      item.chunks.push(new Int16Array(buf));
    },
    onLevel: () => {},
    onVoiceActivity: () => { item.spoken = true; },
    onCommit: () => { if (item === capture) void finishVoiceNote(); },
  };
  const ok = redirectPcmCapture(input) || await startPcmCapture(input);
  if (item !== capture) return;
  if (!ok || !valid(item)) { close(item, "Microphone unavailable or target changed. Your draft was kept."); return; }
  item.phase = "listening";
  item.expires = Date.now() + 30000;
  setPcmMicMuted(false);
  item.target.onListening?.(true);
  item.target.onStatus?.("Listening locally for “" + item.target.label + "”. Pause to finish. No message will be sent.");
}

export async function finishVoiceNote(): Promise<void> {
  const item = capture;
  if (!item || item.phase === "transcribing") return;
  const source = runtime.source();
  if (!valid(item) || !source || !item.spoken || item.chunks.length < 2) {
    close(item, "No clear note captured. Your draft was kept. Live microphone muted."); return;
  }
  item.phase = "transcribing";
  item.target.onListening?.(false);
  item.expires = Date.now() + 65000;
  stopPcmCapture();
  item.target.onStatus?.("Transcribing locally. Live microphone muted.");
  try {
    const text = await localTranscript(item.chunks, source);
    if (capture !== item) return;
    if (!valid(item)) {
      close(item, "Target or text changed. Your edit was kept. Live microphone muted."); return;
    }
    if (!text || source !== runtime.source()) {
      close(item, "No change applied. Check your local speech setup. Live microphone muted."); return;
    }
    const result = item.target.replace || !item.original ? text : item.original + (/\s$/.test(item.original) ? "" : " ") + text;
    if (item.target.field.maxLength >= 0 && result.length > item.target.field.maxLength) {
      close(item, "The note would be too long. Your draft was kept."); return;
    }
    close(item, "Draft updated. Review it before saving. Live microphone muted.", result);
  } catch {
    close(item, "Whisper could not transcribe the note. Your draft was kept. Live microphone muted.");
  }
}

// Hands-free revision mode borrows an already-live real-time or local stream.
// It never calls getUserMedia. Selection changes invalidate an entire phrase,
// including any pending transcription, before it can reach the revision API.
export interface ReviewVoiceTarget {
  key: string;
  label: string;
  current: () => boolean;
  onRevision: (text: string, noteRequestId: string) => Promise<boolean>;
  onStatus: (message: string) => void;
  threadId: string;
  projectId: string;
  worktree: string;
  artifactId: string;
  version: number;
}
interface Review {
  id: string;
  session: string;
  phase: "arming" | "idle" | "speaking" | "transcribing" | "applying";
  timer?: number;
  chunks: Int16Array[];
  changed: boolean;
  target?: ReviewVoiceTarget;
}
let automatic: Review | undefined;
let paused: { session: string; message: string } | undefined;
let selected: () => ReviewVoiceTarget | null = () => null;
export function bindVoiceReview(factory: typeof selected): void { selected = factory; }
export function audioReviewActive(): boolean { return !!automatic; }
export function stopVoiceReview(reason = "Voice changes paused. The live microphone is muted."): void {
  const item = automatic;
  if (!item) return;
  automatic = undefined;
  clearTimeout(item.timer);
  item.chunks = [];
  stopPcmCapture();
  runtime.release(item.id, true);
  // A fast pause acknowledgment may arrive while the board is loading.
  // Keep the explanation available to this call once it can display it.
  paused = { session:item.session, message:reason };
  selected()?.onStatus(reason);
}

export function suspendVoiceReview(): void {
  if (automatic || capture || !runtime?.listening()) return;
  const session = runtime.session();
  if (!session) return;
  paused = undefined;
  const item: Review = {id:"review-" + Date.now() + "-" + ++seq, session, phase:"arming", chunks:[], changed:false};
  automatic = item;
  item.timer = window.setTimeout(() => {
    if (item === automatic) stopVoiceReview("Couldn’t pause normal voice commands. Live microphone muted.");
  }, 8000);
  if (!runtime.pause(item.id)) stopVoiceReview("Voice connection unavailable. Live microphone muted.");
}

function eligible(item: Review, target: ReviewVoiceTarget | null): boolean {
  return automatic === item && !!target && !!target.key && !!target.artifactId && !!target.version &&
    !document.hidden && runtime.session() === item.session && runtime.matches(target) && target.current();
}
function same(item: Review, target: ReviewVoiceTarget | null): boolean {
  const old = item.target;
  return !!old && !!target && eligible(item, target) && !item.changed && old.key === target.key &&
    old.artifactId === target.artifactId && old.version === target.version && old.current();
}

export function syncVoiceReview(): void {
  const target = selected();
  if (!automatic && target) suspendVoiceReview();
  const item = automatic;
  if (!item) {
    if (target && !capture && runtime.session()) target.onStatus(paused?.session === runtime.session()
      ? paused.message : "Live microphone muted. Unmute the call to speak changes.");
    return;
  }
  if (item.phase === "applying") return;
  if (item.phase === "arming") { target?.onStatus("Pausing normal voice commands…"); return; }
  if (item.phase === "speaking" || item.phase === "transcribing") {
    if (!same(item, target)) { item.changed = true; target?.onStatus("Target changed. Finish this phrase, then repeat it."); }
    return;
  }
  if (!target || !eligible(item, target)) {
    setPcmMicMuted(true);
    target?.onStatus("Voice paused. Select a current version in the call’s original chat.");
    return;
  }
  setPcmMicMuted(false);
  target.onStatus("Listening locally for changes to " + target.label + ". Say “Pause review” to stop.");
}

function armCorrections(item: Review): void {
  clearTimeout(item.timer);
  item.chunks = [];
  item.target = undefined;
  item.changed = false;
  item.phase = "idle";
  if (!runtime.source()) { stopVoiceReview("Set up Whisper in Settings → Voice to speak changes. Live microphone muted."); return; }
  // Reset the capture buffer and VAD before each phrase. Streaming frames
  // never return to the ordinary call socket, even when there is no target.
  if (!redirectPcmCapture({
    onVoiceActivity: () => {
      const target = selected();
      if (item !== automatic || item.phase !== "idle" || !target || !eligible(item, target)) return;
      item.target = target;
      item.phase = "speaking";
      target.onStatus("Hearing your change to " + target.label + "…");
    },
    onLevel: () => {},
    onFrame: buf => {
      if (item !== automatic || item.phase !== "speaking") return;
      if (item.chunks.length >= 300) { stopVoiceReview("Voice request exceeded 30 seconds. Nothing sent. Live microphone muted."); return; }
      item.chunks.push(new Int16Array(buf));
    },
    onCommit: () => { if (item === automatic && item.phase === "speaking") void commitCorrection(item); },
  })) { stopVoiceReview("The call microphone is unavailable. Type or dictate a draft instead."); return; }
  syncVoiceReview();
}

const pause = /^(?:(?:please )?(?:pause|cancel|stop|never mind|nevermind|mute)(?: (?:the )?(?:review|voice|microphone|changes|listening))?|pausa|cancelar)[.!?\s]*$/i;
const instruction = /^(?:(?:please|now|then|could you|can you|would you|let’s|let us|i want you to)\s+)*(?:make|move|place|put|set|add|change|adjust|edit|replace|remove|align|center|centre|swap|resize|scale|shrink|enlarge|increase|decrease|reduce|shift|bring|raise|lower|thin|thicken|lighten|darken|tighten|loosen|widen|narrow|rotate|hide|show|turn|bold|round|shorten|extend|redraw|revise|update|redesign|simplify|use|give|try|mueve|pon|cambia|haz|quita|añade|ajusta)\s+\S/i;
async function commitCorrection(item: Review): Promise<void> {
  item.phase = "transcribing";
  setPcmMicMuted(true);
  const source = runtime.source();
  const target = item.target;
  let note = "";
  try {
    if (!source || item.chunks.length < 2 || !target || !same(item, selected())) {
      note = "The target changed or speech was too short. Repeat the change."; return;
    }
    target.onStatus("Transcribing locally for " + target.label + "…");
    const text = await localTranscript(item.chunks, source);
    if (automatic !== item) return;
    if (!same(item, selected()) || source !== runtime.source()) { note = "The target changed. Repeat the change."; return; }
    if (pause.test(text)) { stopVoiceReview(); return; }
    if (!instruction.test(text) || /^(?:send|save|approve|reject|run|publish|deploy|commit)\b/i.test(text)) {
      note = "No change sent. Try “Move the headline above the photo” or save a typed note."; return;
    }
    item.phase = "applying";
    target.onStatus("Applying your change to " + target.label + "…");
    if (!await target.onRevision(text, item.id)) note = "No new version. Review the target and try again.";
  } catch {
    note = "Couldn’t complete the change. Check this version before trying again.";
  } finally {
    item.chunks = [];
    if (automatic === item) {
      armCorrections(item);
      if (note && automatic === item) selected()?.onStatus(note + " Listening for changes.");
    }
  }
}
