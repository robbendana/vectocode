import { esc, icon, $, fuzzy } from "../dom";
import { get, q } from "../api";
import { acts } from "../actions";
import { state, toast, isThreadRunning } from "../state";
import { forkThread } from "../data";
import type { CommandItem, Thread } from "../types";
import { openShortcuts, confirmBox, closeModal } from "../overlays";
import { translated as tr } from "../i18n";
import { activeModelSetupSummary, latestFlagshipModelsSummary } from "./model-picker";
import { getRunSendMode, type RunSendMode } from "./steer-queue";

export interface SlashHost {
  getEl: () => HTMLElement | null;
  getTa: () => HTMLTextAreaElement | null;
  autosize: () => void;
  updateCommandState: () => void;
  renderComposer: () => void;
  closeMenus: (except?: string) => void;
  submit: (runModeOverride?: RunSendMode) => Promise<void>;
  handleUiAction: (action: any, data?: any) => Promise<void>;
  isKeyboardActivation: (ev?: Event) => boolean;
}

let host: SlashHost = {
  getEl: () => null,
  getTa: () => null,
  autosize: () => {},
  updateCommandState: () => {},
  renderComposer: () => {},
  closeMenus: () => {},
  submit: async () => {},
  handleUiAction: async () => {},
  isKeyboardActivation: (ev?: Event) => !(ev instanceof MouseEvent) || ev.detail === 0,
};

export function bindSlashHost(next: SlashHost): void {
  host = next;
}

let menuSel = 0;
let menuKind: "" | "slash" | "mention" = "";
let mentionTimer: number | undefined;
let mentionItems: { kind: string; label: string; value: string }[] = [];
let mentionRequest = 0;

export function getMenuKind(): "" | "slash" | "mention" {
  return menuKind;
}

export function closeSuggest(): void {
  clearTimeout(mentionTimer);
  mentionRequest++;
  menuKind = "";
  const ta = host.getTa();
  const root = host.getEl();
  ta?.removeAttribute("aria-activedescendant");
  if (root) $("#slash-menu", root)?.classList.remove("open");
}

export function updateSuggestMenus(): void {
  const ta = host.getTa();
  if (!ta) return;
  const v = ta.value;
  host.updateCommandState();
  if (v.startsWith("/") && !/\s/.test(v.slice(0, ta.selectionStart))) {
    renderSlash(v.slice(1).split(/\s/)[0]);
    return;
  }
  const caret = ta.selectionStart;
  const m = /(^|\s)@([\w./:\\-]*)$/.exec(v.slice(0, caret));
  if (m) {
    renderMention(m[2]);
    return;
  }
  closeSuggest();
}

export function slashMatches(qv: string): CommandItem[] {
  const scored = state.commands.filter((c) => qv || c.source === "builtin").map((c) => {
    const names = [c.name, ...c.aliases];
    const s = names.includes("/" + qv.toLowerCase()) ? Infinity : Math.max(...names.map((n) => fuzzy(qv, n.slice(1))), fuzzy(qv, c.description) * 0.3);
    return { c, s };
  }).filter((x) => x.s >= 0);
  if (qv) scored.sort((a, b) => b.s - a.s);
  return scored.map((x) => x.c);
}

export function renderSlash(qv: string): void {
  const root = host.getEl();
  const ta = host.getTa();
  if (!root || !ta) return;
  const items = slashMatches(qv);
  const m = $("#slash-menu", root)!;
  menuKind = "slash";
  menuSel = 0;
  let last = "";
  m.innerHTML = items.map((c, i) => {
    const head = c.category !== last ? `<div class="mh">${esc(c.category)}</div>` : "";
    last = c.category;
    return `${head}<button class="mi ${i === menuSel ? "sel" : ""}" id="vc-command-${i}" role="option" aria-selected="${i === menuSel}" data-act="pick-command" data-command="${esc(c.name)}" data-i="${i}"><span class="nm">${esc(c.name)}</span><span class="ds">${esc(tr(c.description))}</span></button>`;
  }).join("") || '<div class="empty">No quick action matches that.</div>';
  m.classList.add("open");
  if (items.length) ta.setAttribute("aria-activedescendant", "vc-command-0");
  else ta.removeAttribute("aria-activedescendant");
  m.scrollTop = 0;
}

