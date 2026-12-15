import XCTest

@testable import VMx

private struct ParkedModel {
    let key: String
    let parentKey: String?
}

private final class ParkedNode: HierarchicalVM<ParkedModel, ParkedNode> {}

final class HierarchicalParkedOwnershipTests: XCTestCase {
    private func node(_ key: String, parent: String? = nil) -> ParkedNode {
        ParkedNode(
            model: ParkedModel(key: key, parentKey: parent),
            childrenFactory: { _ in [] },
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            name: key
        )
    }

    private func attach(_ root: ParkedNode, _ items: [ParkedNode]) -> BatchAttachResult<ParkedNode>
    {
        root.attachMany(
            items,
            keyOf: { $0.model.key },
            parentKeyOf: { $0.model.parentKey },
            onMissingParent: .park
        )
    }

    /// HIER-047 — parked items join the receiver's structural root on addChild,
    /// and the moved node no longer holds them.
    func testHier047ParkedItemsMoveToReceiverRootOnAddChild() {
        let root = node("root")
        let detached = node("detached")
        let orphan = node("orphan", parent: "parent")
        _ = attach(detached, [orphan])
        XCTAssertEqual(detached.parkedAttachCount, 1)

        root.addChild(detached)

        XCTAssertEqual(root.parkedAttachCount, 1)
        XCTAssertEqual(detached.parkedAttachCount, 1)

        // The move cleared the child's own list, so detaching it again leaves nothing.
        root.removeChild(detached)
        XCTAssertEqual(detached.parkedAttachCount, 0)
        XCTAssertEqual(root.parkedAttachCount, 1)

        let parent = node("parent")
        let result = attach(root, [parent])
        XCTAssertEqual(result.added.count, 2)
        XCTAssertTrue(result.added.first === parent)
        XCTAssertTrue(result.added.last === orphan)
        XCTAssertTrue(orphan.parent === parent)
        XCTAssertEqual(root.parkedAttachCount, 0)
    }

    /// HIER-047 — reparentChild moves a root's parked items the same way.
    func testHier047ParkedItemsMoveToReceiverRootOnReparentChild() throws {
        let root = node("root")
        let detached = node("detached")
        let orphan = node("orphan", parent: "parent")
        _ = attach(detached, [orphan])

        try root.reparentChild(detached)

        XCTAssertEqual(root.parkedAttachCount, 1)
        XCTAssertEqual(detached.parkedAttachCount, 1)

        let parent = node("parent")
        let result = attach(root, [parent])
        XCTAssertEqual(result.added.count, 2)
        XCTAssertTrue(result.added.first === parent)
        XCTAssertTrue(orphan.parent === parent)
        XCTAssertEqual(root.parkedAttachCount, 0)
    }

    /// HIER-047 — a cycle-refused attach moves nothing, so both parked counts hold.
    func testHier047CycleRefusedAttachLeavesBothParkedCountsUnchanged() {
        let ancestor = node("ancestor")
        let receiver = node("receiver")
        _ = attach(ancestor, [node("x", parent: "missing-x")])
        _ = attach(receiver, [node("y", parent: "missing-y")])
        ancestor.addChild(receiver)
        XCTAssertEqual(ancestor.parkedAttachCount, 2)
        XCTAssertEqual(receiver.parkedAttachCount, 2)

        guard case .failure(.invalidReparent) = receiver.addChild(ancestor) else {
            return XCTFail("HIER-047: attaching an ancestor must be refused as a cycle")
        }

        XCTAssertEqual(ancestor.parkedAttachCount, 2)
        XCTAssertEqual(receiver.parkedAttachCount, 2)
    }

    /// HIER-048 — a parked item that the batch sends again is neither reported nor
    /// attached twice.
    func testHier048ParkedItemSentAgainInTheSameBatchIsNotReported() {
        let root = node("root")
        let orphan = node("orphan", parent: "parent")
        _ = attach(root, [orphan])
        let parent = node("parent")

        let result = attach(root, [parent, orphan])

        XCTAssertEqual(result.added.count, 2)
        XCTAssertTrue(result.added.first === parent)
        XCTAssertTrue(result.added.last === orphan)
        XCTAssertTrue(result.duplicates.isEmpty)
        XCTAssertTrue(result.rejections.isEmpty)
        XCTAssertTrue(orphan.parent === parent)
        XCTAssertEqual(root.parkedAttachCount, 0)
    }

    /// HIER-048 — a different instance with a parked item's key is a batch duplicate.
    func testHier048DifferentInstanceWithParkedKeyIsADuplicateBatchKey() {
        let root = node("root")
        let orphan = node("orphan", parent: "parent")
        _ = attach(root, [orphan])
        let parent = node("parent")
        let impostor = node("orphan", parent: "parent")

        let result = attach(root, [parent, impostor])

        XCTAssertEqual(result.added.count, 2)
        XCTAssertEqual(result.duplicates.count, 1)
        XCTAssertTrue(result.duplicates.first === impostor)
        XCTAssertEqual(result.rejections.count, 1)
        XCTAssertTrue(result.rejections.first?.item === impostor)
        XCTAssertEqual(result.rejections.first?.reason, .duplicateBatchKey)
    }

    /// HIER-048 — a second copy of one new instance in the same batch is skipped
    /// without a report.
    func testHier048SecondCopyOfOneNewInstanceIsSkippedWithoutReport() {
        let root = node("root")
        let child = node("child")

        let result = attach(root, [child, child])

        XCTAssertEqual(result.added.count, 1)
        XCTAssertTrue(result.added.first === child)
        XCTAssertTrue(result.duplicates.isEmpty)
        XCTAssertTrue(result.rejections.isEmpty)
    }

    /// HIER-048 — a moved parked copy of an item the same batch attaches is dropped,
    /// so the item is counted once and reported in no later batch.
    func testHier048MovedParkedCopyOfAnAttachedItemIsDropped() {
        let root = node("root")
        let detached = node("detached")
        let orphan = node("orphan", parent: "parent")
        _ = attach(detached, [orphan])
        let parent = node("parent")

        let result = attach(root, [detached, parent, orphan])

        XCTAssertTrue(result.added.contains { $0 === orphan })
        XCTAssertEqual(root.parkedAttachCount, 0)

        let next = attach(root, [])
        XCTAssertTrue(next.duplicates.isEmpty)
        XCTAssertTrue(next.rejections.isEmpty)
    }
}
