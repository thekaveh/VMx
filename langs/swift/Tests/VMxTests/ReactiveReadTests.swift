//
// `Reactive.read(_:_:get:)` and announcement nodes (phase 3b, #2135): a
// computed follows a view-model that still notifies by hand, a registered
// name once the source registers it, and the native nodes of the library
// classes (R15.3, R15.4). Ports `interop` (RSTATE-036's three cases), `fix-r2`
// R15.2 cases 1 and 4, and the §6 question 1 decision. Native tracking is on
// in each test (`ReactiveNativeTestCase`).
//
// A plain object is a usage error that traps (§4.5, §4.7), so the tests ask
// the decision function, which `read` consults, for it.
//
import Combine
import Foundation
import XCTest

@testable import VMx

private let immediate = ImmediateDispatcher.shared

/// A view-model that notifies its `count` by hand.
private final class Legacy: ComponentVM {
    private(set) var count = 0

    func bump() {
        count += 1
        _notifyPropertyChanged("count")
    }

    func raiseOnly() {
        count += 1
        _raisePropertyChanged("count")
    }
}

/// A view-model that registers `count`.
private final class Counted: ComponentVM {
    @Observed var count = 0
}

/// A registered computed over registered state.
private final class Labelled: ComponentVM {
    @Observed var base = 1
    @Computed(\Labelled.labelValue) var label: Int

    private var labelValue: Int { base * 10 }
}

/// A modeled view-model that notifies its `item` by hand.
private final class Boxed: ComponentVMOf<Int> {
    private(set) var item = 0

    func bump() {
        item += 1
        _notifyPropertyChanged("item")
    }
}

/// A new reference at each evaluation.
private final class Shown {
    let item: Int
    init(_ item: Int) { self.item = item }
}

/// A forwarding decorator with a computed over the wrapped property of its
/// name.
private final class Face: ForwardingComponentVM<Int> {
    @Computed(\Face.itemValue, equals: ===) var item: Shown
    private(set) var runs = 0

    private var boxed: Boxed { _wrapped as! Boxed }

    private var itemValue: Shown {
        runs += 1
        return Shown(Reactive.read(boxed, "item") { boxed.item })
    }
}

/// A forwarding decorator that registers `item` as state of its own.
private final class Counting: ForwardingComponentVM<Int> {
    @Observed var item = 0
}

/// A forwarding decorator that overrides a native property and sends its name
/// by hand.
private final class Shouting: ForwardingComponentVM<String> {
    private var suffix = "!"

    override var model: String {
        get { super.model + suffix }
        set { super.model = newValue }
    }

    func shout() {
        suffix += "!"
        _notifyPropertyChanged("model")
    }
}

/// A plain object, which no frame can follow.
private final class Topic {
    let topic = "t1"
}

final class ReactiveReadTests: ReactiveNativeTestCase {
    private let hub = MessageHub()

    // ── interop ─────────────────────────────────────────────────────────

    func testAReactiveViewModelFollowsAHandNotifyingOneThroughRead() {
        // R15.3: interop "follows a hand-notifying one through read()".
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let reactive = ReactiveTestVM("reactive", hub: hub)
        let doubled = reactive.computed("doubled") {
            Reactive.read(legacy, "count") { legacy.count } * 2
        }
        reactive.activate()
        let log = reactiveHubLog(hub)

        legacy.bump()
        XCTAssertEqual(log.take(), ["legacy.count", "reactive.doubled"])
        XCTAssertEqual(doubled.peek(), 2)
    }

