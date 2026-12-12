# VectoCode product vision and implementation plan

See the [harness design](HARNESS-DESIGN.md) for proposed defaults, controls, workflow decisions, and acceptance checks.

## Product decisions

- Reduce cognitive overload while increasing the pace of work. One person should be able to stay focused on one project while several projects continue in the background.
- Give all connected agents complementary assignments on one shared outcome. VectoCode coordinates their findings and hands off work using the person's own supported sign-ins or keys.
- Make the UI responsive to work and intent. Keep familiar controls in place as chat, voice, and the preview surface actions that are relevant now.
- Keep the interface black, precise, and approachable. The project, running preview, and current conversation should be easy to find. Approvals belong in one cross-project view, and deeper controls should be available when opened.
- Support typing, dictation with automatic spoken replies, and live voice. Offer one-click voice setup and a choice of locally installed voices. Kokoro is the recommended packaged voice, with Piper as the initial implementation path.
- Keep the native desktop and browser workbench on the same local engine. Build a dedicated phone companion that lets a person check progress, steer a project, review previews and respond to approvals from the same task state.
- Run projects on the person’s own computer or a machine they connect over SSH, including a Mac Mini or a VPS. Give the project its own browser and offer computer control where the selected host supports it.
- Add a Long Horizon mode for hard tasks. Use the connected agents as one team, save checkpoints and evidence along the way, and support keep-awake on the execution host where it can be verified.
- Discover models, plugins and connected tools from each supported CLI. Let the team use them through the provider that already owns the connection.
- In Automatic, route roles using capabilities, project preferences, observed five-hour and weekly capacity, and any explicitly enabled API budget. Keep handoffs tied to the same task and checkpoint.
- Make MCP setup accessible from Connections. Support inherited tools, remote and local servers, guided authorization and project-local plugins people can create and test from a request.
- Let a connected coordinator model plan and revise when judgment matters. Have Rust enforce permissions, budgets and task state, and have the interface show what is happening. Keep Orchestrator, Team and Long Horizon available as explicit ways to work, with Auto for everyday use.
- Show design artifacts, interactive previews and proposed motion early enough for the person to shape the work. Put Preview, Artifacts and Context beside the conversation.
- Evolve the current VectoCode engine and workbench. Hand a working slice, decisions, and acceptance checks to Antigravity for focused testing and refinement. VectoFlow is a possible future product name.

## The product

Make the **running creation** the main surface. A person starts with an idea or opens something they already have. They see a version take shape, touch the part they want to change, and say what should happen. VectoCode keeps a working preview available while it prepares the next version in the background. When that version is ready, the person can try it, keep it, compare it with the previous version, or go back to the last kept version.

The experience should feel natural to someone who has never opened a terminal. A developer can use the same project and open the plan, exact changes, worker threads, logs and real terminals whenever they need them.

Underneath, one coordinator owns the project thread, delegates complementary work and brings back one integrated result. VectoCode uses the supported accounts or keys the person has connected. One provider is enough to start. With more connected, workers can pass findings and work to each other or review a teammate’s contribution within the project’s permissions and usage preferences.

The distinctive interaction is **show VectoCode what you want, then keep creating while it works**. A request made on the preview gives the next worker both the person’s words and the relevant part of the app. VectoCode turns feedback into a reproducible check when possible. The coordinator sends it to the affected workers, records which checks need to run again, and returns with the result against the integrated code. If the person asks to see two designs, the same team can build both for them to try. The person can ask what happened or see the proof whenever it matters.

Take the strongest ideas from the market as the starting bar. Orca already has a coordinator, T3 Code already hands off across providers, Antigravity already supports feedback on artifacts, and HAR already binds verification to an exact Git tree. The proposed advantage is the everyday workflow that connects these things. This is a product hypothesis to test against those tools.

## Desktop, browser, and phone

