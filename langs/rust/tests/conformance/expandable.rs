use std::sync::{Arc, Mutex};

use vmx::{
    walk_expanded, ComponentVm, ExpandableState, HierarchicalVm, Message, TreeNodeRef,
    ValueSubscription,
};

/// Records every value the typed expansion stream sends.
fn record_expansion_changes(state: &ExpandableState) -> (Arc<Mutex<Vec<bool>>>, ValueSubscription) {
    let values = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&values);
    let subscription = state
        .expansion_changes()
        .subscribe(move |value| sink.lock().unwrap().push(value));
    (values, subscription)
}

fn node(name: &str, expansion: Option<bool>) -> HierarchicalVm<String> {
    let node = HierarchicalVm::new(name, name.to_string());
    if let Some(expanded) = expansion {
        node.compose_expansion(ExpandableState::with_initial(expanded))
            .unwrap();
    }
    node
}

fn models(nodes: Vec<TreeNodeRef>) -> Vec<String> {
    nodes
        .iter()
        .map(|node| node.downcast::<HierarchicalVm<String>>().unwrap().model())
        .collect()
}

/// EXP-001 — ExpandableState defaults to collapsed
#[test]
fn expandable_state_defaults_to_collapsed() {
    let state = ExpandableState::new();

    assert!(!state.is_expanded());
    assert!(state.can_expand());
    assert!(!state.can_collapse());
}

#[test]
fn expandable_state_supports_initially_expanded_construction() {
    assert!(ExpandableState::with_initial(true).is_expanded());
    assert!(ExpandableState::new_expanded().is_expanded());
}

