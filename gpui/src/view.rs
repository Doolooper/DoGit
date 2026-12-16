//! The window: toolbar, history, commit details with its changed files, and
//! the diff of one file. Git work runs on GPUI's background threads.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use gix::ObjectId;
use gpui::{
    Action, App, ClickEvent, Context, DragMoveEvent, Empty, FocusHandle, Focusable, Hsla, KeyBinding, ListHorizontalSizingBehavior, PathPromptOptions, Pixels,
    ScrollHandle, ScrollStrategy, SharedString, Task, UniformListScrollHandle, Window, actions, div, prelude::*, px, uniform_list,
};

use crate::badges::{BadgeRules, RowBadges};
use crate::diff::{self, FileChange, FileDiff, LineKind};
use crate::git::{self, CommitText, RepoData};
use crate::graph::{self, Graph};
use crate::parts::{self, LANE_WIDTH, MAX_GRAPH_LANES};
use crate::theme::{Theme, alpha, color};

actions!(dogit, [Open, Reload, Up, Down, PageUp, PageDown, First, Last, Quit]);

/// The default shortcuts.
pub fn bind_keys(cx: &mut App) {
    let keys: [(&str, Box<dyn Action>); 9] = [
        ("secondary-o", Box::new(Open)),
        ("secondary-r", Box::new(Reload)),
        ("secondary-q", Box::new(Quit)),
        ("up", Box::new(Up)),
        ("down", Box::new(Down)),
        ("pageup", Box::new(PageUp)),
        ("pagedown", Box::new(PageDown)),
        ("home", Box::new(First)),
        ("end", Box::new(Last)),
    ];
    // `load` rather than `new`: only it knows `secondary` (Cmd on macOS, Ctrl elsewhere).
    let keys = keys.map(|(key, action)| KeyBinding::load(key, action, None, false, None, cx).expect("a valid shortcut"));
    cx.bind_keys(keys);
}

const ROW: f32 = 24.0;
const DIFF_ROW: f32 = 18.0;

struct Loaded {
    repo: RepoData,
    graph: Graph,
    badges: HashMap<ObjectId, RowBadges>,
}

fn load(path: PathBuf) -> anyhow::Result<Loaded> {
    let repo = git::load(&path)?;
    let graph = graph::layout(&repo.commits);
    let badges = BadgeRules::new(&repo).all(&repo.labels);
    Ok(Loaded { repo, graph, badges })
}

enum State {
    Empty,
    Loading(PathBuf),
    Failed(String),
    Ready(Box<Loaded>),
}

/// The selected commit; its parts fill in as they are read.
struct Selected {
    row: usize,
    text: Option<CommitText>,
    files: Result<Vec<FileChange>, String>,
    file: Option<usize>,
    diff: Option<Result<FileDiff, String>>,
}

/// The borders that can be dragged.
#[derive(Clone, Copy, PartialEq)]
enum Split {
    Details,
    Diff,
}

pub struct DoGit {
    focus: FocusHandle,
    state: State,
    selected: Option<Selected>,
    history: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    details_scroll: ScrollHandle,
    details_width: Pixels,
    diff_height: Pixels,
    /// The job that reads a repository, and the one for the selection.
    /// Replacing one cancels it.
    loading: Task<()>,
    reading: Task<()>,
    started: Instant,
    timings: bool,
}

