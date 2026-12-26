# DoGit: where it could go

The long plan, written after step 77 (December 2026). Nothing here is
scheduled. How it fits with the other files:

- [STEPS.md](STEPS.md) is the plan of record: what is built, and what was
  measured. A piece of this file becomes a numbered step there when it is
  picked up, and is removed here.
- [LATER.md](LATER.md) holds smaller, already worked-out items. Where a
  phase below covers one of them, it links to it instead of repeating it.

What is said of the code was checked at step 77. The designs are proposals:
each step starts by trying the part marked **Find out first**.

## The aim

> The Git app where nothing you do can lose work, at any repository size, on
> Windows, macOS and Linux.

DoGit covers most everyday work already. Three things would set it apart:

1. **Safe.** Every action can be taken back, so nobody is afraid of a rebase.
2. **Fast and small.** It stays quick on 250,000 commits, in one small binary.
3. **Honest.** Every write is your own `git`, and Git Commands shows it.

## Overview

Size: S is about one step like those in STEPS.md, M two to four, L five or
more.

| Phase | What it gives | Size | Needs |
|---|---|---|---|
| 1. Undo anything | Ctrl+Z for Git, and discards that can be taken back | L | – |
| 2. Get it to people | Signed installers on three systems, updates | M | Certificates (see Decisions) |
| 3. Conflicts inside DoGit | Resolve without leaving the app | L | – |
| 4. Easy history editing | Reword, split, fix up, move with the mouse | L | Phase 1 |
| 5. Pull requests and CI | See and make them without the browser | M | `gh` or `glab` installed |
| 6. Better reading | Images, LFS, signatures, line history, submodules | L, in small parts | – |
| 7. Very large repositories | First rows in 300 ms | M | – |
| 8. Foundations | Tests, `view.rs`, screen readers, tracking numbers | M, spread out | – |

**Why this order.** Phase 1 makes phases 3 and 4, which are riskier, safe to
use. Phase 2 is early so that people who use DoGit can shape the rest. Phase 8
goes along with the others: each of its parts is done just before the phase
that gains from it.

If only three are done: 1, 2 and 3.

## Rules that stay

- Writes go through the `git` CLI, so config, hooks and credentials apply.
- Work and layout math are in UI-free modules with tests; views only draw.
- No new dependency without its binary size measured.
- Every feature can be reached from the keyboard.
- Nothing asks a question that Undo makes unnecessary. A question stays where
  something cannot be taken back, like a push.

---

## Phase 1: Undo anything

### Today

- "Undo commit" (step 77) takes back the last commit that is not pushed.
- Undo History (step 61) lists the reflog and goes back to an entry with
  `git reset --keep`. It knows only where HEAD was: not deleted branches,
  dropped stashes, or changes that were discarded.
- Discard (`discard.rs`) and a hard reset say "This cannot be undone", and
  that is true.

### 1.1 A journal of what DoGit did

A record per action that changes the repository, kept per repository in its
`.git` folder (`dogit/journal`), so that it survives a restart.

Each record holds what is needed to go back:

- what it was, in words ("Rebase topic onto main"), and when;
- HEAD before and after: the branch, or a commit when detached;
- each ref that was changed, with its id before and after;
- a snapshot of the working copy, when files were changed (1.3).

New modules: `journal.rs` (records, reading and writing them, what undoing
one needs; tested) and `undo_view.rs`.

### 1.2 Undo and redo

Ctrl+Z / ⌘Z and Ctrl+Shift+Z / ⇧⌘Z, in the Repository menu and beside the undo
arrow in the toolbar. The tooltip names what would be undone. In a text field
these keys stay the field's own, as now (`field.rs`).

