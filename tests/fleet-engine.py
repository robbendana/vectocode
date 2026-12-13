"""Exercise Fleet and reviewed Path using temporary Git copies and inert CLI fixtures.
Run with Python 3 and the path to the locally built vectocode-server.
"""
import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
from threading import Barrier
from urllib.error import HTTPError
from urllib.request import Request, urlopen

fixture = runpy.run_path(str(Path(__file__).with_name("engine-recovery.py")))
Fixture, wait_for = fixture["Fixture"], fixture["wait_for"]


def put(f, endpoint, values):
    assert f.base.startswith("http://127.0.0.1:")
    request = Request(f.base + "/api/" + endpoint, method="PUT",
                      data=json.dumps(values).encode(), headers={"Content-Type": "application/json"})
    with urlopen(request, timeout=10) as reply:
        return json.load(reply)


def setup(f):
    # Optional CLI fixtures never contact a provider or execute project code.
    config = f.root / ".claude" / "settings.json"
    config.write_text(json.dumps({"availableModels": ["fixture-a", "fixture-b", "fixture-c"]}))
    cli = f.bin / "claude"
    source = cli.read_text()
    source = source.replace('if (root / "hold").exists():', '''
prompt = sys.argv[-1]
if "Team goal:" in prompt:
    folder = prompt.split("Assigned path: ",1)[1].split(". ",1)[0]
    if "write outside" in prompt:
        folder = "unowned"
    if "Create two" in prompt or "write outside" in prompt:
        Path(folder).mkdir(exist_ok=True)
        (Path(folder) / "change.txt").write_text(folder+chr(10))
if (root / "hold").exists():''')
    cli.write_text(source)
    for name in ("src", "tests"):
        (f.repo / name).mkdir()
        (f.repo / name / "example.txt").write_text("original\n")
    f.git("add", "src", "tests")
    f.git("-c", "user.name=Test", "-c", "user.email=test@local", "commit", "-m", "setup")
    f.start()
    project = f.api("projects", {"name": "Fleet fixture", "path": str(f.repo)})["project"]["id"]
    thread = f.api("threads", {"title": "Fleet", "projectId": project, "model": "fixture-a",
                               "provider": "claude", "gear": "VectoHive"})["thread"]["id"]
    runs = f"threads/{thread}/runs"
    # Seed both allowance windows through the existing local CLI usage parser.
    f.api(runs, {"gear": "Quick", "content": "Read the fixture", "model": "fixture-a", "provider": "claude"})
    wait_for(lambda: f.api(runs)["runs"][0]["status"] == "completed")
    return {"projectId": project, "threadId": thread}


def target(model):
    return {"provider": "claude", "model": "fixture-" + model}


def worker(name, folder, model):
    return dict(id=name, name=name, folder=folder, role="Test engineer", task="Exercise the assigned page",
                check="Verify the local fixture", pin=target(model))


