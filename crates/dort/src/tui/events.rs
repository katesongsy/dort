//! Input/render loop with one owned worker. Quit joins it.
use super::actions::{self, Output, Task};
use dort_core::context::HostContext;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
};

pub struct Worker {
    handle: Option<JoinHandle<dort_core::Result<Output>>>,
    progress: Receiver<super::task_surfaces::Progress>,
}
impl Worker {
    pub fn start(
        task: Task,
        host: HostContext,
        repository: Option<PathBuf>,
    ) -> std::io::Result<Self> {
        let (sender, progress) = mpsc::sync_channel(32);
        let handle = thread::Builder::new()
            .name("dort-tui-service".into())
            .spawn(move || {
                actions::perform_scoped_with_install_progress(
                    task,
                    &host,
                    repository,
                    &[],
                    |event| {
                        // Dropped/coalesced display updates never interrupt approved work.
                        let _ = sender.try_send(super::task_surfaces::Progress::from_event(event));
                        Ok(())
                    },
                    |event| {
                        let _ =
                            sender.try_send(super::task_surfaces::Progress::from_install(event));
                    },
                )
            })?;
        Ok(Self {
            handle: Some(handle),
            progress,
        })
    }
    pub fn progress(&self) -> Option<super::task_surfaces::Progress> {
        self.progress.try_iter().last()
    }
    pub fn finished(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| h.is_finished())
    }
    pub fn join(&mut self) -> std::thread::Result<dort_core::Result<Output>> {
        self.handle.take().expect("worker joined once").join()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{App, Tab};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    #[test]
    fn active_worker_keeps_input_responsive_and_is_joined_on_error_cleanup() {
        let (release, wait) = mpsc::channel();
        let (done, completed) = mpsc::channel();
        let (progress_sender, progress) = mpsc::sync_channel(1);
        let worker = Worker {
            handle: Some(thread::spawn(move || {
                progress_sender
                    .send(super::super::task_surfaces::Progress {
                        installation: false,
                        transaction_id: "test-transaction".into(),
                        boundary: "Durable checkpoint",
                        sequence: 1,
                    })
                    .unwrap();
                wait.recv().unwrap();
                done.send(()).unwrap();
                Ok(Output::Completed(actions::Completion {
                    update: crate::tui::actions::Update::Reload,
                    operation: "test",
                    transaction_id: None,
                    repository: None,
                }))
            })),
            progress,
        };
        let mut app = App::new(false);
        app.start(true);
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), 80, 24);
        let navigation_paused = app.tab == Tab::Overview && app.interaction_notice.is_some();
        app.key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            80,
            24,
        );
        let joined_exit_requested = app.exit_requested() && !app.should_quit();
        let was_waiting = !worker.finished();
        // Simulate rendering/input failure: dropping the owned worker must join it.
        let cleanup = thread::spawn(move || drop(worker));
        let cleanup_waited = completed.try_recv().is_err();
        // Release and join before asserting, so a failed input assertion cannot
        // deadlock the test while Worker::drop correctly waits for this channel.
        release.send(()).unwrap();
        cleanup.join().unwrap();
        completed.recv().unwrap();
        assert!(navigation_paused);
        assert!(joined_exit_requested && was_waiting && cleanup_waited);
    }
}
