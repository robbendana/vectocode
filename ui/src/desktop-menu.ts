import { acts } from "./actions";
import { $, $$, icon, esc } from "./dom";
import { getLang } from "./i18n";
import { inTauri, native } from "./native";
import { showPanel } from "./panels";
import { canCreate } from "./summary";
import { activeProject, missingWorktree, on, state, toast } from "./state";
import { openDesktopInfo } from "./overlays";
import { editingTarget } from "./desktop-edit";
import groups from "./desktop-menu.json";
import "./desktop-menu.css";

type Group = keyof typeof groups;
const names = Object.keys(groups) as Group[];
const commands = new Set(names.flatMap(g => groups[g].items.flatMap(row => row ? [row[0]] : [])));
const say = (en: string, es: string) => getLang() === "es" ? es : en;
const title = (g: Group) => say(groups[g].label, groups[g].es);
const label = () => say("Application menu", "Menú de la aplicación");
const blocked = () => !!$("dialog[open], .overlay-bg, #settings-layer:not([hidden]), [aria-modal=true]:not([hidden])");
const scope = () => JSON.stringify([state.projectId, state.threadId, state.worktree, state.view]);
const capture = () => ({ scope: scope(), edit: editingTarget() });
type Target = ReturnType<typeof capture>;

function enabled(id: string, target: Target): boolean {
  if (!commands.has(id) || target.scope !== scope() || blocked()) return false;
  if (Object.hasOwn(target.edit.enabled, id)) return target.edit.enabled[id];
  switch (id) {
    case "board-new": case "open-outputs": return !!canCreate();
    case "attach-files": return !!$("#prompt") && !missingWorktree();
    case "workspace-summary": return !!$(".thread-summary");
    case "toggle-rp": case "toggle-rp-expand": return state.view === "chat";
    case "files": case "changes": case "term-toggle": return !!activeProject() && !missingWorktree();
    default: return true;
  }
}

function execute(id: string, target: Target, event: Event) {
  if (!enabled(id, target)) return;
  if (Object.hasOwn(target.edit.enabled, id)) return target.edit.run(id, () => target.scope === scope() && !blocked());
  const action = (key: string, button: HTMLElement = document.body) => acts[key](button, event);
  switch (id) {
    case "work": case "files": case "changes": case "browser": case "context": return showPanel(id);
    case "workspace-summary":
      if (state.rpExpanded) action("toggle-rp-expand");
      return $(".thread-summary")?.click();
    case "term-toggle":
      if (state.view !== "chat") showPanel("work");
      else if (!state.rpOpen) action("toggle-rp");
      return action(id);
    case "settings": {
      const item = document.createElement("button");
      item.dataset.view = "settings";
      return action("nav", item);
    }
    case "guide": case "about": return openDesktopInfo(id, native.caps?.version);
    case "quit":
      return (window as any).__TAURI_INTERNALS__.invoke("request_desktop_quit")
        .catch(() => toast(say("Quit failed. Use the tray menu.", "No se pudo salir. Usa el menú de la bandeja."), true));
    case "new-chat": case "attach-files":
      if (state.rpExpanded) action("toggle-rp-expand");
      return action(id);
    default: return action(id);
  }
}

