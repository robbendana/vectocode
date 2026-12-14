"""Real server, local Git, isolated CLI stand-ins. No paid calls or user folders."""
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory

fleet = runpy.run_path(str(Path(__file__).with_name("fleet-engine.py")))
Fixture, wait, target = fleet["Fixture"], fleet["wait_for"], fleet["target"]


def install(f):
    # A real child process and exit status for the project test, without
    # requiring network access or an npm install in the temporary repository.
    (f.repo / "package.json").write_text(json.dumps({"scripts": {"test": "node tests/example.js"}}))
    f.git("add", "package.json")
    f.git("-c", "user.name=Test", "-c", "user.email=test@local", "commit", "-m", "add test recipe")
    fleet["fixture"]["install_py_shim"](f.bin, "npm", """#!/usr/bin/env python3
from pathlib import Path
import sys
assert sys.argv[1:]==["run","test"]
with (Path.home()/"checks").open("a", encoding="utf-8") as log:
    print(Path.cwd(),file=log)
if "fixed" not in Path("src/example.txt").read_text(encoding="utf-8"):
    print("The narrow layout still clips the button")
    sys.exit(1)
print("Mobile and desktop passed")
""")
    cli = f.bin / "claude"
    cli.write_text(cli.read_text().replace('if (root / "hold").exists():', '''
prompt=sys.argv[-1]
def reply(data):
    print(json.dumps({"type":"assistant","message":{"content":[{"type":"text","text":json.dumps(data)}]}}))
    raise SystemExit(0)
if prompt.startswith(("VectoLead", "VectoDirector", "Goal planning.", "Goal review.")):
    assert "plan" in sys.argv and "--resume" not in sys.argv, sys.argv
if prompt.startswith(("VectoLead decision.", "VectoDirector decision.")):
    if "five specialists" in prompt:
        count=prompt.count("layout-proof")
        if count>=5: reply({"finish":True})
        reply({"finish":False,"assignment":{"helper":1,"task":"Find clipping in view "+str(count+1)}})
    if "unapproved" in prompt: reply({"finish":False,"assignment":{"helper":8,"task":"who?"}})
    if "lead alone" in prompt or "keyboard-proof" in prompt: reply({"finish":True})
    if "layout-proof" in prompt: reply({"finish":False,"assignment":{"helper":2,"task":"Challenge the layout and check keyboard access"}})
    reply({"finish":False,"assignment":{"helper":1,"task":"Find clipping at phone width"}})
if prompt.startswith(("VectoLead assignment.", "VectoDirector assignment.")):
    if "force change" in prompt: Path("hello.txt").write_text("unauthorized change")
    print("layout-proof" if "Find clipping" in prompt else "keyboard-proof")
    raise SystemExit(0)
if prompt.startswith("Goal planning."):
    print("Test the smallest width and keyboard focus")
    raise SystemExit(0)
if prompt.startswith("Goal build."):
    assert "plan" not in sys.argv
    if "change recipe" in prompt: Path("package.json").write_text("{}")
    elif "stalled" not in prompt:
        fixed="narrow layout still clips" in prompt or "combined" in prompt
        Path("src/example.txt").write_text("fixed" if fixed else "attempt")
    print("Look at the result of the test.")
    raise SystemExit(0)
if prompt.startswith("Goal review."):
    # A false positive must never win over a failed local check.
    reply({"decision":"pass","evidence":"UI test","edge_cases":"phone and desktop","next":""})
if (root / "hold").exists():'''))


