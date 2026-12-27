# DoGit

A small, fast desktop Git GUI in Rust (`gpui`, `gix` for reads, the
`git` CLI for status and writes), for Windows, macOS and Linux.

- `docs/STEPS.md` is the plan of record: the build steps, what is done and
  left, the file-by-file architecture table and measured numbers. Read it
  before starting a step, and update it with the work (status, what was
  done, new measurements, what is left) in the same commit.
- `docs/UI.md` is the UI design (step 6 and what grew from it); it was drawn
  for the egui front end, which step 29 replaced.
- `docs/GPUI.md` is what was measured and learned about GPUI. Read "What was
  learned" before working on a view.
- `docs/LATER.md` holds unscheduled work; when an item is picked up, move
  it into `docs/STEPS.md` and remove it from `LATER.md`.
- `docs/FEATURES.md` describes every feature, and `docs/CONFIGURATION.md` the
  settings and default shortcuts; keep them in step when one of those
  changes. `README.md` stays short: it only names the main features and links
  to them.
- `CONTRIBUTING.md` is for people who work on DoGit: checks, layout of the
  code, rules. Keep it in step with the rules below.
- `CHANGELOG.md` says what changed for users. Add a line under "Unreleased"
  with the work; at a release, that section gets the version and date.

## Rules

- Keep the UI thin: Git work and layout math go in UI-free modules with
  unit tests; `view.rs`, the `*_view.rs`/`*_picker.rs` files and the other
  views only draw and handle input (see the table in `docs/STEPS.md`).
- Sizes of elements are written with `look::pt`, so that they zoom; painted
  pixels with `look::scaled`.
- Reads use `gix`; status and every write (stage, commit, fetch, checkout)
  go through the `git` CLI so the user's config, hooks and credentials
  apply.
- Dependencies are trimmed on purpose (`default-features = false` for
  `gpui`, `gpui_platform`, `gix`, `tray-icon`, `notify`; `opt-level = "s"`).
  If something does not compile, add only the feature it needs, and note the
  binary size change.
- Size and speed claims are measured, not guessed: compare before and
  after, and write the numbers into `docs/STEPS.md`.
- Platform code (`#[cfg(windows)]`, `#[cfg(target_os = "macos")]`) must
  build cleanly everywhere: code that one system does not use gets
  `#[cfg_attr(not(...), allow(dead_code))]` on that item, not a blanket
  allow. Linux has no tray; `Tray::new` returns `None` there.
- Do not run `cargo fmt`: the code is not in rustfmt's style, and it would
  reformat every file.

## Checking a change

```sh
cargo test
```

```sh
cargo clippy --release --all-targets
```

Both must be clean. The tests of the window need a debug build: with
`--release` they find nothing on the screen. CI (`.github/workflows/ci.yml`) runs them on Windows,
Linux and macOS for every push, with warnings as errors, and reports the
release binary size; code for another system is only compiled there. Git
tests build throwaway repositories with
`worktree::tests_support::{temp_repo, git}`; all tests read `tests/gitconfig`
in place of your global git config.

Timings and a memory breakdown on a large repository (the numbers in
`docs/STEPS.md` come from a 252k-commit one; step 26's from
rust-lang/rust). Set `DOGIT_TEST_FILE` to a path in the repository to add
that file's history, blame and highlighting:

```powershell
$env:DOGIT_TEST_REPO = "D:\path\to\large\repo"; cargo test --release load_real_repo -- --ignored --nocapture
```

```sh
DOGIT_TEST_REPO=/path/to/large/repo cargo test --release load_real_repo -- --ignored --nocapture
```

Windows releases: `.github/workflows/release.yml` builds the installer
(`packaging/windows/`), checks it on the runner and, on a `vX.Y.Z` tag
matching Cargo.toml's version, publishes the GitHub Release and the winget
pull request (step 27 in `docs/STEPS.md`).

App memory: private working set in Task Manager (Windows) or the Memory
column of Activity Monitor (macOS), after opening the same repository each
time.

Binary size on macOS: `stat -f %z target/release/dogit`.
