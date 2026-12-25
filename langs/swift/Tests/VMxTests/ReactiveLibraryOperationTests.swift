//
// Library operations and deliveries of the view-model classes (phase 3a,
// #2130): a library operation runs untracked and is refused inside an
// evaluation frame before it changes anything (R5.7, R16.7), and a delivery
// runs untracked (R5.8). Ports `fix-r1` "R5.7 and R5.8 library operations and
// deliveries run untracked". Native tracking is on in each test
// (`ReactiveNativeTestCase`).
//
// An operation that cannot throw traps inside an evaluation frame (§4.5), so
// XCTest cannot run it there: `Reactive.writeRefusal(_:)`, which every
// operation consults, stands for them.
//
import Combine
import Foundation
import XCTest

@testable import VMx

private let immediate = ImmediateDispatcher.shared

/// fix-r1 R5.7: a computed that constructs another view-model and catches
/// the error.
private final class Meddler: ComponentVM {
    let other: ComponentVM
    private(set) var caught: [ReactiveError] = []
    @Computed(\Meddler.meddleValue) var meddle: Bool

    init(_ name: String, other: ComponentVM, hub: MessageHubProtocol) {
        self.other = other
        super.init(name: name, hub: hub, dispatcher: immediate)
    }

    private var meddleValue: Bool {
        do {
            try other.construct()
        } catch let error as ReactiveError {
            caught.append(error)
        } catch {}
        return true
    }

    func readMeddle() throws -> Bool {
        try Reactive.read(\Meddler._meddle, on: self)
    }
}

/// A view-model that notifies its `count` by hand.
private final class Legacy: ComponentVM {
    private(set) var count = 0

    func bump() {
        count += 1
        _notifyPropertyChanged("count")
    }
}

/// A tree node of the hierarchical cases.
private final class Node: HierarchicalVM<String, Node> {
    init(_ name: String, hub: MessageHubProtocol) {
        super.init(
            model: name, childrenFactory: { _ in [] }, hub: hub, dispatcher: immediate, name: name)
    }
}

final class ReactiveLibraryOperationTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    // ── Refusals (R5.7, R16.7) ──────────────────────────────────────────

    func testALibraryMutationInsideAComputedThrowsBeforeItChangesAnything() throws {
        // fix-r1 R5.7, R16.7: `try other.construct()` in place of
        // `expansion.expand()`, caught in the computed.
        let other = keep(ComponentVM(name: "other", hub: hub, dispatcher: immediate))
        let meddler = keep(Meddler("meddler", other: other, hub: hub))
        Reactive.activate(meddler)

        XCTAssertThrowsError(try meddler.readMeddle()) { error in
            guard case .write = error as? ReactiveError else {
                return XCTFail("expected ReactiveError.write, got \(error)")
            }
        }
        XCTAssertEqual(other.status, .destructed)
        XCTAssertFalse(meddler.caught.isEmpty)
        for error in meddler.caught {
            guard case .write = error else { return XCTFail("expected .write, got \(error)") }
        }
    }

    func testEveryThrowingLibraryOperationInsideAComputedThrowsAndChangesNothing() throws {
        // R5.7, R16.7
        let vm = keep(ComponentVM(name: "vm", hub: hub, dispatcher: immediate))
        let constructed = keep(ComponentVM(name: "constructed", hub: hub, dispatcher: immediate))
        try constructed.construct()
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        let a = ComponentVM(name: "a", hub: hub, dispatcher: immediate)
        let b = ComponentVM(name: "b", hub: hub, dispatcher: immediate)
        list.add(a)
        list.add(b)
        try list.construct()
        try list.selectComponent(a)
        let group = keep(GroupVM<ComponentVM>(name: "group", hub: hub, dispatcher: immediate))
        group.add(ComponentVM(name: "g1", hub: hub, dispatcher: immediate))
        group.add(ComponentVM(name: "g2", hub: hub, dispatcher: immediate))
        let pages = keep(
            KeyedCompositeVM<String, ComponentVM>(name: "pages", hub: hub, dispatcher: immediate))
        let page = try pages.open("a") { ComponentVM(name: $0, hub: hub, dispatcher: immediate) }
        let root = keep(Node("root", hub: hub))
        let child = keep(Node("child", hub: hub))
        func reconcile<Rows: VMCollection & ComponentVMBase>(_ rows: Rows, _ key: String) throws
        where Rows.Child == ComponentVM {
            try rows.reconcile([key], itemKey: { $0 }, childKey: \.name, create: { _ in a })
        }
        let operations: [(String, () throws -> Void)] = [
            ("construct", { try vm.construct() }),
            ("destruct", { try constructed.destruct() }),
            ("reconstruct", { try constructed.reconstruct() }),
            ("selectComponent", { try list.selectComponent(b) }),
            ("deselectComponent", { try list.deselectComponent(a) }),
            ("setCurrent", { try list.setCurrent(nil) }),
            ("composite move", { try list.move(from: 0, to: 1) }),
            ("group move", { try group.move(from: 0, to: 1) }),
            ("composite reconcile", { try reconcile(list, "b") }),
            ("group reconcile", { try reconcile(group, "g2") }),
            ("keyed open", { try pages.open("b", create: { _ in fatalError("create ran") }) }),
            ("keyed close", { try pages.close("a") }),
            ("reparentChild", { try root.reparentChild(child) }),
        ]
        let outcomes = ReactiveLog<String>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let probe = watcher.computed("probe") { () -> Int in
            for (name, operation) in operations {
                do {
                    try operation()
                    outcomes.append("\(name): ran")
                } catch ReactiveError.write {
                    outcomes.append("\(name): refused")
                } catch {
                    outcomes.append("\(name): \(error)")
                }
            }
            return 0
        }
        let log = reactiveMessageLog(hub)

        watcher.activate()
        XCTAssertEqual(outcomes.take(), operations.map { "\($0.0): refused" })
        XCTAssertThrowsError(try probe.readThrowing(), "the computed is in error state")
        XCTAssertEqual(log.take(), [], "nothing was published")
        XCTAssertEqual(vm.status, .destructed)
        XCTAssertEqual(constructed.status, .constructed)
        XCTAssertIdentical(list.current, a)
        XCTAssertEqual(list.snapshot().map(\.name), ["a", "b"])
        XCTAssertEqual(group.snapshot().map(\.name), ["g1", "g2"])
        XCTAssertIdentical(pages.current, page)
        XCTAssertEqual(pages.count, 1)
        XCTAssertNil(child.parent)
    }

    func testWriteRefusalReturnsAWriteErrorInsideAComputedAndNilOutside() throws {
        // R5.7, R16.7: the check every library operation makes, also the ones
        // that trap.
        XCTAssertNil(Reactive.writeRefusal("an operation"))
        let refusals = ReactiveLog<ReactiveError?>()
        let watcher = ReactiveTestVM("w", hub: hub)
        let probe = watcher.computed("probe") { () -> Int in
            refusals.append(Reactive.writeRefusal("an operation"))
            return 0
        }
        watcher.activate()

        let refusal = try XCTUnwrap(refusals.take().first ?? nil)
        guard case .write(let text) = refusal else {
            return XCTFail("expected ReactiveError.write, got \(refusal)")
        }
        XCTAssertTrue(text.hasPrefix("an operation inside an evaluation frame"), text)
        XCTAssertThrowsError(try probe.readThrowing(), "the refusal fails the frame (R16.7)")
        XCTAssertNil(Reactive.writeRefusal("an operation"))
    }

    // ── Untracked operations and deliveries (R5.7, R5.8) ────────────────

    func testAnObserversReadsDuringADeliveryAddNoDependencyToTheCausingComputed() throws {
        // fix-r1 R5.8, R16.7: a computed that calls another view-model's
        // helper; the hub observer of that send reads state.
        let other = ReactiveTestVM("other", hub: hub)
        let x = other.state("x", 0)
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let reads = ReactiveLog<Int>()
        reads.keep(
            hub.messages.sink { message in
                guard message.senderObject === legacy else { return }
                reads.append(x.read())
            })
        let host = ReactiveTestVM("host", hub: hub)
        let go = host.state("go", 0)
        let evaluations = ReactiveLog<Int>()
        let value = host.computed("value") { () -> Int in
            let current = go.read()
            evaluations.append(current)
            legacy.bump()
            return current
        }
        host.activate()
        XCTAssertEqual(evaluations.take(), [0])
        XCTAssertEqual(reads.take(), [0], "the publication was delivered")

        try x.write(1)
        XCTAssertEqual(evaluations.take(), [], "the observer's read is not the computed's")
        try go.write(1)
        XCTAssertEqual(evaluations.take(), [1])
        XCTAssertEqual(value.peek(), 1)
    }

    func testAHubSendFromARunAddsTheObserversReadsToNoFrame() throws {
        // R5.8: a hub delivery runs untracked, also for a direct `hub.send`.
        let hub = hub
        let other = ReactiveTestVM("other", hub: hub)
        let x = other.state("x", 0)
        let sender = keep(ComponentVM(name: "sender", hub: hub, dispatcher: immediate))
        let reads = ReactiveLog<Int>()
        reads.keep(
            hub.messages.sink { message in
                guard message.senderObject === sender else { return }
                reads.append(x.read())
            })
        let host = ReactiveTestVM("host", hub: hub)
        let runs = ReactiveLog<Int>()
        let effect = host.effectFrame {
            runs.append(1)
            hub.send(
                PropertyChangedMessage(sender: sender, senderName: "sender", propertyName: "ping"))
        }
        effect.start()
        XCTAssertEqual(runs.take(), [1])
        XCTAssertEqual(reads.take(), [0])

        try x.write(1)
        XCTAssertEqual(runs.take(), [], "the observer's read is not the run's")
    }

    func testALibraryOperationThatAReactionRunsAddsNoDependencyToIt() throws {
        // R5.7: the selection reads the child's status, and the activation
        // reads the composite's children, inside the operation only.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        let a = ComponentVM(name: "a", hub: hub, dispatcher: immediate)
        list.add(a)
        try list.construct()
        // Not activated yet: the effect's activation walks its children.
        let pending = keep(
            CompositeVM<ComponentVM>(name: "pending", hub: hub, dispatcher: immediate))
        pending.add(ComponentVM(name: "p1", hub: hub, dispatcher: immediate))
        let host = ReactiveTestVM("host", hub: hub)
        let runs = ReactiveLog<Int>()
        let effect = host.effectFrame {
            runs.append(1)
            try? list.selectComponent(a)
            Reactive.activate(pending)
        }
        effect.start()
        XCTAssertEqual(runs.take(), [1])
        XCTAssertIdentical(list.current, a)
        XCTAssertTrue(pending._reactiveActivated)

        try a.destruct()
        pending.add(ComponentVM(name: "p2", hub: hub, dispatcher: immediate))
        XCTAssertEqual(runs.take(), [], "the run read no native node")
    }
}
