using VMx.Builders;
using VMx.Components;
using VMx.Services;

namespace VMx.Composites;

/// <summary>
/// Immutable fluent builder for <see cref="CompositeVM{VM}"/> (non-modeled).
/// Each setter returns a new builder instance (BLD-001).
/// Use <c>CompositeVM&lt;VM&gt;.Builder()</c> to start.
/// </summary>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public sealed class CompositeVMBuilder<VM>
    where VM : class, IComponentVM
{
    // The builder state is the options record: the same twelve values, as named
    // properties, that the options factory takes (ADR-0055).
    private readonly CompositeVMOptions<VM> _state;

    /// <summary>Empty starting builder.</summary>
    public static readonly CompositeVMBuilder<VM> Empty = new(new CompositeVMOptions<VM>());

    internal CompositeVMBuilder(CompositeVMOptions<VM> state) => _state = state;

    /// <summary>Sets the required Name.</summary>
    public CompositeVMBuilder<VM> Name(string name) => new(_state with { Name = name ?? _state.Name });

    /// <summary>Sets the optional Hint (default: "").</summary>
    public CompositeVMBuilder<VM> Hint(string hint) => new(_state with { Hint = hint ?? _state.Hint });

    /// <summary>Sets the required Services (hub + dispatcher).</summary>
    public CompositeVMBuilder<VM> Services(IMessageHub hub, IDispatcher dispatcher)
        => new(_state with { Hub = hub ?? _state.Hub, Dispatcher = dispatcher ?? _state.Dispatcher });

    /// <summary>
    /// Sets the required Services by resolving <see cref="IMessageHub"/> and
    /// <see cref="IDispatcher"/> from <paramref name="serviceProvider"/>.
    /// Use with <c>services.AddVMx()</c>.
    /// </summary>
    public CompositeVMBuilder<VM> Services(IServiceProvider serviceProvider)
    {
        var (hub, dispatcher) = BuilderServices.Resolve(serviceProvider);
        return Services(hub, dispatcher);
    }

    /// <summary>
    /// Sets the required children factory. The factory is invoked lazily on
    /// Construct. For a composite with no initial children, pass
    /// <c>() =&gt; Array.Empty&lt;VM&gt;()</c> (per spec/10 §3 / ADR-0035).
    /// </summary>
    public CompositeVMBuilder<VM> Children(Func<IEnumerable<VM>> factory)
        => new(_state with { Children = factory ?? _state.Children });

    /// <summary>
    /// Sets an optional selector that picks the initial <c>Current</c> child during
    /// construct. The selector runs after all children reach <c>Constructed</c> and
    /// before the composite itself transitions to <c>Constructed</c>. Another
    /// thread's membership transaction never makes the assignment throw or wait.
    /// A <see langword="null"/> result or a value that is not a committed child
    /// leaves <c>Current</c> at its prior value (initially <see langword="null"/>).
    /// No notification fires. The same holds while the composite is being
    /// disposed. A child that an add or population has attached but not yet
    /// admitted is not committed yet. On a thread that owns an uncommitted
    /// membership transaction of the composite, the assignment is a no-op even
    /// for a committed child. See ADR-0042, ADR-0165, ADR-0173 and spec/06
    /// §3.2 and §4.3 (COMP-025).
    /// </summary>
    public CompositeVMBuilder<VM> Current(Func<IEnumerable<VM>, VM?> selector)
        => new(_state with { Current = selector ?? _state.Current });

    /// <summary>
    /// Sets an optional callback invoked synchronously after every <c>Current</c>
    /// transition, AFTER the state is updated and the hub publishes
    /// <c>PropertyChangedMessage("Current")</c>. Receives the new <c>Current</c>
    /// value (which may be <see langword="null"/>). The callback also fires for
    /// the initial assignment driven by <see cref="Current"/>. See ADR-0042 and
    /// spec/06 §3.2 (COMP-026).
    /// </summary>
    public CompositeVMBuilder<VM> OnCurrentChanged(Action<VM?> callback)
        => new(_state with { OnCurrentChanged = callback ?? _state.OnCurrentChanged });

    /// <summary>Enables async selection dispatch via the foreground scheduler.</summary>
    public CompositeVMBuilder<VM> AsyncSelection(bool asyncSelection)
        => new(_state with { AsyncSelection = asyncSelection });

    /// <summary>
    /// When <see langword="true"/>, children added via Add or Insert after the composite
    /// reaches Constructed are automatically constructed before the CollectionChanged event fires.
    /// Default is <see langword="false"/> for backwards compatibility.
    /// </summary>
    public CompositeVMBuilder<VM> AutoConstructOnAdd(bool autoConstructOnAdd)
        => new(_state with { AutoConstructOnAdd = autoConstructOnAdd });

    /// <summary>
    /// Sets the order in which destruct and dispose walk the children
    /// (default: <see cref="ChildOrder.Insertion"/>). <see cref="ChildOrder.Reverse"/>
    /// tears down the last child first; construct order is unchanged (ADR-0161).
    /// </summary>
    public CompositeVMBuilder<VM> DestructOrder(ChildOrder order)
        => new(_state with { DestructOrder = order });

    /// <summary>Sets the optional OnConstruct lifecycle callback.</summary>
    public CompositeVMBuilder<VM> OnConstruct(Action callback)
        => new(_state with { OnConstruct = callback ?? _state.OnConstruct });

    /// <summary>Sets the optional OnDestruct lifecycle callback.</summary>
    public CompositeVMBuilder<VM> OnDestruct(Action callback)
        => new(_state with { OnDestruct = callback ?? _state.OnDestruct });

    /// <summary>
    /// Validates required fields and builds a <see cref="CompositeVM{VM}"/>.
    /// </summary>
    public CompositeVM<VM> Build()
    {
        BuilderValidationException.Require(_state.Name, "Name");
        BuilderValidationException.Require(_state.Hub, "Hub");
        BuilderValidationException.Require(_state.Dispatcher, "Dispatcher");
        BuilderValidationException.Require(_state.Children, "Children");

        return new CompositeVM<VM>(_state);
    }
}

