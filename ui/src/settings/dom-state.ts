import { esc, icon } from "../dom";
import { syncVoiceSettingsDraft } from "../voice";
import { concealVaultPasswords } from "../vault-view";
import { settingsState, activeSec } from "./shared";

export interface FocusSnapshot {
  selector: string | null;
  focusableIdx: number | null;
  foldSummaryKey: string | null;
  isText: boolean;
  val: string;
  sel: [number | null, number | null] | null;
  kvSnap: { sv: string; rows: { k: string; v: string }[]; disabled: boolean } | null;
}

export function applySearchFilter(page: HTMLElement): void {
  const qv = settingsState.searchQ.trim().toLowerCase();
  const cur = activeSec();
  page.querySelectorAll<HTMLElement>(".set-pane").forEach((pane) => {
    const rows = Array.from(pane.querySelectorAll<HTMLElement>(".set-row"));
    const folds = Array.from(pane.querySelectorAll<HTMLDetailsElement>("details.adv-fold"));
    const connPanels = Array.from(pane.querySelectorAll<HTMLElement>(".conn-tab-panel"));
    if (!qv) {
      pane.hidden = pane.dataset.section !== cur;
      rows.forEach((r) => { r.hidden = false; });
      connPanels.forEach((p) => { p.hidden = p.dataset.connPanel !== settingsState.connSubTab; });
      folds.forEach((f) => {
        f.hidden = false;
        if (f.dataset.searchOpen === "1") {
          f.open = false;
          delete f.dataset.searchOpen;
        }
      });
      return;
    }
    if (pane.dataset.section === "project") {
      pane.hidden = true;
      return;
    }
    connPanels.forEach((p) => { p.hidden = false; });
    let anyRow = false;
    for (const r of rows) {
      const nestedKeys = Array.from(r.querySelectorAll<HTMLElement>("[data-setting-key]")).map((el) => el.dataset.settingKey ?? "").join(" ");
      const hay = `${r.dataset.settingKey ?? ""} ${nestedKeys} ${r.textContent ?? ""}`.toLowerCase();
      const hit = hay.includes(qv);
      r.hidden = !hit;
      if (hit) anyRow = true;
    }
    for (const p of connPanels) {
      const pRows = Array.from(p.querySelectorAll<HTMLElement>(".set-row"));
      const pHit = pRows.some((r) => !r.hidden) || (p.textContent ?? "").toLowerCase().includes(qv);
      p.hidden = !pHit;
      if (pHit) anyRow = true;
    }
    for (const f of folds) {
      if (f.classList.contains("scope-fold")) {
        f.hidden = false;
        if (!f.open) { f.open = true; f.dataset.searchOpen = "1"; }
        continue;
      }
      const innerRows = Array.from(f.querySelectorAll<HTMLElement>(".set-row"));
      const innerHit = innerRows.length
        ? innerRows.some((r) => !r.hidden)
        : (f.textContent ?? "").toLowerCase().includes(qv) || Array.from(f.querySelectorAll<HTMLElement>("[data-setting-key]")).some((el) => (el.dataset.settingKey ?? "").toLowerCase().includes(qv));
      if (innerHit) {
        f.hidden = false;
        if (!f.open) { f.open = true; f.dataset.searchOpen = "1"; }
      } else if (innerRows.length) {
        f.hidden = true;
      }
    }
    const secHit = (pane.dataset.title ?? "").toLowerCase().includes(qv) || (!rows.length && (pane.textContent ?? "").toLowerCase().includes(qv));
    if (secHit && !anyRow) rows.forEach((r) => { r.hidden = false; });
    pane.hidden = !(anyRow || secHit);
  });
  const empty = page.querySelector<HTMLElement>("#settings-no-matches");
  if (page.querySelector("#sec-vault[hidden]")) concealVaultPasswords();
  syncVoiceSettingsDraft();
  if (empty) empty.hidden = !qv || !!page.querySelector(".set-pane:not([hidden])");
}

