import { getLang, setLang } from "../i18n";
import { isDesktop, native } from "../native";
import { acts } from "../actions";
import type { SettingDef } from "../generated/parity";
import { settingGroup, advancedGroup, rerenderSettings } from "./shared";

export function appearanceSectionHtml(items: SettingDef[]): string {
  return `<div class="hline-card">
    ${settingGroup("Window & notifications", items.filter((d) => d.key !== "statusLine"))}
    ${advancedGroup("Bottom status bar", items.filter((d) => d.key === "statusLine"))}
  </div>
  <div class="hline-card" style="margin-top:14px">
    <div class="hrow set-row" data-testid="language-switch"><div class="txt"><div class="t">Language</div><div class="s">Show menus and labels in English or Spanish.</div></div><div class="ctl"><div class="seg" role="group" aria-label="Language"><button class="${getLang() === "en" ? "on" : ""}" data-act="set-lang" data-l="en">English</button><button class="${getLang() === "es" ? "on" : ""}" data-act="set-lang" data-l="es">Espa&ntilde;ol</button></div></div></div>
    <div class="hrow set-row" data-testid="runtime-status"><div class="txt"><div class="t">App mode</div><div class="s"><span data-testid="runtime-badge">${isDesktop() ? "Native Desktop" : "Local Web Server"}</span>${native.caps ? ` · System tray ${native.caps.traySupported ? "ready" : "not active"} · Keep awake is ${native.caps.keepAwakeActive ? "on" : "off"}.` : "."}</div></div></div>
  </div>`;
}

export function registerAppearanceActions(): void {
  acts["set-lang"] = (b) => {
    setLang(b.dataset.l as "en" | "es");
    rerenderSettings();
  };
}