| Action | Undone by |
|---|---|
| Commit, amend | Back to the commit before, changes staged, message in the box (`reset --soft`) |
| Merge, rebase, pull, cherry-pick, revert, reset | HEAD's branch back to where it was, with `reset --keep`, which refuses to overwrite changes |
| Checkout | Checkout of the branch or commit before |
| Branch or tag made, moved, renamed, deleted | `update-ref` with the expected old value, or the rename back |
| Branch deleted | Also its upstream setting, which is in the config |
| Stash dropped or popped | `git stash store` of the same commit |
| Stage, unstage | The index as it was (a tree from `git write-tree`) |
| Discard | The snapshot (1.3) |

Rules:

- **It only undoes what is still there.** If a ref is not where the action
  left it, something else changed it: DoGit says so and changes nothing. All
  refs are given with the value expected, so that git checks it too.
- **A push cannot be undone.** It is listed as such. A commit that a remote
  branch has (`RepoData::is_pushed`) is only undone after a question, as it
  would need a force push.
- An action made in a terminal is not in the journal. Undo History still shows
  where HEAD went.

### 1.3 Snapshots before anything is lost

Before a discard, a hard reset, or deleting a new file, the files concerned
are saved as git objects: `git add` into a temporary index (`GIT_INDEX_FILE`),
`git write-tree`, and the tree's id in the journal. The user's own index is
not touched. This covers untracked files, which `git stash create` leaves out.

Then the question before a discard is no longer needed. In its place the
status line says "Discarded 3 files" with an Undo button.

Limits, to be said in the README:

- Git removes objects that nothing points to after two weeks by default
  (`gc.pruneExpire`), so that is how long it lasts.
- Files over a set size (50 MB at first) are not saved: there the question
  stays.
- Ignored files are only saved when the action would delete them.

### 1.4 A window for it

Undo History gets two lists: **DoGit's actions** (the journal) and **HEAD**
(the reflog, as now). An action shows the commits and files it changed before
it is undone.

### Find out first

- Whether to keep refs to the snapshots (`refs/dogit/…`). They would survive
  `git gc`, but show in `git log --all` and go along with `git push --mirror`.
  Suggested: no refs, and accept the two weeks.
- What a snapshot costs on a large working copy. Only the files concerned are
  added, so it should follow the size of the discard, not the repository.
- Files with line ending conversion or LFS filters: whether they come back
  byte for byte.

### Done when

- For each row of the table a test does it, undoes it, and compares every ref,
  the index and the files with what they were before; then redoes it.
- A test changes a ref in between, and nothing is touched.
- Discarding 1,000 files takes less than a second longer than now.

---

## Phase 2: Get it to people

LATER.md items 1 and 2 have the details for packaging and Homebrew.

### Today

Windows has an installer, a zip and a winget manifest, built on a version tag
(step 27), but not signed: SmartScreen warns on the first run. macOS and Linux
users have to build from source.

### 2.1 Signed on Windows

The workflow signs already if it is given a certificate. Either buy one, or
use Azure's signing service, which needs its own step in `release.yml`.

### 2.2 `--version`, About and updates

- `dogit --version`, and an About box with the version, git's version and the
  links to the log and the licence.
- "A new version is available": off until chosen, asked at most once a day.
  DoGit has no network code and should not gain any for this. `git ls-remote
  --tags` on DoGit's own repository gives the released versions.
- It links to the download, or names the command (`winget upgrade`,
  `brew upgrade`). DoGit does not replace itself.

### 2.3 macOS

In order: a Homebrew formula in a tap of our own, which builds from source and
needs no signing; then `DoGit.app`, signed and notarized, in a DMG; then a
cask for it.

### 2.4 Linux

An AppImage and a tarball with a `.desktop` file and icons. Flatpak later: its
sandbox makes calling the user's own `git`, SSH agent and credential helper
difficult.

### 2.5 The first five minutes

- With no repository yet, the window offers Open, Clone and New, and folders
  with repositories that it finds next to those opened before.
- If `git` is missing or too old, it says so with the way to install it.
- Screenshots and a short recording in the README.

### Done when

- On a clean machine of each system, DoGit is installed, opened and removed
  without a warning, by following only the README.
- `release.yml` checks each package on its runner, as it does on Windows.

