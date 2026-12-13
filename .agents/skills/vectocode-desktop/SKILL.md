---
name: vectocode-desktop
description: Continue VectoCode desktop in this repository. Use for checkpoints, roadmap decisions, implementation, UI and voice polish, file handling, workbench tools, regression testing, Linux packaging and handoff. Keep user work intact and remember the product decisions between sessions.
---

# VectoCode desktop

Use only in the VectoCode repository. The goal is to let someone create, review and keep working without hunting for files, deciphering activity or losing a draft. A developer can still inspect every step. Start from the last verified state, even after a context reset.

## Start a session

1. Read [AGENTS.md](../../../AGENTS.md). Run `python3 -B .agents/skills/vectocode-desktop/scripts/checkpoint.py` from the repository root. This local check prints the branch, commit, changed paths, checkpoint files and roadmap coverage. It cannot prove what is on GitHub. Confirm the intended remote and branch separately. Preserve staged, unstaged and untracked work. Never assume an unfamiliar edit belongs to you.
2. For this pre-100 effort, fetch only `backup/vectocode-workbench-2026-12-12` from the authorized project remote. Verify its visibility before pushing. Keep private notes, logs and user data out of the repository. Check the fetched tree for the voice fix, `tests/voice-interruptions.mjs` and `docs/proposals/desktop-menus/VectoCode-Desktop-Menus.md`. If the checkpoint is missing, stay read-only. Do not reset, force push, rewrite main or use an older checkout as the source of truth.
3. Read the [handoff](../../../docs/WORKBENCH-HANDOFF.md), [roadmap](../../../docs/ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass), [queue](../../../docs/DESKTOP-QUEUE.md) and latest [evidence and open checks](../../../docs/DESKTOP-VERIFICATION.md). Match each request to an ID and its acceptance check. A proposal, visual sample or old green run does not prove a current feature works.
4. For UI changes, use [Platinum](../../../docs/PLATINUM-UI.md), the [reference gallery](../../../docs/platinum/README.md), [VectoCode UI review](../vectocode-ui-review/SKILL.md) and Impeccable. Start with the closest approved view. Use [the recurring failure cases](references/decisions.md) before writing code. Keep new captures separate from approved originals.

## Work without repeated steering

- Use the latest explicit user direction. Choose reversible implementation details yourself, including labels, spacing and tests. Extend a working control before inventing a new one. Reproduce reported issues in the exact state shown. Compare keyboard and pointer, expanded and collapsed, active and idle, then check other surfaces that use the same pattern.
- Keep going through fixes and verification within the agreed scope. Give short plain-English updates about what changed, what is proven and any real blocker. Pause when asked, including for voice. Respect a read-only request. Ask only about consequential unresolved decisions, unavailable information or actions that lack authorization. A reset of a chat is not permission to reset a checkout.
- Keep local work local. Preserve the selected project, thread, working copy, model, permission level and unsent work. Check ownership again after asynchronous work and immediately before acting. Reuse the user's existing CLI sessions. Never copy credentials or silently change provider, billing route or tool grants.
- Follow the Rust core and adapter boundaries. Keep UI behavior in the desktop layer and enforce scope in the engine. Preserve older paths and stored data. No destructive migrations. Use isolated fixtures instead of real accounts, devices and projects.
- For this checkpoint keep phone work and the 100-improvement pass parked. The owner handles Windows, physical audio and signed-in providers. These are acceptance items, not Linux test results.

## Prove and hand off

1. Reproduce a failure with a focused test. Fix the shared cause. Run that test, adjacent workflows and combined checks using the [verification commands](../../../docs/DESKTOP-VERIFICATION.md#reproduction). Use the [test map](references/decisions.md#choose-the-test) to find the right fixture.
2. For visual work run source and rendered Impeccable checks. Inspect the actual pixels and keyboard path, including the smallest tile. Fix findings, compare before and after, and show the changed view. A lint pass cannot establish that a label is readable. Keep screenshots synthetic and free of local paths or account data. For this pre-100 milestone the owner requested an independent UI review. Record its observations separately from the detector, fix confirmed problems and recheck the affected states.
3. Rebuild the final Linux package after UI changes. Keep package builds sequential. Compare both extracted executables, the installed UI and the standalone app's embedded assets with the same tested build. Launch it in a disposable profile. Record the checksum, evidence, limitations and failed checks separately.
4. Keep [the roadmap](../../../docs/ROADMAP-CHECKLIST.md) authoritative. Add new requirements there and record enduring lessons with their regression cases here. Update [the field guide](../../../docs/DESKTOP-FIELD-GUIDE.md) for user-visible behavior. Never refresh a reference or change an expected result merely to hide a failure.
5. When a push is authorized, review the exact staged diff, exclude private material, use `[skip ci]` and push only the verified milestone to the authorized backup branch. Compare the remote commit and tree with the local ones, and verify main stayed untouched. Report what was tested and what remains external. Stop at the agreed boundary.
