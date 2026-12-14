import { icon } from "./dom";
import "./thread-travel.css";

const limit = (sc: HTMLElement) => sc.scrollHeight - sc.clientHeight;
export const atLatest = (sc: HTMLElement) => limit(sc) - sc.scrollTop <= 1;

// The track maps to scroll distance, so even a single very long answer is navigable.
// Ticks are real message starts. Only a click snaps to a nearby tick, never a drag.
export function mountThreadTravel(sc: HTMLElement) {
  const first = "Jump to beginning";
  const last = "Jump to latest";
  const label = "Conversation timeline";
  const nav = document.createElement("nav");
  nav.className = "thread-travel";
  nav.hidden = true;
  nav.setAttribute("aria-label", "Conversation navigation");
  nav.innerHTML = `<button id="thread-first" aria-controls="thread-scroll" title="${first}" aria-label="${first}">${icon("up",16)}</button>
    <div role="slider" tabindex="0" aria-controls="thread-scroll" aria-orientation="vertical"
      aria-label="${label}" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" title="${label}"></div>
    <button id="thread-latest" aria-controls="thread-scroll" title="${last}" aria-label="${last}">${icon("up",16)}</button>`;
  sc.after(nav);
  const [up, down] = nav.querySelectorAll("button");
  const track = nav.querySelector<HTMLElement>('[role="slider"]')!;
  const col = sc.firstElementChild!;
  let stops: number[] = [];
  let following = atLatest(sc);
  let frame = 0;
  let glideFrame = 0;

  const isReducedMotion = () =>
    document.documentElement.dataset.vcMotion === "reduced" ||
    !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

  function cancelGlide() {
    if (glideFrame) {
      cancelAnimationFrame(glideFrame);
      glideFrame = 0;
      nav.classList.remove("is-gliding");
    }
  }

  function position() {
    if (!sc.clientHeight) return;
    const max = limit(sc);
    following = atLatest(sc);
    const percent = max ? Math.max(0, Math.min(100, sc.scrollTop / max * 100)) : 0;
    const valNow = sc.scrollTop <= 1 ? 0 : following ? 100 : Math.max(1, Math.min(99, Math.round(percent)));
    up.setAttribute("aria-disabled", String(sc.scrollTop <= 1));
    down.setAttribute("aria-disabled", String(following));
    track.style.setProperty("--position", percent + "%");
    track.setAttribute("aria-valuenow", String(valNow));
  }
  function measure() {
    frame = 0;
    if (!sc.clientHeight) return;
    nav.hidden = limit(sc) <= 1;
    const max = limit(sc);
    if (following && !glideFrame) sc.scrollTop = max;
    position();
    if (nav.hidden) return;
    const top = sc.getBoundingClientRect().top - sc.scrollTop;
    const marks = document.createDocumentFragment();
    stops = [0];
    let previous = 0;
    const height = track.clientHeight;
    for (const row of col.children) {
      if (!row.matches(".message-row,.live-run-card,.vt-card,.user-turn,.lead-text")) continue;
      const y = row.getBoundingClientRect().top - top - 8;
      if (y < 1 || y >= max - 1) continue;
      stops.push(y);
      const offset = y / max * height;
      if (offset - previous < 6 || height - offset < 5) continue;
      const mark = document.createElement("span");
      mark.style.top = (100 * y / max) + "%";
      const message = row.querySelector("[data-reply-source]");
      if (message) mark.title = message.textContent?.slice(0, 80).trim() || label;
      marks.append(mark);
      previous = offset;
    }
    stops.push(max);
    track.replaceChildren(marks);
  }
  function schedule() {
    if (!frame) frame = requestAnimationFrame(measure);
  }
  function jump(to: number) {
    cancelGlide();
    sc.scrollTop = to;
    position();
  }
  function glideTo(to: number, toEnd = false) {
    cancelGlide();
    const max = limit(sc);
    const dest = toEnd ? max : Math.max(0, Math.min(max, to));
    const start = sc.scrollTop;
    const dist = dest - start;
    if (Math.abs(dist) <= 1 || isReducedMotion()) {
      jump(dest);
      return;
    }
    const duration = Math.round(Math.min(350, Math.max(280, 265 + Math.abs(dist) * 0.03)));
    const t0 = performance.now();
    nav.classList.add("is-gliding");
    const step = (now: number) => {
      const p = Math.min(1, (now - t0) / duration);
      const eased = 1 - (1 - p) ** 3;
      const curDest = toEnd ? limit(sc) : Math.max(0, Math.min(limit(sc), dest));
      const nextTop = start + (curDest - start) * eased;
      if (p >= 1 || Math.abs(curDest - nextTop) < 0.75) {
        sc.scrollTop = curDest;
        glideFrame = 0;
        nav.classList.remove("is-gliding");
        position();
        return;
      }
      sc.scrollTop = nextTop;
      position();
      glideFrame = requestAnimationFrame(step);
    };
    glideFrame = requestAnimationFrame(step);
  }
  up.onclick = () => glideTo(0, false);
  down.onclick = () => glideTo(limit(sc), true);
  function seek(y: number, snap: boolean) {
    const rect = track.getBoundingClientRect();
    const max = limit(sc);
    let target = (y - rect.top) / rect.height * max;
    if (snap) {
      const nearest = stops.reduce((a,b) => Math.abs(target-a) <= Math.abs(target-b) ? a : b);
      if (Math.abs(target-nearest) <= 3 * max / rect.height) target = nearest;
    }
    jump(target);
  }
  track.onpointerdown = e => {
    if (e.button !== 0 || !e.isPrimary) return;
    track.setPointerCapture(e.pointerId);
    seek(e.clientY,true);
  };
  track.onpointermove = e => {
    if (track.hasPointerCapture(e.pointerId)) seek(e.clientY,false);
  };
  track.onkeydown = e => {
    const y = sc.scrollTop;
    switch (e.key) {
      case "Home": jump(0); break;
      case "End": jump(limit(sc)); break;
      case "PageUp": jump(y - sc.clientHeight); break;
      case "PageDown": jump(y + sc.clientHeight); break;
      case "ArrowUp": jump([...stops].reverse().find(s => s < y-1) ?? 0); break;
      case "ArrowDown": jump(stops.find(s => s > y+1) ?? limit(sc)); break;
      default: return;
    }
    e.preventDefault();
    e.stopPropagation();
  };
  sc.addEventListener("scroll", position);
  sc.addEventListener("wheel", cancelGlide, { passive: true });
  sc.addEventListener("pointerdown", cancelGlide, { passive: true });
  sc.addEventListener("touchstart", cancelGlide, { passive: true });
  const size = new ResizeObserver(schedule);
  size.observe(col);
  size.observe(sc);
  const rows = new MutationObserver(schedule);
  rows.observe(col,{childList:true});
  measure();
  return () => {
    cancelGlide();
    size.disconnect();
    rows.disconnect();
    cancelAnimationFrame(frame);
    sc.removeEventListener("scroll",position);
    sc.removeEventListener("wheel", cancelGlide);
    sc.removeEventListener("pointerdown", cancelGlide);
    sc.removeEventListener("touchstart", cancelGlide);
  };
}
