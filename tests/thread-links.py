"""Follow links in real chat rows with isolated, disposable project data."""
import runpy
from pathlib import Path
import unittest
from playwright.sync_api import expect

Thread=runpy.run_path(str(Path(__file__).with_name("thread-content.py")))["Thread"]

def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Links(name) for name in Links.__dict__ if name.startswith("test_"))

class Links(Thread):
    def link_to(self,key):
        return self.page.locator(f'[data-act="thread-navigate"][data-target="{key}"]').first

    def test_review_and_copied_links(self):
        p=self.page
        p.add_init_script("""localStorage.setItem('vc.appearance.v1',JSON.stringify({
            mode:'dark',steps:'default',font:'Inter',size:15,contrast:'default',reduced:false,seasonal:false,
            dark:{background:'#0B0C0E',foreground:'#EEF2F6',accent:'#84DBB5'},
            light:{background:'#F7F9FB',foreground:'#181B21',accent:'#2563AC'}}))""")
        art=dict(id="saved",kind="picture",projectId="one",threadId="recover",reviewCopy=True,
                 worktree="recovery",version=2,title="Recovery screen")
        url="/api/artifacts/saved/versions"
        def image(route):
            # Synthetic project image, served only after opening its board.
            route.fulfill(content_type="image/png",body=(Path(__file__).resolve().parents[1]/
                "docs/continuity/pre-100/thread.png").read_bytes())
        self.answer("## Recovery check\nThe draft survived the restart. Compare the [saved screenshot](vectocode://review/saved) "
                    "with the [draft request](vectocode://message/earlier).\n\n"
                    "You can also open [Changes](vectocode://changes) or the [weekly template](vectocode://template/weekly).",
                    [dict(id="earlier",content="Check the draft after restarting.",role="user",kind="chat")],
                    {"/api/artifacts":{"artifacts":[art]},url:{"versions":[art],"decisions":[]},
                     url+"/2/pages/1":{**art,"mime":"image/png"},url+"/2/media/1":image})
        expect(self.row.locator(".thread-destination")).to_have_count(4)
        self.capture("internal-links")
        self.link_to("message/earlier").press("Enter")
        expect(p.locator('[data-reply-source="earlier"]')).to_be_focused()
        self.row.locator('[data-act="message-more"]').click()
        p.locator('[data-act="message-link"]').click()
        self.assertEqual(p.evaluate("copied.at(-1)"),"vectocode://message/content")
        self.link_to("review/saved").click()
        expect(p.locator("#review-board")).to_be_visible()
        expect(p.locator("#review-board #rb-title")).to_contain_text("Recovery screen")
        p.wait_for_function("document.querySelector('.rb-canvas img')?.naturalWidth>0",timeout=15000)
        self.capture("linked-review")
        p.locator('[data-act="board-close"]').first.click()
        expect(self.prompt).to_have_value("Keep my draft.")
        p.locator('[data-act="rp-tab"][data-tab="outputs"]').click()
        p.locator('[data-act="open-art"][data-id="saved"]').click()
        p.locator('[data-act="copy-review-link"]').click()
        self.assertEqual(p.evaluate("copied.at(-1)"),"vectocode://review/saved")

    def test_owned_title_and_refused_targets(self):
        def art(key,name,**kw):
            return {**dict(id=key,title=name,threadId="recover",worktree="recovery",reviewCopy=True,
                           kind="text",projectId="one",content="Saved notes."),**kw}
        items=[art("safe","Design notes"),art("x","Same"),art("y","Same"),art("a","Other",threadId="shortcuts"),
               art("b","Another",worktree="main"),art("c","Missing",worktree=None),art("d","Web",previewUrl="https://example.invalid")]
        self.answer("[Show notes](vectocode://review/Design%20notes) "
                    + " ".join(f"[Unavailable](vectocode://review/{x})" for x in ["Same","a","b","c","d","missing"])
                    +" [Bad](vectocode://board-send) [Delete](vectocode://message-delete) [Skip](vectocode://review/%ZZ)"
                    +" [Run](vectocode://template/morning/start) `vectocode://work`",routes={
                        "/api/artifacts":{"artifacts":items},"/api/artifacts/safe/versions":{"versions":[],"decisions":[]}})
        expect(self.row.locator(".thread-destination")).to_have_count(7)
        for key in ["Same","a","b","c","d","missing"]:
            self.page.locator("#toasts").evaluate("el=>el.replaceChildren()")
            self.link_to("review/"+key).click()
            expect(self.page.locator("#toasts")).to_contain_text("isn’t available")
            expect(self.page.locator("#review-board")).to_have_count(0)
        self.link_to("review/Design%20notes").click()
        expect(self.page.locator("#review-board .rb-canvas")).to_contain_text("Saved notes.")
        self.assertFalse(any("example.invalid" in path for _,path,*_ in self.observed))

    def test_schedule_template_only_focuses(self):
        self.answer("Open the [weekly progress template](vectocode://template/weekly).",
                    routes={"/api/schedules":{"schedules":[]}})
        self.link_to("template/weekly").click()
        p=self.page
        expect(p.locator('[data-tpl="weekly"]')).to_be_focused()
        expect(p.locator('[data-tpl="weekly"]')).to_have_attribute("aria-pressed","false")
        self.assertFalse(any(path.startswith("/api/schedules") for path,_ in self.posts))
        p.keyboard.press("Escape")
        expect(self.prompt).to_have_value("Keep my draft.")

    def test_transcript_scope(self):
        self.answer("[Call](vectocode://transcript/saved) [Other](vectocode://transcript/unknown)",
                    [dict(id="recap",role="system",kind="voice_transcript",content="Saved call",meta={"sessionId":"saved"})],
                    {"/api/voice/sessions/saved/transcript":{"transcriptCard":{
                        "sessionId":"saved","turns":[{"role":"user","text":"Specific saved turn"}]}}})
        self.link_to("transcript/unknown").click()
        expect(self.page.locator("#toasts")).to_contain_text("isn’t available")
        self.assertFalse(any("sessions/unknown" in url for _,url in self.observed))
        self.link_to("transcript/saved").press("Enter")
        expect(self.page.get_by_test_id("voice-transcript-panel")).to_contain_text("Specific saved turn")

    def test_late_review_lookup_does_not_reopen(self):
        self.answer("[Board](vectocode://review/notes) [Changes](vectocode://changes)")
        pending=[]
        self.page.route("**/api/artifacts*",lambda route:pending.append(route))
        self.link_to("review/notes").click()
        self.wait_for_routes(pending,1)
        self.link_to("changes").click()
        pending.pop().fulfill(json={"artifacts":self.artifacts})
        self.page.wait_for_timeout(600)
        expect(self.page.locator("#review-board")).to_have_count(0)
        expect(self.page.locator(".rp-tab.on")).to_have_attribute("data-tab","changes")
        expect(self.prompt).to_have_value("Keep my draft.")

    def test_panels_and_user_link(self):
        panels=["context","changes","files","work","fleet","code-review","security","browser"]
        self.answer(" ".join(f"[Open](vectocode://{key})" for key in panels),
                    [dict(id="link",role="user",kind="chat",content="vectocode://settings/voice")])
        for key in panels:
            self.link_to(key).click()
            if key in ("code-review","security"):
                expect(self.page.locator("#project-checks h1")).to_have_text(
                    "Code Review" if key=="code-review" else "Security")
                self.page.locator(".ck-detail [data-view=chat]").click()
                expect(self.page.locator("#project-checks")).to_have_count(0)
            else:
                expected="work" if key=="fleet" else key
                expect(self.page.locator(".rp-tab.on")).to_have_attribute("data-tab",expected)
            expect(self.prompt).to_have_value("Keep my draft.")
        self.link_to("settings/voice").click()
        expect(self.page.get_by_role("region",name="Voice",exact=True)).to_be_visible()
        expect(self.page.get_by_text("Voice is unavailable")).to_be_visible()
        self.assertFalse(any("/checks" in path or "/runs" in path or "/schedules" in path for path,_ in self.posts))

if __name__=="__main__":
    unittest.main()
