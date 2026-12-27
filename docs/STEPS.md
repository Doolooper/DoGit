# DoGit: build steps

DoGit is a small, fast desktop Git GUI for Windows, Linux and macOS.
This file tracks what we build and in what order. Steps 1 to 28 were built
with egui, and their text names its files (`app.rs`, `worktree_view.rs` and
others); since step 29 the window is drawn with
[GPUI](https://www.gpui.rs/), the UI framework behind the Zed editor. What
that move measured and taught is in [GPUI.md](GPUI.md).

## Current stack

| Layer | Choice | Why |
|---|---|---|
| UI | `gpui` 0.3 (Metal, Direct3D, wgpu on Linux) | GPU-drawn, redraws only on a change, and its windows can be tested without a screen |
| Git reads | `gix` (gitoxide) 0.91 | Pure Rust, fast history, refs and status |
| Git writes and status | `git` CLI | Uses the user's own config, credentials, SSH keys and hooks |
| Errors | `anyhow` | Simple error chains shown in the toolbar |
| Config | Own small TOML reader (`src/config.rs`) | No `toml`/`serde` in the binary; rewrites one line and keeps comments |
| Tray / menu bar | `tray-icon` 0.28 (with `muda` menus), Windows and macOS only | No GTK; Linux has no tray |
| Watching `.git` | `notify` 9 (FSEvents, ReadDirectoryChangesW, inotify) | Changes made in a terminal show up on their own |
| Single instance, start at sign-in | Standard library only (localhost socket; LaunchAgent file, `reg.exe`) | No new crates |
| CI | GitHub Actions on Windows, Linux and macOS | Tests, clippy, binary size |

Release builds are size-optimized (`opt-level = "s"`, `lto`, `codegen-units = 1`, `strip`,
`panic = "abort"`) in `Cargo.toml`.

## Architecture rule: keep the UI thin

Everything that is not drawing lives in UI-free modules. It made the switch
from egui cheap: no Git or layout code had to change for it.

| File | Contains | Depends on UI? |
|---|---|---|
| `src/git.rs` | Opening a repo, reading refs and history into plain structs (`RepoData`, `CommitInfo`, `RefInfo`), time formatting | No |
| `src/graph.rs` | Commit graph lane layout (`Graph`), stored compactly as per-row lines plus pass-through spans; `Graph::row` gives a row's `Segment`s | No |
| `src/diff.rs` | Changed files of a commit (`FileChange`), line diffs with context (`FileDiff`, `DiffLine`), whitespace ignored or the whole file if asked (`Options`), the rows side by side (`Pair`), and counting the lines of many files | No |
| `src/whitespace.rs` | A line of code as drawn: tabs as four columns, spaces and tabs as `·` and `→` when shown, and where each byte went (tested) | No |
| `src/words.rs` | Which removed line an added one replaces, and the words that differ (tested) | No |
| `src/stop.rs` | Tells work on other threads that nobody waits for it any more | No |
| `src/worktree.rs` | Working-copy status (porcelain v2 parser), stage/unstage/commit/amend via the `git` CLI, local-change diffs | No |
| `src/ignore.rs` | The `.gitignore` line for a path or an extension, escaped, and adding it to the repository's `.gitignore` (tested) | No |
| `src/discard.rs` | Discarding unstaged changes: what is asked first, and the git commands (tested) | No |
| `src/difftool.rs` | The diff tool from git's config and what `git difftool` is asked for a file: unstaged, staged, or between two commits (tested) | No |
| `src/patches.rs` | Patches: commits saved with `git format-patch`, a patch file applied (`git apply`, or `git am --3way` for one from format-patch), and a file's changes, or picked lines of them, as patch text (tested) | No |
| `src/partial.rs` | Staging, unstaging and discarding some lines: which are picked in a diff, and the file with only those changed (tested) | No |
| `src/remote.rs` | Fetch/pull/push/publish via the `git` CLI with streamed progress lines and cancellation; force push with lease and what is asked before it; auto-fetch and the remote refs it changed (tested) | No |
| `src/push_to.rs` | Pushing to a chosen remote and branch: what there is to choose, where it starts, the git arguments (tested) | No |
| `src/fuzzy.rs` | Fuzzy matcher (best alignment, segment and run bonuses, highlight positions), and the stricter one of the history search | No |
| `src/branches.rs` | Branch/tag tree by `/` and the folder a row is in, flat search, checkout plans and `git switch` | No |
| `src/branch_ops.rs` | Deleting a branch (also on its remote) or tag, renaming a branch, making one, pushing a branch or tag, what annotated tags say, how far each branch is from its upstream, and a fast-forward without checkout: what is asked first, the checks of a new name, the git commands (tested) | No |
| `src/repos.rs` | Pinned / recent / last repository list in `repos.txt`, settings folder, current branch from `HEAD` | No |
| `src/badges.rs` | Which badges a history row shows: upstream merging, important remotes, order, 3-badge limit, `+N` | No |
| `src/file_tree.rs` | Folder-tree rows for the changed-file lists: merged single-folder chains, collapsing, files per folder | No |
| `src/palette.rs` | The app's own colours per theme preset as plain numbers (graph lanes, change letters, diff rows, badges, code; panels and text of Paper and Dim), and the contrast rules the tests hold them to | No |
| `src/presets.rs` | Names of the theme presets, the accents offered, and the luminance arithmetic that keeps an accent readable | No |
| `src/config.rs` | The config file `~/.config/DoGit/config.toml`: created with defaults, a small TOML reader, theme and its presets, accent, zoom, fonts and `[keys]`, rewriting one line on change, adding shortcuts it does not have yet, reload when it changes | No |
| `src/actions.rs` | The configurable actions: names in the config, descriptions, where they listen, default keys | No |
| `src/key_names.rs` | The names of keys in the config | No |
| `src/shortcuts.rs` | The keys of the actions: parsing `Cmd+Shift+F`, conflicts, labels (`⇧⌘F` on macOS, `Ctrl+Shift+F` elsewhere) | No |
| `src/nav.rs` | The fixed list keys (arrows, Page Up/Down, Home/End): list and folder-tree moves, stepping over headers | No |
| `src/highlight.rs` | Syntax highlighting: languages by file name, a scanner per line with the state carried between lines, block comments nested where the language does (tested) | No |
| `src/errlog.rs` | The error log: failed git commands, load failures and panics appended to `dogit.log` with the time, moved aside past 1 MB, and read back newest first (tested) | No |
| `src/file_history.rs` | One file's commits across renames and copies, a name at a time and newer names first, a folder's commits, and a file's blame (`git blame --porcelain`) in a commit or the working copy, parsed (tested) | No |
| `src/rows.rs` | The rows a diff is drawn in: where long lines wrap, how many rows each line or pair takes, which line a row shows, and how wide the two sides are (tested) | No |
| `src/selection.rs` | Text selected in a diff or blame: characters, words or lines, on one side of a diff side by side, and what is copied (tested) | No |
| `src/find.rs` | Where a text is in the lines of a diff or blame (match case, whole words), and the match after a place (tested) | No |
| `src/search.rs` | History search: words of a query matched in summary, author, hash start and ref names, ignoring case, and in whole messages if asked, with the offsets to highlight; the filters narrow the commits first (tested) | No |
| `src/filters.rs` | The search's filters (`author:`, `after:`, `before:`, `path:`, `code:`, `regex:`): the text split into words and filters, quotes kept together, dates, and the commits a path's log lists (tested) | No |
| `src/pickaxe.rs` | Commits that add or remove a text, as `git log -S` finds them, or a line a regular expression matches, as `git log -G` (ignoring case unless asked), with `gix` on all cores, newest first and in parts (tested) | No |
| `src/suggest.rs` | What the search box offers while typing: the filters, then authors, files and folders, or dates for the one being typed (tested) | No |
| `src/conflicts.rs` | A merge, cherry-pick, revert or rebase in progress (gix) and git's message for it, conflict kinds, take a side, mark resolved, continue with an edited message, abort, merge tool (tested) | No |
| `src/stash.rs` | Stash list from the `refs/stash` reflog, a stash's files, `git stash push/apply/pop/drop/branch`, whether a stash has a staged part (tested) | No |
| `src/commit_ops.rs` | The history's right-click operations: git arguments, which ask first and their text, ref-name check (tested) | No |
| `src/joining.rs` | Merging a branch or tag into the current branch, or rebasing that onto one: the commits on each side, the question, git's command, whether it stopped on conflicts (tested) | No |
| `src/reflog.rs` | Where HEAD has been (its reflog, newest first), going back to one of those commits with `reset --keep`, and a branch at one (tested) | No |
| `src/rebasing.rs` | Interactive rebase: the commits after one, their steps, order and new messages, git's todo list, running `rebase -i` with it and whether it stopped (tested) | No |
| `src/worktrees.rs` | Linked worktrees: `git worktree list --porcelain` read, a folder suggested for a branch, add (a branch there or a new one), remove or prune (tested) | No |
| `src/cloning.rs` | Cloning (`git clone --progress`, the folder taken away again if it fails) and `git init`: the folder a URL suggests, the checks before (tested) | No |
| `src/compare.rs` | Comparing two commits (all that differs, older first) or a branch with the current one (what it has, against where they parted): the files, the commits on each side, the title and the line about it (tested) | No |
| `src/watch.rs` | Watches `.git` (notify): which changed paths mean history or status, waiting for quiet (tested) | No |
| `src/hotkey.rs` | The key that brings DoGit forward from any app: its codes (tested), and asking Windows or macOS for it | No |
| `src/instance.rs` | Single instance: hands a later launch's repository to the running copy over a localhost socket (tested) | No |
| `src/autostart.rs` | Start at sign-in: macOS LaunchAgent, Windows Run value via `reg.exe`; their text formats (tested) | No |
| `src/tray.rs` | Tray / menu bar icon and menu (Windows, macOS): menu entries and ids (tested), events to the app | No |
| `src/main.rs` | The repository argument and `--hidden`; handing off to a running copy; the window, its icon and the tray | Yes |
| `src/view.rs` | The window: toolbar, History mode, search, background jobs; the tests of the window | Yes |
| `src/changes.rs` | The Changes mode: file lists, commit box, local diff | Yes |
| `src/changes/lines.rs` | Picking hunks and lines of its diff, with the mouse or the keys, and copying them as a patch | Yes |
| `src/changes/blame.rs` | The blame of the working copy in place of the diff, and the Diff \| Blame switch | Yes |
| `src/changes/resolve.rs` | Its conflicts box, Resolve menu, and the questions before aborting, discarding and stashing | Yes |
| `src/stashes.rs` | The Stashes mode and its dialogs | Yes |
| `src/stash_form.rs` | What is asked before stashing, for Changes and Stashes: the message and what to take | Yes |
| `src/files.rs` | The changed files of a commit or a stash as a folder tree: rows, closed folders, the cursor | Yes |
| `src/diff_view.rs` | The diff panel, used by all modes, in one column or side by side with a line between that can be dragged, and its switches (-w, whole file, side by side, word wrap) | Yes |
| `src/code_select.rs` | Selecting the text of a diff or blame with the mouse, scrolling while it is held past the edge, and copying it | Yes |
| `src/find_bar.rs` | The bar that finds text in a diff or blame, its marks and icon | Yes |
| `src/blame_view.rs` | The lines of a blame, in the same panel, and the line picked with the keys | Yes |
| `src/gitlog.rs` | The git commands run and git's answers, the newest 300 in memory; which only read (tested) | No |
| `src/gitlog_view.rs` | The Git commands, as a window or docked along the bottom (sized by its edge): the commands, ✓/✗, time, git's answer on a click, Changes only, Copy, Clear | Yes |
| `src/log_view.rs` | The Show log window: the error log's entries, Copy, Open log folder | Yes |
| `src/reflog_view.rs` | The undo history window: where HEAD has been, to show, go back to, or branch from | Yes |
| `src/rebase_view.rs` | The interactive rebase window: the commits, their steps and order, the selected one's message | Yes |
| `src/branch_picker.rs` | The branch window (Ctrl+B) | Yes |
| `src/branch_picker/change.rs` | Its right-click menu, and the dialogs to make, rename and delete a branch | Yes |
| `src/repo_picker.rs` | The repository window (Ctrl+O), folder picker, the open repository's worktrees, the forms to clone, to make a repository and to add a worktree | Yes |
| `src/picker.rs` | What those two share: rows, list height, footer | Yes |
| `src/fetching.rs` | The ways to fetch (`FetchKind`, a single remote), their git commands and names in the config, and the menu's list; auto-fetch (`AutoFetch`): its never-pruning commands, minutes and when it is due (tested) | No |
| `src/remote_view/fetch_menu.rs` | The menu under the arrow beside Fetch: run a way once, or make it the default | Yes |
| `src/remotes.rs` | The remotes and their URLs (gix), the checks of a name and a URL, and `git remote add/rename/remove/set-url` (tested) | No |
| `src/remotes_view.rs` | The Remotes window: the list, and adding, changing the URL of, renaming and removing one | Yes |
| `src/remote_view.rs` | Fetch, pull and push in the toolbar: progress, Cancel, last result; the question before a force push; the auto-fetch timer | Yes |
| `src/remote_view/choose.rs` | The dialog that asks where to push | Yes |
| `src/commit_help.rs` | Help with a commit message: git's `commit.template`, whether it is still untouched, the authors of the recent commits and the `Co-authored-by:` line (tested) | No |
| `src/changes/coauthor.rs` | The Co-author… list in the commit box: the people, searched, and the one picked put in the message | Yes |
| `src/bisecting.rs` | Bisect: the state from `BISECT_START` and `refs/bisect/*`, what is left to test from the loaded history, and the marks and reset through `git bisect` (tested) | No |
| `src/commit_menu.rs` | The right-click menu of a commit and its dialogs | Yes |
| `src/file_menu.rs` | The right-click menu of a file or folder: history, blame, the diff tool, copy path or diff as patch, ignore, discard | Yes |
| `src/settings.rs` | The config: applying it, and the settings menu | Yes |
| `src/shortcut_list.rs` | The Keyboard shortcuts window | Yes |
| `src/closing.rs` | What closing the window does: the question, hiding and showing; icons as pixels | Yes |
| `src/parts.rs` | A row's graph, badges, marked and highlighted text, text that is cut off, icons, buttons, dialogs, menus, tooltips, resize strips, the scrollbar | Yes |
| `src/field.rs` | The text field, one line or several | Yes |
| `src/edit.rs` | A text field's text: cursor, selection, undo, input method offsets (tested) | No |
| `src/keys.rs` | The shortcuts, those of the config and the fixed ones, as GPUI's bindings; the menu bar | Yes |
| `src/look.rs` | Zoom, code size and the fonts in use; `pt` for every size of an element | Yes |
| `src/fonts.rs` | Finding the fonts of the config, and the name in a font file (tested) | Yes |
| `src/theme.rs` | The presets of `palette.rs` for GPUI, the accent, and which are shown; contrast tests | Yes |
| `src/icons.rs` | The icons (`assets/icons/`, Phosphor outlines) and reading them; the signs of ⌘ and the other modifiers | No |
| `src/title_bar.rs` | The toolbar as the title bar: where the macOS window buttons go, the width of the Windows ones, and the room for them (tested) | No |
| `src/caption.rs` | Windows: our own minimise, maximise and close buttons at the end of the toolbar | Yes |
| `build.rs` | Embeds `assets/icon/dogit.ico` in the Windows .exe | No |
| `.github/workflows/ci.yml` | CI: tests, clippy and binary size on Windows, Linux and macOS | No |
| `.github/workflows/release.yml` | Windows installer and zip: signed when the certificate secrets are set, installed and uninstalled on the runner as a check, published as a GitHub Release on a `v*` tag, then submitted to winget when `WINGET_TOKEN` is set | No |
| `packaging/windows/dogit.iss` | Inno Setup script for the Windows installer: per-user install, Start menu, "Open in DoGit" on folders, uninstaller | No |
| `packaging/windows/winget.ps1` | Writes a release's winget manifests (version, installer, en-US locale) for `wingetcreate submit` | No |
| `tools/make-icons` | Separate tool (not part of the app): renders `assets/icon/*.svg` into the PNGs and `dogit.ico` | No |

New features should follow the same split: put the Git work and any layout
math in a UI-free module with tests, and keep the views to drawing and input.

## Steps

Status: ✅ done · 🔄 in progress · ⬜ not started

Ideas not yet scheduled as a step (packaging for macOS and Linux and
updates, more search, Homebrew; more custom theming, on
hold) are in [LATER.md](LATER.md). The
UI work (steps 23–25) is closed for now.

1. ✅ **Open a repository; show branches, remotes and tags in a sidebar.**
   Path box plus Open and Reload buttons, `dogit <path>` on the command line,
   or the current folder. Loading runs on a background thread.
2. ✅ **Commit history as a virtualized list, with a graph.**
   `ScrollArea::show_rows` draws only the visible rows. The graph layout is
   computed once per load in `graph.rs`. Branch and tag badges sit before the
   summary. Clicking a branch or tag jumps to its commit.
3. 🔄 **Commit details: changed files and diff.**
   Done: details panel with hash, author, date, parents (clickable) and
   message; changed-files list (A/M/D/R/C, renames detected as `git diff`
   does, merges compared with their first parent); diff panel under the
   history with line numbers, add/remove colouring and 3 lines of context,
   virtualized and horizontally scrollable. Binary, very large (> 20 MB) and
   submodule changes show a note instead of lines. File list and diff load
   on background threads (`Job` in `app.rs`); the diff logic is UI-free in
   `src/diff.rs` with unit tests. Measured: the slowest of the newest 50
   commits in a 251k-commit repo lists and diffs all its files in ~80 ms.
   Still to do: syntax highlighting (`egui_extras` + `syntect`), per-file
   +/− counts in the file list, side-by-side view, word-level highlights
   within changed lines.
4. 🔄 **Working copy: status, stage/unstage, commit.**
   Done: an "Uncommitted changes" row above the history opens the working
   copy in the details and diff panels. Unstaged and staged lists
   (virtualized) with per-file stage/unstage buttons, double-click to toggle,
   Stage all / Unstage all, and a commit box (Ctrl+Enter). Diffs of staged
   (HEAD → index) and unstaged (index → working tree) changes, ignoring CRLF
   in the working tree when the index uses LF, as `core.autocrlf` does.
   Status refreshes after every action, when the window regains focus,
   and when `.git/index` changes (step 15).
   After a commit the history reloads and selects the new HEAD.
   Status and all writes use the `git` CLI (`src/worktree.rs`):
   `status --porcelain=v2 -z`, `add -A`, `restore --staged` (or
   `rm --cached` before the first commit), `commit -F -`. Paths go through
   `--pathspec-from-file` with `:(literal)` so long lists and special
   characters are safe. Git runs without a console window on Windows.
   We chose the CLI over `gix` status so results match `git status` exactly
   (config, ignore rules, autocrlf, submodules). Status on a large repo: ~170 ms.
   Discarding changes and amending came in step 30, single hunks and lines
   in step 32.
   Still to do: a commit-message summary-length hint. (Reloading only the
   new commits after a commit is done in step 8.)
5. 🔄 **Fetch, pull, push.**
   Done: Fetch, Pull and Push buttons in the toolbar. Pull shows `↓N` and Push
   `↑N` from the last known ahead/behind counts; a branch without an upstream
   gets Publish (`push --set-upstream origin HEAD`). (Since step 25 the
   three are icons with the counts beside them and the names in the
   tooltips.) While git runs, the
   toolbar shows a spinner, a progress bar with git's live progress line
   (percent parsed from it) and Cancel, which stops git. The result shows as
   "✓ Pull done" (git's summary on hover) or the error's first line (full
   text on hover). Afterwards the working copy refreshes and, on success,
   the history reloads keeping the selected commit. Open/Reload are disabled
   while git runs. `src/remote.rs` streams stderr split on `\r`/`\n`; git
   runs with `GIT_TERMINAL_PROMPT=0` so it never waits on an invisible
   prompt, while credential helpers (Git Credential Manager) still show
   their own windows. Pull uses the user's own `pull.rebase`/ff settings.
   Tested against a local bare remote: publish, push, fetch, pull, a
   rejected push, and cancel.
   Fixed later: Cancel stopped only `git pull` itself, and the `git fetch` it
   runs went on until it was done or the server hung up. It now stops git and
   everything git started, by asking first (so that git removes its lock
   files) and by force after two seconds; Windows can only force. And a pull
   that conflicts now names the files in its error, which had only the
   server's object counts. Both have a test that failed before. The macOS
   binary stayed at 6,575,520 bytes.
   Fixed again in step 29, on Windows: `taskkill /T` lists the processes and
   then ends them, so a `git-upload-pack` started in between stayed and kept
   our pipe, and the pull was "Cancelling…" for good. In CI the test of it
   hung in 2 of about 90 rounds. Git now runs in a job object, which ends as
   one: none of 360 rounds hung. CI jobs end after 45 minutes.
   Force push with lease came in step 31, choosing the remote and the branch
   in step 38.
   Still to do: SSH passphrase prompts (needs an askpass helper).
   A single remote came in step 64, auto-fetch on a timer in step 72.
   Pull conflicts show in the Changes mode since step 19.
6. 🔄 **Declutter and polish (partly done).** Design in [UI.md](UI.md).
   Done:
   - Sidebar and path box removed (UI.md section 1).
   - Branch window, Ctrl+B: tree by `/`, fuzzy search, keyboard
     navigation, checkout, "Show in history" (section 2).
   - Repository window, Ctrl+O: pinned and recent repositories, each with
     its current branch, native folder picker (`rfd`), paste a path
     (section 3). The last repository reopens on start (section 4).
   - App icon, in the window and embedded in the Windows .exe (section 6).
   - Quieter history badges: a local branch and its upstream share one
     badge, only upstreams and default branches among remotes, at most 3
     badges then a `+N` chip that opens the branch window there, dim
     prefixes, names cut from the front (section 7).
   - "Current branch only": HEAD's first-parent line as a single lane.
   - History and Changes modes (Ctrl+1 / Ctrl+2) instead of the
     "Uncommitted changes" row; Changes puts the file lists and commit box
     beside a full-height diff; the file lists are folder trees with
     folder-wide stage/unstage (section 8).
   - Commit details: compact header, body-only message with Show more,
     files as a folder tree that scrolls on its own (section 9).

   Left for later:
   - Search and filter in the history: summary, author and hash are step
     28; by path is step 43's `path:`.
   - Settings: the remote-badge choice (Important / All, UI.md section 7),
     font size and the "Current branch only" default. The settings menu
     (gear at the right of the toolbar) exists since step 10; settings go
     in `config.toml` since step 11.
   - Branch window extras: new branch from here. (Delete and rename came in
     step 33.)
   - Commit details extras: +/− line counts per file, a filter box for
     commits with hundreds of files.
7. ✅ **Size pass: binary and memory.**
   Was: release binary **14.3 MB**; memory **136 MB** private working set
   (232 MB total) on DoGit's own repository and **1.29 GB** on the
   252k-commit repository.
   Now: binary **6.8 MB**; memory **37 MB** private (92 MB total) and
   **197 MB** private (343 MB total) on the same two repositories.

   Measured after each change on Windows:

   | Change | Binary | Notes |
   |---|---|---|
   | Before | 14.3 MB | `cargo bloat`: the wgpu stack (`naga`, `wgpu_core`, `wgpu_hal`, `wgpu`, `egui_wgpu`) was ~2.6 MB |
   | eframe on **glow** (OpenGL), `default-features = false` with `glow`, `default_fonts`, `system_fonts`, `clipboard`, `links`, `accesskit`; `x11` and `wayland` on Linux only | 9.9 MB | Memory 136 → 38 MB private |
   | `gix` with `default-features = false` and only `sha1`, `revision`, `blob-diff`, `max-performance` | 8.9 MB | All tests pass |
   | `opt-level = "s"` | 6.8 MB | ~5% slower load and diffs (below) |
   | Compact graph (`Graph` in `graph.rs`) | 6.8 MB | 252k commits: 1.29 GB → 197 MB private |

   Speed by `opt-level` on the 252k-commit repository (warm cache):
   `3` load 1.53 s, graph 0.57 s, slowest diff 0.89 s; `"s"` 1.64 s,
   0.59 s, 0.92 s; `"z"` (6.2 MB) 1.90 s, 0.69 s, 1.13 s. We keep `"s"`.

   Where the 1.29 GB went (the `load_real_repo` test prints this
   breakdown): the graph stored a line segment for every open lane in
   every row, 35.5 million segments or **1,084 MB**. Now each row keeps
   only the lines that start or end at its dot, a lane that passes through
   rows is a single span, and a per-64-row index finds the spans crossing
   a row; `Graph::row` builds a row's segments when it is drawn. The graph
   takes **12.5 MB** and lays out in **85 ms** instead of 0.57 s. A test
   checks it row by row against the old layout on a 3,000-commit history.
   The rest on that repository: commit structs 38 MB, commit text 57 MB
   (full messages and emails), `index_of` ~14 MB, parents 6 MB.

   Left for later:
   - Check on Linux that glow renders well (macOS: fine, used there since
     step 9; Linux: built and tested by CI since step 16, never run).
   - The full message and email are now read on selection (step 8), which
     brought the 252k-commit repository from 197 MB to 151 MB private.
8. 🔄 **Speed pass for very large repositories.**
   Was, on the 252k-commit repository (623 remote branches, 244 graph
   lanes): history load **1.64 s**, graph layout **0.57 s**; the app showed
   "loaded in 1873 ms".
   Now: history load **0.59 s**, graph layout **85 ms** (compact graph,
   step 7); the app shows "loaded in 748 ms" (first open after a while is
   slower, ~1.2 s, while Windows reads the packs from disk). Working-copy
   status ~170 ms. The slowest of the newest 50 commits lists and diffs
   its files in 0.9 s (a 2,580-file commit is among them).

   Where the time went (measured with a throwaway profiling test):
   - The walk itself, with the commit-graph file: **0.41 s** for all
     commits. gix uses `.git/objects/info/commit-graph(s)` by default;
     without it the same walk takes 5–9 s.
   - `DateOrder` is a topological sort: it returns its first commit only
     after ~0.17–0.35 s, because it has to see the whole graph first.
     Commit-time order returns the first commit in 4 ms but does not
     promise children before parents, which the graph needs.
   - Reading each commit object for summary and author: ~1.2 s on one
     thread. This was most of the old load time.

   Done:
   - **Read less per commit** (plan item 2): the history keeps id,
     parents, summary, author name and author time. The full message and
     author email are read when a commit is selected (`git::commit_text`).
   - **Read summaries on all cores** (`read_summaries` in `git.rs`): the
     walk collects ids and parents from the commit-graph, then the list is
     split across up to 16 threads, each with its own `gix` handle.
   - **Commit-graph** (plan item 3): already used by gix's walk; nothing to
     add. Suggesting `git commit-graph write` when it is missing is left.
   - **Faster graph layout** (plan item 4): 0.57 s → 85 ms with the
     compact graph in step 7, so the lane-map change is no longer needed.
   - **Reload only what changed** (plan item 5): after a commit, a
     successful fetch, pull or push, and a checkout, `git::reload` reuses
     the loaded commits. It rereads the refs, reads only commits that no
     loaded commit covers (walking from the tips until it meets loaded
     ones), drops old commits that nothing reaches any more (deleted
     branch, amend, force push: one pass over the rows, which are in
     child-before-parent order), and merges the new commits in by date,
     each before the commits it builds on. More than 20,000 new commits
     falls back to a full load. The old history stays on screen with
     "updating…" meanwhile, and the selected commit and its diff stay when
     it still exists. On the 252k-commit repository a reload with nothing
     new takes ~90 ms plus ~90 ms of graph layout, instead of ~0.68 s. A
     test compares it with a full load after a commit, a branch with older
     dates, deleting a branch, an amend, a merge, a tag and a detached
     HEAD. Reload (F5) still reads everything, as a way out if the
     history ever looks stale.

   Plan for the rest:
   1. **Show the first screen sooner:** the full load is now under a
      second, but the first rows still wait for it. Reaching 300 ms means
      not waiting for the `DateOrder` sort: for example a quick
      commit-time walk of the first screen, shown without the graph, then
      replaced by the full history. Only worth it if 0.7 s feels slow.
   2. **Cache "Current branch only"** and the badges per HEAD, so toggling
      and reloading do not redo the work.
   3. Suggest `git commit-graph write` when a large repository has no
      commit-graph file.
   Targets on the same repository: first rows on screen within 300 ms, full
   history and graph within 1 s ✅ (0.68 s). Measure with the ignored `load_real_repo`
   test below.

9. ✅ **Monochrome icons** (from LATER.md).
   Was: emoji in the toolbar and lists (`📁`, `🔀`, `🔄`, `📌`, `✓`, `🔍`,
   `↑`/`↓`), drawn in colour from the system emoji font and different on
   each OS.
   Now: Phosphor icons (regular weight) through `egui-phosphor` 0.15 with
   its `subset` feature: `src/icons.rs` names the 9 glyphs we use (folder,
   branch, reload, pin, check, search, arrow up/down, command) and only
   those are cut from the font at compile time. The font is added after
   egui's text font, so icons go into any label as characters and take the
   text colour (works for the light theme later). Every emoji in
   `app.rs`, `worktree_view.rs`, `branch_picker.rs`, `repo_picker.rs` and
   `remote_view.rs` is replaced; the icon-only buttons (Reload, pin) keep
   their tooltips.
   Shortcut hints now match the keys: egui's `Modifiers::COMMAND` is Cmd on
   macOS, but the hints said "Ctrl+B". `shortcuts::cmd` writes `⌘B` on
   macOS and `Ctrl+B` elsewhere; the ⌘ is the icon font's glyph, because
   egui's built-in fonts have no ⌘ (nor arrows: `←`/`→` in hints come from
   the system font fallback).
   Tests: every icon and the ⌘ have a glyph in the installed fonts; the
   subset stays under 20 KB.
   Measured on macOS (arm64, release): embedded icon font **3,092 bytes**;
   code and data sections +6.4 KB, absorbed by segment padding, so the
   binary went from 5,987,248 to 5,987,296 bytes (**+48 bytes**). Not yet
   measured on Windows (expect about +6 KB on 6.8 MB).
   Checked in the app on macOS: toolbar, history and Changes file trees,
   branch window, repository window (pinned and unpinned).
   Left for later: check the icons on Windows and Linux; measure the
   Windows binary.
10. ✅ **Light and dark theme** (from LATER.md).
    Was: egui's theme followed the system, but the 18 colours DoGit adds
    (graph lanes, change letters A/M/D/R, diff rows, badges) were tuned for
    dark only and hard-coded in `app.rs` and `badge_view.rs`.
    Now: `src/palette.rs` holds one palette per theme and `Palette::of`
    picks it from `Visuals::dark_mode`, so a theme change repaints with
    the right colours at once. The light palette uses darker versions of
    the same hues, and opaque pale diff rows. A gear menu at the right end
    of the toolbar chooses System (default) / Light / Dark; the choice is
    saved in `settings.txt` next to `repos.txt` (`src/settings.rs`, one
    `key<TAB>value` per line, unknown lines ignored) and applied before
    the first frame. Step 11 moved it into `config.toml`.
    Contrast tests (WCAG formula) against each theme's panel, and white
    for light: change letters ≥ 4.5:1, lanes and badge outlines ≥ 3:1,
    white on the current-branch badge ≥ 4.5:1, body text on diff rows
    ≥ 4.5:1 in light. Dark keeps its old diff tint: egui's dark body text
    is a dim gray 140, which reaches only 4.07:1 on the green rows, and no
    tint that still reads as green gets it to 4.5, so dark is held at
    ≥ 4.0. Line numbers use egui's weak text, under 3:1 even on a plain
    panel in both themes, so they are not checked.
    Measured on macOS (release): binary 5,987,296 → 6,020,384 bytes
    (**+33 KB**); code and data sections +26 KB, mostly egui's menu and
    radio-button code used for the first time.
    Checked in the app on macOS: switching between System, Light and Dark
    repaints at once and the choice is saved.
    Left for later: look at the branch and repository windows, tag badges
    and the Changes mode in light; brighter diff text in dark if 4.07:1
    turns out hard to read; check on Windows and Linux.
11. ✅ **Keyboard support and a config file** (from LATER.md).
    Was: a few fixed shortcuts (Ctrl+O, Ctrl+B, F5, Ctrl+1/2, Ctrl+Enter
    in the commit box); the history, file trees and staging needed the
    mouse. Settings were the theme in `settings.txt`.
    Now, two kinds of keys:
    - **Fixed list keys** (`src/nav.rs`): Up/Down, Page Up/Down,
      Home/End in the history and in every file tree; Left/Right close or
      open a folder, or go to its parent or first child; Tab / Shift+Tab
      move between the lists of the current mode (history and commit
      files; unstaged and staged). The selection follows the keys (commit
      details, diff), the list scrolls only when the row would leave the
      view, and the list with the keys gets a thin outline after a key
      press, until the next click. These keys are taken from the raw
      input before egui sees them, so egui does not also move its focus
      between buttons, and they are applied one per frame so a move
      followed by Left acts on the row reached. A text box with the
      cursor and the branch/repository windows keep them.
    - **Configurable actions** (`src/shortcuts.rs`, 17 of them): open
      repository, switch branch, History, Changes, Reload, Fetch, Pull,
      Push, Stage and Unstage (Space in the focused list; on a folder it
      takes everything below; the cursor moves to the next row that
      stays), Stage all, Unstage all, Commit, zoom in/out/reset, and the
      shortcuts window. Modifiers are `Cmd`, `Ctrl`, `Alt` (`Option`) and
      `Shift`; `Cmd` is Command on macOS and Ctrl elsewhere, `Ctrl` is
      always Control. Matching is exact (Cmd+Shift+F does not fire Cmd+F).
      Keys without Cmd/Ctrl/Alt (Space) do nothing while typing in a text
      box; F-keys and modified keys always work. Conflicts in the same
      place are reported and the first action keeps the key; an entry with
      no readable key keeps its default; `[]` turns an action's keys off.
    - Defaults: ⌘O/Ctrl+O, ⌘B, ⌘1, ⌘2, F5 and ⌘R, ⇧⌘F fetch, ⇧⌘L pull,
      ⇧⌘P push, Space, ⇧⌘S stage all, ⇧⌘U unstage all, ⌘Enter commit,
      ⌘= / ⌘- / ⌘0 zoom, F1 shortcuts.
    - Tooltips, hints and window headings show the configured key, so
      they never disagree with the config. F1 (or the gear menu) opens a
      window listing every action with its keys, the fixed list keys, the
      config path and any problems in the file; the gear shows the number
      of problems.
    - **Config file** (`src/config.rs`): `config.toml` in
      `$XDG_CONFIG_HOME/DoGit` or `~/.config/DoGit` on every platform,
      created on first start with every setting, its default and a
      comment (Cmd defaults on macOS, Ctrl elsewhere); the theme from
      step 10's `settings.txt` is carried over (that file is left alone).
      `[general]` has `theme` and `zoom`; `[keys]` has one line per
      action. TOML because it is the Rust norm, takes comments, and its
      flat `key = value` subset is easy to read without a dependency: the
      reader handles sections, quoted text, numbers and one-line lists,
      and reports anything else with its line number. Changing the theme
      or zoom in the app rewrites only that line, so comments and edits
      stay. The file is read again when the window comes to the front.
      "Edit config file" in the gear menu opens it in the text editor.
    - Zoom is an action now: egui's own zoom keys are turned off, and the
      level (0.5 to 3.0) is saved in the config.
    Tests: 57 → 72 (key parsing, labels, exact matching, conflicts,
    config reading/writing/problems/migration, list and tree moves).
    Measured on macOS (arm64, release): binary 6,020,384 → 6,070,176 bytes
    (**+49,792 bytes**); `__TEXT` +48 KB. No new dependency.
    Checked in the app on macOS: config created with defaults; F1 window;
    Down/Up in the history; Tab to the commit files, Up/Left to fold
    folders; ⌘2; Space on a file and on a folder in both lists; ⇧⌘S;
    ⌘Enter in the message box commits; zoom 1.3 and a broken key from the
    config (gear shows 1 problem, F1 lists it, default kept).
    Left for later: Enter in the history; diff keys (scroll, next/previous
    change) and Tab into the diff; a search box there (LATER.md); zoom
    keys and Fetch/Pull/Push keys not checked in the app (the test tool
    could not send ⌘= to the window, and the test repo had no remote);
    check on Windows and Linux; a settings window instead of editing the
    file, if wanted.
12. ✅ **Tray icon, close to tray** (from LATER.md).
    Done: a new app icon to go with it. Was a dark red "G" on white,
    which could be any Git tool and does not work as a menu bar icon.
    Now a sprout (a commit at the root of a branch with two leaves) on a
    green tile, drawn in `assets/icon/dogit.svg`, plus `tray.svg` for the
    tray: black on transparent, a template image on macOS that the menu
    bar tints for light and dark. `*-small.svg` draw the same shape with
    solid leaves and thicker lines for the app icon at 16 px and the tray
    at 16 and 32 px, where outlines blur. `tools/make-icons` (its own
    Cargo project with `resvg`, so nothing reaches the app) renders the
    window PNGs, `dogit.ico` (6 sizes, PNG entries) and `tray-{16,32,64}.png`:
    `cargo run --release --manifest-path tools/make-icons/Cargo.toml`.
    macOS gets its own window icon, `icon-mac-512.png` from
    `dogit-mac.svg`: Apple's grid (an 824 px tile centred in 1024 px, with
    a soft shadow), because the full-size tile looked bigger than every
    other app in the Dock. Other systems keep the full-size 256 px tile.
    Binary unchanged at 6,070,176 bytes on macOS (the 512 px macOS PNG,
    13.7 KB, fits in segment padding).
    The tray itself (`src/tray.rs`, Windows and macOS; Linux has none and
    closing quits as before):
    - A menu bar icon on macOS (the black sprout as a template image, 64 px
      drawn at 16 pt, tinted by the system) and a tray icon on Windows
      (the coloured 32 px app icon; a left click shows the window, the menu
      is on the right button). Tooltip: `DoGit · <repository>`.
    - Menu: Show DoGit, Open recent ▸ (pinned then recent, at most 10, the
      parent folder added when two share a name), Fetch (the open
      repository, same rules as the toolbar button), Quit DoGit.
    - Clicks arrive on the tray library's thread; they go over a channel
      and wake egui with `request_repaint`. eframe 0.38 calls `App::logic`
      even while the window is hidden, so the app handles them there. The
      fetch result is polled in `logic` too, so a fetch started from the
      tray finishes while hidden.
    - Closing the window: `close_to_tray` in `config.toml` (`"ask"` by
      default, then `true` or `false`). The first close asks "Keep DoGit
      in the menu bar / tray?" (Keep running / Quit; Esc keeps the window
      open) and saves the answer; the gear menu has a checkbox to change
      it. Hiding sends `CancelClose` + `Visible(false)`.
    - macOS: while hidden, DoGit leaves the Dock (accessory activation
      policy) and comes back when shown, as menu bar apps do; with the
      Dock icon left in place, a click on it could not bring the window
      back (winit does not report it).
    - Quit: a new action `quit` (Cmd+Q / Ctrl+Q), the tray's Quit, and
      macOS's own ⌘Q all exit for real.
    Dependencies: `tray-icon` 0.28 with `default-features = false` (its
    defaults are only the Linux GTK backends), for Windows and macOS only;
    it brings `muda` for menus. On macOS also `objc2` and `objc2-app-kit`
    (3 features), which winit already uses.
    Tests: 73 → 76 (menu entries, labels, menu ids; `close_to_tray` and
    `true`/`false` values in the config).
    Measured on macOS (arm64, release): binary 6,070,176 → 6,224,896 bytes
    (**+154,720 bytes**); `__TEXT` +128 KB.
    Checked on macOS (by hand): the menu bar icon and its menu, the
    first-close question, hiding to the menu bar and leaving the Dock,
    Show DoGit bringing the window and the Dock icon back, Open recent and
    Quit.
    Left for later: check on Windows (tray icon, left click, menu); memory
    while hidden (drop large caches after a while); "N new commits" in the
    tray tooltip after an auto-fetch (step 72); a notice the first time the
    window hides, if the question turns out not to be enough.

