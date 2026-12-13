"""Exercise the compiled VectoCode bundle against intercepted local responses only.
Run from a workbench checkout with VECTOCODE_UI_DIST pointing to its built UI.
"""
from pathlib import Path
import runpy
import unittest
from playwright.sync_api import expect

Workbench = runpy.run_path(str(Path(__file__).with_name("ui-workflows.py")))['Workbench']

class Recovery(Workbench):
    def seed(self, extra):
        self.projects = [dict(id=x, name=x.title()) for x in ('one', 'two')]
        config = {
            '/api/projects': {'projects': self.projects},
            '/api/projects/two/worktrees': {'worktrees': [dict(name='main', branch='main', isMain=True)]},
            '/api/github/status': {'state': 'connected', 'connected': True},
            '/api/github/repos': {'repos': [{'fullName': 'local/fixture', 'private': True, 'defaultBranch': 'main'}]},
            '/api/projects/one/diff': {'files': []},
            '/api/projects/two/diff': {'files': [], 'untrackedCount': 17},
            '/api/projects/one/checkpoints': {'checkpoints': [{'id':'stale','message':'Earlier folder'}]},
            '/api/projects/two/checkpoints': {'checkpoints': [{'id':'current','message':'Current folder'}]},
            **extra,
        }
        threads = [dict(id=x, projectId=x, title=x.title()+' draft', worktree='main', gear='Quick', shieldMode='Balanced')
                   for x in ('one', 'two')]
        posts = self.fixture(config, threads=threads)
        self.choose('one')
        return posts

    def test_delayed_changes(self):
        p = self.page
        held = []
        self.seed({'/api/projects/one/diff': lambda route: held.append(route)})
        with p.expect_request('**/api/projects/one/diff*'):
            self.action('rp-tab', '[data-tab="changes"]').click()
        self.choose('two')
        expect(p.locator('#ckpt-sel')).to_have_value('current')
        self.assertTrue(held)
        with p.expect_response('**/api/projects/one/diff*'):
            for pending in held:
                pending.fulfill(json={'files': [],'untrackedCount': 763})
        expect(p.locator('#rp-body')).to_contain_text('17')
        expect(p.locator('#rp-body')).not_to_contain_text('763')
        expect(p.locator('#ckpt-sel')).to_have_value('current')
        expect(p.locator('#ckpt-sel')).not_to_contain_text('Earlier folder')

    def test_delayed_checkpoints(self):
        p = self.page
        held = []
        self.seed({'/api/projects/one/checkpoints': lambda route: held.append(route)})
        with p.expect_request('**/api/projects/one/checkpoints*'):
            self.action('rp-tab', '[data-tab="changes"]').click()
        self.choose('two')
        expect(p.locator('#ckpt-sel')).to_have_value('current')
        self.assertTrue(held)
        with p.expect_response('**/api/projects/one/checkpoints*'):
            for pending in held:
                pending.fulfill(json={'checkpoints':[{'id':'stale', 'message':'Earlier folder'}]})
        expect(p.locator('#ckpt-sel')).to_have_value('current')
        expect(p.locator('#ckpt-sel')).not_to_contain_text('Earlier folder')

    def test_delayed_copy(self):
        p = self.page
        held = []
        posts = self.seed({'/api/github/projects': lambda route: held.append(route)})
        self.action('add-project').click()
        p.locator('[data-ap="github"]').click()
        with p.expect_request('**/api/github/projects'):
            p.locator('#gh-clone-list [data-repo="local/fixture"]').click()
        self.choose('two')
        self.prompt.fill('Keep this draft')
        self.assertEqual(len(held),1)
        self.projects.append(dict(id='third', name='Local fixture'))
        with p.expect_response('**/api/github/projects'):
            held[0].fulfill(json={'project':self.projects[-1]})
        expect(p.locator('#toasts')).to_contain_text('Copied Local fixture')
        expect(p.locator('#project-label')).to_have_text('Two')
        expect(p.locator('[data-thread-item="two"].active')).to_be_visible()
        expect(self.prompt).to_have_value('Keep this draft')
        self.assertEqual([x for x in posts if x[0]=='/api/github/projects'],
                         [('/api/github/projects', {'repo':'local/fixture'})])

    def test_attachment_identity_and_picker_retry(self):
        p = self.page
        waiting, choosers = [], []
        p.on("filechooser", lambda picker: choosers.append(picker))
        self.seed({"/api/system/pick-files": waiting.append})
        self.prompt.fill("Preserve this draft")
        chips = p.locator("#env-chips [data-chip]")
        def pick(status, data):
            count = len(waiting) + 1
            self.action("menu", '[data-menu="attach"]').click()
            self.action("attach-files").click()
            self.wait_for_routes(waiting, count)
            with p.expect_response("**/api/system/pick-files"):
                waiting[-1].fulfill(status=status, json=data)

        pick(503, {"error": "picker unavailable"})
        expect(p.locator("#toasts")).to_contain_text("file picker is unavailable")
        self.assertFalse(choosers)
        pick(200, {"canceled": True, "paths": ["/test/canceled.txt"]})
        expect(chips).to_have_count(0)
        # Browser drops supply contents. A name alone must never resolve to a
        # project reference, even when a native selection has the same name.
        def drop(name):
            p.locator(".composer-box").evaluate("""(el, name) => {
              const dataTransfer = new DataTransfer()
              dataTransfer.items.add(new File(['example'], name))
              el.dispatchEvent(new DragEvent('drop', { bubbles: true, dataTransfer }))
            }""", name)
        uploads = p.locator(".uploads .upload-open")
        drop("notes.unknown")
        expect(p.locator("#toasts")).to_contain_text("notes.unknown · Export a text document")
        expect(uploads).to_have_count(0)
        expect(chips).to_have_count(0)
        pick(200, {"paths": ["notes.txt"]})
        expect(p.locator("#toasts")).to_contain_text("No files attached")
        expect(chips).to_have_count(0)
        drop("notes.txt")
        expect(uploads).to_have_count(1)
        expect(chips).to_have_count(0)
        uploads.click()
        expect(p.locator("dialog pre")).to_have_text("example")
        p.keyboard.press("Escape")
        pick(200, {"paths": ["/test/notes.txt", "/test/notes.txt", r"C:\Other\notes.txt"]})
        expect(uploads).to_have_count(1)
        expect(chips).to_have_count(2)
        expect(chips.nth(0)).to_have_attribute("data-chip", "@/test/notes.txt")
        expect(chips.nth(1)).to_have_attribute("data-chip", r"@C:\Other\notes.txt")
        expect(self.prompt).to_have_value("Preserve this draft")

if __name__ == '__main__':
    tests=[Recovery(n) for n in Recovery.__dict__ if n.startswith('test_')]
    result=unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(tests))
    raise SystemExit(not result.wasSuccessful())
