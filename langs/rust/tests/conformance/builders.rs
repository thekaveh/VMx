use std::sync::{Arc, Mutex};

use vmx::{
    AggregateVm1, AggregateVm2, AggregateVm3, AggregateVm4, AggregateVm5, AggregateVm6, ChildOrder,
    ComponentVm, ComponentVmOptions, CompositeVm, CompositeVmOptions, GroupVm, GroupVmOptions,
    ManualDispatcher, Message, MessageHub, NullDispatcher, RelayCommand, ViewModelType,
};

type Child = ComponentVm<&'static str>;

fn child(name: &'static str) -> Child {
    Child::with_model(name, name, MessageHub::new(), NullDispatcher::new())
}

/// BLD-001 — Setter returns a new builder instance
#[test]
fn setter_returns_new_builder_instance() {
    let b1 = ComponentVm::<&'static str>::builder()
        .model("model")
        .services(MessageHub::new(), NullDispatcher::new());
    let b2 = b1.clone().name("vm");

    // b1 keeps no name; b2 carries the one set on it.
    assert!(matches!(
        b1.build(),
        Err(vmx::VmxError::BuilderValidation(message)) if message.contains("name")
    ));
    assert_eq!(b2.build().unwrap().name(), "vm");
}

/// BLD-002 — Required fields validated on Build
#[test]
fn required_fields_are_validated() {
    let result = ComponentVm::<&'static str>::builder()
        .name("vm")
        .model("model")
        .build();

    // Missing `services(...)`: the diagnostic names the first missing
    // service field (the Rust builder stores hub and dispatcher separately).
    assert!(matches!(
        &result,
        Err(vmx::VmxError::BuilderValidation(message)) if message.contains("hub")
    ));

    let missing_model = ComponentVm::<&'static str>::builder()
        .name("vm")
        .services(MessageHub::new(), NullDispatcher::new())
        .build();
    assert!(matches!(
        &missing_model,
        Err(vmx::VmxError::BuilderValidation(message)) if message.contains("model")
    ));
}

/// BLD-003 — Repeated identical Build calls produce equivalent VMs
#[test]
fn repeated_build_calls_produce_equivalent_distinct_vms() {
    let builder = ComponentVm::<&'static str>::builder()
        .name("vm")
        .hint("hint")
        .model("model")
        .services(MessageHub::new(), NullDispatcher::new());

    let first = builder.clone().build().unwrap();
    let second = builder.build().unwrap();

    assert_eq!(first.name(), second.name());
    assert_eq!(first.hint(), second.hint());
    assert_eq!(first.view_model_type(), second.view_model_type());
    assert_eq!(first.model(), second.model());
    assert_ne!(first.id(), second.id());
}

/// BLD-004 — Field defaults applied when not set
#[test]
fn field_defaults_are_applied() {
    let vm = ComponentVm::<&'static str>::builder()
        .name("vm")
        .model("model")
        .model_hint(|model| format!("modeled:{model}"))
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();

    assert_eq!(vm.hint(), "");
    assert_eq!(vm.parent_id(), None);
    assert_eq!(vm.view_model_type(), ViewModelType::Component);
    assert_eq!(vm.modeled_hint(), "modeled:model");
}

/// BLD-005 — Additive setters retain prior values across repeated calls
///
/// Insertion order of the accumulated triggers is not observable through the
/// Rust public API: `RelayCommandBuilder` keeps its trigger list private and
/// each trigger raises an indistinguishable eligibility change, so only the
/// cumulative count and per-trigger delivery are asserted. The non-additive
/// overwrite clause is pinned through `action`.
#[test]
fn relay_command_trigger_setter_is_additive() {
    // BLD-005 insertion order is not asserted in Rust, pending an owner decision under #1799.
    let trigger_a = MessageHub::new();
    let trigger_b = MessageHub::new();
    let builder = RelayCommand::builder()
        .trigger(trigger_a.clone())
        .trigger(trigger_b.clone());
    assert_eq!(builder.trigger_count(), 2);
    let command = builder.build();
    let hits = Arc::new(Mutex::new(0));
    let seen = hits.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        *seen.lock().unwrap() += 1;
    });

    trigger_a.send(Message::Custom {
        sender_id: 0,
        sender_name: "trigger_a".into(),
        name: "a".to_string(),
    });
    trigger_b.send(Message::Custom {
        sender_id: 0,
        sender_name: "trigger_b".into(),
        name: "b".to_string(),
    });

    assert_eq!(*hits.lock().unwrap(), 2);

    // Non-additive setter: a repeated `action` overwrites the earlier one.
    let calls = Arc::new(Mutex::new(Vec::new()));
    let first = calls.clone();
    let second = calls.clone();
    let overwritten = RelayCommand::builder()
        .action(move || first.lock().unwrap().push("first"))
        .action(move || second.lock().unwrap().push("second"))
        .build();
    overwritten.execute();
    assert_eq!(*calls.lock().unwrap(), vec!["second"]);
}

