import Combine
import Foundation
//
// DerivedProperty conformance tests — DPROP-001..020.
//
// Ports langs/typescript/tests/conformance/derivedProperties.test.ts. See
// spec/15-derived-properties.md and spec/ADRs/0011-derived-properties.md.
//
// Sources are `CurrentValueSubject`s (Combine's behavior-subject analog): they
// hold a current value, so `combineLatest` emits the initial computed value
// synchronously on subscription and every `.send(...)` recomputes on the same
// call stack — letting these tests read `dp.value` immediately after a mutation.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

final class DerivedPropertyTests: XCTestCase {

    /// DPROP-001 — single-source derived value computes on construction.
    func testDprop001SingleSourceComputesOnConstruction() throws {
        let s1 = CurrentValueSubject<Int, Never>(10)
        let dp = DerivedProperty<Int>.from(s1.eraseToAnyPublisher()) { $0 * 2 }
        XCTAssertEqual(try dp.value, 20)
        dp.dispose()
    }

    /// DPROP-002 — source change triggers recompute.
    func testDprop002SourceChangeRecomputes() throws {
        let s1 = CurrentValueSubject<Int, Never>(10)
        let dp = DerivedProperty<Int>.from(s1.eraseToAnyPublisher()) { $0 * 2 }
        s1.send(5)
        XCTAssertEqual(try dp.value, 10)
        dp.dispose()
    }

    /// DPROP-003 — two-source derived value (`Publishers.CombineLatest`).
    func testDprop003TwoSourceDerivedValue() throws {
        let s1 = CurrentValueSubject<Int, Never>(3)
        let s2 = CurrentValueSubject<Int, Never>(4)
        let dp = DerivedProperty<Int>.from(
            s1.eraseToAnyPublisher(),
            s2.eraseToAnyPublisher()
        ) { $0 + $1 }
        XCTAssertEqual(try dp.value, 7)
        s2.send(6)
        XCTAssertEqual(try dp.value, 9)
        dp.dispose()
    }

    /// DPROP-004 — five-source derived value (spec minimum; nested combine).
    func testDprop004FiveSourceSpecMinimum() throws {
        let s1 = CurrentValueSubject<Int, Never>(1)
        let s2 = CurrentValueSubject<Int, Never>(2)
        let s3 = CurrentValueSubject<Int, Never>(3)
        let s4 = CurrentValueSubject<Int, Never>(4)
        let s5 = CurrentValueSubject<Int, Never>(5)
        let dp = DerivedProperty<Int>.from(
            s1.eraseToAnyPublisher(),
            s2.eraseToAnyPublisher(),
            s3.eraseToAnyPublisher(),
            s4.eraseToAnyPublisher(),
            s5.eraseToAnyPublisher()
        ) { $0 + $1 + $2 + $3 + $4 }
        XCTAssertEqual(try dp.value, 15)
        dp.dispose()
    }

    /// DPROP-005 — mutation of any source recomputes (five sources via the
    /// N-ary `fromSources` array fold).
    func testDprop005MutationOfAnySourceRecomputes() throws {
        let subjects = (1...5).map { CurrentValueSubject<Int, Never>($0) }
        let dp = DerivedProperty<Int>.fromSources(
            subjects.map { subject in subject.map { $0 as Any }.eraseToAnyPublisher() }
        ) { values in values.reduce(0) { $0 + ($1 as! Int) } }
        subjects[2].send(30)
        XCTAssertEqual(try dp.value, 1 + 2 + 30 + 4 + 5)
        dp.dispose()
    }

    /// DPROP-006 — default-built derived property is read-only (`canSet` false).
    func testDprop006DefaultBuiltIsReadOnly() {
        let s1 = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(s1.eraseToAnyPublisher()) { $0 }
        for candidate in [0, 1, 42, -7] {
            XCTAssertFalse(
                dp.canSet(candidate),
                "default-built property must reject all writes")
        }
        dp.dispose()
    }

    /// DPROP-007 — validator + write-back enables `setValue`.
    func testDprop007ValidatorWriteBackEnablesSetValue() throws {
        let s1 = CurrentValueSubject<Int, Never>(0)
        var recorder: [Int] = []
        let dp = DerivedProperty<Int>.from(
            s1.eraseToAnyPublisher(),
            { $0 },
            canSet: { $0 > 0 },
            setAction: { recorder.append($0) }
        )
        try dp.setValue(5)
        XCTAssertEqual(recorder, [5])
        XCTAssertThrowsError(try dp.setValue(-1)) { error in
            guard case DerivedPropertyError.cannotSet = error else {
                XCTFail("expected .cannotSet, got \(error)")
                return
            }
        }
        XCTAssertEqual(recorder, [5], "rejected write must not invoke the write-back")
        dp.dispose()
    }

