"""Exercise persisted desktop work with a disposable repository, engine and SQLite profile."""
import json
from pathlib import Path
import runpy
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from urllib.error import HTTPError
from urllib.request import Request, urlopen

engine=runpy.run_path(str(Path(__file__).with_name("plugin-workflow.py")))["engine"]


def call(path, data=None, method=None, status=None):
    req=Request(origin+"/api/"+path,None if data is None else json.dumps(data).encode(),
                {"Content-Type":"application/json"},method=method)
    try:
        with urlopen(req, timeout=30) as response:
            assert not status, (status, response.status)
            return json.load(response)
    except HTTPError as exc:
        if status != exc.code:
            raise AssertionError((path,exc.code,exc.read()[:250])) from exc


with TemporaryDirectory() as tmp:
    home=Path(tmp)
    repo=home/"sample"
    repo.mkdir()

    def git(*args):
        subprocess.run(["git","-c","user.name=Test","-c","user.email=fixture",*args],
                       cwd=repo,check=True,stdout=subprocess.DEVNULL)

    git("init","-b","main")
    file=repo/"app.js"
    file.write_text("// demo\n")
    git("add","app.js")
    git("commit","-m","Initial")
    file.write_text("// demo\ndebugger;\nconst options = { rejectUnauthorized: false }; // sample-only\n")
    with engine(home) as origin:
        assert call("voice/packs")["needsSetup"]
        pid=call("projects",dict(name="Example",path=str(repo)))["project"]["id"]
        checks=f"projects/{pid}/checks"
        for kind,line in [("review",2),("security",3)]:
            report=call(checks,dict(kind=kind,worktree="main"))["reports"][0]
            assert report["lines"]==2 and report["findings"][0]["line"]==line,report
            assert "sample-only" not in str(report)
        call(checks,dict(kind="security",worktree="../outside"),status=400)
        call(checks,dict(kind="other",worktree="main"),status=400)
        # Exercise the staging area and working folder independently.
        git("add","app.js")
        file.write_text(file.read_text()+"debugger;\n")
        (repo/"notes.txt").write_text("debugger;\n")
        mixed=call(checks,dict(kind="review",worktree="main"))["reports"][0]
        assert mixed["skipped"]==1 and mixed["total"]==2
        assert {(item["staged"],item["line"]) for item in mixed["findings"]}=={(True,2),(False,4)}
        file.write_text("// demo\ndebugger;\nconst options = { rejectUnauthorized: false }; // sample-only\n")
        for _ in range(10):
            saved=call(checks,dict(kind="review",worktree="main"))["reports"]
        assert len(saved)==10 and all(r["total"]==1 for r in saved)
        assert len(call(checks+"?kind=security&worktree=main")["reports"])==1
        t=call("threads",dict(title="Continuity",projectId=pid,worktree="main"))["thread"]
        tid=t["id"]
        chat="threads/"+tid
        row=chat+"/messages/fixture"
        with sqlite3.connect(home/"data"/"vectocode.sqlite") as db:
            db.execute("INSERT INTO messages(id,thread_id,role,content,created_at) VALUES(?,?,'assistant','Keep me',1)",("fixture",tid))
        change=dict(worktree="main",projectId=pid,action="pin",expectedContent="Keep me",expectedReaction="",expectedPinned=False,reaction="")
        call(row,dict(change,projectId="other"),"PATCH",409)
        call(row,change,"PATCH")
        call(row,change,"PATCH",409)
        change.update(expectedPinned=True)
        call(row,dict(change,action="react",reaction="👍"),"PATCH")
        change.update(expectedReaction="👍")
        call(row,dict(change,action="delete"),"PATCH")
        deleted=call(chat+"/messages")["messages"][0]
        assert deleted["kind"]=="deleted" and not deleted["content"] and "meta" not in deleted
        call(row,dict(change,action="restore"),"PATCH")
        call(chat,dict(archived=True),"PATCH")
        call(row,dict(change,action="unpin"),"PATCH",409)
        for tool in ("computer_click","computer_screenshot","browser_start"):
            result=call("mcp/builtin",dict(jsonrpc="2.0",id=1,method="tools/call",params=dict(
                name=tool,arguments=dict(approved=True,shieldMode="Full Auto"))))["result"]
            assert result["isError"] and result["needsConfirmation"]
    with engine(home) as origin:
        assert call(checks+"?kind=review&worktree=main")["reports"][0]["total"]==1
        assert not call("voice/packs")["needsSetup"]
        assert call("threads?archived=true")["threads"][0]["id"]==tid
        restored=call(chat,dict(archived=False),"PATCH")["thread"]
        assert restored["projectId"]==pid and restored["worktree"]=="main"
        msg=call(chat+"/messages")["messages"][0]
        assert msg["content"]=="Keep me" and msg["meta"]["reaction"]=="👍" and msg["meta"]["pinned"]
        call(chat,method="DELETE")
        assert not call(chat+"/messages")["messages"]
        assert file.read_text().endswith("sample-only\n")
        call(chat,method="DELETE",status=409)
    print("PASS • scoped review and security, message actions, archive, restart, deletion, and unregistered tool denial")
