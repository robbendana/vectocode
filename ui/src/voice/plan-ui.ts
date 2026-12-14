import { get, post } from "../api";
import { loadThreads, loadWork, openThread, refreshMessages } from "../data";
import { esc, icon } from "../dom";
import { previewVoiceFleet } from "../fleet";
import { emit, state, toast, type RpTab } from "../state";
import { fleetResult, voicePlanHtml, type VoiceStepEdit } from "../voice-plan";
import type { Snapshot, WorkspaceVoicePlan } from "./types";

export interface PlanHost {
  ownsCall(): boolean;
  ownedSession(): string | null;
  sameOrigin(): boolean;
  originThreadTitle(): string;
  isBusy(): boolean;
  setBusy(busy: boolean): void;
  wsOk(): boolean;
  isRealtime(): boolean;
  isStageExpanded(): boolean;
  getWorkspace(): WorkspaceVoicePlan | null;
  setWorkspace(plan: WorkspaceVoicePlan | null): void;
  getSnapshot(): Snapshot | null;
  pushCoordinator(text: string, details: { turnId?: string; createdAt?: string; sessionId?: string }): void;
  speakLocal(text: string): void;
  paint(): void;
}

export class VoicePlanController {
  private planEdit: VoiceStepEdit | null = null;
  private previousPanel: { tab: RpTab; open: boolean } | null = null;
  private progressTimer: number | undefined;
  private openingFleet = false;
  private announcedPlanId = "";
  private host: PlanHost;

  constructor(host: PlanHost) {
    this.host = host;
  }

  getEdit(): VoiceStepEdit | null {
    return this.planEdit;
  }

  setEdit(edit: VoiceStepEdit | null): void {
    this.planEdit = edit;
  }

  visiblePlan(): WorkspaceVoicePlan | null {
    const plan = this.host.getWorkspace();
    const sid = this.host.ownedSession();
    return this.host.ownsCall() && plan?.sessionId === sid ? plan : null;
  }

  rememberPanel(): void {
    if (state.rpTab !== "voice") {
      this.previousPanel = { tab: state.rpTab, open: state.rpOpen };
    }
  }

  reset(restorePanel: boolean): void {
    clearTimeout(this.progressTimer);
    this.progressTimer = undefined;
    this.planEdit = null;
    this.announcedPlanId = "";
    if (restorePanel && state.rpTab === "voice") {
      state.rpTab = this.previousPanel?.tab ?? "work";
      state.rpOpen = this.previousPanel?.open ?? true;
      document.body.classList.toggle("rp-closed", !state.rpOpen);
    }
    this.previousPanel = null;
    this.renderBanner();
  }

