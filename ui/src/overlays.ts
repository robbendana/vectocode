import { spokenField } from "./field-mic";
import { esc, icon, fuzzy, $, lsGet, lsSet, timeAgo } from "./dom";
import { state, emit, toast, needsAttention, visibleTriage } from "./state";
import { patch, post, q, tryGet, ApiError } from "./api";
import { acts } from "./actions";
import { loadProjects, selectProject, openThread, newChat, loadArtifacts, refreshThread } from "./data";
import { ox, openUrlPreview } from "./outputs";
import { canBrowse, pickFolder, loadCaps } from "./native";
import { runInput, composerEl } from "./composer";
import { githubConnected, githubReposList, cloneGithubRepo } from "./github";
import { PARITY_SETTINGS } from "./generated/parity";
import type { Thread, ThreadRun, SshHost, Schedule } from "./types";
import { TABS, showPanel } from "./panels";
import { MODES } from "./modes";
import { getLang, translated } from "./i18n";
import license from "../../LICENSE?raw";
import inter from "../../docs/platinum/licenses/inter.txt?raw";
import geist from "../../docs/platinum/licenses/geist-mono.txt?raw";

const host = () => document.getElementById("overlay-host")!;
let activeOnClose: (() => void) | undefined;
let returnFocus: HTMLElement | null = null;

export function closeModal(): void {
  const cb = activeOnClose;
  activeOnClose = undefined;
  host().innerHTML = "";
  if (returnFocus) {
    const target = returnFocus.isConnected && returnFocus.getClientRects().length ? returnFocus : document.getElementById("prompt");
    returnFocus = null;
    target?.focus({ preventScroll: true });
  }
  cb?.();
}
export const modalOpen = () => host().childElementCount > 0;

function triggerOverlayMotion(el: HTMLElement | null, cls = "vc-pane-pop"): void {
  if (!el || document.documentElement.dataset.vcMotion === "reduced"
    || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
  el.classList.remove(cls);
  void el.offsetWidth;
  el.classList.add(cls);
}

function shell(inner: string, onClose?: () => void, modalClass = ""): HTMLElement {
  closeModal();
  returnFocus = document.activeElement as HTMLElement | null;
  activeOnClose = onClose;
  const bg = document.createElement("div");
  bg.className = "overlay-bg vc-overlay-enter";
  bg.innerHTML = `<div class="modal vc-modal-enter${modalClass ? " " + modalClass : ""}" role="dialog" aria-modal="true">${inner}</div>`;
  const heading = bg.querySelector<HTMLElement>(".modal-head span");
  if (heading) {
    heading.id = "modal-title";
    bg.firstElementChild!.setAttribute("aria-labelledby", heading.id);
  } else bg.firstElementChild!.setAttribute("aria-label", "Search and commands");
  bg.addEventListener("mousedown", (e) => { if (e.target === bg) { e.preventDefault(); closeModal(); } });
  bg.addEventListener("keydown", (e) => {
    if (e.key !== "Tab") return;
    const focusable = Array.from(bg.querySelectorAll<HTMLElement>('button, input, textarea, select, a[href], summary, [tabindex]'))
      .filter((node) => node.tabIndex >= 0 && !node.matches(":disabled") && node.getClientRects().length);
    const first = focusable[0], last = focusable.at(-1);
    if ((e.shiftKey && document.activeElement === first) || (!e.shiftKey && document.activeElement === last)) {
      e.preventDefault();
      (e.shiftKey ? last : first)?.focus();
    }
  });
  host().appendChild(bg);
  bg.querySelector<HTMLElement>("button, input, textarea")?.focus();
  return bg;
}

export function openDesktopInfo(page: "guide" | "about", version?: string) {
  const es = getLang() === "es";
  const about = page === "about";
  const title = about ? (es ? "Acerca de VectoCode" : "About VectoCode") : (es ? "Guía de VectoCode" : "VectoCode guide");
  const guide = es ? [
    "Abre una carpeta en Archivo y elige un chat. Comprueba el proyecto, la copia y los permisos antes de enviar.",
    "Selecciona texto para responder o agrupar notas. En Revisión, marca un punto o arrastra un área. Guardar una nota es privado. Enviar y aprobar son acciones distintas.",
    "En Voz, inicia la llamada y elige el micrófono y el altavoz por separado. La llamada sigue en el chat original.",
    "Usa Ver para volver al chat o consultar Trabajo. Tras una interrupción, revisa las tareas pendientes antes de reanudarlas."
  ] : [
    "Open a project folder from File and choose a chat. Check the project, working copy and permissions before sending.",
    "Select text to reply or group notes. In Review, click to pin a point or drag to mark an area. Saving a note keeps it private. Sending feedback and approving a version are separate actions.",
    "Start voice when ready. The microphone and speaker work independently. Switching projects keeps your call in its original chat.",
    "Use View to show chat or inspect Work. After an interruption, review pending tasks before resuming them."
  ];
  const content = about ? `<p>VectoCode · ${esc(version || (es ? "Versión no disponible" : "Version unavailable"))}</p>` +
    [["VectoCode · MIT",license],["Inter · OFL",inter],["Geist Mono · OFL",geist]].map(([name,text]) =>
      `<details><summary>${name}</summary><pre>${esc(text)}</pre></details>`).join("") :
    guide.map(text => `<p>${esc(text)}</p>`).join("");
  shell(`<div class="modal-head"><span>${title}</span><button class="wb-btn" data-act="close-modal" aria-label="${es ? "Cerrar" : "Close"}">${icon("x")}</button></div>
    <div class="desktop-info" translate="no" tabindex="0">${content}</div>`);
}

export function openCommandResult(title: string, text: string): void {
  shell(`<div class="modal-head"><span>${esc(title)}</span><button class="wb-btn" data-act="close-modal" aria-label="Close">${icon("x")}</button></div>
    <pre class="mono" tabindex="0" style="margin:0;padding:14px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere">${esc(text)}</pre>`);
}

export function askText(title: string, placeholder: string, opts: { multiline?: boolean; okLabel?: string; value?: string; optional?: boolean } = {}): Promise<string | null> {
  return new Promise((resolve) => {
    let settled = false;
    const settle = (v: string | null) => { if (!settled) { settled = true; resolve(v); } };
    const bg = shell(`<div class="modal-head"><span>${esc(title)}</span><button class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
      <div style="padding:14px;display:flex;flex-direction:column;gap:12px">
        ${opts.multiline ? spokenField(title, `<textarea class="field" id="ask-in" rows="4" placeholder="${esc(placeholder)}" style="font-family:var(--font);font-size:13px">${esc(opts.value ?? "")}</textarea>`) : `<input class="field" id="ask-in" placeholder="${esc(placeholder)}" value="${esc(opts.value ?? "")}" style="height:34px">`}
        <div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-x>Cancel</button><button class="btn-cta" data-ok>${esc(opts.okLabel ?? "OK")}</button></div></div>`, () => settle(null));
    const input = $<HTMLInputElement>("#ask-in", bg)!;
    input.setAttribute("aria-labelledby", "modal-title");
    input.focus();
    const done = (v: string | null) => { settle(v); closeModal(); };
    bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", () => done(null)));
    const accept = () => { if (opts.optional || input.value.trim()) done(input.value.trim()); else input.focus(); };
    $("[data-ok]", bg)!.addEventListener("click", accept);
    input.addEventListener("keydown", (e) => { if (!e.isComposing && e.key === "Enter" && (!opts.multiline || e.ctrlKey || e.metaKey)) { e.preventDefault(); accept(); } });
  });
}

export function confirmBox(title: string, body: string, okLabel: string, preview?: HTMLElement, opts?: { danger?: boolean }): Promise<boolean> {
  return new Promise((resolve) => {
    let settled = false;
    const settle = (v: boolean) => { if (!settled) { settled = true; resolve(v); } };
    const okClass = opts?.danger ? "btn-sec btn-danger" : "btn-cta";
    const bg = shell(`<div class="modal-head"><span>${esc(title)}</span></div><div style="padding:14px;display:flex;flex-direction:column;gap:14px"><div style="font-size:13px;color:var(--text-2);line-height:1.5">${esc(body)}</div><div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-no>Cancel</button><button class="${okClass}" data-yes>${esc(okLabel)}</button></div></div>`, () => settle(false));
    if (preview) $(".btn-row", bg)?.before(preview);
    $("[data-no]", bg)!.addEventListener("click", () => { settle(false); closeModal(); });
    $("[data-yes]", bg)!.addEventListener("click", () => { settle(true); closeModal(); });
  });
}

export function handoffModels(run: ThreadRun): { provider: string; model: string; label: string }[] {
  const previous = run.provider === "antigravity" ? "agy" : run.provider;
  return state.providers.filter((provider) => provider.id !== previous && provider.installed && provider.authenticated)
    .flatMap((provider) => provider.models.map((model) => ({
      provider: provider.id,
      model,
      label: `${provider.modelItems?.find((item) => item.id === model)?.label ?? model} · ${provider.name}`,
    })));
}

export function openRunHandoff(run: ThreadRun): void {
  const models = handoffModels(run);
  if (!models.length || state.threadId !== run.threadId) return;
  const requestId = crypto.randomUUID();
  const bg = shell(`<div class="modal-head"><span>Continue with another model</span><button type="button" class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <form class="run-handoff-form">
      <p>The selected model receives up to 6,000 characters from the earlier reply and works in this conversation’s current worktree.</p>
      <label>Model<select name="model" class="field">${models.map((entry, index) => `<option value="${index}">${esc(entry.label)}</option>`).join("")}</select></label>
      ${spokenField("What should this model do?", `<textarea id="follow-up-request" name="request" class="field" rows="3" required>Review the earlier result and suggest the next step.</textarea>`, { id: "follow-up-request" })}
      <p role="alert" data-error hidden></p>
      <div class="btn-row"><button type="button" class="btn-ghost" data-x>Cancel</button><button class="btn-cta" type="submit">Start follow-up</button></div>
    </form>`);
  const form = bg.querySelector<HTMLFormElement>("form")!;
  const submit = form.querySelector<HTMLButtonElement>('button[type="submit"]')!;
  const error = form.querySelector<HTMLElement>("[data-error]")!;
  bg.querySelectorAll("[data-x]").forEach((button) => button.addEventListener("click", closeModal));
  form.querySelector("select")?.focus();
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (submit.disabled || state.threadId !== run.threadId) return;
    const fields = new FormData(form);
    const model = models[Number(fields.get("model"))];
    const content = String(fields.get("request") ?? "").trim();
    if (!model || !content) return;
    submit.disabled = true;
    error.hidden = true;
    try {
      await post(`/api/threads/${encodeURIComponent(run.threadId)}/runs`, {
        content, model: model.model, provider: model.provider, handoff: { sourceRunId: run.id, requestId },
      });
      if (bg.isConnected) closeModal();
      await refreshThread(run.threadId);
    } catch (failure) {
      error.textContent = (failure as Error).message;
      error.hidden = false;
      submit.disabled = false;
    }
  });
}

