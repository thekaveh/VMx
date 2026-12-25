//! Members registered with an owner (R11), their lifecycle (R13.1 step 4,
//! R13.2 step 4, R13.3 step 3) and their activation (R4.1 step 2, R4.2 c,
//! d): the prototype's `members` file without its effects, and the R11.5
//! case of `fix-r2`, through `vm.reactive()`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::operations::{assert_refused, case};
use super::support::{is_usage, serial, Log};
use crate::reactive::{activate, Reactive};
use crate::tree::{begin_ownership_claim, has_member_owner};
use crate::{
    walk, AggregateVm1, BatchAttachRejectionReason, ComponentVm, CompositeVm, ConstructionStatus,
    Dispatcher, ForwardingComponentVm, GroupVm, HierarchicalVm, ManualDispatcher, Message,
    MessageHub, MessageRecorder, MissingParentPolicy, NullDispatcher, VmNode, VmxError,
};

/// A leaf on `hub` whose hooks log `construct:<name>`, `destruct:<name>` and
/// `dispose:<name>`.
pub(super) fn leaf(name: &'static str, hub: &MessageHub, log: &Log) -> ComponentVm {
    let vm = ComponentVm::with_services(name, hub.clone(), NullDispatcher::new());
    log_hooks(&vm, name, log);
    vm
}

fn log_hooks<M: Clone + PartialEq + Send + 'static, D: Dispatcher>(
    vm: &ComponentVm<M, D>,
    name: &'static str,
    log: &Log,
) {
    vm.on_construct(with!(log => move || {
        log.push(format!("construct:{name}"));
        Ok(())
    }));
    vm.on_destruct(with!(log => move || {
        log.push(format!("destruct:{name}"));
        Ok(())
    }));
    vm.on_dispose(with!(log => move || {
        log.push(format!("dispose:{name}"));
        Ok(())
    }));
}

/// A leaf whose construct hook fails.
fn failing(name: &'static str, hub: &MessageHub, log: &Log) -> ComponentVm {
    let vm = leaf(name, hub, log);
    vm.on_construct(with!(log => move || {
        log.push(format!("construct:{name}"));
        Err(VmxError::Other(format!("{name} construct failed")))
    }));
    vm
}

/// The ids of the members that `owner` registered, in registration order.
pub(super) fn members_of<D: Dispatcher>(owner: &Reactive<D>) -> Vec<usize> {
    let core = owner.core.upgrade().expect("the owner is alive");
    core.with_reactive(|reactive| reactive.members())
        .iter()
        .map(VmNode::id)
        .collect()
}

/// The senders of the `status` messages that `recorder` holds, in order.
fn senders(recorder: &MessageRecorder, status: ConstructionStatus) -> Vec<String> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change) if change.status == status => {
                Some(change.sender_name.to_string())
            }
            _ => None,
        })
        .collect()
}

/// A dispatcher that counts its dispatches and queues them.
#[derive(Clone, Default)]
struct Counting {
    queue: ManualDispatcher,
    count: Arc<AtomicUsize>,
}

impl Dispatcher for Counting {
    fn dispatch(&self, action: Box<dyn FnOnce() + Send>) {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.queue.dispatch(action);
    }

    fn dispatch_background(&self, action: Box<dyn FnOnce() + Send>) {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.queue.dispatch_background(action);
    }
}

// ── Injection and refusals (R11.1 to R11.3) ──────────────────────────────────

#[test]
fn member_with_passes_the_owners_hub_and_dispatcher() {
    // R11.2: the member is built with the owner's hub and dispatcher.
    let _serial = serial();
    let hub = MessageHub::new();
    let dispatcher = Counting::default();
    let owner = ComponentVm::with_services("owner", hub.clone(), dispatcher.clone());
    let member = owner
        .reactive()
        .member_with(|hub, dispatcher| {
            ComponentVm::<()>::builder()
                .name("member")
                .services(hub, dispatcher)
                .background(true)
                .build()
                .unwrap()
        })
        .unwrap();
    assert_eq!(members_of(&owner.reactive()), [member.id()]);
    let recorder = hub.record(64);
    let before = dispatcher.count.load(Ordering::SeqCst);

    owner.construct().unwrap();
    assert!(dispatcher.count.load(Ordering::SeqCst) > before);
    assert_eq!(member.status(), ConstructionStatus::Constructing);
    assert_eq!(owner.status(), ConstructionStatus::Constructing);
    dispatcher.queue.drain();
    assert_eq!(member.status(), ConstructionStatus::Constructed);
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    assert_eq!(
        senders(&recorder, ConstructionStatus::Constructed),
        ["member", "owner"]
    );
}

