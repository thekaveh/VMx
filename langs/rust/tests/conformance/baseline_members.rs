//! #1955 — every Rust view-model family exposes the baseline members `own`,
//! `own_member`, `background_errors`, `hub`, `property_changed` and
//! `notify_property_changed`. A leaf that registers a member disposes it
//! before it publishes `Disposed` (spec/02 §7.1 rule 2, publication), and a
//! wrapper forwards its background failures to the caller.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use vmx::{
    AggregateVm1, AggregateVm2, AggregateVm3, AggregateVm4, AggregateVm5, AggregateVm6,
    AsyncResourceVm, ComponentVm, CompositeVm, ConstructionStatus, ForwardingComponentVm,
    ForwardingCompositeVm, GroupVm, HierarchicalVm, ManualDispatcher, Message, MessageHub,
    ModeledCompositeVm, NullDispatcher, ReadonlyComponentVm, VmxError,
};

fn disposed_order(recorder: &vmx::MessageRecorder) -> Vec<String> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change)
                if change.status == ConstructionStatus::Disposed =>
            {
                Some(change.sender_name.to_string())
            }
            _ => None,
        })
        .collect()
}

fn leaf(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

/// Calls each of the six baseline members on `$vm`, and registers `$member`.
macro_rules! exercise_baseline {
    ($vm:expr, $member:expr) => {{
        let vm = &$vm;
        vm.own(|| {});
        vm.own_member(&$member).unwrap();
        let _ = vm.background_errors();
        let _ = vm.hub();
        let _ = vm.property_changed();
        vm.notify_property_changed("Changed");
    }};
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

/// All fifteen family types, the nine view-model families and the six
/// aggregate arities, expose each baseline member. Each one registers its
/// own member, so a missing member fails to compile.
#[test]
fn every_family_exposes_the_baseline_members() {
    let hub = MessageHub::new();

    exercise_baseline!(leaf("component", &hub), leaf("member", &hub));
    exercise_baseline!(
        ReadonlyComponentVm::new("readonly", (), hub.clone(), NullDispatcher::new()),
        leaf("member", &hub)
    );
    exercise_baseline!(
        ForwardingComponentVm::new(leaf("forwarding", &hub)),
        leaf("member", &hub)
    );
    exercise_baseline!(
        ForwardingCompositeVm::new(CompositeVm::<ComponentVm>::with_services(
            "forwarding-composite",
            hub.clone(),
            NullDispatcher::new(),
        )),
        leaf("member", &hub)
    );
    exercise_baseline!(
        CompositeVm::<ComponentVm>::with_services("composite", hub.clone(), NullDispatcher::new()),
        leaf("member", &hub)
    );
    exercise_baseline!(
        ModeledCompositeVm::<u8, ComponentVm>::new(
            "modeled",
            hub.clone(),
            NullDispatcher::new(),
            Vec::new,
            |_| ComponentVm::new("unused"),
        ),
        leaf("member", &hub)
    );
    exercise_baseline!(
        GroupVm::<ComponentVm>::with_services("group", hub.clone(), NullDispatcher::new()),
        leaf("member", &hub)
    );
    exercise_baseline!(
        AsyncResourceVm::with_services("async", hub.clone(), NullDispatcher::new(), |_| Ok(0_u8)),
        leaf("member", &hub)
    );
    exercise_baseline!(
        HierarchicalVm::new("hierarchical", ()),
        leaf("member", &hub)
    );
    exercise_baseline!(
        AggregateVm1::new("a1", leaf("x", &hub)),
        leaf("member", &hub)
    );
    exercise_baseline!(
        AggregateVm2::new("a2", leaf("x", &hub), leaf("y", &hub)),
        leaf("member", &hub)
    );
    exercise_baseline!(
        AggregateVm3::new("a3", leaf("1", &hub), leaf("2", &hub), leaf("3", &hub),),
        leaf("member", &hub)
    );
    exercise_baseline!(
        AggregateVm4::new(
            "a4",
            leaf("1", &hub),
            leaf("2", &hub),
            leaf("3", &hub),
            leaf("4", &hub),
        ),
        leaf("member", &hub)
    );
    exercise_baseline!(
        AggregateVm5::new(
            "a5",
            leaf("1", &hub),
            leaf("2", &hub),
            leaf("3", &hub),
            leaf("4", &hub),
            leaf("5", &hub),
        ),
        leaf("member", &hub)
    );
    exercise_baseline!(
        AggregateVm6::new(
            "a6",
            leaf("1", &hub),
            leaf("2", &hub),
            leaf("3", &hub),
            leaf("4", &hub),
            leaf("5", &hub),
            leaf("6", &hub),
        ),
        leaf("member", &hub)
    );
}
