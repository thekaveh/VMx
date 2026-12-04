namespace VMx.Components;

/// <summary>
/// Non-generic parent reference used by ComponentVMBase.
/// Exposes only what a child needs from its parent composite for selection logic.
/// Implemented by all ICompositeVM&lt;VM&gt; concrete classes.
/// </summary>
internal interface IParentCompositeVM
{
    /// <summary>The component that owns this child collection.</summary>
    IComponentVM? Owner { get; }

    /// <summary>The owner's own parent, used for identity-based cycle checks.</summary>
    IParentCompositeVM? OwnerParent { get; }

    /// <summary>True when children can select/deselect into a parent-owned current slot.</summary>
    bool SupportsChildSelection { get; }

    /// <summary>The currently selected child, or null.</summary>
    IComponentVM? CurrentChild { get; }

    /// <summary>Selects the given child (typed as IComponentVM).</summary>
    void SelectChild(IComponentVM vm);

    /// <summary>Deselects the given child.</summary>
    void DeselectChild(IComponentVM vm);

    /// <summary>Whether this parent contains the exact child identity.</summary>
    bool ContainsChild(IComponentVM vm);

    /// <summary>Stage-detaches a child without publishing the removal.</summary>
    ParentTransferToken DetachForTransfer(IComponentVM vm);

    /// <summary>
    /// Called once by a child after it published Disposed from its own
    /// disposal. A composite clears the child as Current (spec/06 §4.3 rule 9,
    /// ADR-0189); a parent without a selection slot ignores it.
    /// </summary>
    void ChildDisposed(IComponentVM vm);
}
