using System.Runtime.ExceptionServices;

namespace VMx.Reactive;

/// <summary>The kinds of graph node (proposal §2).</summary>
internal enum ReactiveNodeKind
{
    /// <summary>Public state that a view-model registers (R3.1).</summary>
    State,

    /// <summary>Private state of a view-model (R3.11).</summary>
    Signal,

    /// <summary>A public derived value that a view-model registers (R3.2).</summary>
    Computed,

    /// <summary>A private derived value, evaluated lazily (R3.11).</summary>
    Memo,

    /// <summary>A version counter for a name of a source that is not a node (R15.3).</summary>
    Announcement,

    /// <summary>The version counter of a computed or a memo, which an invalidation bumps (R3.10, R6.1).</summary>
    Invalidation,

    /// <summary>A version counter of a VMx library property, which each commit bumps (R15.1).</summary>
    Native,
}

/// <summary>The marks of a derived node (R6.3).</summary>
internal enum ReactiveColor
{
    /// <summary>Up to date.</summary>
    Clean,

    /// <summary>A transitive dependency changed: the derived dependencies are checked first.</summary>
    Check,

    /// <summary>A direct dependency changed: the node is evaluated again.</summary>
    Dirty,
}

/// <summary>
/// A reactive value with an equality and a version (proposal §2). The graph
/// bookkeeping lives here; the typed value lives in the subclasses.
/// </summary>
internal abstract class ReactiveNode
{
    private string? _label;

    private protected ReactiveNode(ReactiveNodeKind kind, INodeOwner? owner, string name)
    {
        Kind = kind;
        Owner = owner;
        Name = name;
        Index = ReactiveGraph.NextIndex();
    }

    /// <summary>The kind of node.</summary>
    internal ReactiveNodeKind Kind { get; }

    /// <summary>The owner, or null for a node that no view-model owns.</summary>
    internal INodeOwner? Owner { get; }

    /// <summary>The registered name.</summary>
    internal string Name { get; }

    /// <summary>The process-wide creation order (R3.5).</summary>
    internal long Index { get; }

    /// <summary>0 for a source; one more than the highest dependency for a derived node (R6.8).</summary>
    internal int Height { get; set; }

    /// <summary>
    /// Grows by one whenever the value or the error state changes (R6.3). A
    /// frame compares it with the version it read (R9.2).
    /// </summary>
    internal long Version { get; set; }

    /// <summary>The derived nodes and frames that read the node (R5.1).</summary>
    internal HashSet<IReactiveConsumer> Observers { get; } = new(ReferenceComparer.Instance);

    /// <summary>Announces the node; set for published nodes (state and computed) only (R8.3).</summary>
    internal Action? Publish { get; set; }

    /// <summary>
    /// The error of a derived node in error state (R16.1), captured once where
    /// it was thrown, so each rethrow restores that stack trace instead of
    /// adding to it; null otherwise.
    /// </summary>
    internal ExceptionDispatchInfo? ErrorInfo { get; set; }

    /// <summary>The error of a derived node in error state (R16.1); null otherwise.</summary>
    internal Exception? Error => ErrorInfo?.SourceException;

    /// <summary><c>&lt;Class&gt;(&lt;vm name&gt;).&lt;name&gt;</c>: the announcement's name in diagnostics (R9.6).</summary>
    internal string Label => _label ??= Owner is null ? Name : $"{Owner.Label}.{Name}";

    /// <summary>True for a library value whose reference never changes: a probe does not count a read of it (R15.1, R19.2).</summary>
    internal bool IsImmutable { get; init; }

    /// <summary>True once the graph release of the owner removed the node's edges (R17.1): no frame records it again.</summary>
    internal bool Released { get; set; }

    /// <summary>True once the owner has published Disposed (R5.6, R6.2).</summary>
    internal bool OwnerDisposing => Owner is { Disposing: true };

    /// <summary>True when the node has an outcome, a value or an error, to compare with (R6.5).</summary>
    internal virtual bool HasOutcome => true;

    // ── The settled outcome of the open epoch (R6.5) ─────────────────────────

    /// <summary>The epoch whose settled outcome the snapshot holds.</summary>
    internal long SnapshotEpoch { get; set; }

