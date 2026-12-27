//
// ComponentVM conformance tests.
//
// Claimed IDs: CVM-001..011 (CVM-003's "no setter" is compiler-shaped in
// Swift — external writes trap per ADR-0037; the test verifies the
// readonly builder and internal update path).
//
import Combine
import XCTest

@testable import VMx

private struct Tab: Equatable {
    let title: String
}

/// Non-`Equatable` *reference* (class) model — exercises the
/// reference-identity default suppression (VMX-005).
private final class RefModel {
    let n: Int
    init(_ n: Int) { self.n = n }
}

/// Records `canExecute()` each time `canExecuteChanged` of a command fires.
private final class CanExecuteRecorder {
    var values: [Bool] = []
    private var subscription: AnyCancellable?

    init(_ command: RelayCommand) {
        subscription = command.canExecuteChanged.sink { [weak self] in
            self?.values.append(command.canExecute())
        }
    }
}

/// Records the result of `countFromAnotherThread` each time `canExecuteChanged` fires.
private final class MembershipCountRecorder {
    var values: [Int?] = []
    private var subscription: AnyCancellable?

    init(_ command: RelayCommand, read: @escaping () -> Int) {
        subscription = command.canExecuteChanged.sink { [weak self] in
            self?.values.append(countFromAnotherThread(read))
        }
    }
}

private final class CountBox {
    var value: Int?
}

/// Reads on another thread. Returns nil when the read does not finish within five
/// seconds: a read blocks while the calling thread holds the container's
/// membership gate, so nil means the subscriber ran under that gate (ADR-0242).
private func countFromAnotherThread(_ read: @escaping () -> Int) -> Int? {
    let box = CountBox()
    let done = DispatchSemaphore(value: 0)
    DispatchQueue.global().async {
        box.value = read()
        done.signal()
    }
    guard done.wait(timeout: .now() + 5) == .success else { return nil }
    return box.value
}

private final class NotificationProbeVM: ComponentVMBase {
    private var storedValue = 0
    /// How many times `value` was read.
    private(set) var valueReads = 0

    var value: Int {
        get {
            valueReads += 1
            return storedValue
        }
        set {
            guard storedValue != newValue else { return }
            storedValue = newValue
            _notifyPropertyChanged("value")
        }
    }

    func emitOtherNotification() {
        _notifyPropertyChanged("other")
    }

    func emitValueNotification() {
        _notifyPropertyChanged("value")
    }

    func raiseLocalValueNotification() {
        _raisePropertyChanged("value")
    }
}

/// Records when its dispose hook runs and the status that the hook reads.
private final class LoggingDisposeVM: ComponentVMBase {
    var events: [String] = []
    var statusInHook: ConstructionStatus?

    override var type: ViewModelType { .component }

