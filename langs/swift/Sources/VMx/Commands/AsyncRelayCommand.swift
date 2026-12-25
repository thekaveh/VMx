import Combine
//
// AsyncRelayCommand — cancellable async `Command` backed by a Swift Task body.
//
// See spec/04-commands.md §10, ADR-0056.
//
// Two-runtime split (per ADR-0056 §2.1):
// - The cancellable *body* uses **Swift structured concurrency** (Task).
//   The body cooperatively checks `Task.isCancelled` / `try Task.checkCancellation()`.
// - Reactive *channels* (`canExecuteChanged`, `errors`) use **Combine**
//   (PassthroughSubject), consistent with the other Combine-based VMx types.
// - TypeScript uses AbortSignal; C# uses CancellationToken; Swift uses Task
//   cancellation — the conceptual shape is identical (ADR-0006).
//
// Behaviour contract:
// - While executing, `canExecute()` returns false (prevents double-run).
// - `cancel()` cancels the in-flight Task. By default, `executeAsync()` completes
//   normally on cancel (DIA-007 non-throwing default). Opt into `CancellationError`
//   surfacing via `.throwOnCancel()` on the builder.
// - Command-initiated cancellation is the only failure swallowed by default;
//   external (parent-Task) cancellation is always re-raised.
// - Non-cancellation task faults propagate from `executeAsync()` to the awaiter;
//   on the fire-and-forget `execute()` path they route to `errors`.
// - `canExecuteChanged` fires when in-flight state flips (start and finish).
// - `whenIdle()` waits until the run in flight has settled: its body has ended, the
//   in-flight state is clear and the completion `canExecuteChanged` was sent (spec/04 §10.7).
// - `dispose()` is idempotent.
// - A reason function (builder `blockedReason(_:)`, spec/04 §5.1) makes `canExecute()` and the
//   admission of an execution refuse while it returns text; `blockedReason()` reports that text
//   while the command is idle, and reports nil while it is disposed or in flight.
// - Registered reactive state (phase 3b, behind the internal switch): `isExecuting` is a native
//   node (R10.5, R15.1). The admission and the completion commit it after `stateQueue` returns and
//   before they raise `canExecuteChanged` (R15.2); `dispose()` drops it, after the completion's
//   commit when an execution is in flight.
// - Tracked predicates (phase 4, behind the internal switch, CommandTracking.swift): the predicate
//   and the reason function run in the command's frame in `canExecute()` and at admission
//   (R10.2); `isExecuting` stays out of the dependency set. `execute()`, `cancel()` and
//   `dispose()` trap inside an evaluation frame, `executeAsync()` throws `ReactiveError.write`
//   there, and all of them run untracked (R5.7).
//
import Foundation

// MARK: - AsyncCommand Protocol

/// Async, cancellable variant of `Command`. Mirrors `IAsyncCommand` in the
/// C# / TypeScript flavors (spec/04-commands.md §10, ADR-0056).
public protocol AsyncCommand: Command {
    /// True while an execution is in flight.
    var isExecuting: Bool { get }

    /// Awaitable entry-point. Completes when the body finishes, is cancelled,
    /// or faults (non-cancel faults propagate to the awaiter). By default,
    /// command-initiated cancellation completes normally; opt into `CancellationError`
    /// surfacing via the builder's `.throwOnCancel()`.
    func executeAsync() async throws

    /// Requests cancellation of the in-flight task. No-op when idle.
    func cancel()
}

/// The settlement of one admitted execution, and the callers that wait for it (spec/04 §10.7).
/// Read and written on the command's `stateQueue`.
private final class ExecutionSettlement {
    var isSettled = false
    var waiters: [CheckedContinuation<Void, Never>] = []
}

// MARK: - AsyncRelayCommand

/// Cancellable async command. Build via `AsyncRelayCommand.builder()`.
public final class AsyncRelayCommand: AsyncCommand, ReasonedCommand {
    private enum CancellationOrigin {
        case command
        case external
    }

    // MARK: Private storage

    private let body: (() async throws -> Void)?
    private let predicate: (() -> Bool)?
    private let blockedReasonFn: (() -> String?)?
    private let throwOnCancelFlag: Bool
    private let canExecuteChangedSubject = PassthroughSubject<Void, Never>()
    private let errorsSubject = PassthroughSubject<Error, Never>()
    private var triggerCancellables: Set<AnyCancellable> = []
    private let stateQueue = DispatchQueue(label: "VMx.AsyncRelayCommand.state")

    /// Closure that cancels the in-flight task; set on each `executeAsync()` run.
    private var cancelHandle: (() -> Void)?

    /// First cancellation channel to affect the current execution.
    private var cancellationOrigin: CancellationOrigin?

