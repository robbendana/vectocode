# VectoCode harness design

See [the current 15 commands and work modes](WORK-MODES.md#the-command-menu) for the desktop preview.

[Product vision and research](PRODUCT-VISION.md)

VectoCode should make one active project feel simple even when several projects are running. A creator opens the project, says what they want, reviews a working result and keeps going. A developer can open the same task’s plan, agent assignments, terminal, code changes and evidence. This document specifies proposed defaults, what can be changed, and where each control belongs.

The desktop preview has 50 settings and 15 primary slash commands. It already resolves settings across managed policy, CLI overrides, machine-local settings, project settings, global settings and defaults. It has a provider picker, worktree isolation, triage, review, and local and live voice. These are the starting points for the decisions below. Descriptions of future behavior are design decisions. [Settings inventory](PARITY-SCHEMA.json) · [Current API](API-CONTRACT.md)

## How controls fit together

The main workspace has three everyday decisions. **What are we making?** belongs in the project and composer. **Who should work on it?** belongs under **Team**. **What needs me?** belongs in the workspace-wide attention view. File, terminal, review, permission, and output controls appear beside the work they affect. Searchable Settings and the command palette provide stable access to the full harness.

Each setting needs an effective value, an owner, and a clear consequence. Preferences such as layout and playback can be device-specific. Project configuration covers team roles, checks, environment recipes, and tool access. A run can override an eligible model or work mode for that run. A lower scope cannot expand locked permissions, bypass a denied action, or turn on an account that the project has disabled. Where two controls interact, show the effective choice and its source.

A run records the settings it started with. Follow-up decisions can change future work in that run. Already granted access can be revoked promptly. Any request that would increase privileges or cost uses the current effective policy.

## First launch and project setup

| Decision | Proposed default | When the person acts |
| --- | --- | --- |
| First screen | Offer **Open a folder**, **Connect a repository**, and **Start a project**. Put the composer next to the open project. | Choose a folder, a repository, or describe a new project. |
| First agent | Offer an installed, ready provider if one exists. One connection is enough to reach the first preview. | Select a different provider or open its official sign-in. |
| Repository connection | Import metadata and ask for the target folder only when a clone is required. | Choose a repo and confirm the location. |
| Project detection | Detect language, package manager, launch command and checks in the background. Save the result as a project recipe with **Edit setup**. | Resolve ambiguity or approve a setup action with material effects. |
| Missing tools | Show the missing tool and the next action in the project. Keep other available work moving. | Choose an installation path or retry after installing it. |
| Environment variables | Discover required variable names from project examples and errors. Show where each value is used. | Supply missing values through the project’s secure setup panel. |
| Secret values | Store credentials in the vault and pass them only to authorized jobs. | Add, verify, replace, or revoke a key under **Connections**. |
| First preview | Launch the detected local app when project policy allows it. Show a single status until the preview responds. | Open the preview or change the launch command. |
| Resume | Open the last active project and thread on the current device. | Switch projects from the sidebar or search. |
| Setup failure | Preserve the project and show the first fixable problem with **Retry**. | Act on that problem. The rest stays in activity history. |

## Workspace, focus, and speed

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| Visual direction | True black and quiet warm-neutral surfaces. Use spacing and type hierarchy to separate work. Reserve the warm accent for decisions that need attention. | Appearance can control contrast and density. |
| Active project | Keep one project legible and visually dominant. Keep other projects compact and easy to reopen. | Project sidebar and search. |
| Cross-project attention | Collect approvals, blockers, and decisions by project. Collapse routine progress into one activity summary per project. | **Needs attention** in the main shell. |
| Background completion | Keep a record of completed work in its project. Never move the person to another project automatically. | **Activity** and notification preferences. |
| Inspector | Open Files, Changes, Context, or Terminal when the person requests it. Remember the preference for this device. | Toolbar and command palette. |
| Current preview | Keep the working version visible while a candidate builds. Keep selection, scroll position, and focus when possible. | Open or compare versions beside the preview. |
| Chat-driven actions | Surface a supported action when its state becomes available, such as **Compare** or **Review changes**. | Act where the result appears. |
| UI-driven chat context | Selecting an element or line puts a removable reference next to the draft. | Remove the reference or select a different target. |
| Early design review | For a task with meaningful design choices, show a focused preview of the proposed behavior while construction is still underway. Keep the current working preview available. | Open **Preview** or click an animation or prototype in **Artifacts**. |
| Right-hand workspace | Offer **Preview**, **Artifacts**, and **Context** as direct destinations beside the conversation. Open deeper code or diagnostic views when useful. | Choose a view or ask for it in chat. |
| Cross-project focus | Preserve each project’s draft and last opened surface. Keep a voice command scoped to the current project unless another is named. | Project switcher and visible task label. |
| Notifications | Surface actionable decisions. Group repeat notifications for the same blocker or approval. | Appearance and per-project notifications. |
| Background lifetime | While the engine is running, closing a thread or client leaves its jobs running. Exiting the engine asks about active work. | **Keep running in background** and project activity. |
| Responsive layout | Keep project navigation and deeper tools available as drawers on small screens. Hold the active task and its controls in view. | Navigation buttons and keyboard shortcuts. |

## Providers, models, and accounts

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| Connection types | Offer **Use existing sign-in**, **Use API key**, or **Connect local model**. Show which machine runs the agent. | **Connections**. |
| Native tools | Run the provider’s official executable or supported agent connection using its own authentication. | Select a configured instance for a role or project. |
| Hosted model APIs | Start with documented presets for Alibaba Cloud Model Studio, DeepSeek, and MiniMax. List only models the connection recognizes or the person explicitly configures. | **Connections**, with provider and model selected separately. |
| Local models | Discover local endpoints and show availability. Retain the loopback defaults for local discovery. | **Connections → Local model**. |
| Account availability | Distinguish ready, sign-in required, temporarily limited and offline. | Connection status and **Reconnect**. |
| Capability checks | Offer a model for a role when its runtime supports the necessary tools and the project enables those tools. | The role picker explains any unavailable choices. |
| Account selection | Use a configured provider with sufficient permitted capabilities. Keep one eligible provider for a simple task. | **Team → Automatic** or a fixed role choice. |
| Paid usage | Make the billing route visible. Enable automatic metered usage only within the project’s saved policy. | Per-project usage preferences and a one-run approval when needed. |
| Quota limits | Hold or move the affected job according to the project’s allowed fallback choices. Keep its worktree and evidence. | **Team → Fallback** or the blocker action. |
| Request sharing | Send the context the assignment needs, such as a limited diff or a browser reproduction. | Project rules for each connection and a preview of what will be sent. |
| Credentials | Use service-owned sign-in storage for native providers and vault storage for supported API keys. | **Connections** and **Vault**. |
| Provider defaults | Preserve a person’s explicit role assignment across restarts. Suggest alternatives when a connection’s abilities change. | **Team**, applied per project or for one run. |

### Route roles using actual capacity

**Automatic** should use the capacity a connection reports, along with its tools, role eligibility, saved preferences and whether it can reasonably finish its next assignment. Subscription price labels are descriptive. Capacity belongs to an account and, where present, a shared model quota group. A different model can still use the same limit.

VectoCode already normalizes some Claude Code, Codex, and Antigravity usage signals. Extend that work to distinguish account instances, hosts and quota groups. Prefer official, passive or account-status signals. Show when the information was last observed. [Current quota implementation](../crates/vectocode-core/src/quota.rs#L117) · [Claude Code rate limit data](https://code.claude.com/docs/en/statusline#rate-limit-usage) · [Codex App Server](https://developers.openai.com/codex/app-server) · [Antigravity quotas](https://antigravity.google/docs/cli/commands/usage/)

| Decision | Proposed behavior | What the person sees |
| --- | --- | --- |
| Usage windows | Use the five-hour and weekly budgets where reported. Evaluate both with their reset times and any model-group limits. | Remaining capacity, reset time, and the time of the last reading. |
| Missing or stale usage | Mark it unknown or stale. Consider a supported refresh. If allowed, schedule a bounded assignment and update status from the actual outcome. | **Usage unknown** with a refresh action where supported. |
| Shared capacity | Count each account and quota group once when planning concurrent work. Switching between models in the same quota group leaves that group’s headroom unchanged. | The shared group next to related models. |
| Capability first | Check write, browser, connector, model and project-permission requirements before considering available capacity. | The role picker explains unavailable choices. |
| Assignment size | Estimate the size of the next slice from the plan and observed prior work. Keep a margin for active assignments and required review. | A capacity warning plus options when an assignment is likely to exceed the window. |
| Routing preferences | Start with **Prefer included usage** in Automatic. Support a fixed model or a preferred model with an allowed fallback. | **Team → Automatic**, role choices and permitted fallbacks. |
| Switch a role | Schedule the next piece with an eligible provider. For active work, save the latest checkpoint and transfer goal, branch, decisions, and what remains. | A brief reason such as **Builder moved to Antigravity · Claude limit near**. |
| Actual limit reached | Back off until the provider-reported retry or reset time when available. Preserve the work and continue unaffected assignments. | Time to retry or the eligible fallback if policy allows one. |
| API fallback | Treat API capacity and spend separately. Use a chosen API key as fallback only when enabled, with a project or run budget. Reserve estimated cost for concurrent requests and reconcile it from reported usage when available. | The billing route, current estimate, and any configured cap. |
| Paid overflow | Respect the account’s credit behavior. Treat separately billed overflow as a distinct route and show when it can apply. | The enabled plan and paid fallback preference. |
| Route history | Save the decision, usage source, capabilities, and checkpoint used for handoff. | An explanation in project activity, with no need to monitor the meter while working. |

For example, if Opus is building and its five-hour window is nearly spent, let it finish a short safe step if there is room. Give the next build step to Neon if the enabled Antigravity account has room in its relevant windows and can do the work. Keep the current branch, test results, and remaining requirement in that handoff. If the person pinned Opus, honor that pin and show the next available choice. If there is only a metered API fallback, use it under the person’s allowed budget.

## Work here or connect over SSH

The project runs on the person’s own computer or a host they connect. VectoCode uses the local Rust engine on this computer and a headless instance of the same engine on an SSH host. The clients can reconnect to the host and read its saved task state. A Mac Mini or VPS that stays online can continue work after the laptop disconnects. Apply host capabilities, workspace permissions and provider sign-ins on the machine doing the work.

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| First connection | Discover compatible CLIs installed on the selected host. Offer guided official setup for tools the person chooses to add. | **Connections → Agents**. |
| Execution host | Default to **This computer**. Select a configured SSH host before creating a remote worktree or starting a job. | Project header and **Hosts**. |
| SSH identity | Use the host’s OpenSSH client, configuration and agent. Verify the server identity on first use and surface changed host keys. | **Hosts → Connect**. |
| Project location | Store the repository, host, workspace path and branch together. Open a folder already on that host or clone there with the owner’s Git access. | **Open folder**, **GitHub**, and project settings. |
| Provider preflight | Detect supported CLI binaries and authorized capabilities on that host. Surface a missing sign-in, key or installation in the project. | Host details and **Connections**. |
| Remote service | Run the headless engine as a user-owned service on the selected host. Persist worktrees and job state there. | **Hosts → Setup**, with an explicit host and project. |
| Preview over SSH | Forward the selected project’s preview port through the connection. Keep the host’s development server privately scoped. | **Preview → Open** or **Forward port**. |
| Drop or reconnect | A disconnect leaves work running while the host and its engine remain online. On reconnect, refresh the last known status from the host. | Host connection status and the activity history. |
| Host failure | Preserve checkpoints and explain when the host becomes unreachable. Reconcile its status before offering replay or reassignment. | **Needs attention** and the host activity view. |

## Built-in browser and computer control

The browser belongs beside the conversation and preview. Keep the browser session on the same host as the app under test, with the desktop or phone viewing it through the project connection. Use operating-system control for tasks that genuinely need native windows. Show which display and controls are available. The current engine already has a Chromium browser and OS control adapters for Windows, macOS and Linux, with different tool and permission requirements. [Computer capabilities](../crates/vectocode-core/src/computer.rs#L83) · [Browser API](API-CONTRACT.md#11-phase-2-interactive-review-pin-comments-live-preview--local-media)

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| Browser workspace | Give each project a browser session for previews, screenshots and interactive feedback. Keep task profiles isolated by default. | **Preview** and **Browser**. |
| Headless host | Use the built-in browser there. Offer computer control only when the host has an accessible desktop session. | Capability summary in **Hosts**. |
| Live takeover | Let the person take control of a browser or desktop interaction and give it back from the same surface. | **Take control** inside the session. |
| OS scope | Target the selected host and visible session. Apply the relevant operating-system and project permissions for capture and input. | **Computer controls** and the host’s settings. |
| Evidence | Attach the input, observed result and preview version when the browser is used to verify a change. | The project review and evidence view. |

## Inherit connected tools through their native providers

When an official CLI is connected, discover the names and capabilities of its installed models, plugins and connectors where its supported interfaces expose them. Show the tools together under **Connections**, with the owning CLI, host and project availability. A tool connected in Claude Code or Codex can be used by assigning its part of the job to that CLI in its signed-in session. The coordinator gets the permitted result and passes the relevant context on to another agent. Authentication remains with the provider that owns it.

The baseline has CLI inheritance controls for Claude, Codex and Antigravity. The proposed UI makes discovery automatic and explains what that particular connection can use. The discovery and execution paths must be verified independently for each CLI. A provider that exposes only part of its catalog should show its actual coverage. [Current inheritance controls](../ui/src/extensions-view.ts#L211)

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| Inheritance discovery | Discover supported native tools during connection and refresh when the CLI configuration changes. | **Connections → Refresh**. |
| Project use | Respect the CLI’s own authorization and VectoCode’s project permissions. Show which jobs can use an inherited tool. | Project permissions and the tool’s detail view. |
| Source label | Keep a provider and host label on each inherited tool. Show when a provider offers the same service through multiple connections. | **Connections**, with a preferred route per project. |
| Routing | Give the step to a signed-in agent with the required tool. Return a scoped result or artifact to the shared task. | **Team** or an override in the conversation. |
| Credential ownership | Keep the connector session in its source CLI. Record discovery metadata and verified task results in VectoCode. | Connection detail and provider sign-in. |
| External actions | Surface the actual action for approval when policy requires it, such as sending mail, creating an event, changing a database or deploying. | The task’s approval and activity cards. |
| Provider with limited discovery | Show which capabilities the connector adapter can verify. Preserve access through the native CLI where that provider exposes the action. | Connection status and provider capabilities. |
| Extra tools | Configure a direct connector only when the project needs a tool its enabled providers do not expose. | **Connections → Add tool**. |

A project can use a Notion brief from an inherited connector, request a Hyperframes deliverable through the agent that has it, and send a resulting review request through an approved mail connector. The same model applies to supported Trello, ClickUp, calendar, Supabase, Vercel, and Railway integrations. The project decides which tool acts and what data the next agent receives.

### Add an MCP server or build a plugin

Antigravity provides an MCP manager in the app and CLI, workspace-scoped server configuration, local processes and remote Streamable HTTP servers, plus OAuth or a credential prompt depending on the service. Its plugin authoring uses a versioned manifest, packages skills, MCP servers and agents, and supports local validation and installation. Bring that usability to VectoCode’s own interface. [Antigravity MCP](https://antigravity.google/docs/mcp/) · [Build plugins](https://antigravity.google/docs/build-plugins/)

| Decision | Proposed behavior | Where it belongs |
| --- | --- | --- |
| Find installed tools | Discover an existing supported CLI and check its ready state. Show its usable models and tools. | First project setup and **Connections**. |
| Add MCP | Offer **Use existing tool**, **Connect by URL**, or **Add local tool**. Validate connectivity and list available tools before enabling. | **Connections → Add tool**. |
| Sign-in | Open the provider’s official authorization when supported. Prompt only for the fields needed when manual client registration or a key is required. | The service connection sheet. |
| Service policies | Read setup requirements from the integration or provider. Label services that require an account plan, client registration or paid access. | The service detail panel. |
| Create a plugin | Turn a request such as “add Blender tools” into a project-local plugin draft with a manifest, scopes, and a clear tool list. | **Extensions → Create plugin** or the project thread. |
| Try plugin | Run a scoped connection test before enabling the package. Show the result and a sample safe operation. | Plugin review. |
| Enable and update | Enable for the current project by default. Show changes to tools or required permissions on update. | Plugin settings and project permissions. |
| Keep setup out of chat | Use a connection dialog or vault field for keys and sign-in. The agent gets the permitted connection capability. | **Connections** or the project blocker card. |

The first custom-plugin workflow should take a plain-language request to a local draft, explain what the plugin can do, run a small test and enable it for the chosen project. The first hosted flow should cover both a remote MCP server that accepts browser sign-in and one that needs explicit setup fields.

## Long Horizon

**Long Horizon** is for a hard task that deserves sustained work from several agents. The person gives one goal and chooses the host. The coordinator assigns complementary investigation, implementation and verification work, records attempted approaches, and updates the plan as evidence comes in. The app keeps one place for progress, blocked decisions and the next review.

Keep **Long Horizon** as a run profile that can be applied to **Auto**, **Orchestrator**, or **Team**. The first question is how the work should be organized. The second is how long it may continue without intervention. For an overnight run, the person can enter a goal, choose what will count as done, and set a ceiling such as ten hours. The lead model can begin with a sequential investigation and fan out when it finds independent work. The engine stops when the required checks pass, the budget ends, or every remaining step is blocked. If one step needs a decision, record it and continue independent work within policy.

Codex documents its own durable `/goal` as a way to continue toward a verifiable stopping condition. VectoCode can use that interaction with multiple native providers on one shared task. The current VectoCode `/goal` stores checklist text and changes the thread’s gear. A persistent goal, checkpoint recovery, and verification are still implementation work. [Codex goals](https://developers.openai.com/codex/use-cases/follow-goals/) · [Current goal handler](../crates/vectocode-core/src/commands.rs#L821) · [Slash command audit](SLASH-COMMANDS-AUDIT.md)

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| Start a long run | Select **Long Horizon** from the same project composer and inherit the project’s team and permission choices. | **Team** and the run summary. |
| Run limit | Agree on a time or usage boundary when starting. Let the coordinator stop earlier after the criteria are met or when progress stalls. | Long Horizon run controls. |
| Keep awake | Offer a run-scoped sleep inhibitor on the execution host where the operating system supports it. Show whether it was actually applied and release it when the run ends. | **Keep this computer awake** for the run. |
| Work in stages | Save findings, decisions, code checkpoints and check results as the team works. Give a follow-up agent the useful prior attempts. | Project activity and the checkpoint history. |
| New evidence | Revise affected assignments and retry checks on the updated candidate. Coordinate decisions that span several workers. | Task plan and the current candidate. |
| Progress and pauses | Notify at a decision, blocker, agreed milestone or end. Group routine activity into the same project entry. | Project notification and run preferences. |
| Resume | Recover from the recorded checkpoint and confirm current provider and host state before relaunching affected jobs. | **Resume** from project activity. |
| End of run | Return the integrated candidate, evidence, remaining unknowns, and what needs approval. | The usual project review surface. |

Keep Awake currently makes a real operating-system request on Windows. Add and verify a power inhibitor for the supported macOS and Linux hosts before offering it there. [Current implementation](../crates/vectocode-core/src/companion.rs#L84)

## Coordination and task behavior

### The intelligence layer and the Rust engine

Use a hybrid coordinator. A model proposes a plan when language judgment matters, such as decomposing a broad goal, choosing when to ask for design feedback, interpreting a review, or revising the plan after a surprising result. **Team → Orchestrator model** is an explicit picker. Choose any eligible connected model, including one accessed through an API, or leave the choice on Automatic. The lead model can propose roles and handoffs. The engine checks each proposal against the task and project rules.

The Rust engine validates and applies a plan. It owns ordered job state, scope, permissions, host selection, quota and budget rules, scheduling, checkpoints, and the observed results. When a model suggests an action or reassignment, the engine checks it against the current state. Simple routing, retries, progress, and routine handoffs can proceed from rules and recorded evidence. Ask the coordinator model again when a decision requires judgment. TypeScript presents the task, suggestions, and enabled controls from the shared engine state.

Start with a typed plan made of goals, steps, dependencies, role requests, and checks. Use a small set of state transitions with a durable history. Keep the plan readable and editable in the workspace. If the planner is unavailable, continue already-valid steps that the engine can run and surface any decision that requires judgment. A user can inspect the reason for a routing change and retain or override a role under the project policy.

### Keep modes as choices about how to work

| Mode | What the person is choosing | What should happen |
| --- | --- | --- |
| **Auto** | Ask normally and let VectoCode select an approach. | Start a bounded single-agent run for straightforward work. Ask the coordinator for a plan when dependencies, uncertainty, or parallel work warrant it. Show the chosen approach in activity. |
| **Quick** | Keep a small change in one pass. | One agent handles a scoped assignment. Preserve the same permission and evidence rules. |
| **Orchestrator** | Organize a job into stages. | Plan, build, then check. The coordinator manages dependencies, hands off context between stages, and updates the plan when a result calls for it. |
| **Team (VectoHive)** | Work on complementary pieces in parallel. | Use a coordinator and the investigator, builder, verifier, and reviewer roles as needed. Give workers scoped assignments and a shared place to exchange findings. The same role can have several workers when the job calls for it. |
| **Long Horizon** | Give a hard problem more time and room for several rounds. | Use checkpoints, a time or usage budget, and the appropriate team workflow. Bring back the integrated work and which requirements were checked. |

Build these choices on the current Quick, VectoFlow, Orchestrator, and VectoHive entry points. Keep a plan-first workflow available for people who want to review the approach up front. A verifier records observed tests on the candidate. A reviewer applies judgment to quality and fit. The engine tracks blocked or stalled work and escalates it when necessary. The exact roster depends on the job and the connections available.

Claude Code’s Ultracode can let Claude author a dynamic workflow. Its agent teams share tasks and messages. Antigravity’s Swarm has a coordinator, a shared board, and a verifier for parallel work, while its deeper orchestrators use additional rounds and review roles. Borrow the useful workflow patterns and use VectoCode’s own multi-provider planner and engine. [Claude Code workflows](https://code.claude.com/docs/en/workflows#let-claude-decide-with-ultracode) · [Claude Code agent teams](https://code.claude.com/docs/en/agent-teams) · [Antigravity Swarm](https://antigravity.google/docs/swarm/) · [Antigravity orchestrators](https://antigravity.google/docs/subagents/#multi-agent-orchestrators)

### Put design feedback before the full build

For a dashboard or an interaction-heavy app, let the coordinator suggest a focused design artifact early, such as a working mock-up or a short interactive motion study. Display it beside the conversation in **Preview** or **Artifacts**. Describe which parts are still provisional. The person can point at a state, animation, or element and give feedback before the team spends a whole run implementing the design. A comment updates the relevant requirement and worker assignment. The current working app remains usable while the next version is prepared.

Build on the existing inspector, Outputs view, context view, and preview review. Keep the interface predictable and allow the person to open those views from chat without taking them away from the project. Claude Code Desktop’s previews, session panels, diff review, and ability to reattach to a worker are interaction references for this workflow. [Current inspector](../ui/src/panels.ts#L17) · [Claude Code Desktop](https://code.claude.com/docs/en/desktop) · [Claude Code agent view](https://code.claude.com/docs/en/agent-view)

### Make Review a first-class workspace

Use one right-hand **Review** workspace with a surface suited to the selected material. Keep the conversation alongside it and allow a larger view when a layout, document or playback needs room. A person can point, type, dictate, or suggest an edit from the surface. The agent receives both the instruction and the exact place in the version being reviewed.

| Material | Inline feedback |
| --- | --- |
| App, site, or dashboard | Select an element or pin a spot with its viewport and state. Give feedback on a working interaction or early design study. |
| Image or canvas | Pin a point or select a region and say what should change. Preserve the coordinates on the reviewed version. |
| Document | Select a passage. Add a note or propose replacement text when the artifact is editable. |
| Video | Attach a note to a frame or a selected time range, with playback available at that spot. |
| Audio | Mark a time or range on the timeline. Add a note from playback or a timestamped transcript when available. |
| Code | Comment on the exact changed line or hunk. Show the code and the relevant check result together. |

There are three review moments. Show the smallest meaningful **proposal** as soon as there is a decision the person can judge. For a visual change, pause the dependent part of the build if the decision would materially change it, while independent work continues. Show the **working draft** as soon as it can be tried, and accept feedback while other work is underway. Show a **checked result** with the change and the evidence that answers the feedback. A small fix can start at the working draft.

Keep comments tied to the submitted version. When the draft changes, carry forward an anchor only where the location still resolves. Show an unresolved location so the person can place it again. A comment sent from a draft should reach the current assignment with the source version and concrete request. Show whether it is open, addressed, or checked. Use observed checks for measurable behavior and an explicit user decision for taste. Keep the last working version available throughout.

The first UI slice uses the existing preview, document selection, pins, artifact decisions and batch comments. Make the draft and its inline notes easy to find beside the conversation. Extend the same review model to time ranges and editable suggestions in later slices. [Existing artifact stage](../ui/src/outputs.ts#L46) · [Comment contract](API-CONTRACT.md#11-phase-2-interactive-review-pin-comments-live-preview--local-media)

| Decision | Proposed default | How the person can intervene |
| --- | --- | --- |
| One outcome | Store the goal, current criteria, dependencies and accepted decisions on one project task. | Edit the goal in the thread, chat or voice. |
| Role choices | Offer **Plan**, **Build**, and **Check**. Keep all three on Automatic for a new project. | Pin a provider for one role or one run. |
| Quick work | Use a single path for a small change with clear scope. | Choose a more deliberate plan or request a second review. |
| Larger work | The coordinator assigns complementary slices and identifies which must wait for others. | Open the plan, adjust a decision or reassign a slice. |
| Parallel work | Parallelize compatible slices with equal access to shared requirements. Observe project and machine budgets. | Set a concurrency preference or pause work. |
| State ownership | The Rust engine owns scheduling, status, cancellation and persisted event order. Models propose plans and report results. | Inspect the timeline from the project. |
| Agent questions | Route a question to the worker who can answer it. Escalate when the person needs to decide. | Reply in the same thread or address a specific worker. |
| Handoff contents | Pass the task goal, latest decisions, relevant evidence, worktree version and next action. | Inspect and narrow what the next provider receives. |
| Mid-run feedback | Update affected assignments. Queue the instruction for an adapter that cannot accept live steering. | See whether the instruction was applied or is queued. |
| Provider failure | Show whether a retry or switch is possible. Record the failed attempt and preserve work. | Retry or select another eligible connection. |
| Stop and pause | Stop at the task or worker level. Preserve completed work and checkpoint evidence. | Use **Pause**, **Stop**, or **Resume** on the affected item. |
| Recover after restart | Reconcile persisted assignments with known processes and saved changes before resuming. | Review interrupted tasks and choose what to resume. |

## Permissions and access

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| First-run preset | Allow scoped project work with a clear approval path for consequential actions. | Project permissions or a one-run adjustment. |
| Allowed work | Bound writes to the assigned workspace and tools to the current role where the runtime can enforce it. | Project permissions and the worktree inspector. |
| Provider limits | Offer capabilities that the adapter can enforce. Make an unsupported permission boundary visible before the job starts. | **Connections** and project permissions. |
| Outside files | Ask before obtaining access outside the workspace. | Give one-time or project-scoped permission. |
| Network and browser | Start with the local preview. Ask for a new network destination or external browser action according to policy. | **Browser** and project permissions. |
| Hooks and connectors | List connected tools and project hooks separately. Describe the action and scope when a new grant is needed. | **Connections** and **Automations**. |
| Permission request | Show what will happen, which project asked, and what approving enables. | Approve once, allow for this scope, or decline. |
| Sensitive paths | Respect ignore rules and secret exclusions when selecting files and context. | Inspect exclusions in project permissions. |
| External changes | Require the relevant approval before publishing, pushing, or changing an external service. | The review or action card. |
| Revocation | Block new requests under a revoked grant and stop dependent actions when the runtime supports it. | Revoke from **Permissions**, mobile, or the active job. |

## Source control, preview, and evidence

| Decision | Proposed default | How the person can intervene |
| --- | --- | --- |
| Working copy | Preserve the original working folder for coordinated work. Use a distinct worktree per editing slice. | Choose the existing folder for an eligible task. |
| Shared folders | Give an overlapping edit to one worker at a time or ask the coordinator to reconcile it. | Inspect and adjust worktree assignments. |
| Setup and caches | Reuse the project recipe and share only explicitly chosen safe caches. | **Project setup**. |
| Before changes | Record a baseline and enough state to show what the job changed. | Browse versions or create a checkpoint. |
| Candidate integration | Bring compatible worker contributions into one candidate for the task. Expose conflicting changes at the affected files. | Review a resolution or choose a different approach. |
| Browser feedback | Attach the route, viewport and selected element where possible. Propose a check the team can repeat. | Edit the feedback or confirm the criterion. |
| Check execution | Run the project’s required checks against the actual integrated candidate. Record command, result and relevant output. | Open evidence, rerun a check, or update the project recipe. |
| Review labels | Report agent feedback, test results, skipped checks and blockers accurately. | Inspect the checks that informed the status. |
| Readiness | A missing or failed required check keeps the candidate from appearing ready. | Address the issue or approve an explicit policy exception if allowed. |
| Evidence freshness | Invalidate affected evidence when the candidate or its acceptance criteria change. Start by rechecking the full required set. | Open the current candidate’s evidence. |
| Keep a version | Bind the decision to the exact candidate presented. Show a recovery point for reversible local changes. | **Keep this version**, **Ask for another**, or **Go back**. |
| Git and shipping | Make commit, push, and open pull request separate, clear actions. | Use the project’s Git controls or approved project rules. |

## Voice and phone

Keep the current Live Voice session, provider setup, and explicit activation. Extend that session so it can check progress across projects and send a structured action to the focused or explicitly named thread. A request such as “show me the checkout review” should change the same Review surface as a click. A status question should read from the engine without changing the focused project. When more than one target matches, ask the smallest question needed before directing work. The plain-language voice interaction, chat, and buttons use the same project actions and permissions.

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| Microphone | Start one dictated turn from the composer. Show listening, working, and speaking states. | Use the mic or open the voice options. |
| Read-back preference | With **Read replies to spoken messages** enabled, play the reply once. Typed messages default to silent. | Voice control or **Settings → Voice**. |
| Manual playback | Offer a speaker action on eligible assistant replies. | Play, stop or replay on the reply. |
| Interruption | Mute or interrupt playback independently of the coding task. | Tap the mic, stop speaking, or mute. |
| Local speech | Install optional dictation and voice packs as chosen. Recommend Kokoro after release checks and use Piper for the first integration. | Voice setup or the pack manager. |
| Live voice | Connect a supported real-time service with its own usage shown. Use the same task actions as text and dictation. | **Live voice** and voice settings. |
| Live voice dock | Allow the dock to be moved clear of the preview and collapsed into a compact control. Remember the position on the device and keep controls reachable when the viewport changes. | Move or collapse the dock, then expand it when needed. |
| App surfaces | Desktop and browser share the existing engine. Build a dedicated phone companion that pairs with a user-selected host. | Companion pairing, device list and revocation. |
| Phone review | Show decisions, concise progress, the relevant preview and what was checked. | Approve or steer from the same project state. |
| Duplicate replies | Tie playback to the submitted turn and device. Reconnection restores the text and control to play it. | Play an earlier reply from its message. |
| Accessibility | Keep visible keyboard focus, accessible labels, readable contrast, reduced motion and plain-text status alongside audio. | Device accessibility and appearance preferences. |

## Memory, automation, and diagnostics

| Decision | Proposed default | Where to change it |
| --- | --- | --- |
| Shared decisions | Keep durable project choices in editable project memory and link them from subsequent work. | **Project memory**. |
| Context limits | Summarize when approaching the configured context window. Preserve decisions, work references and open questions. | Context settings and thread action. |
| Project rules | Load the applicable explicit project rules before assigning agents. Show their scope. | Project settings and rules editor. |
| Schedules | Surface future tasks with their project, expected permissions and model choice. | Schedules and project activity. |
| Retries | Use bounded retries on transient failures and identify which attempt produced the result. | Job activity and **Retry**. |
| Diagnostics | Support a concise project health check and expanded adapter, voice and browser details. | **Diagnostics** and the command palette. |
| Export | Export a shareable brief and evidence with reviewed contents. | **Export** on the project or result. |
| Retention | Group cleanup for old local logs, downloads and worktrees. Identify active work and user-kept versions before offering removal. | Storage settings with a clear preview of what would be removed. |

## Build order and acceptance

**First, prove focus and continuity.** Open seven projects and start work in more than one. An approval in another project appears once in the attention view. It does not move keyboard focus. Opening it takes the person to the exact project and task. Return to the original project with its draft and place intact.

**Second, prove cooperation.** Use two connected agents on complementary slices. A browser finding reaches the implementing agent before the work finishes. The result is reviewed as one candidate. A failed required check blocks the ready state, and a later edit invalidates the previous approval.

**Third, prove a two-way creative loop.** Start with one account and a real project. Reach a working preview, request a change on that preview, receive one spoken reply with the preference enabled, and choose which version to keep. Repeat with voice disabled, a metered provider, and a disconnected companion.

**Then prove an unattended run on an owned host.** Connect one test Mac or VPS over SSH. Start a long task, give two providers complementary assignments, and use an inherited connector from its native CLI. Disconnect the client, reconnect, and verify the worktree, check results, and pending approval all belong to the original job. Check that a laptop sleep inhibitor reports real OS state and releases at completion.

**Prove routing decisions.** Test a near-limit builder, two models sharing a quota group, stale telemetry, an exhausted weekly window, a pinned model, and a metered fallback that is disabled or has reached its budget. Confirm the next provider receives the correct checkpoint and that the project can explain every reassignment.

**Prove planning and early design feedback.** Let a coordinator suggest a plan containing one impossible assignment and confirm the engine rejects or repairs it before work starts. Run an ordinary request through Auto without a separate planning call. Then ask for an animated view, show the design artifact before the full build, revise a motion choice from the preview, and confirm the correct worker gets the decision.

**Prove the review loop.** Open an actual draft in the right-hand review view. Leave a comment on a specific element or passage, send it to the project thread, and show which version it refers to. Demonstrate that a later version does not inherit the earlier approval automatically. Verify an observed outcome and leave subjective acceptance to the person reviewing it.

Evaluate both flow and output. Measure time to first working preview, time to a kept revision, interruptions requiring a person, and time to resolve an approval. Check that the approved revision matches the test evidence. Use clean-room onboarding with someone who has never used Git and a separate multi-project session with an experienced developer. Hand the working slice, known gaps, and reproducible checks to Antigravity for refinement.