impl DoGit {
    pub fn new(path: Option<PathBuf>, started: Instant, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            focus: cx.focus_handle(),
            state: State::Empty,
            selected: None,
            history: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            details_scroll: ScrollHandle::new(),
            details_width: px(380.0),
            diff_height: px(300.0),
            loading: Task::ready(()),
            reading: Task::ready(()),
            started,
            timings: std::env::var_os("DOGIT_TIMINGS").is_some(),
        };
        if let Some(path) = path {
            this.load(path, cx);
        }
        this
    }

    fn timing(&self, what: &str) {
        if self.timings {
            eprintln!("{what}: {:.0} ms", self.started.elapsed().as_secs_f64() * 1000.0);
        }
    }

    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // Keep showing the history while it is read again.
        if !matches!(&self.state, State::Ready(loaded) if loaded.repo.path == path) {
            self.state = State::Loading(path.clone());
            self.selected = None;
        }
        let job = cx.background_spawn(async move { load(path) });
        self.loading = cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                this.loaded(result, cx);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn loaded(&mut self, result: anyhow::Result<Loaded>, cx: &mut Context<Self>) {
        let previous = self.selected_id();
        match result {
            Ok(loaded) => {
                let row = previous.and_then(|id| loaded.repo.index_of.get(&id).copied());
                self.state = State::Ready(Box::new(loaded));
                self.timing("history ready");
                if row != self.selected.as_ref().map(|s| s.row) {
                    self.selected = None;
                    if let Some(row) = row {
                        self.select(row, cx);
                    }
                }
            }
            Err(error) => {
                self.state = State::Failed(format!("{error:#}"));
                self.selected = None;
            }
        }
    }

    fn selected_id(&self) -> Option<ObjectId> {
        let State::Ready(loaded) = &self.state else { return None };
        Some(loaded.repo.commits.get(self.selected.as_ref()?.row)?.id)
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(commit) = loaded.repo.commits.get(row) else { return };
        let (id, handle) = (commit.id, loaded.repo.handle.clone());
        self.history.scroll_to_item(row, ScrollStrategy::Nearest);
        self.selected = Some(Selected { row, text: None, files: Ok(Vec::new()), file: None, diff: None });
        let job = cx.background_spawn(async move {
            let repo = handle.to_thread_local();
            (git::commit_text(&repo, id), diff::commit_changes(&repo, id))
        });
        self.reading = cx.spawn(async move |this, cx| {
            let (text, files) = job.await;
            this.update(cx, |this, cx| {
                let Some(selected) = &mut this.selected else { return };
                selected.text = text.ok();
                selected.files = files.map_err(|e| format!("{e:#}"));
                if selected.files.as_ref().is_ok_and(|files| !files.is_empty()) {
                    this.select_file(0, cx);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn select_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let Some(selected) = &mut self.selected else { return };
        let Some(change) = selected.files.as_ref().ok().and_then(|files| files.get(index)).cloned() else { return };
        selected.file = Some(index);
        selected.diff = None;
        self.diff_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        let handle = loaded.repo.handle.clone();
        let job = cx.background_spawn(async move { diff::file_diff(&handle.to_thread_local(), &change) });
        self.reading = cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                if let Some(selected) = &mut this.selected {
                    selected.diff = Some(result.map_err(|e| format!("{e:#}")));
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Move the selection by `by` rows; from nothing selected, to the first.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let State::Ready(loaded) = &self.state else { return };
        let last = loaded.repo.commits.len().saturating_sub(1);
        let row = self.selected.as_ref().map_or(0, |s| s.row.saturating_add_signed(by).min(last));
        self.select(row, cx);
    }

    /// Rows that fit in the history, less one to keep the place.
    fn page(&self) -> isize {
        let height = self.history.0.borrow().base_handle.bounds().size.height;
        ((height / px(ROW)) as isize - 1).max(1)
    }

    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| this.load(path, cx)).ok();
            }
        })
        .detach();
    }

    fn reload(&mut self, _: &Reload, _: &mut Window, cx: &mut Context<Self>) {
        if let State::Ready(loaded) = &self.state {
            self.load(loaded.repo.path.clone(), cx);
        }
    }

    fn button(id: &'static str, label: &'static str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        let (hover, line) = (color(theme.hover), color(theme.line));
        div().id(id).px_2().py(px(2.0)).rounded(px(4.0)).border_1().border_color(line).hover(move |el| el.bg(hover)).child(label)
    }

    fn toolbar(&self, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, detail) = match &self.state {
            State::Ready(loaded) => {
                let repo = &loaded.repo;
                let name = repo.path.file_name().unwrap_or(repo.path.as_os_str()).to_string_lossy().into_owned();
                let head = repo.head_branch.clone().unwrap_or_else(|| "detached HEAD".into());
                (name, format!("{head}  ·  {} commits", repo.commits.len()))
            }
            State::Loading(path) => (path.display().to_string(), "Loading…".into()),
            State::Empty | State::Failed(_) => ("DoGit".into(), String::new()),
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(38.0))
            .px_3()
            .border_b_1()
            .border_color(color(theme.line))
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(name))
            .child(div().flex_1().text_color(color(theme.weak)).child(detail))
            .child(Self::button("reload", "Reload", theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.reload(&Reload, window, cx))))
            .child(Self::button("open", "Open…", theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open(&Open, window, cx))))
    }

    fn history(&self, loaded: &Loaded, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let lanes = loaded.graph.max_width().clamp(1, MAX_GRAPH_LANES);
        let graph_width = lanes as f32 * LANE_WIDTH + LANE_WIDTH / 2.0;
        let rows = uniform_list(
            "history",
            loaded.repo.commits.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let State::Ready(loaded) = &this.state else { return Vec::new() };
                let selected = this.selected.as_ref().map(|s| s.row);
                range.map(|i| history_row(loaded, i, selected == Some(i), graph_width, theme, cx)).collect()
            }),
        )
        .size_full()
        .track_scroll(&self.history);
        let handle = self.history.0.borrow().base_handle.clone();
        div().relative().flex_1().min_h_0().child(rows).child(parts::scrollbar("history-bar", &handle, theme))
    }

    fn details(&self, loaded: &Loaded, selected: &Selected, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let commit = &loaded.repo.commits[selected.row];
        let email = selected.text.as_ref().map(|t| format!(" <{}>", t.author_email)).unwrap_or_default();
        let body: SharedString = selected.text.as_ref().map(|t| git::message_body(&t.message).to_owned()).unwrap_or_default().into();
        let weak = color(theme.weak);
        let field = |name: &'static str, value: String| div().flex().gap_2().child(div().w(px(52.0)).flex_shrink_0().text_color(weak).child(name)).child(value);
        let parents = commit.parents.iter().enumerate().map(|(n, parent)| {
            let row = loaded.repo.index_of.get(parent).copied();
            div()
                .id(("parent", n))
                .font(parts::mono())
                .text_color(color(theme.renamed))
                .cursor_pointer()
                .child(parent.to_hex_with_len(8).to_string())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(row) = row {
                        this.select(row, cx);
                    }
                }))
        });
        let files = match &selected.files {
            Err(error) => div().text_color(color(theme.deleted)).child(error.clone()),
            Ok(files) => div().flex().flex_col().children(files.iter().enumerate().map(|(i, file)| {
                let hover = color(theme.hover);
                div()
                    .id(("file", i))
                    .flex()
                    .gap_2()
                    .px_3()
                    .h(px(22.0))
                    .items_center()
                    .map(|el| if selected.file == Some(i) { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
                    .child(div().w(px(12.0)).flex_shrink_0().text_color(theme.change(file.kind)).child(file.kind.letter()))
                    .child(div().truncate().child(file.path.clone()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select_file(i, cx)))
            })),
        };
        let content = div()
            .id("details")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.details_scroll)
            .flex()
            .flex_col()
            .gap_2()
            .py_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(commit.summary.clone()))
                    .when(!body.is_empty(), |el| el.child(body))
                    .child(field("Commit", commit.id.to_string()))
                    .child(field("Author", format!("{}{email}", commit.author_name)))
                    .child(field("Date", git::format_time(commit.time_seconds, commit.time_offset)))
                    .child(div().flex().gap_2().child(div().w(px(52.0)).text_color(weak).child("Parents")).children(parents)),
            )
            .child(files);
        div()
            .relative()
            .flex_shrink_0()
            .w(self.details_width)
            .h_full()
            .border_l_1()
            .border_color(color(theme.line))
            .child(content)
            .child(parts::scrollbar("details-bar", &self.details_scroll, theme))
            .child(splitter(Split::Details))
    }

    fn diff(&self, selected: &Selected, theme: &'static Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let file = selected.files.as_ref().ok().and_then(|files| files.get(selected.file?));
        let note = |text: String, color: Hsla| div().p_3().text_color(color).child(text).into_any_element();
        let mut counts = None;
        let body = match &selected.diff {
            None => Empty.into_any_element(),
            Some(Err(error)) => note(error.clone(), color(theme.deleted)),
            Some(Ok(FileDiff { note: Some(text), .. })) => note(text.clone(), color(theme.weak)),
            Some(Ok(diff)) => {
                counts = Some((diff.additions, diff.deletions));
                // The list is as wide as its longest line.
                let widest = (0..diff.lines.len()).max_by_key(|&i| diff.lines[i].text.chars().count());
                let lines = uniform_list(
                    "diff",
                    diff.lines.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                        let Some(Selected { diff: Some(Ok(diff)), .. }) = &this.selected else { return Vec::new() };
                        range.map(|i| diff_row(diff, i, theme)).collect()
                    }),
                )
                .with_width_from_item(widest)
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .size_full()
                .track_scroll(&self.diff_scroll);
                let handle = self.diff_scroll.0.borrow().base_handle.clone();
                div().relative().size_full().child(lines).child(parts::scrollbar("diff-bar", &handle, theme)).into_any_element()
            }
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h(self.diff_height)
            .border_t_1()
            .border_color(color(theme.line))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .when_some(file, |el, file| {
                        el.child(div().text_color(theme.change(file.kind)).child(file.kind.letter())).child(file.path.clone())
                    })
                    .when_some(counts, |el, (added, deleted)| {
                        el.child(div().text_color(color(theme.added)).child(format!("+{added}")))
                            .child(div().text_color(color(theme.deleted)).child(format!("−{deleted}")))
                    }),
            )
            .child(div().flex_1().min_h_0().child(body))
            .child(splitter(Split::Diff))
    }
}

