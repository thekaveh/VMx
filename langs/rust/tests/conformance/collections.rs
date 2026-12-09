use vmx::{
    CollectionChangeAction, ComponentVm, ConstructionStatus, FilteredCompositeVm,
    KeyedServicedObservableCollection, Message, MessageHub, ObservableDictionary, ObservableList,
    ObservableMultiDictionary, PagedComposition, SearchableState, ServicedObservableCollection,
    TokenPagedComposition, VmxError,
};

fn collection_actions(recorder: &vmx::MessageRecorder) -> Vec<CollectionChangeAction> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change) => Some(change.action),
            _ => None,
        })
        .collect()
}

fn count_notifications(recorder: &vmx::MessageRecorder) -> usize {
    recorder
        .messages()
        .into_iter()
        .filter(|message| {
            matches!(
                message,
                Message::PropertyChanged(change) if change.property_name == "Count"
            )
        })
        .count()
}

fn collection_messages(recorder: &vmx::MessageRecorder) -> Vec<vmx::CollectionChangedMessage> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change) => Some(change),
            _ => None,
        })
        .collect()
}

/// COL-001 — ServicedObservableCollection<T> publishes to hub after local event on add
#[test]
fn serviced_collection_add_publishes_to_hub() {
    let external = MessageHub::new();
    let external_recorder = external.record(1024);
    let list = ServicedObservableCollection::with_hub(1, external.clone());
    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let local_order = order.clone();
    let external_order = order.clone();
    let _local = list.collection_changed().subscribe(move |_| {
        local_order.lock().unwrap().push("local");
    });
    let _external = external.subscribe(move |_| {
        external_order.lock().unwrap().push("external");
    });

    list.push("a");

    assert_eq!(list.to_vec(), vec!["a"]);
    assert_eq!(*order.lock().unwrap(), vec!["local", "external"]);
    assert_eq!(
        collection_messages(&external_recorder),
        vec![vmx::CollectionChangedMessage {
            sender_id: 1,
            sender_name: "ServicedObservableCollection".to_string(),
            property_name: "items".to_string(),
            action: CollectionChangeAction::Add,
            old_index: None,
            new_index: Some(0),
        }]
    );
}

/// Each serviced collection type names itself in the change messages it sends.
#[test]
fn serviced_collection_types_send_their_own_sender_names() {
    let plain_hub = MessageHub::new();
    let plain_recorder = plain_hub.record(1024);
    let plain = ServicedObservableCollection::with_hub(3, plain_hub);
    plain.push("a");

    let keyed_hub = MessageHub::new();
    let keyed_recorder = keyed_hub.record(1024);
    let keyed =
        KeyedServicedObservableCollection::with_hub(4, keyed_hub, |item: &KeyedItem| Ok(item.key));
    keyed.push(keyed_item("a", 1)).unwrap();

    assert_eq!(
        collection_messages(&plain_recorder),
        vec![vmx::CollectionChangedMessage {
            sender_id: 3,
            sender_name: "ServicedObservableCollection".to_string(),
            property_name: "items".to_string(),
            action: CollectionChangeAction::Add,
            old_index: None,
            new_index: Some(0),
        }]
    );
    assert_eq!(
        collection_messages(&keyed_recorder),
        vec![vmx::CollectionChangedMessage {
            sender_id: 4,
            sender_name: "KeyedServicedObservableCollection".to_string(),
            property_name: "items".to_string(),
            action: CollectionChangeAction::Add,
            old_index: None,
            new_index: Some(0),
        }]
    );
}

/// COL-002 — ServicedObservableCollection<T> publishes Remove and Replace
#[test]
fn serviced_collection_publishes_remove_and_replace() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(1, hub.clone());
    list.push("a");
    list.replace(0, "b").unwrap();
    assert_eq!(list.remove_at(0).unwrap(), "b");

    assert_eq!(
        collection_messages(&recorder),
        vec![
            vmx::CollectionChangedMessage {
                sender_id: 1,
                sender_name: "ServicedObservableCollection".to_string(),
                property_name: "items".to_string(),
                action: CollectionChangeAction::Add,
                old_index: None,
                new_index: Some(0),
            },
            vmx::CollectionChangedMessage {
                sender_id: 1,
                sender_name: "ServicedObservableCollection".to_string(),
                property_name: "items".to_string(),
                action: CollectionChangeAction::Replace,
                old_index: Some(0),
                new_index: Some(0),
            },
            vmx::CollectionChangedMessage {
                sender_id: 1,
                sender_name: "ServicedObservableCollection".to_string(),
                property_name: "items".to_string(),
                action: CollectionChangeAction::Remove,
                old_index: Some(0),
                new_index: None,
            },
        ]
    );
}

/// COL-003 — Null-hub fallback: no hub means no publication, no error
#[test]
fn serviced_collection_null_hub_is_safe() {
    let list = ServicedObservableCollection::new(1);
    let local = list.collection_changed();
    let local_recorder = local.record(1024);

    list.push("a");
    list.replace(0, "b").unwrap();
    assert_eq!(list.remove_at(0).unwrap(), "b");

    assert!(list.is_empty());
    assert_eq!(
        collection_actions(&local_recorder),
        vec![
            CollectionChangeAction::Add,
            CollectionChangeAction::Replace,
            CollectionChangeAction::Remove,
        ]
    );
}

/// COL-004 — ServicedObservableCollection<T> does not marshal; fires on caller thread
#[test]
fn serviced_collection_hub_delivery_is_synchronous() {
    let hub = MessageHub::new();
    let list = ServicedObservableCollection::with_hub(1, hub.clone());
    let caller = std::thread::current().id();
    let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
    let observed_inner = observed.clone();
    let _subscription = hub.subscribe(move |_| {
        *observed_inner.lock().unwrap() = Some(std::thread::current().id());
    });

    list.push("a");

    assert_eq!(*observed.lock().unwrap(), Some(caller));
}

/// COL-048 — serviced value removal targets the first duplicate
#[test]
fn serviced_collection_value_removal_targets_first_duplicate() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(7, hub.clone());
    list.replace_all(["a", "b", "a"]);
    let local = list.collection_changed();
    let local_recorder = local.record(1024);
    let before = collection_messages(&recorder).len();
    let local_before = collection_messages(&local_recorder).len();

    assert!(list.remove(&"a"));
    assert_eq!(list.to_vec(), vec!["b", "a"]);
    assert!(!list.remove(&"missing"));

    let messages = collection_messages(&recorder);
    assert_eq!(messages.len(), before + 1);
    assert_eq!(collection_messages(&local_recorder).len(), local_before + 1);
    assert_eq!(
        messages.last().unwrap().action,
        CollectionChangeAction::Remove
    );
    assert_eq!(messages.last().unwrap().old_index, Some(0));
    assert_eq!(messages.last().unwrap().new_index, None);
}

/// COL-049 — serviced indexed removal rejects invalid bounds atomically
#[test]
fn serviced_collection_indexed_removal_is_strict_and_atomic() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(8, hub.clone());
    list.replace_all(["a", "b", "c"]);
    let local = list.collection_changed();
    let local_recorder = local.record(1024);
    let before = collection_messages(&recorder).len();
    let local_before = collection_messages(&local_recorder).len();

    assert_eq!(list.remove_at(1).unwrap(), "b");
    assert_eq!(list.to_vec(), vec!["a", "c"]);
    assert_eq!(
        list.remove_at(2),
        Err(VmxError::InvalidArgument("index out of range".to_string()))
    );
    assert_eq!(list.to_vec(), vec!["a", "c"]);

    let messages = collection_messages(&recorder);
    assert_eq!(messages.len(), before + 1);
    assert_eq!(collection_messages(&local_recorder).len(), local_before + 1);
    assert_eq!(messages.last().unwrap().old_index, Some(1));
    assert_eq!(messages.last().unwrap().new_index, None);
}

/// COL-050 — serviced replacement emits even for equal values and is atomic on error
#[test]
fn serviced_collection_replacement_is_explicit_and_atomic() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(9, hub.clone());
    list.replace_all(["a", "b"]);
    let local = list.collection_changed();
    let local_recorder = local.record(1024);
    let before = collection_messages(&recorder).len();
    let local_before = collection_messages(&local_recorder).len();

    assert_eq!(list.replace(1, "c").unwrap(), "b");
    assert_eq!(list.replace(1, "c").unwrap(), "c");
    assert_eq!(
        list.replace(2, "d"),
        Err(VmxError::InvalidArgument("index out of range".to_string()))
    );
    assert_eq!(list.to_vec(), vec!["a", "c"]);

    let changes = &collection_messages(&recorder)[before..];
    assert_eq!(changes.len(), 2);
    assert_eq!(collection_messages(&local_recorder).len(), local_before + 2);
    assert!(changes.iter().all(|message| {
        message.action == CollectionChangeAction::Replace
            && message.old_index == Some(1)
            && message.new_index == Some(1)
    }));
}

/// COL-051 — serviced whole-list replacement snapshots and emits one Reset
#[test]
fn serviced_collection_replace_all_is_snapshot_atomic() {
    struct PanicAfterOne(bool);

    impl Iterator for PanicAfterOne {
        type Item = i32;

        fn next(&mut self) -> Option<Self::Item> {
            if self.0 {
                panic!("snapshot failure");
            }
            self.0 = true;
            Some(99)
        }
    }

    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(10, hub.clone());
    list.replace_all([1, 2]);
    let local = list.collection_changed();
    let local_recorder = local.record(1024);
    let before_identical = collection_messages(&recorder).len();
    let local_before_identical = collection_messages(&local_recorder).len();
    list.replace_all(&list);
    assert_eq!(list.to_vec(), vec![1, 2]);
    assert_eq!(collection_messages(&recorder).len(), before_identical + 1);
    assert_eq!(
        collection_messages(&local_recorder).len(),
        local_before_identical + 1
    );
    let reset = collection_messages(&recorder).pop().unwrap();
    assert_eq!(reset.action, CollectionChangeAction::Reset);
    assert_eq!(reset.old_index, None);
    assert_eq!(reset.new_index, None);

    let before_panic = collection_messages(&recorder).len();
    let local_before_panic = collection_messages(&local_recorder).len();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        list.replace_all(PanicAfterOne(false));
    }));
    assert!(result.is_err());
    assert_eq!(list.to_vec(), vec![1, 2]);
    assert_eq!(collection_messages(&recorder).len(), before_panic);
    assert_eq!(
        collection_messages(&local_recorder).len(),
        local_before_panic
    );

    let empty = ServicedObservableCollection::<i32>::new(11);
    let empty_collection_changed_record = empty.collection_changed().record(1024);
    empty.replace_all(std::iter::empty());
    assert!(empty_collection_changed_record.messages().is_empty());
}

/// COL-052 — serviced move preserves identity and precise positions
#[test]
fn serviced_collection_move_preserves_identity_and_positions() {
    let a = std::sync::Arc::new("a");
    let b = std::sync::Arc::new("b");
    let c = std::sync::Arc::new("c");
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let forward = ServicedObservableCollection::with_hub(12, hub.clone());
    forward.replace_all([a.clone(), b.clone(), c.clone()]);
    let before = collection_messages(&recorder).len();
    forward.move_item(0, 2).unwrap();
    assert_eq!(forward.to_vec(), vec![b.clone(), c.clone(), a.clone()]);
    assert!(std::sync::Arc::ptr_eq(&forward.get(2).unwrap(), &a));
    let forward_message = &collection_messages(&recorder)[before];
    assert_eq!(forward_message.action, CollectionChangeAction::Move);
    assert_eq!(forward_message.old_index, Some(0));
    assert_eq!(forward_message.new_index, Some(2));

    let backward = ServicedObservableCollection::new(13);
    backward.replace_all([a.clone(), b.clone(), c.clone()]);
    backward.move_item(2, 0).unwrap();
    assert_eq!(backward.to_vec(), vec![c, a, b]);
}