#[test]
fn member_and_member_with_inside_a_computed_return_the_write_error() {
    // R11.1, R11.2, R5.7: nothing is registered and `create` is not called.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let candidate = ComponentVm::new("candidate");
    let created = Arc::new(AtomicUsize::new(0));
    let observe = with!(owner, created => move || format!(
        "{:?} {}",
        members_of(&owner.reactive()),
        created.load(Ordering::SeqCst)
    ));
    assert_refused([
        case(
            "member",
            with!(owner, candidate => move || Some(owner.reactive().member(&candidate))),
            observe.clone(),
        ),
        case(
            "member_with",
            with!(owner, created => move || {
                let created = created.clone();
                Some(
                    owner
                        .reactive()
                        .member_with(move |hub, dispatcher| {
                            created.fetch_add(1, Ordering::SeqCst);
                            ComponentVm::with_services("made", hub, dispatcher)
                        })
                        .map(drop),
                )
            }),
            observe,
        ),
    ]);
    assert!(!has_member_owner(candidate.id()));
}

#[test]
fn the_owner_itself_is_an_ownership_cycle() {
    // R11.3: the owner, also through a decorator with its identity.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let decorator = ForwardingComponentVm::new(owner.clone());
    assert_eq!(
        owner.reactive().member(&owner),
        Err(VmxError::OwnershipCycle)
    );
    assert_eq!(
        owner.reactive().member(&decorator),
        Err(VmxError::OwnershipCycle)
    );
    assert!(members_of(&owner.reactive()).is_empty());
    assert!(!has_member_owner(owner.id()));
}

#[test]
fn an_owner_of_the_owner_is_an_ownership_cycle() {
    // R11.3: the member's own owner.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    owner.reactive().member(&member).unwrap();
    assert_eq!(
        member.reactive().member(&owner),
        Err(VmxError::OwnershipCycle)
    );
    assert!(members_of(&member.reactive()).is_empty());
    assert!(!has_member_owner(owner.id()));
}

#[test]
fn a_composite_that_contains_the_owner_is_an_ownership_cycle() {
    // R11.3 (#669's reading): a container that holds the owner, through a
    // member owner between them.
    let _serial = serial();
    let composite = CompositeVm::new("composite");
    let owner = ComponentVm::new("owner");
    let inner = ComponentVm::new("inner");
    composite.add(owner.clone()).unwrap();
    owner.reactive().member(&inner).unwrap();
    assert_eq!(
        owner.reactive().member(&composite),
        Err(VmxError::OwnershipCycle)
    );
    assert_eq!(
        inner.reactive().member(&composite),
        Err(VmxError::OwnershipCycle)
    );
    assert_eq!(members_of(&owner.reactive()), [inner.id()]);
    assert!(!has_member_owner(composite.id()));
}

#[test]
fn a_hierarchy_root_above_the_owner_is_an_ownership_cycle() {
    // R11.3: the owner chain steps through hierarchy parents.
    let _serial = serial();
    let root = HierarchicalVm::new("root", 0);
    let middle = HierarchicalVm::new("middle", 1);
    let owner = HierarchicalVm::new("owner", 2);
    root.add_child(middle.clone()).unwrap();
    middle.add_child(owner.clone()).unwrap();
    let member = ComponentVm::new("member");
    owner.reactive().member(&member).unwrap();
    assert_eq!(
        owner.reactive().member(&root),
        Err(VmxError::OwnershipCycle)
    );
    assert_eq!(
        member.reactive().member(&root),
        Err(VmxError::OwnershipCycle)
    );
    assert!(!has_member_owner(root.id()));
    // Another root is no owner of the owner.
    let other = HierarchicalVm::new("other", 3);
    owner.reactive().member(&other).unwrap();
    assert_eq!(members_of(&owner.reactive()), [member.id(), other.id()]);
}

#[test]
fn a_view_model_with_another_owner_is_refused() {
    // R11.3: one owner registry, shared with `own_member` (#1961).
    let _serial = serial();
    let first = ComponentVm::new("first");
    let second = ComponentVm::new("second");
    let member = ComponentVm::new("member");
    let owned = ComponentVm::new("owned");
    first.reactive().member(&member).unwrap();
    first.own_member(&owned).unwrap();
    assert!(is_usage(&second.reactive().member(&member)));
    assert!(is_usage(&second.reactive().member(&owned)));
    assert!(members_of(&second.reactive()).is_empty());
    // The refusal comes before the cycle walk: `member` is also an owner of
    // `nested`.
    let nested = ComponentVm::new("nested");
    member.reactive().member(&nested).unwrap();
    assert!(is_usage(&nested.reactive().member(&member)));
    assert_eq!(members_of(&first.reactive()), [member.id()]);
}

#[test]
fn a_container_child_is_refused() {
    // R11.3: a view-model that has a container parent.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let composite = CompositeVm::new("composite");
    let child = ComponentVm::new("child");
    composite.add(child.clone()).unwrap();
    assert!(is_usage(&owner.reactive().member(&child)));
    assert!(members_of(&owner.reactive()).is_empty());
    assert!(!has_member_owner(child.id()));
}

#[test]
fn a_hierarchy_child_is_refused() {
    // R11.3: a view-model that has a hierarchy parent.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let root = HierarchicalVm::new("root", 0);
    let child = HierarchicalVm::new("child", 1);
    root.add_child(child.clone()).unwrap();
    assert!(is_usage(&owner.reactive().member(&child)));
    assert!(members_of(&owner.reactive()).is_empty());
    assert!(!has_member_owner(child.id()));
}