export async function openRegisteredFolder(name: string, path: string, fromDialog = false): Promise<void> {
  type Reply = { project: { id: string; name?: string; archived?: boolean }; alreadyOpen?: boolean };
  const { project, alreadyOpen } = await post<Reply>("/api/projects", { name, path });
  if (fromDialog) closeModal();
  if (project.archived) {
    if (!await confirmBox("Restore archived project?", project.name || name, "Restore project")) return;
    const restored = await patch<Reply>(`/api/projects/${encodeURIComponent(project.id)}`, { archived: false });
    if (restored.project?.archived !== false || restored.project.id !== project.id) {
      toast("The project could not be restored.", true);
      return;
    }
  }
  await loadProjects();
  if (!state.projects.some((entry) => entry.id === project.id && !entry.archived)) {
    toast("Project unavailable. Reload the project list or choose a different folder.", true);
    return;
  }
  await selectProject(project.id);
  if (state.projectId === project.id) toast(project.archived ? "Restored project." : alreadyOpen ? "Opened existing project." : `Added ${name}.`);
}

export function openAddProject(): void {
  const ghReady = githubConnected();
  const repos = ghReady ? githubReposList() : [];
  const nativeReady = canBrowse();
  let tab: "local" | "github" = "local";
  const bg = shell(`<div class="modal-head"><span>New Project</span><button type="button" class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <div class="ap-body">
      <div class="seg ap-tabs" role="tablist" id="ap-tabs">
        <button type="button" role="tab" class="on" aria-selected="true" data-ap="local">${icon("monitor", 14)}<span>This Computer</span></button>
        <button type="button" role="tab" aria-selected="false" data-ap="github">${icon("github", 14)}<span>Copy from GitHub</span></button>
      </div>
      <div id="ap-local" class="ap-pane">
        <p class="ap-desc">Pick any folder on your computer. VectoCode remembers where it lives and never deletes your files.</p>
        <button type="button" class="btn-cta ap-add-folder-btn" data-testid="browse-folder" data-browse>${icon("folderPlus", 15)}<span>+ Add Folder</span></button>
        <details class="ap-manual-fold" ${nativeReady ? "" : "open"}>
          <summary>Or enter a folder path manually</summary>
          <div class="ap-manual-fields">
            <label class="sr" for="pj-path">Folder path</label>
            <input class="field mono" id="pj-path" placeholder="Folder path on this computer" autocomplete="off" spellcheck="false">
            <label class="sr" for="pj-name">Project name</label>
            <input class="field" id="pj-name" placeholder="Project name (optional)">
            <div class="btn-row" style="justify-content:flex-end">
              <button type="button" class="btn-sec" data-ok>Add folder</button>
            </div>
          </div>
        </details>
      </div>
      <div id="ap-gh" class="ap-pane" hidden style="display:none">
        ${ghReady
          ? `<input class="field" id="gh-clone-q" placeholder="Search your GitHub repositories..." autocomplete="off" spellcheck="false">
             <div class="modal-list ap-repo-list" id="gh-clone-list">${repos.map((r) => `<button type="button" class="cmdk-item" data-repo="${esc(r.fullName)}"><span class="ell">${esc(r.fullName)}</span><span class="hint">${r.private ? "private" : "public"} · ${esc(r.defaultBranch)}</span></button>`).join("") || '<div class="empty-note">No repositories loaded yet. Refresh in Settings &gt; GitHub.</div>'}</div>`
          : `<p class="ap-desc">Connect GitHub to copy and open your repositories here in one click.</p>
             <div class="btn-row" style="justify-content:flex-end"><button type="button" class="btn-sec" data-gh-settings>${icon("github", 14)}<span>Connect GitHub</span></button></div>`}
      </div>
      <div class="ap-foot">
        <button type="button" class="btn-ghost" data-x>Close</button>
      </div>
    </div>`);
  const name = $<HTMLInputElement>("#pj-name", bg)!;
  const path = $<HTMLInputElement>("#pj-path", bg)!;
  const localDiv = $("#ap-local", bg)!;
  const ghDiv = $("#ap-gh", bg)!;
  const browseBtn = $<HTMLButtonElement>("[data-browse]", bg)!;
  const manualFold = $<HTMLDetailsElement>(".ap-manual-fold", bg)!;
  void loadCaps();
  (nativeReady ? browseBtn : name).focus();

  $("#ap-tabs", bg)!.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-ap]");
    if (!b) return;
    tab = b.dataset.ap as "local" | "github";
    $("#ap-tabs", bg)!.querySelectorAll<HTMLElement>("button").forEach((x) => {
      const active = x === b;
      x.classList.toggle("on", active);
      x.setAttribute("aria-selected", String(active));
    });
    localDiv.hidden = tab !== "local";
    localDiv.style.display = tab === "local" ? "flex" : "none";
    ghDiv.hidden = tab !== "github";
    ghDiv.style.display = tab === "github" ? "flex" : "none";
    triggerOverlayMotion(tab === "local" ? localDiv : ghDiv);
    if (tab === "github") $<HTMLInputElement>("#gh-clone-q", bg)?.focus();
  });

  $("#gh-clone-q", bg)?.addEventListener("input", (e) => {
    const qv = (e.target as HTMLInputElement).value.trim().toLowerCase();
    bg.querySelectorAll<HTMLElement>("[data-repo]").forEach((el) => { el.hidden = !el.dataset.repo!.toLowerCase().includes(qv); });
  });
  bg.querySelectorAll<HTMLElement>("[data-repo]").forEach((b) => b.addEventListener("click", async () => {
    const full = b.dataset.repo!;
    closeModal();
    await cloneGithubRepo(full);
  }));
  $("[data-gh-settings]", bg)?.addEventListener("click", () => {
    closeModal();
    state.view = "settings";
    state.settingsSection = "github";
    emit("nav");
  });

  const submitManual = async () => {
    const p = path.value.trim();
    const n = name.value.trim() || p.split(/[\\/]/).filter(Boolean).pop() || "project";
    if (!p) { toast("Enter a folder path first.", true); path.focus(); return; }
    try {
      await openRegisteredFolder(n, p, true);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "The engine is not running, so projects cannot be added yet." : (e as Error).message, true);
    }
  };

  browseBtn.addEventListener("click", async () => {
    if (!canBrowse()) {
      manualFold.open = true;
      path.focus();
      return;
    }
    browseBtn.disabled = true;
    try {
      const p = await pickFolder();
      if (!p) return;
      const n = p.split(/[\\/]/).filter(Boolean).pop() || "project";
      await openRegisteredFolder(n, p, true);
    } catch (e) {
      toast(e instanceof ApiError && e.status === 0 ? "The engine is not running, so projects cannot be added yet." : (e as Error).message, true);
    } finally {
      if (browseBtn.isConnected) browseBtn.disabled = false;
    }
  });

  bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", closeModal));
  $("[data-ok]", bg)!.addEventListener("click", () => void submitManual());
  path.addEventListener("keydown", (e) => { if (!e.isComposing && e.key === "Enter") { e.preventDefault(); void submitManual(); } });
  name.addEventListener("keydown", (e) => { if (!e.isComposing && e.key === "Enter") { e.preventDefault(); void submitManual(); } });
}

