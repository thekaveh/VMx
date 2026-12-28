//
// ObservableDictionary<TKey1, TKey2, TValue> — two-key observable dictionary.
//
// See spec/21-collections.md §4 and ADR-0025.
// Conforms to: COL-010, COL-011, COL-012, COL-013, COL-014, COL-015, COL-022.
//
// Entries are stored in insertion order (an `[CompositeKey]` order list backs
// enumeration — COL-014). Four Combine subjects surface mutations:
//   - itemAdded     — emits { key1, key2, value } on insert
//   - itemRemoved   — emits { key1, key2, value } on remove
//   - itemReplaced  — emits { key1, key2, newValue, oldValue } on replace
//   - reset         — emits Void on clear
//
// `keys1` / `keys2` are live, read-only `ReadOnlyObservableList` views of the
// *distinct* Key1 / Key2 values currently present, in first-appearance
// insertion order (COL-070, ADR-0193). A distinct key is appended on first
// appearance and dropped from its view when its LAST entry is removed
// (refcount-tracked — COL-013).
//
// Hub publication (COL-022): when a hub is injected, each mutation fires the
// local granular event FIRST, then sends a `CollectionChangedMessage` carrying
// a `DictionaryEntry` (both keys + value) so subscribers can recover the full
// identity of the mutated entry. A Remove message carries the entry's position
// before the removal. Add and Replace messages carry its position when the
// message is sent, or -1 when it is gone (COL-068, ADR-0193). A nil hub is a
// structural no-op (no error).
//
// Swift null-key divergence (for ADR-0060): the TS / C# / Python flavors guard
// against null/undefined keys with a runtime precondition. In Swift the generic
// key parameters `TKey1` / `TKey2` are *non-optional by type* — a `nil` cannot
// be passed unless the caller explicitly instantiates `TKey` as an Optional.
// The null-key precondition is therefore satisfied structurally by the type
// system; no runtime nil-check is added here (it would be dead code). This is a
// catalogued cross-flavor divergence per ADR-0009 / ADR-0037.
//
// Registered reactive state (phase 3b, behind the internal switch): `size`,
// `get`, `has`, `entries()` and iteration read one native node, `size`, and
// `keys1` and `keys2` read the native nodes of their key lists (R15.1). Each
// mutation is one library mutation that commits `size` where the entries
// change, before any delivery, and each hub send comes after the sender's
// producer flush (R15.2, R9.8). Inside an evaluation frame `add` throws
// `ReactiveError.write` and the other mutations trap (R5.7).
//
import Combine
import Foundation

// MARK: — Event payload shapes

/// Payload emitted by `ObservableDictionary.itemAdded` on insert.
public struct DictionaryItemAddedEvent<TKey1, TKey2, TValue> {
    public let key1: TKey1
    public let key2: TKey2
    public let value: TValue
}

/// Payload emitted by `ObservableDictionary.itemRemoved` on remove.
public struct DictionaryItemRemovedEvent<TKey1, TKey2, TValue> {
    public let key1: TKey1
    public let key2: TKey2
    public let value: TValue
}

/// Payload emitted by `ObservableDictionary.itemReplaced` when an existing
/// entry's value is replaced in place.
public struct DictionaryItemReplacedEvent<TKey1, TKey2, TValue> {
    public let key1: TKey1
    public let key2: TKey2
    public let newValue: TValue
    public let oldValue: TValue
}

/// The element type carried in hub `CollectionChangedMessage` publications from
/// `ObservableDictionary`. Both keys and the value are included so subscribers
/// can recover the full identity of the mutated entry.
///
/// C# equivalent: `KeyValuePair<(TKey1, TKey2), TValue>`;
/// Python / TypeScript equivalent: `(key1, key2, value)`. Per ADR-0006 each
/// shape is flavor-idiomatic; per ADR-0009 the divergence is catalogued.
public struct DictionaryEntry<TKey1, TKey2, TValue> {
    public let key1: TKey1
    public let key2: TKey2
    public let value: TValue

    public init(key1: TKey1, key2: TKey2, value: TValue) {
        self.key1 = key1
        self.key2 = key2
        self.value = value
    }
}

// MARK: — ObservableDictionary

