# DoGit UI design (from step 6 on)

Goal: a calmer main window. Things you use now and then (switching
repository, switching branch) move out of permanent panels into windows
you open on demand, with search and full keyboard control.

This document is the agreed design. Build from it, and update it when a
decision changes.

## 1. Toolbar

```
[ 📁 Katimavik ⏷ ]  [ 🔀 bugfix/KAT1-57460 ⏷ ]  🔄  [ 🕘 | ✎ 3 | ≡ ]  ☁↓  ⤓ 3  ⤒ 1   status…   [Current branch only]
```

| Element | Shows | Click / key |
|---|---|---|
| Repository button | Folder name of the open repository; full path on hover. "Open a repository" when none is open | Opens the repository window. **Ctrl+O** |
| Branch button | Current branch, or `detached at 1a2b3c4d`. Hidden until a repository is loaded | Opens the branch window. **Ctrl+B** |
| 🔄 | Reload icon, "Reload (F5)" on hover | Reloads history and status. **F5** |
| History / Changes / Stashes | Three-way switch of icons (clock, pencil, stack; step 25); Changes shows the number of changed files and Stashes the number of stashes beside the icon, nothing when none. The name and the details are in the tooltip ("Changes: 3 changed files (Ctrl+2)") | Switches the mode (section 8). **Ctrl+1** / **Ctrl+2** / **Ctrl+3** |
| Fetch / Pull / Push | Icons (cloud with a down arrow, download, upload; a cloud with an up arrow for Publish; step 25), with commits behind / ahead beside Pull and Push. The name, the git command, the upstream and the counts are in the tooltip | As in step 5. **Ctrl+Shift+F** / **L** / **P** |
| Status text | Load time and commit count, or the error | — |
| 🔍 | Right end, History mode only; "Search the history (Ctrl+F)" on hover | Opens or closes the search bar (section 7). **Ctrl+F** |
| Current branch only | Right end, History mode only | Toggles the single-line history (section 7). **Ctrl+Shift+B** |
| ⚙ Settings | Far right; shows a count when `config.toml` has problems | Theme, the light and dark presets as swatches (Light, Paper; Dark, Dim; step 24) and accent colour (step 23; the menu stays open while trying them); keep running in the tray / menu bar when closed and start at sign-in (Windows, macOS, section 11); Keyboard shortcuts (**F1**); Edit config file; Open log folder (step 21) |

On macOS the toolbar is the title bar (step 23): the window draws under a
transparent title bar, the toolbar starts after the close, minimise and
zoom buttons and is centred on them, its empty space drags the window and
a double-click zooms it. In full screen it starts at the left edge.
Windows and Linux keep the system title bar above the toolbar.

Icons are Phosphor glyphs, subset into the binary at compile time (step 9
in `STEPS.md`). Keys are shown as on each system (**⌘O** on macOS,
**Ctrl+O** elsewhere) and every one can be changed in `config.toml`
(step 11); this document writes the Windows form.

Removed: the path text box, the Open button, the Reload text button, and
the left sidebar (Branches / Remotes / Tags).

Both buttons and 🔄 are disabled while a fetch, pull or push runs, as Open
and Reload are today.

## 2. Branch window

A modal window (`egui::Modal`) centred over the main window, about 560 ×
70 % of the window height. Clicking outside it or pressing **Esc** closes it.

```
┌ Switch branch ────────────────────────────────────┐
│ 🔍 _                                              │
│                                                   │
│ LOCAL                                             │
│  ● bugfix/KAT1-57460                    current   │
│  ▾ feature/                                       │
│      KAT1-57910                           2 h     │
│    ▾ KAT1-57967/                                  │
│        Master                             3 d     │
│    main                                   5 d     │
│  ▸ release/                       (1)             │
│ REMOTE · origin                                   │
│  ▸ bugfix/                        (143)           │
│  ▸ feature/                       (288)           │
│ TAGS                                              │
│  ▸ v1/                            (12)            │
└───────────────────────────────────────────────────┘
```

### Sections

- **Local**: local branches.
- **Remote · `<name>`**: one section per remote (`origin`, `upstream`, …).
  The remote name is the section and is not repeated in the tree.
  `<remote>/HEAD` is hidden, as it is today.
- **Tags**.

### Tree (empty search box)

- Names split on `/` into folders. Git never allows a name to be both a
  branch and a folder (`feature/x` and `feature/x/y` cannot coexist), so
  every node is either a folder or a branch.
