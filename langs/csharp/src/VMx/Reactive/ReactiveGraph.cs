using System.Globalization;
using System.Runtime.ExceptionServices;
using System.Reactive.Concurrency;
using VMx.Components;
using VMx.Internal;

namespace VMx.Reactive;

/// <summary>
/// The reactive graph core of registered reactive state (proposal phase 1):
/// tracking frames, writes and settles, change scopes, the drain queue and the
/// producer flush.
/// </summary>
/// <remarks>
/// <para>
/// The graph knows nothing about view-models. An owner supplies its state
/// through <see cref="INodeOwner"/>, a published node through its
/// <see cref="ReactiveNode.Publish"/> callback, and a command or a reaction
/// through <see cref="ReactiveFrame"/>.
/// </para>
/// <para>
/// Algorithm (informative): push-pull coloring with an equality cut-off. A
/// write commits, marks its direct dependents dirty and their transitive
/// dependents "check", and then settles: every marked node that is eager (an
/// activated published computed, or a node that a command or a reaction
/// reads) is brought up to date at most once, lowest height first. The changed
/// set is computed against a snapshot that each node takes the first time the
/// epoch touches it, so a value that changed and changed back inside one
/// change scope is not a change. Every node carries a version that grows
/// whenever its value changes; a frame records the version of each node it
/// reads, the first read deciding, so a reaction can tell whether a node
/// changed after it read it (R9.2).
/// </para>
/// <para>
/// Frames and the open change scope are per thread (<c>[ThreadStatic]</c>,
/// R18.7). The queue, its counts and the open epoch are process-wide (R9.1).
/// The drain runs on one thread; the threading of the drain is phase 9. No
/// lock is held while user code runs (R18.3).
/// </para>
/// </remarks>
internal static partial class ReactiveGraph
{
    /// <summary>The development switch of the <c>DEBUG</c> build, for an owner whose hub has none (R19.11).</summary>
#if DEBUG
    internal const bool DebugDefault = true;
#else
    internal const bool DebugDefault = false;
#endif

    /// <summary>The development bound: one entry processed this often in one drain (R9.6).</summary>
    private const int DrainLimit = 10_000;

    /// <summary>Producer flushes deliver synchronously; this bounds their nesting (R9.8).</summary>
    private const int FlushDepthLimit = 32;

    // ── Per thread (R18.7) ───────────────────────────────────────────────────

    /// <summary>The running frame of this thread, or null.</summary>
    [ThreadStatic] private static Tracker? t_tracker;

    /// <summary>The number of evaluation frames open on this thread (R6.10, R16.7).</summary>
    [ThreadStatic] private static int t_evaluationDepth;

    /// <summary>The number of change scopes open on this thread (R7.1, R7.2).</summary>
    [ThreadStatic] private static int t_changeDepth;

    /// <summary>
    /// True while this thread runs a settle, from its first evaluation to its
    /// last entry. A default equality runs there directly (R6.10), so a write
    /// from it is refused instead of starting a nested settle (R6.2).
    /// </summary>
    [ThreadStatic] private static bool t_inSettle;

    // ── Process-wide (R9.1) ──────────────────────────────────────────────────

    private static long s_indexCounter;
    private static Epoch? s_epoch;
    private static long s_epochCounter;
    private static bool s_settling;
    private static long s_settleCounter;
    private static readonly HashSet<DerivedNode> s_pendingDerived = new(ReferenceComparer.Instance);

    /// <summary>The owner of the first node that the open epoch commits (R19.11).</summary>
    private static INodeOwner? s_epochOwner;
    private static bool s_epochOwnerSet;

    /// <summary>The bound owner of the next drain, set by the settle that starts it and read when the drain starts (R19.11).</summary>
    private static INodeOwner? s_drainOwner;

    private static readonly List<QueueEntry?> s_queue = [];
    private static int s_head;
    private static bool s_draining;

    /// <summary>
    /// Queued announcement entries per owner, so that a send with nothing queued
    /// costs one lookup (R9.8). The key is an object, because a sender can be a
    /// form or a collection, which is no node owner and never has an entry.
    /// </summary>
    private static readonly Dictionary<object, int> s_queuedAnnouncements = new(ReferenceComparer.Instance);
    private static int s_flushDepth;

    /// <summary>The repetitions of the active drain by entry identity; null while no drain runs or its bound is off (R9.6).</summary>
    private static Dictionary<object, Repetition>? s_drainCounts;

    /// <summary>The repetitions of <see cref="s_drainCounts"/> in first-delivery order.</summary>
    private static List<Repetition>? s_drainRepetitions;

    /// <summary>Set when a delivery of the active drain passed the bound; the drain throws it (R9.6).</summary>
    private static ReactiveOverflowException? s_drainOverflow;

    /// <summary>
    /// The process-wide override of the development switch (R19.13): when set,
    /// it decides for every owner and every drain; null leaves the decision to
    /// each drain's bound owner (R19.11). A test that sets it resets it.
    /// </summary>
    internal static bool? DevelopmentDiagnostics { get; set; }

    /// <summary>
    /// True while the development diagnostics are on for a drain whose bound
    /// owner is <paramref name="owner"/>: the override when it is set, else the
    /// owner's switch, else (no owner) the <c>DEBUG</c> build default (R19.11,
    /// R19.13).
    /// </summary>
    internal static bool DevelopmentDiagnosticsFor(INodeOwner? owner)
        => DevelopmentDiagnostics ?? owner?.DevelopmentDiagnostics ?? DebugDefault;

    /// <summary>
    /// Receives each development report (R19.12). A handler that throws is ignored,
    /// and the others still receive the report. Without a handler the report goes to
    /// <see cref="System.Diagnostics.Debug"/>. A test that subscribes unsubscribes.
    /// </summary>
    internal static event Action<string>? Report;

    /// <summary>Allows each report again: it is made once per kind, class and name (R19.12).</summary>
    internal static void ResetReports() => ReactiveDiagnostics.ResetReports();

    /// <summary>The scheduler of the later tasks of the diagnostics (R19.12). A test that sets it resets it to <c>DefaultScheduler.Instance</c>.</summary>
    internal static IScheduler DiagnosticsScheduler
    {
        get => ReactiveDiagnostics.Scheduler;
        set => ReactiveDiagnostics.Scheduler = value;
    }

