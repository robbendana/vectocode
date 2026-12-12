import { esc, icon, fuzzy, $ } from "./dom";
import { state, emit, toast } from "./state";
import { post, ApiError } from "./api";
import { acts } from "./actions";
import { loadProjects, selectProject, openThread, newChat, loadArtifacts } from "./data";
import { ox, openUrlPreview } from "./outputs";
import { canBrowse, pickFolder, loadCaps } from "./native";
import { runInput } from "./composer";
import { githubConnected, githubReposList, cloneGithubRepo } from "./github";

const host = () => document.getElementById("overlay-host")!;
let activeOnClose: (() => void) | undefined;

export function closeModal(): void {
  const cb = activeOnClose;
  activeOnClose = undefined;
  host().innerHTML = "";
  cb?.();
}
export const modalOpen = () => host().childElementCount > 0;

function shell(inner: string, onClose?: () => void): HTMLElement {
  closeModal();
  activeOnClose = onClose;
  const bg = document.createElement("div");
  bg.className = "overlay-bg";
  bg.innerHTML = `<div class="modal" role="dialog" aria-modal="true">${inner}</div>`;
  bg.addEventListener("mousedown", (e) => { if (e.target === bg) closeModal(); });
  host().appendChild(bg);
  return bg;
}

export function askText(title: string, placeholder: string, opts: { multiline?: boolean; okLabel?: string; value?: string } = {}): Promise<string | null> {
  return new Promise((resolve) => {
    let settled = false;
    const settle = (v: string | null) => { if (!settled) { settled = true; resolve(v); } };
    const bg = shell(`<div class="modal-head"><span>${esc(title)}</span><button class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
      <div style="padding:14px;display:flex;flex-direction:column;gap:12px">
        ${opts.multiline ? `<textarea class="field" id="ask-in" rows="4" placeholder="${esc(placeholder)}" style="font-family:var(--font);font-size:13px">${esc(opts.value ?? "")}</textarea>` : `<input class="field" id="ask-in" placeholder="${esc(placeholder)}" value="${esc(opts.value ?? "")}" style="height:34px">`}
        <div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-x>Cancel</button><button class="btn-cta" data-ok>${esc(opts.okLabel ?? "OK")}</button></div></div>`, () => settle(null));
    const input = $<HTMLInputElement>("#ask-in", bg)!;
    input.focus();
    const done = (v: string | null) => { settle(v); closeModal(); };
    bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", () => done(null)));
    $("[data-ok]", bg)!.addEventListener("click", () => done(input.value.trim() || null));
    input.addEventListener("keydown", (e) => { if (e.key === "Enter" && (!opts.multiline || e.ctrlKey || e.metaKey)) { e.preventDefault(); done(input.value.trim() || null); } if (e.key === "Escape") done(null); });
  });
}

export function confirmBox(title: string, body: string, okLabel: string): Promise<boolean> {
  return new Promise((resolve) => {
    let settled = false;
    const settle = (v: boolean) => { if (!settled) { settled = true; resolve(v); } };
    const bg = shell(`<div class="modal-head"><span>${esc(title)}</span></div><div style="padding:14px;display:flex;flex-direction:column;gap:14px"><div style="font-size:13px;color:var(--text-2);line-height:1.5">${esc(body)}</div><div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-no>Cancel</button><button class="btn-cta" data-yes>${esc(okLabel)}</button></div></div>`, () => settle(false));
    $("[data-no]", bg)!.addEventListener("click", () => { settle(false); closeModal(); });
    const yes = $("[data-yes]", bg)!; yes.addEventListener("click", () => { settle(true); closeModal(); }); (yes as HTMLElement).focus();
  });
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
      const r = await post<{ project: { id: string } }>("/api/projects", { name: n, path: p });
      closeModal(); await loadProjects(); await selectProject(r.project.id); toast(`Added ${n}`);
    } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "The engine is not running, so projects cannot be added yet." : (e as Error).message, true); }
  });
}

