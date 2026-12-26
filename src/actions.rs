//! The actions that keys can be bound to, in one table: their names in
//! `config.toml`, what they do, where they listen and their default keys.
//! Reading and matching keys is in `shortcuts.rs`. UI-free.

/// An action that can be bound to keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    OpenRepo,
    SwitchBranch,
    History,
    Changes,
    Stashes,
    Reload,
    Reflog,
    Fetch,
    Pull,
    Push,
    PushTo,
    Remotes,
    ApplyPatch,
    Stage,
    Unstage,
    StageAll,
    UnstageAll,
    Discard,
    Commit,
    Amend,
    Stash,
    Search,
    Find,
    CurrentBranch,
    Menu,
    Message,
    Blame,
    IgnoreWhitespace,
    WholeFile,
    SideBySide,
    WordWrap,
    DiffTool,
    GitCommands,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Shortcuts,
    /// From any app: `hotkey.rs` listens for it.
    ShowWindow,
    Quit,
}

/// Where an action listens. Actions in different lists may share a key
/// (Space stages in the unstaged list and unstages in the staged one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Everywhere,
    UnstagedList,
    StagedList,
}

impl Scope {
    pub fn overlaps(self, other: Scope) -> bool {
        self == Scope::Everywhere || other == Scope::Everywhere || self == other
    }
}

struct Info {
    action: Action,
    name: &'static str,
    description: &'static str,
    scope: Scope,
    /// Default keys, written with `Cmd`; shown as `Ctrl` outside macOS.
    keys: &'static [&'static str],
}

const TABLE: &[Info] = &[
    Info { action: Action::OpenRepo, name: "open_repo", description: "Open or switch repository", scope: Scope::Everywhere, keys: &["Cmd+O"] },
    Info { action: Action::SwitchBranch, name: "switch_branch", description: "Switch branch", scope: Scope::Everywhere, keys: &["Cmd+B"] },
    Info { action: Action::History, name: "history", description: "History", scope: Scope::Everywhere, keys: &["Cmd+1"] },
    Info { action: Action::Changes, name: "changes", description: "Changes", scope: Scope::Everywhere, keys: &["Cmd+2"] },
    Info { action: Action::Stashes, name: "stashes", description: "Stashes", scope: Scope::Everywhere, keys: &["Cmd+3"] },
    Info { action: Action::Reload, name: "reload", description: "Reload", scope: Scope::Everywhere, keys: &["F5", "Cmd+R"] },
    Info { action: Action::Reflog, name: "undo_history", description: "Undo history: where HEAD has been (reflog)", scope: Scope::Everywhere, keys: &["Cmd+Shift+H"] },
    Info { action: Action::Fetch, name: "fetch", description: "Fetch", scope: Scope::Everywhere, keys: &["Cmd+Shift+F"] },
    Info { action: Action::Pull, name: "pull", description: "Pull", scope: Scope::Everywhere, keys: &["Cmd+Shift+L"] },
    Info { action: Action::Push, name: "push", description: "Push (or Publish)", scope: Scope::Everywhere, keys: &["Cmd+Shift+P"] },
    Info { action: Action::PushTo, name: "push_to", description: "Choose where to push", scope: Scope::Everywhere, keys: &["Cmd+Alt+P"] },
    Info { action: Action::Remotes, name: "remotes", description: "Remotes: add, rename, remove, change their URLs", scope: Scope::Everywhere, keys: &["Cmd+Shift+R"] },
    Info { action: Action::ApplyPatch, name: "apply_patch", description: "Apply a patch file: a diff to the working copy, one from git format-patch as commits", scope: Scope::Everywhere, keys: &["Cmd+Shift+I"] },
    Info { action: Action::Stage, name: "stage", description: "Stage the selected file, folder or lines", scope: Scope::UnstagedList, keys: &["Space"] },
    Info { action: Action::Unstage, name: "unstage", description: "Unstage the selected file, folder or lines", scope: Scope::StagedList, keys: &["Space"] },
    Info { action: Action::StageAll, name: "stage_all", description: "Stage all", scope: Scope::Everywhere, keys: &["Cmd+Shift+S"] },
    Info { action: Action::UnstageAll, name: "unstage_all", description: "Unstage all", scope: Scope::Everywhere, keys: &["Cmd+Shift+U"] },
    Info { action: Action::Discard, name: "discard", description: "Discard the changes of the selected file, folder or lines", scope: Scope::UnstagedList, keys: &["Delete", "Cmd+Backspace"] },
    Info { action: Action::Commit, name: "commit", description: "Commit", scope: Scope::Everywhere, keys: &["Cmd+Enter"] },
    Info { action: Action::Amend, name: "amend", description: "Amend the last commit, or not", scope: Scope::Everywhere, keys: &["Cmd+Shift+A"] },
    Info { action: Action::Stash, name: "stash", description: "Stash the changes", scope: Scope::Everywhere, keys: &["Cmd+Shift+T"] },
    Info { action: Action::Search, name: "search", description: "Search the history", scope: Scope::Everywhere, keys: &["Cmd+F"] },
    Info { action: Action::Find, name: "find", description: "Find in the diff or blame", scope: Scope::Everywhere, keys: &["Cmd+Alt+F"] },
    Info { action: Action::CurrentBranch, name: "current_branch", description: "Show the current branch only", scope: Scope::Everywhere, keys: &["Cmd+Shift+B"] },
    Info { action: Action::Menu, name: "menu", description: "The right-click menu of the selected commit, file, stash or branch", scope: Scope::Everywhere, keys: &["Shift+F10", "Menu"] },
    Info { action: Action::Message, name: "message", description: "Write the commit message", scope: Scope::Everywhere, keys: &["Ctrl+M"] },
    Info { action: Action::Blame, name: "blame", description: "Show the blame of the selected file, or its diff again", scope: Scope::Everywhere, keys: &["Cmd+Alt+L"] },
    Info { action: Action::IgnoreWhitespace, name: "ignore_whitespace", description: "Ignore whitespace in diffs, or not", scope: Scope::Everywhere, keys: &["Cmd+Alt+W"] },
    Info { action: Action::WholeFile, name: "whole_file", description: "Show the whole file in diffs, or not", scope: Scope::Everywhere, keys: &["Cmd+Alt+U"] },
    Info { action: Action::SideBySide, name: "side_by_side", description: "Show diffs side by side, or not", scope: Scope::Everywhere, keys: &["Cmd+Alt+B"] },
    Info { action: Action::WordWrap, name: "word_wrap", description: "Wrap long lines in diffs, or not", scope: Scope::Everywhere, keys: &["Cmd+Alt+Z"] },
    Info { action: Action::DiffTool, name: "diff_tool", description: "Open the selected file's changes in the diff tool (git difftool)", scope: Scope::Everywhere, keys: &["Cmd+Shift+D"] },
    Info { action: Action::GitCommands, name: "git_commands", description: "The git commands DoGit ran, and what git answered", scope: Scope::Everywhere, keys: &["Cmd+Shift+G"] },
    Info { action: Action::ZoomIn, name: "zoom_in", description: "Zoom in", scope: Scope::Everywhere, keys: &["Cmd+=", "Cmd+Plus"] },
    Info { action: Action::ZoomOut, name: "zoom_out", description: "Zoom out", scope: Scope::Everywhere, keys: &["Cmd+-"] },
    Info { action: Action::ZoomReset, name: "zoom_reset", description: "Actual size", scope: Scope::Everywhere, keys: &["Cmd+0"] },
    Info { action: Action::Shortcuts, name: "shortcuts", description: "Keyboard shortcuts", scope: Scope::Everywhere, keys: &["F1"] },
    Info { action: Action::ShowWindow, name: "show_window", description: "Bring DoGit forward from any app, also from the tray or menu bar (not on Linux)", scope: Scope::Everywhere, keys: &["Ctrl+Alt+Shift+G"] },
    Info { action: Action::Quit, name: "quit", description: "Quit DoGit", scope: Scope::Everywhere, keys: &["Cmd+Q"] },
];

