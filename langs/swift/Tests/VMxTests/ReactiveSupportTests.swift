//
// Test support for the reactive graph core (phase 1, #2120): a view-model
// that owns graph nodes, a light owner whose disposal and switch a test
// controls, the diamond of R6.9, delivery recorders, and a base class that
// captures the development reports (#2160) and resets the override. Phase 3a
// (#2130) adds a recorder of every hub message and a base class that turns
// native tracking on. The tests at the end cover the development switch
// (R19.11, R19.13) and error equality (R16.2).
//
import Combine
import XCTest

@testable import VMx

/// A view-model that owns graph nodes directly: the graph's test owner.
/// `ComponentVMBase` is the owner (R3), and the owner's switch is the
/// `developmentDiagnostics` of its hub (R19.11).
///
/// Nodes hold their owner weakly, as a view-model owns its nodes, and an
/// optimized build may release a local owner after its last use. So each
/// test view-model stays alive until the test ends, in `liveOwners`.
final class ReactiveTestVM: ComponentVMBase {
    /// The test view-models of the running test; `ReactiveTestCase` clears it.
    static var liveOwners: [ReactiveTestVM] = []

    /// The computeds in creation order; `activate()` baselines them.
    private var computeds: [ReactiveDerivedNode] = []
    /// The invalidation node of each computed and memo, by node index.
    private var invalidations: [UInt64: ReactiveVersion] = [:]

    /// A view-model on a new `MessageHub(developmentDiagnostics:)`.
    convenience init(_ name: String, developmentDiagnostics: Bool = true) {
        self.init(name, hub: MessageHub(developmentDiagnostics: developmentDiagnostics))
    }

    /// A view-model on `hub`, whose switch decides (R19.11).
    init(_ name: String, hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
        Self.liveOwners.append(self)
    }

    /// A published state node (R3.1).
    func state<Value: Equatable>(_ name: String, _ initial: Value) -> ReactiveSource<Value> {
        ReactiveSource(owner: self, name: name, initial: initial)
    }

    /// A published state node with a custom equality (R3.1, R6.10).
    func state<Value>(
        _ name: String, _ initial: Value, equals: @escaping (Value, Value) -> Bool
    ) -> ReactiveSource<Value> {
        ReactiveSource(
            owner: self, name: name, initial: initial, equality: ReactiveEquality(equals))
    }

    /// A computed (R3.2): it reads its invalidation node first, and `activate()`
    /// publishes it.
    func computed<Value: Equatable>(
        _ name: String, _ compute: @escaping () -> Value
    ) -> ReactiveDerived<Value> {
        computed(name, equality: .equatable, compute)
    }

    /// A computed with a custom equality (R3.2, R6.10).
    func computed<Value>(
        _ name: String, equals: @escaping (Value, Value) -> Bool, _ compute: @escaping () -> Value
    ) -> ReactiveDerived<Value> {
        computed(name, equality: ReactiveEquality(equals), compute)
    }

    private func computed<Value>(
        _ name: String, equality: ReactiveEquality<Value>, _ compute: @escaping () -> Value
    ) -> ReactiveDerived<Value> {
        let invalidation = ReactiveVersion(owner: self, name: "\(name):invalidate")
        let node = ReactiveDerived(owner: self, name: name, equality: equality) { _ in
            invalidation.read()
            return compute()
        }
        invalidations[node.index] = invalidation
        computeds.append(node)
        return node
    }

    /// A private memo node (R3.11): it reads its invalidation node first and
    /// is never announced. (`memo(_:)` is the view-model's helper.)
    func memoNode<Value: Equatable>(
        _ compute: @escaping (Value?) -> Value
    ) -> ReactiveDerived<Value> {
        let invalidation = ReactiveVersion(owner: self, name: "memo:invalidate")
        let node = ReactiveDerived(.memo, owner: self, name: "memo") { previous in
            invalidation.read()
            return compute(previous)
        }
        invalidations[node.index] = invalidation
        return node
    }

    /// Bumps the invalidation nodes of `nodes` as one write (R6.1).
    func invalidate(_ nodes: ReactiveDerivedNode...) throws {
        try Reactive.bump(nodes.compactMap { invalidations[$0.index] })
    }

    /// Activates the computeds at graph level, in creation order: each becomes
    /// published and is baselined (R4.1 step 3, R6.4 i).
    func activate() {
        for node in computeds { node.activate() }
    }

    /// A graph-level effect: a reaction frame whose run is `body` (R9.2).
    /// (`effect(_:)` is the view-model's reaction helper.)
    func effectFrame(_ body: @escaping () -> Void) -> ReactiveReactionFrame {
        ReactiveReactionFrame(owner: self, kind: "effect", run: body)
    }