/// COL-053 — serviced move same-index and invalid bounds are no-ops
#[test]
fn serviced_collection_move_noops_and_bounds_are_strict() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(14, hub.clone());
    list.replace_all(["a", "b", "c"]);
    let local = list.collection_changed();
    let local_recorder = local.record(1024);
    let before = collection_messages(&recorder).len();
    let local_before = collection_messages(&local_recorder).len();

    list.move_item(1, 1).unwrap();
    assert_eq!(
        list.move_item(3, 0),
        Err(VmxError::InvalidArgument(
            "move index out of range".to_string()
        ))
    );
    assert_eq!(
        list.move_item(0, 3),
        Err(VmxError::InvalidArgument(
            "move index out of range".to_string()
        ))
    );
    assert_eq!(list.to_vec(), vec!["a", "b", "c"]);
    assert_eq!(collection_messages(&recorder).len(), before);
    assert_eq!(collection_messages(&local_recorder).len(), local_before);
}

/// COL-054 — serviced delivery is local-before-hub with final-state visibility
#[test]
fn serviced_collection_delivery_orders_every_mutation_after_state_change() {
    let hub = MessageHub::new();
    let list = ServicedObservableCollection::with_hub(15, hub.clone());
    let list_collection_changed_record = list.collection_changed().record(1024);
    let observations = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let local_observations = observations.clone();
    let local_list = list.clone();
    let external_observations = observations.clone();
    let external_list = list.clone();
    let _panicking = list.collection_changed().subscribe(|_| panic!("isolated"));
    let _local = list.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            local_observations
                .lock()
                .unwrap()
                .push(("local", change.clone(), local_list.to_vec()));
        }
    });
    let _external = hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            external_observations.lock().unwrap().push((
                "external",
                change.clone(),
                external_list.to_vec(),
            ));
        }
    });

    list.push(1);
    list.push(2);
    assert!(list.remove(&1));
    list.replace(0, 3).unwrap();
    list.replace_all([4, 5]);
    list.move_item(0, 1).unwrap();
    list.clear();

    let observations = observations.lock().unwrap();
    assert_eq!(observations.len(), 14);
    for pair in observations.as_chunks::<2>().0 {
        assert_eq!(pair[0].0, "local");
        assert_eq!(pair[1].0, "external");
        assert_eq!(pair[0].1, pair[1].1);
        assert_eq!(pair[0].2, pair[1].2);
    }
    assert_eq!(observations.last().unwrap().2, Vec::<i32>::new());
    assert!(list_collection_changed_record
        .messages()
        .iter()
        .all(|message| matches!(message, Message::CollectionChanged(_))));
}

// Reentrant regression for COL-054: nested changes wait for both outer deliveries.
#[test]
fn serviced_collection_reentrant_delivery_keeps_local_external_pairs_ordered() {
    let hub = MessageHub::new();
    let list = ServicedObservableCollection::with_hub(18, hub.clone());
    let observations = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

    let local_observations = observations.clone();
    let local_list = list.clone();
    let _local_recorder = list.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            local_observations.lock().unwrap().push((
                "local",
                change.new_index,
                local_list.to_vec(),
            ));
        }
    });

    let nested_once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let nested_guard = nested_once.clone();
    let nested_list = list.clone();
    let _reentrant = list.collection_changed().subscribe(move |message| {
        if matches!(
            message,
            Message::CollectionChanged(vmx::CollectionChangedMessage {
                action: CollectionChangeAction::Add,
                new_index: Some(0),
                ..
            })
        ) && !nested_guard.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            nested_list.push("nested");
        }
    });

    let external_observations = observations.clone();
    let external_list = list.clone();
    let _external = hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            external_observations.lock().unwrap().push((
                "external",
                change.new_index,
                external_list.to_vec(),
            ));
        }
    });

    list.push("outer");

    assert_eq!(list.to_vec(), vec!["outer", "nested"]);
    assert_eq!(
        *observations.lock().unwrap(),
        vec![
            ("local", Some(0), vec!["outer"]),
            ("external", Some(0), vec!["outer", "nested"]),
            ("local", Some(1), vec!["outer", "nested"]),
            ("external", Some(1), vec!["outer", "nested"]),
        ]
    );
}

// Concurrency companion for COL-004/COL-054: foreign publishers wait before
// committing, then drain their own change on the caller thread.
#[test]
fn serviced_collection_foreign_publisher_waits_and_delivers_on_caller_thread() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(19, hub.clone());
    let gate = std::sync::Arc::new((
        std::sync::Mutex::new((false, false)),
        std::sync::Condvar::new(),
    ));
    let local_gate = gate.clone();
    let _blocking_local = list.collection_changed().subscribe(move |message| {
        if matches!(
            message,
            Message::CollectionChanged(vmx::CollectionChangedMessage {
                action: CollectionChangeAction::Add,
                new_index: Some(0),
                ..
            })
        ) {
            let (state, ready) = &*local_gate;
            let mut state = state.lock().unwrap();
            state.0 = true;
            ready.notify_all();
            while !state.1 {
                state = ready.wait(state).unwrap();
            }
        }
    });

    let foreign_observed = std::sync::Arc::new(std::sync::Mutex::new(None));
    let observed = foreign_observed.clone();
    let _external = hub.subscribe(move |message| {
        if matches!(
            message,
            Message::CollectionChanged(vmx::CollectionChangedMessage {
                action: CollectionChangeAction::Add,
                new_index: Some(1),
                ..
            })
        ) {
            *observed.lock().unwrap() = Some(std::thread::current().id());
        }
    });

    let outer_list = list.clone();
    let outer = std::thread::spawn(move || outer_list.push("outer"));
    {
        let (state, ready) = &*gate;
        let mut state = state.lock().unwrap();
        while !state.0 {
            state = ready.wait(state).unwrap();
        }
    }

    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let foreign_list = list.clone();
    let foreign = std::thread::spawn(move || {
        let caller = std::thread::current().id();
        started_tx.send(()).unwrap();
        foreign_list.push("foreign");
        done_tx.send(caller).unwrap();
    });

    started_rx.recv().unwrap();
    assert_eq!(
        list.len(),
        1,
        "foreign mutation must not commit ahead of its delivery turn"
    );
    assert!(matches!(
        done_rx.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));

    {
        let (state, ready) = &*gate;
        let mut state = state.lock().unwrap();
        state.1 = true;
        ready.notify_all();
    }
    outer.join().unwrap();
    let foreign_caller = done_rx.recv().unwrap();
    foreign.join().unwrap();

    assert_eq!(*foreign_observed.lock().unwrap(), Some(foreign_caller));
    assert_eq!(
        collection_messages(&recorder)
            .into_iter()
            .map(|message| message.new_index)
            .collect::<Vec<_>>(),
        vec![Some(0), Some(1)]
    );
}

// Debug-path companion for COL-054: an unwinding hub drain cannot strand the coordinator.
#[cfg(debug_assertions)]
#[test]
fn serviced_collection_delivery_recovers_after_debug_hub_unwind() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(20, hub.clone());
    let cycling_hub = hub.clone();
    let cycle = hub.subscribe(move |_| {
        cycling_hub.send(Message::Custom {
            sender_id: 20,
            sender_name: "cycling".to_string(),
            name: "cycle".to_string(),
        });
    });

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        list.push("first");
    }));
    assert!(result.is_err());

    drop(cycle);
    list.push("second");

    assert_eq!(list.to_vec(), vec!["first", "second"]);
    let last_change = collection_messages(&recorder).pop().unwrap();
    assert_eq!(last_change.action, CollectionChangeAction::Add);
    assert_eq!(last_change.new_index, Some(1));
}

#[derive(Default)]
struct OwnershipCounts {
    constructs: std::sync::atomic::AtomicUsize,
    destructs: std::sync::atomic::AtomicUsize,
    disposals: std::sync::atomic::AtomicUsize,
    releases: std::sync::atomic::AtomicUsize,
}

struct OwnershipState {
    key: &'static str,
    vm: ComponentVm,
    counts: std::sync::Arc<OwnershipCounts>,
}

impl Drop for OwnershipState {
    fn drop(&mut self) {
        self.counts
            .releases
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[derive(Clone)]
struct OwnershipProbe(std::sync::Arc<OwnershipState>);

impl std::fmt::Debug for OwnershipProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("OwnershipProbe").field(&self.0.key).finish()
    }
}

