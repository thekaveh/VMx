//
// ObservableList.swift — generic observable list with granular per-mutation events.
//
// See spec/21-collections.md §3, ADR-0026 and ADR-0304.
// Conforms to: COL-005..009, COL-023, COL-040..047, COL-082, COL-083.
//
// NOTE: `propertyChanged` emits the literal string "Count" (capital C) —
// a spec-documented cross-flavor exception (spec/21 §3.3 and CLAUDE.md).
// The Swift property is `count` (idiom) but the event channel string is "Count".
//
// Registered reactive state (phase 3b, behind the internal switch): `count`,
// `at(_:)` and `toArray()` read one native node, `count` (R15.1). Each
// mutation is one library mutation that commits it before its granular event
// (R15.2); inside `withBatch(_:)` the commits settle once, after the batch's
// reset. Inside an evaluation frame each mutation traps (R5.7).
//

import Combine

// MARK: — Event payload shapes

/// Payload emitted by `ObservableList.itemAdded` on append / insert.
public struct ItemAddedEvent<T> {
    public let item: T
    /// Index at which the item was inserted.
    public let index: Int
}

/// Payload emitted by `ObservableList.itemRemoved` on removal.
public struct ItemRemovedEvent<T> {
    public let item: T
    /// Index of the item **before** it was removed.
    public let index: Int
}

/// Payload emitted by `ObservableList.itemReplaced` on in-place replacement.
public struct ItemReplacedEvent<T> {
    public let newItem: T
    public let oldItem: T
    /// Index of the replaced item.
    public let index: Int
}

// MARK: — ObservableList

/// A generic observable list that emits strongly-typed per-mutation events.
///
/// Ordering (COL-008): the granular event (`itemAdded`, `itemRemoved`,
/// `itemReplaced`) always fires **before** `propertyChanged("Count")`.
///
/// Batch support (COL-009, COL-023): `withBatch(_:)` raises a batch level;
/// while inside, granular events and `propertyChanged("Count")` are suppressed.
/// On the outermost batch exit:
///   - If no mutations occurred: nothing is emitted.
///   - If mutations occurred: `reset` fires; if the count also changed,
///     `propertyChanged("Count")` fires after `reset`.
///
/// The `propertyChanged` channel string is the spec-literal **`"Count"`**
/// (not the Swift-idiomatic `"count"`). This is a documented cross-flavor
/// exception per spec/21 §3.3.
public final class ObservableList<T> {

    /// Creates an empty list.
    public init() {}

    // MARK: - Private state

    private var items: [T] = []
    private var batchDepth = 0
    private var mutatedInBatch = false
    private var countAtBatchStart = 0
    /// The native node `count` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    // MARK: - Private subjects

    private let itemAddedSubject = PassthroughSubject<ItemAddedEvent<T>, Never>()
    private let itemRemovedSubject = PassthroughSubject<ItemRemovedEvent<T>, Never>()
    private let itemReplacedSubject = PassthroughSubject<ItemReplacedEvent<T>, Never>()
    private let resetSubject = PassthroughSubject<Void, Never>()
    private let propertyChangedSubject = PassthroughSubject<String, Never>()
    private let collectionChangedSubject = PassthroughSubject<CollectionChangedEvent, Never>()

    // MARK: - Public publishers

    /// Emits when an item is added. Payload: `{ item, index }`.
    public var itemAdded: AnyPublisher<ItemAddedEvent<T>, Never> {
        itemAddedSubject.eraseToAnyPublisher()
    }

    /// Emits when an item is removed. Payload: `{ item, index }` (index before removal).
    public var itemRemoved: AnyPublisher<ItemRemovedEvent<T>, Never> {
        itemRemovedSubject.eraseToAnyPublisher()
    }

    /// Emits when an item is replaced. Payload: `{ newItem, oldItem, index }`.
    public var itemReplaced: AnyPublisher<ItemReplacedEvent<T>, Never> {
        itemReplacedSubject.eraseToAnyPublisher()
    }

