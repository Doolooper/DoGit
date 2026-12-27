# Contributing

Bug reports, ideas and pull requests are welcome.

## Reporting a problem

Open an [issue](https://github.com/Doolooper/DoGit/issues) with what you did,
what happened, your system and the DoGit version (or commit, if you built it).
**Show log** in the settings menu lists what went wrong, with Copy; look it
over before you post it, as it can hold paths and names from your
repositories.

## Getting started

[Building](README.md#building) in the README has what you need on each
system. To run your copy on a repository:

```sh
cargo run --release -- /path/to/repo
```

If DoGit is already running, quit it first (also from the tray or menu bar):
otherwise that copy comes forward and opens the repository instead of yours.

## Checking a change

```sh
cargo test
```

```sh
cargo clippy --release --all-targets
```

Both must be clean. Run the tests without `--release`: those of the window
need a debug build.

[CI](.github/workflows/ci.yml) runs the tests and clippy on each of the three
systems, Windows, Linux and macOS, for every pull request and every push to
`main`. Warnings count as errors there. It also reports the size of the
release binary.

## How the code is laid out

Git work and layout math live in UI-free modules with unit tests; the views
only draw and handle input. The
[table in docs/STEPS.md](docs/STEPS.md#architecture-rule-keep-the-ui-thin)
says which file does what.

- Reads use `gix`. Status and every write (stage, commit, fetch, checkout) go
  through the `git` CLI, so that the user's config, hooks and credentials
  apply.
- Dependencies are trimmed on purpose to keep the binary small. If you need a
  new one, or a feature of one, say how much the binary grows.
- Claims about size and speed are measured, before and after.
- Code for one system must still build cleanly on the others.
- Do not run `cargo fmt`: the code is not in rustfmt's style, and it would
  reformat every file.

## With a change

- Add tests for new Git or layout logic.
- Add a line under "Unreleased" in [CHANGELOG.md](CHANGELOG.md) if people who
  use DoGit will notice it.
- Keep [docs/FEATURES.md](docs/FEATURES.md) and
  [docs/CONFIGURATION.md](docs/CONFIGURATION.md) in step when a feature, a
  setting or a shortcut changes.
- Note the work in [docs/STEPS.md](docs/STEPS.md): what was done, what was
  measured and what is left.

## The other documents

- [docs/STEPS.md](docs/STEPS.md): the build steps, the architecture and
  measured numbers.
- [docs/UI.md](docs/UI.md): the UI design.
- [docs/GPUI.md](docs/GPUI.md): what was measured and learned about GPUI, the
  UI framework. Read "What was learned" before working on a view.
- [docs/LATER.md](docs/LATER.md): ideas not yet scheduled.
- [docs/FUTURE.md](docs/FUTURE.md): the long plan, in phases.
