import { micSoundEnabled, toggleMicSound } from "./mic-feedback";
import { acts } from "./actions";
import { ApiError, get, post } from "./api";
import { esc } from "./dom";
import { getLang } from "./i18n";
import { confirmBox } from "./overlays";
import { emit, state } from "./state";
import { isDictating } from "./mic";
import type { VoiceConfig } from "./voice";

export type Name = "whisper" | "kokoro" | "kitten" | "piper";
export type KokoroTier = "hd_onnx" | "standard_int8" | "none";
type Pack = { installed: boolean; ready: boolean; detail: string; license?: string; downloadBytes?: number; requires?: string };
export type Packs = Record<Name,Pack> & {
  needsSetup?: boolean;
  voices?: { id:string; label:string; language:string }[];
  kokoroHq?: Pack;
  kokoroHqReady?: boolean;
  kokoroTier?: KokoroTier;
};
let packs: Packs | null = null;
let message = "";
let reporting: Name | undefined;
let busy = "";
let requested = 0;
const label = (name: Name) => name[0].toUpperCase()+name.slice(1);
export const localEngine = (c: VoiceConfig) =>
  label(c.localTtsEngine ?? (c.localVoiceSource==="built_in" ? "kokoro":"piper"));
export const localSpeaker = (c: VoiceConfig) =>
  c.localVoiceSource === "built_in" ? (c.localPackSpeaker || "af_heart") :
  localEngine(c) === "Kokoro" ? (c.localKokoroSpeaker || "af_heart") : (c.localPiperSpeaker || "en_US-lessac-medium");

export async function refreshLocalPacks(): Promise<void> {
  if (state.demo || busy) return;
  const request = ++requested;
  const status = await get<Packs>("/api/voice/packs").catch(() => null);
  if (request !== requested) return;
  packs = status?.kokoro && status?.whisper ? status : null;
  if (state.view === "settings") emit("settings");
}

export function transferSize(bytes:number) {
  return Math.ceil(bytes/1e6)+" MB ("+Math.ceil(bytes/1000).toLocaleString()+" KB) · about "+Math.ceil(bytes*8/1e7)+" s at 10 Mbps, plus verification";
}

function packHtml(name: Name, locked: boolean): string {
  const pack = packs?.[name];
  const title = label(name);
  const size = pack?.downloadBytes ? transferSize(pack.downloadBytes) : "";
  const description = `sv-pack-${name}-state${reporting === name ? " sv-pack-status" : ""}`;
  const action = (action: string, text: string) =>
    `<button type="button" class="btn-sec btn-sm" data-act="voice-pack" data-pack="${name}" data-action="${action}" aria-label="${text} ${title}" aria-describedby="${description}" ${locked ? "disabled" : ""}>${text}</button>`;
  const tierSuffix = name === "kokoro" && pack?.ready
    ? packs?.kokoroTier === "hd_onnx"
      ? " · Kokoro HD"
      : packs?.kokoroTier === "standard_int8"
        ? " · Standard (8-bit)"
        : ""
    : "";
  return `<div class="sv-package" data-testid="voice-pack-${name}">
    <div><strong>${title} · ${name === "whisper" ? "Speech to text" : "Text to speech"}</strong>
      <p id="sv-pack-${name}-state">${!pack ? "Pack status unavailable" : pack.ready ? `Ready on this computer${tierSuffix}` : pack.installed ? "Installed · needs attention" : "Not installed"}${size && !pack?.installed ? " · up to " + size : ""}</p>
      ${pack && !pack.ready && pack.detail ? `<p>${esc(pack.detail)}</p>` : ""}
    </div>
    <div>${pack ? pack.installed ? action("verify","Verify") + action("remove","Remove") : action("install","Install") : ""}</div>
  </div>`;
}

function localOutput(c: VoiceConfig, locked: boolean): string {
  if (c.provider === "local_whisper_piper") return "";
  const kokoro = localEngine(c) === "Kokoro";
  const field = c.localVoiceSource === "built_in" ? "localPackSpeaker" : kokoro ? "localKokoroSpeaker" : "localPiperSpeaker";
  const speaker = localSpeaker(c);
  const choices = c.localVoiceSource==="built_in" && (kokoro ? packs?.voices : c.localTtsEngine==="kitten" ?
    Array.from({length:8},(_,i)=>({id:"kitten_"+(i+1),label:"Kitten "+(i+1),language:"English"})) :
    [{id:"es_MX-claude-high",label:"Claude",language:"Spanish (Mexico)"}]);
  const ctrl = choices && choices.length ? `<select class="field" data-vcfg="${field}" ${locked ? "disabled" : ""}>
    ${choices.some(v => v.id === speaker) ? "" : `<option value="${esc(speaker)}">${esc(speaker)}</option>`}
    ${choices.map(v => `<option value="${esc(v.id)}" ${v.id === speaker ? "selected" : ""}>${esc(v.label || v.id)}${v.language ? " · " + esc(v.language) : ""}</option>`).join("")}
  </select>` : `<input class="field" data-vcfg="${field}" value="${esc(speaker)}" ${locked ? "disabled" : ""}>`;
  return `<label>${localEngine(c)} voice for replies${ctrl}</label>`;
}

