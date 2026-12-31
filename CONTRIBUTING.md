# Contributing to Halo

Bug reports, ideas and pull requests are welcome. By taking part you agree to
the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting a problem

Search [the open issues](https://github.com/joezhuo2/halo/issues) first. If
yours is already there, a thumbs-up on it helps decide what gets fixed first.

- **Bugs:** open a
  [bug report](https://github.com/joezhuo2/halo/issues/new?template=bug_report.yml)
  with the Halo version (**Help > About Halo**, or `halo --version`), your
  operating system, and the steps that make it happen. A screenshot or a short
  recording helps with anything on screen. For a problem with diagnostics,
  completion or navigation, add the language server and the text of the
  **Output** panel.
- **Crashes:** Halo saves a crash log and offers to open it the next time it
  starts. Attach it to the bug report. The logs are in
  `%APPDATA%\halo\crashes` on Windows, `~/.config/halo/crashes` on Linux and
  `~/Library/Application Support/halo/crashes` on macOS.
- **Feature requests:** open a
  [feature request](https://github.com/joezhuo2/halo/issues/new?template=feature_request.yml)
  that says what you are trying to do, and how VS Code or another editor
  handles it, if one does.

> [!IMPORTANT]
> Security problems go through [SECURITY.md](SECURITY.md), not public issues.

## Building

You need Rust 1.85 or newer and `git` on `PATH`.

```bash
cargo run
cargo test
```

`cargo test -- --ignored` also runs the test that talks to a real
`rust-analyzer`, when it is installed.

## Making a change

1. For anything larger than a small fix, open an issue first so the approach
   can be agreed on.
2. Branch from `main` and keep commits small, each with a message that says
   why the change is made.
3. Follow the house conventions: no code comments or docstrings (put the why
   in the commit message); colors from `Theme`, icons from `ui::icons`, a
   tooltip on icon-only buttons; every action is a `Command`; never block the
   UI thread (run work on a thread, report back over a channel); show errors,
   never drop them; keep CRLF line endings and the surrounding style.
4. Halo is meant to stay small. Prefer the standard library and the crates
   already in `Cargo.toml` over a new dependency.
5. Add or update a test for new logic, and make sure `cargo test` passes and
   `cargo clippy --all-targets -- -D warnings` is clean, as CI checks.
6. Describe user-visible changes under **Unreleased** in
   [CHANGELOG.md](CHANGELOG.md), and update [features.md](features.md),
   [hotkeys.md](hotkeys.md) or [settings.md](settings.md) when a feature, key
   or setting changes.
7. Open a pull request and fill in the template.

## License

Contributions are licensed under the [MIT License](LICENSE).
