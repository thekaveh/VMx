//
// CompositeReconcileTests.swift — COMP-067..COMP-069, and the edge cases of
// the keyed reconcile that no conformance ID covers.
//
// See spec/06-composite-vm.md §4.5 and ADR-0451.
//
import Combine
import XCTest

@testable import VMx

private struct Item {
    let key: String
    let value: Int
}

private struct RowFailure: Error, Equatable {
    let reason: String
}

/// A child with a key and a value, which records the end of its life.
private final class Row: ComponentVM {
    let key: String
    var value: Int
    var failsConstruct = false
    var failsDestruct = false
    private let log: ReactiveLog<String>

    init(_ item: Item, hub: MessageHub, log: ReactiveLog<String>) {
        key = item.key
        value = item.value
        self.log = log
        super.init(name: item.key, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    override func _onConstruct() throws {
        if failsConstruct { throw RowFailure(reason: "construct \(key)") }
    }

    override func _onDestruct() throws {
        log.append("destruct \(key)")
        if failsDestruct { throw RowFailure(reason: "destruct \(key)") }
    }

    override func _onDispose() { log.append("dispose \(key)") }
}

final class CompositeReconcileTests: XCTestCase {
    private let reset = ["local reset", "hub reset"]
    private let hub = MessageHub()
    private let log = ReactiveLog<String>()
    private var cancellables = Set<AnyCancellable>()
    private var a: Row!
    private var b: Row!
    private var c: Row!
    private var composite: CompositeVM<Row>!

    override func setUpWithError() throws {
        try super.setUpWithError()
        (a, b, c) = (row("a"), row("b"), row("c"))
        composite = CompositeVM(
            name: "palette", hub: hub, dispatcher: ImmediateDispatcher.shared,
            childrenFactory: { [a, b, c] in [a!, b!, c!] }, autoConstructOnAdd: true)
        try composite.construct()
        composite.collectionChanged
            .sink { [log] in log.append("local \($0.action)") }
            .store(in: &cancellables)
        hub.messages
            .sink { [log, unowned composite] message in
                guard message.senderObject === composite else { return }
                if let change = message as? CollectionChangedMessage<ComponentVMBase> {
                    log.append("hub \(change.action)")
                }
                if let change = message as? PropertyChangedMessage {
                    log.append("hub \(change.propertyName)")
                }
            }
            .store(in: &cancellables)
    }

    override func tearDown() {
        cancellables.removeAll()
        composite.dispose()
        (a, b, c, composite) = (nil, nil, nil, nil)
        super.tearDown()
    }

    private func row(_ key: String) -> Row { Row(Item(key: key, value: 0), hub: hub, log: log) }

    private func create(_ item: Item) -> Row {
        log.append("create \(item.key)")
        return Row(item, hub: hub, log: log)
    }

    /// Reconciles `rows` with one item for each letter of `keys`.
    private func reconcile<Rows: VMCollection & ComponentVMBase>(
        _ rows: Rows,
        _ keys: String,
        value: Int = 1,
        childKey: (Row) -> String = { $0.key },
        create: ((Item) throws -> Row)? = nil,
        update: ((Row, Item) throws -> Void)? = nil
    ) throws where Rows.Child == Row {
        _ = log.take()
        try rows.reconcile(
            keys.map { Item(key: String($0), value: value) },
            itemKey: { $0.key },
            childKey: childKey,
            create: create ?? self.create,
            update: update ?? { [log] row, item in
                log.append("update \(row.key)")
                row.value = item.value
            })
    }

    private func names<Rows: VMCollection & ComponentVMBase>(_ rows: Rows) -> String
    where Rows.Child == Row {
        rows.map(\.key).joined()
    }

    private func assertRows(
        _ expected: [Row], file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertTrue(
            composite.snapshot().elementsEqual(expected, by: { $0 === $1 }),
            "the children are \(names(composite))", file: file, line: line)
    }

    private func assertFails<E: Error & Equatable>(
        _ expected: E, file: StaticString = #filePath, line: UInt = #line, _ body: () throws -> Void
    ) {
        XCTAssertThrowsError(try body(), file: file, line: line) {
            XCTAssertEqual($0 as? E, expected, file: file, line: line)
        }
    }

    // ── COMP-067 ────────────────────────────────────────────────────────

    /// COMP-067 — Reconcile adds, updates in place, moves and removes by key, with one Reset
    func testComp067AddsUpdatesMovesAndRemovesWithOneReset() throws {
        try reconcile(composite, "cbd")

        XCTAssertEqual(
            log.take(),
            ["update c", "update b", "create d"] + reset + ["destruct a", "dispose a"])
        XCTAssertEqual(names(composite), "cbd")
        XCTAssertTrue(composite.at(0) === c)
        XCTAssertTrue(composite.at(1) === b)
        XCTAssertEqual([c.value, b.value], [1, 1])
        XCTAssertTrue(composite.snapshot().allSatisfy { $0.status == .constructed })
        XCTAssertEqual(a.status, .disposed)
    }

    /// COMP-067 — updates alone publish nothing
    func testComp067PublishesNothingWhenMembersAndOrderStay() throws {
        try reconcile(composite, "abc", value: 2)

        XCTAssertEqual(log.take(), ["update a", "update b", "update c"])
        assertRows([a, b, c])
        XCTAssertEqual([a.value, b.value, c.value], [2, 2, 2])
    }

    /// COMP-067 — a new order moves the children and ends or starts none
    func testComp067ANewOrderKeepsEveryChild() throws {
        try reconcile(composite, "acb")

        XCTAssertEqual(log.take(), ["update a", "update c", "update b"] + reset)
        assertRows([a, c, b])
    }

    /// COMP-067 — an empty snapshot removes every child, and a second one publishes nothing
    func testComp067AnEmptySnapshotRemovesEveryChildOnce() throws {
        try reconcile(composite, "")
        XCTAssertEqual(
            log.take(),
            reset + [
                "destruct a", "dispose a", "destruct b", "dispose b", "destruct c", "dispose c",
            ])

        try reconcile(composite, "")
        XCTAssertEqual(log.take(), [])
    }

    // ── COMP-068 ────────────────────────────────────────────────────────

    /// COMP-068 — Reconcile keeps Current and disposes removed children after the batch
    func testComp068CurrentSurvivesAMoveAndClearsWithItsChild() throws {
        composite.current = b

        try reconcile(composite, "cba")
        XCTAssertEqual(log.take(), ["update c", "update b", "update a"] + reset)
        XCTAssertTrue(composite.current === b)
        XCTAssertTrue(b.isCurrent)

        try reconcile(composite, "ca")
        XCTAssertEqual(
            log.take(),
            ["hub current", "update c", "update a"] + reset + ["destruct b", "dispose b"])
        XCTAssertNil(composite.current)
    }

    /// COMP-068 — every removed child is disposed, and the first failure is thrown
    func testComp068EveryRemovedChildIsDisposedAndTheFirstFailureIsThrown() throws {
        try a.destruct()
        b.failsDestruct = true

        assertFails(RowFailure(reason: "destruct b")) { try reconcile(composite, "") }

        XCTAssertEqual(
            log.take(),
            reset + ["dispose a", "destruct b", "dispose b", "destruct c", "dispose c"])
        XCTAssertEqual(composite.count, 0)
    }

    /// COMP-068 — a removed child that has an owner again is not disposed
    func testComp068ARemovedChildWithAnOwnerAgainIsNotDisposed() throws {
        try reconcile(composite, "bz", create: { _ in self.a })

        XCTAssertEqual(log.take(), ["update b"] + reset + ["destruct c", "dispose c"])
        assertRows([b, a])
        XCTAssertEqual(a.status, .constructed)
    }

    // ── COMP-069 ────────────────────────────────────────────────────────

    /// COMP-069 — Reconcile refuses duplicate keys and stops at a failure
    func testComp069DuplicateKeysChangeNothing() {
        assertFails(VMCollectionReconcileError.duplicateKey) { try reconcile(composite, "xx") }
        assertFails(VMCollectionReconcileError.duplicateKey) {
            try reconcile(composite, "x", childKey: { _ in "same" })
        }

        XCTAssertEqual(log.take(), [])
        assertRows([a, b, c])
    }

    /// COMP-069 — a failing create keeps the changes so far
    func testComp069AFailingCreateKeepsTheChangesSoFar() {
        assertFails(RowFailure(reason: "create y")) {
            try reconcile(
                composite, "bxyc",
                create: { item in
                    if item.key == "y" { throw RowFailure(reason: "create y") }
                    return self.create(item)
                })
        }

        XCTAssertEqual(
            log.take(), ["update b", "create x"] + reset + ["destruct a", "dispose a"])
        XCTAssertEqual(names(composite), "bxc")
    }

    /// COMP-069 — a created child that the composite refuses stays with the caller
    func testComp069ARefusedChildStaysWithTheCaller() {
        let broken = row("x")
        broken.failsConstruct = true

        XCTAssertThrowsError(try reconcile(composite, "abx", create: { _ in broken })) {
            guard case ContainerOwnershipError.attachmentFailed(let inner) = $0 else {
                return XCTFail("expected the refusal of the insert, got \($0)")
            }
            XCTAssertEqual(inner as? RowFailure, RowFailure(reason: "construct x"))
        }

        XCTAssertEqual(
            log.take(), ["update a", "update b"] + reset + ["destruct c", "dispose c"])
        assertRows([a, b])
        XCTAssertEqual(broken.status, .destructed)
    }

    /// COMP-069 — a nested reconcile is refused before it reads a key
    func testComp069ANestedReconcileIsRefusedBeforeAnyChange() throws {
        var nestedKeys = 0

        try reconcile(
            composite, "abc",
            update: { _, _ in
                self.assertFails(VMCollectionReconcileError.reconcileInProgress) {
                    try self.composite.reconcile(
                        ["z"], itemKey: { $0 },
                        childKey: {
                            nestedKeys += 1
                            return $0.key
                        }, create: { self.row($0) })
                }
            })

        XCTAssertEqual(nestedKeys, 0)
        XCTAssertEqual(log.take(), [])
        assertRows([a, b, c])
    }

    /// COMP-069 — a callback that changes the composite stops the call
    func testComp069AChangeFromACallbackStopsTheCall() {
        assertFails(VMCollectionReconcileError.membershipChanged) {
            try reconcile(
                composite, "abc", update: { _, _ in self.composite.add(self.row("z")) })
        }

        XCTAssertEqual(log.take(), reset)
        XCTAssertEqual(names(composite), "abcz")
    }

    /// COMP-069 — a disposed composite refuses the call and runs no callback
    func testComp069ADisposedCompositeRefusesTheCall() {
        composite.dispose()

        assertFails(VMCollectionReconcileError.disposed) {
            try reconcile(
                composite, "abc",
                childKey: { [log] row in
                    log.append("key \(row.key)")
                    return row.key
                })
        }
        XCTAssertEqual(log.take(), [])
    }

    // ── Edge cases ──────────────────────────────────────────────────────

    private func makeGroup(_ keys: String) throws -> GroupVM<Row> {
        let rows = GroupVM<Row>(name: "rows", hub: hub, dispatcher: ImmediateDispatcher.shared)
        for key in keys { rows.add(row(String(key))) }
        try rows.construct()
        return rows
    }

    private func makeComposite(_ keys: String) throws -> CompositeVM<Row> {
        let rows = CompositeVM<Row>(name: "rows", hub: hub, dispatcher: ImmediateDispatcher.shared)
        for key in keys { rows.add(row(String(key))) }
        try rows.construct()
        return rows
    }

    /// Every ordered selection of `size` letters.
    private func arrangements(_ letters: String, _ size: Int) -> [String] {
        guard size > 0 else { return [""] }
        return letters.flatMap { letter in
            arrangements(letters.filter { $0 != letter }, size - 1).map { "\(letter)\($0)" }
        }
    }

    private func assertEverySnapshot<Rows: VMCollection & ComponentVMBase>(
        _ make: (String) throws -> Rows
    ) throws where Rows.Child == Row {
        for wanted in (0...5).flatMap({ arrangements("abcxy", $0) }) {
            let rows = try make("abc")
            let before = Array(rows)
            var actions: [CollectionChangedAction] = []
            let recording = rows.collectionChanged.sink { actions.append($0.action) }

            try reconcile(rows, wanted)

            XCTAssertEqual(names(rows), wanted)
            for child in before {
                XCTAssertEqual(rows.contains { $0 === child }, wanted.contains(child.key))
                XCTAssertEqual(child.status == .disposed, !wanted.contains(child.key))
            }
            XCTAssertEqual(actions, wanted == "abc" ? [] : [.reset], wanted)
            recording.cancel()
        }
    }

    func testEverySnapshotGivesItsOrderAndKeepsTheChildren() throws {
        try assertEverySnapshot(makeComposite)
        try assertEverySnapshot(makeGroup)
    }

    func testAKeyFunctionThatChangesTheCollectionStopsTheCallFirst() {
        assertFails(VMCollectionReconcileError.membershipChanged) {
            try reconcile(
                composite, "",
                childKey: { row in
                    if row.key == "a" { try? self.composite.move(from: 0, to: 1) }
                    return row.key
                })
        }

        XCTAssertEqual(log.take(), ["local move", "hub move"])
        assertRows([b, a, c])
    }

    func testAKeyThatUpdateChangesCountsInTheNextReconcile() throws {
        var keys: [String: String] = [:]
        func run(_ wanted: [String]) throws {
            try composite.reconcile(
                wanted, itemKey: { $0 }, childKey: { keys[$0.key] ?? $0.key },
                create: { row($0) }, update: { keys[$0.key] = "new \($1)" })
        }

        try run(["a", "b", "c"])
        assertRows([a, b, c])

        keys["b"] = "b"
        try run(["b", "new a"])
        assertRows([b, a])
    }

    func testACallbackThatReplacesAPlacedChildIsFoundAtTheEnd() {
        assertFails(VMCollectionReconcileError.membershipChanged) {
            try reconcile(
                composite, "abc",
                update: { row, _ in
                    if row.key == "c" { self.composite.replace(at: 0, with: self.row("z")) }
                })
        }

        XCTAssertEqual(names(composite), "zbc")
    }

    func testACallbackThatDisposesTheCollectionStopsTheCall() {
        assertFails(VMCollectionReconcileError.disposed) {
            try reconcile(composite, "bxc", update: { _, _ in self.composite.dispose() })
        }

        XCTAssertFalse(log.take().contains("create x"))
        XCTAssertEqual(a.status, .disposed)
    }

    func testAResetSubscriberCanDisposeTheCollectionButNotReconcileIt() throws {
        var refused = 0
        composite.collectionChanged
            .sink { _ in
                self.assertFails(VMCollectionReconcileError.reconcileInProgress) {
                    try self.composite.reconcile(
                        ["a"], itemKey: { $0 }, childKey: { $0.key }, create: { self.row($0) })
                }
                refused += 1
                self.composite.dispose()
            }
            .store(in: &cancellables)

        try reconcile(composite, "cb")

        XCTAssertEqual(refused, 1)
        XCTAssertEqual(composite.status, .disposed)
    }

    func testAChildOfAnotherContainerMovesOver() throws {
        let other = try makeGroup("xy")
        let x = other.at(0)

        try reconcile(composite, "bx", create: { _ in x })

        XCTAssertEqual(names(other), "y")
        assertRows([b, x])
    }

    func testARemovedChildThatACallbackGaveAnOwnerIsNotDisposed() throws {
        let other = try makeGroup("")
        let owner = row("owner")

        try reconcile(
            composite, "c",
            update: { _, _ in
                other.add(self.a)
                owner.ownMember(self.b)
            })

        XCTAssertEqual([a.status, b.status], [.constructed, .constructed])
    }

    func testAnOuterBatchPublishesTheResetWhenItCloses() throws {
        let batch = composite.batchUpdate()

        try reconcile(composite, "cb")
        XCTAssertEqual(log.take(), ["update c", "update b", "destruct a", "dispose a"])
        batch.dispose()

        XCTAssertEqual(log.take(), reset)
    }

    func testADecoratorAndItsCompositeAreOneCollection() throws {
        let decorator = ForwardingCompositeVM<Row>(composite)
        var refusals = 0

        try reconcile(
            decorator, "cab",
            update: { _, _ in
                self.assertFails(VMCollectionReconcileError.reconcileInProgress) {
                    try self.composite.reconcile(
                        [String](), itemKey: { $0 }, childKey: { $0.key },
                        create: { self.row($0) })
                }
                refusals += 1
            })

        XCTAssertEqual(refusals, 3)
        assertRows([c, a, b])
    }

    func testAnotherThreadIsRefusedWhileAReconcileRuns() throws {
        let failure = SharedValue<Error?>(nil)
        let rows = SharedValue(composite!)

        try reconcile(
            composite, "a",
            update: { _, _ in
                let done = DispatchSemaphore(value: 0)
                Thread.detachNewThread {
                    do {
                        try rows.value.reconcile(
                            [String](), itemKey: { $0 }, childKey: { $0.key },
                            create: { _ in throw RowFailure(reason: "create") })
                    } catch {
                        failure.value = error
                    }
                    done.signal()
                }
                XCTAssertEqual(done.wait(timeout: .now() + hangGuard), .success)
            })

        XCTAssertEqual(failure.value as? VMCollectionReconcileError, .reconcileInProgress)
        assertRows([a])
        try reconcile(composite, "")
        XCTAssertEqual(composite.count, 0)
    }

    func testAnUnknownRefusalIsFoundInTheMembers() throws {
        let rows = try PlainRows([row("a")], hub: hub)
        rows.refuses = true

        assertFails(VMCollectionReconcileError.membershipChanged) { try reconcile(rows, "ab") }
        assertFails(VMCollectionReconcileError.membershipChanged) { try reconcile(rows, "") }
        XCTAssertEqual(names(rows), "a")

        rows.refuses = false
        try reconcile(rows, "ba")
        XCTAssertEqual(names(rows), "ba")
    }
}

/// A `VMCollection` that is neither a composite nor a group. Its changes report nothing.
private final class PlainRows: ComponentVM, VMCollection {
    typealias Child = Row
    typealias Element = Row

    var refuses = false
    private var rows: [Row]
    private let changes = PassthroughSubject<CollectionChangedEvent, Never>()

    init(_ rows: [Row], hub: MessageHub) throws {
        self.rows = rows
        super.init(name: "plain", hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    var count: Int { rows.count }
    var collectionChanged: AnyPublisher<CollectionChangedEvent, Never> {
        changes.eraseToAnyPublisher()
    }
    func at(_ index: Int) -> Row { rows[index] }
    func add(_ child: Row) { insert(child, at: count) }
    func insert(_ child: Row, at index: Int) { if !refuses { rows.insert(child, at: index) } }
    func remove(_ child: Row) -> Bool { false }
    func removeAt(_ index: Int) { if !refuses { rows.remove(at: index) } }
    func replace(at index: Int, with child: Row) { rows[index] = child }
    func clear() { rows.removeAll() }
    func move(from fromIndex: Int, to toIndex: Int) throws {
        rows.insert(rows.remove(at: fromIndex), at: toIndex)
    }
    func batchUpdate() -> BatchUpdateHandle { BatchUpdateHandle(endBatch: {}) }
    func makeIterator() -> IndexingIterator<[Row]> { rows.makeIterator() }
}