- A folder row shows `▸`/`▾`, its name with a trailing `/`, and how many
  branches it contains in total.
- Order inside a folder: folders first, by their most recent branch; then
  branches, most recently committed first (tip commit time). Ties sort by
  name.
- Local starts expanded. Remotes and Tags start collapsed. The folders on
  the path to the current branch start expanded. Expanded state is kept
  while the app runs.
- Each branch row shows its relative tip age on the right (`2 h`, `3 d`,
  `5 w`, `2 y`). The current branch has `●` and "current" instead.
- The list is virtualized (only visible rows are drawn); Katimavik has
  over 600 remote branches.

### Search (something typed)

- The tree turns into a **flat list** of full names (`feature/KAT1-57910`,
  `origin/feature/KAT1-57910`, `v1.2.0`), still under the Local / Remote /
  Tags headers.
- Fuzzy match, case-insensitive: every typed character must appear in
  order. Score bonuses for consecutive characters, for a match at the
  start of a segment (after `/`, `-`, `_`, `.`) and at the start of the
  name. Higher score first; equal scores, most recent first.
- Matched characters are highlighted.
- A section with no matches is hidden. No matches at all shows "No branch
  matches".

### Keyboard

| Key | Action |
|---|---|
| Typing | Goes into the search box (it keeps focus) |
| ↑ / ↓, Page Up / Page Down | Move the selection |
| Home / End | First / last row (only while the search box is empty; otherwise they move the text cursor) |
| ← / → | Collapse / expand the selected folder; ← on a branch jumps to its folder (tree mode only) |
| Enter | On a folder: toggle it. On a branch or tag: check it out |
| Ctrl+Enter | Show in history (select its commit, keep the window closed) |
| Esc | Clear the search, or close the window if it is already empty |

The selection starts on the current branch. Mouse: click selects,
double-click checks out, and the selected row shows two small buttons on
the right: **Checkout** and **Show**.

### Actions

| Selected | Checkout runs | Notes |
|---|---|---|
| Current branch | nothing | Button disabled |
| Local branch | `git switch <name>` | |
| Remote branch `origin/x`, local `x` exists | `git switch x` | Switches to the existing local branch; does not move it |
| Remote branch `origin/x`, no local `x` | `git switch --track origin/x` | Creates local `x` tracking `origin/x` |
| Tag | `git switch --detach <tag>` | Asks first: the row shows "This checks out a detached HEAD (no branch). Press Enter again to confirm." |

- Uncommitted changes: git decides. It refuses only when the changes
  conflict with the target, and then its message is shown in red at the
  bottom of the window, which stays open. No automatic stash.
- Checkout runs on a background thread (`Job`); the window shows a spinner
  and ignores input meanwhile.
- On success the window closes, the history reloads and selects the new
  HEAD, and the working-copy status refreshes.
- **Show in history** closes the window, selects the commit the ref points
  at and scrolls to it, without checking anything out.

## 3. Repository window

Same look and keyboard model as the branch window.

```
┌ Repositories ──────────────────────────────────────────────┐
│ 🔍 _                                            [ Add… ]   │
│                                                            │
│ PINNED                                                     │
│  📌 Katimavik     D:\Codes\KatMain\Katimavik   bugfix/…  ● │
│  📌 DoGit         D:\Codes\Mine\DoGit          phase1      │
│ RECENT                                                     │
│     SupportTools  D:\Codes\SupportTools        main      × │
│     old-repo      D:\Old\old-repo   (not found)          × │
└────────────────────────────────────────────────────────────┘
```

### Rows

- Folder name, then the full path (weak text), then that repository's
  current branch (weak text), and `●` on the one that is open now.
- The branch is read on a background thread when the window opens, from
  the repository's `HEAD` file only (no history load). It shows a short
  commit id when HEAD is detached, and nothing if reading fails.
- A path that no longer exists is greyed out with "(not found)" and cannot
  be opened.

### Lists

- **Pinned**: in the order they were pinned. Hovering a row shows a 📌
  button that pins or unpins it.
- **Recent**: every repository that opens successfully moves to the top
  here, newest first, at most 20; older ones drop off. Pinned repositories
  are not repeated in Recent. Unpinning puts it at the top of Recent.
- **×** on a Recent row removes it from the list. It never touches the
  folder on disk. Pinned rows have no ×: unpin first.

