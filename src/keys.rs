//! The keys: those of the config file (`shortcuts.rs`) as GPUI's
//! bindings, the fixed ones beside them, and the menu bar, which shows them.

use std::rc::Rc;

use gpui::{App, Global, KeyBinding, KeyBindingContextPredicate, Menu, MenuItem, actions};

use crate::actions::Action;
use crate::shortcuts::{Binding, Keymap};

actions!(
    dogit,
    [
        Open, Reload, Quit, SwitchBranch, ShowHistory, ShowChanges, ShowStashes, Search, Find, CurrentBranch, CloseSearch, NextMatch, PreviousMatch, Up, Down,
        PageUp, PageDown, First, Last, ExtendUp, ExtendDown, NextList, Expand, Collapse, ToggleStaged, StageAll, UnstageAll, DiscardChanges, Commit, Amend, StashChanges, Confirm, Cancel, ShowInHistory,
        TogglePin, RemoveRepo, NewBranch, RenameBranch, DeleteBranch, Fetch, Pull, Push, PushTo, OpenSettings, ShowShortcuts, ZoomIn, ZoomOut, ZoomReset, IgnoreWhitespace, WholeFile, SideBySide, WordWrap, UndoHistory, ShowRemotes, ApplyPatch, OpenDiffTool, ShowGitCommands,
        ShowMenu, WriteMessage, ToggleBlame, DropStash, ShowWindow
    ]
);

/// Everywhere, except that a dialog keeps the keys to itself.
const MAIN: &str = "DoGit && !Dialog";

/// A shortcut that works inside `context` (a `key_context` in a view; "" for everywhere).
/// `KeyBinding::new` would not know `secondary` (Cmd on macOS, Ctrl elsewhere).
pub fn bind(key: &str, action: impl gpui::Action, context: &str, cx: &App) -> KeyBinding {
    bound(key, Box::new(action), context, cx)
}

fn bound(key: &str, action: Box<dyn gpui::Action>, context: &str, cx: &App) -> KeyBinding {
    let context = (!context.is_empty()).then(|| Rc::new(KeyBindingContextPredicate::parse(context).expect("a valid key context")));
    KeyBinding::load(key, action, context, false, None, cx).expect("a valid shortcut")
}

/// What an action of the config does here, and where its keys work.
fn meaning(action: Action) -> (Box<dyn gpui::Action>, &'static str) {
    match action {
        Action::OpenRepo => (Box::new(Open), MAIN),
        Action::SwitchBranch => (Box::new(SwitchBranch), MAIN),
        Action::History => (Box::new(ShowHistory), MAIN),
        Action::Changes => (Box::new(ShowChanges), MAIN),
        Action::Stashes => (Box::new(ShowStashes), MAIN),
        Action::Reload => (Box::new(Reload), MAIN),
        Action::Reflog => (Box::new(UndoHistory), MAIN),
        Action::Fetch => (Box::new(Fetch), MAIN),
        Action::Pull => (Box::new(Pull), MAIN),
        Action::Push => (Box::new(Push), MAIN),
        Action::PushTo => (Box::new(PushTo), MAIN),
        Action::Remotes => (Box::new(ShowRemotes), MAIN),
        Action::ApplyPatch => (Box::new(ApplyPatch), MAIN),
        Action::DiffTool => (Box::new(OpenDiffTool), MAIN),
        Action::GitCommands => (Box::new(ShowGitCommands), MAIN),
        // The lists say which of them the cursor is in. On a conflict it opens the Resolve menu.
        Action::Stage => (Box::new(ToggleStaged), "Unstaged || Conflicts"),
        Action::Unstage => (Box::new(ToggleStaged), "Staged"),
        Action::StageAll => (Box::new(StageAll), MAIN),
        Action::UnstageAll => (Box::new(UnstageAll), MAIN),
        Action::Discard => (Box::new(DiscardChanges), "Unstaged"),
        Action::Commit => (Box::new(Commit), MAIN),
        Action::Amend => (Box::new(Amend), MAIN),
        Action::Stash => (Box::new(StashChanges), MAIN),
        Action::Search => (Box::new(Search), MAIN),
        Action::Find => (Box::new(Find), MAIN),
        Action::CurrentBranch => (Box::new(CurrentBranch), MAIN),
        // The branch window has menus too.
        Action::Menu => (Box::new(ShowMenu), "(DoGit && !Dialog) || Branches"),
        Action::Message => (Box::new(WriteMessage), MAIN),
        Action::Blame => (Box::new(ToggleBlame), MAIN),
        Action::IgnoreWhitespace => (Box::new(IgnoreWhitespace), "DoGit"),
        Action::WholeFile => (Box::new(WholeFile), "DoGit"),
        Action::SideBySide => (Box::new(SideBySide), "DoGit"),
        Action::WordWrap => (Box::new(WordWrap), "DoGit"),
        Action::ZoomIn => (Box::new(ZoomIn), "DoGit"),
        Action::ZoomOut => (Box::new(ZoomOut), "DoGit"),
        Action::ZoomReset => (Box::new(ZoomReset), "DoGit"),
        Action::Shortcuts => (Box::new(ShowShortcuts), MAIN),
        // It is there already when the key comes here; the system has it otherwise.
        Action::ShowWindow => (Box::new(ShowWindow), "DoGit"),
        Action::Quit => (Box::new(Quit), ""),
    }
}

