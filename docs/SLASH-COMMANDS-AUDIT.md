# Slash commands for the coordinated workbench

This audit maps all 36 built-in commands in the parity schema to the proposed task actions. The proposed mappings are design work. Existing command names and behavior remain the compatibility baseline until the replacement path is implemented and tested. [Settings and commands schema](PARITY-SCHEMA.json) · [Runtime dispatch](../crates/vectocode-core/src/commands.rs#L691) · [Harness design](HARNESS-DESIGN.md)

## Implemented with the current composer

`/agents` now reports actual assignments. Its `auto`, `plan`, `resume`, and `evidence` subcommands use the [background coordination API](API-CONTRACT.md#background-coordination). The later table describes the broader design.

`/voice` opens voice settings without starting capture. Use `/voice on` or the microphone start action to begin an explicit session. `/browser` fills a validated address for review. `/loop` opens the form. Definitions stay paused until the user starts a bounded timer in a specific window.

`/boost`, `/effort`, `/model` and `/shield` apply to the current chat or a pending chat selection. `/clear` opens a new chat in the same project and working copy. `/resume` selects a matching conversation or offers a scoped picker. `/compact` saves a masked checkpoint and leaves the complete chat in local history.

## Changes that matter first

- The catalog, composer and runtime now separate `/flow` from `/orchestrator`. The `/orch` alias selects Orchestrator. Text after a mode switch remains an unsent draft.
- `/goal` currently writes a checklist and changes gear. Give it a durable objective, an explicit stopping condition, checkpoint recovery and real checks before using it as Long Horizon entry.
- `/hive` and `/swarm` can switch mode and post a brief. A team run needs a real task and assignments through the same action as the Team picker.
- `/review` adds a human review item to Needs attention. Its message reports the queued review. An independently executed reviewer can be added when the shared task model supports one.
- A command opening an artifact, directing a task, or authorizing use should go through the same engine action as mouse or live voice. Give command results an explicit target and outcome.

## Work and review

| Command | Proposed action |
| --- | --- |
| `/quick` | Select a scoped single-agent run. |
| `/flow` | Select plan-first work with a build and checks. |
| `/orchestrator`, `/orch` | Choose staged Orchestrator work and surface the lead-model controls. |
| `/hive`, `/swarm` | Open or start the parallel Team workflow on the task. |
| `/plan` | Produce a readable plan or set plan-only intent using the same project permissions. |
| `/goal` | Set a durable task outcome, required checks, and an optional Long Horizon run profile. |
| `/boost` | Request more effort or a deeper check within the existing task’s limits. |
| `/grill`, `/grill-me` | Ask only the clarifying questions that materially change the plan. |
| `/diff` | Open Changes for the selected candidate. |
| `/review` | Open Review or request an actual check or reviewer. |
| `/rewind` | Show or restore a selected checkpoint through the Git and approval policy. |

## Conversation, context, and project setup

| Command | Proposed action |
| --- | --- |
| `/compact` | Compact the current conversation while retaining decisions and references. |
| `/autocompact` | Set the effective context-compaction preference. |
| `/context` | Open current task and conversation context. |
| `/clear`, `/new` | Open a fresh thread in the current project. |
| `/resume`, `/switch`, `/conversation` | Locate a thread or restore a durable task. Tell the person which operation was used. |
| `/rename` | Rename the focused thread. |
| `/memory` | Read or save scoped project memory. |
| `/learn` | Propose a memory update with a reviewable summary. |
| `/init` | Detect and propose project setup, rules, and checks. |

## Runtime, permissions, and tools

| Command | Proposed action |
| --- | --- |
| `/shield`, `/permissions` | View or change the allowed permission preset at its actual scope. |
| `/model` | Choose the current model, or open Team to select a role or lead provider. |
| `/effort` | Set the allowed effort for a step or role. |
| `/usage`, `/cost` | Show actual provider windows, reset times, telemetry freshness, and approved API spend. |
| `/status` | Summarize current work, blockers, and decisions by task or project. |
| `/doctor` | Run diagnostics on the selected host and connection. |
| `/changelog` | Show the app’s version changes. |
| `/voice` | Open voice settings or change an explicit voice session control. |
| `/browser` | Open the built-in project browser or handle an approved target. |
| `/schedule` | Open or create a schedule with its host, task and effects visible. |
| `/loop` | Configure a recurring task with the schedule engine. A Long Horizon run is a separate bounded task. |
| `/settings` | Open a requested settings area and show effective values. |
| `/mcp` | Open Connections, with inherited, local, and remote tools visible. |
| `/hooks` | Open lifecycle automation controls and their effective scope. |
| `/plugins` | Open, build, or test a project plugin. |
| `/agents` | Open current team assignments, dependencies, and blockers. |

Keep custom commands discoverable beside built-ins. Test aliases, disconnected providers, ambiguous targets, and scoped permissions through the normal composer dispatch. Add a command only when it maps to a useful action the engine already exposes.
