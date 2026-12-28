//
// AsyncResourceVM — one cancellable asynchronously acquired presentation value.
//
// See spec/23-async-resource-vm.md and ADR-0100.
//
import Combine
import Foundation

public enum AsyncResourceStatus: String, Sendable {
    case idle = "Idle"
    case loading = "Loading"
    case ready = "Ready"
    case error = "Error"
}

public enum AsyncResourceRetention: String, Sendable {
    case discardPrevious = "DiscardPrevious"
    case retainPrevious = "RetainPrevious"
}

public enum AsyncResourceState<Value> {
    case idle
    case loading(previous: Value?)
    case ready(Value)
    case error(previous: Value?, cause: any Error)

    public var status: AsyncResourceStatus {
        switch self {
        case .idle: .idle
        case .loading: .loading
        case .ready: .ready
        case .error: .error
        }
    }

    public var value: Value? {
        switch self {
        case .idle: nil
        case .loading(let previous): previous
        case .ready(let value): value
        case .error(let previous, _): previous
        }
    }

    public var error: (any Error)? {
        guard case .error(_, let cause) = self else { return nil }
        return cause
    }
}

private enum StableAsyncResourceState<Value> {
    case idle
    case ready(Value)
    case error(previous: Value?, cause: any Error)

    var value: Value? {
        switch self {
        case .idle: nil
        case .ready(let value): value
        case .error(let previous, _): previous
        }
    }

    var publicState: AsyncResourceState<Value> {
        switch self {
        case .idle: .idle
        case .ready(let value): .ready(value)
        case .error(let previous, let cause): .error(previous: previous, cause: cause)
        }
    }
}

private final class AsyncResourceOperation {
    let id: UInt64
    private let latch = OneShotLatch<Void>()
    /// Read and written only inside latch bodies.
    private var task: Task<Void, Never>?

    init(id: UInt64) {
        self.id = id
    }

    func install(_ task: Task<Void, Never>) {
        if !latch.whilePending({ self.task = task }) {
            task.cancel()
        }
    }

    func cancel() {
        var current: Task<Void, Never>?
        _ = latch.whilePending { current = self.task }
        current?.cancel()
        finish()
    }

    func wait() async {
        await latch.wait()
    }

    func finish() {
        latch.resolve((), { self.task = nil })
    }
}

/// A handler of the entries of an `AsyncResourceVM` into Loading through an
/// intent (phase 7, internal): a keyed driver registers one
/// (KeyedDriver.swift). The handler object is the token that removes it.
final class AsyncResourceLoadingHandler {
    let entered: () -> Void

    init(_ entered: @escaping () -> Void) {
        self.entered = entered
    }
}

public final class AsyncResourceVM<Value>: ComponentVMBase {
    /// Called once per load, after its admission: returns the loader that the
    /// load's task runs. A keyed resource reads its key here (R14.1).
    private let makeLoader: () -> () async throws -> Value
    private let retention: AsyncResourceRetention
    private let cleanupValue: ((Value) -> Void)?
    private let resourceLock = NSRecursiveLock()

    private var currentState: AsyncResourceState<Value> = .idle
    private var stableState: StableAsyncResourceState<Value> = .idle
    private var operationID: UInt64 = 0
    private var operation: AsyncResourceOperation?
    private var resourceDisposed = false
    /// The Loading-entry handlers, in registration order; empty unless a
    /// keyed driver follows the resource. Guarded by `resourceLock`.
    private var loadingHandlers: [AsyncResourceLoadingHandler] = []

    public private(set) var loadCommand: AsyncRelayCommand
    public private(set) var reloadCommand: AsyncRelayCommand
    public private(set) var cancelCommand: RelayCommand

    public convenience init(
        name: String,
        loader: @escaping () async throws -> Value,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        hint: String = "",
        retention: AsyncResourceRetention = .discardPrevious,
        cleanupValue: ((Value) -> Void)? = nil
    ) {
        self.init(
            name: name,
            makeLoader: { loader },
            hub: hub,
            dispatcher: dispatcher,
            hint: hint,
            retention: retention,
            cleanupValue: cleanupValue
        )
    }

