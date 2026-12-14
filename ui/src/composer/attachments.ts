import { chooseAttachments, importAttachments, pasteText, renderAttachments } from "../attachments";
import { esc, icon, $ } from "../dom";
import { state, emit, toast, inProject } from "../state";
import { acts } from "../actions";
import { openThread } from "../data";
import { pickFiles, pickFolder } from "../native";
import { showPanel } from "../panels";
import { openPcScreenInspect } from "../browser-pane";
import { stopMic } from "../mic";
import { draftReload } from "../draft-reload";

export interface AttachmentHost {
  getEl: () => HTMLElement | null;
  getTa: () => HTMLTextAreaElement | null;
  autosize: () => void;
  setDraft: (value: string) => void;
  focusPrompt: () => void;
  updateMenus: () => void;
  updateCommandState: () => void;
  renderComposer: () => void;
  closeMenus: (except?: string) => void;
  closeSuggest: () => void;
}

let host: AttachmentHost = {
  getEl: () => null,
  getTa: () => null,
  autosize: () => {},
  setDraft: () => {},
  focusPrompt: () => {},
  updateMenus: () => {},
  updateCommandState: () => {},
  renderComposer: () => {},
  closeMenus: () => {},
  closeSuggest: () => {},
};

export function bindAttachmentHost(next: AttachmentHost): void {
  host = next;
}

export const draftRoute = () => JSON.stringify([state.projectId, state.threadId, state.worktree]);

export function currentDraft() {
  const ta = host.getTa()!;
  return {
    text: ta.value,
    chips: state.chips,
    start: ta.selectionStart,
    end: ta.selectionEnd,
    direction: ta.selectionDirection,
  };
}

export const savedDrafts = new Map<string, ReturnType<typeof currentDraft>>();
let displayedDraft = "";
let draftEpoch = 0;

export function getDisplayedDraft(): string {
  return displayedDraft;
}

export function setDisplayedDraft(route: string): void {
  displayedDraft = route;
}

export function getDraftEpoch(): number {
  return draftEpoch;
}

export function draftSnapshot() {
  const ta = host.getTa();
  const drafts = new Map(savedDrafts);
  if (ta && (ta.value || state.chips.length)) drafts.set(displayedDraft, currentDraft());
  // Images and transcript snapshots never pass through a reload handoff.
  for (const [route, draft] of drafts) {
    const chips = draft.chips.filter((chip) => chip.kind !== "media");
    if (!chips.length && !draft.text) drafts.delete(route);
    else if (chips.length !== draft.chips.length) drafts.set(route, { ...draft, chips });
  }
  return drafts.size ? { demo: state.demo, active: displayedDraft, drafts } : null;
}

let previousDrafts: Promise<ReturnType<typeof draftSnapshot>> = Promise.resolve(null);

export function initDraftReload(): void {
  previousDrafts = draftReload(draftSnapshot);
}

export async function recoverDrafts(): Promise<void> {
  const previous = await previousDrafts;
  if (!previous) return;
  const ta = host.getTa();
  if (!ta) return;
  if (previous.demo !== state.demo || !state.live) { previous.drafts.clear(); return; }
  for (const [route, draft] of previous.drafts) {
    const [pid, tid] = JSON.parse(route);
    if (pid && !state.projects.some((p) => p.id === pid && !p.archived)) continue;
    if (tid && !state.threads.some((t) => t.id === tid && !t.archived)) continue;
    if (!savedDrafts.has(route)) savedDrafts.set(route, draft);
  }
  previous.drafts.clear();
  // Never replace work typed or selected while the engine was starting.
  if (ta.value || state.chips.length || state.threadId || state.view !== "chat") {
    savedDrafts.delete(displayedDraft);
    return;
  }
  const [project, thread, worktree] = JSON.parse(previous.active);
  if (thread && savedDrafts.has(previous.active) && project === state.projectId &&
      state.threads.some((t) => t.id === thread && inProject(t.projectId) && (t.worktree || "main") === worktree)) {
    await openThread(thread);
  } else if (savedDrafts.has(displayedDraft)) {
    displayedDraft = "";
    host.renderComposer();
  }
}

export function restoreDraft(): void {
  const ta = host.getTa();
  if (!ta) return;
  const route = draftRoute();
  if (displayedDraft === route) return;
  if (displayedDraft && (ta.value || state.chips.length)) {
    savedDrafts.set(displayedDraft, currentDraft());
  }
  if (displayedDraft) stopMic(true);
  host.closeMenus();
  host.closeSuggest();
  const saved = savedDrafts.get(route);
  savedDrafts.delete(route);
  displayedDraft = route;
  draftEpoch++;
  ta.value = saved?.text ?? "";
  if (saved) ta.setSelectionRange(saved.start, saved.end, saved.direction);
  state.chips = saved?.chips ?? [];
  host.updateCommandState();
  host.autosize();
}

