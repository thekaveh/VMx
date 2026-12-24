//
// VMCollection+Reconcile.swift — a keyed snapshot applied to a container of
// view-models.
//
// See spec/06-composite-vm.md §4.5 and ADR-0451. The helper works on every
// `VMCollection` that is a view-model: a `CompositeVM`, a `GroupVM` and a
// `ForwardingCompositeVM`.
//
// Registered reactive state (behind the internal switch): the call is refused
// inside an evaluation frame before anything changes, and otherwise runs
// untracked (R5.7). Each change of the collection is a library mutation of the
// open batch, which settles once when it closes (R15.2).
//
import Foundation
import os

/// The reasons why a reconcile stops, beside the failure of a callback or of a
/// change of the collection (spec/06 §4.5).
public enum VMCollectionReconcileError: Error, Equatable {
    /// Two items or two children have one key. Nothing changed.
    case duplicateKey
    /// The collection is disposed, before the call or by a callback.
    case disposed
    /// A reconcile of the collection is already running. Nothing changed.
    case reconcileInProgress
    /// Something else changed the collection during the call.
    case membershipChanged
}

extension VMCollectionReconcileError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .duplicateKey: return "Two items or two children have the same key."
        case .disposed: return "The collection is disposed."
        case .reconcileInProgress: return "The collection is already being reconciled."
        case .membershipChanged: return "The collection changed during the reconcile."
        }
    }
}

extension VMCollection where Self: ComponentVMBase {
    /// Makes the children equal the snapshot `items`, matched by key.
    ///
    /// A child whose key is missing from `items` is removed. A child whose key
    /// is in `items` keeps its instance, moves to the place of its item, and
    /// `update` receives both. `create` makes the child of a new key.
    /// Everything runs in one batch, so the collection publishes one `.reset`
    /// when its members or their order changed, and nothing otherwise.
    /// `current` stays, unless its child is removed. After the batch, each
    /// removed child is destructed when it is Constructed, and then disposed.
    ///
    /// Every key is read once, before the first change. When `create`, `update`
    /// or a change of the collection fails, the call stops there and keeps the
    /// changes that it made. It publishes them, disposes the removed children,
    /// and then throws that failure. A child that `create` returned and the
    /// collection refused stays the caller's.
    ///
    /// - Throws: `VMCollectionReconcileError`, a `ContainerOwnershipError` of a
    ///   refused change, or the error of `create`, `update` or a removed child's
    ///   `destruct()`.
    public func reconcile<Item, Key: Hashable>(
        _ items: [Item],
        itemKey: (Item) -> Key,
        childKey: (Child) -> Key,
        create: (Item) throws -> Child,
        update: ((Child, Item) throws -> Void)? = nil
    ) throws {
        try ReactiveLibrary.refusing("reconcile(_:)", .call) {
            guard status != .disposed else { throw VMCollectionReconcileError.disposed }
            // A forwarding decorator and its wrapped composite are one identity.
            let identity = ObjectIdentifier(_ownershipIdentity)
            guard reconcilingCollections.withLock({ $0.insert(identity).inserted }) else {
                throw VMCollectionReconcileError.reconcileInProgress
            }
            defer { reconcilingCollections.withLock { _ = $0.remove(identity) } }

            let itemKeys = try distinctKeys(items, itemKey)
            let children = Array(self)
            let childKeys = try distinctKeys(children, childKey)
            // The key functions are caller code: they must not have changed the
            // collection.
            let pass = ReconcilePass(self, count: children.count)
            try pass.requireChildren(children)

            var failure: Error?
            let batch = batchUpdate()
            do {
                let kept = try pass.removeMissing(children, keys: childKeys, wanted: Set(itemKeys))
                try pass.place(items, keys: itemKeys, kept: kept, create: create, update: update)
            } catch {
                failure = error
            }
            batch.dispose()
            for child in pass.removed { retire(child, &failure) }
            if let failure { throw failure }
        }
    }
}

/// The ownership identities of the collections that a call reconciles now.
private let reconcilingCollections = OSAllocatedUnfairLock(initialState: Set<ObjectIdentifier>())

/// The key of each value, in order. Each key is read once (ADR-0097).
private func distinctKeys<Value, Key: Hashable>(
    _ values: [Value], _ keyOf: (Value) -> Key
) throws -> [Key] {
    let keys = values.map(keyOf)
    guard Set(keys).count == keys.count else { throw VMCollectionReconcileError.duplicateKey }
    return keys
}

/// Ends the life of a removed child, unless it has an owner again (rule 9).
private func retire(_ child: ComponentVMBase, _ failure: inout Error?) {
    if hasOwner(child) { return }
    if child.status == .constructed {
        do { try child.destruct() } catch { failure = failure ?? error }
    }
    child.dispose()
}

