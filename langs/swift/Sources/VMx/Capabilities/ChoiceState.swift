//
// ChoiceState<T> — one value among N, with a select command and option rows.
//
// See spec/14-capabilities.md §5 and ADR-0449. `ChoiceState` is a standalone
// helper: it implements no capability protocol, owns no view-model and
// publishes nothing on a message hub. Its owner forwards `currentChanged` to
// its own property notification.
//
// Delivery follows `SelectionSet`: a value selected while another one is being
// delivered waits in a queue, so every subscriber sees the changes in order.
// The helper takes no lock, because spec/14 §5.5 uses it from one thread.
//
// Registered reactive state (behind the internal switch): `current` and
// `options` are native nodes (R15.1), outside the R15.1 table (#2168 adds the
// rows). A selection is one library mutation that commits both before
// `currentChanged` delivers (R15.2); inside an evaluation frame it traps
// (R5.7).
//
import Combine
import Foundation

/// The reasons why a `ChoiceState` cannot be created (spec/14 §5.1).
public enum ChoiceStateError: Error, Equatable {
    /// The list of values is empty.
    case noValues
    /// The list holds a value twice.
    case duplicateValue
    /// The initial value is not one of the values.
    case unknownInitialValue
}

extension ChoiceStateError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .noValues: return "A ChoiceState needs at least one value."
        case .duplicateValue: return "The values of a ChoiceState must be distinct."
        case .unknownInitialValue:
            return "The initial value of a ChoiceState must be one of its values."
        }
    }
}

/// One option of a `ChoiceState`: a value and how to show it (spec/14 §5.3).
public struct ChoiceOption<T: Equatable>: Equatable {
    /// The value, as it stands in `ChoiceState.values`.
    public let value: T
    /// The text of the option.
    public let label: String
    /// `true` for the row of `ChoiceState.current`.
    public let isCurrent: Bool
    /// `ChoiceState.canSelect(_:)` of the value.
    public let isEnabled: Bool
    /// `true` for the row directly before the current one.
    public let isBeforeCurrent: Bool
    /// `true` for the row directly after the current one.
    public let isAfterCurrent: Bool
}

/// Holds one current value among a fixed list of values, as a segmented control
/// or a group of option cards shows it (spec/14 §5, ADR-0449).
///
/// - `values` never changes. `current` is always one of them.
/// - `select(_:)` changes `current` and emits it on `currentChanged`. It does
///   nothing for the current value, for a value that is not in `values`, and
///   for a value that `enabled` rejects.
/// - `options` gives one row for each value, computed on each read.
/// - `selectCommand` runs `select(_:)`.
/// - `dispose()` completes `currentChanged` and makes the helper inert.
///
/// The helper does not observe what `enabled` reads. When that changes, the
/// owner calls `selectCommand.raiseCanExecuteChanged()` and republishes its
/// options property.
public final class ChoiceState<T: Equatable> {
    /// The values, in the order given to the initializer.
    public let values: [T]
    private let label: (T) -> String
    private let enabled: ((T) -> Bool)?
    /// The position of the current value in `values`.
    private var currentIndex: Int
    private let changedSubject = PassthroughSubject<T, Never>()
    /// Values selected during a delivery wait here, so every subscriber sees
    /// the changes in order.
    private var pendingValues: [T] = []
    private var emitting = false
    private var disposed = false
    /// Built on its first read, so a helper whose command is never read holds
    /// no trigger subscription and disposal creates none.
    private var builtSelectCommand: RelayCommandOf<T>?
    /// The native nodes (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    /// Creates a helper whose current value is the first of `values`.
    ///
    /// - Parameters:
    ///   - values: the values, in order.
    ///   - label: the label of a value. The default is `String(describing:)`.
    ///   - enabled: whether a value can be selected. By default every value can.
    /// - Throws: `ChoiceStateError` when `values` is empty or holds a value
    ///   twice.
    public convenience init(
        _ values: [T], label: ((T) -> String)? = nil, enabled: ((T) -> Bool)? = nil
    ) throws {
        try self.init(values, at: 0, label: label, enabled: enabled)
    }