function formatSshTarget(h: SshHost): string {
  const hostPart = h.hostName || h.alias;
  const withUser = h.user ? `${h.user}@${hostPart}` : hostPart;
  return h.port && h.port !== 22 ? `${withUser}:${h.port}` : withUser;
}

export function openSshHost(initialHost = ""): void {
  const recent = lsGet<string[]>("vc.ssh.recent", []);
  const bg = shell(`<div class="modal-head"><span>Open SSH Host</span><button type="button" class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <div class="ssh-body">
      <p class="ap-desc">Enter <span class="mono">user@host[:port]</span> or choose a host from your local <span class="mono">~/.ssh/config</span>.</p>
      <form class="ssh-form" id="ssh-form">
        <label class="sr" for="ssh-host-in">SSH host</label>
        <input class="field mono" id="ssh-host-in" placeholder="user@host:port" value="${esc(initialHost)}" autocomplete="off" spellcheck="false">
        <button type="submit" class="btn-cta" data-ssh-connect>Connect</button>
      </form>
      <div class="ssh-sec-label">Saved in ~/.ssh/config</div>
      <div class="ssh-list" id="ssh-saved-list"><div class="sb-empty">Checking ~/.ssh/config...</div></div>
      <div class="ap-foot">
        <button type="button" class="btn-ghost" data-x>Close</button>
      </div>
    </div>`);
  const input = $<HTMLInputElement>("#ssh-host-in", bg)!;
  const listEl = $("#ssh-saved-list", bg)!;
  const form = $<HTMLFormElement>("#ssh-form", bg)!;
  input.focus();
  bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", closeModal));

  const connectTarget = (raw: string) => {
    const target = raw.trim();
    if (!target) {
      toast("Enter an SSH host like user@host first.", true);
      input.focus();
      return;
    }
    const nextRecent = [target, ...recent.filter((x) => x !== target)].slice(0, 6);
    lsSet("vc.ssh.recent", nextRecent);
    closeModal();
    toast(`Saved SSH host "${target}". Full remote workspace sessions arrive in the next update.`);
  };

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    connectTarget(input.value);
  });

  const renderHosts = (hosts: SshHost[]) => {
    if (!bg.isConnected) return;
    const rows: string[] = [];
    const seen = new Set<string>();
    for (const h of hosts) {
      const target = formatSshTarget(h);
      seen.add(h.alias);
      seen.add(target);
      const detail = h.hostName && h.hostName !== h.alias ? target : h.user ? `${h.user}@${h.alias}${h.port && h.port !== 22 ? ":" + h.port : ""}` : "";
      rows.push(`<div class="ssh-row">
        <div class="ssh-row-l">${icon("server", 15)}<div class="ssh-row-txt"><span class="ell">${esc(h.alias)}</span>${detail ? `<span class="ssh-row-sub mono ell">${esc(detail)}</span>` : ""}</div></div>
        <button type="button" class="btn-sec btn-sm" data-ssh-pick="${esc(h.alias)}">Use host</button>
      </div>`);
    }
    for (const rec of recent) {
      if (seen.has(rec)) continue;
      rows.push(`<div class="ssh-row">
        <div class="ssh-row-l">${icon("server", 15)}<div class="ssh-row-txt"><span class="ell mono">${esc(rec)}</span><span class="ssh-row-sub">Recent</span></div></div>
        <button type="button" class="btn-sec btn-sm" data-ssh-pick="${esc(rec)}">Use host</button>
      </div>`);
    }
    listEl.innerHTML = rows.join("") || '<div class="sb-empty">No saved hosts found in ~/.ssh/config. Enter user@host[:port] above.</div>';
  };

  listEl.addEventListener("click", (e) => {
    const btn = (e.target as HTMLElement).closest<HTMLElement>("[data-ssh-pick]");
    if (!btn) return;
    const picked = btn.dataset.sshPick ?? "";
    input.value = picked;
    connectTarget(picked);
  });

  void tryGet<{ hosts?: SshHost[] }>("/api/ssh/hosts", { hosts: [] }).then((res) => {
    renderHosts(Array.isArray(res?.hosts) ? res.hosts : []);
  });
}

const SHORTCUTS: [string, string][] = [
  ["Send message", "Enter"], ["New line", "Shift+Enter"], ["Search and commands", "Ctrl+K"],
  ["Quick actions menu", "/"], ["Run a terminal command", "!"], ["Pick a project file or helper", "@"],
  ["Show keyboard shortcuts (empty prompt)", "?"], ["Close popup", "Esc"], ["Show or hide right panel", "Ctrl+."], ["Open full screen panel", "Ctrl+Shift+."],
];
export function openShortcuts(): void {
  shell(`<div class="modal-head"><span>Keyboard shortcuts</span><button class="wb-btn" data-act="close-modal" aria-label="Close">${icon("x")}</button></div>
    <div class="keys">${SHORTCUTS.map(([a, k]) => `<span>${esc(a)}</span><span>${k.split("+").map((x) => `<kbd>${esc(x)}</kbd>`).join(" ")}</span>`).join("")}</div>`);
}

type PalConcreteCat =
  | "conversations"
  | "modes"
  | "wizards"
  | "extensions"
  | "themes"
  | "commands"
  | "files"
  | "projects"
  | "settings";
type PalCat = "all" | PalConcreteCat;
type PalSort = "updated" | "prompt";
interface PalItem {
  cat: PalConcreteCat;
  label: string;
  subLabel?: string;
  hint: string;
  keywords?: string;
  badge?: string;
  ic: string;
  swatch?: { bg: string; fg: string; ac: string };
  groupHeading?: string;
  noTranslate?: boolean;
  run: () => void;
  cmd?: string;
  ts?: number;
  promptTs?: number;
  unread?: boolean;
  archived?: boolean;
  automation?: boolean;
}

const PAL_CATS: { id: PalCat; label: string; title?: string; ic: string }[] = [
  { id: "all", label: "All", ic: "search" },
  { id: "conversations", label: "Chats & Forks", ic: "comment" },
  { id: "modes", label: "Working Modes", ic: "quick" },
  { id: "wizards", label: "Guided Wizards", ic: "compose" },
  { id: "extensions", label: "Extensions", ic: "grid" },
  { id: "themes", label: "Themes", title: "Appearance Themes", ic: "theme" },
  { id: "commands", label: "Commands", ic: "term" },
  { id: "files", label: "Files", ic: "file" },
  { id: "projects", label: "Projects", ic: "folder" },
  { id: "settings", label: "Settings", ic: "gear" },
];

const PAL_CONCRETE_CATS: PalConcreteCat[] = [
  "conversations",
  "modes",
  "wizards",
  "extensions",
  "themes",
  "commands",
  "files",
  "projects",
  "settings",
];

interface ThemePresetEntry {
  mode: "dark" | "light";
  name: string;
  bg: string;
  fg: string;
  ac: string;
  note: string;
}

