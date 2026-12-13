"""Offline regression for the workbench tour's responsive form."""
from pathlib import Path
import os
import shutil
from playwright.sync_api import sync_playwright, expect

with sync_playwright() as runtime:
    browser = runtime.chromium.launch(executable_path=os.getenv("CHROMIUM") or shutil.which("chromium"))
    page = browser.new_page()
    page.route("**/*", lambda route: route.abort())
    page.set_content((Path(__file__).parents[1]/"docs/examples/signup.html").read_text())
    field = page.get_by_label("Email address")
    submit = page.get_by_role("button", name="Join the list")
    result = page.get_by_role("status")
    for width in (320,390,448,449,920,1440):
        page.set_viewport_size({"width":width, "height":760})
        for scale in (100,200):
            page.evaluate("s=>document.documentElement.style.fontSize=s+'%'",scale)
            assert page.evaluate("document.documentElement.scrollWidth===innerWidth"), (width,scale)
            assert submit.evaluate("e=>e.getBoundingClientRect().right<=innerWidth")
            field.fill("invalid")
            submit.click()
            expect(result).to_be_empty()
            expect(field).to_be_focused()
            field.fill("test@example.org")
            field.press("Tab")
            expect(submit).to_be_focused()
            submit.press("Enter")
            expect(result).to_contain_text("Thanks!")
            expect(field).to_have_value("")
            field.fill("invalid")
            expect(result).to_be_empty()
    browser.close()
print("PASS 6 widths, normal and 200% type, invalid email, Tab, Enter and resubmission")
