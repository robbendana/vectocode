"""Desktop bridge fixture. Exercise the production build, never the system clipboard or a real shell."""
import json
import os
from pathlib import Path
import runpy
import subprocess
import unittest
from playwright.sync_api import expect

Summary = runpy.run_path(str(Path(__file__).with_name("workspace-summary.py")))["Summary"]


def load_tests(loader, tests, pattern):
    return unittest.TestSuite(Menu(name) for name in Menu.__dict__ if name.startswith("test_"))


class Menu(Summary):
    def desktop(self, width=1400, height=880):
        self.page.set_viewport_size(dict(width=width, height=height))
        self.page.add_init_script("""window.calls = []; window.__TAURI_INTERNALS__ = {
          invoke: async id => { window.calls.push(id); return null; }
        }""")
        self.start()
        self.button = self.page.locator("#desktop-menu-button")
        self.popup = self.page.locator("#desktop-menu")
        expect(self.button).to_have_count(1)
        self.prompt.fill("Keep the queued edit visible.")

    def group(self, name):
        self.button.click()
        self.popup.locator(f'button[data-group="{name}"]').click()

    def choose_item(self, group, name):
        self.group(group)
        self.popup.locator(f'[data-command="{name}"]').click()
        expect(self.popup).to_be_hidden()

    def capture(self, name):
        # A row can have sibling actions, but one button cannot own another.
        expect(self.page.locator(
            ':is(button,[role=button],summary) :is(button,[role=button],a[href],input,select)'
        ), name).to_have_count(0)
        if folder := os.getenv("VECTOCODE_MENU_SHOTS"):
            self.page.mouse.move(1, 1)
            self.page.screenshot(path=Path(folder) / (name + ".png"), animations="disabled")
            if os.getenv("VECTOCODE_CONTRAST"):
                result = self.page.evaluate(Path(__file__).with_name("render-contrast.js").read_text())
                (Path(folder) / (name + ".contrast.json")).write_text(json.dumps(result, indent=2))
                if result["failures"]:
                    self.errors.append(f"{name} contrast: {result['failures'][:3]}")
            if self.lint_port:
                tool = Path(__file__).resolve().parents[1] / "ui/node_modules/impeccable/cli/bin/cli.js"
                with (Path(folder) / (name + ".json")).open("w") as report:
                    check = subprocess.run(["node", str(tool), "detect", "--json", "--cdp", self.lint_port,
                                            "--target", self.url], stdout=report, timeout=60)
                if check.returncode:
                    self.errors.append(f"{name} failed Impeccable ({check.returncode}). See {name}.json")
                else:
                    # Impeccable exits successfully for visual advisories such as
                    # long lines. Require an empty report for each captured state.
                    findings = json.loads((Path(folder) / (name + ".json")).read_text())
                    if findings != []:
                        self.errors.append(f"{name} has Impeccable findings. See {name}.json")

    def test_keyboard_geometry_and_focus(self):
        self.desktop(1490,920)
        p = self.page
        self.prompt.evaluate("e => e.setSelectionRange(5, 8)")
        for width, height in [(1490,920),(1400,880),(960,620),(1920,1200)]:
            p.set_viewport_size(dict(width=width,height=height))
            p.evaluate("document.fonts.ready")
            self.capture(f"closed-{width}")
            before = self.prompt.bounding_box()
            writes = [r for r in self.observed if r[0] != "GET"]
            p.keyboard.press("F10")
            expect(self.popup.get_by_role("menuitem")).to_have_text(["File","Edit","View","Help"])
            expect(self.popup.get_by_role("menuitem").first).to_be_focused()
            self.capture(f"open-{width}")
            for selector in [".chat-history", "#desktop-menu-button", "#th-title", ".thread-branch", ".thread-summary"]:
                self.assertTrue(p.locator(selector).is_visible(), selector)
            self.assertTrue(p.evaluate("""() => {
              const boxes = [".chat-history","#th-title",".chat-options",".thread-branch",".thread-summary"]
                .map(s => document.querySelector(s).getBoundingClientRect());
              return boxes.every((r,i) => r.width && (!i || r.left >= boxes[i-1].right - 1));
            }"""))
            self.assertEqual(before, self.prompt.bounding_box())
            p.keyboard.press("v")
            p.keyboard.press("ArrowRight")
            expect(self.popup.locator('[data-command="workspace-summary"]')).to_be_focused()
            p.keyboard.press("End")
            expect(self.popup.locator('[data-command="term-toggle"]')).to_be_focused()
            box = self.popup.bounding_box()
            self.assertLessEqual(box["y"]+box["height"], height-7)
            self.assertEqual(writes, [r for r in self.observed if r[0] != "GET"])
            expect(p.locator("#term-toggle")).to_have_attribute("aria-expanded","false")
            p.keyboard.press("Escape")
            p.keyboard.press("Escape")
            expect(self.prompt).to_be_focused()
            self.assertEqual(self.prompt.evaluate("e => [e.selectionStart,e.selectionEnd]"),[5,8])
        self.assertEqual(p.evaluate("calls"), [])

    def test_views_help_modals_and_quit(self):
        self.desktop(960,620)
        p = self.page
        self.choose_item("view","workspace-summary")
        expect(self.panel).to_be_visible()
        p.keyboard.press("Escape")
        expect(self.trigger).to_be_focused()
        self.choose_item("view","toggle-sb")
        expect(p.locator("#sidebar")).to_be_hidden()
        self.choose_item("view","toggle-rp")
        expect(p.locator("#rp")).to_be_hidden()
        self.choose_item("view","changes")
        expect(p.locator("#rp")).to_be_visible()
        self.choose_item("view","toggle-rp-expand")
        expect(self.button).to_be_visible()
        expect(self.prompt).to_be_hidden()
        self.group("view")
        self.popup.get_by_role("menuitem",name="Show chat").click()
        expect(self.prompt).to_have_value("Keep the queued edit visible.")
        self.choose_item("file","add-project")
        expect(p.locator("#pj-name")).to_be_focused()
        p.keyboard.press("F10")
        expect(self.popup).to_be_hidden()
        p.keyboard.press("Escape")
        for item, title in [("guide","VectoCode guide"),("about","About VectoCode"),("open-shortcuts","Keyboard shortcuts")]:
            self.choose_item("help",item)
            expect(p.locator("#overlay-host .modal-head")).to_contain_text(title)
            if item=="about":
                expect(p.locator(".desktop-info")).to_contain_text("0.1.0")
                expect(p.locator(".desktop-info details")).to_have_count(3)
            p.keyboard.press("Escape")
        self.choose_item("file","settings")
        expect(p.locator("#settings-layer")).to_be_visible()
        p.keyboard.press("Escape")
        self.choose_item("file","quit")
        self.assertEqual(p.evaluate("calls"), ["request_desktop_quit"])
        expect(self.prompt).to_have_value("Keep the queued edit visible.")

    def test_edit_ownership_and_spanish(self):
        self.desktop()
        p = self.page
        self.prompt.press("End")
        self.prompt.press_sequentially(" ok")
        self.choose_item("edit","undo")
        expect(self.prompt).to_have_value("Keep the queued edit visible.")
        self.choose_item("edit","redo")
        expect(self.prompt).to_have_value("Keep the queued edit visible. ok")
        self.choose_item("edit","selectAll")
        self.assertEqual(self.prompt.evaluate("e=>e.selectionEnd-e.selectionStart"), len(self.prompt.input_value()))
        p.evaluate("""() => {
          const input = document.createElement("textarea");
          document.querySelector("#term-dock").appendChild(input);
          input.id = "terminal-test"; input.focus();
        }""")
        p.keyboard.press("F10")
        expect(self.popup).to_be_hidden()
        self.group("edit")
        expect(self.popup.locator('[data-command="cut"]')).to_have_attribute("aria-disabled","true")
        expect(self.popup.locator('[data-command="paste"]')).to_have_attribute("aria-disabled","true")
        self.prompt.click()
        expect(self.popup).to_be_hidden()
        p.get_by_test_id("language-toggle").click()
        p.keyboard.press("Alt+a")
        expect(self.popup).to_have_attribute("aria-label","Archivo")
        p.keyboard.press("Escape")
        expect(self.popup.get_by_role("menuitem")).to_have_text(["Archivo","Editar","Ver","Ayuda"])
        p.keyboard.press("Escape")
        expect(self.button).to_have_accessible_name("Menú de la aplicación")

    def test_destinations_and_active_chat(self):
        self.desktop()
        p = self.page
        self.choose_item("help","open-palette")
        expect(p.locator("#pal-q")).to_be_focused()
        p.keyboard.press("Escape")
        self.choose_item("view","open-attention")
        expect(p.locator("#attention-title")).to_contain_text("All projects")
        p.keyboard.press("Escape")
        for tab in ["files","browser","work","context","changes"]:
            self.choose_item("view", tab)
            expect(p.locator(f'.rp-tab[data-tab="{tab}"]')).to_have_attribute("aria-selected","true")
        self.choose_item("view","open-outputs")
        expect(p.locator(".review-heading h2")).to_contain_text("Recovery checklist")
        self.choose_item("file","board-new")
        expect(p.locator("#review-board")).to_be_visible()
        p.keyboard.press("Escape")
        with p.expect_request("**/api/system/pick-files"):
            self.choose_item("file","attach-files")
        expect(self.prompt).to_have_value("Keep the queued edit visible.")
        self.choose_item("view","toggle-rp")
        self.choose_item("view","term-toggle")
        expect(p.locator("#rp")).to_be_visible()
        expect(p.locator("#term-toggle")).to_have_attribute("aria-expanded","true")
        self.choose_item("view","term-toggle")
        expect(p.locator("#term-toggle")).to_have_attribute("aria-expanded","false")
        self.choose_item("file","new-chat")
        expect(p.locator(".hero-title")).to_be_visible()
        self.group("file")
        expect(self.popup.locator('[data-command="board-new"]')).to_have_attribute("aria-disabled","true")
        p.keyboard.press("F10")
        self.choose("recover")
        expect(self.button).to_be_visible()

    def test_clipboard_only_on_selection_and_discard_late_paste(self):
        self.desktop()
        p = self.page
        p.evaluate("""() => {
          window.ops = [];
          const run = document.execCommand.bind(document);
          document.execCommand = (op,...args) => {
            if (!["cut","copy","paste"].includes(op)) return run(op,...args);
            ops.push([op,document.activeElement.id]);
            return op !== "paste";
          };
          Object.defineProperty(navigator,"clipboard",{value:{
            readText: () => new Promise(resolve => window.finishPaste = resolve)
          }});
        }""")
        self.prompt.evaluate("e => e.setSelectionRange(0,4)")
        self.group("edit")
        self.assertEqual(p.evaluate("ops"), [])
        self.popup.locator('[data-command="copy"]').click()
        self.choose_item("edit","cut")
        self.choose_item("edit","paste")
        self.assertEqual(p.evaluate("ops"), [[op,"prompt"] for op in ["copy","cut","paste"]])
        self.prompt.fill("Newer text")
        p.evaluate("finishPaste('stale')")
        expect(self.prompt).to_have_value("Newer text")
        self.choose_item("edit","paste")
        p.evaluate("finishPaste(' pasted')")
        expect(self.prompt).to_have_value("Newer text pasted")

    def test_ordinary_browser_keeps_its_shortcuts(self):
        self.start()
        self.page.keyboard.press("F10")
        expect(self.page.locator("#desktop-menu-button, #desktop-menu")).to_have_count(0)


if __name__ == "__main__":
    unittest.main()
