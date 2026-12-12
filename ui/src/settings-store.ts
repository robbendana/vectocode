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

const localKey = (scope: Scope) => `vc.demo.layer.${scope}.${scope === "global" ? "-" : state.projectId ?? "-"}`;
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

let requestVersion = 0;
let loadedProject: string | null | undefined;
let pendingWrite = Promise.resolve();
export const settingsReady = () => loadedProject === state.projectId && (sdata.fromServer || state.demo);

function applySettings(r: any) {
  sdata.effective = r.effective;
  sdata.layers = { global: r.layers.global ?? {}, project: r.layers.project ?? {}, local: r.layers.local ?? {} };
  sdata.provenance = r.provenance ?? {};
  sdata.fromServer = true;
  loadedProject = state.projectId;
}

export async function loadSettings(): Promise<void> {
  const projectId = state.projectId;
  const version = ++requestVersion;
  if (loadedProject !== projectId) {
    loadedProject = undefined;
    sdata.layers = { global: {}, project: {}, local: {} };
    sdata.effective = {}; sdata.provenance = {}; sdata.fromServer = false;
    emit("settings");
  }
  await pendingWrite;
  if (version !== requestVersion || projectId !== state.projectId) return;
  if (state.demo) {
    sdata.layers = { global: localLayer("global"), project: localLayer("project"), local: localLayer("local") };
    loadedProject = projectId;
  } else {
    try {
      const r = await get<any>(`/api/settings${q({ project_id: projectId })}`);
      if (version !== requestVersion || projectId !== state.projectId) return;
      if (!r?.effective || !r.layers || (r.projectId ?? null) !== projectId) throw new Error("Unexpected settings response.");
      applySettings(r);
    } catch {
      if (version !== requestVersion || projectId !== state.projectId) return;
      loadedProject = undefined;
    }
  }
  emit("settings");
}

export async function saveSetting(scope: Scope, key: string, value: unknown): Promise<boolean> {
  return saveSettingsBatch(scope, { [key]: value });
}

export async function resetSetting(scope: Scope, key: string): Promise<boolean> {
  return saveSettingsBatch(scope, { [key]: null }, `Removed override from ${scopeLabel(scope)}`);
}

export async function saveSettingsBatch(
  scope: Scope,
  values: Record<string, unknown>,
  customToast?: string,
): Promise<boolean> {
  const keys = Object.keys(values);
  const projectId = state.projectId;
  if (!keys.length || !keys.every((key) => PARITY_SETTINGS.some((s) => s.key === key && scopeAllowed(s, scope)))) {
    toast("Choose a supported scope for this setting.", true);
    return false;
  }
  if (needsProject(scope) && !projectId) {
    toast("Open a project folder first to customize settings for a single project.", true);
    return false;
  }
  if (!settingsReady()) {
    toast("Settings are unavailable. Reload them before editing.", true);
    return false;
  }

  // Serialize edits to a shared layer. A delayed response belongs to the original project.
  const layerAtEdit = sdata.layers[scope];
  const save = pendingWrite.then(async () => {
    try {
      if (state.demo) {
        if (state.projectId !== projectId) return false;
        const flat = { ...localLayer(scope) };
        for (const [key, value] of Object.entries(values)) {
          if (value === null) delete flat[key]; else flat[key] = value;
        }
        lsSet(localKey(scope), flat);
        sdata.layers[scope] = flat;
      } else {
        const patch = { ...values };
        if (values.env && typeof values.env === "object") {
          // The API patches this map by name. Omitting a deleted key would leave it on disk.
          const entries = { ...values.env as Flat };
          const layer = loadedProject === projectId ? sdata.layers[scope] : layerAtEdit;
          for (const name of Object.keys(readKey(layer, "env") ?? {})) {
            if (!Object.hasOwn(entries, name)) entries[name] = null;
          }
          patch.env = entries;
        }
        const r = await put<any>(`/api/settings/${scope}`, { projectId, values: patch });
        if (!r?.effective || !r.layers || (r.projectId ?? null) !== projectId) throw new Error("Could not confirm the saved settings.");
        if (projectId !== state.projectId || loadedProject !== projectId) return true;
        ++requestVersion;
        applySettings(r);
      }
      for (const key of keys) mirrorToShell(key);
      emit("settings");
      const overridden = keys.some((key) => values[key] !== null &&
        PARITY_SETTINGS.find((d) => d.key === key)?.mergeStrategy === "override" &&
        readKey(sdata.effective, key) !== values[key]);
      toast(state.demo ? "Updated demo settings." : overridden
        ? `Saved to ${scopeLabel(scope)}. A higher priority setting still applies.`
        : customToast ?? `Saved to ${scopeLabel(scope)}`);
      return true;
    } catch (e) {
      if (projectId === state.projectId) {
        emit("settings");
        toast(e instanceof ApiError && e.status === 0
          ? "Could not confirm the change. Reconnect and reload settings."
          : e instanceof Error ? e.message : "Could not save that setting.", true);
      }
      return false;
    }
  });
  pendingWrite = save.then(() => {});
  return save;
}

// a few settings change the shell itself right away
function mirrorToShell(key: string): void {
  if (key === "workspaceDensity") applyDensity();
  if (key === "keepAwake") void applyKeepAwake(effectiveByKey("keepAwake") === true).then(() => void loadCaps());
  if (!state.threadId && (key === "shieldMode" || key === "model" || key === "effort")) {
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

