<p align="center"><img src="assets/icon/icon-128.png" width="96" alt="DoGit icon"></p>

# DoGit

A small, fast desktop Git GUI written in Rust, for Windows, macOS and Linux.

DoGit shows the history of a repository as a commit graph, lets you look at
any commit and its diffs, and covers the everyday work: staging, committing,
switching branches, fetch, pull and push. It reads the repository with
[gitoxide](https://github.com/GitoxideLabs/gitoxide) and does every write
through your own `git`, so your config, hooks, credentials and SSH keys apply
as they do on the command line.

## Features

- **History**: commit graph with branch and tag badges, virtualized so
  repositories with hundreds of thousands of commits scroll smoothly;
  "Current branch only" view; commit details with the changed files as a
  folder tree, and a diff for each file.
- **Changes**: unstaged and staged files as folder trees; stage or unstage
  a file, a folder or everything; commit with a summary and details.
- **Branches**: a branch window with search, the branch tree and checkout.
- **Repositories**: a repository window with pinned and recent repositories.
- **Remotes**: fetch, pull and push (or publish a new branch) with progress
  and Cancel.
- **Keyboard**: arrow keys in every list and tree, and configurable
  shortcuts for every action (see below).
- **Tray / menu bar**: on Windows and macOS, closing the window can keep
  DoGit running in the tray (menu bar on macOS), with Show, recent
  repositories, Fetch and Quit in its menu.
- **Stays current**: commits, checkouts, branches and fetches made in a
  terminal or editor show up on their own.
- **One window**: launching DoGit again (`dogit <path>` too) brings the
  running copy forward and opens that repository there.
- **Start at sign-in** (Windows, macOS): a checkbox in the settings menu
  starts DoGit hidden in the tray or menu bar when you sign in.
- **Light and dark theme**, following the system by default.
- **Small and quick**: about 6 MB as a single binary. On a 252k-commit
  repository the history loads in about 0.6 s and the app uses about
  151 MB of private memory (measured on Windows, see
  [docs/STEPS.md](docs/STEPS.md)).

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

On Windows, the Rust MSVC toolchain needs the Visual Studio "Desktop
development with C++" workload (or the standalone Build Tools).

## Configuration

DoGit creates `~/.config/DoGit/config.toml` (or `$XDG_CONFIG_HOME/DoGit`)
on first start, with every setting, its default and a comment. It reads the
file again whenever its window comes to the front, so edits apply without a
restart. The gear menu in the toolbar has **Edit config file**, and F1 lists
every shortcut and any problems in the file.

```toml
[general]
theme = "system"        # "system", "light" or "dark"
zoom = 1.0              # 0.5 to 3.0
close_to_tray = "ask"   # "ask", true or false (Windows, macOS)

[keys]
fetch  = "Cmd+Shift+F"
reload = ["F5", "Cmd+R"]  # several keys
commit = []               # no key
```

Modifiers are `Cmd`, `Ctrl`, `Alt` (`Option`) and `Shift`. `Cmd` is the
Command key on macOS and Ctrl on Windows and Linux; `Ctrl` is always the
Control key.

### Default shortcuts

| Action | macOS | Windows / Linux |
|---|---|---|
| Open or switch repository | ⌘O | Ctrl+O |
| Switch branch | ⌘B | Ctrl+B |
| History / Changes | ⌘1 / ⌘2 | Ctrl+1 / Ctrl+2 |
| Reload | F5, ⌘R | F5, Ctrl+R |
| Fetch / Pull / Push | ⇧⌘F / ⇧⌘L / ⇧⌘P | Ctrl+Shift+F / L / P |
| Stage or unstage the selected file or folder | Space | Space |
| Stage all / Unstage all | ⇧⌘S / ⇧⌘U | Ctrl+Shift+S / U |
| Commit | ⌘Enter | Ctrl+Enter |
| Zoom in / out / actual size | ⌘= / ⌘- / ⌘0 | Ctrl+= / Ctrl+- / Ctrl+0 |
| Keyboard shortcuts | F1 | F1 |
| Quit | ⌘Q | Ctrl+Q |

In lists (not configurable): Up/Down, Page Up/Down and Home/End move the
selection, Left/Right close or open folders, and Tab / Shift+Tab move
between lists.

## Development

```sh
cargo test --release
cargo clippy --release --all-targets
```

[CI](.github/workflows/ci.yml) runs both on Windows, Linux and macOS for
every push and pull request, and reports the release binary size.

- [docs/STEPS.md](docs/STEPS.md): the build plan, the architecture (which
  file does what) and measured numbers.
- [docs/UI.md](docs/UI.md): the UI design.
- [docs/LATER.md](docs/LATER.md): ideas not yet scheduled.

Git work and layout math live in UI-free modules with unit tests; the egui
views only draw and handle input. Dependencies are trimmed on purpose to
keep the binary small.

## Status

Early and in active development. Used on Windows and macOS; Linux is
supported by the code but not tested yet.

## License

[MIT](LICENSE)
