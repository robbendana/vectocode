// The Platinum mark morphs into a ribbon using the same 96 strands throughout.
// This is a voice-state animation. Only an actual input level can modulate it.
const { sin, cos, PI } = Math;
const tau = 2 * PI;
const clamp = (n: number) => Math.max(0, Math.min(1, n));
const mix = (a: number, b: number, t: number) => a + (b - a) * t;
function smooth(x: number) {
  const t = clamp(x);
  return t * t * (3 - 2 * t);
}

function draw(canvas: HTMLCanvasElement, time: number, opening: number, energy: number, speaking: boolean, mini: boolean) {
  const dpr = Math.min(2, devicePixelRatio || 1), w = canvas.clientWidth, h = canvas.clientHeight;
  if (!w || !h) return;
  const width = Math.round(w * dpr), height = Math.round(h * dpr);
  if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
  const g = canvas.getContext("2d");
  if (!g) return;
  // The canvas translation uses backing pixels, including at fractional display scales.
  g.setTransform(width / w, 0, 0, height / h, width / 2, height / 2);
  g.clearRect(-w / 2, -h / 2, w, h);
  const light = document.documentElement.dataset.vcAppearance === "light";
  const compact = !mini && h < 135;
  const unit = Math.min(h * (mini ? .8 : compact ? .74 : .6) / 36, w * (mini ? .85 : .46) / 46);
  const span = w * (mini ? .99 : .955), amp = Math.min(h * (compact ? .31 : .39), w * .2);
  const count = mini ? 40 : 96, steps = mini ? 40 : 156, cut = steps * .5, tip = steps * .84;
  const metal = g.createLinearGradient(-.43 * w, -.28 * h, .43 * w, .28 * h);
  const glint = .075 * sin(time * 2.1);
  const tones = light
    ? ["#95a5b8", "#3d4e63", "#8093a9", "#192e48", "#8d9eb0", "#293d56", "#8396ab", "#2e415d", "#9eacbd"]
    : ["#63758c", "#f1f6fc", "#9daabc", "#ffffff", "#78899d", "#edf4fe", "#94a5b7", "#f6faff", "#526175"];
  [0, .14, .27, .39, .51, .63, .76, .87, 1].forEach((p, i) => metal.addColorStop(clamp(p + sin(PI * p) * glint), tones[i]));
  const front = g.createLinearGradient(-unit * 18, -unit * 16, unit * 13, unit * 15);
  const facets = light ? ["#74889e", "#14293d", "#8191a0", "#293746", "#374b65"] : ["#c1cddd", "#feffff", "#9eacbe", "#ecf2fa", "#727f91"];
  facets.forEach((c, i) => front.addColorStop(i / 4, c));
  const clock = time * (speaking ? 1.55 : 1.05);
  const points = [];
  for (let j = 0; j <= steps; j++) {
    const s = j / steps, phi = s * tau;
    const env = Math.pow(Math.max(0, sin(PI * s)), 1.33);
    const center = sin(phi * 1.55 - clock * 1.22) * .47 + sin(phi * 2.6 - clock * .94 + .44) * .19 + sin(phi * .88 + clock * .64) * .15;
    const twist = cos(phi * 2.1 - clock * .8 + .15), depth = sin(phi * 1.47 + clock * .86);
    const sparkle = sin(phi * 3.45 - clock * 1.7);
    points.push({ s, env, center, twist, depth, sparkle });
  }
  g.lineCap = "round";
  g.lineJoin = "round";
  const shine = sin(2.1 * time);
  const amplitude = energy * (.85 + .075 * sin(clock * 3) + .055 * sin(clock * 5.6 + .5));
  for (let i = 0; i < count; i++) {
    const p = (i + .5) / count, angle = (2 * p - 1) * 1.5;
    const z = cos(angle + clock * .71), u = sin(angle), v = cos(angle);
    const a = smooth((opening - .1 * p) / .9);
    const sheen = Math.pow(Math.abs(cos(p * 9 + time * 1.5)), 12), fleck = .5 + .5 * sin(3.47 * i + time * .42);
    const alpha = mini ? .62 : (.165 + .12 * sheen + .044 * fleck + .065 * z) * (light ? .91 : 1.65);
    g.globalAlpha = mix(.80 + .16 * fleck, alpha, a);
    g.lineWidth = mix(Math.max(.58, unit * 13 / count * 1.17), mini ? .56 : .42 + .25 * sheen + .14 * fleck, a);
    g.strokeStyle = a < .5 ? front : metal;
    g.beginPath();
    // Interpolate the three facets of the 48-unit mark along their grain.
    for (let j = 0; j <= steps; j++) {
      const { s, env, center, twist, depth, sparkle } = points[j];
      const turn = u * twist + v * depth, bend = sin(s * tau * 1.3 + u * 1.46 + clock * 1.2);
      const wave = amp * env * ((center + turn * .46 + u * bend * .29 + sparkle * (1 - v) * .18) * amplitude + u * .07 * depth);
      const wx = span * (s - .5) + env * (u * 16 * depth + sparkle * 3) * (.8 + .2 * shine) * (mini ? .2 : 1);
      const segment = j <= cut ? 0 : j <= tip ? 1 : 2;
      const t = segment === 0 ? s * 2 : segment === 1 ? (s - .5) / .34 : (s - .84) / .16;
      const lx = segment === 0 ? mix(1 + 13 * p, 16.1 + 6.4 * p, t)
        : segment === 1 ? mix(17, 28.33, t) + 13 * p : mix(29.75, 34, t) + 13 * p;
      const ly = segment === 0 ? mix(6, 37.5 - 13.5 * p, t) : segment === 1 ? 42 - 24 * t : 15 - 9 * t;
      const curl = sin(PI * a) * env * amp * (u * .36 + .26 * bend);
      const x = mix((lx - 24) * unit, wx, a), y = mix((ly - 24) * unit, wave, a) + curl;
      if (j === 0 || (a < .993 && (j === Math.floor(cut) + 1 || j === Math.floor(tip) + 1))) g.moveTo(x, y);
      else g.lineTo(x, y);
    }
    g.stroke();
  }
  if (opening < .42) {
    g.save();
    g.globalAlpha = .61 * (1 - smooth(opening / .42));
    g.scale(unit, unit);
    g.translate(-24, -24);
    g.strokeStyle = light ? "#526982" : "#e6f0ff";
    const shapes = [[[1, 6], [14, 6], [22.5, 24], [16.1, 37.5]], [[28.33, 18], [41.33, 18], [30, 42], [17, 42]], [[34, 6], [47, 6], [42.75, 15], [29.75, 15]]];
    for (const shape of shapes) {
      g.beginPath();
      shape.forEach(([x, y], i) => i ? g.lineTo(x, y) : g.moveTo(x, y));
      g.closePath();
      g.lineWidth = .65 / unit;
      g.stroke();
    }
    g.restore();
  }
  g.globalAlpha = 1;
}

