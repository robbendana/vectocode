# VectoCode master specification

VectoCode is a local-first coding workbench. It should let a person start with a repo or an idea, see a working result, and steer several agents through one conversation. The experience should be calm, premium black, and easy to use with one account. A person with several projects can stay focused on one and see the decisions that need them in a single place.

## Current implementation scope

For a continuation, start with [the desktop handoff](WORKBENCH-HANDOFF.md#start-in-antigravity). In this preview [VectoSpark, VectoDirector and VectoFleet](WORK-MODES.md) are the three work modes. `/goal` works with all three. The Auto and Long Horizon labels below describe earlier proposals.

For the current desktop milestone use [the pre-100 roadmap](ROADMAP-CHECKLIST.md#desktop-before-the-100-improvement-pass) and [desktop field guide](DESKTOP-FIELD-GUIDE.md). Preserve the approved Platinum interface while extending the engine. The earlier visual proposals are archived for reference. The [background coordination contract](API-CONTRACT.md#background-coordination) describes the working commands, recovery, and limits. The broader goals and milestone table below describe the roadmap.

## Product rules

- Build on the existing Rust engine, desktop shell, browser interface and provider adapters. Desktop, browser and the planned dedicated phone app share the project state.
- Use one coordinated task across the person's signed-in CLIs and enabled API or local models. Agents take complementary assignments and return one integrated result. The user can choose a lead model and override Plan, Build, and Check.
- Let a model propose plans and respond to judgment calls. Rust owns state, limits, policy and execution. TypeScript presents consistent actions across chat, preview and voice.
- Use Auto for everyday work. Keep Quick, Orchestrator and Team available. Long Horizon gives a job a longer, bounded run profile and can use any suitable workflow.
- Run here or on the person's own SSH host. Provide a built-in browser and supported computer controls. Discover inherited tools and provide guided MCP setup plus a path to create project plugins.
- Put the running work in view. Show a small design proposal when a meaningful choice arises, support feedback tied to the draft, and return the checked result. Preserve the last working preview while the next one is prepared.
- Keep Live Voice explicitly activated through its existing keyed providers. Connect it to the same task actions as chat. Support local dictation, per-reply playback, and automatic read-back for mic turns. Install selected voice packs from the app. Recommend Kokoro after packaging checks, using the current Piper path to prove the first chat read-back loop.
- Record observed checks against the candidate reviewed. Pending, failed and stale evidence must be visible. Keep routine updates in activity and surface decisions that need the person.

## Supporting specifications

| Document | Use |
| --- | --- |
| [Product vision and research](PRODUCT-VISION.md) | Positioning, competitive sources, creator experience, provider integration, and the Antigravity refinement handoff. |
| [Harness design](HARNESS-DESIGN.md) | Proposed defaults, controls, workflow, SSH, Long Horizon, quotas, voice, review, and acceptance checks. |
| [Workbench UI proposal](WORKBENCH-UI.md) | The visual structure, interactive changes, project focus, and movable voice dock. |
| [Workbench UI audit](WORKBENCH-UI-AUDIT.md) | Current labels, controls, behavior gaps, and quality checks for each surface. |
| [Slash command audit](SLASH-COMMANDS-AUDIT.md) | Current command inventory, behavior gaps, and mapping to the new task actions. |
| [Existing API contract](API-CONTRACT.md) | The current entry points and compatibility baseline. |

## Implementation order

| Milestone | Deliverable | Finish condition |
| --- | --- | --- |
| Review in the workbench | A polished dark Review surface beside chat. Open a draft or preview, attach versioned feedback, and send it from the work surface. | Test the real browser flow at desktop and phone widths. A saved note appears in the correct project and version, and reaches the intended thread. |
| Voice navigation and focus | Connect existing Live Voice to explicit review and thread actions. Make pending decisions visible across projects. | A spoken or simulated voice turn opens the intended review or reports its state. Opening a decision in another project preserves other work and returns to the correct thread. |
| Accurate verification | Have required checks report what ran on the integrated candidate. Remove false readiness from the Orchestrator and VectoHive paths. | Exercise success, failure, unavailable check, and stale evidence. A failed or skipped required check does not produce a verified result. |
| Shared task and coordinator | Prove one task with persisted assignments, complementary provider work, and a finding sent to another worker. | Recover from a checkpoint without duplicate work, explain a reassignment, and return one integrated candidate with evidence. |
| Expand from the tested slice | Extend host support, quota routing, plugins, voice packs, approvals and the phone companion using the detailed design. | Use the acceptance checks for the feature before presenting it as working. |

Resolve routine decisions locally and keep moving. When a question needs the project owner, record the choice and impact, then continue independent work. Work under the repository’s existing rules. Prefer a complete, exercised path over several partial features. Keep project memory and the implementation report current enough for a clean Antigravity handoff.
