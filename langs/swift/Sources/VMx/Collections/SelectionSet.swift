//
// SelectionSet<Key> — a keyed multi-selection beside `Current`, with one change per operation.
//
// See spec/21-collections.md §11 and ADR-0324. `SelectionSet` is a standalone
// helper: it has no source, publishes nothing on a message hub, and never
// changes `Current` or `IsCurrent`. It names keys, not view-models, so a
// recycled or disposed view-model carries no stale selection.
//
// Delivery follows `TreeSelection` (ADR-0164): changes made while a value is
// being delivered wait in a queue, so every subscriber sees them in order. The
// helper takes no lock, because spec/21 §11 uses it from one thread.
//
// Registered reactive state (phase 3b, behind the internal switch): `items`,
// `count` and `contains(_:)` read one native node, `items` (R15.1). Each
// operation that changes the keys is one library mutation that commits it
// before `changed` delivers (R15.2); inside an evaluation frame each
// operation traps (R5.7).
//
import Combine

/// A keyed multi-selection that keeps its keys in selection order
/// (spec/21 §11, ADR-0324).
///
/// - `items` lists the selected keys in selection order: a newly selected key
///   goes last. `count` and `contains(_:)` describe the same keys.
/// - `add(_:)` and `remove(_:)` return `true` only when the set changed.
///   `toggle(_:)` returns the key's new state.
/// - `addRange(_:)` selects each key. `replace(_:)` makes the keys the whole
///   selection in their order, a repeated key counting once. `retain(_:)` keeps
///   the keys for which `keep` returns `true`. `clear()` deselects every key.
///   Keys use `Hashable` equality.
/// - `changed` is hot, without replay. Each operation that changes the keys or
///   their order emits the new `items` once; an operation that changes nothing
///   emits nothing.
/// - `dispose()` empties the set without emitting and completes `changed`.
///   Later operations do nothing, `add(_:)`, `remove(_:)` and `toggle(_:)`
///   return `false`, and a second `dispose()` does nothing.
///
/// A subscriber may change the set while it receives a value. The helper
/// finishes delivering that value to every subscriber before it delivers the
/// new one.
public final class SelectionSet<Key: Hashable> {
    /// The selected keys in selection order.
    private var orderedKeys: [Key] = []
    /// The same keys as `orderedKeys`, for constant-time membership tests.
    private var keySet: Set<Key> = []
    private var disposed = false
    private let changedSubject = PassthroughSubject<[Key], Never>()
    /// Values made during a delivery wait here, so every subscriber sees the
    /// changes in order.
    private var pendingValues: [[Key]] = []
    private var emitting = false
    /// The native node `items` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    /// Creates an empty selection.
    public init() {}

    /// The selected keys in selection order. Empty after `dispose()`.
    public var items: [Key] { _tracked("items", orderedKeys) }

    /// The number of selected keys.
    public var count: Int { _tracked("items", orderedKeys.count) }

    /// Emits the new `items` once for every effective change. Hot: it never
    /// replays a value to a new subscriber. Completes on `dispose()`.
    public var changed: AnyPublisher<[Key], Never> {
        changedSubject.eraseToAnyPublisher()
    }

    /// `true` when `key` is selected.
    public func contains(_ key: Key) -> Bool {
        _tracked("items", keySet.contains(key))
    }

    /// Selects `key`. Returns `true` when the set changed, and `false` when
    /// `key` was already selected or the set is disposed.
    @discardableResult
    public func add(_ key: Key) -> Bool {
        ReactiveLibrary.trapping("add(_:)", .publication) { insertKey(key) }
    }

    /// Deselects `key`. Returns `true` when the set changed, and `false` when
    /// `key` was not selected or the set is disposed.
    public func remove(_ key: Key) -> Bool {
        ReactiveLibrary.trapping("remove(_:)", .publication) { removeKey(key) }
    }

