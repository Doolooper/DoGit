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

- **History**: commit graph with branch and tag badges, virtualized so
  repositories with hundreds of thousands of commits scroll smoothly;
  "Current branch only" view (⇧⌘B / Ctrl+Shift+B); commit details with the changed files as a
  folder tree, and a diff for each file. Right-click a commit to copy its
  hash or message, check it out, put a branch or tag on it (a tag with a
  message is an annotated one), cherry-pick or revert it, merge it into the
  current branch or rebase the current branch onto it, rebase the commits
  after it interactively, or reset the
  current branch to it. "Undo commit" takes back the last commit while no
  remote branch has it: its changes stay staged, and its message goes back
  to the commit box.
- **Search** (⌘F / Ctrl+F): filters the history as you type, by summary,
  author, hash, branch or tag, with the matches highlighted. A word that is
  nowhere is looked for by its letters: "tlbr" finds "toolbar". Enter and
  Shift+Enter go through them; Esc shows the whole history again at the
  commit you found. "Full messages" looks in the whole commit messages, not
  only their first line. Filters go among the words: `author:` (name or
  email), `after:` and `before:` (`2024`, `2024-03` or `2024-03-15`) and
  `path:` (a file or folder), `code:` for commits that add or remove a
  text in their changes, as `git log -S`, and `regex:` for those that add
  or remove a line a regular expression matches, as `git log -G` (both
  shown as they are found); quote a value with spaces. "Match case" finds only what is typed in its case;
  with "Only matches" off, the whole history stays and the others are
  dimmed, and Enter goes from match to match. A list under the box offers
  the filters, then authors, files and dates: Tab or a click takes one. A
  branch or tag whose name matches has the match marked in its badge.
- **Find in a diff or blame** (⌥⌘F / Ctrl+Alt+F, the magnifying glass above
  it, or ⌘F / Ctrl+F after a click into it): marks every match, and Enter and
  Shift+Enter go through them; Match case and Whole words narrow them.
- **Bisect**: right-click a commit where something is broken, Bisect: mark
  bad, then one from before it broke, Bisect: mark good. Git checks out the
  commit halfway between; a bar above the history says which and how many
  are left, with Good, Bad and Skip for it, until it names the first bad
  commit (Show selects it). The marked commits have badges. Stop (or Done)
  goes back to what was checked out (`git bisect reset`).
- **File history and blame**: right-click a file for its history across
  renames, or a folder for the commits that changed a file in it; the Diff | Blame switch shows who last changed each line, and
  clicking a line's commit goes there. In Changes it blames the working
  copy, with the lines not committed yet marked. Tab goes into the blame's
  lines, Up and Down move, and Enter goes to the line's commit.
- **Changed words** are marked inside the changed lines of a diff, and every
  file in a list shows how many lines it adds and removes.
- **Syntax highlighting** in diffs and blame for nearly thirty languages
  (Rust, C/C++, C#, Java, Kotlin, Swift, Dart, Go, Zig, JavaScript/TypeScript,
  Python, Ruby, Elixir, Haskell, PHP, shell, SQL, config files, HTML/XML,
  CSS, Markdown and more), nested block comments included where the
  language has them. **Code colours** in the settings menu turns it off.
- **Whitespace**: **Show whitespace** in the settings menu draws spaces as
  `·` and tabs as `→` in diffs and blame (tabs are four columns wide). The
  ¶ switch above a diff (⌥⌘W / Ctrl+Alt+W) leaves out changes of
  whitespace, as `git diff -w`, in every diff, until it is switched off
  again. Lines staged, unstaged or discarded from such a diff leave the
  whitespace of the others as it is.
- **Whole file**: the switch beside ¶, a line with arrows away from it (⌥⌘U /
  Ctrl+Alt+U) shows every line of the file in diffs, the changes among
  them, instead of only the lines around the changes; the setting is kept.
- **Side by side**: the third switch, two columns (⌥⌘B / Ctrl+Alt+B), draws
  diffs with the old file on the left and the new one on the right: lines
  removed beside the lines added in their place, blank where one side has
  more. Lines are picked to stage on either side; the setting is kept. Drag
  the line between the two sides to give one more room (double-click it for
  halves again); long lines scroll sideways on both sides together.
- **Word wrap**: the fourth switch, a line that turns back (⌥⌘Z / Ctrl+Alt+Z),
  wraps the long lines of diffs, in one column and side by side, instead of
  scrolling sideways; the setting is kept.