/// EXP-002 — Expand flips state and emits IsExpandedChanged
#[test]
fn expand_flips_state_and_emits_once() {
    let state = ExpandableState::new();
    let state_expanded_changed_record = state.expanded_changed().record(1024);
    let (typed, _typed_subscription) = record_expansion_changes(&state);

    state.expand();

    assert!(state.is_expanded());
    assert_eq!(*typed.lock().unwrap(), vec![true]);
    // The emission's payload is the new value, carried as the message name.
    let values = || {
        state_expanded_changed_record
            .messages()
            .into_iter()
            .map(|message| match message {
                Message::Custom { name, .. } => name,
                other => panic!("unexpected expansion message {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(values(), vec!["true".to_string()]);

    state.expand();

    assert!(state.is_expanded());
    assert_eq!(
        values(),
        vec!["true".to_string()],
        "repeat expand is a no-op"
    );
    assert_eq!(
        *typed.lock().unwrap(),
        vec![true],
        "repeat expand sends nothing on the typed stream"
    );
}

/// EXP-003 — Collapse flips state back
#[test]
fn collapse_flips_state_back() {
    let state = ExpandableState::new_expanded();
    assert!(state.is_expanded());
    let state_expanded_changed_record = state.expanded_changed().record(1024);
    let (typed, _typed_subscription) = record_expansion_changes(&state);

    state.collapse();

    assert!(!state.is_expanded());
    assert_eq!(*typed.lock().unwrap(), vec![false]);
    // The emission's payload is the new value, carried as the message name.
    let values = state_expanded_changed_record
        .messages()
        .into_iter()
        .map(|message| match message {
            vmx::Message::Custom { name, .. } => name,
            other => panic!("unexpected expansion message {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(values, vec!["false"]);
}

/// EXP-004 — ToggleExpansion alternates state
#[test]
fn toggle_expansion_alternates_state() {
    let state = ExpandableState::new();

    state.toggle_expansion();
    state.toggle_expansion();
    assert!(!state.is_expanded());
    state.toggle_expansion();
    assert!(state.is_expanded());
}

#[test]
fn expansion_changes_does_not_replay_the_current_value() {
    let state = ExpandableState::new_expanded();

    let (typed, _typed_subscription) = record_expansion_changes(&state);

    assert!(typed.lock().unwrap().is_empty());
}

#[test]
fn expandable_state_dispose_is_idempotent_and_makes_changes_inert() {
    let state = ExpandableState::new_expanded();
    let changes = state.expanded_changed();
    let recorder = changes.record(1024);
    let (typed, _typed_subscription) = record_expansion_changes(&state);

    state.dispose();
    state.dispose();
    state.collapse();

    assert!(state.is_expanded());
    assert!(recorder.messages().is_empty());
    assert!(typed.lock().unwrap().is_empty());
    state.toggle_expansion();
    assert!(state.is_expanded());
    assert!(recorder.messages().is_empty());
    assert!(
        typed.lock().unwrap().is_empty(),
        "the disposed typed stream sends nothing"
    );
}

/// Under concurrent changes the typed stream ends on the current value: an
/// older value that loses the race to a newer commit is skipped (ADR-0206).
#[test]
fn expansion_changes_end_on_the_current_value_across_threads() {
    let state = ExpandableState::new();
    let (typed, _typed_subscription) = record_expansion_changes(&state);
    let start = Arc::new(std::sync::Barrier::new(8));
    let workers = (0..8)
        .map(|_| {
            let state = state.clone();
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                for _ in 0..200 {
                    state.toggle_expansion();
                }
            })
        })
        .collect::<Vec<_>>();
    for worker in workers {
        worker.join().unwrap();
    }

    let expanded = state.is_expanded();
    assert_eq!(typed.lock().unwrap().last().copied(), Some(expanded));
    assert_eq!(state.expansion_changes().value(), expanded);
}

/// The owner recipe in `docs/content/primitives/state-reactive-helpers.md`:
/// the owner forwards each typed value as a property change and disposes the
/// subscription and the helper with itself.
#[test]
fn owner_recipe_forwards_expansion_changes_and_disposes_with_the_owner() {
    // docs-snippet:start rust-expansion-forwarder
    let expansion = ExpandableState::new();
    let owner = ComponentVm::new("tree-node");
    let forwarder_owner = owner.clone();
    let forwarder = expansion
        .expansion_changes()
        .subscribe(move |_expanded| forwarder_owner.notify_property_changed("is_expanded"));
    // The owner disposes the subscription and the helper with itself.
    let owned_expansion = expansion.clone();
    owner.own(move || {
        forwarder.dispose();
        owned_expansion.dispose();
    });
    // docs-snippet:end rust-expansion-forwarder
    let changes = owner.hub().record(1024);

    expansion.expand();
    owner.dispose().unwrap();
    expansion.collapse();

    let forwarded = changes
        .messages()
        .into_iter()
        .filter(|message| {
            matches!(message, Message::PropertyChanged(change) if change.property_name == "is_expanded")
        })
        .count();
    assert_eq!(
        forwarded, 1,
        "one forwarded change before the owner's disposal"
    );
    assert!(
        expansion.is_expanded(),
        "the disposed helper ignores collapse"
    );
}

/// EXP-005 — walk_expanded skips descendants of collapsed nodes
#[test]
fn walk_expanded_skips_collapsed_descendants() {
    let root = node("root", Some(true));
    let a = node("a", None);
    let b = node("b", Some(false));
    b.add_child(node("b1", None)).unwrap();
    b.add_child(node("b2", None)).unwrap();
    root.add_child(a).unwrap();
    root.add_child(b.clone()).unwrap();

    let names = models(walk_expanded(&root).unwrap());

    assert_eq!(names, vec!["root", "a", "b"]);

    b.expansion().unwrap().expand();
    let names = models(walk_expanded(&root).unwrap());
    assert_eq!(names, vec!["root", "a", "b", "b1", "b2"]);
}

fn expansion_values(record: &vmx::MessageRecorder) -> Vec<String> {
    record
        .messages()
        .into_iter()
        .map(|message| match message {
            Message::Custom { name, .. } => name,
            other => panic!("unexpected expansion message {other:?}"),
        })
        .collect()
}

/// EXP-006 — Expansion command predicates track the can checks and re-fire on each change
#[test]
fn expansion_command_predicates_track_can_checks_and_refire() {
    let state = ExpandableState::new();
    let expand = state.expand_command();
    let collapse = state.collapse_command();
    let toggle = state.toggle_expansion_command();
    let records =
        [&expand, &collapse, &toggle].map(|command| command.can_execute_changed().record(1024));
    let counts = || {
        records
            .iter()
            .map(|record| record.messages().len())
            .collect::<Vec<_>>()
    };

    assert!(expand.can_execute());
    assert!(!collapse.can_execute());
    assert!(toggle.can_execute());

    state.expand();
    assert_eq!(counts(), vec![1, 1, 1]);
    assert!(!expand.can_execute());
    assert!(collapse.can_execute());
    assert!(toggle.can_execute());

    state.expand(); // a no-op verb is not an expansion change
    assert_eq!(counts(), vec![1, 1, 1]);

    state.collapse();
    assert_eq!(counts(), vec![2, 2, 2]);
    assert!(expand.can_execute());
    assert!(!collapse.can_execute());

    // Every read returns a clone of the same command.
    state.expand_command().raise_can_execute_changed();
    state.collapse_command().raise_can_execute_changed();
    state.toggle_expansion_command().raise_can_execute_changed();
    assert_eq!(counts(), vec![3, 3, 3]);
}

/// EXP-007 — Executing an expansion command performs its verb
#[test]
fn executing_each_expansion_command_performs_its_verb() {
    let state = ExpandableState::new();
    let record = state.expanded_changed().record(1024);

    state.expand_command().execute();
    assert!(state.is_expanded());
    state.expand_command().execute(); // the predicate is false while expanded
    assert_eq!(expansion_values(&record), vec!["true"]);

    state.collapse_command().execute();
    assert!(!state.is_expanded());
    state.collapse_command().execute();
    assert_eq!(expansion_values(&record), vec!["true", "false"]);

    state.toggle_expansion_command().execute();
    assert!(state.is_expanded());
    state.toggle_expansion_command().execute();
    assert!(!state.is_expanded());
    assert_eq!(
        expansion_values(&record),
        vec!["true", "false", "true", "false"]
    );
}

/// EXP-008 — Disposing the helper makes its expansion commands inert
#[test]
fn disposing_the_helper_makes_expansion_commands_inert() {
    let state = ExpandableState::new();
    let commands = [
        state.expand_command(),
        state.collapse_command(),
        state.toggle_expansion_command(),
    ];
    let record = state.expanded_changed().record(1024);

    state.dispose();

    for command in &commands {
        assert!(!command.can_execute());
        command.execute();
    }
    assert!(!state.is_expanded());
    assert!(record.messages().is_empty());

    // A command first read after disposal is inert as well, also through a
    // clone of the state.
    let late = ExpandableState::new();
    late.dispose();
    let clone = late.clone();
    for command in [
        clone.expand_command(),
        clone.collapse_command(),
        clone.toggle_expansion_command(),
    ] {
        assert!(!command.can_execute());
        command.execute();
    }
    assert!(!late.is_expanded());
}

/// EXP-009 — a failing change subscriber does not stop the expansion command triggers
#[test]
fn exp_009_failing_change_subscriber_does_not_stop_the_triggers() {
    let state = ExpandableState::new();
    let _failing = state
        .expansion_changes()
        .subscribe(|_| panic!("consumer fails"));
    let (changes, _subscription) = record_expansion_changes(&state);
    let signals = state.expand_command().can_execute_changed().record(16);

    state.expand();
    state.collapse();

    assert_eq!(*changes.lock().unwrap(), vec![true, false]);
    assert_eq!(signals.messages().len(), 2);
}

/// EXP-010 — set_expanded sets the state from a bool; the current value publishes nothing and a call after dispose changes nothing
#[test]
fn exp_010_set_expanded_sets_from_a_bool() {
    let state = ExpandableState::new();
    let (changes, _subscription) = record_expansion_changes(&state);
    let hub = state.expanded_changed().record(16);
    let signals = state.expand_command().can_execute_changed().record(16);

    state.set_expanded(false);
    assert!(!state.is_expanded());
    assert!(changes.lock().unwrap().is_empty());
    assert!(hub.messages().is_empty());
    assert!(signals.messages().is_empty());

    state.set_expanded(true);
    state.set_expanded(true);
    assert!(state.is_expanded());
    assert_eq!(*changes.lock().unwrap(), vec![true]);
    assert_eq!(hub.messages().len(), 1);
    assert_eq!(signals.messages().len(), 1);

    state.set_expanded(false);
    state.set_expanded(false);
    assert!(!state.is_expanded());
    assert_eq!(*changes.lock().unwrap(), [true, false]);
    assert_eq!(hub.messages().len(), 2);
    assert_eq!(signals.messages().len(), 2);

    state.dispose();
    let signals_at_dispose = signals.messages().len();
    let hub_at_dispose = hub.messages().len();
    state.set_expanded(true);
    assert!(!state.is_expanded());
    assert_eq!(*changes.lock().unwrap(), [true, false]);
    assert_eq!(hub.messages().len(), hub_at_dispose);
    assert_eq!(signals.messages().len(), signals_at_dispose);
}

/// EXP-011 — a change that a subscriber makes is delivered after the first value
#[test]
fn exp_011_a_nested_change_is_delivered_after_the_first_one() {
    let state = ExpandableState::new();
    let first = Arc::new(Mutex::new(Vec::new()));
    let second = Arc::new(Mutex::new(Vec::new()));
    let inside = Arc::new(Mutex::new(Vec::new()));
    let _following = {
        let (state, first) = (state.clone(), Arc::clone(&first));
        let (second, inside) = (Arc::clone(&second), Arc::clone(&inside));
        state
            .clone()
            .expansion_changes()
            .subscribe(move |expanded| {
                first.lock().unwrap().push(expanded);
                if expanded {
                    state.collapse();
                    // The state changes at once; only the delivery waits.
                    let delivered = [&first, &second]
                        .iter()
                        .any(|seen: &&Arc<Mutex<Vec<bool>>>| seen.lock().unwrap().contains(&false));
                    inside
                        .lock()
                        .unwrap()
                        .push((state.is_expanded(), delivered));
                }
            })
    };
    let _recording = {
        let second = Arc::clone(&second);
        state
            .expansion_changes()
            .subscribe(move |expanded| second.lock().unwrap().push(expanded))
    };

    state.expand();

    assert_eq!(*first.lock().unwrap(), [true, false]);
    assert_eq!(*second.lock().unwrap(), [true, false]);
    assert_eq!(*inside.lock().unwrap(), [(false, false)]);
    assert!(!state.is_expanded());
}

/// A disposal inside a delivery completes the stream once. A `ValueStream`
/// delivers the values that it accepted before it completes.
#[test]
fn disposal_during_a_delivery_completes_once_after_the_waiting_change() {
    let state = ExpandableState::new();
    let trace = Arc::new(Mutex::new(Vec::<String>::new()));
    let _subscriptions = [0, 1].map(|index| {
        let (state, values) = (state.clone(), Arc::clone(&trace));
        let completions = Arc::clone(&trace);
        state.clone().expansion_changes().subscribe_with_completion(
            move |expanded| {
                values.lock().unwrap().push(format!("{index}:{expanded}"));
                state.collapse();
                state.dispose();
            },
            move || completions.lock().unwrap().push(format!("{index}:done")),
        )
    });

    state.expand();
    state.dispose();

    assert_eq!(
        *trace.lock().unwrap(),
        ["0:true", "1:true", "0:false", "1:false", "0:done", "1:done"]
    );
    assert!(!state.is_expanded());
}
