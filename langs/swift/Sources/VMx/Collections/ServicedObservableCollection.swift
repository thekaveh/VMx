//
// ServicedObservableCollection — observable array that optionally publishes
// CollectionChangedMessage events to a MessageHubProtocol.
//
// When no hub is injected (hub == nil), the class behaves like a plain
// observable collection: the local collectionChanged publisher fires but
// no hub publication occurs and no error is raised (COL-003).
//
// Ordering guarantee (COL-001/002): local collectionChanged fires FIRST,
// then hub?.send(_:). Delivery is synchronous on the caller's thread,
// with no dispatcher marshaling (COL-004).
//
// Ownership stays with the caller: removing, replacing, or clearing an item
// does not call dispose/destruct or any VM lifecycle method on that item.
//
// See spec/21-collections.md §2, ADR-0024, and ADR-0096.
//
// Registered reactive state (phase 3b, behind the internal switch): `count`,
// iteration, `at(_:)`, `toArray()` and `snapshot()` read one native node,
// `count` (R15.1). Each mutation is one library mutation that commits it
// before the local emission; the hub send comes after the sender's producer
// flush (R15.2, R9.8). Inside an evaluation frame a mutation traps, or
// throws `ReactiveError.write` when it can throw (R5.7).
//
import Combine
import Foundation

/// Hub-aware observable collection. Each mutation:
/// 1. Emits a `CollectionChangedMessage` on the local `collectionChanged` publisher.
/// 2. Sends the same message to the injected `MessageHubProtocol` (if any).
///
/// Both steps happen synchronously on the caller thread (COL-004).
public final class ServicedObservableCollection<T>: Sequence {

    // ── Private state ────────────────────────────────────────────────────────

    private let hub: (any MessageHubProtocol)?
    private var items: [T] = []
    private let subject = PassthroughSubject<CollectionChangedMessage<T>, Never>()
    private let typeName: String
    /// The native node `count` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    // ── Initializer ──────────────────────────────────────────────────────────

    /// Create a serviced collection optionally backed by a hub.
    ///
    /// - Parameter hub: The hub to publish `CollectionChangedMessage` events to.
    ///   Pass `nil` (the default) for a hub-less observable collection.
    public init(hub: (any MessageHubProtocol)? = nil) {
        self.hub = hub
        self.typeName = "ServicedObservableCollection"
    }

    // ── Public surface ───────────────────────────────────────────────────────

    /// Hot publisher of `CollectionChangedMessage` events for this collection.
    /// Subscribers see only events emitted after they subscribe.
    public var collectionChanged: AnyPublisher<CollectionChangedMessage<T>, Never> {
        subject.eraseToAnyPublisher()
    }

    /// The number of items in the collection.
    public var count: Int { _tracked("count", items.count) }

    /// Return the item at `index`, or `nil` if out of bounds.
    public func at(_ index: Int) -> T? {
        _trackNative("count")
        guard index >= 0 && index < items.count else { return nil }
        return items[index]
    }

    /// Return a shallow copy of the backing array.
    public func toArray() -> [T] { _tracked("count", items) }

    /// Iterate over a snapshot of the current contents.
    public func makeIterator() -> IndexingIterator<[T]> {
        _tracked("count", items).makeIterator()
    }

    // ── Mutations ────────────────────────────────────────────────────────────

    /// Append `item` to the end of the collection.
    public func append(_ item: T) {
        ReactiveLibrary.trapping("append(_:)", .publication) {
            let index = items.count
            items.append(item)
            emit(.forAdd(sender: self, senderName: typeName, item: item, index: index))
        }
    }

    /// Remove and return the last item, or `nil` if the collection is empty.
    @discardableResult
    public func removeLast() -> T? {
        ReactiveLibrary.trapping("removeLast()", .publication) { () -> T? in
            guard !items.isEmpty else { return nil }
            let index = items.count - 1
            let item = items[index]
            items.removeLast()
            emit(.forRemove(sender: self, senderName: typeName, item: item, index: index))
            return item
        }
    }

    /// Remove the item at `index`.
    ///
    /// - Precondition: `index` is a valid index in the collection.
    public func removeAt(_ index: Int) {
        ReactiveLibrary.trapping("removeAt(_:)", .publication) {
            precondition(
                index >= 0 && index < items.count,
                "ServicedObservableCollection.removeAt: index \(index) out of bounds (count: \(items.count))"
            )
            let item = items.remove(at: index)
            emit(.forRemove(sender: self, senderName: typeName, item: item, index: index))
        }
    }