impl PartialEq for OwnershipProbe {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for OwnershipProbe {}

impl OwnershipProbe {
    fn new(key: &'static str) -> Self {
        use std::sync::{atomic::Ordering, Arc};

        let counts = Arc::new(OwnershipCounts::default());
        let vm = ComponentVm::new(key);
        let construct = Arc::clone(&counts);
        vm.on_construct(move || {
            construct.constructs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let destruct = Arc::clone(&counts);
        vm.on_destruct(move || {
            destruct.destructs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let dispose = Arc::clone(&counts);
        vm.on_dispose(move || {
            dispose.disposals.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        Self(Arc::new(OwnershipState { key, vm, counts }))
    }

    fn assert_owned(&self, holders: usize, operation: &str) {
        use std::sync::atomic::Ordering;

        assert_eq!(
            std::sync::Arc::strong_count(&self.0),
            holders,
            "{operation}: {} holders",
            self.0.key
        );
        let counts = &self.0.counts;
        assert_eq!(counts.constructs.load(Ordering::SeqCst), 0);
        assert_eq!(counts.destructs.load(Ordering::SeqCst), 0);
        assert_eq!(counts.disposals.load(Ordering::SeqCst), 0);
        assert_eq!(counts.releases.load(Ordering::SeqCst), 0);
        assert_eq!(
            self.0.vm.status(),
            ConstructionStatus::Destructed,
            "{operation}"
        );
        assert_eq!(self.0.vm.parent_id(), None, "{operation}");
    }

    fn dispose_by_owner(self) {
        use std::sync::{atomic::Ordering, Arc};

        self.assert_owned(1, "before caller cleanup");
        let weak = Arc::downgrade(&self.0);
        let counts = Arc::clone(&self.0.counts);
        self.0.vm.dispose().unwrap();
        assert_eq!(self.0.vm.status(), ConstructionStatus::Disposed);
        assert_eq!(counts.constructs.load(Ordering::SeqCst), 0);
        assert_eq!(counts.destructs.load(Ordering::SeqCst), 0);
        assert_eq!(counts.disposals.load(Ordering::SeqCst), 1);
        assert_eq!(counts.releases.load(Ordering::SeqCst), 0);
        drop(self);
        assert!(weak.upgrade().is_none());
        assert_eq!(counts.releases.load(Ordering::SeqCst), 1);
        assert_eq!(counts.disposals.load(Ordering::SeqCst), 1);
    }
}

/// COL-055 — serviced clear and all mutations preserve caller ownership
#[test]
fn serviced_collection_clear_and_mutations_preserve_caller_ownership() {
    let first = OwnershipProbe::new("first");
    let second = OwnershipProbe::new("second");
    let check = |a, b, operation| {
        first.assert_owned(a, operation);
        second.assert_owned(b, operation);
    };
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ServicedObservableCollection::with_hub(16, hub.clone());
    let list_collection_changed_record = list.collection_changed().record(1024);
    list.clear();
    check(1, 1, "empty clear"); // Caller handles only.
    assert!(list_collection_changed_record.messages().is_empty());
    assert!(recorder.messages().is_empty());
    list.replace_all(std::iter::empty());
    check(1, 1, "empty replacement");
    assert!(!list.remove(&first));
    check(1, 1, "absent remove");
    assert!(list.remove_at(0).is_err());
    check(1, 1, "empty remove_at");
    list.push(first.clone());
    check(2, 1, "push first"); // Caller plus membership for first.
    list.push(second.clone());
    check(2, 2, "push second"); // Caller plus membership each.
    let collection_clone = list.clone();
    check(2, 2, "collection clone"); // Shared storage, no new item handle.
    let snapshot = list.to_vec();
    check(3, 3, "snapshot"); // Caller, membership, snapshot each.
    drop(snapshot);
    check(2, 2, "snapshot released");
    assert!(list.remove(&first));
    check(1, 2, "remove");
    let removed = list.remove_at(0).unwrap();
    check(1, 2, "remove_at"); // Second: caller plus returned value.
    list.push(removed.clone());
    check(1, 3, "push removed"); // Second: caller, returned value, membership.
    let replaced = list.replace(0, first.clone()).unwrap();
    check(2, 3, "replace"); // First: caller+membership; second: caller+two returns.
    list.replace_all([replaced.clone(), first.clone()]);
    check(2, 4, "replace_all"); // Second now also has a membership.
    list.move_item(0, 1).unwrap();
    check(2, 4, "move_item");
    let messages = list_collection_changed_record.messages().len();
    list.move_item(1, 1).unwrap();
    check(2, 4, "same-index move");
    assert_eq!(list_collection_changed_record.messages().len(), messages);
    list.clear();
    check(1, 3, "clear"); // Caller each and two second-item return handles.
    assert!(list.is_empty());
    assert!(collection_clone.is_empty());
    assert_eq!(
        collection_actions(&list_collection_changed_record).last(),
        Some(&CollectionChangeAction::Reset)
    );
    list.clear();
    check(1, 3, "empty clear after clear");
    drop(removed);
    check(1, 2, "remove_at return released");
    drop(replaced);
    check(1, 1, "replace return released");
    let local_history = list_collection_changed_record.messages();
    let hub_history = recorder.messages();
    check(1, 1, "histories retained"); // Rust messages have no item payload.
    first.dispose_by_owner();
    second.dispose_by_owner();
    assert!(!local_history.is_empty());
    assert!(!hub_history.is_empty()); // Histories remain live through final release.

    #[derive(Clone)]
    struct NonEquatable(std::sync::Arc<()>);

    let one = NonEquatable(std::sync::Arc::new(()));
    let two = NonEquatable(std::sync::Arc::new(()));
    let non_equatable = ServicedObservableCollection::new(17);
    non_equatable.push(one.clone());
    let old = non_equatable.replace(0, two.clone()).unwrap();
    assert!(std::sync::Arc::ptr_eq(&old.0, &one.0));
    non_equatable.replace_all([one.clone(), two.clone()]);
    non_equatable.move_item(0, 1).unwrap();
    let removed = non_equatable.remove_at(1).unwrap();
    assert!(std::sync::Arc::ptr_eq(&removed.0, &one.0));
    non_equatable.clear();
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct KeyedItem {
    key: &'static str,
    value: i32,
}

fn keyed_item(key: &'static str, value: i32) -> KeyedItem {
    KeyedItem { key, value }
}

#[test]
fn keyed_serviced_accepts_keys_without_clone() {
    #[derive(Debug, PartialEq, Eq, Hash)]
    struct NonCloneKey(String);

    let list = KeyedServicedObservableCollection::new(33, |item: &KeyedItem| {
        Ok(NonCloneKey(item.key.to_string()))
    });
    list.push(keyed_item("a", 1)).unwrap();
    list.push(keyed_item("b", 2)).unwrap();
    let clone = list.clone();

    assert_eq!(
        clone.get_by_key(&NonCloneKey("b".to_string())),
        Some(keyed_item("b", 2))
    );
    clone.move_item(1, 0).unwrap();
    assert!(clone.contains_key(&NonCloneKey("a".to_string())));
    assert_eq!(
        clone.remove_key(&NonCloneKey("b".to_string())),
        Some(keyed_item("b", 2))
    );
    assert_eq!(clone.to_vec(), vec![keyed_item("a", 1)]);
}

/// COL-056 — keyed serviced lookup uses captured keys and preserves order
#[test]
fn keyed_serviced_lookup_uses_captured_keys_without_reprojection() {
    let projections = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = projections.clone();
    let list = KeyedServicedObservableCollection::new(
        21,
        move |item: &std::sync::Arc<std::sync::Mutex<KeyedItem>>| {
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(item.lock().unwrap().key)
        },
    );
    let list_collection_changed_record = list.collection_changed().record(1024);
    let a = std::sync::Arc::new(std::sync::Mutex::new(keyed_item("a", 1)));
    let b = std::sync::Arc::new(std::sync::Mutex::new(keyed_item("b", 2)));
    let c = std::sync::Arc::new(std::sync::Mutex::new(keyed_item("c", 3)));
    list.push(a.clone()).unwrap();
    list.push(b.clone()).unwrap();
    list.push(c.clone()).unwrap();
    let message_count = list_collection_changed_record.messages().len();

    for key in ["a", "b", "c"] {
        assert!(list.contains_key(&key));
        assert!(list.get_by_key(&key).is_some());
    }
    assert_eq!(projections.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert!(std::sync::Arc::ptr_eq(&list.get(1).unwrap(), &b));
    assert_eq!(
        (&list)
            .into_iter()
            .map(|item| item.lock().unwrap().value)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );

    b.lock().unwrap().key = "renamed";
    assert!(std::sync::Arc::ptr_eq(&list.get_by_key(&"b").unwrap(), &b));
    assert!(list.get_by_key(&"renamed").is_none());
    assert_eq!(projections.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert_eq!(
        list_collection_changed_record.messages().len(),
        message_count
    );
}

/// COL-057 — keyed serviced insert uniqueness and projection failure are atomic
#[test]
fn keyed_serviced_projection_and_duplicate_failures_are_atomic() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list =
        KeyedServicedObservableCollection::with_hub(22, hub.clone(), |item: &KeyedItem| match item
            .key
        {
            "fail" => Err(VmxError::Other("projection failed".to_string())),
            key => Ok(key),
        });
    let list_collection_changed_record = list.collection_changed().record(1024);
    list.replace_all([keyed_item("a", 1), keyed_item("b", 2)])
        .unwrap();
    let local_count = list_collection_changed_record.messages().len();
    let hub_count = recorder.messages().len();

    assert!(matches!(
        list.push(keyed_item("a", 9)),
        Err(VmxError::InvalidArgument(_))
    ));
    assert!(matches!(
        list.replace(0, keyed_item("b", 9)),
        Err(VmxError::InvalidArgument(_))
    ));
    assert!(matches!(
        list.replace_all([keyed_item("x", 1), keyed_item("x", 2)]),
        Err(VmxError::InvalidArgument(_))
    ));
    assert_eq!(
        list.push(keyed_item("fail", 9)),
        Err(VmxError::Other("projection failed".to_string()))
    );
    assert_eq!(
        list.upsert(keyed_item("fail", 9)),
        Err(VmxError::Other("projection failed".to_string()))
    );
    assert_eq!(list.to_vec(), vec![keyed_item("a", 1), keyed_item("b", 2)]);
    assert_eq!(list_collection_changed_record.messages().len(), local_count);
    assert_eq!(recorder.messages().len(), hub_count);
}

/// COL-058 — keyed serviced upsert distinguishes Add from stable-position Replace
#[test]
fn keyed_serviced_upsert_adds_or_replaces_at_the_stable_position() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = KeyedServicedObservableCollection::with_hub(
        23,
        hub.clone(),
        |item: &std::sync::Arc<KeyedItem>| Ok(item.key),
    );
    let a = std::sync::Arc::new(keyed_item("a", 1));
    let b = std::sync::Arc::new(keyed_item("b", 2));
    list.push(a).unwrap();
    list.push(b.clone()).unwrap();
    let before = collection_messages(&recorder).len();

    assert!(list
        .upsert(std::sync::Arc::new(keyed_item("c", 3)))
        .unwrap());
    assert!(!list
        .upsert(std::sync::Arc::new(keyed_item("b", 20)))
        .unwrap());
    assert!(!list.upsert(list.get_by_key(&"b").unwrap()).unwrap());

    let changes = &collection_messages(&recorder)[before..];
    assert_eq!(
        changes
            .iter()
            .map(|change| change.action.clone())
            .collect::<Vec<_>>(),
        vec![
            CollectionChangeAction::Add,
            CollectionChangeAction::Replace,
            CollectionChangeAction::Replace,
        ]
    );
    assert_eq!(changes[0].new_index, Some(2));
    assert_eq!(
        (changes[1].old_index, changes[1].new_index),
        (Some(1), Some(1))
    );
    assert_eq!(
        (changes[2].old_index, changes[2].new_index),
        (Some(1), Some(1))
    );
    assert_eq!(list.get(1).unwrap().value, 20);
}

/// COL-059 — keyed deletion reports success and the pre-removal position
#[test]
fn keyed_serviced_deletion_returns_the_item_and_repairs_positions() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = KeyedServicedObservableCollection::with_hub(24, hub.clone(), |item: &KeyedItem| {
        Ok(item.key)
    });
    list.replace_all([keyed_item("a", 1), keyed_item("b", 2), keyed_item("c", 3)])
        .unwrap();
    let before = collection_messages(&recorder).len();

    assert_eq!(list.remove_key(&"b"), Some(keyed_item("b", 2)));
    assert_eq!(list.remove_key(&"missing"), None);
    assert_eq!(list.to_vec(), vec![keyed_item("a", 1), keyed_item("c", 3)]);
    assert_eq!(list.get_by_key(&"c"), Some(keyed_item("c", 3)));
    let changes = &collection_messages(&recorder)[before..];
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].action, CollectionChangeAction::Remove);
    assert_eq!(changes[0].old_index, Some(1));
}

/// COL-060 — every removal and explicit rekey keeps the captured index synchronized
#[test]
fn keyed_serviced_removals_and_explicit_rekeys_keep_the_index_synchronized() {
    let list = KeyedServicedObservableCollection::new(25, |item: &KeyedItem| Ok(item.key));
    list.replace_all([keyed_item("a", 1), keyed_item("b", 2), keyed_item("c", 3)])
        .unwrap();
    assert!(list.remove(&keyed_item("a", 1)));
    assert_eq!(list.remove_at(0).unwrap(), keyed_item("b", 2));
    assert_eq!(list.get_by_key(&"c"), Some(keyed_item("c", 3)));
    assert_eq!(
        list.replace(0, keyed_item("renamed", 30)).unwrap(),
        keyed_item("c", 3)
    );
    assert!(!list.contains_key(&"c"));
    assert_eq!(list.get_by_key(&"renamed"), Some(keyed_item("renamed", 30)));

    // Explicit rekey: the same instance's key-like property changes, then
    // indexed replacement installs that same instance at its own position.
    type Shared = std::sync::Arc<std::sync::Mutex<KeyedItem>>;
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let rekeyed = KeyedServicedObservableCollection::with_hub(31, hub.clone(), |item: &Shared| {
        Ok(item.lock().unwrap().key)
    });
    let first: Shared = std::sync::Arc::new(std::sync::Mutex::new(keyed_item("first", 1)));
    let second: Shared = std::sync::Arc::new(std::sync::Mutex::new(keyed_item("second", 2)));
    rekeyed.push(first.clone()).unwrap();
    rekeyed.push(second.clone()).unwrap();
    let before = collection_messages(&recorder).len();
    second.lock().unwrap().key = "moved";
    assert!(std::sync::Arc::ptr_eq(
        &rekeyed.replace(1, second.clone()).unwrap(),
        &second
    ));
    assert!(!rekeyed.contains_key(&"second"));
    assert!(std::sync::Arc::ptr_eq(
        &rekeyed.get_by_key(&"moved").unwrap(),
        &second
    ));
    assert!(std::sync::Arc::ptr_eq(&rekeyed.get(1).unwrap(), &second));
    let changes = &collection_messages(&recorder)[before..];
    assert_eq!(changes.len(), 1, "exactly one Replace for the rekey");
    assert_eq!(changes[0].action, CollectionChangeAction::Replace);

    // Rekeying to a key owned by another position fails atomically.
    let before = collection_messages(&recorder).len();
    second.lock().unwrap().key = "first";
    assert!(rekeyed.replace(1, second.clone()).is_err());
    second.lock().unwrap().key = "moved";
    assert!(std::sync::Arc::ptr_eq(
        &rekeyed.get_by_key(&"first").unwrap(),
        &first
    ));
    assert!(std::sync::Arc::ptr_eq(
        &rekeyed.get_by_key(&"moved").unwrap(),
        &second
    ));
    assert_eq!(rekeyed.len(), 2);
    assert_eq!(collection_messages(&recorder).len(), before);

    let mutable = KeyedServicedObservableCollection::new(
        26,
        |item: &std::sync::Arc<std::sync::Mutex<KeyedItem>>| Ok(item.lock().unwrap().key),
    );
    let item = std::sync::Arc::new(std::sync::Mutex::new(keyed_item("old", 1)));
    mutable.push(item.clone()).unwrap();
    item.lock().unwrap().key = "new";
    assert!(mutable.upsert(item.clone()).unwrap());
    assert_eq!(mutable.len(), 2);
    assert!(std::sync::Arc::ptr_eq(
        &mutable.get_by_key(&"old").unwrap(),
        &item
    ));
    assert!(std::sync::Arc::ptr_eq(
        &mutable.get_by_key(&"new").unwrap(),
        &item
    ));
}

/// COL-061 — keyed whole-list replacement preflights keys and self input
#[test]
fn keyed_serviced_replace_all_preflights_and_accepts_self_input() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = KeyedServicedObservableCollection::with_hub(27, hub.clone(), |item: &KeyedItem| {
        if item.key == "fail" {
            Err(VmxError::Other("projection failed".to_string()))
        } else {
            Ok(item.key)
        }
    });
    list.replace_all([keyed_item("a", 1), keyed_item("b", 2)])
        .unwrap();

    // New unique-key items: one Reset on each channel, and the new items and
    // captured keys are already installed when the local handler runs.
    let local_record = list.collection_changed().record(1024);
    let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed_inner = observed.clone();
    let observed_list = list.clone();
    let observer = list.collection_changed().subscribe(move |_| {
        observed_inner.lock().unwrap().push((
            observed_list.to_vec(),
            observed_list.contains_key(&"a"),
            observed_list.contains_key(&"c"),
            observed_list.contains_key(&"d"),
        ));
    });
    let before_new = collection_messages(&recorder).len();
    list.replace_all([keyed_item("c", 3), keyed_item("d", 4)])
        .unwrap();
    let hub_new = collection_messages(&recorder);
    assert_eq!(hub_new.len(), before_new + 1);
    assert_eq!(hub_new[before_new].action, CollectionChangeAction::Reset);
    let local_new = collection_messages(&local_record);
    assert_eq!(local_new.len(), 1);
    assert_eq!(local_new[0].action, CollectionChangeAction::Reset);
    assert_eq!(
        *observed.lock().unwrap(),
        vec![(
            vec![keyed_item("c", 3), keyed_item("d", 4)],
            false,
            true,
            true
        )]
    );
    drop(observer);
    assert_eq!(list.get_by_key(&"c"), Some(keyed_item("c", 3)));
    assert!(list.get_by_key(&"a").is_none());
    list.replace_all([keyed_item("a", 1), keyed_item("b", 2)])
        .unwrap();

    let before_self = collection_messages(&recorder).len();
    let local_before_self = collection_messages(&local_record).len();
    list.replace_all(&list).unwrap();
    assert_eq!(collection_messages(&recorder).len(), before_self + 1);
    assert_eq!(
        collection_messages(&recorder)[before_self].action,
        CollectionChangeAction::Reset
    );
    assert_eq!(
        collection_messages(&local_record).len(),
        local_before_self + 1
    );
    assert_eq!(list.to_vec(), vec![keyed_item("a", 1), keyed_item("b", 2)]);
    let before_failure = collection_messages(&recorder).len();
    let local_before_failure = collection_messages(&local_record).len();

    assert!(matches!(
        list.replace_all([keyed_item("x", 1), keyed_item("x", 2)]),
        Err(VmxError::InvalidArgument(_))
    ));
    assert_eq!(
        list.replace_all([keyed_item("fail", 1)]),
        Err(VmxError::Other("projection failed".to_string()))
    );
    assert_eq!(list.to_vec(), vec![keyed_item("a", 1), keyed_item("b", 2)]);
    assert_eq!(list.get_by_key(&"a"), Some(keyed_item("a", 1)));
    assert_eq!(list.get_by_key(&"b"), Some(keyed_item("b", 2)));
    assert!(!list.contains_key(&"x"));
    assert_eq!(collection_messages(&recorder).len(), before_failure);
    assert_eq!(
        collection_messages(&local_record).len(),
        local_before_failure
    );

    let empty = KeyedServicedObservableCollection::new(28, |item: &KeyedItem| Ok(item.key));
    let empty_collection_changed_record = empty.collection_changed().record(1024);
    empty.replace_all(std::iter::empty()).unwrap();
    assert!(empty_collection_changed_record.messages().is_empty());
}

/// COL-062 — keyed move, clear, and convenience mutations preserve invariants and ownership
#[test]
fn keyed_serviced_move_clear_and_conveniences_preserve_keys_and_ownership() {
    let a = OwnershipProbe::new("a");
    let b = OwnershipProbe::new("b");
    let c = OwnershipProbe::new("c");
    let duplicate = OwnershipProbe::new("a");
    let bad = OwnershipProbe::new("fail");
    let probes = [&a, &b, &c, &duplicate, &bad];
    let check = |counts: [usize; 5], operation: &str| {
        for (probe, count) in probes.iter().zip(counts) {
            probe.assert_owned(count, operation);
        }
    };
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list =
        KeyedServicedObservableCollection::with_hub(29, hub.clone(), |item: &OwnershipProbe| {
            if item.0.key == "fail" {
                Err(VmxError::Other("projection failed".to_string()))
            } else {
                Ok(item.0.key)
            }
        });
    let list_collection_changed_record = list.collection_changed().record(1024);
    list.clear();
    check([1, 1, 1, 1, 1], "empty clear");
    assert!(list_collection_changed_record.messages().is_empty());
    assert!(collection_messages(&recorder).is_empty());
    list.replace_all(std::iter::empty()).unwrap();
    check([1, 1, 1, 1, 1], "empty replace_all");
    list.replace_all([a.clone(), b.clone(), c.clone()]).unwrap();
    check([2, 2, 2, 1, 1], "replace_all"); // Caller+membership for a/b/c.
    let collection_clone = list.clone();
    check([2, 2, 2, 1, 1], "collection clone");
    let snapshot = list.to_vec();
    check([3, 3, 3, 1, 1], "snapshot");
    drop(snapshot);
    check([2, 2, 2, 1, 1], "snapshot released");
    list.move_item(0, 2).unwrap();
    check([2, 2, 2, 1, 1], "move_item");
    assert_eq!(list.to_vec(), vec![b.clone(), c.clone(), a.clone()]);
    let lookup = list.get_by_key(&"a");
    assert_eq!(lookup, Some(a.clone()));
    check([3, 2, 2, 1, 1], "lookup"); // a also has the lookup result.
    drop(lookup);
    check([2, 2, 2, 1, 1], "lookup released");
    let messages = list_collection_changed_record.messages().len();
    let hub_messages = collection_messages(&recorder).len();
    list.move_item(1, 1).unwrap();
    check([2, 2, 2, 1, 1], "same-index move");
    assert_eq!(list_collection_changed_record.messages().len(), messages);
    assert_eq!(collection_messages(&recorder).len(), hub_messages);
    assert!(list.remove(&b));
    check([2, 1, 2, 1, 1], "remove");
    let removed = list.remove_at(0).unwrap();
    assert_eq!(removed, c);
    check([2, 1, 2, 1, 1], "remove_at"); // c: caller+return.
    let replaced = list.replace(0, b.clone()).unwrap();
    assert_eq!(replaced, a);
    check([2, 2, 2, 1, 1], "replace"); // a/c: caller+return; b: caller+membership.
    list.replace_all([a.clone(), b.clone(), c.clone()]).unwrap();
    check([3, 2, 3, 1, 1], "replace_all retaining returns");
    let before_failure = list_collection_changed_record.messages().len();
    assert!(matches!(
        list.push(duplicate.clone()),
        Err(VmxError::InvalidArgument(_))
    ));
    check([3, 2, 3, 1, 1], "duplicate push");
    assert!(matches!(
        list.replace(1, duplicate.clone()),
        Err(VmxError::InvalidArgument(_))
    ));
    check([3, 2, 3, 1, 1], "duplicate replace");
    assert!(matches!(
        list.replace_all([a.clone(), duplicate.clone()]),
        Err(VmxError::InvalidArgument(_))
    ));
    check([3, 2, 3, 1, 1], "duplicate replace_all");
    assert_eq!(
        list.push(bad.clone()),
        Err(VmxError::Other("projection failed".to_string()))
    );
    check([3, 2, 3, 1, 1], "projector push failure");
    assert_eq!(
        list.replace(1, bad.clone()),
        Err(VmxError::Other("projection failed".to_string()))
    );
    check([3, 2, 3, 1, 1], "projector replace failure");
    assert_eq!(
        list.replace_all([bad.clone()]),
        Err(VmxError::Other("projection failed".to_string()))
    );
    check([3, 2, 3, 1, 1], "projector replace_all failure");
    assert_eq!(list.to_vec(), vec![a.clone(), b.clone(), c.clone()]);
    assert_eq!(
        list_collection_changed_record.messages().len(),
        before_failure
    );
    assert_eq!(list.get_by_key(&"a"), Some(a.clone()));
    let removed_key = list.remove_key(&"b").unwrap();
    check([3, 2, 3, 1, 1], "remove_key"); // b: caller+return.
    drop(removed_key);
    check([3, 1, 3, 1, 1], "remove_key return released");
    assert!(list.upsert(b.clone()).unwrap());
    check([3, 2, 3, 1, 1], "upsert new membership");
    assert!(!list.upsert(duplicate.clone()).unwrap());
    check([2, 2, 3, 2, 1], "upsert replacement"); // a keeps return; duplicate gains membership.
    assert!(!list.upsert(a.clone()).unwrap());
    check([3, 2, 3, 1, 1], "upsert original");
    list.clear();
    check([2, 1, 2, 1, 1], "clear"); // Only caller handles and a/c returns remain.
    assert!(list.is_empty());
    assert!(collection_clone.is_empty());
    assert!(!list.contains_key(&"a"));
    drop(removed);
    check([2, 1, 1, 1, 1], "remove_at return released");
    drop(replaced);
    check([1, 1, 1, 1, 1], "replace return released");
    let messages = list_collection_changed_record.messages().len();
    let hub_messages = collection_messages(&recorder).len();
    list.clear();
    check([1, 1, 1, 1, 1], "empty clear after clear");
    assert!(!list.remove(&a));
    check([1, 1, 1, 1, 1], "absent remove");
    assert!(list.remove_key(&"a").is_none());
    check([1, 1, 1, 1, 1], "absent remove_key");
    assert!(list.remove_at(0).is_err());
    check([1, 1, 1, 1, 1], "empty remove_at");
    assert_eq!(list_collection_changed_record.messages().len(), messages);
    assert_eq!(collection_messages(&recorder).len(), hub_messages);
    let local_history = list_collection_changed_record.messages();
    let hub_history = recorder.messages();
    check([1, 1, 1, 1, 1], "histories retained");
    a.dispose_by_owner();
    b.dispose_by_owner();
    c.dispose_by_owner();
    duplicate.dispose_by_owner();
    bad.dispose_by_owner();
    assert!(!local_history.is_empty());
    assert!(!hub_history.is_empty());
}

/// COL-063 — keyed delivery is local-before-hub and respects an existing hub transaction
///
/// "Exposes no independent collection batch scope" is an API-absence clause:
/// `KeyedServicedObservableCollection` has no batch method, which a runtime
/// test cannot assert beyond the code compiling without one.
#[test]
fn keyed_serviced_delivery_is_local_before_transactional_hub_delivery() {
    let hub = MessageHub::new();
    let list = KeyedServicedObservableCollection::with_hub(30, hub.clone(), |item: &KeyedItem| {
        Ok(item.key)
    });
    let trace = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let local_trace = trace.clone();
    let local_list = list.clone();
    let _local = list.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            local_trace.lock().unwrap().push((
                "local",
                change.action.clone(),
                local_list.contains_key(&"b"),
            ));
        }
    });
    let external_trace = trace.clone();
    let external_list = list.clone();
    let _external = hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            external_trace.lock().unwrap().push((
                "hub",
                change.action.clone(),
                external_list.contains_key(&"b"),
            ));
        }
    });

    // Outside a hub transaction: state commits first, local precedes hub,
    // and both observers see the committed key.
    list.push(keyed_item("b", 2)).unwrap();
    assert_eq!(
        *trace.lock().unwrap(),
        vec![
            ("local", CollectionChangeAction::Add, true),
            ("hub", CollectionChangeAction::Add, true),
        ]
    );
    assert!(list.remove_key(&"b").is_some());
    trace.lock().unwrap().clear();

    hub.batch(|| {
        list.push(keyed_item("a", 1)).unwrap();
        list.push(keyed_item("b", 2)).unwrap();
        assert_eq!(trace.lock().unwrap().len(), 2);
    });
    assert_eq!(
        trace
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.0)
            .collect::<Vec<_>>(),
        vec!["local", "local", "hub", "hub"]
    );
    assert_eq!(
        trace
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.2)
            .collect::<Vec<_>>(),
        vec![false, true, true, true]
    );
    // Deferred hub delivery keeps the granular Adds; no collapse into Reset.
    assert_eq!(
        trace
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.1.clone())
            .collect::<Vec<_>>(),
        vec![CollectionChangeAction::Add; 4]
    );
}

