# Changelog

All notable changes to Halo are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Halo uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.3] - 2027-01-01

### Added

- The Explorer filter also finds files in folders you have not opened. The
  tree is as it was once you close the filter.
- A debug configuration with `${input:...}` or `${config:...}` asks for the
  value instead of stopping. Text, masked password and pick list inputs from
  `launch.json` work, and settings Halo can read are filled in for you.

### Fixed

- Arguments with quotes, `&` or `%` stay whole when a debugger starts a batch
  file in the terminal on Windows.

## [0.3.2] - 2027-01-01

### Security

- A workspace file needs its own trust before its settings, tasks and launch
  configurations apply, and Git, language servers, Run File, tests and
  debugging wait until the project they belong to is trusted.
- Programs are started only from the folders on your `PATH`, and unusual file,
  folder and branch names are quoted safely in Run File, Git, completions and
  remote terminals.
- The Explorer, Markdown files and terminal no longer contact other computers
  on their own because of a link.
- Text shown by programs, commits and repositories is handled more strictly in
  the terminal, the Timeline and the commit graph.
- New launch and task files always stay inside the folder you opened.
- Live Share guests who can edit can no longer open files that start programs,
  their saves no longer start checks on the host, and stalled or silent guests
  are dropped.
- Live Share stops sharing a file once it is renamed, moved, deleted or saved
  under another name.
- Freeing a port names each process first and says when it belongs to another
  user. Public tunnels end when Halo crashes.

### Fixed

- Explorer:
  - Moving, copying and replacing never overwrites a file whose name differs
    only in case, and a locked file no longer costs you the old copy.
  - Delete skips files hidden by the filter, and a missing file no longer leads
    to an offer to delete everything permanently.
  - Files dropped from the system go into the folder under the pointer, and
    items can be dragged to the root.
  - New, Rename, cut and paste keep the right item selected in slow folders,
    and the name box stays in view.
  - Open folders stay open when a workspace folder is removed or after a
    restart, and folders that cannot be read show an error.
  - File nesting no longer freezes on unusual file names.
- Git:
  - Diffs, Undo Last Commit and interactive rebase work with any Git color,
    external diff or signature setting.
  - Files in a new folder are listed one by one, so each can be staged, opened
    or discarded.
  - A failed pull names the conflict or the setting to choose, and SSH
    connections that need an answer fail with a message instead of hanging.
  - Unstaging a renamed file unstages both names, Unstage All leaves merge
    conflicts alone, and Discard works on submodules.
  - The commit message draft survives a restart, and a refused review, pull
    request or rebase opens again with your text.
  - Publish Branch and Create Pull Request work when the remote is not named
    origin.
  - Blame is right again after a pull, and the Explorer colors files of every
    open repository.
- Terminal and tasks:
  - Accepting a suggestion with several lines no longer runs it before you
    press Enter.
  - Ctrl+C, typing over a selection, copy on selection and right click work as
    expected, and full-screen programs get the mouse and more key combinations.
  - Terminals that could not be restored keep their history and say so, and a
    full disk cannot cut a saved session short.
  - Opening another folder no longer ends programs that run in Command Prompt,
    fish, SSH or a container.
  - Run File no longer types into a program that waits for input, and tasks no
    longer take the keyboard while you type.
  - The output stays on screen when a debugged program ends or a shell fails to
    start, and a task ended by a signal counts as failed.
  - Command marks, sticky scroll and Copy Last Output stay on the right lines
    after a resize, and large terminal images no longer freeze Halo.
  - Split uses the pane's own shell and folder, also in WSL and dev containers.
  - The Ports list shows IPv6 servers and every process on a port.
- Remote (SSH):
  - Edits that did not reach the host stay marked unsaved, also after a
    restart, and closing Halo waits for uploads that are still running.
  - Saves keep the owner, permissions and hard links of a file, and the Hex
    Editor saves to the host.
  - Disconnecting stops queued uploads, downloads and deletes, and says which
    did not happen.
  - Folder downloads skip what cannot be copied and list it, and very large
    folders show their first 10,000 entries.
  - Hosts from Include files show, and port forwards stay when the main
    connection drops.
- Debugging:
  - Breakpoints stay on their statement through edits, formatting, reloads and
    renames, and each debug session keeps its own state.
  - Restart saves and builds again, Stop cancels a restart, and Run Without
    Debugging no longer stops at breakpoints.
  - In `launch.json`, the `windows`, `osx` and `linux` blocks, `envFile`,
    `postDebugTask` and more variables work. A variable that Halo cannot fill
    in, such as `${input:...}`, stops the start with a message.
  - Call stacks over 50 frames and very large lists load in parts, and hovering
    `count` in `obj.count` shows that member.
  - Broken launch files and crashed debug adapters are reported.
- Notebooks:
  - Output no longer damages a notebook whose text changes while a cell runs,
    and a notebook open in two panes no longer types letters twice.
  - Undo, pasting, Find and the delete key act on the right cell.
  - Interrupt stops a long sleep, and programs a cell started end when the
    kernel restarts.
  - Progress bars stay on one line, and very large output no longer stalls the
    app.
  - Attached pictures show and survive a merge, and Open Changes shows the
    diff.
  - Each folder has its own Interactive window and Python environment.
- Live Share:
  - A guest's Save includes everything typed before it, large edits are no
    longer lost, and edits that did not reach the host stay open as an unsaved
    file.
  - Guest tabs use the file's own indentation, encoding and line endings, and
    Save All works.
  - Stop and Leave no longer freeze the window, and both sides notice within
    half a minute when the connection is dead.
  - Follow opens files nobody has shared yet, and a new session can start right
    after one ends.

## [0.3.1] - 2026-12-31

### Changed

- The source code is tidier: shared helpers replace copied code, and the
  largest files are split by job. Nothing looks or works differently.

## [0.3.0] - 2026-12-31

### Changed

- The Windows program and installer are code-signed, so Windows shows who
  published them.

## [0.2.32] - 2026-12-31

### Added

