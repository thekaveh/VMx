//
// DerivedProperty — a value derived from N source publishers via a pure
// transform, recomputed whenever any source emits.
//
// See spec/15-derived-properties.md and spec/ADRs/0011-derived-properties.md.
// Ports langs/typescript/src/properties/derivedProperty.ts to Combine.
//
// Behavior contract (mirrors the C# / Python / TypeScript flavors):
//   - `value` returns the latest computed value; throws `.noValueYet` until a
//     source has emitted (DPROP-001).
//   - A source emission recomputes `value` (DPROP-002/005).
//   - `valueChanged` emits ONLY post-construction recomputes — never the
//     initial computed value (DPROP-009) — and suppresses consecutive
//     duplicates via distinct-until-changed (DPROP-010, `TValue: Equatable`).
//   - `values` replays the current value to each new subscriber, then emits
//     each later value, the first one included (DPROP-018).
//   - Default-built (no validator) → `canSet` always false / read-only
//     (DPROP-006). With a validator + write-back, `setValue` runs the
//     write-back iff `canSet` is true, else throws `.cannotSet`
//     (DPROP-007/008).
//   - `dispose()` cancels all source subscriptions, completes `valueChanged`
//     and `values`, and halts further recomputes; `value` retains its last reading
//     (DPROP-011). A disposed property rejects writes: `canSet` is false and
//     `setValue` throws `.cannotSet`. Idempotent.
//
// Divergence: Combine offers `CombineLatest`/`CombineLatest3`/`CombineLatest4`
// but no native 5-ary operator. The typed five-source `from` overload nests a
// `CombineLatest4` with a final `combineLatest`; `fromSources` (any N) folds an
// array of erased publishers with a left-associative `combineLatest` so the
// 5-source spec minimum and beyond are supported without per-arity operators.
//
import Combine
import Foundation

/// Errors raised by `DerivedProperty`.
public enum DerivedPropertyError: Error {
    /// `value` was read before any source emitted.
    case noValueYet
    /// `setValue` was called but the validator rejected the value, the
    /// property is read-only / default-built, or the property is disposed.
    case cannotSet
}

extension DerivedPropertyError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .noValueYet:
            return "The derived property has no value yet: no source has emitted."
        case .cannotSet:
            return "The derived property cannot take this value: it is read-only or disposed, "
                + "or its validator rejected the value."
        }
    }
}

/// The failure of `DerivedProperty.fromSourcesResult` (ADR-0217). It is a
/// separate type, so `DerivedPropertyError` gains no case and an exhaustive
/// consumer `switch` over it keeps compiling.
public enum DerivedPropertySourcesError: Error, Equatable {
    /// `fromSourcesResult` received an empty source list.
    case noSources
}

extension DerivedPropertySourcesError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .noSources:
            return "At least one source is required."
        }
    }
}

public final class DerivedProperty<TValue> {
    private var cachedValue: TValue?
    private var hasValue = false
    private let changesSubject = PassthroughSubject<TValue, Never>()
    /// Guards the two fields below. It is never held while a value is delivered.
    private let lock = NSLock()
    /// The changes that wait for delivery, in order (ADR-0474, spec/15 §4.3).
    private var pendingChanges: [TValue] = []
    private var delivering = false
    private let valueStream = CurrentValueStream<TValue>()
    private var cancellables: Set<AnyCancellable> = []
    private var disposed = false
    /// The native node `value` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    private let valueEquals: (TValue, TValue) -> Bool
    private let canSetValidator: ((TValue) -> Bool)?
    private let setAction: ((TValue) -> Void)?

    /// Designated initializer. Consumers build instances via the `from` /
    /// `fromSources` factories (which require `TValue: Equatable` and supply
    /// `==`); the explicit `valueEquals` closure keeps the class itself usable
    /// with any `TValue` while still honoring distinct-until-changed.
    ///
    /// - Parameters:
    ///   - derivedStream: the combined-and-transformed value stream. With
    ///     `CurrentValueSubject`-backed sources this emits its initial value
    ///     synchronously on subscription, so `value` is populated by the time
    ///     this initializer returns (DPROP-001).
    ///   - valueEquals: distinct-until-changed comparator (DPROP-010).
    ///   - canSet: optional validator gating `setValue`; nil ⇒ read-only.
    ///   - setAction: optional write-back invoked by `setValue` once `canSet`
    ///     passes.
    init(
        derivedStream: AnyPublisher<TValue, Never>,
        valueEquals: @escaping (TValue, TValue) -> Bool,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) {
        self.valueEquals = valueEquals
        self.canSetValidator = canSet
        self.setAction = setAction

        derivedStream
            .sink { [weak self] next in self?.receive(next) }
            .store(in: &cancellables)
    }