/// <summary>
/// Immutable fluent builder for <see cref="CompositeVMOfM{M,VM}"/> (modeled).
/// Each setter returns a new builder instance (BLD-001).
/// Use <c>CompositeVMOfM&lt;M, VM&gt;.Builder()</c> to start.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public sealed class CompositeVMOfMBuilder<M, VM>
    where VM : class, IComponentVM
{
    // The builder state: the values the composite options record also holds, in
    // Shared, plus the two model-side factories. There is no public options
    // record for this variant (ADR-0055).
    internal sealed record State
    {
        public CompositeVMOptions<VM> Shared { get; init; } = new();
        public Func<IEnumerable<M>>? ChildrenModels { get; init; }
        public Func<M, VM>? ChildModelToChildViewModel { get; init; }
    }

    private readonly State _state;

    /// <summary>Empty starting builder.</summary>
    public static readonly CompositeVMOfMBuilder<M, VM> Empty = new(new State());

    internal CompositeVMOfMBuilder(State state) => _state = state;

    /// <summary>Sets the required Name.</summary>
    public CompositeVMOfMBuilder<M, VM> Name(string name)
        => new(_state with { Shared = _state.Shared with { Name = name ?? _state.Shared.Name } });

    /// <summary>Sets the optional Hint.</summary>
    public CompositeVMOfMBuilder<M, VM> Hint(string hint)
        => new(_state with { Shared = _state.Shared with { Hint = hint ?? _state.Shared.Hint } });

    /// <summary>Sets the required Services.</summary>
    public CompositeVMOfMBuilder<M, VM> Services(IMessageHub hub, IDispatcher dispatcher)
        => new(_state with
        {
            Shared = _state.Shared with
            {
                Hub = hub ?? _state.Shared.Hub,
                Dispatcher = dispatcher ?? _state.Shared.Dispatcher,
            },
        });

    /// <summary>
    /// Sets the required Services by resolving <see cref="IMessageHub"/> and
    /// <see cref="IDispatcher"/> from <paramref name="serviceProvider"/>.
    /// Use with <c>services.AddVMx()</c>.
    /// </summary>
    public CompositeVMOfMBuilder<M, VM> Services(IServiceProvider serviceProvider)
    {
        var (hub, dispatcher) = BuilderServices.Resolve(serviceProvider);
        return Services(hub, dispatcher);
    }

    /// <summary>Sets the required model factory.</summary>
    public CompositeVMOfMBuilder<M, VM> ChildrenModels(Func<IEnumerable<M>> factory)
        => new(_state with { ChildrenModels = factory ?? _state.ChildrenModels });

    /// <summary>Sets the required model→VM mapper.</summary>
    public CompositeVMOfMBuilder<M, VM> ChildModelToChildViewModel(Func<M, VM> mapper)
        => new(_state with { ChildModelToChildViewModel = mapper ?? _state.ChildModelToChildViewModel });

    /// <summary>
    /// Sets an optional selector that picks the initial <c>Current</c> child during
    /// construct. The selector runs after all children reach <c>Constructed</c> and
    /// before the composite itself transitions to <c>Constructed</c>. Another
    /// thread's membership transaction never makes the assignment throw or wait.
    /// A <see langword="null"/> result or a value that is not a committed child
    /// leaves <c>Current</c> at its prior value (initially <see langword="null"/>).
    /// No notification fires. The same holds while the composite is being
    /// disposed. A child that an add or population has attached but not yet
    /// admitted is not committed yet. On a thread that owns an uncommitted
    /// membership transaction of the composite, the assignment is a no-op even
    /// for a committed child. See ADR-0042, ADR-0165, ADR-0173 and spec/06
    /// §3.2 and §4.3 (COMP-025).
    /// </summary>
    public CompositeVMOfMBuilder<M, VM> Current(Func<IEnumerable<VM>, VM?> selector)
        => new(_state with { Shared = _state.Shared with { Current = selector ?? _state.Shared.Current } });

    /// <summary>
    /// Sets an optional callback invoked synchronously after every <c>Current</c>
    /// transition, AFTER the state is updated and the hub publishes
    /// <c>PropertyChangedMessage("Current")</c>. Receives the new <c>Current</c>
    /// value (which may be <see langword="null"/>). The callback also fires for
    /// the initial assignment driven by <see cref="Current"/>. See ADR-0042 and
    /// spec/06 §3.2 (COMP-026).
    /// </summary>
    public CompositeVMOfMBuilder<M, VM> OnCurrentChanged(Action<VM?> callback)
        => new(_state with { Shared = _state.Shared with { OnCurrentChanged = callback ?? _state.Shared.OnCurrentChanged } });

    /// <summary>Enables async selection dispatch.</summary>
    public CompositeVMOfMBuilder<M, VM> AsyncSelection(bool asyncSelection)
        => new(_state with { Shared = _state.Shared with { AsyncSelection = asyncSelection } });

    /// <summary>
    /// When <see langword="true"/>, children added via Add or Insert after the composite
    /// reaches Constructed are automatically constructed before the CollectionChanged event fires.
    /// Default is <see langword="false"/> for backwards compatibility.
    /// </summary>
    public CompositeVMOfMBuilder<M, VM> AutoConstructOnAdd(bool autoConstructOnAdd)
        => new(_state with { Shared = _state.Shared with { AutoConstructOnAdd = autoConstructOnAdd } });

    /// <summary>
    /// Sets the order in which destruct and dispose walk the children
    /// (default: <see cref="ChildOrder.Insertion"/>). <see cref="ChildOrder.Reverse"/>
    /// tears down the last child first; construct order is unchanged (ADR-0161).
    /// </summary>
    public CompositeVMOfMBuilder<M, VM> DestructOrder(ChildOrder order)
        => new(_state with { Shared = _state.Shared with { DestructOrder = order } });

    /// <summary>Sets the optional OnConstruct callback.</summary>
    public CompositeVMOfMBuilder<M, VM> OnConstruct(Action callback)
        => new(_state with { Shared = _state.Shared with { OnConstruct = callback ?? _state.Shared.OnConstruct } });

    /// <summary>Sets the optional OnDestruct callback.</summary>
    public CompositeVMOfMBuilder<M, VM> OnDestruct(Action callback)
        => new(_state with { Shared = _state.Shared with { OnDestruct = callback ?? _state.Shared.OnDestruct } });

    /// <summary>
    /// Validates required fields and builds a <see cref="CompositeVMOfM{M,VM}"/>.
    /// </summary>
    public CompositeVMOfM<M, VM> Build()
    {
        BuilderValidationException.Require(_state.Shared.Name, "Name");
        BuilderValidationException.Require(_state.Shared.Hub, "Hub");
        BuilderValidationException.Require(_state.Shared.Dispatcher, "Dispatcher");
        BuilderValidationException.Require(_state.ChildrenModels, "ChildrenModels");
        BuilderValidationException.Require(_state.ChildModelToChildViewModel, "ChildModelToChildViewModel");

        return new CompositeVMOfM<M, VM>(_state);
    }
}
