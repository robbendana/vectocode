"""A dense Fleet view against the production client and controlled local status events."""
import os
from pathlib import Path
import runpy
import unittest
from playwright.sync_api import expect

Menu = runpy.run_path(str(Path(__file__).with_name("desktop-menu.py")))["Menu"]


def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Overview(t) for t in ["test_quick_start","test_large_team", "test_capacity", "test_mobile", "test_twenty", "test_thirty"])


class Overview(Menu):
    def prepare(self, n, theme="dark", small=False):
        p = self.page
        if os.getenv("VECTOCODE_RETINA"):
            cdp=self.context.new_cdp_session(p)
            cdp.send("Emulation.setDeviceMetricsOverride",dict(width=1480,height=978,deviceScaleFactor=2,mobile=False))
        p.set_viewport_size(dict(width=1480, height=978))
        p.add_init_script("""window.__TAURI_INTERNALS__={invoke:async()=>null};
          localStorage.setItem("vc.rpWidth","640");
          localStorage.setItem("vc.appearance.v1", JSON.stringify({
            mode:"MODE", light:{background:"#F7F9FB",foreground:"#181B21",accent:"#539CFD"},
            dark:{background:"#0B0C0E",foreground:"#EEF2F6",accent:"#81B6FF"},
            font:"Inter",size:SIZE,contrast:"default",steps:"default",reduced:false,seasonal:false
          }));""".replace("MODE",theme).replace("SIZE","19" if small else "14"))
        engine, calls, posts, routes = self.fleet_fixture()
        routes["/api/system/info"]=dict(totalRamGb=16, availableRamGb=9.8, cpuCount=8,
                    activeHeavyBuilds=0, ramHeavyBuildCap=4, recommendedFleetSlots=2)
        original = routes["/api/fleet/preview"]
        def preview(route):
            class Reply:
                request=route.request
                def fulfill(self,json):
                    json["ramCap"]=routes["/api/system/info"].get("ramHeavyBuildCap",4)
                    json["maxParallel"]=min(json["maxParallel"],json["ramCap"])
                    route.fulfill(json=json)
            original(Reply())
        routes["/api/fleet/preview"]=preview
        base=engine["workers"][0]
        tasks=["Sign up","Password reset","Search","Gallery","Playback","Checkout","Navigation","Cart",
               "Settings","Profile","Bookmarks","File upload","Payments","Notifications","Live chat","Billing",
               "Session restore","Focus order","Sync","Backups","Accounts","Shortcuts","Formatting","History",
               "Localization","Invites","Onboarding","Downloads","Export","Feedback","Subscriptions","Support"]
        def item(i):
            task=tasks[i%len(tasks)]
            return dict(base,id=f"w{i+1}",name=f"{task} · "+("Desktop" if i<32 else "Mobile"),
                        role="Accessibility" if i%2==0 else "UI engineer",folder=f"src/{task.lower().replace(' ','-')}",
                        task=f"Check the {task.lower()} screen after an interrupted session.",
                        check="Confirm that the draft and keyboard focus return.", dependsOn=[])
        engine["workers"]=[item(i) for i in range(n)]
        start=1730000000000
        def detail(route):
            workers=[]
            board=[]
            for i,w in enumerate(calls[-1]["workers"]):
                status=w.get("status","running")
                received=w.get("received",[])
                workers.append(dict(w,status=status,received=received,
                         summary="Checking focus and saved input." if status=="running" else status))
                if status!="queued":
                    board.append(dict(workerId=w["id"],status="running",at=start+1000*i,received=received,summary=""))
                if status not in ("running","queued"):
                    board.append(dict(workerId=w["id"],status=status,at=start+100000+i*1000,
                                  received=[],summary="Check finished." if status=="completed" else "Waiting for the test server."))
            route.fulfill(json=dict(calls[-1],id="run_fleet_one", status="running", workers=workers,
                    board=sorted(board,key=lambda e:e["at"]),integrationStatus="waiting",startedAtMs=start,observedAtMs=start+493000))
        routes["/api/fleet/runs/run_fleet_one"]=detail
        self.choose("a")
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        p.locator("#fleet-goal").fill("Check recovery across desktop and mobile after a restart.")
        self.routes=routes
        self.calls=calls
        self.engine=engine

    def launch(self,n):
        self.routes["/api/system/info"].update(totalRamGb=512,availableRamGb=303,cpuCount=96,
                           ramHeavyBuildCap=n, recommendedFleetSlots=64)
        p=self.page
        p.locator("#fleet-setup summary").first.click()
        p.locator("#fleet-slots").fill(str(n))
        p.locator("#fleet-slots").press("Tab")
        self.action("fleet-preview").click()
        self.action("fleet-start").click()
        expect(p.locator(".fleet-index button")).to_have_count(n)
        expect(p.locator(".fleet-states")).to_contain_text(f"{n} running")

    def shot(self,name):
        p=self.page
        for sel in [".vc-work-page",".fleet-index"]:
            if p.locator(sel).count():
                self.assertTrue(p.locator(sel).evaluate("e=>e.scrollWidth<=e.clientWidth+1"))
        p.locator(".vc-work-page").evaluate("e=>e.scrollTop=0")
        p.mouse.move(1,1)
        p.evaluate("document.activeElement.blur()")
        if folder:=os.getenv("VECTOCODE_MENU_SHOTS"):
            p.locator(".vc-work-page").screenshot(path=Path(folder)/(name+"-panel.png"))
        self.capture(name)

    def test_quick_start(self):
        p=self.page
        self.prepare(3)
        one,two,three=self.engine["workers"]
        one.update(name="Form",role="UI engineer", folder="ui", task="Keep the signup button visible on phones.", readOnly=False)
        two.update(name="Keyboard", role="Accessibility", folder="ui",task="Check that Tab reaches the button.")
        three.update(name="Tests",role="Test engineer",folder="tests",task="Test the form at 320 and 390 pixels.", readOnly=False)
        p.locator("#fleet-goal").fill("Fix the signup form on phones and test it.")
        expect(p.locator("#fleet-slots")).to_be_hidden()
        expect(p.locator(".vc-work-page input:visible")).to_have_count(0)
        self.shot("fleet-goal")
        self.action("fleet-preview").click()
        expect(p.locator(".fleet-brief-list li")).to_have_count(3)
        expect(p.locator(".fleet-brief")).to_contain_text("Read only")
        expect(p.locator(".fleet-brief")).to_contain_text("May edit")
        expect(self.action("fleet-start")).to_be_in_viewport(ratio=1)
        self.shot("fleet-start")
        p.set_viewport_size(dict(width=1000,height=720))
        expect(self.action("fleet-start")).to_be_in_viewport(ratio=1)
        self.shot("fleet-start-split")
        self.assertEqual(len(self.calls),1)
        self.action("fleet-start").click()
        expect(p.locator(".fleet-map")).to_be_visible()
        self.assertEqual(len(self.calls),2)
        expect(self.action("fleet-stop")).to_be_visible()

    def test_large_team(self):
        p=self.page
        self.prepare(40)
        self.launch(40)
        grid=p.locator(".fleet-index")
        grid.locator('[data-id="w17"]').click()
        expect(p.locator(".fleet-task")).to_contain_text("session restore")
        self.shot("forty-running")
        grid.locator('[data-id="w17"]').press("End")
        expect(grid.locator('[data-id="w40"]')).to_be_focused()
        grid.locator('[data-id="w40"]').press("Home")
        grid.locator('[data-id="w1"]').press("ArrowRight")
        grid.locator('[data-id="w2"]').press("ArrowUp")
        expect(grid.locator('[data-id="w2"]')).to_be_focused()
        p.locator("#fleet-owner").select_option("w17")
        plan=self.calls[-1]["workers"]
        for i,w in enumerate(plan):
            w["status"]="completed" if i<16 else "blocked" if i in (22,28) else "queued" if i>29 else "running"
        plan[16].update(dependsOn=["w1","w3","w5"],received=["w1","w3","w5"])
        for w in plan[30:]:
            w["dependsOn"]=["w17"]
        self.action("fleet-refresh").click()
        expect(p.locator(".fleet-states")).to_contain_text("2 need attention")
        expect(p.locator(".fleet-relay")).to_contain_text("3 reports")
        expect(p.locator(".fleet-relay")).to_contain_text("10 agents")
        self.shot("forty-mixed")
        self.action("fleet-view",'[data-id="activity"]').click()
        p.locator("#fleet-owner").select_option("w3")
        expect(p.locator(".fleet-event")).to_have_count(3)
        expect(p.locator(".fleet-history")).to_contain_text("Session restore")
        for w in plan[:-1]:
            w.update(status="completed",dependsOn=[],received=[])
        deps=[w["id"] for w in plan[:-1]]
        plan[-1].update(status="running",dependsOn=deps,received=deps)
        self.action("fleet-refresh").click()
        expect(p.locator(".fleet-history")).to_contain_text("39 reports")
        self.action("fleet-view",'[data-id="map"]').click()
        p.locator("#fleet-owner").select_option("w40")
        expect(p.locator(".fleet-reports > summary")).to_contain_text("39")
        p.locator(".fleet-reports > summary").click()
        expect(p.locator(".fleet-reports > details")).to_have_count(39)

    def test_twenty(self):
        self.prepare(20, "light")
        self.launch(20)
        self.shot("twenty-running")

    def test_thirty(self):
        self.prepare(30)
        self.launch(30)
        self.shot("thirty-running")

    def test_capacity(self):
        self.prepare(40, "light")
        p=self.page
        p.locator("#fleet-setup summary").first.click()
        field=p.locator("#fleet-slots")
        field.fill("40")
        self.action("fleet-recommended").click()
        expect(field).to_have_value("2")
        field.fill("40")
        field.press("Tab")
        expect(p.locator("#fleet-advice")).to_contain_text("Recommended now · 2")
        self.shot("fleet-recommendation")
        self.action("fleet-preview").click()
        self.action("fleet-customize").click()
        advice=p.locator(".fleet-advice").first
        expect(advice).to_contain_text("Up to 4")
        expect(advice).to_contain_text("36 will wait")
        self.action("fleet-recheck").click()
        expect(self.action("fleet-start")).to_be_enabled()
        self.action("fleet-recommended").click()
        expect(self.action("fleet-start")).to_be_disabled()
        self.action("fleet-recheck").click()
        expect(advice).to_contain_text("38 will wait")
        self.assertEqual(2,self.calls[-1]["maxParallel"])
        self.shot("fleet-two-slots")
        self.routes["/api/system/info"].update(recommendedFleetSlots=8,activeHeavyBuilds=1)
        self.action("fleet-recheck").click()
        expect(advice).to_contain_text("Recommended now · 3")
        expect(advice).to_contain_text("Hardware estimate · 8")
        self.routes["/api/system/info"].update(recommendedFleetSlots=0,availableRamGb=1)
        self.action("fleet-recheck").click()
        expect(advice).to_contain_text("Wait for more resources")
        self.routes["/api/system/info"]={}
        self.action("fleet-recheck").click()
        expect(advice).to_contain_text("estimate unavailable")

    def test_mobile(self):
        self.prepare(64, "light", True)
        self.launch(64)
        p=self.page
        p.set_viewport_size(dict(width=390,height=844))
        if not p.locator("body.m-rp").count():
            self.action("toggle-rp").click()
        p.locator("#fleet-owner").select_option("w64")
        expect(p.locator(".fleet-index [aria-pressed=true]")).to_contain_text("64")
        expect(p.locator(".fleet-range")).to_contain_text("64 / 64")
        self.shot("fleet-64-mobile")


if __name__=="__main__":
    unittest.main()
