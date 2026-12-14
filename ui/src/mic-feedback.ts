import { audioArbiter } from "./audio-arbiter";
import { getLang } from "./i18n";
import "./mic-feedback.css";

// One recording indicator per window. A source can only close its own capture.
// Keep amplitudes in memory for the current animation, never samples or text.
type Source = "pcm" | "recognition" | "device";
const soundKey = "vc.micOffSound";
let finishSound = 0;
let monitor: ReturnType<typeof createMonitor> | undefined;

export function micSoundEnabled() {
  try { return localStorage.getItem(soundKey) === "on"; } catch (err) { console.warn("[mic-feedback] read sound preference:", err); return false; }
}
export function toggleMicSound() {
  try { localStorage.setItem(soundKey, micSoundEnabled() ? "off" : "on"); } catch (err) { console.warn("[mic-feedback] save sound preference:", err); }
}

function chime() {
  if (monitor || document.hidden || !micSoundEnabled()) return;
  const lease = audioArbiter.acquire("chime");
  if (!lease) return;
  try {
    const ctx = audioArbiter.getPlaybackContext();
    if (!ctx || !ctx.createOscillator || ctx.state !== "running") {
      lease.release();
      return;
    }
    const at = ctx.currentTime;
    // Soft descending fifth on the shared playback context. Short envelopes avoid clicks.
    for (const [offset, hz] of [[0, 660], [.075, 440]]) {
      const osc = ctx.createOscillator(), gain = ctx.createGain();
      const start = at + offset;
      osc.frequency.value = hz;
      gain.gain.setValueAtTime(0, start);
      gain.gain.linearRampToValueAtTime(.043, start + .012);
      gain.gain.exponentialRampToValueAtTime(.0001, start + .135);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(start);
      osc.stop(start + .14);
    }
    window.setTimeout(() => lease.release(), 380);
  } catch (err) {
    console.warn("[mic-feedback] chime playback failed:", err);
    lease.release();
  }
}

export function micOn(source: Source, field?: HTMLElement) {
  if (monitor?.source === source && monitor.field === field) return;
  clearTimeout(finishSound);
  monitor?.remove();
  monitor = createMonitor(source, field);
}
export function micOff(source: Source) {
  if (monitor?.source !== source) return;
  monitor.remove();
  monitor = undefined;
  // A quick device transfer or speech API restart should be silent.
  finishSound = window.setTimeout(chime, 160);
}
export function micLevel(source: Source, level: number) {
  if (monitor?.source === source) monitor.sample(level);
}

function createMonitor(source: Source, field?: HTMLElement) {
  const start = performance.now();
  const strip = document.createElement("div");
  strip.className = "mic-strip";
  strip.setAttribute("role", "status");
  strip.innerHTML = `<span class="mic-caption"><i></i>${getLang() === "es" ? "Escuchando" : "Listening"}</span>
    <canvas aria-hidden="true"></canvas><time aria-hidden="true">0:00</time>`;
  const edge = document.createElement("div");
  edge.className = "mic-edge";
  edge.setAttribute("aria-hidden","true");
  const foreground = () => field?.closest("dialog[open]") ?? document.querySelector("dialog[open]") ?? document.body;
  foreground().append(edge);
  const canvas = strip.querySelector("canvas")!;
  const clock = strip.querySelector("time")!;
  const ctx = canvas.getContext("2d");
  const history = new Float32Array(256);
  let frame = 0, peak = 0, envelope = 0, spokenAt = 0, last = 0, layout = -1, second = -1;
  const reduce = matchMedia("(prefers-reduced-motion: reduce)");
  let staticView = false;
  function position() {
    const root = foreground();
    if (root !== edge.parentElement) root.append(edge);
    const local = field?.closest<HTMLElement>(".spoken-editor") ??
      field?.closest(".rb-composer,.reply-edit")?.querySelector<HTMLElement>(".mic-slot") ??
      (field?.id === "prompt" ? document.getElementById("dictation-state") : null);
    const live = !field && source !== "device" ?
      Array.from(document.querySelectorAll<HTMLElement>(".voice-phase,.voice-mini"))
        .find(e => e.getClientRects().length && !e.closest("[inert]")) : null;
    const host = local ?? live ?? (source === "device" ? document.querySelector<HTMLElement>("#sv-devices[open]") : null);
    const rect = (local ? field : host)?.getBoundingClientRect();
    const inline = host && rect && rect.width >= 140 && rect.bottom >= 34 && rect.bottom <= innerHeight + 1 &&
      rect.right > 0 && rect.left < innerWidth && !host.closest("[inert]");
    const parent = inline ? host : root;
    if (strip.parentElement !== parent) {
      strip.classList.toggle("mic-floating", !inline);
      // The existing call surface or device-check panel already announces its own status.
      if (inline && (live || source === "device")) strip.setAttribute("aria-hidden", "true");
      else strip.removeAttribute("aria-hidden");
      parent.append(strip);
    }
    staticView = reduce.matches || document.documentElement.dataset.vcMotion === "reduced";
    const seconds = Math.floor((performance.now() - start) / 1000);
    if (second !== seconds) {
      second = seconds;
      clock.textContent = Math.floor(seconds / 60) + ":" + String(seconds % 60).padStart(2, "0");
    }
  }
  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (now - last < 32) return;
    if (layout < 0 || now - layout > 220) { position(); layout = now; }
    if (staticView && last && now - last < 500) return;
    last = now;
    const level = now - spokenAt < 175 ? peak : 0;
    envelope += (level - envelope) * (envelope < level ? .64 : .2);
    history.copyWithin(0,1);
    history[history.length - 1] = envelope;
    edge.style.setProperty("--strength", String(staticView ? .5 : .28 + .7 * envelope));
    strip.style.setProperty("--signal", staticView ? "0" : envelope.toFixed(2));
    if (!ctx) return;
    const w = canvas.clientWidth, h = canvas.clientHeight;
    if (!h || !w) return;
    const scale = Math.min(devicePixelRatio || 1, 3);
    if (canvas.width !== Math.round(w * scale) || canvas.height !== Math.round(h * scale)) {
      canvas.width = Math.round(w * scale);
      canvas.height = Math.round(h * scale);
    }
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    ctx.clearRect(0, 0, w, h);
    const tone = getComputedStyle(canvas).color;
    ctx.lineWidth = 2.6;
    ctx.lineCap = "round";
    ctx.strokeStyle = tone;
    const n = Math.min(history.length, Math.max(1, Math.floor(w / 5)));
    // A short history moves right to left. At quiet levels the idle signal
    // stays low. Browser speech provides activity events instead of RMS.
    for (let i = 0; i < n; i++) {
      const t = (i + .5) / n;
      const x = t * w;
      const level = staticView ? .42 : history[history.length - Math.min(n - i, history.length)];
      const depth = .73 + .27 * Math.sin(i * 1.73);
      const idle = .04;
      const y = .35 + (h / 2 - 2) * Math.min(1, idle + level * depth);
      ctx.globalAlpha = (.23 + .77 * Math.min(1, t * 5)) * (.68 + .32 * level);
      ctx.beginPath();
      ctx.moveTo(x,h / 2 - y); ctx.lineTo(x,h / 2 + y);
      ctx.stroke();
    }
  }
  position();
  frame = requestAnimationFrame(draw);
  return { source, field,
    sample(value: number) {
      peak = Math.min(1, Math.sqrt(Math.max(0,value)));
      spokenAt = performance.now();
    },
    remove() {
      cancelAnimationFrame(frame);
      strip.remove();
      edge.remove();
    }
  };
}
