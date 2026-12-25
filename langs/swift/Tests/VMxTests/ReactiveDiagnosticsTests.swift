//
// The development diagnostics (phase 8, #2160): the staleness check (R19.1),
// the hand-written notification (R19.3), `Reactive.explain` (R19.4), reactive
// errors in predicates (R19.6), writes to a view-model that is not activated
// (R19.7), equal keys (R19.8), the overflow route (R9.6, §4.5), the switch per
// hub (R19.11), the sink and the scheduler (R19.12), and the comparison of a
// run with the diagnostics on and off (R19.13, ADR-0234 §2.7). Ports the
// diagnostic cases of the prototype's `diagnostics.test.ts`, `fix-r1.test.ts`
// (R19.6, R19.8), `attack-r1-memo.test.ts` (M2, M3), `attack-r2-memo.test.ts`
// (MM1, MM2), `attack-r1-misc.test.ts` (X6b) and `attack-r2-keyed.test.ts`
// (KD4); each test names the rules it checks and the case it ports.
//
// Not ported: R19.2 (Swift has no runtime list of getters), R3.13 of
// `fix-r2.test.ts` (every wrapper binds before activation, so no state is
// late), and R12.3 of `fix-r2.test.ts` with MS1 of `attack-r2-misc.test.ts`
// (the compiler refuses an asynchronous effect).
//
import Combine
import XCTest

@testable import VMx

private let immediate = ImmediateDispatcher.shared

/// A `VirtualTimeScheduler` that counts what is scheduled on it.
private final class DiagnosticsScheduler: Scheduler {
    typealias SchedulerTimeType = VirtualTimeScheduler.SchedulerTimeType
    typealias SchedulerOptions = Never

    private let base = VirtualTimeScheduler()
    private(set) var scheduled = 0

    var now: SchedulerTimeType { base.now }
    var minimumTolerance: SchedulerTimeType.Stride { base.minimumTolerance }

    /// A task passes: the zero-delay actions run (R19.12).
    func pass() { base.advance(by: .zero) }

    func schedule(options: SchedulerOptions?, _ action: @escaping () -> Void) {
        scheduled += 1
        base.schedule(options: options, action)
    }

    func schedule(
        after date: SchedulerTimeType, tolerance: SchedulerTimeType.Stride,
        options: SchedulerOptions?, _ action: @escaping () -> Void
    ) {
        scheduled += 1
        base.schedule(after: date, tolerance: tolerance, options: options, action)
    }

    func schedule(
        after date: SchedulerTimeType, interval: SchedulerTimeType.Stride,
        tolerance: SchedulerTimeType.Stride, options: SchedulerOptions?,
        _ action: @escaping () -> Void
    ) -> Cancellable {
        scheduled += 1
        return base.schedule(
            after: date, interval: interval, tolerance: tolerance, options: options, action)
    }
}

/// The prototype's `Listing`: `totalText` reads a plain field that `add()`
/// changes, `widthText` reads registered state.
private class Listing: ComponentVM {
    @Observed var wide = false
    @Computed(\Listing.totalTextValue) var totalText: String
    @Computed(\Listing.widthTextValue) var widthText: String
    private var untrackedCount = 0
    private(set) var totalCalls = 0

    init(_ name: String = "listing", hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: immediate)
    }

    private var totalTextValue: String {
        totalCalls += 1
        return "\(untrackedCount) items"
    }
    private var widthTextValue: String { wide ? "Narrow" : "Widen" }

    func add() { untrackedCount += 1 }
    func shout() { _notifyPropertyChanged("widthText") }
    func readTotal() throws -> String { try Reactive.read(\Listing._totalText, on: self) }
}

/// The prototype's `Settings` (X6b), with a private value of each kind.
private class Settings: ComponentVM {
    @Observed var unit = "s"
    @Computed(\Settings.unitLabelValue) var unitLabel: String
    @Computed(\Settings.shortLabelValue) var shortLabel: String
    lazy var draft = signal(0)
    lazy var twice = memo { [unowned self] _ in draft.value * 2 }

    init(hub: MessageHubProtocol) {
        super.init(name: "settings", hub: hub, dispatcher: immediate)
        _ = (draft, twice)
    }

    func write(_ unit: String) throws { try Reactive.set(\Settings._unit, on: self, to: unit) }

    private var unitLabelValue: String { unit == "s" ? "seconds" : "milliseconds" }
    private var shortLabelValue: String { "\(unit)\(draft.value)" }
}

/// The prototype's `Writer`: the predicate of its command writes (R19.6), and
/// `blocked` follows the command.
private final class Writer: ComponentVM {
    @Observed var n = 1
    @Computed(\Writer.blockedValue) var blocked: Bool
    lazy var command = relayCommand({}, canExecute: { [unowned self] in attempt() })

    init(hub: MessageHubProtocol) {
        super.init(name: "writer", hub: hub, dispatcher: immediate)
        _ = command
    }

    private var blockedValue: Bool { !command.canExecute() }

    private func attempt() -> Bool {
        try? Reactive.set(\Writer._n, on: self, to: 5)
        return true
    }
}

/// A key that compares by identity: each new one differs (R19.8).
private final class ObjectKey: Equatable, Sendable {
    let page: Int
    let tags: [String]

    init(page: Int, tags: [String] = []) {
        self.page = page
        self.tags = tags
    }

    static func == (a: ObjectKey, b: ObjectKey) -> Bool { a === b }
}

/// Loads that wait until the test ends: no load completes on another thread
/// while a test writes (#2164). `pages` records the page of each load.
private final class ParkedLoads: @unchecked Sendable {
    private let lock = NSLock()
    private var loads: [(page: Int, continuation: CheckedContinuation<Int, any Error>)] = []
    private var waits: [(count: Int, expectation: XCTestExpectation)] = []

    func load(_ page: Int) async throws -> Int {
        try await withCheckedThrowingContinuation { continuation in
            let met = lock.withLock { () -> [XCTestExpectation] in
                loads.append((page, continuation))
                return waits.filter { $0.count == loads.count }.map(\.expectation)
            }
            met.forEach { $0.fulfill() }
        }
    }

    /// The pages of the loads, once `count` loaders started.
    func pages(after count: Int, _ test: XCTestCase) -> [Int] {
        let expectation = XCTestExpectation(description: "\(count) loads started")
        let reached = lock.withLock { () -> Bool in
            waits.append((count, expectation))
            return loads.count >= count
        }
        if reached { expectation.fulfill() }
        test.wait(for: [expectation], timeout: 10)
        return lock.withLock { loads.map(\.page) }
    }

    /// Ends the load that started last with an error.
    func failLast() { lock.withLock { loads.removeLast() }.continuation.resume(throwing: Failed()) }

    func close() {
        for load in lock.withLock({ loads }) { load.continuation.resume(throwing: Failed()) }
    }

    struct Failed: Error {}
}

/// The prototype's `Paged`: a keyed resource whose key is a new object at each
/// evaluation (R19.8).
private final class Paged: ComponentVM {
    @Observed var page = 1
    @Observed var viewers = 1
    @Observed var hidden = false
    private(set) var query: AsyncResourceVM<Int>!

    init(hub: MessageHubProtocol, loads: ParkedLoads, retryOnEnable: Bool = true) {
        super.init(name: "paged", hub: hub, dispatcher: immediate)
        query = keyedResource(
            key: { [unowned self] in
                _ = viewers
                return ObjectKey(page: page, tags: ["page", "\(page)"])
            },
            load: { try await loads.load($0.page) }, enabled: { [unowned self] in !hidden },
            autoLoad: true, retryOnEnable: retryOnEnable)
    }
}

/// An effect that writes what it reads once `go` is true (R9.6).
private final class Looper: ComponentVM {
    @Observed var go = false
    @Observed var count = 0

    init(hub: MessageHubProtocol) {
        super.init(name: "looper", hub: hub, dispatcher: immediate)
        effect { [unowned self] in if go { count += 1 } }
    }
}

/// A computed of any value, which `make` returns from the registered state
/// `n` and compares by `equals`.
private final class Box<Value>: ComponentVM {
    @Observed var n = 1
    @Computed private(set) var value: Value

    init(
        hub: MessageHubProtocol, equals: @escaping (Value, Value) -> Bool = { _, _ in false },
        _ make: @escaping (Box<Value>) -> Value
    ) {
        _value = Computed(make, equals: equals)
        super.init(name: "box", hub: hub, dispatcher: immediate)
    }
}

final class ReactiveDiagnosticsTests: ReactiveCommandTestCase {
    private let hub = MessageHub()
    private var scheduler = DiagnosticsScheduler()
    private let reports = ReactiveLog<String>()
    private var closers: [() -> Void] = []

    override func setUp() {
        super.setUp()
        Reactive.developmentDiagnostics = true
        let reports = reports
        Reactive.reportSink = { reports.append($0) }
        Reactive.resetReports()
        scheduler = DiagnosticsScheduler()
        Reactive.setDiagnosticsScheduler(scheduler)
    }

