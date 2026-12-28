using System.Globalization;

namespace VMx.Reactive;

/// <summary>Something that reads nodes: a derived node, or the frame of a command or a reaction.</summary>
internal interface IReactiveConsumer
{
    /// <summary>The nodes that the last run read, in read order (R5.2).</summary>
    IReadOnlyList<ReactiveNode> Sources { get; set; }

    /// <summary>Forgets a node that was released (R17.1). The graph removes the edge.</summary>
    void DropSource(ReactiveNode node);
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

    /// <summary>True once the frame was released: it keeps no read again (R10.9, R17.1).</summary>
    internal bool Released { get; private set; }

    /// <summary>Grows at each <see cref="Forget"/>, so that a run that was in progress then keeps no read.</summary>
    internal int Generation { get; private set; }

    /// <summary>Forgets the dependency set, also the reads of a run in progress (R12.4).</summary>
    private protected void Forget()
    {
        lock (ReactiveGraph.Gate)
        {
            Generation++;
            ReactiveGraph.ReleaseConsumer(this);
        }
    }

    /// <summary>Forgets the dependency set and keeps none again (R10.9, R17.1).</summary>
    internal virtual void Release()
    {
        Released = true;
        Forget();
    }

    /// <inheritdoc/>
    public virtual void DropSource(ReactiveNode node)
    {
        var index = ReactiveGraph.RemoveSource(Sources, node);
        if (index >= 0) ((List<long>)SourceVersions).RemoveAt(index);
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
        lock (ReactiveGraph.Gate)
        {
            for (var i = 0; i < Sources.Count; i++)
            {
                if (Sources[i].Version != SourceVersions[i]) return true;
            }
            return false;
        }
    }
}

/// <summary>
/// A frame whose user code runs as a run entry of the drain (R6.6 c, R9.2):
/// the graph level of a reaction. A settle that changes a node that the frame
/// read marks it dirty and queues one run entry.
/// </summary>
internal abstract class ReactionFrame : ReactiveFrame
{
    private string? _key;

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
    internal string Key => _key ??= $"{Owner.Label}:{Kind}#{Index.ToString(CultureInfo.InvariantCulture)}";

    /// <summary>False while a changed node does not mark the frame and its queued run is dropped (R9.2).</summary>
    private protected virtual bool IsActive => true;

    /// <summary>True while a changed node only marks the frame (R13.2 step 2).</summary>
    private protected virtual bool IsPaused => false;

    internal override QueueEntry? Affected()
    {
        if (!IsActive) return null;
        Dirty = true;
        return IsPaused ? null : new QueueEntry(Owner, Key, this, isAnnouncement: false, Process);
    }

    /// <summary>
    /// The first run, as one drain entry (R12.9): the writes of the run settle at
    /// once, and the runs that they queue come after it. A failure is thrown after
    /// that drain, and it leaves no pending run.
    /// </summary>
    internal virtual void Start()
        => ReactiveGraph.RunAsDrainEntry(Owner, this, static frame =>
        {
            try
            {
                frame.Run(first: true);
            }
            catch
            {
                frame.Dirty = false;
                throw;
            }
        });

    /// <summary>
    /// One queued run (R9.2): dropped while the frame is not active or is paused,
    /// and skipped when it is no longer dirty. A failure goes to the stream-fed
    /// route, and the frame keeps the reads that it made (R16.5).
    /// </summary>
    internal void Process()
    {
        if (!Dirty || !IsActive || IsPaused) return;
        try
        {
            Run(first: false);
        }
        catch (Exception error)
        {
            ReactiveGraph.DiscardStreamFed(error);
        }
    }

    /// <summary>
    /// The start or a run. It clears the dirty flag first, and afterwards the
    /// frame stays dirty only when a node it read changed after it read it (R9.2).
    /// </summary>
    private protected virtual void Run(bool first)
    {
        Dirty = false;
        try
        {
            Body(first);
        }
        finally
        {
            if (Dirty && !ChangedSinceRead()) Dirty = false;
        }
    }

    /// <summary>
    /// The user code of the start (<paramref name="first"/>) or of a run. It is
    /// called outside every frame, so only what it runs in this frame records
    /// reads (R5.8).
    /// </summary>
    private protected abstract void Body(bool first);
}