/// A two-key observable dictionary (`TKey1 × TKey2 → TValue`) with live
/// distinct-key views and granular per-mutation events.
///
/// Storage is a composite-key map (`[CompositeKey: TValue]`) plus an
/// insertion-order list of composite keys (`keyOrder`) so enumeration is
/// stable and insertion-ordered (COL-014). `keys1` / `keys2` are live,
/// read-only `ReadOnlyObservableList` views of the distinct key values,
/// refcount-maintained so a distinct key drops from its view only when its last
/// entry is removed (COL-013, COL-070).
/// Error thrown by ``ObservableDictionary/add(_:_:_:)`` when a strict insert
/// targets a key pair that already exists — parity with C#/Python/TS, which throw
/// on a duplicate (`set(_:_:_:)` upserts instead).
public enum ObservableDictionaryError: Error, CustomStringConvertible {
    case duplicateKey(key1: String, key2: String)

    public var description: String {
        switch self {
        case .duplicateKey(let key1, let key2):
            return "ObservableDictionary: key (\(key1), \(key2)) already exists."
        }
    }
}

extension ObservableDictionaryError: LocalizedError {
    public var errorDescription: String? { description }
}

public final class ObservableDictionary<TKey1: Hashable, TKey2: Hashable, TValue> {

    /// Composite map key combining both axes. Synthesised `Hashable` because
    /// both `TKey1` and `TKey2` are `Hashable`.
    private struct CompositeKey: Hashable {
        let k1: TKey1
        let k2: TKey2
    }

    // MARK: - Private state

    private let hub: (any MessageHubProtocol)?
    private let typeName = "ObservableDictionary"

    /// Insertion-ordered list of composite keys (backs enumeration — COL-014).
    private var keyOrder: [CompositeKey] = []
    /// Composite-key → value store.
    private var data: [CompositeKey: TValue] = [:]

    /// Reference counts for distinct Key1 values (O(1) key-axis upkeep).
    private var key1Counts: [TKey1: Int] = [:]
    /// Reference counts for distinct Key2 values (O(1) key-axis upkeep).
    private var key2Counts: [TKey2: Int] = [:]

    /// Live distinct-key views. Only the dictionary changes them.
    private let keys1View = ObservableList<TKey1>()
    private let keys2View = ObservableList<TKey2>()
    /// Read-only facades over the key views, returned by `keys1` / `keys2`.
    private let keys1ReadOnly: ReadOnlyObservableList<TKey1>
    private let keys2ReadOnly: ReadOnlyObservableList<TKey2>
    /// Changes on every add, remove, and clear, so an add can tell whether a
    /// key-view subscriber changed the entries during its notification.
    private var version = 0
    /// Counts the deletes and clears that notify keys2 now. keys1 can then
    /// still list a key that no entry uses, so an add checks keys1 first
    /// (#1075).
    private var removalsNotifyingKeys2 = 0
    /// The native node `size` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    // MARK: - Private subjects

    private let itemAddedSubject =
        PassthroughSubject<DictionaryItemAddedEvent<TKey1, TKey2, TValue>, Never>()
    private let itemRemovedSubject =
        PassthroughSubject<DictionaryItemRemovedEvent<TKey1, TKey2, TValue>, Never>()
    private let itemReplacedSubject =
        PassthroughSubject<DictionaryItemReplacedEvent<TKey1, TKey2, TValue>, Never>()
    private let resetSubject = PassthroughSubject<Void, Never>()

    // MARK: - Initializer

    /// Create a new ObservableDictionary.
    ///
    /// - Parameter hub: Optional hub. Pass `nil` (the default) for standalone
    ///   (no-publication) mode; mutations still fire local granular events.
    public init(hub: (any MessageHubProtocol)? = nil) {
        self.hub = hub
        keys1ReadOnly = ReadOnlyObservableList(keys1View)
        keys2ReadOnly = ReadOnlyObservableList(keys2View)
    }

    // MARK: - Public publishers

    /// Emits when an entry is added. Payload: `{ key1, key2, value }`.
    public var itemAdded: AnyPublisher<DictionaryItemAddedEvent<TKey1, TKey2, TValue>, Never> {
        itemAddedSubject.eraseToAnyPublisher()
    }

    /// Emits when an entry is removed. Payload: `{ key1, key2, value }`.
    public var itemRemoved: AnyPublisher<DictionaryItemRemovedEvent<TKey1, TKey2, TValue>, Never> {
        itemRemovedSubject.eraseToAnyPublisher()
    }

    /// Emits when an existing entry's value is replaced. Payload:
    /// `{ key1, key2, newValue, oldValue }`.
    public var itemReplaced: AnyPublisher<DictionaryItemReplacedEvent<TKey1, TKey2, TValue>, Never>
    {
        itemReplacedSubject.eraseToAnyPublisher()
    }

