use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use vmx::{
    observe_property, observe_property_with, AggregateVm1, AggregateVm2, AggregateVm3,
    AggregateVm4, AggregateVm5, AggregateVm6, AsyncResourceVm, ComponentVm, CompositeVm,
    ConstructionStatus, FilteredCompositeVm, FormVm, ForwardingComponentVm, ForwardingCompositeVm,
    GroupVm, HierarchicalVm, Message, MessageHub, ModeledCompositeVm, NullDispatcher,
    NullMessageHub, ReadonlyComponentVm, TreeNode, ViewModelType, VmNode,
};

/// CVM-001 — Construct emits ConstructionStatusChangedMessage(Constructed)
#[test]
fn component_construct_emits_status_messages() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm = ComponentVm::with_model("vm", 1, hub.clone(), NullDispatcher::new());

    vm.construct().unwrap();

    let statuses = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change) => Some(change.status),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        vec![
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed,
        ]
    );
    assert!(vm.is_constructed());
}

/// CVM-002 — Modeled component fires PropertyChanged("Model") on set
#[test]
fn modeled_component_fires_model_property_changed() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm = ComponentVm::with_model("vm", 1, hub.clone(), NullDispatcher::new());

    vm.set_model(2);

    assert!(recorder.messages().iter().any(
        |message| matches!(message, Message::PropertyChanged(change) if change.property_name == "model")
    ));
}

/// CVM-003 — ReadonlyComponentVM has no Model setter
#[test]
fn readonly_component_exposes_model_without_setter_surface() {
    let vm = ReadonlyComponentVm::new("readonly", 7, MessageHub::new(), NullDispatcher::new());
    let parent = vmx::CompositeVm::new("parent");

    fn require_component_traits<T: VmNode + TreeNode>(_: &T) {}

    require_component_traits(&vm);
    assert_eq!(vm.name(), "readonly");
    assert_eq!(vm.hint(), "");
    assert_eq!(vm.model(), 7);
    assert_eq!(vm.status(), ConstructionStatus::Destructed);

    parent.add(vm.clone()).unwrap();
    vm.construct().unwrap();
    assert!(vm.is_constructed());
    let select = vm.select_command();
    assert!(select.can_execute());
    select.execute();
    assert!(vm.is_current());
    assert_eq!(parent.current(), Some(vm.clone()));
    assert!(!select.can_execute());
}

#[test]
fn component_variants_expose_their_view_model_type() {
    let component = ComponentVm::new("component");
    let readonly =
        ReadonlyComponentVm::new("readonly", 1, MessageHub::new(), NullDispatcher::new());
    let tagged = ComponentVm::builder()
        .name("tagged")
        .model(())
        .view_model_type(ViewModelType::Aggregate)
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let forwarding = ForwardingComponentVm::new(tagged.clone());
    let nested_forwarding = ForwardingComponentVm::wrap(forwarding.clone());
    let twice_nested_forwarding = ForwardingComponentVm::wrap(nested_forwarding.clone());

    assert_eq!(component.view_model_type(), ViewModelType::Component);
    assert_eq!(readonly.view_model_type(), ViewModelType::ReadOnlyComponent);
    assert_eq!(tagged.view_model_type(), ViewModelType::Aggregate);
    assert_eq!(
        forwarding.view_model_type(),
        tagged.view_model_type(),
        "forwarding must delegate the wrapped type"
    );
    assert_eq!(
        nested_forwarding.view_model_type(),
        tagged.view_model_type(),
        "nested forwarding must delegate through two layers"
    );
    assert_eq!(
        twice_nested_forwarding.view_model_type(),
        tagged.view_model_type(),
        "nested forwarding must delegate through three layers"
    );
}

#[test]
fn every_component_vm_family_exposes_its_canonical_view_model_type() {
    let group = GroupVm::<ComponentVm>::new("group");
    let composite = CompositeVm::<ComponentVm>::new("composite");
    let modeled = ModeledCompositeVm::new(
        "modeled",
        MessageHub::new(),
        NullDispatcher::new(),
        Vec::<i32>::new,
        |model| ComponentVm::with_model("child", model, MessageHub::new(), NullDispatcher::new()),
    );
    let filtered = FilteredCompositeVm::new(composite.clone(), |_| true);
    let forwarding = ForwardingCompositeVm::new(composite.clone());
    let hierarchy = HierarchicalVm::new("hierarchy", 1);
    let form = FormVm::new("form", 1);
    let resource = AsyncResourceVm::new("resource", |_| Ok::<_, vmx::VmxError>(1));

    assert_eq!(group.view_model_type(), ViewModelType::Group);
    assert_eq!(composite.view_model_type(), ViewModelType::Composite);
    assert_eq!(modeled.view_model_type(), ViewModelType::Composite);
    assert_eq!(filtered.view_model_type(), ViewModelType::Composite);
    assert_eq!(forwarding.view_model_type(), ViewModelType::Composite);
    assert_eq!(hierarchy.view_model_type(), ViewModelType::Component);
    assert_eq!(form.view_model_type(), ViewModelType::Component);
    assert_eq!(resource.view_model_type(), ViewModelType::Component);

    assert_eq!(
        AggregateVm1::new("a1", ComponentVm::new("a1c1")).view_model_type(),
        ViewModelType::Aggregate
    );
    assert_eq!(
        AggregateVm2::new("a2", ComponentVm::new("a2c1"), ComponentVm::new("a2c2"))
            .view_model_type(),
        ViewModelType::Aggregate
    );
    assert_eq!(
        AggregateVm3::new(
            "a3",
            ComponentVm::new("a3c1"),
            ComponentVm::new("a3c2"),
            ComponentVm::new("a3c3")
        )
        .view_model_type(),
        ViewModelType::Aggregate
    );
    assert_eq!(
        AggregateVm4::new(
            "a4",
            ComponentVm::new("a4c1"),
            ComponentVm::new("a4c2"),
            ComponentVm::new("a4c3"),
            ComponentVm::new("a4c4")
        )
        .view_model_type(),
        ViewModelType::Aggregate
    );
    assert_eq!(
        AggregateVm5::new(
            "a5",
            ComponentVm::new("a5c1"),
            ComponentVm::new("a5c2"),
            ComponentVm::new("a5c3"),
            ComponentVm::new("a5c4"),
            ComponentVm::new("a5c5")
        )
        .view_model_type(),
        ViewModelType::Aggregate
    );
    assert_eq!(
        AggregateVm6::new(
            "a6",
            ComponentVm::new("a6c1"),
            ComponentVm::new("a6c2"),
            ComponentVm::new("a6c3"),
            ComponentVm::new("a6c4"),
            ComponentVm::new("a6c5"),
            ComponentVm::new("a6c6")
        )
        .view_model_type(),
        ViewModelType::Aggregate
    );
}

