# VectoFleet implementation and remaining decisions

**12 December 2026 · Isolated desktop workbench**

## What the user approves

**Review team** proposes assignments using the goal and familiar project folders. Inspect the proposed owners and checks in **Customize**. The proposal is a local rules-based starting point. Read the proposed scope, edit each task and acceptance check, and remove unnecessary roles. Repeated roles need separate owner names, IDs and disjoint paths. A dependency controls start order. Each worker starts from the approved Git commit, so a dependent worker does not automatically see an earlier worker’s uncommitted files.

| Selection | What happens at launch |
| --- | --- |
| Automatic | The engine checks the ordered allowed list, or the installed catalog with local models first. It records the first eligible provider and exact model, the reason, approved tools and cost category. A later change blocks dispatch. |
| Pinned | The requested provider and exact model must qualify. An unavailable pin stays visible. Recheck or deliberately change it. |
| Local only | Only a reachable loopback runtime that uniquely advertises the model can qualify. Local chat endpoints receive text and cannot inspect or modify a working copy themselves. Use them for analysis of information in the approved task. |
| Legacy Team | Older manual team requests still use the chosen provider’s default model. These records remain separate from approved Fleet assignments. |

Local models are limited to supported runtimes discovered on this computer. A connected subscription requires current room in both usage windows. Fleet checks project policy, explicit write allowances, required tools, an estimated context fit and competing work. Read-only assignments disable external connectors. Eligibility checks cannot establish a provider’s future availability, internal billing choices or quality on a specific task. Fleet has no automatic paid API fallback.

## Recheck, start and stop

1. Recheck the source project, chat, working copy, revision, owners, scopes, model decisions, permissions and review choice. Each ready preview replaces the previous one in that chat. Its single-use approval expires after two minutes. A restart discards pending approvals.
2. Start binds the reviewed copy on the local engine. A queued worker rechecks the source and its own clean worktree, exact model, provider allowance, local endpoint and grants. A changed input requires another review. Unavailable workers do not silently move to a different provider.
3. A proposal supports 1–64 assignments and 1–64 simultaneous slots, subject to available capacity and policy. See [team controls](../WORK-MODES.md#vectofleet). Time and provider-call limits are optional. When set, the call budget includes review attempts even if the provider fails. A CLI may issue several internal requests. A time limit requests cancellation and closes admission. Stopping the remote process can take longer.
4. Stop one assignment to stop it and its unfinished dependents. Independent workers can finish. The summary reports completed, stopped and failed or blocked counts. A selective stop with no failures has canceled status. Stop all signals the team and prevents queued launches. Inspect saved worker copies before retrying.

The source and its existing edits stay in place. Work begins from the committed revision. After successful workers finish, the engine inspects staged, working and ordinary untracked paths and transfers only approved changes into a separate combined copy. It checks that copy against the accepted file set and contents. A blocked, stopped or changed result withholds integration. A path check at integration cannot prevent an external tool from writing outside its assigned area. Use trusted tools and the appropriate operating-system protections.

The individual and combined verification reports remain distinct. A completed assignment does not certify every check passed. Independent review requires a different eligible model and a separate action on the combined candidate. It receives a bounded code excerpt under read-only permissions. Publishing, merging and accepting the result remain separate decisions.

## Director and Path

A reviewed Path turn uses a read-only planner and holds execution for up to ten minutes. Approval is single use. New instructions during review stay queued. A changed checkout, model, policy or grant blocks execution. Cancel and request a new plan to change the proposal. Legacy VectoFlow requests that omit the explicit approval option retain their original two-phase behavior. Adaptive Director and Spark remain separate routes.

See [VectoDirector](../WORK-MODES.md#vectodirector) for approved read-only helpers. The lead decides which specialist to consult after each answer and keeps edit authority. Test this with `tests/director-engine.py`. A separately confirmed independent review remains distinct.

## What still needs a decision

- **Pause, resume, redirect, retry, handoff replay and combined-result comparison** remain prototype-only Fleet controls. I recommend implementing pause between assignments first. A running CLI would finish or be stopped explicitly. A resumed or redirected assignment would need a fresh scope, model and budget check.
- **Cross-project Fleet** remains open. Today each team belongs to one project and chat. I recommend separate reviewed teams and isolated candidates per project, followed by a combined verification receipt that lists any missing result. A voice batch does not provide that guarantee.

## Evidence and limits

The offline fixtures use disposable Git repositories and local test adapters. `tests/fleet-engine.py` exercises exact pins, automatic roles, scope changes, approval replay, isolated integration, worker stops, queued model and grant changes, and Path review. The Rust `fleet::` tests cover local endpoint identity, provider prefixes, path rules, role selection and concurrent review-budget reservation. Live accounts, provider billing, model quality and execution on Windows were outside these checks.
