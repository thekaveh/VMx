//
// observeProperty unit tests (spec/05 §2.4, rules 1 to 6). Rule 7 does not apply:
// a Swift key path cannot fail.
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
        get {
            reads += 1
            return storedCount
        }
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
        PropertyProbeVM(name: "probe", hub: MessageHub(), dispatcher: ImmediateDispatcher.INSTANCE)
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
}
