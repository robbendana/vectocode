import { ApiError, post, put, tryGet } from "../api";
import { audioArbiter, type AudioLease } from "../audio-arbiter";
import { esc, icon } from "../dom";
import { getLang } from "../i18n";
import { localEngine, localSpeaker, localVoiceHtml } from "../local-voice";
import { emit, state } from "../state";
import { syncVoiceReadiness, voiceReadinessHtml } from "../voice-readiness";
import {
  PROVIDERS,
  SPEAKERS,
  SPEED_PRESETS,
  spdPct,
  spdText,
  type PlaybackChoice,
  type Provider,
  type VoiceCatalog,
  type VoiceConfig,
  type VoiceOption,
} from "./types";

export interface CatalogHost {
  cfg(): VoiceConfig | null;
  active(): boolean;
  starting(): boolean;
  ownsCall(): boolean;
  activeSpeaker(): string | null | undefined;
  bridgeTransport(): string;
  isRealtimeTransport(): boolean;
  voiceRoute(): string;
  stateLabel(): string;
  micMuted(): boolean;
  speedPop(): boolean;
  paint(): void;
}

type VoiceTab = "featured" | "favorites" | "all";

interface VoiceBrowserData {
  allVoices: VoiceOption[];
  languages: { code: string; label: string; accents: string; count: number; pinned: boolean }[];
  families: { name: string; count: number }[];
  featuredCount: number;
  favoritesCount: number;
  shown: VoiceOption[];
  recentOnly: VoiceOption[];
}

const FAVS_KEY = "vc.voice.favs.v1";
const RECENT_KEY = "vc.voice.recent.v1";
const VOICE_PAGE_STEP = 30;
const VOICE_BROWSER_MIN = 21;
const FAMILY_ORDER = [
  "Classic",
  "Chirp 3 HD",
  "Chirp",
  "Studio",
  "Neural2",
  "Wavenet",
  "Standard",
  "Journey",
  "Casual",
  "News",
  "Polyglot",
  "Regional",
];

const CLOUD_KEY_META: Partial<Record<Provider, { label: string; envName: string; url: string }>> = {
  gemini_live: { label: "Google Gemini", envName: "GEMINI_API_KEY", url: "https://aistudio.google.com/apikey" },
  openai_realtime: { label: "OpenAI", envName: "OPENAI_API_KEY", url: "https://platform.openai.com/api-keys" },
  xai_realtime: { label: "xAI", envName: "XAI_API_KEY", url: "https://console.x.ai" },
};

const playSvg =
  '<svg aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" fill="currentColor"><path d="M8 5.5v13l10.5-6.5Z"/></svg>';
const stopPreviewSvg =
  '<svg aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="6" width="12" height="12" rx="2"/></svg>';
const loadingPreviewSvg =
  '<svg class="sv-preview-spin" aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M21 12a9 9 0 1 1-6.219-8.56"/></svg>';
const starSvg = (filled: boolean) =>
  `<svg aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" fill="${filled ? "currentColor" : "none"}" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m12 3.5 2.7 5.47 6.04.88-4.37 4.26 1.03 6.02L12 17.28l-5.4 2.85 1.03-6.02-4.37-4.26 6.04-.88Z"/></svg>`;

// The waveform is a static illustration. Settings never starts audio capture.
const speakerWave = `<svg viewBox="0 0 230 74" aria-hidden="true" focusable="false"><path d="${Array.from(
  { length: 57 },
  (_, i) => {
    const envelope = (x: number, width: number) => Math.exp(-(((i - x) / width) ** 2));
    const h =
      1 +
      Math.round(
        (envelope(8, 4) * 11 +
          envelope(19, 5) * 31 +
          envelope(29, 3) * 13 +
          envelope(38, 5) * 23 +
          envelope(48, 4) * 9) *
          (0.63 + 0.37 * Math.abs(Math.sin(i * 1.6 + 0.3))),
      );
    return `M${i * 4 + 3} ${37 - h}v${h * 2}`;
  },
).join("")}" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>`;

const langDisplayNames =
  typeof Intl !== "undefined" && (Intl as any).DisplayNames
    ? new (Intl as any).DisplayNames(["en"], { type: "language" })
    : null;

export function browserVoices(): SpeechSynthesisVoice[] {
  // Never send local replies to a network-backed system voice.
  return window.speechSynthesis?.getVoices().filter((v) => v.localService) ?? [];
}

function readVoiceStore(key: string): Record<string, string[]> {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) return { gemini_live: parsed.filter((x): x is string => typeof x === "string") };
    if (parsed && typeof parsed === "object") {
      const out: Record<string, string[]> = {};
      for (const [k, v] of Object.entries(parsed)) {
        if (Array.isArray(v)) out[k] = v.filter((x): x is string => typeof x === "string");
      }
      return out;
    }
  } catch (err) {
    console.warn("[voice-catalog] read local store:", err);
  }
  return {};
}

function writeVoiceStore(key: string, data: Record<string, string[]>): void {
  try {
    localStorage.setItem(key, JSON.stringify(data));
  } catch (err) {
    console.warn("[voice-catalog] write local store:", err);
  }
}

export function getProviderFavs(provider: Provider): Set<string> {
  return new Set(readVoiceStore(FAVS_KEY)[provider] ?? []);
}

export function toggleProviderFav(provider: Provider, id: string): boolean {
  const store = readVoiceStore(FAVS_KEY);
  const list = store[provider] ?? [];
  const idx = list.indexOf(id);
  const added = idx < 0;
  if (added) list.unshift(id);
  else list.splice(idx, 1);
  store[provider] = list;
  writeVoiceStore(FAVS_KEY, store);
  return added;
}

export function getProviderRecent(provider: Provider): string[] {
  return readVoiceStore(RECENT_KEY)[provider] ?? [];
}

export function recordRecentVoice(provider: Provider, id: string): void {
  if (!id) return;
  const store = readVoiceStore(RECENT_KEY);
  const next = [id, ...(store[provider] ?? []).filter((x) => x !== id)].slice(0, 8);
  store[provider] = next;
  writeVoiceStore(RECENT_KEY, store);
}

function languageLabel(code: string): string {
  const manual: Record<string, string> = {
    "es-419": "Spanish (Latin America)",
    "ar-001": "Arabic (Modern Standard)",
  };
  if (manual[code]) return manual[code];
  try {
    return langDisplayNames?.of(code) || code;
  } catch (err) {
    console.warn("[voice-catalog] language display name:", err);
    return code;
  }
}

function inferVoiceFamily(v: VoiceOption): string {
  if (v.classic) return "Classic";
  const hay = `${v.id} ${v.name} ${v.style}`.toLowerCase();
  if (/chirp[\s_-]*3[\s_-]*hd|chirp3-hd/i.test(hay)) return "Chirp 3 HD";
  if (/\bchirp\b/i.test(hay)) return "Chirp";
  if (/\bstudio\b/i.test(hay)) return "Studio";
  if (/\bneural2\b/i.test(hay)) return "Neural2";
  if (/\bwavenet\b/i.test(hay)) return "Wavenet";
  if (/\bstandard\b/i.test(hay)) return "Standard";
  if (/\bjourney\b/i.test(hay)) return "Journey";
  if (/\bcasual\b/i.test(hay)) return "Casual";
  if (/\bnews\b/i.test(hay)) return "News";
  if (/\bpolyglot\b/i.test(hay)) return "Polyglot";
  return "Regional";
}

function inferVoiceGender(v: VoiceOption): "female" | "male" | "neutral" | "" {
  const g = (v.gender || "").trim().toLowerCase();
  if (!g) return "";
  if (g === "female" || g === "f" || g.startsWith("fem")) return "female";
  if (g === "male" || g === "m" || g.startsWith("mas")) return "male";
  if (g.includes("neutral") || g.includes("non") || g === "n") return "neutral";
  return "";
}