    init(hub: MessageHubProtocol) {
        super.init(name: "logging", hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    override func _onDispose() {
        events.append("hook")
        statusInHook = status
    }
}

final class ComponentVMTests: XCTestCase {
    func testDisposeHookRunsAfterTheDisposedPublication() throws {
        let hub = MessageHub()
        let vm = LoggingDisposeVM(hub: hub)
        let cancel = hub.messages
            .compactMap { ($0 as? ConstructionStatusChangedMessage)?.status }
            .sink { if $0 == .disposed { vm.events.append("disposed message") } }
        try vm.construct()

        vm.dispose()

        XCTAssertEqual(vm.events, ["disposed message", "hook"])
        XCTAssertEqual(vm.statusInHook, .disposed)
        cancel.cancel()
    }

    /// CVM-001 — Construct emits ConstructionStatusChangedMessage(Constructed).
    func testCvm001ConstructEmitsStatusMessage() throws {
        let hub = MessageHub()
        let vm = try ComponentVM.builder()
            .name("c")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var seen: [ConstructionStatus] = []
        let cancel = hub.messages
            .compactMap { ($0 as? ConstructionStatusChangedMessage)?.status }
            .sink { seen.append($0) }

        try vm.construct()

        // Catalog CVM-001: exactly [Constructing, Constructed] in order, and the
        // VM reports isConstructed (not merely "contains Constructed").
        XCTAssertEqual(seen, [.constructing, .constructed])
        XCTAssertTrue(vm.isConstructed)
        cancel.cancel()
    }

    /// CVM-002 — Modeled component fires PropertyChanged("model") on set
    /// (camelCase per the Swift idiom, spec/04 §4 / ADR-0006).
    func testCvm002ModelChangePublishes() throws {
        let hub = MessageHub()
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .modelEquals(==)
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var seen: [String] = []
        let cancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { seen.append($0) }

        vm.model = Tab(title: "settings")

        XCTAssertTrue(seen.contains("model"))
        cancel.cancel()
    }

    /// CVM-003 — ReadonlyComponentVM exposes no usable Model setter.
    /// Swift cannot remove the inherited setter, so external writes trap
    /// (ADR-0037); this verifies the dedicated readonly builder
    /// (`ReadonlyComponentVMOfBuilder<Model>()` — the direct entry, since a
    /// static `builder()` shadow is ambiguous/inexpressible in Swift)
    /// produces the readonly type and internal updates flow via `_setModel`.
    func testCvm003ReadonlyBuilderProducesReadonlyVM() throws {
        let vm = try ReadonlyComponentVMOfBuilder<Tab>()
            .name("r")
            .model(Tab(title: "fixed"))
            .withNullServices()
            .build()
        XCTAssertEqual(vm.type, .readOnlyComponent)
        XCTAssertEqual(vm.model.title, "fixed")

        vm._setModel(Tab(title: "service-updated"))  // @testable internal path
        XCTAssertEqual(vm.model.title, "service-updated")
    }

    /// CVM-004 — `modeledHint` is recomputed when the model changes AND a
    /// PropertyChangedMessage("modeledHint") is emitted on the hub (both catalog
    /// clauses; the prior test built with null services so the hub clause was
    /// unobservable).
    func testCvm004ModeledHintRecomputed() throws {
        let hub = MessageHub()
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .modeledHinter { $0.title.uppercased() }
            .modelEquals(==)
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        XCTAssertEqual(vm.modeledHint, "HOME")

        var hintMessages: [String] = []
        let cancel = hub.messages
            .compactMap { msg -> String? in
                guard let pcm = msg as? PropertyChangedMessage, pcm.sender === vm,
                    pcm.propertyName == "modeledHint"
                else { return nil }
                return pcm.propertyName
            }
            .sink { hintMessages.append($0) }

        vm.model = Tab(title: "settings")

        XCTAssertEqual(vm.modeledHint, "SETTINGS")
        XCTAssertEqual(
            hintMessages.count, 1,
            "exactly one PropertyChangedMessage(modeledHint) on model change")
        cancel.cancel()
    }

    /// CVM-005 — Name and Hint are immutable post-construction. In Swift
    /// immutability is compiler-enforced (`let`); this asserts the values
    /// land and survive a lifecycle cycle.
    func testCvm005IdentityProperties() throws {
        let vm = try ComponentVM.builder()
            .name("hello")
            .hint("greeting")
            .withNullServices()
            .build()
        XCTAssertEqual(vm.name, "hello")
        XCTAssertEqual(vm.hint, "greeting")
        XCTAssertEqual(vm.type, .component)
        XCTAssertEqual(vm.status, .destructed)

        try vm.construct()
        XCTAssertEqual(vm.name, "hello")
        XCTAssertEqual(vm.hint, "greeting")
    }

    /// CVM-006 — SelectCommand can_execute reflects selection state.
    func testCvm006SelectCommandReflectsSelectionState() throws {
        let hub = MessageHub()
        let child = try ComponentVM.builder()
            .name("child")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let comp = try CompositeVM<ComponentVM>.builder()
            .name("c")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .children { [child] }
            .build()
        try comp.construct()

        XCTAssertTrue(child.selectCommand.canExecute(), "constructed and not current")

        child.selectCommand.execute()

        XCTAssertTrue(comp.current === child)
        XCTAssertFalse(child.selectCommand.canExecute(), "already current")
        XCTAssertTrue(child.deselectCommand.canExecute())
    }

    /// CVM-011 — Select, the old child's deselect, add and remove re-raise the
    /// selection commands, and each subscriber reads the new `canExecute()`. A
    /// subscriber that reads its container from another thread sees the committed
    /// membership, so the notification runs with no container lock held (ADR-0242).
    func testCvm011SelectionCommandsRenotifyOnSelectionInputs() throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let a = try ComponentVM.builder()
            .name("a").services(hub: hub, dispatcher: dispatcher).build()
        let b = try ComponentVM.builder()
            .name("b").services(hub: hub, dispatcher: dispatcher).build()
        let parent = try CompositeVM<ComponentVM>.builder()
            .name("p").services(hub: hub, dispatcher: dispatcher)
            .children { [a, b] }.build()
        try parent.construct()

        let selectSeen = CanExecuteRecorder(a.selectCommand)
        let deselectSeen = CanExecuteRecorder(a.deselectCommand)
        a.select()
        XCTAssertEqual(selectSeen.values, [false])
        XCTAssertEqual(deselectSeen.values, [true])
        selectSeen.values.removeAll()
        deselectSeen.values.removeAll()

        b.select()
        XCTAssertEqual(deselectSeen.values, [false], "the old child's DeselectCommand notifies")
        XCTAssertEqual(selectSeen.values, [true])

        let c = try ComponentVM.builder()
            .name("c").services(hub: hub, dispatcher: dispatcher).build()
        try c.construct()
        let addedSeen = CanExecuteRecorder(c.selectCommand)
        let countSeen = MembershipCountRecorder(c.selectCommand) { parent.count }
        parent.add(c)
        XCTAssertEqual(addedSeen.values, [true])
        XCTAssertEqual(countSeen.values, [3])
        addedSeen.values.removeAll()
        countSeen.values.removeAll()

        _ = parent.remove(c)
        XCTAssertEqual(addedSeen.values, [false])
        XCTAssertEqual(countSeen.values, [2])
    }

    /// CVM-007 — helper emits one hub notification before one local notification.
    func testCvm007NotificationHelperEmitsHubThenLocalOnce() {
        let hub = MessageHub()
        let vm = NotificationProbeVM(
            name: "probe", hub: hub, dispatcher: ImmediateDispatcher.shared
        )
        var trace: [String] = []
        let hubCancel = hub.messages.sink { message in
            if let change = message as? PropertyChangedMessage,
                change.propertyName == "value"
            {
                trace.append("hub:\(vm.value)")
            }
        }
        let localCancel = vm.propertyChanged.sink { name in
            trace.append("local:\(name):\(vm.value)")
        }

        vm.value = 7

        XCTAssertEqual(trace, ["hub:7", "local:value:7"])
        hubCancel.cancel()
        localCancel.cancel()
    }

    /// CVM-007 — deferred delivery and re-entrant disposal preserve the pair.
    func testCvm007DeferredDeliveryAndReentrantDisposalCompletePair() throws {
        let batchedHub = MessageHub()
        let batchedVM = NotificationProbeVM(
            name: "batched", hub: batchedHub, dispatcher: ImmediateDispatcher.shared
        )
        var batchedTrace: [String] = []
        let batchedHubCancel = batchedHub.messages.sink { message in
            if let change = message as? PropertyChangedMessage,
                change.propertyName == "value"
            {
                batchedTrace.append("hub")
            }
        }
        let batchedLocalCancel = batchedVM.propertyChanged.sink { name in
            if name == "value" { batchedTrace.append("local") }
        }

        try batchedHub.batch { batchedVM.value = 7 }

        XCTAssertEqual(batchedTrace, ["local", "hub"])
        batchedHubCancel.cancel()
        batchedLocalCancel.cancel()

        let disposingHub = MessageHub()
        let disposingVM = NotificationProbeVM(
            name: "disposing", hub: disposingHub, dispatcher: ImmediateDispatcher.shared
        )
        var disposingTrace: [String] = []
        let disposingHubCancel = disposingHub.messages.sink { message in
            if let change = message as? PropertyChangedMessage,
                change.propertyName == "value"
            {
                disposingTrace.append("hub")
                disposingVM.dispose()
            }
        }
        let disposingLocalCancel = disposingVM.propertyChanged.sink { name in
            if name == "value" { disposingTrace.append("local") }
        }

        disposingVM.value = 7

        XCTAssertEqual(disposingTrace, ["hub", "local"])
        disposingHubCancel.cancel()
        disposingLocalCancel.cancel()
    }

    /// CVM-008 — the setter's equality guard suppresses both channels.
    func testCvm008EqualityGuardSuppressesBothChannels() {
        let hub = MessageHub()
        let vm = NotificationProbeVM(
            name: "probe", hub: hub, dispatcher: ImmediateDispatcher.shared
        )
        var hubNames: [String] = []
        var localNames: [String] = []
        let hubCancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { hubNames.append($0) }
        let localCancel = vm.propertyChanged.sink { localNames.append($0) }

        vm.value = 7
        vm.value = 7

        XCTAssertEqual(hubNames, ["value"])
        XCTAssertEqual(localNames, ["value"])
        hubCancel.cancel()
        localCancel.cancel()
    }

    /// CVM-009 — helper and local-only raise calls after disposal are silent
    /// on both channels.
    func testCvm009NotificationHelperIsInertAfterDisposal() {
        let hub = MessageHub()
        let vm = NotificationProbeVM(
            name: "probe", hub: hub, dispatcher: ImmediateDispatcher.shared
        )
        var hubNames: [String] = []
        var localNames: [String] = []
        let hubCancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { hubNames.append($0) }
        let localCancel = vm.propertyChanged.sink { localNames.append($0) }
        vm.dispose()
        hubNames.removeAll()
        localNames.removeAll()

        vm.emitValueNotification()
        // The local-only primitive is inert after disposal too (ADR-0223).
        vm.raiseLocalValueNotification()

        XCTAssertEqual(hubNames, [])
        XCTAssertEqual(localNames, [])
        hubCancel.cancel()
        localCancel.cancel()
    }

    /// CVM-010 — modeled components explicitly republish the retained model.
    func testCvm010ModeledComponentsExplicitlyRepublishRetainedModel() throws {
        let model = RefModel(7)
        var hinterCalls = 0
        var callbackCalls = 0
        var comparatorCalls = 0
        let hub = MessageHub()
        let vm = try ComponentVMOf<RefModel>.builder()
            .name("writable")
            .model(model)
            .modeledHinter { value in
                hinterCalls += 1
                return "hint:\(value.n)"
            }
            .modelEquals { lhs, rhs in
                comparatorCalls += 1
                return lhs === rhs
            }
            .onModelChanged { _ in callbackCalls += 1 }
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let hint = vm.modeledHint
        let hinterCallsAfterBuild = hinterCalls
        let comparatorCallsBeforeRepublish = comparatorCalls
        var trace: [String] = []
        let hubCancel = hub.messages.sink { message in
            if let change = message as? PropertyChangedMessage,
                change.propertyName == "model", change.senderObject === vm
            {
                trace.append("hub:model")
            }
        }
        let localCancel = vm.propertyChanged.sink { name in
            if name == "model" { trace.append("local:model") }
        }

        vm.republishModel()

        XCTAssertTrue(vm.model === model)
        XCTAssertEqual(vm.modeledHint, hint)
        XCTAssertEqual(hinterCalls, hinterCallsAfterBuild)
        XCTAssertEqual(comparatorCalls, comparatorCallsBeforeRepublish)
        XCTAssertEqual(callbackCalls, 0)
        XCTAssertEqual(trace, ["hub:model", "local:model"])

        trace.removeAll()
        vm.model = model
        XCTAssertEqual(trace, [])

        let replacement = RefModel(8)
        trace.removeAll()
        vm.model = replacement

        XCTAssertTrue(vm.model === replacement)
        XCTAssertEqual(vm.modeledHint, "hint:8")
        XCTAssertEqual(hinterCalls, hinterCallsAfterBuild + 1)
        XCTAssertEqual(callbackCalls, 1)
        XCTAssertGreaterThan(comparatorCalls, comparatorCallsBeforeRepublish)
        XCTAssertEqual(trace, ["hub:model", "local:model"])
        hubCancel.cancel()
        localCancel.cancel()

        let readonlyHub = MessageHub()
        let readonlyVM = try ReadonlyComponentVMOfBuilder<RefModel>()
            .name("readonly")
            .model(model)
            .services(hub: readonlyHub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var readonlyTrace: [String] = []
        let readonlyHubCancel = readonlyHub.messages.sink { message in
            if let change = message as? PropertyChangedMessage,
                change.propertyName == "model"
            {
                readonlyTrace.append("hub:model")
            }
        }
        let readonlyLocalCancel = readonlyVM.propertyChanged.sink { name in
            if name == "model" { readonlyTrace.append("local:model") }
        }

        readonlyVM.republishModel()

        XCTAssertTrue(readonlyVM.model === model)
        XCTAssertEqual(readonlyTrace, ["hub:model", "local:model"])
        readonlyHubCancel.cancel()
        readonlyLocalCancel.cancel()

        let wrappedHub = MessageHub()
        let wrapped = try ComponentVMOf<RefModel>.builder()
            .name("wrapped")
            .model(model)
            .services(hub: wrappedHub, dispatcher: ImmediateDispatcher.shared)
            .build()
        let forwarding = ForwardingComponentVM(wrapped)
        var forwardedSenders: [AnyObject] = []
        var forwardedLocal: [String] = []
        let forwardedHubCancel = wrappedHub.messages.sink { message in
            if let change = message as? PropertyChangedMessage,
                change.propertyName == "model"
            {
                forwardedSenders.append(change.senderObject)
            }
        }
        let forwardedLocalCancel = forwarding.propertyChanged.sink { name in
            forwardedLocal.append(name)
        }

        forwarding.republishModel()

        XCTAssertEqual(forwardedSenders.count, 1)
        XCTAssertTrue(forwardedSenders[0] === wrapped)
        XCTAssertEqual(forwardedLocal, ["model"])
        forwardedHubCancel.cancel()
        forwardedLocalCancel.cancel()

        let nullVM = try ComponentVMOf<RefModel>.builder()
            .name("null")
            .model(model)
            .withNullServices()
            .build()
        var nullLocal: [String] = []
        let nullCancel = nullVM.propertyChanged.sink { nullLocal.append($0) }

        nullVM.republishModel()

        XCTAssertEqual(nullLocal, ["model"])
        nullCancel.cancel()

        let disposedHub = MessageHub()
        let disposedVM = try ComponentVMOf<RefModel>.builder()
            .name("disposed")
            .model(model)
            .services(hub: disposedHub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var disposedHubNames: [String] = []
        var disposedLocal: [String] = []
        let disposedHubCancel = disposedHub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { disposedHubNames.append($0) }
        let disposedLocalCancel = disposedVM.propertyChanged.sink { disposedLocal.append($0) }
        disposedVM.dispose()
        disposedHubNames.removeAll()
        disposedLocal.removeAll()

        disposedVM.republishModel()

        XCTAssertEqual(disposedHubNames, [])
        XCTAssertEqual(disposedLocal, [])
        disposedHubCancel.cancel()
        disposedLocalCancel.cancel()

        let reentrantHub = MessageHub()
        let reentrantVM = try ComponentVMOf<RefModel>.builder()
            .name("reentrant")
            .model(model)
            .services(hub: reentrantHub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var reentered = false
        var reentrantTrace: [String] = []
        let reentrantHubCancel = reentrantHub.messages.sink { message in
            guard let change = message as? PropertyChangedMessage,
                change.propertyName == "model"
            else { return }
            reentrantTrace.append("hub:model")
            guard !reentered else { return }
            reentered = true
            reentrantVM.republishModel()
        }
        let reentrantLocalCancel = reentrantVM.propertyChanged.sink { name in
            if name == "model" { reentrantTrace.append("local:model") }
        }

        reentrantVM.republishModel()

        XCTAssertEqual(
            reentrantTrace,
            ["hub:model", "local:model", "hub:model", "local:model"]
        )
        reentrantHubCancel.cancel()
        reentrantLocalCancel.cancel()
    }

    /// CVM-017 — a model equality that compares only `id` makes an equal-id candidate silent.
    func testCvm017ModelEqualityComparesOnlyTheKey() throws {
        struct Keyed {
            let id: Int
            let content: String
        }

        var comparedCurrent: [String] = []
        var comparedCandidate: [String] = []
        var callbackContents: [String] = []
        let hub = MessageHub()
        let vm = try ComponentVMOf<Keyed>.builder()
            .name("keyed")
            .model(Keyed(id: 1, content: "first"))
            .modeledHinter { value in "hint:\(value.content)" }
            .modelEquals { lhs, rhs in
                comparedCurrent.append(lhs.content)
                comparedCandidate.append(rhs.content)
                return lhs.id == rhs.id
            }
            .onModelChanged { callbackContents.append($0.content) }
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var hubNames: [String] = []
        var localNames: [String] = []
        let hubCancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { hubNames.append($0) }
        let localCancel = vm.propertyChanged.sink { localNames.append($0) }

        vm.model = Keyed(id: 1, content: "changed")

        XCTAssertEqual(hubNames, [])
        XCTAssertEqual(localNames, [])
        XCTAssertEqual(vm.model.content, "first")
        XCTAssertEqual(vm.modeledHint, "hint:first")
        XCTAssertEqual(callbackContents, [])
        XCTAssertEqual(comparedCurrent, ["first"])
        XCTAssertEqual(comparedCandidate, ["changed"])

        vm.model = Keyed(id: 2, content: "other")

        // The changed hint also publishes `modeledHint`; only `model` counts here.
        XCTAssertEqual(hubNames.filter { $0 == "model" }, ["model"])
        XCTAssertEqual(localNames.filter { $0 == "model" }, ["model"])
        XCTAssertEqual(vm.model.id, 2)
        XCTAssertEqual(vm.modeledHint, "hint:other")
        XCTAssertEqual(callbackContents, ["other"])
        hubCancel.cancel()
        localCancel.cancel()
    }

    /// Modeled component starts with its initial model.
    func testModeledInitialModel() throws {
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .withNullServices()
            .build()
        XCTAssertEqual(vm.model.title, "home")
    }

    /// Setting `model` to an equal value does NOT publish
    /// (spec/05 §3 rule 1, with an explicit equality predicate).
    func testModelEqualSetIsNoOp() throws {
        let hub = MessageHub()
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .modelEquals(==)
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var seen: [String] = []
        let cancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { seen.append($0) }

        vm.model = Tab(title: "home")

        XCTAssertFalse(seen.contains("model"))
        cancel.cancel()
    }

    /// Equatable models default to `==` via the builder — no explicit
    /// `.modelEquals` needed (regression: the builder previously fell back
    /// to an always-false predicate despite the documented default).
    func testEquatableBuilderDefaultsToEquality() throws {
        let hub = MessageHub()
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var seen: [String] = []
        let cancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { seen.append($0) }

        vm.model = Tab(title: "home")  // equal — suppressed by the == default
        XCTAssertFalse(seen.contains("model"))

        vm.model = Tab(title: "settings")  // different — fires
        XCTAssertTrue(seen.contains("model"))
        cancel.cancel()
    }

    /// `propertyChanged` (in-process publisher) emits property names on
    /// model change.
    func testPropertyChangedPublisherFires() throws {
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .modelEquals(==)
            .withNullServices()
            .build()
        var seen: [String] = []
        let cancel = vm.propertyChanged.sink { seen.append($0) }
        vm.model = Tab(title: "next")
        XCTAssertTrue(seen.contains("model"))
        cancel.cancel()
    }

    /// Builder `onModelChanged` callback fires on model set (path no test,
    /// example, or doc exercised).
    func testBuilderOnModelChangedFires() throws {
        var seen: [Tab] = []
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .onModelChanged { seen.append($0) }
            .withNullServices()
            .build()

        vm.model = Tab(title: "settings")

        XCTAssertEqual(seen.map(\.title), ["settings"])
    }

    /// VMX-005 — a non-`Equatable` *class* model suppresses a re-publish when
    /// set to the *same instance* (HUB-005 idempotent-set via reference
    /// identity, parity with C#/Py/TS); a different instance still publishes.
    /// Previously the non-Equatable default was a constant-`false` predicate,
    /// so every set — including the same instance — published.
    func testNonEquatableClassModelSuppressesIdentitySet() throws {
        let hub = MessageHub()
        let first = RefModel(1)
        let vm = try ComponentVMOf<RefModel>.builder()
            .name("ref")
            .model(first)
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var seen: [String] = []
        let cancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { seen.append($0) }

        vm.model = first  // same instance — suppressed (HUB-005)
        XCTAssertFalse(seen.contains("model"), "identity-equal set must not publish")

        vm.model = RefModel(2)  // different instance — publishes
        XCTAssertTrue(seen.contains("model"), "a different instance must publish")
        cancel.cancel()
    }

    /// VMX-100 — `ReadonlyComponentVMOf.readonlyBuilder()` is the distinctly
    /// named, correctly-typed entry point: it produces a read-only VM (the
    /// inherited static `builder()` would produce a *writable* `ComponentVMOf`).
    func testReadonlyBuilderEntryPointProducesReadonlyVM() throws {
        let vm = try ReadonlyComponentVMOf<Tab>.readonlyBuilder()
            .name("r")
            .model(Tab(title: "fixed"))
            .withNullServices()
            .build()
        XCTAssertEqual(vm.type, .readOnlyComponent)
        XCTAssertEqual(vm.model.title, "fixed")
    }

    /// The read-only builder keeps the `==` default for an `Equatable` model, so
    /// an equal internal assignment publishes nothing (#1598).
    func testReadonlyBuilderKeepsEquatableDefault() throws {
        let hub = MessageHub()
        let vm = try ReadonlyComponentVMOfBuilder<Tab>()
            .name("tab")
            .model(Tab(title: "fixed"))
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        var seen: [String] = []
        let cancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { seen.append($0) }

        vm._setModel(Tab(title: "fixed"))
        XCTAssertFalse(seen.contains("model"), "an equal model publishes nothing")

        vm._setModel(Tab(title: "other"))
        XCTAssertTrue(seen.contains("model"), "a changed model publishes")
        cancel.cancel()
    }

    /// CVM-014 — observeProperty emits the current value during subscribe, then each changed value, and ignores other names.
    func testCvm014TypedPropertyStreamStartsWithCurrentValue() {
        let vm = NotificationProbeVM(
            name: "probe", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared
        )
        vm.value = 3
        var values: [Int] = []
        let cancel = observeProperty(vm, "value", \.value).sink { values.append($0) }
        XCTAssertEqual(values, [3], "the first value arrives during the subscribe call")
        vm.value = 4
        XCTAssertEqual(values, [3, 4])
        let readsBefore = vm.valueReads
        vm.emitOtherNotification()
        XCTAssertEqual(values, [3, 4])
        XCTAssertEqual(
            vm.valueReads, readsBefore, "a notification of another name does not read the property")

        var other: [Int] = []
        let otherCancel = observeProperty(vm, "other", \.value).sink { other.append($0) }
        XCTAssertEqual(other, [4], "the start value arrives during subscribe")
        vm.value = 5
        XCTAssertEqual(other, [4], "a notification of another name does not emit")
        cancel.cancel()
        otherCancel.cancel()
    }

    /// CVM-015 — observeProperty skips an unchanged value, honours custom equality, and gives each subscription its own baseline.
    func testCvm015TypedPropertyStreamEqualityAndBaselines() {
        let vm = NotificationProbeVM(
            name: "probe", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared
        )
        var first: [Int] = []
        let firstCancel = observeProperty(vm, "value", \.value).sink { first.append($0) }
        vm.emitValueNotification()
        XCTAssertEqual(first, [0], "an unchanged value emits nothing")

        var parity: [Int] = []
        let parityCancel = observeProperty(
            vm, "value", \.value, isEqual: { $0 % 2 == $1 % 2 }
        ).sink { parity.append($0) }
        vm.value = 2
        XCTAssertEqual(parity, [0], "a custom-equal value is suppressed")
        XCTAssertEqual(first, [0, 2])
        vm.value = 3
        XCTAssertEqual(parity, [0, 3])

        var second: [Int] = []
        let secondCancel = observeProperty(vm, "value", \.value).sink { second.append($0) }
        XCTAssertEqual(second, [3], "a second subscriber starts from its own current value")
        vm.value = 4
        XCTAssertEqual(first, [0, 2, 3, 4])
        XCTAssertEqual(second, [3, 4])
        firstCancel.cancel()
        parityCancel.cancel()
        secondCancel.cancel()
    }

    /// CVM-016 — disposal completes the stream after IsConstructed false; a later subscription emits nothing and completes; a cancelled subscription receives nothing more.
    func testCvm016TypedPropertyStreamCompletesOnDisposal() throws {
        let vm = NotificationProbeVM(
            name: "probe", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared
        )
        try vm.construct()
        var constructed: [Bool] = []
        var constructedCompletions = 0
        let constructedCancel = observeProperty(vm, "isConstructed", \.isConstructed).sink(
            receiveCompletion: { _ in constructedCompletions += 1 },
            receiveValue: { constructed.append($0) }
        )
        XCTAssertEqual(constructed, [true])

        var cancelled: [Int] = []
        let cancelledStream = observeProperty(vm, "value", \.value).sink { cancelled.append($0) }
        cancelledStream.cancel()

        vm.dispose()
        XCTAssertEqual(
            constructed, [true, false], "disposal raises IsConstructed false before completion")
        XCTAssertEqual(constructedCompletions, 1)

        var late: [Int] = []
        var lateCompletions = 0
        let lateCancel = observeProperty(vm, "value", \.value).sink(
            receiveCompletion: { _ in lateCompletions += 1 },
            receiveValue: { late.append($0) }
        )
        XCTAssertEqual(late, [], "a subscription after disposal emits nothing")
        XCTAssertEqual(lateCompletions, 1, "a subscription after disposal completes at once")
        XCTAssertEqual(cancelled, [0], "a cancelled subscription received nothing more")
        constructedCancel.cancel()
        lateCancel.cancel()
    }

    /// ADR-0091 — after dispose, setting `model` preserves the retained model
    /// and publishes nothing further.
    func testDisposedModelSetIsInert() throws {
        let hub = MessageHub()
        let vm = try ComponentVMOf<Tab>.builder()
            .name("tab")
            .model(Tab(title: "home"))
            .modelEquals(==)
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .build()
        vm.dispose()

        var seen: [String] = []
        let cancel = hub.messages
            .compactMap { ($0 as? PropertyChangedMessage)?.propertyName }
            .sink { seen.append($0) }

        vm.model = Tab(title: "after-dispose")

        XCTAssertEqual(vm.model.title, "home", "disposed model remains terminal")
        XCTAssertFalse(seen.contains("model"), "disposed VM publishes nothing")
        cancel.cancel()
    }
}
