import { esc, icon, $ } from "./dom";
import { state, emit, on, toast, activeProject } from "./state";
import { get, post, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import { loadProjects, selectProject } from "./data";
import { confirmBox, askText, closeModal } from "./overlays";
import { effectiveByKey } from "./settings-store";
import { openExternalUrl } from "./native";
import type { GitHubRepo } from "./types";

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

let ghStatus: GhStatusResp = { state: "not_set_up" };
let ghRepos: GitHubRepo[] = [];
let repoQuery = "";
let ghBusy = false;
let projState: { projectId: string | null; data: ProjectGhOverview | null; loading: boolean } = {
  projectId: null,
  data: null,
  loading: false,
};
let projFetchInFlight: string | null = null;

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

export async function refreshGithubStatus(): Promise<void> {
  const st = await tryGet<GhStatusResp>("/api/github/status", { state: "not_set_up" });
  ghStatus = st ?? { state: "not_set_up" };
  if (githubConnected()) {
    const r = await tryGet<{ repos: GitHubRepo[] }>("/api/github/repos", { repos: [] });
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
  if (!qv) return ghRepos;
  return ghRepos.filter((r) => r.fullName.toLowerCase().includes(qv));
}

function repoRowsHtml(): string {
  const list = filteredRepos();
  if (!ghRepos.length) {
    return `<div class="empty-note" style="padding:10px 0">No repositories shared yet. Click Choose repositories on GitHub, then Refresh.</div>`;
  }
  if (!list.length) {
    return `<div class="empty-note" style="padding:10px 0">No repositories match "${esc(repoQuery)}".</div>`;
  }
  return list
    .slice(0, 80)
    .map(
      (r) => `<div class="gh-row">
        <div style="display:flex;flex-direction:column;gap:2px;min-width:0">
          <span class="mono ell" style="font-size:12.5px;color:var(--text)">${esc(r.fullName)}</span>
          <span style="font-size:11px;color:var(--text-3)">${r.private ? "Private" : "Public"} · ${esc(r.defaultBranch || "main")}</span>
        </div>
        <button class="btn-sec btn-sm" data-act="gh-clone" data-repo="${esc(r.fullName)}" ${ghBusy ? "disabled" : ""}>Open in VectoCode</button>
      </div>`
    )
    .join("");
}

export function githubSettingsHtml(): string {
  const phase = statusPhase();
  if (phase === "not_set_up") {
    return `<div class="hline-card" data-testid="github-settings">
      <div class="hrow">
        <div class="txt">
          <div class="t">${icon("github", 15)}<span>Connect GitHub</span></div>
          <div class="s">Connect once in your browser—VectoCode handles security automatically with your computer's keychain. No passwords or tokens to copy.</div>
        </div>
        <div class="ctl">
          <button class="btn-cta btn-sm" data-testid="github-connect-btn" data-act="gh-connect" ${ghBusy ? "disabled" : ""}>Connect GitHub</button>
          <button class="btn-sec btn-sm" data-act="gh-refresh-status" ${ghBusy ? "disabled" : ""}>Refresh</button>
        </div>
      </div>
    </div>`;
  }

  if (phase === "needs_sign_in") {
    const appSlug = ghStatus.app || ghStatus.appName || "VectoCode";
    return `<div class="hline-card" data-testid="github-settings">
      <div class="hrow">
        <div class="txt">
          <div class="t">${icon("github", 15)}<span>GitHub ready to sign in</span><span class="badge blue">${esc(appSlug)}</span></div>
          <div class="s">Sign in with GitHub to pick which repositories VectoCode can open and save changes to.</div>
        </div>
        <div class="ctl">
          <button class="btn-cta btn-sm" data-testid="github-signin-btn" data-act="gh-signin" ${ghBusy ? "disabled" : ""}>Sign in with GitHub</button>
          <button class="btn-sec btn-sm" data-act="gh-refresh-status" ${ghBusy ? "disabled" : ""}>Refresh</button>
        </div>
      </div>
    </div>`;
  }

  const login = ghStatus.login || "connected";
  const avatar = safeHttps(ghStatus.avatar ?? ghStatus.avatarUrl);
  const chooseMore = safeHttps(ghStatus.chooseMore);
  const count = ghRepos.length || (typeof ghStatus.repos === "number" ? ghStatus.repos : ghStatus.reposCount ?? 0);

  return `<div data-testid="github-settings" style="display:flex;flex-direction:column;gap:10px">
    <div class="hline-card">
      <div class="hrow">
        <div class="txt">
          <div class="t" style="gap:8px">
            ${avatar ? `<img src="${esc(avatar)}" alt="${esc(login)}" style="width:20px;height:20px;border-radius:50%;object-fit:cover">` : icon("github", 15)}
            <span>@${esc(login)}</span>
            <span class="badge green">Connected</span>
            <span class="mono" style="font-size:11px;color:var(--text-3)">${count} ${count === 1 ? "repository" : "repositories"}</span>
          </div>
          <div class="s">Open any repository directly in VectoCode or save changes and open review requests safely.</div>
        </div>
        <div class="ctl">
          <button class="btn-sec btn-sm" data-act="gh-refresh-repos" ${ghBusy ? "disabled" : ""}>Refresh</button>
          ${chooseMore ? `<button type="button" class="btn-sec btn-sm ext-key-link" style="display:inline-flex;align-items:center;gap:5px" data-act="gh-open-external" data-url="${esc(chooseMore)}">Choose repositories on GitHub ${icon("external", 11)}</button>` : ""}
          <button class="btn-ghost btn-sm btn-danger" data-act="gh-disconnect" ${ghBusy ? "disabled" : ""}>Disconnect</button>
        </div>
      </div>
    </div>
    <input class="field" id="gh-repo-search" type="search" placeholder="Search repositories..." aria-label="Search repositories" value="${esc(repoQuery)}" style="width:100%;height:32px">
    <div class="gh-list" id="gh-repo-list">${repoRowsHtml()}</div>
  </div>`;
}

async function loadProjectGithub(projectId: string): Promise<void> {
  if (!projectId || projFetchInFlight === projectId) return;
  projFetchInFlight = projectId;
  projState = { projectId, data: projState.projectId === projectId ? projState.data : null, loading: true };
  try {
    const ov = await tryGet<ProjectGhOverview | null>(`/api/projects/${encodeURIComponent(projectId)}/github`, null);
    if (state.projectId === projectId) {
      projState = { projectId, data: ov, loading: false };
      if (state.rpTab === "changes") emit("github");
    }
  } finally {
    if (projFetchInFlight === projectId) projFetchInFlight = null;
    if (state.projectId === projectId) projState.loading = false;
  }
}

function activeBranch(ov?: ProjectGhOverview | null): string {
  const wt = state.worktrees.find((w) => w.name === state.worktree);
  if (wt?.branch) return wt.branch;
  return ov?.branch || activeProject()?.defaultBranch || "main";
}

export function projectGithubStripHtml(): string {
  const pid = state.projectId;
  if (!pid) return "";
  if (projState.projectId !== pid && !projState.loading) {
    void loadProjectGithub(pid);
  }
  const ov = projState.projectId === pid ? projState.data : null;
  if (!ov) {
    return `<div class="gh-strip" data-testid="project-github-strip">
      <div class="rp-sec-label" style="margin-bottom:0"><span style="display:inline-flex;align-items:center;gap:6px">${icon("github", 13)}<span>GitHub</span></span><span class="n">${projState.loading ? "Checking..." : "Offline"}</span></div>
    </div>`;
  }

  const isGh = Boolean(ov.isGithub ?? ov.isGitHub);
  if (!isGh || !ov.ownerRepo) {
    return `<div class="gh-strip" data-testid="project-github-strip">
      <div class="rp-sec-label" style="margin-bottom:0">
        <span style="display:inline-flex;align-items:center;gap:6px">${icon("github", 13)}<span>GitHub</span></span>
        <span class="n">On this PC only</span>
      </div>
      <div class="empty-note">${esc(ov.detail || "This project folder is not linked to GitHub yet.")}</div>
      <div class="btn-row">
        ${githubConnected()
          ? `<button class="btn-sec btn-sm" data-act="gh-create-repo" ${ghBusy ? "disabled" : ""}>Save this project to GitHub</button>`
          : `<button class="btn-sec btn-sm" data-act="gh-open-settings">Connect GitHub</button>`}
      </div>
    </div>`;
  }

  const branch = activeBranch(ov);
  const prs = ov.pullRequests ?? [];
  const syncBits: string[] = [];
  if (ov.ahead > 0) syncBits.push(`+${ov.ahead} unsaved`);
  if (ov.behind > 0) syncBits.push(`-${ov.behind} behind`);

  return `<div class="gh-strip" data-testid="project-github-strip">
    <div class="rp-sec-label" style="margin-bottom:0">
      <span style="display:inline-flex;align-items:center;gap:6px;min-width:0">${icon("github", 13)}<span class="mono ell">${esc(ov.ownerRepo)}</span></span>
      <button class="x-btn" style="width:22px;height:22px" data-act="gh-proj-refresh" title="Refresh GitHub status" aria-label="Refresh GitHub status">${icon("refresh", 12)}</button>
    </div>
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:11.5px;color:var(--text-2)">
      <span style="display:inline-flex;align-items:center;gap:4px">${icon("branch", 11)}<span class="mono">${esc(branch)}</span></span>
      ${syncBits.length ? `<span class="mono" style="color:var(--vecto)">${esc(syncBits.join(" · "))}</span>` : ""}
      <span style="margin-left:auto;color:var(--text-3)">${prs.length} open review${prs.length === 1 ? "" : "s"}</span>
    </div>
    <div class="btn-row">
      <button class="btn-sec btn-sm" data-act="gh-push" ${ghBusy ? "disabled" : ""}>Save to GitHub</button>
      <button class="btn-sec btn-sm" data-act="gh-latest" ${ghBusy ? "disabled" : ""}>Get updates</button>
      <button class="btn-cta btn-sm" data-act="gh-pr-open" ${ghBusy ? "disabled" : ""}>Save changes &amp; open review request</button>
      ${!ov.connected ? `<button class="btn-ghost btn-sm" data-act="gh-open-settings">Sign in</button>` : ""}
    </div>
    ${prs.length ? `<div style="display:flex;flex-direction:column;gap:4px;padding-top:4px;border-top:1px solid var(--line)">${prs.slice(0, 4).map((pr) => {
      const link = safeHttps(pr.url);
      return `<div style="display:flex;align-items:center;gap:6px;font-size:11.5px;min-width:0">
        <span class="mono" style="color:var(--green);flex-shrink:0">#${pr.number}</span>
        <span class="ell" style="flex:1;color:var(--text-2)">${esc(pr.title)}</span>
        <span class="mono" style="font-size:10.5px;color:var(--text-3);flex-shrink:0">${esc(pr.headBranch)}</span>
        ${link ? `<button type="button" class="x-btn" style="width:22px;height:22px;flex-shrink:0" data-act="gh-open-external" data-url="${esc(link)}" aria-label="Open PR #${pr.number} on GitHub" title="Open on GitHub">${icon("external", 11)}</button>` : ""}
      </div>`;
    }).join("")}</div>` : ""}
  </div>`;
}

export async function cloneGithubRepo(fullName: string): Promise<void> {
  if (!fullName) return;
  ghBusy = true;
  emit("settings", "github");
  try {
    const r = await post<{ project: { id: string; name: string } }>("/api/github/projects", { repo: fullName });
    closeModal();
    await loadProjects();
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

function openCreatePrModal(pid: string, ov: ProjectGhOverview | null): void {
  const host = document.getElementById("overlay-host");
  if (!host) return;
  const baseDefault = activeProject()?.defaultBranch || "main";
  const headBranch = activeBranch(ov);
  const attrEnabled = effectiveByKey("gitAttribution.enabled") !== false;
  const prFooter = attrEnabled ? String(effectiveByKey("gitAttribution.prFooter") ?? "").trim() : "";

  host.innerHTML = "";
  const bg = document.createElement("div");
  bg.className = "overlay-bg";
  bg.innerHTML = `<div class="modal" role="dialog" aria-modal="true" data-testid="gh-pr-modal">
    <div class="modal-head"><span>Save changes &amp; open review request</span><button class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <div style="padding:14px;display:flex;flex-direction:column;gap:10px">
      <div class="wc-s mono">${esc(ov?.ownerRepo ?? "")} · ${esc(headBranch)} &rarr; ${esc(baseDefault)}</div>
      <label class="sr" for="gh-pr-title">Title for your changes</label>
      <input class="field" id="gh-pr-title" placeholder="Short title for your changes" style="height:34px">
      <label class="sr" for="gh-pr-body">Description</label>
      <textarea class="field" id="gh-pr-body" rows="5" placeholder="Briefly describe what changed and why..." style="font-family:var(--font);font-size:13px"></textarea>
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
  titleEl.focus();

  submitBtn.addEventListener("click", async () => {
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
        base: baseEl.value.trim() || baseDefault,
        draft: draftEl.checked,
      });
      closeModal();
      toast(`Review request #${r.pullRequest?.number ?? ""} opened on GitHub.`);
      await loadProjectGithub(pid);
    } catch (e) {
      submitBtn.disabled = false;
      toast(e instanceof ApiError && e.status === 0 ? "The engine is not running." : (e as Error).message, true);
    }
  });
}

export function initGithub(): void {
  on("projects", () => {
    if (state.projectId) void loadProjectGithub(state.projectId);
  });
  on("changes", () => {
    if (state.projectId && projState.projectId !== state.projectId) void loadProjectGithub(state.projectId);
  });

  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.id === "gh-repo-search") {
      repoQuery = t.value;
      const list = document.getElementById("gh-repo-list");
      if (list) list.innerHTML = repoRowsHtml();
    }
  });

  acts["gh-refresh-status"] = () => void refreshGithubStatus();

  acts["gh-open-external"] = async (b) => {
    const url = b.dataset.url;
    if (!url) return;
    await openExternalUrl(url);
    toast("Opened GitHub in your browser — click Refresh when finished.");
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
        toast("Opened GitHub in your browser — approve setup there and VectoCode will connect automatically.");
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
        toast("Opened GitHub sign-in in your browser — finish there and VectoCode will connect automatically.");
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

  acts["gh-push"] = async () => {
    const pid = state.projectId;
    if (!pid) return;
    const ov = projState.projectId === pid ? projState.data : null;
    const branch = activeBranch(ov);
    ghBusy = true;
    emit("github");
    try {
      const r = await post<{ ok: boolean; branch: string }>(`/api/projects/${encodeURIComponent(pid)}/github/push`, {
        branch,
        worktree: state.worktree,
      });
      toast(`Saved changes on '${r.branch || branch}' to GitHub.`);
      await loadProjectGithub(pid);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "The engine is not running." : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("github");
    }
  };

  acts["gh-latest"] = async () => {
    const pid = state.projectId;
    if (!pid) return;
    ghBusy = true;
    emit("github");
    try {
      const r = await post<{ ok: boolean; message: string }>(`/api/projects/${encodeURIComponent(pid)}/github/latest`, {});
      toast(r.message || "Downloaded latest updates from GitHub.");
      await loadProjectGithub(pid);
      emit("changes");
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "The engine is not running." : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("github");
    }
  };

  acts["gh-pr-open"] = () => {
    const pid = state.projectId;
    if (!pid) return;
    openCreatePrModal(pid, projState.projectId === pid ? projState.data : null);
  };

  acts["gh-create-repo"] = async () => {
    const pid = state.projectId;
    if (!pid) return;
    const p = activeProject();
    const name = await askText("Put this project on GitHub", "Private repository name", {
      value: p?.name || "my-project",
      okLabel: "Create private repo",
    });
    if (!name) return;
    ghBusy = true;
    emit("github");
    try {
      const r = await post<{ repo: string; state: string; allowUrl?: string }>(
        `/api/projects/${encodeURIComponent(pid)}/github/create-repo`,
        { name }
      );
      if (r.state === "needs_allow") {
        toast(`Repository ${r.repo} created. Allow it on GitHub, then refresh.`, true);
      } else {
        toast(`Linked and pushed to ${r.repo}.`);
      }
      await loadProjectGithub(pid);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "The engine is not running." : (e as Error).message, true);
    } finally {
      ghBusy = false;
      emit("github");
    }
  };

  void get;
  void q;
}
