//! Synchronous and asynchronous commands, builders, and decorators.
//!
//! Spec: `spec/04-commands.md`.

use super::{
    catch_unwind, evaluate_command_predicate, lock, resume_unwind, spawn_worker, thread, Arc,
    AssertUnwindSafe, AsyncValue, AtomicBool, AtomicU64, Context, Future, Message, MessageHub,
    Mutex, NullMessageHub, OnceLock, Ordering, Pin, Poll, Subscription, ThreadId, ValueStream,
    ValueSubscription, VmxError, VmxResult, Weak,
};
use crate::async_value::SettledContinuations;
use crate::reactive::{
    execution, forwarded, note_caught_predicate, publish_raise, record_raise, Callback,
    CommandTracking, Natives, OwnedCommand, PredicateTracking, ReadSource, CAN_EXECUTE,
};
use crate::wait_for_graph::{waits, Resource};
use crate::MessageStream;

/// The native node of [`AsyncRelayCommand`] (R10.5, R15.1).
const IS_EXECUTING: &str = "is_executing";

/// A parameterless action with queryable execution eligibility.
pub trait Command: Send + Sync {
    /// Reports whether execution is currently permitted.
    fn can_execute(&self) -> bool;
    /// Executes the command when its implementation admits the call.
    fn execute(&self);
    /// Returns the hub that announces eligibility changes.
    fn can_execute_changed(&self) -> MessageStream {
        NullMessageHub::hub().into()
    }

    /// Returns why execution is blocked, or `None` when no reason applies.
    ///
    /// A non-`None` reason means [`can_execute`](Self::can_execute) is `false`.
    /// A `None` reason says nothing, so a command that returns `None` may still
    /// refuse execution. The default is `None`. A relay or async command returns
    /// the text its reason function reports, and `None` once it is disposed or
    /// in flight (spec `04-commands.md` §5.1, ADR-0330). The wrappers of §8
    /// forward the reason of their inner commands (ADR-0331).
    ///
    /// ```
    /// use std::sync::Arc;
    /// use vmx::{Command, RelayCommand};
    ///
    /// let command: Arc<dyn Command> =
    ///     Arc::new(RelayCommand::noop().with_blocked_reason(|| Some("busy".to_string())));
    /// assert!(!command.can_execute());
    /// assert_eq!(command.blocked_reason().as_deref(), Some("busy"));
    /// ```
    fn blocked_reason(&self) -> Option<String> {
        None
    }

    /// Returns this command's awaitable entry point, or `None` for a
    /// synchronous command.
    ///
    /// Calling the returned closure makes one execution attempt through the
    /// command's awaitable path and returns an [`AsyncValue`] that settles
    /// when that attempt completes, not when it starts: with `Ok(())`, with
    /// the operation's [`VmxError`], or as panicked with the original panic
    /// payload. An attempt the command does not admit, because it is busy,
    /// disabled, or disposed, settles `Ok(())` at once. As with any awaited
    /// call, a failure is returned to the caller and is not published on the
    /// command's error stream.
    ///
    /// The default is `None`. [`AsyncRelayCommand`] and
    /// [`ConfirmationDecoratorCommand`] return an entry point, and a
    /// confirmation decorator uses it to await an asynchronous inner command
    /// (spec `04-commands.md` §8.3.2, ADR-0145). An `Arc<T>` forwards to `T`.
    ///
    /// ```
    /// use vmx::{AsyncRelayCommand, AsyncValue, Command, CommandExt, RelayCommand, VmxError};
    ///
    /// let save = AsyncRelayCommand::new(|_token| Err(VmxError::Other("offline".into())));
    /// let start = save.as_async().expect("an async command has an entry point");
    /// assert_eq!(start().wait(), Err(VmxError::Other("offline".into())));
    ///
    /// // A confirmation decorator is asynchronous too, and awaits its inner.
    /// let confirmed = save.confirm(|| AsyncValue::ready(true));
    /// let start = confirmed.as_async().expect("a confirmation has an entry point");
    /// assert_eq!(start().wait(), Err(VmxError::Other("offline".into())));
    ///
    /// assert!(RelayCommand::noop().as_async().is_none());
    /// ```
    fn as_async(&self) -> Option<Box<dyn FnOnce() -> AsyncValue<VmxResult<()>> + Send>> {
        None
    }
}

/// Shared commands are commands: an `Arc<T>` delegates to `T`.
///
/// This lets a command that is not `Clone`, or a `dyn Command` trait object,
/// use [`CommandExt`] through an `Arc` without implementing `Clone` itself.
impl<T: Command + ?Sized> Command for Arc<T> {
    fn can_execute(&self) -> bool {
        (**self).can_execute()
    }

    fn execute(&self) {
        (**self).execute();
    }

    fn can_execute_changed(&self) -> MessageStream {
        (**self).can_execute_changed()
    }

    fn as_async(&self) -> Option<Box<dyn FnOnce() -> AsyncValue<VmxResult<()>> + Send>> {
        (**self).as_async()
    }

    fn blocked_reason(&self) -> Option<String> {
        (**self).blocked_reason()
    }
}

/// An absent `wrap_with` pre- or post-action, usable where `None` would need a
/// type annotation.
pub const NO_HOOK: Option<fn()> = None;

/// An absent `wrap_with` predicate, usable where `None` would need a type
/// annotation.
pub const NO_PREDICATE: Option<fn() -> bool> = None;

/// Fluent composition helpers for every cloneable command (spec §9, ADR-0027).
///
/// The trait is implemented for every `Command + Clone + 'static`, so the
/// command a helper returns chains further. Each helper moves the receiver
/// into the returned wrapper; clones of VMx commands share their state, so
/// keep a clone to keep using the receiver directly. Wrap a command that is
/// not `Clone` in an [`Arc`] to use the helpers. Import the trait with
/// `use vmx::CommandExt;`; `RelayCommand` also keeps the same methods as
/// inherent methods, so existing calls need no import.
///
/// ```
/// use std::sync::{Arc, Mutex};
/// use vmx::{AsyncValue, Command, CommandExt, RelayCommand, NO_HOOK};
///
/// let log = Arc::new(Mutex::new(Vec::new()));
/// let save = RelayCommand::new({
///     let log = log.clone();
///     move || log.lock().unwrap().push("save")
/// });
/// let audit = RelayCommand::new({
///     let log = log.clone();
///     move || log.lock().unwrap().push("audit")
/// });
/// let decision = AsyncValue::pending();
/// let command = save
///     .confirm({
///         let decision = decision.clone();
///         move || decision.clone()
///     })
///     .wrap_with(Some(|| true), NO_HOOK, NO_HOOK)
///     .succeed_with(audit);
///
/// command.execute();
/// // A confirmed command never runs inside `execute()`; it runs when the
/// // confirmation settles, here on this thread.
/// assert_eq!(*log.lock().unwrap(), vec!["audit"]);
/// decision.resolve(true);
/// assert_eq!(*log.lock().unwrap(), vec!["audit", "save"]);
/// ```
pub trait CommandExt: Command + Clone + Sized + 'static {
    /// Wraps the command with an asynchronous confirmation gate.
    fn confirm<F>(self, confirm: F) -> ConfirmationDecoratorCommand<Self>
    where
        F: Fn() -> AsyncValue<bool> + Send + Sync + 'static,
    {
        ConfirmationDecoratorCommand::new(self, confirm)
    }

    /// Returns a composite that runs `other` before this command.
    fn precede_with<C: Command + Clone + 'static>(self, other: C) -> CompositeCommand {
        CompositeCommand::new(vec![Arc::new(other), Arc::new(self)])
    }

    /// Returns a composite that runs `other` after this command.
    fn succeed_with<C: Command + Clone + 'static>(self, other: C) -> CompositeCommand {
        CompositeCommand::new(vec![Arc::new(self), Arc::new(other)])
    }

    /// Wraps this command with optional predicate, pre-, and post-actions.
    ///
    /// Pass [`NO_PREDICATE`] or [`NO_HOOK`] for an absent argument.
    fn wrap_with<FPre, FPost, FPred>(
        self,
        predicate: Option<FPred>,
        pre: Option<FPre>,
        post: Option<FPost>,
    ) -> DecoratorCommand<Self>
    where
        FPre: Fn() + Send + Sync + 'static,
        FPost: Fn() + Send + Sync + 'static,
        FPred: Fn() -> bool + Send + Sync + 'static,
    {
        DecoratorCommand::new(self, predicate, pre, post)
    }
}

impl<C: Command + Clone + 'static> CommandExt for C {}

/// A parameterized action with parameter-sensitive execution eligibility.
pub trait CommandOf<T>: Send + Sync {
    /// Reports whether execution is permitted for `parameter`.
    fn can_execute(&self, parameter: &T) -> bool;
    /// Executes the command with `parameter` when admitted.
    fn execute(&self, parameter: T);
    /// Returns the hub that announces eligibility changes.
    fn can_execute_changed(&self) -> MessageStream {
        NullMessageHub::hub().into()
    }
    /// Returns why execution is blocked for `parameter`, or `None` when no
    /// reason applies. The reason function receives the same parameter as the
    /// predicate. The default is `None`; see [`Command::blocked_reason`].
    fn blocked_reason(&self, _parameter: &T) -> Option<String> {
        None
    }
}

/// How a relay command runs an admitted execution.
///
/// The other flavors hold no lock while a relay command's action runs, so an
/// `execute` made from inside the action evaluates `can_execute` and, when
/// admitted, runs at once (spec `04-commands.md` §3). A shared `Fn` action
/// does the same here. Rust cannot call an `FnMut` action again while it is
/// running, so an exclusive action defers such a call instead of blocking its
/// own thread (see [`ExclusiveAction`]).
enum RelayAction<P> {
    /// Runs with no lock held, so nested and concurrent executions run at once.
    Shared(Arc<dyn Fn(P) + Send + Sync + 'static>),
    /// Runs on one thread at a time.
    Exclusive(Arc<ExclusiveAction<P>>),
}

impl<P> Clone for RelayAction<P> {
    fn clone(&self) -> Self {
        match self {
            Self::Shared(action) => Self::Shared(Arc::clone(action)),
            Self::Exclusive(action) => Self::Exclusive(Arc::clone(action)),
        }
    }
}

impl<P> RelayAction<P> {
    fn shared<F>(action: F) -> Self
    where
        F: Fn(P) + Send + Sync + 'static,
    {
        Self::Shared(Arc::new(action))
    }

    fn exclusive<F>(action: F) -> Self
    where
        F: FnMut(P) + Send + 'static,
    {
        Self::Exclusive(Arc::new(ExclusiveAction {
            body: Mutex::new(Box::new(action)),
            turn: Mutex::new(ExclusiveTurn {
                owner: None,
                deferred: Vec::new(),
            }),
        }))
    }

    /// Runs an execution that `can_execute` admitted. `disposed` is the
    /// calling command's disposal flag.
    fn execute(&self, parameter: P, disposed: &Arc<Mutex<bool>>) {
        match self {
            Self::Shared(action) => action(parameter),
            Self::Exclusive(action) => action.execute(parameter, disposed),
        }
    }
}

/// An `FnMut` relay action, which runs on one thread at a time.
///
/// An admitted execution from another thread waits until the action is free.
/// One made on the thread that is running the action, from the action or from
/// an observer it notifies, cannot wait for it without deadlocking, and cannot
/// run inline because the action is already borrowed. It is deferred: it runs
/// after the running action returns, before the outermost `execute` returns.
/// Deferred executions start in the order inline recursion would start them.
/// An execution that waited, for either reason, does not run once its own
/// command is disposed; commands built from clones of one builder share the
/// action but not the disposal state (#739).
struct ExclusiveAction<P> {
    body: Mutex<Box<dyn FnMut(P) + Send + 'static>>,
    turn: Mutex<ExclusiveTurn<P>>,
}

/// The thread running an [`ExclusiveAction`], and the executions it deferred,
/// each with its own command's disposal flag.
struct ExclusiveTurn<P> {
    owner: Option<ThreadId>,
    deferred: Vec<(P, Arc<Mutex<bool>>)>,
}

impl<P> ExclusiveAction<P> {
    fn execute(&self, parameter: P, disposed: &Arc<Mutex<bool>>) {
        let current = thread::current().id();
        {
            let mut turn = lock(&self.turn);
            if turn.owner == Some(current) {
                // This thread is running the action further up its stack.
                turn.deferred.push((parameter, Arc::clone(disposed)));
                return;
            }
        }
        // A stack, so nested executions start in inline-recursion order.
        let mut pending = vec![(parameter, Arc::clone(disposed))];
        while let Some((parameter, disposed)) = pending.pop() {
            let mut body = lock(&self.body);
            if *lock(&disposed) {
                // Disposal of the execution's own command is final: it does
                // not run, but executions of other commands still do.
                continue;
            }
            let run = ExclusiveRun::claim(&self.turn, current);
            body(parameter);
            let deferred = run.end();
            drop(body);
            pending.extend(deferred.into_iter().rev());
        }
    }
}

/// Marks the current thread as running an [`ExclusiveAction`] while its body
/// lock is held. If the action panics, dropping the mark clears it and
/// discards the executions deferred during the run.
struct ExclusiveRun<'a, P> {
    turn: Option<&'a Mutex<ExclusiveTurn<P>>>,
}

impl<'a, P> ExclusiveRun<'a, P> {
    fn claim(turn: &'a Mutex<ExclusiveTurn<P>>, owner: ThreadId) -> Self {
        lock(turn).owner = Some(owner);
        Self { turn: Some(turn) }
    }

    /// Ends the run and returns the executions deferred during it.
    fn end(mut self) -> Vec<(P, Arc<Mutex<bool>>)> {
        self.turn.take().map(Self::release).unwrap_or_default()
    }

    fn release(turn: &Mutex<ExclusiveTurn<P>>) -> Vec<(P, Arc<Mutex<bool>>)> {
        let mut turn = lock(turn);
        turn.owner = None;
        std::mem::take(&mut turn.deferred)
    }
}

impl<P> Drop for ExclusiveRun<'_, P> {
    fn drop(&mut self) {
        if let Some(turn) = self.turn.take() {
            drop(Self::release(turn));
        }
    }
}

type CommandPredicate = Arc<dyn Fn() -> bool + Send + Sync + 'static>;
/// The reason function of a relay or async command with no parameter.
type CommandBlockedReason = Arc<dyn Fn() -> Option<String> + Send + Sync + 'static>;
/// A message filter for a trigger step added with `trigger_when`.
type TriggerFilter = Arc<dyn Fn(&Message) -> bool + Send + Sync + 'static>;

/// Evaluates the predicate of a gate: a panicking one blocks the command, as
/// in `evaluate_command_predicate`. The frame that it runs in keeps the error
/// for the development report (R19.6).
fn predicate_admits(predicate: impl FnOnce() -> bool) -> bool {
    catch_unwind(AssertUnwindSafe(predicate)).unwrap_or_else(|payload| {
        note_caught_predicate(&*payload);
        false
    })
}

/// Reports whether a reason function admits execution: it reports no reason
/// and does not panic. A panicking reason blocks the command, as a panicking
/// predicate does.
fn reason_admits(reason: impl FnOnce() -> Option<String>) -> bool {
    predicate_admits(|| reason().is_none())
}

/// Returns the reason a reason function reports for `blocked_reason`. A
/// panicking function reports none.
fn reason_text(reason: impl FnOnce() -> Option<String>) -> Option<String> {
    catch_unwind(AssertUnwindSafe(reason)).unwrap_or_default()
}

/// The predicate and the blocked-reason function of a parameterless relay or
/// async command. A command holds one thin pointer to a shared gate, and the
/// gate holds both functions. Two inline fat pointers would add 16 bytes to
/// every command, which can trip `clippy::large_enum_variant` in an enum that
/// holds one.
#[derive(Clone, Default)]
struct CommandGate {
    predicate: Option<CommandPredicate>,
    reason: Option<CommandBlockedReason>,
}

impl CommandGate {
    /// Reports whether the gate admits execution. The reason runs only when the
    /// predicate admits (blocked-reason rule 2), and a panic in either function
    /// blocks the command.
    fn admits(&self) -> bool {
        self.predicate
            .as_ref()
            .map(|predicate| predicate_admits(|| predicate()))
            .unwrap_or(true)
            && self
                .reason
                .as_ref()
                .map(|reason| reason_admits(|| reason()))
                .unwrap_or(true)
    }

