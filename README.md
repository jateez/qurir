<img src="crates/app/assets/brand/qurir-256.png" width="96" alt="Qurir">

# Qurir

[![CI](https://github.com/jateez/qurir/actions/workflows/ci.yml/badge.svg)](https://github.com/jateez/qurir/actions/workflows/ci.yml)

A small, offline API client. Native Windows app written in Rust with
[GPUI](https://gpui.rs). Use it with the mouse like any app, or turn on vim keys
and never leave the keyboard.

No accounts, no cloud, no telemetry. Your requests are plain YAML files in a
folder you can keep in git.

## What it does

- **Requests:** method, URL, headers, params, and bodies (JSON, text, XML, HTML,
  form, multipart with `name=@path` file uploads). Responses are pretty-printed
  and coloured. Large and binary responses are written to disk.
- **Workspaces:** a folder of requests in the OpenCollection format, so the
  same folder opens in Bruno or Vector.
- **Postman, both ways:** import collections (with their saved examples) and
  environments; export a workspace as a Postman v2.1 collection plus one file
  per environment (:export, or the sidebar's **+**). Secret values are never
  exported.
- **Environments and variables:** `{{baseUrl}}`, plus `{{$uuid}}`,
  `{{$timestamp}}` and `{{$randomInt}}`. Secrets live in the Windows credential
  store, never in the workspace, and are masked on screen and in logs.
- **Chains:** run requests in order. Each step can **capture** values from the
  response (a token, an ID) into variables for the next step, and cookies carry
  across, so a login flow is one command.
- **Samples:** save a request and its response for reference.
- **History:** every send is kept, without auth headers or cookies.
- **curl:** copy any request as curl. Paste a curl command into the URL bar to
  fill the request, or make a new request from one. If the paste includes the
  response (`curl -i` or `curl -v` output), it shows and is kept as a sample.
- **Scripts:** optional [Rhai](https://rhai.rs) scripts before a request and
  after the response. Off until you `:trust` the workspace.
- **WSL-friendly:** paths like `/home/you/...`, `/mnt/c/...` and `wsl:~/...`
  work anywhere a path is asked for. The distro and home are settings.

## Mouse and keys

Open a folder, import, export and save a response through the usual Windows
dialogs (a folder that isn't a workspace yet becomes one). Everything has a button or a menu: the method dropdown, Send and Save, the
environment and workspace switchers, **+** for new requests and imports,
right-click on a request (rename, duplicate, copy as curl, delete) or in any
text (cut, copy, paste, select all), and folders that fold. Editing works like
any editor: type, Shift+arrows to select, Ctrl-C/X/V/Z/Y, double-click a word.

| Key | Does |
|---|---|
| `Ctrl-Enter` | Send |
| `Ctrl-S` | Save |
| `Ctrl-P` | Find a request (fuzzy: name, folder, method, URL) |
| `Ctrl-Shift-P` | Every command, by name |
| `Ctrl-E` / `Ctrl-O` | Switch environment / workspace |
| `Ctrl-,` | Settings |
| `Ctrl-B` | Show or hide the sidebar |
| `Ctrl-Space` | Suggestions: variables, header names, words |

### Vim keys

Turn them on in settings (`Ctrl-,`, Vim keys) or with `:vim on`. Then: the usual vim modes, motions, text objects (`ciw`, `vi{`, `dit`, `yap`, ...),
`.` repeat, macros, the jump list, `/` search and `:s`. Yanks go to the
Windows clipboard. `=` formats JSON or HTML in place.

| Key | Does |
|---|---|
| `Ctrl-Enter` | Send |
| `Ctrl-s` | Save |
| `Ctrl-h/j/k/l` | Move between panes |
| `Tab` / `Shift-Tab` | Next / previous tab |
| `␣ff` | Find a request (fuzzy: name, folder, method, URL) |
| `␣fa` | Find a request in every recent workspace |
| `␣fw` | Switch workspace |
| `␣fc` | Run a chain |
| `␣fe` `␣fv` `␣fh` `␣fs` `␣ft` | Environment, variables, history, samples, theme |
| `␣,` | Settings |
| `␣e` | Show or hide the sidebar |
| `␣yc` / `␣yr` | Copy as curl / copy the response |
| `Ctrl-n` / `Ctrl-p` | Complete words, variables and header names |

`␣` is the space bar in normal mode. `Ctrl-Shift-P` and the mouse work here too.

### Commands

`:` opens the command line. Tab completes commands, names and paths.

`:open` `:new` `:write` `:send` `:cancel` `:chain` `:env` `:let` `:unlet`
`:body` `:method` `:curl` (`paste`, `new`) `:import` `:export` `:rename`
`:duplicate` `:delete` `:sample` `:saveas` `:edit` `:theme` `:mode` `:font`
`:fontsize` `:wrap` `:vim` `:settings` `:reload` `:trust` `:untrust` `:wsl`
`:log` `:help` `:quit`

## Settings

Everything is in `%APPDATA%\qurir\settings.toml`. The settings screen (`␣,`)
covers the options people change often: theme and light/dark mode, font, vim
keys, line numbers, wrapping, the yank flash, cursor blink, suggestions, request timeout,
redirects, certificate checks and the WSL distro.

The app remembers the window size, open request, environment and pane between
runs (`session.toml`, next to the settings). Errors are logged to
`%LOCALAPPDATA%\qurir\qurir.log` (`:log` opens it).

## Building

The source lives in WSL; the app is built for Windows.

**Windows** (needs Rust with the MSVC toolchain and the Visual Studio Build
Tools):

```powershell
powershell -File \\wsl.localhost\Ubuntu\home\<you>\...\scripts\build-windows.ps1            # release build
powershell -File ...\scripts\build-windows.ps1 -Mode test   # app tests
powershell -File ...\scripts\build-windows.ps1 -Mode clippy
powershell -File ...\scripts\build-windows.ps1 -Mode bench  # redraw timing with big content
```

The build output goes to `%LOCALAPPDATA%\qurir-build\target`, not the WSL
folder, for speed. The app is then at
`%LOCALAPPDATA%\qurir-build\target\release\qurir.exe`.

**WSL** (needs GPUI's system packages: `pkg-config clang libxkbcommon-x11-dev
libx11-xcb-dev libzstd-dev libfontconfig1-dev libwayland-dev libvulkan-dev`):

```sh
cargo test --workspace     # every test, the window tests included
cargo clippy --workspace --all-targets
cargo fmt --all
scripts/leak-check.sh      # LeakSanitizer; add --miri for Miri on the vim crate
cargo run -p qurir-vim --release --example perf_probe
```

## Commits, CI and releases

Once per clone, turn on the hooks in `.githooks`:

```sh
git config core.hooksPath .githooks
```

Before each commit they check formatting, and they refuse a commit whose files,
message or author email match a pattern in `.git/info/private-words` (one
extended regex per line). That file is yours alone: git never commits or pushes
it.

GitHub Actions (`.github/workflows`):

- **CI**, on every push to `main` and every pull request: formatting, clippy with
  zero warnings and every test on Linux and on Windows (the window tests drive
  the real app headlessly), and a LeakSanitizer run. The Windows job attaches
  the built `qurir.exe` to the run.
- **Release**, on a version tag. Bump `version` in `Cargo.toml`, commit, then:

  ```sh
  git tag v0.2.0 && git push origin v0.2.0
  ```

  The app is tested, built from that commit and published as a GitHub release
  with its SHA-256 checksum. A tag that doesn't match `Cargo.toml` is refused.

Dependabot proposes dependency and action updates weekly. Actions are pinned to
exact commits.

## Layout

| Crate | What it is |
|---|---|
| `crates/core` (`qurir-core`) | The engine, no UI: workspaces, variables, HTTP, scripts, chains, history, curl and Postman. |
| `crates/vim` (`qurir-vim`) | The vim editor, no UI: buffer, modes, motions, undo, completion. |
| `crates/app` (`qurir`) | The GPUI window. Draws the state and passes keys to the other two. |

The engine and editor are tested without a window. The app's tests drive the
real window headlessly against a local test server, then check that nothing
it created outlives it.

## Security

- Scripts don't run until you `:trust` a workspace.
- Request names can't write outside the workspace folder.
- `gx` only opens `http` and `https` links.
- TLS certificates are checked unless you turn it off.
- `unsafe` code is forbidden in all three crates.

## Credits

Icons are from [Lucide](https://lucide.dev) (ISC, with some icons under MIT from
Feather); the licence is in `crates/app/assets/icons/LICENSE`. The app icon is
`crates/app/assets/brand/qurir.svg`; after changing it, run
`cargo run -p qurir --example make_icon` to redraw the PNGs and `qurir.ico`.

## License

MIT, see [LICENSE](LICENSE).