const BUILTIN_HELPER_MENTIONS = [
  { kind: "helper", label: "claude", value: "@claude" },
  { kind: "helper", label: "agy", value: "@agy" },
  { kind: "helper", label: "codex", value: "@codex" },
  { kind: "helper", label: "orchestrator", value: "@orchestrator" },
];

export function renderMention(qv: string): void {
  const root = host.getEl();
  if (!root) return;
  menuKind = "mention";
  clearTimeout(mentionTimer);
  const request = ++mentionRequest;
  mentionItems = [];
  let loading = true;
  const paint = () => {
    const m = $("#slash-menu", root)!;
    const rows = mentionItems.length ? mentionItems : (loading ? [] : BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase())));
    m.innerHTML = rows.map((x, i) => `<button class="mi ${i === menuSel ? "sel" : ""}" data-act="pick-mention" data-i="${i}" data-mention="${esc(x.value)}"><span class="nm">${esc(x.label)}</span><span class="ds">${esc(x.kind)}</span></button>`).join("") || `<div class="empty">${loading ? "Loading project files &amp; helpers..." : "No matching project files. Use + Attach files to browse your PC."}</div>`;
    m.classList.add("open");
  };
  mentionTimer = window.setTimeout(async () => {
    try {
      const r = await get<{ mentions: any[] }>(`/api/mentions${q({ project_id: state.projectId, worktree: state.worktree, q: qv })}`);
      if (request !== mentionRequest) return;
      mentionItems = r.mentions?.length ? r.mentions.slice(0, 30) : BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase()));
    } catch (err) {
      if (request !== mentionRequest) return;
      console.warn("[composer] mentions lookup failed; falling back to built-in helpers:", err);
      mentionItems = BUILTIN_HELPER_MENTIONS.filter((h) => !qv || h.label.includes(qv.toLowerCase()));
    }
    loading = false;
    if (menuKind === "mention") {
      menuSel = 0;
      paint();
    }
  }, qv ? 110 : 0);
  paint();
}

export function pickCommand(c: CommandItem, insertOnly = false): void {
  const ta = host.getTa();
  if (!ta) return;
  const tail = ta.value.replace(/^\/\S*/, "");
  ta.value = c.name + (tail || " ");
  host.autosize();
  closeSuggest();
  host.updateCommandState();
  ta.focus();
  if (!insertOnly && (c.source === "builtin" || c.source === "guided") && !c.args && !tail.trim()) {
    void host.submit();
  }
}

export function pickMention(i: number): void {
  const ta = host.getTa();
  const m = mentionItems[i];
  if (!m || !ta) return;
  const caret = ta.selectionStart;
  const before = ta.value.slice(0, caret).replace(/@([\w./:\\-]*)$/, "");
  ta.value = before + ta.value.slice(caret);
  if (!state.chips.some((c) => c.value === m.value)) state.chips.push({ kind: m.kind, label: m.label, value: m.value });
  closeSuggest();
  host.renderComposer();
  host.autosize();
  ta.focus();
}

