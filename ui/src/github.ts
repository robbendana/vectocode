import { spokenField } from "./field-mic";
import { esc, icon, $ } from "./dom";
import { brandIcon } from "./brand-icons";
import { state, emit, on, toast, activeProject } from "./state";
import { post, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import { loadProjects, selectProject } from "./data";
import { confirmBox, askText, closeModal } from "./overlays";
import { effectiveByKey } from "./settings-store";
import { openExternalUrl } from "./native";
import type { GitHubRepo, Project } from "./types";

interface GhStatusResp {
  state?: "not_set_up" | "needs_sign_in" | "connected" | string;
  configured?: boolean;
  connected?: boolean;
  app?: string | null;
  appName?: string | null;
  login?: string | null;
  avatar?: string | null;
  avatarUrl?: string | null;
  repos?: number | GitHubRepo[];
  reposCount?: number;
  refreshed?: number;
  chooseMore?: string | null;
  detail?: string;
}

interface GhPullRequest {
  number: number;
  title: string;
  state: string;
  draft: boolean;
  author: string;
  headBranch: string;
  baseBranch: string;
  url: string;
  updatedAt: string;
}

interface GhIssue {
  number: number;
  title: string;
  state: string;
  author: string;
  labels: string[];
  url: string;
  updatedAt: string;
}

interface ProjectGhOverview {
  hasOrigin?: boolean;
  reviewsAvailable?: boolean;
  isGithub?: boolean;
  isGitHub?: boolean;
  connected: boolean;
  ownerRepo?: string | null;
  remoteUrl?: string | null;
  branch?: string | null;
  ahead: number;
  behind: number;
  pullRequests: GhPullRequest[];
  issues: GhIssue[];
  detail: string;
}

type RepoFilter = "all" | "private" | "public" | "local";

let ghStatus: GhStatusResp = { state: "not_set_up" };
let accountStatusMissing = false;
let repositoriesMissing = false;
let accountRequest = 0;
let ghRepos: GitHubRepo[] = [];
let repoQuery = "";
let repoFilter: RepoFilter = "all";
let reposOpen = false;
let ghBusy = false;
let projState: { projectId: string | null; worktree: string; data: ProjectGhOverview | null; loading: boolean } = {
  projectId: null,
  worktree: "",
  data: null,
  loading: false,
};
let githubRequest = 0;

function currentCheckout(): boolean {
  return projState.projectId === state.projectId && projState.worktree === state.worktree;
}

function statusPhase(): "not_set_up" | "needs_sign_in" | "connected" {
  if (ghStatus.state === "connected" || ghStatus.connected === true) return "connected";
  if (ghStatus.state === "needs_sign_in" || ghStatus.configured === true) return "needs_sign_in";
  return "not_set_up";
}

function safeHttps(url?: string | null): string | null {
  const s = (url ?? "").trim();
  return /^https?:\/\/[^\s"'<>]+$/i.test(s) ? s : null;
}

export function githubConnected(): boolean {
  return statusPhase() === "connected";
}

export function githubReposList(): { fullName: string; private: boolean; defaultBranch: string }[] {
  return ghRepos.map((r) => ({
    fullName: r.fullName,
    private: !!r.private,
    defaultBranch: r.defaultBranch || "main",
  }));
}

function matchingLocalProject(r: GitHubRepo): Project | undefined {
  const full = (r.fullName || "").trim().toLowerCase();
  const shortName = (r.name || r.fullName.split("/").pop() || "").trim().toLowerCase();
  if (!shortName) return undefined;
  return state.projects.find((p) => {
    if (p.archived) return false;
    const pName = (p.name || "").trim().toLowerCase();
    const pLeaf = (p.path || "").split(/[\\/]/).filter(Boolean).pop()?.toLowerCase() ?? "";
    return pName === full || pName === shortName || pLeaf === shortName;
  });
}

export async function refreshGithubStatus(): Promise<void> {
  const request = ++accountRequest;
  const st = await tryGet<GhStatusResp | null>("/api/github/status", null);
  if (request !== accountRequest) return;
  accountStatusMissing = !st;
  repositoriesMissing = false;
  ghStatus = st ?? { state: "not_set_up" };
  if (githubConnected()) {
    const r = await tryGet<{ repos: GitHubRepo[] } | null>("/api/github/repos", null);
    if (request !== accountRequest) return;
    repositoriesMissing = !Array.isArray(r?.repos);
    ghRepos = Array.isArray(r?.repos) ? r.repos : [];
  } else {
    ghRepos = [];
  }
  emit("github", "settings");
}

export async function handleGithubRedirectOnBoot(): Promise<void> {
  const sp = new URLSearchParams(location.search);
  const gh = sp.get("github");
  if (!gh) return;
  const why = sp.get("why") ?? "";
  sp.delete("github");
  sp.delete("why");
  const nextQuery = sp.toString();
  const cleanUrl = location.pathname + (nextQuery ? `?${nextQuery}` : "") + location.hash;
  history.replaceState(null, "", cleanUrl);

  await refreshGithubStatus();
  if (gh === "connected") {
    toast("GitHub connected.");
  } else if (gh === "error") {
    toast(why || "GitHub connection did not finish.", true);
  }
  state.view = "settings";
  state.settingsSection = "github";
  emit("nav", "settings");
}

function filteredRepos(): GitHubRepo[] {
  const qv = repoQuery.trim().toLowerCase();
  return ghRepos.filter((r) => {
    if (repoFilter === "private" && !r.private) return false;
    if (repoFilter === "public" && r.private) return false;
    if (repoFilter === "local" && !matchingLocalProject(r)) return false;
    if (qv && !r.fullName.toLowerCase().includes(qv)) return false;
    return true;
  });
}

function repoRowsHtml(): string {
  if (repositoriesMissing) return '<div class="empty-note" role="status">Could not load repositories. Click Refresh to try again.</div>';
  const list = filteredRepos();
  if (!ghRepos.length) {
    return '<div class="empty-note" style="padding:12px 0">No repositories shared yet. Choose repositories on GitHub, then click Refresh.</div>';
  }
  if (!list.length) {
    return `<div class="empty-note" style="padding:12px 0">No repositories match ${repoQuery.trim() ? `"${esc(repoQuery.trim())}"` : "this filter"}.</div>`;
  }
  return list
    .slice(0, 120)
    .map((r) => {
      const local = matchingLocalProject(r);
      return `<div class="gh-row">
        <div style="display:flex;flex-direction:column;gap:2px;min-width:0;flex:1">
          <span class="mono ell" style="font-size:13px;color:var(--text)">${esc(r.fullName)}</span>
          <span class="gh-repo-meta">
            <span>${r.private ? "Private" : "Public"} · ${esc(r.defaultBranch || "main")}</span>
            ${local ? '<span class="gh-repo-in">In VectoCode</span>' : ""}
          </span>
        </div>
        ${local
          ? `<button type="button" class="btn-sec btn-sm" data-act="gh-open-local" data-project-id="${esc(local.id)}">Open project</button>`
          : `<button type="button" class="btn-sec btn-sm" data-act="gh-clone" data-repo="${esc(r.fullName)}" ${ghBusy ? "disabled" : ""}>Open in VectoCode</button>`}
      </div>`;
    })
    .join("");
}

export function githubSettingsHtml(): string {
  const phase = statusPhase();
  if (phase !== "connected") {
    const signedOut = phase === "needs_sign_in";
    const app = ghStatus.app || ghStatus.appName || "VectoCode";
    return `<div data-testid="github-settings">
      <div class="set-service">
        <div class="set-service-icon">${brandIcon("github", 26)}</div>
        <div><strong>${accountStatusMissing ? "GitHub status offline" : signedOut ? "Sign in to GitHub" : "Connect your GitHub account"}</strong>
        <p>${accountStatusMissing ? "Check that the local engine is running, then refresh your account status."
          : signedOut ? `${esc(app)} is ready. Sign in to review your repository access.`
          : "Set up the GitHub app in your browser. Credentials stay encrypted in your computer's keychain."}</p></div>
        <div class="btn-row">${accountStatusMissing ? "" : signedOut
          ? `<button type="button" class="btn-cta" data-testid="github-signin-btn" data-act="gh-signin" ${ghBusy ? "disabled" : ""}>Sign in with GitHub ${icon("external", 14)}</button>`
          : `<button type="button" class="btn-cta" data-testid="github-connect-btn" data-act="gh-connect" ${ghBusy ? "disabled" : ""}>Connect GitHub ${icon("external", 14)}</button>`}
          <button type="button" class="btn-sec" data-act="gh-refresh-status" ${ghBusy ? "disabled" : ""}>${icon("refresh", 14)} Refresh</button>
        </div>
      </div>
      <div class="setting-group"><h3>Repository access</h3>
        <div class="set-link-row">${icon("lock", 18)}<div><strong>Choose repositories on GitHub</strong>
          <p>Limit VectoCode to only the repositories you want to work with.</p></div></div>
        <div class="set-link-row">${icon("branch", 18)}<div><strong>Review changes before publishing</strong>
          <p>Open a repository here, inspect your changes, and confirm before pushing commits.</p></div></div>
      </div>
    </div>`;
  }

  const login = ghStatus.login || "connected";
  const avatar = safeHttps(ghStatus.avatar ?? ghStatus.avatarUrl);
  const chooseMore = safeHttps(ghStatus.chooseMore);
  const totalCount = ghRepos.length || (typeof ghStatus.repos === "number" ? ghStatus.repos : ghStatus.reposCount ?? 0);
  const privCount = ghRepos.filter((r) => r.private).length;
  const pubCount = ghRepos.filter((r) => !r.private).length;
  const localCount = ghRepos.filter((r) => !!matchingLocalProject(r)).length;
  const shownList = reposOpen || repoQuery.trim().length > 0;

  const filterTabs: { id: RepoFilter; label: string; count: number }[] = [
    { id: "all", label: "All", count: totalCount },
    { id: "private", label: "Private", count: privCount },
    { id: "public", label: "Public", count: pubCount },
    { id: "local", label: "In VectoCode", count: localCount },
  ];

  return `<div data-testid="github-settings">
    <div class="gh-account-row">
      <div class="gh-account-id">
        ${avatar ? `<img class="gh-avatar" src="${esc(avatar)}" alt="${esc(login)}">` : brandIcon("github", 26)}
        <div style="min-width:0">
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <strong>@${esc(login)}</strong>
            <span class="prov-acct-status is-ok"><span class="dot6 green" aria-hidden="true"></span><span>Connected</span></span>
          </div>
          <div class="s" style="font-size:12.5px;color:var(--text-2);margin-top:2px">${totalCount} ${totalCount === 1 ? "repository" : "repositories"} synced${localCount ? ` · ${localCount} in VectoCode` : ""}</div>
        </div>
      </div>
      <div class="btn-row">
        <button type="button" class="btn-sec btn-sm" data-act="gh-refresh-repos" ${ghBusy ? "disabled" : ""}>${icon("refresh", 13)} Refresh</button>
        ${chooseMore ? `<button type="button" class="btn-sec btn-sm ext-key-link" data-act="gh-open-external" data-url="${esc(chooseMore)}">Manage on GitHub ${icon("external", 12)}</button>` : ""}
        <button type="button" class="btn-ghost btn-sm btn-danger" data-act="gh-disconnect" ${ghBusy ? "disabled" : ""}>Disconnect</button>
      </div>
    </div>

    <div class="gh-drawer-bar">
      <button type="button" class="gh-drawer-toggle" data-act="gh-toggle-repos" aria-expanded="${shownList}" aria-controls="gh-repo-list">
        ${icon("chev", 14)}
        <span>Repositories</span>
        <span class="gh-drawer-sub">${shownList ? `Showing ${filteredRepos().length} of ${totalCount}` : `${totalCount} available · click to expand`}</span>
      </button>
    </div>

    <div class="filter-bar gh-filters" role="tablist" aria-label="Filter repositories">
      ${filterTabs.map((t) => `<button type="button" role="tab" aria-selected="${repoFilter === t.id}" class="${repoFilter === t.id ? "on" : ""}" data-act="gh-filter" data-filter="${t.id}">${esc(t.label)}<span class="gh-tab-count">${t.count}</span></button>`).join("")}
    </div>

    <div class="gh-drawer-controls">
      <input class="field" id="gh-repo-search" type="search" placeholder="Search ${totalCount} repositories..." aria-label="Search repositories" autocomplete="off" spellcheck="false" value="${esc(repoQuery)}">
    </div>

    <div class="gh-list" id="gh-repo-list" ${shownList ? "" : "hidden"}>${repoRowsHtml()}</div>
  </div>`;
}

async function loadProjectGithub(projectId: string): Promise<void> {
  if (!projectId || state.projectId !== projectId || (currentCheckout() && projState.loading)) return;
  const worktree = state.worktree;
  const request = ++githubRequest;
  projState = { projectId, worktree, data: currentCheckout() ? projState.data : null, loading: true };
  const ov = await tryGet<ProjectGhOverview | null>(`/api/projects/${encodeURIComponent(projectId)}/github${q({ worktree })}`, null);
  if (request !== githubRequest) return;
  projState.loading = false;
  if (!currentCheckout()) return;
  projState.data = ov;
  if (state.rpTab === "changes") emit("github");
}

export function projectGithubStripHtml(): string {
  const pid = state.projectId;
  if (!pid) return "";
  if (!currentCheckout()) void loadProjectGithub(pid);
  const ov = currentCheckout() ? projState.data : null;
  if (!ov) {
    return `<div class="gh-strip" data-testid="project-github-strip">
      <div class="rp-sec-label" style="margin-bottom:0"><span style="display:inline-flex;align-items:center;gap:6px">${brandIcon("github", 14)}<span>GitHub</span></span><span class="n">${projState.loading ? "Checking..." : "Offline"}</span></div>
    </div>`;
  }

  const isGh = Boolean(ov.isGithub ?? ov.isGitHub);
  if (!isGh || !ov.ownerRepo) {
    return `<div class="gh-strip" data-testid="project-github-strip">
      <div class="rp-sec-label" style="margin-bottom:0">
        <span style="display:inline-flex;align-items:center;gap:6px">${icon("github", 13)}<span>GitHub</span></span>
        <span class="n">${ov.hasOrigin ? "Other Git remote" : "No GitHub origin"}</span>
      </div>
      <div class="empty-note">${esc(ov.detail || "This project folder is not linked to GitHub yet.")}</div>
      <div class="btn-row">
        ${ov.hasOrigin ? "" : githubConnected()
          ? `<button class="btn-sec btn-sm" data-act="gh-create-repo" ${ghBusy || !ov.branch ? "disabled" : ""}>Create private repository</button>`
          : `<button class="btn-sec btn-sm" data-act="gh-open-settings">Connect GitHub</button>`}
      </div>
    </div>`;
  }

  const branch = ov.branch || "No branch selected";
  const blocked = ghBusy || !ov.branch || !ov.connected;
  const prs = ov.pullRequests ?? [];
  const syncBits: string[] = [];
  if (ov.ahead > 0) syncBits.push(`+${ov.ahead} ahead`);
  if (ov.behind > 0) syncBits.push(`-${ov.behind} behind`);

  return `<div class="gh-strip" data-testid="project-github-strip">
    <div class="rp-sec-label" style="margin-bottom:0">
      <span style="display:inline-flex;align-items:center;gap:6px;min-width:0">${brandIcon("github", 14)}<span class="mono ell">${esc(ov.ownerRepo)}</span></span>
      <button class="x-btn" style="width:22px;height:22px" data-act="gh-proj-refresh" title="Refresh GitHub status" aria-label="Refresh GitHub status">${icon("refresh", 12)}</button>
    </div>
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:12px;color:var(--text-2)">
      <span style="display:inline-flex;align-items:center;gap:4px">${icon("branch", 11)}<span class="mono">${esc(branch)}</span></span>
      ${syncBits.length ? `<span class="mono" style="color:var(--vecto)">${esc(syncBits.join(" · "))}</span>` : ""}
      <span style="margin-left:auto;color:var(--text-3)">${ov.reviewsAvailable === false ? "Reviews offline" : `${prs.length}${prs.length === 15 ? "+" : ""} open review${prs.length === 1 ? "" : "s"}`}</span>
    </div>
    <div class="btn-row">
      <button class="btn-sec btn-sm" data-act="gh-push" ${blocked ? "disabled" : ""}>Push commits</button>
      <button class="btn-sec btn-sm" data-act="gh-latest" ${blocked ? "disabled" : ""}>Update branch</button>
      <button class="btn-cta btn-sm" data-act="gh-pr-open" ${blocked ? "disabled" : ""}>Open review request</button>
      ${!ov.connected ? `<button class="btn-ghost btn-sm" data-act="gh-open-settings">Sign in</button>` : ""}
    </div>
    ${prs.length ? `<div style="display:flex;flex-direction:column;gap:4px;padding-top:4px;border-top:1px solid var(--line)">${prs.slice(0, 4).map((pr) => {
      const link = safeHttps(pr.url);
      return `<div style="display:flex;align-items:center;gap:6px;font-size:12px;min-width:0">
        <span class="mono" style="color:var(--green);flex-shrink:0">#${pr.number}</span>
        <span class="ell" style="flex:1;color:var(--text-2)">${esc(pr.title)}</span>
        <span class="mono" style="font-size:12px;color:var(--text-3);flex-shrink:0">${esc(pr.headBranch)}</span>
        ${link ? `<button type="button" class="x-btn" style="width:22px;height:22px;flex-shrink:0" data-act="gh-open-external" data-url="${esc(link)}" aria-label="Open PR #${pr.number} on GitHub" title="Open on GitHub">${icon("external", 11)}</button>` : ""}
      </div>`;
    }).join("")}</div>` : ""}
  </div>`;
}

export async function cloneGithubRepo(fullName: string): Promise<void> {
  if (!fullName || ghBusy) return;
  const { projectId, threadId, worktree } = state;
  const current = () => state.projectId === projectId && state.threadId === threadId && state.worktree === worktree;
  ghBusy = true;
  emit("settings", "github");
  try {
    const r = await post<{ project: { id: string; name: string } }>("/api/github/projects", { repo: fullName });
    if (current()) closeModal();
    await loadProjects();
    if (!current()) {
      toast(`Copied ${r?.project?.name || fullName}. Open it from Projects when you're ready.`);
      return;
    }
    if (r?.project?.id) await selectProject(r.project.id);
    toast(`Opened ${r?.project?.name || fullName} in VectoCode.`);
  } catch (e) {
    toast(e instanceof ApiError && e.status === 0 ? "The engine is not running." : (e as Error).message, true);
  } finally {
    ghBusy = false;
    emit("settings", "github", "projects");
  }
}

function submitManifestForm(action: string, manifest: string): void {
  const form = document.createElement("form");
  form.method = "POST";
  form.action = action;
  form.target = "_blank";
  form.style.display = "none";
  const input = document.createElement("input");
  input.type = "hidden";
  input.name = "manifest";
  input.value = manifest;
  form.appendChild(input);
  document.body.appendChild(form);
  form.submit();
  setTimeout(() => form.remove(), 1000);
}

let ghPollTimer: number | undefined;
function stopGithubPoll(): void {
  if (ghPollTimer !== undefined) {
    clearInterval(ghPollTimer);
    ghPollTimer = undefined;
  }
}
function pollGithubUntilConnected(): void {
  stopGithubPoll();
  let tries = 0;
  ghPollTimer = window.setInterval(async () => {
    tries++;
    await refreshGithubStatus();
    if (githubConnected()) {
      stopGithubPoll();
      toast("GitHub connected.");
    } else if (tries >= 36) {
      stopGithubPoll();
    }
  }, 2500);
}

function openCreatePrModal(pid: string, ov: ProjectGhOverview): void {
  const host = document.getElementById("overlay-host");
  if (!host || !ov.branch || !ov.ownerRepo) return;
  const worktree = state.worktree;
  const baseDefault = activeProject()?.defaultBranch || "main";
  const headBranch = ov.branch;
  const attrEnabled = effectiveByKey("gitAttribution.enabled") !== false;
  const prFooter = attrEnabled ? String(effectiveByKey("gitAttribution.prFooter") ?? "").trim() : "";

  host.innerHTML = "";
  const bg = document.createElement("div");
  bg.className = "overlay-bg";
  bg.innerHTML = `<div class="modal" role="dialog" aria-modal="true" data-testid="gh-pr-modal">
    <div class="modal-head"><span>Open review request</span><button class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <div style="padding:14px;display:flex;flex-direction:column;gap:10px">
      <div class="wc-s mono">${esc(ov.ownerRepo)} · ${esc(headBranch)} &rarr; <span id="gh-pr-destination">${esc(baseDefault)}</span></div>
      <div class="wc-s">Only commits already pushed to GitHub are included. Local edits stay on this device.</div>
      <label class="sr" for="gh-pr-title">Title for your changes</label>
      <input class="field" id="gh-pr-title" placeholder="Short title for your changes" style="height:34px">
      <label class="sr" for="gh-pr-body">Description</label>
      ${spokenField("Description", `<textarea class="field" id="gh-pr-body" rows="5" placeholder="Briefly describe what changed and why..." style="font-family:var(--font);font-size:13px"></textarea>`)}
      <details class="adv-fold">
        <summary>Advanced: target branch</summary>
        <div style="margin-top:8px">
          <label class="s" for="gh-pr-base" style="display:block;margin-bottom:4px">Main branch to update (usually ${esc(baseDefault)})</label>
          <input class="field mono" id="gh-pr-base" value="${esc(baseDefault)}" placeholder="Target branch (e.g. main)" style="height:34px;width:100%">
        </div>
      </details>
      ${prFooter ? `<div class="wc-s">Auto-footer: <span class="mono">${esc(prFooter)}</span></div>` : ""}
      <label style="display:flex;align-items:center;gap:8px;font-size:12.5px;color:var(--text-2);cursor:pointer">
        <input type="checkbox" id="gh-pr-draft"> Save as a draft (not ready to merge yet)
      </label>
      <div class="btn-row" style="justify-content:flex-end">
        <button class="btn-ghost" data-x>Cancel</button>
        <button class="btn-cta" id="gh-pr-submit">Open review request</button>
      </div>
    </div>
  </div>`;
  bg.addEventListener("mousedown", (e) => {
    if (e.target === bg) closeModal();
  });
  host.appendChild(bg);
  bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", closeModal));
  const titleEl = $<HTMLInputElement>("#gh-pr-title", bg)!;
  const baseEl = $<HTMLInputElement>("#gh-pr-base", bg)!;
  const bodyEl = $<HTMLTextAreaElement>("#gh-pr-body", bg)!;
  const draftEl = $<HTMLInputElement>("#gh-pr-draft", bg)!;
  const submitBtn = $<HTMLButtonElement>("#gh-pr-submit", bg)!;
  baseEl.addEventListener("input", () => {
    $("#gh-pr-destination", bg)!.textContent = baseEl.value.trim() || baseDefault;
  });
  titleEl.focus();

  submitBtn.addEventListener("click", async () => {
    if (state.projectId !== pid || state.worktree !== worktree) {
      toast("The selected folder changed. Reopen the review request.", true);
      return;
    }
    if ((baseEl.value.trim() || baseDefault) === headBranch) {
      toast("Choose a target branch different from your current branch.", true);
      baseEl.closest("details")?.setAttribute("open", "");
      baseEl.focus();
      return;
    }
    const title = titleEl.value.trim();
    if (!title) { toast("Enter a short title for your changes first.", true); titleEl.focus(); return; }
    let body = bodyEl.value.trim();
    if (prFooter && !body.includes(prFooter)) {
      body = body ? `${body}\n\n---\n${prFooter}` : prFooter;
    }
    submitBtn.disabled = true;
    try {
      const r = await post<{ pullRequest: GhPullRequest }>(`/api/projects/${encodeURIComponent(pid)}/github/pr`, {
        title,
        body,
        worktree,
        head: headBranch,
        ownerRepo: ov.ownerRepo,
        base: baseEl.value.trim() || baseDefault,
        draft: draftEl.checked,
      });
      if (bg.isConnected) closeModal();
      toast(`Review request #${r.pullRequest.number} opened on GitHub.`);
      await loadProjectGithub(pid);
    } catch (e) {
      submitBtn.disabled = false;
      toast(e instanceof ApiError && e.status === 0 ? "Review status unknown. Check GitHub before retrying." : (e as Error).message, true);
    }
  });
}

export function initGithub(): void {
  on("projects", () => {
    if (state.projectId) void loadProjectGithub(state.projectId);
  });
  on("changes", () => {
    if (state.projectId && !currentCheckout()) void loadProjectGithub(state.projectId);
  });

  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.id === "gh-repo-search") {
      repoQuery = t.value;
      if (repoQuery.trim()) reposOpen = true;
      const list = document.getElementById("gh-repo-list");
      const toggle = document.querySelector<HTMLElement>('[data-act="gh-toggle-repos"]');
      if (list) {
        list.hidden = !(reposOpen || repoQuery.trim().length > 0);
        list.innerHTML = repoRowsHtml();
      }
      if (toggle) toggle.setAttribute("aria-expanded", String(reposOpen || repoQuery.trim().length > 0));
    }
  });

  acts["gh-toggle-repos"] = () => {
    reposOpen = !reposOpen;
    emit("settings");
  };

  acts["gh-filter"] = (b) => {
    const next = b.dataset.filter as RepoFilter;
    if (next === "all" || next === "private" || next === "public" || next === "local") {
      repoFilter = next;
      reposOpen = true;
      emit("settings");
    }
  };

  acts["gh-open-local"] = async (b) => {
    const pid = b.dataset.projectId;
    if (!pid) return;
    await selectProject(pid);
    state.view = "chat";
    emit("nav");
  };

  acts["gh-refresh-status"] = () => void refreshGithubStatus();

  acts["gh-open-external"] = async (b) => {
    const url = b.dataset.url;
    if (!url) return;
    await openExternalUrl(url);
    toast("Opened GitHub in your browser. Click Refresh when finished.");
  };

  acts["gh-connect"] = async () => {
    ghBusy = true;
    emit("settings");
    try {
      const r = await post<{ action: string; manifest: string; launchUrl?: string }>("/api/github/setup", { origin: location.origin });
      if (!r?.action || !r?.manifest) throw new Error("GitHub setup details were incomplete.");
      let opened = false;
      if (r.launchUrl) {
        try {
          await post("/api/system/open-external", { url: r.launchUrl });
          opened = true;
        } catch {
          opened = false;
        }
      }
      if (opened) {
        toast("Opened GitHub in your browser. Approve setup there and VectoCode will connect automatically.");
      } else {
        submitManifestForm(r.action, r.manifest);
      }
      pollGithubUntilConnected();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "GitHub setup needs the engine running." : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("settings");
    }
  };

  acts["gh-signin"] = async () => {
    ghBusy = true;
    emit("settings");
    try {
      const r = await post<{ url: string; install?: string }>("/api/github/sign-in", { origin: location.origin });
      if (!r?.url) throw new Error("GitHub sign-in link was missing.");
      let opened = false;
      try {
        await post("/api/system/open-external", { url: r.url });
        opened = true;
      } catch {
        opened = false;
      }
      if (opened) {
        toast("Opened GitHub sign-in in your browser. Finish there and VectoCode will connect automatically.");
      } else {
        window.open(r.url, "_blank", "noopener");
      }
      pollGithubUntilConnected();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Sign-in needs the engine running." : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("settings");
    }
  };

  acts["gh-refresh-repos"] = async () => {
    ghBusy = true;
    emit("settings");
    try {
      const r = await post<{ count: number; repos: GitHubRepo[] }>("/api/github/refresh", {});
      ghRepos = Array.isArray(r?.repos) ? r.repos : ghRepos;
      if (Array.isArray(r?.repos)) repositoriesMissing = false;
      toast(`Synced ${r?.count ?? ghRepos.length} repositories.`);
      await refreshGithubStatus();
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "The engine is not running." : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("settings");
    }
  };

  acts["gh-disconnect"] = async () => {
    if (!(await confirmBox("Disconnect GitHub?", "Your saved GitHub session will be removed from this device. Your local code stays untouched.", "Disconnect"))) return;
    stopGithubPoll();
    ghBusy = true;
    emit("settings");
    try {
      await post("/api/github/disconnect", {});
      ghRepos = [];
      reposOpen = false;
      toast("GitHub disconnected.");
      await refreshGithubStatus();
    } catch (e) {
      toast((e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("settings");
    }
  };

  acts["gh-clone"] = (b) => {
    const repo = b.dataset.repo;
    if (repo) void cloneGithubRepo(repo);
  };

  acts["gh-open-settings"] = () => {
    state.view = "settings";
    state.settingsSection = "github";
    emit("nav");
  };

  acts["gh-proj-refresh"] = () => {
    if (state.projectId) void loadProjectGithub(state.projectId);
  };

  const syncBranch = async (action: "push" | "latest") => {
    const { projectId: pid, worktree } = state;
    const ov = currentCheckout() ? projState.data : null;
    if (!pid || !ov?.ownerRepo || !ov.branch || !ov.connected || ghBusy) return;
    const { ownerRepo, branch } = ov;
    const push = action === "push";
    const ok = push
      ? await confirmBox("Push commits?", `Send commits from "${branch}" to ${ownerRepo} on GitHub? Local edits stay on this device.`, "Push commits")
      : await confirmBox("Update branch?", `Get "${branch}" from ${ownerRepo}. If the folder is clean and Git can move it forward safely, your local files will update.`, "Update branch");
    if (!ok || state.projectId !== pid || state.worktree !== worktree || ghBusy) return;
    ghBusy = true;
    emit("github");
    try {
      const result = await post<{ branch: string; message?: string }>(
        `/api/projects/${encodeURIComponent(pid)}/github/${action}`, { branch, worktree, ownerRepo },
      );
      toast(push ? `Pushed commits from "${result.branch}" to ${ownerRepo}.` : result.message || "Branch checked.");
      if (state.projectId !== pid || state.worktree !== worktree) return;
      await loadProjectGithub(pid);
      if (!push) emit("changes", "files");
    } catch (e) {
      const unknown = e instanceof ApiError && e.status === 0;
      toast(unknown ? (push ? "Push status unknown. Check the remote commit on GitHub before trying again." : "Update status unknown. Check the selected branch before trying again.") : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("github");
    }
  };
  acts["gh-push"] = () => syncBranch("push");
  acts["gh-latest"] = () => syncBranch("latest");

  acts["gh-pr-open"] = () => {
    const pid = state.projectId;
    if (!pid || !currentCheckout() || !projState.data?.connected) return;
    openCreatePrModal(pid, projState.data);
  };

  acts["gh-create-repo"] = async () => {
    const { projectId: pid, worktree } = state;
    const branch = currentCheckout() ? projState.data?.branch : null;
    if (!pid || !branch) return;
    const p = activeProject();
    const name = await askText("Create a private repository", "Repository name", {
      value: p?.name?.trim().replace(/[^a-zA-Z0-9._-]+/g, "-").replace(/^\.+|\.git$/gi, "").slice(0, 100) || "my-project",
      okLabel: "Continue",
    });
    if (!name?.trim()) return;
    if (!(await confirmBox("Create and push?", `Create or finish linking "${name.trim()}" privately on GitHub and send commits from "${branch}" to its default branch? Local edits stay here.`, "Create and push"))) return;
    if (state.projectId !== pid || state.worktree !== worktree) return;
    ghBusy = true;
    emit("github");
    try {
      const r = await post<{ repo: string; state: string; allowUrl?: string }>(
        `/api/projects/${encodeURIComponent(pid)}/github/create-repo`,
        { name, worktree, branch }
      );
      if (r.state === "needs_allow") {
        toast(`Allow ${r.repo} on GitHub, then retry with the same name. No commits were sent.`, true);
      } else {
        toast(`Linked and pushed to ${r.repo}.`);
      }
      await loadProjectGithub(pid);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "Publication status unknown. Check GitHub for that repository and its commits before trying again." : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("github");
    }
  };
}
