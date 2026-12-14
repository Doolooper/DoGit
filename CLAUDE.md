# DoGit

A small, fast desktop Git GUI in Rust (`eframe`/`egui` on glow, `gix` for
reads, the `git` CLI for status and writes).

- `docs/STEPS.md` is the plan of record: the build steps, what is done and
  left, the file-by-file architecture table and measured numbers. Read it
  before starting a step, and update it with the work (status, what was
  done, new measurements, what is left) in the same commit.
- `docs/UI.md` is the UI design that step 6 follows.
- `docs/LATER.md` holds unscheduled work; when an item is picked up, move
  it into `docs/STEPS.md` and remove it from `LATER.md`.

## Rules

- Keep the UI thin: Git work and layout math go in UI-free modules with
  unit tests; `app.rs` and the `*_view.rs`/`*_picker.rs` files only draw
  and handle input (see the table in `docs/STEPS.md`).
- Reads use `gix`; status and every write (stage, commit, fetch, checkout)
  go through the `git` CLI so the user's config, hooks and credentials
  apply.
- Dependencies are trimmed on purpose (`default-features = false` for
  `eframe` and `gix`, `opt-level = "s"`). If something does not compile,
  add only the feature it needs, and note the binary size change.
- Size and speed claims are measured, not guessed: compare before and
  after, and write the numbers into `docs/STEPS.md`.

## Checking a change

```powershell
cargo test --release
```

```powershell
cargo clippy --release --all-targets
```

Both must be clean. Git tests build throwaway repositories with
`worktree::tests_support::{temp_repo, git}`.

Timings and a memory breakdown on a large repository (the numbers in
`docs/STEPS.md` come from a 252k-commit one):

```powershell
$env:DOGIT_TEST_REPO = "D:\path\to\large\repo"; cargo test --release load_real_repo -- --ignored --nocapture
```

App memory: private working set in Task Manager after opening the same
repository each time.