export function foldKeyFor(f: HTMLDetailsElement): string | null {
  const sec = f.closest<HTMLElement>("[data-section]")?.dataset.section;
  if (!sec) return null;
  if (f.classList.contains("scope-fold")) return `${sec}::scope-fold`;
  if (f.dataset.foldId) return `${sec}::fold::${f.dataset.foldId}`;
  if (f.dataset.forVoice) return `${sec}::local::${f.dataset.forVoice}`;
  const skEl = f.closest<HTMLElement>("[data-setting-key]");
  if (skEl?.dataset.settingKey) {
    const idx = Array.from(skEl.querySelectorAll<HTMLDetailsElement>("details.adv-fold")).indexOf(f);
    return `${sec}::key::${skEl.dataset.settingKey}::${idx}`;
  }
  const secEl = f.closest<HTMLElement>("[data-section]")!;
  const folds = Array.from(secEl.querySelectorAll<HTMLDetailsElement>("details.adv-fold"))
    .filter((x) => !x.classList.contains("scope-fold") && !x.closest("[data-setting-key]"));
  return `${sec}::sec::${folds.indexOf(f)}`;
}

export function captureFocusSnapshot(page: HTMLElement): FocusSnapshot | null {
  const curFocus = document.activeElement as HTMLElement | null;
  if (!curFocus || !page.contains(curFocus)) return null;

  let selector: string | null = null;
  let focusableIdx: number | null = null;
  let foldSummaryKey: string | null = null;
  let kvSnap: FocusSnapshot["kvSnap"] = null;

  const kvHost = curFocus.closest<HTMLElement>("[data-kv][data-sv]");
  const kvLine = curFocus.closest<HTMLElement>(".kv-line");
  if (kvHost?.dataset.sv) {
    const sv = kvHost.dataset.sv;
    const lines = Array.from(kvHost.querySelectorAll<HTMLElement>(".kv-line"));
    const idx = kvLine ? (kvLine.dataset.kvIdx ?? String(lines.indexOf(kvLine))) : "0";
    const addBtn = kvHost.querySelector<HTMLButtonElement>('[data-act="kv-add"]');
    kvSnap = {
      sv,
      disabled: !!addBtn?.disabled,
      rows: lines.map((line) => ({
        k: (line.querySelector<HTMLInputElement>("[data-kv-k]")?.value ?? ""),
        v: (line.querySelector<HTMLInputElement>("[data-kv-v]")?.value ?? ""),
      })),
    };
    const fieldSel = curFocus.hasAttribute("data-kv-k")
      ? "[data-kv-k]"
      : curFocus.hasAttribute("data-kv-v")
        ? "[data-kv-v]"
        : curFocus.dataset.act
          ? `[data-act="${CSS.escape(curFocus.dataset.act)}"]`
          : "";
    if (kvLine && fieldSel) {
      selector = `[data-kv][data-sv="${CSS.escape(sv)}"] .kv-line[data-kv-idx="${CSS.escape(idx)}"] ${fieldSel}`;
    }
  }

  if (!selector) {
    if (curFocus.id) {
      selector = `#${CSS.escape(curFocus.id)}`;
    } else if (curFocus.closest("[data-appearance-editor]")) {
      const attr = curFocus.getAttributeNames().find((key) => key.startsWith("data-vap-"));
      if (attr) selector = `[data-appearance-editor] [${attr}="${CSS.escape(curFocus.getAttribute(attr)!)}"]`;
      else if (curFocus.tagName === "SUMMARY") selector = "[data-appearance-editor] summary";
    } else if (curFocus.dataset.connId && curFocus.dataset.connField) {
      selector = `[data-conn-id="${CSS.escape(curFocus.dataset.connId)}"][data-conn-field="${CSS.escape(curFocus.dataset.connField)}"]`;
    } else if (curFocus.dataset.chipInput) {
      selector = `input[data-chip-input="${CSS.escape(curFocus.dataset.chipInput)}"]`;
    } else if (curFocus.dataset.vcfg) {
      selector = `[data-vcfg="${CSS.escape(curFocus.dataset.vcfg)}"]`;
    } else if (curFocus.dataset.act) {
      const parts = [`[data-act="${CSS.escape(curFocus.dataset.act)}"]`];
      for (const attr of ["sv", "sec", "scope", "val", "chip", "recipe", "tab", "v", "id", "name", "pack", "action", "filter", "mode"] as const) {
        const val = curFocus.dataset[attr];
        if (val) parts.push(`[data-${attr}="${CSS.escape(val)}"]`);
      }
      const secEl = curFocus.closest<HTMLElement>("[data-section]");
      selector = (secEl?.dataset.section ? `[data-section="${CSS.escape(secEl.dataset.section)}"] ` : "") + parts.join("");
    } else if (curFocus.dataset.sv) {
      const skEl = curFocus.closest<HTMLElement>("[data-setting-key]");
      const svSel = `${curFocus.localName}[data-sv="${CSS.escape(curFocus.dataset.sv)}"]`;
      selector = skEl?.dataset.settingKey
        ? `[data-setting-key="${CSS.escape(skEl.dataset.settingKey)}"] ${svSel}`
        : svSel;
    } else if (curFocus.tagName === "SUMMARY") {
      const fold = curFocus.closest<HTMLDetailsElement>("details.adv-fold");
      foldSummaryKey = fold ? foldKeyFor(fold) : null;
    } else {
      const skEl = curFocus.closest<HTMLElement>("[data-setting-key]");
      if (skEl?.dataset.settingKey) {
        const focusables = Array.from(skEl.querySelectorAll<HTMLElement>("input,textarea,select,button,summary,[tabindex]"));
        const idx = focusables.indexOf(curFocus);
        if (idx >= 0) {
          selector = `[data-setting-key="${CSS.escape(skEl.dataset.settingKey)}"]`;
          focusableIdx = idx;
        }
      }
    }
  }

  const isText = curFocus instanceof HTMLInputElement || curFocus instanceof HTMLTextAreaElement;
  let val = "";
  let sel: [number | null, number | null] | null = null;
  if (isText) {
    val = (curFocus as HTMLInputElement | HTMLTextAreaElement).value;
    try {
      sel = [
        (curFocus as HTMLInputElement | HTMLTextAreaElement).selectionStart,
        (curFocus as HTMLInputElement | HTMLTextAreaElement).selectionEnd,
      ];
    } catch {
      sel = null;
    }
  }
  return { selector, focusableIdx, foldSummaryKey, isText, val, sel, kvSnap };
}

