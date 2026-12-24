//! VMx Rust flavor.
//!
//! The Rust flavor mirrors the VMx language-neutral specification while using
//! Rust naming and error handling. Rust has no inheritance, so the class-family
//! hierarchy used by other flavors is represented by cloneable handles,
//! trait-based contracts, and shared lifecycle/message cores.
#![deny(missing_docs)]

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::future::Future;
use std::hash::Hash;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};
use std::task::{Context, Poll};
use std::thread::{self, ThreadId};

#[macro_use]
mod component_family;
mod aggregate_change_stream;
mod async_resource_vm;
mod async_value;
mod node_delegation;
mod observe_property;
mod value_stream;
mod wait_for_graph;
pub use aggregate_change_stream::{
    AggregateChange, AggregateChangeObservable, AggregateChangeReason, AggregateChangeStream,
    AggregateChangeSubscription, AggregateObserveOptions, ObservableMembershipSource,
    ObservablePropertySource,
};
pub use async_resource_vm::{
    AsyncResourceCleanup, AsyncResourceRetention, AsyncResourceState, AsyncResourceStatus,
    AsyncResourceVm,
};
pub use async_value::{AsyncValue, AsyncValuePanic};
pub use observe_property::{
    observe_property, observe_property_with, PropertyValueObservable, PropertyValueSubscription,
};
pub use value_stream::{ReadOnlyValueStream, ValueStream, ValueSubscription};
#[cfg(feature = "test-seams")]
#[doc(hidden)]
pub use wait_for_graph::{container_wait_registered_for_testing, wait_registered_for_testing};

/// Renders the doctests that pin the `test-seams` gate: each seam call
/// compiles with the feature and fails to compile without it.
#[cfg(doctest)]
macro_rules! test_seam_probes {
    ($fence:literal) => {
        #[doc = concat!("```", $fence)]
        #[doc = "let _ = vmx::wait_registered_for_testing(std::thread::current().id());"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let _ = vmx::container_wait_registered_for_testing(std::thread::current().id());"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let group = vmx::GroupVm::<vmx::ComponentVm<i32>>::new(\"probe\");"]
        #[doc = "group.set_last_scan_probe_for_testing(|| {});"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let group = vmx::GroupVm::<vmx::ComponentVm<i32>>::new(\"probe\");"]
        #[doc = "group.set_seal_probe_for_testing(|| {});"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let composite = vmx::CompositeVm::<vmx::ComponentVm<i32>>::new(\"probe\");"]
        #[doc = "composite.set_seal_probe_for_testing(|| {});"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let vm: vmx::ComponentVm = vmx::ComponentVm::new(\"probe\");"]
        #[doc = "let _ = vm.property_changed().subscriber_count_for_testing();"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let _ = vmx::MessageHub::new().subscriber_count_for_testing();"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let list = vmx::ObservableList::<i32>::new(1);"]
        #[doc = "list.set_batch_publish_probe_for_testing(|| {});"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let list = vmx::ObservableList::<i32>::new(1);"]
        #[doc = "list.set_batch_close_probe_for_testing(|| {});"]
        #[doc = "```"]
        pub struct TestSeamProbes;
    };
}
#[cfg(all(doctest, feature = "test-seams"))]
test_seam_probes!("rust");
#[cfg(all(doctest, not(feature = "test-seams")))]
test_seam_probes!("compile_fail");

/// Renders the doctests that pin the `notifications` gate: each
/// notification path resolves with the feature and fails to compile without
/// it, while `ModalVm` resolves in both builds (ADR-0211).
#[cfg(doctest)]
macro_rules! notification_feature_probes {
    ($fence:literal) => {
        #[doc = concat!("```", $fence)]
        #[doc = "let _ = vmx::NotificationHub::new();"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let _ = vmx::NullNotificationHub;"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "fn _probe<H: vmx::NotificationHubApi>() {}"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let _confirm = vmx::make_confirm(vmx::NullNotificationHub, \"ok?\");"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let _ = vmx::NotificationVm::new;"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = concat!("```", $fence)]
        #[doc = "let _ = vmx::ConfirmationVm::new;"]
        #[doc = "```"]
        #[doc = ""]
        #[doc = "```rust"]
        #[doc = "let modal = vmx::ModalVm::new(false);"]
        #[doc = "modal.close(Some(true));"]
        #[doc = "assert_eq!(modal.result(), Some(true));"]
        #[doc = "```"]
        pub struct NotificationFeatureProbes;
    };
}
#[cfg(all(doctest, feature = "notifications"))]
notification_feature_probes!("rust");
#[cfg(all(doctest, not(feature = "notifications")))]
notification_feature_probes!("compile_fail");

