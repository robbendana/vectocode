import { esc, icon, $, $$, lsGet, lsSet } from "../dom";
import { brandIcon } from "../brand-icons";
import { state, persist, emit, on, toast } from "../state";
import { patchThread, openThread } from "../data";
import { acts } from "../actions";
import { PARITY_SETTINGS, type SettingDef } from "../generated/parity";
import {
  sdata, effectiveOf, effectiveByKey, saveSettingsBatch, settingsReady, scopeAllowed,
} from "../settings-store";
import {
  settingsState, activeSec, scope, scopeFor, settingGroup, overrideControls, prec, rerenderSettings,
} from "./shared";

export function readRunSendMode(): "steer" | "queue" {
  const fromStore = effectiveByKey("runSendMode") ?? sdata.effective?.runSendMode;
  if (fromStore === "steer" || fromStore === "queue") return fromStore;
  return lsGet<"steer" | "queue">("vc.runSendMode", "steer") === "queue" ? "queue" : "steer";
}

function archivedChats(): string {
  const chats = state.threads.filter((t) => t.archived);
  return `<details class="saved-chats"><summary>Archived chats (${chats.length})</summary>
    ${chats.length ? `<input class="field" type="search" id="archive-filter" placeholder="Search archived chats" aria-label="Search archived chats" autocomplete="off" spellcheck="false">
    ${chats.map((t) => {
      const project = state.projects.find((p) => p.id === t.projectId);
      const label = project ? project.name + " · " + (t.worktree || "main") : t.projectId && t.projectId !== "default" ? "Project removed" : "General";
      return `<div class="set-row"><div><strong>${esc(t.title)}</strong><p>${esc(label)}</p></div>
        <button class="btn-sec btn-sm" data-act="restore-chat" data-id="${esc(t.id)}">Restore and open</button>
        <button class="btn-ghost" title="Delete conversation" aria-label="Delete conversation" data-act="ctx-delete" data-id="${esc(t.id)}">${icon("trash", 16)}</button></div>`;
    }).join("")}` : "<p>Archived chats appear here. Restoring a chat keeps its history and worktree.</p>"}
  </details>`;
}

export function generalSectionHtml(items: SettingDef[]): string {
  const shown = items.filter((d) => d.key !== "injectWorkbenchContext" && d.key !== "runSendMode");
  const model = String(effectiveOf(shown.find((d) => d.key === "model")!).value ?? "");
  const source = (state.providers.length ? state.providers : settingsState.providers)
    .find((p) => p.models.includes(model) || p.modelItems?.some((m) => m.id === model));
  const status = source ? (source.authenticated ? "Signed in" : source.installed ? "Sign-in needed" : "Not installed") : "";
  const runSendDef = PARITY_SETTINGS.find((d) => d.key === "runSendMode");
  const runSendMode = readRunSendMode();
  const runSendBadge = runSendDef
    ? (overrideControls(runSendDef, scopeFor(runSendDef)) || prec(effectiveOf(runSendDef).from))
    : "";
  return `<div class="hline-card">
    ${settingGroup("New chats", shown)}
    <div class="hrow set-row" data-setting-key="runSendMode"><div class="txt"><div class="t">While a model is working ${runSendBadge}</div><div class="s">Choose what Enter does while a reply is running. Press Alt+Enter anytime for the other option.</div></div><div class="ctl"><div class="seg" role="group" aria-label="While a model is working" data-testid="setting-run-send-mode"><button type="button" class="${runSendMode === "steer" ? "on" : ""}" data-act="set-run-send-mode" data-mode="steer" aria-pressed="${runSendMode === "steer"}">Steer immediately</button><button type="button" class="${runSendMode === "queue" ? "on" : ""}" data-act="set-run-send-mode" data-mode="queue" aria-pressed="${runSendMode === "queue"}">Queue for next turn</button></div></div></div>
    ${archivedChats()}
    <div class="set-link-row set-row">
      ${source ? brandIcon(source.id, 20) : icon("chart", 19)}
      <div><strong>${source ? esc(source.name) : "AI Plans & Usage"}</strong>
      <p>${source ? `${status} · ${esc(model)}` : "Check which AI plans and models are ready on this computer."}</p></div>
      <button type="button" class="btn-sec" data-act="open-set-sec" data-sec="providers">Plans &amp; usage ${icon("arrowr", 14)}</button>
    </div>
  </div>`;
}

export function registerGeneralActions(): void {
  document.addEventListener("input", (e) => {
    const field = e.target as HTMLInputElement;
    if (field.id !== "archive-filter") return;
    const query = field.value.trim().toLocaleLowerCase();
    for (const row of $$(".saved-chats .set-row")) {
      row.hidden = !row.firstElementChild?.textContent?.toLocaleLowerCase().includes(query);
    }
  });
  on("threads", () => {
    if (state.view === "settings" && $(".saved-chats")) rerenderSettings();
  });
  on("settings", () => {
    const serverMode = effectiveByKey("runSendMode") ?? sdata.effective?.runSendMode;
    if (serverMode === "steer" || serverMode === "queue") lsSet("vc.runSendMode", serverMode);
  });
  acts["restore-chat"] = async (b) => {
    const t = state.threads.find((th) => th.id === b.dataset.id && th.archived);
    if (!t || b.hasAttribute("disabled")) return;
    const project = state.projects.find((p) => p.id === t.projectId);
    if (project?.archived) { toast("Restore the project first to reopen this chat.", true); return; }
    b.setAttribute("disabled", "");
    const before = state.threadId;
    const ok = await patchThread(t.id, { archived: false });
    b.removeAttribute("disabled");
    if (!ok || state.view !== "settings" || before !== state.threadId || activeSec() !== "general") return;
    state.sb.archivedOnly = false;
    persist();
    await openThread(t.id);
  };
  acts["set-run-send-mode"] = async (b) => {
    const next = b.dataset.mode === "queue" ? "queue" : "steer";
    const msg = next === "steer"
      ? "Enter will steer immediately while running."
      : "Enter will queue follow-ups while running.";
    lsSet("vc.runSendMode", next);
    const def = PARITY_SETTINGS.find((s) => s.key === "runSendMode");
    if (def && settingsReady()) {
      const targetScope = scopeAllowed(def, scope()) ? scope() : "global";
      const ok = await saveSettingsBatch(targetScope, { runSendMode: next }, msg);
      if (ok) emit("composer");
      return;
    }
    emit("settings", "composer");
    toast(msg);
  };
}
