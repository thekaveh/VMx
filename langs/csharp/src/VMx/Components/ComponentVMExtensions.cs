using VMx.Lifecycle;

namespace VMx.Components;

/// <summary>
/// Extension helpers for <see cref="IComponentVM"/> → <see cref="IComponentVMInternals"/> cast.
/// Used internally by composite and group implementations.
/// </summary>
internal static class ComponentVMExtensions
{
    internal static void SetParent(this IComponentVM vm, IParentCompositeVM? parent)
        => (vm as IComponentVMInternals)?.SetParent(parent);

    internal static IParentCompositeVM? GetParent(this IComponentVM vm)
        => (vm as IComponentVMInternals)?.Parent;

    internal static IComponentVM GetOwnershipIdentity(this IComponentVM vm)
        => (vm as IComponentVMInternals)?.OwnershipIdentity ?? vm;

    internal static IComponentVM? GetMemberOwner(this IComponentVM vm)
        => (vm.GetOwnershipIdentity() as IComponentVMInternals)?.MemberOwner;

    internal static void SetMemberOwner(this IComponentVM vm, IComponentVM? owner)
    {
        if (vm.GetOwnershipIdentity() is IComponentVMInternals internals) internals.MemberOwner = owner;
    }

    internal static bool CommitIsCurrent(this IComponentVM vm, bool value)
        => (vm as IComponentVMInternals)?.CommitIsCurrent(value) ?? false;

    internal static void PublishIsCurrent(this IComponentVM vm)
        => (vm as IComponentVMInternals)?.PublishIsCurrent();

    internal static Task ConstructOrJoinAsync(this IComponentVM vm)
        => vm is IComponentVMInternals internals
            ? internals.ConstructOrJoinAsync()
            : vm.ConstructAsync();

    // A custom IComponentVM exposes no join, so one still Constructing is
    // driven through its own ConstructAsync. Any other status is final: a
    // joined child is never restarted.
    internal static Task JoinConstructAsync(this IComponentVM vm)
        => vm is IComponentVMInternals internals
            ? internals.JoinConstructAsync()
            : vm.Status == ConstructionStatus.Constructing
                ? vm.ConstructAsync()
                : Task.CompletedTask;

    // Joins a destruct already in flight (#754); otherwise destructs through
    // the VM's own DestructAsync, so a forwarding decorator's override still
    // runs (spec/09). A destruct that another thread starts between the join
    // check and that call is joined too (ADR-0218 rule 6, #1375). A custom
    // IComponentVM exposes no join: its DestructAsync rejects a destruct
    // already in flight.
    internal static Task DestructOrJoinAsync(this IComponentVM vm)
    {
        var internals = vm as IComponentVMInternals;
        if (internals?.TryJoinDestructAsync() is { } joined) return joined;
        (vm as ComponentVMBase)?.DestructOrJoinProbeForTesting?.Invoke();
        try
        {
            return vm.DestructAsync();
        }
        catch (StatusTransitionException) when (internals is not null)
        {
            if (internals.TryJoinDestructAsync() is { } started) return started;
            if (vm.Status == ConstructionStatus.Destructed) return Task.CompletedTask;
            throw;
        }
    }
}
