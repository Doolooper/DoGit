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

### 5. Packaging and updates

- Windows: an installer (MSI or a `winget` manifest) with a Start menu
  entry and "Open folder in DoGit", and a signed `.exe` so SmartScreen
  does not warn.
- macOS: a real `DoGit.app` (Info.plist, an `.icns` from the sprout icon,
  `LSUIElement` not needed: the Dock policy is set at run time), signed
  and notarized, in a DMG; a `dogit` command-line link. Start at sign-in
  would then point at the bundle.
- Linux: a `.desktop` file with the PNG icons (Wayland shows the icon from
  it), and a tarball or AppImage.
- All: the version in an About box, and an optional "new version
  available" check. CI could build these artefacts.

### 6. Error log

Write errors (failed git commands, load failures, panics) with
timestamps to a log file next to `repos.txt`, with "Open log folder" in
settings, so problems can be reported after the toast is gone.
