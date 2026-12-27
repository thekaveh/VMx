namespace VMx.Reactive;

/// <summary>The options of the <c>Reaction</c> helper (R12.4, R12.5, §4.3).</summary>
/// <typeparam name="T">The type of the selected value.</typeparam>
internal sealed record ReactionOptions<T>
{
    /// <summary>Decides whether the selected value changed (R6.10); null for <see cref="EqualityComparer{T}.Default"/>.</summary>
    public IEqualityComparer<T>? Comparer { get; init; }

    /// <summary>The handler also runs at each start (R12.4).</summary>
    public bool Immediate { get; init; }

    /// <summary>The reaction runs from the activation until the disposal starts, in every status (R12.5).</summary>
    public bool Alive { get; init; }
}
