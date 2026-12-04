using VMx.Builders;
using VMx.Services;

namespace VMx.Hierarchical;

/// <summary>
/// Construction context passed to <see cref="HierarchicalVMBuilder{TModel, TVM}.VmFactory"/>.
/// Carries the validated constructor arguments produced by the builder so consumers
/// can wire their concrete <typeparamref name="TVM"/> subclass without having to
/// inspect the builder directly.
/// </summary>
/// <typeparam name="TModel">Domain model carried by the node.</typeparam>
/// <typeparam name="TVM">Concrete subclass type (recursive constraint per ADR-0028 §3.2).</typeparam>
/// <param name="Model">Domain model for the node being built.</param>
/// <param name="ChildrenFactory">Factory invoked with the new node to produce its children.</param>
/// <param name="Hub">Message hub for pub/sub.</param>
/// <param name="Dispatcher">Dispatcher for async/background work.</param>
/// <param name="Name">Optional VM name (defaults to <c>typeof(TVM).Name</c> when null).</param>
/// <param name="Hint">Optional display hint string (defaults to empty).</param>
/// <param name="EagerChildren">When true, this node materializes and constructs its children at construct time (per node, spec/18 §4).</param>
public sealed record HierarchicalVMConstructionContext<TModel, TVM>(
    TModel Model,
    Func<TVM, IEnumerable<TVM>> ChildrenFactory,
    IMessageHub Hub,
    IDispatcher Dispatcher,
    string? Name,
    string Hint,
    bool EagerChildren)
    where TVM : HierarchicalVM<TModel, TVM>;

