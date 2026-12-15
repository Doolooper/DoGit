# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md.

## Recommended

### 1. Commit context menu

Right-click on a commit: copy hash / message, checkout (detached), new
branch here, new tag here, cherry-pick, revert, reset (soft / mixed /
hard, with confirmation). Through the `git` CLI, like the other writes.

### 2. Stash

Stash all / stash staged, a stash list (in the branch window or the
Changes mode), apply, pop, drop with confirmation.

### 3. Conflicts

After a pull, merge or cherry-pick with conflicts: list conflicted files,
open them in the user's merge tool or editor, mark resolved, continue or
abort. Already noted under step 5.

### 4. File history and blame

History of one file (`git log --follow`) and blame for a file in the diff
view. Through the `git` CLI (`git blame --porcelain`) to keep `gix`'s
`blame` feature, and its size, out of the binary.

### 5. CI on all three platforms

A GitHub Actions (or other) workflow that builds and tests on Windows,
Linux and macOS, runs clippy and reports the release binary size. Covers
the open "check glow renders on Linux and macOS" item from step 7 for
building, and catches size regressions.

### 6. Packaging and updates

A Windows installer (MSI or an `winget` manifest) with Start menu entry
and file association for "Open folder in DoGit", a signed `.exe` so
SmartScreen does not warn, the version shown in an About box, and an
optional "new version available" check.

### 7. Error log

Write errors (failed git commands, load failures, panics) with
timestamps to a log file next to `repos.txt`, with "Open log folder" in
settings, so problems can be reported after the toast is gone.