---

## Phase 3: Conflicts inside DoGit

### Today

Changes lists the conflicted files (`conflicts.rs`, `changes/resolve.rs`). For
each: take our or their **whole file**, open the editor or the merge tool, or
mark it resolved. The conflicts themselves cannot be resolved in DoGit.

### 3.1 See them properly

A view with the two sides next to each other and the result below, scrolled
together. The names are of the branches or commits, not "ours" and "theirs",
which swap in a rebase; `conflicts.rs` knows this already.

The three versions come from the index (stages 1, 2 and 3), not from the
markers in the file. Showing what each side changed **from the common
version** is what makes a conflict understandable.

### 3.2 Choose for each conflict

- Take the left one, the right one, both (either order) or neither, with a
  click or a key. Next and previous conflict; "2 of 5 left".
- What only one side changed is already in the result, as git does it.
- Saving writes the file, and marks it resolved when none is left.

### 3.3 Edit the result

The result can be typed in. `field.rs` and `edit.rs` have several lines, undo
and input methods, but are made for a commit message: a file needs drawing
only the lines in view, code colours and line numbers. This is the largest
part of the phase, and useful without it: until then, "Edit" opens the file in
the editor at the conflict.

### 3.4 Fewer conflicts

- **Remember resolutions** (`rerere.enabled`), offered the first time a rebase
  stops on conflicts. When git resolved one from memory, the file says so.
- **Conflicts that are not**: when the two sides differ only in whitespace, or
  added the same lines, a button resolves them all.
- **Say it before**: the question before a merge says which files would
  conflict (`git merge-tree --write-tree`, git 2.38 or newer), without
  touching the working copy.

### 3.5 Other kinds

Deleted on one side and changed on the other; renamed on both; a binary file
or image; a submodule. Each has its own choices in words, and shows both sides
where that is possible.

### Find out first

- Whether a result merged from the three stages is the same as git's own file
  with markers, over many merges of a real repository.

### Done when

- A merge with ten conflicts in three files is finished without leaving
  DoGit and without the mouse.
- Merging again with `git` and the same choices gives the same files.

---

## Phase 4: Easy history editing

### Today

"Interactive rebase from here…" (`rebase_view.rs`, `rebasing.rs`) can pick,
squash, fix up, drop, move and reword. It is a list in a dialog: right for
large changes, slow for "fix the typo in that message".

`rebasing.rs` gives git its list without an editor. The rest of this phase is
built on that.

### 4.1 One commit, from its menu

For commits of the current branch that are not pushed:

- **Edit message…** The box that Amend uses, on any commit.
- **Drop**, **Squash into its parent**, **Move up**, **Move down**.
- **Split…** The commit's diff, with files, hunks and lines to pick for the
  first of the two, as staging works (`partial.rs`), and a message for each.
- **Add what is staged to this commit** (`git commit --fixup`, then a rebase
  with `--autosquash`).

A pushed commit offers the same after a question that says how many commits
would have to be force pushed. Merges in between are kept
(`--rebase-merges`), or it says that it cannot.

### 4.2 Fix up on its own

"Fix up automatically": each staged hunk goes to the commit that last changed
those lines, found by blame among the commits that are not pushed. A list
shows which goes where before anything is done. What fits none stays staged.

### 4.3 Stacked branches

When a branch in the middle of a stack is rebased, the branches on it move
along (`--update-refs`, git 2.38 or newer). The question names them.

### 4.4 With the mouse

- A commit dragged onto another branch's badge: cherry-pick. Onto another
  commit: move it there, or with a key held, squash.
- A branch badge dragged onto another: merge or rebase, asked in a menu.
- What will happen is shown while dragging, and Escape stops it.

### 4.5 Clean up branches

A list of the branches that are merged, or whose remote branch is gone, with
their last commit, to delete together. Squash merges are found by comparing
the patch (`git cherry`, or the diff of the whole branch).

### Done when