    /// A graph-level command frame that raises with `onRaise` (R6.6 b).
    func command(onRaise: @escaping () -> Void = {}) -> ReactiveCommandFrame {
        ReactiveCommandFrame(owner: self, onRaise: onRaise)
    }

    /// The hub messages of this VM's hub as `sender.name`, in delivery order.
    func names() -> ReactiveLog<String> {
        let log = ReactiveLog<String>()
        log.keep(
            hub.messages.sink { message in
                guard let message = message as? PropertyChangedMessage else { return }
                log.append("\(message.senderName).\(message.propertyName)")
            })
        return log
    }

    /// The hub messages and the local names of this VM, in delivery order:
    /// `hub:<sender>.<name>` and `local:<vm>.<name>` (R8.3).
    func deliveries() -> ReactiveLog<String> {
        let log = ReactiveLog<String>()
        let vmName = name
        log.keep(
            hub.messages.sink { message in
                guard let message = message as? PropertyChangedMessage else { return }
                log.append("hub:\(message.senderName).\(message.propertyName)")
            })
        log.keep(propertyChanged.sink { log.append("local:\(vmName).\($0)") })
        return log
    }

    /// Calls `observer` with each local name of this VM (R8.3).
    func onLocal(_ observer: @escaping (String) -> Void) -> AnyCancellable {
        propertyChanged.sink(receiveValue: observer)
    }
}

/// Registered state `a` and `b`, and a computed `label` that counts its
/// evaluations and also reads the plain `suffix`, which only `invalidate`
/// covers (R6.1).
final class ReactivePair: ComponentVM {
    @Observed var a = 1
    @Observed var b = "x"
    @Computed(\ReactivePair.labelValue) var label: String
    var labelCalls = 0
    var suffix = ""

    init(_ name: String, hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var labelValue: String {
        labelCalls += 1
        return "\(b)\(a)\(suffix)"
    }
}

/// A registered computed over another view-model's computed, which counts its
/// evaluations.
final class ReactiveShouter: ComponentVM {
    let inner: ReactivePair
    @Computed(\ReactiveShouter.shoutValue) var shout: String
    var shoutCalls = 0

    init(_ name: String, hub: MessageHubProtocol, inner: ReactivePair) {
        self.inner = inner
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var shoutValue: String {
        shoutCalls += 1
        return inner.label.uppercased()
    }
}

extension ReactiveDerivedNode {
    /// Activates the computed at graph level: it becomes published and eager,
    /// and its baseline is evaluated (R4.1 step 3, R6.4 i). A view-model's
    /// activation does this for its registered computeds.
    func activate() {
        isActivated = true
        baseline()
    }
}

/// A light owner whose disposal, label and switch a test controls (R6.2,
/// R9.5, R19.11).
final class ReactiveTestGate: ReactiveOwner {
    var hasPublishedDisposed = false
    let reactiveLabel: String
    var developmentDiagnostics: Bool
    var overflowHandler: ((MessageHubOverflowError) -> Void)?
    private let onAnnounce: (String) -> Void

    init(
        _ label: String, developmentDiagnostics: Bool = true,
        onAnnounce: @escaping (String) -> Void = { _ in }
    ) {
        self.reactiveLabel = label
        self.developmentDiagnostics = developmentDiagnostics
        self.onAnnounce = onAnnounce
    }

    func announce(_ name: String) {
        onAnnounce(name)
    }
}

/// A → B, A → C, B + C → D (R6.9), activated. The evaluations of B, C and D
/// are recorded, with the B/C pair that D read.
struct ReactiveDiamond {
    let vm: ReactiveTestVM
    let a: ReactiveSource<Int>
    let d: ReactiveDerived<String>
    let evaluations: ReactiveLog<String>

    init(_ name: String, hub: MessageHubProtocol = MessageHub()) {
        let vm = ReactiveTestVM(name, hub: hub)
        let evaluations = ReactiveLog<String>()
        let a = vm.state("a", 1)
        let b = vm.computed("b") { () -> Int in
            evaluations.append("b")
            return a.read() + 1
        }
        let c = vm.computed("c") { () -> Int in
            evaluations.append("c")
            return a.read() * 10
        }
        d = vm.computed("d") { () -> String in
            let (b, c) = (b.read(), c.read())
            evaluations.append("d \(b)/\(c)")
            return "\(b):\(c)"
        }
        vm.activate()
        self.vm = vm
        self.a = a
        self.evaluations = evaluations
    }
}

/// A recorder of delivered values that keeps its subscriptions.
final class ReactiveLog<Element> {
    private(set) var items: [Element] = []
    private var subscriptions: [AnyCancellable] = []

    func append(_ item: Element) {
        items.append(item)
    }

    func keep(_ subscription: AnyCancellable) {
        subscriptions.append(subscription)
    }