    /// DPROP-008 — write-back action receives the value.
    func testDprop008WriteBackReceivesValue() throws {
        let s1 = CurrentValueSubject<Int, Never>(0)
        var recorder: [Int] = []
        let dp = DerivedProperty<Int>.from(
            s1.eraseToAnyPublisher(),
            { $0 },
            canSet: { _ in true },
            setAction: { recorder.append($0) }
        )
        try dp.setValue(7)
        XCTAssertEqual(recorder, [7])
        dp.dispose()
    }

    /// DPROP-009 — `valueChanged` emits on recompute (post-construction only).
    func testDprop009ValueChangedEmitsOnRecompute() {
        let s1 = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(s1.eraseToAnyPublisher()) { $0 }
        var observed: [Int] = []
        let cancel = dp.valueChanged.sink { observed.append($0) }
        s1.send(2)
        s1.send(3)
        XCTAssertEqual(observed, [2, 3], "initial value (1) must not be replayed")
        cancel.cancel()
        dp.dispose()
    }

    /// DPROP-014 — `value` throws until every source has emitted; the first value is silent.
    func testDprop014NoValueUntilEverySourceEmits() throws {
        let s1 = PassthroughSubject<Int, Never>()
        let s2 = PassthroughSubject<Int, Never>()
        let dp = DerivedProperty<Int>.from(
            s1.eraseToAnyPublisher(),
            s2.eraseToAnyPublisher()
        ) { $0 + $1 }
        var observed: [Int] = []
        let cancel = dp.valueChanged.sink { observed.append($0) }
        s1.send(1)
        XCTAssertThrowsError(try dp.value) { error in
            guard case .noValueYet? = error as? DerivedPropertyError else {
                return XCTFail("unexpected error: \(error)")
            }
        }
        s2.send(2)
        XCTAssertEqual(try dp.value, 3)
        XCTAssertEqual(observed, [])
        cancel.cancel()
    }