    override func tearDown() {
        super.tearDown()
        Reactive.resetReports()
        Reactive.resetDiagnosticsScheduler()
        closers.forEach { $0() }
        closers = []
    }

    // ── R19.1 Staleness ─────────────────────────────────────────────────

    func testR19_1_aComputedThatChangedWithoutATrackedDependencyIsReportedOnceOnALaterTask() {
        // R19.1, R19.12, R3.9; ports diagnostics.test.ts R19.1 and
        // attack-r1-memo.test.ts M3
        let vm = keep(Listing(hub: hub))
        Reactive.activate(vm)
        XCTAssertEqual(vm.totalText, "0 items")
        vm.add()
        let calls = vm.totalCalls
        XCTAssertEqual(vm.totalText, "0 items", "the memoized value is returned")
        vm.add()
        _ = vm.totalText
        _ = vm.widthText
        XCTAssertEqual(vm.totalCalls, calls, "the function did not run during a read")
        XCTAssertEqual(scheduler.scheduled, 1, "one later task for every check")
        XCTAssertEqual(reports.items, [], "no diagnostic runs inside a read")

        scheduler.pass()
        XCTAssertEqual(
            vm.totalCalls, calls + 2, "one check: the value, and again because it differs")
        XCTAssertEqual(
            reports.items, ["Listing.totalText changed without a tracked dependency"])

        // The report is made once per class and name, and its check with it.
        _ = vm.totalText
        let other = keep(Listing("other", hub: hub))
        Reactive.activate(other)
        other.add()
        _ = other.totalText
        scheduler.pass()
        XCTAssertEqual(reports.items.count, 1)
        XCTAssertEqual(vm.totalCalls, calls + 2, "a reported computed is not checked again")
        XCTAssertEqual(vm.totalText, "0 items", "the check changed no value")

        // The throwing read is a consumer read too.
        Reactive.resetReports()
        XCTAssertEqual(try vm.readTotal(), "0 items")
        scheduler.pass()
        XCTAssertEqual(reports.items.count, 2)
    }

    func testR19_1_aFreshInstanceWithEqualStoredPropertiesIsNotReported() {
        // R19.1; ports attack-r1-memo.test.ts M2 and attack-r2-memo.test.ts MM2
        class Range {
            let from: Int
            init(_ from: Int) { self.from = from }
        }
        final class NamedRange: Range {
            let name: String
            let index: [Int: String]
            init(_ from: Int, _ name: String) {
                self.name = name
                index = [from: name, from + 1: "end"]
                super.init(from)
            }
        }
        final class Leaf {
            let label: String
            weak var parent: Leaf?
            var children: [Leaf] = []
            init(_ label: String) { self.label = label }
        }
        let range = keep(Box<Range>(hub: hub, equals: ===) { NamedRange($0.n, "range") })
        let tree = keep(
            Box<Leaf>(hub: hub, equals: ===) {
                let root = Leaf("root \($0.n)")
                root.children = [Leaf("child")]
                root.children[0].parent = root
                return root
            })
        for vm in [range, tree] as [ComponentVMBase] { Reactive.activate(vm) }
        _ = range.value
        _ = tree.value
        scheduler.pass()
        XCTAssertEqual(reports.items, [])

        // The equality decides: by identity no change can be told, by a
        // stored property it can.
        var from = 1
        for equals in [{ $0 === $1 }, { $0.from == $1.from }] as [(Range, Range) -> Bool] {
            let moving = keep(Box<Range>(hub: hub, equals: equals) { _ in Range(from) })
            Reactive.activate(moving)
            from += 1
            _ = moving.value
            scheduler.pass()
        }
        XCTAssertEqual(
            reports.items, ["Box<Range>.value changed without a tracked dependency"])
    }

    func testR19_1_aFreshClosureIsNotReported() {
        // R19.1; ports attack-r2-memo.test.ts MM1
        struct Entry {
            let label: String
            let run: () -> Void
        }
        let entry = keep(
            Box<Entry>(hub: hub) { vm in Entry(label: "Share \(vm.n)", run: { vm.n += 1 }) })
        let action = keep(Box<() -> Int>(hub: hub) { vm in { vm.n } })
        for vm in [entry, action] as [ComponentVMBase] { Reactive.activate(vm) }
        _ = entry.value
        _ = action.value
        scheduler.pass()
        XCTAssertEqual(reports.items, [])

        // The value beside the closure still decides.
        var label = "Share"
        let renamed = keep(
            Box<Entry>(hub: hub, equals: { $0.label == $1.label }) { _ in
                Entry(label: label, run: {})
            })
        Reactive.activate(renamed)
        label = "Send"
        _ = renamed.value
        scheduler.pass()
        XCTAssertEqual(
            reports.items, ["Box<Entry>.value changed without a tracked dependency"])
    }

    func testR19_1_aValueThatNeverEqualsTheNextOneIsNotReported() throws {
        // R19.1: nothing changed here. The equality of each value finds it
        // different from the next one, so the check cannot tell a change.
        final class Holder {
            let pointer = UnsafeMutablePointer<Int>.allocate(capacity: 1)
            deinit { pointer.deallocate() }
        }
        final class Locked {
            let lock = NSLock()
            let n = 1
        }
        struct Row {
            let title: String
            let command: RelayCommand
        }
        func check<Value>(_ label: String, _ make: @escaping () -> Value) {
            let vm = keep(Box<Value>(hub: hub) { _ in make() })
            Reactive.activate(vm)
            _ = vm.value
            scheduler.pass()
            XCTAssertEqual(reports.take(), [], label)
        }
        check("a raw pointer") { Holder() }
        check("a lock") { Locked() }
        check("a structure with a command") {
            Row(title: "a", command: RelayCommand.builder().build())
        }
        check("identity keys in a dictionary") { ["a": ObjectKey(page: 1)] }
        check("a NaN in a dictionary") { ["mean": Double.nan] }
        check("a NaN") { Double.nan }
        check("a Foundation object") { NumberFormatter() }
        check("a list") { ObservableList<Int>() }

        // The status of the view-model that the consumer constructed is no
        // change of the function.
        let rows = keep(
            Box<[ComponentVM]>(hub: hub) { [hub] _ in
                [ComponentVM(name: "row", hub: hub, dispatcher: immediate)]
            })
        Reactive.activate(rows)
        try rows.value[0].construct()
        scheduler.pass()
        XCTAssertEqual(reports.take(), [])
    }

    func testR19_1_theCheckReadsNoStoredPropertyOfAValue() {
        // R19.1: reading an `unowned` reference to a released object traps,
        // and the memoized value or the new one may hold one
        final class Target {}
        final class Row {
            unowned let target: Target
            let page: Int
            init(_ target: Target, page: Int) {
                self.target = target
                self.page = page
            }
        }
        var target = Target()
        var page = 1
        let memoized = keep(
            Box<Row>(hub: hub, equals: { $0.page == $1.page }) { _ in Row(target, page: page) })
        let byIdentity = keep(Box<Row>(hub: hub, equals: ===) { _ in Row(target, page: page) })
        var rows = [1, 2].map { Row(target, page: $0) }
        let kept = keep(
            Box<[Row]>(hub: hub, equals: { zip($0, $1).allSatisfy { $0 === $1 } }) { _ in rows })
        for vm in [memoized, byIdentity, kept] as [ComponentVMBase] { Reactive.activate(vm) }
        target = Target()
        page = 2
        rows.reverse()
        _ = memoized.value
        _ = byIdentity.value
        _ = kept.value
        scheduler.pass()
        XCTAssertEqual(
            reports.items,
            [
                "Box<Row>.value changed without a tracked dependency",
                "Box<Array<Row>>.value changed without a tracked dependency",
            ])
    }

    func testR19_1_onlyAConsumerReadOfAnActivatedComputedIsChecked() {
        // R19.1: a read in a frame, or by an equality that a settle calls, is
        // no consumer read, and a computed that is not activated memoizes
        // nothing (R3.10)
        struct Copy: Equatable {
            let source: Listing
            let text: String
            static func == (a: Copy, b: Copy) -> Bool {
                a.text == b.text && a.source.totalText == b.source.totalText
            }
        }
        final class Reader: ComponentVM {
            var source: Listing!
            @Computed(\Reader.copyValue) var copy: Copy
            private var copyValue: Copy { Copy(source: source, text: source.widthText) }
        }
        let vm = keep(Listing(hub: hub))
        _ = vm.totalText
        XCTAssertEqual(scheduler.scheduled, 0, "not activated")
        let reader = keep(Reader(name: "reader", hub: hub, dispatcher: immediate))
        reader.source = vm
        Reactive.activate(vm)
        Reactive.activate(reader)
        let handle = reader.effect { [unowned reader] in _ = reader.source.totalText }
        XCTAssertNoThrow(try reader.construct())
        // The settle compares two copies of one text.
        XCTAssertNoThrow(try reader.invalidate("copy"))
        XCTAssertEqual(scheduler.scheduled, 0, "a baseline, an effect and an equality")
        XCTAssertEqual(ReactiveDiagnostics.shared.waitingChecks, 0)

        // A delivery runs outside every frame: an observer's read is one.
        let observer = vm.propertyChanged.sink { [unowned vm] _ in _ = vm.totalText }
        vm.wide = true
        XCTAssertEqual(scheduler.scheduled, 1)
        observer.cancel()
        handle.remove()
        scheduler.pass()
        XCTAssertEqual(reports.items, [])
    }

