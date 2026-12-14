import { audioArbiter } from "../audio-arbiter";
import { flushPcmPlayback, playPcm24k } from "../audio-pcm";
import { loadProjects, loadThreads, loadWork, refreshMessages } from "../data";
import { stopReading } from "../duet";
import { cancelVoiceNote, reviewVoiceReady, stopVoiceReview } from "../review-voice";
import { activeThread, emit, persist, state, toast } from "../state";
import type { VoiceClientAction } from "../types";
import { voiceControl } from "../voice-controls";
import type { ReviewPauseState } from "./bindings";
import type { OriginOptions } from "./client-actions";
import type { VoiceDockState, VoiceDockView } from "./dock-view";
import { isLikelySpeakerEcho, recordTtsEnd, rememberCoordinatorSpeech, type PushDetails } from "./transcript";
import type { Result, SState, VoiceConfig, VoiceSpeaker, VoiceStatus } from "./types";

export interface VoiceWsEventHost {
  voice: VoiceDockState & { status: VoiceStatus | null; result: Result | null };
  dockView: VoiceDockView;
  cfg(): VoiceConfig | null;
  sstate(): SState;
  active(): boolean;
  ownsCall(): boolean;
  ownedSession(): string | null;
  isRealtimeTransport(): boolean;
  voiceTurnSeq(): number;
  originOptions(): OriginOptions | null;
  reviewPause(): ReviewPauseState | undefined;
  clearReviewPause(): void;
  handledTurns: Set<string>;
  wsSocket(): WebSocket | null;
  sendWsJson(payload: Record<string, unknown>): boolean;
  getAudio(): HTMLAudioElement | null;
  setAudio(next: HTMLAudioElement | null): void;
  haltVoiceInput(): void;
  refreshVoice(): Promise<void>;
  resumeListening(): void;
  push(who: VoiceSpeaker, text: string, details?: PushDetails): void;
  speak(text: string): void;
  setActionLabel(label: string): void;
  executeVoiceClientAction(action: VoiceClientAction | null | undefined): Promise<void | boolean>;
  paint(): void;
}

function openReviewFromVoice(host: VoiceWsEventHost, transcript: string): void {
  const match = transcript
    .trim()
    .replace(/[.!?]+$/, "")
    .match(/^(?:please\s+)?(?:open|show(?:\s+me)?)\s+(?:the\s+)?(.+)$/i);
  if (!match) return;
  const request = match[1];
  const review = "(?:review(?: workspace| panel| pane| tab)?|artifacts)";
  if (new RegExp(`^${review}$`, "i").test(request)) {
    void host.executeVoiceClientAction({ type: "open_review" });
    return;
  }
  const named = request.match(new RegExp(`^${review}\\s+(?:for|in)\\s+(.+)$|^(.+)\\s+${review}$`, "i"));
  if (!named) return;
  const target = (named[1] ?? named[2]).trim().replace(/^["“]|["”]$/g, "").toLocaleLowerCase();
  const threads = state.threads.filter((t) => !t.archived && t.title.trim().toLocaleLowerCase() === target);
  const projects = state.projects.filter((p) => !p.archived && p.name.trim().toLocaleLowerCase() === target);
  if (threads.length === 1 && !projects.length) {
    void host.executeVoiceClientAction({ type: "open_review", threadId: threads[0].id });
  } else if (projects.length === 1 && !threads.length) {
    void host.executeVoiceClientAction({ type: "open_review", projectId: projects[0].id });
  } else {
    toast(
      threads.length || projects.length
        ? "Choose the project or conversation to review."
        : "No matching project or conversation. Open it first, then say “open review.”",
    );
  }
}

