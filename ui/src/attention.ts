import { acts } from "./actions";
import { esc, icon } from "./dom";
import { openThread, selectProject } from "./data";
import { openWorkItem } from "./panels";
import { needsAttention, on, state, toast, visibleTriage } from "./state";

export function attentionItems() {
  return visibleTriage().filter(needsAttention);
}

export function initAttention(): void {
  const dialog = document.createElement("dialog");
  dialog.className = "modal attention-dialog";
  dialog.setAttribute("aria-labelledby", "attention-title");
  dialog.hidden = true;
  dialog.innerHTML = `<div class="modal-head"><span id="attention-title">Needs attention · All projects</span><button type="button" class="wb-btn" data-act="close-attention" aria-label="Close" autofocus>${icon("x")}</button></div><div class="attention-list"></div>`;
  document.body.appendChild(dialog);
  const list = dialog.querySelector<HTMLElement>(".attention-list")!;
  let openingWork = false;

  function render(): void {
    const html = attentionItems().map((item) => {
      const project = state.projects.find((p) => p.id === item.projectId);
      const thread = state.threads.find((t) => t.id === item.threadId);
      const location = [project?.name ?? "Without a project", thread?.title].filter(Boolean).join(" · ");
      return `<button type="button" class="attention-item" data-act="jump-to-attention" data-id="${esc(item.id)}"><span class="attention-location">${esc(location)}</span><strong>${esc(item.title)}</strong><span class="attention-reason">${item.bucket === "Needs OK" ? "Decision needed" : "Ready for review"}</span></button>`;
    }).join("") || '<p class="attention-empty">You’re caught up. Pending decisions and reviews will appear here.</p>';
    if (html === list.dataset.content) return;
    const focusedId = (document.activeElement as HTMLElement | null)?.dataset.id;
    list.dataset.content = html;
    list.innerHTML = html;
    if (focusedId) {
      const target = list.querySelector<HTMLElement>(`[data-id="${CSS.escape(focusedId)}"]`);
      (target ?? dialog.querySelector<HTMLElement>("[autofocus]"))?.focus();
    }
  }

  for (const event of ["work", "threads", "projects"]) on(event, () => { if (dialog.open) render(); });
  dialog.addEventListener("close", () => {
    dialog.hidden = true;
    if (!openingWork) document.querySelector<HTMLElement>('[data-act="open-attention"]')?.focus();
    openingWork = false;
  });
  acts["open-attention"] = () => {
    if (dialog.open) return;
    render();
    dialog.hidden = false;
    dialog.showModal();
  };
  acts["close-attention"] = () => dialog.close();
  acts["jump-to-attention"] = async (button) => {
    const item = attentionItems().find((entry) => entry.id === button.dataset.id);
    if (!item) { render(); return; }
    const project = item.projectId && item.projectId !== "default" ? item.projectId : null;
    const thread = state.threads.find((t) => t.id === item.threadId);
    if ((project && !state.projects.some((p) => p.id === project)) ||
        (item.threadId && (!thread || (thread.projectId || "default") !== (project || "default")))) {
      toast("The original chat is unavailable.", true);
      return;
    }
    openingWork = true;
    dialog.close();
    document.body.classList.remove("m-sb");
    try {
      if (item.threadId) await openThread(item.threadId);
      else {
        await openThread(null);
        await selectProject(project);
      }
      if (state.projectId !== project || state.threadId !== (item.threadId || null)) return;
      if (!attentionItems().some((entry) => entry.id === item.id)) { toast("This decision is no longer pending."); return; }
      openWorkItem(item.id);
    } catch (error) {
      toast((error as Error).message, true);
    }
  };
}
