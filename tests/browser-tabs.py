"""Disposable Chromium pages and a loopback-only fixture, without provider sign-in."""
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from pathlib import Path
import json, os, socket, subprocess, tempfile, threading, time
from urllib import request, error


class Page(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(f'<title>Tab {self.path}</title><input autofocus oninput="document.title=this.value">'.encode())


def test():
    with tempfile.TemporaryDirectory() as home, ThreadingHTTPServer(("127.0.0.1", 0), Page) as site:
        threading.Thread(target=site.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{site.server_port}"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = {**os.environ, "HOME":home, "VECTOCODE_TEST_ADAPTER":"1", "VECTOCODE_DATA_DIR":home,
               "VECTOCODE_PORT":str(port), "XDG_CONFIG_HOME":home, "XDG_CACHE_HOME":home}
        proc = subprocess.Popen([str(Path(os.environ["VECTOCODE_SERVER_BIN"]).resolve())],env=env)

        def call(path, payload=None):
            r = request.Request(f"http://127.0.0.1:{port}/api/" + (path if "/" in path else "browser/live/" + path),
                                None if payload is None else json.dumps(payload).encode(),
                                {"Content-Type":"application/json"})
            try:
                with request.urlopen(r, timeout=30) as response:
                    return json.load(response)
            except error.HTTPError as e:
                raise RuntimeError(e.read()[:220]) from e

        try:
            for _ in range(120):
                try:
                    call("status")
                    break
                except error.URLError:
                    time.sleep(.1)
            first = call("start", dict(url=url+"/one", visible=False))["activeTab"]
            def agent(name, **args):
                return call("mcp/builtin",dict(jsonrpc="2.0",id=2,method="tools/call",
                    params=dict(name=name,arguments=args)))["result"]
            call("connectors/mcp_builtin/connect",dict(fields={}))
            assert agent("computer_click",approved=True,shieldMode="Full Auto",x=1,y=1)["isError"]
            assert not agent("browser_snapshot").get("isError")
            call("action",dict(action="type",text="kept",source="user"))
            other = call("tabs",dict(action="new",id="",activeTab=first))
            second = other["activeTab"]
            assert len(other["tabs"]) == 2 and second != first
            assert not agent("browser_navigate",url=url+"/two").get("isError")
            assert call("status")["activeTab"]==second
            call("connectors/mcp_builtin/disconnect",{})
            assert agent("browser_snapshot")["isError"]
            call("navigate",dict(url=url+"/three"))
            call("action", dict(action="back",source="user"))
            time.sleep(.4)
            current = call("tabs",dict(action="select",id=first,activeTab=second))
            assert current["url"] == url+"/one" and current["title"]=="kept", current
            try:
                call("tabs",dict(action="close",id=first,activeTab=second))
                raise AssertionError("stale close accepted")
            except RuntimeError as e:
                assert "tabs changed" in str(e), e
            last = call("tabs",dict(action="close",id=first,activeTab=first))
            assert last["url"] == url+"/two" and len(last["tabs"])==1, last
            assert not call("tabs",dict(action="close",id=second,activeTab=second))["running"]
            print("Two real Chromium tabs kept their history and unsent input, rejected stale close, and stopped cleanly.")
        finally:
            try: call("stop",{})
            finally:
                proc.terminate()
                proc.wait(timeout=5)
                site.shutdown()


if __name__ == "__main__":
    test()