13. ✅ **Single instance** (from LATER.md).
    A second launch no longer starts a second copy: it hands its
    repository to the running one, which comes forward (from the tray or
    menu bar too) and opens it, and the second launch exits. With no
    repository (started from Finder, the Start menu or a folder that is
    not a repository) the running window just comes forward.
    How (`src/instance.rs`, no new dependency): the first copy listens on
    a localhost TCP port and writes `port token` to `instance.txt` in the
    settings folder (mode 600 on Unix). A later launch connects, sends
    `DoGit <token>` and the path (made absolute against its own working
    folder), closes its side and waits for `ok`. A wrong token is ignored.
    A stale file (crash, port reused) costs at most 0.3 s to connect plus
    1 s for an answer, then the new launch takes over and rewrites it. The
    file is removed in `App::on_exit` (macOS ends the process after ⌘Q
    without returning from `main`). The request reaches the app over a
    channel and `request_repaint`, so it is handled in `App::logic` even
    while hidden; it opens the repository like the tray's Open recent
    (not while a fetch, pull or push is running).
    Tests: 76 → 79 (wire format and token; a real handoff between two
    starts; a stale file replaced, and removed on exit).
    Measured on macOS (arm64, release): binary 6,224,896 → 6,242,016
    bytes (**+17,120 bytes**). A second launch hands over and exits in
    11 ms.
    Checked on macOS: a second launch from a terminal in another
    repository opened it in the running copy and exited; a second launch
    from `/` exited and left one copy; ⌘Q removed `instance.txt`.
    Left for later: two copies started in the same instant can both
    become first (the last one owns the file); Windows may refuse to bring
    the window forward from a background process (flashes the taskbar
    button; `AllowSetForegroundWindow` in the second launch would fix it);
    check on Windows.
    Then, macOS reopen: opening DoGit again from Finder, Spotlight or the
    Dock while it is hidden in the menu bar did nothing, because macOS
    sends the running app a "reopen" event (not a second launch) and
    winit does not pass it on. `dock::watch_reopen` adds
    `applicationShouldHandleReopen:hasVisibleWindows:` to winit's app
    delegate class at startup (with `class_addMethod`, then sets the
    delegate again so AppKit sees it); the handler sets a flag and wakes
    egui, and `App::logic` shows the window if it is hidden. It returns
    YES, so AppKit still un-minimizes a window from the Dock.
    Found while testing it, and fixed: closing the window quit DoGit
    instead of hiding it when the window was fully covered by other
    windows. eframe then runs only `App::logic` (not `ui`) and closes
    unless `logic` sends `CancelClose`; the close check was in `ui`. It
    is now in `logic`, which runs in both cases.
    Binary unchanged at 6,242,016 bytes (fits in existing padding).
    Checked on macOS, twice: close hid the window and left the Dock
    (same process), `open DoGit.app` brought it back on screen and into
    the Dock.

