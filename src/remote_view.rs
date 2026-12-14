//! egui toolbar controls for fetch, pull and push: buttons with ahead/behind
//! counts, live progress, Cancel, and the result of the last run.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

use crate::app::{Job, JobState};
use crate::remote::{self, RemoteOp};
use crate::shortcuts::{Action, Keymap};
use crate::worktree::WorkingStatus;

/// A remote operation ended; refs and the working copy may have changed.
pub struct Finished {
    pub ok: bool,
}

struct Running {
    op: RemoteOp,
    job: Job<(), String>,
    progress: Receiver<String>,
    cancel: Arc<AtomicBool>,
    line: String,
    percent: Option<f32>,
}

#[derive(Default)]
pub struct RemoteView {
    running: Option<Running>,
    /// Operation name and its outcome: git's summary or the error.
    last: Option<(&'static str, Result<String, String>)>,
}

impl RemoteView {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    fn start(&mut self, repo_path: &Path, op: RemoteOp) {
        if self.running.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let path: PathBuf = repo_path.to_path_buf();
        let job = {
            let op = op.clone();
            let cancel = Arc::clone(&cancel);
            Job::spawn((), move || remote::run(&path, &op, &tx, &cancel))
        };
        self.last = None;
        self.running = Some(Running { op, job, progress: rx, cancel, line: String::new(), percent: None });
    }

    /// What the Pull and Push buttons would do now: `None` when disabled.
    fn ops(status: Option<&WorkingStatus>) -> (Option<RemoteOp>, Option<RemoteOp>) {
        let branch = status.and_then(|s| s.branch.as_ref());
        let upstream = status.and_then(|s| s.upstream.as_ref());
        let pull = (branch.is_some() && upstream.is_some()).then_some(RemoteOp::Pull);
        let push = branch.map(|_| if upstream.is_some() { RemoteOp::Push } else { RemoteOp::Publish });
        (pull, push)
    }

    /// Fetch, pull or push from a keyboard shortcut, when its button is enabled.
    pub fn shortcut(&mut self, repo_path: &Path, status: Option<&WorkingStatus>, action: Action) {
        let (pull, push) = Self::ops(status);
        let op = match action {
            Action::Fetch => Some(RemoteOp::Fetch),
            Action::Pull => pull,
            Action::Push => push,
            _ => None,
        };
        if let Some(op) = op {
            self.start(repo_path, op);
        }
    }

    /// Advance a running operation. Returns `Some` once it has ended.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Finished> {
        let running = self.running.as_mut()?;
        for line in running.progress.try_iter() {
            running.percent = remote::parse_percent(&line);
            running.line = line;
        }
        running.job.poll(ctx);
        let outcome = match &running.job.state {
            JobState::Running(_) => return None,
            JobState::Done(summary) => Ok(summary.clone()),
            JobState::Failed(err) => Err(err.clone()),
        };
        let ok = outcome.is_ok();
        self.last = Some((running.op.name(), outcome));
        self.running = None;
        Some(Finished { ok })
    }

    /// Fetch / Pull / Push buttons, or progress and Cancel while one runs.
    pub fn controls(&mut self, ui: &mut egui::Ui, repo_path: &Path, status: Option<&WorkingStatus>, keymap: &Keymap) {
        if let Some(running) = &self.running {
            ui.spinner();
            let text = if running.line.is_empty() { format!("{}…", running.op.name()) } else { running.line.clone() };
            let bar = match running.percent {
                Some(p) => egui::ProgressBar::new(p),
                None => egui::ProgressBar::new(0.0).animate(true),
            };
            ui.add(bar.text(text).desired_width(320.0));
            let cancelling = running.cancel.load(Ordering::Relaxed);
            if ui.add_enabled(!cancelling, egui::Button::new("Cancel")).clicked() {
                running.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }

        let branch = status.and_then(|s| s.branch.as_ref());
        let upstream = status.and_then(|s| s.upstream.as_ref());
        let (ahead, behind) = status.map_or((0, 0), |s| (s.ahead, s.behind));

        if ui.button("Fetch").on_hover_text(keymap.tip("git fetch --all --prune", Action::Fetch)).clicked() {
            self.start(repo_path, RemoteOp::Fetch);
        }

        let pull_label = if behind > 0 { format!("Pull {}{behind}", crate::icons::ARROW_DOWN) } else { "Pull".into() };
        let pull = ui.add_enabled(branch.is_some() && upstream.is_some(), egui::Button::new(pull_label));
        let pull = match upstream {
            Some(up) => pull.on_hover_text(keymap.tip(&format!("git pull from {up}"), Action::Pull)),
            None => pull.on_disabled_hover_text("The current branch has no upstream to pull from."),
        };
        if pull.clicked() {
            self.start(repo_path, RemoteOp::Pull);
        }

        let (push_label, op) = match upstream {
            Some(_) if ahead > 0 => (format!("Push {}{ahead}", crate::icons::ARROW_UP), RemoteOp::Push),
            Some(_) => ("Push".to_string(), RemoteOp::Push),
            None => ("Publish".to_string(), RemoteOp::Publish),
        };
        let push = ui.add_enabled(branch.is_some(), egui::Button::new(push_label));
        let push = match (upstream, branch) {
            (Some(up), _) => push.on_hover_text(keymap.tip(&format!("git push to {up}"), Action::Push)),
            (None, Some(b)) => push.on_hover_text(keymap.tip(&format!("Push {b} to origin and track it"), Action::Push)),
            (None, None) => push.on_disabled_hover_text("Detached HEAD: check out a branch to push."),
        };
        if push.clicked() {
            self.start(repo_path, op);
        }

        match &self.last {
            Some((name, Ok(summary))) => {
                let response = ui.weak(format!("{} {name} done", crate::icons::CHECK));
                if !summary.is_empty() {
                    response.on_hover_text(summary);
                }
            }
            Some((name, Err(err))) => {
                let first = err.lines().next().unwrap_or_default();
                let short: String = first.chars().take(90).collect();
                let text = if short.len() < err.len() { format!("{name}: {short}…") } else { format!("{name}: {short}") };
                ui.colored_label(ui.visuals().error_fg_color, text).on_hover_text(err);
            }
            None => {}
        }
    }
}