export function clearStartedGoal(goal: string): void {
  const ta = host.getTa();
  if (ta && displayedDraft === draftRoute() && ta.value.trim() === goal && !state.chips.length) {
    host.setDraft("");
  }
}

// A plugin only prepares text. Keep a later edit or an in-progress command intact.
export function insertPluginDraft(text: string, replaceCommand?: string): boolean {
  const ta = host.getTa();
  if (!ta || !text?.trim() || displayedDraft !== draftRoute()) {
    toast("Return to the original chat before inserting the plugin draft.", true);
    return false;
  }
  const current = ta.value.trim();
  if ((replaceCommand !== undefined && current && current !== replaceCommand) ||
      (replaceCommand === undefined && (/^[!/]/.test(current) || current === "?"))) {
    toast("Your draft was kept. Finish the existing command before inserting another prompt.", true);
    return false;
  }
  state.view = "chat";
  emit("nav", "composer");
  host.setDraft(current && replaceCommand === undefined ? ta.value + "\n\n" + text : text);
  host.focusPrompt();
  toast("Draft ready. Review it before sending.");
  return true;
}

// Native attachments are references to exact files, not uploads. Browser
// File.name alone cannot distinguish a dropped file from a project namesake.
export function attachFilePaths(paths: unknown[]): void {
  const ta = host.getTa();
  if (!paths.length || !ta) return;
  const fullPath = (p: unknown): p is string =>
    typeof p === "string" && /^(?:\/|[a-z]:[\\/]|\\\\[^\\]+\\)/i.test(p) &&
    !/[\r\n\0]/.test(p) && !/[\\/]$/.test(p);
  if (!paths.every(fullPath)) {
    toast("No files attached. Use + Attach files or @ to choose the exact file.", true);
    return;
  }
  const before = state.chips.length;
  for (const path of paths) {
    const value = "@" + path;
    if (!state.chips.some((c) => c.value === value)) {
      state.chips.push({ kind: "file", label: path.split(/[\\/]/).pop() || path, value });
    }
  }
  const added = state.chips.length - before;
  if (added) host.renderComposer();
  ta.focus();
  toast(added ? "Attached " + added + (added === 1 ? " file." : " files.") : "Already attached.");
}

export function attachFolderPath(rawPath: string): void {
  const ta = host.getTa();
  if (!ta) return;
  if (typeof rawPath !== "string" || !rawPath.trim() || /[\r\n\0]/.test(rawPath)) {
    toast("Could not link folder. Choose a folder from your computer.", true);
    return;
  }
  const trimmed = rawPath.trim();
  const isRoot = /^(?:\/|[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+[\\/]?)$/i.test(trimmed);
  const cleanPath = isRoot ? trimmed : trimmed.replace(/[\\/]+$/, "");
  if (!/^(?:\/|[a-z]:[\\/]|\\\\[^\\]+\\)/i.test(cleanPath)) {
    toast("Could not link folder. Choose an exact folder path.", true);
    return;
  }
  const value = "@" + cleanPath;
  const segments = cleanPath.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean);
  const label = segments.pop() || cleanPath;
  if (state.chips.some((c) => c.value === value)) {
    ta.focus();
    toast("Folder already linked.");
    return;
  }
  state.chips.push({ kind: "folder", label, value });
  host.renderComposer();
  ta.focus();
  toast(`Linked folder ${label}.`);
}

let lastChipsHtml = "";
let lastAttachMenuHtml = "";

