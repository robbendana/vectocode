import { isPcmPlaying, lastPcmPlaybackEndMs } from "../audio-pcm";
import { esc } from "../dom";
import type { Message } from "../types";
import { fmtClock, type Caption, type SState, type VoiceSpeaker } from "./types";

const TTS_DECAY_GATE_MS = 200;
const ECHO_FILTER_WINDOW_MS = 3000;

let lastTtsEndMs = 0;
let lastCoordinatorSpoken = "";
let lastCoordinatorSpokenAt = 0;
let captionIndex = 0;

export function resetEchoState(): void {
  lastTtsEndMs = 0;
  lastCoordinatorSpoken = "";
  lastCoordinatorSpokenAt = 0;
}

export function recordTtsEnd(): void {
  lastTtsEndMs = Date.now();
}

export function clearTtsEnd(): void {
  lastTtsEndMs = 0;
}

export function rememberCoordinatorSpeech(text: string): void {
  const trimmed = text?.trim();
  if (!trimmed) return;
  lastCoordinatorSpoken = trimmed;
  lastCoordinatorSpokenAt = Date.now();
}

export function inTtsDecayWindow(): boolean {
  const latestEnd = Math.max(lastTtsEndMs, lastPcmPlaybackEndMs());
  return latestEnd > 0 && Date.now() - latestEnd < TTS_DECAY_GATE_MS;
}

