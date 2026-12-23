//
// The keyed resources of a view-model (phase 7, #2155): `keyedResource` and
// `followKey` (R14.1, R14.2), the driver's rules (R14.3 to R14.5), the policy
// options (R14.6), the error route (R14.7), the handles (R12.10) and the
// registrations after the disposal started (R12.2). Ports the cases of the
// prototype's `keyed.test.ts`, `attack-r1-keyed.test.ts` and
// `attack-r2-keyed.test.ts`; each test names the rules it checks and the
// case it ports.
//
// A load completes in its loader's task, on another thread (#2164). So no
// load completes while a test writes: a loader waits at its gate until the
// test opens it, a cancellation only marks the gate, which the test opens at
// its end, and the test waits for each completion before its next write or
// read. A test counts the Loading entries synchronously after each write and
// then waits until the loaders recorded their keys.
//
import Combine
import XCTest

@testable import VMx

private struct Offline: Error {}

/// A loaded value. It is a class, so the release of a value that a
/// superseded load returned shows that the load's completion is over.
private final class Payload {
    let text: String
    private let released: XCTestExpectation?

    init(_ text: String, released: XCTestExpectation? = nil) {
        self.text = text
        self.released = released
    }

    deinit { released?.fulfill() }
}

/// One load: its key, and the gate where its loader waits until the test
/// opens it. A cancellation of the load's task only marks the gate.
private final class LoadGate<Key>: @unchecked Sendable {
    let key: Key
    /// Fulfilled when the load's task is cancelled. A task that a consumer's
    /// intent started may be cancelled after the intent's own thread
    /// installed it, so a test waits for this.
    let cancellation = XCTestExpectation(description: "the load's task was cancelled")
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Payload, any Error>?
    private var pending: Result<Payload, any Error>?
    private var cancelled = false
    private var opened = false

    init(_ key: Key) {
        self.key = key
        cancellation.assertForOverFulfill = false
    }

    var isCancelled: Bool { lock.withLock { cancelled } }
    var isOpened: Bool { lock.withLock { opened } }

    /// Waits until the gate opens. `parked` runs after a cancellation that
    /// came before the call was marked.
    func wait(parked: () -> Void) async throws -> Payload {
        try await withTaskCancellationHandler {
            parked()
            return try await withCheckedThrowingContinuation { continuation in
                let ready: Result<Payload, any Error>? = lock.withLock {
                    guard let pending else {
                        self.continuation = continuation
                        return nil
                    }
                    self.pending = nil
                    return pending
                }
                if let ready { continuation.resume(with: ready) }
            }
        } onCancel: {
            lock.withLock { cancelled = true }
            cancellation.fulfill()
        }
    }

    /// Opens the gate with `outcome`; a gate opens once.
    func open(_ outcome: Result<Payload, any Error>) {
        let waiting: CheckedContinuation<Payload, any Error>? = lock.withLock {
            guard !opened else { return nil }
            opened = true
            guard let continuation else {
                pending = outcome
                return nil
            }
            self.continuation = nil
            return continuation
        }
        waiting?.resume(with: outcome)
    }
}

/// The loads of one resource: each records its key and waits at a new gate.
private final class KeyedLoads<Key: Equatable>: @unchecked Sendable {
    private let lock = NSLock()
    private var gates: [LoadGate<Key>] = []
    private var countWaits: [(count: Int, expectation: XCTestExpectation)] = []
    private var exited = 0
    private var exitWait: (count: Int, expectation: XCTestExpectation)?
    private var closed = false

    /// The `load` of a keyed resource, or the body of a loader.
    func load(_ key: Key) async throws -> Payload {
        let gate = LoadGate(key)
        defer { noteExit() }
        return try await gate.wait { record(gate) }
    }

    /// The recorded keys, in the order the loaders started.
    var keys: [Key] { lock.withLock { gates.map(\.key) } }

    /// The one gate that is neither cancelled nor opened: the loader of the
    /// load in flight.
    var live: LoadGate<Key>? {
        let waiting = lock.withLock { gates }.filter { !$0.isCancelled && !$0.isOpened }
        return waiting.count == 1 ? waiting[0] : nil
    }

    /// The first gate of `key` that is not opened: a superseded load, when
    /// the load in flight has another key.
    func waiting(_ key: Key) -> LoadGate<Key>? {
        lock.withLock { gates }.first { $0.key == key && !$0.isOpened }
    }

    /// Fulfilled once `count` loaders started, also before this call.
    func count(reaches count: Int) -> XCTestExpectation {
        let expectation = XCTestExpectation(description: "\(count) loads started")
        let reached = lock.withLock { () -> Bool in
            guard gates.count < count else { return true }
            countWaits.append((count, expectation))
            return false
        }
        if reached { expectation.fulfill() }
        return expectation
    }

    /// The end of a test: every gate opens with a cancellation, also one that
    /// a loader makes later. Fulfilled once each loader that started
    /// returned.
    func close() -> XCTestExpectation {
        let expectation = XCTestExpectation(description: "every loader returned")
        let (waiting, done) = lock.withLock { () -> ([LoadGate<Key>], Bool) in
            closed = true
            let done = exited >= gates.count
            if !done { exitWait = (gates.count, expectation) }
            return (gates, done)
        }
        for gate in waiting { gate.open(.failure(CancellationError())) }
        if done { expectation.fulfill() }
        return expectation
    }

    private func record(_ gate: LoadGate<Key>) {
        let (met, isClosed) = lock.withLock { () -> ([XCTestExpectation], Bool) in
            gates.append(gate)
            let met = countWaits.filter { $0.count <= gates.count }.map(\.expectation)
            countWaits.removeAll { $0.count <= gates.count }
            return (met, closed)
        }
        met.forEach { $0.fulfill() }
        if isClosed { gate.open(.failure(CancellationError())) }
    }