#[test]
fn component_disposal_tears_down_all_retained_baseline_commands() {
    let vm = ComponentVm::new("component");
    let commands = [
        vm.select_command(),
        vm.deselect_command(),
        vm.select_next_command(),
        vm.select_previous_command(),
        vm.reconstruct_command(),
    ];
    let deliveries = Arc::new(AtomicUsize::new(0));
    let subscriptions = commands
        .iter()
        .map(|command| {
            let deliveries = Arc::clone(&deliveries);
            command.can_execute_changed().subscribe(move |_| {
                deliveries.fetch_add(1, Ordering::SeqCst);
            })
        })
        .collect::<Vec<_>>();

    vm.dispose().unwrap();
    let at_disposal = deliveries.load(Ordering::SeqCst);
    for command in &commands {
        assert!(!command.can_execute());
        command.raise_can_execute_changed();
    }

    assert_eq!(deliveries.load(Ordering::SeqCst), at_disposal);
    drop(subscriptions);
}

/// CVM-004 — ModeledHint recomputes when Model changes
#[test]
fn modeled_hint_recomputes_when_model_changes() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm = ComponentVm::with_model("vm", 7, hub.clone(), NullDispatcher::new())
        .with_model_hint(|model| format!("hint:{model}"));

    vm.set_model(8);

    assert_eq!(vm.hint(), "");
    assert_eq!(vm.modeled_hint(), "hint:8");
    assert!(recorder.messages().iter().any(
        |message| matches!(message, Message::PropertyChanged(change) if change.property_name == "modeled_hint")
    ));
}

#[test]
fn modeled_hint_may_read_model_reentrantly() {
    let holder = Arc::new(Mutex::new(None::<ComponentVm<i32>>));
    let reentrant_holder = Arc::clone(&holder);
    let vm = ComponentVm::with_model("vm", 7, MessageHub::new(), NullDispatcher::new())
        .with_model_hint(move |model| {
            let vm = reentrant_holder.lock().unwrap().clone().unwrap();
            assert_eq!(vm.model(), *model);
            format!("hint:{model}")
        });
    *holder.lock().unwrap() = Some(vm.clone());
    let (completed, completion) = mpsc::channel();

    std::thread::spawn(move || {
        completed.send(vm.modeled_hint()).unwrap();
    });

    assert_eq!(
        completion
            .recv_timeout(Duration::from_secs(1))
            .expect("hint callback deadlocked while reading the model"),
        "hint:7"
    );
}

/// CVM-005 — Name and Hint are immutable post-construction
#[test]
fn name_and_hint_are_stable_after_construction() {
    let vm = ComponentVm::builder()
        .name("orig")
        .hint("fixed")
        .model(())
        .model_hint(|_| "modeled".to_string())
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();

    vm.construct().unwrap();

    assert_eq!(vm.name(), "orig");
    assert_eq!(vm.hint(), "fixed");
    assert_eq!(vm.modeled_hint(), "modeled");
}

/// CVM-006 — SelectCommand can_execute reflects selection state
#[test]
fn select_command_can_execute_reflects_selection_state() {
    let composite = vmx::CompositeVm::new("root");
    let vm = ComponentVm::new("vm");
    let command = vm.select_command();

    assert!(!vm.can_select());
    assert!(!command.can_execute());
    command.execute();
    assert!(!vm.is_current());

    composite.add(vm.clone()).unwrap();
    vm.construct().unwrap();

    assert!(vm.can_select());
    assert!(command.can_execute());
    command.execute();
    assert_eq!(composite.current(), Some(vm.clone()));
    assert!(vm.is_current());
    assert!(!command.can_execute());
}

/// CVM-011 — Select, the old child's deselect, add and remove re-raise the
/// selection commands, and each subscriber reads the new `can_execute()`. A
/// subscriber that starts a membership change from another thread is admitted,
/// so the notification runs with no membership transaction open (ADR-0242).
#[test]
fn selection_commands_renotify_on_selection_inputs() {
    let composite = vmx::CompositeVm::new("root");
    let a = ComponentVm::new("a");
    let b = ComponentVm::new("b");
    composite.add(a.clone()).unwrap();
    composite.add(b.clone()).unwrap();
    a.construct().unwrap();
    b.construct().unwrap();

    let (select_seen, _select_subscription) = record_can_execute(&a.select_command());
    let (deselect_seen, _deselect_subscription) = record_can_execute(&a.deselect_command());
    a.select();
    assert_eq!(*select_seen.lock().unwrap(), vec![false]);
    assert_eq!(*deselect_seen.lock().unwrap(), vec![true]);
    select_seen.lock().unwrap().clear();
    deselect_seen.lock().unwrap().clear();

    b.select();
    assert_eq!(
        *deselect_seen.lock().unwrap(),
        vec![false],
        "the old child's DeselectCommand notifies"
    );
    assert_eq!(*select_seen.lock().unwrap(), vec![true]);

    let c = ComponentVm::new("c");
    c.construct().unwrap();
    let (added_seen, _added_subscription) = record_can_execute(&c.select_command());
    let admitted_seen = Arc::new(Mutex::new(Vec::new()));
    let admitted_sink = Arc::clone(&admitted_seen);
    let probe_parent = composite.clone();
    let absent = ComponentVm::new("absent");
    let _admitted_subscription = c
        .select_command()
        .can_execute_changed()
        .subscribe(move |_| {
            admitted_sink
                .lock()
                .unwrap()
                .push(change_admitted_from_another_thread(&probe_parent, &absent));
        });
    composite.add(c.clone()).unwrap();
    assert_eq!(*added_seen.lock().unwrap(), vec![true]);
    assert_eq!(*admitted_seen.lock().unwrap(), vec![Some(true)]);
    added_seen.lock().unwrap().clear();
    admitted_seen.lock().unwrap().clear();

    composite.remove(&c).unwrap();
    assert_eq!(*added_seen.lock().unwrap(), vec![false]);
    assert_eq!(*admitted_seen.lock().unwrap(), vec![Some(true)]);
}