    /// A resource whose `makeLoader` is called once per load, after the load
    /// was admitted and published, outside every lock; the task of the load
    /// runs the loader that it returns (R14.1). Otherwise as the public
    /// initializer.
    init(
        name: String,
        makeLoader: @escaping () -> () async throws -> Value,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        hint: String = "",
        retention: AsyncResourceRetention = .discardPrevious,
        cleanupValue: ((Value) -> Void)? = nil
    ) {
        self.makeLoader = makeLoader
        self.retention = retention
        self.cleanupValue = cleanupValue
        self.loadCommand = AsyncRelayCommand(
            body: nil, predicate: { false }, triggers: [], throwOnCancel: false
        )
        self.reloadCommand = AsyncRelayCommand(
            body: nil, predicate: { false }, triggers: [], throwOnCancel: false
        )
        self.cancelCommand = RelayCommand(task: nil, predicate: { false }, triggers: [])
        super.init(name: name, hint: hint, hub: hub, dispatcher: dispatcher)

        // Library commands: their predicates run untracked (R10.10).
        loadCommand = AsyncRelayCommand(
            body: { [weak self] in await self?.load() },
            predicate: { [weak self] in self?.canLoad() ?? false },
            triggers: [],
            throwOnCancel: false,
            blockedReason: nil,
            untrackedPredicate: true
        )
        reloadCommand = AsyncRelayCommand(
            body: { [weak self] in await self?.reload() },
            predicate: { [weak self] in self?.canReload() ?? false },
            triggers: [],
            throwOnCancel: false,
            blockedReason: nil,
            untrackedPredicate: true
        )
        cancelCommand = RelayCommand(
            task: { [weak self] in self?.cancel() },
            predicate: { [weak self] in self?.canCancel() ?? false },
            triggers: [],
            concurrentDelivery: false,
            untrackedPredicate: true
        )
    }

    /// Starts in `Ready(initialValue)` without calling `loader` or publishing a
    /// notification. The seed is an accepted value: `.discardPrevious` releases it
    /// at reload start, `.retainPrevious` keeps it through `Loading` and `Error`,
    /// and `cleanupValue` cleans it once (ARES-018, ARES-019).
    public convenience init(
        name: String,
        initialValue: Value,
        loader: @escaping () async throws -> Value,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        hint: String = "",
        retention: AsyncResourceRetention = .discardPrevious,
        cleanupValue: ((Value) -> Void)? = nil
    ) {
        self.init(
            name: name,
            loader: loader,
            hub: hub,
            dispatcher: dispatcher,
            hint: hint,
            retention: retention,
            cleanupValue: cleanupValue
        )
        currentState = .ready(initialValue)
        stableState = .ready(initialValue)
    }

    public override var type: ViewModelType { .component }

    /// A native node: a read inside a frame is tracked (R15.1). Each
    /// assignment of the state commits it under `resourceLock`, and
    /// `notifyStateChanged` publishes it.
    public var state: AsyncResourceState<Value> {
        _tracked("state", resourceLock.withLock { currentState })
    }

    /// Each intent is one library mutation (R5.7, R15.2). Inside an
    /// evaluation frame `load`, `reload`, `refresh`, `ensureLoaded`, `cancel`
    /// and `reset` trap (R16.7).
    public func load() async {
        guard let admitted = admit(.load) else { return }
        await waitForOperation(admitted)
    }

    public func reload() async {
        guard let admitted = admit(.reload) else { return }
        await waitForOperation(admitted)
    }

    /// Starts a load from `Idle`, or a reload from `Loading`, `Ready` or `Error`
    /// that supersedes the current operation. Disposed: silent no-op (ARES-014).
    public func refresh() async {
        guard let admitted = admit(.refresh) else { return }
        await waitForOperation(admitted)
    }

    /// Starts a load from `Idle`, or a retry from `Error`. In `Loading` or `Ready`
    /// it starts nothing and returns at once. Disposed: silent no-op (ARES-015).
    public func ensureLoaded() async {
        guard let admitted = admit(.ensureLoaded) else { return }
        await waitForOperation(admitted)
    }

    public func cancel() {
        ReactiveLibrary.trap("cancel()")
        ReactiveLibrary.run(.mutation) {
            resourceLock.lock()
            let current = operation
            resourceLock.unlock()
            guard let current else { return }

            loadCommand.cancel()
            reloadCommand.cancel()
            cancelOperation(current.id)
        }
    }

