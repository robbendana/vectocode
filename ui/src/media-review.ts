import { acts } from "./actions";
import { ApiError, post } from "./api";
import { ensureTaskThread, focusPrompt } from "./composer";
import { $, esc, icon } from "./dom";
import { translated as tr } from "./i18n";
import { confirmBox } from "./overlays";
import { workOwner } from "./modes";
import { activeThread, selectedWorktree, state, toast } from "./state";
import { checkMediaTarget, clipLabel, clipTime, countLabel, mediaRoute, MAX_FRAMES, MAX_SPEECH, selectionText, stageSelection,
  validImage, validTime, type ClipFrame, type MediaSelection, type SpeechClip } from "./media-share";
import "./media-review.css";

interface ClipResult {
  path: string; sourceVersion: string; startSec: number; endSec: number; nextStartSec: number | null; durationSeconds: number;
  keyframes: ClipFrame[]; transcriptSegments: SpeechClip[]; transcriptStatus: string; warnings: string[];
}
interface ClipSession {
  owner: string; projectId: string; wt: string; path: string; video: boolean;
  start: number; span: number; samples: number; transcribe: boolean;
  busy: boolean; staging: boolean; error: string; changed: boolean;
  selection: MediaSelection; result?: ClipResult;
}
let session: ClipSession | undefined;
const emptySelection = (): MediaSelection => ({ frames: [], segments: [] });
export function resetMediaReview() { session = undefined; }
const current = (s: ClipSession) => session === s && s.owner === workOwner();
const sameCopy = (s: ClipSession) => s.wt === (selectedWorktree()?.name ?? state.worktree);
const busy = (s: ClipSession) => s.busy || s.staging;
const disabled = (yes: boolean) => yes ? "disabled" : "";
const status: Record<string, string> = {
  ready: "Speech times mark clip boundaries. Verify names and wording against the recording.",
  no_audio: "This file has no audio track.", disabled: "Transcription is off.",
  silent: "No speech detected in this clip.", unavailable: "Transcription unavailable. Check local speech setup and retry.",
};

export function mediaReview(path: string, wt: string, video: boolean) {
  if (!session || !current(session) || session.wt !== wt || session.path !== path) {
    session = { owner: workOwner(), projectId: state.projectId ?? "", wt, path, video, start: 0, span: 30, samples: 6,
      transcribe: true, busy: false, staging: false, error: "", changed: false, selection: emptySelection() };
  }
  return `<section class="media-review" aria-label="Review recording">${render(session)}</section>`;
}

