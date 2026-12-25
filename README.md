<img src="crates/app/assets/brand/qurir-256.png" width="96" alt="Qurir">

# Qurir

[![CI](https://github.com/jateez/qurir/actions/workflows/ci.yml/badge.svg)](https://github.com/jateez/qurir/actions/workflows/ci.yml)

Qurir is a fast, offline-first API client for Windows built with Rust and [GPUI](https://gpui.rs). It gives you a clean, focused workspace without logins, cloud sync, or heavy browser chrome. Everything you create is stored as readable YAML files in a normal folder you can version with Git.

You can drive the whole app with the mouse, or turn on Vim mode and stay on the keyboard from start to finish.

## Why Qurir

Most API clients either feel sluggish, push you into a cloud account, or bury simple requests under cluttered panels. Qurir tries to stay out of your way:

- **Plain files, no lock-in.** Requests live in the OpenCollection YAML format, so the same folder also works in Bruno or Vector.
- **No accounts, no telemetry.** Secrets are stored in the Windows Credential Manager (never written to your repository) and masked in the UI and history.
- **Built for Windows + WSL workflows.** If your code and collections live inside WSL (`\\wsl.localhost\...`), Qurir handles `/home/...`, `/mnt/c/...`, and `wsl:~/...` paths automatically, keeps SQLite history on your local Windows disk, and defaults **Copy as curl** to POSIX/bash syntax.
- **Calm, high-contrast UI.** Ships with **Geist Dark** and **Geist Light** as defaults (plus 20 classic themes including Gruvbox, Everforest, Tokyo Night, Catppuccin, Nord, and Kanagawa) with crisp borders and zero visual noise.

## Install

Download the latest build from [GitHub Releases](https://github.com/jateez/qurir/releases):

- **Installer (recommended):** run `qurir-<version>-windows-x64-setup.exe`. It installs per-user into `%LOCALAPPDATA%\Programs\Qurir` (no admin prompt required), adds a Start Menu shortcut so Windows Search finds it right away, and registers cleanly in Windows Installed Apps.
- **Portable:** download `qurir-<version>-windows-x64.exe` and run it directly from any folder.

## Features

- **Full HTTP workflow:** method dropdown, URL bar, query params, headers, auth (`inherit`, `none`, `basic`, `bearer`, `apikey`), and bodies (JSON, XML, HTML, plain text, form URL-encoded, and multipart with `field=@path` file uploads).
- **Per-tab isolation:** send multiple requests across tabs at the same time—switching tabs mid-flight never mixes up responses or history, and background tabs show a subtle dot while running.
- **Inspect what was actually sent:** responses include pretty-printed and raw views, `Headers`, a `Sent` tab showing the resolved URL, masked headers, and payload, plus a one-click **Save to a file…** button for binary or large spilled bodies.
- **Environments & variables:** use `{{baseUrl}}`, `{{$uuid}}`, `{{$timestamp}}`, and `{{$randomInt}}`. Hover any `{{variable}}` to preview its resolved value, or open Quick Look from the top bar. Color-coded environments draw an accent line under the top bar so you never accidentally hit production.
- **Nested folders & safe workspace opening:** organize requests into collapsible nested folders with drag-and-drop. Opening a parent directory containing multiple workspaces discovers and lists them without creating extra files inside the parent folder.
- **Postman import & export:** import Postman collections (including folders, auth, scripts, query params, and saved examples) without clobbering existing requests—importing a second collection creates its own subfolder. Export back to Postman v2.1 anytime; secret values are never exported.
- **Request chains:** run multi-step flows in order, capturing values (like auth tokens or IDs) from one response into the next while carrying cookies across steps.
- **curl in both directions:** copy any request as POSIX or PowerShell `curl`, or paste a `curl` command directly into the URL bar. Pasting `curl -i` / `curl -v` output automatically saves the included response as a sample.
- **Optional Rhai scripts:** run pre-request and post-response [Rhai](https://rhai.rs) scripts, disabled by default until you explicitly `:trust` a workspace.
- **Fast local history & samples:** every send is recorded in a local SQLite database under `%LOCALAPPDATA%\qurir\history\` (with auth headers and cookies stripped), and saved samples are accessible from the response bar.

## Using Qurir

### Mouse & Standard Shortcuts

Every action is reachable through buttons, dropdowns, and right-click context menus—including the method picker, Body type selector, Send/Cancel, Samples dropdown, folder menus, and clickable status bar controls.

| Shortcut | Action |
|---|---|
| `Ctrl-Enter` | Send request |
| `Ctrl-S` | Save current request |
| `Ctrl-P` | Fuzzy-find a request (by name, folder, method, or URL) |
| `Ctrl-Shift-P` | Open the command palette |
| `Ctrl-E` / `Ctrl-O` | Switch environment / workspace |
| `Ctrl-T` / `Ctrl-W` | New tab / close tab (`Ctrl-Shift-T` reopens closed tabs) |
| `Ctrl-B` | Toggle the sidebar |
| `Ctrl-Space` | Autocomplete variables, header names, and words |
| `Ctrl-,` | Open settings |
| `Ctrl-/` | Show all shortcuts and commands |

### Vim Mode

Enable Vim keys in Settings (`Ctrl-,`) or with `:vim on`. Standard modes, motions, text objects (`ciw`, `vi{`, `dit`, `yap`), `.` repeat, macros, jump list, `/` search, `:s` substitute, and `=` in-place JSON/HTML formatting all work out of the box, with yanks synced to the Windows clipboard.

| Shortcut | Action |
|---|---|
| `Ctrl-h/j/k/l` | Move focus between panes |
| `Tab` / `Shift-Tab` | Next / previous tab |
| `Space ff` | Find a request in the current workspace |
| `Space fa` | Search requests across all recent workspaces |
| `Space fw` / `Space fc` | Switch workspace / run a chain |
| `Space fe` `fv` `fh` `fs` `ft` | Environment, variables, history, samples, theme |
| `Space ,` / `Space e` | Settings / toggle sidebar |
| `Space yc` / `Space yr` | Copy as curl / copy response body |
| `Ctrl-n` / `Ctrl-p` | Autocomplete |

### Command Line

Press `:` to open the command bar (with `Tab` completion):

`:open` `:new` `:write` `:send` `:cancel` `:chain` `:env` `:let` `:unlet` `:body` `:method` `:curl` (`posix` / `ps` / `paste` / `new`) `:raw` `:import` `:export` `:rename` `:duplicate` `:delete` `:sample` `:saveas` `:edit` `:theme` `:mode` `:font` `:fontsize` `:wrap` `:vim` `:settings` `:reload` `:trust` `:untrust` `:wsl` `:log` `:help` `:quit`

## Configuration & Data Paths

- **Settings:** `%APPDATA%\qurir\settings.toml` (also editable through `Ctrl-,` for themes, light/dark mode, fonts, timeouts, TLS verification, curl shell, WSL distro, and WSL home).
- **Session state:** `%APPDATA%\qurir\session.toml` (restores window size, tabs, and active environment).
- **Logs & local history:** `%LOCALAPPDATA%\qurir\qurir.log` (`:log` opens it) and `%LOCALAPPDATA%\qurir\history\`.

## Building from Source

You can edit the code inside WSL and compile natively for Windows with Rust (MSVC toolchain + Visual Studio Build Tools):

```powershell
# Keep build artifacts on the local Windows disk for much faster compiles
$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\qurir-build\target"
cargo build --release --locked -p qurir
cargo test --workspace --locked
```

To run the full test suite (including headless GPUI window tests and leak detection) directly in WSL/Linux (requires `pkg-config`, `clang`, `libxkbcommon-x11-dev`, `libx11-xcb-dev`, `libzstd-dev`, `libfontconfig1-dev`, `libwayland-dev`, `libvulkan-dev`):

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## Branching & CI/CD

| Branch / Tag | Purpose | GitHub Actions |
|---|---|---|
| `feature/*` | Day-to-day development | Pull requests into `release` run `CI` (format, clippy `-D warnings`, Linux + Windows tests, LeakSanitizer) |
| `release` / `release/**` | Release candidate verification | Runs `CI` + builds and updates a `v<version>-rc` GitHub pre-release (portable `.exe` + Inno Setup `-setup.exe` + `.sha256`) |
| `main` + `v*.*.*` tag | Stable releases | Verifies tag matches `Cargo.toml`, runs tests, publishes the final GitHub Release, and downloads the artifacts back to verify checksums and PE headers |

## Project Structure

| Path | Role |
|---|---|
| `crates/core` (`qurir-core`) | UI-free engine: workspaces, variables, HTTP client, Rhai scripts, chains, SQLite history, curl, and Postman import/export |
| `crates/vim` (`qurir-vim`) | UI-free text buffer, Vim modal engine, undo tree, and autocomplete |
| `crates/app` (`qurir`) | Native GPUI interface, keyboard/mouse handling, themes, and headless window tests |
| `installer/qurir.iss` | Per-user Inno Setup 6 script for the Windows installer |

## Security

- Workspace scripts never execute unless you explicitly run `:trust`.
- Request paths are validated so files cannot be written outside the workspace root.
- `gx` only opens `http://` and `https://` URLs.
- TLS certificate validation is enabled by default.
- `unsafe` code is forbidden across all three crates.

## Credits & License

Icons come from [Lucide](https://lucide.dev) (ISC, with Feather MIT icons); see `crates/app/assets/icons/LICENSE`. App icon source lives at `crates/app/assets/brand/qurir.svg` (regenerate PNG/ICO assets via `cargo run -p qurir --example make_icon`).

Licensed under the [MIT License](LICENSE).
