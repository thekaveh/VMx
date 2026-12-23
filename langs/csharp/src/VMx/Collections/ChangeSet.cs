using System.Reactive;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Collections;

/// <summary>
/// Collects keyed change marks between two <see cref="Take"/> calls, so that a host does one
/// expensive action, such as one redraw, for many changes (spec/21 §10, ADR-0309).
/// </summary>
/// <remarks>
/// <para>
/// Each key holds at most one pending kind. <see cref="MarkAdded"/>, <see cref="MarkChanged"/> and
/// <see cref="MarkRemoved"/> combine with the key's pending kind by the table in spec/21 §10.1: an
/// added key that is removed leaves the set, and a removed key that is marked again becomes changed.
/// A key that enters the set takes the end of the set's order; a key that changes kind keeps its
/// position. <see cref="Take"/> returns the pending changes as three lists in that order and empties
/// the set, so a mark made after it returns belongs to the next take.
/// </para>
/// <para>
/// <see cref="Pending"/> is a hot stream without replay. It emits when a mark makes an empty set
/// non-empty, after the internal lock is released, so a subscriber may call <see cref="Take"/> or
/// mark again. The set publishes nothing on a message hub and observes no membership source.
/// </para>
/// <para>
/// All members are safe to call from any thread. <see cref="Dispose"/> clears the pending changes
/// and completes <see cref="Pending"/>; after it, a mark does nothing, <see cref="Take"/> returns
/// three empty lists, and a second <see cref="Dispose"/> does nothing.
/// </para>
/// </remarks>
/// <typeparam name="TKey">The key type. Keys use the default equality comparer of <typeparamref name="TKey"/>.</typeparam>
public sealed class ChangeSet<TKey> : IDisposable, INativeNodeSource where TKey : notnull
{
    private readonly object _gate = new();

    // The sequence number orders the set: a key takes the next number when it enters the set.
    private readonly Dictionary<TKey, (Kind Kind, long Seq)> _entries = new();

    // Never disposed: a mark that passed the gate may still emit after Dispose completes the
    // stream, and a disposed subject would throw on that emission instead of ignoring it.
    private readonly Subject<Unit> _pending = new();

    // Isolates each Pending subscriber: a failing one does not stop the others and stays
    // attached, and the mark or Dispose call rethrows the first failure (spec/03 §3.6, ADR-0398).
    private readonly IsolatedObservable<Unit> _pendingView;
    private long _nextSeq;
    private bool _disposed;

    /// <summary>Creates an empty change set.</summary>
    public ChangeSet()
    {
        _pendingView = new IsolatedObservable<Unit>(
            _pending, captureCompletionFailures: true, captureNextFailures: true);
    }

    // The number of keys is one native node of registered reactive state (R15.1):
    // Count and IsEmpty read it. A mark, Take() and Dispose() are library
    // operations: each is refused inside an evaluation frame (R5.7), and
    // commits the node when the number changed, outside the lock and before
    // Pending emits (R15.2).

    private void TrackCount()
    {
        if (!ReactiveGraph.NativeTracking) return;
        bool disposed;
        lock (_gate) disposed = _disposed;
        if (!disposed) NativeNodes.Track(this, nameof(Count));
    }