/// The strip on a panel's edge that resizes it. Each needs its own id: GPUI keeps
/// the state of a drag by id, and two strips with one id would share it.
fn splitter(split: Split) -> impl IntoElement {
    let strip = div().id(("splitter", split as usize)).absolute().top_0().left_0();
    let strip = match split {
        Split::Details => strip.w(px(5.0)).h_full().cursor_col_resize(),
        Split::Diff => strip.h(px(5.0)).w_full().cursor_row_resize(),
    };
    strip.on_drag(split, |_, _, _, cx| cx.new(|_| Empty))
}

fn history_row(loaded: &Loaded, i: usize, selected: bool, graph_width: f32, theme: &'static Theme, cx: &mut Context<DoGit>) -> impl IntoElement + use<> {
    let commit = &loaded.repo.commits[i];
    let (weak, hover) = (color(theme.weak), color(theme.hover));
    div()
        .id(i)
        .flex()
        .items_center()
        .w_full()
        .h(px(ROW))
        .map(|el| if selected { el.bg(color(theme.selection)) } else { el.hover(move |el| el.bg(hover)) })
        .child(parts::graph_cell(loaded.graph.row(i), graph_width, theme))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap_2()
                .items_center()
                .when_some(loaded.badges.get(&commit.id), |el, row| el.child(parts::badges(row, theme)))
                .child(div().flex_1().truncate().child(commit.summary.clone())),
        )
        .child(div().w(px(150.0)).pl_3().flex_shrink_0().truncate().child(commit.author_name.clone()))
        .child(div().w(px(130.0)).pl_2().flex_shrink_0().text_color(weak).child(git::format_time(commit.time_seconds, commit.time_offset)))
        .child(div().w(px(80.0)).flex_shrink_0().font(parts::mono()).text_size(px(12.0)).text_color(weak).child(commit.id.to_hex_with_len(8).to_string()))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(i, cx)))
}