    func testR19_1_aWaitingCheckIsSkippedWhenItCannotDecide() {
        // R19.1: a node that is no longer memoized, a view-model whose
        // disposal started, a frame that a write failed, and a switch that is
        // off when the task runs
        final class Probe: ComponentVM {
            @Observed var n = 1
            @Computed(\Probe.valueValue) var value: String
            var plain = 0
            var writes = false
            var calls = 0
            private var valueValue: String {
                calls += 1
                if writes { try? Reactive.set(\Probe._n, on: self, to: 9) }
                return "\(n)\(plain)"
            }
            func read() throws -> String { try Reactive.read(\Probe._value, on: self) }
        }
        func make() -> Probe {
            let vm = keep(Probe(name: "probe", hub: hub, dispatcher: immediate))
            Reactive.activate(vm)
            _ = vm.value
            vm.plain = 1
            return vm
        }
        // With native tracking off the disposal releases no node.
        for native in [false, true] {
            Reactive.nativeTracking = native
            let disposed = make()
            disposed.dispose()
            scheduler.pass()
            XCTAssertEqual(disposed.calls, 1, "native tracking \(native)")
        }

        let failing = make()
        failing.writes = true
        scheduler.pass()
        XCTAssertEqual(failing.calls, 3, "the check ran and its frame failed")
        XCTAssertEqual(failing.n, 1)
        XCTAssertEqual(try failing.read(), "10", "still memoized")
        failing.dispose()

        let dirty = make()
        XCTAssertNoThrow(
            try dirty.change {
                dirty.n = 2
                scheduler.pass()
                XCTAssertEqual(dirty.calls, 1, "the node is dirty")
            })
        XCTAssertEqual(dirty.value, "21")
        scheduler.pass()

        let quiet = make()
        Reactive.developmentDiagnostics = false
        scheduler.pass()
        Reactive.developmentDiagnostics = true
        XCTAssertEqual(quiet.calls, 1, "the check reads the switch before it evaluates")
        XCTAssertEqual(reports.items, [])

        // The control: the same change is reported when nothing intervenes.
        _ = make()
        scheduler.pass()
        XCTAssertEqual(reports.items, ["Probe.value changed without a tracked dependency"])
    }

    func testR19_1_aComparisonThatReadsAComputedQueuesNoFurtherCheck() {
        // R19.1, R6.10: a default `==` runs outside every frame, and one that
        // reads a computed would otherwise queue a check in each check
        struct Card: Equatable {
            let listing: Listing
            static func == (a: Card, b: Card) -> Bool {
                a.listing.widthText == b.listing.widthText
            }
        }
        final class Deck: ComponentVM {
            var listing: Listing!
            @Computed(\Deck.topValue) var top: Card
            private var topValue: Card { Card(listing: listing) }
        }
        let deck = keep(Deck(name: "deck", hub: hub, dispatcher: immediate))
        deck.listing = keep(Listing(hub: hub))
        Reactive.activate(deck.listing)
        Reactive.activate(deck)
        _ = deck.top
        scheduler.pass()
        XCTAssertEqual(scheduler.scheduled, 1)
        XCTAssertEqual(ReactiveDiagnostics.shared.waitingChecks, 0)
        XCTAssertEqual(reports.items, [])
    }

    func testR19_1_aCheckLeavesEveryNodeCommandWrapperAndTreeThatItReadsAsItIs() throws {
        // R19.1, ADR-0234 §2.7 rule 1: after the plain `route` changed, the
        // check is the first to read what the function reads now. If it stored
        // a value, armed the command or bound the wrappers, a later settle
        // would announce, raise or order its entries differently.
        final class Failing: ComponentVM {
            @Observed var n = 1
            @Computed(\Failing.valueValue) var value: Int
            var writes = true
            private var valueValue: Int {
                if writes { try? Reactive.set(\Failing._n, on: self, to: 9) }
                return n
            }
            func read() throws -> Int { try Reactive.read(\Failing._value, on: self) }
            func set() { try? Reactive.set(\Failing._n, on: self, to: 9) }
            var node: ReactiveDerivedNode { _reactiveComputeds[0].node }
        }
        /// A computed that reads itself (R16.8).
        final class Looping: ComponentVM {
            @Computed(\Looping.valueValue) var value: Int
            private var valueValue: Int { (try? read()) ?? 7 }
            func read() throws -> Int { try Reactive.read(\Looping._value, on: self) }
        }
        final class Node: HierarchicalVM<String, Node> {}
        final class Router: ComponentVM {
            var route: () -> String = { "none" }
            @Computed(\Router.targetValue) var target: String
            private var targetValue: String { route() }
        }
        let gate = keep(GateVM(hub: hub))
        let command = RelayCommand.builder().predicate { gate.open }.build()
        let first = RelayCommand.builder().predicate { gate.open }.build()
        XCTAssertTrue(first.canExecute())
        gate.open.toggle()
        gate.open.toggle()
        XCTAssertEqual(first.dependencyCount, 0, "the raise cleared the set")
        let settings = keep(Settings(hub: hub))
        let failing = keep(Failing(name: "failing", hub: hub, dispatcher: immediate))
        Reactive.activate(failing)
        failing.writes = false
        let idle = keep(Listing("idle", hub: hub))
        let unbound = keep(Failing(name: "unbound", hub: hub, dispatcher: immediate))
        let error = failing.node.error
        XCTAssertNotNil(error)
        let looping = keep(Looping(name: "looping", hub: hub, dispatcher: immediate))
        let leaf = keep(
            Node(model: "leaf", childrenFactory: { _ in [] }, hub: hub, dispatcher: immediate))
        let root = keep(
            Node(
                model: "root", childrenFactory: { _ in [leaf] }, hub: hub, dispatcher: immediate))

        let routes: [(String, () -> String, () -> Bool)] = [
            (
                // Its frame would take its index now, which orders the raises.
                "a new command", { "\(command.canExecute())" },
                { if case .tracked = command.core._commandSlot { true } else { false } }
            ),
            ("a raised command", { "\(first.canExecute())" }, { gate.openNode.observerCount == 0 }),
            ("a memo", { "\(settings.twice.value)" }, { !settings.twice.node.evaluated }),
            (
                "a node in error state", { "\((try? failing.read()) ?? 0)" },
                { failing.node.error == error && failing.node.version == 1 }
            ),
            ("an unbound state", { "\(idle.wide)" }, { !idle._reactiveFlags.isBound }),
            ("an unbound computed", { idle.widthText }, { !idle._reactiveFlags.isBound }),
            (
                "an unbound cycle", { "\((try? looping.read()) ?? -1)" },
                { !looping._reactiveFlags.isBound }
            ),
            ("a lazy node", { "\(root.children.count)" }, { !root.isChildrenMaterialized }),
        ]
        let router = keep(Router(name: "router", hub: hub, dispatcher: immediate))
        Reactive.activate(router)
        for (label, route, isUnchanged) in routes {
            Reactive.resetReports()
            router.route = route
            XCTAssertEqual(router.target, "none")
            XCTAssertTrue(isUnchanged(), "before: \(label)")
            scheduler.pass()
            XCTAssertEqual(reports.take().count, 1, "the check read it: \(label)")
            XCTAssertTrue(isUnchanged(), "after: \(label)")
        }
        XCTAssertNil(leaf.parent)

        // A write that the frame refuses binds nothing either.
        for write in [{ unbound.set() }, { _ = try? unbound.change {} }] {
            Reactive.resetReports()
            var writes = 0
            router.route = {
                write()
                writes += 1
                return "written"
            }
            _ = router.target
            scheduler.pass()
            XCTAssertEqual(writes, 2)
            XCTAssertEqual(reports.take(), [], "the frame failed")
            XCTAssertFalse(unbound._reactiveFlags.isBound)
        }
        // The control: the evaluation that a consumer causes changes each.
        for (label, route, isUnchanged) in routes {
            router.route = route
            try router.invalidate("target")
            XCTAssertFalse(isUnchanged(), label)
            router.route = { "none" }
            try router.invalidate("target")
            gate.open.toggle()
            gate.open.toggle()
        }
    }