    /// Emits (`Void`) on `clear()`.
    public var reset: AnyPublisher<Void, Never> {
        resetSubject.eraseToAnyPublisher()
    }

    // MARK: - Key-axis views

    /// Live, read-only observable view of distinct Key1 values, in
    /// first-appearance insertion order (COL-070, ADR-0193).
    public var keys1: ReadOnlyObservableList<TKey1> { keys1ReadOnly }

    /// Live, read-only observable view of distinct Key2 values, in
    /// first-appearance insertion order (COL-070, ADR-0193).
    public var keys2: ReadOnlyObservableList<TKey2> { keys2ReadOnly }

    // MARK: - Size

    /// Total number of entries.
    public var size: Int { _tracked("size", data.count) }

    // MARK: - Reads

    /// Get the value for `(key1, key2)`, or `nil` if absent.
    public func get(_ key1: TKey1, _ key2: TKey2) -> TValue? {
        _tracked("size", data[CompositeKey(k1: key1, k2: key2)])
    }

    /// Returns `true` if an entry exists for `(key1, key2)`.
    public func has(_ key1: TKey1, _ key2: TKey2) -> Bool {
        _tracked("size", data[CompositeKey(k1: key1, k2: key2)] != nil)
    }

    // MARK: - Mutations

    /// Insert or replace an entry (upsert).
    ///
    /// If the key pair already exists, the value is replaced and `itemReplaced`
    /// fires (NOT add/remove — COL-012). Otherwise the pair is added and
    /// `itemAdded` fires.
    public func set(_ key1: TKey1, _ key2: TKey2, _ value: TValue) {
        ReactiveLibrary.trapping("set(_:_:_:)", .publication) {
            let key = CompositeKey(k1: key1, k2: key2)
            guard let oldValue = data[key] else {
                internalAdd(key, key1: key1, key2: key2, value: value)
                return
            }
            // Existing pair → replace in place. Keys are unchanged, so the
            // key-axis views and order list are untouched.
            data[key] = value
            _commitNative(["size"])
            // 1. Local granular event first (COL-022 ordering).
            itemReplacedSubject.send(
                DictionaryItemReplacedEvent(
                    key1: key1, key2: key2,
                    newValue: value, oldValue: oldValue))
            // 2. Hub publication (no-op when hub is nil). The position is read
            //    now, as for an Add: a local subscriber may have moved or
            //    removed the entry (COL-068, ADR-0193).
            sendToHub { [self] in
                CollectionChangedMessage.forReplace(
                    sender: self, senderName: typeName,
                    newItem: DictionaryEntry(key1: key1, key2: key2, value: value),
                    oldItem: DictionaryEntry(key1: key1, key2: key2, value: oldValue),
                    index: keyOrder.firstIndex(of: key) ?? -1)
            }
        }
    }

    /// Strict insert: add `value` under `(key1, key2)`, throwing
    /// ``ObservableDictionaryError/duplicateKey(key1:key2:)`` when the pair is
    /// already present (unlike ``set(_:_:_:)``, which upserts). Emits `itemAdded`
    /// (local then hub) on success — parity with the canonical
    /// `Add(key1, key2, value)` (spec/21 §4.1), which throws on a duplicate in the
    /// other flavors.
    public func add(_ key1: TKey1, _ key2: TKey2, _ value: TValue) throws {
        try ReactiveLibrary.refusing("add(_:_:_:)", .publication) {
            let key = CompositeKey(k1: key1, k2: key2)
            guard data[key] == nil else {
                throw ObservableDictionaryError.duplicateKey(key1: "\(key1)", key2: "\(key2)")
            }
            internalAdd(key, key1: key1, key2: key2, value: value)
        }
    }

    /// Remove the entry for `(key1, key2)`.
    ///
    /// - Returns: `true` if found and removed, `false` if absent.
    @discardableResult
    public func delete(_ key1: TKey1, _ key2: TKey2) -> Bool {
        ReactiveLibrary.trapping("delete(_:_:)", .publication) { removeEntry(key1, key2) }
    }

