"""Check the Platinum references and optionally replay the approved desktop example.

Uses only Python's standard library for integrity verification. Browser replay
requires Playwright and Chromium. Captures go outside the reference directory.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct

ROOT = Path(__file__).resolve().parents[1]
GALLERY = ROOT / 'docs' / 'platinum'


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def verify():
    files = json.loads((GALLERY / 'manifest.json').read_text(encoding='utf-8'))['files']
    expected = {item['path'] for item in files}
    require(len(files) == len(expected), 'Duplicate reference')
    actual = {p.relative_to(GALLERY).as_posix() for p in GALLERY.rglob('*')
              if p.is_file() and p.name not in ('README.md', 'manifest.json')}
    require(actual == expected, f'Missing or unlisted assets: {actual ^ expected}')
    for item in files:
        path = GALLERY / item['path']
        require(not path.is_symlink() and GALLERY in path.resolve().parents, str(path))
        data = path.read_bytes()
        require(hashlib.sha256(data).hexdigest() == item['sha256'], str(path))
        if path.suffix == '.png':
            require(data.startswith(b'\x89PNG\r\n\x1a\n'), str(path))
            require(list(struct.unpack('>II', data[16:24])) == item['pixels'], str(path))
    require(sum(f.startswith('settings/') for f in expected) == 15, 'Incomplete Settings gallery')
    print(f'PASS {len(files)} reference files, including all 15 Settings categories')


def source_inventory():
    inventory = json.loads((ROOT / 'docs' / 'PLATINUM-SOURCE.json').read_text(encoding='utf-8'))['files']
    changed = []
    for name, digest in inventory.items():
        path = ROOT / name
        if not path.is_file() or path.is_symlink() or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            changed.append(name)
    require(not changed, f'Source differs from saved checkpoint: {changed}')
    print(f'PASS {len(inventory)} source and asset checksums')


def replay(dest):
    from playwright.sync_api import sync_playwright, expect
    dest = dest.resolve()
    require(GALLERY not in dest.parents and dest != GALLERY, 'Choose a separate output folder')
    dest.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as runtime:
        browser = runtime.chromium.launch(
            executable_path=os.environ.get('CHROMIUM') or shutil.which('chromium'),
            args=['--disable-background-networking'],
        )
        for variant in ('approved', 'permissions'):
            path = GALLERY / 'design' / f'{variant}.html'
            with browser.new_context(viewport={'width': 1536, 'height': 972}, locale='en-US',
                                     reduced_motion='reduce', device_scale_factor=1,
                                     permissions=[], service_workers='block') as context:
                page = context.new_page()
                page.set_default_timeout(12000)
                errors, external = [], []
                page.on('pageerror', lambda error: errors.append(str(error)))
                page.add_init_script("""window.micCalls = 0
                  Object.defineProperty(navigator, 'mediaDevices', {value: {
                    getUserMedia() {window.micCalls++; return Promise.reject(Error('Disabled'))}
                  }})""")
                address = 'https://preview.invalid/platinum.html'

                def fixture(route):
                    if route.request.url == address:
                        route.fulfill(content_type='text/html;charset=utf-8', body=path.read_bytes())
                    else:
                        external.append(route.request.resource_type)
                        route.abort()

                page.route('**/*', fixture)
                page.goto(address)

                def button(key):
                    return page.locator(f'[data-ov="{key}"]:visible').first

                def capture(state):
                    page.evaluate('document.fonts.ready')
                    page.screenshot(path=dest / f'{variant}-{state}.png',
                                    animations='disabled', caret='hide')

                expect(button('plan')).to_be_visible()
                capture('briefing')
                button('plan').click()
                rows = page.locator('.ov-action')
                expect(rows).to_have_count(3)
                initial = rows.all_text_contents()
                capture('plan')
                page.get_by_role('button', name='Change step two').click()
                changed = rows.all_text_contents()
                require(len(changed) == 3 and initial[::2] == changed[::2]
                        and initial[1] != changed[1], 'Expected only step two to change')
                capture('revision')
                button('check').click()
                expect(button('apply')).to_be_visible()
                capture('checked')
                require(not page.evaluate('window.micCalls'), 'Unexpected microphone request')
                require(not external and not errors, f'Unexpected requests or errors: {external}, {errors}')
                print(f'PASS {variant} example, revised only step two, no external requests or mic')
        browser.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--capture', type=Path, help='Optional directory for browser captures')
    parser.add_argument('--source', action='store_true', help='Check the exact saved UI sources')
    args = parser.parse_args()
    verify()
    if args.source:
        source_inventory()
    if args.capture:
        replay(args.capture)
