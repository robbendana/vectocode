// Small DOM helpers. All dynamic text goes through esc() before it reaches innerHTML.
export function esc(v: unknown): string {
  return String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}
export const $ = <T extends HTMLElement = HTMLElement>(sel: string, root: ParentNode = document) => root.querySelector<T>(sel);
export const $$ = <T extends HTMLElement = HTMLElement>(sel: string, root: ParentNode = document) => Array.from(root.querySelectorAll<T>(sel));

const P: Record<string, string> = {
  react: "M21 12a9 9 0 1 1-9-9M8 14a4.5 4.5 0 0 0 8 0M9 9h.1M15 9h.1M19 2v6M16 5h6",
  quick: "M14 2 4 13h7l-1 9 10-12h-7z",
  flow: "M3 4h7v6H3zM14 14h7v6h-7zM10 7h5a3 3 0 0 1 3 3v4",
  orchestrate: "M9 3h6v5H9zM12 8v4m-7 3v-3h14v3M2 15h6v6H2zM16 15h6v6h-6z",
  team: "M9 4a3.4 3.4 0 1 0 0 6.8A3.4 3.4 0 0 0 9 4ZM2 20v-1.5a4 4 0 0 1 4-4h6a4 4 0 0 1 4 4V20M16 4.5a3.2 3.2 0 0 1 0 6.2M18.5 14.8A4.3 4.3 0 0 1 22 19v1",
  automatic: "m5 5 7 7-7 7M13 5l7 7-7 7",
  plan: "M8 5H5v16h14V5h-3M8 3h8v4H8zM9 12h6m-6 4h4",
  bookmark: "M5 4a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v17l-7-5-7 5z",
  comment: "M3 6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-6 4Z",
  push: "M12 16V3M7 8l5-5 5 5M4 15v5h16v-5",
  code: "m7 7-5 5 5 5m10-10 5 5-5 5M14 5l-4 14",
  folderPlus: "M3 7v11a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-7L9 4H5a2 2 0 0 0-2 2v1ZM12 10v7M8.5 13.5h7",
  compose: "M19 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h7 M18 3a2.12 2.12 0 1 1 3 3L11 16l-4 1 1-4Z",
  inbox: "M3 12.5 6.8 4.7A1.3 1.3 0 0 1 8 4h8a1.3 1.3 0 0 1 1.2.7l3.8 7.8V19a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1ZM3 12h5l2 3h4l2-3h5",
  chart: "M3.5 3v17.5H21M7 14l4.5-5 3 2.5 6-7",
  phone: "M8 2.5h8a2 2 0 0 1 2 2v15a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2v-15a2 2 0 0 1 2-2ZM10.5 18.3h3",
  theme: "M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18ZM12 3v18M15 4v16M18 6v12",
  book: "M12 6c-2-2-6-2-10-1v14c4-1 8-1 10 1 2-2 6-2 10-1V5c-4-1-8-1-10 1v14",
  plus: "M12 5v14M5 12h14",
  search: "M11 4.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM20 20l-4-4",
  clock: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2",
  grid: "M5 4h5v5H5zM14 4h5v5h-5zM5 13h5v5H5zM14 13h5v5h-5z",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  folderOpen: "M5 19a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v1M3.5 17.5l2.1-6.3A1.8 1.8 0 0 1 7.3 10h12.9a1 1 0 0 1 .95 1.32l-1.9 5.7A2 2 0 0 1 17.35 18.5H5",
  server: "M4 5a1 1 0 0 1 1-1h14a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5ZM4 15a1 1 0 0 1 1-1h14a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-4ZM8 7h.01M8 17h.01",
  sort: "M7 4v16m0 0-3-3m3 3 3-3M17 20V4m0 0-3 3m3-3 3 3",
  sliders: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4",
  branch: "M6 4v10M6 18a2 2 0 1 0 0 .01M18 8a2 2 0 1 0 0 .01M18 10c0 4-6 3-12 6",
  shield: "M12 3l7 3v5c0 4.5-3 8.2-7 10-4-1.8-7-5.5-7-10V6l7-3z",
  mic: "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 10a7 7 0 0 0 14 0M12 17v4",
  micOff: "M9 5a3 3 0 0 1 6 0v5a3 3 0 0 1-.4 1.5M19 10a7 7 0 0 1-1.1 3.8M5 10a7 7 0 0 0 11.4 5.4M12 17v4M4 4l16 16",
  wave: "M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4",
  more: "M4.5 12h.4M11.8 12h.4M19 12h.4",
  speaker: "M11 5L6 9H3v6h3l5 4V5zM15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13",
  speakerOff: "M11 5L6 9H3v6h3l5 4V5zM16 9l5 6M21 9l-5 6",
  speed: "M5 16a7 7 0 1 1 14 0M12 13l3-3M7 16h10",
  transcript: "M6 4h12a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM8 9h8M8 13h8M8 17h5",
  copy: "M9 9h10v11H9zM5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1",
  up: "M12 19V5M5 12l7-7 7 7",
  stop: "M7 7h10v10H7z",
  chev: "M6 9l6 6 6-6",
  chevr: "M9 6l6 6-6 6",
  panelL: "M3 6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM9 4v16",
  panelR: "M3 6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM15 4v16",
  term: "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM7 10l3 2-3 2M12 15h4",
  file: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5",
  check: "M5 12.5l4.5 4.5L19 7.5",
  checkc: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM9 12l2 2 4-4",
  x: "M6 6l12 12M18 6L6 18",
  filter: "M4 7h16M7 12h10M10 17h4",
  pin: "M9 4h6l-1 6 3 3H7l3-3zM12 13v7",
  gear: "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.79 1 1.51 1H21a2 2 0 0 1 0 4h-.09c-.72 0-1.25.4-1.51 1z",
  model: "M6 5h12a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1ZM9 9h6v6H9zM9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3",
  monitor: "M4 5h16a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM8 20h8M12 16v4",
  menu: "M4 7h16M4 12h16M4 17h16",
  refresh: "M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7",
  trash: "M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12",
  eye: "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
  arrowr: "M5 12h14M13 6l6 6-6 6",
  reply: "M9 5 3 11l6 6M4 11h9c5 0 8 3 8 8",
  link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
  hive: "M7 7a2.5 2.5 0 1 0 0 .01M17 7a2.5 2.5 0 1 0 0 .01M12 17a2.5 2.5 0 1 0 0 .01M9 8.5L11 15M15 8.5L13 15",
  layers: "M12 3l9 5-9 5-9-5zM3 13l9 5 9-5",
  edit: "M12 20h9M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4z",
  archive: "M3 5h18v4H3zM5 9v10h14V9M10 13h4",
  expand: "M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7",
  collapse: "M4 14h6v6M20 10h-6V4M14 10l7-7M10 14l-7 7",
  back: "M15 18l-6-6 6-6",
  forward: "M9 18l6-6-6-6",
  external: "M14 3h7v7M10 14L21 3M21 14v5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5",
  globe: "M12 2a10 10 0 1 0 0 20 10 10 0 1 0 0-20zM2 12h20M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z",
  lock: "M5 11h14a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2zM7 11V7a5 5 0 0 1 10 0v4",
  key: "M21 2l-2 2m-7.61 7.61a5.5 5.5 0 1 1-7.778 7.778 5.5 5.5 0 0 1 7.777-7.777zm0 0L15.5 7.5m0 0l3 3L22 7l-3-3m-3.5 3.5L19 4",
  plug: "M12 22v-5M9 8V2M15 8V2M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8h12z",
  github: "M9 19c-5 1.5-5-2.5-7-3m14 6v-3.87a3.37 3.37 0 0 0-.94-2.61c3.14-.35 6.44-1.54 6.44-7A5.44 5.44 0 0 0 20 4.77 5.07 5.07 0 0 0 19.91 1S18.73.65 16 2.48a13.38 13.38 0 0 0-7 0C6.27.65 5.09 1 5.09 1A5.07 5.07 0 0 0 5 4.77a5.44 5.44 0 0 0-1.5 3.78c0 5.42 3.3 6.61 6.44 7A3.37 3.37 0 0 0 9 18.13V22",
  help: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.7.4-1 .9-1 1.7M12 17v.01",
};
export function icon(name: string, size = 0, extra = ""): string {
  const s = size ? ` style="width:${size}px;height:${size}px"` : "";
  return `<svg class="i ${extra}" viewBox="0 0 24 24"${s} aria-hidden="true"><path d="${P[name] ?? ""}"/></svg>`;
}

