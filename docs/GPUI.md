# GPUI experiment

Branch `experiment/gpui`, 2026-12-15. A second front end in `gpui/`, beside
the egui app, to find out what a move to GPUI costs and gives. The egui app
works as before, but for two faults in `src/remote.rs` found here (below);
some of its code moved to new files, so that the rest can be shared
(`actions.rs`, `presets.rs`, `dock.rs`, `key_input.rs`).

```sh
cargo run --release --manifest-path gpui/Cargo.toml -- /path/to/some/repo
```

## What is there

- The history with graph, branch and tag badges, author, date and hash.
- Commit details (message, parents that can be clicked, the changed files as
  a folder tree) and the highlighted diff of one file. Tab goes from the
  history to the tree and back, as a click does; an outline shows when the
  keys are there. A long message scrolls by itself in the upper half, where
  the egui app has "Show more".
- Search in the history (Cmd/Ctrl+F), as in the egui app: matches marked,
  Enter and Shift+Enter to step, Esc to close.
- File history and blame, as in the egui app: right-click a file in a
  commit or in Changes. The history shows only the commits that changed it,
  across renames, with the file open in each; Esc goes back. Diff | Blame
  switches the panel; a click on a line's commit goes there, to the same
  file. Two things differ: the history of a file asked for in Changes
  follows HEAD after a commit, and blame starts 120 ms after a commit is
  selected, so that holding an arrow key does not start one `git blame` per
  commit.
- The right-click menu of a commit, as in the egui app: copy its hash or
  message, check it out, put a branch or tag on it, cherry-pick or revert
  it, reset the branch to it (the three kinds are in the menu itself, not a
  menu of their own). A name is checked as it is typed; a checkout and a
  reset ask first. The toolbar says what was done; why git refused is in a
  bar below it.
- The repository window (Cmd/Ctrl+O, the repository button, and by itself
  when there is nothing to open), as in the egui app: pinned and recent
  repositories with their branches, search, a typed path, Add… with the
  system's dialog, pin (Cmd/Ctrl+P) and remove (Delete). It starts with the
  path given, the current folder, or the last repository opened.
