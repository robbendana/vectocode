"""Exercise the real local HTTP server and child process lifecycle with isolated POSIX CLI fixtures."""
import contextlib
import datetime
import io
import json
import os
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid
import zipfile
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen


def wait_for(read, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = read()
        if value:
            return value
        time.sleep(0.025)
    raise AssertionError("Timed out waiting for " + repr(read))


def _write_win_exe_shim(exe_path, script_name):
    from pip._vendor.distlib.scripts import ScriptMaker
    launcher = ScriptMaker(None, str(exe_path.parent))._get_launcher("t")
    # Execute the sibling plain-text script at runtime so tests that rewrite
    # bin/<name> in place (e.g. director-engine.py) take effect immediately.
    runner = (
        "import os, runpy, sys\n"
        "from pathlib import Path\n"
        f"script = Path(sys.argv[0]).resolve().parent / {script_name!r}\n"
        "runpy.run_path(str(script), run_name='__main__')\n"
    )
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("__main__.py", runner)
    shebang = f'#!"{sys.executable}" -B\r\n'.encode("utf-8")
    exe_path.write_bytes(launcher + shebang + buf.getvalue())


def link_tool(bin_dir, name, target):
    if not target:
        raise FileNotFoundError(f"Required test tool not found on PATH: {name}")
    target_path = Path(target).resolve()
    target_str = str(target_path)
    if os.name == "nt":
        if name in ("ffmpeg", "ffprobe") and target_path.suffix.lower() == ".exe":
            dest_exe = bin_dir / f"{name}.exe"
            if dest_exe.exists() or dest_exe.is_symlink():
                dest_exe.unlink()
            try:
                os.link(target_str, dest_exe)
            except OSError:
                shutil.copy2(target_str, dest_exe)
            return
        if name == "git":
            # Git locates sibling libexec/mingw64 relative to its install dir;
            # isolated_path() includes Git's cmd folder (git tools only).
            return
        shim = f'@"{target_str}" %*\r\n'
        (bin_dir / f"{name}.cmd").write_text(shim, encoding="ascii")
        if name == "python3":
            (bin_dir / "python.cmd").write_text(shim, encoding="ascii")
    else:
        dest = bin_dir / name
        if dest.exists() or dest.is_symlink():
            dest.unlink()
        dest.symlink_to(target_str)


def install_py_shim(bin_dir, name, script_body):
    remove_tool(bin_dir, name)
    dest = bin_dir / name
    dest.write_text(script_body, encoding="utf-8")
    if os.name == "nt":
        _write_win_exe_shim(bin_dir / f"{name}.exe", name)
        if name == "python3":
            _write_win_exe_shim(bin_dir / "python.exe", name)
    else:
        dest.chmod(0o700)


def remove_tool(bin_dir, name):
    for suffix in ("", ".exe", ".cmd", ".bat"):
        p = bin_dir / f"{name}{suffix}"
        if p.exists() or p.is_symlink():
            p.unlink()
    if name == "python3":
        for suffix in ("", ".exe", ".cmd", ".bat"):
            p = bin_dir / f"python{suffix}"
            if p.exists() or p.is_symlink():
                p.unlink()


def link_dir(link_path, target_path):
    target_resolved = Path(target_path).resolve()
    if os.name == "nt":
        subprocess.run(
            ["cmd", "/c", "mklink", "/J", str(link_path), str(target_resolved)],
            check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
    else:
        link_path.symlink_to(target_resolved)


def isolated_path(bin_dir):
    if os.name == "nt":
        parts = [str(bin_dir)]
        git_exe = shutil.which("git")
        if git_exe:
            parts.append(str(Path(git_exe).resolve().parent))
        sys32 = os.path.join(os.environ.get("SystemRoot", r"C:\Windows"), "System32")
        parts.append(sys32)
        return ";".join(parts)
    return str(bin_dir)


def base_env(bin_dir, home_dir):
    env = {
        "PATH": isolated_path(bin_dir),
        "HOME": str(home_dir),
        "GIT_CONFIG_NOSYSTEM": "1",
    }
    if os.name == "nt":
        env["USERPROFILE"] = str(home_dir)
        for key in ("SystemRoot", "COMSPEC", "TEMP", "TMP", "PATHEXT", "WINDIR"):
            if key in os.environ:
                env[key] = os.environ[key]
        env.setdefault("PATHEXT", ".COM;.EXE;.BAT;.CMD")
    return env


class Fixture:
    def __init__(self, root, binary):
        self.root = root
        self.binary = binary
        self.proc = None
        self.bin = root / "bin"
        self.bin.mkdir()
        link_tool(self.bin, "git", shutil.which("git"))
        link_tool(self.bin, "python3", sys.executable)
        (root / ".claude").mkdir()
        (root / ".codex").mkdir()
        (root / ".codex/config.toml").write_text('model = "gpt-fixture"\n', encoding="utf-8")
        (root / ".codex/auth.json").write_text("{}", encoding="utf-8")
        # The fake CLI holds open a worktree until the harness signals it.
        # Its own home, search path and credentials are fully isolated.
        for name in ("claude", "codex"):
            install_py_shim(self.bin, name, """#!/usr/bin/env python3
import json, os, sys, time
from pathlib import Path
root = Path.home()
name = Path(sys.argv[0]).stem
assert not os.environ.get("ANTHROPIC_API_KEY")
assert not os.environ.get("OPENAI_API_KEY")
if "--input-format" in sys.argv:
    # Let warm-pool workers fall back cleanly to one-shot invocations so each
    # turn logs one deterministic process entry matching the POSIX harness.
    raise SystemExit(1)
stdin_text = ""
if not sys.stdin.isatty():
    try:
        stdin_text = sys.stdin.read()
    except Exception:
        stdin_text = ""
if stdin_text:
    if sys.argv and sys.argv[-1] == "-":
        sys.argv[-1] = stdin_text
    elif "-p" in sys.argv or "exec" in sys.argv:
        sys.argv.append(stdin_text)
cwd_str = str(Path.cwd())
if cwd_str.startswith("\\\\\\\\?\\\\"):
    cwd_str = cwd_str[4:]
is_probe = Path(cwd_str).name == "quota-probe"
log = root / (name + (".probe.jsonl" if is_probe else ".jsonl"))
with log.open("a", encoding="utf-8") as out:
    print(json.dumps({"path": cwd_str, "args":sys.argv[1:]}), file=out)
if is_probe:
    raise SystemExit(1)
if (root / "hold").exists():
    for _ in range(500):
        if not (root / "hold").exists(): break
        time.sleep(0.025)
    print("Resuming fixture")
else:
    if name == "claude":
        print(json.dumps({"type":"system", "subtype":"init", "session_id":"fixture-cli-session"}))
        used = 0.96 if (root / "near-limit").exists() else 0.30
        print(json.dumps({"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{
            "five_hour":{"utilization":used, "resetsAt":int(time.time())+3600},
            "seven_day":{"utilization":0.15, "resetsAt":int(time.time())+4*86400}
        }}}))
        print("Look for the stale label in hello.txt.")
    elif "Follow the plan fixture" in sys.argv[-1]:
        assert "stale label" in sys.argv[-1]
        Path("hello.txt").write_text("corrected label"+chr(10), encoding="utf-8", newline="\\n")
        print("Applied the correction.")
    else:
        print("Finished local fixture work.")
""")
        self.repo = root / "repo"
        self.repo.mkdir()
        self.git("init", "-b", "main")
        (self.repo / "hello.txt").write_text("first version\n", encoding="utf-8", newline="\n")
        self.git("add", "hello.txt")
        self.git("-c", "user.name=Test", "-c", "user.email=test@local", "commit", "-m", "fixture")

    def git(self, *args):
        git_bin = shutil.which("git") or "git"
        return subprocess.check_output(
            [git_bin, *args],
            cwd=self.repo, env=base_env(self.bin, self.root),
            stderr=subprocess.PIPE, text=True,
        ).strip()

    def api(self, endpoint, data=None, status=None):
        request = Request(self.base + "/api/" + endpoint,
                          data=json.dumps(data).encode() if data is not None else None,
                          headers={"Content-Type":"application/json"})
        try:
            response = urlopen(request, timeout=8)
        except HTTPError as error:
            response = error
        with response:
            result = json.load(response)
            if status is None:
                assert 200 <= response.status < 300, (endpoint, response.status, result)
            else:
                assert response.status == status, (endpoint, response.status, result)
            return result

    def start(self):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        self.base = f"http://127.0.0.1:{port}"
        env = base_env(self.bin, self.root)
        env.update({
            "VECTOCODE_PORT":str(port), "VECTOCODE_DATA_DIR":str(self.root / "data"),
            "VECTOCODE_TEST_ADAPTER":"0", "VECTOCODE_API_URL":self.base,
        })
        ui_dist = self.root / "ui" / "dist"
        if ui_dist.exists():
            env["VECTOCODE_UI_DIR"] = str(ui_dist)
        self.proc = subprocess.Popen([self.binary], env=env, cwd=self.root, stdout=subprocess.DEVNULL)

        def ready():
            assert self.proc.poll() is None
            try:
                return self.api("health")["testAdapter"] is False
            except URLError:
                return False
        wait_for(ready)

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=5)

    def calls(self, provider):
        log = self.root / (provider + ".jsonl")
        if not log.exists():
            return []
        return [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]

    def probe_calls(self, provider):
        log = self.root / (provider + ".probe.jsonl")
        if not log.exists():
            return []
        return [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]

    def db(self):
        return contextlib.closing(sqlite3.connect(self.root / "data" / "vectocode.sqlite"))


def check_recovery(f):
    f.start()
    pid = f.api("projects", {"name":"fixture", "path":str(f.repo)})["project"]["id"]
    tid = f.api("threads", {"title":"Recovery", "projectId":pid, "model":"sonnet"})["thread"]["id"]
    endpoint = f"threads/{tid}/runs"
    hold = f.root / "hold"
    # Let any one-time startup warm-probe settle, then confirm GET /api/quota never prompts Claude.
    time.sleep(.25)
    probes_before = len(f.probe_calls("claude"))
    f.api("quota")
    time.sleep(.15)
    assert not f.calls("claude") and len(f.probe_calls("claude")) == probes_before, "Reading usage must not prompt a provider."
    hold.touch()
    original = f.api(endpoint, {"content":"Inspect hello.txt", "provider":"claude",
                                "model":"sonnet", "gear":"VectoFlow"})["run"]["id"]
    wait_for(lambda: f.calls("claude"))
    with f.db() as db:
        wait_for(lambda: db.execute("SELECT provider_pid FROM runs WHERE id=?", (original,)).fetchone()[0])
    f.stop()
    f.start()
    prior = f.api(endpoint)["runs"][0]
    assert prior["status"] == "interrupted" and prior["checkpointStage"] == "planning"
    assert prior["worktree"] == "main"
    req = {"content":"Continue with remaining work", "provider":"codex", "model":"codex:gpt-fixture",
           "handoff":{"sourceRunId":original, "requestId":str(uuid.uuid4()), "resumeInterrupted":True,
                      "previousProcessStopped":True}}
    blocked = f.api(endpoint, req, 409)
    assert "provider_may_be_active" in str(blocked), blocked
    assert not f.calls("codex")
    status = f.api("commands/execute", {"projectId":pid, "threadId":tid, "input":"/agents"})
    assert original in status["message"] and "planning" in status["message"], status
    hold.unlink()
    req["handoff"]["previousProcessStopped"] = False
    f.api(endpoint, req, 409)
    req["handoff"]["previousProcessStopped"] = True
    f.git("switch", "-c", "different")
    time.sleep(.15)
    f.api(endpoint, req, 409)
    f.git("switch", "main")
    accepted = f.api(endpoint, req, 202)["run"]
    assert accepted["resumedFrom"] == original
    reused = f.api(endpoint, req, 202)["run"]
    assert reused["id"] == accepted["id"] and reused["reused"]
    req["content"] = "Different work"
    f.api(endpoint, req, 409)
    req["handoff"]["requestId"] = str(uuid.uuid4())
    f.api(endpoint, req, 409)
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] != "running")
    runs = f.api(endpoint)["runs"]
    assert len(runs) == 2 and runs[0]["status"] == "completed" and runs[1]["status"] == "interrupted", runs
    assert runs[0]["gitEvidence"]["status"] == "passed", runs
    calls = f.calls("codex")
    assert len(calls) == 1 and Path(calls[0]["path"]).resolve() == f.repo.resolve()
    prompt = calls[0]["args"][-1]
    assert "Inspect hello.txt" in prompt and "planning" in prompt
    assert "resume" not in calls[0]["args"]
    print("PASS    Interrupted process, branch guard, explicit continuation, and duplicate prevention")

    hold.touch()
    first_count = len(f.calls("claude"))
    team = f.api("hive/runs", {"projectId":pid, "threadId":tid, "goal":"Isolate each assignment",
        "workers":[{"name":"one","provider":"claude","folder":"src"},
                   {"name":"two","provider":"claude","folder":"docs"}]})["run"]
    wait_for(lambda: len(f.calls("claude")) > first_count)
    assert len(f.api(f"hive/leases?project_id={pid}")["leases"]) == 2
    paths = [f.root / "data" / "worktrees" / pid / worker["worktree"] for worker in team["workers"]]
    assert len(set(paths)) == 2 and all((path / ".git").is_file() for path in paths)
    resolved_paths = {p.resolve() for p in paths}
    assert all(Path(call["path"]).resolve() in resolved_paths for call in f.calls("claude")[first_count:])
    f.stop()
    hold.unlink()
    f.start()
    interrupted = f.api(endpoint)["runs"][0]
    assert interrupted["id"] == team["id"] and interrupted["status"] == "interrupted"
    assert {w["worktree"] for w in interrupted["workerEvents"]} == {p.name for p in paths}
    assert f.api(f"hive/leases?project_id={pid}")["leases"] == []
    assert all((path / "hello.txt").exists() for path in paths)
    assert not f.git("status", "--porcelain")
    print("PASS    Team worktrees retained, reservations released, primary checkout unchanged")

    # Recover via the existing slash command as well as directly over HTTP.
    hold.touch()
    original = f.api(endpoint, {"content":"Inspect the recovered file", "provider":"claude",
                                "model":"sonnet", "gear":"Quick"})["run"]["id"]
    with f.db() as db:
        wait_for(lambda: db.execute("SELECT provider_pid FROM runs WHERE id=?", (original,)).fetchone()[0])
    f.stop()
    hold.unlink()
    f.start()
    req = {"projectId":pid, "threadId":tid, "worktree":"main",
           "input":f"/agents resume {original} codex:gpt-fixture -- Continue"}
    f.api("commands/execute", req, 400)
    req["input"] = f"/agents resume {original} codex:gpt-fixture --stopped -- Continue"
    def resume_once_stopped():
        try:
            return f.api("commands/execute", req)
        except AssertionError as e:
            if "provider_may_be_active" in str(e):
                return None
            raise
    resumed = wait_for(resume_once_stopped)["data"]["run"]
    assert resumed["resumedFrom"] == original
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    f.api("commands/execute", req, 409)
    assert "Inspect the recovered file" in f.calls("codex")[-1]["args"][-1]
    print("PASS    Composer continuation after restart and rejection of duplicate requests")


