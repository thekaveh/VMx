//
// Walks that visit registered members (phase 5, #2145): `walk`,
// `walkExpanded` and `find` visit each node's members after its children or
// aggregate slots, in registration order and depth-first, and skip a member
// that the children already yielded (R11.6, ADR-0236 §2.4). Ports the walk
// cases of the prototype's `members.test.ts`; each test names the rules it
// checks.
//
import Foundation
import XCTest

@testable import VMx

/// An aggregate subclass: Swift aggregates are `open`, so one can have
/// members (R11.6).
private final class Album: AggregateVM1<ComponentVMBase> {
    init(hub: MessageHubProtocol) {
        super.init(
            name: "A", hub: hub, dispatcher: ImmediateDispatcher.shared,
            factory1: {
                ComponentVMBase(name: "S", hub: hub, dispatcher: ImmediateDispatcher.shared)
            })
    }
}

/// An expandable composite, collapsed until expanded.
private final class Folder: CompositeVM<ComponentVMBase>, Expandable {
    var isExpanded = false

    init(_ name: String, hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    func canExpand() -> Bool { !isExpanded }

    func expand() { isExpanded = true }
}

/// An expandable leaf, collapsed.
private final class Sticky: ComponentVM, Expandable {
    var isExpanded: Bool { false }

    func canExpand() -> Bool { true }

    func expand() {}
}

/// A view-model that lists one of its members as a tree child (spec/13 §2).
private final class Panel: ComponentVM, TreeChildrenProviding {
    var listed: [ComponentVMBase] = []

    var treeChildren: [ComponentVMBase] { listed }
}

/// A view-model whose computed logs its name, so the log records the order
/// of an activation's baselines.
private final class Link: ComponentVM {
    let log: ReactiveLog<String>
    @Computed(\Link.valueValue) var value: Int

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var valueValue: Int {
        log.append(name)
        return 0
    }
}

/// Collects an error that a body on another thread found.
private final class ThreadOutcome: @unchecked Sendable {
    var failure: String?
}

final class ReactiveMemberWalkTests: ReactiveTestCase {
    private let hub = MessageHub()

    private func vm(_ name: String) -> ComponentVMBase {
        ComponentVMBase(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private func names(_ vms: [ComponentVMBase]) -> [String] { vms.map(\.name) }

    func testWalkVisitsTheChildrenThenTheMembersDepthFirst() throws {
        // R11.6
        let composite = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared)
        composite.add(vm("X"))
        let first = try composite.member(vm("M1"))
        try first.member(vm("M2"))
        XCTAssertEqual(names(try walk(composite)), ["C", "X", "M1", "M2"])
        try composite.member(vm("M3"))
        XCTAssertEqual(names(try walk(composite)), ["C", "X", "M1", "M2", "M3"])
        XCTAssertEqual(names(try walkExpanded(composite)), ["C", "X", "M1", "M2", "M3"])
    }

    func testALeafYieldsItselfThenItsMembers() throws {
        // R11.6, ADR-0236 §2.4
        let leaf = vm("L")
        let a = try leaf.member(vm("a"))
        try a.member(vm("a1"))
        try leaf.member(vm("b"))
        XCTAssertEqual(names(try walk(leaf)), ["L", "a", "a1", "b"])
    }

    func testAnAggregatesSlotsComeBeforeItsMembers() throws {
        // R11.6
        let album = Album(hub: hub)
        try album.construct()
        try album.member(vm("N"))
        XCTAssertEqual(names(try walk(album)), ["A", "S", "N"])
    }

    func testWalkExpandedYieldsACollapsedNodeAlone() throws {
        // R11.6, EXP-005
        let folder = Folder("F", hub: hub)
        folder.add(vm("child"))
        try folder.member(vm("member"))
        XCTAssertEqual(names(try walkExpanded(folder)), ["F"])
        XCTAssertEqual(names(try walk(folder)), ["F", "child", "member"])
        folder.expand()
        XCTAssertEqual(names(try walkExpanded(folder)), ["F", "child", "member"])

        let note = Sticky(name: "note", hub: hub, dispatcher: ImmediateDispatcher.shared)
        try note.member(vm("hidden"))
        XCTAssertEqual(names(try walkExpanded(note)), ["note"])
        XCTAssertEqual(names(try walk(note)), ["note", "hidden"])
    }

    func testFindReturnsAMemberWithoutVisitingItsMembers() throws {
        // R11.6: the search stops at the first match (spec/13 §3).
        let composite = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared)
        composite.add(vm("X"))
        let first = try composite.member(vm("M1"))
        try first.member(vm("M2"))
        var visited: [String] = []
        let found = try find(composite) { node in
            visited.append(node.name)
            return node.name == "M1"
        }
        XCTAssertTrue(found === first)
        XCTAssertEqual(visited, ["C", "X", "M1"])
        XCTAssertEqual(try find(composite) { $0.name == "M2" }?.name, "M2")
    }