function render(s: ClipSession) {
  if (state.demo) return "<p>Open a recording in a connected project to extract frames and speech.</p>";
  const r = s.result, sel = s.selection;
  const blocked = busy(s) || s.changed;
  const choose = (values: number[], selected: number) => values.map(v => `<option ${v === selected ? "selected" : ""}>${v}</option>`).join("");
  const timeButton = (time: number, label: string) => `<button class="clip-time" data-act="media-seek" data-sec="${time}"
    title="Seek in recording">${icon("clock", 13)} ${esc(label)}</button>`;
  const selected = sel.frames.length + sel.segments.length;
  return `<header><b>Review recording</b><small>${r ? clipTime(r.durationSeconds) : tr("On this computer")}</small></header>
    <p>Read one clip at a time. Nothing is shared until you choose what to send.</p>
    <div class="clip-controls">
      <label><span>Start (s)</span><input id="media-start" type="number" min="0" step="any" value="${s.start}" required ${disabled(blocked)}></label>
      <label><span>Length (s)</span><select id="media-span" ${disabled(blocked)}>${choose([10,15,30,60,90],s.span)}</select></label>
      ${s.video ? `<label><span>Frames</span><select id="media-samples" ${disabled(blocked)}>${choose([1,2,4,6,8,12],s.samples)}</select></label>` : ""}
    </div>
    <label class="clip-speech"><input id="media-transcribe" type="checkbox" ${s.transcribe ? "checked" : ""} ${disabled(blocked)}> <span>Transcribe locally</span></label>
    <div class="clip-actions">
      <button class="btn-sec btn-sm" data-act="media-window" data-id="position" ${disabled(blocked)}>Use playhead</button>
      <button class="btn-cta btn-sm" data-testid="media-extract" data-act="media-extract" ${disabled(blocked)}>${s.busy ? "Reading clip…" : s.error ? "Retry" : "Read clip"}</button>
    </div>
    <div role="status" class="clip-status">${s.busy ? tr("Extracting on this computer…") : ""}</div>
    ${s.error ? `<p role="alert" class="clip-error">${esc(tr(s.error))}</p>` : ""}
    ${s.changed ? '<button class="btn-sec btn-sm" data-act="media-reset">Reload recording</button>' : ""}
    ${r ? `<div data-testid="media-extract-result" class="clip-result">
      <div class="clip-nav">
        <button data-act="media-window" data-id="previous" aria-label="Previous clip" title="Previous clip" ${disabled(blocked || !r.startSec)}>${icon("back", 16)}</button>
        <b>${clipTime(r.startSec)} – ${clipTime(r.endSec)}</b>
        <button data-act="media-window" data-id="next" aria-label="Next clip" title="Next clip" ${disabled(blocked || r.nextStartSec == null)}>${icon("forward",16)}</button>
      </div>
      ${s.video ? `<div class="media-preview-grid">${r.keyframes.map((frame, index) => {
        const used = sel.frames.some(f => f.timestampSec === frame.timestampSec);
        return `<figure><button class="clip-frame" aria-pressed="${used}" aria-label="${tr("Select frame")} ${clipTime(frame.timestampSec)}" data-act="media-toggle"
          data-id="frame" data-index="${index}" ${disabled(blocked)}><img src="${esc(frame.dataUrl)}" alt="${clipTime(frame.timestampSec)}">
          <span>${used ? icon("check", 14) : icon("plus",14)}</span></button>${timeButton(frame.timestampSec,clipTime(frame.timestampSec))}</figure>`;
      }).join("") || "<p>No frame was decoded.</p>"}</div>` : ""}
      <div class="clip-lines"><b>Timed speech</b><p>${esc(tr(status[r.transcriptStatus] ?? status.unavailable))}</p>
      ${r.transcriptSegments.map((line,index) => `<div class="clip-segment">${timeButton(line.startSec, clipLabel(line))}
        <button data-act="media-toggle" data-id="segment" data-index="${index}" aria-pressed="${sel.segments.some(t => clipLabel(t) === clipLabel(line))}"
          ${disabled(blocked)}><span translate="no">${esc(line.text)}</span>${icon("check",15)}</button></div>`).join("")}</div>
      ${(r.warnings ?? []).map(note => `<p class="clip-error">${esc(note)}</p>`).join("")}
    </div>` : ""}
    ${r || selected ? `<div class="clip-selection">
      <header><b>${esc(countLabel(sel) || tr("Select frames or speech"))}</b>${selected ? '<button class="btn-ghost btn-sm" data-act="media-clear">Clear selection</button>' : ""}</header>
      <p>Up to four frames and 6,000 characters of speech. Only supported models can receive images.</p>
      ${selected ? `<div class="clip-tags">${[...sel.frames, ...sel.segments].map((item,index) => {
        const stamp = "timestampSec" in item ? clipTime(item.timestampSec) : clipLabel(item);
        return `<button data-act="media-drop" data-index="${index}" aria-label="${tr("Remove")} ${stamp}" ${disabled(blocked)}>${stamp} ${icon("x",12)}</button>`;
      }).join("")}</div>
      <small>${esc(activeThread()?.title || tr("New chat"))} · ${esc(state.model)} · ${esc(s.wt)}</small>
      ${!sameCopy(s) ? '<p class="clip-error">Select this worktree to attach the file.</p>' : ""}
      <button class="btn-cta btn-sm" data-act="media-stage" ${disabled(blocked || !sameCopy(s))}>${s.staging ? "Checking…" : "Add selection to chat"}</button>
      <p>Review before sending. Reloading clears media selections.</p>` : ""}</div>` : ""}`;
}