    /// Returns the shared gate for `predicate` and `reason`, or `None` when
    /// neither is set.
    fn shared(
        predicate: Option<CommandPredicate>,
        reason: Option<CommandBlockedReason>,
    ) -> Option<Arc<Self>> {
        (predicate.is_some() || reason.is_some()).then(|| Arc::new(Self { predicate, reason }))
    }
}

/// The parameterized counterpart of [`CommandGate`].
#[derive(Clone)]
struct ParameterizedGate<T> {
    predicate: Option<ParameterizedCommandPredicate<T>>,
    reason: Option<ParameterizedBlockedReason<T>>,
}

impl<T> Default for ParameterizedGate<T> {
    fn default() -> Self {
        Self {
            predicate: None,
            reason: None,
        }
    }
}

impl<T> ParameterizedGate<T> {
    /// Reports whether the gate admits `parameter`; see [`CommandGate::admits`].
    fn admits(&self, parameter: &T) -> bool {
        self.predicate
            .as_ref()
            .map(|predicate| predicate_admits(|| predicate(parameter)))
            .unwrap_or(true)
            && self
                .reason
                .as_ref()
                .map(|reason| reason_admits(|| reason(parameter)))
                .unwrap_or(true)
    }

    /// Returns the shared gate for `predicate` and `reason`, or `None` when
    /// neither is set.
    fn shared(
        predicate: Option<ParameterizedCommandPredicate<T>>,
        reason: Option<ParameterizedBlockedReason<T>>,
    ) -> Option<Arc<Self>> {
        (predicate.is_some() || reason.is_some()).then(|| Arc::new(Self { predicate, reason }))
    }
}

/// The state that `RelayCommand` and `RelayCommandOf` share: the disposal
/// flag, the eligibility-change hub, the trigger subscriptions, and the
/// predicate's tracking with the raise node (registered reactive state,
/// R10). Each command keeps its own action and predicate, whose types differ.
#[derive(Clone)]
struct RelayCore {
    disposed: Arc<Mutex<bool>>,
    /// The eligibility hub. It is created on the first read, so a command that
    /// is never read allocates no hub (#2504).
    can_execute_changed: Arc<OnceLock<MessageHub>>,
    trigger_subscriptions: Arc<Mutex<Vec<Subscription>>>,
    sender_name: &'static str,
    /// The raise node (R10.7, R15.1); zero-sized while tracked predicates
    /// are off.
    natives: Natives,
    /// The frame of the predicate (R10.2); zero-sized while tracked
    /// predicates are off.
    tracking: CommandTracking,
}

impl RelayCore {
    /// The core of a command named `sender_name`; with `union` its
    /// dependency set is the union of its reads since its last raise, as a
    /// parameterized command's is (R10.2).
    fn new(sender_name: &'static str, union: bool, predicate: PredicateTracking) -> Self {
        Self {
            disposed: Arc::new(Mutex::new(false)),
            can_execute_changed: Arc::new(OnceLock::new()),
            trigger_subscriptions: Arc::new(Mutex::new(Vec::new())),
            sender_name,
            natives: Natives::default(),
            tracking: CommandTracking::new(sender_name, union, predicate),
        }
    }

    /// Runs `check`, an evaluation of the gate, in the command's frame
    /// (R10.2).
    fn evaluate(&self, check: impl FnOnce() -> bool) -> bool {
        self.tracking.evaluate(|| self.raiser(), check)
    }

    /// R10.7: records the raise node in the running frame, unless disposed.
    fn record_raise(&self) {
        record_raise(&self.natives, || self.is_disposed());
    }

    /// The raise that a settle queues (R10.3). It captures the disposal flag,
    /// the hub slot and the raise node, never the command (R17.2).
    fn raiser(&self) -> Callback {
        let disposed = Arc::clone(&self.disposed);
        let hub = Arc::clone(&self.can_execute_changed);
        let natives = self.natives.clone();
        let sender_name = self.sender_name;
        Arc::new(move || raise_relay(&disposed, &hub, &natives, sender_name))
    }

    /// Returns the eligibility hub, creating it on first use. A hub created
    /// after disposal is disposed at once, so no reader keeps it open.
    fn hub(&self) -> MessageHub {
        let disposed = lock(&self.disposed);
        let created = self.can_execute_changed.get().is_none();
        let hub = self
            .can_execute_changed
            .get_or_init(MessageHub::new)
            .clone();
        if created && *disposed {
            hub.dispose();
        }
        hub
    }

    fn is_disposed(&self) -> bool {
        *lock(&self.disposed)
    }

    /// The disposal flag that a deferred execution holds (see `RelayAction`).
    fn disposed_flag(&self) -> &Arc<Mutex<bool>> {
        &self.disposed
    }

    /// Publishes one eligibility-change message unless disposed. The raise
    /// node commits first, also when no hub exists (R10.7, R15.2).
    fn raise(&self) {
        raise_relay(
            &self.disposed,
            &self.can_execute_changed,
            &self.natives,
            self.sender_name,
        );
    }

    /// Makes the core inert and disposes its hub. Returns `true` only for the
    /// call that performed the disposal, so a caller can finish its own state
    /// exactly once.
    fn dispose(&self) -> bool {
        let should_dispose = {
            let mut disposed = lock(&self.disposed);
            if *disposed {
                false
            } else {
                *disposed = true;
                true
            }
        };
        if should_dispose {
            // R10.9: the dependency set goes, so the command raises nothing
            // more. The final message commits the raise node, which is then
            // dropped with its edges kept: a commit that settles later, at
            // the end of a change scope, still reaches its readers.
            self.tracking.release();
            let hub = self.can_execute_changed.get();
            publish_raise(&self.natives, || {
                if let Some(hub) = hub {
                    hub.send(can_execute_changed_message(0, self.sender_name));
                }
            });
            self.natives.forget(&[CAN_EXECUTE]);
            // Release the trigger subscriptions outside the lock, so a
            // subscription's drop never runs while this mutex is held.
            let released = std::mem::take(&mut *lock(&self.trigger_subscriptions));
            drop(released);
            if let Some(hub) = hub {
                hub.dispose();
            }
        }
        should_dispose
    }
}

/// Publishes one eligibility-change message of a relay command on `hub`,
/// once it exists, unless `disposed`. The raise node commits before the
/// message, as a library publication (R10.7, R15.2).
fn raise_relay(
    disposed: &Mutex<bool>,
    hub: &OnceLock<MessageHub>,
    natives: &Natives,
    sender_name: &str,
) {
    if *lock(disposed) {
        return;
    }
    publish_raise(natives, || {
        if let Some(hub) = hub.get() {
            hub.send(can_execute_changed_message(0, sender_name));
        }
    });
}

#[derive(Clone)]
/// A cloneable synchronous command backed by an optional action and predicate.
///
/// Predicate and reason panics are treated as not executable. Disposal makes
/// the command inert and completes its eligibility-change hub.
///
/// # Nested execution
///
/// Every `execute` evaluates `can_execute` when it is called, as in the other
/// flavors, and no lock is held while the predicate runs or while the command
/// notifies observers. The action is an `FnMut`, so it runs on one thread at a
/// time: an admitted `execute` from another thread waits until the running
/// action returns. Rust cannot call an `FnMut` again while it is running, so
/// an admitted `execute` made on the same thread while the action runs, from
/// the action itself or from an observer it notifies, cannot run inline as it
/// does in the other flavors. It is deferred instead: it runs after the
/// running action returns and before the outermost `execute` returns. Nested
/// executions start in the order inline recursion would start them. An
/// execution that waited does not run once its own command is disposed.
///
/// ```
/// use std::sync::{Arc, Mutex};
/// use vmx::{Command, RelayCommand};
///
/// let log = Arc::new(Mutex::new(Vec::new()));
/// let slot = Arc::new(Mutex::new(None::<RelayCommand>));
/// let command = RelayCommand::new({
///     let (log, slot) = (log.clone(), slot.clone());
///     move || {
///         log.lock().unwrap().push("start");
///         let command = slot.lock().unwrap().clone().unwrap();
///         command.execute(); // runs once this run returns
///         log.lock().unwrap().push("end");
///     }
/// })
/// .with_can_execute({
///     let log = log.clone();
///     move || log.lock().unwrap().len() < 3
/// });
/// *slot.lock().unwrap() = Some(command.clone());
///
/// command.execute();
///
/// // The nested call made by the second run finds `can_execute` false.
/// assert_eq!(*log.lock().unwrap(), ["start", "end", "start", "end"]);
/// ```
pub struct RelayCommand {
    action: Option<RelayAction<()>>,
    gate: Option<Arc<CommandGate>>,
    core: RelayCore,
    error_stream: CommandErrorStream,
}

impl RelayCommand {
    /// Reports whether execution is currently permitted. Delegates to
    /// [`Command::can_execute`], so callers need no `use vmx::Command`.
    ///
    /// ```
    /// use vmx::RelayCommand;
    ///
    /// let command = RelayCommand::new(|| {});
    /// assert!(command.can_execute());
    /// command.execute();
    /// ```
    pub fn can_execute(&self) -> bool {
        <Self as Command>::can_execute(self)
    }

    /// Executes the command when it admits the call. Delegates to
    /// [`Command::execute`], so callers need no `use vmx::Command`.
    pub fn execute(&self) {
        <Self as Command>::execute(self);
    }

    /// Creates a command that invokes `action` when executable.
    ///
    /// See [Nested execution](Self#nested-execution) for an `execute` made
    /// while `action` runs.
    pub fn new<F>(mut action: F) -> Self
    where
        F: FnMut() + Send + 'static,
    {
        Self::with_action(Some(RelayAction::exclusive(move |()| action())))
    }

    /// Creates a command whose shared `action` runs with no lock held, so a
    /// nested or concurrent `execute` runs at once, as in the other flavors.
    pub(crate) fn new_shared<F>(action: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        Self::with_action(Some(RelayAction::shared(move |()| action())))
    }

    /// Creates a shared command whose `action` can fail. Each failed run is
    /// published once on [`error_stream`](Self::error_stream), and a successful
    /// run publishes nothing (ADR-0263).
    pub(crate) fn new_reporting<F>(action: F) -> Self
    where
        F: Fn() -> VmxResult<()> + Send + Sync + 'static,
    {
        let error_stream = CommandErrorStream::new();
        let sink = error_stream.clone();
        let action = RelayAction::shared(move |()| {
            if let Err(error) = action() {
                sink.publish(error);
            }
        });
        Self::with_error_stream(Some(action), error_stream)
    }

    /// Creates an executable command with no action.
    pub fn noop() -> Self {
        Self::with_action(None)
    }

    fn with_action(action: Option<RelayAction<()>>) -> Self {
        Self::with_error_stream(action, CommandErrorStream::new())
    }

    fn with_error_stream(
        action: Option<RelayAction<()>>,
        error_stream: CommandErrorStream,
    ) -> Self {
        Self {
            action,
            gate: None,
            core: RelayCore::new("RelayCommand", false, PredicateTracking::default()),
            error_stream,
        }
    }

    /// From here the predicate and the reason function run untracked and
    /// keep no dependency set: a command that a VMx library class builds for
    /// itself with `with_can_execute` (R10.10). Its raises still commit its
    /// raise node (R10.7).
    pub(crate) fn untracked_predicate(self) -> Self {
        self.core.tracking.set_untracked();
        self
    }

    /// Returns this command with an execution predicate.
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier predicate, so call this before you clone or share the handle.
    pub fn with_can_execute<F>(mut self, predicate: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        let gate = self.gate.get_or_insert_with(Default::default);
        Arc::make_mut(gate).predicate = Some(Arc::new(predicate));
        self
    }

    /// Returns this command with a reason that explains why it is blocked.
    ///
    /// While `reason` returns `Some`, the command is not executable, and
    /// [`blocked_reason`](Self::blocked_reason) returns that text. A `None`
    /// reason says nothing. The function runs on each read and nothing is
    /// cached, so announce a change of its inputs with
    /// [`raise_can_execute_changed`](Self::raise_can_execute_changed). A
    /// panicking function blocks the command and reports no reason, as a
    /// panicking predicate does.
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier reason, so call this before you clone or share the handle.
    ///
    /// ```
    /// use vmx::RelayCommand;
    ///
    /// let command = RelayCommand::noop().with_blocked_reason(|| Some("busy".to_string()));
    /// assert!(!command.can_execute());
    /// assert_eq!(command.blocked_reason().as_deref(), Some("busy"));
    /// ```
    pub fn with_blocked_reason<F>(mut self, reason: F) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        let gate = self.gate.get_or_insert_with(Default::default);
        Arc::make_mut(gate).reason = Some(Arc::new(reason));
        self
    }

    /// Returns why execution is blocked, or `None`. Delegates to
    /// [`Command::blocked_reason`], so callers need no `use vmx::Command`.
    pub fn blocked_reason(&self) -> Option<String> {
        <Self as Command>::blocked_reason(self)
    }

    /// Publishes one eligibility-change message unless disposed.
    pub fn raise_can_execute_changed(&self) {
        self.core.raise();
    }

    /// Publishes one eligibility-change message unless disposed.
    pub fn trigger_can_execute_changed(&self) {
        self.raise_can_execute_changed();
    }

    /// Returns the eligibility-change hub.
    pub fn can_execute_changed(&self) -> MessageStream {
        self.core.hub().into()
    }

    /// Returns the stream of failed executions.
    ///
    /// A built-in reconstruct command publishes the failure of its
    /// `reconstruct()` here, once per failed `execute`, and its `execute`
    /// returns normally. A successful run and a relay command built from a
    /// plain action publish nothing. The stream completes when the command is
    /// disposed (ADR-0263).
    pub fn error_stream(&self) -> CommandErrorStream {
        self.error_stream.clone()
    }

    /// Returns a fluent relay-command builder.
    pub fn builder() -> RelayCommandBuilder {
        RelayCommandBuilder::default()
    }

    /// Makes the command inert and disposes its eligibility-change hub.
    pub fn dispose(&self) {
        // R5.7, R16.7: refused inside an evaluation frame.
        let _refused = execution("RelayCommand::dispose", || self.dispose_now());
    }

    /// The disposal that a library operation makes: it already ran its own
    /// refusal, or it is a getter that disposes a command it built after its
    /// owner's disposal, which may run inside a frame (R5.7).
    pub(crate) fn dispose_now(&self) {
        if self.core.dispose() {
            self.error_stream.dispose();
        }
    }

    /// False for a library command, whose predicate runs untracked
    /// (R10.10) (tests only).
    #[cfg(test)]
    pub(crate) fn is_predicate_tracked(&self) -> bool {
        self.core.tracking.is_predicate_tracked()
    }

    /// Wraps the command with an asynchronous confirmation gate.
    ///
    /// Delegates to [`CommandExt::confirm`].
    pub fn confirm<F>(self, confirm: F) -> ConfirmationDecoratorCommand<Self>
    where
        F: Fn() -> AsyncValue<bool> + Send + Sync + 'static,
    {
        CommandExt::confirm(self, confirm)
    }

    /// Returns a composite that runs `other` before this command.
    ///
    /// Delegates to [`CommandExt::precede_with`].
    pub fn precede_with<C: Command + Clone + 'static>(self, other: C) -> CompositeCommand {
        CommandExt::precede_with(self, other)
    }

    /// Returns a composite that runs `other` after this command.
    ///
    /// Delegates to [`CommandExt::succeed_with`].
    pub fn succeed_with<C: Command + Clone + 'static>(self, other: C) -> CompositeCommand {
        CommandExt::succeed_with(self, other)
    }

    /// Wraps this command with optional predicate, pre-, and post-actions.
    ///
    /// Delegates to [`CommandExt::wrap_with`].
    pub fn wrap_with<FPre, FPost, FPred>(
        self,
        predicate: Option<FPred>,
        pre: Option<FPre>,
        post: Option<FPost>,
    ) -> DecoratorCommand<Self>
    where
        FPre: Fn() + Send + Sync + 'static,
        FPost: Fn() + Send + Sync + 'static,
        FPred: Fn() -> bool + Send + Sync + 'static,
    {
        CommandExt::wrap_with(self, predicate, pre, post)
    }
}

