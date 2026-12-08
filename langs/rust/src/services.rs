//! Dispatchers and the lifecycle error stream.
//!
//! Spec: `spec/11-threading.md`.

use super::{catch_unwind, thread, Arc, AssertUnwindSafe, Mutex, VecDeque};
use crate::errors::VmxError;
use crate::sync_support::lock;
use crate::{ValueStream, ValueSubscription};
use std::sync::mpsc;

/// Schedules VMx foreground work.
pub trait Dispatcher: Clone + Send + Sync + 'static {
    /// Schedules foreground `action` according to the dispatcher policy.
    fn dispatch(&self, action: Box<dyn FnOnce() + Send>);

    /// Schedules background lifecycle work.
    fn dispatch_background(&self, action: Box<dyn FnOnce() + Send>) {
        self.dispatch(action);
    }
}

#[derive(Clone)]
/// A hot typed stream of fire-and-forget background lifecycle failures.
///
/// The stream does not replay earlier failures. It completes when its component
/// is disposed.
pub struct LifecycleErrorStream {
    state: Arc<Mutex<LifecycleErrorStreamState>>,
}

struct LifecycleErrorStreamState {
    stream: ValueStream<Option<VmxError>>,
    active_emissions: usize,
    dispose_requested: bool,
    disposed: bool,
}

pub(crate) struct LifecycleErrorEmission {
    state: Arc<Mutex<LifecycleErrorStreamState>>,
}

impl Drop for LifecycleErrorEmission {
    fn drop(&mut self) {
        let stream = {
            let mut state = lock(&self.state);
            state.active_emissions -= 1;
            if state.active_emissions == 0 && state.dispose_requested && !state.disposed {
                state.disposed = true;
                Some(state.stream.clone())
            } else {
                None
            }
        };
        if let Some(stream) = stream {
            stream.dispose();
        }
    }
}