14. ✅ **Start at sign-in** (from LATER.md, "Start with Windows").
    A checkbox in the gear menu, "Open at login" on macOS and "Start with
    Windows" on Windows, under the tray checkbox. DoGit then starts at
    sign-in hidden in the menu bar or tray (`--hidden`), with the last
    repository loaded, ready to show. Linux is not offered (no tray).
    How (`src/autostart.rs`, no new crate): the system's own entry is the
    setting, so nothing goes into `config.toml`.
    - macOS: a LaunchAgent, `~/Library/LaunchAgents/io.github.doolooper.dogit.plist`
      (this executable with `--hidden`, `RunAtLoad`, Aqua sessions only).
      launchd reads it at the next sign-in; writing it starts nothing now.
      Not the `auto-launch` crate: its macOS login items go through
      AppleScript, which asks for permission to control System Events.
      macOS shows its own "Background item added" notice.
    - Windows: the value `DoGit` under `HKCU\…\CurrentVersion\Run`, set,
      read and removed with `reg.exe` (no console window), the way `git` is run.
    - The checkbox reads the entry on a thread at startup (on Windows
      that runs `reg.exe`). If the entry points at another path (DoGit was
      moved or reinstalled), it is pointed at this one.
    - `--hidden`: the window is built invisible. eframe shows it after the
      first frame anyway (to avoid a white flash), so `ui` hides it again
      on the first two frames. Doing that on every frame while hidden
      kept eframe painting (5–7% CPU, its visibility info goes stale);
      bounded to two frames, a hidden start idles at 0.0% CPU, as a
      window closed to the menu bar does (0.1%). On macOS the event loop
      starts with the accessory activation policy, so no Dock icon flashes
      (`winit` listed for macOS, the version eframe already uses, for
      `EventLoopBuilderExtMacOS`). With no tray, the window is shown after all.
    Tests: 79 → 82 (LaunchAgent text and reading it back, `plutil -lint`
    on macOS; the Run value and `reg query` output).
    Measured on macOS (arm64, release): binary 6,242,016 → 6,242,064
    bytes (+48).
    Checked on macOS: started with `--hidden`, DoGit stayed out of the
    Dock with no window on screen at 0.0% CPU; opening it again showed the
    window, drawn and with the last repository loaded.
    Left for later: tick the checkbox and sign in again on macOS (the
    menu could not be opened from the test tool); everything on Windows
    (not built there: no Windows target here); a second `--hidden` launch
    while DoGit runs brings the window forward instead of doing nothing.

15. ✅ **Watch the repository** (from LATER.md).
    Commits, checkouts, branches, fetches and `git add` made in a
    terminal or editor now show up on their own, also while DoGit is
    hidden in the menu bar or tray; F5 and the refresh on focus stay.
    How (`src/watch.rs`): the `notify` crate (FSEvents on macOS,
    ReadDirectoryChangesW on Windows, inotify on Linux) watches the git
    folder (not recursively: `HEAD`, `index`, `packed-refs`) and `refs/`
    (recursively); for a linked worktree, also the common git folder,
    where its branches live. Changed paths are sorted out: `HEAD`,
    `packed-refs` and `refs/` mean the history (incremental reload from
    step 8, keeping the selection, then the status); `index` means the
    status only; `*.lock`, objects, logs and `FETCH_HEAD` are ignored.
    Git writes in bursts, so the app acts once `.git` has been quiet for
    300 ms (at most 2 s after the first change), and not while it is
    loading, reloading or running its own git command (the change waits).
    The watcher wakes egui with `request_repaint_after`; the check, and
    now also finishing a load or reload, run in `App::logic`, so they
    happen while hidden.
    Working files are not watched: a build writing to `target/` would set
    it off all the time. Their changes still show on focus, as before.
    Dependencies: `notify` 9.0 with `default-features = false` and only
    `macos_fsevent` (plus `notify-types`, and on macOS
    `objc2-core-services`). Binary 6,242,064 → 6,293,760 bytes
    (**+51,696 bytes**).
    Tests: 82 → 86 (which paths mean what, including a linked worktree;
    the quiet-time and busy rules; a real `git branch` seen through the
    watcher).
    Checked on macOS with DoGit open on a test repository and nothing
    clicked: two commits, a new branch and a staged file made in the
    terminal appeared within 1.5 s; a checkout moved the branch in the
    toolbar; a commit made while hidden in the menu bar was there when
    the window came back. Idle CPU with the watcher: 0.0–0.2 %, shown or
    hidden.
    Left for later: DoGit's own commits, fetches and stage/unstage are
    seen too, so each is followed by one extra (incremental) reload or
    status read; not measured on the 252k-commit repository; Windows and
    Linux not run (inotify needs a watch per folder under `refs/`, few in
    practice); a "N new commits" tooltip on the tray icon.

