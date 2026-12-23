using System.Collections;
using System.Collections.ObjectModel;
using System.Collections.Specialized;
using System.ComponentModel;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Collections;

/// <summary>
/// An <see cref="ObservableCollection{T}"/> that optionally publishes
/// <see cref="CollectionChangedMessage{T}"/> events to an <see cref="IMessageHub"/>
/// in addition to the standard local <see cref="ObservableCollection{T}.CollectionChanged"/> event.
///
/// When no hub is injected the class behaves exactly like a plain
/// <see cref="ObservableCollection{T}"/> — no errors, no overhead.
/// Ownership stays with the caller: removing, replacing, or clearing an item
/// does not call <c>Dispose</c> or any VM lifecycle method on that item.
///
/// See spec/21-collections.md §2, ADR-0024, and ADR-0096.
/// </summary>
/// <typeparam name="T">Element type.</typeparam>
public class ServicedObservableCollection<T> : ObservableCollection<T>, IObservableMembershipSource<T>,
    IList<T>, IReadOnlyList<T>, INativeNodeSource
{
    private readonly IMessageHub? _hub;

    // Each entry of a local handler is kept here with a wrapper that records
    // its failure, so a throwing entry does not stop the later ones (spec/03
    // §3.6, ADR-0191). OnCollectionChanged invokes the wrappers itself, never
    // through the base event, so ObservableCollection's reentrancy block never
    // applies and a handler may mutate the collection (spec/21 §2.13,
    // ADR-0214, #1343). The lock guards the list against a concurrent add and
    // remove.
    private readonly List<(Delegate Handler, NotifyCollectionChangedEventHandler Wrapper)> _localHandlers = [];
    private ExceptionDispatchInfo? _deliveryFailure;

    // PropertyChanged handlers. ObservableCollection raises Count and Item[]
    // before OnCollectionChanged, so during a mutation their first failure
    // waits here until OnCollectionChanged has raised CollectionChanged and
    // sent the hub message (#1430). Outside a mutation, such as a subclass
    // raising its own property, OnPropertyChanged rethrows at once.
    private PropertyChangedEventHandler? _propertyChanged;
    private ExceptionDispatchInfo? _propertyFailure;
    private int _mutationDepth;

    /// <summary>
    /// Initializes a new instance, optionally wiring it to <paramref name="hub"/>.
    /// </summary>
    /// <param name="hub">Optional hub. Pass <c>null</c> for standalone (no publication) mode.</param>
    public ServicedObservableCollection(IMessageHub? hub = null)
    {
        _hub = hub;
    }

    /// <inheritdoc/>
    /// <remarks>
    /// Every handler receives each change once, even when an earlier handler
    /// throws. The mutation then rethrows the first failure after the hub send
    /// (spec/03 §3.6, ADR-0171, ADR-0191). The event keeps its own handler
    /// list, so the base <see cref="ObservableCollection{T}"/> never blocks
    /// reentrancy. A <see cref="CollectionChanged"/> handler may mutate the
    /// collection while other handlers are attached; the nested mutation
    /// completes its own local and hub delivery first (spec/21 §2.13,
    /// ADR-0214, #1343).
    /// </remarks>
    public override event NotifyCollectionChangedEventHandler? CollectionChanged
    {
        add
        {
            if (value is null) return;
            lock (_localHandlers)
            {
                foreach (Delegate entry in value.GetInvocationList())
                {
                    var handler = (NotifyCollectionChangedEventHandler)entry;
                    NotifyCollectionChangedEventHandler wrapper = (sender, args) =>
                    {
                        try { handler(sender, args); }
                        catch (Exception error) { _deliveryFailure ??= ExceptionDispatchInfo.Capture(error); }
                    };
                    _localHandlers.Add((entry, wrapper));
                }
            }
        }
        remove
        {
            if (value is null) return;
            // Standard event semantics: remove the last run of entries that
            // equals the invocation list of value, if there is one.
            Delegate[] entries = value.GetInvocationList();
            lock (_localHandlers)
            {
                for (int start = _localHandlers.Count - entries.Length; start >= 0; start--)
                {
                    if (!RunMatches(start, entries)) continue;
                    _localHandlers.RemoveRange(start, entries.Length);
                    return;
                }
            }
        }
    }

    /// <inheritdoc/>
    /// <remarks>
    /// Every handler receives each change once, even when an earlier handler
    /// throws. A throwing handler skips neither <see cref="CollectionChanged"/>
    /// nor the hub message of the mutation; the mutation rethrows the first
    /// failure after the hub send (#1430).
    /// </remarks>
    protected override event PropertyChangedEventHandler? PropertyChanged
    {
        add
        {
            lock (_localHandlers) _propertyChanged += value;
        }
        remove
        {
            lock (_localHandlers) _propertyChanged -= value;
        }
    }

    /// <inheritdoc/>
    /// <remarks>
    /// Every handler runs even when an earlier handler throws. Outside a
    /// mutation the first failure is rethrown when the handlers have run.
    /// During a mutation it is rethrown by the mutation after the hub send.
    /// </remarks>
    protected override void OnPropertyChanged(PropertyChangedEventArgs e)
    {
        // A mutation is refused inside an evaluation frame, so a raise there is a
        // subclass's own and commits nothing (R16.7).
        if (ReactiveGraph.NativeTracking && _mutationDepth > 0 && CanChangeItemsItself && !ReactiveGraph.InEvaluation &&
            e.PropertyName is nameof(Count) or "Item[]")
            CommitContents();
        ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Call, (Self: this, Args: e),
            static s => s.Self.RaisePropertyChanged(s.Args));
    }

    private void RaisePropertyChanged(PropertyChangedEventArgs e)
    {
        PropertyChangedEventHandler? handler;
        lock (_localHandlers) handler = _propertyChanged;
        if (_mutationDepth == 0)
        {
            FanOut.Raise(handler, h => h(this, e))?.Throw();
            return;
        }

        // A nested mutation from a handler keeps its own failure: the outer
        // failure is set aside while the handlers run.
        ExceptionDispatchInfo? outerFailure = _propertyFailure;
        _propertyFailure = null;
        ExceptionDispatchInfo? failure = FanOut.Raise(handler, h => h(this, e));
        _propertyFailure = outerFailure ?? failure;
    }

    // ── Native node (R15.1) ─────────────────────────────────────────────────
    // The contents are one native node of registered reactive state. Collection<T>
    // declares Count, the indexer and GetEnumerator() non-virtual, and a `new`
    // member would be public API, so only the interface implementations below
    // record a read. Snapshot() and LINQ read through them. A read through the
    // concrete type or a base class is not tracked (#2168).

    private protected void TrackContents()
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Track(this, nameof(Count));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(Count) or "Item[]")) return false;
        TrackContents();
        return true;
    }

    int ICollection<T>.Count => TrackedCount;

    int IReadOnlyCollection<T>.Count => TrackedCount;

    private int TrackedCount
    {
        get
        {
            TrackContents();
            return Count;
        }
    }

    T IList<T>.this[int index]
    {
        get => TrackedItem(index);
        set => this[index] = value;
    }

    T IReadOnlyList<T>.this[int index] => TrackedItem(index);

    private T TrackedItem(int index)
    {
        TrackContents();
        return this[index];
    }

    bool ICollection<T>.Contains(T item)
    {
        TrackContents();
        return Contains(item);
    }

    void ICollection<T>.CopyTo(T[] array, int arrayIndex)
    {
        TrackContents();
        CopyTo(array, arrayIndex);
    }

    int IList<T>.IndexOf(T item)
    {
        TrackContents();
        return IndexOf(item);
    }

    IEnumerator<T> IEnumerable<T>.GetEnumerator() => TrackedEnumerator();

    IEnumerator IEnumerable.GetEnumerator() => TrackedEnumerator();

    private IEnumerator<T> TrackedEnumerator()
    {
        TrackContents();
        return GetEnumerator();
    }

    // R15.2: the publication points of the contents. In this class and the keyed
    // one only a mutation changes the items, so it commits once, right where the
    // change is stored. A subclass can also change Items itself, in an override
    // or a handler of any raise, and can keep raises back. So its contents commit
    // where they are raised: at each Count and Item[] raise of a mutation and at
    // each CollectionChanged, which is one write. A repeated commit evaluates a
    // dependent again only when an observer read it, or wrote state, in between;
    // after such a write, a dependent whose value is new each time is announced again.
    // The Count and Item[] raises that a subclass makes outside a mutation commit
    // nothing: its CollectionChanged publishes the change once.
    private protected virtual bool CanChangeItemsItself => GetType() != typeof(ServicedObservableCollection<T>);

    private void CommitContents() => NativeNodes.Commit(this, nameof(Count));

    // Closes one mutation. When the outermost mutation ends, a held-back
    // PropertyChanged failure that no OnCollectionChanged rethrew is returned.
    private ExceptionDispatchInfo? EndMutation()
    {
        if (--_mutationDepth > 0) return null;
        ExceptionDispatchInfo? leftover = _propertyFailure;
        _propertyFailure = null;
        return leftover;
    }

    // Runs one mutation as one library operation: with an operation name it is
    // refused inside an evaluation frame before anything changes (R5.7), and it
    // settles once, after the local events and the hub message (R15.2).
    private void Mutate<TState>(string? operation, TState state, Action<ServicedObservableCollection<T>, TState> body)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication,
            (Self: this, State: state, Body: body), static s => s.Self.RunMutation(s.State, s.Body));

    // Runs one mutation as one scope (#1430, COL-072). The scope counts the
    // mutation, runs the body and closes it in finally. A held PropertyChanged
    // failure is rethrown only after a normal exit, so a body that throws keeps
    // its own exception. The body is a static lambda that gets the collection and
    // a state value, so a mutation allocates no closure.
    private void RunMutation<TState>(TState state, Action<ServicedObservableCollection<T>, TState> body)
    {
        // The commit only marks, and no user code runs between it and the change.
        if (ReactiveGraph.NativeTracking && !CanChangeItemsItself) CommitContents();
        _mutationDepth++;
        ExceptionDispatchInfo? leftover;
        try
        {
            body(this, state);
        }
        finally
        {
            leftover = EndMutation();
        }
        leftover?.Throw();
    }

    // Raises Count, Item[] and one Reset as one mutation (ReplaceAll).
    private protected void RaiseResetNotifications() =>
        Mutate(null, 0, static (self, _) =>
        {
            self.OnPropertyChanged(new PropertyChangedEventArgs(nameof(Count)));
            self.OnPropertyChanged(new PropertyChangedEventArgs("Item[]"));
            self.OnCollectionChanged(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
        });

    private bool RunMatches(int start, Delegate[] entries)
    {
        for (int i = 0; i < entries.Length; i++)
            if (!_localHandlers[start + i].Handler.Equals(entries[i])) return false;
        return true;
    }

    /// <inheritdoc/>
    public IReadOnlyList<T> Snapshot() => this.ToArray();

    /// <inheritdoc/>
    public IDisposable SubscribeMembership(Action callback) =>
        MembershipSubscription.Subscribe(this, callback);

    /// <summary>Replaces the item at <paramref name="index"/>.</summary>
    /// <param name="index">Zero-based index of the item to replace.</param>
    /// <param name="item">Replacement item.</param>
    public void Replace(int index, T item) => this[index] = item;

    /// <summary>
    /// Replaces all items from a materialized snapshot and emits one Reset.
    /// Empty-to-empty is a no-op.
    /// </summary>
    /// <param name="items">Items that will form the complete new contents.</param>
    public virtual void ReplaceAll(IEnumerable<T> items)
    {
        ThrowHelper.ThrowIfNull(items, nameof(items));
        ReactiveGraph.LibraryOperation("ReplaceAll()", LibraryOperationKind.Publication, (Self: this, Items: items),
            static s => s.Self.ReplaceContents(s.Items));
    }

    private void ReplaceContents(IEnumerable<T> items)
    {
        T[] snapshot = items.ToArray();
        if (Count == 0 && snapshot.Length == 0) return;

        Items.Clear();
        foreach (T item in snapshot) Items.Add(item);

        RaiseResetNotifications();
    }

    /// <inheritdoc/>
    protected override void InsertItem(int index, T item) =>
        Mutate("InsertItem()", (Index: index, Item: item), static (self, s) => self.BaseInsertItem(s.Index, s.Item));

    /// <inheritdoc/>
    protected override void RemoveItem(int index) =>
        Mutate("RemoveItem()", index, static (self, i) => self.BaseRemoveItem(i));

    /// <inheritdoc/>
    protected override void SetItem(int index, T item) =>
        Mutate("SetItem()", (Index: index, Item: item), static (self, s) => self.BaseSetItem(s.Index, s.Item));

    /// <inheritdoc/>
    protected override void ClearItems()
    {
        ReactiveGraph.RefuseInFrame("ClearItems()");
        if (Count == 0) return;
        Mutate(null, 0, static (self, _) => self.BaseClearItems());
    }

    /// <inheritdoc/>
    protected override void MoveItem(int oldIndex, int newIndex)
    {
        ReactiveGraph.RefuseInFrame("MoveItem()");
        if ((uint)oldIndex >= (uint)Count)
            throw new ArgumentOutOfRangeException(nameof(oldIndex));
        if ((uint)newIndex >= (uint)Count)
            throw new ArgumentOutOfRangeException(nameof(newIndex));
        if (oldIndex == newIndex) return;

        Mutate(null, (OldIndex: oldIndex, NewIndex: newIndex),
            static (self, s) => self.BaseMoveItem(s.OldIndex, s.NewIndex));
    }

    // The base calls that a static mutation body reaches through a forwarder.
    private void BaseInsertItem(int index, T item) => base.InsertItem(index, item);

    private void BaseRemoveItem(int index) => base.RemoveItem(index);

    private void BaseSetItem(int index, T item) => base.SetItem(index, item);

    private void BaseClearItems() => base.ClearItems();

    private void BaseMoveItem(int oldIndex, int newIndex) => base.MoveItem(oldIndex, newIndex);

    /// <inheritdoc/>
    protected override void OnCollectionChanged(NotifyCollectionChangedEventArgs e)
    {
        if (ReactiveGraph.NativeTracking && CanChangeItemsItself) PublishChange(e);
        else DeliverCollectionChanged(e);
    }

    // The CollectionChanged raise of a subclass as one publication of the
    // contents. Inside an evaluation frame it commits nothing and is reported
    // (R16.7).
    private void PublishChange(NotifyCollectionChangedEventArgs e)
    {
        if (ReactiveGraph.InEvaluation)
        {
            ReactiveGraph.DiscardStreamFed(new ReactiveWriteException(
                $"A change of a {ReactiveRegistration.ClassNameOf(this)} inside an evaluation frame commits no native node"));
            DeliverCollectionChanged(e);
            return;
        }
        ReactiveGraph.RunOperation(null, LibraryOperationKind.Publication, (Self: this, Args: e), static s =>
        {
            s.Self.CommitContents();
            s.Self.DeliverCollectionChanged(s.Args);
        });
    }

    private void DeliverCollectionChanged(NotifyCollectionChangedEventArgs e)
    {
        // 1. Raise the standard local event first. A throwing local handler
        //    stops neither the later handlers nor the hub message for the
        //    committed change: send it, then rethrow the first failure
        //    (spec/01 §1.4, spec/03 §3.6, ADR-0171, ADR-0191). A nested
        //    delivery keeps its own first failure. The handlers are invoked
        //    here, not through base.OnCollectionChanged, so no reentrancy
        //    block applies (ADR-0214).
        //    A PropertyChanged failure of this mutation came first, so it
        //    takes precedence.
        ExceptionDispatchInfo? propertyFailure = _propertyFailure;
        _propertyFailure = null;
        ExceptionDispatchInfo? outerFailure = _deliveryFailure;
        _deliveryFailure = null;
        NotifyCollectionChangedEventHandler[] wrappers;
        lock (_localHandlers)
        {
            wrappers = new NotifyCollectionChangedEventHandler[_localHandlers.Count];
            for (int i = 0; i < wrappers.Length; i++) wrappers[i] = _localHandlers[i].Wrapper;
        }
        foreach (NotifyCollectionChangedEventHandler wrapper in wrappers) wrapper(this, e);
        ExceptionDispatchInfo? firstFailure = propertyFailure ?? _deliveryFailure;
        _deliveryFailure = outerFailure;

        // 2. Publish to hub (if present).
        if (_hub is not null)
        {
            // R9.8: the collection is the producer.
            if (ReactiveGraph.NativeTracking) ReactiveGraph.FlushProducer(this);
            FirstFailure.Capture(
                ref firstFailure,
                (Owner: this, Hub: _hub, Args: e),
                static state => state.Hub.Send(CollectionChangedMessage<T>.From(state.Owner, state.Args)));
        }
        firstFailure?.Throw();
    }
}
