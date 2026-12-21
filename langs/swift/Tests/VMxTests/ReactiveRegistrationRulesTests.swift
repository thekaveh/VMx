//
// Registration rules (phase 2, #2125): `invalidate` and `change` on the
// view-model, several registering classes, registration after the disposal
// started, writes inside a baseline, no baselines in constructors, forwarding
// decorators, and the development switch that follows the hub. Ports the
// cases of the prototype's `rules.test.ts` that phase 2 covers; each test
// names the rules it checks. R9.5 is #2130's and R12.8 is #2150's.
//
import Combine
import XCTest

@testable import VMx

/// A base class and a subclass that register their own names (R3.7).
private class Base: ComponentVM {
    @Observed var a = 1
    @Computed(\Base.doubleAValue) var doubleA: Int

    init(_ name: String, hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var doubleAValue: Int { a * 2 }
}

private final class Sub: Base {
    @Observed var b = 1
    @Computed(\Sub.sumValue) var sum: Int

    private var sumValue: Int { doubleA + b }
}

/// A computed that catches the error of a write in its own frame (R4.4,
/// R16.7).
private final class Sneaky: ComponentVM {
    @Observed var n = 0
    @Computed(\Sneaky.sneakyValue) var sneaky: Int
    var caught: [ReactiveError] = []

    private var sneakyValue: Int {
        do {
            try Reactive.set(\Sneaky._n, on: self, to: 1)
        } catch {
            caught.append(error as! ReactiveError)
        }
        return n
    }

    func readSneaky() throws -> Int {
        try Reactive.read(\Sneaky._sneaky, on: self)
    }
}

/// A computed whose getter a subclass overrides with a subclass field (R4.5).
private class Route: ComponentVM {
    @Observed var path = "/docs"
    @Computed(\Route.hrefValue) var href: String
    var evaluations = 0

    init(_ name: String, hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    var hrefValue: String {
        evaluations += 1
        return "?path=\(path)"
    }
}

private final class SearchRoute: Route {
    private let term = "open"

    override var hrefValue: String { super.hrefValue + "&q=\(term)" }
}

/// The wrapped view-model of a decorator, with state in place of a model
/// and its own computed.
private final class Wrapped: ComponentVMOf<Int> {
    let log: ReactiveLog<String>
    @Observed var value = 1
    @Computed(\Wrapped.tripleValue) var triple: Int

