//
// observeProperty unit tests (spec/05 §2.4, rules 1 to 6 and 8). Rule 7 does not
// apply: a Swift key path cannot fail.
//
import Combine
import XCTest

@testable import VMx

/// A probe whose `count` getter counts its reads, so a test can tell whether a
/// notification read the property.
private final class PropertyProbeVM: ComponentVMBase {
    private var storedCount = 0
    private var storedLabel = "x"
    private(set) var reads = 0

    var count: Int {
        reads += 1
        return storedCount
    }

    var label: String { storedLabel }

    func setCount(_ value: Int) {
        storedCount = value
        _notifyPropertyChanged("count")
    }

    func setLabel(_ value: String) {
        storedLabel = value
        _notifyPropertyChanged("label")
    }

    func notify(_ name: String) {
        _notifyPropertyChanged(name)
    }
}

/// A probe that runs `hook(thread name, before the read)` around each read of
/// `shared`, which a test changes with or without a notification.
private final class ThreadedProbeVM: ComponentVMBase {
    private let lock = NSLock()
    private var stored = 0
    var hook: ((String, Bool) -> Void)?

    var shared: Int {
        let name = Thread.current.name ?? ""
        hook?(name, true)
        let value = lock.withLock { stored }
        hook?(name, false)
        return value
    }

    func setQuietly(_ value: Int) { lock.withLock { stored = value } }

    /// Changes the value on a thread with the given name. The returned semaphore
    /// signals when the notification has returned.
    func change(on name: String, to value: Int) -> DispatchSemaphore {
        let done = DispatchSemaphore(value: 0)
        let thread = Thread { [self] in
            setQuietly(value)
            _notifyPropertyChanged("shared")
            done.signal()
        }
        thread.name = name
        thread.start()
        return done
    }
}

/// Values recorded on more than one thread.
private final class SharedLog: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: [Int] = []
    var values: [Int] { lock.withLock { stored } }
    func append(_ value: Int) { lock.withLock { stored.append(value) } }
}

/// A gate: a thread arrives and waits until the test opens it.
private final class Gate: @unchecked Sendable {
    private let arrival = DispatchSemaphore(value: 0)
    private let opening = DispatchSemaphore(value: 0)

    func wait() {
        arrival.signal()
        _ = opening.wait(timeout: .now() + hangGuard)
        // A second arrival passes.
        opening.signal()
    }

    func awaitArrival() -> DispatchTimeoutResult { arrival.wait(timeout: .now() + hangGuard) }

    func open() { opening.signal() }
}

/// A subscriber that requests no demand at subscription and records the values it receives.
private final class ManualDemandSubscriber: Subscriber {
    typealias Input = Int
    typealias Failure = Never

    private(set) var values: [Int] = []
    private var subscription: Subscription?

    func receive(subscription: Subscription) {
        self.subscription = subscription
    }

    func receive(_ input: Int) -> Subscribers.Demand {
        values.append(input)
        return .none
    }

    func receive(completion: Subscribers.Completion<Never>) {}

    func request(_ demand: Subscribers.Demand) {
        subscription?.request(demand)
    }

    func cancel() {
        subscription?.cancel()
    }
}

final class ObservePropertyTests: XCTestCase {

