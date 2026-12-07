//! Lifecycle status and operations.
//!
//! Spec: `spec/02-lifecycle.md`.

use super::{Deserialize, Serialize};
use crate::errors::VmxError;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
/// Lifecycle state of a VMx view model.
pub enum ConstructionStatus {
    #[default]
    /// The view model is inactive and may be constructed.
    Destructed,
    /// Construction is currently running.
    Constructing,
    /// The view model is active.
    Constructed,
    /// Destruction is currently running.
    Destructing,
    /// The view model is terminally disposed.
    Disposed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Lifecycle operations supported by the shared component core.
pub enum LifecycleOperation {
    /// Activate a destructed view model.
    Construct,
    /// Deactivate a constructed view model.
    Destruct,
    /// Enter the terminal disposed state.
    Dispose,
}

impl LifecycleOperation {
    /// The stable operation name that
    /// [`VmxError::InvalidLifecycleTransition`] carries.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Construct => "construct",
            Self::Destruct => "destruct",
            Self::Dispose => "dispose",
        }
    }
}

/// The lifecycle transition error for `operation` attempted from `from`
/// (spec/02 §2.1, ADR-0203).
pub(crate) fn invalid_transition(from: ConstructionStatus, operation: &'static str) -> VmxError {
    VmxError::InvalidLifecycleTransition { from, operation }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
/// The order in which a [`crate::GroupVm`] or [`crate::CompositeVm`] destructs
/// and disposes its children (ADR-0161).
///
/// Construct order is never affected: construction always walks the children
/// from the first index to the last. Disposal stays depth-first in both orders:
/// every child is disposed before the container publishes `Disposed`. When a
/// construct or destruct hook of the container runs on another thread, the
/// container publishes `Disposed` first. It disposes its children after that
/// hook returns (LIFE-015).
pub enum ChildOrder {
    #[default]
    /// Destruct and dispose children from the first index to the last, as
    /// construct does. This is the default.
    Insertion,
    /// Destruct and dispose children from the last index to the first, so a
    /// later child is torn down before the earlier children it depends on.
    Reverse,
}

impl ChildOrder {
    /// Returns `children` in this destruct and dispose order.
    pub(crate) fn arrange<T>(self, mut children: Vec<T>) -> Vec<T> {
        if self == ChildOrder::Reverse {
            children.reverse();
        }
        children
    }
}

/// Continuation run after a node's in-flight lifecycle transition settles.
pub type LifecycleSettleCallback = Box<dyn FnOnce() + Send + 'static>;
