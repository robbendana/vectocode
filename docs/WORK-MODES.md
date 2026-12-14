# Choose who works on the task

For a change you can describe in one sentence, try **VectoSpark**. Choose **VectoLead** when a lead should ask other models for help as questions come up. Choose **VectoFleet** when different parts of the job can proceed at the same time. The mode belongs to the chat. A goal gives that mode a result to work toward.

[Work modes](assets/readme/vectocode-modes.png) · [The command menu](#the-command-menu) · [Live Voice](DESKTOP-REVIEWS.md#one-live-conversation) · [Test evidence](DESKTOP-VERIFICATION.md)

## A signup form that works on phones

Try the [signup example](examples/signup.html). On a narrow phone the button should sit below the email field. On a laptop the two should sit side by side. Entering an invalid address should leave the form ready for a correction.

| What you need | What to do | What to expect |
| --- | --- | --- |
| A small fix | `/spark Keep the signup button on screen at 320 pixels.` | One model works in the selected copy with the chat’s permissions. |
| One person responsible for the edit, with help | Select Director, expand **Helpers for this request**, choose the specialists and send the task. | The lead can ask a layout specialist to trace the overflow, read the answer and ask another specialist about keyboard access. The lead can also finish directly. |
| Separate changes to the page and tests | Enter `/fleet Update the signup layout in src and add phone tests in tests.` in a Git project with those folders. | Review the proposed owners and folders. Independent assignments run in separate copies. Inspect the combined copy and its checks before accepting it. |

### VectoLead

Approve the lead, the allowed models, and the project they will see for this request. Check provider names carefully. A provider may charge for each consultation. **Optional assignment limit** starts blank. It counts helper assignments. A provider may make additional internal requests.

The lead decides what to ask next after each reply. It can consult several specialists. Helpers receive the original task and a focused question. Eligible command-line helpers can read the project. Local text models can only analyze supplied text. Helpers have no edit authority. Repeating an identical question to the same helper returns control to the lead. A separate **Independent review** requires its own eligible model and confirmation.

Use **Follow my plan** or `/path` when you want to inspect the plan before edits. A pending plan expires after ten minutes. Selecting a different model or working copy can invalidate it. Plan-only permissions stay read-only.

### VectoFleet

1. Type a goal, dictate into **Team goal**, or select **Use as team goal** on a reply. Review proposed text before starting. Your chat draft stays in the chat.
2. Choose **Review team**. Check the source commit and who owns each folder. **Customize** lets you change assignments. Check the team again after edits.
3. Choose **Start Fleet**. The engine verifies the exact proposal again. An approval is good for one start and expires after two minutes.
4. Open **Map** for dependencies or **Activity** for delivered reports and elapsed time. Select an assignment for the task, model, evidence and any blocker. A handoff carries a bounded report. The next worker still works in its own copy.
5. Review the combined copy. The original folder keeps any uncommitted edits. Only work committed before launch enters the starting copy.

[Team goal](assets/readme/fleet-start-panel.png) · [Forty assignments](assets/readme/forty-mixed-panel.png) · [Activity](assets/readme/fleet-activity.png)

A team can have 1–64 assignments. The number running at once depends on free slots, dependencies, the configured build limit and provider availability. The suggestion uses processor count, available memory and current work. It is an estimate. With two free slots and forty ready assignments, two can start and the others wait. **Team options** contains these controls. Time and model-call fields are optional. Leaving them blank adds no user budget. Provider, permission and capacity limits still apply.

For a large team, the map changes to a numbered grid. Use the arrow keys to move between owners. Home and End jump to the first and last. A line shows a real dependency. Motion indicates that a report arrived. Reduced motion preserves the status and event history. A stopped assignment blocks unfinished work that depends on it. **Stop all** ends the team. Conflicting work or a failed integration needs inspection.

## A goal in any mode

Choose the mode first, then give the chat an observable outcome.

```text
/goal Keep Join the list visible at 320 and 390 pixels. Verify keyboard
submission and recovery after an invalid email. Run the project tests.
```

VectoCode shows which checks it can run. Review them before allowing project scripts to execute. For repeated work, use an editable Git checkout, supported project tests and a connected provider that supports read-only planning. Review these scripts in unfamiliar projects. A normal goal has no preset duration. For a time limit, put a whole number from `1h` through `24h` before the outcome. The workbench and computer must stay running.

Each round plans a change, works on the selected copy, runs the approved checks and asks for a fresh read-only review against the goal and edge cases. A failed test overrides a positive model report. VectoSpark uses its own model. VectoLead can gather approved advice first. VectoFleet performs this work on its combined candidate after the team finishes.

The loop can stop on sufficient evidence, repeated lack of progress, a blocker, changed checks or permissions, cancellation, or a selected limit. If repeated checks are unavailable, an untimed goal can still run once with the selected mode. A timed goal requires checks. Inspect the result yourself for any requirement the tests cannot measure.

| To… | Use |
| --- | --- |
| See the last goal and progress | `/goal` |
| Restore the goal as an editable draft | `/goal edit` |
| Stop its running job | `/goal pause` |
| Review and retry the goal | `/goal resume` |
| Clear a stopped goal and keep the conversation | `/goal clear` |

## The command menu

Type `/` to see these fifteen actions. Select a work mode on its own to change mode, or add the request on the same line. A Fleet request prepares a proposal. Other work commands can start a model, subject to the current permissions.

| Command | What happens |
| --- | --- |
| `/goal` | Show the goal, or add an outcome to start one with the current mode. |
| `/spark` | Give one model the task. |
| `/lead` | Let the lead decide which approved helpers to consult (`/director` and `/vectodirector` remain compatibility aliases). |
| `/path` | Ask Director to prepare a plan for review before editing. |
| `/fleet` | Prepare a team for this project and chat. |
| `/pulse` | List active work and pending approvals across open projects. |
| `/resume` | Return to a saved conversation in this project. Add a chat name to narrow the search. |
| `/checks` | Open the last run’s evidence in this chat and working copy. |
| `/code-review` | Check the current project’s changes and open the review. |
| `/security` | Start a local security check for this project. |
| `/diff` | Show changed files and their changes. |
| `/context` | Inspect what is taking up space in this conversation. |
| `/compact` | Save a checkpoint to make room. Include what to keep. |
| `/usage` | Show reported provider usage and remaining allowances when available. |
| `/doctor` | Check local connections and provider setup. |

Project commands still work. Older supported names stay available for compatibility. See the [command definitions](PARITY-SCHEMA.json) and [desktop action tests](../tests/workbench-commands.py).

## Design references

The Antigravity manuals distinguish a lead directing private helpers from a team coordinating separate assignments. [Orchestrators](https://antigravity.google/docs/subagents/#multi-agent-orchestrators), [Swarm](https://antigravity.google/docs/swarm/), [Boost](https://antigravity.google/docs/boost/) and [Teamwork](https://antigravity.google/docs/teamwork/) describe different ways of distributing work. Boost concentrates effort on a difficult implementation and its checks. Teamwork coordinates work over milestones. [Release notes](https://antigravity.google/docs/changelog/) document how those workflows changed. [Codex commands](https://developers.openai.com/codex/cli/slash-commands/) informed the goal controls.

VectoCode uses its own [Director](../crates/vectocode-core/src/orchestrator/director.rs), [goal loop](../crates/vectocode-core/src/orchestrator/director/horizon.rs) and [Fleet runtime](../crates/vectocode-core/src/fleet/runtime.rs). Its tests exercise [helper scope and goal evidence](../tests/director-engine.py) and [forty concurrent local fixtures](../tests/fleet-scale.py). A fixture run demonstrates coordination on that test machine. Real provider response times and capacity vary.