#[test]
fn a_held_ownership_claim_refuses_the_registration() {
    // R11.3: a container transaction that holds the view-model.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    let claim = begin_ownership_claim(member.id()).unwrap();
    assert_eq!(
        owner.reactive().member(&member),
        Err(VmxError::OwnershipTransactionInProgress)
    );
    drop(claim);
    assert!(members_of(&owner.reactive()).is_empty());
    assert!(!has_member_owner(member.id()));
}

#[test]
fn a_repeat_changes_nothing() {
    // R11.1: also after `own_member` registered it first, which keeps its
    // disposal position.
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let owner = leaf("owner", &hub, &log);
    let member = leaf("member", &hub, &log);
    let owned = leaf("owned", &hub, &log);
    owner.own_member(&owned).unwrap();
    owner.reactive().member(&member).unwrap();
    owner.reactive().member(&member).unwrap();
    owner.reactive().member(&owned).unwrap();
    owner.own_member(&owned).unwrap();
    assert_eq!(members_of(&owner.reactive()), [member.id(), owned.id()]);
    owner.dispose().unwrap();
    assert_eq!(
        log.take(),
        ["dispose:owned", "dispose:member", "dispose:owner"]
    );
}

#[test]
fn a_view_model_whose_disposal_runs_registers_nothing() {
    // R11.4: `v`'s `dispose()` disposes its member `w`, whose hook registers
    // `v` with another owner while `v` is not Disposed yet.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let v = ComponentVm::new("v");
    let w = ComponentVm::new("w");
    v.own_member(&w).unwrap();
    let results = Log::<VmxResultText>::default();
    w.on_dispose(with!(owner, v, results => move || {
        let result = owner.reactive().member(&v);
        results.push(VmxResultText(format!(
            "{:?} {result:?} {:?}",
            v.status(),
            members_of(&owner.reactive())
        )));
        Ok(())
    }));
    v.dispose().unwrap();
    assert_eq!(
        results.take(),
        [VmxResultText("Destructed Ok(()) []".to_string())]
    );
    assert!(members_of(&owner.reactive()).is_empty());
    assert!(!has_member_owner(v.id()));
    assert_eq!(walk(&owner).unwrap().len(), 1);
}

/// A result's text, for a log.
#[derive(Debug, PartialEq)]
struct VmxResultText(String);

// ── Container refusals (R11.3, §5.3) ─────────────────────────────────────────

#[test]
fn a_composite_refuses_a_member() {
    // add, insert, replace and the builder population refuse it before they
    // change anything.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    owner.reactive().member(&member).unwrap();
    let composite = CompositeVm::new("composite");
    assert!(is_usage(&composite.add(member.clone())));
    assert!(is_usage(&composite.insert(0, member.clone())));
    let child = ComponentVm::new("child");
    composite.add(child.clone()).unwrap();
    assert!(is_usage(&composite.replace(0, member.clone())));
    assert_eq!(composite.items(), [child]);

    let populated = CompositeVm::builder()
        .name("populated")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(with!(member => move || vec![member.clone()]))
        .build()
        .unwrap();
    assert!(is_usage(&populated.construct()));
    assert_eq!(populated.len(), 0);
    assert_eq!(member.parent_id(), None);
    assert_eq!(member.status(), ConstructionStatus::Destructed);
    assert_eq!(members_of(&owner.reactive()), [member.id()]);

    // `own_member` registers with the same owner link (ADR-0236 §2.1 rule 2).
    let owned = ComponentVm::new("owned");
    owner.own_member(&owned).unwrap();
    assert!(is_usage(&composite.add(owned.clone())));
    assert_eq!(owned.parent_id(), None);
}

#[test]
fn a_group_refuses_a_member() {
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    owner.reactive().member(&member).unwrap();
    let group = GroupVm::new("group");
    assert!(is_usage(&group.add(member.clone())));
    assert!(is_usage(&group.insert(0, member.clone())));
    let child = ComponentVm::new("child");
    group.add(child.clone()).unwrap();
    assert!(is_usage(&group.replace(0, member.clone())));
    assert_eq!(group.items(), [child]);

    let populated = GroupVm::builder()
        .name("populated")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(with!(member => move || vec![member.clone()]))
        .build()
        .unwrap();
    assert!(is_usage(&populated.construct()));
    assert_eq!(populated.len(), 0);
    assert_eq!(member.parent_id(), None);
    assert_eq!(member.status(), ConstructionStatus::Destructed);
}

