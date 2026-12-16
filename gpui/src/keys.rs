//! The default shortcuts, the same as the egui app's (`shortcuts.rs` there,
//! which uses egui's key types).

use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, actions};

actions!(
    dogit,
    [
        Open, Reload, Quit, SwitchBranch, ShowHistory, ShowChanges, ShowStashes, Search, CloseSearch, NextMatch, PreviousMatch, Up, Down,
        PageUp, PageDown, First, Last, Expand, Collapse, ToggleStaged, StageAll, UnstageAll, Commit, Confirm, Cancel, ShowInHistory,
        TogglePin, RemoveRepo, Fetch, Pull, Push, OpenSettings
    ]
);

/// A shortcut that works inside `context` (a `key_context` in a view; "" for everywhere).
/// `KeyBinding::new` would not know `secondary` (Cmd on macOS, Ctrl elsewhere).
pub fn bind(key: &str, action: impl Action, context: &str, cx: &App) -> KeyBinding {
    let context = (!context.is_empty()).then(|| Rc::new(KeyBindingContextPredicate::parse(context).expect("a valid key context")));
    KeyBinding::load(key, Box::new(action), context, false, None, cx).expect("a valid shortcut")
}

pub fn init(cx: &mut App) {
    // Everywhere, except that a dialog keeps the keys to itself.
    const MAIN: &str = "DoGit && !Dialog";
    let mut keys = vec![
        bind("secondary-o", Open, MAIN, cx),
        bind("secondary-r", Reload, MAIN, cx),
        bind("f5", Reload, MAIN, cx),
        bind("secondary-q", Quit, "", cx),
        bind("secondary-b", SwitchBranch, MAIN, cx),
        bind("secondary-1", ShowHistory, MAIN, cx),
        bind("secondary-2", ShowChanges, MAIN, cx),
        bind("secondary-3", ShowStashes, MAIN, cx),
        bind("secondary-f", Search, MAIN, cx),
        bind("escape", CloseSearch, MAIN, cx),
        bind("up", Up, MAIN, cx),
        bind("down", Down, MAIN, cx),
        bind("pageup", PageUp, MAIN, cx),
        bind("pagedown", PageDown, MAIN, cx),
        bind("home", First, MAIN, cx),
        bind("end", Last, MAIN, cx),
        bind("secondary-shift-s", StageAll, MAIN, cx),
        bind("secondary-shift-u", UnstageAll, MAIN, cx),
        bind("secondary-enter", Commit, MAIN, cx),
        bind("secondary-shift-f", Fetch, MAIN, cx),
        bind("secondary-shift-l", Pull, MAIN, cx),
        bind("secondary-shift-p", Push, MAIN, cx),
        // As apps on macOS have it; the egui app has no shortcut for this.
        bind("secondary-,", OpenSettings, MAIN, cx),
        bind("enter", Confirm, "Dialog", cx),
        bind("escape", Cancel, "Dialog", cx),
        bind("up", Up, "Dialog", cx),
        bind("down", Down, "Dialog", cx),
        bind("left", Collapse, "Settings", cx),
        bind("right", Expand, "Settings", cx),
        bind("pageup", PageUp, "Picker", cx),
        bind("pagedown", PageDown, "Picker", cx),
        bind("secondary-enter", ShowInHistory, "Picker", cx),
        bind("secondary-p", TogglePin, "Repositories", cx),
        bind("enter", NextMatch, "Search", cx),
        bind("shift-enter", PreviousMatch, "Search", cx),
        bind("space", ToggleStaged, "Files", cx),
        bind("right", Expand, "Files", cx),
        bind("left", Collapse, "Files", cx),
    ];
    keys.extend(crate::field::bindings(cx));
    // In a picker these move in the list, until there is text for them to
    // move in. After the field's own: of two as deep, the later one wins.
    keys.extend([
        bind("home", First, "Picker > Empty", cx),
        bind("end", Last, "Picker > Empty", cx),
        bind("left", Collapse, "Picker > Empty", cx),
        bind("right", Expand, "Picker > Empty", cx),
        bind("delete", RemoveRepo, "Repositories > Empty", cx),
    ]);
    cx.bind_keys(keys);
}