function paint(s: ClipSession) {
  if (!current(s)) return;
  const view = $(".media-review");
  if (!view) return;
  const active = document.activeElement as HTMLElement;
  const focus = view.contains(active) ? active : null;
  view.innerHTML = render(s);
  if (focus) {
    const match = Array.from(view.querySelectorAll<HTMLElement>("button,input,select")).find(b =>
      b.id === focus.id && b.dataset.act === focus.dataset.act && b.dataset.id === focus.dataset.id && b.dataset.index === focus.dataset.index);
    match?.focus({ preventScroll: true });
  }
}

function readFields(s: ClipSession) {
  const start = $<HTMLInputElement>("#media-start");
  if (!start || !start.reportValidity()) return false;
  s.start = start.valueAsNumber;
  s.span = Number($<HTMLSelectElement>("#media-span")!.value);
  s.samples = Number($<HTMLSelectElement>("#media-samples")?.value ?? 1);
  s.transcribe = $<HTMLInputElement>("#media-transcribe")!.checked;
  return true;
}

export async function extractClip(where = "start") {
  const s = session;
  if (!s || !current(s) || busy(s) || s.changed || state.demo || !readFields(s)) return;
  if (where === "previous") s.start = Math.max(0, (s.result?.startSec ?? 0) - s.span);
  if (where === "next") {
    if (s.result?.nextStartSec == null) return;
    s.start = s.result.nextStartSec;
  }
  if (where === "position") {
    const player = $<HTMLMediaElement>(".media-card :is(video,audio)");
    if (!player || !validTime(player.currentTime)) return;
    s.start = Number(player.currentTime.toFixed(3));
    paint(s); return;
  }
  const before = s.result?.sourceVersion;
  s.busy = true; s.error = ""; paint(s);
  try {
    const r = await post<ClipResult>("/api/media/extract", { projectId: s.projectId, worktree: s.wt, path: s.path,
      startSec: s.start, windowSec: s.span, maxFrames: s.samples, transcribe: s.transcribe,
      ...(before ? { sourceVersion: before } : {}) });
    if (!current(s)) return;
    if (before && r?.sourceVersion !== before) throw new ApiError(tr("The recording changed."), 409, "review_changed");
    if (!r?.sourceVersion || r.path !== s.path || r.startSec !== s.start || !validTime(r.durationSeconds) ||
        !(r.endSec > r.startSec && r.endSec <= Math.min(r.durationSeconds, s.start + s.span + .001)) ||
        (r.nextStartSec != null && r.nextStartSec !== r.endSec) ||
        !Array.isArray(r.keyframes) || r.keyframes.length > s.samples || r.keyframes.some(frame =>
          !validImage(frame.dataUrl) || !validTime(frame.timestampSec) || frame.timestampSec < r.startSec || frame.timestampSec > r.endSec) ||
        !Array.isArray(r.transcriptSegments) || r.transcriptSegments.some(t => !s.transcribe || !validTime(t.startSec) ||
          !validTime(t.endSec) || t.endSec < t.startSec || t.startSec < r.startSec || t.endSec > r.endSec + .001 || typeof t.text !== "string"))
      throw new Error("The engine could not verify this clip. Retry extraction.");
    s.result = r;
  } catch (e) {
    if (!current(s)) return;
    if (e instanceof ApiError && e.status === 409) {
      s.result = undefined; s.selection = emptySelection(); s.changed = true;
      s.error = "The recording changed. Selections were cleared. Reload to start again.";
    } else s.error = (e as Error).message;
  } finally { s.busy = false; paint(s); }
}