    /// <summary>
    /// The nodes that the last evaluation of the registered computed
    /// <paramref name="name"/> of <paramref name="vm"/> read, in read order, without
    /// its invalidation node (R19.4). Empty for any other name and before the
    /// activation. It evaluates nothing, and it works with the diagnostics off.
    /// </summary>
    internal static IReadOnlyList<ExplainEntry> Explain(IComponentVM vm, string name)
    {
        ThrowHelper.ThrowIfNull(vm, nameof(vm));
        return ReactiveActivation.HostOf(vm)?.Registry?.Find(name)?.Node is DerivedNode node
            ? node.Sources.Where(static source => source.Kind != ReactiveNodeKind.Invalidation)
                .Select(static source => new ExplainEntry(source.Owner?.Target ?? source, source.Name)).ToArray()
            : [];
    }

    /// <summary>Delivers a development report to each handler, untracked.</summary>
    internal static void DeliverReport(string message)
    {
        if (Report is not { } handlers)
        {
            System.Diagnostics.Debug.WriteLine(message);
            return;
        }
        foreach (var handler in handlers.GetInvocationList().Cast<Action<string>>())
        {
            try
            {
                Untracked(message, handler);
            }
            catch (Exception)
            {
                // A failing sink is ignored.
            }
        }
    }

    /// <summary>One process-wide creation-order counter for nodes, commands and reactions (R3.5).</summary>
    internal static long NextIndex() => Interlocked.Increment(ref s_indexCounter);

    // ── Tracking (R5) ────────────────────────────────────────────────────────

    /// <summary>
    /// Runs <paramref name="body"/> in the frame of <paramref name="consumer"/>:
    /// its reads become the consumer's sources (R5.2). An evaluation frame must
    /// not write (R6.2, R16.7); every frame is one except an effect run. With
    /// <paramref name="passThrough"/>, the reads also count for the running
    /// frame: a command predicate (R10.2).
    /// </summary>
    internal static TResult RunFrame<TState, TResult>(
        IReactiveConsumer consumer, bool evaluation, TState state, Func<TState, TResult> body, bool passThrough = false)
    {
        var previous = t_tracker;
        var tracker = new Tracker(consumer, passThrough ? previous : null);
        t_tracker = tracker;
        if (evaluation) t_evaluationDepth++;
        try
        {
            return body(state);
        }
        finally
        {
            t_tracker = previous;
            if (evaluation) t_evaluationDepth--;
            lock (s_gate) CommitSources(tracker);
            if (consumer is DerivedNode node) UpdateHeight(node);
            // A derived node leaves its evaluation once its outcome is stored (Evaluate).
            else if (evaluation) LeftEvaluation();
        }
    }

    /// <summary>Runs <paramref name="body"/> in the frame of <paramref name="consumer"/> (R5.2).</summary>
    internal static TResult RunFrame<TResult>(IReactiveConsumer consumer, bool evaluation, Func<TResult> body)
        => RunFrame(consumer, evaluation, body, static run => run());

    /// <summary>
    /// Runs <paramref name="read"/> in a probe frame (R19.1, R19.2): an evaluation
    /// frame that keeps no read. Returns the nodes that it read, also when it failed.
    /// </summary>
    internal static ReactiveNode[] Probe<TResult>(Func<TResult> read, out (bool Succeeded, TResult Value) outcome)
    {
        var frame = new ProbeFrame();
        try
        {
            outcome = (true, RunFrame(frame, evaluation: true, read));
        }
        catch (Exception)
        {
            outcome = (false, default!);
        }
        var reads = frame.Sources.ToArray();
        frame.Release();
        return reads;
    }

    /// <summary>True for a read from outside the graph: no frame, no evaluation and no settle surrounds it (R19.1).</summary>
    internal static bool IsConsumerRead => t_tracker is null && t_evaluationDepth == 0 && !t_inSettle;

    /// <summary>Runs <paramref name="read"/> without recording its reads in the running frame (R5.5). An evaluation frame stays one.</summary>
    internal static TResult Untracked<TResult>(Func<TResult> read) => Untracked(read, static run => run());

    /// <summary>The form of <see cref="Untracked{TResult}(Func{TResult})"/> that passes a state.</summary>
    internal static TResult Untracked<TState, TResult>(TState state, Func<TState, TResult> read)
    {
        var previous = t_tracker;
        t_tracker = null;
        try
        {
            return read(state);
        }
        finally
        {
            t_tracker = previous;
        }
    }

    /// <summary>Runs <paramref name="read"/> without recording its reads in the running frame (R5.5).</summary>
    internal static void Untracked(Action read)
    {
        var previous = t_tracker;
        t_tracker = null;
        try
        {
            read();
        }
        finally
        {
            t_tracker = previous;
        }
    }

    /// <summary>
    /// Throws <see cref="ReactiveWriteException"/> inside an evaluation frame,
    /// or during a settle on this thread, before anything changes (R6.2, R16.7).
    /// </summary>
    internal static void AssertWritable(string what)
    {
        if (t_evaluationDepth > 0)
        {
            throw new ReactiveWriteException(
                $"{what} inside an evaluation frame (a computed, a memo, a command predicate, a reaction select or an equality) is not allowed");
        }
        if (t_inSettle)
            throw new ReactiveWriteException($"{what} during a settle (from an equality that the settle runs) is not allowed");
    }

    /// <summary>A tracked read of a source node: the edge and the version read (R5.1). A disposed owner's node records nothing (R5.6).</summary>
    internal static void ReadSource(ReactiveNode node)
    {
        if (!node.OwnerDisposing) Track(node);
    }

    /// <summary>
    /// Records a read of <paramref name="node"/> in the running frame, and in
    /// each frame that the read passes through to (R10.2), and installs the
    /// edges (R5.1). A node never depends on itself (R5.5).
    /// </summary>
    private static void Track(ReactiveNode node)
    {
        for (var tracker = t_tracker; tracker is not null; tracker = tracker.Enclosing)
        {
            if (ReferenceEquals(tracker.Consumer, node) || !tracker.Seen.Add(node)) continue;
            tracker.Recorded.Add(node);
            lock (s_gate)
            {
                // The first read decides: a change after it makes the reading reaction run again (R9.2).
                tracker.Versions.Add(node.Version);
                Link(node, tracker.Consumer);
            }
        }
    }

    private static void Link(ReactiveNode node, IReactiveConsumer consumer)
    {
        if (!node.Observers.Add(consumer)) return;
        if (consumer is ReactiveFrame && node is DerivedNode derived) derived.FrameObservers++;
    }

    private static void Unlink(ReactiveNode node, IReactiveConsumer consumer)
    {
        if (!node.Observers.Remove(consumer)) return;
        if (consumer is ReactiveFrame && node is DerivedNode derived) derived.FrameObservers--;
    }

