//! Recorders and counters for the typed form error streams: the
//! `error_map_changes()` map stream and the `approve_error_stream()` failure
//! stream (spec/20 §2 `ErrorsChanged` and `ApproveErrors`, ADR-0315). The
//! form conformance tests share them in place of the deprecated hubs.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use vmx::{CommandErrorStream, ReadOnlyValueStream, ValueSubscription, VmxError};

/// The error map that `error_map_changes()` delivers.
pub(super) type ErrorMap = BTreeMap<String, String>;

/// The values that one typed stream delivered to a recorder, in order. The
/// recorder stays subscribed while it lives.
pub(super) struct StreamRecord<T> {
    values: Arc<Mutex<Vec<T>>>,
    _subscription: ValueSubscription,
}

impl<T: Clone> StreamRecord<T> {
    /// Returns the values received so far, in delivery order.
    pub(super) fn values(&self) -> Vec<T> {
        self.values.lock().unwrap().clone()
    }

    /// Returns how many values were received so far.
    pub(super) fn len(&self) -> usize {
        self.values.lock().unwrap().len()
    }

    /// Reports whether no value was received so far.
    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Records every error map that `stream` delivers from now on.
pub(super) fn record_error_maps(stream: ReadOnlyValueStream<ErrorMap>) -> StreamRecord<ErrorMap> {
    let values = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&values);
    let subscription = stream.subscribe(move |map| sink.lock().unwrap().push(map));
    StreamRecord {
        values,
        _subscription: subscription,
    }
}

/// Records every approval failure that `stream` delivers from now on.
pub(super) fn record_approve_errors(stream: CommandErrorStream) -> StreamRecord<VmxError> {
    let values = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&values);
    let subscription = stream.subscribe(move |error| sink.lock().unwrap().push(error));
    StreamRecord {
        values,
        _subscription: subscription,
    }
}

/// Counts the error maps that `stream` delivers from now on, as `counter`
/// counts a hub.
pub(super) fn count_error_maps(
    stream: &ReadOnlyValueStream<ErrorMap>,
) -> (Arc<AtomicUsize>, ValueSubscription) {
    let count = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&count);
    let subscription = stream.subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });
    (count, subscription)
}

/// Counts the approval failures that `stream` delivers from now on.
pub(super) fn count_approve_errors(
    stream: &CommandErrorStream,
) -> (Arc<AtomicUsize>, ValueSubscription) {
    let count = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&count);
    let subscription = stream.subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });
    (count, subscription)
}
