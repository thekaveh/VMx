namespace VMx.Reactive;

/// <summary>How a command evaluates its predicate while tracked predicates are on.</summary>
internal enum PredicateTracking
{
    /// <summary>In its frame: the dependency set is the reads of the last evaluation (R10.2).</summary>
    Tracked,

    /// <summary>In its frame: the dependency set is the union of the reads since the last raise, for a parameterized command (R10.2).</summary>
    Union,

    /// <summary>Untracked: a library command, which keeps no dependency set (R10.10).</summary>
    Untracked,
}

/// <summary>
/// The part of a VMx command that tracks its predicate (R10.2) and has a raise
/// node (R10.7): the core of the two relay commands, the asynchronous command,
/// and the change event of the three wrappers.
/// </summary>
internal interface ITrackedCommand
{
    /// <summary>The command class, which names the raises of a command that no view-model owns (R9.6).</summary>
    string ClassName { get; }

    /// <summary>True once the command was disposed: it records and raises nothing more (R10.9).</summary>
    bool IsDisposed { get; }

    /// <summary>
    /// The command's frame, made at the first call with <paramref name="owner"/>,
    /// or null for a command whose predicate runs untracked.
    /// </summary>
    CommandFrame? Frame(INodeOwner? owner);

    /// <summary>The raise that a settle queued, because it changed a node of the dependency set (R10.3).</summary>
    void RaiseTracked();
}

/// <summary>
/// What the command classes call for tracked predicates (R10). While
/// <see cref="ReactiveGraph.TrackedPredicates"/> is off, a check and a raise run
/// as a plain call, and nothing makes a frame or a node.
/// </summary>
internal static class CommandTracking
{
    /// <summary>
    /// The raise node: the native node of every command for the result of
    /// <c>CanExecute</c> (R15.1). Every raise commits it (R10.7).
    /// </summary>
    internal const string RaiseNode = nameof(System.Windows.Input.ICommand.CanExecute);

    /// <summary>
    /// Runs <paramref name="check"/>, the predicate and the reason function of
    /// <paramref name="command"/>, for <c>CanExecute</c> or for an admission
    /// (R10.2): in the command's frame, whose reads also count for the running
    /// frame, or untracked for a library command (R10.10). A check that throws
    /// reads false and keeps the reads it made (R10.4, R16.4).
    /// </summary>
    internal static bool Check<TState>(ITrackedCommand command, TState state, Func<TState, bool> check)
    {
        try
        {
            if (!ReactiveGraph.TrackedPredicates) return check(state);
            return command.Frame(owner: null) is { } frame
                ? ReactiveGraph.RunFrame(frame, evaluation: true, state, check, passThrough: true)
                : ReactiveGraph.Untracked(state, check);
        }
        catch (Exception error)
        {
            ReactiveDiagnostics.NotePredicateFailure(command, error);
            return false;
        }
    }

    /// <summary>The frame in <paramref name="slot"/>, made at the first call; see <see cref="ITrackedCommand.Frame"/>.</summary>
    internal static CommandFrame? FrameOf(
        ITrackedCommand command, PredicateTracking tracking, ref CommandFrame? slot, INodeOwner? owner)
    {
        if (tracking == PredicateTracking.Untracked) return null;
        if (Volatile.Read(ref slot) is { } existing) return existing;
        var made = new CommandFrame(command, tracking == PredicateTracking.Union, owner);
        var frame = Interlocked.CompareExchange(ref slot, made, null) ?? made;
        // A disposal that did not see the new frame did not release it.
        if (command.IsDisposed) frame.Release();
        return frame;
    }

    /// <summary>
    /// R10.7: a <c>CanExecute</c> or <c>BlockedReason</c> call inside a frame
    /// records the raise node, so the frame follows every raise of the command,
    /// also one for an input outside the graph. A disposed command records nothing.
    /// </summary>
    internal static void RecordRaise(ITrackedCommand command)
    {
        if (ReactiveGraph.TrackedPredicates && ReactiveGraph.IsTracking && !command.IsDisposed)
            NativeNodes.Track(command, RaiseNode);
    }

    /// <summary>
    /// One raise of <c>CanExecuteChanged</c> (R10.7, R15.2): the raise node
    /// commits, then <paramref name="send"/> calls the handlers as a library
    /// publication, untracked (R5.8). Inside an evaluation frame the raise still
    /// delivers, commits nothing and is reported when a frame follows it
    /// (R16.7). With <paramref name="streamFed"/>, a trigger or an execution
    /// caused it, and a failure of its drain does not reach the caller.
    /// </summary>
    internal static void Publish<TState>(
        ITrackedCommand command, TState state, Action<TState> send, bool streamFed = false)
    {
        if (!ReactiveGraph.TrackedPredicates)
        {
            send(state);
            return;
        }
        if (NativeNodes.Find(command, RaiseNode) is { } node)
        {
            if (ReactiveGraph.InEvaluation)
                ReactiveGraph.DiscardStreamFed(new ReactiveWriteException(
                    $"A raise of a {command.ClassName} inside an evaluation frame commits no native node"));
            ReactiveGraph.CommitNative(node, publication: true);
        }
        ReactiveGraph.RunOperation(null, LibraryOperationKind.Publication, state, send, streamFed);
    }

    /// <summary>
    /// The final notification of a disposed command (R10.9), after its
    /// <paramref name="frame"/> is released. The raise node commits once more,
    /// so a frame that read the command reads it again; inside an evaluation
    /// frame that commit waits until the outermost evaluation returns
    /// (ADR-0479). Then the node is dropped.
    /// </summary>
    internal static void PublishFinal<TState>(
        ITrackedCommand command, CommandFrame? frame, TState state, Action<TState> send)
    {
        frame?.Release();
        if (!ReactiveGraph.TrackedPredicates)
        {
            send(state);
            return;
        }
        NativeNodes.Commit(command, RaiseNode);
        NativeNodes.Drop(command, RaiseNode);
        ReactiveGraph.RunOperation(null, LibraryOperationKind.Publication, state, send);
    }
}
