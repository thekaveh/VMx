//
// CompositeThreadingTests.swift — composite foreground-dispatch + async-selection.
//
// Claimed IDs: COMP-006, COMP-009, COMP-010.
//
// Uses ADR-0061 §2.8's `ManualDispatcher` (Sources/VMx/Services/ManualScheduler.swift)
// to assert deferral deterministically: zero deliveries before
// `flushForeground()`, one (or more) after.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest
import Combine
import Foundation
@testable import VMx

final class CompositeThreadingTests: XCTestCase {

    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    // ── COMP-006 ─────────────────────────────────────────────────────────────

    /// COMP-006 — IsCurrent change on the previously-Current child dispatches on
    /// foreground: with `ManualDispatcher`, the committed state flips before
    /// callbacks while its `propertyChanged` delivery remains buffered until
    /// `flushForeground()` is called.
    func testComp006PreviousChildIsCurrentDispatchedOnForeground() throws {
        let hub = MessageHub()
        let dispatcher = ManualDispatcher()
        let vmA = try ComponentVM.builder()
            .name("vmA")
            .services(hub: hub, dispatcher: dispatcher)
            .build()
        let vmB = try ComponentVM.builder()
            .name("vmB")
            .services(hub: hub, dispatcher: dispatcher)
            .build()
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .services(hub: hub, dispatcher: dispatcher)
            .children { [vmA, vmB] }
            .build()
        try composite.construct()

        // Make vmA current. No previous child → no scheduleForeground;
        // vmA._commitIsCurrent(true) and _publishIsCurrent() run synchronously.
        composite.selectChild(vmA)
        XCTAssertTrue(vmA.isCurrent)

        // Subscribe to vmA's propertyChanged BEFORE triggering the deselection.
        var isCurrentChanges: [Bool] = []
        vmA.propertyChanged.sink { propName in
            if propName == "isCurrent" { isCurrentChanges.append(vmA.isCurrent) }
        }
        .store(in: &cancellables)

        // Change current to vmB — commits vmA false, then schedules its delivery.
        composite.selectChild(vmB)

        // Before flush: buffered (zero deliveries on vmA.propertyChanged).
        XCTAssertEqual(
            isCurrentChanges.count, 0,
            "isCurrent emission on previously-current child must be buffered until foreground flush"
        )
        XCTAssertFalse(vmA.isCurrent, "the previous flag must commit before publication")
        XCTAssertTrue(vmB.isCurrent, "the new flag must commit before publication")
        XCTAssertTrue(composite.current === vmB, "composite.current already points to vmB")

        // Advance the foreground scheduler — delivers vmA._publishIsCurrent() for the false commit.
        dispatcher.flushForeground()

        XCTAssertEqual(isCurrentChanges.count, 1, "exactly one isCurrent emission after flush")
        XCTAssertEqual(isCurrentChanges.first, false)
        XCTAssertFalse(vmA.isCurrent)
    }

    // ── COMP-009 ─────────────────────────────────────────────────────────────

    /// COMP-009 — Current setter raises when assigned a non-child. In Swift the
    /// catchable path is `setCurrent(_:)` which throws `CompositeMembershipError`
    /// (VMX-026 / ADR-0053); the `current` property setter traps via
    /// `preconditionFailure` because Swift setters cannot be `throws`.
    func testComp009SetCurrentThrowsOnNonChild() throws {
        let hub = MessageHub()
        let dispatcher = ManualDispatcher()
        let vmA = try ComponentVM.builder()
            .name("vmA")
            .services(hub: hub, dispatcher: dispatcher)
            .build()
        let vmB = try ComponentVM.builder()
            .name("vmB")
            .services(hub: hub, dispatcher: dispatcher)
            .build()
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .services(hub: hub, dispatcher: dispatcher)
            .children { [vmA] }
            .build()
        try composite.construct()

        // vmB is not a child — setCurrent(_:) must throw CompositeMembershipError.
        XCTAssertThrowsError(try composite.setCurrent(vmB)) { error in
            XCTAssertTrue(
                error is CompositeMembershipError,
                "expected CompositeMembershipError, got \(error)"
            )
            // With no pending disposal, the non-member refusal applies (ADR-0217).
            XCTAssertEqual((error as? CompositeMembershipError)?.reason, .nonMember)
        }
        // Current slot must remain unchanged.
        XCTAssertNil(composite.current, "a failed setCurrent must not change the current slot")
    }

    // ── COMP-010 ─────────────────────────────────────────────────────────────

    /// COMP-010 — AsyncSelection defers the Current change to the foreground
    /// scheduler: with `asyncSelection(true)` and `ManualDispatcher`,
    /// `selectChild` does NOT change `current` synchronously; only after
    /// `flushForeground()` is called.
    func testComp010AsyncSelectionDefersCurrentChange() throws {
        let hub = MessageHub()
        let dispatcher = ManualDispatcher()
        let vmA = try ComponentVM.builder()
            .name("vmA")
            .services(hub: hub, dispatcher: dispatcher)
            .build()
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .services(hub: hub, dispatcher: dispatcher)
            .asyncSelection(true)
            .children { [vmA] }
            .build()
        try composite.construct()

        var currentChanges: [PropertyChangedMessage] = []
        var cancellables = Set<AnyCancellable>()
        hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.senderObject === composite && $0.propertyName == "current" }
            .sink { currentChanges.append($0) }
            .store(in: &cancellables)