    /// Returns a loaded, failed or loading resource to `Idle` and releases its
    /// value through `cleanupValue`, once. Silent no-op from `Idle` and after
    /// disposal; never calls the loader (ARES-016, ARES-017). If `cleanupValue`
    /// starts an operation or disposes the resource, the reset publishes nothing
    /// further (ADR-0410, ARES-021).
    public func reset() {
        ReactiveLibrary.trap("reset()")
        ReactiveLibrary.run(stateChange) { resetNow() }
    }

    /// The scope of a state change that can call `cleanupValue` between the
    /// assignment and the publication. It is one write (R15.2). With a
    /// `cleanupValue` it is a call, and the two are separate writes, of which
    /// the second settles both: the cleanup is consumer code that can wait for
    /// another thread, so it does not hold the drain (R18.3).
    private var stateChange: ReactiveLibrary.Kind { cleanupValue == nil ? .mutation : .call }

    private func resetNow() {
        let reset = ReactiveLibrary.run(.batchedMutation) { assignIdle() }
        guard let reset else { return }
        reset.active?.cancel()
        loadCommand.cancel()
        reloadCommand.cancel()
        reset.accepted.map(cleanup)
        ReactiveLibrary.run(.mutation) {
            // The cleanup may have started an operation or disposed the resource;
            // that change publishes on its own, so the reset adds nothing (ADR-0410).
            let shouldNotify = resourceLock.withLock {
                !resourceDisposed && operationID == reset.identity
            }
            if shouldNotify { notifyStateChanged() }
        }
    }

    /// The assignment of a reset, or `nil` when there is nothing to reset.
    private func assignIdle() -> (
        identity: UInt64, active: AsyncResourceOperation?, accepted: Value?
    )? {
        resourceLock.withLock {
            guard !resourceDisposed, status != .disposed, currentState.status != .idle
            else { return nil }
            operationID &+= 1
            let active = operation
            operation = nil
            let accepted = stableState.value
            stableState = .idle
            setStateLocked(.idle)
            return (operationID, active, accepted)
        }
    }

    public override func _onDispose() {
        resourceLock.lock()
        guard !resourceDisposed else {
            resourceLock.unlock()
            return
        }
        resourceDisposed = true
        operationID &+= 1
        let active = operation
        operation = nil
        let accepted = stableState.value
        stableState = .idle
        resourceLock.unlock()

        active?.cancel()
        loadCommand.dispose()
        reloadCommand.dispose()
        cancelCommand.dispose()
        accepted.map(cleanup)
    }

    private func canLoad() -> Bool {
        return resourceLock.withLock {
            return !resourceDisposed && currentState.status == .idle
        }
    }

    private func canReload() -> Bool {
        return resourceLock.withLock {
            return !resourceDisposed && currentState.status != .idle
        }
    }

    private func canCancel() -> Bool {
        return resourceLock.withLock {
            return !resourceDisposed && currentState.status == .loading
        }
    }

    private enum StartIntent {
        case load
        case reload
        case refresh
        case ensureLoaded
    }

    /// Whether `intent` starts an operation from the `current` status. `load`
    /// needs Idle and `reload` needs a non-idle status. `refresh` starts either,
    /// and `ensureLoaded` starts a load from Idle or a retry from Error (ARES-014,
    /// ARES-015).
    private func admits(_ intent: StartIntent, from current: AsyncResourceStatus) -> Bool {
        switch intent {
        case .load:
            return current == .idle
        case .reload:
            return current != .idle
        case .refresh:
            return true
        case .ensureLoaded:
            return current == .idle || current == .error
        }
    }

    /// Caller holds resourceLock.
    private func isCurrentLocked(_ admitted: AsyncResourceOperation) -> Bool {
        !resourceDisposed && operation?.id == admitted.id && operationID == admitted.id
    }

    private func admit(_ intent: StartIntent) -> AsyncResourceOperation? {
        ReactiveLibrary.trap("an AsyncResourceVM intent")
        // R15.2: the intent is one write, settled before its loader starts,
        // so a loader that completes on another thread starts a write of its
        // own.
        guard let admission = ReactiveLibrary.run(stateChange, { admitNow(intent) }) else {
            return nil
        }
        if admission.published { startLoader(admission.operation) }
        return admission.operation
    }