export function onComposerKey(e: KeyboardEvent): void {
  if (e.isComposing) return;
  const root = host.getEl();
  const ta = host.getTa();
  if (!root || !ta) return;
  if (menuKind) {
    const items = root.querySelectorAll<HTMLElement>("#slash-menu .mi");
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      menuSel = (menuSel + (e.key === "ArrowDown" ? 1 : -1) + items.length) % Math.max(1, items.length);
      items.forEach((n, i) => {
        n.classList.toggle("sel", i === menuSel);
        if (menuKind === "slash") n.setAttribute("aria-selected", String(i === menuSel));
      });
      if (menuKind === "slash" && items.length) ta.setAttribute("aria-activedescendant", items[menuSel].id);
      items[menuSel]?.scrollIntoView({ block: "nearest" });
      return;
    }
    if (e.key === "Escape") { closeSuggest(); e.preventDefault(); return; }
    if ((e.key === "Enter" || e.key === "Tab") && !e.shiftKey && !e.altKey && items.length) {
      if (menuKind === "slash") {
        const token = ta.value.split(/\s/)[0].toLowerCase();
        const c = state.commands.find((item) => item.name === items[menuSel]?.dataset.command);
        // Enter on a fully typed name is authoritative. A fuzzy suggestion
        // must never dispatch a different action for an old or unknown name.
        if (c && (e.key === "Tab" || menuSel > 0 || token === "/" || (c.name !== token && c.name.startsWith(token)))) {
          e.preventDefault();
          pickCommand(c, e.key === "Tab" || token === "/");
          return;
        }
        closeSuggest();
      } else {
        e.preventDefault();
        pickMention(menuSel);
        return;
      }
    }
  }
  if (e.key === "Tab") { closeSuggest(); return; }
  if (e.key === "?" && ta.value === "") { e.preventDefault(); openShortcuts(); return; }
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    const pref = getRunSendMode();
    const altMode: RunSendMode | undefined = e.altKey && isThreadRunning()
      ? (pref === "steer" ? "queue" : "steer")
      : undefined;
    void host.submit(altMode);
  }
  if (e.key === "Backspace" && ta.value === "" && state.chips.length) {
    state.chips.pop();
    host.renderComposer();
  }
}

export function canon(name: string): string {
  const raw = name.toLowerCase();
  const item = state.commands.find((c) => c.name === raw) ?? state.commands.find((c) => c.aliases.includes(raw));
  return item?.name ?? raw;
}

export function localFallback(command: string, args: string): boolean {
  if (args) return false;
  if (command === "?") { openShortcuts(); return true; }
  if (command === "/settings" || command === "/hooks" || command === "/voice") {
    const section = command === "/settings" ? "general" : command.slice(1);
    void host.handleUiAction({ type: "open_view", view: "settings", section });
    toast("Disconnected. Settings may be out of date.", true);
    return true;
  }
  return false;
}

export function formatGuidedMarker(command: string, label: string, prompt: string): string {
  const rawCmd = command.trim();
  const cmd = rawCmd ? (rawCmd.startsWith("/") ? rawCmd : `/${rawCmd}`) : "/guide";
  const cleanLabel = label.replace(/[\r\n|\]]+/g, " ").trim() || cmd.slice(1);
  return `[guided:${cmd}|${cleanLabel}]\n${prompt.trim()}`;
}