const THEME_PRESETS: ThemePresetEntry[] = [
  // Dark (10)
  { mode: "dark", name: "Platinum", bg: "#0B0C0E", fg: "#EEF2F6", ac: "#D4E0ED", note: "VectoCode signature dark anodized steel." },
  { mode: "dark", name: "Graphite", bg: "#1B1C21", fg: "#F5F7FA", ac: "#BEC9D6", note: "Matte studio slate built for long focus sessions." },
  { mode: "dark", name: "Black", bg: "#000000", fg: "#FFFFFF", ac: "#FFFFFF", note: "Pure OLED black with maximum monochrome clarity." },
  { mode: "dark", name: "VT100 Phosphor", bg: "#07110A", fg: "#D9F6E0", ac: "#4ADE80", note: "1978 Bell Labs & DEC green phosphor CRT where Unix took shape." },
  { mode: "dark", name: "Amber CRT", bg: "#140D06", fg: "#F7E8D0", ac: "#F5A524", note: "1981 P3 warm amber terminal prized for zero-glare night sessions." },
  { mode: "dark", name: "Lisp Machine", bg: "#14111D", fg: "#F2EEFA", ac: "#C084FC", note: "1980 MIT AI Lab & Symbolics console from the birth of symbolic AI." },
  { mode: "dark", name: "Blueprint", bg: "#0B1B2E", fg: "#EDF5FF", ac: "#38BDF8", note: "Architectural drafting navy and cyan for systems builders." },
  { mode: "dark", name: "Gruvbox", bg: "#1D2021", fg: "#F2E5BC", ac: "#FABD2F", note: "Retro-groove warm charcoal and golden ochre for marathon reviews." },
  { mode: "dark", name: "Solarized", bg: "#002B36", fg: "#DFECEC", ac: "#2AA198", note: "2011 calibrated deep-teal lab palette built on color science." },
  { mode: "dark", name: "Tokyo Night", bg: "#1A1B26", fg: "#E2E8FF", ac: "#7AA2F7", note: "Midnight indigo and neon sky loved by modern Neovim & AI builders." },
  // Light (10)
  { mode: "light", name: "Paper", bg: "#F7F9FB", fg: "#181B21", ac: "#54677E", note: "VectoCode crisp daylight studio paper." },
  { mode: "light", name: "Mist", bg: "#EEEEEE", fg: "#181818", ac: "#228461", note: "Quiet neutral grey paired with studio pine." },
  { mode: "light", name: "White", bg: "#FFFFFF", fg: "#101010", ac: "#222222", note: "Pure high-clarity ink on white." },
  { mode: "light", name: "Punch Card", bg: "#F6EEDB", fg: "#231B12", ac: "#9A3412", note: "1957 IBM 80-column manila card from Fortran and early AI." },
  { mode: "light", name: "Xerox Alto", bg: "#F3F1EA", fg: "#191815", ac: "#2563EB", note: "1973 Xerox PARC putty screen where the GUI, mouse, and Smalltalk began." },
  { mode: "light", name: "NeXTSTEP", bg: "#E8EAEE", fg: "#14161A", ac: "#2B579A", note: "1988 NeXT Cube silver-grey where the World Wide Web was written." },
  { mode: "light", name: "Solarized Light", bg: "#FDF6E3", fg: "#1E353B", ac: "#268BD2", note: "2011 Ethan Schoonover’s warm sand and calibrated sky blue." },
  { mode: "light", name: "Gruvbox Light", bg: "#FBF1C7", fg: "#282828", ac: "#B57614", note: "Vintage parchment and warm ochre built for sunlit desks." },
  { mode: "light", name: "Nord Snow", bg: "#ECEFF4", fg: "#242933", ac: "#3B6EA5", note: "2016 arctic frost and fjord blue for calm daylight minimalism." },
  { mode: "light", name: "Blueprint Paper", bg: "#EEF5FC", fg: "#0F243D", ac: "#0369A1", note: "Clean daylight cyanotype sheet for drafting and architecture." },
];

const APPEARANCE_STORAGE_KEY = "vc.appearance.v1";
const VALID_FONTS = new Set(["Inter", "System", "Arial", "Geist Mono"]);
const VALID_READING_SIZES = new Set([16, 18, 20, 22, 24, 28, 32]);
const HEX6 = /^#[0-9a-f]{6}$/i;

function validPalette(p: unknown): p is { background: string; foreground: string; accent: string } {
  if (!p || typeof p !== "object") return false;
  const o = p as Record<string, unknown>;
  return typeof o.background === "string" && HEX6.test(o.background)
    && typeof o.foreground === "string" && HEX6.test(o.foreground)
    && typeof o.accent === "string" && HEX6.test(o.accent);
}

function activeThemeMatch(entry: ThemePresetEntry): boolean {
  const saved = lsGet<Record<string, unknown> | null>(APPEARANCE_STORAGE_KEY, null);
  if (!saved) {
    return entry.mode === "dark" && entry.name === "Platinum";
  }
  const rawMode = saved.mode;
  const effectiveMode = rawMode === "system"
    ? (window.matchMedia?.("(prefers-color-scheme: light)").matches ? "light" : "dark")
    : rawMode === "light" ? "light" : "dark";
  if (effectiveMode !== entry.mode) return false;
  const pal = saved[effectiveMode];
  if (!validPalette(pal)) return false;
  return pal.background.toUpperCase() === entry.bg.toUpperCase()
    && pal.foreground.toUpperCase() === entry.fg.toUpperCase()
    && pal.accent.toUpperCase() === entry.ac.toUpperCase();
}

function applyAppearanceTheme(entry: ThemePresetEntry): void {
  const prev = lsGet<Record<string, unknown> | null>(APPEARANCE_STORAGE_KEY, null);
  const darkPal = prev && validPalette(prev.dark)
    ? { background: prev.dark.background.toUpperCase(), foreground: prev.dark.foreground.toUpperCase(), accent: prev.dark.accent.toUpperCase() }
    : { background: "#0B0C0E", foreground: "#EEF2F6", accent: "#D4E0ED" };
  const lightPal = prev && validPalette(prev.light)
    ? { background: prev.light.background.toUpperCase(), foreground: prev.light.foreground.toUpperCase(), accent: prev.light.accent.toUpperCase() }
    : { background: "#F7F9FB", foreground: "#181B21", accent: "#54677E" };
  const next: Record<string, unknown> = {
    mode: entry.mode,
    dark: entry.mode === "dark" ? { background: entry.bg, foreground: entry.fg, accent: entry.ac } : darkPal,
    light: entry.mode === "light" ? { background: entry.bg, foreground: entry.fg, accent: entry.ac } : lightPal,
    contrast: prev?.contrast === "strong" ? "strong" : "default",
    font: typeof prev?.font === "string" && VALID_FONTS.has(prev.font) ? prev.font : "Inter",
    size: typeof prev?.size === "number" && Number.isInteger(prev.size) && prev.size >= 13 && prev.size <= 19 ? prev.size : 14,
    steps: prev?.steps === "verbose" ? "verbose" : "default",
    reduced: typeof prev?.reduced === "boolean" ? prev.reduced : false,
    seasonal: typeof prev?.seasonal === "boolean" ? prev.seasonal : false,
  };
  if (typeof prev?.readingSize === "number" && VALID_READING_SIZES.has(prev.readingSize)) {
    next.readingSize = prev.readingSize;
  }
  const serialized = JSON.stringify(next);
  try {
    localStorage.setItem(APPEARANCE_STORAGE_KEY, serialized);
  } catch {
    toast("Could not save theme preference on this computer.", true);
    return;
  }
  try {
    window.dispatchEvent(new StorageEvent("storage", { key: APPEARANCE_STORAGE_KEY, newValue: serialized }));
  } catch {
    window.dispatchEvent(Object.assign(new Event("storage"), { key: APPEARANCE_STORAGE_KEY }));
  }
  document.dispatchEvent(new CustomEvent("vc-appearance-applied"));
  if (state.view === "settings" && state.settingsSection === "appearance") {
    document.querySelector(".vc-appearance")?.remove();
    emit("nav");
  }
  toast(`Switched theme to ${entry.name} (${entry.mode === "dark" ? "Dark" : "Light"}).`);
}

const EXTENSION_ENTRIES: { tab: string; label: string; hint: string; ic: string; keywords: string }[] = [
  { tab: "discover", label: "Discover", hint: "Curated MCP servers, plugins, skills, and agents", ic: "search", keywords: "extensions discover browse catalog marketplace curated" },
  { tab: "mcp", label: "MCP Servers", hint: "Connected apps, custom servers, and CLI tools", ic: "plug", keywords: "extensions mcp servers connectors notion github figma linear slack google drive supabase stripe" },
  { tab: "skills", label: "Skills & Rules", hint: "Reusable skills and workspace coding rules", ic: "book", keywords: "extensions skills rules guidelines instructions" },
  { tab: "agents", label: "Agents", hint: "Custom agent presets and specialist roles", ic: "team", keywords: "extensions agents custom presets roles" },
  { tab: "plugins", label: "Plugins", hint: "Installed and marketplace plugin bundles", ic: "layers", keywords: "extensions plugins bundles packages" },
  { tab: "access", label: "Model access", hint: "Per-model connector and tool permissions", ic: "key", keywords: "extensions model access permissions grants cli inherit" },
];

