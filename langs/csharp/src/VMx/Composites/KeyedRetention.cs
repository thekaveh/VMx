namespace VMx.Composites;

/// <summary>
/// What <see cref="KeyedCompositeVM{TKey, VM}.Open"/> does with the child that was active before it.
/// </summary>
public enum KeyedRetention
{
    /// <summary>
    /// The previous keyed child leaves: it is removed, destructed when it is Constructed, and disposed.
    /// </summary>
    DisposeInactive,

    /// <summary>The previous child stays a member and keeps its key.</summary>
    RetainAll,
}
