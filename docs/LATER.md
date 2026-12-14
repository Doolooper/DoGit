# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md.

## Requested

### 1. Tray icon, close to tray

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

### 2. Start with Windows

- A setting "Start DoGit when I sign in", writing or removing a value
  under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (or the
  `auto-launch` crate, which also handles macOS login items and Linux
  autostart files).
- Started this way, DoGit starts hidden in the tray (a `--minimized`
  argument in the Run value) rather than opening a window.
- Depends on item 1.

## Recommended

### 3. Single instance

With a tray icon, a second launch (or `dogit <path>` from a terminal or
Explorer) should bring the running window forward and open that
repository, not start a second copy. A named mutex or a local socket/pipe
to pass the path.

### 4. Watch the repository for changes

Commits, checkouts and fetches made in a terminal or IDE show up only on
focus or F5. Watch `.git` (refs, `HEAD`, `index`, `packed-refs`) with the
`notify` crate and run the incremental reload (step 8: ~0.2 s on 252k
commits) and the status refresh, debounced. Also makes the tray item
useful while the window is hidden.

### 5. Commit context menu

Right-click on a commit: copy hash / message, checkout (detached), new
branch here, new tag here, cherry-pick, revert, reset (soft / mixed /
hard, with confirmation). Through the `git` CLI, like the other writes.

### 6. Stash

Stash all / stash staged, a stash list (in the branch window or the
Changes mode), apply, pop, drop with confirmation.

### 7. Conflicts

After a pull, merge or cherry-pick with conflicts: list conflicted files,
open them in the user's merge tool or editor, mark resolved, continue or
abort. Already noted under step 5.

### 8. File history and blame

History of one file (`git log --follow`) and blame for a file in the diff
view. Through the `git` CLI (`git blame --porcelain`) to keep `gix`'s
`blame` feature, and its size, out of the binary.

### 9. CI on all three platforms

A GitHub Actions (or other) workflow that builds and tests on Windows,
Linux and macOS, runs clippy and reports the release binary size. Covers
the open "check glow renders on Linux and macOS" item from step 7 for
building, and catches size regressions.

### 10. Packaging and updates

A Windows installer (MSI or an `winget` manifest) with Start menu entry
and file association for "Open folder in DoGit", a signed `.exe` so
SmartScreen does not warn, the version shown in an About box, and an
optional "new version available" check.

### 11. Error log

Write errors (failed git commands, load failures, panics) with
timestamps to a log file next to `repos.txt`, with "Open log folder" in
settings, so problems can be reported after the toast is gone.
