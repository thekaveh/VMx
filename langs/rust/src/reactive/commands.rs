//! Tracked command predicates and the command helpers (phase 4,
//! crate-private).
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3:
//! R10.1 to R10.10, R6.6 b, R9.2, R5.7 and R16.7 for the command executions,
//! R15.1 and R15.2 for the raise node of every command, R16.4, R16.8, R17 and
//! R19.6; ADR-0235 §2.
//!
//! Each command keeps a [`CommandTracking`], shared by its clones: the kind
//! of its predicate and, with the switch on, the frame that its predicate and
//! its blocked-reason function run in. The frame is made at the first
//! evaluation, or by a helper, which names the owner. The raise node is the
//! native node `can_execute` of the command, in its native-node table
//! (`Natives`). It is made at the first `can_execute()` or `blocked_reason()`
//! call inside a frame, and every send on the command's change hub commits it
//! before the listeners run. A raise entry and a trigger relay capture only
//! the change hub, the raise node's table and the disposal flag, never the
//! command, so neither keeps the command alive (R17.2).
//!
//! With `tracked_predicates_enabled()` false nothing here makes a frame or a
//! node, [`CommandTracking`] and [`PredicateTracking`] are zero-sized, and a
//! gate evaluation is a plain call. #1580 turns the switch on.
//!
//! Locks: each command's slot has its own `Mutex`, a leaf lock that no user
//! code runs under. Frames are per thread (R18.7). A command that two threads
//! evaluate at once keeps the reads of both (`FrameData::overlapped`).

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use super::{
    assert_writable, diagnostics, is_probing, library_operation, lock, refuse_in_frame,
    report_publication_in_frame, tracked_predicates_enabled, untracked, vm_state, vmx_error,
    with_record, Callback, Frame, Natives, NodeOwner, OperationKind, OwnerCore, Reactive,
    RecordKind, VmState,
};
use crate::{
    AsyncRelayCommand, AsyncRelayCommandBuilder, Dispatcher, RelayCommand, RelayCommandBuilder,
    RelayCommandOf, VmxError,
};

/// The native node of every command: the result of `can_execute()`. Every
/// send on the command's change hub commits it (R10.7, R15.1).
pub(crate) const CAN_EXECUTE: &str = "can_execute";

/// Whether the command that a builder builds tracks its predicate (R10.10).
/// It is zero-sized with the switch off.
#[derive(Clone, Copy, Default)]
pub(crate) struct PredicateTracking {
    #[cfg(test)]
    untracked: bool,
}

impl PredicateTracking {
    /// The predicate of a library command: it runs untracked and keeps no
    /// dependency set (R10.10).
    pub(crate) fn untracked() -> Self {
        Self {
            #[cfg(test)]
            untracked: true,
        }
    }

    fn is_untracked(self) -> bool {
        #[cfg(test)]
        return self.untracked;
        #[cfg(not(test))]
        false
    }
}

/// What one command keeps for R10, shared by its clones. It is zero-sized
/// with the switch off.
#[derive(Clone)]
pub(crate) struct CommandTracking {
    /// Limited to the unit tests, where the switch can be on, so that a
    /// command does not grow with it off; #1580 removes the gate with the
    /// switch.
    #[cfg(test)]
    slot: Arc<Mutex<Slot>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The dependency set is the reads of the last evaluation (R10.2).
    Tracked,
    /// The dependency set is the union of the reads of every evaluation since
    /// the last raise: a parameterized command (R10.2).
    Union,
    /// No frame: a library command (R10.10), or a decorator with no extra
    /// predicate (R10.8).
    Untracked,
}

struct Slot {
    /// The command class, which labels a frame that no view-model owns.
    label: &'static str,
    kind: Kind,
    /// The view-model whose disposal drops the raises: a helper's (R9.2).
    owner: Option<Arc<NodeOwner>>,
    frame: Option<Arc<Frame>>,
    /// Set by the disposal: from here the command keeps no frame (R10.9).
    released: bool,
}

impl CommandTracking {
    /// The tracking of a command of class `label`; with `union` its
    /// dependency set is the union of its reads since its last raise (R10.2).
    pub(crate) fn new(label: &'static str, union: bool, predicate: PredicateTracking) -> Self {
        let kind = if predicate.is_untracked() {
            Kind::Untracked
        } else if union {
            Kind::Union
        } else {
            Kind::Tracked
        };
        Self::with_slot(Slot {
            label,
            kind,
            owner: None,
            frame: None,
            released: false,
        })
    }

