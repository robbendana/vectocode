"""Read tracked VectoCode milestones and their exact patches from the local Git history."""
import argparse
from pathlib import Path
import signal
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[4]
BASE = "15cd9539bfe719b8b815b23d6be1afd8d8e6660f"


def git(*args, capture=False):
    command = ["git", "--no-pager", "--no-optional-locks", "--literal-pathspecs", *args]
    if capture:
        return subprocess.check_output(command, cwd=ROOT, text=True).strip()
    subprocess.run(command, cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--commit", metavar="SHA", help="show one milestone patch")
    group.add_argument("--all-diffs", action="store_true", help="include all patches, including binary assets")
    parser.add_argument("--path", help="limit output to a literal repository-relative path")
    args = parser.parse_args()
    commits = git("rev-list", "--reverse", "--first-parent", "HEAD", capture=True).splitlines()
    if BASE not in commits:
        sys.exit("Release baseline absent. Check the branch and clone depth before relying on this history.")
    commits = commits[commits.index(BASE)+1:]
    if args.commit:
        commits = [sha for sha in commits if sha.startswith(args.commit.lower())]
        if len(commits) != 1:
            parser.error("Use a unique commit ID from the overview.")
    paths = ["--", args.path] if args.path else ["--"]
    if args.commit or args.all_diffs:
        for sha in commits:
            git("show", "--first-parent", "--format=medium", "--no-color", "--no-ext-diff",
                "--no-textconv", "--full-index", "--binary", sha, *paths)
    else:
        git("log", "--first-parent", "--reverse", "--format=%h %as %s", "--shortstat",
            "--no-ext-diff", "--no-textconv", BASE+"..HEAD", *paths)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as exc:
        if exc.returncode != -getattr(signal, "SIGPIPE", 13):
            sys.exit(f"Git failed with status {exc.returncode}. Check the local history.")
