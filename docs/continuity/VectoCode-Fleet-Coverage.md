# VectoCode · What the workflow checks cover

**12 December 2026 · Isolated desktop workbench**

Keep one map for what a person can do, and separate evidence for what each build actually did. The [original register](historical-cases.json) remains tied to its earlier build. Its **425 original cases plus 133 additions** were exercised with the stated limits. The 30 earlier ideas remain proposals. The numbers below describe the current source and targeted reruns. They do not convert passes from another build into current results.

## What changed

The earlier interaction guard grouped 80 workflows. The updated guard groups **101**. It covers added work modes, approval holds, Fleet, verification, audio and speech management, visual feedback, live revisions, selected media and inline replies. The recovery path also includes automatic restoration, which has no dedicated button.

| Entry points | Earlier guard | Current guard |
|---|---:|---:|
| Registered actions | 308 | 380 |
| Control declarations | 386 | 489 |
| Event listeners and subscriptions | 197 | 250 |
| Callbacks including new observer checks | 38 | 53 |
| Input and other form sites | 159 | 193 |
| Schema settings | 50 | 50 |
| Primary commands | 36 | 36 |
| Named modes and permission choices | — | 7 |
| Client request sites | — | 194 |
| Server method, path and handler entries | — | 183 |

Control sites can render many instances. A button and its handler also count in separate columns. These are review surfaces, never a sum of successful user journeys. Project-defined commands, free-form instructions, right-click menus supplied by the operating system and arbitrary external tools do not have a finite catalog.

## New workflow decisions and evidence

| Path identifiers | What the person should see | Verification and limits |
|---|---|---|
| **work-mode**, **plan-hold** | Spark sends one request. Conduct chooses Follow my plan or Adapt as needed. A plan hold requires a separate decision. An unanswered or changed plan must not start work. | The disposable Fleet engine exercise checked waiting, explicit approval, cancel, changed checkout and queued steering. Check old chats and aliases as well as the new names. |
| **fleet-team**, **fleet-pin** | Open the assignments before launching. Check each role, folder, task, prerequisite, model and tool. A missing pin must stay blocked. | Real local Git fixture and controlled providers exercised automatic roles, different pinned models, invalid dependencies, required tools, restricted scope and caps. Live subscriptions remain untested. |
| **fleet-consent**, **fleet-queue**, **fleet-stop** | Recheck the source and proposal. Confirm once. Show why a worker waits. Stop one owner and its dependents without losing unrelated work. | The engine fixture checked stale and repeated approval, waiting and running stops, a missing queued model and revoked access. It preserved the source checkout, isolated integration and released leases. |
| **run-checks**, **independent-review** | Distinguish individual results from the combined candidate. Show the command and scope. A different eligible reviewer is optional. Its opinion is separate from a person’s approval. | Four verification tests exercised current versus stale scope, consent, observed exit status, manual UX, separate reports, reviewer identity and masking. Automated passes cannot establish visual quality. |
| **voice-mode**, **voice-device**, **voice-pack**, **voice-duet** | Address an exact chat. A Fleet request opens a proposal. Keep local engine readiness, microphone ownership, cancellation and playback visible. | Local voice and media tests used simulated capture and local adapters. Use a real Windows device and supported speakers before claiming hardware readiness. |
| **review-copy**, **review-anchor**, **review-reply**, **review-compare**, **review-live** | Preserve the deliverable, mark a specific detail, save or speak a request, compare versions, decide or reopen. | [Human review ledger](VectoCode-Visual-Feedback-Ledger.md) distinguishes actual server and browser sessions, controlled audio, response substitutes and manual follow-up. |
| **media-window**, **media-share** | Choose a bounded interval. Review exact words and frames. Inspect capability, destination, consent and expiry before sharing. | Local media extraction and browser tests cover stale destination, delayed capability, invalid windows, text-only consent and selective staging. A real external model accepting an image is a separate check. |
| **reply-inline** | Select a passage in one message. Type or dictate in place. Choose whether to reply, quote or batch. The main draft stays safe. | Five Chromium cases cover keyboard, scroll, microphone ownership, stale source, correct destination and retry. An isolated engine exercised persistence with a controlled provider. |

The original route names remain usable in saved work. Spark uses Quick, Conduct retains VectoFlow and Orchestrator, and Fleet retains VectoHive. The registered slash aliases include /spark and /vectospark, /path and /vectoflow, /conduct, /conductor and /vectoconduct, /fleet and /vectofleet. The existing /quick, /flow, /orchestrator, /orch, /hive and /swarm names stay available.

## How to rerun the checks

- Run **npm run build** from the ui directory. The build regenerates the schema, checks the map in ui/scripts/workflows.json, then typechecks and builds. **npm run check:workflows -- --scan** lists declarations and source lines for review.
- Run **node ui/scripts/check-workflows.mjs --with-server** from the workbench root for a mandatory source check. A UI-only distribution validates against the reviewed endpoint list. The explicit server check refuses a missing backend.
- Run **node tests/workflow-coverage.mjs**. The mutation suite passed against full and UI-only copies. It deliberately introduced unknown controls, events, aliases, route names and handlers, changed verbs, a dynamic action, renamed modes and missing acceptance criteria. Rejections happened in disposable copies.
- For runtime evidence use **tests/fleet-engine.py**, **tests/review-board.py --documents**, **tests/media-ui.py**, **tests/ui-workflows.py**, and the Rust verification tests. The scoped build used loopback services, temporary homes and local fixtures. See [Fleet behavior](VectoCode-Fleet-Implementation.md) and [workbench controls](VectoCode-Fleet-Controls.md).

The scanner compares declarations and usage counts. It cannot prove that a route is mounted, a handler completes, a hidden menu is reachable, or a remote service accepts a request. A new capability needs an intentional map entry, a test that includes a failed or interrupted route, and an outcome checked against the right target. Physical Windows testing, live providers, cross-project Fleet, pause or redirect during a worker and native Office editing require separate evidence or implementation.
