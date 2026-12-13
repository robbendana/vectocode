"""Read-only local VectoCode checkpoint inventory. No account or network access."""
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[4]
BACKUP = "backup/vectocode-workbench-2026-12-12"
ANCHORS = (
    "AGENTS.md",
    "tests/voice-interruptions.mjs",
    "docs/proposals/desktop-menus/VectoCode-Desktop-Menus.md",
    "docs/WORKBENCH-HANDOFF.md",
    "docs/WORK-MODES.md",
    "docs/DESKTOP-REVIEWS.md",
    "docs/DESKTOP-FIELD-GUIDE.md",
    "docs/BUILD.md",
    ".agents/skills/vectocode-desktop/references/history.md",
    ".agents/skills/vectocode-desktop/scripts/history.py",
    "docs/DESKTOP-QUEUE.md",
    "docs/DESKTOP-VERIFICATION.md",
    "docs/PLATINUM-UI.md",
    "docs/platinum/README.md",
    "docs/ROADMAP-CHECKLIST.md",
)


def git(*args):
    return subprocess.check_output(
        ["git", "--no-optional-locks", *args], cwd=ROOT, text=True
    ).strip()


def main():
    if Path(git("rev-parse", "--show-toplevel")).resolve() != ROOT:
        sys.exit("Unexpected worktree. Verify the project location.")
    branch = git("branch", "--show-current")
    print("Branch", branch or "(detached)")
    print("HEAD", git("rev-parse", "HEAD"))
    print(git("status", "--short", "--untracked-files=normal") or "Clean checkout")
    if branch != BACKUP:
        print("Outside the pre-100 backup branch. Check the current assignment.")
    committed = set(git("ls-tree", "-r", "--name-only", "HEAD", "--", *ANCHORS).splitlines())
    missing = [f for f in ANCHORS if f not in committed or not (ROOT / f).is_file()]
    if missing:
        sys.exit("Missing checkpoint files in HEAD or checkout. Stay read-only. " + ", ".join(missing))
    roadmap = (ROOT / "docs/ROADMAP-CHECKLIST.md").read_text(encoding="utf-8")
    ids = re.findall(r"^\| (D[0-9]+) \|", roadmap, re.MULTILINE)
    required = {f"D{i:02}" for i in range(1, 37)}
    missing_ids = sorted(required.difference(ids))
    repeated_ids = sorted({row for row in ids if ids.count(row) > 1})
    if missing_ids or repeated_ids:
        sys.exit(f"Check the roadmap. Missing IDs {missing_ids}, repeated IDs {repeated_ids}.")
    print("Local checkpoint files present. Roadmap entries", len(ids))
    print("Inventory only. Verify the remote, voice behavior and relevant tests separately.")


if __name__ == "__main__":
    main()