    /// <summary>
    /// Replaces the consumer's sources with the reads of the run, and drops the
    /// edges that the run did not renew (R5.2). A parameterized command adds the
    /// reads to its set instead (R10.2). A frame that forgot its reads during its
    /// own run keeps none of them (R10.9, R12.4), and no consumer keeps a node
    /// that was released during the run (R17.2). Call it under <see cref="s_gate"/>.
    /// </summary>
    private static void CommitSources(Tracker tracker)
    {
        var consumer = tracker.Consumer;
        if (consumer is ReactiveFrame frame && (frame.Released || frame.Generation != tracker.Generation))
        {
            // A run that started meanwhile can have read the same nodes.
            foreach (var node in tracker.Recorded)
            {
                if (!frame.Sources.Contains(node)) Unlink(node, frame);
            }
            return;
        }
        for (var i = tracker.Recorded.Count - 1; i >= 0; i--)
        {
            if (!tracker.Recorded[i].Released) continue;
            Unlink(tracker.Recorded[i], consumer);
            tracker.Recorded.RemoveAt(i);
            tracker.Versions.RemoveAt(i);
        }
        if (consumer is CommandFrame { Union: true } union)
        {
            union.Join(tracker.Recorded, tracker.Versions);
            return;
        }
        foreach (var old in consumer.Sources)
        {
            if (!tracker.Seen.Contains(old)) Unlink(old, consumer);
        }
        consumer.Sources = tracker.Recorded;
        if (consumer is ReactiveFrame reader) reader.SourceVersions = tracker.Versions;
    }

    /// <summary>One more than the highest current dependency, or 1 with none (R6.8).</summary>
    private static void UpdateHeight(DerivedNode node)
    {
        var height = 0;
        foreach (var source in node.Sources)
        {
            if (source.Height > height) height = source.Height;
        }
        node.Height = height + 1;
    }

    /// <summary>Removes every edge from the consumer's sources: a command raise clears its dependency set (R6.6 b, R10.3).</summary>
    internal static void ReleaseConsumer(IReactiveConsumer consumer)
    {
        lock (s_gate)
        {
            foreach (var source in consumer.Sources) Unlink(source, consumer);
            if (consumer is ReactiveFrame frame) frame.ClearSources();
            else consumer.Sources = Array.Empty<ReactiveNode>();
        }
    }

    // ── Equalities (R6.10) ───────────────────────────────────────────────────

    /// <summary>
    /// Calls a node's equality. The default and the shallow equality are
    /// library code and run directly (<paramref name="direct"/>). Any other
    /// equality is user code and runs in its own context (R6.10): untracked,
    /// so its reads are no dependency of the frame that caused the comparison;
    /// as an evaluation frame, so a write inside it throws
    /// <see cref="ReactiveWriteException"/> there; and a throw counts as "not
    /// equal" and goes to the stream-fed route, once per call (R16.11).
    /// </summary>
    internal static bool CompareValues<T>(IEqualityComparer<T> comparer, bool direct, T a, T b, bool report = true)
    {
        if (direct) return comparer.Equals(a, b);
        var previous = t_tracker;
        t_tracker = null;
        t_evaluationDepth++;
        try
        {
            return comparer.Equals(a, b);
        }
        catch (Exception error)
        {
            if (report) DiscardStreamFed(error);
            return false;
        }
        finally
        {
            t_evaluationDepth--;
            t_tracker = previous;
            LeftEvaluation();
        }
    }

    /// <summary>
    /// The C# stream-fed route (spec 03 §3.6, proposal §4.7): a failure with no
    /// caller to reach is discarded, as <c>IsolatedObservable</c> discards a
    /// failing subscriber. A throwing equality (R6.10), the report of a change
    /// into error state (R16.3) and a delivery failure inside a producer flush
    /// (R9.8) come here.
    /// </summary>
    internal static void DiscardStreamFed(Exception error)
    {
        try
        {
            StreamFedObserver?.Invoke(error);
        }
        catch
        {
            // The route discards; a failing test observer changes nothing.
        }
    }

    /// <summary>Test seam: sees each failure that the stream-fed route discards. Null outside tests.</summary>
    internal static Action<Exception>? StreamFedObserver { get; set; }

    // ── Epochs, marking and evaluation (R6) ──────────────────────────────────

    private static void OpenEpoch()
    {
        if (s_epoch is not null) return;
        s_epochCounter++;
        s_epoch = new Epoch(s_epochCounter);
    }

    /// <summary>The first node that an epoch commits names the owner whose hub switches the drain bound (R19.11).</summary>
    private static void NoteCommit(ReactiveNode node)
    {
        if (s_epochOwnerSet) return;
        s_epochOwnerSet = true;
        s_epochOwner = node.Owner;
    }

    /// <summary>Takes the node's snapshot the first time the open epoch touches it (R6.5 "settled value").</summary>
    private static void Touch(ReactiveNode node)
    {
        var epoch = s_epoch;
        if (epoch is null || node.SnapshotEpoch == epoch.Id) return;
        node.SnapshotEpoch = epoch.Id;
        TakeSnapshot(node, node.HasOutcome);
        epoch.Touched.Add(node);
    }

    /// <summary>Makes the current outcome the settled outcome inside the open epoch: a baseline is no change (R4.1 step 3).</summary>
    private static void Rebase(ReactiveNode node)
    {
        var epoch = s_epoch;
        if (epoch is null) return;
        if (node.SnapshotEpoch != epoch.Id)
        {
            node.SnapshotEpoch = epoch.Id;
            epoch.Touched.Add(node);
        }
        TakeSnapshot(node, evaluated: true);
    }

    private static void TakeSnapshot(ReactiveNode node, bool evaluated)
    {
        node.SnapshotVersion = node.Version;
        node.SnapshotError = node.Error;
        node.SnapshotEvaluated = evaluated;
        node.KeepSnapshotValue();
    }

    /// <summary>
    /// Remembers that an equality found the next version of the node to be a
    /// change, so the changed-set check of the open epoch calls no equality for
    /// the same pair again (R6.5). Call it before the version grows.
    /// </summary>
    private static void NoteComparedChange(ReactiveNode node)
    {
        var epoch = s_epoch;
        if (epoch is null) return;
        node.ComparedEpoch = epoch.Id;
        node.ComparedFrom = node.Version;
    }

    /// <summary>
    /// R6.5: the node changed in the epoch when its outcome differs from its
    /// settled outcome. A change from one error to a different error is a
    /// change (R16.2); the same error again is not.
    /// </summary>
    private static bool IsChanged(ReactiveNode node, long epochId)
    {
        if (!node.SnapshotEvaluated) return true;
        var hasError = node.Error is not null;
        if (hasError != node.SnapshotError is not null) return true;
        if (hasError) return !ReactiveEquality.ErrorsEqual(node.SnapshotError, node.Error);
        if (node.Version == node.SnapshotVersion) return false;
        if (node.ComparedEpoch == epochId && node.ComparedFrom == node.SnapshotVersion &&
            node.Version == node.SnapshotVersion + 1)
            return true;
        return !node.SnapshotValueEqualsValue();
    }

