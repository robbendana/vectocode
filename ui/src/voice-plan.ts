import { spokenField } from "./field-mic";
import { esc, icon } from "./dom";
import { translated } from "./i18n";
import { modeLabel, shieldLabel } from "./modes";
import type { Snapshot, WorkspaceVoicePlan, WorkspaceVoiceStep } from "./voice";

export interface VoiceStepEdit { planId: string; step: string; text: string }

const labels: Record<string, string> = {
  start: "Start", steer: "Steer", stop: "Stop", resume: "Resume",
  status: "Progress", open: "Open", review: "Review", direct: "Direct", fleet: "Propose a team",
};

export function fleetResult(step: WorkspaceVoiceStep, plan: WorkspaceVoicePlan): boolean {
  return plan.phase === "result" && step.action === "fleet" && step.gear === "VectoHive" &&
    step.status === "Review team assignments" && !!step.projectId && !!step.threadId && !!step.prompt?.trim();
}

function stepHtml(step: WorkspaceVoiceStep, plan: WorkspaceVoicePlan, edit: VoiceStepEdit | null): string {
  const attrs = `data-plan-id="${esc(plan.planId)}" data-step="${esc(step.id)}"`;
  const editing = edit && edit.planId === plan.planId && edit.step === step.id;
  const revised = step.previousPrompt && step.previousPrompt !== step.prompt;
  const review = plan.phase === "review";
  const target = [step.agent, step.provider, step.model, step.shieldMode && shieldLabel(step.shieldMode)].filter(Boolean).join(" · ");
  const detail = [step.gear && modeLabel(step.gear),
    step.gear === "VectoFlow" ? translated("Follow my plan") : step.gear === "Orchestrator" ? translated("Adapt as needed") : "",
    step.independentReview ? translated("Independent review requested") : ""].filter(Boolean).join(" · ");
  const choices = step.choices || [];
  const title = [step.project, step.title].filter(Boolean).join(" / ");
  const editLabel = translated("Edit step " + step.id);
  const titleHtml = step.threadId ? `<button type="button" class="voice-plan-target" data-act="voice-plan-open"
    ${attrs} data-id="${esc(step.threadId)}" title="${esc(translated("Open chat"))}"><span translate="no">${esc(title)}</span>${icon("chevr", 13)}</button>` :
    `<strong>${esc(title || translated("Choose a task"))}</strong>`;
  const needsReview = step.reviewId && /^(Awaiting approval|Review pending)$/i.test(step.status);
  return `<li data-voice-step="${esc(step.id)}" class="${revised || needsReview ? "revised" : ""}">
    <span class="vplan-num" aria-hidden="true">${plan.phase === "result" && step.status === "Completed" ? icon("check", 15) : esc(step.id)}</span>
    <div class="vplan-top">${titleHtml}${review && !edit && step.prompt && !["stop", "status", "open"].includes(step.action) ?
      `<button class="vplan-icon" type="button" data-act="voice-plan-edit" ${attrs} aria-label="${esc(editLabel)}" title="${esc(editLabel)}">${icon("edit", 15)}</button>` : ""}</div>
    <div class="vplan-detail">${esc(labels[step.action] || step.action)}${step.worktree ? `<span>${icon("branch", 13)}${esc(step.worktree)}</span>` : ""}
      ${revised ? `<span class="vplan-change">${icon("wave", 13)}<span>Revised</span></span>` : ""}</div>
    ${revised ? `<del translate="no">${esc(step.previousPrompt)}</del>` : ""}
    ${editing ? `${spokenField(editLabel, `<textarea id="voice-step-text" rows="3" class="field" aria-label="${esc(editLabel)}">${esc(edit.text)}</textarea>`, { local: true })}
      <div class="vplan-controls">
        <button type="button" class="btn-ghost btn-sm" data-act="voice-plan-edit" ${attrs} data-mode="discard">Cancel</button>
        <button type="button" class="vplan-main btn-cta btn-sm" data-act="voice-plan-edit" ${attrs} data-mode="save">Update draft</button>
      </div>` : step.prompt ? `<p class="vplan-prompt" translate="no">${esc(step.prompt)}</p>` : ""}
    ${detail ? `<div class="vplan-detail" translate="no">${esc(detail)}</div>` : ""}
    ${target ? `<div class="vplan-detail" translate="no" title="${esc(step.shieldMode)}">${esc(target)}</div>` : ""}
    ${step.status ? `<div class="vplan-detail">${esc(step.status)}</div>` : ""}
    ${fleetResult(step,plan) ? `<button type="button" class="vplan-main btn-cta" data-act="voice-plan-fleet" ${attrs}>Review team ${icon("chevr", 14)}</button>
      <div class="vplan-detail">Check assignments before starting Fleet.</div>` : ""}
    ${needsReview ? `<button type="button" class="btn-sec btn-sm" data-act="voice-plan-decision" ${attrs} data-id="${esc(step.threadId)}">Review decision ${icon("chevr", 14)}</button>` : ""}
    ${plan.phase === "choose" && choices.length ? `<div class="vplan-choices">
      ${choices.map(c => {
        const ambiguous = choices.some(o => o !== c && o.title === c.title && o.project === c.project && o.worktree === c.worktree);
        return `<button type="button" data-act="voice-plan-choose" ${attrs} data-id="${esc(c.threadId)}">
          <span translate="no">${esc([c.project, c.title].filter(Boolean).join(" / "))}</span>
          <small translate="no">${esc([c.worktree || "main", ambiguous ? c.threadId : ""].filter(Boolean).join(" · "))}</small>
        </button>`;
      }).join("")}
    </div>` : ""}
  </li>`;
}