/// COL-064 — reentrant keyed mutation preserves index consistency and per-operation ordering
#[test]
fn keyed_serviced_reentrant_mutation_preserves_consistent_index_and_delivery_pairs() {
    let hub = MessageHub::new();
    let list = KeyedServicedObservableCollection::with_hub(31, hub.clone(), |item: &KeyedItem| {
        Ok(item.key)
    });
    let trace = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let local_trace = trace.clone();
    let local_list = list.clone();
    let nested = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let nested_guard = nested.clone();
    let _local = list.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            let consistent = local_list.get_by_key(&"outer").is_some()
                && (local_list.contains_key(&"nested") == (local_list.len() == 2));
            local_trace
                .lock()
                .unwrap()
                .push(("local", change.new_index, consistent));
            if !nested_guard.swap(true, std::sync::atomic::Ordering::SeqCst) {
                local_list.upsert(keyed_item("nested", 2)).unwrap();
            }
        }
    });
    let external_trace = trace.clone();
    let external_list = list.clone();
    let _external = hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            let consistent = external_list.get_by_key(&"outer").is_some()
                && (external_list.contains_key(&"nested") == (external_list.len() == 2));
            external_trace
                .lock()
                .unwrap()
                .push(("hub", change.new_index, consistent));
        }
    });

    list.push(keyed_item("outer", 1)).unwrap();

    assert_eq!(
        list.to_vec(),
        vec![keyed_item("outer", 1), keyed_item("nested", 2)]
    );
    let trace = trace.lock().unwrap();
    for index in [Some(0), Some(1)] {
        let local_position = trace
            .iter()
            .position(|entry| entry.0 == "local" && entry.1 == index)
            .unwrap();
        let hub_position = trace
            .iter()
            .position(|entry| entry.0 == "hub" && entry.1 == index)
            .unwrap();
        assert!(local_position < hub_position);
    }
    assert!(trace.iter().all(|entry| entry.2));
}