    func testOnceTheSourceRegistersTheNameTheSameCallTracksTheNode() throws {
        // R15.4, R15.3: interop "once the source registers the name, the same
        // call tracks the node". The getter reads untracked, so only `read`'s
        // own dependency counts.
        let counted = keep(Counted(name: "migrated", hub: hub, dispatcher: immediate))
        let reactive = ReactiveTestVM("reactive", hub: hub)
        let doubled = reactive.computed("doubled") {
            Reactive.read(counted, "count") { Reactive.untracked { counted.count } } * 2
        }
        reactive.activate()
        let log = reactiveHubLog(hub)

        counted.count = 4
        XCTAssertEqual(log.take(), ["migrated.count", "reactive.doubled"])
        XCTAssertEqual(doubled.peek(), 8)
        // The source's wrappers are bound now: the same call tracks the node.
        let state = try XCTUnwrap(registeredNode("count", of: counted))
        XCTAssertTrue(doubled.sources.contains { $0 === state })
        XCTAssertFalse(doubled.sources.contains { $0.kind == .announcement })
        counted.count = 5
        XCTAssertEqual(log.take(), ["migrated.count", "reactive.doubled"])
        XCTAssertEqual(doubled.peek(), 10)
    }

    func testReadFollowsTheChangeStreamsOfVMxHelpersAndRejectsPlainObjects() async throws {
        // R15.3, R15.1: interop "follows the change streams of VMx helpers and
        // rejects plain objects". The getters read untracked.
        let expansion = ExpandableState()
        let command = AsyncRelayCommand.builder().task {}.build()
        let item = ReactiveTestVM("item", hub: hub)
        let open = item.computed("open") {
            Reactive.read(expansion, "isExpanded") { Reactive.untracked { expansion.isExpanded } }
        }
        let busy = item.computed("busy") {
            Reactive.read(command, "isExecuting") { Reactive.untracked { command.isExecuting } }
        }
        item.activate()
        let log = reactiveHubLog(hub)

        expansion.expand()
        XCTAssertEqual(log.take(), ["item.open"])
        try await command.executeAsync()
        XCTAssertEqual(log.take(), ["item.busy", "item.busy"])
        XCTAssertTrue(open.peek())
        XCTAssertFalse(busy.peek())
        XCTAssertNil(ReactiveInterop.dependency(of: Topic(), "topic"))
        command.dispose()
    }

    // ── fix-r2 R15.2 ────────────────────────────────────────────────────

    func testAHubObserverOfAHandNotifyingViewModelReadsAComputedOverItThroughReadFresh() {
        // R15.2, R15.3: fix-r2 R15.2 case 1.
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let reactive = ReactiveTestVM("reactive", hub: hub)
        let doubled = reactive.computed("doubled") {
            Reactive.read(legacy, "count") { legacy.count } * 2
        }
        reactive.activate()
        let seen = ReactiveLog<String>()
        seen.keep(
            hub.messages.sink { message in
                guard message is PropertyChangedMessage, message.senderObject === legacy else {
                    return
                }
                seen.append("doubled=\(doubled.peek())")
            })

        legacy.bump()
        legacy.bump()
        XCTAssertEqual(seen.take(), ["doubled=2", "doubled=4"])
    }

    func testAnExpansionChangeCommitsBeforeItsStreamDelivers() {
        // R15.2, R15.1: fix-r2 R15.2 case 4. The observer subscribed before
        // the reader was activated.
        let expansion = ExpandableState()
        let item = ReactiveTestVM("item", hub: hub)
        let open = item.computed("open") {
            Reactive.read(expansion, "isExpanded") { expansion.isExpanded }
        }
        let seen = ReactiveLog<Bool>()
        seen.keep(expansion.isExpandedChanged.sink { _ in seen.append(open.peek()) })
        item.activate()

        expansion.expand()
        expansion.collapse()
        XCTAssertEqual(seen.take(), [true, false])
    }

    // ── Announcement nodes (R15.3, §6 question 1) ───────────────────────

    func testADependencyTakenBeforeTheSourceBindsTheNameFollowsTheGraphsOwnAnnouncement() throws {
        // R15.3, §6 question 1: the decision binds nothing, so it is the
        // announcement node of (N, "count"); the graph's own announcement of
        // N's write bumps it in `_notifyPropertyChanged`.
        let counted = keep(Counted(name: "n", hub: hub, dispatcher: immediate))
        let node = try self.node(of: counted, "count")
        XCTAssertEqual(node.kind, .announcement)
        XCTAssertFalse(counted._reactiveLock.withLock { counted._reactiveFlags.isBound })
        let reader = ReactiveTestVM("r", hub: hub)
        let evaluations = ReactiveLog<Int>()
        let value = reader.computed("value") { () -> Int in
            let count = Reactive.read(counted, "count") { Reactive.untracked { counted.count } }
            evaluations.append(count)
            return count
        }
        reader.activate()
        XCTAssertEqual(evaluations.take(), [0])
        XCTAssertEqual(node.version, 0)
        let log = reactiveHubLog(hub)

        counted.count = 1
        XCTAssertEqual(node.version, 1, "the graph's own announcement bumped it")
        XCTAssertEqual(evaluations.take(), [1])
        XCTAssertEqual(log.take(), ["n.count", "r.value"])
        XCTAssertEqual(value.peek(), 1)
    }

