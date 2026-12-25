import Combine
import XCTest

@testable import VMx

private enum AsyncResourceTestError: Error { case failed }

private final class DeferredValue<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Value, Never>?
    private var resolved: Value?

    /// Fulfilled once a loader parks in `get()`. The loader runs in an
    /// unstructured task, so tests await this signal instead of polling.
    let parked: XCTestExpectation

    init() {
        parked = XCTestExpectation(description: "loader parked in DeferredValue.get()")
        parked.assertForOverFulfill = false
    }

    func get() async -> Value {
        await withCheckedContinuation { continuation in
            lock.lock()
            if let resolved {
                lock.unlock()
                continuation.resume(returning: resolved)
                return
            }
            self.continuation = continuation
            lock.unlock()
            parked.fulfill()
        }
    }

    func resolve(_ value: Value) {
        lock.lock()
        if let continuation {
            self.continuation = nil
            lock.unlock()
            continuation.resume(returning: value)
            return
        }
        resolved = value
        lock.unlock()
    }
}

private final class LoaderQueue<Value>: @unchecked Sendable {
    typealias Step = () async throws -> Value
    private let lock = NSLock()
    private var steps: [Step]

    init(_ steps: [Step]) {
        self.steps = steps
    }

    func load() async throws -> Value {
        let step = lock.withLock { steps.removeFirst() }
        return try await step()
    }
}

private final class LockedValues<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [Value] = []
    private var countExpectations: [(count: Int, expectation: XCTestExpectation)] = []

    func append(_ value: Value) {
        let reached: [XCTestExpectation] = lock.withLock {
            storage.append(value)
            let count = storage.count
            let met = countExpectations.filter { $0.count <= count }.map { $0.expectation }
            countExpectations.removeAll { $0.count <= count }
            return met
        }
        reached.forEach { $0.fulfill() }
    }

    /// Returns an expectation fulfilled once `count` values have been
    /// appended, including values appended before this call.
    func expectation(forCount count: Int, _ description: String) -> XCTestExpectation {
        let expectation = XCTestExpectation(description: description)
        let alreadyReached: Bool = lock.withLock {
            guard storage.count < count else { return true }
            countExpectations.append((count: count, expectation: expectation))
            return false
        }
        if alreadyReached { expectation.fulfill() }
        return expectation
    }

    var values: [Value] {
        lock.withLock { storage }
    }
}

private final class LockedCount: @unchecked Sendable {
    private let lock = NSLock()
    private var storage = 0

    func increment() {
        lock.withLock { storage += 1 }
    }

    var value: Int {
        lock.withLock { storage }
    }
}

/// Runs `body` inside a task-cancellation handler that counts every
/// cancellation delivered to the calling loader task.
private func recordingCancellation<Value>(
    _ count: LockedCount,
    _ body: () async throws -> Value
) async rethrows -> Value {
    try await withTaskCancellationHandler {
        try await body()
    } onCancel: {
        count.increment()
    }
}

private final class WeakAsyncResourceBox<Value>: @unchecked Sendable {
    weak var value: AsyncResourceVM<Value>?
}

private func makeAsyncResourceVM<Value>(
    loader: @escaping () async throws -> Value,
    retention: AsyncResourceRetention = .discardPrevious,
    cleanup: ((Value) -> Void)? = nil,
    hub: MessageHub = MessageHub()
) -> AsyncResourceVM<Value> {
    AsyncResourceVM(
        name: "resource",
        loader: loader,
        hub: hub,
        dispatcher: ImmediateDispatcher.shared,
        retention: retention,
        cleanupValue: cleanup
    )
}

class AsyncResourceVMConformanceTests: XCTestCase {
    /// ARES-001 — construction hint.
    func testAres001ConstructionHint() {
        let plain = makeAsyncResourceVM(loader: { 1 })
        let hinted = AsyncResourceVM(
            name: "hinted",
            loader: { 1 },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            hint: "Orders"
        )

        XCTAssertEqual(plain.hint, "")
        XCTAssertEqual(hinted.hint, "Orders")
    }