    /// The recorded items, which are then cleared.
    func take() -> [Element] {
        defer { items = [] }
        return items
    }
}

/// The overflow reports of a test that reach the report sink: those of a
/// view-model whose hub has no diagnostic handler (R9.6, §4.5).
final class ReactiveOverflowReports: @unchecked Sendable {
    struct Report {
        static let prefix =
            "Reactive drain processed one entry more than 10000 times; cycle involving: "

        let text: String
        /// The entry names with their counts, most repeated first.
        var entries: [String] {
            text.dropFirst(Self.prefix.count).components(separatedBy: ", ")
        }
    }

    private let lock = NSLock()
    private var reports: [Report] = []

    /// Records `message` when it is an overflow.
    func record(_ message: String) {
        guard message.hasPrefix(Report.prefix) else { return }
        lock.withLock { reports.append(Report(text: message)) }
    }

    var all: [Report] {
        lock.withLock { reports }
    }
}

/// The property-change messages of `hub` as `sender.name`, in delivery order.
/// Only the hub is observed, so no view-model is activated by it (R4.2 b).
func reactiveHubLog(_ hub: MessageHubProtocol) -> ReactiveLog<String> {
    let log = ReactiveLog<String>()
    log.keep(
        hub.messages.sink { message in
            guard let message = message as? PropertyChangedMessage else { return }
            log.append("\(message.senderName).\(message.propertyName)")
        })
    return log
}

/// Every message of `hub` as `reactiveMessageText` prints it, in delivery
/// order. Only the hub is observed, so no view-model is activated by it (R4.2
/// b).
func reactiveMessageLog(_ hub: MessageHubProtocol) -> ReactiveLog<String> {
    let log = ReactiveLog<String>()
    log.keep(hub.messages.sink { log.append(reactiveMessageText($0)) })
    return log
}

/// `sender.name` for a property change, `sender:Status` for a status change,
/// `sender:tree` for a tree structure change and `sender:collection` for a
/// collection change.
func reactiveMessageText(_ message: any Message) -> String {
    switch message {
    case let change as PropertyChangedMessage:
        return "\(change.senderName).\(change.propertyName)"
    case let change as ConstructionStatusChangedMessage:
        return "\(change.senderName):\(change.status.name)"
    case is TreeStructureChangedMessage:
        return "\(message.senderName):tree"
    case is CollectionChangedMessage<ComponentVMBase>:
        return "\(message.senderName):collection"
    default:
        return "\(message.senderName):\(type(of: message))"
    }
}

/// The base of the phase 3a tests (#2130): native tracking is on during each
/// test and restored afterwards (proposal §7.1).
class ReactiveNativeTestCase: ReactiveTestCase {
    private var savedNativeTracking = false

    override func setUp() {
        super.setUp()
        savedNativeTracking = Reactive.nativeTracking
        Reactive.nativeTracking = true
    }

    override func tearDown() {
        super.tearDown()
        Reactive.nativeTracking = savedNativeTracking
    }
}

/// The two internal switches of phases 3 and 4 (proposal §7.1): `turnOn()`
/// saves and sets both, `restore()` puts them back.
struct ReactiveSwitches {
    private var saved: (native: Bool, predicates: Bool)?

    mutating func turnOn() {
        saved = (Reactive.nativeTracking, Reactive.trackedPredicates)
        Reactive.nativeTracking = true
        Reactive.trackedPredicates = true
    }

    mutating func restore() {
        guard let saved else { return }
        Reactive.nativeTracking = saved.native
        Reactive.trackedPredicates = saved.predicates
        self.saved = nil
    }
}

/// The base of the phase 4 tests (#2140): native tracking and tracked
/// predicates are on during each test and restored afterwards.
class ReactiveCommandTestCase: ReactiveTestCase {
    private var switches = ReactiveSwitches()

    override func setUp() {
        super.setUp()
        switches.turnOn()
    }

    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

/// The prototype's `Gate`: a view-model with one registered state.
final class GateVM: ComponentVM {
    @Observed var open = true

    init(_ name: String = "gate", hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    /// The node of `open`, for the white-box checks of R17.1.
    var openNode: ReactiveNode { _open.source(on: self) }
}

/// Counts the notifications of a `canExecuteChanged` stream and runs
/// `onRaise` after each one.
final class RaiseCounter {
    private(set) var count = 0
    private var subscription: AnyCancellable?

    init(_ stream: AnyPublisher<Void, Never>, onRaise: @escaping () -> Void = {}) {
        subscription = stream.sink { [unowned self] in
            count += 1
            onRaise()
        }
    }

