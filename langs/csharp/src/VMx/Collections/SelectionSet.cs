using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Collections;

/// <summary>
/// Holds a set of selected keys in selection order, beside any <c>Current</c> item
/// (spec/21 §11, ADR-0324, #1643). The helper is standalone: it has no source, publishes
/// nothing on a message hub, and never changes <c>Current</c> or <c>IsCurrent</c>.
/// </summary>
/// <remarks>
/// <para>
/// The set names keys, not view-models, so a recycled or disposed view-model carries no
/// stale selection. Keys use the default equality comparer of <typeparamref name="TKey"/>.
/// </para>
/// <para>
/// <see cref="Changed"/> is a hot stream without replay. Each operation that changes the keys
/// or their order emits the new <see cref="Items"/> once, after the state is updated. An
/// operation that changes nothing emits nothing. A subscriber may change the set while it
/// receives a value: the helper finishes delivering that value to every subscriber before it
/// delivers the new one, so each subscriber sees the changes in the order they happened. A
/// subscriber that throws does not stop the delivery to the others, and the call that caused
/// the change rethrows the first failure once delivery has finished.
/// </para>
/// <para>
/// The helper is used from one thread, as the tree selection helper is. <see cref="Dispose"/>
/// empties the set without emitting and completes <see cref="Changed"/>. After it, the
/// operations do nothing, <see cref="Add"/>, <see cref="Remove"/> and <see cref="Toggle"/>
/// return <see langword="false"/>, and a second call does nothing.
/// </para>
/// </remarks>
/// <typeparam name="TKey">The key type. It must not be null.</typeparam>
public sealed class SelectionSet<TKey> : IDisposable, INativeNodeSource where TKey : notnull
{
    private readonly Subject<IReadOnlyList<TKey>> _changes = new();
    private readonly IsolatedObservable<IReadOnlyList<TKey>> _changed;

    // The selected keys in selection order, and the same keys as a set for Contains.
    private readonly List<TKey> _keys = [];
    private readonly HashSet<TKey> _members = new();

    // Changes made while a value is being delivered wait here, so every subscriber sees
    // the changes in order.
    private readonly Queue<IReadOnlyList<TKey>> _pending = new();
    private bool _emitting;
    private bool _disposed;

    /// <summary>Creates an empty selection set.</summary>
    public SelectionSet()
    {
        _changed = new IsolatedObservable<IReadOnlyList<TKey>>(
            _changes.CompletesAfterDispose(), captureCompletionFailures: true, captureNextFailures: true);
    }

    // The keys are one native node of registered reactive state (R15.1): Items,
    // Count and Contains read it. Each operation is one library operation: it is
    // refused inside an evaluation frame (R5.7), and commits the node before it
    // emits (R15.2).