### Adding and searching

- **Add…** opens the system folder picker (`rfd` crate). The chosen folder
  is opened; if it is not inside a Git repository, an error shows in the
  window and nothing is added. A folder inside a repository opens that
  repository's root.
- Search matches name and path with the same fuzzy matcher as branches.
- If the search text is a path to an existing folder, an
  **Open `<path>`** row appears at the top. This replaces the old path box.

### Keyboard

| Key | Action |
|---|---|
| ↑ / ↓ | Move the selection |
| Enter | Open the selected repository (or the "Open path" row) |
| Ctrl+P | Pin / unpin the selected repository |
| Delete | Remove the selected Recent row from the list (only while the search box is empty) |
| Esc | Clear the search, or close the window |

Opening a repository closes the window and starts loading as today.

### Storage

A UTF-8 text file `repos.txt` in the user's settings folder:

| OS | Folder |
|---|---|
| Windows | `%APPDATA%\DoGit` |
| Linux | `$XDG_CONFIG_HOME/dogit`, else `~/.config/dogit` |
| macOS | `~/Library/Application Support/DoGit` |

One repository per line, pinned ones first in pinned order, then recent
ones newest first:

```
pinned	D:\Codes\KatMain\Katimavik
pinned	D:\Codes\Mine\DoGit
recent	D:\Codes\SupportTools
```

Unknown or broken lines are skipped. The file is written after every
change (write to a temporary file, then rename). A missing or unreadable
file means an empty list, never an error dialog.

## 4. Start-up

`dogit` chooses what to open in this order:

1. The path given on the command line.
2. The current folder, if it is inside a repository.
3. The most recently used repository (first pinned or recent entry that
   still exists; the most recently *opened* one wins, so the file also
   remembers which entry was opened last).
4. Nothing: the main area shows "No repository open" with an
   **Open a repository (Ctrl+O)** button, and the repository window opens
   by itself.

To make rule 3 exact, the file gets one more line, `last	<path>`,
written whenever a repository opens.

Since step 13 only one DoGit runs: a second `dogit [path]` hands the path
from rules 1–2 (or nothing) to the running copy, which comes forward and
opens it, and exits. With `--hidden` (start at sign-in, step 14) the
window stays hidden in the tray or menu bar until it is shown.

## 5. Code layout

Following the rule in `STEPS.md` (logic UI-free and tested; egui files only
draw):

| File | Contains | UI? |
|---|---|---|
| `src/fuzzy.rs` | Fuzzy matcher: score plus matched character positions | No |
| `src/branches.rs` | Build the Local / Remote / Tags trees from `RepoData` (folders, counts, recency order), flat search results, and checkout via the `git` CLI (`switch`, `switch --track`, `switch --detach`) | No |
| `src/repos.rs` | Pinned / recent / last list: load, save, pin, unpin, remove, record-open; settings folder per OS; reading a repository's current branch from `HEAD` | No |
| `src/branch_picker.rs` | The branch window | egui |
| `src/repo_picker.rs` | The repository window, folder picker call | egui |
| `src/app.rs` | Toolbar buttons and shortcuts; sidebar removed | egui |
| `src/main.rs` | Start-up order from section 4 | eframe |

`RefInfo` gains the tip commit time (from the loaded history), so sorting
by recency needs no extra reads.

New dependencies: `rfd` (native folder picker); build dependency `winresource` (Windows .exe icon).

### Tests

- `fuzzy`: subsequence required, ranking (segment start beats middle,
  consecutive beats scattered), positions for highlighting.
- `branches`: tree from names with nested folders, counts, recency order,
  remote split per remote, flat search order; checkout of a local branch,
  a remote branch with and without a local one, and a tag, in a temp repo.
- `repos`: round trip of the file, pin/unpin/remove/record-open ordering,
  20-entry limit, broken lines skipped, `HEAD` reading for a branch, a
  detached HEAD and a worktree (`.git` file).

## 6. App icon

A sprout: a commit dot at the root of a branch with two leaves, white on a
green rounded tile (step 12 in `STEPS.md`; it replaced a red "G" that read
as any Git tool and did not work in a menu bar).

- Sources in `assets/icon/`: `dogit.svg` (the tile), `dogit-small.svg`
  (16 px: thicker strokes, solid leaves), `dogit-mac.svg` (macOS: an 824 px
  tile with a soft shadow on a 1024 canvas, Apple's grid, so the Dock icon
  matches other apps), `tray.svg` / `tray-small.svg` (black outline for
  the menu bar, which tints it).