    private static void PropagateCheck(DerivedNode node, bool withoutDrain)
    {
        foreach (var observer in node.Observers)
        {
            if (observer is not DerivedNode derived) continue;
            s_pendingDerived.Add(derived);
            if (derived.Color != ReactiveColor.Clean) continue;
            derived.Color = ReactiveColor.Check;
            if (withoutDrain) derived.ForeignMarks++;
            PropagateCheck(derived, withoutDrain);
        }
    }

    /// <summary>
    /// The node changed: its direct dependents become dirty, its transitive
    /// dependents "check" (R6.3). A mark made <paramref name="withoutDrain"/> also
    /// counts for a node whose evaluation the drain's holder is running.
    /// </summary>
    private static void MarkObservers(ReactiveNode node, bool withoutDrain = false)
    {
        lock (s_gate)
        {
            foreach (var observer in node.Observers)
            {
                if (observer is not DerivedNode derived) continue;
                s_pendingDerived.Add(derived);
                var wasClean = derived.Color == ReactiveColor.Clean;
                derived.Color = ReactiveColor.Dirty;
                if (withoutDrain) derived.ForeignMarks++;
                if (wasClean) PropagateCheck(derived, withoutDrain);
            }
        }
    }

    /// <summary>Evaluates a derived node and commits its outcome (R3.9, R6.4, R16.1).</summary>
    private static void Evaluate(DerivedNode node, bool report)
    {
        Touch(node);
        var hadValue = node.Evaluated;
        var hadError = node.Error is not null;
        node.Cycle = null;
        node.Evaluating = true;
        var marks = node.ForeignMarks;
        var failure = node.Compute();
        node.Evaluating = false;
        // R16.8: a cycle cannot be hidden. A function that caught the cycle error still fails with it.
        failure ??= node.Cycle;
        node.Cycle = null;
        // Clean before the equality runs, with the previous value: an equality
        // that reads the node, or a node downstream of it, gets the previous
        // value instead of evaluating the node again (R6.10). A commit that
        // another thread made meanwhile keeps the node dirty (R18.2).
        lock (s_gate) node.Color = node.ForeignMarks == marks ? ReactiveColor.Clean : ReactiveColor.Dirty;
        if (failure is not null)
        {
            node.DropNext();
            Fail(node, failure, hadError, report);
            LeftEvaluation();
            return;
        }
        var changed = !hadValue || hadError;
        if (!changed)
        {
            try
            {
                changed = !node.NextEqualsValue();
            }
            catch
            {
                // A directly run equality threw (R6.10): the node keeps its
                // value and stays dirty, so a later read evaluates it again.
                node.DropNext();
                node.Color = ReactiveColor.Dirty;
                LeftEvaluation();
                throw;
            }
            if (changed) NoteComparedChange(node);
        }
        lock (s_gate)
        {
            node.Evaluated = true;
            node.ErrorInfo = null;
            if (!changed)
            {
                node.DropNext();
            }
            else
            {
                node.CommitNext();
                node.Version++;
                MarkObservers(node);
            }
        }
        // After the outcome is stored, so that a deferred native commit can mark this node again (R15.2).
        LeftEvaluation();
    }

    /// <summary>Commits an evaluation that failed with <paramref name="error"/> (R16.1 to R16.3).</summary>
    private static void Fail(DerivedNode node, Exception error, bool hadError, bool report)
    {
        node.ErrorSettle = s_settling ? s_settleCounter : 0;
        // An error is an outcome, as a value is. Without this flag a node that
        // only ever fails has no settled outcome, so every settle would
        // announce it again (R6.5, R16.2).
        var previous = node.Error;
        lock (s_gate)
        {
            node.Evaluated = true;
            node.ErrorInfo = ExceptionDispatchInfo.Capture(error);
        }
        if (hadError && ReactiveEquality.ErrorsEqual(previous, error)) return;
        // R16.2, R16.3: a change into error state, or to a different error, is
        // a change, reported once on the stream-fed route by the settle that
        // finds it. A direct read outside a settle throws to its reader instead.
        lock (s_gate) node.Version++;
        MarkObservers(node);
        if (report && s_settling) DiscardStreamFed(error);
    }

    /// <summary>The error for a node read during its own evaluation; that evaluation then fails with it (R16.8).</summary>
    internal static ReactiveCycleException CycleError(DerivedNode node)
    {
        var error = new ReactiveCycleException($"{node.Label} was read during its own evaluation");
        node.Cycle ??= error;
        return error;
    }

    /// <summary>Brings <paramref name="node"/> up to date: verifies "check" sources first, evaluates when dirty (R6.4, R3.9).</summary>
    private static void Refresh(DerivedNode node, bool forRead)
    {
        if (node.OwnerDisposing) return;
        if (node.Evaluating) throw CycleError(node);
        if (node.Color == ReactiveColor.Check)
        {
            // By index: a source that is released meanwhile leaves the list (R17.1).
            for (var i = 0; i < node.Sources.Count; i++)
            {
                if (node.Sources[i] is DerivedNode derived) Refresh(derived, forRead: false);
                if (node.Color != ReactiveColor.Check) break;
            }
            if (node.Color == ReactiveColor.Check) node.Color = ReactiveColor.Clean;
        }
        // A node in error state is evaluated again on every read, at most once per settle (R3.9, R6.4).
        if (node.Color == ReactiveColor.Clean && forRead && node.Error is not null &&
            !(s_settling && node.ErrorSettle == s_settleCounter))
            node.Color = ReactiveColor.Dirty;
        if (node.Color == ReactiveColor.Dirty) Evaluate(node, report: true);
    }

    /// <summary>
    /// Prepares a read of a derived node: brings it up to date when it is
    /// dirty, and records the edge after the pull, so the frame records the
    /// version it read (R5.4, R9.2). Returns false when the node's owner has
    /// published Disposed and the node was never evaluated: it has no last
    /// value, and the read calls its function directly (R5.6).
    /// </summary>
    internal static bool PrepareRead(DerivedNode node, bool track)
    {
        // A disposed view-model's node returns its last outcome and records nothing (R5.6).
        if (node.OwnerDisposing) return node.Evaluated;
        if (node.Evaluating)
        {
            // R16.8: the reader that closes a cycle records its edge before the
            // error, so every node of the cycle recovers when the cycle opens.
            if (track) Track(node);
            throw CycleError(node);
        }
        try
        {
            Refresh(node, forRead: true);
        }
        finally
        {
            if (track) Track(node);
        }
        return true;
    }

