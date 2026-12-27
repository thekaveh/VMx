using VMx.State;

namespace VMx.Reactive;

/// <summary>The options of a keyed driver (R14.3, R14.4, R14.6, §4.3).</summary>
/// <typeparam name="TKey">The type of the key.</typeparam>
/// <param name="Key">The key of the data. The driver tracks its reads.</param>
internal record FollowKeyOptions<TKey>(Func<TKey> Key)
{
    /// <summary>Whether the driver may load; null for always. Its reads are tracked, and a failure reads as false.</summary>
    public Func<bool>? Enabled { get; init; }

    /// <summary>A resource that has not started a load yet loads at the enable (rule 1).</summary>
    public bool AutoLoad { get; init; }

    /// <summary>A disable cancels a load in flight, and the next enable loads again (rule 3).</summary>
    public bool CancelWhenDisabled { get; init; } = true;

    /// <summary>An enable reloads a resource in Error (R14.6).</summary>
    public bool RetryOnEnable { get; init; } = true;

    /// <summary>The next enable restarts a first load that a disable cancelled (R14.6).</summary>
    public bool ResumeCancelledFirstLoad { get; init; } = true;

    /// <summary>Decides whether the key changed; null for <see cref="EqualityComparer{T}.Default"/>.</summary>
    public IEqualityComparer<TKey>? Comparer { get; init; }
}

/// <summary>The options of a keyed resource (R14.1, §4.3).</summary>
/// <typeparam name="TKey">The type of the key.</typeparam>
/// <typeparam name="T">The type of the loaded value.</typeparam>
/// <param name="Key">The key of the data. The driver tracks its reads.</param>
/// <param name="Load">Loads the value of a key.</param>
internal sealed record KeyedResourceOptions<TKey, T>(Func<TKey> Key, Func<TKey, CancellationToken, Task<T>> Load)
    : FollowKeyOptions<TKey>(Key)
{
    /// <summary>The name of the resource; null for <c>&lt;owner name&gt;:resource</c>.</summary>
    public string? Name { get; init; }

    /// <summary>What a reload keeps of the previous value (spec/23 §8).</summary>
    public AsyncResourceRetention Retention { get; init; }

    /// <summary>Releases a value that the resource discards (spec/23 §9).</summary>
    public Action<T>? CleanupValue { get; init; }
}
