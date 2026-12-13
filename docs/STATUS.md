# VectoCode Status Tracker

The early counts below describe the previous command set. See [the current 15 commands and work modes](WORK-MODES.md#the-command-menu) for the desktop preview.

## Phase 1 — Core Workbench (Done)
| Area | Owner | Status | Notes |
| :--- | :--- | :--- | :--- |
| Parity Schema (`docs/PARITY-SCHEMA.json`) | `@verifier` | Done | 50 settings entries, 36 slash commands + aliases, prefixes, custom commands, mid-run queue |
| API Contract (`docs/API-CONTRACT.md`) | `@verifier` | Done | Sections 1–14 full REST + WebSocket contract |
| Rust Core & Server (`crates/`) | `@backend` | Done | 17/17 workspace tests passing (`vectocode-core` 12/12, `vectocode-server` 5/5) |
| Vite + TypeScript UI (`ui/`) | `@frontend` | Done | Clean Vite build (`307ms`, 0 TS errors, 50/50 settings, 36/36 commands) |
| Phase 1 Parity Suite (`tests/parity-check.mjs`) | `@verifier` | Passed | 7/7 checks passed, public-safety scan clean across 83 files |

## Phase 2 — Interactive Review Workflow (Done)
| Area | Owner | Status | Notes |
| :--- | :--- | :--- | :--- |
| Phase 2 Review Suite (`tests/phase2-review-check.mjs`) | `@verifier` | Passed | 7/7 checks passed (4 comment targets + restart persistence, `send-batch`, decisions, raw secret masking/CSP, URL allowlist, Range streaming + `403` guards, `/browser` session) |

## Phase 3 — Live Voice Command Center (Done)
| Area | Owner | Status | Notes |
| :--- | :--- | :--- | :--- |
| Phase 3 Voice Suite (`tests/phase3-voice-check.mjs`) | `@verifier` | Passed | 7/7 checks passed (config/SSRF/persistence, `/voice` commands, session/barge-in, Shield-gated dispatch, snapshot, `WS /ws/voice`, `/api/media/extract`) |

## Phase 4 — Native Tauri v2 Desktop App & Phone Companion (Done)
| Area | Owner | Status | Notes |
| :--- | :--- | :--- | :--- |
| `LICENSE`, `README.md`, `docs/ROADMAP-CHECKLIST.md` | `@verifier` | Done | Public-safe MIT license, plain-English README, Phases 1–5 checked `[x]` |
| Phase 4 E2E Suite (`tests/phase4-e2e-check.mjs`) | `@verifier` | Passed | 6/6 checks passed (companion 401/pair/overview/approve/steer/revoke, desktop caps, `pick-folder`, `keep-awake`, `/voice off`, repo-wide public-safety & brand scan across 73 files) |

## Phase 5 — Live-Engine Hardening (Done)
| Area | Owner | Status | Notes |
| :--- | :--- | :--- | :--- |
| Slim Release Binaries (`cargo build --release`) | `@backend` | Built | `vectocode-server.exe`: **8.15 MB** (8,550,400 bytes); `vectocode-desktop.exe`: **12.61 MB** (13,221,888 bytes) |
| Phase 5 Hardening & Live-Fire CLI (`tests/phase5-hardening-check.mjs`) | `@verifier` | Passed | 5/5 checks passed: live streaming + cancel, VectoFlow 2-phase + VectoHive parallel worktrees + `@verifier` promotion, Whisper+Piper HTTP & Realtime WS PCM audio piping, release binary size check, and **real non-mock `agy` live-fire CLI test** (`VECTOCODE_LIVE_OK`, 3 deltas, `4454ms`) |
| Full Visual CDP Suite (`tests/visual-check.mjs`) | `@verifier` | Passed | Desktop `1440x900` & Mobile `390x844` across all 11 screenshots (collapsible `[data-testid="live-stream-card"]`, VectoHive launcher, docked Voice Tray + speed popover + mute/collapse + transcript card & right-panel drawer, Phone Companion, 0 console/page errors, 0 horizontal overflow) |
