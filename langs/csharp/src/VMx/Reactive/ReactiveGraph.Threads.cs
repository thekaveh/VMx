using VMx.Internal;

namespace VMx.Reactive;

// The threads of the graph (R18, ADR-0234 §2.6 rule 4). One thread at a time
// holds the drain: it writes, settles, delivers and stores evaluations. Another
// thread waits for it to write, as an edge of the wait-for graph, and reads
// without it. A wait that would close a cycle is refused: the write commits at
// once and leaves the settle to the holder.
internal static partial class ReactiveGraph
{
    /// <summary>
    /// Guards the drain's holder, the queue, and the values, versions, marks and
    /// edges of the nodes, which a thread without the drain reads and commits. It is
    /// also the resource of a wait for the drain. A leaf lock: no user code, no
    /// send and no other lock but the wait-for graph's runs under it (R18.3).
    /// </summary>
    private static readonly object s_gate = new();

    // The thread that holds the drain, 0 for none, and its nested holds. Written under s_gate.
    private static volatile int s_holder;
    private static int s_holds;

    /// <summary>The commits of threads without the drain, which the next settle takes over. Guarded by s_gate.</summary>
    private static readonly List<Action> s_requests = [];

    /// <summary>The nodes that this thread evaluates without the drain, outermost first: a read of one closes a cycle (R16.8).</summary>
    [ThreadStatic] private static List<DerivedNode>? t_foreign;

    /// <summary>Test seam: the resource that a wait for the drain names.</summary>
    internal static object DrainResource => s_gate;

    /// <summary>The lock of the node values; see <see cref="s_gate"/>.</summary>
    internal static object Gate => s_gate;

    /// <summary>True when this thread holds the drain.</summary>
    internal static bool HoldsDrain => s_holder == Environment.CurrentManagedThreadId;

    // ── Holding the drain (R18.1, R18.2) ────────────────────────────────────

    /// <summary>Takes the drain when no other thread holds it. Pair it with <see cref="ExitDrain"/>.</summary>
    internal static bool TryEnterDrain()
    {
        var caller = Environment.CurrentManagedThreadId;
        lock (s_gate)
        {
            if (s_holder != 0 && s_holder != caller) return false;
            s_holder = caller;
            s_holds++;
            return true;
        }
    }

    /// <summary>
    /// Takes the drain, after the thread that holds it released it. Returns false
    /// when that wait would close a wait-for cycle. Call it with no VMx lock held.
    /// Pair it with <see cref="ExitDrain"/>.
    /// </summary>
    private static bool EnterDrain()
    {
        var caller = Environment.CurrentManagedThreadId;
        var waited = false;
        lock (s_gate)
        {
            try
            {
                while (s_holder != 0 && s_holder != caller)
                {
                    if (!WaitForGraph.Shared.TryBeginWait(s_gate, s_holder, caller)) return false;
                    waited = true;
                    Monitor.Wait(s_gate);
                }
            }
            finally
            {
                if (waited) WaitForGraph.Shared.EndWait(caller);
            }
            s_holder = caller;
            s_holds++;
            return true;
        }
    }

    /// <summary>
    /// Ends one hold. The outermost one first delivers what another thread appended
    /// meanwhile; a failure there has no caller and goes to the stream-fed route.
    /// With <paramref name="deliver"/> false, the operation around the call delivers.
    /// </summary>
    internal static void ExitDrain(bool deliver = true)
    {
        while (true)
        {
            lock (s_gate)
            {
                if (s_holds > 1 || !deliver || !DeliversAtReturn || t_holdDepth > 0 || s_head >= s_queue.Count)
                {
                    if (--s_holds > 0) return;
                    s_holder = 0;
                    WaitForGraph.Shared.ReleaseWaiters(s_gate);
                    Monitor.PulseAll(s_gate);
                    return;
                }
            }
            try
            {
                Drain();
            }
            catch (Exception error)
            {
                DiscardStreamFed(error);
            }
        }
    }

    /// <summary>Runs <paramref name="body"/> while this thread holds the drain, or without it when the wait for it is refused.</summary>
    internal static void WithDrain(Action body)
    {
        var held = EnterDrain();
        try
        {
            body();
        }
        finally
        {
            if (held) ExitDrain();
        }
    }

    /// <summary>
    /// Appends <paramref name="run"/> to the queue of another thread's drain, behind
    /// what is queued. Returns false when no other thread holds the drain.
    /// </summary>
    internal static bool TryAppend(INodeOwner? owner, string key, Action run)
    {
        lock (s_gate)
        {
            if (s_holder == 0 || HoldsDrain) return false;
            s_queue.Add(new QueueEntry(owner, key, new object(), isAnnouncement: false, run));
            return true;
        }
    }

    // ── Commits without the drain (R18.2) ───────────────────────────────────

    /// <summary>
    /// Records a commit that this thread makes without the drain, after the caller
    /// stored it: the version grows, the dependents are marked, and the next settle
    /// takes the settled outcome from <paramref name="keepSnapshot"/>. Call it under
    /// <see cref="s_gate"/>.
    /// </summary>
    private static void CommitWithoutDrain(ReactiveNode node, Action? keepSnapshot)
    {
        var version = node.Version;
        node.Version++;
        MarkObservers(node, withoutDrain: true);
        s_requests.Add(() =>
        {
            OpenEpoch();
            NoteCommit(node);
            if (node.SnapshotEpoch != s_epoch!.Id)
            {
                node.SnapshotEpoch = s_epoch.Id;
                node.SnapshotVersion = version;
                node.SnapshotError = null;
                node.SnapshotEvaluated = true;
                keepSnapshot?.Invoke();
                s_epoch.Touched.Add(node);
            }
            // A node that the holder evaluated meanwhile is marked again.
            MarkObservers(node);
        });
    }

    /// <summary>The settle takes over the commits that other threads made without the drain.</summary>
    private static void TakeRequests()
    {
        lock (s_gate)
        {
            foreach (var take in s_requests) take();
            s_requests.Clear();
        }
    }

    /// <summary>
    /// Settles the commits that this thread made without the drain: the thread that
    /// holds it settles them in queue order (R18.2), or this one when it is free now.
    /// </summary>
    private static void SettleOrRequest()
    {
        while (!TryAppend(null, "settle request", static () =>
        {
            Settle();
            Drain();
        }))
        {
            if (!TryEnterDrain()) continue;
            try
            {
                Settle();
                Drain();
            }
            finally
            {
                ExitDrain();
            }
            return;
        }
    }

    // ── Reads without the drain (R18.4) ─────────────────────────────────────

    /// <summary>
    /// Reads <paramref name="node"/>, which another thread's drain can change: the
    /// stored value of a clean node, or else the result of its function, which this
    /// thread runs and does not store. The enclosing frame records the read.
    /// </summary>
    internal static T ReadWithoutDrain<T>(DerivedNode<T> node, bool track)
    {
        Func<T?, T> evaluate;
        T previous;
        lock (s_gate)
        {
            if (node.TryGetClean(out var value, out evaluate!))
            {
                if (track) Track(node);
                return value;
            }
            previous = value;
        }
        var open = t_foreign ??= [];
        if (open.Contains(node))
        {
            if (track) Track(node);
            throw new ReactiveCycleException($"{node.Label} was read during its own evaluation");
        }
        open.Add(node);
        var saved = t_tracker;
        t_tracker = null;
        t_evaluationDepth++;
        try
        {
            return evaluate(previous);
        }
        finally
        {
            t_evaluationDepth--;
            t_tracker = saved;
            open.RemoveAt(open.Count - 1);
            LeftEvaluation();
            if (track) Track(node);
        }
    }
}