// Concurrency regression for COL-058/COL-064: mutation commits and delivery
// admission share one ordered turn; the assertion intentionally does not sort.
#[test]
fn keyed_serviced_concurrent_upserts_publish_each_committed_add_position() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct ConcurrentItem(usize);

    let list = KeyedServicedObservableCollection::new(32, |item: &ConcurrentItem| Ok(item.0));
    let list_collection_changed_record = list.collection_changed().record(1024);
    let start = std::sync::Arc::new(std::sync::Barrier::new(33));
    let mut workers = Vec::new();
    for key in 0..32 {
        let worker_list = list.clone();
        let worker_start = start.clone();
        workers.push(std::thread::spawn(move || {
            worker_start.wait();
            assert!(worker_list.upsert(ConcurrentItem(key)).unwrap());
        }));
    }
    start.wait();
    for worker in workers {
        worker.join().unwrap();
    }

    assert_eq!(list.len(), 32);
    for key in 0..32 {
        assert_eq!(list.get_by_key(&key), Some(ConcurrentItem(key)));
    }
    let positions = collection_messages(&list_collection_changed_record)
        .into_iter()
        .map(|message| {
            assert_eq!(message.action, CollectionChangeAction::Add);
            message.new_index.unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(positions, (0..32).collect::<Vec<_>>());
}

#[test]
fn serviced_collection_concurrent_pushes_publish_in_committed_position_order() {
    let list = ServicedObservableCollection::new(33);
    let list_collection_changed_record = list.collection_changed().record(1024);
    let start = std::sync::Arc::new(std::sync::Barrier::new(33));
    let mut workers = Vec::new();
    for value in 0..32 {
        let worker_list = list.clone();
        let worker_start = start.clone();
        workers.push(std::thread::spawn(move || {
            worker_start.wait();
            worker_list.push(value);
        }));
    }
    start.wait();
    for worker in workers {
        worker.join().unwrap();
    }

    let positions = collection_messages(&list_collection_changed_record)
        .into_iter()
        .map(|message| {
            assert_eq!(message.action, CollectionChangeAction::Add);
            message.new_index.unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(positions, (0..32).collect::<Vec<_>>());
}

/// COL-005 — ObservableList<T> with a hub publishes an Add message (payloads: `observable_list_events`)
#[test]
fn observable_list_add_emits_add() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ObservableList::with_hub(1, hub.clone());

    list.push("a");

    assert_eq!(list.to_vec(), vec!["a"]);
    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Add]
    );
}

/// COL-006 — ObservableList<T> with a hub publishes a Remove message at the old index
#[test]
fn observable_list_remove_emits_remove() {
    let hub = MessageHub::new();
    let list = ObservableList::with_hub(1, hub.clone());
    list.push("a");
    list.push("b");
    list.push("c");
    let recorder = hub.record(1024);

    // The hub message carries the position as `old_index`; the typed
    // `item_removed` payload is covered in `observable_list_events`.
    assert_eq!(list.remove_at(1).unwrap(), "b");

    let removals = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change) => Some((change.action, change.old_index)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(removals, vec![(CollectionChangeAction::Remove, Some(1))]);
    assert_eq!(list.to_vec(), vec!["a", "c"]);
}

#[test]
fn observable_list_remove_at_rejects_an_out_of_range_index() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ObservableList::<&str>::with_hub(1, hub.clone());

    assert_eq!(
        list.remove_at(0),
        Err(VmxError::InvalidArgument("index out of range".to_string()))
    );
    assert!(recorder.messages().is_empty());
}

/// COL-007 — ObservableList<T> with a hub publishes Replace without a Count change
#[test]
fn observable_list_replace_emits_replace_without_count_change() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ObservableList::with_hub(1, hub.clone());
    list.push("a");

    let old = list.replace(0, "b").unwrap();

    assert_eq!(old, "a");
    assert_eq!(list.to_vec(), vec!["b"]);
    assert!(collection_actions(&recorder).contains(&CollectionChangeAction::Replace));
}

/// COL-008 — ObservableList<T> Count / PropertyChanged ordering after add
#[test]
fn observable_list_add_emits_count_notification_after_collection_change() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ObservableList::with_hub(1, hub.clone());

    list.push("a");

    let history = recorder.messages();
    assert!(matches!(history[0], Message::CollectionChanged(_)));
    assert!(matches!(history[1], Message::PropertyChanged(_)));
}

/// COL-009 — ObservableList<T> batch suppression
#[test]
fn observable_list_batch_emits_single_reset() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ObservableList::with_hub(1, hub.clone());

    list.batch_update(|| {
        list.push("a");
        list.push("b");
    });

    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Reset]
    );
    assert_eq!(count_notifications(&recorder), 1);
}

/// COL-010 — ObservableDictionary insert and retrieve
#[test]
fn observable_dictionary_insert_and_get() {
    let dictionary = ObservableMultiDictionary::with_hub(1, MessageHub::new());

    dictionary.add("a", 1, "x").unwrap();

    assert_eq!(dictionary.get(&"a", &1), Some("x"));
    assert!(dictionary.contains_key(&"a", &1));
    assert_eq!(dictionary.count(), 1);
    assert!(
        dictionary.add("a", 1, "y").is_err(),
        "add rejects an existing key pair"
    );
    assert_eq!(dictionary.get(&"a", &1), Some("x"));
}

/// COL-011 — ObservableDictionary remove
#[test]
fn observable_dictionary_remove() {
    let dictionary = ObservableMultiDictionary::with_hub(1, MessageHub::new());
    dictionary.add("a", 1, "x").unwrap();

    assert_eq!(dictionary.remove(&"a", &1), Some("x"));
    assert_eq!(dictionary.get(&"a", &1), None);
    assert_eq!(dictionary.remove(&"a", &1), None);
    assert_eq!(dictionary.count(), 0);
}

/// COL-012 — ObservableDictionary replace
#[test]
fn observable_dictionary_replace_existing_key() {
    let hub = MessageHub::new();
    let dictionary = ObservableMultiDictionary::with_hub(1, hub.clone());
    dictionary.add("a", 1, "x").unwrap();
    let recorder = hub.record(1024);

    dictionary.insert("a", 1, "y");

    assert_eq!(dictionary.get(&"a", &1), Some("y"));
    assert_eq!(dictionary.count(), 1);
    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Replace]
    );
}

/// COL-013 — ObservableDictionary distinct-key observable views stay in sync
#[test]
fn observable_multi_dictionary_distinct_key_views_stay_in_sync() {
    let dictionary = ObservableMultiDictionary::with_hub(1, MessageHub::new());

    dictionary.insert("a", 1, "x");
    dictionary.insert("a", 2, "y");
    dictionary.remove(&"a", &1);

    assert_eq!(dictionary.keys1().to_vec(), vec!["a"]);
    assert_eq!(dictionary.keys2().to_vec(), vec![2]);
    assert_eq!(dictionary.count(), 1);
}

/// COL-014 — ObservableDictionary enumeration order is insertion order
#[test]
fn observable_dictionary_keys_are_in_insertion_order() {
    let dictionary = ObservableMultiDictionary::with_hub(1, MessageHub::new());
    dictionary.add("b", 2, "first").unwrap();
    dictionary.add("a", 1, "second").unwrap();
    dictionary.add("b", 3, "third").unwrap();

    assert_eq!(
        dictionary.entries(),
        vec![("b", 2, "first"), ("a", 1, "second"), ("b", 3, "third")]
    );
}

/// COL-015 — ObservableDictionary clear empties keys views
#[test]
fn observable_dictionary_clear_empties_keys() {
    let dictionary = ObservableMultiDictionary::with_hub(1, MessageHub::new());
    dictionary.add("a", 1, "x").unwrap();
    dictionary.add("b", 2, "y").unwrap();

    dictionary.clear();

    assert_eq!(dictionary.count(), 0);
    assert!(dictionary.keys1().is_empty());
    assert!(dictionary.keys2().is_empty());
    assert!(dictionary.entries().is_empty());
}

// The single-key `ObservableDictionary` is a Rust-only convenience outside the
// two-key catalog contract; this keeps its behavior covered.
#[test]
fn single_key_observable_dictionary_round_trip() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let dictionary = ObservableDictionary::new(1, hub.clone());

    dictionary.insert("b", 2);
    dictionary.insert("a", 1);
    dictionary.insert("a", 3);
    assert_eq!(dictionary.get(&"a"), Some(3));
    assert_eq!(dictionary.keys(), vec!["b", "a"]);
    assert_eq!(dictionary.remove(&"b"), Some(2));
    dictionary.clear();

    assert!(dictionary.keys().is_empty());
    assert_eq!(
        collection_actions(&recorder).first(),
        Some(&CollectionChangeAction::Add)
    );
}

/// COL-016 — PagedComposition<TVM> clamps CurrentPageIndex when source shrinks
#[test]
fn paged_composition_clamps_when_source_shrinks() {
    let pages = PagedComposition::new((1..=10).collect::<Vec<_>>(), 3);
    pages.set_current_page_index(2);

    pages.set_source((1..=4).collect());

    assert_eq!(pages.page_count(), 2);
    assert_eq!(pages.current_page_index(), 1);
}