/// Starts a membership change of `composite` on another thread: a removal of a
/// child it does not hold, which changes nothing. Returns whether the change was
/// admitted, or `None` when it did not finish within five seconds. A change is
/// refused while the calling thread still has a membership transaction open.
fn change_admitted_from_another_thread(
    composite: &vmx::CompositeVm<ComponentVm>,
    absent: &ComponentVm,
) -> Option<bool> {
    let (sender, receiver) = mpsc::channel();
    let probe = composite.clone();
    let absent = absent.clone();
    std::thread::spawn(move || {
        let _ = sender.send(probe.remove(&absent).is_ok());
    });
    receiver.recv_timeout(Duration::from_secs(5)).ok()
}

/// Records `can_execute()` each time the command raises `can_execute_changed`.
fn record_can_execute(command: &vmx::RelayCommand) -> (Arc<Mutex<Vec<bool>>>, vmx::Subscription) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let probe = command.clone();
    let subscription = command.can_execute_changed().subscribe(move |_| {
        sink.lock().unwrap().push(probe.can_execute());
    });
    (seen, subscription)
}

#[test]
fn baseline_selection_commands_delegate_and_keep_stable_identity() {
    let composite = vmx::CompositeVm::new("root");
    let vm = ComponentVm::new("vm");
    composite.add(vm.clone()).unwrap();
    vm.construct().unwrap();

    let select = vm.select_command();
    let observed = Arc::new(Mutex::new(0));
    let seen = Arc::clone(&observed);
    let _subscription = select.can_execute_changed().subscribe(move |_| {
        *seen.lock().unwrap() += 1;
    });
    vm.destruct().unwrap();
    vm.construct().unwrap();
    assert_eq!(*observed.lock().unwrap(), 4);

    assert!(!vm.can_deselect());
    vm.select();
    assert!(vm.can_deselect());
    assert!(vm.deselect_command().can_execute());
    vm.deselect_command().execute();
    assert_eq!(composite.current(), None);

    assert!(!vm.select_next_command().can_execute());
    assert!(!vm.select_previous_command().can_execute());
    vm.reconstruct_command().execute();
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
}

/// CVM-007 — Notification helper emits hub then local exactly once
#[test]
fn notification_helper_emits_hub_then_local_exactly_once() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_model("probe", 0, hub.clone(), NullDispatcher::new());
    let value = Arc::new(Mutex::new(0));
    let trace = Arc::new(Mutex::new(Vec::new()));
    let hub_trace = trace.clone();
    let hub_value = value.clone();
    let _hub_subscription = hub.subscribe(move |message| {
        if matches!(message, Message::PropertyChanged(change) if change.property_name == "value") {
            hub_trace
                .lock()
                .unwrap()
                .push(format!("hub:{}", *hub_value.lock().unwrap()));
        }
    });
    let local_trace = trace.clone();
    let local_value = value.clone();
    let _local_subscription = vm.property_changed().subscribe(move |name| {
        local_trace
            .lock()
            .unwrap()
            .push(format!("local:{name}:{}", *local_value.lock().unwrap()));
    });

    *value.lock().unwrap() = 7;
    vm.notify_property_changed("value");

    assert_eq!(*trace.lock().unwrap(), vec!["hub:7", "local:value:7"]);
}

/// CVM-007 — Deferred delivery and re-entrant disposal preserve the admitted pair
#[test]
fn deferred_delivery_and_reentrant_disposal_complete_pair() {
    let batched_hub = MessageHub::new();
    let batched_vm =
        ComponentVm::with_model("batched", 0, batched_hub.clone(), NullDispatcher::new());
    let batched_trace = Arc::new(Mutex::new(Vec::new()));
    let hub_trace = batched_trace.clone();
    let _hub_subscription = batched_hub.subscribe(move |message| {
        if matches!(message, Message::PropertyChanged(change) if change.property_name == "value") {
            hub_trace.lock().unwrap().push("hub");
        }
    });
    let local_trace = batched_trace.clone();
    let _local_subscription = batched_vm
        .property_changed()
        .subscribe(move |_| local_trace.lock().unwrap().push("local"));

    batched_hub.batch(|| batched_vm.notify_property_changed("value"));

    assert_eq!(*batched_trace.lock().unwrap(), vec!["local", "hub"]);

    let disposing_hub = MessageHub::new();
    let disposing_vm =
        ComponentVm::with_model("disposing", 0, disposing_hub.clone(), NullDispatcher::new());
    let disposing_trace = Arc::new(Mutex::new(Vec::new()));
    let hub_trace = disposing_trace.clone();
    let vm_for_hub = disposing_vm.clone();
    let _disposing_hub_subscription = disposing_hub.subscribe(move |message| {
        if matches!(message, Message::PropertyChanged(change) if change.property_name == "value") {
            hub_trace.lock().unwrap().push("hub");
            vm_for_hub.dispose().unwrap();
        }
    });
    let local_trace = disposing_trace.clone();
    let _disposing_local_subscription = disposing_vm.property_changed().subscribe(move |name| {
        if name == "value" {
            local_trace.lock().unwrap().push("local");
        }
    });

    disposing_vm.notify_property_changed("value");

    assert_eq!(*disposing_trace.lock().unwrap(), vec!["hub", "local"]);
}

/// CVM-008 — Notification helper leaves equality to the caller
#[test]
fn equality_guard_suppresses_both_notification_channels() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm = ComponentVm::with_model("probe", 0, hub.clone(), NullDispatcher::new());
    let local_names = Arc::new(Mutex::new(Vec::new()));
    let local_names_clone = local_names.clone();
    let _local_subscription = vm
        .property_changed()
        .subscribe(move |name| local_names_clone.lock().unwrap().push(name.to_string()));
    let mut value = 0;
    let mut set_value = |next| {
        if value == next {
            return;
        }
        value = next;
        vm.notify_property_changed("value");
    };

    set_value(7);
    set_value(7);

    let hub_count = recorder.messages()
        .iter()
        .filter(|message| {
            matches!(message, Message::PropertyChanged(change) if change.property_name == "value")
        })
        .count();
    assert_eq!(hub_count, 1);
    assert_eq!(*local_names.lock().unwrap(), vec!["value"]);
}

/// CVM-009 — Notification helper is inert after disposal
#[test]
fn notification_helper_is_inert_after_disposal() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm = ComponentVm::with_model("probe", 0, hub.clone(), NullDispatcher::new());
    let local_names = Arc::new(Mutex::new(Vec::new()));
    let local_names_clone = local_names.clone();
    let _local_subscription = vm
        .property_changed()
        .subscribe(move |name| local_names_clone.lock().unwrap().push(name.to_string()));
    vm.dispose().unwrap();
    local_names.lock().unwrap().clear();
    let hub_before = recorder.messages().len();

    vm.notify_property_changed("value");

    assert_eq!(recorder.messages().len(), hub_before);
    assert!(local_names.lock().unwrap().is_empty());
}