    /// <summary>The version when the epoch first touched the node.</summary>
    internal long SnapshotVersion { get; set; }

    /// <summary>The error when the epoch first touched the node.</summary>
    internal Exception? SnapshotError { get; set; }

    /// <summary>True when the node had an outcome when the epoch first touched it.</summary>
    internal bool SnapshotEvaluated { get; set; }

    /// <summary>The epoch of the last change that an equality found.</summary>
    internal long ComparedEpoch { get; set; }

    /// <summary>
    /// The version before the last change that an equality found: the change
    /// from it to the next version needs no second comparison (R6.5).
    /// </summary>
    internal long ComparedFrom { get; set; }

    /// <summary>Keeps the current value as the settled value.</summary>
    internal virtual void KeepSnapshotValue()
    {
    }

    /// <summary>Releases the settled value at the end of a settle.</summary>
    internal virtual void ReleaseSnapshotValue()
    {
    }

    /// <summary>
    /// True when the settled value equals the current value by the node's
    /// equality. A version node has no value: each bump is a change.
    /// </summary>
    internal virtual bool SnapshotValueEqualsValue() => false;
}

/// <summary>A state or a signal: a source node with a value and an equality (R3.1, R3.11).</summary>
/// <typeparam name="T">The value type.</typeparam>
internal sealed class SourceNode<T> : ReactiveNode
{
    private readonly bool _direct;
    private T _value;
    private T _snapshot = default!;

    /// <summary>Creates the node. A null comparer is <see cref="EqualityComparer{T}.Default"/> (§4.7).</summary>
    internal SourceNode(
        ReactiveNodeKind kind, INodeOwner? owner, string name, T initial, IEqualityComparer<T>? comparer = null)
        : base(kind, owner, name)
    {
        Comparer = comparer ?? EqualityComparer<T>.Default;
        _direct = ReactiveEquality.RunsDirectly(Comparer);
        _value = initial;
    }

    /// <summary>The node's equality.</summary>
    internal IEqualityComparer<T> Comparer { get; }

    /// <summary>A tracked read (R5.1). A disposed owner's node records nothing (R5.6).</summary>
    internal T Read()
    {
        ReactiveGraph.ReadSource(this);
        return Peek();
    }

    /// <summary>An untracked read (R5.5).</summary>
    internal T Peek()
    {
        lock (ReactiveGraph.Gate) return _value;
    }

    /// <summary>One write of the node (R6.1); see <see cref="ReactiveGraph.Write{T}"/>.</summary>
    internal bool Write(T value) => ReactiveGraph.Write(this, value);

    /// <summary>True when <paramref name="value"/> equals the current value by the node's equality (R6.2, R6.10).</summary>
    internal bool ValueEquals(T value) => ReactiveGraph.CompareValues(Comparer, _direct, Peek(), value);

    /// <summary>Keeps <paramref name="value"/>, the value before a commit made without the drain, as the settled one (R18.2).</summary>
    internal void KeepSnapshot(T value) => _snapshot = value;

    /// <summary>Stores an accepted value (R6.3).</summary>
    internal void Store(T value) => _value = value;

    internal override void KeepSnapshotValue() => _snapshot = _value;

    internal override void ReleaseSnapshotValue() => _snapshot = default!;

    internal override bool SnapshotValueEqualsValue() => ReactiveGraph.CompareValues(Comparer, _direct, _snapshot, Peek());
}

/// <summary>
/// An announcement, an invalidation or a native node: a version counter with
/// no value of its own (R3.10, R15.1, R15.3). A bump is always accepted (R6.2).
/// </summary>
internal sealed class VersionNode : ReactiveNode
{
    /// <summary>Creates the node.</summary>
    internal VersionNode(ReactiveNodeKind kind, INodeOwner? owner, string name) : base(kind, owner, name)
    {
    }

    /// <summary>A tracked read (R5.1); returns the version.</summary>
    internal long Read()
    {
        ReactiveGraph.ReadSource(this);
        return Version;
    }
}

/// <summary>A computed or a memo: a node that is also a consumer of the nodes it reads.</summary>
internal abstract class DerivedNode : ReactiveNode, IReactiveConsumer
{
    private protected DerivedNode(ReactiveNodeKind kind, INodeOwner? owner, string name) : base(kind, owner, name)
    {
    }