/// <summary>
/// Immutable fluent builder for <see cref="HierarchicalVM{TModel, TVM}"/>.
/// Each setter returns a new builder instance (BLD-001).
/// See spec/10-builders.md §3 and ADR-0035 §2 H1 / H2.
///
/// Because <see cref="HierarchicalVM{TModel, TVM}"/> is <c>abstract</c> with a
/// <c>protected</c> constructor, consumers MUST supply a <see cref="VmFactory"/>
/// callback that knows how to instantiate their concrete subclass. The factory
/// receives a <see cref="HierarchicalVMConstructionContext{TModel, TVM}"/>
/// carrying the validated constructor arguments, e.g.
/// <code>
/// .VmFactory(ctx =&gt; new MyTreeNode(
///     ctx.Model, ctx.ChildrenFactory, ctx.Hub, ctx.Dispatcher,
///     ctx.Name, ctx.Hint, ctx.EagerChildren))
/// </code>
///
/// Note: there is no <c>WithDefaultServices()</c> Wither on the C# builder. Per
/// ADR-0035 §2 H2 that Wither is Python + TypeScript only — C# consumers must
/// call <see cref="Services(IMessageHub, IDispatcher)"/> explicitly.
/// </summary>
/// <typeparam name="TModel">Domain model carried by the node.</typeparam>
/// <typeparam name="TVM">Concrete subclass type (recursive constraint per ADR-0028 §3.2).</typeparam>
public sealed class HierarchicalVMBuilder<TModel, TVM>
    where TVM : HierarchicalVM<TModel, TVM>
{
    // The builder state. `TModel` may be a value type, so `ModelSet` records
    // whether Model was set, instead of comparing with null.
    private sealed record State
    {
        public TModel Model { get; init; } = default!;
        public bool ModelSet { get; init; }
        public Func<TVM, IEnumerable<TVM>>? ChildrenFactory { get; init; }
        public IMessageHub? Hub { get; init; }
        public IDispatcher? Dispatcher { get; init; }
        public Func<HierarchicalVMConstructionContext<TModel, TVM>, TVM>? VmFactory { get; init; }
        public string? Name { get; init; }
        public string Hint { get; init; } = "";
        public bool EagerChildren { get; init; }
    }

    private readonly State _state;

    /// <summary>Empty starting builder.</summary>
    public static readonly HierarchicalVMBuilder<TModel, TVM> Empty = new(new State());

    private HierarchicalVMBuilder(State state) => _state = state;

    /// <summary>Sets the required <c>Model</c> for this node.</summary>
    public HierarchicalVMBuilder<TModel, TVM> Model(TModel model)
        => new(_state with { Model = model, ModelSet = true });

    /// <summary>Sets the required children factory (parent -> child sequence).</summary>
    public HierarchicalVMBuilder<TModel, TVM> ChildrenFactory(Func<TVM, IEnumerable<TVM>> factory)
        => new(_state with { ChildrenFactory = factory ?? _state.ChildrenFactory });

    /// <summary>Sets the required services (hub + dispatcher).</summary>
    public HierarchicalVMBuilder<TModel, TVM> Services(IMessageHub hub, IDispatcher dispatcher)
        => new(_state with { Hub = hub ?? _state.Hub, Dispatcher = dispatcher ?? _state.Dispatcher });

    /// <summary>
    /// Sets the required Services by resolving <see cref="IMessageHub"/> and
    /// <see cref="IDispatcher"/> from <paramref name="serviceProvider"/>.
    /// Use with <c>services.AddVMx()</c>.
    /// </summary>
    public HierarchicalVMBuilder<TModel, TVM> Services(IServiceProvider serviceProvider)
    {
        var (hub, dispatcher) = BuilderServices.Resolve(serviceProvider);
        return Services(hub, dispatcher);
    }

    /// <summary>
    /// Sets the required concrete-VM factory. Because
    /// <see cref="HierarchicalVM{TModel, TVM}"/> is abstract, the builder needs
    /// to be told which concrete subclass to instantiate. The factory receives a
    /// <see cref="HierarchicalVMConstructionContext{TModel, TVM}"/> and returns
    /// the concrete <typeparamref name="TVM"/>.
    /// </summary>
    public HierarchicalVMBuilder<TModel, TVM> VmFactory(
        Func<HierarchicalVMConstructionContext<TModel, TVM>, TVM> factory)
        => new(_state with { VmFactory = factory ?? _state.VmFactory });

    /// <summary>Sets the optional <c>Name</c> (default: <c>typeof(TVM).Name</c>).</summary>
    public HierarchicalVMBuilder<TModel, TVM> Name(string name)
        => new(_state with { Name = name ?? _state.Name });

    /// <summary>Sets the optional <c>Hint</c> (default: empty string).</summary>
    public HierarchicalVMBuilder<TModel, TVM> Hint(string hint)
        => new(_state with { Hint = hint ?? _state.Hint });

    /// <summary>
    /// When <see langword="true"/>, the built node materializes and constructs
    /// its children at construct time (depth-first). The option applies to this
    /// node's children only. It continues deeper only through children that
    /// are eager themselves. Default is <see langword="false"/> (lazy).
    /// </summary>
    public HierarchicalVMBuilder<TModel, TVM> EagerChildren(bool eagerChildren)
        => new(_state with { EagerChildren = eagerChildren });

    /// <summary>
    /// Validates required fields and builds a concrete <typeparamref name="TVM"/>
    /// via the supplied <see cref="VmFactory"/>.
    /// </summary>
    public TVM Build()
    {
        if (!_state.ModelSet) throw new BuilderValidationException("Model");
        BuilderValidationException.Require(_state.ChildrenFactory, "ChildrenFactory");
        BuilderValidationException.Require(_state.Hub, "Hub");
        BuilderValidationException.Require(_state.Dispatcher, "Dispatcher");
        BuilderValidationException.Require(_state.VmFactory, "VmFactory");

        var ctx = new HierarchicalVMConstructionContext<TModel, TVM>(
            Model: _state.Model,
            ChildrenFactory: _state.ChildrenFactory,
            Hub: _state.Hub,
            Dispatcher: _state.Dispatcher,
            Name: _state.Name,
            Hint: _state.Hint,
            EagerChildren: _state.EagerChildren);

        return _state.VmFactory(ctx);
    }
}
