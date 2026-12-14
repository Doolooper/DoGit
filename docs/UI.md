# DoGit UI redesign (step 6)

Goal: a calmer main window. Things you use now and then (switching
repository, switching branch) move out of permanent panels into windows
you open on demand, with search and full keyboard control.

This document is the agreed design. Build from it, and update it when a
decision changes.

## 1. Toolbar

```
[ 📁 Katimavik ⏷ ]  [ 🔀 bugfix/KAT1-57460 ⏷ ]  🔄  Fetch  Pull ↓3  Push ↑1   status…
```

| Element | Shows | Click / key |
|---|---|---|
| Repository button | Folder name of the open repository; full path on hover. "Open a repository" when none is open | Opens the repository window. **Ctrl+O** |
| Branch button | Current branch, or `detached at 1a2b3c4d`. Hidden until a repository is loaded | Opens the branch window. **Ctrl+B** |
| 🔄 | Reload icon, "Reload (F5)" on hover | Reloads history and status. **F5** |
| Fetch / Pull / Push | Unchanged from step 5 | Unchanged |
| Status text | Load time and commit count, or the error | — |

Icons come from the system fonts (eframe `system_fonts`), so they need no bundled font.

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

Source: the red "G" set in `D:\Codes\Mine\IconGenerator\output\DoGit`
(PNG at 16, 32, 48, 64, 128 and 256 px, plus `icon.ico`).

- Copy the PNGs into the repository as `assets/icon/icon-<size>.png`, so
  the build does not depend on another folder.
- The supplied `icon.ico` holds only a 32 × 32 image, which Windows would
  scale up (blurry) for large Explorer icons and scale down for the title bar.
  Build `assets/icon/dogit.ico` from the 16, 32, 48 and 256 PNGs instead
  (an ICO can store PNG images directly, so this needs no image re-encoding).
- **Window and taskbar icon (all systems):** `ViewportBuilder::with_icon`
  with the 256 px PNG embedded via `include_bytes!` and decoded by
  `eframe::icon_data::from_png_bytes`.
- **Windows .exe icon (Explorer, pinned taskbar, Alt+Tab before the window
  opens):** a `build.rs` that embeds `dogit.ico` as a Windows resource with
  the `winresource` build dependency, only when building for Windows. It
  uses `rc.exe` from the Windows SDK that the C++ workload already installed.
- **Linux:** the window icon above works on X11. Wayland shows the icon of a
  `.desktop` file instead; add `dogit.desktop` plus the PNGs when we package.
- **macOS:** the Dock shows the window icon while running. A proper `.app`
  bundle icon (`.icns`) comes with packaging, not this step.

## 7. GPUI notes

| egui | GPUI |
|---|---|
| `egui::Modal` | `gpui-component` `Modal`/`Dialog`, or an overlay `div` with `deferred(...)` |
| Search box with permanent focus, arrow keys handled by the window | `gpui-component` `Input` plus `actions!` key bindings in the modal's key context |
| Virtualized tree rows | `uniform_list` over the flattened visible rows |
| `rfd` folder picker | `cx.prompt_for_paths(PathPromptOptions { directories: true, .. })`, built into GPUI |
| `with_icon` + `winresource` | Window icon is set by the platform bundle; keep `build.rs` for the Windows .exe icon |

## 8. Later (not in this step)

Further decluttering, to discuss after this lands:

- History badges: show local branches and HEAD only; fold remotes into a
  small "+3" marker.
- Commit details panel: compact header, collapsible message, the file list
  as the main content.
- Branch window extras: new branch from here, delete, rename.
