# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md.

## Requested

### 1. Monochrome icons

Now: emoji in the toolbar and lists (`📁`, `🔀`, `🔄`, `📌`, `✓`, `↑`/`↓`).
They render in colour, look different on each OS and depend on the system
emoji font.

- Use one monochrome icon set that takes the text colour, so it works in
  both themes: an icon font loaded into egui (for example Phosphor or
  Lucide, through `egui-phosphor` or the font file added to
  `FontDefinitions`), or a few icons painted as shapes.
- Load only the glyphs we use if the font is large; check the binary size
  (step 7 keeps it near 7 MB).
- Replace every emoji in `app.rs`, `repo_picker.rs`, `branch_picker.rs`,
  `remote_view.rs`; keep a tooltip on every icon-only button.

### 2. Light and dark theme

Now: egui's dark theme only, with 18 hard-coded colours (lane colours,
change letters A/M/D/R, diff backgrounds, badges) in `app.rs` and
`badge_view.rs`.

- Follow the system theme by default (`ThemePreference::System`), with a
  Light / Dark / System choice saved in settings.
- Move the hard-coded colours into one palette per theme, chosen from
  `ui.visuals().dark_mode`; check contrast of lane colours, diff
  backgrounds and badges on a white background.
- Part of the Settings item in step 6 (theme, font size, defaults).

### 3. Keyboard support

Now: Ctrl+O, Ctrl+B, F5, Ctrl+1/2, Ctrl+Enter, and full keyboard use in
the branch and repository windows. The history, file trees and diff need
the mouse.

- History: Up/Down, Page Up/Down, Home/End, Enter (open details), and a
  search box (Ctrl+F) — already listed in step 6.
- Move focus between panels (history → files → diff) with Tab /
  Shift+Tab or Ctrl+arrow, with a visible focus outline.
- File trees: Up/Down, Left/Right to close/open folders, Space to stage
  or unstage, Enter to show the diff.
- Diff: Up/Down to scroll, N/P (or F7/Shift+F7) for next/previous change.
- Actions: Ctrl+Shift+F fetch, Ctrl+Shift+P pull, Ctrl+Shift+U push (pick
  names that do not clash with egui text editing).
- A shortcut overview (F1 or `?`) generated from one table of shortcuts,
  so menus, tooltips and the overview never disagree.
- Zoom: Ctrl+= / Ctrl+- / Ctrl+0 (egui zoom factor), saved in settings.

### 4. Tray icon, close to tray

On the systems that support it: Windows and macOS first; Linux only if it
is easy (see the last point), otherwise skipped there and the window
closes as usual.

- A tray icon (the `tray-icon` crate; menu bar icon on macOS) with a
  menu: Show DoGit, recent repositories, Fetch all, Quit.
- Closing the window hides it instead of quitting
  (`ViewportCommand::CancelClose` + `ViewportCommand::Visible(false)`);
  Quit from the tray or Ctrl+Q really exits. A setting turns this off.
- First time the window closes to the tray, say so once (a small notice),
  so people don't think it quit.
- Pairs well with auto-fetch on a timer (step 5) and a badge or tooltip
  for "N new commits upstream".
- Check memory while hidden: egui should not repaint; drop large caches
  (diffs) when hidden for a while.
- Linux: `tray-icon` needs GTK and libappindicator, and not every desktop
  shows tray icons (GNOME needs an extension). Skip it there unless it
  stays small and simple: build the tray only for `cfg(windows)` and
  `cfg(target_os = "macos")`, and on Linux leave closing the window as
  quitting.

### 5. Start with Windows

- A setting "Start DoGit when I sign in", writing or removing a value
  under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (or the
  `auto-launch` crate, which also handles macOS login items and Linux
  autostart files).
- Started this way, DoGit starts hidden in the tray (a `--minimized`
  argument in the Run value) rather than opening a window.
- Depends on item 4.

## Recommended

### 6. Single instance

With a tray icon, a second launch (or `dogit <path>` from a terminal or
Explorer) should bring the running window forward and open that
repository, not start a second copy. A named mutex or a local socket/pipe
to pass the path.

### 7. Watch the repository for changes

Commits, checkouts and fetches made in a terminal or IDE show up only on
focus or F5. Watch `.git` (refs, `HEAD`, `index`, `packed-refs`) with the
`notify` crate and run the incremental reload (step 8: ~0.2 s on 252k
commits) and the status refresh, debounced. Also makes the tray item
useful while the window is hidden.

### 8. Commit context menu

Right-click on a commit: copy hash / message, checkout (detached), new
branch here, new tag here, cherry-pick, revert, reset (soft / mixed /
hard, with confirmation). Through the `git` CLI, like the other writes.

### 9. Stash

Stash all / stash staged, a stash list (in the branch window or the
Changes mode), apply, pop, drop with confirmation.

### 10. Conflicts

After a pull, merge or cherry-pick with conflicts: list conflicted files,
open them in the user's merge tool or editor, mark resolved, continue or
abort. Already noted under step 5.

### 11. File history and blame

History of one file (`git log --follow`) and blame for a file in the diff
view. Through the `git` CLI (`git blame --porcelain`) to keep `gix`'s
`blame` feature, and its size, out of the binary.

### 12. CI on all three platforms

A GitHub Actions (or other) workflow that builds and tests on Windows,
Linux and macOS, runs clippy and reports the release binary size. Covers
the open "check glow renders on Linux and macOS" item from step 7 for
building, and catches size regressions.

### 13. Packaging and updates

A Windows installer (MSI or an `winget` manifest) with Start menu entry
and file association for "Open folder in DoGit", a signed `.exe` so
SmartScreen does not warn, the version shown in an About box, and an
optional "new version available" check.

### 14. Error log

Write errors (failed git commands, load failures, panics) with
timestamps to a log file next to `repos.txt`, with "Open log folder" in
settings, so problems can be reported after the toast is gone.