impl LifecycleErrorStream {
    pub(crate) fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(LifecycleErrorStreamState {
                stream: ValueStream::hot(None),
                active_emissions: 0,
                dispose_requested: false,
                disposed: false,
            })),
        }
    }

    /// Subscribes to failures published after this call.
    pub fn subscribe<F>(&self, handler: F) -> ValueSubscription
    where
        F: Fn(VmxError) + Send + Sync + 'static,
    {
        let stream = lock(&self.state).stream.clone();
        stream.subscribe(move |error| {
            if let Some(error) = error {
                handler(error);
            }
        })
    }

    /// Subscribes to failures and receives one callback on component disposal.
    pub fn subscribe_with_completion<F, C>(&self, handler: F, completion: C) -> ValueSubscription
    where
        F: Fn(VmxError) + Send + Sync + 'static,
        C: Fn() + Send + Sync + 'static,
    {
        let stream = lock(&self.state).stream.clone();
        stream.subscribe_with_completion(
            move |error| {
                if let Some(error) = error {
                    handler(error);
                }
            },
            completion,
        )
    }

    pub(crate) fn send(&self, error: VmxError) {
        let stream = {
            let state = lock(&self.state);
            (!state.disposed).then(|| state.stream.clone())
        };
        if let Some(stream) = stream {
            stream.send(Some(error));
        }
    }

    pub(crate) fn begin_emission(&self) -> Option<LifecycleErrorEmission> {
        let mut state = lock(&self.state);
        if state.disposed {
            return None;
        }
        state.active_emissions += 1;
        Some(LifecycleErrorEmission {
            state: Arc::clone(&self.state),
        })
    }

    pub(crate) fn dispose(&self) {
        let stream = {
            let mut state = lock(&self.state);
            if state.disposed || state.dispose_requested {
                return;
            }
            state.dispose_requested = true;
            if state.active_emissions == 0 {
                state.disposed = true;
                Some(state.stream.clone())
            } else {
                None
            }
        };
        if let Some(stream) = stream {
            stream.dispose();
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
/// Null-object dispatcher that runs work synchronously.
pub struct NullDispatcher;

impl NullDispatcher {
    /// Creates a synchronous null dispatcher.
    pub fn new() -> Self {
        Self
    }
}

impl Dispatcher for NullDispatcher {
    fn dispatch(&self, action: Box<dyn FnOnce() + Send>) {
        action();
    }
}

#[derive(Debug, Clone, Copy, Default)]
/// Dispatcher that immediately runs submitted work.
pub struct ImmediateDispatcher;

impl ImmediateDispatcher {
    /// Creates an immediate dispatcher.
    pub fn new() -> Self {
        Self
    }
}

impl Dispatcher for ImmediateDispatcher {
    fn dispatch(&self, action: Box<dyn FnOnce() + Send>) {
        action();
    }
}

type DispatchAction = Box<dyn FnOnce() + Send>;
type DispatchQueue = Arc<Mutex<VecDeque<DispatchAction>>>;

#[derive(Debug, Clone)]
/// Default paired dispatcher with dedicated serial foreground/background workers.
pub struct DefaultDispatcher {
    foreground: mpsc::Sender<DispatchAction>,
    background: mpsc::Sender<DispatchAction>,
}

impl DefaultDispatcher {
    /// Creates the default paired-channel dispatcher.
    pub fn new() -> Self {
        fn worker(name: &str) -> mpsc::Sender<DispatchAction> {
            let (sender, receiver) = mpsc::channel::<DispatchAction>();
            thread::Builder::new()
                .name(name.to_string())
                .spawn(move || {
                    while let Ok(action) = receiver.recv() {
                        let _ = catch_unwind(AssertUnwindSafe(action));
                    }
                })
                .expect("VMx default dispatcher could not start its worker");
            sender
        }

        Self {
            foreground: worker("vmx-foreground"),
            background: worker("vmx-background"),
        }
    }
}

impl Default for DefaultDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Dispatcher for DefaultDispatcher {
    fn dispatch(&self, action: Box<dyn FnOnce() + Send>) {
        self.foreground
            .send(action)
            .expect("VMx default foreground worker unexpectedly stopped");
    }

    fn dispatch_background(&self, action: Box<dyn FnOnce() + Send>) {
        self.background
            .send(action)
            .expect("VMx default background worker unexpectedly stopped");
    }
}

#[derive(Clone, Default)]
/// Deterministic dispatcher that queues work until explicitly drained.
pub struct ManualDispatcher {
    foreground: DispatchQueue,
    background: DispatchQueue,
}

impl ManualDispatcher {
    /// Creates an empty manual dispatch queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs queued actions in FIFO order until the queue is empty.
    pub fn drain(&self) {
        loop {
            let background = lock(&self.background).pop_front();
            let foreground = lock(&self.foreground).pop_front();
            match (background, foreground) {
                (None, None) => break,
                (background, foreground) => {
                    if let Some(action) = background {
                        action();
                    }
                    if let Some(action) = foreground {
                        action();
                    }
                }
            }
        }
    }

    /// Runs queued foreground actions in FIFO order. The queue lock is
    /// released before each action runs, so an action may dispatch to the
    /// same queue (#746).
    pub fn drain_foreground(&self) {
        loop {
            let next = lock(&self.foreground).pop_front();
            let Some(action) = next else { break };
            action();
        }
    }

    /// Runs queued background actions in FIFO order. The queue lock is
    /// released before each action runs, as in
    /// [`drain_foreground`](Self::drain_foreground).
    pub fn drain_background(&self) {
        loop {
            let next = lock(&self.background).pop_front();
            let Some(action) = next else { break };
            action();
        }
    }

    /// Returns the number of actions currently queued.
    pub fn queued_len(&self) -> usize {
        lock(&self.foreground).len() + lock(&self.background).len()
    }

    /// Returns the queued foreground action count.
    pub fn foreground_queued_len(&self) -> usize {
        lock(&self.foreground).len()
    }

    /// Returns the queued background action count.
    pub fn background_queued_len(&self) -> usize {
        lock(&self.background).len()
    }
}

impl Dispatcher for ManualDispatcher {
    fn dispatch(&self, action: Box<dyn FnOnce() + Send>) {
        lock(&self.foreground).push_back(action);
    }

    fn dispatch_background(&self, action: Box<dyn FnOnce() + Send>) {
        lock(&self.background).push_back(action);
    }
}