    func testALocalOnlyRaiseBumpsTheAnnouncementNode() {
        // R15.3: every emission of the name on the VM-local surface.
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let reactive = ReactiveTestVM("reactive", hub: hub)
        let count = reactive.computed("count") { Reactive.read(legacy, "count") { legacy.count } }
        reactive.activate()
        let log = reactiveHubLog(hub)

        legacy.raiseOnly()
        XCTAssertEqual(log.take(), ["reactive.count"])
        XCTAssertEqual(count.peek(), 1)
    }

    func testAHelperCallInsideAnEvaluationFrameBumpsNoAnnouncementNode() throws {
        // R16.7, R15.3: a getter that notifies a name it reads does not run
        // itself again.
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let reactive = ReactiveTestVM("reactive", hub: hub)
        let go = reactive.state("go", 0)
        let evaluations = ReactiveLog<Int>()
        // Bounded, so a regression fails the test instead of looping.
        let runs = ReactiveLog<Int>()
        let echo = reactive.computed("echo") { () -> Int in
            let count = Reactive.read(legacy, "count") { legacy.count }
            evaluations.append(go.read())
            runs.append(1)
            if runs.items.count <= 10 { legacy._notifyPropertyChanged("count") }
            return count
        }
        let log = reactiveHubLog(hub)
        reactive.activate()
        XCTAssertEqual(evaluations.take(), [0])
        XCTAssertEqual(log.take(), ["legacy.count"], "the publication was delivered")

        // The settle evaluates `echo`, which sends, before the drain
        // announces `go`.
        try go.write(1)
        XCTAssertEqual(evaluations.take(), [1], "evaluated once")
        XCTAssertEqual(log.take(), ["legacy.count", "reactive.go"])
        XCTAssertEqual(echo.peek(), 0)
        XCTAssertEqual(runs.items.count, 2)
        let node = try self.node(of: legacy, "count")
        XCTAssertEqual(node.version, 0, "nothing bumped it")
    }

    func testReadOfARegisteredNameRecordsTheRegisteredNodeWhateverTheGetterReads() throws {
        // R15.3, R15.4: the getter returns a copy and reads no node.
        let counted = keep(Counted(name: "n", hub: hub, dispatcher: immediate))
        counted.count = 2
        let copy = counted.count
        let reader = ReactiveTestVM("r", hub: hub)
        let evaluations = ReactiveLog<Int>()
        let value = reader.computed("value") { () -> Int in
            let read = Reactive.read(counted, "count") { copy }
            evaluations.append(read)
            return read
        }
        reader.activate()
        XCTAssertEqual(evaluations.take(), [2])

        counted.count = 3
        XCTAssertEqual(evaluations.take(), [2], "the reader ran again on the registered node")
        XCTAssertEqual(value.peek(), 2)
    }

    func testTheAnnouncementNodesAreReleasedWhenTheLocalSurfaceCompletes() throws {
        // R15.3, R17.1
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        guard case .nodes? = decide(legacy, "count") else {
            return XCTFail("expected a node")
        }
        XCTAssertNotNil(announcementNode("count", of: legacy))

        legacy.dispose()
        XCTAssertNil(announcementNode("count", of: legacy))
        guard case .getter? = decide(legacy, "count") else {
            return XCTFail("a disposed view-model records nothing")
        }
        XCTAssertNil(announcementNode("count", of: legacy), "no new node after the release")
    }