    /// One recompute: a library publication that commits the native node
    /// `value` before `valueChanged` and then `values` deliver (R15.1, R15.2).
    /// The seed commits it too, so a computed that read `value` before it had
    /// one evaluates again.
    private func receive(_ next: TValue) {
        ReactiveLibrary.run(.publication) {
            let first = !hasValue
            // Distinct-until-changed: an equal recompute is a no-op — the
            // prior instance is kept, nothing is published (DPROP-010,
            // spec/15 §6).
            if !first, let current = cachedValue, valueEquals(next, current) {
                return
            }
            cachedValue = next
            hasValue = true
            valueStream.set(next)
            _commitNative(["value"])
            // The seed is not a `valueChanged` emission (DPROP-009).
            if !first { emitChange(next) }
            valueStream.deliver()
        }
    }

    /// Delivers a change in order: one that a subscriber causes while a value is
    /// delivered waits until that value has reached every subscriber.
    private func emitChange(_ value: TValue) {
        lock.withLock { pendingChanges.append(value) }
        while let next = takePendingChange() {
            changesSubject.send(next)
            lock.withLock { delivering = false }
        }
    }

    /// Takes the next waiting change and claims its delivery. Returns `nil` when none
    /// waits or another call delivers.
    private func takePendingChange() -> TValue? {
        lock.withLock {
            guard !delivering, !pendingChanges.isEmpty else { return nil }
            delivering = true
            return pendingChanges.removeFirst()
        }
    }

    /// Latest computed value. Throws `.noValueYet` until a source has emitted.
    ///
    /// A native node: a read inside a frame is tracked (R15.1), also a read
    /// that throws `.noValueYet`. A computed function cannot throw (§4.5), so
    /// it reads `try? property.value`; the seed then evaluates it again.
    public var value: TValue {
        get throws {
            _trackNative("value")
            guard hasValue else { throw DerivedPropertyError.noValueYet }
            return cachedValue!
        }
    }

    /// Emits each post-construction recompute that differs from its predecessor
    /// (distinct). Never replays the initial value. Completes on `dispose()`.
    public var valueChanged: AnyPublisher<TValue, Never> {
        changesSubject.eraseToAnyPublisher()
    }

    /// Replays the current value to each new subscriber, then emits each later
    /// value, the first one included. Each value arrives after its
    /// `valueChanged` emission. Completes on `dispose()`; a later subscriber
    /// receives completion only (spec/15 §4.3, ADR-0450).
    public var values: AnyPublisher<TValue, Never> {
        valueStream.eraseToAnyPublisher()
    }

    /// Whether `value` may be written. False after disposal and for
    /// default-built (read-only) properties; otherwise delegates to the
    /// configured validator.
    public func canSet(_ value: TValue) -> Bool {
        // A disposed property rejects writes (spec/15 §4).
        guard !disposed else { return false }
        return canSetValidator?(value) ?? false
    }

    /// Write-back entry point. Invokes the configured write-back action iff
    /// `canSet(value)` is true; otherwise throws `.cannotSet`.
    ///
    /// A library mutation (R5.7, R15.2): inside an evaluation frame it throws
    /// `ReactiveError.write` before it calls anything, and otherwise the
    /// recompute that the write-back causes settles when it returns.
    public func setValue(_ value: TValue) throws {
        try ReactiveLibrary.refusing("setValue(_:)", .mutation) {
            guard canSet(value) else { throw DerivedPropertyError.cannotSet }
            setAction?(value)
        }
    }

    /// Cancel all source subscriptions, complete `valueChanged` and `values`,
    /// and halt further recomputes. `value` retains its last reading. A disposed
    /// property rejects writes (`setValue` throws `.cannotSet`). Idempotent.
    /// Inside an evaluation frame it traps (R5.7); the native node is
    /// dropped (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) {
            guard !disposed else { return }
            disposed = true
            // The changes that wait are dropped, so the stream completes once (ADR-0474 §2).
            lock.withLock { pendingChanges.removeAll() }
            cancellables.removeAll()
            changesSubject.send(completion: .finished)
            valueStream.complete()
            _releaseNativeNodes()
        }
    }
}

extension DerivedProperty: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.derived }
}

// ── Factories ──────────────────────────────────────────────────────────────
//
// Distinct-until-changed requires `TValue: Equatable`, so the factories — the
// canonical construction surface — are constrained accordingly and pass `==`
// to the designated initializer.

extension DerivedProperty where TValue: Equatable {

    /// One typed source.
    public static func from<S1>(
        _ s1: AnyPublisher<S1, Never>,
        _ transform: @escaping (S1) -> TValue,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) -> DerivedProperty {
        DerivedProperty(
            derivedStream: s1.map(transform).eraseToAnyPublisher(),
            valueEquals: { $0 == $1 },
            canSet: canSet,
            setAction: setAction
        )
    }

    /// Two typed sources (`Publishers.CombineLatest`).
    public static func from<S1, S2>(
        _ s1: AnyPublisher<S1, Never>,
        _ s2: AnyPublisher<S2, Never>,
        _ transform: @escaping (S1, S2) -> TValue,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) -> DerivedProperty {
        DerivedProperty(
            derivedStream: Publishers.CombineLatest(s1, s2)
                .map { transform($0.0, $0.1) }
                .eraseToAnyPublisher(),
            valueEquals: { $0 == $1 },
            canSet: canSet,
            setAction: setAction
        )
    }

