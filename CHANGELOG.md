# Changelog

What changed for people who use DoGit, the newest release first. How each
thing was built is in [docs/STEPS.md](docs/STEPS.md); how it works now is in
[docs/FEATURES.md](docs/FEATURES.md).

## Unreleased

## [0.2.1] - 2026-12-26

### Added

- Side-by-side diffs can be resized: drag the line between the two sides, or
  double-click it for halves again.
- Word wrap in diffs, in one column and side by side (⌥⌘Z / Ctrl+Alt+Z).
- Undo the last commit from its right-click menu, while it is not pushed.
- Changes marked on a diff's scrollbar, green where lines are added and red
  where they are removed; click a mark to go there.

### Changed

- Scrollbars have a track and arrows, beside the lists instead of over them.
- Side by side, long lines scroll sideways on both sides together, and the
  line numbers stay in place.

### Fixed

- Dragging the scrollbar of a diff no longer selects text.

## [0.2.0] - 2026-12-22

### Added

**History**

- Search, with filters for author, date, path and changed code, fuzzy
  matching, whole messages and match case.
- Bisect, comparing two commits or branches, and the undo history (where HEAD
  has been).
- The history of a folder, and blame of the working copy.

**Diffs**

- Side by side, the whole file, and whitespace shown or ignored.
- Changed words marked inside lines, and line counts for each file.
- Find in a diff or blame, and selecting and copying text.
- Opening a file in your external diff tool.

**Changes**

- Stage, unstage and discard single hunks and lines; discard files, folders or
  everything unstaged.
- Amend the last commit, `commit.template`, and co-authors.
- Skip a commit when a cherry-pick, revert or rebase stops, and edit the
  message before Continue.
- A Stash button in Changes, a branch from a stash, and restoring what was
  staged.
- Patches: save, apply and copy.
- Add files to `.gitignore` from their menu.

**Branches and remotes**

- Create, rename, delete, push and fast-forward branches; push and delete
  tags; see what an annotated tag says.
- Merge, rebase and interactive rebase.
- Force push with lease, and choosing where to push.
- Ways to fetch, with a default one, and auto-fetch.
- Add, rename and remove remotes, and change their URLs.

**Repositories and the app**

- Clone, new repositories, and worktrees.
- A list of every git command DoGit ran, and what git answered.
- Show log, in the settings menu.
- A key that brings DoGit forward from any app (Windows, macOS), and keys for
  what only the mouse could do.
- New shortcuts are added to an existing config file.

### Changed

- The window is drawn with [GPUI](https://www.gpui.rs/) instead of egui.
- On Windows the toolbar is the title bar.
- File trees have folder and file icons.
- File history loads faster.

### Fixed

- Cancelling a pull also stops its fetch and, on Windows, every git process it
  started.

## [0.1.0] - 2026-12-15

The first release, with an installer for Windows.

- The history as a commit graph, with commit details, diffs, file history and
  blame.
- Staging files and folders, committing, stashes, and resolving conflicts.
- Switching branches, fetch, pull and push.
- Syntax highlighting, light and dark themes, an accent colour, and your own
  fonts.
- Shortcuts that can be changed, a config file, the tray or menu bar, and
  start at sign-in (Windows, macOS).

[0.2.1]: https://github.com/Doolooper/DoGit/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/Doolooper/DoGit/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Doolooper/DoGit/releases/tag/v0.1.0
