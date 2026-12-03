using VMx.Components;

namespace VMx.Composites;

/// <summary>
/// Sealed non-modeled composite VM.  Children are supplied by a builder factory
/// <c>() =&gt; IEnumerable&lt;VM&gt;</c> evaluated lazily on the first <see cref="ComponentVMBase.Construct"/>.
///
/// Use <c>CompositeVM&lt;VM&gt;.Builder()</c> to create instances.
/// See spec/06-composite-vm.md §Variants (non-modeled).
/// </summary>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public sealed class CompositeVM<VM> : CompositeVMBase<VM>, ICompositeVM<VM>
    where VM : class, IComponentVM
{
    private readonly LazyPopulation<VM> _population;

    internal CompositeVM(CompositeVMOptions<VM> state) : base(state)
    {
        _population = new LazyPopulation<VM>(state.Children);
    }

    /// <summary>Returns a new empty builder for <see cref="CompositeVM{VM}"/>.</summary>
    public static CompositeVMBuilder<VM> Builder() => CompositeVMBuilder<VM>.Empty;

    // ── Options factory (additive; ADR-0055 / VMX-020) ──────────────────────
    /// <summary>
    /// Constructs a <see cref="CompositeVM{VM}"/> from a <see cref="CompositeVMOptions{VM}"/>
    /// record in a single call — an additive alternative to the fluent
    /// <see cref="CompositeVMBuilder{VM}"/>. Delegates to that builder, so the
    /// required-field validation (<see cref="VMx.Builders.BuilderValidationException"/>
    /// on a missing Name/Hub/Dispatcher/Children) and the resulting VM are identical
    /// to the fluent path.
    /// </summary>
    public static CompositeVM<VM> Create(CompositeVMOptions<VM> options)
        => new CompositeVMBuilder<VM>(options with { Hint = options.Hint ?? "" }).Build();

    /// <inheritdoc/>
    protected override void PopulateChildren() => _population.Populate(AttachPopulation);
}