function normalizeEchoWords(text: string): string[] {
  return text
    .toLowerCase()
    .replace(/[^\p{L}\p{N}'\s]+/gu, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
}

// Drop short (<4-word) speaker-bleed transcripts and doubled short tails
// (e.g. "We'll do. We'll do." or "integration!") that match what the
// coordinator just spoke aloud.
export function isLikelySpeakerEcho(text: string, speakerOn: boolean, sessionState: SState): boolean {
  if (!speakerOn || !lastCoordinatorSpoken) return false;
  const latestAudio = Math.max(lastCoordinatorSpokenAt, lastTtsEndMs, lastPcmPlaybackEndMs());
  const sinceSpoken = Date.now() - latestAudio;
  if (sinceSpoken > ECHO_FILTER_WINDOW_MS && !isPcmPlaying() && sessionState !== "speaking") return false;
  const words = normalizeEchoWords(text);
  if (!words.length) return false;
  let probe = words;
  if (words.length >= 2 && words.length <= 6 && words.length % 2 === 0) {
    const half = words.length / 2;
    if (words.slice(0, half).every((w, idx) => w === words[half + idx])) {
      probe = words.slice(0, half);
    }
  }
  if (probe.length >= 4) return false;
  const spokenWords = normalizeEchoWords(lastCoordinatorSpoken);
  if (!spokenWords.length) return false;
  const tail = spokenWords.slice(-Math.max(10, probe.length + 2));
  return ` ${tail.join(" ")} `.includes(` ${probe.join(" ")} `);
}

export interface PushDetails {
  turnId?: string;
  createdAt?: string;
  sessionId?: string;
  interim?: boolean;
  final?: boolean;
}

export function upsertCaption(
  feed: Caption[],
  who: VoiceSpeaker,
  text: string,
  details: PushDetails = {},
): Caption[] | null {
  if (!text?.trim()) return null;
  const interim = details.interim === true || details.final === false;
  const prior = feed.findIndex((c) => c.who === who && (details.turnId ? c.turnId === details.turnId : c.interim));
  const old = feed[prior];
  if (old && !old.interim) return null;
  const row: Caption = {
    who,
    text,
    interim,
    turnId: details.turnId || old?.turnId || "local-" + ++captionIndex,
    createdAt: old?.createdAt || details.createdAt || new Date().toISOString(),
  };
  if (who === "coordinator") rememberCoordinatorSpeech(text);
  if (prior >= 0) {
    const next = [...feed];
    next[prior] = row;
    return next;
  }
  return [...feed.filter((c) => c.who !== who || !c.interim), row];
}

export function buildLiveVoiceMessages(
  ownedSession: string,
  threadId: string,
  feed: Caption[],
  interim: string,
): Message[] {
  const rows = interim
    ? [...feed, { who: "you" as const, text: interim, turnId: "recognition", interim: true, createdAt: new Date().toISOString() }]
    : feed;
  return rows.map((row) => ({
    id: `voice-${ownedSession}-${row.who}-${row.turnId}`,
    threadId,
    kind: "voice_turn",
    role: row.who === "you" ? "user" : "assistant",
    content: row.text,
    createdAt: row.createdAt,
    meta: { sessionId: ownedSession, turnId: row.turnId, interim: row.interim },
  }));
}

export function renderFeedIntoDock(
  dockEl: HTMLElement | null,
  opts: {
    feed: Caption[];
    interim: string;
    setupNotice: string;
    micMuted: boolean;
    demo: boolean;
    stateLabel: string;
  },
): void {
  const last = opts.feed.at(-1);
  const draftCaption = dockEl?.querySelector<HTMLElement>(".voice-draft-caption");
  if (draftCaption) draftCaption.textContent = opts.interim || last?.text || "";
  if (!dockEl?.querySelector(".voice-view")) return;
  const human = last?.who === "you" ? last : opts.feed.at(-2);
  const user = dockEl.querySelector<HTMLElement>("[data-voice-user]")!;
  const reply = dockEl.querySelector<HTMLElement>("[data-voice-reply]")!;
  const words = opts.interim || (human?.who === "you" ? human.text : "");
  const speaking = !opts.interim && last?.who === "coordinator";
  user.innerHTML = words ? `<b>You</b> <span translate="no">${esc(words)}</span>` : "";
  user.dataset.interim = String(!!opts.interim || !!human?.interim);
  reply.dataset.interim = String(speaking && !!last?.interim);
  reply.innerHTML = speaking
    ? `<b>VectoCode</b> <span translate="no">${esc(last.text)}</span>`
    : words
      ? ""
      : opts.demo
        ? "What would you like to check?"
        : opts.setupNotice
          ? ""
          : opts.micMuted
            ? "Microphone muted."
            : opts.stateLabel === "Listening"
              ? "What would you like to check?"
              : "Type a request below.";
  const notice = dockEl.querySelector<HTMLElement>(".voice-note")!;
  notice.hidden = !opts.setupNotice;
  notice.querySelector("span")!.textContent = opts.setupNotice;
  const log = dockEl.querySelector<HTMLElement>(".voice-log");
  if (log && !log.hidden) {
    const pinned = log.dataset.pinned
      ? log.dataset.pinned === "1"
      : !log.dataset.rendered || log.scrollHeight - log.scrollTop - log.clientHeight < 64;
    const prevTop = log.dataset.prevTop ? Number(log.dataset.prevTop) : log.scrollTop;
    delete log.dataset.pinned;
    delete log.dataset.prevTop;
    const rows: Caption[] = opts.interim
      ? [...opts.feed, { who: "you", text: opts.interim, turnId: "interim", createdAt: new Date().toISOString(), interim: true }]
      : opts.feed;
    log.innerHTML = rows.length
      ? rows
          .map((entry) => {
            const who = entry.who === "you" ? "You" : "VectoCode";
            const dt = entry.createdAt ? new Date(entry.createdAt) : null;
            const clock = dt && !Number.isNaN(dt.getTime()) ? fmtClock(dt) : "";
            return `<article class="voice-log-turn ${entry.who === "you" ? "is-user" : "is-assistant"}" data-interim="${entry.interim ? "true" : "false"}">
              <div class="voice-log-head"><span class="voice-log-who">${who}</span>${clock ? `<time class="voice-log-time">${esc(clock)}</time>` : ""}</div>
              <div class="voice-log-text" translate="no">${esc(entry.text)}</div>
            </article>`;
          })
          .join("")
      : '<p class="voice-log-empty">Conversation turns will appear here as you speak.</p>';
    log.dataset.rendered = "1";
    log.scrollTop = pinned ? log.scrollHeight : prevTop;
  }
}
