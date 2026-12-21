using System.Runtime.CompilerServices;

namespace VMx.Reactive;

/// <summary>
/// Marks an equality comparer of the library that the graph runs directly
/// (R6.10): <see cref="SequenceEqualityComparer{TItem}"/>.
/// </summary>
internal interface IDirectEqualityComparer
{
}

/// <summary>
/// The equalities of the reactive graph: which comparers run directly and
/// which run in the equality context of R6.10
/// (<see cref="ReactiveGraph.CompareValues{T}"/>), and the equality of two
/// errors (R16.2).
/// </summary>
internal static class ReactiveEquality
{
    /// <summary>
    /// True for the default equality, <see cref="EqualityComparer{T}.Default"/>,
    /// and the library's shallow equality, which run directly (R6.10). Any
    /// other comparer is user code and runs in the equality context.
    /// </summary>
    internal static bool RunsDirectly<T>(IEqualityComparer<T> comparer)
        => ReferenceEquals(comparer, EqualityComparer<T>.Default) || comparer is IDirectEqualityComparer;

    /// <summary>
    /// Two errors of one node are equal when they are the same exception, or
    /// exceptions of the same type with the same <see cref="Exception.Message"/>
    /// (R16.2). A computed that fails with an equal error on every evaluation
    /// keeps one error state; another type or message is a change.
    /// </summary>
    internal static bool ErrorsEqual(Exception? a, Exception? b)
    {
        if (ReferenceEquals(a, b)) return true;
        if (a is null || b is null) return false;
        return a.GetType() == b.GetType() && string.Equals(a.Message, b.Message, StringComparison.Ordinal);
    }
}

/// <summary>Compares objects by reference, whatever their own equality says.</summary>
internal sealed class ReferenceComparer : IEqualityComparer<object>
{
    private ReferenceComparer()
    {
    }

    /// <summary>The one instance.</summary>
    internal static ReferenceComparer Instance { get; } = new();

    /// <inheritdoc/>
    public new bool Equals(object? x, object? y) => ReferenceEquals(x, y);

    /// <inheritdoc/>
    public int GetHashCode(object obj) => RuntimeHelpers.GetHashCode(obj);
}