/// COL-017 — PagedComposition<TVM> PageCount derivation under add and remove
#[test]
fn paged_composition_page_count_tracks_add_remove() {
    let pages = PagedComposition::<i32>::new(Vec::new(), 5);
    assert_eq!(pages.page_count(), 0);

    for item in 1..=5 {
        pages.push(item);
    }
    assert_eq!(pages.page_count(), 1);
    pages.push(6);
    assert_eq!(pages.page_count(), 2);
    pages.remove_at(5).unwrap();
    assert_eq!(pages.page_count(), 1);
}

/// COL-018 — PagedComposition<TVM> navigation no-ops at bounds
#[test]
fn paged_composition_navigation_clamps_at_bounds() {
    let pages = PagedComposition::new(vec![1, 2], 1);

    pages.previous_page();
    assert_eq!(pages.current_page_index(), 0);
    pages.next_page();
    pages.next_page();
    assert_eq!(pages.current_page_index(), 1);

    // Catalog scenario: PageSize 3 over 8 items gives PageCount 3.
    let pages = PagedComposition::new((1..=8).collect::<Vec<_>>(), 3);
    assert_eq!(pages.page_count(), 3);
    assert_eq!(pages.current_page_index(), 0);
    pages.move_to_first_page();
    assert_eq!(pages.current_page_index(), 0);
    pages.move_to_last_page();
    assert_eq!(pages.current_page_index(), 2);
    pages.move_to_last_page();
    assert_eq!(pages.current_page_index(), 2);
    assert_eq!(pages.current_page(), vec![7, 8]);
}

/// COL-074 — PagedComposition<TVM> page moves stay in range after the stored copy shrinks
#[test]
fn paged_composition_moves_stay_in_range_after_source_shrink() {
    type PageMove = fn(&PagedComposition<i32>);
    let moves: [(&str, PageMove, usize); 4] = [
        (
            "move_to_first_page",
            PagedComposition::move_to_first_page,
            0,
        ),
        (
            "move_to_previous_page",
            PagedComposition::move_to_previous_page,
            0,
        ),
        ("move_to_next_page", PagedComposition::move_to_next_page, 1),
        ("move_to_last_page", PagedComposition::move_to_last_page, 1),
    ];
    for (name, move_page, expected_index) in moves {
        // Given: PageSize 3 over 10 items, on the last page (index 3).
        let pages = PagedComposition::new((1..=10).collect::<Vec<i32>>(), 3);
        pages.move_to_last_page();
        assert_eq!(pages.current_page_index(), 3, "{name}");

        // When: the stored copy shrinks to 5 items, and then the move runs.
        pages.set_source((1..=5).collect());
        move_page(&pages);

        // Then: the index is in range and the page shows its items.
        assert_eq!(pages.current_page_index(), expected_index, "{name}");
        assert!(pages.current_page_index() < pages.page_count(), "{name}");
    }
}

/// COL-019 — PagedComposition<TVM> PageSize == 0 passes through all items
#[test]
fn page_size_zero_returns_all_items() {
    let pages = PagedComposition::new(vec![1, 2, 3, 4, 5, 6, 7], 0);

    assert!(!pages.is_paging_enabled());
    assert_eq!(pages.page_count(), 1);
    assert_eq!(pages.current_page_index(), 0);
    assert_eq!(pages.current_page(), vec![1, 2, 3, 4, 5, 6, 7]);

    // Pass-through mode always has exactly one page, even for an empty source
    // (spec/21-collections.md §5.3); only PageSize > 0 yields zero pages (§5.4).
    let empty: PagedComposition<i32> = PagedComposition::new(vec![], 0);
    assert_eq!(empty.page_count(), 1);
    assert_eq!(empty.current_page(), Vec::<i32>::new());
}

/// COL-020 — PagedComposition<TVM> empty-source behavior
#[test]
fn paged_composition_empty_source_has_zero_pages() {
    let pages = PagedComposition::<i32>::new(Vec::new(), 5);

    assert_eq!(pages.page_count(), 0);
    assert_eq!(pages.current_page_index(), 0);
    assert!(pages.current_page().is_empty());

    // All four navigation verbs are no-ops on an empty source.
    pages.move_to_first_page();
    pages.move_to_previous_page();
    pages.move_to_next_page();
    pages.move_to_last_page();
    assert_eq!(pages.page_count(), 0);
    assert_eq!(pages.current_page_index(), 0);
    assert!(pages.current_page().is_empty());
}

/// COL-021 — PagedComposition<TVM> composition with SearchableState<T>
#[test]
fn paged_composition_composes_with_searchable_state() {
    let search = SearchableState::new(
        vec![
            "Alpha0", "Zeta0", "Alpha1", "Zeta1", "Alpha2", "Zeta2", "Alpha3", "Zeta3", "Zeta4",
            "Zeta5",
        ],
        |item, term| item.starts_with(term),
    );
    // filtered() uses the term set last, so set the term before paging.
    search.set_search_term("A");
    let pages = PagedComposition::new(search.filtered(), 3);

    assert_eq!(pages.page_count(), 2);
    assert_eq!(pages.current_page(), vec!["Alpha0", "Alpha1", "Alpha2"]);
    pages.set_current_page_index(1);
    // No filtered-out item appears on any page.
    assert_eq!(pages.current_page(), vec!["Alpha3"]);
}

/// COL-022 — ObservableDictionary hub publication
#[test]
fn observable_dictionary_publishes_to_hub() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let dictionary = ObservableMultiDictionary::with_hub(1, hub.clone());

    dictionary.add("a", 1, "x").unwrap();
    dictionary.insert("a", 1, "y");
    dictionary.remove(&"a", &1);
    dictionary.add("b", 2, "z").unwrap();
    dictionary.clear();
    // The second clear finds the dictionary empty and publishes nothing.
    dictionary.clear();

    assert_eq!(
        collection_actions(&recorder),
        vec![
            CollectionChangeAction::Add,
            CollectionChangeAction::Replace,
            CollectionChangeAction::Remove,
            CollectionChangeAction::Add,
            CollectionChangeAction::Reset,
        ]
    );
}

/// COL-022 — each catalog mutation publishes its hub message after the local event
#[test]
fn observable_dictionary_publishes_each_mutation_after_local_event() {
    let hub = MessageHub::new();
    let dictionary = ObservableMultiDictionary::with_hub(1, hub.clone());
    dictionary.add("a", 1, "x").unwrap();
    dictionary.add("b", 2, "y").unwrap();

    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let local_order = order.clone();
    let _local = dictionary.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            local_order
                .lock()
                .unwrap()
                .push(format!("local:{:?}", change.action));
        }
    });
    let hub_order = order.clone();
    let _hub = hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            hub_order
                .lock()
                .unwrap()
                .push(format!("hub:{:?}", change.action));
        }
    });

    // Insert a new entry, remove a different one, replace an existing one, then clear.
    dictionary.insert("c", 3, "z");
    dictionary.remove(&"b", &2);
    dictionary.insert("a", 1, "uno");
    dictionary.clear();

    assert_eq!(
        *order.lock().unwrap(),
        vec![
            "local:Add",
            "hub:Add",
            "local:Remove",
            "hub:Remove",
            "local:Replace",
            "hub:Replace",
            "local:Reset",
            "hub:Reset",
        ]
    );
}

/// COL-022 — a dictionary without a hub completes the four mutations and publishes no hub message
#[test]
fn observable_dictionary_without_hub_completes_mutations() {
    // `new` creates no hub, so no hub message can be published (the no-hub clause
    // holds by construction). The test asserts that the four mutations complete.
    let dictionary = ObservableMultiDictionary::new(1);
    dictionary.add("a", 1, "x").unwrap();
    dictionary.add("b", 2, "y").unwrap();
    dictionary.insert("c", 3, "z");
    dictionary.remove(&"b", &2);
    dictionary.insert("a", 1, "uno");
    dictionary.clear();

    assert_eq!(dictionary.count(), 0);
}

/// COL-023 — ObservableList batch-end Count notification
#[test]
fn observable_list_batch_end_count_notification() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let list = ObservableList::with_hub(1, hub.clone());

    list.batch_update(|| list.push("a"));

    assert_eq!(count_notifications(&recorder), 1);
}

/// Lists hub events as "reset" or "count" in delivery order.
fn reset_and_count_events(recorder: &vmx::MessageRecorder) -> Vec<&'static str> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change)
                if change.action == CollectionChangeAction::Reset =>
            {
                Some("reset")
            }
            Message::PropertyChanged(change) if change.property_name == "Count" => Some("count"),
            _ => None,
        })
        .collect()
}

/// COL-023 — a count-changing batch emits Reset before Count
#[test]
fn observable_list_batch_emits_reset_before_count() {
    let hub = MessageHub::new();
    let list = ObservableList::with_hub(1, hub.clone());
    list.push(10);
    let recorder = hub.record(1024);

    list.batch_update(|| {
        list.push(20);
        list.push(30);
    });

    assert_eq!(reset_and_count_events(&recorder), vec!["reset", "count"]);
    assert_eq!(list.len(), 3);
}

/// COL-023 — an empty batch emits nothing
#[test]
fn observable_list_empty_batch_emits_nothing() {
    let hub = MessageHub::new();
    let list = ObservableList::with_hub(1, hub.clone());
    list.push(1);
    let recorder = hub.record(1024);

    list.batch_update(|| {});

    assert!(reset_and_count_events(&recorder).is_empty());
}

/// COL-023 — a count-preserving batch emits Reset but no Count
#[test]
fn observable_list_replace_only_batch_emits_reset_without_count() {
    let hub = MessageHub::new();
    let list = ObservableList::with_hub(1, hub.clone());
    list.push(1);
    list.push(2);
    let recorder = hub.record(1024);

    list.batch_update(|| {
        list.replace(0, 99).unwrap();
    });

    assert_eq!(reset_and_count_events(&recorder), vec!["reset"]);
}

/// COL-024 — TokenPagedComposition<TVM,TToken> initial state
#[test]
fn token_paged_initial_state_is_empty_and_loadable() {
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, |_| Ok((vec![1], Some(1))));

    assert!(pages.items().is_empty());
    assert_eq!(pages.current_token(), None);
    assert!(pages.has_more());
    assert!(pages.load_more_command().can_execute());
}

/// COL-025 — token load-more appends items and advances token
#[test]
fn token_load_more_appends_and_passes_next_token() {
    let seen_tokens = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = seen_tokens.clone();
    let pages = TokenPagedComposition::with_loader(Some(999), move |token| {
        seen.lock().unwrap().push(token);
        match token {
            None => Ok((vec![1, 2], Some(7))),
            Some(7) => Ok((vec![3], None)),
            _ => Ok((Vec::new(), None)),
        }
    });

    pages.load_next().unwrap();
    assert_eq!(pages.items(), vec![1, 2]);
    assert_eq!(pages.current_token(), Some(7));

    pages.load_next().unwrap();
    assert_eq!(pages.items(), vec![1, 2, 3]);
    assert_eq!(*seen_tokens.lock().unwrap(), vec![None, Some(7)]);
}

/// COL-026 — terminal token disables load-more
#[test]
fn token_terminal_token_disables_load_more() {
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, |_| Ok((vec![1], None)));

    pages.load_next().unwrap();

    assert!(!pages.has_more());
    assert!(!pages.load_more_command().can_execute());
}

/// COL-027 — refresh refetches from the initial token
#[test]
fn token_refresh_refetches_from_initial_token() {
    let seen_tokens = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = seen_tokens.clone();
    let pages = TokenPagedComposition::with_loader(Some(999), move |token| {
        seen.lock().unwrap().push(token);
        match seen.lock().unwrap().len() {
            1 => Ok((vec![1, 2], Some(9))),
            _ => Ok((vec![5], Some(3))),
        }
    });

    pages.load_next().unwrap();
    pages.refresh().unwrap();

    assert_eq!(pages.items(), vec![5]);
    assert_eq!(pages.current_token(), Some(3));
    assert_eq!(*seen_tokens.lock().unwrap(), vec![None, None]);
}

