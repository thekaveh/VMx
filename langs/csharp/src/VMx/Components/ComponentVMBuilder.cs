using VMx.Builders;
using VMx.Services;

namespace VMx.Components;

/// <summary>
/// Immutable fluent builder for <see cref="ComponentVM{M}"/>.
/// Each setter returns a NEW builder instance (BLD-001).
/// Use <c>ComponentVM&lt;M&gt;.Builder()</c> to start.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
public sealed class ComponentVMBuilder<M>
{
    // The builder state. It carries the values of ComponentVMOptions<M> plus
    // ModelSet, which the options record does not hold: a builder that never set
    // a model must fail Build (ADR-0055).
    internal sealed record State
    {
        public string? Name { get; init; }
        public M? Model { get; init; }
        public bool ModelSet { get; init; }
        public IMessageHub? Hub { get; init; }
        public IDispatcher? Dispatcher { get; init; }
        public string Hint { get; init; } = "";
        public ViewModelType Type { get; init; } = ViewModelType.Component;
        public Func<M, string> ModeledHinter { get; init; } = _ => "";
        public Func<M, M, bool>? ModelEquals { get; init; }
        public Action<M>? OnModelChanged { get; init; }
        public Action? OnConstruct { get; init; }
        public Action? OnDestruct { get; init; }
        public bool Background { get; init; }
    }

    private readonly State _state;

    /// <summary>Represents an empty, unconfigured builder.</summary>
    public static readonly ComponentVMBuilder<M> Empty = new(new State());

    internal ComponentVMBuilder(State state) => _state = state;

    // ── Fluent setters (each returns a new instance) ─────────────────────────

    /// <summary>Sets the required Name field.</summary>
    public ComponentVMBuilder<M> Name(string name) => new(_state with { Name = name ?? _state.Name });

    /// <summary>Sets the optional Hint field (default: empty string).</summary>
    public ComponentVMBuilder<M> Hint(string hint) => new(_state with { Hint = hint ?? _state.Hint });

    /// <summary>Sets the optional Type field (default: Component).</summary>
    public ComponentVMBuilder<M> Type(ViewModelType type) => new(_state with { Type = type });

    /// <summary>Sets the required Model field.</summary>
    public ComponentVMBuilder<M> Model(M model) => new(_state with { Model = model, ModelSet = true });

    /// <summary>Sets the optional ModeledHinter function (default: _ => "").</summary>
    public ComponentVMBuilder<M> ModeledHinter(Func<M, string> hinter)
        => new(_state with { ModeledHinter = hinter ?? _state.ModeledHinter });

    /// <summary>
    /// Sets the optional model equality, called as <c>equals(current, candidate)</c> before
    /// each assignment; true makes the assignment silent (default: <c>EqualityComparer&lt;M&gt;.Default</c>).
    /// </summary>
    public ComponentVMBuilder<M> ModelEquals(Func<M, M, bool> equals)
        => new(_state with { ModelEquals = equals ?? _state.ModelEquals });

    /// <summary>Sets the optional OnModelChanged callback.</summary>
    public ComponentVMBuilder<M> OnModelChanged(Action<M> callback)
        => new(_state with { OnModelChanged = callback ?? _state.OnModelChanged });

    /// <summary>Sets the optional OnConstruct lifecycle callback.</summary>
    public ComponentVMBuilder<M> OnConstruct(Action callback)
        => new(_state with { OnConstruct = callback ?? _state.OnConstruct });

    /// <summary>Sets the optional OnDestruct lifecycle callback.</summary>
    public ComponentVMBuilder<M> OnDestruct(Action callback)
        => new(_state with { OnDestruct = callback ?? _state.OnDestruct });

    /// <summary>Sets the optional Background flag (default: false).</summary>
    public ComponentVMBuilder<M> Background(bool background) => new(_state with { Background = background });

    /// <summary>Sets the required Services (hub + dispatcher).</summary>
    public ComponentVMBuilder<M> Services(IMessageHub hub, IDispatcher dispatcher)
        => new(_state with { Hub = hub ?? _state.Hub, Dispatcher = dispatcher ?? _state.Dispatcher });

