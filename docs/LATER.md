# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md.

## Recommended

### 1. Packaging and updates

The Windows installer is step 27; what is left of it is in that step's
"Left for later".

- macOS: a real `DoGit.app` (Info.plist, an `.icns` from the sprout icon,
  `LSUIElement` not needed: the Dock policy is set at run time), signed
  and notarized, in a DMG; a `dogit` command-line link. Start at sign-in
  would then point at the bundle.
- Linux: a `.desktop` file with the PNG icons (Wayland shows the icon from
  it), and a tarball or AppImage.
- All: the version in an About box, and an optional "new version
  available" check. `release.yml` (step 27) builds the Windows ones on a
  version tag; macOS and Linux jobs would go beside it.

### 2. Faster file history

`git log --follow` takes 3.4–3.8 s for a file with 2,131 commits in
rust-lang/rust (step 26), while the same log without `--follow` takes
0.3–0.8 s: `--follow` does not use the commit-graph's changed-path
filters. Show the log without `--follow` first, then run the `--follow`
log and add the commits from before the renames when it arrives.

## On hold

### More custom theming

The macOS title bar and the accent colour (step 23), fonts and theme
presets (step 24) and the toolbar icons (step 25) are done. The UI work
is closed for now; what is left, to decide when it is picked up again
(with the "Left for later" lists of steps 23 and 24 in STEPS.md):

- Windows and Linux: the toolbar in the title bar too, with no system
  frame: our own drag area, minimise, maximise and close buttons, resizing
  at the edges, Windows 11 snap layouts on the maximise button,
  double-click to maximise, and window managers on Linux.
- The theme's colours in `config.toml` (diff rows, code colours, graph
  lanes), with the contrast rules checked on the user's colours.
- macOS: follow the system's "double-click a window's title bar" setting
  (minimise or do nothing) instead of always zooming.