    init(_ name: String, log: ReactiveLog<String>, hub: MessageHubProtocol) {
        self.log = log
        super.init(name: name, initialModel: 0, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var tripleValue: Int {
        log.append("triple")
        return value * 3
    }
}

/// A forwarding decorator that registers its own computed (R3.8).
private final class Doubling: ForwardingComponentVM<Int> {
    let source: Wrapped
    @Observed var factor = 2
    @Computed(\Doubling.doubledValue) var doubled: Int

    init(_ source: Wrapped) {
        self.source = source
        super.init(source)
    }

    private var doubledValue: Int {
        source.log.append("doubled")
        return source.value * factor
    }
}

/// A forwarding decorator whose initializer writes its state, then sets a
/// plain field that its computed reads (R4.5): a baseline taken inside the
/// initializer would miss the field.
private final class Scaled: ForwardingComponentVM<Int> {
    let source: Wrapped
    @Observed var factor = 1
    @Computed(\Scaled.scaledValue) var scaled: Int
    var offset = 0

    init(_ source: Wrapped) {
        self.source = source
        super.init(source)
        factor = 2
        offset = 100
    }

    private var scaledValue: Int { source.value * factor + offset }
}

/// A runaway: a local observer that writes `n` again at each announcement.
private final class Runaway: ComponentVM {
    @Observed var n = 0
}

private struct Boom: Error, Equatable {}

final class ReactiveRegistrationRulesTests: ReactiveTestCase {
    private let hub = MessageHub()
    private lazy var names = reactiveHubLog(hub)

    // ── invalidate (R3.3, R3.10, R6.1) ──────────────────────────────────

    func testInvalidateReEvaluatesEveryFrameThatReadTheComputedAlsoBeforeActivation() throws {
        // R3.10, R6.1
        let inner = keep(ReactivePair("inner", hub: hub))
        let outer = keep(ReactiveShouter("outer", hub: hub, inner: inner))
        Reactive.activate(outer)
        _ = names
        inner.suffix = "!"
        try inner.invalidate("label")
        XCTAssertEqual(names.take(), ["outer.shout"], "the frame that read the plain getter ran")
        XCTAssertEqual(outer.shout, "X1!")

        // Activated, the computed is evaluated again and announced first.
        Reactive.activate(inner)
        let calls = inner.labelCalls
        inner.suffix = "?"
        try inner.invalidate("label")
        XCTAssertEqual(inner.labelCalls, calls + 1)
        XCTAssertEqual(names.take(), ["inner.label", "outer.shout"])
        XCTAssertEqual(outer.shout, "X1?")
    }

    func testInvalidateOfANameThatIsNotARegisteredComputedThrowsTheUsageError() {
        // R3.3
        let vm = keep(ReactivePair("pair", hub: hub))
        XCTAssertThrowsError(try vm.invalidate("label", "a")) { error in
            XCTAssertEqual(
                error as? ReactiveError,
                .usage("ReactivePair(pair): 'a' is not a registered computed"))
        }
        XCTAssertEqual(vm.labelCalls, 0, "nothing was invalidated")
    }

    // ── change (R7.1 to R7.3) ───────────────────────────────────────────

    func testAChangeScopeSettlesOnceAtItsExit() throws {
        // R7.1, R7.2
        let vm = keep(ReactivePair("pair", hub: hub))
        Reactive.activate(vm)
        _ = names
        vm.labelCalls = 0
        let result = try vm.change { () -> String in
            vm.a = 2
            vm.b = "y"
            vm.a = 3
            return vm.label
        }
        XCTAssertEqual(result, "y3", "a read inside the scope is fresh")
        XCTAssertEqual(names.take(), ["pair.a", "pair.b", "pair.label"])
        try vm.change {
            vm.a = 9
            vm.a = 3
        }
        XCTAssertEqual(names.take(), [], "a value that changed and changed back is not announced")
    }

    func testAThrowingBodyKeepsItsWritesAndItsErrorIsNotReplacedByAnOverflowReport() {
        // R7.3, R9.6, §4.5: the drain over the bound reports the overflow.
        let vm = keep(
            Runaway(
                name: "runaway", hub: MessageHub(developmentDiagnostics: true),
                dispatcher: ImmediateDispatcher.shared))
        let loop = vm.propertyChanged.sink { name in
            if name == "n" && vm.n > 0 { vm.n += 1 }
        }
        XCTAssertThrowsError(
            try vm.change {
                vm.n = 1
                throw Boom()
            }
        ) { error in
            XCTAssertEqual(error as? Boom, Boom())
        }
        loop.cancel()
        XCTAssertEqual(overflows.all.count, 1)
        XCTAssertEqual(overflows.all.first?.messageTypes.first, "Runaway(runaway).n x10001")
        XCTAssertGreaterThan(vm.n, 1, "the writes of the body and of the drain stay")
    }

    // ── Registration (R3.4, R3.7) ───────────────────────────────────────

    func testABaseClassAndASubclassRegisterTheirOwnNames() {
        // R3.7
        let vm = keep(Sub("sub", hub: hub))
        Reactive.activate(vm)
        _ = names
        vm.a = 2
        vm.b = 3
        XCTAssertEqual(names.take(), ["sub.a", "sub.doubleA", "sub.sum", "sub.b", "sub.sum"])
        XCTAssertEqual(vm.sum, 7)
    }

    func testAfterDisposalSignalsIgnoreWritesAndMemosKeepTheirLastValue() {
        // R3.4, R3.6, R5.6
        let vm = keep(ReactivePair("late", hub: hub))
        let signal = vm.signal(1)
        let twice = vm.memo { (_: Int?) in signal.value * 2 }
        XCTAssertEqual(twice.value, 2)
        vm.dispose()
        signal.value = 5
        XCTAssertEqual(signal.peek(), 1, "a write after disposal is ignored")
        XCTAssertEqual(twice.value, 2, "a memo keeps its last value")
        let late = vm.signal(3)
        late.value = 4
        XCTAssertEqual(late.peek(), 3, "a signal created after the disposal started is released")
    }

    // ── Activation frames (R4.4, R16.3, R16.7, R16.8) ───────────────────

    func testACaughtWriteInsideABaselineLeavesAnErrorNodeAndAppliesNothing() {
        // R4.4, R16.3, R16.7, R16.8
        let vm = keep(Sneaky(name: "sneaky", hub: hub, dispatcher: ImmediateDispatcher.shared))
        _ = names
        Reactive.activate(vm)
        XCTAssertEqual(vm.caught.count, 1)
        guard case .write = vm.caught.first else {
            return XCTFail("the write inside the baseline throws .write")
        }
        XCTAssertEqual(vm.n, 0, "the write applied nothing")
        XCTAssertEqual(names.take(), [], "a failing baseline is not announced")
        XCTAssertThrowsError(try vm.readSneaky()) { error in
            guard case .write = error as? ReactiveError else {
                return XCTFail("the computed is in error state, got \(error)")
            }
        }
        XCTAssertEqual(vm.n, 0)
    }

    func testNoBaselineRunsInAConstructorAndTheBaselineSeesTheSubclassFields() throws {
        // R4.5
        let vm = keep(SearchRoute("search", hub: hub))
        XCTAssertEqual(vm.evaluations, 0)
        try vm.construct()
        XCTAssertEqual(vm.evaluations, 1)
        XCTAssertEqual(vm.href, "?path=/docs&q=open")
        XCTAssertEqual(vm.evaluations, 1, "memoized")
    }

    // ── Forwarding decorators (R3.8) ────────────────────────────────────

    func testADecoratorsComputedFollowsTheWrappedIdentityAndIsAnnouncedThroughIt() throws {
        // R3.8, ADR-0221, ADR-0124
        let log = ReactiveLog<String>()
        let wrapped = keep(Wrapped("wrapped", log: log, hub: hub))
        let decorator = keep(Doubling(wrapped))
        var senders: [String] = []
        let messages = hub.messages.sink { message in
            guard let message = message as? PropertyChangedMessage,
                message.propertyName == "doubled"
            else { return }
            senders.append(message.senderObject === wrapped ? "wrapped" : "other")
        }
        XCTAssertEqual(log.take(), [])

        try decorator.construct()
        XCTAssertTrue(wrapped._reactiveActivated)
        XCTAssertTrue(decorator._reactiveActivated)
        XCTAssertEqual(log.take(), ["doubled", "triple"])
        var local: [String] = []
        let localNames = decorator.propertyChanged.sink { local.append($0) }
        wrapped.value = 5
        XCTAssertEqual(senders, ["wrapped"], "the hub sender is the wrapped view-model")
        XCTAssertEqual(local, ["value", "triple", "doubled"])
        XCTAssertEqual(decorator.doubled, 10)

        decorator.dispose()
        XCTAssertEqual(wrapped.status, .disposed)
        wrapped.value = 6
        decorator.factor = 3
        XCTAssertEqual(decorator.factor, 2, "the decorator follows the identity's disposal")
        XCTAssertEqual(decorator.doubled, 10)
        XCTAssertEqual(senders, ["wrapped"])
        messages.cancel()
        localNames.cancel()
    }

    func testActivatingADecoratorActivatesTheWrappedIdentityFirst() {
        // R3.8, R4.1 step 2: the identity's cascade reaches the decorator,
        // whose baselines come before the identity's own.
        let log = ReactiveLog<String>()
        let wrapped = keep(Wrapped("wrapped", log: log, hub: hub))
        let decorator = keep(Doubling(wrapped))
        Reactive.activate(decorator)
        XCTAssertEqual(log.take(), ["doubled", "triple"])
        XCTAssertTrue(wrapped._reactiveActivated)

        // A decorator made after its identity's activation is activated at
        // the identity's next trigger, not by its first read.
        let late = keep(Doubling(wrapped))
        XCTAssertEqual(late.doubled, 2, "a plain read before its activation")
        XCTAssertFalse(late._reactiveActivated)
        Reactive.activate(wrapped)
        XCTAssertTrue(late._reactiveActivated)
        _ = names
        _ = log.take()
        wrapped.value = 2
        XCTAssertEqual(
            names.take(), ["wrapped.value", "wrapped.triple", "wrapped.doubled", "wrapped.doubled"])
    }

    func testALateDecoratorIsActivatedByASubscriptionOrAConstructThroughIt() throws {
        // R3.8, R4.2 a and b: both triggers reach the activated identity,
        // which activates the decorators that joined it since.
        let log = ReactiveLog<String>()
        let wrapped = keep(Wrapped("wrapped", log: log, hub: hub))
        Reactive.activate(wrapped)
        let late = keep(Doubling(wrapped))
        var local: [String] = []
        let subscription = late.propertyChanged.sink { local.append($0) }
        XCTAssertTrue(late._reactiveActivated)
        wrapped.value = 5
        XCTAssertEqual(local, ["value", "triple", "doubled"])
        subscription.cancel()

        try wrapped.construct()
        let later = keep(Doubling(wrapped))
        try later.construct()
        XCTAssertTrue(later._reactiveActivated, "a construct of the constructed identity")
    }

    func testALateDecoratorTakesNoBaselineInsideItsInitializer() {
        // R4.5, R3.8: the initializer's write binds the decorator, and
        // binding activates nothing.
        let wrapped = keep(Wrapped("wrapped", log: ReactiveLog<String>(), hub: hub))
        Reactive.activate(wrapped)
        let late = keep(Scaled(wrapped))
        XCTAssertFalse(late._reactiveActivated)
        Reactive.activate(wrapped)
        XCTAssertTrue(late._reactiveActivated)
        XCTAssertEqual(late.scaled, 102, "the baseline saw the whole initializer")
    }

    func testTheIdentityHoldsItsDecoratorsWeaklyAndDropsTheReleasedOnes() {
        // R3.8: a new decorator drops the released entries of the list.
        let wrapped = keep(Wrapped("wrapped", log: ReactiveLog<String>(), hub: hub))
        Reactive.activate(wrapped)
        let decorator = keep(Doubling(wrapped))
        for _ in 0..<1_000 { _ = Doubling(wrapped) }
        let entries = wrapped._reactiveLock.withLock {
            wrapped._reactiveStorage?.decorators.count ?? 0
        }
        XCTAssertLessThanOrEqual(entries, 2)
        XCTAssertEqual(
            wrapped._reactiveDecorators().map(ObjectIdentifier.init), [ObjectIdentifier(decorator)])
    }

    func testAContainerChildThatIsADecoratorActivatesItsIdentity() {
        // R3.8, R4.1 step 2, R4.2 d
        let log = ReactiveLog<String>()
        let wrapped = keep(Wrapped("wrapped", log: log, hub: hub))
        let composite = keep(
            CompositeVM<ForwardingComponentVM<Int>>(
                name: "composite", hub: hub, dispatcher: ImmediateDispatcher.shared))
        composite.add(keep(Doubling(wrapped)))
        Reactive.activate(composite)
        XCTAssertTrue(wrapped._reactiveActivated)
        XCTAssertEqual(log.take(), ["doubled", "triple"])
    }

    // ── The development switch (R19.11, R19.13) ─────────────────────────

    func testTheSwitchFollowsTheHubAndTheOverrideWins() {
        // R19.11 (the owner decision: follow the hub), R19.13
        let quiet = keep(
            ComponentVM(
                name: "quiet", hub: MessageHub(developmentDiagnostics: false),
                dispatcher: ImmediateDispatcher.shared))
        let loud = keep(
            ComponentVM(
                name: "loud", hub: MessageHub(developmentDiagnostics: true),
                dispatcher: ImmediateDispatcher.shared))
        let other = keep(
            ComponentVM(
                name: "other", hub: NullMessageHub.shared, dispatcher: ImmediateDispatcher.shared))
        XCTAssertFalse(quiet.developmentDiagnostics)
        XCTAssertTrue(loud.developmentDiagnostics)
        XCTAssertEqual(other.developmentDiagnostics, Reactive.defaultDevelopmentDiagnostics)
        XCTAssertFalse(Reactive.developmentDiagnostics(for: quiet))
        XCTAssertTrue(Reactive.developmentDiagnostics(for: loud))

        Reactive.developmentDiagnostics = true
        XCTAssertTrue(Reactive.developmentDiagnostics(for: quiet))
        Reactive.developmentDiagnostics = false
        XCTAssertFalse(Reactive.developmentDiagnostics(for: loud))
        Reactive.developmentDiagnostics = nil
        XCTAssertFalse(Reactive.developmentDiagnostics(for: quiet))
    }
}
