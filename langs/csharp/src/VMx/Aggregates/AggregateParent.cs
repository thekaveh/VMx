using VMx.Components;

namespace VMx.Aggregates;

internal sealed class AggregateParent(ComponentVMBase owner, IAggregateSlots slots)
    : IParentCompositeVM
{
    public IComponentVM Owner => owner;

    /// <summary>
    /// Assigns the aggregate's new slots in one step with the owner's terminal
    /// check; see <see cref="ComponentVMBase.CommitUnlessDisposing"/>.
    /// </summary>
    internal bool CommitUnlessDisposing(Action assign) => owner.CommitUnlessDisposing(assign);

    /// <summary>Activates the populated slots when the aggregate is activated (R4.2 c).</summary>
    internal void ActivateAttached(IComponentVM[] slots) => owner.ActivateAttached(slots);

    public IParentCompositeVM? OwnerParent => owner.GetParent();
    public bool SupportsChildSelection => false;
    public IComponentVM? CurrentChild => null;
    public void SelectChild(IComponentVM vm) { }
    public void DeselectChild(IComponentVM vm) { }
    public void ChildDisposed(IComponentVM vm) { }
    public bool ContainsChild(IComponentVM vm)
    {
        var identity = vm.GetOwnershipIdentity();
        return slots.EnumerateSlots().Any(child =>
            ReferenceEquals(child.GetOwnershipIdentity(), identity));
    }
    public ParentTransferToken DetachForTransfer(IComponentVM vm)
        => throw new InvalidOperationException(
            $"Cannot transfer '{vm.Name}' out of a fixed aggregate slot.");
}
