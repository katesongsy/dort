use super::{
    actions::{Pending, Task},
    app::App,
    components::reader::ReviewScroll,
};
use crate::services::drift_diff::{self, Files};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

pub struct Comparison {
    token: u64,
    read: Option<Read>,
    pub text: Option<String>,
    pub reader: ReviewScroll,
}
pub struct Read {
    token: u64,
    files: Files,
}
pub struct Report {
    token: u64,
    text: String,
}
impl Read {
    pub fn perform(self, host: &dort_core::context::HostContext) -> Report {
        Report {
            token: self.token,
            text: self.files.render(host),
        }
    }
}

pub fn available(pending: &Pending) -> bool {
    match pending {
        Pending::Files(plan) => drift_diff::available([plan.as_ref()]),
        Pending::Batch(plan) => plan.blockers.is_empty() && drift_diff::available(&plan.items),
        _ => false,
    }
}

pub fn open(app: &mut App) {
    let Some(preview) = &mut app.preview else {
        return;
    };
    let files = match &preview.pending {
        Pending::Files(plan) => Files::from_plans([plan.as_ref()]),
        Pending::Batch(plan) => Files::from_plans(&plan.items),
        _ => None,
    };
    let Some(files) = files else {
        return;
    };
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    preview.diff = Some(Comparison {
        token,
        read: Some(Read { token, files }),
        text: None,
        reader: ReviewScroll::default(),
    });
    app.hits.invalidate_review();
}

pub fn next(app: &mut App) -> Option<Task> {
    let read = app.preview.as_mut()?.diff.as_mut()?.read.take()?;
    Some(Task::DriftDiff(read))
}

pub fn accept(app: &mut App, report: Report) {
    if let Some(diff) = app.preview.as_mut().and_then(|p| p.diff.as_mut())
        && diff.token == report.token
    {
        diff.text = Some(report.text);
    }
}
