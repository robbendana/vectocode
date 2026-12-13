# Building VectoCode from source

**Already have VectoCode on this computer?** [Update the existing desktop safely](#refresh-an-existing-desktop).

These instructions are for contributors and people testing an unreleased branch. Check [Releases](https://github.com/robbendana/vectocode/releases) for packaged builds first.
Install [Git](https://git-scm.com/downloads), [stable Rust](https://rustup.rs/) and [Node.js](https://nodejs.org/) 22.12 or newer with npm. Then prepare your platform.

| System | What you need |
| --- | --- |
| Windows | Visual Studio Build Tools with Desktop development with C++, the Windows SDK, WebView2 and the Rust MSVC toolchain. Use `npm.cmd` in PowerShell if needed. |
| macOS | Xcode Command Line Tools. Run `xcode-select --install` and build on the Mac. |
| Linux | WebKitGTK, GTK and development headers. See the package list below. |

<details>
<summary>Linux packages for Debian 13 and Ubuntu 24.04</summary>

```sh
sudo apt update
sudo apt install build-essential pkg-config libdbus-1-dev libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev librsvg2-dev
```

</details>

From a terminal, clone the **workbench branch** into a new folder. If you already have this branch checked out, start with the npm commands at the repository root.

```sh
git clone --branch backup/vectocode-workbench-2026-12-12 https://github.com/robbendana/vectocode.git
cd vectocode
npm --prefix ui ci
npm --prefix ui run build
cargo run --locked --release -p vectocode-desktop
```

On first launch, choose **Set up later** to skip speech downloads. Connect one model, open a project folder and start a chat. Try “Tell me what this project does and how to try it. Leave the files unchanged.”

<details>
<summary>Use the local server or build a Debian package</summary>

After building the UI, you can run the local server separately.

```sh
cargo run --locked --release -p vectocode-server
```

Open `http://127.0.0.1:4177` on the same computer. Set `VECTOCODE_PORT` to change the port or `VECTOCODE_DATA_DIR` for a separate profile. Some native features, including desktop confirmation prompts, require the desktop app.

On Debian or Ubuntu, run `bash scripts/package-linux.sh` from the repository root to produce an unsigned development package in `target/package/`. Review the [build and verification notes](DESKTOP-VERIFICATION.md) before distributing a build.

</details>

## Refresh an existing desktop

**For the original development computer, do this before refinement.** The old source folder, the executable launched by the shortcut and the user profile are three different things. Updating Git alone leaves an existing executable unchanged. The Linux dev2 file cannot update a Windows installation.

### Identify and preserve the current installation

1. Check the OS and locate the original source tree. Record its current branch, commit, local changes and any linked working copies with `git status -sb`, `git log -1 --oneline` and `git worktree list`. Check privately that the remote belongs to `robbendana/vectocode`. Keep local paths and credential-bearing URLs out of shared logs.
2. Record the normal launch method, working directory and exact running executable. On Windows check the shortcut’s **Target** and **Start in**, plus `Get-Process vectocode-desktop -ErrorAction SilentlyContinue | Select-Object Id,Path`. Preserve the old launcher and build, including any external `ui/dist` it uses. Save drafts, let current work finish and quit normally, including the tray instance. A second launch can focus an existing window.
3. Identify the [data directory](../crates/vectocode-core/src/db.rs). It uses `VECTOCODE_DATA_DIR` if set, otherwise `.vectocode` under the user’s home. Resolve any relative override against the original launch directory. After all processes using that profile exit, keep a private local backup of the full directory, including `vectocode.sqlite` and any sidecar files. Preserve project folders, worktrees and local changes separately. Keep existing credentials in their OS store. Never commit the profile or copy sign-in tokens into a new checkout.

### Fetch the right branch

In the verified original checkout, fetch first. These commands leave the current files and branch in place.

```sh
git fetch --no-tags origin refs/heads/backup/vectocode-workbench-2026-12-12
git log -1 --oneline FETCH_HEAD
git show FETCH_HEAD:docs/WORKBENCH-HANDOFF.md
git merge-base --is-ancestor 553626a FETCH_HEAD
git diff --stat 35dfa8c FETCH_HEAD -- Cargo.toml Cargo.lock crates ui scripts/package-linux.sh
```

Record the full fetched commit with `git rev-parse FETCH_HEAD`. A successful ancestry check confirms the tested checkpoint is present. The last command shows any later application changes. Investigate a missing revision, shallow history or unexpected differences before treating the checkout as dev2.

- If the checkout is clean, already on the backup branch and the old build is preserved, check `git merge-base --is-ancestor HEAD FETCH_HEAD`. Only on success run `git merge --ff-only FETCH_HEAD`. Confirm `git rev-parse HEAD` equals the recorded revision.
- In any other case, leave the original in place. Use [the full branch clone](WORKBENCH-HANDOFF.md#rebuild-from-a-clean-clone) in a new sibling directory, outside the old tree. If the original is only an installed application, start with the clone. Compare local-only work separately before incorporating it. Never reset, clean, overwrite a modified checkout or merge this preview into `main` to bring it up to date.

### Rebuild and verify locally

From the selected checkout, confirm the revision and run the inventory in [the handoff](WORKBENCH-HANDOFF.md#identify-the-version). On Windows use a fresh PowerShell session with the [prerequisites above](#building-vectocode-from-source). Stop on a failed command. In a non-Windows shell use `npm` and `python3` and omit the executable suffix.

```powershell
python -B tests/platinum-references.py --source
npm.cmd --prefix ui ci
npm.cmd --prefix ui run build
cargo build --locked --release -p vectocode-desktop -p vectocode-server
```

The desktop embeds the built UI and starts its own server. The normal Windows output is `target/release/vectocode-desktop.exe`. If Cargo uses another target directory or target triple, use the actual build output. A separate server launch is unnecessary. Before launching, check for a stale `VECTOCODE_UI_DIR` or a working directory containing an old `ui/dist`. The [desktop lookup](../crates/vectocode-desktop/src/main.rs) can load an external interface before the embedded copy.

1. Test the new executable from the new build directory with a **temporary, empty** `VECTOCODE_DATA_DIR` set only in the test process or disposable shell. Do not point it at the backed-up profile. Verify **VectoDirector**, **Review team**, the `/goal` command, the two review workspaces and **Settings → Voice → Microphone off sound** off by default. Quit, close the disposable shell and keep the ordinary launch configuration intact.
2. Open the verified executable with the original profile and confirm the expected projects, archived chats, settings and draft. If the app looks empty, quit and check the selected profile before making changes. Use a separate shortcut to the new build until the owner is satisfied. Check both **Target** and **Start in**. Reopen through that shortcut and compare the running path and file hash with the built executable. The version label alone cannot distinguish these builds.
3. Record the source revision, platform, launch method, UI source, local executable SHA-256 and checks that passed. On Windows use `Get-FileHash -Algorithm SHA256` on the actual file. A locally compiled Windows binary has its own hash. If recovery is needed, keep both copies, return to the saved launcher and use a separate copy of the pre-upgrade profile. Avoid overwriting newer work.

Continue with [the real-device session](WORKBENCH-HANDOFF.md#first-session-on-a-real-computer). Keep publishing, account changes and unrelated projects outside this update.

## Check a local change

Install the prerequisites above. Run these from the repository root with the UI dependencies installed. The UI build includes Impeccable source lint, workflow checks and TypeScript checks.

```sh
npm --prefix ui run build
cargo build --locked --release --workspace
cargo test --locked --workspace
node tests/parity-check.mjs
node tests/phase2-review-check.mjs
node tests/phase3-voice-check.mjs
node tests/phase4-e2e-check.mjs
node tests/phase5-hardening-check.mjs --local-only
```

Keep `--local-only` to avoid a call to a signed-in provider in the last check. For interface changes, use the [desktop test setup](WORKBENCH-HANDOFF.md) and compare rendered screens with the [approved examples](platinum/README.md). Use disposable projects for tests. A local rehearsal can check the wiring, while long live calls, physical audio, Windows Snap and account-specific permissions still need hands-on testing.
