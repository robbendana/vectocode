import { acts } from "../actions";
import { ApiError, get } from "../api";
import { isPcmCapturing, setPcmAgentMuted } from "../audio-pcm";
import { loadWork, openThread, selectProject } from "../data";
import { $, icon } from "../dom";
import { initDuet } from "../duet";
import { initFieldMics } from "../field-mic";
import { initLocalVoice, localSpeaker, refreshLocalPacks } from "../local-voice";
import { initDictation, micSupported } from "../mic";
import { openExternalUrl } from "../native";
import { confirmBox } from "../overlays";
import { openWorkItem, showPanel } from "../panels";
import { cancelVoiceNote, initReviewVoice, stopVoiceReview } from "../review-voice";
import { activeThread, emit, on, persist, state, toast } from "../state";
import type { VoiceTranscriptCard } from "../types";
import { checkingVoiceDevice, initVoiceReadiness, syncVoiceReadiness } from "../voice-readiness";
import type { VoiceCaptureController, VoiceCommandTarget } from "./capture";
import { recordRecentVoice, saveVoiceKeyDirect, toggleProviderFav, type VoiceCatalogController } from "./catalog";
import type { OriginOptions } from "./client-actions";
import type { VoiceDockState, VoiceDockView } from "./dock-view";
import type { VoicePlanController } from "./plan-ui";
import { SPEAKERS, spdPct, spdText, type PlaybackChoice, type Provider, type VoiceConfig, type WorkspaceVoicePlan } from "./types";

export interface ReviewPauseState {
  sessionId: string;
  requestId: string;
  ending?: string;
  resume?: boolean;
}

export interface VoiceBindingsHost {
  voice: VoiceDockState;
  transcriptCache: Map<string, VoiceTranscriptCard>;
  dockView: VoiceDockView;
  capture: VoiceCaptureController;
  catalogUi: VoiceCatalogController;
  planUi: VoicePlanController;
  cfg(): VoiceConfig | null;
  active(): boolean;
  starting(): boolean;
  stopping(): boolean;
  ownsCall(): boolean;
  mayCapture(): boolean;
  sameOrigin(): boolean;
  isRealtimeTransport(): boolean;
  callEpoch(): number;
  ownedSession(): string | null;
  originProjectId(): string | null;
  originWorktree(): string;
  originOptions(): OriginOptions | null;
  reviewPause(): ReviewPauseState | undefined;
  playback(): PlaybackChoice | null;
  setHold(v: boolean): void;
  setPlayback(next: PlaybackChoice | null): void;
  closePlaybackMenu(focus?: boolean): void;
  visibleVoicePlan(): WorkspaceVoicePlan | null;
  openDock(): void;
  closeDock(): void;
  haltVoiceInput(): void;
  startSession(): Promise<void>;
  stopSession(): Promise<void>;
  bargeIn(auto?: boolean): void;
  stopSpeaking(recordDecay?: boolean): void;
  resumeListening(): void;
  connectWs(): void;
  hasWsSocket(): boolean;
  sendWsJson(payload: Record<string, unknown>): boolean;
  pauseForReview(id: string): boolean;
  releaseReview(id: string, canceled: boolean): void;
  refreshVoice(): Promise<void>;
  refreshSnapshot(): Promise<void>;
  refreshVoiceCatalog(providerOverride?: Provider, force?: boolean): Promise<void>;
  saveVoiceConfig(patch: Record<string, unknown>): Promise<boolean>;
  resetVoiceSettingsDraft(): void;
  dispatch(text: string, target?: VoiceCommandTarget): Promise<boolean>;
  paint(): void;
}

