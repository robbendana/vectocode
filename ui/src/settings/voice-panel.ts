import { esc } from "../dom";
import { state, on, toast } from "../state";
import { post, tryGet, ApiError } from "../api";
import { acts } from "../actions";
import { confirmBox } from "../overlays";
import { voice, voiceSettingsHtml, refreshVoice } from "../voice";
import { refreshLocalPacks, type KokoroTier } from "../local-voice";
import { rerenderSettings, activeSec } from "./shared";

export type { KokoroTier };

export interface KokoroPackState {
  tier: KokoroTier;
  hqInstalled: boolean;
  hqReady: boolean;
  hqDetail?: string;
  hqDownloadBytes?: number;
  stdReady: boolean;
  stdDetail?: string;
}

let kokoroState: KokoroPackState | null = null;
let kokoroHqBusy = "";
let kokoroHqMsg = "";
let syncingPacks = false;

function isKokoroTier(v: unknown): v is KokoroTier {
  return v === "hd_onnx" || v === "standard_int8" || v === "none";
}

function isDiagnosticDetail(detail: string | undefined): boolean {
  const trimmed = detail?.trim();
  if (!trimmed) return false;
  if (/^Kokoro 1\.0 Hi-Fi \(kokoro-onnx\)/i.test(trimmed)) return false;
  return true;
}

function kokoroStatesEqual(a: KokoroPackState | null, b: KokoroPackState): boolean {
  if (!a) return false;
  return (
    a.tier === b.tier &&
    a.hqInstalled === b.hqInstalled &&
    a.hqReady === b.hqReady &&
    a.hqDetail === b.hqDetail &&
    a.hqDownloadBytes === b.hqDownloadBytes &&
    a.stdReady === b.stdReady &&
    a.stdDetail === b.stdDetail
  );
}

function patchKokoroCardDom(): boolean {
  const existing = document.querySelector<HTMLElement>('#sec-voice [data-testid="voice-pack-kokoro-hq"]');
  if (!existing) return false;
  existing.outerHTML = kokoroTierCardHtml();
  return true;
}

export function parseKokoroStatus(payload: any): KokoroPackState | null {
  if (!payload || typeof payload !== "object") return null;
  const hqObj = payload["kokoro-hq"] ?? payload.kokoroHq;
  const stdObj = payload.kokoro;
  const hasHqObj = hqObj && typeof hqObj === "object";
  const hasStdObj = stdObj && typeof stdObj === "object";
  const hasTier = isKokoroTier(payload.kokoroTier);
  const hasReadyFlag = typeof payload.kokoroHqReady === "boolean";
  if (!hasHqObj && !hasStdObj && !hasTier && !hasReadyFlag) return null;

  const hqInstalled = hasHqObj ? !!hqObj.installed : hasReadyFlag ? payload.kokoroHqReady : false;
  const hqReady = hasHqObj ? !!hqObj.ready : hasReadyFlag ? payload.kokoroHqReady : false;
  const stdReady = hasStdObj ? !!stdObj.ready : false;
  const tier: KokoroTier = hasTier
    ? payload.kokoroTier
    : hqReady
      ? "hd_onnx"
      : stdReady
        ? "standard_int8"
        : "none";

  return {
    tier,
    hqInstalled,
    hqReady,
    hqDetail: hasHqObj && typeof hqObj.detail === "string" ? hqObj.detail : undefined,
    hqDownloadBytes: hasHqObj && typeof hqObj.downloadBytes === "number" ? hqObj.downloadBytes : undefined,
    stdReady,
    stdDetail: hasStdObj && typeof stdObj.detail === "string" ? stdObj.detail : undefined,
  };
}

export function updateKokoroStatus(payload: any): boolean {
  const parsed = parseKokoroStatus(payload);
  if (!parsed) return false;
  if (kokoroStatesEqual(kokoroState, parsed)) return false;
  if (
    !kokoroState ||
    kokoroState.tier !== parsed.tier ||
    kokoroState.hqReady !== parsed.hqReady ||
    kokoroState.hqInstalled !== parsed.hqInstalled ||
    kokoroState.hqDetail !== parsed.hqDetail
  ) {
    kokoroHqMsg = "";
  }
  kokoroState = parsed;
  return true;
}