    func testR19_1_aCheckReadsTheChildrenOfALazyNodeAsAReadDoesAndDetachesThem() throws {
        // R19.1, HIER-002: the function finds the parent links, the depth and
        // the validation of a normal read, and the factory runs once for each
        // check
        final class Node: HierarchicalVM<String, Node> {}
        func node(_ name: String, _ children: @escaping (Node) -> [Node]) -> Node {
            keep(
                Node(
                    model: name, childrenFactory: children, hub: hub, dispatcher: immediate,
                    name: name))
        }
        var built = 0
        let leaf = node("leaf") { _ in [] }
        let branch = node("branch") { _ in [leaf] }
        let root = node("root") { _ in
            built += 1
            return [branch]
        }
        let twins = node("twins") { _ in [leaf, leaf] }
        var expanded = false
        let paths = keep(
            Box<[String]>(hub: hub, equals: ==) { _ in
                guard expanded else { return [] }
                return root.children.flatMap(\.children).map { leaf in
                    leaf.path.map(\.name).joined(separator: "/")
                        + " \(leaf.depth) \(leaf.parent!.parent!.name)"
                }
            })
        let refused = keep(
            Box<Int>(hub: hub, equals: ==) { _ in
                if case .success(let children) = twins.tryChildren() { return children.count }
                return -1
            })
        for vm in [paths, refused] as [ComponentVMBase] { Reactive.activate(vm) }
        XCTAssertEqual(leaf.path.map(\.name), ["leaf"])
        expanded = true
        _ = paths.value
        _ = refused.value
        scheduler.pass()
        XCTAssertEqual(
            reports.take(),
            ["Box<Array<String>>.value changed without a tracked dependency"])
        XCTAssertEqual(built, 1)
        for vm in [root, branch] { XCTAssertFalse(vm.isChildrenMaterialized) }
        for vm in [branch, leaf] { XCTAssertNil(vm.parent) }
        XCTAssertEqual(leaf.path.map(\.name), ["leaf"])
        XCTAssertEqual(leaf.depth, 0)

        // The control: a normal evaluation gives what the check saw, and once
        // the cache is dropped again the check finds no change.
        try paths.invalidate("value")
        XCTAssertEqual(paths.value, ["root/branch/leaf 2 root"])
        Reactive.nativeTracking = false
        root.invalidateSubtree()
        Reactive.resetReports()
        _ = paths.value
        scheduler.pass()
        XCTAssertEqual(reports.items, [])
        Reactive.nativeTracking = true
    }

    func testR19_1_aLazyNodeCommitsNothingForACheck() throws {
        // R19.1, R15.1: the check attaches and detaches a child that existed
        // before, and a reader of its `parent` does not run for it
        final class Node: HierarchicalVM<String, Node> {}
        let leaf = keep(
            Node(model: "leaf", childrenFactory: { _ in [] }, hub: hub, dispatcher: immediate))
        let root = keep(
            Node(
                model: "root", childrenFactory: { _ in [leaf] }, hub: hub, dispatcher: immediate))
        let gate = keep(GateVM(hub: hub))
        var runs = 0
        gate.effect {
            _ = leaf.parent
            runs += 1
        }
        try gate.construct()
        var expanded = false
        let count = keep(
            Box<Int>(hub: hub, equals: ==) { _ in expanded ? root.children.count : 0 })
        Reactive.activate(count)
        expanded = true
        _ = count.value
        scheduler.pass()
        XCTAssertEqual(reports.items.count, 1)
        XCTAssertEqual(runs, 1)
        XCTAssertEqual(root.children.count, 1)
        XCTAssertEqual(runs, 2, "the control: a read attaches the child")
    }

    func testR19_1_aCheckReleasesWhatItMadeAfterItsFrame() {
        // R19.1, R16.7: a `deinit` that writes registered state traps inside
        // an evaluation frame
        final class Busy {
            let vm: Listing
            init(_ vm: Listing) { self.vm = vm }
            deinit { vm.wide.toggle() }
        }
        final class Node: HierarchicalVM<String, Node> {
            var busy: Busy?
        }
        let listing = keep(Listing(hub: hub))
        let released = keep(Box<Busy>(hub: hub, equals: ===) { _ in Busy(listing) })
        let root = keep(
            Node(
                model: "root",
                childrenFactory: { [hub] _ in
                    let leaf = Node(
                        model: "leaf", childrenFactory: { _ in [] }, hub: hub,
                        dispatcher: immediate)
                    leaf.busy = Busy(listing)
                    return [leaf]
                }, hub: hub, dispatcher: immediate))
        var expanded = false
        let count = keep(
            Box<Int>(hub: hub, equals: ==) { _ in expanded ? root.children.count : 0 })
        for vm in [released, count] as [ComponentVMBase] { Reactive.activate(vm) }
        expanded = true
        _ = released.value
        _ = count.value
        let writes = reactiveHubLog(hub)
        scheduler.pass()
        XCTAssertEqual(
            writes.items.filter { $0 == "listing.wide" }.count, 3, "two values and one child")
    }

    func testR19_1_aCheckEvaluatesAMemoOnceWithItsPreviousValueAndAnActivationInTheGraph() {
        // R19.1, R3.11: a chain of memos that each read the one below twice
        // costs one call each, and what an activation evaluates is no probe's
        let owner = keep(ComponentVM(name: "owner", hub: hub, dispatcher: immediate))
        let base = owner.signal(1)
        var calls = 0
        var previous: [Int?] = []
        var top = owner.memo { (last: Int?) -> Int in
            calls += 1
            previous.append(last)
            return base.value
        }
        for _ in 0..<20 {
            let below = top
            top = owner.memo { _ in
                calls += 1
                return below.value + below.value
            }
        }
        _ = top.value
        base.value = 2
        calls = 0
        var reads = false
        let watched = keep(Listing("watched", hub: hub))
        let draft = watched.signal(1)
        let twice = watched.memo { _ in draft.value * 2 }
        var seen: [Int] = []
        watched.reaction({ twice.value }, { value, _ in seen.append(value) }, alive: true)
        let reader = keep(
            Box<Int>(hub: hub, equals: ==) { [hub] _ in
                guard reads else { return 0 }
                _ = hub.whenPropertyChanged(watched, "wide").sink { _ in }
                return top.value
            })
        Reactive.activate(reader)
        reads = true
        _ = reader.value
        scheduler.pass()
        XCTAssertEqual(reports.items.count, 1)
        XCTAssertEqual(calls, 21)
        XCTAssertEqual(previous, [nil, 1])
        // The subscription inside the function activated `watched`, whose
        // reaction then follows the memo.
        draft.value = 5
        XCTAssertEqual(seen, [10])
    }

    func testR19_12_waitingChecksKeepNothingAliveAndTheListIsBounded() {
        // R19.12: a check holds its view-model weakly, and a scheduler that
        // never runs its task keeps no more checks than live computeds
        weak var released: Listing?
        for index in 0..<1_000 {
            let vm = Listing("row \(index)", hub: hub)
            Reactive.activate(vm)
            _ = vm.totalText
            let waiting = Listing("idle \(index)", hub: hub)
            waiting.wide = true
            released = vm
        }
        XCTAssertNil(released)
        XCTAssertLessThanOrEqual(ReactiveDiagnostics.shared.waitingChecks, 64)

        // The pruning drops no live check, and a node still waits once.
        let live = (0..<200).map { keep(Listing("live \($0)", hub: hub)) }
        for vm in live {
            Reactive.activate(vm)
            _ = vm.totalText
            _ = vm.totalText
        }
        let calls = live.reduce(0) { $0 + $1.totalCalls }
        scheduler.pass()
        XCTAssertEqual(live.reduce(0) { $0 + $1.totalCalls }, calls + 200)
        XCTAssertEqual(ReactiveDiagnostics.shared.waitingChecks, 0)
        XCTAssertEqual(reports.items, [])
    }

    // ── R19.3 Hand-written notification ─────────────────────────────────

    func testR19_3_aHandWrittenNotificationOfARegisteredNameIsReportedOnce() {
        // R19.3; ports diagnostics.test.ts R19.3. The prototype also checks the
        // local-only raise.
        let message =
            "Listing.widthText: hand-written _notifyPropertyChanged of a registered name; "
            + "delete it"
        for native in [true, false] {
            Reactive.nativeTracking = native
            Reactive.resetReports()
            let vm = keep(Listing(hub: hub))
            Reactive.activate(vm)
            let names = reactiveHubLog(hub)
            vm.wide = true
            XCTAssertEqual(names.take(), ["listing.wide", "listing.widthText"])
            vm._notifyPropertyChanged("other")
            XCTAssertEqual(reports.items, [], "the drain's announcement and a plain name")

            vm.shout()
            vm.shout()
            XCTAssertEqual(reports.take(), [message], "native tracking \(native)")
            vm._raisePropertyChanged("widthText")
            XCTAssertEqual(reports.take(), [], "one kind of report")
            vm._raisePropertyChanged("wide")
            XCTAssertEqual(reports.take().count, 1, "state is a registered name too")
            XCTAssertEqual(
                names.take(), ["listing.other", "listing.widthText", "listing.widthText"])
        }
    }

