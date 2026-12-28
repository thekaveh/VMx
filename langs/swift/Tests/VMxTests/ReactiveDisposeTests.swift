//
// The dispose sequence with reactions and the graph release (phase 6,
// #2150): the reactions are torn down first, last in first out, while the
// children and members are alive (R13.3 steps 1 and 2); a disposal during a
// propagation, a change scope, a member walk or a destruct ends Disposed; a
// disposed view-model's nodes keep their last values and record nothing
// (R5.6); and the graph release leaves nothing that keeps a disposed
// view-model alive (R17.1, R17.2), shown with `weak var` probes (§4.7).
// Ports the cases of the prototype's `dispose.test.ts`,
// `attack-r1-dispose.test.ts` and `attack-r2-dispose.test.ts`; each test
// names the rules it checks and the case it ports. The command parts of
// `dispose.test.ts` cases 1 and 4 and of DD2 turn tracked predicates on too
// (phase 4, #2140).
//
import Combine
import XCTest

@testable import VMx

/// A view-model with the state `n` and a log; `setup` runs at the end of
/// the initializer.
private class Host: ComponentVM {
    @Observed var n = 0
    var log: [String] = []
    var onDispose: () -> Void = {}

    init(_ name: String = "host", hub: MessageHubProtocol, setup: (Host) -> Void = { _ in }) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
        setup(self)
    }

    override func _onDispose() { onDispose() }

    /// The node of `n`, for the white-box checks of R17.1.
    var nNode: ReactiveNode { _n.source(on: self) }
}

/// A long-lived source with the state `theme` and `unit`.
private final class Settings: ComponentVM {
    @Observed var theme = "light"
    @Observed var unit = "s"

