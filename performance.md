# Performance

How fast Halo starts and how much memory it uses, with the scripts that
measure it.

- [Startup and memory](#startup-and-memory)
- [Typing, scrolling and terminals](#typing-scrolling-and-terminals)
- [Compared with VS Code](#compared-with-vs-code)
- [Compared with Zed](#compared-with-zed)

> [!NOTE]
> The first start after a new build or an update is slower (1.5 to 1.9 s here)
> while Windows scans the new file; the medians leave it out.

## Startup and memory

The window and its chrome are drawn before the session is restored. The
explorer, the editor and the terminal show skeleton rows until the folder, the
open files and the terminals have loaded, which happens right after the window
appears; the folder check and the syntax definitions load on a background
thread. The session file is not written until the restore has finished.

Median of 5 or 6 runs per row, v0.2.21 against v0.2.22, both built on the same
PC and measured back to back on 2026-12-21:

| Session | Window on screen | Workbench drawn | Settled | Working set | Private bytes |
| --- | --- | --- | --- | --- | --- |
| Folder, 2 files, terminal: v0.2.21 | 77 ms | 310 ms | 838 ms | 138.5 MB | 151.7 MB |
| Folder, 2 files, terminal: v0.2.22 | 59 ms | 322 ms | 847 ms | 128.9 MB | 143.6 MB |

- **After the first 10 seconds:** v0.2.22 hands unused memory back to Windows.
  In one run with three files and a terminal the working set was then 4.3 MB,
  and 29.5 MB after the window had been drawn again. Private bytes, which count
  memory Halo has reserved whether or not it is in RAM, stay as in the table.
- **Idle CPU:** 16 ms over 12 s in that run. Up to v0.2.21 a start could redraw
  nonstop, at 60 to 90% of one core, if the session before it was saved in the
  middle of a scroll.
- Most of the remaining memory belongs to the graphics driver, which OpenGL
  loads into the process.
- These builds use the GNU toolchain, so compare them with each other and not
  with the release builds below.

Median of 5 runs per row, the v0.2.18 and v0.2.19 release builds
(`halo-x.y.z-windows-x64.exe`) on Windows 11, measured on 2026-12-20:

| Session | Window on screen | Workbench drawn | Settled | Working set | Private bytes |
| --- | --- | --- | --- | --- | --- |
| Folder, 2 files, terminal: v0.2.18 | 462 ms | 462 ms | 1121 ms | 136.5 MB | 134.4 MB |
| Folder, 2 files, terminal: v0.2.19 | 92 ms | 530 ms | 1192 ms | 137.1 MB | 134.8 MB |
| No folder: v0.2.18 | 523 ms | 523 ms | 1047 ms | 110.5 MB | 133.4 MB |
| No folder: v0.2.19 | 95 ms | 540 ms | 1054 ms | 112.4 MB | 114.3 MB |

- From v0.2.19 a plain window in the theme's background colour is on screen
  while the OpenGL context is created, so **Window on screen** is that window
  and **Workbench drawn** is the moment the drawn editor replaces it. Up to
  v0.2.18 the two are the same moment.
- The workbench was drawn in 430 to 522 ms across the v0.2.18 runs and in 470
  to 580 ms across the v0.2.19 runs.
- Memory did not change: the differences are within the run-to-run spread.
  With no folder, private bytes land near 114 MB or near 134 MB from run to
  run in both builds.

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
  context, before any Halo code runs. The older tables below the first one
  give the drawn workbench as **Window on screen**.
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

## Typing, scrolling and terminals

Median of 3 runs per row, v0.2.26 against v0.2.27, run in turns
on a 12-core laptop on 2026-12-25. Processor time is for the Halo process, as
a share of one core:

| While | v0.2.26 | v0.2.27 |
| --- | --- | --- |
| Typing in a 94,500-line file (4.4 MB) | 135% (44.7 ms per key) | 42% (13.8 ms per key) |
| Typing in a 5,800-line file | 90% (29.9 ms per key) | 54% (17.9 ms per key) |
| Scrolling the 94,500-line file | 62% | 41% |
| Terminal printing 200 lines/s, panel closed | 57.7%, GPU 13.3% | 3.7%, GPU 0.3% |
| Terminal printing 200 lines/s, on screen | 41.8%, GPU 14.5% | 37.1%, GPU 10.9% |
| Terminal printing without a pause, on screen | 77.4%, GPU 19.9% | 58.6%, GPU 11.3% |

- Opening a small Rust project with many errors took 4.6 and 5.1 GB of private
  memory at its peak in v0.2.26, and 400 MB in both runs after. rust-analyzer
  repeats all errors of a file each time cargo check finds one more, and Halo
  now keeps only the newest list.
- Each run is in test mode, with keys and wheel steps posted to the window for
  6 seconds. The process is held to 8 hardware threads, and the language server
  is off except in the Rust project.

From v0.2.28, letting go of a key no longer draws frames of its own, and lines
that did not change keep their layout. Mean of 2 runs per row on 2026-12-26 in a
5,800-line file, in processor cycles because they do not move with the clock
speed:

| While | v0.2.27 | v0.2.28 |
| --- | --- | --- |
| Typing 8 keys/s | 401 million/s | 293 million/s |
| Typing 30 keys/s | 763 million/s | 644 million/s |
| Scrolling | 519 million/s | 505 million/s |
| Idle | 9 million/s | 8 million/s |

From v0.2.31, animation and hover frames are drawn on every second refresh of a
120 Hz display on Windows, so 60 times a second. Medians on 2026-12-27, the two
release files run in turns in a 6,000-line file, with the process held to 4
hardware threads:

| While | Runs | v0.2.30 | v0.2.31 |
| --- | --- | --- | --- |
| Typing 19 keys/s | 5 | 47 million cycles per key | 38 million cycles per key |
| Moving the mouse, 125 events/s | 3 | 6.9 million cycles per event | 3.0 million cycles per event |

Other programs were busy during these runs, so single runs differ by up to half.
Idle processor use (under 1% of one core) and private memory (120 MB) did not
change.

## Compared with VS Code

Halo uses about a thirteenth of the memory VS Code does on the same folder, measured as private working set, the figure Task Manager shows as Memory. Median of 5 runs per row after one discarded warm-up, VS Code 1.147.0 against Halo v0.2.0, each opening a small folder (`README.md`, `docs/notes.txt`, `data.json`) with no files open:

| Editor | Window on screen | Private working set | Working set | Private bytes | Processes |
| --- | --- | --- | --- | --- | --- |
| VS Code, 39 extensions | 551 ms | 1401.8 MB | 2236.5 MB | 1943.2 MB | 15 |
| VS Code, extensions disabled | 569 ms | 1233.7 MB | 2027.8 MB | 1777.5 MB | 12 |
| Halo | 475 ms | 108.6 MB | 193.1 MB | 193.7 MB | 3 |

- **Memory:** summed over every process each editor starts, 20 s after start. Working set counts shared pages (system libraries, GPU memory) once per process, so it overstates an editor made of many processes; private working set counts each page once.
- **Window on screen:** defined as above. VS Code shows its window before the workbench has finished drawing, while Halo, up to v0.2.18, stays cloaked until its first frames are drawn, so this column favors VS Code. From v0.2.19 Halo shows a plain window after about 0.1 s too; these rows predate it.
- VS Code runs with a profile of its own (`--user-data-dir`), so nothing is restored and open VS Code windows are left alone; extensions still load from `~\.vscode\extensions`. The welcome page, release notes and Workspace Trust prompt are skipped. Halo runs in test mode from an empty session.
- The Halo figures include its child processes and are taken at 20 s, so they sit above the single-process, 10 s figures in the tables above.

To repeat it, build with `cargo build --release` and run from the repository root (`-Code` points it at another `Code.exe`):

```powershell
.\scripts\compare-vscode.ps1 -Runs 5
```

## Compared with Zed

Halo and Zed, another native editor written in Rust, come out close. Halo used about 12% less private working set (114.2 MB against 129.8 MB), the startup gap is within run-to-run noise, and Zed committed less private memory (169.6 MB against 197.6 MB). Measured the same way as the VS Code table, in a separate session, Zed 1.31.0 against the installed Halo v0.2.8 release:

| Editor | Window on screen | Private working set | Working set | Private bytes | Processes |
| --- | --- | --- | --- | --- | --- |
| Zed 1.31.0 | 405 ms | 129.8 MB | 236.8 MB | 169.6 MB | 2 |
| Halo v0.2.8 | 390 ms | 114.2 MB | 202.5 MB | 197.6 MB | 3 |

The same script measures Zed when it is installed in its default location (`-Zed` points it at another `Zed.exe`), and `-SkipVSCode` leaves VS Code out:

```powershell
.\scripts\compare-vscode.ps1 -Runs 5 -SkipVSCode
```