    private func noteExit() {
        let met = lock.withLock { () -> XCTestExpectation? in
            exited += 1
            guard let exitWait, exited >= exitWait.count else { return nil }
            self.exitWait = nil
            return exitWait.expectation
        }
        met?.fulfill()
    }
}

/// The status at each `state` message of a resource, in delivery order: one
/// `.loading` per Loading entry (R14.3).
private final class StateLog: @unchecked Sendable {
    private let lock = NSLock()
    private var statuses: [AsyncResourceStatus] = []
    private var subscription: AnyCancellable?

    init(_ resource: AsyncResourceVM<Payload>, hub: MessageHubProtocol) {
        subscription = hub.whenPropertyChanged(resource, "state").sink {
            [weak self, weak resource] _ in
            guard let self, let status = resource?.state.status else { return }
            lock.withLock { self.statuses.append(status) }
        }
    }

    var loadingEntries: Int { lock.withLock { statuses.filter { $0 == .loading }.count } }
}

/// Texts that another thread appends.
private final class LockedTexts: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [String] = []

    func append(_ text: String) {
        lock.withLock { items.append(text) }
    }

    var all: [String] { lock.withLock { items } }
}

private final class Probe {}

/// A resource with its loads and its Loading entries.
private struct Keyed<Key: Equatable> {
    let query: AsyncResourceVM<Payload>
    let loads: KeyedLoads<Key>
    let states: StateLog
}

/// The owner of the prototype's keyed tests: `query` follows `topic` while
/// `hidden` is false, and `statusText` derives from its state.
private final class KeyedOwner: ComponentVM {
    @Observed var topic = "t1"
    @Observed var hidden = false
    @Computed(\KeyedOwner.statusTextValue) var statusText: String
    private(set) var query: AsyncResourceVM<Payload>!

    init(
        hub: MessageHubProtocol, loads: KeyedLoads<String>, options: KeyedDriverOptions,
        cleanup: ((Payload) -> Void)?
    ) {
        super.init(name: "owner", hub: hub, dispatcher: ImmediateDispatcher.shared)
        query = keyedResource(
            key: { [unowned self] in topic }, load: { try await loads.load($0) },
            enabled: { [unowned self] in !hidden }, autoLoad: options.autoLoad,
            cancelWhenDisabled: options.cancelWhenDisabled, retryOnEnable: options.retryOnEnable,
            resumeCancelledFirstLoad: options.resumeCancelledFirstLoad, cleanupValue: cleanup)
    }

    private var statusTextValue: String { query.state.status.rawValue }
}

/// A page key that compares by value (KR8).
private struct PageKey: Equatable {
    let page: Int
}

/// An owner whose key is a struct and whose enable reads `viewers` (KR8).
private final class Paged: ComponentVM {
    @Observed var page = 1
    @Observed var viewers = 1
    private(set) var query: AsyncResourceVM<Payload>!

    init(hub: MessageHubProtocol, loads: KeyedLoads<PageKey>) {
        super.init(name: "paged", hub: hub, dispatcher: ImmediateDispatcher.shared)
        query = keyedResource(
            key: { [unowned self] in PageKey(page: page) }, load: { try await loads.load($0) },
            enabled: { [unowned self] in viewers > 0 }, autoLoad: true)
    }
}

/// An owner with a member resource and a `followKey` driver over it. The
/// resource's loader reads its own input; `probe` is kept only by the
/// driver's `key` and `enabled`.
private final class Follower: ComponentVM {
    @Observed var topic = "t1"
    @Observed var hidden = false
    let resource: AsyncResourceVM<Payload>
    private(set) var handle: ReactionHandle!

    init(
        hub: MessageHubProtocol, loads: KeyedLoads<String>, seeded: Bool, autoLoad: Bool,
        probe: Probe? = nil
    ) {
        let loader = { try await loads.load("reload") }
        resource =
            seeded
            ? AsyncResourceVM(
                name: "page", initialValue: Payload("seed"), loader: loader, hub: hub,
                dispatcher: ImmediateDispatcher.shared)
            : AsyncResourceVM(
                name: "page", loader: loader, hub: hub, dispatcher: ImmediateDispatcher.shared)
        super.init(name: "follower", hub: hub, dispatcher: ImmediateDispatcher.shared)
        _ = try? member(resource)
        handle = followKey(
            resource,
            key: { [unowned self] in
                _ = probe
                return topic
            },
            enabled: { [unowned self] in
                _ = probe
                return !hidden
            }, autoLoad: autoLoad)
    }
}

/// An owner that installs its `followKey` driver in `_onConstruct`, so the
/// driver belongs to that construct (R12.10).
private final class Scoped: ComponentVM {
    @Observed var topic = "t1"
    let resource: AsyncResourceVM<Payload>

    init(hub: MessageHubProtocol, loads: KeyedLoads<String>) {
        resource = AsyncResourceVM(
            name: "page", loader: { try await loads.load("page") }, hub: hub,
            dispatcher: ImmediateDispatcher.shared)
        super.init(name: "scoped", hub: hub, dispatcher: ImmediateDispatcher.shared)
        _ = try? member(resource)
    }

    override func _onConstruct() throws {
        followKey(resource, key: { [unowned self] in topic }, autoLoad: true)
    }
}

/// An owner whose `key()` attempts a write while `topic` is "bad", which
/// fails the driver's evaluation frame (R16.7).
private final class Writer: ComponentVM {
    @Observed var topic = "t1"
    @Observed var marker = 0
    private(set) var query: AsyncResourceVM<Payload>!

