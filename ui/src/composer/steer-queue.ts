import { esc, icon, $, lsGet } from "../dom";
import { del, post } from "../api";
import { acts } from "../actions";
import { state, emit, toast, activeThread, defOf, isThreadRunning } from "../state";
import { refreshMessages, refreshThread, loadThreads, registerRun } from "../data";
import { effectiveByKey, effectiveOf, sdata, settingsReady } from "../settings-store";
import type { Gear } from "../types";
import { executorModelInfo, inferProviderFromModel } from "./model-picker";

export type RunSendMode = "steer" | "queue";
const RUN_SEND_MODE_KEY = "vc.runSendMode";

export function getRunSendMode(): RunSendMode {
  const def = defOf("runSendMode");
  if (def) {
    if (sdata.fromServer) {
      const val = effectiveByKey("runSendMode");
      if (val === "queue" || val === "steer") return val;
    } else if (settingsReady()) {
      const resolved = effectiveOf(def);
      if (resolved.from !== "default" && (resolved.value === "queue" || resolved.value === "steer")) {
        return resolved.value;
      }
    }
  }
  return lsGet<string>(RUN_SEND_MODE_KEY, "steer") === "queue" ? "queue" : "steer";
}

let lastSteerBannerHtml = "";

export function renderSteerBanner(root: HTMLElement, streaming: boolean): void {
  const sb = $("#steer-banner", root)!;
  if (state.steers.length) {
    sb.classList.add("on");
    const visibleSteers = state.steers.slice(0, 3);
    const overflow = state.steers.length - visibleSteers.length;
    const promoteLabel = streaming ? "Steer now" : "Send now";
    const sbHtml = visibleSteers.map((s, idx) => {
      const preview = s.content.replace(/\s+/g, " ").trim();
      const tag = idx === 0 ? "Next up" : "Queued";
      return `<div class="vc-steer-row" data-steer-id="${esc(s.id)}">
        <span class="vc-steer-tag">${tag}</span>
        <span class="vc-steer-text" title="${esc(s.content)}">${esc(preview)}</span>
        <span class="vc-steer-actions">
          <button type="button" class="vc-steer-promote" data-act="steer-promote" data-id="${esc(s.id)}">${promoteLabel}</button>
          <button type="button" class="vc-steer-remove" data-act="steer-remove" data-id="${esc(s.id)}" aria-label="Remove queued note" title="Remove">${icon("x", 12)}</button>
        </span>
      </div>`;
    }).join("") + (overflow > 0 ? `<div class="vc-steer-more">+${overflow} more</div>` : "");
    if (sbHtml !== lastSteerBannerHtml) {
      lastSteerBannerHtml = sbHtml;
      sb.innerHTML = sbHtml;
    }
  } else {
    sb.classList.remove("on");
    if (lastSteerBannerHtml) {
      lastSteerBannerHtml = "";
      sb.innerHTML = "";
    }
  }
}

export async function sendSteerOrQueue(
  threadId: string,
  text: string,
  model: string,
  gear: Gear,
  runModeOverride?: RunSendMode
): Promise<boolean> {
  try {
    const activeMode: RunSendMode = runModeOverride ?? getRunSendMode();
    if (activeMode === "steer") {
      const exec = executorModelInfo();
      const r = await post<any>(`/api/threads/${threadId}/steer`, {
        content: text,
        mode: "steer",
        provider: inferProviderFromModel(model),
        model,
        effort: state.effort,
        ...(exec ? { executorModel: state.executorModel, executorEffort: state.executorEffort || state.effort } : {}),
        gear,
        shieldMode: state.shield,
        worktree: state.worktree,
      });
      if (r?.run) {
        registerRun({ ...r.run, toolEvents: r.run.toolEvents ?? [], workerEvents: r.run.workerEvents ?? [], outputText: r.run.outputText ?? "" });
      }
      toast("Steering now.");
      await refreshThread(threadId);
      void loadThreads();
      emit("composer");
      return true;
    }
    await post(`/api/threads/${threadId}/steer`, { content: text, mode: "queue" });
    toast("Queued — will run automatically when this turn finishes.");
    await refreshMessages();
    emit("composer");
    return true;
  } catch (e) {
    toast((e as Error).message, true);
    return false;
  }
}

export function initSteerQueueActions(): void {
  acts["steer-promote"] = async (b, ev) => {
    ev?.stopPropagation();
    const t = activeThread();
    const id = b.dataset.id || "";
    if (!t || !id) return;
    const streaming = isThreadRunning(t.id);
    const mode = streaming ? "steer" : "send";
    const { model } = state;
    const gear: Gear = state.gear === "Orchestrator" || state.gear === "VectoHive" ? "Quick" : state.gear;
    const exec = executorModelInfo();
    try {
      const r = await post<any>(`/api/threads/${t.id}/steer`, {
        steerId: id,
        mode,
        provider: inferProviderFromModel(model),
        model,
        effort: state.effort,
        ...(exec ? { executorModel: state.executorModel, executorEffort: state.executorEffort || state.effort } : {}),
        gear,
        shieldMode: state.shield,
        worktree: state.worktree,
      });
      state.steers = state.steers.filter((s) => s.id !== id);
      if (r?.run) {
        registerRun({ ...r.run, toolEvents: r.run.toolEvents ?? [], workerEvents: r.run.workerEvents ?? [], outputText: r.run.outputText ?? "" });
      }
      toast(streaming ? "Steering now." : "Sent queued note.");
      emit("composer");
      await refreshMessages();
      void loadThreads();
      emit("composer");
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  acts["steer-remove"] = async (b, ev) => {
    ev?.stopPropagation();
    const t = activeThread();
    const id = b.dataset.id || "";
    if (!t || !id) return;
    const prev = state.steers;
    state.steers = state.steers.filter((s) => s.id !== id);
    emit("composer");
    try {
      await del(`/api/threads/${t.id}/steer/${encodeURIComponent(id)}`);
      await refreshMessages();
      emit("composer");
    } catch (e) {
      state.steers = prev;
      emit("composer");
      toast((e as Error).message, true);
    }
  };
}
