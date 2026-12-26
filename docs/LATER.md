# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md; the ones worth
doing soon are also here.

The long plan, in phases, is in [FUTURE.md](FUTURE.md).

Suggested next: packaging (item 1). Before a release, try the
app by hand on Windows and Linux.

## Recommended

### 1. Packaging and updates

The Windows installer is step 27; what is left of it is in that step's
"Left for later".

- macOS: Homebrew is item 2. A real `DoGit.app` (Info.plist, an `.icns` from the sprout icon,
  `LSUIElement` not needed: the Dock policy is set at run time), signed
  and notarized, in a DMG; a `dogit` command-line link. Start at sign-in
  would then point at the bundle.
- Linux: a `.desktop` file with the PNG icons (Wayland shows the icon from
  it), and a tarball or AppImage.
- All: the version in an About box, and an optional "new version
  available" check. `release.yml` (step 27) builds the Windows ones on a
  version tag; macOS and Linux jobs would go beside it.

### 2. Homebrew for macOS

`brew install` for DoGit, built by `release.yml` on the same `v*` tag as
the Windows installer (step 27).

- **A tap of our own** (`Doolooper/homebrew-tap`, installed with `brew
  install doolooper/tap/dogit`): the main Homebrew repositories have
  notability requirements and, for casks, want signed and notarized apps;
  a tap has neither.
- **Formula first**: builds DoGit from the release's source tarball with
  `cargo` (`depends_on "rust" => :build`; Git comes with macOS or from
  `brew install git`) and installs the `dogit` command. Built on the
  user's Mac, it is never quarantined, so it needs no signing or
  notarization. Runs from the terminal (`dogit`, `dogit <path>`); no
  `.app` in Applications.
- **Cask later**, once the `DoGit.app` bundle in item 1 exists: installs
  the app in Applications from the release's DMG or zip. Needs the app
  signed and notarized (an Apple Developer account), or Gatekeeper blocks
  it on first launch.
- **Updates**: on a tag, a macOS job in `release.yml` updates the
  formula's URL and SHA-256 in the tap (a commit with a token for the tap
  repository, as `WINGET_TOKEN` does for winget), so `brew upgrade` picks
  up the new version. A `brew test` block runs `dogit --version` (which
  DoGit does not have yet: item 1's About box would add it).
- Check with `brew install --build-from-source`, `brew test` and `brew
  audit --strict` on a macOS runner before publishing.

### 3. Git LFS

Files tracked by Git LFS show their pointer text in diffs and blame today.

- Mark LFS files in Changes and a commit's files, and show the size and
  object id from the pointer instead of a diff of the pointer.
- Locks: lock and unlock a file (`git lfs lock`/`unlock`) from its menu,
  and show who holds a lock. Only when `git lfs` is installed.

### 4. Signed commits and tags

Signing already happens through the user's git config (`commit.gpgsign`,
`tag.gpgsign`), but DoGit does not show it.

- In a commit's details and an annotated tag's box (step 68): signed or
  not, and whether git verifies it (`git verify-commit`/`verify-tag`, or
  `log --format=%G?`), with the signer.
- A mark in the history for verified commits, if it can be read without
  slowing the load.

### 5. The rest of the shortcuts

Step 73 went through everything the mouse can do. Still without a key:
Continue, Skip and Abort of a stopped merge or rebase; the bisect bar; the
Fetch menu, cancelling a running fetch, pull or push, and Force push; Add,
Clone, New and Worktree in the repository window; the checkboxes of the
search and find bars; in the Git commands, opening a command, Copy, Clear
and Dock; Co-author; Swap in a comparison; Restore what was staged in
Stashes. Discard all is left without one on purpose.

The key that brings DoGit forward from any app (step 76) is not on Linux:
X11 has `XGrabKey` for it, and Wayland the GlobalShortcuts portal.

## On hold

### More custom theming

The macOS title bar and the accent colour (step 23), fonts and theme
presets (step 24) and the toolbar icons (step 25) are done. The UI work
is closed for now; what is left, to decide when it is picked up again
(with the "Left for later" lists of steps 23 and 24 in STEPS.md):

- Linux: the toolbar in the title bar too (on Windows since step 41),
  with no system frame: our own drag area, window buttons and resizing at
  the edges, across window managers.
- The theme's colours in `config.toml` (diff rows, code colours, graph
  lanes), with the contrast rules checked on the user's colours.
- Choosing the fonts in the settings window, from a list of the installed
  ones; now they are set in `config.toml`.
- macOS: follow the system's "double-click a window's title bar" setting
  (minimise or do nothing) instead of always zooming.