/// Symbols of a US keyboard and what they are with Shift.
const SHIFTED: [(&str, &str); 21] = [
    ("=", "+"), ("-", "_"), ("/", "?"), (";", ":"), ("\\", "|"), ("[", "{"), ("]", "}"), ("`", "~"), ("'", "\""), (",", "<"), (".", ">"),
    ("1", "!"), ("2", "@"), ("3", "#"), ("4", "$"), ("5", "%"), ("6", "^"), ("7", "&"), ("8", "*"), ("9", "("), ("0", ")"),
];

/// `binding` as GPUI writes it; empty when GPUI has no such key. There can be
/// more than one: for Shift with a symbol, macOS says only what the two make.
fn keystrokes(binding: &Binding) -> Vec<String> {
    let name = binding.key.name();
    let key = match name {
        "Colon" => ":",
        "Comma" => ",",
        "Minus" => "-",
        "Period" => ".",
        "Plus" => "+",
        "Equals" => "=",
        "Semicolon" => ";",
        "Backslash" => "\\",
        "Slash" => "/",
        "Pipe" => "|",
        "Questionmark" => "?",
        "Exclamationmark" => "!",
        "OpenBracket" => "[",
        "CloseBracket" => "]",
        "OpenCurlyBracket" => "{",
        "CloseCurlyBracket" => "}",
        "Backtick" => "`",
        "Quote" => "'",
        "Up" | "Down" | "Left" | "Right" | "Escape" | "Tab" | "Backspace" | "Enter" | "Space" | "Insert" | "Delete" | "Home" | "End" | "PageUp" | "PageDown" | "Menu" => name,
        _ if name.len() == 1 || binding.key.is_function() => name,
        _ => return Vec::new(),
    };
    let with = |shift: bool, key: &str| {
        let mods = [(binding.cmd, "secondary-"), (binding.ctrl, "ctrl-"), (binding.alt, "alt-"), (shift, "shift-")];
        let mods: String = mods.into_iter().filter(|(on, _)| *on).map(|(_, text)| text).collect();
        mods + &key.to_ascii_lowercase()
    };
    let mut all = vec![with(binding.shift, key)];
    if let Some((_, made)) = SHIFTED.iter().find(|(plain, _)| *plain == key && binding.shift) {
        all.push(with(false, made));
    }
    if let Some((plain, made)) = SHIFTED.iter().find(|(_, made)| *made == key) {
        all.extend([with(true, made), with(true, plain)]);
    }
    all.dedup();
    all
}

struct Keys(Keymap);

impl Global for Keys {}