def check_routing(f):
    # Both usage sources are read via the real parsers, not seeded in SQLite.
    pid = f.api("projects")["projects"][0]["id"]
    tid = f.api("threads", {"title":"Routing", "projectId":pid,"model":"sonnet"})["thread"]["id"]
    endpoint = f"threads/{tid}/runs"
    preview = f"threads/{tid}/route"
    first = {"provider":"claude","model":"sonnet"}
    second = {"provider":"codex","model":"codex:gpt-fixture"}
    policy = {"candidates":[first, second]}
    f.api(preview, policy, 409)
    sessions = f.root / ".codex/sessions"
    sessions.mkdir()
    (sessions / "rollout-fixture.jsonl").write_text(json.dumps({
        "timestamp":datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "payload":{"type":"token_count","rate_limits":{
            "primary":{"window_minutes":300, "used_percent":22, "resets_at":int(time.time())+6000},
            "secondary":{"window_minutes":10080, "used_percent":40, "resets_at":int(time.time())+86400}
        }}
    }))
    f.api("quota")
    near = f.root / "near-limit"
    near.touch()
    f.api(endpoint, {"content":"Report usage from the test CLI", **first}, 202)
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    choice = f.api(preview, policy)["routing"]
    assert choice["selected"]["target"] == second and "five-hour limit near" in choice["reason"], choice
    assert choice["selected"]["weekly"]["usedPct"] == 40
    f.api(preview, {**policy,"pinned":True},409)
    f.api(endpoint, {"content":"Do not move a pinned model", **first, "routing":policy},409)
    run = f.api(endpoint, {"content":"Try the eligible connection", "routing":policy},202)["run"]
    assert run["provider"] == "codex"
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    assert f.api(endpoint)["runs"][0]["routing"] == choice
    near.unlink()
    f.api(endpoint, {"content":"Save updated usage", **first}, 202)
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    assert "--resume" in f.calls("claude")[-1]["args"]
    team = {"candidates":[second], "planner":first}
    task = f.api(endpoint, {"gear":"VectoFlow", "content":"Follow the plan fixture", "routing":team},202)["run"]
    assert task["provider"] == "codex" and task["routing"]["planner"]["target"] == first
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] != "running")
    result = f.api(endpoint)["runs"][0]
    assert result["status"] == "completed", result
    assert result["gitEvidence"]["changedFiles"] == ["hello.txt"], result
    assert result["gitEvidence"]["status"] == "passed", result["gitEvidence"]
    assert (f.repo / "hello.txt").read_text().strip() == "corrected label"
    assert [w["provider"] for w in result["workerEvents"] if w["status"]=="completed"] == [
        "claude","codex","local-check"
    ]
    assert "--permission-mode" in f.calls("claude")[-1]["args"]
    assert "--resume" not in f.calls("claude")[-1]["args"]
    assert "stale label" in f.calls("codex")[-1]["args"][-1]
    f.stop()
    f.start()
    assert f.api(endpoint)["runs"][0]["routing"] == task["routing"]
    assert f.api(endpoint+"/"+task["id"]+"/evidence")["freshness"] == "current"
    print("PASS    Real usage parsers, pinned and fallback choices, split roles, one changed file and persisted checks")

    def command(input_text, status=200, wt="main"):
        return f.api("commands/execute",{"projectId":pid,"threadId":tid,"worktree":wt,"input":input_text},status)
    command("/agents auto sonnet -- Wrong worktree",409,"elsewhere")
    command("/agents auto sonnet",400)
    command("!echo invalid",400,"elsewhere")
    f.api("hooks/test",{"projectId":pid,"worktree":"elsewhere","event":"Setup","command":"echo invalid"},409)
    evidence = command("/agents evidence "+task["id"])
    assert evidence["data"]["freshness"] == "current"
    command_run = command("/agents plan sonnet build codex:gpt-fixture -- Follow the plan fixture")["data"]["run"]
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    assert command_run["routing"]["planner"]["target"] == first
    assert command_run["routing"]["selected"]["target"] == second
    status = command("/agents")
    assert command_run["id"] in status["message"]
    auto = command("/agents auto sonnet codex:gpt-fixture -- Inspect hello.txt")["data"]["run"]
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    assert auto["provider"]=="claude"
    assert "--resume" not in f.calls("claude")[-1]["args"]
    f.git("switch", "-c", "another-branch")
    evidence = command("/agents evidence "+task["id"])
    assert evidence["data"]["freshness"]=="unavailable"
    f.api(endpoint, {"content":"Confirm the new branch", **first},202)
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    assert "--resume" not in f.calls("claude")[-1]["args"]
    print("PASS    Composer commands, native session scope, evidence and missing checkout guards")

    # While planning, neither a second assignment in another conversation nor
    # a checkout switch can make the builder write against the wrong branch.
    hold = f.root / "hold"
    hold.touch()
    calls = len(f.calls("claude"))
    builds = len(f.calls("codex"))
    command("/agents plan sonnet build codex:gpt-fixture -- Plan while paused")
    wait_for(lambda: len(f.calls("claude")) > calls)
    other = f.api("threads", {"title":"Busy", "projectId":pid,"model":"sonnet"})["thread"]["id"]
    f.api(f"threads/{other}/runs", {"content":"Edit the same files", **first}, 409)
    f.git("switch", "main")
    hold.unlink()
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] != "running")
    stopped = f.api(endpoint)["runs"][0]
    assert stopped["status"] == "error" and "branch changed" in stopped["outputText"], stopped
    assert len(f.calls("codex"))==builds
    print("PASS    Active checkout reservation and cancellation of build after branch switch")