const GUIDED_WIZARDS: {
  cmd: string;
  title: string;
  group: "Setup Wizards" | "Daily Commands";
  desc: string;
  ic: string;
  keywords: string;
}[] = [
  { cmd: "/setup-mcp", title: "Setup MCP Server", group: "Setup Wizards", desc: "Connect or configure an MCP server step by step", ic: "plug", keywords: "/setup-mcp /mcp-setup /connect-mcp /new-mcp /add-mcp /mcp wizard server" },
  { cmd: "/install-plugin", title: "Install Plugin", group: "Setup Wizards", desc: "Browse or install a plugin step by step", ic: "layers", keywords: "/install-plugin /add-plugin wizard marketplace plugin" },
  { cmd: "/create-plugin", title: "Create Plugin", group: "Setup Wizards", desc: "Create or customize a plugin step by step", ic: "code", keywords: "/create-plugin /plugin-setup /new-plugin /plugin wizard author" },
  { cmd: "/setup-connector", title: "Setup Connector", group: "Setup Wizards", desc: "Connect an external service safely step by step", ic: "link", keywords: "/setup-connector /connect /connector oauth vault service wizard" },
  { cmd: "/create-skill", title: "Create Skill", group: "Setup Wizards", desc: "Generate a reusable skill step by step", ic: "book", keywords: "/create-skill /skill-setup /new-skill /skills /skill wizard" },
  { cmd: "/setup-agent", title: "Setup Agent Preset", group: "Setup Wizards", desc: "Create a custom agent preset step by step", ic: "team", keywords: "/setup-agent /agent-setup /create-agent /new-agent /agent wizard" },
  { cmd: "/automation", title: "Setup Automation", group: "Setup Wizards", desc: "Set up a recurring automation step by step", ic: "clock", keywords: "/automation /schedule /schedule-setup /new-schedule /automate cron wizard" },
  { cmd: "/fork", title: "Fork Conversation", group: "Daily Commands", desc: "Fork this conversation into a new branch", ic: "branch", keywords: "/fork /branch-chat branch clone thread conversation" },
  { cmd: "/grill-me", title: "Grill Me", group: "Daily Commands", desc: "Pressure-test a plan one question at a time", ic: "help", keywords: "/grill-me /grill interview plan review questions" },
  { cmd: "/learn", title: "Save Learning", group: "Daily Commands", desc: "Distill and save a reusable lesson from this chat", ic: "bookmark", keywords: "/learn memory lesson persist rule note" },
  { cmd: "/brief", title: "Workspace Brief", group: "Daily Commands", desc: "Generate a crisp brief of workspace status and next steps", ic: "transcript", keywords: "/brief /summary /recap status report" },
  { cmd: "/review-pr", title: "Review PR", group: "Daily Commands", desc: "Walk through a thorough pull-request review", ic: "eye", keywords: "/review-pr /pr-review pull request code diff audit" },
  { cmd: "/handoff", title: "Session Handoff", group: "Daily Commands", desc: "Write a clean session handoff note for the next run", ic: "push", keywords: "/handoff /wrap-up summary next steps" },
];

const GUIDED_CMD_SET = new Set(GUIDED_WIZARDS.map((w) => w.cmd));
const MODE_CMD_SET = new Set(["/spark", "/fleet", "/path"]);
const QUICK_WIZARD_CMDS = new Set(["/setup-mcp", "/install-plugin", "/automation", "/fork", "/grill-me"]);
const QUICK_THEME_NAMES = new Set(["Platinum", "VT100 Phosphor", "Paper", "Xerox Alto"]);

const SETTINGS_ENTRIES: { sec: string; label: string; hint: string }[] = [
  { sec: "general", label: "General", hint: "Default model, language, startup" },
  { sec: "appearance", label: "Appearance", hint: "Theme, accent color, font size" },
  { sec: "voice", label: "Voice", hint: "Microphone, speaker, live voice" },
  { sec: "providers", label: "AI Plans & Usage", hint: "Provider accounts, quotas, local models" },
  { sec: "connectors", label: "Connections & Tools", hint: "Connected apps, MCP servers, CLI tool sharing" },
  { sec: "github", label: "GitHub", hint: "Repositories, pull requests, sync" },
  { sec: "shield", label: "Safety & Worktrees", hint: "Permissions, worktrees, automations" },
  { sec: "vault", label: "Vault & Passwords", hint: "Saved logins and sealed API keys" },
  { sec: "workspace", label: "Workspace & System", hint: "Browser, memory, diagnostics" },
];