- Halo tells you when an AI session you are not looking at finishes, ends or
  needs an answer, and marks that session's tab until you open it. The taskbar
  button flashes when Halo is in the background (#118).
- Agent Changes lists the single changes in a file, each with its own Keep and
  Undo. An undo keeps every other edit in the file, and refuses a change that
  includes your own edits or no longer matches (#125).
- An AI session can run in its own Git worktree, so several agents work without
  overwriting each other. Review, merge or remove the worktree from the AI
  panel; a merge that conflicts leaves your checkout as it was (#126).
- Inline and next edit suggestions can come from a local model server such as
  llama.cpp or Ollama instead of the CLIs (#127).
- Edits in a search editor go back to the files: change, add or remove result
  lines from any number of files and press `Ctrl+S` to save them all. A file
  that changed since the search is skipped with a message, and its edits stay
  in the tab (#121).
- Import settings, keyboard shortcuts and snippets from VS Code (also Insiders,
  VSCodium and Cursor) with Preferences: Import from VS Code... Halo offers it
  on the first start of a new install, asks before it replaces anything you
  already set, and shows what was imported and what was skipped (#122).
- File history slider: drag through every commit and local save of a file
  in time order and see what each step changed. Open it with the slider button
  in the Timeline or with Go Through File History (#130).
- Git bisect: pick a good commit, a bad commit and a test command, and Halo
  finds the commit that broke it, with the progress marked in the commit graph.
  It runs in a temporary worktree, so your files and branch are not touched
  (#133).
- The worst error or warning of a line is shown as text at the end of the
  line, cut short with an ellipsis when it does not fit. Settings > Problems >
  Inline Problems turns it off (#117).
- Vim mode has text objects for words, quotes, brackets, tags and paragraphs,
  registers, marks, visual block mode (`Ctrl+V`) and `:s` with ranges and the
  flags `g`, `i`, `I`, `c`, `n` and `e`. `.` also repeats visual mode
  changes, and one undo takes back a whole insert or `c` change (#123).
- Files can be pinned to hotkeys: `Ctrl+Alt+P` pins the current file, `Alt+1`
  to `Alt+9` open the pinned files, and `Alt+0` shows the list to reorder or
  remove them. Each folder keeps its own list (#134).
- `.safetensors` and `.gguf` files open as a list of their tensors (name,
  shape, type, size) and their metadata, with a filter and sorting. Only the
  header is read, so large models open at once (#128).
- The Process Explorer shows the load and video memory of each graphics card
  and of each process that Halo started. It measures only while it is
  visible (#129).
- Profile: Open Results File tints the hot lines of `perf.data`, `perf script`
  text, collapsed stacks and `.cpuprofile` files beside the line numbers, with
  the percentages on hover. Profile: Clear Results removes them (#131).
- While a program is paused, an array, matrix or pointer can open as a table
  or a heatmap, from the Variables view, a watch, a hover or Debug: Open Array
  View. Only the visible part is loaded, and it updates at each stop (#132).
- View: Open Assembly to the Side shows the assembly of a C, C++, Rust or
  CUDA file (PTX for `.cu`) next to it and highlights the matching lines both
  ways. It compiles on this computer again at each save, with the flags from
  `compile_commands.json` when there is one (#119).
- When a file's language server is not installed, Halo offers to install it in
  the terminal, or opens its install page. It asks once per server and can be
  told not to ask again (#120).
- Notebook code cells have completion, parameter hints, hover and error
  squiggles from the Python language server; IPython magics are not reported as
  errors (#124).

### Fixed

- Bookmarks set in a second Halo window are kept when it closes.
- In Vim mode, `d3w` runs on into the next line when the first one has too few
  words (#123).
- In Vim mode, a count before `i`, `a`, `I`, `A`, `o` or `O` repeats the
  inserted text, `/` or `?` with nothing typed repeats the last search, and
  `Escape` in normal mode no longer moves focus to the Explorer (#123).
- Inline blame that does not fit ends in an ellipsis (#117).
- Comparing two files on Windows shows their plain paths, without quotes and
  doubled backslashes.

## [0.2.31] - 2026-12-27

### Changed

- On Windows with a 120 Hz or faster display, typing uses about a fifth less
  processor time and moving the mouse at least a third less. Animations and
  hover effects run at 60 to 80 frames per second there; keys, clicks, dragging
  and scrolling do not wait.
- The suggestion list opens faster in long files.
- Large Mermaid diagrams are laid out faster.

## [0.2.30] - 2026-12-27

### Security

- Opening a folder you have not trusted no longer runs Git, language servers,
  its Python environment or AI requests in it: each could run code from the
  folder. Halo asks once and turns them on when you trust the folder.
- Halo no longer starts a `claude.cmd`, `codex.cmd` or `node.cmd` that lies in
  the open folder.
- Settings Sync leaves the `env` and `headers` values of your MCP servers on
  your computer. If you synced such keys before, replace them: the old
  versions of the gist still hold them.
- The Live Server answers only to its own address and no longer serves `.env`,
  `.git` or other hidden files.
- The Markdown preview, SVG pictures and the picture hover no longer load
  pictures from other computers on the network, unless the document is on that
  same share.
- Local history keeps no copies of `.env` files and other secrets.

### Added

- Chinese, Japanese, Korean and other input methods work in the editor and the
  terminal, with the text you are composing shown at the caret.
- Chinese, Japanese, Korean, Arabic, Hebrew, Thai, Hindi and other scripts are
  drawn with the fonts of your computer. They were empty boxes before.

### Changed

- Changing a setting keeps the comments and layout of `settings.json`,
  `.vscode/settings.json` and workspace files.
- Zooming in or out is kept when you restart Halo.
- Dropping a folder on the window opens it.
- The Explorer lists a folder in the background the first time too.
- On macOS, Option with a letter types its character again; the default keys
  that used it are off there.
- On macOS and Linux, Halo started from the desktop finds the programs on your
  shell's `PATH`, such as Git, Node and language servers from Homebrew.
- In an untrusted folder, text search in Quick Open works without Git, as it
  does on a computer that has no Git.

### Fixed

Lost or changed text:

- Unsaved text is backed up two seconds after you stop typing, so a crash or
  a power cut no longer costs up to half a minute of work.
- A file that changed on disk while Halo was closed is no longer overwritten
  by your restored unsaved text without a question.
- Save All when closing now asks where to save untitled files, and Close All
  Editors asks about unsaved changes in the hex editor.
- A save that fails halfway, for example on a full disk, puts the old file
  back. Losing the connection while saving a remote file that is a symlink no
  longer cuts the file off.
- A file with mixed line endings keeps the kind it uses most. One Windows line
  ending no longer changes every line on save.
- Opening the diff of another file with the same name no longer discards
  unsaved edits, and the merge editor asks before it replaces conflicts you
  resolved by hand.
- Stage and unstage of a change act on exactly the lines shown, and keep a
  byte order mark.
- Files that still have merge conflicts are not staged, committed or
  discarded. Accepting the side that deleted a file deletes it.
- Replacing with a regular expression keeps the group when text follows its
  number, as in `$1Id`, and fills in groups when the pattern looks ahead or
  behind.
- Renaming a file from `Foo` to `foo` no longer replaces another file of that
  name on Linux.
- A folder that cannot be moved stays whole, and copying a folder goes on past
  a link that cannot be copied.
- `.mcp.json`, Gemini settings, `launch.json` and `tasks.json` files that Halo
  cannot read are left alone. Moving an MCP server to the workspace no longer
  loses it when the file cannot be written.
- Resuming an edit session that ends in merge conflicts keeps all its files
  and names the ones to resolve.
- Run Query on MySQL and MariaDB no longer runs the next statement too when a
  text contains `\'` or a `#` comment has an apostrophe.

Closing or freezing:

- Typing after a non-breaking or full-width space no longer closes Halo.
- Sorting a CSV column that contains `NaN`, opening a notebook without
  metadata, a wrong edit from a language server, and Markdown or formulas with
  thousands of nested levels no longer close Halo.
- The terminal goes on after a burst of output of exactly 64 KB, a resize
  during a keyboard selection is safe, and pictures in the terminal have a
  size limit.
- A huge file that is one long line no longer freezes the window, and a
  Mermaid diagram with more than 1,000 links shows its source.
- Uploading a file over 256 MB to a remote host shows a message instead of
  running out of memory.
- Folder links that lead back to their parent no longer make file lists
  endless.
- A notebook cell or terminal picture can no longer fill the memory: a cell
  keeps the first 10,000 lines it prints.
- Pointing at a network path printed in the terminal no longer holds up the
  window.
- When Halo cannot open its window, it says why. So does a file that cannot be
  opened while no other file is open.

Editing:

- Replace All replaces every match, not only the first 20,000.
- In Vim mode, `cw` on the last letter of a word leaves the next word alone
  and `r` followed by Enter splits the line.
- One oddly aligned line no longer changes the indent size Halo detects.
- With Virtual Space on, typing in a column reaches every line, and cursors no
  longer disappear when an edit changes nothing at their place.
- Markdown lists numbered `01.`, `02.` keep correct numbers.
- Accepting a suggestion of several lines adds no stray line endings to
  Windows files, and Join Lines puts a space between words that had a blank
  line between them.
- A format reply that arrives after a save no longer marks the file as
  unsaved again.
- A diff from the AI chat applies to a file that is not open yet.
- Tab goes from the find field to the replace field.

Terminal, tasks and tests:

- Characters typed with AltGr or Option, such as `@` and `{`, arrive once, and
  Alt with a letter no longer also types the letter.
- Windows PowerShell no longer starts with a red error on computers that do
  not allow scripts, and command marks work there.
- Debugging a Python file in a folder with spaces in its path works.
- Python tests use the interpreter you chose. On macOS and Linux, cancelling a
  test run also stops the programs it started.
- Tasks of a WSL folder run inside WSL, and its terminals open in folders with
  spaces in their path.
- The Ports list works on macOS and on a Windows that is not in English.
- Tabs in terminal output keep their columns.
- Showing the panel with Ctrl+` puts the caret in the terminal, and hiding it
  returns to the editor.

Small windows:

- In a small window the icons of the activity bar and the texts of the status
  bar no longer overlap, the panel keeps its buttons (tabs without room move
  into a menu) and the settings header fits.

Git, remote and the rest:

- Enter in the Search panel starts the search again.
- Showing Source Control puts the caret in the commit message, so what you type
  no longer lands in the terminal.
- Comparing two files that differ shows the changes and not an error, the
  timeline works for names with accents or brackets, Source Control works with
  Git older than 2.36, and a branch whose remote branch is gone can be
  published again.
- Without the developer tools, macOS no longer asks to install Git again and
  again; Halo says that Git is missing.
- Agent changes skip untracked files over 5 MB and check less often in large
  repositories.
- A pull request comment is no longer sent twice when the refresh after it
  fails.
- Language servers in a folder with spaces in its path start.
- Cancelling a database change, or letting it time out, says that the server
  may still finish it. `sqlite:///app.db` opens the database in your project,
  a missing SQLite file is an error and is not created, and running a query
  before the password no longer leaves the table list loading.
- Save All with several remote files asks about each one.
- Requests with `[ ]` or `{ }` in the address are sent as written.
- Changing a key keeps a copy of a `keybindings.json` that has comments, as
  `keybindings.json.bak`.
- One setting with a value out of range no longer resets all the others.
- Updates run from one window at a time, say so once when Halo cannot write
  to its own folder, and new windows start the updated version.
- Files whose names are not valid UTF-8 open from the command line on Linux.
- A drive such as `D:\` opens from the taskbar list and the Explorer menu.

## [0.2.29] - 2026-12-26

### Changed

- Replace All in Files works through the files a few at a time and shows its
  progress, so the window no longer freezes on a large search.
- The Explorer reads folder changes in the background, so slow drives and WSL
  no longer hold up the window.
- Running tasks, the debug console, Live Server without a browser and lines of
  many thousand characters take much less of the processor.
- Comparing two large files with little in common is much faster. Parts that
  differ too much are shown as one change.

### Fixed

- "Output: Show Output Channels..." froze Halo.
- Halo closed at once when most of a large file was deleted in a side-by-side
  diff.
- Pressing `Ctrl+Enter` twice in Source Control could also commit files that
  were not staged. A message typed while a commit runs is now kept.
- Discarding new and changed files together works, and names such as
  `[id].txt` no longer match other files. Large selections can be staged,
  unstaged and discarded.
- Quick Open and Find in Files list files whose names have accents or other
  characters outside English.
- When unsaved text cannot be backed up, Halo says so and asks before it
  closes.
- Changing a setting no longer overwrites a settings or workspace file that
  Halo cannot read, or edits made to it elsewhere.
- Replace All leaves files alone that are not valid UTF-8, saving to Western
  (ISO 8859-1) names a character it cannot hold and no longer writes `?`, and
  a file you opened with another encoding keeps it when it changes on disk.
- Rename Symbol does nothing when the text changed before the language server
  answered, so it no longer edits the wrong place.
- Line numbers match the language server and Git in files with form feeds or
  Unicode line separators.
- Pressing `F5` again no longer starts a second copy of the same debug session.
- Saving a remote file twice quickly no longer reports a false conflict, and a
  wrong database password is asked for again.
- Test runs no longer lose a message now and then, and the test output follows
  the folder you switch to.

## [0.2.28] - 2026-12-26

### Changed

- Typing takes about a quarter less of the processor: Halo draws fewer frames
  for each key and keeps the lines that did not change.

## [0.2.27] - 2026-12-25

### Changed

- Typing and scrolling in large files take less of the processor. In a file of
  94,000 lines a key press costs about a third of what it did, because Halo
  goes over only the lines you edited.
- A terminal that prints while the panel is closed takes about 4% of one
  processor core, down from 58%. A busy terminal on screen also takes less of
  the processor and the graphics card.
- Language servers that support it get only the lines you edited, not the whole
  file after each change.

### Fixed

- Opening a Rust project with many errors no longer fills several gigabytes of
  memory while cargo check runs.
- A task that ends at once keeps the last lines of its output, and the Problems
  panel gets the errors in them.
- Reading `.env` files for database connections no longer holds up the window
  when a folder is on WSL or a slow network drive.
- Suggestions no longer list the word you are typing as a suggestion for
  itself. When the language server has nothing to offer, or there is none, the
  list has the other words of the file and now the language's keywords too, so
  `flo` offers `float`.

## [0.2.26] - 2026-12-25

### Added

- Right-click a line that is already staged and choose Unstage Selected Lines.
  `Ctrl+K Ctrl+Alt+S` stages the selected lines, or unstages them when they
  are all staged (#109).

### Fixed

- Reference counts above functions stay in place while you type. They update
  once, about 3 seconds after an edit, with one shimmer through the text
  (#108).

## [0.2.25] - 2026-12-23

### Added

- Commit single lines: right-click a changed line, or select several, and
  choose Commit Selected Lines. It stages only those lines and opens the
  commit message box. Stage, Revert and Unstage Selected Lines are in the same
  menu, and the diff toolbar shows them without a selection too (#104).
- Right-click an underlined word to add it to the dictionary, or a word you
  added to remove it again. Remove Word from Dictionary is also in the command
  palette (#105).

### Changed

- Add Word to Dictionary takes the underlined part of a camelCase or
  snake_case name, not the whole name (#105).

### Fixed

- Text no longer jumps sideways while you type in a line with inlay hints or a
  color swatch. Hints move with the code, and hints left of the caret change
  only after the caret leaves the line (#106).
- Inlay hints show near the end of a file, and in short files, with servers
  that reject a range past the last line, such as rust-analyzer.
- The view no longer moves up or down when reference counts appear or
  disappear above the line you are editing, or when you type near the top or
  bottom edge (#106).
- A hover card no longer covers the right-click menu of the editor (#105).
- Staging one line of a change from the editor works when another line of the
  same change is already staged (#104).

## [0.2.24] - 2026-12-23

### Added

- Suggestions learn from you: names you accept more often in a language are
  listed above the others that match what you type (#102).

### Fixed

- Accepting a suggestion no longer doubles a closing `>`, quote or bracket
  that already follows the caret, such as `#include <stdexcept>>`, and a
  function accepted in front of `(` no longer adds a second pair (#101).
- C, C++ and CUDA: constants and functions just added to a header show up in
  the suggestions of the files that include it. Saving a header now tells
  every running `clangd`, and an open list is refreshed when the server has
  read the file again (#101).

## [0.2.23] - 2026-12-23

### Fixed

- Starting Halo with a file, for example by double-clicking one, no longer
  wipes the tabs, splits and Explorer state of the folder that was open last.
  The folder now comes back as you left it, with the file opened beside its
  other tabs (#99).
- Explorer folders stay expanded when an agent, a branch switch or a build
  deletes them and writes them again, or when a WSL or network folder does not
  answer for a moment (#99).
- The layout is also saved when Halo loses focus, so shutting the computer down
  with Halo in the background or minimized no longer loses the latest changes
  (#99).
- The session file is replaced in one step. Before, a shutdown or a second
  window at the wrong moment could leave it half written, which reset every
  folder's layout (#99).
- A window left idle on a folder no longer overwrites the newer layout another
  window saved for the same folder (#99).

## [0.2.22] - 2026-12-21

### Changed

- Halo uses less memory: the font atlas no longer grows with the largest
  texture the graphics card supports, and the maths font is held once.
- On Windows, Halo gives unused memory back to the system 10 seconds after it
  starts and 10 seconds after its window goes to the background. The first
  moments after returning to it read that memory back in.
- The blinking caret, in the editor and the terminal, redraws the window only
  while it fades. Pop-up notifications redraw it less often as well.
- On Windows, Source Control runs `git status` after a file in the folder has
  changed, and otherwise every 10 seconds, not once a second. Folders in WSL
  and on network shares are still checked as before.

### Fixed

- Halo could redraw nonstop after a start, using most of a processor core,
  when its last save happened while a list or an editor was scrolling. It
  lasted as long as the earlier session had been open.

## [0.2.21] - 2026-12-21

### Changed

- Change marks in the gutter follow the text as you type, instead of waiting
  for a save and a round of Git commands (#96).
- Source Control notices changes made outside Halo, or by an agent in the AI
  panel, within about a second or two while the window is in use, without a
  refresh (#96).
- Staging, unstaging and committing move the rows at once, and several files
  can be staged in a row without waiting for the first. The list of changes no
  longer waits for the commit list and the stashes to load (#96).
- Git in WSL folders runs in shells that stay open, so a command no longer
  pays for starting `wsl.exe` each time (#96).

### Fixed

- Terminal: `Down` moves the caret to the end of the typed command when there
  is no newer command to go to (#97).
- Terminal: `Ctrl+A` selects the typed command. Typing, `Backspace` and
  `Ctrl+X` then replace, delete or cut it, and a second `Ctrl+A` selects the
  whole terminal (#97).
- Terminal: `Ctrl+C` with the caret inside a command no longer prints `^C`
  over the rest of it; the command stays whole and the prompt starts on a new
  line (#97).

## [0.2.20] - 2026-12-20

### Fixed

- Squiggles, suggestions and colours from `clangd` in CUDA files in WSL now
  arrive in about 0.1 s instead of 2 to 3 s. Language servers in WSL run
  without the Windows folders on `PATH`, which `clangd` searched for a CUDA
  install on every parse (#89, #87).
- CUDA files (`.cu`, `.cuh`) are coloured as C++ as you type, and use
  `clangd` by default. Before, keywords stayed plain until the language
  server sent its colours (#91).
- Suggestions: the list no longer opens with the words of the file while the
  language server is still answering, so accepting an item always inserts
  the server's version, such as `static_cast<>()` with its placeholders
  (#92). An answer the server marks incomplete that arrives after you typed
  more is asked for again instead of opening a list that closes at once
  (#94).
- Revert Change keeps a removed block above the function that follows it.
  Diffs now line up lines that appear once in both versions first, so a
  blank line added at the top of a function is no longer matched with the
  blank line after a deleted function, which made the change swallow the
  function's first line (#93).
- The title-bar search has more room around the text, which is centred in
  the field, and its results list shows up to 28 rows (#90).
- Startup on Windows: the background-coloured window stays until the
  workbench has drawn a few frames, so there is no gap between the two.

## [0.2.19] - 2026-12-20

### Fixed

- Startup on Windows: a window in the theme's background colour is on screen
  about 0.1 s after Halo starts, and the workbench replaces it once its first
  frames are drawn. Before, nothing was on screen for about half a second
  while the graphics driver loaded, and for as long as WSL took to start when
  the folder being opened is in WSL (#86).
- A WSL or network path opened from Explorer, the jump list or the command
  line is no longer looked up on disk before the window is created, so a
  stopped WSL does not hold the window back (#86).
- Suggestions: when the language server has not answered 0.15 s after you
  start typing a word, the list opens with the words of the file, and the
  server's suggestions replace them when they arrive. Before, nothing showed
  until a slow server answered (#87).
- Language servers: requests made for text that has since changed are
  cancelled, so a slow server is not kept working on old versions of the
  file. clangd needs about 2 s for each parse of a CUDA file, so member
  suggestions after `.` and squiggles in those files still take that long
  (#87).

## [0.2.18] - 2026-12-14

### Added

- Live Share: edit the files of one folder together in real time. Start a
  session from the command palette or the Live Share view, send the join
  code, and guests see the shared files, each other's cursors and
  selections, and can follow a participant. Guests connect straight to the
  host over TLS 1.3 pinned to the certificate in the code; there is no
  server or account. The host listens on this computer only unless you
  choose to share on the local network, and can make guests read-only or
  remove them (#7).

## [0.2.17] - 2026-12-14

### Added

- Notebooks: `.ipynb` files open as cells with Markdown, code and saved
  outputs (text, errors, images). Run cells with `Ctrl+Enter` or
  `Shift+Enter` in a plain Python process of the selected interpreter,
  interrupt or restart it, and add, move, split, merge and convert cells.
  Saving keeps the Jupyter file format, and Reopen as Text shows the JSON.
  Cells do not run in Restricted Mode (#9).
- Python Interactive Window: `# %%` cells in a Python file get Run Cell,
  Run Above and Run Below rows, `Shift+Enter` runs the cell or selection
  in a window beside the file, and the session can be exported as a
  notebook (#9).

## [0.2.16] - 2026-12-14

### Added

- Remote (SSH): the Remote view edits files on another machine over the
  system `ssh`, with nothing installed on the host. Browse, open, save,
  create, rename, delete, download, upload and search, open a terminal on
  the host and forward ports. Halo never asks for or stores a password:
  use keys or an ssh agent (#16).
- Remote: Attach to Running Container browses and edits files inside a
  running Docker container the same way (#8).
- Dev Containers: Reopen Folder in Container builds and starts the
  folder's `devcontainer.json` with `docker`, opens new terminals inside
  the container and shows the exact commands for confirmation first. It
  is refused in an untrusted folder (#8).
- Ports: Share a Port Publicly publishes a local port through an installed
  `cloudflared` or `devtunnel`, always after a confirmation (#8).

## [0.2.15] - 2026-12-14

### Added

- Syntax selection and motion in Rust, Python, JavaScript, TypeScript, Go,
  C, C++, Java, C# and JSON files: select the parent (`Alt+O`), first child
  (`Alt+I`), next (`Alt+N`) and previous (`Alt+P`) syntax node, go or
  select to the next or previous function, class, parameter and comment,
  and use the same nodes as Vim text objects. Expand and Shrink Selection
  follow syntax nodes in these files (#17).
- Structural search and replace in Find in Files: a code pattern with
  `$NAME` for one syntax node and `$$$NAME` for several, so `foo($$$ARGS)`
  replaced by `bar($$$ARGS)` renames every call of `foo` (#17).
- Terminal Keep Alive (`terminal_keep_alive`, off by default): terminals
  run in a small background process, so closing Halo leaves their programs
  running and the next start reconnects to them with their screen and
  scrollback. Tested on Windows only (#15).

### Fixed

- An update no longer fails while an older version of Halo is still
  running.

## [0.2.14] - 2026-12-14

### Added

- Spell checking, on by default: unknown English words get a dotted
  underline in Markdown and plain text and in the comments and strings of
  code. Hover a word or press `Ctrl+.` for suggestions, or add it to the
  user dictionary. The word list is built in, so no system spell checker is
  needed; `halo.spellCheck.enabled` turns it off (#14).
- File watchers run a task whenever a matching file is saved, in the
  background and through the task's problem matcher. Add them in Settings
  under Run and Tasks or with "Tasks: Configure File Watchers" (#19).
- Edit Sessions carry uncommitted work to another machine through the
  Settings Sync gist: "Edit Sessions: Store Working Changes" saves tracked
  and untracked changes, and "Edit Sessions: Resume Latest Changes" checks
  and applies them on the other machine (#13).

### Fixed

- A task that runs in the background, without revealing its terminal, no
  longer switches the active terminal.

## [0.2.13] - 2026-12-11

### Changed

- Hover popups show the language server's answer as formatted Markdown:
  signatures in the editor font with syntax colours, documentation with
  real bold, code, lists and links, and problems first, without raw `---`
  lines or stray markup (#67).
- Markdown preview tabs have an eye icon in the tab strip and in Open
  Editors, so they no longer look like the Markdown file itself (#79).
- Interface text uses one type scale of 11, 12, 13, 15 and 18 px instead of
  half-pixel steps in between (#76).

### Fixed

- New Window from the taskbar menu opens an empty window when no Halo
  window is open, instead of the last folder (#72).
- In the Markdown preview a double click selects a word and dragging with
  the button still held extends the selection by words; Ctrl+double-click
  still jumps to the source. The mouse wheel scrolls during a selection drag
  in files and previews, and dragging past the top or bottom edge of a
  preview scrolls it (#78).
- Notification action buttons have an accessible name and a focus ring
  (#73).
- Find in Files lays out only the result rows in view, so thousands of
  results no longer slow every frame (#74).
- The window close button's hover red has enough contrast with its white
  icon in every theme (#75).
- Dim text and syntax colours are readable on hovered and selected rows in
  the built-in themes: the Dark selection is a deeper blue and dim text and
  comments are a little lighter (#77).

## [0.2.12] - 2026-12-09

### Added

- Screencast mode for demos and recordings: "Developer: Toggle Screencast
  Mode" shows each pressed key near the bottom of the window, and the name
  of the command when the keys are a shortcut (#11).
- An untitled file whose text looks like code gets an offer to switch to
  that language. The guess covers Python, Rust, Go, Java, C#, C, C++,
  JavaScript, PHP, Ruby, shell, SQL, CSS, HTML, XML, YAML, JSON and Markdown,
  and `workbench.editor.languageDetection` turns it off (#12).

### Changed

- In Source Control a file moves between Changes and Staged Changes the
  moment its + or - button is clicked, instead of after Git answers. A click
  on a changed file opens its diff in the preview tab, so looking through
  several files no longer leaves a tab for each (#69).
- Text that does not fit its row ends in an ellipsis and shows whole in a
  tooltip, instead of being cut off at the border. This covers the Explorer,
  Open Editors, Outline, Source Control, Search, Testing, Run and Debug,
  Docker, Database, Problems, Output, the terminal list, Quick Open and the
  command list, completion and peek lists, and diff and table headers (#70).

### Fixed

- The commit button row in Source Control no longer runs past the side bar,
  which cut off the status letters and header buttons below it. The fields
  of the Search view end as far from the right edge as they start from the
  left, and the filter and form fields of the Problems, Output, Debug,
  Profiles and MCP views have the same inner padding as the other fields
  (#68).

## [0.2.11] - 2026-12-07

### Fixed

- A file changed outside Halo, for example by an AI session or a tool in WSL,
  is reloaded in its open tab within about a second when it has no unsaved
  edits. Before, it stayed stale until a Git action in Halo or a restart
  (#64).
- Text in the Markdown preview can be selected by dragging, across
  paragraphs, tables and code blocks, and copied with `Ctrl+C` (#65).

## [0.2.10] - 2026-12-05

### Added

- The AI panel holds several sessions at once. The + button opens another
  tab for Claude, Codex, Gemini or OpenCode (Claude 2, Codex, ...) and starts
  it; the x on a tab or a middle click closes it (#58).
- Folders under Recent on the home screen change color and underline on
  hover (#59).

### Changed

- A recent folder picked from the taskbar icon's right-click menu opens in a
  new window instead of replacing the folder of the open one (#62).

### Fixed

- Dragging a terminal selection above or below the terminal scrolls it, so
  the selection keeps growing, and the mouse wheel during a selection no
  longer clears it (#57).
- Opening another folder always starts a new terminal in that folder, even
  when a terminal running a command is kept (#60).
- The release notes tab after an update opens beside the open tabs instead of
  taking the place of the preview tab (#61).

## [0.2.9] - 2026-12-05

### Added

- The AI panel shows an animated orb while a session starts, until the CLI
  draws its first output. The orb is a port of the MIT "searching" orb from
  thinking-orbs (libraries.dev/orbs) (#52).
- `Ctrl+Alt+I` toggles the AI panel (#53).
- Source Control: Shift-click selects a range of files and Ctrl-click adds
  or removes one. Stage, Unstage and Discard on a selected row act on every
  selected file (#54).
- Explorer: Count Lines in the right-click menu writes a Markdown summary of
  the folder (files, lines, code and blank lines, spaces and tabs,
  characters, size, a table per file type and the largest files) and opens
  it in the Markdown preview. It counts the files Git does not ignore (#55).

### Fixed

- Opening a folder with File > Open Folder closes idle terminals and brings
  back the new folder's saved terminals, so new shells start in the new
  folder. Terminals running a command and tasks keep running (#51).
- Errors and warnings show sooner: Halo asks language servers that support
  pull diagnostics for them right after each change, beside the ones the
  server pushes (#26).

## [0.2.8] - 2026-11-30

### Added

- A Database view in the side bar. It lists connections from the folder's
  `.env` files, SQLite files in the folder and connections you save, and
  runs queries through the `psql`, `mysql`/`mariadb` and `sqlite3`
  command-line tools. Browse tables and columns, run the query under the
  cursor with `Ctrl+E Ctrl+E`, and see results in a table tab with Copy as
  CSV or JSON. Halo asks before a statement that deletes or drops, and SQL
  files complete table and column names (#33).
- Clicking the update item in the status bar, or Restart to Update,
  restarts Halo into the installed update. Halo asks first when files are
  unsaved or an AI session, task, debug session or terminal command is
  running (#47).
- The first start after an update opens the release notes for the new
  versions. Help: Show Release Notes opens them any time, and
  `update.showReleaseNotes` turns the tab off (#48).
- The Agent Changes section in the AI panel collapses from its header and
  resizes by dragging its bottom edge; double-click the edge to reset. Halo
  remembers both between sessions (#46).

### Changed

- The AI panel button moved from the editor toolbar to the status bar, left
  of the theme button (#45).

### Fixed

- Searching settings for `@lang:rust` lists every setting that can be set
  for that language, instead of only the ones already overridden. The
  filter accepts a language name, id or file extension in any casing, and
  an unknown language says so (#49).

## [0.2.7] - 2026-11-29

### Added

- The AI panel has an MCP server manager (AI: Configure MCP Servers, or the
  plug button). Servers are saved in the folder's `.mcp.json` or in your
  user settings, and Claude Code, Codex and OpenCode get them when Halo
  starts them; Gemini gets them through AI: Write MCP Servers to Gemini
  Config (#41).
- Add a file or the selected lines to the AI chat from the editor, tab or
  Explorer menu: Halo types an `@` mention, or the code itself for unsaved
  changes, into the running CLI (#41).
- Code blocks in the AI chat get Apply in Editor, Insert at Cursor, Copy and
  New File. Apply shows the change in the editor first; `Tab` applies it
  (#41).

## [0.2.6] - 2026-11-29

### Added

- Markdown files get list continuation on Enter, Tab and Shift+Tab to indent
  list items, `Ctrl+B` / `Ctrl+I` / `Alt+S` to toggle bold, italic and
  strikethrough, a table formatter with Tab between cells, and Create and
  Update Table of Contents, updated on save (#29).
- The status bar shows a word count for Markdown and plain text files; click
  it for characters and reading time (#29).
- The Markdown preview renders the HTML that READMEs use (centred images and
  badges, `<details>`, `<kbd>`, tables, alignment) and typesets TeX math in
  `$...$`, `$$...$$` and `math` code blocks (#30).
- The Markdown preview draws Mermaid flowcharts, sequence diagrams and pie
  charts, with Copy Source and Save as SVG on right-click. Other diagram
  types show their source (#30).
- Every supported language and common files such as Dockerfile, Makefile,
  Cargo.toml, package.json, lock files, images, archives and fonts have
  their own coloured file icon (#23).

## [0.2.5] - 2026-11-29

### Added

- Live Server: Open with Live Server (`Alt+L Alt+O`, the Explorer and editor
  menus, or Go Live in the status bar) serves your folder on localhost and
  opens the page in your browser. Changing a file reloads the page, and
  CSS-only changes update the styles without a reload (#31).
- A Docker view in the side bar lists containers (grouped by Compose
  project), images, volumes and networks. Start, stop, restart, pause,
  remove, follow logs, open a shell, inspect, open published ports in the
  browser, run and pull images, and prune dangling images. It uses the
  `docker` command, inside WSL for WSL folders (#32).
- GitHub: Copy Permalink, Copy Link to File and Open File on GitHub link the
  current file and selected lines, or a file or folder from the Explorer or
  tab menu, on GitHub, GitLab or Bitbucket, and say when the commit has not
  been pushed yet (#27).
- The status bar shows the CI checks of the current branch. Click it or run
  GitHub: Show Checks to open a run, read a job's log, re-run or cancel it,
  and get a notification when CI finishes. Pull requests in Source Control
  show their check state too (#28).

## [0.2.4] - 2026-11-29

### Added

- `editor.codeActionsOnSave`: organize imports, fix all and other code
  actions run before a file is saved, as one undo step with the save. Set
  each kind to `"explicit"`, `"always"` or `"never"`, also per language. New
  Fix All command (#24).
- The diff editor's inline view shows old and new line numbers and `+`/`-`
  marks, and a diff editor narrower than 900 px switches to it by itself
  (`diffEditor.useInlineViewWhenSpaceIsLimited`). Toggle Inline View now
  saves the Side by Side setting (#25).
- Toggle Ignore Trim Whitespace in the diff editor (button, command and
  `diffEditor.ignoreTrimWhitespace`, off by default): lines that differ only
  in leading or trailing spaces are not shown as changes, and staging still
  stages the real text (#25).
- TODO, FIXME, HACK, BUG, XXX and NOTE are highlighted inside comments, and
  comments that start with `!`, `?`, `*` or TODO get their own colour;
  commented-out `//` comments are struck through. Both can be turned off in
  Settings (#34).
- Resting the pointer on a path or link to an image shows the image, with
  its pixel size and file size, in the hover (#35).
- Path completion works in any file: typing `./`, `../`, `/` or `~/` in a
  string, an import, a CSS `url(` or an HTML `src`/`href` lists files and
  folders, folders first (#36).
- Python: Select Interpreter and a status bar item pick a virtual
  environment, conda, pyenv or system Python per workspace folder. New
  terminals start with it active and Python language servers use it (#37).

### Fixed

- Search: Find TODO and FIXME Comments found nothing; it lists them again.
- Staging one hunk in the diff editor no longer depends on the rest of the
  working file: it stages only that hunk's text.

## [0.2.3] - 2026-11-29

### Added

- Editor tabs have Close to the Right, Close Saved, Keep Open, Copy Relative
  Path and Reveal in Explorer in their right-click menu, with matching
  commands: Close Saved is `Ctrl+K U`, Copy Path of the active file is
  `Shift+Alt+C` and Copy Relative Path is `Ctrl+K Ctrl+Shift+C` (#38).
- The Explorer's right-click menu has Find in Folder... (`Shift+Alt+F`),
  which opens Search limited to that folder, and Open in Integrated Terminal.
  Reveal Active File in Explorer selects the open file in the tree (#39).
- Quick Open has new prefixes: `edt` (open editors), `term` (terminals),
  `task` (run a task), `debug` (start a launch configuration), `view` (show a
  view) and `?` (lists every prefix) (#40).
- Commands you ran recently come first in the command palette and are
  remembered after a restart (#40).

### Fixed

- Each folder remembers its open editors, pinned and preview tabs, splits and
  expanded Explorer folders whichever way you open it again, including in a
  second window. Two windows on different folders no longer overwrite each
  other's saved state (#22).
- Opening a folder from the taskbar jump list or the command line no longer
  shows the Welcome page first and then loads the folder's grammars on the
  interface thread: they load in the background, as on a normal start (#21).

## [0.2.2] - 2026-11-27

### Added

- Right-click menus show a key beside each item; press it to run the item.
  Turn it off or change the keys in Settings > Workbench > Context Menu Keys.
- Pressing Escape in the editor, when it has nothing else to close or cancel,
  moves keyboard focus to the Explorer with the current file selected, so
  Delete, Backspace, F2 and the arrow keys act on the file (#20).
- In the Explorer, Backspace deletes the selected files just like Delete.

### Fixed

- Double-clicking and dragging without releasing selects the word and extends
  word by word; triple-click and drag selects whole lines. Works in the
  editor, the diff and merge views, and word by word in the terminal.

## [0.2.1] - 2026-11-27

### Fixed

- Opening files in a WSL folder no longer starts a new language server for
  every file: they share one, so the status bar lists each server once.
- The mouse wheel scrolls in terminal programs that capture the mouse, such
  as the AI panel's chats, where it did nothing before.

## [0.2.0] - 2026-11-26

### Fixed

- Halo starts about 2 seconds faster on Windows: checking for an already
  running window no longer waits on a dead connection.
- The editor caret and the terminal cursor no longer blink while Halo's
  window is in the background, so an idle background window uses no CPU (it
  used about 8% of one core for 30 seconds after the last keystroke).
- A task or terminal on Windows sometimes never reported its exit when its
  command finished right away, most often on a busy machine.

### Changed

- Restored tabs show highlighted text about 90 ms sooner: the active tab's
  grammar loads on the startup thread instead of in the first editor frame.

### Added

- macOS releases ship as a `.dmg` with `Halo.app` (drag to Applications).
  The app is ad-hoc signed; the `.tar.gz` is still published for auto
  update.
- The release workflow can code-sign the Windows files; this release is not
  signed yet. Once the running Halo is signed, the updater only installs a
  download signed by the same publisher.
- Each release includes `SHA256SUMS.txt` with the checksum of every file.
- Halo writes a crash log (the 5 newest are kept in the settings folder
  under `crashes`) and offers to open it the next time it starts.

## [0.1.24] - 2026-11-26

### Fixed

- Editing a numbered line in a Search Editor so non-ASCII text follows the
  line number no longer crashes, and the merge editor's padding rows can't
  underflow.

## [0.1.23] - 2026-11-25

### Fixed

- Scrolling in the references list, selecting a result and opening it now
  work without crashing the editor (#3, #5).
- Saving a WSL file held open by a Windows memory mapping now retries
  inside its Linux distribution. A timestamp-only change no longer raises
  a disk conflict when the saved bytes still match.
- Settings search handles non-ASCII queries, and the large-file viewer can
  render in a split shorter than its scrollbar thumb.

### Changed

- Reopening a folder restores its tabs, active file, splits and Explorer
  tree after visiting other folders or restarting Halo (#4).

## [0.1.22] - 2026-11-25

Checked with unit tests, clippy and a request through curl to a local test
server. Not yet looked at on screen: elastic tabstops, mark styles, the
menus editor in Settings and detached view windows.

### Added

- **Rewrap Comment / Text** (`Alt+Q`, Edit menu): hard-wraps the comment,
  Markdown or plain text paragraph under each cursor, or the selected lines,
  to the first ruler or `editor.wordWrapColumn`. Line comment prefixes,
  ` * ` block comment lines, `>` quotes and list item indents are kept.
- **Hide secrets on screen** (`halo.hideSecrets`, on by default, Toggle Hide
  Secrets on Screen in the View menu): values in `.env`, `.env.*`, `.npmrc`,
  `.pypirc`, `.netrc`, `.git-credentials`, `credentials`, `*.pem` and `*.key`
  files show as dots until a cursor or selection touches their line. Copy,
  search and save still use the real text. The minimap, sticky scroll,
  hovers, peeks, search results and diffs are masked too.
- **Mark styles:** Mark All Occurrences with Style 1 to 5 highlights a word
  (whole word, case sensitive) or the selected text everywhere in the file,
  in the editor, the minimap and the scroll bar. Clear one style, the mark
  at the cursor or all marks. Marks are saved per file in the session.
  Available from Edit > Mark Style, the editor context menu and the palette.
- **Elastic tabstops** (`editor.elasticTabstops`, off by default, Toggle
  Elastic Tabstops): tab separated cells on neighbouring lines line up in
  columns, measured with the editor font, so it works with proportional
  fonts. Indent tabs keep their width. Off while word wrap is on.
- **HTTP client:** `.http` and `.rest` files show **Send Request** above each
  request; `Ctrl+Alt+R` (Rest Client: Send Request) sends the one under the
  cursor, and Rerun Last Request and Cancel Request are in the Run menu. The
  REST Client and JetBrains syntax subset is supported: `###` separators,
  `@name = value` variables, `{{name}}`, `{{$guid}}`, `{{$timestamp}}`,
  `{{$processEnv NAME}}`, `?`/`&` query lines, headers and a body or
  `< ./file`. Requests run through the system `curl`; the response opens in
  a split beside the file, with JSON pretty-printed.
- **Editable menus and toolbars:** Settings > Appearance > Menus and Toolbars
  (or Customize Menus and Toolbars) adds, removes and reorders the commands
  and separators of each title bar menu, the editor context menu and the
  editor toolbar. Saved as `halo.menus` in settings.json.
- **Detachable views:** "View: Move View into New Window" or Move into New
  Window on an activity bar icon puts any side bar or panel view (Explorer,
  Search, Source Control, Terminal, Problems, ...) in its own window. Closing
  that window or "View: Move View Back to Main Window" returns it. Detached
  views and their window positions are kept across restarts.

## [0.1.21] - 2026-11-24

Checked with unit tests and clippy. Not yet looked at on screen: the Undo
Tree picker and virtual space carets and selections.

### Added

- **Undo tree:** an undo followed by an edit no longer throws away the undone
  edits. Edit: Show Undo Tree... lists every state of the file, with branches
  indented, and restores the one you pick. Redo follows the branch you were
  last on.
- **Persistent undo** (Files: Persistent Undo, `files.persistentUndo`, off by
  default): the undo history of a saved file is kept in Halo's settings
  folder, under `undo`, when the file is saved or closed, and comes back the
  next time the file opens. The history is dropped if the file changed
  outside Halo, and histories over 16 MB are not kept.
- **Virtual space** (Editor: Virtual Space, `editor.virtualSpace`, off by
  default): clicking, `Right`, `Up` and `Down` and box selections can put the
  cursor past the end of a line. Typing, pasting, `Tab` or `Delete` there fills
  the gap with spaces, or with tabs when the file is indented with tabs.
  `Backspace` moves back through the gap. Turned off while word wrap is on.
- **EditorConfig built in:** `.editorconfig` files are read when a file opens,
  from its folder up to the one marked `root = true`. Halo applies
  `indent_style`, `indent_size`, `tab_width`, `end_of_line`, `charset`,
  `trim_trailing_whitespace` and `insert_final_newline`, and these override
  the matching settings. Number ranges (`{1..3}`) in section names are not
  supported yet.

## [0.1.20] - 2026-11-24

Checked with unit tests, clippy and the GitHub API calls against a public
repository. Not yet looked at on screen: the multi-file diff, the Process
Explorer and the GitHub repository view.

### Added

- **Update imports on file rename:** renaming or moving a file in the
  Explorer sends `workspace/willRenameFiles` and `workspace/didRenameFiles`
  to the language servers that ask for them and applies the edits they
  return. Only servers already running (a file of that language is open)
  take part.
- **Collapse unchanged regions** in the diff editor: runs of more than four
  unchanged lines fold away, keeping three lines of context around each
  change. Click the gutter caret to show one; the toolbar button toggles
  them all.
- **Multi-file diff:** Git: Open All Changes (working tree against `HEAD`),
  Open All Changes on a commit in the graph, and Show Stash Changes list
  every changed file in one scrolling view, with per-file headers, added and
  removed counts, collapse, Open Changes and Open File.
- **Process Explorer** (Developer: Open Process Explorer): Halo and its child
  processes as a tree with CPU and memory, refreshed every 1.5 seconds, and
  a button that stops a process and its children.
- **Open a GitHub repository without cloning** (GitHub: Open Repository
  Without Cloning...): browse a repository's files read-only through `gh`,
  with a filter; files are fetched when opened.

## [0.1.19] - 2026-11-24

### Fixed

- Right-clicking inside a file no longer freezes and crashes the app.

## [0.1.18] - 2026-11-24

Checked with unit tests and a start-up smoke test. Not yet looked at on
screen: the log viewer, hex editor, table view, the profile and trust
dialogs. Settings Sync was not run against a real gist.

### Added

- **Vim mode** (Toggle Vim Mode or Settings > Text Editor > Vim Mode, off by
  default): normal, insert, visual and visual line modes, counts, motions
  (`w b e W B E 0 ^ $ gg G f t F T ; , { } % n N * #`), operators
  `d c y > <`, `x X D C s S Y p P r J ~ u .`, `/` and `?` search and `:w`,
  `:q`, `:wq`, `:wa` and `:<line>`. The status bar shows the mode and a
  block cursor marks normal mode.
- **Log viewer for huge files:** files over 256 MB open in a viewer that
  streams them from disk with a background line index, whole-file search
  and Follow for growing logs. View: Open Active File in Log Viewer opens
  smaller saved files the same way.
- **Hex editor:** Open in Hex Editor on the binary file notice, or View:
  Reopen Active File in Hex Editor, edits bytes in place (hex or text
  column), with undo and `Ctrl+S`.
- **CSV table view:** CSV: Toggle Table View shows delimited files as a
  table with a fixed header; click a header to sort.
- **Line history:** Git: Show History of Selected Lines narrows the
  Timeline to the commits that changed the selection (`git log -L`).
- **Profiles:** named sets of settings, keyboard shortcuts, snippets and
  theme, with New, Switch and Delete commands and the active profile in the
  status bar.
- **Settings Sync:** upload settings and every profile to one secret GitHub
  gist through `gh`, and download them on another machine with a backup of
  the local files.
- **Workspace Trust:** untrusted folders open in Restricted Mode, without
  their workspace settings, tasks or launch configurations, until you trust
  them. Folders in the recent list are trusted on upgrade.

### Changed

- Files over 256 MB open in the log viewer instead of a notice page.

## [0.1.17] - 2026-11-23

Checked with unit tests. Not yet looked at on screen: the Open Editors tree,
the hidden tab strip and the run configuration form.

### Added

- **Scratch files:** Scratch: New Scratch File... creates `scratch-N.<ext>`
  for the chosen language in a per-folder directory under Halo's settings
  folder, outside the project and git; Scratch: Open Scratch File... lists
  them newest first.
- **Vertical tabs:** Open Editors can group open files by folder (header
  button, View: Toggle Open Editors Tree or the Open Editors Tree setting),
  and the Show Tabs setting (`workbench.editor.showTabs`) hides the tab
  strip above editor groups.
- **Run configurations in a form:** Debug: Edit Configuration in a Form...
  and Tasks: Edit Task in a Form... edit name, type, request, program,
  arguments and folder of a launch configuration, or label, type, command,
  arguments and group of a task, and write them back to `launch.json` or
  `tasks.json`. Properties the form does not show are kept; comments are
  dropped when the file is rewritten.

## [0.1.16] - 2026-11-23

Checked with unit tests. Not yet looked at on screen: the title bar tint and
the zoomed editor group.

### Added

- **TODO list:** Search: Find TODO and FIXME Comments runs a workspace
  search for TODO, FIXME, HACK, XXX and BUG and shows the hits in the Search
  view, grouped by file.
- **Window color:** Window: Set Color... picks a title bar tint for the open
  folder and writes it to the folder settings as `peacock.color`; the
  Window Color setting does the same from the settings page.
- **Editor group zoom:** `Ctrl+K Ctrl+=` and `Ctrl+K Ctrl+-` change the font
  size of the active editor group only; View: Reset Editor Group Zoom resets
  it.
- **Named layouts:** Layouts: Save Open Editors As..., Layouts: Switch...
  and Layouts: Delete... save and restore the open tabs and splits under a
  name, per folder. Tabs with unsaved changes and terminal tabs stay open
  when switching.

## [0.1.15] - 2026-11-23

Checked with unit tests and headless UI tests. Not yet looked at on screen:
the gutter bookmark icon, the jump labels and the macro status bar item.

### Added

- **Bookmarks:** `Ctrl+Alt+K` toggles a bookmark on the cursor line, shown
  in the gutter. `Ctrl+Alt+L` and `Ctrl+Alt+J` jump to the next and previous
  bookmark across files; Bookmarks: Label names one, Bookmarks: List picks
  one from all files, and Bookmarks: Clear All removes them. Bookmarks move
  with edits and are saved per folder.
- **Jump to a visible word** (`Alt+J`): each word on screen gets a
  two-letter label; typing it moves the cursor there and `Esc` cancels.
- **Clipboard history** (`Ctrl+K Ctrl+V`): pick one of the last 20 texts
  copied or cut in an editor and paste it.
- **Macros:** `Ctrl+K Ctrl+R` starts and stops recording keystrokes and
  commands, with a Recording macro item in the status bar, and
  `Ctrl+K Ctrl+P` plays the recording back.
- **Compare Folders...:** picks two folders and lists the files that differ
  or exist on one side only; picking a changed file opens its diff. Compare
  Folders: Show Last Comparison scans the same pair again.

## [0.1.14] - 2026-11-23

Checked with unit tests and headless UI tests, with fake programs standing in
for the AI CLIs. None of the AI features has been run against a real Claude,
Codex, Gemini or OpenCode CLI or looked at on screen yet, and the installer's
new Open with entries have not been installed and tried.

### Added

- **Inline suggestions:** `Alt+\` asks the AI CLI for a completion at the
  cursor and shows it as ghost text, with further lines below the cursor
  line. `Tab` accepts it, `Ctrl+Right` accepts a word, `Esc` dismisses it.
  Setting: Editor > Inline Suggestions (off by default, since each request
  uses the CLI's quota).
- **Next edit suggestions:** `Alt+]` predicts the next edit in the file from
  your recent ones and shows it in place; `Tab` jumps to it and `Tab` again
  applies it. Setting: Editor > Next Edit Suggestions (off by default).
- **Inline chat:** `Ctrl+I` in an editor asks the CLI to rewrite the
  selected lines, or add code at the cursor, and shows the change as an
  inline diff to accept (`Ctrl+Enter`), discard (`Esc`) or refine with a
  follow-up prompt.
- **Agent Changes** in the AI panel: the files a session added, edited or
  deleted since it started (untracked files included), each with its diff
  and Keep or Undo, or Keep All and Undo All. Files you edit yourself during
  a session are listed too. Commands: Agent Changes: Keep All, Undo All,
  Show, Reset Baseline.
- **Gemini and OpenCode in the AI panel:** two more tabs beside Claude and
  Codex that run the `gemini` and `opencode` CLIs, with an Install button
  (`npm install -g`) when the CLI is missing.
- **Open with Halo from Windows:** the installer lists Halo in the "Open
  with" menu for common text and code files, so it can be picked once or set
  as the default app, also under Settings > Apps > Default apps.

### Fixed

- Opening a folder that sits inside a bigger Git repository (for example a
  project folder under a versioned `Documents`) no longer makes that outer
  repository the active one. Source Control says a repository was found in
  the parent folder and offers **Open Repository**, as VS Code does.

## [0.1.13] - 2026-11-23

Checked with unit tests and against a real PowerShell with shell
integration on Windows (suggestions, accepting one, and the git typo quick
fix). The popups, lightbulb and sticky bar have not been checked on screen,
the push and port quick fixes have not been run for real, and images were
only tested through the decoder, since Windows drops them (see below).

### Added

- **Terminal suggestions** as you type in a terminal with shell integration:
  commands from PATH and history, subcommands and flags from a built-in list
  for git, cargo, npm, pnpm, yarn, docker, pip, go, kubectl, gh and common
  shell tools, and folders and files from the shell's folder. `Tab` accepts,
  `Down`/`Up` pick, `Enter` accepts a picked row, `Escape` closes and
  `Ctrl+Space` opens the list. Setting: Terminal > Suggest.
- **Terminal quick fixes:** a lightbulb on the last finished command, or
  `Ctrl+.`, offers to run `git push --set-upstream ...` after a push without
  an upstream, run the command git suggests for a mistyped one, open the
  pull request page that `git push` printed, or stop the process listening
  on a port reported as already in use.
- **Terminal sticky scroll:** the command whose output fills the terminal
  stays pinned to the top row; click it to scroll to the command. Setting:
  Terminal > Sticky Scroll.
- **Terminal images:** Sixel and iTerm inline images (`imgcat`,
  `img2sixel`, `chafa -f sixel`) are shown where they are printed. The
  terminal answers device attribute and pixel size queries so such programs
  can detect it. Setting: Terminal > Images. Linux and macOS only: the
  Windows pseudo console drops Sixel and iTerm image sequences.

## [0.1.12] - 2026-11-23

Checked with unit tests and headless UI tests against temporary repositories
on Windows; the `gh` review calls and the `claude`/`codex` message calls have
not yet been run against the real services.

### Added

- **Interactive rebase** from a commit in the graph ("Interactive Rebase
  from Here...") or "Git: Interactive Rebase...": reorder commits by
  dragging or with `Alt+Up`/`Alt+Down`, and set pick, reword, edit, squash,
  fixup or drop per commit. Edit stops and conflicts use the existing
  Continue, Abort and Skip controls.
- **Compare branches or commits:** "Git: Compare References...", "Compare
  with..." on a graph commit, or "Compare Branch with..." in the branch
  menu lists the files changed between any two refs; click one for its
  diff. Switch between two-dot and three-dot.
- **Incoming and Outgoing Changes** rows with counts above the commit graph
  (click to pull or push), and markers on commits not yet pulled or pushed.
- **Hover blame:** hover the inline blame or the status bar blame item for
  the full commit message, Open Changes, and Open on GitHub, GitLab or
  Bitbucket. Also "Git: Open Current Line's Commit on Remote".
- **Generate commit message** from the staged changes (or all changes) with
  the Claude or Codex CLI, from the sparkle button next to Commit or "Git:
  Generate Commit Message". Click again to cancel.
- **Pull request review in the diff:** "Review in Diff" on a pull request
  opens its changed files as diff tabs with its review threads on their
  lines. Reply, resolve or unresolve threads, and comment on any line with
  the hover `+` or "Pull Request: Add Comment on Line".

## [0.1.11] - 2026-11-23

Checked with unit tests and fake debug adapters on Windows; not yet tried
against real adapters.

### Added

- **Several debug sessions at once.** Starting a configuration while
  another runs starts a second session. The Call Stack groups threads by
  session, the debug toolbar gets a session picker, and Debug Console lines
  are tagged with the session name. Variables, Watch, stepping and hover act
  on the focused session; breakpoint changes go to all of them.
- **Compound launch configurations:** `compounds` in `launch.json`, with
  `stopAll` and `preLaunchTask`.
- **Inline values:** while paused, `name = value` appears after the lines of
  the current frame. Turn it off with `debug.inlineValues`.
- **Run to Cursor** and **Jump to Cursor** (set next statement) in the Run
  menu, the editor context menu and the command palette.
- **Function breakpoints** from the Breakpoints section's `+` or
  "Debug: Add Function Breakpoint…", saved per workspace.
- **Data breakpoints:** "Break on Value Change" on a variable stops when its
  value changes; they last for the session.
- **Disassembly view** from the Call Stack or "Debug: Open Disassembly
  View", with the current instruction highlighted; stepping while it is
  focused steps one instruction.
- **Memory view:** "View Binary Data" on a variable, or "Debug: Open Memory
  View…" with an address or expression, shows a hex dump refreshed on each
  stop.
- **Attach to a process:** `${command:pickProcess}` and
  `${command:pickMyProcess}` in `launch.json` open a filterable list of
  running processes and fill in the chosen pid.

### Fixed

- A keyboard test could fail at random when the test suite ran in parallel.

## [0.1.10] - 2026-11-22

Checked with tests and timed startup runs on Windows.

### Changed

- **The Windows program is now `halo-ide.exe`.** The NVIDIA driver ran any
  `halo.exe` on the discrete GPU through a game profile, which cost about
  3 s at startup and 100-150 MB of memory. The installer installs the new
  name and removes the old one; shortcuts pinned to `halo.exe` need pinning
  again. Linux and macOS archives still contain `halo`.
- **Faster startup with many or large workspace folders.** The explorer no
  longer reads collapsed folders in full, folders without their own settings
  file reuse the base settings, and shell profiles are probed once instead
  of on every settings load. A session with 20 folders and 50 tabs settles
  in 1.17 s instead of 1.65 s.
- **Restored tabs load their file when first shown,** so a session with many
  open tabs uses 15-20 MB less memory. A tab not yet shown shows a spinner
  for one frame the first time you switch to it.
- **Explorer refresh** after a save or a finished terminal command skips
  folders that have not changed.

### Fixed

- The Windows installer's folder for the `halo` command held a stray control
  character where `\bin` belonged.

## [0.1.9] - 2026-11-22

Checked with tests on Windows. Not yet tried by hand in the running app or
against real language servers.

### Added

- **Folding from language servers**, plus `#region` / `#endregion` markers.
  Fold Level 1–7 (`Ctrl+K Ctrl+1` to `Ctrl+K Ctrl+7`), Fold and Unfold
  Recursively (`Ctrl+K Ctrl+[`, `Ctrl+K Ctrl+]`) and Fold All Block Comments
  (`Ctrl+K Ctrl+/`). Expand Selection uses the server's selection ranges
  when it has them.
- **Quick fix lightbulb** in the gutter when the cursor line has code
  actions (`editor.lightbulb.enabled`).
- **Server code lenses** such as rust-analyzer's Run and Debug show beside
  Halo's reference counts. Run types the command into the terminal, Debug
  debugs a single cargo test.
- **Linked editing:** renaming an HTML, XML, SVG, Vue, Svelte, JSX or TSX tag
  renames its partner, from the server or a built-in matcher
  (`editor.linkedEditing`, on by default).
- **Format on type** from the language server (`editor.formatOnType`, off by
  default).
- **Color decorators:** a swatch before each color value, from the server or
  a built-in scan of hex, `rgb()` and `hsl()`. Click it, or run Show Color
  Picker, to change the color in the value's own format
  (`editor.colorDecorators`).
- **Unicode highlighting** of invisible characters and ASCII look-alikes,
  with VS Code's tooltips (`editor.unicodeHighlight.invisibleCharacters`,
  `editor.unicodeHighlight.ambiguousCharacters`).
- **Inline peek:** the peek list and the change peek open between lines and
  push the text below down instead of covering it.
- **Font ligatures** (`editor.fontLigatures`), **letter spacing**
  (`editor.letterSpacing`) and a **smooth caret** animation
  (`editor.cursorSmoothCaretAnimation`).
- **Subword navigation:** Cursor Word Part Left/Right and their Select forms,
  and Delete Word Part Left/Right (`Ctrl+Alt+Backspace`, `Ctrl+Alt+Delete`).
- **Copy with syntax highlighting** on Windows: copied code keeps its colors
  in Word, Outlook and OneNote (`editor.copyWithSyntaxHighlighting`).
- **Markdown:** path and heading completions inside links, warnings for
  broken links (`markdown.validate.enabled`), `Ctrl+V` of a clipboard image
  saves `image.png` next to the file and links it (Windows), and `Shift`+drop
  inserts links to the dropped files.
- **Search editor:** search results open as an editable tab whose header
  reruns the search (`Enter` or `Ctrl+Shift+R`), with `Alt+C/W/R/L` toggles
  and VS Code `.code-search` files. New Search Editor is in the Go menu and
  the search panel; Open Results in Editor is `Alt+Enter` there.
- **Accessible diff viewer:** `F7` / `Shift+F7` in a diff tab list one change
  at a time, line by line, with screen reader labels; `Enter` jumps to the
  line.
- **Audio cues** on Windows for errors, warnings, breakpoints and folds on
  the cursor line, and for inserted and removed lines in the accessible diff
  viewer (`accessibility.signals.*.sound`,
  `accessibility.signalOptions.volume`).

### Fixed

- Markdown preview tables size their columns to the content, wrap long cells
  and stay inside the preview.
- Markdown preview code blocks have a Copy code button.
- `Ctrl+Shift+V` in a Markdown editor opens the preview instead of pasting;
  it still pastes elsewhere.

## [0.1.8] - 2026-11-22

Checked with tests on Windows, including WSL tests against a real clangd and
git in Ubuntu. Not yet tried by hand in the running app.

### Added

- **Open Recent** (`Ctrl+R`, or File > Open Recent) picks a recent folder or
  file.
- **Line commands**: Sort Lines Ascending / Descending, Delete Duplicate
  Lines and Reverse Lines.
- **Transform case**: Transform to Uppercase, Lowercase, Title Case, Snake
  Case, Camel Case and Kebab Case.
- **More cursors**: `Shift+Alt+I` adds a cursor at the end of every selected
  line, and `Ctrl+K Ctrl+D` moves the last added occurrence to the next
  match.
- **Go to Bracket** (`Ctrl+Shift+\`) jumps to the matching bracket, and
  Select to Bracket selects the brackets and what is between them.
- **Go to Last Edit Location** (`Ctrl+K Ctrl+Q`).
- **Column selection mode**: drags select a box, and `Ctrl+Shift+Alt+Arrow`
  grows a box from the keyboard.
- **Symbol highlights**: resting the caret on a name highlights its other
  uses in the file, from the language server's document highlights.
- **Find history**: `Up` and `Down` in the find box recall earlier searches.
- **Problems filter**: filter the Problems panel by text, by severity and to
  the active file.
- **Outline** follows the caret and sorts by position, name or kind.
- **Wrap Tabs** setting (`workbench.editor.wrapTabs`) wraps editor tabs onto
  more rows instead of scrolling them.
- **Lock an editor group** so new files open in another group, with a lock
  button and Lock Group on the tab menu. The lock is kept across restarts.
- **Ctrl+hover** underlines what `Ctrl+Click` follows, and `Ctrl+Click` opens
  paths to existing files.
- `docs/measure-startup.ps1` times startup and idle memory of the release
  build.

### Changed

- **Faster startup**: the window opens before the session is restored, and
  the Explorer, editor and terminal show skeletons until their content
  loads. The window is on screen in 570 ms instead of 829 ms with a local
  folder, and in 569 ms instead of 1011 ms with a WSL folder (see
  Performance in the README).
- The workspace folder is checked on a background thread, so a sleeping WSL
  folder no longer holds back the window.

### Fixed

- Hovering an error squiggle that sits on punctuation or has an empty range
  showed nothing; it now shows the message (for example clangd's CUDA error
  at the top of `.cu` files).
- The Explorer could not delete WSL folders that contain Linux symlinks
  (#1); it now deletes them inside the distro. It refuses to delete a distro
  root.

## [0.1.7] - 2026-11-21

Checked with tests on Windows, including WSL tests against a real clangd and
git in Ubuntu. Not yet tried by hand in the running app.

### Added

- **Error markers**: a file with errors shows in red, and one with only
  warnings in yellow, on its editor tab (with a dot), in the Explorer and in
  Open Editors. Folders that contain it are tinted too.
- **Resizable side bar sections**: drag the line between Open Editors, the
  folder tree, Outline and Timeline, or between Stashes, Changes, Pull
  Requests and Commits. Double-click the line to reset. Explorer section
  sizes are remembered across restarts.
- **Suggestion Rows** setting: the suggestion list shows 5 rows by default
  (1 to 20), and opens above the line when there is no room below.
- **Permanent delete**: when an item cannot be moved to the Recycle Bin (for
  example in a WSL folder), Halo asks whether to delete it permanently.

### Changed

- **Popups**: Enter triggers the highlighted default button and Escape
  cancels. Multi-line fields keep Enter for a new line and submit with
  Ctrl+Enter.
- **Commits and Timeline** load the 10 newest entries first and load more as
  you scroll. The Outline draws only the visible rows.
- **Git in WSL folders** refreshes several times faster: status reads run in
  parallel, so the spinner settles and change bars appear soon after saving.
- Clicking a Git change bar, and Next / Previous / Stage / Revert Change, no
  longer wait about half a second in WSL folders.
- Edits reach the language server in the frame they are typed, so errors and
  warnings update as fast as the server allows.
- Touchpad scrolling, and all wheel scrolling with Smooth Scrolling off,
  stops where the input stops instead of drifting on.

### Fixed

- Deleting a file in a WSL folder did nothing.
- A Git status call that fails or runs longer than 30 seconds ends loading
  and shows the error, instead of spinning forever.
- Git letters in the Explorer and the diff view work for folders opened
  through `\\wsl$\`.
- Terminal: Ctrl+Backspace deletes the previous word in WSL, bash, zsh and
  fish, and a keyboard selection clears on the next key press or click.
- The hover tooltip no longer flickers on a token with a warning or error.
- Accepting a completion that adds an `#include`, or any edit above the
  view, no longer shifts the text in the editor.

## [0.1.6] - 2026-11-21

Checked with tests on Windows, including WSL tests against a real clangd and
git in Ubuntu. Not yet tried by hand in the running app.

### Added

- **Language servers in WSL**: files in a WSL folder get their language
  server from inside the distro (for example clangd), with diagnostics while
  you type, Go to Definition and completions such as `size()`.
- **Peek context lines**: the peek definition/references preview shows 7
  lines above the target by default (setting "Peek Context Lines") and
  scrolls with the mouse wheel.
- **Git changes in the minimap**: added, modified and deleted lines show in
  the minimap gutter and its overview lane.
- **Terminal selection keys**: Shift+Arrow and Ctrl+Shift+Arrow select text
  (PowerShell keeps its own handling), and Ctrl+Delete deletes the next word.

### Changed

- **Commit with nothing staged** stages all changes and commits them,
  instead of a disabled button.
- **Staged lines** show dimmed in the gutter.
- **Diff view**: the ruler shows removed and added lines in separate lanes,
  and change highlights are stronger.
- **Source Control** refreshes as soon as a terminal command finishes, with
  a spinner while Git status loads.
- Recent folders and files are shared by all windows, so the jump list keeps
  folders opened in another window, WSL folders included.

### Fixed

- Deleting a large folder no longer freezes the window: it moves to the
  Recycle Bin in the background.
- The gutter change bar no longer flashes while typing or switching windows.
- Clicking the Outline or Timeline header toggles it again, instead of
  starting a drag of the view.
- A file and its diff open side by side no longer clash ("widget ID" error).
- Clicking a change in Source Control opens its diff even when no editor is
  open.

## [0.1.5] - 2026-11-21

Checked on Windows with tests and by watching the window state at startup.
The macOS changes are type-checked but have not been run on a Mac.

### Added

- **Windows jump list**: right-click the taskbar icon for recent folders,
  recent files and a New Window task. Items can be pinned to the list.
- **Install the AI CLIs**: when the Claude or Codex CLI is missing, the AI
  panel offers an Install button that runs the official installer in the
  panel's terminal.

### Fixed

- **macOS window controls**: Halo now uses the native traffic lights,
  resizing and rounded corners. The green button opens a fullscreen Space.
- Startup no longer flashes a white window when the window was last
  maximized: windows are cloaked from creation until the first frames are
  drawn.

## [0.1.4] - 2026-11-21

Covered by tests and by starting the release build off screen. Most of it
has not been used by hand yet, so expect rough edges.

### Added

- **Diff editor**: changes open side by side, with the working tree file on
  the right as the live, editable document. Inline view toggle per tab and a
  "Side by Side Diff" setting. Next and Previous Change (`Alt+F5`,
  `Shift+Alt+F5`, `F7` and `Shift+F7` in a diff) with an "n of m" count and an
  overview ruler.
- Stage, unstage and revert single hunks or selected lines from a diff tab or
  the command palette.
- Click a change mark in the gutter to peek at the change, then revert or
  stage it. Show Next and Previous Change are on `Alt+F3` and `Shift+Alt+F3`.
- **Merge editor**: Incoming, Current, optional Base and an editable Result,
  with accept per conflict, Accept All, conflict navigation and Complete
  Merge, which saves and stages the file. Opens from the conflict bar and
  from conflicted files in Source Control.
- **Blame** for the current line in the status bar, and optionally inline on
  the caret line ("Git: Toggle Inline Blame").
- **Local history**: every save keeps a version of the file. The Timeline
  lists them with the commits and can diff, restore or delete them.
- Compare the active file with another file, the clipboard or its saved
  version, and compare two files from the Explorer.
- Source Control: Amend, Undo Last Commit, Merge and Rebase with a branch
  picker, Continue, Abort and Skip while an operation is in progress,
  Cherry Pick, tags, remotes, worktrees, Clone, Initialize Repository, and a
  Stashes section with Show, Apply, Pop and Drop.
- **Debugger** over the Debug Adapter Protocol: Run and Debug view with
  variables, watch, call stack and breakpoints, a debug toolbar, and `F5`,
  `F9`, `F10` and `F11`. Reads `.vscode/launch.json`, including
  `preLaunchTask`. Conditional breakpoints, hit counts and logpoints in the
  gutter. The Debug Console evaluates expressions while paused. Adapters are
  set in `debug_adapters`, with defaults for codelldb, lldb-dap, gdb, debugpy
  and dlv.
- **Test explorer** for Rust, pytest, Go, Jest and Vitest: Testing view, Run
  All, Run Failed, Run Test at Cursor (`Ctrl+;` chords), gutter marks with
  the last result, failure messages at the failing line, Debug Test, and Run
  with Coverage.
- **Tasks**: `.vscode/tasks.json` with dependencies, background tasks and
  problem matchers that feed the Problems panel. npm, yarn, pnpm, bun and
  cargo tasks are detected. `Ctrl+Shift+B` runs the build task.
- **Explorer**: select several files, cut, copy and paste, drag and drop to
  move, drop files from the operating system, an Open Editors section, type
  to filter (`Ctrl+Alt+F`), the `files_exclude` setting and compact folders.
- **Terminal**: `Ctrl+Click` opens URLs and file paths with line and column,
  find with `Ctrl+F`, shell integration for PowerShell, bash and zsh (command
  marks with exit status, `Ctrl+Up` and `Ctrl+Down` between commands, Run
  Recent Command), rename and colour, and terminals in the editor area.
- Markdown preview (`Ctrl+Shift+V`, `Ctrl+K V`) with scroll sync.
- Image tabs for png, jpg, gif, webp, bmp, ico and svg, with zoom and pan.
- Import VS Code color themes and file icon themes, from a file or from
  installed VS Code extensions.
- **Settings**: workspace `.vscode/settings.json` and `[language]` blocks,
  VS Code key names in both files, User and Workspace tabs, and search with
  `@modified` and `@lang:`. 41 new editor, editing, workbench and terminal
  settings, including auto save modes, cursor style, line numbers, word wrap
  column and terminal font.
- **Keybindings**: `when` clauses, removal of a default with `-command`,
  notices for entries that cannot be read, and a Keyboard Shortcuts page that
  records chords, shows conflicts and edits `when`.
- **Editor grid**: split right, down, left and up; layouts from Single to
  Grid (2x2); resizable splitters; maximize a group (`Ctrl+K Ctrl+M`, or
  double-click the tab strip); focus and move editors by direction
  (`Ctrl+K Ctrl+Arrow`, `Ctrl+Alt+Arrow`). Dropping a tab on any edge of a
  group splits that way. The layout comes back after a restart.
- **Windows**: New Window (`Ctrl+Shift+N`), Open Folder in New Window, and
  floating editor windows (Move or Copy Editor into New Window, `Ctrl+K O`,
  or drop a tab outside the window).
- **Workbench layout**: full screen (`F11` when not debugging), zen mode
  (`Ctrl+K Z`, `Esc Esc` to leave), centered layout, the side bar on the left
  or right, the panel on any side, maximized or aligned, and the activity bar
  at the side, at the top or hidden.
- **Secondary side bar** (`Ctrl+Alt+B`) holding the AI view. Views can move
  between the side bars and the panel with "View: Move View..." or by
  dragging.
- **Accessibility**: screen reader support through AccessKit (roles, names
  and states for rows, trees, tabs, buttons and notifications; the caret
  line of the editor, terminal, diff and merge editor as text), High
  Contrast Dark and High Contrast Light themes that follow Windows high
  contrast mode, a reduce motion setting, `F6` and `Shift+F6` to cycle the
  editor, side bar, panel and status bar, visible focus rings, Accessibility
  Help (`Alt+F1`), and spoken announcements for notifications, problems
  after a save, debugger stops, test results and find counts.
- **Multi-root workspaces**: add several folders to a workspace, save it as
  a `.code-workspace` file and open it again. The Explorer shows each folder
  as a root; quick open, find and replace in files, Source Control, tasks,
  launch configurations and language servers cover every folder. Settings
  gain a Folder layer, and `${workspaceFolder:name}` works in tasks and
  launch configurations.
- **File nesting** in the Explorer, like VS Code's
  (`explorer.fileNesting.enabled`, `.expand`, `.patterns`), off by default,
  with patterns for TypeScript and JavaScript outputs, `tsconfig`, the
  `package.json` lock files and `Cargo.lock`.
- **Command line**: `halo [options] [paths...]` with `file:line[:column]`,
  `--goto`, `--diff`, `--new-window`, `--reuse-window`, `--wait`, `--add`,
  `-` for standard input, `--help` and `--version`. A second `halo` hands its
  files to the running window. `halo --wait` works as a git editor. The
  Windows installer puts `halo` on the user PATH.
- **Persistent terminals**: terminals come back after a restart in their
  places, with their name, colour, folder, recent commands and the last 1000
  lines of history.
- Output panel (`Ctrl+Shift+U`) with Git, Language Servers, Debug, Tasks and
  Halo channels.
- Notifications with severity, actions and progress, a bell in the status
  bar and a Notification Center with Do Not Disturb.

### Changed

- Dragging a tab moves the tab itself, and the other tabs slide apart to show
  where it will land. `Esc` cancels the drag.
- Files open off the interface thread. Binary files show a notice instead of
  text, and files above `large_mb` (20 MB by default) open in a light mode.
- Pinned tabs are restored after a restart.
- The reference counts above declarations shimmer their own text while they
  load.
- `F5` starts debugging when the folder has a `launch.json`, and runs the file
  otherwise. `Ctrl+F5` runs without debugging.
- Entries in `keybindings.json` now add to the default bindings instead of
  replacing them, as in VS Code.
- Dim text, comments and several colours of the Dark and Light themes are
  darker or lighter, so that text reaches a 4.5:1 contrast ratio.
- `F6` pauses the debugger only while the program is running; otherwise it
  moves focus to the next part of the window.
- `Ctrl+Alt+B` toggles the secondary side bar, where the AI view lives.
  "Toggle AI Panel" stays in the command list without a default key.
- The theme button in the status bar opens the theme picker. `Ctrl+T` still
  switches between light and dark.

### Fixed

- Long commit subjects in the Timeline are shortened with an ellipsis, so the
  author and age stay visible.
- The window no longer flickers while Halo starts: it stays hidden until its
  first frames are drawn.

## [0.1.3] - 2026-11-20

### Added

- **Timeline** section under the outline: the commits that changed the active
  file, newest first, with a refresh button. Click a commit to open its diff
  of the file.
- The source control sections (changes, pull requests and commits) can be
  minimized and resized by dragging the line between them.
- Keyboard Shortcuts in the settings are grouped by category.
- Links in hover descriptions open when clicked.
- Loading placeholders in the outline, the timeline, source control, search
  results, the reference counts above declarations, and the accounts and WSL
  lists. The outline shows a spinner while its symbols load.
- Animations for collapsing folders in the explorer, for the explorer root,
  and for opening and closing the side bar sections. Settings checkboxes are
  animated.

### Changed

- The outline opens and closes without an active file and says why it is
  empty.
- Notices such as "No definitions found." go away after a few seconds. File
  errors stay until they are dismissed.
- Saving a file, or pressing the save key on an unchanged one, keeps its
  preview tab.
- The problems item in the status bar, and `Ctrl+Shift+M`, close the Problems
  panel when it is already showing.

## [0.1.2] - 2026-11-20

### Added

- Word wrap, code folding by indentation, sticky scroll, rulers, visible
  whitespace, bracket pair colors and indentation guides.
- Brackets and quotes close as they are typed and wrap a selection.
- Find and replace: regular expressions, find in selection and preserve case.
- Search in files in the side bar: replace in files, include and exclude
  globs, a results tree and the results as a tab.
- Line operations: move, copy, delete, join, and insert a line above or below.
  Block comment toggle.
- Box selection, select all occurrences, expand and shrink selection, and
  cursor undo.
- Snippets with tab stops from `snippets.json` and from language servers,
  word completion in files without a server, and Emmet abbreviations.
- Status bar pickers for the language, indentation, encoding and line ending.
- Trim trailing whitespace and insert a final newline on save.
- Hot exit: unsaved and untitled files are restored after a restart.
- A bar to compare, reload or overwrite when a changed file changes on disk.
- Preview tabs, a recent-file switcher on `Ctrl+Tab`, reopen closed editor,
  and Go Forward.
- Links in the text open with `Ctrl+Click`.
- Auto update: Halo installs the latest release in the background when it
  opens and uses it the next time.

### Changed

- `Ctrl+Shift+F` opens the search view in the side bar. The `%` search in the
  command bar is still there.
- A file opened from the explorer or the search bar is a preview until it is
  edited or its tab is double-clicked.
- `Ctrl+Tab` switches between recently used files instead of the next tab.
- Closing Halo with unsaved files no longer asks to save them while hot exit
  is on.

## [0.1.1] - 2026-11-20

### Added

- Language server support. Halo starts the server set for a file's extension
  when it is on `PATH`, with defaults for Rust, Python, TypeScript and
  JavaScript, Go, C and C++, C#, Java, Lua, Zig, JSON, HTML and CSS.
- Diagnostics: underlines in the text, marks in the minimap, the Problems
  panel and error and warning counts in the status bar.
- Completion, signature help and hover.
- Go to definition, declaration, type definition and implementations, peek
  definition, find all references and Go Back, with a peek list that previews
  each place.
- Reference counts on a line above functions, methods and types, which open
  the peek list when clicked, and implementation counts on interfaces.
- Rename symbol, quick fixes and refactorings, and organize imports.
- Format document and selection, and optional format on save and on paste.
- Workspace symbol search with `#` in the search bar (`Ctrl+T`), an Outline
  section under the explorer, and breadcrumbs above the text.
- Semantic highlighting, inlay hints, and call and type hierarchy.
- The Output panel shows language server messages, and the status bar shows
  server activity.
- A context menu in the editor.
- Settings for each language feature and for the server commands.
- SECURITY.md, CODE_OF_CONDUCT.md, CONTRIBUTING.md, and issue and pull request
  templates.

### Fixed

- Opening a file whose path differs only in letter case or slashes from an
  open one no longer opens it twice on Windows.

## [0.1.0] - 2026-11-20

First release.

### Added

- Window shell laid out like VS Code: title bar menus and search, activity
  bar, side bar, editor area, bottom panel and status bar, in a dark and a
  light theme.
- Explorer with git state colors and file operations.
- Editor with multi-cursor editing, find and replace, split views, a minimap,
  syntax highlighting for 68 languages, and a merge conflict bar.
- Tabs that can be dragged to reorder, moved between groups, dropped to split
  the editor, and pinned.
- Integrated terminal with profiles, split panes, a ports list and a debug
  console for Run File and tasks.
- Source control: stage, discard, commit, branches, push, pull, fetch, stash,
  a commit graph, pull requests through `gh`, and GitHub account switching.
- AI panel that runs the Claude and Codex CLIs in the open folder.
- Search bar for files, commands, text in files, symbols and lines.
- WSL mode that reopens a folder inside a WSL distro.
- Settings page with categories for the editor, files, colors, terminal
  profiles, run commands, languages and keyboard shortcuts, including an
  editor font, auto save and custom colors for each theme.
- Windows installer with a Start menu entry and Open with Halo, a portable
  Windows executable, and Linux and macOS builds.

[Unreleased]: https://github.com/joezhuo2/halo/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/joezhuo2/halo/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/joezhuo2/halo/compare/v0.1.24...v0.2.0
[0.1.24]: https://github.com/joezhuo2/halo/compare/v0.1.23...v0.1.24
[0.1.23]: https://github.com/joezhuo2/halo/compare/v0.1.22...v0.1.23
[0.1.22]: https://github.com/joezhuo2/halo/compare/v0.1.21...v0.1.22
[0.1.21]: https://github.com/joezhuo2/halo/compare/v0.1.20...v0.1.21
[0.1.20]: https://github.com/joezhuo2/halo/compare/v0.1.19...v0.1.20
[0.1.19]: https://github.com/joezhuo2/halo/compare/v0.1.18...v0.1.19
[0.1.18]: https://github.com/joezhuo2/halo/compare/v0.1.17...v0.1.18
[0.1.17]: https://github.com/joezhuo2/halo/compare/v0.1.16...v0.1.17
[0.1.16]: https://github.com/joezhuo2/halo/compare/v0.1.15...v0.1.16
[0.1.15]: https://github.com/joezhuo2/halo/compare/v0.1.14...v0.1.15
[0.1.14]: https://github.com/joezhuo2/halo/compare/v0.1.13...v0.1.14
[0.1.13]: https://github.com/joezhuo2/halo/compare/v0.1.12...v0.1.13
[0.1.12]: https://github.com/joezhuo2/halo/compare/v0.1.11...v0.1.12
[0.1.11]: https://github.com/joezhuo2/halo/compare/v0.1.10...v0.1.11
[0.1.10]: https://github.com/joezhuo2/halo/compare/v0.1.9...v0.1.10
[0.1.9]: https://github.com/joezhuo2/halo/compare/v0.1.8...v0.1.9
[0.1.8]: https://github.com/joezhuo2/halo/compare/v0.1.7...v0.1.8
[0.1.7]: https://github.com/joezhuo2/halo/compare/v0.1.6...v0.1.7
[0.1.6]: https://github.com/joezhuo2/halo/compare/v0.1.5...v0.1.6
[0.1.5]: https://github.com/joezhuo2/halo/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/joezhuo2/halo/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/joezhuo2/halo/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/joezhuo2/halo/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/joezhuo2/halo/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/joezhuo2/halo/releases/tag/v0.1.0