    fn with_slot(slot: Slot) -> Self {
        #[cfg(test)]
        return Self {
            slot: Arc::new(Mutex::new(slot)),
        };
        #[cfg(not(test))]
        {
            drop(slot);
            Self {}
        }
    }

    /// The slot, with the switch on.
    fn slot(&self) -> Option<&Mutex<Slot>> {
        #[cfg(test)]
        return tracked_predicates_enabled().then_some(&*self.slot);
        #[cfg(not(test))]
        None
    }

    /// From here the predicate runs untracked: `untracked_predicate()` of a
    /// library command (R10.10).
    pub(crate) fn set_untracked(&self) {
        let Some(slot) = self.slot() else {
            return;
        };
        let frame = {
            let mut slot = lock(slot);
            slot.kind = Kind::Untracked;
            slot.frame.take()
        };
        if let Some(frame) = frame {
            frame.forget_sources();
        }
    }

    /// Runs `check`, which evaluates the predicate and then the
    /// blocked-reason function, in the command's frame (R10.2): an
    /// evaluation frame whose reads also count for the running frame. A
    /// frame that a write or a cycle failed reads false and keeps its reads
    /// (R16.4, R16.7, R16.8). `raise` makes the raise of a frame made now.
    /// A library command's check runs untracked and keeps no set (R10.10),
    /// and so does the check of a disposed command. In development a write or
    /// a cycle that made the predicate of a helper's command read false is
    /// reported (R19.6). With the switch off it calls `check`.
    /// `check` must not unwind: a command catches the panic of its functions.
    pub(crate) fn evaluate(
        &self,
        raise: impl FnOnce() -> Callback,
        check: impl FnOnce() -> bool,
    ) -> bool {
        let Some(slot) = self.slot() else {
            return check();
        };
        // R19.1: a probe changes no command. The check runs in a frame of the
        // probe; the command keeps its set and makes no frame.
        let probing = is_probing();
        let frame = {
            let mut guard = lock(slot);
            if guard.released || guard.kind == Kind::Untracked {
                drop(guard);
                // A plain call, so that a panic it catches is not noted on
                // the frame of a predicate that asks this command (R19.6).
                return untracked(|| with_record(RecordKind::Direct, check).0);
            }
            if guard.frame.is_none() && !probing {
                let owner = guard.owner.clone().unwrap_or_else(|| unowned(guard.label));
                guard.frame = Some(Frame::predicate(&owner, guard.kind == Kind::Union, raise()));
            }
            guard.frame.clone().filter(|_| !probing)
        };
        let (admitted, error) = match frame {
            Some(frame) => frame.evaluate_predicate(check),
            None => diagnostics::run_in_probe(RecordKind::Evaluation, check).admission(),
        };
        if let Some(error) = error {
            let owner = lock(slot).owner.clone();
            if let Some(owner) = owner {
                diagnostics::note_predicate_failure(&owner, &error);
            }
        }
        admitted
    }

    /// A helper's command (R10.1): `owner`, the view-model, owns its frame,
    /// so the raises are dropped once that view-model's disposal started
    /// (R9.2). Returns the frame, made now, for the owner's graph release
    /// (R17.1); `None` for a command with no frame.
    fn own(&self, owner: &Arc<NodeOwner>, raise: impl FnOnce() -> Callback) -> Option<Arc<Frame>> {
        let slot = self.slot()?;
        let (frame, replaced) = {
            let mut slot = lock(slot);
            slot.owner = Some(Arc::clone(owner));
            if slot.released || slot.kind == Kind::Untracked {
                return None;
            }
            let frame = Frame::predicate(owner, slot.kind == Kind::Union, raise());
            (Arc::clone(&frame), slot.frame.replace(frame))
        };
        if let Some(replaced) = replaced {
            replaced.forget_sources();
        }
        Some(frame)
    }

    /// The disposal (R10.9): the frame and its dependency set are released,
    /// and from here the command keeps no frame.
    pub(crate) fn release(&self) {
        let Some(slot) = self.slot() else {
            return;
        };
        let frame = {
            let mut slot = lock(slot);
            slot.released = true;
            slot.frame.take()
        };
        if let Some(frame) = frame {
            frame.forget_sources();
        }
    }
}

