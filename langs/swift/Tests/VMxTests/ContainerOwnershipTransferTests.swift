//
// ContainerOwnershipTransferTests.swift — exclusive ownership conformance.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import Combine
import XCTest

@testable import VMx

private enum OwnershipTestError: Error, Equatable {
    case constructFailed
    case destructFailed
    case disposeFailed
}

private final class ThrowingOwnershipChild: ComponentVMBase {
    init(_ name: String, shouldFail: @escaping () -> Bool = { true }) {
        super.init(
            name: name,
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            onConstruct: {
                if shouldFail() { throw OwnershipTestError.constructFailed }
            }
        )
    }
}

private final class CompensatingOwnershipChild: ComponentVMBase {
    init(_ name: String, failConstruct: Bool = false, failDestruct: Bool = false) {
        super.init(
            name: name,
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            onConstruct: {
                if failConstruct { throw OwnershipTestError.constructFailed }
            },
            onDestruct: {
                if failDestruct { throw OwnershipTestError.destructFailed }
            }
        )
    }
}

private final class OwnershipErrorStore: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [Error] = []

    func append(_ error: Error) {
        lock.lock()
        storage.append(error)
        lock.unlock()
    }

    var errors: [Error] {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }
}

private final class AggregateFactoryBarrier: @unchecked Sendable {
    private let lock = NSLock()
    private let ready = DispatchSemaphore(value: 0)
    private var arrivals = 0

    func rendezvous() {
        lock.lock()
        arrivals += 1
        let release = arrivals == 2
        lock.unlock()
        if release {
            ready.signal()
            ready.signal()
        }
        _ = ready.wait(timeout: .now() + hangGuard)
    }
}

private final class BlockingAggregateSlot: ComponentVMBase {
    private let entered: DispatchSemaphore
    private let release: DispatchSemaphore

    init(_ name: String, entered: DispatchSemaphore, release: DispatchSemaphore) {
        self.entered = entered
        self.release = release
        super.init(
            name: name,
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
    }

    override var type: ViewModelType { .component }

    override func _onDispose() {
        entered.signal()
        _ = release.wait(timeout: .now() + hangGuard * 2)
    }
}

private final class ReentrantAggregateSlot: ComponentVMBase {
    private let callback: () -> Void

    init(_ name: String, callback: @escaping () -> Void) {
        self.callback = callback
        super.init(
            name: name,
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
    }

    override var type: ViewModelType { .component }
    override func _onDispose() { callback() }
}

private final class AdmissionResultStore {
    var rejected = false
}

private final class AggregateRaceFactory: @unchecked Sendable {
    private let lock = NSLock()
    private var calls = 0
    private let old: BlockingAggregateSlot
    private let candidate: ComponentVMBase
    private let barrier: AggregateFactoryBarrier

    init(
        old: BlockingAggregateSlot,
        candidate: ComponentVMBase,
        barrier: AggregateFactoryBarrier
    ) {
        self.old = old
        self.candidate = candidate
        self.barrier = barrier
    }

    func make() -> ComponentVMBase {
        lock.lock()
        calls += 1
        let first = calls == 1
        lock.unlock()
        if first { return old }
        barrier.rendezvous()
        return candidate
    }
}

private final class AggregateRaceResults: @unchecked Sendable {
    private let lock = NSLock()
    private(set) var successes = 0
    private(set) var errors: [Error] = []

    func record(_ operation: () throws -> Void) {
        do {
            try operation()
            lock.lock()
            successes += 1
            lock.unlock()
        } catch {
            lock.lock()
            errors.append(error)
            lock.unlock()
        }
    }
}

private final class AggregateRaceAttempt: @unchecked Sendable {
    let aggregate: AggregateVM1<ComponentVMBase>
    let results: AggregateRaceResults

    init(_ aggregate: AggregateVM1<ComponentVMBase>, results: AggregateRaceResults) {
        self.aggregate = aggregate
        self.results = results
    }

    func run() { results.record { try aggregate.reconstruct() } }
}

private final class AggregateDisposeAttempt: @unchecked Sendable {
    let aggregate: AggregateVM1<ComponentVMBase>
    let completed: DispatchSemaphore

    init(_ aggregate: AggregateVM1<ComponentVMBase>, completed: DispatchSemaphore) {
        self.aggregate = aggregate
        self.completed = completed
    }

    func run() {
        aggregate.dispose()
        completed.signal()
    }
}

final class ContainerOwnershipTransferTests: XCTestCase {
    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    private func leaf(_ name: String) throws -> ComponentVM {
        try ComponentVM.builder().name(name).withNullServices().build()
    }

    func testAggregateReconstructRejectsReentrantAttachmentOfReservedCandidate() throws {
        let candidate = try leaf("candidate")
        let destination = CompositeVM<ComponentVMBase>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        try destination.construct()
        let admission = AdmissionResultStore()
        var calls = 0
        let aggregate = AggregateVM1<ComponentVMBase>(
            name: "aggregate",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            factory1: {
                calls += 1
                if calls == 1 {
                    return ReentrantAggregateSlot("old") {
                        if case .failure = destination.addResult(candidate) {
                            admission.rejected = true
                        }
                    }
                }
                return candidate
            }
        )
        try aggregate.construct()

        try aggregate.reconstruct()

        XCTAssertTrue(admission.rejected)
        XCTAssertEqual(destination.count, 0)
        XCTAssertTrue(aggregate.component1 === candidate)
    }

    func testAggregateVM1ReconstructAbortsWhenPreviousDisposalDisposesParent() throws {
        let candidate = try leaf("candidate")
        var calls = 0
        var previous: ComponentVMBase?
        var disposeAggregate: () -> Void = {}
        let aggregate = AggregateVM1<ComponentVMBase>(
            name: "aggregate",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            factory1: {
                calls += 1
                if calls == 1 {
                    let old = ReentrantAggregateSlot("old", callback: disposeAggregate)
                    previous = old
                    return old
                }
                return candidate
            }
        )
        disposeAggregate = aggregate.dispose
        try aggregate.construct()

        try aggregate.reconstruct()

        XCTAssertEqual(aggregate.status, .disposed)
        XCTAssertTrue(aggregate.component1 === previous)
        XCTAssertEqual(candidate.status, .disposed)
    }

