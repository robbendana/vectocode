"""Browser test with a real disposable server and FFmpeg, no external model or microphone.

Build the workbench first, then set VECTOCODE_SERVER_BIN and VECTOCODE_UI_DIR as in
plugin-workflow.py. Only the final speech recognizer and inference are simulated.
"""
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from urllib.request import Request, urlopen

from playwright.sync_api import expect, sync_playwright

engine = runpy.run_path(str(Path(__file__).with_name("plugin-workflow.py")))["engine"]
recovery = runpy.run_path(str(Path(__file__).with_name("engine-recovery.py")))
media = runpy.run_path(str(Path(__file__).with_name("media-windows.py")))


def setup(home):
    folder = home / "recordings"
    folder.mkdir()
    media["sample"](folder / "recovery.mp4", 67, True)
    # WebM has built-in browser decoding even on hosts with no MP4 playback.
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=160x96:rate=5",
                    "-threads","1","-c:v","libvpx","-t","6",str(folder / "silent.webm")],
                   check=True,timeout=25)
    tools = home / "bin"
    tools.mkdir()
    for tool in ("git", "ffmpeg", "ffprobe"):
        recovery["link_tool"](tools, tool, shutil.which(tool))
    media["fake_speech"](SimpleNamespace(root=home,bin=tools))
    return folder, tools


def run(origin, folder, browser):
    def api(path, data=None):
        req = Request(origin + "/api/" + path, headers={"Content-Type":"application/json"},
                      data=None if data is None else json.dumps(data).encode())
        with urlopen(req, timeout=12) as r:
            return json.load(r)
    assert api("health")["testAdapter"] is True
    project = api("projects",dict(name="Local recordings",path=str(folder)))["project"]["id"]
    thread = api("threads",dict(projectId=project,title="Review the retry recording",gear="Quick",
                                model="claude-sonnet-4-6",worktree="main"))["thread"]
    tid = thread["id"]
    ctx = browser.new_context(viewport={"width":1550,"height":1040})
    ctx.route("**/*",lambda r:r.continue_() if r.request.url.startswith(origin + "/") else r.abort())
    p = ctx.new_page()
    p.set_default_timeout(22000)
    expect.set_options(timeout=22000)
    errors, posts = [], []
    p.on("pageerror",lambda e:errors.append(str(e)))
    p.on("request",lambda r:posts.append(r.post_data_json) if r.method=="POST" and r.url.endswith("/runs") else None)
    def button(name,extra=""):
        return p.locator(f'[data-act="{name}"]'+extra).first
    def shot(name):
        if directory := os.environ.get("VC_MEDIA_SHOTS"):
            p.screenshot(path=str(Path(directory)/(name+".png")),animations="disabled")
    try:
        p.goto(origin)
        button("open-thread",f'[data-id="{tid}"]').click()
        button("rp-tab",'[data-tab="files"]').click()
        button("tree-file",'[data-path="recovery.mp4"]').click()
        expect(button("attach-media")).to_have_count(0)
        button("media-extract").click()
        expect(p.locator(".clip-frame img")).to_have_count(6)
        expect(p.locator(".clip-segment")).to_have_count(2)
        assert p.locator(".clip-frame img").evaluate_all("nodes=>nodes.every(n=>n.naturalWidth>0)")
        button("media-toggle",'[data-id="frame"][data-index="1"]').click()
        button("media-toggle",'[data-id="segment"][data-index="1"]').click()
        button("media-window",'[data-id="next"]').click()
        expect(p.locator(".clip-nav")).to_contain_text("00:30")
        button("media-toggle",'[data-id="frame"][data-index="1"]').click()
        button("media-window",'[data-id="next"]').click()
        expect(p.locator(".clip-nav")).to_contain_text("01:07")
        expect(button("media-window",'[data-id="next"]')).to_be_disabled()
        expect(p.locator(".clip-segment")).to_have_count(1)
        button("media-toggle",'[data-id="segment"]').click()
        expect(p.locator(".clip-selection")).to_contain_text("2 frames")
        expect(p.locator(".clip-selection")).to_contain_text("2 speech clips")
        p.locator(".clip-nav").scroll_into_view_if_needed()
        shot("media-clips")
        button("media-stage").click()
        expect(p.locator("#env-chips")).to_contain_text("2 frames",timeout=6500)
        p.locator("#prompt").fill("Review only these moments.")
        button("send").click()
        expect(p.locator(".media-confirm")).to_contain_text("Test adapter")
        expect(p.locator(".media-confirm img")).to_have_count(2)
        shot("media-confirm")
        p.locator("[data-no]").click()
        assert not posts
        button("send").click()
        with p.expect_response("**/runs") as done:
            p.locator("[data-yes]").click()
        assert done.value.ok, (done.value.status, done.value.json().get("code"))
        assert len(posts)==1
        body = posts[0]
        assert body["mediaApproval"]["confirmed"] and body["mediaApproval"]["threadId"]==tid
        assert [f["timestampSec"] for f in body["mediaFrames"]]==[5,35]
        assert "[00:15–00:30]" in body["content"] and "[01:00–01:07]" in body["content"]
        assert "[00:00–00:15]" not in body["content"] and "recovery.mp4" not in json.dumps(body)
        expect(p.locator("#env-chips")).to_be_empty()
        assert "data:image/jpeg" not in json.dumps(api(f"threads/{tid}/messages"))
        print("PASS   Real decode across 67 seconds, selected JPEGs and timed speech, consent and single simulated send")
        button("tree-file",'[data-path="silent.webm"]').click()
        button("media-extract").click()
        expect(p.locator(".clip-lines")).to_contain_text("no audio track")
        button("media-toggle",'[data-id="frame"]').click()
        p.wait_for_function('document.querySelector("video").readyState >= 1')
        button("media-seek",'[data-sec="3"]').click()
        p.wait_for_function('document.querySelector("video").currentTime === 3')
        button("media-window",'[data-id="position"]').click()
        expect(p.locator("#media-start")).to_have_value("3")
        with (folder / "silent.webm").open("ab") as video:
            video.write(b"fixture revision")
        button("media-extract").click()
        expect(p.locator(".clip-error")).to_contain_text("recording changed")
        expect(button("media-stage")).to_have_count(0)
        button("media-reset").click()
        expect(button("media-reset")).to_have_count(0)
        assert not errors, errors
        print("PASS   Silent recording, real player seek and playhead, file change invalidation and reload")
    finally:
        ctx.close()


if __name__ == "__main__":
    with TemporaryDirectory(prefix="vc-clip-ui-") as temp, sync_playwright() as pw:
        home = Path(temp)
        folder, tools = setup(home)
        browser = pw.chromium.launch(executable_path=os.environ.get("CHROMIUM") or shutil.which("chromium"),
                                     args=["--disable-background-networking"])
        old_path = os.environ["PATH"]
        try:
            os.environ["PATH"] = recovery["isolated_path"](tools)
            with engine(home) as origin:
                os.environ["PATH"] = old_path
                run(origin, folder, browser)
        finally:
            os.environ["PATH"] = old_path
            browser.close()