def check_worker_evidence(f):
    pid = f.api("projects")["projects"][0]["id"]
    tid = f.api("threads", {"title":"Worker evidence","projectId":pid,"model":"sonnet"})["thread"]["id"]
    team = f.api("hive/runs", {"projectId":pid, "threadId":tid, "goal":"Check the two slices",
        "workers":[{"name":"one","provider":"claude","folder":"src"},
                   {"name":"two","provider":"codex","folder":"docs"}]})["run"]
    endpoint = f"threads/{tid}/runs"
    wait_for(lambda: f.api(endpoint)["runs"][0]["status"] == "completed")
    f.stop()
    f.start()
    url = endpoint + "/" + team["id"] + "/evidence"
    result = f.api(url)
    assert result["freshness"]=="notChecked" and result["gitEvidence"] is None
    assert len(result["workers"])==2
    assert all(w["freshness"]=="current" and w["gitEvidence"]["status"]=="passed"
               for w in result["workers"]), result
    paths = [f.root / "data" / "worktrees" / pid / w["worktree"] for w in result["workers"]]
    (paths[0] / "hello.txt").write_text("A later edit.")
    assert [w["freshness"] for w in f.api(url)["workers"]]==["stale","current"]
    summary = f.api("commands/execute", {"projectId":pid,"threadId":tid,
                    "input":"/agents evidence "+team["id"]})["message"]
    assert "combined result is unchecked" in summary and "stale" in summary and "current" in summary
    assert (paths[1]/"hello.txt").read_text()=="first version\n"
    print("PASS    Per-worker checks after restart and selective invalidation of edited worktree")

    url = f"threads/{tid}/messages"
    reply = f.api(url, {"content":"Respond to this non-streaming client", "provider":"claude",
                        "model":"sonnet"})
    assert "stale label" in reply["assistantMessage"]["content"]
    calls = len(f.calls("claude"))
    for provider in ("unrecognized", "agy"):
        reply = f.api(url, {"content":"No fallback", "provider":provider, "model":"fixture"},503)
        assert reply["code"]=="provider_failed"
    assert len(f.calls("claude"))==calls
    print("PASS    Non-streaming provider failure and prevention of silent provider fallback")