#[test]
fn a_hierarchy_refuses_a_member() {
    // add_child and reparent_child refuse it; attach_many reports it as
    // AttachmentFailed.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let root = HierarchicalVm::new("root", 0);
    let node = HierarchicalVm::new("node", 1);
    owner.reactive().member(&node).unwrap();
    assert!(is_usage(&root.add_child(node.clone())));
    assert!(is_usage(&root.reparent_child(&node)));
    let result = root.attach_many(
        vec![node.clone()],
        |item| Ok(item.model()),
        |_| Ok(None),
        MissingParentPolicy::Reject,
    );
    assert!(result.added.is_empty());
    assert_eq!(result.rejections.len(), 1);
    assert_eq!(
        result.rejections[0].reason,
        BatchAttachRejectionReason::AttachmentFailed
    );
    assert!(root.children().is_empty());
    assert!(node.parent().is_none());

    // A children factory that returns it fails the materialization.
    let adopting = HierarchicalVm::with_children_factory(
        "adopting",
        2,
        with!(node => move |_| vec![node.clone()]),
        false,
        MessageHub::new(),
    );
    assert!(is_usage(&adopting.try_children()));
    assert!(!adopting.is_children_materialized());
    assert!(node.parent().is_none());
    assert_eq!(members_of(&owner.reactive()), [node.id()]);
}

#[test]
fn an_aggregate_slot_factory_that_returns_a_member_fails_the_population() {
    // #1961: the population fails, and the member is not disposed.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    owner.reactive().member(&member).unwrap();
    let aggregate = AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(with!(member => move || member.clone()))
        .build()
        .unwrap();
    assert!(aggregate.construct().is_err());
    assert!(aggregate.component_1().is_none());
    assert_eq!(member.status(), ConstructionStatus::Destructed);
    assert_eq!(member.parent_id(), None);
}

// ── Sequences (R13.1 step 4, R13.2 step 4, R13.3 step 3) ─────────────────────

/// An owner with the members `first` and `second`, registered in that order.
fn owner_with_two(hub: &MessageHub, log: &Log) -> (ComponentVm, ComponentVm, ComponentVm) {
    let owner = leaf("owner", hub, log);
    let first = leaf("first", hub, log);
    let second = leaf("second", hub, log);
    owner.reactive().member(&first).unwrap();
    owner.reactive().member(&second).unwrap();
    (owner, first, second)
}

#[test]
fn construct_runs_the_hook_then_the_members_in_order() {
    // R13.1 step 4: each member publishes Constructed before the owner.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let (owner, first, second) = owner_with_two(&hub, &log);
    let recorder = hub.record(64);
    owner.construct().unwrap();
    assert_eq!(
        log.take(),
        ["construct:owner", "construct:first", "construct:second"]
    );
    assert_eq!(
        senders(&recorder, ConstructionStatus::Constructed),
        ["first", "second", "owner"]
    );
    assert!(first.is_constructed() && second.is_constructed());
}

#[test]
fn destruct_runs_the_members_in_reverse_then_the_hook() {
    // R13.2 steps 4 and 5.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let (owner, first, second) = owner_with_two(&hub, &log);
    owner.construct().unwrap();
    log.take();
    let recorder = hub.record(64);
    owner.destruct().unwrap();
    assert_eq!(
        log.take(),
        ["destruct:second", "destruct:first", "destruct:owner"]
    );
    assert_eq!(
        senders(&recorder, ConstructionStatus::Destructed),
        ["second", "first", "owner"]
    );
    assert_eq!(first.status(), ConstructionStatus::Destructed);
    assert_eq!(second.status(), ConstructionStatus::Destructed);
}

#[test]
fn reconstruct_walks_the_members_in_both_phases() {
    // R13.1, R13.2: also the phases of a reconstruct.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let (owner, _first, _second) = owner_with_two(&hub, &log);
    owner.construct().unwrap();
    log.take();
    owner.reconstruct().unwrap();
    assert_eq!(
        log.take(),
        [
            "destruct:second",
            "destruct:first",
            "destruct:owner",
            "construct:owner",
            "construct:first",
            "construct:second"
        ]
    );
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
}

#[test]
fn dispose_takes_the_children_then_the_members_before_the_owner() {
    // R13.3 step 3: a container's children, then its members in
    // registration order, each before the owner publishes Disposed.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let composite = CompositeVm::with_services("composite", hub.clone(), NullDispatcher::new());
    let child = leaf("child", &hub, &log);
    composite.add(child).unwrap();
    let first = leaf("first", &hub, &log);
    let second = leaf("second", &hub, &log);
    composite.reactive().member(&first).unwrap();
    composite.reactive().member(&second).unwrap();
    composite.construct().unwrap();
    assert_eq!(
        log.take(),
        ["construct:child", "construct:first", "construct:second"]
    );
    let recorder = hub.record(64);
    composite.dispose().unwrap();
    assert_eq!(
        log.take(),
        ["dispose:child", "dispose:first", "dispose:second"]
    );
    assert_eq!(
        senders(&recorder, ConstructionStatus::Disposed),
        ["child", "first", "second", "composite"]
    );
    // R11.5: the disposed members left the list.
    assert!(members_of(&composite.reactive()).is_empty());
    assert!(!has_member_owner(first.id()));
}

