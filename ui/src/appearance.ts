// Device-local display preferences. Never send a theme, font or swatch to a provider.
type Mode = "dark" | "light";
type Palette = { background: string; foreground: string; accent: string };
type Appearance = {
  mode: Mode | "system";
  dark: Palette;
  light: Palette;
  contrast: "default" | "strong";
  font: string;
  size: number;
  readingSize?: number;
  steps: "default" | "verbose";
  reduced: boolean;
  seasonal: boolean;
};
const readingSizes = [16,18,20,22,24,28,32];
const storageKey = "vc.appearance.v1";
const presets: Record<Mode, Record<string, Palette>> = {
  dark: {
    Platinum: { background: "#0B0C0E", foreground: "#EEF2F6", accent: "#D4E0ED" },
    Graphite: { background: "#1B1C21", foreground: "#F5F7FA", accent: "#BEC9D6" },
    Black: { background: "#000000", foreground: "#FFFFFF", accent: "#FFFFFF" },
    "VT100 Phosphor": { background: "#07110A", foreground: "#D9F6E0", accent: "#4ADE80" },
    "Amber CRT": { background: "#140D06", foreground: "#F7E8D0", accent: "#F5A524" },
    "Lisp Machine": { background: "#14111D", foreground: "#F2EEFA", accent: "#C084FC" },
    Blueprint: { background: "#0B1B2E", foreground: "#EDF5FF", accent: "#38BDF8" },
    Gruvbox: { background: "#1D2021", foreground: "#F2E5BC", accent: "#FABD2F" },
    Solarized: { background: "#002B36", foreground: "#DFECEC", accent: "#2AA198" },
    "Tokyo Night": { background: "#1A1B26", foreground: "#E2E8FF", accent: "#7AA2F7" },
  },
  light: {
    Paper: { background: "#F7F9FB", foreground: "#181B21", accent: "#54677E" },
    Mist: { background: "#EEEEEE", foreground: "#181818", accent: "#228461" },
    White: { background: "#FFFFFF", foreground: "#101010", accent: "#222222" },
    "Punch Card": { background: "#F6EEDB", foreground: "#231B12", accent: "#9A3412" },
    "Xerox Alto": { background: "#F3F1EA", foreground: "#191815", accent: "#2563EB" },
    NeXTSTEP: { background: "#E8EAEE", foreground: "#14161A", accent: "#2B579A" },
    "Solarized Light": { background: "#FDF6E3", foreground: "#1E353B", accent: "#268BD2" },
    "Gruvbox Light": { background: "#FBF1C7", foreground: "#282828", accent: "#B57614" },
    "Nord Snow": { background: "#ECEFF4", foreground: "#242933", accent: "#3B6EA5" },
    "Blueprint Paper": { background: "#EEF5FC", foreground: "#0F243D", accent: "#0369A1" },
  },
};
const presetNotes: Record<Mode, Record<string, string>> = {
  dark: {
    Platinum: "VectoCode signature dark anodized steel.",
    Graphite: "Matte studio slate built for long focus sessions.",
    Black: "Pure OLED black with maximum monochrome clarity.",
    "VT100 Phosphor": "1978 Bell Labs & DEC green phosphor CRT where Unix took shape.",
    "Amber CRT": "1981 P3 warm amber terminal prized for zero-glare night sessions.",
    "Lisp Machine": "1980 MIT AI Lab & Symbolics console from the birth of symbolic AI.",
    Blueprint: "Architectural drafting navy and cyan for systems builders.",
    Gruvbox: "Retro-groove warm charcoal and golden ochre for marathon reviews.",
    Solarized: "2011 calibrated deep-teal lab palette built on color science.",
    "Tokyo Night": "Midnight indigo and neon sky loved by modern Neovim & AI builders.",
  },
  light: {
    Paper: "VectoCode crisp daylight studio paper.",
    Mist: "Quiet neutral grey paired with studio pine.",
    White: "Pure high-clarity ink on white.",
    "Punch Card": "1957 IBM 80-column manila card from Fortran and early AI.",
    "Xerox Alto": "1973 Xerox PARC putty screen where the GUI, mouse, and Smalltalk began.",
    NeXTSTEP: "1988 NeXT Cube silver-grey where the World Wide Web was written.",
    "Solarized Light": "2011 Ethan Schoonover’s warm sand and calibrated sky blue.",
    "Gruvbox Light": "Vintage parchment and warm ochre built for sunlit desks.",
    "Nord Snow": "2016 arctic frost and fjord blue for calm daylight minimalism.",
    "Blueprint Paper": "Clean daylight cyanotype sheet for drafting and architecture.",
  },
};
const customPresetNote = "Custom colors saved on this computer.";
const escHtml = (s: string) => s.replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
const fonts: Record<string, string> = {
  Inter: '"Inter Variable", Inter, "Segoe UI", system-ui, sans-serif',
  System: 'system-ui, -apple-system, "Segoe UI", sans-serif',
  Arial: "Arial, Helvetica, sans-serif",
  "Geist Mono": '"Geist Mono Variable", Geist, ui-monospace, monospace',
};
const accents: Record<string, string> = {
  Platinum: "#D4E0ED", Graphite: "#9DAAB9", Glacier: "#539CFD",
  Rose: "#F3A1BE", Lilac: "#CAB1F7", Mint: "#84DBB5", White: "#FFFFFF",
};
const validHex = (value: unknown): value is string => typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value);
const rgb = (value: string) => [1, 3, 5].map((i) => parseInt(value.slice(i, i + 2), 16));
const mix = (a: string, b: string, f: number) => {
  const end = rgb(b);
  return "#" + rgb(a).map((v, i) => Math.round(v * (1 - f) + end[i] * f).toString(16).padStart(2, "0")).join("");
};
function luminance(hex: string): number {
  const [r, g, b] = rgb(hex).map((v) => {
    const s = v / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return .2126 * r + .7152 * g + .0722 * b;
}
function ratio(a: string, b: string): number {
  const l = luminance(a), r = luminance(b);
  return (Math.max(l, r) + .05) / (Math.min(l, r) + .05);
}
function colorDist(a: string, b: string): number {
  const [r1, g1, b1] = rgb(a), [r2, g2, b2] = rgb(b);
  return Math.hypot(r1 - r2, g1 - g2, b1 - b2);
}
function ink(fill: string): string {
  return ratio("#FFFFFF", fill) > ratio("#000000", fill) ? "#FFFFFF" : "#000000";
}
function readable(start: string, surface: string, limit: number, target: string): string {
  for (let step = 0; step <= 40; step++) {
    const value = mix(start, target, step / 40);
    // Keep ink on the same side of every surface, even at mid-grey
    // where black and white can both pass on a single background.
    if ((luminance(value) > luminance(surface)) === (target === "#FFFFFF") &&
        ratio(value, surface) >= limit) return value;
  }
  return target;
}
function defaults(): Appearance {
  return { mode: "dark", dark: { ...presets.dark.Platinum }, light: { ...presets.light.Paper }, font: "Inter", size: 14, contrast: "default", steps: "default", reduced: false, seasonal: false };
}
function problem(value: Appearance, mode: Mode): string {
  const { background, foreground, accent } = value[mode];
  if (![background, foreground, accent].every(validHex)) return "Enter six hex digits for each color.";
  if ((luminance(background) > luminance(foreground)) !== (mode === "light")) {
    return "Use a " + (mode === "light" ? "lighter" : "darker") + " background for this mode.";
  }
  const required = value.contrast === "strong" ? 7 : 4.5;
  return ratio(background, foreground) < required ? "Increase the contrast between background and foreground to " + required + "∶1." : "";
}
function load(): Appearance | null {
  try {
    const raw = JSON.parse(localStorage.getItem(storageKey) || "null");
    if (!raw || !["dark", "light", "system"].includes(raw.mode) || !["strong","default"].includes(raw.contrast)
      || !["default","verbose"].includes(raw.steps) || typeof raw.font !== "string" || !Object.hasOwn(fonts,raw.font)
      || !Number.isInteger(raw.size) || raw.size < 13 || raw.size > 19
      || typeof raw.reduced !== "boolean" || typeof raw.seasonal !== "boolean" || problem(raw,"dark") || problem(raw,"light")) return null;
    if (!readingSizes.includes(raw.readingSize)) delete raw.readingSize;
    return raw;
  } catch { return null; }
}
let saved = load();
let mounted = false;
const systemLight = () => window.matchMedia("(prefers-color-scheme: light)");
const actualMode = (pref: Appearance): Mode => pref.mode === "system" ? (systemLight().matches ? "light" : "dark") : pref.mode;
export function showDetailedSteps(): boolean { return saved?.steps === "verbose"; }

function paletteVars(value: Appearance, mode: Mode): Record<string,string> {
  const p = value[mode];
  const dark = mode === "dark";
  const bg = p.background, text = p.foreground, accent = p.accent;
  const strong = value.contrast === "strong";
  const limit = strong ? 7 : 4.5;
  const surface = (factor: number) => {
    // Near the minimum contrast gradually reduce surface elevation to protect legibility.
    let candidate = mix(bg,text,factor);
    while (ratio(text,candidate) < limit && factor > 0) {
      factor = Math.max(0,factor-.01);
      candidate = mix(bg,text,factor);
    }
    return candidate;
  };
  const maxSurface = surface(.115);
  // Raw paint belongs on filled actions. Text, focus and selection marks
  // have to survive even a white accent on Paper or black on Black.
  const target = dark ? "#FFFFFF" : "#000000";
  const accentInk = readable(accent,maxSurface,limit,target);
  const control = readable(mix(bg,text,.46),maxSurface,3.1,target);
  // Steel Denim universal text selection — decoupled from theme accent with custom-surface guard.
  let highlight = dark
    ? (strong ? "#F8FAFC" : "#335A94")
    : (strong ? "#1E3A6D" : "#355B91");
  let highlightText = dark && strong ? "#090D16" : "#FFFFFF";
  const highlightCollides = dark
    ? (luminance(highlight) <= luminance(maxSurface) || ratio(highlight,maxSurface) < 1.55 || colorDist(highlight,bg) < 60)
    : (ratio(highlight,maxSurface) < 2.6 || ratio(highlight,bg) < 2.6);
  if (highlightCollides) {
    highlight = dark ? "#F8FAFC" : "#111827";
    highlightText = dark ? "#090D16" : "#FFFFFF";
  }
  const line = (factor: number) => mix(bg,text,factor + (strong ? .16 : 0));
  return {
    "--void":bg, "--canvas":bg, "--panel":surface(.035), "--right":surface(.028), "--tray":surface(.045),
    "--card":surface(.055), "--elevated":surface(.085), "--hover":maxSurface, "--composer":surface(.07),
    "--line":line(.12), "--line-2":line(.2), "--line-3":line(.32), "--text":text,
    "--vc-control":control, "--vc-highlight":highlight, "--vc-highlight-text":highlightText,
    "--vc-cta-bg":dark ? "#F2F4F7" : "#14171D",
    "--vc-cta-bg-hover":dark ? "#FFFFFF" : "#232833",
    "--vc-cta-fg":dark ? "#0B0C0E" : "#F7F9FB",
    "--vc-cta-border":dark ? "rgba(255, 255, 255, 0.85)" : "#14171D",
    "--vc-cta-bevel":dark ? "inset 0 1px 0 rgba(255, 255, 255, 0.95)" : "inset 0 1px 0 rgba(255, 255, 255, 0.16)",
    "--rail-title":readable(mix(bg,text,.91),maxSurface,limit,target),
    "--text-2":readable(mix(bg,text,strong ? .87 : dark ? .72 : .78),maxSurface,limit,target),
    "--text-3":readable(mix(bg,text,strong ? .79 : dark ? .6 : .68),maxSurface,limit,target),
    "--vc-accent":accent, "--vc-on-accent":ink(accent), "--vc-accent-ink":accentInk,
    "--vc-accent-edge":Math.min(ratio(accent,maxSurface),ratio(accent,bg)) >= 3 ? "transparent" : accentInk,
    "--blue":accentInk, "--vecto":accentInk,
    "--vecto-line":mix(bg,accentInk,.34), "--vecto-wash":mix(bg,accentInk,.075),
    "--green":readable(dark ? "#86CEA3" : "#16683F",maxSurface,limit,target),
    "--amber":readable(dark ? "#F2C97D" : "#8A5300",maxSurface,limit,target),
    "--red":readable(dark ? "#EA978E" : "#A23033",maxSurface,limit,target),
    "--font":fonts[value.font], "--vc-size":value.size+"px",
    "--vc-reading-size":(value.readingSize ?? value.size+1)+"px",
  };
}
function paint(target: HTMLElement, value: Appearance): void {
  const mode = actualMode(value);
  target.dataset.vcAppearance = mode;
  target.dataset.vcMotion = value.reduced ? "reduced" : "normal";
  const month = new Date().getMonth();
  const seasonal = ["❄","✿","☼","❧"][Math.floor(((month + 1) % 12) / 3)];
  target.style.setProperty("--vc-season",value.seasonal ? '"' + seasonal + '"' : "none");
  for (const [name, v] of Object.entries(paletteVars(value,mode))) target.style.setProperty(name,v);
}
function install(): void {
  const root = document.documentElement;
  if (saved) paint(root,saved);
  else if (root.dataset.vcAppearance) {
    delete root.dataset.vcAppearance;
    delete root.dataset.vcMotion;
    for (const key of [...Object.keys(paletteVars(defaults(),"dark")),"--vc-season"]) root.style.removeProperty(key);
  }
}
function clone(value: Appearance): Appearance {
  return { ...value, dark: { ...value.dark }, light: { ...value.light } };
}
type Draft = { value: Appearance; editing: Mode; reset: boolean; invalid: Map<string,string> };
let pending: Draft | undefined;
function draftFor(): Draft {
  let draft = pending;
  if (!draft) {
    const value = clone(saved ?? defaults());
    draft = { value, editing: actualMode(value), reset: false, invalid: new Map() };
    pending = draft;
  }
  return draft;
}
const opt = (value: string, label: string, selected: string) =>
  `<option value="${value}"${value === selected ? " selected" : ""}>${label}</option>`;
const select = (key:string,label:string,choices:Record<string,string>,selected:string) =>
  `<label class="vap-row"><span>${label}</span><select data-vap-field="${key}" aria-label="${label}">${Object.entries(choices).map(([k,n]) => opt(k,n,selected)).join("")}</select></label>`;
const title = (s:string) => s[0].toUpperCase() + s.slice(1);
function fieldProblem(d: Draft, mode: Mode, key: keyof Palette): string {
  const name = key === "accent" ? "highlight" : key;
  if (d.invalid.has(mode + "." + key)) {
    return `${title(mode)} theme ${name} needs six hex digits, for example #808080.`;
  }
  if (key === "accent") return "";
  const message = problem(d.value, mode);
  return message ? title(mode) + " theme. " + message : "";
}
function colorRow(key:keyof Palette, p:Palette, d:Draft) {
  const partial = d.invalid.get(d.editing + "." + key);
  const message = fieldProblem(d, d.editing, key);
  const fallback = "vap-error-" + key;
  const validation = message ? `aria-invalid="true" aria-describedby="${fallback}"` : "";
  const shown = (partial ?? p[key]).replaceAll("&","&amp;").replaceAll('"',"&quot;").replaceAll("<","&lt;").replaceAll(">","&gt;");
  const name = key === "accent" ? "Highlight" : title(key);
  return `<div class="vap-row"><span>${name}</span>${key === "accent" ? `<div class="vap-palette">${Object.entries(accents).map(([label,c]) =>
    `<button type="button" data-vap-swatch="${c}" aria-label="${label}" title="${label}" aria-pressed="${c === p.accent}" style="--chip:${c}"></button>`).join("")}</div>` : ""}
    <div class="vap-field"><input type="color" aria-label="${name} color" data-vap-color="${key}" value="${p[key]}" ${validation}>
    <input type="text" maxlength="7" spellcheck="false" aria-label="${name} hex" data-vap-hex="${key}" value="${shown}" ${validation}></div></div>
    <div class="vap-error" id="${fallback}" ${message?"":"hidden"}>${message}</div>`;
}
function presetName(mode:Mode,p:Palette): string {
  const bg = p.background.toUpperCase(), fg = p.foreground.toUpperCase(), ac = p.accent.toUpperCase();
  return Object.entries(presets[mode]).find(([,v]) => v.background===bg && v.foreground===fg && v.accent===ac)?.[0] ?? "Custom";
}
function presetNoteText(mode:Mode,name:string): string {
  return presetNotes[mode][name] ?? customPresetNote;
}
function preview(v:Appearance, mode:Mode): string {
  const vars = paletteVars(v,mode);
  const style = Object.entries({...vars,"--vc-season":v.seasonal ? "'❄'" : "none"}).map(([k,x]) => k+":"+x.replaceAll('"',"'")).join(";");
  return `<div class="vap-sample" style="${style}" data-vc-appearance="${mode}">
    <div class="vap-head"><b>Recover interrupted runs</b><span>Review</span></div>
    <div class="vap-thread">
      <div class="vap-bubble">Where did the build stop?</div>
      <div class="vap-steps">${v.steps === "verbose" ? "⌄" : "›"} &nbsp; Checked the last saved step</div>
      ${v.steps === "verbose" ? '<div class="vap-extra">Read the build log<br>Checked the working folder</div>' : ""}
      <p>The last saved step was running the desktop tests. Your edits are still in the original worktree.</p>
      <div class="vap-changes"><span>Review changes</span> <em>+12</em> <i>−1</i></div>
      <div class="vap-composer">Check again<span></span><div><span>＋ &nbsp; Team · Auto</span><b>↑</b></div></div>
    </div>
  </div>`;
}
function warning(d: Draft): string {
  const modes: Mode[] = [d.editing, d.editing === "dark" ? "light" : "dark"];
  return modes.map(mode => {
    for (const key of ["background", "foreground", "accent"] as const) {
      if (d.invalid.has(mode+"."+key)) return fieldProblem(d, mode, key);
    }
    return fieldProblem(d, mode, "background");
  }).filter(Boolean).join(" ");
}
function editor(d:Draft): string {
  const error = warning(d);
  const v = d.value, mode = d.editing, p = v[mode];
  const choose = (label:string) => `<button type="button" data-vap-mode="${label}" aria-pressed="${v.mode===label}"><span class="vap-thumbnail"><i></i><i></i><i></i></span><span>${title(label)}</span></button>`;
  const maps = (values:string[]) => Object.fromEntries(values.map(x=>[x,x]));
  const advanced = (name:"reduced"|"seasonal",label:string) =>
    `<div class="vap-row"><span>${label}</span><button type="button" role="switch" aria-label="${label}" aria-checked="${v[name]}" data-vap-switch="${name}"></button></div>`;
  const activePreset = presetName(mode,p);
  const presetGrid = `<div class="vap-presets-block"><div class="vap-presets" role="group" aria-label="${title(mode)} theme presets">${Object.entries(presets[mode]).map(([name,pal]) =>
    `<button type="button" data-vap-preset="${name}" aria-pressed="${name === activePreset}" title="${escHtml(presetNoteText(mode,name))}"><span class="vap-swatch" aria-hidden="true" style="--vp-bg:${pal.background};--vp-fg:${pal.foreground};--vp-ac:${pal.accent}"><i></i><i></i><i></i></span><span class="vap-preset-name">${name}</span></button>`).join("")}</div>
    <p class="vap-preset-note" data-vap-preset-note>${escHtml(presetNoteText(mode,activePreset))}</p></div>`;
  return `<div class="vap-grid"><div class="vap-form">
    <div class="vap-modes" role="group" aria-label="Color mode">${choose("system")}${choose("light")}${choose("dark")}</div>
    ${v.mode === "system" ? select("editing","Customize", {dark:"Dark theme",light:"Light theme"},mode) : ""}
    ${select("preset",title(mode)+" theme",maps([...Object.keys(presets[mode]),"Custom"]),activePreset)}
    ${presetGrid}
    ${select("contrast","Contrast",{default:"Default",strong:"Strong"},v.contrast)}
    ${colorRow("accent",p,d)}${colorRow("background",p,d)}${colorRow("foreground",p,d)}
    ${select("font","Interface font",maps(Object.keys(fonts)),v.font)}
    ${select("size","Text size",Object.fromEntries([13,14,15,16,17,18,19].map(x=>[String(x),x+" px"])),String(v.size))}
    ${select("readingSize","Chat text size",{"auto":"Automatic",...Object.fromEntries(readingSizes.map(x=>[String(x),x+" px"]))},String(v.readingSize ?? "auto"))}
    ${select("steps","Conversation steps",{default:"Default",verbose:"Verbose"},v.steps)}
    <details class="vap-advanced"><summary>Advanced</summary>${advanced("reduced","Reduce motion")}${advanced("seasonal","Seasonal touches")}
      <p>Seasonal touches add a small seasonal symbol beside the app name.</p></details>
    </div>
    <div class="vap-side">
      <div class="vap-title">Live preview <span>${title(mode)}</span></div>
      <div data-vap-preview>${preview(v,mode)}</div>
      <div class="vap-readout" data-vap-readout role="status" aria-live="polite" aria-atomic="true" ${error ? "data-error" : ""}>${error || contrastCopy(v,mode)}</div>
      <p class="vap-caption">Light and dark colors are saved separately on this computer. Highlights on text adapt for legibility.</p>
    </div>
  </div>
  <div class="vap-footer">
    <button type="button" data-vap-action="reset">Reset to defaults</button>
    <span data-vap-status role="status"></span>
    <button type="button" data-vap-action="cancel">Cancel</button>
    <button type="button" data-vap-action="apply" ${error ? "disabled" : ""}>Apply</button>
  </div>`;
}
function contrastCopy(v: Appearance, mode: Mode):string {
  const p = v[mode];
  return "Text contrast " + ratio(p.background,p.foreground).toFixed(1) + "∶1";
}
export function appearanceEditorHtml(): string {
  if (!document.querySelector(".vc-appearance")) pending = undefined;
  const draft = draftFor();
  return `<div class="vc-appearance" data-testid="appearance-editor" aria-label="Appearance on this computer" role="region">${editor(draft)}</div>`;
}
function sync(root:HTMLElement,d:Draft,message=""):void {
  const v = d.value;
  const mode = d.editing;
  const p = v[mode];
  const error = warning(d);
  const readout = root.querySelector<HTMLElement>("[data-vap-readout]")!;
  readout.textContent = error || contrastCopy(v,mode);
  readout.toggleAttribute("data-error",Boolean(error));
  const apply = root.querySelector<HTMLButtonElement>('[data-vap-action="apply"]')!;
  apply.disabled = !!error;
  root.querySelector<HTMLElement>("[data-vap-status]")!.textContent = message || (error ? "Check colors" : "");
  if (![...d.invalid.keys()].some(key=>key.startsWith(mode+".")) && !problem(v,mode)) {
    root.querySelector<HTMLElement>("[data-vap-preview]")!.innerHTML = preview(v,mode);
  }
  root.querySelectorAll<HTMLInputElement>("[data-vap-color],[data-vap-hex]").forEach(input=>{
    const key = (input.dataset.vapColor ?? input.dataset.vapHex) as keyof Palette;
    const issue = fieldProblem(d, mode, key);
    const explanation = root.querySelector<HTMLElement>("#vap-error-" + key)!;
    explanation.hidden = !issue;
    explanation.textContent = issue;
    if (issue) {
      input.setAttribute("aria-invalid","true");
      input.setAttribute("aria-describedby",explanation.id);
    } else {
      input.removeAttribute("aria-invalid");
      input.removeAttribute("aria-describedby");
    }
    if (input !== document.activeElement && !d.invalid.has(mode+"."+key)) input.value = p[key];
  });
  const activePreset = presetName(mode,p);
  root.querySelectorAll<HTMLElement>("[data-vap-swatch]").forEach(el=>el.setAttribute("aria-pressed",String(el.dataset.vapSwatch===p.accent)));
  root.querySelector<HTMLSelectElement>('[data-vap-field="preset"]')!.value = activePreset;
  root.querySelectorAll<HTMLElement>("[data-vap-preset]").forEach(el=>el.setAttribute("aria-pressed",String(el.dataset.vapPreset===activePreset)));
  const note = root.querySelector<HTMLElement>("[data-vap-preset-note]");
  if (note) note.textContent = presetNoteText(mode,activePreset);
}
function handleInput(e:Event) {
  const el=e.target;
  if (!(el instanceof HTMLInputElement || el instanceof HTMLSelectElement)) return;
  const root = el.closest<HTMLElement>(".vc-appearance");
  if (!root) return;
  const d = draftFor();
  const field = el.dataset.vapField;
  const key = (el.dataset.vapColor ?? el.dataset.vapHex) as keyof Palette;
  d.reset = false;
  if (key) {
    const value = el.value.trim().toUpperCase().replace(/^#?/,"#");
    if(validHex(value)) {
      d.value[d.editing][key] = value;
      d.invalid.delete(d.editing+"."+key);
    } else d.invalid.set(d.editing+"."+key,el.value);
  } else if(field === "preset") {
    const p = presets[d.editing][el.value];
    if (!p) { el.value = presetName(d.editing,d.value[d.editing]); root.querySelector<HTMLInputElement>("[data-vap-hex=accent]")?.focus(); return; }
    d.value[d.editing] = { ...p };
    for (const key of d.invalid.keys()) if(key.startsWith(d.editing+".")) d.invalid.delete(key);
  } else if(field === "editing") {
    d.editing = el.value as Mode;
    root.innerHTML = editor(d);
    root.querySelector<HTMLElement>("[data-vap-field=editing]")?.focus();
  } else if (field === "font") d.value.font = el.value;
  else if (field === "size") d.value.size = Number(el.value);
  else if (field === "readingSize") d.value.readingSize = readingSizes.find(size=>String(size)===el.value);
  else if (field === "steps") d.value.steps = el.value as Appearance["steps"];
  else if (field === "contrast") d.value.contrast = el.value as Appearance["contrast"];
  sync(root,d);
}
function handleClick(e:MouseEvent) {
  const button = (e.target as Element)?.closest<HTMLButtonElement>(".vc-appearance button");
  const root = button?.closest<HTMLElement>(".vc-appearance");
  if (!button || !root) return;
  const d = draftFor();
  const { vapSwatch, vapMode, vapSwitch, vapAction, vapPreset } = button.dataset;
  let message = "";
  if (vapAction === "reset" || vapAction === "cancel") {
    d.reset = vapAction === "reset";
    d.value = clone(d.reset ? defaults() : (saved ?? defaults()));
    d.editing = actualMode(d.value);
    d.invalid.clear();
    root.innerHTML = editor(d);
    message = d.reset ? "Apply to restore defaults." : "Changes canceled.";
    root.querySelector<HTMLElement>("[data-vap-action="+vapAction+"]")?.focus();
  } else if (vapAction === "apply") {
    if (warning(d)) return;
    try {
      if (d.reset) localStorage.removeItem(storageKey);
      else localStorage.setItem(storageKey,JSON.stringify(d.value));
    } catch {
      sync(root,d,"Couldn’t save. Try again.");
      return;
    }
    saved = d.reset ? null : clone(d.value);
    d.reset = false;
    install();
    message = "Saved on this computer.";
    document.dispatchEvent(new CustomEvent("vc-appearance-applied"));
  } else {
    d.reset = false;
    if (vapMode) {
      d.value.mode = vapMode as Appearance["mode"];
      d.editing = actualMode(d.value);
      root.innerHTML = editor(d);
      root.querySelector<HTMLElement>("[data-vap-mode="+vapMode+"]")?.focus();
    } else if (vapPreset && Object.hasOwn(presets[d.editing], vapPreset)) {
      d.value[d.editing] = { ...presets[d.editing][vapPreset] };
      for (const key of d.invalid.keys()) if(key.startsWith(d.editing+".")) d.invalid.delete(key);
    } else if (vapSwatch) {
      d.value[d.editing].accent = vapSwatch;
      d.invalid.delete(d.editing+".accent");
      root.querySelector("[data-vap-hex=accent]")?.removeAttribute("aria-invalid");
    } else if (vapSwitch === "seasonal" || vapSwitch === "reduced") {
      d.value[vapSwitch] = !d.value[vapSwitch];
      button.setAttribute("aria-checked",String(d.value[vapSwitch]));
    }
  }
  sync(root,d,message);
}
export function initializeAppearance():void {
  if (mounted) return;
  mounted = true;
  install();
  document.addEventListener("input",handleInput);
  document.addEventListener("click",handleClick);
  systemLight().addEventListener("change",()=>{ if (saved?.mode === "system") install(); });
  window.addEventListener("storage", e=> {
    if (e.key === storageKey || e.key === null) { saved=load(); install(); }
  });
}
