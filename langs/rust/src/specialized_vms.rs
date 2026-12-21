//! Modal presentation view model.
//!
//! Spec: `spec/19-dialogs.md`.

use super::{lock, Arc, AsyncValue, Mutex};
use crate::reactive::mutation_or;

#[derive(Clone)]
/// A modal interaction with one first-wins result and a cancellation fallback.
pub struct ModalVm<T: Clone + Send + 'static> {
    cancellation_result: T,
    // One lock owns the first-wins claim and the stored result, so a reader
    // never sees a dismissed modal without its result.
    result: Arc<Mutex<Option<T>>>,
    completion: AsyncValue<T>,
}

impl<T: Clone + Send + 'static> ModalVm<T> {
    /// Creates an open, unresolved modal with the result used by cancellation and disposal.
    pub fn new(cancellation_result: T) -> Self {
        Self {
            cancellation_result,
            result: Arc::new(Mutex::new(None)),
            completion: AsyncValue::pending(),
        }
    }

    /// Has no effect, and does not reopen a dismissed modal.
    ///
    /// A modal is open from construction until its first dismissal, so there
    /// is nothing to open: a dismissed modal is never reopened and its first
    /// result stays authoritative (spec/19 §3).
    pub fn open(&self) {}

    /// Closes the modal with `result` or the configured cancellation result.
    pub fn close(&self, result: Option<T>) {
        self.dismiss(result.unwrap_or_else(|| self.cancellation_result.clone()));
    }

    /// Returns the first accepted dismissal result, when available.
    pub fn result(&self) -> Option<T> {
        lock(&self.result).clone()
    }

    /// Returns the result used for cancellation-style dismissal.
    pub fn cancellation_result(&self) -> T {
        self.cancellation_result.clone()
    }

    /// Reports whether a result has been accepted.
    pub fn is_dismissed(&self) -> bool {
        lock(&self.result).is_some()
    }

    /// Accepts the first dismissal result and resolves all completion waiters.
    pub fn dismiss(&self, result: T) {
        // R5.7, R16.7: refused inside an evaluation frame, where it changes
        // nothing.
        mutation_or("ModalVm::dismiss", (), || self.dismiss_now(result));
    }

    fn dismiss_now(&self, result: T) {
        let accepted = {
            let mut stored = lock(&self.result);
            if stored.is_some() {
                false
            } else {
                *stored = Some(result.clone());
                true
            }
        };
        if accepted {
            self.completion.resolve(result);
        }
    }

    /// Dismisses with the cancellation result if still pending.
    pub fn dispose(&self) {
        mutation_or("ModalVm::dispose", (), || {
            self.dismiss_now(self.cancellation_result.clone());
        });
    }

    /// Returns a cloneable completion handle for the modal result.
    pub fn completion(&self) -> AsyncValue<T> {
        self.completion.clone()
    }
}
