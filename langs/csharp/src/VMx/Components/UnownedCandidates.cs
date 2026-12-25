using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Lifecycle;

namespace VMx.Components;

/// <summary>
/// Disposes the candidates that a failed population built and nobody owns
/// (#1324). A population fails when a later factory or projector throws, or
/// when its preflight refuses it before the commit.
/// </summary>
internal static class UnownedCandidates
{
    /// <summary>
    /// Disposes each candidate that has no parent, that no other view-model
    /// registered as its member (ADR-0407), that is in no other ownership
    /// transaction, and that is not an owner on the ancestor chain of
    /// <paramref name="parent"/>. Each canonical identity is disposed once.
    /// The disposal is best-effort: the population's own failure is the one
    /// that propagates.
    /// <para>
    /// The parent and in-progress checks take no lock. If another thread
    /// starts to attach a candidate after the checks, this cleanup can still
    /// dispose it. A factory's fresh output is normally reachable only by the
    /// failed population, so the window is narrow.
    /// </para>
    /// </summary>
    internal static void Dispose(IParentCompositeVM parent, IEnumerable<IComponentVM?> candidates)
    {
        var seen = new HashSet<IComponentVM>(ComponentVMBase.ChildReferenceComparer.Instance);
        foreach (var candidate in candidates)
        {
            if (candidate is null) continue;
            var identity = candidate.GetOwnershipIdentity();
            if (!seen.Add(identity)) continue;
            if (HasOwner(candidate)) continue;
            if (ComponentOwnership.IsOwnerOnChain(parent, identity)) continue;
            ExceptionDispatchInfo? ignored = null;
            FirstFailure.Capture(ref ignored, candidate.Dispose);
        }
    }

    /// <summary>
    /// Ends the life of a child that a library operation removed from its container: destructs
    /// it when it is Constructed, and then disposes it. A child that has an owner again is
    /// skipped (spec/06 §4.5 rule 9 and §10 rule 4). Both steps run, and
    /// <paramref name="failure"/> keeps the first failure.
    /// </summary>
    internal static void Retire(IComponentVM child, ref ExceptionDispatchInfo? failure)
    {
        if (HasOwner(child)) return;
        if (child.Status == ConstructionStatus.Constructed) FirstFailure.Capture(ref failure, child.Destruct);
        FirstFailure.Capture(ref failure, child.Dispose);
    }

    /// <summary>
    /// Whether <paramref name="vm"/> has a parent or a member owner, or an ownership
    /// transaction holds it.
    /// </summary>
    internal static bool HasOwner(IComponentVM vm)
        => vm.GetParent() is not null
            || vm.GetMemberOwner() is not null
            || ComponentOwnership.IsInProgress(vm.GetOwnershipIdentity());
}