    init(hub: MessageHubProtocol, loads: KeyedLoads<String>) {
        super.init(name: "writer", hub: hub, dispatcher: ImmediateDispatcher.shared)
        query = keyedResource(
            key: { [unowned self] in
                if topic == "bad" { try? Reactive.set(\Writer._marker, on: self, to: marker + 1) }
                return topic
            }, load: { try await loads.load($0) }, autoLoad: true)
    }
}

/// A computed whose evaluation calls the throwing forms of both helpers.
private final class Refuser: ComponentVM {
    @Computed(\Refuser.attemptValue) var attempt: Int
    let resource: AsyncResourceVM<Payload>
    var caught: [Error] = []

    init(hub: MessageHubProtocol) {
        resource = AsyncResourceVM(
            name: "page", loader: { Payload("data") }, hub: hub,
            dispatcher: ImmediateDispatcher.shared)
        super.init(name: "refuser", hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    func keyed() throws -> AsyncResourceVM<Payload> {
        try _keyedResource(
            name: nil, key: { "k" }, load: { Payload($0) }, enabled: nil,
            options: KeyedDriverOptions(autoLoad: true), retention: .discardPrevious,
            cleanupValue: nil)
    }

    func follow() throws -> ReactionHandle {
        try _followKey(
            resource, key: { "k" }, enabled: nil, options: KeyedDriverOptions(autoLoad: true))
    }

    private var attemptValue: Int {
        do { _ = try keyed() } catch { caught.append(error) }
        do { _ = try follow() } catch { caught.append(error) }
        return 0
    }

    func readAttempt() throws -> Int { try Reactive.read(\Refuser._attempt, on: self) }
}

final class ReactiveKeyedTests: ReactiveNativeTestCase {
    private let hub = MessageHub()
    /// Disposed at the end of the test, before the gates open.
    private var owners: [ComponentVMBase] = []
    private var closers: [() -> XCTestExpectation] = []

    override func tearDown() {
        // Disposed resources complete nothing: the loaders that the gates
        // release then return into no current operation.
        for owner in owners.reversed() { owner.dispose() }
        wait(for: closers.map { $0() }, timeout: 10)
        owners.removeAll()
        closers.removeAll()
        super.tearDown()
    }

    // ── keyedResource (R14.1, R14.5) ────────────────────────────────────

    func testKeyedCreatesMember() throws {
        // R14.1, R11.1, R11.6: a member with the owner's services and name,
        // yielded by a walk and disposed with its owner; ports keyed.test.ts
        // "creates an AsyncResourceVM member with the owner's services and
        // name"
        let (vm, k) = makeOwner(KeyedDriverOptions())
        XCTAssertEqual(k.query.name, "owner:resource")
        XCTAssertEqual(k.query.hint, "")
        XCTAssertTrue((k.query.hub as AnyObject) === (vm.hub as AnyObject))
        XCTAssertTrue((k.query.dispatcher as AnyObject) === (vm.dispatcher as AnyObject))
        XCTAssertTrue(try walk(vm).contains { $0 === k.query })
        let named = vm.keyedResource(name: "named", key: { "k" }, load: { Payload($0) })
        XCTAssertEqual(named.name, "named")

        try vm.construct()
        XCTAssertEqual(k.query.status, .constructed)
        XCTAssertEqual(named.status, .constructed)
        vm.dispose()
        XCTAssertEqual(k.query.status, .disposed)
        XCTAssertEqual(named.status, .disposed)
        assertLoads(k, [])
    }

    func testKeyedAutoLoadFalse() throws {
        // R14.1, R14.4 rules 1, 2 and 5, R14.5: the first load stays on
        // demand, then each key change reloads and the latest load wins;
        // ports keyed.test.ts "autoLoad false: the first load stays on
        // demand, then the key drives reloads, latest wins"
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: false))
        try vm.construct()
        assertLoads(k, [])
        loadManually(k)
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        XCTAssertEqual(k.query.state.value?.text, "data(t1)")

        vm.topic = "t2"
        assertLoads(k, ["t1", "t2"])
        vm.topic = "t3"
        assertLoads(k, ["t1", "t2", "t3"])
        finishLate(k.loads.waiting("t2"), "data(t2)")
        XCTAssertEqual(k.query.state.status, .loading, "the superseded load is ignored")
        finishCurrent(k, "data(t3)")
        XCTAssertEqual(k.query.state.status, .ready)
        XCTAssertEqual(k.query.state.value?.text, "data(t3)")
    }

    func testKeyedAutoLoadTrue() throws {
        // R14.1, R14.4 rule 1, R15.1: with autoLoad the construct starts one
        // load, and an activated computed over the state is announced; ports
        // keyed.test.ts "autoLoad true loads at construct; the resource state
        // is tracked"
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        Reactive.activate(vm)
        let log = reactiveHubLog(hub)
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        XCTAssertEqual(log.take().filter { $0 == "owner.statusText" }.count, 2)
        XCTAssertEqual(vm.statusText, "Ready")
    }

    // ── Disable, destruct and Error (R14.4 rules 1, 3 and 4) ────────────

    func testDisableCancels() throws {
        // R14.4 rules 1 and 3: a disable cancels the load in flight, and the
        // enable loads the same key again; ports keyed.test.ts "disabling
        // cancels a load in flight and marks it outdated; enabling reloads
        // it"
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        let first = try XCTUnwrap(k.loads.live)
        vm.hidden = true
        XCTAssertEqual(k.query.state.status, .idle, "Idle when the write returns")
        XCTAssertTrue(first.isCancelled)
        assertLoads(k, ["t1"])
        vm.hidden = false
        assertLoads(k, ["t1", "t1"])
    }