    /// Admits `intent` and publishes the Loading state. Returns the
    /// operation, and whether it was published; an operation that was not is
    /// finished.
    private func admitNow(
        _ intent: StartIntent
    ) -> (operation: AsyncResourceOperation, published: Bool)? {
        guard let start = ReactiveLibrary.run(.batchedMutation, { assignLoading(intent) }) else {
            return nil
        }
        let admitted = start.admitted
        start.superseded?.cancel()
        start.discarded.map(cleanup)
        return ReactiveLibrary.run(.mutation) {
            let (shouldNotify, handlers) = resourceLock.withLock {
                (isCurrentLocked(admitted), loadingHandlers)
            }
            guard shouldNotify else {
                admitted.finish()
                return (admitted, false)
            }
            publishLoading(handlers)
            return (admitted, true)
        }
    }

    /// The assignment of an admitted intent, or `nil` for one that starts
    /// nothing.
    private func assignLoading(_ intent: StartIntent) -> (
        admitted: AsyncResourceOperation, superseded: AsyncResourceOperation?, discarded: Value?
    )? {
        resourceLock.lock()
        defer { resourceLock.unlock() }
        // `status` turns Disposed before observers of that publication run,
        // while `_onDispose` sets `resourceDisposed` only afterwards. Checking
        // both closes that window, so an intent from such an observer starts
        // no loader (ARES-011, ADR-0244).
        guard !resourceDisposed, status != .disposed, admits(intent, from: currentState.status)
        else { return nil }

        operationID &+= 1
        let admitted = AsyncResourceOperation(id: operationID)
        let superseded = operation
        operation = admitted

        var discarded: Value?
        if retention == .discardPrevious {
            discarded = stableState.value
            if discarded != nil {
                stableState = .idle
            }
        }
        let previous = retention == .retainPrevious ? stableState.value : nil
        setStateLocked(.loading(previous: previous))
        return (admitted, superseded, discarded)
    }

    /// The Loading publication of an admitted intent, then each of
    /// `handlers`, in one hold of the drain: the entries that observers of
    /// the publication queue run after the handlers, so a keyed driver that
    /// runs again sees the key of this load (R14.3). Only this path calls the
    /// handlers, outside `resourceLock`.
    private func publishLoading(_ handlers: [AsyncResourceLoadingHandler]) {
        if handlers.isEmpty {
            notifyStateChanged()
            return
        }
        ReactiveLibrary.run(.publication) {
            notifyStateChanged()
            for handler in handlers { handler.entered() }
        }
    }

    // ── Keyed drivers (phase 7, internal) ───────────────────────────────

    /// Registers `entered`, which runs at each entry into Loading through an
    /// intent, right after its publication (R14.3). Returns the token that
    /// `removeLoadingHandler(_:)` takes.
    func addLoadingHandler(_ entered: @escaping () -> Void) -> AsyncResourceLoadingHandler {
        let handler = AsyncResourceLoadingHandler(entered)
        resourceLock.withLock { loadingHandlers.append(handler) }
        return handler
    }

    /// Removes a handler that `addLoadingHandler(_:)` registered. Idempotent.
    func removeLoadingHandler(_ handler: AsyncResourceLoadingHandler) {
        // The removed handler is released after the lock.
        _ = resourceLock.withLock { () -> AsyncResourceLoadingHandler? in
            guard let position = loadingHandlers.firstIndex(where: { $0 === handler }) else {
                return nil
            }
            return loadingHandlers.remove(at: position)
        }
    }

    /// The Loading-entry handlers registered now, for tests.
    var _loadingHandlerCount: Int {
        resourceLock.withLock { loadingHandlers.count }
    }

    /// The start of a keyed driver's load (R14.4 rule 5): `load()` from Idle
    /// and `reload()` otherwise. The intent is admitted now, as
    /// `AsyncRelayCommand.execute()` admits, and not awaited; its loader runs
    /// in the task that the admission starts.
    func startForDriver() {
        let idle = resourceLock.withLock { currentState.status == .idle }
        _ = admit(idle ? .load : .reload)
    }

    /// For tests: the wait for the operation in flight now, or `nil` when
    /// none is. It returns once that operation finished: its outcome was
    /// published, or it was cancelled or superseded. A driver's load has no
    /// caller that awaits it.
    func _operationInFlight() -> (@Sendable () async -> Void)? {
        guard let current = resourceLock.withLock({ operation }) else { return nil }
        let box = UncheckedSendableBox(current)
        return { await box.value.wait() }
    }