- The branch window (Cmd/Ctrl+B, the branch button, or a row's `+N`), as in
  the egui app: branches and tags as a folding tree, fuzzy search, checkout
  (a tag asks first) and Show in history. After a checkout the history
  selects the new HEAD.
- Fetch, pull and push (Shift+Cmd/Ctrl+F, L, P, or the toolbar), as in the
  egui app: the commits behind and ahead on the buttons, Publish for a
  branch without an upstream, git's progress with Cancel. Why one failed is
  shown in full in a bar under the toolbar until it is dismissed. Staging,
  commits and checkouts wait for a pull or a publish, not for a fetch or a
  push; no other repository opens meanwhile.
- Changes (Cmd/Ctrl+2): unstaged and staged files as folder trees, staging
  by button, double click or Space, stage and unstage all, the diff of the
  selected file, and committing (Cmd/Ctrl+Enter). The status is read again
  after each action and when the window comes to the front.
- Conflicts, in a box above the file lists as in the egui app: what is in
  progress, Continue and Abort (which asks first), and each conflicted file
  with a Resolve menu (button, right click or Space): mark resolved, ours,
  theirs, open in the editor or merge tool. While a merge is in progress,
  Stage all and Unstage all touch only the listed files: the plain
  `git add -A` and `git reset` would mark conflicts resolved and forget the
  merge.
- Stashes (Cmd/Ctrl+3): the list, a stash's files as a folder tree and
  their diffs; stashing from a dialog (message, and what to take: Up/Down
  or a click), Apply, Pop, and Drop, which asks first, by button or
  right click. The list is read again after each command, on reload, and
  when the window comes to the front.
- Commits, checkouts, branches, stashes and `git add` made in a terminal or
  editor show by themselves (`watch.rs`, as in the egui app), once `.git` has
  been quiet for 0.3 s and no git command runs here. The history stays on the
  commits being read when new ones arrive above them, also in a search; at
  its start it shows the new ones. If such a reload fails, what is shown
  stays. Changed files that are not staged still show when the window comes
  to the front.
- Settings (the gear in the toolbar, or Cmd/Ctrl+,): System, Light or Dark;
  the egui app's theme presets (Light and Paper, Dark and Dim); its eight
  accents, the theme's own, and any colour from the config file; Edit config
  file and Open log folder. The menu stays open while colours are tried, by
  mouse or arrow keys. The macOS title bar follows. All of it is kept in the
  egui app's `config.toml`, which is read again when the window comes to the
  front and before each change; a number on the gear counts its problems.
  Failed git commands and crashes go to the same `dogit.log`.
- The egui app's 21 shortcuts with its default keys, changed by `[keys]`:
  several keys for an action or none, and different ones for staging and
  unstaging. Plain keys are text while typing. The menu bar, tooltips and the
  Commit button show the keys in use. F1 (also in the settings menu) lists
  them all, with the fixed keys and the problems of the config file. A media
  or browser key, which GPUI does not report, is such a problem.
- Zoom (Cmd/Ctrl+=, - and 0), 0.5 to 3.0 and kept in the config. Everything
  scales, dialogs and painted graph too; lists stay at the row they show,
  and panels grow to at most 60% of the window's width.
- `ui_font` and `code_font`, by the name of an installed font (in any case)
  or a font file, and `code_size`. One that cannot be used is named among the
  problems. Rows and columns of code grow with a larger `code_size`.
- "Current branch only" (Shift+Cmd/Ctrl+B, or an icon beside the modes): the checked-out branch as a
  single line, each merge as one row (`git log --first-parent`), with its
  share of the commits in the toolbar. A search looks in that line alone; a
  file's history does not, as in the egui app. Switching keeps the selected
  commit, or takes HEAD when the line does not have it. Going to a commit of
  another branch (the branch window, a parent) switches it off; the egui app
  leaves it on, and the commit out of sight. Not kept in the config.
- The egui app's icons in the toolbar, with the counts beside them; what a
  button does, its count in words and its shortcut are in its tooltip. Every
  other button that is not plain has a tooltip too. A name that is cut off
  (summary, author, path, branch) shows the whole when the mouse rests on it,
  one that fits shows nothing; a badge and `+N` always say their full names.
- The menu bar icon (macOS) or tray icon (Windows) of the egui app, with its
  menu: Show DoGit, Open recent, Fetch, Quit. The first time the window is
  closed, DoGit asks whether to keep running there (Esc keeps the window);
  the answer is `close_to_tray` in the config, and "When closed" in the
  settings menu changes it: Ask, Keep running or Quit, where the egui app has
  a checkbox that cannot go back to asking. While hidden it is not in the
  Dock; Finder, Spotlight and the Dock bring it back.
- Single instance: a later launch hands its repository to the running copy,
  which comes forward and opens it (not during a fetch, pull or push, and not
  if it is open already). For a folder without a repository, the repository
  window opens and says so. **The two apps do not answer each other**: this
  one has its `instance.txt` in the folder `gpui/` of the settings, so both
  can run side by side while they are compared. A full move would drop that.
- Start at sign-in, hidden in the menu bar or tray (`--hidden`): "Open at
  login" (macOS) or "Start with Windows" in the settings menu, as in the egui
  app and with a system entry of its own (`io.github.doolooper.dogit-gpui`),
  or each app would point the other's at itself when it starts.
- On macOS the toolbar is the title bar, as in the egui app: it starts after
  the close, minimise and zoom buttons, which stay in its middle at every
  zoom, its empty part moves the window, and a double click there does what
  the system is set to. In full screen it starts at the left edge. The
  smallest window is 74 px wider there (834), the room those buttons take.
  Windows and Linux keep the system's title bar.
- Arrow keys, Page Up/Down, Home/End, by the egui app's rules (`nav.rs`):
  in the folder trees Right opens a folder or goes into it, and Left closes
  it or goes to the folder around. Panels that resize; scrollbars.

`gpui/` is a crate of its own, so its dependencies and lock file stay out of
the app's. It compiles twenty-eight UI-free modules straight from `src/` with
`#[path]`: `actions`, `autostart`, `badges`, `branches`, `commit_ops`, `config`,
`conflicts`, `diff`, `errlog`, `file_history`, `file_tree`, `fuzzy`, `git`, `graph`, `highlight`, `instance`,
`key_names`, `nav`, `palette`, `presets`, `remote`, `repos`, `search`, `shortcuts`, `stash`, `tray`, `watch`, `worktree`.

Both apps keep the list of repositories in the same `repos.txt`. This one
reads it again before each change; the egui app only reads it at start, so if
both run, what the egui app writes last wins.

| File | Purpose |
|---|---|
| `gpui/src/main.rs` | The shared modules and the window |
| `gpui/src/keys.rs` | The shortcuts, those of the config and the fixed ones, as GPUI's bindings; the menu bar |
| `gpui/src/icons.rs` | The icons (`gpui/assets/icons/`, Phosphor outlines) and reading them; the signs of ⌘ and the other modifiers, for `shortcuts.rs` |
| `gpui/src/look.rs` | Zoom, code size and the fonts in use; `pt` for every size of an element |
| `gpui/src/fonts.rs` | Finding the fonts of the config, and the name in a font file |
| `gpui/src/view.rs` | The window: toolbar, History mode, search, background jobs; UI tests |
| `gpui/src/repo_picker.rs` | The repository window |
| `gpui/src/branch_picker.rs` | The branch window |
| `gpui/src/remote_view.rs` | Fetch, pull and push in the toolbar |
| `gpui/src/picker.rs` | What those two share: rows, list height, footer |
| `gpui/src/changes.rs` | The Changes mode |
| `gpui/src/changes/resolve.rs` | Its conflicts box, Resolve menu and Abort question |
| `gpui/src/files.rs` | The changed files of a commit or a stash as a folder tree: rows, closed folders, the cursor |
| `gpui/src/stashes.rs` | The Stashes mode and its dialogs |
| `gpui/src/diff_view.rs` | The diff panel, used by all modes |
| `gpui/src/blame_view.rs` | The lines of a blame, in the same panel |
| `gpui/src/file_menu.rs` | The right-click menu of a file |
| `gpui/src/commit_menu.rs` | The right-click menu of a commit and its dialogs |
| `gpui/src/edit.rs` | A text field's text: cursor, selection, undo, input method offsets (UI-free) |
| `gpui/src/field.rs` | The text field, one line or several |
| `gpui/src/parts.rs` | A row's graph, badges, marked and highlighted text, text that is cut off, icons, buttons, dialogs, menus, tooltips, resize strips, the scrollbar |
| `gpui/src/closing.rs` | What closing the window does: the question, hiding and showing; the tray's icon as pixels |
| `gpui/src/title_bar.rs` | Where the macOS window buttons go in the toolbar, and the room for them (UI-free) |
| `gpui/src/settings.rs` | The config: applying it, and the settings menu |
| `gpui/src/shortcut_list.rs` | The Keyboard shortcuts window |
| `gpui/src/theme.rs` | The presets of `palette.rs` for GPUI, the accent, and which are shown; contrast tests |

## Measured

macOS 27.3, M1 Pro, **Low Power Mode on**, `gpui` 0.3.0 against the egui app
at step 28. Same release profile, four runs each, taking turns; ranges are
lowest to highest. "Large" is a generated repository of 249,989 commits,
"small" is this one (55 commits). Memory, start and CPU are from before the
Stashes mode and everything added after it; the binary is with all of it.

| | GPUI | egui |
|---|---|---|
| Binary | 7,534,080 bytes | 6,575,520 bytes |
| Binary, Windows (CI) | 9,338,880 bytes | 7,485,952 bytes |
| Binary, Linux (CI) | 18,271,616 bytes | 11,319,160 bytes |
| Binary, bare window only | 4,572,592 bytes | 4,111,504 bytes |
| Memory, bare window (one run) | 69 MB | 74 MB |
| Memory, small repository | 63–71 MB | 110–140 MB |
| Memory, large repository | 172–175 MB | 219–239 MB |
| Launch to window on screen, small | 311–350 ms (first run 676) | 331–355 ms |
| Launch to window on screen, large | 300–358 ms | 321–339 ms |
| CPU time, first 5 s, large | 2.03–2.09 s | 2.19–2.21 s |
| CPU time while idle | none | none |
| Crates, macOS / Windows / Linux | 355 / 335 / 506 | 259 / 247 / 333 |

Read the first rows with care: **the GPUI build has only part of the
features**, so its binary, memory and CPU time will grow. The bare windows
are the fair size comparison: GPUI itself costs about 0.46 MB more.

Search, text fields, Changes and committing added 315,600 bytes to the GPUI
build (from 6,098,928), the Stashes mode 116,144, resolving conflicts 49,712,
the branch window 132,560, the repository window 66,448, file history and
blame 66,400, fetch, pull and push 66,384, and the menus of commits and
stashes 49,888; none of them a new crate. Watching the repository added
51,712, with `notify` (the version and features of the egui app; four new
crates on macOS). Settings, themes and the accent added 66,480; shortcuts, zoom and
fonts 82,976, with no new crate. Icons and tooltips added 49,568 (they cost
the egui app 2,688, which had an icon font already), and the current branch
alone 16,576. The tray, closing to it and single instance added 238,352, with
four new crates on macOS (`tray-icon`, `muda`, `dpi`, `keyboard-types`); they
cost the egui app 171,840 (steps 12 and 13). Start at sign-in added 16,560,
and the toolbar in the title bar with the closing from full screen 16,592.
The file tree of a commit added 33,184.
The GPUI build is now the larger one, with
fewer features.

Fonts from the config, on this repository, five runs each: the window is on
screen after 314–365 ms with two of them and 327–355 ms with a name that is
not installed (all fonts are then listed), against 304–315 ms without. They
are looked up beside the UI thread, so the first frames can still be in the
built-in font.

The current branch alone takes 37–39 ms to work out in a generated repository
of 249,995 commits, 166,747 of them on it, beside the UI thread.

With the tray, on a repository of one commit, three runs each: the window is
on screen after 301–322 ms and takes 62 MB, against 289–617 ms and 109 MB for
the egui app. A later launch hands over and exits in 11 ms. Hidden in the
menu bar, DoGit took 0.02 s of CPU in 10 s. Started hidden it takes 43 MB
until the window is shown, and 0.01 s in 10 s.

Watching, with the release build: nothing is read or drawn while nothing
changes (0.01 s of CPU in 15 s). 30 commits made at once are one reload. In
the large repository a commit made in a terminal shows 394–414 ms later, 300
of them the wait for quiet, and takes 0.12–0.14 s of CPU.

"CPU time while idle" was none in six of eight GPUI runs; the first two,
right after a build, used 0.1–0.3 s in four seconds, not looked into.

## What was learned

- **The UI-free split works.** No Git or layout code had to change for GPUI;
  two faults in `remote.rs` came up in tests here and are fixed for both
  apps. Cancel stopped `git pull` but not the `git fetch` it had started, and
  then waited for that: 8 s in a test, until the server hung up. And a pull
  that conflicted did not name the files, which git says on stdout. Where
  egui's types were in logic modules, they are out now: `palette.rs` has the
  colours as plain numbers, which `themes.rs` (egui) and `theme.rs` (GPUI)
  make their own; `nav.rs` has the rules for the arrow keys, and
  `shortcuts.rs` the actions' keys, while reading egui's key events is in
  `key_input.rs`. Both apps also share the stepping over headers and the
  contrast rules of the tests. Neither binary changed by a byte, and the
  colours stayed the same: compared in every egui preset with four accents,
  and in 81 drawn GPUI screens. Only the panels and text of Light and Dark
  are in both places, since egui brings its own.
- **Zoom is a habit, not a switch.** GPUI scales `rems` only
  (`Window::set_rem_size`), never `px`, so every size of an element is
  written with `look::pt`. What is painted, or worked out from the mouse or a
  scroll position, is in real pixels and needs `look::scaled`. A `px(…)` in a
  style is a fault that shows only when zoomed.
- **An unknown font is silent.** GPUI takes another one. `fonts.rs` compares
  what it got with what a made-up name gets, to tell the user. A font file is
  used by the family name inside it, which GPUI does not tell: hence our own
  reader of that name (no crate).
- **`svg()` is dear.** Icons drawn with it made the binary 595,888 bytes
  larger: nothing else uses GPUI's SVG renderer, so the linker had left it
  out. The same outlines painted as paths (`parts::icon`) look the same and
  came to 49,568 with all the tooltips. The icon font of the egui app cannot
  be used: on macOS GPUI loads no font without an "m".
- **Text knows whether it was cut.** `StyledText::layout()` has the text as
  it was drawn, so a tooltip can show the whole only when it differs
  (`parts::cut`).
- **Shift with a symbol** comes as the symbol alone on macOS (`cmd-+`, not
  `cmd-shift-=`), so `keys.rs` binds both ways of saying it, for a US
  keyboard.
- **No Metal toolchain needed.** With `gpui_platform`'s `runtime_shaders`
  feature macOS compiles the shaders at start, so plain Xcode is enough.
- **UI tests without a screen.** GPUI's `test-support` draws the window in a
  unit test and simulates clicks, keys, wheel and drags. The egui app has
  nothing like it. Run them with `cargo test` in `gpui/`.
- **Pictures without a screen.** On macOS the same tests can draw with the
  real fonts and GPU into PNG files, in both themes:
  `DOGIT_TEST_REPO=<repo> DOGIT_SHOTS=<folder> cargo test draw_screens -- --ignored`.
- **`gpui-component` is too big for us.** A bare window with one of its
  text inputs is 10,711,984 bytes, 6.1 MB over the bare window. Our own field
  (`edit.rs`, `field.rs`, started from GPUI's `input` example) is about 800
  lines with its tests, and covers search and commit messages.
- Scrolling a larger repository by hand was fine.
- **Focus can vanish.** When the focused element is no longer drawn, no
  shortcut works until a click; `cx.on_focus_lost` puts it back (tested).
- **A press also moves the focus.** A menu opened by a mouse press takes the
  keyboard, and then the list under the mouse takes it back, unless the
  handler calls `window.prevent_default()`. The Resolve menu had this fault
  when opened by a right click (fixed, and tested).
- **GPUI has no themes, and few limits on them.** It ships no colours of its
  own: a theme is whatever table we draw with, so another preset is another
  table, for either app. What it has and egui's `Visuals` do not: a window
  that is see-through or blurs what is behind it
  (`WindowBackgroundAppearance`; Mica on Windows 11), gradients and patterns
  as backgrounds, and any corner, border or shadow on any element. On macOS
  it also sets the title bar light or dark (`App::set_window_appearance`,
  used here). `gpui-component` has a theme format in JSON and one light and
  one dark theme built in, but see its size above. None of the extras is
  used yet.
- **Ids matter.** GPUI keeps drag state by element id: two resize strips
  with one id moved each other's panel (fixed, and tested).
- `KeyBinding::new` panics on `secondary-…` (Cmd on macOS, Ctrl elsewhere);
  `KeyBinding::load` accepts it.
- `open_window` returns a task in 0.3.0, not the window.
- GPUI has no scrollbars or text fields. The scrollbar here is our own, 50
  lines.
- **A dialog or a menu is about 30 lines.** A `deferred` box over the window that
  blocks the mouse, with a key context (`Dialog`) that the window's
  shortcuts are bound not to work in (tested).
- **Key contexts can follow the state.** The search box adds `Empty` to its
  context when it holds no text, and Left, Right, Home and End are bound to
  the branch tree only there. Of two bindings equally deep, the one added
  later wins.

- **Hiding is for the whole app.** GPUI has no call to hide one window, only
  `cx.hide()`, which its Windows part leaves out. On macOS that and
  `set_activation_policy` (leaving the Dock) are enough, and
  `Application::on_reopen` replaces the method that the egui app adds to
  winit's delegate by hand. On Windows `closing.rs` calls `ShowWindowAsync`
  itself.
- **The window buttons can be moved.** `set_traffic_light_position` puts them
  in the middle of the toolbar, where the egui app moves its toolbar to them.
  The empty part of the toolbar calls `start_window_move`; a button in it
  needs `block_mouse_except_scroll`, or pressing it would do so too.
- **macOS does not hide an app in full screen**, and forgets a `cx.hide()`
  that comes while the window moves out of it. Closing to the menu bar from
  there left the window standing, without a Dock icon. `closing.rs` now leaves
  full screen first and asks until that is over; the window comes back in its
  normal size. (Not tried in the egui app.)
- **A hidden start needs no tricks.** A window opened with `show: false`
  stays out of sight and is not painted, where eframe shows it and has to be
  told twice to hide it. GPUI's "headless" start is, on macOS, only a start
  outside the Dock.
- **`tray-icon` works beside GPUI's event loop** on macOS. Made in `run`'s
  callback, its clicks come on other threads and wake the window over a
  channel. `tray.rs` is shared, now that it takes what to wake and how to read
  a PNG as arguments (the egui binary stayed at 6,575,520 bytes).
- **A covered window is not redrawn** on macOS until it shows again, so a
  picture of it can be out of date while the app is right.
- **Tests allow no other threads.** GPUI's test runner fails a test that is
  woken from a thread of its own, as the watcher's is. The window's side of it
  (`DoGit::follow`) takes what it waits for as arguments, so the tests bring
  their own; the real watcher was run in the app, on a throwaway repository.

## Why the Linux binary is so large

Measured 2026-12-16 in Docker on the same Mac (Ubuntu 24.04, ARM, Rust
1.100.1), so it is compared with macOS on the same kind of processor: the
GPUI app is 16,656,760 bytes there and 7,534,080 on macOS, the egui app
9,853,688 and 6,575,520. Code by crate, from the symbols of a build that
keeps them (a generic function counts for the first crate in its name that
is not the standard library):

| More than on macOS | Bytes |
|---|---|
| Graphics: `wgpu` for Vulkan and OpenGL, with the shader compiler `naga` (860,004) | 1,982,316 |
| D-Bus: keyring, notifications, file dialogs, power, accessibility; `zbus` alone 966,480 | 1,990,668 |
| Windows and input: Wayland, X11, GPUI's Linux part | 984,192 |
| Text: `cosmic-text`, `swash`, more versions of `harfrust`, `skrifa`, `read-fonts` | 814,260 |
| The rest (the app, `gpui`, `gix`, std), less what only macOS has | -28,468 |
| **All code** | **5,742,968** |

About 3.4 MB more is not code: unwind tables 1.3 MB, constants and other
read-only data 1.2 MB, relocations (addresses set at start) 1.0 MB. macOS has
the graphics, text, windows and services in the system, and packs the tables.

GPUI brings in two versions of `zbus` and `ashpd`, as its keyring crate
(`oo7`) and `notify-rust` use newer ones. DoGit does not use the keyring. None
of this, nor OpenGL, can be turned off with a feature; X11 or Wayland can.

What can be changed here, each on its own and then together; every file was
started, without a display:

| Change | GPUI | Saves | egui | Saves |
|---|---|---|---|---|
| As it is | 16,656,760 | | 9,853,688 | |
| `lld` as the linker | 16,613,248 | 43,512 | 9,848,320 | 5,368 |
| `lld`, `--icf=all` (one copy of equal functions) | 16,346,240 | 310,520 | 9,719,424 | 134,264 |
| `lld`, `-z pack-relative-relocs` | 15,663,560 | 993,200 | 9,394,888 | 458,800 |
| `-C force-unwind-tables=no` | 16,198,008 | 458,752 | 9,657,080 | 196,608 |
| The last three together | 14,982,472 | 1,674,288 | not built | |
| X11 only | 15,869,880 | 786,880 | | |
| Wayland only | 16,066,904 | 589,856 | | |

Packed relocations are the one to take for a Linux release: they change
nothing in the program and need glibc 2.36, where a build on Ubuntu 24.04
needs 2.39 already. GNU ld 2.42 ignores the option on ARM, and `lld`'s other
spelling, `--pack-dyn-relocs=relr`, makes a file that glibc refuses to start.
Nothing is changed yet. Much more than this would have to come from GPUI:
the keyring and notifications as features, and one version of each crate.

## CI

`ci.yml` has a job for `gpui/` on Windows, Linux and macOS: the tests, clippy
and the binary size, with warnings as errors. Linux needs
`libxkbcommon-x11-dev`, `libxcb1-dev` and `libfontconfig-dev` on top of the
egui app's packages. The first runs found one fault in the app, a call that
GPUI has on macOS only (placing the window buttons), and two in the tests:
helpers that only macOS uses, and `\\?\` paths in a list of repositories.

## Not checked

- **Windows and Linux** by hand: CI builds the app there and runs its tests,
  but nobody has seen its window, tray or fonts on either.
- The text field by hand: typing, selecting and the clipboard pass in UI
  tests, with simulated keys. Input methods (Japanese, accents by long press)
  are written for, but were not tried.
- Screen readers.
- Fetch, pull and push with a real server and credentials: the tests use
  local repositories.
- The tray's Open recent and Fetch by hand (Quit was used; their code has the
  same way in as a later launch, which was tried). Hiding the window, its
  return and the tray on Windows, where they were only compiled.
- A real sign-in. The entry was written, checked by `plutil` and removed from
  the settings menu, and its command was run from `/` with almost no
  environment, as the system would.
- The shortcuts with a real keyboard, above all symbols on layouts other than
  US: the tests send the keys as GPUI would name them.

## What a full move still needs

1. Try it by hand on Windows and Linux.
2. A decision on one DoGit: the two apps now have an `instance.txt` and a
   sign-in entry each.
