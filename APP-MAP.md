# Halo APP-MAP

Maps each visible part of Halo's UI (egui/eframe, immediate mode) to the source file and fn that draws it.
How to use: find the surface below, then the region row, then open the file and jump to the named fn/struct. All paths are under `src/`.

Frame order (`Halo::frame` in `app.rs`): `titlebar` -> `statusbar` -> `workbench` -> `floating` -> `debug_frame`/`testing_frame`/`database_frame`/`docker_frame`/`remote_frame`/`devcontainer_frame` -> `dialogs`.

## 1. Main window overview

```
+--------------------------------------------------------------+
| TITLE BAR: logo | menus | [search box / palette] | _ [] X     |  titlebar.rs
+----+-------------+-----------------------------+-------------+
| A  | PRIMARY     |  EDITOR AREA                | SECONDARY   |  workbench.rs
| C  | SIDE BAR    |  (tab strip, breadcrumbs,   | SIDE BAR    |
| T  | (Explorer,  |   text, gutter, minimap)    | (AI, etc.)  |
| I  |  Search,    +-----------------------------+             |
| V  |  SCM, ...)  |  BOTTOM PANEL               |             |
| I  |             |  (Terminal, Problems, ...)  |             |
| T  |             |                             |             |
| Y  |             |                             |             |
+----+-------------+-----------------------------+-------------+
| STATUS BAR                                                   |  statusbar.rs
+--------------------------------------------------------------+
 floating: toasts (bottom-right), debug toolbar (top-centre), popups
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Layout split | Rects for activity bar, side bars, panel, editor | `workbench.rs` | `place`, `Spec`, `cut`, `Halo::workbench` |
| Zen / centred editor | Hidden chrome, centred margins with drag handles | `workbench.rs` | `Halo::toggle_zen`, `Halo::editor_area`, `centered` |
| Side-bar/panel resize handles | Draggable edge lines | `workbench.rs` | `splitter`, `resize` |
| Window border + resize edges | 1px outline, invisible resize zones | `app.rs` | `resize_edges` (called at end of `Halo::frame`) |
| Theme change fade | Fullscreen colour fade | `app.rs` | `Halo::frame` (`theme_fade`) |
| Secondary windows / detached views | Extra OS windows | `windows.rs` | `Halo::floating`, `spawn` |
| Startup placeholder (Windows) | Plain window in the theme background, over the main window's frame until its first frames are drawn | `windows.rs` | `placeholder`, `conceal` |

## 2. Title bar

```
[logo][File Edit Selection View Go Run Terminal Help]  [ search box ]  [_][[]][X]
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Whole bar, drag, double-click maximize | Bar background | `titlebar.rs` | `Halo::titlebar` |
| Logo | App icon | `titlebar.rs` / `ui.rs` | `Halo::titlebar` / `ui::logo` |
| Menu bar dropdowns | File/Edit/... menus | `titlebar.rs` | `Halo::menus`, `Halo::menu`, `Halo::menu_entry`, `Halo::menu_item` |
| Menu contents (which commands) | Default item lists, user overrides | `menus.rs` | `defaults`, `resolve`, `appearance` |
| Centre search box | Folder name pill, opens palette | `titlebar.rs` | `Halo::search_box` |
| Min / max / close buttons | Right-hand window buttons | `titlebar.rs` | `window_button` |

## 3. Command palette / quick open

Drawn inside the title bar when open (`self.search.ui` from `Halo::titlebar`).

```
        +-----------------------------------+
        | > query                           |   input
        +-----------------------------------+
        | result row   result row  ...      |   results Area
        +-----------------------------------+
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Input + results list | Prefix modes: files, `>` commands, `%` text, `@`/`#` symbols, `:` line | `search.rs` | `Search::ui`, `struct Search` |
| Result ranking / sources | Fuzzy score, file list, grep | `search.rs` | `score`, `list_files`, `Search::compute`, `Halo::quick_open_source` |
| Pick on Enter | Runs command / opens file | `search.rs` | `Search::accept` |