function briefingHtml(snapshot: Snapshot | null): string {
  const items = snapshot?.projects?.filter(project =>
    project.needsOkCount || project.activeWorkersCount || project.readyToShipCount) || [];
  if (!items.length) return "";
  return `<section class="vplan-brief">
    <div class="vplan-top"><h3>Workspace briefing</h3><button type="button" data-act="voice-refresh">Refresh ${icon("refresh", 14)}</button></div>
    ${items.map(project => {
      const status = [project.needsOkCount && translated(`${project.needsOkCount} awaiting approval`),
        project.activeWorkersCount && translated(`${project.activeWorkersCount} in progress`),
        project.readyToShipCount && translated(`${project.readyToShipCount} ready to review`)].filter(Boolean);
      return `<p>${icon(project.needsOkCount ? "clock" : "hive", 15)}<span><b translate="no">${esc(project.name)}</b> · ${esc(status.join(" · "))}</span></p>`;
    }).join("")}
  </section>`;
}

export function voicePlanHtml(plan: WorkspaceVoicePlan, edit: VoiceStepEdit | null, origin: string, atHome: boolean, snapshot: Snapshot | null): string {
  const draft = plan.phase === "review" || plan.phase === "choose";
  const total = plan.steps.length;
  const id = esc(plan.planId);
  const phase = { briefing: "Workspace briefing", choose: "Choose a task", review: plan.isChecked ? "Checked" : "Draft", result: "Results", canceled: "Canceled" }[plan.phase];
  const confirmed = plan.phase === "review" && plan.isChecked && total > 0;
  const ready = !edit && plan.phase === "review" && total > 0;
  return `<div class="rp-scroll voice-plan" data-testid="voice-plan" data-plan-id="${id}" data-phase="${esc(plan.phase)}">
    <header>
      <div class="vplan-top"><h2>${plan.phase === "briefing" ? "Workspace briefing" : plan.phase === "result" ? "Workspace results" : "Workspace plan"}</h2>
        ${plan.phase === "briefing" ? "" : `<span class="vplan-phase">${phase}</span>`}</div>
      <p role="status">${esc(plan.summary)}</p>
      ${atHome ? "" : `<button type="button" data-act="voice-plan-home" data-plan-id="${id}">${icon("wave", 14)}<span>${esc(translated("Return to " + origin))}</span></button>`}
    </header>
    <ol>${plan.steps.map(step => stepHtml(step, plan, edit)).join("")}</ol>
    ${draft && !confirmed ? briefingHtml(snapshot) : ""}
    <footer>
      ${draft ? `<p>${plan.phase === "choose" ? "Choose a chat for each unclear step. Nothing has started." :
        confirmed ? "Check the targets and permissions before applying." : "Nothing has started. Recheck the targets before applying."}</p>
        <div class="vplan-controls">
          <button type="button" class="btn-ghost btn-sm" data-act="voice-plan-cancel" data-plan-id="${id}">Discard plan</button>
          ${plan.phase !== "review" ? "" : confirmed ?
            `<button type="button" class="vplan-main btn-cta" data-act="voice-plan-apply" data-plan-id="${id}" ${ready ? "" : "disabled"}>${esc(translated("Apply " + total + (total === 1 ? " step" : " steps")))}</button>` :
            `<button type="button" class="vplan-main btn-cta" data-act="voice-plan-refresh" data-plan-id="${id}" ${ready ? "" : "disabled"}>Recheck plan ${icon("chevr", 14)}</button>`}
        </div>` :
        plan.phase !== "canceled" ? `<button type="button" class="btn-sec btn-sm" data-act="voice-plan-refresh" data-plan-id="${id}">Refresh</button>` : ""}
    </footer>
  </div>`;
}
