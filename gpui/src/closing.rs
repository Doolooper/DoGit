//! What closing the window does: hide it, with DoGit running on in the menu
//! bar or tray (`tray.rs`), or quit. The first time it asks.

use std::time::Duration;

use gpui::{ActivationPolicy, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseDownEvent, Task, Window, div, prelude::*};

use crate::config::CloseToTray;
use crate::keys::{self, Cancel, Confirm};
use crate::parts;
use crate::settings::Settings;
use crate::shortcuts::Action;
use crate::theme::{Theme, color};
use crate::tray;

/// The question closed; the keyboard goes back to what had it.
pub struct Closed(pub Option<FocusHandle>);

pub struct Closing {
    focus: FocusHandle,
    settings: Entity<Settings>,
    /// Where DoGit can stay: without a tray, closing quits.
    has_tray: bool,
    hidden: bool,
    /// Leaves full screen, then hides.
    hiding: Task<()>,
    /// The question is open; what had the keyboard before it.
    asking: Option<Option<FocusHandle>>,
}

impl EventEmitter<Closed> for Closing {}

impl Focusable for Closing {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Closing {
    pub fn new(settings: Entity<Settings>, cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle(), settings, has_tray: false, hidden: false, hiding: Task::ready(()), asking: None }
    }

    pub fn set_tray(&mut self, has_tray: bool, cx: &mut Context<Self>) {
        self.has_tray = has_tray;
        self.settings.update(cx, |settings, cx| settings.set_tray(has_tray, cx));
    }

    #[cfg(test)]
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    #[cfg(test)]
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// The window's close button was pressed. True to let it close, which quits.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.has_tray {
            return true;
        }
        match self.settings.update(cx, Settings::close_to_tray) {
            CloseToTray::No => return true,
            CloseToTray::Yes => self.hide(window, cx),
            CloseToTray::Ask if self.asking.is_none() => {
                self.asking = Some(window.focused(cx));
                self.focus.focus(window, cx);
                cx.notify();
            }
            CloseToTray::Ask => {}
        }
        false
    }

    /// The window was opened without being shown.
    pub fn started_hidden(&mut self) {
        self.hidden = true;
    }

    /// Hide the window. On macOS DoGit leaves the Dock too, as menu bar apps do.
    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hidden = true;
        if !window.is_fullscreen() {
            return hide_now(window, cx);
        }
        // macOS does not hide an app in full screen, and forgets it when asked
        // while the window moves out of it: so ask until that is over.
        window.toggle_fullscreen();
        self.hiding = cx.spawn_in(window, async move |_, cx| {
            let mut asked = 0;
            for _ in 0..80 {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let left = cx.update(|window, cx| {
                    let left = !window.is_fullscreen();
                    if left {
                        hide_now(window, cx);
                    }
                    left
                });
                match left {
                    Ok(left) if asked < 20 => asked += usize::from(left),
                    _ => return,
                }
            }
        });
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hiding = Task::ready(());
        // Also when it was to start hidden, but there is no tray.
        if std::mem::take(&mut self.hidden) || !self.has_tray {
            cx.set_activation_policy(ActivationPolicy::Regular);
            set_visible(true, window, cx);
        }
        cx.activate(true);
        window.activate_window();
    }

    /// Neither: the window stays, and asks again the next time.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.asking.take() {
            cx.emit(Closed(before));
            cx.notify();
        }
    }

    fn answer(&mut self, choice: CloseToTray, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(cx);
        self.settings.update(cx, |settings, cx| settings.set_close_to_tray(choice, cx));
        if choice == CloseToTray::Yes {
            self.hide(window, cx);
        } else {
            cx.quit();
        }
    }
}

impl Render for Closing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.asking.is_none() {
            return gpui::Empty.into_any_element();
        }
        let theme = Theme::of(window, cx);
        let place = tray::place();
        let quit_key = keys::labels(Action::Quit, cx).first().map(|key| format!(", or with {key}")).unwrap_or_default();
        let button = |id: &'static str, label: &'static str, choice: CloseToTray, cx: &mut Context<Self>| {
            parts::button(id, label, true, theme).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.answer(choice, window, cx))).debug_selector(|| id.into())
        };
        let panel = parts::dialog_panel(format!("Keep DoGit in the {place}?"), theme)
            .child(format!("Closing the window can leave DoGit running in the {place}, ready to open again at once. Quit it from the {place} icon{quit_key}."))
            .child(div().text_color(color(theme.weak)).child("You can change this later in the settings menu."))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button("quit", "Quit", CloseToTray::No, cx))
                    .child(button("keep-running", "Keep running", CloseToTray::Yes, cx)),
            )
            .key_context("Dialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.answer(CloseToTray::Yes, window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)));
        parts::over_window(panel, cx.listener(|this, _: &MouseDownEvent, _, cx| this.cancel(cx)), window).into_any_element()
    }
}

fn hide_now(window: &Window, cx: &mut App) {
    set_visible(false, window, cx);
    cx.set_activation_policy(ActivationPolicy::Accessory);
}

/// GPUI can hide the app, which its Windows part does not do: there the window is hidden itself.
#[cfg(windows)]
fn set_visible(visible: bool, window: &Window, _: &App) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindowAsync(window: isize, command: i32) -> i32;
    }
    const HIDE: i32 = 0;
    const SHOW: i32 = 5;
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        // Not `ShowWindow`, which would call back into GPUI while it is busy here.
        // SAFETY: the handle is of a window that is open.
        unsafe { ShowWindowAsync(handle.hwnd.get(), if visible { SHOW } else { HIDE }) };
    }
}

/// The app comes back with its window when it is activated.
#[cfg(not(windows))]
fn set_visible(visible: bool, _: &Window, cx: &App) {
    // GPUI's test platform cannot hide.
    if !visible && !cfg!(test) {
        cx.hide();
    }
}

/// For the tray's icon.
#[cfg(any(windows, target_os = "macos"))]
pub fn decode_png(png: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().ok()?;
    let mut rgba = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut rgba).ok()?;
    rgba.truncate(info.buffer_size());
    (info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight).then_some((rgba, info.width, info.height))
}

/// There is no tray there.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn decode_png(_: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    None
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    #[test]
    fn reads_the_icons_of_the_tray() {
        for (png, side) in [(&include_bytes!("../../assets/icon/tray-64.png")[..], 64), (&include_bytes!("../../assets/icon/icon-32.png")[..], 32)] {
            let (rgba, width, height) = super::decode_png(png).unwrap();
            assert_eq!((width, height, rgba.len()), (side, side, (side * side * 4) as usize));
            assert!(rgba.chunks(4).any(|pixel| pixel[3] == 255));
        }
        assert!(super::decode_png(b"no picture").is_none());
    }
}
