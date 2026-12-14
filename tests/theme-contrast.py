"""Measure text, icons and current selection against rendered workbench surfaces."""
from collections import Counter
from pathlib import Path
import runpy
import os
import unittest
from playwright.sync_api import expect

Menu = runpy.run_path(str(Path(__file__).with_name("desktop-menu.py")))["Menu"]
audit = Path(__file__).with_name("render-contrast.js").read_text()


def load_tests(loader, tests, pattern):
    return unittest.TestSuite([Themes("test_team_goal"), Themes("test_saved_themes"), Themes("test_all_20_heritage_presets")])


class Themes(Menu):
    def test_saved_themes(self):
        p = self.page
        chats = [dict(id="a", title="Sign-up form", worktree="main", gear="Quick",
                      projectId="one", shieldMode="Balanced", model="alpha")]
        content = "## Check the form\n\nUse **Tab** or [open the page](https://example.org).\n\n- Focus the `email` field.\n- Submit the form.\n\n```css\nform { display:grid }\n```"
        self.fixture({"/api/threads/a/messages": dict(messages=[
            dict(id="q", role="user", kind="chat", content="What should I test?"),
            dict(id="r", role="assistant", kind="chat", content=content)
        ])}, threads=chats)
        self.choose("a")
        expect(p.locator(".lead-text").last).to_contain_text("Focus")
        self.matrix(False)

    def test_team_goal(self):
        self.fleet_fixture()
        self.choose("a")
        self.matrix(True)

    def test_all_20_heritage_presets(self):
        p = self.page
        chats = [dict(id="a", title="Heritage check", worktree="main", gear="Quick",
                      projectId="one", shieldMode="Balanced", model="alpha")]
        content = "## Theme check\n\nCheck **contrast** on `code` and [links](https://example.org)."
        self.fixture({"/api/threads/a/messages": dict(messages=[
            dict(id="q", role="user", kind="chat", content="Verify all 20 coding heritage themes."),
            dict(id="r", role="assistant", kind="chat", content=content)
        ])}, threads=chats)
        self.choose("a")
        expect(p.locator(".lead-text").last).to_contain_text("contrast")
        p.evaluate("document.fonts.ready")
        p.add_style_tag(content="* { transition:none!important }")
        presets = [
            ("dark", "Platinum", "#0B0C0E", "#EEF2F6", "#D4E0ED"),
            ("dark", "Graphite", "#1B1C21", "#F5F7FA", "#BEC9D6"),
            ("dark", "Black", "#000000", "#FFFFFF", "#FFFFFF"),
            ("dark", "VT100 Phosphor", "#07110A", "#D9F6E0", "#4ADE80"),
            ("dark", "Amber CRT", "#140D06", "#F7E8D0", "#F5A524"),
            ("dark", "Lisp Machine", "#14111D", "#F2EEFA", "#C084FC"),
            ("dark", "Blueprint", "#0B1B2E", "#EDF5FF", "#38BDF8"),
            ("dark", "Gruvbox", "#1D2021", "#F2E5BC", "#FABD2F"),
            ("dark", "Solarized", "#002B36", "#DFECEC", "#2AA198"),
            ("dark", "Tokyo Night", "#1A1B26", "#E2E8FF", "#7AA2F7"),
            ("light", "Paper", "#F7F9FB", "#181B21", "#54677E"),
            ("light", "Mist", "#EEEEEE", "#181818", "#228461"),
            ("light", "White", "#FFFFFF", "#101010", "#222222"),
            ("light", "Punch Card", "#F6EEDB", "#231B12", "#9A3412"),
            ("light", "Xerox Alto", "#F3F1EA", "#191815", "#2563EB"),
            ("light", "NeXTSTEP", "#E8EAEE", "#14161A", "#2B579A"),
            ("light", "Solarized Light", "#FDF6E3", "#1E353B", "#268BD2"),
            ("light", "Gruvbox Light", "#FBF1C7", "#282828", "#B57614"),
            ("light", "Nord Snow", "#ECEFF4", "#242933", "#3B6EA5"),
            ("light", "Blueprint Paper", "#EEF5FC", "#0F243D", "#0369A1"),
        ]
        errors = {}
        p.set_viewport_size(dict(width=1440, height=900))
        for mode, name, bg, fg, ac in presets:
            for contrast in ("default", "strong"):
                pref = dict(mode=mode, font="Inter", size=14, contrast=contrast,
                            steps="default", reduced=True, seasonal=False,
                            light=dict(background="#F7F9FB", foreground="#181B21", accent="#54677E"),
                            dark=dict(background="#0B0C0E", foreground="#EEF2F6", accent="#D4E0ED"))
                pref[mode] = dict(background=bg, foreground=fg, accent=ac)
                p.evaluate("""pref => {
                  localStorage.setItem("vc.appearance.v1",JSON.stringify(pref));
                  window.dispatchEvent(new StorageEvent("storage",{key:"vc.appearance.v1"}));
                  if (document.documentElement.dataset.vcAppearance!==pref.mode) throw Error("Theme rejected");
                }""", pref)
                data = p.evaluate(audit)
                for issue in data["failures"]:
                    errors.setdefault(f"{name}/{contrast}/{issue}", f"{name} ({mode}, {contrast}): {issue}")
        print(f"All 20 heritage presets x 2 contrast modes = 40 rendered checks, failures={len(errors)}")
        self.assertFalse(errors, "\n" + "\n".join(errors.values()))

    def matrix(self, team):
        p = self.page
        p.evaluate("document.fonts.ready")
        p.add_style_tag(content="* { transition:none!important }")
        errors = {}
        counts = Counter()
        total = 0
        for width, height in [(1440, 900), (390, 810)]:
            p.set_viewport_size(dict(width=width, height=height))
            if team:
                p.locator("#gear-btn").click()
                self.action("pick-gear",'[data-id="VectoHive"]').click()
                if p.locator('[data-act="guided-dismiss"]:visible').count():
                    self.action("guided-dismiss").click()
                if p.locator('[data-act="guided-expand"]:visible').count():
                    self.action("guided-expand").click()
                expect(p.locator(".field-mic:visible")).to_have_count(1)
                expect(p.locator("#fleet-goal")).to_have_value("")
            p.mouse.move(0, 0)
            p.wait_for_timeout(150)
            for mode, bg, fg in [
                ("light", "#F7F9FB", "#181B21"), ("light", "#EEEEEE", "#181818"),
                ("light", "#FFFFFF", "#101010"), ("dark", "#0B0C0E", "#EEF2F6"),
                ("dark", "#1B1C21", "#F5F7FA"), ("dark", "#000000", "#FFFFFF"),
                ("light", "#FFFAE9", "#663211"), ("dark", "#16282E", "#E2F1EC"),
                ("light", "#777777", "#000000"), ("dark", "#767676", "#FFFFFF"),
            ]:
                for i, accent in enumerate(["#D4E0ED", "#9DAAB9", "#539CFD", "#F3A1BE",
                                             "#CAB1F7", "#84DBB5", "#FFFFFF", "#000000",
                                             "#777777", bg, "#FFFF00", "#1230A4"]):
                    pref = dict(mode=mode, font="Inter", size=13 if i%2 else 19,
                                contrast="strong" if i%3==1 and bg not in ("#777777","#767676") else "default",
                                steps="default", reduced=True, seasonal=False,
                                light=dict(background="#FFFFFF", foreground="#111111", accent="#222222"),
                                dark=dict(background="#000000", foreground="#EEEEEE", accent="#EEEEEE"))
                    pref[mode] = dict(background=bg, foreground=fg, accent=accent)
                    p.evaluate("""pref => {
                      localStorage.setItem("vc.appearance.v1",JSON.stringify(pref));
                      window.dispatchEvent(new StorageEvent("storage",{key:"vc.appearance.v1"}));
                      if (document.documentElement.dataset.vcAppearance!==pref.mode) throw Error("Theme rejected");
                    }""", pref)
                    if team:
                        mic = p.locator(".spoken-field:has(#fleet-goal) .field-mic")
                        mic.scroll_into_view_if_needed()
                        self.assertTrue(mic.evaluate("""e=>{
                          const r=e.getBoundingClientRect(), t=document.querySelector('#fleet-goal').getBoundingClientRect();
                          return r.width>=30 && r.right<=innerWidth && r.bottom<=t.bottom && r.top>=t.top && r.right<=t.right-1 && r.left>=t.left && r.height>=30;
                        }"""))
                        if i == 2 and bg in ("#F7F9FB", "#0B0C0E") and (dest:=os.getenv("VECTOCODE_MENU_SHOTS")):
                            p.locator(".vc-work-page").screenshot(path=Path(dest)/f"team-goal-{mode}-{width}.png")
                    data = p.evaluate(audit)
                    total += 1
                    counts.update(data["checked"])
                    for issue in data["failures"]:
                        key = issue.split(" rgb")[0].split(" < ")[-1]
                        errors.setdefault(key, f"{width} {bg} {accent} {issue}")
            if team:
                if p.locator('[data-act="modes-close"]:visible').count():
                    self.action("modes-close").click()
                else:
                    p.keyboard.press("Escape")
                expect(p.locator("#fleet-goal")).to_be_hidden()
        self.assertGreater(counts["text"], total*5)
        print(f"{total} combinations, {dict(counts)}")
        self.assertFalse(errors, "\n"+"\n".join(errors.values()))


if __name__ == "__main__":
    unittest.main()
