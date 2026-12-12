import { get, post } from "./api";
import { state, emit, toast } from "./state";

export interface Caps { mode: "desktop" | "server"; nativeDialog: boolean; traySupported: boolean; keepAwakeActive: boolean; version: string }
export const native: { caps: Caps | null } = { caps: null };

export const inTauri = (): boolean => typeof (window as any).__TAURI_INTERNALS__ !== "undefined";

export async function loadCaps(): Promise<void> {
  try { native.caps = await get<Caps>("/api/desktop/capabilities"); } catch { native.caps = null; }
  emit("native");
}
export const isDesktop = (): boolean => inTauri() || native.caps?.mode === "desktop";
export const canBrowse = (): boolean => inTauri() || !!native.caps?.nativeDialog;

// Opens the operating system's own folder picker. The desktop app asks its window; the web build asks the local engine.
export async function pickFolder(): Promise<string | null> {
  if (inTauri()) {
    try {
      const res = await (window as any).__TAURI_INTERNALS__.invoke("pick_project_folder", { title: "Choose project folder" });
      if (typeof res === "string" && res) return res;
      if (res && typeof res === "object" && "canceled" in res) {
        return res.canceled ? null : (typeof res.path === "string" && res.path ? res.path : null);
      }
      if (res === null) return null;
    } catch { /* fall through to the engine */ }
  }
  try {
    const r = await post<{ canceled: boolean; path: string | null }>("/api/system/pick-folder", { title: "Choose project folder" });
    return r.canceled ? null : r.path;
  } catch (e) { toast((e as Error).message || "The folder picker is not available here. Type the path instead.", true); return null; }
}

export async function pickFiles(): Promise<string[]> {
  try {
    const r = await post<{ canceled: boolean; paths?: string[] }>("/api/system/pick-files", { title: "Attach files or images" });
    if (r?.canceled) return [];
    if (Array.isArray(r?.paths)) return r.paths;
  } catch {
    // A browser picker exposes only a name. An @name reference could then
    // silently select a different file in the active project.
  }
  toast("The file picker is unavailable. Retry or use @ to choose a project file.", true);
  return [];
}

export async function openExternalUrl(url: string): Promise<boolean> {
  if (!/^https?:\/\//i.test(url)) return false;
  try {
    await post("/api/system/open-external", { url });
    return true;
  } catch {
    window.open(url, "_blank", "noopener,noreferrer");
    return true;
  }
}

export async function applyKeepAwake(enabled: boolean): Promise<void> {
  try {
    const r = await post<{ enabled: boolean; applied: boolean }>("/api/desktop/keep-awake", { enabled });
    if (native.caps) native.caps.keepAwakeActive = r.enabled && r.applied;
    emit("native");
  } catch { /* the setting itself is still saved */ }
  void state;
}

