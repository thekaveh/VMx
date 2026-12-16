using VMx.Components;

namespace VMx.Groups;

/// <summary>
/// Sealed non-modeled group VM. Children are supplied by a builder factory
/// <c>() =&gt; IEnumerable&lt;VM&gt;</c> evaluated lazily on the first <see cref="ComponentVMBase.Construct"/>.
///
/// Use <c>GroupVM&lt;VM&gt;.Builder()</c> to create instances.
/// See spec/07-group-vm.md §Builder (non-modeled variant).
/// </summary>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public sealed class GroupVM<VM> : GroupVMBase<VM>, IGroupVM<VM>
    where VM : class, IComponentVM
{
    private readonly LazyPopulation<VM> _population;

    internal GroupVM(GroupVMOptions<VM> state) : base(state)
    {
        _population = new LazyPopulation<VM>(state.Children);
    }

    /// <summary>Returns a new empty builder for <see cref="GroupVM{VM}"/>.</summary>
    public static GroupVMBuilder<VM> Builder() => GroupVMBuilder<VM>.Empty;

    // ── Options factory (additive; ADR-0055 / VMX-020) ──────────────────────
    /// <summary>
    /// Constructs a <see cref="GroupVM{VM}"/> from a <see cref="GroupVMOptions{VM}"/>
    /// record in a single call — an additive alternative to the fluent
    /// <see cref="GroupVMBuilder{VM}"/>. Delegates to that builder, so the
    /// required-field validation (<see cref="VMx.Builders.BuilderValidationException"/>
    /// on a missing Name/Hub/Dispatcher/Children) and the resulting VM are identical
    /// to the fluent path.
    /// </summary>
    public static GroupVM<VM> Create(GroupVMOptions<VM> options)
        => new GroupVMBuilder<VM>(options with { Hint = options.Hint ?? "" }).Build();

    /// <inheritdoc/>
    protected override void PopulateChildren() => _population.Populate(AttachPopulation);
}
