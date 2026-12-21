using System.Collections.Concurrent;
#if NET
using System.Diagnostics.CodeAnalysis;
#endif
using System.Reflection;
using VMx.Components;
using VMx.Composites;
using VMx.Forwarding;
using VMx.Groups;
using VMx.Hierarchical;

namespace VMx.Reactive;

/// <summary>
/// The library member names that a registration refuses (R3.3): the public
/// and protected members that the base types from the <c>VMx</c> assembly
/// declare. A library property is a native node already (R15.1).
/// </summary>
/// <remarks>
/// The reflection is trim-safe: it reads only the library base classes that
/// a registering view-model or decorator can derive from, each named by
/// <c>typeof</c>, so the trimmer keeps their members. A test checks that the
/// table lists every such class. Each library class has one name set, with
/// the names of its library base classes; a runtime type maps to the set of
/// its nearest library class at its first registration.
/// </remarks>
internal static class ReactiveLibraryNames
{
#if NET
    private const DynamicallyAccessedMemberTypes DeclaredMembers =
        DynamicallyAccessedMemberTypes.PublicProperties | DynamicallyAccessedMemberTypes.NonPublicProperties |
        DynamicallyAccessedMemberTypes.PublicMethods | DynamicallyAccessedMemberTypes.NonPublicMethods |
        DynamicallyAccessedMemberTypes.PublicFields | DynamicallyAccessedMemberTypes.NonPublicFields |
        DynamicallyAccessedMemberTypes.PublicEvents | DynamicallyAccessedMemberTypes.NonPublicEvents;
#endif

    private const BindingFlags Declared =
        BindingFlags.DeclaredOnly | BindingFlags.Instance | BindingFlags.Static |
        BindingFlags.Public | BindingFlags.NonPublic;

    /// <summary>
    /// The member names of each library base class and of its library base
    /// classes, by its type or generic type definition.
    /// </summary>
    private static readonly Dictionary<Type, HashSet<string>> s_byLibraryBase = Inherited(new()
    {
        [typeof(ComponentVMBase)] = DeclaredNames(typeof(ComponentVMBase)),
        // SetModel announces the model as "Model"; the class exposes it as ModelValue.
        [typeof(ComponentVMBaseOfM<>)] = DeclaredNames(typeof(ComponentVMBaseOfM<>), "Model"),
        [typeof(CompositeVMBase<>)] = DeclaredNames(typeof(CompositeVMBase<>)),
        [typeof(GroupVMBase<>)] = DeclaredNames(typeof(GroupVMBase<>)),
        [typeof(HierarchicalVM<,>)] = DeclaredNames(typeof(HierarchicalVM<,>)),
        [typeof(ForwardingComponentVM<>)] = DeclaredNames(typeof(ForwardingComponentVM<>)),
        [typeof(ForwardingCompositeVM<>)] = DeclaredNames(typeof(ForwardingCompositeVM<>)),
    });

    private static readonly HashSet<string> s_none = new(StringComparer.Ordinal);

    private static readonly ConcurrentDictionary<Type, HashSet<string>> s_byType = new();

    private static readonly Func<Type, HashSet<string>> s_nearest = Nearest;

    /// <summary>Test seam: the library base classes whose members are refused.</summary>
    internal static IEnumerable<Type> LibraryBases => s_byLibraryBase.Keys;

    /// <summary>True when a library base type of <paramref name="type"/> declares <paramref name="name"/>.</summary>
    internal static bool Contains(Type type, string name) => NamesOf(type).Contains(name);

    /// <summary>The library names of <paramref name="type"/>, cached at its first lookup.</summary>
    internal static HashSet<string> NamesOf(Type type) => s_byType.GetOrAdd(type, s_nearest);

    /// <summary>The name set of the nearest library base class of <paramref name="type"/>, shared by every type below it.</summary>
    private static HashSet<string> Nearest(Type type)
    {
        for (var current = type; current is not null; current = current.BaseType)
        {
            if (s_byLibraryBase.TryGetValue(Definition(current), out var names)) return names;
        }
        return s_none;
    }

    /// <summary>Adds to each class's declared names those of its library base classes.</summary>
    private static Dictionary<Type, HashSet<string>> Inherited(Dictionary<Type, HashSet<string>> declared)
    {
        var inherited = new Dictionary<Type, HashSet<string>>(declared.Count);
        foreach (var entry in declared)
        {
            var names = new HashSet<string>(entry.Value, StringComparer.Ordinal);
            for (var current = entry.Key.BaseType; current is not null; current = current.BaseType)
            {
                if (declared.TryGetValue(Definition(current), out var more)) names.UnionWith(more);
            }
            inherited.Add(entry.Key, names);
        }
        return inherited;
    }

    private static Type Definition(Type type) => type.IsGenericType ? type.GetGenericTypeDefinition() : type;

    private static HashSet<string> DeclaredNames(
#if NET
        [DynamicallyAccessedMembers(DeclaredMembers)]
#endif
        Type type,
        params string[] announced)
    {
        var names = new HashSet<string>(announced, StringComparer.Ordinal);
        foreach (var property in type.GetProperties(Declared))
        {
            if (Visible(property.GetMethod) || Visible(property.SetMethod)) names.Add(property.Name);
        }
        foreach (var method in type.GetMethods(Declared))
        {
            if (!method.IsSpecialName && Visible(method)) names.Add(method.Name);
        }
        foreach (var field in type.GetFields(Declared))
        {
            if (field.IsPublic || field.IsFamily || field.IsFamilyOrAssembly) names.Add(field.Name);
        }
        foreach (var @event in type.GetEvents(Declared))
        {
            if (Visible(@event.AddMethod)) names.Add(@event.Name);
        }
        return names;
    }

    /// <summary>Public or protected: what a subclass in another assembly sees.</summary>
    private static bool Visible(MethodBase? method)
        => method is not null && (method.IsPublic || method.IsFamily || method.IsFamilyOrAssembly);
}