    /// DPROP-015 — a failing transform stops one recompute, and the property recovers.
    /// Swift transforms cannot throw, and sources have failure type `Never` (spec/15 §4.2).
    func testDprop015FailingTransformStopsOneRecompute() throws {
        let source = PassthroughSubject<Int, Never>()
        let dp = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 * 10 }
        var observed: [Int] = []
        let cancel = dp.valueChanged.sink { observed.append($0) }
        source.send(1)
        XCTAssertEqual(try dp.value, 10)
        source.send(2)
        XCTAssertEqual(try dp.value, 20)
        source.send(3)
        XCTAssertEqual(try dp.value, 30)
        XCTAssertEqual(observed, [20, 30])
        cancel.cancel()
        dp.dispose()
    }

    /// DPROP-016 — a completing source keeps the last value; valueChanged completes only at dispose.
    func testDprop016CompletingSourceKeepsTheLastValueUntilDispose() throws {
        let source = PassthroughSubject<Int, Never>()
        let dp = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 * 10 }
        var completed = false
        let cancel = dp.valueChanged.sink(
            receiveCompletion: { _ in completed = true },
            receiveValue: { _ in }
        )
        source.send(1)
        source.send(completion: .finished)
        XCTAssertEqual(try dp.value, 10)
        XCTAssertFalse(completed)
        dp.dispose()
        XCTAssertTrue(completed)
        cancel.cancel()
    }

    /// DPROP-017 — equality follows IEEE: NaN is republished, and -0 equals 0.
    func testDprop017NaNIsRepublishedAndNegativeZeroEqualsZero() throws {
        let source = PassthroughSubject<Double, Never>()
        let dp = DerivedProperty<Double>.from(source.eraseToAnyPublisher()) { $0 }
        var observed: [Double] = []
        let cancel = dp.valueChanged.sink { observed.append($0) }
        for value in [1.0, Double.nan, Double.nan, 0.0, -0.0] {
            source.send(value)
        }
        XCTAssertEqual(observed.count, 3)
        XCTAssertTrue(observed[0].isNaN)
        XCTAssertTrue(observed[1].isNaN)
        XCTAssertEqual(observed[2], 0.0)
        cancel.cancel()
        dp.dispose()
    }

    /// DPROP-017 — a value-equal new instance is not republished.
    func testDprop017ValueEqualInstanceIsNotRepublished() throws {
        struct Point: Equatable { let x: Int }
        let source = PassthroughSubject<Point, Never>()
        let dp = DerivedProperty<Point>.from(source.eraseToAnyPublisher()) { $0 }
        var observed: [Point] = []
        let cancel = dp.valueChanged.sink { observed.append($0) }
        source.send(Point(x: 1))
        source.send(Point(x: 1))
        XCTAssertEqual(observed, [])
        XCTAssertEqual(try dp.value, Point(x: 1))
        cancel.cancel()
        dp.dispose()
    }

    /// DPROP-018 — `values` replays the current value, then delivers each later
    /// value. Its failure type is `Never`, so subscriber A cannot fail.
    func testDprop018ValuesReplaysThenDeliversEachLaterValue() throws {
        let source = PassthroughSubject<Int, Never>()
        let dp = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 }
        let values: AnyPublisher<Int, Never> = dp.values
        var log: [String] = []
        var cancellables: Set<AnyCancellable> = []
        func note(_ name: String, _ value: Int) {
            log.append("\(name)\(value), value \((try? dp.value) ?? -1)")
        }
        values.sink { note("A", $0) }.store(in: &cancellables)
        dp.valueChanged.sink { note("C", $0) }.store(in: &cancellables)

        source.send(1)
        source.send(1)
        values.sink { note("B", $0) }.store(in: &cancellables)
        XCTAssertEqual(log, ["A1, value 1", "B1, value 1"])
        source.send(2)
        XCTAssertEqual(
            Array(log.dropFirst(2)), ["C2, value 2", "A2, value 2", "B2, value 2"])
        dp.dispose()
    }

    /// DPROP-019 — `values` completes at disposal and adds no source subscription.
    func testDprop019ValuesCompletesAtDisposalAndSharesTheSourceSubscription() throws {
        let source = CurrentValueSubject<Int, Never>(7)
        var subscriptions = 0
        let counted = source.handleEvents(receiveSubscription: { _ in subscriptions += 1 })
        let dp = DerivedProperty<Int>.from(counted.eraseToAnyPublisher()) { $0 }
        let a = ValueLog(dp.values)
        let b = ValueLog(dp.values)

        source.send(completion: .finished)
        XCTAssertEqual(a.seen, [7])
        XCTAssertEqual(b.seen, [7])
        XCTAssertEqual(ValueLog(dp.values).seen, [7])

        dp.dispose()
        dp.dispose()
        XCTAssertEqual(a.seen, [7, ValueLog.done])
        XCTAssertEqual(b.seen, [7, ValueLog.done])
        XCTAssertEqual(ValueLog(dp.values).seen, [ValueLog.done])
        XCTAssertEqual(subscriptions, 1)
    }

    /// DPROP-019 — a `values` subscriber that disposes the property ends every
    /// subscriber after the same value.
    func testDprop019ASubscriberThatDisposesEndsEverySubscriberAfterTheSameValue() {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 }
        let a = ValueLog(dp.values) { if $0 == 2 { dp.dispose() } }
        let b = ValueLog(dp.values)

        source.send(2)
        XCTAssertEqual(a.seen, [1, 2, ValueLog.done])
        XCTAssertEqual(b.seen, [1, 2, ValueLog.done])
    }

    /// DPROP-020 — `values` keeps the stored order when a subscriber changes a source.
    func testDprop020ValuesKeepsTheStoredOrderWhenASubscriberChangesASource() {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 }
        var fromA: ValueLog?
        var fromC: ValueLog?
        // The log records a value at the end of the callback, so a nested
        // delivery would come first.
        let a = ValueLog(dp.values) {
            if $0 == 2 { source.send(3) }
            if $0 == 6 { fromA = ValueLog(dp.values) }
        }
        let b = ValueLog(dp.values)
        var c: [Int] = []
        let changes = dp.valueChanged.sink {
            c.append($0)
            if $0 == 4 { source.send(5) }
            if $0 == 6 { fromC = ValueLog(dp.values) }
        }

        source.send(2)
        XCTAssertEqual(a.seen, [1, 2, 3])
        XCTAssertEqual(b.seen, [1, 2, 3])
        XCTAssertEqual(c, [2, 3])

        source.send(4)
        XCTAssertEqual(a.seen.dropFirst(3), [4, 5])
        XCTAssertEqual(b.seen.dropFirst(3), [4, 5])

        source.send(6)
        XCTAssertEqual(fromA?.seen, [6])
        XCTAssertEqual(fromC?.seen, [6])

        let late = ValueLog(dp.values) { if $0 == 6 { source.send(7) } }
        XCTAssertEqual(late.seen, [6, 7])
        XCTAssertEqual(a.seen.dropFirst(5), [6, 7])
        XCTAssertEqual(b.seen.dropFirst(5), [6, 7])
        changes.cancel()
        dp.dispose()
    }

    /// DPROP-010 — `valueChanged` does not emit when the transform output is
    /// unchanged (distinct-until-changed).
    func testDprop010DistinctUntilChanged() {
        let s1 = CurrentValueSubject<Int, Never>(5)
        let s2 = CurrentValueSubject<Int, Never>(5)
        let dp = DerivedProperty<Int>.from(
            s1.eraseToAnyPublisher(),
            s2.eraseToAnyPublisher()
        ) { $0 + $1 }
        var observed: [Int] = []
        let cancel = dp.valueChanged.sink { observed.append($0) }
        s1.send(3)  // 3 + 5 = 8  → emit
        s2.send(7)  // 3 + 7 = 10 → emit
        XCTAssertEqual(observed, [8, 10])
        s1.send(3)  // 3 + 7 still 10 → suppressed (distinct)
        XCTAssertEqual(observed, [8, 10])
        cancel.cancel()
        dp.dispose()
    }

    /// DPROP-011 — `dispose` ends subscriptions and `valueChanged` completes.
    func testDprop011DisposeEndsSubscriptionsAndCompletes() throws {
        let s1 = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(s1.eraseToAnyPublisher()) { $0 }
        var observed: [Int] = []
        var completed = false
        let cancel = dp.valueChanged.sink(
            receiveCompletion: { _ in completed = true },
            receiveValue: { observed.append($0) }
        )
        s1.send(2)
        XCTAssertEqual(observed, [2])
        dp.dispose()
        XCTAssertTrue(completed, "valueChanged must complete on dispose")
        s1.send(3)  // recompute halted — no further emission, value frozen
        XCTAssertEqual(try dp.value, 2, "value retains its last reading after dispose")
        XCTAssertEqual(observed, [2], "no emission after dispose")
        cancel.cancel()
    }

    // Regression guard (NOT a conformance ID): dispose is idempotent. Mirrors
    // the equivalent guard in the Python / TypeScript suites.
    func testDisposeIsIdempotent() {
        let s1 = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(s1.eraseToAnyPublisher()) { $0 }
        dp.dispose()
        dp.dispose()  // must not trap or re-complete
    }

    /// DPROP-013 — structural: `valueChanged` has the failure type `Never` and
    /// a Combine sink cannot throw, so no subscriber can fail. Two subscribers
    /// each receive every changed value once, for one and two sources.
    func testDprop013ValueChangedSubscribersCannotFailAndAllReceive() throws {
        let single = CurrentValueSubject<Int, Never>(0)
        let dp = DerivedProperty<Int>.from(single.eraseToAnyPublisher()) { $0 * 10 }
        XCTAssertTrue(failureType(of: dp.valueChanged) == Never.self)
        var first: [Int] = []
        var second: [Int] = []
        let a = dp.valueChanged.sink { first.append($0) }
        let b = dp.valueChanged.sink { second.append($0) }
        single.send(1)
        single.send(2)
        XCTAssertEqual(try dp.value, 20)
        XCTAssertEqual(first, [10, 20])
        XCTAssertEqual(second, [10, 20])
        a.cancel()
        b.cancel()
        dp.dispose()

        let s1 = CurrentValueSubject<Int, Never>(0)
        let s2 = CurrentValueSubject<Int, Never>(0)
        let combined = DerivedProperty<Int>.from(
            s1.eraseToAnyPublisher(),
            s2.eraseToAnyPublisher()
        ) { $0 + $1 }
        var combinedFirst: [Int] = []
        var combinedSecond: [Int] = []
        let c = combined.valueChanged.sink { combinedFirst.append($0) }
        let d = combined.valueChanged.sink { combinedSecond.append($0) }
        s1.send(1)
        s2.send(2)
        XCTAssertEqual(try combined.value, 3)
        XCTAssertEqual(combinedFirst, [1, 3])
        XCTAssertEqual(combinedSecond, [1, 3])
        c.cancel()
        d.cancel()
        combined.dispose()
    }

    private func failureType<P: Publisher>(of _: P) -> Any.Type { P.Failure.self }

    /// DPROP-012 — fixture-driven scenarios match `derived-properties.json`.
    func testDprop012FixtureScenariosMatch() throws {
        let fixture = try loadDerivedPropertiesFixture()
        XCTAssertFalse(fixture.scenarios.isEmpty, "fixture declares no scenarios")
        for scenario in fixture.scenarios {
            let subjects = scenario.sourcesInitial.map {
                CurrentValueSubject<Any, Never>($0.anyValue)
            }
            let transformName = scenario.transform
            let dp = DerivedProperty<FixtureValue>.fromSources(
                subjects.map { $0.eraseToAnyPublisher() }
            ) { values in applyFixtureTransform(transformName, values) }

            var emissions: [FixtureValue] = []
            let emissionSink = dp.valueChanged.sink { emissions.append($0) }
            var actuals: [FixtureValue] = [try dp.value]
            for mutation in scenario.mutations {
                subjects[mutation.index].send(mutation.newValue.anyValue)
                actuals.append(try dp.value)
            }
            XCTAssertEqual(
                actuals, scenario.expectedValues,
                "scenario \(scenario.name): value sequence mismatch")
            XCTAssertEqual(
                emissions, scenario.expectedEmissions,
                "scenario \(scenario.name): ValueChanged emission mismatch")
            emissionSink.cancel()
            dp.dispose()
        }
    }

    // MARK: - fixture loading

    private func loadDerivedPropertiesFixture() throws -> DerivedPropertiesFixture {
        let url = try XCTUnwrap(
            Bundle.module.url(forResource: "derived-properties", withExtension: "json"),
            "derived-properties.json missing from the library bundle"
        )
        let data = try Data(contentsOf: url)
        return try JSONDecoder().decode(DerivedPropertiesFixture.self, from: data)
    }

    /// Supplementary disposal check (not DPROP-011, which covers completion):
    /// a disposed property rejects writes.
    func testDisposedPropertyRejectsWrites() {
        var writes: [Int] = []
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(
            source.eraseToAnyPublisher(), { $0 },
            canSet: { _ in true },
            setAction: { writes.append($0) })
        dp.dispose()

        XCTAssertFalse(dp.canSet(7))
        XCTAssertThrowsError(try dp.setValue(7))
        XCTAssertEqual(writes, [])
    }
}