export function markSvg(size = 18, cls = ""): string {
  return `<img class="vc-symbol ${esc(cls)}" src="./vectocode-compact.svg" width="${size}" height="${size}" alt="" />`;
}

// The same outlined lettering as the README. On narrow title bars the V stands alone.
export const MARK = `<span class="vc-brand" role="img" aria-label="VectoCode">
  <img class="vc-wordmark" src="./vectocode-on-dark.svg" width="118" height="20" alt="" />
  <img class="vc-wordmark on-light" src="./vectocode-on-light.svg" width="118" height="20" alt="" />
  ${markSvg(21)}
</span>`;

export function timeAgo(iso?: string | null): string {
  if (!iso) return "";
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return "";
  const s = Math.max(0, (Date.now() - t) / 1000);
  if (s < 45) return "now";
  if (s < 3600) return `${Math.round(s / 60)}m`;
  if (s < 86400) return `${Math.round(s / 3600)}h`;
  return `${Math.round(s / 86400)}d`;
}

export function fuzzy(query: string, text: string): number {
  // returns a score (higher is better), -1 for no match
  const q = query.toLowerCase();
  const t = text.toLowerCase();
  if (!q) return 1;
  if (t.startsWith(q)) return 100 - t.length * 0.1;
  const at = t.indexOf(q);
  if (at >= 0) return 60 - at;
  let i = 0, run = 0, score = 0;
  for (const ch of t) {
    if (ch === q[i]) { i++; run++; score += run; } else run = 0;
    if (i === q.length) return score;
  }
  return -1;
}

export function fmtTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1000) return `${(n / 1000).toFixed(n >= 100_000 ? 0 : 1)}k`;
  return String(n);
}

export function lsGet<T>(key: string, fallback: T): T {
  try { const v = localStorage.getItem(key); return v == null ? fallback : (JSON.parse(v) as T); } catch { return fallback; }
}
export function lsSet(key: string, value: unknown): void {
  try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* storage full or blocked */ }
}

