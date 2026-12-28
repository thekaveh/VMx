using System.Runtime.ExceptionServices;

namespace VMx.Reactive;

/// <summary>
/// The kinds of library operation (R5.7, R15.2).
/// </summary>
internal enum LibraryOperationKind
{
    /// <summary>
    /// An operation that commits no native node itself: a lifecycle call or a
    /// selection call. It only runs untracked. Each status transition inside a
    /// lifecycle call is its own publication, so a lifecycle call is one write
    /// per transition.
    /// </summary>
    Call,

    /// <summary>
    /// Also one write of the native nodes that it commits, settled when the
    /// outermost operation returns.
    /// </summary>
    Mutation,

    /// <summary>
    /// A mutation inside an open batch of a container or a list. Its commits keep reads fresh
    /// and settle when the batch closes, or with a write that settles before.
    /// </summary>
    Batched,

    /// <summary>
    /// A mutation that also holds the drain until it returns, so that the
    /// entries that its observers queue are delivered after the library's own
    /// messages.
    /// </summary>
    Publication,
}

// Native nodes and library operations (proposal phases 3a and 3b, internal until #2168):
// the switch, the library-operation and publication primitives, the publication
// hold and the native commits (R5.7, R5.8, R9.8, R15.1, R15.2, R16.7).
internal static partial class ReactiveGraph
{
    /// <summary>
    /// The internal switch of native tracking (proposal §7.1): off by default.
    /// While it is off, the library classes behave as before and reach
    /// nothing below, except that a helper call or a local raise of a name that
    /// <see cref="Read{T}"/> follows is a publication (R15.3). Until #2168 turns
    /// it on, only tests do.
    /// </summary>
    private static bool s_nativeTracking;

    /// <summary>
    /// The internal switch of tracked command predicates (proposal §7.1): off
    /// by default. While it is on, every command tracks its predicate (R10.2),
    /// except the library commands (R10.10), and has a raise node (R10.7).
    /// Until #1580 turns it on, only tests do.
    /// </summary>
    private static bool s_trackedPredicates;

    /// <summary>The library mutations and publications open on this thread (R15.2).</summary>
    [ThreadStatic] private static int t_operationDepth;

    /// <summary>The library publications open on this thread: they hold the drain (R15.2).</summary>
    [ThreadStatic] private static int t_holdDepth;

    /// <summary>Native commits made inside evaluation frames, committed when the outermost evaluation returns (R15.2).</summary>
    [ThreadStatic] private static List<VersionNode>? t_deferredNatives;

    /// <summary>A drain that a publication held keeps the bound owner of the first write that asked for it (R19.11).</summary>
    private static bool s_drainOwnerHeld;

    /// <summary>
    /// Set while <see cref="s_drainCounts"/> belongs to the coming drain: a
    /// producer flush under a publication hold delivers entries of the drain
    /// that the hold defers, so it counts them for that drain (R9.6, R9.8).
    /// </summary>
    private static bool s_drainCountsOpen;

    /// <summary>Native tracking is on (proposal §7.1). A test that sets it resets it.</summary>
    internal static bool NativeTracking
    {
        get => s_nativeTracking;
        set => s_nativeTracking = value;
    }

    /// <summary>Tracked command predicates are on (proposal §7.1). A test that sets it resets it.</summary>
    internal static bool TrackedPredicates
    {
        get => s_trackedPredicates;
        set => s_trackedPredicates = value;
    }

    /// <summary>
    /// True when a command execution, disposal or change of its execution state
    /// is a library operation (R5.7, R15.2): either switch is on.
    /// </summary>
    internal static bool TracksCommands => s_nativeTracking || s_trackedPredicates;

    /// <summary>
    /// True when a helper call or a local raise of a view-model has something
    /// to commit: native tracking is on, or a frame follows an announced name (R15.3).
    /// </summary>
    internal static bool TracksSends => s_nativeTracking || AnnouncementNodes.InUse;

    /// <summary>True while a frame records reads on this thread (R5.1).</summary>
    internal static bool IsTracking => t_tracker is not null;

    /// <summary>True inside an evaluation frame on this thread, where a write throws (R16.7).</summary>
    internal static bool InEvaluation => t_evaluationDepth > 0;