def exercise(f):
    owner = fleet["setup"](f)
    project = owner["projectId"]
    def chat(gear):
        return f.api("threads", dict(projectId=project, gear=gear, model="fixture-a",
                                      title="Same title", shieldMode="Balanced"))["thread"]["id"]

    tid = chat("Orchestrator")
    def command(t, text, status=200):
        return f.api("commands/execute", dict(projectId=project, threadId=t, worktree="main", input=text), status)

    def launch(t, gear, prompt, status=None, **extra):
        return f.api(f"threads/{t}/runs", dict(gear=gear, content=prompt, **target("a"), **extra), status)

    def end(t, run, status="completed"):
        def read():
            return next((r for r in f.api(f"threads/{t}/runs")["runs"] if r["id"]==run["id"] and r["status"]!="running"),None)
        r=wait(read,timeout=40)
        assert r["status"]==status, (r["status"],r.get("outputText"),r.get("workerEvents"))
        return r

    approval=dict(projectId=project,threadId=tid,worktree="main",shieldMode="Balanced",
                  lead=target("a"),helpers=[target("b"),target("c")],confirmed=True)
    def direct(prompt,expected="completed",**opts):
        start=len(f.calls("claude"))
        run=launch(tid,"Orchestrator",prompt,director=dict(approval,**opts))["run"]
        end(tid,run,expected)
        return [c["args"] for c in f.calls("claude")[start:]]
    calls=direct("Try the phone layout")
    assert [a[a.index("--model")+1] for a in calls]==["fixture-a","fixture-b","fixture-a","fixture-c","fixture-a","fixture-a"], calls
    assert all(x in calls[-1][-1] for x in ["layout-proof","keyboard-proof"])
    assert len(direct("lead alone"))==2
    assert len(direct("five specialists"))==12
    assert len(direct("five specialists",maxAssignments=1))==3
    assert len(direct("unapproved","error"))==1
    assert len(direct("force change","error"))==2
    (f.repo/"hello.txt").write_text("first version\n")
    launch(tid,"Orchestrator","wrong thread",400,director=dict(approval,threadId="other"))
    print("PASS    Lead consulted two approved models, reassessed each result, also finished solo and blocked stale or invalid delegation")
    spark=chat("Quick")
    data=command(spark,"/goal Fix the signup")["data"]
    launch(tid,"Orchestrator",data["objective"],409,goalId=data["goalId"])
    run=launch(spark,"Quick",data["objective"],goalId=data["goalId"])["run"]
    assert "exit 0" in end(spark,run)["outputText"]
    launch(spark,"Quick",data["objective"],409,goalId=data["goalId"])
    assert command(spark,"/goal")["data"]["runId"]==run["id"]
    assert not command(tid,"/goal")["data"].get("runId")
    assert command(spark,"/goal edit")["data"]["draft"]=="/goal Fix the signup"
    command(spark,"/goal clear")
    assert not command(spark,"/goal")["data"].get("runId")
    print("PASS    One-use goal starts in the exact Spark chat and can be viewed, edited and cleared")

    for t,mode,hours in [(spark,"Quick",5),(tid,"Orchestrator",20)]:
        (f.repo/"src/example.txt").write_text("original\n")
        d=command(t,f"/goal {hours}h Make signup work on mobile")["data"]
        assert d["checks"]==["npm run test"]
        opts={"director":approval} if t==tid else {}
        run=launch(t,mode,d["objective"],goalId=d["goalId"],**opts)["run"]
        r=end(t,run)
        assert "Round 2" in r["outputText"] and "exit 0" in r["outputText"],r
        assert command(t,"/goal")["data"]["outcome"].startswith("Project checks passed")
        assert command(t,"/checks")["data"]["id"]==run["id"]
        assert r["gear"]==mode
    print("PASS    Spark and Director repeated plan, build, failed test and fresh review despite a false pass, then passed with evidence")
    (f.repo/"src/example.txt").write_text("original\n")
    d=command(spark,"/goal 1h stalled")["data"]
    r=end(spark,launch(spark,"Quick",d["objective"],goalId=d["goalId"])["run"])
    assert "no progress" in r["outputText"],r
    d=command(spark,"/goal 1h change recipe")["data"]
    end(spark,launch(spark,"Quick",d["objective"],goalId=d["goalId"])["run"],"error")
    (f.repo/"package.json").write_text(json.dumps({"scripts":{"test":"node tests/example.js"}}))
    (f.repo/"src/example.txt").write_text("original\n")
    (f.root/"hold").touch()
    d=command(spark,"/goal Wait until stopped")["data"]
    run=launch(spark,"Quick",d["objective"],goalId=d["goalId"])["run"]
    assert "1 running" in command(tid,"/pulse")["message"]
    command(spark,"/goal pause")
    end(spark,run,"canceled")
    (f.root/"hold").unlink()
    d=command(spark,"/goal resume")["data"]
    end(spark,launch(spark,"Quick",d["objective"],goalId=d["goalId"])["run"])
    print("PASS    No-progress stop, changed project checks, cross-chat pulse, targeted pause and explicit resume")
    (f.repo/"src/example.txt").write_text("original\n")
    t=owner["threadId"]
    for duration in ["","10h "]:
        d=command(t,f"/goal {duration}Create two test files")["data"]
        workers=[fleet["worker"]("First","src","b"),dict(fleet["worker"]("Second","tests","c"),dependsOn=["First"])]
        plan=f.api("fleet/preview",dict(**owner,goalId=d["goalId"],goal=d["objective"],workers=workers,
            candidates=[target("a"),target("b"),target("c")],**({"maxMinutes":600,"maxCalls":8} if duration else {})))
        assert plan["maxCalls"]==(8 if duration else None)
        assert plan["maxMinutes"]==(600 if duration else None)
        assert plan["ready"],plan["blockers"]
        run=f.api("fleet/start",dict(**owner,approvalId=plan["approvalId"],confirmed=True))["run"]
        def read():
            detail=f.api("fleet/runs/"+run["id"])
            return detail if detail["status"]!="running" else None
        final=wait(read,timeout=60)
        assert final["status"]=="completed",final["summary"]
        assert command(t,"/goal")["data"]["runId"]==run["id"]
        assert final["workers"][1]["received"]==["First"]
        assert final["goalCalls"]==3 and "exit 0" in final["summary"],final["summary"]
        assert (f.repo/"src/example.txt").read_text()=="original\n"
    print("PASS    Fleet goals kept the team preview, read predecessor results, checked the combined copy and left the source untouched")


if __name__=="__main__":
    with TemporaryDirectory() as temp:
        f=Fixture(Path(temp),str(Path(sys.argv[1]).resolve()))
        try:
            install(f)
            exercise(f)
        finally:
            f.stop()
