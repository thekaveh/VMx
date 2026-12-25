//
// The library commands (phase 4, #2140): every command that a VMx library
// class builds for itself runs its predicate untracked and keeps no
// dependency set, and so does the command of `withParameter(_:_:)` (R10.10,
// ADR-0329). A frame that calls their `canExecute()` records their raise node
// only (R10.7). One test per class of the closed list.
//
// The `Tracked` subclasses at the end run the command suites and the suites
// that count the raises of library commands with both switches on, so those
// counts are checked under tracking (R10.10, proposal §7.3).
//
import Combine
import XCTest

@testable import VMx

final class ReactiveLibraryCommandTests: ReactiveCommandTestCase {
    private let hub = MessageHub()

    /// Asserts that each command keeps no dependency set, and that a frame
    /// over its `canExecute()` records its raise node and none of its
    /// predicate's reads (R10.7, R10.10).
    private func assertUntracked(
        _ commands: [Command], file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertFalse(commands.isEmpty, file: file, line: line)
        for command in commands {
            let name = String(describing: type(of: command))
            let probe = RelayCommand.builder().predicate { command.canExecute() || true }.build()
            XCTAssertTrue(probe.canExecute(), file: file, line: line)
            XCTAssertEqual(
                probe.dependencyCount, 1, "\(name): only its raise node", file: file, line: line)
            probe.dispose()
            let tracks =
                (command as? RelayCommand)?.tracksPredicate
                ?? (command as? AsyncRelayCommand)?.tracksPredicate
            XCTAssertEqual(tracks, false, "\(name) tracks its predicate", file: file, line: line)
            let count =
                (command as? RelayCommand)?.dependencyCount
                ?? (command as? AsyncRelayCommand)?.dependencyCount
            XCTAssertEqual(count, 0, "\(name) keeps a set", file: file, line: line)
        }
    }

