namespace VMx.Collections;

/// <summary>
/// The changes taken from a <see cref="ChangeSet{TKey}"/>: three lists, each in the
/// set's order (spec/21 §10.2, ADR-0309).
/// </summary>
/// <typeparam name="TKey">The key type.</typeparam>
public sealed class ChangeSetDiff<TKey>
{
    internal ChangeSetDiff(IReadOnlyList<TKey> added, IReadOnlyList<TKey> changed, IReadOnlyList<TKey> removed)
    {
        Added = added;
        Changed = changed;
        Removed = removed;
    }

    /// <summary>Keys whose pending kind was added, in the set's order.</summary>
    public IReadOnlyList<TKey> Added { get; }

    /// <summary>Keys whose pending kind was changed, in the set's order.</summary>
    public IReadOnlyList<TKey> Changed { get; }

    /// <summary>Keys whose pending kind was removed, in the set's order.</summary>
    public IReadOnlyList<TKey> Removed { get; }
}
