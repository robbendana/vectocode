"""Use a local CLI barrier to prove how many independent Fleet owners actually overlap."""
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
from urllib.request import Request, urlopen

fixtures = runpy.run_path(str(Path(__file__).with_name("fleet-engine.py")))
Fixture, setup, wait_for = (fixtures[k] for k in ("Fixture", "setup", "wait_for"))
target, worker = (fixtures[k] for k in ("target", "worker"))


def exercise(f, owner):
    info = f.api("system/info")
    assert 0 <= info["recommendedFleetSlots"] <= 64
    print("Local estimate:", {k:info[k] for k in ("totalRamGb","availableRamGb","cpuCount","recommendedFleetSlots")})
    guard = f.root / "data" / "managed-settings.json"
    hold = f.root / "hold"
    cli = f.bin / "claude"
    cli.write_text(cli.read_text().replace("range(500)", "range(2400)"))
    workers = [dict(worker(f"agent-{i:02}", "src", "a"), readOnly=True) for i in range(65)]
    body = dict(**owner,goal="Read the assigned UI controls",workers=workers[:40],
                candidates=[target("a")],maxParallel=40)
    f.api("fleet/preview", {**body, "workers": workers}, 400)
    f.api("fleet/preview", {**body, "maxParallel":65}, 400)
    assert len(f.api("fleet/preview", {**body, "workers":workers[:64]})["workers"]) == 64
    guard.write_text(json.dumps({"ramHeavyBuildCap": 2}))
    small = f.api("fleet/preview", body)
    assert small["maxParallel"] == 2 and len(small["workers"]) == 40
    assert small["maxCalls"] is None and small["maxMinutes"] is None
    guard.write_text(json.dumps({"ramHeavyBuildCap": 40}))
    plan = f.api("fleet/preview", body)
    assert plan["ready"] and plan["maxParallel"] == 40, plan["blockers"]
    hold.touch()
    try:
        req = Request(f.base + "/api/fleet/start", method="POST", headers={"Content-Type":"application/json"},
                      data=json.dumps(dict(**owner,approvalId=plan["approvalId"],confirmed=True)).encode())
        with urlopen(req,timeout=90) as reply:
            url = "fleet/runs/" + json.load(reply)["run"]["id"]
        def at_barrier():
            state = f.api(url)
            return state if all(w["status"] == "running" for w in state["workers"]) else None
        live = wait_for(at_barrier,timeout=45)
        assert len({w["worktree"] for w in live["workers"]}) == 40
        assert f.api("system/info")["activeHeavyBuilds"] == 40
        print("PASS    Forty concurrent workers on distinct Git copies. Two slots queue the rest in preview.")
    finally:
        hold.unlink(missing_ok=True)
    wait_for(lambda:f.api(url)["status"]!="running",timeout=90)
    result = f.api(url)
    assert result["status"] == "completed", result["summary"]
    for kind in ("running","completed"):
        events = [e["workerId"] for e in result["board"] if e["status"]==kind]
        assert len(set(events)) == len(events) == 40
    assert f.api("system/info")["activeHeavyBuilds"] == 0
    print("PASS    All forty finished with distinct start and completion events and released their slots.")


if __name__=="__main__":
    with TemporaryDirectory(prefix="vc-scale-") as tmp:
        f = Fixture(Path(tmp), Path(sys.argv[1]).resolve())
        try:
            exercise(f, setup(f))
        finally:
            (f.root / "hold").unlink(missing_ok=True)
            f.stop()
