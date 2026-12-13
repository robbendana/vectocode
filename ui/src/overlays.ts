import { spokenField } from "./field-mic";
import { esc, icon, fuzzy, $ } from "./dom";
import { state, emit, toast } from "./state";
import { patch, post, ApiError } from "./api";
import { acts } from "./actions";
import { loadProjects, selectProject, openThread, newChat, loadArtifacts, refreshThread } from "./data";
import { ox, openUrlPreview } from "./outputs";
import { canBrowse, pickFolder, loadCaps } from "./native";
import { runInput, composerEl } from "./composer";
import { githubConnected, githubReposList, cloneGithubRepo } from "./github";
import type { Thread, ThreadRun } from "./types";
import { TABS, showPanel } from "./panels";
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

function shell(inner: string, onClose?: () => void): HTMLElement {
  closeModal();
  returnFocus = document.activeElement as HTMLElement | null;
  activeOnClose = onClose;
  const bg = document.createElement("div");
  bg.className = "overlay-bg";
  bg.innerHTML = `<div class="modal" role="dialog" aria-modal="true">${inner}</div>`;
  const heading = bg.querySelector<HTMLElement>(".modal-head span");
  if (heading) {
    heading.id = "modal-title";
    bg.firstElementChild!.setAttribute("aria-labelledby", heading.id);
  } else bg.firstElementChild!.setAttribute("aria-label", "Search and commands");
  bg.addEventListener("mousedown", (e) => { if (e.target === bg) { e.preventDefault(); closeModal(); } });
  bg.addEventListener("keydown", (e) => {
    if (e.key !== "Tab") return;
    const focusable = Array.from(bg.querySelectorAll<HTMLElement>('button, input, textarea, select, a[href], [tabindex]'))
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

export function confirmBox(title: string, body: string, okLabel: string, preview?: HTMLElement): Promise<boolean> {
  return new Promise((resolve) => {
    let settled = false;
    const settle = (v: boolean) => { if (!settled) { settled = true; resolve(v); } };
    const bg = shell(`<div class="modal-head"><span>${esc(title)}</span></div><div style="padding:14px;display:flex;flex-direction:column;gap:14px"><div style="font-size:13px;color:var(--text-2);line-height:1.5">${esc(body)}</div><div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-no>Cancel</button><button class="btn-cta" data-yes>${esc(okLabel)}</button></div></div>`, () => settle(false));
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
  let tab: "local" | "github" = "local";
  const bg = shell(`<div class="modal-head"><span>Add a project folder</span><button class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <div style="padding:14px;display:flex;flex-direction:column;gap:10px">
      <div class="seg" role="tablist" id="ap-tabs"><button role="tab" class="on" data-ap="local">Folder on this PC</button><button role="tab" data-ap="github">${icon("github", 12)}Copy from GitHub</button></div>
      <div id="ap-local" style="display:flex;flex-direction:column;gap:10px">
        <div class="note-box" style="border-style:solid">Pick any project folder on your computer. VectoCode only remembers where it lives and never deletes your files.</div>
        <label class="sr" for="pj-name">Project name</label><input class="field" id="pj-name" placeholder="Project name (auto-filled when you pick a folder)" style="height:34px">
        <label class="sr" for="pj-path">Folder path</label><div class="btn-row" style="flex-wrap:nowrap"><input class="field mono" id="pj-path" placeholder="Folder path on your PC" style="height:34px;flex:1">${canBrowse() ? `<button class="btn-sec" data-testid="browse-folder" data-browse>Pick folder</button>` : ""}</div>
        <div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-x>Cancel</button><button class="btn-cta" data-ok>Add project</button></div>
      </div>
      <div id="ap-gh" hidden style="display:none;flex-direction:column;gap:10px">
        ${ghReady
          ? `<input class="field" id="gh-clone-q" placeholder="Search your GitHub projects..." style="height:34px">
             <div class="modal-list" id="gh-clone-list" style="max-height:240px">${repos.map((r) => `<button class="cmdk-item" data-repo="${esc(r.fullName)}"><span class="ell">${esc(r.fullName)}</span><span class="hint">${r.private ? "private" : "public"} · ${esc(r.defaultBranch)}</span></button>`).join("") || '<div class="empty-note">No projects loaded yet. Refresh in Settings &gt; GitHub.</div>'}</div>`
          : `<div class="note-box">Connect GitHub first to copy and open your projects here in one click.</div>
             <div class="btn-row" style="justify-content:flex-end"><button class="btn-sec" data-gh-settings>Connect GitHub</button></div>`}
      </div>
    </div>`);
  const name = $<HTMLInputElement>("#pj-name", bg)!, path = $<HTMLInputElement>("#pj-path", bg)!;
  const localDiv = $("#ap-local", bg)!, ghDiv = $("#ap-gh", bg)!;
  name.focus(); void loadCaps();
  $("#ap-tabs", bg)!.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-ap]"); if (!b) return;
    tab = b.dataset.ap as "local" | "github";
    $("#ap-tabs", bg)!.querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
    localDiv.hidden = tab !== "local"; localDiv.style.display = tab === "local" ? "flex" : "none";
    ghDiv.hidden = tab !== "github"; ghDiv.style.display = tab === "github" ? "flex" : "none";
  });
  $("#gh-clone-q", bg)?.addEventListener("input", (e) => {
    const qv = (e.target as HTMLInputElement).value.trim().toLowerCase();
    bg.querySelectorAll<HTMLElement>("[data-repo]").forEach((el) => { el.hidden = !el.dataset.repo!.toLowerCase().includes(qv); });
  });
  bg.querySelectorAll<HTMLElement>("[data-repo]").forEach((b) => b.addEventListener("click", async () => {
    const full = b.dataset.repo!; closeModal(); await cloneGithubRepo(full);
  }));
  $("[data-gh-settings]", bg)?.addEventListener("click", () => { closeModal(); state.view = "settings"; state.settingsSection = "github"; emit("nav"); });
  $("[data-browse]", bg)?.addEventListener("click", async () => { const p = await pickFolder(); if (p) { path.value = p; if (!name.value.trim()) name.value = p.split(/[\\/]/).filter(Boolean).pop() ?? ""; } });
  bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", closeModal));
  $("[data-ok]", bg)!.addEventListener("click", async () => {
    const p = path.value.trim(); const n = name.value.trim() || p.split(/[\\/]/).filter(Boolean).pop() || "project";
    if (!p) { toast("Enter the folder path first.", true); return; }
    try {
      await openRegisteredFolder(n, p, true);
    } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "The engine is not running, so projects cannot be added yet." : (e as Error).message, true); }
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

interface PItem { label: string; hint: string; run: () => void; cmd?: string }
export function openPalette(threads?: Thread[]): void {
  const chats = (threads ?? state.threads.filter((t) => !t.archived)).map((t) => ({
    label: t.title,
    hint: [state.projects.find((p) => p.id === t.projectId)?.name ?? translated("No project"), t.worktree || "main", threads ? t.id : ""].filter(Boolean).join(" · "),
    run: () => void openThread(t.id),
  }));
  const items: PItem[] = threads ? chats : [
    { label: "Start a new chat", hint: "Chat", run: () => void newChat() },
    { label: "Pick a project folder", hint: "Project", run: () => openAddProject() },
    { label: "Open full screen / split view", hint: "Ctrl+Shift+.", run: () => { (acts["toggle-rp-expand"] as any)?.(); } },
    { label: "Open saved logins & passwords", hint: "Settings", run: () => { state.view = "settings"; state.settingsSection = "vault"; emit("nav"); } },
    { label: "Explore connectors", hint: "Settings", run: () => { state.view = "settings"; state.settingsSection = "connectors"; emit("nav"); } },
    { label: "Connect GitHub", hint: "Settings", run: () => { state.view = "settings"; state.settingsSection = "github"; emit("nav"); } },
    { label: "Start or stop live voice", hint: "Voice", run: () => { (acts["voice-toggle"] as any)?.(); } },
    { label: "Open Settings", hint: "View", run: () => { state.view = "settings"; emit("nav"); } },
    { label: "Open Extensions & Playbooks", hint: "View", run: () => { state.view = "extensions"; emit("nav"); } },
    { label: "Open Schedules", hint: "View", run: () => { state.view = "schedules"; emit("nav"); } },
    ...TABS.map((t) => ({ label: t.label, hint: t.id === "outputs" ? "Previews, documents and pinned notes" : "Panel", run: () => showPanel(t.id) })),
    ...chats,
    ...state.commands.map((c) => ({ label: `${c.name}${c.args ? " " + c.args : ""}`, hint: c.description, cmd: c.name, run: () => {
      if (!c.args) { void runInput(c.name); return; }
      if (composerEl().querySelector<HTMLTextAreaElement>("#prompt")?.value || state.chips.length) {
        toast("Your draft is still here. Finish it before inserting a command.");
        return;
      }
      state.view = "chat"; ox.big = false; state.draft = c.name + " "; emit("nav", "composer");
    } })),
  ];
  const label = threads ? "Resume a chat" : "Search and commands";
  const bg = shell(`<input id="pal-q" placeholder="${label}" aria-label="${label}" role="combobox" aria-expanded="true" aria-controls="pal-list" autocomplete="off"><div class="modal-list" role="listbox" id="pal-list"></div>`);
  const input = $<HTMLInputElement>("#pal-q", bg)!, list = $("#pal-list", bg)!;
  let sel = 0, shown: PItem[] = [];
  const paint = () => {
    const qv = input.value.trim();
    shown = items.map((it) => ({ it, s: Math.max(fuzzy(qv, it.label + " " + it.hint), fuzzy(qv, translated(it.label) + " " + translated(it.hint))) }))
      .filter((x) => x.s >= 0).sort((a, b) => b.s - a.s).slice(0, 60).map((x) => x.it);
    sel = Math.min(sel, Math.max(0, shown.length - 1));
    list.innerHTML = shown.map((it, i) => `<button id="pal-item-${i}" role="option" tabindex="-1" aria-selected="${i === sel}" class="cmdk-item ${i === sel ? "sel" : ""}" data-i="${i}" title="${esc(it.label)} · ${esc(it.hint)}" ${it.cmd ? `data-command="${esc(it.cmd)}"` : ""}><span class="ell">${esc(it.label)}</span><span class="hint ell" style="max-width:55%">${esc(it.hint)}</span></button>`).join("") || `<div class="menu empty" style="display:block;position:static;border:0">Nothing matches.</div>`;
    if (shown.length) input.setAttribute("aria-activedescendant", `pal-item-${sel}`);
    else input.removeAttribute("aria-activedescendant");
    list.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
  };
  const go = (i: number) => { const it = shown[i]; if (it) { closeModal(); it.run(); } };
  input.addEventListener("input", () => { sel = 0; paint(); });
  input.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    if (e.key === "ArrowDown") { sel = Math.min(sel + 1, Math.max(0, shown.length - 1)); paint(); e.preventDefault(); }
    else if (e.key === "ArrowUp") { sel = Math.max(sel - 1, 0); paint(); e.preventDefault(); }
    else if (e.key === "Enter") { go(sel); e.preventDefault(); }
  });
  list.addEventListener("click", (e) => { const b = (e.target as HTMLElement).closest<HTMLElement>("[data-i]"); if (b) go(Number(b.dataset.i)); });
  paint(); input.focus();
}

export function initOverlays(): void {
  acts["close-modal"] = () => closeModal();
  acts["open-shortcuts"] = () => openShortcuts();
  acts["open-palette"] = () => openPalette();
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
      ? `<input class="field mono" id="np-in" placeholder="http://localhost:3000" aria-label="Local web address" style="height:34px;width:100%"><div class="rev-note" style="margin-top:6px">Local addresses open right away. You can enable other sites in Settings &gt; Browser.</div>`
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


