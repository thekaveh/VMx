//
// Registered state on the view-model (phase 2, #2125): binding of the
// `Observed` and `Computed` wrappers, writes through the wrappers, signals
// and memos, computeds read as plain getters before activation, and use after
// disposal. Ports the state cases of the prototype (`state.test.ts`) that
// have a Swift case; each test names the rules it checks.
//
// No Swift case: the writer and the accessor descriptors (R3.1), library and
// shadowing names (R3.3, R3.12; the compiler rejects them). A registration
// inside an evaluation frame and a plain getter that reads itself trap (§4.5,
// R16.8), so they have no test.
//
import Combine
import Foundation
import XCTest

@testable import VMx

/// A base class and a subclass that each declare wrappers (R3.5, R3.7).
private class Base: ComponentVM {
    @Observed var a = 1
    @Observed var b = 2
    @Computed(\Base.doubleAValue) var doubleA: Int

    init(_ name: String, hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
    }

    private var doubleAValue: Int { a * 2 }
}

private final class Sub: Base {
    @Observed var c = 3
    @Computed(\Sub.tripleCValue) var tripleC: Int

    private var tripleCValue: Int { c * 3 }
}

private struct Item {
    let id: Int
    let text: String
}

/// State with a custom equality: items with the same id are equal (R6.10).
private final class Holder: ComponentVM {
    @Observed(equals: { $0.id == $1.id }) var item = Item(id: 1, text: "a")
}

/// A computed with a custom equality: words of one length are equal (R6.10).
private final class Worded: ComponentVM {
    @Observed var text = "ab"
    @Computed(\Worded.wordValue, equals: { $0.count == $1.count }) var word: String

    private var wordValue: String { text }
}

/// A signal read by a computed, and one read through `peek()`.
private final class Counter: ComponentVM {
    lazy var count = signal(0)
    @Computed(\Counter.doubledValue) var doubled: Int
    @Computed(\Counter.peekedValue) var peeked: Int

    init(_ name: String, hub: MessageHubProtocol) {
        super.init(name: name, hub: hub, dispatcher: ImmediateDispatcher.shared)
        _ = count
    }

    private var doubledValue: Int { count.value * 2 }
    private var peekedValue: Int { count.peek() * 10 }
}

/// A composite with state, whose disposal a test observes (R3.4, R13.3).
private final class Box: CompositeVM<ComponentVM> {
    @Observed var z = 0
}

/// A group with state, whose disposal a test observes (R3.4, R13.3).
private final class GroupBox: GroupVM<ComponentVM> {
    @Observed var z = 0
}

/// State read from several threads at its first access (§4.5). Its
/// computed is only bound: concurrent reads of one computed belong to the
/// threading rules of #2164.
private final class Shared: ComponentVM {
    @Observed var left = 1
    @Observed var right = 2
    @Computed(\Shared.sumValue) var sum: Int

    private var sumValue: Int { left + right }
}

/// Counts the reads that saw an unexpected value, from several threads.
private final class Mismatches: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    func record(_ isMismatch: Bool) {
        if isMismatch { lock.withLock { count += 1 } }
    }

    var total: Int { lock.withLock { count } }
}

/// A child that runs `onDispose` in `_onDispose()`.
private final class Probe: ComponentVM {
    var onDispose: () -> Void = {}

    override func _onDispose() {
        onDispose()
        super._onDispose()
    }
}

final class ReactiveStateTests: ReactiveTestCase {
    private let hub = MessageHub()
    private lazy var log = reactiveHubLog(hub)

    // ── Binding (R3.1, R3.2, R3.5) ──────────────────────────────────────

