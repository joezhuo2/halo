# Hotkeys

The default keys and how to change them. Keys that belong to one feature are
described with it in [features.md](features.md).

- [Default keys](#default-keys)
- [Changing a key](#changing-a-key)

## Default keys

The defaults follow VS Code:

> [!NOTE]
> On macOS, Option with a letter types a character, so the default keys that
> use `Alt` and a letter without `Ctrl` are off
> there. You can still bind them yourself.

| Key | Action |
| --- | --- |
| `Ctrl+P` | Go to file |
| `Ctrl+Shift+P` | Show all commands |
| `Ctrl+Shift+F` | Find in files |
| `Ctrl+Shift+O` | Go to symbol |
| `Ctrl+T` | Go to symbol in workspace |
| `F12` | Go to definition |
| `Shift+F12` | Find all references |
| `F2` | Rename symbol |
| `Ctrl+I` | Inline chat |
| `Ctrl+.` | Quick fix |
| `Shift+Alt+F` | Format document |
| `Ctrl+Space` | Trigger suggest |
| `Alt+\` | Trigger inline suggestion (AI) |
| `Alt+]` | Suggest next edit (AI) |
| `Ctrl+Shift+M` | Problems |
| `Ctrl+B` | Toggle side bar |
| `Ctrl+J` | Toggle panel |
| `Ctrl+Alt+B` | Toggle secondary side bar (AI) |
| `Ctrl+Alt+I` | Toggle AI panel |
| `Ctrl+\` | Split editor |
| `` Ctrl+Shift+` `` | New terminal |
| `Ctrl+K Ctrl+O` | Open folder |
| `Ctrl+R` | Open a recent folder or file |
| `Ctrl+Alt+P` | Pin the current file to a hotkey |
| `Alt+1` to `Alt+9` | Open a pinned file (`Cmd+Option` and the digit on macOS) |
| `Alt+0` | List the pinned files (`Cmd+Option+0` on macOS) |
| `Ctrl+K Ctrl+T` | Switch light and dark theme |
| `Ctrl+K Ctrl+Alt+S` | Stage the selected lines, or unstage them when they are all staged |
| `F5` | Run file, or start debugging |
| `Ctrl+Shift+B` | Run build task |
| `F11` | Full screen |

The sun or moon at the right end of the status bar also switches the theme.

> [!TIP]
> `Ctrl+Shift+P` lists every command with its key, and **Keyboard Shortcuts**
> in Settings lists them by category.

## Changing a key

To change a key, click it in **Keyboard Shortcuts** and press the new one or
a two-step chord; the page lists the commands already on those keys. Each
binding can have a `when` clause, as in VS Code's `keybindings.json`.

Each entry in `keybindings.json` is
`{"key": "ctrl+k ctrl+o", "command": "openFolder"}`; it replaces the default
keys of that command, and an empty `key` removes them.
The file is next to `settings.json`: see
[Where files are stored](settings.md#where-files-are-stored).
