# VectoFleet controls

**Recommendation for the desktop**
Keep one goal in the chat and one editable proposal in Work. Review the people, models, limits and source commit together. Starting the team should always take a separate click.

## Choose a mode

| Mode | What happens next |
| --- | --- |
| VectoSpark | Send a focused request directly. |
| VectoDirector | The lead can consult [approved helpers](../WORK-MODES.md#vectodirector). Choose **Follow my plan** for a plan checkpoint or **Adapt as needed**. |
| VectoFleet | Enter the goal in the composer or in Work. **Review team** prepares a proposal in the selected project and chat. |

Each mode keeps the existing permission choice. Independent review is optional and requires confirmation for its separate model call. A policy or missing capability can still prevent execution.

## Review the proposal

1. **Map** shows dependencies. Large teams use a numbered grid. Select an agent to see its work. Open **Activity** to inspect reports and elapsed time. **Assignments** lists every owner, including agents waiting for capacity.
2. Inspect the task, acceptance check, folder, dependencies, tools, model and usage. Edit a task, add an owner or remove a task that no other assignment needs. Automatic routing uses the engine’s catalog. Pinning a specific model blocks that assignment if it becomes unavailable.
3. Open **Team options** for simultaneous slots, local models and handling blockers. Leave time and model-call limits blank unless you want a budget. Local Fleet workers provide text analysis only. The engine limits simultaneous work according to configured memory capacity.
4. Check the source branch and commit. Workers start in separate copies of that commit. Uncommitted edits stay in the original folder. Starting does not publish changes.
5. **Recheck team** validates the scope and available models. Review any changed result. **Start Fleet** uses a single-use approval that expires within two minutes. Editing or changing the task invalidates readiness.

## Follow the work

Reopen the run from its chat. **Activity** shows the latest recorded worker updates. **Stop assignment** targets one owner. **Stop all** targets the selected run. Review the combined copy and each available worker report under **Checks**. Project scripts require an explicit decision. Results for a different revision are historical. A model opinion is separate from test results and a person’s UX assessment.

## Scope and next proposal

This desktop implementation supports one project and chat per team, up to 64 assignments and at most 64 concurrent slots before machine limits. The fifteen-agent study illustrates a possible team. The application displays the engine’s actual proposal. A future release could add per-worker pause, steering and replay after the engine can acknowledge and recover each operation. Coordinate work across separate projects with individually reviewed workspace instructions.