    /// Creates a helper whose current value is `initial`, which can be a
    /// disabled value.
    ///
    /// - Parameters:
    ///   - values: the values, in order.
    ///   - initial: the value that is current at first.
    ///   - label: the label of a value. The default is `String(describing:)`.
    ///   - enabled: whether a value can be selected. By default every value can.
    /// - Throws: `ChoiceStateError` when `values` is empty or holds a value
    ///   twice, or when `initial` is not one of the values.
    public convenience init(
        _ values: [T], initial: T, label: ((T) -> String)? = nil, enabled: ((T) -> Bool)? = nil
    ) throws {
        try self.init(values, at: values.firstIndex(of: initial), label: label, enabled: enabled)
    }

    private init(
        _ values: [T], at index: Int?, label: ((T) -> String)?, enabled: ((T) -> Bool)?
    ) throws {
        guard !values.isEmpty else { throw ChoiceStateError.noValues }
        for (position, value) in values.enumerated() where values[..<position].contains(value) {
            throw ChoiceStateError.duplicateValue
        }
        guard let index else { throw ChoiceStateError.unknownInitialValue }
        self.values = values
        self.currentIndex = index
        self.label = label ?? { String(describing: $0) }
        self.enabled = enabled
    }

    /// The selected value: always one of `values`. It stays readable after
    /// `dispose()`.
    public var current: T { _tracked("current", values[currentIndex]) }

    /// Emits the new `current` once for every effective change. Hot: it never
    /// replays a value to a new subscriber. Completes on `dispose()`.
    public var currentChanged: AnyPublisher<T, Never> {
        changedSubject.eraseToAnyPublisher()
    }

    /// One row for each value, in order, computed on each read. The rows of one
    /// read describe one current value.
    public var options: [ChoiceOption<T>] {
        _trackNative("options")
        let current = currentIndex
        return values.enumerated().map { index, value in
            ChoiceOption(
                value: value,
                label: label(value),
                isCurrent: index == current,
                isEnabled: canSelect(value),
                isBeforeCurrent: index == current - 1,
                isAfterCurrent: index == current + 1
            )
        }
    }

    /// Runs `select(_:)` when `canSelect(_:)` is true for its parameter. This
    /// helper owns the command: `dispose()` disposes it, and callers must not.
    public var selectCommand: RelayCommandOf<T> {
        if let command = builtSelectCommand { return command }
        // The closures hold the helper weakly, so the cached command does not
        // keep it alive. A command read after disposal is built without the
        // completed trigger and disposed at once, so it is inert like the
        // others (ADR-0068).
        var builder = RelayCommandOf<T>.builder()
            .predicate { [weak self] value in self?.canSelect(value) ?? false }
            .task { [weak self] value in self?.select(value) }
            .untrackedPredicate()
        if !disposed {
            builder = builder.triggers(currentChanged.map { _ in () }.eraseToAnyPublisher())
        }
        let command = builder.build()
        // The getter may run inside a computed, where `dispose()` traps (R5.7).
        if disposed { command.disposeNow() }
        builtSelectCommand = command
        return command
    }

    /// `true` when `value` is one of `values` and is enabled. `false` after
    /// `dispose()`. The current value can be selected too: `select(_:)` then
    /// does nothing.
    public func canSelect(_ value: T) -> Bool { selectableIndex(of: value) != nil }

    /// Makes `value` the current value and emits it. Does nothing when `value`
    /// is current already, when `canSelect(_:)` is `false` for it, or after
    /// `dispose()`.
    public func select(_ value: T) {
        ReactiveLibrary.trapping("select(_:)", .publication) {
            // `enabled` is user code: it may have selected this value or
            // disposed the helper.
            guard let index = selectableIndex(of: value), !disposed, index != currentIndex
            else { return }
            currentIndex = index
            _commitNative(["current", "options"])
            pendingValues.append(values[index])
            guard !emitting else { return }
            emitting = true
            while !pendingValues.isEmpty {
                changedSubject.send(pendingValues.removeFirst())
            }
            emitting = false
        }
    }

    /// Disposes the select command if it was read, then completes
    /// `currentChanged`. `current` keeps its value, and `select(_:)` does
    /// nothing from then on. A second call does nothing. No option is enabled
    /// any more, so it commits `options`; the native nodes are then dropped
    /// (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .mutation) {
            guard !disposed else { return }
            disposed = true
            _commitNative(["options"])
            pendingValues.removeAll()
            builtSelectCommand?.dispose()
            changedSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }

    /// The position of `value` when it can be selected.
    private func selectableIndex(of value: T) -> Int? {
        guard !disposed, let index = values.firstIndex(of: value) else { return nil }
        guard let enabled else { return index }
        return enabled(values[index]) ? index : nil
    }
}

extension ChoiceState: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.choice }
}
