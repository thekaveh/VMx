using VMx.Components;
using VMx.Reactive;

namespace VMx.Composites;

/// <summary>Filters out null scores and orders visible items by descending score.</summary>
public sealed class ScoredFilteredCompositeVM<VM> : FilteredCompositeVM<VM>
    where VM : class, IComponentVM
{
    private readonly Func<VM, double?> _scorer;

    /// <summary>Create a scored filtered projection.</summary>
    public ScoredFilteredCompositeVM(
        CompositeVMBase<VM> source,
        Func<VM, double?> scorer,
        FilteredCursorPolicy cursorPolicy = FilteredCursorPolicy.SnapToFirst)
        : base(source, vm => scorer(vm) is not null, cursorPolicy, deferInitialRecompute: true)
    {
        if (scorer is null)
        {
            // Detach before the failure propagates (#1324).
            Dispose();
            throw new ArgumentNullException(nameof(scorer));
        }
        _scorer = scorer;
        InitialRecompute();
    }

    /// <inheritdoc/>
    protected override IReadOnlyList<VM> OrderedVisible()
    {
        // Descending score, then the comparer (when set), then source order (ADR-0306).
        var byScore = Source.Select((vm, index) => new { Vm = vm, Index = index, Score = _scorer(vm) })
            .Where(entry => entry.Score is not null)
            .OrderByDescending(entry => entry.Score!.Value);
        var byComparer = Comparer is null
            ? byScore
            : byScore.ThenBy(entry => entry.Vm, Comparer);
        return byComparer
            .ThenBy(entry => entry.Index)
            .Select(entry => entry.Vm)
            .ToArray();
    }

    /// <summary>Recompute scores and ordering.</summary>
    public void RefreshScores() => ReactiveGraph.LibraryOperation("RefreshScores()", LibraryOperationKind.Publication,
            this, static self => self.Recompute());
}
