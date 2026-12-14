"""Exercise microphone lifecycle and layout without any device, account or network."""
from pathlib import Path
import runpy
import unittest
from playwright.sync_api import expect

Menu = runpy.run_path(str(Path(__file__).with_name("desktop-menu.py")))["Menu"]


def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Microphone(t) for t in Microphone.__dict__ if t.startswith("test_"))


Workbench = runpy.run_path(str(Path(__file__).with_name("ui-workflows.py")))["Workbench"]


class Microphone(Workbench):
    capture = Menu.capture

    def local(self):
        self.simulated_audio()
        self.requests = []
        self.command_fixture(self.requests, voice_config=dict(localWhisperReady=True, localVoiceSource="built_in"))

    def test_chat_capture_and_pending_text(self):
        self.local()
        p = self.page
        self.prompt.fill("Keep this draft.")
        mic, send = self.action("dictate"), self.action("send")
        mic.click()
        p.wait_for_function("grants.length === 1")
        expect(p.locator(".mic-strip")).to_have_count(0)
        expect(send).to_be_disabled()
        p.evaluate("grants.shift()()")
        strip = p.locator("#dictation-state .mic-strip")
        expect(strip).to_be_visible()
        expect(strip).to_contain_text("Listening")
        for width in (1440, 940, 390, 348):
            p.set_viewport_size(dict(width=width, height=680))
            p.wait_for_timeout(320)
            canvas = strip.locator("canvas").bounding_box()
            self.assertGreater(canvas["width"], 90, width)
            self.assertLessEqual(canvas["x"] + canvas["width"], width, width)
            self.assertLessEqual(canvas["y"] + canvas["height"], mic.bounding_box()["y"], width)
            self.assertGreaterEqual(canvas["y"], self.prompt.bounding_box()["y"] + self.prompt.bounding_box()["height"], width)
            if width == 390:
                self.capture("mic-chat-compact")
        p.set_viewport_size(dict(width=1440, height=900))
        self.prompt.press("Enter")
        expect(mic).to_have_attribute("aria-pressed", "true")
        p.evaluate("feedAudio(4800)")
        # A loud new sample must reach the waveform. Silence must decay.
        measure = """() => {
            const node=document.querySelector('.mic-strip canvas');
            const data=node.getContext('2d').getImageData(node.width-12,0,12,node.height).data;
            let rows=0;
            for(let y=0;y<node.height;y++) if(data.slice(48*y,48*(y+1)).some((x,i)=>i%4===3&&x>16)) rows++;
            return rows;
        }"""
        p.wait_for_function("("+measure+")()>10")
        p.wait_for_function("("+measure+")()<=8")
        with p.expect_request("**/voice/transcribe?engine=whisper"):
            mic.click()
        expect(strip).to_have_count(0)
        expect(send).to_be_disabled()
        expect(p.locator("#dictation-state")).to_have_text("Transcribing…")
        self.prompt.press("Enter")
        mic.click()
        p.locator("#mic-btn").click()
        self.assertFalse(self.pending_starts)
        self.assertEqual(0, p.evaluate("grants.length"))
        self.assertFalse(any(path.endswith("/runs") for path, _ in self.requests))
        self.pending_audio.pop().fulfill(json={"text": "Add signup coverage."})
        expect(self.prompt).to_have_value("Keep this draft. Add signup coverage.")
        expect(send).to_be_enabled()
        expect(p.locator("#dictation-state")).to_be_hidden()

    def test_team_goal_record_stop_and_sound(self):
        self.local()
        p = self.page
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        if p.locator('[data-act="guided-dismiss"]:visible').count():
            self.action("guided-dismiss").click()
        if p.locator('[data-act="guided-expand"]:visible').count():
            self.action("guided-expand").click()
        p.wait_for_timeout(260)
        goal = p.locator("#fleet-goal")
        mic = p.locator(".spoken-field:has(#fleet-goal) .field-mic")
        pending = p.locator(".spoken-field:has(#fleet-goal) .mic-pending")
        goal.fill("Keep the signup button visible.")
        before = goal.bounding_box()
        mic.click()
        p.wait_for_function("grants.length===1")
        expect(pending).to_have_text("Waiting for microphone")
        p.evaluate("grants.shift()()")
        expect(mic).to_have_accessible_name("Finish dictation")
        expect(p.locator(".spoken-editor .mic-strip")).to_be_visible()
        self.assertEqual(before, goal.bounding_box())
        self.capture("mic-team-goal")
        p.evaluate("""() => {
          window.frequencies=[];
          window.AudioContext=class extends AudioContext {
            createOscillator(){return {frequency:{},connect(){},stop(){},start(){frequencies.push(this.frequency.value)}}}
            createGain(){return {connect(){},gain:{setValueAtTime(){},linearRampToValueAtTime(){},exponentialRampToValueAtTime(){}}}}
          };
        }""")
        for enabled in (False, True):
            if enabled:
                p.evaluate("localStorage.setItem('vc.micOffSound','on')")
                mic.click()
                p.wait_for_function("grants.length===1")
                p.evaluate("grants.shift()()")
                expect(mic).to_have_attribute("aria-pressed", "true")
            p.evaluate("feedAudio(4800)")
            with p.expect_request("**/voice/transcribe?engine=whisper"):
                mic.click()
            expect(pending).to_have_text("Transcribing…")
            expect(p.locator(".mic-strip,.mic-edge")).to_have_count(0)
            p.wait_for_timeout(340)
            self.assertEqual([660,440] if enabled else [], p.evaluate("frequencies"))
            self.assertEqual(before, goal.bounding_box())
            self.pending_audio.pop().fulfill(json={"text": "Test phones."})
            expect(mic).to_have_accessible_name("Dictate · Team goal")
            expect(pending).to_be_empty()
        expect(goal).to_have_value("Keep the signup button visible. Test phones. Test phones.")

    def test_recognition_and_reduced_motion(self):
        p = self.page
        p.emulate_media(reduced_motion="reduce")
        self.command_fixture([], voice_config=dict(provider="openai_realtime",localOnlyDictation=False))
        mic = self.action("dictate")
        mic.click()
        p.wait_for_function("recStarts === 1")
        expect(p.locator(".mic-strip")).to_have_count(0)
        p.evaluate("lastRec.onstart()")
        strip = p.locator("#dictation-state .mic-strip")
        expect(strip).to_be_visible()
        expect(strip.locator("i")).to_have_css("animation-name","none")
        p.wait_for_timeout(600)
        still = strip.locator("canvas").evaluate("e=>e.toDataURL()")
        p.evaluate("lastRec.onresult({resultIndex:0,results:[[{transcript:'Hello'}]]})")
        p.wait_for_timeout(620)
        self.assertEqual(still,strip.locator("canvas").evaluate("e=>e.toDataURL()"))
        self.choose("second")
        expect(p.locator(".mic-edge,.mic-strip")).to_have_count(0)
        p.evaluate("lastRec.onstart?.()")
        expect(p.locator(".mic-strip")).to_have_count(0)
        expect(self.prompt).to_have_value("")

    def test_sound_preference_after_reload(self):
        self.local()
        p = self.page
        for enabled in (False, True, False):
            self.settings_open("voice")
            switch = self.action("mic-off-sound")
            expect(switch).to_have_attribute("aria-checked", str(enabled).lower())
            if not enabled and p.evaluate("localStorage.getItem('vc.micOffSound') === 'off'"):
                break
            switch.click()
            expect(switch).to_have_attribute("aria-checked", str(not enabled).lower())
            self.action("settings-close").click()
            p.reload()
            expect(p.locator("#engine-pill")).to_have_text("engine on")
        self.assertEqual(0, p.evaluate("grants.length"))

    def test_live_call_mute(self):
        self.start_simulated_call([])
        p = self.page
        expect(p.locator(".mic-strip")).to_be_visible()
        expect(p.locator(".mic-edge")).to_be_visible()
        p.evaluate("feedAudio(4800)")
        expect(p.locator(".voice-phase .mic-strip")).to_be_visible()
        expect(p.locator(".mic-floating")).to_have_count(0)
        self.capture("mic-live-call")
        self.action("voice-mute-mic").click()
        expect(p.locator(".mic-strip,.mic-edge")).to_have_count(0)


if __name__ == "__main__":
    unittest.main()
