using VMx.Builders;
using VMx.Components;
using VMx.Services;

namespace VMx.Groups;

/// <summary>
/// Immutable fluent builder for <see cref="GroupVM{VM}"/> (non-modeled).
/// Each setter returns a new builder instance (BLD-001).
/// Use <c>GroupVM&lt;VM&gt;.Builder()</c> to start.
/// </summary>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public sealed class GroupVMBuilder<VM>
    where VM : class, IComponentVM
{
    // The builder state is the options record: the same nine values, as named
    // properties, that the options factory takes (ADR-0055).
    private readonly GroupVMOptions<VM> _state;

    /// <summary>Empty starting builder.</summary>
    public static readonly GroupVMBuilder<VM> Empty = new(new GroupVMOptions<VM>());

    internal GroupVMBuilder(GroupVMOptions<VM> state) => _state = state;

    /// <summary>Sets the required Name.</summary>
    public GroupVMBuilder<VM> Name(string name) => new(_state with { Name = name ?? _state.Name });

    /// <summary>Sets the optional Hint (default: "").</summary>
    public GroupVMBuilder<VM> Hint(string hint) => new(_state with { Hint = hint ?? _state.Hint });

    /// <summary>Sets the required Services (hub + dispatcher).</summary>
    public GroupVMBuilder<VM> Services(IMessageHub hub, IDispatcher dispatcher)
        => new(_state with { Hub = hub ?? _state.Hub, Dispatcher = dispatcher ?? _state.Dispatcher });

    /// <summary>
    /// Sets the required Services by resolving <see cref="IMessageHub"/> and
    /// <see cref="IDispatcher"/> from <paramref name="serviceProvider"/>.
    /// Use with <c>services.AddVMx()</c>.
    /// </summary>
    public GroupVMBuilder<VM> Services(IServiceProvider serviceProvider)
    {
        var (hub, dispatcher) = BuilderServices.Resolve(serviceProvider);
        return Services(hub, dispatcher);
    }

    /// <summary>
    /// Sets the required children factory. The factory is invoked lazily on
    /// Construct. For a group with no initial children, pass
    /// <c>() =&gt; Array.Empty&lt;VM&gt;()</c> (per spec/10 §3 / ADR-0035).
    /// </summary>
    public GroupVMBuilder<VM> Children(Func<IEnumerable<VM>> factory)
        => new(_state with { Children = factory ?? _state.Children });

    /// <summary>
    /// When <see langword="true"/>, children added via Add or Insert after the group
    /// reaches Constructed are automatically constructed before the CollectionChanged event fires.
    /// Default is <see langword="false"/> for backwards compatibility.
    /// </summary>
    public GroupVMBuilder<VM> AutoConstructOnAdd(bool autoConstructOnAdd)
        => new(_state with { AutoConstructOnAdd = autoConstructOnAdd });

    /// <summary>
    /// Sets the order in which destruct and dispose walk the children
    /// (default: <see cref="ChildOrder.Insertion"/>). <see cref="ChildOrder.Reverse"/>
    /// tears down the last child first; construct order is unchanged (ADR-0161).
    /// </summary>
    public GroupVMBuilder<VM> DestructOrder(ChildOrder order)
        => new(_state with { DestructOrder = order });

    /// <summary>Sets the optional OnConstruct lifecycle callback.</summary>
    public GroupVMBuilder<VM> OnConstruct(Action callback)
        => new(_state with { OnConstruct = callback ?? _state.OnConstruct });

    /// <summary>Sets the optional OnDestruct lifecycle callback.</summary>
    public GroupVMBuilder<VM> OnDestruct(Action callback)
        => new(_state with { OnDestruct = callback ?? _state.OnDestruct });

    /// <summary>
    /// Validates required fields and builds a <see cref="GroupVM{VM}"/>.
    /// </summary>
    public GroupVM<VM> Build()
    {
        BuilderValidationException.Require(_state.Name, "Name");
        BuilderValidationException.Require(_state.Hub, "Hub");
        BuilderValidationException.Require(_state.Dispatcher, "Dispatcher");
        BuilderValidationException.Require(_state.Children, "Children");

        return new GroupVM<VM>(_state);
    }
}
