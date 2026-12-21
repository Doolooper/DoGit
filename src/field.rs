//! A text field, which GPUI has none of: one line (search) or several
//! (commit message). The editing itself is in `edit.rs`; this draws it and
//! handles keys, the mouse, the clipboard and input methods. Started from
//! GPUI's `input` example (Apache-2.0).

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};

use crate::edit::{self, Edit, Unit};
use crate::keys::bind;
use crate::look::pt;
use crate::theme::{Theme, color};

actions!(
    field,
    [
        Left, Right, WordLeft, WordRight, LineLeft, LineRight, Up, Down, SelectLeft, SelectRight, SelectWordLeft, SelectWordRight,
        SelectLineLeft, SelectLineRight, SelectUp, SelectDown, SelectAll, Backspace, Delete, DeleteWord, DeleteLine, Newline, Copy, Cut,
        Paste, Undo, Redo
    ]
);

/// Keys inside a field. They win over the window's, being bound deeper.
pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    let (word, line) = if cfg!(target_os = "macos") { ("alt", "cmd") } else { ("ctrl", "") };
    let mut keys = vec![
        bind("left", Left, "Field", cx),
        bind("right", Right, "Field", cx),
        bind("shift-left", SelectLeft, "Field", cx),
        bind("shift-right", SelectRight, "Field", cx),
        bind(&format!("{word}-left"), WordLeft, "Field", cx),
        bind(&format!("{word}-right"), WordRight, "Field", cx),
        bind(&format!("{word}-shift-left"), SelectWordLeft, "Field", cx),
        bind(&format!("{word}-shift-right"), SelectWordRight, "Field", cx),
        bind(&format!("{word}-backspace"), DeleteWord, "Field", cx),
        bind("home", LineLeft, "Field", cx),
        bind("end", LineRight, "Field", cx),
        bind("shift-home", SelectLineLeft, "Field", cx),
        bind("shift-end", SelectLineRight, "Field", cx),
        bind("backspace", Backspace, "Field", cx),
        bind("delete", Delete, "Field", cx),
        bind("secondary-a", SelectAll, "Field", cx),
        bind("secondary-c", Copy, "Field", cx),
        bind("secondary-x", Cut, "Field", cx),
        bind("secondary-v", Paste, "Field", cx),
        bind("secondary-z", Undo, "Field", cx),
        bind("secondary-shift-z", Redo, "Field", cx),
        bind("up", Up, "Lines", cx),
        bind("down", Down, "Lines", cx),
        bind("shift-up", SelectUp, "Lines", cx),
        bind("shift-down", SelectDown, "Lines", cx),
        bind("enter", Newline, "Lines", cx),
    ];
    if !line.is_empty() {
        keys.extend([
            bind("cmd-left", LineLeft, "Field", cx),
            bind("cmd-right", LineRight, "Field", cx),
            bind("cmd-shift-left", SelectLineLeft, "Field", cx),
            bind("cmd-shift-right", SelectLineRight, "Field", cx),
            bind("cmd-backspace", DeleteLine, "Field", cx),
        ]);
    }
    keys
}

/// The text was changed by the user.
pub struct Changed;

/// The text as last drawn, to find characters under the mouse.
struct Layout {
    /// Each line of the text (wrapped when there are several), with the byte it starts at.
    lines: Vec<(usize, WrappedLine)>,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
}

impl Layout {
    fn height(&self) -> Pixels {
        self.lines.iter().map(|(_, line)| line.size(self.line_height).height).sum::<Pixels>().max(self.line_height)
    }

    /// The top left of the character at `offset`, from the top left of the text.
    fn position(&self, offset: usize) -> Point<Pixels> {
        let mut top = px(0.0);
        for (start, line) in &self.lines {
            if offset <= start + line.len() {
                let at = line.position_for_index(offset.saturating_sub(*start), self.line_height).unwrap_or_default();
                return point(at.x, at.y + top);
            }
            top += line.size(self.line_height).height;
        }
        point(px(0.0), top)
    }