/// CVM-010 — Modeled components explicitly republish the retained model
#[test]
fn modeled_components_explicitly_republish_the_retained_model() {
    #[derive(Clone)]
    struct CountingModel {
        value: &'static str,
        equality_calls: Arc<AtomicUsize>,
    }

    impl PartialEq for CountingModel {
        fn eq(&self, other: &Self) -> bool {
            self.equality_calls.fetch_add(1, Ordering::SeqCst);
            self.value == other.value
        }
    }

    let equality_calls = Arc::new(AtomicUsize::new(0));
    let model = Arc::new(CountingModel {
        value: "model",
        equality_calls: equality_calls.clone(),
    });
    let hinter_calls = Arc::new(AtomicUsize::new(0));
    let hinter_calls_for_vm = hinter_calls.clone();
    let hub = MessageHub::new();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let callback_trace = trace.clone();
    let vm = ComponentVm::<Arc<CountingModel>>::builder()
        .name("writable")
        .model(model.clone())
        .model_hint(move |value| {
            hinter_calls_for_vm.fetch_add(1, Ordering::SeqCst);
            format!("hint:{}", value.value)
        })
        .on_model_changed(move |_| callback_trace.lock().unwrap().push("on_model_changed"))
        .services(hub.clone(), NullDispatcher::new())
        .build()
        .unwrap();
    let hint_before = vm.modeled_hint();
    let hinter_calls_before = hinter_calls.load(Ordering::SeqCst);
    let equality_calls_before_republish = equality_calls.load(Ordering::SeqCst);
    let hub_trace = trace.clone();
    let vm_id = vm.id();
    let _hub_subscription = hub.subscribe(move |message| {
        if matches!(message, Message::PropertyChanged(change) if change.property_name == "model" && change.sender_id == vm_id)
        {
            hub_trace.lock().unwrap().push("hub:model");
        }
    });
    let local_trace = trace.clone();
    let _local_subscription = vm.property_changed().subscribe(move |name| {
        if name == "model" {
            local_trace.lock().unwrap().push("local:model");
        }
    });

    vm.republish_model();

    assert!(Arc::ptr_eq(&vm.model(), &model));
    assert_eq!(hinter_calls.load(Ordering::SeqCst), hinter_calls_before);
    assert_eq!(
        equality_calls.load(Ordering::SeqCst),
        equality_calls_before_republish
    );
    assert_eq!(vm.modeled_hint(), hint_before);
    // Republish does not run `on_model_changed` (spec/05 §3.3).
    assert_eq!(*trace.lock().unwrap(), vec!["hub:model", "local:model"]);

    trace.lock().unwrap().clear();
    vm.set_model(model.clone());
    assert!(trace.lock().unwrap().is_empty());

    let replacement = Arc::new(CountingModel {
        value: "replacement",
        equality_calls: equality_calls.clone(),
    });
    trace.lock().unwrap().clear();
    vm.set_model(replacement.clone());

    assert!(Arc::ptr_eq(&vm.model(), &replacement));
    assert_eq!(vm.modeled_hint(), "hint:replacement");
    assert!(hinter_calls.load(Ordering::SeqCst) > hinter_calls_before);
    assert!(equality_calls.load(Ordering::SeqCst) > equality_calls_before_republish);
    assert_eq!(
        *trace.lock().unwrap(),
        vec!["hub:model", "local:model", "on_model_changed"]
    );

    let readonly_hub = MessageHub::new();
    let readonly_recorder = readonly_hub.record(1024);
    let readonly_vm = ReadonlyComponentVm::new(
        "readonly",
        model.clone(),
        readonly_hub.clone(),
        NullDispatcher::new(),
    );
    let readonly_local = Arc::new(Mutex::new(Vec::new()));
    let readonly_local_for_subscription = readonly_local.clone();
    let _readonly_subscription = readonly_vm.property_changed().subscribe(move |name| {
        readonly_local_for_subscription
            .lock()
            .unwrap()
            .push(name.to_string());
    });

    readonly_vm.republish_model();

    assert!(Arc::ptr_eq(&readonly_vm.model(), &model));
    assert_eq!(
        readonly_recorder.messages()
            .iter()
            .filter(|message| matches!(message, Message::PropertyChanged(change) if change.property_name == "model"))
            .count(),
        1
    );
    assert_eq!(*readonly_local.lock().unwrap(), vec!["model"]);

    let wrapped_hub = MessageHub::new();
    let wrapped_recorder = wrapped_hub.record(1024);
    let wrapped = ComponentVm::with_model(
        "wrapped",
        model.clone(),
        wrapped_hub.clone(),
        NullDispatcher::new(),
    );
    let forwarding = ForwardingComponentVm::new(wrapped.clone());
    let forwarded_local = Arc::new(Mutex::new(Vec::new()));
    let forwarded_local_for_subscription = forwarded_local.clone();
    let _forwarded_subscription = forwarding.property_changed().subscribe(move |name| {
        forwarded_local_for_subscription
            .lock()
            .unwrap()
            .push(name.to_string());
    });

    forwarding.republish_model();

    assert!(wrapped_recorder.messages().iter().any(
        |message| matches!(message, Message::PropertyChanged(change) if change.property_name == "model" && change.sender_id == wrapped.id())
    ));
    assert_eq!(*forwarded_local.lock().unwrap(), vec!["model"]);

    let null_vm = ComponentVm::with_model(
        "null",
        model.clone(),
        NullMessageHub::hub(),
        NullDispatcher::new(),
    );
    let null_local = Arc::new(Mutex::new(Vec::new()));
    let null_local_for_subscription = null_local.clone();
    let _null_subscription = null_vm.property_changed().subscribe(move |name| {
        null_local_for_subscription
            .lock()
            .unwrap()
            .push(name.to_string());
    });

    null_vm.republish_model();

    assert_eq!(*null_local.lock().unwrap(), vec!["model"]);

    let disposed_hub = MessageHub::new();
    let disposed_recorder = disposed_hub.record(1024);
    let disposed_vm = ComponentVm::with_model(
        "disposed",
        model.clone(),
        disposed_hub.clone(),
        NullDispatcher::new(),
    );
    let disposed_local = Arc::new(Mutex::new(Vec::new()));
    let disposed_local_for_subscription = disposed_local.clone();
    let _disposed_subscription = disposed_vm.property_changed().subscribe(move |name| {
        disposed_local_for_subscription
            .lock()
            .unwrap()
            .push(name.to_string());
    });
    disposed_vm.dispose().unwrap();
    disposed_local.lock().unwrap().clear();
    let disposed_history_before = disposed_recorder.messages().len();

    disposed_vm.republish_model();

    assert_eq!(disposed_recorder.messages().len(), disposed_history_before);
    assert!(disposed_local.lock().unwrap().is_empty());

    let reentrant_hub = MessageHub::new();
    let reentrant_vm = ComponentVm::with_model(
        "reentrant",
        model,
        reentrant_hub.clone(),
        NullDispatcher::new(),
    );
    let reentered = Arc::new(AtomicBool::new(false));
    let reentrant_trace = Arc::new(Mutex::new(Vec::new()));
    let hub_trace = reentrant_trace.clone();
    let reentered_for_hub = reentered.clone();
    let vm_for_hub = reentrant_vm.clone();
    let _reentrant_hub_subscription = reentrant_hub.subscribe(move |message| {
        if !matches!(message, Message::PropertyChanged(change) if change.property_name == "model") {
            return;
        }
        hub_trace.lock().unwrap().push("hub:model");
        if !reentered_for_hub.swap(true, Ordering::SeqCst) {
            vm_for_hub.republish_model();
        }
    });
    let local_trace = reentrant_trace.clone();
    let _reentrant_local_subscription = reentrant_vm.property_changed().subscribe(move |name| {
        if name == "model" {
            local_trace.lock().unwrap().push("local:model");
        }
    });

    reentrant_vm.republish_model();

    assert_eq!(
        *reentrant_trace.lock().unwrap(),
        vec!["hub:model", "local:model", "hub:model", "local:model"]
    );
}

