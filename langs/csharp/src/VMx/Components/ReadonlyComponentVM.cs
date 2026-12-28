using VMx.Reactive;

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

    // The model and its hint are native nodes of registered reactive state
    // (R15.1): their reference never changes, and the explicit republish is
    // their publication point.
    private static readonly string[] s_modelAndHint = [nameof(Model), nameof(ModeledHint)];
    private readonly M _model;
    private readonly string _modeledHint;

    /// <inheritdoc/>
    public M Model
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Model));
            return _model;
        }
    }

    /// <inheritdoc/>
    public string ModeledHint
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(ModeledHint));
            return _modeledHint;
        }
    }

    // R5.7, R15.2: one library mutation that commits the model and its hint
    // before the helper delivers.

    /// <inheritdoc/>
    public void RepublishModel() => ReactiveGraph.LibraryOperation("RepublishModel()", LibraryOperationKind.Mutation,
        this, static vm =>
        {
            if (ReactiveGraph.NativeTracking) vm.CommitNatives(s_modelAndHint);
            vm.NotifyCommitted(nameof(Model));
        });

    /// <summary>The native nodes of this class (R15.1).</summary>
    private protected override string? NativeNodeOf(string name)
        => name is nameof(Model) or nameof(ModeledHint) ? name : base.NativeNodeOf(name);

    /// <summary>The model and its hint are fixed at build time (R15.1, R19.2).</summary>
    internal override bool IsImmutableNode(string name) => name is nameof(Model) or nameof(ModeledHint);

    internal ReadonlyComponentVM(ReadonlyComponentVMBuilder<M>.State state)
        : base(state.Name!, state.Hint, state.Hub!, state.Dispatcher!,
            state.OnConstruct, state.OnDestruct, state.Background)
    {
        var model = state.Model!;
        _model = model;
        _modeledHint = state.ModeledHinter(model);
    }

    // ── Builder factory ──────────────────────────────────────────────────────
    /// <summary>Returns a new empty builder for <see cref="ReadonlyComponentVM{M}"/>.</summary>
    public static ReadonlyComponentVMBuilder<M> Builder() => ReadonlyComponentVMBuilder<M>.Empty;
}