16. ✅ **CI on Windows, Linux and macOS** (from LATER.md).
    `.github/workflows/ci.yml`, on every push to `main`, every pull
    request and by hand: on `windows-latest`, `ubuntu-latest` and
    `macos-latest`, `cargo test --release`, then `cargo clippy --release
    --all-targets -- -D warnings`, then a release build whose size goes
    into the run summary. Compiler warnings fail the build too
    (`RUSTFLAGS=-D warnings`). Linux installs `libwayland-dev` and
    `libxkbcommon-dev` (the file dialog's Wayland support, winit). The
    tests get a git identity and `main` as the default branch.
    `Swatinem/rust-cache` keeps the dependency builds between runs.
    Why now: steps 12–15 have Windows-only code (tray click, Run value
    via `reg.exe`, `CREATE_NO_WINDOW`) that had never been compiled.
    Checked locally on macOS: the YAML parses; the same commands with
    warnings as errors pass.
    First run on GitHub: Windows passed (the Windows-only code from steps
    12–15 compiles, 85 tests, clippy clean; 12.5 min without a cache);
    macOS passed (3.5 min); Linux passed its tests but failed clippy: with
    no tray there, the tray menu's commands, ids and labels were unused
    outside the tests. Those seven items are now `allow(dead_code)` on
    Linux only.
    Second run, with that fix: all three green (Windows 5 min, macOS 4 min,
    Linux 14 min; Windows and Linux 85 tests, macOS 86 with the `plutil`
    one).
    Release binary sizes: Windows `dogit.exe` **7,150,592 bytes**, macOS
    (arm64) **6,293,760 bytes**, Linux (x86-64) **10,932,216 bytes**.
    Left: why Linux is 3.6–4.6 MB larger (likely the Wayland and X11
    clients, D-Bus for accessibility and the file dialog portal;
    `cargo bloat` on Linux would show it); CI builds the code, it does not
    show that the window renders (the open item from step 7).

17. ✅ **Commit context menu** (from LATER.md).
    Right-click a commit in the history (it gets selected): Copy hash,
    Copy message · Check out…, New branch here…, New tag here… ·
    Cherry-pick, Revert · Reset current branch to here ▸ Soft… / Mixed… /
    Hard…. Check out, cherry-pick and reset are disabled on HEAD; the git
    items are disabled while git runs (fetch/pull/push, staging, another
    commit operation).
    - New branch / New tag: a dialog with the name (checked as you type
      against git's ref-name rules; git checks again) and, for a branch,
      "Check out the new branch" (on by default). Tags are lightweight.
    - Check out and every reset ask first: check out explains the detached
      HEAD; a reset names the branch and what happens to the later
      commits' changes, and a hard reset warns that uncommitted changes
      cannot be recovered. Enter confirms, Esc cancels.
    - Cherry-pick and revert run at once; a merge commit uses its first
      parent (`-m 1`). Revert uses `--no-edit`.
    - While git runs, the toolbar shows a spinner and "Cherry-picking
      1a2b3c4d…"; then "✓ Cherry-picked 1a2b3c4d" or git's error (first
      line, all of it on hover, including its hints when a cherry-pick or
      revert stops on conflicts). A click dismisses it. The history then
      reloads, selecting the new HEAD when HEAD moved, else keeping the
      selection.
    How: `src/commit_ops.rs` (UI-free) holds the operations, their git
    arguments (`switch --detach`, `branch`, `switch -c`, `tag`,
    `cherry-pick`, `revert --no-edit`, `reset --soft/--mixed/--hard`),
    which ones ask and what they say, and the name check; `app.rs` the
    menu, the dialogs and the job. The `.git` watcher waits while it runs,
    so it does not reload twice.
    Tests: 86 → 90 (git arguments, which ones ask, name rules, and every
    operation against a real repository).
    Measured on macOS (arm64, release): binary 6,293,760 → 6,326,832
    bytes (+33,072).
    Checked on macOS: the menu opens on a right-click with every item, and
    leaves the repository unchanged when closed. The dialogs and running the
    operations from the menu were not driven by hand: the background test
    tool cannot right-click into egui's menus.
    Left for later: annotated tags (a message field; done in step 46); a
    keyboard way to open the menu; conflicts after a cherry-pick or revert
    (done in step 19); copy short hash; delete or move a branch from the
    menu (delete done in step 33).
    CI then failed on Windows only: Git for Windows writes files back with
    CRLF (`core.autocrlf`), and the test compared bytes. The throwaway test
    repositories (`temp_repo`) now set `core.autocrlf false`.

18. ✅ **Stashes** (from LATER.md): a third mode, History | Changes |
    Stashes N, **Ctrl+3** (⌘3).
    - The list in the middle: `N title`, branch, age and short hash; newest
      first, as `stash@{N}`. A stash without a message shows "WIP on
      1a2b3c4 subject", as git names it. Click or arrow keys select;
      right-click gives Apply, Pop, Drop….
    - On the right, as for a commit: title, `stash@{N}` · on branch · age,
      hash (click to copy), Apply / Pop / Drop… buttons, and the files as a
      folder tree; the diff of the selected file below. The files are the
      stash's changes against the commit it was made on, then the
      untracked files it took (`-u`) as added.
    - "Stash changes…" above the list (enabled when there are changes): a
      dialog with an optional message and what to take: changes to
      tracked files, also untracked files (`--include-untracked`), or only
      staged changes (`--staged`, git 2.35+). Enter stashes.
    - Drop asks first. Apply and Pop run at once; git's refusal or
      conflicts show in red above the list (all of it on hover), success as
      "✓ Popped stash@{2}"; a click dismisses it. Before apply, pop or drop
      DoGit checks that `stash@{N}` is still the stash shown, in case
      another tool changed the list.
    - Stays current: a stash made or popped in a terminal shows up (the
      `.git` watcher sees `refs/stash`, which no longer reloads the
      history: stashes are not in it). The list is also read when the mode
      opens and after every reload.
    How: `src/stash.rs` (UI-free) reads the list from the `refs/stash`
    reflog with gix, the files with `diff::tree_changes` (split out of
    `commit_changes`), and runs `git stash push/apply/pop/drop`;
    `src/stash_view.rs` draws the mode and its dialogs; `app.rs` adds the
    mode, the panels and the key routing. The Stashes panels share their
    sizes with History's.
    Tests: 90 → 93 (reflog messages, push arguments, and a full stash /
    list / files / apply / pop / drop / staged-only round trip in a real
    repository; the watcher test now covers `refs/stash`).
    Measured on macOS (arm64, release): binary 6,326,832 → 6,376,528
    bytes (+49,696).
    Checked on macOS in the app, on a throwaway repository: the mode lists
    two stashes with their files and diffs (including an untracked file
    from `-u`); Apply onto a conflicting change showed git's refusal;
    Stash changes with a message emptied Changes and added the stash;
    Pop restored the change; Drop asked and dropped; a `git stash` in a
    terminal appeared within two seconds. ⌘3 and the arrow keys were not
    pressed (the test tool cannot send ⌘ keys in the background).
    Left for later: a Stash button in the Changes mode (done in step 39);
    Apply with `--index` (restore what was staged; done in step 51); "New
    branch from stash" (done in step 48); keyboard
    for the stash's files; noticing a drop of an older stash made in a
    terminal (it changes only `logs/refs/stash`, which is not watched) until
    the mode is opened again.

19. ✅ **Conflicts** (from LATER.md). When a merge, pull, cherry-pick,
    revert, rebase or `git am` stops on conflicts, in DoGit or in a
    terminal, the Changes mode shows it at the top, in a box with the
    warning color, and the Changes button turns that color too:
    - What is in progress: "Merging Merge branch 'feature'", "Cherry-picking
      1a2b3c4d Subject", "Rebasing feature (2 of 5)" (read with gix:
      `repo.state()` and the files git leaves in `.git`), and "N files in
      conflict. Resolve each, then Continue." or "All conflicts are
      resolved. Continue to finish the merge."
    - **Continue** (enabled once no file is in conflict) runs `git commit
      --no-edit --cleanup=strip` for a merge, else `cherry-pick` / `revert`
      / `rebase` / `am --continue` with `core.editor=true`, so git's
      prepared message is kept without opening an editor, and the commented
      "# Conflicts:" lines are dropped. **Abort…** asks in the box, then runs
      `--abort`. Both reload the history.
    - Each conflicted file has its own list (no longer in Unstaged): the
      name, how it conflicts ("both changed", "deleted by theirs"), "·
      markers" while `<<<<<<<` lines are left, and a **Resolve** menu (also
      on right-click): Mark resolved (`git add`), Use ours / Use theirs
      (`checkout --ours/--theirs` + `add`, or `git rm` where that side
      deleted the file, which the item says), Open in editor, and Open in
      <tool> when `merge.guitool` or `merge.tool` is set (`git mergetool
      --no-prompt`; DoGit waits for it to close). Without a configured tool
      the item is not offered: git would start a terminal tool.
    - The diff of a conflicted file is against our side (HEAD), so the
      markers show as added lines.
    - A stash that did not apply cleanly leaves conflicts and no operation:
      the box says so, without Continue or Abort; the stash is kept.
    - The `.git` watcher re-reads the status when `MERGE_HEAD`,
      `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `rebase-merge` or `rebase-apply`
      appear or go.
    How: `src/conflicts.rs` (UI-free) has the operation and conflict
    kinds, the git arguments, take-a-side, mark resolved, continue, abort,
    the merge tool and the marker check; `worktree::status` adds the
    operation, the merge tool and each conflicted file's kind and markers;
    `worktree_view.rs` draws the box and the menu.
    Tests: 93 → 99 (a merge resolved by taking sides and continued, a
    cherry-pick edited by hand and continued, a rebase aborted, a stash
    conflict, the commands, the marker check; the status parser and the
    watcher cover the new cases).
    Measured on macOS (arm64, release): binary 6,376,528 → 6,426,176
    bytes (+49,648).
    Checked on macOS in the app, on a throwaway repository: a merge with a
    both-changed and a deleted-by-theirs file showed the box, the kinds and
    "· markers"; Use ours, an edit made outside DoGit, Mark resolved and
    Continue made the merge commit, and the history reloaded. A cherry-pick
    started in a terminal appeared on its own; Abort… asked, then restored
    HEAD and the files. The first try kept git's "# Conflicts:" comment
    lines in the merge message; `--cleanup=strip` fixed that.
    Not tried by hand: a rebase, Open in editor, and a merge tool.
    Left for later: Skip for a rebase or cherry-pick step (done in step
    47); editing the
    message before Continue; keyboard for the conflicts list; telling the
    user about conflicts from History (only the Changes button's color
    does now).

20. ✅ **File history and blame** (from LATER.md).
    - **Show file history**: right-click a file in a commit's files (or in
      the Changes lists, for a tracked file). The History list then shows
      only the commits that changed it, following renames (`git log
      --follow`, from the commit it was opened on back; from HEAD for
      Changes), laid out like "Current branch only" (`graph::layout_subset`).
      A bar above the list says "History of src/app.rs · 12 commits" with
      ✕ All commits (also Esc) to go back; the status reads "12 of 33
      commits"; "Current branch only" is hidden meanwhile. Selecting a
      commit opens that file in its files and diff, under the name it had
      then. A reload reads the file's history again.
    - **Blame**: a Diff | Blame switch in the History diff header, or Blame
      in a file's right-click menu. The panel shows the file as it is in
      the selected commit, each run of lines with the commit that last
      changed it (short hash, author, age; summary and date on hover);
      lines from the selected commit are tinted. Clicking the column
      selects that commit. The switch stays on while browsing commits.
      Deleted files and submodules say there is no blame.
    - Copy path in both file menus.
    How: `src/file_history.rs` (UI-free) runs `git log --follow
    --name-status` and `git blame --porcelain` through the CLI (gix's
    blame would add its size) and parses both; `src/blame_view.rs` draws
    the blame; `app.rs` keeps the file view next to the HEAD view, and
    `show_diff` is split into `diff_header` and `diff_body` for the switch.
    The X icon (Phosphor) joins the embedded subset as `icons::CLOSE`.
    Tests: 99 → 102 (log parsing with a rename and a merge, blame
    porcelain with time zones and tabs, and both against a real repository
    with a rename).
    Measured on macOS (arm64, release): binary 6,426,176 → 6,475,808
    bytes (+49,632).
    Checked on macOS on this repository: the history of `src/watch.rs`
    showed the same 3 commits as `git log --follow`, opened `watch.rs` in
    each, and blamed it, tinting all lines in the commit that added it. The
    background test tool cannot right-click, and its clicks on the Blame
    switch went to a history row hidden under it in the accessibility tree.
    So both views were opened with a throwaway test build, which was not
    kept. Not tried by hand: the menus themselves, Esc, and clicking the
    blame column.
    Left for later: blame of the working copy (Changes; done in step 49);
    history of a folder (done in step 51); keyboard for the blame; showing only the followed file's
    changes in a commit's files.

21. ✅ **Error log** (from LATER.md).
    - Failed git commands (the command, the repository and git's message),
      repositories that fail to load, background work that stops, and
      panics are appended to `dogit.log` in the settings folder, next to
      `repos.txt`, each with the time:
      ```
      2026-12-15 02:56:12 UTC  git fetch --all --prune --progress (in /path/to/repo)
          fatal: '/path/to/remote' does not appear to be a git repository
          fatal: Could not read from remote repository.
      ```
    - Past 1 MB the file moves to `dogit.old.log` and a new one starts,
      so at most about 2 MB are kept.
    - **Open log folder** in the settings menu shows the folder (its tooltip
      names the file).
    - Questions whose "no" is a normal answer (does HEAD exist, is the
      stash still there) use `worktree::probe_git` and are not logged.
    How: `src/errlog.rs` (UI-free) holds the file's path once `main` calls
    `errlog::init` (only the first DoGit; a second launch hands over and
    ends), and sets a panic hook that logs, then runs the usual one.
    `worktree::run_git` and `remote::run_streaming` log on failure;
    `app.rs` logs load failures. Tests never call `init`, so they write
    nothing.
    Times are in UTC: local time would come from
    `gix::date::Time::now_local_or_utc`, whose jiff time zone lookup
    measured +198,816 bytes (+116,000 for jiff's UTC clock alone), against
    +32 for the standard clock.
    Tests: 102 → 105 (entry format and time zones, command quoting, the
    1 MB move).
    Measured on macOS (arm64, release): binary 6,475,808 → 6,475,840
    bytes (+32).
    Checked on macOS: a Fetch from a repository whose remote does not
    exist wrote the entry above; Open log folder opened it in Finder.
    Not tried: a panic or a failed load in the app.
    Left for later: a "Show log" view inside DoGit (done in step 52);
    logging the toasts of actions that fail without running git.

22. ✅ **Syntax highlighting** (from LATER.md).
    - Diffs (History, Changes, Stashes) and blame color code by language:
      keywords, strings, comments, constants (numbers, `true`, `ALL_CAPS`,
      shell variables), function names (a name before `(`, Rust macros,
      decorators) and type names (capitalized, where languages name types
      that way). Picked by file name or extension; the file name's tooltip
      says "Highlighted as Rust".
    - 24 language families: Rust, C/C++/Objective-C, C#, Java (also
      Groovy, Gradle, Scala), Kotlin, Swift, Go, JavaScript/TypeScript,
      Python, Ruby, PHP, shell, PowerShell, SQL, Lua, TOML, INI (and git
      config), YAML, JSON, HTML/XML, CSS, Markdown (headings, code spans
      and blocks only), Dockerfile, Makefile.
    - Block comments and multi-line strings are right in the middle of a
      hunk: each diff line gets the state its whole file (old or new) is in
      at that line.
    - Colours per theme in `palette.rs` (GitHub's, two darkened in light
      mode), held by the contrast tests to 4.5:1 on the panel and to the
      body-text rule on the diff rows.
    How: chosen after measuring the options in small binaries with this
    release profile, on `src/app.rs` (2,317 lines): a small scanner like
    egui_extras' built-in one +33 KB and 3 ms; syntect +0.9 MB (C regex) or
    +1.5 MB (fancy-regex), 82 or 310 ms, +3.7 or +19 MB of memory;
    tree-sitter +2.1 MB for Rust alone (about +0.4 MB per more language),
    21 ms, +10 MB; giallo +2.8 MB, 24 ms, +51 MB.
    `src/highlight.rs` (UI-free) has the languages as data (comment
    markers, quotes, keywords and a few switches) and the scanner:
    `line_states` gives the state at the start of each line (a block
    comment, a quote, a Rust raw string), `line` splits one line into
    coloured pieces. `FileDiff::highlight` and `file_history::blame` store
    the states; `src/code_view.rs` paints the lines on screen.
    Tests: 105 → 111 (the languages, carrying states over lines, Rust
    chars against lifetimes and raw strings, config and markup languages,
    char boundaries with non-ASCII text, diff lines getting their file's
    state; palette contrast for the new colours).
    Measured on macOS (arm64, release): binary 6,475,840 → 6,509,264
    bytes (+33,424). On `src/app.rs` (2,325 lines) the states take 1.9 ms
    (in the diff's background job) and the 60 lines on screen 37 µs a
    frame.
    Checked on macOS on this repository: a Rust file and a Markdown file
    in commit diffs, in the dark and light themes, and the blame of a
    Rust file (opened with a throwaway test build, as in step 20; not
    kept). Not tried: the language tooltip, Changes and Stashes diffs (the
    same painter), Windows and Linux.
    Left for later: a setting to turn it off; nested block comments
    (Rust, Swift); more languages (Dart, Zig, Elixir, Haskell, …) (these
    three done in step 52); C++ raw strings; JS regex literals.
23. ✅ **A little custom theming: macOS title bar and accent colour** (part
    of LATER.md's custom theming; the rest stays there).
    - macOS: the toolbar is the title bar. The window draws under a
      transparent title bar (`with_fullsize_content_view`,
      `with_titlebar_shown(false)`, `with_title_shown(false)`); the toolbar
      starts after the close, minimise and zoom buttons and its row is
      centred on them at any zoom (at large zooms it stops at the top
      edge). Its empty space drags the window (`StartDrag`) and a
      double-click zooms it. In full screen it starts at the left edge.
      Windows and Linux are unchanged.
    - Accent colour: `accent = "#rrggbb"` (or `#rgb`) in `[general]` of
      `config.toml`, `""` for the theme's own colours (the default; new
      config files get the line, older ones work without it). It colours
      the row and text selection, the selection outline (focus outline,
      selected toggles), the text cursor and the current-branch badge. The
      settings menu has the theme's own colour and eight presets (blue,
      purple, pink, red, orange, yellow, green, graphite) as swatches; a
      colour from the file shows as a ninth. The menu now stays open on
      clicks inside, so themes and accents can be compared.
    How: `src/palette.rs` gives each colour the accent replaces the
    accent's hue at the replaced colour's luminance (mixed with black to
    darken, which keeps the hue, or white to lighten), so contrast is what
    the defaults have whatever colour the user picks. `with_accent` makes
    the egui `Visuals` for each theme, set with `set_visuals_of`; the badge
    reads the accent from a global set with the config. `src/config.rs`
    reads and writes the colour; `src/title_bar.rs` (UI-free) has the room
    for the window buttons (76 pt, centre line at 16 pt, measured on
    macOS 26). egui's colour picker was tried first: it adds 49,776 bytes,
    and a menu closes when its popup is clicked, so presets replaced it.
    Tests: 111 → 115 (accents of every kind keep the contrast in both
    themes, darkening keeps the hue, the stored accent; reading, writing
    and rejecting colours in the config; the toolbar row centred on the
    window buttons).
    Measured on macOS (arm64, release): binary 6,509,264 → 6,509,264
    bytes, unchanged (machine code 4,579,220 → 4,573,652 bytes as inlining
    shifted, constants +384; both fit in the file's page padding).
    Checked on macOS on this repository: the toolbar beside the window
    buttons, dragging the window by the toolbar, double-click to zoom and
    back, buttons still clickable; a red accent in the dark and light
    themes (selection, Diff toggle, badge, selected file); green and the
    theme default picked from the settings menu (applied at once, written
    to the file). Not tried: full screen, zoom other than 1.0, Windows and
    Linux (where only the accent applies).
    Left for later (in LATER.md): our own title bar on Windows (done in
    step 41) and Linux,
    theme colours in `config.toml`, following macOS's double-click
    setting.
24. ✅ **Fonts and theme presets** (from LATER.md's custom theming; the
    rest stays there).
    - Theme presets: besides egui's Light and Dark, **Paper** (warm,
      cream panels, amber selection, brown current-branch badge) and
      **Dim** (softer blue-gray, as GitHub's dark dimmed). `theme` still
      picks system, light or dark; `light_theme = "light" | "paper"` and
      `dark_theme = "dark" | "dim"` in `config.toml` pick their colours.
      The settings menu shows the four as swatches in their own colours,
      under the theme; a preset of the other mode also switches an
      explicit Light or Dark theme to it, so the click shows (with System
      it waits for the system). The accent colour applies on top.
    - Fonts: `ui_font` and `code_font` in `config.toml`, each an installed
      font's name (`"Inter"`, `"JetBrains Mono"`) or a font file's path
      (`~/` works; Windows paths in single quotes, which the config reader
      now takes as TOML literal strings), `""` for the built-in fonts.
      `code_font` is for diffs, blame and hashes. `code_size` (8 to 24,
      default 12.5) sizes code text at zoom 1.0, apart from zoom. A name
      that is not installed, a file that cannot be read or is not a font,
      or a font without Latin letters is listed with the config's problems
      (gear count, F1) and the built-in font is used. Changes apply when
      the file is saved, like the rest of the config.
    - List rows (history, stashes, diff, blame, file trees, the branch and
      repository windows) grow when a font is taller; with the built-in
      fonts every row keeps its height.
    How: `src/themes.rs` (UI-free) has the presets as egui `Visuals`
    (egui's light or dark with the panels, fields, separators, buttons,
    selection, links and warning colours replaced) and a `Palette` each
    (`PAPER`, `DIM` in `palette.rs`); `Palette::of` finds the preset from
    the panel colour, which differs for each, so nothing global is kept.
    `src/fonts.rs`: fontique, skrifa and harfrust were already in the
    binary through eframe's `system_fonts` (egui's fallback for scripts
    its fonts lack) and are now direct dependencies at the same versions.
    fontique lists the installed fonts and finds the family's regular
    face; skrifa and harfrust are the two parsers egui runs on a font, and
    egui panics (the app aborts) if either fails, so DoGit runs them first.
    The user's fonts go first in their egui families, with the built-in
    fonts after them for missing characters; the code font (the user's or
    Hack) gets egui's `FontTweak::scale` of `code_size / 12.5`, which also
    scales its row height. Phosphor's icons are in Unicode's private-use
    area, after the UI font, and some UI fonts have glyphs there (Inter
    showed letters for the folder, branch and gear icons): such a font is
    passed to egui with a new `cmap` (one format-12 subtable) without
    U+E000–U+F8FF and its other tables copied. The lookup by name runs on
    a thread started before the window opens; the app waits up to 0.5 s
    for it, then carries on with the built-in fonts and swaps when it
    arrives. `fonts::row_height` gives a row's height for its fonts:
    the built-in height, or the tallest font's row height plus the room
    the built-in fonts get. `with_luminance` (accent colours) now rounds a
    channel step away from mid-gray, so the contrast tests hold for every
    accent on every preset instead of passing within 0.05 by luck.
    Also: a clippy warning of the latest stable in `highlight.rs` (an `if`
    that belonged in the match guard), which would fail CI.
    Tests: 115 → 124 (presets: keys, found from their visuals, contrast of
    text, buttons, selection, links and outlines, every palette and every
    accent on every preset; config: presets, fonts, code size, literal
    strings; fonts: paths and names, files and bad files, private-use
    glyphs taken out and the icons resolving to Phosphor, the `cmap`
    writer, the families' order and the code scale, row heights). An
    ignored test times a lookup by name:
    `DOGIT_TEST_FONT=Inter cargo test --release installed_font -- --ignored --nocapture`.
    Measured on Linux (x86-64, release, this container): binary
    11,291,768 → 11,344,760 bytes (+52,992), the font lookup by name
    15–19 ms with 119 installed fonts (fontconfig). macOS and Windows:
    see step 25 (CI measured them only with both steps).
    Checked on Linux (Xvfb) on this repository: Paper with Inter and
    DejaVu Sans Mono at 14 (taller code rows, icons back after the
    private-use fix); Dim with the built-in fonts (rows as before) and the
    settings menu; clicking Paper while Dark switched to Light and wrote
    both lines; an unknown font, a broken font file and `code_size = 30`
    gave three problems and the built-in fonts. Not tried: macOS and
    Windows, a `.ttc` collection, changing fonts while running.
    Left for later: choosing fonts in the settings menu (a list of the
    installed fonts), a font weight or style, shapes per preset (corner
    radius, flat buttons, shadows), more presets.
25. ✅ **Toolbar icons.** The six text buttons in the toolbar are icons,
    with their names in the tooltips: History (clock), Changes (pencil),
    Stashes (stack), Fetch (cloud with a down arrow), Pull (download),
    Push (upload; Publish is a cloud with an up arrow). The counts stay
    beside the icons (changed files, stashes, commits behind and ahead);
    the tooltips say what they count ("Pull: git pull from origin/main,
    3 commits behind (Ctrl+Shift+L)"). Six more Phosphor glyphs in the
    embedded subset; the arrows the old Pull ↓N / Push ↑N used are gone
    from it.
    Tests: 124 (the icon glyph test covers the new icons).
    Measured on Linux (x86-64, release): binary 11,344,760 → 11,347,448
    bytes (+2,688).
    Measured by CI (run 49546945974) with steps 24 and 25 together:
    macOS 6,509,264 → 6,558,944 bytes (+49,680); Windows 7,455,232
    bytes (no figure from step 23 to compare with); Linux on CI
    11,278,840 bytes.
    Checked on Linux (Xvfb): the icons in the dark theme, the History,
    Stashes and Push tooltips.

26. ✅ **Profiling after steps 17–25.** The code before step 17
    (707a26a) and after step 25, built the same way and run one after the
    other on the same machine (Linux x86-64, 4 cores, this container) and
    repository: rust-lang/rust, 357,263 commits, 371 graph lanes,
    commit-graph written, warm cache. Three runs each; ranges below. The
    numbers in step 8 come from a different repository and machine, so
    they are compared only with each other here.

    | | Before step 17 | Step 25 | Now |
    |---|---|---|---|
    | History load | 2.22–2.52 s | 2.25–2.47 s | 2.38–2.60 s |
    | Graph layout | 0.26–0.30 s | 0.25–0.30 s | 0.29–0.38 s |
    | Reload, nothing new | 0.16–0.17 s + graph 0.24–0.26 s | 0.16–0.18 s + 0.27–0.29 s | 0.16–0.18 s + 0.26–0.32 s |
    | Working-copy status | 184–211 ms | 187–201 ms | 192–197 ms |
    | Slowest single-file diff (the app diffs the selected file) | 14–16 ms | 68–72 ms | 42–43 ms |
    | All files of the largest commit (2,136 files) | 0.39–0.44 s | 1.48–1.69 s | 0.78–0.92 s |
    | App memory, private, after load | 479–480 MB | 482 MB (one run) | 480–483 MB |
    | CPU while scrolling the history for 20 s | 48.6–48.7 s | — | 47.7–48.4 s |

    Memory and scrolling are the app under Xvfb with software OpenGL
    (Mesa's llvmpipe, which takes much of the memory and nearly all of the
    scrolling CPU), 20 s after opening the repository; scrolling is 200
    wheel steps down and 200 up at 20 a second. Idle CPU after load is 0
    for both. Memory breakdown, unchanged: commit structs 52 MB, text
    20 MB, parents 9 MB, `index_of` ~14 MB, graph 18 MB.

    What got slower: diffs, by step 22's highlighting. To give each diff
    line the state it starts in (inside a comment or a string), the old
    and new file are scanned from their first line, and that scan built
    every line's coloured spans and looked up every word, only to throw
    them away. Fixed in `highlight.rs` and `diff.rs`:
    - `line_states` scans for the state alone: no spans, no keyword
      lookups. A test checks that it ends every line in the same state as
      the full scan, for eleven languages over this file and the README.
    - The scanner skips spaces and tabs before its checks.
    - A diff scans each file only up to the last line it shows.
    On the largest file in those commits (2.4 MB of generated Rust) the
    state scan went from 16 ms to 13 ms per side; the slowest file diff
    from ~69 ms to ~43 ms. The rest of the gap to 15 ms is the scan of
    both sides of a multi-megabyte file, off the UI thread.

    The new views (measured now):
    - Stash list: 20–30 µs (no stashes; it reads the reflog with gix).
    - File history of `src/librustdoc/clean/mod.rs` (2,131 commits,
      several renames): 3.4–3.8 s, all of it `git log --follow` (3.3 s
      run by hand). The same log without `--follow` takes 0.8 s, or
      0.3 s with changed-path filters in the commit-graph (`git
      commit-graph write --changed-paths`), which `--follow` does not use.
    - Blame of that file (3,476 lines from 464 commits): 1.35–1.76 s, of
      which `git blame --porcelain` is 1.1–1.4 s and highlighting ~1 ms;
      the 60 lines of a screen are highlighted in 30–60 µs a frame.
    The history, blame and status run on background threads, so none of
    them stops the UI.

    `load_real_repo` now also prints the slowest single-file diff, the
    status and stash list times, and, with `DOGIT_TEST_FILE` set to a
    path in the repository, the file history, blame and highlighting.
    Tests: 125. Measured on Linux (x86-64, release): binary 11,347,448 →
    11,347,832 bytes (+384). Not measured: Windows and macOS, the
    252k-commit repository (all of the above is on rust-lang/rust).
    Left for later: file history that shows the log without `--follow`
    first and the renamed past when it arrives (done in step 42, without
    `--follow`).

27. ✅ **Windows installer and releases.** An Inno Setup installer
    (`packaging/windows/dogit.iss`) and a workflow that builds it
    (`.github/workflows/release.yml`).
    - Per-user install into `%LOCALAPPDATA%\Programs\DoGit`, no admin
      prompt; `/ALLUSERS` installs into Program Files for everyone. Start
      menu entry, optional desktop shortcut, the uninstaller in Settings →
      Apps. A fixed `AppId` makes a newer installer an upgrade.
    - **Open in DoGit** on folders and on the background of an open folder
      (`Directory\shell` and `Directory\Background\shell` under the
      install's `Software\Classes`; a task, on by default). It runs
      `dogit.exe "<folder>"`: `gix::discover` finds the repository above a
      subfolder, and a running DoGit takes the path (step 13's single
      instance). On Windows 11 the classic entries are under "Show more
      options"; a top-level entry needs a packaged app (MSIX) with a
      shell extension.
    - Upgrades close a running DoGit, also one hidden in the tray
      (`CloseApplications=force`); the uninstaller stops it and removes
      the Explorer entries and the **Start with Windows** value. Settings
      in `%APPDATA%\DoGit` stay.
    - The version comes from Cargo.toml: build.rs (winresource) already
      puts it in the .exe; the workflow passes it to the installer and,
      on a tag, checks that `vX.Y.Z` matches it.
    - The workflow, on a `v*` tag, on a pull request that changes the
      packaging, or by hand: builds `dogit.exe`, signs it if the
      repository secrets `WINDOWS_CERT_PFX` (base64 .pfx) and
      `WINDOWS_CERT_PASSWORD` are set (imported into the runner's
      certificate store, signed by thumbprint with a timestamp, so the
      password is on no command line; Inno Setup signs the installer and
      uninstaller the same way), builds the installer, **installs it
      silently, checks the files, the Start menu entry, the Explorer
      command and the uninstall entry, uninstalls and checks they are
      gone**, then zips the .exe, writes `SHA256SUMS.txt` and keeps all
      three as the run's artifact. On a tag it also creates the GitHub
      Release with them.
    - **winget** (`packaging/windows/winget.ps1`): every run writes the
      release's manifests (package `Doolooper.DoGit`, schema 1.9: the
      installer's URL on the GitHub Release and its SHA-256, per-user and
      all-users scopes with `/CURRENTUSER` and `/ALLUSERS`, Inno Setup's
      uninstall key as the product code so winget sees the installed
      version, Git for Windows as a dependency) into the artifact. On a
      tag, with the repository secret `WINGET_TOKEN` (a GitHub token with
      the `public_repo` scope), `wingetcreate submit` opens the pull
      request to microsoft/winget-pkgs from that token's account; the
      first one also adds the package. Microsoft's bots install it there
      and a moderator merges it, after which `winget install
      Doolooper.DoGit` works. The repository is public since this step,
      so the download links work for winget.
    - To release: set `version` in Cargo.toml, commit, then
      `git tag v0.2.0 && git push origin v0.2.0`.
    Checked on GitHub's Windows runner (runs 49559512150 and
    49561591748, unsigned, version 0.1.0): the installer compiles in 7 s
    (Inno Setup 6 is on the runner image), installs silently into
    `C:\Users\runneradmin\AppData\Local\Programs\DoGit` with the Start
    menu entry, the Explorer command `"...\dogit.exe" "%1"` and the
    uninstall entry at version 0.1.0, and uninstalls leaving none of
    them. `winget validate` passes the manifests (only the Git.Git
    dependency is not checked offline). Sizes: installer 4,693,844 bytes,
    zip 3,717,390 bytes (the .exe is 7,455,232). Not tried by hand: the
    wizard, "Open in DoGit" in Explorer, an upgrade over a running DoGit,
    `/ALLUSERS`, signing (no certificate yet).
    **Released as v0.1.0** (run 49567611622, from b25ab84): the GitHub
    Release has the installer (4,693,721 bytes), the zip (3,717,391) and
    `SHA256SUMS.txt`; wingetcreate opened
    microsoft/winget-pkgs#507211 for `Doolooper.DoGit` 0.1.0. The token
    now reaches wingetcreate in `WINGET_CREATE_GITHUB_TOKEN` rather than
    on its command line, which it warned could be logged.
    **Released as v0.2.0** (run 51119222437, from f7f33c8): the installer
    (5,306,412 bytes), the zip (4,796,951) and `SHA256SUMS.txt`. The winget
    step failed: wingetcreate could not sync the fork
    `Doolooper/winget-pkgs`, which has to be synced by hand first.
    **0.2.1** is not sent to winget: the workflow skips that step for its
    tag only.
    Left for later: a code-signing certificate (until then SmartScreen
    warns on first run; Azure Trusted Signing would need its own sign
    step); an ARM64 build (x64 runs emulated there); a top-level Windows
    11 context-menu entry (MSIX).

28. ✅ **Search the history** (from LATER.md; design in UI.md section 7).
    Ctrl+F (`search` in `[keys]`) or the magnifying glass in the toolbar
    opens a bar above the history that filters it as you type.
    - `search.rs`: every word must be in the summary, the author's name or
      a branch or tag name, or start the hash (from 4 digits), ignoring
      case. Plain substrings, not `fuzzy.rs`, which would match most
      summaries (step 34 added a stricter one for words that are nowhere).
      Up to 20,000 rows are searched in the frame, more on a
      background thread. It searches the rows shown: everything, the
      current branch only, or one file's history.
    - The matches are shown as the HEAD view is, with a dot per row and no
      lines (`Graph::dots`). Views now find a commit's row by binary
      search, without a map per view.
    - Enter / Shift+Enter, Up/Down and Page Up/Down work in the box; Esc
      goes back to the whole history at the selected commit.
    - Found on the way: a jump from a short list to a row far down a
      longer one scrolled away again, as egui 0.38 takes an offset past
      the last pass's length for overscroll and springs back. The history
      now takes its new length in a discarded pass before it scrolls.

    Measured on macOS (Apple silicon), on a generated repository of
    357,000 commits (random summaries of 4 to 12 words, 5,000 authors, 100
    tags), best of 5, one thread:

    | Query | Matches | Time |
    |---|---|---|
    | `e` | 354,001 | 13 ms |
    | `fix` | 64,767 | 44 ms |
    | `merge pull` | 80,723 | 45 ms |
    | `zzzzzz` | 0 | 42 ms |
    | `größe` (not ASCII) | 358 | 93 ms |
    | a hash's first 8 digits | 1 | 55 ms |

    All matches arrive at once, so these are also the times to the first.
    Memory of the app there: 259 MB, and 277 MB while a search matches
    354,001 commits (`footprint`). Binary 6,558,928 → 6,575,520 bytes
    (+16,592). Tests: 132. Time it on any repository with
    `DOGIT_TEST_REPO=... cargo test --release search_real_repo -- --ignored --nocapture`.
    Checked in the app on macOS: typing, highlights, all the keys, no
    matches, a hash, a parent link out of the search, with "Current branch
    only", in a file's history, and on the generated repository. Not
    checked: Windows and Linux, the light themes.
    Left for later: the rest of search (done since: full messages in step
    36, a diff or blame in step 35, code changes in steps 44 and 50);
    highlighting the branch or tag badge that matched.
    Since then: "Current branch only" has a shortcut, Cmd+Shift+B
    (`current_branch` in `[keys]`). In a config file from before, a key of
    the user's own that is the same keeps its action, and F1 says so
    (not for zoom, F1 and quit, which come later in the list).
    Binary on macOS 6,575,504 → 6,575,520 bytes; tests 140.

29. ✅ **GPUI in egui's place.** The front end tried out on the branch
    `experiment/gpui` ([GPUI.md](GPUI.md)) is the app now; the egui one is
    gone, with `eframe`, `rfd`, `egui-phosphor`, `fontique`, `skrifa` and
    `harfrust` as dependencies of ours.
    - What was `gpui/` is in `src/`, `assets/icons/` and the root's
      `Cargo.toml`. 18 egui files were removed, and what only they used in
      the shared modules: panes and scrolling in `nav.rs`, the control
      colours in `palette.rs`.
    - One DoGit again: the program is `dogit`, with the `instance.txt` and
      sign-in entry of the egui app, so a user of 0.1.0 keeps settings,
      repositories and Start with Windows. (A `gpui` folder in the settings
      folder is from the experiment and can go.)
    - New, as the egui app had it: the icon in the Dock (macOS), in the .exe
      (`build.rs`) and of the window (X11).
    - Tests run as `cargo test`, without `--release` (see GPUI.md), also in
      CI, which is one job per system again. 216 tests on macOS.
    - Measured on macOS: binary 6,575,520 → 7,550,608 bytes (+975,088), memory
      on 250k commits 219–239 → 182–200 MB. In CI
      9,351,168 bytes on Windows (egui 7,485,952) and 18,350,208 on Linux
      (11,319,160).
    - Two tests of the repository window failed on some Macs: its search is in
      the whole path, and the folder for temporary files can have the letters
      searched for in its random name. They look at the best match only now.
    - After a first use: a repository opens with its newest commit selected,
      so that its details and diff are there (there is no way to select
      nothing); when the selected commit is gone after a reload, the first
      one in view is taken. The graph has 3 pt more room on its left. Binary
      unchanged; 217 tests.
    - Tried in the app on macOS: history, file tree, diff, Changes, a second
      launch. Not seen: the Dock icon by eye, and anything on Windows and
      Linux by hand.

30. ✅ **Discard changes, amend the last commit.** Both in Changes.
    - Discard, for a file or folder of the unstaged list (its menu, Delete or
      Cmd/Ctrl+Backspace) or all of it ("Discard all…"). It always asks, and
      says which files go back and which new ones are deleted. A changed file
      goes back to what is staged of it, or else committed
      (`git restore --worktree`); an untracked one is deleted (`git clean -f`,
      then the folders that became empty); one known by name only
      (`git add -N`) with `git rm -f`, as `restore` would leave it empty.
      Submodules and repositories inside this one are left alone.
    - What is asked about follows the status while the question is open: a
      file that was staged, or became another kind of change, is taken out.
    - Amend: a box under the message (Cmd/Ctrl+Shift+A) puts the last
      commit's message in the field; the draft that was there comes back
      after. With nothing staged only the message changes
      (`git commit --amend --cleanup=whitespace`, which keeps lines that
      start with `#`). Not before the first commit or during a merge, rebase
      and the like.
    - It amends only the commit whose message was read: if HEAD is another
      one by then, it stops, and a message that was changed stays.
    - When the upstream has the commit already, a line says that the amended
      one can only be pushed by force.
    - Two more shortcuts, `discard` and `amend`: 23.
    - Binary on macOS 7,550,608 → 7,583,824 bytes (+33,216); tests 227.
    - Looked at in drawn pictures, light and dark; not tried by hand in the
      app, nor on Windows and Linux.
    - An amended commit that was pushed needed a terminal until step 31.

31. ✅ **Force push with lease.** For a branch whose pushed commits were
    amended, rebased or reset.
    - Push stays a normal push. When git refuses it as "non-fast-forward",
      the bar that says so has "Force push…", for that branch and until the
      bar is dismissed. Not when it says "fetch first": the remote then has
      commits that are not known here.
    - It asks first: the branch, the remote, how many commits are dropped
      there and how many come instead.
    - `git push --force-with-lease=<ref>:<id> <remote> <commit>:<ref>`, with
      the upstream's commit and the branch's as they were counted for the
      question. If the remote has another commit by then, git refuses, also
      when a fetch in the background brought that one in, which a lease
      without an id would let pass. The bar then says to fetch.
    - Only to the upstream, and only if `git push` would go there too
      (`%(push)` of `for-each-ref`): with a `pushRemote` or
      `push.default = nothing` it says to use a terminal.
    - A fetch that starts while the question is open (from the tray) closes it.
    - Not a button in the toolbar, as first tried: at zoom 1.5 in the
      narrowest window it left no room for the names of the repository and
      the branch. And most branches that are apart need a pull.
    - Binary on macOS 7,583,824 → 7,616,944 bytes (+33,120); tests 233.
    - Looked at in drawn pictures, light and dark; tested with local remotes
      only, not tried by hand in the app, with a server, or on Windows and
      Linux.

32. ✅ **Stage, unstage and discard single hunks and lines.** In the diff of
    the Changes mode.
    - Each hunk's header has icons for all of it, where the other rows have
      line numbers: + or −, and an arrow back for discarding. Changed lines are picked
      with the mouse (click, drag, Shift, Cmd/Ctrl) or the keys (Tab into the
      diff, Up/Down, Right for single lines, Shift for more), and then Space,
      Delete or the buttons above the diff work on them. After a key the next
      hunk is picked, so Space, Space goes through a file and on to the next
      one, but never from the unstaged list into the staged one.
    - No patch is made: the file is put together from its two sides with only
      the picked lines changed. For the index it is stored with
      `git hash-object -w` and `git update-index --index-info`; discarding
      writes the file itself, and keeps its line endings and mode. An
      untracked file is first made known by name (`git add -N`), which also
      says if it can be executed.
    - Before that, both sides are read and compared again; if they are not
      what is on the screen, nothing is done and it says so.
    - Of a block of changed lines, an added line takes the place of the
      removed one it was picked with, so that "-b +B" of "a b" to "A B" makes
      "a B".
    - Everything picked is the same as the whole file, which can then be
      untracked or deleted too; not for a renamed one, which stays renamed.
    - Whole files only: deleted and conflicted ones, submodules, symbolic
      links, and those that git does not store as they are shown (a filter
      like LFS, an encoding, or line endings it converts, as with CRLF in the
      index and `core.autocrlf`). The last two say so when it is tried.
    - Two more fixed keys are in the F1 list. No new setting: `stage`,
      `unstage` and `discard` work on lines as on files.
    - Tested with 500 random pairs of files: all lines make the other side,
      none changes nothing.
    - Binary on macOS 7,616,944 → 7,650,272 bytes (+33,328); tests 247.
    - Looked at in drawn pictures, light, dark and at zoom 1.5.

33. ✅ **Delete and rename branches.** In the branch window, from a
    right-click menu (check out, show in history, copy name, rename,
    delete) or with F2 and Delete.
    - Deleting always asks. The question says how many commits are on no
      other branch or tag (`git rev-list --count`, leaving out the branch
      itself), and that the branch it follows on the remote stays. As it was
      asked, it is `git branch -D`, or `git tag -d`.
    - If the branch points at another commit by the time of the yes, it is
      not deleted.
    - Afterwards the footer gives the hash it was at, which is all it takes
      to make it again.
    - Renaming works for the checked-out branch too, and keeps the upstream,
      under its old name. The name is checked as it is typed, also against
      the other branches: `a` and `a/b` cannot both be there.
    - The window stays open with the next branch selected, so several can go
      one after the other.
    - Not here: the checked-out branch cannot be deleted, tags cannot be
      renamed, and nothing is changed on a remote.
    - Delete is for an empty search only, as it is a key of the text too; the
      menu works always.
    - Binary on macOS 7,650,272 → 7,700,064 bytes (+49,792); tests 253.
    - Looked at in drawn pictures, light and dark; not tried by hand in the
      app, or on Windows and Linux.
    - Deleting a branch on the remote and "New branch" came in step 38.

34. ✅ **Fuzzy search in the history.** "tlbr" finds "toolbar", "updt deps"
    finds "Update loot-core deps".
    - What is found as typed is shown alone, as before. Only when that is
      nothing, each word of three letters or more that no commit has is
      looked for by its letters, and the bar says so. So a search that
      worked finds the same as before, and the list, which is in the order
      of the history and not best first, does not fill with chance matches.
    - Strict on purpose (`fuzzy::similar`): the first letter starts a word,
      and the others follow in that word. Only if no word has them all may
      they go on at the start of one of the next two words ("fixtool" in
      "Fix the toolbar"). The first try let them jump to any later word: in
      a repository of 6,275 commits "tlbr" then found 41, now 9, all of them
      a toolbar or titlebar; "rfctr" 124, now 91 around "refactor".
    - Not for swapped or wrong letters ("toolabr").

    Measured on macOS (Apple silicon), on a generated repository of 357,000
    commits (not the one of step 28), best of 5, one thread. More than
    20,000 rows are searched in the background.

    | Query | Matches | Time |
    |---|---|---|
    | `fix` (as typed) | 18,607 | 65 ms |
    | `merge pull` (as typed) | 903 | 68 ms |
    | `tlbr` | 19,090 | 172 ms |
    | `updt deps` | 196 | 444 ms |
    | `fixtest` (two words) | 252 | 141 ms |
    | `eee` | 8 | 655 ms |
    | `zzzzzz` | 0 | 105 ms |

    Binary on macOS unchanged at 7,700,064 bytes; tests 255. Looked at in
    drawn pictures; not tried by hand in the app, or on Windows and Linux.

35. ✅ **Find in a diff or blame** (from LATER.md). A bar between the file's
    name and its lines, in all three modes, each with its own.
    - It opens with Cmd+Alt+F (`find` in `[keys]`), the magnifying glass
      beside the file's name, or Cmd+F when the keyboard is in the diff (a
      click into it is enough). Elsewhere Cmd+F is still the history's.
    - Text as it was typed, ignoring case; not by letters as in the
      history, as here it is a place in the code that is looked for. The
      headers of hunks are left out.
    - Every match is marked, the current one more. Typing goes to the first
      match from what is in view on; Enter, Shift+Enter, Down, Up and two
      buttons go through them, around the ends, also sideways in long
      lines. Page Up/Down scroll the text. Another file, or the blame, is
      searched for the same text at once.
    - Esc closes it before it closes the history search, and leaves the
      keyboard in the diff.
    - Searching 333,284 lines of Rust takes 30 ms, or 51 ms for "e" with
      988,218 matches, so it is done as it is typed (`load_real_repo`
      times it).
    - Binary on macOS 7,700,064 → 7,749,872 bytes (+49,808); tests 260.
    - A test of step 33 counted on the order of two branches that depends
      on the second their commits were made in; it goes by name now.
    - Looked at in drawn pictures, light and dark; not tried by hand in the
      app, or on Windows and Linux.
    - Still to do: match case or whole words (done in step 48); tabs and
      wide characters make the sideways place a bit off (done in step 52).