    private func makeVM() -> PropertyProbeVM {
        PropertyProbeVM(name: "probe", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
    }

    // Rule 1: the current value is emitted before the subscribe call returns.
    func testFirstValueIsEmittedBeforeSubscribeReturns() {
        let vm = makeVM()
        var values: [Int] = []
        let cancel = observeProperty(vm, "count", \.count).sink { values.append($0) }
        XCTAssertEqual(values, [0])
        cancel.cancel()
    }

    // Rule 2: a changed value is emitted.
    func testChangedValueIsEmitted() {
        let vm = makeVM()
        var values: [Int] = []
        let cancel = observeProperty(vm, "count", \.count).sink { values.append($0) }
        vm.setCount(1)
        XCTAssertEqual(values, [0, 1])
        cancel.cancel()
    }

    // Rule 2: an equal value emits nothing, and the property is read again.
    func testUnchangedValueEmitsNothing() {
        let vm = makeVM()
        var values: [Int] = []
        let cancel = observeProperty(vm, "count", \.count).sink { values.append($0) }
        let readsBefore = vm.reads
        vm.notify("count")
        XCTAssertEqual(vm.reads, readsBefore + 1)
        XCTAssertEqual(values, [0])
        cancel.cancel()
    }

    // Rule 3: a notification of another name does not read the property.
    func testOtherNameDoesNotReadTheProperty() {
        let vm = makeVM()
        var values: [Int] = []
        let cancel = observeProperty(vm, "count", \.count).sink { values.append($0) }
        let readsBefore = vm.reads
        vm.setLabel("changed")
        XCTAssertEqual(vm.reads, readsBefore)
        XCTAssertEqual(values, [0])
        cancel.cancel()
    }

    // Rule 2 with a custom equality: the custom-equal value is not emitted and the baseline stays.
    func testCustomEqualityDecidesWhichValuesEmit() {
        let vm = makeVM()
        var values: [String] = []
        let cancel = observeProperty(
            vm, "label", \.label, isEqual: { $0.lowercased() == $1.lowercased() }
        ).sink { values.append($0) }
        vm.setLabel("X")
        vm.setLabel("y")
        XCTAssertEqual(values, ["x", "y"])
        cancel.cancel()
    }

    // Rule 4: each subscription has its own baseline.
    func testEachSubscriptionHasItsOwnBaseline() {
        let vm = makeVM()
        var first: [Int] = []
        var second: [Int] = []
        let firstCancel = observeProperty(vm, "count", \.count).sink { first.append($0) }
        vm.setCount(2)
        let secondCancel = observeProperty(vm, "count", \.count).sink { second.append($0) }
        XCTAssertEqual(second, [2])
        vm.setCount(3)
        XCTAssertEqual(first, [0, 2, 3])
        XCTAssertEqual(second, [2, 3])
        firstCancel.cancel()
        secondCancel.cancel()
    }

    // Rule 5: disposal raises IsConstructed false, then the stream completes.
    func testDisposalEmitsIsConstructedFalseThenCompletes() throws {
        let vm = makeVM()
        try vm.construct()
        var values: [Bool] = []
        var completions = 0
        let cancel = observeProperty(vm, "isConstructed", \.isConstructed).sink(
            receiveCompletion: { _ in completions += 1 },
            receiveValue: { values.append($0) }
        )
        XCTAssertEqual(values, [true])
        vm.dispose()
        XCTAssertEqual(values, [true, false])
        XCTAssertEqual(completions, 1)
        cancel.cancel()
    }

    // Rule 5: a subscription after disposal receives no value and completes at once.
    func testSubscriptionAfterDisposalCompletesWithoutValue() {
        let vm = makeVM()
        vm.dispose()
        var values: [Int] = []
        var completions = 0
        let cancel = observeProperty(vm, "count", \.count).sink(
            receiveCompletion: { _ in completions += 1 },
            receiveValue: { values.append($0) }
        )
        XCTAssertEqual(values, [])
        XCTAssertEqual(completions, 1)
        cancel.cancel()
    }

    // Rule 6: cancelling detaches the subscription and the property is not read again.
    func testCancelDetachesFromTheSource() {
        let vm = makeVM()
        var values: [Int] = []
        let cancel = observeProperty(vm, "count", \.count).sink { values.append($0) }
        cancel.cancel()
        let readsBefore = vm.reads
        vm.setCount(5)
        XCTAssertEqual(values, [0])
        XCTAssertEqual(vm.reads, readsBefore)
    }

    // Demand: a value waits for demand and is not dropped.
    func testValuesWaitForDemandWithoutBeingDropped() {
        let vm = makeVM()
        let subscriber = ManualDemandSubscriber()
        observeProperty(vm, "count", \.count).subscribe(subscriber)
        XCTAssertEqual(subscriber.values, [])
        vm.setCount(1)
        XCTAssertEqual(subscriber.values, [])
        subscriber.request(.max(1))
        XCTAssertEqual(subscriber.values, [0])
        subscriber.request(.max(1))
        XCTAssertEqual(subscriber.values, [0, 1])
        subscriber.cancel()
    }

    // A value set by a subscriber during delivery is delivered after the current value.
    func testValueSetDuringDeliveryIsDeliveredInOrder() {
        let vm = makeVM()
        var values: [Int] = []
        let cancel = observeProperty(vm, "count", \.count).sink { value in
            values.append(value)
            if value == 1 { vm.setCount(2) }
        }
        vm.setCount(1)
        XCTAssertEqual(values, [0, 1, 2])
        cancel.cancel()
    }

    private func makeThreadedVM() -> ThreadedProbeVM {
        ThreadedProbeVM(name: "probe", hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
    }

    private func finished(_ done: DispatchSemaphore) -> Bool {
        done.wait(timeout: .now() + hangGuard) == .success
    }

    // Rule 8: a change on another thread during the first read follows the baseline.
    func testRule8ChangeDuringTheBaselineReadFollowsTheBaseline() {
        let vm = makeThreadedVM()
        var isFirst = true
        var changeReturned = false
        vm.hook = { [unowned vm] _, before in
            guard !before, isFirst else { return }
            isFirst = false
            changeReturned = self.finished(vm.change(on: "other", to: 5))
        }
        let log = SharedLog()

        let cancel = observeProperty(vm, "shared", \.shared).sink { log.append($0) }

        XCTAssertTrue(changeReturned, "the change does not wait for the baseline read")
        XCTAssertEqual(log.values, [0, 5])
        cancel.cancel()
    }

    // Rule 8: a read that a newer change overtook is not delivered.
    func testRule8OvertakenReadIsNotDelivered() {
        let vm = makeThreadedVM()
        let gate = Gate()
        vm.hook = { name, before in if name == "slow", !before { gate.wait() } }
        let log = SharedLog()
        let cancel = observeProperty(vm, "shared", \.shared).sink { log.append($0) }

        let slow = vm.change(on: "slow", to: 1)
        XCTAssertEqual(gate.awaitArrival(), .success)
        // The slow thread read 1 and has not stored it. This change overtakes it.
        XCTAssertTrue(finished(vm.change(on: "fast", to: 2)))
        gate.open()
        XCTAssertTrue(finished(slow))

        XCTAssertEqual(log.values, [0, 2])
        cancel.cancel()
    }

    // Rule 8: of two overlapping reads, the one with the older value does not come last.
    func testRule8OverlappingNotificationsDeliverNoOlderValueLast() {
        let vm = makeThreadedVM()
        let firstGate = Gate()
        let secondGate = Gate()
        vm.hook = { name, before in
            if name == "first", before { firstGate.wait() }
            if name == "second", !before { secondGate.wait() }
        }
        let log = SharedLog()
        let cancel = observeProperty(vm, "shared", \.shared).sink { log.append($0) }

        let first = vm.change(on: "first", to: 1)
        XCTAssertEqual(firstGate.awaitArrival(), .success)
        let second = vm.change(on: "second", to: 1)
        XCTAssertEqual(secondGate.awaitArrival(), .success)
        vm.setQuietly(2)  // changed, and not announced yet
        firstGate.open()
        XCTAssertTrue(finished(first))
        secondGate.open()
        XCTAssertTrue(finished(second))

        XCTAssertEqual(log.values, [0, 2])
        cancel.cancel()
    }
}
