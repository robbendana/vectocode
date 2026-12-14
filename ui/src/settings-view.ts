import { esc, icon, $ } from "./dom";
import "./settings-usage.css";
import { initializeAppearance, appearanceEditorHtml } from "./appearance";
import "./appearance.css";
import "./settings-dialog.css";
import "./settings-voice.css";
import "./settings-pages.css";
import { state, emit, on } from "./state";
import { tryGet } from "./api";
import { loadQuota } from "./data";
import { acts } from "./actions";
import { PARITY_SETTINGS } from "./generated/parity";
import { settingsReady, loadSettings } from "./settings-store";
import type { Provider, SysInfo } from "./types";
import { refreshVoice, resetVoiceSettingsDraft } from "./voice";
import { loadCaps } from "./native";
import { githubSettingsHtml, refreshGithubStatus } from "./github";
import { vaultSettingsHtml, refreshVaultData, openVaultTab } from "./vault-view";
import { initConnectorAccess } from "./connector-access";
import { refreshConnectors } from "./connectors-view";
import {
  type Sec, SECTIONS, GROUPS, SECTION_ICONS, LEGACY_SEC, settingsState,
  registerRerender, resolveTargetProject, activeSec, applyLegacyFocusHint,
  defs, settingsContext, scopeFoldHtml, control, collect, commit, addChipValue,
  expandStatusLine, registerCoreSettingActions,
} from "./settings/shared";
import {
  applySearchFilter, foldKeyFor, captureFocusSnapshot, restoreKvSnapshot, restoreFocusSnapshot,
} from "./settings/dom-state";
import { generalSectionHtml, registerGeneralActions } from "./settings/general";
import { appearanceSectionHtml, registerAppearanceActions } from "./settings/appearance";
import { providersSectionHtml, registerProviderActions } from "./settings/providers";
import { voiceSectionHtml, updateKokoroStatus, registerVoicePanelActions } from "./settings/voice-panel";
import {
  connectorsSectionHtml, safetyAndWorktreesHtml, workspaceSystemHtml, parityHtml, registerSafetyActions,
} from "./settings/safety";
import {
  openProjectSettings, loadProjectSettingsBundle, projectSettingsHtml, registerProjectActions,
} from "./settings/project";

export { openProjectSettings, expandStatusLine, parityHtml };