#[test]
fn a_failing_member_rolls_the_owner_back() {
    // R13.1 step 4, spec/02 §2.5: earlier members stay Constructed.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let owner = leaf("owner", &hub, &log);
    let first = leaf("first", &hub, &log);
    let second = failing("second", &hub, &log);
    owner.reactive().member(&first).unwrap();
    owner.reactive().member(&second).unwrap();
    assert_eq!(
        owner.construct(),
        Err(VmxError::Other("second construct failed".to_string()))
    );
    assert_eq!(owner.status(), ConstructionStatus::Destructed);
    assert_eq!(first.status(), ConstructionStatus::Constructed);
    assert_eq!(second.status(), ConstructionStatus::Destructed);
}

#[test]
fn a_failing_member_destruct_rolls_the_owner_back() {
    // R13.2: the hook does not run, and the owner is Constructed again.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let (owner, first, second) = owner_with_two(&hub, &log);
    owner.construct().unwrap();
    first.on_destruct(|| Err(VmxError::Other("first destruct failed".to_string())));
    log.take();
    assert!(owner.destruct().is_err());
    assert_eq!(log.take(), ["destruct:second"]);
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    assert_eq!(second.status(), ConstructionStatus::Destructed);
}

/// An owner on `hub` with `dispatcher`, whose hooks log, and a background
/// member built with the owner's services.
fn owner_with_background_member(
    hub: &MessageHub,
    dispatcher: &ManualDispatcher,
    owner_background: bool,
    log: &Log,
) -> (
    ComponentVm<(), ManualDispatcher>,
    ComponentVm<(), ManualDispatcher>,
) {
    let owner = ComponentVm::<()>::builder()
        .name("owner")
        .services(hub.clone(), dispatcher.clone())
        .background(owner_background)
        .build()
        .unwrap();
    log_hooks(&owner, "owner", log);
    let member = owner
        .reactive()
        .member_with(|hub, dispatcher| {
            ComponentVm::<()>::builder()
                .name("member")
                .services(hub, dispatcher)
                .background(true)
                .build()
                .unwrap()
        })
        .unwrap();
    log_hooks(&member, "member", log);
    (owner, member)
}

#[test]
fn a_background_member_keeps_the_owner_in_transition() {
    // R13.1 step 4, R13.2 steps 4 and 5: the owner waits for the member; in a
    // destruct its hook runs once the member settled.
    let _serial = serial();
    let (hub, dispatcher, log) = (MessageHub::new(), ManualDispatcher::new(), Log::new());
    let (owner, member) = owner_with_background_member(&hub, &dispatcher, false, &log);
    owner.construct().unwrap();
    assert_eq!(owner.status(), ConstructionStatus::Constructing);
    dispatcher.drain();
    assert_eq!(member.status(), ConstructionStatus::Constructed);
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    assert_eq!(log.take(), ["construct:owner", "construct:member"]);

    owner.destruct().unwrap();
    assert_eq!(owner.status(), ConstructionStatus::Destructing);
    assert_eq!(member.status(), ConstructionStatus::Destructing);
    assert!(log.take().is_empty(), "the hook waits for the member");
    dispatcher.drain();
    assert_eq!(log.take(), ["destruct:member", "destruct:owner"]);
    assert_eq!(member.status(), ConstructionStatus::Destructed);
    assert_eq!(owner.status(), ConstructionStatus::Destructed);
}

#[test]
fn a_stored_destruct_walk_runs_after_the_hook_that_waited_for_a_member() {
    // R13.2 step 5: the walk is the transition's body, so it follows the
    // hook.
    let _serial = serial();
    let (hub, dispatcher, log) = (MessageHub::new(), ManualDispatcher::new(), Log::new());
    let (owner, _member) = owner_with_background_member(&hub, &dispatcher, false, &log);
    let child = leaf("child", &hub, &log);
    owner.on_construct_children(with!(child => move |walk| walk.transition(&child)));
    owner.on_destruct_children(with!(log, child => move |walk| {
        log.push("walk");
        walk.transition(&child)
    }));
    owner.construct().unwrap();
    dispatcher.drain();
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    log.take();
    owner.destruct().unwrap();
    dispatcher.drain();
    assert_eq!(
        log.take(),
        [
            "destruct:member",
            "destruct:owner",
            "walk",
            "destruct:child"
        ]
    );
    assert_eq!(owner.status(), ConstructionStatus::Destructed);
}

#[test]
fn a_background_owner_runs_its_destruct_hook_on_the_background_dispatcher() {
    // R13.2 step 5, spec/11 §4: after the member wait the hook runs on the
    // background dispatcher, not on the foreground that resumed the walk.
    let _serial = serial();
    let (hub, dispatcher, log) = (MessageHub::new(), ManualDispatcher::new(), Log::new());
    let (owner, member) = owner_with_background_member(&hub, &dispatcher, true, &log);
    owner.construct().unwrap();
    dispatcher.drain();
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    log.take();

    owner.destruct().unwrap();
    // The owner's walk, then the member's hook, on the background.
    dispatcher.drain_background();
    dispatcher.drain_background();
    assert_eq!(log.take(), ["destruct:member"]);
    // The member's terminal publication resumes the owner's walk, which
    // hands the hook to the background dispatcher.
    dispatcher.drain_foreground();
    assert_eq!(member.status(), ConstructionStatus::Destructed);
    assert!(log.take().is_empty(), "the hook waits for the background");
    assert_eq!(dispatcher.background_queued_len(), 1);
    dispatcher.drain();
    assert_eq!(log.take(), ["destruct:owner"]);
    assert_eq!(owner.status(), ConstructionStatus::Destructed);
}

