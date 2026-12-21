namespace VMx.Reactive;

/// <summary>
/// The C# shallow equality (proposal §4.3, §4.7): two lists are equal when
/// they are the same list, or have the same count and items that are equal by
/// <see cref="EqualityComparer{T}.Default"/>, item by item. It is library code,
/// so the graph runs it directly (R6.10).
/// </summary>
/// <typeparam name="TItem">The item type.</typeparam>
internal sealed class SequenceEqualityComparer<TItem> : IEqualityComparer<IReadOnlyList<TItem>>, IDirectEqualityComparer
{
    private SequenceEqualityComparer()
    {
    }

    /// <summary>The one instance.</summary>
    internal static SequenceEqualityComparer<TItem> Instance { get; } = new();

    /// <inheritdoc/>
    public bool Equals(IReadOnlyList<TItem>? x, IReadOnlyList<TItem>? y)
    {
        if (ReferenceEquals(x, y)) return true;
        if (x is null || y is null || x.Count != y.Count) return false;
        var items = EqualityComparer<TItem>.Default;
        for (var i = 0; i < x.Count; i++)
        {
            if (!items.Equals(x[i], y[i])) return false;
        }
        return true;
    }

    /// <inheritdoc/>
    public int GetHashCode(IReadOnlyList<TItem> obj)
    {
        if (obj is null) return 0;
        var items = EqualityComparer<TItem>.Default;
        var hash = 17;
        unchecked
        {
            foreach (var item in obj)
                hash = (hash * 31) + (item is null ? 0 : items.GetHashCode(item));
        }
        return hash;
    }
}