impl Command for RelayCommand {
    fn can_execute(&self) -> bool {
        if self.core.is_disposed() {
            return false;
        }
        let allowed = self
            .gate
            .as_deref()
            .is_none_or(|gate| self.core.evaluate(|| gate.admits()));
        let allowed = allowed && !self.core.is_disposed();
        self.core.record_raise();
        allowed
    }

    fn execute(&self) {
        // R5.7, R16.7: refused inside an evaluation frame, else untracked.
        let _refused = execution("RelayCommand::execute", || {
            if !self.can_execute() {
                return;
            }
            if let Some(action) = &self.action {
                action.execute((), self.core.disposed_flag());
            }
        });
    }

    fn can_execute_changed(&self) -> MessageStream {
        self.core.hub().into()
    }

    fn blocked_reason(&self) -> Option<String> {
        if self.core.is_disposed() {
            return None;
        }
        let text = self
            .gate
            .as_ref()
            .and_then(|gate| gate.reason.as_ref())
            .and_then(|reason| {
                let text = reason_text(|| reason());
                // A disposal during the call leaves the command inert, with no reason.
                if self.core.is_disposed() {
                    None
                } else {
                    text
                }
            });
        self.core.record_raise();
        text
    }
}

impl OwnedCommand for RelayCommand {
    fn tracking(&self) -> &CommandTracking {
        &self.core.tracking
    }

    fn raiser(&self) -> Callback {
        self.core.raiser()
    }

    fn dispose_owned(&self) {
        self.dispose_now();
    }
}

type ParameterizedCommandPredicate<T> = Arc<dyn Fn(&T) -> bool + Send + Sync + 'static>;
/// The reason function of a parameterized relay command.
type ParameterizedBlockedReason<T> = Arc<dyn Fn(&T) -> Option<String> + Send + Sync + 'static>;

#[derive(Clone)]
/// A cloneable synchronous command whose predicate and action receive a value.
///
/// Nested execution follows [`RelayCommand`]'s rules: an admitted `execute`
/// made on the thread running the action is deferred, with its parameter,
/// until the running action returns (see
/// [Nested execution](RelayCommand#nested-execution)).
pub struct RelayCommandOf<T: Clone + Send + 'static> {
    action: Option<RelayAction<T>>,
    gate: Option<Arc<ParameterizedGate<T>>>,
    core: RelayCore,
}

impl<T: Clone + Send + 'static> RelayCommandOf<T> {
    /// Creates a parameterized command backed by `action`.
    pub fn new<F>(action: F) -> Self
    where
        F: FnMut(T) + Send + 'static,
    {
        Self {
            action: Some(RelayAction::exclusive(action)),
            gate: None,
            core: RelayCore::new("RelayCommandOf", true, PredicateTracking::default()),
        }
    }

    /// Returns a builder for a parameterized command with a task, a predicate
    /// and any number of trigger hubs.
    pub fn builder() -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder::default()
    }

    /// Creates an executable parameterized command with no action.
    pub fn noop() -> Self {
        Self {
            action: None,
            gate: None,
            core: RelayCore::new("RelayCommandOf", true, PredicateTracking::default()),
        }
    }

    /// Returns this command with a parameter-sensitive predicate.
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier predicate, so call this before you clone or share the handle.
    pub fn with_can_execute<F>(mut self, predicate: F) -> Self
    where
        F: Fn(&T) -> bool + Send + Sync + 'static,
    {
        let gate = self.gate.get_or_insert_with(Default::default);
        Arc::make_mut(gate).predicate = Some(Arc::new(predicate));
        self
    }

    /// Returns this command with a parameter-sensitive reason that explains why
    /// it is blocked. `reason` receives the same parameter as the predicate. See
    /// [`RelayCommand::with_blocked_reason`].
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier reason, so call this before you clone or share the handle.
    ///
    /// ```
    /// use vmx::RelayCommandOf;
    ///
    /// let command = RelayCommandOf::<i32>::noop()
    ///     .with_blocked_reason(|amount| (*amount > 10).then(|| "Not enough credits".to_string()));
    /// assert!(!command.can_execute(&20));
    /// assert_eq!(command.blocked_reason(&20).as_deref(), Some("Not enough credits"));
    /// assert!(command.can_execute(&5));
    /// ```
    pub fn with_blocked_reason<F>(mut self, reason: F) -> Self
    where
        F: Fn(&T) -> Option<String> + Send + Sync + 'static,
    {
        let gate = self.gate.get_or_insert_with(Default::default);
        Arc::make_mut(gate).reason = Some(Arc::new(reason));
        self
    }

    /// Returns why execution is blocked for `parameter`, or `None`. Delegates to
    /// [`CommandOf::blocked_reason`].
    pub fn blocked_reason(&self, parameter: &T) -> Option<String> {
        <Self as CommandOf<T>>::blocked_reason(self, parameter)
    }

    /// Publishes one eligibility-change message unless disposed.
    pub fn raise_can_execute_changed(&self) {
        self.core.raise();
    }

    /// Publishes one eligibility-change message unless disposed.
    pub fn trigger_can_execute_changed(&self) {
        self.raise_can_execute_changed();
    }

    /// Returns the eligibility-change hub.
    pub fn can_execute_changed(&self) -> MessageStream {
        self.core.hub().into()
    }

    /// Makes the command inert and disposes its eligibility-change hub.
    pub fn dispose(&self) {
        // R5.7, R16.7: refused inside an evaluation frame.
        let _refused = execution("RelayCommandOf::dispose", || self.core.dispose());
    }

    /// False for a library command, whose predicate runs untracked
    /// (R10.10) (tests only).
    #[cfg(test)]
    pub(crate) fn is_predicate_tracked(&self) -> bool {
        self.core.tracking.is_predicate_tracked()
    }

    /// Reports whether `parameter` is currently executable.
    pub fn can_execute(&self, parameter: &T) -> bool {
        <Self as CommandOf<T>>::can_execute(self, parameter)
    }

    /// Executes the command with `parameter` when admitted.
    pub fn execute(&self, parameter: T) {
        <Self as CommandOf<T>>::execute(self, parameter);
    }

    /// Returns a [`RelayCommand`] that runs this command with the value
    /// `parameter` returns at call time (spec `04-commands.md` §9.5).
    ///
    /// The predicate and the action each call `parameter`, so the next
    /// `can_execute` or `execute` reads the current value. A change of that
    /// value does not raise the result's eligibility hub; raise this command's
    /// hub to announce one. Disposing the result leaves this command usable.
    pub fn with_parameter<F>(&self, parameter: F) -> RelayCommand
    where
        F: Fn() -> T + Send + Sync + 'static,
    {
        let parameter = Arc::new(parameter);
        let gate = self.clone();
        let read = Arc::clone(&parameter);
        let run = self.clone();
        // The result's predicate runs untracked, as a library command's does
        // (R10.10): a tracked one would raise the result when the parameter's
        // source changes, which this method says it does not.
        RelayCommand::builder()
            .can_execute(move || gate.can_execute(&read()))
            .shared_action(move || run.execute(parameter()))
            .trigger(self.can_execute_changed())
            .untracked_predicate()
            .build()
    }
}

impl<T: Clone + Send + 'static> CommandOf<T> for RelayCommandOf<T> {
    fn can_execute(&self, parameter: &T) -> bool {
        if self.core.is_disposed() {
            return false;
        }
        let allowed = self
            .gate
            .as_deref()
            .is_none_or(|gate| self.core.evaluate(|| gate.admits(parameter)));
        let allowed = allowed && !self.core.is_disposed();
        self.core.record_raise();
        allowed
    }

    fn execute(&self, parameter: T) {
        // R5.7, R16.7: refused inside an evaluation frame, else untracked.
        let _refused = execution("RelayCommandOf::execute", || {
            if !self.can_execute(&parameter) {
                return;
            }
            if let Some(action) = &self.action {
                action.execute(parameter, self.core.disposed_flag());
            }
        });
    }

    fn can_execute_changed(&self) -> MessageStream {
        self.core.hub().into()
    }

    fn blocked_reason(&self, parameter: &T) -> Option<String> {
        if self.core.is_disposed() {
            return None;
        }
        let text = self
            .gate
            .as_ref()
            .and_then(|gate| gate.reason.as_ref())
            .and_then(|reason| {
                let text = reason_text(|| reason(parameter));
                // A disposal during the call leaves the command inert, with no reason.
                if self.core.is_disposed() {
                    None
                } else {
                    text
                }
            });
        self.core.record_raise();
        text
    }
}

impl<T: Clone + Send + 'static> OwnedCommand for RelayCommandOf<T> {
    fn tracking(&self) -> &CommandTracking {
        &self.core.tracking
    }

    fn raiser(&self) -> Callback {
        self.core.raiser()
    }

    fn dispose_owned(&self) {
        self.core.dispose();
    }
}

#[derive(Clone)]
/// A fluent builder for [`RelayCommandOf`].
///
/// Each `trigger` hub is subscribed when the command is built. Its messages
/// raise eligibility changes until the command is disposed or dropped.
pub struct RelayCommandOfBuilder<T: Clone + Send + 'static> {
    action: Option<RelayAction<T>>,
    predicate: Option<ParameterizedCommandPredicate<T>>,
    reason: Option<ParameterizedBlockedReason<T>>,
    triggers: Vec<(MessageHub, Option<TriggerFilter>)>,
    tracking: PredicateTracking,
}

impl<T: Clone + Send + 'static> Default for RelayCommandOfBuilder<T> {
    fn default() -> Self {
        Self {
            action: None,
            predicate: None,
            reason: None,
            triggers: Vec::new(),
            tracking: PredicateTracking::default(),
        }
    }
}

impl<T: Clone + Send + 'static> RelayCommandOfBuilder<T> {
    /// Sets the action that runs with each admitted parameter.
    ///
    /// See [Nested execution](RelayCommand#nested-execution) for an `execute`
    /// made while `task` runs.
    pub fn task<F>(mut self, task: F) -> Self
    where
        F: FnMut(T) + Send + 'static,
    {
        self.action = Some(RelayAction::exclusive(task));
        self
    }

    /// Sets a shared action that runs with no lock held, so a nested or
    /// concurrent `execute` runs at once, as in the other flavors.
    pub(crate) fn shared_task<F>(mut self, task: F) -> Self
    where
        F: Fn(T) + Send + Sync + 'static,
    {
        self.action = Some(RelayAction::shared(task));
        self
    }

    /// Sets the parameter-sensitive execution predicate.
    pub fn predicate<F>(mut self, predicate: F) -> Self
    where
        F: Fn(&T) -> bool + Send + Sync + 'static,
    {
        self.predicate = Some(Arc::new(predicate));
        self
    }

    /// Sets the parameter-sensitive reason that explains why the command is
    /// blocked. See [`RelayCommandOf::with_blocked_reason`].
    pub fn blocked_reason<F>(mut self, reason: F) -> Self
    where
        F: Fn(&T) -> Option<String> + Send + Sync + 'static,
    {
        self.reason = Some(Arc::new(reason));
        self
    }

    /// Adds a hub, or another type's change stream, whose messages raise
    /// eligibility changes.
    pub fn trigger(mut self, trigger: impl Into<MessageStream>) -> Self {
        self.triggers.push((trigger.into().hub().clone(), None));
        self
    }

    /// Adds a hub, or another type's change stream, whose messages raise
    /// eligibility changes when `filter` admits them. A filter that panics
    /// admits nothing.
    pub fn trigger_when<F>(mut self, trigger: impl Into<MessageStream>, filter: F) -> Self
    where
        F: Fn(&Message) -> bool + Send + Sync + 'static,
    {
        self.triggers
            .push((trigger.into().hub().clone(), Some(Arc::new(filter))));
        self
    }

    /// The command's predicate and reason function run untracked and keep no
    /// dependency set: a command that a VMx library class builds for itself
    /// (R10.10). Its raises still commit its raise node (R10.7).
    pub(crate) fn untracked_predicate(mut self) -> Self {
        self.tracking = PredicateTracking::untracked();
        self
    }

    /// Creates a command and attaches every configured trigger.
    pub fn build(self) -> RelayCommandOf<T> {
        let command = RelayCommandOf {
            action: self.action,
            gate: ParameterizedGate::shared(self.predicate, self.reason),
            core: RelayCore::new("RelayCommandOf", true, self.tracking),
        };
        // The subscriptions capture the disposal flag, the command's own hub
        // and its raise node, never the command, so a trigger cannot keep the
        // command alive.
        let subscriptions = self
            .triggers
            .into_iter()
            .map(|(trigger, filter)| {
                let disposed = command.core.disposed.clone();
                let slot = command.core.can_execute_changed.clone();
                let natives = command.core.natives.clone();
                trigger.subscribe(move |message| {
                    if let Some(filter) = &filter {
                        if !evaluate_command_predicate(|| filter(message)) {
                            return;
                        }
                    }
                    raise_relay(&disposed, &slot, &natives, "RelayCommandOf");
                })
            })
            .collect::<Vec<_>>();
        *lock(&command.core.trigger_subscriptions) = subscriptions;
        command
    }
}

#[derive(Clone, Default)]
/// A thread-safe cooperative cancellation signal.
pub struct CancellationToken {
    state: Arc<CancellationState>,
}

type CancellationListener = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    listeners: Mutex<CancellationListeners>,
}

#[derive(Default)]
struct CancellationListeners {
    next_id: u64,
    entries: Vec<(u64, CancellationListener)>,
}

impl CancellationToken {
    /// Creates a token in the non-cancelled state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Permanently marks the token as cancelled.
    pub fn cancel(&self) {
        if self.state.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        let listeners = std::mem::take(&mut lock(&self.state.listeners).entries);
        for (_, listener) in listeners {
            let _ = catch_unwind(AssertUnwindSafe(|| listener()));
        }
    }

    /// Reports whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    /// Runs `listener` once, on the cancelling thread, when the token is
    /// cancelled. Returns `None` without keeping the listener when the token
    /// is already cancelled; dropping the registration removes the listener.
    pub(crate) fn on_cancel(
        &self,
        listener: CancellationListener,
    ) -> Option<CancellationRegistration> {
        let mut listeners = lock(&self.state.listeners);
        if self.is_cancelled() {
            return None;
        }
        let id = listeners.next_id;
        listeners.next_id += 1;
        listeners.entries.push((id, listener));
        Some(CancellationRegistration {
            state: Arc::downgrade(&self.state),
            id,
        })
    }
}

/// Removes a [`CancellationToken`] listener when dropped.
pub(crate) struct CancellationRegistration {
    state: Weak<CancellationState>,
    id: u64,
}

impl Drop for CancellationRegistration {
    fn drop(&mut self) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let removed = {
            let mut listeners = lock(&state.listeners);
            listeners
                .entries
                .iter()
                .position(|(id, _)| *id == self.id)
                .map(|index| listeners.entries.remove(index))
        };
        drop(removed);
    }
}

#[derive(Clone)]
/// A hot typed stream of a command's fire-and-forget failures.
///
/// Each failure reaches the subscribers present when it is published, once,
/// as the original [`VmxError`]. Late subscribers do not receive earlier
/// failures, cancellations never appear, and the stream completes when its
/// command is disposed (spec `04-commands.md` §8.3.1 and §10.4, ADR-0137).
/// Subscriber panics are isolated from the command and other subscribers.
pub struct CommandErrorStream {
    stream: ValueStream<Option<VmxError>>,
}

impl CommandErrorStream {
    pub(crate) fn new() -> Self {
        Self {
            stream: ValueStream::hot(None),
        }
    }

    /// Subscribes to failures published after this call.
    pub fn subscribe<F>(&self, handler: F) -> ValueSubscription
    where
        F: Fn(VmxError) + Send + Sync + 'static,
    {
        self.stream.subscribe(move |error| {
            if let Some(error) = error {
                handler(error);
            }
        })
    }

    /// Subscribes to failures and receives one callback when the command is disposed.
    pub fn subscribe_with_completion<F, C>(&self, handler: F, completion: C) -> ValueSubscription
    where
        F: Fn(VmxError) + Send + Sync + 'static,
        C: Fn() + Send + Sync + 'static,
    {
        self.stream.subscribe_with_completion(
            move |error| {
                if let Some(error) = error {
                    handler(error);
                }
            },
            completion,
        )
    }