    /// <summary>
    /// Activates <paramref name="vm"/> (R4.2 e): a forwarding decorator
    /// activates its ownership identity first, then itself (R3.8). Activation
    /// is idempotent, and refused once the disposal started (R4.3). As a
    /// library operation it throws <see cref="ReactiveWriteException"/>
    /// inside an evaluation frame (R5.7, R16.7); the activation that another
    /// trigger causes there is not refused.
    /// </summary>
    internal static void Activate(IComponentVM vm)
    {
        ThrowHelper.ThrowIfNull(vm, nameof(vm));
        AssertWritable("ReactiveGraph.Activate()");
        ReactiveActivation.Activate(vm);
    }

    /// <summary>
    /// Runs an activation (R4.1): untracked (R5.7) and as one evaluation
    /// frame, so a write or a registration inside it throws
    /// <see cref="ReactiveWriteException"/> (R4.4).
    /// </summary>
    internal static void RunActivation<TState>(TState state, Action<TState> body)
    {
        var previous = t_tracker;
        t_tracker = null;
        t_evaluationDepth++;
        try
        {
            body(state);
        }
        finally
        {
            t_evaluationDepth--;
            t_tracker = previous;
            LeftEvaluation();
        }
    }

    /// <summary>
    /// Evaluates the baselines of <paramref name="nodes"/>, in order (R4.1 step 3). It
    /// takes the drain, because a baseline is stored (R18.1). When the wait for it is
    /// refused, the thread that holds it evaluates them; until then a read evaluates.
    /// </summary>
    internal static void Baselines(DerivedNode[] nodes)
    {
        if (nodes.Length == 0) return;
        while (!EnterDrain())
        {
            if (TryAppend(null, "baselines", () => RunActivation(nodes, Baselines))) return;
        }
        try
        {
            foreach (var node in nodes) Baseline(node);
        }
        finally
        {
            ExitDrain();
        }
    }

    /// <summary>Evaluates the baseline of an activated computed: no change, no announcement and no report (R4.1 step 3, R16.3).</summary>
    private static void Baseline(DerivedNode node)
    {
        if (node.OwnerDisposing) return;
        // An earlier baseline of the same activation may have pulled this node already (at most once, R6.4).
        if (!(node.Evaluated && node.Color == ReactiveColor.Clean))
        {
            node.Color = ReactiveColor.Dirty;
            Evaluate(node, report: false);
        }
        Rebase(node);
    }

    // ── Writes and change scopes (R6, R7) ────────────────────────────────────

    /// <summary>
    /// One write of a source node (R6.1, R6.2). Returns true when the write is
    /// accepted: the owner has not published Disposed and the value differs
    /// from the current one by the node's equality. A write that is not
    /// accepted changes, queues and announces nothing. An accepted write
    /// settles, and its entries are delivered before it returns unless a drain
    /// is active (R6.7); a failed delivery is thrown after the drain (R16.10).
    /// While another thread holds the drain, the write waits for it (R18.2).
    /// </summary>
    internal static bool Write<T>(SourceNode<T> node, T value)
    {
        AssertWritable("A write");
        if (node.OwnerDisposing) return false;
        // A scope that was refused the drain does not wait for it again.
        var held = t_changeDepth > 0 ? TryEnterDrain() : EnterDrain();
        try
        {
            // The equality runs before anything changes (R6.2), in its own context (R6.10).
            if (node.OwnerDisposing || node.ValueEquals(value)) return false;
            lock (s_gate)
            {
                if (held)
                {
                    OpenEpoch();
                    NoteCommit(node);
                    Touch(node);
                    NoteComparedChange(node);
                    node.Store(value);
                    node.Version++;
                    MarkObservers(node);
                }
                else
                {
                    var previous = node.Peek();
                    node.Store(value);
                    CommitWithoutDrain(node, () => node.KeepSnapshot(previous));
                }
            }
            AfterCommit(held);
            return true;
        }
        finally
        {
            if (held) ExitDrain();
        }
    }

    /// <summary>
    /// One write that bumps version nodes: an invalidation of one or more
    /// computeds, or a version bump of announcement nodes (R6.1). It is always
    /// accepted, except for the nodes of a disposed owner (R6.2).
    /// </summary>
    internal static void Bump(params VersionNode[] nodes)
    {
        AssertWritable("An invalidation");
        var held = t_changeDepth > 0 ? TryEnterDrain() : EnterDrain();
        try
        {
            var accepted = false;
            foreach (var node in nodes) accepted |= CommitVersion(node);
            if (accepted) AfterCommit(held);
        }
        finally
        {
            if (held) ExitDrain();
        }
    }

    /// <summary>
    /// Adds one to the version of <paramref name="node"/> and marks its
    /// dependents (R6.3). It settles nothing. A node of an owner that
    /// published Disposed is skipped (R6.2). It never waits for the drain, because a
    /// lifecycle commit calls it under a lock.
    /// </summary>
    private static bool CommitVersion(VersionNode node)
    {
        if (node.OwnerDisposing) return false;
        var held = TryEnterDrain();
        lock (s_gate)
        {
            if (held)
            {
                OpenEpoch();
                NoteCommit(node);
                Touch(node);
                node.Version++;
                MarkObservers(node);
            }
            else
            {
                CommitWithoutDrain(node, keepSnapshot: null);
            }
        }
        if (held) ExitDrain(deliver: false);
        return true;
    }

    /// <summary>Settles and drains after an accepted write, unless a change scope is open (R6.4, R6.7, R7.1).</summary>
    private static void AfterCommit(bool held)
    {
        if (t_changeDepth > 0) return;
        if (!held)
        {
            SettleOrRequest();
            return;
        }
        Settle();
        Drain();
    }

    /// <summary>Runs <paramref name="body"/> as one change; see <see cref="Change{TResult}"/>.</summary>
    internal static void Change(Action body)
        => Change(body, static run =>
        {
            run();
            return 0;
        });

    /// <summary>
    /// Runs <paramref name="body"/> as one change (R7.1 to R7.4) and returns its
    /// result: its writes commit without settling, a read inside it is fresh,
    /// and the outermost scope settles and drains once when it exits, normally
    /// or by an exception. A throwing body keeps its writes, and its error takes
    /// precedence over the drain's (R7.3, R16.10). A scope opens no hub batch
    /// (R7.5), and it holds only for the synchronous run of the body (R7.4). The
    /// outermost scope holds the drain until it exits (R18.1). When the wait for it is
    /// refused, each write commits at once and the exit requests one settle.
    /// </summary>
    internal static TResult Change<TResult>(Func<TResult> body) => Change(body, static run => run());

