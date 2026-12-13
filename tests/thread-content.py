"""Mixed answers in the real thread with a private clipboard and local-only fixtures."""
import os
import runpy
import subprocess
from urllib.parse import parse_qs, urlsplit
import unittest
from pathlib import Path
from playwright.sync_api import expect

Menu=runpy.run_path(str(Path(__file__).with_name("desktop-menu.py")))["Menu"]

def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Thread(name) for name in Thread.__dict__ if name.startswith("test_"))

class Thread(Menu):
    def answer(self, text, extras=None, routes=None):
        expect.set_options(timeout=15000)
        p=self.page
        p.set_viewport_size({"width":1440,"height":900})
        p.add_init_script("""window.copied=[];Object.defineProperty(navigator,'clipboard',{value:{
             writeText:async text=>window.copied.push(text)}})""")
        self.start({"/api/threads/recover/messages":{"messages":[
            dict(id="content",content=text,role="assistant",kind="chat"),*(extras or [])]},**(routes or {})})
        self.prompt.fill("Keep my draft.")
        self.row=p.locator('[data-message="content"]')
        expect(self.row).to_be_visible()

    def test_reading_and_copy_layout(self):
        self.answer("# Release notes\nThe draft is safe. Here’s a message you can send.\n\n```text\nThanks for the update. I’ll review the changes today.\n```\n\n"
                    "| Check | Result |\n|---|---|\n| Draft recovery | Passed |\n| Audio | Listening check needed |\n\n"
                    "```js\nconst draft = await restoreDraft();\nshowMessage(draft.title);\n```\n\n"
                    "```html\n<h2>Draft recovered</h2>\n<p>You can continue where you left off.</p>\n```",
                    [dict(id="question",role="user",kind="chat",content="Check https://example.invalid/guide.")])
        self.row.scroll_into_view_if_needed()
        self.capture("thread")
        expect(self.page.locator(".user-bubble a")).to_have_attribute("href","https://example.invalid/guide")
        self.row.locator('[data-act="thread-preview"]').click()
        expect(self.row.frame_locator("iframe").locator("h2")).to_have_text("Draft recovered")
        self.capture("thread-html")
        before=sum(1 for method,path,*_ in self.observed if path.endswith("/messages"))
        self.page.wait_for_timeout(3700)
        self.assertGreater(sum(1 for method,path,*_ in self.observed if path.endswith("/messages")),before)
        expect(self.row.frame_locator("iframe").locator("h2")).to_have_text("Draft recovered")

    def test_copy_preview_and_table(self):
        p=self.page
        value="Thanks for the update.\n\nI’ll review the changes today."
        html='<h1>Ready</h1><img src="https://invalid.test/x"><script>window.bad=true</script>'
        code="  const ready = a < b && b > 0;\n  return ready;"
        text=("# Release notes\nThe update is ready. Here’s a message you can send.\n\n```text\n"+value+
              "\n```\n\n| Check | Result |\n|---|---|\n| Drafts | Safe |\n| Audio | To verify |\n\n"+
              "```js title=example\n"+code+"\n```\n\n```html\n"+html+"\n```")
        requests=[]
        p.on("request",lambda r:requests.append(r.url))
        self.answer(text)
        self.row.scroll_into_view_if_needed()
        self.capture("thread-safety")
        for i,expected in enumerate([value,"Check\tResult\nDrafts\tSafe\nAudio\tTo verify",code,html]):
            b=self.row.locator('[data-act="thread-copy"]').nth(i)
            b.focus()
            b.press("Enter")
            p.wait_for_function("n=>window.copied.length===n",arg=i+1)
            self.assertEqual(p.evaluate("copied.at(-1)"),expected)
        toggle=self.row.locator('[data-act="thread-preview"]')
        toggle.click()
        f=self.row.frame_locator('iframe')
        expect(f.locator("h1")).to_have_text("Ready")
        expect(f.locator("img,script")).to_have_count(0)
        self.assertFalse(any("invalid.test" in x for x in requests))
        expect(self.row.locator("iframe")).to_have_attribute("sandbox","")
        toggle.click()
        expect(self.row.locator("iframe")).to_have_count(0)
        expect(self.prompt).to_have_value("Keep my draft.")
        self.row.locator('[data-act="message-copy"]').click()
        self.assertEqual(p.evaluate("copied.at(-1)"),text)

    def test_files_media_and_links(self):
        requests=[]
        self.page.on("request",lambda r:requests.append(r.url))
        # Generated locally. No site, microphone or physical sound output needed.
        def sample(spec, args):
            return subprocess.check_output(["ffmpeg","-v","error","-f","lavfi","-i",spec,*args,"pipe:1"])
        files={
            "notes/demo.wav":("audio/wav",sample("anullsrc=r=16000:cl=mono",["-t","1","-f","wav"])),
            "clip.webm":("video/webm",sample("color=c=navy:s=160x90:d=1",["-c:v","libvpx","-f","webm"])),
            "shots/pic.png":("image/png",sample("color=c=gray:s=160x90",["-frames:v","1","-c:v","png","-f","image2pipe"]))}
        def stream(route):
            params=parse_qs(urlsplit(route.request.url).query)
            mime,body=files[params["path"][0]]
            route.fulfill(body=body,content_type=mime)
        self.answer("See [guide](https://example.invalid/t_(a)?a=1&b=2) or https://example.invalid/help.\n\n"
                    "[Audio](notes/demo.wav) [Movie](clip.webm) ![Screen](shots/pic.png) `src/ui.ts`\n\n"
                    "![Web](https://example.invalid/p.png) [bad](javascript:alert(1)) [out](../outside.txt) [root](%2Foutside.txt)",
                    routes={"/api/media/stream":stream,"/api/projects/one/file-content":{"content":"File opened here"}})
        expect(self.row.locator("a")).to_have_count(3)
        expect(self.row.locator("a").first).to_have_attribute("href","https://example.invalid/t_(a)?a=1&b=2")
        expect(self.row.locator("a").nth(1)).to_have_attribute("href","https://example.invalid/help")
        expect(self.row.locator(".thread-file")).to_have_count(4)
        self.assertFalse(any("example.invalid" in x or "media/stream" in x for x in requests))
        for i,tag in enumerate(["audio","video","img"]):
            b=self.row.locator(".thread-file").nth(i)
            b.click()
            media=self.row.locator(tag)
            expect(media).to_have_count(1)
            self.assertIn("project_id=one&worktree=recovery",media.get_attribute("src"))
            if i<2:
                self.assertTrue(media.evaluate("e=>e.controls && !e.autoplay"))
            self.page.wait_for_function("""tag => {
              const m=document.querySelector('[data-message="content"] '+tag);
              return m && (tag==='img'?m.naturalWidth===160:m.readyState>=1);
            }""",arg=tag,timeout=15000)
            if tag=="audio":
                media.evaluate("m=>m.dataset.kept='yes'")
                self.page.wait_for_timeout(1900)
                expect(media).to_have_attribute("data-kept","yes")
            b.click()
            expect(media).to_have_count(0)
        self.row.locator(".thread-file").last.click()
        expect(self.row.locator(".thread-result pre")).to_have_text("File opened here")
        self.row.get_by_role("button",name="Open in Files").click()
        expect(self.page.locator("#rp-body")).to_contain_text("File opened here")
        expect(self.prompt).to_have_value("Keep my draft.")

    def test_fallbacks_and_keyboard(self):
        self.answer("### Notes\n3. Continue here\n4. Final check\n\n"
                    "~~~text\nPreserve **these** literal marks.\n~~~\n\n"
                    "![Unavailable](shots/missing.png)\n\n"
                    "<b>Plain markup</b> [unsupported](file:///example.txt) [bad](data:text/plain,example)")
        p=self.page
        expect(self.row.locator(".md-h3")).to_have_text("Notes")
        expect(self.row.locator("ol")).to_have_attribute("start","3")
        expect(self.row.locator("a,b")).to_have_count(0)
        expect(self.row).to_contain_text("<b>Plain markup</b>")
        expect(self.row.locator(".thread-file")).to_have_count(1)
        self.row.locator(".thread-file").press("Enter")
        expect(self.row.locator(".thread-media")).to_contain_text("Preview unavailable")
        self.row.locator(".thread-file").press("Enter")
        expect(self.row.locator(".thread-media")).to_have_count(0)
        p.evaluate("()=>{navigator.clipboard.writeText=async()=>{throw new Error('denied')}}")
        self.row.locator('[data-act="thread-copy"]').press("Enter")
        expect(p.locator("#toasts")).to_contain_text("Clipboard unavailable")
        expect(self.row.locator("code")).to_have_text("Preserve **these** literal marks.")
        expect(self.prompt).to_have_value("Keep my draft.")

    def test_table_escaping_and_copy_while_folded(self):
        lines=[f"| Line {i} | {i} |" for i in range(16)]
        self.answer("| Name | Value |\n|---|---|\n| A\\|B | 12 |\n"+"\n".join(lines))
        box=self.row.locator(".thread-block")
        expect(box.locator("table")).not_to_be_visible()
        box.locator("button").press("Enter")
        self.assertEqual(self.page.evaluate("copied[0]").splitlines(),
                         ["Name\tValue","A|B\t12",*[f"Line {i}\t{i}" for i in range(16)]])
        box.locator("summary").press("Enter")
        expect(box.locator("table")).to_be_visible()
        self.assertEqual(box.locator("tr").count(),18)

    def test_nested_steps_with_pasteable_content(self):
        self.answer("1. Send the note.\n   - Keep the greeting.\n   - Copy the box below.\n\n"
                    "   ```text\n   Dear team,\n     Thanks for your help.\n   ```\n"
                    "2. Check the table.\n   | Name | Example |\n   | --- | --- |\n   | Pipe | `a|b` |")
        expect(self.row.locator("ol > li")).to_have_count(2)
        expect(self.row.locator("ol ul li")).to_have_count(2)
        expect(self.row.locator("ol table td").last).to_have_text("a|b")
        self.row.get_by_role("button",name="Copy text",exact=True).press("Enter")
        self.assertEqual(self.page.evaluate("copied[0]"),"Dear team,\n  Thanks for your help.")

    @unittest.skipUnless(os.getenv("VECTOCODE_ISOLATED_CLIPBOARD")=="1",
                         "Only run in a disposable display with a private clipboard")
    def test_copy_and_paste(self):
        original="Dear team,\n  Thank you — gracias."
        js="const ready = true;\n  send('OK');"
        table="Name\tScore\nTeam\t-5"
        response=f"Use this.\n\n```text\n{original}\n```\n\n```js\n{js}\n```\n\n| Name | Score |\n| --- | --- |\n| Team | -5 |"
        self.start({"/api/threads/recover/messages":{"messages":[dict(id="content",content=response,role="assistant",kind="chat")]}})
        self.page.bring_to_front()
        for label,expected in [('Copy text',original),('Copy code',js),('Copy table',table)]:
            self.prompt.fill('')
            self.page.get_by_role('button',name=label,exact=True).click()
            expect(self.page.locator("#toasts")).to_contain_text("Copied")
            self.page.locator("#toasts").evaluate("node=>node.replaceChildren()")
            self.prompt.press("Control+v")
            expect(self.prompt).to_have_value(expected,timeout=8000)

    def test_overflow_and_folding(self):
        p=self.page
        code="a"*500+("\nlong line"*40)
        self.answer("# Summary\n- [x] Complete\n- [ ] Next\n> Important\n\n````shell\n"+code+
            "\n```\n````\n\n| Name | Value | Result |\n|---|---|---|\n| Price | =A1 | -42 |\n\n"+
            "https://example.invalid/"+"a"*380+"\n\n``` text extra\nOpen fence",
            [dict(id="log",kind="shell",role="worker",content=code)])
        expect(self.row.locator("input:checked")).to_have_count(1)
        expect(self.row.locator("blockquote")).to_have_count(1)
        expect(p.locator(".thread-log pre")).not_to_be_visible()
        expect(self.row.locator("pre").first).not_to_be_visible()
        self.row.locator("summary").first.click()
        expect(self.row.locator("pre").first).to_be_visible()
        self.row.locator('[data-act="thread-copy"]').nth(1).click()
        self.assertEqual(p.evaluate("copied[0]"),"Name\tValue\tResult\nPrice\t'=A1\t-42")
        for w,h in [(960,620),(480,360),(683,690),(1440,900)]:
            p.set_viewport_size({"width":w,"height":h})
            p.wait_for_timeout(250)
            self.assertTrue(p.locator("#thread-col").evaluate("e=>e.scrollWidth<=e.clientWidth+1"),w)
            self.assertTrue(self.row.locator(".thread-block").evaluate_all(
                "els=>els.every(e=>e.scrollWidth<=e.clientWidth+1)"),w)
        expect(self.prompt).to_have_value("Keep my draft.")

if __name__=="__main__":
    unittest.main()