    convenience init(_ command: Command, onRaise: @escaping () -> Void = {}) {
        self.init(command.canExecuteChanged, onRaise: onRaise)
    }
}

/// The base of the reactive tests: it captures the overflow reports, and
/// afterwards resets the development override and the report sink (R19.12,
/// R19.13), checks that the graph is idle and releases the test view-models.
///
/// The later task of the diagnostics does not run during a test. By default it
/// runs on the main queue, where it reads nodes while an `async` test changes
/// them on another thread. The reactive drain that prevents this comes with
/// #2164. `ReactiveDiagnosticsTests` runs the task on its own scheduler.
class ReactiveTestCase: XCTestCase {
    let overflows = ReactiveOverflowReports()
    private let laterTasks = VirtualTimeScheduler()
    /// The objects that `keep(_:)` holds until the test ends.
    private var kept: [AnyObject] = []

    /// Keeps `object` alive until the test ends. Nodes hold their view-model
    /// weakly, and an optimized build may release a local after its last use.
    @discardableResult
    func keep<Object: AnyObject>(_ object: Object) -> Object {
        kept.append(object)
        return object
    }

    override func setUp() {
        super.setUp()
        let overflows = overflows
        Reactive.reportSink = { overflows.record($0) }
        Reactive.setDiagnosticsScheduler(laterTasks)
    }

    override func tearDown() {
        // With the switch off, the later task only drops the checks that wait.
        Reactive.developmentDiagnostics = false
        laterTasks.advance(by: .zero)
        Reactive.resetDiagnosticsScheduler()
        Reactive.developmentDiagnostics = nil
        Reactive.reportSink = nil
        XCTAssertTrue(
            ReactiveGraph.shared.withLock { $0.isIdle }, "the graph is idle after the test")
        ReactiveTestVM.liveOwners.removeAll()
        kept.removeAll()
        super.tearDown()
    }
}

/// A view-model with one registered computed over one registered state.
private final class Doubled: ComponentVM {
    @Observed var amount = 1
    @Computed(\Doubled.twiceValue) var twice: Int

    private var twiceValue: Int { amount * 2 }
}

final class ReactiveSupportTests: ReactiveTestCase {
    func testTheLaterTaskOfTheDiagnosticsDoesNotRunOnTheMainQueue() {
        Reactive.developmentDiagnostics = true
        let vm = keep(
            Doubled(name: "vm", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared))
        Reactive.activate(vm)
        _ = vm.twice
        XCTAssertEqual(ReactiveDiagnostics.shared.waitingChecks, 1)

        let passed = expectation(description: "a task of the main queue passed")
        DispatchQueue.main.async { passed.fulfill() }
        wait(for: [passed], timeout: 10)

        XCTAssertEqual(ReactiveDiagnostics.shared.waitingChecks, 1)
    }

    func testTheOverrideDecidesTheSwitchForEveryOwnerAndNilReturnsTheDecisionToEachOwner() {
        // R19.11, R19.13
        let quiet = ReactiveTestGate("Switch(quiet)", developmentDiagnostics: false)
        let loud = ReactiveTestGate("Switch(loud)", developmentDiagnostics: true)
        #if DEBUG
            let ownerless = true
        #else
            let ownerless = false
        #endif

        Reactive.developmentDiagnostics = true
        XCTAssertTrue(Reactive.developmentDiagnostics(for: quiet))
        XCTAssertTrue(Reactive.developmentDiagnostics(for: nil))
        Reactive.developmentDiagnostics = false
        XCTAssertFalse(Reactive.developmentDiagnostics(for: loud))
        XCTAssertFalse(Reactive.developmentDiagnostics(for: nil))
        Reactive.developmentDiagnostics = nil
        XCTAssertFalse(Reactive.developmentDiagnostics(for: quiet))
        XCTAssertTrue(Reactive.developmentDiagnostics(for: loud))
        // A node with no owner takes the DEBUG default.
        XCTAssertEqual(Reactive.developmentDiagnostics(for: nil), ownerless)
    }

    func testTwoErrorsAreEqualWhenTheyAreTheSameCaseWithTheSameText() {
        // R16.2
        XCTAssertEqual(ReactiveError.cycle("same"), ReactiveError.cycle("same"))
        XCTAssertNotEqual(ReactiveError.cycle("same"), ReactiveError.cycle("other"))
        XCTAssertNotEqual(ReactiveError.write("same"), ReactiveError.cycle("same"))
        XCTAssertEqual(String(describing: ReactiveError.usage("text")), "text")
    }

    func testTheOverflowErrorCarriesTheR96MessageOfAReport() {
        // R9.6, §4.5
        let report = MessageHubOverflowError(
            limit: 10_000, messageTypes: ["A(a).x x10001", "A(a).y x2"])
        XCTAssertEqual(
            ReactiveError(overflow: report),
            .overflow(
                "Reactive drain processed one entry more than 10000 times; cycle involving: "
                    + "A(a).x x10001, A(a).y x2"))
    }
}