export function renderAttachmentSection(root: HTMLElement): void {
  renderAttachments(root.querySelector(".uploads")!);
  const chipsHtml = state.chips.map((c, i) => {
    if (c.kind === "document" || c.kind === "picture") return "";
    const quote = c.kind === "quote";
    const folder = c.kind === "folder";
    const name = quote || folder ? c.label : c.value;
    const tip = quote ? c.text ?? name : folder ? c.value.replace(/^@/, "") : name;
    return `<span class="chip${quote ? " quote" : folder ? " folder" : ""}" data-chip="${esc(c.value)}" title="${esc(tip)}">
      ${icon(quote ? "reply" : folder ? "folder" : "file", 15)}<span class="ell">${esc(name)}</span>
      <button type="button" data-act="rm-chip" data-i="${i}" aria-label="Remove ${esc(name)}">${icon("x", 12)}</button>
    </span>`;
  }).join("");
  if (chipsHtml !== lastChipsHtml) {
    lastChipsHtml = chipsHtml;
    const chipsHost = $("#env-chips", root);
    if (chipsHost) chipsHost.innerHTML = chipsHtml;
  }

  const attachHtml = `<div class="vc-menu-title" aria-hidden="true">Add Context</div>
    <button type="button" class="mi" data-act="import-files">${icon("file", 15)}<span class="nm">Upload Files</span></button>
    <button type="button" class="mi" data-act="attach-files">${icon("link", 15)}<span class="nm">Link Files</span></button>
    <button type="button" class="mi" data-act="attach-folder">${icon("folder", 15)}<span class="nm">Link Folder</span></button>
    <hr class="vc-menu-sep">
    <button type="button" class="mi" data-act="ins" data-ch="@">${icon("code", 15)}<span class="nm">Mentions</span><kbd class="vc-kbd">@</kbd></button>
    <button type="button" class="mi" data-act="ins" data-ch="/">${icon("quick", 15)}<span class="nm">Quick Actions</span><kbd class="vc-kbd">/</kbd></button>
    <hr class="vc-menu-sep">
    <button type="button" class="mi" data-act="attach-browser">${icon("globe", 15)}<span class="nm">Browser Tab</span></button>
    <button type="button" class="mi" data-act="attach-screenshot">${icon("monitor", 15)}<span class="nm">Screenshot</span></button>`;
  if (attachHtml !== lastAttachMenuHtml) {
    lastAttachMenuHtml = attachHtml;
    $("#menu-attach", root)!.innerHTML = attachHtml;
  }
}

export function wireAttachDropAndPaste(ta: HTMLTextAreaElement, box: HTMLElement): void {
  const canAttach = () => !ta.disabled && !ta.readOnly && displayedDraft === draftRoute();
  ta.addEventListener("vc-paste", (e) => {
    if (canAttach() && pasteText((e as CustomEvent<string>).detail)) e.preventDefault();
  });
  ta.addEventListener("paste", (e) => {
    const data = e.clipboardData;
    if (!data || !canAttach()) return;
    if (data.files.length) {
      e.preventDefault();
      const epoch = draftEpoch;
      void importAttachments(Array.from(data.files), () => epoch === draftEpoch && canAttach());
    } else if (pasteText(data.getData("text/plain") || data.getData("text/html"))) {
      e.preventDefault();
    }
  });
  box.addEventListener("dragover", (e) => { e.preventDefault(); box.classList.add("drag"); });
  box.addEventListener("dragleave", () => box.classList.remove("drag"));
  box.addEventListener("drop", (e) => {
    e.preventDefault();
    box.classList.remove("drag");
    const files = Array.from(e.dataTransfer?.files ?? []);
    const epoch = draftEpoch;
    if (files.length) void importAttachments(files, () => epoch === draftEpoch && canAttach());
  });
}

export function initAttachmentActions(): void {
  acts["rm-chip"] = (b) => { state.chips.splice(Number(b.dataset.i), 1); host.renderComposer(); };
  acts["import-files"] = (_b, e) => {
    e.stopPropagation();
    host.closeMenus();
    const epoch = draftEpoch;
    chooseAttachments(() => epoch === draftEpoch && displayedDraft === draftRoute());
  };
  acts["attach-files"] = async (_b, ev) => {
    ev.stopPropagation();
    host.closeMenus();
    const startedIn = draftEpoch;
    const paths = await pickFiles();
    if (draftEpoch === startedIn) attachFilePaths(paths);
  };
  acts["attach-folder"] = async (_b, ev) => {
    ev.stopPropagation();
    host.closeMenus();
    const startedIn = draftEpoch;
    const folder = await pickFolder("Choose folder to link as context");
    if (folder && draftEpoch === startedIn) attachFolderPath(folder);
  };
  acts["attach-browser"] = (_b, ev) => {
    ev.stopPropagation();
    host.closeMenus();
    showPanel("browser");
  };
  acts["attach-screenshot"] = (_b, ev) => {
    ev.stopPropagation();
    host.closeMenus();
    openPcScreenInspect();
  };
  acts["ins"] = (b, ev) => {
    ev.stopPropagation();
    host.closeMenus();
    const ta = host.getTa();
    if (!ta) return;
    ta.value = (ta.value ? ta.value + " " : "") + b.dataset.ch!;
    host.autosize();
    ta.focus();
    ta.setSelectionRange(ta.value.length, ta.value.length);
    host.updateMenus();
  };
}