/// Probes for the unit tests.
#[cfg(test)]
impl CommandTracking {
    /// False for a library command, whose predicate runs untracked
    /// (R10.10), and for a decorator with no extra predicate (R10.8).
    pub(crate) fn is_predicate_tracked(&self) -> bool {
        lock(&self.slot).kind != Kind::Untracked
    }

    /// The number of nodes in the dependency set (R10.2).
    pub(crate) fn dependency_count(&self) -> usize {
        let frame = lock(&self.slot).frame.clone();
        frame.map_or(0, |frame| lock(&frame.data).sources.len())
    }

    /// Whether the command made its frame.
    pub(crate) fn has_frame(&self) -> bool {
        lock(&self.slot).frame.is_some()
    }

    /// A weak handle of the tracking state, for the retention probes (R17.2).
    pub(crate) fn downgrade(&self) -> std::sync::Weak<impl Sized> {
        Arc::downgrade(&self.slot)
    }
}

/// The owner of the frame of a command that no view-model owns: it is never
/// disposed, and it labels the raises with the command class (R9.6).
struct Unowned;

impl OwnerCore for Unowned {
    fn name(&self) -> Option<String> {
        None
    }

    fn is_disposed(&self) -> bool {
        false
    }

    fn announce(&self, _name: Cow<'static, str>) {}
}

fn unowned(label: &'static str) -> Arc<NodeOwner> {
    NodeOwner::new(Unowned, label, cfg!(debug_assertions))
}

/// R10.7: a `can_execute()` or `blocked_reason()` call inside a frame records
/// the raise node of the command whose native-node table is `natives`, so
/// that the frame follows every raise of the command, also those for inputs
/// outside the graph. A command that `disposed` reports disposed records
/// nothing; with the switch off nothing is asked.
pub(crate) fn record_raise(natives: &Natives, disposed: impl FnOnce() -> bool) {
    if tracked_predicates_enabled() && !disposed() {
        natives.track(CAN_EXECUTE);
    }
}

/// One send on a command's change hub, as a library publication: the raise
/// node commits before `send` runs the listeners, and the entries that the
/// listeners queue are delivered after it (R10.7, R15.1, R15.2). Inside an
/// evaluation frame (a computed that raises a command) `send` still
/// delivers, but the raise node is not committed, and when a frame read it
/// the write error goes to the stream-fed route (R16.7); so a computed that
/// raises the command it reads does not evaluate itself again. With the
/// switch off it runs `send`.
pub(crate) fn publish_raise<R>(natives: &Natives, send: impl FnOnce() -> R) -> R {
    if tracked_predicates_enabled() && super::native::in_evaluation() {
        if natives.has(CAN_EXECUTE) {
            report_publication_in_frame(|| "a command's raise".to_string());
        }
        return send();
    }
    natives.publish(&[CAN_EXECUTE], send)
}

/// The final notification of a disposed command (R10.9), sent as
/// [`publish_raise`] sends one. The disposal is not refused inside an
/// evaluation frame (R5.7), so there the commit of the raise node waits until
/// the outermost evaluation returns. The node is then dropped with its edges
/// kept: a commit that settles later still reaches its readers.
pub(crate) fn publish_final_raise(natives: &Natives, send: impl FnOnce()) {
    natives.publish(&[CAN_EXECUTE], send);
    natives.forget(&[CAN_EXECUTE]);
}

/// The disposal of a command (R5.7): it runs untracked and takes effect in
/// every frame, also inside the command's own predicate.
pub(crate) fn disposal<R>(body: impl FnOnce() -> R) -> R {
    library_operation(OperationKind::Call, body)
}

/// A command execution or `cancel` (R5.7, R16.7): inside an evaluation frame,
/// which it marks failed, it returns the write error and `body` does not run;
/// otherwise `body` runs untracked.
pub(crate) fn execution<R>(operation: &str, body: impl FnOnce() -> R) -> Result<R, VmxError> {
    refuse_in_frame(operation).map_err(vmx_error)?;
    Ok(library_operation(OperationKind::Call, body))
}

/// Evaluates the inner command of a `DecoratorCommand`: untracked with the
/// switch on, because the decorator forwards the inner command's raises
/// (R10.8).
pub(crate) fn forwarded<R>(evaluate: impl FnOnce() -> R) -> R {
    if tracked_predicates_enabled() {
        untracked(evaluate)
    } else {
        evaluate()
    }
}

/// The optional predicate of `relay_command_of` (§4.6).
pub(crate) type ParameterPredicate<T> = Box<dyn Fn(&T) -> bool + Send + Sync>;

/// A command that a helper builds and owns (R10.1).
pub(crate) trait OwnedCommand: Clone + Send + 'static {
    /// The command's tracking.
    fn tracking(&self) -> &CommandTracking;
    /// The raise that a settle queues for the command (R10.3).
    fn raiser(&self) -> Callback;
    /// The command's `dispose()`.
    fn dispose_owned(&self);
}

