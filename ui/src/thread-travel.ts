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

  function position() {
    if (!sc.clientHeight) return;
    const max = limit(sc);
    following = atLatest(sc);
    const percent = max ? Math.max(0, Math.min(100, sc.scrollTop / max * 100)) : 0;
    up.setAttribute("aria-disabled", String(sc.scrollTop <= 1));
    down.setAttribute("aria-disabled", String(following));
    track.style.setProperty("--position", percent + "%");
    track.setAttribute("aria-valuenow", String(Math.round(percent)));
  }
  function measure() {
    frame = 0;
    if (!sc.clientHeight) return;
    nav.hidden = limit(sc) <= 1;
    const max = limit(sc);
    if (following) sc.scrollTop = max;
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
    sc.scrollTop = to;
    position();
  }
  up.onclick = () => jump(0);
  down.onclick = () => jump(limit(sc));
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
  const size = new ResizeObserver(schedule);
  size.observe(col);
  size.observe(sc);
  const rows = new MutationObserver(schedule);
  rows.observe(col,{childList:true});
  measure();
  return () => {
    size.disconnect();
    rows.disconnect();
    cancelAnimationFrame(frame);
    sc.removeEventListener("scroll",position);
  };
}