    /// <summary>
    /// Sets the required Services by resolving <see cref="IMessageHub"/> and
    /// <see cref="IDispatcher"/> from <paramref name="serviceProvider"/>.
    /// Use with <c>services.AddVMx()</c>.
    /// </summary>
    public ComponentVMBuilder<M> Services(IServiceProvider serviceProvider)
    {
        var (hub, dispatcher) = BuilderServices.Resolve(serviceProvider);
        return Services(hub, dispatcher);
    }

    /// <summary>
    /// Validates required fields and constructs a <see cref="ComponentVM{M}"/>.
    /// Throws <see cref="BuilderValidationException"/> if a required field is missing.
    /// </summary>
    public ComponentVM<M> Build()
    {
        BuilderValidationException.Require(_state.Name, "Name");
        if (!_state.ModelSet) throw new BuilderValidationException("Model");
        BuilderValidationException.Require(_state.Hub, "Hub");
        BuilderValidationException.Require(_state.Dispatcher, "Dispatcher");

        return new ComponentVM<M>(_state);
    }
}

/// <summary>
/// Immutable fluent builder for <see cref="ComponentVM"/> (non-modeled).
/// Each setter returns a NEW builder instance (BLD-001).
/// Use <c>ComponentVM.Builder()</c> to start.
/// </summary>
public sealed class ComponentVMBuilder
{
    // The builder state is the options record: the same seven values, as named
    // properties, that the options factory takes (ADR-0055).
    private readonly ComponentVMOptions _state;

    /// <summary>Represents an empty, unconfigured builder.</summary>
    public static readonly ComponentVMBuilder Empty = new(new ComponentVMOptions());

    internal ComponentVMBuilder(ComponentVMOptions state) => _state = state;

    /// <summary>Sets the required Name field.</summary>
    public ComponentVMBuilder Name(string name) => new(_state with { Name = name ?? _state.Name });

    /// <summary>Sets the optional Hint field (default: empty string).</summary>
    public ComponentVMBuilder Hint(string hint) => new(_state with { Hint = hint ?? _state.Hint });

    /// <summary>Sets the optional OnConstruct lifecycle callback.</summary>
    public ComponentVMBuilder OnConstruct(Action callback)
        => new(_state with { OnConstruct = callback ?? _state.OnConstruct });

    /// <summary>Sets the optional OnDestruct lifecycle callback.</summary>
    public ComponentVMBuilder OnDestruct(Action callback)
        => new(_state with { OnDestruct = callback ?? _state.OnDestruct });

    /// <summary>Sets the optional Background flag (default: false).</summary>
    public ComponentVMBuilder Background(bool background) => new(_state with { Background = background });

    /// <summary>Sets the required Services (hub + dispatcher).</summary>
    public ComponentVMBuilder Services(IMessageHub hub, IDispatcher dispatcher)
        => new(_state with { Hub = hub ?? _state.Hub, Dispatcher = dispatcher ?? _state.Dispatcher });

    /// <summary>
    /// Sets the required Services by resolving <see cref="IMessageHub"/> and
    /// <see cref="IDispatcher"/> from <paramref name="serviceProvider"/>.
    /// Use with <c>services.AddVMx()</c>.
    /// </summary>
    public ComponentVMBuilder Services(IServiceProvider serviceProvider)
    {
        var (hub, dispatcher) = BuilderServices.Resolve(serviceProvider);
        return Services(hub, dispatcher);
    }

    /// <summary>
    /// Validates required fields and constructs a <see cref="ComponentVM"/>.
    /// Throws <see cref="BuilderValidationException"/> if a required field is missing.
    /// </summary>
    public ComponentVM Build()
    {
        BuilderValidationException.Require(_state.Name, "Name");
        BuilderValidationException.Require(_state.Hub, "Hub");
        BuilderValidationException.Require(_state.Dispatcher, "Dispatcher");

        return new ComponentVM(_state);
    }
}

