//
// ContainerMembershipIndexTests.swift — CompositeVM and GroupVM membership
// after every mutation that writes the child list (#2503). The identity index
// must answer each membership question as the list does, so each step checks
// through public API only: a member is refused as a duplicate and changes
// nothing, a child that left can be added again, and `current` accepts a
// member and refuses a non-member (composite only; a group has no `current`).
//
// Behavior tests without catalog IDs.
//
import XCTest

@testable import VMx

private enum MembershipIndexTestError: Error {
    case constructFailed
}

final class ContainerMembershipIndexTests: XCTestCase {
    /// A leaf whose first `failConstructs` constructs throw, so an add that
    /// constructs it can fail once and then succeed on the next add.
    private func leaf(_ name: String, failConstructs: Int = 0) throws -> ComponentVM {
        var failures = failConstructs
        return try ComponentVM.builder()
            .name(name)
            .withNullServices()
            .onConstruct {
                if failures > 0 {
                    failures -= 1
                    throw MembershipIndexTestError.constructFailed
                }
            }
            .build()
    }

    private func composite(
        _ children: [ComponentVM] = [],
        autoConstructOnAdd: Bool = false
    ) throws -> CompositeVM<ComponentVM> {
        let sut = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .withNullServices()
            .children { [] }
            .autoConstructOnAdd(autoConstructOnAdd)
            .build()
        for child in children { try sut.addResult(child).get() }
        return sut
    }

    private func group(
        _ children: [ComponentVM] = [],
        autoConstructOnAdd: Bool = false
    ) throws -> GroupVM<ComponentVM> {
        let sut = try GroupVM<ComponentVM>.builder()
            .name("group")
            .withNullServices()
            .children { [] }
            .autoConstructOnAdd(autoConstructOnAdd)
            .build()
        for child in children { try sut.addResult(child).get() }
        return sut
    }

    /// Whether `result` refuses an add as a duplicate (spec/06 §4.2).
    private func isDuplicate(_ result: Result<Void, ContainerOwnershipError>) -> Bool {
        if case .failure(.duplicate) = result { return true }
        return false
    }

    /// Checks that `sut` holds exactly `members`, through public API: each
    /// member is refused as a duplicate, each member is accepted as `current`,
    /// and `stranger` is refused by `remove` and by `setCurrent`.
    private func assertMembers(
        _ sut: CompositeVM<ComponentVM>,
        _ members: [ComponentVM],
        stranger: ComponentVM,
        step: String,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        XCTAssertEqual(sut.count, members.count, "\(step): count", file: file, line: line)
        let names = sut.snapshot().map(\.name)
        for member in members {
            XCTAssertTrue(
                isDuplicate(sut.addResult(member)),
                "\(step): \(member.name) was not refused as a duplicate",
                file: file, line: line
            )
            XCTAssertNoThrow(
                try sut.setCurrent(member),
                "\(step): current refused member \(member.name)",
                file: file, line: line
            )
            XCTAssertTrue(
                sut.current === member,
                "\(step): current is not \(member.name)",
                file: file, line: line
            )
        }
        XCTAssertEqual(
            sut.snapshot().map(\.name), names,
            "\(step): a refused duplicate changed the children",
            file: file, line: line
        )
        XCTAssertFalse(
            sut.remove(stranger), "\(step): remove found a non-member", file: file, line: line)
        XCTAssertThrowsError(
            try sut.setCurrent(stranger),
            "\(step): current accepted a non-member",
            file: file, line: line
        )
    }

    /// The group counterpart of `assertMembers`: a group has no `current`.
    private func assertGroupMembers(
        _ sut: GroupVM<ComponentVM>,
        _ members: [ComponentVM],
        stranger: ComponentVM,
        step: String,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        XCTAssertEqual(sut.count, members.count, "\(step): count", file: file, line: line)
        let names = sut.snapshot().map(\.name)
        for member in members {
            XCTAssertTrue(
                isDuplicate(sut.addResult(member)),
                "\(step): \(member.name) was not refused as a duplicate",
                file: file, line: line
            )
        }
        XCTAssertEqual(
            sut.snapshot().map(\.name), names,
            "\(step): a refused duplicate changed the children",
            file: file, line: line
        )
        XCTAssertFalse(
            sut.remove(stranger), "\(step): remove found a non-member", file: file, line: line)
    }

    // MARK: — CompositeVM