    func testR19_3_aViewModelThatIsNotBoundIsCheckedByTheNamesOfItsClass() {
        // R19.3: the names are known once one view-model of the class is bound
        _ = keep(Listing(hub: hub)).wide
        let vm = keep(Listing(hub: hub))
        vm.shout()
        vm.shout()
        XCTAssertEqual(reports.items.count, 1)
        XCTAssertFalse(vm._reactiveFlags.isBound, "the check bound nothing")
    }

    func testR19_3_anObserversCallDuringTheAnnouncementOfTheNameIsHandWritten() {
        // R19.3, R9.8: the graph's mark covers its own call only
        for native in [true, false] {
            Reactive.nativeTracking = native
            Reactive.resetReports()
            let vm = keep(Listing(hub: hub))
            var calls = 0
            let observer = vm.propertyChanged.sink { [unowned vm] name in
                guard name == "wide", calls == 0 else { return }
                calls += 1
                vm._notifyPropertyChanged("wide")
            }
            vm.wide = true
            XCTAssertEqual(reports.take().count, 1, "native tracking \(native)")
            observer.cancel()
        }
    }

    func testR19_3_theAnnouncementsOfAForwardingDecoratorAreNotReported() {
        // R19.3, R3.8, ADR-0221: a decorator announces through the view-model
        // it wraps, which may notify a plain property of the same name by hand
        final class Inner: ComponentVMOf<String> {
            var title = "a" { didSet { _notifyPropertyChanged("title") } }
        }
        final class Face: ForwardingComponentVM<String> {
            @Observed var prefix = ">"
            @Computed(\Face.titleValue) var title: String
            private var titleValue: String {
                guard let inner = _wrapped as? Inner else { return "" }
                return prefix + Reactive.read(inner, "title") { inner.title }
            }
        }
        for native in [true, false] {
            Reactive.nativeTracking = native
            let inner = keep(
                Inner(name: "inner", initialModel: "m", hub: hub, dispatcher: immediate))
            let face = keep(Face(inner))
            Reactive.activate(face)
            face.prefix = "-"
            inner.title = "b"
            XCTAssertEqual(face.title, native ? "-b" : "-a")
        }
        XCTAssertEqual(reports.items, [])
    }

    // ── R19.4 explain ───────────────────────────────────────────────────

    func testR19_4_explainListsTheNodesOfTheLastEvaluationWithoutTheInvalidationNode() throws {
        // R19.4; ports diagnostics.test.ts R19.4
        final class Summary: ComponentVM {
            @Observed var own = 1
            let listing: Listing
            let idle: Listing
            let list = ObservableList<Int>()
            lazy var draft = signal(2)
            lazy var half = memo { [unowned self] _ in draft.value / 2 }
            @Computed(\Summary.allValue) var all: String

            init(_ listing: Listing, _ idle: Listing) {
                self.listing = listing
                self.idle = idle
                super.init(name: "summary", hub: listing.hub, dispatcher: immediate)
                _ = (draft, half)
            }

            private var allValue: String {
                guard own > 0 else { return "none" }
                return "\(own) \(listing.widthText) \(idle.widthText) \(half.value) \(list.count) "
                    + "\(listing.status)"
            }
        }
        let listing = keep(Listing(hub: hub))
        let idle = keep(Listing("idle", hub: hub))
        let vm = keep(Summary(listing, idle))
        XCTAssertTrue(Reactive.explain(vm, "all").isEmpty, "nothing was evaluated")
        Reactive.activate(listing)
        Reactive.activate(vm)
        let entries = Reactive.explain(vm, "all")
        // A computed that is not activated is a plain call, so its own reads
        // are listed (R3.10).
        XCTAssertEqual(
            entries.map(\.name), ["own", "widthText", "wide", "memo", "count", "status"])
        let owners: [AnyObject] = [vm, listing, idle, vm]
        XCTAssertTrue(zip(entries, owners).allSatisfy { $0.owner === $1 })
        XCTAssertTrue(entries[4].owner is ReactiveNode, "a list is no view-model")
        XCTAssertTrue(entries[5].owner === listing)

        vm.own = 0
        XCTAssertEqual(Reactive.explain(vm, "all").map(\.name), ["own"])
        XCTAssertTrue(Reactive.explain(listing, "totalText").isEmpty, "it read no node")
        XCTAssertTrue(Reactive.explain(listing, "wide").isEmpty, "a state")
        XCTAssertTrue(Reactive.explain(listing, "unknown").isEmpty)
    }

    // ── R19.6 Reactive errors in predicates ─────────────────────────────

    func testR19_6_aPredicateThatWritesReadsFalseAndIsReportedOnce() {
        // R19.6, R16.7; ports fix-r1.test.ts R19.6
        let vm = keep(Writer(hub: hub))
        XCTAssertFalse(vm.command.canExecute())
        XCTAssertFalse(vm.command.canExecute())
        XCTAssertEqual(vm.n, 1)
        let written =
            "a command predicate raised ReactiveError.write (A write inside an evaluation frame "
            + "(a computed, a memo, a command predicate, a reaction select or an equality) is not "
            + "allowed); it reads as false"
        XCTAssertEqual(reports.take(), ["Writer: \(written)"])
        XCTAssertEqual(scheduler.scheduled, 0)

        // A command that no view-model owns is named by its class.
        let commands: [Command] = [
            RelayCommand.builder().predicate { (try? vm.change { true }) ?? true }.build(),
            AsyncRelayCommand.builder().task {}.predicate { (try? vm.change { true }) ?? true }
                .build(),
            DecoratorCommand(
                RelayCommand.builder().build(),
                extraPredicate: { (try? vm.change { true }) ?? true }),
        ]
        for command in commands {
            XCTAssertFalse(command.canExecute())
            XCTAssertFalse(command.canExecute())
        }
        XCTAssertEqual(
            reports.take().map { String($0.prefix { $0 != ":" }) },
            ["RelayCommand", "AsyncRelayCommand", "DecoratorCommand"])

        // A command that outlives its view-model has no switch to follow.
        Reactive.developmentDiagnostics = nil
        var quiet: ComponentVM? = ComponentVM(
            name: "quiet", hub: MessageHub(developmentDiagnostics: false), dispatcher: immediate)
        let orphan = quiet?.relayCommand({}, canExecute: { (try? vm.change { true }) ?? true })
        quiet = nil
        Reactive.resetReports()
        XCTAssertEqual(orphan?.canExecute(), false)
        XCTAssertEqual(reports.items, [])
    }

    func testR19_6_aPredicateThatClosesACycleIsReportedAsACycle() throws {
        // R19.6, R16.8: the setup of ReactiveCommandTests' cycle test
        let vm = ReactiveTestVM("cycle")
        let loop = vm.state("loop", false)
        var q: ReactiveDerived<Int>!
        let p = vm.computed("p") { q.read() + 1 }
        q = vm.computed("q") { loop.read() ? p.read() + 1 : 1 }
        vm.activate()
        let command = vm.relayCommand({}, canExecute: { p.read() > 0 })
        XCTAssertTrue(command.canExecute())
        try loop.write(true)
        XCTAssertFalse(command.canExecute())
        XCTAssertEqual(reports.items.count, 1)
        XCTAssertTrue(
            reports.items[0].hasPrefix(
                "ReactiveTestVM: a command predicate raised ReactiveError.cycle (ReactiveTestVM("),
            reports.items[0])
        try loop.write(false)
    }

    func testR19_12_theSinkRunsUntrackedAndOutsideEveryEvaluationFrame() throws {
        // R19.12, R16.7: a sink that writes registered state would trap inside
        // the evaluation of `blocked`, so the later task calls it
        final class Console: ComponentVM {
            @Observed var lines: [String] = []
        }
        let console = keep(Console(name: "console", hub: hub, dispatcher: immediate))
        Reactive.reportSink = { console.lines.append($0) }
        let vm = keep(Writer(hub: hub))
        Reactive.activate(vm)
        XCTAssertTrue(vm.blocked, "the value is the one without a report")
        XCTAssertEqual(console.lines, [])
        scheduler.pass()
        XCTAssertEqual(console.lines.count, 1)
        XCTAssertTrue(console.lines.first?.hasPrefix("Writer: a command predicate") ?? false)

        // The later task reads the switch again: the override, or else the
        // hub of the view-model.
        let quiet = keep(Writer(hub: MessageHub(developmentDiagnostics: false)))
        Reactive.activate(quiet)
        for (writer, override) in [(vm, false), (quiet, nil)] as [(Writer, Bool?)] {
            Reactive.resetReports()
            try writer.invalidate("blocked")
            Reactive.developmentDiagnostics = override
            scheduler.pass()
            XCTAssertEqual(console.lines.count, 1)
            Reactive.developmentDiagnostics = true
        }
        Reactive.resetReports()

        // The reads of a sink are no dependency of the effect that runs now,
        // so its write starts no second run.
        var runs = 0
        try console.construct()
        console.effect { [unowned vm] in
            runs += 1
            vm._notifyPropertyChanged("n")
        }
        XCTAssertEqual(console.lines.count, 2)
        XCTAssertEqual(runs, 1)
    }

