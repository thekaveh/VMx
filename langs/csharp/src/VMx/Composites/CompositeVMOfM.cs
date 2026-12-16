using VMx.Components;

namespace VMx.Composites;

/// <summary>
/// Sealed modeled composite VM.  Children are produced by evaluating a
/// <c>ChildrenModels</c> factory and mapping each model <typeparamref name="M"/>
/// to a child VM via <c>ChildModelToChildViewModel</c>, lazily on first Construct.
///
/// Use <c>CompositeVMOfM&lt;M, VM&gt;.Builder()</c> to create instances.
/// See spec/06-composite-vm.md §Modeled variant.
/// </summary>
/// <typeparam name="M">The model type.</typeparam>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public sealed class CompositeVMOfM<M, VM> : CompositeVMBase<VM>, ICompositeVM<M, VM>
    where VM : class, IComponentVM
{
    private readonly Func<IEnumerable<M>> _childrenModels;
    private readonly Func<M, VM> _childModelToChildViewModel;
    private bool _populated;

    internal CompositeVMOfM(CompositeVMOfMBuilder<M, VM>.State state) : base(state.Shared)
    {
        _childrenModels = state.ChildrenModels!;
        _childModelToChildViewModel = state.ChildModelToChildViewModel!;
    }

    /// <summary>Returns a new empty builder for <see cref="CompositeVMOfM{M,VM}"/>.</summary>
    public static CompositeVMOfMBuilder<M, VM> Builder() => CompositeVMOfMBuilder<M, VM>.Empty;

    /// <inheritdoc/>
    protected override void PopulateChildren()
    {
        if (_populated) return;
        // A projector that throws disposes the children it already built
        // (#1324); the composite keeps no children.
        var children = new List<VM>();
        try
        {
            foreach (var model in _childrenModels()) children.Add(_childModelToChildViewModel(model));
        }
        catch
        {
            UnownedCandidates.Dispose(this, children);
            throw;
        }
        // A projector that throws, or a population that the preflight refuses,
        // disposes the children nobody owns (spec/06 §6, ADR-0224); the composite
        // keeps no children.
        AttachPopulation(children, () => _populated = true, disposeRefused: true);
    }
}