    /// ARES-001 — initial state and command eligibility.
    func testAres001InitialStateAndCommands() {
        let hub = MessageHub()
        let stateNotifications = LockedValues<String>()
        let hubCancellable = hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.propertyName == "state" }
            .sink { stateNotifications.append($0.propertyName) }
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
            loader: {
                calls.increment()
                return 1
            }, hub: hub)

        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.value)
        XCTAssertNil(vm.state.error)
        XCTAssertEqual(calls.value, 0)
        XCTAssertEqual(stateNotifications.values, [])
        XCTAssertTrue(vm.loadCommand.canExecute())
        XCTAssertFalse(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
        withExtendedLifetime(hubCancellable) {}
    }

    /// ARES-002 — successful load reaches Ready and notifies state.
    /// Catalog clauses: Loading is observable before Ready(value), each
    /// visible transition publishes exactly one local + one hub "state"
    /// notification, and after success reload is enabled while load and
    /// cancel are disabled.
    func testAres002SuccessfulLoadNotifies() async {
        let deferred = DeferredValue<Int>()
        let hub = MessageHub()
        let vm = AsyncResourceVM(
            name: "resource",
            loader: deferred.get,
            hub: hub,
            dispatcher: ImmediateDispatcher.shared
        )
        let localStatuses = LockedValues<AsyncResourceStatus>()
        let localNames = LockedValues<String>()
        let hubNames = LockedValues<String>()
        let localCancellable = vm.propertyChanged.sink { name in
            localNames.append(name)
            localStatuses.append(vm.state.status)
        }
        let hubCancellable = hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === vm }
            .sink { hubNames.append($0.propertyName) }

        let intent = Task { await vm.load() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)

        // Loading snapshot: exactly one state pair so far.
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertNil(vm.state.value)
        XCTAssertEqual(localNames.values, ["state"])
        XCTAssertEqual(hubNames.values, ["state"])
        XCTAssertEqual(localStatuses.values, [.loading])

        deferred.resolve(7)
        await intent.value

        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 7)
        XCTAssertEqual(localNames.values, ["state", "state"])
        XCTAssertEqual(hubNames.values, ["state", "state"])
        XCTAssertEqual(localStatuses.values, [.loading, .ready])
        XCTAssertTrue(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
        withExtendedLifetime((localCancellable, hubCancellable)) {}
    }

    /// ARES-003 — loader failure becomes Error without escaping the intent.
    func testAres003FailureBecomesState() async {
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM {
            throw AsyncResourceTestError.failed
        }

        await vm.load()

        XCTAssertEqual(vm.state.status, .error)
        XCTAssertNotNil(vm.state.error)
        XCTAssertTrue(vm.reloadCommand.canExecute())
    }

    /// ARES-003 — the fire-and-forget load reports failure only as state.
    func testAres003CommandFailureBecomesStateNotCommandError() async {
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM {
            throw AsyncResourceTestError.failed
        }
        let commandErrors = LockedCount()
        let errorsCancellable = vm.loadCommand.errors.sink { _ in commandErrors.increment() }
        let names = LockedValues<String>()
        let stateCancellable = vm.propertyChanged.sink { names.append($0) }
        let settled = names.expectation(forCount: 2, "Loading then Error published")

        vm.loadCommand.execute()
        await fulfillment(of: [settled], timeout: hangGuard)

        XCTAssertEqual(vm.state.status, .error)
        XCTAssertNil(vm.state.value)
        XCTAssertTrue(vm.state.error is AsyncResourceTestError)
        XCTAssertEqual(commandErrors.value, 0)
        XCTAssertTrue(vm.reloadCommand.canExecute())
        withExtendedLifetime((errorsCancellable, stateCancellable)) {}
    }

    /// ARES-004 — reload retries an Error state and may reach Ready.
    /// Catalog clauses: state progresses through Loading to Ready(newValue),
    /// and the prior error is absent from both later snapshots.
    func testAres004RetryReplacesError() async {
        let deferred = DeferredValue<Int>()
        let queue = LoaderQueue<Int>([
            { throw AsyncResourceTestError.failed },
            { await deferred.get() },
        ])
        let vm = makeAsyncResourceVM(loader: queue.load)

        await vm.load()
        XCTAssertEqual(vm.state.status, .error)
        let intent = Task { await vm.reload() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)

        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertNil(vm.state.value)
        XCTAssertNil(vm.state.error)
        deferred.resolve(9)
        await intent.value

        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 9)
        XCTAssertNil(vm.state.error)
    }

    /// ARES-005 — cancellation restores the prior stable state without Error.
    /// Catalog clauses: the loader observes cancellation, cancellation via the
    /// cancel command restores Idle without error state or async-command
    /// error, and repeated cancel while Idle is inert.
    func testAres005CancelCommandIsObservedAndIdleCancelIsInert() async {
        let parked = expectation(description: "loader started")
        let observedCancellation = expectation(description: "loader observed cancellation")
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM {
            parked.fulfill()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000)
            }
            observedCancellation.fulfill()
            throw CancellationError()
        }
        let commandErrors = LockedCount()
        let errorsCancellable = vm.loadCommand.errors.sink { _ in commandErrors.increment() }

        vm.loadCommand.execute()
        await fulfillment(of: [parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertTrue(vm.cancelCommand.canExecute())

        vm.cancelCommand.execute()
        await fulfillment(of: [observedCancellation], timeout: hangGuard)

        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.error)
        XCTAssertNil(vm.state.value)
        // Let the command body settle before checking the error channel.
        try? await Task.sleep(nanoseconds: 20_000_000)
        XCTAssertEqual(commandErrors.value, 0)
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertFalse(vm.cancelCommand.canExecute())

        // Repeated cancel while Idle is inert: no state notification, no error.
        let notifications = LockedCount()
        let stateCancellable = vm.propertyChanged.sink { _ in notifications.increment() }
        vm.cancel()
        vm.cancelCommand.execute()
        vm.cancel()
        XCTAssertEqual(notifications.value, 0)
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.error)
        XCTAssertEqual(commandErrors.value, 0)
        withExtendedLifetime((errorsCancellable, stateCancellable)) {}
    }

    /// ARES-005 — direct `cancel()` restores Idle without Error.
    func testAres005CancellationRestoresIdle() async {
        let deferred = DeferredValue<Int>()
        let vm = makeAsyncResourceVM(loader: deferred.get)
        let intent = Task { await vm.load() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)

        vm.cancel()
        await intent.value

        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.error)
        deferred.resolve(1)
    }

    /// ARES-006 — retained reload exposes and restores the previous value.
    /// Catalog clauses: Loading carries the old value, cancellation restores
    /// Ready(old) without cleaning it, and a later failed reload is Error
    /// carrying the old value and the current host error.
    func testAres006RetainedReloadRestoresValue() async {
        let deferred = DeferredValue<Int>()
        let queue = LoaderQueue<Int>([
            { 3 },
            { await deferred.get() },
            { throw AsyncResourceTestError.failed },
        ])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(loader: queue.load, retention: .retainPrevious) {
            cleaned.append($0)
        }
        await vm.load()
        let intent = Task { await vm.reload() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)

        XCTAssertEqual(vm.state.value, 3)
        vm.cancel()
        await intent.value
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 3)
        XCTAssertEqual(cleaned.values, [])

        await vm.reload()
        XCTAssertEqual(vm.state.status, .error)
        XCTAssertEqual(vm.state.value, 3)
        XCTAssertTrue(vm.state.error is AsyncResourceTestError)
        XCTAssertEqual(cleaned.values, [])
        deferred.resolve(4)
    }

    /// ARES-007 — discard mode releases the accepted value before loading.
    /// Catalog clauses: the old value is cleaned exactly once before the
    /// value-less Loading notification, cancellation restores Idle, and a
    /// later current failure is a value-less Error.
    func testAres007DiscardReleasesBeforeLoading() async {
        let deferred = DeferredValue<Int>()
        let queue = LoaderQueue<Int>([
            { 3 },
            { await deferred.get() },
            { throw AsyncResourceTestError.failed },
        ])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(loader: queue.load) { cleaned.append($0) }
        await vm.load()
        let cleanedAtLoading = LockedValues<[Int]>()
        let subscription = vm.propertyChanged.sink { _ in
            if vm.state.status == .loading {
                cleanedAtLoading.append(cleaned.values)
            }
        }
        let intent = Task { await vm.reload() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)

        XCTAssertNil(vm.state.value)
        XCTAssertEqual(cleaned.values, [3])
        XCTAssertEqual(cleanedAtLoading.values, [[3]])

        vm.cancel()
        await intent.value
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.value)

        // From Idle the next current operation is a load; it fails value-less.
        await vm.load()
        XCTAssertEqual(vm.state.status, .error)
        XCTAssertNil(vm.state.value)
        XCTAssertTrue(vm.state.error is AsyncResourceTestError)
        XCTAssertEqual(cleaned.values, [3])
        withExtendedLifetime(subscription) {}
        deferred.resolve(4)
    }

    /// ARES-008 — overlapping operations use latest-start-wins ordering.
    /// Catalog clauses: the older loader receives cancellation when the newer
    /// operation is admitted; only the newer settlement determines the final
    /// state; the older completion publishes no state or command notification.
    /// Order covered here: newer succeeds, then the older loader succeeds.
    func testAres008LatestStartWins() async {
        let first = DeferredValue<Int>()
        let second = DeferredValue<Int>()
        let olderCancellations = LockedCount()
        let queue = LoaderQueue<Int>([
            { await recordingCancellation(olderCancellations) { await first.get() } },
            { await second.get() },
        ])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(loader: queue.load) { cleaned.append($0) }
        let notifications = LockedCount()
        let cancellables =
            [vm.propertyChanged.sink { _ in notifications.increment() }]
            + [
                vm.loadCommand.canExecuteChanged, vm.reloadCommand.canExecuteChanged,
                vm.cancelCommand.canExecuteChanged,
            ]
            .map { $0.sink { notifications.increment() } }
        let older = Task { await vm.load() }
        await fulfillment(of: [first.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)
        let newer = Task { await vm.reload() }
        await fulfillment(of: [second.parked], timeout: hangGuard)
        XCTAssertEqual(olderCancellations.value, 1)
        XCTAssertEqual(vm.state.status, .loading)
        second.resolve(2)
        await newer.value
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 2)

        let settledNotifications = notifications.value
        // The stale success is cleaned (configured cleanup), which is the
        // observable signal that the older completion was processed.
        let staleProcessed = cleaned.expectation(forCount: 1, "older completion processed")
        first.resolve(1)
        await older.value
        await fulfillment(of: [staleProcessed], timeout: hangGuard)

        XCTAssertEqual(notifications.value, settledNotifications)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 2)
        XCTAssertEqual(olderCancellations.value, 1)
        withExtendedLifetime(cancellables) {}
    }

    /// ARES-008 — the older loader settles first; the newer failure decides.
    func testAres008OlderSettlesFirstNewerFailureDecides() async {
        let first = DeferredValue<Int>()
        let second = DeferredValue<Int>()
        let olderCancellations = LockedCount()
        let queue = LoaderQueue<Int>([
            { await recordingCancellation(olderCancellations) { await first.get() } },
            {
                _ = await second.get()
                throw AsyncResourceTestError.failed
            },
        ])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(loader: queue.load) { cleaned.append($0) }
        let notifications = LockedCount()
        let cancellables =
            [vm.propertyChanged.sink { _ in notifications.increment() }]
            + [
                vm.loadCommand.canExecuteChanged, vm.reloadCommand.canExecuteChanged,
                vm.cancelCommand.canExecuteChanged,
            ]
            .map { $0.sink { notifications.increment() } }
        let older = Task { await vm.load() }
        await fulfillment(of: [first.parked], timeout: hangGuard)
        let newer = Task { await vm.reload() }
        await fulfillment(of: [second.parked], timeout: hangGuard)
        XCTAssertEqual(olderCancellations.value, 1)

        let loadingNotifications = notifications.value
        let staleProcessed = cleaned.expectation(forCount: 1, "older completion processed")
        first.resolve(1)
        await older.value
        await fulfillment(of: [staleProcessed], timeout: hangGuard)
        XCTAssertEqual(notifications.value, loadingNotifications)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertNil(vm.state.value)

        second.resolve(0)
        await newer.value
        XCTAssertEqual(vm.state.status, .error)
        XCTAssertNil(vm.state.value)
        XCTAssertTrue(vm.state.error is AsyncResourceTestError)
        XCTAssertEqual(cleaned.values, [1])
        withExtendedLifetime(cancellables) {}
    }

    /// ARES-009 — stale success is cleaned without another state notification.
    func testAres009StaleSuccessIsCleaned() async {
        let first = DeferredValue<Int>()
        let second = DeferredValue<Int>()
        let queue = LoaderQueue<Int>([
            { await first.get() },
            { await second.get() },
        ])
        let cleaned = LockedValues<Int>()
        let notifications = LockedCount()
        let vm = makeAsyncResourceVM(loader: queue.load) { cleaned.append($0) }
        let cancellable = vm.propertyChanged.sink { _ in notifications.increment() }
        let older = Task { await vm.load() }
        await fulfillment(of: [first.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)
        let newer = Task { await vm.reload() }
        second.resolve(2)
        await newer.value
        let acceptedNotifications = notifications.value
        let staleCleaned = cleaned.expectation(forCount: 1, "stale success cleaned")
        first.resolve(1)
        await older.value
        await fulfillment(of: [staleCleaned], timeout: hangGuard)

        XCTAssertEqual(cleaned.values, [1])
        XCTAssertEqual(notifications.value, acceptedNotifications)
        // The stale value is never exposed or installed: the state still holds 2.
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 2)
        cancellable.cancel()
    }

    /// ARES-010 — replacement and disposal clean accepted values exactly once.
    func testAres010ReplacementAndDisposalCleanup() async {
        let queue = LoaderQueue<Int>([{ 1 }, { 2 }])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(
            loader: queue.load,
            retention: .retainPrevious
        ) { cleaned.append($0) }

        await vm.load()
        await vm.reload()
        XCTAssertEqual(cleaned.values, [1])
        vm.dispose()
        vm.dispose()

        XCTAssertEqual(cleaned.values, [1, 2])
    }

    /// ARES-010 — without cleanup, neither a replaced nor the current value is
    /// implicitly disposed (values here are VMx view models).
    func testAres010WithoutCleanupNoValueIsDisposed() async {
        let hub = MessageHub()
        let produced = LockedValues<ComponentVMBase>()
        let vm = makeAsyncResourceVM(
            loader: {
                let value = ComponentVMBase(
                    name: "value", hub: hub, dispatcher: ImmediateDispatcher.shared
                )
                produced.append(value)
                return value
            }, retention: .retainPrevious)

        await vm.load()
        await vm.reload()
        vm.dispose()
        vm.dispose()

        XCTAssertEqual(produced.values.count, 2)
        for value in produced.values {
            XCTAssertNotEqual(value.status, .disposed)
        }
    }

    func testReplacementCleanupThatStartsReloadSuppressesSupersededNotification() async {
        let queue = LoaderQueue<Int>([{ 1 }, { 2 }, { 3 }])
        let owner = WeakAsyncResourceBox<Int>()
        let reentered = LockedCount()
        let vm = makeAsyncResourceVM(
            loader: queue.load,
            retention: .retainPrevious,
            cleanup: { value in
                guard value == 1, reentered.value == 0 else { return }
                reentered.increment()
                let completed = DispatchSemaphore(value: 0)
                Task {
                    await owner.value?.reload()
                    completed.signal()
                }
                completed.wait()
            }
        )
        owner.value = vm
        let names = LockedValues<String>()
        let subscription = vm.propertyChanged.sink { names.append($0) }

        await vm.load()
        let baseline = names.values.count
        await vm.reload()

        XCTAssertEqual(Array(names.values.dropFirst(baseline)), ["state", "state", "state"])
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 3)
        XCTAssertEqual(reentered.value, 1)
        withExtendedLifetime(subscription) {}
    }

    /// ARES-011 — disposal cancels active work and makes late completion inert.
    func testAres011DisposeMakesLateWorkInert() async {
        let deferred = DeferredValue<Int>()
        let cleaned = LockedValues<Int>()
        let cancellations = LockedCount()
        let vm = makeAsyncResourceVM(
            loader: {
                await recordingCancellation(cancellations) { await deferred.get() }
            }, cleanup: { cleaned.append($0) })
        let intent = Task { await vm.load() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertEqual(cancellations.value, 0)

        let notifications = LockedCount()
        let stateCancellable = vm.propertyChanged.sink { _ in notifications.increment() }
        let commandCancellables = [
            vm.loadCommand.canExecuteChanged,
            vm.reloadCommand.canExecuteChanged,
            vm.cancelCommand.canExecuteChanged,
        ].map { $0.sink { notifications.increment() } }

        vm.dispose()
        vm.dispose()
        // The current loader received cancellation exactly once.
        XCTAssertEqual(cancellations.value, 1)
        await intent.value
        let statusAfterDispose = vm.state.status
        let notificationsAfterDispose = notifications.value

        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertFalse(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
        await vm.load()
        await vm.reload()
        vm.cancel()
        let lateCleaned = cleaned.expectation(forCount: 1, "late success cleaned after disposal")
        deferred.resolve(8)
        await fulfillment(of: [lateCleaned], timeout: hangGuard)

        XCTAssertEqual(vm.status, .disposed)
        XCTAssertEqual(vm.state.status, statusAfterDispose)
        XCTAssertNil(vm.state.value)
        XCTAssertEqual(notifications.value, notificationsAfterDispose)
        XCTAssertEqual(cleaned.values, [8])
        XCTAssertEqual(cancellations.value, 1)
        withExtendedLifetime((stateCancellable, commandCancellables)) {}
    }

    /// ARES-011 — a load started from an observer of the Disposed publication
    /// calls no loader and leaves the state Idle. The observer cannot await
    /// the async intent, so it keeps the task and the test awaits it after
    /// `dispose()` returns.
    func testAres011LoadFromDisposedObserverStartsNoLoader() async {
        let calls = LockedCount()
        let hub = MessageHub()
        let vm = AsyncResourceVM<Int>(
            name: "resource",
            loader: {
                calls.increment()
                return 1
            },
            hub: hub,
            dispatcher: ImmediateDispatcher.shared
        )
        let intents = LockedValues<Task<Void, Never>>()
        let subscription = hub.messages
            .compactMap { ($0 as? ConstructionStatusChangedMessage)?.status }
            .sink { status in
                if status == .disposed {
                    intents.append(Task { await vm.load() })
                }
            }

        vm.dispose()
        let pending = intents.values
        for intent in pending {
            await intent.value
        }

        XCTAssertEqual(pending.count, 1)
        XCTAssertEqual(calls.value, 0)
        XCTAssertEqual(vm.state.status, .idle)
        withExtendedLifetime(subscription) {}
    }

    /// ARES-011 — a reload started from an observer of the Disposed publication
    /// calls no loader, and the accepted value is cleaned exactly once by
    /// disposal. The intent is kept as a task, as in the load case above.
    func testAres011ReloadFromDisposedObserverStartsNoLoader() async {
        let calls = LockedCount()
        let cleaned = LockedValues<Int>()
        let hub = MessageHub()
        let vm = AsyncResourceVM<Int>(
            name: "resource",
            loader: {
                calls.increment()
                return calls.value
            },
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            cleanupValue: { cleaned.append($0) }
        )
        await vm.load()
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(calls.value, 1)

        let intents = LockedValues<Task<Void, Never>>()
        let subscription = hub.messages
            .compactMap { ($0 as? ConstructionStatusChangedMessage)?.status }
            .sink { status in
                if status == .disposed {
                    intents.append(Task { await vm.reload() })
                }
            }

        vm.dispose()
        let pending = intents.values
        for intent in pending {
            await intent.value
        }

        XCTAssertEqual(pending.count, 1)
        XCTAssertEqual(calls.value, 1)
        XCTAssertEqual(cleaned.values, [1])
        withExtendedLifetime(subscription) {}
    }

    func testReentrantDisposeDuringLoadingNotificationPreventsLoaderStart() async {
        let calls = LockedCount()
        let vm = makeAsyncResourceVM {
            calls.increment()
            return 1
        }
        let subscription = vm.propertyChanged.sink { propertyName in
            if propertyName == "state" {
                vm.dispose()
            }
        }

        await vm.load()

        XCTAssertEqual(calls.value, 0)
        XCTAssertEqual(vm.status, .disposed)
        withExtendedLifetime(subscription) {}
    }

    /// When a cleanup callback disposes the VM mid-reload, the `resourceDisposed`
    /// guard must (a) stop the loader from restarting and (b) suppress
    /// AsyncResourceVM's own "state" notification. The terminal Disposed
    /// transition still publishes the lifecycle pair "status"/"isConstructed"
    /// per LIFE-004 / spec/02 invariant 4 (every Status change publishes) —
    /// matching the C#/Python/TypeScript ARES-011 analogs.
    func testDiscardCleanupDisposalPreventsLoaderRestartAndSuppressesStateNotification() async {
        let calls = LockedCount()
        let owner = WeakAsyncResourceBox<Int>()
        let vm = makeAsyncResourceVM(
            loader: {
                calls.increment()
                return 1
            },
            cleanup: { _ in owner.value?.dispose() }
        )
        owner.value = vm
        await vm.load()
        let names = LockedValues<String>()
        let subscription = vm.propertyChanged.sink { names.append($0) }

        await vm.reload()

        XCTAssertEqual(calls.value, 1)
        XCTAssertFalse(names.values.contains("state"))
        XCTAssertEqual(names.values, ["status", "isConstructed"])
        XCTAssertEqual(vm.status, .disposed)
        withExtendedLifetime(subscription) {}
    }

    /// ARES-012 — a loader's own cancellation restores Idle on an initial load.
    /// The loader throws `CancellationError` while its task is not cancelled.
    /// The intent completes normally, and nothing enters Error.
    func testAres012LoaderSelfCancellationRestoresIdleOnInitialLoad() async {
        let notCancelled = LockedValues<Bool>()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM {
            notCancelled.append(!Task.isCancelled)
            throw CancellationError()
        }

        await vm.load()

        XCTAssertEqual(notCancelled.values, [true])
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.value)
        XCTAssertNil(vm.state.error)
        XCTAssertTrue(vm.loadCommand.canExecute())
        XCTAssertFalse(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
    }

    /// ARES-012 — through the load command, a loader's own cancellation
    /// restores Idle and reaches no command error channel.
    func testAres012LoaderSelfCancellationThroughLoadCommandEmitsNoError() async {
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM {
            throw CancellationError()
        }
        let commandErrors = LockedCount()
        let errorsCancellable = vm.loadCommand.errors.sink { _ in commandErrors.increment() }
        let names = LockedValues<String>()
        let stateCancellable = vm.propertyChanged.sink { names.append($0) }
        let settled = names.expectation(forCount: 2, "Loading then Idle published")

        vm.loadCommand.execute()
        await fulfillment(of: [settled], timeout: hangGuard)
        // Let the command body settle before checking the error channel.
        try? await Task.sleep(nanoseconds: 20_000_000)

        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.error)
        XCTAssertEqual(commandErrors.value, 0)
        XCTAssertTrue(vm.loadCommand.canExecute())
        withExtendedLifetime((errorsCancellable, stateCancellable)) {}
    }

    /// ARES-012 — a discard reload that the loader cancels restores Idle.
    /// The old value is cleaned once, at reload start.
    func testAres012LoaderSelfCancellationOnDiscardReloadRestoresIdle() async {
        let queue = LoaderQueue<Int>([
            { 3 },
            { throw CancellationError() },
        ])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(loader: queue.load) { cleaned.append($0) }
        await vm.load()
        let commandErrors = LockedCount()
        let errorCancellables = [vm.loadCommand.errors, vm.reloadCommand.errors]
            .map { $0.sink { _ in commandErrors.increment() } }

        await vm.reload()

        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.value)
        XCTAssertNil(vm.state.error)
        XCTAssertEqual(commandErrors.value, 0)
        XCTAssertEqual(cleaned.values, [3])
        XCTAssertTrue(vm.loadCommand.canExecute())
        XCTAssertFalse(vm.reloadCommand.canExecute())
        withExtendedLifetime(errorCancellables) {}
    }

    /// ARES-012 — a retained reload that the loader cancels restores
    /// Ready(old) and cleans nothing.
    func testAres012LoaderSelfCancellationOnRetainedReloadRestoresReady() async {
        let queue = LoaderQueue<Int>([
            { 3 },
            { throw CancellationError() },
        ])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(loader: queue.load, retention: .retainPrevious) {
            cleaned.append($0)
        }
        await vm.load()
        let commandErrors = LockedCount()
        let errorCancellables = [vm.loadCommand.errors, vm.reloadCommand.errors]
            .map { $0.sink { _ in commandErrors.increment() } }

        await vm.reload()

        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 3)
        XCTAssertNil(vm.state.error)
        XCTAssertEqual(commandErrors.value, 0)
        XCTAssertEqual(cleaned.values, [])
        XCTAssertTrue(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
        withExtendedLifetime(errorCancellables) {}
    }

    /// ARES-013 — a discard retry cancelled from a value-less Error restores Error.
    /// Catalog clauses: the cancelled reload restores the stable Error state
    /// without publishing Idle, no value is cleaned, and the intent completes
    /// without a command error.
    func testAres013CancelledDiscardRetryFromErrorRestoresError() async {
        let deferred = DeferredValue<Int>()
        let queue = LoaderQueue<Int>([
            { throw AsyncResourceTestError.failed },
            { await deferred.get() },
        ])
        let cleaned = LockedValues<Int>()
        let vm = makeAsyncResourceVM(loader: queue.load) { cleaned.append($0) }
        await vm.load()
        XCTAssertEqual(vm.state.status, .error)

        let publishedStatuses = LockedValues<AsyncResourceStatus>()
        let stateCancellable = vm.propertyChanged
            .filter { $0 == "state" }
            .sink { _ in publishedStatuses.append(vm.state.status) }
        let commandErrors = LockedCount()
        let errorCancellable = vm.reloadCommand.errors.sink { _ in commandErrors.increment() }

        let intent = Task { await vm.reload() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)

        vm.cancel()
        await intent.value
        XCTAssertEqual(vm.state.status, .error)
        XCTAssertNil(vm.state.value)
        XCTAssertEqual(cleaned.values, [])
        XCTAssertFalse(publishedStatuses.values.contains(.idle))
        XCTAssertEqual(publishedStatuses.values.last, .error)
        XCTAssertEqual(commandErrors.value, 0)
        withExtendedLifetime((stateCancellable, errorCancellable)) {}
    }

    /// ARES-012 — a superseded loader's cancellation is a stale completion.
    /// It publishes nothing, and the newer operation stays current.
    func testAres012SupersededLoaderCancellationIsStale() async {
        let first = DeferredValue<Int>()
        let second = DeferredValue<Int>()
        let olderFinished = expectation(description: "older loader threw")
        let queue = LoaderQueue<Int>([
            {
                _ = await first.get()
                olderFinished.fulfill()
                throw CancellationError()
            },
            { await second.get() },
        ])
        let vm = makeAsyncResourceVM(loader: queue.load)
        let older = Task { await vm.load() }
        await fulfillment(of: [first.parked], timeout: hangGuard)
        let newer = Task { await vm.reload() }
        await fulfillment(of: [second.parked], timeout: hangGuard)
        let notifications = LockedCount()
        let cancellables =
            [vm.propertyChanged.sink { _ in notifications.increment() }]
            + [
                vm.loadCommand.canExecuteChanged, vm.reloadCommand.canExecuteChanged,
                vm.cancelCommand.canExecuteChanged,
            ]
            .map { $0.sink { notifications.increment() } }
        let commandErrors = LockedCount()
        let errorCancellables = [vm.loadCommand.errors, vm.reloadCommand.errors]
            .map { $0.sink { _ in commandErrors.increment() } }

        first.resolve(1)
        await older.value
        await fulfillment(of: [olderFinished], timeout: hangGuard)
        // Let the stale completion settle before checking that it was inert.
        try? await Task.sleep(nanoseconds: 20_000_000)

        XCTAssertEqual(notifications.value, 0)
        XCTAssertEqual(commandErrors.value, 0)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertTrue(vm.cancelCommand.canExecute())

        second.resolve(2)
        await newer.value
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 2)
        withExtendedLifetime((cancellables, errorCancellables)) {}
    }

    /// ARES-014 — refresh from Idle starts one load and reaches Ready.
    func testAres014RefreshFromIdleStartsOneLoad() async {
        let deferred = DeferredValue<Int>()
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: {
            calls.increment()
            return await deferred.get()
        })

        let intent = Task { await vm.refresh() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertEqual(calls.value, 1)

        deferred.resolve(5)
        await intent.value

        XCTAssertEqual(calls.value, 1)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 5)
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertTrue(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
    }

    /// ARES-014 — refresh in Ready and again in Error starts one reload each.
    func testAres014RefreshFromReadyAndErrorStartsOneReloadEach() async {
        let queue = LoaderQueue<Int>([
            { 1 },
            { throw AsyncResourceTestError.failed },
            { 4 },
        ])
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: queue.load)

        await vm.load()
        XCTAssertEqual(vm.state.status, .ready)

        await vm.refresh()
        XCTAssertEqual(vm.state.status, .error)
        XCTAssertNil(vm.state.value)
        XCTAssertTrue(vm.state.error is AsyncResourceTestError)
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertTrue(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())

        await vm.refresh()
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 4)
        XCTAssertNil(vm.state.error)
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertTrue(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
    }

    /// ARES-014 — refresh while Loading supersedes the older operation.
    /// Catalog clauses: the older loader receives cancellation, and only the
    /// newer completion determines the final state.
    func testAres014RefreshWhileLoadingSupersedesOlder() async {
        let first = DeferredValue<Int>()
        let second = DeferredValue<Int>()
        let olderCancellations = LockedCount()
        let queue = LoaderQueue<Int>([
            { await recordingCancellation(olderCancellations) { await first.get() } },
            { await second.get() },
        ])
        let cleaned = LockedValues<Int>()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: queue.load) {
            cleaned.append($0)
        }
        let older = Task { await vm.load() }
        await fulfillment(of: [first.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)

        let newer = Task { await vm.refresh() }
        await fulfillment(of: [second.parked], timeout: hangGuard)
        XCTAssertEqual(olderCancellations.value, 1)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertTrue(vm.cancelCommand.canExecute())

        second.resolve(2)
        await newer.value
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 2)
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertTrue(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())

        // The superseded loader finishes last: its value is cleaned, and the
        // state keeps the newer value.
        let staleCleaned = cleaned.expectation(forCount: 1, "older completion processed")
        first.resolve(1)
        await older.value
        await fulfillment(of: [staleCleaned], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 2)
    }

    /// ARES-014 — refresh after disposal calls no loader and publishes no state.
    func testAres014RefreshAfterDisposeStartsNoLoader() async {
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: {
            calls.increment()
            return 1
        })
        let notifications = LockedCount()
        let stateCancellable = vm.propertyChanged
            .filter { $0 == "state" }
            .sink { _ in notifications.increment() }

        vm.dispose()
        let afterDispose = notifications.value
        await vm.refresh()

        XCTAssertEqual(calls.value, 0)
        XCTAssertEqual(notifications.value, afterDispose)
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertEqual(vm.status, .disposed)
        withExtendedLifetime(stateCancellable) {}
    }

    /// ARES-015 — ensureLoaded from Idle starts one load.
    func testAres015EnsureLoadedFromIdleStartsOneLoad() async {
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: {
            calls.increment()
            return 1
        })

        await vm.ensureLoaded()

        XCTAssertEqual(calls.value, 1)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 1)
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertTrue(vm.reloadCommand.canExecute())
    }

    /// ARES-015 — ensureLoaded in Error starts one reload as a retry.
    func testAres015EnsureLoadedFromErrorRetriesOnce() async {
        let queue = LoaderQueue<Int>([
            { throw AsyncResourceTestError.failed },
            { 4 },
        ])
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: queue.load)

        await vm.load()
        XCTAssertEqual(vm.state.status, .error)

        await vm.ensureLoaded()
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 4)
        XCTAssertNil(vm.state.error)
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertTrue(vm.reloadCommand.canExecute())
    }

    /// ARES-015 — ensureLoaded in Ready starts no loader and publishes nothing.
    /// Catalog clauses: no loader call starts, and no state or command
    /// notification occurs.
    func testAres015EnsureLoadedInReadyStartsNothing() async {
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: {
            calls.increment()
            return 1
        })
        await vm.load()
        XCTAssertEqual(vm.state.status, .ready)

        let notifications = LockedCount()
        let cancellables =
            [vm.propertyChanged.sink { _ in notifications.increment() }]
            + [
                vm.loadCommand.canExecuteChanged, vm.reloadCommand.canExecuteChanged,
                vm.cancelCommand.canExecuteChanged,
            ]
            .map { $0.sink { notifications.increment() } }

        await vm.ensureLoaded()

        XCTAssertEqual(calls.value, 1)
        XCTAssertEqual(notifications.value, 0)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 1)
        withExtendedLifetime(cancellables) {}
    }

    /// ARES-015 — ensureLoaded while Loading starts no loader, keeps the current
    /// operation, and completes before that operation settles.
    func testAres015EnsureLoadedWhileLoadingReturnsBeforeSettle() async {
        let deferred = DeferredValue<Int>()
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: {
            calls.increment()
            return await deferred.get()
        })
        let intent = Task { await vm.load() }
        await fulfillment(of: [deferred.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)

        let notifications = LockedCount()
        let subscription = vm.propertyChanged.sink { _ in notifications.increment() }
        let returned = expectation(description: "ensureLoaded returned while loading")
        let ensure = Task {
            await vm.ensureLoaded()
            returned.fulfill()
        }
        await fulfillment(of: [returned], timeout: hangGuard)

        XCTAssertEqual(calls.value, 1)
        XCTAssertEqual(notifications.value, 0)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertTrue(vm.cancelCommand.canExecute())

        deferred.resolve(6)
        await intent.value
        await ensure.value
        XCTAssertEqual(calls.value, 1)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 6)
        withExtendedLifetime(subscription) {}
    }

    /// ARES-015 — ensureLoaded after disposal calls no loader and publishes no state.
    func testAres015EnsureLoadedAfterDisposeStartsNoLoader() async {
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: {
            calls.increment()
            return 1
        })
        let notifications = LockedCount()
        let stateCancellable = vm.propertyChanged
            .filter { $0 == "state" }
            .sink { _ in notifications.increment() }

        vm.dispose()
        let afterDispose = notifications.value
        await vm.ensureLoaded()

        XCTAssertEqual(calls.value, 0)
        XCTAssertEqual(notifications.value, afterDispose)
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertEqual(vm.status, .disposed)
        withExtendedLifetime(stateCancellable) {}
    }

    /// ARES-016 — reset from Ready returns to Idle under each retention policy,
    /// publishes exactly one state change, and invalidates the three command predicates.
    func testAres016ResetFromReadyReturnsToIdle() async {
        for retention in [AsyncResourceRetention.discardPrevious, .retainPrevious] {
            let calls = LockedCount()
            let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
                loader: {
                    calls.increment()
                    return 1
                }, retention: retention)
            await vm.load()
            XCTAssertEqual(vm.state.status, .ready, "\(retention)")

            let stateChanges = LockedCount()
            let stateSubscription = vm.propertyChanged
                .filter { $0 == "state" }
                .sink { _ in stateChanges.increment() }
            let commandChanges = LockedCount()
            let commandSubscriptions = [
                vm.loadCommand.canExecuteChanged,
                vm.reloadCommand.canExecuteChanged,
                vm.cancelCommand.canExecuteChanged,
            ].map { $0.sink { _ in commandChanges.increment() } }

            vm.reset()

            XCTAssertEqual(stateChanges.value, 1, "\(retention)")
            XCTAssertEqual(commandChanges.value, 3, "\(retention)")
            XCTAssertEqual(vm.state.status, .idle, "\(retention)")
            XCTAssertNil(vm.state.value)
            XCTAssertTrue(vm.loadCommand.canExecute())
            XCTAssertFalse(vm.reloadCommand.canExecute())
            XCTAssertFalse(vm.cancelCommand.canExecute())
            XCTAssertEqual(calls.value, 1)
            withExtendedLifetime((stateSubscription, commandSubscriptions)) {}
        }
    }

    /// ARES-016 — reset from a value-bearing Error (retained reload failure)
    /// returns to Idle, publishes one state change, and leaves only load executable.
    func testAres016ResetFromValueBearingErrorReturnsToIdle() async {
        let queue = LoaderQueue<Int>([
            { 1 },
            { throw AsyncResourceTestError.failed },
        ])
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
            loader: queue.load,
            retention: .retainPrevious
        )
        await vm.load()
        await vm.reload()
        XCTAssertEqual(vm.state.status, .error)
        XCTAssertEqual(vm.state.value, 1)

        let stateChanges = LockedCount()
        let subscription = vm.propertyChanged
            .filter { $0 == "state" }
            .sink { _ in stateChanges.increment() }

        vm.reset()

        XCTAssertEqual(stateChanges.value, 1)
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.value)
        XCTAssertNil(vm.state.error)
        XCTAssertTrue(vm.loadCommand.canExecute())
        XCTAssertFalse(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())
        withExtendedLifetime(subscription) {}
    }

    /// ARES-016 — reset from a value-less Error returns to Idle under each retention
    /// policy, publishes one state change, and leaves only load executable.
    func testAres016ResetFromValuelessErrorReturnsToIdle() async {
        for retention in [AsyncResourceRetention.discardPrevious, .retainPrevious] {
            let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
                loader: { throw AsyncResourceTestError.failed },
                retention: retention
            )
            await vm.load()
            XCTAssertEqual(vm.state.status, .error, "\(retention)")
            XCTAssertNil(vm.state.value, "\(retention)")

            let stateChanges = LockedCount()
            let subscription = vm.propertyChanged
                .filter { $0 == "state" }
                .sink { _ in stateChanges.increment() }

            vm.reset()

            XCTAssertEqual(stateChanges.value, 1, "\(retention)")
            XCTAssertEqual(vm.state.status, .idle, "\(retention)")
            XCTAssertNil(vm.state.error, "\(retention)")
            XCTAssertTrue(vm.loadCommand.canExecute())
            XCTAssertFalse(vm.reloadCommand.canExecute())
            XCTAssertFalse(vm.cancelCommand.canExecute())
            withExtendedLifetime(subscription) {}
        }
    }

    /// ARES-016 — reset while Loading returns to Idle under each retention policy,
    /// publishes one state change, and the awaited load completes normally once the
    /// loader finishes.
    func testAres016ResetWhileLoadingReturnsToIdle() async {
        for retention in [AsyncResourceRetention.discardPrevious, .retainPrevious] {
            let deferred = DeferredValue<Int>()
            let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
                loader: {
                    await deferred.get()
                }, retention: retention)
            let intent = Task { await vm.load() }
            await fulfillment(of: [deferred.parked], timeout: hangGuard)
            XCTAssertEqual(vm.state.status, .loading, "\(retention)")

            let stateChanges = LockedCount()
            let subscription = vm.propertyChanged
                .filter { $0 == "state" }
                .sink { _ in stateChanges.increment() }

            vm.reset()

            XCTAssertEqual(stateChanges.value, 1, "\(retention)")
            XCTAssertEqual(vm.state.status, .idle, "\(retention)")
            XCTAssertTrue(vm.loadCommand.canExecute())
            XCTAssertFalse(vm.reloadCommand.canExecute())
            XCTAssertFalse(vm.cancelCommand.canExecute())

            deferred.resolve(3)
            await intent.value
            XCTAssertEqual(vm.state.status, .idle, "\(retention)")
            XCTAssertEqual(stateChanges.value, 1, "\(retention)")
            withExtendedLifetime(subscription) {}
        }
    }

    /// ARES-016 — reset from Idle, and after disposal, publishes nothing and
    /// never calls the loader.
    func testAres016ResetFromIdleAndAfterDisposeIsSilent() async {
        let calls = LockedCount()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: {
            calls.increment()
            return 1
        })
        let stateChanges = LockedCount()
        let subscription = vm.propertyChanged
            .filter { $0 == "state" }
            .sink { _ in stateChanges.increment() }

        vm.reset()
        XCTAssertEqual(stateChanges.value, 0)
        XCTAssertEqual(vm.state.status, .idle)

        vm.dispose()
        let afterDispose = stateChanges.value
        vm.reset()

        XCTAssertEqual(calls.value, 0)
        XCTAssertEqual(stateChanges.value, afterDispose)
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertEqual(vm.status, .disposed)
        withExtendedLifetime(subscription) {}
    }

    /// ARES-017 — reset cleans the accepted value exactly once, and a later reset
    /// or disposal cleans nothing more.
    func testAres017ResetCleansAcceptedValueOnce() async {
        let cleaned = LockedValues<Int>()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
            loader: { 1 },
            cleanup: { cleaned.append($0) }
        )
        await vm.load()

        vm.reset()
        XCTAssertEqual(cleaned.values, [1])
        vm.reset()
        vm.dispose()

        XCTAssertEqual(cleaned.values, [1])
        XCTAssertEqual(vm.state.status, .idle)
    }

    /// ARES-017 — reset makes an in-flight retained reload stale: the retained value
    /// and the late result are each cleaned once, the late result is never installed,
    /// no further state change is published, and the awaited reload completes normally
    /// with no async-command error.
    func testAres017ResetMakesInFlightReloadStale() async {
        let late = DeferredValue<Int>()
        let queue = LoaderQueue<Int>([
            { 2 },
            { await late.get() },
        ])
        let cleaned = LockedValues<Int>()
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
            loader: queue.load,
            retention: .retainPrevious
        ) { cleaned.append($0) }
        let stateChanges = LockedCount()
        let subscription = vm.propertyChanged
            .filter { $0 == "state" }
            .sink { _ in stateChanges.increment() }
        let commandErrors = LockedCount()
        let errorSubscriptions = [vm.loadCommand.errors, vm.reloadCommand.errors]
            .map { $0.sink { _ in commandErrors.increment() } }

        await vm.load()
        XCTAssertEqual(vm.state.value, 2)
        let reload = Task { await vm.reload() }
        await fulfillment(of: [late.parked], timeout: hangGuard)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertEqual(vm.state.value, 2)

        let beforeReset = stateChanges.value
        vm.reset()
        XCTAssertEqual(cleaned.values, [2])
        XCTAssertEqual(stateChanges.value, beforeReset + 1)
        XCTAssertEqual(vm.state.status, .idle)

        let lateCleaned = cleaned.expectation(forCount: 2, "late value cleaned")
        late.resolve(3)
        await reload.value
        await fulfillment(of: [lateCleaned], timeout: hangGuard)

        XCTAssertEqual(cleaned.values, [2, 3])
        XCTAssertEqual(vm.state.status, .idle)
        XCTAssertNil(vm.state.value)
        XCTAssertEqual(stateChanges.value, beforeReset + 1)
        XCTAssertEqual(commandErrors.value, 0)
        XCTAssertFalse(vm.reloadCommand.canExecute())
        withExtendedLifetime((subscription, errorSubscriptions)) {}
    }

    /// ARES-021 — a reset whose cleanup callback starts a load publishes one state
    /// change, the load's own, and the state reads Loading (ADR-0410).
    func testAres021ResetWhoseCleanupStartsALoadPublishesOneStateChange() async {
        let release = DeferredValue<Int>()
        let queue = LoaderQueue<Int>([
            { 1 },
            { await release.get() },
        ])
        let owner = WeakAsyncResourceBox<Int>()
        let stateChanges = LockedCount()
        let started = LockedCount()
        let loaded = XCTestExpectation(description: "the load started by the cleanup returned")
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(
            loader: queue.load,
            cleanup: { value in
                guard value == 1, started.value == 0 else { return }
                started.increment()
                Task.detached {
                    await owner.value?.load()
                    loaded.fulfill()
                }
                let deadline = Date().addingTimeInterval(hangGuard)
                while stateChanges.value < 1 && Date() < deadline {
                    Thread.sleep(forTimeInterval: 0.001)
                }
            }
        )
        owner.value = vm
        await vm.load()
        XCTAssertEqual(vm.state.status, .ready)
        let subscription = vm.propertyChanged
            .filter { $0 == "state" }
            .sink { _ in stateChanges.increment() }

        vm.reset()

        XCTAssertEqual(stateChanges.value, 1)
        XCTAssertEqual(vm.state.status, .loading)
        XCTAssertEqual(started.value, 1)

        release.resolve(2)
        await fulfillment(of: [loaded], timeout: hangGuard)
        XCTAssertEqual(vm.state.value, 2)
        vm.dispose()
        withExtendedLifetime(subscription) {}
    }

    /// ARES-021 — a reset whose cleanup callback disposes the resource publishes no
    /// state change after the callback returns (ADR-0410).
    func testAres021ResetWhoseCleanupDisposesPublishesNothingFurther() async {
        let hub = MessageHub()
        let owner = WeakAsyncResourceBox<Int>()
        let stateChanges = LockedCount()
        var changesAtCleanupEnd: Int?
        let vm = makeAsyncResourceVM(
            loader: { 1 },
            cleanup: { (_: Int) in
                owner.value?.dispose()
                changesAtCleanupEnd = stateChanges.value
            },
            hub: hub
        )
        owner.value = vm
        await vm.load()
        XCTAssertEqual(vm.state.status, .ready)
        // The disposal completes propertyChanged, so only the hub can show a later change.
        let subscription = hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.propertyName == "state" }
            .sink { _ in stateChanges.increment() }

        vm.reset()

        XCTAssertNotNil(changesAtCleanupEnd)
        XCTAssertEqual(stateChanges.value, changesAtCleanupEnd)
        XCTAssertEqual(vm.status, .disposed)
        withExtendedLifetime(subscription) {}
    }

    /// ARES-018 — a seeded VM starts in Ready without loading.
    func testAres018SeededVMStartsReadyWithoutLoading() async {
        let hub = MessageHub()
        let notifications = LockedValues<String>()
        let hubCancellable = hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .sink { notifications.append($0.propertyName) }
        let calls = LockedCount()
        let vm = AsyncResourceVM<Int>(
            name: "seeded",
            initialValue: 7,
            loader: {
                calls.increment()
                return 8
            },
            hub: hub,
            dispatcher: ImmediateDispatcher.shared
        )

        XCTAssertEqual(notifications.values, [])
        XCTAssertEqual(calls.value, 0)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 7)
        XCTAssertNil(vm.state.error)
        XCTAssertFalse(vm.loadCommand.canExecute())
        XCTAssertTrue(vm.reloadCommand.canExecute())
        XCTAssertFalse(vm.cancelCommand.canExecute())

        await vm.reload()
        XCTAssertEqual(calls.value, 1)
        XCTAssertEqual(vm.state.status, .ready)
        XCTAssertEqual(vm.state.value, 8)

        let refreshCalls = LockedCount()
        let other = AsyncResourceVM<Int>(
            name: "other",
            initialValue: 3,
            loader: {
                refreshCalls.increment()
                return 4
            },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared
        )
        await other.ensureLoaded()
        XCTAssertEqual(refreshCalls.value, 0)
        XCTAssertEqual(other.state.value, 3)

        await other.refresh()
        XCTAssertEqual(refreshCalls.value, 1)
        XCTAssertEqual(other.state.value, 4)

        // A null seed is a legal value when the element type admits nil.
        let nullable = AsyncResourceVM<String?>(
            name: "nullable",
            initialValue: nil,
            loader: { "loaded" },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared
        )
        guard case .ready(let seed) = nullable.state else {
            XCTFail("a null seed starts in Ready")
            return
        }
        XCTAssertNil(seed)
        XCTAssertFalse(nullable.loadCommand.canExecute())
        withExtendedLifetime(hubCancellable) {}
    }

    /// ARES-019 — a seed is an accepted value for retention and cleanup.
    func testAres019SeedIsAnAcceptedValueForRetentionAndCleanup() async {
        // DiscardPrevious: the seed is released once at reload start, and a
        // cancel restores Idle without cleaning it again.
        let discardCleaned = LockedValues<Int>()
        let discardParked = XCTestExpectation(description: "discard reload parked")
        discardParked.assertForOverFulfill = false
        let discardVM = AsyncResourceVM<Int>(
            name: "discard",
            initialValue: 1,
            loader: {
                discardParked.fulfill()
                try await Task.sleep(nanoseconds: 60_000_000_000)
                return 2
            },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            cleanupValue: { discardCleaned.append($0) }
        )
        let discardReload = Task { await discardVM.reload() }
        await fulfillment(of: [discardParked], timeout: hangGuard)
        XCTAssertEqual(discardVM.state.status, .loading)
        XCTAssertNil(discardVM.state.value)
        XCTAssertEqual(discardCleaned.values, [1])

        discardVM.cancel()
        await discardReload.value
        XCTAssertEqual(discardVM.state.status, .idle)
        XCTAssertEqual(discardCleaned.values, [1])

        // RetainPrevious: Loading carries the seed, and a cancel restores
        // Ready(seed) without cleanup.
        let retainCleaned = LockedValues<Int>()
        let retainParked = XCTestExpectation(description: "retained reload parked")
        retainParked.assertForOverFulfill = false
        let retainVM = AsyncResourceVM<Int>(
            name: "retain",
            initialValue: 1,
            loader: {
                retainParked.fulfill()
                try await Task.sleep(nanoseconds: 60_000_000_000)
                return 2
            },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            retention: .retainPrevious,
            cleanupValue: { retainCleaned.append($0) }
        )
        let retainReload = Task { await retainVM.reload() }
        await fulfillment(of: [retainParked], timeout: hangGuard)
        XCTAssertEqual(retainVM.state.status, .loading)
        XCTAssertEqual(retainVM.state.value, 1)
        XCTAssertEqual(retainCleaned.values, [])

        retainVM.cancel()
        await retainReload.value
        XCTAssertEqual(retainVM.state.status, .ready)
        XCTAssertEqual(retainVM.state.value, 1)
        XCTAssertEqual(retainCleaned.values, [])

        // RetainPrevious with a failing reload: Error carries the seed, which
        // is still owned and is cleaned once at disposal.
        let failedCleaned = LockedValues<Int>()
        let failingVM = AsyncResourceVM<Int>(
            name: "failing",
            initialValue: 1,
            loader: { throw AsyncResourceTestError.failed },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            retention: .retainPrevious,
            cleanupValue: { failedCleaned.append($0) }
        )
        await failingVM.reload()
        XCTAssertEqual(failingVM.state.status, .error)
        XCTAssertEqual(failingVM.state.value, 1)
        XCTAssertNotNil(failingVM.state.error)
        XCTAssertEqual(failedCleaned.values, [])
        failingVM.dispose()
        XCTAssertEqual(failedCleaned.values, [1])

        // A replacing success cleans the seed once; disposal then cleans the
        // new value once.
        let replacedCleaned = LockedValues<Int>()
        let replacingVM = AsyncResourceVM<Int>(
            name: "replacing",
            initialValue: 1,
            loader: { 2 },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            retention: .retainPrevious,
            cleanupValue: { replacedCleaned.append($0) }
        )
        await replacingVM.reload()
        XCTAssertEqual(replacingVM.state.value, 2)
        XCTAssertEqual(replacedCleaned.values, [1])
        replacingVM.dispose()
        XCTAssertEqual(replacedCleaned.values, [1, 2])

        // reset() releases the seed once; a second reset from Idle is a no-op.
        let resetCleaned = LockedValues<Int>()
        let resetVM = AsyncResourceVM<Int>(
            name: "reset",
            initialValue: 10,
            loader: { 11 },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            cleanupValue: { resetCleaned.append($0) }
        )
        resetVM.reset()
        XCTAssertEqual(resetVM.state.status, .idle)
        XCTAssertEqual(resetCleaned.values, [10])
        resetVM.reset()
        resetVM.dispose()
        XCTAssertEqual(resetCleaned.values, [10])

        // Two disposals of a seeded VM clean the seed once.
        let disposedCleaned = LockedValues<Int>()
        let disposedVM = AsyncResourceVM<Int>(
            name: "disposed",
            initialValue: 20,
            loader: { 21 },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            cleanupValue: { disposedCleaned.append($0) }
        )
        disposedVM.dispose()
        disposedVM.dispose()
        XCTAssertEqual(disposedCleaned.values, [20])
    }

    /// ARES-020 — the value-or accessor follows the state shape, including a
    /// carried nil.
    func testAres020ValueOrFollowsTheStateShape() {
        let fallback: String? = "fallback"
        let failure = AsyncResourceTestError.failed
        let cases: [(AsyncResourceState<String?>, String?)] = [
            (.idle, "fallback"),
            (.loading(previous: nil), "fallback"),
            (.loading(previous: .some("kept")), "kept"),
            (.ready("ready"), "ready"),
            (.ready(nil), nil),
            (.error(previous: nil, cause: failure), "fallback"),
            (.error(previous: .some("kept"), cause: failure), "kept"),
            (.error(previous: .some(nil), cause: failure), nil),
        ]
        for (state, expected) in cases {
            XCTAssertEqual(state.value ?? fallback, expected)
        }
    }

    /// ARES-022 — An async resource reports the component view-model type.
    func testAres022ReportsTheComponentType() {
        let vm: AsyncResourceVM<Int> = makeAsyncResourceVM(loader: { 1 })
        XCTAssertEqual(vm.type, .component)
        vm.dispose()
    }

}
