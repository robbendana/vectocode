"""Loopback-only terminal lifecycle check with the isolated engine fixture."""
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
from websockets.sync.client import connect

tools = runpy.run_path(str(Path(__file__).with_name("engine-recovery.py")))
Fixture = tools["Fixture"]
wait_for = tools["wait_for"]


def check_terminal_disconnect(f):
    f.start()
    pid = f.api("projects", {"name":"terminal fixture","path":str(f.repo)})["project"]["id"]
    ws = f.base.replace("http://127.0.0.1:", "ws://127.0.0.1:") + "/ws/terminal?"
    assert ws.startswith("ws://127.0.0.1:")
    def open_terminal(project, worktree):
        return connect(ws + "project_id=" + project + "&worktree=" + worktree,
                       open_timeout=15, close_timeout=4, proxy=None)
    for project, worktree in [("missing", "main"), (pid, "missing")]:
        with open_terminal(project,worktree) as client:
            reply = json.loads(client.recv(timeout=12))
            assert reply["type"]=="error", reply
    print("PASS  Missing project or working copy rejected before terminal startup")
    with open_terminal(pid, "main") as client:
        reply = json.loads(client.recv(timeout=12))
        assert reply["type"] == "ready" and reply["shell"] in {"sh","bash"}, reply
        marker = f.repo / "terminal-fixture.pid"
        client.send(json.dumps({"type":"input", "data":"echo $$ > terminal-fixture.pid\r"}))
        wait_for(lambda: marker.exists() and marker.read_text().strip().isdecimal())
        shell = int(marker.read_text().strip())
        proc = Path(f"/proc/{shell}")
        assert proc.is_dir()
        assert (proc / "cwd").resolve() == f.repo
        # Drop only the WebSocket. No shell command requests termination.
    wait_for(lambda: not proc.exists())
    print("PASS  Terminal ran in the chosen checkout and its shell exited when the WebSocket disconnected")
    with open_terminal(pid,"main") as client:
        assert json.loads(client.recv(timeout=12))["type"]=="ready"
        client.send(json.dumps({"type":"input","data":"exit 7\r"}))
        while True:
            reply = json.loads(client.recv(timeout=12))
            if reply["type"]=="exit":
                assert reply.get("code")==7, reply
                break
    print("PASS  An explicit shell failure returned exit code 7")

if __name__=="__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Pass the built vectocode-server binary as the only argument.")
    with TemporaryDirectory(prefix="vc-pty-") as temp:
        root = Path(temp)
        fixture = Fixture(root,Path(sys.argv[1]).resolve())
        try:
            check_terminal_disconnect(fixture)
        finally:
            fixture.stop()