- `tools/make-icons` (a separate Cargo project) renders them into
  `icon-{16..256}.png`, `icon-mac-512.png`, `tray-{16,32,64}.png` and
  `dogit.ico` (PNG entries). Run it after changing an SVG:
  `cargo run --release --manifest-path tools/make-icons/Cargo.toml`.
- **Window, taskbar and Dock:** `ViewportBuilder::with_icon` with the 256 px
  PNG, or `icon-mac-512.png` on macOS, embedded with `include_bytes!`.
- **Windows .exe icon:** `build.rs` embeds `dogit.ico` with `winresource`
  (Windows builds only).
- **Tray / menu bar:** macOS uses `tray-64.png` as a template image drawn
  at 16 pt; Windows the coloured 32 px app icon.
- **Linux:** the window icon works on X11; Wayland shows the icon of a
  `.desktop` file, which comes with packaging. A `.app` bundle `.icns`
  also comes with packaging.

## 7. History badges

Goal: the commit summary is the main thing on a history row. Badges must
not push it off the row, and only refs that matter get one.

Before:

```
[origin/bugfix/KAT1-58123] [origin/release/ambiance/master-2…] KAT1-…
```

After:

```
● main ☁   v2.1   +4    Merge pull request #15095: Unit test coverage…
```

### Which refs get a badge

For each commit, in this order:

1. The current branch (or `HEAD` when detached).
2. Other local branches.
3. Tags.
4. Remote branches, but only the "important" ones (below).

**A local branch and its upstream on the same commit merge into one
badge**: `feature/x` followed by a small painted cloud mark ("on remote,
in sync"). The remote branch then gets no badge of its own.

**An important remote branch** gets its own badge when it is not merged
like that:

- the upstream of a local branch (so ahead/behind is visible: the local
  badge on one commit, the upstream badge on another), or
- the remote's default branch: what `refs/remotes/<remote>/HEAD` points
  at, or `<remote>/main`, then `<remote>/master`, when that is missing.

Its badge shows the full name (`origin/main`).

**Everything else folds** into a `+N` chip after the badges: all other
remote branches, plus anything beyond the **3 badges** a row shows.

### Names

- The last `/` segment is shown in full; the prefix before it is dimmer:
  <span style="opacity:.6">bugfix/</span>KAT1-58123.
- A badge is at most 180 px wide. A longer name is cut from the front,
  keeping the end: `…/KAT1-58123` (the end usually holds the ticket number).
- Hovering a badge shows the full ref name, and for a merged badge also
  its upstream (`feature/x · in sync with origin/feature/x`).

### Look

| Badge | Style |
|---|---|
| Current branch | The only filled badge: accent fill (the accent colour when one is set, step 23), white text, painted dot before the name |
| Other local branch | Green outline, normal text |
| Important remote branch | Gray outline, dim text |
| Tag | Brown outline, small painted tag shape before the name |
| `+N` | Gray text, no box. Hover lists every folded ref. Click opens the branch window with the first folded ref selected (its folders expanded) |
| Cloud mark | Small painted cloud after a merged badge's name |

All marks (dot, tag shape, cloud) are painted, not font characters.

### Current branch only

A **Current branch only** toggle at the right end of the toolbar (History
mode only; **Ctrl+Shift+B**, which does nothing where the toggle is not
shown) shows the checked-out branch as a single line: HEAD, its
first parent, that one's first parent, and so on (like
`git log --first-parent`). Each merge is one row; the merged branches'
own commits and all other branches are hidden. (A first version showed
everything reachable from HEAD, but merged pull-request branches still
filled the graph with lanes.) The graph is laid out again for that
subset (`graph::first_parent_line` and `graph::layout_subset`); for a large
repository this runs in the background, and the full history stays
visible until it is ready. The status shows `N of M commits`. The toggle
stays on across reloads and checkouts while the app runs. If the selected
commit is not in the subset, HEAD is selected.

### Search (step 28)

**Ctrl+F**, or the magnifying glass in the toolbar, opens a bar above the
history (from Changes or Stashes it switches to History first):

```
[ 🔍 toolbar mahdi                         ]  3 of 12                 [×]
```

