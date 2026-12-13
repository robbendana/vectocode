# Desktop history and exact diffs

December 12–13, 2026. Commits use the author's date. Verification records use UTC. Follow ancestry, not a calendar filter. The baseline is the initial open-source release `15cd9539bfe719b8b815b23d6be1afd8d8e6660f`. The VectoCode 2 continuation began from `20de529`. This index explains why each change matters. Use [the verification record](../../../../docs/DESKTOP-VERIFICATION.md) for evidence and limits.

## Inspect only what you need

From the repository root, run one of these read-only commands with Python 3 and Git. [The history reader](../scripts/history.py) follows the first parent from the release through the checked-out HEAD. It includes this skill and later commits automatically. It reads tracked history only and never contacts a provider.

```sh
python3 -B .agents/skills/vectocode-desktop/scripts/history.py
python3 -B .agents/skills/vectocode-desktop/scripts/history.py --path ui/src/center.ts
python3 -B .agents/skills/vectocode-desktop/scripts/history.py --commit 8135a2c --path ui/src/attachments.ts
python3 -B .agents/skills/vectocode-desktop/scripts/history.py --all-diffs
```

The last command emits full patches, including binary changes. Redirect to a local file outside the checkout for an offline handoff. Keep large patches out of the prompt. Inspect uncommitted work separately with `git status -sb`, `git diff` and `git diff --cached`. Never discard it.

Without Python use `git log --reverse --first-parent --stat 15cd953..HEAD` and `git show --binary --full-index <commit> -- <path>`. Use `git diff --binary 20de529 HEAD` for the net continuation changes. A shallow clone or source archive may lack history. Use the linked commits or a full authorized clone. A missing diff is not evidence that nothing changed.

## Change sequence

| Revision | What changed and what to keep |
| --- | --- |
| [02f2202](https://github.com/robbendana/vectocode/commit/02f2202ec5b2cc0aa4c60a96ed6e5fd895598db1) | Preserved the evolving local desktop, speech, visual Review and Fleet together. Keep legacy sessions and additive storage changes. |
| [dce9902](https://github.com/robbendana/vectocode/commit/dce9902c3f89e9f5efcfd00b6078e35c32a3d85a) | Saved the Platinum references, review pins and grouped inline feedback. Compare the same task and state before altering a surface. |
| [86160a2](https://github.com/robbendana/vectocode/commit/86160a276ccf5ebcedd4900d8bb66b30a82f728d) | Added a context-aware workspace summary and compact chat controls. Review navigation must return to the right item. |
| [ab1c007](https://github.com/robbendana/vectocode/commit/ab1c007933960db8e553f9430a5ed15efbdf3c55) | Suppressed late speech after interruptions and reconciled worker status. Seven saved views anchor the design. |
| [20de529](https://github.com/robbendana/vectocode/commit/20de529380e9520fc7c60bbf9433550581e51a60) | Fixed manual microphone behavior and voice labels. The approved menu study groups File, Edit, View and Help behind one button. |
| [635d584](https://github.com/robbendana/vectocode/commit/635d584eb1cd3a9c6ad2f1b67f5f2eb5b1ee4443) | Consolidated new requirements in the main roadmap. Read its acceptance column before defining completion. |
| [1f833a1](https://github.com/robbendana/vectocode/commit/1f833a1cd76989ec33472de19974a332df875752) | Integrated D01–D17, including CLI discovery, local speech, menu, archive, browser tabs, scoped tools, checks and native tiling. Keep real provider and hardware acceptance separate. |
| [309098e](https://github.com/robbendana/vectocode/commit/309098e7ae64fe1d73b80659c6da1ed1f9747e62) | Recorded Linux evidence and opened the main conversation audit. Preserve the distinction between an example and a tested interaction. |
| [8ac1438](https://github.com/robbendana/vectocode/commit/8ac1438d03a679fd91c50e8e711db0b385bae7d7) | D18 added copyable mixed output, inert previews, folded activity and stable media. Repeated renders must not reset playback. |
| [12495a1](https://github.com/robbendana/vectocode/commit/12495a13016ed6d51412aa39e83bffa4a3659f19) | Recorded the D18 checks and package match. Use the checksum for the revision being tested. |
| [c5926ff](https://github.com/robbendana/vectocode/commit/c5926ffa6e68050568a52ea542367f41660e1781) | D19 added internal navigation. Open only the intended destination. Never treat a link as consent to execute an action. |
| [9a960ca](https://github.com/robbendana/vectocode/commit/9a960ca444612f4c27a23e2f8d67290a749aa0c6) | D20 separated reading size from interface size, improved prose and used accent links. Keep routine work folded and important decisions visible. |
| [8135a2c](https://github.com/robbendana/vectocode/commit/8135a2c39c6a9c76e43721119dabb4fcdea4f346) | D21–D25 added large-paste files, local extraction, OCR, markup and direct output retrieval. Replaced crowded attachment boxes with one disclosure and flat rows. Corrected brand, footer, focus, image sizing and split-window alignment. |
| [b64752a](https://github.com/robbendana/vectocode/commit/b64752a2c5d4f119cb1dd87c6c485558a1b42495) | D26 added a live conversation timeline, one-click jumps and keyboard travel. The approved small dot replaced an intrusive bar. A file-delivery test now waits for the entire capture. No product behavior changed for that test fix. |
| [7f524be](https://github.com/robbendana/vectocode/commit/7f524be060c404f89869eb7645471c1068c0d8f9) | Recorded a model-independent handoff and exact diff retrieval. |
| [D14–D15 reopened, D27–D30](../../../../docs/DESKTOP-REVIEWS.md) | Quick checks became separate workspaces. Fixes must return to the exact originating chat. Added native rule checks and an optional guard. Live models can query the engine and request actions. Replaced double selection cues after the Week/5h, plugin and Vault regressions. |
| `ca72170` through `72056de` | Integrated the two review spaces, VectoCheck and Live Voice. Kept dark review pins visible over images, centered calls on scaled screens and added the first GitHub tour. |
| [D31–D36](../../../../docs/WORK-MODES.md), [35dfa8c](https://github.com/robbendana/vectocode/commit/35dfa8c15217c649424ac8d8c09cec2b50110578) | Replaced VectoConduct with VectoDirector and added real delegation. Kept goals across modes, reduced the command menu to 15, separated optional budgets from capacity and made large teams readable. Added the approved silent microphone feedback, theme contrast tests and a responsive signup example. Inspect `git diff 72056de..35dfa8c` for this checkpoint. |

For the exact changes since `7f524be`, run the overview above. Compare names and actual patches before assuming what a later milestone contains. Linux package checksums are recorded in [the verification record](../../../../docs/DESKTOP-VERIFICATION.md#linux-preview-dev2--december-13-2026-utc). The 100-improvement pass and phone work remain outside this checkpoint.