export function buildChatCreatePrompt(kind: string, subject?: string, customPrompt?: string, _mode?: string): string {
  if (customPrompt && customPrompt.trim()) return customPrompt.trim();
  const k = kind.trim().toLowerCase();
  const s = (subject || "").trim();
  if (k === "fleet") {
    const ctx = activeModelSetupSummary();
    const flagships = latestFlagshipModelsSummary();
    return [
      "Start a friendly, conversational VectoFleet setup interview in plain everyday English (no code jargon, no multi-question forms).",
      "",
      "Current workspace context:",
      `- Project folder: ${ctx.projectLine}`,
      `- Active Model Picker setup: ${ctx.setupLine}`,
      "- Connected latest flagship models:",
      flagships,
      "",
      "Interview instructions:",
      "- Greet me warmly in 1-2 short sentences and ask ONE simple question at a time.",
      '- Start with this opening question: "What\'s the goal we\'re tackling, and would you like me to pick the best team for you or choose specific models & roles together?"',
      "- If no project folder is selected yet, gently ask which project folder we should use once we know the goal.",
      "- Only recommend from the connected latest flagship models listed above (never suggest older/deprecated models).",
      "- Keep iterating naturally one question at a time until I am happy with the team plan and ready to launch VectoFleet (using /fleet <goal> or the Work panel preview).",
    ].join("\n");
  }
  if (k === "mcp") {
    return s
      ? `Help me connect the ${s} MCP server in VectoCode. Guide me through the safest sign-in or keychain setup (no plaintext keys in files) and verify the tools work.`
      : "Help me connect or create an MCP server in VectoCode. Ask me which tool or service I want to connect, set up secure authentication, and verify it works.";
  }
  if (k === "plugin") {
    return s
      ? `Help me set up or customize the ${s} plugin for this workspace. Ask what I want it to do, then build and install it step by step.`
      : "Help me create a new VectoCode plugin. Ask me what workflow I want to automate, then scaffold the plugin manifest, commands, and skills step by step.";
  }
  if (k === "skill") {
    return s
      ? `Help me create or refine the ${s} skill for this workspace. Ask what steps and rules it should follow, then save the SKILL.md cleanly.`
      : "Help me create a reusable skill for VectoCode. Ask what recurring task it should guide, then write and save the SKILL.md cleanly.";
  }
  if (k === "agent") {
    return s
      ? `Help me configure the ${s} custom agent preset. Ask about its role, preferred model, rules, and tools, then save it to my workspace.`
      : "Help me create a new custom agent in VectoCode. Ask what role it should own, which model and rules fit best, and save it so I can use it anytime.";
  }
  if (k === "schedule") {
    return s
      ? `Help me set up a recurring schedule for ${s}. Ask how often it should run, which project folder to use, and what summary to deliver.`
      : "Help me set up a recurring schedule in plain English. Ask me what task should run, how often, and which project folder to use, then create it for me.";
  }
  return s
    ? `Help me set up ${s} in VectoCode step by step.`
    : "Help me set up a new workflow in VectoCode step by step.";
}