export function handleVoiceWsJson(host: VoiceWsEventHost, m: any): void {
  const { voice, dockView } = host;
  const owned = host.ownedSession();
  if (m.type !== "voice.state" && m.sessionId && m.sessionId !== owned) return;
  if (m.type === "voice.review_note") {
    const pause = host.reviewPause();
    if (!pause || pause.sessionId !== m.sessionId || pause.requestId !== m.requestId) return;
    if (m.phase === "ready" && !pause.ending) void reviewVoiceReady(m.sessionId, m.requestId);
    if ((m.phase === "ended" || m.phase === "canceled") && pause.ending) {
      host.clearReviewPause();
      if (pause.resume) host.resumeListening();
    } else if (m.phase === "error") {
      host.clearReviewPause();
      cancelVoiceNote("The call could not switch to local dictation.");
      stopVoiceReview("The call could not switch to local review. Live microphone muted.");
      toast("Voice review is unavailable. End the call and try again.", true);
    }
    return;
  }
  if (host.reviewPause() && m.type !== "voice.state") return;
  switch (m.type) {
    case "voice.state":
      if (owned && (m.active === false || (m.sessionId && m.sessionId !== owned))) {
        host.haltVoiceInput();
        voice.open = false;
        if (voice.status) Object.assign(voice.status.state, { active: false, sessionId: null, sessionState: "idle" });
        host.paint();
        void host.refreshVoice();
        break;
      }
      if (voice.status) {
        voice.status = {
          ...voice.status,
          state: {
            ...voice.status.state,
            sessionState: m.sessionState,
            active: m.active ?? voice.status.state.active,
            bargeInCount: m.bargeInCount ?? voice.status.state.bargeInCount,
          },
        };
      }
      if (m.sessionState === "interrupted") flushPcmPlayback();
      dockView.paintState();
      break;
    case "voice.bridge":
      if (voice.status) {
        voice.status = {
          ...voice.status,
          bridge: { transport: m.transport, ready: !!m.ready, sampleRate: m.sampleRate ?? 24000, detail: m.detail ?? "" },
        };
      }
      dockView.paintState();
      break;
    case "voice.transcript":
      if (typeof m.text === "string" && isLikelySpeakerEcho(m.text, voice.speakerOn, host.sstate())) {
        voice.interim = "";
        break;
      }
      voice.interim = "";
      host.push("you", m.text, m);
      if (
        host.active() &&
        !host.cfg()?.workspaceCoordinator &&
        host.isRealtimeTransport() &&
        m.interim !== true &&
        m.final !== false &&
        typeof m.text === "string"
      ) {
        openReviewFromVoice(host, m.text);
      }
      break;
    case "voice.control": {
      const socket = host.wsSocket();
      const turn = host.voiceTurnSeq();
      const live = () =>
        host.ownsCall() &&
        !host.reviewPause() &&
        host.wsSocket() === socket &&
        host.ownedSession() === m.sessionId &&
        !!host.cfg()?.workspaceCoordinator &&
        turn === host.voiceTurnSeq();
      if (!live()) break;
      void voiceControl(m.tool, m.args, m.sessionId, live)
        .catch(() => ({ status: "unconfirmed" }))
        .then((result) => {
          if (live()) host.sendWsJson({ type: "workspace_result", requestId: m.requestId, sessionId: m.sessionId, result });
        });
      break;
    }
    case "voice.workspace_changed":
      if (host.ownsCall()) {
        void Promise.all([loadProjects(), loadThreads()]).then(() => {
          if (!host.ownsCall() || host.ownedSession() !== m.sessionId) return;
          const t = activeThread();
          if (t && m.threadId === t.id && t.model) {
            state.model = t.model;
            state.gear = t.gear;
            persist();
            const opts = host.originOptions();
            if (t.id === voice.originThreadId && opts) Object.assign(opts, { model: t.model, gear: t.gear });
          }
          emit("projects", "threads", "composer");
        });
      }
      break;
    case "voice.dispatch":
      if (m.interim === true || m.final === false) break;
      if (host.ownsCall() && (m.clientAction ?? m.client_action)) {
        if (m.replyTurnId && host.handledTurns.has(m.replyTurnId)) break;
        if (m.replyTurnId) host.handledTurns.add(m.replyTurnId);
        void host.executeVoiceClientAction(m.clientAction ?? m.client_action);
      }
      break;
    case "voice.reply": {
      if (m.action === "realtime_reply") {
        host.push("coordinator", m.text, m);
        host.paint();
        break;
      }
      host.push("coordinator", m.text, m);
      const clientAction: VoiceClientAction | null = m.clientAction ?? m.client_action ?? null;
      voice.result = { action: m.action, spokenResponse: m.text, threadId: m.threadId, clientAction, steered: !!m.steered };
      if (m.steered) {
        host.setActionLabel("Steered active run");
        void refreshMessages();
        emit("composer");
      }
      if (!m.steered && m.action === "needs_ok_gated") {
        host.setActionLabel("Waiting for your OK");
      } else if (!m.steered && m.action === "run_canceled") {
        host.setActionLabel("Stopped active run");
        void refreshMessages();
      }
      void loadWork();
      void loadThreads();
      host.paint();
      break;
    }
    case "voice.audio_pcm":
      stopReading();
      audioArbiter.cancelSpeechSynthesis();
      if (m.dataBase64 && voice.speakerOn) playPcm24k(m.dataBase64, m.sampleRate || 24000, host.cfg()?.speed ?? 1);
      break;
    case "voice.tts_audio": {
      if (!voice.speakerOn || (m.sessionId && m.sessionId !== owned)) break;
      if (typeof m.text === "string") rememberCoordinatorSpeech(m.text);
      if (m.piperUnavailable || m.kokoroUnavailable) {
        voice.setupNotice = "Local speech couldn’t use this voice. Trying on-device speech.";
        dockView.paintFeed();
      }
      if (m.audioBase64) {
        stopReading();
        audioArbiter.cancelSpeechSynthesis();
        const prev = host.getAudio();
        if (prev) {
          audioArbiter.untrackMedia(prev);
          try {
            prev.onended = prev.onerror = null;
            prev.pause();
          } catch (err) {
            console.warn("[voice] pause prior tts audio:", err);
          }
          host.setAudio(null);
        }
        try {
          const player = new Audio(`data:${m.mime || "audio/wav"};base64,${m.audioBase64}`);
          host.setAudio(player);
          audioArbiter.trackMedia(player);
          player.defaultPlaybackRate = player.playbackRate = host.cfg()?.speed ?? 1;
          player.onended = player.onerror = () => {
            audioArbiter.untrackMedia(player);
            if (host.getAudio() === player) {
              host.setAudio(null);
              recordTtsEnd();
            }
          };
          void player.play().catch((err) => {
            console.warn("[voice] tts audio play fallback:", err);
            if (host.getAudio() === player && host.ownsCall() && !host.isRealtimeTransport()) host.speak(m.text);
          });
        } catch (err) {
          console.warn("[voice] create tts audio element:", err);
          if (!host.isRealtimeTransport()) host.speak(m.text);
        }
      } else if (!host.isRealtimeTransport()) {
        host.speak(m.text);
      }
      break;
    }
    case "voice.triage_alert":
      toast("A voice request needs your OK. It is in Work > Needs OK.", true);
      void loadWork();
      break;
    case "voice.error":
      voice.setupNotice = m.message || "Voice ran into a problem.";
      dockView.paintFeed();
      toast(voice.setupNotice, true);
      break;
  }
}
