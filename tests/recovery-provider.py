"""Per-process MCP decisions using an isolated engine, fake CLIs and inert tools."""
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import time
from urllib.request import Request, urlopen

tools = runpy.run_path(str(Path(__file__).with_name("engine-recovery.py")))
Fixture = tools["Fixture"]
wait_for = tools["wait_for"]


def put(f, endpoint, values):
    assert f.base.startswith('http://127.0.0.1:')
    req=Request(f.base+'/api/'+endpoint,method="PUT",
                data=json.dumps(values).encode(),headers={"Content-Type":"application/json"})
    with urlopen(req,timeout=8) as reply:
        assert reply.status==200, reply.status
        return json.load(reply)


def check_provider_and_queue(f):
    # These scripts read only their own synthetic launch configuration.
    # The fake Blender executable does not exist and is never launched.
    agy = f.bin / "agy"
    agy.write_text("""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
if not any(item.startswith("--print=") for item in sys.argv): sys.exit(0)
root = Path(__file__).parent.parent
home = Path.home()
servers = json.loads((home/".gemini/config/mcp_config.json").read_text())["mcpServers"]
guided=any("vectocode://review/ID" in a and "vectocode://template/weekly" in a and "Read the fixture" in a for a in sys.argv if a.startswith("--print="))
with (root/"agy.jsonl").open("a") as out:
    print(json.dumps({"linkHint":guided,"home":str(home),"servers":sorted(servers.keys()),"isolated":home!=root and os.environ["USERPROFILE"]==str(home)}),file=out)
print("private fixture diagnostic", file=sys.stderr)
sys.exit(9)
""")
    agy.chmod(0o700)
    f.start()
    pid = f.api("projects", {"name":"provider fixture","path":str(f.repo)})["project"]["id"]
    tid = f.api("threads", {"title":"Isolation", "projectId":pid,"model":"agy:fixture"})["thread"]["id"]
    action=f"threads/{tid}/runs"
    access="extensions/access"
    entry=f.api(access+"/custom", {"name":"Blender","scope":"global","config":{"command":"fixture-inert","args":["not-started"]}})
    assert entry["id"]=="global:Blender"
    def allow(mode):
        item=next(x for x in f.api(access+"?model=agy:fixture&provider=agy")["entries"] if x['id']==entry['id'])
        return put(f,access,{"id":entry["id"],"scope":"global","mode":mode,"models":[],"fingerprint":item["fingerprint"]})
    def attempt():
        started=f.api(action, {"provider":"agy","model":"agy:fixture","gear":"Quick","content":"Read the fixture"})["run"]
        def complete():
            run=next(x for x in f.api(action)["runs"] if x["id"]==started["id"])
            return run if run["status"]!="running" else None
        result=wait_for(complete)
        assert result["status"]=="error",result["status"]
        assert "private fixture diagnostic" not in result["outputText"]
        assert "isolated profile" in result["outputText"],result["outputText"]
        assert f.calls("agy")[-1]["isolated"]
        return result["outputText"]
    allow("all")
    assert "Blender and its MCP bridge" in attempt()
    first=f.calls("agy")[-1]
    assert first["servers"]==["Blender"],first
    assert first["linkHint"]
    saved=f.api(f"threads/{tid}/messages")["messages"]
    assert any(m["role"]=="user" and m["content"]=="Read the fixture" for m in saved)
    assert all("vectocode://template/weekly" not in m["content"] for m in saved)
    print("PASS  Link guidance reached the isolated CLI and stayed out of saved user messages")
    wait_for(lambda: not Path(first["home"]).exists())
    allow("off")
    assert "Blender" not in attempt()
    second=f.calls("agy")[-1]
    assert not second["servers"] and first["home"]!=second["home"]
    print("PASS  Failed isolated CLI reported sign-in and assigned bridge checks, hid stderr, removed its profile and honored revocation")
    put(f,"settings/global",{"values":{"ramHeavyBuildCap":1}})
    allow("all")
    hold=f.root/"hold"
    hold.touch()
    before=len(f.calls("claude"))
    started=f.api("hive/runs", {"projectId":pid,"threadId":tid,"goal":"Inspect each local folder",
                "workers":[{"name":"first","provider":"claude","folder":"src"},
                           {"name":"second","provider":"claude","folder":"docs"}]})["run"]
    wait_for(lambda: len(f.calls("claude"))>before)
    active=f.calls("claude")[before]["args"]
    assert "--mcp-config" in active,active
    path=Path(active[active.index("--mcp-config")+1])
    assert "Blender" in json.loads(path.read_text())["mcpServers"]
    allow("off")
    assert len(f.calls("claude"))==before+1
    assert path.is_file()
    hold.unlink()
    wait_for(lambda: len(f.calls("claude"))>=before+2)
    next_worker=f.calls("claude")[before+1]["args"]
    assert "--strict-mcp-config" in next_worker and "--mcp-config" not in next_worker
    wait_for(lambda: not path.exists())
    wait_for(lambda: not f.api(f"hive/leases?project_id={pid}")["leases"])
    team=next(x for x in f.api(action)["runs"] if x["id"]==started["id"])
    assert team["status"]=="completed",team["status"]
    print("PASS  With one execution slot, active worker retained its tools and waiting worker started without the revoked server")

if __name__=="__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Pass the built vectocode-server binary as the only argument.")
    with TemporaryDirectory(prefix="vc-provider-") as tmp:
        fixture=Fixture(Path(tmp),Path(sys.argv[1]).resolve())
        try:
            check_provider_and_queue(fixture)
        finally:
            (fixture.root/"hold").unlink(missing_ok=True)
            fixture.stop()