def team(f, owner):
    workers = [worker("first", "src", "b"), dict(worker("second", "tests", "a"), dependsOn=["first"])]
    body = dict(**owner, workers=workers, goal="Create two test files", maxParallel=1,
                candidates=[target("a"), target("b"), target("c")], maxMinutes=5,
                independentReview=True, reviewer=target("c"), maxCalls=3)
    def preview(**changes):
        return f.api("fleet/preview", {**body, **changes})

    def start(plan, status=202, confirmed=True):
        assert plan["ready"], plan["blockers"]
        return f.api("fleet/start", dict(**owner, approvalId=plan["approvalId"], confirmed=confirmed), status)

    def finished(run):
        def read():
            state = f.api("fleet/runs/" + run["id"])
            return state if state["status"] != "running" else None
        return wait_for(read, timeout=30)

    before = len(f.calls("claude"))
    auto = preview(workers=[], goal="Fix the API and add tests")
    assert auto["ready"], auto["blockers"]
    assert len(auto["workers"]) == 2 and all(not w["pinned"] for w in auto["workers"])
    for blocked in (preview(reviewer=target("a")), preview(maxCalls=2),
                    preview(workers=[dict(workers[0], requiredTools=["Blender"])]),
                    preview(workers=[dict(workers[0], pin=target("missing"))])):
        assert not blocked["ready"] and not blocked["approvalId"], blocked
    f.api("fleet/preview", {**body, "workers": [dict(workers[0], dependsOn=["second"]), workers[1]]}, 400)
    f.api("fleet/preview", {**body, "workers": [workers[0], dict(workers[1], folder="src/sub")]}, 400)
    assert len(f.calls("claude")) == before
    prior = preview()
    repeated=preview()
    assert repeated["reviewVersion"]==prior["reviewVersion"] and repeated["approvalId"]!=prior["approvalId"]
    start(prior,409)
    prior=repeated
    forged=dict(**owner,approvalId=prior["approvalId"],confirmed=True,workers=[])
    try:
        urlopen(Request(f.base+"/api/fleet/start",data=json.dumps(forged).encode(),
                        headers={"Content-Type":"application/json"}),timeout=5)
        raise AssertionError("Start accepted a modified request")
    except HTTPError as error:
        assert error.code==422
    f.api("fleet/start", {**owner, "threadId":"another-thread", "approvalId":prior["approvalId"], "confirmed":True},409)
    replacement = preview(workers=[dict(workers[0],folder="lib"),workers[1]])
    start(prior,409)
    guard = f.root/"data"/"managed-settings.json"
    guard.write_text(json.dumps({"sandbox":{"allowWrite":["tests"]}}))
    start(replacement,409)
    f.api("fleet/preview",body,400)
    guard.write_text(json.dumps({"model":"fixture-b"}))
    managed=preview()
    assert not managed["ready"] and all(m["model"]=="fixture-b" or not m["eligible"] for m in managed["models"])
    guard.unlink()
    guard.write_text(json.dumps({"permissions":{"deny":["Edit(src/**)"]}}))
    f.api("fleet/preview",body,400)
    guard.unlink()
    prior=preview()
    start(prior, 409, False)
    (f.repo / "hello.txt").write_text("An edit during approval\n")
    start(prior, 409)
    assert prior["reviewVersion"]!=preview()["reviewVersion"]
    (f.repo / "hello.txt").write_text("first version\n")
    assert len(f.calls("claude")) == before
    print("PASS    Exact pins, distinct reviewer, automatic roles, DAG, tools, caps and stale approval")

    plan = preview()
    race=Barrier(2)
    def simultaneous_start():
        body=dict(**owner,approvalId=plan["approvalId"],confirmed=True)
        race.wait(timeout=8)
        try:
            reply=urlopen(Request(f.base+"/api/fleet/start",data=json.dumps(body).encode(),
                                  headers={"Content-Type":"application/json"}),timeout=30)
        except HTTPError as err:
            reply=err
        with reply:
            return reply.status,json.load(reply)
    with ThreadPoolExecutor(max_workers=2) as pool:
        attempts=[pool.submit(simultaneous_start) for _ in range(2)]
        replies=sorted((job.result() for job in attempts),key=lambda item:item[0])
    assert [code for code,_ in replies]==[202,409],replies
    run = replies[0][1]["run"]
    start(plan, 409)
    done = finished(run)
    assert done["status"] == "completed" and done["integrationStatus"] == "ready", done
    assert [w["model"] for w in done["workers"]] == ["fixture-b", "fixture-a"]
    assert all(w["pinned"] for w in done["workers"])
    calls = f.calls("claude")[before:]
    assert len(calls) == 2
    assert done["workers"][1]["received"]==["first"]
    assert [e["status"] for e in done["board"] if e["status"]!="tool"]==["running","completed","running","completed"]
    assert done["startedAtMs"]<=done["board"][0]["at"]<=done["board"][-1]["at"]<=done["observedAtMs"]
    predecessor=json.loads(calls[1]["args"][-1].split("separately.\n")[-1])["predecessors"]
    assert predecessor[0]["from"]=="first" and "stale label" in predecessor[0]["report"]
    assert [c["args"][c["args"].index("--model")+1] for c in calls] == ["fixture-b", "fixture-a"]
    combined = f.root / "data" / "worktrees" / owner["projectId"] / done["integrationWorktree"]
    for folder in ("src", "tests"):
        assert (combined / folder / "change.txt").read_text() == folder + "\n"
        assert not (f.repo / folder / "change.txt").exists()
    checks = f.api("runs/" + done["id"] + "/verification")["reports"]
    assert len(checks) == 3 and all(len(r["checks"]) == 5 for r in checks), checks
    assert next(r for r in checks if not r.get("worker"))["review"]["status"] == "pending"
    print("PASS    Two exact nondefault models, concurrent one-use approval and isolated integration of new files with three verification reports")

    bad = finished(start(preview(goal="Please write outside the assignment"))["run"])
    assert bad["integrationStatus"] == "blocked" and bad["status"] == "error"
    assert all(w["status"] == "blocked" for w in bad["workers"]), bad
    assert not (f.repo / "unowned").exists()
    print("PASS    Out-of-scope file blocked integration and dependent worker, preserving the source")

    hold = f.root / "hold"
    hold.touch()
    waiting = start(preview(goal="Check two folders"))["run"]
    endpoint = "fleet/runs/" + waiting["id"]
    wait_for(lambda: f.api(endpoint)["workers"][0]["status"] == "running")
    stop = endpoint + "/workers/second/stop"
    f.api(stop, dict(**owner, confirmed=False), 409)
    f.api(stop, dict(**owner, confirmed=True))
    hold.unlink()
    ended = finished(waiting)
    assert [w["status"] for w in ended["workers"]] == ["completed","canceled"], ended
    assert ended["status"]=="canceled" and "1 stopped, 0 failed" in ended["summary"], ended
    print("PASS    Stopping one waiting assignment preserved the other worker")

    # Stop a running owner. Its dependent must stop, and an unrelated third
    # owner must finish even when genuine failures would stop the team.
    guard.write_text(json.dumps({"ramHeavyBuildCap":2}))
    hold.touch()
    before=len(f.calls("claude"))
    third=worker("sibling","docs","a")
    pending=start(preview(workers=[*workers,third],goal="Examine the working copies",
                          stopOnBlocker=True,maxParallel=2,maxCalls=4))["run"]
    endpoint="fleet/runs/"+pending["id"]
    wait_for(lambda: len(f.calls("claude"))>=before+2, timeout=30)
    stop=endpoint+"/workers/first/stop"
    f.api(stop,{**owner,"threadId":"wrong","confirmed":True},409)
    f.api(stop,{**owner,"confirmed":True})
    f.api(stop,{**owner,"confirmed":True},409)
    hold.unlink()
    ended=finished(pending)
    assert [w["status"] for w in ended["workers"]]==["canceled","canceled","completed"],ended
    assert ended["status"]=="canceled" and ended["integrationStatus"]=="blocked"
    assert "2 stopped, 0 failed" in ended["summary"]
    guard.unlink()
    print("PASS    Deliberate active stop and canceled dependency preserved an independent owner")

    models=f.root/".claude/settings.json"
    catalog=models.read_text()
    hold.touch()
    before=len(f.calls("claude"))
    pending=start(preview(goal="Check for a changed model"))["run"]
    wait_for(lambda:len(f.calls("claude"))>before)
    models.write_text(json.dumps({"availableModels":["fixture-b","fixture-c"]}))
    hold.unlink()
    ended=finished(pending)
    assert len(f.calls("claude"))==before+1 and ended["workers"][1]["status"]=="blocked",ended
    assert ended["workers"][1]["model"]=="fixture-a"
    models.write_text(catalog)
    print("PASS    Missing exact queued model blocked dispatch without substituting another candidate")

    access = "extensions/access"
    f.api(access + "/custom", {"name": "Blender", "scope":"global",
                              "config":{"command":"fixture-inert","args":[]}})
    def grant(mode):
        item = next(e for e in f.api(access + "?model=fixture-a&provider=claude")["entries"]
                    if e["id"] == "global:Blender")
        put(f, access, dict(id=item["id"], fingerprint=item["fingerprint"], mode=mode, models=[], scope="global"))
    grant("all")
    hold.touch()
    before = len(f.calls("claude"))
    pending = start(preview(goal="Inspect both folders"))["run"]
    wait_for(lambda: len(f.calls("claude")) > before)
    grant("off")
    hold.unlink()
    ended = finished(pending)
    assert len(f.calls("claude")) == before + 1
    assert ended["workers"][1]["status"] == "blocked", ended
    assert not f.api("hive/leases?project_id=" + owner["projectId"])["leases"]
    print("PASS    Waiting assignment withheld after access changed, all leases released")

    hold.touch()
    before=len(f.calls("claude"))
    team_run=start(preview(goal="Keep the source unchanged"))["run"]
    wait_for(lambda:len(f.calls("claude"))>before)
    f.api("threads/"+owner["threadId"]+"/runs/"+team_run["id"]+"/cancel",{})
    hold.unlink()
    wait_for(lambda:not f.api("hive/leases?project_id="+owner["projectId"])["leases"],timeout=25)
    assert finished(team_run)["status"]=="canceled" and len(f.calls("claude"))==before+1
    print("PASS    Stop all prevented queued launches and released all leases")