export function openPalette(threads?: Thread[]): void {
  const resumeOnly = Array.isArray(threads);
  const unreadThreadIds = new Set(
    visibleTriage().filter(needsAttention).map((item) => item.threadId).filter(Boolean) as string[],
  );
  let activeCat: PalCat = resumeOnly ? "conversations" : "all";
  let sortBy: PalSort = "updated";
  let onlyUnread = false;
  let onlyArchived = false;
  let onlyAutomations = false;
  let sortOpen = false;
  let fileItems: PalItem[] = [];
  let scheduleItems: PalItem[] = [];
  let filesLoaded = !state.projectId;

  const tsOf = (iso?: string) => (iso ? Date.parse(iso) || 0 : 0);

  const buildConversations = (): PalItem[] => {
    const source = resumeOnly ? threads! : state.threads;
    const out: PalItem[] = [];
    for (const t of source) {
      const archived = !!t.archived;
      if (!resumeOnly) {
        if (onlyArchived ? !archived : archived) continue;
      }
      const unread = t.status === "waiting" || unreadThreadIds.has(t.id);
      if (onlyUnread && !unread) continue;
      if (onlyAutomations) continue;
      const parentId = (t.parentThreadId ?? "").trim();
      const parentThread = parentId ? state.threads.find((x) => x.id === parentId) : undefined;
      const forkMeta = parentId ? `Forked from ${parentThread?.title || "earlier chat"}` : "";
      const projName = state.projects.find((p) => p.id === t.projectId)?.name ?? translated("No project");
      const meta = [
        forkMeta,
        projName,
        t.worktree && t.worktree !== "main" ? t.worktree : "",
        timeAgo(t.updatedAt),
        resumeOnly ? t.id : "",
      ].filter(Boolean).join(" · ");
      out.push({
        cat: "conversations",
        label: t.title,
        hint: meta,
        badge: parentId ? "Fork" : t.id === state.threadId ? "Current" : undefined,
        ic: parentId ? "branch" : t.pinned ? "pin" : "comment",
        keywords: [parentId ? "fork forked branch" : "", projName, t.worktree ?? "", t.pinned ? "pinned" : ""].filter(Boolean).join(" "),
        ts: tsOf(t.updatedAt),
        promptTs: state.lastPrompt[t.id] ?? tsOf(t.updatedAt),
        unread,
        archived,
        run: () => void openThread(t.id),
      });
    }
    if (onlyAutomations && !resumeOnly) {
      return scheduleItems;
    }
    out.sort((a, b) => (sortBy === "prompt" ? (b.promptTs ?? 0) - (a.promptTs ?? 0) : (b.ts ?? 0) - (a.ts ?? 0)));
    return out;
  };

  const buildModes = (): PalItem[] => {
    if (resumeOnly) return [];
    const curGear = state.gear === "VectoHive" ? "VectoHive" : "Quick";
    return MODES
      .filter((m) => m.id === "Quick" || m.id === "VectoHive")
      .map((m): PalItem => {
        const isCur = curGear === m.id;
        return {
          cat: "modes",
          label: m.label,
          subLabel: m.alias,
          hint: m.description,
          badge: isCur ? "Current" : m.alias,
          ic: m.glyph,
          cmd: m.alias,
          noTranslate: true,
          keywords: `${m.label} ${m.alias} ${m.id} working mode gear`,
          run: () => {
            if (state.view !== "chat" || ox.big) {
              state.view = "chat";
              ox.big = false;
              emit("nav");
            }
            const synthetic = document.createElement("span");
            synthetic.dataset.id = m.id;
            void acts["pick-gear"]?.(synthetic, new Event("click"));
          },
        };
      });
  };

  const wizardItems: PalItem[] = resumeOnly ? [] : GUIDED_WIZARDS.map((w): PalItem => ({
    cat: "wizards",
    label: w.cmd,
    subLabel: w.title,
    hint: `${w.title} · ${w.desc}`,
    groupHeading: w.group,
    ic: w.ic,
    cmd: w.cmd,
    noTranslate: true,
    keywords: `${w.cmd} ${w.title} ${w.group} ${w.keywords}`,
    run: () => {
      if (state.view !== "chat" || ox.big) {
        state.view = "chat";
        ox.big = false;
        emit("nav");
      }
      void runInput(w.cmd);
    },
  }));

  const buildExtensions = (): PalItem[] => {
    if (resumeOnly) return [];
    return EXTENSION_ENTRIES.map((entry): PalItem => {
      const isCur = state.view === "extensions" && state.extTab === entry.tab;
      return {
        cat: "extensions",
        label: entry.label,
        hint: entry.hint,
        badge: isCur ? "Current" : undefined,
        ic: entry.ic,
        keywords: entry.keywords,
        run: () => {
          state.view = "extensions";
          state.extTab = entry.tab;
          ox.big = false;
          document.body.classList.remove("m-sb");
          emit("nav");
        },
      };
    });
  };

  const buildThemes = (): PalItem[] => {
    if (resumeOnly) return [];
    return THEME_PRESETS.map((entry): PalItem => {
      const isActive = activeThemeMatch(entry);
      const modeTag = entry.mode === "dark" ? "Dark" : "Light";
      return {
        cat: "themes",
        label: entry.name,
        hint: entry.note,
        badge: isActive ? "Active" : modeTag,
        ic: "theme",
        swatch: { bg: entry.bg, fg: entry.fg, ac: entry.ac },
        groupHeading: entry.mode === "dark" ? "Dark Themes (10)" : "Light Themes (10)",
        noTranslate: true,
        keywords: `${entry.name} ${entry.mode} theme appearance palette color ${entry.note}`,
        run: () => applyAppearanceTheme(entry),
      };
    });
  };

  const staticCommands: PalItem[] = resumeOnly ? [] : [
    ...TABS.map((t) => ({
      cat: "commands" as const,
      label: t.label,
      hint: t.id === "outputs" ? "Previews, documents and review notes" : "Right panel",
      ic: t.id === "files" ? "folder" : t.id === "changes" ? "branch" : t.id === "browser" ? "globe" : t.id === "context" ? "layers" : t.id === "outputs" ? "eye" : "grid",
      run: () => showPanel(t.id),
    })),
    { cat: "commands", label: "Start a new chat", hint: "Ctrl+Alt+N", ic: "compose", run: () => void newChat() },
    { cat: "commands", label: "New Project", hint: "Add folder or clone", ic: "folderPlus", run: () => openAddProject() },
    { cat: "commands", label: "Open SSH Host", hint: "Remote SSH config", ic: "server", run: () => openSshHost() },
    { cat: "commands", label: "Open full screen / split view", hint: "Ctrl+Shift+.", ic: "expand", run: () => { (acts["toggle-rp-expand"] as any)?.(); } },
    { cat: "commands", label: "Start or stop live voice", hint: "Voice", ic: "wave", run: () => { (acts["voice-toggle"] as any)?.(); } },
    { cat: "commands", label: "Open Schedules", hint: "Workspace", ic: "clock", run: () => { state.view = "schedules"; emit("nav"); } },
    { cat: "commands", label: "Open Extensions", hint: "Plugins, MCP, skills, agents", ic: "grid", run: () => { state.view = "extensions"; emit("nav"); } },
    { cat: "commands", label: "Open Settings", hint: "Preferences", ic: "gear", run: () => { state.view = "settings"; emit("nav"); } },
    ...state.commands
      .filter((c) => !GUIDED_CMD_SET.has(c.name) && !MODE_CMD_SET.has(c.name) && !(c.category === "Start work" && c.name !== "/goal") && c.source !== "guided")
      .map((c) => ({
        cat: "commands" as const,
        label: `${c.name}${c.args ? " " + c.args : ""}`,
        hint: c.description,
        ic: "term",
        cmd: c.name,
        run: () => {
          if (!c.args) { void runInput(c.name); return; }
          if (composerEl().querySelector<HTMLTextAreaElement>("#prompt")?.value || state.chips.length) {
            toast("Your draft is still here. Finish it before inserting a command.");
            return;
          }
          state.view = "chat"; ox.big = false; state.draft = c.name + " "; emit("nav", "composer");
        },
      })),
  ];

  const buildProjects = (): PalItem[] => {
    if (resumeOnly) return [];
    const projs = state.projects
      .filter((p) => (onlyArchived ? !!p.archived : !p.archived))
      .map((p): PalItem => ({
        cat: "projects",
        label: p.name,
        hint: p.path || p.defaultBranch || "Project",
        ic: p.pinned ? "pin" : "folder",
        run: () => void selectProject(p.id),
      }));
    return [
      ...projs,
      { cat: "projects", label: "New Project...", hint: "Add folder or GitHub repo", ic: "folderPlus", run: () => openAddProject() },
      { cat: "projects", label: "Open SSH Host...", hint: "Connect via ~/.ssh/config", ic: "server", run: () => openSshHost() },
    ];
  };

  const settingItems: PalItem[] = resumeOnly ? [] : [
    ...SETTINGS_ENTRIES.map((s): PalItem => ({
      cat: "settings",
      label: s.label,
      hint: s.hint,
      ic: "gear",
      run: () => { state.view = "settings"; state.settingsSection = s.sec; emit("nav"); },
    })),
    ...PARITY_SETTINGS.slice(0, 50).map((d): PalItem => ({
      cat: "settings",
      label: d.key.replace(/^(hooks|permissions|sandbox|browser|autoCompact|gitAttribution|cliInheritance)\./, "").replace(/([A-Z])/g, " $1").replace(/^./, (c) => c.toUpperCase()),
      hint: `Settings · ${d.uiSection}`,
      ic: "sliders",
      run: () => { state.view = "settings"; state.settingsSection = d.uiSection || "general"; emit("nav"); },
    })),
  ];

  const label = resumeOnly ? "Resume a chat" : "Jump to chats, forks, themes, extensions, wizards, modes...";
  const bg = shell(`
    <div class="pal-layout${resumeOnly ? " is-single" : ""}">
      ${resumeOnly ? "" : `<nav class="pal-rail" aria-label="Search categories" id="pal-rail">
        ${PAL_CATS.map((c) => `<button type="button" class="pal-cat${c.id === activeCat ? " on" : ""}" data-pal-cat="${c.id}" aria-pressed="${c.id === activeCat}" title="${esc(c.title ?? c.label)}" aria-label="${esc(c.title ?? c.label)}"><span class="pal-cat-l">${icon(c.ic, 14)}<span class="ell">${esc(c.label)}</span></span><span class="pal-cat-cnt mono" data-pal-cnt="${c.id}">0</span></button>`).join("")}
      </nav>`}
      <div class="pal-main">
        <div class="pal-top">
          ${icon("search", 15, "pal-search-ic")}
          <input id="pal-q" placeholder="${esc(label)}" aria-label="${esc(label)}" role="combobox" aria-expanded="true" aria-controls="pal-list" autocomplete="off" spellcheck="false">
          <button type="button" class="wb-btn pal-sort-btn" id="pal-sort-btn" aria-haspopup="menu" aria-expanded="false" aria-label="Sort and filter results" title="Sort and filter results">${icon("sliders", 15)}</button>
          <button type="button" class="wb-btn" data-x aria-label="Close">${icon("x", 14)}</button>
          <div class="pal-sort-pop" id="pal-sort-pop" role="menu" hidden></div>
        </div>
        <div class="modal-list pal-list" role="listbox" id="pal-list"></div>
        <div class="pal-foot">
          <span><kbd>Up/Down</kbd> Navigate</span>
          <span><kbd>Enter</kbd> Open</span>
          <span><kbd>Esc</kbd> Close</span>
        </div>
      </div>
    </div>`, undefined, "pal-modal");

  const input = $<HTMLInputElement>("#pal-q", bg)!;
  const list = $("#pal-list", bg)!;
  const rail = $("#pal-rail", bg);
  const sortBtn = $<HTMLButtonElement>("#pal-sort-btn", bg)!;
  const sortPop = $("#pal-sort-pop", bg)!;
  let sel = 0;
  let shown: PalItem[] = [];

  const scoreItem = (qv: string, it: PalItem): number => {
    if (!qv) return 1;
    const qLow = qv.toLowerCase();
    const trLabel = translated(it.label);
    if (it.label.toLowerCase() === qLow || trLabel.toLowerCase() === qLow) return 200;
    if (it.cmd && it.cmd.toLowerCase() === qLow) return 195;
    if (it.subLabel && it.subLabel.toLowerCase() === qLow) return 190;
    const sLabel = Math.max(
      fuzzy(qv, it.label),
      fuzzy(qv, trLabel),
      it.subLabel ? fuzzy(qv, it.subLabel) : -1,
    );
    if (sLabel >= 0) return sLabel + 60;
    const sHint = Math.max(fuzzy(qv, it.label + " " + it.hint), fuzzy(qv, trLabel + " " + translated(it.hint)));
    if (sHint >= 0) return sHint + 20;
    if (it.keywords) {
      const sKw = fuzzy(qv, it.keywords);
      if (sKw >= 0) return sKw;
    }
    return -1;
  };

  const filterList = (items: PalItem[], qv: string): { item: PalItem; score: number }[] => {
    const scored = items
      .map((item) => ({ item, score: scoreItem(qv, item) }))
      .filter((x) => x.score >= 0);
    if (qv) scored.sort((a, b) => b.score - a.score);
    return scored;
  };

  const renderSortPop = () => {
    const chk = (on: boolean) => (on ? icon("check", 13, "pal-chk") : '<span class="pal-chk-sp"></span>');
    const hasFilter = onlyUnread || onlyArchived || onlyAutomations;
    sortBtn.classList.toggle("on", hasFilter || sortBy !== "updated");
    sortPop.innerHTML = `
      <div class="casc-sub-title">Sort</div>
      <button type="button" class="ctx-mi" role="menuitemradio" aria-checked="${sortBy === "updated"}" data-pal-sort="updated"><span>Last Updated</span>${chk(sortBy === "updated")}</button>
      <button type="button" class="ctx-mi" role="menuitemradio" aria-checked="${sortBy === "prompt"}" data-pal-sort="prompt"><span>Last Prompt</span>${chk(sortBy === "prompt")}</button>
      <div class="casc-sep" role="separator"></div>
      <div class="casc-sub-title">Filter</div>
      <button type="button" class="ctx-mi" role="menuitemcheckbox" aria-checked="${onlyUnread}" data-pal-filter="unread"><span>Only Unread</span>${chk(onlyUnread)}</button>
      <button type="button" class="ctx-mi" role="menuitemcheckbox" aria-checked="${onlyArchived}" data-pal-filter="archived"><span>Only Archived</span>${chk(onlyArchived)}</button>
      <button type="button" class="ctx-mi" role="menuitemcheckbox" aria-checked="${onlyAutomations}" data-pal-filter="automations"><span>Only Automations</span>${chk(onlyAutomations)}</button>`;
  };

  const setSortOpen = (open: boolean) => {
    sortOpen = open;
    sortPop.hidden = !open;
    sortBtn.setAttribute("aria-expanded", String(open));
    if (open) {
      renderSortPop();
      triggerOverlayMotion(sortPop, "vc-pop-enter");
    }
  };

  const buildAllOverview = (byCat: Record<PalConcreteCat, { item: PalItem; score: number }[]>): PalItem[] => {
    const out: PalItem[] = [];
    const pushGroup = (heading: string, items: PalItem[]) => {
      for (const item of items) out.push({ ...item, groupHeading: heading });
    };
    const chats = byCat.conversations.map((x) => x.item).slice(0, 6);
    if (chats.length) pushGroup("Chats & Forks", chats);
    const modes = byCat.modes.map((x) => x.item);
    if (modes.length) pushGroup("Working Modes", modes);
    const wizards = byCat.wizards.map((x) => x.item).filter((x) => x.cmd && QUICK_WIZARD_CMDS.has(x.cmd));
    if (wizards.length) pushGroup("Guided Wizards", wizards);
    const exts = byCat.extensions.map((x) => x.item);
    if (exts.length) pushGroup("Extensions", exts);
    const allThemes = byCat.themes.map((x) => x.item);
    const activeTheme = allThemes.find((x) => x.badge === "Active");
    const themePicks = [
      ...(activeTheme ? [activeTheme] : []),
      ...allThemes.filter((x) => x !== activeTheme && QUICK_THEME_NAMES.has(x.label)),
    ].slice(0, 5);
    if (themePicks.length) pushGroup("Appearance Themes", themePicks);
    const cmds = byCat.commands.map((x) => x.item).slice(0, 6);
    if (cmds.length) pushGroup("Commands", cmds);
    return out;
  };

  const paint = () => {
    const qv = input.value.trim();
    const byCat: Record<PalConcreteCat, { item: PalItem; score: number }[]> = {
      conversations: filterList(buildConversations(), qv),
      modes: filterList(buildModes(), qv),
      wizards: filterList(wizardItems, qv),
      extensions: filterList(buildExtensions(), qv),
      themes: filterList(buildThemes(), qv),
      commands: filterList(staticCommands, qv),
      files: filterList(fileItems, qv),
      projects: filterList(buildProjects(), qv),
      settings: filterList(settingItems, qv),
    };
    const totalCount = PAL_CONCRETE_CATS.reduce((sum, id) => sum + byCat[id].length, 0);

    if (rail) {
      for (const c of PAL_CATS) {
        const btn = rail.querySelector<HTMLElement>(`[data-pal-cat="${c.id}"]`);
        const cnt = rail.querySelector<HTMLElement>(`[data-pal-cnt="${c.id}"]`);
        if (btn) {
          const on = c.id === activeCat;
          btn.classList.toggle("on", on);
          btn.setAttribute("aria-pressed", String(on));
        }
        if (cnt) cnt.textContent = String(c.id === "all" ? totalCount : byCat[c.id].length);
      }
    }

    if (activeCat === "all") {
      if (!qv) {
        shown = buildAllOverview(byCat);
      } else {
        const combined = PAL_CONCRETE_CATS.flatMap((id) => byCat[id]);
        combined.sort((a, b) => b.score - a.score);
        shown = combined.slice(0, 60).map((x) => ({ ...x.item, groupHeading: undefined }));
      }
    } else {
      shown = byCat[activeCat].slice(0, 60).map((x) => (qv ? { ...x.item, groupHeading: undefined } : x.item));
    }

    sel = Math.min(sel, Math.max(0, shown.length - 1));
    const emptyMsg = activeCat === "files" && !state.projectId
      ? "Select a project to search its files."
      : activeCat === "files" && !filesLoaded
        ? "Loading project files..."
        : "Nothing matches.";
    let html = "";
    let lastHeading = "";
    for (let i = 0; i < shown.length; i++) {
      const it = shown[i];
      if (it.groupHeading && it.groupHeading !== lastHeading) {
        lastHeading = it.groupHeading;
        html += `<div class="pal-sec-h" role="presentation">${esc(it.groupHeading)}</div>`;
      }
      const leading = it.swatch
        ? `<span class="vap-swatch" aria-hidden="true" style="--vp-bg:${it.swatch.bg};--vp-fg:${it.swatch.fg};--vp-ac:${it.swatch.ac}"><i></i><i></i><i></i></span>`
        : icon(it.ic, 14);
      const badge = it.badge ? `<span class="pal-badge">${esc(it.badge)}</span>` : "";
      const noTr = it.noTranslate ? ' translate="no"' : "";
      html += `<button type="button" id="pal-item-${i}" role="option" tabindex="-1" aria-selected="${i === sel}" class="cmdk-item ${i === sel ? "sel" : ""}" data-i="${i}" data-pal-item-cat="${it.cat}" title="${esc(it.label)} · ${esc(it.hint)}" ${it.cmd ? `data-command="${esc(it.cmd)}"` : ""}><span class="pal-item-l">${leading}<span class="ell"${noTr}>${esc(it.label)}</span>${badge}</span><span class="hint ell">${esc(it.hint)}</span></button>`;
    }
    list.innerHTML = html || `<div class="pal-empty">${esc(emptyMsg)}</div>`;
    if (shown.length) input.setAttribute("aria-activedescendant", `pal-item-${sel}`);
    else input.removeAttribute("aria-activedescendant");
    list.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
  };

  const go = (i: number) => {
    const it = shown[i];
    if (it) { closeModal(); it.run(); }
  };

  bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", closeModal));
  rail?.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-pal-cat]");
    if (!b) return;
    activeCat = b.dataset.palCat as PalCat;
    sel = 0;
    paint();
    input.focus();
  });
  sortBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    setSortOpen(!sortOpen);
  });
  sortPop.addEventListener("click", (e) => {
    e.stopPropagation();
    const s = (e.target as HTMLElement).closest<HTMLElement>("[data-pal-sort]");
    if (s) {
      sortBy = s.dataset.palSort as PalSort;
      if (!resumeOnly && activeCat !== "conversations") activeCat = "conversations";
      renderSortPop();
      sel = 0;
      paint();
      return;
    }
    const f = (e.target as HTMLElement).closest<HTMLElement>("[data-pal-filter]");
    if (f) {
      const k = f.dataset.palFilter;
      if (k === "unread") onlyUnread = !onlyUnread;
      else if (k === "archived") onlyArchived = !onlyArchived;
      else if (k === "automations") onlyAutomations = !onlyAutomations;
      if (!resumeOnly && (onlyUnread || onlyArchived || onlyAutomations) && activeCat !== "conversations") {
        activeCat = "conversations";
      }
      renderSortPop();
      sel = 0;
      paint();
    }
  });
  bg.addEventListener("click", (e) => {
    if (sortOpen && !(e.target as HTMLElement).closest("#pal-sort-pop, #pal-sort-btn")) {
      setSortOpen(false);
    }
  });
  bg.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    if (e.key === "Escape" && sortOpen) {
      e.preventDefault();
      e.stopPropagation();
      setSortOpen(false);
      input.focus();
      return;
    }
    if (rail && rail.contains(document.activeElement)) {
      const step = e.key === "ArrowDown" || e.key === "ArrowRight" ? 1
        : e.key === "ArrowUp" || e.key === "ArrowLeft" ? -1 : 0;
      if (step) {
        const btns = Array.from(rail.querySelectorAll<HTMLElement>("[data-pal-cat]"));
        const cur = btns.indexOf(document.activeElement as HTMLElement);
        if (cur >= 0) {
          e.preventDefault();
          const nextBtn = btns[(cur + step + btns.length) % btns.length];
          activeCat = nextBtn.dataset.palCat as PalCat;
          sel = 0;
          paint();
          nextBtn.focus();
        }
      }
    }
  });
  input.addEventListener("input", () => {
    sel = 0;
    paint();
  });
  input.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    if (e.key === "ArrowDown") { sel = Math.min(sel + 1, Math.max(0, shown.length - 1)); paint(); e.preventDefault(); }
    else if (e.key === "ArrowUp") { sel = Math.max(sel - 1, 0); paint(); e.preventDefault(); }
    else if (e.key === "Enter") { go(sel); e.preventDefault(); }
  });
  list.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-i]");
    if (b) go(Number(b.dataset.i));
  });

  renderSortPop();
  paint();
  input.focus();

  // Lazily hydrate project files and schedules without blocking palette open.
  if (!resumeOnly && state.projectId) {
    const pid = state.projectId;
    const wt = state.worktree || "main";
    void tryGet<{ mentions?: { kind?: string; label?: string; value?: string; detail?: string }[] }>(
      `/api/mentions${q({ project_id: pid, worktree: wt, q: "" })}`,
      { mentions: [] },
    ).then((res) => {
      if (!bg.isConnected) return;
      filesLoaded = true;
      const listRaw = Array.isArray(res?.mentions) ? res.mentions : [];
      fileItems = listRaw
        .filter((m) => !m.kind || m.kind === "file" || m.kind === "path")
        .slice(0, 120)
        .map((m): PalItem => {
          const path = m.value || m.label || "";
          const name = path.split(/[\\/]/).pop() || path;
          return {
            cat: "files",
            label: name,
            hint: path,
            ic: "file",
            run: () => {
              showPanel("files");
              const synthetic = document.createElement("span");
              synthetic.dataset.wt = wt;
              synthetic.dataset.path = path;
              void acts["tree-file"]?.(synthetic, new Event("click"));
            },
          };
        });
      paint();
    });
  }
  if (!resumeOnly) {
    void tryGet<{ schedules?: Schedule[] }>("/api/schedules", { schedules: [] }).then((res) => {
      if (!bg.isConnected) return;
      const scheds = Array.isArray(res?.schedules) ? res.schedules : [];
      scheduleItems = scheds.map((s): PalItem => ({
        cat: "conversations",
        label: s.name,
        hint: `${s.enabled ? "Active" : "Paused"} · ${s.cron}`,
        ic: "clock",
        automation: true,
        run: () => { state.view = "schedules"; emit("nav"); },
      }));
      if (onlyAutomations) paint();
    });
  }
}

