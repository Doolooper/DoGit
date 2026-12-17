# DoGit: work for later

Ideas and requests not yet scheduled as a step in [STEPS.md](STEPS.md).
When one is picked up, move it into STEPS.md as a step (or into an existing
step) and remove it here. Smaller leftovers of finished steps stay in each
step's "Still to do" / "Left for later" list in STEPS.md; the ones worth
doing soon are also here.

Suggested order: changed words and line counts in diffs (item 5), then
faster file history (item 2). Before a release, try the app by hand on
Windows and Linux.

## Recommended

### 1. Packaging and updates

The Windows installer is step 27; what is left of it is in that step's
"Left for later".

- macOS: Homebrew is item 4. A real `DoGit.app` (Info.plist, an `.icns` from the sprout icon,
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

### 3. More search

The history search (Ctrl+F: summary, author, hash, branch and tag names)
is step 28, finding text in a diff or blame step 35, whole messages step
36. Not covered yet:

- **More about a commit**: the author's email, a date range, and commits
  that touch a path (`git log -- <path>`, which already backs file
  history).
- **Code changes**: commits that add or remove a string (`git log -S`) or
  match a regex in their diff (`-G`), the slow ones, so cancellable and
  shown as they come.
- Settings: case sensitivity, and whether the box filters or only jumps
  (keeping the whole graph, with the other commits dimmed).
- **In the find bar** of a diff or blame: match case, and whole words.

Measure on the large repositories: time to the first match and to all of
them, and memory, before and after.

### 4. Homebrew for macOS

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

### 5. Better diffs

- **Changed words**: in a removed line and the added line that replaces
  it, mark the words that differ, not only the whole lines.
- **Line counts per file**: +/− beside each file in the list, as the
  diff's header has for the open one. Counting needs the diff of every
  file, so in the background, and measured on a commit with many files.
- **Blame of the working copy**: for the files in Changes, with the lines
  not committed yet shown as such.

### 6. Branches, tags and commits

- **Delete a branch on the remote** (`git push --delete`), after a
  question that names the remote.
- **New branch from the branch window**; now only from a commit's menu.
- **Choose where to push**: the remote and the branch there; now the
  upstream, or Publish when there is none.
- **Annotated tags**: a message field when making a tag.
- **Length of the summary**: a hint in the commit box when the first line
  gets long.
- **Skip** a step of a stopped rebase or cherry-pick (`--skip`), beside
  Continue and Abort.

### 7. Stashes

- A Stash button in the Changes mode.
- New branch from a stash (`git stash branch`).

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
- Choosing the fonts in the settings window, from a list of the installed
  ones; now they are set in `config.toml`.
- macOS: follow the system's "double-click a window's title bar" setting
  (minimise or do nothing) instead of always zooming.