- Each is one entry in the journal, so that one Ctrl+Z takes it back.
- Each is tested with a conflict in the middle, and with Abort.
- Changing the message of the tenth commit back takes three actions: menu,
  text, Enter.

---

## Phase 5: Pull requests and CI

### How

Through the user's own `gh` (GitHub) or `glab` (GitLab), if installed, as
writes go through `git`. DoGit then stores no token and needs no HTTP or TLS
library. Without them, only 5.1 is there.

### 5.1 Open on the web (needs nothing)

"Open on GitHub" for a commit, branch, file and lines of a file, and "Copy
link". The address is made from the remote's URL. GitHub, GitLab, Bitbucket
and Azure DevOps to begin with; a pattern in the config for others.

### 5.2 CI on commits

A mark at the commits with a badge and on HEAD: passed, failed, running.
A click lists the checks, and Enter opens one. Read after a push and a fetch,
then now and then while one runs; never for the whole history.

### 5.3 Pull requests

- A list in the branch window: title, author, branch, CI, review.
- Check one out, also from a fork (`gh pr checkout`).
- See its files and diffs in Compare, as against its base.
- Make one after a push: title and text from the commits, draft or not.
- A branch with a pull request says so on its badge.

Writing reviews stays in the browser: it is a large feature of its own, and
the browser is good at it.

### Find out first

- How long `gh` takes to answer, and what it says when it is signed out or the
  repository has several remotes.
- Bitbucket Server: there is no such tool from its maker. Only 5.1 there.

### Done when

- With no network, `gh` missing or signed out, nothing else in DoGit is
  slower or shows an error.

---

## Phase 6: Better reading

Small parts that do not depend on each other. The first ones help the most
people.

### 6.1 History of a few lines

Select lines in a diff or blame (step 75), then "History of these lines"
(`git log -L`): the commits that changed them, each with only that part of its
diff.

### 6.2 Blame from before

In the blame, "Blame before this change" on a line goes to the parent of its
commit, and back again. `blame.ignoreRevsFile` is used by git itself already;
the blame should say that commits are being left out.

### 6.3 Images

Old and new beside each other, or over each other with a slider, with their
size in pixels and bytes. Today it says "Binary file changed." GPUI can draw
images; the formats that are switched on decide what it costs in size.

### 6.4 Git LFS, signed commits and tags

LATER.md items 3 and 4.

### 6.5 Moved code

Lines that were only moved are drawn in a colour of their own, as
`git diff --color-moved` does. A review of a refactoring gets much shorter.

### 6.6 Submodules

- The change of a submodule shows its commits between the two, not only the
  two ids as now.
- Update, initialise, and open it as a repository, with a way back.

### 6.7 Large commits

- A box to filter the files of a commit (left over from step 6).
- "Next file" from the end of a diff, and all files of a commit in one long
  diff.
- Viewed files can be ticked off while comparing.

### 6.8 Smaller

- A drag past the left or right edge scrolls sideways (left over from step
  75).
- Which tag first had a commit (`git describe --contains`).
- Notes (`git notes`) in the details of a commit.
- Who works on what: commits per person and folder over time.

---

## Phase 7: Very large repositories

### Today

On the repository of 252,000 commits: history 0.59 s, graph 85 ms, shown after
748 ms; status about 170 ms (step 8). Memory 182–200 MB on macOS, on a generated
repository of about that size.

### 7.1 First rows in 300 ms

The full load waits for the sort of the whole graph. Show the newest screen of
commits at once, without the graph, and put the full history in its place when
it is there, with the selection and the scroll position kept. (Step 8, item 1.)

### 7.2 Help the repository

Without a commit-graph file the same walk took 5–9 s instead of 0.41 s. When a
large repository has none, offer once:

- `git commit-graph write --reachable`;
- `git maintenance start`, which keeps it that way in the background;
- the file system monitor (`core.fsmonitor`), if status is slow.

Each with what it does and the time measured before and after.

### 7.3 Repositories that are not all there