const SHORTCUTS: [string, string][] = [
  ["Send message", "Enter"], ["New line", "Shift+Enter"], ["Quick search & actions", "Ctrl+K"], ["Switch Safety Shield", "Shift+Tab"],
  ["Quick actions menu", "/"], ["Run a terminal command", "!"], ["Pick a project file or helper", "@"],
  ["Show keyboard shortcuts (empty prompt)", "?"], ["Close popup", "Esc"], ["Show or hide right panel", "Ctrl+."], ["Open full screen panel", "Ctrl+Shift+."],
];
export function openShortcuts(): void {
  shell(`<div class="modal-head"><span>Keyboard shortcuts</span><button class="wb-btn" data-act="close-modal" aria-label="Close">${icon("x")}</button></div>
    <div class="keys">${SHORTCUTS.map(([a, k]) => `<span>${esc(a)}</span><span>${k.split("+").map((x) => `<kbd>${esc(x)}</kbd>`).join(" ")}</span>`).join("")}</div>`);
}

interface PItem { label: string; hint: string; run: () => void; cmd?: string }
const PANEL_LABEL: Record<string, string> = {
  work: "Work",
  files: "Files",
  changes: "Changes",
  browser: "Browser",
  context: "Chat memory",
  outputs: "Previews & Docs",
};
export function openPalette(): void {
  const items: PItem[] = [
    { label: "Start a new chat", hint: "Chat", run: () => void newChat() },
    { label: "Pick a project folder", hint: "Project", run: () => openAddProject() },
    { label: "Open full screen / split view", hint: "Ctrl+Shift+.", run: () => { (acts["toggle-rp-expand"] as any)?.(); } },
    { label: "Open built-in browser", hint: "Browser", run: () => { state.view = "chat"; state.rpTab = "browser"; state.rpOpen = true; document.body.classList.remove("rp-closed"); emit("nav", "rp"); } },
    { label: "Open saved logins & passwords", hint: "Settings", run: () => { state.view = "settings"; state.settingsSection = "vault"; emit("nav"); } },
    { label: "Explore connectors", hint: "Settings", run: () => { state.view = "settings"; state.settingsSection = "connectors"; emit("nav"); } },
    { label: "Connect GitHub", hint: "Settings", run: () => { state.view = "settings"; state.settingsSection = "github"; emit("nav"); } },
    { label: "Start or stop live voice", hint: "Voice", run: () => { (acts["voice-toggle"] as any)?.(); } },
    { label: "Open Settings", hint: "View", run: () => { state.view = "settings"; emit("nav"); } },
    { label: "Open Extensions & Playbooks", hint: "View", run: () => { state.view = "extensions"; emit("nav"); } },
    { label: "Open Schedules", hint: "View", run: () => { state.view = "schedules"; emit("nav"); } },
    ...(["work", "files", "changes", "browser", "context", "outputs"] as const).map((t) => ({ label: `Show ${PANEL_LABEL[t]} panel`, hint: "Panel", run: () => { state.view = "chat"; state.rpTab = t; state.rpOpen = true; document.body.classList.remove("rp-closed"); emit("nav", "rp"); } })),
    ...state.threads.filter((t) => !t.archived).map((t) => ({ label: t.title, hint: "Chat", run: () => void openThread(t.id) })),
    ...state.commands.map((c) => ({ label: `${c.name}${c.args ? " " + c.args : ""}`, hint: c.description, cmd: c.name, run: () => { if (c.args) { state.view = "chat"; ox.big = false; state.draft = c.name + " "; emit("nav", "composer"); document.getElementById("prompt")?.focus(); } else void runInput(c.name); } })),
  ];
  const bg = shell(`<input id="pal-q" placeholder="Search actions, chats, and panels" aria-label="Search" autocomplete="off"><div class="modal-list" id="pal-list"></div>`);
  const input = $<HTMLInputElement>("#pal-q", bg)!, list = $("#pal-list", bg)!;
  let sel = 0, shown: PItem[] = [];
  const paint = () => {
    const qv = input.value.trim();
    shown = items.map((it) => ({ it, s: fuzzy(qv, it.label + " " + it.hint) })).filter((x) => x.s >= 0).sort((a, b) => b.s - a.s).slice(0, 60).map((x) => x.it);
    sel = Math.min(sel, Math.max(0, shown.length - 1));
    list.innerHTML = shown.map((it, i) => `<button class="cmdk-item ${i === sel ? "sel" : ""}" data-i="${i}" ${it.cmd ? `data-command="${esc(it.cmd)}"` : ""}><span class="ell">${esc(it.label)}</span><span class="hint ell" style="max-width:55%">${esc(it.hint)}</span></button>`).join("") || `<div class="menu empty" style="display:block;position:static;border:0">Nothing matches.</div>`;
  };
  const go = (i: number) => { const it = shown[i]; if (it) { closeModal(); it.run(); } };
  input.addEventListener("input", () => { sel = 0; paint(); });
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") { sel = Math.min(sel + 1, shown.length - 1); paint(); e.preventDefault(); }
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
    if (e.key === "Escape") { if (modalOpen()) { closeModal(); e.preventDefault(); } document.getElementById("sb-pop")?.remove(); }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { e.preventDefault(); openPalette(); }
  });
}

