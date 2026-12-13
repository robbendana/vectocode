"""Desktop layouts and explicit controls. The browser fixture never contacts a site or audio device."""
import os
from pathlib import Path
import runpy
import unittest
from playwright.sync_api import expect

Menu=runpy.run_path(str(Path(__file__).with_name("desktop-menu.py")))["Menu"]


def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Additions(name) for name in Additions.__dict__ if name.startswith("test_"))


class Additions(Menu):
    def setUp(self):
        super().setUp()
        self.page.set_default_timeout(18000)
        expect.set_options(timeout=18000)

    def lint_selection(self):
        self.page.mouse.move(1,1)
        self.page.wait_for_timeout(160)
        self.assertEqual([],self.page.evaluate(Path(__file__).with_name("selection-lint.js").read_text()))

    def test_selected_period_and_settings_have_one_indicator(self):
        p=self.page
        self.settings_fixture({"/api/voice/status":dict(config=dict(
            provider="openai_realtime",enabled=True,duplex=True,speaker="coral",speed=1,
            keychainConfigured={"openai_realtime": True}),state=dict(active=False))})
        for value in ("5h","week"):
            self.action("quota-win",f'[data-win="{value}"]').click()
            expect(p.locator('.quota-tab[aria-pressed=true]')).to_have_attribute("data-win",value)
            self.lint_selection()
        self.settings_open("general")
        self.lint_selection()
        for key,selector in [("vault",".vp-vault-tabs"),("voice",".sv-providers")]:
            self.action("sec-jump",f'[data-sec="{key}"]').click()
            expect(p.locator(selector)).to_be_visible()
            self.lint_selection()
        self.capture("voice-preferences")

    def test_tab_strip_snap_and_unsent_address(self):
        p=self.page
        p.add_init_script('window.__TAURI_INTERNALS__={invoke:async()=>null}')
        pages=[dict(id="a",title="Local app",url="http://localhost:3000")]
        status=dict(running=True,activeTab="a",tabs=pages,**{k:pages[0][k] for k in ("title","url")})
        def change(route):
            data=route.request.post_data_json
            self.assertEqual(status["activeTab"],data["activeTab"])
            if data["action"]=="new":pages.append(dict(id="b",title="",url="about:blank"))
            if data["action"]=="close":pages.pop()
            current=pages[-1] if data["action"]=="new" else pages[0]
            status.update(activeTab=current["id"],url=current["url"],title=current["title"])
            route.fulfill(json=status)
        self.start({"/api/browser/live/status":status,"/api/browser/live/tabs":change})
        self.prompt.fill("Keep this draft.")
        self.action("rp-tab",'[data-tab="browser"]').click()
        url=p.locator("#brw-url")
        expect(url).to_have_value("http://localhost:3000")
        url.fill("http://localhost:3100/draft")
        self.action("brw-new-tab").click()
        expect(p.locator(".brw-tab")).to_have_count(2)
        expect(url).to_have_value("")
        self.lint_selection()
        self.capture("tabs")
        self.action("brw-select-tab",'[data-tab-id="a"]').click()
        expect(url).to_have_value("http://localhost:3100/draft")
        self.action("brw-close-tab",'[data-tab-id="b"]').click()
        expect(p.locator(".brw-tab")).to_have_count(1)
        for w,h in [(960,620),(683,690),(480,360),(1440,900),(640,660),(1440,900)]:
            p.set_viewport_size({"width":w,"height":h})
            if w<=860 and not p.locator("body.m-rp").count():
                p.locator("#btn-rp").click()
            p.wait_for_timeout(260)
            expect(url).to_have_value("http://localhost:3100/draft")
            expect(self.prompt).to_have_value("Keep this draft.")
            for sel in ["#brw-url",".brw-options summary","[data-act=brw-new-tab]","#desktop-menu-button"]:
                r=p.locator(sel).bounding_box()
                self.assertTrue(r and r["x"]>=0 and r["x"]+r["width"]<=w+1 and r["y"]+r["height"]<=h, (sel,w,r))
            self.assertTrue(p.locator(".brw-bar").evaluate("e=>e.scrollWidth<=e.clientWidth+1"))
            self.capture("snap-"+str(w))

    def test_setup_consent_download_and_change(self):
        p=self.page
        p.add_init_script("window.__TAURI_INTERNALS__={invoke:async()=>null}")
        p.set_viewport_size(dict(width=480,height=360))
        packs={name:dict(installed=False,ready=False,downloadBytes=50000000,license="Local license")
               for name in ("kokoro","piper","kitten","whisper")}
        status=dict(config=dict(localVoiceSource="built_in",provider="local_whisper_piper",localTtsEngine="kokoro",speed=1),state=dict(active=False))
        def setup(route):
            if route.request.method=="POST":
                pack=route.request.post_data_json["pack"]
                packs[pack].update(ready=True,installed=True)
            route.fulfill(json=dict(packs,needsSetup=True))
        posts=self.fixture({"/api/threads":{"threads":[]},"/api/voice/status":status,
                            "/api/voice/config":status,"/api/voice/packs":setup})
        box=p.locator("#voice-welcome")
        expect(box).to_be_visible()
        expect(box.locator("input:checked")).to_have_value("kokoro")
        box.locator('[value="kitten"]').check()
        expect(box).to_contain_text("KB")
        expect(box).to_contain_text("10 Mbps")
        self.assertEqual([],posts)
        expect(box.locator("footer")).to_be_in_viewport(ratio=1)
        expect(box.locator("#setup-transfer")).to_be_in_viewport(ratio=1)
        self.capture("voice-choice")
        box.locator("button.btn-cta").click()
        expect(box).to_have_count(0)
        self.assertEqual([d["pack"] for path,d in posts if path.endswith("/packs")],["kitten","whisper"])
        self.assertEqual("kitten",posts[-1][1]["localTtsEngine"])

    def test_review_and_scan_scope(self):
        def scan(route):
            if route.request.method=="GET":return route.fulfill(json={"reports":[]})
            self.assertEqual(route.request.post_data_json,dict(kind="security",worktree="recovery",threadId="recover"))
            route.fulfill(json=dict(reports=[dict(at=1780000000000,checked=2,lines=80,total=1,skipped=1,
                findings=[dict(path="ui/src/data.ts",line=8,level="Review",title="All-interface binding",
                fix="Check intended exposure.",staged=False)])]))
        changes=self.diff("recovery")
        changes["files"][0]["hunks"]=[dict(id="first",header="@@ -7 +7,2 @@",
            patch="@@ -7 +7,2 @@\n unchanged\n+const host = '0.0.0.0:8080';\n",staged=False)]
        self.start({"/api/projects/one/checks":scan,"/api/projects/one/diff":changes})
        self.action("project-checks",'[data-check="review"]').first.click()
        expect(self.page.locator("#project-checks")).to_contain_text("Pull requests")
        self.page.locator('#project-checks [data-check=security]').click()
        self.action("scan-changes").click()
        expect(self.action("check-file")).to_contain_text("line 8")
        self.capture("security")
        self.action("check-file").click()
        expect(self.page.locator('.dl.add[data-gutter="8"]')).to_be_focused()

    def test_review_workspace(self):
        self.review_workspace()

    def test_review_glacier_dark(self):
        self.review_workspace("dark")

    def test_review_glacier_light(self):
        self.review_workspace("light")

    def review_workspace(self, theme=None):
        p=self.page
        if theme:
            p.add_init_script("""localStorage.setItem('vc.appearance.v1',JSON.stringify({
              mode:'MODE', dark:{background:'#0B0C0E',foreground:'#EEF2F6',accent:'#539CFD'},
              light:{background:'#F7F9FB',foreground:'#181B21',accent:'#539CFD'},
              font:'Inter',size:14,contrast:'default',steps:'default',reduced:true,seasonal:false
            }))""".replace("MODE",theme))

        def capture(name):
            self.capture(f"{theme}-{name}" if theme else name)

        p.add_init_script("window.__TAURI_INTERNALS__={invoke:async()=>null}")
        p.set_viewport_size(dict(width=1440,height=900))
        pr=dict(number=21,title="Keep drafts when a call reconnects",author="Riley",updated="2026-12-10T13:25:00Z",branch="fix/drafts",base="main",draft=False,head="a"*40,baseSha="b"*40,requested=False,team=False)
        def inbox(route):
            if "number=" in route.request.url:
                return route.fulfill(json=dict(pull=pr,body="Restore the last saved draft when the connection returns.",total=1,
                  files=[dict(path="ui/src/drafts.ts",added=2,removed=1,patch="@@ -1 +1,2 @@\n+restoreDraft();")],
                  notes=[dict(author="Sam",body="Please check empty drafts too.",path="")],checks=[dict(name="Desktop",state="success")]))
            route.fulfill(json=dict(connected=True,repo="sample/desktop",login="Riley",pulls=[pr,dict(pr,title="Recover queued edits after a restart",author="Sam",number=23,requested=True)]))
        report=dict(id="rep",at=1797000000000,checked=12,lines=188,total=1,skipped=2,area="tree",seal="test",
           origin=dict(threadId="recover",model="gpt-5",gear="Quick"),findings=[dict(path="src/preview.ts",line=26,level="High",title="Preview available outside this computer",
             fix="Limit the preview to this computer unless the team needs to share it.",staged=False)])
        fixes=[]
        def fix(route):
            fixes.append(route.request.post_data_json)
            route.fulfill(status=202,json=dict(run=dict(threadId="recover",id="fix",status="completed")))
        def history(route):
            if route.request.method=="POST":
                data=route.request.post_data_json
                self.assertEqual("recover",data["threadId"])
                self.assertEqual("tree",data["area"])
            review=dict(report,id="review",area="changes",findings=[dict(report["findings"][0],
                        level="Review",title="A test is disabled",fix="Restore this test before merging.",path="tests/recovery.py")])
            route.fulfill(json=dict(reports=[report] if "review" not in route.request.url else [review]))
        self.start({"/api/projects/one/github/reviews":inbox,"/api/projects/one/checks":history,
                    "/api/projects/one/checks/fix":fix,
                    "/api/projects/one/rules":{"rules":[]},
                    "/api/project-checks/repositories":{"repositories":[]},
                    "/api/project-checks/guard":dict(enabled=False,desktop=True,preview=["allow","ask","block"],log=[]),
                    "/api/providers/detect-local":{"endpoints":[dict(reachable=True,models=["small"])]}})
        self.prompt.fill("Keep this draft.")
        self.action("project-checks",'[data-check="review"]').first.click()
        self.action("check-pull",'[data-n="21"]').first.click()
        expect(p.locator("#ck-body")).to_contain_text("last saved draft")
        expect(self.action("check-pull",'[data-n="21"]')).to_have_count(1)
        expect(p.locator("#project-checks [data-view=chat]:visible")).to_have_count(1)
        # Already grouped requests must not count again in the remainder.
        expect(p.locator(".ck-group summary").filter(has_text="Other open requests")).to_have_text("Other open requests 0")
        self.lint_selection()
        capture("review-inbox")
        self.action("check-section",'[data-key="Comments"]').click()
        expect(p.locator("#ck-body")).to_contain_text("empty drafts")
        self.action("check-section",'[data-key="Files"]').click()
        expect(p.locator("#ck-body")).to_contain_text("drafts.ts")
        self.action("check-section",'[data-key="Checks"]').click()
        expect(p.locator("#ck-body")).to_contain_text("success")
        self.action("check-options").click()
        expect(p.locator('.ck-line[aria-pressed=true] svg').first).to_be_visible()
        self.lint_selection()
        capture("view-options")
        self.action("check-tab",'[data-key="History"]').click()
        self.action("check-report").first.click()
        expect(self.action("check-fix")).to_be_visible()
        capture("review-finding")
        self.action("check-new").click()
        self.action("check-models").click()
        expect(p.locator("select[name=reviewer]")).to_contain_text("small")
        capture("review-setup")
        p.locator('#project-checks [data-check=security]').click()
        capture("security-setup")
        p.locator("#ck-form button[type=submit]").click()
        expect(self.action("check-fix")).to_be_visible()
        capture("security-report")
        self.action("check-tab",'[data-key="Findings"]').click()
        self.action("check-report").first.click()
        self.lint_selection()
        capture("security-findings")
        for w,h in [(960,620),(683,690),(480,360),(1440,900)]:
            p.set_viewport_size(dict(width=w,height=h))
            p.wait_for_timeout(220)
            expect(self.action("check-fix")).to_be_visible()
            self.assertTrue(p.locator("#project-checks").evaluate("e=>e.scrollWidth<=e.clientWidth+1"))
            expect(self.action("check-fix")).to_be_in_viewport(ratio=.99)
            if w==480:capture("security-tile")
        for kind,report_id in [("security","rep"),("review","review")]:
            if kind=="review":
                self.action("project-checks",'[data-check="review"]').first.click()
                self.action("check-tab",'[data-key="History"]').click()
                self.action("check-report").first.click()
            with p.expect_response("**/checks/fix"):
                self.action("check-fix").click()
            expect(p.locator("#project-checks")).to_have_count(0)
            self.assertEqual(dict(threadId="recover",index=0,report=report_id,kind=kind,worktree="recovery"),fixes[-1])
            expect(self.prompt).to_have_value("Keep this draft.")
        self.assertEqual(2,len(fixes))

    def test_new_chat_short_tiles(self):
        p=self.page
        p.add_init_script("window.__TAURI_INTERNALS__={invoke:async()=>null}")
        self.fixture({"/api/threads":{"threads":[]}})
        expect(p.locator(".center-void")).to_be_visible()
        for width,height in [(735,426),(480,360),(699,426),(700,360),(860,426),(861,540),(960,540),(1440,900),(735,426)]:
            p.set_viewport_size(dict(width=width,height=height))
            p.wait_for_timeout(300)
            for sel in ["#prompt","#send-btn","#desktop-menu-button" if p.locator("#desktop-menu-button").count() else "#btn-rp"]:
                rect=p.locator(sel).bounding_box()
                self.assertTrue(rect and rect["y"]>=0 and rect["y"]+rect["height"]<=height and
                                rect["x"]>=0 and rect["x"]+rect["width"]<=width,(sel,width,height,rect))
            if width<=860:
                self.assert_compact_bounds()
                self.assertTrue(p.evaluate("""()=>{
                    const box=s=>document.querySelector(s).getBoundingClientRect()
                    const menu=box('#desktop-menu-button'),panel=box('#btn-rp')
                    const actions=[...document.querySelectorAll('.quick-pill')].map(b=>b.getBoundingClientRect())
                    return menu.left>=panel.right && menu.left-panel.right<=10 &&
                       Math.abs((menu.top+menu.bottom)-(panel.top+panel.bottom))<2 &&
                       actions.every(a=>a.bottom<=innerHeight && a.top===actions[0].top)
                }"""),width)
            if width in [480,735,960,1440]:
                self.capture("home-"+str(width))
            if width==735:
                self.prompt.fill("Keep this draft.")
            else:
                expect(self.prompt).to_have_value("Keep this draft.")

    def test_sidebar_keeps_threads_and_tools_separate(self):
        p=self.page
        rows=[dict(id=f"row{i}",title=f"{i} · "+("A very long conversation title "*5),
                   projectId="one",worktree="main",gear="Quick",shieldMode="Balanced",pinned=i<2)
              for i in range(60)]
        self.fixture({},threads=rows)
        rail=p.locator("#sidebar")
        expect(rail.locator(".sb-item")).to_have_count(60)
        for h in [900,620,360,900]:
            p.set_viewport_size({"width":1220,"height":h})
            p.wait_for_timeout(240)
            target=rail.locator(".sb-item").last
            target.scroll_into_view_if_needed()
            self.assertTrue(rail.evaluate("""e=>{
                const rows=[...e.querySelectorAll(".sb-item")].map(r=>r.getBoundingClientRect());
                const last=rows.at(-1);
                return rows.every((r,i)=>!i||r.top>=rows[i-1].bottom-1)
                    && last.bottom<=e.querySelector(".sb-nav-fold").getBoundingClientRect().top
                    && last.bottom<=innerHeight+1 && last.top>=0
                    && e.scrollWidth<=e.clientWidth+1;
            }"""),h)
            for sel in (".sb-checks button:last-child",".sb-utilities button:last-child",".set-btn"):
                btn=rail.locator(sel)
                btn.scroll_into_view_if_needed()
                expect(btn).to_be_in_viewport(ratio=0.98)
        self.choose("row55")
        self.action("toggle-sb-nav").click()
        expect(rail.locator(".sb-nav")).to_be_hidden()
        self.action("toggle-sb-nav").click()
        expect(rail.locator('[data-thread-item="row55"]')).to_be_in_viewport(ratio=0.98)

    def test_short_sidebar_footer(self):
        p=self.page
        self.start()
        self.prompt.fill("Keep this draft.")
        for w,h in [(960,620),(1220,360),(1440,900),(960,620)]:
            p.set_viewport_size(dict(width=w,height=h))
            p.wait_for_timeout(250)
            for edge in ("top","bottom"):
                self.assertTrue(p.evaluate("""edge=>{
                    const el=s=>document.querySelector(s)
                    const box=s=>el(s).getBoundingClientRect()
                    const sc=el(".sb-contents")
                    sc.scrollTop=edge==="top"?0:sc.scrollHeight
                    const foot=box(".sb-foot"), settings=box(".sb-foot .set-btn")
                    const voice=box("#btn-voice"), lang=box(".lang-btn")
                    const within=b=>b.top>=foot.top && b.bottom<=foot.bottom && b.right<=foot.right
                    return foot.bottom<=innerHeight && within(voice) && within(lang) &&
                         settings.right<=voice.left && voice.right<=lang.left &&
                         (innerHeight>740 || (box(".sb-contents").bottom<=foot.top &&
                         box(".sb-contents").top>=box(".winbar").bottom))
                }""",edge),(w,h,edge))
                if (w,h)==(960,620) and p.locator(".lang-btn .on").inner_text()=="EN":
                    self.capture("sidebar-"+edge)
            p.locator(".lang-btn").click()
            expect(self.prompt).to_have_value("Keep this draft.")

    def test_archive_in_settings(self):
        p=self.page
        self.demo()
        t=self.action("thread-menu",'[data-id="thr_d3"]')
        self.action("open-thread",'[data-id="thr_d3"]').hover()
        t.click()
        self.action("ctx-archive").click()
        expect(t).to_have_count(0)
        self.action("nav",'[data-view="settings"]').click()
        p.locator(".saved-chats summary").click()
        field=p.locator("#archive-filter")
        field.fill("unrelated")
        expect(self.action("restore-chat")).to_be_hidden()
        field.fill("Rewrite")
        self.action("restore-chat").click()
        expect(p.locator("#th-title")).to_contain_text("Rewrite")
        expect(t).to_have_count(1)
        self.action("open-thread",'[data-id="thr_d3"]').hover()
        t.click()
        self.action("ctx-delete").click()
        p.locator("[data-yes]").click()
        expect(t).to_have_count(0)

    def test_actions_and_speech_queue(self):
        p=self.page
        status=dict(config=dict(localVoiceSource="built_in",provider="local_whisper_piper",localTtsEngine="kokoro",speed=1),state=dict(active=False))
        p.add_init_script("""window.scheduled=[];window.stopped=0;
            window.AudioContext=class {
              constructor(){this.currentTime=0;this.destination={}}
              resume(){} async close(){} async decodeAudioData(){return {duration:10}}
              createBufferSource(){return {playbackRate:{}, connect(){},disconnect(){},stop(){stopped++},start(t){scheduled.push(t)}}}
            }""")
        reads=[]
        def say(route):
            reads.append(route.request.post_data_json["text"])
            route.fulfill(json={"wavBase64":"AAAA"})
        self.start({"/api/voice/status":status,"/api/voice/synthesize":say})
        m=p.locator('[data-message="m2"]')
        m.locator('[data-act=message-react]').click()
        p.locator("#emoji-search").fill("thumb")
        expect(p.locator(".emoji-grid button").first).to_be_visible()
        self.capture("reactions")
        p.keyboard.press("Escape")
        expect(p.locator(".message-popup")).to_have_count(0)
        expect(m.locator('[data-act=message-react]')).to_be_focused()
        m.locator('[data-act=message-more]').click()
        self.action("message-delete").click()
        p.locator("[data-no]").click()
        m.locator('[data-act=message-read]').click()
        p.wait_for_function("scheduled.length===2")
        a,b=p.evaluate("scheduled")
        self.assertEqual(10,b-a)
        m.locator('[data-act=message-read]').click()
        self.assertEqual(2,p.evaluate("stopped"))
        self.assertEqual(2,len(reads))


if __name__=="__main__":
    unittest.main()
