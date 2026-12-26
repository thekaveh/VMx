import Combine
//
// Expand/collapse conformance tests — EXP-001..011
// (spec/14-capabilities.md §2.2, spec/13-tree-utilities.md, spec/05 §8).
//
// EXP-001..004 exercise the existing `ExpandableState` composition helper;
// EXP-005 exercises `walkExpanded`, which prunes at collapsed Expandable nodes;
// EXP-006..008 exercise the helper's expansion commands (ADR-0159).
// EXP-009 checks that a change subscriber does not stop the command triggers;
// EXP-010 checks setExpanded(_:), and EXP-011 the order of a nested change.
//
// Ports langs/typescript/tests/conformance/expandCollapse.test.ts.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

// MARK: - EXP-005 test fixture

/// A minimal container node that is both `Expandable` and `_TreeContainer`.
/// Used exclusively in the EXP-005 tree-pruning test.
private final class ExpandableComposite: ComponentVMBase, Expandable, _TreeContainer {
    private var _children: [ComponentVMBase]
    private var _expanded: Bool

    init(_ name: String, children: [ComponentVMBase], expanded: Bool) {
        _children = children
        _expanded = expanded
        super.init(
            name: name,
            hub: NullMessageHub.shared,
            dispatcher: NullDispatcher.shared
        )
    }

    // Expandable
    var isExpanded: Bool { _expanded }
    func canExpand() -> Bool { !_expanded }
    func expand() { _expanded = true }

    // _TreeContainer
    var childComponents: [ComponentVMBase] { _children }
}

// MARK: - Tests

class ExpandCollapseTests: XCTestCase {

    /// EXP-001 — fresh ExpandableState defaults to collapsed; canExpand true, canCollapse false.
    func testExp001DefaultsToCollapsed() {
        let state = ExpandableState()
        XCTAssertFalse(state.isExpanded)
        XCTAssertTrue(state.canExpand())
        XCTAssertFalse(state.canCollapse())
    }

    /// EXP-002 — expand() transitions to true and emits exactly one isExpandedChanged(true); repeat expand() is a no-op.
    func testExp002ExpandEmitsOnce() {
        let state = ExpandableState()
        var emissions: [Bool] = []
        let cancel = state.isExpandedChanged.sink { emissions.append($0) }

        state.expand()
        XCTAssertTrue(state.isExpanded)
        XCTAssertEqual(emissions, [true], "expand() must emit exactly one true")

        // Idempotent: second expand() is guarded — no further emission.
        state.expand()
        XCTAssertEqual(emissions, [true], "repeat expand() must not emit again")

        cancel.cancel()
    }

    /// EXP-003 — collapse() on an expanded state transitions to false and emits exactly one isExpandedChanged(false).
    func testExp003CollapseEmitsOnce() {
        let state = ExpandableState(initiallyExpanded: true)
        var emissions: [Bool] = []
        let cancel = state.isExpandedChanged.sink { emissions.append($0) }

        state.collapse()
        XCTAssertFalse(state.isExpanded)
        XCTAssertEqual(emissions, [false], "collapse() must emit exactly one false")

        cancel.cancel()
    }

    /// EXP-004 — toggleExpansion() alternates state; two toggles return to initial; third yields true.
    func testExp004ToggleAlternates() {
        let state = ExpandableState()
        state.toggleExpansion()
        XCTAssertTrue(state.isExpanded)
        state.toggleExpansion()
        XCTAssertFalse(state.isExpanded, "two toggles must return to initial collapsed state")
        state.toggleExpansion()
        XCTAssertTrue(state.isExpanded, "third toggle must yield expanded")
    }

    /// EXP-005 — walkExpanded prunes children of collapsed Expandable nodes; non-Expandable nodes are always descended.
    func testExp005WalkExpandedPrunesCollapsed() throws {
        // Leaves
        let a = try! ComponentVM.builder().name("a").withNullServices().build()
        let b1 = try! ComponentVM.builder().name("b1").withNullServices().build()
        let b2 = try! ComponentVM.builder().name("b2").withNullServices().build()

        // b is Expandable and collapsed → its children (b1, b2) must be pruned.
        let b = ExpandableComposite("b", children: [b1, b2], expanded: false)
        // root is Expandable and expanded → its children (a, b) ARE visited.
        let root = ExpandableComposite("root", children: [a, b], expanded: true)

        let result = try walkExpanded(root)
        XCTAssertTrue(result.contains { $0 === root }, "root must appear")
        XCTAssertTrue(result.contains { $0 === a }, "a must appear (root is expanded)")
        XCTAssertTrue(result.contains { $0 === b }, "b must appear (root is expanded)")
        XCTAssertFalse(result.contains { $0 === b1 }, "b1 must be pruned (b is collapsed)")
        XCTAssertFalse(result.contains { $0 === b2 }, "b2 must be pruned (b is collapsed)")
        XCTAssertEqual(result.map(\.name), ["root", "a", "b"])

        // After expanding b, its children appear.
        b.expand()
        let expanded = try walkExpanded(root)
        XCTAssertEqual(expanded.map(\.name), ["root", "a", "b", "b1", "b2"])
    }

