# Installing Halo

Download the file for your system from the
[latest release](https://github.com/joezhuo2/halo/releases/latest).
`SHA256SUMS.txt` on each release lists the checksum of every file, and the
builds come from the public
[release workflow](.github/workflows/release.yml).

- [Windows](#windows)
- [macOS](#macos)
- [Linux](#linux)
- [Optional tools](#optional-tools)

## Windows

- **Installer:** `halo-x.y.z-windows-x64-setup.exe`. Installs per user, no
  admin prompt. Adds a Start menu entry and **Open with Halo** on files,
  folders and folder backgrounds, and lists Halo in **Open with** and under
  Settings > Apps > Default apps for common text and code files.
- **Portable:** `halo-x.y.z-windows-x64.exe`. One file, no install.

Both files are code-signed from version 0.3.0 on.

> [!NOTE]
> SmartScreen can still say "Windows protected your PC" while a new release has
> few downloads. Click **More info**, check the publisher, then click
> **Run anyway**. Versions up to 0.2.32 are not signed and show an unknown
> publisher.

## macOS

Open `halo-x.y.z-macos-arm64.dmg` (Apple silicon) or `halo-x.y.z-macos-x64.dmg`
(Intel) and drag **Halo** to **Applications**.

> [!WARNING]
> Halo is not notarized, so macOS blocks the first open with "Apple could not
> verify Halo".

To open it, click **Done**, open **System Settings > Privacy & Security**,
scroll down to the message about Halo, click **Open Anyway** and confirm with
your password.

> [!TIP]
> You can remove the quarantine flag in Terminal instead, then open Halo
> normally:
>
> ```bash
> xattr -dr com.apple.quarantine /Applications/Halo.app
> ```

## Linux

Unpack `halo-x.y.z-linux-x64.tar.gz` and run `./halo`. It needs OpenGL and
either X11 or Wayland.

## Optional tools

Halo opens and edits files without any of these. Put the ones you want on
`PATH`:

| Tool | What it is for |
| --- | --- |
| `git` | Source control |
| `gh` | Pull requests |
| `claude`, `codex` | The AI panel |
| A [language server](features.md#language-servers) for each language | Diagnostics and completion |
