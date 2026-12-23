using System.Collections;
using System.Collections.Specialized;
using System.Diagnostics.CodeAnalysis;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;

#pragma warning disable CA1711 // 'Dictionary' suffix: spec-mandated type name per spec/21-collections.md §4

namespace VMx.Collections;

// ── Event-arg types ───────────────────────────────────────────────────────────

/// <summary>Event arguments for <see cref="ObservableDictionary{TKey1,TKey2,TValue}.ItemAdded"/>.</summary>
public sealed class DictionaryItemAddedEventArgs<TKey1, TKey2, TValue> : EventArgs
{
    /// <summary>The first-dimension key.</summary>
    public TKey1 Key1 { get; }

    /// <summary>The second-dimension key.</summary>
    public TKey2 Key2 { get; }

    /// <summary>The value that was added.</summary>
    public TValue Value { get; }

    internal DictionaryItemAddedEventArgs(TKey1 key1, TKey2 key2, TValue value)
    {
        Key1 = key1;
        Key2 = key2;
        Value = value;
    }
}

/// <summary>Event arguments for <see cref="ObservableDictionary{TKey1,TKey2,TValue}.ItemRemoved"/>.</summary>
public sealed class DictionaryItemRemovedEventArgs<TKey1, TKey2, TValue> : EventArgs
{
    /// <summary>The first-dimension key.</summary>
    public TKey1 Key1 { get; }

    /// <summary>The second-dimension key.</summary>
    public TKey2 Key2 { get; }

    /// <summary>The value that was removed.</summary>
    public TValue Value { get; }

    internal DictionaryItemRemovedEventArgs(TKey1 key1, TKey2 key2, TValue value)
    {
        Key1 = key1;
        Key2 = key2;
        Value = value;
    }
}

/// <summary>Event arguments for <see cref="ObservableDictionary{TKey1,TKey2,TValue}.ItemReplaced"/>.</summary>
public sealed class DictionaryItemReplacedEventArgs<TKey1, TKey2, TValue> : EventArgs
{
    /// <summary>The first-dimension key.</summary>
    public TKey1 Key1 { get; }

    /// <summary>The second-dimension key.</summary>
    public TKey2 Key2 { get; }

    /// <summary>The new value at this key pair.</summary>
    public TValue NewValue { get; }

    /// <summary>The old value that was replaced.</summary>
    public TValue OldValue { get; }

    internal DictionaryItemReplacedEventArgs(TKey1 key1, TKey2 key2, TValue newValue, TValue oldValue)
    {
        Key1 = key1;
        Key2 = key2;
        NewValue = newValue;
        OldValue = oldValue;
    }
}

// ── ObservableDictionary<TKey1, TKey2, TValue> ────────────────────────────────

