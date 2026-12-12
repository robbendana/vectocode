# Research behind the review

Reviewed for VectoCode in December 2026. The skill is an original review procedure. Third-party tools and their code are separate. A design heuristic can flag a common problem. It cannot identify authorship, certify accessibility or replace observation.

## Design sources

- [Impeccable](https://github.com/pbakaus/impeccable) and the [design anti-pattern catalog](https://impeccable.style/slop/) inform the structural review. Look for a colored side strip on a rounded box, repetitive nested cards, indiscriminate rounding, weak contrast and tiny text. Preserve useful distinctions. CLI 4.13.11 was used during development. No installer hook is required.
- [Deque on nested interaction](https://dequeuniversity.com/rules/axe-devtools/4.5/nested-interactive) explains the keyboard and assistive technology risk when a control contains another focusable control. This is separate from the appearance of an extra frame.
- [WCAG 2.2](https://www.w3.org/TR/WCAG22/) provides the accessibility baseline, including contrast, focus, names, keyboard access and target spacing. The working sizes in the design rules include product preferences.
- [Fluent 2 buttons](https://fluent2.microsoft.design/components/web/react/core/button/usage) informs primary emphasis and subtle repeated actions. [Apple sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars) informs a shallow predictable navigation tree.
- [Vercel Web Interface Guidelines](https://github.com/vercel-labs/web-interface-guidelines/blob/main/command.md) supplies checks for keyboard behavior, disabled states and content overflow. [Interface Design](https://github.com/Dammyjay93/interface-design) informs consistency and restrained depth. [Anthropic frontend design](https://github.com/anthropics/skills/tree/main/skills/frontend-design) informs deliberate composition. [Taste Skill](https://github.com/Leonxlnx/taste-skill) and [Hallmark](https://github.com/Nutlope/hallmark) were considered as broader alternatives. Prefer an explicit workbench identity over selecting an unrelated visual theme.

## Interaction sources

- [Claude Code desktop](https://code.claude.com/docs/en/desktop) and [desktop design](https://claude.com/blog/claude-code-desktop-redesign) inform grouped sessions, inline comments and adjacent tools.
- [Antigravity artifacts](https://antigravity.google/docs/artifacts/), [review](https://antigravity.google/docs/review-changes/), [browser](https://antigravity.google/docs/browser/) and [walkthroughs](https://antigravity.google/docs/walkthrough/) inform linking feedback to a specific result and providing inspectable evidence.
- [Codex worktrees](https://developers.openai.com/codex/app/worktrees) and [product updates](https://developers.openai.com/codex/changelog) inform isolation and review scope.
- [Lazyweb](https://github.com/LazywebHQ/lazyweb-skill) is an optional reference catalog. A public listing is insufficient evidence of interaction quality. No account or MCP connection is required to use this review.

Keep private screenshot references outside the repository. Check for revised documentation before making capability claims. Verify the actual VectoCode build and provider adapter independently.