function toggleItem(s: ClipSession, kind: string, index: number) {
  if (!s.result || busy(s)) return;
  const sel = s.selection;
  if (kind === "frame") {
    const item = s.result.keyframes[index]; if (!item) return;
    const existing = sel.frames.findIndex(f => f.timestampSec === item.timestampSec);
    if (existing >= 0) sel.frames.splice(existing, 1);
    else {
      if (sel.frames.length >= MAX_FRAMES) { toast("Select up to four frames.", true); return; }
      sel.frames.push(item); sel.frames.sort((a,b) => a.timestampSec - b.timestampSec);
    }
  } else {
    const item = s.result.transcriptSegments[index]; if (!item) return;
    const existing = sel.segments.findIndex(t => clipLabel(t) === clipLabel(item));
    if (existing >= 0) sel.segments.splice(existing,1);
    else {
      if (selectionText({ ...sel, segments: [...sel.segments, item] }).length > MAX_SPEECH) { toast("Choose a shorter speech excerpt.", true); return; }
      sel.segments.push(item); sel.segments.sort((a,b) => a.startSec - b.startSec);
    }
  }
  s.error = ""; readFields(s); paint(s);
}

async function stage(s: ClipSession) {
  if (!current(s) || !sameCopy(s) || busy(s) || state.demo || s.changed) return;
  const selected = s.selection;
  if (!selected.frames.length && !selected.segments.length) return;
  const initial = mediaRoute();
  s.staging = true; s.error = ""; paint(s);
  try {
    if (!state.threadId) {
      if (state.gear !== "Quick") throw new Error("Choose VectoSpark in an idle chat for this working copy.");
      if (!await confirmBox(tr("Create a chat for this selection?"), tr("You can inspect the selection before sending anything."), tr("Create chat")) ||
          !current(s) || mediaRoute() !== initial) return;
      if (!await ensureTaskThread(tr("Review recording"))) return;
      if (session?.path !== s.path || state.projectId !== s.projectId || !sameCopy(s)) return;
      s.owner = workOwner(); session = s;
    }
    const route = mediaRoute();
    const capability = await checkMediaTarget(selected);
    if (!current(s) || route !== mediaRoute() || s.selection !== selected || !stageSelection(selected, capability)) return;
    s.selection = emptySelection();
    toast("Added to your draft. Review before sending.");
    if (window.matchMedia("(max-width: 860px)").matches) document.body.classList.remove("m-rp");
    if (!state.rpExpanded) focusPrompt();
  } catch (e) { if (current(s)) s.error = (e as Error).message; }
  finally { s.staging = false; paint(s); }
}

export function initMediaReview() {
  acts["media-window"] = b => extractClip(b.dataset.id);
  acts["media-seek"] = b => {
    const player = $<HTMLMediaElement>(".media-card :is(video,audio)");
    if (!player || !session || !current(session)) return;
    const time = Number(b.dataset.sec);
    if (!validTime(time)) return;
    try {
      player.currentTime = time;
      player.scrollIntoView({ block: "nearest" });
      player.focus({ preventScroll: true });
      if (player.error) toast("Playback is unavailable for this format. You can still inspect decoded frames.", true);
    } catch { toast("Playback is unavailable for this format. You can still inspect decoded frames.", true); }
  };
  acts["media-toggle"] = b => { if (session && current(session)) toggleItem(session, b.dataset.id!, Number(b.dataset.index)); };
  acts["media-clear"] = () => {
    if (!session || busy(session)) return;
    session.selection = emptySelection(); session.error = ""; paint(session);
  };
  acts["media-drop"] = b => {
    if (!session || busy(session)) return;
    const index = Number(b.dataset.index), { frames, segments } = session.selection;
    if (index < frames.length) frames.splice(index,1);
    else segments.splice(index - frames.length,1);
    session.error = ""; paint(session);
  };
  acts["media-stage"] = async () => { if (session) await stage(session); };
  acts["media-reset"] = () => {
    const s = session;
    if (!s?.changed || !current(s)) return;
    const original = Array.from(document.querySelectorAll<HTMLElement>('[data-act="tree-file"]')).find(b => b.dataset.path === s.path && b.dataset.wt === s.wt);
    if (original) original.click();
    else toast("Reopen the recording from the file tree.", true);
  };
}
