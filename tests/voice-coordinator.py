"""Exercise the real desktop server against three local live-provider doubles.
Uses only loopback, disposable projects, no microphone, API keys or cloud quota.
"""
import json
import os
from pathlib import Path
import queue
import socket
import subprocess
import tempfile
import threading
import time
from urllib.request import Request,urlopen
from urllib.error import HTTPError
from websockets.sync.client import connect
from websockets.sync.server import serve

sessions=queue.Queue()
def provider(sock):
    sessions.put(sock)
    for _ in range(1200):
        if sock.close_code is not None:return
        time.sleep(.05)

def request(path,body=None,method=None,refuse=False):
    req=Request(base+"/api/"+path,json.dumps(body).encode() if body is not None else None,
                {"Content-Type":"application/json"},method=method)
    try:
        with urlopen(req,timeout=12) as res:
            assert not refuse
            return json.load(res)
    except HTTPError as exc:
        if not refuse or exc.code not in [400,409]:
            raise AssertionError((path,exc.code,exc.read()[:200])) from exc

def receive(sock,kind):
    for _ in range(50):
        data=json.loads(sock.recv(timeout=8))
        assert data.get("type")!="voice.error",data
        if data.get("type")==kind:return data
    raise AssertionError(kind)

def run(provider):
    gemini=provider=="gemini_live"
    config=lambda **params:request("voice/config",params,"PUT")["config"]
    assert not config(provider=provider,enabled=True)["workspaceCoordinator"]
    assert config(workspaceCoordinator=True,expectedProvider=provider)["workspaceCoordinator"]
    start=request("voice/session/start",dict(provider=provider,threadId=threads[0],projectId=projects[0]))
    sid=start["state"]["sessionId"]
    request("voice/config",dict(workspaceCoordinator=False,expectedProvider=provider),"PUT",True)
    with connect(base.replace("http:","ws:")+"/ws/voice",proxy=None) as app:
        receive(app,"voice.state")
        live=sessions.get(timeout=8)
        setup=live.recv(timeout=8)
        settings=json.loads(setup)
        if gemini:
            tools=settings["setup"]["tools"][0]["functionDeclarations"]
        else:
            session=settings["session"]
            tools=session["tools"]
            if provider=="openai_realtime":
                assert session["audio"]["output"]["voice"]
            else:
                assert session["voice"]
        assert {tool["name"] for tool in tools}=={
            "workspace_status","workspace_read_thread","workspace_plan","workspace_new_thread","workspace_models",
            "workspace_configure","workspace_open_thread","workspace_controls","workspace_use",
            "workspace_check","workspace_view",
        }
        def call(n,name,args):
            if gemini:
                data={"toolCall":{"functionCalls":[dict(id=str(n),name=name,args=args)]}}
            else:
                data=dict(type="response.function_call_arguments.done",call_id=str(n),name=name,arguments=json.dumps(args))
            live.send(json.dumps(data))
            if not gemini:live.send(json.dumps(dict(type="response.done",response={"status":"completed"})))
        def result(n):
            msg=json.loads(live.recv(timeout=8))
            if gemini:
                item=msg["toolResponse"]["functionResponses"][0]
                assert item["id"]==str(n)
                return item["response"]
            item=msg["item"]
            assert item["call_id"]==str(n)
            assert json.loads(live.recv(timeout=8))["type"]=="response.create"
            return json.loads(item["output"])
        call(1,"workspace_status",{})
        facts=result(1)
        assert facts["homeThreadId"]==threads[0] and str(home) not in str(facts),facts
        assert set(threads)=={x["threadId"] for x in facts["entries"] if "threadId" in x}
        call(2,"workspace_view",dict(view="security"))
        action=receive(app,"voice.control")
        assert action["args"]["view"]=="security"
        for key in ["obsolete",action["requestId"]]:
            app.send(json.dumps(dict(type="workspace_result",sessionId=sid,requestId=key,result={"status":key})))
        assert result(2)["status"]==action["requestId"]
        call(3,"workspace_new_thread",dict(title="Sample",projectId=projects[0]))
        assert result(3)["status"]=="desktop_required"
        call(4,"workspace_plan",{"steps":[dict(threadId="missing",instruction="Test")]})
        assert result(4)["status"]=="not_started"
        steps=[dict(threadId=t,instruction="Check the saved draft",mode=m) for t,m in zip(threads,["VectoSpark","VectoLead","VectoFleet"])]
        call(5,"workspace_plan",{"steps":steps})
        assert result(5)["status"]=="pending_user_review"
        draft=receive(app,"voice.dispatch")["clientAction"]["workspace"]
        assert draft["phase"]=="review" and [r["gear"] for r in draft["steps"]]==["Quick","Orchestrator","VectoHive"]
        assert draft["steps"][2]["action"]=="fleet"
        assert not request("threads/"+threads[0]+"/runs")["runs"] or provider!="gemini_live"
        call(5,"workspace_plan",{"steps":steps})
        call(6,"workspace_status",dict(projectId=projects[1]))
        report=result(6)
        assert report["pendingReview"] and all(x["projectId"]==projects[1] for x in report["entries"])
        def control(d,action,refuse=False):
            return request("voice/workspace",dict(action=action,sessionId=sid,planId=d["planId"]),refuse=refuse)
        control(draft,"apply",True)
        approved=control(draft,"refresh")["workspace"]
        if gemini:
            outcome=control(approved,"apply")["workspace"]
            assert outcome["phase"]=="result" and "Review team" in outcome["steps"][2]["status"],outcome
            control(approved,"apply",True)
            for t in threads[:2]:assert len(request("threads/"+t+"/runs")["runs"])==1
            assert not request("threads/"+threads[2]+"/runs")["runs"]
            for _ in range(100):
                if all(request("threads/"+t+"/runs")["runs"][0]["status"]!="running" for t in threads[:2]):break
                time.sleep(.1)
        else:
            control(approved,"cancel")
        call(7,"workspace_status",{})
        assert not result(7)["pendingReview"]
        call(8,"unknown",{})
        assert result(8)["status"]=="unsupported"
        # A server with no desktop confirmation hooks cannot silently consent.
        call(9,"workspace_configure",dict(threadId=threads[0],mode="VectoFleet"))
        assert result(9)["status"]=="unchanged"
        for number,kind in [(10,"review"),(11,"security")]:
            call(number,"workspace_check",dict(threadId=threads[0],kind=kind))
            assert result(number)["status"]=="check_unavailable"
        for number,tool,args,reply in [
            (12,"workspace_open_thread",dict(threadId=threads[1]),dict(status="opened")),
            (13,"workspace_controls",dict(query="check"),dict(status="available",controls=[])),
            (14,"workspace_use",dict(handle="stale"),dict(status="unavailable")),
        ]:
            call(number,tool,args)
            control_msg=receive(app,"voice.control")
            assert control_msg["tool"]==tool and control_msg["args"]==args
            app.send(json.dumps(dict(type="workspace_result",sessionId=sid,
                requestId=control_msg["requestId"],result=reply)))
            assert result(number)==reply
        call(15,"workspace_models",{})
        available=result(15)
        assert isinstance(available["models"],list) and str(home) not in str(available)
        request("voice/session/stop",dict(sessionId=sid))
    print("PASS",provider,"status, controls, approval, duplicates, routing and teardown",flush=True)