    /// <summary>True when any announcement is queued: a producer flush has something to look up (R9.8).</summary>
    internal static bool HasQueuedAnnouncements
    {
        get { lock (s_gate) return s_queuedAnnouncements.Count > 0; }
    }

    /// <summary>Records a read of a native node in the running frame (R15.1, R5.1). The caller checked the owner's disposal (R5.6).</summary>
    internal static void TrackNative(VersionNode node) => Track(node);

    /// <summary>
    /// Commits a native node at its publication point (R15.1, R15.2): its
    /// dependents are marked, and the library operation around the commit
    /// settles them. Inside an evaluation frame nothing can be marked: a
    /// library change that runs there (a lazy children factory that a computed
    /// calls) defers the commit until the outermost evaluation returns, and a
    /// <paramref name="publication"/> commits nothing (R16.7).
    /// </summary>
    internal static void CommitNative(VersionNode node, bool publication)
    {
        if (t_evaluationDepth == 0) CommitVersion(node);
        else if (!publication) (t_deferredNatives ??= []).Add(node);
    }

    /// <summary>
    /// Commits the deferred native commits once no evaluation runs on this
    /// thread (R15.2), as one library mutation: inside a settle they join it,
    /// otherwise they settle as one write. Its drain failure goes to the
    /// stream-fed route, as the evaluation that deferred them has returned.
    /// </summary>
    private static void LeftEvaluation()
    {
        if (t_evaluationDepth != 0) return;
        if (t_deferredNatives is not { Count: > 0 } deferred)
        {
            // An evaluation that held the drain delivers nothing, so what another thread appended then goes now.
            if (s_head < s_queue.Count && t_tracker is null && !HoldsDrain && TryEnterDrain()) ExitDrain();
            return;
        }
        var nodes = deferred.ToArray();
        deferred.Clear();
        try
        {
            RunOperation(null, LibraryOperationKind.Mutation, nodes, static committed =>
            {
                foreach (var node in committed) CommitVersion(node);
            });
        }
        catch (Exception error)
        {
            DiscardStreamFed(error);
        }
    }

    /// <summary>
    /// Throws <see cref="ReactiveWriteException"/> for library operation
    /// <paramref name="operation"/> inside an evaluation frame, before it
    /// changes anything, while native tracking is on (R5.7, R16.7).
    /// </summary>
    internal static void RefuseInFrame(string operation)
    {
        if (s_nativeTracking) AssertWritable(operation);
    }

    /// <summary>
    /// Runs <paramref name="body"/> as a library operation while native
    /// tracking is on (see <see cref="RunOperation{TState, TResult}"/>), and
    /// as a plain call while it is off.
    /// </summary>
    internal static void LibraryOperation<TState>(
        string? operation, LibraryOperationKind kind, TState state, Action<TState> body, bool streamFed = false)
    {
        if (s_nativeTracking) RunOperation(operation, kind, state, body, streamFed);
        else body(state);
    }

    /// <summary>The form of <see cref="LibraryOperation{TState}"/> that returns a result.</summary>
    internal static TResult LibraryOperation<TState, TResult>(
        string? operation, LibraryOperationKind kind, TState state, Func<TState, TResult> body, bool streamFed = false)
        => s_nativeTracking ? RunOperation(operation, kind, state, body, streamFed) : body(state);

    /// <summary>
    /// Runs <paramref name="body"/>, a command execution or a command disposal,
    /// as a library call (R5.7) while either switch is on, and as a plain call
    /// otherwise. An execution passes its <paramref name="operation"/> name and
    /// is refused inside an evaluation frame. A disposal passes null: it takes
    /// effect in every frame (ADR-0479).
    /// </summary>
    internal static TResult CommandOperation<TState, TResult>(string? operation, TState state, Func<TState, TResult> body)
        => TracksCommands ? RunOperation(operation, LibraryOperationKind.Call, state, body) : body(state);

    /// <summary>The form of <see cref="CommandOperation{TState, TResult}"/> that returns nothing.</summary>
    internal static void CommandOperation<TState>(string? operation, TState state, Action<TState> body)
    {
        if (TracksCommands) RunOperation(operation, LibraryOperationKind.Call, state, body);
        else body(state);
    }

