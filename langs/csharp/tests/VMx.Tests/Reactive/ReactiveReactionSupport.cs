using VMx.Reactive;
using VMx.Services;

namespace VMx.Tests.Reactive;

// R12, R13.1 to R13.3, R17: support for the phase 6 tests of the reactions and
// of the construct, destruct and dispose sequences.

/// <summary>
/// The prototype's <c>Host</c>: a view-model with the registered state <see cref="N"/>,
/// a log, and an optional step inside each hook.
/// </summary>
internal sealed class HostVM : RegisteringVM
{
    private readonly State<int> _n;

    internal HostVM(IMessageHub hub, string name = "host", IDispatcher? dispatcher = null, bool background = false)
        : base(name, hub, dispatcher, background)
        => _n = ObservableState(nameof(N), 0);

    public int N
    {
        get => _n.Value;
        set => _n.Value = value;
    }

    internal List<string> Log { get; init; } = [];

    /// <summary>The status, read untracked: a run that logs it does not follow it.</summary>
    internal string UntrackedStatus => ReactiveGraph.Untracked(() => Status.ToString());

    internal Action? WhileConstructing { get; set; }

    internal Action? WhileDestructing { get; set; }

    internal Action? WhileDisposing { get; set; }

    protected override void OnConstruct() => WhileConstructing?.Invoke();

    protected override void OnDestruct() => WhileDestructing?.Invoke();

    protected override void OnDispose() => WhileDisposing?.Invoke();
}

/// <summary>A resource that runs <c>onDispose</c> at its disposal.</summary>
internal sealed class Teardown(Action onDispose) : IDisposable
{
    public void Dispose() => onDispose();
}

internal static class ReactionSupport
{
    /// <summary>The number of nodes and frames that read the registered state or computed <paramref name="name"/> of <paramref name="vm"/>.</summary>
    internal static int ObserversOf(this RegisteringVM vm, string name) => vm.NodeOf(name).Observers.Count;

    /// <summary>The node of the registered state or computed <paramref name="name"/> of <paramref name="vm"/>.</summary>
    internal static ReactiveNode NodeOf(this RegisteringVM vm, string name)
        => ((IReactiveHost)vm).Registry!.Find(name)!.Value.Node;

    /// <summary>A step that throws <paramref name="message"/>.</summary>
    internal static Action Failing(string message) => () => throw new InvalidOperationException(message);
}
