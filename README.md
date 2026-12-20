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
  <a href="#download">Download</a> •
  <a href="#issues-and-feedback">Issues</a> •
  <a href="#features">Features</a> •
  <a href="#settings-and-keybinds">Keybinds</a> •
  <a href="#screenshots">Screenshots</a> •
  <a href="#files">Files</a> •
  <a href="#development">Development</a> •
  <a href="#contributing">Contributing</a> •
  <a href="#license">License</a>
</p>

> Halo is an ultra-lightweight native code editor laid out like VS Code. It is
> written in Rust with egui on OpenGL, with no Electron and no web view, and
> ships as one executable. It has an explorer, a multi-cursor editor with split
> views and language server support, an integrated terminal, source control
> with a commit graph and pull requests, a panel that runs the Claude and
> Codex CLIs, and a settings page for fonts, colors, languages and key
> bindings.

<p align="center"><b>Opens in 570 ms, idles at 125.6 MB</b> (folder with two files restored, Windows 11; see <a href="#performance">Performance</a>)</p>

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

### First launch

The builds come from the public
[release workflow](.github/workflows/release.yml), so you can check what went
into them. `SHA256SUMS.txt` on each release lists the checksum of every file.

- **Windows:** Halo is not code-signed yet, so SmartScreen says "Windows
  protected your PC" the first time: click **More info**, then
  **Run anyway**.
- **macOS:** Halo is ad-hoc signed but not notarized by Apple, so the first
  open is blocked with "Apple could not verify Halo". Click **Done**, open
  **System Settings > Privacy & Security**, scroll down to the message about
  Halo, click **Open Anyway** and confirm with your password. Or remove the
  quarantine flag in Terminal and open Halo normally:

  ```bash
  xattr -dr com.apple.quarantine /Applications/Halo.app
  ```

- **Linux:** unpack and run `./halo`. It needs OpenGL and either X11 or
  Wayland.

Halo needs `git` on `PATH` for source control, the `gh`, `claude` and `codex`
CLIs for pull requests and the AI panel, and a language server for each
language you want diagnostics and completion in. Each is optional.

## Issues and feedback