- Filters as you type. Every word must be found, ignoring case, in the
  summary, the author's name, a branch or tag name on the commit, or at
  the start of the hash (from 4 digits). The words may be in different
  fields.
- It searches what the history shows: everything, the current branch only,
  or one file's history.
- Matches are highlighted as in the branch window. The rows have a plain
  dot and no graph lines, as the commits between them are left out.
- The selected commit stays selected when it matches, else the first match
  is selected. The bar shows its place ("3 of 12") or "No matches".
- In the box, Enter / Shift+Enter go to the next / previous match, around
  the ends; Up/Down and Page Up/Down move as in the list.
- Esc, × or the toolbar button closes it: the whole history again, at the
  selected commit. Following a parent link or a blame line to a commit
  that does not match closes it too. The text is kept, and selected when
  the bar opens again, until another repository is opened or this one is
  reloaded (F5).

### Settings (later)

Add **Remote badges: Important / All** to the settings menu (the gear at
the right of the toolbar, step 10), saved in `config.toml` (step 11).
Keyboard shortcuts are listed and changed as described in STEPS.md step 11. "All" gives every remote branch its own badge, still
subject to the 3-badge limit and the `+N` chip. Not in the toolbar.

### Code

| File | Change | UI? |
|---|---|---|
| `src/git.rs` | Local branches get `upstream: Option<String>` (from `branch.<name>.remote` / `.merge`, as a short remote-tracking name like `origin/feature/x`). `RepoData` gets `default_remote_branches: Vec<String>` (per remote, from `<remote>/HEAD` or the main/master fallback). `RefLabel` keeps the kind and name | No |
| `src/badges.rs` (new) | `row_badges(labels, repo) -> RowBadges { badges: Vec<Badge>, folded: Vec<String> }`. A `Badge` has the kind, the full name, the dimmed prefix and the shown name, and `synced: bool`. Applies merging, the important-remote rule, ordering and the 3-badge limit | No |
| `src/app.rs` | Paints `RowBadges` (fill or outline, truncation from the front, painted marks, `+N`), hover text, `+N` click → branch window | egui |
| `src/branch_picker.rs` | `open_at(repo, full_name)`: open with a given ref selected | egui |

Badge lists are computed once per load for every commit that has labels
(a few hundred at most), not every frame.

Tests in `badges.rs`: local + upstream on the same commit merge; on
different commits both show; an unrelated remote branch folds; the default
branch shows (via `HEAD`, and via the main fallback); detached `HEAD`
first; ordering; more than 3 badges fold into `+N`; prefix/name split.
Truncation width is measured in `app.rs`, so it is checked by eye.

### Right-click menu (step 17)

On a history row, right-click selects the commit and opens:

```
Copy hash
Copy message
─────────────
Check out…
New branch here…
New tag here…
─────────────
Cherry-pick
Revert
─────────────
Reset current branch to here ▸   Soft… · Mixed… · Hard…
```

Items ending in … open a dialog first: a name (branch, tag) or a yes
(check out, reset). On HEAD, Check out, Cherry-pick and Reset are
disabled; all git items are disabled while git runs. Progress and the
result show in the toolbar, before the commit count.

## 8. History, Changes and Stashes modes

The window has three modes, switched in the toolbar (**Ctrl+1** / **Ctrl+2**
/ **Ctrl+3**; Stashes came with step 18).
The "Uncommitted changes" row above the history is gone: the working copy
has its own mode instead.

**History** is the history list, the commit details on the right and the
commit diff at the bottom, as before.

**Changes** gives the diff the room:

```
┌─ Files ───────────────┬─ Diff ──────────────────────────────┐
│ Unstaged (2) [Stage all]  │ M src/app.rs  +12 −3                  │
│  + M src/app.rs        │ @@ -14,4 +14,4 @@                    │
│  + A docs/new.md       │ - old line                           │
│ Staged (1) [Unstage all]                                     │
│  − M Cargo.toml        │ + new line                           │
│───────────────────────│                                      │
│ Commit message        │                                      │
│ [                   ] │                                      │
│ [Commit 1 file]       │                                      │
└───────────────────────┴──────────────────────────────────────┘
```

- Left: a resizable column with the unstaged and staged lists and the
  commit box: the existing `WorktreeView::panel`. It has no status line
  ("On branch ↑0 ↓0 upstream" and Refresh): the branch button, the Pull
  and Push icons with the commits behind and ahead (upstream on hover,
  step 25) and 🔄 already show and do that. A spinner
  next to "Unstaged" shows a status refresh; a status error shows at the
  top only when there is one.
