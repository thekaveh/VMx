namespace VMx.Components;

/// <summary>
/// Sealed, read-only modeled leaf viewmodel. Model is fixed at build time.
///
/// See spec/05-component-vm.md §Readonly variant (type=ReadOnlyComponent).
/// Use <c>ReadonlyComponentVM&lt;M&gt;.Builder()</c> to construct instances.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
public sealed class ReadonlyComponentVM<M> : ComponentVMBase, IReadonlyComponentVM<M>
{
    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.ReadOnlyComponent;

    /// <inheritdoc/>
    public M Model { get; }

    /// <inheritdoc/>
    public string ModeledHint { get; }

    /// <inheritdoc/>
    public void RepublishModel() => NotifyPropertyChanged(nameof(Model));

    internal ReadonlyComponentVM(ReadonlyComponentVMBuilder<M>.State state)
        : base(state.Name!, state.Hint, state.Hub!, state.Dispatcher!,
            state.OnConstruct, state.OnDestruct, state.Background)
    {
        var model = state.Model!;
        Model = model;
        ModeledHint = state.ModeledHinter(model);
    }

    // ── Builder factory ──────────────────────────────────────────────────────
    /// <summary>Returns a new empty builder for <see cref="ReadonlyComponentVM{M}"/>.</summary>
    public static ReadonlyComponentVMBuilder<M> Builder() => ReadonlyComponentVMBuilder<M>.Empty;
}