fn diff_row(diff: &FileDiff, i: usize, theme: &'static Theme) -> impl IntoElement + use<> {
    let line = &diff.lines[i];
    let (bg, sign) = match line.kind {
        LineKind::Hunk => (Some(theme.diff_hunk_bg), ""),
        LineKind::Added => (Some(theme.diff_added_bg), "+"),
        LineKind::Removed => (Some(theme.diff_removed_bg), "−"),
        LineKind::Context => (None, ""),
    };
    let weak = color(theme.weak);
    let number = |no: Option<u32>| div().w(px(48.0)).flex_shrink_0().text_right().text_color(weak).child(no.map(|n| n.to_string()).unwrap_or_default());
    let code = match line.kind {
        LineKind::Hunk => div().text_color(weak).child(line.text.clone()),
        _ => div().child(parts::code_line(&line.text, diff.lang, line.state, theme)),
    };
    div()
        .flex()
        .items_center()
        .min_w_full()
        .h(px(DIFF_ROW))
        .whitespace_nowrap()
        .font(parts::mono())
        .text_size(px(12.0))
        .when_some(bg, |el, bg| el.bg(alpha(bg)))
        .child(number(line.old_no))
        .child(number(line.new_no))
        .child(div().w(px(20.0)).flex_shrink_0().text_center().child(sign))
        .child(code.pr_4())
}

