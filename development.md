# Development

Building, releasing, testing and the source layout. Measurements are in
[performance.md](performance.md), and [CONTRIBUTING.md](CONTRIBUTING.md) says
how to send a change.

- [Build](#build)
- [Releasing](#releasing)
- [Tests](#tests)
- [Layout](#layout)

## Build

Requirements: Rust 1.85 or newer, and `git` on `PATH`.

```bash
cargo run --release
```

To build the Windows installer locally, install Inno Setup 6.3 or newer and
run this after `cargo build --release`. The result lands in `dist`.

```bash
ISCC /DAppVersion=x.y.z installer\halo.iss
```

## Releasing

Releases are built by GitHub Actions. Set `version` in `Cargo.toml`, add a
`## [x.y.z] - date` section to `CHANGELOG.md` listing the changes, commit
and push to `main`, then run `gh workflow run release.yml --ref main -f
release=true`. [release.yml](.github/workflows/release.yml) builds every
platform and, only if every build passes, creates a draft GitHub release for
`vx.y.z` with the files attached and that changelog section as its notes.
Review the draft and publish it; publishing creates the tag. Run it without
`release=true` to build without releasing. The Windows build waits for approval
of the `release` environment, then signs the program and the installer with
Azure Artifact Signing. The run fails if signing fails, if the tag already
exists or if `CHANGELOG.md` has no section for the version.

## Tests

```bash
cargo test
```

35 tests: the edit engine, highlighting, git parsing against a real temporary
repository, explorer logic on a temporary folder, tab moves and pins, key
bindings, terminal key encoding and colors, a real shell round trip through
the PTY, theme colors, the logo, language server messages and result parsing,
and headless editor tests that type and click through egui input, including
through code lens rows and inlay hints. `cargo test -- --ignored` adds a round
trip with a real `rust-analyzer`.

## Layout

```
src/
  main.rs           window setup and test mode
  app.rs            the Halo app: panels, dialogs, auto save
  app/              command dispatch and the outline
  command.rs        the list of commands
  command/          their labels, default keys and keybindings.json
  titlebar.rs       menus, search box and window buttons
  statusbar.rs      problems, branch, sync, position and theme switch
  explorer.rs       file tree with git colors and file operations
  explorer/         drawing and keys, open editors, file nesting, filter search
  kernel.rs         the Python process behind notebook cells
  editor/           mod.rs holds documents, groups and commands; tabs.rs,
                    view.rs, find_bar.rs, bars.rs and saving.rs the rest of the
                    editor; buffer.rs the text; one file per language feature
  lsp.rs            language server processes, messages and result parsing
  search.rs         file, command, text, symbol and line search
  git.rs            git and gh calls, status, log and graph lanes
  scm.rs            source control side bar
  accounts.rs       GitHub accounts menu
  terminal.rs       terminal emulator
  terminal/         bottom panel, problems and ports
  debug.rs          debugger sessions; debug/panel.rs draws them,
                    debug/inputs.rs asks for launch values
  remote.rs         SSH hosts; remote/view.rs draws them
  ai.rs             Claude and Codex CLI panel
  wsl.rs            WSL distros and path mapping
  settings.rs       settings.json and session.json
  settings_page.rs  the Settings page
  theme.rs          dark and light themes, custom colors and fonts
  ui.rs             shared widgets, animation helpers and the logo
  util.rs           shared helpers without UI: paths, JSON, hashes, threads
installer/          Inno Setup script, macOS Info.plist and icon
assets/             icon, screenshots and the demo
web/                the website, deployed by Vercel on every push to main
scripts/            the startup measurement script and the spell word list builder
```
