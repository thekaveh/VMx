import Combine
//
// ChangeSet — keyed added, changed and removed marks that coalesce until taken.
//
// See spec/21-collections.md §10 and ADR-0309. `ChangeSet` is a standalone
// helper: it publishes nothing on a message hub, observes no source, and keeps
// no values or history. A host marks keys as they change, then takes the
// pending changes once per flush, so one redraw covers many changes.
//
// Thread safety: every state change happens under `lock`. `pending` is sent
// after the lock is released, so a subscriber may call `take()` or a mark
// without deadlocking.
//
// Registered reactive state (phase 3b, behind the internal switch): `count`
// and `isEmpty` read one native node, `count` (R15.1). A mark or a take that
// changes the number of pending keys is one library mutation that commits it
// after the lock is released and before `pending` delivers (R15.2); inside an
// evaluation frame each one traps (R5.7).
//
import Foundation

/// The changes taken from a `ChangeSet`, each list in the set's order.
public struct ChangeSetDiff<Key: Hashable>: Equatable {
    /// Keys that were added and are still pending as added.
    public let added: [Key]
    /// Keys that were changed and are still pending as changed.
    public let changed: [Key]
    /// Keys that were removed and are still pending as removed.
    public let removed: [Key]
}

/// Collects keyed change marks between two `take()` calls.
///
/// - `markAdded(_:)`, `markChanged(_:)` and `markRemoved(_:)` record one mark
///   for a key. Marks of one key coalesce by the table in spec/21 §10.1.
/// - `take()` returns the pending changes as three lists and empties the set.
///   A mark made after `take()` returns belongs to the next take.
/// - `pending` emits once each time a mark makes an empty set non-empty.
/// - `dispose()` clears the pending changes and completes `pending`. Later
///   marks do nothing, and `take()` returns three empty lists.
public final class ChangeSet<Key: Hashable>: @unchecked Sendable {

    private enum Kind {
        case added
        case changed
        case removed
    }

    private struct Entry {
        var kind: Kind
        /// Position in the set's order. Assigned when the key enters the set;
        /// kept when the key changes kind.
        let sequence: UInt64
    }

    private let lock = NSLock()
    private let pendingSubject = PassthroughSubject<Void, Never>()
    private var entries: [Key: Entry] = [:]
    private var lastSequence: UInt64 = 0
    private var disposed = false
    /// The native node `count` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    public init() {}

    /// Number of keys with a pending change.
    public var count: Int {
        _tracked("count", lock.withLock { entries.count })
    }

    /// `true` when no key has a pending change.
    public var isEmpty: Bool {
        _tracked("count", lock.withLock { entries.isEmpty })
    }

    /// Emits once each time a mark makes an empty set non-empty. Hot, without
    /// replay. Completes on `dispose()`.
    public var pending: AnyPublisher<Void, Never> {
        pendingSubject.eraseToAnyPublisher()
    }

    /// Marks `key` as added since the last take.
    public func markAdded(_ key: Key) {
        ReactiveLibrary.trapping("markAdded(_:)", .publication) { mark(key, .added) }
    }

    /// Marks `key` as changed since the last take.
    public func markChanged(_ key: Key) {
        ReactiveLibrary.trapping("markChanged(_:)", .publication) { mark(key, .changed) }
    }

    /// Marks `key` as removed since the last take.
    public func markRemoved(_ key: Key) {
        ReactiveLibrary.trapping("markRemoved(_:)", .publication) { mark(key, .removed) }
    }

    /// Returns the pending changes and empties the set. Later marks belong
    /// to the next take.
    public func take() -> ChangeSetDiff<Key> {
        let taken = ReactiveLibrary.trapping("take()", .mutation) { () -> [Key: Entry] in
            lock.lock()
            let taken = entries
            entries.removeAll()
            lock.unlock()
            if !taken.isEmpty { _commitNative(["count"]) }
            return taken
        }

        var added: [Key] = []
        var changed: [Key] = []
        var removed: [Key] = []
        for (key, entry) in taken.sorted(by: { $0.value.sequence < $1.value.sequence }) {
            switch entry.kind {
            case .added: added.append(key)
            case .changed: changed.append(key)
            case .removed: removed.append(key)
            }
        }
        return ChangeSetDiff(added: added, changed: changed, removed: removed)
    }

    /// Clears the pending changes and completes `pending`. A second call has
    /// no effect.
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .mutation) {
            lock.lock()
            if disposed {
                lock.unlock()
                return
            }
            disposed = true
            let hadEntries = !entries.isEmpty
            entries.removeAll()
            lock.unlock()
            if hadEntries { _commitNative(["count"]) }
            pendingSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }

    /// One mark, inside its library mutation: the native node `count`
    /// commits when the number of pending keys changes, after the lock is
    /// released and before `pending` delivers (R15.2).
    private func mark(_ key: Key, _ mark: Kind) {
        lock.lock()
        if disposed {
            lock.unlock()
            return
        }
        if let existing = entries[key] {
            // A known key was already in a non-empty set, so no signal is due.
            guard let next = Self.coalesce(existing.kind, mark) else {
                entries[key] = nil
                lock.unlock()
                _commitNative(["count"])
                return
            }
            if next != existing.kind {
                entries[key] = Entry(kind: next, sequence: existing.sequence)
            }
            lock.unlock()
            return
        }
        let wasEmpty = entries.isEmpty
        lastSequence &+= 1
        entries[key] = Entry(kind: mark, sequence: lastSequence)
        lock.unlock()
        _commitNative(["count"])
        if wasEmpty {
            pendingSubject.send()
        }
    }

    /// The pending kind after `mark`, or `nil` when the key leaves the set
    /// (spec/21 §10.1).
    private static func coalesce(_ previous: Kind, _ mark: Kind) -> Kind? {
        switch (previous, mark) {
        case (.added, .added), (.added, .changed):
            return .added
        case (.added, .removed):
            return nil
        case (.changed, .added), (.changed, .changed):
            return .changed
        case (.changed, .removed):
            return .removed
        case (.removed, .added):
            return .changed
        case (.removed, .changed), (.removed, .removed):
            return .removed
        }
    }
}

extension ChangeSet: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.changes }
}
