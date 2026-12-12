# VectoCode workbench UI proposal

The desktop should open to one project, its conversation, and the thing being built. The workbench should keep its calm even when several other projects are running. Show the current activity, make the next useful action easy to find, and let a developer open the exact plan, diff, checks, or terminal when needed.

## Desktop layout

| Area | What should be visible | How it behaves |
| --- | --- | --- |
| Project rail | Current project, pinned projects, compact rows for the others. A dedicated **Needs attention** entry. | Expand only the current project by default. Keep a project’s draft and last surface when switching. Put settings and connections below the work. |
| Workspace header | Project, thread, and one current state. Shortcut to search and to open the active preview. | Open another project deliberately. Asynchronous work updates the status without shifting focus. |
| Conversation | Current work and decisions in chronological order. A simple composer with mic, attachments, and **Team**. | Keep worker details collapsed until asked. A selected element or passage appears as removable context next to the draft. |
| Right-hand workspace | Direct routes to **Preview**, **Artifacts**, and **Context**. Keep review feedback and checks beside the artifact. | Open from chat or the toolbar. Expand an artifact into the main workspace when it needs room. Keep the conversation reachable. |
| Live Voice | A compact dock with talking state, mic, mute, and stop. | Move it by a handle, collapse it into a bubble, and reopen it without restarting the session. Save the position on the device and constrain it to the usable viewport. |
| Activity and engineering tools | Assignments, check evidence, terminal, files, changes, and provider usage. | Open from the project status, relevant result, or search. Keep routine events inside the activity view. |

On a narrow screen, show the current conversation or preview and keep the other one a tap away. The project rail and deeper tools become drawers. Preserve visible focus, labeled controls, and comfortable touch targets. A user should always know which project a voice instruction or approval will affect.

## Visual direction

Use a near-black canvas and cool neutral surfaces. Distinguish the active artifact with one step in brightness. Use Platinum for actions, focus and selection by default. Honor the user’s highlight choice and keep diff, success and failure colors independent. The header, preview, and composer should have a clear hierarchy with consistent spacing. Use the existing Inter and Geist Mono families. Give artifact titles a distinct Inter scale and reserve mono for versions, commands, and other exact values.

Keep useful controls in consistent locations, with a small number visible at any moment. Replace decorative thumbnails with the artifact’s name, type, state, and actual preview. Use motion for orientation, such as expanding Review or collapsing the voice dock. Follow the device’s reduced-motion preference.

## How the interface changes with the work

| Moment | UI behavior |
| --- | --- |
| A fresh project opens | Give the user a first action, then show a working preview as soon as the app can provide one. Handle setup in the background when policy permits. |
| A difficult request starts | Show the outcome and one progress line. Let the user open **Team** to see the lead model, assigned workers, and the reason for routing. |
| A design choice needs input | Show a small proposal inline or in Preview. Keep independent work going while the affected part waits for a decision. |
| The user points at something | Bring the selected element, passage, or media position into the composer. Attach feedback to the exact version. |
| A revision is ready | Keep the last working view available. Show the updated artifact, the feedback it addresses, and actual check results. |
| Another project needs approval | Add one actionable entry to **Needs attention**. Open the exact project, work, and decision from it. |
| A provider reaches a limit | Show the handoff or blocker at the relevant job. The activity view explains the context and selected fallback. |
| The user asks by voice | Route the supported action to the active or explicitly named project. A spoken status question can be answered without opening a panel. |

## Implementation priorities

1. Polish the current right-hand Review surface, including the active draft, its version and notes, and the quiet artifact list.
2. Reorganize the project rail around focus and cross-project attention. Retain existing project navigation and editing actions.
3. Connect the current composer, Review, and voice controls to stable project actions. Add a movable and collapsible dock.
4. Put runs and their evidence behind one expandable activity view. Let TypeScript render the engine’s observed state.
5. Check desktop and phone widths against actual projects. Use a multi-project scenario with one decision pending, a selected preview, an active voice dock, a provider handoff, and a resumed draft. Measure how many steps it takes to reach the correct action and return to the original work.

This proposal complements the current product and behavior specifications. [Master specification](MASTER-SPEC.md) · [Harness design](HARNESS-DESIGN.md)
