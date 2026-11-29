//! #1955 — every Rust view-model family exposes the baseline members `own`,
//! `own_member`, `background_errors`, `hub`, `property_changed` and
//! `notify_property_changed`. A leaf that registers a member disposes it
//! before it publishes `Disposed` (spec/02 §7.1 rule 1), and a wrapper
//! forwards its background failures to the caller.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use vmx::{
    AggregateVm1, AggregateVm2, AggregateVm6, AsyncResourceVm, ComponentVm, CompositeVm,
    ConstructionStatus, ForwardingComponentVm, ForwardingCompositeVm, HierarchicalVm,
    ManualDispatcher, Message, MessageHub, NullDispatcher, ReadonlyComponentVm, VmxError,
};

fn disposed_order(recorder: &vmx::MessageRecorder) -> Vec<String> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change)
                if change.status == ConstructionStatus::Disposed =>
            {
                Some(change.sender_name)
            }
            _ => None,
        })
        .collect()
}

fn leaf(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

#[test]
fn readonly_component_disposes_its_member_before_publishing_disposed() {
    let hub = MessageHub::new();
    let owner = ReadonlyComponentVm::new("owner", (), hub.clone(), NullDispatcher::new());
    let member = leaf("member", &hub);
    owner.own_member(&member).unwrap();

    let recorder = hub.record(256);
    owner.dispose().unwrap();

    assert_eq!(disposed_order(&recorder), vec!["member", "owner"]);
    assert_eq!(member.status(), ConstructionStatus::Disposed);
}

#[test]
fn forwarding_component_disposes_its_member_before_publishing_disposed() {
    let hub = MessageHub::new();
    let owner = ForwardingComponentVm::new(leaf("owner", &hub));
    let member = leaf("member", &hub);
    owner.own_member(&member).unwrap();

    let recorder = hub.record(256);
    owner.dispose().unwrap();

    assert_eq!(disposed_order(&recorder), vec!["member", "owner"]);
    assert_eq!(member.status(), ConstructionStatus::Disposed);
}

#[test]
fn forwarding_composite_disposes_its_member_before_publishing_disposed() {
    let hub = MessageHub::new();
    let owner = ForwardingCompositeVm::new(CompositeVm::<ComponentVm>::with_services(
        "owner",
        hub.clone(),
        NullDispatcher::new(),
    ));
    let member = leaf("member", &hub);
    owner.own_member(&member).unwrap();

    let recorder = hub.record(256);
    owner.dispose().unwrap();

    assert_eq!(disposed_order(&recorder), vec!["member", "owner"]);
    assert_eq!(member.status(), ConstructionStatus::Disposed);
}

#[test]
fn async_resource_disposes_its_member_before_publishing_disposed() {
    let hub = MessageHub::new();
    let owner =
        AsyncResourceVm::with_services("owner", hub.clone(), NullDispatcher::new(), |_| Ok(0_u8));
    let member = leaf("member", &hub);
    owner.own_member(&member).unwrap();

    let recorder = hub.record(256);
    owner.dispose().unwrap();

    assert_eq!(disposed_order(&recorder), vec!["member", "owner"]);
    assert_eq!(member.status(), ConstructionStatus::Disposed);
}

#[test]
fn hierarchical_disposes_its_member_before_publishing_disposed() {
    let owner = HierarchicalVm::new("owner", ());
    let hub = owner.hub();
    let member = leaf("member", &hub);
    owner.own_member(&member).unwrap();

    let recorder = hub.record(256);
    owner.dispose().unwrap();

    assert_eq!(disposed_order(&recorder), vec!["member", "owner"]);
    assert_eq!(member.status(), ConstructionStatus::Disposed);
}

#[test]
fn aggregate_1_and_2_run_their_cleanup_once_on_dispose() {
    let hub = MessageHub::new();
    let runs = Arc::new(AtomicUsize::new(0));

    let one = AggregateVm1::new("one", leaf("c1", &hub));
    let counter = Arc::clone(&runs);
    one.own(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    one.dispose().unwrap();
    one.dispose().unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    let two = AggregateVm2::new("two", leaf("c1", &hub), leaf("c2", &hub));
    let counter = Arc::clone(&runs);
    two.own(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    two.dispose().unwrap();
    two.dispose().unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[test]
fn forwarding_component_forwards_background_failures_to_its_caller() {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let failing = ComponentVm::builder()
        .name("failing")
        .model(0)
        .background(true)
        .on_construct(|| Err(VmxError::Other("failed".to_string())))
        .services(hub.clone(), dispatcher.clone())
        .build()
        .unwrap();
    let wrapper = ForwardingComponentVm::new(failing);

    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    let _subscription = wrapper.background_errors().subscribe(move |error| {
        sink.lock().unwrap().push(error);
    });
    wrapper.construct().unwrap();
    dispatcher.drain();

    assert_eq!(
        errors.lock().unwrap().as_slice(),
        &[VmxError::Other("failed".to_string())]
    );
}

#[test]
fn every_family_exposes_the_baseline_members() {
    let hub = MessageHub::new();
    let readonly = ReadonlyComponentVm::new("readonly", (), hub.clone(), NullDispatcher::new());
    let forwarding = ForwardingComponentVm::new(leaf("forwarding", &hub));
    let forwarding_composite = ForwardingCompositeVm::new(
        CompositeVm::<ComponentVm>::with_services("fc", hub.clone(), NullDispatcher::new()),
    );
    let async_resource =
        AsyncResourceVm::with_services("async", hub.clone(), NullDispatcher::new(), |_| Ok(0_u8));
    let hierarchical = HierarchicalVm::new("hierarchical", ());
    let aggregate_1 = AggregateVm1::new("a1", leaf("x", &hub));
    let aggregate_2 = AggregateVm2::new("a2", leaf("x", &hub), leaf("y", &hub));
    let aggregate_6 = AggregateVm6::new(
        "a6",
        leaf("1", &hub),
        leaf("2", &hub),
        leaf("3", &hub),
        leaf("4", &hub),
        leaf("5", &hub),
        leaf("6", &hub),
    );

    let member = leaf("member", &hub);
    readonly.own_member(&member).unwrap();
    forwarding.own_member(&member).unwrap();
    forwarding_composite.own_member(&member).unwrap();
    async_resource.own_member(&member).unwrap();
    hierarchical.own_member(&member).unwrap();
    aggregate_1.own_member(&member).unwrap();
    aggregate_2.own_member(&member).unwrap();
    aggregate_6.own_member(&member).unwrap();

    let _ = readonly.background_errors();
    let _ = forwarding.background_errors();
    let _ = forwarding_composite.background_errors();
    let _ = async_resource.background_errors();
    let _ = hierarchical.background_errors();
    let _ = aggregate_1.background_errors();
    let _ = aggregate_2.background_errors();
    let _ = aggregate_6.background_errors();

    let _ = readonly.hub();
    let _ = forwarding.hub();
    let _ = forwarding_composite.hub();
    let _ = async_resource.hub();
    let _ = aggregate_1.hub();
    let _ = aggregate_2.hub();
    let _ = aggregate_6.hub();

    let _ = readonly.property_changed();
    let _ = forwarding.property_changed();
    let _ = forwarding_composite.property_changed();
    let _ = async_resource.property_changed();
    let _ = hierarchical.property_changed();
    let _ = aggregate_1.property_changed();
    let _ = aggregate_2.property_changed();
    let _ = aggregate_6.property_changed();

    readonly.notify_property_changed("Changed");
    forwarding.notify_property_changed("Changed");
    forwarding_composite.notify_property_changed("Changed");
    async_resource.notify_property_changed("Changed");
    hierarchical.notify_property_changed("Changed");
    aggregate_1.notify_property_changed("Changed");
    aggregate_2.notify_property_changed("Changed");
    aggregate_6.notify_property_changed("Changed");
}