    // ── R19.7 Writes to a view-model that is not activated ──────────────

    func testR19_7_aWriteToAViewModelThatIsNotActivatedIsReportedOncePerClass() throws {
        // R19.7, R4.5; ports attack-r1-misc.test.ts X6b
        let writes: [(String, (Settings) throws -> Void)] = [
            ("an assignment", { $0.unit = "ms" }),
            ("the throwing write", { try $0.write("ms") }),
            ("a signal", { $0.draft.value = 1 }),
            ("invalidate", { try $0.invalidate("unitLabel") }),
            ("a memo", { try $0.twice.invalidate() }),
        ]
        for (index, (label, write)) in writes.enumerated() {
            Reactive.resetReports()
            let vm = keep(Settings(hub: hub))
            try write(vm)
            try write(vm)
            XCTAssertEqual(reports.items, [], "the report waits one task")
            XCTAssertEqual(scheduler.scheduled, index + 1, "one later task per view-model")
            scheduler.pass()
            XCTAssertEqual(
                reports.take(),
                [
                    "Settings: registered state changed while the view-model was not activated, so "
                        + "its computeds (unitLabel, shortLabel) were not announced; construct, "
                        + "bind, own or contain it, or call activate()"
                ], label)
            vm.unit = "h"
            scheduler.pass()
            XCTAssertEqual(reports.take(), [], "once per class")
        }
    }

    func testR19_7_aViewModelThatIsActivatedOrDisposedInTimeOrHasNoComputedIsNotReported() throws {
        // R19.7; ports the second half of attack-r1-misc.test.ts X6b
        let constructed = keep(Settings(hub: hub))
        constructed.unit = "ms"
        try constructed.construct()
        let bound = keep(Settings(hub: hub))
        bound.unit = "ms"
        let subscription = bound.propertyChanged.sink { _ in }
        let disposed = keep(Settings(hub: hub))
        disposed.unit = "ms"
        disposed.dispose()
        XCTAssertEqual(scheduler.scheduled, 1)
        scheduler.pass()
        XCTAssertEqual(reports.items, [])

        let gate = keep(GateVM(hub: hub))
        gate.open = false
        constructed.unit = "s"
        let unchanged = keep(Settings(hub: hub))
        unchanged.unit = "s"
        XCTAssertEqual(scheduler.scheduled, 1, "no computed, activated, and no accepted write")
        subscription.cancel()
    }

    // ── R19.8 Equal keys ────────────────────────────────────────────────

    func testR19_8_aReloadForAKeyOfEqualStructureIsReportedOnceAndTheLoadsStay() throws {
        // R19.8, R14.4 rule 2; ports fix-r1.test.ts R19.8
        let (vm, loads) = makePaged()
        try vm.construct()
        XCTAssertEqual(loads.pages(after: 1, self), [1])
        XCTAssertEqual(reports.items, [], "the first load has no key before it")
        vm.page = 2
        XCTAssertEqual(loads.pages(after: 2, self), [1, 2])
        XCTAssertEqual(reports.items, [], "a key of another structure")
        vm.viewers = 2
        XCTAssertEqual(reports.items.count, 1, "reported before the load")
        vm.viewers = 3
        XCTAssertEqual(loads.pages(after: 4, self), [1, 2, 2, 2])
        XCTAssertEqual(
            reports.items,
            [
                "Paged: a keyed resource reloaded with a key that is structurally equal to the key "
                    + "of its last load; use a value-type key, or a key whose == compares the "
                    + "nested values"
            ])
    }

    func testR19_8_anEnableIsReportedOnlyWhenTheKeyAloneStartsTheLoad() throws {
        // R19.8, R14.4 rule 1, R14.6; ports attack-r2-keyed.test.ts KD4. A
        // cancelled load and the retry of an Error start a load whatever the
        // key is.
        for failing in [false, true] {
            for retry in [true, false] {
                Reactive.resetReports()
                let (vm, loads) = makePaged(retryOnEnable: retry)
                try vm.construct()
                XCTAssertEqual(loads.pages(after: 1, self), [1])
                if failing {
                    let done = try XCTUnwrap(vm.query._operationInFlight())
                    loads.failLast()
                    let finished = XCTestExpectation(description: "the load failed")
                    Task {
                        await done()
                        finished.fulfill()
                    }
                    wait(for: [finished], timeout: 10)
                    XCTAssertEqual(vm.query.state.status, .error)
                }
                vm.hidden = true
                vm.hidden = false
                XCTAssertEqual(vm.query.state.status, .loading, "the enable starts a load")
                XCTAssertEqual(
                    reports.take().count, failing && !retry ? 1 : 0,
                    "failing \(failing), retry \(retry)")
            }
        }
    }

    private func makePaged(
        hub: MessageHubProtocol? = nil, retryOnEnable: Bool = true
    ) -> (Paged, ParkedLoads) {
        let loads = ParkedLoads()
        let vm = keep(Paged(hub: hub ?? self.hub, loads: loads, retryOnEnable: retryOnEnable))
        closers.append {
            vm.dispose()
            loads.close()
        }
        return (vm, loads)
    }

    // ── R9.6 The overflow route ─────────────────────────────────────────

    func testR9_6_anOverflowGoesToTheHandlerOfTheHubOfTheViewModelThatStartedTheDrain() throws {
        // R9.6, §4.5, R19.11: also when another view-model repeats, and also
        // for a hub whose own bound is off
        var handled: [MessageHubOverflowError] = []
        let hubs: [MessageHub] = [
            MessageHub(diagnosticHandler: { handled.append($0) }),
            MessageHub(developmentDiagnostics: false) { handled.append($0) },
        ]
        for hub in hubs {
            let looper = keep(Looper(hub: hub))
            try looper.construct()
            looper.go = true
            XCTAssertEqual(handled.count, 1)
            let report = try XCTUnwrap(handled.popLast())
            XCTAssertEqual(report.limit, 10_000)
            XCTAssertEqual(report.messageTypes.count, 2)
            XCTAssertTrue(report.messageTypes[0].hasPrefix("Looper(looper):effect#"))
            XCTAssertTrue(report.messageTypes[0].hasSuffix(" x10001"))
            XCTAssertEqual(report.messageTypes[1], "Looper(looper).count x10000")

            let quiet = keep(Looper(hub: self.hub))
            let starter = keep(Listing(hub: hub))
            try quiet.construct()
            let observer = starter.propertyChanged.sink { _ in quiet.go = true }
            starter.wide = true
            observer.cancel()
            XCTAssertEqual(handled.count, 1, "the hub of the starting write")
            handled = []
        }
        XCTAssertEqual(reports.items, [])
    }

    func testR9_6_withoutAHandlerEveryOverflowGoesToTheSink() throws {
        // R9.6, §4.5: no trap, and the once memory does not apply
        for hub in [MessageHub(), NullMessageHub.shared] as [MessageHubProtocol] {
            let looper = keep(Looper(hub: hub))
            try looper.construct()
            looper.go = true
            XCTAssertEqual(reports.items.count, 1)
            looper.count = 0
            let texts = reports.take()
            XCTAssertEqual(texts.count, 2, "a second overflow is reported too")
            for text in texts {
                XCTAssertTrue(
                    text.hasPrefix(
                        "Reactive drain processed one entry more than 10000 times; cycle "
                            + "involving: "), text)
                XCTAssertTrue(text.contains("Looper(looper).count x1000"), text)
            }
        }
    }

    // ── R19.11 to R19.13 The switch, the sink and the scheduler ─────────

    /// Every misuse of this phase on `hub`: the values that a consumer reads
    /// and the pages of the loads.
    private func misuses(_ hub: MessageHubProtocol) throws -> [String] {
        var values: [String] = []
        let listing = keep(Listing(hub: hub))
        Reactive.activate(listing)
        listing.add()
        values.append(listing.totalText)
        listing.shout()
        listing._raisePropertyChanged("wide")
        listing.wide = true
        values.append(listing.widthText)

        let settings = keep(Settings(hub: hub))
        settings.unit = "ms"
        values.append(settings.unitLabel)

        let writer = keep(Writer(hub: hub))
        values += ["\(writer.command.canExecute())", "\(writer.n)"]
        Reactive.activate(writer)
        values.append("\(writer.blocked)")

        let (paged, loads) = makePaged(hub: hub)
        try paged.construct()
        paged.viewers = 2
        paged.viewers = 3
        scheduler.pass()
        values += loads.pages(after: 3, self).map { "page \($0)" }
        values += [listing.totalText, settings.unitLabel, "\(writer.blocked)"]
        scheduler.pass()
        return values
    }

    /// The first word of each misuse report, in order.
    private static let misuseReports = [
        "Listing.widthText", "Listing.wide", "Writer", "Paged", "Listing.totalText", "Settings",
    ]

    private func subjects() -> [String] {
        reports.take().map { String($0.prefix { $0 != ":" && $0 != " " }) }
    }