    /// Selects `key` when it is not selected, and deselects it when it is.
    /// Returns the key's new state: `true` when it is now selected. Returns
    /// `false` after `dispose()`.
    public func toggle(_ key: Key) -> Bool {
        ReactiveLibrary.trapping("toggle(_:)", .publication) { () -> Bool in
            guard !disposed else { return false }
            if keySet.contains(key) {
                _ = removeKey(key)
                return false
            }
            return insertKey(key)
        }
    }

    /// Selects each key in `keys` that is not yet selected, in the order given.
    /// Emits once when at least one key is added.
    public func addRange(_ keys: some Sequence<Key>) {
        ReactiveLibrary.trapping("addRange(_:)", .publication) {
            let incoming = Array(keys)
            guard !disposed else { return }
            var added = false
            for key in incoming where !keySet.contains(key) {
                keySet.insert(key)
                orderedKeys.append(key)
                added = true
            }
            if added { emit() }
        }
    }

    /// Makes `keys` the whole selection, in their order. A repeated key counts
    /// once. Emits once when the keys or their order change.
    public func replace(_ keys: some Sequence<Key>) {
        ReactiveLibrary.trapping("replace(_:)", .publication) {
            let incoming = Array(keys)
            guard !disposed else { return }
            var next: [Key] = []
            var nextSet: Set<Key> = []
            for key in incoming where !nextSet.contains(key) {
                nextSet.insert(key)
                next.append(key)
            }
            guard next != orderedKeys else { return }
            orderedKeys = next
            keySet = nextSet
            emit()
        }
    }

    /// Deselects every selected key for which `keep` returns `false`. `keep`
    /// runs once per selected key, in selection order. Emits once when a key
    /// is deselected.
    public func retain(_ keep: (Key) -> Bool) {
        ReactiveLibrary.trapping("retain(_:)", .publication) {
            guard !disposed else { return }
            let snapshot = orderedKeys
            let dropped = Set(snapshot.filter { !keep($0) })
            guard !disposed else { return }
            let before = orderedKeys.count
            orderedKeys.removeAll { dropped.contains($0) }
            keySet.subtract(dropped)
            guard orderedKeys.count != before else { return }
            emit()
        }
    }

    /// Deselects every key. Emits once when the set was not empty.
    public func clear() {
        ReactiveLibrary.trapping("clear()", .publication) {
            guard !disposed, !orderedKeys.isEmpty else { return }
            orderedKeys.removeAll()
            keySet.removeAll()
            emit()
        }
    }

    /// Empties the set without emitting, completes `changed`, and makes later
    /// operations do nothing. A second call does nothing. The emptying
    /// commits `items`, and the native node is then dropped (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .mutation) {
            guard !disposed else { return }
            disposed = true
            if !orderedKeys.isEmpty { _commitNative(["items"]) }
            orderedKeys.removeAll()
            keySet.removeAll()
            pendingValues.removeAll()
            changedSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }

    // ── Private ─────────────────────────────────────────────────────────

    /// The selection of `add(_:)` and `toggle(_:)`, inside their library
    /// mutation.
    private func insertKey(_ key: Key) -> Bool {
        guard !disposed, !keySet.contains(key) else { return false }
        orderedKeys.append(key)
        keySet.insert(key)
        emit()
        return true
    }

    /// The deselection of `remove(_:)` and `toggle(_:)`, inside their
    /// library mutation.
    private func removeKey(_ key: Key) -> Bool {
        guard !disposed, keySet.contains(key) else { return false }
        keySet.remove(key)
        if let index = orderedKeys.firstIndex(of: key) {
            orderedKeys.remove(at: index)
        }
        emit()
        return true
    }

    /// Delivers the current `items` after the values already being delivered.
    /// A subscriber that changes the set queues its change behind the value
    /// being delivered. The native node `items` commits first (R15.2).
    private func emit() {
        _commitNative(["items"])
        pendingValues.append(orderedKeys)
        guard !emitting else { return }
        emitting = true
        while !pendingValues.isEmpty, !disposed {
            changedSubject.send(pendingValues.removeFirst())
        }
        emitting = false
    }
}

extension SelectionSet: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.selection }
}