/// BLD-006 — Common VM options factories match builder semantics
///
/// The partial-service-pair clause is not representable in Rust: the options
/// structs take non-optional `hub` and `dispatcher` fields, so a partial pair
/// cannot be constructed.
#[test]
fn common_options_factories_match_builder_shape() {
    let composite_child = child("a");
    let component = ComponentVm::create(ComponentVmOptions {
        name: Some("component".to_string()),
        hint: Some("hint".to_string()),
        model: Some("model"),
        view_model_type: ViewModelType::Aggregate,
        background: false,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        on_model_changed: None,
    })
    .unwrap();
    let builder_component = ComponentVm::builder()
        .name("component")
        .hint("hint")
        .model("model")
        .view_model_type(ViewModelType::Aggregate)
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let composite = CompositeVm::create(CompositeVmOptions {
        name: Some("composite".to_string()),
        hint: None,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        children: Some(vec![composite_child]),
        auto_construct_on_add: false,
        destruct_order: ChildOrder::Insertion,
    })
    .unwrap();
    let group = GroupVm::create(GroupVmOptions {
        name: Some("group".to_string()),
        hint: None,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        children: Some(vec![child("b")]),
        auto_construct_on_add: false,
        destruct_order: ChildOrder::Insertion,
    })
    .unwrap();

    assert_eq!(component.name(), "component");
    assert_eq!(component.hint(), "hint");
    assert_eq!(component.name(), builder_component.name());
    assert_eq!(component.hint(), builder_component.hint());
    assert_eq!(component.model(), builder_component.model());
    assert_eq!(component.view_model_type(), ViewModelType::Aggregate);
    assert_eq!(
        component.view_model_type(),
        builder_component.view_model_type()
    );
    // The children factory runs on the first construct (spec/06 §1,
    // spec/07 §3, ADR-0204).
    assert_eq!(composite.len(), 0);
    assert_eq!(group.len(), 0);
    composite.construct().unwrap();
    group.construct().unwrap();
    assert_eq!(composite.len(), 1);
    assert_eq!(group.len(), 1);
    assert_eq!(composite.name(), "composite");
    assert_eq!(group.name(), "group");

    // Missing required fields go through the same BuilderValidation path and
    // diagnostic as the fluent builder.
    let options_missing_name = ComponentVm::create(ComponentVmOptions {
        name: None,
        hint: None,
        model: Some("model"),
        view_model_type: ViewModelType::Component,
        background: false,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        on_model_changed: None,
    });
    let builder_missing_name = ComponentVm::<&'static str>::builder()
        .model("model")
        .services(MessageHub::new(), NullDispatcher::new())
        .build();
    match (options_missing_name, builder_missing_name) {
        (
            Err(vmx::VmxError::BuilderValidation(options_message)),
            Err(vmx::VmxError::BuilderValidation(builder_message)),
        ) => {
            assert!(options_message.contains("name"));
            assert_eq!(options_message, builder_message);
        }
        _ => panic!("both paths must fail BuilderValidation for a missing name"),
    }
    let options_missing_model = ComponentVm::<&'static str>::create(ComponentVmOptions {
        name: Some("component".to_string()),
        hint: None,
        model: None,
        view_model_type: ViewModelType::Component,
        background: false,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        on_model_changed: None,
    });
    assert!(matches!(
        &options_missing_model,
        Err(vmx::VmxError::BuilderValidation(message)) if message.contains("model")
    ));
    let composite_missing_name = CompositeVm::<Child>::create(CompositeVmOptions {
        name: None,
        hint: None,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        children: Some(Vec::new()),
        auto_construct_on_add: false,
        destruct_order: ChildOrder::Insertion,
    });
    assert!(matches!(
        &composite_missing_name,
        Err(vmx::VmxError::BuilderValidation(message)) if message.contains("name")
    ));
    let group_missing_children = GroupVm::<Child>::create(GroupVmOptions {
        name: Some("group".to_string()),
        hint: None,
        hub: MessageHub::new(),
        dispatcher: NullDispatcher::new(),
        children: None,
        auto_construct_on_add: false,
        destruct_order: ChildOrder::Insertion,
    });
    assert!(matches!(
        &group_missing_children,
        Err(vmx::VmxError::BuilderValidation(message)) if message.contains("children")
    ));
}