    /// <summary>The nodes that the last evaluation read, in read order (R5.2).</summary>
    public IReadOnlyList<ReactiveNode> Sources { get; set; } = Array.Empty<ReactiveNode>();

    /// <summary>The node's mark (R6.3).</summary>
    internal ReactiveColor Color { get; set; } = ReactiveColor.Dirty;

    /// <summary>True once the node has an outcome, a value or an error (R6.5, R16.2).</summary>
    internal bool Evaluated { get; set; }

    private volatile int _evaluatingThread;

    /// <summary>True while this thread runs the node's function: a read of the node then closes a cycle (R16.8).</summary>
    internal bool Evaluating
    {
        get => _evaluatingThread == Environment.CurrentManagedThreadId;
        set => _evaluatingThread = value ? Environment.CurrentManagedThreadId : 0;
    }

    /// <summary>The marks that threads without the drain made (R18.2).</summary>
    internal int ForeignMarks { get; set; }

    /// <summary>The settle that last failed the node: a failed node is evaluated again at most once per settle (R3.9).</summary>
    internal long ErrorSettle { get; set; }

    /// <summary>A cycle closed through the node during its evaluation; the evaluation fails with it (R16.8).</summary>
    internal ReactiveCycleException? Cycle { get; set; }

    /// <summary>A published computed of an activated view-model (R6.4 i).</summary>
    internal bool EagerPublished { get; set; }

    /// <summary>The number of command and reaction frames that read the node (R6.4 ii, iii).</summary>
    internal int FrameObservers { get; set; }

    internal override bool HasOutcome => Evaluated;

    /// <inheritdoc/>
    public void DropSource(ReactiveNode node) => ReactiveGraph.RemoveSource(Sources, node);

    /// <summary>True while a staleness check of this node waits (R19.1).</summary>
    internal bool CheckPending { get; set; }

    /// <summary>
    /// True when the function, called in a probe frame, returns another value than
    /// the memoized one: another by the node's equality and also in structure
    /// (R19.1). False when the node has no memoized value or the function throws.
    /// </summary>
    internal abstract bool ChangedUntracked();

    /// <summary>
    /// Drops the function of a released node that has an outcome (R17.1). A node
    /// that was never evaluated keeps it, because its reads call it (R5.6).
    /// </summary>
    internal abstract void DropFunction();

    /// <summary>
    /// Runs the function in the node's evaluation frame and keeps its result as
    /// the next value. Returns the function's exception, or null.
    /// </summary>
    internal abstract Exception? Compute();

    /// <summary>True when the next value equals the current value by the node's equality.</summary>
    internal abstract bool NextEqualsValue();

    /// <summary>Makes the next value the current value.</summary>
    internal abstract void CommitNext();

    /// <summary>Releases the next value.</summary>
    internal abstract void DropNext();

    /// <summary>Calls the function directly, in the caller's frame, for the reads that it records (R3.10, R15.3).</summary>
    internal abstract void TrackDirectCall();

    /// <summary>Reads the node for the dependency that it records (R15.3).</summary>
    internal abstract void TrackRead();
}

/// <summary>A computed or a memo with its value (R3.2, R3.11).</summary>
/// <typeparam name="T">The value type.</typeparam>
internal sealed class DerivedNode<T> : DerivedNode
{
    private readonly bool _direct;
    private Func<T?, T>? _evaluate;
    private T _value = default!;
    private T _next = default!;
    private T _snapshot = default!;

    /// <summary>
    /// Creates the node. <paramref name="evaluate"/> receives the previous
    /// value, the default before the first evaluation (R3.11). A null comparer
    /// is <see cref="EqualityComparer{T}.Default"/> (§4.7).
    /// </summary>
    internal DerivedNode(
        ReactiveNodeKind kind, INodeOwner? owner, string name, Func<T?, T> evaluate, IEqualityComparer<T>? comparer = null)
        : base(kind, owner, name)
    {
        _evaluate = evaluate;
        Comparer = comparer ?? EqualityComparer<T>.Default;
        _direct = ReactiveEquality.RunsDirectly(Comparer);
    }

    /// <summary>The node's equality.</summary>
    internal IEqualityComparer<T> Comparer { get; }