    private static TResult Change<TState, TResult>(TState state, Func<TState, TResult> body)
    {
        AssertWritable("Change()");
        var held = t_changeDepth > 0 ? TryEnterDrain() : EnterDrain();
        t_changeDepth++;
        if (held) OpenEpoch();
        var result = default(TResult)!;
        ExceptionDispatchInfo? bodyError = null;
        try
        {
            result = body(state);
        }
        catch (Exception error)
        {
            bodyError = ExceptionDispatchInfo.Capture(error);
        }
        t_changeDepth--;
        if (t_changeDepth == 0)
        {
            try
            {
                AfterCommit(held);
            }
            catch (Exception) when (bodyError is not null)
            {
                // The body's error wins over an overflow and a delivery failure (R7.3).
            }
            catch
            {
                if (held) ExitDrain();
                throw;
            }
        }
        if (held) ExitDrain();
        bodyError?.Throw();
        return result;
    }

    private static bool IsEager(DerivedNode node)
        => !node.OwnerDisposing && (node.EagerPublished || node.FrameObservers > 0);

    private static int ByHeightThenIndex(ReactiveNode a, ReactiveNode b)
        => a.Height != b.Height ? a.Height.CompareTo(b.Height) : a.Index.CompareTo(b.Index);

    /// <summary>
    /// Settles the open epoch and appends its entries to the drain queue (R6.4
    /// to R6.6). A directly run equality that throws stops the settle; the
    /// graph is then left with no open epoch or settle, nothing pending and
    /// nothing queued by it, and the nodes the settle did not reach stay
    /// marked until a read or a later settle evaluates them.
    /// </summary>
    private static void Settle()
    {
        TakeRequests();
        var epoch = s_epoch;
        if (epoch is null) return;
        // A drain that a publication holds keeps the bound owner of the first write that asked for it (R19.11).
        if (!s_drainOwnerHeld) s_drainOwner = s_epochOwner;
        s_epochOwner = null;
        s_epochOwnerSet = false;
        s_settling = true;
        s_settleCounter++;
        t_inSettle = true;
        var settled = false;
        try
        {
            RefreshEagerNodes();
            s_settling = false;
            s_epoch = null;
            var changed = new List<ReactiveNode>();
            foreach (var node in epoch.Touched)
            {
                if (IsChanged(node, epoch.Id)) changed.Add(node);
            }
            var entries = Schedule(changed);
            foreach (var entry in entries) Enqueue(entry);
            settled = true;
        }
        finally
        {
            t_inSettle = false;
            s_settling = false;
            s_epoch = null;
            // A deferred native commit that joined this settle names no owner for the next epoch (R19.11).
            s_epochOwner = null;
            s_epochOwnerSet = false;
            // The settled outcomes are released, so an old value does not outlive the settle (R6.5).
            foreach (var node in epoch.Touched)
            {
                node.ReleaseSnapshotValue();
                node.SnapshotError = null;
            }
            if (!settled)
            {
                lock (s_gate) s_pendingDerived.Clear();
                s_drainOwner = null;
            }
        }
    }

    /// <summary>Brings each marked eager node up to date, at most once, lowest height first, then by index (R6.4).</summary>
    private static void RefreshEagerNodes()
    {
        while (true)
        {
            var batch = new List<DerivedNode>();
            lock (s_gate)
            {
                foreach (var node in s_pendingDerived)
                {
                    if (IsEager(node)) batch.Add(node);
                }
                s_pendingDerived.Clear();
            }
            if (batch.Count == 0) break;
            batch.Sort(ByHeightThenIndex);
            // Nothing evaluates while a settle starts, so no cycle is found here.
            foreach (var node in batch) Refresh(node, forRead: false);
        }
    }

    /// <summary>
    /// The entries of one settle (R6.6, R8.1): (a) one announcement per
    /// changed published node, by height, then index; (b) command raises, then
    /// (c) reaction runs, each by index.
    /// </summary>
    private static List<QueueEntry> Schedule(List<ReactiveNode> changed)
    {
        var announced = new List<ReactiveNode>();
        foreach (var node in changed)
        {
            if (node.Publish is not null && !node.OwnerDisposing) announced.Add(node);
        }
        announced.Sort(ByHeightThenIndex);
        var entries = new List<QueueEntry>(announced.Count);
        foreach (var node in announced)
            entries.Add(new QueueEntry(node.Owner, node.Label, node, isAnnouncement: true, node.Publish!));

        // The edges are installed at read time, so the observers of a changed
        // node include a frame that is running now (an effect that wrote what it read).
        var affected = new HashSet<ReactiveFrame>(ReferenceComparer.Instance);
        lock (s_gate)
        {
            foreach (var node in changed)
            {
                foreach (var observer in node.Observers)
                {
                    if (observer is ReactiveFrame frame) affected.Add(frame);
                }
            }
        }
        var frames = new List<ReactiveFrame>(affected);
        frames.Sort(static (a, b) => a.Index.CompareTo(b.Index));
        AddAffected(entries, frames, ReactiveFrameKind.Command);
        AddAffected(entries, frames, ReactiveFrameKind.Reaction);
        return entries;
    }

    private static void AddAffected(List<QueueEntry> entries, List<ReactiveFrame> frames, ReactiveFrameKind kind)
    {
        foreach (var frame in frames)
        {
            if (frame.FrameKind == kind && frame.Affected() is { } entry) entries.Add(entry);
        }
    }

    // ── The drain (R9) ───────────────────────────────────────────────────────

    /// <summary>Appends an entry to the FIFO drain queue (R9.1).</summary>
    internal static void Enqueue(QueueEntry entry)
    {
        lock (s_gate)
        {
            s_queue.Add(entry);
            if (entry.IsAnnouncement && entry.Owner is { } owner)
                s_queuedAnnouncements[owner] = s_queuedAnnouncements.TryGetValue(owner, out var count) ? count + 1 : 1;
        }
    }

    /// <summary>An entry left the queue: delivered, dropped or abandoned.</summary>
    private static void Dequeued(QueueEntry entry)
    {
        if (!entry.IsAnnouncement || entry.Owner is not { } owner) return;
        lock (s_gate)
        {
            if (!s_queuedAnnouncements.TryGetValue(owner, out var count)) return;
            if (count > 1) s_queuedAnnouncements[owner] = count - 1;
            else s_queuedAnnouncements.Remove(owner);
        }
    }

    /// <summary>
    /// True when an operation or a start delivers the queue as it returns: no
    /// change scope, evaluation or settle surrounds it and delivers later.
    /// </summary>
    private static bool DeliversAtReturn => t_changeDepth == 0 && t_evaluationDepth == 0 && !t_inSettle;

