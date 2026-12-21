//
// Producer order at the send paths of the view-model classes (phase 3a,
// #2130): before a view-model sends outside the graph, its queued
// announcements are delivered (R9.8), also before it publishes Disposed
// (R9.5); a disposal inside an open change scope settles nothing of the scope
// (R17.4). Ports `fix-r1` "R9.8 producer order", `attack-r1-ordering` O1,
// O1b, O2 (the re-run), O3 and O4, and `attack-r2-ordering` OR5, OR5c, OR6
// and OR7. Native tracking is on in each test (`ReactiveNativeTestCase`).
//
// The prototype drives O2, OR5 and OR6 from an effect, which #2150 adds. A
// hub observer of a trigger property takes its place, so the effect body runs
// while the hub delivers a message: a send then waits in the hub's FIFO
// (spec/03 §3.3 rule 5). An observer that must run during a producer flush
// observes the view-model's local surface, which delivers at once.
//
import Combine
import Foundation
import XCTest

@testable import VMx

private let immediate = ImmediateDispatcher.shared

/// A view-model with one registered state, `note`.
private final class Noted: ComponentVM {
    @Observed var note = 0
}

/// A composite with one registered state, `note`.
private final class NotedBox: CompositeVM<ComponentVM> {
    @Observed var note = 0
}

/// A composite whose construct hook writes its registered `note`; with
/// auto-construct-on-add its construct ends with the seal (spec/06 §5.1).
private final class SealedBox: CompositeVM<ComponentVM> {
    @Observed var note = 0

    override func _onConstruct() throws {
        try super._onConstruct()
        note = 1
    }
}

/// A view-model whose destruct hook writes its registered `note`.
private final class DestructNoted: ComponentVM {
    @Observed var note = 0

    override func _onDestruct() throws {
        try super._onDestruct()
        note += 1
    }
}

/// A tree node with one registered state, `note`.
private final class NotedNode: HierarchicalVM<String, NotedNode> {
    @Observed var note = 0

    init(_ name: String, hub: MessageHubProtocol) {
        super.init(
            model: name, childrenFactory: { _ in [] }, hub: hub, dispatcher: immediate, name: name)
    }
}

/// `go` triggers what a test's hub observer does.
private final class Trigger: ComponentVM {
    @Observed var go = false
}

/// fix-r1: the state `x`.
private final class Source: ComponentVM {
    @Observed var x = 0
}

/// fix-r1: a computed over another view-model's state, and a direct send.
private final class Doubler: ComponentVM {
    let source: Source
    @Computed(\Doubler.doubledValue) var doubled: Int

    init(_ name: String, source: Source, hub: MessageHubProtocol) {
        self.source = source
        super.init(name: name, hub: hub, dispatcher: immediate)
    }

    private var doubledValue: Int { source.x * 2 }

    func ping() {
        _notifyPropertyChanged("ping")
    }
}

/// O1: a hook that writes registered state.
private final class ReactiveChild: ComponentVM {
    @Observed var ready = false

    override func _onConstruct() throws {
        try super._onConstruct()
        ready = true
    }
}

/// O1: the same view-model, hand-written.
private final class HandChild: ComponentVM {
    private(set) var ready = false

    override func _onConstruct() throws {
        try super._onConstruct()
        ready = true
        _notifyPropertyChanged("ready")
    }
}

/// O2, OR5: registered state next to hand-written state (a partly migrated
/// view-model).
private final class Mixed: ComponentVM {
    @Observed var source = 0
    @Observed var mirror = 0
    @Observed var other = 0
    private(set) var legacy = 0

    /// The effect body of O2 and OR5.
    func mirrorSource(_ value: Int) {
        mirror = value
        legacy = value
        _notifyPropertyChanged("legacy")
    }
}

/// OR5c: the effect body of OR5, hand-written only.
private final class Hand: ComponentVM {
    private(set) var mirror = 0
    private(set) var other = 0
    private(set) var legacy = 0

    func setOther(_ value: Int) {
        other = value
        _notifyPropertyChanged("other")
    }