    /// Starts the loader of `admitted`, unless the operation is no longer
    /// current.
    private func startLoader(_ admitted: AsyncResourceOperation) {
        resourceLock.lock()
        let shouldStart = isCurrentLocked(admitted)
        resourceLock.unlock()
        guard shouldStart else {
            admitted.finish()
            return
        }

        let loader = makeLoader()
        let cleanupLate = self.cleanupValue
        let owner = UncheckedSendableWeakBox(self)
        let context = UncheckedSendableBox((admitted, loader, cleanupLate))
        let task = Task { [owner, context] in
            let (admitted, loader, cleanupLate) = context.value
            do {
                let value = try await loader()
                if let owner = owner.value {
                    owner.completeSuccess(value, operation: admitted)
                } else {
                    cleanupLate?(value)
                }
            } catch is CancellationError {
                owner.value?.completeCancellation(operation: admitted)
            } catch {
                owner.value?.completeFailure(error, operation: admitted)
            }
            admitted.finish()
        }
        admitted.install(task)
    }

    private func waitForOperation(_ admitted: AsyncResourceOperation) async {
        let owner = UncheckedSendableWeakBox(self)
        let operationID = admitted.id
        await withTaskCancellationHandler {
            await admitted.wait()
        } onCancel: { [owner, operationID] in
            owner.value?.cancelOperation(operationID)
        }
    }

    private func cancelOperation(_ id: UInt64) {
        ReactiveLibrary.run(.mutation) {
            resourceLock.lock()
            guard let active = operation, active.id == id else {
                resourceLock.unlock()
                return
            }
            operationID &+= 1
            operation = nil
            setStateLocked(stableState.publicState)
            resourceLock.unlock()

            active.cancel()
            notifyStateChanged()
        }
    }

    private func completeCancellation(operation admitted: AsyncResourceOperation) {
        cancelOperation(admitted.id)
    }

    private func completeSuccess(_ value: Value, operation admitted: AsyncResourceOperation) {
        ReactiveLibrary.run(stateChange) { commitSuccess(value, operation: admitted) }
    }

    private func commitSuccess(_ value: Value, operation admitted: AsyncResourceOperation) {
        let success = ReactiveLibrary.run(.batchedMutation) {
            assignSuccess(value, operation: admitted)
        }
        guard let success else { return cleanup(value) }
        success.replaced.map(cleanup)
        ReactiveLibrary.run(.mutation) {
            let shouldNotify = resourceLock.withLock {
                !resourceDisposed && operationID == success.identity && operation == nil
            }
            if shouldNotify { notifyStateChanged() }
        }
    }

    /// The assignment of a loaded value, or `nil` for a superseded load.
    private func assignSuccess(
        _ value: Value, operation admitted: AsyncResourceOperation
    ) -> (identity: UInt64, replaced: Value?)? {
        resourceLock.withLock {
            guard isCurrentLocked(admitted) else { return nil }
            let replaced = stableState.value
            operation = nil
            stableState = .ready(value)
            setStateLocked(.ready(value))
            return (operationID, replaced)
        }
    }

    private func completeFailure(_ error: any Error, operation admitted: AsyncResourceOperation) {
        ReactiveLibrary.run(.mutation) {
            resourceLock.lock()
            guard isCurrentLocked(admitted) else {
                resourceLock.unlock()
                return
            }
            let previous = stableState.value
            operation = nil
            stableState = .error(previous: previous, cause: error)
            setStateLocked(.error(previous: previous, cause: error))
            resourceLock.unlock()
            notifyStateChanged()
        }
    }

    private func cleanup(_ value: Value) {
        cleanupValue?(value)
    }

    /// Assigns the state and commits the native `state` node, as part of the
    /// intent's one write (R15.2). Call under `resourceLock`.
    private func setStateLocked(_ state: AsyncResourceState<Value>) {
        currentState = state
        _commitNative(["state"])
    }

    /// The state publication, whose three command raises are part of it
    /// (R15.2). Its helper call makes the producer flush (R9.8).
    private func notifyStateChanged() {
        _libraryPublication {
            _notifyPropertyChanged("state")
            loadCommand.raiseCanExecuteChanged()
            reloadCommand.raiseCanExecuteChanged()
            cancelCommand.raiseCanExecuteChanged()
        }
    }
}