    /// Emits (`Void`) on `clear()` or when a batch completes with mutations.
    public var reset: AnyPublisher<Void, Never> {
        resetSubject.eraseToAnyPublisher()
    }

    /// Emits the property name whenever a property changes.
    ///
    /// Emits `"Count"` (spec-literal — **not** `"count"`) after every add and
    /// remove. Ordering: granular event fires before `propertyChanged("Count")`.
    public var propertyChanged: AnyPublisher<String, Never> {
        propertyChangedSubject.eraseToAnyPublisher()
    }

    /// Emits one `CollectionChangedEvent` with action `.reset` for each effective
    /// change: add, insert, remove, replace, an effective `clear()` and an
    /// effective `replaceAll(_:)`. Each emission follows its granular event and
    /// precedes `propertyChanged("Count")`. Inside a batch it is suppressed, and
    /// the outermost batch exit that mutated the list emits it once (spec/21 §3.2,
    /// ADR-0304). The payload is a signal: a subscriber re-reads the list.
    public var collectionChanged: AnyPublisher<CollectionChangedEvent, Never> {
        collectionChangedSubject.eraseToAnyPublisher()
    }

    // MARK: - Accessors

    /// The number of items in the list. (The *event channel* string is `"Count"` — spec literal.)
    public var count: Int { _tracked("count", items.count) }

    /// Returns the item at `index`, or `nil` if out of bounds.
    public func at(_ index: Int) -> T? {
        _trackNative("count")
        guard index >= 0, index < items.count else { return nil }
        return items[index]
    }

    /// Returns a copy of the underlying array.
    public func toArray() -> [T] { _tracked("count", items) }

    // MARK: - Mutations

    /// Append an item to the end of the list.
    public func append(_ item: T) {
        ReactiveLibrary.trapping("append(_:)", .publication) {
            let index = items.count
            items.append(item)
            onAdded(item: item, index: index)
        }
    }

    /// Insert an item at `index` (0 … count).
    public func insert(_ item: T, at index: Int) {
        ReactiveLibrary.trapping("insert(_:at:)", .publication) {
            items.insert(item, at: index)
            onAdded(item: item, index: index)
        }
    }

    /// Remove and return the last item, or `nil` if the list is empty.
    @discardableResult
    public func removeLast() -> T? {
        ReactiveLibrary.trapping("removeLast()", .publication) { () -> T? in
            guard !items.isEmpty else { return nil }
            let index = items.count - 1
            let item = items[index]
            items.removeLast()
            onRemoved(item: item, index: index)
            return item
        }
    }

    /// Remove the item at `index`.
    public func removeAt(_ index: Int) {
        ReactiveLibrary.trapping("removeAt(_:)", .publication) { removeItem(at: index) }
    }

    /// Replace the item at `index` with `newItem`.
    public func replace(at index: Int, with newItem: T) {
        ReactiveLibrary.trapping("replace(at:with:)", .publication) {
            let oldItem = items[index]
            items[index] = newItem
            onReplaced(newItem: newItem, oldItem: oldItem, index: index)
        }
    }

    /// Replace the complete contents from a snapshot of `newItems`.
    /// Empty-to-empty is the only no-op. Every other replacement emits one
    /// reset, followed by `"Count"` only when cardinality changes.
    public func replaceAll<S: Sequence>(_ newItems: S) where S.Element == T {
        ReactiveLibrary.trapping("replaceAll(_:)", .publication) {
            let snapshot = Array(newItems)
            let oldCount = items.count
            if oldCount == 0 && snapshot.isEmpty { return }

            items = snapshot
            onReset()
            if oldCount != snapshot.count && batchDepth == 0 {
                propertyChangedSubject.send("Count")
            }
        }
    }

    /// Remove all items and emit `reset` (and `propertyChanged("Count")` if the
    /// count changed).
    public func clear() {
        ReactiveLibrary.trapping("clear()", .publication) {
            let countChanged = !items.isEmpty
            items.removeAll()
            // Clearing an empty list is a no-op: emit neither Reset nor Count
            // (ADR-0037 §2.2, mirroring the empty-batch precedent).
            if countChanged {
                onReset()
            }
            if countChanged && batchDepth == 0 {
                propertyChangedSubject.send("Count")
            }
        }
    }

