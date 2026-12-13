"""Keep uncluttered reading, exact text and inspectable activity together."""
import runpy
from pathlib import Path
import unittest
from playwright.sync_api import expect

Thread=runpy.run_path(str(Path(__file__).with_name("thread-content.py")))["Thread"]

def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Reading(name) for name in Reading.__dict__ if name.startswith("test_"))

class Reading(Thread):
    def appearance(self, mode="dark", steps="default"):
        self.page.add_init_script("""localStorage.setItem('vc.appearance.v1',JSON.stringify({
            mode:'%s',steps:'%s',font:'Inter',size:15,contrast:'default',reduced:false,seasonal:false,
            dark:{background:'#0B0C0E',foreground:'#EEF2F6',accent:'#84DBB5'},
            light:{background:'#F7F9FB',foreground:'#181B21',accent:'#2563AC'}}))"""%(mode,steps))

    def no_overflow(self):
        self.assertTrue(self.row.evaluate("""el=>el.scrollWidth<=el.clientWidth+1 &&
            document.documentElement.scrollWidth<=innerWidth"""))
        expect(self.prompt).to_have_value("Keep my draft.")

    def test_split_reading(self):
        p=self.page
        self.appearance()
        self.compact_fixture()
        draft=self.prompt.input_value()
        def controls():
            return p.evaluate("""()=>[...document.querySelectorAll(
              '#gear-btn,#model-btn,#send-btn,#mic-btn,#shield-btn,#ctx-ring,#brw-url,.thread-head'
            )].map(e=>[e.id,e.offsetWidth,e.offsetHeight,getComputedStyle(e).fontSize])""")
        initial=controls()
        self.settings_open("appearance")
        p.locator('[data-vap-field="readingSize"]').select_option("32")
        p.locator('[data-vap-action="apply"]').click()
        self.action("settings-close").click()
        expect(p.locator(".lead-text").first).to_have_css("font-size","32px")
        self.assertEqual(controls(),initial)
        self.assert_compact_bounds()
        self.drag_separator("#rp-resizer",450)
        self.assertEqual([479,410,1031],self.split_widths())
        self.assert_compact_bounds()
        self.action("toggle-rp-expand").click()
        expect(p.locator("#brw-url")).to_be_visible()
        p.keyboard.press("Escape")
        self.assert_compact_bounds()
        expect(self.prompt).to_have_value(draft)
        expect(p.locator(".lead-text").first).to_have_css("font-size","32px")

    def test_large_reading(self):
        p=self.page
        self.answer("## Your draft is safe\nYou can keep writing where you left off. "
                    "Open [Review](vectocode://review) when you’re ready to compare the two versions.\n\n"
                    "```text\nI’ll send the next draft on Friday.\n```\n\n"
                    "| Scene | Status |\n| --- | --- |\n| Opening | Ready |\n\n"
                    "```js\nconst name = 'Opening';\n```",
                    [dict(id="question",role="user",kind="chat",content="Can I keep going?")])
        self.settings_open("appearance")
        field=p.locator('[data-vap-field="readingSize"]')
        expect(field).to_have_value("auto")
        p.locator('[data-vap-field="size"]').select_option("19")
        field.select_option("32")
        expect(p.locator(".vap-thread p")).to_have_css("font-size","32px")
        field.scroll_into_view_if_needed()
        self.capture("reading-settings")
        p.locator('[data-vap-action="apply"]').click()
        self.action("settings-close").click()
        for selector in [".md-p",".md-table","pre code",".thread-file",".user-bubble"]:
            expect(p.locator("#thread-col "+selector).first).to_have_css("font-size","32px")
        expect(p.locator(".sb-link").first).not_to_have_css("font-size","32px")
        for w,h in [(960,620),(683,690),(480,360),(1440,900),(480,360)]:
            p.set_viewport_size(dict(width=w,height=h))
            self.row.locator(".md-p").scroll_into_view_if_needed()
            self.no_overflow()
            expect(self.prompt).to_be_in_viewport()
            expect(p.locator('[data-act="thread-copy"]').first).to_be_visible()
            if w<=683:
                self.assert_compact_bounds()
            expect(p.locator("#send-btn")).to_be_in_viewport()
            self.assertTrue(p.evaluate("""()=>{
                const rect=s=>document.querySelector(s).getBoundingClientRect()
                return rect('.thread-head').bottom<=rect('.thread-scroll').top+1 &&
                  rect('.thread-scroll').bottom<=rect('.composer-box').top+1 &&
                  rect('.thread-scroll').height>45 && rect('.composer-box').bottom<=innerHeight
            }"""))
            if w==683:
                self.capture("large-reading")
        self.row.locator('[data-act="thread-copy"]').first.click()
        self.assertEqual(p.evaluate("copied.at(-1)"),"I’ll send the next draft on Friday.")
        p.set_viewport_size(dict(width=1440,height=900))
        self.settings_open("appearance")
        expect(field).to_have_value("32")
        field.select_option("auto")
        p.locator('[data-vap-action="apply"]').click()
        self.action("settings-close").click()
        expect(self.row.locator(".md-p")).to_have_css("font-size","20px")
        self.no_overflow()

    def test_letter(self):
        text=("Hi Ana,\n\nThe studio is ready for Friday. Come by at four and bring the sketches you like best. "
              "We’ll put them up on the wall and choose the opening scene together.\n\n"
              "Studio 4\n18 River Street\nNorth entrance\n\nSee you there,\nLucía")
        self.answer(text)
        paragraphs=self.row.locator(".md-p")
        expect(paragraphs).to_have_count(4)
        self.assertEqual(paragraphs.nth(2).inner_text(),"Studio 4\n18 River Street\nNorth entrance")
        expect(self.row.locator("details,.thread-passage")).to_have_count(0)
        self.capture("reading")
        self.row.locator('[data-act="message-copy"]').click()
        self.assertEqual(self.page.evaluate("copied.at(-1)"),text)
        for w,h in [(683,690),(480,360),(1440,900)]:
            self.page.set_viewport_size(dict(width=w,height=h))
            self.no_overflow()
            self.assertEqual(paragraphs.last.inner_text(),"See you there,\nLucía")

    def test_prose(self):
        self.appearance("light")
        wall=("The project is ready for its first audience. ¿Qué parte te gustaría compartir primero? "*12).strip()
        script="最初の場面は静かな海から始まる。"*14
        text=wall+"\n\n"+script+"\n\nمرحبا بكم\n\n1. First draft\n2. Final review\n\n> A quiet opening."
        self.answer(text)
        para=self.row.locator(".md-p")
        self.assertEqual(para.first.text_content(),wall)
        self.assertGreater(para.first.locator(".thread-passage").count(),1)
        self.assertEqual(para.nth(1).inner_text(),script)
        expect(para.nth(2)).to_have_css("direction","rtl")
        expect(self.row.locator("ol li")).to_have_count(2)
        expect(self.row.locator("blockquote")).to_contain_text("A quiet opening.")
        self.page.set_viewport_size(dict(width=480,height=360))
        self.no_overflow()
        self.row.locator('[data-act="message-copy"]').click()
        self.assertEqual(self.page.evaluate("copied.at(-1)"),text)

    def test_links_and_values(self):
        self.appearance()
        token="12"*18
        url="https://example.invalid/"+"segment/"*18+"start"
        self.answer("## First look\nCompare the [storyboard](vectocode://review) with the [outline](docs/outline.md) "
                    "and the [reference](https://example.invalid).\n\nThe original address is "+url+
                    "\n\nThe export number is "+token+". Keep this for later.")
        links=self.row.get_by_role("link")
        expect(links).to_have_count(3)
        for link in links.all():
            expect(link).to_have_css("color","rgb(132, 219, 181)")
            expect(link).to_have_css("text-decoration-line","underline")
            expect(link).to_have_css("border-top-width","0px")
            expect(link).to_have_css("background-color","rgba(0, 0, 0, 0)")
        values=self.row.locator(".thread-value")
        expect(values).to_have_count(2)
        self.capture("reading-links")
        self.page.set_viewport_size(dict(width=480,height=360))
        for value,raw in zip(values.all(),[url,token]):
            expect(value.locator(".payload")).to_be_hidden()
            value.locator("summary").press("Enter")
            expect(value.locator(".payload")).to_have_text(raw)
        self.no_overflow()

    def test_activity(self):
        command="report "+"project/"*16+"summary.txt"
        extras=[dict(id="a",role="worker",kind="shell",content="Done",meta={"command":command}),
                dict(id="b",role="worker",kind="worker_trace",content="Prepared the report\nChecked both versions"),
                dict(id="c",role="worker",kind="shell",content="Saved"),
                dict(id="d",role="worker",kind="shell",content="Approval needed before publishing")]
        self.answer("The report is ready to review. Nothing has been published.",extras)
        p=self.page
        group=p.locator(".thread-activity")
        summary=group.locator(":scope > summary")
        expect(summary).to_have_text("3 work steps")
        expect(p.get_by_text("Approval needed before publishing")).to_be_visible()
        expect(p.get_by_test_id("run-cancel")).to_be_visible()
        self.capture("quiet")
        summary.click()
        group.locator(".thread-log summary").click()
        expect(group.locator(".thread-log pre")).to_contain_text(command)
        summary.click()
        p.wait_for_timeout(3800)
        expect(group.locator(".thread-log pre")).to_be_hidden()
        summary.click()
        expect(group.locator(".thread-log pre")).to_be_visible()
        self.no_overflow()

    def test_live(self):
        self.fake_live_events()
        self.answer("Your draft is safe.")
        p=self.page
        toggle=p.locator(".live-run-toggle")
        expect(toggle).to_have_attribute("aria-expanded","true")
        def stream(text):
            p.evaluate("s=>postEvent({type:'run.delta',threadId:'recover',runId:'run_recover',text:s})",text)
        stream(" file/"*135)
        expect(toggle).to_have_attribute("aria-expanded","false")
        expect(p.get_by_test_id("run-cancel")).to_be_visible()
        toggle.click()
        stream("The last detail.")
        expect(p.locator(".live-run-delta")).to_contain_text("The last detail.")
        p.wait_for_timeout(3600)
        expect(toggle).to_have_attribute("aria-expanded","true")
        self.no_overflow()

    def test_verbose(self):
        self.appearance("light","verbose")
        self.answer("Record "+("1"*40)+" in [Review](vectocode://review).\n\n```js\n"+("let n=1;\n"*22)+"```",
                    [dict(id=str(i),role="worker",kind="shell",content="test\n"*10) for i in range(3)])
        expect(self.page.locator(".thread-activity,.thread-value,.thread-log")).to_have_count(0)
        expect(self.row.locator("pre")).to_be_visible()
        expect(self.row.get_by_role("link")).to_have_css("color","rgb(37, 99, 172)")

if __name__=="__main__":
    unittest.main()
