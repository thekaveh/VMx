using VMx.Reactive;

namespace VMx.Components;

/// <summary>
/// Internal interface allowing composites to set Parent and IsCurrent on children
/// without exposing these mutators on the public IComponentVM contract.
/// </summary>
internal interface IComponentVMInternals
{
    IParentCompositeVM? Parent { get; }
    IComponentVM OwnershipIdentity { get; }

    /// <summary>
    /// The view-model that registered this one with <c>OwnMember</c> or
    /// <c>Member</c>, until that view-model takes its members for disposal or
    /// this one reaches Disposed (spec/02 §7.1, ADR-0403).
    /// </summary>
    IComponentVM? MemberOwner { get; set; }
    void SetParent(IParentCompositeVM? parent);
    bool CommitIsCurrent(bool value);
    void PublishIsCurrent();
    Task ConstructOrJoinAsync();
    Task JoinConstructAsync();
    Task? TryJoinDestructAsync();

    /// <summary>
    /// Under the lifecycle gate: a construct is in flight (or its Constructed
    /// state awaits publication), or the VM is Constructed. An add that lost
    /// the start of its child to the walk leaves the child alone then
    /// (ADR-0218 rule 6).
    /// </summary>
    bool ConstructInFlightOrConstructed();

    /// <summary>
    /// The reactive host of a forwarding decorator once it registered (R3.8);
    /// null for a decorator that registered nothing and for a view-model,
    /// which is the host of its own registrations.
    /// </summary>
    IReactiveHost? DecoratorHost { get; }

    /// <summary>The view-model that a forwarding decorator wraps directly; null for a view-model.</summary>
    IComponentVM? Wrapped { get; }
}