function effectiveKokoroState(): KokoroPackState | null {
  const cfgTier = (voice.status?.config as { kokoroTier?: unknown } | undefined)?.kokoroTier;
  if (kokoroState) {
    if (isKokoroTier(cfgTier) && cfgTier !== kokoroState.tier) {
      return {
        ...kokoroState,
        tier: cfgTier,
        hqReady: cfgTier === "hd_onnx",
        stdReady: cfgTier === "standard_int8" || kokoroState.stdReady,
      };
    }
    return kokoroState;
  }
  if (isKokoroTier(cfgTier)) {
    return {
      tier: cfgTier,
      hqInstalled: cfgTier === "hd_onnx",
      hqReady: cfgTier === "hd_onnx",
      stdReady: cfgTier === "standard_int8",
    };
  }
  return null;
}

export function kokoroTierCardHtml(): string {
  const busy = !!kokoroHqBusy;
  const st = effectiveKokoroState();
  const tier: KokoroTier = st?.tier ?? "none";
  const hqInstalled = !!st?.hqInstalled;
  const hqReady = !!st?.hqReady;
  const dis = state.demo || busy ? "disabled" : "";

  let pillCls = "";
  let dotCls = "dim";
  let statusLabel = state.demo ? "Requires local engine" : "Not installed";
  let subtitle = "Install Kokoro HD (kokoro-onnx) for fast offline neural speech in English & Spanish with zero word drops.";

  if (tier === "hd_onnx" || hqReady) {
    pillCls = "is-ready";
    dotCls = "green";
    statusLabel = "Kokoro HD (kokoro-onnx)";
    subtitle = "Fast offline neural voice engine active for natural English & Spanish replies with zero word drops.";
  } else if (hqInstalled && !hqReady) {
    pillCls = "is-warn";
    dotCls = "amber";
    statusLabel = tier === "standard_int8" ? "Standard (8-bit) · HD needs verification" : "Kokoro HD · Needs verification";
    subtitle = "Kokoro HD files are installed but not ready yet. Run Verify to check diagnostics or reinstall.";
  } else if (tier === "standard_int8") {
    pillCls = "is-warn";
    dotCls = "amber";
    statusLabel = "Standard (8-bit)";
    subtitle = "Built-in 8-bit Kokoro is active. Upgrade to Kokoro HD (kokoro-onnx) for faster streaming and natural English & Spanish voices.";
  }

  const sizeNote = !hqInstalled && st?.hqDownloadBytes
    ? ` (~${Math.ceil(st.hqDownloadBytes / 1e6)} MB download)`
    : "";

  const buttons = hqInstalled
    ? `<button type="button" class="btn-sec btn-sm" data-act="kokoro-hq-pack" data-action="verify" ${dis}>${kokoroHqBusy === "verify" ? "Verifying..." : "Verify"}</button>
       <button type="button" class="btn-ghost btn-sm btn-danger" data-act="kokoro-hq-pack" data-action="remove" ${dis}>${kokoroHqBusy === "remove" ? "Removing..." : "Remove"}</button>`
    : `<button type="button" class="btn-cta btn-sm" data-act="kokoro-hq-pack" data-action="install" ${dis}>${kokoroHqBusy === "install" ? "Installing..." : "Install Kokoro HD"}</button>`;

  const showDetail = !hqReady && st?.hqDetail && (hqInstalled || isDiagnosticDetail(st.hqDetail));
  const rawDetailNote = kokoroHqBusy
    ? (kokoroHqBusy === "install"
      ? "Installing Kokoro HD engine and voices..."
      : kokoroHqBusy === "verify"
        ? "Verifying Kokoro HD files..."
        : "Removing Kokoro HD...")
    : kokoroHqMsg || (showDetail ? st!.hqDetail! : "");
  const detailNote = rawDetailNote.replace(/\s+/g, " ").trim();

  return `<div class="sv-kokoro-hd set-row" data-testid="voice-pack-kokoro-hq" data-kokoro-tier="${esc(tier)}">
    <div class="sv-kokoro-hd-head">
      <div class="sv-kokoro-hd-info">
        <div class="sv-kokoro-hd-title">
          <span>Kokoro Voice Quality</span>
          <span class="sv-kokoro-hd-pill ${pillCls}" data-testid="kokoro-tier-badge"><span class="dot6 ${dotCls}" aria-hidden="true"></span>${esc(statusLabel)}</span>
        </div>
        <p class="sv-kokoro-hd-sub">${esc(subtitle)}${esc(sizeNote)}</p>
      </div>
      <div class="btn-row">${buttons}</div>
    </div>
    ${detailNote ? `<p class="sv-kokoro-hd-msg" role="status">${esc(detailNote)}</p>` : ""}
  </div>`;
}

