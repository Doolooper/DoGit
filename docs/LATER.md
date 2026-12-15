# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md.

## Recommended

### 1. Profiling after steps 17–25

Measure again on the 252k-commit repository, compared with the numbers in
STEPS.md: load and reload time, memory, binary size, and frame time with
the new views (Stashes, Conflicts, file history, blame and highlighting
of a large file, `git log --follow` on a file with a long history). Fix
what got slower.

### 2. Packaging and updates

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