export function chooseForkDestination(target: Thread | null, fromMessageId?: string, viaKeyboard = true): Promise<"same" | "worktree" | null> {
  const overlayHost = document.getElementById("overlay-host");
  if (!overlayHost) {
    return confirmBox(
      fromMessageId ? "Fork conversation from here?" : "Fork conversation?",
      "Create a new Git worktree for this fork, or cancel to stay in the current thread.",
      "Fork in new worktree"
    ).then((ok) => (ok ? "worktree" : null));
  }
  closeModal();
  return new Promise((resolve) => {
    const prevFocus = document.activeElement as HTMLElement | null;
    const branch = target?.worktree || state.worktree || "main";
    const bg = document.createElement("div");
    bg.className = "overlay-bg vc-overlay-enter";
    bg.innerHTML = `<div class="modal vc-modal-enter vc-fork-modal" role="dialog" aria-modal="true" aria-labelledby="vc-fork-title" tabindex="-1">
      <div class="modal-head"><span id="vc-fork-title">${fromMessageId ? "Fork conversation from here" : "Fork conversation"}</span><button type="button" class="wb-btn" data-fork-choice="cancel" aria-label="Close">${icon("x")}</button></div>
      <div class="vc-fork-body">
        <p class="vc-fork-desc">Keep the original conversation untouched and continue exploring in a new thread.</p>
        <div class="vc-fork-opts">
          <button type="button" class="vc-fork-opt" data-fork-choice="same">
            ${icon("folder", 16)}
            <span class="vc-fork-opt-copy">
              <span class="vc-fork-opt-title">Fork in same folder</span>
              <span class="vc-fork-opt-sub">Stay on <span class="vc-mono">${esc(branch)}</span>. Instant branch in this workspace.</span>
            </span>
            ${icon("chevr", 14, "vc-fork-chev")}
          </button>
          <button type="button" class="vc-fork-opt" data-fork-choice="worktree">
            ${icon("branch", 16)}
            <span class="vc-fork-opt-copy">
              <span class="vc-fork-opt-title">Fork in a new Git worktree</span>
              <span class="vc-fork-opt-sub">Isolate file changes in a fresh worktree so edits never collide.</span>
            </span>
            ${icon("chevr", 14, "vc-fork-chev")}
          </button>
        </div>
        <div class="vc-fork-foot"><button type="button" class="btn-ghost" data-fork-choice="cancel">Cancel</button></div>
      </div>
    </div>`;
    let settled = false;
    const finish = (choice: "same" | "worktree" | null) => {
      if (settled) return;
      settled = true;
      bg.remove();
      if (!choice && prevFocus?.isConnected && prevFocus.getClientRects().length) {
        prevFocus.focus({ preventScroll: true });
      }
      resolve(choice);
    };
    bg.addEventListener("mousedown", (e) => {
      if (e.target === bg) { e.preventDefault(); finish(null); }
    });
    bg.addEventListener("click", (e) => {
      const btn = (e.target as HTMLElement).closest<HTMLElement>("[data-fork-choice]");
      if (!btn) return;
      const val = btn.dataset.forkChoice;
      finish(val === "same" || val === "worktree" ? val : null);
    });
    bg.addEventListener("keydown", (e) => {
      if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); finish(null); return; }
      if (e.key === "Tab") {
        const focusable = Array.from(bg.querySelectorAll<HTMLElement>("button:not(:disabled)"))
          .filter((node) => node.getClientRects().length);
        const first = focusable[0], last = focusable.at(-1);
        if ((e.shiftKey && document.activeElement === first) || (!e.shiftKey && document.activeElement === last)) {
          e.preventDefault();
          (e.shiftKey ? last : first)?.focus();
        }
      }
    });
    overlayHost.appendChild(bg);
    if (viaKeyboard) bg.querySelector<HTMLButtonElement>('[data-fork-choice="same"]')?.focus({ preventScroll: true });
    else bg.querySelector<HTMLElement>(".vc-fork-modal")?.focus({ preventScroll: true });
  });
}

export async function runForkFlow(threadId?: string | null, fromMessageId?: string, viaKeyboard = true): Promise<void> {
  const tid = (threadId || state.threadId || "").trim();
  if (!tid) {
    toast("Open a conversation before forking.", true);
    return;
  }
  const target = state.threads.find((t) => t.id === tid) ?? null;
  const rawPid = target ? target.projectId : state.projectId;
  const pid = rawPid && rawPid !== "default" ? rawPid : null;
  const hasRealProject = !!pid && state.projects.some((p) => p.id === pid && !p.archived);
  let newWorktree = false;
  if (hasRealProject) {
    const choice = await chooseForkDestination(target, fromMessageId, viaKeyboard);
    if (!choice) return;
    newWorktree = choice === "worktree";
  }
  await forkThread(tid, {
    ...(fromMessageId ? { fromMessageId } : {}),
    ...(newWorktree ? { newWorktree: true } : {}),
  });
}

export function initSlashCommandActions(): void {
  acts["pick-command"] = (b) => { const c = state.commands.find((x) => x.name === b.dataset.command); if (c) pickCommand(c); };
  acts["pick-mention"] = (b) => pickMention(Number(b.dataset.i));
  acts["fork-thread"] = (b, ev) => {
    ev?.stopPropagation();
    host.closeMenus();
    void runForkFlow(b.dataset.id || state.threadId, undefined, host.isKeyboardActivation(ev));
  };
  acts["fork-from-message"] = (b, ev) => {
    ev?.stopPropagation();
    host.closeMenus();
    const mid = b.dataset.id || b.dataset.messageId || "";
    if (!mid) return;
    void runForkFlow(b.dataset.threadId || state.threadId, mid, host.isKeyboardActivation(ev));
  };
}