    func testWrappersBindSuperclassFirstInDeclarationOrderAndAnnounceNothing() throws {
        // R3.1, R3.2, R3.5, R3.7
        let vm = keep(Sub("sub", hub: hub))
        _ = log
        // The first access binds every wrapper; a computed is a plain read.
        XCTAssertEqual(vm.c, 3)
        XCTAssertEqual(vm.tripleC, 9)
        XCTAssertEqual(vm.doubleA, 2)
        XCTAssertEqual(log.take(), [])
        Reactive.activate(vm)
        XCTAssertEqual(log.take(), [])

        // One settle announces by height, then index: the order in which the
        // wrappers were bound, superclass first and in declaration order.
        try vm.change {
            vm.c = 30
            vm.b = 20
            vm.a = 10
        }
        XCTAssertEqual(log.take(), ["sub.a", "sub.b", "sub.c", "sub.doubleA", "sub.tripleC"])

        // A second view-model of the class reads only its wrappers, at the
        // slots that the first one's walk found.
        let second = keep(Sub("second", hub: hub))
        Reactive.activate(second)
        try second.change {
            second.c = 30
            second.b = 20
            second.a = 10
        }
        XCTAssertEqual(
            log.take(), ["second.a", "second.b", "second.c", "second.doubleA", "second.tripleC"])
    }

