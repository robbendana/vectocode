import { acts } from "./actions";
import { get, post } from "./api";
import { $, esc, icon } from "./dom";
import { modelText, type ModelRef } from "./fleet-map";
import { translated as tr } from "./i18n";
import { literal, modeLabel, paintWorkPage, shieldLabel, workOwner } from "./modes";
import { askText, confirmBox } from "./overlays";
import { showPanel } from "./panels";
import { activeProject, activeThread, emit, inProject, missingWorktree, on, state, toast } from "./state";

type Plan = { status: "planning" | "awaiting_approval" | "approved" | "stopped"; approvalId?: string; expiresAtMs?: number; plan: string };
type Check = { kind: string; status: string; reason: string; command?: string; exitCode?: number };
interface Report {
  runId: string; worker: string | null; worktree: string; revision: string | null;
  freshness: "current" | "stale" | "unavailable"; checks: Check[]; checkedAt?: string; diffCheck?: string;
  review: { status: string; reason: string; required: boolean; reviewer?: ModelRef };
}
interface Inspection {
  page: "checks" | "plan"; owner: string; id: string; url: string;
  reports?: Report[]; plan?: Plan; busy: boolean; error: string; target?: ModelRef;
}
let active: Inspection | undefined;
let timer: number | undefined;
function matches(i: Inspection) {
  const t = activeThread();
  return i === active && i.owner === workOwner() && state.rpTab === "work" && state.workPage === i.page &&
    !!t && !t.archived && inProject(t.projectId) && (t.worktree || "main") === state.worktree && !missingWorktree() &&
    state.runs.some(r => r.id === i.id && r.threadId === t.id);
}
const completed = (i: Inspection) => state.runs.some(r => r.id === i.id && r.status === "completed");
const planActive = (i: Inspection) => state.runs.some(r => r.id === i.id && r.gear === "VectoFlow" && r.status === "running");

function inspect(id: string, page: Inspection["page"]) {
  if (!id || !state.threadId || !state.runs.some(r => r.id === id && r.threadId === state.threadId)) return;
  const url = page === "checks" ? `/api/runs/${encodeURIComponent(id)}/verification` :
    `/api/threads/${encodeURIComponent(state.threadId)}/runs/${encodeURIComponent(id)}/plan`;
  clearTimeout(timer);
  active = { page, id, url, owner: workOwner(), busy: false, error: "" };
  showPanel("work", page);
  void load(active);
}
export const openRunChecks = (id:string) => inspect(id,"checks");
export const openRunPlan = (id: string) => inspect(id, "plan");

function acceptReports(i: Inspection, result: { reports: Report[] }) {
  if (!Array.isArray(result?.reports) || result.reports.some(r => r.runId !== i.id || !Array.isArray(r.checks) || !r.review))
    throw new Error("The engine did not return checks for this run.");
  i.reports = result.reports;
}

async function load(i: Inspection) {
  if (!matches(i) || i.busy || state.demo) return;
  clearTimeout(timer);
  i.busy = true; i.error = ""; emit("work-page");
  try {
    if (i.page === "checks") {
      const data = await get<{ reports: Report[] }>(i.url);
      if (matches(i)) acceptReports(i, data);
    } else {
      const p = await get<Plan>(i.url);
      if (!matches(i)) return;
      if (!p?.status) throw new Error("The engine did not return a plan.");
      i.plan = p;
      if (p.status === "planning" && planActive(i)) {
        timer = window.setTimeout(() => void load(i), 1800);
      } else if (p.status === "awaiting_approval" && p.expiresAtMs && p.expiresAtMs > Date.now()) {
        timer = window.setTimeout(() => { if (matches(i)) emit("work-page"); }, p.expiresAtMs - Date.now() + 5);
      }
    }
  } catch (error) { i.error = (error as Error).message; }
  finally { i.busy = false; if (matches(i)) emit("work-page"); }
}

const approvable = (i: Inspection) => !!i.plan?.approvalId && !!i.plan.plan?.trim() &&
  i.plan.status === "awaiting_approval" && (i.plan.expiresAtMs ?? 0) > Date.now() &&
  planActive(i) && !i.busy && !i.error && state.shield !== "Plan" && !state.demo;
