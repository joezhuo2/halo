# Settings

Settings, profiles, sync and where Halo keeps its files. Keys are in
[hotkeys.md](hotkeys.md).

- [The Settings page](#the-settings-page)
- [Import from VS Code](#import-from-vs-code)
- [Profiles](#profiles)
- [Settings Sync](#settings-sync)
- [Edit Sessions](#edit-sessions)
- [Workspace Trust](#workspace-trust)
- [Where files are stored](#where-files-are-stored)

## The Settings page

`Ctrl+,` opens Settings, with categories on the left:

| Category | What it sets |
| --- | --- |
| Text Editor | Font family, font size, tab size, spaces or tabs, minimap, breadcrumbs, code lens, inlay hints, semantic highlighting, format on save and paste, inline problems, inline suggestions and the local model server that answers them, diagnostics and the status bar counts |
| Files | Auto save |
| Appearance | Dark or light theme, every interface and syntax color for each theme, and the commands in the menus and the editor toolbar |
| Terminal | Default profile and the list of profiles |
| Run and Tasks | The run command for each file extension, named tasks, and file watchers |
| Languages | Grammars folder, file associations, language servers and their commands, whether Halo offers to install a missing one and which it no longer offers, and the installed languages |
| Keyboard Shortcuts | Every command with its key, grouped by category |

A search box at the top filters the settings; `@modified` lists the ones you
changed, and `@lang:rust` (a language name, id or file extension) lists the
settings you can set for that language. Settings can also live in the folder's `.vscode/settings.json`
(the Workspace tab) and in `"[language]"` blocks, and both files accept VS
Code's setting names. VS Code color themes and file icon themes can be
imported from a file or from installed VS Code extensions.

## Import from VS Code

Preferences: Import from VS Code... reads `settings.json`, `keybindings.json`
and the `snippets` folder of VS Code, VS Code Insiders, VSCodium or Cursor,
and Halo offers it once on the first start of a new install. Choose which of
the three to import. What you already set in Halo stays unless you tick
**Replace what you already set in Halo**. A report then lists what was
imported and what was skipped, and why. Values that can hold passwords or keys
are never imported or shown.

## Profiles

**Profiles** are named sets of settings, keyboard shortcuts, snippets and
theme. Profiles: New Profile... starts one empty or from the current
settings, Profiles: Switch Profile... (or the profile name in the status bar)
switches, and Profiles: Delete Profile... moves one to the trash. Each
profile is a folder under `profiles` in the settings folder; the files of
the active one are the usual `settings.json`, `keybindings.json` and
`snippets.json`.

## Settings Sync

**Settings Sync** keeps those files, with every profile, in one secret
GitHub gist through the `gh` CLI (sign in with `gh auth login` or the
Accounts menu). Settings Sync: Upload Settings writes them; Settings Sync:
Download Settings on another machine finds the gist and replaces the local
files, keeping the old ones in `sync-backup`. The values of `env` and
`headers` of your MCP servers stay on this computer: enter them once on each
computer.

> [!WARNING]
> A secret gist is unlisted, not private: anyone with its link can read it, so
> keep tokens out of your settings.

## Edit Sessions

**Edit Sessions** carry uncommitted work to another machine through the same
gist. Edit Sessions: Store Working Changes (also in the Source Control "..."
menu) saves the tracked changes against `HEAD`, staged and unstaged together
as a binary-safe patch, plus the untracked files that are not ignored, as one
file named after the repository's `origin` (https and ssh URLs of the same
repository match; a folder without a remote uses its name). Each repository
keeps one session, with its branch, commit, machine name and time. A session
over 900 KB is refused, not split. Untracked files that are binary, over
200 KB or flagged by the secrets check are skipped and listed in the result.
If Settings Sync was never set up, storing creates its gist first. Edit
Sessions: Resume Latest Changes on the other machine shows who stored the
session and when, warns when the commit differs or the working tree is not
clean, and names any untracked file it would overwrite. The patch is checked
with `git apply --check` first and applied with `git apply --3way`; if it
does not apply, nothing is changed and git's message is shown. Stored paths
must stay inside the repository or the whole session is rejected. Nothing
runs until you use one of the two commands.

## Workspace Trust

A folder you have not trusted opens in **Restricted
Mode** (shown in the status bar). Halo then ignores its
`.vscode/settings.json`, does not run Git in it, does not list or run its
tasks (detected build tasks included), does not start its `launch.json`
configurations or language servers, does not compile its files for the assembly
view, does not use its Python environment and
sends no AI requests about it, since all of them can run code from the
folder. Run File, tests and debugging ask for trust first. A
`.code-workspace` file needs trust of its own before its settings, tasks and
launch configurations are used, and a Git repository in a parent folder is
used only after you open it. For a file opened on its own, Git and language
servers stay off while the repository or project around it is not trusted. A prompt asks once when the folder opens; Workspaces: Manage Workspace Trust changes it later. Trusting
a folder trusts its subfolders, and folders already in your recent list
when you upgrade to 0.1.18 start out trusted.

> [!IMPORTANT]
> Trust a folder only when you know where it came from: its settings, tasks
> and launch configurations can all run code on your computer.

## Where files are stored

| What | Windows | Linux | macOS |
| --- | --- | --- | --- |
| Settings | `%APPDATA%\halo\settings.json` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| Key bindings | `%APPDATA%\halo\keybindings.json` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| Open folder, files and panels | `%APPDATA%\halo\session.json` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| User dictionary | `%APPDATA%\halo\dictionary.txt` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| Names you accept from the suggestion list, with counts | `%APPDATA%\halo\suggestions.json` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| Extra grammars | `%APPDATA%\halo\grammars\` | `~/.config/halo/grammars/` | `~/Library/Application Support/halo/grammars/` |

Everything on the Settings page is stored in `settings.json`, and the button
at the top right of the page opens the file. Saving it in Halo applies it.
Each entry in `keybindings.json` is
`{"key": "ctrl+k ctrl+o", "command": "openFolder"}`; it replaces the default
keys of that command, and an empty `key` removes them.