    /// <summary>
    /// Runs <paramref name="body"/>, the start of a reaction of
    /// <paramref name="owner"/>, as one drain entry (R12.9): at once and untracked
    /// (R5.8). While it runs the drain counts as active, so its writes settle and
    /// only append their entries. They are delivered right after it, with
    /// <paramref name="owner"/> as the bound owner (R19.11), unless a drain, a
    /// library publication, a change scope or an evaluation surrounds the call and
    /// delivers them later. A failure of the body takes precedence over a failure
    /// of that drain. It takes the drain (R18.1); when the wait for it is refused,
    /// the body runs without it.
    /// </summary>
    internal static void RunAsDrainEntry<TState>(INodeOwner owner, TState state, Action<TState> body)
    {
        var held = EnterDrain();
        try
        {
            if (held && !s_draining && t_holdDepth == 0) StartAsDrainEntry(owner, state, body);
            else Untracked(state, body);
        }
        finally
        {
            if (held) ExitDrain();
        }
    }

    private static void StartAsDrainEntry<TState>(INodeOwner owner, TState state, Action<TState> body)
    {
        ExceptionDispatchInfo? failure = null;
        s_draining = true;
        try
        {
            Untracked(state, body);
        }
        catch (Exception error)
        {
            failure = ExceptionDispatchInfo.Capture(error);
        }
        s_draining = false;
        if (DeliversAtReturn)
        {
            s_drainOwner = owner;
            try
            {
                Drain();
            }
            catch (Exception) when (failure is not null)
            {
                // The start's error wins.
            }
        }
        failure?.Throw();
    }

    /// <summary>
    /// Runs the queue in FIFO order until it is empty (R9.2). A write made while
    /// a drain is active only appends its entries and returns (R9.3), so
    /// delivery never recurses on the call stack. While a library publication
    /// on this thread holds the drain, the drain waits until it returns (R15.2). Entries run untracked (R5.8).
    /// An entry of an owner that published Disposed is dropped (R9.5).
    /// </summary>
    /// <remarks>
    /// A failing delivery does not stop the drain: the first failure is thrown
    /// from this call once the queue is empty, as a hand-written setter's
    /// caller sees it (R16.10). The drain's bound owner is the owner that its
    /// starting write committed first (R19.11); a write made during the drain
    /// does not change it. When the bound is on and one entry is processed more
    /// than 10,000 times, the rest of the queue is abandoned and
    /// <see cref="ReactiveOverflowException"/> is thrown instead (R9.6).
    /// </remarks>
    internal static void Drain()
    {
        if (s_draining)
        {
            s_drainOwner = null;
            return;
        }
        // A library publication holds the drain until it returns (R15.2).
        if (t_holdDepth > 0)
        {
            if (s_drainOwner is not null) s_drainOwnerHeld = true;
            return;
        }
        var bound = s_drainOwner;
        s_drainOwner = null;
        s_drainOwnerHeld = false;
        if (Next() is not { } first)
        {
            CloseCounts();
            return;
        }
        s_draining = true;
        var savedTracker = t_tracker;
        t_tracker = null;
        // R9.6: a cycle detector counts repetitions of one entry. One write that
        // fans out to many distinct entries is finite and is never cut; an
        // entry that keeps coming back is. The bound applies only when the
        // bound owner's diagnostics are on. A producer flush under the
        // publication hold that deferred this drain counted for it already.
        OpenCounts(bound);
        ExceptionDispatchInfo? firstFailure = null;
        ReactiveOverflowException? overflow;
        try
        {
            for (var entry = first; entry is not null; entry = Next())
            {
                Dequeued(entry);
                // Past the bound, also when a producer flush inside the last
                // delivery passed it (R9.8), the entry is not delivered.
                if (!CountDelivery(entry)) break;
                if (entry.Owner is { Disposing: true }) continue;
                try
                {
                    entry.Run();
                }
                catch (Exception error)
                {
                    firstFailure ??= ExceptionDispatchInfo.Capture(error);
                }
            }
        }
        finally
        {
            overflow = s_drainOverflow;
            CloseCounts();
            // An abandoned rest of the queue (the development overflow) leaves no pending count behind.
            if (overflow is not null)
            {
                while (Next() is { } abandoned) Dequeued(abandoned);
            }
            s_draining = false;
            t_tracker = savedTracker;
        }
        if (overflow is not null) throw overflow;
        firstFailure?.Throw();
    }

    /// <summary>Takes the next entry off the queue, or returns null when it is empty.</summary>
    private static QueueEntry? Next()
    {
        lock (s_gate)
        {
            while (s_head < s_queue.Count)
            {
                var entry = s_queue[s_head];
                s_queue[s_head++] = null;
                if (entry is not null) return entry;
            }
            s_queue.Clear();
            s_head = 0;
            return null;
        }
    }

    /// <summary>Counts one delivery of the active drain (R9.6, R9.8). Returns false when the entry passed the bound.</summary>
    private static bool CountDelivery(QueueEntry entry)
    {
        if (s_drainOverflow is not null) return false;
        var counts = s_drainCounts;
        if (counts is null) return true;
        if (!counts.TryGetValue(entry.Identity, out var repetition))
        {
            repetition = new Repetition(entry.Key);
            counts.Add(entry.Identity, repetition);
            s_drainRepetitions!.Add(repetition);
        }
        repetition.Count++;
        if (repetition.Count <= DrainLimit) return true;
        s_drainOverflow = new ReactiveOverflowException(OverflowMessage(s_drainRepetitions!));
        return false;
    }

    /// <summary>The R9.6 message: the repeated entries, most repeated first (ties in first-delivery order), at most ten.</summary>
    private static string OverflowMessage(List<Repetition> repetitions)
    {
        var repeats = repetitions
            .Where(static repetition => repetition.Count > 1)
            .OrderByDescending(static repetition => repetition.Count)
            .Take(10)
            .Select(static repetition =>
                $"{repetition.Key} x{repetition.Count.ToString(CultureInfo.InvariantCulture)}");
        return $"Reactive drain processed one entry more than {DrainLimit.ToString(CultureInfo.InvariantCulture)} times; cycle involving: {string.Join(", ", repeats)}";
    }

