# VectoCode End-to-End Roadmap Checklist

Mapping every requirement from `private/START-HERE.md`, `private/vectocode-slash-commands.md`, and `private/vectocode-workbench-proposal.md` across Phases 1–4.

## Phase 1 — Core Workbench (Done)
- [x] Neutral Carbon 3-column dark matte workbench (`Quick` / `VectoFlow` / `VectoHive`, `Needs OK` / `Active` / `Ready to Ship`, plain-English Git actions + `Under the hood` toggle)
- [x] Left navigation sidebar (`+ New Chat`, `Schedules`, `Extensions`, `Pinned`, `Projects` tree with Group/Sort/Archive/Filter, `Conversations`, 3-plan Quota Preview, `Settings` — zero duplicate `Artifacts`/`Swarm` items)
- [x] 5-tab Right Inspector (`Work`, `Files`, `Changes`, `Context`, `Outputs`) + `30px` expandable bottom `Terminal` (`@xterm/xterm` -> ConPTY `portable-pty` WS)
- [x] 5-tier layered Settings (`managed > cli > local > project > global > default`), 50/50 schema parity (`docs/PARITY-SCHEMA.json`), `.worktreeinclude`, shared cache junctions/copies, 10 lifecycle hooks + `disableAllHooks`
- [x] OS Keychain Vault + isolated test encrypted fallback + dynamic `SecretMasker` scrubbing logs/diffs/terminal/streams
- [x] All 36 slash commands + aliases + custom `.vectocode/commands/*.md` + `!cmd` + `@file` gitignore + `?` shortcuts + mid-run steering + real `/autocompact`
- [x] Live 3-plan Quota Meter (`Claude`, `Antigravity`, `Codex`) + RAM-scaled `ramHeavyBuildCap` + local OpenAI-compat probe + SSRF guard
- [x] Automated parity (`tests/parity-check.mjs`) + headless Edge CDP visual QA (`tests/visual-check.mjs`)

## Phase 2 — Interactive Review, Live Preview & Local Media (Done)
- [x] Highlight-to-Reply popover in BOTH middle chat thread and right panel (`Files`, `Changes`, `Outputs`) with `data-mic` dictation + `Quote in chat` + `Add to batch` + `Send`
- [x] Inline comment bubbles on diff hunks/lines (`Changes`) and file lines (`Files`) feeding unified `"Send N comments"` batch bar
- [x] Sandboxed live HTML/app preview (`<iframe sandbox="allow-scripts allow-popups allow-popups-to-escape-sandbox">`, no `allow-same-origin`) + Desktop/Phone (`390px`) toggle
- [x] Numbered visual pin bubbles (`1`, `2`, ...) anchored by normalized `xPct`/`yPct` + sticky `"Send N comments"` batch delivery to thread + `Approve / Request Changes / Reject` decisions
- [x] Preview URL allowlist validation (`POST /api/preview/validate-url`)
- [x] Dual Browser Engine isolated `/browser` session (`POST /api/browser/session`, `GET /api/browser/sessions`) gated by `browser.allowlist`, `browser.downloadsPath`, `browser.saveHistory`, isolated profile (never personal browser profile)
- [x] Zero-cap local media/document metadata inspection & HTTP Range streaming (`POST /api/media/inspect`, `GET /api/media/stream`) with traversal/secret `403` guards
- [x] EN / ES language switcher (cleanly translating UI chrome between English and Spanish)
- [x] Automated Phase 2 API/persistence/security check (`tests/phase2-review-check.mjs`) + CDP visual review checks (`tests/visual-check.mjs`)

## Phase 3 — Live Voice Command Center (Done)
- [x] Realtime Voice Coordinator (`Gemini Live` / `OpenAI Realtime` / `xAI Realtime` BYOK via OS Keychain) with full-duplex barge-in across open projects
- [x] `$0` local offline Whisper STT + Piper TTS fallback
- [x] Cross-project spoken status readout (`Needs OK`, active worktrees, quota pacing) routing code tasks strictly through Shield gates
- [x] `/voice [on|off|speaker|speed|duplex]` end-to-end audio/UI verification

## Phase 4 — Native Tauri v2 Desktop App & Mobile Companion (Done)
- [x] Tauri v2 Windows desktop shell (`tauri-plugin-dialog` native folder picker, native WebView2 preview, tray/run-in-background, keep-awake)
- [x] Headless/remote Phone Companion approval & coordinator steering flow (`390x844` verified)
- [x] Final full-roadmap E2E verification, native `.exe` build check (`vectocode-desktop.exe`), and public-safety release audit

## Phase 5 — Live-Engine Hardening (Done)
- [x] Real async line-by-line stdout NDJSON / SSE streaming runs (`POST /api/threads/:id/runs` + `/cancel` + `WS /ws/events`) with `SecretMasker` and collapsible live run UI (`[data-testid="live-stream-card"]`)
- [x] Real two-phase `VectoFlow` (Planner -> Executor) and concurrent worktree `VectoHive` runner (`POST /api/hive/runs`) bounded by `ramHeavyBuildCap` with disjoint folder leases and `@verifier` promotion
- [x] Real cloud Realtime WS (`tokio-tungstenite`) and local HTTP Whisper STT + Piper 24 kHz PCM audio piping over `WS /ws/voice` + Web Audio mic/playback + Voice Transcript summary & drawer
- [x] Slim `--release` binaries (`target/release/vectocode-desktop.exe` `12.61 MB` and `target/release/vectocode-server.exe` `8.15 MB`)
- [x] Real non-mock live-fire CLI streaming smoke test (`agy / agy:gemini-2.5-flash` -> `VECTOCODE_LIVE_OK`) without `VECTOCODE_TEST_ADAPTER=1`
