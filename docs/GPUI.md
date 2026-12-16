# GPUI experiment

Branch `experiment/gpui`, 2026-12-15. A second front end in `gpui/`, beside
the egui app, to find out what a move to GPUI costs and gives. The egui app
is unchanged.

```sh
cargo run --release --manifest-path gpui/Cargo.toml -- /path/to/some/repo
```

## What is there

- The history with graph, branch and tag badges, author, date and hash.
- Commit details (message, parents that can be clicked, changed files) and
  the highlighted diff of one file.
- Arrow keys, Page Up/Down, Home/End; Cmd/Ctrl+O, R and Q; panels that
  resize; scrollbars; light and dark following the system.

`gpui/` is a crate of its own, so its dependencies and lock file stay out of
the app's. It compiles ten UI-free modules straight from `src/` with
`#[path]`, all unchanged: `badges`, `conflicts`, `diff`, `errlog`,
`file_history`, `git`, `graph`, `highlight`, `stash`, `worktree`.

| File | Purpose |
|---|---|
| `gpui/src/main.rs` | The shared modules, window and menu |
| `gpui/src/view.rs` | The window's state, background jobs, panels and rows; UI tests |
| `gpui/src/parts.rs` | A row's graph, badges, a highlighted line, the scrollbar |
| `gpui/src/theme.rs` | The Light and Dark colours |

## Measured

macOS 27.3, M1 Pro, **Low Power Mode on**, `gpui` 0.3.0 against the egui app
at step 28. Same release profile, four runs each, taking turns; ranges are
lowest to highest. "Large" is a generated repository of 249,995 commits,
"small" is this one (54 commits).

| | GPUI | egui |
|---|---|---|
| Binary | 6,098,928 bytes | 6,575,520 bytes |
| Binary, bare window only | 4,572,592 bytes | 4,111,504 bytes |
| Memory, bare window (one run) | 69 MB | 74 MB |
| Memory, small repository | 62–64 MB | 112–113 MB |
| Memory, large repository | 173–177 MB | 237–240 MB |
| Launch to window on screen, small | 308–342 ms | 352–361 ms |
| Launch to window on screen, large | 315–332 ms | 340–427 ms |
| CPU time, first 5 s, large | 2.04–2.06 s | 2.24–2.27 s |
| CPU time while idle | none | none |
| Crates, macOS / Windows / Linux | 347 / 327 / 500 | 259 / 247 / 333 |

Read the first rows with care: **the GPUI build has only part of the
features**, so its binary, memory and CPU time will grow. The bare windows
are the fair size comparison: GPUI itself costs about 0.46 MB more.

## What was learned

- **The UI-free split works.** No Git or layout code had to change. What
  blocks more sharing is egui's types in four logic modules: `palette.rs`,
  `themes.rs`, `shortcuts.rs` and `nav.rs`. `theme.rs` repeats the colours
  for that reason.
- **No Metal toolchain needed.** With `gpui_platform`'s `runtime_shaders`
  feature macOS compiles the shaders at start, so plain Xcode is enough.
- **UI tests without a screen.** GPUI's `test-support` draws the window in a
  unit test and simulates clicks, keys, wheel and drags. The egui app has
  nothing like it. Run them with `cargo test` in `gpui/`.
- **Ids matter.** GPUI keeps drag state by element id: two resize strips
  with one id moved each other's panel (fixed, and tested).
- `KeyBinding::new` panics on `secondary-…` (Cmd on macOS, Ctrl elsewhere);
  `KeyBinding::load` accepts it.
- `open_window` returns a task in 0.3.0, not the window.
- GPUI has no scrollbars or text fields. The scrollbar here is our own, 50
  lines.

## Not checked

- **Windows and Linux**: nothing was compiled or run there. Linux also
  pulls in the most crates.
- A real mouse wheel or trackpad: the wheel passes in a UI test, but
  simulated screen input did not scroll the window.
- The light theme on screen, scrolling smoothness, input methods and screen
  readers.
- `gpui-component` 1.0.0 (text fields, menus, dialogs): its manifest asks for
  exactly `gpui` 0.3.0, but it was not built, nor its size measured.
- `tray-icon` beside GPUI's event loop.

## What a full move still needs

1. Compile on Windows and Linux in CI, before anything else is ported.
2. Text input: search box, commit message, dialogs. Try `gpui-component` and
   measure it; otherwise write our own from GPUI's `input` example.
3. Take egui's types out of the four modules above, so both front ends share
   them.
4. The rest of the screens: Changes and Stashes modes, conflicts, branch and
   repository windows, search, blame and file history, commit menu and its
   dialogs, fetch/pull/push with progress, settings, themes and accent.
5. The app around the window: tray, single instance, watching `.git`, start
   at sign-in, toolbar in the title bar.