  renderPanel(el: HTMLElement): void {
    const plan = this.visiblePlan();
    if (!plan) {
      el.replaceChildren();
      return;
    }
    const focus = el.contains(document.activeElement) ? (document.activeElement as HTMLElement) : null;
    el.innerHTML = voicePlanHtml(
      plan,
      this.planEdit,
      this.host.originThreadTitle(),
      this.host.sameOrigin(),
      this.host.getSnapshot(),
    );
    if (!focus?.dataset.act) return;
    const { act, id, step, mode } = focus.dataset;
    const next = Array.from(el.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) =>
        button.dataset.act === act &&
        button.dataset.step === step &&
        button.dataset.id === id &&
        button.dataset.mode === mode,
    );
    next?.focus({ preventScroll: true });
  }

  reveal(): void {
    const plan = this.visiblePlan();
    if (!plan) return;
    if (this.planEdit?.planId !== plan.planId) this.planEdit = null;
    const pendingReview = plan.phase === "review" || plan.phase === "choose";
    if (
      state.view === "chat" &&
      !state.rpExpanded &&
      !state.transcriptViewer &&
      !document.querySelector("#rp :is(input,textarea):focus,.rp-launcher") &&
      !matchMedia("(max-width: 860px)").matches
    ) {
      this.rememberPanel();
      state.rpTab = "voice";
      state.rpOpen = true;
      document.body.classList.remove("rp-closed");
    } else if (state.view !== "chat" && pendingReview && this.announcedPlanId !== plan.planId) {
      this.announcedPlanId = plan.planId;
      const count = plan.steps.length;
      toast(`Voice plan ready (${count} ${count === 1 ? "step" : "steps"}). Select Review plan on the voice bar.`);
    }
    emit("rp");
    this.renderBanner();
  }

  inlineBannerActive(): boolean {
    const plan = this.visiblePlan();
    if (!plan || (plan.phase !== "review" && plan.phase !== "choose")) return false;
    if (state.view !== "chat" || state.rpExpanded) return false;
    return !this.host.isStageExpanded();
  }

  renderBanner(): void {
    const slot = document.getElementById("vc-voice-plan-slot");
    if (!slot) return;
    const plan = this.visiblePlan();
    if (!plan || !this.inlineBannerActive()) {
      slot.hidden = true;
      if (slot.childNodes.length) slot.replaceChildren();
      return;
    }
    const count = plan.steps.length;
    const stepsText = `${count} ${count === 1 ? "step" : "steps"}`;
    const summary =
      plan.phase === "choose"
        ? `Voice plan needs a chat · ${stepsText}`
        : `Voice plan ready · ${stepsText}`;
    const id = esc(plan.planId);
    slot.hidden = false;
    slot.innerHTML = `<div data-testid="voice-plan-banner" data-plan-id="${id}" data-phase="${esc(plan.phase)}">
      <span class="btn-row">${icon("wave", 14)}<span>${esc(summary)}</span></span>
      <span class="btn-row">
        <button type="button" class="btn-cta btn-sm" data-act="voice-plan-show" data-plan-id="${id}">Review</button>
        <button type="button" class="btn-ghost btn-sm" data-act="voice-plan-cancel" data-plan-id="${id}">Discard</button>
      </span>
    </div>`;
  }

  planLinkHtml(): string {
    const plan = this.visiblePlan();
    if (!plan) return "";
    const label =
      plan.phase === "choose"
        ? "Choose a task"
        : plan.phase === "review"
          ? "Review plan"
          : plan.phase === "briefing"
            ? "Workspace briefing"
            : "Workspace plan";
    return `<button type="button" class="voice-plan-link" data-act="voice-plan-show" data-plan-id="${esc(plan.planId)}">
      ${icon("layers", 13)}<span>${label}</span><span>${plan.steps.length}</span>${icon("chevr", 13)}</button>`;
  }

  voicePromptsHtml(): string {
    const plan = this.visiblePlan();
    if (!plan || plan.phase === "canceled") return "";
    const commands =
      plan.phase === "result"
        ? [["progress", "Read progress"]]
        : plan.phase === "briefing"
          ? [["read", "Read my plan"]]
          : [
              ["blocked", "What’s blocked?"],
              ["read", "Read my plan"],
            ];
    if (plan.phase === "review" && plan.steps.some((step) => step.previousPrompt)) {
      commands.push(["undo", "Undo that edit"]);
    }
    return `<div class="voice-prompts">${commands
      .map(
        ([id, label]) =>
          `<button type="button" data-act="voice-plan-question" data-plan-id="${esc(plan.planId)}" data-query="${id}" ${this.host.isBusy() ? "disabled" : ""}>${label}</button>`,
      )
      .join("")}</div>`;
  }

  async openTarget(plan: WorkspaceVoicePlan, id: string): Promise<void> {
    const target = plan.steps.find((s) => s.threadId && s.threadId === id);
    if (!target || !this.host.ownsCall() || plan !== this.visiblePlan()) return;
    await loadThreads();
    if (!this.host.ownsCall() || plan !== this.visiblePlan()) return;
    const task = state.threads.find((t) => t.id === target.threadId && !t.archived);
    if (!task || (task.projectId || "default") !== target.projectId || (task.worktree || "main") !== target.worktree) {
      toast("This destination changed. Refresh the voice plan.", true);
      return;
    }
    await openThread(task.id);
  }

  async reviewFleetStep(button: HTMLElement): Promise<void> {
    const plan = this.visiblePlan();
    const step = plan?.steps.find((s) => s.id === button.dataset.step);
    if (
      !plan ||
      !step ||
      !fleetResult(step, plan) ||
      !this.host.ownsCall() ||
      this.openingFleet ||
      state.demo ||
      !state.live ||
      this.host.isBusy() ||
      button.dataset.planId !== plan.planId
    ) {
      return;
    }
    const origin = state.threadId;
    this.openingFleet = true;
    try {
      // A stale cached list cannot authorize a new team proposal.
      const [threads, projects, worktrees] = await Promise.all([
        get<{ threads: typeof state.threads }>("/api/threads"),
        get<{ projects: typeof state.projects }>("/api/projects"),
        get<{ worktrees: typeof state.worktrees }>(
          `/api/projects/${encodeURIComponent(step.projectId)}/worktrees`,
        ),
      ]);
      if (plan !== this.visiblePlan() || origin !== state.threadId || !this.host.ownsCall() || state.view !== "chat") {
        return;
      }
      const task = threads.threads.find((t) => t.id === step.threadId && !t.archived);
      if (
        !task ||
        task.projectId !== step.projectId ||
        task.shieldMode !== step.shieldMode ||
        task.model !== step.model ||
        (task.worktree || "main") !== step.worktree ||
        !projects.projects.some((p) => p.id === step.projectId && !p.archived) ||
        !worktrees.worktrees.some((w) => w.name === step.worktree)
      ) {
        toast("The task, model or permissions changed. Refresh the voice plan.", true);
        return;
      }
      await this.openTarget(plan, step.threadId);
      if (
        plan !== this.visiblePlan() ||
        !this.host.ownsCall() ||
        state.threadId !== step.threadId ||
        state.model !== step.model ||
        state.shield !== step.shieldMode ||
        state.view !== "chat"
      ) {
        return;
      }
      await previewVoiceFleet(step);
    } catch (err) {
      console.warn("[voice-plan-ui] review fleet step failed:", err);
      if (plan === this.visiblePlan()) {
        toast("Couldn’t check this task. Refresh the plan before reviewing the team.", true);
      }
    } finally {
      this.openingFleet = false;
    }
  }

  followResults(plan: WorkspaceVoicePlan): void {
    clearTimeout(this.progressTimer);
    if (
      state.demo ||
      plan.phase !== "result" ||
      !plan.steps.some((step) => step.runId && /^(Started|Working)\b/.test(step.status))
    ) {
      return;
    }
    this.progressTimer = window.setTimeout(async () => {
      if (plan !== this.visiblePlan() || !state.live) return;
      if (this.host.isBusy()) {
        this.followResults(plan);
        return;
      }
      try {
        const reply = await post<{ workspace: WorkspaceVoicePlan; replyTurnId?: string; replyCreatedAt?: string }>(
          "/api/voice/workspace",
          { sessionId: plan.sessionId, planId: plan.planId, action: "progress" },
        );
        if (plan !== this.visiblePlan()) return;
        const updated = reply.workspace;
        if (
          updated?.planId !== plan.planId ||
          updated.sessionId !== this.host.ownedSession() ||
          updated.phase !== "result"
        ) {
          return;
        }
        const changed = updated.summary !== plan.summary;
        Object.assign(plan, updated);
        if (changed) {
          if (reply.replyTurnId) {
            this.host.pushCoordinator(updated.summary, {
              turnId: reply.replyTurnId,
              createdAt: reply.replyCreatedAt,
              sessionId: updated.sessionId,
            });
            if (!this.host.wsOk() && !this.host.isRealtime()) this.host.speakLocal(updated.summary);
          }
          void loadThreads();
          void loadWork();
          emit("rp");
          this.host.paint();
        }
        this.followResults(plan);
      } catch (err) {
        console.warn("[voice-plan-ui] refresh progress failed:", err);
        if (plan !== this.visiblePlan()) return;
        plan.summary = "Could not refresh progress. Use Refresh to check these tasks again.";
        emit("rp");
      }
    }, 3000);
  }

  async acceptPlan(plan: WorkspaceVoicePlan): Promise<void> {
    if (
      !this.host.ownsCall() ||
      plan?.sessionId !== this.host.ownedSession() ||
      !plan.planId ||
      !Array.isArray(plan.steps)
    ) {
      return;
    }
    this.host.setWorkspace(plan);
    this.followResults(plan);
    this.reveal();
    this.host.paint();
    if (plan.phase === "briefing" && plan.steps.length === 1 && plan.steps[0].action === "open") {
      await this.openTarget(plan, plan.steps[0].threadId);
    }
  }

  async control(button: HTMLElement, action: "apply" | "refresh" | "choose" | "cancel"): Promise<void> {
    const plan = this.visiblePlan();
    if (
      this.host.isBusy() ||
      !plan ||
      state.demo ||
      !state.live ||
      plan.planId !== button.dataset.planId
    ) {
      return;
    }
    if (action === "apply" && (plan.phase !== "review" || !plan.isChecked || this.planEdit)) return;
    const step = plan.steps.find((s) => s.id === button.dataset.step);
    if (action === "choose" && (!step || !step.choices?.some((c) => c.threadId === button.dataset.id))) return;
    this.host.setBusy(true);
    try {
      const result = await post<{ workspace: WorkspaceVoicePlan; replyTurnId?: string; replyCreatedAt?: string }>(
        "/api/voice/workspace",
        {
          sessionId: plan.sessionId,
          planId: plan.planId,
          action,
          ...(action === "choose" ? { step: button.dataset.step, threadId: button.dataset.id } : {}),
        },
      );
      if (plan !== this.visiblePlan()) return;
      await this.acceptPlan(result.workspace);
      if (result.replyTurnId || !this.host.wsOk()) {
        this.host.pushCoordinator(result.workspace.summary, {
          turnId: result.replyTurnId,
          createdAt: result.replyCreatedAt,
          sessionId: plan.sessionId,
        });
      }
      if (!this.host.wsOk() && !this.host.isRealtime()) this.host.speakLocal(result.workspace.summary);
      if (action === "apply") {
        void loadThreads();
        void loadWork();
        if (result.workspace.steps.some((s) => s.threadId === state.threadId)) void refreshMessages();
      }
    } catch (e) {
      if (plan !== this.visiblePlan()) return;
      plan.isChecked = false;
      plan.summary = (e as Error).message || "Could not verify this plan. Check your tasks before retrying.";
      this.reveal();
      toast(plan.summary, true);
    } finally {
      if (this.host.ownedSession() === plan.sessionId) {
        this.host.setBusy(false);
        this.host.paint();
      }
    }
  }
}