export function renderSettings(page: HTMLElement): void {
  const cur = activeSec();
  const before = page.querySelector<HTMLElement>(".settings-main");
  const nav = page.querySelector<HTMLElement>(".sr-nav");
  const sameSection = page.dataset.settingsSection === cur;
  const scroll = sameSection ? before?.scrollTop ?? 0 : 0;
  const voiceListScroll = sameSection ? before?.querySelector<HTMLElement>(".sv-vlist")?.scrollTop ?? 0 : 0;
  const voiceLangScroll = sameSection ? before?.querySelector<HTMLElement>(".sv-lang-list")?.scrollTop ?? 0 : 0;
  const railTop = nav?.scrollTop ?? 0, railLeft = nav?.scrollLeft ?? 0;
  page.dataset.settingsSection = cur;
  if (!page.dataset.settingsContext || !sameSection) settingsState.searchQ = "";
  const context = settingsContext();
  const sameContext = page.dataset.settingsContext === context;
  page.dataset.settingsContext = context;
  if (!sameContext) { settingsState.hookOut = {}; settingsState.customModelMode = null; }

  const covered = new Set(SECTIONS.flatMap((s) => s.ui));
  const orphans = [...new Set(PARITY_SETTINGS.map((s) => s.uiSection))].filter((u) => !covered.has(u));
  const secs = orphans.length
    ? [...SECTIONS, { id: "other", group: "Workspace & Safety", title: "More settings", blurb: "", ui: orphans }]
    : SECTIONS;

  const sectionHtml = (s: Sec) => {
    let inner = "";
    const items = defs(s.ui);
    if (s.id === "connectors") inner = connectorsSectionHtml(items);
    else if (s.id === "github") inner = githubSettingsHtml();
    else if (s.id === "voice") inner = voiceSectionHtml();
    else if (s.id === "vault") inner = vaultSettingsHtml();
    else if (s.id === "general") inner = generalSectionHtml(items);
    else if (s.id === "shield") inner = safetyAndWorktreesHtml(items);
    else if (s.id === "workspace") inner = workspaceSystemHtml(items);
    else if (s.id === "appearance") inner = appearanceSectionHtml(items);
    else if (s.id === "providers") inner = providersSectionHtml(s, items);
    else inner = `<div class="hline-card">${items.map(control).join("")}</div>`;

    const appearance = s.id === "appearance" ? `<div class="set-row" data-appearance-editor>${appearanceEditorHtml()}</div>` : "";
    const headingInfo = s.id === "appearance" ? `<span class="settings-device">${icon("monitor", 15)} This computer</span>`
      : s.id === "voice" ? `<span class="settings-device">${icon("monitor", 15)} All projects</span>`
      : s.id !== "providers" ? scopeFoldHtml(s) : "";
    const scopeAfter = s.id === "appearance" ? scopeFoldHtml(s) : "";
    return `<section class="set-pane" id="sec-${s.id}" aria-labelledby="settings-h-${s.id}" data-section="${s.id}" data-title="${esc(s.title)}" ${!settingsState.searchQ.trim() && cur !== s.id ? "hidden" : ""}>
      <div class="set-pane-head"><h2 id="settings-h-${s.id}">${esc(s.title)}</h2>${headingInfo}<p>${esc(s.blurb)}</p></div>${appearance}${scopeAfter}${inner}</section>`;
  };

  const targetProj = resolveTargetProject();
  const projectPaneHtml = targetProj
    ? `<section class="set-pane" id="sec-project" aria-labelledby="settings-h-project" data-section="project" data-title="Project Settings" ${cur !== "project" ? "hidden" : ""}>
        <div class="set-pane-head">
          <h2 id="settings-h-project">Project Settings · ${esc(targetProj.name)}</h2>
          <span class="settings-device">${icon("folder", 15)} Scoped to this project</span>
          <p>Folders, customizations token budget, and project-level overrides for ${esc(targetProj.name)}.</p>
        </div>
        ${projectSettingsHtml()}
      </section>`
    : "";

  const projectRailHtml = targetProj
    ? `<div class="sr-grp" role="group" aria-label="Project">
        <div class="sr-grp-label">Project</div>
        <button type="button" class="sr-btn ${cur === "project" ? "on" : ""}" data-act="sec-jump" aria-controls="sec-project" aria-current="${cur === "project"}" data-sec="project">${icon("layers", 17)}<span class="ell">${esc(targetProj.name)}</span></button>
      </div>`
    : "";

  const railHtml = projectRailHtml + GROUPS.map((g) => {
    const items = secs.filter((s) => s.group === g);
    return items.length
      ? `<div class="sr-grp" role="group" aria-label="${esc(g)}"><div class="sr-grp-label">${esc(g)}</div>${items.map((s) => `<button type="button" class="sr-btn ${cur === s.id ? "on" : ""}" data-act="sec-jump" aria-controls="sec-${s.id}" aria-current="${cur === s.id}" data-sec="${s.id}">${icon(SECTION_ICONS[s.id] ?? "grid", 17)}${esc(s.title)}</button>`).join("")}</div>`
      : "";
  }).join("");

  const savedFolds = new Map<string, boolean>();
  page.querySelectorAll<HTMLDetailsElement>("details.adv-fold").forEach((f) => {
    const fk = foldKeyFor(f);
    if (fk && f.dataset.searchOpen !== "1") savedFolds.set(fk, f.open);
  });
  const chipDrafts = new Map<string, string>();
  if (sameContext) page.querySelectorAll<HTMLInputElement>("input[data-chip-input]").forEach((inp) => {
    if (inp.dataset.chipInput && inp.value) chipDrafts.set(inp.dataset.chipInput, inp.value);
  });
  const focusSnap = sameContext ? captureFocusSnapshot(page) : null;

  page.innerHTML = `<header class="settings-bar"><div class="settings-bar-title"><h1>${cur === "project" && targetProj ? `Settings · ${esc(targetProj.name)}` : "Settings"}</h1></div>
    <button type="button" class="wb-btn" data-act="settings-close" aria-label="Close settings" title="Close settings (Esc)">${icon("x", 22)}</button>
    </header><div class="settings-page settings-shell">
    <aside class="settings-rail" aria-label="Settings categories">
      <div class="sr-search-wrap">${icon("search", 17)}<input class="field" id="settings-search" type="search" placeholder="Search settings" aria-label="Search settings" autocomplete="off" spellcheck="false" value="${esc(settingsState.searchQ)}"></div>
      <div class="sr-nav">${railHtml}</div>
    </aside>
    <div class="settings-main">
      ${settingsReady() ? "" : '<div role="status">Settings are loading. <button class="btn-sec btn-sm" data-act="reload-settings">Reload settings</button></div>'}
      <div role="status" id="settings-no-matches" hidden>No matching settings. Try another name or clear the search.</div>
      ${projectPaneHtml}
      ${secs.map(sectionHtml).join("")}
    </div></div>`;
  const pb = $("#parity-box", page); if (pb) pb.innerHTML = parityHtml();

  if (settingsState.pendingFoldId) {
    const targetFold = page.querySelector<HTMLDetailsElement>(`details[data-fold-id="${CSS.escape(settingsState.pendingFoldId)}"]`);
    if (targetFold) targetFold.open = true;
    settingsState.pendingFoldId = "";
  }

  restoreKvSnapshot(page, focusSnap);
  chipDrafts.forEach((val, sv) => {
    const inp = page.querySelector<HTMLInputElement>(`input[data-chip-input="${CSS.escape(sv)}"]`);
    if (inp) inp.value = val;
  });
  if (savedFolds.size) {
    page.querySelectorAll<HTMLDetailsElement>("details.adv-fold").forEach((f) => {
      const fk = foldKeyFor(f);
      if (fk && savedFolds.has(fk)) f.open = savedFolds.get(fk)!;
    });
  }

  applySearchFilter(page);
  const details = page.querySelector<HTMLElement>(".settings-main")!;
  const rail = page.querySelector<HTMLElement>(".sr-nav")!;
  details.scrollTop = scroll;
  rail.scrollTop = railTop;
  rail.scrollLeft = railLeft;
  if (sameSection && voiceListScroll) {
    const vlist = page.querySelector<HTMLElement>(".sv-vlist");
    if (vlist) vlist.scrollTop = voiceListScroll;
  }
  if (sameSection && voiceLangScroll) {
    const llist = page.querySelector<HTMLElement>(".sv-lang-list");
    if (llist) llist.scrollTop = voiceLangScroll;
  }
  if (!sameSection) rail.querySelector(".sr-btn.on")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  restoreFocusSnapshot(page, focusSnap);
}