- Both lists are folder trees (`src/file_tree.rs`, UI-free and tested):
  folders first, then files, by name; a chain of folders that each hold
  only one subfolder shows as one row (`src/ui/widgets`). Every folder is
  open at first; clicking its arrow or name closes it, remembered per list
  until another repository is opened. A folder shows its file count, and
  its +/− button stages or unstages every file below it. File rows show
  the change letter and the file name, the full path on hover, and
  `name ← old/path` for a staged rename.
- Right: the diff of the selected file over the rest of the window
  (`WorktreeView::diff_view`).
- A clean working copy shows "Working copy clean" and the last commit in
  the diff area.
- The app starts in History. The mode is kept when switching repository or
  branch, and after a commit, so the emptied list is visible. "Show in
  history" from the branch window switches to History.

**Stashes** looks like History, with stashes in place of commits:

```
┌─ Stashes ──────────────────────────────────┬─ Stash ───────────────┐
│ [Stash changes…]  ✓ Stashed                 │ half-done edit        │
│ 0 WIP on 1a2b3c4 Fix it   main  2 h  9f8e…  │ stash@{1} · on main   │
│ 1 half-done edit          main  1 d  c207…  │ c207167f              │
│                                             │ [Apply] [Pop] [Drop…] │
├─ Diff ──────────────────────────────────────┤ Files 1               │
│ M a.txt  +1 −1                              │  M a.txt              │
└─────────────────────────────────────────────┴───────────────────────┘
```

- The list: index, title (the message, or "WIP on <commit>" for none),
  branch, age, short hash. Click or arrow keys select; right-click gives
  Apply, Pop, Drop….
- "Stash changes…" asks for an optional message and what to take: changes
  to tracked files, also untracked files, or only staged changes.
- Drop asks first; Apply and Pop run at once. The result or git's error
  shows next to "Stash changes…" until clicked.
- The right and bottom panels keep History's sizes.
- Opening another repository goes back to History.

**Conflicts** (step 19): while a merge, cherry-pick, revert or rebase is
stopped, or a stash left conflicts, Changes starts with a box in the
warning color, and the Changes button has that color:

```
┌──────────────────────────────────────────┐
│ Merging  Merge branch 'feature'          │
│ 2 files in conflict. Resolve each, then  │
│ Continue.                                │
│ [Continue] [Abort…]                      │
│ ! a.txt  both changed · markers [Resolve]│
│ ! b.txt  deleted by theirs      [Resolve]│
└──────────────────────────────────────────┘
Unstaged (0) …
```

- Continue is enabled when no file is in conflict. Abort… asks in the box
  ("Abort the merge? Its changes and the resolutions made so far are
  lost.") before aborting.
- Resolve (and right-click on the name): Mark resolved; Use ours / Use
  theirs, saying "(delete the file)" when that side deleted it, with what
  ours and theirs are on hover (they swap in a rebase); Open in editor;
  Open in <merge tool> when git has one configured.
- Clicking a name shows its diff against HEAD, markers included.

**File history and blame** (step 20): right-click a file in a commit's
files (or in the Changes lists) for Show file history, Blame and Copy
path. File history narrows the History list to the commits that changed
it, across renames:

```
History of src/app.rs · 12 commits                  [✕ All commits]
● Step 19: resolve conflicts …   Mahdi   2026-12-14   37037b73
● Step 18: Stashes mode          Mahdi   2026-12-14   d7aa2d25
…
───────────────────────────────────────────────────────────────────
M src/app.rs  +88 −3                                  [Diff|Blame]
37037b73 Mahdi Harati  2 h │ 1  //! The window: toolbar, history…
                           │ 2  …
```

- Esc or ✕ All commits goes back to the whole history, keeping the
  selected commit. "Current branch only" is hidden meanwhile.
- Each selected commit opens the followed file in its files and diff.
- Blame shows the file as of the selected commit; each run of lines
  names its commit once; lines of the selected commit are tinted; a click
  on the commit column selects it.

**Syntax highlighting** (step 22): diff and blame lines are coloured by
the file's language (keywords, strings, comments, constants, functions,
types) on top of the row colours; hunk headers stay plain. The file name's
tooltip names the language. Markdown colours only headings and code.
- Switching to Changes refreshes the status.

