import type { KokoroTier } from "../local-voice";
import type { Gear, VoiceBridge, VoiceClientAction } from "../types";

export type Provider = "gemini_live" | "openai_realtime" | "xai_realtime" | "local_whisper_piper";
export type SState = "idle" | "listening" | "thinking" | "speaking" | "interrupted";

export interface VoiceConfig {
  enabled: boolean;
  provider: Provider;
  duplex: boolean;
  workspaceCoordinator?: boolean;
  speaker: string;
  speed: number;
  localWhisperUrl: string;
  localPiperUrl: string;
  keychainConfigured: Record<string, boolean>;
  localVoiceSource?: "built_in" | "http";
  localTtsEngine?: "piper" | "kokoro" | "kitten";
  localKittenReady?: boolean;
  localKokoroUrl?: string;
  localKokoroSpeaker?: string;
  localPackSpeaker?: string;
  localPiperSpeaker?: string;
  localWhisperReady?: boolean;
  localKokoroReady?: boolean;
  localPiperReady?: boolean;
  kokoroTier?: KokoroTier;
  localOnlyDictation?: boolean;
  readRepliesAfterDictation?: boolean;
}

export interface VoiceStatus {
  config: VoiceConfig;
  state: {
    active: boolean;
    sessionId: string | null;
    activeSpeaker?: string | null;
    sessionState: SState;
    activeProjectId: string | null;
    lastTranscript: string;
    lastReply: string;
    bargeInCount: number;
  };
  bridge?: VoiceBridge;
}

export interface WorkspaceVoiceStep {
  id: string;
  action: string;
  projectId: string;
  project: string;
  threadId: string;
  title: string;
  worktree: string;
  provider: string;
  model: string;
  shieldMode: string;
  runId?: string;
  agent?: string;
  prompt: string;
  status: string;
  previousPrompt?: string;
  reviewId?: string;
  gear?: Gear;
  independentReview?: boolean;
  choices?: { threadId: string; title: string; project: string; worktree: string }[];
}

export interface WorkspaceVoicePlan {
  sessionId: string;
  planId: string;
  phase: "briefing" | "choose" | "review" | "result" | "canceled";
  summary: string;
  steps: WorkspaceVoiceStep[];
  isChecked?: boolean;
}

export interface Snapshot {
  projects: {
    id: string;
    name: string;
    activeThreads: number;
    needsOkCount: number;
    activeWorkersCount: number;
    readyToShipCount: number;
  }[];
  needsOkCount: number;
  activeWorkersCount: number;
  readyToShipCount: number;
  quotas?: { plans: any[] };
  spokenSummary: string;
}

export interface Result {
  userTurnId?: string;
  userCreatedAt?: string;
  replyTurnId?: string;
  replyCreatedAt?: string;
  transcript?: string;
  action: string;
  spokenResponse: string;
  threadId?: string;
  triageItem?: { title?: string } | null;
  clientAction?: VoiceClientAction | null;
  client_action?: VoiceClientAction | null;
  steered?: boolean;
}

export interface VoiceOption {
  id: string;
  name: string;
  gender: string;
  languageCode: string;
  accent: string;
  style: string;
  classic: boolean;
}

export interface VoiceCatalog {
  provider: Provider;
  model: string;
  source: string;
  voices: VoiceOption[];
  languages: string[];
}

export type DockPosition = { left: number; top: number };
export type VoiceSpeaker = "you" | "coordinator";

export interface Caption {
  who: VoiceSpeaker;
  text: string;
  turnId: string;
  createdAt: string;
  interim: boolean;
}

export interface PlaybackChoice {
  provider: Provider;
  speaker: string;
  speed: number;
  saving: boolean;
  failed: boolean;
}

export const PROVIDERS: [Provider, string][] = [
  ["gemini_live", "Gemini 4 Live"],
  ["openai_realtime", "OpenAI Realtime"],
  ["xai_realtime", "xAI Realtime"],
  ["local_whisper_piper", "Local Whisper"],
];

export const SPEAKERS: Record<Provider, string[]> = {
  gemini_live: [
    "Kore", "Puck", "Charon", "Aoede", "Fenrir", "Sulafat", "Zephyr", "Leda", "Orus", "Achernar",
    "Achird", "Algenib", "Algieba", "Alnilam", "Autonoe", "Callirrhoe", "Despina", "Enceladus",
    "Erinome", "Gacrux", "Iapetus", "Laomedeia", "Pulcherrima", "Rasalgethi", "Sadachbia",
    "Sadaltager", "Schedar", "Umbriel", "Vindemiatrix", "Zubenelgenubi",
  ],
  openai_realtime: ["alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse", "marin", "cedar"],
  xai_realtime: ["eve", "ara", "rex", "sal", "leo"],
  local_whisper_piper: ["en_US-amy-medium", "en_US-ryan-medium", "es_ES-davefx-medium", "es_MX-claude-high"],
};

export const SPEED_PRESETS = [0.75, 1, 1.25, 1.5, 1.75] as const;

export const fmtClock = (d = new Date()) =>
  d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit", hour12: true });
export const fmtTimer = (sec: number) => `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;
export const fmtMinSec = (sec: number) => `${Math.floor(sec / 60)}m ${String(sec % 60).padStart(2, "0")}s`;
export const spdPct = (v: number): number => Math.max(0, Math.min(100, ((v - 0.75) / 1.0) * 100));
export const spdText = (v: number): string => `${Number(v).toFixed(2).replace(/\.?0+$/, "")}×`;
