//
// HierarchicalVM materialized reads: the child-cache check and the
// materialized-subtree read never load more of the tree (spec/18 §4.1).
//
// Claimed IDs: HIER-050 (IsChildrenMaterialized is true exactly while the node
// holds a child cache), HIER-051 (MaterializedSubtree lists the loaded part of
// the tree in pre-order, without a factory call, a node or a message).
//
import Combine
import XCTest

@testable import VMx

private final class MaterializedNode: HierarchicalVM<String, MaterializedNode> {}

final class HierarchicalMaterializedReadTests: XCTestCase {

    // ── Helpers ──────────────────────────────────────────────────────────

    private func node(
        _ hub: MessageHub,
        _ name: String,
        eager: Bool = false,
        children: @escaping (MaterializedNode) -> [MaterializedNode] = { _ in [] }
    ) -> MaterializedNode {
        MaterializedNode(
            model: name,
            childrenFactory: children,
            hub: hub,
            dispatcher: ImmediateDispatcher.shared,
            name: name,
            eagerChildren: eager
        )
    }

    // ── HIER-050 ─────────────────────────────────────────────────────────

    /// HIER-050 — IsChildrenMaterialized is true exactly while the node holds a
    /// child cache: false before the first read, true after it, false after
    /// InvalidateChildren, true after an eager construct, and false after a
    /// rejected hydration, whose next read calls the factory again.
    func testHier050ChildrenMaterializedFollowsChildCache() throws {
        let hub = MessageHub()
        var factoryCalls = 0
        let child = node(hub, "child")
        let lazyNode = node(hub, "lazy") { _ in
            factoryCalls += 1
            return [child]
        }

        XCTAssertFalse(lazyNode.isChildrenMaterialized)
        XCTAssertEqual(factoryCalls, 0)

        XCTAssertEqual(lazyNode.children.map(\.name), ["child"])
        XCTAssertTrue(lazyNode.isChildrenMaterialized)
        XCTAssertEqual(factoryCalls, 1)

        lazyNode.invalidateChildren()
        XCTAssertFalse(lazyNode.isChildrenMaterialized)

        let eagerChild = node(hub, "eagerChild")
        let eager = node(hub, "eager", eager: true) { _ in [eagerChild] }
        XCTAssertFalse(eager.isChildrenMaterialized)
        try eager.construct()
        XCTAssertTrue(eager.isChildrenMaterialized)

        let twin = node(hub, "twin")
        var rejectedCalls = 0
        let rejected = node(hub, "rejected") { _ in
            rejectedCalls += 1
            return rejectedCalls == 1 ? [twin, twin] : [twin]
        }
        guard case .failure(.invalidFactoryOutput) = rejected.tryChildren() else {
            return XCTFail("a duplicate child must be rejected")
        }
        XCTAssertFalse(rejected.isChildrenMaterialized)
        XCTAssertEqual(rejectedCalls, 1)
        guard case .success = rejected.tryChildren() else {
            return XCTFail("a later read must accept the corrected children")
        }
        XCTAssertEqual(rejectedCalls, 2)
        XCTAssertTrue(rejected.isChildrenMaterialized)
    }

    // ── HIER-051 ─────────────────────────────────────────────────────────

    /// HIER-051 — MaterializedSubtree returns the node and its materialized
    /// descendants in pre-order without calling an unmaterialized node's factory
    /// or publishing a message. A list returned earlier keeps its entries after
    /// a structural change, and InvalidateChildren drops a subtree from later reads.
    func testHier051MaterializedSubtreeReadsWithoutLoading() {
        let hub = MessageHub()
        var bFactoryCalls = 0
        let aa = node(hub, "AA")
        let ab = node(hub, "AB")
        let a = node(hub, "A") { _ in [aa, ab] }
        let b = node(hub, "B") { _ in
            bFactoryCalls += 1
            return []
        }
        let root = node(hub, "R") { _ in [a, b] }
        XCTAssertEqual(root.children.map(\.name), ["A", "B"])
        XCTAssertEqual(a.children.map(\.name), ["AA", "AB"])

        var messages = 0
        let token = hub.subscribe { _ in messages += 1 }
        let subtree = root.materializedSubtree()
        token.cancel()

        XCTAssertEqual(subtree.map(\.name), ["R", "A", "AA", "AB", "B"])
        XCTAssertTrue(subtree.first === root)
        XCTAssertEqual(bFactoryCalls, 0)
        XCTAssertFalse(b.isChildrenMaterialized)
        XCTAssertEqual(messages, 0)

        a.invalidateChildren()
        XCTAssertEqual(root.materializedSubtree().map(\.name), ["R", "A", "B"])

        let before = root.materializedSubtree()
        root.removeChild(b)
        XCTAssertEqual(before.map(\.name), ["R", "A", "B"])
        XCTAssertEqual(root.materializedSubtree().map(\.name), ["R", "A"])
    }

    /// HIER-051 — a disposed node answers MaterializedSubtree and
    /// IsChildrenMaterialized, and its disposed descendants stay in the list.
    func testHier051DisposedNodeAnswersMaterializedReads() {
        let hub = MessageHub()
        let aa = node(hub, "AA")
        let a = node(hub, "A") { _ in [aa] }
        let root = node(hub, "R") { _ in [a] }
        _ = root.children
        _ = a.children

        a.dispose()
        root.dispose()

        XCTAssertTrue(root.isChildrenMaterialized)
        let subtree = root.materializedSubtree()
        XCTAssertEqual(subtree.map(\.name), ["R", "A", "AA"])
        XCTAssertTrue(subtree.first === root)
    }
}
