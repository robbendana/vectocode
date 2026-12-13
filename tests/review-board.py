"""Exercise a disposable workbench, real SQLite and local Chromium.

Build the server and UI first, or set VECTOCODE_SERVER_BIN and VECTOCODE_UI_DIR.
Run python tests/review-board.py for the isolated core + browser paths.
Add --documents for local PDF, DOCX and PowerPoint integration. These fixtures
require reportlab, python-docx and python-pptx plus the local page renderer.
No live provider, real microphone, public comments or user projects are used.
"""
import argparse
import base64
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
from urllib.error import HTTPError
from urllib.request import Request, urlopen
import wave

from playwright.sync_api import expect, sync_playwright

engine = runpy.run_path(str(Path(__file__).with_name("plugin-workflow.py")))["engine"]


def audio():
    buf = io.BytesIO()
    with wave.open(buf, "wb") as stream:
        stream.setparams((1, 2, 16000, 0, "NONE", ""))
        stream.writeframes(bytes(16000 * 2 * 8))
    return buf.getvalue()


def encoded(mime, data):
    return "data:" + mime + ";base64," + base64.b64encode(data).decode()


def run(home, url, options):
    def api(path, body=None, status=200, method=None):
        req = Request(url + "/api/" + path,
                      data=json.dumps(body).encode() if body is not None else None,
                      headers={"content-type": "application/json"}, method=method)
        try:
            response = urlopen(req, timeout=70)
        except HTTPError as e:
            response = e
        with response:
            data = response.read()
            assert response.status == status, (path, response.status, data[:250])
            return json.loads(data)

    project = home / "store"
    project.mkdir()
    pid = api("projects", dict(name="Fieldwork", path=str(project)), 201)["project"]["id"]
    def thread(title):
        return api("threads", dict(title=title, projectId=pid, worktree="main"), 201)["thread"]["id"]
    tid = thread("Annual billing")
    other = thread("Separate review")
    scope = dict(projectId=pid, threadId=tid, worktree="main")
    def add(title, kind, **kwargs):
        return api("review/assets", dict(**scope, title=title, kind=kind, **kwargs))["artifact"]
    def item(art):
        return dict(**scope, artifactId=art["id"], version=art["version"], targetKind="artifact_note")

    art = add("Transcript", "text", content="A portable preview.")
    note = dict(**item(art), body="Use the revised text", voiceTranscript="Discarded words",
                requestId="example-note-1", anchor={"paragraph": 1})
    saved = api("review/comments", note, 201)["comment"]
    assert not saved.get("voiceTranscript")
    assert api("review/comments", note, 201)["comment"]["id"] == saved["id"]
    api("review/comments", {**note, "body": "Different note"}, 409)
    api("review/comments", {**note, "threadId":other}, 409)
    api("review/comments", {**note, "worktree":"wrong"}, 409)
    api("review/comments", {**note, "anchor":{"region":[0, 0, 0, 15]}}, 400)
    api("review/comments", {**note, "anchor":{"startMs":200,"durationMs":120}}, 400)
    api("review/comments/"+saved["id"], {"status":"resolved"}, 400, "PATCH")
    child = api("review/comments", dict(**item(art), replyTo=saved["id"], body="Keep the heading"), 201)["comment"]
    api("review/comments/"+saved["id"], None, 409, "DELETE")
    batch = dict(threadId=tid, commentIds=[saved["id"], child["id"]])
    api("review/comments/send-batch", {**batch, "threadId":other}, 409)
    api("review/comments/send-batch", dict(threadId=tid,commentIds=[child["id"], "missing"]), 409)
    delivery = api("review/comments/send-batch",batch)
    assert delivery["sentCount"] == 2 and delivery["message"]["threadId"] == tid
    text = delivery["message"]["content"]
    assert "Discarded words" not in text and all(t in text for t in ["Use the revised text","paragraph 1","v1","Transcript","Keep the heading"])
    api("review/comments/send-batch", batch, 409)
    api("review/comments/"+child["id"], None, 409, "DELETE")
    prior = api("review/comments", dict(**item(art), body="Older version only"), 201)["comment"]
    updated=add("Transcript", "text", content="Updated",artifactId=art["id"],expectedVersion=1,expectedStatus="pending")
    assert updated["version"]==2
    api("review/comments/send-batch", dict(threadId=tid,commentIds=[prior["id"]]),409)
    api(f"artifacts/{art['id']}/decision",dict(threadId=tid,expectedVersion=1,decision="approved"),409)
    assert api(f"artifacts/{art['id']}/versions/1/pages/1")["content"]=="A portable preview."
    print("PASS · Typed revisions, owners, edited words, saved replies, idempotent saves, atomic delivery, replay and stale verdicts.",flush=True)

    song=add("Audio cue","audio",dataUrl=encoded("audio/wav",audio()))
    api("review/comments", dict(**item(song),anchor=dict(startMs=3200,endMs=3100,durationMs=8000),body="Invalid range"),400)
    endpoint=f"artifacts/{song['id']}/versions/1/media/1"
    with urlopen(Request(url+"/api/"+endpoint,headers={"Range":"bytes=0-9"})) as res:
        assert res.status==206 and res.read()==audio()[:10]
    print("PASS · Byte-range playback and invalid interval handling.",flush=True)

    video=None
    if shutil.which("ffmpeg"):
        movie=home/"fixture.webm"
        subprocess.run(["ffmpeg","-nostdin","-v","error","-f","lavfi","-i","testsrc2=size=640x360:rate=12:duration=4",
                        "-threads","1","-c:v","libvpx","-deadline","realtime",str(movie)],check=True,timeout=35)
        video=add("Bar transition","video",dataUrl=encoded("video/webm",movie.read_bytes()))

    rendered=[]
    if options.documents:
        from docx import Document
        from pptx import Presentation
        from reportlab.pdfgen import canvas
        word=Document()
        deck=Presentation()
        pdf=canvas.Canvas(str(home/"pages.pdf"))
        for i in range(1,41):
            if i>1:
                word.add_page_break()
            word.add_paragraph("Paragraph in document "+str(i))
            slide=deck.slides.add_slide(deck.slide_layouts[0])
            slide.shapes.title.text="Slide number "+str(i)
            pdf.drawString(100,750,"Example page "+str(i))
            pdf.showPage()
        pdf.save()
        word.save(home/"pages.docx")
        deck.save(home/"pages.pptx")
        for ext in ["pdf","docx","pptx"]:
            file=home/("pages."+ext)
            doc=add("Guide · "+ext,"slides" if ext=="pptx" else "pages",
                    fileName=file.name,dataUrl=encoded("application/octet-stream",file.read_bytes()))
            rendered.append(doc)
            base=f"artifacts/{doc['id']}/versions"
            assert api(base)["versions"][0]["pageCount"]==40
            for n in [1,31,40,2]:
                page=api(f"{base}/1/pages/{n}")
                assert page["text"].strip().endswith(str(n)),(ext,n,page["text"][:120])
                with urlopen(url+f"/api/{base}/1/media/{n}") as res:
                    assert res.read(8)==b"\x89PNG\r\n\x1a\n"
            api("review/comments",dict(**item(doc),anchor=dict(page=41),body="Out of range"),400)
            api("review/comments",dict(**item(doc),anchor=dict(page=40),body="Fix the ending"),201)
            print(f"PASS · {ext} → 40 pages, jump to 31 and 40, back to 2, text, PNGs and final-page comment.",flush=True)

    if options.api_only:
        return
    mockup = add("Checkout · Payment step", "html", content=(
        options.html.read_text() if options.html else
        "<main><h1>Fieldwork</h1><button>Pay now</button><p>Choose payment</p></main>"))
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=os.getenv("CHROMIUM") or shutil.which("chromium"),
                                   args=["--disable-background-networking"])
        ctx=browser.new_context(viewport=dict(width=1490,height=920))
        ctx.route("**/*",lambda r:r.continue_() if r.request.url.startswith(url+"/") else r.abort())
        p=ctx.new_page()
        p.set_default_timeout(12000)
        errors=[]
        p.on("pageerror",lambda error:errors.append(str(error)))
        p.add_init_script("""navigator.mediaDevices.getUserMedia=async()=>{throw Error("No live microphone in review tests")}""")
        p.goto(url)
        def button(name,extra=""):
            return p.locator(f'[data-act="{name}"]{extra}:visible').first
        def click(name,extra=""):
            button(name,extra).click()
        def shot(name):
            if options.screens:
                options.screens.mkdir(exist_ok=True)
                p.screenshot(path=str(options.screens/("VectoCode-Review-"+name+".png")))
        def open_item(artifact):
            click("open-art",f'[data-id="{artifact["id"]}"]')
            click("board-open",f'[data-id="{artifact["id"]}"]')
            expect(p.locator("#rb-title")).to_have_text(artifact["title"])
            expect(p.locator("#rb-body")).to_be_visible()
        def note(value):
            field=p.locator("#rb-body")
            field.fill(value)
            click("board-save")
            expect(field).to_have_value("")
            expect(p.locator(".rb-notes")).to_contain_text(value)
        click("open-thread",f'[data-id="{tid}"]')
        click("rp-tab",'[data-tab=outputs]')
        with urlopen(url+f"/api/artifacts/{mockup['id']}/raw") as response:
            csp=response.headers["Content-Security-Policy"]
            assert "allow-scripts" not in csp and "default-src 'none'" in csp and "sandbox" in csp
        assert mockup.get("reviewCopy") is True
        selected_copy=next(a for a in api("artifacts?project_id="+pid)["artifacts"] if a["id"]==mockup["id"])
        assert selected_copy.get("reviewCopy") is True
        assert selected_copy["worktree"] == "main"
        open_item(mockup)
        click("board-region")
        surface=p.locator(".rb-hit")
        expect(surface).to_be_focused()
        p.keyboard.press("ArrowRight")
        p.keyboard.press("Enter")
        expect(p.locator("#rb-body")).to_be_focused()
        # A review marker sits on arbitrary artwork, including the workspace accent.
        def check_pin(pin):
            expect(pin).to_be_visible()
            expect(pin).to_have_css("background-color","rgb(23, 26, 32)")
            expect(pin).to_have_css("color","rgb(255, 255, 255)")
            expect(pin).to_have_css("border-top-color","rgb(255, 255, 255)")
        check_pin(p.locator(".rb-dot.pending"))
        note("Align this with the right edge.")
        expect(p.locator(".rb-dot")).to_have_count(1)
        box=surface.bounding_box()
        def point(rx,ry):
            return box["x"]+box["width"]*rx,box["y"]+box["height"]*ry
        p.mouse.move(*point(.057,.833))
        p.mouse.down()
        p.mouse.move(*point(.49,.942), steps=5)
        p.mouse.up()
        note("Show the full price on this payment button.")
        expect(p.locator(".rb-dot")).to_have_count(2)
        click("board-comments")
        expect(p.locator(".rb-aside")).to_be_hidden()
        box=surface.bounding_box()
        p.mouse.click(*point(.075,.064))
        field=p.locator("#rb-body")
        field.fill("Round the edge of this symbol without changing its size.")
        expect(p.locator(".rb-dot")).to_have_count(3)
        popup=p.locator(".rb-float")
        expect(popup).to_be_visible()
        marker=p.locator(".rb-dot.pending")
        m,card=marker.bounding_box(),popup.bounding_box()
        assert card["x"]>m["x"]+m["width"] or card["x"]+card["width"]<m["x"]
        assert not p.locator("#rb-send-agent").is_checked()
        for width in [1100,790,1490]:
            p.set_viewport_size({"width":width,"height":920})
            p.wait_for_function("""() => {
              const card=document.querySelector('.rb-float')?.getBoundingClientRect();
              const hit=document.querySelector('.rb-hit')?.getBoundingClientRect();
              const media=document.querySelector('.rb-web iframe')?.getBoundingClientRect();
              return !!media && !!hit && !!card && Math.abs(media.width-hit.width)<2 && card.top>=0 &&
                card.right<innerWidth && card.bottom<innerHeight;
            }""")
            cue=p.locator(".rb-point").last.bounding_box()
            pos=surface.bounding_box()
            assert abs((cue["x"]+cue["width"]/2-pos["x"])/pos["width"]-.075)<.004
            assert abs((cue["y"]+cue["height"]/2-pos["y"])/pos["height"]-.064)<.004
        shot("Point")
        p.keyboard.press("Escape")
        expect(popup).to_have_count(0)
        expect(marker).to_be_focused()
        p.keyboard.press("Enter")
        expect(field).to_be_focused()
        expect(field).to_have_value("Round the edge of this symbol without changing its size.")
        click("board-all-comments")
        expect(p.locator("#rb-filter")).to_be_visible()
        p.locator("#rb-filter").select_option("draft")
        expect(p.locator(".rb-comment-list .rb-note")).to_have_count(2)
        shot("Menu")
        p.keyboard.press("Escape")
        expect(p.locator(".rb-aside")).to_be_hidden()
        click("board-comments")
        expect(field).to_have_value("Round the edge of this symbol without changing its size.")
        print("PASS · Full-width editor beside the mark, keyboard close and return, filter and rail recovery.",flush=True)
        shot("Pins")
        click("board-close")
        click("board-open")
        expect(field).to_have_value("Round the edge of this symbol without changing its size.")
        note("Round the edge of this symbol without changing its size.")
        expect(p.locator(".rb-dot")).to_have_count(3)
        p.locator(".rb-dot").first.click()
        expect(p.locator(".rb-note.selected")).to_contain_text("Align this")
        for accent in ("#ffffff","#171a20","#81b6ff"):
            p.locator("#review-board").evaluate("(board,c)=>board.style.setProperty('--vc-accent',c)",accent)
            check_pin(p.locator(".rb-dot.selected"))
            check_pin(p.locator(".rb-dot").last)
            check_pin(p.locator(".rb-note.selected .rb-pin-number"))
        p.locator("#review-board").evaluate("board=>board.style.removeProperty('--vc-accent')")
        click("board-reset")
        click("board-send")
        expect(p.locator(".rb-notes")).to_contain_text("Delivered to")
        messages=api(f"threads/{tid}/messages")["messages"]
        delivered=[m for m in messages if m["kind"]=="review_feedback" and "Round the edge" in m["content"]]
        assert len(delivered)==1,delivered
        assert "payment button" in delivered[0]["content"] and "region" in delivered[0]["content"]
        assert not api(f"threads/{tid}/runs")["runs"]
        print("PASS · Pointer, keyboard, three numbered marks, close recovery, linked note, exact send and no automatic run.",flush=True)
        click("board-resolve")
        expect(p.locator(".rb-notes")).to_contain_text("Resolved")
        p.get_by_role("button",name="Reopen note").first.click()
        expect(p.get_by_role("button",name="Reopen note")).to_have_count(0)
        click("board-decide",'[data-choice=changes_requested]')
        click("board-confirm")
        expect(p.locator(".rb-status")).to_contain_text("change request")
        click("board-back")
        click("board-edit")
        p.locator("#rb-text").fill("<main><h1>Updated Fieldwork</h1><button>Pay $104.16</button></main>")
        click("board-import")
        expect(p.locator(".rb-verdict")).to_contain_text("v2")
        p.locator("#rb-compare").select_option("1")
        expect(p.locator(".rb-asset")).to_have_count(2)
        click("board-decide",'[data-choice=approved]')
        click("board-confirm")
        expect(p.locator(".rb-verdict")).to_contain_text("Approved")
        click("board-decide",'[data-choice=reopen]')
        click("board-confirm")
        expect(p.locator(".rb-verdict")).to_contain_text("In review")
        click("board-close")
        print("PASS · Immutable returned version, comparison, human approval and reopen.",flush=True)
        open_item(song)
        track=p.locator(".rb-audio audio")
        p.wait_for_function("Number.isFinite(document.querySelector('.rb-audio audio')?.duration)")
        track.evaluate("a=>a.currentTime=1.25")
        click("board-time")
        track.evaluate("a=>a.currentTime=4.75")
        click("board-end")
        expect(p.locator(".rb-target")).to_contain_text("0:01.250")
        note("Fade the backing track here.")
        track.evaluate("a=>a.currentTime=0")
        click("board-jump")
        assert abs(track.evaluate("a=>a.currentTime")-1.25)<.02
        click("board-close")
        print("PASS · Local player timestamp, range, draft and exact seek on return.",flush=True)
        if video:
            open_item(video)
            track=p.locator(".rb-media video")
            p.wait_for_function("Number.isFinite(document.querySelector('.rb-media video')?.duration)")
            track.evaluate("v=>v.currentTime=0.75")
            click("board-time")
            track.evaluate("v=>v.currentTime=2")
            click("board-end")
            click("board-region")
            surface.press("Enter")
            expect(p.locator(".rb-target")).to_contain_text("0:00.750")
            expect(p.locator(".rb-target")).to_contain_text("0:02.000")
            note("Hold the animation on this bar for one beat.")
            track.evaluate("v=>v.currentTime=3")
            click("board-jump")
            assert track.evaluate("v=>v.paused && Math.abs(v.currentTime-.75)<.015")
            click("board-close")
            print("PASS · Video frame point within a range and return to the start.",flush=True)
        open_item(updated)
        expect(p.locator(".rb-text")).to_be_focused()
        p.locator(".rb-text").evaluate("""el=>{const range=document.createRange();range.selectNodeContents(el);
                  getSelection().removeAllRanges();getSelection().addRange(range)}""")
        p.keyboard.press("Control+Alt+m")
        expect(p.locator(".rb-editor blockquote")).to_contain_text("Updated")
        note("Keep this exact phrase.")
        click("board-close")
        print("PASS · Text selection and keyboard inline comment.",flush=True)
        open_item(mockup)
        click("board-comments")
        click("board-region")
        surface.press("Enter")
        field.fill("Prepare only the selected note.")
        p.locator("#rb-send-agent").check()
        click("board-save")
        expect(p.locator("#review-board")).to_have_count(0)
        draft=p.locator("#prompt").input_value()
        assert "Prepare only the selected note." in draft and "v2" in draft and "payment button" not in draft
        assert not api(f"threads/{tid}/runs")["runs"]
        open_item(mockup)
        click("board-comments")
        click("board-region")
        surface.press("Enter")
        field.fill("Do not overwrite the chat.")
        p.locator("#rb-send-agent").check()
        click("board-save")
        expect(p.locator(".rb-status")).to_contain_text("existing draft")
        click("board-close")
        expect(p.locator("#prompt")).to_have_value(draft)
        assert not api(f"threads/{tid}/runs")["runs"]
        print("PASS · Explicit preparation leaves an unsent request and protects existing drafts.",flush=True)
        # A quick scroll from the web thumbnail to the next asset used to
        # deliver the click to the old iframe location in Chromium.
        thumbnail=p.locator(".review-current .stage-frame")
        expect(thumbnail).to_have_css("pointer-events","none")
        expect(thumbnail).to_have_attribute("sandbox","")
        if rendered:
            open_item(rendered[-1])
            expect(p.locator(".rb-asset")).to_be_visible()
            expect(p.locator(".rb-pager .rb-kind")).to_have_text("View only")
            p.locator("#rb-page").fill("31")
            p.locator("#rb-page").press("Enter")
            p.locator("#rb-page").blur()
            expect(p.locator(".rb-extract")).to_contain_text("Slide number 31",timeout=45000)
            shot("Slide")
            p.locator("#rb-body").fill("Draft on slide 31.")
            p.locator("#rb-page").fill("41")
            p.locator("#rb-page").blur()
            expect(p.locator("#rb-page")).to_have_value("31")
            expect(p.locator("#rb-body")).to_have_value("Draft on slide 31.")
            click("board-save")
            expect(p.locator("#rb-body")).to_have_value("")
            assert not button("board-edit").count()
            click("board-close")
            print("PASS · Actual slide 31 and view-only copy.",flush=True)
        # Exercise the real one-frame capture path with generated pixels. Never
        # open a system picker or read the desktop, camera or microphone.
        p.evaluate("""() => {
          navigator.mediaDevices.getDisplayMedia=async options=>{
            if (options.audio!==false || !options.video) throw Error("Unexpected capture scope");
            const canvas=document.createElement("canvas");
            canvas.width=640;canvas.height=360;
            const g=canvas.getContext("2d");
            const stream=canvas.captureStream(5);
            window.testCapture=stream;
            g.fillStyle="white";g.fillRect(0,0,640,360);g.fillStyle="black";g.font="36px sans-serif";g.fillText("Payment",60,94);
            stream.getVideoTracks()[0].requestFrame();
            return stream;
          };
        }""")
        click("board-new")
        click("board-capture")
        expect(p.locator("#rb-capture img")).to_be_visible()
        assert p.evaluate("testCapture.getTracks().every(t=>t.readyState==='ended')")
        p.locator("#rb-title-input").fill("Browser image")
        click("board-import")
        expect(p.locator(".rb-media img")).to_be_visible()
        assert not button("board-edit").count()
        click("board-region")
        surface.press("Enter")
        note("Increase the spacing above this label.")
        click("board-close")
        before=len(api("artifacts?project_id="+pid)["artifacts"])
        p.evaluate("""()=>{navigator.mediaDevices.getDisplayMedia=async()=>{throw Error("Picker canceled")}}""")
        click("board-new")
        click("board-capture")
        expect(p.locator(".rb-status")).to_contain_text("Picker canceled")
        click("board-cancel")
        assert before==len(api("artifacts?project_id="+pid)["artifacts"])
        print("PASS · Synthetic window capture with no audio, ended track, image note and canceled picker.",flush=True)
        assert not errors,errors
        browser.close()


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--api-only",action="store_true")
    parser.add_argument("--documents",action="store_true")
    parser.add_argument("--screens",type=Path)
    parser.add_argument("--html",type=Path)
    options=parser.parse_args()
    with tempfile.TemporaryDirectory() as root, engine(Path(root)) as origin:
        run(Path(root),origin,options)
