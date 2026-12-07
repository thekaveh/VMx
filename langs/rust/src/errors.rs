//! VMx errors and first-failure helpers.
//!
//! Spec: `spec/02-lifecycle.md` §7 and `spec/03-messages.md` §3.6.

use super::{catch_unwind, resume_unwind, AssertUnwindSafe};
use crate::lifecycle::ConstructionStatus;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
/// Errors produced by VMx lifecycle, ownership, validation, and service contracts.
pub enum VmxError {
    #[error("invalid lifecycle transition from {from:?} via {operation}")]
    /// A lifecycle operation is invalid for the current status (spec/02
    /// §2.1, ADR-0203).
    ///
    /// Every illegal `construct`, `destruct`, or `reconstruct` returns this
    /// variant: from `Disposed` (also once the inline dispose cascade has
    /// started), during another transition (`from` is the transient status,
    /// LIFE-008), and from any other status that does not admit the call.
    InvalidLifecycleTransition {
        /// Status from which the operation was attempted.
        from: ConstructionStatus,
        /// Stable operation name used in the diagnostic: `"construct"`,
        /// `"destruct"`, or `"reconstruct"`.
        operation: &'static str,
    },
    #[error("viewmodel is disposed")]
    /// A non-lifecycle operation targets a disposed view model or a container
    /// whose disposal is pending. An illegal lifecycle call from `Disposed`
    /// returns [`VmxError::InvalidLifecycleTransition`] instead.
    Disposed,
    #[error("component is not a child of this container")]
    /// The supplied component is not a child of the container.
    NonChild,
    #[error("component is already a child of this container")]
    /// The component is already a child of the destination container.
    DuplicateChild,
    #[error("the operation would create an ownership or walk cycle")]
    /// The requested parent assignment, or a child-transition walk that would
    /// wait on itself, would create a cycle.
    OwnershipCycle,
    #[error("component parent state does not match parent membership")]
    /// Parent metadata and parent membership disagree.
    InconsistentParent,
    #[error("component ownership transaction is already in progress")]
    /// A hook attempted to mutate a container before its active membership transaction committed.
    OwnershipTransactionInProgress,
    #[error("component is not current")]
    /// The supplied component is not the current child.
    NotCurrent,
    #[error("builder validation failed: {0}")]
    /// A builder is missing or rejects required configuration.
    BuilderValidation(String),
    #[error("readonly model cannot be changed")]
    /// An operation attempted to replace a read-only model.
    ReadonlyModel,
    #[error("dialog already active")]
    /// A dialog operation was attempted while another is active.
    DialogReentrancy,
    #[error("operation cancelled")]
    /// A cancellable operation observed cancellation.
    Cancelled,
    #[error("invalid argument: {0}")]
    /// An argument violates the operation's contract.
    InvalidArgument(String),
    #[error("{0}")]
    /// An application-defined error message.
    Other(String),
    #[error(
        "lifecycle operation failed: {original}; lifecycle compensation also failed: {compensation}"
    )]
    /// A lifecycle operation whose compensation also failed: a failed add,
    /// insert, replacement or population (spec/06 §4.2, ADR-0218), or a
    /// token-paged load or refresh with auto-construct (ADR-0261). `original`
    /// is the failure that started the rollback, and `compensation` is the
    /// first compensation failure. The text matches Swift's
    /// `ContainerRollbackError` (#2384).
    ContainerRollback {
        /// The failure that started the rollback.
        original: Box<VmxError>,
        /// The first failure of the lifecycle compensation.
        compensation: Box<VmxError>,
    },
}

/// The error of a failed container change: `original`, or
/// [`VmxError::ContainerRollback`] when the compensation also failed
/// (ADR-0218 rule 1).
pub(crate) fn rollback_error(original: VmxError, compensation: Option<VmxError>) -> VmxError {
    match compensation {
        Some(compensation) => VmxError::ContainerRollback {
            original: Box::new(original),
            compensation: Box::new(compensation),
        },
        None => original,
    }
}

/// Result type used by fallible VMx operations.
pub type VmxResult<T> = Result<T, VmxError>;

pub(crate) fn retain_first_error(first: &mut Option<VmxError>, result: VmxResult<()>) {
    if let Err(error) = result {
        if first.is_none() {
            *first = Some(error);
        }
    }
}

pub(crate) fn finish_with_first_error(first: Option<VmxError>) -> VmxResult<()> {
    first.map_or(Ok(()), Err)
}

pub(crate) enum FirstFailure {
    Error(VmxError),
    Panic(Box<dyn std::any::Any + Send>),
}

pub(crate) fn retain_first_failure<F>(first: &mut Option<FirstFailure>, action: F)
where
    F: FnOnce() -> VmxResult<()>,
{
    let outcome = catch_unwind(AssertUnwindSafe(action));
    if first.is_some() {
        return;
    }
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(error)) => *first = Some(FirstFailure::Error(error)),
        Err(payload) => *first = Some(FirstFailure::Panic(payload)),
    }
}

pub(crate) fn finish_with_first_failure(first: Option<FirstFailure>) -> VmxResult<()> {
    match first {
        None => Ok(()),
        Some(FirstFailure::Error(error)) => Err(error),
        Some(FirstFailure::Panic(payload)) => resume_unwind(payload),
    }
}

/// A container's child cascade: disposes its children and returns the first
/// failure. It must not hold the container or its core (#750).
pub(crate) type DisposalCascade = Box<dyn FnOnce() -> Option<FirstFailure> + Send + 'static>;

pub(crate) fn run_disposal_cascade(cascade: DisposalCascade) -> Option<FirstFailure> {
    catch_unwind(AssertUnwindSafe(cascade))
        .unwrap_or_else(|payload| Some(FirstFailure::Panic(payload)))
}