- **Changes on the scrollbar**: a diff's scrollbar is marked green where lines
  are added and red where they are removed; click a mark to go there.
- **Copy text**: drag over the code of a diff or a blame to select text
  (double-click for a word, three clicks for a line, Shift+click to go on
  from there; held above or below the diff, it scrolls), then ⌘C / Ctrl+C. ⌘A /
  Ctrl+A selects all of it. A right-click has Copy (or Copy line, with
  nothing selected) and Select all. The `+` and `−` signs, line numbers and hunk headers are
  left out, and side by side only the side it began on is copied.
- **Ignore**: right-click a file or folder that is not tracked, in
  Changes, and pick "Ignore" (just that path) or "Ignore all *.log files"
  (by its extension); the line goes into the repository's `.gitignore`.
- **Diff tool**: with a diff tool in your git config (`diff.guitool`,
  `diff.tool`, or else the merge tool), a file's menu has "Open in <tool>"
  (View → Open in Diff Tool, ⇧⌘D / Ctrl+Shift+D): `git difftool` on the
  file in Changes (unstaged against staged, or staged against the last
  commit; not a new file), or in a commit's files against its parent (or
  in a comparison, between the two). DoGit goes on while it is open.
- **Patches**: right-click a commit and pick "Copy as patch", "Save as
  patch…" (a `.patch` file, as `git format-patch` writes it) or "Save as
  patches up to the current commit…" (a file each, into a folder; merges
  are left out). Repository → Apply Patch… (⇧⌘I / Ctrl+Shift+I) applies a
  patch file: a plain diff changes the working copy (`git apply`), one from
  `git format-patch` becomes commits (`git am --3way`; on a conflict,
  Changes shows it, to resolve and Continue). A file's menu has "Copy diff
  as patch", in Changes and in a commit's files; with lines of a diff
  picked in Changes (click a changed line, or drag over the line numbers),
  the copy button above it (⌘C / Ctrl+C) copies only
  those, as a patch that makes only their changes.
- **Changes**: unstaged and staged files as folder trees, with a line
  between them that can be dragged; stage or unstage
  a file, a folder or everything, or single hunks and lines of the diff;
  commit with a summary and details (a summary over 50 characters, or a
  second line that is not empty, is pointed out beside the Commit button),
  or amend the last commit. With a `commit.template` in your git config, an
  empty commit box starts with it, the cursor at the top (its `#` lines are
  left out of the commit, and the template alone is not a message).
  Co-author… lists the people of the recent commits, searched by name or
  email, and adds a `Co-authored-by:` line for the one picked. Discard the
  changes of a file, a folder, a hunk, some lines or everything that is not
  staged, after a question.
- **Conflicts**: when a merge, pull, cherry-pick, revert or rebase stops on
  conflicts, Changes shows what is in progress and each conflicted file:
  mark it resolved, take our or their version, open it in your editor or
  merge tool, then Continue or Abort. Enter on a conflicted file opens
  those choices. Git's message for the commit Continue makes is put in the
  commit box, to edit first. A cherry-pick, revert or rebase can
  also Skip the commit it stopped on, after a question.
- **Stashes**: stash the working copy from Changes or Stashes (with or
  without untracked files, or only what is staged), see each stash's files
  and diffs, and apply, pop or drop it, or make a new branch from it (at the
  commit it was made on, with its changes). For a stash with staged changes,
  "Restore what was staged" (on at first) brings them back staged.
- **Branches**: a branch window with search, the branch tree and checkout.
  "New branch…" makes one from the selected branch or tag. Right-click a
  branch to rename, push or delete it (or a tag, to push or delete it), also
  delete one on a remote; before deleting it says how many commits are on no
  other branch or tag. Push sends a branch, checked out or not, to the
  branch it follows (or makes it on `origin` and follows it), and a tag to
  `origin`, after a question. An annotated tag says "annotated" in the list;
  selected, its tagger, date and message show under it. A local branch behind or ahead of the branch it
  follows shows how far (↓3 ↑1, as last fetched); one that is only behind,
  and not checked out, has "Fast-forward to upstream" in its menu, which
  moves it without checking it out.
