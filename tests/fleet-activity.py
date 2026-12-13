"""Exercise two parallel assignments handing actual reports to a third on a poll."""
import os
from pathlib import Path
import runpy
import unittest
from playwright.sync_api import expect

Menu = runpy.run_path(str(Path(__file__).with_name("desktop-menu.py")))["Menu"]


def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Activity(t) for t in ["test_map","test_reduced"])


class Activity(Menu):
    def test_map(self):
        self.handoff("dark")

    def test_reduced(self):
        self.handoff("light")

    def handoff(self, mode):
        p = self.page
        p.set_viewport_size(dict(width=1480,height=946))
        reduced = mode == "light"
        p.emulate_media(reduced_motion="reduce" if reduced else "no-preference")
        p.add_init_script("""window.__TAURI_INTERNALS__={invoke:async()=>null};
          localStorage.setItem("vc.rpWidth","640");
          localStorage.setItem("vc.appearance.v1", JSON.stringify({
            mode:"MODE", light:{background:"#F7F9FB",foreground:"#181B21",accent:"#539CFD"},
            dark:{background:"#0B0C0E",foreground:"#EEF2F6",accent:"#81B6FF"},
            font:"Inter",size:14,contrast:"default",steps:"default",reduced:false,seasonal:false
          }));""".replace("MODE",mode))
        engine, calls, posts, routes = self.fleet_fixture()
        one, two, three = engine["workers"]
        one.update(name="Layout",role="UI engineer", task="Find why the submit button disappears on phones.",
                   check="Check 320 and 390 px.",folder="src")
        two.update(name="Input",role="Accessibility", task="Trace keyboard focus on the form.", dependsOn=[],
                   check="Check that Tab reaches the button.")
        three.update(name="Review",role="Reviewer",task="Compare both reports and recommend a regression test.",
                     dependsOn=["one","two"], check="Cover narrow screens and keyboard access.",folder="tests")
        start = 1730000000000
        def event(key,status,t,summary="",received=None):
            return dict(workerId=key,status=status,at=start+t*1000,summary=summary,received=received or [])
        rows = [event("one","running",0),event("two","running",1)]
        def detail(route):
            workers=[]
            for w in calls[-1]["workers"]:
                current = next((e for e in reversed(rows) if e["workerId"]==w["id"]),{})
                workers.append(dict(w,status=current.get("status","queued"),summary=current.get("summary",""),
                                    received=current.get("received",[])))
            route.fulfill(json=dict(calls[-1],id="run_fleet_one", status="running", workers=workers, board=rows,
                              integrationStatus="waiting",startedAtMs=start,observedAtMs=start+int(134000 if len(rows)>2 else 32000)))
        routes["/api/fleet/runs/run_fleet_one"] = detail
        self.choose("a")
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        p.locator("#fleet-goal").fill("Find out why people on phones can’t finish signing up.")
        self.action("fleet-preview").click()
        self.assertIsNone(calls[-1]["maxCalls"])
        self.assertIsNone(calls[-1]["maxMinutes"])
        expect(self.action("fleet-start")).to_be_enabled()
        self.action("fleet-start").click()
        expect(p.locator(".fleet-map")).to_contain_text("00:32")
        rows.extend([
            event("one","completed",51,"The email field pushes the button off screen at 320 px."),
            event("two","completed",80,"Tab reaches the button, but the focus ring is outside the viewport."),
            event("three","running",82,"Comparing both reports.",["one","two"])
        ])
        expect(p.locator(".fleet-transfer")).to_have_count(2)
        count = p.evaluate("""() => document.getAnimations().filter(a=>a.effect.target.matches('.fleet-transfer')).length""")
        self.assertEqual(count,0 if reduced else 2)
        expect(p.locator(".fleet-map")).to_contain_text("00:52")
        expect(p.locator(".fleet-map")).to_contain_text("01:19")
        self.capture(mode+"-fleet-map")
        self.action("fleet-view",'[data-id="activity"]').click()
        expect(p.locator(".fleet-timeline")).to_contain_text("UI engineer, Accessibility → Reviewer")
        expect(p.locator(".fleet-timeline")).to_contain_text("outside the viewport")
        self.capture(mode+"-fleet-activity")
        self.action("fleet-member",'[data-id="three"]').first.click()
        expect(p.locator(".fleet-task")).to_contain_text("both reports")
        p.locator(".fleet-scope details summary").first.click()
        expect(p.locator(".fleet-scope details p").first).to_contain_text("320 px")
        for width in (960,390):
            p.set_viewport_size(dict(width=width,height=720))
            if not p.locator("body.m-rp").count() and width<860:
                self.action("toggle-rp").click()
            expect(p.locator(".fleet-timeline")).to_be_visible()
            self.assertTrue(p.locator(".vc-work-page").evaluate("e=>e.scrollWidth<=e.clientWidth+1"))
            self.capture(f"{mode}-fleet-{width}")


if __name__ == "__main__":
    unittest.main()