/// Bind the keys of the config (its `[keys]`) and the fixed ones, in place of
/// those bound before. Says which of the config's cannot be used.
pub fn apply(entries: &[(String, Vec<String>)], cx: &mut App) -> Vec<String> {
    let (keymap, mut problems) = Keymap::new(entries, cfg!(target_os = "macos"));
    let mut keys = vec![
        // As apps on macOS have it. Not in the config.
        bind("secondary-,", OpenSettings, MAIN, cx),
        bind("escape", CloseSearch, MAIN, cx),
        bind("up", Up, MAIN, cx),
        bind("down", Down, MAIN, cx),
        bind("pageup", PageUp, MAIN, cx),
        bind("pagedown", PageDown, MAIN, cx),
        bind("home", First, MAIN, cx),
        bind("end", Last, MAIN, cx),
        bind("enter", Confirm, "Dialog", cx),
        bind("escape", Cancel, "Dialog", cx),
        bind("up", Up, "Dialog", cx),
        bind("down", Down, "Dialog", cx),
        // The docked Git commands: Escape gives the keyboard back.
        bind("escape", Cancel, "GitCommands", cx),
        bind("up", Up, "GitCommands", cx),
        bind("down", Down, "GitCommands", cx),
        bind("left", Collapse, "Settings", cx),
        bind("right", Expand, "Settings", cx),
        bind("pageup", PageUp, "Picker || ShortcutList", cx),
        bind("pagedown", PageDown, "Picker || ShortcutList", cx),
        bind("home", First, "ShortcutList", cx),
        bind("end", Last, "ShortcutList", cx),
        bind("secondary-enter", ShowInHistory, "Picker", cx),
        bind("secondary-p", TogglePin, "Repositories", cx),
        bind("secondary-n", NewBranch, "Branches", cx),
        bind("f2", RenameBranch, "Branches", cx),
        bind("enter", NextMatch, "Search", cx),
        // The list under the search box, while it shows.
        bind("up", Up, "Suggesting", cx),
        bind("down", Down, "Suggesting", cx),
        bind("tab", NextList, "Suggesting", cx),
        bind("enter", Confirm, "Suggesting", cx),
        bind("enter", Confirm, "Blame", cx),
        bind("enter", Confirm, "Conflicts", cx),
        bind("enter", ShowMenu, "Stashes", cx),
        bind("delete", DropStash, "Stashes", cx),
        bind("escape", Cancel, "Suggesting", cx),
        bind("shift-enter", PreviousMatch, "Search", cx),
        bind("tab", NextList, "DoGit && !Dialog && !Field", cx),
        bind("tab", NextList, "PushTo", cx),
        bind("tab", NextList, "TwoFields", cx),
        bind("shift-tab", NextList, "TwoFields", cx),
        bind("shift-tab", NextList, "DoGit && !Dialog && !Field", cx),
        bind("right", Expand, "Files || Lines", cx),
        bind("left", Collapse, "Files || Lines", cx),
        bind("shift-up", ExtendUp, "Lines", cx),
        bind("shift-down", ExtendDown, "Lines", cx),
    ];
    // After the fixed ones: of two as deep, the later one wins.
    for action in Action::ALL {
        for binding in keymap.bindings(action) {
            let strokes = keystrokes(binding);
            if strokes.is_empty() {
                problems.push(format!("[keys] {}: the key {} does not work in this app", action.name(), binding.key.name()));
            }
            for stroke in strokes {
                let (does, context) = meaning(action);
                // While typing, plain keys are text.
                let context = if binding.works_while_typing() { context.to_string() } else { format!("({}) && !Field", if context.is_empty() { "DoGit" } else { context }) };
                keys.push(bound(&stroke, does, &context, cx));
                if action == Action::Shortcuts {
                    keys.push(bind(&stroke, Cancel, "ShortcutList", cx));
                }
            }
        }
    }
    keys.extend(crate::field::bindings(cx));
    keys.extend(crate::rebase_view::bindings(cx));
    keys.extend(crate::reflog_view::bindings(cx));
    keys.extend(crate::remotes_view::bindings(cx));
    keys.extend(crate::remote_view::bindings(cx));
    keys.extend(crate::code_select::bindings(cx));
    // In a picker these move in the list, until there is text for them to
    // move in. After the field's own, for the same reason.
    keys.extend([
        bind("home", First, "Picker > Empty", cx),
        bind("end", Last, "Picker > Empty", cx),
        bind("left", Collapse, "Picker > Empty", cx),
        bind("right", Expand, "Picker > Empty", cx),
        bind("delete", RemoveRepo, "Repositories > Empty", cx),
        bind("delete", DeleteBranch, "Branches > Empty", cx),
    ]);
    cx.clear_key_bindings();
    cx.bind_keys(keys);
    cx.set_global(Keys(keymap));
    // It takes the keys it shows from the bindings there are now.
    cx.set_menus(menus());
    problems
}