export function bindVoiceEvents(host: VoiceBindingsHost): () => Promise<void> {
  const { voice, dockView, capture, catalogUi, planUi } = host;

  initReviewVoice({
    active: () => host.active() || host.starting() || host.stopping(),
    session: () => (host.ownsCall() ? host.ownedSession() : null),
    source: () => {
      const c = host.cfg();
      if (!c || !(c.localWhisperReady ?? c.keychainConfigured?.local_whisper_piper)) return null;
      return c.localVoiceSource === "built_in" ? "whisper" : "local";
    },
    listening: () => host.mayCapture() && (voice.recOn || (voice.pcmOn && isPcmCapturing())),
    matches: (target) =>
      host.sameOrigin() &&
      state.view === "chat" &&
      target.threadId === state.threadId &&
      (target.projectId || "default") === (state.projectId || "default") &&
      target.worktree === state.worktree &&
      !!activeThread() &&
      !activeThread()?.archived &&
      state.model === host.originOptions()?.model,
    pause: (id) => host.pauseForReview(id),
    release: (id, canceled) => host.releaseReview(id, canceled),
  });
  initLocalVoice(() => host.cfg(), (p) => host.saveVoiceConfig(p), () => host.refreshVoice(), () => host.active());
  on("nav", () => {
    if (state.view === "settings") void refreshLocalPacks();
  });
  initDuet(() => host.cfg(), () => host.active() || host.starting() || host.stopping());
  initFieldMics();
  initDictation(() => host.cfg(), () => host.active() || host.starting() || host.stopping() || checkingVoiceDevice());
  initVoiceReadiness(() => !!(host.active() || host.starting() || host.stopping() || voice.recOn || voice.pcmOn));
  on("nav", syncVoiceReadiness);
  on("voice", () => {
    host.paint();
    document.dispatchEvent(new CustomEvent("vc-voice"));
  });
  on("vault", () => {
    void host.refreshVoice();
  });
  on("nav", () => host.paint());
  on("thread", () => host.paint());
  on("rp", () => host.paint());
  on("composer", () => planUi.renderBanner());

  const resetPosition = () => {
    voice.bubblePos = null;
    for (const el of [dockView.dock(), dockView.bubble()]) if (el) dockView.positionDock(el);
    if (voice.speedPop) catalogUi.alignPlaybackMenu();
  };
  window.addEventListener("resize", resetPosition);
  window.addEventListener(
    "scroll",
    (ev) => {
      if (!voice.speedPop) return;
      if (ev.target instanceof Element && ev.target.closest(".vd-speed-pop")) return;
      catalogUi.alignPlaybackMenu();
    },
    true,
  );
  acts["voice-reset-dock"] = (_button, event) => {
    if (event instanceof MouseEvent && event.detail && dockView.isDragSuppressed()) return;
    resetPosition();
  };
  acts["voice-open"] = () => host.openDock();
  acts["voice-fallback-consent"] = () => {
    if (!capture.offerBrowser || !host.mayCapture() || !micSupported() || host.cfg()?.provider === "local_whisper_piper") return;
    capture.offerBrowser = false;
    voice.setupNotice = "";
    capture.startRec();
    host.paint();
  };
  acts["voice-close"] = () => host.closeDock();
  window.speechSynthesis?.addEventListener?.("voiceschanged", () => {
    const provider = host.cfg()?.provider;
    if (provider && catalogUi.usesBrowserVoices(provider)) void host.refreshVoiceCatalog(provider, true);
  });
  acts["voice-toggle"] = () => (host.active() || host.starting() ? void host.stopSession() : void host.startSession());
  window.addEventListener("pagehide", () => {
    const sessionId = host.ownedSession();
    host.haltVoiceInput();
    if (sessionId && !state.demo) {
      void fetch("/api/voice/session/stop", {
        method: "POST",
        keepalive: true,
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ sessionId }),
      }).catch((err) => console.warn("[voice] pagehide stop request:", err));
    }
  });
  acts["voice-bubble-expand"] = () => {
    voice.bubbleExpanded = !voice.bubbleExpanded;
    host.paint();
  };
  acts["voice-plan-show"] = (button) => {
    const plan = host.visibleVoicePlan();
    if (!plan || plan.planId !== button.dataset.planId) return;
    planUi.rememberPanel();
    state.rpExpanded = false;
    showPanel("voice");
  };
  acts["voice-plan-question"] = async (button) => {
    const plan = host.visibleVoicePlan();
    if (!plan || plan.planId !== button.dataset.planId || voice.busy || !host.sameOrigin() || !state.live || state.demo) return;
    if (planUi.getEdit()) {
      document.getElementById("voice-step-text")?.focus();
      return;
    }
    const query = {
      blocked: "What's blocked?",
      read: "Read my plan",
      undo: "Undo that edit",
      progress: "Read progress",
    }[button.dataset.query || ""];
    if (!query) return;
    await host.dispatch(query, { ...capture.commandTarget(), triageItemId: undefined, reviewToken: undefined });
  };
  acts["voice-plan-edit"] = async (button) => {
    const plan = host.visibleVoicePlan();
    const step = plan?.steps.find((s) => s.id === button.dataset.step);
    if (!plan || plan.phase !== "review" || plan.planId !== button.dataset.planId || !step || voice.busy) return;
    const modeVal = button.dataset.mode;
    const currentEdit = planUi.getEdit();
    if (!modeVal) {
      if (currentEdit) return;
      planUi.setEdit({ planId: plan.planId, step: step.id, text: step.prompt });
      emit("rp");
      document.querySelector<HTMLTextAreaElement>("#voice-step-text")?.select();
      return;
    }
    if (currentEdit?.planId !== plan.planId || currentEdit.step !== step.id) return;
    if (modeVal === "save") {
      const text = currentEdit.text.trim();
      if (!text) {
        document.getElementById("voice-step-text")?.focus();
        return;
      }
      if (text !== step.prompt) {
        const target = { ...capture.commandTarget(), triageItemId: undefined, reviewToken: undefined };
        if (!(await host.dispatch(`Change step ${step.id} to ${text}`, target))) return;
        if (host.visibleVoicePlan()?.planId === plan.planId) return;
      }
    }
    planUi.setEdit(null);
    emit("rp");
    document.querySelector<HTMLElement>(`[data-act="voice-plan-edit"][data-step="${CSS.escape(step.id)}"]`)?.focus();
  };
  acts["voice-plan-refresh"] = (button) => planUi.control(button, "refresh");
  acts["voice-plan-apply"] = (button) => planUi.control(button, "apply");
  acts["voice-plan-cancel"] = (button) => planUi.control(button, "cancel");
  acts["voice-plan-choose"] = (button) => planUi.control(button, "choose");
  acts["voice-plan-open"] = async (button) => {
    const plan = host.visibleVoicePlan();
    if (plan && plan.planId === button.dataset.planId) await planUi.openTarget(plan, button.dataset.id ?? "");
  };
  acts["voice-plan-fleet"] = (button) => planUi.reviewFleetStep(button);
  acts["voice-plan-decision"] = async (button) => {
    const plan = host.visibleVoicePlan();
    const step = plan?.steps.find((s) => s.id === button.dataset.step);
    if (!plan || plan.planId !== button.dataset.planId || !step?.reviewId || step.threadId !== button.dataset.id || !host.ownsCall()) return;
    await planUi.openTarget(plan, step.threadId);
    await loadWork();
    if (plan !== host.visibleVoicePlan() || state.threadId !== step.threadId) return;
    const item = state.triage.find(
      (row) =>
        row.id === step.reviewId &&
        row.status === "pending" &&
        row.threadId === step.threadId &&
        row.projectId === step.projectId &&
        row.worktree === step.worktree,
    );
    if (!item) {
      toast("That request has changed. Refresh the plan before reviewing it.", true);
      return;
    }
    openWorkItem(item.id);
  };

  const returnToVoiceHome = async () => {
    if (!host.ownsCall()) {
      toast("Microphone off in this window.");
      return;
    }
    const id = voice.originThreadId,
      project = host.originProjectId(),
      checkout = host.originWorktree();
    const epoch = host.callEpoch();
    const thread = state.threads.find((t) => t.id === id);
    if (
      (id && (!thread || thread.archived || (thread.worktree || "main") !== checkout || (thread.projectId || "default") !== (project || "default"))) ||
      (project && !state.projects.some((p) => p.id === project && !p.archived))
    ) {
      toast("The original chat is unavailable.", true);
      return;
    }
    voice.collapsed = false;
    resetPosition();
    state.view = "chat";
    state.rpExpanded = false;
    document.body.classList.remove("m-sb", "m-rp");
    emit("outputs-exit-big");
    if (id && !host.sameOrigin()) await openThread(id);
    else if (!id && !host.sameOrigin()) {
      const expectedThread = project === state.projectId ? state.threadId : null;
      await selectProject(project);
      if (epoch !== host.callEpoch() || state.threadId !== expectedThread || state.projectId !== project || state.view !== "chat") return;
      if (checkout !== "main" && !state.worktrees.some((w) => w.name === checkout)) {
        toast("The original chat is unavailable.", true);
        return;
      }
      if (state.worktree !== checkout) {
        state.worktree = checkout;
        emit("worktree-reset");
      }
      await openThread(null);
    }
    if (epoch === host.callEpoch() && host.sameOrigin()) {
      emit("nav", "rp");
      dockView.dock()?.querySelector<HTMLElement>('[data-act="voice-collapse"]')?.focus({ preventScroll: true });
    }
  };

  acts["voice-plan-home"] = async (button) => {
    const plan = host.visibleVoicePlan();
    if (plan && plan.planId === button.dataset.planId) await returnToVoiceHome();
  };
  acts["voice-return-origin"] = () => returnToVoiceHome();
  acts["voice-start"] = () => void host.startSession();
  acts["voice-stop"] = () => void host.stopSession();
  acts["voice-barge"] = () => {
    if (host.ownsCall()) host.bargeIn();
  };
  acts["voice-mute"] = () => {
    voice.speakerOn = !voice.speakerOn;
    setPcmAgentMuted(!voice.speakerOn);
    if (!voice.speakerOn) host.stopSpeaking();
    host.paint();
  };
  acts["voice-mute-mic"] = () => {
    if (!host.ownsCall() || state.demo) return;
    const pause = host.reviewPause();
    if (pause) {
      if (pause.ending) {
        pause.resume = true;
        if (!host.hasWsSocket()) host.connectWs();
        else host.sendWsJson({ type: pause.ending, sessionId: pause.sessionId, requestId: pause.requestId });
      } else {
        cancelVoiceNote();
        stopVoiceReview();
      }
      return;
    }
    if (voice.micMuted) {
      host.resumeListening();
      return;
    }
    voice.micMuted = true;
    host.setHold(false);
    if (voice.pcmOn) host.sendWsJson({ type: "audio_commit", ...capture.commandTarget() });
    capture.stopAudioInput();
    host.paint();
  };
  acts["voice-speed-pop"] = (_b, ev) => {
    ev.stopPropagation();
    if (voice.speedPop) {
      host.closePlaybackMenu();
      return;
    }
    const c = host.cfg();
    if (!c || !host.ownsCall()) return;
    host.setPlayback({ provider: c.provider, speed: c.speed, speaker: c.speaker, saving: false, failed: false });
    voice.speedPop = true;
    if (catalogUi.catalog?.provider !== c.provider || !catalogUi.catalog.voices.length) void host.refreshVoiceCatalog(c.provider, true);
    host.paint();
    document.getElementById("voice-live-speed")?.focus({ preventScroll: true });
  };
  acts["voice-speed-set"] = async () => {
    const choice = host.playback(),
      c = host.cfg();
    if (!choice || choice.saving || !c || choice.provider !== c.provider || !host.ownsCall()) return;
    const patch: { speaker?: string; speed?: number } = {};
    if (choice.speed !== c.speed) patch.speed = choice.speed;
    if (choice.speaker !== c.speaker) {
      if (catalogUi.catalog?.provider !== c.provider || !catalogUi.catalog.voices.some((v) => v.id === choice.speaker)) return;
      patch.speaker = choice.speaker;
    }
    if (!Object.keys(patch).length) {
      host.closePlaybackMenu();
      return;
    }
    choice.saving = true;
    choice.failed = false;
    host.paint();
    const saved = await host.saveVoiceConfig(patch);
    if (host.playback() !== choice) return;
    if (saved && host.cfg()?.provider === choice.provider && host.cfg()?.speaker === choice.speaker && host.cfg()?.speed === choice.speed) {
      host.closePlaybackMenu();
      toast(
        state.demo
          ? "Updated this demo session."
          : host.isRealtimeTransport() && patch.speaker
            ? "The new voice starts on your next call."
            : "Voice settings saved.",
      );
    } else {
      choice.saving = false;
      choice.failed = true;
      host.paint();
      document.getElementById("voice-live-speed")?.focus({ preventScroll: true });
    }
  };
  acts["voice-speed-preset"] = async (button) => {
    const choice = host.playback(),
      c = host.cfg();
    const speed = Number(button.dataset.speed);
    if (!choice || choice.saving || !c || choice.provider !== c.provider || !host.ownsCall() || !Number.isFinite(speed)) return;
    choice.speed = speed;
    const input = document.getElementById("voice-live-speed") as HTMLInputElement | null;
    if (input) {
      input.value = String(speed);
      input.setAttribute("aria-valuetext", spdText(speed));
      const tr = input.closest<HTMLElement>(".vsp-range");
      if (tr) tr.style.setProperty("--pct", `${spdPct(speed).toFixed(1)}%`);
    }
    const read = document.getElementById("vd-spd-read");
    if (read) read.textContent = spdText(speed);
    const speakerChanged = button.dataset.mini !== "1" && choice.speaker !== c.speaker;
    if (!speakerChanged) await (acts["voice-speed-set"] as any)();
    else host.paint();
  };
  acts["voice-collapse"] = (button) => {
    const restoreFocus = document.activeElement === button;
    resetPosition();
    voice.collapsed = !voice.collapsed;
    voice.speedPop = false;
    host.paint();
    if (restoreFocus) dockView.dock()?.querySelector<HTMLElement>('[data-act="voice-collapse"]')?.focus();
  };
  acts["open-transcript"] = async (b) => {
    const sid = b.dataset.sessionId!;
    const thread = state.threadId,
      project = state.projectId;
    let card: VoiceTranscriptCard | null = host.transcriptCache.get(sid) ?? null;
    try {
      const r = await get<any>(`/api/voice/sessions/${encodeURIComponent(sid)}/transcript`);
      if (r?.transcriptCard?.sessionId === sid) card = r.transcriptCard;
      else if (r?.sessionId === sid) card = r;
    } catch (err) {
      console.warn("[voice] fetch session transcript fallback:", err);
    }
    if (thread !== state.threadId || project !== state.projectId || state.view !== "chat") return;
    if (!card) {
      const m = [...state.messages, ...state.notes].find((x) => x.kind === "voice_transcript" && x.meta?.transcriptCard?.sessionId === sid);
      card = m?.meta?.transcriptCard ?? null;
    }
    if (!card) {
      toast("Transcript is not available yet.", true);
      return;
    }
    host.transcriptCache.set(card.sessionId, card);
    state.transcriptViewer = card;
    state.view = "chat";
    state.rpOpen = true;
    persist();
    document.body.classList.remove("rp-closed");
    emit("nav", "rp");
    document.body.classList.add("m-rp");
  };
  document.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    if (voice.speedPop && !target.closest(".vd-speed-host")) host.closePlaybackMenu(false);
    if (catalogUi.voiceLangOpen && !target.closest(".sv-lang-host")) {
      catalogUi.voiceLangOpen = false;
      catalogUi.voiceLangQuery = "";
      catalogUi.syncLangHostDom();
    }
  });
  acts["voice-tab"] = (b) => {
    const next = b.dataset.tab as "featured" | "favorites" | "all";
    if (!next || next === catalogUi.voiceTab) return;
    catalogUi.voiceTab = next;
    catalogUi.voicePageSize = 30;
    emit("settings");
  };
  acts["voice-lang-toggle"] = (_b, ev) => {
    ev.stopPropagation();
    catalogUi.voiceLangOpen = !catalogUi.voiceLangOpen;
    if (!catalogUi.voiceLangOpen) catalogUi.voiceLangQuery = "";
    catalogUi.syncLangHostDom();
    if (catalogUi.voiceLangOpen) document.getElementById("voice-lang-search")?.focus({ preventScroll: true });
  };
  acts["voice-lang-pick"] = (b) => {
    catalogUi.voiceLangFilter = b.dataset.lang || "all";
    catalogUi.voiceLangOpen = false;
    catalogUi.voiceLangQuery = "";
    catalogUi.voicePageSize = 30;
    emit("settings");
    document.getElementById("voice-lang-filter")?.focus({ preventScroll: true });
  };
  acts["voice-family"] = (b) => {
    catalogUi.voiceFamily = b.dataset.v || "all";
    catalogUi.voicePageSize = 30;
    emit("settings");
  };
  acts["voice-gender"] = (b) => {
    catalogUi.voiceGender = b.dataset.v || "all";
    catalogUi.voicePageSize = 30;
    emit("settings");
  };
  acts["voice-search-clear"] = () => {
    catalogUi.voiceSearch = "";
    catalogUi.voicePageSize = 30;
    emit("settings");
    document.getElementById("voice-search")?.focus({ preventScroll: true });
  };
  acts["voice-pick"] = async (b) => {
    const c = host.cfg();
    const id = b.dataset.v || "";
    if (!c || !id || id === c.speaker) return;
    recordRecentVoice(c.provider, id);
    catalogUi.syncSelectionDom(id);
    await host.saveVoiceConfig({ speaker: id });
  };
  acts["voice-fav"] = (b) => {
    const c = host.cfg();
    const id = b.dataset.v || "";
    if (!c || !id) return;
    toggleProviderFav(c.provider, id);
    emit("settings");
  };
  acts["voice-preview"] = (b) => {
    const id = b.dataset.v || "";
    if (id) void catalogUi.previewVoice(id);
  };
  acts["voice-show-more"] = (b) => {
    const playback = host.playback();
    if (b.dataset.scope === "pop") {
      catalogUi.popVoicePageSize += 30;
      const c = host.cfg();
      const list = document.getElementById("voice-live-speaker");
      if (c && list && playback) {
        const voices = catalogUi.catalog?.provider === c.provider ? catalogUi.catalog.voices : [];
        const scrollTop = list.scrollTop;
        list.innerHTML = catalogUi.playbackVoiceItemsHtml(voices, playback);
        list.scrollTop = scrollTop;
      }
      return;
    }
    catalogUi.voicePageSize += 30;
    catalogUi.refreshBrowserDom();
  };
  acts["voice-coordinator-setting"] = async (b) => {
    const c = host.cfg();
    if (!c || host.active() || c.provider === "local_whisper_piper") return;
    b.setAttribute("disabled", "");
    try {
      await host.saveVoiceConfig({ expectedProvider: c.provider, workspaceCoordinator: !c.workspaceCoordinator });
    } finally {
      emit("settings");
    }
  };
  acts["voice-duplex-setting"] = async (b) => {
    const d = b.getAttribute("aria-checked") !== "true";
    if (b.getAttribute("aria-busy") === "true") return;
    b.setAttribute("aria-busy", "true");
    await host.saveVoiceConfig({ duplex: d });
    b.removeAttribute("aria-busy");
  };
  acts["voice-refresh"] = () => void host.refreshSnapshot();
  acts["voice-send"] = async () => {
    const text = voice.draft;
    if (!text.trim() || voice.busy || !host.ownsCall() || !host.sameOrigin() || state.view !== "chat" || voice.collapsed) return;
    const epoch = host.callEpoch();
    if ((await host.dispatch(text.trim())) && epoch === host.callEpoch() && voice.draft === text) {
      voice.draft = "";
      host.paint();
    }
  };
  acts["voice-settings"] = () => {
    if (voice.speedPop) host.closePlaybackMenu(false);
    state.view = "settings";
    state.settingsSection = "voice";
    emit("nav");
  };
  acts["voice-provider"] = async (b) => {
    const p = b.dataset.v as Provider;
    const before = host.cfg()?.provider;
    if (p === before || catalogUi.voiceKeyBusy || host.starting() || host.stopping()) return;
    if (host.active()) {
      const session = host.ownedSession();
      if (!host.ownsCall()) {
        toast("End voice in the window that started the call before switching providers.", true);
        return;
      }
      if (
        !(await confirmBox(
          "End the current voice call?",
          "Switching providers ends this call and stops the microphone. Start another call when you’re ready.",
          "End and switch",
        ))
      ) {
        return;
      }
      if (session !== host.ownedSession() || !host.ownsCall() || state.view !== "settings") return;
      await host.stopSession();
      if (host.active() || host.cfg()?.provider !== before || state.view !== "settings") return;
    }
    host.resetVoiceSettingsDraft();
    const c = host.cfg();
    const speaker = p === "local_whisper_piper" && c ? localSpeaker(c) : SPEAKERS[p][0];
    if (await host.saveVoiceConfig({ provider: p, speaker })) emit("settings");
  };
  acts["voice-open-url"] = async (b) => {
    const url = b.dataset.url;
    if (!url) return;
    await openExternalUrl(url);
    toast("Opened key page in your browser—copy your key and paste it back here.");
    $<HTMLInputElement>("#voice-inline-key")?.focus();
  };
  acts["voice-inline-key-save"] = async (b) => {
    const envName = b.dataset.env ?? "";
    const inp = $<HTMLInputElement>("#voice-inline-key");
    const val = (inp?.value ?? catalogUi.voiceKeyDraft).trim();
    if (!envName || catalogUi.voiceKeyBusy) return;
    if (!val) {
      toast("Paste your API key first.", true);
      inp?.focus();
      return;
    }
    catalogUi.voiceKeyBusy = true;
    catalogUi.voiceKeyError = "";
    emit("settings");
    try {
      await saveVoiceKeyDirect(envName, val);
      catalogUi.voiceKeyDraft = "";
      if (inp) inp.value = "";
      await host.refreshVoice();
      await host.refreshVoiceCatalog(host.cfg()?.provider, true);
      emit("vault");
      toast(state.demo ? "Demo key saved." : "Key saved. Start a call to check voice access.");
    } catch (e) {
      catalogUi.voiceKeyError =
        e instanceof ApiError && e.status === 0
          ? "Reconnect the engine and save again."
          : "Couldn’t save the key. Check your keychain and try again.";
      toast(catalogUi.voiceKeyError, true);
    } finally {
      catalogUi.voiceKeyBusy = false;
      emit("settings");
    }
  };
  document.addEventListener(
    "keydown",
    (e) => {
      const id = (e.target as HTMLElement)?.id;
      const provider = (e.target as HTMLElement)?.closest<HTMLButtonElement>('[data-act="voice-provider"]');
      if (provider && ["ArrowRight", "ArrowDown", "ArrowLeft", "ArrowUp", "Home", "End"].includes(e.key)) {
        e.preventDefault();
        const options = Array.from(provider.parentElement!.querySelectorAll<HTMLButtonElement>("button"));
        const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : -1;
        const next =
          e.key === "Home"
            ? options[0]
            : e.key === "End"
              ? options.at(-1)!
              : options[(options.indexOf(provider) + options.length + step) % options.length];
        next.focus();
        next.click();
        return;
      }
      if (e.key === "Escape" && voice.speedPop) {
        e.preventDefault();
        e.stopPropagation();
        host.closePlaybackMenu();
      } else if (e.key === "Escape" && catalogUi.voiceLangOpen) {
        e.preventDefault();
        e.stopPropagation();
        catalogUi.voiceLangOpen = false;
        catalogUi.voiceLangQuery = "";
        catalogUi.syncLangHostDom();
        document.getElementById("voice-lang-filter")?.focus({ preventScroll: true });
      } else if (e.key === "Enter" && id === "voice-in" && !e.isComposing && !e.repeat) {
        e.preventDefault();
        (acts["voice-send"] as any)();
      } else if (e.key === "Enter" && id === "voice-inline-key" && !e.isComposing && !e.repeat) {
        e.preventDefault();
        document.querySelector<HTMLElement>('[data-testid="voice-inline-key-save"]')?.click();
      }
    },
    true,
  );
  document.addEventListener("change", (e) => {
    const t = e.target as HTMLInputElement;
    const playback = host.playback();
    if (t.name === "voice-live-speaker" || t.id === "voice-live-speed") {
      if (playback && !playback.saving) {
        if (t.name === "voice-live-speaker") playback.speaker = t.value;
        else playback.speed = Number(t.value);
      }
      return;
    }
    const k = t.dataset?.vcfg;
    if (!k) return;
    const value = k === "speed" ? Number(t.value) : t.value;
    const c = host.cfg();
    if (k === "speaker" && typeof value === "string" && c) recordRecentVoice(c.provider, value);
    const address = ["localWhisperUrl", "localPiperUrl", "localKokoroUrl"].includes(k);
    const installing = k === "localVoiceSource" && value === "built_in";
    void host.saveVoiceConfig({
      [k]: value,
      ...(address ? { localVoiceSource: "http" } : installing ? { localTtsEngine: "kokoro" } : {}),
    });
  });
  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    const edit = planUi.getEdit();
    if (t.id === "voice-step-text" && edit) {
      if (t.closest<HTMLElement>("[data-voice-step]")?.dataset.voiceStep === edit.step && edit.planId === host.visibleVoicePlan()?.planId) {
        edit.text = t.value;
      }
      return;
    }
    if (t.id === "voice-in") {
      voice.draft = t.value;
      const send = dockView.dock()?.querySelector<HTMLButtonElement>('[data-act="voice-send"]');
      if (send) send.disabled = voice.busy || !voice.draft.trim();
      return;
    }
    if (t.id === "voice-inline-key") {
      catalogUi.voiceKeyDraft = t.value;
      return;
    }
    if (t.id === "voice-search") {
      catalogUi.voiceSearch = t.value;
      catalogUi.voicePageSize = 30;
      const c = host.cfg();
      if (!c) return;
      const box = document.getElementById("voice-browser-results");
      if (box) {
        const data = catalogUi.buildBrowserData(c, t.value);
        box.innerHTML = catalogUi.browserResultsHtml(c, data);
        const wrap = t.parentElement;
        const existingClear = wrap?.querySelector<HTMLButtonElement>(".sv-search-clear");
        if (t.value && wrap && !existingClear) {
          wrap.insertAdjacentHTML(
            "beforeend",
            `<button type="button" class="sv-search-clear" data-act="voice-search-clear" aria-label="Clear search">${icon("x", 13)}</button>`,
          );
        } else if (!t.value && existingClear) {
          existingClear.remove();
        }
      }
      return;
    }
    if (t.id === "voice-lang-search") {
      catalogUi.voiceLangQuery = t.value;
      const c = host.cfg();
      const list = document.getElementById("voice-lang-list");
      if (c && list) list.innerHTML = catalogUi.langListHtml(catalogUi.buildBrowserData(c));
      return;
    }
    if (t.id === "voice-pop-search") {
      catalogUi.popVoiceSearch = t.value;
      catalogUi.popVoicePageSize = 30;
      const c = host.cfg();
      const list = document.getElementById("voice-live-speaker");
      const playback = host.playback();
      if (c && list && playback) {
        const voices = catalogUi.catalog?.provider === c.provider ? catalogUi.catalog.voices : [];
        list.innerHTML = catalogUi.playbackVoiceItemsHtml(voices, playback);
      }
      return;
    }
    if (t.dataset?.vcfg === "speed") {
      const val = Number(t.value);
      const playback = host.playback();
      if (t.id === "voice-live-speed" && playback && !playback.saving) playback.speed = val;
      if (t.id === "sv-speed") {
        const l = document.getElementById("voice-speed-val");
        if (l) l.textContent = spdText(val);
        t.setAttribute("aria-valuetext", spdText(val));
        return;
      }
      const r = document.getElementById("vd-spd-read");
      if (r) r.textContent = spdText(val);
      t.setAttribute("aria-valuetext", spdText(val));
      const tr = t.closest<HTMLElement>(".vsp-range");
      if (tr) tr.style.setProperty("--pct", `${spdPct(val).toFixed(1)}%`);
      const pop = t.closest<HTMLElement>(".vd-speed-pop");
      pop?.querySelectorAll<HTMLButtonElement>(".vsp-preset").forEach((btn) => {
        const match = Math.abs(Number(btn.dataset.speed) - val) < 0.001;
        btn.classList.toggle("is-active", match);
        btn.setAttribute("aria-current", match ? "true" : "false");
      });
    }
  });

  return returnToVoiceHome;
}
