//
// MemberRegistrationRefusalTests.swift — member registration refuses a
// view-model that has an owner (spec/02-lifecycle.md §7.1, ADR-0403).
//
// Claimed IDs: LIFE-025. `ownMember(_:)` traps on a refused registration
// (ADR-0009), so the test calls the internal refusal check
// `ownMemberRefusal(_:)` for each refused case and checks that nothing was
// registered.
//
import XCTest

@testable import VMx

final class MemberRegistrationRefusalTests: XCTestCase {
    /// LIFE-025 — a view-model that has a container parent, a view-model that
    /// another view-model registered, and an owner above the registering
    /// view-model are refused; none is registered, and a repeat by the same
    /// view-model keeps one registration.
    func testLife025MemberRegistrationRefusesAViewModelThatHasAnOwner() throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let child = ComponentVMBase(name: "child", hub: hub, dispatcher: dispatcher)
        let container = CompositeVM<ComponentVMBase>(
            name: "container", hub: hub, dispatcher: dispatcher
        )
        container.add(child)
        try container.construct()
        let leaf = ComponentVMBase(name: "leaf", hub: hub, dispatcher: dispatcher)
        let other = ComponentVMBase(name: "other", hub: hub, dispatcher: dispatcher)
        let shared = ComponentVMBase(name: "shared", hub: hub, dispatcher: dispatcher)
        try shared.construct()
        XCTAssertTrue(other.ownMember(shared) === shared)
        XCTAssertNil(other.ownMemberRefusal(shared))
        XCTAssertTrue(other.ownMember(shared) === shared)
        XCTAssertEqual(child.status, .constructed)

        XCTAssertNotNil(leaf.ownMemberRefusal(child))
        XCTAssertNotNil(leaf.ownMemberRefusal(shared))
        let cycle = child.ownMemberRefusal(container)
        XCTAssertNotNil(cycle)
        XCTAssertTrue(cycle?.contains("cycle") ?? false, "\(String(describing: cycle))")
        XCTAssertTrue(shared.ownMemberRefusal(other)?.contains("cycle") ?? false)

        leaf.dispose()
        XCTAssertEqual(child.status, .constructed)
        XCTAssertTrue(container.snapshot().contains { $0 === child })
        XCTAssertEqual(shared.status, .constructed)

        child.dispose()
        XCTAssertEqual(container.status, .constructed)

        other.dispose()
        XCTAssertEqual(shared.status, .disposed)
    }

    /// LIFE-025 — the first owner that claims a member keeps it, and a second
    /// owner gets the first one back and claims nothing.
    func testLife025TheFirstOwnerThatClaimsAMemberKeepsIt() {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let member = ComponentVMBase(name: "member", hub: hub, dispatcher: dispatcher)
        let first = ComponentVMBase(name: "first", hub: hub, dispatcher: dispatcher)
        let second = ComponentVMBase(name: "second", hub: hub, dispatcher: dispatcher)

        XCTAssertNil(member._claimMemberOwner(first))
        XCTAssertTrue(member._claimMemberOwner(second) === first)
        XCTAssertTrue(member._claimMemberOwner(first) === first)
        XCTAssertTrue(member._memberOwner === first)
    }

    /// LIFE-025 — two owners on two threads never both claim one member.
    func testLife025TwoOwnersOnTwoThreadsNeverBothClaimOneMember() {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        for _ in 0..<2_000 {
            let member = ComponentVMBase(name: "member", hub: hub, dispatcher: dispatcher)
            let owners = ["first", "second"].map {
                ComponentVMBase(name: $0, hub: hub, dispatcher: dispatcher)
            }
            let lock = NSLock()
            var claimed = 0
            DispatchQueue.concurrentPerform(iterations: owners.count) { index in
                guard member._claimMemberOwner(owners[index]) == nil else { return }
                lock.withLock { claimed += 1 }
            }
            XCTAssertEqual(claimed, 1)
        }
    }
}