function planHtml(i: Inspection) {
  const p = i.plan;
  if (!p) return "";
  const approval = p.status === "awaiting_approval";
  const text = approval ? (p.expiresAtMs ?? 0) > Date.now() ? "Review the plan before edits begin." : "This plan expired. Request a new plan." :
    p.status === "approved" ? "Plan approved. Check the run for progress." :
    p.status === "planning" && planActive(i) ? "No plan is waiting for approval yet." : "There is no pending approval for this run.";
  return `<div class="vc-work-block"><b role="status">${text}</b>${p.plan ? `<div class="vc-proof-text" translate="no">${esc(p.plan)}</div>` : ""}
    <small>${literal(state.worktree)} · ${esc(shieldLabel(state.shield))} · ${literal(state.model)}</small></div>
    ${approval && planActive(i) ? `<footer class="vc-work-footer">
      <button class="vc-subtle" data-act="run-cancel" data-id="${esc(i.id)}" ${i.busy ? "disabled" : ""}>Stop</button>
      <button class="btn-cta" data-act="plan-approve" ${approvable(i) ? "" : "disabled"}>Approve and continue</button></footer>` : ""}`;
}
async function approve() {
  const i = active;
  if (!i || !matches(i) || !approvable(i)) return;
  clearTimeout(timer); i.busy = true; emit("work-page");
  try {
    const data = await post(i.url, { approvalId: i.plan!.approvalId, confirmed: true });
    if (data?.status !== "approved" || data.runId !== i.id) throw new Error("Approval unconfirmed. Refresh the plan.");
    i.plan = { ...i.plan!, status: "approved", approvalId: undefined };
  } catch (e) { i.error = (e as Error).message; }
  finally { i.busy = false; if (matches(i)) emit("work-page"); }
}

const labels: Record<string, string> = { lint: "Lint", build: "Build", tests: "Tests", ui: "UI", ux: "UX" };
function reviewerOptions(): ModelRef[] {
  const choices: ModelRef[] = [];
  for (const p of state.providers) {
    if (!p.installed || !["local", "ollama", "claude", "codex"].includes(p.id)) continue;
    const provider = p.id === "ollama" ? "local" : p.id;
    for (const raw of p.models ?? []) {
      const model = raw.replace(/^(?:local|ollama|claude|codex):/i, "");
      if (model && !choices.some(c => c.provider === provider && c.model === model)) choices.push({ model, provider });
    }
  }
  return choices.sort((a, b) => Number(b.provider === "local") - Number(a.provider === "local"));
}
function actionable(i: Inspection, report: Report) {
  return !state.demo && !i.busy && !i.error && !state.busy && completed(i) && report.freshness === "current" && !!report.revision;
}
function reportHtml(i: Inspection, r: Report, index: number) {
  const can = actionable(i, r);
  const candidate = !r.worker;
  const review = r.review;
  const models = reviewerOptions();
  const pending = ["pending", "failed"].includes(review.status) && candidate && can;
  const choice = review.reviewer ?? i.target ?? models[0];
  const action = (type: string, text: string, kind = "") => `<button class="btn-sec btn-sm" data-act="check-decision" data-index="${index}" data-kind="${esc(kind)}" data-action="${type}">${text}</button>`;
  return `<section class="vc-work-block vc-report">
    <header class="vc-work-heading"><h3>${literal(r.worker || tr(i.id.startsWith("run_fleet_") ? "Combined candidate" : "Candidate"))}</h3>
      <span class="${r.freshness !== "current" ? "fleet-warning" : ""}">${esc(tr(r.freshness))}</span></header>
    <small>${literal(r.worktree)} · ${literal(r.revision?.slice(0, 12) ?? tr("No revision"))}${r.checkedAt ? " · " + literal(new Date(r.checkedAt).toLocaleString()) : ""}</small>
    ${r.freshness !== "current" ? '<p class="vc-work-error">Previous results only. This working copy no longer matches the recorded version.</p>' : ""}
    ${r.diffCheck ? `<p>${literal(r.diffCheck)}</p>` : ""}
    ${Object.entries(labels).map(([kind, label]) => {
      const c = r.checks.find(row => row.kind === kind);
      const allowUx = can && kind === "ux" && c && c.status !== "inapplicable" && (!c.command || c.exitCode === 0);
      return `<div class="vc-proof-row"><b>${label}</b><span class="vc-proof-status" data-status="${esc(c?.status)}">${esc(tr(c?.status ?? "unavailable"))}</span>
        <p>${literal(c?.reason || tr("No evidence recorded."))}</p>
        ${c?.command ? `<code translate="no">${esc(c.command)}</code>` : ""}
        ${can && c?.command && state.shield !== "Plan" ? action("run", "Run check", kind) : ""}
        ${allowUx ? `<div class="vc-work-buttons">${action("ux-pass", "Record UX pass", kind)}${action("ux-fail", "Record UX issue", kind)}</div>` : ""}</div>`;
    }).join("")}
    ${candidate ? `<div class="vc-work-block"><b>Independent review</b><small>${esc(tr(review.status))}${review.required ? " · " + tr("Required") : ""}</small>
      <p class="vc-proof-text">${literal(review.reason)}</p>
      ${review.reviewer ? `<small>${literal(modelText(review.reviewer))}</small>` : ""}
      ${pending && !review.reviewer ? models.length ? `<label class="vc-form-field"><span>Review model</span><select id="verification-reviewer">${models.map((model, k) =>
        `<option value="${k}" ${model.provider === choice?.provider && model.model === choice?.model ? "selected" : ""}>${esc(modelText(model))}</option>`).join("")}</select></label>`
        : "<p>No eligible models were returned.</p>" : ""}
      ${pending ? `<div class="vc-work-buttons">${choice ? action("review", "Request review") : ""}${!review.required ? action("waive", "Skip optional review") : ""}</div>` : ""}
    </div>` : ""}</section>`;
}