- **Merge and rebase**: right-click a branch or tag in the branch window to
  merge it into the current branch or rebase the current branch onto it.
  A question says how many commits come in or are made again; a merge that
  could just move up can still make a merge commit. When it stops on
  conflicts, Changes opens with them, to resolve and Continue. The history's
  commit menu does the same for a commit.
- **Interactive rebase**: right-click a commit of the current branch and
  pick "Interactive rebase from here…". The commits after it are listed,
  oldest first: pick (P), squash (S) or fix up (F) into the commit above,
  or drop (D) each one, move them with Alt+↑ and Alt+↓, and change the
  selected one's message below the list. When it stops on conflicts,
  Changes opens with them, to resolve and Continue.
- **Undo history**: the toolbar's undo arrow (⇧⌘H / Ctrl+Shift+H, or
  Repository → Undo History…) lists where HEAD has been, newest first
  (`git reflog`): commits, resets, rebases, amends, checkouts. Go back to
  one (R, `git reset --keep`, which keeps uncommitted changes), keep one
  that no branch has on a new branch (B), or show it in the history
  (Enter).
- **Compare**: right-click a commit and pick "Compare with the current
  commit", or "Choose for comparing" and then "Compare with the chosen
  commit" on another, to see the files and diffs between the two. In the
  branch window, "Compare with the current branch" shows what a branch has
  that the current one has not (`git diff main...topic`); Swap turns it
  round, Esc goes back.
- **Repositories**: a repository window with pinned and recent repositories.
  Clone… clones one from a URL into a new folder, with git's progress and
  Stop; New… makes a new, empty repository (`git init`). Either opens it.
- **Worktrees**: Worktree… in the repository window checks out a branch of
  the open repository in another folder (`git worktree add`; a branch that
  is not there yet is made at the current commit), beside the repository
  and named after the branch unless another folder is chosen, then opens
  it. When the repository has worktrees, they are listed at the top of the
  window, with their branches: Enter opens one, Del (asked twice) takes one
  away with its folder, not its branch; git refuses while it has
  uncommitted changes. One whose folder was deleted by hand is forgotten
  the same way (`git worktree prune`).
- **Remotes**: fetch, pull and push (or publish a new branch) with progress
  and Cancel. The arrow beside Fetch lists the ways to fetch, each with its
  command (`git fetch`, `--all`, `--all --prune`, `--all --prune --tags`, and
  each remote when there are several): Enter runs one once, its pin or
  Ctrl+Enter makes it what Fetch runs (`fetch` in the config). The arrow beside Push asks for the remote and the branch there.
- **Auto-fetch**: off at first; in the settings menu (or `auto_fetch` in the
  config) it fetches the current remote (`git fetch --no-prune`) or all of
  them (`git fetch --all --no-prune`) every 1, 5, 10, 15, 30 or 60 minutes
  (`auto_fetch_minutes`, any from 1 to 120). It never prunes, even with
  `fetch.prune` set; it counts from the last fetch or pull, waits while
  another runs, and asks for no password (a credential manager is told not
  to). It is quiet: the history only changes when something came, and a
  failure is shown once, until it works again; each run is in the Git
  commands.
  When a push is refused because commits were amended, rebased or
  reset, force push with lease, after a question that says how many commits
  it drops.
  "Remotes…" in the branch window (⇧⌘R / Ctrl+Shift+R, or Repository →
  Remotes…) lists them with their URLs: add one (A, fetched at once), change
  its URL (E), rename it (R) or remove it (Delete), with `git remote`.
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
- **Git commands**: View → Git Commands… (⇧⌘G / Ctrl+Shift+G, or Git
  commands in the settings menu) lists every git command DoGit ran, the
  newest first, with ✓ or ✗, which repository, how long it took and when.
  Click one for what git printed. Changes only leaves out the status, log,
  diff and other reads that run all the time. It follows new commands while
  open; Copy puts them on the clipboard, Clear empties it. The last 300 are
  kept, in memory only. Dock makes it a panel along the bottom of the window
  (drag its top edge to size it, × or Ctrl+Shift+G to hide it, Escape to go
  back to the list), with icons for Copy, Clear, Float (back to a window)
  and Hide. Docked, it shows as
  DoGit starts.
- **Error log**: failed git commands, repositories that fail to load and
  crashes are written to a log file, for reporting a problem after its
  message is gone (see Configuration).