// ── Fixture model (derived-properties.json) ─────────────────────────────────
//
// `sources_initial`, mutation new-values, and `expected_values` are each a
// JSON Int OR String, so they decode into a small heterogeneous union. The
// `transform` field is a symbolic name ("sum" / "concat") resolved by the test.

/// A fixture cell — either an integer (sum scenarios) or a string (concat).
private enum FixtureValue: Decodable, Equatable {
    case int(Int)
    case string(String)

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        // Probe Int before String: a JSON number never decodes as String, and a
        // JSON string never decodes as Int, so the order only matters for clarity.
        if let intValue = try? container.decode(Int.self) {
            self = .int(intValue)
        } else if let stringValue = try? container.decode(String.self) {
            self = .string(stringValue)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "fixture value must be an Int or a String"
            )
        }
    }

    /// The boxed underlying value, ready to feed an `AnyPublisher<Any, Never>`.
    var anyValue: Any {
        switch self {
        case .int(let value): return value
        case .string(let value): return value
        }
    }
}

/// A `[sourceIndex, newValue]` mutation tuple.
private struct FixtureMutation: Decodable {
    let index: Int
    let newValue: FixtureValue

    init(from decoder: Decoder) throws {
        var container = try decoder.unkeyedContainer()
        index = try container.decode(Int.self)  // always an Int
        newValue = try container.decode(FixtureValue.self)  // Int or String
    }
}

private struct FixtureScenario: Decodable {
    let name: String
    let sourcesInitial: [FixtureValue]
    let transform: String
    let mutations: [FixtureMutation]
    let expectedValues: [FixtureValue]
    let expectedEmissions: [FixtureValue]

    enum CodingKeys: String, CodingKey {
        case name
        case sourcesInitial = "sources_initial"
        case transform
        case mutations
        case expectedValues = "expected_values"
        case expectedEmissions = "expected_emissions"
    }
}

private struct DerivedPropertiesFixture: Decodable {
    let scenarios: [FixtureScenario]
}

/// Resolve a symbolic transform name against the latest source values.
private func applyFixtureTransform(_ name: String, _ values: [Any]) -> FixtureValue {
    switch name {
    case "sum":
        let total = values.reduce(0) { partial, value in partial + ((value as? Int) ?? 0) }
        return .int(total)
    case "concat":
        let joined = values.map(stringifyFixtureValue).joined()
        return .string(joined)
    default:
        fatalError("unknown fixture transform: \(name)")
    }
}

private func stringifyFixtureValue(_ value: Any) -> String {
    if let intValue = value as? Int { return String(intValue) }
    if let stringValue = value as? String { return stringValue }
    return "\(value)"
}
