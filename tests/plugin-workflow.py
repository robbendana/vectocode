"""End-to-end custom plugin smoke test using a disposable local workbench.

Build the UI and server first. VECTOCODE_SERVER_BIN and VECTOCODE_UI_DIR
can select alternative build products. Only the local test adapter runs.
"""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
from urllib.request import urlopen, Request
from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]


@contextmanager
def engine(home):
    binary = Path(os.environ.get("VECTOCODE_SERVER_BIN", ROOT / "target/debug/vectocode-server"))
    ui = Path(os.environ.get("VECTOCODE_UI_DIR", ROOT / "ui/dist"))
    if not binary.is_file() or not (ui / "index.html").is_file():
        raise RuntimeError("Build the server and UI first.")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "COMSPEC", "PATHEXT", "TEMP", "TMP", "TMPDIR") if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), VECTOCODE_TEST_ADAPTER="1",
               VECTOCODE_PORT=str(port), VECTOCODE_DATA_DIR=str(home / "data"),
               VECTOCODE_UI_DIR=str(ui.resolve()))
    server = subprocess.Popen([str(binary.resolve())], cwd=home, env=env, stdout=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:
                with urlopen(origin + "/api/health", timeout=1) as response:
                    if response.status == 200:
                        break
            except OSError:
                time.sleep(0.1)
        else:
            raise RuntimeError("Test server did not start.")
        yield origin
    finally:
        server.terminate()
        server.wait(timeout=20)


def run(home, origin):
    folder = home / "sample"
    folder.mkdir()
    body = json.dumps({"name": "Sample", "path": str(folder)}).encode()
    with urlopen(Request(origin + "/api/projects", data=body, headers={"Content-Type": "application/json"})) as response:
        project = json.load(response)["project"]["id"]
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.environ.get("CHROMIUM") or shutil.which("chromium"),
                                     args=["--disable-background-networking"])
        context = browser.new_context(viewport={"width": 1440, "height": 900}, accept_downloads=True)
        context.route("**/*", lambda r: r.continue_() if r.request.url.startswith(origin + "/") else r.abort())
        page = context.new_page()
        page.set_default_timeout(18000)
        expect.set_options(timeout=18000)
        errors, runs = [], []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("request", lambda req: runs.append(req.url)
                if req.method == "POST" and req.url.endswith("/runs") else None)
        page.goto(origin)
        prompt = page.locator("#prompt")
        def action(name):
            return page.locator(f'[data-act="{name}"]:visible').first

        def open_plugins():
            if not page.locator('[data-act="nav"][data-view="extensions"]:visible').count():
                action("toggle-sb-nav").click()
            page.locator('[data-act="nav"][data-view="extensions"]').click()
            page.locator("#ext-tab-plugins").click()
            expect(action("plugin-create")).to_be_visible()

        def inventory(pid):
            return page.request.get(origin + "/api/extensions/plugins?project_id=" + pid).json()["plugins"]

        try:
            expect(prompt).to_be_visible()
            prompt.fill("Keep this draft.")
            open_plugins()
            layer = page.get_by_role("dialog", name="Extensions")
            expect(layer).to_be_visible()
            assert page.locator(".workspace").evaluate("element => element.inert")
            active_tab = page.get_by_role("tab", name="Plugins", exact=True)
            active_tab.focus()
            page.keyboard.press("ArrowDown")
            expect(page.get_by_role("tab", name="Model access")).to_have_attribute("aria-selected", "true")
            page.keyboard.press("ArrowUp")
            expect(active_tab).to_have_attribute("aria-selected", "true")
            page.keyboard.press("Escape")
            expect(layer).not_to_be_visible()
            expect(prompt).to_have_value("Keep this draft.")
            open_plugins()
            action("plugin-create").click()
            expect(page.locator("#plugin-scope")).to_have_value("workspace")
            # Opening the manager loads the local inventory asynchronously.
            # Check the current control even if a late response rerendered it.
            page.wait_for_function("""() => {
              const el = document.getElementById("plugin-scope")
              if (!el) return false
              const s = getComputedStyle(el)
              return el.clientHeight - parseFloat(s.paddingTop) - parseFloat(s.paddingBottom)
                >= 1.25 * parseFloat(s.fontSize)
            }""")
            page.locator("#plugin-prompt").fill("Check the selected changes.")
            action("plugin-review").click()
            page.set_viewport_size({"width": 390, "height": 844})
            expect(action("plugin-save")).to_be_visible()
            assert page.locator("#ext-content").evaluate("el => el.scrollWidth <= el.clientWidth + 1")
            page.set_viewport_size({"width": 1440, "height": 900})
            action("plugin-save").click()
            expect(action("plugin-toggle")).to_contain_text("Enable for workspace")
            assert not inventory("default")[0]["enabled"]
            action("plugin-toggle").click()
            page.locator("[data-yes]").click()
            expect(action("plugin-use")).to_be_visible()
            for width in (390, 800, 1024, 1440):
                page.set_viewport_size({"width": width, "height": 900})
                assert layer.evaluate("el => el.scrollWidth <= el.clientWidth + 1")
                assert page.locator(".ext-shell").evaluate("el => el.clientWidth === el.parentElement.clientWidth")
                if width == 800:
                    assert page.locator("#ext-content").evaluate("el => el.clientHeight > 400")
                if width == 390:
                    assert layer.evaluate("el => el.clientHeight >= innerHeight - 1")
                assert page.locator("#ext-content").evaluate("el => el.scrollWidth <= el.clientWidth + 1")
            print("Dialog, keyboard, narrow layout, workspace review and activation passed", flush=True)
            action("plugin-use").click()
            expect(prompt).to_have_value("Keep this draft.\n\nCheck the selected changes.")
            prompt.fill("/release:check sample")
            prompt.press("Enter")
            expect(prompt).to_have_value("Check the selected changes.\n\nsample")
            assert not runs
            print("Draft insertion and slash expansion passed", flush=True)
            open_plugins()
            page.locator('[data-act="plugin-scope"][data-scope="project"]').click()
            if not action("plugin-override").is_visible():
                action("plugin-open").click()
            action("plugin-override").click()
            expect(action("plugin-override")).to_have_text("Restore inheritance")
            assert inventory(project)[0]["excluded"] and not inventory("default")[0]["excluded"]
            page.reload()
            expect(prompt).to_be_visible()
            open_plugins()
            page.locator('[data-act="plugin-scope"][data-scope="project"]').click()
            action("plugin-open").click()
            expect(action("plugin-use")).to_have_count(0)
            action("plugin-override").click()
            expect(action("plugin-use")).to_be_visible()
            print("Project exclusion and inheritance after reload passed", flush=True)
            page.locator('[data-act="plugin-scope"][data-scope="workspace"]').click()
            with page.expect_download() as download:
                action("plugin-export").click()
            manifest = json.loads(Path(download.value.path()).read_text())
            assert manifest["id"] == "release" and "enabled" not in manifest and "scope" not in manifest
            action("plugin-remove").click()
            page.locator("[data-yes]").click()
            # The list is also absent during refresh. Wait for the completed
            # empty state before sending a new file to the import control.
            expect(page.get_by_text("No plugins saved here yet.", exact=True)).to_be_visible()
            expect(action("plugin-open")).to_have_count(0)
            page.locator("#plugin-file").set_input_files({"name":"sample.json","mimeType":"application/json",
                                                            "buffer":json.dumps(manifest).encode()})
            expect(page.locator("#plugin-scope")).to_have_value("workspace")
            page.locator("#plugin-scope").select_option("project")
            action("plugin-save").click()
            expect(action("plugin-toggle")).to_have_text("Enable")
            assert inventory("default") == [] and inventory(project)[0]["scope"] == "project"
            action("plugin-toggle").click()
            expect(action("plugin-use")).to_be_visible()
            action("plugin-edit").click()
            source = page.locator("#plugin-source")
            manifest = json.loads(source.input_value())
            source.fill(json.dumps(dict(manifest, hooks=["unsupported"])))
            action("plugin-review").click()
            expect(layer.get_by_role("alert")).to_contain_text("Only commands and skills")
            assert inventory(project)[0]["enabled"]
            manifest["skills"] = [{"name": "audit", "description": "Inspect", "prompt": "Audit a copy."}]
            source.fill(json.dumps(manifest))
            action("plugin-review").click()
            expect(action("plugin-save")).to_contain_text("Save and disable")
            action("plugin-save").click()
            expect(action("plugin-toggle")).to_have_text("Enable")
            assert not inventory(project)[0]["enabled"]
            expect(action("plugin-use")).to_have_count(0)
            action("plugin-toggle").click()
            expect(page.locator('[data-act="plugin-use"]')).to_have_count(2)
            before = prompt.input_value()
            page.locator('[data-act="plugin-use"][data-entry="audit"]').click()
            expect(prompt).to_have_value((before + "\n\nAudit a copy.").strip())
            print("Rejected an unsupported hook, replaced disabled and selected one skill", flush=True)
            open_plugins()
            page.locator('[data-act="plugin-scope"][data-scope="project"]').click()
            if not action("plugin-use").is_visible():
                action("plugin-open").click()
            held = []
            page.route("**/api/commands/execute", lambda route: held.append(route))
            before = prompt.input_value()
            with page.expect_request("**/api/commands/execute"):
                action("plugin-use").click()
            result = held[0].fetch()
            action("ext-close").click()
            open_plugins()
            with page.expect_response("**/api/commands/execute"):
                held.pop().fulfill(response=result)
            page.evaluate("() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")
            expect(layer).to_be_visible()
            expect(prompt).to_have_value(before)
            print("Reopening Plugins did not revive a canceled draft", flush=True)
            with page.expect_request("**/api/commands/execute"):
                action("plugin-use").click()
            result = held[0].fetch()
            assert result.json()["kind"] == "plugin_draft"
            action("ext-close").click()
            action("new-chat").click()
            expect(prompt).to_be_visible()
            prompt.fill("A different draft")
            with page.expect_response("**/api/commands/execute"):
                held.pop().fulfill(response=result)
            page.evaluate("() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")
            expect(prompt).to_have_value("A different draft")
            print("Discarded a delayed plugin response after switching chats", flush=True)
            assert not errors, errors
            assert not runs
            print("Export, workspace removal and project-only import passed", flush=True)
        except Exception:
            print("Page errors", errors)
            if page.locator("#page").count():
                print(page.locator("#page").inner_text()[:1000])
            raise
        finally:
            context.close()
            browser.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as td:
        home = Path(td)
        with engine(home) as local:
            run(home, local)