    func testR19_13_theSameMisusesWithTheDiagnosticsOffReportAndScheduleNothing() throws {
        // R19.13, ADR-0234 §2.7 rule 1; ports diagnostics.test.ts "diagnostics
        // change no behavior and are off in production"
        func run(_ enabled: Bool) throws -> (values: [String], messages: [String]) {
            Reactive.developmentDiagnostics = enabled
            let hub = MessageHub()
            let messages = reactiveMessageLog(hub)
            return (try misuses(hub), messages.items)
        }
        let off = try run(false)
        XCTAssertEqual(reports.items, [])
        XCTAssertEqual(scheduler.scheduled, 0)
        XCTAssertEqual(ReactiveDiagnostics.shared.waitingChecks, 0)
        let on = try run(true)
        XCTAssertEqual(subjects(), Self.misuseReports)
        XCTAssertEqual(on.values, off.values)
        XCTAssertEqual(on.messages, off.messages)
        XCTAssertGreaterThan(on.messages.count, 10)
    }

    func testR19_11_withoutTheOverrideTheSwitchFollowsTheHubOfEachViewModel() throws {
        // R19.11 (owner decision of 2026-12-13, option A): another hub takes
        // the build default
        Reactive.developmentDiagnostics = nil
        #if DEBUG
            let byDefault = Self.misuseReports
        #else
            let byDefault: [String] = []
        #endif
        let cases: [(MessageHubProtocol, [String])] = [
            (MessageHub(developmentDiagnostics: false), []),
            (MessageHub(developmentDiagnostics: true), Self.misuseReports),
            (NullMessageHub.shared, byDefault),
            (MessageHub(), byDefault),
        ]
        for (index, (hub, expected)) in cases.enumerated() {
            Reactive.resetReports()
            let scheduled = scheduler.scheduled
            _ = try misuses(hub)
            XCTAssertEqual(subjects(), expected, "case \(index)")
            XCTAssertEqual(scheduler.scheduled == scheduled, expected.isEmpty, "case \(index)")
        }
    }

    func testR19_12_byDefaultTheLaterTaskRunsOnTheMainQueue() {
        // R19.12, §4.5. A replaced scheduler that never runs its task blocks
        // no later check.
        let vm = keep(Listing(hub: hub))
        Reactive.activate(vm)
        vm.add()
        _ = vm.totalText
        Reactive.resetDiagnosticsScheduler()
        _ = vm.widthText
        XCTAssertEqual(reports.items, [])
        let passed = expectation(description: "a task of the main queue passed")
        DispatchQueue.main.async { passed.fulfill() }
        wait(for: [passed], timeout: 10)
        XCTAssertEqual(
            reports.items, ["Listing.totalText changed without a tracked dependency"])
        XCTAssertEqual(ReactiveDiagnostics.shared.waitingChecks, 0)
    }

    // ── The structural equality (R19.8) ─────────────────────────────────

    func testStructurallyEqualFollowsItsRules() {
        // R19.8, #2160 step 6; the leaf and dictionary rules are inferences
        enum Shape {
            case point
            case circle(Int)
            case square(Int)
        }
        struct Plain {
            var a = 1
            var b = "x"
        }
        struct Other {
            var a = 1
            var b = "x"
        }
        struct Mixed {
            let data: Data
            let keys: [ObjectKey]
        }
        struct Linked {
            let key: ObjectKey
        }
        final class Empty {}
        class Base { var a = 1 }
        final class Derived: Base { var b = 2 }
        final class Chain { var next: Chain? }
        func chain(_ length: Int) -> Chain {
            let first = Chain()
            var last = first
            for _ in 1..<length {
                let next = Chain()
                last.next = next
                last = next
            }
            return first
        }
        func derived(_ a: Int, _ b: Int) -> Derived {
            let value = Derived()
            value.a = a
            value.b = b
            return value
        }
        func mixed(_ bytes: [UInt8], _ page: Int) -> Mixed {
            let data = Data((0..<100).flatMap { _ in bytes })
            return Mixed(data: data, keys: [ObjectKey(page: page)])
        }
        let one = keep(Listing(hub: hub))
        let two = keep(Listing(hub: hub))
        let actions: [() -> Void] = [{}, {}]

        let cases: [(String, Any, Any, Bool)] = [
            ("equal leaves", 1, 1, true),
            ("different leaves", 1, 2, false),
            ("different types", 1, 1.0, false),
            ("types of one shape", Plain(), Other(), false),
            ("equal children", Plain(), Plain(), true),
            ("a different child", Plain(), Plain(a: 2), false),
            ("arrays", [Plain(), Plain()], [Plain(), Plain()], true),
            ("arrays of two lengths", [Plain()], [Plain(), Plain()], false),
            ("array order", [1, 2], [2, 1], false),
            ("tuples", (1, "x"), (1, "x"), true),
            ("tuple values", (1, "x"), (1, "y"), false),
            ("optionals", Plain?.some(Plain()) as Any, Plain?.some(Plain()) as Any, true),
            ("nil and nil", Int?.none as Any, Int?.none as Any, true),
            ("nil of a type that is not Equatable", Plain?.none as Any, Plain?.none as Any, true),
            ("two empty arrays", [Plain](), [Plain](), true),
            ("two empty dictionaries", [String: Plain](), [String: Plain](), true),
            ("nil and a value", Plain?.none as Any, Plain?.some(Plain()) as Any, false),
            ("a value and nil", Plain?.some(Plain()) as Any, Plain?.none as Any, false),
            ("one payload case", Shape.circle(1), Shape.circle(1), true),
            ("two payload cases", Shape.circle(1), Shape.square(1), false),
            ("a payload case and a plain case", Shape.circle(1), Shape.point, false),
            ("closures", actions[0], actions[1], false),
            ("objects with no stored property", Empty(), Empty(), false),
            ("plain cases that are not Equatable", Shape.point, Shape.point, false),
            ("inherited stored properties", derived(1, 2), derived(1, 2), true),
            ("an inherited difference", derived(1, 2), derived(3, 2), false),
            ("an identity key", ObjectKey(page: 1), ObjectKey(page: 1), true),
            ("another identity key", ObjectKey(page: 1), ObjectKey(page: 2), false),
            // The mirror of a long `Data` lists its address: its `==` decides.
            ("data and keys", mixed([1, 2], 1), mixed([1, 2], 1), true),
            ("its data", mixed([1, 2], 1), mixed([1, 3], 1), false),
            ("its keys", mixed([1, 2], 1), mixed([1, 2], 2), false),
            ("nested keys", Linked(key: ObjectKey(page: 1)), Linked(key: ObjectKey(page: 1)), true),
            (
                "another nested key", Linked(key: ObjectKey(page: 1)),
                Linked(key: ObjectKey(page: 2)), false
            ),
            ("Equatable dictionaries", ["a": 1, "b": 2], ["b": 2, "a": 1], true),
            ("unequal dictionaries", ["a": 1], ["a": 2], false),
            ("dictionaries", ["a": Plain()], ["a": Plain()], false),
            ("dictionaries of two sizes", ["a": Plain()], [String: Plain](), false),
            ("sets", Set([1, 2, 3]), Set([3, 2, 1]), true),
            ("unequal sets", Set([1, 2]), Set([1, 3]), false),
            ("one view-model", one, one, true),
            ("two view-models", one, two, false),
            ("chains", chain(10), chain(10), true),
            ("chains of two lengths", chain(5), chain(6), false),
            ("chains past the depth limit", chain(100), chain(100), false),
        ]
        for (label, a, b, expected) in cases {
            XCTAssertEqual(structurallyEqual(a, b), expected, label)
        }
        // A graph with a back reference terminates.
        let (first, second) = (chain(3), chain(3))
        first.next?.next?.next = first
        second.next?.next?.next = second
        XCTAssertTrue(structurallyEqual(first, second))
        first.next = nil
        second.next = nil
    }

    // ── The comparison of random programs ───────────────────────────────

    func testARandomProgramGivesTheSameTranscriptWithTheDiagnosticsOnAndOff() {
        // R19.13, ADR-0234 §2.7 rule 1: every value read, announcement, raise
        // and reaction run
        var reported = Set<String>()
        for native in [true, false] {
            Reactive.nativeTracking = native
            for seed in UInt64(1)...60 {
                Reactive.developmentDiagnostics = false
                let scheduled = scheduler.scheduled
                let off = RandomProgram(seed: seed, scheduler: scheduler).run()
                XCTAssertEqual(reports.items, [])
                XCTAssertEqual(scheduler.scheduled, scheduled)
                Reactive.developmentDiagnostics = true
                Reactive.resetReports()
                let on = RandomProgram(seed: seed, scheduler: scheduler).run()
                scheduler.pass()
                reported.formUnion(reports.take().map { String($0.prefix { $0 != "(" }) })
                guard on == off else {
                    let index = zip(on, off).enumerated().first { $1.0 != $1.1 }?.offset ?? 0
                    return XCTFail(
                        "seed \(seed), native \(native): entry \(index) differs, "
                            + "\(on.dropFirst(index).prefix(3)) on, "
                            + "\(off.dropFirst(index).prefix(3)) off")
                }
                XCTAssertGreaterThan(on.count, 100)
            }
        }
        // The programs make each misuse that they can make.
        XCTAssertGreaterThanOrEqual(reported.count, 7, "\(reported.sorted())")
    }
}