/// COL-028 — refresh dedup suppresses redundant mutation
#[test]
fn token_refresh_dedup_suppresses_redundant_reset() {
    let hub = MessageHub::new();
    let pages = TokenPagedComposition::with_loader_and_hub(
        None,
        |token| match token {
            None => Ok((vec![1, 2], Some(1))),
            Some(1) => Ok((vec![3], Some(2))),
            _ => Ok((Vec::new(), None)),
        },
        hub,
    );
    let pages_hub_record = pages.hub().record(1024);

    pages.load_next().unwrap();
    pages.load_next().unwrap();
    pages.refresh().unwrap();

    assert_eq!(pages.items(), vec![1, 2, 3]);
    assert_eq!(
        collection_actions(&pages_hub_record),
        vec![CollectionChangeAction::Reset, CollectionChangeAction::Reset]
    );
}

#[test]
fn token_auto_refresh_dedups_against_the_accumulator_head() {
    let first = ComponentVm::new("first");
    let second = ComponentVm::new("second");
    let pages = TokenPagedComposition::with_auto_construct_loader(None, {
        let first = first.clone();
        let second = second.clone();
        move |token| match token {
            None => Ok((vec![first.clone()], Some(1))),
            Some(1) => Ok((vec![second.clone()], Some(2))),
            _ => Ok((Vec::new(), None)),
        }
    });
    let pages_hub_record = pages.hub().record(1024);

    pages.load_next().unwrap();
    pages.load_next().unwrap();
    pages.refresh().unwrap();

    assert_eq!(pages.items(), vec![first, second]);
    assert_eq!(
        collection_actions(&pages_hub_record),
        vec![CollectionChangeAction::Reset, CollectionChangeAction::Reset]
    );
}

#[test]
fn token_commands_are_single_flight_and_publish_eligibility_changes() {
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = std::sync::Arc::new(std::sync::Mutex::new(release_rx));
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pages = TokenPagedComposition::with_loader(None, {
        let calls = calls.clone();
        move |_| {
            let call = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if call == 0 {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
                Ok((vec![1], None))
            } else {
                Ok((vec![1], Some(1)))
            }
        }
    });
    let pages_hub_record = pages.hub().record(1024);
    let load = pages.load_more_command();
    let eligibility_events = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed_events = eligibility_events.clone();
    let _subscription = load.can_execute_changed().subscribe(move |_| {
        observed_events.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });

    let first = load.execute_async();
    started_rx.recv().unwrap();
    assert!(load.is_executing());
    assert!(!load.can_execute());
    release_tx.send(()).unwrap();
    first.join().unwrap().unwrap();
    assert!(!load.can_execute());
    let property_names = pages_hub_record
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change) => Some(change.property_name),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(property_names, vec!["items", "current_token", "has_more"]);
    let after_terminal = eligibility_events.load(std::sync::atomic::Ordering::SeqCst);
    assert!(after_terminal > 0);

    pages.refresh().unwrap();

    assert!(load.can_execute());
    assert!(eligibility_events.load(std::sync::atomic::Ordering::SeqCst) > after_terminal);
}

#[test]
fn token_reset_observer_disposal_stops_later_notifications() {
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, |_| Ok((vec![1], Some(1))));
    let pages_hub_record = pages.hub().record(1024);
    let load = pages.load_more_command();
    let eligibility_events = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed_events = eligibility_events.clone();
    let _command_subscription = load.can_execute_changed().subscribe(move |_| {
        observed_events.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let disposing_pages = pages.clone();
    let _hub_subscription = pages.hub().subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(_)) {
            disposing_pages.dispose();
        }
    });

    pages.load_next().unwrap();

    assert!(pages_hub_record
        .messages()
        .iter()
        .all(|message| !matches!(message, Message::PropertyChanged(_))));
    // The load command's own one disposal notification (CMD-025) is the second.
    assert_eq!(
        eligibility_events.load(std::sync::atomic::Ordering::SeqCst),
        2
    );
}

#[test]
fn token_reset_observer_can_start_refresh_without_deadlock() {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pages = TokenPagedComposition::with_loader(None, {
        let calls = calls.clone();
        move |_| match calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => Ok((vec![1], Some(1))),
            _ => Ok((vec![2], Some(2))),
        }
    });
    let callback_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (finished_tx, finished_rx) = std::sync::mpsc::channel();
    let callback_pages = pages.clone();
    let _subscription = pages.hub().subscribe({
        let callback_count = callback_count.clone();
        move |message| {
            if !matches!(message, Message::CollectionChanged(_)) {
                return;
            }
            if callback_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                callback_pages.refresh().unwrap();
            } else {
                finished_tx.send(()).unwrap();
            }
        }
    });

    pages.load_next().unwrap();
    finished_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("reentrant refresh completed");

    assert_eq!(pages.items(), vec![2]);
}

/// COL-029 — token-paged collection changes use reset semantics
#[test]
fn token_load_uses_reset_collection_event() {
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, |_| Ok((vec![1], Some(1))));
    let pages_hub_record = pages.hub().record(1024);

    pages.load_next().unwrap();

    assert_eq!(
        collection_actions(&pages_hub_record),
        vec![CollectionChangeAction::Reset]
    );
}

/// COL-078 — a token-paged load of an empty page publishes no Reset
#[test]
fn token_load_of_an_empty_page_publishes_no_reset() {
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, |_| Ok((Vec::new(), None)));
    let pages_hub_record = pages.hub().record(1024);

    pages.load_next().unwrap();

    assert_eq!(
        collection_actions(&pages_hub_record),
        Vec::<CollectionChangeAction>::new()
    );
    let property_names = pages_hub_record
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change) => Some(change.property_name),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(property_names, vec!["items", "current_token", "has_more"]);
    assert!(!pages.has_more());
}

/// COL-030 — token-paged auto-construct-on-add
#[test]
fn token_auto_construct_constructs_before_reset_event() {
    let child = ComponentVm::with_model("child", "model", MessageHub::new(), vmx::NullDispatcher);
    let observed_status = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = observed_status.clone();
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| Ok((vec![child.clone()], None)),
    );
    let pages_for_observer = pages.clone();

    let _subscription = pages.hub().subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(_)) {
            observed
                .lock()
                .unwrap()
                .push(pages_for_observer.items()[0].status());
        }
    });

    pages.load_next().unwrap();

    assert_eq!(
        *observed_status.lock().unwrap(),
        vec![ConstructionStatus::Constructed]
    );
}

fn eventually(condition: impl Fn() -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    condition()
}

/// COL-075 — a failed auto-construct load rolls the page back and publishes nothing.
/// Catalog: the second of three construct hooks fails, so the load fails. The first
/// item, which the load constructed, is Destructed and the third never constructs.
/// Items, the token and hasMore are unchanged, and no hub notification is sent.
#[test]
fn token_failed_auto_construct_load_rolls_back_the_page() {
    let first = ComponentVm::with_model("first", "model", MessageHub::new(), vmx::NullDispatcher);
    let second = ComponentVm::with_model("second", "model", MessageHub::new(), vmx::NullDispatcher);
    second.on_construct(|| Err(VmxError::Other("construct failed".to_string())));
    let third = ComponentVm::with_model("third", "model", MessageHub::new(), vmx::NullDispatcher);
    let page = vec![first.clone(), second.clone(), third.clone()];
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| Ok((page.clone(), Some(1))),
    );
    let notifications = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = notifications.clone();
    let _subscription = pages.hub().subscribe(move |message| {
        if matches!(
            message,
            Message::CollectionChanged(_) | Message::PropertyChanged(_)
        ) {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });

    let outcome = pages
        .load_more_command()
        .execute_async()
        .join()
        .expect("the load does not panic");

    assert_eq!(
        outcome,
        Err(VmxError::Other("construct failed".to_string()))
    );
    assert!(pages.items().is_empty());
    assert_eq!(pages.current_token(), None);
    assert!(pages.has_more());
    assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        vec![first.status(), second.status(), third.status()],
        vec![ConstructionStatus::Destructed; 3]
    );
}

/// COL-075 — a failed auto-construct refresh keeps the accumulator and publishes nothing.
/// Catalog: a refresh that replaces the accumulator constructs its fresh page. When one
/// construct fails, the refresh fails, the fresh items it constructed are Destructed, and
/// Items, the token and the notifications are unchanged.
#[test]
fn token_failed_auto_construct_refresh_keeps_the_accumulator() {
    let kept = ComponentVm::with_model("kept", "model", MessageHub::new(), vmx::NullDispatcher);
    let fresh_first =
        ComponentVm::with_model("fresh-1", "model", MessageHub::new(), vmx::NullDispatcher);
    let fresh_second =
        ComponentVm::with_model("fresh-2", "model", MessageHub::new(), vmx::NullDispatcher);
    fresh_second.on_construct(|| Err(VmxError::Other("construct failed".to_string())));
    let fresh_third =
        ComponentVm::with_model("fresh-3", "model", MessageHub::new(), vmx::NullDispatcher);
    let fresh = vec![
        fresh_first.clone(),
        fresh_second.clone(),
        fresh_third.clone(),
    ];
    let first_page = vec![kept.clone()];
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let loader_calls = calls.clone();
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| {
            if loader_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Ok((first_page.clone(), Some(1)))
            } else {
                Ok((fresh.clone(), None))
            }
        },
    );
    pages.load_next().unwrap();
    let notifications = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = notifications.clone();
    let _subscription = pages.hub().subscribe(move |message| {
        if matches!(
            message,
            Message::CollectionChanged(_) | Message::PropertyChanged(_)
        ) {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });

    let outcome = pages
        .refresh_command()
        .execute_async()
        .join()
        .expect("the refresh does not panic");

    assert_eq!(
        outcome,
        Err(VmxError::Other("construct failed".to_string()))
    );
    assert_eq!(
        pages
            .items()
            .iter()
            .map(|item| item.id())
            .collect::<Vec<_>>(),
        vec![kept.id()]
    );
    assert_eq!(pages.current_token(), Some(1));
    assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        vec![
            fresh_first.status(),
            fresh_second.status(),
            fresh_third.status()
        ],
        vec![ConstructionStatus::Destructed; 3]
    );
    assert_eq!(kept.status(), ConstructionStatus::Constructed);
}

/// COL-075 — a failed auto-construct load keeps an item constructed before it.
/// Catalog: an item that was Constructed before the load keeps that status when a
/// later construct fails. Only the item the load constructed is Destructed.
#[test]
fn token_failed_auto_construct_load_keeps_an_item_constructed_before_it() {
    let prior = ComponentVm::with_model("prior", "model", MessageHub::new(), vmx::NullDispatcher);
    prior.construct().expect("the prior item constructs");
    let fresh = ComponentVm::with_model("fresh", "model", MessageHub::new(), vmx::NullDispatcher);
    let bad = ComponentVm::with_model("bad", "model", MessageHub::new(), vmx::NullDispatcher);
    bad.on_construct(|| Err(VmxError::Other("construct failed".to_string())));
    let page = vec![prior.clone(), fresh.clone(), bad.clone()];
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| Ok((page.clone(), None)),
    );

    let outcome = pages
        .load_more_command()
        .execute_async()
        .join()
        .expect("the load does not panic");

    assert_eq!(
        outcome,
        Err(VmxError::Other("construct failed".to_string()))
    );
    assert!(pages.items().is_empty());
    assert_eq!(prior.status(), ConstructionStatus::Constructed);
    assert_eq!(fresh.status(), ConstructionStatus::Destructed);
    assert_eq!(bad.status(), ConstructionStatus::Destructed);
}