/// The three options constructors take only the required fields (#2562).
#[test]
fn options_new_takes_only_the_required_fields() {
    let component = ComponentVm::create(ComponentVmOptions::new(
        "component",
        "model",
        MessageHub::new(),
    ))
    .unwrap();
    assert_eq!(component.name(), "component");

    let composite = CompositeVm::create(CompositeVmOptions::new(
        "composite",
        vec![child("a")],
        MessageHub::new(),
    ))
    .unwrap();
    assert_eq!(composite.name(), "composite");
    composite.construct().unwrap();
    assert_eq!(composite.len(), 1);

    let group = GroupVm::create(GroupVmOptions::new(
        "group",
        vec![child("b")],
        MessageHub::new(),
    ))
    .unwrap();
    assert_eq!(group.name(), "group");
}

/// The senders of the Destructed messages that `destruct` publishes on `hub`,
/// in publication order (ADR-0161).
fn destruct_walk(hub: &MessageHub, destruct: impl FnOnce()) -> Vec<String> {
    let recorder = hub.record(64);
    destruct();
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change)
                if change.status == vmx::ConstructionStatus::Destructed =>
            {
                Some(change.sender_name.to_string())
            }
            _ => None,
        })
        .collect()
}

fn shared_children(hub: &MessageHub) -> Vec<Child> {
    ["a", "b", "c"]
        .into_iter()
        .map(|name| Child::with_model(name, name, hub.clone(), NullDispatcher::new()))
        .collect()
}

/// BLD-004 — `destruct_order` defaults to `ChildOrder::Insertion`, and the
/// setter returns a builder whose original keeps the default
#[test]
fn destruct_order_defaults_to_insertion_and_setter_is_immutable() {
    assert_eq!(ChildOrder::default(), ChildOrder::Insertion);

    let hub = MessageHub::new();
    let child_hub = hub.clone();
    let base = GroupVm::builder()
        .name("group")
        .services(hub.clone(), NullDispatcher::new())
        .children(move || shared_children(&child_hub));
    let reverse = base
        .clone()
        .destruct_order(ChildOrder::Reverse)
        .build()
        .unwrap();
    reverse.construct().unwrap();
    assert_eq!(
        destruct_walk(&hub, || reverse.destruct().unwrap()),
        ["c", "b", "a", "group"]
    );
    reverse.dispose().unwrap();

    let default_group = base.build().unwrap();
    default_group.construct().unwrap();
    assert_eq!(
        destruct_walk(&hub, || default_group.destruct().unwrap()),
        ["a", "b", "c", "group"]
    );

    let hub = MessageHub::new();
    let child_hub = hub.clone();
    let base = CompositeVm::builder()
        .name("composite")
        .services(hub.clone(), NullDispatcher::new())
        .children(move || shared_children(&child_hub));
    let reverse = base
        .clone()
        .destruct_order(ChildOrder::Reverse)
        .build()
        .unwrap();
    reverse.construct().unwrap();
    assert_eq!(
        destruct_walk(&hub, || reverse.destruct().unwrap()),
        ["c", "b", "a", "composite"]
    );
    reverse.dispose().unwrap();

    let default_composite = base.build().unwrap();
    default_composite.construct().unwrap();
    assert_eq!(
        destruct_walk(&hub, || default_composite.destruct().unwrap()),
        ["a", "b", "c", "composite"]
    );
}