/// CVM-017 — A model equality that compares only `id` makes an equal-id candidate silent
#[test]
fn model_equality_comparing_only_the_key_keeps_equal_candidates_silent() {
    type Comparison = (&'static str, &'static str);

    #[derive(Clone)]
    struct Keyed {
        id: u32,
        content: &'static str,
        comparisons: Arc<Mutex<Vec<Comparison>>>,
    }

    impl PartialEq for Keyed {
        // `install_model` compares `live == model`, so `self` is the current model.
        fn eq(&self, other: &Self) -> bool {
            self.comparisons
                .lock()
                .unwrap()
                .push((self.content, other.content));
            self.id == other.id
        }
    }

    let comparisons = Arc::new(Mutex::new(Vec::new()));
    let callbacks = Arc::new(Mutex::new(Vec::new()));
    let callbacks_for_vm = callbacks.clone();
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm = ComponentVm::<Keyed>::builder()
        .name("keyed")
        .model(Keyed {
            id: 1,
            content: "first",
            comparisons: comparisons.clone(),
        })
        .model_hint(|value| format!("hint:{}", value.content))
        .on_model_changed(move |model| callbacks_for_vm.lock().unwrap().push(model.content))
        .services(hub.clone(), NullDispatcher::new())
        .build()
        .unwrap();
    let local_names = Arc::new(Mutex::new(Vec::new()));
    let local_names_clone = local_names.clone();
    let _local_subscription = vm
        .property_changed()
        .subscribe(move |name| local_names_clone.lock().unwrap().push(name.to_string()));
    let model_messages = || {
        recorder
            .messages()
            .iter()
            .filter(|message| {
                matches!(message, Message::PropertyChanged(change) if change.property_name == "model")
            })
            .count()
    };

    vm.set_model(Keyed {
        id: 1,
        content: "changed",
        comparisons: comparisons.clone(),
    });

    assert_eq!(*comparisons.lock().unwrap(), vec![("first", "changed")]);
    assert_eq!(vm.model().content, "first");
    assert_eq!(vm.modeled_hint(), "hint:first");
    assert!(callbacks.lock().unwrap().is_empty());
    assert_eq!(model_messages(), 0);
    assert!(local_names.lock().unwrap().is_empty());

    vm.set_model(Keyed {
        id: 2,
        content: "other",
        comparisons: comparisons.clone(),
    });

    assert_eq!(vm.model().id, 2);
    assert_eq!(vm.modeled_hint(), "hint:other");
    assert_eq!(*callbacks.lock().unwrap(), vec!["other"]);
    assert_eq!(model_messages(), 1);
    // The changed hint also publishes `modeled_hint`; only `model` counts here.
    let local_model_changes = local_names
        .lock()
        .unwrap()
        .iter()
        .filter(|name| name.as_str() == "model")
        .count();
    assert_eq!(local_model_changes, 1);
}

#[test]
fn a_disposed_view_model_ignores_expansion() {
    let vm = vmx::ComponentVm::<i32>::with_model(
        "vm",
        1,
        vmx::MessageHub::new(),
        vmx::NullDispatcher::new(),
    );
    vm.dispose().unwrap();

    vm.expand();
    assert!(!vm.is_expanded());
    vm.toggle_expansion();
    assert!(!vm.is_expanded());
}

/// Every direct constructor leaves `hint()` at the spec's empty-string
/// default (spec/01 §1.3, spec/10 §4; #1251).
#[test]
fn direct_constructors_default_hint_to_empty_string() {
    let readonly =
        ReadonlyComponentVm::new("readonly", 1, MessageHub::new(), NullDispatcher::new());
    let composite = CompositeVm::<ComponentVm>::new("composite");
    let group = GroupVm::<ComponentVm>::new("group");
    let hierarchy = HierarchicalVm::new("hierarchy", 1);
    let resource = AsyncResourceVm::new("resource", |_| Ok(1));
    let aggregate1 = AggregateVm1::new("aggregate1", ComponentVm::new("a"));
    let aggregate2 = AggregateVm2::new("aggregate2", ComponentVm::new("a"), ComponentVm::new("b"));
    let aggregate3 = AggregateVm3::new(
        "aggregate3",
        ComponentVm::new("a"),
        ComponentVm::new("b"),
        ComponentVm::new("c"),
    );
    let aggregate4 = AggregateVm4::new(
        "aggregate4",
        ComponentVm::new("a"),
        ComponentVm::new("b"),
        ComponentVm::new("c"),
        ComponentVm::new("d"),
    );
    let aggregate5 = AggregateVm5::new(
        "aggregate5",
        ComponentVm::new("a"),
        ComponentVm::new("b"),
        ComponentVm::new("c"),
        ComponentVm::new("d"),
        ComponentVm::new("e"),
    );
    let aggregate6 = AggregateVm6::new(
        "aggregate6",
        ComponentVm::new("a"),
        ComponentVm::new("b"),
        ComponentVm::new("c"),
        ComponentVm::new("d"),
        ComponentVm::new("e"),
        ComponentVm::new("f"),
    );
    let forwarding_component = ForwardingComponentVm::new(ComponentVm::with_model(
        "forwarded",
        1,
        MessageHub::new(),
        NullDispatcher::new(),
    ));
    let forwarding_composite =
        ForwardingCompositeVm::new(CompositeVm::<ComponentVm>::new("forwarded"));

    assert_eq!(ComponentVm::new("component").hint(), "");
    assert_eq!(readonly.hint(), "");
    assert_eq!(composite.hint(), "");
    assert_eq!(group.hint(), "");
    assert_eq!(hierarchy.hint(), "");
    assert_eq!(resource.hint(), "");
    assert_eq!(aggregate1.hint(), "");
    assert_eq!(aggregate2.hint(), "");
    assert_eq!(aggregate3.hint(), "");
    assert_eq!(aggregate4.hint(), "");
    assert_eq!(aggregate5.hint(), "");
    assert_eq!(aggregate6.hint(), "");
    assert_eq!(forwarding_component.hint(), "");
    assert_eq!(forwarding_composite.hint(), "");
}

