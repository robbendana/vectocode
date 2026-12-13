# VectoCode

Open-source, local-first, harness-agnostic coding workbench (MIT). Runs locally on any user's machine with zero required cloud hosting or Docker, plugging into the user's own signed-in CLI subscriptions, API keys, or local models.

Continuing the desktop preview in Antigravity or another editor? Begin with [the current checkout, first session and source map](docs/WORKBENCH-HANDOFF.md#start-in-antigravity) and [the commit history](.agents/skills/vectocode-desktop/references/history.md#change-sequence). The [master specification](docs/MASTER-SPEC.md) includes longer-term proposals. Use the [work modes guide](docs/WORK-MODES.md) and [dated checks](docs/DESKTOP-VERIFICATION.md) for behavior on this branch.

For VectoCode desktop work, load the repository-only [VectoCode desktop skill](.agents/skills/vectocode-desktop/SKILL.md) at the start of each session, including after a handoff. If your agent does not discover skills automatically, read that file as Markdown and follow its linked test map. Keep the decision guide and regression checks current when a new lesson emerges.

For the desktop checkpoint, start with the [continuation guide](docs/WORKBENCH-HANDOFF.md) and [work queue](docs/DESKTOP-QUEUE.md). Before changing the UI, compare the closest [approved reference](docs/platinum/README.md) and follow the [Platinum standard](docs/PLATINUM-UI.md). Keep the saved reference images separate from new captures.

## Core Rules
- Keep answers short and in plain, everyday English (zero code jargon when talking to Rob).
- Rust first for the core engine, Git worktrees, settings, keychain vault, PTY terminal, and CLI adapters; keep the desktop/browser UI layer thin.
- Stay harness-agnostic. Provider-specific code belongs only inside its adapter (`claude`, `agy`, `codex`, local OpenAI-compatible models). Never collect, copy, proxy, or pool vendor subscription tokens.
- Keep VectoCode's visual identity, layout rhythm, and terminology genuinely original for open source — do not clone Claude Code Projects or Antigravity branding, labels, or chrome.
- Zero Docker required by default: use plain local project folders and isolated Git worktrees (with optional Docker support left as a future power-user toggle). Auto-scale parallel heavy build limits to machine RAM.
- Public-safe from commit 1: never commit server IPs, hostnames, domains, local machine paths (`/Users/...`, `C:\Users\...`), emails, tokens, or secrets. Put local working notes in `private/` (gitignored).
- Database migrations only ADD (new tables/columns; never drop or rename).
- Run builds and tests locally; always include `[skip ci]` in private repo commits to conserve GitHub Actions minutes.
- Never publish publicly, push to public GitHub, spend money, or run destructive commands without Rob's explicit OK.

## Desktop UI review

For every added or changed control, follow [component review](docs/PLATINUM-UI.md#component-review). Use the Impeccable skill and `npm --prefix ui run lint:ui`, then inspect the rendered result against the Platinum references at full and split sizes. Source lint alone cannot establish visual acceptance.
