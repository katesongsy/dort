use super::actions::{self, Data, FileList, FileStatus};
use crate::services::recovery;
use dort_core::context::HostContext;
use std::{path::PathBuf, sync::mpsc, thread};

#[derive(PartialEq, Eq)]
pub(super) enum Loading {
    List,
    Status,
}

pub(super) enum Update {
    List(FileList),
    Declarations(Box<Data>),
    Files(Box<FileStatus>),
    History(Box<recovery::Status>),
}

pub(super) fn start<'s>(
    scope: &'s thread::Scope<'s, '_>,
    host: &HostContext,
    repository: Option<PathBuf>,
) -> std::io::Result<mpsc::Receiver<Update>> {
    let (send, receive) = mpsc::channel();
    let history = send.clone();
    let context = host.clone();
    thread::Builder::new()
        .name("dort-history".into())
        .spawn_scoped(scope, move || {
            let _ = history.send(Update::History(Box::new(recovery::Status::read(&context))));
        })?;
    let host = host.clone();
    thread::Builder::new()
        .name("dort-declarations".into())
        .spawn_scoped(scope, move || {
            let data = actions::declarations(&host, repository.as_deref(), &[]);
            let Some(root) = data.repository.clone() else {
                let _ = send.send(Update::Declarations(Box::new(data)));
                return;
            };
            let mappings = data.file_declarations.clone();
            if send.send(Update::Declarations(Box::new(data))).is_err() {
                return;
            }
            thread::scope(|files| {
                let status = files.spawn(|| actions::file_status(&host, &root, &[], &mappings));
                let list = actions::file_list(&host, &root, &mappings);
                if send.send(Update::List(list)).is_ok()
                    && let Ok(status) = status.join()
                {
                    let _ = send.send(Update::Files(Box::new(status)));
                }
            });
        })?;
    Ok(receive)
}
