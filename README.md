<p align="center"><img src="assets/icon.svg" alt="Halo" width="128"></p>

<h1 align="center">Halo</h1>

<p align="center">
  <a href="https://github.com/joezhuo2/halo/releases/latest"><img src="https://img.shields.io/github/v/release/joezhuo2/halo?logo=github&color=orange" alt="release"></a>
  <a href="https://github.com/joezhuo2/halo/releases"><img src="https://img.shields.io/github/downloads/joezhuo2/halo/total?logo=github&color=blue" alt="downloads"></a>
  <a href="https://github.com/joezhuo2/halo/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/joezhuo2/halo/ci.yml?branch=main&label=build&logo=githubactions&logoColor=white" alt="build"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey" alt="platform: Windows | Linux | macOS">
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/Rust-2024-DEA584?logo=rust&logoColor=white" alt="Rust 2024"></a>
  <a href="https://www.egui.rs"><img src="https://img.shields.io/badge/egui-0.36-9FDCF7" alt="egui 0.36"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/joezhuo2/halo?color=green" alt="license"></a>
</p>

<p align="center">
  <a href="https://halo-editor.vercel.app">Website</a> •
  <a href="#download">Download</a> •
  <a href="#features">Features</a> •
  <a href="#a-few-shortcuts">Shortcuts</a> •
  <a href="#documentation">Documentation</a> •
  <a href="features.md">All features</a> •
  <a href="screenshots.md">Screenshots</a> •
  <a href="#development">Development</a> •
  <a href="#issues-and-feedback">Issues</a> •
  <a href="#license">License</a>
</p>

> Halo is an ultra-lightweight native code editor laid out like VS Code. It is
> written in Rust with egui on OpenGL, with no Electron and no web view, and
> ships as one executable. It has an explorer, a multi-cursor editor with split
> views and language server support, an integrated terminal, source control
> with a commit graph and pull requests, a panel that runs the Claude and
> Codex CLIs, and a settings page for fonts, colors, languages and key
> bindings.

<p align="center"><b>A window in 59 ms, the editor drawn in 322 ms, 128.9 MB ten seconds after start and less once idle</b> (v0.2.22 with a folder, two files and a terminal restored, Windows 11; see <a href="performance.md">performance.md</a>)</p>

<p align="center"><img src="assets/halo-demo.gif" alt="Halo tour: the editor with explorer and terminal, a split editor, the command list, source control with the commit graph, the AI panel, the settings pages for the editor, colors and keyboard shortcuts, and the light theme" width="100%"></p>

## Download