    func testAggregateVM2ReconstructAbortsAllCandidatesWhenPreviousDisposalDisposesParent() throws {
        let candidate1 = try leaf("candidate-1")
        let candidate2 = try leaf("candidate-2")
        var calls1 = 0
        var calls2 = 0
        var previous1: ComponentVMBase?
        var previous2: ComponentVMBase?
        var disposeAggregate: () -> Void = {}
        let aggregate = AggregateVM2<ComponentVMBase, ComponentVMBase>(
            name: "aggregate",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            factory1: {
                calls1 += 1
                if calls1 == 1 {
                    let old = ReentrantAggregateSlot("old-1", callback: disposeAggregate)
                    previous1 = old
                    return old
                }
                return candidate1
            },
            factory2: {
                calls2 += 1
                if calls2 == 1 {
                    let old = try! self.leaf("old-2")
                    previous2 = old
                    return old
                }
                return candidate2
            }
        )
        disposeAggregate = aggregate.dispose
        try aggregate.construct()

        try aggregate.reconstruct()

        XCTAssertEqual(aggregate.status, .disposed)
        XCTAssertTrue(aggregate.component1 === previous1)
        XCTAssertTrue(aggregate.component2 === previous2)
        XCTAssertEqual(candidate1.status, .disposed)
        XCTAssertEqual(candidate2.status, .disposed)
    }

    func testConcurrentAggregateReconstructionReservesSharedCandidate() throws {
        let candidate = try leaf("candidate")
        let barrier = AggregateFactoryBarrier()
        let disposalEntered = DispatchSemaphore(value: 0)
        let releaseDisposal = DispatchSemaphore(value: 0)

        func aggregate(_ name: String) -> AggregateVM1<ComponentVMBase> {
            let old = BlockingAggregateSlot(
                "\(name)-old", entered: disposalEntered, release: releaseDisposal
            )
            let factory = AggregateRaceFactory(old: old, candidate: candidate, barrier: barrier)
            return AggregateVM1<ComponentVMBase>(
                name: name,
                hub: NullMessageHub.shared,
                dispatcher: NullDispatcher.shared,
                factory1: factory.make
            )
        }

        let first = aggregate("first")
        let second = aggregate("second")
        try first.construct()
        try second.construct()
        let results = AggregateRaceResults()
        let attempts = [
            AggregateRaceAttempt(first, results: results),
            AggregateRaceAttempt(second, results: results),
        ]
        let group = DispatchGroup()
        for attempt in attempts {
            group.enter()
            DispatchQueue.global().async {
                attempt.run()
                group.leave()
            }
        }

        XCTAssertEqual(disposalEntered.wait(timeout: .now() + hangGuard), .success)
        releaseDisposal.signal()
        releaseDisposal.signal()
        XCTAssertEqual(group.wait(timeout: .now() + hangGuard * 2), .success)
        XCTAssertEqual(results.successes, 1)
        XCTAssertEqual(results.errors.count, 1)
        XCTAssertEqual(
            [first.component1, second.component1].compactMap { $0 }
                .filter { $0 === candidate }.count,
            1
        )
    }

    /// AGG-007 — fixed-slot reconstruction is transactional under concurrent disposal.
    func testAgg007AggregateReconstructSerializesConcurrentParentDisposal() throws {
        let candidate = try leaf("candidate")
        let disposalEntered = DispatchSemaphore(value: 0)
        let releaseDisposal = DispatchSemaphore(value: 0)
        let disposalCompleted = DispatchSemaphore(value: 0)
        var calls = 0
        let aggregate = AggregateVM1<ComponentVMBase>(
            name: "aggregate",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            factory1: {
                calls += 1
                return calls == 1
                    ? BlockingAggregateSlot(
                        "old", entered: disposalEntered, release: releaseDisposal)
                    : candidate
            }
        )
        try aggregate.construct()
        let results = AggregateRaceResults()
        let reconstruction = AggregateRaceAttempt(aggregate, results: results)
        let disposal = AggregateDisposeAttempt(aggregate, completed: disposalCompleted)
        let group = DispatchGroup()

        group.enter()
        DispatchQueue.global().async {
            reconstruction.run()
            group.leave()
        }
        XCTAssertEqual(disposalEntered.wait(timeout: .now() + hangGuard), .success)
        group.enter()
        DispatchQueue.global().async {
            disposal.run()
            group.leave()
        }
        // Release the previous slot only once the foreign disposal request has
        // landed, so it lands after the first check and before the final one.
        let requestDeadline = Date().addingTimeInterval(hangGuard)
        while !aggregate._isDisposalRequested() && Date() < requestDeadline {
            Thread.sleep(forTimeInterval: 0.001)
        }
        XCTAssertTrue(aggregate._isDisposalRequested(), "the foreign disposal was never requested")
        XCTAssertEqual(disposalCompleted.wait(timeout: .now() + 0.05), .timedOut)
        releaseDisposal.signal()

        XCTAssertEqual(group.wait(timeout: .now() + hangGuard * 2), .success)
        XCTAssertEqual(results.successes, 1)
        XCTAssertTrue(results.errors.isEmpty)
        XCTAssertEqual(aggregate.status, .disposed)
        XCTAssertEqual(candidate.status, .disposed)
        XCTAssertFalse(
            aggregate.component1 === candidate, "the candidate was committed to the slot")
    }

    /// COMP-038 — Adding an owned child transfers it between composite/group parents.
    ///
    /// Covers both directions (composite→group, group→composite): the
    /// `Constructed` child keeps its status, its parent link (and therefore
    /// parent-derived selection) denotes only the destination, and a stale
    /// removal against the old parent cannot clear the new link.
    func testComp038AddingOwnedChildTransfersMembership() throws {
        // Composite source → group destination.
        let child = try leaf("child")
        try child.construct()
        let oldParent = try CompositeVM<ComponentVM>.builder()
            .name("old").withNullServices().children { [] }.build()
        let newParent = try GroupVM<ComponentVM>.builder()
            .name("new").withNullServices().children { [] }.build()
        try oldParent.addResult(child).get()
        oldParent.current = child
        XCTAssertTrue(child.isCurrent)

        try newParent.addResult(child).get()

        XCTAssertEqual(oldParent.count, 0)
        XCTAssertEqual(newParent.count, 1)
        XCTAssertTrue(newParent.at(0) === child)
        XCTAssertEqual(child.status, .constructed)
        XCTAssertTrue(child._ownershipParent?.ownershipOwner === newParent)
        XCTAssertNil(oldParent.current)
        XCTAssertFalse(child.isCurrent)
        XCTAssertFalse(child.canSelect(), "a group parent exposes no selection slot")
        XCTAssertFalse(child.canDeselect())
        XCTAssertFalse(oldParent.remove(child), "stale removal against old must be a no-op")
        XCTAssertEqual(newParent.count, 1)
        XCTAssertTrue(newParent.at(0) === child)
        XCTAssertTrue(child._ownershipParent?.ownershipOwner === newParent)

        // Group source → composite destination.
        let moving = try leaf("moving")
        try moving.construct()
        let groupOld = try GroupVM<ComponentVM>.builder()
            .name("group-old").withNullServices().children { [] }.build()
        let compositeNew = try CompositeVM<ComponentVM>.builder()
            .name("composite-new").withNullServices().children { [] }.build()
        try groupOld.addResult(moving).get()

        try compositeNew.addResult(moving).get()

        XCTAssertEqual(groupOld.count, 0)
        XCTAssertEqual(compositeNew.count, 1)
        XCTAssertTrue(compositeNew.at(0) === moving)
        XCTAssertEqual(moving.status, .constructed)
        XCTAssertTrue(moving._ownershipParent?.ownershipOwner === compositeNew)
        XCTAssertTrue(moving.canSelect(), "selection now delegates to the composite parent")
        moving.select()
        XCTAssertTrue(compositeNew.current === moving)
        XCTAssertTrue(moving.isCurrent)
        XCTAssertFalse(groupOld.remove(moving), "stale removal against old must be a no-op")
        XCTAssertEqual(compositeNew.count, 1)
        XCTAssertTrue(compositeNew.current === moving)
        XCTAssertTrue(moving.isCurrent)
        XCTAssertTrue(moving._ownershipParent?.ownershipOwner === compositeNew)
    }