export function localVoiceHtml(c: VoiceConfig, active: boolean): string {
  const local = c.provider === "local_whisper_piper";
  const builtIn = c.localVoiceSource === "built_in";
  const locked = state.demo || active || !!busy;
  const off = locked ? "disabled" : "";
  const engine = localEngine(c);
  const stt = c.localWhisperReady, tts = engine === "Kokoro" ? c.localKokoroReady : engine==="Kitten" ? c.localKittenReady : c.localPiperReady;
  const localOnly = local || c.localOnlyDictation !== false;
  const needsVoice = local || c.readRepliesAfterDictation;
  const unavailable = [localOnly && stt === false && "Whisper", needsVoice && tts === false && engine].filter(Boolean).join(" and ");
  const note = state.demo ? "Demo only. Setup and device access are off." : active ? "End the voice session to change the local setup."
    : localOnly
    ? "Dictation audio stays on this computer. Your chosen chat model receives the text you send."
    : "Browser dictation may send audio online. Turn on Keep dictation local to use Whisper instead.";
  return `<div class="sv-duplex" data-testid="voice-duet">
      <div><strong>Read replies aloud after dictation</strong>
      <p id="sv-duet-note">${engine} reads the finished answer once when you start a chat message by dictating. Typed messages and live voice stay separate.</p>
      </div>
      <button type="button" class="switch" role="switch" aria-label="Read replies aloud after dictation" aria-describedby="sv-duet-note"
        aria-checked="${!!c.readRepliesAfterDictation}" data-act="voice-read-dictation" ${state.demo ? "disabled" : ""}></button>
    </div>
    <div class="sv-duplex"><strong>${getLang() === "es" ? "Sonido al apagar el micrófono" : "Microphone off sound"}</strong>
          <button type="button" class="switch" role="switch" data-act="mic-off-sound" aria-checked="${micSoundEnabled()}" aria-label="${getLang() === "es" ? "Sonido al apagar el micrófono" : "Microphone off sound"}"></button></div>
    <details class="adv-fold sv-local" data-for-voice="${c.provider}" ${local || unavailable && c.readRepliesAfterDictation ? "open" : ""}>
      <summary>Local speech · ${unavailable ? "Set up " + unavailable : "No API key needed"}</summary>
      <div class="sv-check">
        <p>${note}</p>
        <p>${getLang() === "es"
          ? "Whisper admite dictado en español e inglés. Kokoro y Kitten leen en inglés. Para español elige el paquete Piper de México o Local servers → Piper."
          : "Whisper supports English and Spanish dictation. The Kokoro pack reads in English. Kitten also reads English. For Spanish choose the Piper pack (Mexico) or Local servers → Piper."}</p>
        <div class="sv-addresses">
          <label>Speech source<select class="field" data-vcfg="localVoiceSource" ${off}>
            <option value="built_in" ${builtIn ? "selected" : ""}>Local packs</option>
            <option value="http" ${!builtIn ? "selected" : ""}>Local servers</option>
          </select></label>
          <label>Speech output<select class="field" data-vcfg="localTtsEngine" ${off}>
            <option value="kokoro" ${engine === "Kokoro" ? "selected" : ""}>Kokoro</option>
            ${builtIn ? `<option value="kitten" ${engine==="Kitten"?"selected":""}>Kitten</option>` : ""}
            <option value="piper" ${engine === "Piper" ? "selected" : ""}>Piper</option>
          </select></label>
          ${localOutput(c, locked)}
        </div>
        ${builtIn ? `<p>Install once to use speech offline. Only Install downloads files. Verify checks the installed files.</p>
          ${packHtml("whisper", locked)}${packHtml(c.localTtsEngine ?? "kokoro", locked)}` :
          `<div class="sv-addresses">${[["localWhisperUrl","Whisper",c.localWhisperUrl],
            engine === "Kokoro" ? ["localKokoroUrl","Kokoro",c.localKokoroUrl || "http://127.0.0.1:8880"] :
            ["localPiperUrl","Piper",c.localPiperUrl]].map(([key,title,value]) =>
            `<label>${title} address<input class="field mono" data-vcfg="${key}" aria-label="Local ${title} address" value="${esc(value)}" ${off}></label>`).join("")}</div>
          <p>Use 127.0.0.1 or localhost on this computer.</p>`}
        ${builtIn ? `<p id="sv-pack-status" role="status" tabindex="-1" aria-atomic="true">${esc(busy || message)}</p>` : ""}
        <div class="sv-duplex"><div><strong>Keep dictation local</strong>
          <p id="sv-local-only">${local ? "Local voice always uses Whisper." : "Turn off to allow browser recognition. It may send audio to an online service."}</p></div>
          <button type="button" class="switch" role="switch" data-act="voice-local-dictation" aria-checked="${localOnly}" aria-label="Keep dictation local" aria-describedby="sv-local-only" ${locked || local ? "disabled" : ""}></button></div>
      </div>
    </details>`;
}