36. ✅ **Search whole commit messages** (from LATER.md). A box "Full
    messages" in the search bar of the history, off at first.
    - Each word may be in the summary, author, hash, names or anywhere in
      the message. What matches is marked in the message beside the list.
    - The messages are not kept in memory: each search reads the commits
      again with `gix` on all cores, in the background, and stops when the
      text changes. `git log --grep` was not used, as a word may also be in
      a branch name or an author, which are here already.
    - By letters (step 34) only in what is in memory: in whole messages
      nearly any few letters are found somewhere.
    - The box is not kept in the settings.

    Measured on macOS (Apple silicon) on 250,000 generated commits with
    messages of 0 to 10 lines (an 81 MB repository), best of 3
    (`search_real_repo`), files already in the system's cache:

    | Query | First lines only | Whole messages |
    |---|---|---|
    | `fix` | 28 ms | 183 ms |
    | part of a hash | 25 ms | 237 ms |
    | `tlbr` (by letters) | 80 ms | 491 ms |
    | `zzzzzz` (nothing) | 57 ms | 484 ms |
    | `updt deps` (two words, by letters) | 236 ms | 1,013 ms |

    Binary on macOS 7,749,872 → 7,749,904 bytes (+32); tests 262. Looked
    at in drawn pictures; not tried by hand in the app, or on Windows and
    Linux.

37. ✅ **Changed words, and line counts per file** (from LATER.md).
    - In a removed line and the added line that replaces it, the words that
      differ are on a stronger colour. Names and numbers are whole words;
      changed words beside each other are one mark; a change of only space
      is marked too.
    - Which lines go together is found by what they have in common, in
      their order, so a line put in between does not shift the others.
      Lines with less than half in common are not marked. A very large
      block goes by its order, if as many lines were removed as added.
    - The marks keep text at 4.5:1 and coloured code at 3.2:1 or more in
      every preset (a test checks it); that is less than for the rest of a
      diff row, for a few words.
    - Every file in History, Changes and Stashes shows its "+5 −2", the
      same numbers as its diff's header. None for binary files, submodules,
      conflicts and renames without a change.
    - Counted in the background on all cores, and stopped when another
      commit is selected. In Changes they are counted again at each
      reading, the last ones staying until then, and not at all with more
      than 5,000 changed files.

    Measured on macOS (Apple silicon) with `load_real_repo`, on a generated
    repository with a commit that changes 10,001 files:

    | What | Time |
    |---|---|
    | Counting the lines of 10,001 files of a commit | 111 ms |
    | Counting 5,000 changed files in the working copy | 151 ms |
    | Changed words of 20,000 rewritten lines in one file | 105 ms |
    | In this repository: a commit of 81 files | 4 ms |
    | In this repository: changed words, the slowest file | 1.5 ms |

    Binary on macOS 7,749,904 → 7,799,600 bytes (+49,696); tests 268.
    Looked at in drawn pictures, light and dark; not tried by hand in the
    app, or on Windows and Linux.

38. ✅ **Branches on the remote, new branches, and where to push** (from
    LATER.md).
    - A branch of a remote can be deleted in the branch window, by Delete or
      its menu. The question names the remote, says it goes for everyone,
      how many commits are on no other branch or tag, and which of your
      branches follow it; those stay.
    - It is `git push --delete` with a lease on the commit that was asked
      about: if the branch has changed there since the last fetch, nothing
      is deleted. Esc cancels it while it runs, for a remote that does not
      answer.
    - "New branch…" beside the search (Cmd/Ctrl+N), or the menu: from the
      selected branch or tag, or from HEAD on a folder. A search that finds
      nothing is the name to begin with. It is checked out or only made, as
      from a commit's menu.
    - A branch made from `origin/main` does not follow it (`--no-track`), or
      a push could go to main.
    - The arrow beside Push (Cmd+Alt+P / Ctrl+Alt+P, `push_to` in the
      config; "Push To…" in the menu bar) asks for the remote and the branch
      there, starting where the branch is pushed now. It says whether that
      makes a new branch, and can follow it from then on (Tab); at first on
      only for a branch without an upstream. Never by force, except that a
      refused push to the upstream offers "Force push…" as Push does.
    - Publish with several remotes and none called origin still fails, and
      now points to "Push to".
    - What exists on a remote is known from the last fetch; it is not asked.
    - Binary on macOS 7,799,600 → 7,865,936 bytes (+66,336); tests 277.
    - Tried against bare repositories in the tests only, not a server.
      Looked at in drawn pictures, light and dark; not tried by hand in the
      app, or on Windows and Linux.
    - Left for later: push tags, push a branch that is not checked out
      (both done in step 51).

39. ✅ **A Stash button in Changes** (from LATER.md).
    - "Stash…" at the end of the Commit row asks what the Stashes mode asks:
      a message, and what to take. Changes stays in front and says
      "Stashed"; the number on the Stashes button goes up.
    - Cmd/Ctrl+Shift+T (`stash` in the config), or "Stash Changes…" in the
      menu bar, from any mode: in Stashes it asks there, from History it
      goes to Changes.
    - With only untracked files changed, "Also untracked files" is chosen at
      first; before, Enter answered "Nothing to stash".
    - Fixed for both buttons: during a merge, cherry-pick, revert or rebase
      nothing can be stashed. Git allows it and forgets the merge or
      cherry-pick (tried with 2.54), so the next commit would be an ordinary
      one. The tooltip says what to do first, as it does with conflicts, no
      commit yet, or nothing changed.
    - Binary on macOS 7,865,936 → 7,882,544 bytes (+16,608); tests 281.
      Looked at in drawn pictures, light and dark; not tried by hand in the
      app, or on Windows and Linux.

40. ✅ **A line between Unstaged and Staged, which moves.** In Changes.
    - The Staged list has a line on top, in the colour of the panel's other
      edges.
    - The line can be dragged: the Staged list takes what the Unstaged one
      gives up. Until it is dragged the two share the room, as before.
      The Staged list stays between 60 points and 75% of the column
      (`parts::MOST_HEIGHT`), and its height zooms; it is not kept after a
      restart, like the panels' widths.
    - The drag has a type of its own (`StagedEdge`), handled by the column
      of the lists, whose bottom is the Staged list's: the mode's own `Edge`
      is measured on the whole mode, commit box included.
    - A window test drags the line up and down to its least.
    - First run of the GPUI app by hand on Windows 11 before this step:
      the window opened and responded, 73 MB private working set on
      DoGit's own repository just after start, and nothing in the error log.
    - Binary on Windows 9,709,056 → 9,712,640 bytes (+3,584); tests 278 on
      Windows (macOS-only ones not counted). Divider looked at on Windows;
      the drag only in the test.

