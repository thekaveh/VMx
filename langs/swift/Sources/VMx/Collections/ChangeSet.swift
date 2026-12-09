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
import Foundation
import Combine

/// The changes taken from a `ChangeSet`, each list in the set's order.
public struct ChangeSetDiff<Key: Hashable>: Equatable {
    /// Keys that were added and are still pending as added.
    public let added: [Key]
    /// Keys that were changed and are still pending as changed.
    public let changed: [Key]
    /// Keys that were removed and are still pending as removed.
    public let removed: [Key]

    init(added: [Key], changed: [Key], removed: [Key]) {
        self.added = added
        self.changed = changed
        self.removed = removed
    }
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

    public init() {}

    /// Number of keys with a pending change.
    public var count: Int {
        lock.lock()
        defer { lock.unlock() }
        return entries.count
    }

    /// `true` when no key has a pending change.
    public var isEmpty: Bool {
        lock.lock()
        defer { lock.unlock() }
        return entries.isEmpty
    }

    /// Emits once each time a mark makes an empty set non-empty. Hot, without
    /// replay. Completes on `dispose()`.
    public var pending: AnyPublisher<Void, Never> {
        pendingSubject.eraseToAnyPublisher()
    }

    /// Marks `key` as added since the last take.
    public func markAdded(_ key: Key) {
        mark(key, .added)
    }

    /// Marks `key` as changed since the last take.
    public func markChanged(_ key: Key) {
        mark(key, .changed)
    }

    /// Marks `key` as removed since the last take.
    public func markRemoved(_ key: Key) {
        mark(key, .removed)
    }

    /// Returns the pending changes and empties the set. Later marks belong
    /// to the next take.
    public func take() -> ChangeSetDiff<Key> {
        lock.lock()
        let taken = entries
        entries.removeAll()
        lock.unlock()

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
        lock.lock()
        if disposed {
            lock.unlock()
            return
        }
        disposed = true
        entries.removeAll()
        lock.unlock()
        pendingSubject.send(completion: .finished)
    }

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
