import { acts } from "./actions";
import { esc, icon } from "./dom";
import { getLang, translated } from "./i18n";
import { isDictating, isTranscribing, stopMic, toggleMic } from "./mic";
import { cancelVoiceNote, canVoiceNote, captureVoiceNote, finishVoiceNote, voiceNoteActive } from "./review-voice";
import { state, toast } from "./state";
import "./field-mic.css";

type Options = { id?: string; local?: boolean };
const say = (en: string, es: string) => getLang() === "es" ? es : en;

// The mic and label are siblings. A click never submits the enclosing form.
// Keep the control inside the editor, clear of the editable text.
export function spokenField(name: string, textarea: string, { id, local }: Options = {}) {
  const label = esc(translated(name));
  const action = local ? say("Dictate locally", "Dictar en este equipo") : say("Dictate", "Dictar");
  const title = `${action} · ${label}`;
  return `<div class="spoken-field ${id ? "spoken-heading" : "spoken-inset"}">
    ${id ? `<label for="${esc(id)}">${label}</label>` : ""}
    <div class="spoken-editor">${textarea}
    <button type="button" class="field-mic" data-act="field-mic" data-local="${!!local}" data-field-name="${label}"
      title="${title}" aria-label="${title}" aria-pressed="false">${icon("mic", 17)}</button>
      <span class="mic-pending" role="status"></span>
    </div>
  </div>`;
}

const route = () => JSON.stringify([state.view, state.projectId, state.threadId, state.worktree]);
let finish: { button: HTMLElement; stop: () => void } | undefined;

export function initFieldMics() {
  acts["field-mic"] = button => {
    if (finish?.button === button) { finish.stop(); return; }
    if (finish || isDictating() || isTranscribing() || voiceNoteActive()) {
      toast(say("Finish the current dictation first.", "Termina el dictado actual primero."));
      return;
    }
    const field = button.parentElement?.querySelector("textarea");
    if (!field) return;
    const owner = route();
    const current = () => route() === owner && !document.hidden && field.isConnected && button.isConnected &&
      field.getClientRects().length > 0 && !field.matches(":disabled,:read-only") && !field.closest("[inert],[aria-hidden=true]");
    if (!current()) return;
    // Settings text lists normally save on the native change event. Programmatic
    // speech edits only fire input, so commit on blur unless typing already did.
    const accepted = () => {
      if (!field.dataset.sv) return;
      const text = field.value;
      const once = new AbortController();
      field.addEventListener("change", () => once.abort(), { signal: once.signal });
      field.addEventListener("blur", () => {
        once.abort();
        if (current() && text === field.value) field.dispatchEvent(new Event("change", { bubbles: true }));
      }, { signal: once.signal });
    };
    const original = button.title;
    const pending = button.parentElement!.querySelector<HTMLElement>(".mic-pending")!;
    const label = button.dataset.fieldName!;
    const display = (phase: "ready" | "arming" | "recording" | "waiting") => {
      const listening = phase === "recording", waiting = phase === "waiting";
      const title = phase === "arming" ? say("Waiting for microphone", "Esperando al micrófono") :
        listening ? say("Finish dictation", "Terminar dictado") :
        waiting ? say("Transcribing…", "Transcribiendo…") : original;
      const message = waiting || phase === "arming" ? title : "";
      if (pending.textContent !== message) pending.textContent = message;
      if (button.title !== title) {
        button.title = title;
        button.setAttribute("aria-label", title);
        button.innerHTML = icon(listening ? "stop" : waiting ? "clock" : "mic", 17);
      }
      if (button.getAttribute("aria-pressed") !== String(listening)) button.setAttribute("aria-pressed", String(listening));
      if (waiting && !button.hasAttribute("aria-busy")) button.setAttribute("aria-busy", "true");
      else if (!waiting) button.removeAttribute("aria-busy");
    };
    // An active call must acknowledge pausing its own input before a private
    // note can borrow the device. Reuse the review board's local capture.
    if (canVoiceNote()) {
      finish = { button, stop: () => {
        if (button.getAttribute("aria-pressed") === "true") void finishVoiceNote();
        else cancelVoiceNote();
      }};
      display("arming");
      captureVoiceNote({
        key: owner + label, label, field, current,
        apply: text => {
          field.value = text;
          field.dispatchEvent(new Event("input", { bubbles: true }));
          accepted();
          field.focus();
        },
        onListening: listening => display(listening ? "recording" : "waiting"),
        onStatus: text => toast(text),
        onEnd: () => { finish = undefined; display("ready"); },
      });
      return;
    }
    toggleMic(button, field, accepted, current, button.dataset.local === "true");
    if (!isDictating(button)) return;
    const refresh = () => {
      if (!current() && (isDictating(button) || isTranscribing(button))) stopMic(true);
      if (!isDictating(button) && !isTranscribing(button)) {
        clearInterval(timer);
        finish = undefined;
        display("ready");
      } else if (isTranscribing(button)) display("waiting");
      else display(button.classList.contains("live") ? "recording" : "arming");
    };
    const timer = window.setInterval(refresh, 120);
    finish = { button, stop: () => { if (isDictating(button)) stopMic(); refresh(); } };
    refresh();
  };
}