    /// Three typed sources (`Publishers.CombineLatest3`).
    public static func from<S1, S2, S3>(
        _ s1: AnyPublisher<S1, Never>,
        _ s2: AnyPublisher<S2, Never>,
        _ s3: AnyPublisher<S3, Never>,
        _ transform: @escaping (S1, S2, S3) -> TValue,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) -> DerivedProperty {
        DerivedProperty(
            derivedStream: Publishers.CombineLatest3(s1, s2, s3)
                .map { transform($0.0, $0.1, $0.2) }
                .eraseToAnyPublisher(),
            valueEquals: { $0 == $1 },
            canSet: canSet,
            setAction: setAction
        )
    }

    /// Four typed sources (`Publishers.CombineLatest4`).
    public static func from<S1, S2, S3, S4>(
        _ s1: AnyPublisher<S1, Never>,
        _ s2: AnyPublisher<S2, Never>,
        _ s3: AnyPublisher<S3, Never>,
        _ s4: AnyPublisher<S4, Never>,
        _ transform: @escaping (S1, S2, S3, S4) -> TValue,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) -> DerivedProperty {
        DerivedProperty(
            derivedStream: Publishers.CombineLatest4(s1, s2, s3, s4)
                .map { transform($0.0, $0.1, $0.2, $0.3) }
                .eraseToAnyPublisher(),
            valueEquals: { $0 == $1 },
            canSet: canSet,
            setAction: setAction
        )
    }

    /// Five typed sources — the spec minimum upper bound. Combine has no native
    /// 5-ary `CombineLatest`, so this nests a `CombineLatest4` with a trailing
    /// `combineLatest` over the fifth source.
    public static func from<S1, S2, S3, S4, S5>(
        _ s1: AnyPublisher<S1, Never>,
        _ s2: AnyPublisher<S2, Never>,
        _ s3: AnyPublisher<S3, Never>,
        _ s4: AnyPublisher<S4, Never>,
        _ s5: AnyPublisher<S5, Never>,
        _ transform: @escaping (S1, S2, S3, S4, S5) -> TValue,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) -> DerivedProperty {
        let stream = Publishers.CombineLatest4(s1, s2, s3, s4)
            .combineLatest(s5)
            .map { quad, v5 in transform(quad.0, quad.1, quad.2, quad.3, v5) }
            .eraseToAnyPublisher()
        return DerivedProperty(
            derivedStream: stream,
            valueEquals: { $0 == $1 },
            canSet: canSet,
            setAction: setAction
        )
    }

    /// N erased sources (any N ≥ 1). The transform receives the latest value of
    /// each source, in order, whenever any source emits. Sources are erased to
    /// `AnyPublisher<Any, Never>`, so heterogeneously-typed sources combine in
    /// one call (used by the fixture-driven DPROP-012 scenarios).
    ///
    /// An empty source list is a programmer error and traps (ADR-0009).
    /// `fromSourcesResult` is the catchable form (ADR-0217).
    public static func fromSources(
        _ sources: [AnyPublisher<Any, Never>],
        _ transform: @escaping ([Any]) -> TValue,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) -> DerivedProperty {
        precondition(!sources.isEmpty, "DerivedProperty requires at least one source")
        let stream = combineLatestArray(sources)
            .map(transform)
            .eraseToAnyPublisher()
        return DerivedProperty(
            derivedStream: stream,
            valueEquals: { $0 == $1 },
            canSet: canSet,
            setAction: setAction
        )
    }

    /// Catchable form of `fromSources` (ADR-0217). An empty source list
    /// returns `.failure(.noSources)`, where C# throws `ArgumentException`
    /// and Python and TypeScript raise.
    public static func fromSourcesResult(
        _ sources: [AnyPublisher<Any, Never>],
        _ transform: @escaping ([Any]) -> TValue,
        canSet: ((TValue) -> Bool)? = nil,
        setAction: ((TValue) -> Void)? = nil
    ) -> Result<DerivedProperty, DerivedPropertySourcesError> {
        guard !sources.isEmpty else { return .failure(.noSources) }
        return .success(fromSources(sources, transform, canSet: canSet, setAction: setAction))
    }
}

/// N-ary `combineLatest` over an array of erased publishers. Combine caps its
/// native operators at four sources, so this folds the array left-to-right:
/// the seed is the first source mapped to a one-element array, and each
/// remaining source is appended via a binary `combineLatest`. The result emits
/// the full ordered snapshot whenever any source emits, matching native
/// combine-latest semantics for any N ≥ 1.
private func combineLatestArray(
    _ sources: [AnyPublisher<Any, Never>]
) -> AnyPublisher<[Any], Never> {
    guard let first = sources.first else {
        // Unreachable: callers precondition on a non-empty array.
        return Empty(completeImmediately: true).eraseToAnyPublisher()
    }
    var combined: AnyPublisher<[Any], Never> =
        first
        .map { [$0] }
        .eraseToAnyPublisher()
    for source in sources.dropFirst() {
        combined =
            combined
            .combineLatest(source)
            .map { accumulated, next in accumulated + [next] }
            .eraseToAnyPublisher()
    }
    return combined
}