def path(f, owner):
    runs = "threads/" + owner["threadId"] + "/runs"
    def prepare():
        before = len(f.calls("claude"))
        run = f.api(runs, dict(gear="VectoFlow", provider="claude", model="fixture-a",
                               content="Plan updates to the fixture", requirePlanApproval=True))["run"]
        url = runs + "/" + run["id"] + "/plan"
        wait_for(lambda: f.api(url)["status"] == "awaiting_approval")
        assert len(f.calls("claude")) == before + 1
        assert "--permission-mode" in f.calls("claude")[-1]["args"]
        return before, url, dict(approvalId=f.api(url)["approvalId"], confirmed=True)
    before, url, body = prepare()
    f.api(url, dict(body, confirmed=False), 409)
    f.api(url, body)
    f.api(url, body, 409)
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="completed")
    assert len(f.calls("claude")) == before + 2
    before, url, body = prepare()
    f.api(url.removesuffix("/plan")+"/cancel",{})
    f.api(url,body,409)
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="canceled")
    assert len(f.calls("claude"))==before+1
    before, url, body = prepare()
    (f.repo/"hello.txt").write_text("Edited during review\n")
    f.api(url,body)
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="error")
    assert len(f.calls("claude")) == before + 1
    before,url,body=prepare()
    f.api("threads/"+owner["threadId"]+"/steer",{"content":"Please change the requested scope"})
    f.api(url,body)
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="error")
    assert len(f.calls("claude"))==before+1
    with f.db() as db:
        assert db.execute("SELECT COUNT(*) FROM steering_queue WHERE thread_id=? AND delivered=0",(owner["threadId"],)).fetchone()[0]==1
    print("PASS    Path waits for one explicit decision, honors stop, protects checkout changes and keeps new steering queued")


if __name__=="__main__":
    if len(sys.argv)!=2:
        raise SystemExit("Pass the built vectocode-server binary as the only argument.")
    with TemporaryDirectory(prefix="vc-fleet-") as tmp:
        f=Fixture(Path(tmp),Path(sys.argv[1]).resolve())
        try:
            owner=setup(f)
            team(f,owner)
            path(f,owner)
        finally:
            (f.root/"hold").unlink(missing_ok=True)
            f.stop()