impl Focusable for DoGit {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DoGit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window, cx);
        self.timing("drawing");
        let centered = |text: String| div().flex_1().flex().items_center().justify_center().text_color(color(theme.weak)).child(text).into_any_element();
        let body = match &self.state {
            State::Empty => centered("No repository open".into()),
            State::Loading(_) => centered("Reading the history…".into()),
            State::Failed(error) => centered(error.clone()),
            State::Ready(loaded) => div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(self.history(loaded, theme, cx))
                        .when_some(self.selected.as_ref(), |el, selected| el.child(self.diff(selected, theme, cx))),
                )
                .when_some(self.selected.as_ref(), |el, selected| el.child(self.details(loaded, selected, theme, cx)))
                .into_any_element(),
        };
        div()
            .id("dogit")
            .key_context("DoGit")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::reload))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.step(-this.page(), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.step(this.page(), cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.step(isize::MAX, cx)))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Split>, _, cx| {
                let (at, bounds) = (event.event.position, event.bounds);
                match event.drag(cx) {
                    Split::Details => this.details_width = (bounds.right() - at.x).clamp(px(240.0), bounds.size.width * 0.6),
                    Split::Diff => this.diff_height = (bounds.bottom() - at.y).clamp(px(80.0), bounds.size.height * 0.75),
                }
                cx.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(color(theme.panel))
            .text_color(color(theme.text))
            .text_size(px(13.0))
            .child(self.toolbar(theme, cx))
            .child(body)
    }
}

/// The window driven with simulated input, drawn without a screen.
#[cfg(test)]
mod tests {
    use gpui::{Entity, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, size};

    use super::*;
    use crate::worktree::tests_support::{TempDir, git, temp_repo};

    /// The window on a repository of 60 commits that each add a file; row 0 is commit 59.
    fn open(cx: &mut TestAppContext) -> (TempDir, Entity<DoGit>, &mut VisualTestContext) {
        let (tmp, repo) = temp_repo();
        for i in 0..60 {
            std::fs::write(repo.join(format!("f{i}.rs")), "let a = 1;\n").unwrap();
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", &format!("commit {i}")]);
        }
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let view = DoGit::new(Some(repo), Instant::now(), cx);
            view.focus.focus(window, cx);
            view
        });
        cx.simulate_resize(size(px(1280.0), px(800.0)));
        cx.run_until_parked();
        (tmp, view, cx)
    }

    fn row(view: &Entity<DoGit>, cx: &mut VisualTestContext) -> Option<usize> {
        view.read_with(cx, |view, _| view.selected.as_ref().map(|s| s.row))
    }

    #[gpui::test]
    fn click_and_keys_select_a_commit_and_read_its_diff(cx: &mut TestAppContext) {
        let (_tmp, view, cx) = open(cx);
        assert_eq!(row(&view, cx), None);
        // The second row, below the toolbar.
        cx.simulate_click(point(px(400.0), px(38.0 + ROW * 1.5)), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(row(&view, cx), Some(1));
        cx.simulate_keystrokes("down down up");
        cx.run_until_parked();
        assert_eq!(row(&view, cx), Some(2));
        view.read_with(cx, |view, _| {
            let selected = view.selected.as_ref().unwrap();
            assert_eq!(selected.files.as_ref().unwrap()[0].path, "f57.rs");
            assert_eq!(selected.diff.as_ref().unwrap().as_ref().unwrap().additions, 1);
        });
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        assert_eq!(row(&view, cx), Some(59));
    }

    #[gpui::test]
    fn wheel_scrolls_the_history(cx: &mut TestAppContext) {
        let (_tmp, view, cx) = open(cx);
        let offset = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.history.0.borrow().base_handle.offset().y);
        let at = point(px(400.0), px(300.0));
        for delta in [ScrollDelta::Lines(point(0.0, -3.0)), ScrollDelta::Pixels(point(px(0.0), px(-50.0)))] {
            let before = offset(cx);
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.simulate_event(ScrollEvent { position: at, delta, ..Default::default() });
            cx.run_until_parked();
            assert!(offset(cx) < before, "{delta:?} moved nothing");
        }
    }

    #[gpui::test]
    fn each_edge_resizes_its_own_panel(cx: &mut TestAppContext) {
        let (_tmp, view, cx) = open(cx);
        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        let sizes = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| (view.details_width, view.diff_height));
        let drag = |from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(from + (to - from) * 0.5, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        };
        assert_eq!(sizes(cx), (px(380.0), px(300.0)));
        drag(point(px(1280.0 - 378.0), px(600.0)), point(px(800.0), px(600.0)), cx);
        assert_eq!(sizes(cx), (px(480.0), px(300.0)));
        drag(point(px(400.0), px(502.0)), point(px(400.0), px(400.0)), cx);
        assert_eq!(sizes(cx), (px(480.0), px(400.0)));
    }
}