    init(hub: MessageHubProtocol) {
        super.init(name: "settings", hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    var themeNode: ReactiveNode { _theme.source(on: self) }
    var unitNode: ReactiveNode { _unit.source(on: self) }
}

/// A view-model with a computed over the settings' theme.
private final class Item: ComponentVM {
    let settings: Settings
    @Computed(\Item.labelValue) var label: String
    var onDispose: () -> Void = {}

    init(_ name: String = "item", settings: Settings, hub: MessageHubProtocol) {
        self.settings = settings
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var labelValue: String { settings.theme.uppercased() }

    override func _onDispose() { onDispose() }
}

/// Runs `make` in its own pool and returns its weak probe.
private func probe<Object: AnyObject>(_ make: () throws -> Object) rethrows -> () -> Object? {
    weak var object: Object?
    try autoreleasepool { object = try make() }
    return { object }
}

final class ReactiveDisposeTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    // ── The dispose order (dispose.test.ts) ─────────────────────────────

    func testR13_3_theTeardownsComeFirstThenTheMembersDisposedTheHookAndTheResources() throws {
        // R10.9, R13.3 steps 2 to 9; ports dispose.test.ts case 1
        var switches = ReactiveSwitches()
        switches.turnOn()
        defer { switches.restore() }
        var log: [String] = []
        let owner = Host("owner", hub: hub)
        let command = owner.relayCommand({})
        let commandEnd = command.canExecuteChanged.sink(
            receiveCompletion: { _ in log.append("command:disposed") }, receiveValue: {})
        let member = try owner.member(Host("member", hub: hub))
        member.onDispose = { log.append("member:dispose") }
        owner.whileConstructed { () -> (() -> Void)? in { log.append("teardown:a") } }
        owner.whileConstructed { () -> (() -> Void)? in { log.append("teardown:b") } }
        owner.own { log.append("own:first") }
        owner.own { log.append("own:last") }
        owner.onDispose = { log.append("onDispose") }
        let streams = owner.propertyChanged.sink(
            receiveCompletion: { _ in log.append("streams") }, receiveValue: { _ in })
        let statuses = hub.messages.compactMap { $0 as? ConstructionStatusChangedMessage }
            .filter { $0.status == .disposed }
            .sink { log.append("Disposed:\($0.senderName)") }
        try owner.construct()
        owner.dispose()
        XCTAssertEqual(
            log,
            [
                "teardown:b", "teardown:a", "Disposed:member", "member:dispose", "Disposed:owner",
                "onDispose", "own:last", "own:first", "command:disposed", "streams",
            ])
        commandEnd.cancel()
        streams.cancel()
        statuses.cancel()
    }

    func testR5_6_aDisposalPublishesNothingAndTheNodesKeepTheirLastValues() throws {
        // R5.6, R13.3 steps 5 to 7, R17.1; ports dispose.test.ts case 2
        let settings = Settings(hub: hub)
        let item = Item(settings: settings, hub: hub)
        Reactive.activate(item)
        let reader = ReactiveTestVM("reader", hub: hub)
        let echo = reader.computed("echo") { item.label }
        reader.activate()
        var fromItem: [String] = []
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === item }
            .sink { fromItem.append($0.propertyName) }
        item.onDispose = { settings.theme = "from-dispose" }
        let label = try XCTUnwrap(
            item._reactiveLock.withLock { item._reactiveStorage?.registered["label"] }
                as? ReactiveDerivedNode)
        item.dispose()
        XCTAssertEqual(fromItem, [], "the write in _onDispose evaluated nothing of the item")
        // R17.1: no edge leads to or from the released node.
        XCTAssertTrue(label.isReleased)
        XCTAssertTrue(label.sources.isEmpty)
        XCTAssertEqual(label.observerCount, 0)
        XCTAssertEqual(settings.themeNode.observerCount, 0)
        XCTAssertEqual(item.label, "LIGHT", "the last value")
        settings.theme = "dark"
        XCTAssertEqual(fromItem, [])
        XCTAssertEqual(item.label, "LIGHT")
        XCTAssertEqual(echo.peek(), "LIGHT")
        observer.cancel()
    }

    func testR17_1_anEffectThatDisposesItsOwnViewModelKeepsNoEdgeToWhatItRead() throws {
        // R12.3, R17.1; ports dispose.test.ts case 3
        let settings = Settings(hub: hub)
        var runs = 0
        let vm = Host(hub: hub) { vm in
            vm.effect { [unowned vm] in
                runs += 1
                guard settings.theme == "stop" else { return }
                // A dependency that is new in this run, read before the disposal.
                _ = settings.unit
                vm.dispose()
            }
        }
        try vm.construct()
        settings.theme = "stop"
        XCTAssertEqual(vm.status, .disposed)
        settings.theme = "again"
        XCTAssertEqual(runs, 2)
        XCTAssertEqual(settings.themeNode.observerCount, 0)
        XCTAssertEqual(settings.unitNode.observerCount, 0)
    }

    func testR17_2_aDisposedViewModelIsReleasedWhileItsFormerSourcesKeepChanging() throws {
        // R10.9, R17.1, R17.2; ports dispose.test.ts case 4
        var switches = ReactiveSwitches()
        switches.turnOn()
        defer { switches.restore() }
        final class Reader: ComponentVM {
            let settings: Settings
            @Computed(\Reader.labelValue) var label: String
            var shade: Memo<String>!
            var command: RelayCommand!

            init(settings: Settings, hub: MessageHubProtocol) {
                self.settings = settings
                super.init(name: "reader", hub: hub, dispatcher: ImmediateDispatcher.shared)
                command = relayCommand(
                    {}, canExecute: { [unowned self] in self.settings.theme != "x" })
                shade = memo { [unowned self] _ in "\(self.settings.theme)!" }
                effect { [unowned self] in _ = self.settings.theme }
                reaction({ [unowned self] in self.settings.theme }, { _, _ in }, alive: true)
            }

            private var labelValue: String { "\(shade.value)\(settings.theme)" }
        }
        let settings = Settings(hub: hub)
        let released = try probe { () -> Reader in
            let reader = Reader(settings: settings, hub: hub)
            try reader.construct()
            XCTAssertTrue(reader.command.canExecute())
            settings.theme = "dark"
            XCTAssertEqual(reader.label, "dark!dark")
            XCTAssertTrue(reader.command.canExecute())
            reader.dispose()
            return reader
        }
        for index in 0..<3 { settings.theme = "theme-\(index)" }
        XCTAssertNil(released())
        XCTAssertEqual(settings.themeNode.observerCount, 0)
    }

    func testR17_1_theGraphReleaseDropsTheClosuresThatCaptureTheViewModelStrongly() throws {
        // R17.1, R17.2: an effect and a memo whose closures capture the
        // view-model strongly (against §4.5) are released by the disposal
        final class Captor: Host {
            var doubled: Memo<Int>!

            init(hub: MessageHubProtocol) {
                super.init(hub: hub)
                doubled = memo { _ in self.n * 2 }
                effect { self.log.append("\(self.doubled.value)") }
            }
        }
        // The reactions are kept past the disposal, as a queued run entry
        // keeps one: they must not keep the view-model through their closures.
        var kept: [ReactiveReaction] = []
        let released = try probe { () -> Captor in
            let captor = Captor(hub: hub)
            try captor.construct()
            captor.n = 1
            XCTAssertEqual(captor.log, ["0", "2"])
            kept = captor._reactions
            captor.dispose()
            return captor
        }
        XCTAssertNil(released())
        XCTAssertEqual(kept.count, 1)
        XCTAssertTrue(kept.allSatisfy(\.isReleased))
    }

    func testR12_4_aReactionStoppedDuringItsOwnRunKeepsNoDependency() throws {
        // R12.4, R13.2 step 3: a run that destructs its own view-model stops
        // its reaction, which then keeps none of that run's reads
        let vm = Host(hub: hub) { vm in
            vm.effect { [unowned vm] in
                if vm.n > 0 { try? vm.destruct() }
            }
        }
        try vm.construct()
        vm.n = 1
        XCTAssertEqual(vm.status, .destructed)
        XCTAssertEqual(vm._reactions.first?.sources.count, 0)
        XCTAssertEqual(vm.nNode.observerCount, 0)
    }

    // ── Leaks (attack-r1-dispose, attack-r2-dispose) ────────────────────

    /// A box that an effect reads its target from.
    private final class Holder {
        var target: Host?
    }

    func testR17_2_anEffectThatDisposesAViewModelItReadInTheSameRunKeepsNoReferenceToIt() throws {
        // R5.7, R17.1, R17.2; ports attack-r1-dispose.test.ts D1
        let owner = Host("longLived", hub: hub)
        try owner.construct()
        let released = probe { () -> Host in
            let holder = Holder()
            let child = Host("child", hub: hub)
            holder.target = child
            owner.effect {
                guard let child = holder.target, child.n > 0 else { return }
                Reactive.untracked { child.dispose() }
                holder.target = nil
            }
            child.n = 1
            return child
        }
        for index in 1...3 { owner.n = index }
        XCTAssertNil(released(), "the disposed child is still reachable")
        // R17.2: the run that read the child's node, released during that
        // run, does not keep it.
        XCTAssertEqual(owner._reactions.count, 1)
        XCTAssertFalse(owner._reactions.contains { $0.sources.contains(where: \.isReleased) })
    }

    func testR17_2_theSameEffectWithTheDisposeMadeOutsideTheRunLetsTheChildGo() throws {
        // R17.2; ports attack-r1-dispose.test.ts D1c
        let owner = Host("longLived", hub: hub)
        try owner.construct()
        let released = probe { () -> Host in
            let holder = Holder()
            let child = Host("child", hub: hub)
            holder.target = child
            var done: Host?
            owner.effect {
                guard let child = holder.target, child.n > 0 else { return }
                holder.target = nil
                done = child
            }
            child.n = 1
            done?.dispose()
            done = nil
            return child
        }
        for index in 1...3 { owner.n = index }
        XCTAssertNil(released())
    }

    func testR11_5_aMemberDisposedEarlyIsNotKeptByItsLongLivedOwner() throws {
        // R11.5, R17.5; ports attack-r2-dispose.test.ts DD1
        let shell = Host("shell", hub: hub)
        try shell.construct()
        let released = try probe { () -> ComponentVM in
            let page = try shell.member(
                ComponentVM(
                    name: "page\(shell.n)", hub: hub, dispatcher: ImmediateDispatcher.shared))
            page.dispose()
            shell.n += 1
            return page
        }
        XCTAssertNil(released(), "the owner's member list keeps the disposed member")
    }

    func testR17_2_aPageThatWasNeverAMemberIsReleasedToo() throws {
        // R17.2; ports attack-r2-dispose.test.ts DD1c
        let shell = Host("shell", hub: hub)
        try shell.construct()
        let released = probe { () -> ComponentVM in
            let page = ComponentVM(name: "page", hub: hub, dispatcher: ImmediateDispatcher.shared)
            page.dispose()
            return page
        }
        XCTAssertNil(released())
    }

    func testR17_2_aDisposedViewModelThatReadLongLivedObjectsIsReleased() throws {
        // R10.7, R15.1, R15.3, R17.2; ports attack-r2-dispose.test.ts DD2
        var switches = ReactiveSwitches()
        switches.turnOn()
        defer { switches.restore() }
        final class Online: ComponentVM {
            @Observed var online = true
            private(set) var save: RelayCommand!

            init(hub: MessageHubProtocol) {
                super.init(name: "settings", hub: hub, dispatcher: ImmediateDispatcher.shared)
                save = relayCommand({}, canExecute: { [unowned self] in online })
            }
        }
        final class Summary: ComponentVM {
            let common: ExpandableState
            let other: ExpandableState
            let settings: Online
            @Computed(\Summary.summaryValue) var summary: String

            init(
                common: ExpandableState, other: ExpandableState, settings: Online,
                hub: MessageHubProtocol
            ) {
                self.common = common
                self.other = other
                self.settings = settings
                super.init(name: "item", hub: hub, dispatcher: ImmediateDispatcher.shared)
                effect { [unowned self] in _ = summary }
            }

            private var summaryValue: String {
                "\(common.isExpanded)/\(Reactive.read(other, "isExpanded") { other.isExpanded })/"
                    + "\(settings.save.canExecute())"
            }
        }
        let common = ExpandableState()
        let other = ExpandableState()
        let settings = Online(hub: hub)
        try settings.construct()
        let released = try probe { () -> Summary in
            let item = Summary(common: common, other: other, settings: settings, hub: hub)
            try item.construct()
            XCTAssertEqual(item.summary, "false/false/true")
            item.dispose()
            return item
        }
        for _ in 0..<3 {
            common.toggleExpansion()
            other.toggleExpansion()
            settings.online.toggle()
            _ = settings.save.canExecute()
        }
        XCTAssertNil(released())
    }

    // ── Dispose during propagation (attack-r1-dispose) ──────────────────

    func testR13_3_aWriteToTheOwnerWhileItsMembersAreDisposedIsAccepted() throws {
        // R13.3 step 3; ports attack-r1-dispose.test.ts D2
        let owner = Host("owner", hub: hub)
        let member = try owner.member(Host("member", hub: hub))
        var statusAtWrite: ConstructionStatus?
        var readBack: Int?
        member.onDispose = { [unowned owner] in
            statusAtWrite = owner.status
            owner.n = 5
            readBack = owner.n
        }
        try owner.construct()
        owner.dispose()
        XCTAssertEqual(statusAtWrite, .constructed)
        XCTAssertEqual(readBack, 5)
    }

    func testR17_4_aDisposeInsideAChangeScopeAnnouncesNothingAndLaterWritesAreIgnored() throws {
        // R7, R17.4; ports attack-r1-dispose.test.ts D3
        final class Pair: ComponentVM {
            @Observed var a = 0
            @Observed var b = 0
            @Computed(\Pair.sumValue) var sum: Int
            private var sumValue: Int { a + b }
        }
        let vm = Pair(name: "pair", hub: hub, dispatcher: ImmediateDispatcher.shared)
        Reactive.activate(vm)
        let names = reactiveHubLog(hub)
        try vm.change {
            vm.a = 1
            vm.dispose()
            vm.b = 2
        }
        XCTAssertEqual(names.items, [])
        XCTAssertEqual(vm.a, 1)
        XCTAssertEqual(vm.b, 0)
        XCTAssertEqual(vm.sum, 0)
    }

    func testR5_6_aComputedThatReadsADisposedMemberSeesItsLastValues() throws {
        // R5.6, R17.1; ports attack-r1-dispose.test.ts D4
        final class Text: ComponentVM {
            @Observed var text = "a"
            @Computed(\Text.upperValue) var upper: String
            private var upperValue: String { text.uppercased() }
        }
        final class Owner: ComponentVM {
            @Observed var suffix = ""
            @Computed(\Owner.labelValue) var label: String
            var child: Text!
            private var labelValue: String {
                "\(child.isConstructed ? "" : "gone:")\(child.upper)\(suffix)"
            }
        }
        let owner = Owner(name: "owner", hub: hub, dispatcher: ImmediateDispatcher.shared)
        owner.child = try owner.member(
            Text(name: "text", hub: hub, dispatcher: ImmediateDispatcher.shared))
        try owner.construct()
        var labels: [String] = []
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === owner && $0.propertyName == "label" }
            .sink { _ in labels.append(owner.label) }
        owner.child.text = "b"
        owner.child.dispose()
        owner.child.text = "c"
        owner.suffix = "!"
        XCTAssertEqual(labels, ["B", "gone:B", "gone:B!"])
        XCTAssertEqual(owner.label, "gone:B!")
        observer.cancel()
    }