    func testKeyChangeWhileDisabled() throws {
        // R14.4 rules 1 and 4: a key change while disabled starts nothing,
        // and the enable loads the new key once; ports keyed.test.ts "a key
        // change while disabled marks it outdated; enabling reloads with the
        // new key"
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        vm.hidden = true
        vm.topic = "t2"
        assertLoads(k, ["t1"])
        vm.hidden = false
        assertLoads(k, ["t1", "t2"])
    }

    func testDestructCancels() throws {
        // R14.4 rule 3, R13.2 step 3, R13.1 step 5: the destruct cancels a
        // load in flight and the construct starts it again; a stopped driver
        // does not follow the key, and the construct loads the new key; ports
        // keyed.test.ts "destruct cancels a load in flight; construct reloads
        // it, and reloads when the key changed meanwhile"
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        let first = try XCTUnwrap(k.loads.live)
        try vm.destruct()
        XCTAssertEqual(k.query.state.status, .idle)
        XCTAssertTrue(first.isCancelled)
        try vm.construct()
        assertLoads(k, ["t1", "t1"])
        finishCurrent(k, "data(t1)")

        try vm.destruct()
        vm.topic = "t3"
        assertLoads(k, ["t1", "t1"])
        XCTAssertEqual(k.query.state.status, .ready)
        try vm.construct()
        assertLoads(k, ["t1", "t1", "t3"])
    }

    func testErrorStateReloads() throws {
        // R14.4 rules 1 and 3, R14.6: an Error loads again at the enable, and
        // with cancelWhenDisabled false a disable keeps the load; ports
        // keyed.test.ts "an Error state reloads when enabled again;
        // cancelWhenDisabled false keeps the load"
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        failCurrent(k)
        XCTAssertEqual(k.query.state.status, .error)
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1", "t1"])

        let (keep, kept) = makeOwner(
            KeyedDriverOptions(autoLoad: true, cancelWhenDisabled: false))
        try keep.construct()
        assertLoads(kept, ["t1"])
        let load = try XCTUnwrap(kept.loads.live)
        keep.hidden = true
        XCTAssertEqual(kept.query.state.status, .loading)
        XCTAssertFalse(load.isCancelled)
        assertLoads(kept, ["t1"])
    }

    // ── Drains, superseded loads and Loading entries ────────────────────

    func testKR1() throws {
        // R14.4 rule 2, R12.11: two key changes in one drain start one load,
        // with the latest key; ports attack-r1-keyed.test.ts KR1
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        let observer = hub.messages.sink { [unowned vm] message in
            guard let change = message as? PropertyChangedMessage, change.senderObject === vm,
                change.propertyName == "topic", vm.topic == "t2"
            else { return }
            vm.topic = "t3"
        }
        vm.topic = "t2"
        assertLoads(k, ["t1", "t3"])
        observer.cancel()
    }

    func testKR2() throws {
        // R14.4 rule 2: superseded loads that complete late, also after the
        // latest one, never replace it, and their values are cleaned up;
        // ports attack-r1-keyed.test.ts KR2
        let cleaned = LockedTexts()
        let (vm, k) = makeOwner(
            KeyedDriverOptions(autoLoad: true), cleanup: { cleaned.append($0.text) })
        try vm.construct()
        assertLoads(k, ["t1"])
        vm.topic = "t2"
        assertLoads(k, ["t1", "t2"])
        vm.topic = "t3"
        assertLoads(k, ["t1", "t2", "t3"])
        finishCurrent(k, "data(t3)")
        finishLate(k.loads.waiting("t2"), "data(t2)")
        finishLate(k.loads.waiting("t1"), "data(t1)")
        XCTAssertEqual(k.query.state.value?.text, "data(t3)")
        XCTAssertEqual(cleaned.all, ["data(t2)", "data(t1)"])
    }

    func testKR3() throws {
        // R14.4 rules 1, 3 and 5: rapid hide and show while loading: each
        // hide cancels, each show loads again, and the last load wins; ports
        // attack-r1-keyed.test.ts KR3
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        vm.hidden = true
        XCTAssertEqual(k.query.state.status, .idle)
        vm.hidden = false
        assertLoads(k, ["t1", "t1"])
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1", "t1", "t1"])
        finishCurrent(k, "third")
        XCTAssertEqual(k.query.state.status, .ready)
        XCTAssertEqual(k.query.state.value?.text, "third")
    }

    func testKR4() throws {
        // R14.4 rule 1, R7: a show and a key change in one change scope start
        // exactly one load, with the new key; ports attack-r1-keyed.test.ts
        // KR4
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        vm.hidden = true
        try vm.change {
            vm.hidden = false
            vm.topic = "t2"
        }
        assertLoads(k, ["t1", "t2"])

        // A hide cancels the t2 load, so it is outdated: outside one scope
        // the show and the key change would start two loads.
        vm.hidden = true
        try vm.change {
            vm.hidden = false
            vm.topic = "t3"
        }
        assertLoads(k, ["t1", "t2", "t3"])
    }

    func testKR5() throws {
        // R14.4 rules 3 and 4, R7: a hide and a key change in one change
        // scope start no load, and the show loads the new key; ports
        // attack-r1-keyed.test.ts KR5
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        // The key changes first: outside one scope it would start a load.
        try vm.change {
            vm.topic = "t2"
            vm.hidden = true
        }
        assertLoads(k, ["t1"])
        vm.hidden = false
        assertLoads(k, ["t1", "t2"])
    }

    func testKR6() throws {
        // R14.4 rule 3, R7, R12.11: a hide and a show inside one change scope
        // are no change: no cancel and no reload; ports
        // attack-r1-keyed.test.ts KR6
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        let load = try XCTUnwrap(k.loads.live)
        try vm.change {
            vm.hidden = true
            vm.hidden = false
        }
        assertLoads(k, ["t1"])
        XCTAssertEqual(k.query.state.status, .loading)
        XCTAssertFalse(load.isCancelled)
        finishCurrent(k, "data(t1)")
        XCTAssertEqual(k.query.state.value?.text, "data(t1)")
    }