    private var disposed: Bool = false

    /// The native node `isExecuting` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()
    /// Read and written under `ReactiveCommandSlots.shared` (R10).
    var _commandSlot: ReactiveCommandSlot

    // MARK: Initialiser

    public init(
        body: (() async throws -> Void)?,
        predicate: (() -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        throwOnCancel: Bool
    ) {
        self.body = body
        self.predicate = predicate
        self.blockedReasonFn = nil
        self.throwOnCancelFlag = throwOnCancel
        self._commandSlot = .tracked
        subscribeTriggers(triggers)
    }

    /// Builder entry: the public initializer's command, with a reason function (spec/04 §5.1).
    /// With `untrackedPredicate` the predicate runs untracked and keeps no dependency set: the
    /// library commands of R10.10.
    init(
        body: (() async throws -> Void)?,
        predicate: (() -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        throwOnCancel: Bool,
        blockedReason: (() -> String?)?,
        untrackedPredicate: Bool = false
    ) {
        self.body = body
        self.predicate = predicate
        self.blockedReasonFn = blockedReason
        self.throwOnCancelFlag = throwOnCancel
        self._commandSlot = untrackedPredicate ? .untracked : .tracked
        subscribeTriggers(triggers)
    }

    /// Each trigger sends one re-evaluation notification through `canExecuteChanged`. A command
    /// made with tracked predicates on commits its raise node first (R15.1); only then does the
    /// sink hold the command weakly, because a weak reference allocates.
    private func subscribeTriggers(_ triggers: [AnyPublisher<Void, Never>]) {
        let subject = canExecuteChangedSubject
        let tracked = !triggers.isEmpty && Reactive.trackedPredicates
        for trigger in triggers {
            let sink =
                tracked
                ? trigger.sink { [weak self] _ in self?._publishRaise { subject.send(()) } }
                : trigger.sink { _ in subject.send(()) }
            sink.store(in: &triggerCancellables)
        }
    }

    // MARK: - AsyncCommand

    /// True while an execution is in flight.
    private var isAdmitting: Bool = false
    private var _isExecuting: Bool = false
    /// With native tracking on, set from the completion's change of
    /// `_isExecuting` until its commit of the native node: a disposal then
    /// leaves the node to that commit (R15.1, R15.2).
    private var completing = false
    /// The settlement of the execution that was admitted last. Each execution has its own: a
    /// subscriber of the completion notification can start the next one.
    private var settlement: ExecutionSettlement?

    /// A native node: a read inside a frame is tracked (R10.5, R15.1).
    public var isExecuting: Bool {
        _tracked("isExecuting", stateQueue.sync { _isExecuting })
    }

    /// Awaitable entry-point.
    ///
    /// Guards against double-run (`isExecuting` / predicate), flips `isExecuting`
    /// and fires `canExecuteChanged` on start and finish.  Handles `CancellationError`
    /// per the `throwOnCancelFlag` / first-cancellation origin (spec §10.3).
    public func executeAsync() async throws {
        guard try ReactiveLibrary.refusing("executeAsync()", .call, { admit() }) else { return }
        try await runAdmitted()
    }

    /// Admits one execution: evaluates the predicate, sets `isExecuting`, and
    /// fires the start `canExecuteChanged`. Returns `false` when gated out.
    private func admit() -> Bool {
        guard body != nil else { return false }
        let mayEvaluate = stateQueue.sync { () -> Bool in
            guard !disposed && !isAdmitting && !_isExecuting else { return false }
            isAdmitting = true
            return true
        }
        guard mayEvaluate else { return false }
        // The predicate runs first; the reason function runs only when the predicate allows (spec/04 §5.1).
        // Both run in the command's frame (R10.2); a command with neither makes no frame.
        let checks = predicate != nil || blockedReasonFn != nil
        let allowed =
            !checks
            || _predicate(tracked: Reactive.trackedPredicates) {
                (predicate?() ?? true) && blockedReasonFn?() == nil
            }

        let began = stateQueue.sync { () -> Bool in
            isAdmitting = false
            guard allowed && !disposed && !_isExecuting else { return false }
            cancellationOrigin = nil
            _isExecuting = true
            settlement = ExecutionSettlement()
            return true
        }
        guard began else {
            return false
        }
        publishExecuting(raising: true)
        return true
    }

    /// Ends a completion with native tracking on: a disposal during the
    /// execution left the native node to the completion's commit, which has
    /// run now, so the node is dropped here (R15.1).
    private func endCompletion() {
        let disposedMeanwhile = stateQueue.sync { () -> Bool in
            completing = false
            return disposed
        }
        if disposedMeanwhile { _releaseNativeNodes() }
    }

    /// One change of `isExecuting`, a library publication (R15.2): the native
    /// node commits before the raise, when there is one.
    private func publishExecuting(raising: Bool) {
        ReactiveLibrary.run(.publication) {
            _commitNative(["isExecuting"])
            if raising { raiseCanExecuteChanged() }
        }
    }

    /// Runs the body of an execution that `admit()` accepted.
    private func runAdmitted() async throws {
        // Wrap the body in a Task so `cancel()` can cancel it independently of
        // the calling Task's lifetime.
        let transferableBody = UncheckedSendableBox(body)
        let bodyTask = Task { [transferableBody] in
            try await transferableBody.value?()
        }
        let cancelDuringAdmission = stateQueue.sync { () -> Bool in
            cancelHandle = { bodyTask.cancel() }
            return cancellationOrigin != nil
        }
        if cancelDuringAdmission {
            bodyTask.cancel()
        }

        defer {
            let tracking = Reactive.nativeTracking
            let (shouldNotify, ended) = stateQueue.sync { () -> (Bool, ExecutionSettlement?) in
                cancelHandle = nil
                _isExecuting = false
                completing = tracking
                return (!disposed, settlement)
            }
            publishExecuting(raising: shouldNotify)
            if tracking { endCompletion() }
            settle(ended)
        }

        let command = UncheckedSendableBox(self)
        do {
            try await withTaskCancellationHandler {
                try await bodyTask.value
            } onCancel: {
                command.value.stateQueue.sync {
                    if command.value.cancellationOrigin == nil {
                        command.value.cancellationOrigin = .external
                    }
                }
                bodyTask.cancel()
            }
        } catch is CancellationError {
            // A command-originated first cancellation is swallowed by default
            // (DIA-007 non-throwing alignment). An external (parent-Task) first
            // cancellation is always re-raised so Swift's structured concurrency
            // semantics are preserved (spec §10.3).
            // throwOnCancelFlag re-raises for command-initiated cancel too.
            let origin = stateQueue.sync { cancellationOrigin }
            if throwOnCancelFlag || origin != .command {
                throw CancellationError()
            }
            // else: complete normally — no throw
        }
        // Non-CancellationError faults propagate to the awaiter via implicit rethrow.
    }

    /// Marks an execution as settled and resumes its waiters, outside `stateQueue`.
    private func settle(_ ended: ExecutionSettlement?) {
        guard let ended else { return }
        let waiters = stateQueue.sync { () -> [CheckedContinuation<Void, Never>] in
            defer { ended.waiters = [] }
            ended.isSettled = true
            return ended.waiters
        }
        for waiter in waiters { waiter.resume() }
    }

    /// Waits until the execution in flight has settled (spec/04 §10.7, ADR-0468).
    ///
    /// An execution has settled when its body has ended, `isExecuting` is false and the
    /// completion `canExecuteChanged` was sent. The wait covers the execution that was admitted
    /// last before this function starts to run; a later one is not waited for, so the command can
    /// be executing again when the wait ends. On an idle command it returns at once, also after
    /// `dispose()`.
    ///
    /// It cancels nothing. To stop an execution and wait for it, call `cancel()` first. Like
    /// `Task.value`, it keeps waiting when the waiting task is cancelled. The body must not await
    /// it, and a `canExecuteChanged` subscriber of the start or the completion must not block its
    /// thread on it: the execution cannot settle before both have returned.
    public func whenIdle() async {
        await withCheckedContinuation { (waiter: CheckedContinuation<Void, Never>) in
            let waits = stateQueue.sync { () -> Bool in
                guard let settlement, !settlement.isSettled else { return false }
                settlement.waiters.append(waiter)
                return true
            }
            if !waits { waiter.resume() }
        }
    }

    /// The number of callers that `whenIdle()` holds now, for tests.
    var idleWaiterCount: Int { stateQueue.sync { settlement?.waiters.count ?? 0 } }

    /// Fire-and-forget entry-point (the synchronous `Command.execute()` path).
    /// Non-cancellation faults from `executeAsync()` are routed to `errors`
    /// instead of being swallowed or becoming an unobserved faulted Task.
    public func execute() {
        ReactiveLibrary.trapping("execute()", .call) { executeNow() }
    }

    private func executeNow() {
        // Admit before returning, so `isExecuting` is already true and a
        // second `execute()` is refused even before the task starts (spec §10.2).
        guard admit() else { return }
        let command = UncheckedSendableBox(self)
        Task { [command] in
            do {
                try await command.value.runAdmitted()
            } catch is CancellationError {
                return
            } catch {
                let isDisposed = command.value.stateQueue.sync {
                    command.value.disposed
                }
                guard !isDisposed else { return }
                command.value.errorsSubject.send(error)
            }
        }
    }

    /// Requests cancellation of the in-flight task. No-op when idle.
    public func cancel() {
        ReactiveLibrary.trapping("cancel()", .call) { cancelNow() }
    }

    private func cancelNow() {
        let handle = stateQueue.sync { () -> (() -> Void)? in
            guard _isExecuting else { return nil }
            if cancellationOrigin == nil {
                cancellationOrigin = .command
            }
            return cancelHandle
        }
        handle?()
    }

    // MARK: - Command

    /// Returns false while in-flight (double-run guard) and delegates to the
    /// optional predicate otherwise. No predicate → true unconditionally.
    /// The stored predicate is non-throwing (`() -> Bool`), matching the
    /// cross-flavor contract that predicates must not raise (spec §2).
    public func canExecute() -> Bool {
        let tracked = Reactive.trackedPredicates
        defer { if tracked { _recordRaise() } }
        if stateQueue.sync(execute: { disposed || isAdmitting || _isExecuting }) {
            return false
        }
        guard predicate != nil || blockedReasonFn != nil else { return true }
        // The predicate runs first; the reason function runs only when the predicate allows (spec/04 §5.1).
        let allowed = _predicate(tracked: tracked) {
            (predicate?() ?? true) && blockedReasonFn?() == nil
        }
        return stateQueue.sync { allowed && !disposed && !isAdmitting && !_isExecuting }
    }

    /// Application text that explains why `canExecute()` is false, or nil (spec/04 §5.1). It is nil
    /// while the command is disposed or in flight, and the function is not called then.
    public func blockedReason() -> String? {
        let tracked = Reactive.trackedPredicates
        defer { if tracked { _recordRaise() } }
        let inactive = stateQueue.sync { disposed || isAdmitting || _isExecuting }
        guard !inactive, let blockedReasonFn else { return nil }
        let reason = blockedReasonFn()
        // A dispose or a new admission during the call wins, as it does for `canExecute()`.
        let stillInactive = stateQueue.sync { disposed || isAdmitting || _isExecuting }
        return stillInactive ? nil : reason
    }

    /// Publisher that fires whenever `canExecute()` may have changed.
    public var canExecuteChanged: AnyPublisher<Void, Never> {
        canExecuteChangedSubject.eraseToAnyPublisher()
    }

    /// Emits one re-evaluation notification without invoking user closures.
    /// Valid while idle or in flight; calls after disposal are no-ops.
    public func raiseCanExecuteChanged() {
        let shouldNotify = stateQueue.sync { !disposed }
        guard shouldNotify else { return }
        _publishRaise { canExecuteChangedSubject.send(()) }
    }

    // MARK: - Errors channel

    /// Surfaces non-cancellation faults from the fire-and-forget `execute()` path.
    /// Cancellations never appear here. Completes on `dispose()`.
    public var errors: AnyPublisher<Error, Never> {
        errorsSubject.eraseToAnyPublisher()
    }

    // MARK: - Lifecycle

    /// Idempotent. Cancels any in-flight task, sends one final `canExecuteChanged` once the
    /// command is inert, and completes Combine subjects. The native node `isExecuting` is
    /// dropped here, or, during an execution, after the completion commits it (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) { disposeNow() }
    }

    private func disposeNow() {
        let result = stateQueue.sync { () -> (disposes: Bool, cancel: (() -> Void)?, idle: Bool) in
            guard !disposed else { return (false, nil, false) }
            disposed = true
            if _isExecuting && cancellationOrigin == nil {
                cancellationOrigin = .command
            }
            let handle = cancelHandle
            cancelHandle = nil
            return (true, handle, !_isExecuting && !completing)
        }
        guard result.disposes else { return }
        result.cancel?()
        triggerCancellables.removeAll()
        // One final notification once the command is inert (spec/04 §10.2, CMD-025).
        _releaseTracking { canExecuteChangedSubject.send(()) }
        canExecuteChangedSubject.send(completion: .finished)
        errorsSubject.send(completion: .finished)
        if result.idle { _releaseNativeNodes() }
    }

    // MARK: - Builder

    public static func builder() -> AsyncRelayCommandBuilder {
        AsyncRelayCommandBuilder()
    }
}

extension AsyncRelayCommand: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.command }
}

extension AsyncRelayCommand: ReactiveTrackedCommand {
    var _commandLabel: String { "AsyncRelayCommand" }

    func _raiseTracked() {
        raiseCanExecuteChanged()
    }

    /// The number of nodes in the dependency set (R10.2), for tests.
    var dependencyCount: Int { _dependencyCount }

    /// False for a library command (R10.10), for tests.
    var tracksPredicate: Bool { _tracksPredicate }
}