    /// The removal of `delete(_:_:)`, inside its library mutation.
    private func removeEntry(_ key1: TKey1, _ key2: TKey2) -> Bool {
        let key = CompositeKey(k1: key1, k2: key2)
        guard let value = data[key] else { return false }

        data[key] = nil
        _commitNative(["size"])
        // The position before the removal, captured at commit (COL-068).
        let index = keyOrder.firstIndex(of: key) ?? -1
        if index >= 0 {
            keyOrder.remove(at: index)
        }
        version &+= 1

        // Count both axes before either live view notifies: drop a key from
        // its view only when its count reaches zero (last entry for that key).
        let dropKey1 = Self.release(&key1Counts, key1)
        let dropKey2 = Self.release(&key2Counts, key2)

        // Keys2 first, so a keys1 subscriber sees the updated keys2, as on an
        // add (#1075).
        if dropKey2 { notifyKeys2 { removeFromView(keys2View, key2) } }
        if dropKey1 { removeKey1(key1) }

        // 1. Local granular event first (COL-022 ordering).
        itemRemovedSubject.send(
            DictionaryItemRemovedEvent(key1: key1, key2: key2, value: value))
        // 2. Hub publication (no-op when hub is nil).
        sendToHub { [self] in
            CollectionChangedMessage.forRemove(
                sender: self, senderName: typeName,
                item: DictionaryEntry(key1: key1, key2: key2, value: value),
                index: index)
        }
        return true
    }

    /// Remove all entries, empty both key views, and emit `reset`.
    ///
    /// Does NOT fire per-entry `itemRemoved` events (COL-015); the clear is a
    /// single coarse-grained reset. An empty clear emits nothing.
    public func clear() {
        ReactiveLibrary.trapping("clear()", .publication) { clearEntries() }
    }

    /// The clear of `clear()`, inside its library mutation.
    private func clearEntries() {
        guard !data.isEmpty else { return }
        keyOrder.removeAll()
        data.removeAll()
        _commitNative(["size"])
        version &+= 1
        key1Counts.removeAll()
        key2Counts.removeAll()
        // Keys2 first, so a keys1 subscriber sees the cleared keys2, as on an
        // add (#1075).
        notifyKeys2 { keys2View.clear() }
        clearKeys1()
        // 1. Local event first (COL-022 ordering).
        resetSubject.send(())
        // 2. Hub publication (no-op when hub is nil).
        sendToHub { [self] in
            CollectionChangedMessage<DictionaryEntry<TKey1, TKey2, TValue>>.forReset(
                sender: self, senderName: typeName)
        }
    }

    // MARK: - Enumeration

    /// Entries in insertion order (COL-014). Each element is a labelled tuple
    /// `(key1, key2, value)`.
    public func entries() -> [(key1: TKey1, key2: TKey2, value: TValue)] {
        _trackNative("size")
        var result: [(key1: TKey1, key2: TKey2, value: TValue)] = []
        result.reserveCapacity(keyOrder.count)
        for key in keyOrder {
            guard let value = data[key] else { continue }
            result.append((key1: key.k1, key2: key.k2, value: value))
        }
        return result
    }

    // MARK: - Private helpers

    private func internalAdd(_ key: CompositeKey, key1: TKey1, key2: TKey2, value: TValue) {
        keyOrder.append(key)
        // Capture the position now: a key-view or local subscriber may add another entry.
        let index = keyOrder.count - 1
        data[key] = value
        _commitNative(["size"])
        version &+= 1
        let addVersion = version

        // Count both axes before either live view notifies.
        let key1Count = key1Counts[key1] ?? 0
        key1Counts[key1] = key1Count + 1
        let key2Count = key2Counts[key2] ?? 0
        key2Counts[key2] = key2Count + 1

        // Keys2 first, so a keys1 subscriber sees the new key2 and cannot put
        // keys2 out of first-appearance order (#772).
        if key2Count == 0 { keys2View.append(key2) }
        if key1Count == 0 { addKey1(key1, addVersion: addVersion) }

        // 1. Local granular event first (COL-022 ordering).
        itemAddedSubject.send(
            DictionaryItemAddedEvent(key1: key1, key2: key2, value: value))
        // 2. Hub publication (no-op when hub is nil). Index is the insertion
        //    position in the order list.
        sendToHub { [self] in
            CollectionChangedMessage.forAdd(
                sender: self, senderName: typeName,
                item: DictionaryEntry(key1: key1, key2: key2, value: value),
                index: currentIndex(of: key, capturedAt: index))
        }
    }

    /// Sends `message()` to the hub, when there is one, after the sender's
    /// producer flush (R9.8). The message is made after the flush, so it
    /// reads the entries as they are then.
    private func sendToHub(_ message: @escaping () -> any Message) {
        guard let hub else { return }
        ReactiveLibrary.send(from: self) { hub.send(message()) }
    }

