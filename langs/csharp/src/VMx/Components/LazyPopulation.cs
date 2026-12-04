namespace VMx.Components;

/// <summary>
/// The lazy first population of a non-modeled container (<c>CompositeVM</c> and
/// <c>GroupVM</c>). The children factory runs on each construct until one population
/// commits, so a population that fails or is refused leaves the next construct free to
/// run the factory again.
/// </summary>
internal sealed class LazyPopulation<VM>
{
    private readonly Func<IEnumerable<VM>>? _childrenFactory;
    private bool _populated;

    internal LazyPopulation(Func<IEnumerable<VM>>? childrenFactory)
    {
        _childrenFactory = childrenFactory;
    }

    // Runs the factory and passes its children to attach. attach commits them and
    // calls its second argument once the commit has succeeded.
    internal void Populate(Action<IEnumerable<VM>, Action> attach)
    {
        if (_populated || _childrenFactory is null) return;
        attach(_childrenFactory(), () => _populated = true);
    }
}