    /// Execute `body` with granular events suppressed (ref-counted for nesting).
    ///
    /// On exit of the outermost batch:
    ///   - No mutations → nothing emitted.
    ///   - Mutations occurred → `reset` fires; if the count changed,
    ///     `propertyChanged("Count")` fires after `reset`.
    ///
    /// The batch is one library mutation: the commits of its mutations
    /// settle once, after its reset (R15.2). A write that `body` makes is
    /// announced before the write returns (R6.7). Inside an evaluation frame
    /// the batch traps (R5.7).
    @discardableResult
    public func withBatch<Result>(_ body: () throws -> Result) rethrows -> Result {
        try ReactiveLibrary.trapping("withBatch(_:)", .mutation) { try batch(body) }
    }

    // MARK: - Private helpers

    /// The removal of `removeAt(_:)` and `remove(_:)`, inside their library
    /// mutation.
    private func removeItem(at index: Int) {
        let item = items[index]
        items.remove(at: index)
        onRemoved(item: item, index: index)
    }

    /// The batch of `withBatch(_:)`, inside its library mutation.
    private func batch<Result>(_ body: () throws -> Result) rethrows -> Result {
        if batchDepth == 0 {
            countAtBatchStart = items.count
            mutatedInBatch = false
        }
        batchDepth += 1
        defer {
            batchDepth -= 1
            if batchDepth == 0 && mutatedInBatch {
                let finalCount = items.count
                mutatedInBatch = false
                ReactiveLibrary.run(.publication) {
                    resetSubject.send(())
                    collectionChangedSubject.send(.reset())
                    if finalCount != countAtBatchStart {
                        propertyChangedSubject.send("Count")
                    }
                }
            }
        }
        return try body()
    }

    private func onAdded(item: T, index: Int) {
        _commitNative(["count"])
        if batchDepth > 0 {
            mutatedInBatch = true
            return
        }
        itemAddedSubject.send(ItemAddedEvent(item: item, index: index))
        collectionChangedSubject.send(.reset())
        propertyChangedSubject.send("Count")
    }

    private func onRemoved(item: T, index: Int) {
        _commitNative(["count"])
        if batchDepth > 0 {
            mutatedInBatch = true
            return
        }
        itemRemovedSubject.send(ItemRemovedEvent(item: item, index: index))
        collectionChangedSubject.send(.reset())
        propertyChangedSubject.send("Count")
    }

    private func onReplaced(newItem: T, oldItem: T, index: Int) {
        _commitNative(["count"])
        if batchDepth > 0 {
            mutatedInBatch = true
            return
        }
        itemReplacedSubject.send(
            ItemReplacedEvent(newItem: newItem, oldItem: oldItem, index: index))
        collectionChangedSubject.send(.reset())
        // Count does not change on replace — no propertyChanged("Count")
    }

    private func onReset() {
        _commitNative(["count"])
        if batchDepth > 0 {
            mutatedInBatch = true
            return
        }
        resetSubject.send(())
        collectionChangedSubject.send(.reset())
    }
}

// MARK: - Value-based removal (requires Equatable)

extension ObservableList where T: Equatable {
    /// Remove the first occurrence of `item`, emitting `itemRemoved` (and `Count`
    /// when it changed) exactly as `removeAt(_:)` does. Returns `true` when the item
    /// was found and removed, `false` otherwise — parity with the canonical
    /// `Remove(item): Bool` (spec/21 §3.1). Offered on an `Equatable`-constrained
    /// extension because the designated `ObservableList<T>` is unconstrained
    /// (mirroring the ADR-0059 §2.2 pattern the ADR-0009 catalogue prescribes).
    @discardableResult
    public func remove(_ item: T) -> Bool {
        ReactiveLibrary.trapping("remove(_:)", .publication) { () -> Bool in
            guard let index = items.firstIndex(of: item) else { return false }
            removeItem(at: index)
            return true
        }
    }
}

extension ObservableList: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.counted }
}
