using System.Globalization;

namespace VMx.Reactive;

/// <summary>Something that reads nodes: a derived node, or the frame of a command or a reaction.</summary>
internal interface IReactiveConsumer
{
    /// <summary>The nodes that the last run read, in read order (R5.2).</summary>
    IReadOnlyList<ReactiveNode> Sources { get; set; }
}

/// <summary>The two kinds of frame that a settle can affect (R6.6 b, c).</summary>
internal enum ReactiveFrameKind
{
    /// <summary>A command predicate: affected frames are raised.</summary>
    Command,

    /// <summary>An effect or a reaction: affected frames run again.</summary>
    Reaction,
}

/// <summary>One entry of the drain queue: an announcement, a command raise or a reaction run (R9.1).</summary>
internal sealed class QueueEntry
{
    private readonly Action _run;

    /// <summary>Creates the entry.</summary>
    /// <param name="owner">The entry is dropped once this owner has published Disposed (R9.2, R9.5).</param>
    /// <param name="key">Names the entry in the overflow diagnostic (R9.6).</param>
    /// <param name="identity">
    /// The bound counts repetitions by this object (R9.6): the node of an
    /// announcement, the frame of a raise or a run.
    /// </param>
    /// <param name="isAnnouncement">True for an announcement, which a producer flush delivers (R9.8).</param>
    /// <param name="run">The delivery.</param>
    internal QueueEntry(INodeOwner? owner, string key, object identity, bool isAnnouncement, Action run)
    {
        Owner = owner;
        Key = key;
        Identity = identity;
        IsAnnouncement = isAnnouncement;
        _run = run;
    }

    /// <summary>The owner whose disposal drops the entry.</summary>
    internal INodeOwner? Owner { get; }

    /// <summary>The entry's name in the overflow diagnostic (R9.6).</summary>
    internal string Key { get; }

    /// <summary>The object that the bound counts by (R9.6).</summary>
    internal object Identity { get; }

    /// <summary>True for an announcement (R9.8).</summary>
    internal bool IsAnnouncement { get; }

    /// <summary>Delivers the entry.</summary>
    internal void Run() => _run();
}

/// <summary>
/// The frame of a command predicate or of a reaction: a consumer that a settle
/// can affect (R6.6).
/// </summary>
internal abstract class ReactiveFrame : IReactiveConsumer
{
    private protected ReactiveFrame(ReactiveFrameKind kind) => FrameKind = kind;

    /// <inheritdoc/>
    public IReadOnlyList<ReactiveNode> Sources { get; set; } = Array.Empty<ReactiveNode>();

    /// <summary>The version of each source when the frame first read it, parallel to <see cref="Sources"/> (R9.2).</summary>
    internal IReadOnlyList<long> SourceVersions { get; set; } = Array.Empty<long>();

    /// <summary>The process-wide creation order (R3.5): affected frames are queued by it (R6.6).</summary>
    internal long Index { get; } = ReactiveGraph.NextIndex();

    /// <summary>Commands are raised before reactions run (R6.6, R8.1).</summary>
    internal ReactiveFrameKind FrameKind { get; }

    /// <summary>True once the frame was released: it keeps no read again, also of a run in progress (R10.9).</summary>
    internal bool Released { get; private set; }

    /// <summary>Forgets the dependency set and keeps none again (R10.9).</summary>
    internal void Release()
    {
        Released = true;
        ReactiveGraph.ReleaseConsumer(this);
    }

    /// <summary>Forgets the reads; the graph removed their edges.</summary>
    internal virtual void ClearSources()
    {
        Sources = Array.Empty<ReactiveNode>();
        SourceVersions = Array.Empty<long>();
    }

    /// <summary>A settle changed a node that the frame read: returns the entry to queue, or null (R6.6 b, c).</summary>
    internal abstract QueueEntry? Affected();

    /// <summary>True when a node that the frame read changed after the frame read it (R9.2).</summary>
    internal bool ChangedSinceRead()
    {
        for (var i = 0; i < Sources.Count; i++)
        {
            if (Sources[i].Version != SourceVersions[i]) return true;
        }
        return false;
    }
}

/// <summary>
/// A frame whose user code runs as a run entry of the drain (R6.6 c, R9.2):
/// the graph level of an effect or a reaction. A settle that changes a node
/// that the frame read marks it dirty and queues one run entry.
/// </summary>
/// <remarks>
/// Phase 1 scaffolding: the start and the failure routes of a reaction (R12.9,
/// R16.5, R16.6) are not met yet. A failing run reaches the writer by the
/// drain rule (R16.10), and <see cref="Start"/> follows
/// <see cref="ReactiveGraph.RunAsDrainEntry"/>. The reactions of #2148
/// complete them.
/// </remarks>
internal abstract class ReactionFrame : ReactiveFrame
{
    private protected ReactionFrame(INodeOwner owner, string kind) : base(ReactiveFrameKind.Reaction)
    {
        Owner = owner;
        Kind = kind;
    }

    /// <summary>The owner of the reaction.</summary>
    internal INodeOwner Owner { get; }

    /// <summary>The reaction kind in the run entry's name (R9.6): <c>effect</c>, <c>reaction</c>, ….</summary>
    internal string Kind { get; }

    /// <summary>Set by a settle that changed a node the frame read; cleared before each run (R9.2).</summary>
    internal bool Dirty { get; set; }

    /// <summary><c>&lt;Class&gt;(&lt;vm name&gt;):&lt;kind&gt;#&lt;index&gt;</c>: the run entry's name (R9.6).</summary>
    internal string Key => $"{Owner.Label}:{Kind}#{Index.ToString(CultureInfo.InvariantCulture)}";

    internal override QueueEntry Affected()
    {
        Dirty = true;
        return RunEntry();
    }

    /// <summary>
    /// Starts the frame with its first run as a drain entry whose bound owner
    /// is the frame's owner: the writes of the run settle at once, and the runs
    /// that they queue come after it. Scaffolding; see the remarks.
    /// </summary>
    internal void Start()
    {
        Dirty = true;
        ReactiveGraph.RunAsDrainEntry(RunEntry());
    }

    /// <summary>
    /// One run (R9.2): a run clears the dirty flag first, and afterwards the
    /// frame stays dirty only when a node it read changed after it read it. A
    /// queued run of a frame that is no longer dirty is skipped.
    /// </summary>
    internal void Process()
    {
        if (!Dirty) return;
        Dirty = false;
        Body();
        if (Dirty && !ChangedSinceRead()) Dirty = false;
    }

    /// <summary>The user code of one run. It reads and writes through the graph (R5, R6).</summary>
    protected abstract void Body();

    private QueueEntry RunEntry() => new(Owner, Key, this, isAnnouncement: false, Process);
}