    private void CommitCount()
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, nameof(Count));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(Count) or nameof(IsEmpty))) return false;
        TrackCount();
        return true;
    }

    /// <summary>The number of keys with a pending change.</summary>
    public int Count
    {
        get
        {
            TrackCount();
            lock (_gate) return _entries.Count;
        }
    }

    /// <summary>True when no key has a pending change; the same as <c>Count == 0</c>.</summary>
    public bool IsEmpty
    {
        get
        {
            TrackCount();
            lock (_gate) return _entries.Count == 0;
        }
    }

    /// <summary>
    /// Emits once each time a mark makes an empty set non-empty, and at no other time. It has no
    /// replay, and it completes when the set is disposed.
    /// </summary>
    /// <remarks>
    /// A subscriber that fails does not stop the others and stays attached. The mark or
    /// <see cref="Dispose"/> call rethrows the first failure after every subscriber ran
    /// (spec/03 §3.6, ADR-0398).
    /// </remarks>
    public IObservable<Unit> Pending => _pendingView;

    /// <summary>Marks <paramref name="key"/> as added since the last take.</summary>
    /// <param name="key">The key that was added.</param>
    public void MarkAdded(TKey key) => Mark("MarkAdded()", key, Kind.Added);

    /// <summary>Marks <paramref name="key"/> as changed since the last take.</summary>
    /// <param name="key">The key that changed.</param>
    public void MarkChanged(TKey key) => Mark("MarkChanged()", key, Kind.Changed);

    /// <summary>Marks <paramref name="key"/> as removed since the last take.</summary>
    /// <param name="key">The key that was removed.</param>
    public void MarkRemoved(TKey key) => Mark("MarkRemoved()", key, Kind.Removed);

    /// <summary>
    /// Returns the pending changes as three lists in the set's order and empties the set. A mark
    /// made after this returns belongs to the next take. Taking an empty set returns three empty
    /// lists.
    /// </summary>
    /// <returns>The added, changed and removed keys.</returns>
    public ChangeSetDiff<TKey> Take()
        => ReactiveGraph.LibraryOperation("Take()", LibraryOperationKind.Publication, this, static self => self.TakeEntries());

    private ChangeSetDiff<TKey> TakeEntries()
    {
        var taken = new List<(TKey Key, Kind Kind, long Seq)>();
        lock (_gate)
        {
            foreach (var pair in _entries)
                taken.Add((pair.Key, pair.Value.Kind, pair.Value.Seq));
            _entries.Clear();
        }
        if (taken.Count > 0) CommitCount();

        taken.Sort((first, second) => first.Seq.CompareTo(second.Seq));
        var added = new List<TKey>();
        var changed = new List<TKey>();
        var removed = new List<TKey>();
        foreach (var (key, kind, _) in taken)
        {
            switch (kind)
            {
                case Kind.Added:
                    added.Add(key);
                    break;
                case Kind.Changed:
                    changed.Add(key);
                    break;
                default:
                    removed.Add(key);
                    break;
            }
        }

        return new ChangeSetDiff<TKey>(added, changed, removed);
    }

    /// <summary>
    /// Clears the pending changes and completes <see cref="Pending"/>. Later calls do nothing.
    /// </summary>
    public void Dispose()
        => ReactiveGraph.LibraryOperation("Dispose()", LibraryOperationKind.Publication, this,
            static self => self.DisposeCore());

    private void DisposeCore()
    {
        bool emptied;
        lock (_gate)
        {
            if (_disposed) return;
            _disposed = true;
            emptied = _entries.Count > 0;
            _entries.Clear();
        }
        if (emptied) CommitCount();
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);

        // Every subscriber completes; then the first failure is rethrown (call-fed, ADR-0398).
        ExceptionDispatchInfo? first = null;
        FirstFailure.Capture(ref first, _pending.OnCompleted);
        first ??= _pendingView.TakeCompletionFailure();
        first?.Throw();
    }

    private void Mark(string operation, TKey key, Kind mark)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication,
            (Self: this, Key: key, Mark: mark), static s => s.Self.MarkEntry(s.Key, s.Mark));

    private void MarkEntry(TKey key, Kind mark)
    {
        var wasEmpty = false;
        lock (_gate)
        {
            if (_disposed) return;
            if (_entries.TryGetValue(key, out var entry))
            {
                var next = Coalesce(entry.Kind, mark);
                if (next is not null)
                {
                    // The number of keys stays.
                    if (next.Value != entry.Kind) _entries[key] = (next.Value, entry.Seq);
                    return;
                }
                _entries.Remove(key);
            }
            else
            {
                wasEmpty = _entries.Count == 0;
                _entries.Add(key, (mark, ++_nextSeq));
            }
        }

        CommitCount();
        if (!wasEmpty) return;
        // Every subscriber runs; then the first failure is rethrown (call-fed, ADR-0398). Known
        // limit: the view has one capture slot, so two threads whose marks fail at once can
        // raise each other's failure, as with SelectionSet.
        ExceptionDispatchInfo? first = null;
        FirstFailure.Capture(ref first, () => _pending.OnNext(Unit.Default));
        first ??= _pendingView.TakeNextFailure();
        first?.Throw();
    }

    // spec/21 §10.1: the pending kind after `mark` when the key holds `pending`; null leaves the set.
    private static Kind? Coalesce(Kind pending, Kind mark) => pending switch
    {
        Kind.Added => mark == Kind.Removed ? null : Kind.Added,
        Kind.Changed => mark == Kind.Removed ? Kind.Removed : Kind.Changed,
        _ => mark == Kind.Added ? Kind.Changed : Kind.Removed,
    };

    private enum Kind : byte
    {
        Added,
        Changed,
        Removed,
    }
}
