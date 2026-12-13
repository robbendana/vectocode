import { get, q } from "./api";
import { selectedProvider } from "./chat-context";
import { esc } from "./dom";
import { translated as tr } from "./i18n";
import { modeOptions, workOwner } from "./modes";
import { confirmBox } from "./overlays";
import { activeProject, activeThread, emit, inProject, missingWorktree, state, toast } from "./state";

export interface ClipFrame { timestampSec: number; dataUrl: string }
export interface SpeechClip { startSec: number; endSec: number; text: string }
export interface MediaSelection { frames: ClipFrame[]; segments: SpeechClip[] }
interface Capability {
  supported: boolean; provider: string; model: string; gear: string; reason: string;
  delivery: string | null; destination: string; simulated?: boolean;
  maxFrames: number; maxBytesPerFrame: number; maxDimension: number;
}
type Chip = typeof state.chips[number];
interface Snapshot extends MediaSelection { owner: string; route: string; destination?: string }

// Keep JPEGs and speech in this tab's memory. Draft chips hold a short summary,
// never a media URL, a path, speech or credentials. Removing a chip releases its
// snapshot once the current send finishes.
const selections = new WeakMap<Chip, Snapshot>();
export const MAX_FRAMES = 4;
export const MAX_SPEECH = 6000;
export const validImage = (url: unknown): url is string => typeof url === "string" &&
  url.length <= 436932 && /^data:image\/jpeg;base64,[A-Za-z0-9+/]+={0,2}$/.test(url);
export const validTime = (n: number) => Number.isFinite(n) && n >= 0;
export function clipTime(seconds: number): string {
  if (!validTime(seconds)) return "—";
  const total = Math.round(seconds * 1000);
  const s = Math.floor(total / 1000);
  const digits = (n: number) => String(n).padStart(2, "0");
  return (s >= 3600 ? digits(Math.floor(s / 3600)) + ":" : "") + digits(Math.floor(s / 60) % 60) + ":" +
    digits(s % 60) + (total % 1000 ? "." + String(total % 1000).padStart(3, "0").replace(/0+$/, "") : "");
}
export const clipLabel = (s: SpeechClip) => clipTime(s.startSec) + "–" + clipTime(s.endSec);
const providerId = () => {
  if (/^(local|ollama):/i.test(state.model)) return "local";
  const provider = selectedProvider();
  return provider === "ollama" ? "local" : provider;
};
export const mediaRoute = () => JSON.stringify([workOwner(), state.gear, providerId(), state.model, state.effort, state.shield]);
function routeReady() {
  const t = activeThread();
  return !state.demo && !!activeProject() && !activeProject()?.archived && !!t && !t.archived &&
    inProject(t.projectId) && (t.worktree || "main") === state.worktree && !missingWorktree() &&
    !state.busy && t.status !== "running" && state.gear === "Quick";
}
export const selectionText = (s: MediaSelection) => s.segments.map(c => "[" + clipLabel(c) + "] " + c.text).join("\n");
export const countLabel = (s: MediaSelection) => [s.frames.length ? s.frames.length + " " + tr(s.frames.length === 1 ? "frame" : "frames") : "",
  s.segments.length ? s.segments.length + " " + tr(s.segments.length === 1 ? "speech clip" : "speech clips") : ""].filter(Boolean).join(" · ");

export async function checkMediaTarget(selection: MediaSelection): Promise<Capability | undefined> {
  if (!routeReady()) throw new Error("Choose VectoSpark in an idle chat for this working copy.");
  const route = mediaRoute();
  const { threadId, model, gear } = state;
  const provider = providerId();
  if (!provider || !model) throw new Error("Choose a model with one known provider before adding media.");
  if (!selection.frames.length) return;
  const capability = await get<Capability>(`/api/threads/${encodeURIComponent(threadId!)}/media-capability${q({ provider, model, gear })}`);
  if (route !== mediaRoute() || !routeReady()) throw new Error("The media destination changed. Check the chat and model again.");
  if (!capability?.supported) throw new Error(capability?.reason || "This model cannot receive images. Select speech alone or choose another model.");
  if (capability.provider !== provider || capability.model !== model || capability.gear !== gear ||
      !capability.delivery || !capability.destination || !Number.isInteger(capability.maxFrames) ||
      !Number.isInteger(capability.maxBytesPerFrame) || !Number.isInteger(capability.maxDimension)) {
    throw new Error("Could not verify image delivery for this model.");
  }
  if (selection.frames.length > Math.min(MAX_FRAMES, capability.maxFrames)) throw new Error("Select fewer frames for this model.");
  for (const frame of selection.frames) {
    const data = frame.dataUrl;
    if (!validImage(data) || !validTime(frame.timestampSec) || frame.timestampSec > 31536000 ||
        ((data.length - 23) * 3 / 4 - (data.endsWith("==") ? 2 : data.endsWith("=") ? 1 : 0)) > capability.maxBytesPerFrame) {
      throw new Error("A selected image exceeds the model’s limits. Choose a different frame.");
    }
    const image = new Image();
    image.src = data;
    try { await image.decode(); } catch { throw new Error("A frame could not be decoded. Extract the clip again."); }
    if (Math.max(image.naturalWidth, image.naturalHeight) > capability.maxDimension) throw new Error("A selected image exceeds the model’s limits. Choose a different frame.");
  }
  return capability;
}

export function stageSelection(selection: MediaSelection, capability?: Capability) {
  if (!routeReady() || (!selection.frames.length && !selection.segments.length) ||
      (selection.frames.length && !capability) || selectionText(selection).length > MAX_SPEECH) return false;
  if (state.chips.some(c => c.kind === "media")) {
    throw new Error("Remove the previous media selection from your draft first.");
  }
  const label = countLabel(selection);
  const chip = { kind: "media", value: label, label };
  selections.set(chip, { ...selection, owner: workOwner(), route: mediaRoute(), destination: capability?.destination });
  state.chips.push(chip);
  emit("composer");
  return true;
}

