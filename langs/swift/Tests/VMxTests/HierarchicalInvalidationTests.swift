import XCTest

@testable import VMx

private struct InvalidationModel {
    let value: String
}

private final class InvalidationNode: HierarchicalVM<InvalidationModel, InvalidationNode> {}

final class HierarchicalInvalidationTests: XCTestCase {
    private func node(
        _ hub: MessageHubProtocol = MessageHub(),
        childrenFactory: @escaping (InvalidationNode) -> [InvalidationNode] = { _ in [] }
    ) -> InvalidationNode {
        InvalidationNode(
            model: InvalidationModel(value: "m"),
            childrenFactory: childrenFactory,
            hub: hub,
            dispatcher: ImmediateDispatcher.shared
        )
    }

    /// HIER-019 — invalidateChildren reloads on next access.
    func testHier019InvalidateChildrenReloadsOnNextAccess() {
        var calls = 0
        let root = node { _ in
            calls += 1
            return [self.node()]
        }
        let first = root.children[0]

        root.invalidateChildren()
        let second = root.children[0]

        XCTAssertEqual(calls, 2)
        XCTAssertFalse(second === first)
    }

    func testInvalidateChildrenDetachesDiscardedChildren() {
        let root = node { _ in [self.node()] }
        let discarded = root.children[0]

        root.invalidateChildren()
        let replacement = root.children[0]

        XCTAssertFalse(replacement === discarded)
        XCTAssertNil(discarded.parent)
        XCTAssertTrue(discarded.isRoot)
        guard case .success = root.addChild(discarded) else {
            return XCTFail("discarded child should be reusable")
        }
        XCTAssertTrue(root.children.contains { $0 === discarded })
    }

    /// HIER-020 — invalidateChildren on an unmaterialized node is a no-op.
    func testHier020InvalidateChildrenUnmaterializedIsNoop() {
        var calls = 0
        let root = node { _ in
            calls += 1
            return []
        }

        root.invalidateChildren()

        XCTAssertEqual(calls, 0)

        // The next Children access still performs the first materialization.
        _ = root.children
        XCTAssertEqual(calls, 1, "HIER-020: the next Children access materializes once")
    }

    /// HIER-021 — invalidateSubtree reloads materialized descendants.
    func testHier021InvalidateSubtreeReloadsMaterializedDescendants() {
        var rootCalls = 0
        var grandchildCalls = 0
        let child = node { _ in
            grandchildCalls += 1
            return [self.node()]
        }
        let root = node { _ in
            rootCalls += 1
            return [child]
        }
        _ = root.children
        let firstGrandchild = child.children[0]

        root.invalidateSubtree()
        let reloadedChild = root.children[0]
        let secondGrandchild = reloadedChild.children[0]

        XCTAssertEqual(
            rootCalls, 2,
            "HIER-021: the root's cached child list is dropped, so its factory runs again")
        XCTAssertEqual(grandchildCalls, 2)
        XCTAssertFalse(secondGrandchild === firstGrandchild)
    }

    /// HIER-022 — invalidateChildren publishes children property changed.
    func testHier022InvalidateChildrenPublishesChildrenPropertyChanged() {
        let hub = MessageHub()
        var seen: [PropertyChangedMessage] = []
        let token = hub.subscribe { message in
            if let propertyChanged = message as? PropertyChangedMessage {
                seen.append(propertyChanged)
            }
        }
        let root = node(hub) { _ in [self.node(hub)] }
        _ = root.children

        root.invalidateChildren()
        token.cancel()

        XCTAssertTrue(seen.contains { $0.senderObject === root && $0.propertyName == "children" })
    }
}