    func testConcurrentFirstAccessesBindTheViewModelOnce() {
        // §4.5: the first access on any thread binds the wrappers once; later
        // accesses take only the view-model's own lock.
        let vm = keep(Shared(name: "shared", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let mismatches = Mismatches()
        DispatchQueue.concurrentPerform(iterations: 8) { _ in
            for _ in 0..<500 {
                mismatches.record(vm.left != 1 || vm.right != 2)
            }
        }
        XCTAssertEqual(mismatches.total, 0)
        XCTAssertEqual(vm._reactiveComputeds.map(\.name), ["sum"])
    }

    // ── Writes (R6.1, R6.2, R6.10) ──────────────────────────────────────

    func testAnAssignmentIsOneWriteAndAnEqualAssignmentIsSilent() {
        // R6.1, R6.2
        let vm = keep(ReactivePair("pair", hub: hub))
        _ = log
        vm.a = 2
        XCTAssertEqual(log.take(), ["pair.a"], "a state write is announced before activation")
        Reactive.activate(vm)
        vm.a = 3
        XCTAssertEqual(log.take(), ["pair.a", "pair.label"])
        vm.a = 3
        vm.b = "x"
        XCTAssertEqual(log.take(), [], "an equal value is no write")
        XCTAssertEqual(vm.label, "x3")
    }

    func testACustomEqualityDecidesWhetherAnAssignmentIsAWrite() {
        // R6.2, R6.10
        let vm = keep(Holder(name: "holder", hub: hub, dispatcher: ImmediateDispatcher.shared))
        _ = log
        vm.item = Item(id: 1, text: "changed")
        XCTAssertEqual(log.take(), [])
        XCTAssertEqual(vm.item.text, "a", "an equal value is not stored")
        vm.item = Item(id: 2, text: "b")
        XCTAssertEqual(log.take(), ["holder.item"])
        XCTAssertEqual(vm.item.text, "b")
    }

    // ── Signals and memos (R3.11) ───────────────────────────────────────

    func testACustomEqualityDecidesForASignalAMemoAndAComputed() throws {
        // R3.2, R3.11, R6.2, R6.10
        let vm = keep(Worded(name: "worded", hub: hub, dispatcher: ImmediateDispatcher.shared))
        Reactive.activate(vm)
        _ = log
        vm.text = "cd"
        XCTAssertEqual(log.take(), ["worded.text"], "an equal computed value is not announced")
        vm.text = "efg"
        XCTAssertEqual(log.take(), ["worded.text", "worded.word"])

        let signal = vm.signal(Item(id: 1, text: "a"), equals: { $0.id == $1.id })
        signal.value = Item(id: 1, text: "b")
        XCTAssertEqual(signal.peek().text, "a", "an equal value is no write")

        var calls = 0
        let memo = vm.memo(
            { (_: Item?) -> Item in
                calls += 1
                return Item(id: 7, text: "call \(calls)")
            }, equals: { $0.id == $1.id })
        XCTAssertEqual(memo.value.text, "call 1")
        try memo.invalidate()
        XCTAssertEqual(memo.value.text, "call 1", "an equal value keeps the memoized one")
        XCTAssertEqual(calls, 2)
    }

    func testASignalReadIsTrackedPeekIsNotAndASignalIsNeverAnnounced() {
        // R3.11, R5.1, R5.5, R6.1
        let vm = keep(Counter("counter", hub: hub))
        Reactive.activate(vm)
        _ = log
        vm.count.value = 3
        XCTAssertEqual(log.take(), ["counter.doubled"])
        XCTAssertEqual(vm.count.peek(), 3)
        XCTAssertEqual(vm.doubled, 6)
        XCTAssertEqual(vm.peeked, 0, "a peek is no dependency, so the memoized value stays")
    }

    func testAMemoIsLazyMemoizedGetsNilFirstAndItsPreviousValueAfter() throws {
        // R3.11, R6.1
        let vm = keep(ReactivePair("pair", hub: hub))
        var calls = 0
        var firstPrevious: [Int]?? = .none
        let history = vm.memo { (previous: [Int]?) -> [Int] in
            calls += 1
            if firstPrevious == nil { firstPrevious = .some(previous) }
            return (previous ?? []) + [vm.a]
        }
        XCTAssertEqual(calls, 0, "a memo is evaluated only when it is read")
        XCTAssertEqual(history.value, [1])
        XCTAssertEqual(history.value, [1])
        XCTAssertEqual(calls, 1, "a clean memo is not evaluated again")
        XCTAssertEqual(firstPrevious, .some(nil), "the first evaluation receives nil")

        vm.a = 2
        XCTAssertEqual(calls, 1, "no eager reader, so the memo stays dirty")
        XCTAssertEqual(history.peek(), [1, 2])
        XCTAssertEqual(calls, 2)

        try history.invalidate()
        XCTAssertEqual(history.value, [1, 2, 2])
        XCTAssertEqual(calls, 3)
    }

    // ── Plain getters before activation (R3.10) ─────────────────────────

    func testBeforeActivationAComputedIsAPlainGetterThatMemoizesNothing() {
        // R3.10, R4.5
        let vm = keep(ReactivePair("pair", hub: hub))
        _ = log
        XCTAssertEqual(vm.label, "x1")
        XCTAssertEqual(vm.label, "x1")
        XCTAssertEqual(vm.labelCalls, 2, "each read calls the getter")
        vm.a = 3
        XCTAssertEqual(log.take(), ["pair.a"], "the computed is not announced before activation")
        XCTAssertEqual(vm.labelCalls, 2, "and not evaluated")
    }

    func testThePlainGetterReadsBelongToTheCallersFrame() {
        // R3.10, R5.3
        let inner = keep(ReactivePair("inner", hub: hub))
        let outer = keep(ReactiveShouter("outer", hub: hub, inner: inner))
        _ = log
        Reactive.activate(outer)
        XCTAssertEqual(inner.labelCalls, 1, "the baseline read the getter once")
        inner.a = 4
        XCTAssertEqual(log.take(), ["inner.a", "outer.shout"])
        XCTAssertEqual(outer.shout, "X4")
        XCTAssertEqual(outer.shoutCalls, 2)
    }

    // ── Use after disposal (R3.4, R5.6, R6.2) ───────────────────────────

    func testAfterDisposedAReadReturnsTheLastValueAndAWriteIsIgnored() {
        // R5.6, R6.2
        let vm = keep(ReactivePair("pair", hub: hub))
        Reactive.activate(vm)
        vm.a = 2
        XCTAssertEqual(vm.label, "x2")
        let calls = vm.labelCalls
        vm.dispose()
        _ = log
        vm.a = 5
        XCTAssertEqual(vm.a, 2, "the write is ignored, with no error")
        XCTAssertEqual(vm.label, "x2", "the last value")
        XCTAssertEqual(vm.labelCalls, calls, "a disposed computed evaluates nothing")
        XCTAssertEqual(log.take(), [])
    }

    func testAfterDisposedANeverEvaluatedComputedCallsItsFunctionEachTime() {
        // R5.6, R3.10
        let vm = keep(ReactivePair("pair", hub: hub))
        vm.dispose()
        XCTAssertEqual(vm.label, "x1")
        XCTAssertEqual(vm.label, "x1")
        XCTAssertEqual(vm.labelCalls, 2, "no last value: the function is called, not memoized")
    }

    func testSignalsMemosAndWrappersFirstMadeAfterTheDisposalStartedAreReleased() {
        // R3.4, R13.3 steps 1 and 3
        let bound = keep(Box(name: "bound", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let unbound = keep(Box(name: "unbound", hub: hub, dispatcher: ImmediateDispatcher.shared))
        XCTAssertEqual(bound.z, 0)
        let probe = keep(Probe(name: "probe", hub: hub, dispatcher: ImmediateDispatcher.shared))
        bound.add(probe)
        var memoCalls = 0
        var observed: [String: Int] = [:]
        // The child is disposed in the cascade: the disposal of `bound`
        // started, and `bound` has not published Disposed.
        probe.onDispose = { [unowned bound] in
            let signal = bound.signal(1)
            signal.value = 2
            observed["signal"] = signal.peek()
            let memo = bound.memo { (_: Int?) -> Int in
                memoCalls += 1
                return 7
            }
            observed["memo"] = memo.value + memo.value
            bound.z = 5
            observed["bound.z"] = bound.z
        }
        bound.dispose()
        XCTAssertEqual(observed["signal"], 1, "a released signal ignores writes")
        XCTAssertEqual(observed["memo"], 14)
        XCTAssertEqual(memoCalls, 2, "a released memo memoizes nothing")
        XCTAssertEqual(observed["bound.z"], 5, "a wrapper bound before still accepts writes")

        let child = keep(Probe(name: "child", hub: hub, dispatcher: ImmediateDispatcher.shared))
        unbound.add(child)
        child.onDispose = { [unowned unbound] in
            unbound.z = 9
            observed["unbound.z"] = unbound.z
            Reactive.activate(unbound)
            observed["activated"] = unbound._reactiveActivated ? 1 : 0
        }
        unbound.dispose()
        XCTAssertEqual(observed["unbound.z"], 0, "a wrapper first bound now is released")
        XCTAssertEqual(observed["activated"], 0, "activation is refused")
    }

    func testTheDisposalStartsAtTheCallWhenAMembershipTransactionDefersTheRest() {
        // R3.4, R4.3, R13.3 step 1
        let box = keep(Box(name: "box", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let observed = disposeInsideAnAdd(
            box, changes: box.collectionChanged, add: { box.add($0) },
            write: { box.z = $0 }, read: { box.z })
        XCTAssertEqual(observed, ["status:destructed", "signal:1", "z:0", "activated:false"])
        XCTAssertEqual(box.status, .disposed, "the deferred disposal ran at the transaction's end")

        let group = keep(GroupBox(name: "group", hub: hub, dispatcher: ImmediateDispatcher.shared))
        let groupObserved = disposeInsideAnAdd(
            group, changes: group.collectionChanged, add: { group.add($0) },
            write: { group.z = $0 }, read: { group.z })
        XCTAssertEqual(groupObserved, ["status:destructed", "signal:1", "z:0", "activated:false"])
        XCTAssertEqual(group.status, .disposed)
    }

    /// Disposes `container` from its own collection event of an add, while
    /// this thread holds the add's membership transaction, so the container
    /// defers the rest of its disposal. Returns what the event handler saw.
    private func disposeInsideAnAdd(
        _ container: ComponentVMBase, changes: AnyPublisher<CollectionChangedEvent, Never>,
        add: (ComponentVM) -> Void, write: @escaping (Int) -> Void, read: @escaping () -> Int
    ) -> [String] {
        var observed: [String] = []
        var done = false
        let subscription = changes.sink { [unowned container] _ in
            guard !done else { return }
            done = true
            container.dispose()
            observed.append("status:\(container.status)")
            let signal = container.signal(1)
            signal.value = 2
            observed.append("signal:\(signal.peek())")
            write(5)
            observed.append("z:\(read())")
            Reactive.activate(container)
            observed.append("activated:\(container._reactiveActivated)")
        }
        add(keep(ComponentVM(name: "child", hub: hub, dispatcher: ImmediateDispatcher.shared)))
        subscription.cancel()
        return observed
    }
}
