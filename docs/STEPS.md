# DoGit: build steps and GPUI notes

DoGit is a small, fast desktop Git GUI for Windows, Linux and macOS.
This file tracks what we build, in what order, and how each piece would move
to [GPUI](https://www.gpui.rs/) (the UI framework behind the Zed editor) if
we switch later.

## Current stack

| Layer | Choice | Why |
|---|---|---|
| UI | `eframe` / `egui` 0.38, glow (OpenGL) renderer | Immediate mode, small binary, instant start, easy custom painting |
| Git reads | `gix` (gitoxide) 0.91 | Pure Rust, fast history, refs and status |
| Git writes and status | `git` CLI | Uses the user's own config, credentials, SSH keys and hooks |
| Errors | `anyhow` | Simple error chains shown in the toolbar |

Release builds are size-optimized (`opt-level = "s"`, `lto`, `codegen-units = 1`, `strip`,
`panic = "abort"`) in `Cargo.toml`.

## Architecture rule: keep the UI thin

To make a later switch to GPUI cheap, everything that is not drawing lives in
UI-free modules:

| File | Contains | Depends on UI? |
|---|---|---|
| `src/git.rs` | Opening a repo, reading refs and history into plain structs (`RepoData`, `CommitInfo`, `RefInfo`), time formatting | No |
| `src/graph.rs` | Commit graph lane layout (`Graph`), stored compactly as per-row lines plus pass-through spans; `Graph::row` gives a row's `Segment`s | No |
| `src/diff.rs` | Changed files of a commit (`FileChange`) and line diffs with context (`FileDiff`, `DiffLine`) | No |
| `src/worktree.rs` | Working-copy status (porcelain v2 parser), stage/unstage/commit via the `git` CLI, local-change diffs | No |
| `src/remote.rs` | Fetch/pull/push/publish via the `git` CLI with streamed progress lines and cancellation | No |
| `src/fuzzy.rs` | Fuzzy matcher (best alignment, segment and run bonuses, highlight positions) | No |
| `src/branches.rs` | Branch/tag tree by `/`, flat search, checkout plans and `git switch` | No |
| `src/repos.rs` | Pinned / recent / last repository list in `repos.txt`, settings folder, current branch from `HEAD` | No |
| `src/badges.rs` | Which badges a history row shows: upstream merging, important remotes, order, 3-badge limit, `+N` | No |
| `src/app.rs` | egui panels, list virtualization, painting the graph, badges and diffs, the `Job` background helper | Yes (egui only) |
| `src/file_tree.rs` | Folder-tree rows for the changed-file lists: merged single-folder chains, collapsing, files per folder | No |
| `src/worktree_view.rs` | egui working-copy panel: file lists, commit box, local diff | Yes (egui only) |
| `src/remote_view.rs` | egui toolbar controls for fetch/pull/push: progress bar, Cancel, last result | Yes (egui only) |
| `src/picker.rs` | Shared window pieces: key handling, selection movement, highlighted text, scrolling | Yes (egui only) |
| `src/badge_view.rs` | Painting history badges, marks and the `+N` chip | Yes (egui only) |
| `src/branch_picker.rs` | The branch window (Ctrl+B) | Yes (egui only) |
| `src/repo_picker.rs` | The repository window (Ctrl+O), folder picker | Yes (egui only) |
| `src/main.rs` | Window setup and icon, command-line argument | Yes (eframe only) |
| `build.rs` | Embeds `assets/icon/dogit.ico` in the Windows .exe | No |

New features should follow the same split: put the Git work and any layout
math in a UI-free module with tests, and keep `app.rs` to drawing and input.

## Steps

Status: ✅ done · 🔄 in progress · ⬜ not started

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
   Status refreshes after every action and when the window regains focus.
   After a commit the history reloads and selects the new HEAD.
   Status and all writes use the `git` CLI (`src/worktree.rs`):
   `status --porcelain=v2 -z`, `add -A`, `restore --staged` (or
   `rm --cached` before the first commit), `commit -F -`. Paths go through
   `--pathspec-from-file` with `:(literal)` so long lists and special
   characters are safe. Git runs without a console window on Windows.
   We chose the CLI over `gix` status so results match `git status` exactly
   (config, ignore rules, autocrlf, submodules). Status on a large repo: ~170 ms.
   Still to do: discard changes (with confirmation), amend, stage single
   hunks or lines, a commit-message summary-length hint, and reloading only
   the new commits instead of the whole history after a commit.
5. 🔄 **Fetch, pull, push.**
   Done: Fetch, Pull and Push buttons in the toolbar. Pull shows `↓N` and Push
   `↑N` from the last known ahead/behind counts; a branch without an upstream
   gets Publish (`push --set-upstream origin HEAD`). While git runs, the
   toolbar shows a spinner, a progress bar with git's live progress line
   (percent parsed from it) and Cancel, which kills git. The result shows as
   "✓ Pull done" (git's summary on hover) or the error's first line (full
   text on hover). Afterwards the working copy refreshes and, on success,
   the history reloads keeping the selected commit. Open/Reload are disabled
   while git runs. `src/remote.rs` streams stderr split on `\r`/`\n`; git
   runs with `GIT_TERMINAL_PROMPT=0` so it never waits on an invisible
   prompt, while credential helpers (Git Credential Manager) still show
   their own windows. Pull uses the user's own `pull.rebase`/ff settings.
   Tested against a local bare remote: publish, push, fetch, pull, a
   rejected push, and cancel.
   Still to do: force push with lease (with confirmation), choosing the
   remote/branch, fetch a single remote, auto-fetch on a timer, SSH
   passphrase prompts (needs an askpass helper), and showing pull conflicts
   in the working-copy view.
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
   - Search and filter in the history (summary, author, hash, path).
   - Keyboard navigation in the history (up/down, Page Up/Down, Home/End,
     Enter) and in the file trees.
   - Settings: a place for the remote-badge choice (Important / All, UI.md
     section 7), theme, font size and the "Current branch only" default,
     saved next to `repos.txt`.
   - Branch window extras: new branch from here, delete, rename.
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
   - Check on Linux and macOS that glow renders well.
   - Keep only the summary per commit and read the full message and email
     on selection (~50 MB on the 252k-commit repository; step 8 item 2).
8. ⬜ **Speed pass for very large repositories.**
   Now, on a 251k-commit repository (472 remote branches, 244 graph lanes):
   history load **2.2 s**, graph layout **0.55 s** (85 ms since the
   compact graph in step 7), working-copy status
   ~170 ms, the slowest of the newest 50 commits lists and diffs its files
   in ~80 ms (now 0.9 s: a 2,580-file commit is among the newest 50).
   Nothing shows until the whole history is loaded.

   Plan:
   1. **Show the first screen at once:** load commits in batches (say the
      first 2,000, then the rest) and stream them to the UI, so the history
      appears in well under a second while the rest keeps loading. The
      graph must lay out each batch incrementally, keeping the open lanes
      between batches.
   2. **Read less per commit:** decode only id, parents, time, author name
      and summary up front; read the full message and email when a commit
      is selected. Fewer allocations helps step 7 too.
   3. **Use the commit-graph file** (`.git/objects/info/commit-graph`) for
      parents and dates when it exists, which avoids decoding every commit
      object; suggest `git commit-graph write` if it is missing.
   4. **Faster graph layout:** replace the linear scans over lanes in
      `graph.rs` with a map from commit id to lane, and reuse vectors
      between rows.
   5. **Reload only what changed:** after a commit, fetch, pull or
      checkout, add the new commits on top instead of reloading the whole
      history (also listed under step 4).
   6. **Cache "Current branch only"** and the badges per HEAD, so toggling
      and reloading do not redo the work.
   Targets on the same repository: first rows on screen within 300 ms, full
   history and graph within 1 s. Measure with the ignored `load_real_repo`
   test below.


Check timings on any repo with:

```powershell
$env:DOGIT_TEST_REPO = "D:\path\to\repo"; cargo test --release load_real_repo -- --ignored --nocapture
```

## Moving to GPUI: what maps to what

GPUI is retained/immediate hybrid, GPU-rendered, and has few built-in widgets
(`gpui-component` adds many). The UI-free modules move unchanged; only
`app.rs` and `main.rs` are rewritten. GPUI names below are from its 2025
API; check them against the version you pin.

| egui (now) | GPUI equivalent |
|---|---|
| `eframe::run_native` + `App::ui` | `Application::new().run(...)`, `cx.open_window(...)`, a root view that implements `Render` |
| `DoGitApp` struct with all state | Split into entities: `RepoView`, `Sidebar`, `HistoryList`, `DetailsPanel`, each an `Entity<T>` |
| `Panel::top/left/right` + `CentralPanel` | `div().flex()` / `h_flex()` / `v_flex()` layouts with Tailwind-style sizing |
| Resizable panels | `gpui-component` resizable panels, or own drag handles |
| `ScrollArea::show_rows` (virtualized history) | `uniform_list(...)`: same idea, renders only visible rows |
| `scroll_to_row` + `vertical_scroll_offset` | `UniformListScrollHandle::scroll_to_item` |
| Painting graph lines and dots with `Painter` | `canvas(...)` element per row, painting paths with `window.paint_path` / `PathBuilder` |
| Badges via `layout_no_wrap` + `rect_filled` | Small `div()` with background, rounded corners and text |
| Background thread + `mpsc` + `request_repaint_after` (`Job<K, T>` in `app.rs`) | `cx.background_spawn(...)` then update the entity and `cx.notify()`; keep the key check so stale results are dropped |
| Diff rows painted with `Painter` in `ScrollArea::both().show_rows` | `uniform_list` of rows, each a `div()` with background and two number columns; horizontal scroll on the list container |
| `TextEdit::singleline` path box | `gpui-component` `Input` (GPUI has no built-in text input) |
| `CollapsingHeader` sections | `gpui-component` `Accordion`/tree, or own toggle state |
| `WorktreeView` struct (its own state, `poll` returning `Event::Committed`) | Its own `Entity<WorktreeView>` that emits an event (`cx.emit`) the root view subscribes to, to reload history |
| Multiline `TextEdit` commit box, Ctrl+Enter | `gpui-component` `Input` in multi-line mode plus a key binding action |
| Window focus check each frame (`viewport().focused`) | `window.observe_window_activation(...)` to refresh status on activation |
| `RemoteView` progress: `mpsc` channel of lines drained each frame | `cx.spawn` task reading the channel and calling `cx.notify()` per line; `gpui-component` progress bar |
| Immediate-mode "redraw every frame" | Re-render on `cx.notify()` only; keep state in entities |

Things to check before switching:

- GPUI's API is pre-1.0 and follows Zed's needs, so pin a version (or git
  revision) and expect breaking changes.
- Compare binary size and startup time against the egui build. GPUI apps are
  larger; the size target may need relaxing.
- Linux and Windows backends are newer than macOS; test all three early.

## Running

```powershell
cargo run -- D:\path\to\some\repo
```

```powershell
cargo build --release
```

```powershell
cargo test
```

Windows needs the Visual Studio "Desktop development with C++" workload (or
the standalone Build Tools) for the Rust MSVC toolchain.