    pub(crate) fn publish(&self, error: VmxError) {
        self.stream.send(Some(error));
    }

    pub(crate) fn dispose(&self) {
        self.stream.dispose();
    }
}

/// Describes a caught panic as a [`VmxError`]. A panic payload is not a
/// clonable error, so only its message travels (ADR-0137).
pub(crate) fn panic_error(payload: &(dyn std::any::Any + Send)) -> VmxError {
    let message = payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned());
    VmxError::Other(match message {
        Some(message) => format!("command panicked: {message}"),
        None => "command panicked".to_string(),
    })
}

/// The fire-and-forget route (spec/04 §10.4): a failure other than a
/// cancellation, of a command that is not disposed, reaches `error_stream` as
/// the original error and `errors` as the `"error"` marker.
fn publish_failure(
    error: VmxError,
    disposed: &AtomicBool,
    error_stream: &CommandErrorStream,
    errors: &MessageHub,
) {
    if matches!(error, VmxError::Cancelled) || disposed.load(Ordering::SeqCst) {
        return;
    }
    error_stream.publish(error);
    errors.send(Message::Custom {
        sender_id: 0,
        sender_name: "AsyncRelayCommand".into(),
        name: "error".to_string(),
    });
}

type AsyncCommandAction = Arc<dyn Fn(CancellationToken) -> VmxResult<()> + Send + Sync + 'static>;
type AsyncCommandPredicate = Arc<dyn Fn() -> bool + Send + Sync + 'static>;

#[derive(Clone)]
/// A single-flight command that runs cancellable work on a worker thread.
///
/// Eligibility is false while work is running or after disposal. Fire-and-
/// forget execution publishes each non-cancellation failure on
/// [`error_stream`](Self::error_stream).
pub struct AsyncRelayCommand {
    action: Option<AsyncCommandAction>,
    gate: Option<Arc<CommandGate>>,
    disposed: Arc<AtomicBool>,
    execution_epoch: Arc<AtomicU64>,
    active_token: Arc<Mutex<Option<CancellationToken>>>,
    cancel_pending: Arc<AtomicBool>,
    can_execute_changed: MessageHub,
    errors: MessageHub,
    error_stream: CommandErrorStream,
    throw_on_cancel: bool,
    trigger_subscriptions: Arc<Mutex<Vec<Subscription>>>,
    /// The settlement of the execution that was admitted last (spec/04
    /// §10.7); `None` before the first one.
    settlement: Arc<Mutex<Option<Arc<Settlement>>>>,
    /// `is_executing` and the raise node (R10.5, R10.7, R15.1).
    natives: Natives,
    /// The frame of the predicate (R10.2); zero-sized while tracked
    /// predicates are off.
    tracking: CommandTracking,
    #[cfg(test)]
    test_executions: Arc<Mutex<Option<Arc<test_execution::Collector>>>>,
}

/// Where an admitted [`AsyncRelayCommand`] execution reports its result.
enum ExecutionReport {
    /// Fire-and-forget: publish a non-cancellation failure on the error stream.
    ErrorStream,
    /// Return the result through the worker's join handle.
    JoinHandle,
    /// Settle this completion once the execution has released admission.
    Completion(AsyncValue<VmxResult<()>>),
}

/// The handles that wait for one execution, or `None` once it has settled
/// (spec/04 §10.7).
struct Settlement(Mutex<Option<Vec<AsyncValue<()>>>>);

impl Settlement {
    /// Returns a new handle. Each caller gets its own, because
    /// [`AsyncValue::resolve`] is public: with a shared handle, one caller
    /// could release the others.
    fn handle(&self) -> AsyncValue<()> {
        let handle = AsyncValue::pending();
        let mut waiting = lock(&self.0);
        let Some(handles) = waiting.as_mut() else {
            return AsyncValue::ready(());
        };
        // A full list first loses the handles that nobody holds any more. The
        // room left is at least the length, so the cost per call stays constant.
        let mut unobserved = Vec::new();
        if handles.len() == handles.capacity() {
            (unobserved, *handles) = std::mem::take(handles)
                .into_iter()
                .partition(AsyncValue::is_unobserved);
            handles.reserve(handles.len().max(4));
        }
        handles.push(handle.clone());
        // The wakers of a dropped handle can run user code when they drop.
        drop(waiting);
        drop(unobserved);
        handle
    }
}

/// Ends one execution for its waiters when it is dropped: it releases every
/// handle of the settlement and leaves their continuations to `continuations`.
struct ReleaseWaiters {
    settlement: Arc<Settlement>,
    continuations: Arc<WaiterContinuations>,
}

impl Drop for ReleaseWaiters {
    fn drop(&mut self) {
        let handles = lock(&self.settlement.0).take().unwrap_or_default();
        let settled: Vec<_> = handles
            .iter()
            .filter_map(|handle| handle.resolve_waiters(()))
            .collect();
        lock(&self.continuations.0).extend(settled);
    }
}

/// The continuations of the released handles. They run when the last owner is
/// dropped: the worker, after it has reported the result of the execution.
#[derive(Default)]
struct WaiterContinuations(Mutex<Vec<SettledContinuations<()>>>);

impl Drop for WaiterContinuations {
    fn drop(&mut self) {
        let settled = std::mem::take(&mut *lock(&self.0));
        for continuations in settled {
            continuations.run();
        }
    }
}

struct AsyncExecutionGuard {
    execution_epoch: Arc<AtomicU64>,
    active_token: Arc<Mutex<Option<CancellationToken>>>,
    cancel_pending: Arc<AtomicBool>,
    can_execute_changed: MessageHub,
    disposed: Arc<AtomicBool>,
    natives: Natives,
    /// Dropped after `drop` below has run or panicked, so the waiters wake
    /// after the completion notification.
    _waiters: ReleaseWaiters,
}

impl Drop for AsyncExecutionGuard {
    fn drop(&mut self) {
        let mut active_token = lock(&self.active_token);
        self.execution_epoch.fetch_add(1, Ordering::SeqCst);
        *active_token = None;
        self.cancel_pending.store(false, Ordering::SeqCst);
        drop(active_token);
        // R10.5, R10.7, R15.2: `is_executing` and the raise node commit
        // before the completion send.
        self.natives.publish(&[IS_EXECUTING, CAN_EXECUTE], || {
            if !self.disposed.load(Ordering::SeqCst) {
                self.can_execute_changed
                    .send(can_execute_changed_message(0, "AsyncRelayCommand"));
            }
        });
        // R15.1: a disposal during the execution left the table to this
        // commit, which has run now.
        if self.disposed.load(Ordering::SeqCst) {
            self.natives.release();
        }
    }
}

impl AsyncRelayCommand {
    /// Creates an asynchronous command backed by `action`.
    pub fn new<F>(action: F) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<()> + Send + Sync + 'static,
    {
        Self::from_parts(
            Some(Arc::new(action)),
            None,
            Vec::new(),
            false,
            PredicateTracking::default(),
        )
    }

    /// Creates an asynchronous command with no action.
    pub fn noop() -> Self {
        Self::from_parts(None, None, Vec::new(), false, PredicateTracking::default())
    }

    fn from_parts(
        action: Option<AsyncCommandAction>,
        gate: Option<Arc<CommandGate>>,
        triggers: Vec<(MessageHub, Option<TriggerFilter>)>,
        throw_on_cancel: bool,
        predicate: PredicateTracking,
    ) -> Self {
        let command = Self {
            action,
            gate,
            disposed: Arc::new(AtomicBool::new(false)),
            execution_epoch: Arc::new(AtomicU64::new(0)),
            active_token: Arc::new(Mutex::new(None)),
            cancel_pending: Arc::new(AtomicBool::new(false)),
            can_execute_changed: MessageHub::new(),
            errors: MessageHub::new(),
            error_stream: CommandErrorStream::new(),
            throw_on_cancel,
            trigger_subscriptions: Arc::new(Mutex::new(Vec::new())),
            settlement: Arc::new(Mutex::new(None)),
            natives: Natives::default(),
            tracking: CommandTracking::new("AsyncRelayCommand", false, predicate),
            #[cfg(test)]
            test_executions: Arc::new(Mutex::new(None)),
        };
        let subscriptions = triggers
            .into_iter()
            .map(|(trigger, filter)| {
                // Capture only what the signal needs. A full command clone
                // would make the trigger hub own the command that owns this
                // subscription, so a dropped command would never be freed.
                let disposed = command.disposed.clone();
                let can_execute_changed = command.can_execute_changed.clone();
                let natives = command.natives.clone();
                trigger.subscribe(move |message| {
                    if let Some(filter) = &filter {
                        if !evaluate_command_predicate(|| filter(message)) {
                            return;
                        }
                    }
                    raise_async(&disposed, &can_execute_changed, &natives);
                })
            })
            .collect();
        *lock(&command.trigger_subscriptions) = subscriptions;
        command
    }

    /// From here the predicate and the reason function run untracked and
    /// keep no dependency set: a command that a VMx library class builds for
    /// itself with `with_can_execute` (R10.10). Its raises still commit its
    /// raise node (R10.7).
    pub(crate) fn untracked_predicate(self) -> Self {
        self.tracking.set_untracked();
        self
    }

    /// The raise that a settle queues (R10.3). It captures the disposal flag,
    /// the hub and the raise node, never the command (R17.2).
    fn raiser(&self) -> Callback {
        let disposed = Arc::clone(&self.disposed);
        let hub = self.can_execute_changed.clone();
        let natives = self.natives.clone();
        Arc::new(move || raise_async(&disposed, &hub, &natives))
    }

    /// Runs the gate in the command's frame (R10.2). The frame reads the
    /// predicate and the reason function only: the command reads its own
    /// in-flight state from its execution epoch, outside the frame.
    fn admits(&self, gate: &CommandGate) -> bool {
        self.tracking.evaluate(|| self.raiser(), || gate.admits())
    }

    /// R10.7: records the raise node in the running frame, unless disposed.
    fn record_raise(&self) {
        record_raise(&self.natives, || self.disposed.load(Ordering::SeqCst));
    }

    /// Returns this command with `predicate` as its execution predicate. It
    /// replaces any predicate set on the builder.
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier predicate, so call this before you clone or share the handle.
    pub fn with_can_execute<F>(mut self, predicate: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        let gate = self.gate.get_or_insert_with(Default::default);
        Arc::make_mut(gate).predicate = Some(Arc::new(predicate));
        self
    }