#[test]
fn a_background_owner_runs_its_hook_in_its_own_action_when_no_member_waits() {
    // R13.2 steps 4 and 5 on the background dispatcher: the members, the hook
    // and the publication take one background action and one foreground one.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let dispatcher = Counting::default();
    let owner = ComponentVm::<()>::builder()
        .name("owner")
        .services(hub.clone(), dispatcher.clone())
        .background(true)
        .build()
        .unwrap();
    log_hooks(&owner, "owner", &log);
    let member = leaf("member", &hub, &log);
    owner.reactive().member(&member).unwrap();
    owner.construct().unwrap();
    dispatcher.queue.drain();
    log.take();
    let before = dispatcher.count.load(Ordering::SeqCst);
    owner.destruct().unwrap();
    dispatcher.queue.drain();
    assert_eq!(log.take(), ["destruct:member", "destruct:owner"]);
    assert_eq!(owner.status(), ConstructionStatus::Destructed);
    assert_eq!(dispatcher.count.load(Ordering::SeqCst) - before, 2);
}

#[test]
fn a_destruct_hook_that_fails_after_a_member_wait_rolls_the_owner_back() {
    // R13.2: the error reaches `background_errors`, as a child failure after a
    // wait does.
    let _serial = serial();
    let (hub, dispatcher, log) = (MessageHub::new(), ManualDispatcher::new(), Log::new());
    let (owner, _member) = owner_with_background_member(&hub, &dispatcher, false, &log);
    owner.construct().unwrap();
    dispatcher.drain();
    owner.on_destruct(|| Err(VmxError::Other("owner destruct failed".to_string())));
    let errors = Log::new();
    let _subscription = owner
        .background_errors()
        .subscribe(with!(errors => move |error| errors.push(error.to_string())));
    owner.destruct().unwrap();
    dispatcher.drain();
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    assert_eq!(errors.take(), ["owner destruct failed"]);
}

// ── Late registration and removal (R11.4, R11.5) ─────────────────────────────

#[test]
fn late_registration_follows_the_owners_status() {
    // R11.4: Destructed, Constructed, a failing member, and a
    // disposed owner.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let owner = leaf("owner", &hub, &log);
    let waiting = leaf("waiting", &hub, &log);
    owner.reactive().member(&waiting).unwrap();
    assert_eq!(waiting.status(), ConstructionStatus::Destructed);
    owner.construct().unwrap();
    assert_eq!(waiting.status(), ConstructionStatus::Constructed);

    let immediate = leaf("immediate", &hub, &log);
    owner.reactive().member(&immediate).unwrap();
    assert_eq!(immediate.status(), ConstructionStatus::Constructed);

    let broken = failing("broken", &hub, &log);
    assert_eq!(
        owner.reactive().member(&broken),
        Err(VmxError::Other("broken construct failed".to_string()))
    );
    assert_eq!(
        members_of(&owner.reactive()),
        [waiting.id(), immediate.id(), broken.id()]
    );
    log.take();
    owner.dispose().unwrap();
    assert_eq!(broken.status(), ConstructionStatus::Disposed);
    assert_eq!(
        log.take(),
        [
            "dispose:waiting",
            "dispose:immediate",
            "dispose:broken",
            "dispose:owner"
        ]
    );

    let late = leaf("late", &hub, &log);
    owner.reactive().member(&late).unwrap();
    assert_eq!(late.status(), ConstructionStatus::Disposed);
    assert!(!has_member_owner(late.id()));
}

#[test]
fn a_member_registered_in_the_owners_construct_joins_the_walk() {
    // R11.4: from the construct hook (before the walk) and from a member's
    // construct (during the walk).
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let owner = leaf("owner", &hub, &log);
    let early = leaf("early", &hub, &log);
    let nested = leaf("nested", &hub, &log);
    let handle = owner.reactive();
    owner.on_construct(with!(log, early, handle => move || {
        log.push("construct:owner");
        handle.member(&early)
    }));
    early.on_construct(with!(log, nested, handle => move || {
        log.push("construct:early");
        handle.member(&nested)
    }));
    let recorder = hub.record(64);
    owner.construct().unwrap();
    assert_eq!(
        log.take(),
        ["construct:owner", "construct:early", "construct:nested"]
    );
    assert_eq!(
        senders(&recorder, ConstructionStatus::Constructed),
        ["early", "nested", "owner"]
    );
}

