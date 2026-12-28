//! The drain gate (phase 9, crate-private): the one drain of the process as a
//! resource that a thread holds (R18.1, R18.2), and what a thread that does
//! not hold it leaves to the one that does (R18.5, R18.8).
//!
//! A top-level write, a change scope, a library operation, an activation's
//! baselines and a reaction's start hold the gate. A call from another thread
//! waits for it, and the wait is an edge of the wait-for graph (spec/03 §4.1).
//! The wait that would close a cycle is refused. The refused call then commits
//! without the gate and leaves its settle, its send or its start to the
//! holder, as an entry of the drain queue.
//!
//! Locks: the holder, the waiters and the queue are in the graph state, so
//! the check for an empty queue and the release are one step. A thread waits
//! holding no VMx lock. The gate is held while user code runs, as a hub's
//! drain is.

use std::sync::Condvar;
use std::thread;

use super::{
    drain, graph, native, report_stream_fed, with_local, Entry, Failure, Local, Node, Request,
    GRAPH,
};
use crate::sync_support::wait_for_owner;
use crate::wait_for_graph::{waits, Resource};
use std::sync::Arc;

/// Signalled when the gate becomes free.
static GATE_FREE: Condvar = Condvar::new();

/// One call that entered the gate; it leaves when the guard drops.
pub(super) struct Gate {
    held: bool,
}

impl Gate {
    /// Enters the gate, and waits while another thread holds it. Calls nest
    /// (R9.3). Inside a refused call every further call is refused at once,
    /// so a refused change scope runs without the gate to its end.
    pub(super) fn enter() -> Self {
        Self::enter_by(|| acquire(true)).unwrap_or_else(|| {
            with_local(|local| local.refusals += 1);
            Self { held: false }
        })
    }

    /// Enters the gate when no other thread holds it. It never waits and
    /// records no wait, so a read may call it.
    pub(super) fn try_enter() -> Option<Self> {
        Self::enter_by(|| acquire(false))
    }

    fn enter_by(acquire: impl FnOnce() -> bool) -> Option<Self> {
        let (refused, held) = with_local(|local| (local.refusals > 0, local.gate_depth > 0));
        if refused || !(held || acquire()) {
            return None;
        }
        with_local(|local| local.gate_depth += 1);
        Some(Self { held: true })
    }

    /// False after a refused wait: the call runs without the gate (R18.2).
    pub(super) fn is_held(&self) -> bool {
        self.held
    }
}

impl Drop for Gate {
    /// The outermost holder first runs what other threads left to it. The
    /// outermost refused call requests one settle of what it committed
    /// (R18.2).
    fn drop(&mut self) {
        if self.held {
            if with_local(|local| local.gate_depth) == 1 {
                // A publication of this thread that does not hold the gate
                // itself keeps the queue until its end.
                while !release(native::is_held()) {
                    run_left_entries(drain);
                }
            }
            with_local(|local| local.gate_depth -= 1);
            return;
        }
        let requests = with_local(|local| {
            local.refusals -= 1;
            local.refusals == 0 && std::mem::take(&mut local.ungated_commits)
        });
        if requests {
            request(Request::Settle);
        }
    }
}

/// Whether this thread holds the gate.
pub(super) fn is_held() -> bool {
    with_local(|local| local.gate_depth > 0)
}

/// Makes this thread the holder. Returns false when the wait would close a
/// wait-for cycle, and without `waits` when it would have to wait.
fn acquire(may_wait: bool) -> bool {
    let current = thread::current().id();
    let mut graph = graph();
    while let Some(holder) = graph.gate_holder {
        if !may_wait {
            return false;
        }
        let refused;
        (graph, refused) = wait_for_owner(
            &GRAPH,
            &GATE_FREE,
            graph,
            |graph| &mut graph.gate_waiters,
            Resource::ReactiveDrain,
            holder,
        );
        if refused {
            return false;
        }
    }
    graph.gate_holder = Some(current);
    true
}

/// Frees the gate, or returns false while the queue has entries, unless
/// `keeps_queue`. The waits on it end before the waiters wake (spec/03 §4.1
/// rule 4).
fn release(keeps_queue: bool) -> bool {
    let mut graph = graph();
    if !keeps_queue && !graph.queue.is_empty() {
        return false;
    }
    graph.gate_holder = None;
    if graph.gate_waiters > 0 {
        waits().release_waiters(Resource::ReactiveDrain, &[]);
        GATE_FREE.notify_all();
    }
    true
}

/// Runs `body`, which delivers what other threads left to the holder, with
/// the frames and the scopes of this thread cleared (R18.7): a read inside an
/// evaluation can be the last to leave the gate, and these deliveries are no
/// part of the evaluation. An overflow has no caller (R16.10).
fn run_left_entries(body: impl FnOnce() -> Result<(), super::ReactiveError>) {
    let outer = with_local(|local| {
        let cleared = Local {
            gate_depth: local.gate_depth,
            gated: local.gated,
            ..Local::NEW
        };
        std::mem::replace(local, cleared)
    });
    let library = native::clear_operations();
    let result = body();
    native::restore_operations(library);
    let cleared = with_local(|local| std::mem::replace(local, outer));
    drop(cleared);
    if let Err(error) = result {
        report_stream_fed(Failure::Error(error));
    }
}

/// Leaves `request` to the holder of the gate. When no thread holds it any
/// more, this thread takes it and runs the request now.
pub(super) fn request(request: Request) {
    let queued = {
        let mut graph = graph();
        if graph.gate_holder.is_some() {
            graph.enqueue(Entry::Request(request.clone()));
            true
        } else {
            graph.gate_holder = Some(thread::current().id());
            false
        }
    };
    if queued {
        return;
    }
    let refusals = with_local(|local| {
        local.gate_depth = 1;
        std::mem::take(&mut local.refusals)
    });
    let gate = Gate { held: true };
    run_left_entries(|| {
        request.run();
        Ok(())
    });
    drop(gate);
    with_local(|local| local.refusals = refusals);
}

/// Asks for a settle that brings `node` up to date: a frame of this thread,
/// which does not hold the gate, read it (R6.4, R18.4).
pub(super) fn request_update(node: &Arc<Node>) {
    let requested = {
        let _structure = super::structure();
        super::open_epoch();
        super::mark_pending(node);
        graph().settle_requests > 0
    };
    if !requested {
        request(Request::Settle);
    }
}

/// Runs `work` on the thread that holds the gate (R18.5): on this one once it
/// holds it, or later, after a refused wait.
pub(super) fn perform(work: impl FnOnce() + Send + 'static) {
    let gate = Gate::enter();
    if gate.is_held() {
        work();
    } else {
        request(Request::work(work));
    }
}
