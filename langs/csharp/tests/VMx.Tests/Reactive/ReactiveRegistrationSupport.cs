using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Hierarchical;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;

namespace VMx.Tests.Reactive;

/// <summary>A component that registers its state through the helpers of the base (R3, §4.3).</summary>
internal class RegisteringVM(string name, IMessageHub hub, IDispatcher? dispatcher = null, bool background = false)
    : ComponentVMBase(name, hub, dispatcher ?? new TestDispatcher(), background: background)
{
    public override ViewModelType Type => ViewModelType.Component;
}

/// <summary>A view-model with one registered state <see cref="N"/>.</summary>
internal sealed class SourceVM : RegisteringVM
{
    private readonly State<int> _n;

    internal SourceVM(IMessageHub hub, string name = "source", int initial = 1) : base(name, hub)
        => _n = ObservableState(nameof(N), initial);

    public int N
    {
        get => _n.Value;
        set => _n.Value = value;
    }
}

/// <summary>
/// A view-model whose computed <see cref="Twice"/> reads another view-model's
/// state: it is announced only once this view-model is activated.
/// </summary>
internal sealed class ReaderVM : RegisteringVM
{
    private readonly Computed<int> _twice;

    internal ReaderVM(
        IMessageHub hub, SourceVM source, string name = "reader", IDispatcher? dispatcher = null, bool background = false)
        : base(name, hub, dispatcher, background)
    {
        Source = source;
        _twice = Computed(nameof(Twice), EvaluateTwice);
    }

    internal SourceVM Source { get; }

    /// <summary>The evaluations, <c>eval:&lt;n&gt;</c>, and the construct hook, in order.</summary>
    internal List<string> Log { get; } = [];

    public int Twice => _twice.Value;

    private int EvaluateTwice()
    {
        Log.Add($"eval:{Source.N}");
        return Source.N * 2;
    }

    protected override void OnConstruct()
    {
        Log.Add("onConstruct");
        base.OnConstruct();
    }
}

/// <summary>A pair of states and a computed over them (the prototype's <c>Pair</c>).</summary>
internal sealed class PairVM : RegisteringVM
{
    private readonly State<int> _a;
    private readonly State<string> _b;
    private readonly Computed<string> _label;

    internal PairVM(IMessageHub hub, string name = "pair") : base(name, hub)
    {
        _a = ObservableState(nameof(A), 1);
        _b = ObservableState(nameof(B), "x");
        _label = Computed(nameof(Label), () =>
        {
            Calls++;
            return $"{B}{A}";
        });
    }

    internal int Calls { get; set; }

    public int A
    {
        get => _a.Value;
        set => _a.Value = value;
    }

    public string B
    {
        get => _b.Value;
        set => _b.Value = value;
    }

    public string Label => _label.Value;
}

/// <summary>A composite whose population a test attaches outside a construct (spec/06 §6).</summary>
internal sealed class PopulatedComposite(string name, IMessageHub hub)
    : CompositeVMBase<IComponentVM>(name, hub, new TestDispatcher())
{
    internal void Populate(params IComponentVM[] children) => AttachPopulation(children);
}

/// <summary>A group whose population a test attaches outside a construct (spec/07 §5).</summary>
internal sealed class PopulatedGroup(string name, IMessageHub hub)
    : GroupVMBase<IComponentVM>(name, hub, new TestDispatcher())
{
    internal void Populate(params IComponentVM[] children) => AttachPopulation(children);
}

/// <summary>A tree node with a computed over a shared source (spec/18).</summary>
internal sealed class TreeNodeVM : HierarchicalVM<int, TreeNodeVM>
{
    private readonly Computed<int> _scaled;

    internal TreeNodeVM(
        int model, SourceVM source, IMessageHub hub, Func<TreeNodeVM, IEnumerable<TreeNodeVM>>? children = null)
        : base(model, children ?? (_ => []), hub, new TestDispatcher(), $"node{model}")
        => _scaled = Computed(nameof(Scaled), () => source.N * Model);

    public override ViewModelType Type => ViewModelType.Component;

    public int Scaled => _scaled.Value;
}

internal static class ReactiveRegistrationExtensions
{
    /// <summary>The local names of <paramref name="vm"/> other than the lifecycle's <c>Status</c> and <c>IsConstructed</c>.</summary>
    internal static List<string> LocalComputedNames(this IComponentVM vm)
    {
        var names = new List<string>();
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName is not (nameof(IComponentVM.Status) or nameof(IComponentVM.IsConstructed)))
                names.Add(args.PropertyName!);
        };
        return names;
    }

    /// <summary>True when <paramref name="vm"/> is activated (R4).</summary>
    internal static bool IsActivated(this ComponentVMBase vm) => ((IReactiveHost)vm).IsActivated;
}
