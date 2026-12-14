import { audioArbiter, type AudioLease } from "./audio-arbiter";
import { micOn, micOff, micLevel } from "./mic-feedback";
import { acts } from "./actions";
import { icon } from "./dom";
import { translated } from "./i18n";
import { isDictating } from "./mic";
import { state } from "./state";

// This graph is deliberately separate from dictation, PCM transport and speech
// recognition. The microphone source only connects to an analyser, never output.
interface Check {
  kind: "mic" | "tone";
  context: AudioContext;
  ownsContext: boolean;
  lease: AudioLease;
  stream?: MediaStream;
  timeout?: number;
  timer?: number;
  signal?: boolean;
}
let current: Check | undefined;
export const checkingVoiceDevice = () => !!current;
let feedback = "";
let callBusy: () => boolean;
const panel = () => document.querySelector<HTMLDetailsElement>("#sv-devices");
const available = () => !!window.AudioContext;
const canListen = () => !!window.isSecureContext && typeof navigator.mediaDevices?.getUserMedia === "function";

function unavailable(): string {
  if (state.demo) return "Device checks are off in the demo.";
  if (!available()) return "Web Audio is unavailable. Update the desktop runtime and reopen VectoCode.";
  if (callBusy?.() || isDictating()) return "Finish voice or dictation before checking your devices.";
  return "";
}

function open(): boolean {
  const d = panel();
  return state.view === "settings" && !!d?.open && !d.closest("[hidden]") && !document.hidden;
}

function update(): void {
  const d = panel();
  if (!d) return;
  const input = d.querySelector<HTMLButtonElement>("[data-act=voice-device-test]")!;
  const tone = d.querySelector<HTMLButtonElement>("[data-act=voice-device-tone]")!;
  const stop = d.querySelector<HTMLButtonElement>("[data-act=voice-device-stop]")!;
  const status = d.querySelector<HTMLElement>("[role=status]")!;
  const resumeFocus = stop === document.activeElement && !current;
  const block = unavailable();
  input.disabled = !!block || !canListen() || !!current;
  tone.disabled = !!block || !!current;
  stop.hidden = !current;
  d.querySelector<HTMLMeterElement>("meter")!.hidden = !current?.stream;
  const text = block || feedback || (!canListen() ? "Microphone access is unavailable. Use the desktop app or its local address." : "");
  if (status.textContent !== translated(text)) status.textContent = translated(text);
  const hint = d.closest(".sv-body")?.querySelector<HTMLElement>(".sv-start");
  if (hint) hint.hidden = !!current;
  if (resumeFocus) input.focus();
}

function finish(message = ""): void {
  const test = current;
  current = undefined;
  clearTimeout(test?.timeout);
  clearInterval(test?.timer);
  if (test?.stream) micOff("device");
  test?.stream?.getTracks().forEach(t => t.stop());
  if (test?.ownsContext) {
    void Promise.resolve(test.context.close()).catch((err) => console.warn("[voice-readiness] close mic check context:", err));
  }
  test?.lease.release();
  feedback = message;
  update();
}

export function syncVoiceReadiness(): void {
  const d = panel();
  if (d) d.ontoggle = () => { if (d.isConnected) syncVoiceReadiness(); };
  if (!open() || unavailable()) finish();
  else update();
}

function denied(error: unknown): string {
  switch ((error as DOMException)?.name) {
    case "NotAllowedError": case "SecurityError":
      return "Microphone access blocked. Check Windows microphone privacy settings, desktop app access and this window’s permission.";
    case "NotFoundError": return "No microphone found. Connect one and select it in Sound settings.";
    case "NotReadableError": return "Can’t open the microphone. Close other apps using it and check the default input.";
    default: return "Couldn’t check the microphone. Check your input in Sound settings and try again.";
  }
}

