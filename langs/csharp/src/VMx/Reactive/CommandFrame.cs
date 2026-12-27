using System.Globalization;

namespace VMx.Reactive;

/// <summary>
/// The frame of a command predicate (R10.2): its dependency set is the reads of
/// the last evaluation or, for a parameterized command, the union of the reads
/// since the last raise. A settle that changes a node of the set queues one
/// raise and clears the set (R10.3).
/// </summary>
/// <remarks>
/// The frame refers to its command weakly, so a node that the predicate read
/// does not keep a command alive that nothing else refers to.
/// </remarks>
internal sealed class CommandFrame : ReactiveFrame
{
    private readonly WeakReference<ITrackedCommand> _command;
    private readonly string _className;
    private readonly HashSet<ReactiveNode>? _union;
    private List<ReactiveNode> _nodes = [];
    private List<long> _versions = [];
    private string? _key;

    /// <summary>Creates the frame.</summary>
    /// <param name="command">The command that a changed node raises.</param>
    /// <param name="union">True for a parameterized command (R10.2).</param>
    /// <param name="owner">The view-model that owns a helper command: its Disposed drops the raises (R9.2). Null for any other command.</param>
    internal CommandFrame(ITrackedCommand command, bool union, INodeOwner? owner) : base(ReactiveFrameKind.Command)
    {
        _command = new WeakReference<ITrackedCommand>(command);
        _className = command.ClassName;
        _union = union ? new HashSet<ReactiveNode>(ReferenceComparer.Instance) : null;
        Owner = owner;
    }

    /// <summary>The view-model that owns the command, or null.</summary>
    internal INodeOwner? Owner { get; }

    /// <summary>True for a parameterized command, whose reads add up until its next raise (R10.2).</summary>
    internal bool Union => _union is not null;

    /// <summary>Test seam: how often <see cref="Join"/> looked up a read in the union. It grows linearly with the reads (R10.2).</summary>
    internal long UnionChecks { get; private set; }

    /// <summary><c>&lt;Class&gt;(&lt;vm name&gt;):command#&lt;index&gt;</c>, or the command class for a command that no view-model owns: the raise entry's name (R9.6).</summary>
    private string Key
        => _key ??= $"{Owner?.Label ?? _className}:command#{Index.ToString(CultureInfo.InvariantCulture)}";

    /// <summary>Adds the reads of one evaluation to the union; the first read of a node decides its version (R10.2).</summary>
    internal void Join(List<ReactiveNode> nodes, List<long> versions)
    {
        for (var i = 0; i < nodes.Count; i++)
        {
            UnionChecks++;
            if (!_union!.Add(nodes[i])) continue;
            _nodes.Add(nodes[i]);
            _versions.Add(versions[i]);
        }
        Sources = _nodes;
        SourceVersions = _versions;
    }

    internal override void ClearSources()
    {
        base.ClearSources();
        if (_union is null) return;
        _union.Clear();
        _nodes = [];
        _versions = [];
    }

    public override void DropSource(ReactiveNode node)
    {
        _union?.Remove(node);
        base.DropSource(node);
    }

    internal override QueueEntry? Affected()
    {
        ReactiveGraph.ReleaseConsumer(this);
        return Owner is { Disposing: true } ? null : new QueueEntry(Owner, Key, this, isAnnouncement: false, Raise);
    }

    private void Raise()
    {
        if (_command.TryGetTarget(out var command)) command.RaiseTracked();
    }
}
