// A fixed-slot population that its preflight refuses disposes the candidates
// that nobody owns (spec/08 §2 and §4, ADR-0224, #1324). Swift factories
// cannot throw, so a refused preflight is the only failed population.

import XCTest

@testable import VMx

final class RefusedPopulationCleanupTests: XCTestCase {
    /// A component that a constructed composite owns.
    private func owned(_ name: String) throws -> (ComponentVM, CompositeVM<ComponentVM>) {
        let component = leaf(name)
        let owner = try CompositeVM<ComponentVM>.builder()
            .name("owner").withNullServices().children { [component] }.build()
        try owner.construct()
        XCTAssertEqual(component.status, .constructed)
        return (component, owner)
    }

    private func assertOwned(
        _ component: ComponentVM, by owner: CompositeVM<ComponentVM>,
        file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertEqual(component.status, .constructed, file: file, line: line)
        XCTAssertTrue(component._ownershipParent?.ownershipOwner === owner, file: file, line: line)
        XCTAssertEqual(owner.count, 1, file: file, line: line)
        XCTAssertTrue(owner.snapshot().first === component, file: file, line: line)
    }

    private func assertInconsistentParent(
        _ body: () throws -> Void, file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertThrowsError(try body(), file: file, line: line) { error in
            guard let ownershipError = error as? ContainerOwnershipError,
                case .inconsistentParent = ownershipError
            else {
                return XCTFail("expected inconsistentParent, got \(error)", file: file, line: line)
            }
        }
    }

    /// AGG-008 — a refused `construct()` disposes the fresh candidate, keeps
    /// the owned candidate's status and parent, and leaves both slots empty.
    func testAgg008RefusedConstructDisposesTheUnownedCandidates() throws {
        let fresh = leaf("fresh")
        let (borrowed, owner) = try owned("borrowed")
        let aggregate = try AggregateVM2<ComponentVM, ComponentVM>.builder()
            .name("aggregate").withNullServices()
            .component1 { fresh }.component2 { borrowed }.build()

        assertInconsistentParent { try aggregate.construct() }

        XCTAssertEqual(fresh.status, .disposed)
        assertOwned(borrowed, by: owner)
        XCTAssertNil(aggregate.component1)
        XCTAssertNil(aggregate.component2)
    }

    /// AGG-009 — a refused population keeps a registered member at its status
    /// and still disposes the fresh candidate.
    func testAgg009RefusedConstructKeepsARegisteredMember() throws {
        let holder = leaf("holder")
        let member = holder.ownMember(leaf("member"))
        let fresh = leaf("fresh")
        let aggregate = try AggregateVM2<ComponentVM, ComponentVM>.builder()
            .name("aggregate").withNullServices()
            .component1 { member }.component2 { fresh }.build()

        assertInconsistentParent { try aggregate.construct() }

        XCTAssertEqual(member.status, .destructed)
        XCTAssertEqual(fresh.status, .disposed)
        holder.dispose()
        XCTAssertEqual(member.status, .disposed)
    }

    /// AGG-008 — a refused `reconstruct()` keeps the old slots and parent
    /// links and disposes the fresh replacement candidate.
    func testAgg008RefusedReconstructDisposesTheFreshCandidatesAndKeepsTheOldSlots() throws {
        let first = leaf("first")
        let second = leaf("second")
        let replacement = leaf("replacement")
        let (borrowed, owner) = try owned("borrowed")
        var calls1 = 0
        var calls2 = 0
        let aggregate = try AggregateVM2<ComponentVM, ComponentVM>.builder()
            .name("aggregate").withNullServices()
            .component1 {
                calls1 += 1
                return calls1 == 1 ? first : replacement
            }
            .component2 {
                calls2 += 1
                return calls2 == 1 ? second : borrowed
            }
            .build()
        try aggregate.construct()

        assertInconsistentParent { try aggregate.reconstruct() }

        XCTAssertTrue(aggregate.component1 === first)
        XCTAssertTrue(aggregate.component2 === second)
        for old in [first, second] {
            XCTAssertTrue(old._ownershipParent?.ownershipOwner === aggregate)
            XCTAssertEqual(old.status, .destructed)
        }
        XCTAssertEqual(replacement.status, .disposed)
        XCTAssertNil(replacement._ownershipParent)
        assertOwned(borrowed, by: owner)
    }

    /// COMP-058 — a `CompositeVMOf` projection refused by its duplicate-identity
    /// check disposes the fresh candidate, keeps the owned candidate's status
    /// and parent, and leaves the composite with no children.
    func testComp058RefusedProjectionDisposesTheUnownedCandidates() throws {
        let fresh = leaf("fresh")
        let (borrowed, owner) = try owned("borrowed")
        let composite = try CompositeVMOf<String, ComponentVM>.builder()
            .name("projection").withNullServices()
            .childrenModels { ["fresh", "borrowed", "fresh"] }
            .childModelToChildViewModel { model in model == "borrowed" ? borrowed : fresh }
            .build()

        XCTAssertThrowsError(try composite.construct()) { error in
            guard let ownershipError = error as? ContainerOwnershipError,
                case .duplicate = ownershipError
            else {
                return XCTFail("expected duplicate, got \(error)")
            }
        }

        XCTAssertEqual(fresh.status, .disposed)
        assertOwned(borrowed, by: owner)
        XCTAssertEqual(composite.count, 0)
    }

    /// COMP-058 — a `CompositeVMOf` projection refused by a parent cycle, inside
    /// the membership transaction and before any child hook, disposes the fresh
    /// candidate and leaves the composite with no children.
    func testComp058ParentCycleRefusalDisposesTheFreshCandidate() throws {
        let fresh = leaf("fresh")
        var children: [String: ComponentVMBase] = ["fresh": fresh]
        let composite = try CompositeVMOf<String, ComponentVMBase>.builder()
            .name("projection").withNullServices()
            .childrenModels { ["fresh", "self"] }
            .childModelToChildViewModel { model in children[model]! }
            .build()
        children["self"] = composite

        XCTAssertThrowsError(try composite.construct()) { error in
            guard case .cycle? = error as? ContainerOwnershipError else {
                return XCTFail("expected cycle, got \(error)")
            }
        }

        XCTAssertEqual(fresh.status, .disposed)
        XCTAssertEqual(composite.count, 0)
        // Break the reference cycle through the mapper.
        children.removeAll()
    }

    /// COMP-058 — a `CompositeVMOf` population whose second child hook fails
    /// after the first hook starts rolls back, disposes nothing, and stays
    /// retryable: a second `construct()` attaches and constructs both children.
    func testComp058HookFailureAfterStartDisposesNothingAndRetryAttachesBoth() throws {
        struct HookFailure: Error {}
        var failSecond = true
        let first = leaf("first")
        let second = try ComponentVM.builder().name("second").withNullServices()
            .onConstruct { if failSecond { throw HookFailure() } }
            .build()
        let composite = try CompositeVMOf<String, ComponentVM>.builder()
            .name("projection").withNullServices()
            .childrenModels { ["first", "second"] }
            .childModelToChildViewModel { model in model == "first" ? first : second }
            .build()

        XCTAssertThrowsError(try composite.construct())

        XCTAssertEqual(first.status, .destructed)
        XCTAssertEqual(second.status, .destructed)
        XCTAssertNil(first._ownershipParent)
        XCTAssertNil(second._ownershipParent)
        XCTAssertEqual(composite.count, 0)

        failSecond = false
        try composite.construct()

        XCTAssertEqual(composite.count, 2)
        XCTAssertEqual(first.status, .constructed)
        XCTAssertEqual(second.status, .constructed)
    }
}