        composite.selectChild(vmA)

        // With asyncSelection the current change is deferred — not synchronous.
        XCTAssertNil(
            composite.current,
            "current must not change synchronously with asyncSelection(true)"
        )
        XCTAssertFalse(vmA.isCurrent)
        // The hub receives no current change before the foreground dispatch runs.
        XCTAssertTrue(
            currentChanges.isEmpty,
            "no PropertyChangedMessage(current) before the foreground flush"
        )

        // Advancing the foreground scheduler completes the deferred dispatch.
        dispatcher.flushForeground()

        XCTAssertTrue(composite.current === vmA, "current must be vmA after foreground flush")
        XCTAssertTrue(vmA.isCurrent)
        XCTAssertEqual(
            currentChanges.count, 1,
            "exactly one current change is published after the foreground flush"
        )
    }

    /// COMP-010 (TOCTOU) — if the child is removed between `selectChild` and
    /// `flushForeground`, the deferred selection is silently dropped, upholding
    /// the spec/06 §3 invariant that a non-null `current` is always a member.
    func testComp010AsyncSelectionDropsRemovedChild() throws {
        let hub = MessageHub()
        let dispatcher = ManualDispatcher()
        let vmA = try ComponentVM.builder()
            .name("vmA")
            .services(hub: hub, dispatcher: dispatcher)
            .build()
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .services(hub: hub, dispatcher: dispatcher)
            .asyncSelection(true)
            .children { [vmA] }
            .build()
        try composite.construct()

        composite.selectChild(vmA)    // deferred onto foreground
        _ = composite.remove(vmA)     // removed before dispatch fires

        dispatcher.flushForeground()  // TOCTOU guard drops the stale selection

        XCTAssertNil(composite.current, "deferred selection must be dropped if child was removed")
        XCTAssertFalse(vmA.isCurrent)
    }

    /// COMP-026 — a blocked current-flag notification does not stop another thread's
    /// selection: the later assignment completes and exactly the final current child
    /// has its current flag set.
    func testComp026ConcurrentCurrentAssignmentsLeaveOneCurrentFlag() throws {
        let hub = MessageHub()
        let first = try ComponentVM.builder().name("first")
            .services(hub: hub, dispatcher: NullDispatcher.shared).build()
        let second = try ComponentVM.builder().name("second")
            .services(hub: hub, dispatcher: NullDispatcher.shared).build()
        let composite = try CompositeVM<ComponentVM>.builder().name("composite")
            .services(hub: hub, dispatcher: NullDispatcher.shared)
            .children { [first, second] }.build()
        // Children are populated from the factory during _onConstruct(); the
        // composite must be constructed or `_setCurrent` traps on an empty child list.
        try composite.construct()
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let firstDone = DispatchSemaphore(value: 0)
        let secondDone = DispatchSemaphore(value: 0)
        first.propertyChanged.sink { propertyName in
            if propertyName == "isCurrent", first.isCurrent {
                entered.signal()
                release.wait()
            }
        }.store(in: &cancellables)

        DispatchQueue.global().async {
            composite.current = first
            firstDone.signal()
        }
        XCTAssertEqual(entered.wait(timeout: .now() + hangGuard), .success)
        DispatchQueue.global().async {
            composite.current = second
            secondDone.signal()
        }
        XCTAssertEqual(
            secondDone.wait(timeout: .now() + hangGuard),
            .success,
            "consumer notification must not retain the global current coordinator"
        )
        release.signal()
        XCTAssertEqual(firstDone.wait(timeout: .now() + hangGuard), .success)

        XCTAssertTrue(composite.current === second)
        XCTAssertFalse(first.isCurrent)
        XCTAssertTrue(second.isCurrent)
    }

    func testCurrentCallbackDoesNotRetainGlobalCoordinator() throws {
        let leftChild = try ComponentVM.builder().name("left-child")
            .withNullServices().build()
        let rightChild = try ComponentVM.builder().name("right-child")
            .withNullServices().build()
        let workerDone = DispatchSemaphore(value: 0)
        var callbackObservedProgress = false
        var right: CompositeVM<ComponentVM>!
        let left = try CompositeVM<ComponentVM>.builder().name("left")
            .withNullServices().children { [leftChild] }
            .onCurrentChanged { _ in
                DispatchQueue.global().async {
                    right.selectChild(rightChild)
                    workerDone.signal()
                }
                callbackObservedProgress = workerDone.wait(timeout: .now() + hangGuard) == .success
            }.build()
        right = try CompositeVM<ComponentVM>.builder().name("right")
            .withNullServices().children { [rightChild] }.build()
        try left.construct()
        try right.construct()

        left.selectChild(leftChild)

        XCTAssertTrue(callbackObservedProgress)
        XCTAssertTrue(right.current === rightChild)
    }
}
