"""Real browser conversion, mocked transport, synthetic files and no live accounts."""
import io, runpy, subprocess, tempfile, unittest, zipfile
from pathlib import Path
from playwright.sync_api import expect
from PIL import Image, ImageDraw, ImageFont
from reportlab.pdfgen.canvas import Canvas
from reportlab.lib.utils import ImageReader
import openpyxl, docx, pptx

Menu=runpy.run_path(str(Path(__file__).with_name("desktop-menu.py")))["Menu"]
def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Attachments(name) for name in Attachments.__dict__ if name.startswith("test_"))

def pic():
    img=Image.new("RGB",(720,320),"white")
    ImageDraw.Draw(img).text((40,115),"Project River",font=ImageFont.truetype("DejaVuSans.ttf",60),fill="black")
    data=io.BytesIO()
    img.save(data,format="PNG")
    return data.getvalue()

def file(name,content,mime="application/octet-stream"):
    return dict(name=name,buffer=content,mimeType=mime)

class Attachments(Menu):
    def setup_chat(self,extra=None):
        expect.set_options(timeout=12000)
        self.page.set_default_timeout(18000)
        self.page.set_viewport_size(dict(width=1400,height=860))
        self.messages=[]
        self.requests=[]
        self.page.on("request",lambda r:self.requests.append(r.url))
        def runs(route):
            if route.request.method=="GET":
                return route.fulfill(json={"runs":[]})
            body=route.request.post_data_json
            message=dict(role="user",threadId="a",kind="chat",id="saved",content=body["content"],meta=dict(documents=body.get("documents",[])))
            self.messages.append(message)
            route.fulfill(json=dict(userMessage=message,run=dict(id="done",threadId="a",status="completed")),status=202)
        self.posts=self.fixture({"/api/threads/a/runs":runs,"/api/threads/a/messages":{"messages":self.messages},
            "/api/providers":{"providers":[dict(id="codex",models=["gpt-5"],installed=True,authenticated=True)]},
            "/api/threads/a/media-capability":dict(supported=True,provider="codex",model="gpt-5",gear="Quick",delivery="jpeg",destination="codex",maxFrames=4,maxBytesPerFrame=327680,maxDimension=1920),
            **(extra or {})},threads=[dict(id=k,projectId="one",title="Design the opening" if k=="a" else "Other",worktree="main",gear="Quick",model="gpt-5",provider="codex",shieldMode="Balanced") for k in "ab"])
        self.choose("a")
        self.prompt.fill("Compare these drafts.")
        self.chips=self.page.locator(".uploads .upload-open")

    def paste(self,text):
        return self.prompt.evaluate("""(input,text)=>{
          const data=new DataTransfer();data.setData("text/plain",text);
          return input.dispatchEvent(new ClipboardEvent("paste",{bubbles:true,cancelable:true,clipboardData:data}));
        }""",text)

    def upload(self,*files):
        self.action("menu",'[data-menu="attach"]').click()
        with self.page.expect_file_chooser() as fc:
            self.action("import-files").click()
        fc.value.set_files(list(files))

    def test_paste(self):
        self.setup_chat()
        self.assertTrue(self.paste("a"*4000))
        self.assertTrue(self.paste("🌊"*4000))
        texts=["Never change this\n"+"a"*4100,"# Draft\n"+"a"*4200,"<html><script>window.bad=true</script>"+"b"*4100+"</html>"]
        for t in texts:self.assertFalse(self.paste(t))
        expect(self.chips).to_have_count(3)
        tray=self.page.locator(".uploads summary")
        tray.press("Enter")
        self.chips.last.click()
        self.assertEqual(self.page.locator("dialog pre").text_content(),texts[-1])
        self.page.keyboard.press("Escape")
        self.assertFalse(self.page.evaluate("!!window.bad"))
        self.choose("b")
        expect(self.chips).to_have_count(0)
        self.choose("a")
        expect(self.chips).to_have_count(3)
        expect(self.prompt).to_have_value("Compare these drafts.")
        self.page.set_viewport_size(dict(width=480,height=360))
        expect(self.page.locator("#send-btn")).to_be_in_viewport()
        self.prompt.fill("! echo hello")
        expect(self.page.locator("#mode-pill")).to_be_visible()
        expect(self.page.locator("#send-btn")).to_be_disabled()
        expect(self.page.locator("#mode-pill")).to_contain_text("Remove attachments")
        self.capture("compact-upload")
        tray.press("Enter")
        expect(self.chips.first).to_be_visible()
        expect(self.page.locator("#send-btn")).to_be_in_viewport(ratio=1)
        expect(self.chips.last).to_be_in_viewport(ratio=1)
        def check_focus(row):
            expect(row).to_be_focused()
            self.assertTrue(row.evaluate("""el=>{
                const bounds=el.getBoundingClientRect(), style=getComputedStyle(el)
                const first=el.firstElementChild.getBoundingClientRect()
                const last=el.lastElementChild.getBoundingClientRect()
                return first.left-bounds.left>=8 && bounds.right-last.right>=8 &&
                  style.backgroundColor!=='rgba(0, 0, 0, 0)'
            }"""))
        check_focus(tray)
        self.capture("compact-files")
        self.page.keyboard.press("Tab")
        check_focus(self.chips.first)
        self.page.keyboard.press("Shift+Tab")
        tray.press("Enter")
        self.assertTrue(self.page.evaluate("""() => {
          const rect=s=>document.querySelector(s).getBoundingClientRect()
          return rect('.uploads').bottom<=rect('#mode-pill').top && rect('#mode-pill').bottom<=rect('#prompt').top
        }"""))
        self.prompt.fill("Compare these drafts.")
        self.action("send").click()
        expect(self.page.locator(".upload-history button")).to_have_count(3)
        docs=next(d["documents"] for path,d in self.posts if path.endswith("/runs"))
        self.assertEqual([d["text"] for d in docs],texts)
        self.assertEqual([d["name"].split(".")[-1] for d in docs],["txt","md","html"])
        expect(self.chips).to_have_count(0)

    def test_large_type_file_focus(self):
        p=self.page
        p.add_init_script("""localStorage.setItem('vc.appearance.v1',JSON.stringify({
          mode:'light',steps:'default',font:'Inter',size:19,readingSize:32,contrast:'strong',
          reduced:true,seasonal:false,
          dark:{background:'#0B0C0E',foreground:'#EEF2F6',accent:'#84DBB5'},
          light:{background:'#F7F9FB',foreground:'#181B21',accent:'#2563AC'}}))""")
        self.setup_chat()
        for i in range(8):
            self.assertFalse(self.paste(str(i)+"a"*4100))
        self.prompt.fill("! echo hello")
        tray=p.locator(".uploads summary")
        tray.press("Enter")
        for w,h in [(683,690),(480,360),(1400,860),(480,360)]:
            p.set_viewport_size(dict(width=w,height=h))
            expect(p.locator("#send-btn")).to_be_in_viewport(ratio=1)
            expect(p.locator(".winbar .vc-brand img:visible")).to_have_count(1)
            expect(p.locator(".winbar .vc-symbol" if w<=860 else ".winbar .vc-wordmark.on-light")).to_be_visible()
            expect(tray).to_be_in_viewport(ratio=1)
            expect(self.prompt).to_have_value("! echo hello")
        expect(p.locator("html")).to_have_css("--vc-reading-size","32px")
        for i in range(15):
            p.keyboard.press("Tab")
        expect(self.chips.last).to_be_focused()
        expect(self.chips.last).to_be_in_viewport(ratio=1)
        # At the end of the list no fragment of the previous filename should show.
        self.assertTrue(p.locator(".upload-items").evaluate("""el=>{
            const bounds=el.getBoundingClientRect()
            // A row's transparent focus gutter may extend beyond the scrollport.
            // Check the actual names, file icons and remove glyphs.
            const items=[...el.querySelectorAll(".ell,svg")].map(item=>item.getBoundingClientRect())
            const visible=items.filter(b=>b.bottom>bounds.top && b.top<bounds.bottom)
            return visible.length===9 && visible.every(b=>b.top>=bounds.top && b.bottom<=bounds.bottom)
        }"""))
        self.capture("compact-files-large")

    def test_documents(self):
        self.setup_chat()
        data=io.BytesIO()
        doc=docx.Document()
        doc.add_paragraph("Word processing")
        doc.save(data)
        word=file("Notes.docx",data.getvalue())
        data=io.BytesIO()
        wb=openpyxl.Workbook()
        wb.active.append(["Total",72])
        wb.save(data)
        sheet=file("Budget.xlsx",data.getvalue())
        data=io.BytesIO()
        with zipfile.ZipFile(data,"w") as z:
            z.writestr("META-INF/container.xml",'<container><rootfile full-path="OPS/content.opf"/></container>')
            z.writestr("OPS/content.opf",'<package><item id="b" href="b.xhtml"/><item id="a" href="a.xhtml"/><spine><itemref idref="a"/><itemref idref="b"/></spine></package>')
            for key in "ab":z.writestr("OPS/"+key+".xhtml",f"<html><body><p>Chapter {key}</p></body></html>")
        book=file("Book.epub",data.getvalue())
        self.upload(word,sheet,book)
        expect(self.chips).to_have_count(3)
        self.page.locator(".uploads summary").click()
        for chip,expected in zip(self.chips.all(),["Word processing","B1 72","Chapter a\n\nChapter b"]):
            chip.click()
            self.assertIn(expected,self.page.locator("dialog pre").text_content())
            self.page.keyboard.press("Escape")
        self.capture("attachments")
        self.page.get_by_role("button",name="Remove Book.epub").click()
        expect(self.chips).to_have_count(2)
        self.assertFalse(any(p.endswith("/runs") for p,d in self.posts))

    def test_scans_and_slides(self):
        self.setup_chat()
        data=io.BytesIO()
        pdf=Canvas(data,pagesize=(720,320))
        pdf.drawString(26,150,"Typed page")
        pdf.showPage()
        pdf.drawImage(ImageReader(io.BytesIO(pic())),0,0)
        pdf.save()
        slides=pptx.Presentation()
        slides.slides.add_slide(slides.slide_layouts[0]).shapes.title.text="Opening scene"
        slides.slides.add_slide(slides.slide_layouts[6]).shapes.add_picture(io.BytesIO(pic()),0,0)
        ppt=io.BytesIO()
        slides.save(ppt)
        self.upload(file("Pages.pdf",data.getvalue()),file("Story.pptx",ppt.getvalue()))
        expect(self.chips).to_have_count(2,timeout=60000)
        self.page.locator(".uploads summary").click()
        for chip,label in zip(self.chips.all(),["Typed page","Opening scene"]):
            chip.click()
            value=self.page.locator("dialog pre").text_content()
            self.assertIn(label,value)
            self.assertIn("[OCR]",value)
            self.assertIn("Project River",value)
            self.page.keyboard.press("Escape")
        self.assertFalse([url for url in self.requests if url.startswith("http") and not url.startswith(self.url+"/")])

    def test_inline(self):
        p=self.page
        p.add_init_script("window.saved=[]; window.__TAURI_INTERNALS__={invoke:async(id,payload)=>window.saved.push({id,payload})}")
        path="builds/old/Opening.html"
        answer=dict(role="assistant",id="art",threadId="a",kind="chat",content=f"Here’s the [opening page]({path}).")
        html="<h1>Project River</h1><p>Opening sequence</p><script>window.bad=true</script>"
        self.setup_chat({"/api/threads/a/messages":{"messages":[answer]}, "/api/projects/one/file-content":{"content":html}})
        link=p.locator(".thread-file")
        link.press("Enter")
        panel=p.locator(".thread-result")
        expect(panel.locator("pre")).to_have_text(html)
        panel.get_by_text("Preview",exact=True).click()
        expect(panel.frame_locator("iframe").locator("h1")).to_have_text("Project River")
        self.assertEqual(panel.locator("iframe").get_attribute("sandbox"),"")
        self.assertTrue(link.evaluate("b=>b.nextSibling?.textContent==='.'"))
        self.capture("inline-output")
        self.assertFalse(p.evaluate("!!window.bad"))
        for accept in (False,True):
            panel.get_by_text("Save a copy",exact=True).click()
            p.locator("[data-yes]" if accept else "[data-no]").click()
            self.assertEqual(p.evaluate("window.saved.filter(s=>s.id==='save_project_copy')"),
                [dict(id="save_project_copy",payload=dict(path=path,worktree="main",projectId="one"))] if accept else [])
        link.press("Enter")
        expect(panel).to_have_count(0)
        expect(self.prompt).to_have_value("Compare these drafts.")

    def test_recording(self):
        self.setup_chat({"/api/voice/transcribe":{"text":"The river."}})
        def sample(video):
            args=["ffmpeg","-loglevel","error","-f","lavfi","-i","sine=d=1"]
            if video:
                args+=["-f","lavfi","-i","color=s=160x90:d=1","-c:v","libvpx","-c:a","libopus"]
            with tempfile.TemporaryDirectory() as folder:
                name="clip.webm" if video else "clip.wav"
                dest=Path(folder)/name
                subprocess.run([*args,str(dest)],check=True)
                return file(name,dest.read_bytes(),"video/webm" if video else "audio/wav")
        self.upload(sample(False),sample(True))
        expect(self.chips).to_have_count(2)
        self.page.locator(".uploads summary").click()
        for chip in self.chips.all():
            chip.click()
            expect(self.page.locator("dialog pre")).to_contain_text("[0s] The river.")
            self.page.keyboard.press("Escape")
        self.upload(file("slides.gslides",b"{}"))
        expect(self.page.get_by_text("Google Drive shortcut",exact=False).first).to_be_visible()
        expect(self.chips).to_have_count(2)

    def test_picture_fit(self):
        self.setup_chat()
        p=self.page
        for w,h in [(1800,640),(300,1200),(96,72)]:
            data=io.BytesIO()
            Image.new("RGB",(w,h),"white").save(data,format="PNG")
            self.upload(file("Frame.png",data.getvalue(),"image/png"))
            self.chips.first.click()
            dialog=p.locator("dialog.picture-view")
            expect(dialog).to_be_visible()
            for width,height in [(1400,860),(480,360),(683,690),(1400,860)]:
                p.set_viewport_size(dict(width=width,height=height))
                rect=dialog.bounding_box()
                self.assertLessEqual(rect["width"],width-32)
                self.assertLessEqual(rect["height"],height-32)
                canvas=dialog.locator("canvas").bounding_box()
                self.assertLessEqual(canvas["width"],w+1)
                self.assertLessEqual(canvas["height"],h+1)
                self.assertAlmostEqual(canvas["width"],canvas["height"]*w/h,delta=1)
                self.assertLessEqual(rect["height"]-canvas["height"],155)
                self.assertLessEqual(rect["width"],max(canvas["width"]+28,417))
                expect(dialog.locator('[title="Use image"]')).to_be_in_viewport(ratio=1)
                expect(dialog.locator("canvas")).to_be_in_viewport(ratio=1)
            p.keyboard.press("Escape")
            p.locator(".upload-chip button:last-child").click()
            expect(self.chips).to_have_count(0)

    def test_marks(self):
        self.setup_chat()
        p=self.page
        self.upload(file("Opening.png",pic(),"image/png"))
        self.chips.first.dblclick()
        frame=p.locator("dialog canvas")
        expect(frame).to_be_visible()
        p.get_by_role("button",name="Blue",exact=True).click()
        r=frame.bounding_box()
        self.assertEqual((r["width"],r["height"]),(720,320))
        pop=p.locator("dialog.picture-view").bounding_box()
        self.assertLessEqual(pop["height"],450)
        self.assertLessEqual(pop["width"],748)
        p.mouse.move(r["x"]+50,r["y"]+200)
        p.mouse.down()
        p.mouse.move(r["x"]+360,r["y"]+200,steps=6)
        p.mouse.up()
        self.assertEqual(frame.evaluate("e=>e.getContext('2d').getImageData(150,200,1,1).data[2]"),239)
        self.capture("marked-image")
        p.locator('[title="Use image"]').click()
        self.action("send").click()
        expect(p.locator(".media-preview-grid img")).to_be_visible()
        p.locator("[data-yes]").click()
        expect(p.locator(".upload-history img")).to_be_visible()
        payload=next(d for path,d in self.posts if path.endswith("/runs"))
        self.assertTrue(payload["mediaApproval"]["confirmed"])
        self.assertEqual(payload["mediaFrames"][0]["dataUrl"],p.locator(".upload-history img").get_attribute("src"))
        p.locator(".upload-history img").click()
        expect(frame).to_be_visible()
        p.keyboard.press("Escape")
        self.capture("image-in-thread")
        bubble=p.locator(".user-bubble").last.bounding_box()
        image=p.locator(".upload-history img").bounding_box()
        self.assertLess(abs(bubble["x"]+bubble["width"]-image["x"]-image["width"]),14)

if __name__=="__main__":
    unittest.main()