with tempfile.TemporaryDirectory() as tmp,serve(provider,"127.0.0.1",0) as double:
    home=Path(tmp)
    threading.Thread(target=double.serve_forever,daemon=True).start()
    with socket.socket() as probe:
        probe.bind(("127.0.0.1",0))
        port=probe.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    env={k:os.environ[k] for k in ("PATH","SystemRoot","WINDIR","TEMP","TMP","TMPDIR") if k in os.environ}
    env.update(HOME=tmp,USERPROFILE=tmp,XDG_CONFIG_HOME=tmp,
        VECTOCODE_PORT=str(port),VECTOCODE_DATA_DIR=str(home/"data"),VECTOCODE_TEST_ADAPTER="1",
        VECTOCODE_VOICE_UPSTREAM_URL=f"ws://127.0.0.1:{double.socket.getsockname()[1]}")
    server=subprocess.Popen([os.environ["VECTOCODE_SERVER_BIN"]],cwd=tmp,env=env,stdout=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:
                request("health")
                break
            except OSError:time.sleep(.1)
        projects=[];threads=[]
        for name in ["First","Second","Third"]:
            folder=home/name
            folder.mkdir()
            pid=request("projects",dict(name=name,path=str(folder)))["project"]["id"]
            projects.append(pid)
            threads.append(request("threads",dict(title="Same title",projectId=pid,model="gpt-5-codex"))["thread"]["id"])
        for name in ("gemini_live","openai_realtime","xai_realtime"):run(name)
    finally:
        server.terminate()
        server.wait(timeout=10)
        double.shutdown()
