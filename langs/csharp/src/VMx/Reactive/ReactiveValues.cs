namespace VMx.Reactive;

/// <summary>
/// Registered public state (R3.1): a read of <see cref="Value"/> is tracked
/// (R5.1), an assignment is one write (R6.1), and <see cref="Peek"/> records
/// nothing (R5.5). A change is announced under the registered name (R8.3).
/// </summary>
/// <typeparam name="T">The value type.</typeparam>
internal sealed class State<T>
{
    private readonly SourceNode<T> _node;

    internal State(SourceNode<T> node) => _node = node;

    /// <summary>The value: a tracked read; an assignment is one write.</summary>
    public T Value
    {
        get => _node.Read();
        set
        {
            if (_node.Write(value)) ReactiveDiagnostics.NoteWrite(_node.Owner);
        }
    }

    /// <summary>The value, read without recording a dependency.</summary>
    public T Peek() => _node.Peek();
}

/// <summary>
/// Private state of a view-model (R3.11): as <see cref="State{T}"/>, but never
/// announced.
/// </summary>
/// <typeparam name="T">The value type.</typeparam>
internal sealed class Signal<T>
{
    private readonly SourceNode<T> _node;

    internal Signal(SourceNode<T> node) => _node = node;

    /// <summary>The value: a tracked read; an assignment is one write.</summary>
    public T Value
    {
        get => _node.Read();
        set
        {
            if (_node.Write(value)) ReactiveDiagnostics.NoteWrite(_node.Owner);
        }
    }

    /// <summary>The value, read without recording a dependency.</summary>
    public T Peek() => _node.Peek();
}

/// <summary>
/// A registered computed (R3.2). Until its owner is activated, a read calls
/// the function directly in the caller's frame (R3.10). From the activation
/// on, a read is memoized and tracked (R3.9, R5.4), and a change is announced
/// under the registered name. After Disposed, a read returns the last value
/// (R5.6).
/// </summary>
/// <typeparam name="T">The value type.</typeparam>
internal sealed class Computed<T>
{
    private readonly DerivedNode<T> _node;

    internal Computed(DerivedNode<T> node) => _node = node;

    /// <summary>The value: a tracked read that rethrows the error of a node in error state (R16.1).</summary>
    public T Value
    {
        get
        {
            if (!Activated) return _node.CallDirectly(track: true);
            var value = _node.Read();
            ReactiveDiagnostics.NoteRead(_node);
            return value;
        }
    }

    /// <summary>The value, read without recording a dependency (R5.5).</summary>
    public T Peek() => Activated ? _node.Peek() : _node.CallDirectly(track: false);

    /// <summary>
    /// An activated computed is an eager published node (R6.4 i), read as a
    /// node. Before, and when it was never activated also after Disposed, the
    /// function is called (R3.10, R5.6).
    /// </summary>
    private bool Activated => _node.EagerPublished;
}

/// <summary>
/// A private derived value (R3.11), evaluated lazily when a read finds it
/// dirty. Its function receives the previous value. It is never announced.
/// </summary>
/// <typeparam name="T">The value type.</typeparam>
internal sealed class Memo<T>
{
    private readonly DerivedNode<T> _node;
    private readonly VersionNode _invalidation;

    internal Memo(DerivedNode<T> node, VersionNode invalidation)
    {
        _node = node;
        _invalidation = invalidation;
    }

    /// <summary>The value: a tracked read that brings the memo up to date.</summary>
    public T Value => _node.Read();

    /// <summary>The value, brought up to date without recording a dependency.</summary>
    public T Peek() => _node.Peek();

    /// <summary>One write that makes the memo dirty (R6.1).</summary>
    public void Invalidate()
    {
        ReactiveGraph.Bump(_invalidation);
        ReactiveDiagnostics.NoteWrite(_invalidation.Owner);
    }
}