export function openNewPreview(): void {
  let kind = "html";
  const bg = shell(`<div class="modal-head"><span>New preview</span><button class="wb-btn" data-x aria-label="Close">${icon("x")}</button></div>
    <div style="padding:14px;display:flex;flex-direction:column;gap:10px">
      <label class="sr" for="np-title">Title</label><input class="field" id="np-title" placeholder="Title, for example Sign-in page" style="height:34px">
      <div class="seg" role="group" aria-label="Preview type" id="np-kind"><button class="on" data-k="html">Web page</button><button data-k="markdown">Document</button><button data-k="image">Image</button><button data-k="url">Local address</button></div>
      <div id="np-body"></div>
      <div class="btn-row" style="justify-content:flex-end"><button class="btn-ghost" data-x>Cancel</button><button class="btn-cta" data-ok>Create preview</button></div></div>`);
  const body = $("#np-body", bg)!;
  let imgData = "";
  let imgLoading = false;
  const paint = () => {
    imgData = "";
    imgLoading = false;
    body.innerHTML = kind === "url"
      ? `<input class="field mono" id="np-in" placeholder="http://localhost:3000" aria-label="Local web address" style="height:34px;width:100%"><div class="rev-note" style="margin-top:6px">Local addresses open right away. You can enable other sites in Settings &gt; Browser.</div>`
      : kind === "image"
        ? `<input type="file" id="np-file" accept="image/*" aria-label="Choose an image" class="field" style="height:auto;padding:6px"><input class="field mono" id="np-in" placeholder="or paste an image address" aria-label="Image address" style="height:34px;width:100%;margin-top:6px">`
        : `<textarea class="field" id="np-in" rows="7" aria-label="${kind === "html" ? "HTML" : "Markdown"}" placeholder="${kind === "html" ? "Paste the page HTML" : "Paste the document text"}" style="font-size:12px"></textarea>`;
    $<HTMLInputElement>("#np-file", bg)?.addEventListener("change", (e) => {
      const f = (e.target as HTMLInputElement).files?.[0]; if (!f) return;
      if (f.size > 8_000_000) { toast("That image is large. Pick one under 8 MB for a preview.", true); return; }
      imgLoading = true;
      const r = new FileReader();
      r.onload = () => { imgData = String(r.result ?? ""); imgLoading = false; };
      r.onerror = () => { imgLoading = false; toast("Could not read that image file.", true); };
      r.readAsDataURL(f);
    });
  };
  paint();
  $("#np-kind", bg)!.addEventListener("click", (e) => { const b = (e.target as HTMLElement).closest<HTMLElement>("[data-k]"); if (!b) return; kind = b.dataset.k!; $("#np-kind", bg)!.querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b)); paint(); });
  bg.querySelectorAll("[data-x]").forEach((b) => b.addEventListener("click", closeModal));
  $("[data-ok]", bg)!.addEventListener("click", async () => {
    const title = $<HTMLInputElement>("#np-title", bg)!.value.trim();
    const val = ($<HTMLInputElement>("#np-in", bg)?.value ?? "").trim();
    if (kind === "url") { if (!val) { toast("Type a local address first.", true); return; } closeModal(); await openUrlPreview(val, title); return; }
    if (kind === "image" && imgLoading) { toast("Still loading the image, please wait a moment."); return; }
    const content = kind === "image" ? (imgData || val) : val;
    if (!title) { toast("Give the preview a title.", true); return; }
    if (!content) { toast("Add some content first.", true); return; }
    try {
      const r = await post<{ artifact: any }>("/api/artifacts", { projectId: state.projectId ?? "", threadId: state.threadId ?? "", title, kind, content });
      closeModal(); await loadArtifacts(); ox.selId = r.artifact.id; ox.tmp = null; emit("outputs", "rp"); toast("Preview created.");
    } catch (e) { toast(e instanceof ApiError && e.status === 0 ? "Previews are saved by the engine, which is not running." : (e as Error).message, true); }
  });
}