/// A repeatable random generator (SplitMix64).
private struct SplitMix: RandomNumberGenerator {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}

/// A small world with every kind of node, some computeds over plain fields, a
/// predicate that writes, reactions, a hand-written notification and a
/// decorator that registers a name of the view-model it wraps. `run()` makes
/// random operations and returns everything an observer sees.
private final class RandomProgram {
    final class Item: ComponentVM {
        @Observed var a = 0
        @Observed var b = 0
        @Computed(\Item.sumValue) var sum: Int
        @Computed(\Item.staleValue) var stale: String
        @Computed(\Item.pickValue) var pick: Int
        @Computed(\Item.pairValue, equals: { $0 === $1 }) var pair: Pair
        @Computed(\Item.riskyValue) var risky: Int
        var plain = 0
        var isBroken = false
        lazy var low = memo { [unowned self] _ in b % 3 }
        lazy var high = memo { [unowned self] _ in b / 3 }
        lazy var draft = signal(0)
        lazy var save = relayCommand(
            { [unowned self] in b += 1 },
            canExecute: { [unowned self] in
                if b == 4 { try? Reactive.set(\Item._a, on: self, to: 0) }
                return a % 2 == 0 && draft.value < 3
            })

        init(_ name: String, _ hub: MessageHubProtocol) {
            super.init(name: name, hub: hub, dispatcher: immediate)
            _ = (low, high, draft, save)
        }

        private var sumValue: Int { a + b }
        private var staleValue: String { "\(sum)/\(plain)" }
        private var pickValue: Int { plain % 2 == 0 ? low.value : high.value }
        private var pairValue: Pair { Pair(a % 4, draft.value) }
        /// In error state while the plain flag is set (R16.7).
        private var riskyValue: Int {
            if isBroken { try? Reactive.set(\Item._a, on: self, to: 0) }
            return a
        }
        func readRisky() -> Int { (try? Reactive.read(\Item._risky, on: self)) ?? -1 }
        /// Refused inside every evaluation.
        func reset() { try? Reactive.set(\Item._a, on: self, to: 0) }
    }

    final class Pair {
        let first: Int
        let second: Int
        init(_ first: Int, _ second: Int) {
            self.first = first
            self.second = second
        }
    }

    final class Total: ComponentVM {
        var items: [Item] = []
        var rows: CompositeVM<Item>!
        @Computed(\Total.totalValue) var total: Int
        @Computed(\Total.savableValue) var savable: Int
        @Computed(\Total.rowsValue) var rowsText: String
        @Computed(\Total.focusValue) var focusText: String
        /// Two view-models whose wrappers are not bound when they are made.
        var late: [Item] = []
        /// A tree whose children no read has made yet.
        var tree: Branch!
        var spare: RelayCommand!
        var focus = 0

        private var totalValue: Int { items.reduce(0) { $0 + $1.sum } }
        private var savableValue: Int { items.filter { $0.save.canExecute() }.count }
        private var rowsValue: String { "\(rows.count) rows" }
        /// Follows the plain `focus`, so a check may be the first to read what
        /// it names.
        private var focusValue: String {
            switch focus {
            case 0...2: return "risky \(items[focus].readRisky())"
            case 3: return "spare \(spare.canExecute())"
            case 4: return "tree \(tree.children.count) \(tree.children[0].twice)"
            case 5:
                late.first?.reset()
                return "late"
            default: return "late \(late.last?.a ?? 0) \(late.last?.sum ?? 0)"
            }
        }
        /// An item that is not activated fails the frame of its caller.
        func readFocus() -> String {
            (try? Reactive.read(\Total._focusText, on: self)) ?? "failed"
        }
    }

    final class Branch: HierarchicalVM<String, Branch> {
        @Observed var a = 0
        @Computed(\Branch.twiceValue) var twice: Int
        private var twiceValue: Int { a * 2 }
    }

    final class Inner: ComponentVMOf<Int> {
        var title = 0 { didSet { _notifyPropertyChanged("title") } }
    }

    final class Face: ForwardingComponentVM<Int> {
        @Observed var shift = 0
        @Computed(\Face.titleValue) var title: Int
        private var titleValue: Int {
            guard let inner = _wrapped as? Inner else { return 0 }
            return shift + Reactive.read(inner, "title") { inner.title } + model
        }
    }

    private let hub = MessageHub()
    private let scheduler: DiagnosticsScheduler
    private var random: SplitMix
    private var transcript: [String] = []
    private var subscriptions: [AnyCancellable] = []
    private let items: [Item]
    private let total: Total
    private let inner: Inner
    private let face: Face
    private var leaf: Branch!

    init(seed: UInt64, scheduler: DiagnosticsScheduler) {
        self.scheduler = scheduler
        random = SplitMix(state: seed)
        items = (0..<3).map { [hub] in Item("item\($0)", hub) }
        total = Total(name: "total", hub: hub, dispatcher: immediate)
        total.items = items
        total.rows = CompositeVM(name: "rows", hub: hub, dispatcher: immediate)
        total.spare = RelayCommand.builder().predicate { [item = items[0]] in item.b < 4 }.build()
        inner = Inner(name: "inner", initialModel: 0, hub: hub, dispatcher: immediate)
        face = Face(inner)
        plant()
    }

    /// A new tree, activated, whose factory lists `leaf`.
    private func plant() {
        let leaf = Branch(
            model: "leaf", childrenFactory: { _ in [] }, hub: hub, dispatcher: immediate)
        self.leaf = leaf
        total.tree = Branch(
            model: "root", childrenFactory: { _ in [leaf] }, hub: hub, dispatcher: immediate)
        Reactive.activate(total.tree)
    }

    func run() -> [String] {
        // One observer of the hub: Combine calls two in no fixed order. It
        // also reads, in the middle of the drain.
        subscriptions.append(
            hub.messages.sink { [unowned self] message in
                note("hub \(reactiveMessageText(message))")
                note("seen \(items[0].stale) \(items[1].pick) \(total.total)")
            })
        let commands: [(String, RelayCommand)] =
            items.map { ($0.name, $0.save) } + [("spare", total.spare)]
        for (name, command) in commands {
            subscriptions.append(
                command.canExecuteChanged.sink { [unowned self] in note("raise \(name)") })
        }
        items[2].effect { [unowned self] in
            note("effect \(items[2].a) \(items[0].sum)")
            if items[2].a > 5 { items[2].b = 0 }
        }
        items[1].reaction(
            { [unowned self] in items[1].pair.first },
            { [unowned self] value, previous in
                note("reaction \(previous) \(value)")
                items[1].draft.value = value
            })
        for _ in 0..<150 { step() }
        subscriptions.removeAll()
        for vm in items + total.late + [total, face] as [ComponentVMBase] { vm.dispose() }
        total.rows.dispose()
        return transcript
    }

    private func note(_ text: String) { transcript.append(text) }

    private func step() {
        let item = items[Int.random(in: 0..<3, using: &random)]
        let value = Int.random(in: 0..<8, using: &random)
        switch Int.random(in: 0..<34, using: &random) {
        case 0...2: item.a = value
        case 28: plant()
        case 29: leaf.a = value
        case 30: note("tree \(total.tree.isChildrenMaterialized) \(leaf.twice)")
        case 3...4: item.b = value
        case 5: item.plain = value
        case 6: item.draft.value = value
        case 7:
            _ = try? item.change {
                item.a = value
                note("inside \(item.sum) \(item.stale)")
                scheduler.pass()
                item.b = item.a
                item.a = 0
            }
        case 8: item._notifyPropertyChanged(value % 2 == 0 ? "sum" : "plain")
        case 9: item._raisePropertyChanged("a")
        case 10: _ = try? item.invalidate("stale", "pick")
        case 11: note("can \(item.save.canExecute())")
        case 12: item.save.execute()
        case 13: note("\(item.name) \(item.sum) \(item.stale) \(item.pick) \(item.pair.second)")
        case 14: note("total \(total.total) \(total.savable) \(total.rowsText)")
        case 15: _ = try? (item.isConstructed ? item.destruct() : item.construct())
        case 16: _ = try? total.construct()
        case 17:
            Reactive.activate(face)
            face.shift = value
        case 18: inner.title = value
        case 19: note("face \(face.title) \(face.status)")
        case 20:
            total.rows.add(Item("row\(value)", hub))
            face.model = value
        case 21: item.isBroken = value < 4
        case 22: total.focus = value
        case 23: note("focus \(total.readFocus())")
        case 24: total.late = [Item("late0", hub), Item("late1", hub)]
        case 25:
            _ = try? total.change { for item in total.late { item.a = value } }
        default: scheduler.pass()
        }
    }
}