    func testWithTheSwitchOffReadRecordsNothingAndMakesNoNode() {
        // R15.3, proposal §7.1: `read` belongs to native tracking.
        Reactive.nativeTracking = false
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let expansion = ExpandableState()
        let reactive = ReactiveTestVM("reactive", hub: hub)
        let count = reactive.computed("count") {
            Reactive.read(legacy, "count") { legacy.count }
                + (Reactive.read(expansion, "isExpanded") { expansion.isExpanded } ? 10 : 0)
        }
        reactive.activate()

        XCTAssertNil(legacy._reactiveLock.withLock { legacy._reactiveStorage }, "no storage")
        XCTAssertNil(nativeNode("isExpanded", of: expansion))
        guard case .getter? = decide(legacy, "count"),
            case .getter? = decide(expansion, "isExpanded")
        else { return XCTFail("a name it accepts records nothing") }
        XCTAssertNil(decide(Topic(), "topic"), "a plain object is still refused")
        legacy.bump()
        XCTAssertEqual(count.peek(), 0, "nothing was recorded")
    }

    func testOutsideEveryFrameReadRecordsNothingAndMakesNoNode() {
        // R15.3, R5.5
        let legacy = keep(Legacy(name: "legacy", hub: hub, dispatcher: immediate))
        let expansion = ExpandableState()

        XCTAssertEqual(Reactive.read(legacy, "count") { legacy.count }, 0)
        XCTAssertFalse(Reactive.read(expansion, "isExpanded") { expansion.isExpanded })
        XCTAssertNil(legacy._reactiveLock.withLock { legacy._reactiveStorage }, "no storage")
        XCTAssertNil(nativeNode("isExpanded", of: expansion))
        guard case .getter? = ReactiveInterop.dependency(of: legacy, "count"),
            case .getter? = ReactiveInterop.dependency(of: expansion, "isExpanded")
        else { return XCTFail("a name it accepts records nothing") }
        XCTAssertNil(ReactiveInterop.dependency(of: expansion, "isCollapsed"))
        XCTAssertNil(ReactiveInterop.dependency(of: Topic(), "topic"))
    }

    // ── The decision function ───────────────────────────────────────────

