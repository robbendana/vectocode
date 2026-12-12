import { toast } from "./state";

// Neutral window-focus protection: the click that brings the window back to the front must never
// approve, reject or send anything. Buttons that decide something call focusGuard() first.
let focusedAt = 0;
window.addEventListener("blur", () => { focusedAt = Number.MAX_SAFE_INTEGER; });
window.addEventListener("focus", () => { focusedAt = Date.now(); });

export function focusGuard(): boolean {
  if (Date.now() - focusedAt < 700) { toast("Click again to confirm. That click only brought the window forward."); return true; }
  return false;
}
