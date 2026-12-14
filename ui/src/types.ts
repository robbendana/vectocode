export type Gear = "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive";
export type Shield = "Guarded" | "Balanced" | "Full Auto" | "Plan";
export type Scope = "global" | "project" | "local";
export type Bucket = "Needs OK" | "Active" | "Ready to Ship" | "Dismissed";

export interface Project { id: string; name: string; path?: string; defaultBranch?: string; pinned?: boolean; archived?: boolean; createdAt?: string; updatedAt?: string }
export interface Worktree { id: string; name: string; branch: string; path?: string; isMain?: boolean; locked?: boolean }
export interface Thread {
  id: string; projectId?: string | null; worktree?: string; title: string; gear: Gear; model?: string; effort?: string;
  executorModel?: string; executorEffort?: string; shieldMode?: Shield;
  provider?: string;
  parentThreadId?: string; forkedFromMessageId?: string; forkLabel?: string;
  pinned?: boolean; archived?: boolean; status?: "idle" | "running" | "waiting"; tokenCount?: number; tokenBudget?: number;
  planChecklist?: unknown[]; createdAt?: string; updatedAt?: string;
}
export interface Message { id: string; threadId?: string; role: "user" | "assistant" | "system" | "worker"; kind: string; content: string; meta?: Record<string, any>; createdAt?: string }
export interface Steer { id: string; content: string; createdAt?: string }
export interface TriageItem { id: string; reviewToken?: string; projectId?: string; threadId?: string; title: string; summary?: string; bucket: Bucket; provider?: string; worktree?: string; status?: string; note?: string; createdAt?: string }
export interface Lease { id: string; owner: string; pathPrefix: string; worktree?: string; runId?: string | null }
export interface HivePost { seq: number; author: string; body: string; createdAt?: string }
export interface PlanQuota { provider: string; label: string; status: string; fiveHourUsedPct: number | null; fiveHourRemainingPct?: number | null; fiveHourResetAt?: string | null; weeklyUsedPct: number | null; weeklyRemainingPct?: number | null; weeklyResetAt?: string | null; pacing?: string; paceNote?: string | null; detail?: string }
export interface ProviderUsage {
  provider: string; runs: number; active: number; unavailable: number;
  inputTokens: number | null; outputTokens: number | null; estimatedTokens: number | null;
}
export interface Quota {
  plans: PlanQuota[];
  byok?: { todayUsd: number | null; totalUsd: number | null };
  inference?: { asOf: string; lastDay: ProviderUsage[]; all: ProviderUsage[] } | null;
}
export interface CommandItem { name: string; aliases: string[]; category: string; args: string; description: string; source?: string; filePath?: string }
export interface Artifact { id: string; title: string; kind: string; reviewCopy?: boolean; worktree?: string | null; path?: string; content?: string; createdAt?: string; threadId?: string; projectId?: string; status?: "pending" | "approved" | "changes_requested" | "rejected"; version?: number; previewUrl?: string | null }
export type CommentKind = "thread_quote" | "file_selection" | "diff_hunk" | "artifact_pin" | "artifact_note";
export interface ReviewAnchor { page?: number; paragraph?: number; startMs?: number; endMs?: number; durationMs?: number; region?: number[] }
export interface ReviewComment {
  anchor?: ReviewAnchor | null; replyTo?: string | null; requestId?: string;
  id: string; projectId?: string | null; threadId?: string | null; worktree?: string | null; targetKind: CommentKind; artifactId?: string | null; filePath?: string | null; hunkId?: string | null;
  lineStart?: number | null; lineEnd?: number | null; quoteText?: string | null; xPct?: number | null; yPct?: number | null; viewport?: "desktop" | "phone" | null;
  pinNumber?: number | null; version?: number | null; body: string; voiceTranscript?: string | null; status: "draft" | "sent" | "resolved"; createdAt?: string; updatedAt?: string;
}
export interface DiffHunk { id: string; header: string; patch: string; staged?: boolean }
export interface DiffFile { path: string; status: string; added: number; removed: number; hunks: DiffHunk[] }
export interface Checkpoint { id: string; ref: string; sha?: string; message?: string; createdAt?: string; legacy?: boolean }
export interface Schedule { id: string; name: string; cron: string; cronTz: string; prompt: string; enabled: boolean; maxIterations?: number; runCount?: number; worktree?: string }
export interface SysInfo { os?: string; totalRamGb?: number; availableRamGb?: number; ramHeavyBuildCap?: number; activeHeavyBuilds?: number; recommendedFleetSlots?: number | null; cpuCount?: number }
export type BillingKind = "subscription" | "api" | "gateway" | "local";
export interface ProviderModel {
  id: string;
  label: string;
  role?: string;
  tier?: "flagship" | "secondary" | "orchestrator";
  billingKind?: BillingKind;
  upstreamVendor?: string;
  orchestrator?: {
    preset: string;
    planner: string;
    executor: string;
    effortManaged?: boolean;
  };
  supportedEfforts?: string[];
}
export interface Provider { id: string; name: string; kind: string; billingKind?: BillingKind; installed: boolean; authenticated: boolean; models: string[]; modelItems?: ProviderModel[] }
export interface LocalEndpoint { name: string; url: string; reachable: boolean; billingKind?: BillingKind; models: string[]; modelItems?: ProviderModel[]; ramRecommendation?: string }
export interface Secret { name: string; scope: string; projectId?: string | null; set: boolean; updatedAt?: string }
export interface ContextInfo {
  threadId?: string; model?: string; provider?: string; tokenCount: number; tokenBudget: number;
  usageSource?: "estimated" | "measured" | "unavailable";
  budgetSource?: "codex_cache" | "model_option" | "app_default";
  providerContextWindow?: number | null; running?: boolean; compactionError?: string | null;
  lastCompaction?: { id: string; reason: string; beforeTokens: number; afterTokens: number; createdAt: string } | null;
  autoCompact?: { enabled: boolean; windowPercent: number; windowTokens: number | null; effectiveCeilingTokens: number; source?: string };
  breakdown?: { rulesTokens: number; memoryTokens: number; filesTokens: number | null; toolsTokens: number | null; chatTokens: number };
  ruleEstimates?: {name:string;tokens:number}[]; availableSkills?:string[];
  loadedRules?: string[]; envVars?: { key: string; layer: string }[]; shieldMode?: string; activeWorktree?: string;
}
export interface RunToolEvent { name: string; detail: string; status: "running" | "done" | "error" }
export interface RunWorkerEvent { worker: string; provider?: string; model?: string; effort?: string; worktree?: string; status: "running" | "completed" | "failed"; summary?: string }
export interface ThreadRun {
  id: string; threadId: string; gear: Gear; provider?: string; model?: string;
  status: "running" | "completed" | "canceled" | "error";
  outputText?: string; thinkingText?: string; toolEvents?: RunToolEvent[]; workerEvents?: RunWorkerEvent[];
  tokensEstimate?: number; elapsedMs?: number; finalMessageId?: string | null; error?: string;
  startedAt?: string; finishedAt?: string;
  handoffSourceId?: string | null;
}
export interface VoiceBridge { transport: string; ready: boolean; sampleRate: number; detail: string }
export interface VoiceTurn { role: "user" | "assistant"; text: string; timestamp?: string; turnId?: string }
export interface VoiceTranscriptCard {
  sessionId: string; startedAt?: string; endedAt?: string; durationSec: number;
  summaryTitle: string; bullets: string[]; turns: VoiceTurn[];
}
export type VoiceClientAction =
  | { type: "set_gear"; gear: Gear | string }
  | { type: "open_review"; threadId?: string; projectId?: string }
  | { type: "open_browser"; url?: string }
  | { type: "inspect_screen" }
  | { type: "expand_panel"; expanded: boolean }
  | { type: "open_settings"; section?: string }
  | { type: "run_thread"; threadId?: string; prompt?: string }
  | { type: "stop_run"; threadId?: string }
  | { type: "select_project"; projectId?: string }
  | { type: string; [key: string]: unknown };
export interface GitHubRepo { fullName: string; name?: string; owner?: string; private: boolean; defaultBranch: string; htmlUrl?: string; cloneUrl?: string; description?: string | null }
export interface GitHubStatus { configured?: boolean; connected: boolean; login?: string | null; avatarUrl?: string | null; appName?: string | null; reposCount?: number; repos?: GitHubRepo[]; detail?: string }
export interface PasswordSummary { id: string; name: string; siteUrl: string; host?: string; username: string; note?: string | null; createdAt?: string; updatedAt?: string }
export interface LiveBrowserStatus { available?: boolean; running: boolean; url?: string | null; title?: string | null; canGoBack?: boolean; canGoForward?: boolean; width?: number; height?: number; dpr?: number; chromiumPath?: string | null; note?: string | null }
export interface SshHost { alias: string; hostName?: string | null; user?: string | null; port?: number | null }
export interface ConnectorField { key: string; label: string; secret: boolean; placeholder: string }
export interface ConnectorInfo { id: string; name: string; category: string; description: string; connected: boolean; status: string; account?: string | null; detail: string; fields: ConnectorField[]; actions: string[] }

