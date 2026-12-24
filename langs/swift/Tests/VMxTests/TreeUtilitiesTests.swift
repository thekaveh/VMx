//
// Tree-utilities conformance tests — UTIL-001..003 and UTIL-005..007
// (spec/13-tree-utilities.md).
// Ports langs/typescript/tests/conformance/treeUtilities.test.ts.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

private final class PathNode: HierarchicalVM<String, PathNode> {}

/// A view-model that is not a container and lists its children through
/// `TreeChildrenProviding` (spec/13 §2, ADR-0402).
private final class Panel: ComponentVMBase, TreeChildrenProviding {
    private let kids: [ComponentVMBase]

    init(_ name: String, _ kids: [ComponentVMBase]) {
        self.kids = kids
        super.init(name: name, hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    var treeChildren: [ComponentVMBase] { kids }
}

private struct HookFailure: Error {}

/// A `TreeChildrenProviding` view-model whose hook throws.
private final class FailingPanel: ComponentVMBase, TreeChildrenProviding {
    init() {
        super.init(name: "failing", hub: NullMessageHub.shared, dispatcher: NullDispatcher.shared)
    }

    var treeChildren: [ComponentVMBase] {
        get throws { throw HookFailure() }
    }
}

final class TreeUtilitiesTests: XCTestCase {

    private func makeLeaf(_ name: String) -> ComponentVM {
        try! ComponentVM.builder().name(name).withNullServices().build()
    }

    /// UTIL-001 — walk yields root then all descendants in DFS pre-order.
    func testUtil001DfsPreOrder() throws {
        let leaf1 = makeLeaf("leaf1")
        let leaf2 = makeLeaf("leaf2")
        let leaf3 = makeLeaf("leaf3")

        // inner has leaf1 and leaf2 as children.
        let inner = try CompositeVM<ComponentVM>.builder()
            .name("inner").withNullServices()
            .children { [leaf1, leaf2] }
            .build()
        try inner.construct()

        // root has inner (CompositeVM) and leaf3 as children. Because inner is
        // CompositeVM<ComponentVM> (not ComponentVM), root must be typed as
        // CompositeVM<ComponentVMBase> to accept heterogeneous children.
        let root = try CompositeVM<ComponentVMBase>.builder()
            .name("root").withNullServices()
            .children { [inner as ComponentVMBase, leaf3] }
            .build()
        try root.construct()  // cascades to inner (no-op) and leaf3

        // DFS pre-order: root → inner → leaf1 → leaf2 → leaf3
        XCTAssertEqual(try walk(root).map(\.name), ["root", "inner", "leaf1", "leaf2", "leaf3"])
    }

    /// UTIL-002 — walk skips nil aggregate slots; only populated components appear.
    /// Uses AggregateVM3 so multiple slots are exercised. Swift aggregate slots
    /// are `private(set)` (like the TS flavor), so a single null *middle* slot
    /// can't be forced from a test; the pre-construct all-null state exercises the
    /// same declaration-order null-filter the catalog scenario targets.
    func testUtil002AggregateNilSlotsSkipped() throws {
        let c1 = makeLeaf("c1")
        let c2 = makeLeaf("c2")
        let c3 = makeLeaf("c3")
        let agg = try AggregateVM3<ComponentVM, ComponentVM, ComponentVM>.builder()
            .name("agg").withNullServices()
            .component1 { c1 }.component2 { c2 }.component3 { c3 }
            .build()

        // Before construct: all three slots are nil — walk yields only the root.
        XCTAssertEqual(try walk(agg).map(\.name), ["agg"])

        // After construct: every populated slot appears in declaration order.
        try agg.construct()
        XCTAssertEqual(try walk(agg).map(\.name), ["agg", "c1", "c2", "c3"])
    }

    /// UTIL-002 — an AggregateVM6's sixth slot is reachable by walk (parity with
    /// C#/Python/TS, each of which carries this AggregateVM6 reachability guard).
    func testUtil002AggregateVM6SlotSixReachable() throws {
        let leaves = (1...6).map { makeLeaf("c\($0)") }
        let agg = try AggregateVM6<
            ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM
        >.builder()
            .name("agg6").withNullServices()
            .component1 { leaves[0] }.component2 { leaves[1] }.component3 { leaves[2] }
            .component4 { leaves[3] }.component5 { leaves[4] }.component6 { leaves[5] }
            .build()
        try agg.construct()
        XCTAssertEqual(try walk(agg).map(\.name), ["agg6", "c1", "c2", "c3", "c4", "c5", "c6"])
    }

    /// UTIL-003 — find returns the first matching node and short-circuits.
    func testUtil003FindShortCircuits() throws {
        let c1 = makeLeaf("c1")
        let c2 = makeLeaf("c2")
        let c3 = makeLeaf("c3")

        // agg (AggregateVM2) has c1 and c2 as component slots.
        let agg = try AggregateVM2<ComponentVM, ComponentVM>.builder()
            .name("agg").withNullServices()
            .component1 { c1 }
            .component2 { c2 }
            .build()
        try agg.construct()  // populates component1 = c1, component2 = c2

        // root has agg (AggregateVM2) and c3 as children; uses ComponentVMBase
        // child type to accommodate heterogeneous children.
        let root = try CompositeVM<ComponentVMBase>.builder()
            .name("root").withNullServices()
            .children { [agg as ComponentVMBase, c3] }
            .build()
        try root.construct()  // cascades to agg (no-op) and c3

        // find visits in DFS pre-order: root, agg, c1, c2 — then stops.
        var visited: [String] = []
        let result = try find(root) { node in
            visited.append(node.name)
            return node.name == "c2"
        }

        XCTAssertTrue(result === c2, "find must return the exact c2 instance")
        // Short-circuit: predicate stops after visiting "c2"; "c3" is never checked.
        XCTAssertEqual(visited.last, "c2")
        XCTAssertFalse(visited.contains("c3"), "c3 must not be visited after c2 matched")

        // When nothing matches, nil is returned and all nodes are visited.
        let missing = try find(root) { $0.name == "ghost" }
        XCTAssertNil(missing)
    }

    /// UTIL-005 — walk yields a node once per path that reaches it, in
    /// pre-order, and find returns the first match (spec/13 §2, ADR-0401).
    func testUtil005WalkYieldsANodeOncePerPath() throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let n = PathNode(
            model: "n", childrenFactory: { _ in [] }, hub: hub, dispatcher: dispatcher, name: "n")
        let root = PathNode(
            model: "root", childrenFactory: { _ in [n] }, hub: hub, dispatcher: dispatcher,
            name: "root")
        _ = root.children
        _ = n.children
        let favorites = CompositeVM<PathNode>(name: "favorites", hub: hub, dispatcher: dispatcher)
        favorites.add(n)
        let app = CompositeVM<ComponentVMBase>(name: "app", hub: hub, dispatcher: dispatcher)
        app.add(root)
        app.add(favorites)

        XCTAssertEqual(try walk(app).map(\.name), ["app", "root", "n", "favorites", "n"])
        let found = try find(app) { $0 === n }
        XCTAssertTrue(found === n)
    }

    /// UTIL-006 — A view-model contributes children through its tree-children hook
    /// (`TreeChildrenProviding`), and a view-model without one is a leaf
    /// (spec/13 §2, ADR-0402).
    func testUtil006TreeChildrenHook() throws {
        let b = makeLeaf("B")
        let c = makeLeaf("C")
        let a = Panel("A", [c])
        let panel = Panel("Panel", [a, b])
        let d = makeLeaf("D")

        XCTAssertEqual(try walk(panel).map(\.name), ["Panel", "A", "C", "B"])
        let found = try find(panel) { $0.name == "C" }
        XCTAssertTrue(found === c)
        XCTAssertEqual(try walkExpanded(panel).map(\.name), ["Panel", "A", "C", "B"])
        XCTAssertEqual(try walk(d).map(\.name), ["D"])
    }

    /// An error thrown by a `TreeChildrenProviding` hook propagates from each walk
    /// (spec/13 §2, ADR-0212).
    func testTreeChildrenHookErrorPropagates() {
        let root = FailingPanel()
        XCTAssertThrowsError(try walk(root)) { XCTAssertTrue($0 is HookFailure) }
        XCTAssertThrowsError(try walkExpanded(root)) { XCTAssertTrue($0 is HookFailure) }
        XCTAssertThrowsError(try find(root) { _ in false }) { XCTAssertTrue($0 is HookFailure) }
        XCTAssertThrowsError(try childrenOf(root)) { XCTAssertTrue($0 is HookFailure) }
    }

    /// UTIL-007 — childrenOf lists the children that walk visits, for each kind
    /// of node, and walk is its pre-order closure (spec/13 §2.1, ADR-0464).
    func testUtil007ChildrenOfListsTheChildrenThatWalkVisits() throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        func pathNode(_ name: String, _ children: @escaping () -> [PathNode]) -> PathNode {
            PathNode(
                model: name, childrenFactory: { _ in children() }, hub: hub,
                dispatcher: dispatcher, name: name)
        }
        let a = makeLeaf("a")
        let (g1, g2) = (makeLeaf("g1"), makeLeaf("g2"))
        let (s1, s2, s3) = (makeLeaf("s1"), makeLeaf("s2"), makeLeaf("s3"))
        let group = try GroupVM<ComponentVM>.builder()
            .name("group").withNullServices()
            .children { [g1, g2] }
            .build()
        let agg = try AggregateVM3<ComponentVM, ComponentVM, ComponentVM>.builder()
            .name("agg").withNullServices()
            .component1 { s1 }.component2 { s2 }.component3 { s3 }
            .build()
        let c = pathNode("c") { [] }
        let t = pathNode("t") { [c] }
        let panel = Panel("panel", [makeLeaf("p")])
        let children: [ComponentVMBase] = [a, group, agg, t, panel]
        let root = try CompositeVM<ComponentVMBase>.builder()
            .name("root").withNullServices()
            .children { children }
            .build()

        XCTAssertTrue(try childrenOf(agg).isEmpty, "not constructed: every slot is empty")
        try root.construct()

        XCTAssertEqual(try childrenOf(root).map(\.name), ["a", "group", "agg", "t", "panel"])
        XCTAssertEqual(try childrenOf(group).map(\.name), ["g1", "g2"])
        XCTAssertEqual(try childrenOf(agg).map(\.name), ["s1", "s2", "s3"])
        XCTAssertEqual(try childrenOf(t).map(\.name), ["c"])
        XCTAssertEqual(try childrenOf(panel).map(\.name), ["p"])
        XCTAssertTrue(try childrenOf(a).isEmpty)

        func closure(_ node: ComponentVMBase) throws -> [ComponentVMBase] {
            try [node] + childrenOf(node).flatMap(closure)
        }
        XCTAssertEqual(
            try closure(root).map(ObjectIdentifier.init), try walk(root).map(ObjectIdentifier.init))

        let c2 = pathNode("c2") { [] }
        let invalid = pathNode("invalid") { [c2, c2] }
        XCTAssertThrowsError(try childrenOf(invalid)) { error in
            guard case HierarchyError.invalidFactoryOutput = error else {
                return XCTFail("unexpected error \(error)")
            }
        }
    }
}
