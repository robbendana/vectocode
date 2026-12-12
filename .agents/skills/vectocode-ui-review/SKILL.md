---
name: vectocode-ui-review
description: Audit and refine a desktop coding workbench for clear hierarchy, accessible controls and real task continuity. Use when reviewing VectoCode screenshots, proposals or frontend changes, when asked to remove AI UI slop, or when improving button feel, pane organization, agent feedback or keyboard behavior.
---

# VectoCode UI review

The person should be able to keep building while models coordinate. Judge the interface by how little effort it takes to choose the right task, steer the work and assess the result. A visual pattern alone cannot establish who made an interface.

## Start with evidence

1. Establish scope. For a critique or plan keep product files untouched. For an approved implementation respect the selected worktree, app conventions and existing capabilities. Keep user work intact.
2. Pick one real task with a meaningful output. Record the starting screen, viewport, scale, theme, language and interaction path. Collect an empty state, active thread, reviewable result and failure or interrupted state. Hide sensitive information. Avoid customer data and external effects.
3. Read [the design rules](references/design-rules.md). Compare the same task with user-provided references. Use public primary documentation where needed. Keep separate what a screenshot shows, what a document promises and what you actually tested. Say when a screenshot is unavailable. Avoid sending private UI to reference services.
4. Before changing anything, write one sentence for the job of each pane. List the visible controls in reading order. For each, record its purpose, destination, frequency, side effect, accessible name and any equivalent shortcut or duplicate. Decide keep, move, combine, relabel or remove. Retain every needed capability and a discoverable route to it.

## Protect the workstation

- Left holds projects and threads. Center holds the conversation and composer and gets the most usable width by default. Right holds context, results and tools. Keep boundaries resizable. Never substitute a dashboard or make a sample website the primary view.
- Follow a selected task from the left to the chat header, draft, active workspace, result and feedback destination. Flag a single mismatch as a blocker. Expanding a folder is different from targeting it.
- Keep an active draft, scroll, selected file and pending feedback stable through a background update, pane resize and round trip to another project. Background events never steal focus.
- Show one legible current step. Reveal model roles, quotas, costs and handoffs on demand. Keep the active permission scope and any new billable choice visible. Do not invent a working capability or verification result.
- Check a real change before approving an interaction design. A line, visual pin or passage must retain its thread and revision. An expired diff has a distinct state. Approving a result, applying code, committing and publishing are different operations.

## Assess and prove

Use [the test runs](references/acceptance.md). For a trusted build with the Impeccable detector available, inspect source and a locally rendered state separately. Verify findings by hand and report unavailable checks. For a local page under test an optional, read-only [DOM probe](scripts/inspect.js) can highlight likely issues. Run it in an isolated development browser through the project's browser test tooling, once per state. Its output contains geometry and structural markers, never copy or input values. It cannot prove visual quality, focus behavior or accessibility. When only images are available, skip it and mark interactions untested.

Classify findings as **blocker** for a wrong destination, inaccessible required action, lost draft, false success or unsafe effect, **friction** for delay or ambiguity, and **finish** for inconsistent craft. Review all candidates in context. Do not optimize counts, hide necessary controls or erase focus indicators to pass a scan.

For each finding report the screen and state, observation, user impact, proposed change and repeatable check. Give the most consequential issue first. If implementation was requested, prove the smallest complete workflow with working controls before propagating changes across the shell. Compare full-size before and after under the same conditions and include close views of the critical controls. Explain remaining gaps and failed checks. Never mark a static image as a tested interaction.

See [research and limits](references/research.md) for the rationale and original sources.