    func run(_ value: Int) {
        mirror = value
        _notifyPropertyChanged("mirror")
        legacy = value
        _notifyPropertyChanged("legacy")
    }
}

/// O3: two states and their sum.
private final class Pair: ComponentVM {
    @Observed var a = 0
    @Observed var b = 0
    @Computed(\Pair.sumValue) var sum: Int

    private var sumValue: Int { a + b }
}

/// O4: a shared setting.
private final class Settings: ComponentVM {
    @Observed var theme = "light"
}

/// O4: a label over the setting, and a badge over the label.
private final class Badge: ComponentVM {
    let settings: Settings
    @Computed(\Badge.labelValue) var label: String
    @Computed(\Badge.badgeValue) var badge: String

    init(_ name: String, settings: Settings, hub: MessageHubProtocol) {
        self.settings = settings
        super.init(name: name, hub: hub, dispatcher: immediate)
    }

    private var labelValue: String { "\(name):\(settings.theme)" }
    private var badgeValue: String { label.uppercased() }
}

/// OR6: a modeled view-model whose model callback writes registered state
/// and sends by hand.
private final class Doc: ComponentVMOf<String> {
    @Observed var title = "a"
    private(set) var shout = ""

    init(hub: MessageHubProtocol) {
        let hook = ModelHook()
        super.init(
            name: "doc", initialModel: "a", onModelChanged: { hook.run($0) }, hub: hub,
            dispatcher: immediate)
        hook.doc = self
    }

    fileprivate func modelChanged(_ model: String) {
        title = model
        shout = model.uppercased()
        _notifyPropertyChanged("shout")
    }
}

/// Routes `onModelChanged` to the `Doc` that the initializer cannot name yet.
private final class ModelHook {
    weak var doc: Doc?

    func run(_ model: String) {
        doc?.modelChanged(model)
    }
}

/// OR7: two states and a direct send.
private final class Pinger: ComponentVM {
    @Observed var a = 0
    @Observed var b = 0

    func ping() {
        _notifyPropertyChanged("ping")
    }
}

/// R9.5: a state and a computed over it.
private final class Counter: ComponentVM {
    @Observed var a = 0
    @Computed(\Counter.bValue) var b: Int

    private var bValue: Int { a + 1 }
}

final class ReactiveProducerOrderTests: ReactiveNativeTestCase {
    private let hub = MessageHub()
    private var subscriptions: [AnyCancellable] = []

    override func tearDown() {
        subscriptions.removeAll()
        super.tearDown()
    }

    /// Runs `action` each time the hub delivers `sender`'s `name`.
    private func onHub(_ sender: AnyObject, _ name: String, _ action: @escaping () -> Void) {
        subscriptions.append(
            hub.messages.sink { message in
                guard let change = message as? PropertyChangedMessage,
                    change.senderObject === sender, change.propertyName == name
                else { return }
                action()
            })
    }

    /// A trigger whose `go` runs `action` while the drain delivers it.
    private func trigger(_ action: @escaping () -> Void) -> Trigger {
        let trigger = keep(Trigger(name: "trigger", hub: hub, dispatcher: immediate))
        onHub(trigger, "go", action)
        return trigger
    }

    // ── The helper (fix-r1) ─────────────────────────────────────────────