    func testKR8() throws {
        // R14.4 rule 2, §4.5: an Equatable struct key compares with ==, so a
        // change of another read of the driver loads nothing; ports
        // attack-r1-keyed.test.ts KR8
        let loads = KeyedLoads<PageKey>()
        let vm = Paged(hub: hub, loads: loads)
        let k = track(vm, vm.query, loads)
        try vm.construct()
        assertLoads(k, [PageKey(page: 1)])
        finishCurrent(k, "page 1")
        vm.viewers = 2
        assertLoads(k, [PageKey(page: 1)])
        vm.page = 2
        assertLoads(k, [PageKey(page: 1), PageKey(page: 2)])
    }

    func testKR9() throws {
        // R14.4 rules 1 and 4: a key that changes and changes back while
        // hidden loads nothing at the show; ports attack-r1-keyed.test.ts KR9
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        vm.hidden = true
        vm.topic = "t2"
        vm.topic = "t1"
        vm.hidden = false
        assertLoads(k, ["t1"])
        XCTAssertEqual(k.query.state.value?.text, "data(t1)")
    }

    func testKR9b() throws {
        // R14.4 rules 1, 3 and 4: a load that a hide cancelled loads again at
        // the show, also after a key round trip; ports
        // attack-r1-keyed.test.ts KR9b
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        vm.hidden = true
        vm.topic = "t2"
        vm.topic = "t1"
        vm.hidden = false
        assertLoads(k, ["t1", "t1"])
        finishCurrent(k, "data(t1)")
        XCTAssertEqual(k.query.state.value?.text, "data(t1)")
    }

    func testKD2() throws {
        // R14.3, R14.4 rule 1: a manual load while disabled clears outdated,
        // so the enable does not load the same key again; ports
        // attack-r2-keyed.test.ts KD2
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        vm.hidden = true
        XCTAssertEqual(k.query.state.status, .idle)
        loadManually(k)
        assertLoads(k, ["t1", "t1"])
        finishCurrent(k, "data(t1)")
        XCTAssertEqual(k.query.state.status, .ready)
        vm.hidden = false
        assertLoads(k, ["t1", "t1"])
    }

    func testKD3() throws {
        // R14.3, R12.9, R15.2: a key that an observer of the Loading message
        // writes when the driver starts the load is loaded once, with the
        // written key; ports attack-r2-keyed.test.ts KD3
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        let observer = normalizeOnLoading(vm, k, ["t1": "t2"])
        try vm.construct()
        assertLoads(k, ["t2"])
        observer.cancel()
    }

