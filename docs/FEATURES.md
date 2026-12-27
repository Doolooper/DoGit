# Features

Everything DoGit does, in detail. The [README](../README.md) has the short
version; settings and shortcuts are in [CONFIGURATION.md](CONFIGURATION.md).

- [History](#history): [search](#search), [undo history](#undo-history),
  [compare](#compare), [bisect](#bisect),
  [file history and blame](#file-history-and-blame)
- [Diffs](#diffs): [views](#views), [colours and marks](#colours-and-marks),
  [find](#find-in-a-diff-or-blame), [copy text](#copy-text),
  [diff tool](#diff-tool)
- [Changes](#changes): [staging](#staging), [committing](#committing),
  [discard](#discard), [ignore](#ignore), [conflicts](#conflicts),
  [stashes](#stashes), [patches](#patches)
- [Branches](#branches): [branch window](#branch-window),
  [merge and rebase](#merge-and-rebase),
  [interactive rebase](#interactive-rebase)
- [Remotes](#remotes): [fetch, pull and push](#fetch-pull-and-push),
  [auto-fetch](#auto-fetch), [the list of remotes](#the-list-of-remotes)
- [Repositories](#repositories): [worktrees](#worktrees)
- [The app](#the-app): [window and tray](#window-and-tray),
  [keyboard](#keyboard), [look](#look), [Git commands](#git-commands),
  [error log](#error-log)

## History

The history is a commit graph with branch and tag badges, virtualized so
that repositories with hundreds of thousands of commits scroll smoothly.
"Current branch only" (⇧⌘B / Ctrl+Shift+B) leaves the other branches out. A
selected commit shows its details, the changed files as a folder tree, and a
diff for each file.

Right-click a commit to:

- copy its hash or message;
- check it out;
- put a branch or tag on it (a tag with a message is an annotated one);
- cherry-pick or revert it;
- merge it into the current branch, or rebase the current branch onto it;
- rebase the commits after it [interactively](#interactive-rebase);
- reset the current branch to it.

"Undo commit" takes back the last commit while no remote branch has it: its
changes stay staged, and its message goes back to the commit box.

### Search

⌘F / Ctrl+F filters the history as you type, by summary, author, hash, branch
or tag, with the matches highlighted. A word that is nowhere is looked for by
its letters: "tlbr" finds "toolbar". Enter and Shift+Enter go through the
matches; Esc shows the whole history again at the commit you found. A branch
or tag whose name matches has the match marked in its badge.

Filters go among the words; quote a value with spaces:

| Filter | Finds commits |
|---|---|
| `author:` | by a name or email |
| `after:`, `before:` | by date: `2024`, `2024-03` or `2024-03-15` |
| `path:` | that changed a file or folder |
| `code:` | that add or remove a text in their changes, as `git log -S` |
| `regex:` | that add or remove a line a regular expression matches, as `git log -G` |

`code:` and `regex:` show their commits as they are found. A list under the
box offers the filters, then authors, files and dates: Tab or a click takes
one.

- **Full messages** looks in the whole commit messages, not only their first
  line.
- **Match case** finds only what is typed in its case.
- **Only matches**, switched off, keeps the whole history and dims the other
  commits; Enter goes from match to match.

### Undo history

The toolbar's undo arrow (⇧⌘H / Ctrl+Shift+H, or Repository → Undo History…)
lists where HEAD has been, newest first (`git reflog`): commits, resets,
rebases, amends, checkouts. Go back to one (R, `git reset --keep`, which keeps
uncommitted changes), keep one that no branch has on a new branch (B), or show
it in the history (Enter).

### Compare

Right-click a commit and pick "Compare with the current commit", or "Choose
for comparing" and then "Compare with the chosen commit" on another, to see
the files and diffs between the two. In the branch window, "Compare with the
current branch" shows what a branch has that the current one has not (`git
diff main...topic`). Swap turns it round, Esc goes back.

### Bisect

Right-click a commit where something is broken, Bisect: mark bad, then one
from before it broke, Bisect: mark good. Git checks out the commit halfway
between. A bar above the history says which and how many are left, with Good,
Bad and Skip for it, until it names the first bad commit (Show selects it).
The marked commits have badges. Stop (or Done) goes back to what was checked
out (`git bisect reset`).

### File history and blame

Right-click a file for its history across renames, or a folder for the commits
that changed a file in it.

The Diff | Blame switch shows who last changed each line, and clicking a
line's commit goes there. In Changes it blames the working copy, with the
lines not committed yet marked. Tab goes into the blame's lines, Up and Down
move, and Enter goes to the line's commit.

## Diffs

Every file in a list shows how many lines it adds and removes.

### Views

Four switches above a diff change how every diff is shown. They stay as they
are until switched again, also after a restart.

| Switch | Shortcut | What it does |
|---|---|---|
| Ignore whitespace (¶) | ⌥⌘W / Ctrl+Alt+W | Leaves out changes of whitespace, as `git diff -w` |
| Whole file (a line with arrows away from it) | ⌥⌘U / Ctrl+Alt+U | Shows every line of the file, the changes among them, instead of only the lines around the changes |
| Side by side (two columns) | ⌥⌘B / Ctrl+Alt+B | The old file on the left and the new one on the right |
| Word wrap (a line that turns back) | ⌥⌘Z / Ctrl+Alt+Z | Wraps long lines instead of scrolling sideways, in one column and side by side |

- **Ignoring whitespace**, lines staged, unstaged or discarded leave the
  whitespace of the others as it is.
- **Side by side**, lines removed are beside the lines added in their place,
  blank where one side has more, and lines are picked to stage on either side.
  Drag the line between the two sides to give one more room (double-click it
  for halves again). Long lines scroll sideways on both sides together.

### Colours and marks

- **Changed words** are marked inside the changed lines.
- **Syntax highlighting**, in diffs and blame, for nearly thirty languages
  (Rust, C/C++, C#, Java, Kotlin, Swift, Dart, Go, Zig, JavaScript/TypeScript,
  Python, Ruby, Elixir, Haskell, PHP, shell, SQL, config files, HTML/XML, CSS,
  Markdown and more), nested block comments included where the language has
  them. **Code colours** in the settings menu turns it off.
- **Show whitespace** in the settings menu draws spaces as `·` and tabs as `→`
  in diffs and blame (tabs are four columns wide).
- **Changes on the scrollbar**: a diff's scrollbar is marked green where lines
  are added and red where they are removed; click a mark to go there.

### Find in a diff or blame

⌥⌘F / Ctrl+Alt+F, the magnifying glass above it, or ⌘F / Ctrl+F after a click
into it, marks every match. Enter and Shift+Enter go through them; Match case
and Whole words narrow them.

### Copy text

Drag over the code of a diff or a blame to select text (double-click for a
word, three clicks for a line, Shift+click to go on from there; held above or
below the diff, it scrolls), then ⌘C / Ctrl+C. ⌘A / Ctrl+A selects all of it.
A right-click has Copy (or Copy line, with nothing selected) and Select all.
The `+` and `−` signs, line numbers and hunk headers are left out, and side by
side only the side it began on is copied.

### Diff tool

With a diff tool in your git config (`diff.guitool`, `diff.tool`, or else the
merge tool), a file's menu has "Open in \<tool\>" (View → Open in Diff Tool,
⇧⌘D / Ctrl+Shift+D). It runs `git difftool` on the file in Changes (unstaged
against staged, or staged against the last commit; not a new file), or in a
commit's files against its parent (or in a comparison, between the two). DoGit
goes on while it is open.

## Changes

Unstaged and staged files are folder trees, with a line between them that can
be dragged.

### Staging

Stage or unstage a file, a folder or everything, or single hunks and lines of
the diff. [How to pick lines](CONFIGURATION.md#in-changes), with the keyboard
or the mouse, is with the shortcuts.

### Committing

Commit with a summary and details, or amend the last commit. A summary over 50
characters, or a second line that is not empty, is pointed out beside the
Commit button.

With a `commit.template` in your git config, an empty commit box starts with
it, the cursor at the top (its `#` lines are left out of the commit, and the
template alone is not a message).

Co-author… lists the people of the recent commits, searched by name or email,
and adds a `Co-authored-by:` line for the one picked.

### Discard

Discard the changes of a file, a folder, a hunk, some lines or everything that
is not staged, after a question.

### Ignore

Right-click a file or folder that is not tracked and pick "Ignore" (just that
path) or "Ignore all *.log files" (by its extension). The line goes into the
repository's `.gitignore`.

### Conflicts

When a merge, pull, cherry-pick, revert or rebase stops on conflicts, Changes
shows what is in progress and each conflicted file: mark it resolved, take our
or their version, open it in your editor or merge tool, then Continue or
Abort. Enter on a conflicted file opens those choices.

Git's message for the commit Continue makes is put in the commit box, to edit
first. A cherry-pick, revert or rebase can also Skip the commit it stopped on,
after a question.

### Stashes

Stash the working copy from Changes or Stashes (with or without untracked
files, or only what is staged), see each stash's files and diffs, and apply,
pop or drop it, or make a new branch from it (at the commit it was made on,
with its changes). For a stash with staged changes, "Restore what was staged"
(on at first) brings them back staged.

### Patches

Right-click a commit and pick:

- "Copy as patch";
- "Save as patch…": a `.patch` file, as `git format-patch` writes it;
- "Save as patches up to the current commit…": a file each, into a folder;
  merges are left out.

Repository → Apply Patch… (⇧⌘I / Ctrl+Shift+I) applies a patch file. A plain
diff changes the working copy (`git apply`); one from `git format-patch`
becomes commits (`git am --3way`; on a conflict, Changes shows it, to resolve
and Continue).

A file's menu has "Copy diff as patch", in Changes and in a commit's files.
With lines of a diff picked in Changes (click a changed line, or drag over the
line numbers), the copy button above it (⌘C / Ctrl+C) copies only those, as a
patch that makes only their changes.

## Branches

### Branch window

The branch window (⌘B / Ctrl+B) has search, the branch tree and checkout. "New
branch…" makes one from the selected branch or tag. Right-click a branch to
rename, push or delete it, also on a remote, or a tag to push or delete it.
Before deleting a branch it says how many commits are on no other branch or
tag.

- **Push** sends a branch, checked out or not, to the branch it follows (or
  makes it on `origin` and follows it), and a tag to `origin`, after a
  question.
- **Behind and ahead**: a local branch behind or ahead of the branch it
  follows shows how far (↓3 ↑1, as last fetched). One that is only behind, and
  not checked out, has "Fast-forward to upstream" in its menu, which moves it
  without checking it out.
- **Tags**: an annotated tag says "annotated" in the list; selected, its
  tagger, date and message show under it.

### Merge and rebase

Right-click a branch or tag in the branch window to merge it into the current
branch or rebase the current branch onto it. A question says how many commits
come in or are made again; a merge that could just move up can still make a
merge commit. When it stops on [conflicts](#conflicts), Changes opens with
them, to resolve and Continue. The history's commit menu does the same for a
commit.

### Interactive rebase

Right-click a commit of the current branch and pick "Interactive rebase from
here…". The commits after it are listed, oldest first: pick (P), squash (S) or
fix up (F) into the commit above, or drop (D) each one, move them with Alt+↑
and Alt+↓, and change the selected one's message below the list. When it stops
on [conflicts](#conflicts), Changes opens with them, to resolve and Continue.

## Remotes

### Fetch, pull and push

Fetch, pull and push (or publish a new branch) with progress and Cancel.

- The arrow beside **Fetch** lists the ways to fetch, each with its command
  (`git fetch`, `--all`, `--all --prune`, `--all --prune --tags`, and each
  remote when there are several): Enter runs one once, its pin or Ctrl+Enter
  makes it what Fetch runs (`fetch` in the config).
- The arrow beside **Push** asks for the remote and the branch there.
- When a push is refused because commits were amended, rebased or reset,
  **force push** with lease, after a question that says how many commits it
  drops.

### Auto-fetch

Off at first. In the settings menu (or `auto_fetch` in the config) it fetches
the current remote (`git fetch --no-prune`) or all of them (`git fetch --all
--no-prune`) every 1, 5, 10, 15, 30 or 60 minutes (`auto_fetch_minutes`, any
from 1 to 120).

It never prunes, even with `fetch.prune` set; it counts from the last fetch or
pull, waits while another runs, and asks for no password (a credential manager
is told not to). It is quiet: the history only changes when something came,
and a failure is shown once, until it works again; each run is in the
[Git commands](#git-commands).

### The list of remotes

"Remotes…" in the branch window (⇧⌘R / Ctrl+Shift+R, or Repository → Remotes…)
lists them with their URLs: add one (A, fetched at once), change its URL (E),
rename it (R) or remove it (Delete), with `git remote`.

## Repositories

The repository window (⌘O / Ctrl+O) has the pinned and recent repositories.
Clone… clones one from a URL into a new folder, with git's progress and Stop;
New… makes a new, empty repository (`git init`). Either opens it.

### Worktrees

Worktree… in the repository window checks out a branch of the open repository
in another folder (`git worktree add`; a branch that is not there yet is made
at the current commit), beside the repository and named after the branch
unless another folder is chosen, then opens it.

When the repository has worktrees, they are listed at the top of the window,
with their branches: Enter opens one, Del (asked twice) takes one away with
its folder, not its branch; git refuses while it has uncommitted changes. One
whose folder was deleted by hand is forgotten the same way (`git worktree
prune`).

## The app

### Window and tray

- **Tray / menu bar**: on Windows and macOS, closing the window can keep DoGit
  running in the tray (menu bar on macOS), with Show, recent repositories,
  Fetch and Quit in its menu.
- **Start at sign-in** (Windows, macOS): a checkbox in the settings menu
  starts DoGit hidden in the tray or menu bar when you sign in.
- **One window**: launching DoGit again (`dogit <path>` too) brings the
  running copy forward and opens that repository there.
- **Stays current**: commits, checkouts, branches and fetches made in a
  terminal or editor show up on their own.

### Keyboard

Arrow keys work in every list and tree, and every action has a shortcut that
can be changed: see [CONFIGURATION.md](CONFIGURATION.md#default-shortcuts).

### Look

- **Light and dark theme**, following the system by default, each with presets
  (**Paper**, warm, for light; **Dim**, softer, for dark).
- An **accent colour** for selections and the current branch (presets in the
  settings menu, or any colour in the config file).
- **Fonts**: any installed font, by name, or a font file, for the UI and for
  code, and a code size of its own (in the config file).
- On macOS and Windows the toolbar is the title bar, with the window buttons
  in it.

### Git commands

View → Git Commands… (⇧⌘G / Ctrl+Shift+G, or Git commands in the settings
menu) lists every git command DoGit ran, the newest first, with ✓ or ✗, which
repository, how long it took and when. Click one for what git printed.

- **Changes only** leaves out the status, log, diff and other reads that run
  all the time.
- It follows new commands while open; **Copy** puts them on the clipboard,
  **Clear** empties it. The last 300 are kept, in memory only.
- **Dock** makes it a panel along the bottom of the window (drag its top edge
  to size it, × or Ctrl+Shift+G to hide it, Escape to go back to the list),
  with icons for Copy, Clear, Float (back to a window) and Hide. Docked, it
  shows as DoGit starts.

### Error log

Failed git commands, repositories that fail to load and crashes are written to
a log file, for reporting a problem after its message is gone. Where it is:
[CONFIGURATION.md](CONFIGURATION.md#the-log).
