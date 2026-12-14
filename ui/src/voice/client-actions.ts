import { post } from "../api";
import { notifyBrowserResize } from "../browser-pane";
import { loadThreads, loadWork, openThread, refreshMessages, registerRun, selectProject, setGear } from "../data";
import { showWorkingModes } from "../fleet";
import { modeLabel } from "../modes";
import { openReviewWorkspace } from "../outputs";
import { showPanel } from "../panels";
import { createVoiceReview } from "../review-board";
import { activeThread, emit, persist, state, toast } from "../state";
import type { Gear, VoiceClientAction } from "../types";
import type { WorkspaceVoicePlan } from "./types";

export interface OriginOptions {
  gear: Gear;
  model: string;
  effort: string;
  shieldMode: string;
}

export interface ClientActionHost {
  callEpoch(): number;
  ownedSession(): string | null;
  ownsCall(): boolean;
  sameOrigin(): boolean;
  isReviewPaused(): boolean;
  originThreadId(): string | null;
  originThreadTitle(): string;
  setOriginThread(id: string | null, title: string): void;
  originProjectId(): string | null;
  originWorktree(): string;
  originOptions(): OriginOptions | null;
  creationRequests: Set<string>;
  setActionLabel(label: string): void;
  acceptPlan(plan: WorkspaceVoicePlan): Promise<void>;
  returnToVoiceHome(): Promise<void>;
}

function normalizeGear(raw: unknown): Gear | null {
  const k = String(raw ?? "").trim().toLowerCase().replace(/[\s_-]+/g, "");
  if (["quick", "vectospark", "spark"].includes(k)) return "Quick";
  if (["vectoflow", "flow", "path", "followmyplan"].includes(k)) return "VectoFlow";
  if (
    [
      "orchestrator",
      "orch",
      "lead",
      "vectolead",
      "director",
      "vectodirector",
      "vectoconduct",
      "conductor",
      "conduct",
      "adaptasneeded",
    ].includes(k)
  ) {
    return "Orchestrator";
  }
  if (["vectohive", "hive", "vectofleet", "fleet"].includes(k)) return "VectoHive";
  return null;
}

function normalizeBrowserUrl(raw: string): string {
  const s = raw.trim();
  if (!s) return "";
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(s)) return s;
  if (/^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(s)) return `http://${s}`;
  return `https://${s}`;
}