function pinnedLangRank(code: string): number {
  const c = code.toLowerCase();
  const esFirst = getLang() === "es";
  const enOrder = ["en-us", "en-gb", "en-au", "en-ca", "en-in"];
  const esOrder = ["es-us", "es-mx", "es-es", "es-419"];
  const primary = esFirst ? esOrder : enOrder;
  const secondary = esFirst ? enOrder : esOrder;
  const p = primary.indexOf(c);
  if (p >= 0) return p;
  const s = secondary.indexOf(c);
  if (s >= 0) return 10 + s;
  if (c.startsWith(esFirst ? "es" : "en")) return 20;
  if (c.startsWith(esFirst ? "en" : "es")) return 30;
  return 100;
}

export async function saveVoiceKeyDirect(envName: string, value: string): Promise<void> {
  if (state.demo) {
    await post("/api/vault/secrets", { name: envName, value, scope: "global", projectId: null });
    return;
  }
  try {
    await put(`/api/vault/secrets/${encodeURIComponent(envName)}`, { value, scope: "global", projectId: null });
  } catch (e) {
    if (e instanceof ApiError && (e.status === 404 || e.status === 405)) {
      await post("/api/vault/secrets", { name: envName, value, scope: "global", projectId: null });
    } else {
      throw e;
    }
  }
}

export class VoiceCatalogController {
  catalog: VoiceCatalog | null = null;
  loading = false;
  private requestSeq = 0;
  private pendingProvider: Provider | null = null;

  voiceLangFilter = "all";
  voiceSearch = "";
  voiceTab: VoiceTab = "featured";
  voiceLangOpen = false;
  voiceLangQuery = "";
  voiceFamily = "all";
  voiceGender = "all";
  voicePageSize = VOICE_PAGE_STEP;
  popVoiceSearch = "";
  popVoicePageSize = VOICE_PAGE_STEP;

  previewVoiceId: string | null = null;
  previewLoadingId: string | null = null;
  private previewSeq = 0;
  private previewAudio: HTMLAudioElement | null = null;
  private previewSource: AudioBufferSourceNode | null = null;
  private previewWakeStop: (() => void) | null = null;
  private previewLease: AudioLease | null = null;
  previewNote = "";

  voiceKeyDraft = "";
  voiceKeyBusy = false;
  voiceKeyError = "";

  private host: CatalogHost;

  constructor(host: CatalogHost) {
    this.host = host;
  }

  usesBrowserVoices(p: Provider): boolean {
    const c = this.host.cfg();
    return (
      !state.demo &&
      p === "local_whisper_piper" &&
      !c?.localVoiceSource &&
      c?.provider === p &&
      this.host.bridgeTransport() === "browser_fallback"
    );
  }

  private deviceCatalog(provider: Provider): VoiceCatalog {
    const voices = browserVoices().map((v) => ({
      id: v.name,
      name: v.name,
      gender: "",
      languageCode: v.lang,
      accent: v.lang,
      style: "Device voice",
      classic: true,
    }));
    return {
      provider,
      model: "device",
      source: "browser",
      voices,
      languages: [...new Set(voices.map((v) => v.languageCode))],
    };
  }

  stopPreview(syncDom = true): void {
    const had = !!(this.previewVoiceId || this.previewLoadingId);
    ++this.previewSeq;
    this.previewVoiceId = null;
    this.previewLoadingId = null;
    const wakeStop = this.previewWakeStop;
    this.previewWakeStop = null;
    if (wakeStop) {
      try {
        wakeStop();
      } catch (err) {
        console.warn("[voice-catalog] stop preview wake lead-in:", err);
      }
    }
    if (this.previewSource) {
      const src = this.previewSource;
      this.previewSource = null;
      audioArbiter.untrackSource(src);
      src.onended = null;
      try {
        src.stop();
      } catch (err) {
        console.warn("[voice-catalog] stop preview Web Audio source:", err);
      }
      try {
        src.disconnect();
      } catch (err) {
        console.warn("[voice-catalog] disconnect preview Web Audio source:", err);
      }
    }
    if (this.previewAudio) {
      audioArbiter.untrackMedia(this.previewAudio);
      try {
        this.previewAudio.onended = this.previewAudio.onerror = null;
        this.previewAudio.pause();
      } catch (err) {
        console.warn("[voice-catalog] stop preview audio:", err);
      }
      this.previewAudio = null;
    }
    const lease = this.previewLease;
    this.previewLease = null;
    lease?.release();
    if (!this.host.active()) {
      audioArbiter.cancelSpeechSynthesis();
    }
    if (had && syncDom) this.syncPreviewDom();
  }

  resetFilters(): void {
    this.voiceTab = "featured";
    this.voiceLangFilter = "all";
    this.voiceLangOpen = false;
    this.voiceLangQuery = "";
    this.voiceFamily = "all";
    this.voiceGender = "all";
    this.voiceSearch = "";
    this.voicePageSize = VOICE_PAGE_STEP;
    this.previewNote = "";
  }

  resetPopFilters(): void {
    this.popVoiceSearch = "";
    this.popVoicePageSize = VOICE_PAGE_STEP;
  }

  resetSettingsDraft(): void {
    this.stopPreview();
    this.voiceLangOpen = false;
    this.voiceKeyDraft = "";
    this.voiceKeyError = "";
    const input = document.querySelector<HTMLInputElement>("#voice-inline-key");
    if (input) input.value = "";
  }

  syncSettingsDraft(): void {
    syncVoiceReadiness();
    const input = document.querySelector<HTMLInputElement>("#voice-inline-key");
    if (!input || input.closest("[hidden]")) this.resetSettingsDraft();
    else input.value = this.voiceKeyDraft;
  }

  private alignFilterToSpeaker(cat: VoiceCatalog, speaker: string): void {
    const cur = cat.voices.find((v) => v.id === speaker);
    if (!cur) return;
    if (this.voiceLangFilter !== "all" && !cat.voices.some((v) => v.languageCode === this.voiceLangFilter)) {
      this.voiceLangFilter = "all";
    }
  }

  async refreshCatalog(providerOverride?: Provider, force = false): Promise<void> {
    const c = this.host.cfg();
    const p = providerOverride ?? c?.provider ?? "local_whisper_piper";
    const hasKey = !!c?.keychainConfigured?.[p];
    if (
      !force &&
      this.catalog &&
      this.catalog.provider === p &&
      this.catalog.voices.length &&
      (this.catalog.source === "browser") === this.usesBrowserVoices(p) &&
      (p !== "gemini_live" || !hasKey || this.catalog.source === "live_api")
    ) {
      return;
    }
    if (this.pendingProvider === p && !force) return;
    const request = ++this.requestSeq;
    this.pendingProvider = p;
    this.loading = true;
    try {
      const res = this.usesBrowserVoices(p)
        ? this.deviceCatalog(p)
        : await tryGet<VoiceCatalog | null>(`/api/voice/voices?provider=${encodeURIComponent(p)}`, null);
      if (request === this.requestSeq && res && Array.isArray(res.voices)) {
        this.catalog = res;
        if (res.provider === "gemini_live") {
          this.alignFilterToSpeaker(res, this.host.cfg()?.speaker ?? "");
        } else {
          this.voiceLangFilter = "all";
        }
        const activeElId = document.activeElement?.id;
        if (
          state.view === "settings" &&
          activeElId !== "voice-search" &&
          activeElId !== "voice-lang-search" &&
          activeElId !== "voice-speaker" &&
          activeElId !== "voice-lang-filter"
        ) {
          emit("settings");
        }
      }
    } finally {
      if (request === this.requestSeq) {
        this.loading = false;
        this.pendingProvider = null;
        if (this.host.speedPop() && this.host.ownsCall()) this.host.paint();
      }
    }
  }

