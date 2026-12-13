# Building VectoCode from source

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