/// A modeled component with no hinter reports the empty-string modeled hint
/// through the builder and through `with_model` (spec/05 §3.1; #1251).
#[test]
fn modeled_hint_defaults_to_empty_string_without_a_hinter() {
    let built = ComponentVm::<i32>::builder()
        .name("built")
        .model(1)
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let direct = ComponentVm::with_model("direct", 1, MessageHub::new(), NullDispatcher::new());
    let readonly =
        ReadonlyComponentVm::new("readonly", 1, MessageHub::new(), NullDispatcher::new());

    assert_eq!(built.modeled_hint(), "");
    assert_eq!(direct.modeled_hint(), "");
    assert_eq!(readonly.modeled_hint(), "");
    assert_eq!(ForwardingComponentVm::new(direct).modeled_hint(), "");
}

/// `on_model_changed` receives the new model once, after the hub and local
/// `model` notifications and the `modeled_hint` notification (spec/05 §3.2;
/// #1252).
#[test]
fn on_model_changed_runs_last_with_the_new_model() {
    let hub = MessageHub::new();
    let trace = Arc::new(Mutex::new(Vec::<String>::new()));
    let callback_trace = trace.clone();
    let vm = ComponentVm::<i32>::builder()
        .name("vm")
        .model(1)
        .model_hint(|model| format!("hint:{model}"))
        .on_model_changed(move |model| {
            callback_trace
                .lock()
                .unwrap()
                .push(format!("on_model_changed:{model}"));
        })
        .services(hub.clone(), NullDispatcher::new())
        .build()
        .unwrap();
    let vm_id = vm.id();
    let hub_trace = trace.clone();
    let _hub_subscription = hub.subscribe(move |message| {
        if let Message::PropertyChanged(change) = message {
            if change.sender_id == vm_id {
                hub_trace
                    .lock()
                    .unwrap()
                    .push(format!("hub:{}", change.property_name));
            }
        }
    });
    let local_trace = trace.clone();
    let _local_subscription = vm
        .property_changed()
        .subscribe(move |name| local_trace.lock().unwrap().push(format!("local:{name}")));

    vm.set_model(2);

    assert_eq!(
        *trace.lock().unwrap(),
        vec![
            "hub:model",
            "local:model",
            "hub:modeled_hint",
            "local:modeled_hint",
            "on_model_changed:2",
        ]
    );
}

/// Equal assignments and assignments after `dispose()` do not run
/// `on_model_changed` (spec/05 §3.2; #1252).
#[test]
fn on_model_changed_skips_equal_and_post_dispose_assignments() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let vm = ComponentVm::<i32>::builder()
        .name("vm")
        .model(1)
        .on_model_changed(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        })
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();

    vm.set_model(1);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "equal assignment");

    vm.dispose().unwrap();
    vm.set_model(2);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "assignment after dispose");
}

/// `ComponentVmOptions::on_model_changed` reaches the created component
/// (spec/05 §3.2; #1252).
#[test]
fn options_on_model_changed_runs_on_model_assignment() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let vm = ComponentVm::create(vmx::ComponentVmOptions {
        name: Some("vm".to_string()),
        hint: None,
        model: Some(1),
        view_model_type: ViewModelType::Component,
        background: false,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        on_model_changed: Some(Arc::new(move |model: &i32| {
            sink.lock().unwrap().push(*model);
        })),
    })
    .unwrap();

    vm.set_model(5);

    assert_eq!(*seen.lock().unwrap(), vec![5]);
}

/// CVM-013 — A model observer reads the new modeled hint
#[test]
fn model_observer_reads_the_new_modeled_hint() {
    let vm = ComponentVm::<i32>::builder()
        .name("vm")
        .model(1)
        .model_hint(|model| format!("hint:{model}"))
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let observer = vm.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        if name == "model" {
            sink.lock()
                .unwrap()
                .push((observer.model(), observer.modeled_hint()));
        }
    });

    vm.set_model(2);

    assert_eq!(*seen.lock().unwrap(), vec![(2, "hint:2".to_string())]);
}

/// CVM-013 — A hinter failure for the new model leaves the model and hint unchanged
#[test]
fn hinter_failure_for_the_new_model_changes_nothing() {
    let vm = ComponentVm::<i32>::builder()
        .name("vm")
        .model(2)
        .model_hint(|model| {
            assert_ne!(*model, 3, "hinter failed for model 3");
            format!("hint:{model}")
        })
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();

    let assign = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| vm.set_model(3)));

    assert!(assign.is_err(), "the hinter failure must propagate");
    assert_eq!(vm.model(), 2);
    assert_eq!(vm.modeled_hint(), "hint:2");
}

/// CVM-013 — A hinter failure for the replaced initial model changes nothing
#[test]
fn hinter_failure_for_the_initial_model_changes_nothing() {
    let vm = ComponentVm::<i32>::builder()
        .name("vm")
        .model(2)
        .model_hint(|model| {
            assert_ne!(*model, 2, "hinter failed for model 2");
            format!("hint:{model}")
        })
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();

    let assign = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| vm.set_model(3)));

    assert!(assign.is_err(), "the hinter failure must propagate");
    assert_eq!(vm.model(), 2, "a failed assignment changes nothing");
}

