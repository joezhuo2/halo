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
  <a href="#shortcuts">Shortcuts</a> •
  <a href="#documentation">Documentation</a> •
  <a href="#feedback-and-contributing">Feedback</a>
</p>

Halo is an ultra-lightweight native code editor laid out like VS Code. It is
written in Rust with egui on OpenGL, with no Electron and no web view, and
ships as one executable.

<p align="center"><b>A window in 59 ms, the editor drawn in 322 ms, 128.9 MB of memory</b><br>(v0.2.22 on Windows 11, ten seconds after start; see <a href="performance.md">performance.md</a>)</p>

<p align="center"><img src="assets/halo-demo.gif" alt="Halo tour: the editor with explorer and terminal, a split editor, the command list, source control with the commit graph, the AI panel, the settings pages for the editor, colors and keyboard shortcuts, and the light theme" width="100%"></p>

## Download

Get the file for your system from the
[latest release](https://github.com/joezhuo2/halo/releases/latest):

| System | File |
| --- | --- |
| **Windows**, installer | `halo-x.y.z-windows-x64-setup.exe` |
| **Windows**, portable | `halo-x.y.z-windows-x64.exe` |
| **macOS**, Apple silicon | `halo-x.y.z-macos-arm64.dmg` |
| **macOS**, Intel | `halo-x.y.z-macos-x64.dmg` |
| **Linux** x64 | `halo-x.y.z-linux-x64.tar.gz` |

> [!NOTE]
> The Windows files are code-signed. macOS blocks the first open, because Halo
> is not notarized. [install.md](install.md) shows how to open it, and lists
> the optional tools Halo works with.

## Features

| | |
| --- | --- |
| **[Editor](features.md#editor)** | Multiple cursors, split views, snippets, diffs, Markdown preview and Vim mode |
| **[Language servers](features.md#language-servers)** | Diagnostics, completion, go to definition, rename and formatting |
| **[Source control](features.md#source-control)** | Stage, commit and sync, with blame, a commit graph and pull requests |
| **[Terminal](features.md#terminal)** | Any shell, split panes, shell integration and suggestions |
| **[AI panel](features.md#ai-panel)** | Claude, Codex, Gemini and OpenCode CLI sessions side by side |
| **[Run, debug and test](features.md#run-debug-and-test)** | Debug adapters, tasks and a Testing view |
| **[Notebooks](features.md#notebooks-and-the-python-interactive-window)** | Jupyter notebooks and a Python Interactive Window |
| **[Remote](features.md#remote-ssh)** | Folders over SSH, in [WSL](features.md#wsl) and in [dev containers](features.md#dev-containers) |
| **[Live Share](features.md#live-share)** | Edit a folder together, straight between Halo windows |

[features.md](features.md) has everything else, from search and database views
to accessibility and the command line.

> [!NOTE]
> Halo does not run VS Code extensions, but it reads VS Code's settings,
> `launch.json`, color themes and file icon themes. See
> [Limits](features.md#limits).

## Shortcuts

| Key | Action |
| --- | --- |
| `Ctrl+P` | Go to file |
| `Ctrl+Shift+P` | Show all commands |
| `Ctrl+Shift+F` | Find in files |
| `F12` | Go to definition |
| `` Ctrl+Shift+` `` | New terminal |
| `Ctrl+,` | Settings |

The defaults follow VS Code. [hotkeys.md](hotkeys.md) lists the rest and how to
change them.

## Documentation

**Using Halo**

| File | What it covers |
| --- | --- |
| [install.md](install.md) | Installing, the first launch and optional tools |
| [features.md](features.md) | Every feature in detail, and the limits |
| [hotkeys.md](hotkeys.md) | The default keys and how to change them |
| [settings.md](settings.md) | Settings, profiles, sync and where files are stored |
| [screenshots.md](screenshots.md) | Screenshots of the main views |
| [performance.md](performance.md) | Startup and memory, compared with VS Code and Zed |
| [CHANGELOG.md](CHANGELOG.md) | What changed in each release |

**Working on Halo**

| File | What it covers |
| --- | --- |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Reporting bugs, asking for features and sending a change |
| [development.md](development.md) | Building, releasing, tests and the source layout |
| [APP-MAP.md](APP-MAP.md) | Which source file draws each part of the screen |
| [SECURITY.md](SECURITY.md) | How to report a security problem |

## Feedback and contributing

[Report a bug or ask for a feature](https://github.com/joezhuo2/halo/issues/new/choose),
or read [CONTRIBUTING.md](CONTRIBUTING.md) to send a change. To build Halo, run
`cargo run --release` with Rust 1.85 or newer.

> [!IMPORTANT]
> Report security problems [privately](https://github.com/joezhuo2/halo/security/advisories/new),
> never in a public issue.

## License

MIT. The spell checker's word list is derived from the `en_US` Hunspell
dictionary (SCOWL, with its own permissive licence in
`assets/en_US-README.txt`).