def check_steering(f):
    pid = f.api("projects")["projects"][0]["id"]
    tid = f.api("threads", {"title":"Directing work","projectId":pid,"model":"sonnet"})["thread"]["id"]
    endpoint = f"threads/{tid}"
    runs = endpoint+"/runs"
    hold = f.root / "hold"
    queued = lambda: f.api(endpoint+"/messages")["queuedSteers"]
    calls = len(f.calls("claude"))
    hold.touch()
    f.api("commands/execute", {"input":"/agents plan sonnet build codex:gpt-fixture -- Review the files",
            "threadId":tid, "worktree":"main", "projectId":pid})
    wait_for(lambda: len(f.calls("claude")) > calls)
    voice = f.api("voice/dispatch", {"threadId":tid, "projectId":pid,
                                     "transcript":"Keep the layout unchanged"})
    assert voice["steered"] and voice["threadId"]==tid and len(queued())==1, voice
    hold.unlink()
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="completed")
    assert "Keep the layout unchanged" in f.calls("codex")[-1]["args"][-1]
    assert not queued()
    # No CLI can receive another instruction after reading its one-shot prompt.
    calls = len(f.calls("claude"))
    hold.touch()
    f.api(runs, {"provider":"claude","model":"sonnet","gear":"Orchestrator","content":"Read the file"})
    wait_for(lambda: len(f.calls("claude")) > calls)
    update = f.api(endpoint+"/steer", {"content":"Preserve the keyboard shortcuts"})["queued"]
    hold.unlink()
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="completed")
    assert [item["id"] for item in queued()]==[update["id"]]
    assert "Preserve the keyboard shortcuts" not in f.calls("claude")[-1]["args"][-1]
    f.stop()
    f.start()
    f.api(runs, {"provider":"agy","model":"agy:fixture","gear":"Quick","content":"Missing tool"})
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="error")
    assert [item["id"] for item in queued()]==[update["id"]]
    next_run = f.api(runs, {"provider":"claude","model":"sonnet","gear":"Quick","content":"Continue"})["run"]
    wait_for(lambda: f.api(runs)["runs"][0]["status"]=="completed")
    assert "Preserve the keyboard shortcuts" in f.calls("claude")[-1]["args"][-1]
    assert not queued()
    with f.db() as db:
        assert db.execute("SELECT delivered_run_id FROM steering_queue WHERE id=?",
                          (update["id"],)).fetchone()[0]==next_run["id"]
    print("PASS    Voice update during planning and late steering retained across restart and failed dispatch")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="vc-engine-") as tmp:
        instance = Fixture(Path(tmp), Path(sys.argv[1]).resolve())
        try:
            check_recovery(instance)
            check_routing(instance)
            check_worker_evidence(instance)
            check_steering(instance)
        finally:
            instance.stop()
            (instance.root / "hold").unlink(missing_ok=True)