/// BLD-006 — the `destruct_order` options field matches the builder setter
#[test]
fn destruct_order_options_field_matches_builder() {
    let hub = MessageHub::new();
    let group = GroupVm::create(GroupVmOptions {
        name: Some("group".to_string()),
        hint: None,
        hub: hub.clone(),
        dispatcher: NullDispatcher::new(),
        children: Some(shared_children(&hub)),
        auto_construct_on_add: false,
        destruct_order: ChildOrder::Reverse,
    })
    .unwrap();
    group.construct().unwrap();
    assert_eq!(
        destruct_walk(&hub, || group.destruct().unwrap()),
        ["c", "b", "a", "group"]
    );

    let hub = MessageHub::new();
    let composite = CompositeVm::create(CompositeVmOptions {
        name: Some("composite".to_string()),
        hint: None,
        hub: hub.clone(),
        dispatcher: NullDispatcher::new(),
        children: Some(shared_children(&hub)),
        auto_construct_on_add: false,
        destruct_order: ChildOrder::Insertion,
    })
    .unwrap();
    composite.construct().unwrap();
    assert_eq!(
        destruct_walk(&hub, || composite.destruct().unwrap()),
        ["a", "b", "c", "composite"]
    );
}

/// `ModeledCompositeVmBuilder::hint` sets the hint, and the modeled composite
/// exposes its name, hint and identity (spec/10 §4; #1253).
#[test]
fn modeled_composite_builder_sets_hint_and_exposes_name_hint_and_id() {
    let composite = vmx::ModeledCompositeVm::<&'static str, Child>::builder()
        .name("modeled")
        .hint("h")
        .services(MessageHub::new(), NullDispatcher::new())
        .children_models(|| vec!["a"])
        .child_model_to_child_view_model(child)
        .build()
        .unwrap();

    assert_eq!(composite.hint(), "h");
    assert_eq!(composite.name(), "modeled");
    assert_eq!(composite.id(), vmx::VmNode::id(&composite));
}

/// An unset modeled-composite hint is the empty string, the
/// `CompositeVmBuilder` default (spec/10 §4; #1253).
#[test]
fn modeled_composite_builder_defaults_hint_to_empty_string() {
    let composite = vmx::ModeledCompositeVm::<&'static str, Child>::builder()
        .name("modeled")
        .services(MessageHub::new(), NullDispatcher::new())
        .children_models(Vec::new)
        .child_model_to_child_view_model(child)
        .build()
        .unwrap();

    assert_eq!(composite.hint(), "");
}

/// An unmodeled `ComponentVm<()>` needs only `name` and `services`, and so
/// does the read-only builder that wraps it (spec/10 §3; #1253).
#[test]
fn unmodeled_component_builder_requires_only_name_and_services() {
    let vm = ComponentVm::<()>::builder()
        .name("unmodeled")
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();

    assert_eq!(vm.name(), "unmodeled");
    assert_eq!(vm.hint(), "");

    let missing_services = ComponentVm::<()>::builder().name("unmodeled").build();
    assert!(matches!(
        missing_services,
        Err(vmx::VmxError::BuilderValidation(message)) if message.contains("hub")
    ));

    let readonly = vmx::ReadonlyComponentVm::<()>::builder()
        .name("readonly")
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    assert_eq!(readonly.name(), "readonly");
}

fn count() -> Arc<Mutex<usize>> {
    Arc::new(Mutex::new(0))
}

fn counting(count: &Arc<Mutex<usize>>) -> impl FnMut() -> vmx::VmxResult<()> + Send + 'static {
    let count = count.clone();
    move || {
        *count.lock().unwrap() += 1;
        Ok(())
    }
}