VectoCode already has a Tauri desktop app, a browser interface served by the Rust engine, and a paired browser-based phone companion. The desktop app is the natural place to start and run projects. The browser and companion can connect to the same task state. Evolve the phone experience into a dedicated companion app for live status, short voice or text instructions, and approvals tied to the version being reviewed. Coding and previews run on the computer or connected host that owns the project. [Desktop shell and phone companion](API-CONTRACT.md#13-phase-4-native-desktop-shell--phone-companion)

## The first ten minutes

1. **Start where you are.** “Make me a small website for my ceramics studio.” Choose to start something new or open a folder. VectoCode offers the supported agents already set up on the machine and opens official sign-in if the person needs it. Setup is part of starting the project.
2. **See something you can use.** The first working preview opens. The person can click through it while VectoCode continues. The app reports progress in terms of the work, such as making the booking form usable, and asks a question when the answer would materially change what it builds.
3. **Change it by touching it.** On the phone or desktop, the person selects a button and says, “Let people choose a Saturday class here.” Then they select the gallery and ask for bigger photos. VectoCode keeps the current preview available and routes both requests in the background where they can run independently.
4. **Keep the result you like.** The next candidate is ready to try. The person can keep the booking change, ask for another gallery option, or go back to a prior code version. A developer can open that same result as a diff, test run, or terminal session.

The main interface should carry a small set of decisions at a time. Preserve the person’s place when the preview refreshes. Group permission requests by what the person is trying to accomplish and explain the consequence in plain language. Show an interruption only when the person can act on it. Keep routine setup, provider coordination, and checks behind the project activity view.

## How Claude Code, Codex and Antigravity work together

**VectoCode owns the project task.** Its Rust engine stores the goal, requirements, assignments and their dependencies, worktrees, questions, decisions, and check results in one durable record. The coordinator can use a selected model to propose plans and revisions. The engine owns dispatch, permissions, cancellation, and the record of what actually ran. When work resumes, the engine reads the saved state and reconciles each job before starting another one.

**Give each agent work and a way to talk back.** Launch the provider’s own signed-in CLI for its assignment. Give it the current brief, the files or surfaces it owns, the criterion it should satisfy, and the relevant results from other workers. A worker can report progress, ask another worker a question through the coordinator, return a branch or an artifact, or flag a blocker. The coordinator routes responses back to an active session where the adapter supports steering. For other adapters it queues the update for the next turn. A reply should identify who needs to act and what changed.

**Use all three when they contribute to the outcome.** With a mobile checkout request, Claude Code can turn the user’s brief into a concrete behavior and flag an edge case. Codex can implement the change while Antigravity reproduces the issue in a browser. Antigravity sends its failing steps and capture to the same task. The coordinator sends that discovery to Codex, records the new criterion, and gives Antigravity the revised candidate to check. Claude Code can review the integrated diff against the intent. These roles are examples. Project settings can choose providers based on available capabilities, user preference and usage. A provider limit pauses or reassigns only the affected job under those settings.

**Work separately and review together.** Agents edit separate worktrees. The coordinator integrates the completed work in a dedicated candidate and surfaces overlap or conflicting conclusions. Observed tests and browser results belong to the integrated candidate. A successful run ends with the exact reviewed version, the checks that passed, and the decisions that still need a person.

**Use the same coordination from voice or text.** A connected live voice model can take a spoken instruction, read the task’s current state, pass the instruction to the coordinator, and speak a concise update. Typed input and local Whisper/Piper speech-to-text and text-to-speech reach the same task engine. The agents keep working when the voice session ends. Each provider keeps its own authentication and usage. VectoCode shares the project context needed for the assignment with the providers enabled for that project.

**What to add first.** VectoHive already launches parallel workers in separate worktrees and writes to a shared board. Today it starts a predefined worker list and collects results after the runs. Make the board actionable by persisting assignments and dependencies and introducing scoped messages for questions, findings and handoffs. Prove the change with three real signed-in providers and one run where a browser finding causes a coding agent to revise its work before the integrated candidate is checked. [VectoHive worker launch](../crates/vectocode-core/src/orchestrator.rs#L1845) · [Worker completion](../crates/vectocode-core/src/orchestrator.rs#L2039) · [Voice dispatch](../crates/vectocode-server/src/lib.rs#L560)

## Connect providers and choose who does what

**Connections** is where a person sets up a provider once. Offer **Use existing sign-in** for native tools, **Use API key** for hosted model services, and **Connect local model** for a local runtime. For the first hosted connections, offer provider presets for **Alibaba Cloud Model Studio** with its Qwen model choices, **DeepSeek**, and **MiniMax**. Save the key in VectoCode’s existing vault. The model picker shows the models available to that connection, what they can do in VectoCode, and how usage is billed. [Alibaba Cloud Model Studio API](https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope) · [DeepSeek API](https://api-docs.deepseek.com/) · [MiniMax API](https://platform.minimax.io/docs/api-reference/api-overview)

An API model can contribute beside agents running through their own CLIs. VectoCode supplies any file, terminal, or browser tools the API model is allowed to use for that assignment. A model connected for text responses can still plan or review a supplied diff. Offer it for implementation or browser checks only when its adapter supports the needed tools and the project grants access. Today the OpenAI-compatible execution path is for loopback servers. Build hosted presets as separate adapters with their own credential and endpoint handling. [Current local adapter](../crates/vectocode-core/src/adapters.rs#L1008)

**Team · Automatic** is a single control next to the composer. Open it to see three choices, **Plan**, **Build**, and **Check**. Each can stay automatic or be assigned to a specific connected agent or model. A project might use Qwen to plan, Codex to edit, and Antigravity to test the preview. DeepSeek can review the diff if the project wants a second opinion. Save the choices for this project, with a one-run override in chat or voice. The initial defaults can use one connected provider. More connections expand the choices available to the coordinator.

In Automatic, the project’s saved permissions and usage preferences decide which connections are eligible. Show when a task will use a metered API before enabling automatic metered use for that project. A role assignment should explain what context goes with it, such as the full workspace, a limited diff, or the browser capture, so the person can set project rules for what gets sent to each provider.

## Let the app respond to the conversation

The preview, composer and project thread read the same task state. The app keeps familiar controls in the same place. Relevant actions appear next to the preview, result, or approval that they act on. If the person asks to open a view, open it. For background updates, show the new action without moving focus or replacing the working preview.

| What the person does | What appears in VectoCode |
| --- | --- |
| Selects the booking button in the preview | A removable **Booking button** selection appears in the composer. The person can type or speak with that element as context. |
| Says “Show me two layouts for this” | The same team prepares both design options. **Compare** becomes available when both previews are confirmed working. |
| Says “Let DeepSeek review the diff and keep Codex building” | The task shows the review assignment and what DeepSeek will receive. The active build continues. |
| Asks “Why is the booking change waiting?” | The answer includes the blocker and an action if there’s something to resolve, such as choosing a provider when the current one hits its limit. |
| Opens the checked candidate | **Keep this version**, **Ask for another**, and **Go back** appear where the person is already reviewing. Developers can expand the same result to see the diff and check evidence. |

The Rust engine publishes changes such as preview ready, assignment updated, check failed, or approval needed. The interface maps each state to supported actions and the task engine enforces the same permissions regardless of which surface requested it. Live voice, local dictation, chat, and interface buttons all reach those actions. This gives the workspace a way to react to the conversation while keeping its behavior predictable.

## Talk and hear the reply

The composer microphone should work as a two-way conversation. With **Read replies to spoken messages** enabled, tap the microphone, speak, and finish the turn. VectoCode shows the transcript, runs the request through the selected coding team, and automatically plays the reply when it is ready. Automatic playback applies whether the person reviews and sends the transcript or chooses to send after a pause. Typed messages default to silent. Each reply still has a play or replay control.

| How the person wants to talk | What happens |
| --- | --- |
| **Tap the mic** | Dictate one turn. Choose local Whisper for speech-to-text. A local text-to-speech voice reads the reply automatically when the preference is on. |
| **Use live voice** | Talk and interrupt in real time through a connected live voice service. It steers the same project thread and checks the same permission state. |

Keep one obvious microphone and a clear **Listening**, **Working**, or **Speaking** state. Pressing the microphone while a reply is playing stops playback and starts the next turn. Muting the voice leaves the coding task running. Speak the answer that belongs to the submitted turn, once. A connection retry or reopening a thread should preserve the text and leave playback under the user’s control. If speech playback is unavailable, keep the reply visible and offer replay when sound is ready.

Build the first chat read-back loop with the existing **Piper** integration. Make **Kokoro** the recommended voice for the packaged product on platforms and languages that pass its release checks. **KittenTTS** is the candidate for a small download. Keep **Piper** available for existing installations and as a fallback where a tested voice is available. Treat **Coqui** as an advanced option after testing the installation and reviewing the selected model’s license. Local speech handles recording and playback on the device. The chosen coding provider still handles the submitted request. [Kokoro voice catalog](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md) · [KittenTTS](https://github.com/KittenML/KittenTTS) · [Piper GPLv3](https://github.com/OHF-Voice/piper1-gpl/blob/main/COPYING) · [Coqui TTS](https://github.com/idiap/coqui-ai-TTS)

VectoCode already has composer dictation, live voice, and a local Piper synthesis path. Connect the normal chat reply to that playback path when the submitted turn came from the mic. A first release should prove that a dictated prompt in an existing project gets one audible response, and that typing, muting, or interrupting behaves the way the person expects. [Composer microphone](../ui/src/composer.ts#L608) · [Dictation](../ui/src/mic.ts#L50) · [Local Piper synthesis](../crates/vectocode-core/src/voice.rs#L2882)

### Package voice as part of setup

- **Ship the voice setup experience in the desktop app.** On the first use of the microphone or speaker, offer **Set up recommended voice**, **Choose voices**, and **Later**. The recommended flow downloads and installs the selected pack automatically after the person chooses it. A separate local dictation pack supplies speech-to-text when wanted. The same controls belong in Settings for adding, switching, or removing voices later.
- **Make choosing a voice easy.** Show the language, actual download size, and a short sample for each offered voice. Show what is installed and available offline. The person chooses a voice first and can open engine details when they care. Downloads can be canceled or retried. Keep the current voice usable while installing a replacement.
- **Make packs predictable to ship.** Use versioned packages with verified checksums and record executable and model licenses separately. Evaluate a native runtime such as sherpa-onnx so packaged users can set up voices without managing Python. Pin and test the exact files and language list for each release. Kokoro’s upstream catalog includes Spanish and English. The listed sherpa-onnx multilingual packs emphasize Chinese and English, so verify the selected Spanish configuration on the release build and use a tested alternative where needed. [sherpa-onnx runtime](https://github.com/k2-fsa/sherpa-onnx) · [Packaged Kokoro variants](https://k2-fsa.github.io/sherpa/onnx/tts/pretrained_models/kokoro.html)
- **Accept the feature on clean machines.** On supported Windows, macOS, and Linux builds, test a fresh install, the first audio reply, the English and Spanish voice choices, offline replay after the pack has downloaded, a failed or canceled download, and switching back to a previously installed voice. Measure time to first audio on a modest CPU and confirm speech stops promptly when the person taps the microphone again.

## Competitive landscape

This is a documentation and public-source review of the named products and representative alternatives. The capabilities reflect what the projects document. Comparative performance and task quality still need hands-on measurement.

### Direct workbenches and persistent terminals

| Product | How agents run | What VectoCode should adopt |
| --- | --- | --- |
| **T3 Code** | Local or self-hosted server for existing agent accounts. Built-in and custom ACP agents run on the host. Phone and web clients connect to that host. | Fast unified threads, model or provider handoff, clear permission modes, discoverable providers, and phone approvals. T3 also documents shared browser tabs and annotations, so this is already part of the competitive bar. [Source](https://github.com/pingdotgg/t3code) · [Provider integration](https://github.com/pingdotgg/t3code/blob/main/docs/user/providers-acp.md) · [Remote browser](https://github.com/pingdotgg/t3code/blob/main/docs/user/remote-access.md) |
| **Orca** | Existing tools and subscriptions on local or remote machines. Native chat and raw terminal are both available, with isolated worktrees. | Make the coordinator thread a first-class surface. Let it break down the task, delegate and wait on workers, summarize blockers, and open the underlying terminal when the developer wants to intervene. Orca also sets a bar for sending exact diff feedback to an agent. [Source](https://github.com/stablyai/orca) · [Orchestration](https://orca.dev/docs/cli/orchestration) |
| **Rex** | Terminal sessions live on a Rex server, local or remote. Programs run in those sessions with their own authentication. | Treat terminal lifetime and UI lifetime separately. Preserve output and attach from another client. Distinguish live reattach from relaunch after the host restarts. [Rex docs](https://www.superlogical.com/rex/docs/) · [Session restore](https://www.superlogical.com/rex/docs/features/session-restore) |
| **Herdr, cmux, Agent Deck** | Herdr hosts real terminal processes, cmux exposes terminal and browser panes, and Agent Deck runs existing agents through tmux. | Make status observable and terminal takeover quick. Agent Deck already documents planning, building, reviewing, and handing off across different CLIs. Herdr documents reconnecting to local and SSH hosts. [Herdr](https://github.com/herdrdev/herdr) · [cmux](https://github.com/manaflow-ai/cmux) · [Agent Deck](https://github.com/asheshgoplani/agent-deck) |
| **OpenHands Agent Canvas** | Self-hosted local, remote, container or cloud agent backends, with external ACP agents. | Make the Rust engine usable without a desktop window. Use the same project context for a manual task and an approved recurring run. [Source](https://github.com/OpenHands/OpenHands) |
| **Conductor** | Documents running first-party agents with existing subscriptions or keys, with a cloud offering and worktree-based workspaces. | Give each parallel task its own branch, setup, run commands and review from the start. [Product](https://www.conductor.build/) · [Worktrees](https://www.conductor.build/docs/concepts/git-worktrees) |

### Editors, first-party harnesses, and verification tools

| Product | Competitive strength | What VectoCode should adopt |
| --- | --- | --- |
| **Visual Studio Code** | Multiple execution paths. It integrates the Claude Agent SDK and supports Codex through its extension or Agent Host integration. Provider credentials and Copilot billing are separate choices. Microsoft’s VS Code distribution and the MIT Code - OSS repository have different licensing. | Make provider, account or key route, execution location, and workspace visible. Invest in editor links and handoff to the developer’s existing IDE. [Harness docs](https://code.visualstudio.com/docs/agents/run/agent-harnesses) · [Code - OSS](https://github.com/microsoft/vscode) |
| **JetBrains AI Assistant and Air** | External ACP agents can authenticate with their own provider. Air in IDEs also documents local ACP and CLI execution. | Bring agent work into the existing developer workflow. Send an approval or check result directly to the relevant file and line in the editor. [ACP](https://www.jetbrains.com/help/ai-assistant/acp.html) · [Air in IDEs](https://www.jetbrains.com/help/air/air-in-ides-overview.html) |
| **Zed** | Hosts external ACP agents alongside its own agent and supports existing subscriptions through different paths. | Keep agent additions lightweight and report what each agent can actually do. ACP is already a competitive baseline. [Agent paths](https://zed.dev/docs/ai/agents) · [Subscription routes](https://zed.dev/docs/ai/use-an-existing-subscription) |
| **Claude Code desktop and agent view** | Project context, parallel sessions, worktrees, plans, permission modes, previews, diff review, and an agent view for intervention. Skills and hooks shape how work runs. | Give each project a saved working environment. Borrow the speed of entering a project and seeing which thread needs you, and the depth of project playbooks, approvals, and isolated roles. [Desktop](https://code.claude.com/docs/en/desktop) · [Agent view](https://code.claude.com/docs/en/agent-view) · [Skills](https://code.claude.com/docs/en/skills) |
| **Google Antigravity** | Interactive plans, editable feedback on artifacts, visual diffs, and browser recordings. | Put review at the artifact. Make comments on the plan, code, or preview actionable by the coordinator. [Artifacts](https://antigravity.google/docs/artifacts/) · [Browser](https://antigravity.google/docs/browser/) |
| **Codex** | Independent chats in worktrees and a direct path to review, request revisions, and integrate changes. Scheduled tasks can run in local projects or isolated worktrees. | Keep the ordinary path from task to reviewed change simple. Let the developer move work to an editor and use the same workflow for scheduled work. [Worktrees](https://learn.chatgpt.com/docs/environments/git-worktrees) · [Scheduled tasks](https://learn.chatgpt.com/docs/automations) |
| **OpenCode, Pi, goose, Cline, and Aider** | OpenCode has built-in agent roles. Pi offers a small extensible engine, RPC, and an SDK. Goose offers local execution and MCP. Cline brings plan/act, approvals, and its SDK. Aider uses a codebase map and makes Git operations accessible. | Use role-specific context and portable skills. Expose a stable local API and an agent adapter contract. Show the developer the context, code and Git state that travel with a task. [OpenCode](https://github.com/anomalyco/opencode) · [Pi](https://github.com/earendil-works/pi) · [goose](https://github.com/aaif-goose/goose) · [Cline](https://github.com/cline/cline) · [Aider](https://github.com/Aider-AI/aider) |
| **HAR** | Repo-defined environments and deterministic checks, isolated worktrees, artifacts, and verification tied to the exact Git tree. HAR publishes a reproducible benchmark and supports Factory Commits proofs. | Start with interoperable evidence. Evaluate importing or emitting existing proof formats. Compete on how easily developers can turn feedback into checks, steer parallel work, and compare candidate results. [HAR](https://github.com/os-factory/har) · [Factory Commits](https://github.com/os-factory/factory-commits) |

### Connection choices that matter

A **direct CLI** runs the provider’s actual executable and uses the login already set up on its host. A **terminal session** can run that same binary and gives the human the same terminal experience. **ACP** exposes a structured connection to an external agent and its capabilities. A **direct model API** uses the developer’s key or local endpoint, with the agent loop supplied by the client. A **hosted route** can relay or execute work away from the user’s machine, depending on the product. These choices affect portability, billing, and which controls can actually be enforced. [ACP specification](https://github.com/agentclientprotocol/agent-client-protocol)

Keep VectoCode’s direct signed-in CLI path prominent. Add ACP as a separate compatible path and show which executable or host serves a thread. Keep authentication in the provider’s store, make direct API use a distinct opt-in, and make provider-to-provider disclosure a project choice. Treat status, tool events, approval support and resumption as capabilities an adapter can demonstrate.

## What the engine must do behind that experience

1. **Open a project and set the outcome.** The developer asks to fix a mobile checkout issue. The coordinator proposes the result to prove, creates two worktrees, and gives the checkout UI and retry logic to separate workers. The project already knows its launch and test commands.
2. **Steer through the app.** In the preview, the developer marks the form that loses the address after pressing Back and retrying. VectoCode captures the route and viewport, proposes an acceptance check, and asks the developer to confirm the expected behavior. The coordinator updates the impacted worker and waits on the dependency it actually needs.
3. **Keep the work portable.** A provider reaches its usage limit. The developer chooses another signed-in agent. The new agent receives the current branch, goal, relevant context, decisions and remaining criteria. The original terminal remains available where the provider supports live attach. The project timeline records each transition.
4. **Show the difference.** The check fails on the original code and passes on a candidate. Review shows the before-and-after preview, changed lines, and test output beside the acceptance criterion.
5. **Approve what was checked.** Run the required checks on the integrated candidate. The phone shows what changed and what remains open. Editing that candidate or changing its requirements marks the affected evidence as stale, and approval must refer to the reviewed version.

## Build it from VectoCode’s code

| Existing foundation | Proposed extension |
| --- | --- |
| **Rust run engine and SQLite** | Give the project thread a durable task record with criteria, assignments, run events and evidence. Persist execution state as work happens. Start with additive schema changes and explicit interrupted states. Keep provider session identity separate from VectoCode’s task identity. [Run record](../crates/vectocode-core/src/orchestrator.rs#L506) |
| **Native adapters and terminal** | Keep the real provider binaries. Add a capability contract for named provider instances, permissions, streaming, cancellation and retry. Prove one ACP integration alongside the native path. Add stable terminal reattachment with explicit live and restored states. [Adapter engine](../crates/vectocode-core/src/adapters.rs#L1340) |
| **VectoFlow, Orchestrator and VectoHive** | Let the planner and parallel workers share one project thread, with explicit dependencies, assignments, folder scopes and return of work. Have each worker advance the same integrated result. [Orchestrator plan](../crates/vectocode-core/src/orchestrator.rs#L731) · [Worktree creation](../crates/vectocode-core/src/git.rs#L279) |
| **Preview pins, diffs and approvals** | Promote a selected comment to a criterion with deliberate user confirmation. A check runner records actual command, exit result and artifacts against the candidate Git tree and the criterion revision. Keep agent findings distinct from observed results in the UI. [Artifact decisions](../crates/vectocode-core/src/review.rs#L632) |
| **Voice and the phone companion** | Answer “what needs me?” with a specific criterion, worker or review. A phone approval refers to the candidate version and evidence the person actually reviewed. Keep desktop, browser and phone on the same task. [Voice and companion API](../docs/API-CONTRACT.md#L1145) |

One flaw deserves priority under this design. The current Orchestrator and VectoHive emit independent-verification summaries without launching the named reviewer. The engine should publish actual check results and report missing or blocked evidence accurately. A human can still make an explicit decision. [Orchestrator review](../crates/vectocode-core/src/orchestrator.rs#L1219) · [VectoHive review](../crates/vectocode-core/src/orchestrator.rs#L2069)

## Delivery order

1. **Prove the creation loop on one project.** Start with an idea and reach a real running preview. Keep that preview usable while a request made on it runs in two isolated worktrees and comes back as one candidate with a repeatable check. Let the person keep the candidate or return to the previous version. A failed or skipped required check must keep the change out of **Ready to Ship**.
2. **Make the coordinator durable.** Persist dependencies, worktree ownership and handoffs. Restore the visible state after a restart. Prove that a second provider can continue the same task with current context and without duplicating work. Verify that a provider failure leaves a clear next action.
3. **Make it a project home.** Bring in project setup, live worker controls, capability-aware approvals, editor links, and phone review. Expand provider compatibility, publish adapter checks, and extend evidence to browser, command and CI results.
4. **Earn the broader claim.** Publish a reproducible comparison using identical repos, tasks, starting commits, providers and permission settings where available. Measure time to review, human interventions, successful handoffs, and whether evidence matches the code approved. Also record false “ready” outcomes and recovery after a forced disconnect. Compare against T3 Code and Orca for the whole task, HAR for validation, and Rex or Herdr for terminal continuity.

Run the first-session demo with a developer and with someone who has never used Git. Observe whether they reach the first preview unaided, understand which choice is theirs, can make a second change while work is underway, and can return to the version they liked. Measure time to first working preview and first kept revision, setup steps, interruptions, and recovery. For the engineering comparison, use a cross-layer change, a browser regression found during review, and an interrupted run that changes providers.

### Hand off a working build to Antigravity

Package the strategy, UX decisions, changed files, known gaps, and the steps to run the working slice. Include the evidence from an end-to-end creation task and from voice setup. The handoff starts when the project can reach a working preview, route a change through the team, and play one dictated reply back. Give Antigravity focused work to reproduce installation and voice issues, check the visual flow on desktop and phone, test supported platforms and locales, and fix what it can reproduce. Success is an updated build and check results against the same behavior.

## Who is likely to want it

Start with people who already build with a coding assistant and lose time switching between chat, preview, and Git to get the result they want. Let them test VectoCode with one account and a real task of their own. Then test the same experience with people who describe what they want in plain language and need more guidance to get a first preview. A strong demand signal is people bringing their next real project back on their own. Positive reactions to a demo and interest in connecting several models establish curiosity. Repeat use tests whether the creation workflow earns its place.

## Research notes

Primary product documentation and public source were used where available. The proposed competitive benchmark and user validation are pending.
