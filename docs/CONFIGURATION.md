# Configuration and shortcuts

- [The config file](#the-config-file)
- [Closing the window and signing in](#closing-the-window-and-signing-in)
- [The log](#the-log)
- [Default shortcuts](#default-shortcuts)
- [Keys in lists and views](#keys-in-lists-and-views)

## The config file

DoGit creates `~/.config/DoGit/config.toml` (or `$XDG_CONFIG_HOME/DoGit`)
on first start, with every setting, its default and a comment. It reads the
file again whenever its window comes to the front, so edits apply without a
restart. The gear menu in the toolbar has **Edit config file**, and F1 lists
every shortcut and any problems in the file. Shortcuts that came with a newer
DoGit are added to `[keys]` as it starts; your own lines stay as they are, and
a key you gave to another action is not used for a new one.

```toml
[general]
theme = "system"        # "system", "light" or "dark"
light_theme = "paper"   # "light" or "paper"
dark_theme = "dim"      # "dark" or "dim"
accent = "#2f6fd6"      # selections and the current branch; "" for the theme's
zoom = 1.0              # 0.5 to 3.0
ui_font = "Inter"       # an installed font's name or a font file; "" built in
code_font = 'C:\Fonts\JetBrainsMono.ttf'  # single quotes: backslashes as written
code_size = 13          # code text in points at zoom 1.0 (8 to 24)
highlight = true        # colour code in diffs and blame by its language
show_whitespace = false # draw spaces as · and tabs as →
ignore_whitespace = false  # leave changes of whitespace out of diffs
whole_file = false         # show every line of the file in diffs
side_by_side = false       # show diffs as two columns, old and new
word_wrap = false          # wrap long lines in diffs
dock_git_commands = false  # the Git commands as a panel along the bottom
fetch = "all-prune"        # what Fetch runs: "current", "all", "all-prune", "all-prune-tags"
auto_fetch = "off"         # fetch by itself, never pruning: "off", "current" or "all"
auto_fetch_minutes = 10    # every how many minutes (1 to 120)
close_to_tray = "ask"   # "ask", true or false (Windows, macOS)

[keys]
fetch  = "Cmd+Shift+F"
reload = ["F5", "Cmd+R"]  # several keys
commit = []               # no key
```

Modifiers are `Cmd`, `Ctrl`, `Alt` (`Option`) and `Shift`. `Cmd` is the
Command key on macOS and Ctrl on Windows and Linux; `Ctrl` is always the
Control key.

`show_window` works in every app (Windows and macOS). It needs Cmd, Ctrl or
Alt, and a letter, a digit, a function key or a key like Space or Home; on
macOS letters are where a US keyboard has them. Windows gives it to one app
only: F1 says so when another has the key.

## Closing the window and signing in

The settings menu has **When closed**: ask, keep running in the tray / menu
bar, or quit (`close_to_tray` in the file). It also has **Open at login**
(macOS) / **Start with Windows**, which is kept by the system itself (a
LaunchAgent on macOS, the `Run` registry key on Windows), not in the file.

## The log

Failed git commands, repositories that fail to load and crashes are
written, with the time (UTC), to `dogit.log` in DoGit's settings folder
(`~/Library/Application Support/DoGit` on macOS, `%APPDATA%\DoGit` on
Windows, `~/.config/dogit` on Linux). **Show log** in the settings menu
lists them, newest first, with Copy and Open log folder, for reporting a
problem after its message is gone.

## Default shortcuts

| Action | macOS | Windows / Linux |
|---|---|---|
| Open or switch repository | ⌘O | Ctrl+O |
| Switch branch | ⌘B | Ctrl+B |
| History / Changes / Stashes | ⌘1 / ⌘2 / ⌘3 | Ctrl+1 / Ctrl+2 / Ctrl+3 |
| Reload | F5, ⌘R | F5, Ctrl+R |
| Undo history (where HEAD has been) | ⇧⌘H | Ctrl+Shift+H |
| Fetch / Pull / Push | ⇧⌘F / ⇧⌘L / ⇧⌘P | Ctrl+Shift+F / L / P |
| Choose where to push | ⌥⌘P | Ctrl+Alt+P |
| Remotes: add, rename, remove, change their URLs | ⇧⌘R | Ctrl+Shift+R |
| The git commands DoGit ran, and what git answered | ⇧⌘G | Ctrl+Shift+G |
| Apply a patch file | ⇧⌘I | Ctrl+Shift+I |
| Open the selected file's changes in the diff tool | ⇧⌘D | Ctrl+Shift+D |
| Stage or unstage the selected file, folder or lines | Space | Space |
| Stage all / Unstage all | ⇧⌘S / ⇧⌘U | Ctrl+Shift+S / U |
| Discard the changes of the selected file, folder or lines | Delete (⌦), ⌘⌫ | Delete, Ctrl+Backspace |
| Commit | ⌘Enter | Ctrl+Enter |
| Amend the last commit, or not | ⇧⌘A | Ctrl+Shift+A |
| Stash the changes | ⇧⌘T | Ctrl+Shift+T |
| Search the history | ⌘F | Ctrl+F |
| Find in the diff or blame | ⌥⌘F | Ctrl+Alt+F |
| Show the current branch only, or everything again | ⇧⌘B | Ctrl+Shift+B |
| Right-click menu of the selected commit, file, stash or branch | ⇧F10 | Shift+F10, Menu key |
| Write the commit message | ⌃M | Ctrl+M |
| Show the blame of the selected file, or its diff | ⌥⌘L | Ctrl+Alt+L |
| Ignore whitespace in diffs, or not | ⌥⌘W | Ctrl+Alt+W |
| Show the whole file in diffs, or not | ⌥⌘U | Ctrl+Alt+U |
| Show diffs side by side, or not | ⌥⌘B | Ctrl+Alt+B |
| Wrap long lines in diffs, or not | ⌥⌘Z | Ctrl+Alt+Z |
| Zoom in / out / actual size | ⌘= / ⌘- / ⌘0 | Ctrl+= / Ctrl+- / Ctrl+0 |
| Keyboard shortcuts | F1 | F1 |
| Bring DoGit forward from any app, also from the tray or menu bar | ⌃⌥⇧G | Ctrl+Alt+Shift+G (Windows) |
| Quit | ⌘Q | Ctrl+Q |

## Keys in lists and views

These are not configurable.

In lists, Up/Down, Page Up/Down and Home/End move the selection, Left/Right
close or open folders, and Tab goes from the history to a commit's files and
back. Esc leaves a search, or a file's history, for the whole history.

### In the branch window

⌘N / Ctrl+N makes a branch from the selected one, F2 renames it and Delete,
while the search is empty, deletes it after a question.

### In Stashes

Enter opens the selected stash's menu (apply, pop, new branch, drop), Delete
drops it after a question, and Tab goes to its files and back.

### In the blame and conflicts

With the blame shown, Tab goes on to its lines; Enter goes to the commit
of the line. In the conflicts list, Enter opens a file's Resolve menu.

### In Changes

Esc goes from the commit message back to the files, and Tab from the files to
the diff and back. In the diff, Up/Down pick a hunk, Right goes to single
lines and Left back to the hunk, and Shift+Up/Down pick more.

With the mouse, click or drag over changed lines;
Shift+click picks up to a line, ⌘/Ctrl+click adds one or takes it out, and
a click on a hunk's header picks all of it.