  catalogVoicesFor(c: VoiceConfig): VoiceOption[] {
    if (this.usesBrowserVoices(c.provider)) return this.deviceCatalog(c.provider).voices;
    if (this.catalog && this.catalog.provider === c.provider && this.catalog.voices.length) {
      return this.catalog.voices;
    }
    const fallback =
      c.provider === "local_whisper_piper" && (c.localVoiceSource === "built_in" || localEngine(c) === "Kokoro")
        ? [localSpeaker(c)]
        : SPEAKERS[c.provider];
    return fallback.map((id) => ({
      id,
      name: id,
      gender: "",
      languageCode: id.startsWith("es_MX") ? "es-MX" : id.startsWith("es_") ? "es-ES" : "en-US",
      accent: "",
      style: "",
      classic: true,
    }));
  }

  voiceOptionLabel(v: VoiceOption): string {
    const genderCap = v.gender ? v.gender.charAt(0).toUpperCase() + v.gender.slice(1) : "";
    const parts: string[] = [];
    if (genderCap) parts.push(genderCap);
    if (v.style) parts.push(v.style);
    const meta = parts.join(" · ");
    if (v.classic) return meta ? `${v.name} — ${meta}` : v.name;
    const region = v.accent || languageLabel(v.languageCode);
    return meta ? `${v.name} (${region}) — ${meta}` : `${v.name} (${region})`;
  }

  playbackVoiceItemsHtml(voices: VoiceOption[], choice: PlaybackChoice): string {
    const unavailable = !voices.some((v) => v.id === choice.speaker);
    const q = this.popVoiceSearch.trim().toLowerCase();
    let pool = q
      ? voices.filter((v) =>
          `${v.name} ${v.id} ${v.gender} ${v.accent} ${languageLabel(v.languageCode)} ${v.style} ${inferVoiceFamily(v)}`
            .toLowerCase()
            .includes(q),
        )
      : voices;
    const paginate = voices.length > 60;
    if (paginate && !q) {
      const favs = getProviderFavs(choice.provider);
      pool = [...pool].sort((a, b) => {
        const aCur = a.id === choice.speaker ? 0 : 1;
        const bCur = b.id === choice.speaker ? 0 : 1;
        if (aCur !== bCur) return aCur - bCur;
        const aFav = favs.has(a.id) ? 0 : 1;
        const bFav = favs.has(b.id) ? 0 : 1;
        if (aFav !== bFav) return aFav - bFav;
        return (a.classic ? 0 : 1) - (b.classic ? 0 : 1);
      });
    }
    const shown = paginate ? pool.slice(0, this.popVoicePageSize) : pool;
    const missingHtml =
      unavailable && choice.speaker && !q
        ? `<div class="vsp-missing"><span translate="no">${esc(choice.speaker)}</span> · <span>Unavailable</span></div>`
        : "";
    const rowsHtml = shown.length
      ? shown
          .map((v, index) => {
            const key = "voice-option-" + index;
            const description = [
              !v.classic || this.catalog?.source === "browser" ? v.accent || languageLabel(v.languageCode) : "",
              v.style,
            ]
              .filter(Boolean)
              .join(" · ");
            return `<label class="vsp-speaker" title="${esc(this.voiceOptionLabel(v))}">
              <input type="radio" name="voice-live-speaker" id="${key}" value="${esc(v.id)}" ${v.id === choice.speaker ? "checked" : ""}
                aria-labelledby="${key}-name" ${description ? `aria-describedby="${key}-tone"` : ""} ${choice.saving ? "disabled" : ""}>
              <span translate="no"><span class="vsp-name" id="${key}-name">${esc(v.name || v.id)}</span>
                ${description ? `<span class="vsp-tone" id="${key}-tone">${esc(description)}</span>` : ""}</span>
              ${icon("check", 16)}
            </label>`;
          })
          .join("")
      : '<div class="vsp-missing">No matching voices</div>';
    const moreHtml =
      paginate && pool.length > shown.length
        ? `<button type="button" class="vsp-more" data-act="voice-show-more" data-scope="pop">Show more (${shown.length.toLocaleString()} of ${pool.length.toLocaleString()})</button>`
        : "";
    return missingHtml + rowsHtml + moreHtml;
  }

  private playbackOptionsHtml(voices: VoiceOption[], choice: PlaybackChoice): string {
    const nextCall = this.host.isRealtimeTransport() && !state.demo;
    const searchable = voices.length >= VOICE_BROWSER_MIN;
    return `<div class="vsp-title-row"><div class="vsp-title" id="voice-list-label">Voice</div>${nextCall ? '<span class="vsp-hint">Next call</span>' : ""}</div>
      ${searchable ? `<div class="vsp-search-wrap">${icon("search", 13)}<input class="vsp-search" id="voice-pop-search" type="search" autocomplete="off" spellcheck="false" placeholder="Search ${voices.length.toLocaleString()} voices…" aria-label="Search voices" value="${esc(this.popVoiceSearch)}"></div>` : ""}
      <div class="vsp-speakers" id="voice-live-speaker" role="radiogroup" aria-labelledby="voice-list-label">
        ${this.playbackVoiceItemsHtml(voices, choice)}
      </div>`;
  }

  voiceControlsMenuHtml(mini: boolean, playback: PlaybackChoice | null): string {
    const c = this.host.cfg();
    if (!c || !this.host.ownsCall()) return "";
    const voices = this.catalog?.provider === c.provider ? this.catalog.voices : [];
    const speaker = voices.find((v) => v.id === c.speaker)?.name || c.speaker;
    const live = this.host.activeSpeaker();
    const current = live && this.host.isRealtimeTransport() ? voices.find((v) => v.id === live)?.name || live : speaker;
    const choice = this.host.speedPop() && playback?.provider === c.provider ? playback : null;
    const disabled = choice?.saving ? "disabled" : "";
    const title = `Voice and speed · ${current} · ${spdText(c.speed)}`;
    const presets = choice
      ? `<div class="vsp-presets" role="group" aria-label="Playback speed presets">${SPEED_PRESETS.map((n) => {
          const activePreset = Math.abs(choice.speed - n) < 0.001;
          return `<button type="button" class="vsp-preset${activePreset ? " is-active" : ""}" data-act="voice-speed-preset" data-speed="${n}" data-mini="${mini ? "1" : "0"}" aria-current="${activePreset ? "true" : "false"}" aria-label="Set playback speed to ${spdText(n)}" ${disabled}>${spdText(n)}</button>`;
        }).join("")}</div>`
      : "";
    const popover = choice
      ? `<div class="vd-speed-pop${mini ? " is-compact" : ""}" data-testid="voice-speed-popover" role="dialog" aria-label="${mini ? "Playback speed" : "Voice and speed"}">
          ${mini ? "" : this.playbackOptionsHtml(voices, choice)}
          <div class="vsp-speed${mini ? " vsp-speed-top" : ""}">
            <label class="vsp-title" for="voice-live-speed">${mini ? "Playback speed" : "Speed"}</label>
            <output class="vsp-val" id="vd-spd-read" for="voice-live-speed">${spdText(choice.speed)}</output>
          </div>
          ${mini ? presets : ""}
          <div class="vsp-range" style="--pct:${spdPct(choice.speed).toFixed(1)}%">
            <input id="voice-live-speed" type="range" min="0.75" max="1.75" step="0.05" value="${choice.speed}" data-testid="voice-speed-slider" data-vcfg="speed" aria-label="Voice speed slider" aria-valuetext="${spdText(choice.speed)}" ${disabled}>
          </div>
          ${mini ? "" : presets}
          ${!mini && current !== speaker ? `<div class="vsp-active"><span>Current call</span> · ${esc(current)}</div>` : ""}
          ${
            mini
              ? ""
              : `<p class="vsp-effect">${
                  !voices.length
                    ? this.loading
                      ? "Loading voices…"
                      : "Voice list unavailable. Reopen to retry."
                    : state.demo
                      ? "Demo only. Audio is off."
                      : this.host.isRealtimeTransport()
                        ? "New audio uses this speed. The voice changes on your next call."
                        : "Changes apply to new replies."
                }</p>`
          }
          ${choice.failed ? '<p role="alert">Could not save. Your choices are here to retry.</p>' : ""}
          <div class="vsp-actions"><button type="button" data-act="voice-speed-pop">Cancel</button>
            <button type="button" data-act="voice-speed-set" ${disabled}>${choice.saving ? "Saving…" : "Apply"}</button></div>
          ${
            mini
              ? `<div class="vsp-voice-foot">
                  <span class="vsp-current-voice" translate="no">${esc(current)}</span>
                  <button type="button" class="vsp-voice-link" data-act="voice-settings"><span>${this.host.isRealtimeTransport() ? "Change voice for next call" : "Change voice"}</span>${icon("arrowr", 13)}</button>
                </div>`
              : ""
          }
        </div>`
      : "";
    return `<div class="vd-speed-host">
      <button type="button" class="voice-icon voice-playback" data-testid="voice-speed-btn" data-act="voice-speed-pop"
        aria-expanded="${!!choice}" aria-haspopup="dialog" aria-label="${esc(title)}" title="${esc(title)}">${icon("speed", 16)}${mini ? "" : `<span translate="no">${esc(current)}</span><span>${spdText(c.speed)}</span>`}${icon("chev", 10)}</button>
      ${popover}
    </div>`;
  }