    /// EXP-006 — expansion command predicates track the can* checks, and each command's canExecuteChanged fires once per effective expansion change.
    func testExp006CommandPredicatesTrackCanChecks() {
        let state = ExpandableState()
        let expand = state.expandCommand
        let collapse = state.collapseCommand
        let toggle = state.toggleExpansionCommand
        var counts = [0, 0, 0]
        var cancellables: [AnyCancellable] = []
        for (index, command) in [expand, collapse, toggle].enumerated() {
            cancellables.append(command.canExecuteChanged.sink { counts[index] += 1 })
        }

        XCTAssertTrue(expand.canExecute())
        XCTAssertFalse(collapse.canExecute())
        XCTAssertTrue(toggle.canExecute())

        state.expand()
        XCTAssertEqual(counts, [1, 1, 1])
        XCTAssertFalse(expand.canExecute())
        XCTAssertTrue(collapse.canExecute())
        XCTAssertTrue(toggle.canExecute())

        state.expand()  // a no-op verb is not an expansion change
        XCTAssertEqual(counts, [1, 1, 1])

        state.collapse()
        XCTAssertEqual(counts, [2, 2, 2])
        XCTAssertTrue(expand.canExecute())
        XCTAssertFalse(collapse.canExecute())

        XCTAssertTrue(state.expandCommand === expand)
        XCTAssertTrue(state.collapseCommand === collapse)
        XCTAssertTrue(state.toggleExpansionCommand === toggle)
        cancellables.forEach { $0.cancel() }
    }

    /// EXP-007 — executing each expansion command performs its verb.
    func testExp007ExecutingCommandsPerformsVerbs() {
        let state = ExpandableState()
        var observed: [Bool] = []
        let cancel = state.isExpandedChanged.sink { observed.append($0) }

        state.expandCommand.execute()
        XCTAssertTrue(state.isExpanded)
        state.expandCommand.execute()  // the predicate is false while expanded
        XCTAssertEqual(observed, [true])

        state.collapseCommand.execute()
        XCTAssertFalse(state.isExpanded)
        state.collapseCommand.execute()
        XCTAssertEqual(observed, [true, false])

        state.toggleExpansionCommand.execute()
        XCTAssertTrue(state.isExpanded)
        state.toggleExpansionCommand.execute()
        XCTAssertFalse(state.isExpanded)
        XCTAssertEqual(observed, [true, false, true, false])
        cancel.cancel()
    }

    /// EXP-008 — disposing the helper makes its expansion commands inert, including commands first read after disposal.
    func testExp008HelperDisposeMakesCommandsInert() {
        let state = ExpandableState()
        let commands = [state.expandCommand, state.collapseCommand, state.toggleExpansionCommand]
        var observed: [Bool] = []
        let cancel = state.isExpandedChanged.sink { observed.append($0) }

        state.dispose()

        for command in commands {
            XCTAssertFalse(command.canExecute())
            command.execute()
        }
        XCTAssertFalse(state.isExpanded)
        XCTAssertEqual(observed, [])

        let late = ExpandableState()
        late.dispose()
        for command in [late.expandCommand, late.collapseCommand, late.toggleExpansionCommand] {
            XCTAssertFalse(command.canExecute())
            command.execute()
        }
        XCTAssertFalse(late.isExpanded)
        XCTAssertTrue(late.expandCommand === late.expandCommand)
        cancel.cancel()
    }

    /// The cached commands hold the helper weakly, so they do not keep it alive.
    func testExpansionCommandsDoNotRetainTheHelper() {
        weak var weakState: ExpandableState?
        var command: RelayCommand?
        do {
            let state = ExpandableState()
            weakState = state
            command = state.toggleExpansionCommand
        }
        XCTAssertNil(weakState)
        XCTAssertFalse(command?.canExecute() ?? true)
    }

