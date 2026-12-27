//
// Tracked command predicates and the command helpers (phase 4, #2140): a
// predicate runs in its command's frame and raises the command once per
// settle that changes a node it read (R10.2, R10.3); a frame that calls
// `canExecute()` or `blockedReason()` follows the command's raises (R10.7);
// the helpers create and own a command (R10.1, R10.9); command executions are
// library operations (R5.7). Ports the cases of the prototype's
// `commands.test.ts`, `fix-r1.test.ts` (R10.7), `fix-r2.test.ts` (R10.2,
// R15.2 case 3) and `attack-r1-commands.test.ts` (K1 to K3); each test names
// the rules it checks and the case it ports.
//
// Not ported: the throwing predicate of `commands.test.ts` (Swift predicates
// cannot throw, §5.1) and the stream-fed checks of K1 (Swift has no such
// route, §4.7). The trap of `execute()` and `cancel()` inside a frame cannot
// be tested; the refusal check that they call is.
//
import Combine
import XCTest

@testable import VMx

/// The prototype's `Editor`: registered state and one helper command of each
/// kind, made after `super.init` or in a `lazy var` that `init` reads.
private final class Editor: ComponentVM {
    @Observed var text = ""
    @Observed var locked = false
    @Observed var note = ""
    let external = PassthroughSubject<Void, Never>()
    var predicateCalls = 0
    /// The body of `asyncCommand`, which the test drives.
    var asyncBody: () async throws -> Void = {}

    lazy var saveCommand = relayCommand(
        {},
        canExecute: { [unowned self] in
            predicateCalls += 1
            return !text.isEmpty && !locked
        })
    private(set) var pickCommand: RelayCommandOf<String>!
    private(set) var triggeredCommand: RelayCommand!
    private(set) var asyncCommand: AsyncRelayCommand!

    init(_ name: String = "editor", hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
        _ = saveCommand
        pickCommand = relayCommandOf(
            { _ in },
            canExecute: { [unowned self] choice in choice == "a" ? !text.isEmpty : !locked })
        triggeredCommand = relayCommand({}, triggers: [external.eraseToAnyPublisher()])
        asyncCommand = asyncRelayCommand(
            { [unowned self] in try await asyncBody() }, canExecute: { [unowned self] in !locked },
            throwOnCancel: true)
    }
}

/// A view-model whose helper command reads another view-model's gate.
private final class Door: ComponentVM {
    let gate: GateVM
    private(set) var pass: RelayCommand!

    init(_ gate: GateVM, hub: MessageHubProtocol) {
        self.gate = gate
        super.init(name: "door", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
        pass = relayCommand({}, canExecute: { [unowned self] in self.gate.open })
    }
}

/// A view-model whose registered state no command reads.
private final class Row: ComponentVM {
    @Observed var locked = false
}

final class ReactiveCommandTests: ReactiveCommandTestCase {
    private let hub = MessageHub()

    /// The names of the hub's property-change messages from `sender`, in
    /// delivery order (the prototype's `senderNames`). Only the hub is
    /// observed, so `sender` is not activated by it (R4.2 b).
    private func senderNames(_ sender: ComponentVMBase) -> ReactiveLog<String> {
        let log = ReactiveLog<String>()
        log.keep(
            hub.messages.compactMap { $0 as? PropertyChangedMessage }
                .filter { $0.sender === sender }
                .sink { log.append($0.propertyName) })
        return log
    }

    // ── Tracked predicates (commands.test.ts, fix-r2.test.ts) ───────────

    func testR10_3_eachConstructionRaisesOncePerChangingSettleWithoutEvaluatingThePredicate()
        throws
    {
        // R10.2, R10.3, spec/04 §4; ports commands.test.ts "raise once per
        // settle", for a command built by the helper, the builder and the init
        let constructions: [(Editor, @escaping () -> Bool) -> RelayCommand] = [
            { editor, predicate in editor.relayCommand({}, canExecute: predicate) },
            { _, predicate in RelayCommand.builder().predicate(predicate).build() },
            { _, predicate in RelayCommand(task: nil, predicate: predicate, triggers: []) },
        ]
        for make in constructions {
            let editor = keep(Editor(hub: hub))
            var calls = 0
            let command = make(editor) { [unowned editor] in
                calls += 1
                return !editor.text.isEmpty && !editor.locked
            }
            let counter = RaiseCounter(command)
            XCTAssertFalse(command.canExecute())
            let evaluated = calls

            try editor.change {
                editor.text = "x"
                editor.locked = true
            }
            XCTAssertEqual(counter.count, 1)
            XCTAssertEqual(calls, evaluated, "the settle does not evaluate the predicate")
            editor.locked = false
            XCTAssertEqual(counter.count, 1, "the set was cleared at the raise")
            XCTAssertTrue(command.canExecute())
            editor.text = "xy"
            XCTAssertEqual(counter.count, 2)
            command.dispose()
        }
    }

