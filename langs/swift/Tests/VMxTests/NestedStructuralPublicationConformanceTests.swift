//
// NestedStructuralPublicationConformanceTests.swift — a structural call on a
// container made during its own publication is refused, and a batch Reset
// waits for an open membership transaction (spec/07-group-vm.md §1.1 item 7
// and §5, spec/06-composite-vm.md §4.1 and §4.2; ADR-0264, ADR-0266). A
// failed add still delivers a Reset that waited for it once (ADR-0408).
//
// Claimed IDs: GRP-018, COMP-055, GRP-019, COMP-066.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import Combine
import XCTest

@testable import VMx

/// Records the hub `CollectionChangedMessage`s one container sends, in arrival order.
private final class HubCollectionLog {
    private(set) var messages: [CollectionChangedMessage<ComponentVMBase>] = []

    init(
        hub: MessageHub, from container: ComponentVMBase,
        retaining cancellables: inout Set<AnyCancellable>
    ) {
        hub.messages
            .compactMap { $0 as? CollectionChangedMessage<ComponentVMBase> }
            .filter { $0.senderObject === container }
            .sink { [unowned self] in messages.append($0) }
            .store(in: &cancellables)
    }
}

/// One timeline of a container's local events and hub messages, in delivery order.
private final class DeliveryTimeline {
    private(set) var entries: [String] = []

    init(
        local: AnyPublisher<CollectionChangedEvent, Never>,
        sender container: ComponentVMBase,
        hub: MessageHub,
        retaining cancellables: inout Set<AnyCancellable>
    ) {
        local
            .sink { [unowned self] event in entries.append("local:\(event.action)") }
            .store(in: &cancellables)
        hub.messages
            .compactMap { $0 as? CollectionChangedMessage<ComponentVMBase> }
            .filter { $0.senderObject === container }
            .sink { [unowned self] message in entries.append("hub:\(message.action)") }
            .store(in: &cancellables)
    }
}

/// Applies hub messages to a copy of `start`, in arrival order. A Reset clears
/// the copy, as a container that clears leaves it empty.
private func replay(
    _ messages: [CollectionChangedMessage<ComponentVMBase>],
    onto start: [ComponentVMBase],
    file: StaticString = #filePath,
    line: UInt = #line
) -> [ComponentVMBase] {
    var mirror = start
    for message in messages {
        switch message.action {
        case .add:
            guard (0...mirror.count).contains(message.newIndex) else {
                XCTFail(
                    "add index \(message.newIndex) is outside the mirror", file: file, line: line)
                return mirror
            }
            mirror.insert(message.newItems[0], at: message.newIndex)
        case .remove:
            guard mirror.indices.contains(message.oldIndex) else {
                XCTFail(
                    "remove index \(message.oldIndex) is outside the mirror", file: file, line: line
                )
                return mirror
            }
            mirror.remove(at: message.oldIndex)
        case .move:
            guard mirror.indices.contains(message.oldIndex),
                mirror.indices.contains(message.newIndex)
            else {
                XCTFail("move indices are outside the mirror", file: file, line: line)
                return mirror
            }
            let item = mirror.remove(at: message.oldIndex)
            mirror.insert(item, at: message.newIndex)
        case .reset:
            mirror.removeAll()
        case .replace:
            XCTFail("no scenario in this file replaces an item", file: file, line: line)
            return mirror
        }
    }
    return mirror
}

private func identities(_ children: [ComponentVMBase]) -> [ObjectIdentifier] {
    children.map(ObjectIdentifier.init)
}

/// The failure of a construct hook that fails an add.
private enum DeferredResetTestError: Error {
    case constructFailed
}

/// Checks that `result` is the add failure of a construct hook that threw
/// `DeferredResetTestError.constructFailed`.
private func assertConstructFailure(
    _ result: Result<Void, ContainerOwnershipError>,
    file: StaticString = #filePath,
    line: UInt = #line
) {
    guard case .failure(.attachmentFailed(let inner)) = result else {
        return XCTFail(
            "expected the construct hook's failure, got \(result)", file: file, line: line)
    }
    XCTAssertEqual(
        inner as? DeferredResetTestError, .constructFailed,
        "the add fails with its construct hook's failure", file: file, line: line)
}