    private void TrackKeys()
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, nameof(Items));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(Items) or nameof(Count))) return false;
        TrackKeys();
        return true;
    }

    private TResult Run<TState, TResult>(string operation, TState state, Func<SelectionSet<TKey>, TState, TResult> body)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication,
            (Self: this, State: state, Body: body), static s => s.Body(s.Self, s.State));

    private void Run<TState>(string operation, TState state, Action<SelectionSet<TKey>, TState> body)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication,
            (Self: this, State: state, Body: body), static s => s.Body(s.Self, s.State));

    /// <summary>
    /// The selected keys in selection order: a key selected later comes after the keys selected
    /// earlier. Each call returns a new array, so a later change does not alter an array already
    /// returned. After <see cref="Dispose"/> it is empty.
    /// </summary>
    public IReadOnlyList<TKey> Items
    {
        get
        {
            TrackKeys();
            return _keys.ToArray();
        }
    }

    /// <summary>The number of selected keys.</summary>
    public int Count
    {
        get
        {
            TrackKeys();
            return _keys.Count;
        }
    }

    /// <summary>
    /// Emits the new <see cref="Items"/> once for each operation that changes the keys or their
    /// order. The stream is hot and does not replay a value to a new subscriber.
    /// <see cref="Dispose"/> completes it without emitting.
    /// </summary>
    public IObservable<IReadOnlyList<TKey>> Changed => _changed;

    /// <summary>Returns <see langword="true"/> when <paramref name="key"/> is selected.</summary>
    /// <param name="key">The key to test.</param>
    public bool Contains(TKey key)
    {
        TrackKeys();
        return _members.Contains(key);
    }

    /// <summary>
    /// Selects <paramref name="key"/>, which goes to the end of the order, and emits when the key
    /// was not selected. Returns <see langword="true"/> when the set changed. After
    /// <see cref="Dispose"/> it returns <see langword="false"/>.
    /// </summary>
    /// <param name="key">The key to select.</param>
    public bool Add(TKey key) => Run("Add()", key, static (self, added) =>
    {
        if (self._disposed || !self._members.Add(added)) return false;
        self._keys.Add(added);
        self.Publish();
        return true;
    });

    /// <summary>
    /// Deselects <paramref name="key"/> and emits when the key was selected. Returns
    /// <see langword="true"/> when the set changed. After <see cref="Dispose"/> it returns
    /// <see langword="false"/>.
    /// </summary>
    /// <param name="key">The key to deselect.</param>
    public bool Remove(TKey key) => Run("Remove()", key, static (self, removed) =>
    {
        if (self._disposed || !self._members.Remove(removed)) return false;
        self._keys.Remove(removed);
        self.Publish();
        return true;
    });

    /// <summary>
    /// Selects <paramref name="key"/> when it is not selected, and deselects it otherwise. Emits once
    /// for the change. Returns the key's new state: <see langword="true"/> when it is now selected.
    /// After <see cref="Dispose"/> it returns <see langword="false"/>.
    /// </summary>
    /// <param name="key">The key to toggle.</param>
    public bool Toggle(TKey key) => Run("Toggle()", key, static (self, toggled) =>
    {
        if (self._disposed) return false;
        if (self._members.Contains(toggled)) self.Remove(toggled);
        else self.Add(toggled);
        return self._members.Contains(toggled);
    });

    /// <summary>
    /// Selects each key in <paramref name="keys"/> that is not yet selected, in the order given, and
    /// emits once when any key was added. A repeated key counts once. After <see cref="Dispose"/> it
    /// does nothing.
    /// </summary>
    /// <param name="keys">The keys to select.</param>
    /// <exception cref="ArgumentNullException"><paramref name="keys"/> is null.</exception>
    public void AddRange(IEnumerable<TKey> keys) => Run("AddRange()", keys, static (self, added) => self.AddKeys(added));

    private void AddKeys(IEnumerable<TKey> keys)
    {
        if (_disposed) return;
        ThrowHelper.ThrowIfNull(keys, nameof(keys));

        // The keys are read before the set changes, so user code that reads them cannot
        // change the set midway through the loop.
        var incoming = keys.ToList();
        if (_disposed) return;

        var changed = false;
        foreach (var key in incoming)
        {
            if (!_members.Add(key)) continue;
            _keys.Add(key);
            changed = true;
        }

        if (changed) Publish();
    }

    /// <summary>
    /// Makes <paramref name="keys"/> the whole selection, in their order; a repeated key counts once.
    /// Emits once when the keys or their order change. After <see cref="Dispose"/> it does nothing.
    /// </summary>
    /// <param name="keys">The new selection, in order.</param>
    /// <exception cref="ArgumentNullException"><paramref name="keys"/> is null.</exception>
    public void Replace(IEnumerable<TKey> keys) => Run("Replace()", keys, static (self, next) => self.ReplaceKeys(next));

    private void ReplaceKeys(IEnumerable<TKey> keys)
    {
        if (_disposed) return;
        ThrowHelper.ThrowIfNull(keys, nameof(keys));

        var next = new List<TKey>();
        var seen = new HashSet<TKey>();
        foreach (var key in keys)
        {
            if (seen.Add(key)) next.Add(key);
        }

        if (_disposed) return;
        if (_keys.SequenceEqual(next)) return;

        _keys.Clear();
        _keys.AddRange(next);
        _members.Clear();
        _members.UnionWith(next);
        Publish();
    }

    /// <summary>
    /// Deselects each selected key for which <paramref name="keep"/> returns <see langword="false"/>, and
    /// keeps the order of the other keys. Emits once when a key is removed. <paramref name="keep"/> is
    /// called once for each key selected when the call starts, in selection order. It may read or change
    /// the set. After <see cref="Dispose"/> it does nothing.
    /// </summary>
    /// <param name="keep">Returns <see langword="true"/> for a key that stays selected.</param>
    /// <exception cref="ArgumentNullException"><paramref name="keep"/> is null.</exception>
    public void Retain(Func<TKey, bool> keep) => Run("Retain()", keep, static (self, kept) => self.RetainKeys(kept));

    private void RetainKeys(Func<TKey, bool> keep)
    {
        if (_disposed) return;
        ThrowHelper.ThrowIfNull(keep, nameof(keep));

        // keep is user code and may change the set, so it judges a snapshot of the keys.
        var dropped = new HashSet<TKey>();
        foreach (var key in _keys.ToArray())
        {
            if (!keep(key)) dropped.Add(key);
        }

        if (_disposed || dropped.Count == 0) return;
        var removed = _keys.RemoveAll(dropped.Contains);
        _members.ExceptWith(dropped);
        if (removed > 0) Publish();
    }

    /// <summary>
    /// Deselects every key and emits the empty <see cref="Items"/> when any key was selected. After
    /// <see cref="Dispose"/> it does nothing.
    /// </summary>
    public void Clear() => Run("Clear()", 0, static (self, _) =>
    {
        if (self._disposed || self._keys.Count == 0) return;
        self._keys.Clear();
        self._members.Clear();
        self.Publish();
    });

    /// <summary>
    /// Empties the set without emitting and completes <see cref="Changed"/>. Every step runs, and the
    /// first failure of a completion subscriber is rethrown. A second call does nothing.
    /// </summary>
    public void Dispose() => Run("Dispose()", 0, static (self, _) => self.DisposeCore());

    private void DisposeCore()
    {
        if (_disposed) return;
        _disposed = true;
        var emptied = _keys.Count > 0;
        _keys.Clear();
        _members.Clear();
        if (ReactiveGraph.NativeTracking)
        {
            if (emptied) NativeNodes.Commit(this, nameof(Items));
            NativeNodes.Drop(this);
        }
        _pending.Clear();

        // A throwing step must not skip a later one, so every step runs and the first failure
        // is rethrown.
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, _changes.OnCompleted);
        firstError ??= _changed.TakeCompletionFailure();
        FirstFailure.Capture(ref firstError, _changes.Dispose);
        firstError?.Throw();
    }

    // Emits the new Items for one effective operation. The value is a snapshot taken now, so a
    // value queued behind a re-entrant change still shows the state of its own operation.
    // A re-entrant change commits its native node here too, before its value waits.
    private void Publish()
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, nameof(Items));
        Emit(_keys.ToArray())?.Throw();
    }

    // Delivers value after the changes already being delivered. A subscriber that changes the set
    // re-entrantly queues its change behind this one. A throwing subscriber does not drop later
    // changes. The first failure is returned once the queue is drained, and the call that caused
    // the change rethrows it.
    private ExceptionDispatchInfo? Emit(IReadOnlyList<TKey> value)
    {
        _pending.Enqueue(value);
        if (_emitting) return null;
        _emitting = true;
        ExceptionDispatchInfo? firstError = null;
        try
        {
            while (_pending.Count > 0 && !_disposed)
            {
                var next = _pending.Dequeue();
                FirstFailure.Capture(ref firstError, () => _changes.OnNext(next));
                firstError ??= _changed.TakeNextFailure();
            }
        }
        finally
        {
            _emitting = false;
            if (_disposed) _pending.Clear();
        }

        return firstError;
    }
}