export type VisualState = "still" | "listening" | "thinking" | "speaking";
const motion = matchMedia("(prefers-reduced-motion: reduce)");
const reduced = () => motion.matches || document.documentElement.dataset.vcMotion === "reduced";
let canvas: HTMLCanvasElement | null = null;
let state: VisualState = "still", mini = false;
let frame = 0, last = 0, start = 0, opening = 0, energy = 0;
let level = () => 0;
let prior: DOMRect | undefined;

function render(now: number, force = false) {
  if (!canvas?.isConnected || document.hidden) return;
  const quiet = reduced();
  const elapsed = Math.min(100, now - last);
  if (force || elapsed >= (mini ? 50 : 32)) {
    const target = quiet || state === "still" ? 0 : 1;
    const strength = state === "still" ? 0 : state === "speaking" ? 1.1 : state === "thinking" ? .42 : .42 + .82 * clamp(level() * 3);
    opening = quiet ? 0 : mix(opening, target, 1 - Math.exp(-elapsed / 280));
    if (Math.abs(opening - target) < .002) opening = target;
    energy = mix(energy, strength, 1 - Math.exp(-elapsed / 110));
    draw(canvas, quiet ? 0 : (now - start) / 1000, opening, energy, state === "speaking", mini);
    last = now;
  }
  if (!quiet && (state !== "still" || opening)) frame = requestAnimationFrame((t) => render(t));
}

function repaint() {
  cancelAnimationFrame(frame);
  render(performance.now(), true);
}
const sizes = new ResizeObserver(repaint);
motion.addEventListener("change", repaint);
document.addEventListener("vc-appearance-applied", repaint);
document.addEventListener("visibilitychange", repaint);

export function showVisual(next: HTMLCanvasElement | null, mode: VisualState, inputLevel: () => number) {
  const changed = next !== canvas;
  const wasMini = mini;
  if (changed) {
    sizes.disconnect();
    if (!canvas || !next) { start = last = performance.now(); opening = energy = 0; }
    canvas = next;
    if (canvas) sizes.observe(canvas);
  }
  state = mode;
  level = inputLevel;
  mini = !!canvas?.closest(".voice-mini");
  if (canvas && changed) {
    const rect = canvas.getBoundingClientRect();
    if (prior?.width && rect.width && wasMini !== mini && !reduced()) {
      const x = prior.x + prior.width / 2 - rect.x - rect.width / 2;
      const y = prior.y + prior.height / 2 - rect.y - rect.height / 2;
      canvas.animate([{ transform: `translate(${x}px, ${y}px) scale(${mini ? 1.4 : .25})`, opacity: .5 },
        { transform: "none", opacity: 1 }], { duration: 360, easing: "cubic-bezier(.18,.82,.22,1)" });
    }
    prior = rect;
  } else if (!canvas) prior = undefined;
  repaint();
}
