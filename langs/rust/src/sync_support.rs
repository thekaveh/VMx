//! Lock, wait and worker helpers shared by every area.
//!
//! Spec: `spec/11-threading.md`; ADR-0172.

use super::{
    catch_unwind, resume_unwind, thread, AssertUnwindSafe, AtomicUsize, Condvar, Mutex, MutexGuard,
    Ordering, ThreadId,
};
#[cfg(test)]
use super::{HashMap, OnceLock};
#[cfg(test)]
use crate::component_core::wake_hold;
use crate::wait_for_graph::{waits, Resource};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
pub(crate) static HIERARCHY_TOPOLOGY_GATE: Mutex<()> = Mutex::new(());

/// Waits on `condition` for `owner`'s hold on `resource`, recording the wait
/// in the process-wide wait-for graph (spec/03 §4.1, ADR-0172). Returns the
/// guard and `true`, without waiting, when the wait would close a live
/// wait-for cycle; the caller then takes its refused-wait result.
///
/// `waiters` counts the threads that wait on this guard's state, so a releaser
/// with no waiter skips the graph. The releasing owner removes the edge before
/// it wakes the waiter; the waiter removes any edge that a wake for another
/// reason left, and records its wait again if it must still wait.
pub(crate) fn wait_for_owner<'a, T>(
    mutex: &'a Mutex<T>,
    condition: &Condvar,
    mut guard: MutexGuard<'a, T>,
    waiters: fn(&mut T) -> &mut usize,
    resource: Resource,
    owner: ThreadId,
) -> (MutexGuard<'a, T>, bool) {
    let current = thread::current().id();
    let graph = waits();
    if !graph.try_begin_wait_for(resource, owner, current) {
        return (guard, true);
    }
    *waiters(&mut guard) += 1;
    guard = wait(condition, guard);
    #[cfg(test)]
    if wake_hold::armed(current) {
        drop(guard);
        wake_hold::run(current);
        guard = lock(mutex);
    }
    #[cfg(not(test))]
    let _ = mutex;
    *waiters(&mut guard) -= 1;
    graph.end_wait(current);
    (guard, false)
}

pub(crate) fn next_id() -> usize {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Stores `value` behind `mutex` and drops the previous value only after the
/// guard is released, so a user `Drop` that re-enters the owner cannot
/// deadlock on this mutex.
pub(crate) fn replace_locked<T>(mutex: &Mutex<T>, value: T) {
    let previous = std::mem::replace(&mut *lock(mutex), value);
    drop(previous);
}

/// Clones the value behind `mutex`.
///
/// A panicking `Clone` resumes only after the guard is released, so it
/// cannot poison the mutex.
pub(crate) fn clone_locked<T: Clone>(mutex: &Mutex<T>) -> T {
    let guard = lock(mutex);
    match catch_unwind(AssertUnwindSafe(|| T::clone(&guard))) {
        Ok(value) => value,
        Err(panic) => {
            drop(guard);
            resume_unwind(panic)
        }
    }
}

pub(crate) fn wait<'a, T>(condition: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    #[cfg(test)]
    wait_observation::entered(condition);
    condition
        .wait(guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Spawns a VMx-owned worker thread.
///
/// Library workers go through this helper so unit tests can count, on the
/// spawning thread, how many workers an operation started.
pub(crate) fn spawn_worker<F, T>(work: F) -> thread::JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    #[cfg(test)]
    worker_spawns::record();
    thread::spawn(work)
}

// Unit-test instrumentation only: counts the workers the current thread spawns.
#[cfg(test)]
pub(crate) mod worker_spawns {
    use std::cell::Cell;

    thread_local! {
        static SPAWNED: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record() {
        SPAWNED.with(|spawned| spawned.set(spawned.get() + 1));
    }

    /// Runs `work` and returns its result with the number of workers this
    /// thread spawned meanwhile.
    pub(crate) fn counted<R>(work: impl FnOnce() -> R) -> (R, usize) {
        let before = SPAWNED.with(Cell::get);
        let result = work();
        (result, SPAWNED.with(Cell::get) - before)
    }
}

pub(crate) fn evaluate_command_predicate(predicate: impl FnOnce() -> bool) -> bool {
    catch_unwind(AssertUnwindSafe(predicate)).unwrap_or(false)
}

// Unit-test instrumentation only: observing the native wait must never gate it.
#[cfg(test)]
pub(crate) mod wait_observation {
    use super::{lock, Condvar, HashMap, Mutex, OnceLock, ThreadId};
    use std::sync::mpsc::{self, Receiver, Sender};

    static OBSERVERS: OnceLock<Mutex<HashMap<usize, Sender<ThreadId>>>> = OnceLock::new();

    pub(crate) struct Observation<'a> {
        condition: &'a Condvar,
        pub(crate) entered: Receiver<ThreadId>,
    }

    pub(crate) fn observe(condition: &Condvar) -> Observation<'_> {
        let (sender, entered) = mpsc::channel();
        let mut observers = lock(OBSERVERS.get_or_init(Mutex::default));
        let key = condition as *const Condvar as usize;
        assert!(!observers.contains_key(&key), "condition already observed");
        observers.insert(key, sender);
        Observation { condition, entered }
    }

    pub(super) fn entered(condition: &Condvar) {
        let sender = OBSERVERS.get().and_then(|observers| {
            lock(observers)
                .get(&(condition as *const Condvar as usize))
                .cloned()
        });
        if let Some(sender) = sender {
            let _ = sender.send(std::thread::current().id());
        }
    }

    impl Drop for Observation<'_> {
        fn drop(&mut self) {
            lock(OBSERVERS.get().expect("registered observer"))
                .remove(&(self.condition as *const Condvar as usize));
        }
    }

    #[test]
    fn wait_observers_are_instance_scoped_and_removed_on_unwind() {
        let first = Condvar::new();
        let second = Condvar::new();
        let observed = observe(&first);
        entered(&second);
        assert!(observed.entered.try_recv().is_err());
        entered(&first);
        assert_eq!(
            observed.entered.try_recv().unwrap(),
            std::thread::current().id()
        );
        drop(observed);
        let failure = std::panic::catch_unwind(|| {
            let _observed = observe(&first);
            panic!("exercise registration cleanup");
        });
        assert!(failure.is_err());
        let observed = observe(&first);
        entered(&first);
        assert!(observed.entered.try_recv().is_ok());
    }
}
