using System.Collections.Concurrent;
#if NET
using System.Diagnostics.CodeAnalysis;
#endif
using System.Reactive.Concurrency;
using System.Reflection;
using VMx.Components;

namespace VMx.Reactive;

/// <summary>
/// The development diagnostics (R19): the reports, each made once per kind, class
/// and name in the process, and the checks of the later task (R19.12). They
/// change no value and no announcement. Each hook first reads the switch of the
/// view-model concerned (R19.11), so with it off nothing is reported, scheduled or
/// kept for that view-model.
/// </summary>
/// <remarks>
/// A check that calls user code runs only in the later task, never inside a read or
/// an activation. The waiting checks refer to their object weakly, so they extend
/// no lifetime. No user code runs under the lock.
/// </remarks>
internal static class ReactiveDiagnostics
{
    /// <summary>
    /// How long a later task waits on the default scheduler (ADR-0480). A timer
    /// thread with no delay can run a check between two statements of the caller.
    /// </summary>
    private static readonly TimeSpan s_defaultDelay = TimeSpan.FromMilliseconds(100);

    private static readonly ConcurrentDictionary<string, byte> s_reported = new(StringComparer.Ordinal);

    private static readonly object s_gate = new();

    // The checks of the next later task, in the order they were noted, and whether that task is scheduled. Guarded by s_gate.
    private static List<Action> s_waiting = [];
    private static bool s_scheduled;
    private static IScheduler s_scheduler = DefaultScheduler.Instance;

    /// <summary>
    /// The scheduler of the later tasks (R19.12). A set scheduler runs them with no
    /// delay. A change does not wait for a task of the replaced scheduler.
    /// </summary>
    internal static IScheduler Scheduler
    {
        get { lock (s_gate) return s_scheduler; }
        set
        {
            lock (s_gate)
            {
                s_scheduler = value;
                s_scheduled = false;
            }
        }
    }

    // ── Reports (R19.12) ────────────────────────────────────────────────────

    /// <summary>Forgets which reports were made.</summary>
    internal static void ResetReports() => s_reported.Clear();

    /// <summary>
    /// Makes a report about <paramref name="owner"/> unless its switch is off or
    /// <paramref name="key"/> was reported already. Inside an evaluation frame the
    /// later task delivers it, because a handler can write there.
    /// </summary>
    private static void ReportOnce(INodeOwner? owner, string key, string message)
    {
        if (!ReactiveGraph.DevelopmentDiagnosticsFor(owner) || !s_reported.TryAdd(key, 0)) return;
        if (!ReactiveGraph.InEvaluation) ReactiveGraph.DeliverReport(message);
        else Later(() => ReactiveGraph.DeliverReport(message));
    }

    private static string ClassOf(INodeOwner owner) => ReactiveRegistration.ClassNameOf(owner.Target);

    // ── The later task (R19.12) ─────────────────────────────────────────────

    /// <summary>Adds a check of <paramref name="target"/>, which is dropped when the target is collected before.</summary>
    private static void Later<T>(T target, Action<T> check) where T : class
    {
        var weak = new WeakReference<T>(target);
        Later(() =>
        {
            if (weak.TryGetTarget(out var live)) check(live);
        });
    }

    /// <summary>Adds <paramref name="check"/> to the later task, and schedules the task when none is scheduled.</summary>
    private static void Later(Action check)
    {
        IScheduler scheduler;
        lock (s_gate)
        {
            s_waiting.Add(check);
            if (s_scheduled) return;
            s_scheduled = true;
            scheduler = s_scheduler;
        }
        scheduler.Schedule(ReferenceEquals(scheduler, DefaultScheduler.Instance) ? s_defaultDelay : TimeSpan.Zero, RunWaiting);
    }

    /// <summary>The later task. A check that throws does not stop the rest.</summary>
    private static void RunWaiting()
    {
        List<Action> checks;
        lock (s_gate)
        {
            checks = s_waiting;
            s_waiting = [];
            s_scheduled = false;
        }
        // No check runs during a settle of another thread (R18.1).
        ReactiveGraph.WithDrain(() =>
        {
            foreach (var check in checks)
            {
                try
                {
                    check();
                }
                catch (Exception)
                {
                    // A diagnostic does not fail its scheduler.
                }
            }
        });
    }

