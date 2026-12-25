//! Registration on a view-model through `vm.reactive()` (R3, R5.6, R16.7,
//! R19.11): the prototype's `state` file and the registration and drain parts
//! of `rules`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::support::{
    deliveries, is_cycle_error, is_usage, is_write, owner_of, panic_of, registered, serial,
    sources, Log, Names,
};
use crate::reactive::{
    activate, activate_core, development_diagnostics_for, set_development_diagnostics,
    take_reports, Computed, Frame, VmClass,
};
use crate::{
    AggregateVm1, AggregateVm2, AggregateVm3, AggregateVm4, AggregateVm5, AggregateVm6,
    AsyncResourceVm, ComponentVm, CompositeVm, ForwardingComponentVm, ForwardingCompositeVm,
    GroupVm, HierarchicalVm, KeyedCompositeVm, KeyedRetention, Message, MessageHub,
    ModeledCompositeVm, NullDispatcher, ReadonlyComponentVm, VmxError, VmxResult,
};

fn on_hub(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

#[test]
fn the_handle_and_the_registered_nodes_keep_no_view_model_alive() {
    // §4.6: closures capture node handles, never the view-model.
    let _serial = serial();
    let vm = ComponentVm::new("weak");
    let core = vm.node_core().downgrade();
    let reactive = vm.reactive();
    let count = reactive.observable("count", 1).unwrap();
    let doubled = reactive
        .computed("doubled", with!(count => move || count.get() * 2))
        .unwrap();
    activate(&vm);

    drop(vm);
    assert!(core.upgrade().is_none());
    // R5.6: the handles still read the last values.
    assert_eq!(doubled.get(), 2);
    // R3.4: a registration on a view-model that is gone registers nothing.
    let late = reactive.observable("late", 5).unwrap();
    late.set(6).unwrap();
    assert_eq!(late.get(), 5);
}

#[test]
fn a_registration_announces_nothing_and_a_write_is_one_hub_message_then_one_local_name() {
    // R3.1, R6.1, R8.3 (prototype: state)
    let _serial = serial();
    let vm = ComponentVm::new("pair");
    let recorder = vm.hub().record(64);
    let deliveries = deliveries(&vm.hub(), &vm.property_changed(), "pair");
    let reactive = vm.reactive();
    let item_count = reactive.observable("item_count", 1).unwrap();
    let label = reactive
        .computed(
            "label",
            with!(item_count => move || format!("x{}", item_count.get())),
        )
        .unwrap();
    assert!(recorder.messages().is_empty());
    assert!(deliveries.log.take().is_empty());
    assert_eq!(item_count.get(), 1);
    assert_eq!(label.get(), "x1");

    item_count.set(2).unwrap();
    let sent: Vec<(usize, String)> = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(message) => {
                Some((message.sender_id, message.property_name.to_string()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        [(vm.id(), "item_count".into()), (vm.id(), "label".into())]
    );
    assert_eq!(
        deliveries.log.take(),
        [
            "hub:pair.item_count",
            "local:pair.item_count",
            "hub:pair.label",
            "local:pair.label"
        ]
    );

    // An equal value is no write.
    recorder.clear();
    item_count.set(2).unwrap();
    assert!(recorder.messages().is_empty());
    assert!(deliveries.log.take().is_empty());
}

/// Each library name of `V` is refused for state and for a computed, and the
/// refused calls register nothing. The handle labels with `class`, the class
/// of the view-model that owns the core.
fn refuses_the_library_names<V: VmClass>(vm: &V, class: &str) {
    let reactive = vm.handle();
    assert_eq!(reactive.class, class);
    for name in V::LIBRARY_NAMES {
        assert!(is_usage(&reactive.observable(name, 0)), "{class}: {name}");
        assert!(is_usage(&reactive.computed(name, || 0)), "{class}: {name}");
    }
    assert!(registered(&reactive).is_empty(), "{class}");
    reactive.observable("label", 0).unwrap();
}

#[test]
fn each_library_member_name_of_each_view_model_type_is_refused() {
    // R3.3; R3.8: a decorator labels with the class of the view-model it wraps.
    let _serial = serial();
    let child = || ComponentVm::new("child");
    refuses_the_library_names(&ComponentVm::new("vm"), "ComponentVm");
    refuses_the_library_names(
        &ReadonlyComponentVm::new("vm", 0, MessageHub::new(), NullDispatcher::new()),
        "ReadonlyComponentVm",
    );
    refuses_the_library_names(&CompositeVm::<ComponentVm>::new("vm"), "CompositeVm");
    refuses_the_library_names(
        &ModeledCompositeVm::new(
            "vm",
            MessageHub::new(),
            NullDispatcher::new(),
            Vec::<i32>::new,
            |_| ComponentVm::new("child"),
        ),
        "ModeledCompositeVm",
    );
    refuses_the_library_names(
        &KeyedCompositeVm::<u8, ComponentVm>::new(
            "vm",
            MessageHub::new(),
            NullDispatcher::new(),
            KeyedRetention::RetainAll,
        ),
        "KeyedCompositeVm",
    );
    refuses_the_library_names(&GroupVm::<ComponentVm>::new("vm"), "GroupVm");
    refuses_the_library_names(&AsyncResourceVm::new("vm", |_| Ok(0)), "AsyncResourceVm");
    refuses_the_library_names(
        &ForwardingComponentVm::new(ComponentVm::new("vm")),
        "ComponentVm",
    );
    refuses_the_library_names(
        &ForwardingCompositeVm::new(CompositeVm::<ComponentVm>::new("vm")),
        "CompositeVm",
    );
    refuses_the_library_names(&HierarchicalVm::new("vm", 0), "HierarchicalVm");
    refuses_the_library_names(&AggregateVm1::new("vm", child()), "AggregateVm1");
    refuses_the_library_names(&AggregateVm2::new("vm", child(), child()), "AggregateVm2");
    refuses_the_library_names(
        &AggregateVm3::new("vm", child(), child(), child()),
        "AggregateVm3",
    );
    refuses_the_library_names(
        &AggregateVm4::new("vm", child(), child(), child(), child()),
        "AggregateVm4",
    );
    refuses_the_library_names(
        &AggregateVm5::new("vm", child(), child(), child(), child(), child()),
        "AggregateVm5",
    );
    refuses_the_library_names(
        &AggregateVm6::new("vm", child(), child(), child(), child(), child(), child()),
        "AggregateVm6",
    );
}

#[test]
fn a_registered_name_is_refused_and_registers_nothing() {
    // R3.3 (prototype: state)
    let _serial = serial();
    let vm = ComponentVm::new("dup");
    let reactive = vm.reactive();
    reactive.observable("a", 1).unwrap();
    reactive.computed("b", || 0).unwrap();

    assert_eq!(
        reactive.observable("a", 2).err(),
        Some(VmxError::InvalidArgument(
            "ComponentVm(dup): 'a' is already registered".into()
        ))
    );
    assert!(is_usage(&reactive.observable_with("b", 0, |x, y| x == y)));
    assert!(is_usage(&reactive.computed("a", || 0)));
    assert!(is_usage(&reactive.computed_with("b", || 0, |x, y| x == y)));
    assert_eq!(registered(&reactive), ["a", "b"]);
}

#[test]
fn invalidate_refuses_a_name_that_is_not_a_registered_computed_of_this_view_model() {
    // R3.3 (prototype: state)
    let _serial = serial();
    let vm = ComponentVm::new("pair");
    let other = ComponentVm::new("other");
    let reactive = vm.reactive();
    let evaluations = Log::new();
    reactive.observable("a", 1).unwrap();
    reactive
        .computed(
            "label",
            with!(evaluations => move || evaluations.push("label")),
        )
        .unwrap();
    other.reactive().computed("theirs", || 0).unwrap();
    activate(&vm);
    evaluations.take();

    let refused: [&[&str]; 4] = [&["a"], &["nope"], &["label", "nope"], &["theirs"]];
    for names in refused {
        assert!(is_usage(&reactive.invalidate(names)), "{names:?}");
    }
    assert!(is_usage(
        &ComponentVm::new("empty").reactive().invalidate(&["x"])
    ));
    // A refused call invalidates nothing.
    assert_eq!(evaluations.len(), 0);
    reactive.invalidate(&["label"]).unwrap();
    assert_eq!(evaluations.take(), ["label"]);
}

#[test]
fn inside_an_evaluation_frame_the_fallible_calls_return_the_write_error_and_register_nothing() {
    // R16.7 (Rust case), R4.4
    let _serial = serial();
    let vm = ComponentVm::new("frame");
    let reactive = vm.reactive();
    reactive.computed("target", || 0).unwrap();
    let refused = Log::<bool>::default();
    let calls = reactive
        .computed(
            "calls",
            with!(reactive, refused => move || {
                refused.push(is_write(&reactive.observable("s1", 0)));
                refused.push(is_write(&reactive.observable_with("s2", 0, |a, b| a == b)));
                refused.push(is_write(&reactive.computed("c1", || 0)));
                refused.push(is_write(&reactive.computed_with("c2", || 0, |a, b| a == b)));
                refused.push(is_write(&reactive.invalidate(&["target"])));
                refused.push(is_write(&reactive.change(|| ())));
                1
            }),
        )
        .unwrap();

    activate(&vm);
    assert_eq!(refused.take(), [true; 6]);
    // The frame failed whatever the closure returned.
    assert!(is_write(&calls.try_get()));
    assert_eq!(registered(&reactive), ["calls", "target"]);
}

#[test]
fn a_write_inside_a_baseline_leaves_the_computed_in_error_state() {
    // R4.4, R16.7 (prototype: rules)
    let _serial = serial();
    let vm = ComponentVm::new("bad");
    let reactive = vm.reactive();
    let n = reactive.observable("n", 0).unwrap();
    let sneaky = reactive
        .computed(
            "sneaky",
            with!(n => move || {
                let _ = n.set(1);
                n.get()
            }),
        )
        .unwrap();

    activate(&vm);
    assert_eq!(n.get(), 0);
    assert!(is_write(&sneaky.try_get()));
    assert!(panic_of(|| {
        sneaky.get();
    })
    .contains("A write inside an evaluation frame"));
}

#[test]
fn a_computed_that_makes_a_signal_or_a_memo_ends_in_error_state() {
    // R16.7 (Rust case): the released node is returned and the frame fails
    // (prototype: state).
    let _serial = serial();
    let vm = ComponentVm::new("inner");
    let reactive = vm.reactive();
    let ignored = Log::<i32>::default();
    let bad = reactive
        .computed(
            "bad",
            with!(reactive, ignored => move || {
                let signal = reactive.signal(1);
                let _ = signal.set(2);
                ignored.push(signal.get());
                signal.get()
            }),
        )
        .unwrap();
    let bad_memo = reactive
        .computed(
            "bad_memo",
            with!(reactive => move || reactive.memo(|_| 2).get()),
        )
        .unwrap();

    activate(&vm);
    assert_eq!(ignored.take(), [1]);
    assert!(panic_of(|| {
        bad.get();
    })
    .contains("signal() inside an evaluation frame"));
    assert!(is_write(&bad.try_get()));
    assert!(is_write(&bad_memo.try_get()));
}

#[test]
fn a_custom_equality_decides_whether_a_write_changes_the_state() {
    // R3.1, R6.10 (prototype: state)
    #[derive(Clone, Debug, PartialEq)]
    struct Item {
        id: u32,
        text: &'static str,
    }

    let _serial = serial();
    let vm = ComponentVm::new("holder");
    let item = vm
        .reactive()
        .observable_with("item", Item { id: 1, text: "a" }, |x, y| x.id == y.id)
        .unwrap();
    let names = Names::of(&vm.hub());

    item.set(Item {
        id: 1,
        text: "changed",
    })
    .unwrap();
    assert!(names.take().is_empty());
    assert_eq!(item.get().text, "a");
    item.set(Item { id: 2, text: "b" }).unwrap();
    assert_eq!(names.take(), ["holder.item"]);
}

#[test]
fn change_commits_its_writes_as_one_settle_and_two_writes_are_two() {
    // R7.1, R6.1, R8.1 (prototype: state)
    let _serial = serial();
    let vm = ComponentVm::new("pair");
    let reactive = vm.reactive();
    let a = reactive.observable("a", 1).unwrap();
    let b = reactive.observable("b", "x".to_string()).unwrap();
    let evaluations = Log::new();
    let label = reactive
        .computed(
            "label",
            with!(a, b, evaluations => move || {
                evaluations.push("label");
                format!("{}{}", b.get(), a.get())
            }),
        )
        .unwrap();
    activate(&vm);
    evaluations.take();
    let names = Names::of(&vm.hub());

    reactive
        .change(|| {
            b.set("z".into()).unwrap();
            a.set(9).unwrap();
        })
        .unwrap();
    assert_eq!(evaluations.take(), ["label"]);
    // Index order: `a` was registered first (R3.5, R8.1).
    assert_eq!(names.take(), ["pair.a", "pair.b", "pair.label"]);
    assert_eq!(label.get(), "z9");

    a.set(2).unwrap();
    b.set("q".into()).unwrap();
    assert_eq!(evaluations.take(), ["label", "label"]);
    assert_eq!(
        names.take(),
        ["pair.a", "pair.label", "pair.b", "pair.label"]
    );
}

#[test]
fn writes_after_disposed_are_ignored_also_from_the_dispose_hook() {
    // R6.2, R9.5 (prototype: state)
    let _serial = serial();
    let vm = ComponentVm::new("disposing");
    let v = vm.reactive().observable("v", 0).unwrap();
    vm.on_dispose(with!(v => move || {
        v.set(99).unwrap();
        Ok(())
    }));
    activate(&vm);
    vm.construct().unwrap();
    let names = Names::of(&vm.hub());

    vm.dispose().unwrap();
    v.set(5).unwrap();
    assert_eq!(v.get(), 0);
    assert!(names.take().is_empty());
}

#[test]
fn before_activation_a_computed_is_a_plain_call_that_memoizes_and_announces_nothing() {
    // R3.10, R4.5 (prototype: state)
    let _serial = serial();
    let vm = ComponentVm::new("pair");
    let reactive = vm.reactive();
    let a = reactive.observable("a", 1).unwrap();
    let calls = Log::new();
    let label = reactive
        .computed(
            "label",
            with!(a, calls => move || {
                calls.push("label");
                format!("x{}", a.get())
            }),
        )
        .unwrap();
    // R4.5: no baseline at the registration.
    assert_eq!(calls.len(), 0);
    let names = Names::of(&vm.hub());

    assert_eq!(label.get(), "x1");
    assert_eq!(label.peek(), "x1");
    assert_eq!(label.try_get(), Ok("x1".to_string()));
    assert_eq!(calls.take().len(), 3);
    a.set(3).unwrap();
    assert_eq!(names.take(), ["pair.a"]);
    assert_eq!(calls.len(), 0);
}

#[test]
fn the_reads_of_a_plain_computed_belong_to_the_frame_of_its_reader() {
    // R3.10, R5.3 (prototype: state)
    let _serial = serial();
    let hub = MessageHub::new();
    let inner = on_hub("inner", &hub);
    let outer = on_hub("outer", &hub);
    let a = inner.reactive().observable("a", 1).unwrap();
    let label = inner
        .reactive()
        .computed("label", with!(a => move || format!("x{}", a.get())))
        .unwrap();
    let shout = outer
        .reactive()
        .computed("shout", with!(label => move || label.get().to_uppercase()))
        .unwrap();
    activate(&outer);
    let names = Names::of(&hub);

    a.set(4).unwrap();
    assert_eq!(names.take(), ["inner.a", "outer.shout"]);
    assert_eq!(shout.get(), "X4");
}

#[test]
fn invalidate_of_a_plain_computed_evaluates_again_an_activated_computed_that_read_it() {
    // R3.10, R6.1
    let _serial = serial();
    let hub = MessageHub::new();
    let v = on_hub("v", &hub);
    let w = on_hub("w", &hub);
    let external = Arc::new(AtomicUsize::new(1));
    let label = v
        .reactive()
        .computed(
            "label",
            with!(external => move || external.load(Ordering::SeqCst)),
        )
        .unwrap();
    let shown = w
        .reactive()
        .computed("shown", with!(label => move || label.get() * 10))
        .unwrap();
    activate(&w);
    let names = Names::of(&hub);

    external.store(2, Ordering::SeqCst);
    v.reactive().invalidate(&["label"]).unwrap();
    assert_eq!(names.take(), ["w.shown"]);
    assert_eq!(shown.get(), 20);
}

#[test]
fn a_computed_read_during_its_own_evaluation_is_a_cycle_before_and_after_activation() {
    // R3.10, R16.8 (prototype: attack-r2-cycles CC1)
    let _serial = serial();
    let vm = ComponentVm::new("loop");
    let reactive = vm.reactive();
    let pong_slot: Arc<OnceLock<Computed<i32>>> = Arc::new(OnceLock::new());
    let ping = reactive
        .computed(
            "ping",
            with!(pong_slot => move || pong_slot.get().expect("filled").get() + 1),
        )
        .unwrap();
    let pong = reactive
        .computed("pong", with!(ping => move || ping.get() + 1))
        .unwrap();
    assert!(pong_slot.set(pong.clone()).is_ok());
    let selfish_slot: Arc<OnceLock<Computed<i32>>> = Arc::new(OnceLock::new());
    let selfish = reactive
        .computed(
            "selfish",
            with!(selfish_slot => move || selfish_slot.get().expect("filled").get() + 1),
        )
        .unwrap();
    assert!(selfish_slot.set(selfish.clone()).is_ok());

    assert!(is_cycle_error(&ping.try_get()));
    assert!(is_cycle_error(&selfish.try_get()));
    assert!(panic_of(|| {
        selfish.get();
    })
    .contains("ComponentVm(loop).selfish was read during its own evaluation"));
    activate(&vm);
    assert!(is_cycle_error(&ping.try_get()));
    assert!(is_cycle_error(&pong.try_get()));
    assert!(is_cycle_error(&selfish.try_get()));
}

#[test]
fn a_signal_read_is_tracked_its_peek_is_not_and_it_is_never_announced() {
    // R3.11
    let _serial = serial();
    let vm = ComponentVm::new("s");
    let reactive = vm.reactive();
    let signal = reactive.signal(1);
    let doubled = reactive
        .computed("doubled", with!(signal => move || signal.get() * 2))
        .unwrap();
    let peeked = reactive
        .computed("peeked", with!(signal => move || signal.peek() * 3))
        .unwrap();
    activate(&vm);
    let names = Names::of(&vm.hub());

    signal.set(2).unwrap();
    assert_eq!(names.take(), ["s.doubled"]);
    assert_eq!((doubled.get(), peeked.get()), (4, 3));
}

#[test]
fn a_memo_is_lazy_memoized_gets_its_previous_value_and_invalidate_makes_it_dirty() {
    // R3.11 (prototype: activation)
    let _serial = serial();
    let source = ComponentVm::new("source");
    let n = source.reactive().observable("n", 1).unwrap();
    let vm = ComponentVm::new("memo");
    let calls = Log::new();
    let history = vm
        .reactive()
        .memo(with!(n, calls => move |previous: Option<&Vec<i32>>| {
            calls.push("history");
            let mut history = previous.cloned().unwrap_or_default();
            history.push(n.get());
            history
        }));
    assert_eq!(calls.len(), 0);

    assert_eq!(history.get(), [1]);
    assert_eq!(history.get(), [1]);
    assert_eq!(calls.take().len(), 1);
    n.set(2).unwrap();
    assert_eq!(calls.len(), 0);
    assert_eq!(history.peek(), [1, 2]);
    assert_eq!(calls.take().len(), 1);

    history.invalidate().unwrap();
    assert_eq!(calls.len(), 0);
    assert_eq!(history.try_get(), Ok(vec![1, 2, 2]));
    assert_eq!(calls.take().len(), 1);
}

#[test]
fn a_memo_peek_records_no_dependency() {
    // R3.11, R5.5
    let _serial = serial();
    let vm = ComponentVm::new("vm");
    let reactive = vm.reactive();
    let n = reactive.observable("n", 1).unwrap();
    let memo = reactive.memo(with!(n => move |_: Option<&i32>| n.get()));
    let tracked = reactive
        .computed("tracked", with!(memo => move || memo.get()))
        .unwrap();
    let untracked = reactive
        .computed("untracked", with!(memo => move || memo.peek()))
        .unwrap();
    activate(&vm);
    let names = Names::of(&vm.hub());

    n.set(2).unwrap();
    assert_eq!(names.take(), ["vm.n", "vm.tracked"]);
    assert_eq!((tracked.get(), untracked.get()), (2, 1));
}

#[test]
fn invalidate_on_an_activated_view_model_announces_only_a_changed_value() {
    // R6.1, R6.4
    let _serial = serial();
    let vm = ComponentVm::new("vm");
    let external = Arc::new(AtomicUsize::new(1));
    let evaluations = Log::new();
    let reactive = vm.reactive();
    let label = reactive
        .computed(
            "label",
            with!(external, evaluations => move || {
                evaluations.push("label");
                external.load(Ordering::SeqCst)
            }),
        )
        .unwrap();
    activate(&vm);
    evaluations.take();
    let names = Names::of(&vm.hub());

    reactive.invalidate(&["label"]).unwrap();
    assert_eq!(evaluations.take(), ["label"]);
    assert!(names.take().is_empty());
    external.store(2, Ordering::SeqCst);
    reactive.invalidate(&["label"]).unwrap();
    assert_eq!(names.take(), ["vm.label"]);
    assert_eq!(label.get(), 2);
}

#[test]
fn after_the_disposal_started_a_registration_registers_nothing_and_returns_released_nodes() {
    // R3.4, R13.3 step 1, R4.3 (prototype: rules)
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let reactive = owner.reactive();
    let owner_core = owner.node_core().downgrade();
    let member = ComponentVm::new("member");
    let seen = Log::new();
    let probe = with!(reactive, seen => move || {
        let state = reactive.observable("late", 1).unwrap();
        state.set(2).unwrap();
        let signal = reactive.signal(1);
        signal.set(2).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let memo = reactive.memo(with!(calls => move |_: Option<&i32>| {
            calls.fetch_add(1, Ordering::SeqCst);
            7
        }));
        let doubled = reactive.computed("doubled", || 4).unwrap();
        // R4.3: no activation once the disposal started.
        activate_core(&reactive.core.upgrade().expect("the owner is alive"));
        seen.push(format!(
            "state {} signal {} memo {}{} calls {} computed {} activated {}",
            state.get(),
            signal.get(),
            memo.get(),
            memo.get(),
            calls.load(Ordering::SeqCst),
            doubled.get(),
            reactive.is_activated(),
        ));
    });
    // The member is disposed while the owner's disposal runs, before the
    // owner publishes Disposed.
    member.on_dispose(with!(owner_core, seen, probe => move || {
        let status = owner_core.upgrade().map(|core| core.status());
        seen.push(format!("owner {status:?}"));
        probe();
        Ok(())
    }));
    owner.own_member(&member).unwrap();
    let names = Names::of(&owner.hub());

    owner.dispose().unwrap();
    probe();
    let released = "state 1 signal 1 memo 77 calls 2 computed 4 activated false";
    assert_eq!(seen.take(), ["owner Some(Destructed)", released, released]);
    assert!(registered(&reactive).is_empty());
    assert!(names.take().is_empty());
    activate(&owner);
    assert!(!reactive.is_activated());
}

/// Runs `start` with a hub observer that, at the first message that `start`
/// sends inside its membership transaction and that `first` accepts,
/// disposes `vm` (the transaction defers the rest of the disposal), then
/// registers state and activates `vm`. Returns what the observer saw.
fn inside_a_deferred_dispose<V: VmClass + Clone + Send + Sync + 'static>(
    vm: &V,
    hub: &MessageHub,
    first: fn(&Message) -> bool,
    dispose: fn(&V) -> VmxResult<()>,
    start: impl FnOnce(),
) -> Vec<String> {
    let seen = Log::new();
    let done = Arc::new(AtomicBool::new(false));
    let target = vm.clone();
    let observer = hub.subscribe(with!(seen, done => move |message| {
        if !first(message) || done.swap(true, Ordering::SeqCst) {
            return;
        }
        let disposed = dispose(&target);
        let reactive = target.handle();
        let late = reactive.observable("late", 1).unwrap();
        late.set(2).unwrap();
        activate(&target);
        seen.push(format!(
            "{disposed:?} late {} activated {}",
            late.get(),
            reactive.is_activated()
        ));
    }));
    start();
    drop(observer);
    assert!(registered(&vm.handle()).is_empty());
    seen.take()
}

#[test]
fn a_dispose_that_a_membership_transaction_defers_starts_the_disposal_at_the_call() {
    // R13.3 step 1, R3.4, R4.3
    let _serial = serial();
    let changed = |message: &Message| matches!(message, Message::CollectionChanged(_));
    let hub = MessageHub::new();
    let composite =
        CompositeVm::<ComponentVm>::with_services("c", hub.clone(), NullDispatcher::new());
    let seen = inside_a_deferred_dispose(&composite, &hub, changed, CompositeVm::dispose, || {
        let _ = composite.add(ComponentVm::new("child"));
    });
    assert_eq!(seen, ["Ok(()) late 1 activated false"]);

    let hub = MessageHub::new();
    let group = GroupVm::<ComponentVm>::with_services("g", hub.clone(), NullDispatcher::new());
    let seen = inside_a_deferred_dispose(&group, &hub, changed, GroupVm::dispose, || {
        let _ = group.add(ComponentVm::new("child"));
    });
    assert_eq!(seen, ["Ok(()) late 1 activated false"]);

    // An aggregate's construct is activated before its population publishes.
    let hub = MessageHub::new();
    let aggregate = AggregateVm1::with_services(
        "a",
        hub.clone(),
        NullDispatcher::new(),
        ComponentVm::new("child"),
    );
    let published = |message: &Message| matches!(message, Message::PropertyChanged(_));
    let seen =
        inside_a_deferred_dispose(&aggregate, &hub, published, AggregateVm1::dispose, || {
            let _ = aggregate.construct();
        });
    assert_eq!(seen, ["Ok(()) late 1 activated true"]);
}

#[test]
fn state_registered_on_an_activated_view_model_stays_registered_when_its_drain_overflows() {
    // R3.13, R9.6, R16.10: the overflow goes to the stream-fed route.
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let vm = ComponentVm::new("runaway");
    let reactive = vm.reactive();
    let n = reactive.signal(0_usize);
    let evaluations = Arc::new(AtomicUsize::new(0));
    // A fresh value at each evaluation, so each one is a change.
    let c = reactive
        .computed(
            "c",
            with!(n, evaluations => move || n.get() + evaluations.fetch_add(1, Ordering::SeqCst)),
        )
        .unwrap();
    activate(&vm);
    let armed = Arc::new(AtomicBool::new(false));
    let effect = Frame::reaction(
        &owner_of(&reactive),
        "effect",
        with!(c, n, armed => move || {
            c.get();
            if armed.load(Ordering::SeqCst) {
                let _ = n.set(n.peek() + 1);
            }
        }),
    );
    effect.start().unwrap();
    take_reports();

    armed.store(true, Ordering::SeqCst);
    let late = reactive.observable("late", 1).unwrap();
    assert_eq!(late.get(), 1);
    assert!(take_reports()
        .iter()
        .any(|report| report.starts_with("Reactive drain processed one entry")));
    assert_eq!(registered(&reactive), ["c", "late"]);
}

#[test]
fn the_labels_name_the_class_and_the_name_of_the_view_model_whatever_handle_registers() {
    // R3.8, R3.4, R16.8: a decorator registers first; a released node keeps
    // the view-model's name.
    let _serial = serial();
    let wrapped = ComponentVm::new("w");
    let decorator = ForwardingComponentVm::new(wrapped.clone());
    let slot: Arc<OnceLock<Computed<i32>>> = Arc::new(OnceLock::new());
    let selfish = decorator
        .reactive()
        .computed(
            "selfish",
            with!(slot => move || slot.get().expect("filled").get() + 1),
        )
        .unwrap();
    assert!(slot.set(selfish.clone()).is_ok());

    assert!(panic_of(|| {
        selfish.get();
    })
    .contains("ComponentVm(w).selfish was read during its own evaluation"));
    let duplicate = Some(VmxError::InvalidArgument(
        "ComponentVm(w): 'selfish' is already registered".into(),
    ));
    assert_eq!(wrapped.reactive().observable("selfish", 0).err(), duplicate);
    assert_eq!(
        decorator.reactive().observable("selfish", 0).err(),
        duplicate
    );

    wrapped.dispose().unwrap();
    let released_slot: Arc<OnceLock<Computed<i32>>> = Arc::new(OnceLock::new());
    let released = wrapped
        .reactive()
        .computed(
            "released",
            with!(released_slot => move || released_slot.get().expect("filled").get() + 1),
        )
        .unwrap();
    assert!(released_slot.set(released.clone()).is_ok());
    assert!(panic_of(|| {
        released.get();
    })
    .contains("ComponentVm(w).released was read during its own evaluation"));
}

#[test]
fn a_read_after_disposed_returns_the_last_value_and_records_nothing() {
    // R5.6
    let _serial = serial();
    let hub = MessageHub::new();
    let v = on_hub("v", &hub);
    let w = on_hub("w", &hub);
    let s = v.reactive().observable("s", 1).unwrap();
    let external = Arc::new(AtomicUsize::new(0));
    let c = v
        .reactive()
        .computed(
            "c",
            with!(s, external => move || s.get() * 2 + external.load(Ordering::SeqCst)),
        )
        .unwrap();
    let shown = w
        .reactive()
        .computed("shown", with!(c => move || c.get() + 1))
        .unwrap();
    activate(&v);
    activate(&w);
    assert_eq!(sources(&shown.0), ["shown:invalidate", "c"]);

    v.dispose().unwrap();
    // A fresh evaluation would read 12.
    external.store(10, Ordering::SeqCst);
    assert_eq!((s.get(), c.get(), c.peek()), (1, 2, 2));
    w.reactive().invalidate(&["shown"]).unwrap();
    assert_eq!(shown.get(), 3);
    assert_eq!(sources(&shown.0), ["shown:invalidate"]);

    // A computed of a disposed view-model that was never evaluated is a
    // plain call on every read.
    let u = ComponentVm::new("u");
    let calls = Log::new();
    let never = u
        .reactive()
        .computed(
            "never",
            with!(calls => move || {
                calls.push("never");
                5
            }),
        )
        .unwrap();
    u.dispose().unwrap();
    assert_eq!((never.get(), never.get()), (5, 5));
    assert_eq!(calls.len(), 2);
}

#[test]
fn a_destructed_view_model_keeps_announcing_its_computeds_until_disposed() {
    // R4.6
    let _serial = serial();
    let vm = ComponentVm::new("vm");
    let s = vm.reactive().observable("s", 1).unwrap();
    vm.reactive()
        .computed("c", with!(s => move || s.get() * 2))
        .unwrap();
    vm.construct().unwrap();
    vm.destruct().unwrap();
    let names = Names::of(&vm.hub());

    s.set(2).unwrap();
    assert_eq!(names.take(), ["vm.s", "vm.c"]);
    vm.dispose().unwrap();
    s.set(3).unwrap();
    assert!(names.take().is_empty());
}

#[test]
fn state_registered_on_an_activated_view_model_is_one_write_of_its_computeds() {
    // R3.13
    let _serial = serial();
    let vm = ComponentVm::new("vm");
    let external = Arc::new(AtomicUsize::new(1));
    let evaluations = Log::new();
    let reactive = vm.reactive();
    reactive
        .computed(
            "c",
            with!(external, evaluations => move || {
                evaluations.push("c");
                external.load(Ordering::SeqCst)
            }),
        )
        .unwrap();
    reactive.computed("d", || 0).unwrap();
    activate(&vm);
    evaluations.take();
    let names = Names::of(&vm.hub());

    external.store(5, Ordering::SeqCst);
    reactive.observable("late", 0).unwrap();
    assert_eq!(evaluations.take(), ["c"]);
    assert_eq!(names.take(), ["vm.c"]);
}

#[test]
fn several_registrations_on_one_view_model_share_one_graph() {
    // R3.7 (prototype: rules)
    let _serial = serial();
    let vm = ComponentVm::new("sub");
    let reactive = vm.reactive();
    // A "base" part, then a "subclass" part that reads it.
    let a = reactive.observable("a", 1).unwrap();
    let double_a = reactive
        .computed("double_a", with!(a => move || a.get() * 2))
        .unwrap();
    let b = reactive.observable("b", 1).unwrap();
    let sum = reactive
        .computed(
            "sum",
            with!(double_a, b => move || double_a.get() + b.get()),
        )
        .unwrap();
    activate(&vm);
    let names = Names::of(&vm.hub());

    a.set(2).unwrap();
    b.set(3).unwrap();
    assert_eq!(
        names.take(),
        ["sub.a", "sub.double_a", "sub.sum", "sub.b", "sub.sum"]
    );
    assert_eq!(sum.get(), 7);
}

#[test]
fn a_node_owner_follows_the_development_switch_of_the_hub_and_the_override_wins() {
    // R19.11 (the owner decision of 2026-12-13: follow the hub), R19.13
    let _serial = serial();
    set_development_diagnostics(None);
    let owner = |enabled: bool| {
        let vm = on_hub("vm", &MessageHub::with_development_diagnostics(enabled));
        let reactive = vm.reactive();
        reactive.observable("s", 0).unwrap();
        owner_of(&reactive)
    };
    let off = owner(false);
    let on = owner(true);
    assert!(!development_diagnostics_for(Some(&*off)));
    assert!(development_diagnostics_for(Some(&*on)));

    set_development_diagnostics(Some(true));
    assert!(development_diagnostics_for(Some(&*off)));
    set_development_diagnostics(None);
    assert!(!development_diagnostics_for(Some(&*off)));
}

#[test]
fn a_failing_hub_observer_and_a_failing_local_observer_do_not_stop_the_drain() {
    // R16.10 (prototype: rules)
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = on_hub("pair", &hub);
    let reactive = vm.reactive();
    let a = reactive.observable("a", 0).unwrap();
    reactive
        .computed("b", with!(a => move || a.get() + 1))
        .unwrap();
    let _hub_failing = hub.subscribe(|_| panic!("hub observer failed"));
    let _local_failing = vm
        .property_changed()
        .subscribe(|_| panic!("local observer failed"));
    let deliveries = deliveries(&hub, &vm.property_changed(), "pair");

    a.set(1).unwrap();
    assert_eq!(
        deliveries.log.take(),
        ["hub:pair.a", "local:pair.a", "hub:pair.b", "local:pair.b"]
    );
}

#[test]
fn the_panic_of_a_change_body_takes_precedence_over_a_drain_overflow() {
    // R7.3, R9.6 (prototype: rules, with a graph-level effect)
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let vm = ComponentVm::new("runaway");
    let reactive = vm.reactive();
    let n = reactive.signal(0_u64);
    let effect = Frame::reaction(
        &owner_of(&reactive),
        "effect",
        with!(n => move || {
            if n.get() > 0 {
                let _ = n.set(n.get() + 1);
            }
        }),
    );
    effect.start().unwrap();

    let text = panic_of(|| {
        let _ = reactive.change(|| {
            n.set(1).unwrap();
            panic!("body");
        });
    });
    assert_eq!(text, "body");
    assert!(matches!(
        n.set(1_000_000),
        Err(VmxError::Other(text)) if text.starts_with("Reactive drain processed one entry")
    ));
}