/// CVM-013 — A nested assignment from a model observer supersedes the outer call
#[test]
fn nested_assignment_from_a_model_observer_supersedes_the_outer_call() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let callbacks = Arc::new(Mutex::new(Vec::new()));
    let callback_sink = callbacks.clone();
    let vm = ComponentVm::<i32>::builder()
        .name("vm")
        .model(1)
        .model_hint(|model| format!("hint:{model}"))
        .on_model_changed(move |model| callback_sink.lock().unwrap().push(*model))
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let observer = vm.clone();
    let observer_trace = trace.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        observer_trace.lock().unwrap().push(name.to_string());
        if name == "model" && observer.model() == 2 {
            observer.set_model(3);
        }
    });

    vm.set_model(2);

    assert_eq!(vm.model(), 3);
    assert_eq!(vm.modeled_hint(), "hint:3");
    assert_eq!(
        *callbacks.lock().unwrap(),
        vec![3],
        "the nested assignment ran the callback for the newer model only"
    );
    assert_eq!(
        *trace.lock().unwrap(),
        vec!["model", "model", "modeled_hint"],
        "the outer call publishes no modeled_hint after the nested assignment"
    );
}

/// CVM-013 — A nested assignment that keeps the committed hint publishes it once
#[test]
fn nested_assignment_that_keeps_the_hint_publishes_it_once() {
    // The hint is the title. The nested assignment trims the body and keeps the
    // committed hint "b", which was never published, so the nested call publishes it.
    let vm = ComponentVm::<(String, String)>::builder()
        .name("pair")
        .model(("a".to_string(), "x".to_string()))
        .model_hint(|pair| pair.0.clone())
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let observer = vm.clone();
    let observer_trace = trace.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        observer_trace.lock().unwrap().push(name.to_string());
        if name == "model" && observer.model().1.ends_with(' ') {
            let (title, body) = observer.model();
            observer.set_model((title, body.trim_end().to_string()));
        }
    });

    vm.set_model(("b".to_string(), "y ".to_string()));

    assert_eq!(vm.model(), ("b".to_string(), "y".to_string()));
    assert_eq!(vm.modeled_hint(), "b");
    assert_eq!(
        *trace.lock().unwrap(),
        vec!["model", "model", "modeled_hint"],
        "the nested call publishes the committed hint b, which the outer call never published"
    );
}

/// CVM-013 — A failing local model observer does not stop the remaining steps
#[test]
fn failing_local_model_observer_does_not_stop_the_remaining_steps() {
    let callbacks = Arc::new(Mutex::new(Vec::new()));
    let callback_sink = callbacks.clone();
    let vm = ComponentVm::<i32>::builder()
        .name("vm")
        .model(1)
        .model_hint(|model| format!("hint:{model}"))
        .on_model_changed(move |model| callback_sink.lock().unwrap().push(*model))
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let hints = Arc::new(Mutex::new(Vec::new()));
    let hint_sink = hints.clone();
    let observer = vm.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        if name == "model" {
            panic!("local model observer failed");
        }
        if name == "modeled_hint" {
            hint_sink.lock().unwrap().push(observer.modeled_hint());
        }
    });

    // A failing local subscriber is isolated on the Rust notification path, so the
    // assignment returns normally and the remaining steps still run.
    vm.set_model(2);

    assert_eq!(vm.model(), 2);
    assert_eq!(vm.modeled_hint(), "hint:2");
    assert_eq!(*callbacks.lock().unwrap(), vec![2]);
    assert_eq!(*hints.lock().unwrap(), vec!["hint:2".to_string()]);
}

/// A model whose `Clone` counts calls, for the clone-budget tests (#2513).
#[derive(Debug)]
struct Counted {
    value: u32,
    clones: Arc<AtomicUsize>,
}

impl Clone for Counted {
    fn clone(&self) -> Self {
        self.clones.fetch_add(1, Ordering::SeqCst);
        Self {
            value: self.value,
            clones: self.clones.clone(),
        }
    }
}

impl PartialEq for Counted {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

fn counted(value: u32, clones: &Arc<AtomicUsize>) -> Counted {
    Counted {
        value,
        clones: clones.clone(),
    }
}

#[test]
fn replace_model_returns_previous_after_effective_change() {
    let vm = ComponentVm::with_model("note", 1, MessageHub::new(), NullDispatcher::new());

    assert_eq!(vm.replace_model(2), Some(1));
    assert_eq!(vm.model(), 2);
}

#[test]
fn replace_model_returns_none_for_equal_value() {
    let vm = ComponentVm::with_model("note", 1, MessageHub::new(), NullDispatcher::new());

    assert_eq!(vm.replace_model(1), None);
    assert_eq!(vm.model(), 1);
}

#[test]
fn replace_model_returns_none_after_disposal() {
    let vm = ComponentVm::with_model("note", 1, MessageHub::new(), NullDispatcher::new());
    vm.dispose().unwrap();

    assert_eq!(vm.replace_model(2), None);
}

#[test]
fn replace_model_does_not_run_hinter_on_equal_assignment() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let vm = ComponentVm::with_model("note", 1, MessageHub::new(), NullDispatcher::new())
        .with_model_hint(move |model: &i32| {
            counter.fetch_add(1, Ordering::SeqCst);
            model.to_string()
        });

    assert_eq!(vm.replace_model(1), None);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "an equal assignment runs no hinter"
    );
    assert_eq!(vm.replace_model(2), Some(1));
    assert!(
        calls.load(Ordering::SeqCst) > 0,
        "a changed model runs the hinter"
    );
}

#[test]
fn replace_model_forwarding_returns_previous_after_effective_change() {
    let forwarding = ForwardingComponentVm::new(ComponentVm::with_model(
        "note",
        1,
        MessageHub::new(),
        NullDispatcher::new(),
    ));

    assert_eq!(forwarding.replace_model(1), None);
    assert_eq!(forwarding.replace_model(2), Some(1));
    assert_eq!(forwarding.model(), 2);
}

#[test]
fn clone_count_equal_assignment_clones_once_with_or_without_a_callback() {
    let clones = Arc::new(AtomicUsize::new(0));
    let plain = ComponentVm::with_model(
        "plain",
        counted(1, &clones),
        MessageHub::new(),
        NullDispatcher::new(),
    );
    let with_callback = ComponentVm::builder()
        .name("callback")
        .model(counted(1, &clones))
        .services(MessageHub::new(), NullDispatcher::new())
        .on_model_changed(|_| {})
        .build()
        .unwrap();

    for vm in [&plain, &with_callback] {
        clones.store(0, Ordering::SeqCst);
        assert_eq!(vm.replace_model(counted(1, &clones)), None);
        assert!(
            clones.load(Ordering::SeqCst) <= 1,
            "equal assignment clones at most once"
        );
    }
}