    func testR10_3_aWriteOutsideTheSetAndAChangeThatChangesBackRaiseNothing() throws {
        // R7.2, R10.3; ports commands.test.ts "a write that does not touch the set"
        let editor = keep(Editor(hub: hub))
        editor.text = "x"
        XCTAssertTrue(editor.saveCommand.canExecute())
        XCTAssertEqual(editor.saveCommand.dependencyCount, 2)
        let counter = RaiseCounter(editor.saveCommand)

        editor.note = "outside the set"
        try editor.change {
            editor.locked = true
            editor.locked = false
        }
        XCTAssertEqual(counter.count, 0, "a change that changed back is no change")
    }

    func testR10_2_aParameterizedCommandTracksTheUnionOfItsReadsSinceItsLastRaise() {
        // R10.2, R10.3; ports commands.test.ts "a parameterized command"
        let editor = keep(Editor(hub: hub))
        let counter = RaiseCounter(editor.pickCommand.canExecuteChanged)
        XCTAssertFalse(editor.pickCommand.canExecute("a"))
        XCTAssertTrue(editor.pickCommand.canExecute("b"))
        XCTAssertEqual(editor.pickCommand.dependencyCount, 2)

        // `text` was read by the earlier evaluation only.
        editor.text = "z"
        XCTAssertEqual(counter.count, 1)
        editor.locked = true
        XCTAssertEqual(counter.count, 1, "the set was cleared at the raise")
        XCTAssertEqual(editor.pickCommand.dependencyCount, 0)

        // The next evaluations arm a new union.
        XCTAssertTrue(editor.pickCommand.canExecute("a"))
        XCTAssertFalse(editor.pickCommand.canExecute("b"))
        XCTAssertEqual(editor.pickCommand.dependencyCount, 2)
        editor.text = ""
        XCTAssertEqual(counter.count, 2)
    }