async function decide(b: HTMLElement) {
  const i = active;
  const r = i?.reports?.[Number(b.dataset.index)];
  if (!i || !r || !matches(i) || !actionable(i, r)) return;
  const verb = b.dataset.action, kind = b.dataset.kind;
  const payload: Record<string, unknown> = {
    projectId: state.projectId ?? "default", threadId: state.threadId, worker: r.worker,
    revision: r.revision, action: verb, confirmed: true,
  };
  const scope = [activeProject()?.name ?? tr("No project"), activeThread()?.title, r.worktree, r.revision!.slice(0, 12)].join(" · ");
  if (verb === "run") {
    const check = r.checks.find(c => c.kind === kind);
    if (!check?.command || state.shield === "Plan") return;
    if (!await confirmBox(tr("Run this project command?"), scope + " · " + check.command + ". " +
        tr("Project scripts will run on this PC with access to project files."), tr("Run check"))) return;
    payload.kind = kind;
  } else if (verb === "ux-pass" || verb === "ux-fail") {
    const passed = verb === "ux-pass";
    const note = await askText(tr(passed ? "Record UX pass" : "Record UX issue"), scope + ". " +
      tr("Describe the journey, keyboard access and recovery you checked."), { okLabel: tr("Record outcome") });
    if (!note?.trim()) return;
    Object.assign(payload, { action: "ux", passed, note: note.trim() });
  } else if (verb === "review") {
    const target = r.review.reviewer ?? reviewerOptions()[Number($<HTMLSelectElement>("#verification-reviewer")?.value)];
    if (!target || r.worker || !await confirmBox(tr("Request independent review?"), scope + " · " + modelText(target) + ". " +
      tr("Send a masked excerpt of tracked changes to this provider for one separate read-only pass."), tr("Request review"))) return;
    payload.reviewer = target;
  } else if (verb === "waive") {
    if (r.worker || r.review.required || !await confirmBox(tr("Skip optional review?"), scope + ". " + tr("No independent opinion will be recorded."), tr("Skip optional review"))) return;
  } else return;
  if (!matches(i) || !actionable(i, r) || !i.reports?.includes(r)) return;
  i.busy = true; emit("work-page");
  try {
    const data = await post(i.url, payload);
    if (matches(i)) acceptReports(i, data);
  } catch (e) { i.error = (e as Error).message; }
  finally { i.busy = false; if (matches(i)) emit("work-page"); }
}

export function renderVerification(host: HTMLElement) {
  const i = active;
  const back = '<button class="vc-subtle" data-act="modes-close">' + icon("back", 14) + ' <span>Work</span></button>';
  if (!i || !matches(i) || state.demo) {
    paintWorkPage(host, "unavailable", back + "<p>Open the original run in a connected project to inspect it.</p>"); return;
  }
  const plan = i.page === "plan";
  const run = state.runs.find(r => r.id === i.id)!;
  const map = i.id.startsWith("run_fleet_") ? `<button class="vc-subtle" data-act="fleet-run" data-id="${esc(i.id)}">Map</button>` : "";
  paintWorkPage(host, i.page + "-" + i.id, `<header class="vc-work-heading"><h2>${plan ? "Review plan" : "Checks"}</h2>
    ${map}<button class="vc-subtle" data-act="check-refresh" ${i.busy ? "disabled" : ""} aria-label="Refresh">${icon("refresh", 16)}</button>${back}</header>
    <small>${esc(modeLabel(run.gear))} · ${literal(activeThread()?.title)} · ${literal(i.id.slice(-8))}</small>
    ${i.error ? `<p class="vc-work-error" role="alert">${esc(i.error)}</p>` : ""}
    ${i.busy ? '<p role="status">Checking…</p>' : ""}
    ${plan ? planHtml(i) : i.reports?.length ? i.reports.map((r, index) => reportHtml(i, r, index)).join("") :
      i.busy || i.error ? "" : "<p>No evidence recorded.</p>"}`);
}

export function initVerification() {
  acts["run-checks"] = b => inspect(b.dataset.id!, "checks");
  acts["run-plan"] = b => openRunPlan(b.dataset.id!);
  acts["check-refresh"] = async () => { if (active) await load(active); };
  acts["plan-approve"] = approve;
  acts["check-decision"] = decide;
  document.addEventListener("change", event => {
    const el = event.target as HTMLSelectElement;
    if (active && matches(active) && el.id === "verification-reviewer") active.target = reviewerOptions()[Number(el.value)];
  });
  on("plan-ready", () => {
    if (active && active.page === "plan" && matches(active)) void load(active);
    else toast("A plan is ready. Open Plan on the running task.");
  });
  const cleanup = () => {
    if (active && !matches(active)) { clearTimeout(timer); active = undefined; }
  };
  on("nav", cleanup); on("rp", cleanup);
}