- **Light and dark theme**, following the system by default, each with
  presets (**Paper**, warm, for light; **Dim**, softer, for dark) and an
  **accent colour** for selections and the current branch (presets in the
  settings menu, or any colour in the config file). On macOS and Windows
  the toolbar is the title bar, with the window buttons in it.
- **Fonts**: any installed font, by name, or a font file, for the UI and
  for code, and a code size of its own (in the config file).
- **Small and quick**: a single binary of 7.6 MB on macOS, 9.4 MB on
  Windows and 18.4 MB on Linux. On a repository of 250,000 commits the
  history is there 0.7 s after launch, and the app uses about 200 MB of
  memory (measured on macOS, see [docs/GPUI.md](docs/GPUI.md)).

## Installing

**Windows** (10 and 11, x64): `winget install Doolooper.DoGit` (once the
first release is in winget), or download `DoGit-<version>-setup-x64.exe`
from the [Releases](https://github.com/Doolooper/DoGit/releases) page and
run it. DoGit needs [Git for Windows](https://git-scm.com/download/win)
(winget installs it with DoGit).

The installer puts DoGit in `%LOCALAPPDATA%\Programs\DoGit`, for you
alone, without asking for an administrator; it adds DoGit to the Start menu and, unless you untick it,
**Open in DoGit** to folders in File Explorer (on Windows 11 under "Show
more options"). A folder inside a repository opens that repository, in the
running DoGit if there is one. Installing a newer version over it keeps
your settings; so does uninstalling (Settings → Apps), which also removes
the Explorer entry and **Start with Windows**.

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

DoGit creates `~/.config/DoGit/config.toml` (or `$XDG_CONFIG_HOME/DoGit`)
on first start, with every setting, its default and a comment. It reads the
file again whenever its window comes to the front, so edits apply without a
restart. The gear menu in the toolbar has **Edit config file**, and F1 lists
every shortcut and any problems in the file. Shortcuts that came with a newer
DoGit are added to `[keys]` as it starts; your own lines stay as they are, and
a key you gave to another action is not used for a new one.

The settings menu also has **When closed**: ask, keep running in the tray /
menu bar, or quit (the `close_to_tray` line below), and **Open at login** (macOS) /
**Start with Windows**, which is kept by the system itself (a LaunchAgent
on macOS, the `Run` registry key on Windows), not in this file.

Failed git commands, repositories that fail to load and crashes are
written, with the time (UTC), to `dogit.log` in DoGit's settings folder
(`~/Library/Application Support/DoGit` on macOS, `%APPDATA%\DoGit` on
Windows, `~/.config/dogit` on Linux). **Show log** in the settings menu
lists them, newest first, with Copy and Open log folder, for reporting a
problem after its message is gone.

```toml
[general]
theme = "system"        # "system", "light" or "dark"
light_theme = "paper"   # "light" or "paper"
dark_theme = "dim"      # "dark" or "dim"
accent = "#2f6fd6"      # selections and the current branch; "" for the theme's
zoom = 1.0              # 0.5 to 3.0
ui_font = "Inter"       # an installed font's name or a font file; "" built in
code_font = 'C:\Fonts\JetBrainsMono.ttf'  # single quotes: backslashes as written
code_size = 13          # code text in points at zoom 1.0 (8 to 24)
highlight = true        # colour code in diffs and blame by its language
show_whitespace = false # draw spaces as · and tabs as →
ignore_whitespace = false  # leave changes of whitespace out of diffs
whole_file = false         # show every line of the file in diffs
side_by_side = false       # show diffs as two columns, old and new
word_wrap = false          # wrap long lines in diffs
dock_git_commands = false  # the Git commands as a panel along the bottom
fetch = "all-prune"        # what Fetch runs: "current", "all", "all-prune", "all-prune-tags"
auto_fetch = "off"         # fetch by itself, never pruning: "off", "current" or "all"
auto_fetch_minutes = 10    # every how many minutes (1 to 120)
close_to_tray = "ask"   # "ask", true or false (Windows, macOS)

[keys]
fetch  = "Cmd+Shift+F"
reload = ["F5", "Cmd+R"]  # several keys
commit = []               # no key
```

Modifiers are `Cmd`, `Ctrl`, `Alt` (`Option`) and `Shift`. `Cmd` is the
Command key on macOS and Ctrl on Windows and Linux; `Ctrl` is always the
Control key.

`show_window` works in every app (Windows and macOS). It needs Cmd, Ctrl or
Alt, and a letter, a digit, a function key or a key like Space or Home; on
macOS letters are where a US keyboard has them. Windows gives it to one app
only: F1 says so when another has the key.

### Default shortcuts

| Action | macOS | Windows / Linux |
|---|---|---|
| Open or switch repository | ⌘O | Ctrl+O |
| Switch branch | ⌘B | Ctrl+B |
| History / Changes / Stashes | ⌘1 / ⌘2 / ⌘3 | Ctrl+1 / Ctrl+2 / Ctrl+3 |
| Reload | F5, ⌘R | F5, Ctrl+R |
| Undo history (where HEAD has been) | ⇧⌘H | Ctrl+Shift+H |
| Fetch / Pull / Push | ⇧⌘F / ⇧⌘L / ⇧⌘P | Ctrl+Shift+F / L / P |
| Choose where to push | ⌥⌘P | Ctrl+Alt+P |
| Remotes: add, rename, remove, change their URLs | ⇧⌘R | Ctrl+Shift+R |
| The git commands DoGit ran, and what git answered | ⇧⌘G | Ctrl+Shift+G |
| Apply a patch file | ⇧⌘I | Ctrl+Shift+I |
| Open the selected file's changes in the diff tool | ⇧⌘D | Ctrl+Shift+D |
| Stage or unstage the selected file, folder or lines | Space | Space |
| Stage all / Unstage all | ⇧⌘S / ⇧⌘U | Ctrl+Shift+S / U |
| Discard the changes of the selected file, folder or lines | Delete (⌦), ⌘⌫ | Delete, Ctrl+Backspace |
| Commit | ⌘Enter | Ctrl+Enter |
| Amend the last commit, or not | ⇧⌘A | Ctrl+Shift+A |
| Stash the changes | ⇧⌘T | Ctrl+Shift+T |
| Search the history | ⌘F | Ctrl+F |
| Find in the diff or blame | ⌥⌘F | Ctrl+Alt+F |
| Show the current branch only, or everything again | ⇧⌘B | Ctrl+Shift+B |
| Right-click menu of the selected commit, file, stash or branch | ⇧F10 | Shift+F10, Menu key |
| Write the commit message | ⌃M | Ctrl+M |
| Show the blame of the selected file, or its diff | ⌥⌘L | Ctrl+Alt+L |
| Ignore whitespace in diffs, or not | ⌥⌘W | Ctrl+Alt+W |
| Show the whole file in diffs, or not | ⌥⌘U | Ctrl+Alt+U |
| Show diffs side by side, or not | ⌥⌘B | Ctrl+Alt+B |
| Wrap long lines in diffs, or not | ⌥⌘Z | Ctrl+Alt+Z |
| Zoom in / out / actual size | ⌘= / ⌘- / ⌘0 | Ctrl+= / Ctrl+- / Ctrl+0 |
| Keyboard shortcuts | F1 | F1 |
| Bring DoGit forward from any app, also from the tray or menu bar | ⌃⌥⇧G | Ctrl+Alt+Shift+G (Windows) |
| Quit | ⌘Q | Ctrl+Q |

In lists (not configurable): Up/Down, Page Up/Down and Home/End move the
selection, Left/Right close or open folders, and Tab goes from the history
to a commit's files and back. Esc leaves a search, or a file's history, for the whole
history.

In the branch window, ⌘N / Ctrl+N makes a branch from the selected one, F2
renames it and Delete, while the search is empty, deletes it after a question.

In Stashes, Enter opens the selected stash's menu (apply, pop, new branch,
drop), Delete drops it after a question, and Tab goes to its files and back.

With the blame shown, Tab goes on to its lines; Enter goes to the commit
of the line. In the conflicts list, Enter opens a file's Resolve menu.

In Changes, Esc goes from the commit message back to the files, and Tab from
the files to the diff and back. There, Up/Down
pick a hunk, Right goes to single lines and Left back to the hunk, and
Shift+Up/Down pick more. With the mouse, click or drag over changed lines;
Shift+click picks up to a line, ⌘/Ctrl+click adds one or takes it out, and
a click on a hunk's header picks all of it.

## Development

```sh
cargo test
cargo clippy --release --all-targets
```

[CI](.github/workflows/ci.yml) runs both on Windows, Linux and macOS for
every push and pull request, and reports the release binary size.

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