    /// <summary>
    /// Producer order (R9.8): before <paramref name="owner"/> sends a message
    /// outside the graph, delivers in queue order the queued announcements up
    /// to and including the owner's last one. The end is found again after each
    /// delivery, so an announcement of the owner that an observer queues during
    /// the flush also precedes the send. Command raises and reaction runs keep
    /// their places. With nothing of the owner queued it costs one lookup, as
    /// for a sender that is no node owner (a form or a collection).
    /// </summary>
    /// <remarks>
    /// The deliveries run untracked (R5.8). Each counts toward the bound of the
    /// active drain, or of the drain that a publication holds; at the bound
    /// the entry stays queued, and the drain throws the overflow (R9.6). A
    /// failing delivery goes to the stream-fed route, because the flush runs
    /// inside the send of its owner, which is no caller of the delivery. Flushes nest at most 32 deep; past that depth the
    /// entries keep their queue order for the drain. A thread without the drain
    /// waits for it, only when the owner has an announcement queued (R18.8).
    /// Returns false when that wait is refused: the announcements stay queued.
    /// </remarks>
    internal static bool FlushProducer(object owner)
    {
        FlushObserver?.Invoke(owner);
        if (!IsQueued(owner)) return true;
        if (!EnterDrain()) return false;
        try
        {
            if (s_flushDepth < FlushDepthLimit) DeliverQueued(owner);
        }
        finally
        {
            ExitDrain();
        }
        return true;
    }

    private static bool IsQueued(object owner)
    {
        lock (s_gate) return s_queuedAnnouncements.ContainsKey(owner);
    }

    private static void DeliverQueued(object owner)
    {
        // Outside a drain, the entries belong to the drain that a publication
        // holds, so the flush counts them for that drain (R9.6, R9.8).
        if (!s_draining && t_holdDepth > 0) OpenCounts(s_drainOwner);
        var savedTracker = t_tracker;
        t_tracker = null;
        s_flushDepth++;
        try
        {
            // One entry at a time: a nested flush (a delivery that makes another
            // direct send) sees the rest in order.
            for (var i = s_head; i < s_queue.Count && IsQueued(owner); i++)
            {
                QueueEntry? entry;
                lock (s_gate) entry = s_queue[i];
                if (entry is null || !entry.IsAnnouncement) continue;
                if (!CountDelivery(entry)) break;
                lock (s_gate) s_queue[i] = null;
                Dequeued(entry);
                if (entry.Owner is { Disposing: true }) continue;
                try
                {
                    entry.Run();
                }
                catch (Exception error)
                {
                    DiscardStreamFed(error);
                }
            }
        }
        finally
        {
            s_flushDepth--;
            t_tracker = savedTracker;
        }
    }

    // ── The graph release (R17) ──────────────────────────────────────────────

    /// <summary>
    /// Removes every edge to and from <paramref name="node"/>, a node of a disposed
    /// owner, and drops its function (R17.1). It keeps its last value for readers
    /// (R5.6). A consumer that read it keeps its own value and loses this
    /// dependency, so nothing of another view-model refers to the node.
    /// </summary>
    internal static void ReleaseNode(ReactiveNode node)
    {
        lock (s_gate)
        {
            if (node.Released) return;
            node.Released = true;
            node.Publish = null;
            foreach (var observer in node.Observers) observer.DropSource(node);
            node.Observers.Clear();
            if (node is not DerivedNode derived) return;
            derived.FrameObservers = 0;
            ReleaseConsumer(derived);
            s_pendingDerived.Remove(derived);
            derived.DropFunction();
        }
    }

    /// <summary>Removes <paramref name="node"/> from the reads of a consumer. Returns its position, or -1.</summary>
    internal static int RemoveSource(IReadOnlyList<ReactiveNode> sources, ReactiveNode node)
    {
        // The reads of a run are a list; a consumer without reads has an empty array.
        if (sources is not List<ReactiveNode> list) return -1;
        var index = list.IndexOf(node);
        if (index >= 0) list.RemoveAt(index);
        return index;
    }

    // ── Test seams ───────────────────────────────────────────────────────────

    /// <summary>Test seam: sees the sending object of each producer flush (R9.8). Null outside tests.</summary>
    internal static Action<object>? FlushObserver { get; set; }

    /// <summary>The number of queued announcement entries of <paramref name="owner"/> (R9.8).</summary>
    internal static int QueuedAnnouncements(INodeOwner owner)
        => s_queuedAnnouncements.TryGetValue(owner, out var count) ? count : 0;

    /// <summary>The number of entries in the queue that are not delivered yet.</summary>
    internal static int QueuedEntries
    {
        get
        {
            var count = 0;
            for (var i = s_head; i < s_queue.Count; i++)
            {
                if (s_queue[i] is not null) count++;
            }
            return count;
        }
    }

    /// <summary>
    /// True when no epoch, settle, drain, flush, frame or scope is open, and
    /// nothing is bound or queued. Marked nodes may wait for the next settle:
    /// a read outside a settle that changes a node marks its dependents.
    /// </summary>
    internal static bool IsIdle
        => !HoldsDrain && s_requests.Count == 0 && s_epoch is null && !s_settling && !s_draining && s_flushDepth == 0 && s_drainOwner is null &&
           !s_epochOwnerSet && s_queue.Count == 0 && s_queuedAnnouncements.Count == 0 &&
           t_tracker is null && t_evaluationDepth == 0 && t_changeDepth == 0 && !t_inSettle &&
           !s_drainOwnerHeld && !s_drainCountsOpen && t_operationDepth == 0 && t_holdDepth == 0 &&
           t_deferredNatives is not { Count: > 0 };

    // ── Types ────────────────────────────────────────────────────────────────

    /// <summary>The reads of one run of a frame. They also count for <paramref name="enclosing"/>, when there is one (R10.2).</summary>
    private sealed class Tracker(IReactiveConsumer consumer, Tracker? enclosing)
    {
        internal IReactiveConsumer Consumer { get; } = consumer;
        internal Tracker? Enclosing { get; } = enclosing;

        /// <summary>The generation of a frame when the run began (<see cref="ReactiveFrame.Generation"/>).</summary>
        internal int Generation { get; } = (consumer as ReactiveFrame)?.Generation ?? 0;
        internal List<ReactiveNode> Recorded { get; } = [];
        internal List<long> Versions { get; } = [];
        internal HashSet<ReactiveNode> Seen { get; } = new(ReferenceComparer.Instance);
    }

    /// <summary>The frame of <see cref="Probe"/>. It is released before anything can settle.</summary>
    private sealed class ProbeFrame() : ReactiveFrame(ReactiveFrameKind.Reaction)
    {
        internal override QueueEntry? Affected() => null;
    }

    /// <summary>The nodes that one write, or one change scope, touches.</summary>
    private sealed class Epoch(long id)
    {
        internal long Id { get; } = id;
        internal List<ReactiveNode> Touched { get; } = [];
    }

    /// <summary>How often the active drain processed one entry (R9.6).</summary>
    private sealed class Repetition(string key)
    {
        internal string Key { get; } = key;
        internal int Count { get; set; }
    }
}
