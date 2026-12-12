import { get, put, q, ApiError } from "./api";
import { PARITY_SETTINGS, type SettingDef } from "./generated/parity";
import { state, emit, toast } from "./state";
import { lsGet, lsSet } from "./dom";
import { applyKeepAwake, loadCaps } from "./native";
import type { Scope } from "./types";

type Flat = Record<string, unknown>;
interface Layers { global: any; project: any; local: any }

export const sdata: { effective: any; layers: Layers; provenance: Record<string, string>; fromServer: boolean } = {
  effective: {}, layers: { global: {}, project: {}, local: {} }, provenance: {}, fromServer: false,
};

export function readKey(obj: any, key: string): unknown {
  if (!obj || typeof obj !== "object") return undefined;
  if (Object.prototype.hasOwnProperty.call(obj, key)) return obj[key];
  let cur = obj;
  for (const part of key.split(".")) {
    if (cur && typeof cur === "object" && part in cur) cur = cur[part]; else return undefined;
  }
  return cur;
}

const localKey = (scope: Scope) => `vc.layer.${scope}.${scope === "global" ? "-" : state.projectId ?? "-"}`;
const localLayer = (scope: Scope): Flat => lsGet<Flat>(localKey(scope), {});

export const scopeAllowed = (def: SettingDef, scope: Scope) => def.scopes.includes(scope);
export const needsProject = (scope: Scope) => scope !== "global";
export function scopeLabel(scope: Scope): string {
  return scope === "global" ? "All projects" : scope === "project" ? "This project" : "Just on this PC";
}

function mergeLayers(def: SettingDef, layers: Layers): { value: unknown; from: string } {
  const order: Scope[] = ["global", "project", "local"];
  const vals = order.map((s) => ({ s, v: readKey(layers[s], def.key) })).filter((x) => x.v !== undefined && x.v !== null);
  if (def.mergeStrategy === "concat_dedup" && (def.type === "string_array" || def.type === "hook_array")) {
    const all: unknown[] = [...(def.default as unknown[] ?? [])];
    for (const x of vals) if (Array.isArray(x.v)) all.push(...x.v);
    const seen = new Set<string>(); const out: unknown[] = [];
    for (const it of all) { const k = JSON.stringify(it); if (!seen.has(k)) { seen.add(k); out.push(it); } }
    return { value: out, from: vals.length ? vals[vals.length - 1].s : "default" };
  }
  if (def.type === "key_value_map") {
    const out: Record<string, unknown> = {};
    for (const x of vals) Object.assign(out, x.v as object);
    return { value: out, from: vals.length ? vals[vals.length - 1].s : "default" };
  }
  if (vals.length) { const last = vals[vals.length - 1]; return { value: last.v, from: last.s }; }
  return { value: def.default, from: "default" };
}

export function effectiveOf(def: SettingDef): { value: unknown; from: string } {
  const local = mergeLayers(def, sdata.layers);
  if (sdata.fromServer) {
    const sv = readKey(sdata.effective, def.key);
    const prov = sdata.provenance[def.key];
    return { value: sv === undefined ? local.value : sv, from: prov ?? local.from };
  }
  return local;
}
export function layerValue(def: SettingDef, scope: Scope): unknown {
  return readKey(sdata.layers[scope], def.key);
}
export function effectiveByKey(key: string): unknown {
  const d = PARITY_SETTINGS.find((s) => s.key === key);
  return d ? effectiveOf(d).value : undefined;
}

export async function loadSettings(): Promise<void> {
  try {
    const r = await get<any>(`/api/settings${q({ project_id: state.projectId })}`);
    sdata.effective = r.effective ?? {};
    sdata.layers = { global: r.layers?.global ?? {}, project: r.layers?.project ?? {}, local: r.layers?.local ?? {} };
    sdata.provenance = r.provenance ?? {};
    sdata.fromServer = true;
  } catch {
    sdata.layers = { global: localLayer("global"), project: localLayer("project"), local: localLayer("local") };
    sdata.effective = {}; sdata.provenance = {}; sdata.fromServer = false;
  }
  emit("settings");
}

function setFlat(layer: Flat, key: string, value: unknown) {
  if (value === null) delete layer[key]; else layer[key] = value;
}

export async function saveSetting(scope: Scope, key: string, value: unknown): Promise<boolean> {
  return saveSettingsBatch(scope, { [key]: value });
}

export async function resetSetting(scope: Scope, key: string): Promise<boolean> {
  if (scope === "global") return false;
  return saveSettingsBatch(scope, { [key]: null }, "Reset to All projects default");
}

export async function saveSettingsBatch(
  scope: Scope,
  values: Record<string, unknown>,
  customToast?: string,
): Promise<boolean> {
  const keys = Object.keys(values);
  if (!keys.length) return false;
  for (const key of keys) {
    if (!PARITY_SETTINGS.some((s) => s.key === key)) return false;
  }
  if (needsProject(scope) && !state.projectId) {
    toast("Open a project folder first to customize settings for a single project.", true);
    return false;
  }
  const prior = JSON.parse(JSON.stringify(sdata.layers[scope] ?? {}));
  try {
    const r = await put<any>(`/api/settings/${scope}`, { projectId: state.projectId, values });
    if (r && r.effective) {
      sdata.effective = r.effective;
      sdata.layers = { global: r.layers?.global ?? sdata.layers.global, project: r.layers?.project ?? sdata.layers.project, local: r.layers?.local ?? sdata.layers.local };
      sdata.provenance = r.provenance ?? {};
      sdata.fromServer = true;
    } else {
      // engine acknowledged without returning the merged view (demo): keep a local copy so the screen stays honest
      const flat = { ...localLayer(scope) };
      const lay = { ...(sdata.layers[scope] ?? {}) } as Flat;
      for (const [key, value] of Object.entries(values)) {
        setFlat(flat, key, value);
        setFlat(lay, key, value);
      }
      lsSet(localKey(scope), flat);
      sdata.layers[scope] = lay;
      sdata.fromServer = false;
    }
    for (const key of keys) mirrorToShell(key);
    emit("settings");
    toast(customToast ?? `Saved to ${scopeLabel(scope)}`);
    return true;
  } catch (e) {
    if (e instanceof ApiError && e.status === 0) {
      const flat = { ...localLayer(scope) };
      const lay = { ...(sdata.layers[scope] ?? {}) } as Flat;
      for (const [key, value] of Object.entries(values)) {
        setFlat(flat, key, value);
        setFlat(lay, key, value);
      }
      lsSet(localKey(scope), flat);
      sdata.layers[scope] = lay;
      sdata.fromServer = false;
      for (const key of keys) mirrorToShell(key);
      emit("settings");
      toast(`Saved on this PC (${scopeLabel(scope)}). It will sync when the engine is running.`, true);
      return true;
    }
    sdata.layers[scope] = prior;
    emit("settings");
    toast(e instanceof Error ? e.message : "Could not save that setting.", true);
    return false;
  }
}

// a few settings change the shell itself right away
function mirrorToShell(key: string): void {
  if (key === "workspaceDensity") applyDensity();
  if (key === "keepAwake") void applyKeepAwake(effectiveByKey("keepAwake") === true).then(() => void loadCaps());
  if (key === "shieldMode" || key === "model" || key === "effort") {
    const v = effectiveByKey(key) as string;
    if (key === "shieldMode" && v) state.shield = v as any;
    if (key === "model" && v) state.model = v;
    if (key === "effort" && v) state.effort = v;
    emit("composer");
  }
}
export function applyDensity(): void {
  const d = effectiveByKey("workspaceDensity");
  document.body.classList.toggle("focus-density", d === "focus");
}