#[test]
fn a_member_registered_after_the_walk_constructs_at_once() {
    // R11.4: the owner is still Constructing, but its member walk is over;
    // also when the process had no member yet, so the walk was skipped.
    let _serial = serial();
    for first in [false, true] {
        let (hub, dispatcher, log) = (MessageHub::new(), ManualDispatcher::new(), Log::new());
        let owner = ComponentVm::<()>::builder()
            .name("owner")
            .services(hub.clone(), dispatcher.clone())
            .background(true)
            .build()
            .unwrap();
        let construct = || {
            owner.construct().unwrap();
            // The hook and the walk ran; Constructed is queued on the
            // foreground.
            dispatcher.drain_background();
        };
        if first {
            crate::reactive::as_before_any_member(construct);
        } else {
            construct();
        }
        assert_eq!(owner.status(), ConstructionStatus::Constructing);
        let late = leaf("late", &hub, &log);
        owner.reactive().member(&late).unwrap();
        assert_eq!(late.status(), ConstructionStatus::Constructed, "{first}");
        dispatcher.drain();
        assert_eq!(owner.status(), ConstructionStatus::Constructed);
    }
}

#[test]
fn a_member_registered_in_a_hook_only_reconstruct_constructs_at_once() {
    // R11.4: an owner with no member reconstructs with its hooks only, so
    // its construct phase walks no member.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let owner = leaf("owner", &hub, &log);
    let late = leaf("late", &hub, &log);
    owner.construct().unwrap();
    let handle = owner.reactive();
    owner.on_construct(with!(log, late, handle => move || {
        log.push("construct:owner");
        handle.member(&late)
    }));
    log.take();
    owner.reconstruct().unwrap();
    assert_eq!(
        log.take(),
        ["destruct:owner", "construct:owner", "construct:late"]
    );
    assert_eq!(late.status(), ConstructionStatus::Constructed);
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
}

#[test]
fn a_member_registered_in_a_hook_only_reconstructs_destruct_constructs_in_its_construct() {
    // R11.4, R13.1: the destruct phase registers the member, so the
    // construct phase walks it after the construct hook.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let owner = leaf("owner", &hub, &log);
    let late = leaf("late", &hub, &log);
    owner.construct().unwrap();
    let handle = owner.reactive();
    owner.on_destruct(with!(log, late, handle => move || {
        log.push("destruct:owner");
        handle.member(&late)
    }));
    log.take();
    let recorder = hub.record(64);
    owner.reconstruct().unwrap();
    assert_eq!(
        log.take(),
        ["destruct:owner", "construct:owner", "construct:late"]
    );
    assert_eq!(
        senders(&recorder, ConstructionStatus::Constructed),
        ["late", "owner"]
    );
}

#[test]
fn a_member_registered_by_a_child_of_a_constructing_container_joins_the_walk() {
    // R11.4: the walk follows the container's child steps, so a member that
    // a child's construct hook registers joins it.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let composite = CompositeVm::with_services("composite", hub.clone(), NullDispatcher::new());
    let child = leaf("child", &hub, &log);
    let late = leaf("late", &hub, &log);
    let handle = composite.reactive();
    child.on_construct(with!(log, late, handle => move || {
        log.push("construct:child");
        handle.member(&late)
    }));
    composite.add(child).unwrap();
    let recorder = hub.record(64);
    composite.construct().unwrap();
    assert_eq!(log.take(), ["construct:child", "construct:late"]);
    assert_eq!(
        senders(&recorder, ConstructionStatus::Constructed),
        ["child", "late", "composite"]
    );
}

#[test]
fn a_member_registered_by_a_background_child_joins_the_walk_after_it() {
    // R11.4: the walk waits behind the child, so the member constructs after
    // the child settled.
    let _serial = serial();
    let (hub, dispatcher, log) = (MessageHub::new(), ManualDispatcher::new(), Log::new());
    let composite = CompositeVm::with_services("composite", hub.clone(), dispatcher.clone());
    let child = ComponentVm::<()>::builder()
        .name("child")
        .services(hub.clone(), dispatcher.clone())
        .background(true)
        .build()
        .unwrap();
    let late = leaf("late", &hub, &log);
    let handle = composite.reactive();
    child.on_construct(with!(late, handle => move || handle.member(&late)));
    composite.add(child).unwrap();
    let recorder = hub.record(64);
    composite.construct().unwrap();
    dispatcher.drain();
    assert_eq!(late.status(), ConstructionStatus::Constructed);
    assert_eq!(
        senders(&recorder, ConstructionStatus::Constructed),
        ["child", "late", "composite"]
    );
}

#[test]
fn a_member_disposed_elsewhere_leaves_its_owner() {
    // R11.5: the owner's sequences and walks skip it, and the owner keeps no
    // reference to it.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let (owner, first, second) = owner_with_two(&hub, &log);
    let owned = leaf("owned", &hub, &log);
    owner.own_member(&owned).unwrap();
    first.dispose().unwrap();
    owned.dispose().unwrap();
    assert_eq!(members_of(&owner.reactive()), [second.id()]);
    assert!(!has_member_owner(first.id()));
    // A member that only `own_member` registered keeps its registration
    // (ADR-0236 §2.1 rule 5).
    assert!(has_member_owner(owned.id()));
    let nodes: Vec<usize> = walk(&owner).unwrap().iter().map(|node| node.id()).collect();
    assert_eq!(nodes, [owner.id(), second.id()]);
    log.take();
    owner.construct().unwrap();
    assert_eq!(log.take(), ["construct:owner", "construct:second"]);

    let gone = first.core.downgrade();
    drop(first);
    assert!(gone.upgrade().is_none(), "the owner released the member");
}