    func testADirectSendDeliversTheQueuedAnnouncementsBeforeItAcrossProducersInQueueOrder() {
        // fix-r1 "R9.8 producer order", R9.8
        let source = keep(Source(name: "source", hub: hub, dispatcher: immediate))
        let doubler = keep(Doubler("mixed", source: source, hub: hub))
        Reactive.activate(doubler)
        let go = trigger {
            source.x = 1
            doubler.ping()
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(log.take(), ["trigger.go", "source.x", "mixed.doubled", "mixed.ping"])
    }

    // ── The status transition (attack-r1-ordering) ──────────────────────

    func testAViewModelConstructedDuringADrainAnnouncesItsHookWriteBeforeConstructed() {
        // attack-r1-ordering O1, R9.8
        let reactive = keep(ReactiveChild(name: "reactive", hub: hub, dispatcher: immediate))
        let hand = keep(HandChild(name: "hand", hub: hub, dispatcher: immediate))
        let go = trigger {
            try? hand.construct()
            try? reactive.construct()
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        let events = log.take()
        let handOrder = events.filter { $0.hasPrefix("hand") }
        let reactiveOrder = events.filter { $0.hasPrefix("reactive") }
            .map { "hand" + $0.dropFirst("reactive".count) }
        XCTAssertEqual(handOrder, ["hand:Constructing", "hand.ready", "hand:Constructed"])
        XCTAssertEqual(reactiveOrder, handOrder, "all events: \(events)")
    }

    func testTheSameConstructAtTopLevelKeepsTheOrder() throws {
        // attack-r1-ordering O1b, R9.8
        let reactive = keep(ReactiveChild(name: "reactive", hub: hub, dispatcher: immediate))
        let log = reactiveMessageLog(hub)

        try reactive.construct()
        XCTAssertEqual(
            log.take(), ["reactive:Constructing", "reactive.ready", "reactive:Constructed"])
    }

    // ── Registered and hand-written sends of one view-model ─────────────

    func testARegisteredWriteAndAHandWrittenSendReachTheHubInStatementOrder() {
        // attack-r1-ordering O2 (the re-run), R9.8: a hub observer of
        // `source` in place of the effect.
        let mixed = keep(Mixed(name: "mixed", hub: hub, dispatcher: immediate))
        onHub(mixed, "source") { mixed.mirrorSource(mixed.source) }
        let log = reactiveMessageLog(hub)

        mixed.source = 1
        XCTAssertEqual(log.take(), ["mixed.source", "mixed.mirror", "mixed.legacy"])
    }

    func testInsideAHubBatchWithAReentrantLocalObserverTheHubDeliversInTheLocalOrder() throws {
        // attack-r1-ordering O3, R8.3, R9.3, R9.7
        let pair = keep(Pair(name: "pair", hub: hub, dispatcher: immediate))
        let local = ReactiveLog<String>()
        local.keep(
            pair.propertyChanged.sink { name in
                local.append("pair.\(name)")
                if name == "a" && pair.b == 0 { pair.b = 1 }
            })
        let log = reactiveMessageLog(hub)

        try hub.batch {
            pair.a = 1
            XCTAssertEqual(log.items, [], "the hub waits for the batch")
        }
        XCTAssertEqual(local.items, ["pair.a", "pair.sum", "pair.b", "pair.sum"])
        XCTAssertEqual(log.take(), local.items)
    }

    func testOneWriteAnnouncesAcrossViewModelsByHeightThenCreationOrder() {
        // attack-r1-ordering O4, R8.1
        let settings = keep(Settings(name: "settings", hub: hub, dispatcher: immediate))
        // A node takes its index when its wrapper binds (R3.5, §4.5): bind
        // in creation order, as the prototype's constructors register.
        let second = keep(Badge("itemB", settings: settings, hub: hub))
        second._bindReactiveWrappers()
        let first = keep(Badge("itemA", settings: settings, hub: hub))
        first._bindReactiveWrappers()
        Reactive.activate(first)
        Reactive.activate(second)
        let log = reactiveMessageLog(hub)

        settings.theme = "dark"
        XCTAssertEqual(
            log.take(),
            ["settings.theme", "itemB.label", "itemA.label", "itemB.badge", "itemA.badge"])
    }

    func testAnAnnouncementSettledDuringAProducerFlushStillPrecedesTheSend() {
        // attack-r2-ordering OR5, R9.8: the end of the flush is found again
        // after each delivery. The local observer of `mirror` runs during the
        // flush and writes `other`.
        let mixed = keep(Mixed(name: "mixed", hub: hub, dispatcher: immediate))
        let local = mixed.propertyChanged.sink { name in
            if name == "mirror" { mixed.other = mixed.mirror }
        }
        subscriptions.append(local)
        let go = trigger { mixed.mirrorSource(1) }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(log.take(), ["trigger.go", "mixed.mirror", "mixed.other", "mixed.legacy"])
    }

    func testTheSameBodyWithHandWrittenSendsOnlyGivesMirrorOtherLegacy() {
        // attack-r2-ordering OR5c, R9.8: the control, outside any delivery.
        let hand = keep(Hand(name: "hand", hub: hub, dispatcher: immediate))
        onHub(hand, "mirror") { hand.setOther(hand.mirror) }
        let log = reactiveMessageLog(hub)

        hand.run(1)
        XCTAssertEqual(log.take(), ["hand.mirror", "hand.other", "hand.legacy"])
    }

    // ── The model assignment ────────────────────────────────────────────

    func testProducerOrderHoldsForUserCodeThatAModelAssignmentCalls() {
        // attack-r2-ordering OR6, R9.8: `title` was written before `shout`
        // was sent.
        let doc = keep(Doc(hub: hub))
        let driver = keep(Source(name: "driver", hub: hub, dispatcher: immediate))
        onHub(driver, "x") { doc.model = "b" }
        let log = reactiveMessageLog(hub)

        driver.x = 1
        XCTAssertEqual(log.take(), ["driver.x", "doc.model", "doc.title", "doc.shout"])
    }

    func testInsideAHubBatchReactiveAndHandWrittenSendsKeepStatementOrder() throws {
        // attack-r2-ordering OR7, R9.7, R9.8
        let pinger = keep(Pinger(name: "mixed", hub: hub, dispatcher: immediate))
        let log = reactiveMessageLog(hub)

        try hub.batch {
            pinger.a = 1
            pinger.ping()
            pinger.b = 2
            XCTAssertEqual(log.items, [], "the hub waits for the batch")
        }
        XCTAssertEqual(log.take(), ["mixed.a", "mixed.ping", "mixed.b"])
    }

    // ── The library classes' send paths ─────────────────────────────────

    func testTheQueuedAnnouncementsOfAContainerPrecedeItsCollectionMessage() {
        // R9.8
        let hub = hub
        let box = keep(NotedBox(name: "box", hub: hub, dispatcher: immediate))
        let go = trigger {
            box.note = 1
            box.add(ComponentVM(name: "row", hub: hub, dispatcher: immediate))
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(log.take(), ["trigger.go", "box.note", "box:collection"])
    }

    func testTheQueuedAnnouncementsOfANodePrecedeItsTreeMessages() {
        // R9.8: the structure message is a send of the node, and the parent
        // message one of the child.
        let root = keep(NotedNode("root", hub: hub))
        let child = keep(NotedNode("child", hub: hub))
        let go = trigger {
            root.note = 1
            child.note = 1
            root.addChild(child)
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(
            log.take(), ["trigger.go", "root.note", "root:tree", "child.note", "child.parent"])

        let again = trigger {
            root.note = 2
            root.invalidateChildren()
        }
        again.go = true
        XCTAssertEqual(log.take(), ["trigger.go", "root.note", "root.children"])
    }

    func testTheQueuedAnnouncementsOfAResourcePrecedeItsStateMessage() throws {
        // R9.8: `note` is a state node of the resource itself.
        let resource = keep(
            AsyncResourceVM(
                name: "res", initialValue: "seed", loader: { "data" }, hub: hub,
                dispatcher: immediate))
        let note = ReactiveSource(owner: resource, name: "note", initial: 0)
        let go = trigger {
            _ = try? note.write(1)
            resource.reset()
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(log.take(), ["trigger.go", "res.note", "res.state"])
    }

    func testTheResourcesCommandRaisesArePartOfItsStatePublication() {
        // R15.2: an observer's write during the raises is announced after all
        // three.
        let resource = keep(
            AsyncResourceVM(
                name: "res", initialValue: "seed", loader: { "data" }, hub: hub,
                dispatcher: immediate))
        let other = keep(Noted(name: "other", hub: hub, dispatcher: immediate))
        let order = ReactiveLog<String>()
        order.keep(
            resource.loadCommand.canExecuteChanged.sink {
                order.append("load")
                other.note += 1
            })
        order.keep(resource.reloadCommand.canExecuteChanged.sink { order.append("reload") })
        order.keep(resource.cancelCommand.canExecuteChanged.sink { order.append("cancel") })
        order.keep(other.propertyChanged.sink { order.append("other.\($0)") })

        resource.reset()
        XCTAssertEqual(order.take(), ["load", "reload", "cancel", "other.note"])
    }

    func testTheQueuedAnnouncementOfASelectedChildPrecedesItsIsCurrentMessage() throws {
        // R9.8: `isCurrent` is a send of the child.
        let list = keep(CompositeVM<Noted>(name: "list", hub: hub, dispatcher: immediate))
        let a = Noted(name: "a", hub: hub, dispatcher: immediate)
        let b = Noted(name: "b", hub: hub, dispatcher: immediate)
        list.add(a)
        list.add(b)
        try list.construct()
        try list.selectComponent(a)
        let go = trigger {
            b.note = 1
            try? list.selectComponent(b)
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(
            log.take(),
            ["trigger.go", "a.isCurrent", "b.note", "b.isCurrent", "list.current"])
    }

    func testTheQueuedAnnouncementsPrecedeTheLocalOnlyRaise() {
        // R9.8
        let vm = keep(Noted(name: "vm", hub: hub, dispatcher: immediate))
        let local = ReactiveLog<String>()
        local.keep(vm.propertyChanged.sink { local.append($0) })
        let go = trigger {
            vm.note = 1
            vm._raisePropertyChanged("raised")
        }

        go.go = true
        XCTAssertEqual(local.take(), ["note", "raised"])
    }

    func testAnObserverRunByTheStatusFlushSeesTheStatusBeforeTheTransition() {
        // R15.2, R9.8: the flush runs before the status is assigned, so the
        // registered and the hand-written view-models look the same.
        let reactive = keep(ReactiveChild(name: "reactive", hub: hub, dispatcher: immediate))
        let hand = keep(HandChild(name: "hand", hub: hub, dispatcher: immediate))
        let seen = ReactiveLog<String>()
        seen.keep(
            reactive.propertyChanged.sink { name in
                if name == "ready" { seen.append("reactive:\(reactive.status.name)") }
            })
        seen.keep(
            hand.propertyChanged.sink { name in
                if name == "ready" { seen.append("hand:\(hand.status.name)") }
            })
        let go = trigger {
            try? hand.construct()
            try? reactive.construct()
        }

        go.go = true
        XCTAssertEqual(seen.take(), ["hand:Constructing", "reactive:Constructing"])
    }

    func testTheQueuedAnnouncementsPrecedeEachTransientStatus() {
        // R9.8, R15.2: before Constructing, and before the Destructing of a
        // reconstruct.
        let vm = keep(Noted(name: "vm", hub: hub, dispatcher: immediate))
        let seen = ReactiveLog<String>()
        seen.keep(
            vm.propertyChanged.sink { name in
                if name == "note" { seen.append(vm.status.name) }
            })
        let construct = trigger {
            vm.note = 1
            try? vm.construct()
        }
        let log = reactiveMessageLog(hub)

        construct.go = true
        XCTAssertEqual(seen.take(), ["Destructed"])
        XCTAssertEqual(log.take(), ["trigger.go", "vm.note", "vm:Constructing", "vm:Constructed"])

        let reconstruct = trigger {
            vm.note = 2
            try? vm.reconstruct()
        }
        reconstruct.go = true
        XCTAssertEqual(seen.take(), ["Constructed"])
        XCTAssertEqual(
            log.take(),
            [
                "trigger.go", "vm.note", "vm:Destructing", "vm:Destructed", "vm:Constructing",
                "vm:Constructed",
            ])
    }

    func testTheFlushRunsBeforeTheReconstructAssignsDestructed() {
        // R15.2, R9.8: the destruct hook's write is delivered while the
        // status is still Destructing.
        let vm = keep(DestructNoted(name: "vm", hub: hub, dispatcher: immediate))
        let seen = ReactiveLog<String>()
        seen.keep(
            vm.propertyChanged.sink { name in
                if name == "note" { seen.append(vm.status.name) }
            })
        let go = trigger {
            try? vm.construct()
            try? vm.reconstruct()
        }

        go.go = true
        XCTAssertEqual(seen.take(), ["Destructing"])
        XCTAssertEqual(vm.status, .constructed)
    }

    func testTheFlushRunsBeforeTheConstructSealFlipsTheStatus() {
        // R15.2, R9.8
        let box = keep(
            SealedBox(name: "box", hub: hub, dispatcher: immediate, autoConstructOnAdd: true))
        box.add(ComponentVM(name: "row", hub: hub, dispatcher: immediate))
        let seen = ReactiveLog<String>()
        seen.keep(
            box.propertyChanged.sink { name in
                if name == "note" { seen.append(box.status.name) }
            })
        let go = trigger { try? box.construct() }

        go.go = true
        XCTAssertEqual(seen.take(), ["Constructing"])
        XCTAssertEqual(box.status, .constructed)
    }

    // ── Disposal (R9.5, R17.4) ──────────────────────────────────────────

    func testAViewModelDeliversItsQueuedAnnouncementsBeforeDisposedAndNothingAfter() {
        // R9.5, R9.8
        let counter = keep(Counter(name: "p", hub: hub, dispatcher: immediate))
        Reactive.activate(counter)
        let go = trigger {
            counter.a = 1
            counter.dispose()
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(log.take(), ["trigger.go", "p.a", "p.b", "p:Disposed"])
        XCTAssertEqual(ReactiveGraph.shared.withLock { $0.queuedAnnouncements(of: counter) }, 0)
        counter.a = 2
        XCTAssertEqual(log.take(), [], "nothing of the view-model after Disposed")
    }

    func testALeafBeingDisposedAdmitsNoTransitionDuringItsFlush() {
        // R9.5, spec/02 §7.2: an observer that the flush runs cannot construct
        // the view-model, as during a container's cascade.
        let vm = keep(Noted(name: "vm", hub: hub, dispatcher: immediate))
        let outcome = ReactiveLog<String>()
        outcome.keep(
            vm.propertyChanged.sink { name in
                guard name == "note" else { return }
                do {
                    try vm.construct()
                    outcome.append("constructed")
                } catch {
                    outcome.append("refused")
                }
            })
        let go = trigger {
            vm.note = 1
            vm.dispose()
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(outcome.take(), ["refused"])
        XCTAssertEqual(log.take(), ["trigger.go", "vm.note", "vm:Disposed"])
        XCTAssertEqual(vm.status, .disposed)
    }

    func testAContainerFlushesItsAnnouncementsAfterItsChildrenAndBeforeDisposed() {
        // R9.5: after the child cascade, before Disposed.
        let box = keep(NotedBox(name: "box", hub: hub, dispatcher: immediate))
        box.add(ComponentVM(name: "row", hub: hub, dispatcher: immediate))
        let go = trigger {
            box.note = 1
            box.dispose()
        }
        let log = reactiveMessageLog(hub)

        go.go = true
        XCTAssertEqual(log.take(), ["trigger.go", "row:Disposed", "box.note", "box:Disposed"])
    }

    func testADisposalInsideAnOpenChangeScopeDoesNotSettleTheScope() throws {
        // R17.4, R9.5
        let counter = keep(Counter(name: "p", hub: hub, dispatcher: immediate))
        let other = keep(Noted(name: "other", hub: hub, dispatcher: immediate))
        Reactive.activate(counter)
        let log = reactiveMessageLog(hub)

        try Reactive.change {
            counter.a = 1
            other.note = 1
            counter.dispose()
            XCTAssertEqual(log.take(), ["p:Disposed"], "the disposal settled nothing")
        }
        XCTAssertEqual(log.take(), ["other.note"], "p's writes in the scope are not announced")
    }
}