async function start(kind: Check["kind"]): Promise<void> {
  if (!open() || current || unavailable() || (kind === "mic" && !canListen())) return;
  const lease = audioArbiter.acquire("preview", () => {
    if (current) finish("Test stopped.");
  });
  if (!lease) return;
  let context: AudioContext;
  let ownsContext = false;
  if (kind === "tone") {
    const shared = audioArbiter.getPlaybackContext({ requireDecode: true });
    if (shared) {
      context = shared;
    } else {
      try {
        context = new AudioContext();
        ownsContext = true;
      } catch (err) {
        console.warn("[voice-readiness] create tone check AudioContext:", err);
        lease.release();
        finish("Can’t open the audio device. Check Sound settings and try again.");
        return;
      }
    }
  } else {
    try {
      context = new AudioContext();
      ownsContext = true;
    } catch (err) {
      console.warn("[voice-readiness] create mic check AudioContext:", err);
      lease.release();
      finish("Can’t open the audio device. Check Sound settings and try again.");
      return;
    }
  }
  const test: Check = current = { kind, context, ownsContext, lease };
  feedback = kind === "mic" ? "Waiting for microphone access…" : "Playing a short tone…";
  update();
  panel()?.querySelector<HTMLElement>("[data-act=voice-device-stop]")?.focus();
  test.timeout = window.setTimeout(() => {
    if (current === test) finish("Device check timed out. Check the device and try again.");
  }, 20000);
  try {
    if (context.state === "suspended") await context.resume();
    if (current !== test) return;
    if (kind === "tone") {
      const source = context.createOscillator(), volume = context.createGain();
      const at = context.currentTime;
      source.frequency.value = 523;
      volume.gain.setValueAtTime(0, at);
      volume.gain.linearRampToValueAtTime(.07, at + .03);
      volume.gain.linearRampToValueAtTime(0, at + .45);
      source.connect(volume);
      volume.connect(context.destination);
      source.onended = () => {
        if (current === test) finish("Tone finished. If you didn’t hear it, check your output and volume in Sound settings.");
      };
      source.start(at);
      source.stop(at + .45);
      return;
    }
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    if (current !== test) { stream.getTracks().forEach(t => t.stop()); return; }
    test.stream = stream;
    micOn("device");
    if (!open() || unavailable()) { finish(); return; }
    clearTimeout(test.timeout);
    test.timeout = window.setTimeout(() => {
      if (current === test) finish(test.signal
        ? "Sound detected. Microphone off."
        : "No sound detected. Check your input, mute switch and level in Sound settings.");
    }, 8000);
    const analyser = context.createAnalyser();
    analyser.fftSize = 1024;
    context.createMediaStreamSource(stream).connect(analyser);
    const samples = new Float32Array(analyser.fftSize);
    feedback = "Microphone on. Speak to move the meter.";
    update();
    test.timer = window.setInterval(() => {
      if (current !== test) return;
      if (!open() || unavailable()) { finish(); return; }
      if (!stream.active) { finish("Input disconnected. Choose a microphone in Sound settings."); return; }
      analyser.getFloatTimeDomainData(samples);
      let peak = 0;
      for (const sample of samples) peak = Math.max(peak, Math.abs(sample));
      micLevel("device", Math.min(1, peak * 4));
      panel()!.querySelector<HTMLMeterElement>("meter")!.value = Math.min(1, peak * 4);
      if (peak > .01 && !test.signal) {
        test.signal = true;
        feedback = "Sound detected. The microphone will turn off automatically.";
        update();
      }
    }, 100);
  } catch (error) {
    if (current === test) finish(kind === "mic" ? denied(error) : "Playback failed. Check your output in Sound settings.");
  }
}

export function initVoiceReadiness(busy: () => boolean): void {
  callBusy = busy;
  acts["voice-device-test"] = () => start("mic");
  acts["voice-device-tone"] = () => start("tone");
  acts["voice-device-stop"] = () => finish("Test stopped.");
  window.addEventListener("pagehide", () => finish());
  document.addEventListener("visibilitychange", syncVoiceReadiness);
}

export function voiceReadinessHtml(): string {
  return `<details id="sv-devices" class="adv-fold sv-local" data-testid="voice-readiness">
    <summary>Check microphone and speakers</summary>
    <div class="sv-check">
      <p id="sv-test-info">Test your default input for 8 seconds. This check stays on this computer and never saves or sends audio. Play a short tone to check output.</p>
      <div><button type="button" class="btn-sec" data-act="voice-device-test" aria-describedby="sv-test-info">${icon("mic",15)} Test microphone</button>
        <button type="button" class="btn-sec" data-act="voice-device-tone">${icon("speaker",15)} Play tone</button>
        <button type="button" class="btn-sec" data-act="voice-device-stop" hidden>Stop test</button>
        <meter min="0" max="1" aria-label="Microphone level" hidden></meter></div>
      <p role="status" aria-live="polite"></p>
    </div>
  </details>`;
}
