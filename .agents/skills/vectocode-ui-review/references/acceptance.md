# Repeatable UI review

## Automated aids

If available, use the official Impeccable detector on a trusted local source directory and the rendered local fixture. The reviewed CLI version is 4.13.11. Keep results in a private temporary directory. Prefer an already verified local binary. A pinned one-off fallback is `npx --yes impeccable@4.13.11 detect --json ui/src` in a project where downloading that package is permitted. Use the built-in help to confirm options for another version. Never scan a production session or send screenshots, keys or user files to a third party.

```sh
impeccable detect --json ui/src
impeccable detect --json "$LOCAL_DEMO_URL"
```

With this version, exit 0 indicates a clean run, 2 indicates findings, and 1 indicates an execution error. Keep source and runtime counts separate. Check for false positives from shared CSS, invisible or disabled states, decorative text, gradients and opacity. Review rendered contrast independently. A missing executable or failed render is an untested step.

Evaluate the contents of `scripts/inspect.js` as one JavaScript expression in a local test browser after the state settles. For Playwright, read the file as UTF-8 and call `page.evaluate(probe)`. It returns tag, bounding box relative to the viewport and one candidate kind at a time. Results include offscreen elements with layout. Scroll to verify each one. Cross-origin frames, shadow roots, pseudo-elements, spacing exceptions, overlapping targets, labels and focus behavior require separate inspection.

- **nested-interaction** means one interactive element contains another. Check actual accessibility tree and activation.
- **small-target** means a dimension under 24 CSS px. Check the WCAG 2.2 spacing and other exceptions before deciding. Test actual hit area.
- **pill**, **side-accent** and **nested-frame** are visual prompts. Group comparable cases and explain why each matters. Never remove a focus outline or a meaningful diff marker to silence a warning.

## Manual passes

Test the same fixture at 1280, 1440 and 1920 CSS px, then a narrow window, enlarged text, 200% zoom, reduced motion, keyboard only and a screen reader. Test on the supported desktop shell as well as the browser. Separate an untested platform from a pass.

1. Start with no repository. Open a local test folder. Try a missing connection. The next action must make sense without credentials. Confirm project, branch and host before the first write.
2. In a fixture with seven projects, expand a different project while drafting. Verify the target stays fixed. Switch threads, receive a background event, handle a decision and return. Verify draft, focus, pinned material, selected file, scroll and pane widths. A single issue shared by several threads should be explained once.
3. Ask for a change. Expand and collapse work details. Test an eligible handoff, a pinned model, unknown quota, disabled paid fallback and no other eligible role. Confirm no implicit provider or permission changes. Try steering, queuing and stopping through both menus and keyboard.
4. Open the resulting diff from its source turn. Attach two line comments to a draft. Navigate to another project and back. Produce a new revision. Old comments stay attached to the old one. A stale check cannot approve a new result. Also try expired content, no changes, a failed check and an unavailable preview. Confirm Git actions remain separate.
5. Open a local browser preview and a terminal, then change the pane size. Verify the user can still send, stop and return. Do not execute external side effects. Test mic-denied, no live key, muted, end, collapse, move by keyboard and read-aloud interruption with fixtures.
6. Reopen an interrupted local task. Show what survived, the last completed step, current worktree and next safe action. A running process must never appear abandoned. A queued worker must never look like a passed check.
7. Check normal text at 4.5:1, large text at 3:1 and required non-text visual information at 3:1 against adjacent colors. Tab through all controls. Confirm focus remains visible and unobscured. Check that removing hover leaves no invisible required action. Review primary action order and reading order in English and Spanish.

## Result format

Record the task, build, viewport and scope, then list each finding with severity, screen, evidence, impact, recommendation and retest. End with tested, failed and untested paths. A release recommendation requires evidence from real interactions. A proposal can specify these checks as future gates.
