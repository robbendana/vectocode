#!/usr/bin/env python3
"""Exercise the shipped summary with a local, synthetic desktop API and no devices."""
import importlib.util
import os
from pathlib import Path
import unittest
from urllib.parse import parse_qs, urlsplit

from playwright.sync_api import expect

spec = importlib.util.spec_from_file_location("workbench", Path(__file__).with_name("ui-workflows.py"))
app = importlib.util.module_from_spec(spec)
spec.loader.exec_module(app)


def load_tests(loader, tests, pattern):
    # Only run the summary-specific tests when this file is invoked.
    return unittest.TestSuite(Summary(name) for name in Summary.__dict__ if name.startswith("test_"))


class Summary(app.Workbench):
    def setUp(self):
        super().setUp()
        self.mute_devices()
        self.panel = self.page.locator("#workspace-summary")
        self.trigger = self.action("workspace-summary")
        self.observed = []
        self.page.on("request", lambda r: self.observed.append((r.method, urlsplit(r.url).path)))

    def start(self, overrides=None, shield="Balanced"):
        def chat(id, title, worktree="main"):
            return dict(id=id, title=title, projectId="one", worktree=worktree, gear="Quick",
                        shieldMode=shield, provider="codex", model="gpt-5", pinned=id == "recover")

        threads = [chat("recover", "Recover interrupted runs", "recovery"),
                   chat("mobile", "Test the compact layout"),
                   chat("shortcuts", "Review keyboard shortcuts"),
                   chat("setup", "Set up local speech")]
        def artifact(id, title, owner="recover", copy="recovery", version=1, pid="one"):
            return dict(id=id, title=title, projectId=pid, threadId=owner, worktree=copy, reviewCopy=True,
                        kind="markdown", content="# " + title + "\n\nKeep the last confirmed step after a restart.",
                        version=version, status="pending")
        def message(id, role, content):
            return dict(id=id, role=role, kind="chat", content=content)
        def diff(route):
            wt = parse_qs(urlsplit(route.request.url).query)["worktree"][0]
            return route.fulfill(json=self.diff(wt))
        self.artifacts = [
            artifact("notes", "Recovery checklist", version=3),
            artifact("demo", "Restart walkthrough"),
            artifact("new", "Layout report", "mobile", "main"),
            artifact("leak", "Hidden by checkout", copy="main"),
            artifact("leak2", "Hidden by project", pid="other"),
            artifact("leak3", "Hidden by thread", owner="setup"),
            artifact("legacy", "Hidden without scope", copy=None)]
        self.entries = [dict(id="docs", name="Project docs", kind="custom", state="allowed", source="MCP"),
                        dict(id="git", name="GitHub", kind="inherited", state="configured", source="Codex"),
                        dict(id="off", name="Hidden source", kind="custom", state="blocked", source="MCP")]
        self.worker = dict(id="run_recover", threadId="recover", gear="VectoHive", provider="codex", model="gpt-5",
                           status="running", workerEvents=[
                               dict(worker="Runtime", status="running"), dict(worker="Accessibility", status="running"),
                               dict(worker="Accessibility", status="completed")],
                           outputText="Checking how the desktop recovers a queued edit after restart.")
        self.replies = {
            "/api/projects": dict(projects=[dict(id="one", name="VectoCode", path="/local/workbench")]),
            "/api/projects/one/worktrees": dict(worktrees=[
                dict(id="main", name="main", branch="main", isMain=True),
                dict(id="recovery", name="recovery", branch="fix/restart-recovery")]),
            "/api/projects/one/diff": diff,
            "/api/projects/one/checkpoints": dict(checkpoints=[]),
            "/api/desktop/capabilities": dict(mode="desktop", nativeDialog=False, version="0.1.0"),
            "/api/system/info": dict(os="Linux", totalRamGb=16, availableRamGb=8, cpuCount=8,
                                     ramHeavyBuildCap=2, activeHeavyBuilds=1),
            "/api/threads/recover/messages": dict(messages=[
                message("m1", "user", "What happens to queued edits when the desktop restarts?"),
                message("m2", "assistant", "The chat reopens at the last saved step. A queued edit still needs a decision before it can run again.\n\n"
                        "I found two places to check.\n\n- Preserve the pending edit and its attachments.\n- Let the user inspect the change before resuming."),
                message("m3", "user", "Check both paths and put the restart steps in Review."),
                message("m4", "assistant", "The recovery checklist and a short walkthrough are ready. I’m checking the last restart case now.")]),
            "/api/threads/recover/runs": dict(runs=[self.worker]),
            "/api/work/triage": dict(items=[
                dict(id="worker", title="Check restart recovery", threadId="recover", projectId="one",
                     worktree="recovery", status="running", bucket="Active"),
                dict(id="choice", title="Resume queued edit", threadId="recover", projectId="one",
                     worktree="recovery", status="pending", bucket="Needs OK"),
                dict(id="wrong", title="Check keyboard focus", threadId="recover", projectId="one",
                     worktree="main", status="pending", bucket="Needs OK")]),
            "/api/artifacts": dict(artifacts=self.artifacts),
            "/api/extensions/access": dict(provider="codex", model="gpt-5", entries=self.entries),
            "/api/providers": dict(providers=[dict(id="codex", name="Codex", models=["gpt-5"],
                                                    authenticated=True, installed=True)]),
            **(overrides or {})}
        self.posts = self.fixture(self.replies, threads=threads)
        self.choose("recover")
        expect(self.page.locator("#th-title")).to_have_attribute("title", "VectoCode / Recover interrupted runs")
        expect(self.page.locator(".live-run-card")).to_be_visible()
        expect(self.page.locator(".live-run-toggle")).to_contain_text("2 helpers")
        expect(self.page.locator(".live-wk")).to_have_count(2)
        expect(self.page.locator(".live-wk").filter(has_text="Accessibility")).to_have_attribute("data-status", "completed")
        self.page.evaluate("document.fonts.ready")

    @staticmethod
    def diff(worktree):
        files = [dict(path=path, added=added, removed=removed, status="M", hunks=[])
                 for path, added, removed in (("ui/src/data.ts", 52, 7), ("ui/src/center.ts", 21, 6),
                                             ("tests/recovery.py", 13, 1))] if worktree == "recovery" else []
        return dict(worktree=worktree, files=files, untrackedCount=0, base="HEAD")

    def shot(self, suffix=""):
        directory = os.getenv("VECTOCODE_SUMMARY_SHOTS")
        if directory:
            self.page.mouse.move(1, 1)
            self.page.screenshot(path=Path(directory) / ("VectoCode-Workspace-Summary" + suffix + ".png"),
                                 animations="disabled")

    def link(self, name):
        return self.panel.locator(f'[data-to="{name}"]').first

    def populated(self):
        self.trigger.click()
        expect(self.link("changes")).to_contain_text("+86")
        expect(self.link("sources")).to_contain_text("Project docs")

    def test_scope_keyboard_and_sizes(self):
        p = self.page
        p.set_viewport_size({"width": 1490, "height": 920})
        self.start()
        self.prompt.fill("Keep the queued edit visible.")
        self.observed.clear()
        before = self.prompt.bounding_box()
        self.trigger.press("Enter")
        expect(self.panel).to_be_focused()
        expect(self.link("changes")).to_contain_text("+86")
        expect(self.link("changes")).to_contain_text("−14")
        expect(self.panel).to_contain_text("Recovery checklist")
        expect(self.panel).to_contain_text("1 running")
        expect(self.panel).to_contain_text("1 complete")
        expect(self.panel).to_contain_text("Needs attention")
        expect(self.panel).to_contain_text("GitHub")
        expect(self.panel).to_contain_text("Desktop · Linux")
        expect(self.panel).not_to_contain_text("Hidden")
        expect(self.panel).not_to_contain_text("Check keyboard focus")
        self.assertEqual(before, self.prompt.bounding_box())
        self.assertEqual([], [r for r in self.observed if r[0] != "GET" or r[1] not in {
            "/api/work/triage", "/api/artifacts", "/api/projects/one/diff", "/api/extensions/access",
            # The running conversation polls its own state, and triage refreshes local assignments.
            "/api/threads/recover/messages", "/api/threads/recover/runs", "/api/threads/recover/context",
            "/api/hive/leases", "/api/hive/posts"}])
        p.keyboard.press("Escape")
        expect(self.trigger).to_be_focused()
        self.populated()
        for width, height, label in [(1490, 920, ""), (1120, 760, "-Compact"), (390, 844, "-Mobile"),
                                     (320, 520, ""), (1490, 920, None)]:
            p.set_viewport_size(dict(width=width, height=height))
            expect(self.panel).to_be_visible()
            p.evaluate("new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))")
            bounds = self.panel.bounding_box()
            self.assertGreaterEqual(bounds["x"], 0)
            self.assertLessEqual(bounds["x"] + bounds["width"], width)
            self.assertLessEqual(bounds["y"] + bounds["height"], height)
            self.assertTrue(self.panel.evaluate("el=>el.scrollWidth<=el.clientWidth"))
            if label is not None and width != 320:
                self.shot(label)
        p.keyboard.press("Home")
        expect(self.panel.locator("button").first).to_be_focused()
        p.keyboard.press("ArrowDown")
        expect(self.link("changes")).to_be_focused()
        p.keyboard.press("End")
        expect(self.link("environment")).to_be_focused()
        p.keyboard.press("Escape")
        expect(self.trigger).to_be_focused()
        expect(self.panel).to_have_count(0)
        expect(self.prompt).to_have_value("Keep the queued edit visible.")
        self.populated()
        self.link("changes").click()
        expect(self.panel).to_have_count(0)
        expect(p.locator(".ch-folders")).to_be_visible()
        expect(p.locator(".ch-folders")).to_contain_text("recovery")
        self.shot("-Changes")
        expect(self.prompt).to_have_value("Keep the queued edit visible.")
        self.assertEqual([], self.posts)

    def test_destinations(self):
        self.start()
        self.populated()
        self.link("output").click()
        expect(self.page.locator(".review-heading h2")).to_contain_text("Recovery checklist")
        self.populated()
        self.link("create").click()
        expect(self.page.locator("#review-board")).to_be_visible()
        self.page.keyboard.press("Escape")
        expect(self.page.locator("#review-board")).not_to_be_visible()
        self.populated()
        self.link("decision").click()
        expect(self.page.locator('[data-work-item="choice"]')).to_be_focused()
        self.populated()
        self.link("team").click()
        expect(self.page.locator(".live-run-toggle")).to_be_focused()
        self.populated()
        self.link("copies").click()
        expect(self.page.locator(".ch-folders[open]")).to_be_visible()
        self.populated()
        self.link("sources").click()
        expect(self.page.locator("[data-testid=context-connectors]")).to_contain_text("Project docs")
        self.populated()
        self.link("environment").click()
        expect(self.page.locator("#sec-workspace")).to_be_visible()
        self.page.keyboard.press("Escape")
        self.populated()
        self.link("manage").click()
        expect(self.page.locator("#settings-layer")).to_contain_text("Model access")
        self.assertEqual([], self.posts)

    def test_late_replies_and_plan_permissions(self):
        held = []
        self.start(shield="Plan")
        self.replies["/api/projects/one/diff"] = lambda route: held.append(route)
        self.trigger.click()
        expect(self.link("changes")).to_contain_text("Checking")
        expect(self.panel).to_contain_text("No sources assigned")
        self.assertTrue(held)
        self.replies["/api/projects/one/diff"] = self.diff("main")
        self.choose("mobile")
        expect(self.panel).to_have_count(0)
        self.trigger.click()
        expect(self.link("changes")).to_contain_text("Clean")
        for route in held:
            route.fulfill(json=self.diff("recovery"))
        expect(self.panel).to_contain_text("Layout report")
        expect(self.panel).not_to_contain_text("Recovery checklist")
        expect(self.panel).not_to_contain_text("Resume queued edit")
        expect(self.link("changes")).to_contain_text("Clean")
        expect(self.panel).not_to_contain_text("+86")
        self.prompt.click()
        expect(self.panel).to_have_count(0)

    def test_unavailable_and_mismatched_data(self):
        def offline(route):
            route.fulfill(status=503, json=dict(error="Offline"))
        self.start({"/api/projects/one/diff": self.diff("main"), "/api/extensions/access": offline,
                    "/api/work/triage": offline, "/api/artifacts": offline})
        self.trigger.click()
        expect(self.link("changes")).to_contain_text("Unavailable")
        expect(self.panel).not_to_contain_text("Clean")
        expect(self.panel).not_to_contain_text("+0")
        expect(self.panel.locator(".ws-empty")).to_have_count(2)
        self.page.keyboard.press("Tab")
        expect(self.panel.locator("button").first).to_be_focused()
        self.page.keyboard.press("Shift+Tab")
        expect(self.trigger).to_be_focused()
        expect(self.panel).to_have_count(0)


if __name__ == "__main__":
    unittest.main()