// Chromium attaches an ICC profile even to fresh sRGB canvases. Omit only
// those tagged APP2 segments. The server still validates the full JPEG.
export function canvasJpeg(canvas: HTMLCanvasElement, quality: number) {
  const jpeg = canvas.toDataURL("image/jpeg", quality);
  if (!validImage(jpeg)) return "";
  const raw = atob(jpeg.slice(23));
  if (!raw.startsWith("\xff\xd8")) return "";
  let start = 0;
  let output = "";
  for (let pos = 2; pos + 4 <= raw.length;) {
    if (raw.charCodeAt(pos) !== 255) return "";
    const type = raw.charCodeAt(pos + 1);
    if (type === 0xda) return start ? "data:image/jpeg;base64," + btoa(output + raw.slice(start)) : jpeg;
    const len = raw.charCodeAt(pos + 2) * 256 + raw.charCodeAt(pos + 3);
    const end = pos + 2 + len;
    if (len < 2 || end > raw.length) return "";
    if (type === 0xe2 && raw.startsWith("ICC_PROFILE\0", pos + 4)) {
      output += raw.slice(start, pos);
      start = end;
    }
    pos = end;
  }
  return "";
}

// A decoder may add comments or other metadata. Draw only the visible pixels
// onto a fresh canvas and show the exact baseline JPEG in the confirmation.
async function reviewImage(frame: ClipFrame, cap: Capability): Promise<ClipFrame> {
  const img = new Image();
  img.src = frame.dataUrl;
  await img.decode();
  const canvas = document.createElement("canvas");
  canvas.width = img.naturalWidth;
  canvas.height = img.naturalHeight;
  const ctx = canvas.getContext("2d", { alpha: false });
  if (!ctx) throw new Error("A frame could not be decoded. Extract the clip again.");
  ctx.drawImage(img, 0, 0);
  for (const quality of [.92, .82, .72]) {
    const dataUrl = canvasJpeg(canvas, quality);
    if (validImage(dataUrl) && (dataUrl.length - 23) * 3 / 4 <= cap.maxBytesPerFrame)
      return { dataUrl, timestampSec: frame.timestampSec };
  }
  throw new Error("A selected image exceeds the model’s limits. Choose a different frame.");
}

// Fail closed. No background steering, fallback to plain messages or later
// substitution of another provider is allowed for a reviewed selection.
export async function prepareMediaSend(chips: Chip[], prompt: string, photos?:{selection:MediaSelection;capability:Capability}) {
  const chip = chips.find(c => c.kind === "media");
  const selected = photos ? {...photos.selection,owner:workOwner(),route:mediaRoute(),destination:photos.capability.destination} : chip && selections.get(chip);
  if (!selected || (!photos && (!chip || chips.length !== 1)) || selected.owner !== workOwner() || selected.route !== mediaRoute()) {
    toast("Send this media selection alone, from its original chat, model and working copy.", true); return null;
  }
  if (modeOptions().independentReview) {
    toast("Turn off independent review before sharing media with one model.", true); return null;
  }
  const current = () => routeReady() && mediaRoute() === selected.route && state.chips.length === chips.length && chips.every((c,i)=>state.chips[i]===c);
  try {
    const c = await checkMediaTarget(selected);
    if (!current() || c?.destination !== selected.destination) throw new Error("The media destination changed. Check the chat and model again.");
    const { projectId, threadId, worktree, model } = state;
    const provider = providerId();
    const timed = selectionText(selected);
    const frames = await Promise.all(selected.frames.map(frame => reviewImage(frame, c!)));
    if (!current()) throw new Error("The media destination changed. Check the chat and model again.");
    const payload = frames.length ? { provider, mediaFrames: frames,
      mediaApproval: { projectId, threadId, worktree, provider, model, destination: c!.destination, confirmed: true } } :
      provider ? { provider } : {};
    const content = [prompt, timed ? tr("Selected speech excerpts") + "\n" + timed : ""].filter(Boolean).join("\n\n");
    const preview = document.createElement("div");
    preview.className = "media-confirm";
    preview.tabIndex = 0;
    const caption=(frame:ClipFrame,i:number)=>photos ? esc(chips[i].label) : clipTime(frame.timestampSec);
    preview.innerHTML = `<div class="media-target"><b>${esc(activeProject()?.name)} · ${esc(activeThread()?.title)} · ${esc(worktree)}</b>
      <div>${esc([model, provider, c?.destination !== provider ? c?.destination : null].filter(Boolean).join(" · "))}</div></div>
      ${c?.simulated ? "<b>Test adapter. No inference.</b>" : ""}
      <p>${photos?frames.length+(frames.length===1?" image":" images"):esc(countLabel(selected))}</p>
      ${frames.length ? `<div class="media-preview-grid">${frames.map((frame,i) => `<figure><img alt="${caption(frame,i)}" src="${esc(frame.dataUrl)}"><figcaption class="ell">${caption(frame,i)}</figcaption></figure>`).join("")}</div>` : ""}
      <div class="media-quote" translate="no">${esc(content)}</div>`;
    const consent = await confirmBox(photos?"Send these images?":tr("Send this selection?"),
      tr("Only the displayed content is attached. The provider or its command-line tool may retain inputs according to its settings."),
      tr("Send selection"), preview);
    if (!consent) return null;
    if (!current()) throw new Error("The media destination changed. Check the chat and model again.");
    return { payload, content };
  } catch (error) { toast(tr((error as Error).message), true); return null; }
}