function rerender(): void {
  const page = document.getElementById("page");
  if (page && state.view === "settings") {
    const st = page.scrollTop;
    renderSettings(page);
    page.scrollTop = st;
  }
}

async function loadSettingsExtras(): Promise<void> {
  const [p, s, vp] = await Promise.all([
    tryGet<{ providers: Provider[] }>("/api/providers", { providers: [] }),
    tryGet<SysInfo | null>("/api/system/info", null),
    state.demo ? Promise.resolve(null) : tryGet<any>("/api/voice/packs", null),
  ]);
  settingsState.providers = p.providers;
  settingsState.quota = state.quota;
  settingsState.sys = s;
  updateKokoroStatus(vp);
  if (state.view === "settings") rerender();
}

export function initSettingsView(): void {
  registerRerender(rerender);
  initializeAppearance();
  initConnectorAccess();
  registerCoreSettingActions((projectId) => { void loadProjectSettingsBundle(projectId); });
  registerGeneralActions();
  registerAppearanceActions();
  registerProviderActions();
  registerVoicePanelActions();
  registerSafetyActions();
  registerProjectActions();

  let returnTo: HTMLElement | null = null;
  let showing = false;
  const close = (restoreComposer = false) => {
    if (state.view !== "settings") return;
    state.view = "chat";
    settingsState.projectSettingsId = null;
    emit("nav");
    const opener = !restoreComposer && returnTo?.isConnected && !returnTo.closest("[inert]") && returnTo.getClientRects().length ? returnTo : $("#prompt");
    opener?.focus({ preventScroll: true });
    returnTo = null;
  };
  acts["settings-close"] = () => close();
  acts["reload-settings"] = () => loadSettings();
  acts["sec-jump"] = (b) => {
    const raw = b.dataset.sec!;
    applyLegacyFocusHint(raw);
    state.settingsSection = raw === "project" ? "project" : (LEGACY_SEC[raw] ?? raw);
    const resolved = activeSec();
    if (resolved === "providers") void loadQuota(false);
    if (resolved === "project") {
      const target = resolveTargetProject();
      if (target) void loadProjectSettingsBundle(target.id);
    }
    settingsState.searchQ = "";
    const inp = document.getElementById("settings-search") as HTMLInputElement | null;
    if (inp) inp.value = "";
    const page = document.getElementById("page");
    if (page) {
      if (raw === "extensions" || settingsState.pendingFoldId || resolved === "project" || page.dataset.settingsSection === "project") {
        renderSettings(page);
      } else {
        page.querySelectorAll<HTMLElement>(".sr-btn").forEach((x) => {
          const active = x.dataset.sec === resolved;
          x.classList.toggle("on", active);
          x.setAttribute("aria-current", String(active));
        });
        page.dataset.settingsSection = resolved;
        applySearchFilter(page);
      }
      page.scrollTop = 0;
      page.querySelector<HTMLElement>(".settings-main")!.scrollTop = 0;
    }
    const vtab = b.dataset.vaultTab;
    if (vtab === "keys" || vtab === "passwords") openVaultTab(vtab);
  };

  document.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    if (target.id === "settings-layer") close();
    else if (state.view !== "settings") returnTo = target.closest<HTMLElement>('[data-act="open-set-sec"],[data-act="open-project-settings"],[data-act="nav"][data-view="settings"]');
  }, true);
  document.addEventListener("keydown", (event) => {
    if (state.view !== "settings" || event.defaultPrevented || event.isComposing ||
      document.querySelector(".overlay-bg,dialog[open],.pop,.menu.open")) return;
    const layer = document.getElementById("settings-layer");
    if (!layer || layer.hidden) return;
    if (event.key === "Escape") {
      event.preventDefault();
      close(true);
    } else if (event.key === "Tab") {
      const focusable = Array.from(layer.querySelectorAll<HTMLElement>('button,input,textarea,select,summary,a[href],[tabindex]'))
        .filter((node) => node.tabIndex >= 0 && !node.matches(":disabled") && node.getClientRects().length);
      const first = focusable[0], last = focusable.at(-1);
      if (!layer.contains(document.activeElement) || document.activeElement === (event.shiftKey ? first : last)) {
        event.preventDefault();
        (event.shiftKey ? last : first)?.focus();
      }
    }
  });
  on("nav", () => {
    if (state.view === "settings") {
      applyLegacyFocusHint(state.settingsSection);
      if (!showing) {
        showing = true;
        const selector = window.matchMedia("(pointer:coarse)").matches ? '[data-act="settings-close"]' : "#settings-search";
        document.querySelector<HTMLElement>(selector)?.focus({ preventScroll: true });
      }
      state.settingsSection = activeSec();
      if (state.settingsSection === "providers") void loadQuota(false);
      if (state.settingsSection === "project") {
        const target = resolveTargetProject();
        if (target) void loadProjectSettingsBundle(target.id);
      }
      void loadSettingsExtras(); void refreshVoice(); void loadCaps();
      void refreshGithubStatus(); void refreshVaultData(); void refreshConnectors();
    } else {
      showing = false;
      settingsState.projectSettingsId = null;
      resetVoiceSettingsDraft();
    }
  });
  for (const t of ["settings", "commands", "voice", "native", "github", "vault", "connectors"]) on(t, rerender);

  document.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.id === "settings-search") {
      settingsState.searchQ = t.value;
      const page = document.getElementById("page");
      if (page && state.view === "settings") {
        applySearchFilter(page);
        page.querySelector<HTMLElement>(".settings-main")!.scrollTop = 0;
      }
    } else if (t.dataset?.sv === "statusLine" && state.view === "settings") {
      const p = document.querySelector<HTMLElement>('[data-testid="statusline-preview"]');
      if (p) p.textContent = `Preview · ${expandStatusLine(t.value)}`;
    }
  });
  document.addEventListener("change", (e) => {
    if ((e.target as HTMLElement).id === "usage-period" && state.view === "settings") {
      settingsState.usagePeriod = (e.target as HTMLSelectElement).value === "all" ? "all" : "lastDay";
      rerender();
      return;
    }
    const t = e.target as HTMLElement; const sv = t.dataset?.sv ?? (t.closest("[data-kv]") as HTMLElement | null)?.dataset.sv;
    if (!sv || state.view !== "settings" || t.matches("button")) return;
    if (sv === "model" && (t as HTMLSelectElement).value === "__custom__") { settingsState.customModelMode = true; rerender(); return; }
    if (sv === "model") settingsState.customModelMode = null;
    void commit(sv, collect(sv));
  });
  document.addEventListener("keydown", (e) => {
    const t = e.target as HTMLElement;
    if (e.key === "Enter" && state.view === "settings") {
      if (t.matches("input[data-chip-input]")) {
        e.preventDefault();
        const inp = t as HTMLInputElement;
        const sv = inp.dataset.chipInput!;
        const val = inp.value.trim();
        if (val) { inp.value = ""; void addChipValue(sv, val); }
      } else if (t.matches("input[data-sv],input[data-kv-k],input[data-kv-v]")) {
        (t as HTMLInputElement).blur();
      }
    }
  });
}