#[test]
fn container_builders_install_lifecycle_hooks() {
    let (composite_constructs, composite_destructs) = (count(), count());
    let composite = CompositeVm::builder()
        .name("composite")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(Vec::<Child>::new)
        .on_construct(counting(&composite_constructs))
        .on_destruct(counting(&composite_destructs))
        .build()
        .unwrap();
    composite.construct().unwrap();
    composite.destruct().unwrap();
    assert_eq!(*composite_constructs.lock().unwrap(), 1);
    assert_eq!(*composite_destructs.lock().unwrap(), 1);

    let (modeled_constructs, modeled_destructs) = (count(), count());
    let modeled = vmx::ModeledCompositeVm::builder()
        .name("modeled")
        .services(MessageHub::new(), NullDispatcher::new())
        .children_models(Vec::<i32>::new)
        .child_model_to_child_view_model(|model: i32| {
            ComponentVm::with_model(
                format!("child-{model}"),
                model,
                MessageHub::new(),
                NullDispatcher::new(),
            )
        })
        .on_construct(counting(&modeled_constructs))
        .on_destruct(counting(&modeled_destructs))
        .build()
        .unwrap();
    modeled.construct().unwrap();
    modeled.destruct().unwrap();
    assert_eq!(*modeled_constructs.lock().unwrap(), 1);
    assert_eq!(*modeled_destructs.lock().unwrap(), 1);

    let (group_constructs, group_destructs) = (count(), count());
    let group = GroupVm::builder()
        .name("group")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(Vec::<Child>::new)
        .on_construct(counting(&group_constructs))
        .on_destruct(counting(&group_destructs))
        .build()
        .unwrap();
    group.construct().unwrap();
    group.destruct().unwrap();
    assert_eq!(*group_constructs.lock().unwrap(), 1);
    assert_eq!(*group_destructs.lock().unwrap(), 1);
}

/// `CompositeVmBuilder::services` accepts any `Dispatcher`, and the built
/// composite keeps that dispatcher type (ADR-0206 §1 item 6).
#[test]
fn composite_builder_accepts_any_dispatcher() {
    let composite: CompositeVm<Child, ManualDispatcher> = CompositeVm::<Child>::builder()
        .name("tabs")
        .services(MessageHub::new(), ManualDispatcher::new())
        .children(|| vec![child("a")])
        .build()
        .unwrap();

    assert_eq!(composite.name(), "tabs");
}

/// `GroupVmBuilder::services` accepts any `Dispatcher` (ADR-0206 §1 item 6).
#[test]
fn group_builder_accepts_any_dispatcher() {
    let group: GroupVm<Child, ManualDispatcher> = GroupVm::<Child>::builder()
        .name("actions")
        .services(MessageHub::new(), ManualDispatcher::new())
        .children(|| vec![child("save"), child("delete")])
        .build()
        .unwrap();

    assert_eq!(group.name(), "actions");
}

/// `AggregateVm1Builder::services` accepts any `Dispatcher` (ADR-0206 §1 item 6).
#[test]
fn aggregate_vm1_builder_accepts_any_dispatcher() {
    let aggregate: AggregateVm1<Child, ManualDispatcher> = AggregateVm1::<Child>::builder()
        .name("one")
        .services(MessageHub::new(), ManualDispatcher::new())
        .component_1(|| child("a"))
        .build()
        .unwrap();

    assert_eq!(aggregate.name(), "one");
}

/// `AggregateVm2Builder::services` accepts any `Dispatcher` (ADR-0206 §1 item 6).
#[test]
fn aggregate_vm2_builder_accepts_any_dispatcher() {
    let aggregate: AggregateVm2<Child, Child, ManualDispatcher> =
        AggregateVm2::<Child, Child>::builder()
            .name("two")
            .services(MessageHub::new(), ManualDispatcher::new())
            .component_1(|| child("a"))
            .component_2(|| child("b"))
            .build()
            .unwrap();

    assert_eq!(aggregate.name(), "two");
}

/// `AggregateVm3Builder::services` accepts any `Dispatcher` (ADR-0206 §1 item 6).
#[test]
fn aggregate_vm3_builder_accepts_any_dispatcher() {
    let aggregate: AggregateVm3<Child, Child, Child, ManualDispatcher> =
        AggregateVm3::<Child, Child, Child>::builder()
            .name("three")
            .services(MessageHub::new(), ManualDispatcher::new())
            .component_1(|| child("a"))
            .component_2(|| child("b"))
            .component_3(|| child("c"))
            .build()
            .unwrap();

    assert_eq!(aggregate.name(), "three");
}