function shortUrlLabel(rawUrl: string): string {
  try {
    return new URL(rawUrl).host.replace(/^www\./, "") || rawUrl;
  } catch (err) {
    console.warn("[voice] parse short URL label:", err);
    return rawUrl.replace(/^https?:\/\//i, "").replace(/\/.*$/, "");
  }
}

function settingsSectionLabel(section: string): string {
  const map: Record<string, string> = {
    general: "Opened Settings",
    github: "Opened GitHub settings",
    vault: "Opened Password Vault",
    connectors: "Opened Connectors",
    voice: "Opened Voice settings",
    providers: "Opened Providers",
    shield: "Opened Safety Shield",
    browser: "Opened Browser settings",
    hooks: "Opened Hooks",
    companion: "Opened Phone Companion",
  };
  return map[section.toLowerCase()] ?? `Opened Settings · ${section}`;
}

export async function runVoiceClientAction(
  host: ClientActionHost,
  action: VoiceClientAction | null | undefined,
): Promise<void | boolean> {
  if (!action || typeof action.type !== "string") return;
  switch (action.type) {
    case "review_create": {
      const { sessionId, requestId, projectId, threadId, worktree, prompt, model, provider } = action;
      if (
        typeof sessionId !== "string" ||
        typeof requestId !== "string" ||
        !requestId ||
        typeof projectId !== "string" ||
        typeof threadId !== "string" ||
        !threadId ||
        typeof worktree !== "string" ||
        typeof prompt !== "string" ||
        !prompt.trim() ||
        typeof model !== "string" ||
        typeof provider !== "string" ||
        host.creationRequests.has(requestId)
      ) {
        return false;
      }
      const epoch = host.callEpoch();
      const here = () =>
        epoch === host.callEpoch() &&
        host.ownsCall() &&
        !state.demo &&
        state.live &&
        host.sameOrigin() &&
        state.view === "chat" &&
        host.ownedSession() === sessionId &&
        (state.projectId || "default") === projectId &&
        state.model === model &&
        host.originOptions()?.model === model &&
        state.worktree === worktree;
      const current = () => here() && state.threadId === threadId && !!activeThread() && !activeThread()?.archived;
      if (!here() || host.isReviewPaused() || (host.originThreadId() && host.originThreadId() !== threadId)) return false;
      host.creationRequests.add(requestId);
      try {
        if (!host.originThreadId()) {
          await loadThreads();
          if (!here() || host.originThreadId() || host.isReviewPaused()) return false;
          const target = state.threads.find((t) => t.id === threadId && !t.archived);
          if (
            !target ||
            (target.projectId || "default") !== projectId ||
            (target.worktree || "main") !== worktree ||
            target.model !== model
          ) {
            return false;
          }
          host.setOriginThread(threadId, target.title);
          await openThread(threadId);
        }
        if (!current() || host.isReviewPaused()) return false;
        return await createVoiceReview({ sessionId, requestId, projectId, threadId, worktree, prompt, model, provider }, current);
      } catch (err) {
        console.warn("[voice] create wireframe review failed:", err);
        if (current()) toast("Couldn’t prepare a wireframe. Check the selected model and review the request.", true);
        return false;
      }
    }
    case "voice_workspace":
      await host.acceptPlan(action.workspace as WorkspaceVoicePlan);
      return;
    case "voice_home":
      if (action.sessionId === host.ownedSession() && host.ownsCall()) await host.returnToVoiceHome();
      return;
    case "open_review": {
      const tid = typeof action.threadId === "string" ? action.threadId : undefined;
      const pid = typeof action.projectId === "string" ? action.projectId : undefined;
      if (tid) {
        if (!state.threads.some((t) => t.id === tid && !t.archived)) return;
        if (state.threadId !== tid) await openThread(tid);
        if (state.threadId !== tid) return;
      } else if (pid) {
        if (!state.projects.some((p) => p.id === pid && !p.archived)) return;
        await openThread(null);
        await selectProject(pid);
        if (state.projectId !== pid || state.threadId !== null) return;
      }
      openReviewWorkspace(pid ? undefined : state.threadId ?? undefined);
      host.setActionLabel("Opened review");
      return;
    }
    case "set_gear": {
      const gear = normalizeGear(action.gear);
      if (!gear) return;
      if (host.ownedSession() && !host.sameOrigin()) {
        void loadThreads();
        host.setActionLabel(`Switched ${host.originThreadTitle()} to ${modeLabel(gear)}`);
        return;
      }
      setGear(gear);
      if (gear !== "VectoHive" && state.rpTab === "work" && state.workPage === "fleet") showWorkingModes();
      const opts = host.originOptions();
      if (opts) opts.gear = gear;
      host.setActionLabel(`Switched to ${modeLabel(gear)}`);
      return;
    }
    case "open_browser": {
      showPanel("browser");
      const raw = typeof action.url === "string" ? action.url.trim() : "";
      if (!raw) {
        host.setActionLabel("Opened browser");
        return;
      }
      try {
        const url = new URL(normalizeBrowserUrl(raw));
        if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || raw.includes("***")) {
          throw new Error("Unsupported URL");
        }
        const input = document.getElementById("brw-url") as HTMLInputElement | null;
        if (!input) throw new Error("Browser input unavailable");
        input.value = url.href;
        input.dispatchEvent(new Event("input", { bubbles: true }));
        queueMicrotask(() => input.focus());
        host.setActionLabel(`Review ${shortUrlLabel(url.href)} and choose Go`);
      } catch (err) {
        console.warn("[voice] invalid browser URL:", err);
        toast("Check the address in Browser. Use HTTP or HTTPS without embedded credentials.", true);
        return false;
      }
      return;
    }
    case "inspect_screen": {
      showPanel("browser");
      const refresh = document.querySelector<HTMLElement>('[data-act="brw-inspect-refresh"]');
      const button = refresh ?? document.querySelector<HTMLElement>('[data-act="brw-inspect-pc"]');
      queueMicrotask(() => button?.focus());
      const label = refresh ? "Choose Refresh to capture a new screen." : "Choose Inspect PC screen to capture your screen.";
      host.setActionLabel(label);
      toast(label);
      return;
    }
    case "expand_panel": {
      const expanded = !!action.expanded;
      state.view = "chat";
      state.rpOpen = true;
      state.rpExpanded = expanded;
      persist();
      emit("nav", "rp");
      requestAnimationFrame(() => notifyBrowserResize());
      host.setActionLabel(expanded ? "Expanded right panel" : "Restored split view");
      return;
    }
    case "open_settings": {
      const section = typeof action.section === "string" && action.section.trim() ? action.section.trim() : "general";
      state.view = "settings";
      state.settingsSection = section;
      state.rpExpanded = false;
      persist();
      emit("nav");
      host.setActionLabel(settingsSectionLabel(section));
      return;
    }
    case "run_thread": {
      const prompt = typeof action.prompt === "string" ? action.prompt.trim() : "";
      const tid = typeof action.threadId === "string" ? action.threadId.trim() : "";
      const epoch = host.callEpoch();
      const session = host.ownedSession();
      if (!tid || !prompt || state.demo || !state.live) return false;
      if (session && host.originThreadId() && host.originThreadId() !== tid) {
        toast("The requested chat differs from the original call. Reopen it before starting work.", true);
        return false;
      }
      try {
        if (!state.threads.some((t) => t.id === tid)) await loadThreads();
        if (epoch !== host.callEpoch()) return false;
        const target = state.threads.find((t) => t.id === tid && !t.archived);
        if (
          !target ||
          (session &&
            ((target.projectId || "default") !== (host.originProjectId() || "default") ||
              (target.worktree || "main") !== host.originWorktree()))
        ) {
          toast("The original chat or working copy is unavailable. Refresh before starting work.", true);
          return false;
        }
        if (session && !host.originThreadId()) {
          const stillHere = host.sameOrigin();
          host.setOriginThread(tid, target.title);
          if (stillHere) await openThread(tid);
          if (epoch !== host.callEpoch()) return false;
        }
        if (state.runs.some((run) => run.threadId === tid && run.status === "running")) {
          host.setActionLabel("This chat is already running. Review the pending task.");
          return false;
        }
        const res = await post<any>(`/api/threads/${encodeURIComponent(tid)}/runs`, { content: prompt, mentions: [] });
        if (!res?.run?.id) throw new Error("The engine did not confirm a run. Check the chat before retrying.");
        if (epoch === host.callEpoch()) host.setActionLabel(`Started in ${target.title}`);
        if (res?.run && tid === state.threadId) {
          registerRun({
            ...res.run,
            toolEvents: res.run.toolEvents ?? [],
            workerEvents: res.run.workerEvents ?? [],
            outputText: res.run.outputText ?? "",
          });
          if (res.run.status !== "running") {
            state.busy = false;
            await refreshMessages();
          } else {
            emit("thread", "composer");
          }
        } else if (tid === state.threadId) {
          await refreshMessages();
        }
        void loadThreads();
        void loadWork();
      } catch (error) {
        host.setActionLabel("Could not confirm this run");
        toast((error as Error).message, true);
        if (tid === state.threadId) await refreshMessages();
        return false;
      }
      return true;
    }
    case "stop_run": {
      host.setActionLabel("Stopped active run");
      const tid = (typeof action.threadId === "string" && action.threadId.trim()) || state.threadId || host.originThreadId();
      if (tid && tid === state.threadId) await refreshMessages();
      void loadThreads();
      void loadWork();
      emit("composer");
      return;
    }
    case "select_project": {
      const pid = typeof action.projectId === "string" ? action.projectId.trim() : "";
      if (!pid) return;
      const proj = state.projects.find((p) => p.id === pid);
      host.setActionLabel(proj ? `Switched to ${proj.name}` : "Switched project");
      void selectProject(pid).then(() => loadThreads());
      return;
    }
  }
}
