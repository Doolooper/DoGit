//! The default shortcuts, the same as the egui app's (`shortcuts.rs` there,
//! which uses egui's key types).

use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, actions};

actions!(
    dogit,
    [
        Open, Reload, Quit, ShowHistory, ShowChanges, Search, CloseSearch, NextMatch, PreviousMatch, Up, Down, PageUp, PageDown, First,
        Last, Expand, Collapse, ToggleStaged, StageAll, UnstageAll, Commit
    ]
);

/// A shortcut that works inside `context` (a `key_context` in a view; "" for everywhere).
/// `KeyBinding::new` would not know `secondary` (Cmd on macOS, Ctrl elsewhere).
pub fn bind(key: &str, action: impl Action, context: &str, cx: &App) -> KeyBinding {
    let context = (!context.is_empty()).then(|| Rc::new(KeyBindingContextPredicate::parse(context).expect("a valid key context")));
    KeyBinding::load(key, Box::new(action), context, false, None, cx).expect("a valid shortcut")
}

pub fn init(cx: &mut App) {
    let mut keys = vec![
        bind("secondary-o", Open, "", cx),
        bind("secondary-r", Reload, "", cx),
        bind("f5", Reload, "", cx),
        bind("secondary-q", Quit, "", cx),
        bind("secondary-1", ShowHistory, "", cx),
        bind("secondary-2", ShowChanges, "", cx),
        bind("secondary-f", Search, "", cx),
        bind("escape", CloseSearch, "", cx),
        bind("up", Up, "", cx),
        bind("down", Down, "", cx),
        bind("pageup", PageUp, "", cx),
        bind("pagedown", PageDown, "", cx),
        bind("home", First, "", cx),
        bind("end", Last, "", cx),
        bind("secondary-shift-s", StageAll, "", cx),
        bind("secondary-shift-u", UnstageAll, "", cx),
        bind("secondary-enter", Commit, "", cx),
        bind("enter", NextMatch, "Search", cx),
        bind("shift-enter", PreviousMatch, "Search", cx),
        bind("space", ToggleStaged, "Files", cx),
        bind("right", Expand, "Files", cx),
        bind("left", Collapse, "Files", cx),
    ];
    keys.extend(crate::field::bindings(cx));
    cx.bind_keys(keys);
}