/// `AggregateVm4Builder::services` accepts any `Dispatcher` (ADR-0206 §1 item 6).
#[test]
fn aggregate_vm4_builder_accepts_any_dispatcher() {
    let aggregate: AggregateVm4<Child, Child, Child, Child, ManualDispatcher> =
        AggregateVm4::<Child, Child, Child, Child>::builder()
            .name("four")
            .services(MessageHub::new(), ManualDispatcher::new())
            .component_1(|| child("a"))
            .component_2(|| child("b"))
            .component_3(|| child("c"))
            .component_4(|| child("d"))
            .build()
            .unwrap();

    assert_eq!(aggregate.name(), "four");
}

/// `AggregateVm5Builder::services` accepts any `Dispatcher` (ADR-0206 §1 item 6).
#[test]
fn aggregate_vm5_builder_accepts_any_dispatcher() {
    let aggregate: AggregateVm5<Child, Child, Child, Child, Child, ManualDispatcher> =
        AggregateVm5::<Child, Child, Child, Child, Child>::builder()
            .name("five")
            .services(MessageHub::new(), ManualDispatcher::new())
            .component_1(|| child("a"))
            .component_2(|| child("b"))
            .component_3(|| child("c"))
            .component_4(|| child("d"))
            .component_5(|| child("e"))
            .build()
            .unwrap();

    assert_eq!(aggregate.name(), "five");
}

/// `AggregateVm6Builder::services` accepts any `Dispatcher` (ADR-0206 §1 item 6).
#[test]
fn aggregate_vm6_builder_accepts_any_dispatcher() {
    let aggregate: AggregateVm6<Child, Child, Child, Child, Child, Child, ManualDispatcher> =
        AggregateVm6::<Child, Child, Child, Child, Child, Child>::builder()
            .name("six")
            .services(MessageHub::new(), ManualDispatcher::new())
            .component_1(|| child("a"))
            .component_2(|| child("b"))
            .component_3(|| child("c"))
            .component_4(|| child("d"))
            .component_5(|| child("e"))
            .component_6(|| child("f"))
            .build()
            .unwrap();

    assert_eq!(aggregate.name(), "six");
}

/// The composite sample in `docs/content/primitives/viewmodel-families/composite-family.md`
/// compiles with a `ManualDispatcher`. The test checks the chain shape only.
#[test]
fn composite_site_sample_chain_accepts_manual_dispatcher() -> vmx::VmxResult<()> {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let home = child("home");
    let settings = child("settings");

    let tabs = CompositeVm::<Child>::builder()
        .name("tab-bar")
        .services(hub, dispatcher)
        .children(move || vec![home.clone(), settings.clone()])
        .build()?;

    assert_eq!(tabs.name(), "tab-bar");
    Ok(())
}

/// The group sample in `docs/content/primitives/viewmodel-families/group-family.md`
/// compiles with a `ManualDispatcher`. The test checks the chain shape only.
#[test]
fn group_site_sample_chain_accepts_manual_dispatcher() -> vmx::VmxResult<()> {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let save = child("save");
    let delete = child("delete");

    let actions = GroupVm::<Child>::builder()
        .name("actions")
        .services(hub, dispatcher)
        .children(move || vec![save.clone(), delete.clone()])
        .build()?;

    assert_eq!(actions.name(), "actions");
    Ok(())
}

/// The aggregate sample in `docs/content/primitives/viewmodel-families/aggregate-family.md`
/// compiles with a `ManualDispatcher`. The page shows slots 1 and 2 only; `build()`
/// needs all six slot factories, so the test adds slots 3 to 6.
#[test]
fn aggregate_site_sample_chain_accepts_manual_dispatcher() -> vmx::VmxResult<()> {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let notebooks = child("notebooks");
    let notes = child("notes");

    let workspace = AggregateVm6::<Child, Child, Child, Child, Child, Child>::builder()
        .name("workspace")
        .services(hub, dispatcher)
        .component_1(move || notebooks.clone())
        .component_2(move || notes.clone())
        .component_3(|| child("c"))
        .component_4(|| child("d"))
        .component_5(|| child("e"))
        .component_6(|| child("f"))
        .build()?;

    assert_eq!(workspace.name(), "workspace");
    Ok(())
}