    /// <summary>Runs one library operation; see <see cref="RunOperation{TState, TResult}"/>.</summary>
    internal static void RunOperation<TState>(
        string? operation, LibraryOperationKind kind, TState state, Action<TState> body, bool streamFed = false)
        => RunOperation(operation, kind, (State: state, Body: body), static run =>
        {
            run.Body(run.State);
            return 0;
        }, streamFed);

    /// <summary>
    /// Runs one VMx library operation of <paramref name="kind"/> untracked
    /// (R5.7, R5.8): its reads are no dependency of the frame that called it.
    /// With an <paramref name="operation"/> name it first throws
    /// <see cref="ReactiveWriteException"/> inside an evaluation frame (R16.7).
    /// A mutation is one write: the native commits made inside it settle once,
    /// when the outermost operation returns, after the library's own messages
    /// and callbacks. A write that user code makes during the operation is its
    /// own write and settles at once, together with the native commits made
    /// before it. Inside a change scope the scope settles (R7.1); inside an
    /// evaluation frame or a settle nothing settles. A failure of the operation
    /// takes precedence over a failure of its drain, as in a change scope (R7.3).
    /// With <paramref name="streamFed"/>, an operation that does not throw (or
    /// that reports through its task) sends a failure of its drain to the
    /// stream-fed route instead; its refusal still throws.
    /// A mutation and a publication hold the drain when it is free (R18.8). They
    /// never wait for it here: while another thread holds it, their commits are
    /// settled by that thread.
    /// </summary>
    internal static TResult RunOperation<TState, TResult>(
        string? operation, LibraryOperationKind kind, TState state, Func<TState, TResult> body,
        bool streamFed = false)
    {
        if (operation is not null) AssertWritable(operation);
        var saved = t_tracker;
        t_tracker = null;
        if (kind == LibraryOperationKind.Call)
        {
            try
            {
                return body(state);
            }
            finally
            {
                t_tracker = saved;
            }
        }
        var held = TryEnterDrain();
        t_operationDepth++;
        if (kind == LibraryOperationKind.Publication) t_holdDepth++;
        var result = default(TResult)!;
        ExceptionDispatchInfo? failure = null;
        try
        {
            result = body(state);
        }
        catch (Exception error)
        {
            failure = ExceptionDispatchInfo.Capture(error);
        }
        t_operationDepth--;
        if (kind == LibraryOperationKind.Publication) t_holdDepth--;
        t_tracker = saved;
        try
        {
            if (DeliversAtReturn) DeliverOperation(kind, held);
        }
        catch (Exception error) when (failure is not null || streamFed)
        {
            // The operation's error wins over an overflow and a delivery failure (R7.3).
            if (failure is null) DiscardStreamFed(error);
        }
        finally
        {
            if (held) ExitDrain();
        }
        failure?.Throw();
        return result;
    }

    /// <summary>Settles the commits of an operation that returns, and delivers unless a publication around it holds the drain.</summary>
    private static void DeliverOperation(LibraryOperationKind kind, bool held)
    {
        var settles = t_operationDepth == 0 && kind != LibraryOperationKind.Batched;
        if (!held)
        {
            bool requested;
            lock (s_gate) requested = s_requests.Count > 0;
            if (settles && requested) SettleOrRequest();
            return;
        }
        if (settles) Settle();
        if (t_holdDepth == 0 && (s_head < s_queue.Count || s_drainOwner is not null || s_drainCountsOpen)) Drain();
    }

    /// <summary>Runs <paramref name="body"/> without recording its reads in the running frame (R5.5, R5.8).</summary>
    internal static void Untracked<TState>(TState state, Action<TState> body)
    {
        var previous = t_tracker;
        t_tracker = null;
        try
        {
            body(state);
        }
        finally
        {
            t_tracker = previous;
        }
    }

    /// <summary>Starts the repetition counts of the coming drain, whose bound owner is <paramref name="bound"/> (R9.6), unless they are open.</summary>
    private static void OpenCounts(INodeOwner? bound)
    {
        if (s_drainCountsOpen) return;
        if (DevelopmentDiagnosticsFor(bound))
        {
            s_drainCounts = new Dictionary<object, Repetition>(ReferenceComparer.Instance);
            s_drainRepetitions = [];
        }
        s_drainCountsOpen = true;
    }

    private static void CloseCounts()
    {
        s_drainCounts = null;
        s_drainRepetitions = null;
        s_drainOverflow = null;
        s_drainCountsOpen = false;
    }
}