    /// Returns this command with a reason that explains why it is blocked. It
    /// is read as [`RelayCommand::with_blocked_reason`] is, and no reason is
    /// reported while an execution is in flight or after disposal.
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier reason, so call this before you clone or share the handle.
    ///
    /// ```
    /// use vmx::AsyncRelayCommand;
    ///
    /// let save = AsyncRelayCommand::new(|_token| Ok(()))
    ///     .with_blocked_reason(|| Some("offline".to_string()));
    /// assert!(!save.can_execute());
    /// assert_eq!(save.blocked_reason().as_deref(), Some("offline"));
    /// ```
    pub fn with_blocked_reason<F>(mut self, reason: F) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        let gate = self.gate.get_or_insert_with(Default::default);
        Arc::make_mut(gate).reason = Some(Arc::new(reason));
        self
    }

    /// Reports whether a new execution can be admitted.
    pub fn can_execute(&self) -> bool {
        let epoch = self.execution_epoch.load(Ordering::SeqCst);
        let allowed = epoch.is_multiple_of(2)
            && !self.disposed.load(Ordering::SeqCst)
            && self.gate.as_deref().is_none_or(|gate| self.admits(gate))
            && !self.disposed.load(Ordering::SeqCst)
            && self.execution_epoch.load(Ordering::SeqCst) == epoch;
        // Also in flight: the completion's raise reaches the reader (R10.7).
        self.record_raise();
        allowed
    }

    /// Returns why execution is blocked, or `None`. It reports no reason while an
    /// execution is in flight or after disposal, and then the reason function is
    /// not called.
    pub fn blocked_reason(&self) -> Option<String> {
        let epoch = self.execution_epoch.load(Ordering::SeqCst);
        let text = if !epoch.is_multiple_of(2) || self.disposed.load(Ordering::SeqCst) {
            None
        } else {
            self.gate
                .as_ref()
                .and_then(|gate| gate.reason.as_ref())
                .and_then(|reason| {
                    let text = reason_text(|| reason());
                    // An execution that starts, or a disposal, during the call
                    // reports no reason.
                    if !self.disposed.load(Ordering::SeqCst)
                        && self.execution_epoch.load(Ordering::SeqCst) == epoch
                    {
                        text
                    } else {
                        None
                    }
                })
        };
        self.record_raise();
        text
    }

    /// Starts fire-and-forget execution and routes failures to
    /// [`error_stream`](Self::error_stream).
    ///
    /// A failure reaches the error channels after the execution has ended:
    /// [`is_executing`](Self::is_executing) already reads `false`, and the
    /// completion `can_execute_changed` message has been sent (spec/04
    /// §10.4, ADR-0195).
    ///
    /// An admitted execution runs its task on one worker thread. A rejected
    /// call (no action, an execution already running, a false predicate, or
    /// a disposed command) returns without starting a thread.
    pub fn execute(&self) {
        // R5.7, R16.7: refused inside an evaluation frame, else untracked.
        let started = execution("AsyncRelayCommand::execute", || {
            self.start_execution(ExecutionReport::ErrorStream)
        });
        let Ok(Some(handle)) = started else {
            return;
        };
        #[cfg(test)]
        if let Some(collector) = lock(&self.test_executions).clone() {
            collector.register(handle);
            return;
        }
        drop(handle);
    }

    /// Starts execution and returns a handle for its result.
    ///
    /// A rejected call returns a handle whose thread completes with `Ok(())`
    /// at once. `JoinHandle` can only come from a spawned thread, so that
    /// handle still costs one short-lived thread; use [`execute`](Self::execute)
    /// when the result is not needed.
    pub fn execute_async(&self) -> std::thread::JoinHandle<VmxResult<()>> {
        // R5.7, R16.7: refused inside an evaluation frame with the write
        // error, which the handle returns; else untracked.
        match execution("AsyncRelayCommand::execute_async", || {
            self.start_execution(ExecutionReport::JoinHandle)
        }) {
            Ok(handle) => handle.unwrap_or_else(|| spawn_worker(|| Ok(()))),
            Err(error) => spawn_worker(move || Err(error)),
        }
    }

    /// Runs an admitted execution and waits for its result, or returns
    /// `Ok(Ok(()))` at once, without a thread, for a rejected call.
    ///
    /// The join records an edge that names the worker (spec/03 §4.1). A join
    /// that would close a wait-for cycle is refused: the call returns at once
    /// and leaves the worker running, and the worker's own waits follow the
    /// graph's rules (ADR-0260).
    pub(crate) fn execute_and_join(&self) -> std::thread::Result<VmxResult<()>> {
        let Some(handle) = self.start_execution(ExecutionReport::JoinHandle) else {
            return Ok(Ok(()));
        };
        let current = thread::current().id();
        let resource = Resource::CommandExecution(Arc::as_ptr(&self.execution_epoch) as usize);
        if !waits().try_begin_wait_for(resource, handle.thread().id(), current) {
            return Ok(Ok(()));
        }
        let result = handle.join();
        waits().end_wait(current);
        result
    }

    /// The awaitable entry point behind [`Command::as_async`]: an admitted
    /// execution runs on the command's own worker, which settles the result
    /// after releasing admission; a rejected call settles `Ok(())` at once,
    /// without a thread.
    fn execute_awaitable(&self) -> AsyncValue<VmxResult<()>> {
        let completion = AsyncValue::pending();
        // R5.7, R16.7: an execution, refused inside an evaluation frame.
        let started = execution("AsyncRelayCommand::execute_async", || {
            self.start_execution(ExecutionReport::Completion(completion.clone()))
        });
        match started {
            Ok(Some(_)) => {}
            Ok(None) => {
                completion.resolve(Ok(()));
            }
            Err(error) => {
                completion.resolve(Err(error));
            }
        }
        completion
    }

    fn start_execution(
        &self,
        report: ExecutionReport,
    ) -> Option<std::thread::JoinHandle<VmxResult<()>>> {
        let epoch = self.execution_epoch.load(Ordering::SeqCst);
        if self.action.is_none() || !epoch.is_multiple_of(2) || self.disposed.load(Ordering::SeqCst)
        {
            return None;
        }
        // R10.2: the check inside an execution runs in the command's frame.
        let allowed = self.gate.as_deref().is_none_or(|gate| self.admits(gate));
        if !allowed || self.disposed.load(Ordering::SeqCst) {
            return None;
        }
        // Installed under the lock that admits, so a caller that reads
        // `is_executing` as true also finds this execution's settlement.
        let waiters = {
            let mut current = lock(&self.settlement);
            if self
                .execution_epoch
                .compare_exchange(epoch, epoch + 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return None;
            }
            let settlement = Arc::new(Settlement(Mutex::new(Some(Vec::new()))));
            *current = Some(settlement.clone());
            ReleaseWaiters {
                settlement,
                continuations: Arc::default(),
            }
        };
        let continuations = waiters.continuations.clone();
        let token = CancellationToken::new();
        {
            let mut active_token = lock(&self.active_token);
            *active_token = Some(token.clone());
            if self.cancel_pending.swap(false, Ordering::SeqCst) {
                token.cancel();
            }
        }
        if self.disposed.load(Ordering::SeqCst) {
            token.cancel();
            *lock(&self.active_token) = None;
            self.execution_epoch.fetch_add(1, Ordering::SeqCst);
            return None;
        }
        // R10.5, R15.2: `is_executing` commits before the start raise.
        self.natives
            .publish(&[IS_EXECUTING], || self.raise_can_execute_changed());
        let action = self.action.clone();
        let errors = self.errors.clone();
        let error_stream = self.error_stream.clone();
        let throw_on_cancel = self.throw_on_cancel;
        let disposed = self.disposed.clone();
        let guard = AsyncExecutionGuard {
            execution_epoch: self.execution_epoch.clone(),
            active_token: self.active_token.clone(),
            cancel_pending: self.cancel_pending.clone(),
            can_execute_changed: self.can_execute_changed.clone(),
            disposed: self.disposed.clone(),
            natives: self.natives.clone(),
            _waiters: waiters,
        };
        #[cfg(test)]
        let collector = lock(&self.test_executions).clone();
        let route_fire_and_forget_errors = matches!(report, ExecutionReport::ErrorStream);
        let completion = match report {
            ExecutionReport::Completion(completion) => Some(completion),
            ExecutionReport::ErrorStream | ExecutionReport::JoinHandle => None,
        };
        let run = move || {
            let guard = guard;
            let result = action
                .map(|action| {
                    if route_fire_and_forget_errors {
                        // A fire-and-forget fault must not be lost (spec/04
                        // §10.4); a panic travels as its message (ADR-0137).
                        catch_unwind(AssertUnwindSafe(|| action(token.clone())))
                            .unwrap_or_else(|payload| Err(panic_error(&*payload)))
                    } else {
                        action(token.clone())
                    }
                })
                .unwrap_or(Ok(()));
            #[cfg(test)]
            if let Some(collector) = collector {
                collector.record(result.clone());
            }
            let result = match (token.is_cancelled(), result) {
                (true, Ok(())) | (true, Err(VmxError::Cancelled)) => {
                    if throw_on_cancel {
                        Err(VmxError::Cancelled)
                    } else {
                        Ok(())
                    }
                }
                (_, result) => result,
            };
            // Admission ends, with its completion notification, before a
            // fire-and-forget fault reaches the error channels (spec/04
            // §10.4, ADR-0195).
            drop(guard);

            if route_fire_and_forget_errors {
                if let Err(error) = result {
                    publish_failure(error, &disposed, &error_stream, &errors);
                }
                Ok(())
            } else {
                result
            }
        };
        Some(spawn_worker(move || {
            // Dropped last, so the continuations of the `when_idle` handles run
            // after the result has reached the error stream or the awaiter.
            let _continuations = continuations;
            match completion {
                None => run(),
                // `run` drops the guard, releasing admission, before the awaiter
                // observes the outcome; a panicking task settles it as panicked.
                Some(completion) => {
                    match catch_unwind(AssertUnwindSafe(run)) {
                        Ok(result) => completion.resolve(result),
                        Err(payload) => completion.settle_panicked(payload),
                    };
                    Ok(())
                }
            }
        }))
    }

    /// Sends `error` to the error channels as a fire-and-forget failure of
    /// this command (spec/04 §10.4): a keyed driver's failed start (proposal
    /// R14.7). A cancellation, or a disposed command, sends nothing.
    pub(crate) fn route_failure(&self, error: VmxError) {
        publish_failure(error, &self.disposed, &self.error_stream, &self.errors);
    }

    /// Requests cancellation of the admitted execution, if any.
    pub fn cancel(&self) {
        // R5.7, R16.7: refused inside an evaluation frame.
        let _refused = execution("AsyncRelayCommand::cancel", || self.cancel_now());
    }

    fn cancel_now(&self) {
        if !self.executing() {
            return;
        }
        let active_token = lock(&self.active_token);
        if !self.executing() {
            return;
        }
        if let Some(token) = active_token.as_ref() {
            token.cancel();
        } else {
            self.cancel_pending.store(true, Ordering::SeqCst);
        }
    }

    /// Returns a handle that resolves when the execution in flight has settled
    /// (spec/04 §10.7, ADR-0468).
    ///
    /// An execution has settled when its action has ended,
    /// [`is_executing`](Self::is_executing) is `false` and the completion
    /// `can_execute_changed` message was sent. The handle covers the execution
    /// that was admitted last before this call; a later one is not waited for,
    /// so the command can be executing again when the handle resolves. On an
    /// idle command the handle is already resolved, also after
    /// [`dispose`](Self::dispose).
    ///
    /// The call cancels nothing, and the handle carries no failure and no
    /// panic of the action. To stop an execution and wait for it, call
    /// [`cancel`](Self::cancel) first.
    ///
    /// The action must not block on the handle of its own execution, and
    /// neither must a `can_execute_changed` subscriber, on the start message or
    /// on the completion message: the execution cannot settle before both have
    /// returned.
    ///
    /// Each call returns a handle of its own. A [`map`](AsyncValue::map) or
    /// [`and_then`](AsyncValue::and_then) continuation that was added before the
    /// handle resolved runs on the thread that ends the execution, as every
    /// `AsyncValue` continuation runs on the thread that resolves its handle. It
    /// runs after all handles have resolved and after a failure has reached
    /// [`error_stream`](Self::error_stream), but the next continuation and the
    /// `JoinHandle` of [`execute_async`](Self::execute_async) wait for it, so it
    /// must not block. A subscriber of the error stream runs on that thread
    /// before the continuations, so it must not block on a handle that `map` or
    /// `and_then` made. A continuation that is added later runs at once on the
    /// calling thread.
    ///
    /// The completion message can be delivered after the handle resolves in one
    /// case: another thread that delivers a `can_execute_changed` message
    /// already waits for this execution, as `TokenPagedComposition::refresh`
    /// does when a subscriber calls it. The hub then queues the completion
    /// message for that thread instead of waiting for it (spec/03 §4.1).
    ///
    /// ```
    /// use vmx::AsyncRelayCommand;
    ///
    /// let listen = AsyncRelayCommand::new(|token| {
    ///     while !token.is_cancelled() {
    ///         std::thread::yield_now();
    ///     }
    ///     Ok(())
    /// });
    /// listen.execute();
    /// listen.cancel();
    /// listen.when_idle().wait();
    /// assert!(!listen.is_executing());
    /// listen.dispose();
    /// ```
    pub fn when_idle(&self) -> AsyncValue<()> {
        let settlement = lock(&self.settlement).clone();
        settlement.map_or_else(|| AsyncValue::ready(()), |settlement| settlement.handle())
    }

    /// Reports whether an execution is currently admitted.
    pub fn is_executing(&self) -> bool {
        self.natives.track(IS_EXECUTING);
        self.executing()
    }

    /// `is_executing`, read untracked by the command itself (R5.7).
    fn executing(&self) -> bool {
        !self
            .execution_epoch
            .load(Ordering::SeqCst)
            .is_multiple_of(2)
    }

    /// Cancels active work, sends one final `can_execute_changed` message once the
    /// command is inert, and disposes command-owned notification hubs.
    pub fn dispose(&self) {
        // R5.7, R16.7: refused inside an evaluation frame.
        let _refused = execution("AsyncRelayCommand::dispose", || self.dispose_now());
    }

    /// The disposal that a library operation makes, which is not refused
    /// (R5.7).
    pub(crate) fn dispose_now(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.cancel_now();
        // R10.9: the dependency set goes, so the command raises nothing more.
        self.tracking.release();
        let idle = !self.executing();
        // One final notification once the command is inert (spec/04 §10.2, CMD-025).
        // The completion notification of a run cancelled here is dropped by its guard.
        // The raise node commits first and is then dropped with its edges
        // kept, so a commit that settles later still reaches its readers.
        publish_raise(&self.natives, || {
            self.can_execute_changed
                .send(can_execute_changed_message(0, "AsyncRelayCommand"));
        });
        self.natives.forget(&[CAN_EXECUTE]);
        // R15.1: during an execution the table stays until the completion
        // commits `is_executing`; the completion releases it then.
        if idle {
            self.natives.release();
        }
        lock(&self.trigger_subscriptions).clear();
        self.can_execute_changed.dispose();
        self.errors.dispose();
        self.error_stream.dispose();
    }

    /// Returns the eligibility-change hub.
    pub fn can_execute_changed(&self) -> MessageStream {
        self.can_execute_changed.clone().into()
    }

    /// Returns the fire-and-forget error hub.
    ///
    /// Each failure arrives as a `Message::Custom` named `"error"` with no
    /// payload. Use [`error_stream`](Self::error_stream) to receive the
    /// original [`VmxError`].
    #[deprecated(
        since = "0.31.0",
        note = "carries only an \"error\" marker; use `error_stream()`, which delivers the original `VmxError`"
    )]
    pub fn errors(&self) -> MessageStream {
        self.errors.clone().into()
    }

    /// Returns the typed stream of fire-and-forget failures.
    ///
    /// [`execute`](Self::execute) publishes each non-cancellation failure here
    /// as the original [`VmxError`]; an awaited
    /// [`execute_async`](Self::execute_async) returns it instead and publishes
    /// nothing.
    pub fn error_stream(&self) -> CommandErrorStream {
        self.error_stream.clone()
    }

    /// Returns a fluent asynchronous-command builder.
    pub fn builder() -> AsyncRelayCommandBuilder {
        AsyncRelayCommandBuilder::default()
    }

    /// Publishes one eligibility-change message unless disposed.
    pub fn raise_can_execute_changed(&self) {
        raise_async(&self.disposed, &self.can_execute_changed, &self.natives);
    }

    /// False for a library command, whose predicate runs untracked
    /// (R10.10) (tests only).
    #[cfg(test)]
    pub(crate) fn is_predicate_tracked(&self) -> bool {
        self.tracking.is_predicate_tracked()
    }

    /// The native-node table (tests only).
    #[cfg(test)]
    pub(crate) fn natives(&self) -> &Natives {
        &self.natives
    }
}

/// Publishes one eligibility-change message of an async command on `hub`
/// unless `disposed`. The raise node commits before the message, as a library
/// publication (R10.7, R15.2).
fn raise_async(disposed: &AtomicBool, hub: &MessageHub, natives: &Natives) {
    if disposed.load(Ordering::SeqCst) {
        return;
    }
    publish_raise(natives, || {
        hub.send(can_execute_changed_message(0, "AsyncRelayCommand"));
    });
}

impl OwnedCommand for AsyncRelayCommand {
    fn tracking(&self) -> &CommandTracking {
        &self.tracking
    }

    fn raiser(&self) -> Callback {
        AsyncRelayCommand::raiser(self)
    }

    fn dispose_owned(&self) {
        self.dispose_now();
    }
}

impl ReadSource for AsyncRelayCommand {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.natives
            .track_read("AsyncRelayCommand", &[IS_EXECUTING], name)
    }
}

#[derive(Clone, Default)]
/// A fluent builder for [`AsyncRelayCommand`].
pub struct AsyncRelayCommandBuilder {
    action: Option<AsyncCommandAction>,
    predicate: Option<AsyncCommandPredicate>,
    reason: Option<CommandBlockedReason>,
    triggers: Vec<(MessageHub, Option<TriggerFilter>)>,
    throw_on_cancel: bool,
    tracking: PredicateTracking,
}

impl AsyncRelayCommandBuilder {
    /// Sets the optional cancellable task.
    pub fn task<F>(mut self, action: F) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<()> + Send + Sync + 'static,
    {
        self.action = Some(Arc::new(action));
        self
    }

    /// Sets the optional execution predicate.
    pub fn predicate<F>(mut self, predicate: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.predicate = Some(Arc::new(predicate));
        self
    }

    /// Sets the optional reason that explains why the command is blocked. See
    /// [`AsyncRelayCommand::with_blocked_reason`].
    pub fn blocked_reason<F>(mut self, reason: F) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        self.reason = Some(Arc::new(reason));
        self
    }

    /// Adds a hub, or another type's change stream, whose messages raise
    /// eligibility changes.
    pub fn trigger(mut self, trigger: impl Into<MessageStream>) -> Self {
        self.triggers.push((trigger.into().hub().clone(), None));
        self
    }

    /// Adds a hub, or another type's change stream, whose messages raise
    /// eligibility changes when `filter` admits them. A filter that panics
    /// admits nothing.
    pub fn trigger_when<F>(mut self, trigger: impl Into<MessageStream>, filter: F) -> Self
    where
        F: Fn(&Message) -> bool + Send + Sync + 'static,
    {
        self.triggers
            .push((trigger.into().hub().clone(), Some(Arc::new(filter))));
        self
    }

    /// Configures awaited cancellation to return [`VmxError::Cancelled`].
    pub fn throw_on_cancel(mut self) -> Self {
        self.throw_on_cancel = true;
        self
    }

    /// The command's predicate and reason function run untracked and keep no
    /// dependency set: a command that a VMx library class builds for itself
    /// (R10.10). Its raises still commit its raise node (R10.7).
    pub(crate) fn untracked_predicate(mut self) -> Self {
        self.tracking = PredicateTracking::untracked();
        self
    }

    /// Creates an asynchronous command from this immutable configuration.
    pub fn build(self) -> AsyncRelayCommand {
        AsyncRelayCommand::from_parts(
            self.action,
            CommandGate::shared(self.predicate, self.reason),
            self.triggers,
            self.throw_on_cancel,
            self.tracking,
        )
    }
}

#[derive(Clone, Default)]
/// A fluent builder for [`RelayCommand`].
pub struct RelayCommandBuilder {
    action: Option<RelayAction<()>>,
    predicate: Option<CommandPredicate>,
    reason: Option<CommandBlockedReason>,
    triggers: Vec<(MessageHub, Option<TriggerFilter>)>,
    tracking: PredicateTracking,
}

impl RelayCommandBuilder {
    /// Sets the optional command action.
    ///
    /// See [Nested execution](RelayCommand#nested-execution) for an `execute`
    /// made while `action` runs.
    pub fn action<F>(mut self, mut action: F) -> Self
    where
        F: FnMut() + Send + 'static,
    {
        self.action = Some(RelayAction::exclusive(move |()| action()));
        self
    }

    /// Sets a shared action that runs with no lock held, so a nested or
    /// concurrent `execute` runs at once, as in the other flavors.
    pub(crate) fn shared_action<F>(mut self, action: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.action = Some(RelayAction::shared(move |()| action()));
        self
    }

    /// Sets the optional execution predicate.
    pub fn can_execute<F>(mut self, predicate: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.predicate = Some(Arc::new(predicate));
        self
    }