final class GroupNestedStructuralPublicationTests: XCTestCase {

    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    private func child(_ hub: MessageHub, _ name: String) -> ComponentVM {
        ComponentVM(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    /// Runs `outer` on a group holding X, Y and W, with a `collectionChanged`
    /// subscriber that calls `remove(W)` on the first event. Checks the refusal,
    /// the unchanged membership, and the hub stream of the outer change only.
    private func assertNestedRemoveIsRefused(
        outer: (GroupVM<ComponentVMBase>, [ComponentVMBase]) throws -> Void,
        expecting action: CollectionChangedAction,
        finalOrder: [Int],
        file: StaticString = #filePath,
        line: UInt = #line
    ) throws {
        let hub = MessageHub()
        let g = GroupVM<ComponentVMBase>(
            name: "g", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let children: [ComponentVMBase] = [child(hub, "x"), child(hub, "y"), child(hub, "w")]
        for item in children { g.add(item) }
        let w = children[2]
        let before = g.snapshot()
        let hubLog = HubCollectionLog(hub: hub, from: g, retaining: &cancellables)
        var refusals: [Bool] = []
        g.collectionChanged
            .sink { _ in
                if refusals.isEmpty { refusals.append(g.remove(w)) }
            }
            .store(in: &cancellables)

        try outer(g, children)

        XCTAssertEqual(refusals, [false], "the nested Remove is refused", file: file, line: line)
        XCTAssertEqual(
            identities(g.snapshot()),
            finalOrder.map { ObjectIdentifier(children[$0]) },
            "the refused Remove changes nothing; only the outer change applies",
            file: file,
            line: line
        )
        XCTAssertEqual(
            hubLog.messages.map(\.action), [action], "the hub gets the outer message only",
            file: file, line: line)
        XCTAssertEqual(
            identities(replay(hubLog.messages, onto: before)),
            identities(g.snapshot()),
            "a mirror that applies the hub messages in arrival order ends equal to the group",
            file: file,
            line: line
        )
    }

    /// GRP-018 — a nested Remove during a group's Remove publication is refused, and the hub sees only the outer change.
    func testGrp018NestedRemoveDuringRemoveIsRefused() throws {
        try assertNestedRemoveIsRefused(
            outer: { g, children in XCTAssertTrue(g.remove(children[0])) },
            expecting: .remove,
            finalOrder: [1, 2]
        )
    }

    /// GRP-018 — a nested Remove during a group's RemoveAt publication is refused, and the hub sees only the outer change.
    func testGrp018NestedRemoveDuringRemoveAtIsRefused() throws {
        try assertNestedRemoveIsRefused(
            outer: { g, _ in g.removeAt(0) },
            expecting: .remove,
            finalOrder: [1, 2]
        )
    }

    /// GRP-018 — a nested Remove during a group's Clear publication is refused, and the hub sees only the outer change.
    func testGrp018NestedRemoveDuringClearIsRefused() throws {
        try assertNestedRemoveIsRefused(
            outer: { g, _ in g.clear() },
            expecting: .reset,
            finalOrder: []
        )
    }

    /// GRP-018 — a nested Remove during a group's Move publication is refused, and the hub sees only the outer change.
    func testGrp018NestedRemoveDuringMoveIsRefused() throws {
        try assertNestedRemoveIsRefused(
            outer: { g, _ in try g.move(from: 0, to: 2) },
            expecting: .move,
            finalOrder: [1, 2, 0]
        )
    }

    /// GRP-018 — a batch Reset raised with no transaction open is published under one, so a nested Remove from its subscriber is refused.
    func testGrp018BatchResetPublishesUnderTheTransactionWhenNoneIsOpen() throws {
        let hub = MessageHub()
        let g = GroupVM<ComponentVMBase>(
            name: "g",
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true
        )
        let x = child(hub, "x")
        let y = child(hub, "y")
        let w = child(hub, "w")
        for item in [x, y, w] { g.add(item) }
        try g.construct()
        let timeline = DeliveryTimeline(
            local: g.collectionChanged,
            sender: g,
            hub: hub,
            retaining: &cancellables
        )
        let batch = g.batchUpdate()
        // One Move inside the batch: its own event is suppressed until the batch ends.
        try g.move(from: 0, to: 2)
        var refusals: [Bool] = []
        g.collectionChanged
            .sink { event in
                if event.action == .reset { refusals.append(g.remove(w)) }
            }
            .store(in: &cancellables)

        batch.dispose()

        XCTAssertEqual(refusals, [false], "the nested Remove from the Reset subscriber is refused")
        XCTAssertEqual(
            timeline.entries,
            ["local:reset", "hub:reset"],
            "the Reset and its hub message are published under the transaction, in order"
        )
        XCTAssertEqual(
            identities(g.snapshot()),
            [y, w, x].map(ObjectIdentifier.init),
            "the batch's Move applies, and the refused Remove changes nothing"
        )
    }

    /// GRP-018 — a batch Reset whose batch ends inside an add's transaction is published after that add's publication, and after its hub message.
    func testGrp018BatchResetWaitsForTheAddTransaction() throws {
        let hub = MessageHub()
        let g = GroupVM<ComponentVMBase>(
            name: "g",
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true
        )
        let x = child(hub, "x")
        let y = child(hub, "y")
        let w = child(hub, "w")
        for item in [x, y, w] { g.add(item) }
        try g.construct()
        let timeline = DeliveryTimeline(
            local: g.collectionChanged,
            sender: g,
            hub: hub,
            retaining: &cancellables
        )
        let batch = g.batchUpdate()
        // One Move inside the batch: its own event is suppressed until the batch ends.
        try g.move(from: 0, to: 2)
        var refusals: [Bool] = []
        g.collectionChanged
            .sink { event in
                if event.action == .reset { refusals.append(g.remove(w)) }
            }
            .store(in: &cancellables)
        // Constructing V runs inside the add's membership transaction, before the add
        // publishes. Ending the batch there defers its Reset to that transaction's end.
        let v = ComponentVM(
            name: "v", hub: hub, dispatcher: ImmediateDispatcher.shared,
            onConstruct: {
                batch.dispose()
            })

        g.add(v)

        XCTAssertEqual(
            timeline.entries,
            ["local:add", "hub:add", "local:reset", "hub:reset"],
            "the Reset and its hub message follow the add's publication and its hub message"
        )
        XCTAssertEqual(refusals, [false], "the nested Remove from the Reset subscriber is refused")
        XCTAssertEqual(g.count, 4)
    }

    /// GRP-019 — a batch Reset that waited for a failed add's transaction is delivered once, and the add reports its own failure.
    func testGrp019FailedAddDeliversTheDeferredResetOnce() throws {
        let hub = MessageHub()
        let g = GroupVM<ComponentVMBase>(
            name: "g",
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true
        )
        let x = child(hub, "x")
        let y = child(hub, "y")
        for item in [x, y] { g.add(item) }
        try g.construct()
        let timeline = DeliveryTimeline(
            local: g.collectionChanged,
            sender: g,
            hub: hub,
            retaining: &cancellables
        )
        let batch = g.batchUpdate()
        // One Move inside the batch: its own event is suppressed until the batch ends.
        try g.move(from: 0, to: 1)
        // V's construct hook ends the batch inside the add's transaction, so the
        // Reset waits for that transaction, and then fails the add.
        let v = ComponentVM(
            name: "v", hub: hub, dispatcher: ImmediateDispatcher.shared,
            onConstruct: {
                batch.dispose()
                throw DeferredResetTestError.constructFailed
            })

        let result = g.addResult(v)

        assertConstructFailure(result)
        XCTAssertEqual(
            timeline.entries,
            ["local:reset", "hub:reset"],
            "the failed add publishes nothing, and the deferred Reset is delivered once"
        )
        XCTAssertEqual(
            identities(g.snapshot()),
            [y, x].map(ObjectIdentifier.init),
            "the batch's Move applies, and the failed add leaves V out"
        )
    }
}

final class CompositeNestedStructuralPublicationTests: XCTestCase {

    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    private func child(_ hub: MessageHub, _ name: String) -> ComponentVM {
        ComponentVM(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    /// COMP-055 — a nested Remove during a composite's Move publication is refused, and the hub sees only the outer change.
    func testComp055NestedRemoveDuringMoveIsRefused() throws {
        let hub = MessageHub()
        let p = CompositeVM<ComponentVMBase>(
            name: "p", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let x = child(hub, "x")
        let y = child(hub, "y")
        let w = child(hub, "w")
        for item in [x, y, w] { p.add(item) }
        let before = p.snapshot()
        let hubLog = HubCollectionLog(hub: hub, from: p, retaining: &cancellables)
        var refusals: [Bool] = []
        p.collectionChanged
            .sink { _ in
                if refusals.isEmpty { refusals.append(p.remove(w)) }
            }
            .store(in: &cancellables)

        try p.move(from: 0, to: 2)

        XCTAssertEqual(refusals, [false], "the nested Remove is refused")
        XCTAssertEqual(
            identities(p.snapshot()),
            [y, w, x].map(ObjectIdentifier.init),
            "the refused Remove changes nothing; only the outer Move applies"
        )
        XCTAssertEqual(hubLog.messages.map(\.action), [.move], "the hub gets the Move message only")
        XCTAssertEqual(
            identities(replay(hubLog.messages, onto: before)),
            identities(p.snapshot()),
            "a mirror that applies the hub messages in arrival order ends equal to the composite"
        )
    }

    /// COMP-055 — a batch Reset raised with no transaction open is published under one, so a nested Remove from its subscriber is refused.
    func testComp055BatchResetPublishesUnderTheTransactionWhenNoneIsOpen() throws {
        let hub = MessageHub()
        let p = CompositeVM<ComponentVMBase>(
            name: "p",
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true
        )
        let x = child(hub, "x")
        let y = child(hub, "y")
        let w = child(hub, "w")
        for item in [x, y, w] { p.add(item) }
        try p.construct()
        let timeline = DeliveryTimeline(
            local: p.collectionChanged,
            sender: p,
            hub: hub,
            retaining: &cancellables
        )
        let batch = p.batchUpdate()
        // One Move inside the batch: its own event is suppressed until the batch ends.
        try p.move(from: 0, to: 2)
        var refusals: [Bool] = []
        p.collectionChanged
            .sink { event in
                if event.action == .reset { refusals.append(p.remove(w)) }
            }
            .store(in: &cancellables)

        batch.dispose()

        XCTAssertEqual(refusals, [false], "the nested Remove from the Reset subscriber is refused")
        XCTAssertEqual(
            timeline.entries,
            ["local:reset", "hub:reset"],
            "the Reset and its hub message are published under the transaction, in order"
        )
        XCTAssertEqual(
            identities(p.snapshot()),
            [y, w, x].map(ObjectIdentifier.init),
            "the batch's Move applies, and the refused Remove changes nothing"
        )
    }

    /// COMP-055 — a batch Reset whose batch ends inside an add's transaction is published after that add's publication, and after its hub message.
    func testComp055BatchResetWaitsForTheAddTransaction() throws {
        let hub = MessageHub()
        let p = CompositeVM<ComponentVMBase>(
            name: "p",
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true
        )
        let x = child(hub, "x")
        let y = child(hub, "y")
        let w = child(hub, "w")
        for item in [x, y, w] { p.add(item) }
        try p.construct()
        let timeline = DeliveryTimeline(
            local: p.collectionChanged,
            sender: p,
            hub: hub,
            retaining: &cancellables
        )
        let batch = p.batchUpdate()
        // One Move inside the batch: its own event is suppressed until the batch ends.
        try p.move(from: 0, to: 2)
        var refusals: [Bool] = []
        p.collectionChanged
            .sink { event in
                if event.action == .reset { refusals.append(p.remove(w)) }
            }
            .store(in: &cancellables)
        // Constructing V runs inside the add's membership transaction, before the add
        // publishes. Ending the batch there defers its Reset to that transaction's end.
        let v = ComponentVM(
            name: "v", hub: hub, dispatcher: ImmediateDispatcher.shared,
            onConstruct: {
                batch.dispose()
            })

        p.add(v)

        XCTAssertEqual(
            timeline.entries,
            ["local:add", "hub:add", "local:reset", "hub:reset"],
            "the Reset and its hub message follow the add's publication and its hub message"
        )
        XCTAssertEqual(refusals, [false], "the nested Remove from the Reset subscriber is refused")
        XCTAssertEqual(p.count, 4)
    }

    /// COMP-066 — a batch Reset that waited for a failed add's transaction is delivered once, and the add reports its own failure.
    func testComp066FailedAddDeliversTheDeferredResetOnce() throws {
        let hub = MessageHub()
        let p = CompositeVM<ComponentVMBase>(
            name: "p",
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            autoConstructOnAdd: true
        )
        let x = child(hub, "x")
        let y = child(hub, "y")
        for item in [x, y] { p.add(item) }
        try p.construct()
        let timeline = DeliveryTimeline(
            local: p.collectionChanged,
            sender: p,
            hub: hub,
            retaining: &cancellables
        )
        let batch = p.batchUpdate()
        // One Move inside the batch: its own event is suppressed until the batch ends.
        try p.move(from: 0, to: 1)
        // V's construct hook ends the batch inside the add's transaction, so the
        // Reset waits for that transaction, and then fails the add.
        let v = ComponentVM(
            name: "v", hub: hub, dispatcher: ImmediateDispatcher.shared,
            onConstruct: {
                batch.dispose()
                throw DeferredResetTestError.constructFailed
            })

        let result = p.addResult(v)

        assertConstructFailure(result)
        XCTAssertEqual(
            timeline.entries,
            ["local:reset", "hub:reset"],
            "the failed add publishes nothing, and the deferred Reset is delivered once"
        )
        XCTAssertEqual(
            identities(p.snapshot()),
            [y, x].map(ObjectIdentifier.init),
            "the batch's Move applies, and the failed add leaves V out"
        )
    }
}
