# VectoCode Desktop · Verification and independent review

12 December 2026 · Isolated workbench, local fixtures

**Use “Independent review” for the optional extra model call in VectoSpark, VectoDirector and VectoFleet.** Keep it off by default. Show “Ask for a second opinion” as the button and “Reviewed by [provider] · [model]” only after receiving a real answer. The check list stays visible in every mode.

## What the labels mean

| Label | Where it belongs | What it promises |
| --- | --- | --- |
| Checks | Every candidate | The workbench found or tried the listed build, lint, test, UI and UX checks. Each has its own outcome. |
| Independent review | Optional setting on each mode | A fresh review session, bound to this version of the changes. Display both model names. The same model in a fresh session can still share the original model’s blind spots. |
| Ask for a second opinion | Confirmation button | One additional inference request using the shown provider. It can consume quota. |
| Review received | Result | The reviewer returned observations. Findings still require judgment. |
| Approve | A separate user decision | Permission for the exact action the user is reviewing. |

Avoid “Verified” for an AI opinion. A successful build, a reviewer’s assessment and a person’s approval answer different questions.

## What is working in the isolated build

- The engine records the checkout before work and fingerprints it again afterward. It ties reports to a run, working copy and optional worker. A changed branch, staged edit, untracked change or unavailable checkout makes earlier evidence stale or unavailable. Review a fresh candidate before acting.
- A separate Git check reports basic patch problems. Every report also lists **lint, build, tests, UI and UX**. An unchanged working copy shows why checks were inapplicable. A missing automated recipe is blocked. A suggested script is pending until someone confirms it.
- The current recipe finder understands common npm scripts at the root or in `ui/`, plus Cargo build, Clippy and test commands. It shows the exact command. Only a recognized command on the same version can run. Plan-only and explicit permission denials still apply. A script can execute arbitrary project code, even with offline package-manager flags. Approve only trusted commands.
- A completed command records its observed exit result. Automated UX success still leaves the human assessment pending. Record the journey you tried, the outcome and any recovery problems.
- Review requests stay pending until an explicit provider choice and confirmation. They use an empty working directory, no previous chat session, no project environment or granted connectors, and a bounded masked excerpt from the tracked diff. Eligible local models and supported restricted CLI sessions may be used. An unavailable reviewer does not trigger a different provider. Fleet checks its approved reviewer and remaining call budget before dispatch.
- A review can be reported, failed or explicitly waived when optional. A waiver records the omission. No review response grants an approval or changes a failed check.

## Recommended default for a release

For a changed screen, require the relevant build, lint and tests, then exercise a desktop and narrow viewport, keyboard access, focus return, loading, rejection and retry. Ask someone to verify that the user can understand and recover from a failure. For a backend change, test both the contract and the visible behavior of the affected client. If no interface can be affected, document that reason. A missing test or an untrusted script remains visible.

The next step is a reviewed, versioned check profile per project. It should allow safe repeat execution only while the command, manifest, working copy and permissions still match. Compare against the unchanged base before labeling a failure pre-existing. Keep a human UX assessment separate. A release policy may require an independent reviewer distinct from all authors, with a different model or provider where capacity allows. Enforce that policy before shipping, without permitting a personal waiver.

## Current limits

The current finder chooses one available recipe per category. A single command might cover only one package in a mixed project. There is no automatic trust grant for a newly discovered script, no universal release gate, and no automatic distinction between a newly introduced failure and an older one. The review excerpt is capped at 12,000 characters and excludes protected and untracked files. An opinion on that excerpt cannot certify the entire repository. A live external provider, paid subscription and microphone were outside the fixture checks.

## Repeatable evidence

- `verification::tests::all_modes_preserve_distinct_reports_and_change_detection` checks unchanged, edited and stale versions across the mode reports.
- `verification::tests::verification_requires_current_checkout_exact_scope_permissions_and_explicit_consent` checks targeting and consent.
- `verification::tests::signed_off_checks_record_observed_exits_and_distinguish_manual_ux` checks real local command outcomes and the separate UX step.
- `verification::tests::independent_review_is_separate_pinned_masked_and_never_approval` checks a synthetic reviewer and the absence of implicit approval.
- `voice::workspace::tests::workspace_modes_review_before_dispatch_and_keep_the_home_and_destination_settings` checks a spoken request for review without changing the conversation’s saved mode.

This is a workbench checkpoint. The examples above describe local test coverage and proposed release criteria. They do not represent a published desktop release.