## 9. Commit details

The panel on the right in History mode.

```
Pull request #15089: Fix main build              ← summary, bold, wraps
Mahdi Harati · 2 d ago                           ← hover: email and full date
185a721c · parents cd84153f, 7abc4a19            ← click the hash to copy it

Fixes the nightly build that broke after the     ← body only
SonarQube change. Also bumps the scanner…
Show more
──────────────────────────────────────────
Files 12 · vs first parent
 v 📁 KAT/DAL/DataBaseMigrator/Scripts   3
     M  UpdateAmbiance…Value.sql
 v 📁 src/app                            2
     M  app.rs
 M  Cargo.toml
```

- **Header:** the Commit / Author / Date / Parents grid is gone. The
  summary is a bold wrapping title. Author and relative date share a line
  (`branches::relative_age`); hovering shows the email and the full date.
  The short hash and the parent links share a dimmed line; clicking the
  hash copies the full hash.
- **Message:** only the body (the lines after the summary and its blank
  line), since the summary is already the title. Nothing when there is no
  body. More than 4 lines are cut with a **Show more** link; expanded, the
  body scrolls on its own if it is taller than a third of the panel.
- **Files:** the folder tree of section 8 (`file_tree.rs`): folders first,
  merged single-subfolder chains, folders can be closed, a count per
  folder. Renames show as `name ← old/path`, the full path on hover. The
  title is `Files N`, plus `· vs first parent` on merges (explained on
  hover).
- **Scrolling:** the header and message stay; only the file tree scrolls.
- Closed folders and Show more are reset when another commit is selected.

Later, if wanted: +/− line counts per file, and a filter box for commits
with hundreds of files.

## 10. GPUI notes

| egui | GPUI |
|---|---|
| `egui::Modal` | `gpui-component` `Modal`/`Dialog`, or an overlay `div` with `deferred(...)` |
| Search box with permanent focus, arrow keys handled by the window | `gpui-component` `Input` plus `actions!` key bindings in the modal's key context |
| Virtualized tree rows | `uniform_list` over the flattened visible rows |
| `rfd` folder picker | `cx.prompt_for_paths(PathPromptOptions { directories: true, .. })`, built into GPUI |
| `with_icon` + `winresource` | Window icon is set by the platform bundle; keep `build.rs` for the Windows .exe icon |
| Painted badges (`rect_stroke`, `convex_polygon`) | A `div()` per badge with border, background and an `svg()` icon for the dot, tag and cloud |
| Mode switch and per-mode layout | A segmented `ButtonGroup` and a `match` on the mode in `render` |
| Commit details: fixed header, scrolling file tree | A flex column: header `div`s, then a `uniform_list` with `flex_grow` |

## 11. Tray, menu bar and closing

Windows and macOS (Linux has no tray: closing quits). Steps 12–14 in
`STEPS.md`.

- **Icon:** the sprout in the macOS menu bar or the Windows tray, with the
  tooltip `DoGit · <repository>`. On Windows a left click shows the
  window; the menu is on the right button. On macOS the menu opens on click.
- **Menu:** Show DoGit · Open recent ▸ (pinned, then recent, up to 10; the
  parent folder is added when two share a name) · Fetch · Quit DoGit.
- **Closing the window:** the first time, a question: "Keep DoGit in the
  menu bar?" (tray on Windows) with **Keep running** and **Quit**; Esc
  keeps the window open and asks again next time. The answer is saved as
  `close_to_tray` and can be changed with a checkbox in the settings menu.
- **While hidden:** on macOS DoGit leaves the Dock and comes back when
  shown; opening DoGit again from Finder, Spotlight or the Dock shows the
  window. Tray clicks, a second launch and changes in `.git` are handled
  while hidden.
- **Quit:** Quit DoGit in the menu, **Ctrl+Q** / ⌘Q, and macOS's own Quit
  always exit.
- **Start at sign-in:** a checkbox in the settings menu (**Open at login**
  on macOS, **Start with Windows** on Windows); DoGit then starts hidden.

## 12. Later

Further decluttering, to discuss after this lands:

- More custom theming (our own title bar on Windows and Linux, theme
  colours in `config.toml`): on hold in `docs/LATER.md`. Fonts and theme
  presets are step 24, the toolbar icons step 25.
- Branch window extras: new branch from here, delete, rename.