    /// COMP-039 — Duplicate ownership and ancestor cycles are rejected.
    ///
    /// Every rejection (duplicate, self-attach, cycle beneath a descendant)
    /// leaves membership, parent link, selection, lifecycle state, and
    /// collection notifications unchanged.
    func testComp039DuplicateAndCycleAreRejected() throws {
        let child = try leaf("child")
        try child.construct()
        let parent = try CompositeVM<ComponentVM>.builder()
            .name("parent").withNullServices().children { [] }.build()
        try parent.addResult(child).get()
        parent.current = child
        var parentEvents = 0
        parent.collectionChanged
            .sink { _ in parentEvents += 1 }
            .store(in: &cancellables)
        if case .failure(.duplicate) = parent.addResult(child) {
            // Expected.
        } else {
            XCTFail("adding the same child twice must report duplicate")
        }
        XCTAssertEqual(parent.count, 1)
        XCTAssertTrue(parent.at(0) === child)
        XCTAssertTrue(child._ownershipParent?.ownershipOwner === parent)
        XCTAssertTrue(parent.current === child)
        XCTAssertTrue(child.isCurrent)
        XCTAssertEqual(child.status, .constructed)
        XCTAssertEqual(parentEvents, 0)

        let group = try GroupVM<ComponentVM>.builder()
            .name("group").withNullServices().children { [] }.build()
        let member = try leaf("member")
        try group.addResult(member).get()
        var groupEvents = 0
        group.collectionChanged
            .sink { _ in groupEvents += 1 }
            .store(in: &cancellables)
        if case .failure(.duplicate) = group.addResult(member) {
            // Expected.
        } else {
            XCTFail("adding the same group child twice must report duplicate")
        }
        XCTAssertEqual(group.count, 1)
        XCTAssertTrue(group.at(0) === member)
        XCTAssertTrue(member._ownershipParent?.ownershipOwner === group)
        XCTAssertEqual(groupEvents, 0)

        // Self-attach is a cycle for both container kinds.
        let selfComposite = CompositeVM<ComponentVMBase>(
            name: "self-composite",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        var selfEvents = 0
        selfComposite.collectionChanged
            .sink { _ in selfEvents += 1 }
            .store(in: &cancellables)
        if case .failure(.cycle) = selfComposite.addResult(selfComposite) {
            // Expected.
        } else {
            XCTFail("attaching a composite to itself must report cycle")
        }
        XCTAssertEqual(selfComposite.count, 0)
        XCTAssertNil(selfComposite._ownershipParent)
        XCTAssertEqual(selfComposite.status, .destructed)
        XCTAssertEqual(selfEvents, 0)
        let selfGroup = GroupVM<ComponentVMBase>(
            name: "self-group",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        if case .failure(.cycle) = selfGroup.addResult(selfGroup) {
            // Expected.
        } else {
            XCTFail("attaching a group to itself must report cycle")
        }
        XCTAssertEqual(selfGroup.count, 0)
        XCTAssertNil(selfGroup._ownershipParent)

        let ancestor = CompositeVM<ComponentVMBase>(
            name: "ancestor",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        let descendant = CompositeVM<ComponentVMBase>(
            name: "descendant",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        try ancestor.addResult(descendant).get()
        var cycleEvents = 0
        ancestor.collectionChanged
            .sink { _ in cycleEvents += 1 }
            .store(in: &cancellables)
        descendant.collectionChanged
            .sink { _ in cycleEvents += 1 }
            .store(in: &cancellables)
        if case .failure(.cycle) = descendant.addResult(ancestor) {
            // Expected.
        } else {
            XCTFail("adding an ancestor beneath its descendant must report cycle")
        }
        XCTAssertEqual(ancestor.count, 1)
        XCTAssertTrue(ancestor.at(0) === descendant)
        XCTAssertTrue(descendant._ownershipParent === ancestor)
        XCTAssertNil(ancestor._ownershipParent)
        XCTAssertEqual(descendant.count, 0)
        XCTAssertEqual(cycleEvents, 0)
    }

    /// COMP-040 — A failed destination attach restores exact old membership/current state.
    func testComp040FailedAttachRollsBackOldParentState() throws {
        var destination: CompositeVM<ThrowingOwnershipChild>!
        var child: ThrowingOwnershipChild!
        var reentrantRemovalAccepted = true
        child = ThrowingOwnershipChild(
            "child",
            shouldFail: {
                reentrantRemovalAccepted = destination.remove(child)
                return true
            })
        let oldParent = CompositeVM<ThrowingOwnershipChild>(
            name: "old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        destination = CompositeVM<ThrowingOwnershipChild>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            autoConstructOnAdd: true
        )
        try oldParent.addResult(child).get()
        oldParent.current = child
        try destination.construct()

        if case .failure(.attachmentFailed) = destination.addResult(child) {
            // Expected.
        } else {
            XCTFail("failed child construction must report attachmentFailed")
        }

        XCTAssertEqual(oldParent.count, 1)
        XCTAssertTrue(oldParent.at(0) === child)
        XCTAssertTrue(oldParent.current === child)
        XCTAssertEqual(destination.count, 0)
        XCTAssertFalse(
            reentrantRemovalAccepted,
            "a candidate hook cannot mutate destination membership mid-transaction"
        )
    }

    /// COMP-040 — successful factory child construction followed by destination
    /// disposal restores the child's original destructed state and empty membership.
    func testComp040PopulationDisposalRollsBackConstructedChild() throws {
        var destination: CompositeVM<ComponentVM>!
        let child = try ComponentVM.builder()
            .name("population-child")
            .withNullServices()
            .onConstruct { destination.dispose() }
            .build()
        destination = CompositeVM<ComponentVM>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { [child] }
        )

        XCTAssertThrowsError(try destination.construct())
        XCTAssertEqual(destination.count, 0)
        XCTAssertEqual(child.status, .destructed)
        XCTAssertEqual(destination.status, .disposed)
    }

    /// COMP-040 — old-parent disposal waits until successful transfer commit.
    func testComp040DefersOldCompositeDisposalUntilTransferCommits() throws {
        var oldParent: CompositeVM<ThrowingOwnershipChild>!
        let child = ThrowingOwnershipChild(
            "child",
            shouldFail: {
                oldParent.dispose()
                return false
            })
        oldParent = CompositeVM<ThrowingOwnershipChild>(
            name: "old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        let destination = GroupVM<ThrowingOwnershipChild>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            autoConstructOnAdd: true
        )
        try oldParent.addResult(child).get()
        try destination.construct()

        try destination.addResult(child).get()

        XCTAssertEqual(oldParent.status, .disposed)
        XCTAssertEqual(oldParent.count, 0)
        XCTAssertEqual(destination.count, 1)
        XCTAssertTrue(destination.at(0) === child)
        XCTAssertEqual(child.status, .constructed)
        XCTAssertTrue(child._ownershipParent?.ownershipOwner === destination)
    }

    /// COMP-040 — rollback restores membership before deferred old-parent disposal.
    func testComp040RollsBackBeforeDeferredOldGroupDisposal() throws {
        var oldParent: GroupVM<ThrowingOwnershipChild>!
        let child = ThrowingOwnershipChild(
            "child",
            shouldFail: {
                oldParent.dispose()
                return true
            })
        oldParent = GroupVM<ThrowingOwnershipChild>(
            name: "old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        let destination = CompositeVM<ThrowingOwnershipChild>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            autoConstructOnAdd: true
        )
        try oldParent.addResult(child).get()
        try destination.construct()

        if case .failure(.attachmentFailed) = destination.addResult(child) {
            // Expected.
        } else {
            XCTFail("failed child construction must report attachmentFailed")
        }

        XCTAssertEqual(oldParent.status, .disposed)
        XCTAssertEqual(oldParent.count, 1)
        XCTAssertTrue(oldParent.at(0) === child)
        XCTAssertEqual(destination.count, 0)
        XCTAssertEqual(child.status, .disposed)
        XCTAssertTrue(child._ownershipParent?.ownershipOwner === oldParent)
    }

    /// COMP-040 — Lazy population rollback restores earlier transfers and is retryable.
    func testComp040LazyPopulationRollsBackAsOneTransaction() throws {
        let first = ThrowingOwnershipChild("first", shouldFail: { false })
        let blocker = ThrowingOwnershipChild("bulk-failing")
        let oldParent = CompositeVM<ThrowingOwnershipChild>(
            name: "bulk-old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        try oldParent.addResult(first).get()
        var batch = [first, blocker]
        let destination = GroupVM<ThrowingOwnershipChild>(
            name: "bulk-destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { batch }
        )
        var events: [String] = []
        oldParent.collectionChanged
            .sink { _ in events.append("old") }
            .store(in: &cancellables)
        destination.collectionChanged
            .sink { _ in events.append("new") }
            .store(in: &cancellables)

        XCTAssertThrowsError(try destination.construct()) { error in
            guard let ownershipError = error as? ContainerOwnershipError,
                case .attachmentFailed = ownershipError
            else {
                return XCTFail("expected attachmentFailed, got \(error)")
            }
        }

        XCTAssertEqual(oldParent.count, 1)
        XCTAssertTrue(oldParent.at(0) === first)
        XCTAssertEqual(first.status, .destructed)
        XCTAssertEqual(destination.count, 0)
        XCTAssertEqual(events, [])
        batch = []
        try destination.construct()
        XCTAssertEqual(destination.count, 0)
    }

    /// COMP-040 — A reservation failure cannot remove an existing destination child.
    func testComp040ReservationFailurePreservesPreexistingDestinationChildren() throws {
        let compositeMoving = ThrowingOwnershipChild("composite-moving", shouldFail: { false })
        let compositeBlocker = ThrowingOwnershipChild("composite-blocker", shouldFail: { false })
        let compositeOld = CompositeVM<ThrowingOwnershipChild>(
            name: "composite-old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        try compositeOld.addResult(compositeMoving).get()
        var compositeCandidates: [ThrowingOwnershipChild] = []
        let compositeDestination = CompositeVM<ThrowingOwnershipChild>(
            name: "composite-destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { compositeCandidates }
        )
        try compositeDestination.addResult(compositeBlocker).get()
        compositeCandidates = [compositeMoving, compositeBlocker]

        XCTAssertThrowsError(try compositeDestination.construct())
        XCTAssertEqual(compositeDestination.count, 1)
        XCTAssertTrue(compositeDestination.at(0) === compositeBlocker)
        XCTAssertTrue(compositeBlocker._ownershipParent === compositeDestination)
        XCTAssertEqual(compositeOld.count, 1)
        XCTAssertTrue(compositeOld.at(0) === compositeMoving)

        let groupMoving = ThrowingOwnershipChild("group-moving", shouldFail: { false })
        let groupBlocker = ThrowingOwnershipChild("group-blocker", shouldFail: { false })
        let groupOld = CompositeVM<ThrowingOwnershipChild>(
            name: "group-old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        try groupOld.addResult(groupMoving).get()
        var groupCandidates: [ThrowingOwnershipChild] = []
        let groupDestination = GroupVM<ThrowingOwnershipChild>(
            name: "group-destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { groupCandidates }
        )
        try groupDestination.addResult(groupBlocker).get()
        groupCandidates = [groupMoving, groupBlocker]

        XCTAssertThrowsError(try groupDestination.construct())
        XCTAssertEqual(groupDestination.count, 1)
        XCTAssertTrue(groupDestination.at(0) === groupBlocker)
        XCTAssertTrue(groupBlocker._ownershipParent?.ownershipOwner === groupDestination)
        XCTAssertEqual(groupOld.count, 1)
        XCTAssertTrue(groupOld.at(0) === groupMoving)
    }

    /// COMP-040 — a deferred old-parent disposal whose cleanup fails runs only
    /// after the committed `old:Remove(c)`; the transfer result stays success.
    ///
    /// Swift disposal is infallible (`dispose()` does not throw and owned
    /// cleanups are best-effort), so the failure has no surfacing channel; the
    /// observable guarantee is that the failing disposal neither precedes the
    /// committed removal nor turns the committed transfer into a failure.
    func testComp040DeferredDisposalFailureFollowsCommittedTransfer() throws {
        var oldParent: CompositeVM<ThrowingOwnershipChild>!
        var log: [String] = []
        let child = ThrowingOwnershipChild(
            "child",
            shouldFail: {
                oldParent.dispose()
                log.append("dispose-requested")
                return false
            })
        oldParent = CompositeVM<ThrowingOwnershipChild>(
            name: "old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        oldParent.own {
            log.append("cleanup")
            throw OwnershipTestError.disposeFailed
        }
        let destination = GroupVM<ThrowingOwnershipChild>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            autoConstructOnAdd: true
        )
        try oldParent.addResult(child).get()
        try destination.construct()
        oldParent.collectionChanged
            .sink { event in
                if event.action == .remove {
                    log.append("old:remove old=\(oldParent.count) new=\(destination.count)")
                }
            }
            .store(in: &cancellables)
        destination.collectionChanged
            .sink { event in
                if event.action == .add {
                    log.append("new:add old=\(oldParent.count) new=\(destination.count)")
                }
            }
            .store(in: &cancellables)

        try destination.addResult(child).get()

        XCTAssertEqual(log.first, "dispose-requested")
        XCTAssertTrue(log.contains("old:remove old=0 new=1"))
        XCTAssertTrue(log.contains("new:add old=0 new=1"))
        XCTAssertEqual(log.filter { $0 == "cleanup" }.count, 1)
        let removeIndex = try XCTUnwrap(log.firstIndex(of: "old:remove old=0 new=1"))
        let cleanupIndex = try XCTUnwrap(log.firstIndex(of: "cleanup"))
        XCTAssertLessThan(removeIndex, cleanupIndex, "disposal must wait for committed removal")
        XCTAssertEqual(oldParent.status, .disposed)
        XCTAssertEqual(oldParent.count, 0)
        XCTAssertEqual(destination.count, 1)
        XCTAssertTrue(destination.at(0) === child)
        XCTAssertEqual(child.status, .constructed)
        XCTAssertTrue(child._ownershipParent?.ownershipOwner === destination)
    }

    /// COMP-040 — a committed lazy population stays materialized and is not
    /// evaluated again after a deferred old-parent disposal (with a failing
    /// cleanup) requested from the transfer hook.
    func testComp040CommittedPopulationIsNotReevaluatedAfterDeferredDisposal() throws {
        var oldParent: CompositeVM<ThrowingOwnershipChild>!
        var hookCalls = 0
        let child = ThrowingOwnershipChild(
            "child",
            shouldFail: {
                hookCalls += 1
                if hookCalls == 1 { oldParent.dispose() }
                return false
            })
        oldParent = CompositeVM<ThrowingOwnershipChild>(
            name: "old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        oldParent.own { throw OwnershipTestError.disposeFailed }
        try oldParent.addResult(child).get()
        var factoryCalls = 0
        let destination = CompositeVM<ThrowingOwnershipChild>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: {
                factoryCalls += 1
                return [child]
            }
        )

        try destination.construct()

        XCTAssertEqual(factoryCalls, 1)
        XCTAssertEqual(destination.count, 1)
        XCTAssertTrue(destination.at(0) === child)
        XCTAssertEqual(oldParent.status, .disposed)
        XCTAssertEqual(oldParent.count, 0)
        XCTAssertEqual(child.status, .constructed)
        try destination.destruct()
        try destination.construct()
        XCTAssertEqual(factoryCalls, 1, "a committed population is never re-evaluated")
        XCTAssertEqual(destination.count, 1)
        XCTAssertTrue(destination.at(0) === child)
    }

    /// COMP-040 — when attachment has already failed, that original
    /// construction error is retained after the deferred old-parent disposal
    /// completes, even though the disposal's cleanup also fails.
    func testComp040AttachFailureTakesPrecedenceOverDeferredDisposalFailure() throws {
        var oldParent: GroupVM<ThrowingOwnershipChild>!
        let child = ThrowingOwnershipChild(
            "child",
            shouldFail: {
                oldParent.dispose()
                return true
            })
        oldParent = GroupVM<ThrowingOwnershipChild>(
            name: "old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        var cleanups = 0
        oldParent.own {
            cleanups += 1
            throw OwnershipTestError.disposeFailed
        }
        let destination = CompositeVM<ThrowingOwnershipChild>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            autoConstructOnAdd: true
        )
        try oldParent.addResult(child).get()
        try destination.construct()

        let result = destination.addResult(child)

        guard case .failure(.attachmentFailed(let inner)) = result else {
            return XCTFail("expected attachmentFailed, got \(result)")
        }
        XCTAssertEqual(inner as? OwnershipTestError, .constructFailed)
        XCTAssertEqual(cleanups, 1)
        XCTAssertEqual(oldParent.status, .disposed)
        XCTAssertEqual(oldParent.count, 1)
        XCTAssertTrue(oldParent.at(0) === child)
        XCTAssertEqual(destination.count, 0)
    }

    /// COMP-041 — Successful transfer publishes old remove before destination add.
    ///
    /// Each callback observes committed membership and the new parent link; a
    /// failed destination construction publishes no membership event at all.
    func testComp041TransferPublishesRemoveBeforeAdd() throws {
        let child = try leaf("child")
        let oldParent = try GroupVM<ComponentVM>.builder()
            .name("old").withNullServices().children { [] }.build()
        let destination = try CompositeVM<ComponentVM>.builder()
            .name("destination").withNullServices().children { [] }.build()
        try oldParent.addResult(child).get()

        var order: [String] = []
        func committed() -> Bool {
            oldParent.count == 0 && destination.count == 1 && destination.at(0) === child
                && child._ownershipParent?.ownershipOwner === destination
        }
        oldParent.collectionChanged
            .sink { event in
                if event.action == .remove { order.append("remove:\(committed())") }
            }
            .store(in: &cancellables)
        destination.collectionChanged
            .sink { event in
                if event.action == .add { order.append("add:\(committed())") }
            }
            .store(in: &cancellables)

        try destination.addResult(child).get()

        XCTAssertEqual(order, ["remove:true", "add:true"])

        let failing = ThrowingOwnershipChild("failing")
        let failingOld = CompositeVM<ThrowingOwnershipChild>(
            name: "failing-old",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
        let failingDestination = GroupVM<ThrowingOwnershipChild>(
            name: "failing-destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            autoConstructOnAdd: true
        )
        try failingOld.addResult(failing).get()
        try failingDestination.construct()
        var failureEvents: [String] = []
        failingOld.collectionChanged
            .sink { _ in failureEvents.append("old") }
            .store(in: &cancellables)
        failingDestination.collectionChanged
            .sink { _ in failureEvents.append("new") }
            .store(in: &cancellables)

        if case .failure(.attachmentFailed) = failingDestination.addResult(failing) {
            // Expected.
        } else {
            XCTFail("failed child construction must report attachmentFailed")
        }
        XCTAssertEqual(failureEvents, [])
        XCTAssertEqual(failingOld.count, 1)
        XCTAssertEqual(failingDestination.count, 0)
    }

    func testBulkTransferRemoveCallbackDoesNotRetainOwnershipCoordinator() throws {
        let first = try leaf("first")
        let second = try leaf("second")
        let oldParent = try GroupVM<ComponentVM>.builder()
            .name("old").withNullServices().children { [] }.build()
        let secondOldParent = try GroupVM<ComponentVM>.builder()
            .name("second-old").withNullServices().children { [] }.build()
        try oldParent.addResult(first).get()
        try secondOldParent.addResult(second).get()
        let destination = try GroupVM<ComponentVM>.builder()
            .name("destination").withNullServices().children { [first, second] }.build()

        let unrelated = try leaf("unrelated")
        let unrelatedOld = try GroupVM<ComponentVM>.builder()
            .name("unrelated-old").withNullServices().children { [] }.build()
        try unrelatedOld.addResult(unrelated).get()
        let unrelatedDestination = try GroupVM<ComponentVM>.builder()
            .name("unrelated-destination").withNullServices().children { [] }.build()
        let workerDone = DispatchSemaphore(value: 0)
        var callbackObservedProgress = false
        var callbackStarted = false

        oldParent.collectionChanged
            .sink { event in
                guard event.action == .remove, !callbackStarted else { return }
                callbackStarted = true
                DispatchQueue.global().async {
                    _ = unrelatedDestination.addResult(unrelated)
                    workerDone.signal()
                }
                callbackObservedProgress = workerDone.wait(timeout: .now() + hangGuard) == .success
            }
            .store(in: &cancellables)

        try destination.construct()

        XCTAssertTrue(callbackObservedProgress)
        XCTAssertEqual(unrelatedOld.count, 0)
        XCTAssertEqual(unrelatedDestination.count, 1)
        XCTAssertTrue(unrelatedDestination.at(0) === unrelated)
    }

    func testCollidingBulkWaitDoesNotBlockUnrelatedCallbackTransfer() throws {
        let child = try leaf("child")
        let oldParent = try GroupVM<ComponentVM>.builder()
            .name("old").withNullServices().children { [] }.build()
        try oldParent.addResult(child).get()
        let firstDestination = try GroupVM<ComponentVM>.builder()
            .name("first-destination").withNullServices().children { [] }.build()
        let bulkFactoryEntered = DispatchSemaphore(value: 0)
        let bulkDestination = try GroupVM<ComponentVM>.builder()
            .name("bulk-destination").withNullServices().children {
                bulkFactoryEntered.signal()
                return [child]
            }.build()

        let unrelated = try leaf("unrelated")
        let unrelatedOld = try GroupVM<ComponentVM>.builder()
            .name("unrelated-old").withNullServices().children { [] }.build()
        try unrelatedOld.addResult(unrelated).get()
        let unrelatedDestination = try GroupVM<ComponentVM>.builder()
            .name("unrelated-destination").withNullServices().children { [] }.build()
        let unrelatedDone = DispatchSemaphore(value: 0)
        let bulkDone = DispatchSemaphore(value: 0)
        let errors = OwnershipErrorStore()
        var callbackObservedProgress = false
        var callbackStarted = false

        oldParent.collectionChanged
            .sink { event in
                guard event.action == .remove, !callbackStarted else { return }
                callbackStarted = true
                DispatchQueue.global().async {
                    // Ownership reservations release before the source's
                    // membership transaction fully unwinds (the destination
                    // still emits and closes its transaction after commit), so
                    // this colliding attach can win the child's reservation
                    // while the main-thread transfer is still finishing and be
                    // rejected rather than blocked. Rejection rolls the group
                    // back to Destructed and re-admission is legal, so retry
                    // briefly before recording the error as real.
                    var lastError: Error?
                    let retryDeadline = Date().addingTimeInterval(hangGuard)
                    repeat {
                        do {
                            try bulkDestination.construct()
                            lastError = nil
                            break
                        } catch {
                            lastError = error
                            Thread.sleep(forTimeInterval: 0.002)
                        }
                    } while Date() < retryDeadline
                    if let lastError { errors.append(lastError) }
                    bulkDone.signal()
                }
                _ = bulkFactoryEntered.wait(timeout: .now() + hangGuard)
                Thread.sleep(forTimeInterval: 0.02)
                DispatchQueue.global().async {
                    _ = unrelatedDestination.addResult(unrelated)
                    unrelatedDone.signal()
                }
                callbackObservedProgress =
                    unrelatedDone.wait(timeout: .now() + hangGuard) == .success
            }
            .store(in: &cancellables)

        try firstDestination.addResult(child).get()

        XCTAssertEqual(bulkDone.wait(timeout: .now() + hangGuard * 2), .success)
        XCTAssertTrue(callbackObservedProgress)
        XCTAssertTrue(errors.errors.isEmpty)
        XCTAssertEqual(bulkDestination.count, 1)
        // snapshot().first (not at(0)) so a failed attach reports as an
        // assertion instead of trapping the whole test process.
        XCTAssertTrue(bulkDestination.snapshot().first === child)
        XCTAssertEqual(unrelatedOld.count, 0)
        XCTAssertEqual(unrelatedDestination.count, 1)
        XCTAssertTrue(unrelatedDestination.snapshot().first === unrelated)
    }

    /// COMP-040 — re-entrant structural mutation of either protected container is
    /// rejected before mutation, in both the composite and the group.
    func testComp040PopulationRejectsReentrantMutationInBothContainers() throws {
        var composite: CompositeVM<ThrowingOwnershipChild>!
        var compositeClearAttempted = false
        let compositeChild = ThrowingOwnershipChild(
            "composite-child",
            shouldFail: {
                compositeClearAttempted = true
                composite.clear()
                return false
            })
        composite = CompositeVM<ThrowingOwnershipChild>(
            name: "composite",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { [compositeChild] }
        )

        var group: GroupVM<ThrowingOwnershipChild>!
        var groupClearAttempted = false
        let groupChild = ThrowingOwnershipChild(
            "group-child",
            shouldFail: {
                groupClearAttempted = true
                group.clear()
                return false
            })
        group = GroupVM<ThrowingOwnershipChild>(
            name: "group",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { [groupChild] }
        )

        try composite.construct()
        try group.construct()

        XCTAssertTrue(compositeClearAttempted)
        XCTAssertTrue(groupClearAttempted)
        XCTAssertEqual(composite.count, 1)
        XCTAssertEqual(group.count, 1)
        XCTAssertTrue(composite.at(0) === compositeChild)
        XCTAssertTrue(group.at(0) === groupChild)
    }

    func testPopulationFailsAtOnceDuringAnotherThreadsOpenTransactionOnTheOldParent() throws {
        // The old parent commits its child's transfer, releasing the child's
        // reservation, then publishes `added` while its membership transaction
        // is still open. A population on another thread that moves the child
        // fails at once: the old parent refuses the detach, and the transfer
        // rolls back (ADR-0187). After the transaction ends, it succeeds.
        let addedEntered = DispatchSemaphore(value: 0)
        let releaseAdded = DispatchSemaphore(value: 0)
        let child = try leaf("child")
        let oldParent = GroupVM<ComponentVM>(
            name: "old-parent",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { [child] }
        )
        let blockedOnce = NSLock()
        var blocked = false
        let subscription = oldParent.collectionChanged.sink { _ in
            let first = blockedOnce.withLock { () -> Bool in
                defer { blocked = true }
                return !blocked
            }
            guard first else { return }
            addedEntered.signal()
            _ = releaseAdded.wait(timeout: .now() + hangGuard * 2)
        }
        defer { subscription.cancel() }
        let destination = CompositeVM<ComponentVM>(
            name: "destination",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: { [child] }
        )
        let errors = OwnershipErrorStore()
        let oldParentDone = DispatchSemaphore(value: 0)
        let destinationDone = DispatchSemaphore(value: 0)

        DispatchQueue.global().async {
            do { try oldParent.construct() } catch { errors.append(error) }
            oldParentDone.signal()
        }
        XCTAssertEqual(addedEntered.wait(timeout: .now() + hangGuard), .success)
        DispatchQueue.global().async {
            do { try destination.construct() } catch { errors.append(error) }
            destinationDone.signal()
        }

        let destinationFinished = destinationDone.wait(timeout: .now() + 2)
        XCTAssertEqual(
            destinationFinished, .success, "the destination must not wait for the open transaction")
        XCTAssertEqual(errors.errors.count, 1, "\(errors.errors)")
        XCTAssertTrue(
            errors.errors.allSatisfy(isMembershipTransactionInProgress), "\(errors.errors)")
        XCTAssertEqual(destination.status, .destructed)
        XCTAssertEqual(destination.count, 0)
        releaseAdded.signal()
        XCTAssertEqual(oldParentDone.wait(timeout: .now() + hangGuard), .success)
        if destinationFinished != .success { _ = destinationDone.wait(timeout: .now() + hangGuard) }
        XCTAssertEqual(oldParent.count, 1)
        XCTAssertTrue(child._parent != nil && child._parent !== destination)

        try destination.construct()
        XCTAssertEqual(oldParent.count, 0)
        XCTAssertEqual(destination.count, 1)
        XCTAssertTrue(destination.snapshot().first === child)
    }

    /// Whether `error` is the "membership transaction in progress" refusal.
    private func isMembershipTransactionInProgress(_ error: Error) -> Bool {
        guard case ContainerOwnershipError.attachmentFailed(let inner) = error else { return false }
        return inner is ContainerMembershipTransactionError
    }

    func testMembershipWaitGraphRefusesTheEdgeThatClosesACycle() {
        // Opposing populations would each wait for the other's transaction,
        // so the shared wait graph refuses the closing edge (#551).
        let graph = ThreadWaitGraph()
        let a: UInt64 = 1
        let b: UInt64 = 2
        let c: UInt64 = 3
        let resource = ObjectIdentifier(graph)

        XCTAssertTrue(graph.beginWait(caller: a, owner: b, resource: resource))
        XCTAssertTrue(graph.beginWait(caller: b, owner: c, resource: resource))
        XCTAssertFalse(
            graph.beginWait(caller: c, owner: a, resource: resource), "c -> a closes a -> b -> c")
        XCTAssertFalse(
            graph.beginWait(caller: b, owner: a, resource: resource), "b -> a closes a -> b")

        graph.endWait(caller: a)
        XCTAssertTrue(graph.beginWait(caller: c, owner: a, resource: resource), "a no longer waits")
    }

    func testWaitGraphReleaseEndsOnlyTheEdgesOnThatResource() {
        // The owner of one resource may still hold another, so releasing the
        // first must keep a real cycle through the second visible (#703).
        let graph = ThreadWaitGraph()
        let a: UInt64 = 1
        let b: UInt64 = 2
        let c: UInt64 = 3
        let hub = NSObject()
        let container = NSObject()

        XCTAssertTrue(graph.beginWait(caller: a, owner: c, resource: ObjectIdentifier(hub)))
        XCTAssertTrue(graph.beginWait(caller: b, owner: c, resource: ObjectIdentifier(container)))
        graph.release(resource: ObjectIdentifier(hub))

        XCTAssertTrue(
            graph.beginWait(caller: c, owner: a, resource: ObjectIdentifier(container)),
            "a no longer waits")
        graph.endWait(caller: c)
        XCTAssertFalse(
            graph.beginWait(caller: c, owner: b, resource: ObjectIdentifier(hub)),
            "b still waits on c")
    }

    func testReversedConcurrentPopulationCompletesWithoutSplitOwnership() throws {
        let first = try leaf("first")
        let second = try leaf("second")
        let factoryAEntered = DispatchSemaphore(value: 0)
        let factoryBEntered = DispatchSemaphore(value: 0)
        let destinationA = CompositeVM<ComponentVM>(
            name: "destination-a",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: {
                factoryAEntered.signal()
                _ = factoryBEntered.wait(timeout: .now() + hangGuard)
                return [first, second]
            }
        )
        let destinationB = GroupVM<ComponentVM>(
            name: "destination-b",
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            childrenFactory: {
                factoryBEntered.signal()
                _ = factoryAEntered.wait(timeout: .now() + hangGuard)
                return [second, first]
            }
        )
        let errors = OwnershipErrorStore()
        let done = DispatchGroup()

        done.enter()
        DispatchQueue.global().async {
            defer { done.leave() }
            do { try destinationA.construct() } catch { errors.append(error) }
        }
        done.enter()
        DispatchQueue.global().async {
            defer { done.leave() }
            do { try destinationB.construct() } catch { errors.append(error) }
        }

        XCTAssertEqual(done.wait(timeout: .now() + hangGuard * 2), .success)
        // The second population either finds the first one's transaction
        // ended and moves both children, or fails at once (ADR-0187).
        XCTAssertLessThanOrEqual(errors.errors.count, 1, "\(errors.errors)")
        XCTAssertTrue(
            errors.errors.allSatisfy(isMembershipTransactionInProgress), "\(errors.errors)")
        XCTAssertEqual([destinationA.count, destinationB.count].sorted(), [0, 2])
        XCTAssertEqual(
            destinationA.snapshot().filter { $0 === first || $0 === second }.count
                + destinationB.snapshot().filter { $0 === first || $0 === second }.count,
            2
        )
    }

    /// COMP-040 — a population whose compensation also fails reports both
    /// failures: the original construct failure and the first destruct
    /// failure of the compensation (ADR-0218 rule 1, #1305).
    func testComp040PopulationSurfacesLifecycleCompensationFailure() {
        for kind in ["composite", "group"] {
            let first = CompensatingOwnershipChild("first", failDestruct: true)
            let blocker = CompensatingOwnershipChild("blocker", failConstruct: true)
            let destination: ComponentVMBase =
                kind == "composite"
                ? CompositeVM<CompensatingOwnershipChild>(
                    name: "destination",
                    hub: NullMessageHub.shared,
                    dispatcher: NullDispatcher.shared,
                    childrenFactory: { [first, blocker] }
                )
                : GroupVM<CompensatingOwnershipChild>(
                    name: "destination",
                    hub: NullMessageHub.shared,
                    dispatcher: NullDispatcher.shared,
                    childrenFactory: { [first, blocker] }
                )

            XCTAssertThrowsError(try destination.construct(), kind) { error in
                guard let ownershipError = error as? ContainerOwnershipError,
                    case .attachmentFailed(let underlying) = ownershipError,
                    let rollback = underlying as? ContainerRollbackError
                else {
                    return XCTFail("\(kind): expected ContainerRollbackError, got \(error)")
                }
                XCTAssertEqual(
                    rollback.originalError as? OwnershipTestError, .constructFailed, kind)
                XCTAssertEqual(
                    rollback.compensationError as? OwnershipTestError, .destructFailed, kind
                )
            }
            XCTAssertNil(first._ownershipParent, kind)
            XCTAssertNil(blocker._ownershipParent, kind)
        }
    }

    /// COMP-040 — an add, insert or index replacement whose compensation
    /// also fails reports both failures (ADR-0218 rule 1, #1305). The
    /// child's construct hook disposes the destination, so the change fails
    /// after the child is `Constructed`; the compensating destruct fails.
    func testComp040RollbackErrorCarriesOriginalAndCompensationFailures() throws {
        for kind in ["composite", "group"] {
            for operation in ["add", "insert", "replace"] {
                let label = "\(kind) \(operation)"
                var destination: ComponentVMBase!
                let existing = CompensatingOwnershipChild("existing")
                let child = RollbackProbeChild("child") { destination.dispose() }
                let change: () -> Result<Void, ContainerOwnershipError>
                if kind == "composite" {
                    let composite = CompositeVM<ComponentVMBase>(
                        name: "destination",
                        hub: NullMessageHub.shared,
                        dispatcher: NullDispatcher.shared,
                        autoConstructOnAdd: true
                    )
                    try composite.addResult(existing).get()
                    destination = composite
                    change = {
                        switch operation {
                        case "add": return composite.addResult(child)
                        case "insert": return composite.insertResult(child, at: 0)
                        default: return composite.replaceResult(at: 0, with: child)
                        }
                    }
                } else {
                    let group = GroupVM<ComponentVMBase>(
                        name: "destination",
                        hub: NullMessageHub.shared,
                        dispatcher: NullDispatcher.shared,
                        autoConstructOnAdd: true
                    )
                    try group.addResult(existing).get()
                    destination = group
                    change = {
                        switch operation {
                        case "add": return group.addResult(child)
                        case "insert": return group.insertResult(child, at: 0)
                        default: return group.replaceResult(at: 0, with: child)
                        }
                    }
                }
                try destination.construct()

                let result = change()

                guard case .failure(.attachmentFailed(let inner)) = result,
                    let rollback = inner as? ContainerRollbackError
                else {
                    XCTFail("\(label): expected ContainerRollbackError, got \(result)")
                    continue
                }
                guard
                    case .attachmentFailed(let original)? =
                        rollback.originalError as? ContainerOwnershipError
                else {
                    XCTFail("\(label): unexpected original \(rollback.originalError)")
                    continue
                }
                // The original failure is the container's disposal-refusal marker
                // (ContainerDisposalAdmissionError), not the compensation failure.
                XCTAssertTrue(original is ContainerDisposalAdmissionError, label)
                XCTAssertEqual(
                    rollback.compensationError as? OwnershipTestError, .destructFailed, label
                )
                XCTAssertNil(child._ownershipParent, label)
                XCTAssertEqual(destination.status, .disposed, label)
            }
        }
    }

    /// COMP-057 — a disposed composite or group refuses membership changes.
    ///
    /// After disposal, `add`, `remove`, `clear` and `move` are refused: no
    /// member, order, parent link or current child changes, and no
    /// collection message reaches the hub.
    func testComp057DisposedContainerRefusesMembershipChanges() throws {
        let hub = MessageHub()
        func child(_ name: String) -> ComponentVM {
            ComponentVM(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
        }
        let composite = CompositeVM<ComponentVMBase>(
            name: "composite", hub: hub, dispatcher: ImmediateDispatcher.shared
        )
        let a = child("a")
        let b = child("b")
        try composite.addResult(a).get()
        try composite.addResult(b).get()
        composite.current = a
        let group = GroupVM<ComponentVMBase>(
            name: "group", hub: hub, dispatcher: ImmediateDispatcher.shared
        )
        let x = child("x")
        let y = child("y")
        try group.addResult(x).get()
        try group.addResult(y).get()
        let c = child("c")
        let d = child("d")

        composite.dispose()
        group.dispose()
        var messages: [CollectionChangedMessage<ComponentVMBase>] = []
        hub.messages
            .compactMap { $0 as? CollectionChangedMessage<ComponentVMBase> }
            .sink { messages.append($0) }
            .store(in: &cancellables)

        if case .failure(.attachmentFailed) = composite.addResult(c) {
            // Expected.
        } else {
            XCTFail("a disposed composite must refuse add")
        }
        XCTAssertFalse(composite.remove(a))
        composite.clear()
        XCTAssertThrowsError(try composite.move(from: 0, to: 1))
        if case .failure(.attachmentFailed) = group.addResult(d) {
            // Expected.
        } else {
            XCTFail("a disposed group must refuse add")
        }
        XCTAssertFalse(group.remove(x))
        group.clear()
        XCTAssertThrowsError(try group.move(from: 0, to: 1))

        XCTAssertEqual(composite.count, 2)
        XCTAssertTrue(composite.at(0) === a)
        XCTAssertTrue(composite.at(1) === b)
        XCTAssertEqual(group.count, 2)
        XCTAssertTrue(group.at(0) === x)
        XCTAssertTrue(group.at(1) === y)
        XCTAssertNil(c._ownershipParent)
        XCTAssertNil(d._ownershipParent)
        XCTAssertTrue(messages.isEmpty)
    }
}

/// A child whose construct hook runs `onConstruct` and whose destruct hook
/// always fails.
private final class RollbackProbeChild: ComponentVMBase {
    init(_ name: String, onConstruct: @escaping () -> Void) {
        super.init(
            name: name,
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared,
            onConstruct: onConstruct,
            onDestruct: { throw OwnershipTestError.destructFailed }
        )
    }
}