    func testKD3c() throws {
        // R14.3, R15.2: the same observer of a manual load made at top level
        // loads once; for a manual reload the drain holds until the driver
        // took the written key, so no second load starts; ports
        // attack-r2-keyed.test.ts KD3c
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: false))
        let observer = normalizeOnLoading(vm, k, ["t1": "t2", "t2": "t3"])
        try vm.construct()
        loadManually(k)
        assertLoads(k, ["t2"])
        finishCurrent(k, "data(t2)")
        startManually(k) { await $0.reload() }
        assertLoads(k, ["t2", "t3"])
        observer.cancel()
    }

    func testKD5() throws {
        // R14.4 rule 2: a key change while a manual load of the old key is in
        // flight loads the new key, and the old load's late completion is
        // ignored; ports attack-r2-keyed.test.ts KD5
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: false))
        try vm.construct()
        loadManually(k)
        assertLoads(k, ["t1"])
        vm.topic = "t2"
        assertLoads(k, ["t1", "t2"])
        finishLate(k.loads.waiting("t1"), "data(t1)")
        XCTAssertEqual(k.query.state.status, .loading, "the superseded load is ignored")
        finishCurrent(k, "data(t2)")
        XCTAssertEqual(k.query.state.status, .ready)
    }

    func testKD6() throws {
        // R14.4 rule 4: a Ready resource that is hidden and shown with the
        // same key is not loaded again; ports attack-r2-keyed.test.ts KD6
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1"])
    }

    func testAFailedFrameChangesNothing() throws {
        // R14.4 rules 1 to 3, R16.7: a write inside key() fails the driver's
        // frame, so the driver keeps its key and its enable and starts no
        // load; the next evaluation that succeeds applies the rules
        let loads = KeyedLoads<String>()
        let vm = Writer(hub: hub, loads: loads)
        let k = track(vm, vm.query, loads)
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        vm.topic = "bad"
        assertLoads(k, ["t1"])
        XCTAssertEqual(vm.marker, 0, "the refused write changed nothing")
        vm.topic = "t2"
        assertLoads(k, ["t1", "t2"])
    }

    func testTheLoaderReportsTheKeyOfItsLoad() throws {
        // R14.1, R14.3, R14.4 rule 4: the loader reads the key when its load
        // starts and reports it, so a key that a drain entry wrote after the
        // Loading entry is the started key, and the enable loads nothing
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: false))
        try vm.construct()
        vm.hidden = true
        vm.effect { [unowned vm] in
            if vm.query.state.status == .loading && vm.topic == "t1" { vm.topic = "t2" }
        }
        loadManually(k)
        assertLoads(k, ["t2"])
        finishCurrent(k, "data(t2)")
        vm.hidden = false
        assertLoads(k, ["t2"])
    }

    // ── Policy options (R14.6) ──────────────────────────────────────────

    func testPolicyRetryOnEnableFalse() throws {
        // R14.6, R14.4 rules 1 and 2: with retryOnEnable false an Error stays
        // at the enable, and a key change loads
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true, retryOnEnable: false))
        try vm.construct()
        assertLoads(k, ["t1"])
        failCurrent(k)
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1"])
        XCTAssertEqual(k.query.state.status, .error)
        vm.topic = "t2"
        assertLoads(k, ["t1", "t2"])
    }

    func testPolicyResumeCancelledFirstLoadFalse() throws {
        // R14.6, R14.4 rules 1 to 3: with resumeCancelledFirstLoad false a
        // first load that a disable cancels stays on demand, until a load
        // enters Loading again
        let (vm, k) = makeOwner(
            KeyedDriverOptions(autoLoad: false, resumeCancelledFirstLoad: false))
        try vm.construct()
        loadManually(k)
        assertLoads(k, ["t1"])
        let first = try XCTUnwrap(k.loads.live)
        vm.hidden = true
        XCTAssertEqual(k.query.state.status, .idle)
        wait(for: [first.cancellation], timeout: 10)
        vm.hidden = false
        assertLoads(k, ["t1"])
        vm.topic = "t2"
        assertLoads(k, ["t1"])
        loadManually(k)
        assertLoads(k, ["t1", "t2"])
        vm.topic = "t3"
        assertLoads(k, ["t1", "t2", "t3"])
        // A later load is no first load: a disable marks it outdated.
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1", "t2", "t3", "t3"])
    }

    func testPolicyDefaultResumesFirstLoad() throws {
        // R14.6, R14.4 rules 1 and 3: by default the enable starts a first
        // load that a disable cancelled again
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: false))
        try vm.construct()
        loadManually(k)
        assertLoads(k, ["t1"])
        vm.hidden = true
        XCTAssertEqual(k.query.state.status, .idle)
        vm.hidden = false
        assertLoads(k, ["t1", "t1"])
    }

    // ── Error route, handles and registrations (R14.7, R12.2, R12.10) ───

    func testErrorRouteSilent() throws {
        // R14.7, R14.4 rule 5: a loader failure is the Error state and a
        // cancellation is no error, so neither reaches the errors channel of
        // the load command (a start from Idle) or of the reload command
        let errors = LockedTexts()
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        let subscriptions = [
            k.query.loadCommand.errors.sink { errors.append("load: \($0)") },
            k.query.reloadCommand.errors.sink { errors.append("reload: \($0)") },
        ]
        try vm.construct()
        assertLoads(k, ["t1"])
        failCurrent(k)
        XCTAssertEqual(k.query.state.status, .error)
        vm.topic = "t2"
        assertLoads(k, ["t1", "t2"])
        failCurrent(k)
        XCTAssertEqual(k.query.state.status, .error)
        vm.topic = "t3"
        assertLoads(k, ["t1", "t2", "t3"])
        vm.hidden = true
        XCTAssertEqual(k.query.state.status, .error, "the cancel restored the Error")
        wait(for: [k.loads.close()], timeout: 10)
        XCTAssertEqual(errors.all, [])
        subscriptions.forEach { $0.cancel() }
    }

    func testFollowKeyReadyReloads() throws {
        // R14.2, R14.3, R14.4 rule 1: a driver installed on a Ready resource
        // reloads at the owner's construct, because its started key is unset;
        // then each Loading entry gives it the key and clears outdated
        let loads = KeyedLoads<String>()
        let vm = Follower(hub: hub, loads: loads, seeded: true, autoLoad: false)
        let k = track(vm, vm.resource, loads)
        XCTAssertEqual(vm.resource.state.value?.text, "seed")
        try vm.construct()
        assertLoads(k, ["reload"])
        finishCurrent(k, "data")
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["reload"])
        vm.topic = "t2"
        assertLoads(k, ["reload", "reload"])

        // A disable cancels that load; a manual load while disabled clears
        // outdated, so the enable loads nothing (KD2).
        vm.hidden = true
        XCTAssertEqual(vm.resource.state.status, .idle)
        loadManually(k)
        assertLoads(k, ["reload", "reload", "reload"])
        finishCurrent(k, "fresh")
        vm.hidden = false
        assertLoads(k, ["reload", "reload", "reload"])
    }

    func testFollowKeyStartsAtOnceOnAConstructedOwner() throws {
        // R12.2, R14.3, R14.4 rules 1 and 3: a driver registered on a
        // Constructed owner starts at once, and the Loading entry of the load
        // it starts gives it the started key
        let loads = KeyedLoads<String>()
        let owner = ComponentVM(name: "owner", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let resource = AsyncResourceVM(
            name: "page", loader: { try await loads.load("page") }, hub: hub,
            dispatcher: ImmediateDispatcher.shared)
        try owner.member(resource)
        let k = track(owner, resource, loads)
        try owner.construct()
        let hidden = owner.signal(false)
        owner.followKey(resource, key: { "page" }, enabled: { !hidden.value }, autoLoad: true)
        assertLoads(k, ["page"])
        finishCurrent(k, "data")
        hidden.value = true
        hidden.value = false
        assertLoads(k, ["page"])
    }

    func testADriverOfOnConstructIsConstructScoped() throws {
        // R12.10, R13.2 steps 3 and 6, R14.4 rule 3: a driver registered in
        // _onConstruct belongs to that construct: the destruct stops it, which
        // cancels its load, Destructed removes it, and the next construct
        // installs one driver again
        let loads = KeyedLoads<String>()
        let vm = Scoped(hub: hub, loads: loads)
        let k = track(vm, vm.resource, loads)
        try vm.construct()
        assertLoads(k, ["page"])
        XCTAssertEqual(vm.resource._loadingHandlerCount, 1)
        try vm.destruct()
        XCTAssertEqual(vm.resource.state.status, .idle)
        XCTAssertEqual(vm.resource._loadingHandlerCount, 0)
        XCTAssertTrue(vm._reactions.isEmpty)
        try vm.construct()
        assertLoads(k, ["page", "page"])
        XCTAssertEqual(vm.resource._loadingHandlerCount, 1)
        XCTAssertEqual(vm._reactions.count, 1)
    }

    func testAReleasedOwnerLeavesNoHandler() {
        // R12.10, R17.1: an owner released without a disposal takes its
        // driver with it, and the resource keeps no Loading handler
        let resource = AsyncResourceVM(
            name: "page", loader: { Payload("data") }, hub: hub,
            dispatcher: ImmediateDispatcher.shared)
        weak var released: ComponentVM?
        do {
            let owner = ComponentVM(name: "owner", hub: hub, dispatcher: ImmediateDispatcher.shared)
            released = owner
            owner.followKey(resource, key: { [unowned owner] in owner.name })
            XCTAssertEqual(resource._loadingHandlerCount, 1)
        }
        XCTAssertNil(released)
        XCTAssertEqual(resource._loadingHandlerCount, 0)
    }

    func testHandleRemoveIdempotent() throws {
        // R12.10, R17.1, R14.4 rule 3: removing a driver stops it, so a load
        // in flight is cancelled, and releases key, enabled and its Loading
        // handler; removing it again does nothing
        let loads = KeyedLoads<String>()
        weak var probe: Probe?
        let vm: Follower = {
            let kept = Probe()
            probe = kept
            return Follower(hub: hub, loads: loads, seeded: false, autoLoad: true, probe: kept)
        }()
        let k = track(vm, vm.resource, loads)
        try vm.construct()
        assertLoads(k, ["reload"])
        XCTAssertEqual(vm.resource._loadingHandlerCount, 1)
        vm.handle.remove()
        XCTAssertEqual(vm.resource.state.status, .idle, "the stop cancelled the load")
        XCTAssertNil(probe, "the driver keeps neither key nor enabled")
        XCTAssertEqual(vm.resource._loadingHandlerCount, 0)
        XCTAssertTrue(vm._reactions.isEmpty)
        vm.handle.remove()
        vm.handle.cancel()
        vm.topic = "t2"
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["reload"])
    }

    func testAfterDisposalInert() throws {
        // R12.2, R11.4, R13.3 steps 1 and 2: once the disposal started,
        // keyedResource disposes its resource at once and installs no driver,
        // and followKey returns an inert handle
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        var during: AsyncResourceVM<Payload>?
        vm.whileConstructed { [unowned vm] () -> (() -> Void)? in
            {
                during = vm.keyedResource(
                    key: { "during" }, load: { try await k.loads.load($0) }, autoLoad: true)
            }
        }
        try vm.construct()
        assertLoads(k, ["t1"])
        vm.dispose()
        let late = try XCTUnwrap(during)
        XCTAssertEqual(late.status, .disposed)
        XCTAssertEqual(late._loadingHandlerCount, 0)

        let after = vm.keyedResource(
            key: { "after" }, load: { try await k.loads.load($0) }, autoLoad: true)
        XCTAssertEqual(after.status, .disposed)
        XCTAssertEqual(after._loadingHandlerCount, 0)
        let handle = vm.followKey(after, key: { "after" }, autoLoad: true)
        XCTAssertTrue(vm._reactions.isEmpty)
        XCTAssertEqual(after._loadingHandlerCount, 0)
        handle.remove()
        assertLoads(k, ["t1"])
    }

    func testWithTheSwitchOffNoDriverIsInstalled() throws {
        // R12.2, R14.1, R14.5, proposal §7.1: with native tracking off,
        // keyedResource builds and registers its resource but installs no
        // driver, and followKey installs nothing
        Reactive.nativeTracking = false
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        XCTAssertTrue(vm._lifecycleMembers().contains { $0 === k.query })
        vm.followKey(k.query, key: { "k" }, autoLoad: true)
        XCTAssertTrue(vm._reactions.isEmpty)
        XCTAssertEqual(k.query._loadingHandlerCount, 0)
        try vm.construct()
        assertLoads(k, [])
        loadManually(k)
        assertLoads(k, ["t1"])
        vm.topic = "t2"
        assertLoads(k, ["t1"])
    }

    func testKR7() throws {
        // R12.2, R13.3 steps 1 and 2: after the disposal, key writes start
        // nothing, and the graph release removed the driver's handler; ports
        // attack-r1-keyed.test.ts KR7
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        vm.dispose()
        XCTAssertEqual(k.query.status, .disposed)
        vm.topic = "t2"
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1"])
        XCTAssertEqual(k.query._loadingHandlerCount, 0)
        XCTAssertTrue(overflows.all.isEmpty)
    }

    func testEvaluationFrameRefused() throws {
        // R12.10, R16.7, R5.7: inside an evaluation frame both helpers throw
        // the write error and build or install nothing; outside every frame
        // the same calls succeed
        let vm = Refuser(hub: hub)
        owners.append(vm)
        Reactive.activate(vm)
        XCTAssertThrowsError(try vm.readAttempt()) { error in
            guard case .write = error as? ReactiveError else {
                return XCTFail("expected .write, got \(error)")
            }
        }
        XCTAssertEqual(vm.caught.count, 4, "the baseline and the read each refused both")
        for error in vm.caught {
            guard case .write = error as? ReactiveError else {
                return XCTFail("expected .write, got \(error)")
            }
        }
        XCTAssertTrue(vm._lifecycleMembers().isEmpty)
        XCTAssertTrue(vm._reactions.isEmpty)
        XCTAssertEqual(vm.resource._loadingHandlerCount, 0)

        XCTAssertNoThrow(try vm.follow())
        XCTAssertEqual(vm.resource._loadingHandlerCount, 1)
        let keyed = try vm.keyed()
        XCTAssertEqual(keyed._loadingHandlerCount, 1)
        XCTAssertEqual(vm._lifecycleMembers().count, 1)
        XCTAssertEqual(vm._reactions.count, 2)
    }

    func testConsumerResetStartsNoLoad() throws {
        // R14.3, R14.4 rules 1 to 3, R14.6: a consumer reset() is treated as a
        // consumer cancel(): it changes no driver state and starts no load,
        // and it is no cancelled first load (an inference, #2155 step 7)
        let (vm, k) = makeOwner(KeyedDriverOptions(autoLoad: true))
        try vm.construct()
        assertLoads(k, ["t1"])
        finishCurrent(k, "data(t1)")
        k.query.reset()
        XCTAssertEqual(k.query.state.status, .idle)
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1"])
        vm.topic = "t2"
        assertLoads(k, ["t1", "t2"])
        let load = try XCTUnwrap(k.loads.live)
        k.query.reset()
        XCTAssertEqual(k.query.state.status, .idle)
        XCTAssertTrue(load.isCancelled)
        vm.hidden = true
        vm.hidden = false
        assertLoads(k, ["t1", "t2"])
        vm.topic = "t3"
        assertLoads(k, ["t1", "t2", "t3"])

        let (other, first) = makeOwner(
            KeyedDriverOptions(autoLoad: true, resumeCancelledFirstLoad: false))
        try other.construct()
        assertLoads(first, ["t1"])
        first.query.reset()
        assertLoads(first, ["t1"])
        other.topic = "t2"
        assertLoads(first, ["t1", "t2"])
    }

    // ── Support ─────────────────────────────────────────────────────────

    private func makeOwner(
        _ options: KeyedDriverOptions, cleanup: ((Payload) -> Void)? = nil
    ) -> (KeyedOwner, Keyed<String>) {
        let loads = KeyedLoads<String>()
        let vm = KeyedOwner(hub: hub, loads: loads, options: options, cleanup: cleanup)
        return (vm, track(vm, vm.query, loads))
    }

    /// Disposes `owner` and closes `loads` at the end of the test, and logs
    /// the Loading entries of `query`.
    private func track<Key>(
        _ owner: ComponentVMBase, _ query: AsyncResourceVM<Payload>, _ loads: KeyedLoads<Key>
    ) -> Keyed<Key> {
        owners.append(owner)
        closers.append { loads.close() }
        return Keyed(query: query, loads: loads, states: StateLog(query, hub: hub))
    }

    /// Asserts that `keys.count` loads entered Loading so far, then waits
    /// until their loaders started and compares the keys in load order.
    private func assertLoads<Key>(
        _ k: Keyed<Key>, _ keys: [Key], file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertEqual(
            k.states.loadingEntries, keys.count, "Loading entries", file: file, line: line)
        wait(for: [k.loads.count(reaches: keys.count)], timeout: 10)
        XCTAssertEqual(k.loads.keys, keys, file: file, line: line)
    }

    /// Completes the load in flight with `text` and waits until its outcome
    /// was published.
    private func finishCurrent<Key>(
        _ k: Keyed<Key>, _ text: String, file: StaticString = #filePath, line: UInt = #line
    ) {
        complete(k, .success(Payload(text)), file: file, line: line)
    }

    /// Fails the load in flight and waits until the Error was published.
    private func failCurrent<Key>(
        _ k: Keyed<Key>, file: StaticString = #filePath, line: UInt = #line
    ) {
        complete(k, .failure(Offline()), file: file, line: line)
    }

    private func complete<Key>(
        _ k: Keyed<Key>, _ outcome: Result<Payload, any Error>, file: StaticString, line: UInt
    ) {
        guard let gate = k.loads.live, let done = k.query._operationInFlight() else {
            return XCTFail("no load in flight", file: file, line: line)
        }
        gate.open(outcome)
        let finished = XCTestExpectation(description: "the load in flight finished")
        Task {
            await done()
            finished.fulfill()
        }
        wait(for: [finished], timeout: 10)
    }

    /// Completes a superseded load with `text` and waits until its completion
    /// released the value.
    private func finishLate<Key>(
        _ gate: LoadGate<Key>?, _ text: String, file: StaticString = #filePath,
        line: UInt = #line
    ) {
        guard let gate else { return XCTFail("no superseded load", file: file, line: line) }
        let released = XCTestExpectation(description: "the superseded value was released")
        gate.open(.success(Payload(text, released: released)))
        wait(for: [released], timeout: 10)
    }

    /// Starts `query.load()` in a task, as a consumer does, and waits until
    /// its loader started.
    private func loadManually<Key>(_ k: Keyed<Key>) {
        startManually(k) { await $0.load() }
    }

    private func startManually<Key>(
        _ k: Keyed<Key>, _ intent: @escaping (AsyncResourceVM<Payload>) async -> Void
    ) {
        let started = k.loads.count(reaches: k.loads.keys.count + 1)
        let query = k.query
        Task { await intent(query) }
        wait(for: [started], timeout: 10)
    }

    /// When `query` enters Loading, an observer of the message replaces the
    /// topic by `map[topic]`: a normalization that another part of the app
    /// makes (KD3).
    private func normalizeOnLoading(
        _ vm: KeyedOwner, _ k: Keyed<String>, _ map: [String: String]
    ) -> AnyCancellable {
        hub.messages.sink { [unowned vm, query = k.query] message in
            guard let change = message as? PropertyChangedMessage,
                change.senderObject === query, change.propertyName == "state",
                query.state.status == .loading, let next = map[vm.topic]
            else { return }
            vm.topic = next
        }
    }
}