    /// Sets the optional reason that explains why the command is blocked. See
    /// [`RelayCommand::with_blocked_reason`].
    ///
    /// ```
    /// use vmx::RelayCommand;
    ///
    /// let command = RelayCommand::builder()
    ///     .action(|| {})
    ///     .blocked_reason(|| Some("busy".to_string()))
    ///     .build();
    /// assert!(!command.can_execute());
    /// assert_eq!(command.blocked_reason().as_deref(), Some("busy"));
    /// ```
    pub fn blocked_reason<F>(mut self, reason: F) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        self.reason = Some(Arc::new(reason));
        self
    }

    /// Adds a hub, or another type's change stream, whose messages raise
    /// eligibility changes.
    pub fn trigger(mut self, trigger: impl Into<MessageStream>) -> Self {
        self.triggers.push((trigger.into().hub().clone(), None));
        self
    }

    /// Adds a hub, or another type's change stream, whose messages raise
    /// eligibility changes when `filter` admits them. A filter that panics
    /// admits nothing.
    pub fn trigger_when<F>(mut self, trigger: impl Into<MessageStream>, filter: F) -> Self
    where
        F: Fn(&Message) -> bool + Send + Sync + 'static,
    {
        self.triggers
            .push((trigger.into().hub().clone(), Some(Arc::new(filter))));
        self
    }

    /// Returns the number of configured trigger steps (`trigger` and `trigger_when`).
    pub fn trigger_count(&self) -> usize {
        self.triggers.len()
    }

    /// The command's predicate and reason function run untracked and keep no
    /// dependency set: a command that a VMx library class builds for itself
    /// (R10.10). Its raises still commit its raise node (R10.7).
    pub(crate) fn untracked_predicate(mut self) -> Self {
        self.tracking = PredicateTracking::untracked();
        self
    }

    /// Creates a command and attaches every configured trigger.
    pub fn build(self) -> RelayCommand {
        let core = RelayCore::new("RelayCommand", false, self.tracking);
        let subscriptions = self
            .triggers
            .into_iter()
            .map(|(trigger, filter)| {
                let slot = core.can_execute_changed.clone();
                let natives = core.natives.clone();
                trigger.subscribe(move |message| {
                    if let Some(filter) = &filter {
                        if !evaluate_command_predicate(|| filter(message)) {
                            return;
                        }
                    }
                    // R10.7, R15.2: the raise node commits first, also when
                    // no hub exists.
                    publish_raise(&natives, || {
                        if let Some(hub) = slot.get() {
                            hub.send(can_execute_changed_message(0, "RelayCommand"));
                        }
                    });
                })
            })
            .collect::<Vec<_>>();
        *lock(&core.trigger_subscriptions) = subscriptions;
        RelayCommand {
            action: self.action,
            gate: CommandGate::shared(self.predicate, self.reason),
            core,
            error_stream: CommandErrorStream::new(),
        }
    }
}

impl Command for AsyncRelayCommand {
    /// Same admission check as the inherent [`AsyncRelayCommand::can_execute`].
    fn can_execute(&self) -> bool {
        AsyncRelayCommand::can_execute(self)
    }

    /// Same reason as the inherent [`AsyncRelayCommand::blocked_reason`].
    fn blocked_reason(&self) -> Option<String> {
        AsyncRelayCommand::blocked_reason(self)
    }

    /// Starts fire-and-forget execution and returns without waiting for the
    /// async body; failures are routed to [`AsyncRelayCommand::error_stream`],
    /// as with the inherent [`AsyncRelayCommand::execute`].
    fn execute(&self) {
        AsyncRelayCommand::execute(self);
    }

    /// Returns the same eligibility hub as the inherent method.
    fn can_execute_changed(&self) -> MessageStream {
        AsyncRelayCommand::can_execute_changed(self)
    }

    /// Returns the awaitable entry point. Each call makes one attempt with
    /// the same admission as [`AsyncRelayCommand::execute_async`]: an admitted
    /// task runs on the command's own worker thread, and the returned value
    /// settles after the execution has released admission, with the task's
    /// result (cancellation normalized as for `execute_async`) or as panicked
    /// with the task's panic payload. Nothing is published on
    /// [`error_stream`](AsyncRelayCommand::error_stream). A rejected attempt
    /// settles `Ok(())` at once without starting a thread.
    fn as_async(&self) -> Option<Box<dyn FnOnce() -> AsyncValue<VmxResult<()>> + Send>> {
        let command = self.clone();
        Some(Box::new(move || command.execute_awaitable()))
    }
}

#[derive(Clone)]
/// A command that coordinates an ordered set of child commands.
///
/// It is executable when any child is executable and invokes only executable
/// children in source order.
pub struct CompositeCommand {
    commands: Vec<Arc<dyn Command>>,
    can_execute_changed: MessageHub,
    subscriptions: Arc<Mutex<Vec<Subscription>>>,
    disposed: Arc<AtomicBool>,
    /// The raise node (R10.7, R15.1); zero-sized while tracked predicates
    /// are off. The composite has no frame: it forwards (R10.8).
    natives: Natives,
}

impl CompositeCommand {
    /// Reports whether execution is currently permitted. Delegates to
    /// [`Command::can_execute`], so callers need no `use vmx::Command`.
    pub fn can_execute(&self) -> bool {
        <Self as Command>::can_execute(self)
    }

    /// Executes the command when it admits the call. Delegates to
    /// [`Command::execute`], so callers need no `use vmx::Command`.
    pub fn execute(&self) {
        <Self as Command>::execute(self);
    }

    /// Creates a composite from dynamically dispatched child commands.
    pub fn new(commands: Vec<Arc<dyn Command>>) -> Self {
        let can_execute_changed = MessageHub::new();
        let natives = Natives::default();
        let subscriptions = commands
            .iter()
            .map(|command| {
                let hub = can_execute_changed.clone();
                let natives = natives.clone();
                command.can_execute_changed().subscribe(move |_| {
                    // R10.7, R10.8: a forwarded raise commits the raise node.
                    publish_raise(&natives, || {
                        hub.send(can_execute_changed_message(0, "CompositeCommand"));
                    });
                })
            })
            .collect::<Vec<_>>();
        Self {
            commands,
            can_execute_changed,
            subscriptions: Arc::new(Mutex::new(subscriptions)),
            disposed: Arc::new(AtomicBool::new(false)),
            natives,
        }
    }

    /// Creates a composite from a homogeneous command vector.
    pub fn from_commands<C>(commands: Vec<C>) -> Self
    where
        C: Command + Clone + 'static,
    {
        Self::new(
            commands
                .into_iter()
                .map(|command| Arc::new(command) as Arc<dyn Command>)
                .collect(),
        )
    }

    /// Makes the composite inert (spec §8.4, ADR-0134).
    ///
    /// Idempotent and shared by clones. The child commands stay owned by their
    /// creator; the composite releases its subscriptions to their change hubs,
    /// announces the change once, and completes its own hub.
    pub fn dispose(&self) {
        // R5.7, R16.7: refused inside an evaluation frame.
        let _refused = execution("CompositeCommand::dispose", || {
            if self.disposed.swap(true, Ordering::SeqCst) {
                return;
            }
            let subscriptions = std::mem::take(&mut *lock(&self.subscriptions));
            drop(subscriptions);
            // The final message commits the raise node, which is then dropped
            // with its edges kept (R10.9).
            publish_raise(&self.natives, || {
                self.can_execute_changed
                    .send(can_execute_changed_message(0, "CompositeCommand"));
            });
            self.natives.forget(&[CAN_EXECUTE]);
            self.can_execute_changed.dispose();
        });
    }

    fn is_disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }
}

impl Command for CompositeCommand {
    /// The children are evaluated in the caller's frame; the composite has
    /// no frame of its own (R10.8), and a call inside a frame records its
    /// raise node (R10.7).
    fn can_execute(&self) -> bool {
        let allowed = !self.is_disposed()
            && self
                .commands
                .iter()
                .any(|command| evaluate_command_predicate(|| command.can_execute()))
            && !self.is_disposed();
        record_raise(&self.natives, || self.is_disposed());
        allowed
    }

    /// Returns the first reason that a child sets, in child order, and `None`
    /// while any child can execute (spec `04-commands.md` §8.1, ADR-0331).
    fn blocked_reason(&self) -> Option<String> {
        if self.is_disposed() || self.can_execute() {
            return None;
        }
        for command in &self.commands {
            let reason = reason_text(|| command.blocked_reason());
            // A child's reason read may dispose the composite: the read ends there,
            // with no reason, and no later child is read (spec `04-commands.md` §8.4).
            if self.is_disposed() {
                return None;
            }
            if reason.is_some() {
                return reason;
            }
        }
        None
    }

    fn execute(&self) {
        // R5.7, R16.7: refused inside an evaluation frame, else untracked.
        let _refused = execution("CompositeCommand::execute", || {
            // A child may dispose the composite; no later child runs once
            // disposal is observed (spec §8.4, ADR-0134).
            for command in &self.commands {
                if self.is_disposed() {
                    return;
                }
                if evaluate_command_predicate(|| command.can_execute()) && !self.is_disposed() {
                    command.execute();
                }
            }
        });
    }

    fn can_execute_changed(&self) -> MessageStream {
        self.can_execute_changed.clone().into()
    }
}

/// The change hub of a wrapper command that relays an inner command's hub.
///
/// It forwards each inner change message, sent as the wrapper, and sends one
/// more message when the wrapper is disposed. A subscriber of the inner hub
/// receives no disposal message (spec `04-commands.md` §8.4). When the inner
/// hub completes, for example because the inner command was disposed, the
/// relay hub completes too, so the completion still reaches a wrapper
/// subscriber.
#[derive(Clone)]
struct RelayedChangeHub {
    hub: MessageHub,
    subscription: Arc<Mutex<Option<Subscription>>>,
    sender_name: &'static str,
    /// The wrapper's raise node (R10.7, R15.1), which every send commits
    /// first; zero-sized while tracked predicates are off.
    natives: Natives,
}

impl RelayedChangeHub {
    fn new(source: &MessageHub, sender_name: &'static str) -> Self {
        let hub = MessageHub::new();
        let natives = Natives::default();
        let target = hub.clone();
        let raise_node = natives.clone();
        let completed = hub.clone();
        let subscription = source.subscribe_with_completion(
            move |_| {
                publish_raise(&raise_node, || {
                    target.send(can_execute_changed_message(0, sender_name));
                });
            },
            move || completed.dispose(),
        );
        Self {
            hub,
            subscription: Arc::new(Mutex::new(Some(subscription))),
            sender_name,
            natives,
        }
    }

    fn hub(&self) -> MessageHub {
        self.hub.clone()
    }

    /// R10.7: records the wrapper's raise node, unless `disposed`.
    fn record_raise(&self, disposed: &AtomicBool) {
        record_raise(&self.natives, || disposed.load(Ordering::SeqCst));
    }

    /// The wrapper's own raise, which a settle queues for a decorator's extra
    /// predicate (R10.8): one message unless `disposed`, after the raise node
    /// commits. It captures the hub, the raise node and the flag, never the
    /// decorator (R17.2).
    fn raiser(&self, disposed: &Arc<AtomicBool>) -> Callback {
        let disposed = Arc::clone(disposed);
        let hub = self.hub.clone();
        let natives = self.natives.clone();
        let sender_name = self.sender_name;
        Arc::new(move || {
            if !disposed.load(Ordering::SeqCst) {
                publish_raise(&natives, || {
                    hub.send(can_execute_changed_message(0, sender_name));
                });
            }
        })
    }

    /// Releases the inner subscription, notifies once, and disposes the hub.
    /// The final message commits the raise node, which is then dropped with
    /// its edges kept (R10.9).
    fn close(&self) {
        let subscription = lock(&self.subscription).take();
        drop(subscription);
        publish_raise(&self.natives, || {
            self.hub
                .send(can_execute_changed_message(0, self.sender_name));
        });
        self.natives.forget(&[CAN_EXECUTE]);
        self.hub.dispose();
    }
}

/// The eligibility-change message that a command or composed view-model sends.
/// Every flavor-internal sender of `can_execute_changed` builds it here.
pub(crate) fn can_execute_changed_message(sender_id: usize, sender_name: &str) -> Message {
    Message::Custom {
        sender_id,
        sender_name: sender_name.into(),
        name: "can_execute_changed".to_string(),
    }
}

#[derive(Clone)]
/// A command decorator with optional additional predicate and side actions.
pub struct DecoratorCommand<C: Command + Clone> {
    inner: C,
    predicate: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pre: Option<Arc<dyn Fn() + Send + Sync>>,
    post: Option<Arc<dyn Fn() + Send + Sync>>,
    can_execute_changed: RelayedChangeHub,
    disposed: Arc<AtomicBool>,
    /// The frame of the extra predicate (R10.8); zero-sized while tracked
    /// predicates are off.
    tracking: CommandTracking,
}

impl<C: Command + Clone> DecoratorCommand<C> {
    /// Reports whether execution is currently permitted. Delegates to
    /// [`Command::can_execute`], so callers need no `use vmx::Command`.
    pub fn can_execute(&self) -> bool {
        <Self as Command>::can_execute(self)
    }

    /// Executes the command when it admits the call. Delegates to
    /// [`Command::execute`], so callers need no `use vmx::Command`.
    pub fn execute(&self) {
        <Self as Command>::execute(self);
    }

    /// Wraps `inner` with optional predicate, pre-action, and post-action.
    pub fn new<FPre, FPost, FPred>(
        inner: C,
        predicate: Option<FPred>,
        pre: Option<FPre>,
        post: Option<FPost>,
    ) -> Self
    where
        FPre: Fn() + Send + Sync + 'static,
        FPost: Fn() + Send + Sync + 'static,
        FPred: Fn() -> bool + Send + Sync + 'static,
    {
        let can_execute_changed =
            RelayedChangeHub::new(inner.can_execute_changed().hub(), "DecoratorCommand");
        // R10.8: only an extra predicate has a frame.
        let tracking = CommandTracking::new(
            "DecoratorCommand",
            false,
            if predicate.is_some() {
                PredicateTracking::default()
            } else {
                PredicateTracking::untracked()
            },
        );
        Self {
            inner,
            predicate: predicate.map(|p| Arc::new(p) as Arc<dyn Fn() -> bool + Send + Sync>),
            pre: pre.map(|p| Arc::new(p) as Arc<dyn Fn() + Send + Sync>),
            post: post.map(|p| Arc::new(p) as Arc<dyn Fn() + Send + Sync>),
            can_execute_changed,
            disposed: Arc::new(AtomicBool::new(false)),
            tracking,
        }
    }

    /// Makes the decorator inert (spec §8.4, ADR-0134).
    ///
    /// Idempotent and shared by clones. The inner command stays owned by its
    /// creator. The decorator releases its subscription to the inner change
    /// hub, announces the change once on its own hub, and completes that hub.
    /// Subscribers of the inner command receive nothing.
    pub fn dispose(&self) {
        // R5.7, R16.7: refused inside an evaluation frame.
        let _refused = execution("DecoratorCommand::dispose", || {
            if !self.disposed.swap(true, Ordering::SeqCst) {
                // R10.9: the extra predicate's set goes first.
                self.tracking.release();
                self.can_execute_changed.close();
            }
        });
    }

    fn is_disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }

    fn execute_now(&self) {
        if !self.can_execute() {
            return;
        }
        if let Some(pre) = &self.pre {
            pre();
        }
        // The pre-action may dispose the decorator: skip the inner command but
        // keep the admitted pre/post pair balanced (spec §8.4, ADR-0134).
        // A panicking inner command still runs the post-action once, and the
        // panic then continues (CMDD-013, every exit path).
        let outcome = if self.is_disposed() {
            Ok(())
        } else {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.inner.execute()))
        };
        // post runs once on every exit path; a panic from post is caught so the
        // inner panic wins (spec §8.4).
        let post_outcome = match &self.post {
            Some(post) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| post())),
            None => Ok(()),
        };
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
        if let Err(panic) = post_outcome {
            std::panic::resume_unwind(panic);
        }
    }

    /// False for a decorator with no extra predicate, which has no frame
    /// (R10.8) (tests only).
    #[cfg(test)]
    pub(crate) fn is_predicate_tracked(&self) -> bool {
        self.tracking.is_predicate_tracked()
    }
}