    // ── R19.1 Staleness ─────────────────────────────────────────────────────

    /// <summary>A read of the registered computed <paramref name="node"/> returned a value.</summary>
    internal static void NoteRead(DerivedNode node)
    {
        if (!ReactiveGraph.IsConsumerRead || node.CheckPending || node.Owner is not { Disposing: false } owner ||
            !ReactiveGraph.DevelopmentDiagnosticsFor(owner)) return;
        node.CheckPending = true;
        Later(node, CheckStaleness);
    }

    private static void CheckStaleness(DerivedNode node)
    {
        node.CheckPending = false;
        if (node.Owner is not { Disposing: false } owner || !ReactiveGraph.DevelopmentDiagnosticsFor(owner)) return;
        if (node.ChangedUntracked())
            ReportOnce(owner, $"stale:{ClassOf(owner)}.{node.Name}", $"{ClassOf(owner)}.{node.Name} changed without a tracked dependency");
    }

    // ── R19.2 Unpublished getters ───────────────────────────────────────────

    /// <summary><paramref name="host"/> was activated (R4.1 step 5).</summary>
    internal static void NoteActivation(IReactiveHost host)
    {
        if (ReactiveGraph.DevelopmentDiagnosticsFor(host)) Later(host, ProbeGetters);
    }

    private static void ProbeGetters(IReactiveHost host)
    {
        if (host.DisposalStarted || !ReactiveGraph.DevelopmentDiagnosticsFor(host)) return;
        foreach (var getter in OwnGetters(host.Target.GetType()))
        {
            if (host.Publishes(getter.Name)) continue;
            var reads = ReactiveGraph.Probe(() => getter.GetValue(host.Target), out _);
            if (reads.All(static node => node.IsImmutable)) continue;
            var name = $"{ReactiveRegistration.ClassNameOf(getter.DeclaringType!)}.{getter.Name}";
            ReportOnce(host, $"probe:{name}",
                $"{name} reads reactive state but is not published; register it with Computed(nameof({getter.Name}), ...)");
        }
    }