## 4. Activity bar and side-bar containers

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Activity bar icons (left/right/top) | Explorer, Search, SCM, Debug, ... icons | `workbench.rs` | `Halo::icon_strip`, `activity_item` |
| Icon / name / tooltip per view | `View` enum | `workbench.rs` | `View` (`name`, `icon`, `tip`) |
| Activity bar context menu | Move side bar left/right | `workbench.rs` | `side_menu` |
| Which view shows where | Primary / Secondary / Panel placement | `workbench.rs` | `Layout`, `Place`, `Halo::container` |
| View body dispatch | Maps `View` to the widget below | `workbench.rs` | `Halo::view_ui` |
| Drag a view between places | Drop targets overlay | `workbench.rs` | `Halo::drop_view` |
| Secondary side bar strip | Mini icon strip when several views | `workbench.rs` | `Halo::container` -> `icon_strip` |

## 5. Explorer (file tree)

```
+-------------------------------+
| OPEN EDITORS (optional)       |  explorer/panels.rs
+-------------------------------+
| v FOLDER NAME   [+f][+d][R][C]|  header (icons on hover, right side)
|  > src                        |
|    file.rs  M                 |  tree rows
|  [filter box]  [error strip]  |
+-------------------------------+
| OUTLINE / TIMELINE panes      |  stacked below
+-------------------------------+
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Explorer pane stack | Open Editors / tree / Outline / Timeline sections | `workbench.rs` | `Halo::explorer_view`, `ui::stack` |
| Folder header row | Root name, caret, hover buttons (New File, New Folder, Refresh, Collapse All) top-right | `explorer/view.rs` | `Explorer::header` |
| Tree rows (icons, git colours, indent) | Files/dirs | `explorer/view.rs`, `explorer.rs` | `Explorer::tree`, `Row`, `Explorer::push_rows` |
| Explorer entry point | Composes header + tree + overlays | `explorer/view.rs`, `explorer.rs` | `Explorer::ui`, `struct Explorer` |
| Right-click menu | New, Rename, Delete, Reveal... | `explorer/view.rs`, `explorer.rs` | `Explorer::menu`, `Action` |
| Actions applied (new/rename/delete) | File operations | `explorer.rs` / `explorer_ops.rs` | `Explorer::apply` / module `explorer_ops` |
| Keyboard nav in tree | Arrows, F2, Delete | `explorer/view.rs` | `Explorer::keyboard` |
| Open Editors section | List of open tabs | `explorer/panels.rs` | `Explorer::open_editors` |
| Type-to-filter box | Floating filter input; searches unopened folders in the background | `explorer/panels.rs`, `explorer/finder.rs` | `Explorer::filter_box`, `Finder` |
| Drag/drop highlight, overlays, delete confirm | Drop target, confirm dialog | `explorer/panels.rs` | `drag_state`, `overlays`, `confirm` |
| File nesting rules | Grouped files | `explorer/nesting.rs` | `nest` |
| File/folder icons | Icon theme glyphs | `icon_theme.rs` | `paint`, `builtin_icon` in `explorer.rs` |
| Outline section | Symbols list | `app/outline.rs` | `outline` (called from `Halo::outline_view`) |
| Timeline section | File history list, slider button | `timeline.rs` | `Timeline::ui` |

## 6. Editor pane (tabs, breadcrumbs, text)

```
+---------------------------------------------------+
| [tab][tab*][tab x]                      tab strip |  Editors::tab_strip
| src > editor > mod.rs > fn view         breadcrumb|  Editors::breadcrumbs
|  12 | fn main() {                       |minimap | |  Editors::view
|  13 |     ...        (find box top-right)|        | |
+---------------------------------------------------+
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Editor groups / splits | Side-by-side groups, splitters, drop zones | `editor/grid.rs`, `editor/layout.rs` | `Editors::window_ui`, `Editors::splitter`, `Editors::drag_ui`, `layout::Splitter` |
| Editor entry per frame | Lays out all groups | `editor/mod.rs` | `Editors::ui`, `Editors::group_ui` |
| Tab strip | Tabs, close/pin icon, dirty dot, wrap rows | `editor/tabs.rs` | `Editors::tab_strip`, `TabFace` (`paint`, `close_rect`), `tab_layout`, `tab_rows` |
| Tab right-click menu | Pin, Close Others, ... | `editor/tabs.rs` | `Editors::tab_strip` (`context_menu`), `TabAction` |
| Close-unsaved dialog | Save / Don't Save | `editor/mod.rs` | `Editors::dialogs` |
| Breadcrumb bar | Path > symbol trail | `editor/intel.rs` | `Editors::breadcrumbs` |
| Text area, caret, selection, line highlight | Main text painting and input | `editor/view.rs` | `Editors::view` |
| Line-number gutter | Numbers, fold carets, change bars, bp dots | `editor/view.rs` | `Editors::view` (`gutter_of`, `gutter_w`) |
| Breakpoint dots / gutter menu | Red dots, right-click menu | `debug/panel.rs` | `paint_gutter`, `gutter_menu` |
| Test run glyphs in gutter | Pass/fail/run icons | `testing.rs` | `paint_glyph` |
| Git change bars / peek | Added/modified/deleted marks, inline diff peek | `editor/diff_view.rs` | `Editors::show_peek`, `Editors::diff_frame` |
| Minimap | Right (or left) code overview | `editor/view.rs` | `Editors::view` (`minimap_w`) |
| Sticky scroll header | Pinned scope lines at top | `editor/view.rs` | `Editors::view` (`sticky_scroll`) |
| Folding | Fold ranges, hidden lines | `editor/folding.rs`, `editor/view.rs` | `fold_command`, `build_rows` |
| Syntax colouring | Token spans per line | `editor/highlight.rs` | module `highlight` |
| Font/ligatures/letter spacing | Text shaping | `editor/typography.rs` | `FontStyle` |
| Inlay hints, code lens rows | Extra rows/sections | `editor/intel.rs` | `lens_rows`, `row_of`, `display` |
| Diagnostics squiggles | Wavy underline | `editor/intel.rs` | `squiggle` |
| Inline problem text | Worst error or warning at the end of the line | `editor/line_errors.rs`, `editor/view.rs` | `line_errors::worst`; drawn in `Editors::view` |
| Live Share remote cursors | Other participants' carets, selections and name labels in shared documents | `editor/view.rs`, `editor/share.rs` | drawn in `Editors::view` from `Editors::peers`; shared buffers in `editor/share.rs` |
| Editor context menu: dictionary and changed-line entries | Add or remove the clicked word; stage, commit, revert or unstage the selected lines, shown only where they apply | `editor/view.rs`, `editor/spell.rs`, `editor/diff_view.rs` | `spell::menu_entry`, `diff_view::line_commands` |
| Spell-check dotted underline, hover and Quick Fix | Dotted underline under unknown words, "Unknown word" hover, suggestions in the code-actions list | `editor/spell.rs`, `editor/view.rs` | `spell::Cache`, `Editors::spell_exec`, `Editors::run_spell`, `hover_block`; drawn in `Editors::view` |
| Colour swatches + picker | Inline colour boxes, picker popup | `editor/decor.rs` | `swatches`, `paint_swatch`, `Editors::picker_ui` |
| File hotkeys list (Alt+0) | Pinned files with key, name, folder, move and remove buttons | `editor/hotkey_files.rs` | `Editors::hotkey_dialog` |
| Bookmarks | Bookmark mark and name dialog | `editor/bookmarks.rs`, `editor/mod.rs` | `Editors::bookmark_dialog` |
| Blame card / inline blame | Hover commit card | `blame.rs` | `Blame::card`; `Editors::blame_card` in `editor/mod.rs` |
| Inline AI chat box | Prompt box + diff preview rows | `editor/chat.rs` | `Editors::chat_ui`, `chat_pads` |
| AI ghost-text completions | Greyed suggestion | `editor/ai_inline.rs` | `ghost_format`, `pad` |
| Editor right-click menu | Cut/Copy/Go to Definition/... | `editor/view.rs` | `Editors::view` (`resp.context_menu`) |
| Editor switcher (Ctrl+Tab) | Recent-editors overlay | `editor/grid.rs` | `Editors::switcher_ui` |
| Bars at the bottom of an editor | Merge conflict buttons, "This file changed on disk.", and the message banner | `editor/bars.rs` | `Editors::conflict_bar`, `Editors::stale_bar`, `Editors::banner_bar` |
| Empty state | Logo, Open Folder / File / New File, recents | `app.rs` | `Halo::welcome` (called by `Halo::editor_area`) |
| Loading skeleton | Shimmer rows | `ui.rs` | `skeleton`, `shimmer` |

### 6a. Non-text editor views (a tab can hold these)

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Markdown preview | Rendered markdown | `editor/markdown.rs` | `ui` (preview), `Editors::show_preview` |
| Markdown WYSIWYG tools | Edit helpers | `editor/markdown_edit.rs` | module `markdown_edit` |
| Math / Mermaid in preview | Formula and diagram drawing | `editor/math.rs`, `editor/mermaid.rs` | module-level fns |
| Hex view | Bytes + ASCII | `editor/hex_view.rs` | `HexView::ui` |
| Image view | Zoomable image | `editor/image_view.rs` | `ImageView::ui` |
| CSV table view | Grid table | `editor/table_view.rs` | `ui` |
| Model file view (`.safetensors`, `.gguf`) | Tensors / Metadata tabs, filter, sortable rows | `editor/model_view.rs`, `editor/model_file.rs` (parser) | `ModelView::ui`, `ModelView::table` |
| Profile tint | Hot lines tinted in the gutter, percentages on hover | `editor/profile.rs` | `Shown`, `Heat`, painted in `Editors::view` |
| Notebook (.ipynb) | Cell column, toolbar, find row, outputs | `editor/notebook_view.rs`, `editor/notebook.rs` (file model) | `Editors::notebook_ui`, `View::ui`, `View::toolbar`, `View::list_ui`, `View::cell_ui`, `View::outputs_cell`, `View::find_ui` |
| Notebook cell completion, hover, squiggles | Popups and underlines in code cells | `editor/notebook_lsp.rs` | `Editors::cells_before`, `Editors::cells_after` |
| Python Interactive window | History plus input box at the bottom | `editor/notebook_view.rs` | `Editors::interactive_for`, `View::interactive`, `View::input_ui` |
| `# %%` Run Cell / Run Above / Run Below row | Lens row above each marker in `.py` | `editor/view.rs` | `CELL_LENS` in `Editors::view`, `Editors::interactive_exec` |
| Python process behind cells | No UI; JSON lines over a child process | `kernel.rs` | `Kernel`, `DRIVER` |
| Large file stream view | Streaming viewer | `editor/stream_view.rs` | `StreamView::ui` |
| Assembly view | Bar with flags, state and Compile Again, then assembly or PTX linked to its source | `editor/asm.rs` | `Editors::open_assembly`, `Editors::assembly_ui` |
| Process / remote views | Process tree with GPU rows and columns, remote files | `editor/process_view.rs`, `editor/gpu.rs` (counters), `editor/remote_view.rs` | `ProcessView::ui`, `RemoteView::ui` |
| Multi-file diff | Changes list | `editor/multi_diff.rs` | `MultiDiff::ui` |
| File history slider | Slider bar over a read-only diff with the step before | `editor/history_view.rs` | `HistoryView::ui`, `HistoryView::header`, `HistoryView::body` |
| Diff (side-by-side/inline) | Two-pane compare, hunk toolbar | `editor/diff_view.rs` | `Editors::viewer_ui`, `Editors::diff_after`, `paint_left`, `hatch` |
| 3-way merge | Merge editor | `editor/merge_view.rs`, `editor/merge.rs` | module `merge_view` |
| PR review threads | Inline comment cards | `editor/review.rs` | module `review` |
| Search editor | Results as a document; saving puts edits back into the files | `editor/search_editor.rs`, `editor/search_edits.rs` | modules `search_editor`, `search_edits` |

## 7. Find / replace

| Region | What you see | File | fn/struct |
|---|---|---|---|
| In-file find box (top-right of editor) | Query, toggles, next/prev, replace row | `editor/find_bar.rs` | `Editors::find_ui`, `struct Find`, `Editors::refresh_matches` |
| Match highlights + scrollbar marks | Yellow match boxes | `editor/view.rs` | `Editors::view` |
| Search side bar (find in files) | Query, case/word/regex/structural toggles, include/exclude, results tree; structural matching in `editor/ssr.rs` | `find.rs` | `FindPanel::ui`, `search`, `each_file`, `scan` |
| Terminal find bar | Find in terminal output | `terminal_find.rs` | module `terminal_find`; draw in `Terminal::ui` |

## 8. Source control side bar

```
+-----------------------------+
| [toolbar: commit/pull/...]  |  scm.rs toolbar
| message box                 |
| Staged / Changes groups     |
| Incoming / Outgoing / Graph |
+-----------------------------+
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Whole SCM view | Message box, change groups, graph | `scm.rs` | `Scm::ui`, `struct Scm` |
| Toolbar icons | Refresh/commit/sync etc. | `scm.rs` | `toolbar` |
| Dialogs (discard, branch, stash...) | Modals | `scm.rs` | `Scm::dialogs`, `discard` |
| Interactive rebase dialog | Pick/squash list | `scm_rebase.rs` | `Scm::rebase_dialog` |
| Compare picker / compare view | Branch/commit compare | `scm_compare.rs` | `Scm::compare_picker`, `Scm::compare_view` |
| Bisect strip and dialog | Progress above the message box, Good/Bad/Skip, start dialog, marks in the graph; engine in `bisect.rs` | `scm_bisect.rs` | `Scm::bisect_strip`, `Scm::bisect_dialog`, `paint_mark` |
| Git data/operations | Status, log, commands | `git.rs`, `git_ops.rs`, `scm_ops.rs` | `Git`, `git::command` |
| Edit Sessions confirmation dialog | Resume prompt (machine, time, warnings) | `edit_session.rs` | `EditSessions::ui` |
| AI commit message | Generate button logic | `commit_ai.rs` | module `commit_ai` |
| GitHub PRs/checks | Status bar + panels | `github.rs` | `GitHub` |
| Agent changes strip (AI side bar) | Review of agent edits | `agent_changes.rs` | `Strip`, `Review::ui`, `Review::dialog` |

## 9. Bottom panel (Terminal, Problems, Output, Debug Console, Test Results, Ports)

```
+--------------------------------------------------------+
| TERMINAL  PROBLEMS  OUTPUT  DEBUG CONSOLE   [+][v][x]   |  BottomPanel::header
+--------------------------------------------------------+
| terminal grid / list body            | terminal list    |  BottomPanel::body
+--------------------------------------------------------+
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Panel tab header + buttons (new terminal, close `X`) | Tab labels, a `…` menu for tabs that do not fit, right-aligned icons | `terminal/panel.rs` | `BottomPanel::header` |
| Panel body dispatch | Chooses the tab body | `terminal/panel.rs` | `BottomPanel::body`, `enum PanelTab` |
| Terminal groups / split panes | Tabs of terminals, side list | `terminal/panel.rs` | `BottomPanel::terminals`, `struct Group`, `BottomPanel::split` |
| Terminal grid (cells, cursor, selection, scrollback) | Shell output | `terminal.rs` | `Terminal::ui`, `struct Terminal` |
| Terminal inline images | Sixel/iTerm pictures | `terminal_images.rs` | module `terminal_images` |
| Terminal links, quick fix, suggestions | Clickable paths, hints | `terminal_links.rs`, `terminal_quickfix.rs`, `terminal_suggest.rs` | module-level |
| Terminal restore on launch | Saved sessions | `terminal_restore.rs` | module-level |
| Terminal Keep Alive host | Background process that owns kept-alive shells; reattach marker | `termhost.rs`, `terminal/panel.rs` | module-level; marker in `BottomPanel::revive_one` |
| Shell integration scripts | prompt marks | `shell_integration.rs`, `shell_integration/` | module-level |
| Problems list | Diagnostics with filters | `terminal/panel.rs` | `problems_ui`, `struct ProblemFilter` |
| Output channel view | Log text with filter | `output.rs` | `ui` |
| Debug Console | REPL + output | `debug.rs`, `terminal/panel.rs` | `Console::ui`; `BottomPanel::debug_ui` |
| Test Results output | Raw test output | `terminal/panel.rs` | `test_output_ui` |
| Ports table (share button on each row) | Listening ports | `terminal/panel.rs` | `BottomPanel::ports_ui`, `list_ports`, `struct PortRow` |
| SSH port forwards, public tunnels | Two lists above the ports table; tunnels have copy, open and stop buttons | `remote/view.rs`, `tunnel.rs` | `Halo::remote_ports`, `Tunnels` |
| Dev container build and start | Visible tasks in the Terminal panel | `devcontainer.rs` | `Halo::dev_step` |
| Empty-state text | "Nothing here" | `terminal/panel.rs` | `empty` |
| Task runner | Run task into panel | `tasks.rs` | `Tasks` |
| File watchers | Run a task when a matching file is saved (no region of its own; edited in Settings, Run and Tasks) | `watchers.rs` | `Watchers::update`; `settings_page.rs` `watchers` |

## 10. AI side bar

| Region | What you see | File | fn/struct |
|---|---|---|---|
| AI panel (agent terminal) | Embedded agent session, notices | `ai.rs` | `AiPanel::ui`, `AiPanel::blocks_ui` |
| Session tabs and their dots | A dot marks a session that finished or needs an answer | `ai.rs`, `ai_watch.rs` | `AiPanel::watch`, `ui::tab_row` |
| Worktree bar (under the tabs) | Branch, Merge and Remove buttons | `worktrees.rs` | `Held::bar` |
| Remove worktree dialog | Modal | `worktrees.rs` | `Held::dialog` |
| Agent change strip | Changed files review, with single changes under a file | `agent_changes.rs` | `Strip`, `Review::ui`, `hunk_row` |
| Gemini key dialog | Modal | `ai.rs` | `AiPanel::gemini_dialog` |
| Block rendering | Prompt/result blocks | `ai_blocks.rs` | module `ai_blocks` |

## 11. Run and Debug

```
side bar: configs dropdown | Variables | Watch | Call stack | Breakpoints
floating: [continue][step][...] toolbar, top-centre
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Side-bar view | Launch config, variables, watch, stack, breakpoints | `debug/panel.rs`, `debug.rs` | `Halo::debug_view`, `Debug::ui`, `Debug::watch_ui`, `Debug::stack_ui`, `Debug::breakpoints_ui` |
| Variables tree rows | Expandable values | `debug/panel.rs` | `Tree::show`, `row` |
| Floating toolbar (step/continue/stop) | Top-centre bar | `debug/panel.rs` | `Debug::toolbar` |
| Debug dialogs (attach, input) | Modals | `debug/panel.rs` | `Debug::dialogs` |
| Launch value prompt | Modal with a text field or a list, one per `${input:...}` or missing setting | `debug/inputs.rs` | `Asking::ui` |
| Hover value tooltip in editor | Variable value popup | `debug/panel.rs` | `hover_ui` |
| Inline values at cursor | Value decorations | `debug/cursor.rs` | module `cursor` |
| Extra breakpoint kinds | Function/data/exception lists | `debug/breakpoints.rs` | `Debug::additional_breakpoints_ui` |
| Disassembly / memory views | Dialog and tabs | `debug/views.rs` | `Views::dialog`, `Halo::debug_views` |
| Array view tab | Table or heatmap of a paused array, expression and shape fields | `debug/array.rs` | `ArrayView::ui`, `Debug::serve`, `Halo::debug_arrays` |
| Process picker | Attach list | `debug/procs.rs` | module `procs` |
| Per-frame hook | Polling + toolbar + dialogs | `debug.rs` | `Halo::debug_frame` |
| Adapter protocol | DAP client | `dap.rs` | module `dap` |

## 12. Testing, Database, Docker, Remote side bars

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Testing tree + toolbar | Test list, run buttons, coverage | `testing.rs` | `Testing::ui`, `Testing::toolbar`, `Testing::tree_ui`, `Testing::coverage_ui`, `Halo::testing_view` |
| Test status glyphs | Pass/fail icons | `testing.rs` | `paint_glyph` |
| Database connections tree | Connections, tables | `database.rs` | `Database::ui`, `Database::connection_ui`, `Database::table_ui`, `Halo::database_view` |
| Connection form + dialogs | Add/edit connection | `database.rs` | `form_ui`, `Database::dialogs`, `Halo::database_frame` |
| Docker containers/images | Rows with actions | `docker.rs` | `Docker::ui`, `Docker::row`, `Halo::docker_view` |
| Docker confirm dialog | Modal | `docker.rs` | `Docker::confirm_ui`, `Docker::frame` |
| Remote hosts tree + search | SSH hosts, folders, grep hits | `remote/view.rs`, `remote.rs` | `Remote::ui`, `Remote::row_ui`, `Remote::hits_ui`, `Halo::remote_view` |
| Remote input/confirm dialog (also the share-a-port confirmation) | Modal | `remote/view.rs`, `remote.rs` | `Remote::dialog_ui`, `Halo::remote_frame` |
| Docker container attached in Remote | A host row with a cube icon, same tree | `remote/view.rs`, `remote.rs` | `Remote::row_ui`, `Halo::remote_attach_pick` |
| Dev container confirmation | Modal listing the docker commands | `devcontainer.rs` | `Halo::dev_confirm_ui`, `Halo::devcontainer_frame` |
| HTTP client / live server | `.http` runner, live preview | `http_client.rs`, `live_server.rs` | module-level |
| Live Share side bar view | Session status, Start/Join or Copy Join Code/Stop buttons, participants with follow/remove buttons, host activity log, guest shared-file tree | `live_share.rs` | `Halo::live_share_view`, `people`, `tree` |
| Live Share start / join dialog | Name, read-only and local-network options, join code field | `live_share.rs` | `Halo::live_share_dialog` |
| Live Share session logic (no UI) | OT, join code and framing, pinned TLS transport, host and guest sessions, path confinement | `live_share/ot.rs`, `live_share/wire.rs`, `live_share/net.rs`, `live_share/session.rs` | `transform`, `Server`, `Client`, `Code`, `confine`, `net::Host`, `net::Guest`, `session::Host`, `session::Guest` |

## 13. Status bar

```
[WSL][macro][restricted][vim][workspace][problems][task][branch][sync][PR]...   [bell][theme][AI][lang][indent][enc][EOL][Ln,Col]
```

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Whole bar, every item (left to right) | WSL, dev container, recording, trust, vim, problems, git branch/sync, blame, update, notification bell, Live Share, Live Server, theme, AI, language, indent, encoding, EOL, line:col | `statusbar.rs` | `Halo::statusbar` (Live Share text from `Halo::live_share_status` in `live_share.rs`) |
| One clickable item | Hover/active styling | `statusbar.rs` | `item` |
| Dev container item | Container name, menu with Reopen Folder Locally and Rebuild Container | `devcontainer.rs` | `Halo::devcontainer_status` |
| Language/indent/encoding/EOL pickers | Popup menus on click | `statusbar.rs` | `Halo::statusbar`, `enum Pick` |
| Bell position (for toast anchoring) | Notification bell | `notifications.rs` | `set_bell` |

## 14. Notifications

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Toasts (bottom-right) | Auto-dismiss messages with actions | `notifications.rs` | `toasts_ui`, `show` |
| Missing language server offer | Toast with Install and Do Not Ask Again | `lsp_install.rs` | `offer_missing` |
| Notification centre | List opened from bell | `notifications.rs` | `center_ui` |
| Progress toasts | Spinner/progress | `notifications.rs` | `Progress`, `ui::progress` |
| Raise a notice from code | Helpers | `ui.rs` | `notify_info`, `notify_warning`, `notify_error`, `notify_with` |

## 15. Popups over the editor (LSP)

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Completion list | Suggestions with icons | `editor/intel.rs` | `Editors::popups`, `list_popup`, `popup_frame`; icons: `lsp::completion_icon` |
| Popup key handling | Up/Down/Tab/Enter | `editor/intel.rs` | `Editors::popup_keys` |
| Hover info | Docs tooltip | `editor/intel.rs` | `Editors::hover_ui` |
| Signature help | Parameter hint | `editor/intel.rs` | `Editors::popups` (`signature_help` Area) |
| Rename box | Inline rename input | `editor/intel.rs` | `Editors::popups` (`rename_symbol` Area) |
| Code actions lightbulb list | Quick fixes | `editor/intel.rs` | `Editors::show_actions`, `Editors::run_action` |
| Peek (refs/definition) | Inline expanded list | `editor/intel.rs` | `Editors::peek_ui`, `Editors::open_peek` |
| PR thread popup | Review comment | `editor/review.rs` | module `review` |
| Image hover | Path -> picture | `editor/image_hover.rs` | module `image_hover` |
| Path completion | File path suggestions | `editor/path_complete.rs` | module `path_complete` |
| Snippets / emmet | Tab stops | `editor/snippet.rs`, `editor/emmet.rs` | module-level |

## 16. Settings, shortcuts, dialogs

| Region | What you see | File | fn/struct |
|---|---|---|---|
| Settings page (search, categories, rows) | Full-window settings UI | `settings_page.rs` | `Halo::settings_dialog`, `struct SettingsPage`, `row`, `rulers`, `menus_editor` |
| Menu customisation | Reorder menu items | `settings_page.rs` | `menus_editor` |
| Keyboard Shortcuts page | Keybinding table/editor | `shortcuts.rs` | `page`, `struct KeysPage` |
| Settings data/schema | Setting names and defaults | `settings.rs` | `Settings` |
| About dialog | Logo, version | `app.rs` | `Halo::dialogs` |
| Unsaved changes on exit | Save All / Don't Save / Cancel | `app.rs` | `Halo::dialogs` (`confirm_exit`) |
| Restart / update dialog | Update ready | `update.rs` | `Halo::restart_dialog` |
| Workspace trust prompt | Trust folder; until then Source Control says why it is empty and offers Manage Workspace Trust (`scm.rs`, `Scm::ui`) | `trust.rs` | `Prompt::ui` |
| Profiles dialog | Profile picker/editor | `profiles.rs` | `Dialog::ui` |
| Import from VS Code dialog | What to import, what to replace; the report opens in a tab | `vscode_import.rs` | `Dialog::ui`, `choices` |
| Run-with-args form | Parameter form | `run_form.rs` | `Form::ui` |
| Accessibility help | Keyboard help overlay | `a11y.rs` | `help_ui` |
| Screencast keys overlay | Pressed keys | `screencast.rs` | `Screencast::frame` |

## 17. Shared pieces

| Piece | Where | Notes |
|---|---|---|
| Rendering backend | `main.rs`, `Cargo.toml` | eframe 0.36 + egui, `glow` (OpenGL) feature; app impl is `eframe::App for Halo` in `app.rs` |
| Theme colours | `theme.rs` | `Theme` fields (`bg`, `panel`, `bar`, `raised`, `hover`, `border`, `text`, `text_dim`, `accent`, ...); `Theme::dark/light/hc_dark/hc_light`, `Theme::apply`, `Theme::of(settings)` |
| Theme import (VS Code themes) | `theme_import.rs` | `build`, `color` |
| Fonts and icons | `theme.rs`, `ui.rs` | `theme::fonts`; Phosphor icons as `ui::icons`; editor text styling in `editor/typography.rs` |
| Shared widgets | `ui.rs` | `icon_button`, `tabs`, `tab_row`, `section`, `section_header`, `checkbox`, `modal`, `menu_item`, `list_item`, `row_bg`, `splitter`, `stack`, `fit`, `elide`, `spinner`, `skeleton`, `anim`, `mix`, `outline` |
| Layout helpers | `workbench.rs`, `ui.rs` | `place`/`cut`/`Spec` (side bars/panel), `ui::stack` + `stack_heights` (vertical pane stacks), `editor/layout.rs` (editor groups) |
| Commands | `command.rs`, `command/keys.rs`, `command/labels.rs` | `Command` enum (every action), `Scope`, `bindings`, `shortcut_text`; names and ids in `Command::label`, `Command::id` |
| Keybinding handling | `app/dispatch.rs`, `command/keys.rs`, `shortcuts.rs` | `Halo::global_shortcuts` (chords), `command::consume`, user overrides from `keybindings.json`; `Halo::when_keys` for `when` clauses (`when.rs`) |
| Command dispatch | `app/dispatch.rs` | `Halo::dispatch` routes queued `Command`s by `Zone` to editor, terminal, AI |
| Menu key mnemonics | `ui.rs` | `configure_menu_keys`, `menu_key` |
| Hit testing / clicks (chrome) | per widget | `ui.interact(rect, id, Sense::...)` then push `Command` into `Halo::cmds`; hover/pressed via `ui::anim` and `ui::row_bg` |
| Hit testing (editor text) | `editor/view.rs` | `Editors::view` maps pointer to galley position; double/triple click via `ui::press_count` |
| Hit testing (explorer rows) | `explorer/view.rs` | `Explorer::tree` per-row `Sense`, results become `Action` |
| Wheel scrolling | `app.rs`, `ui.rs` | `Halo::raw_input_hook` -> `ui::direct_wheel` |
| Accessibility (screen reader) | `a11y.rs`, `ui.rs` | `a11y::region`, `ui::access`, `ui::item`, `ui::list_item`, `ui::tree_item` |
| Window events/drag-drop files | `app.rs` | `Halo::handle_window_events`, `Halo::drop_files` |
| Session/layout persistence | `settings.rs`, `app.rs` | `Session`, `Halo::save_session` |
