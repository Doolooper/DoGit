<p align="center"><img src="assets/icon/icon-128.png" width="96" alt="DoGit icon"></p>

# DoGit

[![CI](https://github.com/Doolooper/DoGit/actions/workflows/ci.yml/badge.svg)](https://github.com/Doolooper/DoGit/actions/workflows/ci.yml)

A small, fast desktop Git GUI written in Rust, for Windows, macOS and Linux.

DoGit shows the history of a repository as a commit graph, lets you look at
any commit and its diffs, and covers the everyday work: staging, committing,
switching branches, fetch, pull and push. It reads the repository with
[gitoxide](https://github.com/GitoxideLabs/gitoxide) and does every write
through your own `git`, so your config, hooks, credentials and SSH keys apply
as they do on the command line.

## Features

- **History**: a commit graph that stays smooth with hundreds of thousands of
  commits, search with filters, file history, blame, compare and bisect.
- **Diffs**: in one column or side by side, with syntax highlighting, changed
  words marked, word wrap, and find.
- **Staging**: files, folders, hunks or single lines; amend, discard, stashes
  and patches.
- **Branches**: checkout, merge, rebase, interactive rebase, cherry-pick,
  worktrees, and help with conflicts.
- **Remotes**: fetch, pull and push with progress, auto-fetch, and force push
  with lease.
- **Ways back**: undo the last commit, or go back to where HEAD has been.
- **Nothing hidden**: a list of every git command DoGit ran, and what git
  answered.
- **Fits in**: a shortcut for every action, light and dark themes, your own
  fonts, and a place in the tray or menu bar (Windows, macOS).
- **Small and quick**: one binary, 8.9 MB on macOS, 10.7 MB on Windows and
  20 MB on Linux (0.2.1). On a repository of 250,000 commits the history is
  there 0.7 s after launch, with about 200 MB of memory (measured on macOS,
  see [docs/GPUI.md](docs/GPUI.md)).

**[All features in detail](docs/FEATURES.md)** · **[What changed in each release](CHANGELOG.md)**

## Installing

**Windows** (10 and 11, x64): `winget install Doolooper.DoGit` (once the
first release is in winget), or download `DoGit-<version>-setup-x64.exe`
from the [Releases](https://github.com/Doolooper/DoGit/releases) page and
run it. DoGit needs [Git for Windows](https://git-scm.com/download/win)
(winget installs it with DoGit).

The installer puts DoGit in `%LOCALAPPDATA%\Programs\DoGit`, for you
alone, without asking for an administrator. It adds DoGit to the Start menu
and, unless you untick it, **Open in DoGit** to folders in File Explorer (on
Windows 11 under "Show more options"). A folder inside a repository opens
that repository, in the running DoGit if there is one. Installing a newer
version over it keeps your settings; so does uninstalling (Settings → Apps),
which also removes the Explorer entry and **Start with Windows**.

- For everyone on the computer, into Program Files (needs an
  administrator): `DoGit-<version>-setup-x64.exe /ALLUSERS`.
- Silent: `/VERYSILENT /SUPPRESSMSGBOXES`, with `/TASKS=explorer` or
  `/TASKS=explorer,desktopicon` to choose the extras.
- Without installing: `DoGit-<version>-windows-x64.zip` holds the same
  `dogit.exe`.

Until the releases are signed, SmartScreen says "Windows protected your
PC" the first time: **More info**, then **Run anyway**. `SHA256SUMS.txt`
beside the downloads has their checksums.

macOS and Linux: build from source (below) for now.

## Building

You need a recent stable [Rust](https://rustup.rs/) toolchain and `git` on
your `PATH`.

```sh
cargo build --release
```

The binary is `target/release/dogit` (`dogit.exe` on Windows). Open a
repository from the app, or pass its path:

```sh
cargo run --release -- /path/to/repo
```

`dogit [path]` opens that repository; with no path, the current folder if
it is a repository, otherwise the last one used. If DoGit is already
running, that copy comes forward and opens it instead. `--hidden` starts
in the tray or menu bar without a window (what "start at sign-in" uses).

On Windows, the Rust MSVC toolchain needs the Visual Studio "Desktop
development with C++" workload (or the standalone Build Tools). Linux needs
`libwayland-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libxcb1-dev`
and `libfontconfig-dev`.

## Configuration

Settings are in the gear menu and in `~/.config/DoGit/config.toml`, which
DoGit creates on first start with every setting explained. Every shortcut can
be changed there; F1 lists them. A few to start with (Ctrl for ⌘ on Windows
and Linux):

| Action | Shortcut |
|---|---|
| Open or switch repository | ⌘O |
| Switch branch | ⌘B |
| History / Changes / Stashes | ⌘1 / ⌘2 / ⌘3 |
| Search the history | ⌘F |
| Stage or unstage what is selected | Space |
| Commit | ⌘Enter |
| Fetch / Pull / Push | ⇧⌘F / ⇧⌘L / ⇧⌘P |

**[All settings and shortcuts](docs/CONFIGURATION.md)**

## Development

```sh
cargo test
cargo clippy --release --all-targets
```

[CI](.github/workflows/ci.yml) runs both on Windows, Linux and macOS for
every push and pull request, and reports the release binary size.

- [docs/FEATURES.md](docs/FEATURES.md): every feature in detail.
- [docs/CONFIGURATION.md](docs/CONFIGURATION.md): settings and shortcuts.
- [docs/STEPS.md](docs/STEPS.md): the build plan, the architecture (which
  file does what) and measured numbers.
- [docs/UI.md](docs/UI.md): the UI design.
- [docs/GPUI.md](docs/GPUI.md): what was measured and learned about GPUI, the
  UI framework.
- [docs/LATER.md](docs/LATER.md): ideas not yet scheduled.

Git work and layout math live in UI-free modules with unit tests; the
views only draw and handle input. Dependencies are trimmed on purpose to
keep the binary small.

## Status

Early and in active development, on macOS. The window is drawn with
[GPUI](https://www.gpui.rs/) since step 29 of
[docs/STEPS.md](docs/STEPS.md); release 0.1.0 was still the version drawn
with egui. CI builds and tests this one on Windows and Linux too (no tray on
Linux: closing the window quits), but it has not been tried there by hand
yet.

## License

[MIT](LICENSE)