Get the latest build from
[Releases](https://github.com/joezhuo2/halo/releases/latest):

- **Windows installer:** `halo-x.y.z-windows-x64-setup.exe`. Installs per
  user, no admin prompt. Adds a Start menu entry and **Open with Halo** on
  files, folders and folder backgrounds, and lists Halo in **Open with** and
  under Settings > Apps > Default apps for common text and code files.
- **Windows portable:** `halo-x.y.z-windows-x64.exe`. One file, no install.
- **Linux x64:** `halo-x.y.z-linux-x64.tar.gz`.
- **macOS:** `halo-x.y.z-macos-arm64.dmg` (Apple silicon) or
  `halo-x.y.z-macos-x64.dmg` (Intel). Open it and drag **Halo** to
  **Applications**.

> [!NOTE]
> Halo needs `git` on `PATH` for source control, the `gh`, `claude` and `codex`
> CLIs for pull requests and the AI panel, and a language server for each
> language you want diagnostics and completion in. Each is optional.

### First launch

> [!WARNING]
> Halo is not code-signed on Windows and not notarized on macOS, so both warn
> the first time you open it. The builds come from the public
> [release workflow](.github/workflows/release.yml), so you can check what went
> into them, and `SHA256SUMS.txt` on each release lists the checksum of every
> file.

**Windows:** SmartScreen says "Windows protected your PC". Click **More info**,
then **Run anyway**.

**macOS:** the first open is blocked with "Apple could not verify Halo". Click
**Done**, open **System Settings > Privacy & Security**, scroll down to the
message about Halo, click **Open Anyway** and confirm with your password.

> [!TIP]
> On macOS you can remove the quarantine flag in Terminal instead, then open
> Halo normally:
>
> ```bash
> xattr -dr com.apple.quarantine /Applications/Halo.app
> ```

**Linux:** unpack and run `./halo`. It needs OpenGL and either X11 or Wayland.

## Features

| | What it does |
| --- | --- |
| **[Editor](features.md#editor)** | Multiple cursors, split views, find and replace, folding, snippets, a diff editor, Markdown preview, Vim mode, and viewers for images, CSV, logs and hex |
| **[Language servers](features.md#language-servers)** | Diagnostics, completion, go to definition, rename, formatting, code lenses and semantic highlighting from the servers on your `PATH` |
| **[Explorer](features.md#explorer)** | A file tree colored by git state, with file nesting and multi-root workspaces |
| **[Source control](features.md#source-control)** | Stage, commit, branch and sync, with blame, a commit graph, pull requests and CI checks |
| **[Terminal](features.md#terminal)** | Any shell as a profile, split panes, shell integration, suggestions and a Ports tab |
| **[AI panel](features.md#ai-panel)** | Claude, Codex, Gemini and OpenCode CLI sessions side by side, inline chat and inline suggestions |
| **[Notebooks](features.md#notebooks-and-the-python-interactive-window)** | Jupyter notebooks and a Python Interactive Window that run cells in a plain Python process |
| **[Run, debug and test](features.md#run-debug-and-test)** | `F5` to run or debug through any Debug Adapter Protocol adapter, tasks, file watchers and a Testing view |
| **[Search](features.md#search)** | One box in the title bar for files, commands, text, symbols and lines |
| **[Live Share](features.md#live-share)** | Edit a folder together in real time, straight between Halo windows over TLS |
| **[Remote](features.md#remote-ssh)** | Folders over SSH, in [WSL](features.md#wsl), in [dev containers](features.md#dev-containers), and ports shared through [tunnels](features.md#tunnels) |
| **[Tools](features.md#http-client)** | An HTTP client for `.http` files, [Live Server](features.md#live-server), and [Docker](features.md#docker) and [Database](features.md#database) views |
| **[Window](features.md#window-layout)** | Zen mode, detachable views and editable menus, with [high contrast themes and audio cues](features.md#accessibility) |
| **[Settings](settings.md)** | A Settings page for fonts, every color and every key, profiles, Settings Sync and Workspace Trust |
| **[Command line](features.md#command-line)** | `halo file.rs:12:3`, `halo --diff a b` and `halo --wait` as a git editor |

> [!NOTE]
> Halo does not run VS Code extensions. It reads VS Code's setting names,
> `.vscode/settings.json`, `launch.json`, color themes and file icon themes.
> What is not covered yet is listed under [Limits](features.md#limits).

The full breakdown is in [features.md](features.md).

## A few shortcuts

| Key | Action |
| --- | --- |
| `Ctrl+P` | Go to file |
| `Ctrl+Shift+P` | Show all commands |
| `Ctrl+Shift+F` | Find in files |
| `F12` | Go to definition |
| `Ctrl+\` | Split editor |
| `` Ctrl+Shift+` `` | New terminal |
| `Ctrl+Alt+I` | Toggle AI panel |
| `Ctrl+,` | Settings |

> [!TIP]
> The defaults follow VS Code. The rest are in [hotkeys.md](hotkeys.md), and
> you can change any of them under **Keyboard Shortcuts** in Settings.

## Documentation

| File | What it covers |
| --- | --- |
| [features.md](features.md) | Every feature in detail, and the limits |
| [hotkeys.md](hotkeys.md) | The default keys and how to change them |
| [settings.md](settings.md) | The Settings page, profiles, Settings Sync, Edit Sessions, Workspace Trust and where files are stored |
| [screenshots.md](screenshots.md) | Screenshots of the main views |
| [performance.md](performance.md) | Startup time and memory, and the comparison with VS Code and Zed |
| [development.md](development.md) | Building, releasing, tests and the source layout |
| [APP-MAP.md](APP-MAP.md) | Which source file draws each part of the screen |
| [CHANGELOG.md](CHANGELOG.md) | What changed in each release |
| [CONTRIBUTING.md](CONTRIBUTING.md) | House conventions and how to send a change |
| [SECURITY.md](SECURITY.md) | How to report a security problem |

## Development

Requirements: Rust 1.85 or newer, and `git` on `PATH`.

```bash
cargo run --release        # build and run
cargo test                 # tests
cargo clippy --all-targets -- -D warnings
```

The Windows installer, releases and the source layout are in
[development.md](development.md).

## Issues and feedback

Search [the open issues](https://github.com/joezhuo2/halo/issues) first. If yours is already there, a thumbs-up on it helps decide what gets fixed first.

- **Bugs:** open a [bug report](https://github.com/joezhuo2/halo/issues/new?template=bug_report.yml) with the Halo version (Help > About Halo, or `halo --version`), your operating system, and the steps that make it happen. A screenshot or a short recording helps with anything on screen.
- **Crashes:** Halo saves a crash log and offers to open it the next time it starts. Attach it to the bug report. The logs are in `%APPDATA%\halo\crashes` on Windows, `~/.config/halo/crashes` on Linux and `~/Library/Application Support/halo/crashes` on macOS.
- **Feature requests:** open a [feature request](https://github.com/joezhuo2/halo/issues/new?template=feature_request.yml) that says what you are trying to do, and how VS Code or another editor handles it, if one does.
- **Security problems:** report them privately through a [security advisory](https://github.com/joezhuo2/halo/security/advisories/new), not a public issue. [SECURITY.md](SECURITY.md) has the details.

> [!IMPORTANT]
> Report security problems privately, never in a public issue.

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md)
says how to build, test and send a change, and the
[Code of Conduct](CODE_OF_CONDUCT.md) applies to everyone taking part.

## License

MIT. The spell checker's word list is derived from the `en_US` Hunspell
dictionary (SCOWL, with its own permissive licence in
`assets/en_US-README.txt`).
