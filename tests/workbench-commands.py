"""Run every published command from every work mode in fresh local chats."""
import json
import os
from pathlib import Path
import runpy
import sys
import shutil
from tempfile import TemporaryDirectory

director = runpy.run_path(str(Path(__file__).with_name("director-engine.py")))
ROOT = Path(__file__).resolve().parents[1]
catalog = json.loads((ROOT/"docs/PARITY-SCHEMA.json").read_text())["slashCommands"]
commands = [c["name"] for c in catalog]
modes = {"/spark":"Quick", "/lead":"Orchestrator", "/fleet":"VectoHive", "/path":"VectoFlow"}


results = dict(zip(commands, [
    "goal_ready", "mode_changed", "mode_changed", "mode_changed", "hive_active",
    "workspace_pulse", "thread_picker", "run_checks", "start_local_check", "start_local_check",
    "diff_loaded", "context_breakdown", "compaction", "quota_report", "doctor_report"
], strict=True))


def exercise(f):
    owner = director["fleet"]["setup"](f)
    project = owner["projectId"]
    for before in ["Quick","Orchestrator","VectoHive"]:
        def new():
            return f.api("threads",dict(projectId=project,title="Same title",gear=before,model="fixture-a",
                                        shieldMode="Balanced",provider="claude"))["thread"]["id"]
        t = new()
        for name in sorted(commands,key=lambda cmd:cmd in modes):
            if name in modes:
                t = new()
            line = name + (" Check the phone layout" if name in modes or name=="/goal" else "")
            result = f.api("commands/execute",dict(projectId=project,threadId=t,worktree="main",input=line))
            assert result["kind"]==results[name], (name,result["kind"],results[name])
            assert result["ok"] and result["kind"], (name,result)
            if name in modes:
                assert result["uiAction"]["gear"] == modes[name]
            if name=="/goal":
                assert result["data"]["gear"] == before and result["data"]["goalId"]
            threads=f.api(f"threads?projectId={project}")["threads"]
            row=next(v for v in threads if v["id"]==t)
            assert row["gear"] == modes.get(name,before), (name, row["gear"])
        print("PASS", before, len(commands))
    desktop(f, project)


def desktop(f, project):
    from playwright.sync_api import sync_playwright, expect
    with sync_playwright() as runtime:
        browser=runtime.chromium.launch(executable_path=os.getenv("CHROMIUM") or shutil.which("chromium"),
                                      args=["--disable-background-networking"])
        page=browser.new_page(viewport=dict(width=1450,height=900))
        page.set_default_timeout(8500)
        page.route("**/*", lambda route: route.continue_() if route.request.url.startswith(f.base+"/") else route.abort())
        page.add_init_script("localStorage.setItem('vc.project',"+json.dumps(project)+")")
        failures=[]
        page.on("pageerror", lambda exc: failures.append(str(exc)))
        def select(gear):
            row=f.api("threads",dict(projectId=project,title="Sign up",gear=gear,model="fixture-a",
                        shieldMode="Balanced",provider="claude"))["thread"]
            page.goto(f.base)
            tid=row['id']
            item=page.locator(f'[data-act=open-thread][data-id="{tid}"]').first
            item.click()
            expect(page.locator(f'[data-thread-item="{tid}"].active')).to_be_visible()
            return tid
        box=page.locator("#prompt")
        for gear in ("Quick","Orchestrator","VectoHive"):
            tid=select(gear)
            box.fill("/")
            options=page.locator("#slash-menu [role=option]")
            expect(options).to_have_count(len(commands))
            assert options.evaluate_all("items=>items.map(e=>e.dataset.command)")==commands
            box.fill("/lead")
            box.press("Tab")
            assert box.input_value().strip()=="/lead"
            box.fill("/goal Check the phone layout")
            endpoint="/api/fleet/preview" if gear=="VectoHive" else f"/api/threads/{tid}/runs"
            with page.expect_response(lambda r:r.url.endswith(endpoint) and r.request.method=="POST") as reply:
                box.press("Enter")
                expect(page.locator(".overlay-bg")).to_contain_text("project")
                page.locator("[data-yes]").click()
            assert reply.value.ok, reply.value.text()[:160]
            body=reply.value.request.post_data_json
            assert body["goalId"] and body.get("gear",gear)==gear
            if gear=="VectoHive":
                assert body["threadId"]==tid
                start=page.locator('[data-act="fleet-start"]')
                expect(start).to_be_visible()
                expect(start).to_be_enabled()
                with page.expect_response("**/api/fleet/start") as started:
                    start.click()
                assert started.value.ok, started.value.text()[:160]
                run=started.value.json()["run"]
                assert run["threadId"]==tid and run["id"].startswith("run_fleet_")
                def team_result():
                    data=f.api("fleet/runs/"+run["id"])
                    return data if data["status"]!="running" else None
                team=director["wait"](team_result, timeout=90)
                assert team["status"]=="completed", (team["status"],team.get("integrationStatus"),team.get("summary"),[(w["folder"],w.get("summary")) for w in team["workers"]])
                print("PASS Fleet started from one review and completed")
            else:
                def finished():
                    rows=f.api(f"threads/{tid}/runs")["runs"]
                    return rows[0] if rows and rows[0]["status"]!="running" else None
                run=director["wait"](finished,timeout=90)
                assert run["status"]=="completed" and "exit 0" in run["outputText"],run["status"]
            print("PASS",gear,"goal reached",endpoint.split("/")[-1])
        for cmd, kind in [("/code-review","review"),("/security","security")]:
            tid=select("Quick")
            box.fill(cmd)
            with page.expect_response(lambda r:r.url.endswith("/checks") and r.request.method=="POST") as reply:
                box.press("Enter")
            assert reply.value.ok, reply.value.text()[:140]
            req=reply.value.request.post_data_json
            assert req["kind"]==kind and req["threadId"]==tid,req
            assert reply.value.json()["reports"]
            print("PASS",cmd,"started local check")
        assert not failures, failures
        browser.close()


if __name__=="__main__":
    with TemporaryDirectory() as temp:
        f=director["Fixture"](Path(temp),str(Path(sys.argv[1]).resolve()))
        try:
            director["install"](f)
            (f.root/"ui").mkdir(exist_ok=True)
            director["fleet"]["fixture"]["link_dir"](
                f.root/"ui"/"dist",
                Path(os.getenv("VECTOCODE_UI_DIST",ROOT/"ui/dist")).resolve(),
            )
            exercise(f)
        finally:
            f.stop()