/// <summary>
/// A two-key observable dictionary that maintains distinct-key observable views
/// (<see cref="Keys1"/> and <see cref="Keys2"/>) and raises granular per-mutation events:
/// <see cref="ItemAdded"/>, <see cref="ItemRemoved"/>, <see cref="ItemReplaced"/>,
/// and <see cref="Reset"/>.
///
/// <para>
/// Entries are stored in insertion order. Enumeration yields
/// <see cref="KeyValuePair{TKey,TValue}"/> with a <c>(TKey1, TKey2)</c> composite key.
/// </para>
///
/// <para>
/// <see cref="Keys1"/> contains the distinct Key1 values present in the dictionary,
/// in insertion order of their first appearance. <see cref="Keys2"/> is the symmetric
/// view for Key2. Both are live, read-only <see cref="ReadOnlyObservableList{T}"/>
/// views. Only the dictionary changes them (ADR-0193).
/// </para>
///
/// <para>
/// Null keys are not permitted; passing a null key raises
/// <see cref="ArgumentNullException"/>.
/// </para>
///
/// See spec/21-collections.md §4 and ADR-0025.
/// </summary>
/// <typeparam name="TKey1">First-dimension key type.</typeparam>
/// <typeparam name="TKey2">Second-dimension key type.</typeparam>
/// <typeparam name="TValue">Value type.</typeparam>
public sealed class ObservableDictionary<TKey1, TKey2, TValue> :
    IEnumerable<KeyValuePair<(TKey1, TKey2), TValue>>, INativeNodeSource
    where TKey1 : notnull
    where TKey2 : notnull
{
    private readonly IMessageHub? _hub;

    // Insertion-ordered backing store: list of keys + dict for O(1) lookup.
    private readonly List<(TKey1, TKey2)> _keyOrder = [];
    private readonly Dictionary<(TKey1, TKey2), TValue> _data = [];

    // Distinct-key views: the backing ObservableLists and their read-only
    // facades. Only this class changes the backing lists (ADR-0193).
    private readonly ObservableList<TKey1> _keys1 = new();
    private readonly ObservableList<TKey2> _keys2 = new();
    private readonly ReadOnlyObservableList<TKey1> _keys1View;
    private readonly ReadOnlyObservableList<TKey2> _keys2View;

    // Per-axis reference counts, so distinct-key view membership is maintained
    // in O(1) on each mutation instead of scanning _data / _keys1 / _keys2.
    private readonly Dictionary<TKey1, int> _key1Counts = [];
    private readonly Dictionary<TKey2, int> _key2Counts = [];

    // Changes on every add, remove, and clear, so an add can tell whether a
    // key-view subscriber changed the entries during its notification.
    private int _version;

    // Counts the removes and clears that notify Keys2 now. Keys1 can then still
    // list a key that no entry uses, so an add checks Keys1 first (#1075).
    private int _removalsNotifyingKeys2;

    /// <summary>
    /// Initializes a new instance, optionally wiring it to <paramref name="hub"/>.
    /// </summary>
    /// <param name="hub">Optional hub. Pass <c>null</c> for standalone (no publication) mode.</param>
    public ObservableDictionary(IMessageHub? hub = null)
    {
        _hub = hub;
        _keys1View = new ReadOnlyObservableList<TKey1>(_keys1);
        _keys2View = new ReadOnlyObservableList<TKey2>(_keys2);
    }

    // ── Granular events ───────────────────────────────────────────────────────

    /// <summary>Fires when an entry is added.</summary>
    public event EventHandler<DictionaryItemAddedEventArgs<TKey1, TKey2, TValue>>? ItemAdded;

    /// <summary>Fires when an entry is removed.</summary>
    public event EventHandler<DictionaryItemRemovedEventArgs<TKey1, TKey2, TValue>>? ItemRemoved;

    /// <summary>Fires when an existing entry's value is replaced.</summary>
    public event EventHandler<DictionaryItemReplacedEventArgs<TKey1, TKey2, TValue>>? ItemReplaced;

    /// <summary>Fires on <see cref="Clear"/>.</summary>
    public event EventHandler? Reset;

    /// <summary>Standard collection-changed event (Reset action on Clear; Add/Remove/Replace on mutations).</summary>
    public event NotifyCollectionChangedEventHandler? CollectionChanged;

    // ── Key-axis views ─────────────────────────────────────────────────────────

    /// <summary>
    /// Live, read-only observable view of distinct Key1 values present in the
    /// dictionary, in insertion order of their first appearance (ADR-0193).
    /// </summary>
    public ReadOnlyObservableList<TKey1> Keys1 => _keys1View;

    /// <summary>
    /// Live, read-only observable view of distinct Key2 values present in the
    /// dictionary, in insertion order of their first appearance (ADR-0193).
    /// </summary>
    public ReadOnlyObservableList<TKey2> Keys2 => _keys2View;

    // ── Count / indexer ────────────────────────────────────────────────────────

    // The entries are one native node of registered reactive state (R15.1):
    // Count, the indexer, the lookups and enumeration read it. A key view reads
    // the node of its own list.

    private Dictionary<(TKey1, TKey2), TValue> TrackedData
    {
        get
        {
            if (ReactiveGraph.NativeTracking) NativeNodes.Track(this, nameof(Count));
            return _data;
        }
    }

    private void CommitEntries()
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, nameof(Count));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        switch (name)
        {
            case nameof(Count):
                _ = TrackedData;
                return true;
            case nameof(Keys1):
                return ((INativeNodeSource)_keys1).TrackNativeNode(nameof(Count));
            case nameof(Keys2):
                return ((INativeNodeSource)_keys2).TrackNativeNode(nameof(Count));
            default:
                return false;
        }
    }

    /// <summary>Total number of entries.</summary>
    public int Count => TrackedData.Count;

    /// <summary>
    /// Gets or sets the value at the given key pair.
    /// Get throws <see cref="KeyNotFoundException"/> when absent.
    /// Set inserts a new entry or replaces an existing one.
    /// </summary>
    public TValue this[TKey1 key1, TKey2 key2]
    {
        get
        {
            _ = key1 ?? throw new ArgumentNullException(nameof(key1));
            _ = key2 ?? throw new ArgumentNullException(nameof(key2));
            return TrackedData[(key1, key2)];
        }
        set => Mutate("Indexer assignment", (Key1: key1, Key2: key2, Value: value),
            static (self, s) => self.SetEntry(s.Key1, s.Key2, s.Value));
    }

    private void SetEntry(TKey1 key1, TKey2 key2, TValue value)
    {
        _ = key1 ?? throw new ArgumentNullException(nameof(key1));
        _ = key2 ?? throw new ArgumentNullException(nameof(key2));
        if (_data.TryGetValue((key1, key2), out TValue? old))
        {
            _data[(key1, key2)] = value;
            CommitEntries();
            OnReplaced(key1, key2, value, old);
        }
        else
        {
            InternalAdd(key1, key2, value);
        }
    }

    // ── Mutations ──────────────────────────────────────────────────────────────

    // Each mutation is one library operation with the changes of its key views:
    // it is refused inside an evaluation frame (R5.7). The entries commit where
    // they are stored, before a key view notifies, and the operation settles
    // once, after its events and its hub message (R15.2).
    private void Mutate<TState>(
        string operation, TState state, Action<ObservableDictionary<TKey1, TKey2, TValue>, TState> body)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication,
            (Self: this, State: state, Body: body), static s => s.Body(s.Self, s.State));

    /// <summary>
    /// Add an entry. Throws <see cref="ArgumentException"/> if the key pair already exists.
    /// </summary>
    public void Add(TKey1 key1, TKey2 key2, TValue value)
        => Mutate("Add()", (Key1: key1, Key2: key2, Value: value),
            static (self, s) => self.AddEntry(s.Key1, s.Key2, s.Value));

    private void AddEntry(TKey1 key1, TKey2 key2, TValue value)
    {
        _ = key1 ?? throw new ArgumentNullException(nameof(key1));
        _ = key2 ?? throw new ArgumentNullException(nameof(key2));
        if (_data.ContainsKey((key1, key2)))
            throw new ArgumentException($"Key ({key1}, {key2}) already exists.", nameof(key1));
        InternalAdd(key1, key2, value);
    }

    /// <summary>
    /// Remove the entry at the given key pair.
    /// Returns <see langword="true"/> if found and removed.
    /// </summary>
    public bool Remove(TKey1 key1, TKey2 key2)
        => ReactiveGraph.LibraryOperation("Remove()", LibraryOperationKind.Publication,
            (Self: this, Key1: key1, Key2: key2), static s => s.Self.RemoveEntry(s.Key1, s.Key2));

    private bool RemoveEntry(TKey1 key1, TKey2 key2)
    {
        _ = key1 ?? throw new ArgumentNullException(nameof(key1));
        _ = key2 ?? throw new ArgumentNullException(nameof(key2));
        if (!_data.TryGetValue((key1, key2), out TValue? value))
            return false;

        _data.Remove((key1, key2));
        // Capture the pre-removal position at commit (ADR-0193).
        var index = _keyOrder.IndexOf((key1, key2));
        _keyOrder.RemoveAt(index);
        _version++;

        // Count both axes before either key view notifies: drop a key only
        // when its last entry is gone (O(1) via refcounts, no scan over _data).
        var dropKey1 = Release(_key1Counts, key1);
        var dropKey2 = Release(_key2Counts, key2);
        CommitEntries();

        // Keys2 first, so a Keys1 subscriber sees the updated Keys2, as on add (#1075).
        // A throwing key-view subscriber skips neither the other key view nor
        // the dictionary's events and hub message; its failure is rethrown
        // after them (#1430).
        ExceptionDispatchInfo? keyViewFailure = null;
        if (dropKey2)
            FirstFailure.Capture(ref keyViewFailure, () => NotifyKeys2(() => _keys2.Remove(key2)));
        if (dropKey1)
            FirstFailure.Capture(ref keyViewFailure, () => RemoveKey1(key1));

        OnRemoved(key1, key2, value, index, keyViewFailure);
        return true;
    }

    /// <summary>Returns <see langword="true"/> if an entry exists for the given key pair.</summary>
    public bool ContainsKey(TKey1 key1, TKey2 key2)
    {
        _ = key1 ?? throw new ArgumentNullException(nameof(key1));
        _ = key2 ?? throw new ArgumentNullException(nameof(key2));
        return TrackedData.ContainsKey((key1, key2));
    }

    /// <summary>
    /// Try to get the value for the given key pair.
    /// Returns <see langword="false"/> if absent.
    /// </summary>
    public bool TryGetValue(TKey1 key1, TKey2 key2, [MaybeNullWhen(false)] out TValue value)
    {
        _ = key1 ?? throw new ArgumentNullException(nameof(key1));
        _ = key2 ?? throw new ArgumentNullException(nameof(key2));
        return TrackedData.TryGetValue((key1, key2), out value);
    }

    /// <summary>
    /// Remove all entries and emit <see cref="Reset"/>. Does NOT fire per-item events.
    /// An empty clear emits nothing.
    /// </summary>
    public void Clear() => Mutate("Clear()", 0, static (self, _) => self.ClearEntries());

    private void ClearEntries()
    {
        if (_data.Count == 0) return;
        _data.Clear();
        _keyOrder.Clear();
        _version++;
        // Clear the counts before a key view notifies, so a subscriber's add is counted.
        _key1Counts.Clear();
        _key2Counts.Clear();
        CommitEntries();

        // Keys2 first, so a Keys1 subscriber sees the cleared Keys2, as on add (#1075).
        // A throwing key-view subscriber skips neither the other key view nor
        // the dictionary's events and hub message (#1430).
        ExceptionDispatchInfo? keyViewFailure = null;
        FirstFailure.Capture(ref keyViewFailure, () => NotifyKeys2(_keys2.Clear));
        FirstFailure.Capture(ref keyViewFailure, ClearKeys1);
        OnReset(keyViewFailure);
    }

    // ── Enumeration ────────────────────────────────────────────────────────────

    /// <summary>Enumerates entries in insertion order.</summary>
    public IEnumerator<KeyValuePair<(TKey1, TKey2), TValue>> GetEnumerator()
    {
        // Recorded at this call: the iterator below runs at its first MoveNext.
        _ = TrackedData;
        return Enumerate();
    }

    private IEnumerator<KeyValuePair<(TKey1, TKey2), TValue>> Enumerate()
    {
        foreach (var key in _keyOrder)
            yield return new KeyValuePair<(TKey1, TKey2), TValue>(key, _data[key]);
    }

    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();

    // ── Internal helpers ───────────────────────────────────────────────────────

    private void InternalAdd(TKey1 key1, TKey2 key2, TValue value)
    {
        _keyOrder.Add((key1, key2));
        // Capture the position now: a key-view or local handler may add another entry.
        var index = _keyOrder.Count - 1;
        _data[(key1, key2)] = value;
        var version = ++_version;

        // Count both axes before either key view notifies (O(1) via refcounts).
        _key1Counts.TryGetValue(key1, out int c1);
        _key1Counts[key1] = c1 + 1;
        _key2Counts.TryGetValue(key2, out int c2);
        _key2Counts[key2] = c2 + 1;
        CommitEntries();

        // Keys2 first, so a Keys1 subscriber sees the new Key2 and cannot put
        // Keys2 out of first-appearance order (#772). A throwing key-view
        // subscriber skips neither the other key view nor the dictionary's
        // events and hub message; its failure is rethrown after them
        // (#1430).
        ExceptionDispatchInfo? keyViewFailure = null;
        if (c2 == 0)
            FirstFailure.Capture(ref keyViewFailure, () => _keys2.Add(key2));
        if (c1 == 0)
            FirstFailure.Capture(ref keyViewFailure, () => AddKey1(key1, version));

        OnAdded(key1, key2, value, index, keyViewFailure);
    }

    // Appends key1 unless a Keys2 subscriber changed the entries, or a remove
    // or clear notifies Keys2 now. Then ListKey1 decides.
    private void AddKey1(TKey1 key1, int version)
    {
        if (version == _version && _removalsNotifyingKeys2 == 0)
        {
            _keys1.Add(key1);
            return;
        }
        ListKey1(key1);
    }

    // Lists key1 only while an entry still uses it and Keys1 does not list it
    // yet, at Key1Position.
    private void ListKey1(TKey1 key1)
    {
        if (!_key1Counts.ContainsKey(key1) || _keys1.Contains(key1))
            return;
        _keys1.Insert(Key1Position(key1), key1);
    }

    // Unlists key1 when no entry uses it. If a Keys2 subscriber added an entry
    // with key1, key1 stays listed and moves to Key1Position (#1075).
    private void RemoveKey1(TKey1 key1)
    {
        if (!_key1Counts.ContainsKey(key1))
        {
            _keys1.Remove(key1);
            return;
        }
        var comparer = EqualityComparer<TKey1>.Default;
        var listed = -1;
        for (var i = 0; i < _keys1.Count; i++)
        {
            if (comparer.Equals(_keys1[i], key1))
            {
                listed = i;
                break;
            }
        }
        if (listed == Key1Position(key1))
            return;
        if (listed >= 0)
            _keys1.RemoveAt(listed);
        // The removal notifies Keys1, and a subscriber can change the entries.
        ListKey1(key1);
    }

    // Empties Keys1 unless a Keys2 subscriber added entries. Then Keys1 lists
    // their Key1 values in first-appearance order, with at most one Reset
    // (#1075).
    private void ClearKeys1()
    {
        if (_keyOrder.Count == 0)
        {
            _keys1.Clear();
            return;
        }
        var keys = new List<TKey1>();
        var seen = new HashSet<TKey1>(EqualityComparer<TKey1>.Default);
        foreach (var (k1, _) in _keyOrder)
        {
            if (seen.Add(k1))
                keys.Add(k1);
        }
        if (!_keys1.SequenceEqual(keys))
            _keys1.ReplaceAll(keys);
    }

    // The Keys1 index for key1, counted without key1: after every listed key
    // that has an entry before key1's first entry.
    private int Key1Position(TKey1 key1)
    {
        var comparer = EqualityComparer<TKey1>.Default;
        var earlier = new HashSet<TKey1>(comparer);
        foreach (var (k1, _) in _keyOrder)
        {
            if (comparer.Equals(k1, key1))
                break;
            earlier.Add(k1);
        }
        var position = 0;
        var index = 0;
        foreach (var listed in _keys1)
        {
            if (comparer.Equals(listed, key1))
                continue;
            index++;
            if (earlier.Contains(listed))
                position = index;
        }
        return position;
    }

    // Runs a Keys2 change of a remove or clear. Keys1 can lag behind it.
    private void NotifyKeys2(Action change)
    {
        _removalsNotifyingKeys2++;
        try
        {
            change();
        }
        finally
        {
            _removalsNotifyingKeys2--;
        }
    }

    // Decrements the count of key and drops key when no entry uses it.
    // Returns true when key was dropped.
    private static bool Release<TKey>(Dictionary<TKey, int> counts, TKey key)
        where TKey : notnull
    {
        if (!counts.TryGetValue(key, out int count))
            return false;
        if (count > 1)
        {
            counts[key] = count - 1;
            return false;
        }
        counts.Remove(key);
        return true;
    }

    private void OnAdded(TKey1 key1, TKey2 key2, TValue value, int index, ExceptionDispatchInfo? keyViewFailure)
    {
        var entry = new KeyValuePair<(TKey1, TKey2), TValue>((key1, key2), value);
        Notify(
            keyViewFailure,
            () => FanOut.Raise(ItemAdded, handler => handler(this, new DictionaryItemAddedEventArgs<TKey1, TKey2, TValue>(key1, key2, value))),
            new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Add, entry),
            () => CollectionChangedMessage<KeyValuePair<(TKey1, TKey2), TValue>>.ForAdd(
                this, entry, CurrentIndex(key1, key2, index)));
    }

    // The entry's position now: a handler may have removed an entry or cleared.
    private int CurrentIndex(TKey1 key1, TKey2 key2, int index)
    {
        var key = (key1, key2);
        return index < _keyOrder.Count && EqualityComparer<(TKey1, TKey2)>.Default.Equals(_keyOrder[index], key)
            ? index
            : _keyOrder.IndexOf(key);
    }

    private void OnRemoved(TKey1 key1, TKey2 key2, TValue value, int index, ExceptionDispatchInfo? keyViewFailure)
    {
        var entry = new KeyValuePair<(TKey1, TKey2), TValue>((key1, key2), value);
        Notify(
            keyViewFailure,
            () => FanOut.Raise(ItemRemoved, handler => handler(this, new DictionaryItemRemovedEventArgs<TKey1, TKey2, TValue>(key1, key2, value))),
            new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Remove, entry),
            () => CollectionChangedMessage<KeyValuePair<(TKey1, TKey2), TValue>>.ForRemove(this, entry, index));
    }

    // The hub message reads the entry's position when it is sent, as OnAdded
    // does: a local handler may have moved or removed the entry (ADR-0193).
    private void OnReplaced(TKey1 key1, TKey2 key2, TValue newValue, TValue oldValue)
    {
        var newEntry = new KeyValuePair<(TKey1, TKey2), TValue>((key1, key2), newValue);
        var oldEntry = new KeyValuePair<(TKey1, TKey2), TValue>((key1, key2), oldValue);
        Notify(
            null,
            () => FanOut.Raise(ItemReplaced, handler => handler(this, new DictionaryItemReplacedEventArgs<TKey1, TKey2, TValue>(key1, key2, newValue, oldValue))),
            new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Replace, newEntry, oldEntry),
            () => CollectionChangedMessage<KeyValuePair<(TKey1, TKey2), TValue>>.ForReplace(
                this, newEntry, oldEntry, _keyOrder.IndexOf((key1, key2))));
    }

    private void OnReset(ExceptionDispatchInfo? keyViewFailure)
    {
        Notify(
            keyViewFailure,
            () => FanOut.Raise(Reset, handler => handler(this, EventArgs.Empty)),
            new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset),
            () => CollectionChangedMessage<KeyValuePair<(TKey1, TKey2), TValue>>.ForReset(this));
    }

    // Raises the granular event, then CollectionChanged, then sends the hub
    // message (if a hub is present). A throwing local handler skips neither the
    // later handlers, the later local event nor the hub message for the
    // committed change; the first failure is rethrown after publication
    // (spec/01 §1.4, spec/03 §3.6, ADR-0171, ADR-0191). A key-view failure
    // happened first, so it takes precedence.
    private void Notify(
        ExceptionDispatchInfo? keyViewFailure,
        Func<ExceptionDispatchInfo?> granular,
        NotifyCollectionChangedEventArgs args,
        Func<CollectionChangedMessage<KeyValuePair<(TKey1, TKey2), TValue>>> message)
    {
        ExceptionDispatchInfo? granularFailure = granular();
        ExceptionDispatchInfo? firstFailure = keyViewFailure ?? granularFailure;
        ExceptionDispatchInfo? collectionFailure =
            FanOut.Raise(CollectionChanged, handler => handler(this, args));
        firstFailure ??= collectionFailure;
        if (_hub is not null)
        {
            // R9.8: the dictionary is the producer.
            if (ReactiveGraph.NativeTracking) ReactiveGraph.FlushProducer(this);
            FirstFailure.Capture(
                ref firstFailure,
                (Hub: _hub, Message: message),
                static state => state.Hub.Send(state.Message()));
        }
        firstFailure?.Throw();
    }
}
