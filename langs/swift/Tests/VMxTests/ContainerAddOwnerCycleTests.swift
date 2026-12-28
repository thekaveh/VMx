//
// ContainerAddOwnerCycleTests.swift — a container add refuses an owner that
// sits under its member (spec/02-lifecycle.md §7.1 rule 1, ADR-0510).
//
// Claimed IDs: LIFE-027. The owner registers the container `member`, the
// container `inner` is added to `member`, and adding the owner to `inner` would
// close an owner cycle. `addResult(_:)` reports the refusal without a trap.
//
import XCTest

@testable import VMx

final class ContainerAddOwnerCycleTests: XCTestCase {
    /// LIFE-027 — the add of an owner under its member is refused before any
    /// change: the owner is in no container afterward.
    func testLife027ContainerAddRefusesAnOwnerUnderItsMember() {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let owner = ComponentVMBase(name: "owner", hub: hub, dispatcher: dispatcher)
        let member = CompositeVM<ComponentVMBase>(
            name: "member", hub: hub, dispatcher: dispatcher)
        XCTAssertTrue(owner.ownMember(member) === member)
        let inner = CompositeVM<ComponentVMBase>(
            name: "inner", hub: hub, dispatcher: dispatcher)
        member.add(inner)

        guard case .failure(.cycle) = inner.addResult(owner) else {
            return XCTFail("the add of the owner under its member must fail with a cycle")
        }
        XCTAssertFalse(inner.snapshot().contains { $0 === owner })
        XCTAssertTrue(member.snapshot().contains { $0 === inner })
        XCTAssertNil(owner._ownershipParent)
    }
}