    /// EXP-009 — a change subscriber does not stop the expansion command triggers (Swift subscribers cannot fail)
    func testExp009ChangeSubscriberDoesNotStopTriggers() {
        let state = ExpandableState()
        var values: [Bool] = []
        var signals = 0
        var cancellables = Set<AnyCancellable>()
        state.isExpandedChanged.sink { values.append($0) }.store(in: &cancellables)
        state.expandCommand.canExecuteChanged.sink { signals += 1 }.store(in: &cancellables)

        state.expand()
        state.collapse()

        XCTAssertEqual(values, [true, false])
        XCTAssertEqual(signals, 2)
    }

    /// EXP-010 — setExpanded(_:) sets the state from a Boolean; the current value emits nothing and a call after dispose changes nothing
    func testExp010SetExpandedSetsFromBoolean() {
        let state = ExpandableState()
        var values: [Bool] = []
        var signals = 0
        var cancellables = Set<AnyCancellable>()
        state.isExpandedChanged.sink { values.append($0) }.store(in: &cancellables)
        state.expandCommand.canExecuteChanged.sink { signals += 1 }.store(in: &cancellables)

        state.setExpanded(false)  // already collapsed: no emission, no command change
        XCTAssertFalse(state.isExpanded)
        XCTAssertEqual(values, [])
        XCTAssertEqual(signals, 0)

        state.setExpanded(true)
        state.setExpanded(true)  // already expanded: no emission, no command change
        XCTAssertTrue(state.isExpanded)
        XCTAssertEqual(values, [true])
        XCTAssertEqual(signals, 1)

        state.setExpanded(false)
        state.setExpanded(false)  // already collapsed: no emission, no command change
        XCTAssertFalse(state.isExpanded)
        XCTAssertEqual(values, [true, false])
        XCTAssertEqual(signals, 2)

        state.dispose()
        let signalsAtDispose = signals
        state.setExpanded(true)
        XCTAssertFalse(state.isExpanded)
        XCTAssertEqual(values, [true, false])
        XCTAssertEqual(signals, signalsAtDispose)
    }

    /// EXP-011 — a change that a subscriber makes is delivered after the first value
    func testExp011NestedChangeIsDeliveredAfterTheFirstOne() {
        let state = ExpandableState()
        var received: [[Bool]] = [[], []]
        var stateInside: [Bool] = []
        var falseSeenInside = false
        var cancellables = Set<AnyCancellable>()
        // Combine does not deliver in subscription order, so the subscriber that
        // receives true first makes the nested change.
        for index in received.indices {
            state.isExpandedChanged.sink { expanded in
                received[index].append(expanded)
                guard expanded, stateInside.isEmpty else { return }
                state.collapse()
                // The state changes at once; only the delivery waits.
                stateInside.append(state.isExpanded)
                falseSeenInside = received.joined().contains(false)
            }.store(in: &cancellables)
        }

        state.expand()

        XCTAssertEqual(received, [[true, false], [true, false]])
        XCTAssertEqual(stateInside, [false])
        XCTAssertFalse(falseSeenInside)
        XCTAssertFalse(state.isExpanded)
    }

    /// A disposal inside a delivery drops the waiting change and completes the
    /// stream once.
    func testDisposalDuringDeliveryDropsTheWaitingChange() {
        let state = ExpandableState()
        var received: [Bool] = []
        var completions = [0, 0]
        var cancellables = Set<AnyCancellable>()
        for index in completions.indices {
            state.isExpandedChanged.sink(
                receiveCompletion: { _ in completions[index] += 1 },
                receiveValue: { expanded in
                    received.append(expanded)
                    state.collapse()
                    state.dispose()
                }
            ).store(in: &cancellables)
        }

        state.expand()
        state.dispose()

        XCTAssertEqual(received.first, true)
        XCTAssertFalse(received.contains(false))
        XCTAssertEqual(completions, [1, 1])
        XCTAssertFalse(state.isExpanded)
    }

    /// A change on another thread during a delivery waits, and it is not lost.
    func testChangeOnAnotherThreadDuringDeliveryWaits() {
        let state = ExpandableState()
        let delivering = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let expanded = DispatchSemaphore(value: 0)
        var received: [Bool] = []
        var released = false
        let subscription = state.isExpandedChanged.sink { value in
            received.append(value)
            guard value else { return }
            delivering.signal()
            released = release.wait(timeout: .now() + hangGuard * 2) == .success
        }

        DispatchQueue.global().async {
            state.expand()
            expanded.signal()
        }
        XCTAssertEqual(delivering.wait(timeout: .now() + hangGuard), .success)
        state.collapse()
        XCTAssertFalse(state.isExpanded)
        release.signal()

        XCTAssertEqual(expanded.wait(timeout: .now() + hangGuard), .success)
        XCTAssertTrue(released, "the call on this thread returns during the delivery")
        XCTAssertEqual(received, [true, false])
        subscription.cancel()
    }
}
