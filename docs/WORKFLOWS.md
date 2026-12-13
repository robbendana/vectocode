# Keeping the workbench map current

The maintained index lives in [ui/scripts/workflows.json](../ui/scripts/workflows.json). One named task owns each source entry. A chat can span many tasks. A single task can have several branches and more than one UI entrance. Each record includes a scenario to check. A successful inventory scan alone gives no evidence that a real action completed.

## Before merging a control change

1. Run `npm run check:workflows -- --scan` from `ui` after regenerating the schema. It prints names, files and source locations without modifying the map.
2. Trace the entry from the visible control to the final result. Identify the project, thread, working copy, revision and account where relevant. Ensure a late response cannot silently replace the current target.
3. Add the reported signature under the owning task in `scripts/workflows.json`. Use a distinct ID and a meaningful check for a new task. Preserve duplicate sites. Moving an entry, removing a control or splitting a listener requires updating its mapping.
4. Exercise the success path and one consequential failure. Check cancellation, retry, a stale target and restoration of unsubmitted text where applicable. Record an observable result in the task check and add or update the relevant automated regression.
5. Run `npm run build`. It regenerates the settings and commands, checks the inventory and then type-checks and builds. From the repository root run `node tests/workflow-coverage.mjs` to prove an isolated copy accepts the reviewed inventory and refuses unassigned additions. It uses the existing dependencies in `ui/node_modules`.

## What the check observes

The TypeScript 7 parser reads the UI project. It follows literal action assignments, direct listeners, topic subscriptions, event property assignments, terminal data and resize hooks, repeating timers and the generated settings and slash-command arrays. The scan counts literal and interpolated `data-act` sites, input elements, selectors, forms, dialogs, links, text areas and buttons. It also counts these elements when a script creates them with a literal tag name. Demo markup is excluded. Some read-only fields are included. A template that renders twenty rows is one site. Counts from different categories overlap and should never be added to estimate the number of user workflows.

The checker detects added or missing signatures, duplicate action IDs or command aliases, unknown literal targets and unmapped controls. It does not evaluate arbitrary runtime-generated HTML or native menus, resolve every dynamic destination, compare handler bodies, or prove that a disabled control can be reached. A rename-free change inside a handler still needs a behavior test. Keep checks for execution ownership, idempotency and rollback near the server logic they exercise.

## Client and server coverage

The inventory follows the mode and permission choices, observer callbacks and client request sites. Each request has a calling module, HTTP verb and path, with a deliberate list of alternatives for a few dynamic operations. A source checkout also compares Axum route declarations with their recorded methods, modules and handlers. Run `node ui/scripts/check-workflows.mjs --with-server` to require server sources. A UI-only distribution compares client paths against recorded endpoints and reports that limitation. The scanner cannot show that a router is mounted, a runtime policy allows access or a request has the right body. The integration checks cover these questions separately.

A declaration change requires a review of its owning workflow. `node tests/workflow-coverage.mjs` checks clean UI-only and full distributions where present, then rejects deliberate changes to controls, commands, modes, routes, verb and handler pairs, and workflow metadata in temporary copies. An interrupted-run recovery is an automatic transition, so its acceptance check has no dedicated control.

## Critical transitions

* Navigation and refresh should preserve draft ownership, avoid changing permissions and reject late results meant for a different target.
* Draft review notes must match the conversation, working copy and artifact version at delivery. One batch produces one feedback message. A failed message insert leaves every note untouched.
* A review decision records the reviewed revision. Applying files, publishing commits and opening a review request each require their own explicit action.
* A phone code can read the overview. Only a bearer token can write. The phone must not forward an unsent correction to a different chat.
* Distinguish queued, running, interrupted and completed work. Missing measurements cannot substantiate a zero cost or a successful test.
* A project-backed approval must refer to the working files that were displayed. Reject a missing, stale or unavailable revision and require another comparison. Keep existing notes when an approval fails.
* New prompt plugins belong to Workspace unless a project is chosen explicitly. A workspace update starts disabled and preserves any project exceptions. Do not inherit a connector grant from plugin installation.
* Closing to the tray preserves active work. Quitting with a timer, running task or call requires an explicit decision. On confirmed shutdown stop voice and timers, preserve saved definitions and describe interrupted work at next launch.
* A voice briefing can identify project tasks without changing their state. Keep the original chat available. Resolve ambiguous targets in the plan, then use Recheck plan before applying the displayed steps. Edits and target changes invalidate the prior check. Test replay, expiration, a partial failure and return to the untouched origin draft. See the [voice plan contract](API-CONTRACT.md#post-apivoiceworkspace).

* Spark, Director and Fleet retain permissions independently of mode. Bind the reviewed plan and exact assignments to the chat and checkout. Verify a changed target, missing pin, changed grant, queue and approval replay. A completed worker and a verified combined candidate are separate results.
* A review copy protects its original and previous versions. A note stays private until explicit delivery. Speech for a displayed HTML mockup uses a scoped request and can only return a new pending copy. Never reuse a late phrase against the next target or equate a model opinion with human approval.

## Running isolated regression checks

These checks run from the repository root. The browser scripts use Python Playwright and Chromium. The engine checks use a local build of `vectocode-server`, temporary data directories and local test providers. No real provider account or GitHub connection is required.

| Command | What it checks |
| --- | --- |
| `python tests/review-board.py --documents` | The real local server and browser use disposable copies to exercise keyboard and pointer feedback, exact delivery, returns, decisions, media seeking and later pages. See the script header for optional renderer dependencies. |
| `cargo test --locked -p vectocode-core review:: --lib` | Check atomic delivery, stale owners, live revision reservations and the bounded page renderer. |
| `python tests/plugin-workflow.py` | Plugin scope, keyboard navigation, rule validation, explicit activation, multiple entries, editable drafts and canceled responses. Uses `ui/dist` and `target/debug/vectocode-server` by default. Override with `VECTOCODE_UI_DIR` and `VECTOCODE_SERVER_BIN`. |
| `python tests/recovery-browser.py` | Delayed diffs, checkpoint lists and repository copy responses after switching chats. Verify file picker recovery and exact attachment identities. Uses `ui/dist` by default or `VECTOCODE_UI_DIST`. |
| `python tests/recovery-provider.py target/debug/vectocode-server` | POSIX fixture. A simulated provider failure hides private diagnostics. A worker waiting for a slot launches after tool access is revoked. |
| `python tests/recovery-terminal.py target/debug/vectocode-server` | Linux fixture. A terminal starts in the chosen checkout, rejects missing destinations, reports a failing exit and closes its process on disconnect. Requires Python `websockets` with synchronous client support and access to `/proc`. |

## Attachments and UI review

Use `npm --prefix ui ci` with the lockfile and build the production UI. The pinned Impeccable source check runs automatically as part of the build. To check a rendered state, add a named `self.capture(...)` in a local menu-based fixture and run it with `VECTOCODE_LINT_SHOTS=1` and a separate `VECTOCODE_MENU_SHOTS` folder. Each screenshot gets its own detector report. A failed detector or a missing executable fails the test. This opens a loopback-only debugging port on a temporary Chromium profile for the duration of the test. Never use a personal or signed-in browser for that purpose.

`tests/attachments.py` uses Python Playwright, Pillow, ReportLab, openpyxl, python-docx, python-pptx, DejaVu Sans and FFmpeg. `tests/attachment-delivery.py` requires the built server. Check file count expansion, compact layout and command blocking, switch chat, preview the exact content, inspect local OCR, mark an image and review sharing. Verify the output link, static preview, cancellation, confirmed save and draft ownership.