    /// The character nearest to `at`, measured from the top left of the text.
    fn offset(&self, at: Point<Pixels>) -> usize {
        let mut top = px(0.0);
        let y = at.y.max(px(0.0));
        for (start, line) in &self.lines {
            let height = line.size(self.line_height).height;
            if y < top + height {
                let inside = point(at.x.max(px(0.0)), y - top);
                return start + line.closest_index_for_position(inside, self.line_height).unwrap_or_else(|nearest| nearest);
            }
            top += height;
        }
        self.lines.last().map_or(0, |(start, line)| start + line.len())
    }
}

pub struct Field {
    focus: FocusHandle,
    edit: Edit,
    placeholder: SharedString,
    /// Several lines, wrapped; Enter adds one.
    lines: bool,
    layout: Option<Layout>,
    /// How far the text is scrolled: sideways for one line, down for several.
    scroll: Point<Pixels>,
    /// Scroll to the cursor when next drawn.
    reveal: bool,
    selecting: bool,
}

impl EventEmitter<Changed> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Field {
    pub fn new(placeholder: &'static str, lines: bool, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            edit: Edit::default(),
            placeholder: placeholder.into(),
            lines,
            layout: None,
            scroll: Point::default(),
            reveal: false,
            selecting: false,
        }
    }

    pub fn text(&self) -> &str {
        self.edit.text()
    }

    /// Empty the field, without a `Changed`.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
    }

    /// Put another text in the field, without a `Changed`.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit.reset(text);
        self.scroll = Point::default();
        cx.notify();
    }

    /// Where the cursor is, in bytes.
    pub fn cursor(&self) -> usize {
        self.edit.cursor()
    }

    /// Put `text` in place of `range` as if it was typed, with the cursor
    /// after it: a `Changed` follows.
    pub fn replace(&mut self, range: Range<usize>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |edit| edit.replace(range, text));
    }

    /// Put the cursor at `offset` (in bytes), without a selection.
    pub fn put_cursor(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.edit.move_to(offset, false);
        self.reveal = true;
        cx.notify();
    }

    /// Take the keyboard, with the text selected.
    pub fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.select_all();
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Change the text or selection, and tell whoever needs to know.
    fn act(&mut self, window: &mut Window, cx: &mut Context<Self>, act: impl FnOnce(&mut Edit)) {
        let before = self.edit.text().to_string();
        act(&mut self.edit);
        self.reveal = true;
        if self.edit.text() == before {
            window.notify_text_selection_changed(&self.focus);
        } else {
            window.notify_text_input_changed(&self.focus);
            cx.emit(Changed);
        }
        cx.notify();
    }

    /// Move the cursor `by` rows as drawn, wrapped ones included.
    fn vertical(&mut self, by: f32, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else { return };
        let at = layout.position(self.edit.cursor());
        let y = at.y + layout.line_height * (by + 0.5);
        let to = if y < px(0.0) { 0 } else { self.edit.inside(layout.offset(point(at.x, y))) };
        self.act(window, cx, |edit| edit.move_to(to, extend));
    }

    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.allowed(text);
        self.act(window, cx, |edit| edit.replace(edit.target(), &text));
    }

    /// `text` as this field takes it: a field of one line has no line breaks.
    fn allowed(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n");
        if self.lines { text } else { text.trim_end_matches('\n').replace('\n', " ") }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.edit.selection().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.edit.selected_text().to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.edit.selection().is_empty() {
            self.copy(&Copy, window, cx);
            self.insert("", window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.insert(&text, window, cx);
        }
    }

    /// The character under `at`. The layout is the text as last drawn, which
    /// may be longer than it is now, until the next frame.
    fn offset_at(&self, at: Point<Pixels>) -> usize {
        self.edit.inside(self.layout.as_ref().map_or(0, |layout| layout.offset(at - layout.bounds.origin + self.scroll)))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.selecting = event.click_count == 1;
        let at = self.offset_at(event.position);
        let extend = event.modifiers.shift;
        self.act(window, cx, |edit| match event.click_count {
            1 => edit.move_to(at, extend),
            2 => edit.select_word(at),
            _ => edit.select_all(),
        });
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.dragging() {
            let at = self.offset_at(event.position);
            self.act(window, cx, |edit| edit.move_to(at, true));
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let (true, Some(layout)) = (self.lines, &self.layout) {
            self.scroll.y -= event.delta.pixel_delta(layout.line_height).y;
            cx.stop_propagation();
            cx.notify();
        }
    }
}

/// What the system's input methods ask of a text field. Their offsets are UTF-16.
impl EntityInputHandler for Field {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let bytes = self.edit.to_bytes(&range);
        actual.replace(self.edit.to_utf16(&bytes));
        Some(self.edit.text()[bytes].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.edit.to_utf16(&self.edit.selection()), reversed: self.edit.is_reversed() })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.edit.to_bytes(&range);
        self.act(window, cx, |edit| edit.select(range));
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.edit.text().encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.edit.marked().map(|range| self.edit.to_utf16(&range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.edit.unmark();
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = range.map_or(self.edit.target(), |range| self.edit.to_bytes(&range));
        let text = self.allowed(text);
        self.act(window, cx, |edit| edit.replace(range, &text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map_or(self.edit.target(), |range| self.edit.to_bytes(&range));
        let text = self.allowed(text);
        let selected = selected.map(|range| edit::utf16_to_byte(&text, range.start)..edit::utf16_to_byte(&text, range.end));
        self.act(window, cx, |edit| edit.replace_marked(range, &text, selected));
    }

    /// Where the candidates of an input method go.
    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let at = layout.position(self.edit.to_bytes(&range).start);
        Some(Bounds::new(bounds.origin + at - self.scroll, size(px(1.0), layout.line_height)))
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let offset = self.offset_at(at);
        Some(self.edit.to_utf16(&(0..offset)).end)
    }
}

/// Draws the text, selection and cursor of a `Field` in the space it is given.
struct FieldText(Entity<Field>);

impl Element for FieldText {
    type RequestLayoutState = ();
    type PrepaintState = Option<Layout>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = if self.0.read(cx).lines { relative(1.0).into() } else { window.line_height().into() };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Layout> {
        let theme = Theme::of(window, cx);
        let style = window.text_style();
        let line_height = window.line_height();
        let field = self.0.read(cx);
        let edit = &field.edit;
        let empty = edit.text().is_empty();
        let text = if empty { field.placeholder.clone() } else { SharedString::from(edit.text().to_string()) };

        // Cut the text where the selection or the composed part starts or ends.
        let (selection, marked) = if empty { (0..0, 0..0) } else { (edit.selection(), edit.marked().unwrap_or_default()) };
        let mut cuts = [0, selection.start, selection.end, marked.start, marked.end, text.len()];
        cuts.sort_unstable();
        let runs: Vec<TextRun> = cuts
            .windows(2)
            .filter(|cut| cut[0] < cut[1])
            .map(|cut| TextRun {
                len: cut[1] - cut[0],
                font: style.font(),
                color: if empty { color(theme.weak) } else { style.color },
                background_color: selection.contains(&cut[0]).then(|| color(theme.selection)),
                underline: marked.contains(&cut[0]).then(|| UnderlineStyle { color: Some(style.color), thickness: px(1.0), wavy: false }),
                strikethrough: None,
            })
            .collect();
        let wrap = field.lines.then_some(bounds.size.width);
        let shaped = window.text_system().shape_text(text, style.font_size.to_pixels(window.rem_size()), &runs, wrap, None).ok()?;
        let mut start = 0;
        let lines = shaped.into_iter().map(|line| {
            let at = start;
            start += line.len() + 1;
            (at, line)
        });
        let layout = Layout { lines: lines.collect(), line_height, bounds };

        // Keep the cursor in sight, and never scroll past the end.
        let cursor = if empty { Point::default() } else { layout.position(edit.cursor()) };
        let width = if field.lines { px(0.0) } else { layout.lines.first().map_or(px(0.0), |(_, line)| line.width()) + px(2.0) };
        let room = point((width - bounds.size.width).max(px(0.0)), (layout.height() - bounds.size.height).max(px(0.0)));
        self.0.update(cx, |field, _| {
            if std::mem::take(&mut field.reveal) {
                let (right, bottom) = (cursor.x + px(2.0) - bounds.size.width, cursor.y + line_height - bounds.size.height);
                field.scroll = point(field.scroll.x.min(cursor.x).max(right), field.scroll.y.min(cursor.y).max(bottom));
            }
            field.scroll = point(field.scroll.x.clamp(px(0.0), room.x), field.scroll.y.clamp(px(0.0), room.y));
        });
        Some(layout)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut Option<Layout>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(layout) = layout.take() else { return };
        let field = self.0.read(cx);
        let (focus, scroll, cursor, empty) = (field.focus.clone(), field.scroll, field.edit.cursor(), field.edit.text().is_empty());
        let show_cursor = focus.is_focused(window) && field.edit.selection().is_empty();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        let origin = bounds.origin - scroll;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let mut at = origin;
            for (_, line) in &layout.lines {
                // Painting fails only for a glyph the system can't draw; the rest is still worth showing.
                let _ = line.paint_background(at, layout.line_height, TextAlign::Left, None, window, cx);
                let _ = line.paint(at, layout.line_height, TextAlign::Left, None, window, cx);
                at.y += line.size(layout.line_height).height;
            }
            if show_cursor {
                let at = if empty { Point::default() } else { layout.position(cursor) };
                let theme = Theme::of(window, cx);
                window.paint_quad(fill(Bounds::new(origin + at, size(px(1.5), layout.line_height)), color(theme.text)));
            }
        });
        self.0.update(cx, |field, _| field.layout = Some(layout));
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window, cx);
        let border = if self.focus.is_focused(window) { theme.palette.badge_current } else { theme.line };
        let moves = |act: fn(&mut Edit)| move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.act(window, cx, act);
        macro_rules! on {
            ($el:expr, $($action:ident => $act:expr),+ $(,)?) => {{
                $el$(.on_action(cx.listener({ let act = moves($act); move |this, _: &$action, window, cx| act(this, window, cx) })))+
            }};
        }
        let context = match (self.lines, self.edit.text().is_empty()) {
            (true, _) => "Field Lines",
            (false, true) => "Field Empty",
            (false, false) => "Field",
        };
        let field = div()
            .key_context(context)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .px_2()
            .py(pt(4.0))
            .rounded(pt(4.0))
            .border_1()
            .border_color(color(border))
            .bg(color(theme.field))
            .when(self.lines, |el| el.h_full())
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|this, _: &Up, window, cx| this.vertical(-1.0, false, window, cx)))
            .on_action(cx.listener(|this, _: &Down, window, cx| this.vertical(1.0, false, window, cx)))
            .on_action(cx.listener(|this, _: &SelectUp, window, cx| this.vertical(-1.0, true, window, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, window, cx| this.vertical(1.0, true, window, cx)))
            .on_action(cx.listener(|this, _: &Newline, window, cx| this.insert("\n", window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::wheel));
        let field = on!(field,
            Left => |e| e.left(Unit::Char, false),
            Right => |e| e.right(Unit::Char, false),
            WordLeft => |e| e.left(Unit::Word, false),
            WordRight => |e| e.right(Unit::Word, false),
            LineLeft => |e| e.left(Unit::Line, false),
            LineRight => |e| e.right(Unit::Line, false),
            SelectLeft => |e| e.left(Unit::Char, true),
            SelectRight => |e| e.right(Unit::Char, true),
            SelectWordLeft => |e| e.left(Unit::Word, true),
            SelectWordRight => |e| e.right(Unit::Word, true),
            SelectLineLeft => |e| e.left(Unit::Line, true),
            SelectLineRight => |e| e.right(Unit::Line, true),
            SelectAll => |e| e.select_all(),
            Backspace => |e| e.backspace(Unit::Char),
            Delete => |e| e.delete(Unit::Char),
            DeleteWord => |e| e.backspace(Unit::Word),
            DeleteLine => |e| e.backspace(Unit::Line),
            Undo => |e| e.undo(),
            Redo => |e| e.redo(),
        );
        field.child(FieldText(cx.entity()))
    }
}