41. ✅ **The toolbar as the title bar on Windows** (from LATER.md's custom
    theming, on hold; Linux keeps the system's title bar).
    - No system title bar: the toolbar is the title bar, as on macOS, and
      ends in our own minimise, maximise (restore when maximised) and close
      buttons (`caption.rs`). They are drawn as the system's: 46 pixels
      wide, 10-pixel glyphs with 1-pixel lines, red under the mouse for
      Close, quieter while another window is in front, and they do not
      zoom. None in full screen.
    - The system does the rest, as GPUI tells it which area is which
      (`window_control_area`): the empty part of the toolbar moves the
      window, a double click there maximises it, a right click has the
      system menu, the maximise button opens Windows 11's snap layouts, and
      Close asks about the tray as before. GPUI keeps the system's frame, so
      the window resizes at every edge, the top too, and snaps.
    - What can be clicked in the toolbar now blocks the mouse with
      `occlude`, not `block_mouse_except_scroll`: with that, GPUI still
      tells the system the toolbar's area is under a button, and the system
      took every press there to move the window (found by hand; GPUI's test
      platform does not ask). See GPUI.md.
    - The narrowest window is 138 pixels wider on Windows, for the buttons.
    - A window test checks where the buttons are, at two zooms, and that
      full screen has none.
    - While a dialog or menu is open, its cover takes a click on the window
      buttons and closes it, as for the rest of the window.
    - Binary on Windows 9,712,640 → 9,716,224 bytes (+3,584); tests 280 on
      Windows. Tried by hand on Windows 11: the toolbar's buttons, the
      window buttons and moving the window. The macOS part only changed in
      its signature, and was compiled only by CI.

42. ✅ **Faster file history** (from LATER.md). `git log --follow` cannot
    use the changed-path filters of the commit-graph: on a repository of
    78,802 commits that has them, it took 2 to 12 seconds, where a log of
    one name takes 0.1 to 0.5.
    - A log of one name at a time (`file_history::log`), with
      `--full-history --no-merges`: `--follow` prunes no side branch, as the
      name changes on the way, and shows no merge. A plain log hid a move
      away and back on a branch, and a second life of an old name.
    - Each commit of the log that added the name is asked, newest first,
      whether it renamed or copied the file from somewhere: `--follow` on
      that one commit, 0.1 s. Copies too, as `--follow` takes them.
    - At a rename, the old name goes on from the rename's parent. Of the new
      name's other commits, those the rename was made on are an earlier
      life of the name and left out: by ancestry (`merge-base
      --is-ancestor`, or a log when there are more than six), not by place
      in the log, as that repository has commits dated before the commits
      they were made on.
    - The newer names' commits are shown first, after one log, and the
      older names added as they come; the bar says "following renames…"
      meanwhile (`log_in_parts`).
    - Measured on Windows against `git log --follow`, whole history from
      HEAD (the `as_git_log_follow_on_a_real_repository` test, with
      `DOGIT_TEST_REPO` and `DOGIT_TEST_FILE`, several files split by `;`):

      | File | Commits | Names | Now | `--follow` |
      |---|---|---|---|---|
      | BartUnitTest.cs | 8 | 3 | 3.4 s | 6.8 s |
      | Startup.cs | 309 | 2 | 1.5 s | 11.6 s |
      | UserController.cs | 267 | 2 | 1.9 s | 12.1 s |
      | DevicesManager.cs | 249 | 3 | 1.5 s | 8.5 s |
      | BusEncoderManagerService.cs | 518 | 2 | 1.1 s | 2.1 s |
      | ShardManager.cs | 139 | 1 | 0.6 s | 4.7 s |

      With the commit-graph off (`core.commitGraph=false`): 1.0 to 5.3 s,
      against 2.5 to 12.2 s.
    - The same commits under the same names, in the same order, for four
      of them. For the other two all that is shown is in `--follow` too, in
      its order, and `--follow` has more: 148 commits of another file that
      lived beside UserController.cs on parallel branches, with no rename
      leading there (it wanders in branched history), and an edit of the
      file DevicesManager.cs was copied from, made after the copy.
    - Tests: the parsing, the parts, and a repository with two renames, a
      merge, a move away and back on a side branch, a file gone and back,
      and an earlier life of the last name, against `git log --follow`
      (same commits and names; its commits share a second, so git's order
      by date is not kept); a window test of a file renamed twice.
    - Binary on Windows 9,716,224 → 9,726,976 bytes (+10,752); tests 285.
      Tried by hand on Windows on the same repository.

43. ✅ **Search filters, offered while typing** (the first part of "More
    search" in LATER.md). Typed in the history's search box, among the
    words; a commit must pass every filter and have every word.
    - `author:dana`: the name or email has it. Names are in memory; an
      email is read (`gix`, on all cores, in the background) only for a
      commit whose name does not have it, so no memory is added for them.
    - `after:2024-03` and `before:2024-03`: from, or before, the start of
      that year, month or day, as each commit shows its date (in its own
      time zone). `after:2024 before:2025` is all of 2024. Several of a kind
      take the narrowest.
    - `path:src/` or `path:src/view.rs`: one `git log --format=%H --stdin
      -- <paths>`, with every branch, tag and HEAD on stdin (there may be
      thousands, too many for a command line).
    - A value with spaces is quoted: `author:"Dana Smith"`. Several authors
      or paths are either one. A filter still being typed (no value, or not
      yet a date) does nothing.
    - A list under the box offers what fits the word at the cursor: over an
      empty box every filter with a line on it; the filters whose name the
      word starts (from two letters); after `author:` the authors, most
      commits first; after `path:` the files and folders of HEAD, a folder
      at a time (a picked folder offers what is in it), else wherever the
      text is; after `after:`/`before:` how to write a date and today, a
      week, a month and a year ago. The authors are counted, and HEAD's
      files read in the background, when first asked for, once per load.
    - Tab takes the chosen row or the first; Up/Down choose; Enter takes
      the chosen one, else goes to the next match as before; a click takes
      one. Esc puts the list away until the text changes, and over an empty
      box leaves the search as before.
    - The box says "Search, or author:, after:, before:, path:".

    Measured on Windows, on a repository of 252,610 commits
    (`search_real_repo`), best of 3:

    | Query | Matches | Time |
    |---|---|---|
    | `after:2020` | 128,790 | 1.3 ms |
    | `after:2020 before:2021` | 14,704 | 1.1 ms |
    | `author:` + the most frequent author's first name | 14,872 | 108 ms |
    | `author:zzzzzz` (every email read) | 0 | 116 ms |
    | `fix author:…` | 2,112 | 112 ms |
    | `path:` one file | 517 | 331 ms |
    | `path:` one file `author:…` | 26 | 331 ms |
    | Authors to offer (169) | | 4.9 ms |
    | HEAD's files to offer (28,018) | | 15 ms |

    - Tests: the splitting, dates and time zones, the filters on a
      repository, the offers, the tree's files, and a window test that
      types, picks with Tab, the arrows, Enter and the mouse, and closes the
      list with Esc; the editing, with ranges past the text.
    - Found by hand: the app closed while picking a path. A field finds the
      character under the mouse from the text as last drawn, and after a
      change that is longer than the text until the next frame: the cursor
      went past the end, and the next edit panicked. The field now keeps
      such a place inside the text, and `edit.rs` fits every range and
      place to the text, writing one that did not fit to the error log
      instead of closing the app. Picking a suggestion also checks that the
      list was made for the text in the box, and there is no list while no
      history is loaded.
    - Binary on Windows 9,726,976 → 9,792,000 bytes (+65,024); tests 300.
      Tried by hand on Windows on the same repository.

44. ✅ **Search the changes: `code:`** (from "More search" in LATER.md).
    `code:needle`, or `code:"a = 1"`, among the words: commits whose
    changes add or remove the text, as `git log -S` finds them, ignoring
    case like the rest of the search.
    - `git log -S` reads one commit at a time on one core: on the
      repository below it took 0.9 s to its first match, 17 s to its tenth
      and 5 min 7 s for HEAD's 78,761 commits. `pickaxe.rs` does the same
      with `gix` on all cores: a file pair counts when the text is in it a
      different number of times before and after. Merges are left out and
      binary files looked in, as git does; files are compared without
      renames first, and again with them only when a file that has the
      text came and another went, so a move does not count.
    - It runs last, on the commits that the words and the other filters
      let through, so `code:x author:dana` or `code:x path:src/` look at
      far fewer. Several `code:` are either one.
    - Threads take 64 commits at a time, newest first. Every 100 ms the
      matches so far go to the history, which shows them; the bar says
      "Looking in the changes… 34%, 12 found". Typing on stops it.
    - Offered under the box with the other filters, with a line on what it
      takes.
    - `-G` (a regular expression) is not done: it needs a regex crate.

    Measured on Windows, Katimavik's HEAD (78,761 commits), `ShardManager`
    (`pickaxe_real_repo`):

    | | First match | All | Found |
    |---|---|---|---|
    | `git log -i -S` | 0.9 s (case-sensitive) | 5 min 7 s | 103 |
    | `code:` | 0.17–0.23 s | 15.6 s | 103, the same |

    - Tests: counting, and the same commits as `git log -i -S` in a history
      with an edit that keeps the count, a move, a merge, a binary file and
      a deletion; with words and other filters; a window test.
    - Binary on Windows 9,792,000 → 9,807,872 bytes (+15,872); tests 303.
      Tried by hand on Windows on the same repository.

45. ✅ **Match case, and dim the rest** (from "More search" in LATER.md).
    Two more boxes in the history's search bar, beside "Full messages";
    like it, they are not kept in the settings.
    - **Match case** (off at first): words, `author:` and `code:` are found
      only as typed (`code:` then as `git log -S` without `-i`). Not by
      letters then, which is in any case; a hash still in either.
    - **Only matches** (on at first). Off: the whole history stays, with
      its lines, and the commits that do not match are drawn at 40 %
      opacity. Enter and Shift+Enter go from match to match, also from a
      commit that does not match (to the next one below or above it);
      "3 of 12" counts among the matches. Turned on again, a selected
      commit that does not match gives way to the first that does.
    - Turning "Only matches" on or off does not search again: the matches
      are kept, only drawn another way.
    - Tests: case in words, hashes, marks, authors and `code:` (against
      `git log -S`); a window test of both boxes, Enter around the top and
      from a commit that does not match.
    - Binary on Windows 9,807,872 → 9,811,968 bytes (+4,096); tests 304.
      Nothing is slower: the same search, drawn differently.
      Tried by hand on Windows.

46. ✅ **Annotated tags, and the length of the summary** (from "Branches,
    tags and commits" in LATER.md).
    - **Annotated tags**: "New tag here…" has a second field, "Message
      (optional)". With a message the tag is annotated (`git tag -a -m
      <message> -- <name> <commit>`), without one lightweight as before.
      Tab and Shift+Tab go between the name and the message, keeping what
      is typed (a key context `TwoFields`); the message starts empty each
      time.
    - **Length of the summary**: beside the Commit button, where the
      shortcut is shown, `worktree::summary_hint` says "Summary: N
      characters; 50 reads best" past 50 characters, and in the warning
      colour "…; keep it to 72" past 72, counting characters, not bytes;
      also a warning when the second line is not empty, as git would join
      it to the summary. In place of the shortcut, so the box does not
      move while typing.
    - Tests: the git arguments, a lightweight and an annotated tag made in
      a repository, the hint's rules; in the window, an annotated tag
      through the dialog with Tab both ways, and the hint showing and
      going as a summary is typed.
    - Binary on Windows 9,811,968 → 9,815,552 bytes (+3,584); tests 305.
      Tried by hand on Windows.

47. ✅ **Skip** (the last item of "Branches, tags and commits" in
    LATER.md). When a cherry-pick, revert, rebase or `git am` stops on
    conflicts, the box above the files has "Skip…" between Continue and
    Abort; a merge has none (it has one commit to apply).
    - It asks first ("Skip the commit being cherry-picked?"): the commit
      is left out, with the resolutions made for it. Then
      `git cherry-pick|revert|rebase|am --skip` (the rebase with
      `core.editor=true`, as Continue), and git goes on with the next
      commit; if that one stops too, the box shows it again.
    - `conflicts::skip` and `OpKind::skip_args`; Popup::Skip in
      `changes/resolve.rs`, closed when the operation is no longer the same.
    - Tests: a cherry-pick of two commits whose first is skipped and second
      applies, a rebase of one skipped commit, no skip for a merge; in the
      window, the question (Esc keeps the cherry-pick, Enter skips) and no
      Skip button during a merge.
    - Binary on Windows 9,815,552 → 9,822,208 bytes (+6,656); tests 307.
      Tried by hand on Windows.

48. ✅ **Match case and whole words in the find bar, and a branch from a
    stash** (from "More search" and "Stashes" in LATER.md).
    - **The find bar** of a diff or blame has "Match case" and "Whole
      words" beside the count, off at first and for each mode's bar on its
      own. A click looks again from the same place and leaves the keyboard
      in the field. Whole words: where what is typed starts or ends with a
      letter, digit or _, the text next to the match has none on that side
      (`one(` matches in `one(x)`; `one` not in `one_two`). `find::Options`
      in `Found::new`.
    - **New branch from a stash**: "New branch…" beside Apply and Pop, and
      in the right-click menu, asks for a name (checked as typed, as for a
      new branch in the history) and runs `git stash branch <name>
      stash@{n}`: a branch at the commit the stash was made on, checked
      out, with the stash's changes put back and the stash dropped if they
      go back cleanly. As Apply, it first checks that `stash@{n}` is still
      the same stash.
    - Timing (6,197-line blame of `src/view.rs` in this repository):
      finding "e" 1.1 ms (21,601 matches), with match case 0.7 ms, with
      whole words 1.1 ms (13 matches).
    - Tests: case and whole words, also with non-ASCII and signs at the
      ends; a branch from a stash in a repository (a stale index and a
      taken name refused, the stash kept); in the window, both boxes in a
      stash's find bar, and a branch through the button and the menu (a
      bad name waits, Esc closes).
    - Binary on Windows 9,822,208 → 9,830,912 bytes (+8,704); tests 310.
      Tried by hand on Windows.

49. ✅ **Blame of the working copy** (from "Better diffs" in LATER.md).
    In Changes, the line above the diff has the Diff | Blame switch of the
    history, and "Blame" is in the right-click menu of a file there.
    - `git blame --porcelain -- <path>` without a commit: the lines not
      committed yet, staged or not, have the commit 0000000; git takes a
      file staged as new or renamed from the index. A file git does not
      know yet fails there, so `file_history::blame_untracked` reads it,
      every line not committed. No blame for a deleted file or a
      repository of its own.
    - Lines not committed yet are tinted and say "Not committed yet";
      a click on another line's commit shows it in the history, with the
      file open (under its name before a staged rename).
    - Read again with the diff, as the file changes; kept when it is the
      same, so the find bar stays where it was. The find bar looks in it
      while it is shown; no lines are picked in it.
    - Timing: blame of `src/view.rs` (6,296 lines, changed in the working
      copy) 150 ms, the same as of a commit (148 ms).
    - Tests: changed and new lines, staged or not, a staged rename and an
      untracked file in a repository; in the window, the switch, the find
      bar, an untracked file, Blame from the menu, and a click going to
      the commit.
    - Binary on Windows 9,830,912 → 9,845,760 bytes (+14,848); tests 312.
      Tried by hand on Windows.

50. ✅ **A regular expression in the changes** (the last of "More search"
    in LATER.md). `regex:<pattern>` among the words: commits that add or
    remove a line the regular expression matches, as `git log -G`.
    - `pickaxe.rs` does it beside `code:`, on all cores, newest first and
      shown as found: a file pair counts when a line its diff (histogram)
      adds or removes matches. A file that matches nowhere, before or
      after, needs no diff, which is most of them. Merges, renames and
      files over 20 MB as for `code:`; binary files are not looked in, as
      git does not.
    - The pattern is the `regex` crate's: in any case unless "Match case",
      `^` and `$` at each line's ends. One that is not a regular
      expression yet is left out, as a date being typed is, and the list
      under the box says what is wrong ("Not a regular expression yet:
      unclosed group"). Several `code:` and `regex:` are either one.
    - `regex` was in the binary already through GPUI, with all its default
      features, so it costs only our use of it.
    - Measured on Windows, Katimavik's HEAD (78,808 commits),
      `pickaxe_real_repo` with `DOGIT_TEST_REGEX=1`:

      | | First match | All | Commits |
      |---|---|---|---|
      | `git log -i -E -G 'ShardMan.ger'` | | 7 min 20 s | 178 |
      | `regex:ShardMan.ger` | 0.21 s | 25.1 s | 178, the same |
      | `code:ShardManager`, the same run | 0.23 s | 23.6 s | 103 |

    - Tests: the same commits as `git log -E -G` for five patterns, in
      either case, in the history of step 44's test (a changed line with
      the same count is found, a binary file and a move are not); parsing,
      the suggestion and its error, the search with other filters; in the
      window, a `regex:` search.
    - Binary on Windows 9,845,760 → 9,853,952 bytes (+8,192); tests 312.
      Tried by hand on Windows.

51. ✅ **Small things: a stash's staged part, push a branch or tag, a
    folder's history, and branches behind their upstream** (from the "Left
    for later" lists of steps 18, 20 and 38, and a request).
    - **Restore what was staged**: a stash whose index differs from the
      commit it was made on shows a checkbox under Apply and Pop, on at
      first. On, they run with `--index` and what was staged comes back
      staged; off, everything comes back unstaged, as plain `git stash
      apply` does. Kept while DoGit runs. The right-click menu uses it too
      (`--index` does nothing to a stash with nothing staged).
    - **Push…** in the branch window's right-click menu, for a local branch,
      checked out or not, and for a tag. A branch goes to the branch it
      follows, under that name; one that follows nothing goes to `origin`
      (or the first remote) under its own name and follows it from then on
      (`--set-upstream`); a tag goes to `origin`. A question says where,
      and that git refuses what is not a fast-forward or a tag that is there
      at another commit; Esc cancels while it waits for the remote.
    - **Folder history**: "Show folder history" in the right-click menu of
      a folder, in a commit's files (from that commit) and in Changes (from
      HEAD; not for a folder of new files only): `git log --no-merges --
      <folder>/`, no rename following. Selecting a commit opens the first
      file of the folder that it changed. The bar says "History of
      <folder>/".
    - **Behind and ahead in the branch window**: each local branch that is
      not even with the branch it follows shows ↓N ↑M after its name (in
      the modified colour; the tooltip says it in words, "as last fetched").
      Read when the window opens and after each change made from it, with
      one `git for-each-ref --format=%(upstream:track)` in the background
      (`branch_ops::tracking`; 0.15 s on Katimavik, 11 branches).
    - **Fast-forward to upstream** in the menu of a branch that is behind and
      has nothing of its own, other than the checked-out one (Pull is for
      that): `git fetch . <upstream>:<branch>`, which moves the branch
      without checking it out, offline, and refuses anything but a
      fast-forward and a branch checked out in another worktree.
    - Measured on Windows, Katimavik's HEAD (78,808 commits): a folder log
      with its file names takes 0.16–0.26 s for small folders and 2.6 s for
      the busiest top folder (15,196 commits); the list shows "Reading…"
      meanwhile.
    - Tests: `--index` and `has_staged` in a real repository; pushing a
      branch that follows nothing, one that follows a branch of another
      name (refused, then pushed), a tag, and no remote; the folder log
      against a sibling folder with the same prefix; in the window, the
      checkbox, Push… of a branch and a tag, and a folder's history from a
      commit and from Changes; the counts parsed and read, a fast-forward
      and its refusals (commits of its own, checked out), and in the window
      a branch 2 behind that is fast-forwarded.
    - Binary on Windows 9,853,952 → 9,885,696 bytes (+31,744; the counts and
      fast-forward +13,312 of it); tests 320.
      Tried by hand on Windows.

52. ✅ **Small things** (a list of requests).
    - **Edit the message before Continue**: when a merge, cherry-pick,
      revert or rebase stops, git's prepared message (`MERGE_MSG`, or
      `rebase-merge/message`, without its comment lines; `core.commentChar`
      is read) is put in the commit box, unless something else is written
      there. Continue writes the box's text back to those files first, so
      the commit has it; the box is cleared when the operation ends. `git am`
      keeps its patch's message.
    - **Keys for the blame and the conflicts**: with the blame shown, Tab goes
      from the history to the files, then to the blame's lines, and back;
      Up, Down, Page Up/Down, Home and End move a picked line, and Enter goes
      to its commit (in Changes, to that commit in the history). A click on a
      line picks it too. In Changes, Enter on a conflicted file opens its
      Resolve menu.
    - **The matching badge**: a search word that matches a branch or tag
      name is marked in its badge, the remote's prefix and the name apart
      (`Badge::split_marks`); when it is among the folded ones, the `+N` chip
      is bold on the modified colour.
    - **Show log** (was Open log folder) in the settings menu: a window with
      the last 500 entries of `dogit.log` and `dogit.old.log`, newest first,
      read in the background (`errlog::read`), with Copy and Open log folder.
    - **Highlighting**: `highlight = false` in `[general]`, or Code colours
      Off in the settings menu, draws code in the text colour. Block comments
      nest in Rust, Swift, Kotlin, Dart and Haskell (`State::Comment(depth)`).
      New: Dart, Zig (`\\` line strings), Elixir, Haskell (`{- -}`).
    - **Find bar with tabs and wide characters**: the sideways scroll to a
      match measures the line as GPUI lays it out (`layout_line`,
      `x_for_index`) the next time the bar is drawn, instead of counting
      letters of one width; the tabs are spaces by then (`diff.rs`).
    - Also: the settings choices had the same element ids in every row (Off
      and On twice); the row is in them now.
    - Tests: continuing a merge, cherry-pick and rebase with a changed
      message; in the window, a merge resolved with the keyboard and
      continued with an edited message, the blame's keys in the history and
      in Changes, the log window, Code colours off and on; badge marks split;
      the log read back; nested comments, and the four languages; the find
      test's line now has a tab and 40 wide characters and checks that the
      match is in view.
    - Binary on Windows 9,885,696 → 9,955,840 bytes (+70,144); tests 327.
      Tried by hand on Windows.

53. ✅ **Whitespace** (a request).
    - **Show whitespace** in the settings menu (`show_whitespace` in
      `[general]`): spaces are drawn as `·` and tabs as `→`, dimmed, in
      diffs and blame. The lines keep their tabs now (`diff.rs` turned them
      into four spaces); `whitespace.rs` makes the line as drawn, a tab four
      columns, with where each byte went, so the colours, changed words and
      find marks, all found in the line itself, land on it. The find bar
      measures the drawn line. A blame's width counts a tab as four.
    - **Ignore whitespace**: the `-w` switch in the line above a diff (not
      over a blame), the action `ignore_whitespace` (⌥⌘W / Ctrl+Alt+W; also
      in the View menu) and `ignore_whitespace` in `[general]`. Lines are
      compared without their whitespace (line endings included), as `git
      diff -w`; unchanged lines show as in the old file. A file whose changes
      are all whitespace says so instead of a diff. The history, Changes and
      Stashes read their diff again when it changes.
    - In Changes, the lines picked from such a diff are staged, unstaged or
      discarded as before (`partial.rs` builds the file from the line
      numbers); the whitespace of the rest stays as it is. Picking every
      change is no longer the whole file then (`FileDiff::hides_space`), so
      the hidden changes are not staged with it. The check that the file did
      not change meanwhile diffs it the same way.
    - The `[keys]` names in a new config file are padded to the longest
      name, `ignore_whitespace`, now.
    - Tests: the drawn line and where bytes go, tabs and marks; a diff with
      whitespace ignored, what it hides, line endings, a file with only
      whitespace changed; lines staged and unstaged from such a diff; in the
      window, the switch and its key in the history, and Show whitespace.
    - Binary on Windows 9,955,840 → 9,973,760 bytes (+17,920); tests 333.
      Tried by hand on Windows.

54. ✅ **Merge and rebase branches** (a request).
    - The branch window's right-click menu of a branch or tag, other than
      the one checked out: **Merge into the current branch…** and **Rebase
      the current branch onto it…**. First the commits on each side are
      counted (`git rev-list --left-right --count HEAD...<name>`), then a
      question says what happens: "Merge the 2 commits of topic into main?
      A merge commit joins the two; …", or for a rebase how many commits
      are made again on top. With nothing to bring in, it says so instead.
      A rebase of a branch that follows a remote one warns that pushing it
      then has to replace what was pushed.
    - A merge that could only move up (a fast-forward) offers "Move up to
      it" or "Make a merge commit" (`--no-ff`); Up and Down pick.
    - Git runs as `git merge --no-edit <name>` or `git rebase <name>`, with
      the name as git knows it, so the commit says "Merge branch 'topic'"
      or "Merge remote-tracking branch 'origin/main'". The window stays open
      after it with what was done, and the history goes to the new HEAD.
      When it stops on conflicts (`joining.rs` sees the merge or rebase in
      progress), the window closes and Changes opens with them, to resolve
      and Continue (step 44's conflict box); git's other refusals, such as
      uncommitted changes in the way, show in the window.
    - The history's commit menu has the same two for a commit: **Merge into
      the current branch…** and **Rebase the current branch onto here…**,
      after a question, as a cherry-pick does: when it stops, git's message
      shows and Changes has the conflicts.
    - Tests: counts, questions and warnings; a merge with and without a
      merge commit; a rebase; a merge and a rebase that stop; a refusal; in
      the window, a merge and a rebase that stops from the branch window, a
      merge commit where it could move up, and a rebase and a merge that
      stops from the commit menu.
    - Binary on Windows 9,973,760 → 9,992,704 bytes (+18,944); tests 340.
      Tried by hand on Windows.

55. ✅ **Folder and file icons in the file trees** (a request).
    - Every file tree (Changes, a commit's files, a stash's files) draws a
      folder icon before a folder's name and a file icon before a file's,
      after the ▸/▾ or the change's letter, in the weak colour: the same
      icon for every kind of file. `parts::tree_label` takes the icon;
      the file icon (`assets/icons/file.svg`) is Phosphor's "file" redrawn
      in the M, L, Q and Z that `icons::outline` reads, as the others are.
    - Binary on Windows 9,992,704 → 9,993,728 bytes (+1,024); tests 340.
      Tried by hand on Windows.

56. ✅ **The whole file in diffs** (a request).
    - A whole-file switch beside `-w` over every diff (history,
      Changes, stashes), and the action `whole_file` (⌥⌘U / Ctrl+Alt+U,
      also in the View menu): the diff shows every line of the file, in
      one hunk, the changes among them, instead of three lines around each
      change. Kept in the config as `whole_file`, as `ignore_whitespace` is;
      the diffs shown are read again when it changes.
    - `diff::Options { ignore_space, whole }` replaces the lone
      `ignore_space` flag of `file_diff`, `diff_file`, `entry_diff` and
      `FileDiff`; with `whole`, the context is as long as the file. Line
      staging works on it as on any diff.
    - Both switches are icons now, in the weak colour until on: `-w` a
      pilcrow (¶, `assets/icons/space.svg`), the whole file a line with
      arrows up and down away from it (`whole.svg`), drawn for DoGit in
      the M, L, Q and Z that `icons::outline` reads.
    - Tests: the whole file as one hunk (and one that grows at its end); in
      the window, the switch, the setting written and the key.
    - Binary on Windows 9,993,728 → 9,997,824 bytes (+4,096); tests 342.
      Tried by hand on Windows.

57. ✅ **Interactive rebase** (a request).
    - The history's commit menu has **Interactive rebase from here…** for a
      commit other than HEAD. A window lists the commits after it, oldest
      first (`git log --reverse <commit>..HEAD`); a commit that is not on the
      current branch, or merge commits after it, are refused with a reason
      (merges would be flattened).
    - Each commit is picked, squashed or fixed up into the commit above it,
      or dropped: P, S, F and D, or the buttons. Alt+↑ and Alt+↓ (or the
      buttons) move it. The selected commit's message is in a field below
      the list; changing it gives the commit a new message ("reword" in the
      list), and its own text again takes that back. Escape in the field
      goes back to the list; Enter in the list runs it. The line under the
      list says what will happen ("3 commits made again on 1a2b3c4d: 1
      joined to the one above, 1 dropped"), or why it cannot (the first
      commit kept cannot be a squash or fixup).
    - `rebasing.rs` writes git's todo list and the new messages into
      `.git/dogit-rebase/`, and runs `git -c sequence.editor=… -c
      core.editor=true rebase -i --no-autosquash <commit>`. The sequence
      editor is a shell function of the shell's own `read` and `printf`
      that copies our list over git's (git runs editors through its `sh`,
      Git for Windows' too), so nothing else has to be installed. A new
      message is an `exec git commit --amend --allow-empty -F <file>` after
      the commit's line, so hooks still run; a squash keeps git's joined
      message. The folder is removed when it ends, and kept while a stop
      waits.
    - When it stops on conflicts (or a hook refuses a message), the window
      closes and Changes opens with the rebase in progress, to resolve and
      Continue or Skip (step 44's box). Git's other refusals, such as
      uncommitted changes, show in the window.
    - Tests: reading (refusals: the last commit, another branch, merges);
      the summary and the problem; a run that moves, squashes, fixes up and
      rewords (with quotes in the message); a drop; a stop; a refusal; in
      the window, the keys, the message field and the result, and a stop
      that opens Changes.
    - Binary on Windows 9,997,824 → 10,076,672 bytes (+78,848); tests 348.
      Tried by hand on Windows.
58. ✅ **Compare** (a request).
    - Two commits: the history's commit menu has **Compare with the current
      commit**, and **Choose for comparing**, after which another commit's
      menu has **Compare with the chosen commit**. Everything that differs
      between their trees is shown; two commits on one line are put older
      first, so the changes read forwards, and the newer one is selected.
    - A branch: the branch window's menu has **Compare with the current
      branch** for any other branch or tag. It shows what that branch has
      that the current one has not: its tip against where the two parted,
      as `git diff main...topic`; the line under the title counts the
      commits on each side ("3 commits on topic that main has not, against
      1a2b3c4d where they parted. 2 commits on main since are left out.").
      **Swap** turns it round (and two commits that parted).
    - The comparison takes the place of the commit's details: the title,
      From and To (click to select one) and that line, then the files and
      their diffs as for a commit, with the ¶ and whole-file switches, the
      file menu and find. Esc, Close or selecting another commit goes back.
    - `compare.rs` is UI-free: gix's merge base and a walk with the other
      side hidden for the counts, `diff::tree_changes` for the files.
    - Tests: a branch and the other way round, a branch with nothing of its
      own, two commits asked newer first, two that parted; in the window,
      the commit menu's three entries, Esc, the branch window's entry, Swap
      and Close.
    - Binary on Windows 10,076,672 → 10,128,896 bytes (+52,224); tests 352.
      Tried by hand on Windows.
59. ✅ **Clone and init** (a request).
    - The repository window has **Clone…** and **New…** beside Add…. Each
      shows a form in place of the list; Back or Esc goes back to it.
    - Clone: the URL (https, ssh, or a folder), and the folder it goes into.
      The folder starts beside the repository open (or in the home folder)
      and follows the URL's name ("dogit" for `…/dogit.git` or
      `git@host:a/dogit`) until it is changed by hand; Choose… picks the
      folder with the system's dialog, and Tab goes between the two fields.
      It has to be new or empty, which is said as it is typed. `git clone
      --progress` runs with git's progress line and percent under the
      fields; Stop (or Esc) kills git, and a folder the clone made is taken
      away again when it fails or is stopped. Closing the window stops it
      too; a click outside does not close it while it runs. Then the new
      repository opens and goes into Recent.
    - New: the folder, with the cursor after the folder beside the one
      open, so only the name is typed. Its folders are made, `git init`
      runs (the user's `init.defaultBranch` applies), and it opens; a folder
      that is a repository already is opened as it is.
    - `cloning.rs` is UI-free and uses `remote::run_streaming`, as fetch
      does, so credential helpers apply and nothing waits for a terminal.
    - Tests: names from URLs, the checks, a clone from a folder with its
      progress, a failed clone that leaves nothing, init and a second init;
      in the window, a clone refused for a folder that is not empty and
      then made, and a new repository after Esc went back to the list.
    - Binary on Windows 10,128,896 → 10,171,904 bytes (+43,008); tests 358.
      Tried by hand on Windows.
60. ✅ **Side-by-side diff** (a request).
    - A third switch beside ¶ and the whole file, two columns (`sides.svg`),
      or ⌥⌘B / Ctrl+Alt+B and the View menu, draws every diff (a commit's,
      a stash's, Changes') with the old file on the left and the new one on
      the right. Kept in the config as `side_by_side`; a look, like
      `show_whitespace`, so nothing is read again.
    - `diff::pairs` puts the lines removed in a change beside the lines
      added in its place, in order, and leaves a side blank (drawn grey)
      where the other has more; unchanged lines and hunk headers are on
      both sides (a header goes across). `FileDiff` keeps the rows once
      made (a `OnceLock`).
    - Each side has its own line numbers and sign, and is as wide as the
      longest line in the code font (or half the view); both scroll
      together, sideways too.
    - In Changes, each half is the line it shows, so lines are picked with
      the mouse and keys on either side and staged as before; the keys and
      find scroll to the row a line is in (`row_for`), and find scrolls
      sideways to a match on the right side.
    - Tests: the rows of a change with more added than removed and the row
      of a line; in the window, removed and added lines on one row, picking
      on the right side, and the key back to one column.
    - Binary on Windows 10,171,904 → 10,186,240 bytes (+14,336); tests 360.
      Tried by hand on Windows.
61. ✅ **Undo history: where HEAD has been** (from the list of what a Git
    GUI usually has; the safety net for resets, rebases and amends).
    - `reflog.rs` reads HEAD's reflog with gix, newest first, at most 500
      entries: what moved HEAD ("commit", "reset", "rebase (finish)",
      "checkout"), the rest of git's message, and the summary of the
      commit it went to (or that git has dropped it).
    - Going back is `git reset --keep`: the checked-out branch (or HEAD)
      moves to that commit and uncommitted changes stay; git refuses where
      one would be lost. A commit no branch has can be kept with a new
      branch there (`git branch`), not checked out.
    - The window (`reflog_view.rs`): a list with what, the commit, its
      summary, "HEAD is here" or "on no branch", and when. Enter shows the
      commit in the history when it is there; R asks before going back
      (what moves, and to where), B asks for the branch's name, with the
      name checked as it is typed. Esc steps back from a question, then
      closes. Changes is held while it resets, as for a rebase.
    - Opened from a toolbar button (the revert arrow), ⇧⌘H / Ctrl+Shift+H
      (`undo_history`) and the Repository menu. The narrowest window is 60
      pixels wider (820 before the window buttons) so the toolbar still
      fits at zoom 1.5 with a long branch name.
    - Tests: git's messages split; the reflog after a reset read, going
      back with a staged change kept, refused when a change would be
      lost, a branch at a lost commit; in the window, keeping a lost
      commit on a branch, going back to it (Esc leaving the question),
      and showing a commit.
    - Binary on Windows 10,186,240 → 10,258,944 bytes (+72,704); tests 363.
      Tried by hand on Windows.
62. ✅ **Add to .gitignore** (from the same list).
    - In Changes, the menu of a file that is not tracked has "Ignore" (its
      path from the root, `/logs/out.log`) and, when it has an extension,
      "Ignore all *.log files" (`*.log`, anywhere); a folder of such files
      has "Ignore folder" (`/logs/`). Each row says the line it adds.
      Tracked files are not offered it: a `.gitignore` line does not stop
      git following them.
    - `ignore.rs` escapes what a pattern would read as a wildcard (`*`,
      `?`, `[`, `\`) and spaces at the end, and adds the line to the
      `.gitignore` at the root of the working tree: made if there is none,
      in the line endings it has, not twice. It is a plain file write, not
      a git command; Changes reads the status again after it and says what
      was added.
    - Tests: the patterns; that `git check-ignore` reads them as meant
      (brackets, a folder, an extension in a subfolder); line endings and
      a last line without one kept; in the window, a folder and an
      extension ignored from the menu, and a staged file not offered it.
    - Binary on Windows 10,258,944 → 10,264,576 bytes (+5,632); tests 367.
      Tried by hand on Windows.
63. ✅ **Managing remotes** (from the same list).
    - `remotes.rs` reads the remotes with gix (name, fetch URL, and the
      push URL when it is another one) and changes them with `git remote
      add`, `rename` (branches following it follow the new name), `remove`
      and `set-url`. A name is checked before git sees it (no spaces, none
      of `~ ^ : ? * [ \`, `..`, not starting with `-` `.` `/`, not taken),
      and a URL (not empty, no spaces, not starting with `-`, so neither
      can be read as an option).
    - The window (`remotes_view.rs`): the list with each URL; A adds (name,
      Tab, URL), E changes the URL (the old one in the field, selected), R
      renames, Delete removes after a question that says nothing changes
      on the server. What is wrong with what is typed is said as it is
      typed, and the button waits for it. A remote added is fetched at
      once, so its branches are there; the history is read again when the
      window closes after a change.
    - Opened from "Remotes…" beside "New branch…" in the branch window (the
      toolbar is full), ⇧⌘R / Ctrl+Shift+R (`remotes`) and the Repository
      menu.
    - Tests: names and URLs checked; adding, a branch following a renamed
      remote, a push URL of its own, removing; in the window, adding and
      fetching, a taken name refused, a new URL, renaming and removing.
    - Binary on Windows 10,264,576 → 10,347,008 bytes (+82,432; most of it
      gix's reading of remotes and their URLs, used for the first time);
      tests 370.
      Tried by hand on Windows.
64. ✅ **Ways to fetch, and the default one** (a request).
    - Fetch ran `git fetch --all --prune` only. Now an arrow beside it opens
      a menu: Fetch (`git fetch`: the current branch's remote, or origin),
      Fetch all remotes (`--all`), Fetch all and prune (`--all --prune`,
      the default, as before), Fetch all, prune and tags (`--all --prune
      --tags`), and "Fetch <remote>" (`--prune <remote>`) for each remote
      when there are several. Each row shows its command. `--prune-tags`
      is left out: it deletes tags made here and not pushed.
    - A row runs once and leaves the default alone; the pin of a way
      (`pin.svg`, in the accent colour on the default and faint on the
      others), or Ctrl+Enter on its row, makes it what Fetch runs (and the
      Fetch key, the tray's Fetch and the fetch of a remote just added). A
      single remote cannot be the default. Kept as `fetch` in the config;
      Fetch's tooltip says the command it runs.
    - The remotes for the menu are read with gix as it opens (in-process,
      quick).
    - The narrowest window is 20 pixels wider again (840 before the window
      buttons), for the arrow at zoom 1.5. Later 860: the arrows are 3
      pixels wider each in Linux's font, where the branch's button was cut
      to 13.5 pixels at that zoom (17.5 on macOS) and CI failed.
    - Tests: the commands, args and config names; remotes offered only when
      there are several; in the window, a remote fetched once with the
      default kept, a default made with the button and with Ctrl+Enter,
      and Fetch running it.
    - Binary on Windows 10,347,008 → 10,371,584 bytes (+24,576); tests 373.
      Tried by hand on Windows.
65. ✅ **Patches: save, apply and copy** (from the list after step 64).
    - A commit's menu: "Copy as patch" (`git format-patch -1 --stdout`),
      "Save as patch…" (the system's save dialog, named as git names it,
      `0001-<subject>.patch`) and "Save as patches up to the current
      commit…" (a folder; `format-patch <commit>^..HEAD`, or `--root`; a
      commit not in HEAD's history is refused). Not on a merge, which has
      no patch; the range not on the current commit, where it is the same
      as one. What was done shows in the toolbar's status, as for the
      menu's other commands.
    - Repository → Apply Patch… (Cmd+Shift+I, `apply_patch`): a file from
      `format-patch` (a mail with a commit id and a subject) goes through
      `git am --3way` and becomes commits; anything else through `git
      apply`, to the working copy, all or nothing. A conflict in `git am`
      leaves it in progress, which Changes already showed (Applying
      patches: Continue, Skip, Abort). The result shows in Changes.
    - "Copy diff as patch" in a file's menu, in Changes (that side's
      changes) and in a commit's files; not for folders, submodules or
      conflicts. With lines picked in Changes, a copy button (a new icon,
      `copy.svg`) and Ctrl+C copy only those: the patch keeps the lines not
      picked as they were (a removed line becomes context, an added one is
      left out) and counts each hunk again. It is made from the text the
      diff was made from, so line endings and a missing last line break
      stay; a file changed since it was shown is refused.
    - Tests: names as git gives them; picked lines and whole files make
      patches that `git apply` takes (a missing last line break, a new
      file); commits saved one, by range and from the root, and applied
      again as a commit or as a plain diff. In the window: copy, save
      (cancelled and not), save the range, apply with Cmd+Shift+I; a file's
      diff and picked lines copied, with the button and with Ctrl+C, then
      staged with `git apply --cached`.
    - Binary on Windows 10,371,584 → 10,407,424 bytes (+35,840); tests 379.
      Tried by hand on Windows.
66. ✅ **Worktrees in the repository window** (from the list after step 64).
    - When the open repository has linked worktrees, a Worktrees section
      comes first in the window: each folder with its branch (or detached,
      bare, locked, "folder gone"), the main one marked ◆ and the open one
      ●, and picked when the window opens. They are searched like the rest.
      Enter opens one, as any repository (Recent gets it too).
    - Worktree… (beside New…) opens a form like New…: a branch and a
      folder. The folder follows the branch, beside the repository as
      `<repo>-<branch>` with `/` made `-`, until it is typed or chosen.
      `git worktree add <folder> <branch>` for a branch that is there,
      `-b <branch>` (at HEAD) for a new one; then it opens. Git's error (a
      branch checked out elsewhere) shows in the form.
    - Del, or the row's ×, asks in the footer; Del again removes it (`git
      worktree remove`, which refuses while it has uncommitted changes;
      `git worktree prune` when its folder is gone), Esc keeps it. Not the
      main folder, a locked one or the one open.
    - Read with `git worktree list --porcelain`, not gix: it also says which
      are locked or prunable. Read with the list's other facts as the window
      opens, and again after a removal. Git resolves links (and Windows'
      short names) in its paths; the worktree at the open repository keeps
      the path it was opened with. Before that, one opened through a link
      was not marked as open, and could be removed.
    - Tests: git's list read; the suggested folder and the checks; a new
      and an existing branch added, one checked out twice refused, removal
      refused with changes, a deleted folder pruned, the main one kept. The
      window: the section only with other worktrees, the form and its
      folder, opening each, the refusals, Del with Esc and twice.
    - Binary on Windows 10,407,424 → 10,439,168 bytes (+31,744); tests 383.
      Tried by hand on Windows.
67. ✅ **The external diff tool** (from the list after step 64).
    - The tool is the one `git difftool` picks: `diff.guitool`,
      `diff.tool`, then `merge.guitool` and `merge.tool`. Without one,
      nothing is offered (git would start a terminal tool).
    - "Open in <tool>" in a file's menu, after Blame, and View → Open in
      Diff Tool (Cmd+Shift+D, `diff_tool`) for the file shown. In Changes:
      `git difftool -- <file>` for unstaged changes, `--cached -M` for
      staged ones (a rename with both paths); not for a new file, a
      conflict or a submodule. In the history: `difftool -M <parent>
      <commit> -- <file>` (the empty tree for a first commit), or the two
      sides of a comparison.
    - The tool is named with `--tool=<tool>`: `git difftool` alone reads
      only `diff.tool` and `merge.tool`, and with only `diff.guitool` set
      (as here, VS Code) it ran vimdiff, which quit at once with no
      terminal: nothing seemed to happen. `git mergetool` for conflicts had
      the same fault with `merge.guitool`, and names its tool now too.
    - `--no-prompt`, and waited for in the background, so git takes its
      files of the commits' side away after the tool closes; DoGit goes on
      meanwhile. A failure shows when it closes: in Changes' error line, or
      the history's error bar.
    - The tool is read with the status in Changes, and from the config on a
      right-click in the history. Tests read only the repository's own
      config, so the machine's (here, VS Code) does not change them.
    - Tests: the arguments for each side; the tool's order of keys; a tool
      that writes down its two files, run on an unstaged file and between
      commits. The window: not offered for a new file, opened from the menu
      in Changes, and with Cmd+Shift+D on a commit and on a first commit.
    - Binary on Windows 10,439,168 → 10,451,968 bytes (+12,800); tests 386.
      Tried by hand on Windows.
68. ✅ **What an annotated tag says** (from the list after step 64).
    - Checked first: deleting and pushing one tag on its own were already in
      the branch window's menu (steps 33 and 51), so this step is the
      message.
    - `branch_ops::tag_notes` reads every annotated tag with gix as the
      window opens, in the background: tagger, date (in the tagger's zone)
      and message, by name. A lightweight tag, with none, is left out.
    - In the list an annotated tag says "annotated" before its age. The one
      selected shows a box under the list: its name, tagger · date, and the
      message, which scrolls past about eight lines.
    - Tests: the notes read (a lightweight tag left out, a tag in a folder,
      a message of several lines); the window shows the box for an
      annotated tag only, not for a branch or a lightweight tag.
    - Binary on Windows 10,451,968 → 10,468,352 bytes (+16,384); tests 388.
      Tried by hand on Windows.
69. ✅ **Help with the commit message: the template and co-authors** (a
    request, with steps 70 and 71; LFS and signatures went to LATER.md).
    - `commit.template` (a path from git's config, `~` and a path from the
      working copy's top allowed) is read with the status. An empty commit
      box gets its text, with the cursor at the top; once cleared it is not
      put back until the next commit, as git's editor would. Its comment
      lines go with `--cleanup=strip`, which commits already used, and the
      template with nothing written in it does not enable Commit.
    - Co-author…, right of the amend box, opens a list of the people of
      the newest 3,000 commits on any branch (`git log --all --format=%aN
      %aE`, so the `.mailmap` names), most commits first, without the user's
      own email, read in the background. A search field filters it by name
      or email; ten are shown. Enter or a click adds `Co-authored-by: Name
      <email>` to the trailers at the end of the message (after a blank
      line, or under other trailers such as `Signed-off-by:`), before a
      template's comment lines, and not twice. The cursor goes back to the
      end of the summary.
    - `Field::put_cursor` places the cursor without selecting, for both.
    - Tests: the trailer in each kind of message (plain, with a body, after
      trailers, empty, with comments, already there); the authors counted
      by email without the user; the template read from a relative path,
      and whether it is untouched. The window: the template in the box, not
      committed untouched, typing above its comments, the list searched and
      picked, Esc, the commit's message, the template back after it.
    - Binary on Windows 10,468,352 → 10,505,728 bytes (+37,376); tests 392.
      Tried by hand on Windows.
70. ✅ **Bisect** (a request, with step 69). The folder history asked for
    beside it was already there ("Show folder history", step 51, and the
    search's `path:`), so nothing was done for it.
    - The commit menu ends with Bisect: mark bad, mark good and skip. The
      first mark runs `git bisect start` first; once there is a bad and a
      good commit git checks out the one halfway.
    - The state is read with the repository (gix): `BISECT_START` (what
      was checked out) and `refs/bisect/bad`, `good-*`, `skip-*`. Marked
      commits get a badge ("bisect: bad" red, "good" green, "skip" grey),
      after the current branch's.
    - What is left is worked out from the loaded history when it loads:
      the commits the bad one has and no good one has, less the bad one and
      the skipped, as git counts them; steps are log₂ of that.
    - A bar above the history while it runs: what to mark next, or
      "Testing <commit>  ·  N commits left, about K steps" with Good, Bad
      and Skip for the checked-out commit; then "The first bad commit is
      <commit>" with Show, or that only skipped commits are left. Stop (Done
      when found) runs `git bisect reset`. The marks run like the menu's
      commands: its status and error bar, and the history follows HEAD.
    - Git exits with an error when only skipped commits are left though it
      kept the mark: that is taken as done.
    - Tests: a bisect of eight commits found in three marks, with the
      start remembered and reset back on the branch; only skipped left. The
      window: marks from the menu, the badge, the bar's counts and buttons
      until found, Show, Stop.
    - Binary on Windows 10,505,728 → 10,531,840 bytes (+26,112); tests 395.
      Tried by hand on Windows.
71. ✅ **The git commands log** (a request: "some place to see what is ran
    through git and what was the response").
    - Every git process DoGit starts is recorded: `run_git` (status, reads
      and every write), the remote commands with progress (fetch, pull,
      push, clone) and the one `merge-base --is-ancestor` asked directly.
      Each keeps its arguments, the repository, when it started, how long it
      took, whether it exited 0, and up to 16 KB each of stdout and stderr;
      a fetch's `\r` progress keeps only the last of each line. The newest
      300 stay, in memory only (`gitlog.rs`), for no reading cost: an entry
      is a few hundred bytes but for what git printed.
    - View → Git Commands… (⇧⌘G / Ctrl+Shift+G) and a Git commands row in
      the settings menu open a window over the others: ✓, ✗ or … for one
      still running, `git <args>`, the repository, how long, and how long
      ago. A click shows what git printed (red when it failed). It reads the
      log again twice a second while open, when it changed.
    - Changes only leaves out the reads (status, log, diff, rev-parse,
      `config <key>`, `worktree list`…), which the history and the file
      watcher run all the time; the first word decides, with the arguments
      for config, branch, tag, remote, stash and worktree.
    - Copy (the commands shown with their answers) and Clear.
    - Docked (asked for after): Dock in the window makes it a panel along
      the bottom of the main window, under History, Changes or Stashes, and
      saves `dock_git_commands = true`; Float makes it a window again. Its
      top edge sizes it (90 points to 70% of the window; the height is not
      saved, as the other panels' are not). Docked, it shows as DoGit
      starts, without the keyboard; other windows opening leave it;
      Ctrl+Shift+G gives it the keyboard, or hides it when it has it; Hide
      hides it; Escape gives the keyboard back to the list it came from.
      It has its own key context (`GitCommands`), not `Dialog`, so the main
      window's shortcuts work while it has the keyboard. No docking
      framework: GPUI has none, and one bottom panel needed none.
    - The panel's header is one line: Copy, Clear, Float and Hide are icons
      with tooltips (two sheets, a bin, an arrow out of a box, ×). The bin
      and the arrow are new outlines drawn on Phosphor's 256 grid
      (`trash.svg`, `float.svg`); the window keeps its worded buttons.
    - Tests: commands run through `run_git` are kept with their answer,
      failure and whether they read; long output is cut; which lines read.
      The window: Ctrl+Shift+G, a new command appears while open, Changes
      only, a click for the answer, Escape. Docked: Dock saves it and puts
      the panel under the history, Escape gives the keys back, the edge
      sizes it, settings leave it, Ctrl+Shift+G focuses then hides it, Float
      saves and makes the window, its icons' tooltips; with the setting it
      shows at start.
    - Binary on Windows 10,531,840 → 10,578,432 bytes (+46,592) for the
      window, → 10,595,328 (+16,896) for docking, → 10,596,864 (+1,536) for
      its icons; tests 401.
      Tried by hand on Windows.

72. ✅ **Auto-fetch** (a request: "only git fetch or git fetch --all, no
    pruning, and configurable time").
    - `auto_fetch = "off" | "current" | "all"` (off at first) and
      `auto_fetch_minutes` (1 to 120, 10 at first) in the config; the
      settings menu has Auto-fetch (Off, Current remote, All remotes, each
      with its command in a tooltip) and, while it is on, Auto-fetch every
      (1, 5, 10, 15, 30, 60 and the config's own number, then "min" once:
      with the unit on each the row ran out of the menu).
    - It runs `git -c credential.interactive=never fetch --progress
      --no-prune [--all]`: `--no-prune` wins over `fetch.prune` in the
      user's config, and Git Credential Manager fails instead of opening a
      window nobody asked for (`GIT_TERMINAL_PROMPT=0` was already set).
      With no remote it runs nothing.
    - The toolbar's Remote looks every 30 s; the minutes count from the last
      fetch, auto-fetch or pull ended (or the repository opened), and only
      while none runs; nor while the fetch menu, push choice or force
      question is open. Counted in ticks of the timer, not by the clock, so
      the tests drive it with the test clock.
    - It goes through the same path as Fetch (progress and Cancel in the
      toolbar), but leaves an open question alone and says nothing when it
      works. It compares the remote branches and tags before and after:
      when nothing came, the status and the history are not read again (no
      reload of a 252k-commit history every few minutes for nothing). A
      failure shows once, as any failed fetch does; the same one again is
      not shown until it worked in between. Each run is in the Git commands
      (step 71); `-c key=value` before a command no longer hides whether it
      reads.
    - The Fetch button's tooltip says when auto-fetch is on.
    - Tests: the commands never prune and wait their minutes; config reads,
      refuses and writes both keys; with `fetch.prune` set, a branch deleted
      on the remote stays and the new commit comes, a second run reports
      nothing new, no remote is not a failure. The window: nothing before
      the minutes, then the commit in the history and no word in the
      toolbar, a Fetch starts the minutes again, a failure once and not
      again; the settings menu sets both, saves them, and its choices fit.
    - Binary on Windows 10,596,864 → 10,609,664 bytes (+12,800); tests 406.
      Tried by hand on Windows.
73. ✅ **Keys for what only the mouse could do** (a request: check that every
    necessary place has a shortcut).
    - Shift+F10 or the Menu key (`menu` in `[keys]`) opens the right-click
      menu of the selected commit, its file, a changed file or folder, a
      conflict, a stash or a branch (in the branch window too), under its
      row (`parts::under_row`; at the list's edge when the row is scrolled
      away). Not while the commit message is typed.
    - Ctrl+M (`message`; Control on macOS too, where ⌘M minimises) goes to
      the commit message from any mode, with the cursor where it was; Esc
      goes back to the files.
    - Ctrl+Alt+L / ⌥⌘L (`blame`) switches between the diff and the blame, in
      the history and in Changes.
    - Stashes: Enter opens the menu, Delete asks to drop, Tab goes to the
      files and back; there the keys work as in a commit's files. A click on
      a folder there now takes the cursor too, as in the history.
    - What still has no key is in LATER.md.
    - Tests: the menus of a commit, a file, a change, a stash and a branch
      by key, and the keyboard back after them; the message typed, left and
      gone on with; blame on and off; a stash's files, drop and apply.
    - Later: a long description in the shortcuts window wraps; it pushed
      its keys out of the row. A test checks that of every row.
    - Binary on Windows 10,609,664 → 10,629,120 bytes (+19,456, with the CI
      fixes after step 72); tests 412. Tried by hand on Windows.
74. ✅ **New shortcuts come into the config file** (a request, after step 73:
    a file from an older DoGit had 26 of the 37).
    - As DoGit starts, each action that `[keys]` does not have gets a line
      with its default keys and what it does, after the action that comes
      before it (`with_missing_keys` in `config.rs`). Every other line stays,
      also one that cannot be read, and so do CRLF line ends.
    - A default key that the user gave to another action is left out
      (`shortcuts::free_defaults`; `[]` when none is left). Before, the new
      action could take it, as the first in the table keeps a key.
    - A file without a `[keys]` section stays without. A deleted line comes
      back with the default, which is what applied anyway; `[]` is no key.
    - A config file that is a link stays one when DoGit writes it.
    - Tests: lines taken out come back to where they were, with either line
      ends; the user's lines, a key of theirs and an unreadable one stay;
      nothing the second time or without the section; the file saved once.
    - Binary on Windows 10,629,120 → 10,632,192 bytes (+3,072); tests 414.
      Tried by hand on Windows.
75. ✅ **Select and copy text in diffs and blame** (a request).
    - Dragging over the code selects it, in History, Changes and Stashes, in
      one column, side by side (only the side it began on) and in the
      blame. Two clicks take a word, three a line; Shift+click goes on.
      Ctrl+C copies, Ctrl+A takes all. Signs, line numbers and hunk headers
      are not copied (`selection.rs`, `code_select.rs`).
    - Held above or below the text, a drag scrolls it.
    - A right-click on the code has Copy, or Copy line when nothing is
      selected, and Select all.
    - In Changes a click on a line still picks it to stage; dragging picks
      lines from the line numbers now, not from the code. Ctrl+C is the
      selected text, or else the picked lines as a patch.
    - The blame keeps its tabs, which it made four spaces when it was read.
    - Fixed after: dragging the scrollbar also selected the code under it,
      and kept the text cursor. The scrollbar (`parts::scrollbar`, in every
      list) now blocks the mouse from what is under it, except the wheel,
      and keeps the arrow while it is dragged (tested).
    - Left for later: a drag past the left or right edge does not scroll
      sideways.
    - Binary on Windows 10,632,192 → 10,678,272 bytes (+46,080); tests 421.
      Tried by hand on Windows.
76. ✅ **A key that brings DoGit forward from any app** (a request).
    - Ctrl+Alt+Shift+G, `show_window` in `[keys]`, shows the window from the
      tray, from behind other windows or minimized, as a click on the tray
      icon does. Windows and macOS (LATER.md has Linux).
    - `hotkey.rs` has a thread of its own that asks Windows for the key
      (`RegisterHotKey`) and wakes the window as the tray does; no new
      dependency. The key changes with the config file. When another app has
      it, or it is one that cannot be used, F1 lists that as a problem.
    - macOS: `RegisterEventHotKey` of Carbon, which GPUI links already. It
      does not say when another app has the key. Written on Windows, and
      not yet tried on a Mac.
    - Binary on Windows 10,678,272 → 10,715,648 bytes (+37,376); tests 423.
      Tried by hand on Windows.
77. ✅ **Undo the last commit** (a request).
    - "Undo commit" in the right-click menu of a commit, for the last one
      while no remote branch has it (`RepoData::is_pushed`, as last fetched
      or pushed). `git reset --soft <commit>~1`, without a question: its
      changes stay staged, and its message goes to the commit box unless
      something is written there.
    - Not for the first commit, which has nothing before it, nor a merge,
      whose changes would come back as those of a plain commit; Reset is
      there for that. Nothing is done if HEAD moved since the menu opened.
    - Binary on Windows 10,715,648 → 10,722,816 bytes (+7,168); tests 427.
78. ✅ **A scrollbar with a track and arrows** (a request).
    - The scrollbar of every list has a strip of its own beside the list
      (`WithScrollbar::scrollbar` in `parts.rs`), where it was drawn over the
      rows. A press on the track goes there, and a drag goes on from it; the
      thumb stays where it was taken. The arrows at the ends scroll a
      little, and go on while they are held.
    - It is there as soon as a list is drawn: when the list is measured and
      came out differently, the window is drawn once more. Before, it could
      wait for the next change on the screen.
    - The wheel over the strip scrolls the list too.
    - Binary on Windows 10,722,816 → 10,736,640 bytes (+13,824, with the
      version now 0.2.0); tests 429. Looked at on Windows, not tried on
      macOS or Linux.
79. ✅ **Changes marked on a diff's scrollbar** (a request).
    - Green at the right of the track where lines are added, red at the left
      where they are removed, in one column and side by side
      (`FileDiff::changes`, made once for each way to draw it;
      `parts::paint_changes`). A mark is where a press brings its lines to
      the middle of the view, and at least 4 px high.
    - None for a file that is all new or all gone: all of it would be one
      colour.
    - Binary on Windows 10,736,640 → 10,742,784 bytes (+6,144); tests 430.
      Looked at on Windows, not tried on macOS or Linux.
80. ✅ **Sides that can be resized, and word wrap** (a request).
    - Side by side, each side was as wide as the longest line, so that with
      a long one the new side was outside the view. Now the two share the
      view, half each at first, and the line between them is dragged
      (double-click: halves again). The share is one for all modes and is
      not kept when DoGit quits, like the sizes of the panels.
    - Long lines scroll sideways on both sides together, and the line
      numbers and signs stay: the list scrolls by what is hidden, and each
      row is put back by as much, so that only its code moves.
    - Word wrap (`word_wrap`, ⌥⌘Z / Ctrl+Alt+Z, the fourth switch over a
      diff, View → Word Wrap), in one column and side by side; off at
      first. Not in the blame. Lines wrap before a word if they can, and go
      on below their code; headers of hunks are cut.
    - The list needs rows of one height, so a wrapped line takes several
      (`rows.rs`). Find, the keys, selecting text and the marks on the
      scrollbar ask it where a line is. When the width, the zoom or a
      switch changes the rows, the line at the top of the view stays there.
    - Measured on macOS: wrapping 10 MB of new lines takes 63 to 95 ms, once
      for each width; a frame with one line of 500 KB takes 55 ms wrapped
      (682 ms before its highlighting was made once for all its rows) and
      197 ms not wrapped, as before.
    - Binary on macOS 8,894,944 → 8,911,552 bytes (+16,608); tests 442. Looked at
      in drawn screens on macOS, not tried on Windows or Linux.
81. ✅ **A shorter README, and a changelog** (a request). Documentation only.
    - The features are in [FEATURES.md](FEATURES.md), by part of the app, and
      the settings and shortcuts in [CONFIGURATION.md](CONFIGURATION.md). The
      README names the main ones and links there. What is for people who work
      on DoGit is in [CONTRIBUTING.md](../CONTRIBUTING.md). README: 442 → 127
      lines.
    - [CHANGELOG.md](../CHANGELOG.md) has what changed for users in 0.1.0,
      0.2.0 and 0.2.1.
    - The sizes in the README were old ones. They are now those CI measured
      for 0.2.1: macOS 8,928,368, Windows 10,744,320 and Linux 19,959,288
      bytes.
    - Left: `release.yml` still writes GitHub's own notes; the section of the
      changelog is copied over them by hand.

Check timings on any repo with (`DOGIT_TEST_FILE` adds one file's
history, blame and highlighting):

```powershell
$env:DOGIT_TEST_REPO = "D:\path\to\repo"; cargo test --release load_real_repo -- --ignored --nocapture
```

## Running

```sh
cargo run --release -- /path/to/some/repo
```

```sh
cargo run --release -- --hidden
```

```sh
cargo test
```

`--hidden` starts in the tray or menu bar without a window (start at
sign-in, step 14). A second launch hands its repository to the running
copy (step 13). On macOS, a test `.app` bundle (an `Info.plist` plus the
binary in `Contents/MacOS`) behaves like the real thing for the Dock,
menu bar and reopen.

Windows needs the Visual Studio "Desktop development with C++" workload (or
the standalone Build Tools) for the Rust MSVC toolchain. Linux needs
`libwayland-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libxcb1-dev`
and `libfontconfig-dev` to build (as in CI).
