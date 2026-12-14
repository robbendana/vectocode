"""Headless workflow checks. Build the UI, install Python Playwright, then run this file.

The browser uses a temporary profile, the built-in demo and local fake API replies.
No engine, credentials, external site or live model is needed.
"""

import functools
import http.server
import os
from pathlib import Path
import shutil
import socket
import threading
import unittest
from urllib.parse import parse_qs, urlsplit

from playwright.sync_api import expect, sync_playwright


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


class Workbench(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        dist = Path(os.getenv("VECTOCODE_UI_DIST", Path(__file__).resolve().parents[1] / "ui/dist"))
        if not (dist / "index.html").is_file():
            raise RuntimeError("Build the UI first")
        cls.dist = dist
        handler = functools.partial(Quiet, directory=str(dist))
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.url = "http://127.0.0.1:" + str(cls.server.server_port)
        cls.runtime = sync_playwright().start()
        args = ["--disable-background-networking"]
        cls.lint_port = None
        if os.getenv("VECTOCODE_LINT_SHOTS") == "1":
            # Only the temporary test browser. Never connect to a desktop profile.
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                cls.lint_port = str(sock.getsockname()[1])
            args.extend(["--remote-debugging-address=127.0.0.1", "--remote-debugging-port="+cls.lint_port])
        cls.browser = cls.runtime.chromium.launch(
            executable_path=os.getenv("CHROMIUM") or shutil.which("chromium"),
            args=args,
        )

    @classmethod
    def tearDownClass(cls):
        cls.browser.close()
        cls.runtime.stop()
        cls.server.shutdown()
        cls.server.server_close()

    def setUp(self):
        self.context = self.browser.new_context(viewport={"width": 1440, "height": 900})
        self.context.route("**/*", lambda route: route.continue_() if
                           route.request.url.startswith(self.url + "/") else route.abort())
        self.page = self.context.new_page()
        self.page.set_default_timeout(6000)
        self.page.set_default_navigation_timeout(30000)
        self.errors = []
        self.page.on("pageerror", lambda e: self.errors.append(str(e)))
        self.prompt = self.page.locator("#prompt")

    def tearDown(self):
        self.context.close()
        self.assertEqual([], self.errors)

    def demo(self):
        self.page.goto(self.url + "/?demo=1")
        expect(self.page.locator("#engine-pill")).to_have_text("demo data")

    def action(self, action, extra=""):
        return self.page.locator(f'[data-act="{action}"]' + extra).first

    def choose(self, thread):
        self.action("open-thread", f'[data-id="{thread}"]').click()
        expect(self.page.locator(f'[data-thread-item="{thread}"].active')).to_be_visible()

    def mute_devices(self):
        # A late permission grant is just an object with a counted stop method.
        # Never request the test host's microphone or an external connection.
        self.page.add_init_script("""
            window.grants = []; window.trackStops = 0; window.recStarts = 0;
            Object.defineProperty(navigator, 'mediaDevices', {value: {
                getUserMedia: () => new Promise(resolve => window.grants.push(() => resolve({
                    getTracks: () => [{stop: () => window.trackStops++}]
                })))
            }});
            window.SpeechRecognition = window.webkitSpeechRecognition = class {
                start() { window.recStarts++; window.lastRec = this } abort() {} stop() { this.stopped = true }
            };
            window.WebSocket = class {
                constructor(url) {
                    this.readyState = 1;
                    if (url.endsWith("/ws/voice")) window.voiceSocket = this;
                    if (url.endsWith("/ws/events")) window.eventSocket = this;
                }
                send() {} close() { this.readyState = 3; }
            };
        """)

    def settings_fixture(self, responses=None, *, managed=None, threads=None):
        """A writable, per-project settings store isolated from the host engine."""
        layers = {"global": {"model": "alpha", "effort": "medium", "shieldMode": "Balanced",
                             "permissions": {"allow": ["Read(**/*)"], "deny": ["Read(**/.env)"]},
                             "hooks": {"disableAllHooks": True, "Stop": ["first synthetic", "second synthetic"]},
                             "notifications": True}}
        def settings(route):
            url = urlsplit(route.request.url)
            pid = parse_qs(url.query).get("project_id", [None])[0]
            if route.request.method == "PUT":
                req = route.request.post_data_json
                pid = req["projectId"]
                scope = url.path.split("/")[-1]
                own = layers.setdefault("global" if scope == "global" else (pid, scope), {})
                for key, value in req["values"].items():
                    node = own
                    parts = key.split(".")
                    for part in parts[:-1]:
                        node = node.setdefault(part, {})
                    node[parts[-1]] = value
            visible = {"global": layers["global"], "local": layers.get((pid, "local"), {}),
                       "project": layers.get((pid, "project"), {})}
            effective = {**visible["global"], **visible["project"], **visible["local"], **(managed or {})}
            route.fulfill(json=dict(projectId=pid, layers=visible, effective=effective,
                                    provenance={k:"managed" for k in (managed or {})}))
        replies = {"/api/settings": settings, "/api/extensions/mcp": {"global": {"mcpServers": {}}},
                   "/api/extensions/access": dict(provider="codex", model="alpha", entries=[]),
                   "/api/providers": dict(providers=[
                       dict(id="codex", name="Codex", installed=True, authenticated=True, models=["alpha","beta"]),
                       dict(id="agy", name="Antigravity", installed=True, authenticated=True, models=["gamma"]),
                       dict(id="local", name="Local", installed=True, authenticated=True, models=["local:fixture"])])}
        for scope in ("global", "project", "local"):
            replies[f"/api/settings/{scope}"] = settings
        return self.fixture({**replies, **(responses or {})},threads=threads)

    def settings_open(self, section):
        self.action("nav", '[data-view="settings"]').click()
        expect(self.page.locator("#settings-layer #page")).to_be_visible()
        self.action("sec-jump", f'[data-sec="{section}"]').click()
        expect(self.page.locator("#sec-" + section)).to_be_visible()

    def test_settings_palette_keyboard_and_independent_invalid_colors(self):
        self.settings_fixture()
        p = self.page
        self.prompt.fill("Keep my draft")
        self.settings_open("appearance")
        self.assertTrue(p.locator(".workspace").evaluate("node=>node.inert"))
        search = p.locator("#settings-search")
        search.focus()
        p.keyboard.press("Shift+Tab")
        expect(self.action("settings-close")).to_be_focused()
        p.keyboard.press("Shift+Tab")
        self.assertTrue(p.evaluate("!!document.activeElement.closest('#settings-layer')"))
        p.keyboard.press("Tab")
        expect(self.action("settings-close")).to_be_focused()
        field = p.locator("[data-vap-hex=background]")
        field.focus()
        field.press("Control+a")
        p.keyboard.type("#BAD")
        expect(field).to_have_attribute("aria-invalid", "true")
        expect(field).to_have_accessible_description("Dark theme background needs six hex digits, for example #808080.")
        mode = p.locator("[data-vap-mode=light]")
        mode.press("Enter")
        readout = p.locator("[data-vap-readout]")
        expect(readout).to_have_attribute("aria-live", "polite")
        expect(readout).to_contain_text("Dark theme background")
        field.press("Control+a")
        p.keyboard.type("#FAFAFA")
        expect(p.locator("[data-vap-action=apply]")).to_be_disabled()
        p.locator("[data-vap-mode=dark]").press("Enter")
        expect(field).to_have_value("#BAD")
        field.press("Control+a")
        p.keyboard.type("#121212")
        expect(field).not_to_have_attribute("aria-invalid","true")
        p.locator("[data-vap-action=apply]").press("Enter")
        saved = p.evaluate("JSON.parse(localStorage.getItem('vc.appearance.v1'))")
        self.assertEqual((saved["dark"]["background"],saved["light"]["background"]),("#121212","#FAFAFA"))
        search.fill("Blender")
        expect(p.locator("#sec-connectors")).to_be_visible()
        p.keyboard.press("Control+k")
        expect(p.locator("#pal-q")).to_be_focused()
        p.keyboard.press("Escape")
        expect(search).to_be_focused()
        p.keyboard.press("Escape")
        expect(self.prompt).to_be_focused()
        expect(self.prompt).to_have_value("Keep my draft")
        self.assertFalse(p.locator(".workspace").evaluate("node=>node.inert"))

    def test_settings_thread_defaults_managed_and_local_scopes(self):
        p = self.page
        posts = self.settings_fixture(managed=dict(notifications=True), threads=[
            dict(id="a",projectId="one",title="An existing chat",gear="Quick",worktree="main",
                 model="alpha",effort="low",shieldMode="Balanced",provider="codex")])
        self.choose("a")
        self.settings_open("general")
        p.locator('select[data-sv="model"]').select_option("beta")
        expect(p.locator('select[data-sv="model"]')).to_have_value("beta")
        effort = p.locator('select[data-sv="effort"]')
        if effort.count():
            effort.select_option("high")
        else:
            self.action("set-enum",'[data-val="high"]').click()
        self.action("sec-jump",'[data-sec="shield"]').click()
        self.action("safety-preset",'[data-val="Full Auto"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("all projects")
        p.locator("[data-no]").click()
        self.assertFalse(any(body.get("values",{}).get("shieldMode")=="Full Auto" for _,body in posts))
        self.action("safety-preset",'[data-val="Plan"]').click()
        expect(self.action("safety-preset",'[data-val="Plan"]')).to_have_attribute("aria-pressed","true")
        p.locator("#settings-search").fill("notifications")
        self.action("set-bool",'[data-sv="notifications"]').click()
        expect(p.locator("#toasts")).to_contain_text("higher priority")
        self.action("sec-jump",'[data-sec="general"]').click()
        p.locator("#sec-general .scope-fold summary").click()
        p.locator('#sec-general [data-scope="local"]').click()
        p.locator('select[data-sv="model"]').select_option("alpha")
        expect(p.locator('[data-setting-key="model"]')).to_contain_text("Custom here")
        self.assertIn(("/api/settings/local",dict(projectId="one",values={"model":"alpha"})),posts)
        self.assertIsNone(p.evaluate("localStorage.getItem('vc.appearance.v1')"))
        p.keyboard.press("Escape")
        expect(p.locator("#model-btn .ell")).to_have_attribute("title","alpha")
        expect(p.locator("#model-btn")).to_contain_text("Low")
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield","Balanced")
        self.action("new-chat").click()
        expect(p.locator("#model-btn .ell")).to_have_attribute("title","beta")
        expect(p.locator("#model-btn")).to_contain_text("High")
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield","Plan")

    def test_settings_late_project_cannot_replace_new_context(self):
        p = self.page
        # Hold a real UI save response from project One while moving to Two.
        self.settings_fixture({"/api/projects":dict(projects=[dict(id="one",name="One"),dict(id="two",name="Two")])},
            threads=[dict(id=n,projectId=n,title=n,model="alpha",worktree="main",gear="Quick",
                          shieldMode="Balanced") for n in ("one","two")])
        self.choose("one")
        self.settings_open("general")
        p.evaluate("""() => {
          const original=window.fetch;
          window.fetch=async (input,init)=>{
            const reply=await original(input,init);
            if(input==='/api/settings/project') await new Promise(r=>{ window.finishOldSave=r });
            return reply;
          }
        }""")
        p.locator("#sec-general .scope-fold summary").click()
        p.locator('#sec-general [data-scope="project"]').click()
        p.locator('select[data-sv="model"]').select_option("beta")
        p.wait_for_function("!!window.finishOldSave")
        p.keyboard.press("Escape")
        self.choose("two")
        p.evaluate("finishOldSave()")
        self.settings_open("general")
        expect(p.locator("#sec-general .scope-fold")).to_contain_text("Two")
        expect(p.locator('select[data-sv="model"]')).to_have_value("alpha")
        expect(p.locator('[data-act="reload-settings"]')).to_have_count(0)

    def test_settings_demo_is_separate_from_real_settings(self):
        self.demo()
        self.settings_open("appearance")
        self.page.locator("#settings-search").fill("notifications")
        self.action("set-bool",'[data-sv="notifications"]').click()
        expect(self.page.locator("#toasts")).to_contain_text("Updated demo settings")
        self.assertFalse(self.page.evaluate("JSON.parse(localStorage.getItem('vc.demo.layer.global.-')).notifications"))
        self.settings_fixture()
        self.settings_open("appearance")
        expect(self.action("set-bool",'[data-sv="notifications"]')).to_have_attribute("aria-checked","true")

    def test_settings_diagnostics_permissions_and_setup(self):
        p = self.page
        caps = dict(mode="server",traySupported=False,keepAwakeActive=False)
        posts = self.settings_fixture({
            "/api/desktop/capabilities":caps,
            "/api/hooks/test":dict(exitCode=0,stdout="Fixture response"),
            "/api/projects/one/setup-scripts/run":dict(results=[]),
            "/api/providers/detect-local":dict(endpoints=[dict(name="Local tool",url="http://fixture.invalid",
                                                             reachable=False,models=[])]),
            "/api/doctor":dict(checks=[dict(status="pass",label="Tool installed",detail="Fixture only"),
                                       dict(status="error",label="Offline",detail="Endpoint unavailable")]),
            "/api/quota/refresh":dict(plans=[dict(provider="claude",label="Claude",status="unavailable",
                                                  detail="No recent observation")],byok={}),
        })
        self.settings_open("appearance")
        runtime = p.get_by_test_id("runtime-status")
        expect(runtime).to_contain_text("Local Web Server")
        expect(runtime).to_contain_text("Keep awake is off")
        caps.update(mode="desktop",traySupported=True,keepAwakeActive=True)
        self.action("settings-close").click()
        self.settings_open("appearance")
        expect(runtime).to_contain_text("Native Desktop")
        expect(runtime).to_contain_text("Keep awake is on")
        self.action("sec-jump",'[data-sec="providers"]').click()
        self.action("refresh-quota").click()
        expect(p.locator("#sec-providers")).to_contain_text("No recent observation")
        self.action("detect-local").click()
        expect(p.locator("#sec-providers")).to_contain_text("Not running")
        self.action("run-doctor").click()
        expect(p.locator("#sec-providers")).to_contain_text("Tool installed")
        expect(p.locator("#sec-providers")).to_contain_text("Endpoint unavailable")
        self.action("sec-jump",'[data-sec="parity"]').click()
        expect(p.locator("#parity-box")).to_contain_text("50 of 50")
        expect(p.locator("#parity-box")).to_contain_text("15 of 15")
        self.action("sec-jump",'[data-sec="shield"]').click()
        expect(p.locator("#sec-shield")).to_contain_text("providers may ignore other rules")
        p.locator("#sec-shield .scope-fold summary").click()
        p.locator('#sec-shield [data-scope="project"]').click()
        self.action("safety-chip",'[data-chip="read"]').click()
        expect(p.locator("#toasts")).to_contain_text("another scope")
        self.action("safety-chip",'[data-chip="secrets"]').click()
        expect(p.locator("#toasts")).to_contain_text("built-in .env rule stays")
        self.assertFalse(any(path.startswith("/api/settings/") for path,_ in posts))
        self.action("sec-jump",'[data-sec="git"]').click()
        self.action("run-setup").click()
        expect(p.locator("#toasts")).to_contain_text("Setup is paused")
        p.locator("#settings-search").fill("hooks.Stop")
        expect(p.locator('[data-setting-key="hooks.Stop"]')).to_contain_text("Automatic dispatch is unavailable")
        p.locator('#sec-hooks [data-act="scope"][data-scope="global"]').click()
        expect(p.locator('textarea[data-sv="hooks.Stop"]')).to_have_value("first synthetic\nsecond synthetic")
        self.action("hook-test",'[data-sv="hooks.Stop"]').click()
        expect(p.locator('[data-setting-key="hooks.Stop"]')).to_contain_text("Fixture response")
        self.assertEqual([data for path,data in posts if path=="/api/hooks/test"],
                         [dict(projectId="one",worktree="main",event="Stop",command="first synthetic")])
        p.locator("#settings-search").fill("hooks.disableAllHooks")
        p.locator('#sec-hooks [data-act="scope"][data-scope="global"]').click()
        self.action("set-bool",'[data-sv="hooks.disableAllHooks"]').click()
        expect(self.action("set-bool",'[data-sv="hooks.disableAllHooks"]')).to_have_attribute("aria-checked","false")
        self.action("sec-jump",'[data-sec="git"]').click()
        self.action("run-setup").click()
        expect(p.locator("#toasts")).to_contain_text("No setup commands ran")
        self.action("settings-close").click()
        self.action("new-chat").click()
        self.settings_open("git")
        self.action("run-setup").click()
        expect(p.locator("#toasts")).to_contain_text("Open a project folder first")
        self.assertEqual(len([path for path,_ in posts if path.endswith("/setup-scripts/run")]),1)

    def test_settings_vault_scopes_clipboard_detection_and_masking(self):
        p = self.page
        p.add_init_script("""Object.defineProperty(navigator, "clipboard",
            {value:{writeText:async()=>{throw new Error("blocked in fixture")}}})""")
        verifies = []
        def verify(route):
            query = parse_qs(urlsplit(route.request.url).query)
            verifies.append(query)
            route.fulfill(json=dict(result=dict(status="working",detail="Checked "+query["scope"][0])))
        posts = self.settings_fixture({
            "/api/passwords/status":dict(unlocked=True,count=1),
            "/api/passwords":dict(entries=[dict(id="item",site="example.invalid",name="Example",username="test")]),
            "/api/vault/secrets":dict(secrets=[dict(scope="global",name="SHARED",updatedAt=None),
                                              dict(scope="project",projectId="one",name="SHARED",updatedAt=None)]),
            "/api/vault/detect":dict(detected=dict(id="sample",envName="SAMPLE_NAME",brand="Fixture")),
            "/api/vault/mask-preview":dict(masked="Sample ***"),
            "/api/vault/secrets/SHARED/verify":verify,
        })
        self.settings_open("vault")
        self.action("vp-copy-user").click()
        expect(p.locator("#toasts")).to_contain_text("Copy was blocked")
        self.action("vp-pw-del").click()
        expect(p.locator(".overlay-bg")).to_contain_text("Example")
        p.locator("[data-no]").click()
        expect(self.action("vp-pw-del")).to_be_visible()
        self.assertFalse(any(path.startswith("/api/passwords") for path,_ in posts))
        self.action("vp-tab",'[data-tab="keys"]').click()
        p.locator("#vp-sec-val").fill("inert-fixture")
        expect(p.locator("#vp-sec-name")).to_have_value("SAMPLE_NAME")
        expect(p.get_by_test_id("vault-detect-badge")).to_contain_text("untested")
        self.assertFalse(verifies)
        for scope, label in [("global","all projects"),("project","this project")]:
            row = p.locator(f'.vp-vault-key-row[data-scope="{scope}"]')
            row.locator('[data-act="vp-sec-verify"]').click()
            expect(row).to_contain_text("Checked "+scope)
            row.locator('[data-act="vp-sec-del"]').click()
            expect(p.locator(".overlay-bg")).to_contain_text("Remove SHARED from "+label)
            p.locator("[data-no]").click()
        self.assertEqual(verifies,[dict(scope=["global"]),dict(scope=["project"],project_id=["one"])])
        p.locator("details:has(#vp-mask-in) > summary").click()
        p.locator("#vp-mask-in").fill("Sample inert-fixture")
        self.action("vp-mask-check").click()
        expect(p.locator("#vp-mask-out")).to_have_text("Sample ***")
        self.assertIn(("/api/vault/mask-preview",dict(text="Sample inert-fixture")),posts)

    def test_settings_service_drafts_failed_saves_and_disconnect(self):
        p = self.page
        fields=[dict(key="value",label="Test value",secret=True,placeholder="Synthetic only")]
        services=[dict(id=key,name=label,fields=fields if key!="mcp_builtin" else [],
                       detail="Fixture",description="Fixture",connected=key!="slack",
                       status="connected" if key!="slack" else "disconnected")
                  for key,label in [("notion","Notion"),("slack","Slack"),("mcp_builtin","Built in")]]
        def disconnect(route):
            services[0].update(connected=False,status="disconnected")
            route.fulfill(json=dict(ok=True))
        posts = self.settings_fixture({
            "/api/connectors":dict(connectors=services),
            "/api/connectors/slack/connect":dict(result=dict(ok=False,detail="Synthetic failure")),
            "/api/connectors/notion/test":dict(result=dict(ok=True,detail="Saved fields verified")),
            "/api/connectors/notion/disconnect":disconnect,
        })
        self.settings_open("connectors")
        def toggle(key):
            p.get_by_test_id("conn-cfg-"+key).click()
        notion=p.locator("#conn-in-notion-value")
        slack=p.locator("#conn-in-slack-value")
        toggle("notion")
        notion.fill("unsaved-notion")
        toggle("slack")
        slack.fill("unsaved-slack")
        toggle("notion")
        expect(notion).to_have_value("unsaved-notion")
        p.get_by_test_id("conn-form-notion").locator('[data-act="conn-test"]').click()
        expect(p.get_by_test_id("conn-result-notion")).to_contain_text("Saved fields verified")
        self.assertIn(("/api/connectors/notion/test",{}),posts)
        self.assertFalse(any(path=="/api/connectors/notion/connect" for path,_ in posts))
        toggle("slack")
        expect(slack).to_have_value("unsaved-slack")
        self.action("conn-save",'[data-id="slack"]').click()
        expect(p.get_by_test_id("conn-result-slack")).to_contain_text("Synthetic failure")
        expect(slack).to_have_value("unsaved-slack")
        p.get_by_test_id("conn-cfg-slack").click()
        toggle("slack")
        expect(slack).to_have_value("")
        self.action("conn-close-form",'[data-id="slack"]').click()
        toggle("notion")
        expect(notion).to_have_value("unsaved-notion")
        self.action("conn-close-form",'[data-id="notion"]').click()
        toggle("notion")
        expect(notion).to_have_value("")
        self.action("conn-disconnect",'[data-id="notion"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("Disconnect Notion")
        p.locator("[data-no]").click()
        self.assertFalse(any(path.endswith("/disconnect") for path,_ in posts))
        self.action("conn-disconnect",'[data-id="notion"]').click()
        p.locator("[data-yes]").click()
        expect(p.locator("#toasts")).to_contain_text("Disconnected Notion")
        expect(p.get_by_test_id("conn-toggle-builtin")).to_have_attribute("aria-checked","true")
        self.assertEqual([path for path,_ in posts if path.endswith("/disconnect")],["/api/connectors/notion/disconnect"])
        services.clear()
        self.action("conn-refresh").click()
        expect(p.locator("#conn-root")).to_contain_text("No services listed")
        expect(p.locator(".conn-filters")).to_be_hidden()
        p.route("**/api/connectors*",lambda route: route.fulfill(status=503,json={"error":"Offline"}))
        self.action("conn-refresh").click()
        expect(p.locator("#conn-root")).to_contain_text("Service connections unavailable")

    def test_settings_account_status_and_desktop_phone_link_lifecycle(self):
        p = self.page
        account = dict(state="not_set_up")
        phone = dict(paired=False, activeTokens=0)
        def github(route):
            if account.get("unavailable"):
                return route.fulfill(status=503,json=dict(error="Offline"))
            route.fulfill(json=account)
        def pair(route):
            phone.update(paired=True,activeTokens=1)
            route.fulfill(json=dict(pairingCode="VC1234", token="vcc_sample",expiresAt="2099-01-01T00:00:00Z",
                                    companionUrl="/?view=companion"))
        def revoke(route):
            phone.update(paired=False,activeTokens=0)
            route.fulfill(json=dict(revokedCount=1))
        posts = self.settings_fixture({
            "/api/github/status": github,
            "/api/github/repos":dict(repos=[dict(fullName="sample/project",private=True,defaultBranch="main")]),
            "/api/companion/status":phone,
            "/api/companion/pair":pair, "/api/companion/revoke":revoke,
            "/api/companion/overview":dict(projects=[],threads=[],triage=[],artifacts=[],quotas={})})
        self.settings_open("github")
        expect(p.get_by_test_id("github-connect-btn")).to_be_visible()
        account.update(unavailable=True)
        self.action("gh-refresh-status").click()
        expect(p.get_by_test_id("github-settings")).to_contain_text("status unavailable")
        expect(p.get_by_test_id("github-connect-btn")).to_have_count(0)
        account.update(unavailable=False,state="needs_sign_in")
        self.action("gh-refresh-status").click()
        expect(p.get_by_test_id("github-signin-btn")).to_be_visible()
        account.update(state="connected",login="sample")
        self.action("gh-refresh-status").click()
        expect(p.locator("#gh-repo-list")).to_contain_text("sample/project")
        p.locator("#gh-repo-search").fill("none")
        expect(p.locator("#gh-repo-list")).to_contain_text("No repositories match")
        self.assertFalse(any(path.startswith("/api/github/") for path,_ in posts))
        self.action("sec-jump",'[data-sec="companion"]').click()
        expect(p.get_by_test_id("companion-settings")).to_contain_text("No active phone links")
        expect(p.get_by_test_id("companion-revoke")).to_be_hidden()
        p.get_by_test_id("companion-pair-btn").click()
        expect(p.get_by_test_id("companion-pairing-code")).to_have_text("VC1234")
        expect(p.locator("#cmp-link")).to_have_attribute("type","password")
        expect(p.get_by_test_id("companion-settings")).to_contain_text("1 active link")
        self.action("settings-close").click()
        self.settings_open("companion")
        expect(p.locator("#cmp-link")).to_have_count(0)
        p.get_by_test_id("companion-revoke").click()
        p.locator("[data-no]").click()
        self.assertFalse(any(path.endswith("/revoke") for path,_ in posts))
        p.get_by_test_id("companion-revoke").click()
        p.locator("[data-yes]").click()
        expect(p.get_by_test_id("companion-revoke")).to_be_hidden()
        self.assertEqual([path for path,_ in posts if path.endswith("/revoke")],["/api/companion/revoke"])

    def test_settings_cli_scope_and_custom_model_access(self):
        p = self.page
        entries=[]
        def access(route):
            req=route.request
            if req.method=="PUT":
                data=req.post_data_json
                entries[0][data["scope"]+"Rule"] = dict(mode=data["mode"],models=data["models"])
                return route.fulfill(json=dict(ok=True))
            route.fulfill(json=dict(provider="codex",model="alpha",entries=entries))
        def create(route):
            entries.append(dict(id="project:Blender",name="Blender",kind="custom",source="This project",
                                state="blocked",detail="No assignment",fingerprint="fixture",transport="Local command",
                                compatibleProviders=["codex","agy","claude"]))
            route.fulfill(json=dict(ok=True,id="project:Blender"))
        posts=self.settings_fixture({"/api/extensions/access":access,"/api/extensions/access/custom":create})
        self.settings_open("connectors")
        self.action("access-add").click()
        p.locator("#access-name").fill("Blender")
        p.locator("#access-command").fill("uvx")
        p.locator("#access-args").fill("blender-mcp")
        self.action("access-create").click()
        expect(p.locator("#access-scope")).to_have_value("project")
        expect(p.locator("#access-scope option")).to_have_count(1)
        p.locator("#access-rule").select_option("selected")
        self.action("access-save").click()
        expect(p.locator("#toasts")).to_contain_text("Select at least one model")
        self.assertFalse(any(path=="/api/extensions/access" for path,_ in posts))
        expect(p.locator('[data-access-model^="local:"]')).to_have_count(0)
        for item in ["codex:alpha","agy:gamma"]:
            p.locator(f'[data-access-model="{item}"]').check()
        self.action("access-save").click()
        expect(p.locator("#access-rule")).to_have_count(0)
        self.assertIn(("/api/extensions/access",dict(id="project:Blender",scope="project",projectId="one",
                       fingerprint="fixture",mode="selected",models=["codex:alpha","agy:gamma"])),posts)
        self.action("settings-close").click()
        for scope in ["project","global"]:
            if scope=="global":
                self.action("ext-close").click()
                self.action("new-chat").click()
            if not self.action("open-ext",'[data-tab="access"]').is_visible():
                self.action("toggle-ext").click()
            self.action("open-ext",'[data-tab="access"]').click()
            self.action("ext-tab",'[data-tab="inherit"]').click()
            expect(self.action("ext-toggle",'[data-sv="cliInheritance.strictMcpConfig"]')).to_be_disabled()
            with p.expect_response(lambda reply: reply.url.endswith("/api/settings/"+scope)):
                self.action("ext-toggle",'[data-sv="cliInheritance.codex"]').click()
            self.assertIn(("/api/settings/"+scope,dict(projectId="one" if scope=="project" else None,
                                                       values={"cliInheritance.codex":True})),posts)

    def test_settings_voice_routes_speaker_keyboard_speed_and_private_key(self):
        p = self.page
        self.mute_devices()
        cfg = dict(provider="openai_realtime", enabled=True, speaker="coral", duplex=True, speed=1,
                   localWhisperUrl="http://127.0.0.1:8178", localPiperUrl="http://127.0.0.1:5000",
                   keychainConfigured=dict(gemini_live=True, local_whisper_piper=True))
        status = dict(config=cfg, state=dict(active=False, sessionState="idle", sessionId=None))
        def config(route):
            update = route.request.post_data_json
            if update.get("speaker") == "echo":
                return route.fulfill(status=503, json=dict(error="No speaker change"))
            cfg.update(update)
            route.fulfill(json=status)
        def catalog(route):
            provider = parse_qs(urlsplit(route.request.url).query)["provider"][0]
            names = {"openai_realtime":["coral","alloy","echo"], "gemini_live":["Kore","Puck"],
                     "xai_realtime":["eve","ara"], "local_whisper_piper":["en_US-amy-medium"]}
            options = [dict(id=n,name=n,gender="",languageCode="en-US",accent="",style="",classic=True)
                       for n in names[provider]]
            if provider == "gemini_live":
                options.extend(dict(id=f"Regional-{i}",name=f"Regional {i}",languageCode="es-MX",
                                    accent="Mexico",style="",gender="",classic=False) for i in range(41))
            route.fulfill(json=dict(provider=provider,model="sample",source="live_api",voices=options))
        def save_key(route):
            data = route.request.post_data_json
            self.assertEqual((data["scope"],data["projectId"]),("global",None))
            if data["value"] == "sample-rejected":
                return route.fulfill(status=500,json=dict(error="sample-rejected"))
            cfg["keychainConfigured"]["openai_realtime"] = True
            route.fulfill(json=dict(ok=True))
        posts = self.settings_fixture({"/api/voice/status":status, "/api/voice/config":config,
                                       "/api/voice/voices":catalog,
                                       "/api/vault/secrets/OPENAI_API_KEY":save_key})
        self.settings_open("voice")
        pane = p.get_by_test_id("voice-settings")
        selected = p.get_by_test_id("voice-provider-openai_realtime")
        key = pane.locator("#voice-inline-key")
        speaker = p.get_by_test_id("voice-speaker")
        expect(selected).to_have_attribute("aria-checked","true")
        expect(key).to_have_attribute("type","password")
        expect(pane).to_contain_text("Browser speech")
        selected.click()
        expect(speaker).to_have_value("coral")
        self.assertEqual([],posts)
        key.fill("sample-private")
        self.assertNotIn("sample-private",pane.inner_html())
        self.action("sec-jump",'[data-sec="general"]').click()
        self.action("sec-jump",'[data-sec="voice"]').click()
        expect(key).to_have_value("")
        key.fill("sample-rejected")
        key.press("Enter")
        expect(pane.get_by_role("alert")).to_contain_text("Couldn’t save")
        self.assertNotIn("sample-rejected",pane.inner_text())
        key.fill("sample-accepted")
        key.press("Enter")
        expect(key).to_have_count(0)
        expect(pane).to_contain_text("processes your audio in the cloud")
        speaker.select_option("alloy")
        expect(pane.locator(".sv-signature strong")).to_have_text("alloy")
        speaker.select_option("echo")
        expect(speaker).to_have_value("alloy")
        speed = p.get_by_test_id("voice-speed")
        speed.press("End")
        expect(pane.locator("#voice-speed-val")).to_have_text("1.75×")
        p.wait_for_function('document.activeElement.id === "sv-speed"')
        with p.expect_response("**/api/voice/config"):
            speed.press("Home")
        expect(speed).to_have_attribute("aria-valuetext","0.75×")
        selected.press("ArrowUp")
        expect(p.get_by_test_id("voice-provider-gemini_live")).to_be_focused()
        p.get_by_test_id("voice-lang-filter").click()
        pane.locator('[data-act="voice-lang-pick"][data-lang="es-MX"]').click()
        pane.locator("#voice-search").fill("not-in-list")
        expect(speaker).to_contain_text("No matching voices")
        pane.locator("#voice-search").fill("Regional 27")
        pane.locator('[data-act="voice-pick"][data-v="Regional-27"]').click()
        expect(pane.locator(".sv-signature strong")).to_have_text("Regional 27")
        p.get_by_test_id("voice-provider-gemini_live").press("End")
        expect(pane.get_by_label("Local Whisper address")).to_be_visible()
        expect(pane).to_contain_text("on this computer")
        self.assertEqual([0,0], p.evaluate("[grants.length,recStarts]"))
        self.assertFalse(any(path.startswith("/api/voice/session") for path,_ in posts))
        self.assertEqual([1.75,.75],[body["speed"] for path,body in posts if path == "/api/voice/config" and "speed" in body])
        for width,height in [(390,844),(844,390),(1030,790)]:
            p.set_viewport_size(dict(width=width,height=height))
            self.assertTrue(pane.evaluate("el => el.scrollWidth <= el.clientWidth + 1"))
            expect(pane.get_by_role("button",name="Open voice")).to_be_visible()

    def test_voice_device_check_permission_late_grant_tone_and_close(self):
        # A synthetic analyser and oscillator. The test never touches real devices.
        self.mute_devices()
        p = self.page
        p.add_init_script("""
          window.checks = []; window.ended = 0;
          window.AudioContext = class {
            constructor() { this.state = 'running'; this.destination = {}; this.currentTime=0; }
            createMediaStreamSource() { return {connect(a){if (!a.getFloatTimeDomainData) throw Error("input routed out");}}; }
            createAnalyser() {return { getFloatTimeDomainData(a){ a.fill(.125); } }; }
            createGain() {return {gain:{ setValueAtTime(){}, linearRampToValueAtTime(){} }, connect(){}};}
            createOscillator() { return {frequency:{}, connect(){}, start(){checks.push("tone")},stop(){this.onended()}}; }
            close() { window.ended++; return Promise.resolve(); }
          };
        """)
        cfg = dict(provider="openai_realtime", enabled=True, speaker="coral", duplex=True, speed=1,
                   keychainConfigured={}, localWhisperReady=False, localVoiceSource="built_in")
        posts = self.settings_fixture({"/api/voice/status":dict(config=cfg,state=dict(active=False))})
        self.settings_open("voice")
        panel = p.get_by_test_id("voice-readiness")
        panel.locator("summary").press("Enter")
        test = self.action("voice-device-test")
        stop = self.action("voice-device-stop")
        expect(panel).to_contain_text("never saves or sends audio")
        self.assertEqual([0,0], p.evaluate("[grants.length,recStarts]"))
        test.press("Enter")
        p.wait_for_function("grants.length === 1")
        expect(stop).to_be_focused()
        stop.press("Enter")
        p.evaluate("grants.shift()()")
        p.wait_for_function("trackStops === 1")
        expect(test).to_be_focused()
        p.evaluate("""() => {navigator.mediaDevices.getUserMedia=async()=>{throw new DOMException('blocked','NotAllowedError')}}""")
        test.click()
        expect(panel.get_by_role("status")).to_contain_text("desktop app access")
        self.action("voice-device-tone").click()
        expect(panel.get_by_role("status")).to_contain_text("Tone finished")
        self.assertEqual(["tone"],p.evaluate("checks"))
        p.evaluate("""() => {navigator.mediaDevices.getUserMedia=async()=>({
          active:true, getTracks:()=>[{stop:()=>window.trackStops++}] })}""")
        test.click()
        expect(panel.get_by_role("status")).to_contain_text("Sound detected")
        self.assertEqual(.5,panel.locator("meter").evaluate("m=>m.value"))
        self.action("sec-jump",'[data-sec="general"]').click()
        p.wait_for_function("trackStops === 2")
        self.action("sec-jump",'[data-sec="voice"]').click()
        if not panel.evaluate("d=>d.open"): panel.locator("summary").click()
        test.click()
        expect(panel.locator("meter")).to_be_visible()
        panel.locator("summary").press("Enter")
        p.wait_for_function("trackStops === 3")
        panel.locator("summary").click()
        test.click()
        expect(panel.locator("meter")).to_be_visible()
        self.action("settings-close").click()
        p.wait_for_function("trackStops === 4")
        self.assertEqual([6,0],p.evaluate("[ended,recStarts]"))
        self.assertFalse(posts)

    def test_voice_pack_no_key_install_verify_remove_and_read_switch(self):
        self.mute_devices()
        p = self.page
        cfg = dict(provider="gemini_live", enabled=True, speaker="Kore", duplex=True, speed=1, keychainConfigured={},
                   localVoiceSource="built_in",localPackSpeaker="af_heart",localKokoroSpeaker="bf_emma", localTtsEngine="kokoro",
                   localWhisperReady=False,localKokoroReady=False,localOnlyDictation=True,readRepliesAfterDictation=False)
        packs = {n:dict(installed=False,ready=False,license="Sample license",requires="Python",downloadBytes=140000000,
                      detail="Pack missing") for n in ("whisper","kokoro")}
        packs["voices"]=[dict(id=name,label=name,language="en-US") for name in ("af_heart","af_bella")]
        status = dict(config=cfg,state=dict(active=False, sessionState="idle",sessionId=None))
        def pack(route):
            if route.request.method == "POST":
                req = route.request.post_data_json
                name = req["pack"]
                ready = req["action"] != "remove"
                cfg["local"+name.title()+"Ready"] = ready
                packs[name].update(installed=ready,ready=ready,detail="Ready" if ready else "Pack missing")
            route.fulfill(json=packs)
        def update(route):
            cfg.update(route.request.post_data_json)
            route.fulfill(json=status)
        posts=self.settings_fixture({"/api/voice/packs":pack, "/api/voice/status":status,"/api/voice/config":update})
        self.choose("a")
        self.action("dictate").click()
        expect(p.locator("#toasts")).to_contain_text("microphone stayed off")
        self.settings_open("voice")
        pane=p.get_by_test_id("voice-settings")
        expect(pane).to_contain_text("Whisper + Kokoro")
        expect(pane.locator("#voice-inline-key")).to_have_attribute("type","password")
        read=self.action("voice-read-dictation")
        expect(read).to_have_attribute("aria-checked","false")
        read.press("Space")
        expect(read).to_have_attribute("aria-checked","true")
        setup=pane.locator("[data-for-voice]")
        if not setup.evaluate("d=>d.open"): setup.locator("summary").click()
        expect(setup).to_contain_text("Local servers → Piper")
        install = pane.get_by_role("button",name="Install Whisper")
        install.click()
        expect(p.locator(".overlay-bg")).to_contain_text("140 MB")
        expect(p.locator(".overlay-bg")).to_contain_text("Sample license")
        p.locator(".overlay-bg [data-no]").click()
        self.assertEqual([("/api/voice/config",dict(readRepliesAfterDictation=True))],posts)
        for name in ("Whisper","Kokoro"):
            pane.get_by_role("button",name="Install "+name).click()
            p.locator(".overlay-bg [data-yes]").click()
            expect(p.get_by_test_id("voice-pack-"+name.lower())).to_contain_text("Ready on this computer")
        with p.expect_request(lambda r: r.method=="POST" and r.url.endswith("/voice/packs")):
            pane.get_by_role("button",name="Verify Whisper").click()
        pane.locator('[data-vcfg="localPackSpeaker"]').select_option("af_bella")
        expect(pane.locator('[data-vcfg="localPackSpeaker"]')).to_have_value("af_bella")
        pane.get_by_role("button",name="Remove Whisper").click()
        p.locator(".overlay-bg [data-yes]").click()
        expect(p.get_by_test_id("voice-pack-whisper")).to_contain_text("Not installed")
        self.assertEqual(["install","install","verify","remove"],[b["action"] for url,b in posts if url.endswith("packs")])
        source=pane.locator('[data-vcfg="localVoiceSource"]')
        source.select_option("http")
        expect(pane.locator('[data-vcfg="localKokoroSpeaker"]')).to_have_value("bf_emma")
        source.select_option("built_in")
        expect(pane.locator('[data-vcfg="localPackSpeaker"]')).to_have_value("af_bella")
        self.assertEqual(posts[-1],("/api/voice/config",dict(localVoiceSource="built_in",localTtsEngine="kokoro")))
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))
        self.assertFalse(any(url.endswith("/start") or "vault" in url for url,_ in posts))


    def test_voice_duet_reads_only_the_dictated_runs_final_answer(self):
        self.simulated_audio()
        p=self.page
        p.add_init_script("""
          window.stopped=[]; window.Audio=class {
            play(){window.currentClip=this; playback.push(this.playbackRate); return Promise.resolve();}
            pause(){stopped.push(this.playbackRate)}
          };
        """)
        requests=[]
        self.command_fixture(requests,voice_config=dict(localVoiceSource="built_in",
            localWhisperReady=True,localKokoroReady=True,readRepliesAfterDictation=True,speed=1.25))
        p.route("**/voice/transcribe?engine=whisper",lambda route: route.fulfill(json={"text":"Speak first."}))
        pending=[]
        p.route("**/voice/synthesize", lambda route: pending.append(route))
        runs=[]
        messages=self.command_messages["first"]=[]
        def run(route):
            if route.request.method=="POST":
                key=str(len(runs))
                msg=dict(id="msg"+key,threadId="first",role="assistant",kind="chat",content="Final answer "+key)
                row=dict(id="run"+key,threadId="first",status="completed",gear="Quick",
                         outputText="partial output",toolEvents=[dict(detail="tool secret",name="read")],
                         finalMessageId=msg["id"])
                runs.append(row)
                messages.extend([msg,dict(id="other"+key,threadId="first",role="assistant",
                                          kind="tool",content="Never read a tool result")])
                return route.fulfill(json=dict(run=row))
            route.fulfill(json=dict(runs=runs))
        p.route("**/threads/first/runs",run)

        def dictate():
            mic=self.action("dictate")
            mic.click()
            p.wait_for_function("grants.length===1")
            p.evaluate("grants.shift()()")
            expect(mic).to_have_attribute("aria-pressed","true")
            p.evaluate("feedAudio(4800)")
            with p.expect_request("**/voice/transcribe?engine=whisper") as wav:
                mic.click()
            self.assertTrue(wav.value.post_data_json["localOnly"] and wav.value.post_data_json["builtIn"])
            expect(self.prompt).to_have_value("Speak first.")

        def send():
            with p.expect_response("**/threads/first/messages"):
                self.action("send").click()
            expect(self.prompt).to_have_value("")

        dictate()
        self.prompt.press("End")
        self.prompt.press_sequentially(" Add a typed detail.")
        send()
        self.wait_for_routes(pending,1)
        audio=pending.pop()
        self.assertEqual(audio.request.post_data_json,dict(text="Final answer 0",engine="built_in",builtIn=True))
        audio.fulfill(json=dict(wavBase64="AAAA",engine="kokoro",speaker="af_heart"))
        p.wait_for_function("playback.length===1")
        self.assertEqual([1.25],p.evaluate("playback"))
        self.action("duet-stop").click()
        expect(self.action("duet-stop")).to_be_hidden()
        self.assertEqual([1.25],p.evaluate("stopped"))
        self.prompt.fill("Typed only")
        send()
        dictate()
        self.prompt.fill("A complete typed replacement")
        send()
        self.assertFalse(pending)
        dictate()
        send()
        self.wait_for_routes(pending,1)
        self.choose("second")
        self.choose("first")
        with p.expect_response("**/voice/synthesize"):
            pending.pop().fulfill(json=dict(wavBase64="AAAA",engine="kokoro",speaker="af_heart"))
        expect(self.action("duet-stop")).to_be_hidden()
        self.assertEqual([1.25],p.evaluate("playback"))
        self.assertEqual(0,p.evaluate("recStarts"))
        self.assertFalse(pending)

    def test_voice_missing_local_input_and_browser_consent(self):
        requests=[]
        p=self.page
        self.command_fixture(requests,voice_config=dict(localWhisperReady=False,localVoiceSource="built_in",
                                                      localOnlyDictation=True))
        def start(sid):
            with p.expect_request("**/voice/session/start"):
                p.locator("#mic-btn").click()
            self.voice_status["state"] = dict(active=True, sessionState="listening", sessionId=sid)
            self.voice_status["bridge"]=dict(transport="browser_fallback",ready=False,sampleRate=24000)
            self.wait_for_routes(self.pending_starts, 1)
            self.pending_starts.pop().fulfill(json=self.voice_status)
            expect(p.locator(".voice-note")).to_be_visible()
        start("no-key-local")
        expect(self.action("voice-fallback-consent")).to_have_count(0)
        expect(p.locator(".voice-note")).to_contain_text("Set up local speech")
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))
        with p.expect_response("**/voice/session/stop"): self.action("voice-stop").click()
        self.voice_status["config"].update(provider="gemini_live",keychainConfigured=dict(openai_realtime=True))
        start("no-key-cloud")
        expect(p.locator(".voice-note")).to_contain_text("online recognition")
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))
        self.action("voice-fallback-consent").click()
        p.wait_for_function("recStarts===1")
        p.evaluate("lastRec.onerror({error:'network'})")
        expect(p.locator(".voice-note")).to_contain_text("Browser speech is unavailable")
        self.assertEqual([0,1],p.evaluate("[grants.length,recStarts]"))
        self.assertFalse(any(path.endswith("/transcribe") for path,_ in requests))


    def test_voice_duet_stream_final_once_after_mute_and_in_place_edit(self):
        p = self.page
        self.simulated_audio()
        self.command_fixture([],voice_config=dict(localWhisperReady=True,localKokoroReady=True,
            localVoiceSource="built_in",readRepliesAfterDictation=True,speed=1.5))
        self.voice_status["bridge"].update(transport="local_whisper_kokoro_pack")
        with p.expect_request("**/voice/session/start"):
            p.locator("#mic-btn").click()
        self.voice_status["state"]=dict(active=True,sessionState="listening",sessionId="test-local")
        self.wait_for_routes(self.pending_starts, 1)
        self.pending_starts.pop().fulfill(json=self.voice_status)
        p.wait_for_function("grants.length===1")
        p.evaluate("grants.shift()()")
        p.wait_for_function("!!window.processor && !!window.voiceSocket?.onmessage")
        self.action("voice-mute").click()
        self.action("voice-mute-mic").click()
        p.evaluate("""() => {
            voiceSocket.onmessage({data:new Int16Array(24000).buffer});
            voiceSocket.onmessage({data:JSON.stringify({type:'voice.tts_audio',audioBase64:'AAAA'})});
        }""")
        self.assertEqual([[],1],p.evaluate("[playback,trackStops]"))
        with p.expect_response("**/voice/session/stop"):
            self.action("voice-stop").click()
        expect(p.locator("#voice-dock")).to_be_hidden()
        mic=self.action("dictate")
        mic.click()
        p.wait_for_function("grants.length===1")
        p.evaluate("grants.shift()()")
        expect(mic).to_have_attribute("aria-pressed","true")
        p.evaluate("feedAudio(4800)")
        with p.expect_request("**/voice/transcribe?engine=whisper"): mic.click()
        self.pending_audio.pop().fulfill(json={"text":"Please count to four."})
        expect(self.prompt).to_have_value("Please count to four.")
        self.prompt.press("End")
        for _ in range(5): self.prompt.press("Backspace")
        self.prompt.press_sequentially("three.")
        reads=[]
        def say(route):
            reads.append(route.request.post_data_json)
            route.fulfill(json=dict(wavBase64="AAAA",speaker="af_heart",engine="kokoro"))
        p.route("**/voice/synthesize",say)
        run=dict(id="r-v",threadId="first",gear="Quick",status="running",outputText="temporary")
        def reply(route):
            if route.request.method=="GET":
                return route.fulfill(json=dict(runs=[run]))
            self.assertEqual(route.request.post_data_json["content"],"Please count to three.")
            route.fulfill(json=dict(run=run))
        p.route("**/threads/first/runs",reply)
        self.action("send").click()
        expect(self.prompt).to_have_value("")
        def event(kind, **kwargs):
            p.evaluate("data=>eventSocket.onmessage({data:JSON.stringify(data)})",
                       dict(type=kind,runId="r-v",threadId="first",**kwargs))
        event("run.delta",text="partial answer")
        event("run.tool",name="read",status="completed",detail="tool output")
        self.assertEqual([],reads)
        run.update(status="completed",finalMessageId="done")
        self.command_messages["first"]=[dict(id="done",threadId="first",role="assistant",kind="chat",content="One, two, three.")]
        event("run.completed", messageId="done")
        p.wait_for_function("playback.length===1")
        event("run.completed", messageId="done")
        with p.expect_response("**/threads/first/messages"): event("thread.updated")
        self.assertEqual([dict(text="One, two, three.",engine="built_in",builtIn=True)], reads)
        self.assertEqual([["audio",1.5]],p.evaluate("playback"))
        self.action("duet-stop").click()
        self.assertEqual(0,p.evaluate("recStarts"))

    def test_voice_pending_dictation_preserves_later_edit_and_late_grant(self):
        p=self.page
        self.simulated_audio()
        self.command_fixture([],voice_config=dict(localWhisperReady=True, localVoiceSource="built_in"))
        self.prompt.fill("Existing note")
        mic=self.action("dictate")
        mic.click()
        p.wait_for_function("grants.length===1")
        mic.click()
        p.evaluate("grants.shift()()")
        p.wait_for_function("trackStops===1")
        self.assertFalse(self.pending_audio)
        mic.click()
        p.wait_for_function("grants.length===1")
        p.evaluate("grants.shift()()")
        expect(mic).to_have_attribute("aria-pressed","true")
        p.evaluate("feedAudio(4800)")
        with p.expect_request("**/voice/transcribe?engine=whisper"):
            mic.click()
        expect(mic).to_have_attribute("aria-busy","true")
        self.prompt.fill("Revised while waiting")
        with p.expect_response("**/voice/transcribe?engine=whisper"):
            self.pending_audio.pop().fulfill(json=dict(text="Do not append"))
        expect(mic).not_to_have_attribute("aria-busy","true")
        expect(self.prompt).to_have_value("Revised while waiting")
        self.assertEqual([0,2],p.evaluate("[recStarts,trackStops]"))


    def test_windows_voice_checklist_is_offline_and_labels_rehearsals(self):
        import json
        p=self.page
        requests=[]
        p.on("request",lambda r: requests.append(r.url))
        p.set_content(Path(__file__).with_name("windows-voice.html").read_text(encoding="utf-8"))
        expect(p.locator("#steps select")).to_have_count(25)
        expect(p.locator("#totals")).to_contain_text("hardware unverified")
        p.locator("#idle").select_option("passed")
        p.locator("#tone").select_option("skipped")
        expect(p.locator("#basis")).to_be_disabled()
        with p.expect_download() as capture: p.locator("#save").click()
        report=json.loads(capture.value.path().read_text(encoding="utf-8"))
        self.assertEqual(set(report),{"schema","scope","recordedAt","results"})
        self.assertEqual(report["scope"],"rehearsal")
        self.assertEqual(report["results"]["idle"],"passed")
        self.assertEqual(report["results"]["tone"],"skipped")
        self.assertEqual(report["results"]["cloud"],"pending")
        self.assertEqual(len(report["results"]),25)
        self.assertFalse(any(url.startswith(("http:","https:","wss:")) for url in requests))
        p.set_viewport_size(dict(width=390,height=844))
        self.assertTrue(p.evaluate("document.documentElement.scrollWidth<=innerWidth"))


    def start_voice_wireframe(self, requests, *, blank=False, ack=True, fail_preview=False, local_ready=True):
        # The simulated server provides the final intent, local transcript and
        # rendered HTML. The call, PCM handoff, routing and board are production UI.
        p=self.page
        self.simulated_audio()
        provider="local_whisper_piper" if local_ready else "openai_realtime"
        self.command_fixture(requests,thread_provider="local",voice_config=dict(
            provider=provider,keychainConfigured={provider:True},localWhisperReady=local_ready,
            localVoiceSource="built_in",localTtsEngine="kokoro"))
        self.voice_status["bridge"]["transport"]="local_whisper_kokoro_pack" if local_ready else "openai_realtime_ws"
        project,copy=("default","main") if blank else ("one","copy")
        model="claude-sonnet-4-6" if blank else "local:mock"  # Empty-provider fixture's new-chat default.
        if blank:
            with p.expect_response("**/api/settings"):
                self.action("new-chat").click()
            expect(p.locator('[data-thread-item].active')).to_have_count(0)
        with p.expect_request("**/voice/session/start"):
            p.locator("#mic-btn").click()
        self.voice_status["state"]=dict(active=True,sessionState="listening",sessionId="fixture")
        self.wait_for_routes(self.pending_starts, 1)
        self.pending_starts.pop().fulfill(json=self.voice_status)
        p.wait_for_function("grants.length === 1")
        p.evaluate("grants.shift()()")
        p.wait_for_function("!!window.processor && !!window.voiceSocket?.onmessage")
        p.evaluate("""autoAck => {
          window.sent=[];
          window.receive = frame=>voiceSocket.onmessage({data:JSON.stringify(frame)});
          window.ack = msg=>receive({type:'voice.review_note',sessionId:msg.sessionId,
            requestId:msg.requestId,phase:msg.type.endsWith('_start')?'ready':msg.type.endsWith('_end')?'ended':'canceled'});
          voiceSocket.onopen?.({});
          voiceSocket.send=data=>{
            if(typeof data!=='string'){sent.push({type:'pcm'});return}
            const msg=JSON.parse(data);sent.push(msg);
            if(msg.type.startsWith('review_note_') && autoAck)queueMicrotask(()=>ack(msg));
          };
          let offset=0;
          const now=performance.now.bind(performance);
          performance.now=()=>now()+offset;
          window.speakChange=()=>{
            feedAudio(4800);offset+=900;
            processor.onaudioprocess({inputBuffer:{getChannelData:()=>new Float32Array(1600)}});
          };
        }""", ack)
        thread="created" if blank else "first"
        if blank:
            self.threads.append(dict(self.threads[0],id=thread,title="Landing page",
                                     projectId=project,worktree=copy,model=model,provider="claude"))
        self.revisions=[]
        versions=[]
        def revise(route):
            body=route.request.post_data_json
            self.revisions.append(body)
            n=len(self.revisions)
            title='<h1 style="font:500 46px Georgia;letter-spacing:-2px">A slower weekend.</h1>'
            photo='<div style="height:145px;background:linear-gradient(156deg,#e0e2da 50%,#a0ac99 50%,#5f735b);border-radius:10px"></div>'
            content=('<body style="margin:7%;background:#f8f8f4;color:#172b23;font:16px Arial">'
                     '<b>FIELD &amp; FERN</b><hr style="margin:21px 0 34px;border:0;border-top:'
                     + ('1px' if n>2 else '4px')+' solid #355542">'
                     + (photo+title if n==1 else title+photo)
                     + '<p>Explore quiet stays close to nature.</p></body>')
            art=dict(id="landing",projectId=project,threadId=thread,version=n,source="voice",pageCount=1,worktree=copy,
                     status="pending",title="Landing page",kind="html",content=content)
            versions.insert(0,art)
            route.fulfill(json={"artifact":art})
        p.route("**/api/review/revise",revise)
        p.route("**/api/artifacts*",lambda r:r.fulfill(json={"artifacts":versions[:1]}))
        p.route("**/api/artifacts/landing/versions*",lambda r:r.fulfill(json={"versions":versions,"decisions":[]}))
        def render(route):
            if fail_preview:
                return route.fulfill(status=404,json={"error":"Preview unavailable"})
            revision=int(urlsplit(route.request.url).path.split("/")[-3])
            route.fulfill(json=next(v for v in versions if v["version"]==revision))
        p.route("**/api/artifacts/landing/versions/*/pages/1",render)
        p.route("**/api/review/comments*",lambda r:r.fulfill(json={"comments":[]}))
        self.create_frame=dict(type="voice.dispatch",sessionId="fixture",threadId=thread,
            clientAction=dict(type="review_create",prompt="Create a wireframe for my landing page",
                projectId=project,threadId=thread,sessionId="fixture",model=model,
                provider="claude" if blank else "local",worktree=copy,requestId="create-landing"))
        p.evaluate("""f=>{
          receive({...f,interim:true});
          receive({...f,type:'voice.reply',text:'Preparing a draft.'});
          receive({...f,clientAction:{...f.clientAction,projectId:'other'}});
          receive(f);receive(f);
        }""",self.create_frame)
        expect(p.locator("#review-board")).to_be_visible()
        expect(p.locator("#rb-body")).to_be_visible()
        self.assertEqual(len(self.revisions),1)
        self.assertEqual(self.revisions[0]["instruction"],"Create a wireframe for my landing page")
        if ack and not fail_preview and local_ready:
            expect(p.locator(".rb-voice-status")).to_contain_text("Listening locally")
        if local_ready:
            self.assertEqual([0,0,0],p.evaluate("[grants.length,trackStops,recStarts]"))

    def voice_change(self,text=None):
        self.page.evaluate("speakChange()")
        self.wait_for_routes(self.pending_audio,1)
        route=self.pending_audio.pop()
        self.assertIn("?engine=whisper",route.request.url)
        self.assertTrue(route.request.post_data_json["localOnly"])
        if text is None:
            return route
        route.fulfill(json={"text":text})

    def test_voice_hands_free_wireframe_version_area_and_pause(self):
        requests=[]
        self.start_voice_wireframe(requests)
        p=self.page
        status=p.locator(".rb-voice-status")
        self.voice_change("Move the headline above the photo.")
        expect(status).to_contain_text("v2")
        self.action("board-region").click()
        p.locator(".rb-hit").click(position={"x":80,"y":75})
        expect(status).to_contain_text("Listening locally")
        self.voice_change("Make this edge thinner.")
        expect(status).to_contain_text("v3")
        self.assertEqual([r.get("expectedVersion") for r in self.revisions],[None,1,2])
        self.assertEqual(len({r["requestId"] for r in self.revisions}),3)
        note=p.evaluate("sent.find(x=>x.type==='review_note_start').requestId")
        for body in self.revisions[1:]:
            self.assertEqual(body["provider"],"local")
            self.assertEqual((body["noteRequestId"],body["artifactId"],body["threadId"],
                              body["model"],body["worktree"],body["projectId"]),
                             (note,"landing","first","local:mock","copy","one"))
        self.assertEqual(len(self.revisions[2]["anchor"]["region"]),4)
        self.assertEqual([0,0,0],p.evaluate("[grants.length,trackStops,recStarts]"))
        self.voice_change("Approve it.")
        expect(status).to_contain_text("No change sent")
        self.voice_change("Pause review")
        expect(status).to_contain_text("paused")
        self.assertEqual(1,p.evaluate("trackStops"))
        self.assertEqual(3,len(self.revisions))
        self.assertFalse(p.evaluate("sent.some(x=>['audio_commit','pcm','dispatch'].includes(x.type))"))
        self.assertFalse(any(path.endswith(("/runs","/dispatch","/decisions")) for path,_ in requests))

    def test_voice_review_no_whisper_mutes_without_cloud_fallback(self):
        requests=[]
        self.start_voice_wireframe(requests,local_ready=False)
        p=self.page
        expect(p.locator(".rb-voice-status")).to_contain_text("Set up Whisper")
        p.evaluate("speakChange()")
        expect(p.locator("#rb-body")).to_be_editable()
        self.assertEqual([0,1,0],p.evaluate("[grants.length,trackStops,recStarts]"))
        self.assertFalse(self.pending_audio)
        self.assertFalse(p.evaluate("sent.some(x=>['pcm','audio_commit','audio_transcript'].includes(x.type))"))
        self.assertEqual(len(self.revisions),1)

    def test_voice_review_failed_preview_cannot_receive_speech(self):
        requests=[]
        self.start_voice_wireframe(requests,fail_preview=True)
        p=self.page
        expect(p.locator(".rb-voice-status")).to_contain_text("until the preview loads")
        expect(p.locator(".rb-canvas iframe")).to_have_count(0)
        p.evaluate("speakChange()")
        self.action("board-voice-pause").click()
        expect(p.locator(".rb-voice-status")).to_contain_text("paused")
        self.assertEqual([0,1,0],p.evaluate("[grants.length,trackStops,recStarts]"))
        self.assertFalse(self.pending_audio)
        self.assertFalse(p.evaluate("sent.some(x=>x.type==='pcm')"))
        self.assertEqual(len(self.revisions),1)

    def test_voice_review_rejects_stale_phrase_and_saves_no_draft(self):
        requests=[]
        self.start_voice_wireframe(requests)
        p=self.page
        field=p.locator("#rb-body")
        route=self.voice_change()
        self.action("board-region").click()
        p.locator(".rb-hit").click()
        route.fulfill(json={"text":"Make this thinner."})
        expect(p.locator(".rb-voice-status")).to_contain_text("target changed")
        self.action("board-mic").click()
        expect(p.locator(".rb-voice-status")).to_contain_text("Listening locally for “")
        route=self.voice_change()
        field.fill("My later typed note")
        route.fulfill(json={"text":"Overwrite the draft."})
        expect(p.locator(".rb-voice-status")).to_contain_text("muted")
        expect(field).to_have_value("My later typed note")
        self.assertEqual(len(self.revisions),1)
        self.assertEqual([0,1,0],p.evaluate("[grants.length,trackStops,recStarts]"))
        self.assertFalse(any(path.endswith(("/runs","/dispatch","/comments")) for path,_ in requests))

    def test_voice_review_waits_for_ack_and_adopts_new_home(self):
        requests=[]
        self.start_voice_wireframe(requests,blank=True,ack=False)
        p=self.page
        expect(p.locator('[data-thread-item="created"].active')).to_be_attached()
        p.evaluate("""()=>{
          window.pauseMsg=sent.find(x=>x.type==='review_note_start');
          ack({...pauseMsg,requestId:'other'});speakChange();
        }""")
        self.assertFalse(self.pending_audio)
        self.assertFalse(p.evaluate("sent.some(x=>x.type==='pcm')"))
        p.evaluate("ack(pauseMsg)")
        expect(p.locator(".rb-voice-status")).to_contain_text("Listening locally")
        self.voice_change("Move the headline above the photo.")
        expect(p.locator(".rb-voice-status")).to_contain_text("v2")
        revision=self.revisions[-1]
        self.assertEqual((revision["threadId"],revision["projectId"],revision["worktree"],
                          revision["model"],revision["provider"]),
                         ("created","default","main","claude-sonnet-4-6","claude"))
        self.action("board-replace").click()
        expect(p.locator(".rb-voice-status")).to_contain_text("Listening locally for “")
        self.voice_change("Make this line thinner.")
        expect(p.locator("#rb-body")).to_have_value("Make this line thinner.")
        self.assertEqual(2,len(self.revisions))
        self.assertEqual([0,1,0],p.evaluate("[grants.length,trackStops,recStarts]"))


    def test_voice_open_is_idle_and_demo_never_listens(self):
        self.mute_devices()
        self.demo()
        p = self.page
        self.action("nav", '[data-view="settings"]').click()
        self.action("sec-jump", '[data-sec="voice"]').click()
        self.action("voice-open").click()
        expect(p.locator("#voice-dock")).to_have_attribute("data-active", "false")
        expect(self.action("voice-start")).to_be_focused()
        self.action("voice-start").click()
        expect(p.locator("#voice-dock")).to_have_attribute("data-active", "true")
        expect(self.action("voice-mute-mic")).to_be_disabled()
        self.action("voice-stop").click()
        expect(p.locator("#voice-dock")).to_be_hidden()
        self.assertEqual([0, 0], p.evaluate("[grants.length, recStarts]"))

    def command_fixture(self, requests, *, voice_config=None, thread_provider=None):
        p = self.page
        self.mute_devices()
        self.threads = [dict(id=key, projectId="one", title=key, gear="Quick", model="local:mock",
                             shieldMode="Balanced", effort="medium", worktree="copy")
                        for key in ("first", "second")]
        if thread_provider:
            for thread in self.threads:
                thread["provider"]=thread_provider
        self.pending_starts = []
        self.pending_audio = []
        self.command_messages = {}
        self.saved = []
        self.voice_status = dict(
            config=dict(enabled=True, provider="local_whisper_piper", speaker="Local", duplex=True,
                        speed=1, keychainConfigured={"local_whisper_piper": True}),
            state=dict(active=False, sessionState="idle", sessionId=None),
            bridge=dict(transport="local_whisper_piper_http", ready=True, sampleRate=24000),
        )
        self.voice_status["config"].update(voice_config or {})
        replies = {
            "/api/health": {"ok": True}, "/api/projects": {"projects": [dict(id="one", name="One")]},
            "/api/threads": {"threads": self.threads}, "/api/commands": {"commands": []},
            "/api/providers": {"providers": []}, "/api/settings": {"effective": {}},
            "/api/work/triage": {"items": []}, "/api/artifacts": {"artifacts": []},
            "/api/voice/status": self.voice_status, "/api/schedules": {"schedules": self.saved},
        }

        def api(route):
            path = urlsplit(route.request.url).path
            if route.request.method != "GET":
                body = route.request.post_data_json
                requests.append((path, body))
                if path == "/api/voice/session/start":
                    self.pending_starts.append(route)
                    return
                if path == "/api/voice/session/stop":
                    self.voice_status["state"] = dict(active=False, sessionState="idle", sessionId=None)
                    return route.fulfill(json=self.voice_status)
                if path == "/api/voice/transcribe":
                    self.pending_audio.append(route)
                    return
                if path == "/api/voice/config":
                    self.voice_status["config"].update(body)
                    return route.fulfill(json=self.voice_status)
                if path == "/api/voice/dispatch":
                    return route.fulfill(json=dict(action="client_action", spokenResponse="Ready for review",
                                                  clientAction={"type": "inspect_screen"}))
                if path.endswith("/runs"):
                    return route.fulfill(status=202, json={"run": {
                        "id": "voice-run", "threadId": path.split("/")[-2], "status": "running"}})
                if path == "/api/commands/execute":
                    cmd = body["input"]
                    if cmd == "/boost":
                        self.threads[0]["effort"] = "max"
                        action = dict(type="set_effort", effort="max")
                    elif cmd in ("/clear", "/resume first"):
                        if cmd == "/clear":
                            self.threads.append(dict(self.threads[1], id="clean", title="Clean"))
                        target = "clean" if cmd == "/clear" else "first"
                        action = dict(type="select_thread", projectId="one", threadId=target)
                    elif cmd == "/loop":
                        action = dict(type="open_view", view="schedules", section="loop")
                    elif cmd == "/browser localhost:4177/docs":
                        action = dict(type="open_tab", tab="Browser", address="http://localhost:4177/docs")
                    elif cmd == "/flow Check the layout":
                        self.threads[0]["gear"] = "VectoFlow"
                        return route.fulfill(json=dict(ok=True, kind="mode_changed", message="Mode selected",
                            uiAction=dict(type="set_gear", gear="VectoFlow"), data={"draft": "Check the layout"}))
                    elif cmd == "!echo review":
                        kind = "shell_result" if body.get("shellConfirmed") else "shell_confirmation_required"
                        return route.fulfill(json=dict(ok=True, message="echo review", kind=kind))
                    elif cmd == "/model offline":
                        return route.abort()
                    else:
                        return route.fulfill(status=400, json={"error": "Unknown command"})
                    return route.fulfill(json=dict(ok=True, message="Done", uiAction=action))
                if path == "/api/schedules":
                    saved = dict(body, id="sch_test", kind="cron", runCount=0, intervalSecs=0)
                    self.saved.append(saved)
                    return route.fulfill(status=201, json={"schedule": saved})
                if path == "/api/schedules/sch_test/action":
                    timer = dict(nextRunAt="2099-01-01T00:00:00Z", remaining=3, model="local:mock")
                    replies["/api/schedules"]["activity"] = {"sch_test": dict(timer=timer, history=[])}
                    return route.fulfill(json={"timer": timer, "owner": "fixture"})
            if path.endswith("/worktrees"):
                return route.fulfill(json={"worktrees": [dict(name="copy", branch="copy", isMain=False)]})
            if path.endswith("/messages"):
                return route.fulfill(json={"messages": self.command_messages.get(path.split("/")[-2], [])})
            if path.endswith("/runs"):
                return route.fulfill(json={"runs": []})
            if path in replies:
                return route.fulfill(json=replies[path])
            route.fulfill(status=404, json={"error": "Unavailable in fixture"})

        p.route("**/api/**", api)
        p.goto(self.url)
        expect(p.locator("#engine-pill")).to_have_text("engine on")
        self.choose("first")

    def simulated_audio(self):
        # Exercise production PCM encoding with synthetic samples only.
        self.page.add_init_script("""
          window.playback = [];
          window.Audio = class {
            play() { playback.push(['audio', this.playbackRate]); return Promise.resolve(); }
            pause() {}
          };
          window.AudioContext = class {
            constructor() { this.sampleRate = 16000; this.state = 'running'; this.destination = {}; this.currentTime=0; }
            createBuffer(_, length, rate) {
              return {duration:length/rate, getChannelData:() => new Float32Array(length)};
            }
            createBufferSource() {
              return {playbackRate:{value:1}, connect(){}, disconnect(){}, stop(){},
                start(at) { playback.push(['pcm',this.playbackRate.value,at]); }};
            }
            createMediaStreamSource() { return { connect(){}, disconnect(){} }; }
            createScriptProcessor() { return window.processor = { connect(){}, disconnect(){} }; }
            createGain() { return { gain:{value:0}, connect(){} }; }
            close() { this.state = 'closed'; }
          };
          window.feedAudio = n => window.processor.onaudioprocess({
            inputBuffer: {getChannelData: () => new Float32Array(n).fill(.1)}
          });
        """)

    def start_simulated_call(self, requests, *, coordinator=False):
        self.simulated_audio()
        self.command_fixture(requests, voice_config=dict(provider="openai_realtime",workspaceCoordinator=True,
            speaker="coral",keychainConfigured=dict(openai_realtime=True)) if coordinator else None)
        if coordinator:
            self.voice_status["bridge"]["transport"]="openai_realtime_ws"
        with self.page.expect_request("**/voice/session/start"):
            self.page.locator("#mic-btn").click()
        self.voice_status["state"] = dict(active=True, sessionState="listening", sessionId="fixture")
        self.wait_for_routes(self.pending_starts, 1)
        self.pending_starts.pop().fulfill(json=self.voice_status)
        self.page.wait_for_function("grants.length === 1")
        self.page.evaluate("grants.shift()()")
        self.page.wait_for_function("!!window.processor && !!window.voiceSocket?.onmessage")

    def test_live_coordinator_navigation_preserves_draft_and_rejects_stale_controls(self):
        requests=[]
        self.start_simulated_call(requests, coordinator=True)
        p=self.page
        p.evaluate("""() => {
          window.receipts = [];
          voiceSocket.send = data => {
            if (typeof data === "string" && JSON.parse(data).type === "workspace_result")
              receipts.push(JSON.parse(data));
          };
        }""")
        def tool(name,**args):
            rid=str(p.evaluate("receipts.length"))
            p.evaluate("m=>voiceSocket.onmessage({data:JSON.stringify(m)})",dict(
                type="voice.control",sessionId="fixture",requestId=rid,tool="workspace_"+name,args=args))
            p.wait_for_function("id=>receipts.at(-1)?.requestId===id",arg=rid,timeout=7000)
            return p.evaluate("receipts.at(-1).result")
        self.prompt.evaluate("""e=>{e.value='Private draft'; e.dispatchEvent(new Event('input',{bubbles:true}));}""")
        status=tool("controls")
        self.assertNotIn("Private draft",str(status))
        self.assertTrue(status["controls"])
        stale=status["controls"][0]["handle"]
        self.assertEqual("requested",tool("view",view="security")["status"])
        expect(p.locator("#project-checks h1")).to_have_text("Security")
        self.assertEqual("unavailable",tool("use",handle=stale)["status"])
        tabs=tool("controls",query="findings")["controls"]
        self.assertEqual(len(tabs),1)
        self.assertEqual("requested",tool("use",handle=tabs[0]["handle"])["status"])
        self.assertEqual("unavailable",tool("use",handle=tabs[0]["handle"])["status"])
        expect(p.locator('.ck-tabs [aria-pressed=true]')).to_have_text("Findings")
        self.assertEqual([],tool("controls",query="approve")["controls"])
        self.assertEqual("requested",tool("view",view="settings")["status"])
        expect(p.locator("#settings-layer")).to_be_visible()
        self.assertEqual("requested",tool("view",view="chat")["status"])
        self.assertEqual("unavailable",tool("open_thread",threadId="missing")["status"])
        self.assertEqual("opened",tool("open_thread",threadId="second")["status"])
        self.assertEqual("opened",tool("open_thread",threadId="first")["status"])
        expect(self.prompt).to_have_value("Private draft")
        self.assertFalse(any(path.endswith("/runs") for path,_ in requests))

    def test_voice_playback_applies_actual_rate_without_touching_capture(self):
        p = self.page
        requests = []
        p.add_init_script("""
            window.SpeechSynthesisUtterance = class { constructor(text) {this.text=text;} };
            Object.defineProperty(window, "speechSynthesis", {value: {
                getVoices: () => [
                    {name:"Cloud",lang:"en-US",localService:false},
                    {name:"Local",lang:"en-US",localService:true},
                    {name:"Ryan",lang:"en-US",localService:true}
                ],
                cancel(){}, speak(u){window.playback.push(["device",u.voice.name,u.rate]);}
            }});
        """)
        self.start_simulated_call(requests)
        p.route("**/api/voice/voices?*", lambda route: route.fulfill(json={
            "provider":"local_whisper_piper", "source":"builtin", "languages":["en-US"],
            "voices":[dict(id=name,name=name,classic=True,languageCode="en-US",style="",gender="",accent="")
                      for name in ("Local", "Ryan")]
        }))
        p.get_by_test_id("voice-speed-btn").click()
        p.get_by_role("radio",name="Ryan",exact=True).check()
        p.get_by_test_id("voice-speed-slider").press("End")
        with p.expect_response("**/voice/config"):
            self.action("voice-speed-set").click()
        expect(p.get_by_test_id("voice-speed-popover")).to_have_count(0)
        self.assertEqual([dict(speed=1.75, speaker="Ryan", sessionId="fixture",
                               expectedProvider="local_whisper_piper")],
                         [b for path,b in requests if path.endswith("/voice/config")])
        p.evaluate("""() => {
            voiceSocket.onmessage({data:new Int16Array(24000).buffer});
            voiceSocket.onmessage({data:JSON.stringify({type:"voice.audio_pcm",dataBase64:"AAAA"})});
            voiceSocket.onmessage({data:JSON.stringify({type:"voice.tts_audio",audioBase64:"AAAA"})});
            voiceSocket.onmessage({data:JSON.stringify({type:"voice.tts_audio",text:"Synthetic test"})});
        }""")
        played = p.evaluate("playback")
        self.assertEqual([["pcm",1.75],["pcm",1.75],["audio",1.75],["device","Ryan",1.75]],
                         [evt[:2] if evt[0]=="pcm" else evt for evt in played])
        self.assertAlmostEqual(played[1][2] - played[0][2], 1/1.75)
        self.assertEqual([1,0,0,0], p.evaluate("[voiceSocket.readyState, grants.length, recStarts, trackStops]"))
        self.assertEqual(["/api/voice/session/start"], [path for path,_ in requests if "/session/" in path])

    def test_voice_provider_change_stops_old_capture(self):
        posts=[]
        self.start_simulated_call(posts)
        self.action("nav", '[data-view="settings"]').click()
        self.action("sec-jump", '[data-sec="voice"]').click()
        switch=self.action("voice-provider", '[data-v="openai_realtime"]')
        switch.click()
        self.page.locator(".overlay-bg [data-no]").click()
        self.assertEqual([1,0],self.page.evaluate("[voiceSocket.readyState, trackStops]"))
        self.assertFalse(any(url.endswith(("/stop","/config")) for url,_ in posts))
        switch.click()
        with self.page.expect_response("**/voice/config"):
            self.page.locator(".overlay-bg [data-yes]").click()
        self.assertEqual(["/api/voice/session/stop","/api/voice/config"],[url for url,_ in posts if url.endswith(("/stop","/config"))])
        self.page.wait_for_function("trackStops === 1")
        self.assertEqual("openai_realtime", self.voice_status["config"]["provider"])
        self.assertEqual([3, 0, 0], self.page.evaluate("[voiceSocket.readyState, grants.length, recStarts]"))

    def start_manual_voice(self, *, browser=False):
        requests = []
        p = self.page
        self.simulated_audio()
        self.command_fixture(requests, voice_config=dict(duplex=False))
        if browser:
            self.voice_status["config"].update(provider="gemini_live", keychainConfigured={})
            self.voice_status["bridge"].update(transport="browser_fallback", ready=False)
        with p.expect_request("**/voice/session/start"):
            p.locator("#mic-btn").click()
        self.voice_status["state"] = dict(active=True, sessionState="listening", sessionId="manual")
        self.wait_for_routes(self.pending_starts, 1)
        self.pending_starts.pop().fulfill(json=self.voice_status)
        p.wait_for_function("!!window.voiceSocket?.onmessage")
        self.assertEqual([0, 0], p.evaluate("[grants.length, recStarts]"))
        expect(p.get_by_test_id("voice-mute-mic")).to_have_attribute("aria-pressed", "true")
        p.evaluate("""() => {
          window.sent = [];
          voiceSocket.send = data => sent.push(typeof data === "string" ? JSON.parse(data) : {type:"pcm"});
        }""")
        return requests

    def install_synthetic_utterance(self):
        # Advance only the PCM detector's clock. Never touch the real microphone.
        self.page.evaluate("""() => {
          window.utterance = (node=processor) => {
            let time = performance.now();
            const feed = amplitude => node.onaudioprocess({inputBuffer: {
              getChannelData: () => new Float32Array(1600).fill(amplitude)
            }});
            Object.defineProperty(performance, "now", {configurable:true, value:()=>time});
            try {
              feed(.1);
              time += 1000;
              feed(0);
            } finally { delete performance.now; }
          };
        }""")

    def test_manual_voice_pcm_remutes_after_one_utterance(self):
        requests = self.start_manual_voice()
        p = self.page
        mic = p.get_by_test_id("voice-mute-mic")
        self.install_synthetic_utterance()
        mic.click()
        p.wait_for_function("grants.length === 1")
        p.evaluate("grants.shift()()")
        p.wait_for_function("!!window.processor")
        p.evaluate("() => {window.oldProcessor=processor; utterance(); utterance();}")
        self.assertEqual(["pcm","pcm","audio_commit"], p.evaluate("sent.map(x => x.type)"))
        self.assertEqual(["first","manual",1], p.evaluate("[sent[2].threadId,sent[2].target.sessionId,trackStops]"))
        expect(mic).to_have_attribute("aria-pressed", "true")
        # Start another turn explicitly. Late buffers from the first stay dead.
        mic.click()
        p.wait_for_function("grants.length === 1")
        p.evaluate("grants.shift()()")
        p.wait_for_function("processor !== oldProcessor")
        p.evaluate("() => {utterance(oldProcessor); feedAudio(1600)}")
        mic.click()
        p.evaluate("utterance()")
        self.assertEqual(["pcm","pcm","audio_commit","pcm","audio_commit"], p.evaluate("sent.map(x => x.type)"))
        self.assertEqual([2,0,0], p.evaluate("[trackStops,grants.length,recStarts]"))
        self.assertFalse(any(path.endswith("/dispatch") for path,_ in requests))

    def test_manual_voice_browser_one_final_without_restart(self):
        requests = self.start_manual_voice(browser=True)
        p = self.page
        self.action("toggle-lang").click()
        mic = p.get_by_test_id("voice-mute-mic")
        mic.click()
        self.action("voice-fallback-consent").click()
        p.wait_for_function("recStarts === 1")
        p.evaluate("""() => {
          window.recResult = (text, final=true) => ({0:{transcript:text}, isFinal:final});
          window.firstResult = lastRec.onresult;
          window.firstEnd = lastRec.onend;
          firstResult({resultIndex:0, results:[recResult("Sta",false)]});
        }""")
        self.assertEqual([], p.evaluate("sent"))
        expect(mic).to_have_attribute("aria-pressed", "false")
        p.evaluate("""() => {
          firstResult({resultIndex:0, results:[recResult("Status"),recResult("Another request")]});
          firstResult({resultIndex:0, results:[recResult("Replay")]});
          firstEnd();
        }""")
        self.assertEqual([["audio_transcript","Status","manual"]],
                         p.evaluate("sent.map(x=>[x.type,x.text,x.target?.sessionId])"))
        self.assertEqual([1,False,"es-ES"], p.evaluate("[recStarts,lastRec.continuous,lastRec.lang]"))
        expect(mic).to_have_attribute("aria-pressed", "true")
        mic.click()
        self.action("voice-fallback-consent").click()
        p.wait_for_function("recStarts === 2")
        p.evaluate("""() => {
          firstResult({resultIndex:0,results:[recResult("Late replay")]});
          firstEnd();
          lastRec.onresult({resultIndex:0, results:[recResult("Summary")]});
        }""")
        self.assertEqual(["Status","Summary"], p.evaluate("sent.filter(x=>x.type==='audio_transcript').map(x=>x.text)"))
        self.assertEqual([2,0], p.evaluate("[recStarts,grants.length]"))
        expect(mic).to_have_attribute("aria-pressed", "true")
        self.assertFalse(any(path.endswith("/dispatch") for path,_ in requests))

    def test_voice_duplex_allows_second_pcm_utterance(self):
        self.start_simulated_call([])
        self.install_synthetic_utterance()
        p = self.page
        p.evaluate("""() => {
          window.commits=0;
          voiceSocket.send=data=>{ if(typeof data==="string" && JSON.parse(data).type==="audio_commit") commits++; };
          utterance(); utterance();
        }""")
        self.assertEqual([2,0,0], p.evaluate("[commits,trackStops,grants.length]"))
        expect(p.get_by_test_id("voice-mute-mic")).to_have_attribute("aria-pressed", "false")

    def test_manual_voice_settings_describe_one_turn_in_both_languages(self):
        self.command_fixture([], voice_config=dict(duplex=False))
        p = self.page
        self.action("nav", '[data-view="settings"]').click()
        self.action("sec-jump", '[data-sec="voice"]').click()
        def switch_language():
            # The language switch is in the sidebar behind the Settings overlay.
            self.action("settings-close").click()
            self.action("toggle-lang").click()
            self.action("nav", '[data-view="settings"]').click()
            self.action("sec-jump", '[data-sec="voice"]').click()

        option = p.get_by_test_id("voice-duplex-setting")
        expect(option).to_have_attribute("aria-checked", "false")
        expect(p.locator("#sv-hands")).to_contain_text("one turn at a time")
        switch_language()
        expect(option).to_have_attribute("aria-label", "Dúplex manos libres")
        expect(p.get_by_text("Conversación con manos libres", exact=True)).to_be_visible()
        expect(p.locator("#sv-hands")).to_contain_text("un turno a la vez")
        switch_language()
        expect(p.locator("#sv-hands")).to_contain_text("one turn at a time")
        self.assertEqual([0,0], p.evaluate("[grants.length,recStarts]"))

    def test_voice_duplex_off_stops_current_capture(self):
        self.start_simulated_call([])
        self.action("nav", '[data-view="settings"]').click()
        self.action("sec-jump", '[data-sec="voice"]').click()
        with self.page.expect_response("**/voice/config"):
            self.action("voice-duplex-setting").click()
        self.page.wait_for_function("trackStops === 1")
        self.assertFalse(self.voice_status["config"]["duplex"])
        self.assertEqual([1, 0, 0], self.page.evaluate("[voiceSocket.readyState, grants.length, recStarts]"))

    def test_team_goal_mic_uses_local_audio_and_preserves_edits(self):
        requests = []
        p = self.page
        self.simulated_audio()
        self.command_fixture(requests, voice_config=dict(localWhisperReady=True, localVoiceSource="built_in"))
        p.locator("#gear-btn").click()
        self.action("pick-gear", '[data-id="VectoHive"]').click()
        goal = p.locator("#fleet-goal")
        mic = p.locator(".spoken-field:has(#fleet-goal) .field-mic")
        expect(mic).to_have_accessible_name("Dictate · Team goal")

        def record():
            mic.click()
            p.wait_for_function("grants.length===1")
            p.evaluate("grants.shift()()")
            expect(mic).to_have_accessible_name("Finish dictation")
            p.evaluate("feedAudio(4800)")
            with p.expect_request("**/voice/transcribe?engine=whisper") as request:
                mic.click()
            self.assertTrue(request.value.post_data_json["localOnly"])
            expect(mic).to_have_attribute("aria-busy", "true")

        goal.fill("Fix signup.")
        record()
        self.pending_audio.pop().fulfill(json={"text":"Test phones."})
        expect(goal).to_have_value("Fix signup. Test phones.")
        expect(mic).to_have_accessible_name("Dictate · Team goal")
        record()
        goal.fill("Only tablets.")
        with p.expect_response("**/voice/transcribe?engine=whisper"):
            self.pending_audio.pop().fulfill(json={"text":"Old transcript"})
        expect(goal).to_have_value("Only tablets.")
        expect(mic).to_have_accessible_name("Dictate · Team goal")
        record()
        self.choose("second")
        with p.expect_response("**/voice/transcribe?engine=whisper"):
            self.pending_audio.pop().fulfill(json={"text":"Never here"})
        expect(self.prompt).to_have_value("")
        self.assertFalse(any(path.endswith("/runs") or "/fleet/" in path for path,_ in requests))

    def test_schedule_field_dictates_without_saving(self):
        requests = []
        p = self.page
        self.command_fixture(requests,voice_config=dict(provider="openai_realtime", localOnlyDictation=False))
        self.prompt.fill("/loop")
        self.action("send").click()
        expect(p.locator("#loop-int")).to_be_visible()
        if not p.locator("#sch-prompt").is_visible():
            self.action("sch-new").click()
        field = p.locator("#sch-prompt")
        mic = p.locator(".spoken-field:has(#sch-prompt) .field-mic")
        field.fill("Review changes.")
        mic.click()
        p.wait_for_function("recStarts===1")
        p.evaluate("lastRec.onresult({resultIndex:0, results:[Object.assign([{transcript:'Summarize failures.'}],{isFinal:true})]})")
        expect(field).to_have_value("Review changes. Summarize failures.")
        mic.click()
        self.assertTrue(p.evaluate("lastRec.stopped"))
        self.assertFalse(any(path.startswith("/api/schedules") for path,_ in requests))

    def test_private_field_never_calls_online_recognition(self):
        p = self.page
        self.mute_devices()
        self.simulated_audio()
        pending=[]
        posts=self.settings_fixture({
            "/api/passwords/status":dict(unlocked=True,count=0),
            "/api/passwords":dict(entries=[]),
            "/api/voice/status":dict(config=dict(provider="openai_realtime",localOnlyDictation=False,
                localVoiceSource="built_in",localWhisperReady=True),state=dict(active=False)),
            "/api/voice/transcribe":lambda route: pending.append(route),
        })
        self.settings_open("vault")
        self.action("vp-import-open").click()
        mic=p.locator(".spoken-field:has(#vp-csv-text) .field-mic")
        expect(mic).to_have_accessible_name("Dictate locally · CSV logins")
        mic.click()
        p.wait_for_function("grants.length===1")
        p.evaluate("grants.shift()()")
        expect(mic).to_have_attribute("aria-pressed","true")
        p.evaluate("feedAudio(4800)")
        with p.expect_request("**/voice/transcribe?engine=whisper") as request:
            mic.click()
        self.assertTrue(request.value.post_data_json["localOnly"])
        self.assertEqual(p.evaluate("recStarts"),0)
        self.action("vp-import-cancel").click()
        with p.expect_response("**/voice/transcribe?engine=whisper"):
            pending.pop().fulfill(json={"text":"A discarded note"})
        self.action("vp-import-open").click()
        expect(p.locator("#vp-csv-text")).to_have_value("")
        self.assertFalse(any(path.startswith("/api/passwords") for path,_ in posts))

    def test_team_goal_model_proposal_and_message_menu(self):
        p = self.page
        _, calls, posts, routes = self.fleet_fixture()
        def answer(t, key, value):
            return dict(id=key, threadId=t, role="assistant", kind="chat", content=value)
        proposal="[Team goal](vectocode://fleet)\n\nFix signup on phones. Test keyboard access."
        routes["/api/threads/a/messages"] = dict(messages=[answer("a","prior","Review the header."),answer("a","goal",proposal)])
        routes["/api/threads/b/messages"] = dict(messages=[dict(id="user",threadId="b",role="user",kind="chat",content=proposal)])
        self.choose("a")
        goal = p.locator("#fleet-goal")
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        expect(goal).to_have_value("Fix signup on phones. Test keyboard access.")
        goal.fill("Keep this goal.")
        self.prompt.fill("Separate chat draft")
        self.action("thread-navigate",'[data-target="fleet"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("Replace the team goal?")
        p.locator("[data-no]").click()
        expect(goal).to_have_value("Keep this goal.")
        p.locator('[data-message="prior"] [data-act="message-more"]').click()
        self.action("message-goal").click()
        p.locator("[data-yes]").click()
        expect(goal).to_have_value("Review the header.")
        expect(self.prompt).to_have_value("Separate chat draft")
        self.choose("b")
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        expect(goal).to_have_value("")
        self.assertFalse(calls)
        self.assertFalse(any(path.endswith("/runs") or "/fleet/" in path for path,_ in posts))

    def test_dictation_pcm_checks_length_field_and_valid_result(self):
        requests = []
        self.simulated_audio()
        self.command_fixture(requests)
        p = self.page
        p.evaluate("window.SpeechRecognition = window.webkitSpeechRecognition = undefined")
        btn = p.locator("#dictate-btn")
        self.prompt.fill("Existing text")

        def record(count):
            btn.click()
            p.wait_for_function("grants.length === 1")
            p.evaluate("grants.shift()()")
            expect(btn).to_have_attribute("aria-pressed", "true")
            p.evaluate("feedAudio(" + str(count) + ")")
            btn.click()
            expect(btn).to_have_attribute("aria-pressed", "false")

        record(1600)
        expect(self.prompt).to_have_value("Existing text")
        self.assertFalse(self.pending_audio)
        with p.expect_request("**/voice/transcribe?engine=local") as captured:
            record(3200)
        self.assertTrue(captured.value.post_data_json["localOnly"])
        self.choose("second")
        self.prompt.fill("Second draft")
        with p.expect_response("**/voice/transcribe?engine=local"):
            self.pending_audio.pop().fulfill(json={"text": "stale result"})
        expect(self.prompt).to_have_value("Second draft")
        self.choose("first")
        expect(self.prompt).to_have_value("Existing text")
        with p.expect_request("**/voice/transcribe?engine=local"):
            record(4800)
        self.pending_audio.pop().fulfill(json={"text": "fresh result"})
        expect(self.prompt).to_have_value("Existing text fresh result")
        self.assertEqual([0, 3], p.evaluate("[recStarts, trackStops]"))
        self.assertFalse(any(path.endswith("/runs") for path, _ in requests))

    def test_dictation_discard_detaches_recognition(self):
        self.command_fixture([],voice_config=dict(provider="openai_realtime", localOnlyDictation=False))
        self.prompt.fill("Keep this")
        self.page.locator("#dictate-btn").click()
        self.page.wait_for_function("recStarts === 1")
        self.page.evaluate("() => { window.stale = lastRec.onresult; }")
        self.choose("second")
        self.assertEqual([True, True, True], self.page.evaluate(
            "[lastRec.stopped, lastRec.onresult === null, lastRec.onerror === null]"))
        self.page.evaluate("stale({resultIndex:0,results:[[{transcript:'obsolete'}]]})")
        expect(self.prompt).to_have_value("")
        self.choose("first")
        expect(self.prompt).to_have_value("Keep this")

    def test_voice_actions_wait_for_consent_and_use_one_original_chat(self):
        requests = []
        self.start_simulated_call(requests)
        p = self.page

        def receive(kind, action):
            p.evaluate("frame => voiceSocket.onmessage({data:JSON.stringify(frame)})",
                       dict(type=kind, clientAction=action, threadId="first", text="Prepared"))

        p.locator("#voice-in").fill("Inspect my screen")
        with p.expect_response("**/voice/dispatch"):
            self.action("voice-send").click()
        inspect = self.action("brw-inspect-pc")
        expect(inspect).to_have_attribute("aria-pressed", "false")
        target = next(body["target"] for path, body in requests if path.endswith("/dispatch"))
        self.assertEqual(dict(sessionId="fixture", worktree="copy", model="local:mock",
                              effort="medium", shieldMode="Balanced"), target)
        receive("voice.dispatch", dict(type="open_browser", url="https://example.com"))
        expect(p.locator("#brw-url")).to_have_value("https://example.com/")
        receive("voice.dispatch", dict(type="open_browser", url="ftp://other.example.net"))
        expect(p.locator("#brw-url")).to_have_value("https://example.com/")
        self.assertFalse(any("/inspect" in path or "/browser/live" in path for path, _ in requests))
        self.choose("second")
        action = dict(type="run_thread", threadId="first", prompt="Check the recovery message")
        receive("voice.reply", action)
        receive("voice.dispatch", dict(action, threadId="second"))
        with p.expect_response("**/threads/first/runs"):
            receive("voice.dispatch", action)
        self.assertEqual([("/api/threads/first/runs", {"content":action["prompt"],"mentions":[]})],
                         [(path, body) for path, body in requests if path.endswith("/runs")])
        expect(p.locator('[data-thread-item="second"].active')).to_be_visible()

    def test_voice_transcript_loads_selected_session(self):
        self.command_fixture([])
        p = self.page
        self.command_messages["second"] = [dict(id="recap", threadId="second", role="system",
            kind="voice_transcript", createdAt="2026-01-02T12:00:00Z", meta=dict(sessionId="voice-test"))]
        self.choose("second")
        p.route("**/voice/sessions/voice-test/transcript", lambda route: route.fulfill(json={
            "transcriptCard":{"sessionId":"voice-test","turns":[{"role":"user","text":"Specific saved turn"}]}}))
        with p.expect_request("**/voice/sessions/voice-test/transcript"):
            self.action("open-transcript").click()
        expect(p.locator('[data-testid="voice-transcript-panel"]')).to_contain_text("Specific saved turn")

    def test_command_address_and_mode_are_drafts(self):
        requests = []
        self.command_fixture(requests)
        for text in ("/browser localhost:4177/docs", "/flow Check the layout"):
            self.prompt.fill(text)
            with self.page.expect_response("**/commands/execute"):
                self.action("send").click()
            if text.startswith("/browser"):
                expect(self.page.locator("#brw-url")).to_have_value("http://localhost:4177/docs")
        expect(self.prompt).to_have_value("Check the layout")
        self.assertFalse(any(path.endswith("/runs") or "/browser/live" in path for path,_ in requests))

    def test_voice_late_start_permission_and_repeated_end(self):
        requests = []
        self.command_fixture(requests)
        p = self.page
        call = lambda sid: dict(self.voice_status, state=dict(active=True, sessionState="listening", sessionId=sid))
        with p.expect_request("**/voice/session/start"):
            p.locator("#mic-btn").click()
        self.choose("second")
        with p.expect_response("**/voice/session/stop"):
            self.wait_for_routes(self.pending_starts, 1)
            self.pending_starts.pop().fulfill(json=call("old"))
        self.assertEqual(requests[-1][1]["sessionId"], "old")
        self.assertEqual(0, p.evaluate("grants.length"))
        with p.expect_request("**/voice/session/start") as started:
            p.locator("#mic-btn").click()
        self.assertEqual(started.value.post_data_json["threadId"], "second")
        expect(self.action("voice-close")).to_be_visible()
        self.wait_for_routes(self.pending_starts, 1)
        self.pending_starts.pop().fulfill(json=call("current"))
        p.wait_for_function("grants.length === 1")
        with p.expect_response("**/voice/session/stop"):
            p.evaluate("""() => {
                const end = document.querySelector('#voice-dock [data-act="voice-stop"]');
                end.click(); end.click(); grants.shift()();
            }""")
        p.wait_for_function("trackStops === 1")
        expect(p.locator("#voice-dock")).to_be_hidden()
        self.assertEqual(["old", "current"], [b["sessionId"] for url, b in requests if url.endswith("/stop")])
        self.assertEqual(0, p.evaluate("recStarts"))

    def test_commands_scope_offline_and_schedule_consent(self):
        requests = []
        self.command_fixture(requests)
        p = self.page

        def send(text):
            self.prompt.fill(text)
            with p.expect_request("**/commands/execute"):
                self.action("send").click()

        send("/boost")
        expect(self.prompt).to_have_value("")
        expect(p.locator("#model-btn")).to_contain_text("Max")
        send("/clear")
        expect(p.locator('[data-thread-item="clean"].active')).to_be_visible()
        expect(p.locator("#worktree-label")).to_contain_text("copy")
        send("/resume first")
        expect(p.locator('[data-thread-item="first"].active')).to_be_visible()
        send("/model offline")
        expect(p.locator(".toasts")).to_contain_text("Disconnected")
        expect(self.prompt).to_have_value("/model offline")
        send("!echo review")
        p.locator("[data-no]").click()
        expect(self.prompt).to_have_value("!echo review")
        self.assertFalse(requests[-1][1]["shellConfirmed"])
        send("!echo review")
        p.locator("[data-yes]").click()
        expect(self.prompt).to_have_value("")
        self.assertTrue(requests[-1][1]["shellConfirmed"])
        send("/loop")
        expect(p.locator("#loop-int")).to_be_focused()
        self.assertTrue(all(path == "/api/commands/execute" for path, _ in requests))
        self.action("sch-create").click()
        row = p.locator('[data-schedule="sch_test"]')
        expect(row).to_contain_text("Paused")
        self.assertFalse(self.saved[0]["enabled"])
        self.assertEqual("copy", self.saved[0]["worktree"])
        self.action("sch-toggle").click()
        p.locator("[data-no]").click()
        self.assertFalse(any(path.endswith("/action") for path, _ in requests))
        self.action("sch-toggle").click()
        p.locator("[data-yes]").click()
        expect(row).to_contain_text("Timer on")
        start = next(body for path, body in requests if body.get("action") == "start")
        self.assertEqual(start["expected"], self.saved[0])
        self.assertTrue(start["confirmed"])

    def test_keyboard_and_attention(self):
        self.demo()
        p = self.page
        self.prompt.fill("Keep this draft")
        p.keyboard.press("Shift+Tab")
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield", "Balanced")
        expect(p.locator("#worktree-btn")).to_be_focused()
        p.locator("#shield-btn").click()
        expect(p.locator("#menu-shield .cur")).to_be_focused()
        p.keyboard.press("ArrowDown")
        p.keyboard.press("Enter")
        expect(p.locator("[data-no]")).to_be_focused()
        p.keyboard.press("Escape")
        expect(p.locator("#shield-btn")).to_be_focused()
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield", "Balanced")
        expect(self.action("open-attention")).to_contain_text("All projects")
        expect(p.locator(".wk-bucket").first).to_contain_text("This project")
        self.action("open-attention").click()
        expect(p.locator('[data-act="jump-to-attention"]')).to_have_count(2)
        p.keyboard.press("Escape")
        expect(self.action("open-attention")).to_be_focused()
        self.action("nav", '[data-view="settings"]').click()
        rail = p.locator(".settings-rail [data-act=sec-jump]")
        expect(rail.first).to_be_visible()
        icons = rail.evaluate_all("""rows => Object.fromEntries(rows.map(row =>
            [row.dataset.sec, row.querySelector('svg path')?.getAttribute('d')]))""")
        self.assertTrue(icons["voice"] and icons["providers"])
        self.assertNotEqual(icons["voice"], icons["providers"])
        self.assertEqual(icons["providers"], p.locator('#sidebar .sb-link[data-sec="providers"] svg path').get_attribute("d"))
        p.locator("#settings-search").fill("model")
        p.keyboard.press("Control+k")
        p.keyboard.press("Escape")
        expect(p.locator("#settings-search")).to_be_focused()
        p.keyboard.press("Escape")
        expect(self.prompt).to_be_focused()
        expect(self.prompt).to_have_value("Keep this draft")
        p.keyboard.press("Control+k")
        p.locator("#pal-q").fill("Review")
        expect(p.locator("#pal-list .sel .ell").first).to_have_text("Review")
        p.keyboard.press("Enter")
        expect(self.action("rp-tab", '[data-tab="outputs"]')).to_be_focused()
        p.keyboard.press("ArrowLeft")
        expect(self.action("rp-tab", '[data-tab="context"]')).to_be_focused()
        self.action("toggle-lang").click()
        expect(p.locator("html")).to_have_attribute("lang", "es")
        p.keyboard.press("Control+k")
        p.locator("#pal-q").fill("Revisar")
        expect(p.locator("#pal-list .sel .ell").first).to_have_text("Revisar")
        p.keyboard.press("Enter")
        expect(self.action("rp-tab", '[data-tab="outputs"]')).to_have_attribute("aria-selected", "true")
        expect(self.prompt).to_have_value("Keep this draft")

    def test_draft_handoff_and_running_thread(self):
        self.demo()
        p = self.page
        self.choose("thr_d1")
        self.prompt.fill("First private note")
        self.prompt.evaluate("el => el.setSelectionRange(2, 7)")
        self.choose("thr_d2")
        expect(self.prompt).to_have_value("")
        self.prompt.fill("@README")
        self.action("pick-mention").click()
        self.prompt.fill("Second private note")
        self.action("send").click()
        expect(p.locator("#toasts")).to_contain_text("only accept text")
        expect(self.prompt).to_have_value("Second private note")
        expect(p.locator("#env-chips")).to_contain_text("README")
        p.reload()
        expect(self.prompt).to_have_value("Second private note")
        expect(p.locator("#env-chips")).to_contain_text("README")
        snapshot = p.evaluate("JSON.stringify([localStorage, sessionStorage, history.state])")
        self.assertNotIn("private note", snapshot)
        self.assertNotIn("README", snapshot)
        other = self.context.new_page()
        other.goto(self.url + "/?demo=1")
        expect(other.locator("#engine-pill")).to_have_text("demo data")
        expect(other.locator("#prompt")).to_have_value("")
        other.close()
        self.choose("thr_d1")
        expect(self.prompt).to_have_value("First private note")
        self.assertEqual(self.prompt.evaluate("el => [el.selectionStart, el.selectionEnd]"), [2, 7])
        expect(p.locator("#env-chips")).to_be_empty()
        # The first sample chat uses Fleet. A blocked launch must keep its
        # draft, and switching to a mode that accepts demo turns must keep it too.
        expect(p.locator("#gear-btn")).to_contain_text("VectoFleet")
        self.action("send").click()
        expect(p.locator("#toasts")).to_contain_text("Demo mode cannot start a team")
        expect(self.prompt).to_have_value("First private note")
        p.locator("#gear-btn").click()
        p.locator('#menu-gear [data-act="pick-gear"][data-id="Quick"]').click()
        expect(p.locator("#gear-btn")).to_contain_text("VectoSpark")
        expect(self.prompt).to_have_value("First private note")
        self.action("send").click()
        expect(p.get_by_text("Got it. Finished in demo streaming mode.", exact=True)).to_be_visible()
        expect(self.prompt).to_have_value("")
        self.choose("thr_d2")
        expect(self.prompt).to_have_value("Second private note")
        expect(p.locator("#env-chips")).to_contain_text("README")
        self.choose("thr_d1")
        expect(self.prompt).to_have_value("")

    def test_changes_keyboard_and_restore_target(self):
        self.demo()
        p = self.page
        self.choose("thr_d1")
        self.action("rp-tab", '[data-tab="changes"]').click()
        more = p.get_by_test_id("changes-more")
        expect(more).to_be_visible()
        expect(p.locator(".ch-file")).to_contain_text("login.css")
        more.press("ArrowDown")
        expect(self.action("copy-changes-summary")).to_be_focused()
        p.keyboard.press("ArrowDown")
        expect(self.action("hood")).to_be_focused()
        p.keyboard.press("Enter")
        expect(p.locator(".ch-section")).to_contain_text("@@ -10")
        expect(more).to_be_focused()
        more.press("Enter")
        self.action("hood").click()
        expect(p.locator(".ch-section")).to_contain_text("Lines 10")
        p.locator(".ch-section summary").press("Enter")
        self.action("hunk", '[data-op="revert"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("src/login.css")
        expect(p.locator("[data-no]")).to_be_focused()
        p.keyboard.press("Escape")
        self.action("git", '[data-id="undo"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("Before the login fix")
        expect(p.locator(".overlay-bg")).to_contain_text("Before rewind")
        expect(p.locator("[data-no]")).to_be_focused()
        p.keyboard.press("Escape")
        self.action("git", '[data-id="see"]').click()
        expect(p.locator(".ch-file")).to_contain_text("login.css")
        p.set_viewport_size({"width": 320, "height": 720})
        self.action("toggle-rp").click()
        more.click()
        expect(self.action("git", '[data-id="setup"]')).to_be_in_viewport()
        self.assertTrue(p.locator(".chdiff").evaluate("el => el.scrollWidth <= el.clientWidth + 1"))
        p.keyboard.press("Escape")
        expect(more).to_be_focused()

    def test_safe_copy_and_branch(self):
        self.demo()
        p = self.page
        self.action("new-chat").click()
        p.locator("#worktree-btn").click()
        self.action("new-worktree").click()
        expect(p.locator("#menu-project")).to_be_visible()
        expect(p.locator("#ask-in")).to_have_count(0)
        p.keyboard.press("Escape")
        self.choose("thr_d1")
        self.prompt.fill("Main folder only")
        self.action("rp-tab", '[data-tab="changes"]').click()
        more = p.get_by_test_id("changes-more")
        more.click()
        self.action("git", '[data-id="setup"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("northwind-app")
        expect(p.locator("[data-no]")).to_be_focused()
        p.keyboard.press("Escape")
        expect(more).to_be_focused()
        expect(p.locator(".overlay-bg")).to_have_count(0)
        more.press("Enter")
        self.action("git", '[data-id="try"]').click()
        p.locator("#ask-in").fill("Isolated task")
        p.locator("[data-ok]").click()
        expect(p.locator("#worktree-label")).to_contain_text("isolated-task")
        expect(self.prompt).to_have_value("")
        self.choose("thr_d3")
        self.choose("thr_d1")
        expect(p.locator("#worktree-label")).to_contain_text("isolated-task")
        more.click()
        self.action("git", '[data-id="live"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("isolated-task")
        expect(p.locator("[data-no]")).to_be_focused()
        p.keyboard.press("Escape")
        p.locator("#worktree-btn").click()
        self.action("pick-worktree", '[data-name="main"]').click()
        expect(self.prompt).to_have_value("Main folder only")

    def test_mobile_drawers(self):
        self.page.set_viewport_size({"width": 390, "height": 844})
        self.demo()
        p = self.page
        self.assertTrue(p.locator("#sidebar").evaluate("el => el.inert"))
        self.action("toggle-sb").click()
        self.assertTrue(p.locator("#center").evaluate("el => el.inert"))
        self.action("toggle-rp").click()
        self.assertTrue(p.locator("#sidebar").evaluate("el => el.inert"))
        self.assertFalse(p.locator("#rp").evaluate("el => el.inert"))
        p.keyboard.press("Escape")
        expect(p.locator("#btn-rp")).to_be_focused()
        self.assertFalse(p.locator("#center").evaluate("el => el.inert"))

    def test_desktop_exit_stops_capture_before_closing(self):
        requests = []
        self.start_simulated_call(requests)
        p = self.page
        with p.expect_request("**/voice/session/stop") as posted:
            p.evaluate("window.dispatchEvent(new Event('pagehide'))")
        self.assertEqual("fixture", posted.value.post_data_json["sessionId"])
        p.wait_for_function("trackStops === 1")
        self.assertEqual([0, 0], p.evaluate("[grants.length, recStarts]"))

    def test_companion_protects_later_text_during_acknowledgement(self):
        p = self.page
        held = []
        p.route("**/api/companion/overview", lambda route: route.fulfill(json={
            "needsOk": [], "pendingArtifacts": [],
            "activeThreads": [dict(id="a", title="A"), dict(id="b", title="B")]}))
        p.route("**/api/companion/steer", lambda route: held.append(route))
        p.goto(self.url + "/?view=companion#token=vcc_fixture&preview=1")
        target, draft = p.locator("#cmp-thread"), p.locator("#cmp-steer-text")
        target.select_option("a")
        draft.fill("First note")
        with p.expect_request("**/api/companion/steer") as sent:
            self.action("cmp-steer").click()
        self.assertEqual(dict(threadId="a", content="First note"), sent.value.post_data_json)
        draft.fill("Second note for A")
        target.select_option("b")
        draft.fill("Keep this text for B")
        expect(self.action("cmp-steer")).to_be_disabled()
        held.pop().fulfill(status=202, json={"ok": True, "queued": {"id":"first"}})
        expect(p.locator("#toasts")).to_contain_text("Queued")
        expect(draft).to_have_value("Keep this text for B")
        target.select_option("a")
        expect(draft).to_have_value("Second note for A")
        expect(self.action("cmp-steer")).to_be_enabled()

    def test_handoff_disconnected_target_preserves_instructions(self):
        p = self.page
        current = dict(id="codex", name="Codex", models=["alpha"], installed=True, authenticated=True)
        alternate = dict(id="local", name="Local", models=["local:sample"], installed=True, authenticated=True)
        hidden = dict(id="agy", name="Antigravity", models=["gamma"], installed=True, authenticated=False)
        run = dict(id="source", threadId="a", provider="codex", status="completed", model="alpha",
                   outputText="Earlier reply", gear="Quick", startedAt="2026-10-03T09:00:00Z")
        def run_endpoint(route):
            if route.request.method == "GET":
                return route.fulfill(json={"runs": [run]})
            return route.fulfill(status=409, json={"error": "Connection unavailable. Reconnect."})
        providers = [current, hidden]
        posts = self.fixture({"/api/providers":{"providers":providers}, "/api/threads/a/runs":run_endpoint})
        self.choose("a")
        expect(self.action("toggle-run")).to_be_visible()
        expect(self.action("run-handoff")).to_have_count(0)
        providers.append(alternate)
        p.reload()
        self.choose("a")
        if not self.action("run-handoff").is_visible():
            self.action("toggle-run").click()
        self.action("run-handoff").click()
        form = p.locator(".run-handoff-form")
        expect(form.locator("option")).to_have_count(1)
        expect(form.locator("option")).to_contain_text("local:sample")
        expect(form).to_contain_text("6,000")
        prompt = form.locator("textarea")
        prompt.fill("  ")
        form.locator('[type="submit"]').click()
        self.assertEqual([], posts)
        prompt.fill("Check the changed line")
        form.locator('[type="submit"]').click()
        expect(form.locator("[data-error]")).to_contain_text("Connection unavailable")
        expect(prompt).to_have_value("Check the changed line")
        self.assertEqual(1, len(posts))
        path, payload = posts[0]
        self.assertEqual("/api/threads/a/runs", path)
        self.assertEqual("source", payload["handoff"]["sourceRunId"])
        self.assertEqual("local:sample", payload["model"])
        # A keyboard switch can change the active chat while an old form is open.
        p.locator('[data-act="open-thread"][data-id="b"]').first.evaluate("node=>node.click()")
        expect(p.locator('[data-thread-item="b"].active')).to_be_attached()
        if form.is_visible():
            form.locator('[type="submit"]').click()
        self.assertEqual(1, len(posts))

    def test_companion_steering_notes(self):
        p = self.page
        p.set_viewport_size({"width": 390, "height": 844})
        chats = [dict(id="a", title="A"), dict(id="b", title="B")]
        p.route("**/api/companion/overview", lambda route: route.fulfill(
            json={"needsOk": [], "pendingArtifacts": [], "activeThreads": chats}))
        p.goto(self.url + "/?view=companion#token=vcc_fixture&preview=1")
        target, draft = p.locator("#cmp-thread"), p.locator("#cmp-steer-text")
        target.select_option("a")
        draft.fill("Only for A")
        with p.expect_response("**/api/companion/overview"):
            self.action("cmp-refresh").click()
        expect(draft).to_have_value("Only for A")
        target.select_option("b")
        expect(draft).to_have_value("")
        draft.fill("Only for B")
        target.select_option("a")
        expect(draft).to_have_value("Only for A")
        chats.pop(0)
        self.action("cmp-refresh").click()
        expect(self.action("cmp-steer")).to_be_disabled()
        expect(target).to_have_value("")
        expect(draft).to_have_value("")
        self.action("cmp-disconnect").click()
        p.locator("#cmp-code").fill("vcc_fixture")
        self.action("cmp-connect").click()
        target.select_option("b")
        expect(draft).to_have_value("")

    def fixture(self, overrides, *, threads=None):
        threads = threads or [dict(id=key, projectId="one", worktree="main", title=key,
                                   gear="Quick", shieldMode="Balanced") for key in ("a", "b")]
        replies = {
            "/api/health": {"ok": True}, "/api/projects": {"projects": [dict(id="one", name="One")]},
            "/api/threads": {"threads": threads}, "/api/commands": {"commands": []},
            "/api/providers": {"providers": []}, "/api/settings": {"effective": {}},
            "/api/work/triage": {"items": []}, "/api/artifacts": {"artifacts": []},
            "/api/projects/one/worktrees": {"worktrees": [dict(name="main", branch="main", isMain=True)]},
        }
        posts = []

        def api(route):
            path = urlsplit(route.request.url).path
            if route.request.method != "GET":
                posts.append((path, route.request.post_data_json))
            if path in overrides:
                reply = overrides[path]
                return reply(route) if callable(reply) else route.fulfill(json=reply)
            if route.request.method == "GET":
                if path.endswith("/messages"):
                    return route.fulfill(json={"messages": []})
                if path.endswith("/runs"):
                    return route.fulfill(json={"runs": []})
                if path in replies:
                    return route.fulfill(json=replies[path])
            route.fulfill(status=404, json={"error": "Unavailable in fixture"})

        self.page.route("**/api/**", api)
        self.page.goto(self.url)
        expect(self.page.locator("#engine-pill")).to_have_text("engine on", timeout=20000)
        return posts

    def test_project_retry_and_missing_owner(self):
        p = self.page
        p.add_init_script('localStorage.setItem("vc.project", JSON.stringify("one"))')
        replies = {"/api/projects": lambda route: route.fulfill(status=503, json={"error": "Offline"})}
        threads = [dict(id=key, projectId=key, title="Same name", worktree="main", gear="Quick")
                   for key in ("one", "missing")]
        posts = self.fixture(replies, threads=threads)
        expect(p.locator("#project-label")).to_have_text("Project unavailable")
        self.prompt.fill("Keep with project one")
        self.action("send").click()
        expect(p.locator("#toasts")).to_contain_text("Project unavailable")
        self.assertEqual(p.evaluate('JSON.parse(localStorage.getItem("vc.project"))'), "one")
        del replies["/api/projects"]
        self.action("retry-projects").click()
        expect(p.locator("#project-label")).to_have_text("One")
        self.action("open-thread", '[data-id="missing"]').click()
        expect(p.locator("#project-label")).to_have_text("One")
        expect(self.prompt).to_have_value("Keep with project one")
        self.assertEqual(posts, [])

    def test_pending_send_and_failed_access(self):
        p = self.page
        queued = []
        replies = {
            "/api/threads/a": {"ok": False},
            "/api/threads/a/runs": lambda route: (
                queued.append(route) if route.request.method == "POST" else route.fulfill(json={"runs": []})),
        }
        posts = self.fixture(replies)
        self.choose("a")
        p.locator("#shield-btn").click()
        p.keyboard.press("ArrowDown")
        p.keyboard.press("Enter")
        p.locator("[data-yes]").click()
        expect(p.locator("#toasts")).to_contain_text("did not confirm")
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield", "Balanced")
        self.prompt.fill("Only once")
        with p.expect_request(lambda r: r.method == "POST" and r.url.endswith("/a/runs")):
            p.keyboard.press("Enter")
        p.keyboard.press("Enter")
        self.prompt.fill("Newer text")
        self.choose("b")
        self.prompt.fill("Other text")
        self.assertEqual(len(queued), 1)
        with p.expect_response("**/a/runs"):
            queued[0].fulfill(json={"run": {"id": "first", "threadId": "a", "status": "completed"}})
        expect(self.prompt).to_have_value("Other text")
        self.choose("a")
        expect(self.prompt).to_have_value("Newer text")
        self.assertEqual([path for path, _ in posts], ["/api/threads/a", "/api/threads/a/runs"])
        self.assertEqual(posts[-1][1]["content"], "Only once")

    def test_browser_capture_and_address(self):
        p = self.page
        captures, matches = [], []
        replies = {
            "/api/browser/live/status": {"running": False, "chromiumAvailable": True},
            "/api/computer/screenshot": lambda route: captures.append(route),
            "/api/computer/windows": {"windows": [dict(title="Mock desktop", processName="Mock", pid=1)]},
            "/api/passwords/match": lambda route: matches.append(route),
        }
        posts = self.fixture(replies)
        self.action("rp-tab", '[data-tab="browser"]').click()
        p.locator("#brw-url").fill("http://localhost:3100/private?query=typing")
        p.locator(".brw-options summary").click()
        expect(p.locator(".brw-menu")).to_contain_text("whole monitor")
        self.assertEqual([],captures)
        with p.expect_request("**/api/computer/screenshot"):
            self.action("brw-inspect-pc").click()
        self.action("brw-inspect-close").click()
        with p.expect_response("**/api/computer/screenshot"):
            captures[0].fulfill(json={"width": 1, "height": 1, "pngBase64": "AA=="})
        expect(p.locator(".brw-pc-drawer")).to_have_count(0)
        p.locator(".brw-options summary").click()
        expect(p.locator(".brw-menu")).to_contain_text("whole monitor")
        self.assertEqual(1,len(captures))
        with p.expect_request("**/api/computer/screenshot"):
            self.action("brw-inspect-pc").click()
        expect(p.locator(".brw-pc-shot")).to_have_count(0)
        captures[1].fulfill(status=403, json={"error": "Capture denied"})
        expect(p.locator(".brw-pc-drawer")).to_contain_text("Capture denied")
        self.action("rp-tab", '[data-tab="files"]').click()
        self.action("rp-tab", '[data-tab="browser"]').click()
        expect(p.locator(".brw-pc-drawer")).to_have_count(0)
        expect(p.locator("#brw-url")).to_have_value("http://localhost:3100/private?query=typing")
        self.assertEqual(matches, [])
        self.assertEqual(posts, [])

    def test_starter_filter_and_archive(self):
        self.demo()
        p = self.page
        self.action("new-chat").click()
        p.locator("#project-btn").click()
        self.action("pick-project", '[data-id="proj_demo1"]').click()
        expect(p.locator("#project-label")).to_have_text("northwind-app")
        self.prompt.fill("First idea")
        starter = self.action("quick-prompt")
        text = starter.get_attribute("data-prompt")
        starter.click()
        expect(self.prompt).to_have_value("First idea\n\n" + text)
        self.choose("thr_d1")
        self.prompt.fill("Keep in A")
        menu = self.action("thread-menu", '[data-id="thr_d3"]')

        def open_options():
            p.locator('[data-thread-item="thr_d3"]').hover()
            menu.click()

        open_options()
        self.action("ctx-rename").click()
        p.locator("#ask-in").fill("Renamed")
        p.locator("[data-ok]").click()
        expect(self.action("open-thread", '[data-id="thr_d3"]')).to_contain_text("Renamed")
        open_options()
        self.action("ctx-pin").click()
        open_options()
        self.action("ctx-archive").click()
        expect(menu).to_have_count(0)
        self.action("open-sb-filter").click()
        self.action("sb-toggle", '[data-key="archivedOnly"]').click()
        self.action("sb-filter", '[data-val="waiting"]').click()
        expect(menu).to_have_count(0)
        self.action("sb-filter", '[data-val="waiting"]').click()
        p.keyboard.press("Escape")
        open_options()
        self.action("ctx-archive").click()
        self.action("open-sb-filter").click()
        self.action("sb-toggle", '[data-key="archivedOnly"]').click()
        p.keyboard.press("Escape")
        open_options()
        self.action("ctx-delete").click()
        p.keyboard.press("Escape")
        expect(self.action("open-thread", '[data-id="thr_d3"]')).to_contain_text("Renamed")
        expect(self.prompt).to_have_value("Keep in A")

    def test_file_quote_inline_and_batch(self):
        self.demo()
        p = self.page
        self.choose("thr_d1")
        self.prompt.fill("Existing words")
        self.action("rp-tab", '[data-tab="files"]').click()
        self.action("tree-file", '[data-path="README.md"]').click()
        p.locator('[data-sel="file"] p').first.evaluate("""el => {
            const range = document.createRange()
            range.selectNodeContents(el)
            getSelection().removeAllRanges()
            getSelection().addRange(range)
        }""")
        p.locator("#hl-text").fill("Extra idea")
        self.action("hl-quote").click()
        expect(self.prompt).to_have_value("Existing words\n\nExtra idea")
        expect(p.locator("#env-chips")).to_contain_text("Sample project")
        self.action("cmt-open").click()
        p.locator("#inline-text").fill("Read this again")
        self.action("inline-save").click()
        expect(p.locator(".icmts")).to_contain_text("Read this again")
        self.choose("thr_d2")
        expect(self.action("send-batch")).to_have_count(0)
        self.choose("thr_d1")
        expect(self.prompt).to_have_value("Existing words\n\nExtra idea")
        self.action("send-batch").click()
        expect(p.locator("#thread-col")).to_contain_text("Read this again")
        expect(self.action("send-batch")).to_have_count(0)

    def fake_live_events(self):
        self.page.add_init_script("""
            window.routes = {};
            window.WebSocket = class {
              static OPEN=1;
              static CONNECTING=0;
              constructor(url){
                window.routes[new URL(url).pathname]=this;
                this.readyState=1;
                queueMicrotask(()=>this.onopen?.({}));
              }
              send() {}
              close() { this.readyState=3; }
              addEventListener() {}
            };
            window.postEvent = (data,path="/ws/events") => routes[path].onmessage({data:JSON.stringify(data)});
        """)

    def wait_for_routes(self, received, count):
        # The request event precedes the route interception callback.
        for _ in range(200):
            if len(received) >= count:
                return
            self.page.wait_for_timeout(25)
        self.fail(f"Expected {count} intercepted requests. Received {len(received)}")

    def test_browser_fill_without_submit_and_stale_stream(self):
        p = self.page
        self.fake_live_events()
        p.add_init_script("""
            window.draws=0;
            window.Image=class {
              set src(x){window.decoding=this}
              get naturalWidth(){return 4}
              get naturalHeight(){return 4}
            };
            CanvasRenderingContext2D.prototype.drawImage=function(){window.draws++};
        """)
        matches = []
        first = "https://first.invalid/old?private=1"
        second = "https://second.invalid/login"
        fill = "/api/browser/live/vault-fill"
        replies = {"/api/browser/live/status": dict(running=True, url=first, chromiumAvailable=True),
                   "/api/browser/live/stop": {"ok": True},
                   "/api/passwords/match": matches.append,
                   fill: dict(ok=True, filledUsername=True, filledPassword=False, submitted=False)}
        posts = self.fixture(replies)
        with p.expect_request("**/api/passwords/match*"):
            self.action("rp-tab", '[data-tab="browser"]').click()
        p.wait_for_function("!!routes['/ws/browser']")
        address = p.locator("#brw-url")
        address.fill(second)
        p.evaluate("url=>postEvent({type:'meta',running:true,url},'/ws/browser')",second)
        p.wait_for_timeout(120)
        for route in matches:
            query = parse_qs(urlsplit(route.request.url).query)
            self.assertNotIn("private", route.request.url)
            key = "old" if "first" in query["url"][0] else "current"
            route.fulfill(json={"entries":[dict(id=key, name=key)]})
        expect(self.action("brw-fill-toggle")).to_have_count(0)
        address.fill(second+"/next")
        address.fill(second)
        self.action("brw-fill-toggle").click()
        expect(self.action("brw-vault-fill")).to_have_text("current")
        self.action("brw-vault-fill").click()
        expect(p.locator("#toasts")).to_contain_text("Filled username only")
        replies[fill] = dict(ok=False, filledUsername=False, filledPassword=False, submitted=False)
        self.action("brw-fill-toggle").click()
        self.action("brw-vault-fill").click()
        expect(p.locator("#toasts")).to_contain_text("No visible login form")
        expect(p.locator("#toasts")).not_to_contain_text("Signed in")
        self.action("brw-fill-toggle").click()
        p.evaluate("postEvent({type:'frame',data:'demo'},'/ws/browser')")
        p.wait_for_function("!!window.decoding")
        self.action("brw-stop").click()
        expect(self.action("brw-vault-fill")).to_have_count(0)
        expect(self.action("brw-fill-toggle")).to_have_count(0)
        p.evaluate("decoding.onload()")
        self.assertEqual(0, p.evaluate("draws"))
        self.assertEqual([dict(entryId="current",submit=False)]*2,[body for path,body in posts if path==fill])

    def test_unsupported_reload_and_private_expiry(self):
        p = self.page
        p.add_init_script("delete window.SharedWorker")
        self.demo()
        self.choose("thr_d1")
        self.prompt.fill("Volatile only")
        self.choose("thr_d2")
        self.choose("thr_d1")
        expect(self.prompt).to_have_value("Volatile only")
        p.reload()
        self.choose("thr_d1")
        expect(self.prompt).to_have_value("")
        self.assertFalse(p.evaluate("JSON.stringify([localStorage,sessionStorage,history.state]).includes('Volatile only')"))
        asset = next((self.dist / "assets").glob("draft-worker-*.js"))
        worker_page = self.context.new_page()
        worker_page.goto(self.url + "/?demo=1")
        worker_page.evaluate("""url=>{
            const w = new SharedWorker(url,{name:"isolated-expiry-test",type:"module"});
            window.put = value=>w.port.postMessage({value});
            window.take = ()=>new Promise(resolve=>{
              w.port.onmessage=e=>resolve(e.data);
              w.port.postMessage("take");
            });
            put("consume once");
        }""","/assets/"+asset.name)
        self.assertEqual(worker_page.evaluate("take()"),{"value":"consume once"})
        self.assertIsNone(worker_page.evaluate("take()"))
        worker_page.evaluate("put('expires')")
        worker_page.wait_for_timeout(10300)
        self.assertIsNone(worker_page.evaluate("take()"))
        worker_page.close()

    def test_existing_project_restore_is_explicit(self):
        p=self.page
        project=dict(id="one",name="Original",path="/example",archived=True)
        def projects(route):
            if route.request.method=="GET":
                return route.fulfill(json={"projects":[project]})
            route.fulfill(json={"project":project,"alreadyOpen":True})
        def restore(route):
            project["archived"]=False
            route.fulfill(json={"project":project})
        posts=self.fixture({"/api/projects":projects,"/api/projects/one":restore})
        def open_folder():
            self.action("add-project").click()
            p.locator("#pj-path").fill("/example")
            p.locator("[data-ok]").click()
        open_folder()
        expect(p.locator("[data-no]")).to_be_focused()
        p.keyboard.press("Escape")
        self.assertEqual(len(posts),1)
        self.assertTrue(project["archived"])
        open_folder()
        p.locator("[data-yes]").click()
        expect(p.locator("#toasts")).to_contain_text("Restored project.")
        open_folder()
        expect(p.locator("#toasts")).to_contain_text("Opened existing project.")
        self.assertEqual([row for row in posts if row[0]=="/api/projects/one"],
                         [("/api/projects/one",{"archived":False})])

    def test_attention_refresh_and_owner(self):
        p = self.page
        self.fake_live_events()
        def item(key,owner):
            return dict(id=key, projectId="one", threadId=owner,title=key, bucket="Needs OK", status="pending")
        triage = dict(items=[item("will-go","a"),item("missing","unknown"),item("still-here","a")])
        posts = self.fixture({"/api/work/triage":triage})
        self.choose("a")
        self.action("open-attention").click()
        self.action("jump-to-attention",'[data-id="will-go"]').focus()
        del triage["items"][0]
        p.evaluate("postEvent({type:'triage.updated'})")
        expect(self.action("close-attention")).to_be_focused()
        self.action("jump-to-attention",'[data-id="missing"]').click()
        expect(p.locator("#toasts")).to_contain_text("The original chat is unavailable")
        expect(p.locator(".attention-dialog")).to_be_visible()
        self.action("close-attention").click()
        p.wait_for_timeout(750)
        self.action("tri-act",'[data-id="still-here"][data-action="request_changes"]').click()
        p.locator("#ask-in").fill("Keep pending")
        triage["items"]=[]
        p.evaluate("postEvent({type:'triage.updated'})")
        expect(self.action("tri-act")).to_have_count(0)
        p.locator("[data-ok]").click()
        expect(p.locator("#toasts")).to_contain_text("no longer pending")
        self.assertEqual(posts,[])

    def test_late_picker_pinned_and_file_only(self):
        p = self.page
        waiting=[]
        threads=[dict(id=key,projectId="one",title=key,gear="Quick",worktree="main",pinned=True) for key in ("a","b")]
        posts=self.fixture({"/api/system/pick-files":waiting.append},threads=threads)
        expect(p.locator(".proj-grp [data-thread-item]")).to_have_count(0)
        expect(p.locator("#sidebar [data-thread-item]")).to_have_count(2)
        self.choose("a")
        for i in range(2):
            self.action("menu", '[data-menu="attach"]').click()
            with p.expect_request("**/api/system/pick-files"):
                self.action("attach-files").click()
            self.wait_for_routes(waiting, i+1)
            if not i:
                self.choose("b")
            with p.expect_response("**/api/system/pick-files"):
                waiting[i].fulfill(json={"paths":["/test/late.txt" if not i else "/test/keep.txt"]})
        expect(p.locator("#env-chips")).to_contain_text("keep.txt")
        expect(p.locator("#env-chips")).not_to_contain_text("late.txt")
        self.prompt.press("Enter")
        expect(p.locator("#toasts")).to_contain_text("Add a message for these references")
        expect(p.locator("#env-chips")).to_contain_text("keep.txt")
        self.choose("a")
        expect(p.locator("#env-chips")).not_to_contain_text("late.txt")
        self.assertEqual(len(posts),2)

    def test_unconfirmed_run_after_new_chat(self):
        p = self.page
        first=dict(id="first",projectId="one",title="Initial",gear="Quick",shieldMode="Balanced",worktree="main")
        new=dict(first,id="new",projectId="",title="Attempt")
        threads=[first]
        def create(route):
            if route.request.method=="GET":
                return route.fulfill(json=dict(threads=threads))
            threads.append(new)
            route.fulfill(json={"thread":new})
        posts=self.fixture({"/api/threads": create, "/api/threads/new/runs":lambda route:
                            route.abort() if route.request.method=="POST" else route.fulfill(json={"runs":[]})})
        self.action("new-chat").click()
        self.prompt.fill("Attempt")
        self.prompt.press("Enter")
        expect(p.locator("#toasts")).to_contain_text("Delivery is unconfirmed")
        expect(p.locator('[data-thread-item="new"].active')).to_be_visible()
        expect(self.prompt).to_have_value("Attempt")
        self.assertEqual([path for path,_ in posts],["/api/threads","/api/threads/new/runs"])

    def test_collapse_as_run_finishes(self):
        p=self.page
        self.fake_live_events()
        waiting=[]
        run=dict(id="last",threadId="a",gear="Quick",status="running",outputText="Checking")
        replies={"/api/threads/a/runs":dict(runs=[run])}
        self.fixture(replies)
        self.choose("a")
        toggle=self.action("toggle-run")
        expect(toggle).to_have_attribute("aria-expanded","true")
        replies["/api/threads/a/messages"]=waiting.append
        run["status"]="completed"
        p.evaluate("postEvent({type:'run.completed',threadId:'a',runId:'last'})")
        self.wait_for_routes(waiting,1)
        # The completed state arrived while the final transcript is still in flight.
        expect(toggle).to_have_attribute("aria-expanded","true")
        toggle.click()
        expect(toggle).to_have_attribute("aria-expanded","false")
        expect(p.locator(".live-run-body")).to_be_hidden()
        waiting[0].fulfill(json={"messages":[]})
        expect(toggle).to_have_attribute("aria-expanded","false")
        toggle.click()
        expect(p.locator(".live-run-body")).to_be_visible()

    def test_run_event_order_and_message_scope(self):
        p = self.page
        self.fake_live_events()
        delayed=[]
        run=dict(id="run1",threadId="a",gear="Quick",status="completed",outputText="Done")
        replies={"/api/threads/a/runs":dict(runs=[run])}
        self.fixture(replies)
        self.choose("a")
        expect(p.locator(".live-run-toggle")).to_contain_text("Finished")
        with p.expect_request("**/api/threads"):
            p.evaluate("postEvent({type:'run.completed',runId:'other',threadId:'b'})")
        p.evaluate("""() => {
          postEvent({type:'run.started',runId:'run1',threadId:'a'});
          postEvent({type:'run.delta',runId:'run1',threadId:'a',text:'obsolete output'});
          postEvent({type:'run.delta',runId:'other',threadId:'b',text:'foreign text'});
        }""")
        expect(p.locator("#thread-col")).not_to_contain_text("obsolete output")
        expect(p.locator("#thread-col")).not_to_contain_text("foreign text")
        replies["/api/threads/a/messages"]=delayed.append
        run["status"]="running"
        for _ in range(2):
            with p.expect_request("**/api/threads/a/messages"):
                p.evaluate("postEvent({type:'thread.updated',threadId:'a'})")
        def message(text):
            return {"messages":[dict(id=text,threadId="a",role="user",kind="chat",content=text)]}
        self.wait_for_routes(delayed, 2)
        delayed[1].fulfill(json=message("newest response"))
        expect(p.locator("#thread-col")).to_contain_text("newest response")
        delayed[0].fulfill(json=message("stale response"))
        expect(p.locator("#thread-col")).not_to_contain_text("stale response")
        expect(p.locator(".live-run-toggle")).to_contain_text("Finished")
        expect(p.locator("#thread-col")).not_to_contain_text("Working ·")

    def test_protected_files_and_legacy_batch(self):
        p = self.page
        source = "/api/projects/one/file-content"
        comments = [dict(id=k, projectId="one",threadId="a",worktree=wt,filePath="open.txt",targetKind="file_selection",
                         status="draft",body=k) for k,wt in (("old",None),("ready","main"))]
        waits=[]
        batch = "/api/review/comments/send-batch"
        replies = {
            "/api/projects/one/files": {"entries": [dict(kind="file", name=f, path=f) for f in ("locked.txt","unknown.dat","open.txt")]},
            source: lambda r:r.fulfill(status=403,json={"error":"Private"}),
            "/api/review/comments": {"comments":comments},
            batch: waits.append,
        }
        posts=self.fixture(replies)
        self.choose("a")
        self.action("rp-tab",'[data-tab="files"]').click()
        self.action("tree-file",'[data-path="locked.txt"]').click()
        expect(p.locator(".viewer")).to_contain_text("file is protected")
        expect(self.action("cmt-open")).to_have_count(0)
        replies[source]={"binary":True,"content":"hidden data"}
        self.action("tree-file",'[data-path="unknown.dat"]').click()
        expect(p.locator(".viewer")).to_contain_text("binary file")
        expect(p.locator(".viewer")).not_to_contain_text("hidden data")
        expect(self.action("cmt-open")).to_have_count(0)
        replies[source]={"content":"Editable text"}
        self.action("tree-file",'[data-path="open.txt"]').click()
        expect(p.locator(".icmts")).to_contain_text("older note has no worktree")
        expect(self.action("send-batch")).to_contain_text("Send 1")
        p.wait_for_timeout(760)
        self.action("send-batch").evaluate("b=>{b.click();b.click()}")
        self.wait_for_routes(waits,1)
        with p.expect_request("**/api/artifacts*"):
            waits[0].fulfill(status=409,json={"error":"Changed by another client"})
        expect(p.locator("#toasts")).to_contain_text("Changed by another client")
        self.assertEqual([body["commentIds"] for path,body in posts if path==batch],[["ready"]])

    def test_older_image_read_is_ignored(self):
        p=self.page
        p.add_init_script("window.readers=[]; window.FileReader=class {readAsDataURL(){readers.push(this)}}")
        def create(route):
            if route.request.method=="GET":
                return route.fulfill(json={"artifacts":[]})
            route.fulfill(json={"artifact":{"id":"preview"}})
        posts=self.fixture({"/api/artifacts":create})
        self.choose("a")
        self.action("rp-tab",'[data-tab="outputs"]').click()
        self.action("new-preview").click()
        p.locator("#np-title").fill("New image")
        p.locator('#np-kind [data-k="image"]').click()
        for name in ["old","recent"]:
            p.locator("#np-file").set_input_files(dict(name=name+".png",mimeType="image/png",buffer=b"test image"))
            if name=="old":
                p.locator('#np-kind [data-k="markdown"]').click()
                p.locator('#np-kind [data-k="image"]').click()
        p.evaluate("""() => {
          readers[1].result='data:image/png;base64,bmV3'; readers[1].onload();
          readers[0].result='data:image/png;base64,b2xk'; readers[0].onload();
        }""")
        with p.expect_response("**/api/artifacts"):
            p.locator("[data-ok]").click()
        self.assertEqual(posts[0][1]["content"],"data:image/png;base64,bmV3")

    def test_cross_chat_selection_and_late_dictation(self):
        self.mute_devices()
        p=self.page
        doc = dict(id="doc",projectId="one",threadId="a",kind="markdown",title="Sample",version=1,
                   status="pending",content="Select this paragraph.")
        posts=self.fixture({"/api/artifacts":{"artifacts":[doc]}, "/api/voice/status":dict(
            config=dict(provider="openai_realtime",localOnlyDictation=False, keychainConfigured={}),
            state=dict(active=False,sessionState="idle"))})
        self.choose("b")
        self.action("rp-tab",'[data-tab="outputs"]').click()
        self.action("open-art").click()
        def highlight():
            p.locator('[data-sel="doc"]').first.evaluate("""n=>{
              const range=document.createRange();range.selectNodeContents(n);
              getSelection().removeAllRanges();getSelection().addRange(range);
            }""")
            expect(p.locator("#hl-text")).to_be_visible()
        highlight()
        p.locator("#hl-text").fill("Do not send here")
        p.wait_for_timeout(710)
        self.action("hl-send").click()
        expect(p.locator("#toasts")).to_contain_text("Open the original chat")
        self.action("hl-mic").click()
        p.wait_for_function("window.recStarts===1")
        p.evaluate("()=>{window.late=lastRec.onresult}")
        self.action("hl-close").click()
        p.evaluate("getSelection().removeAllRanges()")
        highlight()
        p.locator("#hl-text").fill("Current note")
        p.evaluate("late?.({resultIndex:0,results:[Object.assign([{transcript:'old recording'}],{isFinal:true})]})")
        expect(p.locator("#hl-text")).to_have_value("Current note")
        self.assertEqual(posts,[])

    def test_decision_focus_version_and_late_response(self):
        p=self.page
        artifact=dict(id="preview",projectId="one",threadId="a",kind="html",title="Sample",version=7,status="pending")
        waits=[]
        messages=[]
        def reads(route):
            messages.append(urlsplit(route.request.url).path)
            route.fulfill(json={"messages":[]})
        posts=self.fixture({"/api/artifacts":{"artifacts":[artifact]},"/api/artifacts/preview/decision": waits.append,
                            "/api/threads/b/messages":reads})
        self.choose("a")
        self.action("rp-tab",'[data-tab="outputs"]').click()
        self.action("open-art").click()
        self.action("pin-toggle").click()
        self.action("pin-drop").click()
        p.locator("#pin-text").fill("Keep draft against v7")
        approve=self.action("decide",'[data-d="approved"]')
        approve.evaluate("b=>{window.dispatchEvent(new Event('focus'));b.click()}")
        expect(p.locator("#toasts")).to_contain_text("Click again to confirm")
        self.assertEqual(posts,[])
        p.wait_for_timeout(730)
        approve.click()
        self.wait_for_routes(waits,1)
        artifact["version"]=8
        waits[0].fulfill(status=409,json={"error":"Review the latest version"})
        expect(p.locator("#pin-text")).to_have_value("Keep draft against v7")
        expect(self.action("pin-save")).to_be_disabled()
        expect(p.locator(".pin-pop")).to_contain_text("preview changed")
        self.action("pin-close").click()
        approve.click()
        self.wait_for_routes(waits,2)
        self.choose("b")
        self.wait_for_routes(messages,1)
        count=len(messages)
        artifact["status"]="approved"
        with p.expect_response("**/api/artifacts*"):
            waits[1].fulfill(json={"artifact":artifact})
        expect(p.locator("#toasts")).to_contain_text("Approved.")
        self.assertEqual(messages,["/api/threads/b/messages"]*count)
        self.assertEqual([body["threadId"] for _,body in posts],["a","a"])
        self.assertEqual([body["expectedVersion"] for _,body in posts],[7,8])

    def test_live_voice_picker_saves_without_capture_or_restart(self):
        p=self.page
        self.mute_devices()
        config=dict(enabled=True,provider="gemini_live",speaker="Kore",duplex=False,speed=1,
                    keychainConfigured={"gemini_live":True})
        status=dict(config=config,state=dict(active=False,sessionId=None,sessionState="idle"),
                    bridge=dict(transport="gemini_live_ws",ready=True,sampleRate=24000))
        available=[dict(id=n,name=n,classic=True,languageCode="en-US",style="",gender="",accent="")
                   for n in ("Kore","Puck","Aoede")]
        calls=[]
        def voice(route):
            path=urlsplit(route.request.url).path
            if path.endswith("/voices"):
                return route.fulfill(json=dict(provider="gemini_live",voices=available,source="live_api",languages=[]))
            if path.endswith("/start"):
                status["state"]=dict(active=True,sessionId="fixture",sessionState="listening",activeSpeaker=config["speaker"])
            if path.endswith("/config"):
                calls.append(route.request.post_data_json)
                if len(calls)==1:
                    return route.fulfill(status=409,json={"error":"Busy. Try again."})
                config.update(calls[-1])
            if path.endswith("/stop"):
                status["state"]=dict(active=False,sessionId=None,sessionState="idle")
            route.fulfill(json=status)

        posts=self.fixture({"/api/voice/"+key:voice for key in ["voices","status","config","session/start","session/stop"]})
        self.choose("a")
        self.prompt.fill("Original chat message")
        p.locator("#mic-btn").click()
        button=p.get_by_test_id("voice-speed-btn")
        menu=p.get_by_test_id("voice-speed-popover")
        slider=p.get_by_test_id("voice-speed-slider")
        select=p.locator("#voice-live-speaker")
        puck=select.get_by_role("radio",name="Puck",exact=True)
        apply=self.action("voice-speed-set")
        expect(button).to_be_visible()
        p.locator("#voice-in").fill("Unsent command")
        button.click()
        expect(slider).to_be_focused()
        expect(select.get_by_role("radio")).to_have_count(3)
        slider.press("Shift+Tab")
        expect(select.get_by_role("radio",name="Kore",exact=True)).to_be_focused()
        p.keyboard.press("ArrowDown")
        expect(puck).to_be_checked()
        slider.press("ArrowRight")
        expect(p.locator("#vd-spd-read")).to_have_text("1.05×")
        expect(menu).to_contain_text("next call")
        apply.click()
        expect(menu.locator('[role="alert"]')).to_be_visible()
        expect(puck).to_be_checked()
        expect(slider).to_have_value("1.05")
        apply.click()
        expect(menu).to_have_count(0)
        expect(button).to_be_focused()
        expect(button).to_have_attribute("aria-label","Voice and speed · Kore · 1.05×")
        expect(p.locator("#voice-in")).to_have_value("Unsent command")
        button.press("Enter")
        slider.press("End")
        slider.press("Escape")
        expect(menu).to_have_count(0)
        self.assertEqual([{k:v for k,v in call.items() if k in ("speaker","speed")} for call in calls],
                         [dict(speaker="Puck",speed=1.05)]*2)
        self.choose("b")
        p.set_viewport_size(dict(width=390,height=844))
        button.click()
        expect(menu).to_be_visible()
        rect=menu.bounding_box()
        self.assertGreaterEqual(rect["x"],0)
        self.assertLessEqual(rect["x"]+rect["width"],390)
        self.assertLess(rect["y"]+rect["height"],button.bounding_box()["y"])
        slider.press("ArrowRight")
        apply.click()
        expect(button).to_have_attribute("aria-label","Voice and speed · Kore · 1.1×")
        self.assertEqual({k:v for k,v in calls[-1].items() if k in ("speaker","speed")},{"speed":1.1})
        self.assertEqual([path for path,_ in posts if "/session/" in path],["/api/voice/session/start"])
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))
        p.locator("#voice-bubble .vb-origin").click()
        expect(p.locator("#voice-in")).to_have_value("Unsent command")
        self.action("voice-stop").click()
        expect(self.prompt).to_have_value("Original chat message")
        p.set_viewport_size(dict(width=1440,height=900))
        p.reload()
        self.choose("a")
        p.locator("#mic-btn").click()
        button.click()
        expect(puck).to_be_checked()
        expect(button).to_have_attribute("aria-label","Voice and speed · Puck · 1.1×")
        expect(slider).to_have_value("1.1")
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))
        self.action("voice-stop").click()

    def workspace_voice_fixture(self, extra_replies=None, *, threads=None):
        self.mute_devices()
        self.page.add_init_script("""
            window.frame = frame => voiceSocket.onmessage({data:JSON.stringify(frame)});
            window.speechSynthesis.cancel = () => {};
            window.speechSynthesis.speak = () => {};
        """)
        config = dict(enabled=True,provider="local_whisper_piper",speaker="Local",duplex=False,speed=1,
                      keychainConfigured={"local_whisper_piper":True})
        self.session = dict(config=config,state=dict(active=False,sessionId=None,sessionState="idle"),
                            bridge=dict(transport="local_whisper_piper_http",ready=True,sampleRate=24000))
        def call(route):
            start = route.request.url.endswith("/start")
            self.session["state"] = dict(active=start,sessionId="home-call" if start else None,
                                         sessionState="listening" if start else "idle")
            route.fulfill(json=self.session)
        self.saved_voice = []
        self.home_replies = {
            "/api/voice/status":self.session, "/api/voice/session/start":call, "/api/voice/session/stop":call,
            "/api/threads/a/messages":dict(messages=self.saved_voice),
            "/api/projects":dict(projects=[dict(id="one",name="VectoCode"),dict(id="two",name="VectoCheck")]),
            "/api/projects/two/worktrees":dict(worktrees=[dict(name="main",isMain=True),dict(name="solver",isMain=False)]),
            **(extra_replies or {}),
        }
        self.home_threads = threads or [
            dict(id="a",projectId="one",title="Recover interrupted runs",worktree="main",gear="Quick",
                 model="local:mock",shieldMode="Balanced",effort="medium"),
            dict(id="b",projectId="two",title="Release verification",worktree="solver",gear="Quick",
                 model="local:mock",shieldMode="Guarded",effort="high"),
        ]
        posts = self.fixture(self.home_replies, threads=self.home_threads)
        self.choose("a")
        self.prompt.fill("Original unsent message")
        self.page.locator("#mic-btn").click()
        expect(self.page.locator("#voice-in")).to_be_visible()
        self.page.wait_for_function("!!window.voiceSocket?.onmessage")
        self.page.evaluate("voiceSocket.onopen?.({})")
        return posts

    def test_voice_home_partial_final_and_saved_history(self):
        p = self.page
        stamp = lambda second: f"2026-12-01T10:00:0{second}.000Z"
        run = dict(id="work",threadId="a",gear="Quick",status="completed",outputText="Build record",
                   startedAt=stamp(1),finishedAt=stamp(4),finalMessageId="report")
        posts = self.workspace_voice_fixture({"/api/threads/a/runs":dict(runs=[run])})
        self.saved_voice.append(dict(id="report",threadId="a",kind="chat",role="assistant",
                                     content="Separate coding reply",createdAt=stamp(4)))
        words = p.locator("#thread-col [data-voice-words]")
        def caption(text, *, side="transcript", number=2, session="home-call", interim=False):
            p.evaluate("f => frame(f)", dict(type="voice."+side,action="realtime_reply",sessionId=session,
                       turnId="turn-"+str(number),createdAt=stamp(number),text=text,interim=interim,final=not interim))
        caption("Stale session",session="different")
        caption("Check",interim=True)
        expect(p.locator("[data-voice-user]")).to_have_text("You Check")
        self.action("voice-collapse").click()
        expect(words).to_have_text(["Check"])
        p.evaluate("window.firstWords = document.querySelector('[data-voice-words]')")
        caption("Check the retry",interim=True)
        expect(words).to_have_text(["Check the retry"])
        self.assertTrue(p.evaluate("firstWords.isConnected"))
        caption("Check the retries.")
        caption("Check the retries.")
        caption("A stale partial",interim=True)
        expect(words).to_have_text(["Check the retries."])
        expect(p.locator("[data-voice-line][data-interim=true]")).to_have_count(0)
        caption("Checking now.",side="reply",number=3)
        caption("Checking now.",side="reply",number=3)
        expect(words).to_have_text(["Check the retries.","Checking now."])
        self.choose("b")
        expect(words).to_have_count(0)
        caption("Retry only once.",number=5)
        expect(p.locator("#thread-col")).not_to_contain_text("Retry only once.")
        expect(p.locator(".vb-origin")).to_contain_text("Recover interrupted runs")
        p.locator(".vb-origin").click()
        expect(p.locator("[data-voice-user]")).to_contain_text("Retry only once.")
        self.action("voice-collapse").click()
        expect(words).to_have_text(["Check the retries.","Checking now.","Retry only once."])
        expect(p.locator("#thread-col")).to_contain_text("Separate coding reply")
        timeline = p.locator("#thread-col > :is(.live-run-card,.voice-line,.lead-text), #thread-col > .message-row > .lead-text")
        self.assertEqual(timeline.evaluate_all("rows => rows.map(r => r.classList[0])"),
                         ["live-run-card","voice-line","voice-line","lead-text","voice-line"])
        turns = [dict(turnId="turn-"+str(n),role=role,text=text,timestamp=stamp(n))
                 for n,role,text in ((2,"user","Check the retries."),(3,"assistant","Checking now."),
                                     (5,"user","Retry only once."))]
        card = dict(turns=turns,sessionId="home-call",startedAt=stamp(0),endedAt=stamp(6),durationSec=6,
                    summaryTitle="Test check-in",bullets=["Check the retries."])
        def stopped(route):
            self.session["state"]=dict(active=False,sessionId=None,sessionState="idle")
            self.saved_voice.extend([dict(id=key,threadId="a",kind="voice_transcript",role="system",content="Check-in",
                                          meta=dict(transcriptCard=card),createdAt=stamp(6)) for key in ("saved","echo")])
            route.fulfill(json=dict(self.session,transcriptCard=card))
        self.home_replies["/api/voice/session/stop"]=stopped
        self.action("voice-stop").click()
        expect(p.get_by_test_id("voice-transcript-card")).to_have_count(1)
        expect(words).to_have_text([t["text"] for t in turns])
        expect(self.prompt).to_have_value("Original unsent message")
        p.reload()
        self.choose("a")
        expect(words).to_have_text([t["text"] for t in turns])
        self.assertEqual(1,p.locator("#thread-col").inner_text().count("Check the retries."))
        self.assertEqual([url for url,_ in posts],["/api/voice/session/start","/api/voice/session/stop"])
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))

    @staticmethod
    def voice_plan(step_id="draft", *, checked=False, phase="review", correction=False):
        steps=[
            dict(id="1",action="start",projectId="one",project="VectoCode",threadId="a",
                 title="Recover interrupted runs",worktree="main",provider="local",model="local:mock",
                 shieldMode="Balanced",agent="Builder",prompt="Add a regression test for resuming an interrupted run.",
                 status="Start a run · may use quota"),
            dict(id="2",action="steer",projectId="two",project="VectoCheck",threadId="b",
                 title="Release verification",worktree="solver",provider="local",model="local:mock",
                 shieldMode="Guarded",agent="Verifier",prompt="Run the full solver suite.",
                 status="Request review only"),
        ]
        if correction:
            steps[1].update(previousPrompt=steps[1]["prompt"],prompt="Rerun only the solver timeout test.")
        if phase=="choose":
            steps[1].update(projectId="",project="",threadId="",title="Choose a task",worktree="",
                agent="",model="",provider="",shieldMode="",status="Choose a task",action="direct",
                choices=[dict(threadId="b",project="VectoCheck",title="Release verification",worktree="solver"),
                         dict(threadId="c",project="VectoCode",title="Release verification",worktree="main")])
        if phase=="result":
            steps[0].update(status="Started")
            steps[1].update(status="Awaiting approval")
        return dict(sessionId="home-call",planId=step_id,phase=phase,steps=steps,isChecked=checked,
            summary={"choose":"Choose which Release verification task to use.",
                     "review":"Review the steps for VectoCode and VectoCheck.",
                     "result":"Started one task. The other needs your approval.",
                     "canceled":"Plan discarded."}[phase])

    @staticmethod
    def plan_dispatch(plan, sequence):
        return dict(action="workspace",spokenResponse=plan["summary"],
                    clientAction=dict(type="voice_workspace",workspace=plan),
                    userTurnId="user-"+str(sequence),replyTurnId="reply-"+str(sequence),
                    userCreatedAt=f"2026-12-01T10:0{sequence}:01.000Z",
                    replyCreatedAt=f"2026-12-01T10:0{sequence}:02.000Z")

    def test_voice_modes_fleet_rechecks_owner_before_preview(self):
        p=self.page
        result=self.voice_plan("team", phase="result")
        team=result["steps"][1]
        team.update(action="fleet",gear="VectoHive",independentReview=True,status="Review team assignments")
        result["steps"][0].update(gear="VectoFlow",shieldMode="Plan")
        result["steps"] += [dict(result["steps"][0],id="3",gear="Quick",shieldMode="Full Auto"),
                            dict(result["steps"][0],id="4",gear="Orchestrator",shieldMode="Balanced")]
        def blocked(route):
            route.fulfill(status=409,json=dict(error="Check access to a reviewer first."))
        posts=self.workspace_voice_fixture({"/api/voice/dispatch":self.plan_dispatch(result,1),"/api/fleet/preview":blocked})
        p.locator("#voice-in").fill("Fleet with independent review, tell task Release verification to run the solver suite.")
        p.locator("#voice-in").press("Enter")
        panel=p.get_by_test_id("voice-plan")
        for label in ("VectoSpark","Follow my plan","Adapt as needed","VectoFleet",
                      "Independent review requested","Plan only","Careful","Full Auto","Balanced"):
            expect(panel).to_contain_text(label)
        self.assertFalse(any("/fleet" in path for path,_ in posts))
        self.home_threads[1]["archived"]=True
        self.action("voice-plan-fleet").click()
        expect(p.locator("#toasts")).to_contain_text("permissions changed")
        self.assertFalse(any("/fleet" in path for path,_ in posts))
        self.home_threads[1]["archived"]=False
        with p.expect_request("**/api/fleet/preview") as preview:
            self.action("voice-plan-fleet").click()
        body=preview.value.post_data_json
        self.assertEqual((body["threadId"],body["projectId"],body["goal"],body["independentReview"]),
                         ("b","two",team["prompt"],True))
        self.assertFalse(any(path.endswith("/runs") or path.endswith("/start") and "/voice/" not in path
                             for path,_ in posts))
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))


    def test_workspace_voice_targets_and_recheck(self):
        p=self.page
        pending=[]
        requests=self.workspace_voice_fixture({
            "/api/voice/dispatch":self.plan_dispatch(self.voice_plan("ambiguous",phase="choose"),1),
            "/api/voice/workspace":pending.append,
        })
        form=p.locator("#voice-in")
        panel=p.get_by_test_id("voice-plan")
        form.fill("Tell task Recover interrupted runs to add a regression test, and tell task Release verification to run the full solver suite.")
        form.press("Enter")
        expect(panel).to_have_attribute("data-phase","choose")
        expect(panel.locator('[data-act="voice-plan-choose"]')).to_have_count(2)
        expect(panel.locator('[data-act="voice-plan-apply"]')).to_have_count(0)
        self.assertEqual([path for path,_ in requests],["/api/voice/session/start","/api/voice/dispatch"])

        def respond(selector, request, result):
            p.locator(selector).click()
            self.wait_for_routes(pending,1)
            route=pending.pop()
            self.assertEqual(route.request.post_data_json,dict(sessionId="home-call",**request))
            route.fulfill(json=dict(workspace=result,replyTurnId="reply-"+result["planId"],
                                    replyCreatedAt="2026-12-01T10:02:03.000Z"))
            expect(panel).to_have_attribute("data-plan-id",result["planId"])
        respond('[data-act="voice-plan-choose"][data-id="b"]',
                dict(action="choose",planId="ambiguous",step="2",threadId="b"),self.voice_plan("revision-1"))
        second=panel.locator('[data-voice-step="2"]')
        for value in ("VectoCheck","Release verification","solver","Careful","Request review only"):
            expect(second).to_contain_text(value)
        expect(panel.locator('[data-act="voice-plan-apply"]')).to_have_count(0)
        form.fill("Do not replace my other request")
        second.locator('[data-act="voice-plan-edit"]').click()
        edit=p.locator("#voice-step-text")
        expect(edit).to_be_focused()
        edit.fill("Rerun only the solver timeout test.")
        updated=self.voice_plan("revision-2",correction=True)
        self.home_replies["/api/voice/dispatch"]=self.plan_dispatch(updated,3)
        second.locator('[data-mode="save"]').click()
        expect(second.locator("del")).to_have_text("Run the full solver suite.")
        expect(second.locator(".vplan-prompt")).to_have_text("Rerun only the solver timeout test.")
        expect(form).to_have_value("Do not replace my other request")
        self.assertEqual([body["transcript"] for path,body in requests if path.endswith("/dispatch")][-1],
                         "Change step 2 to Rerun only the solver timeout test.")
        second.locator('[data-act="voice-plan-open"]').click()
        expect(p.locator('[data-thread-item="b"].active')).to_be_visible()
        expect(p.locator("#voice-bubble .vb-origin")).to_contain_text("Recover interrupted runs")
        expect(p.locator("#thread-col")).not_to_contain_text("solver timeout test")
        self.prompt.fill("Independent VectoCheck draft")
        self.action("voice-plan-home").click()
        expect(form).to_have_value("Do not replace my other request")
        respond('[data-act="voice-plan-refresh"]',dict(action="refresh",planId="revision-2"),
                self.voice_plan("checked-3",correction=True,checked=True))
        self.assertFalse(any(path.endswith("/runs") or body.get("action")=="apply" for path,body in requests))
        expect(self.action("voice-plan-apply")).to_have_text("Apply 2 steps")
        respond('[data-act="voice-plan-apply"]',dict(action="apply",planId="checked-3"),
                self.voice_plan("result-4",phase="result",correction=True))
        expect(second).to_contain_text("Awaiting approval")
        expect(panel.locator('[data-act="voice-plan-apply"]')).to_have_count(0)
        self.assertEqual([body.get("action") for path,body in requests if path.endswith("/workspace")],
                         ["choose","refresh","apply"])
        self.action("voice-stop").click()
        expect(self.prompt).to_have_value("Original unsent message")
        expect(panel).to_have_count(0)
        self.choose("b")
        expect(self.prompt).to_have_value("Independent VectoCheck draft")
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))

    def test_voice_progress_survives_simultaneous_spoken_command(self):
        p = self.page
        polls, spoken = [], []
        requests = self.workspace_voice_fixture({
            "/api/voice/dispatch": spoken.append,
            "/api/voice/workspace": polls.append,
        })
        def result():
            value = self.voice_plan("outcome", phase="result")
            value["steps"][0]["runId"] = "run-a"
            value["steps"][1]["reviewId"] = "review-b"
            return value
        p.evaluate("f => frame(f)", dict(type="voice.dispatch", sessionId="home-call",
                   replyTurnId="started",clientAction=dict(type="voice_workspace", workspace=result())))
        panel = p.get_by_test_id("voice-plan")
        expect(panel).to_have_attribute("data-phase", "result")
        self.wait_for_routes(polls, 1)
        self.assertEqual(polls[0].request.post_data_json,
                         dict(sessionId="home-call", planId="outcome", action="progress"))
        # A second instruction is in flight when the one-time completion arrives.
        form = p.locator("#voice-in")
        form.fill("How much quota do I have?")
        form.press("Enter")
        self.wait_for_routes(spoken, 1)
        done = result()
        done["steps"][0]["status"] = "Completed"
        done["summary"] = "Finished one task. Release verification awaits approval."
        polls[0].fulfill(json=dict(workspace=done,replyTurnId="finish-1",
                                   replyCreatedAt="2026-12-01T10:02:02.000Z"))
        expect(panel.locator('[data-voice-step="1"]')).to_contain_text("Completed")
        spoken[0].fulfill(json=dict(action="quota",spokenResponse="No reported quota.",
                                    userTurnId="ask-quota",replyTurnId="quota-answer"))
        expect(form).to_have_value("")
        expect(panel.locator('[data-voice-step="2"]')).to_contain_text("Awaiting approval")
        expect(panel.locator('[data-act="voice-plan-decision"]')).to_have_count(1)
        self.assertEqual([path for path,_ in requests],
                         ["/api/voice/session/start", "/api/voice/workspace", "/api/voice/dispatch"])
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))

    def test_voice_workspace_stale_target(self):
        p=self.page
        stale=[]
        requests=self.workspace_voice_fixture({
            "/api/voice/dispatch":self.plan_dispatch(self.voice_plan("checked",checked=True),1),
            "/api/voice/workspace":stale.append,
        })
        p.set_viewport_size(dict(width=390,height=844))
        p.locator("#voice-in").fill("Review my plan")
        p.locator("#voice-in").press("Enter")
        self.action("voice-plan-show").click()
        panel=p.get_by_test_id("voice-plan")
        expect(panel).to_be_visible()
        self.assertTrue(panel.evaluate("el => el.scrollWidth <= el.clientWidth + 1"))
        self.action("voice-plan-apply").evaluate("button => {button.click(); button.click()}")
        self.wait_for_routes(stale,1)
        self.assertEqual(len(stale),1)
        stale[0].fulfill(status=400,json={"error":"This plan or its destination changed. Ask again to review the current tasks."})
        expect(p.locator("body")).to_contain_text("destination changed")
        self.assertEqual([body["action"] for path,body in requests if path.endswith("/workspace")],["apply"])
        self.assertFalse(any(path.endswith("/runs") or path.endswith("/steer") for path,body in requests))
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))

    def test_voice_picker_long_catalog_and_modal_escape(self):
        p = self.page
        available = [dict(id=f"locale-{n}",name=f"Speaker {n}",style="Natural and quiet",
                          classic=False,languageCode="en-US",accent="United States",gender="")
                     for n in range(45)]
        available[-1].update(name="Very long speaker name from the local provider",
                             style="Soft and measured, with a clear, conversational delivery")
        posts = self.workspace_voice_fixture({"/api/voice/voices":dict(
            provider="local_whisper_piper",voices=available,source="local",languages=["en-US"])})
        button = p.get_by_test_id("voice-speed-btn")
        menu = p.get_by_test_id("voice-speed-popover")
        button.click()
        choices = menu.get_by_role("radio")
        expect(choices).to_have_count(45)
        choices.last.check()
        expect(choices.last).to_be_checked()
        expect(choices.last).to_have_accessible_name(available[-1]["name"])
        expect(choices.last).to_have_accessible_description("United States · "+available[-1]["style"])
        self.assertTrue(p.locator("#voice-live-speaker").evaluate("""list =>{
            const last=list.querySelector("input:checked").closest("label");
            const text=last.querySelector(".vsp-tone");
            return list.scrollTop>0 && last.scrollWidth <= last.clientWidth+1 && text.clientHeight>=25;
        }"""))
        p.evaluate("""() => frame({type:"voice.reply",action:"realtime_reply",sessionId:"home-call",
            turnId:"sample",text:"The earlier request is still active."})""")
        expect(choices.last).to_be_checked()
        expect(choices.last).to_be_focused()
        choices.last.press("ArrowUp")
        expect(choices.nth(43)).to_be_checked()
        choices.nth(43).press("Escape")
        expect(button).to_be_focused()
        self.action("nav",'[data-view="settings"]').click()
        expect(p.locator("#settings-layer")).to_be_visible()
        button.click()
        p.set_viewport_size(dict(width=390,height=844))
        slider=p.get_by_test_id("voice-speed-slider")
        expect(slider).to_be_visible()
        self.assertGreaterEqual(slider.bounding_box()["height"],44)
        self.assertTrue(menu.evaluate("p => p.scrollWidth <= p.clientWidth+1"))
        slider.press("Escape")
        expect(menu).to_have_count(0)
        expect(p.locator("#settings-layer")).to_be_visible()
        p.keyboard.press("Escape")
        expect(p.locator("#settings-layer")).to_be_hidden()
        self.assertEqual([url for url,_ in posts],["/api/voice/session/start"])
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))

    def test_voice_briefing_undo_and_pending_decision(self):
        p=self.page
        requests=self.workspace_voice_fixture({
            "/api/voice/dispatch":self.plan_dispatch(self.voice_plan("draft",correction=True),1),
            "/api/voice/snapshot":dict(projects=[
                dict(id="one",name="VectoCode",activeWorkersCount=1,needsOkCount=0,readyToShipCount=0),
                dict(id="two",name="VectoCheck",activeWorkersCount=0,needsOkCount=1,readyToShipCount=0)]),
        })
        form=p.locator("#voice-in")
        form.fill("Read my plan")
        form.press("Enter")
        panel=p.get_by_test_id("voice-plan")
        expect(panel.locator(".vplan-brief")).to_contain_text("1 awaiting approval")
        expect(panel.locator(".vplan-brief")).to_contain_text("1 in progress")
        form.fill("An unsent command")
        def ask(mode,plan,idx):
            self.home_replies["/api/voice/dispatch"]=self.plan_dispatch(plan,idx)
            self.action("voice-plan-question",f'[data-query="{mode}"]').click()
            expect(panel).to_have_attribute("data-plan-id",plan["planId"])
            expect(form).to_have_value("An unsent command")
        ask("undo",self.voice_plan("restored"),2)
        expect(panel.locator(".vplan-prompt").nth(1)).to_have_text("Run the full solver suite.")
        expect(panel.locator("del")).to_have_count(0)
        brief=self.voice_plan("brief")
        brief.update(phase="briefing",summary="One item needs approval.")
        ask("blocked",brief,3)
        expect(panel.locator("h2")).to_have_text("Workspace briefing")
        ask("read",self.voice_plan("restored"),4)
        self.assertEqual([body["transcript"] for path,body in requests if path.endswith("/dispatch")],
                         ["Read my plan","Undo that edit","What's blocked?","Read my plan"])
        result=self.voice_plan("outcome",phase="result")
        result["steps"][1]["reviewId"]="review-b"
        self.home_replies["/api/work/triage"]=dict(items=[
            dict(id="review-b",threadId="b",projectId="two",worktree="solver",status="pending",
                 bucket="Needs OK",title="Review this one task",reviewToken="version-1")])
        p.evaluate("f=>frame(f)",dict(type="voice.dispatch",sessionId="home-call",replyTurnId="already-applied",
                  clientAction=dict(type="voice_workspace",workspace=result)))
        self.action("voice-plan-decision").click()
        expect(p.locator('[data-thread-item="b"].active')).to_be_visible()
        expect(p.locator('[data-work-item="review-b"]')).to_be_visible()
        self.assertTrue(all(path in ("/api/voice/session/start","/api/voice/dispatch") for path,_ in requests))
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))

    def fleet_fixture(self):
        """Two reviewable targets. All engine, catalog and run responses are local fixtures."""
        import time
        calls, runs = [], []
        threads = [dict(id=k, projectId="one", title=t, worktree="main", model="alpha",
                        effort="medium", shieldMode="Balanced", gear="Quick")
                   for k, t in (("a", "Recover interrupted runs"), ("b", "Release checks"))]
        targets = [dict(provider="codex", model="alpha"), dict(provider="local", model="beta"),
                   dict(provider="local", model="missing")]
        workers = [
            dict(id="one", name="Source", role="Analyst", folder="src", task="Inspect the recovery path.",
                 check="Identify the failure", dependsOn=[], readOnly=True, requiredTools=[]),
            dict(id="two", name="Tests", role="Test engineer", folder="tests", task="Check the interrupted run.",
                 check="Exercise recovery", dependsOn=["one"], readOnly=True, requiredTools=[]),
            dict(id="three", name="Retry", role="Test engineer", folder="retry", task="Check a second interruption.",
                 check="Exercise retry", dependsOn=["one"], readOnly=True, requiredTools=[]),
        ]
        engine = dict(commit="157aec852ca50000", expires=120000, workers=workers, swap=False)
        def thread(route):
            threads[0].update(route.request.post_data_json)
            route.fulfill(json={"thread":threads[0]})
        def threads_api(route):
            if route.request.method == "GET":
                return route.fulfill(json={"threads":threads})
            row = dict(id="created", **route.request.post_data_json)
            threads.append(row)
            route.fulfill(json={"thread":row}, status=201)
        def preview(route):
            body = route.request.post_data_json
            team = []
            for w in body["workers"] or engine["workers"]:
                model = w.get("pin") or targets[int(engine["swap"] or body["localOnly"])]
                missing = model["model"] == "missing"
                team.append(dict(w, selected=None if missing else model, reason="This model is offline." if missing else "Available for this scope.",
                                 cost="Local compute" if model["provider"] == "local" else "Subscription allowance",
                                 tools=[], blockers=["Offline pin"] if missing else [], worktree="copy-" + w["id"]))
            blocks = [b for w in team for b in w["blockers"]]
            calls.append(dict(body, worktree="main", branch="main", ramCap=4, baseCommit=engine["commit"],
                              reviewVersion=engine.get("reviewVersion", "scope-one"),
                              shieldMode="Balanced", effort="medium", integrationWorktree="combined",
                              workers=team, blockers=blocks, ready=not blocks, reviewReason="No review requested.",
                              models=[dict(m,eligible=m["model"]!="missing",reason="Catalog entry",cost="Fixture") for m in targets],
                              expiresAtMs=int(time.time()*1000)+engine["expires"], approvalId=None if blocks else "once-"+str(len(calls))))
            route.fulfill(json=calls[-1])
        def start(route):
            run = dict(id="run_fleet_one", threadId=calls[-1]["threadId"], gear="VectoHive", status="running",
                       workerEvents=[], toolEvents=[], outputText="")
            runs.append(run)
            route.fulfill(json={"run":run}, status=202)
        def detail(route):
            team = [dict(w,status="running" if i==0 else "queued",summary="Working" if i==0 else "Waiting")
                    for i,w in enumerate(calls[-1]["workers"])]
            route.fulfill(json=dict(calls[-1], id="run_fleet_one", status="running", workers=team,
                                    integrationStatus="waiting"))
        routes = {"/api/fleet/preview":preview, "/api/fleet/start":start, "/api/fleet/runs/run_fleet_one":detail,
                  "/api/fleet/runs/run_fleet_one/workers/one/stop":dict(ok=True), "/api/threads":threads_api,
                  "/api/threads/a":thread, "/api/threads/a/runs":dict(runs=runs)}
        posts = self.fixture(routes, threads=threads)
        return engine, calls, posts, routes

    def test_platinum_fleet_review_and_assignment_controls(self):
        p = self.page
        engine, calls, posts, routes = self.fleet_fixture()
        self.choose("a")
        p.locator("#gear-btn").click()
        expect(p.locator("#menu-gear [role=radio]")).to_have_count(3)
        p.locator("#menu-gear [data-id=Quick]").press("End")
        expect(p.locator("#gear-btn")).to_contain_text("VectoFleet")
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield", "Balanced")
        self.prompt.fill("Inspect recovery and retry")
        self.action("send").click()
        expect(self.action("fleet-start")).to_be_enabled()
        self.action("fleet-customize").click()
        expect(p.locator(".fleet-map .fleet-node")).to_have_count(2)
        expect(p.locator(".fleet-counter")).to_have_text("2")
        expect(p.locator(".fleet-map svg g")).to_have_count(1)
        expect(p.locator(".fleet-disclosure")).to_contain_text("157aec852ca5")
        expect(p.locator(".fleet-disclosure")).to_contain_text("Uncommitted edits")
        expect(self.prompt).to_have_value("Inspect recovery and retry")
        self.assertEqual(1, len(calls))
        expect(self.action("fleet-start")).to_be_enabled()
        self.action("fleet-member",'[data-id="two"]').click()
        self.action("fleet-member",'[data-id="three"]').click()
        expect(p.locator(".fleet-task")).to_contain_text("second interruption")
        self.action("fleet-edit").click()
        p.locator("#fleet-task").fill("Inspect retry at narrow width")
        p.locator("#fleet-model").select_option("2")
        self.action("fleet-save").click()
        self.action("fleet-recheck").click()
        expect(p.locator(".vc-work-error")).to_contain_text("Offline pin")
        expect(self.action("fleet-start")).to_be_disabled()
        self.assertEqual({"provider":"local","model":"missing"}, calls[-1]["workers"][2]["pin"])
        self.action("fleet-edit").click()
        p.locator("#fleet-model").select_option("1")
        self.action("fleet-save").click()
        self.action("fleet-recheck").click()
        expect(self.action("fleet-start")).to_be_enabled()
        self.assertEqual("Inspect retry at narrow width", calls[-1]["workers"][2]["task"])
        self.assertFalse(any(path.endswith("/start") or path.endswith("/runs") for path,_ in posts))
        self.prompt.fill("Preserve this next draft")
        self.action("fleet-start").click()
        expect(self.action("fleet-stop",'[data-id="three"]')).to_be_visible()
        self.action("fleet-member",'[data-id="one"]').click()
        expect(self.action("fleet-stop",'[data-id="one"]')).to_be_visible()
        starts = [body for path,body in posts if path.endswith("/start")]
        self.assertEqual([dict(projectId="one",threadId="a",approvalId=calls[-1]["approvalId"],confirmed=True)], starts)
        expect(self.prompt).to_have_value("Preserve this next draft")
        self.action("fleet-stop",'[data-id="one"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("Source")
        p.locator("[data-no]").click()
        self.assertFalse(any(path.endswith("/stop") for path,_ in posts))
        self.action("fleet-stop",'[data-id="one"]').click()
        p.locator("[data-yes]").click()
        expect(p.locator("#toasts")).to_contain_text("Stop requested")
        self.assertEqual([("/api/fleet/runs/run_fleet_one/workers/one/stop",dict(projectId="one",threadId="a",confirmed=True))],
                         [(path,body) for path,body in posts if path.endswith("/stop")])

    def test_fleet_new_chat_drift_expiry_and_stale_response(self):
        p = self.page
        engine, calls, posts, routes = self.fleet_fixture()
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        self.prompt.fill("Inspect retry")
        self.action("send").click()
        expect(self.action("fleet-start")).to_be_enabled()
        self.assertEqual("created", calls[0]["threadId"])
        self.assertEqual(1, len([path for path,_ in posts if path=="/api/threads"]))
        engine["reviewVersion"] = "hidden-policy-change"
        self.action("fleet-start").click()
        self.assertFalse(any(path.endswith("/start") for path,_ in posts))
        self.action("fleet-customize").click()
        expect(p.locator(".vc-work-error")).to_contain_text("routing or checkout changed")
        expect(self.action("fleet-start")).to_be_disabled()
        self.action("fleet-recheck").click()
        expect(self.action("fleet-start")).to_be_enabled()
        engine["swap"] = True
        self.action("fleet-recheck").click()
        expect(p.locator(".vc-work-error")).to_contain_text("routing or checkout changed")
        expect(self.action("fleet-start")).to_be_disabled()
        self.action("fleet-recheck").click()
        expect(self.action("fleet-start")).to_be_enabled()
        engine.update(commit="3e7b3a0aa234",expires=350)
        self.action("fleet-recheck").click()
        expect(p.locator(".vc-work-error")).to_contain_text("routing or checkout changed")
        self.action("fleet-recheck").click()
        expect(p.locator(".vc-work-error")).to_contain_text("Approval expired")
        expect(self.action("fleet-start")).to_be_disabled()
        delayed = []
        routes["/api/fleet/preview"] = lambda route: delayed.append(route)
        self.action("fleet-recheck").click()
        expect(self.action("fleet-recheck")).to_be_disabled()
        self.choose("b")
        delayed.pop().fulfill(json=calls[-1])
        expect(p.locator(".fleet-map")).to_have_count(0)
        expect(self.prompt).to_have_value("")
        self.choose("created")
        expect(self.prompt).to_have_value("Inspect retry")
        self.assertFalse(any(path.endswith("/start") or path.endswith("/runs") for path,_ in posts))

    def test_fleet_map_high_headcount_roles_and_narrow_view(self):
        p = self.page
        engine, calls, posts, routes = self.fleet_fixture()
        engine["workers"] = [dict(id=f"a{i}",name=f"Agent {i+1:02}",role=f"Role {i%8+1}",
            folder=f"part{i}",task=f"Task {i+1}",check="Test the assignment",readOnly=True,
            dependsOn=[] if i%8<3 else [f"a{i%8-3}"],requiredTools=[]) for i in range(15)]
        self.choose("a")
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        p.locator("#fleet-goal").fill("Review the full plan")
        p.locator("#fleet-setup summary").first.click()
        p.locator("#fleet-local").check()
        p.locator("#fleet-slots").fill("4")
        p.locator("#fleet-slots").press("Tab")
        self.action("fleet-preview").click()
        self.action("fleet-customize").click()
        expect(p.locator(".fleet-node")).to_have_count(8)
        expect(p.locator(".fleet-counter")).to_have_count(7)
        expect(p.locator(".fleet-status")).to_contain_text("15 agents")
        self.assertTrue(calls[-1]["localOnly"])
        self.assertEqual(4,calls[-1]["maxParallel"])
        self.action("fleet-view",'[data-id="list"]').click()
        expect(p.locator(".fleet-rows button")).to_have_count(15)
        self.action("fleet-member",'[data-id="a14"]').press("Enter")
        expect(p.locator(".fleet-task")).to_contain_text("Task 15")
        for width,height in [(1360,800),(390,844)]:
            p.set_viewport_size(dict(width=width,height=height))
            if width < 860 and not p.locator("body.m-rp").count():
                self.action("toggle-rp").click()
            expect(p.locator(".fleet-task")).to_be_visible()
            self.assertTrue(p.locator(".vc-work-page").evaluate("e=>e.scrollWidth<=e.clientWidth+1"))
        self.action("fleet-edit").click()
        expect(p.locator("#fleet-task")).to_have_value("Task 15")
        self.assertTrue(p.locator(".vc-work-page").evaluate("e=>e.scrollWidth<=e.clientWidth+1"))
        self.assertFalse(any(path.endswith("/start") for path,_ in posts))

    def test_director_approval_and_revision_checks(self):
        import time
        p = self.page
        run = dict(id="path",threadId="a",gear="VectoFlow",status="running",workerEvents=[],toolEvents=[],outputText="")
        runs = []
        review = dict(status="pending",reason="Needs a fresh opinion",required=False)
        checks = [dict(kind=kind,status="pending",reason="Requires confirmation") for kind in ["lint","build","tests","ui","ux"]]
        checks[0]["command"] = "npm run lint"
        report = dict(runId="path", worker=None, worktree="main", revision="fingerprint", freshness="current",
                      checks=checks, review=review)
        def run_api(route):
            if route.request.method == "POST":
                runs.append(run)
                return route.fulfill(json=dict(run=run), status=202)
            return route.fulfill(json=dict(runs=runs))
        def plan_api(route):
            if route.request.method == "POST":
                run.update(status="completed",outputText="Completed")
                return route.fulfill(json=dict(runId="path",status="approved"))
            return route.fulfill(json=dict(status="awaiting_approval",plan="Inspect the failing check before editing.",
                                          approvalId="approve-path",expiresAtMs=int(time.time()*1000)+30000))
        def verification(route):
            if route.request.method == "POST":
                body = route.request.post_data_json
                if body["action"] == "run":
                    checks[0].update(status="passed",reason="Exit code 0")
                elif body["action"] == "ux":
                    checks[-1].update(status="passed" if body["passed"] else "failed",reason=body["note"])
                elif body["action"] == "review":
                    review.update(status="reported",reason="A separate assessment was recorded.")
            route.fulfill(json=dict(reports=[report]))
        routes = {"/api/threads/a/runs":run_api, "/api/threads/a/runs/path/plan":plan_api,
                  "/api/runs/path/verification":verification,
                  "/api/commands/execute":dict(ok=True,command="/path",
                      uiAction=dict(type="set_gear",gear="VectoFlow",requirePlanApproval=True)),
                  "/api/threads/a":lambda route: route.fulfill(json={"thread":dict(id="a",title="Task",projectId="one",
                      gear=route.request.post_data_json.get("gear","Quick"),worktree="main",shieldMode="Balanced")}),
                  "/api/providers":dict(providers=[dict(id="local",name="Fixture",models=["local:mock-model"],installed=True)])}
        posts = self.fixture(routes)
        self.choose("a")
        p.locator("#gear-btn").click()
        gear_items = p.locator('#menu-gear [data-act="pick-gear"]')
        expect(gear_items).to_have_count(2)
        expect(p.locator("#menu-gear [data-id=Quick]")).to_contain_text("VectoSpark")
        expect(p.locator("#menu-gear [data-id=VectoHive]")).to_contain_text("VectoFleet")
        expect(p.locator("#menu-gear [data-id=Orchestrator]")).to_have_count(0)
        expect(p.locator("#mode-hold")).to_have_count(0)
        p.keyboard.press("Escape")
        self.prompt.fill("/path")
        self.action("send").click()
        self.prompt.fill("Check the UI")
        self.action("send").click()
        expect(p.locator(".vc-proof-text")).to_contain_text("before editing")
        run_posts = [b for url,b in posts if url.endswith("/runs")]
        self.assertEqual(("VectoFlow",True), tuple(run_posts[0][k] for k in ("gear","requirePlanApproval")))
        self.assertFalse(any(url.endswith("/plan") for url,_ in posts))
        self.action("plan-approve").click()
        expect(p.locator("#rp-body")).to_contain_text("Plan approved")
        self.assertEqual([dict(approvalId="approve-path",confirmed=True)], [b for url,b in posts if url.endswith("/plan")])
        self.action("run-checks").click(timeout=10000)
        expect(p.locator(".vc-proof-row")).to_have_count(5)
        self.action("check-decision",'[data-action="run"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("npm run lint")
        p.locator("[data-no]").click()
        self.assertFalse(any(url.endswith("/verification") for url,_ in posts))
        self.action("check-decision",'[data-action="run"]').click()
        p.locator("[data-yes]").click()
        expect(p.locator(".vc-report")).to_contain_text("Exit code 0")
        self.action("check-decision",'[data-action="ux-fail"]').click()
        p.locator(".overlay-bg input").fill("Narrow view loses keyboard focus")
        p.locator(".overlay-bg input").press("Enter")
        expect(p.locator(".vc-report")).to_contain_text("loses keyboard focus")
        self.action("check-decision",'[data-action="review"]').click()
        expect(p.locator(".overlay-bg")).to_contain_text("mock-model")
        expect(p.locator(".overlay-bg")).to_contain_text("masked excerpt")
        p.locator("[data-yes]").click()
        expect(p.locator(".vc-report")).to_contain_text("separate assessment")
        actions = [b for url,b in posts if url.endswith("/verification")]
        self.assertEqual(["run","ux","review"],[a["action"] for a in actions])
        self.assertTrue(all(a["revision"]=="fingerprint" and a["threadId"]=="a" and a["confirmed"] for a in actions))
        self.assertEqual({"provider":"local","model":"mock-model"}, actions[-1]["reviewer"])
        report["freshness"] = "stale"
        self.action("check-refresh").click()
        expect(p.locator(".vc-report")).to_contain_text("Previous results only")
        expect(self.action("check-decision")).to_have_count(0)
        p.locator("#gear-btn").click()
        expect(p.locator('#menu-gear [data-act="pick-gear"]')).to_have_count(2)
        expect(p.locator("#mode-hold")).to_have_count(0)

    def test_fleet_spanish_cleanup_and_local_controls(self):
        p = self.page
        engine, calls, posts, routes = self.fleet_fixture()
        self.choose("a")
        p.get_by_test_id("language-toggle").click()
        p.locator("#gear-btn").click()
        self.action("pick-gear",'[data-id="VectoHive"]').click()
        p.locator("#fleet-setup summary").first.click()
        p.locator("#mode-review").check()
        p.locator("#fleet-goal").fill("Comprueba la recuperación")
        expect(self.action("fleet-preview")).to_contain_text("Revisar equipo")
        self.action("fleet-preview").click()
        expect(p.locator(".fleet-brief")).to_contain_text("Los cambios sin confirmar")
        self.action("fleet-customize").click()
        expect(self.action("fleet-recheck")).to_contain_text("Volver a comprobar")
        expect(p.locator(".fleet-disclosure")).to_contain_text("Los cambios sin confirmar")
        expect(p.locator(".fleet-status")).to_contain_text("3 agentes")
        self.assertTrue(calls[-1]["independentReview"])
        self.action("fleet-add").click()
        p.locator("#fleet-name").fill("Otro agente")
        p.locator("#fleet-role").fill("Review")
        p.locator("#fleet-task").fill("Verifica errores")
        p.locator("#fleet-folder").fill("extra")
        p.locator("#fleet-check").fill("Prueba")
        p.locator("[data-assignment=dependency]").first.check()
        self.action("fleet-save").click()
        expect(self.action("fleet-start")).to_be_disabled()
        expect(p.locator(".fleet-detail")).to_contain_text("Otro agente")
        self.action("fleet-remove").click()
        p.locator("[data-yes]").click()
        expect(p.locator(".fleet-status")).to_contain_text("3 agentes")
        self.assertFalse(any(path.endswith("/start") for path,_ in posts))

    def media_fixture(self):
        p = self.page
        cap_path = "/api/threads/a/media-capability"
        jpeg = p.evaluate('''()=>{
            const c=document.createElement("canvas");
            c.width=16; c.height=16; return c.toDataURL("image/jpeg",.9)
        }''')
        cap = dict(supported=True,provider="codex",model="alpha",gear="Quick",
                   delivery="codex",destination="codex",maxFrames=4,
                   maxBytesPerFrame=327680,maxDimension=1920)
        result = dict(path="demo.mp4",sourceVersion="revision",startSec=0,endSec=30,
                      nextStartSec=30,durationSeconds=80,
                      keyframes=[dict(dataUrl=jpeg,timestampSec=i) for i in range(6)],
                      transcriptSegments=[dict(startSec=0,endSec=15,text="Verify this")],
                      transcriptStatus="ready",warnings=[])
        routes = {
            "/api/projects/one/files":{"entries":[dict(kind="file",path="demo.mp4",name="demo.mp4")]},
            "/api/media/inspect":dict(kind="video",mime="video/mp4",path="demo.mp4",name="demo.mp4",
                                      sizeBytes=1<<34,streamUrl="about:blank"),
            "/api/media/extract":result,cap_path:cap
        }
        threads=[dict(id=k,projectId="one",worktree="main",title=k,gear="Quick",
                      model="alpha",provider="codex",shieldMode="Balanced") for k in ("a","b")]
        posts=self.fixture(routes,threads=threads)
        self.choose("a")
        self.action("rp-tab",'[data-tab="files"]').click()
        self.action("tree-file").click()
        self.action("media-extract").click()
        expect(p.locator(".clip-frame")).to_have_count(6)
        return routes, posts, cap_path, cap

    def test_media_limits_rejection_and_text_only_consent(self):
        p=self.page
        routes, posts, cap_path, cap=self.media_fixture()
        routes[cap_path]=dict(cap,supported=False,reason="Model cannot accept images.")
        for i in range(5):
            self.action("media-toggle",f'[data-id="frame"][data-index="{i}"]').click()
        expect(p.locator('.clip-frame[aria-pressed="true"]')).to_have_count(4)
        expect(p.locator("#toasts")).to_contain_text("four frames")
        self.action("media-stage").click()
        expect(p.locator(".clip-error")).to_contain_text("Model cannot accept images")
        expect(p.locator("#env-chips")).to_be_empty()
        self.action("media-clear").click()
        self.action("media-toggle",'[data-id="segment"]').click()
        self.action("media-stage").click()
        expect(p.locator("#env-chips")).to_contain_text("1 speech clip")
        self.prompt.fill("Discuss this")
        self.action("send").click()
        expect(p.locator(".media-confirm")).to_contain_text("[00:00–00:15] Verify this")
        expect(p.locator(".media-confirm img")).to_have_count(0)
        self.assertFalse(any(path.endswith("/runs") for path,_ in posts))
        # No fallback to /messages if the reviewed delivery is refused.
        with p.expect_response("**/threads/a/runs"):
            p.locator("[data-yes]").click()
        expect(p.locator("#toasts")).to_contain_text("Unavailable")
        expect(p.locator("#env-chips")).to_contain_text("1 speech clip")
        expect(self.prompt).to_have_value("Discuss this")
        payloads=[body for path,body in posts if path.endswith(("/runs","/messages"))]
        self.assertEqual(1,len(payloads))
        self.assertEqual("codex",payloads[0]["provider"])
        self.assertNotIn("mediaFrames",payloads[0])
        self.assertNotIn("demo.mp4",str(payloads))

    def test_media_stale_destination_and_reload(self):
        p=self.page
        routes, posts, cap_path, cap=self.media_fixture()
        self.action("media-toggle",'[data-id="frame"]').click()
        self.action("media-stage").click()
        expect(p.locator("#env-chips")).to_contain_text("1 frame")
        self.prompt.fill("Review this")
        routes[cap_path]=dict(cap,destination="changed")
        self.action("send").click()
        expect(p.locator("#toasts")).to_contain_text("destination changed")
        expect(p.locator(".media-confirm")).to_have_count(0)
        self.assertFalse(any(path.endswith("/runs") for path,_ in posts))
        self.choose("b")
        expect(p.locator("#env-chips")).to_be_empty()
        self.choose("a")
        expect(p.locator("#env-chips")).to_contain_text("1 frame")
        self.assertNotIn("data:image/jpeg",p.evaluate("JSON.stringify([sessionStorage,localStorage])"))
        p.reload()
        self.choose("a")
        expect(p.locator("#env-chips")).to_be_empty()

    def test_media_delayed_capability_and_invalid_clip(self):
        p=self.page
        routes, posts, cap_path, cap=self.media_fixture()
        result=routes["/api/media/extract"]
        routes["/api/media/extract"]=dict(result,path="wrong.mp4")
        self.action("media-extract").click()
        expect(p.locator(".clip-error")).to_contain_text("could not verify")
        routes["/api/media/extract"]=dict(result,transcriptSegments=[],transcriptStatus="unavailable")
        self.action("media-extract").click()
        expect(p.locator(".clip-lines")).to_contain_text("Transcription unavailable")
        pending=[]
        routes[cap_path]=pending.append
        self.action("media-toggle",'[data-id="frame"]').click()
        with p.expect_request("**/media-capability?*"):
            self.action("media-stage").click()
        self.choose("b")
        with p.expect_response("**/media-capability?*"):
            pending[0].fulfill(json=cap)
        expect(p.locator("#env-chips")).to_be_empty()
        self.choose("a")
        expect(p.locator("#env-chips")).to_be_empty()
        self.assertFalse(any(path.endswith("/runs") for path,_ in posts))

    def reply_fixture(self, *, microphone=False):
        p=self.page
        p.set_default_timeout(18000)
        expect.set_options(timeout=14000)
        if microphone:
            self.mute_devices()
            p.add_init_script("""window.AudioContext=class{
              constructor(){this.sampleRate=16000;this.state='running'}
              createMediaStreamSource(){return {connect(){},disconnect(){}}}
              createGain(){return {gain:{value:0},connect(){}}}
              createScriptProcessor(){return window.replyPCM={connect(){},disconnect(){}}}
              close(){}
            };window.speakReply=()=>replyPCM.onaudioprocess({inputBuffer:{
              getChannelData:()=>new Float32Array(4800).fill(.14)
            }})""")
        msgs = [dict(id="question",threadId="a",role="user",kind="chat",
                     content="What did you find in the recovery flow?",
                     createdAt="2026-10-10T12:00:00Z"),
                dict(id="finding",threadId="a",role="assistant",kind="chat",
                     content="The checkpoint is intact. The retry starts in the right working copy and reads the latest saved changes.\n\n"
                             "I found one issue. The **retry counter** resets after reconnecting, so the next attempt appears to be the first.\n\n"
                             "I can keep the original count and add a test that reconnects twice.",
                     createdAt="2026-10-10T12:00:01Z")]
        msgs.extend([dict(id="first",threadId="a",role="user",kind="chat",
                          content="Can you check what happens after the desktop app reconnects?",
                          createdAt="2026-10-10T11:57:00Z"),
                     dict(id="context",threadId="a",role="assistant",kind="chat",
                          content="I’ll follow the request from the saved checkpoint to the retry banner. I’ll also check that the same working copy stays selected.",
                          createdAt="2026-10-10T11:57:01Z")])
        threads=[dict(id=k,projectId="one",worktree="main",title=title,gear="Quick",
                      model="claude-sonnet-4-6",provider="claude",shieldMode="Balanced")
                 for k,title in (("a","Recover interrupted runs"),("b","Check the desktop layout"))]
        routes={"/api/projects":{"projects":[dict(id="one",name="VectoCode")]},
                "/api/projects/one/files":{"entries":[dict(kind=k,path=n,name=n) for k,n in [
                    ("dir","crates"),("dir","docs"),("dir","tests"),("dir","ui"),("file","Cargo.toml"),("file","README.md")]]},
                "/api/threads/a/messages":{"messages":msgs}, "/api/threads/b/messages":{"messages":[dict(msgs[1],threadId="b")]},
                "/api/voice/status":dict(config=dict(provider="openai_realtime",localVoiceSource="built_in",
                       localWhisperReady=True,localOnlyDictation=False,keychainConfigured={}),
                       state=dict(active=False,sessionState="idle"))}
        posts=self.fixture(routes,threads=threads)
        self.choose("a")
        expect(p.locator('[data-reply-source="finding"] strong')).to_have_text("retry counter")
        self.prompt.fill("Keep my draft for the next step.")
        return routes,posts,msgs

    def select_reply(self, *, drag=False, source="finding"):
        p=self.page
        host=p.locator(f'[data-reply-source="{source}"]')
        host.scroll_into_view_if_needed()
        rect=host.evaluate("""(el,drag)=>{
          const b=el.querySelector('strong'), r=document.createRange()
          r.setStart(b.previousSibling,b.previousSibling.textContent.indexOf('The '))
          r.setEnd(b.nextSibling, ' resets after reconnecting'.length)
          if (!drag) {getSelection().removeAllRanges();getSelection().addRange(r)}
          return r.getBoundingClientRect().toJSON()
        }""",drag)
        if drag:
            x,y=rect["left"]+0.5,rect["top"]+rect["height"]/2
            p.mouse.move(x,y)
            p.mouse.down()
            p.mouse.move(rect["right"]-0.5,y,steps=18)
            p.mouse.up()
        expect(self.action("reply-open")).to_be_visible()
        self.assertEqual("The retry counter resets after reconnecting",p.evaluate("getSelection().toString()"))
        return rect

    def test_chat_reply_pointer_quote_retry_and_draft(self):
        p=self.page
        routes,posts,msgs=self.reply_fixture()
        attempts=[]
        def submit(route):
            if route.request.method=="GET":
                return route.fulfill(json={"runs":[]})
            body=route.request.post_data_json
            attempts.append(body)
            if len(attempts)==1:
                return route.fulfill(status=503,json={"error":"Offline, please retry."})
            row=dict(id="reply",role="user",kind="chat",threadId="a",content=body["content"],
                     createdAt="2026-10-10T12:00:03Z")
            msgs.append(row)
            route.fulfill(status=202,json={"userMessage":row,"run":dict(id="reply1",threadId="a",status="completed")})
        routes["/api/threads/a/runs"]=submit
        self.action("rp-tab",'[data-tab="files"]').click()
        rect=self.select_reply(drag=True)
        bubble=p.locator("#reply-pop")
        self.assertLessEqual(bubble.bounding_box()["y"]+bubble.bounding_box()["height"],rect["top"])
        self.assertEqual(1,p.locator('[data-testid="highlight-popover"]').count())
        self.assertEqual([],attempts)
        if directory := os.environ.get("VC_REPLY_SHOTS"):
            p.mouse.move(650,500)
            p.screenshot(path=os.path.join(directory,"reply-bubble.png"),animations="disabled")
        self.action("reply-open").click()
        note=p.locator("#reply-note")
        expect(note).to_be_focused()
        expect(self.action("reply-send")).to_be_disabled()
        selected="The retry counter resets after reconnecting"
        expect(bubble.locator("blockquote")).to_have_text(selected)
        note.fill("Keep the original count and test two reconnects.")
        if directory:
            p.mouse.move(650,500)
            p.screenshot(path=os.path.join(directory,"reply-editor.png"),animations="disabled")
        self.action("reply-send").click()
        expect(bubble.locator("[role=status]")).to_contain_text("Reply kept")
        expect(note).to_have_value("Keep the original count and test two reconnects.")
        expect(self.prompt).to_have_value("Keep my draft for the next step.")
        self.action("reply-send").click()
        expect(bubble).to_have_count(0)
        expect(p.locator('[data-reply-source="reply"]')).to_contain_text(selected)
        self.assertEqual(2,len(attempts))
        self.assertEqual(attempts[0],attempts[1])
        self.assertEqual("> "+selected+"\n\nKeep the original count and test two reconnects.",attempts[0]["content"])
        self.assertEqual(dict(messageId="finding",projectId="one",worktree="main",threadId="a",
                              expectedContent=msgs[1]["content"],selection=selected),attempts[0]["replyTo"])
        self.assertFalse(any(path.endswith("/messages") for path,_ in posts))
        expect(self.prompt).to_have_value("Keep my draft for the next step.")

    def test_chat_reply_keyboard_and_scope(self):
        p=self.page
        routes,posts,msgs=self.reply_fixture()
        user=p.locator('[data-reply-source="question"]')
        user.focus()
        p.keyboard.press("Shift+ArrowRight")
        expect(self.action("reply-open")).to_be_visible()
        p.keyboard.press("Enter")
        expect(p.locator("#reply-note")).to_be_focused()
        expect(p.locator("#reply-pop blockquote")).to_have_text("W")
        p.keyboard.press("Escape")
        expect(p.locator("#reply-pop")).to_have_count(0)
        user.focus()
        p.keyboard.press("Enter")
        note=p.locator("#reply-note")
        expect(note).to_be_focused()
        expect(p.locator("#reply-pop blockquote")).to_have_text(msgs[0]["content"])
        note.fill("Check the user message.")
        p.keyboard.press("Shift+Enter")
        self.assertFalse(posts)
        self.action("reply-close").click()
        self.select_reply()
        self.action("reply-open").click()
        note.fill("Scope A only")
        self.choose("b")
        expect(p.locator("#reply-pop")).to_have_count(0)
        self.select_reply()
        self.action("reply-open").click()
        expect(note).to_have_value("")
        self.choose("a")
        self.select_reply()
        self.action("reply-open").click()
        expect(note).to_have_value("Scope A only")
        p.set_viewport_size(dict(width=390,height=760))
        p.wait_for_function("()=>{const r=document.querySelector('#reply-pop').getBoundingClientRect();return r.x>=0&&r.right<=innerWidth&&r.bottom<=innerHeight}")
        self.action("reply-quote").click()
        expect(self.prompt).to_have_value("Keep my draft for the next step.\n\nScope A only")
        expect(p.locator("#env-chips")).to_contain_text("The retry counter")
        self.assertFalse(posts)

    def test_chat_reply_mic_is_local_editable_and_bound(self):
        p=self.page
        routes,posts,msgs=self.reply_fixture(microphone=True)
        pending=[]
        routes["/api/voice/transcribe"]=pending.append
        self.select_reply()
        self.action("reply-mic").click()
        p.wait_for_function("grants.length===1")
        p.evaluate("grants[0]()")
        expect(self.action("reply-mic")).to_have_attribute("aria-pressed","true")
        note=p.locator("#reply-note")
        note.fill("Start here.")
        p.evaluate("speakReply()")
        with p.expect_request("**/voice/transcribe?engine=whisper") as request:
            self.action("reply-mic").click()
        self.assertTrue(request.value.post_data_json["localOnly"])
        expect(self.action("reply-mic")).to_have_attribute("aria-busy","true")
        note.press("Enter")
        expect(p.locator("#reply-pop [role=status]")).to_contain_text("Wait for transcription")
        self.assertFalse(any(path.endswith("/runs") for path,_ in posts))
        pending.pop().fulfill(json={"text":"Then check the count."})
        expect(note).to_have_value("Start here. Then check the count.")
        note.fill("Use only corrected words.")
        saved=dict(id="draft",status="draft",threadId="a",projectId="one",worktree="main",targetKind="thread_quote")
        routes["/api/review/comments"]=lambda r:r.fulfill(json={"comments":[saved]} if r.request.method=="GET" else {"comment":saved})
        self.action("reply-batch").click()
        expect(p.locator("#reply-pop")).to_have_count(0)
        stored=[body for path,body in posts if path.endswith("/comments")][0]
        self.assertEqual("Use only corrected words.",stored["body"])
        self.assertNotIn("voiceTranscript",stored)
        self.select_reply()
        self.action("reply-mic").click()
        p.wait_for_function("grants.length===2")
        self.choose("b")
        p.evaluate("grants[1]()")
        p.wait_for_function("trackStops===2")
        self.assertEqual(0,p.evaluate("recStarts"))
        self.assertFalse(any(path.endswith("/runs") for path,_ in posts))
        expect(p.locator("#reply-pop")).to_have_count(0)
        expect(self.prompt).to_have_value("")

    def test_chat_reply_stale_source_is_blocked(self):
        p=self.page
        routes,posts,msgs=self.reply_fixture()
        self.select_reply()
        self.action("reply-open").click()
        note=p.locator("#reply-note")
        note.fill("Save this draft during revalidation.")
        def stale(route):
            if route.request.method=="GET":
                return route.fulfill(json={"runs":[]})
            msgs[1]["content"]="A revised answer still mentions the **retry counter**."
            route.fulfill(status=409,json={"error":"The source has changed."})
        routes["/api/threads/a/runs"]=stale
        with p.expect_response("**/threads/a/runs"):
            note.press("Enter")
        expect(p.locator("#reply-pop [role=status]")).to_contain_text("message or chat changed")
        expect(note).to_have_value("Save this draft during revalidation.")
        expect(self.action("reply-send")).to_be_disabled()
        expect(self.action("reply-mic")).to_be_disabled()
        note.press("Enter")
        self.assertEqual(1,len(posts))
        self.action("reply-close").click()
        expect(self.prompt).to_have_value("Keep my draft for the next step.")

    def test_chat_reply_scroll_and_existing_call(self):
        p=self.page
        routes,posts,msgs=self.reply_fixture(microphone=True)
        routes["/api/voice/status"]["state"]=dict(active=True,sessionId="existing",sessionState="listening")
        msgs.append(dict(id="block",role="assistant",threadId="a",kind="chat",
                         content="Additional details. "*360,createdAt="2026-10-10T12:00:04Z"))
        with p.expect_response("**/voice/status"):
            p.reload()
        self.choose("a")
        p.locator('[data-reply-source="finding"]').evaluate('n=>n.scrollIntoView({block:"center"})')
        self.select_reply()
        before=p.locator("#reply-pop").bounding_box()["y"]
        p.locator("#thread-scroll").evaluate("el=>el.scrollTop+=35")
        p.wait_for_function("before=>Math.abs(document.querySelector('#reply-pop').getBoundingClientRect().top-before)>20",arg=before)
        self.action("reply-mic").click()
        expect(p.locator("#toasts")).to_contain_text("Finish voice")
        expect(p.locator("#reply-note")).to_be_editable()
        self.assertEqual([0,0],p.evaluate("[grants.length,recStarts]"))
        self.assertFalse(any(path.endswith("/runs") for path,_ in posts))

    def compact_fixture(self, *, long_labels=False):
        p=self.page
        p.set_default_timeout(18000)
        expect.set_options(timeout=16000)
        p.set_viewport_size(dict(width=1920,height=1154))
        p.add_init_script("""localStorage.setItem("vc.sbWidth","479")
        localStorage.setItem("vc.rpWidth","912")
        localStorage.setItem("vc.rpTab",JSON.stringify("browser"))
        localStorage.setItem("vc.rpManual","1")""")
        branch="recovery/restore-previous-checkpoint-after-reconnecting"
        model="claude-sonnet-4-6"
        messages=[dict(id="question",role="user",threadId="a",kind="chat",
                       content="What happens when the desktop app reconnects midway through a task?",
                       createdAt="2026-12-01T18:00:00Z"),
                  dict(id="answer",role="assistant",threadId="a",kind="chat",
                       content="The saved checkpoint is intact. The app opens the same working copy, but **the retry count resets** after reconnecting.\n\n"
                               "I’ll keep the original count and test two consecutive reconnects.",
                       createdAt="2026-12-01T18:00:02Z"),
                  dict(id="again",role="user",threadId="a",kind="chat",
                       content="Check that keyboard focus also returns to the interrupted task.",
                       createdAt="2026-12-01T18:00:04Z")]
        runs=[dict(id="run-checkpoints",threadId="a",gear="Quick",provider="claude",model=model,
                   status="completed",finalMessageId="answer",elapsedMs=4200,workerEvents=[],
                   toolEvents=[dict(name="Read",status="done",detail="desktop/recovery/Checkpoint.ts")],
                   outputText="The checkpoint file is readable.",startedAt="2026-12-01T18:00:01Z"),
              dict(id="run-reconnect",threadId="a",gear="Quick",provider="claude",model=model,
                   status="running",startedAt="2026-12-01T18:00:05Z",
                   workerEvents=[dict(worker="Recovery",provider="claude",worktree=branch,
                                      summary="Reading the interrupted task",status="running")],
                   toolEvents=[dict(name="Read",detail="desktop/recovery/components/ResumeInterruptedRun.tsx",status="done"),
                               dict(name="Find",detail="restoreKeyboardFocus in desktop/recovery/handlers",status="done"),
                               dict(name="Test",detail="recovery/desktop/specs/restores-the-previous-task-after-reconnecting.spec.ts",status="running")],
                   outputText="Checking which element regains focus after the second reconnect.")]
        threads=[dict(id="a",title="Recover interrupted runs",projectId="one",worktree="safe-copy",
                      provider="claude",model=model,gear="Quick",shieldMode="Balanced",status="running"),
                 dict(id="b",title="Test the desktop layout",projectId="one",worktree="main",gear="Quick")]
        routes={"/api/projects":{"projects":[dict(id="one",name="VectoCode Desktop")]},
                "/api/projects/one/worktrees":{"worktrees":[dict(name="main",branch="main",isMain=True),
                      dict(name="safe-copy",branch=branch,isMain=False)]},
                "/api/threads/a/messages":{"messages":messages},
                "/api/threads/a/runs":{"runs":runs},
                "/api/threads/a/context":dict(tokenCount=32000,tokenBudget=128000,
                    budgetSource="model_option",usageSource="estimated",activeWorktree="safe-copy"),
                "/api/browser/live/status":dict(running=False,chromiumAvailable=True,url="http://localhost:3000",
                                              width=1000,height=840,title="",visible=False)}
        if long_labels:
            long="interrupted-recovery-"*14
            threads[0].update(title=long,model="local:"+long,shieldMode="Full Auto")
            routes["/api/projects"]["projects"][0]["name"]=long
            routes["/api/projects/one/worktrees"]["worktrees"][1]["branch"]=long
            runs[1]["workerEvents"][0].update(worker=long,provider=long,summary=long)
            runs[1]["toolEvents"][0].update(name=long,detail=long)
            runs[1]["outputText"]="checkpoint-"+long*24
            messages[1]["content"]+="\n\n```text\n"+long+"\n```"
        posts=self.fixture(routes,threads=threads)
        self.choose("a")
        self.action("rp-tab",'[data-tab="browser"]').click()
        expect(p.locator("#brw-url")).to_be_visible()
        if long_labels:
            toggle=self.action("toggle-run",'[data-id="run-reconnect"]')
            expect(toggle).to_have_attribute("aria-expanded","false")
            toggle.click()
        expect(p.locator(".live-tool-row:visible")).to_have_count(3)
        self.prompt.fill("Keep the working copy unchanged while you check the retry.")
        p.mouse.move(40,1100)
        p.wait_for_timeout(300)
        return routes,posts

    def split_widths(self):
        return self.page.evaluate("['sidebar','center','rp'].map(id=>document.getElementById(id).offsetWidth)")

    def compact_shot(self,name):
        if directory:=os.environ.get("VC_SPLIT_SHOTS"):
            self.page.mouse.move(330,690)
            self.page.wait_for_timeout(250)
            self.page.screenshot(path=os.path.join(directory,name+".png"),animations="disabled")

    def drag_separator(self, selector, x):
        p=self.page
        r=p.locator(selector).bounding_box()
        p.mouse.move(r["x"]+r["width"]/2,r["y"]+100)
        p.mouse.down()
        p.mouse.move(x,r["y"]+100,steps=6)
        p.mouse.up()

    def assert_compact_bounds(self):
        p=self.page
        expect(p.locator("#gear-label")).to_be_hidden()
        expect(p.locator("#selected-model")).to_be_hidden()
        expect(p.locator("#shield-label")).to_be_hidden()
        # All actions retain focusable real controls. Menus and long output
        # scroll inside their own viewports, never widening the chat.
        failures=p.evaluate("""()=>{
          const parent=document.getElementById('center').getBoundingClientRect()
          const issues=[]
          for (const selector of ['.thread-head','.thread-scroll','.composer-box','.live-run-body','.live-wk','.live-tool-row']) {
            for (const n of document.querySelectorAll('#center '+selector)) {
              if(n.scrollWidth>n.clientWidth+1) issues.push([selector,n.scrollWidth,n.clientWidth])
            }
          }
          const summary=document.querySelector('.thread-head .thread-summary')
          const box=summary?.getBoundingClientRect()
          if(!box||box.width<28||box.left<parent.left||box.right>parent.right||!summary.getAttribute('aria-label'))issues.push('summary button')
          const labels=['#menu-attach','#gear-btn','.env-local','#project-btn','#worktree-btn','#model-btn','#shield-btn','#ctx-ring','#dictate-btn','#mic-btn','#send-btn']
          const rects=labels.map(sel=>{
            const control=document.querySelector(sel)
            const n=sel==='#menu-attach'?control.previousElementSibling:control
            const r=n.getBoundingClientRect()
            if(r.left<parent.left-1||r.right>parent.right+1||r.width<24||r.height<24||
              !n.getAttribute('aria-label')||!n.title||!n.querySelector('svg')?.getBoundingClientRect().width) issues.push([sel,parent.width,r.width,r.height,r.x,r.y,n.title])
            return r
          })
          for(let i=0;i<rects.length;i++)for(let j=i+1;j<rects.length;j++){
            const a=rects[i],b=rects[j]
            if(a.right>b.left+.5&&b.right>a.left+.5&&a.top<b.bottom-.5&&b.top<a.bottom-.5)issues.push([labels[i],labels[j]])
          }
          if(parent.width>=400 && new Set(rects.map(r=>Math.round(r.y))).size!==1)issues.push('wrapped toolbar')
          return issues
        }""")
        self.assertEqual([],failures)

    def test_compact_split_composer_and_full_browser_restore(self):
        p=self.page
        routes,posts=self.compact_fixture()
        draft=self.prompt.input_value()
        self.assertEqual([479,529,912],self.split_widths())
        self.assert_compact_bounds()
        self.assertLess(p.locator(".composer-box").bounding_box()["height"],130)
        expect(p.locator(".lead-text").first).to_be_visible()
        font=p.locator(".lead-text").first.evaluate("el=>getComputedStyle(el).fontSize")
        self.compact_shot("after-529")
        self.drag_separator("#rp-resizer",450)
        narrow=self.split_widths()
        self.assertEqual([479,410,1031],narrow)
        self.assert_compact_bounds()
        expect(self.prompt).to_have_value(draft)
        self.assertLess(p.locator(".composer-box").bounding_box()["height"],140)
        self.compact_shot("after-max")
        self.action("toggle-rp-expand").click()
        self.assertEqual([0,0,1920],self.split_widths())
        expect(p.locator("#brw-url")).to_have_value("http://localhost:3000")
        self.compact_shot("after-full")
        p.keyboard.press("Escape")
        self.assertEqual(narrow,self.split_widths())
        expect(self.prompt).to_have_value(draft)
        self.assert_compact_bounds()
        self.compact_shot("after-return")
        p.locator("#rp-resizer").dblclick()
        self.assertEqual([479,881,560],self.split_widths())
        expect(p.locator("#gear-label")).to_be_visible()
        expect(p.locator("#selected-model")).to_be_visible()
        self.assertEqual(font,p.locator(".lead-text").first.evaluate("el=>getComputedStyle(el).fontSize"))
        expect(self.prompt).to_have_value(draft)
        self.compact_shot("after-reset")
        self.drag_separator("#rp-resizer",1916)
        self.assertEqual([479,1141,300],self.split_widths())
        self.drag_separator("#sb-resizer",25)
        self.assertEqual([208,1412,300],self.split_widths())
        self.drag_separator("#sb-resizer",785)
        self.assertEqual([500,1120,300],self.split_widths())
        self.drag_separator("#rp-resizer",500)
        self.assertEqual([500,410,1010],self.split_widths())
        self.assert_compact_bounds()
        self.assertEqual([],posts)

    def test_compact_long_output_keyboard_and_menus(self):
        p=self.page
        routes,posts=self.compact_fixture(long_labels=True)
        expect(p.locator(".compact-warning")).to_contain_text("Full Auto")
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield","Full Auto")
        draft=self.prompt.input_value()
        for width in (1920,1120,910,861,390,320):
            p.set_viewport_size(dict(width=width,height=824))
            p.wait_for_timeout(100)
            self.assert_compact_bounds()
            for mode in ("project","worktree","model","shield"):
                trigger=p.locator("#"+mode+"-btn")
                trigger.focus()
                p.keyboard.press("Enter")
                menu=p.locator("#menu-"+mode)
                expect(menu).to_be_visible()
                self.assertTrue(menu.evaluate("""m=>{
                    const b=m.getBoundingClientRect(), c=document.querySelector('#center').getBoundingClientRect()
                    return b.x>=c.x-1&&b.right<=c.right+1&&b.y>=0&&b.bottom<=innerHeight+1&&m.scrollWidth<=m.clientWidth+1
                }"""),(width,mode,menu.bounding_box()))
                p.keyboard.press("Escape")
                expect(trigger).to_be_focused()
            expect(self.prompt).to_have_value(draft)
            expect(p.locator("#shield-btn")).to_have_attribute("data-shield","Full Auto")
        self.assertEqual([],posts)

    def test_voice_mark_center_at_display_scales(self):
        self.mute_devices()
        self.page.emulate_media(reduced_motion="reduce")
        self.demo()
        self.choose("thr_d1")
        cdp = self.context.new_cdp_session(self.page)
        mark = self.page.locator("#voice-dock .voice-mark")
        self.page.locator("#mic-btn").click()
        expect(mark).to_be_visible()
        for scale, width in ((1, 1260), (2, 1440), (1.25, 1150)):
            cdp.send("Emulation.setDeviceMetricsOverride", dict(
                width=width, height=850, deviceScaleFactor=scale, mobile=False))
            self.page.wait_for_function("""() => {
              const c = document.querySelector('#voice-dock .voice-mark');
              return c.width === Math.round(c.clientWidth * devicePixelRatio);
            }""")
            # Use the painted pixels. The canvas box alone can be centered
            # while the artwork drifts into a corner on a high-density screen.
            offset = mark.evaluate("""c => {
              const w = c.width, h = c.height;
              const data = c.getContext('2d').getImageData(0, 0, w, h).data;
              let left = w, right = -1, top = h, bottom = -1;
              for (let i = 0; i < w * h; i++) {
                if (data[i * 4 + 3] < 128) continue;
                const x = i % w, y = Math.floor(i / w);
                left = Math.min(left, x); right = Math.max(right, x);
                top = Math.min(top, y); bottom = Math.max(bottom, y);
              }
              if (right < left) throw new Error("Missing voice mark");
              return Math.max(Math.abs(left + right + 1 - w), Math.abs(top + bottom + 1 - h)) / 2;
            }""")
            self.assertLessEqual(offset, 3, (scale, offset))

    def test_platinum_voice_dock(self):
        p = self.page
        self.mute_devices()
        self.demo()
        self.choose("thr_d1")
        self.prompt.fill("Keep this draft")
        p.locator("#mic-btn").click()
        d = p.locator("#voice-dock")
        expect(d.locator(".voice-view")).to_be_visible()
        expect(self.prompt).to_be_hidden()
        expect(d.locator(".voice-mark")).to_have_attribute("data-mode", "still")
        request = p.locator("#voice-in")
        request.fill("What is waiting?")
        d.locator('[data-act="voice-send"]').click()
        expect(request).to_have_value("")
        d.locator('[data-act="voice-bubble-expand"]').click()
        expect(d.locator("#voice-log")).to_contain_text("What is waiting?")
        d.locator('[data-act="voice-bubble-expand"]').click()
        d.locator('[data-act="voice-mute"]').click()
        request.fill("Unsent voice command")

        def no_overlap(container):
            problems = container.evaluate("""n=>{
              const buttons = [...n.querySelectorAll(".voice-mini button")];
              const intersects = (a,b) => a.left < b.right-1 && b.left < a.right-1 &&
                a.top < b.bottom-1 && b.top < a.bottom-1;
              const out = [], box = n.getBoundingClientRect();
              if (box.left < 0 || box.right > innerWidth || box.top < 0 || box.bottom > innerHeight)
                out.push("viewport");
              for (const name of ["#thread-scroll","#center .thread-head","#center .prompt-box",
                 "#rp","#sidebar","#settings-layer > #page"]) {
                const el = document.querySelector(name);
                if (el?.offsetWidth && !el.closest("[inert]") && !el.contains(n) && intersects(box,el.getBoundingClientRect())) out.push(name);
              }
              buttons.forEach((b,i)=>{
                const r=b.getBoundingClientRect();
                if(!b.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)) ||
                   buttons.slice(i+1).some(x=>intersects(r,x.getBoundingClientRect()))) out.push(b.dataset.act);
              });
              return out;
            }""")
            self.assertEqual([], problems)

        d.locator('[data-act="voice-collapse"]').click()
        expect(d.locator(".voice-mini")).to_be_visible()
        expect(self.prompt).to_have_value("Keep this draft")
        no_overlap(d)
        d.locator('[data-act="voice-collapse"]').click()
        expect(request).to_have_value("Unsent voice command")
        self.choose("thr_d2")
        bubble = p.locator("#voice-bubble")
        expect(bubble.locator(".vb-origin")).to_contain_text("Fix the login button on mobile")
        no_overlap(bubble)
        self.assertEqual("Fix the login button on mobile", bubble.locator(".vb-origin strong").inner_text())
        grip = bubble.locator("[data-voice-drag]")
        initial = bubble.bounding_box()
        grip.press("ArrowUp")
        self.assertLess(bubble.bounding_box()["y"], initial["y"])
        grip.press("Enter")
        no_overlap(bubble)
        point = grip.bounding_box()
        p.mouse.move(point["x"]+10, point["y"]+10)
        p.mouse.down()
        p.mouse.move(140, 180, steps=6)
        p.mouse.up()
        self.assertLess(bubble.bounding_box()["x"], 175)
        for width, height in [(390,844),(320,640),(1050,760),(1440,900)]:
            p.set_viewport_size(dict(width=width,height=height))
            expect(p.locator("#voice-bubble.floating")).to_have_count(0)
            p.wait_for_timeout(220)
            no_overlap(bubble)
            grip.press("ArrowRight")
            r = bubble.bounding_box()
            self.assertLessEqual(r["x"]+r["width"], width)
        grip.press("Enter")
        self.action("nav", '[data-view="settings"]').click()
        expect(bubble).to_be_visible()
        no_overlap(bubble)
        bubble.locator(".vb-origin").click()
        expect(request).to_have_value("Unsent voice command")
        expect(d.locator('[data-act="voice-mute"]')).to_have_attribute("aria-pressed", "true")
        d.locator('[data-act="voice-stop"]').click()
        expect(self.prompt).to_be_visible()
        expect(self.prompt).to_have_value("Keep this draft")
        self.assertEqual([0, 0], p.evaluate("[grants.length, recStarts]"))

    def test_context_meter_and_connector_scope(self):
        p = self.page
        queries = []
        threads = [dict(id=key, projectId="one", worktree="main", title=key, provider="fixture",
                        model="next-" + key, gear="Quick", shieldMode="Balanced") for key in ("a", "b")]

        def access(route):
            query = parse_qs(urlsplit(route.request.url).query)
            queries.append(query)
            model = query.get("model", ["default"])[0]
            entries = [
                dict(id="a", name="Notes " + model, kind="custom", state="allowed", source="Project", detail=""),
                dict(id="b", name="Local " + model, kind="inherited", state="configured", source="CLI", detail=""),
                dict(id="c", name="Sync", kind="plugin", state="blocked", source="Global", detail="Turned off"),
                dict(id="d", name="Calendar", kind="builtin", state="unavailable", source="App", detail="Offline"),
            ]
            route.fulfill(json=dict(provider="fixture", model=model, entries=entries))

        replies = {
            "/api/extensions/access": access,
            "/api/threads/a/context": dict(threadId="a", model="last-a", provider="fixture", tokenCount=118000,
                tokenBudget=200000, usageSource="estimated", budgetSource="app_default", providerContextWindow=None,
                autoCompact=dict(enabled=True, effectiveCeilingTokens=160000),
                breakdown=dict(filesTokens=None, toolsTokens=None, rulesTokens=2000, chatTokens=116000, memoryTokens=0),
                envVars=[dict(key="DEMO_NAME", value="hidden-value", layer="project")]),
            "/api/threads/b/context": dict(threadId="b", model="last-b", usageSource="unavailable", running=True,
                tokenCount=0, tokenBudget=0),
        }
        self.fixture(replies, threads=threads)
        self.choose("a")
        indicator = p.get_by_test_id("context-indicator")
        expect(indicator).to_have_text("≈59%")
        expect(indicator).to_have_attribute("data-source", "estimated")
        indicator.click()
        budget = p.get_by_test_id("chat-budget")
        expect(budget).to_contain_text("last-a")
        expect(budget).to_contain_text("Provider limit unknown")
        budget.locator(".ctx-ledger summary").click()
        expect(budget).to_contain_text("41.0%")
        expect(budget.locator("details .v")).to_have_text(["2.0k", "0", "Unavailable", "Unavailable", "116k"])
        compact = p.get_by_test_id("chat-compact")
        expect(compact).to_contain_text("160k tokens · 80%")
        expect(p.locator("#rp-body")).to_contain_text("DEMO_NAME")
        expect(p.locator("#rp-body")).not_to_contain_text("hidden-value")
        tools = p.get_by_test_id("context-connectors")
        expect(tools).to_contain_text("Notes next-a")
        expect(tools).to_contain_text("Inherited MCP")
        expect(tools.locator(".badge")).to_have_text(["Allowed", "Configured", "Blocked", "Unavailable"])
        self.assertIn(dict(project_id=["one"], thread_id=["a"], provider=["fixture"], model=["next-a"]), queries)
        self.choose("b")
        expect(indicator).to_have_text("—")
        expect(budget).to_contain_text("Token usage unavailable")
        expect(tools).to_contain_text("Notes next-b")
        expect(tools).not_to_contain_text("next-a")
        expect(self.action("compact-now")).to_be_disabled()
        self.action("new-chat").click()
        expect(budget).to_contain_text("Open or start a chat")
        p.locator("#shield-btn").click()
        self.action("pick-shield", '[data-id="Plan"]').click()
        expect(tools.locator(".badge")).to_have_text(["Blocked", "Blocked", "Blocked", "Unavailable"])
        expect(tools).to_contain_text("Plan mode blocks external tools.")
        self.assertNotIn("thread_id", queries[-1])
        self.action("toggle-lang").click()
        expect(tools).to_contain_text("El modo Plan bloquea las herramientas externas.")
        self.assertIn("Memoria del chat", indicator.get_attribute("aria-label"))
        p.set_viewport_size(dict(width=390, height=844))
        indicator.click()
        expect(tools).to_be_visible()
        self.assertLessEqual(p.locator("#rp-body .rp-scroll").evaluate("n=>n.scrollWidth-n.clientWidth"), 1)

    def test_compaction_retry_and_estimate(self):
        p = self.page
        ctx = dict(threadId="a", model="last-a", tokenCount=172000, tokenBudget=200000, usageSource="estimated",
                   autoCompact=dict(enabled=True, effectiveCeilingTokens=160000), compactionError="Retry when idle")
        requests = []
        posts = self.fixture({"/api/threads/a/context": ctx, "/api/threads/a/compact": requests.append})
        self.choose("a")
        self.prompt.fill("Keep my message")
        indicator = p.get_by_test_id("context-indicator")
        expect(indicator).to_have_text("≈86%")
        indicator.click()
        pane = p.get_by_test_id("chat-compact")
        expect(pane).to_contain_text("Cleanup threshold reached.")
        expect(pane).to_contain_text("Retry when idle")
        field = p.locator("#compact-focus")
        field.fill("Preserve test IDs")
        action = self.action("compact-now")
        action.click()
        expect(action).to_be_disabled()
        expect(indicator).to_have_text("…")
        requests[0].fulfill(status=409, json={"error": "Wait for the current run"})
        expect(action).to_be_enabled()
        expect(field).to_have_value("Preserve test IDs")
        action.click()
        expect(action).to_be_disabled()
        self.assertEqual([("/api/threads/a/compact", dict(reason="manual", focus="Preserve test IDs"))] * 2, posts)
        last = dict(id="one", reason="manual", createdAt="2026-01-02T03:04:05Z", beforeTokens=172000, afterTokens=18000)
        ctx.update(lastCompaction=last, tokenCount=18000, compactionError=None)
        requests[1].fulfill(json={"compaction": last})
        expect(indicator).to_have_text("≈9%")
        expect(field).to_have_value("")
        expect(pane).to_contain_text("172k → 18.0k")
        expect(self.prompt).to_have_value("Keep my message")
        ctx.update(tokenCount=210000, usageSource="measured", budgetSource="model_option", providerContextWindow=200000)
        self.action("refresh-context").click()
        expect(indicator).to_have_text("105%")
        expect(indicator).to_have_attribute("data-source", "measured")
        expect(p.get_by_test_id("chat-budget")).to_contain_text("Configured model window")

    def test_late_context_and_temporary_preview(self):
        p = self.page
        delayed = []
        replies = {
            "/api/threads/a/context": lambda route: delayed.append(route),
            "/api/threads/b/context": {"model": "Only B", "tokenCount": 90, "tokenBudget": 900},
            "/api/preview/validate-url": {"allowed": True, "normalizedUrl": self.url + "/preview"},
        }
        p.route("**/preview", lambda route: route.fulfill(content_type="text/html", body="<p>Fixture</p>"))
        self.fixture(replies)
        self.choose("a")
        self.action("rp-tab", '[data-tab="context"]').click()
        self.choose("b")
        expect(p.locator("#rp-body")).to_contain_text("Only B")
        self.assertTrue(delayed)
        for route in delayed:
            route.fulfill(json={"model": "Only A", "tokenCount": 50, "tokenBudget": 100})
        self.prompt.fill("Stay in B")
        expect(p.locator("#rp-body")).not_to_contain_text("Only A")
        self.action("rp-tab", '[data-tab="outputs"]').click()
        p.locator("#prev-url").fill(self.url + "/preview")
        self.action("open-url").click()
        expect(p.locator(".rev-note").first).to_contain_text("Temporary preview")
        expect(self.action("pin-toggle")).to_have_count(0)
        expect(self.action("decide")).to_have_count(0)
        expect(self.prompt).to_have_value("Stay in B")

    def test_file_retry_and_media_scope(self):
        p = self.page
        copies = [dict(name=key, branch=key, isMain=key == "main") for key in ("main", "other")]
        folder = "/api/projects/one/files"
        pending = []
        media = dict(kind="image", mime="image/png", name="logo.png", path="logo.png",
                     streamUrl="about:blank", sizeBytes=128)
        replies = {
            "/api/projects/one/worktrees": {"worktrees": copies},
            folder: lambda route: route.fulfill(status=503, json={"error": "Folder failed"}),
            "/api/media/inspect": media,
            "/api/media/extract": lambda route: pending.append(route),
        }
        posts = self.fixture(replies)
        self.choose("a")
        self.action("rp-tab", '[data-tab="files"]').click()
        expect(self.action("retry-folder")).to_be_visible()
        replies[folder] = {"entries": [dict(kind="file", path="logo.png", name="logo.png")]}
        self.action("retry-folder").click()
        self.action("tree-dir", '[data-wt="other"]').click()
        self.action("tree-file", '[data-wt="other"]').click()
        self.action("attach-media").click()
        expect(p.locator("#env-chips")).to_be_empty()
        expect(p.locator("#toasts")).to_contain_text("Select this worktree")
        with p.expect_request("**/api/media/extract"):
            self.action("media-extract").click()
        with p.expect_response("**/api/media/inspect"):
            self.action("tree-file", '[data-wt="main"]').click()
        with p.expect_response("**/api/media/extract"):
            pending[0].fulfill(json={"transcriptExcerpt": "Other copy"})
        expect(p.locator("#rp-body")).not_to_contain_text("Other copy")
        self.action("attach-media").click()
        expect(p.locator("#env-chips")).to_contain_text("@logo.png")
        self.action("send").click()
        expect(p.locator("#toasts")).to_contain_text("Add a message")
        self.assertEqual([body["worktree"] for _, body in posts], ["other", "other", "main"])

    def test_preview_rejection_keeps_inputs(self):
        p = self.page
        replies = {"/api/preview/validate-url": {"allowed": False, "reason": "Address refused"}}
        posts = self.fixture(replies)
        self.choose("a")
        self.action("rp-tab", '[data-tab="outputs"]').click()
        self.action("new-preview").click()
        p.locator("#np-title").fill("Draft preview")
        p.locator("#np-in").fill("<p>Keep draft</p>")
        p.locator('#np-kind [data-k="url"]').click()
        p.locator("#np-in").fill("http://localhost:3111")
        p.locator("[data-ok]").click()
        expect(p.locator("#toasts")).to_contain_text("Address refused")
        expect(p.locator("#np-in")).to_have_value("http://localhost:3111")
        p.locator('#np-kind [data-k="html"]').click()
        expect(p.locator("#np-in")).to_have_value("<p>Keep draft</p>")
        p.locator("[data-ok]").click()
        expect(p.locator("#toasts")).to_contain_text("Unavailable in fixture")
        expect(p.locator("#np-in")).to_have_value("<p>Keep draft</p>")
        self.assertEqual([path for path, _ in posts], ["/api/preview/validate-url", "/api/artifacts"])

    def test_delayed_file_and_missing_worktree(self):
        p = self.page
        projects = [dict(id=key, name=key) for key in ("one", "two")]
        threads = [dict(id="first", projectId="one", title="First chat", gear="Quick",
                        shieldMode="Full Auto", worktree="main"),
                   dict(id="second", projectId="two", title="Second chat", gear="Quick",
                        shieldMode="Guarded", worktree="missing")]
        replies = {
            "/api/health": {"ok": True}, "/api/projects": {"projects": projects},
            "/api/threads": {"threads": threads}, "/api/commands": {"commands": []},
            "/api/providers": {"providers": []}, "/api/settings": {"effective": {"shieldMode": "Balanced"}},
            "/api/work/triage": {"items": []}, "/api/artifacts": {"artifacts": []},
            "/api/projects/one/files": {"entries": [{"kind": "file", "name": "file", "path": "file"}]},
        }
        stale = []
        writes = []

        def api(route):
            path = urlsplit(route.request.url).path
            if route.request.method != "GET":
                writes.append(path)
            if path == "/api/projects/one/file-content":
                stale.append(route)
                return
            if path.endswith("/worktrees"):
                return route.fulfill(json={"worktrees": [dict(name="main", branch="main", isMain=True)]})
            if path.endswith("/messages"):
                return route.fulfill(json={"messages": []})
            if path.endswith("/runs"):
                return route.fulfill(json={"runs": []})
            if path in replies:
                return route.fulfill(json=replies[path])
            route.fulfill(status=404, json={"error": "Unavailable in fixture"})

        p.route("**/api/**", api)
        p.goto(self.url)
        expect(p.locator("#engine-pill")).to_have_text("engine on")
        self.choose("first")
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield", "Full Auto")
        self.action("rp-tab", '[data-tab="files"]').click()
        with p.expect_request("**/file-content?*"):
            self.action("tree-file").click()
        self.choose("second")
        expect(p.locator("#worktree-label")).to_contain_text("Unavailable")
        self.assertEqual(len(stale), 1)
        with p.expect_response("**/file-content?*"):
            stale[0].fulfill(json={"content": "Old project contents"})
        self.prompt.fill("Keep in second chat")
        self.action("send").click()
        expect(self.prompt).to_have_value("Keep in second chat")
        expect(p.locator("#rp-body")).not_to_contain_text("Old project contents")
        self.choose("first")
        self.action("new-chat").click()
        expect(p.locator("#shield-btn")).to_have_attribute("data-shield", "Balanced")
        self.assertEqual(writes, [])

    def test_review_retries_and_ownership(self):
        p = self.page
        posts = []
        comments = []
        threads = [dict(id=key, projectId="one", worktree="main", title=key, gear="Quick")
                   for key in ("current", "owner")]
        artifact = dict(id="preview", projectId="one", threadId="owner", kind="html",
                        title="Sample", version=7, status="pending")
        replies = {
            "/api/health": {"ok": True}, "/api/projects": {"projects": [{"id": "one", "name": "One"}]},
            "/api/threads": {"threads": threads}, "/api/commands": {"commands": []},
            "/api/providers": {"providers": []}, "/api/settings": {"effective": {}},
            "/api/work/triage": {"items": []}, "/api/artifacts": {"artifacts": [artifact]},
            "/api/review/comments": {"comments": comments},
        }

        def api(route):
            path = urlsplit(route.request.url).path
            if route.request.method == "GET":
                if path.endswith("/messages"):
                    return route.fulfill(json={"messages": []})
                if path.endswith("/runs"):
                    return route.fulfill(json={"runs": []})
                if path in replies:
                    return route.fulfill(json=replies[path])
                return route.fulfill(status=404, json={"error": "Unavailable in fixture"})
            body = route.request.post_data_json
            posts.append((path, body))
            if path == "/api/review/comments":
                if len(posts) == 1:
                    return route.fulfill(status=409, json={"error": "Save failed"})
                comments.append(dict(body, id="saved", pinNumber=1))
                return route.fulfill(json={"comment": comments[-1]})
            if path.endswith("/decision"):
                return route.fulfill(status=409, json={"error": "Version changed"})
            route.fulfill(status=400, json={"error": "Unexpected mutation"})

        p.route("**/api/**", api)
        p.goto(self.url)
        expect(p.locator("#engine-pill")).to_have_text("engine on")
        self.choose("current")
        self.action("rp-tab", '[data-tab="outputs"]').click()
        self.action("open-art").click()
        self.action("pin-toggle").click()
        self.action("pin-drop").click(position={"x": 2, "y": 2})

        def check_preview_pin():
            pin = p.locator(".pin-markers .pin")
            expect(pin).to_have_css("color", "rgb(255, 255, 255)")
            self.assertEqual(pin.evaluate('el => getComputedStyle(el, "::before").backgroundColor'),
                             "rgb(23, 26, 32)")
            # The disc stays in view at an edge without changing the saved point.
            self.assertTrue(pin.evaluate("""el => {
                const box = el.getBoundingClientRect(), layer = el.parentElement.getBoundingClientRect();
                return box.x + box.width / 2 >= layer.x + 18 && box.y + box.height / 2 >= layer.y + 18;
            }"""))

        check_preview_pin()
        p.locator("#pin-text").fill("Preserve this note")
        self.action("stage-mode", '[data-v="phone"]').click()
        expect(p.locator("#pin-text")).to_have_count(0)
        self.action("stage-mode", '[data-v="desktop"]').click()
        expect(p.locator("#pin-text")).to_have_value("Preserve this note")
        self.action("pin-save").click()
        expect(p.locator("#toasts")).to_contain_text("Save failed")
        expect(p.locator("#pin-text")).to_have_value("Preserve this note")
        self.action("pin-save").click()
        expect(p.locator("#pin-text")).to_have_count(0)
        expect(p.locator(".pin-markers button.pin")).to_have_count(1)
        check_preview_pin()
        expect(p.locator(".pin-layer button")).to_have_count(0)
        self.assertEqual(posts[0][1]["threadId"], "owner")
        self.assertEqual(posts[0][1]["projectId"], "one")
        self.assertEqual(posts[0][1]["worktree"], "main")
        self.assertEqual(posts[0][1]["version"], 7)
        self.assertLess(posts[0][1]["xPct"], 2)
        self.assertLess(posts[0][1]["yPct"], 2)
        expect(self.action("send-batch")).to_have_count(0)
        self.action("review-owner").click()
        expect(self.action("send-batch")).to_be_visible()
        self.action("decide", '[data-d="approved"]').click()
        expect(p.locator("#toasts")).to_contain_text("Version changed")
        self.assertEqual(posts[-1][1]["threadId"], "owner")
        self.assertEqual(posts[-1][1]["expectedVersion"], 7)
        self.assertEqual(posts[-1][1]["expectedStatus"], "pending")
        self.assertEqual(len(posts), 3)
        expect(p.locator(".review-notes")).to_contain_text("Preserve this note")


if __name__ == "__main__":
    unittest.main(verbosity=2)