    func testR17_1_aSourceDisposedByAnObserverDuringADrainLeavesItsDependentsConsistent() throws {
        // R9.2, R17.1; ports attack-r1-dispose.test.ts D5
        let settings = Settings(hub: hub)
        let a = Item("a", settings: settings, hub: hub)
        let b = Item("b", settings: settings, hub: hub)
        Reactive.activate(a)
        Reactive.activate(b)
        var seen: [String] = []
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }.sink {
            if $0.sender === a { settings.dispose() }
            if $0.sender === a || $0.sender === b {
                seen.append("\($0.senderName)=\(a.label)/\(b.label)")
            }
        }
        settings.theme = "dark"
        settings.theme = "ignored"
        XCTAssertEqual(seen, ["a=DARK/DARK", "b=DARK/DARK"])
        observer.cancel()
    }

    func testR13_3_anOwnerDisposedByItsMembersOnConstructDuringTheWalkEndsDisposed() throws {
        // R13.1 step 4, R13.3; ports attack-r1-dispose.test.ts D6. The first
        // member is disposed inside its own construct hook, so its
        // `_onDispose` runs when that hook returns (LIFE-015).
        final class Member: Host {
            var hook: () -> Void = {}
            override func _onConstruct() throws { hook() }
        }
        var log: [String] = []
        let owner = Host("owner", hub: hub) { owner in
            owner.effect { () -> (() -> Void)? in
                log.append("effect:run")
                return { log.append("effect:cleanup") }
            }
        }
        owner.onDispose = { log.append("owner:dispose") }
        let first = try owner.member(Member("first", hub: hub))
        let second = try owner.member(Member("second", hub: hub))
        first.hook = { [unowned owner] in owner.dispose() }
        second.hook = { log.append("second:construct") }
        for member in [first, second] {
            member.onDispose = { [unowned member] in log.append("\(member.name):dispose") }
        }
        try? owner.construct()
        XCTAssertEqual(owner.status, .disposed)
        XCTAssertEqual(first.status, .disposed)
        XCTAssertEqual(second.status, .disposed)
        XCTAssertEqual(log, ["second:dispose", "owner:dispose", "first:dispose"])
    }

    // ── Reads of disposed view-models (attack-r2-dispose) ───────────────

    func testR5_6_aMemoThatWasNeverReadBeforeTheDisposalCallsItsFunction() {
        // R5.6, R17.1; ports attack-r2-dispose.test.ts DD3
        let box = Host("box", hub: hub)
        let doubled = box.memo { (_: Int?) in 21 * 2 }
        box.dispose()
        XCTAssertEqual(doubled.value, 42)
    }

    func testR5_6_aComputedThatWasNeverEvaluatedBeforeTheDisposalCallsItsGetter() {
        // R5.6, R17.1; ports attack-r2-dispose.test.ts DD4
        final class Box: ComponentVM {
            @Computed(\Box.doubledValue) var doubled: Int
            private var doubledValue: Int { 21 * 2 }
        }
        let box = Box(name: "box", hub: hub, dispatcher: ImmediateDispatcher.shared)
        box.dispose()
        XCTAssertEqual(box.doubled, 42)
    }

    // ── Dispose during propagation (attack-r2-dispose) ──────────────────

    func testR9_5_aViewModelDisposedDuringAProducerFlushAnnouncesItsAcceptedWrites() throws {
        // R9.5, R9.8, R12.3; ports attack-r2-dispose.test.ts DD5 (no
        // stream-fed route)
        final class Mixed: Host {
            @Observed var a = 0
            @Observed var b = 0
        }
        let vm = Mixed("mixed", hub: hub)
        vm.effect { [unowned vm] in
            let value = vm.n
            guard value != 0 else { return }
            vm.a = value
            vm.b = value
            vm._notifyPropertyChanged("legacy")
        }
        try vm.construct()
        var names: [String] = []
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === vm }
            .sink {
                names.append($0.propertyName)
                if $0.propertyName == "a" { vm.dispose() }
            }
        vm.n = 1
        XCTAssertEqual(vm.status, .disposed)
        XCTAssertEqual(names, ["n", "a", "b"], "the helper call after the disposal is dropped")
        observer.cancel()
    }

    func testR9_5_aWriteAcceptedBeforeTheDisposalDuringADrainIsStillAnnounced() throws {
        // R9.5; ports attack-r2-dispose.test.ts DD7
        final class Dialog: Host {
            @Observed var result = ""
            func close(_ value: String) {
                result = value
                dispose()
            }
        }
        final class HandDialog: ComponentVM {
            var result = ""
            func close(_ value: String) {
                result = value
                _notifyPropertyChanged("result")
                dispose()
            }
        }
        let dialog = Dialog("dialog", hub: hub)
        let hand = HandDialog(name: "hand", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let trigger = Host("trigger", hub: hub)
        let closer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.sender === trigger }
            .sink { _ in
                dialog.close("ok")
                hand.close("ok")
            }
        var results: [String] = []
        let observer = hub.messages.compactMap { $0 as? PropertyChangedMessage }
            .filter { $0.propertyName == "result" }
            .sink { results.append($0.senderName) }
        trigger.n = 1
        XCTAssertEqual(dialog.result, "ok", "the write was accepted before the disposal")
        XCTAssertEqual(results.sorted(), ["dialog", "hand"])
        closer.cancel()
        observer.cancel()
    }

    func testR13_2_anEffectCleanupThatDisposesItsViewModelDuringADestructEndsDisposed() throws {
        // R13.2 step 3, R13.3; ports attack-r2-dispose.test.ts DD6 (no
        // stream-fed route)
        let vm = Host(hub: hub) { vm in
            vm.effect { [unowned vm] () -> (() -> Void)? in
                vm.log.append("run:\(vm.n)")
                return {
                    vm.log.append("cleanup")
                    vm.dispose()
                }
            }
            vm.whileConstructed { [unowned vm] in { vm.log.append("teardown") } }
        }
        vm.onDispose = { [unowned vm] in vm.log.append("dispose") }
        try vm.construct()
        try vm.destruct()
        vm.n = 1
        XCTAssertEqual(vm.status, .disposed)
        XCTAssertEqual(vm.log, ["run:0", "teardown", "cleanup", "dispose"])
    }

    // ── Deferred disposal and the teardown's lifecycle calls ────────────

    func testR13_3_aDeferredContainerDisposalClosesItsReactionsAtTheCall() throws {
        // R13.3 steps 1 and 2: a membership transaction defers the rest of
        // the disposal, and no reaction runs from the call on; the teardown
        // comes at the call, before the children
        var log: [String] = []
        let shelf = CompositeVM<ComponentVMBase>(
            name: "shelf", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let child = Host("child", hub: hub)
        child.onDispose = { log.append("child:dispose") }
        shelf.add(child)
        let source = Host("source", hub: hub)
        shelf.effect { () -> (() -> Void)? in
            log.append("run:\(source.n)")
            return { log.append("cleanup") }
        }
        try shelf.construct()
        var deferred = false
        let observer = shelf.collectionChanged.sink { _ in
            guard !deferred else { return }
            deferred = true
            shelf.dispose()
            source.n = 1
            log.append("after the call")
        }
        shelf.add(Host("late", hub: hub))
        XCTAssertEqual(log, ["run:0", "cleanup", "after the call", "child:dispose"])
        XCTAssertEqual(shelf.status, .disposed)
        observer.cancel()
    }

    func testR13_3_aDeferredGroupDisposalClosesItsReactionsAtTheCall() throws {
        // The group case of R13.3 steps 1 and 2, as the composite case above:
        // the teardown comes at the call, before the children
        var log: [String] = []
        let group = GroupVM<ComponentVM>(
            name: "group", hub: hub, dispatcher: ImmediateDispatcher.shared)
        let child = Host("child", hub: hub)
        child.onDispose = { log.append("child:dispose") }
        group.add(child)
        let source = Host("source", hub: hub)
        group.effect { () -> (() -> Void)? in
            log.append("run:\(source.n)")
            return { log.append("cleanup") }
        }
        try group.construct()
        var deferred = false
        let observer = group.collectionChanged.sink { _ in
            guard !deferred else { return }
            deferred = true
            group.dispose()
            source.n = 1
            log.append("after the call")
        }
        group.add(Host("late", hub: hub))
        XCTAssertEqual(log, ["run:0", "cleanup", "after the call", "child:dispose"])
        XCTAssertEqual(group.status, .disposed)
        observer.cancel()
    }

    func testR13_3_aLifecycleCallInATeardownFailsAsDuringTheCascade() throws {
        // R13.3 step 2, spec/02 §7.2: a teardown runs after the disposal
        // started, so a construct, destruct or reconstruct inside it fails
        var errors: [Error] = []
        let vm = Host(hub: hub) { vm in
            vm.whileConstructed { [unowned vm] in
                {
                    do { try vm.destruct() } catch { errors.append(error) }
                }
            }
        }
        try vm.construct()
        vm.dispose()
        XCTAssertEqual(errors.count, 1)
        XCTAssertEqual((errors.first as? StatusTransitionError)?.currentStatus, .disposed)
        XCTAssertEqual(vm.status, .disposed)
    }
}