Search [the open issues](https://github.com/joezhuo2/halo/issues) first. If yours is already there, a thumbs-up on it helps decide what gets fixed first.

- **Bugs:** open a [bug report](https://github.com/joezhuo2/halo/issues/new?template=bug_report.yml) with the Halo version (Help > About Halo, or `halo --version`), your operating system, and the steps that make it happen. A screenshot or a short recording helps with anything on screen.
- **Crashes:** Halo saves a crash log and offers to open it the next time it starts. Attach it to the bug report. The logs are in `%APPDATA%\halo\crashes` on Windows, `~/.config/halo/crashes` on Linux and `~/Library/Application Support/halo/crashes` on macOS.
- **Feature requests:** open a [feature request](https://github.com/joezhuo2/halo/issues/new?template=feature_request.yml) that says what you are trying to do, and how VS Code or another editor handles it, if one does.
- **Security problems:** report them privately through a [security advisory](https://github.com/joezhuo2/halo/security/advisories/new), not a public issue. [SECURITY.md](SECURITY.md) has the details.
- **Fixes and features of your own:** see [Contributing](#contributing).

## Features

### Editor

- **Multi-cursor editing:** `Ctrl+D` adds the next occurrence and
  `Ctrl+K Ctrl+D` skips the last one added for the next, `Ctrl+Alt+Up`
  and `Ctrl+Alt+Down` add cursors above and below, and `Shift+Alt+I` puts a
  cursor at the end of every selected line.
- **Selections:** `Alt+Click` adds a cursor, `Shift+Alt+drag` and
  `Ctrl+Shift+Alt+Arrow` select a box (plain drags do too in Toggle Column
  Selection Mode),
  `Ctrl+Shift+L` selects every occurrence, `Shift+Alt+Right` and
  `Shift+Alt+Left` grow and shrink the selection (by syntax node in files
  with a built-in grammar, otherwise by the language server's selection
  ranges when it has them), and `Ctrl+U` undoes the last cursor
  move. With Virtual Space on, the cursor and box selections can go past the
  end of a line.
- **Syntax selection and motion** in Rust, Python, JavaScript, TypeScript
  (and TSX), Go, C, C++, Java, C# and JSON files (tree-sitter, parsed only
  when one of these commands runs): select the parent (`Alt+O`), first child
  (`Alt+I`), next sibling (`Alt+N`) and previous sibling (`Alt+P`) syntax
  node for every cursor, and Go to Next / Previous Function, Class or Type,
  Parameter or Argument and Comment, each with a Select to form. The Go to
  commands add a Go Back entry. The four `Alt` keys have no default on macOS,
  where Option types accents.
- **Undo tree:** Edit: Show Undo Tree... restores any earlier state, including
  edits an undo would otherwise lose. Persistent Undo (off by default) keeps
  the history of saved files across restarts.
- **Rewrap** (`Alt+Q`): hard-wraps the comment or Markdown paragraph under
  the cursor to the first ruler (or the word wrap column), keeping comment
  prefixes, quotes and list indents.
- **Mark styles:** Edit > Mark Style (also in the editor context menu)
  highlights every occurrence of a word or the selection in one of five
  colors, in the editor, the minimap and the scroll bar. Marks are kept per
  file across restarts.
- **Elastic tabstops** (off by default, `editor.elasticTabstops`): tab
  separated columns line up across neighbouring lines, also in proportional
  fonts.
- **Hide secrets** (on by default): values in `.env`, `.npmrc`, `.netrc`,
  `.git-credentials`, `*.pem` and similar files show as dots until a cursor
  or selection is on their line, also in search results, hovers and diffs.
- **Subword navigation:** Cursor Word Part Left and Right (and their Select
  forms) stop at camelCase humps, acronyms, underscores, hyphens and digits;
  `Ctrl+Alt+Backspace` and `Ctrl+Alt+Delete` delete a word part.
- **Find and replace** in the file (`Ctrl+F`, `Ctrl+H`) with match case,
  whole word, regular expressions (`$1` in the replacement), find in
  selection and preserve case. `Up` and `Down` in the find box recall earlier
  searches. **Go to Line** is `Ctrl+G`.
- **Search in files** (`Ctrl+Shift+F`) in the side bar: replace in files,
  include and exclude globs and a results tree.
- **Structural search and replace:** the Structural Search toggle beside the
  regex toggle in the search side bar takes a code pattern instead of text,
  in the files that have a built-in grammar. `$NAME` matches one syntax
  node, `$$$NAME` zero or more neighbouring nodes, a name used twice must
  match the same text and `$_` matches without capturing; whitespace and
  comments are ignored. `$NAME` in the replacement is the captured text,
  so `foo($$$ARGS)` with the replacement `bar($$$ARGS)` renames every call of `foo`.
  Replace in a file is one undo step.
- **Search editor:** New Search Editor, or Open Results in Editor
  (`Alt+Enter` in the search panel), shows the results as an editable tab.
  Edit the query, flags or globs in its header and press `Enter` or
  `Ctrl+Shift+R` to search again; `Alt+C`, `Alt+W`, `Alt+R` and `Alt+L`
  toggle match case, whole word, regex and context lines. Double-click,
  `F12` or `Ctrl+Click` opens a result. It saves and opens as VS Code
  `.code-search` files.
- **Line operations:** move (`Alt+Up`, `Alt+Down`), copy (`Shift+Alt+Up`,
  `Shift+Alt+Down`), delete (`Ctrl+Shift+K`), join, and insert a line above
  (`Ctrl+Shift+Enter`) or below (`Ctrl+Enter`). Comments toggle with `Ctrl+/`
  (line) and `Shift+Alt+A` (block).
- **Brackets and quotes** close as you type and wrap a selection. Brackets
  are colored by depth, with indentation guides. `Ctrl+Shift+\` jumps to the
  matching bracket, and Select to Bracket selects the brackets and what is
  between them.
- **Code folding** from the language server's folding ranges, by
  indentation, and between `#region` / `#endregion` markers (the gutter
  arrows, `Ctrl+Shift+[` and `Ctrl+Shift+]`). `Ctrl+K Ctrl+1` to
  `Ctrl+K Ctrl+7` fold a level, `Ctrl+K Ctrl+[` and `Ctrl+K Ctrl+]` fold and
  unfold recursively, and `Ctrl+K Ctrl+/` folds all block comments.
- **Word wrap** (`Alt+Z`), **sticky scroll**, rulers and visible whitespace.
  Each has a switch in Settings.
- **Linked editing:** renaming an HTML, XML, SVG, Vue, Svelte, JSX or TSX tag
  renames its closing tag, with or without a language server.
- **Color decorators:** a swatch before each hex, `rgb()` and `hsl()` value
  (or the colors the language server reports); click it, or run Show Color
  Picker, to pick a color in the value's own format.
- **Unicode highlighting:** invisible characters and characters that look
  like ASCII ones (a Cyrillic `а` in a name) get a box and a tooltip.
- **Fonts:** font ligatures (`editor.fontLigatures`, with a font such as
  Cascadia Code or Fira Code), letter spacing, and a smooth caret animation.
- **Copy with syntax highlighting:** on Windows, copied code pastes into
  Word, Outlook or OneNote with its colors.
- **Snippets** with tab stops from `snippets.json` and from language servers,
  **word completion** in files without a server and until a slow server
  answers, and **Emmet**: `Tab` expands an abbreviation such as `ul>li*3` in
  HTML, Vue, Svelte and PHP files.
- **Status bar pickers** for the language, indentation (detect and convert),
  encoding and line ending of the file. An untitled file whose text looks
  like code gets an offer to switch to that language
  (`workbench.editor.languageDetection`).
- **Links** and paths to existing files in the text open with `Ctrl+Click`;
  holding `Ctrl` underlines what a click would follow.
- **Syntax highlighting** for 68 languages from the bundled grammars, plus
  any `.sublime-syntax` file you add. A minimap sits beside the text.
- **Tabs:** drag a tab to reorder it, drop it on another group to move it, or
  drop it on the left or right third of an editor to open it side by side.
  The tab follows the pointer and the others slide apart to show where it
  lands. Right-click a tab to pin it; pinned tabs stay on the left, are
  skipped by Close Others, Close All and `Ctrl+W`, and come back after a
  restart. The tab menu also has Close to the Right, Close Saved
  (`Ctrl+K U`), Keep Open, Copy Path (`Shift+Alt+C`), Copy Relative Path
  and Reveal in Explorer. A newly opened file is a preview with
  an italic title, and the next file you open takes its tab until you edit it
  or double-click the tab. With the Wrap Tabs setting
  (`workbench.editor.wrapTabs`) on, tabs that do not fit wrap onto more
  rows instead of scrolling. `Ctrl+Tab` switches between recent files,
  `Ctrl+Shift+T` reopens a closed one, `Alt+Left` and `Alt+Right` go back
  and forward, and `Ctrl+K Ctrl+Q` returns to the last edit.
- **Split editor** right (`Ctrl+\`), down (`Ctrl+K Ctrl+\`), left or up, or
  pick a layout such as Two Rows or Grid (2x2). Drag the lines between groups
  to resize them, maximize a group with `Ctrl+K Ctrl+M`, and move between
  groups with `Ctrl+K Ctrl+Arrow`. Dropping a tab on any edge of a group
  splits that way; dropping it outside the window opens it in its own
  window. `Ctrl+Shift+N` opens a new Halo window. Lock a group (View:
  Toggle Editor Group Lock, or Lock Group on a tab's menu) and files you
  open go to another group; a lock button on the group unlocks it.
- **Merge conflicts** get a bar with Accept Current, Accept Incoming, Accept
  Both and Next, and open in the **merge editor**: Incoming, Current, an
  optional Base and an editable Result, with accept per conflict and Complete
  Merge, which saves and stages the file.
- **Diff editor:** changes open side by side, and the working tree side is
  the live file, so you can edit it there. Toggle Inline View shows one
  column with old and new line numbers instead (automatic when the editor is
  under 900 px wide), and Toggle Ignore Trim Whitespace hides changes that
  are only leading or trailing spaces. `Alt+F5` and `Shift+Alt+F5` step
  through changes. Stage, unstage or revert a single hunk or the selected
  lines. Click a change mark in the gutter to peek at the change. `F7` and
  `Shift+F7` open the **accessible diff viewer**, which lists one change at
  a time, line by line, for screen readers. Unchanged runs longer than a few
  lines are collapsed; click the caret in the gutter to show one, or use
  the toolbar button (Diff: Toggle Collapse Unchanged Regions) for all.
- **Multi-file diff:** Git: Open All Changes, Open All Changes on a commit in
  the graph, and Show Stash Changes list every changed file in one scrolling
  view. Collapse a file by its header, open its full diff or the file, or
  double-click a line to jump to it.
- **Compare** the active file with another file, the clipboard or its saved
  version. **Compare Folders...** diffs two directories and lists the
  changed and one-sided files; pick one to open its diff.
- **Bookmarks:** `Ctrl+Alt+K` toggles a bookmark on the line (shown in the
  gutter), `Ctrl+Alt+L` and `Ctrl+Alt+J` jump to the next and previous one
  across files, Bookmarks: Label names one and Bookmarks: List picks one.
  They follow edits and come back with the folder.
- **Jump to a visible word** (`Alt+J`): every word on screen gets a
  two-letter label; type it to move the cursor there, `Esc` cancels.
- **Clipboard history** (`Ctrl+K Ctrl+V`): pick one of the last 20 things
  copied or cut in an editor to paste it.
- **Macros:** `Ctrl+K Ctrl+R` starts and stops recording keystrokes and
  commands (the status bar shows it), `Ctrl+K Ctrl+P` plays them back.
- **TODO list:** Search: Find TODO and FIXME Comments lists every TODO,
  FIXME, HACK, XXX and BUG in the workspace in the Search view, grouped by
  file. In the editor those words and NOTE are highlighted inside comments,
  and comments that start with `!`, `?`, `*` or TODO get their own colour
  (Better Comments); `//` commented-out comments are struck through.
- **Spell checking** (on by default, `halo.spellCheck.enabled`, also per
  language): unknown English words get a dotted underline in Markdown and
  plain text (not in code spans, fenced code, links, HTML tags or front
  matter) and in the comments and strings of code files. Words are split at
  camelCase, snake_case and kebab-case; tokens under 4 letters, ALL-CAPS
  tokens, tokens with digits, URLs, e-mail addresses, paths and escapes such
  as `\n` are skipped. Hover a word for suggestions, or press `Ctrl+.`
  (Quick Fix, also in the editor context menu) to replace it, at every
  cursor on the same word, or add it to the user dictionary. The
  commands Toggle Spell Checking, Add Word to Dictionary and Open User
  Dictionary are in the palette. The user dictionary is
  `dictionary.txt` next to `settings.json`, one word per line, and is read
  again when saved in Halo. The word list is the `en_US` Hunspell dictionary
  from LibreOffice, expanded by `scripts/expand_hunspell.py` into
  `assets/en_US.txt` and embedded in the binary (licence in
  `assets/en_US-README.txt`); it works the same on every platform and needs
  no system spell checker. A short list of common programming terms
  (`assets/software-terms.txt`) is accepted as well.
- **Window color:** Window: Set Color... tints the title bar for the open
  folder (saved in its `.vscode/settings.json` as `peacock.color`, so
  colors set with the Peacock extension carry over).
- **Editor group zoom:** `Ctrl+K Ctrl+=` and `Ctrl+K Ctrl+-` make the text of
  the active editor group larger or smaller without zooming the window;
  View: Reset Editor Group Zoom goes back.
- Reopening a folder restores its tabs, pinned and preview tabs, active file,
  split layout and Explorer tree, even after you work in another folder or
  open it in a second window. Unsaved edits stay open when you switch
  folders.
- **Named layouts:** Layouts: Save Open Editors As... keeps the open tabs
  and splits under a name, Layouts: Switch... brings them back and
  Layouts: Delete... forgets one. They are saved per folder; files with
  unsaved changes stay open when you switch.
- **Scratch files:** Scratch: New Scratch File... opens a new file in the
  language you pick, kept per folder in Halo's settings folder so it never
  shows up in git; Scratch: Open Scratch File... lists them, newest first.
- **Vertical tabs:** the tree button on Open Editors (or View: Toggle Open
  Editors Tree) groups the open files by folder, and Show Tabs: Hide in
  Settings removes the tab strip so that list is your tabs.
- **Run configurations in a form:** Debug: Edit Configuration in a Form...
  (also the pencil in Run and Debug) and Tasks: Edit Task in a Form... add
  or change a `launch.json` configuration or `tasks.json` task through
  fields instead of JSON. Other properties are kept; comments in the file
  are not.
- **Markdown preview** (`Ctrl+Shift+V`, or `Ctrl+K V` to the side) follows
  the source as you type and scroll. Tables size their columns to the
  content and code blocks have a copy button. Drag to select text and
  `Ctrl+C` to copy it. It renders the HTML that
  READMEs use (centred images and badges, `<details>`, `<kbd>`, tables,
  `<sub>`/`<sup>`, alignment), typesets TeX math (`$...$`, `$$...$$` and
  `math` code blocks) and draws Mermaid flowcharts, sequence diagrams and
  pie charts from `mermaid` code blocks. Right-click a diagram to copy its
  source or save it as SVG.
- **Markdown editing:** completions for paths and heading anchors inside
  links, warnings for links to missing files and headings
  (`markdown.validate.enabled`), `Ctrl+V` with an image on the clipboard
  saves it as `image.png` next to the file and links it (Windows), and
  `Shift`+drop of files inserts links to them. `Enter` continues lists,
  task lists and quotes, and `Tab` / `Shift+Tab` indent list items.
  `Ctrl+B`, `Ctrl+I` and `Alt+S` toggle bold, italic and strikethrough
  (`halo.markdown.formatKeys` turns the keys off). Markdown: Format Table
  aligns a table and `Tab` moves between its cells; Markdown: Create Table
  of Contents inserts one and it is updated on save. The status bar shows a
  word count for Markdown and plain text files.
- **File icons:** every supported language and common files such as
  `Dockerfile`, `Makefile`, `Cargo.toml`, `package.json`, lock files, images,
  archives and fonts have their own coloured icon in the Explorer, tabs,
  Quick Open and Source Control.
- **Vim mode** (off by default; Toggle Vim Mode, or Settings > Text Editor):
  normal, insert, visual and visual line modes with counts, the motions
  `hjkl w b e W B E 0 ^ $ gg G f t F T ; , { } % n N * #` and
  `]f [f ]c [c ]a [a` (next and previous function, class and argument in
  files with a built-in grammar), the text objects `af if ac ic aa ia` for
  operators and visual mode, the operators
  `d c y > <` (doubled for whole lines), `x X D C s S Y p P r J ~ u .`,
  `/` and `?` search, and `:w`, `:q`, `:wq`, `:wa` and `:<line>`. The status
  bar shows the mode. Yanks also go to the clipboard; redo stays on
  `Ctrl+Y` because `Ctrl+R` opens recent files.
- **Images** (png, jpg, gif, webp, bmp, ico, svg) open in a viewer with zoom
  and pan. Binary files show a notice instead of text, and files over 20 MB
  open in a light mode without highlighting or language servers.
- **Log viewer:** files over 256 MB open in a viewer that streams them from
  disk instead of loading them, so multi-GB logs open at once. It indexes
  lines in the background, searches the whole file (smart case, Enter and
  Shift+Enter step through the matches), and **Follow** keeps the end in
  view as the file grows; a truncated or rotated file is read again. View:
  Open Active File in Log Viewer (or Log Viewer on the light mode bar)
  opens a smaller saved file the same way.
- **Hex editor:** binary files offer Open in Hex Editor, and View: Reopen
  Active File in Hex Editor opens any saved file as bytes (up to 256 MB).
  Type hex digits to overwrite bytes, or click the text column (or press
  `Tab`) to type characters; edited bytes are colored, `Ctrl+Z` undoes and
  `Ctrl+S` writes the file.
- **CSV table view:** CSV: Toggle Table View shows a `.csv`, `.tsv` or other
  delimited file as a table with a fixed header row (the delimiter is
  detected from the first line, and quoted fields may hold delimiters and
  line breaks). Click a column header to sort, numbers by value.
- **Auto save** (off by default): after a delay, on focus change or on window
  change. Saving can trim trailing whitespace and add a final newline.
- **EditorConfig** is built in: indentation, line endings, charset, trailing
  whitespace and final newline follow `.editorconfig` files.
- **Hot exit:** unsaved and untitled files come back the next time Halo
  opens. A file changed by another program reloads by itself within about a
  second. When a file you changed also changes on disk, a bar offers Compare,
  Use Disk Version and Overwrite.
- **Process Explorer** (Developer: Open Process Explorer): CPU and memory of
  Halo and every process it started (language servers, terminals, debug
  adapters, AI CLIs) as a tree, with a button to stop each one.
- **Auto update** (on by default): when Halo opens it looks for a newer
  release, checks its SHA-256, installs it in the background and uses it the
  next time Halo opens. It needs `curl` on `PATH`. Click the update item in
  the status bar (or run Restart to Update) to restart into it right away;
  Halo asks first when files are unsaved or something is still running. The
  first start after an update opens the release notes
  (`update.showReleaseNotes`; Help: Show Release Notes shows them any time).

### Language servers

Halo starts the language server of a file when you open it, if that server is
on `PATH`. Nothing is bundled and nothing is downloaded. The defaults cover
`rust-analyzer`, `pyright-langserver`, `typescript-language-server`, `gopls`,
`clangd`, `csharp-ls`, `jdtls`, `lua-language-server`, `zls` and the VS Code
JSON, HTML and CSS servers; **Settings > Languages** sets the command for each
file extension.

- **Diagnostics:** errors and warnings are underlined in the text and marked
  in the minimap, listed in the **Problems** panel (`Ctrl+Shift+M`) and
  counted in the status bar. Click a problem to go to it. The panel filters
  by text, by severity and to the active file.
- **Completion** as you type or with `Ctrl+Space`, **signature help** inside
  a call, and **hover** when the pointer rests on a name.
- **Go to Definition** (`F12` or `Ctrl+Click`), declaration, type definition
  and implementations, **Peek Definition** (`Alt+F12`) and **Find All
  References** (`Shift+F12`). Several results open a peek list with a preview
  of each place, between the lines of the file. `Alt+Left` goes back.
- **Symbol highlights:** when the caret rests on a name, the other places
  that use it in the file are highlighted.
- **Code lenses:** reference counts sit on a line above each function,
  method and type, next to the server's own lenses such as rust-analyzer's
  Run and Debug. Click a count to peek at the places, Run to run in the
  terminal, or Debug to debug a single test.
- **Rename Symbol** (`F2`) across files, **Quick Fix** and refactorings
  (`Ctrl+.`, or the lightbulb in the gutter when the line has some), and
  **Organize Imports** (`Shift+Alt+O`). Renaming or moving a file in the
  Explorer asks the language server for the import updates
  (`workspace/willRenameFiles`) and applies them to the files that need it,
  unsaved, for you to review.
- **Format Document** (`Shift+Alt+F`) and **Format Selection**
  (`Ctrl+K Ctrl+F`), with optional format on save, on paste and on type.
- **Code actions on save:** `editor.codeActionsOnSave` runs `source.fixAll`,
  `source.organizeImports` and other kinds before the file is written
  (`"explicit"`, `"always"` or `"never"`, also per language), as one undo
  step with the save. Fix All is a command too.
- **Path completion in any file:** typing `./`, `../`, `/` or `~/` in a
  string, an import, a CSS `url(` or an HTML `src`/`href` lists files and
  folders, folders first.
- **Image preview on hover:** rest the pointer on a path or link to an image
  to see it, with its pixel size and file size.
- **Python interpreter:** Python: Select Interpreter, or the status bar item
  on a Python file, picks a virtual environment, conda, pyenv or system
  Python per workspace folder. New terminals start with it active and the
  Python language servers use it. In a WSL folder terminals are not
  activated, and tasks and the debugger still run plain `python`.
- **Symbols:** `Ctrl+T` searches the workspace, the **Outline** section under
  the explorer lists the active file (it follows the caret and sorts by
  position, name or kind), and the breadcrumbs above the text show
  the path and the enclosing symbols.
- **Timeline:** the section under the outline lists the commits that changed
  the active file and the versions kept each time you saved it (**local
  history**). Click one to open its diff; a saved version can be restored.
  The file history follows renames. **Git: Show History of Selected Lines**
  narrows it to the commits that changed the selected lines (`git log -L`),
  so you can see who changed a block and when, even after it moved.
- **Semantic highlighting**, **inlay hints** for inferred types and parameter
  names, and **call** (`Shift+Alt+H`) and **type hierarchy** in the peek list.
- Server messages go to the **Output** panel, and the status bar shows what
  the servers are doing. **Restart Language Servers** is in the command list.

Each of these can be switched off under **Settings > Text Editor**.

### Explorer

- Files and folders are colored by git state: green for new, yellow for
  modified, red for deleted, gray for ignored. A file with errors is red and
  one with only warnings is yellow, in the tree, in Open Editors and on its
  tab; folders that contain it are tinted too.
- New file, new folder, rename, delete to the Recycle Bin, copy path and
  reveal in the file manager, from the right-click menu. Where there is no
  Recycle Bin (WSL folders), Halo asks before deleting permanently.
- **Find in Folder...** (`Shift+Alt+F`) opens Search limited to that folder,
  and **Open in Integrated Terminal** starts a terminal there. Reveal Active
  File in Explorer selects the open file in the tree.
- **Count Lines** opens a Markdown summary of a folder: files, lines, blank
  lines, spaces, size and a table per file type.
- `Escape` in the editor, when it has nothing else to close, moves focus to
  the current file in the Explorer, so `Delete`, `Backspace`, `F2` and the
  arrow keys act on the file.
- The Open Editors, folder, Outline and Timeline sections are resized by
  dragging the line between them; double-click the line to reset.
- Select several files (`Ctrl+Click`, `Shift+Click`), cut, copy and paste
  them, drag them to another folder, and drop files in from the operating
  system.
- **Open Editors** lists the open tabs above the tree. Type, or press
  `Ctrl+Alt+F`, to filter the tree. `files_exclude` hides files, and folder
  chains with a single child are shown on one row.
- **File nesting** (off by default) tucks related files under a parent, such
  as `Cargo.lock` under `Cargo.toml`, with VS Code's pattern syntax.
- **Multi-root workspaces:** File > Add Folder to Workspace puts several
  folders in one window, each as a root in the tree. Save the set as a
  `.code-workspace` file. Search, source control, tasks, debugging and
  language servers cover every folder, and each folder can have its own
  `.vscode/settings.json`.

### Source control

- Stage, unstage and discard changes, write a message and commit with
  `Ctrl+Enter`. Amend, or undo the last commit. Shift-click selects a range
  of files and Ctrl-click adds one, so they stage or discard together. A
  click on a changed file opens its diff in the preview tab.
- Switch or create branches, push, pull, fetch, and synchronize from the
  status bar. Merge, rebase and cherry-pick, with Continue, Abort and Skip
  while one is in progress. **Interactive rebase** to reorder, reword,
  squash, fixup, edit or drop commits.
- **Compare** any two branches, tags or commits and open each changed file's
  diff.
- **Generate a commit message** from your changes with the Claude or Codex
  CLI.
- Tags, remotes, worktrees, Clone and Initialize Repository, and a Stashes
  section with Show, Apply, Pop and Drop.
- **Blame** for the current line in the status bar, and inline on the caret
  line if you turn it on. Hover it for the full commit message and a link to
  the commit on GitHub, GitLab or Bitbucket.
- The stashes, changes, pull requests and commits sections can be minimized,
  and resized by dragging the line between them. Commits load 10 at a time
  as you scroll.
- **Commit graph** with lanes and branch labels. Click a commit to list its
  files, and a file to open its diff. Incoming and outgoing commits are shown
  before you pull or push.
- **Pull requests** through the `gh` CLI: list, create, check out, approve,
  request changes and comment. Review in Diff shows review threads on their
  lines, where you can comment, reply and resolve.
- **CI checks:** the status bar shows whether the checks of the current
  branch passed, failed or are running. Click it (GitHub: Show Checks) to
  open a run, read a job's log, re-run or cancel it; Halo tells you when CI
  finishes. Pull requests in the list show their check state too. Needs
  `gh`.
- **Links to the remote:** GitHub: Copy Permalink, Copy Link to File and
  Open File on GitHub link the current file and selected lines, or a file or
  folder from the Explorer or tab menu, on GitHub, GitLab or Bitbucket.
- **Accounts:** list and switch the GitHub accounts `gh` is signed in to.
- **Open a GitHub repository without cloning** (GitHub: Open Repository
  Without Cloning...): type `owner/name`, `owner/name@branch` or a GitHub
  URL to browse its files read-only. Files load through `gh` when you open
  them.
- Repositories nested inside the open folder are listed and can be selected.

### Terminal

- Runs PowerShell, Command Prompt, Git Bash, WSL or any shell you add as a
  profile.
- Several terminals, each of which can be split side by side. Every pane has
  its own row in the list, and the focused one is highlighted.
- `Ctrl+Click` opens a URL or a file path, at the line and column when the
  output names them. `Ctrl+F` finds in the terminal.
- **Shell integration** for PowerShell, bash and zsh marks each command with
  its exit status; `Ctrl+Up` and `Ctrl+Down` move between commands.
- **Suggestions** as you type: commands from PATH and history, subcommands
  and flags of common tools (git, cargo, npm, docker and more), and folders
  and files. `Tab` accepts, `Down` picks another, `Ctrl+Space` opens the
  list.
- **Quick fixes** on a finished command: a lightbulb (or `Ctrl+.`) offers
  `git push --set-upstream`, the command git meant for a typo, the pull
  request page after a push, or stopping the process that holds a busy port.
- **Sticky scroll** keeps the command whose output fills the terminal pinned
  to the top row; click it to scroll back to the command.
- **Images** printed as Sixel or iTerm inline images are shown in place on
  Linux and macOS.
- Rename a terminal, give it a colour, or move it into the editor area.
- Terminals come back after a restart in the same places, with their name,
  folder and the last 1000 lines of history.
- **Keep Alive** (setting `terminal_keep_alive`, off by default, needs
  Persistent Sessions) runs each new terminal in a small background process,
  so closing the window, quitting or switching folders leaves its program
  running. When the folder opens again Halo reconnects: the program, its
  screen and its scrollback (up to the Persistent Session Scrollback limit)
  are still there, and the marker line says the shell kept running. A reboot
  or signing out still ends them. Killing the terminal (the trash button,
  Kill Terminal or closing its tab) ends the background process too. One
  that no window has reconnected to for 7 days ends once its shell is idle at
  a prompt (shells without shell integration count as idle), and one whose
  saved terminal record was deleted ends within 10 minutes. If the
  background process cannot start, the terminal runs inside Halo as before
  and Halo says so once. AI panel and task terminals are not kept alive.
- **Ports** lists listening ports with their process, and the SSH port
  forwards started from the Remote view. **Output**
  (`Ctrl+Shift+U`) has a channel each for Git, language servers, debugging,
  tasks and Halo itself.

### AI panel

- `Ctrl+Alt+I` (Toggle AI Panel), or the robot button in the status bar, opens a panel with a
  **Claude** tab. It runs that CLI in the open folder when you press
  **Start session**. Nothing starts until you ask.
- The **+** button opens another session tab for **Claude**, **Codex**,
  **Gemini** or **OpenCode** and starts it. Run as many as you like side by
  side (Claude, Claude 2, ...); the x on a tab, or a middle click, closes it
  and stops its session.
- If a CLI is missing, the tab offers **Install <name> CLI**, which runs the
  official installer (Claude's install script, or `npm install -g` for the
  others) in the panel's terminal.
- **MCP servers:** AI: Configure MCP Servers, or the plug button in the
  panel, lists the servers the CLIs get. Workspace servers are saved in the
  folder's `.mcp.json`, your own in `halo.ai.mcpServers`. Claude Code, Codex
  and OpenCode receive them when Halo starts them; Gemini gets them through
  AI: Write MCP Servers to Gemini Config. Workspace servers are only passed
  in a trusted folder.
- **Add to chat:** AI: Add File to Chat and AI: Add Selection to Chat (editor,
  tab and Explorer menus) type an `@` mention of the file or lines into the
  running CLI, or the code itself when it has unsaved changes.
- **Apply in Editor:** hover a code block in the chat, or right-click it or
  a selection, for Apply in Editor, Insert at Cursor, Copy and New File.
  Apply shows the change in the editor first; `Tab` applies it and `Esc`
  discards it.
- **Inline suggestions**: `Alt+\` asks the CLI for a completion at the
  cursor and shows it as dimmed ghost text, with further lines below the
  cursor line. `Tab` accepts it, `Ctrl+Right` accepts the next word, `Esc`
  dismisses it, and typing what it shows keeps the rest. Turn on **Inline
  Suggestions** in Settings to ask after each pause in typing.
- **Next edit suggestions**: `Alt+]` asks for the next likely edit in the file
  from your recent edits. The lines to change are struck through and the new
  lines shown below them, with an arrow in the gutter; `Tab` jumps there and
  `Tab` again applies it. **Next Edit Suggestions** in Settings asks after
  each edit. Both settings are off by default because every request uses the
  CLI's quota.
- **Agent Changes**: when a session starts in a Git folder, Halo notes every
  file's content (untracked files too, without touching your index or
  stashes). Files the agent then adds, edits or deletes are listed at the top
  of the panel with A/M/D badges and line counts. Click one to open its diff,
  and **Keep** or **Undo** it per file or all at once (Undo asks first and
  sends created files to the recycle bin). Click the section's header to
  collapse it and drag its bottom edge to resize it. The palette has **Agent Changes:
  Keep All**, **Undo All**, **Show** and **Reset Baseline**.
- **Inline chat** (`Ctrl+I`, also in the editor's right-click menu) opens a
  prompt above the selected lines, or the cursor line. Describe the change and
  press `Enter`; the Claude or Codex CLI answers and the change shows in place,
  removed lines in red and new lines in green. `Ctrl+Enter` accepts it as one
  undo step, `Escape` discards it, and another prompt refines it. `Up` and
  `Down` recall earlier prompts.

### Notebooks and the Python Interactive Window

- **Jupyter notebooks:** `.ipynb` files (nbformat 4) open as a column of
  cells. Markdown cells render like the Markdown preview (double-click or
  `Enter` edits, `Escape` or running the cell renders again), code cells
  are highlighted text boxes with their execution count, a run button and
  their outputs below. Only the cells in view are laid out, and an image
  output is decoded when it first scrolls into view. Saving keeps every
  field Halo does not understand (metadata, attachments, cell ids, unknown
  output types) and writes the file the way Jupyter does, so a notebook that
  is opened and saved unchanged is byte-identical. Dirty state, save, hot
  exit, external changes and the close dialog work as for text files; the
  tab menu has Reopen as Text (and Reopen as Notebook). A notebook that is
  nbformat 3 or damaged opens as JSON text with a message.
- **Running cells:** cells run in one plain Python process per notebook,
  started with the interpreter from Python: Select Interpreter the first
  time you run something (never when you open the file), with no Jupyter or
  other package needed. Output streams as it is written, a trailing
  expression shows its value, errors show their traceback with colors, and
  `_repr_png_`, `_repr_jpeg_`, `_repr_markdown_` and `_repr_html_` (kept in
  the file, shown as its plain-text form) and matplotlib figures (drawn with
  the `Agg` backend, only when your code imported matplotlib) are captured
  too. `display(x)` adds an output. Long outputs scroll in their own box,
  with Show all output to expand it; outputs can be selected and copied.
  Run refuses in a folder that is not trusted, and for a notebook whose
  kernel language is not Python (it still opens, edits and saves).
- **Notebook commands:** Notebook: Run Cell (`Ctrl+Enter`), Run Cell and
  Select Next (`Shift+Enter`), Run All Cells, Run All Cells Above, Run Cell
  and Below, Interrupt, Restart Kernel, Restart Kernel and Run All Cells,
  Clear Cell Outputs, Clear All Outputs, Insert Cell Above, Insert Cell
  Below, Delete Cell, Move Cell Up and Down (`Alt+Up`, `Alt+Down`), Change
  Cell to Code, Change Cell to Markdown, Split Cell (`Ctrl+Shift+-`, at the
  caret), Merge Cell with Next, and Select Next and Previous Cell. A toolbar
  above the cells has the common ones and shows the interpreter and whether
  it is idle or busy. With a cell selected but not being edited, Jupyter's
  keys work: `A` and `B` insert above and below, `DD` deletes, `M` and `Y`
  change the type, `Shift+M` merges, `J`/`K` or the arrows move, `II`
  interrupts, `00` restarts, `Z` undoes and `Enter` edits. The arrow keys
  at the first or last line of a cell move to the neighbouring cell, and
  `Ctrl+F` finds in the cell sources. Cell edits go through the file's undo
  history, so `Ctrl+Z` undoes a deleted cell.
- **Python Interactive Window:** in a `.py` file, a line starting `# %%`
  starts a cell (`# %% [markdown]` makes a Markdown cell). Run Cell, Run
  Above and Run Below appear above each marker, and `Shift+Enter` in a file
  with markers runs the cell at the caret (or the selection) and moves to
  the next one. Results go to an **Interactive** tab beside the file, one
  per workspace folder: a read-only history of what was run with its
  outputs, and an input box at the bottom (`Shift+Enter` runs it) that runs
  more code in the same process. Python Interactive: Open Window, Run Cell,
  Run Cells Above, Run Cell and Below, Run Cell and Advance and Export as
  Notebook are in the command palette; the window's toolbar has Interrupt,
  Restart Kernel, Clear All Outputs and Export. Export as Notebook also
  works from a `.py` file with markers and writes an `.ipynb`.

### HTTP client

- `.http` and `.rest` files get a **Send Request** link above each request
  (`Ctrl+Alt+R` sends the one under the cursor). Requests are separated by
  `###` and support `@name = value` variables, `{{name}}`, `{{$guid}}`,
  `{{$timestamp}}`, `{{$processEnv NAME}}`, query lines starting with `?` or
  `&`, headers and a body (or `< ./file`). The response opens beside the file
  with its status, headers and pretty-printed JSON. Requests go through the
  system `curl`, so it must be on `PATH` (it ships with Windows 10 and later).

### Live Server

- **Open with Live Server** (`Alt+L Alt+O`, the Explorer and editor menus,
  or Go Live in the status bar) serves the open folder on
  `http://127.0.0.1:5500` and opens the page in your browser. Changing a file
  reloads the page; a change to CSS only swaps the styles without a reload.
  `Alt+L Alt+C` or the status bar item stops it. Settings under
  `liveServer.settings.*` set the host, port, ignored folders and whether a
  browser opens.

### Live Share

Edit the files of one folder together, in real time, with people using their
own Halo. Guests connect straight to the host: there is no server or account.

- **Host**: open a folder and run **Live Share: Start Session** (command
  palette or the **Live Share** view in the side bar). Type the name others
  see, choose whether guests can only read, and press Start. The join code is
  copied; send it to the people you invite. **Live Share: Copy Join Code**
  copies it again and **Live Share: Stop Session** ends the session and closes
  the port. The Live Share view lists who joined (with a button to follow or
  remove each one) and an activity log with every refused request.
- **Guest**: run **Live Share: Join Session**, paste the code and your name.
  The Live Share view shows the shared files; click one to open it. Save
  (`Ctrl+S`) saves on the host's disk; **Save As** writes a copy on your own
  disk. When the session ends or the connection drops, shared tabs turn
  read-only and nothing is written to your disk.
- Everyone sees the others' cursors and selections in their colour with their
  name. **Live Share: Follow Participant** (or the crosshair button in the
  view) makes your editor follow that person's file and cursor until you type
  or scroll. A status bar item shows the session while one is running.
- What is shared: text files under the host's open folder, up to the
  large-file size (`large_mb`, 20 MB by default, at most 32 MB). Files hidden by
  `files_exclude`, anything under `.git` and secret files such as `.env`,
  `.pem` or `.npmrc` are never listed or opened. A file a guest opens also
  opens as a tab on the host, and edits go through the host's normal editing,
  so undo, unsaved state and language features keep working there. Guests
  cannot run commands, tasks, terminals or settings on the host.
- **Reaching the host**: by default the host listens on 127.0.0.1 only, on a
  port the system picks, so only the same computer can join. To invite
  someone else, either tick **Share on the local network** in the start dialog
  (it listens on the address you choose, and anyone on that network who has
  the code can edit the shared files), or forward the port yourself. With SSH
  the guest runs `ssh -N -L PORT:127.0.0.1:PORT you@host-machine`, using the
  port from the code on both sides, and then uses the code unchanged. With
  another tunnel, replace the address and port in the code
  (`halo-share:ADDRESS:PORT/...`) with the tunnel's; the rest stays the same.
- Security: every session gets a fresh self-signed certificate and a random
  128-bit secret, both in the join code. The connection is TLS 1.3, and a
  guest accepts only the certificate whose SHA-256 fingerprint is in the code,
  so a tunnel or the network cannot read or change the traffic. The host then
  checks the secret (in constant time) before a guest can do anything. Every
  path a guest sends is checked against the shared folder (no `..`, absolute
  paths, drive letters, UNC paths or symbolic links out of it), every message
  has a size limit, and a guest that sends a malformed or oversized message, or
  floods, is disconnected. Treat the code like a password: anyone who has it
  can edit the shared files until you stop the session.

### Docker

- The **Docker** view in the side bar lists containers (grouped by Compose
  project), images, volumes and networks through the `docker` command (inside
  WSL for WSL folders). Start, stop, restart, pause or remove a container,
  follow its logs or open a shell in a terminal, inspect it, open a published
  port in the browser, run or pull an image and prune dangling images, or
  browse a running container's files in the Remote view. The list follows
  Docker's events while the view is showing.

### Database

- The **Database** view in the side bar lists connections found in the
  folder's `.env` files, SQLite files in the folder and connections you save.
  It drives the `psql`, `mysql`/`mariadb` and `sqlite3` command-line tools
  (inside WSL for WSL folders), so those must be installed. Nothing runs in
  an untrusted folder.
- Browse schemas, tables and columns, then Show Records, Describe or
  generate a SELECT or INSERT. `Ctrl+E Ctrl+E` runs the query under the
  cursor or the selection, and Run File runs the whole file. Results open in
  a table tab with Copy as CSV or JSON. Halo asks before running a statement
  that deletes or drops, and SQL files complete the table and column names
  of the active connection.

### Remote (SSH)

- The **Remote** view in the side bar edits files on another machine over
  SSH with nothing installed there. It uses the system `ssh` (OpenSSH, the
  Windows one even for WSL folders) and needs a POSIX `sh` on the host. It
  lists the hosts you saved and the `Host` entries in `~/.ssh/config`;
  Connect to Host also takes `user@host[:port]`.
- Halo connects with `BatchMode=yes`, so it never asks for or stores a
  password: use keys or an ssh agent. If the connection fails, Halo shows
  ssh's message and offers a terminal running `ssh <host>` where you can
  answer prompts or accept a new host key.
- Expand folders to list them, open a file to edit it in a normal tab titled
  `host:path`, and save to upload it. The upload goes to a temporary file
  that is then renamed over the original and keeps its mode. If the file
  changed on the host since it was opened, Halo asks before overwriting. A
  failed upload keeps the tab unsaved and says why.
- Right-click for New File, New Folder, Rename, Delete, Download to Local
  Folder, Upload Local File, Copy Remote Path, Open Terminal on Host (`ssh -t`
  into that folder) and Forward a Port. Every action is also a `Remote:`
  command in the palette. The search box runs `grep` on the host and streams the
  matches; click one to open it at its line.
- Forwarded ports (`ssh -N -L`, bound to 127.0.0.1) show in the Ports tab
  and stop on disconnect or exit. A dropped connection shows Reconnect; open
  tabs stay as they are, and saving while disconnected offers to reconnect.
- Names from the host that cannot be a Windows file name are listed but
  cannot be opened. Downloaded copies live in Halo's settings folder and are
  removed when their tab closes and when Halo starts.

#### Containers

- **Remote: Attach to Running Container...** lists the running containers
  (through the `docker` command, inside WSL when that is where Docker is) and
  connects one in the Remote view like an SSH host, over
  `docker exec -i <container> sh`: browse, open, save, create, rename, delete,
  download, upload, search and Open Terminal on Host (`docker exec -it -w
  <folder>`, with bash when the container has it). The container rows of the
  Docker view offer the same as Browse Files in Remote View. Container names
  are checked before they reach a command line, the container needs a POSIX
  `sh` (a Windows container or a distroless image does not work), and port
  forwarding is not offered for a running container.

### Dev Containers

- **Dev Containers: Reopen Folder in Container** runs the folder's
  `.devcontainer/devcontainer.json` (or `.devcontainer.json`, comments and
  trailing commas allowed) with the `docker` command. The build and the start
  run as visible tasks in the Terminal panel: `docker build` when there is a
  Dockerfile, then `docker run -d` with the folder bind-mounted at
  `workspaceFolder` (default `/workspaces/<folder name>`) and a label naming
  the folder, so the same container is found and reused the next time.
  `postCreateCommand` runs once, after the first start.
- While the folder is in its container, new terminals open inside it
  (`docker exec -it -w <folder>`), and the status bar names the container
  with Reopen Folder Locally and Rebuild Container. Files are edited through
  the bind mount, so the editor, search and git keep working locally.
  Rebuild Container removes the container and creates it again.
- Supported keys: `name`, `image`, `build.dockerfile` (or `dockerFile`),
  `build.context` (or `context`), `build.args`, `workspaceFolder`,
  `workspaceMount`, `mounts` (strings), `forwardPorts` (numbers, published on
  `127.0.0.1` only), `containerEnv`, `remoteUser`, `runArgs`,
  `postCreateCommand` (string or array) and `overrideCommand`. The variables
  `${localWorkspaceFolder}`, `${localWorkspaceFolderBasename}`,
  `${containerWorkspaceFolder}` and `${containerWorkspaceFolderBasename}` are
  expanded. `$schema`, `customizations`, `hostRequirements` and
  `portsAttributes` are accepted and have no effect. Any other key
  (`features`, `dockerComposeFile`, `initializeCommand`, `postStartCommand`,
  `remoteEnv`, `capAdd`...) is listed as not supported in the confirmation and
  in a notification, never silently ignored. `dockerfile` and `context` must
  stay inside the folder.
- The file comes from the repository, so Halo refuses it in a folder that is
  not trusted, and the first time for a folder (and whenever the commands it
  would run change) it shows the exact `docker` commands and asks before
  running them. It also warns when `runArgs` widens access (`--privileged`,
  `-v`, `-p`, `--network`...).

### Tunnels

- **Ports: Share a Port Publicly...**, or the share button on a row of the
  Ports tab, publishes a local port through a tunnel client you already have
  installed: `cloudflared tunnel --url http://localhost:<port>` or `devtunnel
  host -p <port> --allow-anonymous`. Halo uses the one it finds on `PATH`;
  with both, the `tunnel_client` setting picks one (automatic prefers
  cloudflared). It downloads nothing: with neither installed it says which
  to install.
- Halo always asks first, naming the port, the process listening on it and
  the command that will run, and starts nothing without that click. The
  public address is read from the client's output and listed in the Ports
  tab with Copy, Open in Browser and Stop. The client is stopped with Stop or
  when Halo exits. `devtunnel` needs `devtunnel user login` once.

### Search

The bar in the title bar (`Ctrl+P`) finds files by name. A prefix changes
what it searches:

| Prefix | Searches |
| --- | --- |
| none | Files in the open folder |
| `>` | Commands, recently used first |
| `%` | Text in files |
| `@` | Symbols in the current file |
| `#` | Symbols in the workspace, from the language servers |
| `:` | A line number |
| `edt ` | Open editors, most recently used first (`edt active ` for the active group) |
| `term ` | Open terminals, or a new one |
| `task ` | Tasks to run |
| `debug ` | Launch configurations to start debugging |
| `view ` | Views to show |
| `?` | Lists every prefix |

### Run, debug and test

- `F5` saves the file and runs it with the command set for its extension.
  With a `.vscode/launch.json` in the folder, `F5` starts the debugger
  instead and `Ctrl+F5` runs without it.
- **Debugger** for any Debug Adapter Protocol adapter on `PATH` (defaults for
  codelldb, lldb-dap, gdb, debugpy and dlv; set others in `debug_adapters`):
  breakpoints with conditions, hit counts and logpoints (`F9`), stepping
  (`F10`, `F11`, `Shift+F11`), variables, watch, call stack, and a Debug
  Console that evaluates expressions while paused. Also inline values, Run
  and Jump to Cursor, function and data breakpoints, disassembly and memory
  views, several sessions at once with compound configurations, and a
  process picker for `${command:pickProcess}`.
- **Tasks** from `.vscode/tasks.json`, plus npm, yarn, pnpm, bun and cargo
  tasks found in the folder. `Ctrl+Shift+B` runs the build task. Problem
  matchers send compiler errors to the Problems panel.
- **File watchers** run a task whenever a matching file is saved in Halo
  (Save, Save All, auto save, save after format), like JetBrains File
  Watchers. Add them in Settings under Run and Tasks, or open them with
  "Tasks: Configure File Watchers", or write them in `settings.json`:
  `"watchers": [{ "pattern": "src/**/*.rs", "task": "cargo check" }]`.
  `pattern` is a glob matched against the saved file's path relative to its
  workspace folder, `task` is the label of a task Halo lists, and
  `"enabled": false` pauses a watcher. The task runs in the background
  without taking focus or opening the panel, its output goes through the
  task's problem matcher into the Problems panel, and `${file}` is the saved
  file. A save that arrives while the task is still running starts one more
  run after it ends. Reloading a file from disk, hot-exit backups and files
  the task rewrites do not trigger watchers, and watchers do nothing in a
  folder that is not trusted. A watcher naming an unknown task says so once.
- **Testing** view for cargo, pytest, go, Jest and Vitest: run all, run
  failed, run or debug the test at the cursor, and run with coverage.

### WSL

- **Switch to WSL** in the activity bar reopens the folder in a WSL distro.
  Terminals, Run, language servers and the AI panel then run inside it, so a
  server such as `clangd` must be installed in the distro.

### Window layout

- **Zen mode** (`Ctrl+K Z`, `Esc Esc` to leave), **full screen** (`F11`) and
  a centered editor.
- **Screencast mode** ("Developer: Toggle Screencast Mode") shows the pressed
  keys and the command a shortcut runs, for demos and recordings.
- The side bar can sit on the left or right, the panel on any side, and the
  activity bar at the side, at the top of the side bar, or hidden.
- A **secondary side bar** (`Ctrl+Alt+B`) holds the AI view. "View: Move
  View..." or a drag moves the Explorer, Source Control, Testing, Outline,
  Timeline, Terminal and the other views between the side bars and the
  panel.
- **Detachable views:** right-click an activity bar icon, or run "View: Move
  View into New Window", to put the Explorer, Terminal, Problems or any other
  view in its own window. Closing the window puts the view back; detached
  windows come back after a restart.
- **Editable menus:** Settings > Appearance > Menus and Toolbars (or
  "Customize Menus and Toolbars") adds, removes and reorders the commands in
  the title bar menus, the editor context menu and the editor toolbar.
- **Context menu keys:** every right-click menu shows a key beside each item;
  press it to run the item. Settings > Workbench > Context Menu Keys turns it
  off or changes the keys.
- **Open Recent** (`Ctrl+R`, or File > Open Recent) lists the recent folders
  and files to open again.
- **Windows:** right-click the taskbar icon for recent folders, recent files
  and New Window. A recent folder opens in a new window, so the current one
  keeps its folder. Pin an item to keep it in the list.
- **macOS:** the native traffic lights sit in the title bar, and the green
  button opens a fullscreen Space.

### Accessibility

- Screen readers get names, roles and states for the trees, lists, tabs and
  buttons, and the caret line of the editor and terminal as text.
- **High Contrast Dark** and **High Contrast Light** themes, which follow
  Windows high contrast mode.
- **Audio cues** (Windows): short sounds when the cursor reaches a line with
  an error, warning, breakpoint or fold, and for inserted and removed lines
  in the accessible diff viewer. They play while a screen reader is in use,
  or always with the `accessibility.signals.*.sound` settings set to on.
- **Reduce motion** stops animations. `F6` and `Shift+F6` move between the
  editor, side bar, panel and status bar, and `Alt+F1` lists the keys for
  the part that has focus.

### Command line

```
halo [options] [paths...]
```

- `halo file.rs:12:3` opens a file at a line and column, and
  `halo --diff a b` compares two files.
- A second `halo` hands its files to the window that is already open;
  `--new-window` opens another one.
- `halo --wait file` returns when the file's tab is closed, so
  `git config core.editor "halo --wait"` works.
- `halo --help` lists every option. The Windows installer puts `halo` on
  `PATH`; on macOS and Linux run "Shell Command: Install 'halo' command in
  PATH".

### Settings and keybinds

`Ctrl+,` opens Settings, with categories on the left:

| Category | What it sets |
| --- | --- |
| Text Editor | Font family, font size, tab size, spaces or tabs, minimap, breadcrumbs, code lens, inlay hints, semantic highlighting, format on save and paste, diagnostics and the status bar counts |
| Files | Auto save |
| Appearance | Dark or light theme, every interface and syntax color for each theme, and the commands in the menus and the editor toolbar |
| Terminal | Default profile and the list of profiles |
| Run and Tasks | The run command for each file extension, named tasks, and file watchers |
| Languages | Grammars folder, file associations, language servers and their commands, and the installed languages |
| Keyboard Shortcuts | Every command with its key, grouped by category |

A search box at the top filters the settings; `@modified` lists the ones you
changed, and `@lang:rust` (a language name, id or file extension) lists the
settings you can set for that language. Settings can also live in the folder's `.vscode/settings.json`
(the Workspace tab) and in `"[language]"` blocks, and both files accept VS
Code's setting names. VS Code color themes and file icon themes can be
imported from a file or from installed VS Code extensions.

To change a key, click it in **Keyboard Shortcuts** and press the new one or
a two-step chord; the page lists the commands already on those keys. Each
binding can have a `when` clause, as in VS Code's `keybindings.json`.

**Profiles** are named sets of settings, keyboard shortcuts, snippets and
theme. Profiles: New Profile... starts one empty or from the current
settings, Profiles: Switch Profile... (or the profile name in the status bar)
switches, and Profiles: Delete Profile... moves one to the trash. Each
profile is a folder under `profiles` in the settings folder; the files of
the active one are the usual `settings.json`, `keybindings.json` and
`snippets.json`.

**Settings Sync** keeps those files, with every profile, in one secret
GitHub gist through the `gh` CLI (sign in with `gh auth login` or the
Accounts menu). Settings Sync: Upload Settings writes them; Settings Sync:
Download Settings on another machine finds the gist and replaces the local
files, keeping the old ones in `sync-backup`. A secret gist is unlisted, not
private: anyone with its link can read it, so keep tokens out of your
settings.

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

**Workspace Trust:** a folder you have not trusted opens in **Restricted
Mode** (shown in the status bar). Halo then ignores its
`.vscode/settings.json`, does not list or run its tasks (detected build
tasks included) and does not start its `launch.json` configurations, since
all of them can run code from the folder. A prompt asks once when the
folder opens; Workspaces: Manage Workspace Trust changes it later. Trusting
a folder trusts its subfolders, and folders already in your recent list
when you upgrade to 0.1.18 start out trusted.

The defaults follow VS Code:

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
| `Ctrl+K Ctrl+T` | Switch light and dark theme |
| `F5` | Run file, or start debugging |
| `Ctrl+Shift+B` | Run build task |
| `F11` | Full screen |

The sun or moon at the right end of the status bar also switches the theme.

### Limits

- Language features need a server that is installed and on `PATH` (inside
  the distro for WSL folders).
- Debug lenses work for single cargo tests; other runnables fall back to
  Run.
- The Markdown preview renders a subset of HTML and TeX, with no scripts or
  styles, and Mermaid only for flowcharts, sequence diagrams and pie charts;
  other diagram types show their source.
- Copy with syntax highlighting, pasting images and audio cues are Windows
  only.
- Call and type hierarchy list one level at a time.
- New grammars and file associations load when Halo starts.
- Debugging and testing need the adapter or test tool on `PATH`. Other
  `${command:...}` variables than the process picker are not supported.
- Imported icon themes must use SVG or PNG icons, and imported color themes
  must be JSON.
- No VS Code extensions.
- The tab and Explorer context menus cannot be edited yet; the title bar
  menus, the editor context menu and the editor toolbar can.
- Elastic tabstops fall back to fixed tabs while word wrap is on.
- Spell checking knows English (US) only, ignores capitalisation (london and
  London both pass), and skips files over the large-file size and the Source
  Control commit message box.
- `.http` files have no syntax highlighting.
- Syntax selection, motions and structural search work only in the ten
  built-in grammars, and structural search reads files from disk, so
  unsaved edits in other files are not searched. The editor's own find bar
  has no structural mode.
- Notebook cells are plain text boxes with highlighting, undo and the
  standard keys: no language server features, completion, multiple cursors
  or bracket matching, and Find in a notebook searches cell sources only.
  Cells run in a plain Python process, so there are no Jupyter kernels, no
  magics (`%` and `!` lines), no widgets and no `input()`; HTML outputs
  show their plain-text form, and an output is shown only up to 200,000
  characters (the file keeps all of it). Changing the interpreter does not
  restart a running notebook process, and the Interactive window's history
  is not saved.
- Restored terminals show their old output and start a fresh shell unless
  Keep Alive is on. Keep Alive is tested on Windows only; on Linux and macOS
  it is untested.
- Terminal images do not appear on Windows: the Windows pseudo console drops
  Sixel and iTerm image sequences before they reach Halo.
- High contrast and reduced motion follow the operating system on Windows
  only.
- Dev containers use the bind mount, so language servers, tasks, the debugger
  and git run on this computer, not in the container; only new terminals run
  inside it. Compose and `features` are not supported, Halo does not run
  `initializeCommand` or the other lifecycle commands, and a folder stays "in"
  its container only until Halo exits (reopening finds the same container).
  Attaching to a container and the Remote view need `sh` in it.
- Tunnels need `cloudflared` or `devtunnel` installed; Halo has no relay of
  its own, so there is no VS Code tunnel service.
- Live Share shares files only: no shared terminals, debugging or servers,
  and no audio. Guests get syntax highlighting but no language server
  features. Guests behind NAT need a port forward or tunnel (there is no relay
  server), a session holds at most 8 people including the host, and undo on
  any side also undoes other people's edits in that file.

## Screenshots

Click an image to view it at full size.

| | |
| :---: | :---: |
| [![Editor with the explorer on the left and a terminal below](assets/screenshot-editor.png)](assets/screenshot-editor.png)<br>**Editor** with the explorer and an integrated terminal. | [![Source control side bar with the commit box, stashes, changes and the commit graph](assets/screenshot-source-control.png)](assets/screenshot-source-control.png)<br>**Source control** with the commit box, changes and the commit graph. |
| [![Settings search for color: the color theme, the window color and a swatch for each interface and syntax color](assets/screenshot-settings.png)](assets/screenshot-settings.png)<br>**Settings** lets you change every color of a theme. | [![The same editor window in the light theme](assets/screenshot-light.png)](assets/screenshot-light.png)<br>**Light theme**, one click from the status bar. |

## Files

| What | Windows | Linux | macOS |
| --- | --- | --- | --- |
| Settings | `%APPDATA%\halo\settings.json` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| Key bindings | `%APPDATA%\halo\keybindings.json` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| Open folder, files and panels | `%APPDATA%\halo\session.json` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| User dictionary | `%APPDATA%\halo\dictionary.txt` | `~/.config/halo/` | `~/Library/Application Support/halo/` |
| Extra grammars | `%APPDATA%\halo\grammars\` | `~/.config/halo/grammars/` | `~/Library/Application Support/halo/grammars/` |

Everything on the Settings page is stored in `settings.json`, and the button
at the top right of the page opens the file. Saving it in Halo applies it.
Each entry in `keybindings.json` is
`{"key": "ctrl+k ctrl+o", "command": "openFolder"}`; it replaces the default
keys of that command, and an empty `key` removes them.

## Development

### Build

Requirements: Rust 1.85 or newer, and `git` on `PATH`.

```bash
cargo run --release
```

To build the Windows installer locally, install Inno Setup 6.3 or newer and
run this after `cargo build --release`. The result lands in `dist`.

```bash
ISCC /DAppVersion=x.y.z installer\halo.iss
```

### Releasing

Releases are built by GitHub Actions. Set `version` in `Cargo.toml`, add a
`## [x.y.z] - date` section to `CHANGELOG.md` listing the changes, commit
and push to `main`, then run `gh workflow run release.yml --ref main -f
release=true`. [release.yml](.github/workflows/release.yml) builds every
platform and, only if every build passes, creates a draft GitHub release for
`vx.y.z` with the files attached and that changelog section as its notes.
Review the draft and publish it; publishing creates the tag. Run it without
`release=true` to build without releasing. The run fails if the tag already
exists or `CHANGELOG.md` has no section for the version.

### Tests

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

### Layout

```
src/
  main.rs           window setup and test mode
  app.rs            the Halo app: panels, command dispatch, dialogs, auto save
  command.rs        commands, default keys and keybindings.json
  titlebar.rs       menus, search box and window buttons
  statusbar.rs      problems, branch, sync, position and theme switch
  explorer.rs       file tree with git colors and file operations
  kernel.rs         the Python process behind notebook cells
  editor/           buffer and edits, highlighting, tabs, groups, the view and
                    the language features drawn in it
  lsp.rs            language server processes, messages and result parsing
  search.rs         file, command, text, symbol and line search
  git.rs            git and gh calls, status, log and graph lanes
  scm.rs            source control side bar
  accounts.rs       GitHub accounts menu
  terminal.rs       terminal emulator, bottom panel and ports
  ai.rs             Claude and Codex CLI panel
  wsl.rs            WSL distros and path mapping
  settings.rs       settings.json and session.json
  settings_page.rs  the Settings page
  theme.rs          dark and light themes, custom colors and fonts
  ui.rs             shared widgets, animation helpers and the logo
installer/          Inno Setup script, macOS Info.plist and icon
assets/             icon, screenshots and the demo
scripts/            the startup measurement script and the spell word list builder
```

### Performance

The window and its chrome are drawn before the session is restored. The
explorer, the editor and the terminal show skeleton rows until the folder, the
open files and the terminals have loaded, which happens right after the window
appears; the folder check and the syntax definitions load on a background
thread. The session file is not written until the restore has finished.

Median of 5 runs per row, v0.1.8 against the v0.1.10 startup changes on top
of it, both run as `halo-ide.exe`:

| Session | Window on screen | Settled | Working set | Private bytes |
| --- | --- | --- | --- | --- |
| No folder: v0.1.8 | 458 ms | 983 ms | 107.8 MB | 131.9 MB |
| No folder: v0.1.10 | 426 ms | 956 ms | 108.0 MB | 132.5 MB |
| 5 folders, 25 tabs: v0.1.8 | 445 ms | 1252 ms | 138.0 MB | 122.0 MB |
| 5 folders, 25 tabs: v0.1.10 | 429 ms | 1048 ms | 134.8 MB | 117.6 MB |
| 20 folders, 50 tabs: v0.1.8 | 456 ms | 1654 ms | 160.8 MB | 145.2 MB |
| 20 folders, 50 tabs: v0.1.10 | 447 ms | 1166 ms | 140.8 MB | 124.8 MB |
| 20 folders, no tabs: v0.1.8 | 455 ms | 1380 ms | 109.9 MB | 113.4 MB |
| 20 folders, no tabs: v0.1.10 | 447 ms | 948 ms | 106.5 MB | 109.1 MB |

The large sessions use generated folders of about 5,000 files each, and tabs
of up to 8 MB. Run as `halo.exe`, the same v0.1.8 build took 3.8 s to show
the window and 260-300 MB private bytes, because the NVIDIA driver puts any
`halo.exe` on the discrete GPU through a game profile.

Median of 5 runs per row, v0.1.7 against v0.1.8:

| Session | Window on screen | Settled | Working set | Private bytes |
| --- | --- | --- | --- | --- |
| Folder, 2 files, terminal: v0.1.7 | 829 ms | 1355 ms | 127.0 MB | 128.4 MB |
| Folder, 2 files, terminal: v0.1.8 | 570 ms | 1149 ms | 125.6 MB | 125.7 MB |
| WSL folder, 2 files, terminal: v0.1.7 | 1011 ms | 1531 ms | 124.4 MB | 124.8 MB |
| WSL folder, 2 files, terminal: v0.1.8 | 569 ms | 1292 ms | 130.2 MB | 125.4 MB |
| No folder: v0.1.7 | 656 ms | 1177 ms | 106.7 MB | 132.0 MB |
| No folder: v0.1.8 | 577 ms | 1095 ms | 107.2 MB | 113.1 MB |

- **Window on screen:** from process start until the main window is visible
  and no longer cloaked (Halo keeps it cloaked until its first frames are
  drawn).
- **Settled:** the last moment at which Halo used more than half of one core
  over the previous 500 ms, so it includes up to 500 ms of tail after the
  work ends.
- **Memory:** working set and private bytes of `halo.exe` 10 s after start.
- With no folder there is nothing to restore, so that row moves only by
  noise, and private bytes land near 110 MB or near 130 MB from run to run
  in both builds.
- The first start after a new build is slower (1.5 to 1.9 s here) while
  Windows scans the new file; the median leaves it out.
- The features added in v0.1.8 cost no idle memory: a build with only the
  startup change measured 126.5, 130.1 and 107.0 MB working set for the
  three sessions.
- About 400 ms of every start is eframe creating the window and the OpenGL
  context, before any Halo code runs. Since v0.2.19 a plain window in the
  theme's background colour is on screen during that time, about 100 ms after
  the process starts (Windows); the figures here are for the drawn workbench.
- **Idle CPU:** in v0.2.0 Halo used 0 ms of CPU over 30 s of idle in every
  session measured (no folder, a folder with files, a terminal, the AI
  panel, source control, and a focused editor in a background window).
- These timings use test mode, which skips the check for an already running
  window. Up to v0.1.24 that check added about 2 s to a normal start on
  Windows (two 1 s connection timeouts); v0.2.0 removes the wait.

Machine: AMD Ryzen AI 9 HX 370 (12 cores), Radeon 890M (driver
32.0.21036.1002), 31.1 GB RAM, Windows 11 Home 10.0.26200, rustc 1.98.1,
`cargo build --release` (thin LTO, one codegen unit). Each run uses test mode
(`HALO_COMMANDS=none`, off screen, unfocused, default size). The folders are
small temporary git repositories with a `README.md`, `docs/notes.txt` and
`data.json`, one on the Windows drive and one under `/tmp` in Ubuntu 24.04 on
WSL 2 (already running); the session opens `docs/notes.txt` and `README.md`
with the panel showing a terminal. To repeat it, write a `session.json` for
your own test folder and run from the repository root:

```powershell
.\scripts\measure-startup.ps1 -Exe target\release\halo-ide.exe -Session C:\path\to\test-session.json -Runs 5
```

The script backs up `%APPDATA%\halo\session.json`, copies the given session
over it before each run, and puts the original back at the end.

#### Compared with VS Code

Halo uses about a thirteenth of the memory VS Code does on the same folder, measured as private working set, the figure Task Manager shows as Memory. Median of 5 runs per row after one discarded warm-up, VS Code 1.147.0 against Halo v0.2.0, each opening a small folder (`README.md`, `docs/notes.txt`, `data.json`) with no files open:

| Editor | Window on screen | Private working set | Working set | Private bytes | Processes |
| --- | --- | --- | --- | --- | --- |
| VS Code, 39 extensions | 551 ms | 1401.8 MB | 2236.5 MB | 1943.2 MB | 15 |
| VS Code, extensions disabled | 569 ms | 1233.7 MB | 2027.8 MB | 1777.5 MB | 12 |
| Halo | 475 ms | 108.6 MB | 193.1 MB | 193.7 MB | 3 |

- **Memory:** summed over every process each editor starts, 20 s after start. Working set counts shared pages (system libraries, GPU memory) once per process, so it overstates an editor made of many processes; private working set counts each page once.
- **Window on screen:** defined as above. VS Code shows its window before the workbench has finished drawing, while Halo stays cloaked until its first frames are drawn, so this column favors VS Code.
- VS Code runs with a profile of its own (`--user-data-dir`), so nothing is restored and open VS Code windows are left alone; extensions still load from `~\.vscode\extensions`. The welcome page, release notes and Workspace Trust prompt are skipped. Halo runs in test mode from an empty session.
- The Halo figures include its child processes and are taken at 20 s, so they sit above the single-process, 10 s figures in the tables above.

To repeat it, build with `cargo build --release` and run from the repository root (`-Code` points it at another `Code.exe`):

```powershell
.\scripts\compare-vscode.ps1 -Runs 5
```

#### Compared with Zed

Halo and Zed, another native editor written in Rust, come out close. Halo used about 12% less private working set (114.2 MB against 129.8 MB), the startup gap is within run-to-run noise, and Zed committed less private memory (169.6 MB against 197.6 MB). Measured the same way as the VS Code table, in a separate session, Zed 1.31.0 against the installed Halo v0.2.8 release:

| Editor | Window on screen | Private working set | Working set | Private bytes | Processes |
| --- | --- | --- | --- | --- | --- |
| Zed 1.31.0 | 405 ms | 129.8 MB | 236.8 MB | 169.6 MB | 2 |
| Halo v0.2.8 | 390 ms | 114.2 MB | 202.5 MB | 197.6 MB | 3 |

The same script measures Zed when it is installed in its default location (`-Zed` points it at another `Zed.exe`), and `-SkipVSCode` leaves VS Code out:

```powershell
.\scripts\compare-vscode.ps1 -Runs 5 -SkipVSCode
```

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md)
says how to build, test and send a change, and the
[Code of Conduct](CODE_OF_CONDUCT.md) applies to everyone taking part. Report
security problems through [SECURITY.md](SECURITY.md).

## License

MIT. The spell checker's word list is derived from the `en_US` Hunspell
dictionary (SCOWL, with its own permissive licence in
`assets/en_US-README.txt`).