impl<C: Command + Clone> Command for DecoratorCommand<C> {
    /// The extra predicate runs in the decorator's frame; the inner command
    /// is evaluated untracked, because the decorator forwards its raises
    /// (R10.8). A call inside a frame records the decorator's raise node
    /// (R10.7).
    fn can_execute(&self) -> bool {
        // The inner and extra predicates may dispose the decorator.
        let allowed = !self.is_disposed()
            && evaluate_command_predicate(|| forwarded(|| self.inner.can_execute()))
            && self
                .predicate
                .as_ref()
                .map(|predicate| {
                    self.tracking.evaluate(
                        || self.can_execute_changed.raiser(&self.disposed),
                        || evaluate_command_predicate(|| predicate()),
                    )
                })
                .unwrap_or(true)
            && !self.is_disposed();
        self.can_execute_changed.record_raise(&self.disposed);
        allowed
    }

    fn execute(&self) {
        // R5.7, R16.7: refused inside an evaluation frame, else untracked.
        let _refused = execution("DecoratorCommand::execute", || self.execute_now());
    }

    /// Returns the inner command's reason, and `None` once the decorator is
    /// disposed (spec `04-commands.md` §8.2, ADR-0331). The inner command is
    /// read untracked (R10.8).
    fn blocked_reason(&self) -> Option<String> {
        if self.is_disposed() {
            return None;
        }
        let reason = reason_text(|| forwarded(|| self.inner.blocked_reason()));
        self.can_execute_changed.record_raise(&self.disposed);
        // A disposal during the call leaves the decorator inert, with no reason.
        if self.is_disposed() {
            None
        } else {
            reason
        }
    }

    /// Returns the decorator's own change hub. It relays the inner command's
    /// changes and adds one message at disposal (spec §8.4).
    fn can_execute_changed(&self) -> MessageStream {
        self.can_execute_changed.hub().into()
    }
}

#[derive(Clone)]
/// A command decorator that executes only after asynchronous confirmation.
///
/// Panics from fire-and-forget confirmation or confirmed execution are
/// isolated and published on [`error_stream`](Self::error_stream).
///
/// A fire-and-forget [`execute`](Command::execute) may call `confirm` before
/// it returns, but it never runs the inner command inside its own call (spec
/// `04-commands.md` §8.3.1, ADR-0195). A confirmation that has already
/// settled runs the inner command on a VMx worker thread. A pending one runs
/// it on the thread that settles the confirmation. VMx does not marshal it to
/// the caller's thread (spec `11-threading.md` §3.1).
///
/// An inner command whose [`Command::as_async`] returns an entry point, such
/// as an [`AsyncRelayCommand`] or another confirmation decorator, is
/// asynchronous: an awaited [`execute_async`](Self::execute_async) completes
/// when the inner operation completes, while a fire-and-forget
/// [`execute`](Command::execute) starts it through the inner's own `execute`,
/// so the inner reports its failures on its own error stream (spec
/// `04-commands.md` §8.3.2, ADR-0145). The decorator never cancels or
/// disposes the inner command.
pub struct ConfirmationDecoratorCommand<C: Command + Clone> {
    inner: C,
    confirm: Arc<dyn Fn() -> AsyncValue<bool> + Send + Sync>,
    errors: MessageHub,
    error_stream: CommandErrorStream,
    can_execute_changed: RelayedChangeHub,
    disposed: Arc<AtomicBool>,
}

/// Executor-neutral completion returned by
/// [`ConfirmationDecoratorCommand::execute_async`].
///
/// The handle implements [`Future`] and exposes blocking [`join`](Self::join)
/// plus non-blocking [`is_finished`](Self::is_finished) conveniences without
/// creating a native worker thread.
///
/// A failed execution ends with a payload: the original panic payload when
/// `confirm` or the inner command panicked, or the original [`VmxError`] when
/// an asynchronous inner operation failed. [`join`](Self::join) returns that
/// payload as `Err`, and `.await` resumes it as a panic. Call the decorator's
/// [`Command::as_async`] entry point instead to receive an inner failure as a
/// [`VmxResult`].
///
/// # Migration from the pre-publication API
///
/// Before Rust 0.27.0, `execute_async` returned
/// `std::thread::JoinHandle<()>` and retained one operating-system thread for
/// every unresolved confirmation. Rust 0.27.0 intentionally changes that
/// concrete return type to `ConfirmationExecution`. Inferred callers using
/// `.join()` keep the same call shape; callers that named `JoinHandle<()>`
/// should use this type and may also `.await` it. `is_finished()` is retained
/// as a truthful compatibility-shaped poll. There is no `thread()` accessor
/// because no native worker exists.
pub struct ConfirmationExecution {
    completion: AsyncValue<VmxResult<()>>,
}

impl ConfirmationExecution {
    /// Blocks until execution completes, returning the original panic payload
    /// or the asynchronous inner operation's [`VmxError`] as `Err`.
    pub fn join(self) -> std::thread::Result<()> {
        match self.completion.wait_result() {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(Box::new(error)),
            Err(panic) => Err(panic
                .take_payload()
                .unwrap_or_else(|| Box::new(panic.message().to_string()))),
        }
    }

    /// Reports whether the confirmation flow has reached a terminal outcome.
    ///
    /// This mirrors the useful polling shape of `JoinHandle::is_finished`
    /// without implying that a native thread exists.
    pub fn is_finished(&self) -> bool {
        self.completion.try_result().is_some()
    }
}

impl Future for ConfirmationExecution {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        // A panicked completion re-raises its original payload while polled.
        match Pin::new(&mut self.completion).poll(context) {
            Poll::Ready(Ok(())) => Poll::Ready(()),
            Poll::Ready(Err(error)) => resume_unwind(Box::new(error)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<C: Command + Clone + 'static> ConfirmationDecoratorCommand<C> {
    /// Reports whether execution is currently permitted. Delegates to
    /// [`Command::can_execute`], so callers need no `use vmx::Command`.
    pub fn can_execute(&self) -> bool {
        <Self as Command>::can_execute(self)
    }

    /// Executes the command when it admits the call. Delegates to
    /// [`Command::execute`], so callers need no `use vmx::Command`.
    pub fn execute(&self) {
        <Self as Command>::execute(self);
    }

    /// Creates a confirmation gate around `inner`.
    pub fn new<F>(inner: C, confirm: F) -> Self
    where
        F: Fn() -> AsyncValue<bool> + Send + Sync + 'static,
    {
        let can_execute_changed = RelayedChangeHub::new(
            inner.can_execute_changed().hub(),
            "ConfirmationDecoratorCommand",
        );
        Self {
            inner,
            confirm: Arc::new(confirm),
            errors: MessageHub::new(),
            error_stream: CommandErrorStream::new(),
            can_execute_changed,
            disposed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns the hub that announces isolated execution failures.
    ///
    /// Each failure arrives as a `Message::Custom` named `"error"` with no
    /// payload. Use [`error_stream`](Self::error_stream) to receive it as a
    /// [`VmxError`].
    #[deprecated(
        since = "0.31.0",
        note = "carries only an \"error\" marker; use `error_stream()`, which delivers a `VmxError`"
    )]
    pub fn errors(&self) -> MessageStream {
        self.errors.clone().into()
    }

    /// Returns the typed stream of isolated fire-and-forget failures.
    ///
    /// A panic from `confirm` or from the confirmed inner execution arrives as
    /// [`VmxError::Other`] carrying the panic message. The panic payload itself
    /// is not clonable, so it stays with
    /// [`execute_async`](Self::execute_async), whose
    /// [`join`](ConfirmationExecution::join) returns it unchanged (ADR-0137).
    ///
    /// An asynchronous inner command started by a fire-and-forget
    /// [`execute`](Command::execute) reports its own failures on its own error
    /// stream, and an awaited inner failure goes to the awaiter; neither
    /// appears here (spec `04-commands.md` §8.3.2).
    pub fn error_stream(&self) -> CommandErrorStream {
        self.error_stream.clone()
    }

    /// Runs the confirmation flow and returns an executor-neutral completion.
    ///
    /// The completion settles at once for a disabled or disposed decorator,
    /// when `confirm` resolves `false`, or when the decorator was disposed
    /// while the confirmation was pending; none of these invokes the inner
    /// command. After a `true` confirmation the inner command is invoked
    /// exactly once: an asynchronous inner through its [`Command::as_async`]
    /// entry point, so the completion settles when the inner operation
    /// finishes, and a synchronous inner through [`Command::execute`], so it
    /// settles when that call returns (spec `04-commands.md` §8.3.2,
    /// ADR-0145).
    ///
    /// The inner command keeps its own admission and cancellation: a busy
    /// [`AsyncRelayCommand`] drops the call and the completion settles at
    /// once, and cancelling the inner settles it with the inner's own
    /// outcome. Disposing the decorator after the inner has started neither
    /// cancels nor disposes it, and the completion still settles when the
    /// inner operation does.
    ///
    /// Failures go to the caller, never to
    /// [`error_stream`](Self::error_stream); see [`ConfirmationExecution`].
    pub fn execute_async(&self) -> ConfirmationExecution {
        ConfirmationExecution {
            completion: self.execute_awaitable(),
        }
    }

    /// The awaited flow behind [`execute_async`](Self::execute_async) and the
    /// [`Command::as_async`] entry point. Inside an evaluation frame, which
    /// it marks failed, it resolves to the write error and runs nothing;
    /// otherwise it starts untracked (R5.7, R16.7).
    fn execute_awaitable(&self) -> AsyncValue<VmxResult<()>> {
        execution("ConfirmationDecoratorCommand::execute_async", || {
            self.start_awaitable()
        })
        .unwrap_or_else(|error| AsyncValue::ready(Err(error)))
    }

    fn start_awaitable(&self) -> AsyncValue<VmxResult<()>> {
        if self.disposed.load(Ordering::SeqCst) || !self.can_execute() {
            return AsyncValue::ready(Ok(()));
        }
        let decision = match catch_unwind(AssertUnwindSafe(|| (self.confirm)())) {
            Ok(decision) => decision,
            Err(payload) => return AsyncValue::panicked(payload),
        };
        let command = self.clone();
        // `and_then` runs on the thread that resolves the confirmation, with
        // no lock held. A panicked confirmation (ADR-0138) or a panicking
        // synchronous inner settles the result as panicked with its payload.
        decision.and_then(move |confirmed| {
            // Disposal while the confirmation was pending starts no inner
            // work (spec §8.4, ADR-0134).
            if !confirmed || command.disposed.load(Ordering::SeqCst) {
                return AsyncValue::ready(Ok(()));
            }
            match command.inner.as_async() {
                Some(start) => start(),
                None => {
                    command.inner.execute();
                    AsyncValue::ready(Ok(()))
                }
            }
        })
    }

    /// Makes the decorator inert and disposes its error hub and stream.
    ///
    /// The decorator also releases its subscription to the inner change hub,
    /// announces the change once on its own hub, and completes that hub
    /// (spec §8.4). Subscribers of the inner command receive nothing.
    pub fn dispose(&self) {
        // R5.7, R16.7: refused inside an evaluation frame.
        let _refused = execution("ConfirmationDecoratorCommand::dispose", || {
            self.dispose_now()
        });
    }

    /// The disposal that a library operation makes, which is not refused
    /// (R5.7).
    pub(crate) fn dispose_now(&self) {
        if !self.disposed.swap(true, Ordering::SeqCst) {
            self.can_execute_changed.close();
            self.errors.dispose();
            self.error_stream.dispose();
        }
    }

    fn execute_now(&self) {
        if self.disposed.load(Ordering::SeqCst) || !self.can_execute() {
            return;
        }
        let decision = match catch_unwind(AssertUnwindSafe(|| (self.confirm)())) {
            Ok(decision) => decision,
            Err(payload) => {
                self.publish_error(panic_error(payload.as_ref()));
                return;
            }
        };
        let command = self.clone();
        // The inner command never runs inside this call, also when the
        // confirmation has already settled (spec/04 §8.3.1, ADR-0195).
        decision.when_settled_off_caller(move |decision| match decision {
            Ok(confirmed) => command.execute_after(confirmed),
            Err(panic) => command.publish_error(VmxError::Other(format!(
                "command panicked: {}",
                panic.message()
            ))),
        });
    }

    fn execute_after(&self, confirmed: bool) {
        if !confirmed || self.disposed.load(Ordering::SeqCst) {
            return;
        }
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.inner.execute())) {
            self.publish_error(panic_error(payload.as_ref()));
        }
    }

    fn publish_error(&self, error: VmxError) {
        if self.disposed.load(Ordering::SeqCst) {
            return;
        }
        self.error_stream.publish(error);
        self.errors.send(Message::Custom {
            sender_id: 0,
            sender_name: "ConfirmationDecoratorCommand".into(),
            name: "error".to_string(),
        });
    }
}

impl<C: Command + Clone + 'static> Command for ConfirmationDecoratorCommand<C> {
    /// The decorator has no predicate and no frame of its own (R10.8); a
    /// call inside a frame records its raise node (R10.7).
    fn can_execute(&self) -> bool {
        let allowed = !self.disposed.load(Ordering::SeqCst)
            && evaluate_command_predicate(|| self.inner.can_execute())
            && !self.disposed.load(Ordering::SeqCst);
        self.can_execute_changed.record_raise(&self.disposed);
        allowed
    }

    /// Returns the inner command's reason, and `None` once the decorator is
    /// disposed (spec `04-commands.md` §8.3, ADR-0331).
    fn blocked_reason(&self) -> Option<String> {
        if self.disposed.load(Ordering::SeqCst) {
            return None;
        }
        let reason = reason_text(|| self.inner.blocked_reason());
        self.can_execute_changed.record_raise(&self.disposed);
        // A disposal during the call leaves the decorator inert, with no reason.
        if self.disposed.load(Ordering::SeqCst) {
            None
        } else {
            reason
        }
    }

    fn execute(&self) {
        // R5.7, R16.7: refused inside an evaluation frame, else untracked.
        let _refused = execution("ConfirmationDecoratorCommand::execute", || {
            self.execute_now();
        });
    }

    /// Returns the decorator's own change hub. It relays the inner command's
    /// changes and adds one message at disposal (spec §8.4).
    fn can_execute_changed(&self) -> MessageStream {
        self.can_execute_changed.hub().into()
    }

    /// Returns the awaitable entry point: each call runs the same flow as
    /// [`ConfirmationDecoratorCommand::execute_async`], and the returned value
    /// settles with `Ok(())`, with an asynchronous inner operation's
    /// [`VmxError`] unchanged, or as panicked with the payload of a panicking
    /// `confirm` or inner command. A wrapping confirmation decorator uses it
    /// to await this decorator's confirmation and inner operation.
    fn as_async(&self) -> Option<Box<dyn FnOnce() -> AsyncValue<VmxResult<()>> + Send>> {
        let command = self.clone();
        Some(Box::new(move || command.execute_awaitable()))
    }
}

#[cfg(test)]
pub(crate) mod test_execution {
    use super::{lock, Arc, AsyncRelayCommand, Mutex, VmxResult};
    use std::{sync::mpsc, thread::JoinHandle};

    #[derive(Default)]
    pub(crate) struct Collector {
        handles: Mutex<Vec<JoinHandle<VmxResult<()>>>>,
        results: Mutex<Vec<VmxResult<()>>>,
        registered: Mutex<Option<mpsc::Sender<()>>>,
    }

    impl Collector {
        pub(super) fn register(&self, handle: JoinHandle<VmxResult<()>>) {
            lock(&self.handles).push(handle);
            if let Some(sender) = lock(&self.registered).as_ref() {
                let _ = sender.send(());
            }
        }

        pub(super) fn record(&self, result: VmxResult<()>) {
            lock(&self.results).push(result);
        }
    }

    pub(crate) struct Registration {
        command: AsyncRelayCommand,
        collector: Arc<Collector>,
        pub(crate) registered: mpsc::Receiver<()>,
    }

    impl Registration {
        pub(crate) fn new(command: AsyncRelayCommand) -> Self {
            let (sender, registered) = mpsc::channel();
            let collector = Arc::new(Collector::default());
            *lock(&collector.registered) = Some(sender);
            {
                let mut slot = lock(&command.test_executions);
                assert!(slot.is_none(), "command already observed");
                *slot = Some(collector.clone());
            }
            Self {
                command,
                collector,
                registered,
            }
        }