    func testTheDecisionResolvesNativeRegisteredAndAnnouncementNodesAndRefusesPlainObjects()
        throws
    {
        // R15.3, R15.1, R3.10, §4.7
        XCTAssertNil(decide(Topic(), "topic"), "a plain object")

        let expansion = ExpandableState()
        let expanded = try node(of: expansion, "isExpanded")
        XCTAssertEqual(expanded.kind, .native)
        XCTAssertNil(decide(expansion, "isCollapsed"), "no such node")

        let vm = keep(ComponentVM(name: "vm", hub: hub, dispatcher: immediate))
        let status = try node(of: vm, "status")
        XCTAssertEqual(status.kind, .native)
        XCTAssertIdentical(
            status, vm._reactiveLock.withLock { vm._reactiveStorage?.native.node("status") })
        let title = try node(of: vm, "title")
        XCTAssertEqual(title.kind, .announcement)
        XCTAssertIdentical(try node(of: vm, "title"), title, "one node per name")

        // The rows of the view-model classes.
        let list = keep(CompositeVM<ComponentVM>(name: "list", hub: hub, dispatcher: immediate))
        XCTAssertEqual(try node(of: list, "count").kind, .native)
        XCTAssertEqual(try node(of: list, "current").kind, .native)
        let doc = keep(
            ComponentVMOf<String>(name: "doc", initialModel: "a", hub: hub, dispatcher: immediate))
        XCTAssertEqual(try node(of: doc, "modeledHint").kind, .native)

        // A forwarding decorator records its own announcement node, then what
        // the view-model that it wraps gives.
        let decorator = keep(ForwardingComponentVM(doc))
        for name in ["model", "note"] {
            guard case .nodes(let nodes)? = decide(decorator, name) else {
                return XCTFail("no node for \(name)")
            }
            XCTAssertEqual(nodes.count, 2)
            XCTAssertIdentical(nodes.first, announcementNode(name, of: decorator))
            XCTAssertIdentical(nodes.last, try node(of: doc, name))
        }

        // A read-only list and a dictionary's key views resolve on their list.
        let backing = ObservableList<Int>()
        XCTAssertIdentical(
            try node(of: ReadOnlyObservableList(backing), "count"), try node(of: backing, "count"))
        let dictionary = ObservableDictionary<String, Int, String>()
        XCTAssertIdentical(
            try node(of: dictionary, "keys1"), try node(of: dictionary.keys1, "count"))
        XCTAssertNil(decide(dictionary, "entries"))

        // The filtered view, the tree selection, the modal and the
        // notification view-model.
        let view = FilteredCompositeVM(list)
        XCTAssertIdentical(try node(of: view, "visibleCount"), try node(of: view, "visible"))
        XCTAssertEqual(try node(of: view, "current").kind, .native)
        XCTAssertNil(decide(view, "wrap"))
        final class Branch: HierarchicalVM<String, Branch> {}
        let branch = keep(
            Branch(
                model: "branch", childrenFactory: { _ in [] }, hub: hub, dispatcher: immediate,
                name: "branch"))
        XCTAssertEqual(try node(of: TreeSelection(root: branch), "current").kind, .native)
        let modal = BasicModalVM(cancellationResult: 0)
        XCTAssertIdentical(try node(of: modal, "result"), try node(of: modal, "isDismissed"))
        let toast = NotificationVM(
            notification: VMx.Notification(type: .notification, message: "toast"),
            hub: NotificationHub(), scheduler: VirtualTimeScheduler())
        XCTAssertEqual(try node(of: toast, "isResolved").kind, .native)
        XCTAssertIdentical(try node(of: toast, "opacity"), try node(of: toast, "remaining"))

        // A registered computed: its node once activated; before, a plain call.
        let labelled = keep(Labelled(name: "labelled", hub: hub, dispatcher: immediate))
        _ = labelled.label
        guard case .getter? = decide(labelled, "label") else {
            return XCTFail("a computed that is not activated is a plain call")
        }
        Reactive.activate(labelled)
        XCTAssertEqual(try node(of: labelled, "label").kind, .computed)
        XCTAssertEqual(try node(of: labelled, "base").kind, .state)
    }

    // ── Forwarding decorators (R15.3, R3.8) ─────────────────────────────

    private func boxed() -> Boxed {
        keep(Boxed(name: "inner", initialModel: 0, hub: hub, dispatcher: immediate))
    }

    func testADecoratorsComputedOverTheWrappedPropertyOfItsNameRunsOncePerChange() {
        // R15.3: the graph's announcement of the decorator's name is no
        // change of the wrapped property. Each run returns a new reference.
        Reactive.developmentDiagnostics = true
        let inner = boxed()
        let face = keep(Face(inner))
        Reactive.activate(inner)
        XCTAssertEqual(face.item.item, 0)
        XCTAssertEqual(face.runs, 1)
        let log = reactiveHubLog(hub)

        inner.bump()
        XCTAssertEqual(face.runs, 2)
        XCTAssertEqual(log.take(), ["inner.item", "inner.item"])
        XCTAssertEqual(face.item.item, 1)
    }

    func testAnEmissionOfADecoratorBumpsNoNodeOfTheWrappedViewModel() {
        // R15.3; ports test_a_send_of_a_decorator_bumps_no_node_of_the_wrapped
        // _view_model and test_an_automatic_announcement_of_a_decorator_bumps
        // _no_node_of_the_view_model of the Python flavor
        let inner = boxed()
        let decorator = keep(Counting(inner))
        let reader = ReactiveTestVM("r", hub: hub)
        var runs = 0
        let value = reader.computed("value") { () -> Int in
            runs += 1
            return Reactive.read(inner, "item") { inner.item }
        }
        reader.activate()

        decorator._notifyPropertyChanged("item")
        decorator._raisePropertyChanged("item")
        decorator.item = 5
        XCTAssertEqual(runs, 1)
        inner.bump()
        XCTAssertEqual(runs, 2)
        XCTAssertEqual(value.peek(), 1)
    }