#[test]
fn a_disposed_view_model_registers_nothing() {
    // R11.4, R11.5 (fix-r2): it is returned unchanged.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let done = ComponentVm::new("done");
    done.dispose().unwrap();
    owner.reactive().member(&done).unwrap();
    assert!(members_of(&owner.reactive()).is_empty());
    assert!(!has_member_owner(done.id()));
    let nodes: Vec<usize> = walk(&owner).unwrap().iter().map(|node| node.id()).collect();
    assert_eq!(nodes, [owner.id()]);
}

#[test]
fn a_dropped_owner_is_freed_while_its_members_live() {
    // #750: the member list holds the members, and they hold the owner
    // weakly.
    let _serial = serial();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    let nested = ComponentVm::new("nested");
    owner.reactive().member(&member).unwrap();
    member.reactive().member(&nested).unwrap();
    let gone = owner.core.downgrade();
    drop(owner);
    assert!(gone.upgrade().is_none());
    member.construct().unwrap();
    assert_eq!(nested.status(), ConstructionStatus::Constructed);
    // The member has no owner any more, so a container can take it.
    assert!(!has_member_owner(member.id()));
    assert!(has_member_owner(nested.id()));
    CompositeVm::new("composite").add(member).unwrap();
}

#[test]
fn an_owner_dropped_with_its_member_leaves_no_owner_entry() {
    // No later lookup can remove the entry of a member that is gone too.
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("member");
    let member_id = member.id();
    owner.own_member(&member).unwrap();
    assert!(has_member_owner(member_id));
    drop(member);
    drop(owner);
    assert!(!has_member_owner(member_id));
}

// ── Activation (R4.1 step 2, R4.2 c, d) ──────────────────────────────────────

/// Registers on `vm` a computed whose baseline logs `<name>`.
fn baseline_logger<D: Dispatcher>(handle: &Reactive<D>, name: &'static str, log: &Log) {
    let _computed = handle
        .computed(
            "probe",
            with!(log => move || {
                log.push(name);
                0
            }),
        )
        .unwrap();
}

#[test]
fn activation_reaches_the_members_before_the_children() {
    // R4.1 step 2: the members in registration order, then the children,
    // each depth-first, then the owner's own baseline.
    let _serial = serial();
    let log = Log::new();
    let composite = CompositeVm::new("composite");
    let child = ComponentVm::new("child");
    composite.add(child.clone()).unwrap();
    let first = ComponentVm::new("first");
    let second = ComponentVm::new("second");
    let nested = ComponentVm::new("nested");
    composite.reactive().member(&first).unwrap();
    composite.reactive().member(&second).unwrap();
    first.reactive().member(&nested).unwrap();
    for (vm, name) in [
        (&child, "child"),
        (&first, "first"),
        (&second, "second"),
        (&nested, "nested"),
    ] {
        baseline_logger(&vm.reactive(), name, &log);
    }
    baseline_logger(&composite.reactive(), "composite", &log);
    activate(&composite);
    assert_eq!(
        log.take(),
        ["nested", "first", "second", "child", "composite"]
    );
}

#[test]
fn a_member_of_an_activated_owner_activates_at_once() {
    // R4.2 (c), and a hierarchy's cascade reaches its nodes' members (R4.2 d).
    let _serial = serial();
    let log = Log::new();
    let owner = ComponentVm::new("owner");
    activate(&owner);
    let member = ComponentVm::new("member");
    baseline_logger(&member.reactive(), "member", &log);
    owner.reactive().member(&member).unwrap();
    assert_eq!(log.take(), ["member"]);

    let root = HierarchicalVm::new("root", 0);
    let node = HierarchicalVm::new("node", 1);
    root.add_child(node.clone()).unwrap();
    let held = ComponentVm::new("held");
    node.reactive().member(&held).unwrap();
    baseline_logger(&held.reactive(), "held", &log);
    baseline_logger(&node.reactive(), "node", &log);
    activate(&root);
    assert_eq!(log.take(), ["held", "node"]);
}

#[test]
fn a_container_owner_walks_its_members_after_its_children() {
    // R13.1 step 4 after a container's construct walk: the children, then the
    // members; a destruct takes the members before the hook and the
    // children.
    let _serial = serial();
    let (hub, log) = (MessageHub::new(), Log::new());
    let group = GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    group.add(leaf("child", &hub, &log)).unwrap();
    group
        .reactive()
        .member(&leaf("member", &hub, &log))
        .unwrap();
    let recorder = hub.record(64);
    group.construct().unwrap();
    assert_eq!(log.take(), ["construct:child", "construct:member"]);
    assert_eq!(
        senders(&recorder, ConstructionStatus::Constructed),
        ["child", "member", "group"]
    );
    group.destruct().unwrap();
    assert_eq!(log.take(), ["destruct:member", "destruct:child"]);
}