/// The structural changes of one reconcile, and what the collection must hold
/// after each.
private final class ReconcilePass<Collection: VMCollection & ComponentVMBase> {
    typealias Child = Collection.Child

    private let collection: Collection
    private let changes: ReportingChanges<Child>
    private var count: Int
    /// The children that this pass took out of the collection, in removal order.
    private(set) var removed: [Child] = []

    init(_ collection: Collection, count: Int) {
        self.collection = collection
        self.changes = ReportingChanges(collection)
        self.count = count
    }

    /// Removes every child whose key is not wanted, in child order, and returns
    /// the others by key, each with its rank among them.
    func removeMissing<Key: Hashable>(
        _ children: [Child], keys: [Key], wanted: Set<Key>
    ) throws -> [Key: (child: Child, rank: Int)] {
        var kept: [Key: (child: Child, rank: Int)] = [:]
        for (child, key) in zip(children, keys) {
            let position = kept.count
            if wanted.contains(key) {
                kept[key] = (child, position)
                continue
            }
            try require(child, at: position)
            let removal = changes.removeAt(position)
            if !holds(child, at: position) {
                removed.append(child)
                count -= 1
            }
            try removal.get()
            try requireCount()
        }
        return kept
    }

    /// Brings the child of each item to the item's index: a kept child or a new
    /// one.
    func place<Item, Key: Hashable>(
        _ items: [Item],
        keys: [Key],
        kept: [Key: (child: Child, rank: Int)],
        create: (Item) throws -> Child,
        update: ((Child, Item) throws -> Void)?
    ) throws {
        // The kept children, by rank, that are at their final index. The others
        // stand after the placed ones, in their old order.
        var settled = [Bool](repeating: false, count: kept.count)
        var placed: [Child] = []
        for (index, item) in items.enumerated() {
            let child: Child
            if let (member, rank) = kept[keys[index]] {
                child = member
                if !holds(child, at: index) {
                    let source = settled[..<rank].reduce(index) { $1 ? $0 : $0 + 1 }
                    try require(child, at: source)
                    try collection.move(from: source, to: index)
                    try require(child, at: index)
                }
                settled[rank] = true
                if let update {
                    try update(child, item)
                    try require(child, at: index)
                }
            } else {
                child = try create(item)
                try requireCount()
                try changes.insert(child, index).get()
                count += 1
                try require(child, at: index)
            }
            placed.append(child)
        }
        try requireChildren(placed)
    }

    /// Throws unless the collection holds exactly `expected`, in order.
    func requireChildren(_ expected: [Child]) throws {
        try requireCount()
        guard Array(collection).elementsEqual(expected, by: { $0 === $1 }) else {
            throw VMCollectionReconcileError.membershipChanged
        }
    }

    /// Throws unless the collection is as this pass left it, with `child` at
    /// `index` (rule 6).
    private func require(_ child: Child, at index: Int) throws {
        try requireCount()
        guard holds(child, at: index) else { throw VMCollectionReconcileError.membershipChanged }
    }

    private func requireCount() throws {
        guard collection.status != .disposed else { throw VMCollectionReconcileError.disposed }
        guard collection.count == count else { throw VMCollectionReconcileError.membershipChanged }
    }

    private func holds(_ child: Child, at index: Int) -> Bool { changes.child(index) === child }
}

/// The operations of a collection in the forms that report. The protocol's own
/// `insert(_:at:)` and `removeAt(_:)` cannot throw, and `at(_:)` traps outside
/// the bounds, so VMx containers answer through their `Result` forms.
private struct ReportingChanges<Child: ComponentVMBase> {
    let child: (Int) -> Child?
    let insert: (Child, Int) -> Result<Void, ContainerOwnershipError>
    let removeAt: (Int) -> Result<Void, ContainerOwnershipError>

    init<Collection: VMCollection>(_ collection: Collection) where Collection.Child == Child {
        if let composite = collection as? CompositeVM<Child> {
            child = { composite._childIfPresent(at: $0) }
            insert = { composite.insertResult($0, at: $1) }
            removeAt = { composite.removeAtResult($0) }
        } else if let group = collection as? GroupVM<Child> {
            child = { group._childIfPresent(at: $0) }
            insert = { group.insertResult($0, at: $1) }
            removeAt = { group.removeAtResult($0) }
        } else {
            // The pass checks what the collection holds after each change, so a
            // refusal that a custom collection does not report is still found.
            child = { $0 < collection.count ? collection.at($0) : nil }
            insert = { .success(collection.insert($0, at: $1)) }
            removeAt = { .success(collection.removeAt($0)) }
        }
    }
}
