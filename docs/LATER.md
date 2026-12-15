# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md.

## Recommended

### 1. Syntax highlighting

Color code by language in the diff and blame views (keywords, strings,
comments, numbers), picked by file extension, in both themes. The size
rule applies: `syntect` with its bundled grammars adds megabytes and
tree-sitter more, so measure them against a small built-in tokenizer for
the common languages (keywords, strings, comments only), and highlight only
the rows on screen.

### 2. A little custom theming (to be decided)

For example a custom title bar: the toolbar drawn in the title bar area
(macOS: transparent title bar with the traffic lights kept; Windows and
Linux: no system decorations, our own drag area and window buttons). Maybe
an accent color, or the theme's colors in `config.toml`. Decide the scope
before starting.

### 3. Profiling after steps 17–21

Measure again on the 252k-commit repository, compared with the numbers in
STEPS.md: load and reload time, memory, binary size, and frame time with
the new views (Stashes, Conflicts, file history, blame of a large file,
`git log --follow` on a file with a long history). Fix what got slower.

### 4. Packaging and updates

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