export function initDesktopMenu() {
  // A browser connected to the desktop engine still owns its own shortcuts.
  if (!inTauri() || window.top !== window) return;
  if (navigator.platform.startsWith("Mac")) {
    window.addEventListener("vc-desktop-command", e => {
      const id = (e as CustomEvent).detail;
      if (commands.has(id) && id !== "quit") void execute(id, capture(), e);
    });
    return;
  }

  const button = document.createElement("button");
  button.id = "desktop-menu-button";
  button.className = "wb-btn";
  button.innerHTML = icon("menu", 17);
  button.setAttribute("aria-haspopup", "menu");
  button.setAttribute("aria-expanded", "false");
  button.setAttribute("aria-keyshortcuts", "F10");
  const popup = document.createElement("div");
  popup.id = "desktop-menu";
  popup.setAttribute("role", "menu");
  popup.translate = false;
  popup.hidden = true;
  document.body.append(popup);
  button.setAttribute("aria-controls", popup.id);
  let target: Target | undefined;
  let group: Group | undefined;
  const rows = () => $$<HTMLButtonElement>("button", popup);
  function close(restore = false) {
    if (!target) return;
    const saved = target;
    target = undefined;
    popup.hidden = true;
    popup.replaceChildren();
    button.setAttribute("aria-expanded", "false");
    if (restore && saved.scope === scope() && !blocked()) {
      saved.edit.restore();
      if (document.activeElement === document.body) button.focus({preventScroll: true});
    }
  }
  function place() {
    if (!target) return;
    const rect = button.getBoundingClientRect();
    if (!rect.width || target.scope !== scope()) return close();
    const top = Math.round(rect.bottom + 5);
    popup.style.maxHeight = (innerHeight - top - 8) + "px";
    popup.style.top = top + "px";
    popup.style.left = Math.max(8, Math.min(rect.left, innerWidth - popup.offsetWidth - 8)) + "px";
  }
  function mount() {
    const anchor = !state.rpExpanded && innerWidth > 860 && $(".chat-history") || $(".winbar")!;
    if (button.parentElement !== anchor) { close(); anchor.append(button); }
    button.title = label() + " (F10)";
    button.setAttribute("aria-label", label());
    place();
  }
  function show(next?: Group, index = next ? 1 : 0) {
    if (blocked()) return;
    target ??= capture();
    group = next;
    popup.dataset.group = next ?? "";
    popup.setAttribute("aria-label", next ? title(next) : label());
    button.setAttribute("aria-expanded", "true");
    const divider = '<hr role="separator">';
    const checked: Record<string,boolean> = {
      "toggle-sb": state.sbOpen && !state.rpExpanded, "toggle-rp": state.rpOpen,
      "term-toggle": state.termOpen && state.rpOpen,
    };
    popup.innerHTML = !next ? names.map(g =>
      `<button role="menuitem" tabindex="-1" data-group="${g}" aria-haspopup="menu">${title(g)}<span class="shortcut">${icon("chevr",14)}</span></button>`
    ).join("") :
      `<button role="menuitem" tabindex="-1" data-group="" aria-label="${say("Back to application menu", "Volver al menú de la aplicación")}">${icon("back",14)}${title(next)}</button>` + divider +
      groups[next].items.map(row => {
        if (!row) return divider;
        const [id,en,es,symbol,key] = row;
        const restoring = id === "toggle-rp-expand" && state.rpExpanded;
        const mark = checked[id] ? "check" : restoring ? "collapse" : symbol;
        const role = Object.hasOwn(checked,id) ? `role="menuitemcheckbox" aria-checked="${checked[id]}"` : 'role="menuitem"';
        return `<button ${role} tabindex="-1" data-command="${id}" aria-disabled="${!enabled(id,target!)}">
          <span class="symbol">${mark ? icon(mark,16) : ""}</span>${restoring ? say("Show chat","Mostrar chat") : esc(say(en,es))}
          ${key ? `<span aria-hidden="true" class="shortcut">${key}</span>` : ""}</button>`;
      }).join("");
    popup.hidden = false;
    popup.scrollTop = 0;
    place();
    rows().at(index)?.focus();
  }
  function back() { if (group) show(undefined,names.indexOf(group)); else close(true); }
  button.addEventListener("pointerdown", e => e.preventDefault());
  button.addEventListener("click", () => target ? close(true) : show());
  popup.addEventListener("click", e => {
    const item = (e.target as Element).closest("button");
    if (!item || !target || item.ariaDisabled === "true") return;
    if (item.dataset.group !== undefined) return item.dataset.group ? show(item.dataset.group as Group) : back();
    const saved = target;
    close(true);
    void execute(item.dataset.command!, saved, e);
  });
  const outside = (e: Event) => {
    const node = e.target as Node;
    if (!button.contains(node) && !popup.contains(node)) close();
  };
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("focusin", outside);
  window.addEventListener("blur", () => close());
  window.addEventListener("resize", mount);
  window.addEventListener("keydown", e => {
    if (e.defaultPrevented || e.isComposing || e.getModifierState("AltGraph") || blocked()) return;
    if ((e.target as Element)?.closest?.("#term-dock, iframe, .xterm, [data-testid=browser-screen]")) return;
    if (e.ctrlKey || e.metaKey) { close(true); return; }
    const swallow = () => { e.preventDefault(); e.stopPropagation(); };
    if (!e.shiftKey && !e.altKey && e.key === "F10") {
      swallow();
      return target ? close(true) : show();
    }
    if (e.altKey) {
      const g = names[(getLang() === "es" ? "aevy" : "fevh").indexOf(e.key.toLowerCase())];
      if (g && !e.shiftKey) { swallow(); show(g); }
      return;
    }
    if (!target) {
      if (e.target === button && ["ArrowDown","ArrowUp"].includes(e.key)) {
        swallow(); show(undefined, e.key === "ArrowUp" ? -1 : 0);
      }
      return;
    }
    const all = rows();
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    switch (e.key) {
      case "Tab": return close(true);
      case "Escape": case "ArrowLeft": swallow(); return back();
      case "ArrowRight":
        swallow();
        return group ? show(names[(names.indexOf(group)+1)%names.length]) : all[i]?.click();
      case "Home": swallow(); return all[0]?.focus();
      case "End": swallow(); return all.at(-1)?.focus();
      case "ArrowUp": case "ArrowDown":
        swallow(); return all[(i + (e.key === "ArrowUp" ? -1 : 1) + all.length) % all.length]?.focus();
      default:
        if (/^[a-z]$/i.test(e.key)) {
          swallow();
          [...all.slice(i+1),...all.slice(0,i+1)].find(b => b.textContent?.trim().toLowerCase().startsWith(e.key.toLowerCase()))?.focus();
        }
    }
  }, true);
  on("nav", () => { close(); mount(); });
  on("rp", mount);
  on("lang", mount);
  // Boot, rename and the full-size artifact view can rebuild the header
  // without navigation. Watch only the center's immediate children.
  const center = $("#center")!;
  new MutationObserver(mount).observe(center, { childList: true });
  new ResizeObserver(place).observe(center);
  mount();
}