export function restoreKvSnapshot(page: HTMLElement, focusSnap: FocusSnapshot | null): void {
  if (!focusSnap?.kvSnap) return;
  const kvHost = page.querySelector<HTMLElement>(`[data-kv][data-sv="${CSS.escape(focusSnap.kvSnap.sv)}"]`);
  if (!kvHost) return;
  const addBtnRow = kvHost.querySelector(".btn-row");
  kvHost.querySelectorAll(".kv-line").forEach((n) => n.remove());
  const disAttr = focusSnap.kvSnap.disabled ? "disabled" : "";
  focusSnap.kvSnap.rows.forEach((r, idx) => {
    const row = document.createElement("div");
    row.className = "kv-line";
    row.dataset.kvIdx = String(idx);
    row.innerHTML = `<input class="field mono" data-kv-k value="${esc(r.k)}" aria-label="Variable name" placeholder="NAME"><input class="field mono" data-kv-v value="${esc(r.v)}" aria-label="Value" placeholder="value"><button class="x-btn" data-act="kv-del" aria-label="Remove variable" ${disAttr}>${icon("x", 12)}</button>`;
    kvHost.insertBefore(row, addBtnRow);
  });
}

export function restoreFocusSnapshot(page: HTMLElement, focusSnap: FocusSnapshot | null): void {
  if (!focusSnap) return;
  let el: HTMLElement | null = null;
  if (focusSnap.foldSummaryKey) {
    for (const f of Array.from(page.querySelectorAll<HTMLDetailsElement>("details.adv-fold"))) {
      if (foldKeyFor(f) === focusSnap.foldSummaryKey) {
        el = f.querySelector("summary");
        break;
      }
    }
  } else if (focusSnap.selector) {
    const target = page.querySelector<HTMLElement>(focusSnap.selector);
    if (target && focusSnap.focusableIdx !== null) {
      const focusables = Array.from(target.querySelectorAll<HTMLElement>("input,textarea,select,button,summary,[tabindex]"));
      el = focusables[focusSnap.focusableIdx] ?? null;
    } else {
      el = target;
    }
  }
  if (!el || !page.contains(el) || el.closest("[hidden]")) return;
  if (focusSnap.isText && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) {
    if (!el.readOnly && !el.disabled && el.id !== "voice-inline-key" && el.type !== "file" && el.type !== "checkbox" && el.type !== "radio") {
      el.value = focusSnap.val;
    }
    el.focus({ preventScroll: true });
    if (focusSnap.sel && focusSnap.sel[0] !== null && focusSnap.sel[1] !== null && el.value.length >= focusSnap.sel[1]) {
      try {
        el.setSelectionRange(focusSnap.sel[0], focusSnap.sel[1]);
      } catch (err) {
        console.warn("selection restore skipped", err);
      }
    }
  } else {
    el.focus({ preventScroll: true });
  }
}