    func testChildrenOfListsTheMembersThatTheWalksVisit() throws {
        // R11.6: the walks read children and members through `childrenOf`
        // (spec/13 §2.1, ADR-0464).
        let panel = Panel(name: "P", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let listed = try panel.member(vm("listed"))
        let other = try panel.member(vm("other"))
        panel.listed = [vm("X"), listed]
        try other.member(vm("nested"))
        XCTAssertEqual(names(try childrenOf(panel)), ["X", "listed", "other"])
        XCTAssertEqual(names(try childrenOf(other)), ["nested"])
        XCTAssertEqual(names(try walk(panel)), ["P", "X", "listed", "other", "nested"])
    }

    func testAViewModelRegisteredOnlyWithOwnMemberIsNotVisited() throws {
        // R11.6: `ownMember` is disposal only.
        let leaf = vm("L")
        let held = leaf.ownMember(vm("held"))
        XCTAssertEqual(names(try walk(leaf)), ["L"])
        try leaf.member(held)
        XCTAssertEqual(names(try walk(leaf)), ["L", "held"])
    }

    func testAMemberDisposedElsewhereIsNotVisited() throws {
        // R11.5, R11.6 (fix round 2)
        let leaf = vm("L")
        let first = try leaf.member(vm("M1"))
        try leaf.member(vm("M2"))
        first.dispose()
        XCTAssertEqual(names(try walk(leaf)), ["L", "M2"])
        let done = vm("done")
        done.dispose()
        try leaf.member(done)
        XCTAssertEqual(
            names(try walk(leaf)), ["L", "M2"], "a disposed view-model registers nothing")
    }

    func testAMemberThatTheChildrenYieldedIsVisitedOnce() throws {
        // R11.6: a member that the children already yielded is skipped.
        let panel = Panel(name: "P", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let left = try panel.member(vm("left"))
        try panel.member(vm("right"))
        panel.listed = [left]
        XCTAssertEqual(names(try walk(panel)), ["P", "left", "right"])
    }

    func testADecoratorIsWalkedWithTheMembersOfItsIdentity() throws {
        // R3.8, R11.6: a decorator's members follow the view-model it wraps.
        let inner = try ComponentVMOf<Int>.builder()
            .name("I")
            .model(0)
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let face = ForwardingComponentVM(inner)
        try face.member(vm("M"))
        let composite = CompositeVM<ComponentVMBase>(
            name: "C", hub: hub, dispatcher: ImmediateDispatcher.shared)
        composite.add(face)
        XCTAssertEqual(names(try walk(composite)), ["C", face.name, "M"])
        XCTAssertEqual(names(try walk(face)), [face.name, "M"])
        XCTAssertEqual(names(try walk(inner)), ["I", "M"])
    }

    func testADeepMemberChainIsWalkedAndActivatedWithoutRecursion() {
        // R11.6, R4.1 step 2, ADR-0247 D3: 10,000 levels on a 512 KiB stack,
        // which a walk or a cascade with one call frame per level overflows.
        let levels = 10_000
        let hub = hub
        let outcome = ThreadOutcome()
        let finished = DispatchSemaphore(value: 0)
        let thread = Thread {
            let log = ReactiveLog<String>()
            let chain = (0..<levels).map { Link("n\($0)", log: log, hub: hub) }
            do {
                // Registered from the bottom, so each owner has no owner yet.
                for depth in (1..<levels).reversed() { try chain[depth - 1].member(chain[depth]) }
                let walked = try walk(chain[0])
                if walked.count != levels || walked.last !== chain[levels - 1] {
                    outcome.failure = "walk visited \(walked.count) nodes"
                }
                if try find(chain[0], where: { $0 === chain[levels - 1] }) == nil {
                    outcome.failure = "find missed the deepest member"
                }
            } catch {
                outcome.failure = "\(error)"
            }
            ReactiveActivation.activate(chain[0])
            let order = log.take()
            if order.count != levels || order.first != "n\(levels - 1)" || order.last != "n0" {
                outcome.failure = "unexpected order of \(order.count) baselines"
            }
            // Disposed deepest first: each one leaves its owner's list
            // (R11.5), so neither the disposal nor the release recurses.
            for link in chain.reversed() { link.dispose() }
            finished.signal()
        }
        thread.stackSize = 512 * 1024
        thread.start()
        XCTAssertEqual(finished.wait(timeout: .now() + hangGuard), .success)
        XCTAssertNil(outcome.failure)
    }
}
