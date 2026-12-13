---
name: vectocode-desktop
description: Use for VectoCode desktop changes, design review, tests, packaging and handoffs. Preserve work, apply repository decisions and verify the result.
---

# VectoCode desktop

Any coding agent can follow this file as Markdown. Start at the repository root. No previous chat, private notes or model-specific integration is required.

## Pick the relevant context

For an existing installation, [preserve the local build and refresh it from GitHub](../../../docs/BUILD.md#refresh-an-existing-desktop). For a new session, [identify the tested version](../../../docs/WORKBENCH-HANDOFF.md#identify-the-version) and use the [source and test map](../../../docs/WORKBENCH-HANDOFF.md#how-the-workbench-is-connected) to load only the relevant workflow. Before the first live trial see [the cross-project walkthrough](../../../docs/WORKBENCH-HANDOFF.md#first-session-on-a-real-computer).

- [Design decisions, UX regressions and test map](references/decisions.md)
- [Product behavior, implementation paths and workflow checks](references/workflows.md)
- [Dedicated reviews, Live Voice actions and VectoCheck](../../../docs/DESKTOP-REVIEWS.md)
- [Work modes, goals, team capacity and commands](../../../docs/WORK-MODES.md)
- [Change history, rationale and exact diffs](references/history.md)

## Establish the checkpoint

1. Read [AGENTS.md](../../../AGENTS.md). Run `python3 -B .agents/skills/vectocode-desktop/scripts/checkpoint.py` for a read-only local inventory. Without Python, inspect `git status -sb`, `git rev-parse HEAD` and the files listed in [the script](scripts/checkpoint.py). Preserve all existing changes and main.
2. Check the current assignment against the [handoff](../../../docs/WORKBENCH-HANDOFF.md), [roadmap](../../../docs/ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass), [queue](../../../docs/DESKTOP-QUEUE.md) and [evidence](../../../docs/DESKTOP-VERIFICATION.md). Identify the relevant ID, expected result and stopping point.
3. For pre-100 work, verify the remote and fetch `backup/vectocode-workbench-2026-12-12`. Check the fetched revision for the voice fixes, `tests/voice-interruptions.mjs` and `docs/proposals/desktop-menus/VectoCode-Desktop-Menus.md`. Stay read-only if missing. Phone and the 100-improvement pass require a separate assignment.

## Make the change

- Read the relevant [product decisions and test map](references/decisions.md). Reproduce the issue, extend the existing behavior and test the failure case. Keep drafts, project, thread, working copy, permissions and model intact. Recheck ownership after asynchronous work.
- Keep enforcement in Rust, provider details in adapters and presentation in the UI. Reuse local sign-ins without copying credentials. Never silently change billing or access.
- For UI work follow [Platinum](../../../docs/PLATINUM-UI.md), [approved examples](../../../docs/platinum/README.md) and [UI review](../vectocode-ui-review/SKILL.md). Run `npm --prefix ui run lint:ui` and rendered Impeccable checks. Inspect screenshots, keyboard focus, minimum tile, enlarged text and restore. Keep originals unchanged. Record independent review separately.

## Verify and hand off

1. Run focused and adjacent tests, then the [combined checks](../../../docs/DESKTOP-VERIFICATION.md#reproduction) with disposable data. Fix failures and rerun. For Linux delivery rebuild sequentially, compare installed binaries and assets, launch the package and record its checksum.
2. Update the roadmap, [field guide](../../../docs/DESKTOP-FIELD-GUIDE.md), evidence and affected decision rows. Separate demonstrated results from owner checks for Windows, audio and signed-in providers.
3. Only when authorized, check repository visibility, inspect the staged diff, exclude private material, commit with `[skip ci]` and push only the verified branch. Compare remote commit and tree, then confirm main stayed unchanged. Report the result, evidence and remaining limits in plain English. Stop at the agreed boundary.