- **Partial clones** (`--filter=blob:none`): `gix` does not fetch what is
  missing, so diffs need a way through `git`, with progress.
- **Shallow clones**: say where the history ends, with "Fetch more".
- **Sparse checkout**: choose folders from the tree. Status must not list what
  is left out.
- Clone… offers these for a large repository.

### 7.4 Less memory

Measure where the 200 MB go before changing anything. First guesses: author
names and summaries that repeat, and the maps from ids to rows.

### Done when

- First rows within 300 ms and all within 1 s on the 252,000 commits, on
  Windows with a cold cache too.
- Tried on the Linux kernel, with over a million commits, and the numbers put
  in STEPS.md.

---

## Phase 8: Foundations

### 8.1 Smaller files (before phase 3)

`view.rs` has 8,505 lines at step 77: about 3,050 of the app and 5,450 of
tests. Move the tests into files by mode, then History, the toolbar and the
details panel into their own views, as Changes and Stashes are. No behaviour
changes, so the tests say whether it worked.

### 8.2 Faster tests (before phase 1)

`cargo test` takes nearly 3 minutes on Windows. The tests that open a window
take two of them. They make their repositories with many `git` processes,
which are slow to start on Windows. To try: make each kind of repository once
and copy it. First measure how much of the time that is.

Aim: under a minute.

### 8.3 Screen readers

GPUI 0.3 can give elements a role, a label and a state (`role`, `aria_label`,
`aria_selected`). DoGit does not use them yet. In order: buttons and dialogs,
lists and trees, then diffs line by line ("added, line 12"). Tried with
Narrator, VoiceOver and Orca. Contrast is already checked for the themes;
a theme for high contrast would be next to them.

### 8.4 The rest of the keys

LATER.md item 5. And a **command palette**: every action by name, with its key
beside it, using the fuzzy search there is.

### 8.5 Numbers that are kept

- CI reports the binary size only. Also compare it with the last one on
  `main`, and fail above a limit.
- Load time, first diff and memory on a generated repository, as a trend. CI
  machines vary, so this warns and does not fail.
- README says 9.4 MB on Windows; it is 10.7 MB at step 77. Write it at each
  release.

### 8.6 When it goes wrong

- After a crash, the next start offers the log and an issue with the versions
  filled in, for the user to read before sending. Nothing is sent by itself.
- Random sequences of actions on random repositories, compared with what `git`
  says. The journal of phase 1 makes this strong: undo everything, and the
  repository must be as it was at the start.

---

## Left out on purpose

| Not doing | Why |
|---|---|
| Plugins | A promise to keep for years, and it would cost size and speed |
| A full code editor | The editor you have is better; "Open in editor" goes there |
| Writes without `git` | Hooks, credentials and config are why DoGit can be trusted |
| Accounts, telemetry | Nobody asked for them, and the app works without |
| Writing code reviews | Large, and the browser does it well (5.3) |
| Text written by AI | It would need the network and keys. If wanted, a command in the config whose output goes into the commit box is enough |

## Decisions needed

1. **Windows certificate** (2.1): buy one, use Azure's service, or stay
   unsigned.
2. **Apple Developer account** (2.3), paid by the year: needed for a DMG and a
   cask, not for the Homebrew formula.
3. **Discard without a question** (1.3) once it can be undone: suggested yes,
   with a setting to ask as before.
4. **Oldest git that works.** `--update-refs` and `merge-tree --write-tree`
   need 2.38. Suggested: keep working with older ones, without those two.
5. **Hosts to support** (phase 5): GitHub first is suggested.

## First steps

In this order, each a step of its own in STEPS.md:

1. Faster tests (8.2): everything after it gains.
2. The journal, with undo and redo for commit, amend, reset, checkout and
   branches (1.1, 1.2).
3. Snapshots, and discard that can be undone (1.3).
4. Undo for merge, rebase, pull and stashes, and the window (1.2, 1.4).
5. `--version`, the About box and the Homebrew formula (2.2, 2.3).