    func testCompositeMembershipStaysConsistentAcrossEveryMutation() throws {
        let a = try leaf("a")
        let b = try leaf("b")
        let c = try leaf("c")
        let d = try leaf("d")
        let e = try leaf("e")
        let stranger = try leaf("stranger")
        let sut = try composite([a, b])

        try sut.addResult(c).get()
        assertMembers(sut, [a, b, c], stranger: stranger, step: "add")

        XCTAssertTrue(isDuplicate(sut.insertResult(a, at: 0)), "insert: a member was not refused")
        try sut.insertResult(d, at: 1).get()
        assertMembers(sut, [a, d, b, c], stranger: stranger, step: "insert")

        // The replaced child leaves the composite and can be added again.
        try sut.replaceResult(at: 1, with: e).get()
        assertMembers(sut, [a, e, b, c], stranger: d, step: "replace")
        try sut.addResult(d).get()
        assertMembers(
            sut, [a, e, b, c, d], stranger: stranger,
            step: "replace, then re-add the replaced child")

        XCTAssertTrue(sut.remove(b))
        try sut.addResult(b).get()
        assertMembers(sut, [a, e, c, d, b], stranger: stranger, step: "remove, then re-add")

        try sut.removeAtResult(0).get()
        try sut.addResult(a).get()
        assertMembers(sut, [e, c, d, b, a], stranger: stranger, step: "remove at, then re-add")

        try sut.move(from: 0, to: 4)
        assertMembers(sut, [e, c, d, b, a], stranger: stranger, step: "move")

        // Transfer out: `c` joins another composite, then comes back.
        let other = try composite()
        try other.addResult(c).get()
        assertMembers(sut, [e, d, b, a], stranger: c, step: "transfer out")
        assertMembers(other, [c], stranger: stranger, step: "transfer out, destination")
        try sut.addResult(c).get()
        XCTAssertEqual(other.count, 0)
        assertMembers(sut, [e, d, b, a, c], stranger: stranger, step: "transfer back in")

        // A failed add rolls back: the child is not a member, and it can be
        // added once its construct succeeds.
        let constructed = try composite([], autoConstructOnAdd: true)
        try constructed.construct()
        let flaky = try leaf("flaky", failConstructs: 1)
        guard case .failure(.attachmentFailed) = constructed.addResult(flaky) else {
            return XCTFail("expected the construct failure to refuse the add")
        }
        assertMembers(constructed, [], stranger: flaky, step: "failed add rolled back")
        try constructed.addResult(flaky).get()
        assertMembers(constructed, [flaky], stranger: stranger, step: "failed add, then add")

        let all = sut.snapshot()
        sut.clear()
        XCTAssertEqual(sut.count, 0)
        for member in all {
            XCTAssertThrowsError(
                try sut.setCurrent(member), "clear: \(member.name) is still a member")
        }
        for member in all { try sut.addResult(member).get() }
        assertMembers(sut, all, stranger: stranger, step: "clear, then re-add")

        // Factory population admits the children it returns.
        let p1 = try leaf("p1")
        let p2 = try leaf("p2")
        let populated = try CompositeVM<ComponentVM>.builder()
            .name("populated")
            .withNullServices()
            .children { [p1, p2] }
            .build()
        try populated.construct()
        assertMembers(populated, [p1, p2], stranger: stranger, step: "population")
    }

    // MARK: — GroupVM

    func testGroupMembershipStaysConsistentAcrossEveryMutation() throws {
        let a = try leaf("a")
        let b = try leaf("b")
        let c = try leaf("c")
        let d = try leaf("d")
        let e = try leaf("e")
        let stranger = try leaf("stranger")
        let sut = try group([a, b])

        try sut.addResult(c).get()
        assertGroupMembers(sut, [a, b, c], stranger: stranger, step: "add")

        XCTAssertTrue(isDuplicate(sut.insertResult(a, at: 0)), "insert: a member was not refused")
        try sut.insertResult(d, at: 1).get()
        assertGroupMembers(sut, [a, d, b, c], stranger: stranger, step: "insert")

        // The replaced child leaves the group and can be added again.
        try sut.replaceResult(at: 1, with: e).get()
        assertGroupMembers(sut, [a, e, b, c], stranger: d, step: "replace")
        try sut.addResult(d).get()
        assertGroupMembers(
            sut, [a, e, b, c, d], stranger: stranger,
            step: "replace, then re-add the replaced child")

        XCTAssertTrue(sut.remove(b))
        try sut.addResult(b).get()
        assertGroupMembers(sut, [a, e, c, d, b], stranger: stranger, step: "remove, then re-add")

        try sut.removeAtResult(0).get()
        try sut.addResult(a).get()
        assertGroupMembers(
            sut, [e, c, d, b, a], stranger: stranger, step: "remove at, then re-add")

        try sut.move(from: 0, to: 4)
        assertGroupMembers(sut, [e, c, d, b, a], stranger: stranger, step: "move")

        // Transfer out: `c` joins another group, then comes back.
        let other = try group()
        try other.addResult(c).get()
        assertGroupMembers(sut, [e, d, b, a], stranger: c, step: "transfer out")
        assertGroupMembers(other, [c], stranger: stranger, step: "transfer out, destination")
        try sut.addResult(c).get()
        XCTAssertEqual(other.count, 0)
        assertGroupMembers(sut, [e, d, b, a, c], stranger: stranger, step: "transfer back in")

        // A failed add rolls back: the child is not a member, and it can be
        // added once its construct succeeds.
        let constructed = try group([], autoConstructOnAdd: true)
        try constructed.construct()
        let flaky = try leaf("flaky", failConstructs: 1)
        guard case .failure(.attachmentFailed) = constructed.addResult(flaky) else {
            return XCTFail("expected the construct failure to refuse the add")
        }
        assertGroupMembers(constructed, [], stranger: flaky, step: "failed add rolled back")
        try constructed.addResult(flaky).get()
        assertGroupMembers(constructed, [flaky], stranger: stranger, step: "failed add, then add")

        let all = sut.snapshot()
        sut.clear()
        XCTAssertEqual(sut.count, 0)
        for member in all {
            XCTAssertFalse(sut.remove(member), "clear: \(member.name) is still a member")
        }
        for member in all { try sut.addResult(member).get() }
        assertGroupMembers(sut, all, stranger: stranger, step: "clear, then re-add")

        // Factory population admits the children it returns.
        let p1 = try leaf("p1")
        let p2 = try leaf("p2")
        let populated = try GroupVM<ComponentVM>.builder()
            .name("populated")
            .withNullServices()
            .children { [p1, p2] }
            .build()
        try populated.construct()
        assertGroupMembers(populated, [p1, p2], stranger: stranger, step: "population")
    }
}
