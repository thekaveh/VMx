import Combine
import Foundation
//
// The edges of `DerivedProperty.values` beside DPROP-018..020
// (spec/15 §4.3, ADR-0450).
//
import XCTest

@testable import VMx

/// Records what `values` delivers to one subscriber, and `done` for the
/// completion. `then` runs before the value is recorded.
final class ValueLog: @unchecked Sendable {
    static let done = -1

    private let lock = NSLock()
    private var recorded: [Int] = []
    private var cancellable: AnyCancellable?

    var seen: [Int] { lock.withLock { recorded } }

    init(_ values: AnyPublisher<Int, Never>, then: @escaping (Int) -> Void = { _ in }) {
        cancellable = values.sink(
            receiveCompletion: { [unowned self] _ in self.record(ValueLog.done) },
            receiveValue: { [unowned self] value in
                then(value)
                self.record(value)
            })
    }

    func leave() { cancellable?.cancel() }

    private func record(_ value: Int) { lock.withLock { recorded.append(value) } }
}

/// Requests one value at the subscription, and more only through `ask(_:)`.
private final class SlowSubscriber: Subscriber {
    var seen: [Int] = []
    private(set) var subscription: (any Subscription)?

    func receive(subscription: any Subscription) {
        self.subscription = subscription
        subscription.request(.max(1))
    }

    func receive(_ input: Int) -> Subscribers.Demand {
        seen.append(input)
        return .none
    }

    func receive(completion: Subscribers.Completion<Never>) { seen.append(ValueLog.done) }

    func ask(_ count: Int) { subscription?.request(.max(count)) }

    func leave() {
        subscription?.cancel()
        subscription = nil
    }
}

final class DerivedPropertyValuesTests: XCTestCase {

    private func property(
        _ source: some Subject<Int, Never>
    ) -> DerivedProperty<Int> {
        .from(source.eraseToAnyPublisher()) { $0 }
    }

    func testEveryValueThatASubscriberStoresDuringItsReplayArrives() {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = property(source)
        let log = ValueLog(dp.values) {
            if $0 == 1 { [2, 3, 4].forEach(source.send) }
        }
        XCTAssertEqual(log.seen, [1, 2, 3, 4])
    }

    func testValuesSeedsADerivedPropertyOverAnotherOne() {
        let source = PassthroughSubject<Int, Never>()
        let first = property(source)
        let early = DerivedProperty<Int>.from(first.values) { $0 + 10 }
        source.send(1)
        let late = DerivedProperty<Int>.from(first.values) { $0 + 20 }

        XCTAssertEqual([try? early.value, try? late.value], [11, 21])
        source.send(2)
        XCTAssertEqual([try? early.value, try? late.value], [12, 22])
    }

    func testValuesReplaysNilAsAValue() {
        let source = PassthroughSubject<Int?, Never>()
        let dp = DerivedProperty<Int?>.from(source.eraseToAnyPublisher()) { $0 }
        var seen: [Int?] = []
        let early = dp.values.sink { seen.append($0) }
        XCTAssertEqual(seen, [])

        source.send(nil)
        let late = dp.values.sink { seen.append($0) }
        XCTAssertEqual(seen, [nil, nil])
        early.cancel()
        late.cancel()
    }

    func testASubscriberThatLeftReceivesNothingMore() {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = property(source)
        let once = ValueLog(dp.values.prefix(1).eraseToAnyPublisher())
        var later: ValueLog?
        let first = ValueLog(dp.values) { if $0 == 2 { later?.leave() } }
        later = ValueLog(dp.values)

        source.send(2)
        source.send(3)
        XCTAssertEqual(once.seen, [1, ValueLog.done])
        XCTAssertEqual(first.seen, [1, 2, 3])
        XCTAssertEqual(later?.seen, [1])
    }

    func testASubscriberThatDisposesThePropertyDuringItsReplayCompletes() {
        let dp = property(CurrentValueSubject<Int, Never>(1))
        let log = ValueLog(dp.values) { _ in dp.dispose() }
        XCTAssertEqual(log.seen, [1, ValueLog.done])
    }

    func testAValueChangedSubscriberThatDisposesLeavesTheStoredValueToValues() {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = property(source)
        let changes = dp.valueChanged.sink { _ in dp.dispose() }
        let log = ValueLog(dp.values)

        source.send(2)
        XCTAssertEqual(log.seen, [1, 2, ValueLog.done])
        changes.cancel()
    }

    func testDisposalBeforeTheFirstValueCompletesAndValueThrows() {
        let dp = property(PassthroughSubject<Int, Never>())
        let log = ValueLog(dp.values)

        dp.dispose()
        XCTAssertEqual(log.seen, [ValueLog.done])
        XCTAssertThrowsError(try dp.value)
    }

    func testASubscriberWithoutDemandKeepsOnlyTheNewestValue() {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = property(source)
        let slow = SlowSubscriber()
        dp.values.subscribe(slow)

        for value in 2...5 { source.send(value) }
        XCTAssertEqual(slow.seen, [1], "it asked for one value")
        slow.ask(2)
        XCTAssertEqual(slow.seen, [1, 5])
        source.send(6)
        source.send(7)
        XCTAssertEqual(slow.seen, [1, 5, 6])
        dp.dispose()
        XCTAssertEqual(slow.seen, [1, 5, 6, ValueLog.done])
    }

    func testAKeptStreamHoldsNoValueOfADisposedProperty() {
        final class Payload: Equatable {
            static func == (left: Payload, right: Payload) -> Bool { left === right }
        }
        weak var live: Payload?
        weak var released: Payload?
        func open(dispose: Bool) -> AnyPublisher<Payload, Never> {
            let source = PassthroughSubject<Payload, Never>()
            let dp = DerivedProperty<Payload>.from(source.eraseToAnyPublisher()) { $0 }
            let payload = Payload()
            source.send(payload)
            if dispose {
                dp.dispose()
                released = payload
            } else {
                live = payload
            }
            return dp.values
        }

        let kept = [open(dispose: false), open(dispose: true)]
        withExtendedLifetime(kept) {
            XCTAssertNotNil(live)
            XCTAssertNil(released)
        }
    }

    func testASubscriptionThatLeftIsNotKept() {
        let dp = property(CurrentValueSubject<Int, Never>(1))
        let subscriber = SlowSubscriber()
        dp.values.subscribe(subscriber)
        weak var left = subscriber.subscription.map { $0 as AnyObject }
        XCTAssertNotNil(left)

        subscriber.leave()
        XCTAssertNil(left)
        dp.dispose()
    }

    func testASubscriptionThatRacesASourceOnAnotherThreadMissesNothing() {
        let last = 5000
        let source = CurrentValueSubject<Int, Never>(0)
        let dp = property(source)
        let finished = expectation(description: "the source has emitted every value")
        nonisolated(unsafe) let emitter = source
        DispatchQueue.global().async {
            for value in 1...last { emitter.send(value) }
            finished.fulfill()
        }
        let logs = (0..<200).map { _ in ValueLog(dp.values) }
        wait(for: [finished], timeout: 60)

        for log in logs {
            let seen = log.seen
            XCTAssertEqual(seen, Array(seen[0]...last))
        }
        dp.dispose()
    }
}
