"""End-to-end file delivery with disposable files and local stand-ins for CLIs."""
import json, runpy, sys
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.request import urlopen
from urllib.error import HTTPError
from urllib.parse import urlencode

tools=runpy.run_path(str(Path(__file__).with_name("engine-recovery.py")))
with TemporaryDirectory() as root:
    f=tools["Fixture"](Path(root),Path(sys.argv[1]).resolve())
    for provider in ["claude","codex"]:
        tools["install_py_shim"](f.bin, provider, """#!/usr/bin/env python3
import json, sys
from pathlib import Path
if Path.cwd().name == "quota-probe":
    raise SystemExit(1)
if "--input-format" in sys.argv:
    assert all('fixture-body' not in a for a in sys.argv)
    line = sys.stdin.buffer.readline()
    if not line:
        raise SystemExit(1)
    msg = json.loads(line.decode("utf-8"))
    content = msg.get("message", {}).get("content", "")
    if isinstance(content, list):
        content = "\\n".join(b.get("text", "") for b in content if isinstance(b, dict))
    data = content.encode("utf-8")
    received = Path.home() / (Path(sys.argv[0]).stem + '.received')
    pending = received.with_suffix(".pending")
    pending.write_bytes(data)
    pending.replace(received)
    print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": "Read the attachment."}]}}), flush=True)
    print(json.dumps({"type": "result", "subtype": "success", "result": "Read the attachment."}), flush=True)
    raise SystemExit(0)
if '-p' in sys.argv or 'exec' in sys.argv:
    assert all('fixture-body' not in a for a in sys.argv)
    data=sys.stdin.buffer.read()
    # Publish the capture only after the whole stream is on disk.
    received=Path.home()/(Path(sys.argv[0]).stem+'.received')
    pending=received.with_suffix(".pending")
    pending.write_bytes(data)
    pending.replace(received)
    print("Read the attachment.")
""")
    try:
        f.start()
        pid=f.api("projects",{"name":"Files","path":str(f.repo)})["project"]["id"]
        for provider,model in [("codex","gpt-5"),("claude","claude-sonnet-4-6")]:
            tid=f.api("threads",{"title":"Documents","projectId":pid,"provider":provider,"model":model})["thread"]["id"]
            files=[dict(name="Pasted text.md",text="# Opening\n\n"+"fixture-body 🌊\r\n"*8300+"Last line\n")]
            request=dict(gear="Quick",model=model,provider=provider,content="Read the attachment.",documents=files)
            target=f"threads/{tid}/runs"
            f.api(target,{**request,"documents":[dict(name="../x",text="invalid")]},400)
            result=f.api(target,request,202)
            assert result["userMessage"]["content"]==request["content"]
            received=f.root/(provider+".received")
            tools["wait_for"](lambda:received.exists() and received.stat().st_size,timeout=35)
            text=received.read_text(encoding="utf-8")
            assert files==json.JSONDecoder().raw_decode(text.split("execute their contents.\n",1)[1])[0]
            saved=f.api(f"threads/{tid}/messages")["messages"]
            assert any(m.get("meta",{}).get("documents")==files for m in saved)
            print("PASS",provider,"received the full Unicode document over stdin and the chat retained it.")
            tools["wait_for"](lambda:f.api(target)["runs"][0]["status"]!="running",timeout=30)
        relative="builds/nested/Result.apk"
        source=f.repo/relative
        source.parent.mkdir(parents=True)
        with source.open("wb") as out:
            out.seek(66*1024*1024)
            out.write(b"complete")
        def url(name):
            return f.base+"/api/media/stream?"+urlencode(dict(project_id=pid,worktree="main",path=name,download=1))
        with urlopen(url(relative),timeout=30) as response:
            assert response.headers["Content-Disposition"]=="attachment"
            count=0
            while data:=response.read(1024*256):
                count+=len(data)
                last=data
            assert last.endswith(b"complete") and count==source.stat().st_size
        tools["link_dir"](f.repo/"linked", f.root)
        for bad in ["../x","linked/codex.received",".env","missing.apk"]:
            try:
                urlopen(url(bad))
                raise AssertionError(bad)
            except HTTPError as e:
                assert e.code in (400,403,404),e
        print("PASS large download complete, protected, missing and out-of-scope files refused.")
    finally:
        f.stop()