#[test]
fn clone_count_changed_model_without_hinter_or_callback_clones_at_most_once() {
    let clones = Arc::new(AtomicUsize::new(0));
    let vm = ComponentVm::with_model(
        "note",
        counted(1, &clones),
        MessageHub::new(),
        NullDispatcher::new(),
    );

    clones.store(0, Ordering::SeqCst);
    assert!(vm.replace_model(counted(2, &clones)).is_some());
    assert!(clones.load(Ordering::SeqCst) <= 1);
}

#[test]
fn clone_count_changed_model_with_callback_clones_at_most_twice() {
    let clones = Arc::new(AtomicUsize::new(0));
    let vm = ComponentVm::builder()
        .name("callback")
        .model(counted(1, &clones))
        .services(MessageHub::new(), NullDispatcher::new())
        .on_model_changed(|_| {})
        .build()
        .unwrap();

    clones.store(0, Ordering::SeqCst);
    assert!(vm.replace_model(counted(2, &clones)).is_some());
    assert!(clones.load(Ordering::SeqCst) <= 2);
}

#[test]
fn clone_count_changed_model_with_hinter_clones_at_most_twice() {
    let clones = Arc::new(AtomicUsize::new(0));
    let vm = ComponentVm::with_model(
        "note",
        counted(1, &clones),
        MessageHub::new(),
        NullDispatcher::new(),
    )
    .with_model_hint(|model: &Counted| model.value.to_string());

    clones.store(0, Ordering::SeqCst);
    assert!(vm.replace_model(counted(2, &clones)).is_some());
    assert!(clones.load(Ordering::SeqCst) <= 2);
}

#[test]
fn clone_count_modeled_hint_without_hinter_clones_nothing() {
    let clones = Arc::new(AtomicUsize::new(0));
    let vm = ComponentVm::with_model(
        "note",
        counted(1, &clones),
        MessageHub::new(),
        NullDispatcher::new(),
    );

    clones.store(0, Ordering::SeqCst);
    assert_eq!(vm.modeled_hint(), "");
    assert_eq!(clones.load(Ordering::SeqCst), 0);
}

#[test]
fn send_sync_cell_model_component_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ComponentVm<std::cell::Cell<u32>>>();
}

/// CVM-014 — A typed property stream emits the current value during subscribe, then each changed value; a notification of another name emits nothing
#[test]
fn typed_property_stream_starts_with_the_current_value() {
    let vm = ComponentVm::with_model("vm", 1, MessageHub::new(), NullDispatcher::new());
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&reads);
    let observable = observe_property(&vm, "model", move |vm: &ComponentVm<i32>| {
        counter.fetch_add(1, Ordering::SeqCst);
        vm.model()
    });
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let _subscription = observable.subscribe(move |value| sink.lock().unwrap().push(value));

    assert_eq!(*seen.lock().unwrap(), vec![1]);

    vm.set_model(2);
    assert_eq!(*seen.lock().unwrap(), vec![1, 2]);
    let reads_before = reads.load(Ordering::SeqCst);

    vm.notify_property_changed("other");
    assert_eq!(*seen.lock().unwrap(), vec![1, 2]);
    assert_eq!(reads.load(Ordering::SeqCst), reads_before);
}

/// CVM-015 — An unchanged value emits nothing; a custom equality suppresses a custom-equal value; a second subscriber starts from its own current value
#[test]
fn typed_property_stream_suppresses_equal_values_per_subscription() {
    let vm = ComponentVm::with_model("vm", 1, MessageHub::new(), NullDispatcher::new());
    let observable = observe_property_with(
        &vm,
        "model",
        |vm: &ComponentVm<i32>| vm.model(),
        |current: &i32, next: &i32| current % 10 == next % 10,
    );
    let first = Arc::new(Mutex::new(Vec::new()));
    let first_sink = Arc::clone(&first);
    let _first = observable.subscribe(move |value| first_sink.lock().unwrap().push(value));

    vm.notify_property_changed("model");
    assert_eq!(*first.lock().unwrap(), vec![1]);

    vm.set_model(11);
    assert_eq!(*first.lock().unwrap(), vec![1]);

    vm.set_model(12);
    assert_eq!(*first.lock().unwrap(), vec![1, 12]);

    let second = Arc::new(Mutex::new(Vec::new()));
    let second_sink = Arc::clone(&second);
    let _second = observable.subscribe(move |value| second_sink.lock().unwrap().push(value));
    assert_eq!(*second.lock().unwrap(), vec![12]);
    assert_eq!(*first.lock().unwrap(), vec![1, 12]);
}

/// CVM-016 — Disposal completes a typed property stream: an `is_constructed` stream receives false before completion; a subscription made after disposal emits nothing and completes at once; a disposed subscription receives nothing more
#[test]
fn typed_property_stream_completes_on_disposal() {
    let vm = ComponentVm::with_model("vm", 1, MessageHub::new(), NullDispatcher::new());
    vm.construct().unwrap();
    let observable = observe_property(&vm, "is_constructed", |vm: &ComponentVm<i32>| {
        vm.is_constructed()
    });

    let events = Arc::new(Mutex::new(Vec::new()));
    let value_events = Arc::clone(&events);
    let completion_events = Arc::clone(&events);
    let _subscription = observable.subscribe_with_completion(
        move |value: bool| value_events.lock().unwrap().push(value.to_string()),
        move || {
            completion_events
                .lock()
                .unwrap()
                .push("complete".to_owned())
        },
    );

    let early = Arc::new(Mutex::new(Vec::new()));
    let early_sink = Arc::clone(&early);
    let mut early_subscription =
        observable.subscribe(move |value: bool| early_sink.lock().unwrap().push(value));
    early_subscription.dispose();

    vm.dispose().unwrap();

    assert_eq!(*events.lock().unwrap(), vec!["true", "false", "complete"]);
    assert_eq!(*early.lock().unwrap(), vec![true]);

    let late = Arc::new(Mutex::new(Vec::new()));
    let late_sink = Arc::clone(&late);
    let late_completions = Arc::new(AtomicUsize::new(0));
    let late_completed = Arc::clone(&late_completions);
    let _late = observable.subscribe_with_completion(
        move |value: bool| late_sink.lock().unwrap().push(value),
        move || {
            late_completed.fetch_add(1, Ordering::SeqCst);
        },
    );

    assert!(late.lock().unwrap().is_empty());
    assert_eq!(late_completions.load(Ordering::SeqCst), 1);
    assert_eq!(*early.lock().unwrap(), vec![true]);
    assert_eq!(*events.lock().unwrap(), vec!["true", "false", "complete"]);
}