impl Action {
    pub const ALL: [Action; 39] = [
        Action::OpenRepo,
        Action::SwitchBranch,
        Action::History,
        Action::Changes,
        Action::Stashes,
        Action::Reload,
        Action::Reflog,
        Action::Fetch,
        Action::Pull,
        Action::Push,
        Action::PushTo,
        Action::Remotes,
        Action::ApplyPatch,
        Action::Stage,
        Action::Unstage,
        Action::StageAll,
        Action::UnstageAll,
        Action::Discard,
        Action::Commit,
        Action::Amend,
        Action::Stash,
        Action::Search,
        Action::Find,
        Action::CurrentBranch,
        Action::Menu,
        Action::Message,
        Action::Blame,
        Action::IgnoreWhitespace,
        Action::WholeFile,
        Action::SideBySide,
        Action::WordWrap,
        Action::DiffTool,
        Action::GitCommands,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomReset,
        Action::Shortcuts,
        Action::ShowWindow,
        Action::Quit,
    ];

    fn info(self) -> &'static Info {
        TABLE.iter().find(|i| i.action == self).expect("every action is in the table")
    }

    /// Name in `config.toml`.
    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn description(self) -> &'static str {
        self.info().description
    }

    pub fn scope(self) -> Scope {
        self.info().scope
    }

    /// Default keys as written in a new config file for this platform.
    pub fn default_keys(self, mac: bool) -> Vec<String> {
        self.info().keys.iter().map(|k| if mac { k.to_string() } else { k.replace("Cmd+", "Ctrl+") }).collect()
    }

    pub fn from_name(name: &str) -> Option<Action> {
        TABLE.iter().find(|i| i.name == name).map(|i| i.action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_the_table_once() {
        for action in Action::ALL {
            assert_eq!(TABLE.iter().filter(|i| i.action == action).count(), 1, "{action:?}");
            assert_eq!(Action::from_name(action.name()), Some(action));
        }
        assert_eq!(TABLE.len(), Action::ALL.len());
    }
}