    func testR10_2_theUnionOverManyRowsKeepsOneNodePerRow() {
        // R10.2; ports attack-r1-commands.test.ts K3: the union is a set, so
        // two passes over N rows keep N nodes
        let rows = (0..<1_000).map {
            Row(name: "row\($0)", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
        }
        let listing = keep(
            ComponentVM(name: "listing", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let remove = listing.relayCommandOf({ (_: Row) in }, canExecute: { !$0.locked })
        for _ in 0..<2 {
            for row in rows { XCTAssertTrue(remove.canExecute(row)) }
            XCTAssertEqual(remove.dependencyCount, rows.count)
        }
        withExtendedLifetime(rows) {}
    }

    func testR10_2_aBuilderCommandRaisesForItsPredicatesNodesAndADisposedOneKeepsNoEdge() {
        // R10.2, R10.3, R10.9; ports fix-r2.test.ts "a command built directly
        // with the VMx builder"
        let gate = keep(GateVM(hub: hub))
        let command = RelayCommand.builder().predicate { gate.open }.build()
        let counter = RaiseCounter(command)
        XCTAssertTrue(command.canExecute())
        gate.open = false
        XCTAssertEqual(counter.count, 1)
        gate.open = true
        XCTAssertEqual(counter.count, 1, "the set was cleared at the raise (spec/04 §4)")
        XCTAssertTrue(command.canExecute())
        gate.open = false
        XCTAssertEqual(counter.count, 2)

        XCTAssertFalse(command.canExecute(), "the set is armed again")
        command.dispose()
        let afterDispose = counter.count
        gate.open = true
        XCTAssertEqual(counter.count, afterDispose, "a disposed command keeps no edge")
        XCTAssertEqual(gate.openNode.observerCount, 0)
        XCTAssertEqual(command.dependencyCount, 0)
    }

    func testR16_8_aPredicateFrameFailedByACycleReadsFalseAndRaisesWhenTheCycleOpens() throws {
        // R10.4, R16.4, R16.8 (Swift): a read that closes a cycle fails the
        // running predicate frame, which reads false and keeps its reads (the
        // loop/p/q setup of ReactiveCycleTests)
        let vm = ReactiveTestVM("cycle")
        let loop = vm.state("loop", false)
        var q: ReactiveDerived<Int>!
        let p = vm.computed("p") { q.read() + 1 }
        q = vm.computed("q") { loop.read() ? p.read() + 1 : 1 }
        vm.activate()
        let command = RelayCommand.builder().predicate { p.read() > 0 }.build()
        let counter = RaiseCounter(command)
        XCTAssertTrue(command.canExecute())

        try loop.write(true)
        XCTAssertEqual(counter.count, 1, "p changed into error state")
        XCTAssertFalse(command.canExecute())
        XCTAssertEqual(command.dependencyCount, 1, "the failed frame keeps its read of p")

        try loop.write(false)
        XCTAssertEqual(counter.count, 2, "the cycle opened: one raise")
        XCTAssertTrue(command.canExecute())
    }

    func testR16_7_aPredicateThatWritesReadsFalseAndAppliesNothing() {
        // R16.7, R10.2; ports fix-r1.test.ts R19.6 and errors.test.ts "a
        // predicate reads false" (its report is in ReactiveDiagnosticsTests)
        final class Writer: ComponentVM {
            @Observed var n = 1
            lazy var command = relayCommand(
                {},
                canExecute: { [unowned self] in
                    (try? Reactive.set(\Writer._n, on: self, to: 5)) != nil
                })
        }
        let vm = keep(Writer(name: "writer", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        XCTAssertFalse(vm.command.canExecute())
        XCTAssertFalse(vm.command.canExecute())
        XCTAssertEqual(vm.n, 1)
    }

    func testR10_2_aReasonFunctionIsTrackedWithItsPredicate() {
        // R10.2, ADR-0330 (an inference recorded in #2140): the reason
        // function runs in the predicate's frame, so a node that only the
        // reason read raises the command once
        let gate = keep(GateVM(hub: hub))
        let reasonGate = keep(GateVM("reason", hub: hub))
        let command = RelayCommand.builder()
            .predicate { gate.open }
            .blockedReason { reasonGate.open ? nil : "closed" }
            .build()
        let parameterized = RelayCommandOf<Int>.builder()
            .blockedReason { _ in reasonGate.open ? nil : "closed" }
            .build()
        let async = AsyncRelayCommand.builder()
            .task {}
            .blockedReason { reasonGate.open ? nil : "closed" }
            .build()
        let counters = [
            RaiseCounter(command), RaiseCounter(parameterized.canExecuteChanged),
            RaiseCounter(async),
        ]
        XCTAssertTrue(command.canExecute())
        XCTAssertTrue(parameterized.canExecute(1))
        XCTAssertTrue(async.canExecute())
        XCTAssertEqual(command.dependencyCount, 2)

        reasonGate.open = false
        XCTAssertEqual(counters.map(\.count), [1, 1, 1])
        XCTAssertEqual(command.blockedReason(), "closed")
        command.dispose()
        parameterized.dispose()
        async.dispose()
    }

    // ── The raise node (R10.7; fix-r1.test.ts, fix-r2.test.ts) ──────────

    func testR10_2_aComputedThatCallsCanExecuteDependsOnTheSameNodes() throws {
        // R10.2, R10.7; ports commands.test.ts "a computed that calls
        // canExecute()", with the editor held as an owned member
        final class Toolbar: ComponentVM {
            let editor: Editor
            @Computed(\Toolbar.saveVisibleValue) var saveVisible: Bool

            init(hub: MessageHubProtocol) {
                editor = Editor(hub: hub)
                super.init(name: "toolbar", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
                ownMember(editor)
            }

            private var saveVisibleValue: Bool { editor.saveCommand.canExecute() }
        }
        let toolbar = keep(Toolbar(hub: hub))
        Reactive.activate(toolbar)
        let names = senderNames(toolbar)
        XCTAssertFalse(toolbar.saveVisible)
        // The predicate's reads pass through to the computed, so the write's
        // own settle announces it, before the command's raise (R6.6).
        let raise = RaiseCounter(toolbar.editor.saveCommand) { names.append("raise") }

        toolbar.editor.text = "a"
        XCTAssertEqual(names.take(), ["saveVisible", "raise"])
        XCTAssertTrue(toolbar.saveVisible)
        XCTAssertEqual(raise.count, 1)
    }

    func testR10_7_aComputedOverABuiltInCommandOfAnotherViewModelFollowsItsRaises() throws {
        // R10.7, R10.10; ports fix-r1.test.ts "a computed over a built-in
        // command of another view-model"
        final class Picker: ComponentVM {
            let row: ComponentVM
            @Computed(\Picker.canPickValue) var canPick: Bool

            init(row: ComponentVM, hub: MessageHubProtocol) {
                self.row = row
                super.init(name: "picker", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
            }

            private var canPickValue: Bool { row.selectCommand.canExecute() }
        }
        let list = keep(
            CompositeVM<ComponentVMBase>(
                name: "list", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        let row = ComponentVM(name: "row", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
        list.add(row)
        let picker = keep(Picker(row: row, hub: hub))
        Reactive.activate(picker)
        XCTAssertFalse(picker.canPick)
        let names = senderNames(picker)

        // The row becomes Constructed: its selectCommand raises.
        try list.construct()
        XCTAssertEqual(names.take(), ["canPick"])
        XCTAssertTrue(picker.canPick)
    }

    /// A toolbar whose helper command reads an input outside the graph, with a
    /// trigger, and a computed over its `canExecute()`.
    private final class Toolbar: ComponentVM {
        var ready = false
        let trigger = PassthroughSubject<Void, Never>()
        lazy var save = relayCommand(
            {}, canExecute: { [unowned self] in ready },
            triggers: [trigger.eraseToAnyPublisher()])
        @Computed(\Toolbar.saveVisibleValue) var saveVisible: Bool

        init(hub: MessageHubProtocol) {
            super.init(name: "toolbar", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
            _ = save
        }

        private var saveVisibleValue: Bool { save.canExecute() }
    }

    func testR10_7_aComputedOverAHelperCommandFollowsTriggerAndImperativeRaises() {
        // R10.6, R10.7; ports fix-r1.test.ts "a computed over a helper command
        // follows a raise for an input outside the graph", with a trigger too
        let toolbar = keep(Toolbar(hub: hub))
        Reactive.activate(toolbar)
        let names = senderNames(toolbar)

        toolbar.ready = true
        toolbar.save.raiseCanExecuteChanged()
        XCTAssertEqual(names.take(), ["saveVisible"])
        XCTAssertTrue(toolbar.saveVisible)

        toolbar.ready = false
        toolbar.trigger.send()
        XCTAssertEqual(names.take(), ["saveVisible"])
        XCTAssertFalse(toolbar.saveVisible)
    }

    func testR15_2_aRaiseCommitsBeforeDeliverySoAListenerThatSubscribedFirstReadsFresh() {
        // R10.7, R15.1, R15.2; ports fix-r2.test.ts "a command raise commits
        // before delivery"
        let toolbar = keep(Toolbar(hub: hub))
        var seen: [Bool] = []
        let listener = toolbar.save.canExecuteChanged.sink { seen.append(toolbar.saveVisible) }
        Reactive.activate(toolbar)

        toolbar.ready = true
        toolbar.save.raiseCanExecuteChanged()
        XCTAssertEqual(seen, [true])
        listener.cancel()
    }

    func testR10_7_aComputedOverBlockedReasonFollowsTheCommand() {
        // R10.7 for blockedReason() (an inference recorded in #2140): the
        // reason function reads an input outside the graph, and the
        // imperative raise reaches a computed over blockedReason()
        var reason: String?
        let command = RelayCommand.builder().blockedReason { reason }.build()
        let vm = ReactiveTestVM("reader")
        let shown = vm.computed("shown") { command.blockedReason() ?? "-" }
        vm.activate()
        let names = vm.names()
        XCTAssertEqual(shown.peek(), "-")

        reason = "busy"
        command.raiseCanExecuteChanged()
        XCTAssertEqual(names.take(), ["reader.shown"])
        XCTAssertEqual(shown.peek(), "busy")
        command.dispose()
        XCTAssertEqual(names.take(), ["reader.shown"], "the disposal's final notification")
        XCTAssertEqual(shown.peek(), "-")
    }

    func testTheSwitchOffPathKeepsOneWordPerCommandAndMakesNothing() {
        // Proposal §7.1: with the switch off a command keeps only its slot,
        // one word, and evaluating, raising and disposing it makes nothing
        XCTAssertEqual(MemoryLayout<ReactiveCommandSlot>.size, MemoryLayout<Int>.size)
        Reactive.trackedPredicates = false
        let gate = keep(GateVM(hub: hub))
        let command = RelayCommand.builder().predicate { gate.open }.build()
        let vm = ReactiveTestVM("reader")
        let reader = vm.computed("reader") { command.canExecute() }
        vm.activate()
        command.raiseCanExecuteChanged()
        XCTAssertTrue(reader.peek())
        guard case .tracked = command.core._commandSlot else {
            return XCTFail("nothing is made with the switch off")
        }
        XCTAssertEqual(gate.openNode.observerCount, 1, "only the computed reads the gate")
        command.dispose()
        guard case .released = command.core._commandSlot else {
            return XCTFail("the disposal marks the slot")
        }
    }

    // ── Helpers and ownership (commands.test.ts) ────────────────────────

    func testR10_9_disposingTheViewModelDisposesItsHelperCommands() {
        // R10.1, R10.9; ports commands.test.ts "disposal of the view-model
        // disposes its commands"
        let editor = keep(Editor(hub: hub))
        editor.text = "x"
        XCTAssertTrue(editor.saveCommand.canExecute())
        editor.dispose()
        XCTAssertFalse(editor.saveCommand.canExecute())
        XCTAssertFalse(editor.pickCommand.canExecute("b"))
        XCTAssertFalse(editor.triggeredCommand.canExecute())
        XCTAssertFalse(editor.asyncCommand.canExecute())
    }

    func testR10_9_theOwnersGraphReleaseForgetsAHelpersSetBeforeItsOwnedResources() {
        // R10.9, R13.3 steps 7 and 8, R17.1: the view-model keeps its helper
        // commands' frames, and its graph release forgets them before `own`
        // disposes the commands
        let gate = keep(GateVM(hub: hub))
        let vm = ComponentVM(name: "vm", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
        let save = vm.relayCommand({}, canExecute: { gate.open })
        XCTAssertTrue(save.canExecute())
        XCTAssertEqual(gate.openNode.observerCount, 1)
        var atFirstCleanup: (observers: Int, disposed: Bool)?
        // Registered after the helper, so it runs before the helper's cleanup.
        vm.own { atFirstCleanup = (gate.openNode.observerCount, !save.canExecute()) }

        vm.dispose()
        XCTAssertEqual(atFirstCleanup?.observers, 0, "the graph release forgot the set")
        XCTAssertEqual(atFirstCleanup?.disposed, false, "the command was not disposed yet")
        XCTAssertFalse(save.canExecute())
    }

    func testR10_1_theHelpersPassTriggersAndThrowOnCancelThrough() async throws {
        // R10.1; ports commands.test.ts "explicit triggers and throwOnCancel
        // pass through"
        let editor = keep(Editor(hub: hub))
        let counter = RaiseCounter(editor.triggeredCommand)
        editor.external.send()
        XCTAssertEqual(counter.count, 1)

        let started = expectation(description: "the body started")
        editor.asyncBody = {
            started.fulfill()
            while !Task.isCancelled { await Task.yield() }
            throw CancellationError()
        }
        let running = Task { try await editor.asyncCommand.executeAsync() }
        await fulfillment(of: [started], timeout: 5)
        XCTAssertTrue(editor.asyncCommand.isExecuting)
        editor.asyncCommand.cancel()
        do {
            try await running.value
            XCTFail("throwOnCancel surfaces the cancellation")
        } catch is CancellationError {}
        editor.dispose()
    }

    func testR10_9_aForwardingDecoratorsHelperCommandsAreDisposedInEitherDisposalOrder() {
        // R3.8, R10.1, R10.9: the decorator forwards `own` to the view-model
        // it wraps, whose disposal disposes the command
        final class Face: ForwardingComponentVM<String> {
            private(set) var save: RelayCommand!

            override init(_ wrapped: ComponentVMOf<String>) {
                super.init(wrapped)
                save = relayCommand({})
            }
        }
        for decoratorFirst in [true, false] {
            let inner = keep(
                ComponentVMOf(
                    name: "inner", initialModel: "m", hub: hub,
                    dispatcher: ImmediateDispatcher.INSTANCE))
            let face = keep(Face(inner))
            XCTAssertTrue(face.save.canExecute())
            if decoratorFirst { face.dispose() } else { inner.dispose() }
            XCTAssertFalse(face.save.canExecute(), "decorator first: \(decoratorFirst)")
        }
    }

    func testR10_6_aTaskIsNoChangeScopeItsWritesSettleAsTheyHappen() {
        // R10.6: two writes in a task are two settles, so a computed over both
        // is announced twice
        final class Adder: ComponentVM {
            @Observed var a = 0
            @Observed var b = 0
            @Computed(\Adder.sumValue) var sum: Int
            lazy var add = relayCommand({ [unowned self] in
                a += 1
                b += 1
            })

            private var sumValue: Int { a + b }
        }
        let adder = keep(Adder(name: "adder", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE))
        Reactive.activate(adder)
        let names = senderNames(adder)
        adder.add.execute()
        XCTAssertEqual(names.take(), ["a", "sum", "b", "sum"])
    }

    // ── Across view-models (attack-r1-commands.test.ts) ─────────────────

    func testR10_3_aPredicateOverAnotherViewModelStopsRaisingWhenThatViewModelIsDisposed() {
        // R5.6, R10.3, R17.1; ports attack-r1-commands.test.ts K1 (without
        // the stream-fed checks)
        let gate = keep(GateVM(hub: hub))
        let door = keep(Door(gate, hub: hub))
        let counter = RaiseCounter(door.pass) { _ = door.pass.canExecute() }
        XCTAssertTrue(door.pass.canExecute())
        gate.open = false
        gate.open = true
        XCTAssertEqual(counter.count, 2)

        gate.dispose()
        gate.open = false
        XCTAssertEqual(counter.count, 2)
        XCTAssertTrue(door.pass.canExecute(), "the last value of the disposed gate")
        XCTAssertEqual(door.pass.dependencyCount, 0, "no edge to the disposed gate")
    }

    func testR10_5_anAsyncCommandTracksAtAdmissionAndRearmsAfterItsCompletion() async throws {
        // R10.2, R10.5; ports attack-r1-commands.test.ts K2: `isExecuting`
        // is out of the dependency set, so the completion raises only its
        // execution-state raise
        final class Job: ComponentVM {
            let gate: GateVM
            let release = AsyncStream<Void>.makeStream()
            private(set) var start: AsyncRelayCommand!

            init(_ gate: GateVM, hub: MessageHubProtocol) {
                self.gate = gate
                super.init(name: "job", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
                let stream = release.stream
                start = asyncRelayCommand(
                    { for await _ in stream { break } },
                    canExecute: { [unowned self] in self.gate.open })
            }
        }
        let gate = keep(GateVM(hub: hub))
        let job = keep(Job(gate, hub: hub))
        let started = expectation(description: "the start raise")
        started.assertForOverFulfill = false
        let counter = RaiseCounter(job.start) {
            if job.start.isExecuting { started.fulfill() }
            _ = job.start.canExecute()
        }

        // The admission evaluates the predicate in the frame, so it alone
        // arms the set.
        let done = Task { try await job.start.executeAsync() }
        await fulfillment(of: [started], timeout: 5)
        XCTAssertEqual(counter.count, 1)
        XCTAssertEqual(job.start.dependencyCount, 1)
        // In flight: the view re-queries, and the command answers false
        // without its predicate.
        gate.open = false
        XCTAssertEqual(counter.count, 2)
        job.release.continuation.yield(())
        try await done.value
        XCTAssertEqual(counter.count, 3, "the completion raises once")
        XCTAssertEqual(job.start.dependencyCount, 1, "isExecuting is not in the set")

        gate.open = true
        XCTAssertEqual(counter.count, 4, "a change after the completion raises again")
        XCTAssertTrue(job.start.canExecute())
    }

    // ── The drain (R9.2, R9.6) ──────────────────────────────────────────

    func testR9_6_aListenerThatKeepsChangingThePredicatesInputOverflowsNamingTheCommand() {
        // R9.6, R10.3: the raises of a helper command are drain entries named
        // `Class(name):command#index`, which the development bound counts
        Reactive.developmentDiagnostics = true
        let gate = keep(GateVM(hub: hub))
        let door = keep(Door(gate, hub: hub))
        let counter = RaiseCounter(door.pass) {
            _ = door.pass.canExecute()
            gate.open.toggle()
        }
        XCTAssertTrue(door.pass.canExecute())

        gate.open = false
        XCTAssertEqual(counter.count, ReactiveGraphState.drainLimit, "delivered up to the bound")
        XCTAssertEqual(overflows.all.count, 1)
        let named = overflows.all.first?.entries ?? []
        XCTAssertTrue(named.contains { $0.hasPrefix("Door(door):command#") }, "\(named)")
    }

    func testR9_2_aHelperCommandsRaisesAreDroppedOnceItsViewModelPublishedDisposed() throws {
        // R9.2, R10.9: a helper command's raise entries carry its view-model,
        // and a queued raise is dropped once that view-model published
        // Disposed. A builder command has no owner.
        let gate = keep(GateVM(hub: hub))
        let door = keep(Door(gate, hub: hub))
        let frame = try XCTUnwrap(door.pass.core._commandTracking()?.frame)
        let ownerless = try XCTUnwrap(
            RelayCommand.builder().build().core._commandTracking()?.frame)
        XCTAssertEqual(frame.entry(.raise) {}?.isDropped, false)

        // An announcement queued before the raise disposes the view-model.
        let counter = RaiseCounter(door.pass)
        XCTAssertTrue(door.pass.canExecute())
        Reactive.activate(gate)
        let observer = gate.propertyChanged.sink { _ in door.dispose() }
        gate.open = false
        XCTAssertEqual(counter.count, 1, "only the disposal's final notification")
        XCTAssertEqual(door.status, .disposed)
        XCTAssertEqual(frame.entry(.raise) {}?.isDropped, true)
        XCTAssertEqual(ownerless.entry(.raise) {}?.isDropped, false)
        observer.cancel()
    }

    func testR10_9_aDisposalWhoseCommitSettlesLaterStillRaisesTheCommandsOverIt() throws {
        // R10.7, R10.9: inside a change scope, or inside another command's
        // raise, the disposal's commit settles after the disposal returns,
        // and the commands whose predicates read the disposed command raise
        let inner = RelayCommand.builder().build()
        let outer = RelayCommand.builder().predicate { inner.canExecute() }.build()
        let counter = RaiseCounter(outer)
        XCTAssertTrue(outer.canExecute())
        try Reactive.change { inner.dispose() }
        XCTAssertEqual(counter.count, 1)
        XCTAssertFalse(outer.canExecute())

        let first = RelayCommand.builder().build()
        let reader = RelayCommand.builder().predicate { first.canExecute() }.build()
        let trigger = RelayCommand.builder().build()
        let disposer = trigger.canExecuteChanged.sink { first.dispose() }
        let readerCounter = RaiseCounter(reader)
        XCTAssertTrue(reader.canExecute())
        trigger.raiseCanExecuteChanged()
        XCTAssertEqual(readerCounter.count, 1)
        disposer.cancel()
    }

    // ── A disposal inside an evaluation frame (R5.7, R10.9) ─────────────

    func testR5_7_eachCommandCanBeDisposedInsideAComputed() {
        // R5.7: the disposal takes effect, and the final notification is sent
        let relay = RelayCommand.builder().build()
        let relayOf = RelayCommandOf<Int>.builder().build()
        let async = AsyncRelayCommand.builder().task {}.build()
        let composite = CompositeCommand(RelayCommand.builder().build())
        let decorator = DecoratorCommand(RelayCommand.builder().build())
        let confirmation = ConfirmationDecoratorCommand(
            RelayCommand.builder().build(), confirm: { true })
        typealias Case = (
            changes: AnyPublisher<Void, Never>, allowed: () -> Bool, dispose: () -> Void
        )
        let cases: [String: Case] = [
            "relay": (relay.canExecuteChanged, relay.canExecute, relay.dispose),
            "relayOf": (relayOf.canExecuteChanged, { relayOf.canExecute(1) }, relayOf.dispose),
            "async": (async.canExecuteChanged, async.canExecute, async.dispose),
            "composite": (composite.canExecuteChanged, composite.canExecute, composite.dispose),
            "decorator": (decorator.canExecuteChanged, decorator.canExecute, decorator.dispose),
            "confirmation": (
                confirmation.canExecuteChanged, confirmation.canExecute, confirmation.dispose
            ),
        ]
        for (name, command) in cases {
            var raises = 0
            let sink = command.changes.sink { raises += 1 }
            let probe = ReactiveTestVM("probe", hub: hub)
            let computed = probe.computed("value") { () -> Bool in
                command.dispose()
                return command.allowed()
            }
            XCTAssertEqual(try? computed.read(), false, name)
            XCTAssertEqual(raises, 1, name)
            sink.cancel()
        }
    }

    func testR10_9_aComputedFollowsADisposalThatThePredicateMakes() {
        // R10.9: inside the frame the commit of the raise node waits until
        // the evaluation returns, and it then reaches the computed; also
        // with native tracking off
        for native in [true, false] {
            Reactive.nativeTracking = native
            var armed = false
            var command: RelayCommand!
            command = RelayCommand.builder()
                .predicate {
                    if armed { command.dispose() }
                    return true
                }
                .build()
            let outer = RelayCommand.builder().predicate { command.canExecute() }.build()
            let counter = RaiseCounter(outer)
            XCTAssertTrue(outer.canExecute())
            armed = true
            XCTAssertFalse(command.canExecute())
            XCTAssertEqual(counter.count, 1, "native tracking: \(native)")
            XCTAssertFalse(outer.canExecute())
        }
    }

    // ── Command executions (R5.7) ───────────────────────────────────────

    /// Runs `body` with an evaluation frame open on the calling thread. Swift
    /// computeds are synchronous, so an async call cannot be made inside one;
    /// the refusal of `executeAsync()` happens before its first suspension,
    /// on this thread.
    private func insideAnEvaluationFrame(_ body: () async throws -> Void) async throws {
        let thread = ReactiveThread.current
        thread.records.append(ReactiveFrameRecord(.evaluation, node: nil))
        defer { thread.records.removeLast() }
        try await body()
    }

    func testR5_7_executeAsyncInsideAnEvaluationFrameThrowsAndChangesNothing() async throws {
        // R5.7, R16.7: both async classes refuse before they change anything
        var runs = 0
        var confirms = 0
        let command = AsyncRelayCommand.builder().task { runs += 1 }.build()
        let confirmed = ConfirmationDecoratorCommand(command) {
            confirms += 1
            return true
        }
        let counter = RaiseCounter(command)
        let calls: [() async throws -> Void] = [
            { try await command.executeAsync() }, { try await confirmed.executeAsync() },
        ]
        for call in calls {
            do {
                try await insideAnEvaluationFrame(call)
                XCTFail("executeAsync() inside an evaluation frame throws")
            } catch {
                guard case .write = error as? ReactiveError else {
                    return XCTFail("not a write error: \(error)")
                }
            }
        }
        XCTAssertEqual(runs, 0)
        XCTAssertEqual(confirms, 0, "the decorator refuses before its confirm gate")
        XCTAssertEqual(counter.count, 0)
        XCTAssertFalse(command.isExecuting)

        try await confirmed.executeAsync()
        XCTAssertEqual(runs, 1, "outside a frame it runs")
        command.dispose()
        confirmed.dispose()
    }

    func testR5_7_theRefusalCheckOfTheTrappingExecutionsReportsThemInsideAFrame() {
        // R5.7, R16.7: execute(), cancel() and dispose() cannot throw, so they
        // trap where this check reports them
        let operations = ["execute()", "cancel()", "dispose()"]
        XCTAssertTrue(operations.allSatisfy { Reactive.writeRefusal($0) == nil })
        let command = ReactiveTestVM("frame").command()
        let reported = command.evaluate {
            operations.compactMap { Reactive.writeRefusal($0) }
        }
        guard case .failure(let failure) = reported, case .write = failure else {
            return XCTFail("the check fails the frame with a write error")
        }
        command.forgetSources()
    }

    func testR5_7_anExecutionInsideAnEffectRunsUntracked() throws {
        // R5.7: neither the predicate check nor the task of an execution adds
        // a dependency to the effect that runs it
        final class Host: ComponentVM {
            let gate: GateVM
            let other: GateVM
            private(set) var command: RelayCommand!
            var runs = 0

            init(gate: GateVM, other: GateVM, hub: MessageHubProtocol) {
                self.gate = gate
                self.other = other
                super.init(name: "host", hub: hub, dispatcher: ImmediateDispatcher.INSTANCE)
                command = relayCommand(
                    { [unowned self] in _ = self.other.open },
                    canExecute: { [unowned self] in self.gate.open })
                effect { [unowned self] in
                    runs += 1
                    command.execute()
                }
            }
        }
        let gate = keep(GateVM(hub: hub))
        let other = keep(GateVM("other", hub: hub))
        let host = keep(Host(gate: gate, other: other, hub: hub))
        try host.construct()
        XCTAssertEqual(host.runs, 1)

        other.open = false
        gate.open = false
        XCTAssertEqual(host.runs, 1, "the effect read neither input")
        XCTAssertEqual(host.command.dependencyCount, 0, "the raise cleared the set")
    }
}