    /// The key pair's position now: a subscriber may have removed an entry or
    /// cleared since `index` was captured (#733). -1 when the pair is gone.
    private func currentIndex(of key: CompositeKey, capturedAt index: Int) -> Int {
        if index < keyOrder.count && keyOrder[index] == key { return index }
        return keyOrder.firstIndex(of: key) ?? -1
    }

    /// Appends `key1` unless a keys2 subscriber changed the entries, or a
    /// delete or clear notifies keys2 now. Then `listKey1` decides.
    private func addKey1(_ key1: TKey1, addVersion: Int) {
        if addVersion == version && removalsNotifyingKeys2 == 0 {
            keys1View.append(key1)
            return
        }
        listKey1(key1)
    }

    /// Lists `key1` only while an entry still uses it and keys1 does not list
    /// it yet, at `key1Position`.
    private func listKey1(_ key1: TKey1) {
        guard key1Counts[key1] != nil, !keys1View.toArray().contains(key1) else { return }
        keys1View.insert(key1, at: key1Position(key1))
    }

    /// Unlists `key1` when no entry uses it. If a keys2 subscriber added an
    /// entry with `key1`, `key1` stays listed and moves to `key1Position`
    /// (#1075).
    private func removeKey1(_ key1: TKey1) {
        guard key1Counts[key1] != nil else {
            removeFromView(keys1View, key1)
            return
        }
        let listed = keys1View.toArray().firstIndex(of: key1)
        if listed == key1Position(key1) { return }
        if let listed { keys1View.removeAt(listed) }
        // The removal notifies keys1, and a subscriber can change the entries.
        listKey1(key1)
    }

    /// Empties keys1 unless a keys2 subscriber added entries. Then keys1 lists
    /// their key1 values in first-appearance order, with at most one reset
    /// (#1075).
    private func clearKeys1() {
        guard !keyOrder.isEmpty else {
            keys1View.clear()
            return
        }
        var seen = Set<TKey1>()
        let keys = keyOrder.map(\.k1).filter { seen.insert($0).inserted }
        if keys1View.toArray() != keys { keys1View.replaceAll(keys) }
    }

    /// The keys1 index for `key1`, counted without `key1`: after every listed
    /// key that has an entry before `key1`'s first entry.
    private func key1Position(_ key1: TKey1) -> Int {
        var earlier = Set<TKey1>()
        for key in keyOrder {
            if key.k1 == key1 { break }
            earlier.insert(key.k1)
        }
        let others = keys1View.toArray().filter { $0 != key1 }
        return (others.lastIndex { earlier.contains($0) }).map { $0 + 1 } ?? 0
    }

    /// Runs a keys2 change of a delete or clear. keys1 can lag behind it.
    private func notifyKeys2(_ change: () -> Void) {
        removalsNotifyingKeys2 += 1
        defer { removalsNotifyingKeys2 -= 1 }
        change()
    }

    /// Decrements the count of `key` and drops `key` when no entry uses it.
    /// Returns `true` when `key` was dropped.
    private static func release<K: Hashable>(_ counts: inout [K: Int], _ key: K) -> Bool {
        let count = counts[key] ?? 1
        if count > 1 {
            counts[key] = count - 1
            return false
        }
        counts[key] = nil
        return true
    }

    /// Remove the first occurrence of `key` from a live key view (by value).
    /// No-op if the key is not currently present.
    private func removeFromView<K: Equatable>(_ list: ObservableList<K>, _ key: K) {
        list.remove(key)
    }
}

// MARK: — Sequence conformance (insertion-order enumeration, COL-014)

extension ObservableDictionary: Sequence {
    public func makeIterator() -> IndexingIterator<[(key1: TKey1, key2: TKey2, value: TValue)]> {
        entries().makeIterator()
    }
}

extension ObservableDictionary: ReactiveNativeObject {
    /// `size` reads the dictionary's node; `keys1` and `keys2` read the
    /// native node of their key list (R15.1, R15.3).
    func _readDependency(_ name: String, recording: Bool) -> ReactiveReadDependency? {
        switch name {
        case "keys1": return keys1View._readDependency("count", recording: recording)
        case "keys2": return keys2View._readDependency("count", recording: recording)
        case "size": return _nativeDependency("size", recording: recording)
        default: return nil
        }
    }
}
