using System.Collections;
#if NET
using System.Diagnostics.CodeAnalysis;
#endif
using System.Reflection;
using System.Runtime.CompilerServices;

namespace VMx.Reactive;

/// <summary>
/// The structural equality of the development diagnostics (R19.1, R19.8): two
/// objects of one type are equal when their contents are. A dictionary compares by
/// key, another sequence item by item, a delegate by its method and its target, and
/// any other object by its public fields and properties.
/// </summary>
internal static class StructuralEquality
{
    private const int DepthLimit = 32;

    /// <summary>
    /// Compares <paramref name="a"/> with <paramref name="b"/>. A pair that is being
    /// compared already counts as equal, so an object graph with back references
    /// ends. A pair at depth 32 counts as <paramref name="atLimit"/>.
    /// </summary>
    internal static bool Equal(object? a, object? b, bool atLimit) => Equal(a, b, 0, new(new ByReference()), atLimit);

    private static bool Equal(object? a, object? b, int depth, HashSet<(object, object)> open, bool atLimit)
    {
        if (Equals(a, b)) return true;
        if (a is null || b is null || a.GetType() != b.GetType()) return false;
        // A string, a type and a simple value, such as a number, a date or a Guid, have no structure: their equality decided.
        if (a is string or Type or (ValueType and IComparable)) return false;
        if (depth == DepthLimit) return atLimit;
        if (!open.Add((a, b))) return true;
        bool Same(object? x, object? y) => Equal(x, y, depth + 1, open, atLimit);
        return (a, b) switch
        {
            (Delegate x, Delegate y) => x.Method == y.Method && Same(x.Target, y.Target),
            (IDictionary x, IDictionary y) => x.Count == y.Count &&
                x.Keys.Cast<object>().All(key => y.Contains(key) && Same(x[key], y[key])),
            (IEnumerable x, IEnumerable y) => SameItems(x, y, Same),
            _ => SameMembers(a, b, Same),
        };
    }

    /// <summary>Two pairs are one when they hold the same two objects.</summary>
    private sealed class ByReference : IEqualityComparer<(object, object)>
    {
        public bool Equals((object, object) x, (object, object) y)
            => ReferenceEquals(x.Item1, y.Item1) && ReferenceEquals(x.Item2, y.Item2);

        public int GetHashCode((object, object) pair)
            => (RuntimeHelpers.GetHashCode(pair.Item1) * 397) ^ RuntimeHelpers.GetHashCode(pair.Item2);
    }

    private static bool SameItems(IEnumerable a, IEnumerable b, Func<object?, object?, bool> same)
    {
        var x = a.GetEnumerator();
        var y = b.GetEnumerator();
        while (x.MoveNext())
        {
            if (!y.MoveNext() || !same(x.Current, y.Current)) return false;
        }
        return !y.MoveNext();
    }

#if NET
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "A member that the trimmer removed is not compared. The diagnostic is off in production.")]
#endif
    private static bool SameMembers(object a, object b, Func<object?, object?, bool> same)
    {
        const BindingFlags Members = BindingFlags.Public | BindingFlags.Instance;
        var type = a.GetType();
        var fields = type.GetFields(Members);
        var properties = type.GetProperties(Members)
            .Where(static property => property.GetGetMethod() is not null && property.GetIndexParameters().Length == 0).ToArray();
        return fields.All(field => same(field.GetValue(a), field.GetValue(b))) &&
               properties.All(property => same(property.GetValue(a), property.GetValue(b)));
    }
}