    /// Replace the item at `index` with `newItem`.
    ///
    /// - Precondition: `index` is a valid index in the collection.
    public func replace(at index: Int, with newItem: T) {
        ReactiveLibrary.trapping("replace(at:with:)", .publication) {
            replaceItem(at: index, with: newItem)
        }
    }

    /// Replace the item at `index` with `newItem`.
    ///
    /// - Precondition: `index` is a valid index in the collection.
    public func setAt(_ index: Int, _ newItem: T) {
        ReactiveLibrary.trapping("setAt(_:_:)", .publication) {
            replaceItem(at: index, with: newItem)
        }
    }

    /// Replace all contents from a fully materialized input snapshot.
    public func replaceAll<S: Sequence>(_ newItems: S) where S.Element == T {
        ReactiveLibrary.trapping("replaceAll(_:)", .publication) {
            let snapshot = Array(newItems)
            guard !items.isEmpty || !snapshot.isEmpty else { return }
            items = snapshot
            emit(.forReset(sender: self, senderName: typeName))
        }
    }

    /// Move an existing item between two pre-move positions.
    public func move(from oldIndex: Int, to newIndex: Int) throws {
        try ReactiveLibrary.refusing("move(from:to:)", .publication) {
            guard oldIndex >= 0 && oldIndex < items.count else {
                throw VMCollectionIndexError(index: oldIndex, count: items.count)
            }
            guard newIndex >= 0 && newIndex < items.count else {
                throw VMCollectionIndexError(index: newIndex, count: items.count)
            }
            guard oldIndex != newIndex else { return }

            let item = items.remove(at: oldIndex)
            items.insert(item, at: newIndex)
            emit(
                .forMove(
                    sender: self, senderName: typeName, item: item,
                    from: oldIndex, to: newIndex))
        }
    }

    /// Remove all items and emit a Reset event.
    public func clear() {
        ReactiveLibrary.trapping("clear()", .publication) {
            guard !items.isEmpty else { return }
            items.removeAll()
            emit(.forReset(sender: self, senderName: typeName))
        }
    }

    // ── Internal ─────────────────────────────────────────────────────────────

    /// The replacement of `replace(at:with:)` and `setAt(_:_:)`, inside
    /// their library mutation.
    private func replaceItem(at index: Int, with newItem: T) {
        precondition(
            index >= 0 && index < items.count,
            "ServicedObservableCollection.replace: index \(index) out of bounds (count: \(items.count))"
        )
        let oldItem = items[index]
        items[index] = newItem
        emit(
            .forReplace(
                sender: self, senderName: typeName,
                newItem: newItem, oldItem: oldItem, index: index))
    }

    /// Emit locally first, then publish to the hub (COL-001/002 ordering).
    /// The native node `count` commits first (R15.2), and the sender's
    /// producer flush comes before the hub send (R9.8). It reads the switch
    /// once.
    private func emit(_ message: CollectionChangedMessage<T>) {
        let tracking = Reactive.nativeTracking
        if tracking { _commitNativeNodes(["count"]) }
        // 1. Local subscribers first.
        subject.send(message)
        // 2. Hub publication (no-op when hub is nil — COL-003).
        guard let hub else { return }
        if tracking { ReactiveDrain.flushProducer(message.senderObject) }
        hub.send(message)
    }
}

// MARK: - Value-based removal (requires Equatable)

extension ServicedObservableCollection where T: Equatable {
    /// Remove the first occurrence of `item`, emitting a granular remove (local
    /// then hub, COL-001/002 ordering) exactly like the other mutators. Returns
    /// `true` when the item was found and removed, `false` otherwise — parity with
    /// the canonical `Remove(item): Bool` (spec/21 §2.1). Offered on an
    /// `Equatable`-constrained extension because the element type is unconstrained.
    @discardableResult
    public func remove(_ item: T) -> Bool {
        ReactiveLibrary.trapping("remove(_:)", .publication) { () -> Bool in
            guard let index = items.firstIndex(of: item) else { return false }
            let storedItem = items.remove(at: index)
            emit(.forRemove(sender: self, senderName: typeName, item: storedItem, index: index))
            return true
        }
    }
}

extension ServicedObservableCollection: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.counted }
}

// MARK: - Aggregate membership source (reference items only)

extension ServicedObservableCollection: ObservableMembershipSource where T: AnyObject {
    public typealias Item = T

    public func snapshot() -> [T] { toArray() }

    public func subscribeMembership(_ callback: @escaping () -> Void) -> AnyCancellable {
        collectionChanged.sink { _ in callback() }
    }
}