  alignPlaybackMenu(): void {
    const pop = document.querySelector<HTMLElement>('[data-testid="voice-speed-popover"]');
    if (!pop) return;
    const trigger = pop.previousElementSibling!.getBoundingClientRect();
    const mini = pop.closest(".voice-mini")?.getBoundingClientRect();
    const area = pop.closest(".voice-stage")?.getBoundingClientRect();
    const canvas = pop.closest(".voice-view")?.querySelector("canvas")?.getBoundingClientRect();
    const markWidth = canvas ? Math.min((canvas.height * 0.6) / 36, (canvas.width * 0.46) / 46) * 46 : 0;
    const room = area ? (area.width - markWidth) / 2 - 22 : 0;
    pop.style.width = !mini && room >= 240 ? `${Math.min(room, 288)}px` : "";
    pop.style.maxHeight = "";
    pop.style.left = pop.style.top = "0px";
    let box = pop.getBoundingClientRect();
    const margin = 10;
    const gap = 10;
    const right = mini
      ? mini.left + (mini.width + box.width) / 2
      : room >= 240 && area
        ? Math.min(area.right - margin, trigger.left + box.width - margin)
        : trigger.right + 12;
    const left = Math.max(margin, Math.min(innerWidth - box.width - margin, right - box.width));
    const anchor = mini ?? trigger;
    const spaceAbove = Math.max(0, anchor.top - gap - margin);
    const spaceBelow = Math.max(0, innerHeight - anchor.bottom - gap - margin);
    const above = mini
      ? spaceAbove >= box.height || spaceAbove >= 140 || spaceAbove >= spaceBelow
      : spaceBelow < box.height && spaceAbove > spaceBelow;
    const availH = Math.max(120, Math.floor(above ? spaceAbove : spaceBelow));
    if (box.height > availH) {
      pop.style.maxHeight = `${availH}px`;
      box = pop.getBoundingClientRect();
    }
    const idealTop = above ? anchor.top - box.height - gap : anchor.bottom + gap;
    const top = Math.max(margin, Math.min(innerHeight - box.height - margin, idealTop));
    pop.style.left = `${Math.round(left - box.left)}px`;
    pop.style.top = `${Math.round(top - box.top)}px`;
  }

  buildBrowserData(c: VoiceConfig, qOverride?: string): VoiceBrowserData {
    const allVoices = this.catalogVoicesFor(c);
    const favs = getProviderFavs(c.provider);
    const recentIds = getProviderRecent(c.provider);
    const langMap = new Map<string, { count: number; accents: Set<string> }>();
    const famMap = new Map<string, number>();
    let classicCount = 0;
    for (const v of allVoices) {
      const lc = v.languageCode || "en-US";
      const entry = langMap.get(lc) ?? { count: 0, accents: new Set<string>() };
      entry.count++;
      if (v.accent) entry.accents.add(v.accent);
      langMap.set(lc, entry);
      const fam = inferVoiceFamily(v);
      famMap.set(fam, (famMap.get(fam) ?? 0) + 1);
      if (v.classic) classicCount++;
    }
    const languages = Array.from(langMap.entries())
      .map(([code, info]) => ({
        code,
        label: languageLabel(code),
        accents: Array.from(info.accents).join(" "),
        count: info.count,
        pinned: pinnedLangRank(code) < 100,
      }))
      .sort((a, b) => {
        const ra = pinnedLangRank(a.code),
          rb = pinnedLangRank(b.code);
        if (ra !== rb) return ra - rb;
        return a.label.localeCompare(b.label);
      });
    const families = Array.from(famMap.entries())
      .map(([name, count]) => ({ name, count }))
      .sort((a, b) => {
        const ia = FAMILY_ORDER.indexOf(a.name),
          ib = FAMILY_ORDER.indexOf(b.name);
        if (ia !== ib) return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib);
        return b.count - a.count;
      });
    const featuredPool = classicCount > 0 ? allVoices.filter((v) => v.classic) : allVoices.slice(0, 24);
    const favoritesPool = allVoices.filter((v) => favs.has(v.id));
    const recentOnly = recentIds
      .filter((id) => !favs.has(id))
      .map((id) => allVoices.find((v) => v.id === id))
      .filter((v): v is VoiceOption => !!v);

    const q = (qOverride ?? this.voiceSearch).trim().toLowerCase();
    const hasFacet = !!q || this.voiceLangFilter !== "all" || this.voiceFamily !== "all" || this.voiceGender !== "all";
    let pool: VoiceOption[];
    if (this.voiceTab === "favorites") pool = favoritesPool;
    else if (this.voiceTab === "featured" && !hasFacet) pool = featuredPool;
    else pool = allVoices;