        // Call after all execute callers exit. Join outside both locks, and do
        // not stop collecting failures when an earlier worker failed.
        pub(crate) fn join_all(&self) -> (usize, Vec<VmxResult<()>>, Vec<String>) {
            let handles = std::mem::take(&mut *lock(&self.collector.handles));
            let count = handles.len();
            let mut failures = Vec::new();
            for handle in handles {
                match handle.join() {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => failures.push(format!("worker error: {error:?}")),
                    Err(_) => failures.push("worker panicked".to_string()),
                }
            }
            (
                count,
                std::mem::take(&mut *lock(&self.collector.results)),
                failures,
            )
        }
    }

    #[test]
    fn collected_executions_retain_raw_errors_and_panics_and_are_scoped() {
        let cancelled = AsyncRelayCommand::new(|token| {
            token.cancel();
            Err(super::VmxError::Cancelled)
        });
        let registration = Registration::new(cancelled.clone());
        let unrelated = AsyncRelayCommand::new(|_| Ok(()));
        unrelated.execute_async().join().unwrap().unwrap();
        assert!(registration.registered.try_recv().is_err());
        cancelled.clone().execute();
        registration
            .registered
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let (count, raw, failures) = registration.join_all();
        assert_eq!(count, 1);
        assert_eq!(raw, vec![Err(super::VmxError::Cancelled)]);
        assert!(
            failures.is_empty(),
            "normalized fire-and-forget result is Ok"
        );
        drop(registration);
        // Dropping registration removes the command-scoped observer.
        let replacement = Registration::new(cancelled);
        assert_eq!(replacement.join_all().0, 0);

        let panicking = AsyncRelayCommand::new(|_| panic!("action panic for collector test"));
        let registration = Registration::new(panicking.clone());
        panicking.execute();
        registration
            .registered
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let (count, raw, failures) = registration.join_all();
        assert_eq!(count, 1);
        // A fire-and-forget panic becomes an error result (spec/04 §10.4).
        assert_eq!(
            raw,
            vec![Err(super::VmxError::Other(
                "command panicked: action panic for collector test".to_string()
            ))]
        );
        assert!(failures.is_empty(), "the worker no longer panics");
    }

    impl Drop for Registration {
        fn drop(&mut self) {
            *lock(&self.command.test_executions) = None;
            let (_, results, failures) = self.join_all();
            if !failures.is_empty() || results.iter().any(Result::is_err) {
                eprintln!("test command cleanup failures: {failures:?}; raw results: {results:?}");
            }
        }
    }
}

#[cfg(test)]
mod worker_tests {
    use super::{
        AsyncRelayCommand, AsyncValue, Command, ConfirmationDecoratorCommand, RelayCommand,
    };
    use crate::sync_support::worker_spawns;
    use std::sync::{mpsc, Mutex};
    use std::time::Duration;

    const CALLS: usize = 100;
    const BOUND: Duration = Duration::from_secs(5);

    fn workers_for_repeated_execute(command: &AsyncRelayCommand) -> usize {
        worker_spawns::counted(|| {
            for _ in 0..CALLS {
                command.execute();
            }
        })
        .1
    }

    #[test]
    fn rejected_fire_and_forget_execution_spawns_no_worker() {
        let missing_action = AsyncRelayCommand::noop();
        let false_predicate = AsyncRelayCommand::new(|_| Ok(())).with_can_execute(|| false);
        let disposed = AsyncRelayCommand::new(|_| Ok(()));
        disposed.dispose();

        assert_eq!(
            workers_for_repeated_execute(&missing_action),
            0,
            "missing action"
        );
        assert_eq!(
            workers_for_repeated_execute(&false_predicate),
            0,
            "false predicate"
        );
        assert_eq!(workers_for_repeated_execute(&disposed), 0, "disposed");
    }

    #[test]
    fn fire_and_forget_execution_while_busy_spawns_no_worker() {
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let (started_sender, started) = mpsc::channel();
        let command = AsyncRelayCommand::new(move |_| {
            let _ = started_sender.send(());
            let _ = released.lock().unwrap().recv();
            Ok(())
        });

        let (running, admitted) = worker_spawns::counted(|| command.execute_async());
        started
            .recv_timeout(BOUND)
            .expect("the admitted body started");
        let busy = workers_for_repeated_execute(&command);
        release.send(()).unwrap();
        running.join().unwrap().unwrap();

        assert_eq!((admitted, busy), (1, 0));
        assert!(started.try_recv().is_err(), "a busy call ran the body");
    }

    #[test]
    fn accepted_fire_and_forget_execution_spawns_one_worker() {
        let (finished_sender, finished) = mpsc::channel();
        let command = AsyncRelayCommand::new(move |_| {
            let _ = finished_sender.send(());
            Ok(())
        });

        let ((), workers) = worker_spawns::counted(|| command.execute());
        finished.recv_timeout(BOUND).expect("the body ran");

        assert_eq!(workers, 1);
    }

    #[test]
    fn rejected_internal_awaited_execution_spawns_no_worker() {
        let command = AsyncRelayCommand::noop();

        let (result, workers) = worker_spawns::counted(|| command.execute_and_join());

        assert_eq!(result.unwrap(), Ok(()));
        assert_eq!(workers, 0);
    }

    #[test]
    fn rejected_awaited_execution_still_returns_a_completed_handle() {
        let command = AsyncRelayCommand::noop();

        let (handle, workers) = worker_spawns::counted(|| command.execute_async());

        assert_eq!(handle.join().unwrap(), Ok(()));
        assert_eq!(workers, 1, "JoinHandle can only come from a spawned thread");
    }

    #[test]
    fn rejected_awaitable_entry_point_spawns_no_worker() {
        let command = AsyncRelayCommand::noop();
        let start = command
            .as_async()
            .expect("an async command has an entry point");

        let (completion, workers) = worker_spawns::counted(start);

        assert_eq!(completion.try_get(), Some(Ok(())));
        assert_eq!(workers, 0);
    }

    // Spec §8.3.2: the decorator starts no task of its own to run or watch an
    // asynchronous inner, on either path; only the inner's worker runs. The
    // fire-and-forget half resolves a pending confirmation on this thread, so
    // the inner starts here and its worker is counted here.
    #[test]
    fn confirmation_over_an_async_inner_spawns_only_the_inner_worker() {
        let (finished_sender, finished) = mpsc::channel();
        let inner = AsyncRelayCommand::new(move |_| {
            let _ = finished_sender.send(());
            Ok(())
        });
        let awaited = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));
        let confirmation = AsyncValue::pending();
        let fire_and_forget = ConfirmationDecoratorCommand::new(inner, {
            let confirmation = confirmation.clone();
            move || confirmation.clone()
        });

        let (execution, awaited_workers) = worker_spawns::counted(|| awaited.execute_async());
        execution.join().expect("the awaited execution succeeded");
        finished.recv_timeout(BOUND).expect("the awaited body ran");
        // The awaited execution settles after the inner released admission,
        // so the fire-and-forget call is admitted.
        let (resolved, fire_and_forget_workers) = worker_spawns::counted(|| {
            fire_and_forget.execute();
            confirmation.resolve(true)
        });
        assert!(resolved, "the confirmation was still pending");
        finished
            .recv_timeout(BOUND)
            .expect("the fire-and-forget body ran");

        assert_eq!((awaited_workers, fire_and_forget_workers), (1, 1));
    }

    // Spec §8.3.1, ADR-0195: a settled confirmation runs the inner command on
    // one VMx worker, never inside `execute()`. A pending one runs it on the
    // thread that settles the confirmation.
    #[test]
    fn fire_and_forget_confirmation_never_runs_the_inner_on_the_calling_thread() {
        let caller = std::thread::current().id();
        let (ran_sender, ran) = mpsc::channel();
        let inner = RelayCommand::new(move || {
            let _ = ran_sender.send(std::thread::current().id());
        });
        let settled = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));

        let ((), workers) = worker_spawns::counted(|| settled.execute());
        let ran_on = ran.recv_timeout(BOUND).expect("the inner command ran");

        assert_ne!(ran_on, caller);
        assert_eq!(workers, 1);

        let confirmation = AsyncValue::pending();
        let pending = ConfirmationDecoratorCommand::new(inner, {
            let confirmation = confirmation.clone();
            move || confirmation.clone()
        });
        let ((), workers) = worker_spawns::counted(|| pending.execute());
        assert!(
            ran.try_recv().is_err(),
            "a pending confirmation runs nothing"
        );
        let settler = std::thread::spawn(move || {
            confirmation.resolve(true);
            std::thread::current().id()
        })
        .join()
        .expect("the settling thread finished");

        assert_eq!(ran.recv_timeout(BOUND), Ok(settler));
        assert_eq!(workers, 0);
    }
}

#[cfg(test)]
mod settlement_tests {
    use super::{lock, Arc, AsyncValue, Mutex, ReleaseWaiters, Settlement, WaiterContinuations};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::task::{Context, Wake, Waker};
    use std::time::Duration;

    fn in_flight() -> Arc<Settlement> {
        Arc::new(Settlement(Mutex::new(Some(Vec::new()))))
    }

    fn retained(settlement: &Settlement) -> usize {
        lock(&settlement.0).as_ref().map_or(0, Vec::len)
    }

    #[test]
    fn dropped_handles_are_not_retained_while_the_execution_runs() {
        let settlement = in_flight();
        let held: Vec<AsyncValue<()>> = (0..3).map(|_| settlement.handle()).collect();
        for _ in 0..10_000 {
            drop(settlement.handle());
        }
        assert!(retained(&settlement) < 32, "{}", retained(&settlement));

        drop(ReleaseWaiters {
            settlement,
            continuations: Arc::default(),
        });
        assert!(held.iter().all(|handle| handle.try_get().is_some()));
    }

    /// A waker whose drop asks the settlement for a handle, as user code can.
    struct AsksOnDrop(Arc<Settlement>, Arc<AtomicUsize>);

    impl Wake for AsksOnDrop {
        fn wake(self: Arc<Self>) {
            unreachable!("the execution of this test does not end");
        }
    }

    impl Drop for AsksOnDrop {
        fn drop(&mut self) {
            drop(self.0.handle());
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn the_waker_of_a_pruned_handle_drops_outside_the_lock() {
        let (done, finished) = mpsc::channel();
        let dropped = Arc::new(AtomicUsize::new(0));
        let counted = dropped.clone();
        // On a thread of its own: with the lock held, the drop never returns.
        std::thread::spawn(move || {
            let settlement = in_flight();
            for _ in 0..100 {
                let mut handle = settlement.handle();
                let waker = Waker::from(Arc::new(AsksOnDrop(settlement.clone(), counted.clone())));
                let mut context = Context::from_waker(&waker);
                assert!(Pin::new(&mut handle).poll(&mut context).is_pending());
            }
            done.send(()).unwrap();
        });
        finished
            .recv_timeout(Duration::from_secs(30))
            .expect("a pruned waker was dropped under the lock");
        assert!(dropped.load(Ordering::SeqCst) > 0, "no handle was pruned");
    }

    #[test]
    fn a_dropped_handle_with_a_continuation_is_retained() {
        let settlement = in_flight();
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = ran.clone();
        drop(settlement.handle().map(move |()| {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        for _ in 0..100 {
            drop(settlement.handle());
        }
        let continuations = Arc::<WaiterContinuations>::default();
        drop(ReleaseWaiters {
            settlement: settlement.clone(),
            continuations: continuations.clone(),
        });

        assert_eq!(retained(&settlement), 0);
        assert_eq!(settlement.handle().try_get(), Some(()));
        assert_eq!(ran.load(Ordering::SeqCst), 0, "left to the last owner");
        drop(continuations);
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
mod cancellation_listener_tests {
    use super::CancellationToken;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    type Listener = Arc<dyn Fn() + Send + Sync>;

    fn counting_listener() -> (Arc<AtomicUsize>, Listener) {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        (
            calls,
            Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }),
        )
    }

    #[test]
    fn a_listener_runs_once_when_the_token_is_cancelled() {
        let token = CancellationToken::new();
        let (calls, listener) = counting_listener();
        let _registration = token.on_cancel(listener).expect("registered");

        token.clone().cancel();
        token.cancel();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_already_cancelled_token_keeps_no_listener() {
        let token = CancellationToken::new();
        token.cancel();
        let (calls, listener) = counting_listener();

        assert!(token.on_cancel(listener.clone()).is_none());

        assert_eq!(Arc::strong_count(&listener), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn dropping_the_registration_removes_the_listener() {
        let token = CancellationToken::new();
        let (calls, listener) = counting_listener();

        drop(token.on_cancel(listener.clone()));
        token.cancel();

        assert_eq!(Arc::strong_count(&listener), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_panicking_listener_does_not_stop_the_others() {
        let token = CancellationToken::new();
        let _panicking = token.on_cancel(Arc::new(|| panic!("listener failed")));
        let (calls, listener) = counting_listener();
        let _counting = token.on_cancel(listener);

        token.cancel();

        assert!(token.is_cancelled());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
mod relay_core_tests {
    use crate::{Message, MessageHub, RelayCommand};
    use std::sync::{Arc, Mutex};

    /// #1932: a trigger emission and a raise both name the sender `RelayCommand`.
    #[test]
    fn trigger_and_raise_name_the_same_sender() {
        let trigger = MessageHub::new();
        let command = RelayCommand::builder().trigger(trigger.clone()).build();
        let senders = Arc::new(Mutex::new(Vec::new()));
        let recorded = senders.clone();
        let _subscription = command.can_execute_changed().subscribe(move |message| {
            recorded
                .lock()
                .unwrap()
                .push(message.sender_name().to_string());
        });

        trigger.send(Message::Custom {
            sender_id: 0,
            sender_name: "Trigger".into(),
            name: "changed".to_string(),
        });
        command.raise_can_execute_changed();

        assert_eq!(*senders.lock().unwrap(), ["RelayCommand", "RelayCommand"]);
    }
}

#[cfg(test)]
mod blocked_reason_tests {
    use super::{AsyncRelayCommand, RelayCommand, RelayCommandOf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// Blocked-reason rule 4: a panicking reason function blocks the command and
    /// reports no reason, as a panicking predicate does, and nothing propagates.
    #[test]
    fn a_panicking_reason_blocks_and_reports_no_reason() {
        let relay = RelayCommand::new(|| panic!("the action must not run"))
            .with_blocked_reason(|| panic!("reason"));
        let parameterized = RelayCommandOf::<i32>::new(|_| panic!("the action must not run"))
            .with_blocked_reason(|_| panic!("reason"));
        let asynchronous = AsyncRelayCommand::new(|_| panic!("the action must not run"))
            .with_blocked_reason(|| panic!("reason"));

        assert!(!relay.can_execute());
        assert_eq!(relay.blocked_reason(), None);
        relay.execute();
        assert!(!parameterized.can_execute(&1));
        assert_eq!(parameterized.blocked_reason(&1), None);
        parameterized.execute(1);
        assert!(!asynchronous.can_execute());
        assert_eq!(asynchronous.blocked_reason(), None);
        asynchronous.execute();
    }

    /// Blocked-reason rules 2 and 3: a failing predicate skips the reason in
    /// `can_execute` and `execute`, while `blocked_reason` still consults it.
    #[test]
    fn a_failing_predicate_skips_the_reason_for_admission_only() {
        let calls = Arc::new(AtomicUsize::new(0));
        let reason = {
            let calls = Arc::clone(&calls);
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Some("busy".to_string())
            }
        };
        let relay = RelayCommand::new(|| {})
            .with_can_execute(|| false)
            .with_blocked_reason(reason.clone());
        let asynchronous = AsyncRelayCommand::new(|_| Ok(()))
            .with_can_execute(|| false)
            .with_blocked_reason(reason);

        assert!(!relay.can_execute());
        relay.execute();
        assert!(!asynchronous.can_execute());
        asynchronous.execute();
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        assert_eq!(relay.blocked_reason().as_deref(), Some("busy"));
        assert_eq!(asynchronous.blocked_reason().as_deref(), Some("busy"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}

#[cfg(all(test, feature = "test-seams"))]
mod relay_command_of_tests {
    use super::*;

    #[test]
    fn dispose_releases_the_trigger_subscriptions() {
        let trigger = MessageHub::new();
        let command = RelayCommandOf::<i32>::builder()
            .trigger(trigger.clone())
            .build();
        assert_eq!(trigger.subscriber_count_for_testing(), 1);

        command.dispose();

        assert_eq!(trigger.subscriber_count_for_testing(), 0);
    }
}