export function initLocalVoice(config: () => VoiceConfig | null, save: (patch: Record<string,unknown>) => Promise<boolean>,
  refresh: () => Promise<void>, active: () => boolean): void {
  acts["mic-off-sound"] = button => {
    toggleMicSound();
    button.setAttribute("aria-checked", String(micSoundEnabled()));
  };
  acts["voice-read-dictation"] = async () => {
    if (!state.demo) await save({ readRepliesAfterDictation: !config()?.readRepliesAfterDictation });
  };
  acts["voice-local-dictation"] = async () => {
    if (state.demo || active() || config()?.provider === "local_whisper_piper") return;
    await save({ localOnlyDictation: config()?.localOnlyDictation === false });
  };
  acts["voice-pack"] = async button => {
    const name = button.dataset.pack, action = button.dataset.action;
    if (name !== "whisper" && name !== "kokoro" && name!=="kitten" && name!=="piper" || !action || !["install","verify","remove"].includes(action)) return;
    const pack = packs?.[name];
    if (!pack || state.demo || active() || busy) return;
    if (isDictating()) { reporting = name; message = "Finish dictation before changing speech packs."; emit("settings"); return; }
    if (action === "install") {
      const size = pack.downloadBytes ? " up to " + transferSize(pack.downloadBytes) + " for" : "";
      const note = ["Download" + size + " model and runtime files to this computer.", pack.license, pack.requires].filter(Boolean).join(" ");
      if (pack.installed || !await confirmBox("Install " + label(name) + "?", note, "Install")) return;
    } else if (action === "remove") {
      if (!pack.installed || !await confirmBox("Remove " + label(name) + "?",
        "This removes the local pack for all projects on this computer. You can install it again later.", "Remove")) return;
    }
    if (state.view !== "settings" || config()?.localVoiceSource !== "built_in" || state.demo || active() || busy || packs?.[name] !== pack) return;
    ++requested;
    reporting = name;
    const returnFocus = document.activeElement === button || document.activeElement === document.body;
    busy = (action === "install" ? "Installing " : action === "remove" ? "Removing " : "Checking ") + label(name) + "…";
    emit("settings");
    if (returnFocus) document.getElementById("sv-pack-status")?.focus({ preventScroll: true });
    let reload = false;
    try {
      const result = await post<Packs>("/api/voice/packs", { pack:name, action });
      if (!result?.[name]) throw new Error();
      packs = result;
      message = (action === "remove" && !result[name].installed ? label(name) + " removed." :
        result[name].ready ? label(name) + " is ready." : result[name].detail || "Check your local speech setup.");
    } catch (error) {
      reload = true;
      const detail = error instanceof ApiError && ["voice_pack","voice_pack_local_only","offline"].includes(error.code)
        ? error.message : "Check the speech pack and try again.";
      message = `Couldn’t ${action} ${label(name)}. ${detail}`;
    } finally {
      // The successful operation already returned both packs. A failed Verify
      // can clear readiness, so only failures need a second pack status read.
      busy = "";
      await Promise.all([refresh(), reload ? refreshLocalPacks() : undefined]);
      const follow = returnFocus && document.activeElement?.id === "sv-pack-status";
      emit("settings");
      if (follow && state.view === "settings" && !busy && reporting === name) {
        const next = packs?.[name].installed ? "verify" : "install";
        const target = document.querySelector<HTMLButtonElement>(
          `button[data-act="voice-pack"][data-pack="${name}"][data-action="${next}"]`);
        if (target?.getClientRects().length && !target.disabled) target.focus();
      }
    }
  };
}