    /// <summary>The public getters that the classes below the first class of the <c>VMx</c> assembly declare, without the library's names.</summary>
#if NET
    [UnconditionalSuppressMessage("Trimming", "IL2070", Justification = "A getter that the trimmer removed is not probed. The diagnostic is off in production.")]
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "As above.")]
#endif
    private static IEnumerable<PropertyInfo> OwnGetters(Type type)
    {
        var library = ReactiveLibraryNames.NamesOf(type);
        var seen = new HashSet<string>(StringComparer.Ordinal);
        for (var current = type; current is not null && current.Assembly != typeof(ComponentVMBase).Assembly; current = current.BaseType)
        {
            foreach (var property in current.GetProperties(BindingFlags.Public | BindingFlags.Instance | BindingFlags.DeclaredOnly))
            {
                // An override is probed once, as the most derived class declares it. An indexer fails its probe, which reads nothing.
                if (property.GetGetMethod() is not null && !library.Contains(property.Name) && seen.Add(property.Name)) yield return property;
            }
        }
    }

    // ── R19.3 Hand-written notification ─────────────────────────────────────

    /// <summary>
    /// <paramref name="source"/> sends <paramref name="name"/> outside the graph,
    /// through <c>NotifyPropertyChanged</c> or <c>RaisePropertyChanged</c>.
    /// </summary>
    internal static void NoteSend(IComponentVM source, string name)
    {
        var host = ReactiveActivation.HostOf(source) ?? source.GetOwnershipIdentity() as IReactiveHost;
        if (host?.Publishes(name) != true || !ReactiveGraph.DevelopmentDiagnosticsFor(host)) return;
        ReportOnce(host, $"notify:{ClassOf(host)}.{name}",
            $"{ClassOf(host)}.{name}: hand-written NotifyPropertyChanged of a registered name; delete it");
    }

    // ── R19.6 Reactive errors in predicates ─────────────────────────────────

    /// <summary>The predicate of <paramref name="command"/> threw <paramref name="error"/> and reads as false.</summary>
    internal static void NotePredicateFailure(ITrackedCommand command, Exception error)
    {
        if (error is not (ReactiveWriteException or ReactiveCycleException)) return;
        var owner = command.Frame(owner: null)?.Owner;
        var type = owner is null ? command.ClassName : ClassOf(owner);
        ReportOnce(owner, $"predicate:{type}:{error.GetType().Name}",
            $"{type}: a command predicate raised {error.GetType().Name} ({error.Message}); it reads as false");
    }

    // ── R19.7 Writes to a view-model that is not activated ──────────────────

    /// <summary>A registered write or an invalidation of <paramref name="owner"/> was accepted.</summary>
    internal static void NoteWrite(INodeOwner? owner)
    {
        if (owner is not IReactiveHost host || !IsInactive(host) || host.Registry!.CheckPending ||
            !ReactiveGraph.DevelopmentDiagnosticsFor(host)) return;
        host.Registry.CheckPending = true;
        Later(host, CheckActivation);
    }

    private static bool IsInactive(IReactiveHost host)
        => !host.IsActivated && !host.DisposalStarted && host.Registry is { HasComputeds: true };

    private static void CheckActivation(IReactiveHost host)
    {
        host.Registry!.CheckPending = false;
        if (!IsInactive(host)) return;
        var names = string.Join(", ", host.Registry!.Computeds().Select(static node => node.Name));
        ReportOnce(host, $"inactive:{ClassOf(host)}",
            $"{ClassOf(host)}: registered state changed while the view-model was not activated, so its computeds ({names}) " +
            "were not announced; construct, bind, own or contain it, or call ReactiveGraph.Activate()");
    }

    // ── R19.8 Equal keys ────────────────────────────────────────────────────

    /// <summary>A keyed driver of <paramref name="owner"/> loads only because its comparer finds <paramref name="next"/> different from <paramref name="started"/>.</summary>
    internal static void NoteKeyDifference<TKey>(INodeOwner owner, TKey started, TKey next, bool defaultComparer)
    {
        if (!ReactiveGraph.DevelopmentDiagnosticsFor(owner) || !SameStructure(started, next)) return;
        var type = ClassOf(owner);
        if (defaultComparer)
            ReportOnce(owner, $"keyed:{type}",
                $"{type}: a keyed resource reloaded because Key returned a new object that is structurally equal to the previous key; " +
                "use a record key, or pass a Comparer such as SequenceEqualityComparer<TItem>");
        else
            ReportOnce(owner, $"keyed-structural:{type}",
                $"{type}: a keyed resource reloaded with a key that is structurally equal to the key of its last load, because its " +
                "Comparer reported a difference; pass a Comparer that compares the nested values, or a primitive key");
    }

    private static bool SameStructure(object? a, object? b)
    {
        try
        {
            return StructuralEquality.Equal(a, b, atLimit: false);
        }
        catch (Exception)
        {
            // A getter of the key threw: the comparison decides nothing.
            return false;
        }
    }

    // ── R19.9 Late state ────────────────────────────────────────────────────

    /// <summary>State <paramref name="name"/> was registered on <paramref name="host"/> after its activation (R3.13).</summary>
    internal static void NoteLateState(IReactiveHost host, string name)
        => ReportOnce(host, $"late-state:{ClassOf(host)}",
            $"{ClassOf(host)}: state {name} registered after activation; readers in other view-models that read it before are not " +
            "refreshed. Register state in the constructor");
}

/// <summary>One node that the last evaluation of a computed read (R19.4).</summary>
/// <param name="Owner">The view-model that owns the node, or the node itself when it has none.</param>
/// <param name="Name">The registered or library name of the node.</param>
internal sealed record ExplainEntry(object Owner, string Name);
