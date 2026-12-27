using System.Collections;
using System.Collections.Specialized;
using System.Diagnostics.CodeAnalysis;
using VMx.Components;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Composites;

/// <summary>Cursor behavior when the current item is filtered out.</summary>
public enum FilteredCursorPolicy
{
    /// <summary>Move current to the first visible item, or null when none are visible.</summary>
    SnapToFirst,

    /// <summary>Clear current to null.</summary>
    Clear,

    /// <summary>Deprecated alias of <see cref="Clear"/>; same behavior.</summary>
    [Obsolete("Behaves exactly like Clear; use FilteredCursorPolicy.Clear (ADR-0443).")]
    PreserveIfVisible,
}

/// <summary>
/// Maintains a filtered visible projection over a source composite. The view
/// enumerates as its <see cref="Visible"/> sequence and is an observed paging
/// source: after each projection recompute it raises one
/// <see cref="NotifyCollectionChangedAction.Reset"/> (spec/06 §9, ADR-0305).
/// </summary>
[SuppressMessage("Naming", "CA1710", Justification = "The public name FilteredCompositeVM is fixed by spec/06 §9 and ADR-0070; the collection interface is the paging-source contract (ADR-0305).")]
public class FilteredCompositeVM<VM> : IReadOnlyCollection<VM>, INotifyCollectionChanged, IDisposable, INativeNodeSource
    where VM : class, IComponentVM
{
    private readonly Func<VM, bool> _defaultPredicate;
    private readonly FilteredCursorPolicy _cursorPolicy;
    private readonly List<VM> _visible = [];
    private Func<VM, bool> _predicate;
    private IComparer<VM>? _comparer;
    private VM? _current;
    private bool _disposed;

    /// <summary>
    /// Create a filtered projection. An optional <paramref name="comparer"/>
    /// orders the visible items; equal items keep source order (ADR-0306).
    /// </summary>
    public FilteredCompositeVM(
        CompositeVMBase<VM> source,
        Func<VM, bool>? predicate = null,
        FilteredCursorPolicy cursorPolicy = FilteredCursorPolicy.SnapToFirst,
        IComparer<VM>? comparer = null)
        : this(source, predicate, cursorPolicy, deferInitialRecompute: true)
    {
        _comparer = comparer;
        InitialRecompute();
    }

    /// <summary>Constructor variant used by subclasses that need to initialize first.</summary>
    protected FilteredCompositeVM(
        CompositeVMBase<VM> source,
        Func<VM, bool>? predicate,
        FilteredCursorPolicy cursorPolicy,
        bool deferInitialRecompute)
    {
        Source = source ?? throw new ArgumentNullException(nameof(source));
        _defaultPredicate = _ => true;
        _predicate = predicate ?? _defaultPredicate;
        _cursorPolicy = cursorPolicy;
        Source.CollectionChanged += OnSourceCollectionChanged;
        if (!deferInitialRecompute) InitialRecompute();
    }

    /// <summary>
    /// Runs the first recompute. When it throws, the projection detaches from
    /// the source before the failure propagates, so the unreachable filter
    /// never runs again (#1324).
    /// </summary>
    private protected void InitialRecompute()
    {
        try { Recompute(); }
        catch
        {
            Dispose();
            throw;
        }
    }

    /// <summary>The source composite.</summary>
    protected CompositeVMBase<VM> Source { get; }

    /// <summary>The comparer that orders the visible items, or null for source order.</summary>
    protected IComparer<VM>? Comparer => _comparer;

    // Visible and Current are native nodes of registered reactive state
    // (R15.1). The counts and the enumeration read the node of Visible. A
    // recompute commits them after it stored the projection, and a cursor
    // change after it stored Current, before any handler runs (R15.2).

    private void TrackNative(string name)
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, name);
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(Visible) or nameof(VisibleCount) or nameof(Current))) return false;
        TrackNative(name == nameof(Current) ? nameof(Current) : nameof(Visible));
        return true;
    }

    /// <summary>The visible projection snapshot.</summary>
    public IReadOnlyList<VM> Visible
    {
        get
        {
            TrackNative(nameof(Visible));
            return _visible.ToArray();
        }
    }

    /// <summary>Number of visible items.</summary>
    public int VisibleCount
    {
        get
        {
            TrackNative(nameof(Visible));
            return _visible.Count;
        }
    }

    /// <summary>Current item in the visible domain.</summary>
    public VM? Current
    {
        get
        {
            TrackNative(nameof(Current));
            return _current;
        }
        set => SetCurrent(value);
    }

    /// <summary>
    /// When true, next on the last visible item selects the first, and previous
    /// on the first selects the last. When false, both moves clamp at the ends.
    /// Setting it never changes <see cref="Current"/> and never raises
    /// <see cref="Changed"/> (spec/06 §9, ADR-0333).
    /// </summary>
    public bool Wrap { get; set; }

    /// <summary>Fires whenever projection or current state changes.</summary>
    public event EventHandler? Changed;

    /// <summary>
    /// Fires one <see cref="NotifyCollectionChangedAction.Reset"/> after each
    /// projection recompute, after <see cref="Current"/> is reconciled and
    /// before <see cref="Changed"/>. A change of <see cref="Current"/> alone
    /// fires nothing here, and nothing fires after <see cref="Dispose"/>.
    /// </summary>
    public event NotifyCollectionChangedEventHandler? CollectionChanged;

    /// <summary>Enumerates the visible projection in view order.</summary>
    public IEnumerator<VM> GetEnumerator() => Visible.GetEnumerator();

    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();

    int IReadOnlyCollection<VM>.Count => VisibleCount;

    // Each projection or cursor change is one library publication while native
    // tracking is on (R5.7, R15.2): refused inside an evaluation frame before
    // it changes anything (R16.7), and run untracked.

    /// <summary>Replace the predicate and recompute the projection.</summary>
    public void SetPredicate(Func<VM, bool> predicate)
        => ReactiveGraph.LibraryOperation("SetPredicate()", LibraryOperationKind.Publication,
            (Self: this, Predicate: predicate), static s => s.Self.ApplyPredicate(s.Predicate));

    private void ApplyPredicate(Func<VM, bool> predicate)
    {
        ThrowHelper.ThrowIfNull(predicate, nameof(predicate));
        // A disposed projection stays frozen (disposal contract, DISP-006).
        if (_disposed) return;
        // Compute with the new predicate first: a throwing predicate leaves the
        // previous predicate, projection, and current in place.
        var previous = _predicate;
        _predicate = predicate;
        IReadOnlyList<VM> next;
        try
        {
            next = OrderedVisible();
        }
        catch
        {
            _predicate = previous;
            throw;
        }
        Commit(next);
    }

    /// <summary>
    /// Run the current predicate again over the current source children and
    /// reconcile current by the cursor policy, as a predicate change does. Use it
    /// when the predicate reads state outside the source. Raises one
    /// <see cref="Changed"/>; a throwing predicate changes nothing. A disposed
    /// projection changes nothing and raises nothing (spec/06 §9).
    /// </summary>
    public void Refresh() => ReactiveGraph.LibraryOperation("Refresh()", LibraryOperationKind.Publication,
            this, static self => self.Recompute());

    /// <summary>
    /// Replace the comparer that orders the visible items and recompute the
    /// projection. Pass null to restore source order. Equal items keep source
    /// order; a scored view orders by descending score first (ADR-0306).
    /// </summary>
    public void SetComparer(IComparer<VM>? comparer)
        => ReactiveGraph.LibraryOperation("SetComparer()", LibraryOperationKind.Publication,
            (Self: this, Comparer: comparer), static s => s.Self.ApplyComparer(s.Comparer));

    private void ApplyComparer(IComparer<VM>? comparer)
    {
        // A disposed projection stays frozen (disposal contract, DISP-006).
        if (_disposed) return;
        // Compute with the new comparer first: a throwing comparer leaves the
        // previous comparer, projection, and current in place.
        var previous = _comparer;
        _comparer = comparer;
        IReadOnlyList<VM> next;
        try
        {
            next = OrderedVisible();
        }
        catch
        {
            _comparer = previous;
            throw;
        }
        Commit(next);
    }

    /// <summary>Set current to null or a currently visible item.</summary>
    public void SetCurrent(VM? item)
        => ReactiveGraph.LibraryOperation("SetCurrent()", LibraryOperationKind.Publication,
            (Self: this, Item: item), static s => s.Self.ApplyCurrent(s.Item));

    private void ApplyCurrent(VM? item)
    {
        if (_disposed) return;
        if (item is not null && VisibleIndexOf(item) < 0)
            throw new InvalidOperationException("Current must be null or a visible item.");
        if (ReferenceEquals(_current, item)) return;
        _current = item;
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, nameof(Current));
        // Every Changed handler runs; then the first failure is rethrown (spec/03 §3.6, #2784).
        FanOut.Raise(Changed, handler => handler(this, EventArgs.Empty))?.Throw();
    }

    /// <summary>
    /// Move to the next visible item. Without <see cref="Wrap"/> it clamps at the
    /// last item; with it, the last item moves to the first.
    /// </summary>
    public void MoveToNextVisible() => ReactiveGraph.LibraryOperation("MoveToNextVisible()", LibraryOperationKind.Publication,
            this, static self => self.StepToNextVisible());

    private void StepToNextVisible()
    {
        if (_disposed) return;
        if (_visible.Count == 0)
        {
            SetCurrent(null);
            return;
        }
        if (_current is null)
        {
            SetCurrent(_visible[0]);
            return;
        }
        var index = VisibleIndexOf(_current);
        if (index < 0)
        {
            SetCurrent(_visible[0]);
            return;
        }
        SetCurrent(_visible[index == _visible.Count - 1 ? (Wrap ? 0 : index) : index + 1]);
    }

    /// <summary>
    /// Move to the previous visible item. Without <see cref="Wrap"/> it clamps at
    /// the first item; with it, the first item moves to the last.
    /// </summary>
    public void MoveToPreviousVisible()
        => ReactiveGraph.LibraryOperation("MoveToPreviousVisible()", LibraryOperationKind.Publication,
            this, static self => self.StepToPreviousVisible());

    private void StepToPreviousVisible()
    {
        if (_disposed) return;
        if (_visible.Count == 0)
        {
            SetCurrent(null);
            return;
        }
        if (_current is null)
        {
            SetCurrent(_visible[0]);
            return;
        }
        var index = VisibleIndexOf(_current);
        if (index < 0)
        {
            SetCurrent(_visible[0]);
            return;
        }
        SetCurrent(_visible[index == 0 ? (Wrap ? _visible.Count - 1 : 0) : index - 1]);
    }

    /// <summary>Move to the first visible item, or to null when none is visible.</summary>
    public void MoveToFirstVisible()
    {
        if (_disposed) return;
        SetCurrent(_visible.Count == 0 ? null : _visible[0]);
    }

    /// <summary>Move to the last visible item, or to null when none is visible.</summary>
    public void MoveToLastVisible()
    {
        if (_disposed) return;
        SetCurrent(_visible.Count == 0 ? null : _visible[_visible.Count - 1]);
    }

    /// <summary>Computes the ordered visible projection.</summary>
    protected virtual IReadOnlyList<VM> OrderedVisible()
    {
        var filtered = Source.Where(_predicate);
        // LINQ OrderBy is stable, so equal items keep source order (ADR-0306).
        return _comparer is null
            ? filtered.ToArray()
            : filtered.OrderBy(vm => vm, _comparer).ToArray();
    }

    /// <summary>Recompute projection and reconcile current.</summary>
    protected void Recompute()
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Publication, this, static self =>
        {
            if (!self._disposed) self.Commit(self.OrderedVisible());
        });

    // Installs a computed projection and reconciles current. Computing happens
    // before this call, so a throwing predicate changes nothing.
    private void Commit(IReadOnlyList<VM> next)
    {
        var previous = _current;
        _visible.Clear();
        _visible.AddRange(next);
        if (_current is not null && VisibleIndexOf(_current) < 0)
        {
            _current = _cursorPolicy == FilteredCursorPolicy.SnapToFirst
                ? _visible.FirstOrDefault()
                : null;
        }
        else if (_current is null && _cursorPolicy == FilteredCursorPolicy.SnapToFirst)
        {
            _current = _visible.FirstOrDefault();
        }
        if (ReactiveGraph.NativeTracking)
        {
            NativeNodes.Commit(this, nameof(Visible));
            if (!ReferenceEquals(_current, previous)) NativeNodes.Commit(this, nameof(Current));
        }
        // Every Reset handler and then every Changed handler runs, even after one throws; the
        // first failure is rethrown after both steps (spec/06 §9, spec/03 §3.6, #2784). A Reset
        // handler can dispose the view, so Changed is skipped then.
        var resetError = FanOut.Raise(CollectionChanged,
            handler => handler(this, new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset)));
        var changedError = _disposed ? null : FanOut.Raise(Changed, handler => handler(this, EventArgs.Empty));
        (resetError ?? changedError)?.Throw();
    }

    private int VisibleIndexOf(VM item) =>
        _visible.FindIndex(candidate => ReferenceEquals(candidate, item));

    // The source causes this recompute, so a failure of its drain does not reach the source.
    private void OnSourceCollectionChanged(object? sender, NotifyCollectionChangedEventArgs e)
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Publication, this,
            static self => self.Recompute(), streamFed: true);

    /// <inheritdoc/>
    public void Dispose()
    {
        ReactiveGraph.RefuseInFrame("Dispose()");
        if (_disposed) return;
        _disposed = true;
        Source.CollectionChanged -= OnSourceCollectionChanged;
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
    }
}