    func testASendByAnObserverOfADecoratorsSendIsItsOwn() {
        // R15.3: the wrapped view-model's own send during the delivery
        let inner = boxed()
        let decorator = keep(ForwardingComponentVM(inner))
        let reader = ReactiveTestVM("r", hub: hub)
        let value = reader.computed("value") { Reactive.read(inner, "item") { inner.item } }
        reader.activate()
        var sent = false
        let sink = inner.propertyChanged.sink { name in
            guard name == "item", !sent else { return }
            sent = true
            inner.bump()
        }

        decorator._notifyPropertyChanged("item")
        XCTAssertEqual(value.peek(), 1)
        sink.cancel()
    }

    func testAReadThroughADecoratorFollowsTheNameThatTheDecoratorBindsLater() {
        // R15.3, §6 question 1: the read took the announcement node of the
        // decorator, which the graph's announcement of the bound name bumps
        let decorator = keep(Counting(boxed()))
        let outer = keep(ForwardingComponentVM(decorator))
        for source in [decorator, outer] as [ForwardingComponentVM<Int>] {
            let reader = ReactiveTestVM("r", hub: hub)
            var shown = 0
            let value = reader.computed("value") { Reactive.read(source, "item") { shown } }
            reader.activate()
            shown = decorator.item + 1
            decorator.item = shown
            XCTAssertEqual(value.peek(), shown)
        }
    }

    func testADecoratorsOwnSendOfANativeNameCommitsTheWrappedNode() {
        // R15.1, R15.3; ports test_a_decorators_own_send_of_a_native_name
        // _commits_the_wrapped_node of the Python flavor
        let doc = keep(
            ComponentVMOf<String>(name: "doc", initialModel: "a", hub: hub, dispatcher: immediate))
        let decorator = keep(Shouting(doc))
        let reader = ReactiveTestVM("r", hub: hub)
        let direct = reader.computed("direct") { decorator.model }
        let bridged = reader.computed("bridged") {
            Reactive.read(decorator, "model") { decorator.model }
        }
        reader.activate()
        let log = reactiveHubLog(hub)

        decorator.shout()
        XCTAssertEqual([direct.peek(), bridged.peek()], ["a!!", "a!!"])
        XCTAssertEqual(log.take(), ["doc.model", "r.direct", "r.bridged"])
        doc.model = "b"
        XCTAssertEqual([direct.peek(), bridged.peek()], ["b!!", "b!!"])
    }

    // ── Helpers ─────────────────────────────────────────────────────────

    /// The decision for `name` of `source` inside a running frame, where it
    /// makes the node it records.
    private func decide(_ source: AnyObject, _ name: String) -> ReactiveReadDependency? {
        let decided = ReactiveLog<ReactiveReadDependency?>()
        let probe = ReactiveTestVM("probe", hub: hub)
        probe.computed("decide") { () -> Int in
            decided.append(ReactiveInterop.dependency(of: source, name))
            return 0
        }.activate()
        return decided.take().first ?? nil
    }

    /// The node that `name` of `source` resolves to inside a frame.
    private func node(of source: AnyObject, _ name: String) throws -> ReactiveNode {
        guard case .nodes(let nodes)? = decide(source, name), let node = nodes.last else {
            throw ReactiveError.usage("no node for \(name)")
        }
        return node
    }

    /// The bound node of the registered name `name` of `vm`.
    private func registeredNode(_ name: String, of vm: ComponentVMBase) -> ReactiveNode? {
        vm._reactiveLock.withLock { vm._reactiveStorage?.registered[name] }
    }

    /// The native node `name` of `object`, if its table has one.
    private func nativeNode(_ name: String, of object: some ReactiveNativeObject)
        -> ReactiveVersion?
    {
        ReactiveObjectNodes.shared.withLock { object._reactiveNatives.table.node(name) }
    }

    /// The announcement node `name` of `vm`, if its table has one.
    private func announcementNode(_ name: String, of vm: ComponentVMBase) -> ReactiveVersion? {
        vm._reactiveLock.withLock { vm._reactiveStorage?.announcements.node(name) }
    }
}
