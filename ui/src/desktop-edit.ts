import { toast } from "./state";
import { getLang } from "./i18n";

// Capture eligibility before the menu moves focus. Never read the clipboard
// while opening a menu or redirect an edit into a replacement field.
export function editingTarget() {
  const owner = document.activeElement as HTMLElement | null;
  const blocked = owner?.closest("#term-dock, .xterm, iframe, [inert]");
  const field = !blocked && (owner instanceof HTMLTextAreaElement ||
    (owner instanceof HTMLInputElement && /^(text|search|tel|url)$/.test(owner.type))) ? owner : null;
  const start = field?.selectionStart ?? 0;
  const end = field?.selectionEnd ?? 0;
  const direction = field?.selectionDirection ?? "none";
  const value = field?.value;
  const selection = !field && !blocked && window.getSelection();
  const range = selection && !selection.isCollapsed && selection.rangeCount
    ? selection.getRangeAt(0).cloneRange() : null;
  const canWrite = !!field && !field.readOnly && !field.disabled;
  const enabled: Record<string, boolean> = {
    cut: canWrite && end > start,
    copy: field ? end > start : !!range,
    paste: canWrite,
    undo: canWrite && document.queryCommandEnabled("undo"),
    redo: canWrite && document.queryCommandEnabled("redo"),
    selectAll: !!value,
  };
  const current = () => !!field && field.isConnected && !!field.getClientRects().length
    && field.value === value && !field.disabled && !field.closest("[inert]");
  function restore() {
    if (owner?.isConnected && owner.getClientRects().length) owner.focus({ preventScroll: true });
    if (field && current()) field.setSelectionRange(start, end, direction);
    if (range?.commonAncestorContainer.isConnected && selection) {
      selection.removeAllRanges();
      selection.addRange(range);
    }
  }
  async function run(id: string, valid: () => boolean) {
    if (!enabled[id] || !valid()) return;
    if (field && (!current() || document.activeElement !== field || (field.readOnly && !["selectAll", "copy"].includes(id)))) return;
    if (!field && (!range?.commonAncestorContainer.isConnected || id !== "copy")) return;
    if (id === "selectAll") { field?.select(); return; }
    // Use the webview's editing stack for native undo and input events.
    if (document.execCommand(id)) return;
    if (id === "paste" && field && navigator.clipboard?.readText) {
      try {
        const text = await navigator.clipboard.readText();
        if (!valid() || !current() || field.readOnly || document.activeElement !== field
            || field.selectionStart !== start || field.selectionEnd !== end) return;
        if (!text || !field.dispatchEvent(new CustomEvent("vc-paste",{detail:text,cancelable:true})) ||
            document.execCommand("insertText", false, text)) return;
      } catch { /* let the user paste directly instead */ }
    }
    toast(getLang() === "es" ? "Usa el atajo de teclado en el campo original." : "Use the keyboard shortcut in the original field.", true);
  }
  return { enabled, restore, run };
}