/// Version of the compiled Rust package.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Minimum language-neutral VMx specification version implemented by this package.
pub const MIN_SPEC_VERSION: &str = "3.30.0";

mod child_walk;
mod component_core;
mod errors;
mod lifecycle;
mod membership;
mod messages;
// Outside its tests only activation is called yet: the registration helpers
// have no caller until #2131 or a later phase, which removes this attribute.
#[cfg_attr(not(test), allow(dead_code))]
mod reactive;
mod reconcile;
mod selection_inputs;
mod services;
mod sync_support;
mod tree;
pub(crate) use child_walk::{compensate_auto_start, LateStarts, StartAttempt};
pub(crate) use component_core::{ComponentCore, ModelHint};
pub(crate) use errors::{
    finish_with_first_error, finish_with_first_failure, retain_first_error, retain_first_failure,
    rollback_error, FirstFailure,
};
pub use errors::{VmxError, VmxResult};
pub use lifecycle::{ChildOrder, ConstructionStatus, LifecycleOperation, LifecycleSettleCallback};
pub(crate) use membership::{
    attach_child, attach_children, begin_membership_transaction, publish_in_membership_transaction,
    AttachSite, MemberStaging, MembershipDisposeDisposition, MembershipTransactionControl,
    MembershipTransactionGuard, PublicationLease, Slot,
};
pub use messages::{
    CollectionChangeAction, CollectionChangedMessage, ConstructionStatusChangedMessage,
    FormRevertedMessage, Message, MessageHub, MessageRecorder, MessageStream, NullMessageHub,
    PropertyChangedMessage, PropertyChangedStream, PropertyChangedSubscription,
    SubscribeValueOptions, Subscription, TreeStructureChange, TreeStructureChangedMessage,
};
pub use services::{
    DefaultDispatcher, Dispatcher, ImmediateDispatcher, LifecycleErrorStream, ManualDispatcher,
    NullDispatcher,
};
pub(crate) use sync_support::{
    clone_locked, evaluate_command_predicate, lock, next_id, replace_locked, spawn_worker, wait,
    HIERARCHY_TOPOLOGY_GATE,
};
pub(crate) use tree::{
    begin_ownership_claim, begin_parent_transfer, has_member_owner, ownership_claim_active,
    retain_parent_transfer_commit, OwnershipClaim, ParentRegistration, ParentTransfer,
};
pub use tree::{ParentHandle, TreeNode, TreeNodeRef, VmNode};

mod components;
pub use components::{
    ChildTransitions, ComponentVm, ComponentVmBuilder, ComponentVmOptions, ModelChangedCallback,
    ReadonlyComponentVm, ReadonlyComponentVmBuilder, ViewModelType,
};

mod commands;
pub use commands::{
    AsyncRelayCommand, AsyncRelayCommandBuilder, CancellationToken, Command, CommandErrorStream,
    CommandExt, CommandOf, CompositeCommand, ConfirmationDecoratorCommand, ConfirmationExecution,
    DecoratorCommand, RelayCommand, RelayCommandBuilder, RelayCommandOf, RelayCommandOfBuilder,
    NO_HOOK, NO_PREDICATE,
};

mod collections;
pub use collections::{
    EventStream, EventSubscription, ItemAddedEvent, ItemRemovedEvent, ItemReplacedEvent,
    KeyedServicedObservableCollection, ObservableDictionary, ObservableList,
    ObservableMultiDictionary, ReadOnlyObservableList, ServicedObservableCollection,
};

mod composites;
pub use composites::{
    CompositeVm, CompositeVmBuilder, CompositeVmOptions, FilteredCompositeVm, FilteredCursorPolicy,
    KeyedCompositeVm, KeyedRetention, ModeledCompositeVm, ModeledCompositeVmBuilder,
    SelectableVmCollection, VmCollection,
};

mod groups;
pub use groups::{GroupVm, GroupVmBuilder, GroupVmOptions};

mod paged_composition;
pub use paged_composition::PagedComposition;

mod scheduler;
pub use scheduler::{
    DelayedTask, ScheduledAction, Scheduler, SystemScheduler, VirtualTimeScheduler,
};

mod searchable_state;
pub use searchable_state::SearchableState;

mod modeled_crud;
pub use modeled_crud::{ModeledCrudCommands, NO_CONFIRM};

mod derived_property;
pub use derived_property::DerivedProperty;