    func testR10_10_theBuiltInCommandsOfAViewModel() throws {
        // spec/05 §5
        let list = keep(
            CompositeVM<ComponentVMBase>(
                name: "list", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let row = ComponentVM(name: "row", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
        list.add(row)
        try list.construct()
        assertUntracked([
            row.selectCommand, row.deselectCommand, row.selectNextCommand,
            row.selectPreviousCommand, row.reconstructCommand,
        ])
    }

    func testR10_10_theApproveAndDenyCommandsOfAForm() {
        // spec/20
        let form = FormVM(initial: "draft", persister: { (_: String) in }, hub: hub)
        assertUntracked([form.approveCommand, form.denyCommand])
        form.dispose()
    }

    func testR10_10_theCommandsOfExpandableState() {
        // spec/13 (EXP)
        let expansion = ExpandableState()
        assertUntracked([
            expansion.expandCommand, expansion.collapseCommand, expansion.toggleExpansionCommand,
        ])
        expansion.dispose()
    }

    func testR10_10_theSelectCommandOfChoiceState() throws {
        // spec/14 §5.4
        let choice = try ChoiceState(["a", "b"])
        let command = choice.selectCommand
        let probe = RelayCommand.builder().predicate { command.canExecute("b") }.build()
        XCTAssertTrue(probe.canExecute())
        XCTAssertEqual(probe.dependencyCount, 1, "only its raise node")
        XCTAssertEqual(command.dependencyCount, 0)
        XCTAssertFalse(command.tracksPredicate)
        probe.dispose()
        choice.dispose()
    }

    func testR10_10_theCommandsOfModeledCrudCommands() {
        // spec/06 §7: the update and delete predicates read the list's
        // `current`, a native node
        let list = keep(
            CompositeVM<ComponentVMBase>(
                name: "list", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let crud = ModeledCrudCommands<ComponentVMBase>(
            current: { list.current }, createNew: {}, updateCurrent: { _ in },
            deleteCurrent: { _ in })
        assertUntracked([
            crud.createNewCommand, crud.updateCurrentCommand, crud.deleteCurrentCommand,
        ])
        crud.dispose()
    }

    func testR10_10_theCommandsOfAnAsyncResource() {
        // spec/23
        let resource = keep(
            AsyncResourceVM<String>(
                name: "resource", loader: { "data" }, hub: hub,
                dispatcher: ImmediateDispatcher.INSTANCE))
        assertUntracked([resource.loadCommand, resource.reloadCommand, resource.cancelCommand])
    }

    func testR10_10_theCommandsOfATokenPagedComposition() {
        // spec/21: the load-more predicate reads `hasMore`, a native node
        let paged = TokenPagedComposition<Int, Int>(fetchNext: { _ in ([1], nil) })
        assertUntracked([paged.loadMoreCommand, paged.refreshCommand])
        paged.dispose()
    }

    func testR10_10_thePageCommandsOfAPagedComposition() {
        // spec/21, ADR-0308
        let paged = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
        assertUntracked([
            paged.moveToFirstPageCommand, paged.moveToPreviousPageCommand,
            paged.moveToNextPageCommand, paged.moveToLastPageCommand,
        ])
        paged.dispose()
    }

    func testR10_10_theCommandsOfTheNotificationViewModels() {
        // spec/17 (NOTIF)
        let notifications = NotificationHub()
        let scheduler = VirtualTimeScheduler()
        let toast = NotificationVM(
            notification: VMx.Notification(type: .notification, message: "toast"),
            hub: notifications, scheduler: scheduler)
        let question = ConfirmationVM(
            notification: VMx.Notification(type: .confirmation, message: "sure?"),
            hub: notifications, scheduler: scheduler)
        assertUntracked([toast.dismissCommand, question.approveCommand, question.rejectCommand])
        toast.dispose()
        question.dispose()
    }

    func testR10_10_theCommandOfWithParameter() {
        // ADR-0329: a change of the parameter's source does not raise the
        // result, so its predicate runs untracked, and the inner command's
        // raises reach it through its trigger
        let gate = keep(GateVM(hub: hub))
        let inner = RelayCommandOf<Int>.builder().predicate { _ in gate.open }.build()
        var parameter = 1
        let bound = withParameter(inner) { parameter }
        assertUntracked([bound])
        let counter = RaiseCounter(bound)
        XCTAssertTrue(bound.canExecute())

        parameter = 2
        XCTAssertEqual(counter.count, 0)
        gate.open = false
        XCTAssertEqual(counter.count, 1, "the inner command's tracked raise, through the trigger")
        bound.dispose()
        inner.dispose()
    }
}

// ── The command and library suites with both switches on (R10.10, §7.3) ─

final class TrackedExpandCollapseTests: ExpandCollapseTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedFormApprovalAdmissionTests: FormApprovalAdmissionTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedFormNestedUpdateNotificationTests: FormNestedUpdateNotificationTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedFormApproveNotificationTests: FormApproveNotificationTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedFormFailedQueueSendTests: FormFailedQueueSendTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedAsyncResourceVMConformanceTests: AsyncResourceVMConformanceTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedRelayCommandTests: RelayCommandTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }

    /// The predicate disposes its own command. With native tracking on, that
    /// `dispose()` traps inside the predicate's evaluation frame (R5.7), so
    /// the case runs with tracked predicates only.
    override func testPredicateDisposalInvalidatesAdmission() {
        Reactive.nativeTracking = false
        super.testPredicateDisposalInvalidatesAdmission()
    }
}

final class TrackedRelayCommandOfTests: RelayCommandOfTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }

    /// The predicate disposes its own command. With native tracking on, that
    /// `dispose()` traps inside the predicate's evaluation frame (R5.7), so
    /// the case runs with tracked predicates only.
    override func testPredicateDisposalInvalidatesAdmission() {
        Reactive.nativeTracking = false
        super.testPredicateDisposalInvalidatesAdmission()
    }
}

final class TrackedAsyncRelayCommandTests: AsyncRelayCommandTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedAsyncRelayCommandWhenIdleTests: AsyncRelayCommandWhenIdleTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedFluentCommandTests: FluentCommandTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}

final class TrackedRelayCommandTruthTableTests: RelayCommandTruthTableTests {
    private var switches = ReactiveSwitches()
    override func setUp() {
        super.setUp()
        switches.turnOn()
    }
    override func tearDown() {
        super.tearDown()
        switches.restore()
    }
}
