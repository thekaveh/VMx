using VMx.Builders;

namespace VMx.Components;

/// <summary>
/// Sealed, non-modeled leaf viewmodel.
///
/// See spec/05-component-vm.md §Variants (ComponentVM, type=Component). Use
/// <c>ComponentVM.Builder()</c> to construct instances. Pair with
/// <see cref="ComponentVM{M}"/> when a typed model is required.
/// </summary>
public sealed class ComponentVM : ComponentVMBase, IComponentVM
{
    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Component;

    internal ComponentVM(ComponentVMOptions state)
        : base(state.Name!, state.Hint, state.Hub!, state.Dispatcher!,
            state.OnConstruct, state.OnDestruct, state.Background)
    {
    }

    // ── Builder factory ──────────────────────────────────────────────────────
    /// <summary>Returns a new empty builder for <see cref="ComponentVM"/>.</summary>
    public static ComponentVMBuilder Builder() => ComponentVMBuilder.Empty;

    // ── Options factory (additive; ADR-0055 / VMX-020) ──────────────────────
    /// <summary>
    /// Constructs a <see cref="ComponentVM"/> from a <see cref="ComponentVMOptions"/>
    /// record in a single call — an additive alternative to the fluent
    /// <see cref="ComponentVMBuilder"/>. Delegates to that builder, so the required-field
    /// validation (<see cref="BuilderValidationException"/> on a missing Name/Hub/Dispatcher)
    /// and the resulting VM are identical to the fluent path.
    /// </summary>
    public static ComponentVM Create(ComponentVMOptions options)
        => new ComponentVMBuilder(options with { Hint = options.Hint ?? "" }).Build();
}

/// <summary>
/// Sealed, modeled leaf viewmodel. Model is settable after construction.
///
/// See spec/05-component-vm.md §Variants (ComponentVM&lt;M&gt;, type=Component).
/// Use <c>ComponentVM&lt;M&gt;.Builder()</c> to construct instances.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
public sealed class ComponentVM<M> : ComponentVMBaseOfM<M>, IComponentVM<M>
{
    private readonly ViewModelType _type;

    /// <inheritdoc/>
    public override ViewModelType Type => _type;

    /// <inheritdoc/>
    public M Model
    {
        get => ModelValue;
        set => ModelValue = value;
    }

    internal ComponentVM(ComponentVMBuilder<M>.State state)
        : base(state.Name!, state.Hint, state.Model!, state.ModeledHinter, state.ModelEquals,
            state.OnModelChanged, state.Hub!, state.Dispatcher!, state.OnConstruct, state.OnDestruct,
            state.Background)
    {
        _type = state.Type;
    }

    // ── Builder factory ──────────────────────────────────────────────────────
    /// <summary>Returns a new empty builder for <see cref="ComponentVM{M}"/>.</summary>
    public static ComponentVMBuilder<M> Builder() => ComponentVMBuilder<M>.Empty;

    // ── Options factory (additive; ADR-0055 / VMX-020) ──────────────────────
    /// <summary>
    /// Constructs a <see cref="ComponentVM{M}"/> from a <see cref="ComponentVMOptions{M}"/>
    /// record in a single call — an additive alternative to the fluent
    /// <see cref="ComponentVMBuilder{M}"/>. Delegates to that builder, so the required-field
    /// validation (<see cref="BuilderValidationException"/> on a missing Name/Hub/Dispatcher)
    /// and the resulting VM are identical to the fluent path.
    /// </summary>
    public static ComponentVM<M> Create(ComponentVMOptions<M> options)
        => new ComponentVMBuilder<M>(new ComponentVMBuilder<M>.State
        {
            Name = options.Name,
            Model = options.Model,
            ModelSet = true,
            Hub = options.Hub,
            Dispatcher = options.Dispatcher,
            Hint = options.Hint ?? "",
            Type = options.Type,
            ModeledHinter = options.ModeledHinter ?? (_ => ""),
            ModelEquals = options.ModelEquals,
            OnModelChanged = options.OnModelChanged,
            OnConstruct = options.OnConstruct,
            OnDestruct = options.OnDestruct,
            Background = options.Background,
        }).Build();
}