// The notifications sub-package is opt-out through the default
// `notifications` feature; the core never depends on it (spec/16, ADR-0211).
#[cfg(feature = "notifications")]
mod notifications;
#[cfg(feature = "notifications")]
pub use notifications::{
    make_confirm, Notification, NotificationHub, NotificationHubApi, NotificationReaction,
    NotificationType, NotificationWaiter, NullNotificationHub,
};
mod dialogs;
pub use dialogs::{DialogService, FileFilter, NotificationSeverity, NullDialogService};
mod localization;
pub use localization::{Localizer, NullLocalizer};
mod forms;
pub use forms::{ApprovalSubscription, FormVm, FormVmBuilder};

mod discriminator;
pub use discriminator::DiscriminatorVm;

mod hierarchical;
pub use hierarchical::{
    find, walk, walk_expanded, BatchAttachRejection, BatchAttachRejectionReason, BatchAttachResult,
    HierarchicalVm, HierarchicalVmBuilder, MissingParentPolicy,
};
mod tree_selection;
pub use tree_selection::TreeSelection;

mod change_set;
pub use change_set::{ChangeSet, ChangeSetDiff};

mod selection_set;
pub use selection_set::SelectionSet;

mod choice_state;
pub use choice_state::{ChoiceOption, ChoiceState};

/// Returns the embedded language-neutral lifecycle transition fixture.
///
/// The runtime does not read this text: lifecycle methods decide legality in
/// code, and the `LIFE-011` conformance test checks them against every row.
pub fn lifecycle_transition_fixture() -> &'static str {
    include_str!("fixtures/lifecycle-transitions.json")
}

mod capabilities;
pub use capabilities::{
    Approvable, Cancelable, Closable, Collapsible, Constructable, CurrentDeletable,
    CurrentUpdatable, Deletable, Deselectable, Destructable, Expandable, ExpandableState,
    ExpansionTogglable, FilterPredicate, Filterable, Managable, NewCreatable, Pageable,
    Reconstructable, Savable, Searchable, Selectable, SelectionTogglable, Updatable,
};
mod aggregates;
pub use aggregates::{
    AggregateVm, AggregateVm1, AggregateVm1Builder, AggregateVm2, AggregateVm2Builder,
    AggregateVm3, AggregateVm3Builder, AggregateVm4, AggregateVm4Builder, AggregateVm5,
    AggregateVm5Builder, AggregateVm6, AggregateVm6Builder,
};
mod forwarding;
pub use forwarding::{ForwardingComponentVm, ForwardingCompositeVm};

mod token_paging;
pub use token_paging::TokenPagedComposition;

mod specialized_vms;
pub use specialized_vms::ModalVm;
#[cfg(feature = "notifications")]
mod notification_vms;
#[cfg(feature = "notifications")]
pub use notification_vms::{ConfirmationVm, NotificationVm};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_constructs_and_disposes() {
        let vm = ComponentVm::new("test");
        vm.construct().unwrap();
        assert_eq!(vm.status(), ConstructionStatus::Constructed);
        vm.dispose().unwrap();
        assert_eq!(vm.status(), ConstructionStatus::Disposed);
    }

    #[test]
    fn failed_dispose_hook_still_completes_property_changed() {
        let vm = ComponentVm::new("test");
        let completions = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&completions);
        let _subscription = vm.property_changed().subscribe_with_completion(
            |_| {},
            move || {
                observed.fetch_add(1, Ordering::SeqCst);
            },
        );
        vm.on_dispose(|| Err(VmxError::Other("boom".to_string())));

        assert!(vm.dispose().is_err());

        assert_eq!(vm.status(), ConstructionStatus::Disposed);
        assert_eq!(completions.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn form_dispose_completes_component_property_changed() {
        let form = FormVm::new("form", 1);
        let completions = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&completions);
        let _subscription = form.component.property_changed().subscribe_with_completion(
            |_| {},
            move || {
                observed.fetch_add(1, Ordering::SeqCst);
            },
        );

        form.dispose();

        assert_eq!(completions.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn message_hub_is_hot_and_resilient() {
        let hub = MessageHub::new();
        hub.send(Message::Custom {
            sender_id: 1,
            sender_name: "sender".into(),
            name: "before".to_string(),
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();
        let _sub = hub.subscribe(move |message| lock(&seen_clone).push(message.clone()));
        hub.send(Message::Custom {
            sender_id: 1,
            sender_name: "sender".into(),
            name: "after".to_string(),
        });
        assert_eq!(lock(&seen).len(), 1);
    }
}