export function initOverlays(): void {
  acts["close-modal"] = () => closeModal();
  acts["open-shortcuts"] = () => openShortcuts();
  acts["open-palette"] = () => openPalette();
  acts["open-ssh-host"] = (el) => openSshHost(el.dataset.host ?? "");
  document.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || document.querySelector("dialog[open]")) return;
    if (e.key === "Escape" && modalOpen()) { closeModal(); e.preventDefault(); }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { e.preventDefault(); if (!modalOpen()) openPalette(); }
  });
}

export function openNewPreview(): void {
  const { projectId, threadId, worktree } = state;
  let kind = "html";
  const bg = shell(`<div class="modal-head"><span>New preview</span><button class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <div style="padding:14px;display:flex;flex-direction:column;gap:10px">
      <label class="sr" for="np-title">Title</label><input class="field" id="np-title" placeholder="Title, for example Sign-in page" style="height:34px">
      <div class="seg" role="group" aria-label="Preview type" id="np-kind"><button class="on" data-k="html">Web page</button><button data-k="markdown">Document</button><button data-k="image">Image</button><button data-k="url">Local address</button></div>
      <div id="np-body"></div>
      <div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-x>Cancel</button><button class="btn-cta" data-ok>Create preview</button></div></div>`);
  const body = $("#np-body", bg)!;
  const current = () => bg.isConnected && state.projectId === projectId && state.threadId === threadId && state.worktree === worktree;
  const draftByKind = new Map<string, string>();
  let imageRequest = 0;
  let imgData = "";
  let imgLoading = false;
  const paint = () => {
    imageRequest++;
    imgData = "";
    imgLoading = false;
    body.innerHTML = kind === "url"
      ? `<input class="field mono" id="np-in" placeholder="http://localhost:3000" aria-label="Local web address" style="height:34px;width:100%"><div class="rev-note" style="margin-top:6px">Local addresses open right away. You can enable other sites in Settings &gt; Workspace &amp; System.</div>`
      : kind === "image"
        ? `<input type="file" id="np-file" accept="image/*" aria-label="Choose an image" class="field" style="height:auto;padding:6px"><input class="field mono" id="np-in" placeholder="or paste an image address" aria-label="Image address" style="height:34px;width:100%;margin-top:6px">`
        : spokenField(kind === "html" ? "HTML" : "Markdown", `<textarea class="field" id="np-in" rows="7" aria-label="${kind === "html" ? "HTML" : "Markdown"}" placeholder="${kind === "html" ? "Paste the page HTML" : "Paste the document text"}" style="font-size:12px"></textarea>`, { local: true });
    $<HTMLInputElement>("#np-in", bg)!.value = draftByKind.get(kind) ?? "";
    $<HTMLInputElement>("#np-file", bg)?.addEventListener("change", (e) => {
      const request = ++imageRequest;
      imgData = ""; imgLoading = false;
      const f = (e.target as HTMLInputElement).files?.[0]; if (!f) return;
      if (f.size > 8_000_000) { toast("That image is large. Pick one under 8 MB for a preview.", true); return; }
      imgLoading = true;
      const r = new FileReader();
      r.onload = () => { if (current() && request === imageRequest) { imgData = String(r.result ?? ""); imgLoading = false; } };
      r.onerror = () => { if (current() && request === imageRequest) { imgLoading = false; toast("Could not read that image file.", true); } };
      r.readAsDataURL(f);
    });
  };
  paint();
  $("#np-kind", bg)!.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-k]");
    if (!b || kind === b.dataset.k) return;
    draftByKind.set(kind, $<HTMLInputElement>("#np-in", bg)!.value);
    kind = b.dataset.k!;
    $("#np-kind", bg)!.querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
    paint();
    triggerOverlayMotion(body);
  });
  bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", closeModal));
  const submit = $<HTMLButtonElement>("[data-ok]", bg)!;
  submit.addEventListener("click", async () => {
    if (submit.disabled || !current()) return;
    const title = $<HTMLInputElement>("#np-title", bg)!.value.trim();
    const val = ($<HTMLInputElement>("#np-in", bg)?.value ?? "").trim();
    if (kind === "url" && !val) { toast("Type a local address first.", true); return; }
    if (kind === "image" && imgLoading) { toast("Still loading the image, please wait a moment."); return; }
    const content = kind === "image" ? (imgData || val) : val;
    if (kind !== "url" && !title) { toast("Give the preview a title.", true); return; }
    if (!content) { toast("Add some content first.", true); return; }
    try {
      const controls = bg.querySelectorAll<HTMLInputElement | HTMLButtonElement | HTMLTextAreaElement>("input, textarea, [data-k], [data-ok]");
      controls.forEach((control) => { control.disabled = true; });
      if (kind === "url") {
        if (await openUrlPreview(val, title, current) && current()) closeModal();
        return;
      }
      const r = await post<{ artifact: { id: string } }>("/api/artifacts", { projectId: projectId ?? "", threadId: threadId ?? "", title, kind, content });
      if (!r.artifact?.id) throw new Error("The engine did not confirm the saved preview.");
      await loadArtifacts();
      if (!current()) return;
      closeModal(); ox.selId = r.artifact.id; ox.tmp = null; emit("outputs", "rp"); toast("Preview created.");
    } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Previews are saved by the engine, which is not running." : (e as Error).message, true); }
    finally { bg.querySelectorAll<HTMLInputElement>("input, textarea, [data-k], [data-ok]").forEach((control) => { control.disabled = false; }); }
  });
}