/// <summary>
/// Immutable fluent builder for <see cref="ReadonlyComponentVM{M}"/>.
/// Each setter returns a NEW builder instance (BLD-001).
/// Use <c>ReadonlyComponentVM&lt;M&gt;.Builder()</c> to start.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
public sealed class ReadonlyComponentVMBuilder<M>
{
    // The builder state: the fields of this variant, including ModelSet (ADR-0055).
    internal sealed record State
    {
        public string? Name { get; init; }
        public M? Model { get; init; }
        public bool ModelSet { get; init; }
        public IMessageHub? Hub { get; init; }
        public IDispatcher? Dispatcher { get; init; }
        public string Hint { get; init; } = "";
        public Func<M, string> ModeledHinter { get; init; } = _ => "";
        public Action? OnConstruct { get; init; }
        public Action? OnDestruct { get; init; }
        public bool Background { get; init; }
    }

    private readonly State _state;

    /// <summary>Represents an empty, unconfigured builder.</summary>
    public static readonly ReadonlyComponentVMBuilder<M> Empty = new(new State());

    internal ReadonlyComponentVMBuilder(State state) => _state = state;

    // ── Fluent setters ────────────────────────────────────────────────────────

    /// <summary>Sets the required Name field.</summary>
    public ReadonlyComponentVMBuilder<M> Name(string name) => new(_state with { Name = name ?? _state.Name });

    /// <summary>Sets the optional Hint field.</summary>
    public ReadonlyComponentVMBuilder<M> Hint(string hint) => new(_state with { Hint = hint ?? _state.Hint });

    /// <summary>Sets the required Model field.</summary>
    public ReadonlyComponentVMBuilder<M> Model(M model) => new(_state with { Model = model, ModelSet = true });

    /// <summary>Sets the optional ModeledHinter function.</summary>
    public ReadonlyComponentVMBuilder<M> ModeledHinter(Func<M, string> hinter)
        => new(_state with { ModeledHinter = hinter ?? _state.ModeledHinter });

    /// <summary>Sets the optional OnConstruct lifecycle callback.</summary>
    public ReadonlyComponentVMBuilder<M> OnConstruct(Action callback)
        => new(_state with { OnConstruct = callback ?? _state.OnConstruct });

    /// <summary>Sets the optional OnDestruct lifecycle callback.</summary>
    public ReadonlyComponentVMBuilder<M> OnDestruct(Action callback)
        => new(_state with { OnDestruct = callback ?? _state.OnDestruct });

    /// <summary>Sets the optional Background flag (default: false).</summary>
    public ReadonlyComponentVMBuilder<M> Background(bool background) => new(_state with { Background = background });

    /// <summary>Sets the required Services (hub + dispatcher).</summary>
    public ReadonlyComponentVMBuilder<M> Services(IMessageHub hub, IDispatcher dispatcher)
        => new(_state with { Hub = hub ?? _state.Hub, Dispatcher = dispatcher ?? _state.Dispatcher });

    /// <summary>
    /// Sets the required Services by resolving <see cref="IMessageHub"/> and
    /// <see cref="IDispatcher"/> from <paramref name="serviceProvider"/>.
    /// Use with <c>services.AddVMx()</c>.
    /// </summary>
    public ReadonlyComponentVMBuilder<M> Services(IServiceProvider serviceProvider)
    {
        var (hub, dispatcher) = BuilderServices.Resolve(serviceProvider);
        return Services(hub, dispatcher);
    }

    /// <summary>
    /// Validates required fields and constructs a <see cref="ReadonlyComponentVM{M}"/>.
    /// Throws <see cref="BuilderValidationException"/> if a required field is missing.
    /// </summary>
    public ReadonlyComponentVM<M> Build()
    {
        BuilderValidationException.Require(_state.Name, "Name");
        if (!_state.ModelSet) throw new BuilderValidationException("Model");
        BuilderValidationException.Require(_state.Hub, "Hub");
        BuilderValidationException.Require(_state.Dispatcher, "Dispatcher");

        return new ReadonlyComponentVM<M>(_state);
    }
}