    /// <summary>The last value, without bringing the node up to date.</summary>
    internal T Value => _value;

    /// <summary>
    /// A tracked read (R5.4): brings the node up to date, records the edge
    /// after the pull so the frame records the version it read (R9.2), and
    /// throws the node's error (R16.1).
    /// </summary>
    internal T Read() => Get(track: true);

    /// <summary>An untracked read (R5.5): brings the node up to date and records nothing.</summary>
    internal T Peek() => Get(track: false);

    private T Get(bool track)
    {
        // Another thread holds the drain: this one stores nothing (R18.4). A disposed view-model's node changes no more.
        if (!OwnerDisposing && !ReactiveGraph.TryEnterDrain()) return ReactiveGraph.ReadWithoutDrain(this, track);
        var held = ReactiveGraph.HoldsDrain && !OwnerDisposing;
        try
        {
            if (!ReactiveGraph.PrepareRead(this, track)) return CallDirectly(track);
            ErrorInfo?.Throw();
            return _value;
        }
        finally
        {
            if (held) ReactiveGraph.ExitDrain();
        }
    }

    /// <summary>
    /// For a read without the drain (R18.4), under <see cref="ReactiveGraph.Gate"/>:
    /// true with the stored value when the node is clean, or released. Otherwise the
    /// function to call and the previous value for it.
    /// </summary>
    internal bool TryGetClean(out T value, out Func<T?, T>? evaluate)
    {
        value = _value;
        evaluate = _evaluate;
        return evaluate is null || (Evaluated && Color == ReactiveColor.Clean && ErrorInfo is null);
    }

    /// <summary>
    /// Calls the function directly, without memoizing: the read of a
    /// registered computed before its owner is activated (R3.10), and R5.6: a
    /// node of a disposed owner that was never evaluated has no last value.
    /// The call is no frame of its own, so a tracked call's reads belong to
    /// the caller's frame; a read of the node during it closes a cycle (R16.8).
    /// </summary>
    internal T CallDirectly(bool track)
    {
        if (Evaluating) throw ReactiveGraph.CycleError(this);
        Cycle = null;
        Evaluating = true;
        var result = default(T)!;
        ExceptionDispatchInfo? failure = null;
        try
        {
            result = track ? _evaluate!(default) : ReactiveGraph.Untracked(() => _evaluate!(default));
        }
        catch (Exception error)
        {
            failure = ExceptionDispatchInfo.Capture(error);
        }
        finally
        {
            Evaluating = false;
        }
        var cycle = Cycle;
        Cycle = null;
        if (cycle is not null) ExceptionDispatchInfo.Capture(cycle).Throw();
        failure?.Throw();
        return result;
    }

    internal override Exception? Compute()
    {
        try
        {
            _next = ReactiveGraph.RunFrame(this, evaluation: true, this, static node => node._evaluate!(node._value));
            return null;
        }
        catch (Exception error)
        {
            return error;
        }
    }

    internal override bool NextEqualsValue() => ReactiveGraph.CompareValues(Comparer, _direct, _value, _next);

    internal override void CommitNext()
    {
        _value = _next;
        _next = default!;
    }

    internal override void DropNext() => _next = default!;

    internal override void TrackDirectCall() => CallDirectly(track: true);

    internal override void TrackRead() => Get(track: true);

    internal override bool ChangedUntracked()
    {
        if (!Evaluated || Color != ReactiveColor.Clean || ErrorInfo is not null || _evaluate is not { } evaluate) return false;
        // The function of a registered computed ignores the previous value.
        ReactiveGraph.Probe(() => evaluate(default), out var fresh);
        return fresh.Succeeded &&
            !ReactiveGraph.CompareValues(Comparer, _direct, _value, fresh.Value, report: false) &&
            !StructuralEquality.Equal(fresh.Value, _value, atLimit: true);
    }

    internal override void DropFunction()
    {
        if (Evaluated) _evaluate = null;
    }

    internal override void KeepSnapshotValue() => _snapshot = _value;

    internal override void ReleaseSnapshotValue() => _snapshot = default!;

    internal override bool SnapshotValueEqualsValue() => ReactiveGraph.CompareValues(Comparer, _direct, _snapshot, _value);
}
