//! Work that an editor runs on a thread of its own.

use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread::{self, JoinHandle},
};

use eframe::egui::Context;

use crate::process::CancelToken;

/// Cancelled when dropped.
pub struct Background<T> {
    result: Receiver<Result<T, String>>,
    cancel: CancelToken,
    thread: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> Background<T> {
    pub fn start(
        ctx: &Context,
        work: impl FnOnce(&CancelToken) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let (tx, result) = mpsc::channel();
        let cancel = CancelToken::default();
        let thread = thread::spawn({
            let (ctx, cancel) = (ctx.clone(), cancel.clone());
            move || {
                // Fails only if the editor is already closed.
                let _ = tx.send(work(&cancel));
                ctx.request_repaint();
            }
        });
        Self {
            result,
            cancel,
            thread: Some(thread),
        }
    }

    /// The result, once it is there.
    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("This stopped unexpectedly.".into())),
        }
    }
}

impl<T> Background<T> {
    /// Cancels the work. The thread ends soon after.
    pub fn stop(mut self) -> Option<JoinHandle<()>> {
        self.thread.take()
    }
}

impl<T> Drop for Background<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