fn menus() -> [Menu; 3] {
    [
        Menu::new("DoGit").items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::action("Keyboard Shortcuts", ShowShortcuts),
            MenuItem::separator(),
            MenuItem::action("Quit DoGit", Quit),
        ]),
        Menu::new("Repository").items([
            MenuItem::action("Open…", Open),
            MenuItem::action("Switch Branch…", SwitchBranch),
            MenuItem::separator(),
            MenuItem::action("Fetch", Fetch),
            MenuItem::action("Pull", Pull),
            MenuItem::action("Push", Push),
            MenuItem::action("Push To…", PushTo),
            MenuItem::action("Remotes…", ShowRemotes),
            MenuItem::separator(),
            MenuItem::action("Write Commit Message", WriteMessage),
            MenuItem::action("Stash Changes…", StashChanges),
            MenuItem::action("Apply Patch…", ApplyPatch),
            MenuItem::action("Undo History…", UndoHistory),
            MenuItem::separator(),
            MenuItem::action("Reload", Reload),
        ]),
        Menu::new("View").items([
            MenuItem::action("History", ShowHistory),
            MenuItem::action("Changes", ShowChanges),
            MenuItem::action("Stashes", ShowStashes),
            MenuItem::action("Search the History", Search),
            MenuItem::action("Find in the Diff", Find),
            MenuItem::action("Current Branch Only", CurrentBranch),
            MenuItem::action("Blame", ToggleBlame),
            MenuItem::action("Ignore Whitespace", IgnoreWhitespace),
            MenuItem::action("Whole File", WholeFile),
            MenuItem::action("Side by Side", SideBySide),
            MenuItem::action("Word Wrap", WordWrap),
            MenuItem::action("Open in Diff Tool", OpenDiffTool),
            MenuItem::separator(),
            MenuItem::action("Git Commands…", ShowGitCommands),
            MenuItem::separator(),
            MenuItem::action("Zoom In", ZoomIn),
            MenuItem::action("Zoom Out", ZoomOut),
            MenuItem::action("Actual Size", ZoomReset),
        ]),
    ]
}

/// The keys of `action` as shown to the user; none when it has none.
pub fn labels(action: Action, cx: &App) -> Vec<String> {
    let keymap = cx.try_global::<Keys>().map(|keys| keys.0.bindings(action));
    keymap.unwrap_or_default().iter().map(|binding| binding.label(cfg!(target_os = "macos"))).collect()
}

/// The keys of `action`, as the config has them.
pub fn bindings(action: Action, cx: &App) -> Vec<Binding> {
    cx.try_global::<Keys>().map(|keys| keys.0.bindings(action).to_vec()).unwrap_or_default()
}

/// `text` followed by the action's first key, when it has one.
pub fn tip(text: &str, action: Action, cx: &App) -> String {
    cx.try_global::<Keys>().map_or_else(|| text.into(), |keys| keys.0.tip(text, action))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_keys_as_gpui_does() {
        let strokes = |text: &str| keystrokes(&Binding::parse(text).unwrap());
        assert_eq!(strokes("Cmd+Shift+F"), ["secondary-shift-f"]);
        assert_eq!(strokes("Ctrl+Alt+PageUp"), ["ctrl-alt-pageup"]);
        assert_eq!(strokes("F5"), ["f5"]);
        assert_eq!(strokes("Cmd+-"), ["secondary--"]);
        assert_eq!(strokes("Cmd+Shift+="), ["secondary-shift-=", "secondary-+"]);
        assert_eq!(strokes("Cmd+Plus"), ["secondary-+", "secondary-shift-+", "secondary-shift-="]);
        assert!(strokes("Cmd+BrowserBack").is_empty());
    }

    /// GPUI can read all of them.
    #[gpui::test]
    fn every_key_of_the_config_binds_or_is_reported(cx: &mut gpui::TestAppContext) {
        let all = ["Cmd++", "Cmd+-", "Cmd+\\", "Cmd+Shift+/", "Cmd+Shift+\\", "Cmd+{", "Cmd+`", "Cmd+'", "Cmd+F35", "Cmd+Escape", "Cmd+Down", "Cmd+Shift+-"];
        let entries = vec![("fetch".to_string(), all.map(String::from).to_vec()), ("pull".into(), vec!["Pause".into()]), ("x".into(), vec![])];
        cx.update(|cx| {
            let problems = apply(&entries, cx);
            // Two are the zoom's, which cannot have them too.
            assert_eq!(problems.len(), 4, "{problems:?}");
            assert!(problems.iter().any(|p| p.contains("pull: the key Pause")), "{problems:?}");
            assert_eq!(labels(Action::Fetch, cx).len(), all.len());
        });
    }
}
