# VectoCode · Legacy audit

## What carried over

Compared the initial checkout with the code checkpoint `ab1c007`. The count of absent keys below records handler names. The table under “Voice controls” traces their behavior. This checks the presence of names, paths and handlers in source. The [desktop queue](../DESKTOP-QUEUE.md) tracks actual behavior and remaining tests.

| Capability | Original | Current | Same key | Replaced | Missing |
|---|---:|---:|---:|---:|---:|
| Registered actions | 259 | 382 | 249 | 4 | 6 |
| Commands and aliases | 43 | 53 | 43 | 0 | 0 |
| Settings | 50 | 50 | 50 | 0 | 0 |
| Server operations | 155 | 183 | 155 | 0 | 0 |
| Permissions and mode labels | 4 | 7 | 4 | 0 | 0 |

[Inspect entry points and their expected checks](./VectoCode-Desktop-Legacy-Entries.csv) · [Check source file hashes](./VectoCode-Desktop-Legacy-Files.csv)

The same scan covers 103 original files and 288 working files. 84 changed, 19 stayed identical, 185 were added and 0 were absent. The original checkout predates the first desktop review, so its counts differ from later builds.

## Where older workflows went

| Earlier behavior | Current source | Verification |
|---|---|---|
| Open the Hive launcher | Preview VectoFleet assignments | Recheck the intended project, chat and working copy |
| Add or remove a Hive worker | Edit the Fleet assignments | Require a fresh check after a change |
| Launch a team | Confirm Fleet once | Check expiry and repeated submissions |
| VectoFlow and Orchestrator | VectoConduct displays both prior routes | Reopen each type and check plan-first behavior and permissions |
| GitHub push and update | Two buttons share the branch handler | Check the branch with local fixtures |
| Local speech service URLs | Local settings retain Whisper and Piper service addresses | Check existing preferences and missing packs |
| Existing checkpoints and old team runs | Recovery still reads older records. Usage handles missing measurements | Test preservation of files, selected folders and unknown usage |

## Voice controls

All six absent action keys were unused registrations in the original `ui/src/voice.ts` at `15cd953`. A search of the whole original tree found no invoking controls. Do not restore a duplicate action solely to match a historical count.

| Earlier key | Reachable path at this checkpoint | Evidence or remaining check |
| --- | --- | --- |
| `voice-duplex` | The switch already used `voice-duplex-setting`. | Check that switching off hands-free mode stops capture. |
| `voice-hold` | Manual mode begins muted. Tap the mic to capture a turn. The old action toggled on clicks. | Test two utterances with no second tap. The manual-turn fix is tracked separately from this inventory. |
| `voice-open-thread` | The voice plan can open an addressed chat or return to the original conversation. | Preserve the original session and verify the chat target. |
| `voice-open-work` | The Work panel remains available. The plan can open a particular decision. | Recheck the pending decision and project before navigating. |
| `voice-speed-cycle` | Voice and Settings offer a direct speed control. | Check the effective speed, including mute and provider changes. |
| `voice-summary` | A spoken or typed summary request returns counts. The older socket message remains supported. | `tests/phase3-voice-check.mjs` and the server integration suite exercise summary requests. |

See [voice controls](../../ui/src/voice.ts), [plan navigation](../../ui/src/voice-plan.ts), [browser workflows](../../tests/ui-workflows.py) and [voice engine](../../crates/vectocode-core/src/voice.rs).

## What the old build actually did

- An eight-second video with speech produced four JPEGs and an empty transcript. A silent 124-second clip also produced four JPEGs. The attachment sent a text reference. Test both the new extraction and the exact content reaching the model.
- The server read the last bytes of a sparse file larger than five GiB. This tests large offsets only. A complete decode of a recording that size remains unverified.
- A local Fleet rehearsal on the newer engine refused an expired two-minute approval and a duplicate start. A single canceled assignment let all fourteen others finish. The first parent status incorrectly showed an error. Retest the summary.

## Interpreting the inventory

A key can change because a control moved, a field gained a label or several requests now share one handler. An absent key alone is insufficient evidence for removal. The full table includes draft tests, separate from actual results. The original 425 cases and later additions are tracked independently.

Snapshot manifest SHA-256 1c963c54e0b32ed52c73452492b9548b3588da4df6ab8500ceb387b7bf4f2c1e.