/// COL-075 — a failed rollback returns the rollback failure once, with both errors.
/// Catalog: the first item constructs, then the second construct fails. The destruct of
/// the first item also fails, so the load fails with a ContainerRollback error that
/// holds both failures. Through execute(), the error stream receives that error once.
#[test]
fn token_failed_rollback_returns_the_rollback_failure_once() {
    let expected = VmxError::ContainerRollback {
        original: Box::new(VmxError::Other("construct failed".to_string())),
        compensation: Box::new(VmxError::Other("destruct failed".to_string())),
    };
    assert_eq!(
        expected.to_string(),
        "lifecycle operation failed: construct failed; \
         lifecycle compensation also failed: destruct failed"
    );
    let stuck_page = || {
        let stuck =
            ComponentVm::with_model("stuck", "model", MessageHub::new(), vmx::NullDispatcher);
        stuck.on_destruct(|| Err(VmxError::Other("destruct failed".to_string())));
        let bad = ComponentVm::with_model("bad", "model", MessageHub::new(), vmx::NullDispatcher);
        bad.on_construct(|| Err(VmxError::Other("construct failed".to_string())));
        vec![stuck, bad]
    };

    let by_join = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| Ok((stuck_page(), Some(1))),
    );
    let outcome = by_join
        .load_more_command()
        .execute_async()
        .join()
        .expect("the load does not panic");
    assert_eq!(outcome, Err(expected.clone()));
    assert!(by_join.items().is_empty());
    assert_eq!(by_join.current_token(), None);

    let by_execute = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| Ok((stuck_page(), Some(1))),
    );
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = errors.clone();
    let _subscription = by_execute
        .load_more_command()
        .error_stream()
        .subscribe(move |error| observed.lock().unwrap().push(error));
    by_execute.load_more_command().execute();

    assert!(eventually(|| !errors.lock().unwrap().is_empty()));
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(*errors.lock().unwrap(), vec![expected]);
}

/// A page item that is already Disposed fails the load with its construct error,
/// and the items constructed before it are destructed, as for any failed construct
/// (spec 21 §6.2, ADR-0261).
#[test]
fn token_failed_auto_construct_load_rejects_a_disposed_item() {
    let first = ComponentVm::with_model("first", "model", MessageHub::new(), vmx::NullDispatcher);
    let disposed =
        ComponentVm::with_model("disposed", "model", MessageHub::new(), vmx::NullDispatcher);
    disposed.dispose().expect("the item disposes");
    let page = vec![first.clone(), disposed.clone()];
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| Ok((page.clone(), None)),
    );

    let outcome = pages
        .load_more_command()
        .execute_async()
        .join()
        .expect("the load does not panic");

    assert!(
        matches!(
            outcome,
            Err(VmxError::InvalidLifecycleTransition {
                from: ConstructionStatus::Disposed,
                operation: "construct",
            })
        ),
        "a disposed page item fails the load with its construct error, got {outcome:?}"
    );
    assert!(pages.items().is_empty());
    assert_eq!(first.status(), ConstructionStatus::Destructed);
    assert_eq!(disposed.status(), ConstructionStatus::Disposed);
}

/// DISP-006 — token paging disposal terminally disables owned commands and direct loading
#[test]
fn token_paging_dispose_is_idempotent_and_terminal() {
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, |_| Ok((vec![1], Some(1))));
    let load_more = pages.load_more_command();
    let refresh = pages.refresh_command();

    pages.dispose();
    pages.dispose();
    pages.load_next().unwrap();
    pages.refresh().unwrap();
    pages.load_more(|_| Ok((vec![2], Some(2)))).unwrap();
    load_more.execute();
    refresh.execute();

    assert!(pages.items().is_empty());
    assert!(!load_more.can_execute());
    assert!(!refresh.can_execute());
}

#[test]
fn token_paging_dispose_wins_against_an_in_flight_loader() {
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = std::sync::Arc::new(std::sync::Mutex::new(release_rx));
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, move |_| {
        started_tx.send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
        Ok((vec![1], Some(1)))
    });
    let loading = pages.clone();
    let worker = std::thread::spawn(move || loading.load_next().unwrap());

    started_rx.recv().unwrap();
    pages.dispose();
    release_tx.send(()).unwrap();
    worker.join().unwrap();

    assert!(pages.items().is_empty());
    assert_eq!(pages.current_token(), None);
    assert!(pages.has_more());
}

#[test]
fn token_paging_dispose_prevents_late_auto_construction_and_commit() {
    let child = ComponentVm::with_model("child", "model", MessageHub::new(), vmx::NullDispatcher);
    let loaded_child = child.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = std::sync::Arc::new(std::sync::Mutex::new(release_rx));
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| {
            started_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Ok((vec![loaded_child.clone()], Some(1)))
        },
    );
    let loading = pages.clone();
    let worker = std::thread::spawn(move || loading.load_next().unwrap());

    started_rx.recv().unwrap();
    pages.dispose();
    release_tx.send(()).unwrap();
    worker.join().unwrap();

    assert_eq!(child.status(), ConstructionStatus::Destructed);
    assert!(pages.items().is_empty());
    assert_eq!(pages.current_token(), None);
}

/// COL-031 — PagedComposition<TVM> observes composite collection changes
#[test]
fn paged_composition_can_recompute_after_source_collection_changes() {
    let hub = MessageHub::new();
    let source: vmx::CompositeVm<ComponentVm<&str>> =
        vmx::CompositeVm::with_services("source", hub.clone(), vmx::NullDispatcher::new());
    let child = |name| ComponentVm::with_model(name, name, hub.clone(), vmx::NullDispatcher::new());
    source.add(child("a")).unwrap();
    source.add(child("b")).unwrap();
    let pages = PagedComposition::from_composite(&source, 2);
    let recorder = pages.hub().record(64);

    source.add(child("c")).unwrap();

    assert_eq!(pages.page_count(), 2);
    assert_eq!(pages.current_page().len(), 2);
    pages.move_to_next_page();
    assert_eq!(pages.current_page(), vec![source.items()[2].clone()]);
    let names: Vec<_> = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change) => Some(change.property_name),
            _ => None,
        })
        .collect();
    assert_eq!(&names[..2], ["page_count", "items"]);
}

/// COL-010 — ObservableDictionary Add carries its insertion position
#[test]
fn observable_dictionary_add_publishes_its_insertion_index() {
    let hub = MessageHub::new();
    let dictionary = ObservableDictionary::new(1, hub.clone());
    let recorder = hub.record(1024);

    dictionary.insert("a", 1);
    dictionary.insert("b", 2);
    dictionary.insert("a", 3);

    let indices: Vec<Option<usize>> = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change) => Some(change.new_index),
            _ => None,
        })
        .collect();
    // A Replace carries the entry's position (spec/21 §4.7, ADR-0193).
    assert_eq!(indices, vec![Some(0), Some(1), Some(0)]);
}

/// COL-010 — ObservableMultiDictionary Add carries its insertion position
#[test]
fn observable_multi_dictionary_add_publishes_its_insertion_index() {
    let hub = MessageHub::new();
    let dictionary = ObservableMultiDictionary::with_hub(1, hub.clone());
    let recorder = hub.record(1024);

    dictionary.add("a", 1, "x").unwrap();
    dictionary.insert("b", 2, "y");

    let indices: Vec<Option<usize>> = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change) => Some(change.new_index),
            _ => None,
        })
        .collect();
    assert_eq!(indices, vec![Some(0), Some(1)]);
}

/// COL-077 — a token pager never disposes the items it holds or drops.
#[test]
fn token_pager_never_disposes_the_items_it_holds_or_drops() {
    let a1 = ComponentVm::with_model("a1", "model", MessageHub::new(), vmx::NullDispatcher);
    let a2 = ComponentVm::with_model("a2", "model", MessageHub::new(), vmx::NullDispatcher);
    let b1 = ComponentVm::with_model("b1", "model", MessageHub::new(), vmx::NullDispatcher);
    let b2 = ComponentVm::with_model("b2", "model", MessageHub::new(), vmx::NullDispatcher);
    let first = vec![a1.clone(), a2.clone()];
    let second = vec![b1.clone(), b2.clone()];
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = calls.clone();
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_| {
            if counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Ok((first.clone(), Some(1)))
            } else {
                Ok((second.clone(), None))
            }
        },
    );

    pages.load_next().unwrap();
    pages.refresh().unwrap();

    assert_eq!(a1.status(), ConstructionStatus::Constructed);
    assert_eq!(a2.status(), ConstructionStatus::Constructed);
    pages.dispose();
    pages.dispose();
    for vm in [&a1, &a2, &b1, &b2] {
        assert_eq!(vm.status(), ConstructionStatus::Constructed);
    }
}

/// The events a filtered view's paging stream and changed stream send, in order.
type ViewEvents = std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>;

fn filtered_child(model: i32) -> ComponentVm<i32> {
    ComponentVm::with_model(
        "child",
        model,
        MessageHub::new(),
        vmx::NullDispatcher::new(),
    )
}

/// Records `view`'s paging stream and changed stream in one log, each with a
/// completion marker. The returned subscriptions must stay alive.
fn record_view_events(
    view: &vmx::FilteredCompositeVm<ComponentVm<i32>>,
) -> (ViewEvents, Vec<vmx::ValueSubscription>) {
    let events = ViewEvents::default();
    let streams = [
        (view.visible_changed(), "reset", "reset-completed"),
        (view.changed(), "changed", "changed-completed"),
    ];
    let mut subscriptions = Vec::new();
    for (stream, name, completed) in streams {
        let (log, done) = (events.clone(), events.clone());
        subscriptions.push(stream.subscribe_with_completion(
            move |()| log.lock().unwrap().push(name),
            move || done.lock().unwrap().push(completed),
        ));
    }
    (events, subscriptions)
}

fn take_view_events(events: &ViewEvents) -> Vec<&'static str> {
    std::mem::take(&mut events.lock().unwrap())
}

/// COL-084 — a filtered view publishes a collection Reset after each recompute
#[test]
fn col_084_filtered_view_publishes_one_reset_per_recompute_before_changed() {
    let source = vmx::CompositeVm::new("source");
    for model in 1..=4 {
        source.add(filtered_child(model)).unwrap();
    }
    let view = FilteredCompositeVm::new(source.clone(), |_: &ComponentVm<i32>| true);
    let (events, _subscriptions) = record_view_events(&view);

    view.set_predicate(|vm: &ComponentVm<i32>| vm.model() % 2 == 0);
    assert_eq!(take_view_events(&events), ["reset", "changed"]);

    source.add(filtered_child(6)).unwrap();
    assert_eq!(take_view_events(&events), ["reset", "changed"]);

    let scored =
        FilteredCompositeVm::scored(source.clone(), |vm: &ComponentVm<i32>| Some(vm.model()));
    let (scored_events, _scored_subscriptions) = record_view_events(&scored);
    scored.refresh_scores();
    assert_eq!(take_view_events(&scored_events), ["reset", "changed"]);

    let other = view.visible()[1].clone();
    view.set_current(Some(other)).unwrap();
    assert_eq!(take_view_events(&events), ["changed"]);

    view.dispose();
    assert_eq!(
        take_view_events(&events),
        ["reset-completed", "changed-completed"]
    );
    view.set_predicate(|_: &ComponentVm<i32>| true);
    source.add(filtered_child(7)).unwrap();
    assert!(take_view_events(&events).is_empty());
}

fn models(items: &[ComponentVm<i32>]) -> Vec<i32> {
    items.iter().map(ComponentVm::model).collect()
}

/// COL-085 — a pager over a filtered view follows Visible
#[test]
fn col_085_pager_over_filtered_view_follows_visible_and_leaves_current_alone() {
    let source = vmx::CompositeVm::new("source");
    for model in 1..=10 {
        source.add(filtered_child(model)).unwrap();
    }
    let view = FilteredCompositeVm::new(source.clone(), |_: &ComponentVm<i32>| true);
    let pages = PagedComposition::from_filtered(&view, 3);
    pages.set_current_page_index(3);
    assert_eq!(pages.page_count(), 4);
    assert_eq!(models(&pages.current_page()), [10]);
    source.set_current(Some(source.items()[1].clone())).unwrap();

    view.set_predicate(|vm: &ComponentVm<i32>| vm.model() <= 4);

    assert_eq!(pages.page_count(), 2);
    assert_eq!(pages.current_page_index(), 1);
    assert_eq!(models(&pages.current_page()), [4]);
    assert_eq!(source.current().map(|vm| vm.model()), Some(2));

    view.dispose();
    source.add(filtered_child(11)).unwrap();
    assert_eq!(pages.page_count(), 2);
    assert_eq!(models(&pages.current_page()), [4]);
}