impl<D: Dispatcher> Reactive<D> {
    /// A `RelayCommand` that this view-model builds from `builder` and owns
    /// (R10.1): `dispose()` of the view-model disposes it with the other
    /// `own()` resources (R10.9). Its predicate is tracked (R10.2), and its
    /// raises are dropped once the view-model's disposal started (R9.2). Its
    /// action is no change scope: the action's writes settle as they happen
    /// (R10.6). The call runs untracked. Inside an evaluation frame, which it
    /// marks failed, it returns a disposed command that no view-model owns
    /// (R5.7, R16.7), and a handle whose view-model is gone returns a
    /// disposed command.
    pub(crate) fn relay_command(&self, builder: RelayCommandBuilder) -> RelayCommand {
        self.own_command("relay_command()", || builder.build())
    }

    /// A `RelayCommandOf<T>` with `action` and, when given, the predicate
    /// `can_execute`, owned as [`Self::relay_command`] owns its command. Its
    /// dependency set is the union of the reads of every evaluation since its
    /// last raise (R10.2). It takes no triggers (§4.6), although
    /// `RelayCommandOf::builder` takes them.
    pub(crate) fn relay_command_of<T: Clone + Send + 'static>(
        &self,
        action: impl FnMut(T) + Send + 'static,
        can_execute: Option<ParameterPredicate<T>>,
    ) -> RelayCommandOf<T> {
        self.own_command("relay_command_of()", || {
            let builder = RelayCommandOf::builder().task(action);
            match can_execute {
                Some(predicate) => builder.predicate(predicate),
                None => builder,
            }
            .build()
        })
    }

    /// An `AsyncRelayCommand` that this view-model builds from `builder` and
    /// owns, as [`Self::relay_command`] owns its command.
    pub(crate) fn async_relay_command(
        &self,
        builder: AsyncRelayCommandBuilder,
    ) -> AsyncRelayCommand {
        self.own_command("async_relay_command()", || builder.build())
    }

    /// Builds the command with `build` and registers it with `own()` on the
    /// view-model in the same call (R10.1); a forwarding decorator's handle
    /// is the one of the view-model it wraps (R3.8).
    fn own_command<C: OwnedCommand>(&self, what: &str, build: impl FnOnce() -> C) -> C {
        if assert_writable(what).is_err() {
            let command = build();
            command.dispose_owned();
            return command;
        }
        untracked(|| {
            let command = build();
            let Some(core) = self.core.upgrade() else {
                command.dispose_owned();
                return command;
            };
            let state = tracked_predicates_enabled()
                .then(|| vm_state(&core))
                .flatten();
            if let Some(state) = state {
                if let Some(frame) = command.tracking().own(&state.owner, || command.raiser()) {
                    state.keep_command_frame(&frame);
                }
            }
            let owned = command.clone();
            core.own(move || owned.dispose_owned());
            command
        })
    }
}

impl VmState {
    /// Keeps a helper command's frame, weakly, for the graph release (R10.9,
    /// R17.1); the released entries are dropped here. With native tracking
    /// off there is no graph release, so nothing is kept.
    fn keep_command_frame(&self, frame: &Arc<Frame>) {
        if !super::native_tracking_enabled() {
            return;
        }
        let mut registry = lock(&self.registry);
        registry
            .command_frames
            .retain(|frame| frame.strong_count() > 0);
        registry.command_frames.push(Arc::downgrade(frame));
    }
}