export function voiceSectionHtml(): string {
  return voiceSettingsHtml() + kokoroTierCardHtml();
}

export function registerVoicePanelActions(): void {
  on("nav", () => {
    if (state.view !== "settings" && !kokoroHqBusy) kokoroHqMsg = "";
  });
  on("voice", () => {
    if (state.view !== "settings" || activeSec() !== "voice" || state.demo || kokoroHqBusy || syncingPacks) return;
    const cfgTier = (voice.status?.config as { kokoroTier?: unknown } | undefined)?.kokoroTier;
    if (!isKokoroTier(cfgTier)) return;
    if (!kokoroState || kokoroState.tier === cfgTier) return;
    syncingPacks = true;
    void tryGet<any>("/api/voice/packs", null).then((vp) => {
      const changed = updateKokoroStatus(vp);
      if (changed && state.view === "settings" && activeSec() === "voice") {
        if (!patchKokoroCardDom()) rerenderSettings();
      }
    }).finally(() => {
      syncingPacks = false;
    });
  });

  acts["kokoro-hq-pack"] = async (b) => {
    const action = b.dataset.action as "install" | "verify" | "remove" | undefined;
    if (!action || !["install", "verify", "remove"].includes(action) || state.demo || kokoroHqBusy) return;
    if (action === "remove") {
      if (!await confirmBox("Remove Kokoro HD?", "This removes the Kokoro HD fast engine from this computer. You can install it again later.", "Remove")) return;
    }
    kokoroHqBusy = action;
    kokoroHqMsg = "";
    if (!patchKokoroCardDom()) rerenderSettings();
    try {
      const res = await post<any>("/api/voice/packs", { pack: "kokoro-hq", action });
      const parsed = parseKokoroStatus(res);
      if (parsed) {
        kokoroState = parsed;
      } else if (action === "remove") {
        kokoroState = {
          tier: kokoroState?.stdReady ? "standard_int8" : "none",
          hqInstalled: false,
          hqReady: false,
          stdReady: !!kokoroState?.stdReady,
        };
      }
      kokoroHqMsg = action === "remove"
        ? (kokoroState?.stdReady ? "Kokoro HD removed. Standard (8-bit) remains available." : "Kokoro HD removed.")
        : kokoroState?.hqReady
          ? "Kokoro HD (kokoro-onnx) is ready on this computer."
          : kokoroState?.hqDetail || "Kokoro HD setup finished with warnings. Review status above.";
      toast(kokoroHqMsg, !kokoroState?.hqReady && action !== "remove");
      void refreshVoice();
      void refreshLocalPacks();
    } catch (e) {
      kokoroHqMsg = e instanceof ApiError && e.status === 0
        ? "Managing Kokoro HD requires the local engine."
        : (e as Error).message || "Could not update Kokoro HD.";
      toast(kokoroHqMsg, true);
    } finally {
      kokoroHqBusy = "";
      if (!patchKokoroCardDom()) rerenderSettings();
    }
  };
}