    const matches = (v: VoiceOption): boolean => {
      if (this.voiceLangFilter !== "all" && (v.languageCode || "en-US") !== this.voiceLangFilter) return false;
      if (this.voiceFamily !== "all" && inferVoiceFamily(v) !== this.voiceFamily) return false;
      if (this.voiceGender !== "all" && inferVoiceGender(v) !== this.voiceGender) return false;
      if (q) {
        const hay =
          `${v.name} ${v.id} ${v.gender} ${v.accent} ${languageLabel(v.languageCode)} ${v.languageCode} ${v.style} ${inferVoiceFamily(v)}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    };
    const shown = pool.filter(matches);
    const recentFiltered = this.voiceTab === "favorites" ? recentOnly.filter(matches) : [];
    return {
      allVoices,
      languages,
      families,
      featuredCount: featuredPool.length,
      favoritesCount: favoritesPool.length,
      shown,
      recentOnly: recentFiltered,
    };
  }

  private voiceRowHtml(v: VoiceOption, c: VoiceConfig, favs: Set<string>, isRecent = false): string {
    const isSelected = v.id === c.speaker;
    const isFav = favs.has(v.id);
    const isLoading = this.previewLoadingId === v.id;
    const isPlaying = this.previewVoiceId === v.id;
    const fam = inferVoiceFamily(v);
    const genderRaw = inferVoiceGender(v);
    const genderLabel = genderRaw ? genderRaw.charAt(0).toUpperCase() + genderRaw.slice(1) : "";
    const region = v.accent || languageLabel(v.languageCode || "en-US");
    const meta = [region, genderLabel, v.style].filter(Boolean).join(" · ");
    const disabled = this.voiceKeyBusy ? "disabled" : "";
    const playLabel = isLoading ? "Cancel preview" : isPlaying ? "Stop preview" : "Preview";
    const playTitle = isLoading ? "Loading preview…" : isPlaying ? "Stop preview" : "Preview voice";
    const playGlyph = isLoading ? loadingPreviewSvg : isPlaying ? stopPreviewSvg : playSvg;
    return `<div class="sv-vrow${isSelected ? " is-selected" : ""}" role="listitem" data-voice-id="${esc(v.id)}">
      <button type="button" class="sv-vrow-main" data-act="voice-pick" data-v="${esc(v.id)}" aria-pressed="${isSelected}" ${disabled}>
        <span class="sv-vrow-top">
          <span class="sv-vrow-name" translate="no">${esc(v.name || v.id)}</span>
          <span class="sv-vrow-fam">${esc(isRecent ? "Recent" : fam)}</span>
        </span>
        ${meta ? `<span class="sv-vrow-meta">${esc(meta)}</span>` : ""}
        ${isSelected ? `<span class="sv-vrow-check" aria-hidden="true">${icon("check", 14)}</span>` : ""}
      </button>
      <button type="button" class="sv-vrow-act sv-vrow-play${isPlaying ? " is-playing" : ""}${isLoading ? " is-loading" : ""}" data-act="voice-preview" data-v="${esc(v.id)}" aria-busy="${isLoading}" aria-label="${playLabel} ${esc(v.name || v.id)}" title="${playTitle}">${playGlyph}</button>
      <button type="button" class="sv-vrow-act sv-vrow-fav${isFav ? " is-fav" : ""}" data-act="voice-fav" data-v="${esc(v.id)}" aria-pressed="${isFav}" aria-label="${isFav ? "Remove from favorites" : "Add to favorites"} · ${esc(v.name || v.id)}" title="${isFav ? "Remove from favorites" : "Add to favorites"}">${starSvg(isFav)}</button>
    </div>`;
  }

  browserResultsHtml(c: VoiceConfig, data: VoiceBrowserData): string {
    const favs = getProviderFavs(c.provider);
    const visible = data.shown.slice(0, this.voicePageSize);
    const hasMore = data.shown.length > visible.length;
    const mainRows = visible.map((v) => this.voiceRowHtml(v, c, favs)).join("");
    const recentBlock =
      this.voiceTab === "favorites" && data.recentOnly.length
        ? `<div class="sv-vsection-label">Recently used</div>${data.recentOnly.map((v) => this.voiceRowHtml(v, c, favs, true)).join("")}`
        : "";
    const emptyMsg =
      this.voiceTab === "favorites" && !data.shown.length && !data.recentOnly.length
        ? `<div class="sv-vempty">Star any voice to keep it in Favorites.</div>`
        : !data.shown.length && !recentBlock
          ? `<div class="sv-vempty">No matching voices. Try clearing a filter or another search term.</div>`
          : "";
    return `<div class="sv-vlist" role="list" aria-label="Available voices">${mainRows}${recentBlock}${emptyMsg}</div>
      ${hasMore ? `<div class="sv-browser-foot"><button type="button" class="sv-more" data-act="voice-show-more" data-scope="settings">Show more (${visible.length.toLocaleString()} of ${data.shown.length.toLocaleString()})</button></div>` : ""}`;
  }

  langListHtml(data: VoiceBrowserData): string {
    const q = this.voiceLangQuery.trim().toLowerCase();
    const filtered = q
      ? data.languages.filter((l) => `${l.label} ${l.code} ${l.accents}`.toLowerCase().includes(q))
      : data.languages;
    const pinned = filtered.filter((l) => l.pinned);
    const rest = filtered.filter((l) => !l.pinned);
    const item = (code: string, label: string, count: number) => {
      const sel = this.voiceLangFilter === code;
      return `<button type="button" role="option" class="sv-lang-opt${sel ? " is-selected" : ""}" aria-selected="${sel}" data-act="voice-lang-pick" data-lang="${esc(code)}">
        <span class="sv-lang-name">${esc(label)}</span>
        <span class="sv-lang-ct">${count.toLocaleString()}</span>
      </button>`;
    };
    const parts: string[] = [];
    if (!q) parts.push(item("all", "All languages", data.allVoices.length));
    if (pinned.length) parts.push(...pinned.map((l) => item(l.code, l.label, l.count)));
    if (pinned.length && rest.length) parts.push('<div class="sv-lang-sep" aria-hidden="true"></div>');
    if (rest.length) parts.push(...rest.map((l) => item(l.code, l.label, l.count)));
    if (!parts.length) parts.push('<div class="sv-lang-empty">No matching languages</div>');
    return parts.join("");
  }

  private langPanelHtml(data: VoiceBrowserData): string {
    return `<div class="sv-lang-panel" data-testid="voice-lang-panel">
        <div class="sv-lang-search-wrap">${icon("search", 13)}<input class="sv-lang-search" id="voice-lang-search" type="text" autocomplete="off" spellcheck="false" placeholder="Filter languages…" aria-label="Filter languages" value="${esc(this.voiceLangQuery)}"></div>
        <div class="sv-lang-list" id="voice-lang-list" role="listbox" aria-label="Languages">${this.langListHtml(data)}</div>
      </div>`;
  }

  private browserHtml(c: VoiceConfig, data: VoiceBrowserData): string {
    const currentLang =
      this.voiceLangFilter === "all"
        ? `All languages (${data.languages.length})`
        : languageLabel(this.voiceLangFilter);
    const showFamilies = data.families.length >= 2;
    const genders: [string, string][] = [
      ["all", "Any"],
      ["female", "Female"],
      ["male", "Male"],
      ["neutral", "Neutral"],
    ];
    return `<div class="sv-browser" id="voice-speaker" data-testid="voice-speaker" data-value="${esc(c.speaker)}" aria-describedby="sv-effect">
      <div class="sv-tabs" role="tablist" aria-label="Voice views">
        <button type="button" role="tab" class="sv-tab${this.voiceTab === "featured" ? " is-active" : ""}" aria-selected="${this.voiceTab === "featured"}" data-act="voice-tab" data-tab="featured">Featured <span>${data.featuredCount.toLocaleString()}</span></button>
        <button type="button" role="tab" class="sv-tab${this.voiceTab === "favorites" ? " is-active" : ""}" aria-selected="${this.voiceTab === "favorites"}" data-act="voice-tab" data-tab="favorites">Favorites <span>${data.favoritesCount.toLocaleString()}</span></button>
        <button type="button" role="tab" class="sv-tab${this.voiceTab === "all" ? " is-active" : ""}" aria-selected="${this.voiceTab === "all"}" data-act="voice-tab" data-tab="all">All <span>${data.allVoices.length.toLocaleString()}</span></button>
      </div>
      <div class="sv-browser-tools">
        <div class="sv-search-wrap">
          ${icon("search", 14)}
          <input class="sv-search-input" id="voice-search" type="text" autocomplete="off" spellcheck="false" placeholder="Search voices…" aria-label="Filter voices" value="${esc(this.voiceSearch)}">
          ${this.voiceSearch ? `<button type="button" class="sv-search-clear" data-act="voice-search-clear" aria-label="Clear search">${icon("x", 13)}</button>` : ""}
        </div>
        ${
          data.languages.length > 1
            ? `<div class="sv-lang-host">
                <button type="button" class="sv-lang-btn" id="voice-lang-filter" data-testid="voice-lang-filter" data-act="voice-lang-toggle" aria-expanded="${this.voiceLangOpen}" aria-haspopup="listbox">
                  <span>${esc(currentLang)}</span>${icon("chev", 12)}
                </button>
                ${this.voiceLangOpen ? this.langPanelHtml(data) : ""}
              </div>`
            : ""
        }
      </div>
      <div class="sv-facets">
        ${
          showFamilies
            ? `<div class="sv-facet-row" role="group" aria-label="Voice family">
                <button type="button" class="sv-pill${this.voiceFamily === "all" ? " is-active" : ""}" aria-pressed="${this.voiceFamily === "all"}" data-act="voice-family" data-v="all">All styles</button>
                ${data.families.map((f) => `<button type="button" class="sv-pill${this.voiceFamily === f.name ? " is-active" : ""}" aria-pressed="${this.voiceFamily === f.name}" data-act="voice-family" data-v="${esc(f.name)}">${esc(f.name)}</button>`).join("")}
              </div>`
            : ""
        }
        <div class="sv-facet-row" role="group" aria-label="Voice gender">
          ${genders.map(([val, lbl]) => `<button type="button" class="sv-pill${this.voiceGender === val ? " is-active" : ""}" aria-pressed="${this.voiceGender === val}" data-act="voice-gender" data-v="${val}">${lbl}</button>`).join("")}
        </div>
      </div>
      <div class="sv-browser-results" id="voice-browser-results">${this.browserResultsHtml(c, data)}</div>
      ${this.previewNote ? `<p class="sv-preview-note" role="status">${esc(this.previewNote)}</p>` : ""}
    </div>`;
  }

  refreshBrowserDom(): void {
    const c = this.host.cfg();
    const box = document.getElementById("voice-browser-results");
    if (!c || !box) return;
    const scrollTop = box.querySelector<HTMLElement>(".sv-vlist")?.scrollTop ?? 0;
    const data = this.buildBrowserData(c);
    box.innerHTML = this.browserResultsHtml(c, data);
    const nextList = box.querySelector<HTMLElement>(".sv-vlist");
    if (nextList) nextList.scrollTop = scrollTop;
    const host = document.getElementById("voice-speaker");
    if (host) host.dataset.value = c.speaker;
    this.syncPreviewDom();
  }

  syncPreviewDom(): void {
    const browser = document.querySelector<HTMLElement>(".sv-browser#voice-speaker");
    const controls = document.querySelector<HTMLElement>(".sv-controls");
    const root = browser ?? controls;
    if (!root) return;
    root.querySelectorAll<HTMLButtonElement>(".sv-vrow-play").forEach((btn) => {
      const id = btn.dataset.v || "";
      const isLoading = this.previewLoadingId === id;
      const isPlaying = this.previewVoiceId === id;
      const name = btn.closest(".sv-vrow")?.querySelector(".sv-vrow-name")?.textContent || id;
      btn.classList.toggle("is-playing", isPlaying);
      btn.classList.toggle("is-loading", isLoading);
      btn.setAttribute("aria-busy", String(isLoading));
      const label = isLoading ? "Cancel preview" : isPlaying ? "Stop preview" : "Preview";
      const title = isLoading ? "Loading preview…" : isPlaying ? "Stop preview" : "Preview voice";
      btn.setAttribute("aria-label", `${label} ${name}`);
      btn.title = title;
      btn.innerHTML = isLoading ? loadingPreviewSvg : isPlaying ? stopPreviewSvg : playSvg;
    });
    const smallBtn = controls?.querySelector<HTMLButtonElement>(".sv-small-preview");
    if (smallBtn) {
      const id = smallBtn.dataset.v || "";
      const isLoading = this.previewLoadingId === id;
      const isPlaying = this.previewVoiceId === id;
      const titleName = controls?.querySelector(".sv-signature strong")?.textContent || id;
      smallBtn.classList.toggle("is-playing", isPlaying);
      smallBtn.classList.toggle("is-loading", isLoading);
      smallBtn.setAttribute("aria-busy", String(isLoading));
      const label = isLoading ? "Cancel preview" : isPlaying ? "Stop preview" : "Preview";
      smallBtn.setAttribute("aria-label", `${label} ${titleName}`);
      smallBtn.title = isLoading ? "Loading preview…" : isPlaying ? "Stop preview" : "Preview voice";
      smallBtn.innerHTML = `${isLoading ? loadingPreviewSvg : isPlaying ? stopPreviewSvg : playSvg}<span>${isLoading ? "Loading…" : isPlaying ? "Stop" : "Preview"}</span>`;
    }
    const noteParent = browser ?? controls?.querySelector<HTMLElement>(".sv-small-picker")?.parentElement ?? null;
    if (noteParent) {
      let noteEl = noteParent.querySelector<HTMLElement>(".sv-preview-note");
      if (this.previewNote) {
        if (!noteEl) {
          noteEl = document.createElement("p");
          noteEl.className = "sv-preview-note";
          noteEl.setAttribute("role", "status");
          noteParent.appendChild(noteEl);
        }
        noteEl.textContent = this.previewNote;
        noteEl.hidden = false;
      } else if (noteEl) {
        noteEl.textContent = "";
        noteEl.hidden = true;
      }
    }
  }

  syncLangHostDom(): void {
    const c = this.host.cfg();
    const langHost = document.querySelector<HTMLElement>(".sv-lang-host");
    if (!c || !langHost) return;
    const data = this.buildBrowserData(c);
    const currentLang =
      this.voiceLangFilter === "all"
        ? `All languages (${data.languages.length})`
        : languageLabel(this.voiceLangFilter);
    const btn = langHost.querySelector<HTMLButtonElement>("#voice-lang-filter");
    if (btn) {
      btn.setAttribute("aria-expanded", String(this.voiceLangOpen));
      const span = btn.querySelector("span");
      if (span) span.textContent = currentLang;
    }
    const existing = langHost.querySelector<HTMLElement>(".sv-lang-panel");
    if (this.voiceLangOpen) {
      const panelHtml = this.langPanelHtml(data);
      if (existing) existing.outerHTML = panelHtml;
      else langHost.insertAdjacentHTML("beforeend", panelHtml);
    } else if (existing) {
      existing.remove();
    }
  }

  syncSelectionDom(speakerId: string): void {
    const c = this.host.cfg();
    const browser = document.querySelector<HTMLElement>(".sv-browser#voice-speaker");
    if (browser) {
      browser.dataset.value = speakerId;
      browser.querySelectorAll<HTMLElement>(".sv-vrow").forEach((row) => {
        const match = row.dataset.voiceId === speakerId;
        row.classList.toggle("is-selected", match);
        const mainBtn = row.querySelector<HTMLButtonElement>(".sv-vrow-main");
        if (mainBtn) {
          mainBtn.setAttribute("aria-pressed", String(match));
          const existingCheck = mainBtn.querySelector(".sv-vrow-check");
          if (match && !existingCheck) {
            mainBtn.insertAdjacentHTML("beforeend", `<span class="sv-vrow-check" aria-hidden="true">${icon("check", 14)}</span>`);
          } else if (!match && existingCheck) {
            existingCheck.remove();
          }
        }
      });
    }
    if (c) {
      const selected = this.catalogVoicesFor(c).find((v) => v.id === speakerId);
      const sigStrong = document.querySelector<HTMLElement>(".sv-signature strong");
      const sigSpan = document.querySelector<HTMLElement>(".sv-signature span");
      if (sigStrong) sigStrong.textContent = selected?.name || speakerId;
      if (sigSpan) {
        const local = c.provider === "local_whisper_piper";
        const provider = PROVIDERS.find(([id]) => id === c.provider)?.[1] ?? "Voice provider";
        sigSpan.textContent = selected?.style || selected?.accent || (local ? localEngine(c) : provider);
      }
    }
  }

  async previewVoice(id: string): Promise<void> {
    if (this.host.active() || this.host.starting()) {
      this.previewNote = "End Live Voice to preview another speaker.";
      this.syncPreviewDom();
      return;
    }
    const c = this.host.cfg();
    if (!c) return;
    if (this.previewVoiceId === id || this.previewLoadingId === id) {
      this.stopPreview(false);
      this.previewNote = "";
      this.syncPreviewDom();
      return;
    }
    this.stopPreview(false);
    const all = this.catalogVoicesFor(c);
    const opt = all.find((v) => v.id === id);
    const displayName = opt?.name || id;
    if (state.demo) {
      this.previewNote = "Preview is off in demo mode.";
      this.syncPreviewDom();
      return;
    }
    const lease = audioArbiter.acquire("preview", () => {
      if (this.previewVoiceId === id || this.previewLoadingId === id) this.stopPreview();
    });
    if (!lease) {
      this.previewNote = "Finish active playback before previewing another speaker.";
      this.syncPreviewDom();
      return;
    }
    this.previewLease = lease;
    const seq = ++this.previewSeq;
    const isSpanish =
      id === "ef_dora" || id.startsWith("es_") || (opt?.languageCode || "").toLowerCase().startsWith("es");
    const sample = isSpanish
      ? `Hola, soy ${displayName}, lista cuando quieras.`
      : `Hi, I'm ${displayName}, ready when you are.`;

    // Only use browser speechSynthesis when the user explicitly chose legacy on-device browser voices.
    if (this.usesBrowserVoices(c.provider)) {
      this.previewVoiceId = id;
      this.previewNote = "";
      this.syncPreviewDom();
      try {
        const synth = window.speechSynthesis;
        const voices = browserVoices();
        const langPrefix = (opt?.languageCode || "en-US").toLowerCase().slice(0, 2);
        const matched =
          voices.find((v) => v.name === id) ??
          voices.find((v) => v.lang.toLowerCase() === (opt?.languageCode || "").toLowerCase()) ??
          voices.find((v) => v.lang.toLowerCase().startsWith(langPrefix)) ??
          voices[0];
        if (seq !== this.previewSeq || this.host.active() || this.host.starting() || !lease.isActive()) {
          this.stopPreview();
          return;
        }
        if (synth && matched) {
          audioArbiter.cancelSpeechSynthesis();
          const u = new SpeechSynthesisUtterance(sample);
          u.voice = matched;
          u.lang = matched.lang || opt?.languageCode || "en-US";
          u.rate = c.speed ?? 1;
          u.onend = u.onerror = () => {
            if (seq === this.previewSeq) this.stopPreview();
          };
          synth.speak(u);
          return;
        }
      } catch (err) {
        console.warn("[voice-catalog] on-device preview unavailable:", err);
      }
      this.stopPreview(false);
      this.previewNote = "No on-device browser voice is available to preview.";
      this.syncPreviewDom();
      return;
    }

    if (!state.live) {
      this.stopPreview(false);
      this.previewNote = "Start the engine to preview this voice.";
      this.syncPreviewDom();
      return;
    }

    // Unlock Web Audio synchronously inside the user click gesture before network synthesis
    // so multi-second cloud/local loads never hit WebView2's 5s autoplay gesture expiry.
    const playbackCtx = audioArbiter.ensurePlaybackContext({ requireDecode: true });

    this.previewLoadingId = id;
    this.previewVoiceId = null;
    this.previewNote = `Loading preview for ${displayName}…`;
    this.syncPreviewDom();

    try {
      const local = c.provider === "local_whisper_piper";
      const engine = c.localVoiceSource ?? "built_in";
      const payload = local
        ? { text: sample, provider: c.provider, speaker: id, engine, builtIn: engine === "built_in" }
        : { text: sample, provider: c.provider, speaker: id };
      const res = await post<{ wavBase64?: string }>("/api/voice/synthesize", payload);
      if (seq !== this.previewSeq || this.host.active() || this.host.starting() || !lease.isActive()) {
        this.stopPreview();
        return;
      }
      if (!res?.wavBase64) {
        throw new Error("No preview audio was returned.");
      }
      const onFinished = () => {
        if (seq === this.previewSeq) this.stopPreview();
      };
      let player: AudioBufferSourceNode | HTMLAudioElement | null = null;
      let startPlayback: (() => Promise<void>) | null = null;
      if (playbackCtx) {
        try {
          if (playbackCtx.state === "suspended") await playbackCtx.resume();
          const bytes = Uint8Array.from(atob(res.wavBase64), (ch) => ch.charCodeAt(0));
          const buffer = await playbackCtx.decodeAudioData(bytes.buffer.slice(0));
          if (seq !== this.previewSeq || this.host.active() || this.host.starting() || !lease.isActive()) {
            this.stopPreview();
            return;
          }
          const wake = audioArbiter.playWakeLeadIn(playbackCtx);
          this.previewWakeStop = wake.stop;
          const src = playbackCtx.createBufferSource();
          src.buffer = buffer;
          src.playbackRate.value = c.speed ?? 1;
          src.connect(playbackCtx.destination);
          audioArbiter.trackSource(src);
          this.previewSource = src;
          player = src;
          const startAt = Math.max(playbackCtx.currentTime + 0.02, wake.endTime);
          startPlayback = async () => {
            src.start(startAt);
          };
        } catch (decodeErr) {
          console.warn("[voice-catalog] Web Audio preview decode fallback:", decodeErr);
        }
      }
      if (!player) {
        const media = new Audio(`data:audio/wav;base64,${res.wavBase64}`);
        this.previewAudio = media;
        audioArbiter.trackMedia(media);
        media.defaultPlaybackRate = media.playbackRate = c.speed ?? 1;
        player = media;
        startPlayback = () => media.play();
      }
      this.previewLoadingId = null;
      this.previewVoiceId = id;
      this.previewNote = "";
      player.onended = onFinished;
      if ("onerror" in player) player.onerror = onFinished;
      this.syncPreviewDom();
      await startPlayback!();
    } catch (err) {
      if (seq !== this.previewSeq) return;
      console.warn("[voice-catalog] neural voice preview failed:", err);
      const msg =
        err instanceof Error && err.message.trim()
          ? err.message.trim()
          : "Could not preview this voice right now.";
      this.stopPreview(false);
      this.previewNote = msg;
      this.syncPreviewDom();
    }
  }

  private settingsSpeakerOptions(shown: VoiceOption[], selected: string): string {
    const prompt =
      shown.length && !shown.some((v) => v.id === selected)
        ? '<option value="" disabled selected>Choose a voice</option>'
        : "";
    if (!shown.length) return `<option value="" disabled>No matching voices</option>`;
    return (
      prompt +
      shown
        .map(
          (v) =>
            `<option value="${esc(v.id)}" ${v.id === selected ? "selected" : ""}>${esc(this.voiceOptionLabel(v))}</option>`,
        )
        .join("")
    );
  }

  private setupHtml(c: VoiceConfig): string {
    const cloud = CLOUD_KEY_META[c.provider];
    if (!cloud || c.keychainConfigured?.[c.provider]) return "";
    const busy = this.voiceKeyBusy ? "disabled" : "";
    return `<div class="sv-key" data-testid="voice-key-setup">
      <div><label for="voice-inline-key">${icon("lock", 15)} ${esc(cloud.label)} API key</label>
        <button class="sv-link" type="button" data-act="voice-open-url" data-url="${esc(cloud.url)}">Get a key ${icon("external", 13)}</button></div>
      <div data-testid="voice-inline-key-bar">
        <input class="field" id="voice-inline-key" type="password" spellcheck="false" autocapitalize="off" autocomplete="new-password" placeholder="Paste your key" aria-label="${esc(cloud.label)} API key" aria-describedby="sv-key-note" ${busy}>
        <button type="button" class="btn-sec" data-act="voice-inline-key-save" data-env="${esc(cloud.envName)}" data-testid="voice-inline-key-save" ${busy}>${this.voiceKeyBusy ? "Saving…" : "Save key"}</button>
      </div>
      <p id="sv-key-note">${state.demo ? "Demo only. Use sample text and keep real keys out of the demo." : "Stored in your encrypted keychain for all projects."}</p>
      ${this.voiceKeyError ? `<p role="alert">${esc(this.voiceKeyError)}</p>` : ""}
    </div>`;
  }

  voiceSettingsHtml(): string {
    const c = this.host.cfg();
    if (!c) {
      return `<div class="sv-unavailable" role="status">${icon("micOff", 22)}<div><strong>Voice is unavailable</strong><p>Start the engine to choose a provider and speaker.</p></div></div>`;
    }
    const data = this.buildBrowserData(c);
    const { allVoices } = data;
    const useBrowser = allVoices.length >= VOICE_BROWSER_MIN;
    const local = c.provider === "local_whisper_piper";
    const selected = allVoices.find((v) => v.id === c.speaker);
    const device = this.usesBrowserVoices(c.provider);
    const title = selected?.name || (device ? "Device voice" : c.speaker || "Default");
    const current = this.host.activeSpeaker();
    const provider = PROVIDERS.find(([id]) => id === c.provider)?.[1] ?? "Voice provider";
    const browser = !local && this.host.bridgeTransport() === "browser_fallback";
    const engine = localEngine(c);
    const route = state.demo
      ? "Demo only. The microphone stays off."
      : browser
        ? "Without a key you can type or choose browser speech. Browser recognition may use an online service."
        : local
          ? `Whisper transcribes audio and ${engine} reads replies on this computer. Your chat model still receives text.`
          : `${provider} processes your audio in the cloud. A detected key doesn’t confirm account access. Provider fees may apply.`;
    const effect = device
      ? allVoices.length
        ? "The next reply uses the device voice you choose."
        : "No on-device voice found. Read replies in chat or start Piper."
      : browser
        ? `Save a key to use ${provider}. Cloud usage may incur fees.`
        : local
          ? "Voice and speed apply to the next reply."
          : `${this.host.active() && current && current !== c.speaker ? `Current call · ${allVoices.find((v) => v.id === current)?.name || current}. ` : ""}Voice changes on the next call. Speed changes on the next playback.`;
    const smallVoices = !useBrowser
      ? !this.usesBrowserVoices(c.provider) && c.speaker && !allVoices.some((v) => v.id === c.speaker)
        ? [{ id: c.speaker, name: c.speaker, gender: "", languageCode: "en-US", accent: "", style: "", classic: true }, ...allVoices]
        : allVoices
      : [];
    const smallLoading = this.previewLoadingId === c.speaker;
    const smallPlaying = this.previewVoiceId === c.speaker;
    const pickerHtml = useBrowser
      ? this.browserHtml(c, data)
      : `<div class="sv-small-picker">
          <select class="field" id="voice-speaker" data-testid="voice-speaker" data-vcfg="speaker" aria-label="Speaker" aria-describedby="sv-effect" ${!smallVoices.length ? "disabled" : ""}>${this.settingsSpeakerOptions(smallVoices, c.speaker)}</select>
          ${c.speaker ? `<button type="button" class="btn-sec sv-small-preview${smallPlaying ? " is-playing" : ""}${smallLoading ? " is-loading" : ""}" data-act="voice-preview" data-v="${esc(c.speaker)}" aria-busy="${smallLoading}" aria-label="${smallLoading ? "Cancel preview" : smallPlaying ? "Stop preview" : "Preview"} ${esc(title)}" title="${smallLoading ? "Loading preview…" : smallPlaying ? "Stop preview" : "Preview voice"}">${smallLoading ? loadingPreviewSvg : smallPlaying ? stopPreviewSvg : playSvg}<span>${smallLoading ? "Loading…" : smallPlaying ? "Stop" : "Preview"}</span></button>` : ""}
        </div>${this.previewNote ? `<p class="sv-preview-note" role="status">${esc(this.previewNote)}</p>` : ""}`;
    return `<div class="sv-body" data-testid="voice-settings">
      <div class="sv-grid">
        <div class="sv-source">
          <h3 id="sv-providers">Voice provider</h3>
          <div class="sv-providers" role="radiogroup" aria-labelledby="sv-providers">${PROVIDERS.map(([id, label]) => {
            const own = id === c.provider;
            const onDevice = id === "local_whisper_piper";
            const ready = !!c.keychainConfigured?.[id];
            return `<button type="button" role="radio" aria-checked="${own}" tabindex="${own ? 0 : -1}" data-testid="voice-provider-${id}" data-act="voice-provider" data-v="${id}" ${this.voiceKeyBusy ? "disabled" : ""}>
              <span class="sv-radio" aria-hidden="true"></span><span>${onDevice ? "Whisper + " + engine : esc(label)}</span>
              <small>${onDevice ? (ready ? "Local" : "Set up locally") : ready ? "Key detected" : "Needs key"}</small></button>`;
          }).join("")}</div>
          ${this.setupHtml(c)}
          <div class="sv-route">${icon(browser ? "globe" : local ? "monitor" : "link", 16)}<div>
            <strong>${esc(this.host.voiceRoute())}</strong><p>${esc(route)}</p>
          </div></div>
        </div>
        <div class="sv-controls">
          <h3>Voice and speed</h3>
          <div class="sv-signature">
            <div><strong>${esc(title)}</strong><span>${esc(selected?.style || selected?.accent || (local ? engine : provider))}</span></div>
            ${speakerWave}
          </div>
          <div class="sv-field"><div><label for="${useBrowser ? "voice-search" : "voice-speaker"}">Speaker voice</label><span>${allVoices.length.toLocaleString()} voices</span></div>
            ${pickerHtml}</div>
          <div class="sv-field"><div><label for="sv-speed">Voice speed</label><output for="sv-speed" id="voice-speed-val">${spdText(c.speed)}</output></div>
            <input type="range" id="sv-speed" min="0.75" max="1.75" step="0.05" value="${c.speed}" data-testid="voice-speed" data-vcfg="speed" aria-label="Speaking speed" aria-describedby="sv-effect" aria-valuetext="${spdText(c.speed)}">
            <div class="sv-scale" aria-hidden="true"><span>0.75×</span><span>1×</span><span>1.25×</span><span>1.5×</span><span>1.75×</span></div>
          </div>
          <p id="sv-effect">${esc(effect)}</p>
        </div>
      </div>
      <div class="sv-duplex"><div><strong>Hands-free conversation</strong><p id="sv-hands">Listen between turns and interrupt replies. Turn off to use the microphone one turn at a time.</p></div>
        <button type="button" class="switch" role="switch" aria-label="Hands-free duplex" aria-describedby="sv-hands" aria-checked="${c.duplex}" data-testid="voice-duplex-setting" data-act="voice-duplex-setting"></button>
      </div>
      ${
        local
          ? ""
          : `<div class="sv-duplex"><div><strong>Coordinate the workspace</strong>
              <p id="sv-workspace">${this.host.active() ? "End this call to change access. " : ""}Share project and chat names, model names, progress and available controls with ${esc(provider)} during live calls. Review assignments before work starts.</p></div>
              <button type="button" class="switch" role="switch" aria-label="Coordinate the workspace" aria-describedby="sv-workspace" aria-checked="${!!c.workspaceCoordinator}" data-act="voice-coordinator-setting" ${this.host.active() ? "disabled" : ""}></button>
            </div>`
      }
      ${localVoiceHtml(c, this.host.active())}
      ${voiceReadinessHtml()}
      <div class="sv-start"><span>${icon(this.host.ownsCall() && !this.host.micMuted() ? "mic" : "micOff", 16)} ${this.host.ownsCall() ? esc(this.host.stateLabel()) : "Microphone off. Choose Start when you’re ready."}</span>
        <button type="button" class="btn-cta" data-act="voice-open">${this.host.ownsCall() ? "Return to voice" : "Open voice"} ${icon("arrowr", 15)}</button></div>
    </div>`;
  }
}
