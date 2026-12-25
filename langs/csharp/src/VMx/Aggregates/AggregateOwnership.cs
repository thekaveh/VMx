using VMx.Components;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Aggregates;

internal static class AggregateOwnership
{
    /// <summary>
    /// Runs one slot factory. When it throws, the candidates that earlier
    /// factories of the same population built are disposed, then the failure
    /// propagates (#1324).
    /// </summary>
    internal static T Build<T>(AggregateParent parent, List<IComponentVM> built, Func<T> factory)
        where T : class, IComponentVM
    {
        T next;
        try { next = factory(); }
        catch
        {
            UnownedCandidates.Dispose(parent, built);
            throw;
        }
        built.Add(next);
        return next;
    }

    /// <summary>
    /// Replaces the slots, then publishes them with <paramref name="notify"/>
    /// after the ownership reservation is released. A replacement that
    /// commits the slots and then fails publishes them before it throws.
    /// Returns false when the slots were not replaced. While native tracking
    /// is on, it is one library mutation, and the slot nodes commit where the
    /// slots are stored, before the first send (R15.2).
    /// </summary>
    internal static bool Replace(
        AggregateParent parent,
        IComponentVM?[] previous,
        IComponentVM[] next,
        Action assign,
        Action notify)
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Mutation,
            (Parent: parent, Previous: previous, Next: next, Assign: assign, Notify: notify),
            static s =>
            {
                if (!ReplaceSlots(s.Parent, s.Previous, s.Next, s.Assign, s.Notify)) return false;
                s.Notify();
                return true;
            });

    /// <summary>
    /// Reserves the new identities across validation, cleanup and commit.
    /// A replacement that commits the slots and then fails calls
    /// <paramref name="notifyCommittedError"/> before it throws.
    /// </summary>
    private static bool ReplaceSlots(
        AggregateParent parent,
        IComponentVM?[] previous,
        IComponentVM[] next,
        Action assign,
        Action notifyCommittedError)
    {
        IDisposable reservation;
        try
        {
            reservation = ComponentOwnership.BeginExclusiveReservationBatch(next);
            try { Validate(parent, next); }
            catch
            {
                reservation.Dispose();
                throw;
            }
        }
        catch
        {
            // The preflight refused the population: the old slots stay, and
            // the candidates nobody else owns are disposed (#1324).
            UnownedCandidates.Dispose(parent, next);
            throw;
        }
        using var _ = reservation;
        System.Runtime.ExceptionServices.ExceptionDispatchInfo? firstError = null;
        foreach (var child in previous)
        {
            if (child is not null) FirstFailure.Capture(ref firstError, child.Dispose);
        }
        // The terminal check and the assignment are one step under the owner's
        // lifecycle gate: a concurrent disposal either sees the committed slots
        // in its cascade snapshot, or makes this commit fail (spec/08 §4).
        if (!parent.CommitUnlessDisposing(assign))
        {
            foreach (var child in next) FirstFailure.Capture(ref firstError, child.Dispose);
            firstError?.Throw();
            return false;
        }
        if (ReactiveGraph.NativeTracking) parent.CommitSlots(next.Length);
        Commit(parent, previous, next);
        // R4.2 (c): the populated slots of an activated aggregate are
        // activated, before their own construct.
        parent.ActivateAttached(next);
        if (firstError is not null)
        {
            notifyCommittedError();
            firstError.Throw();
        }
        return true;
    }

    internal static void Validate(IParentCompositeVM parent, params IComponentVM[] children)
    {
        for (var index = 0; index < children.Length; index++)
        {
            var child = children[index];
            var identity = child.GetOwnershipIdentity();
            if (children.Take(index).Any(candidate =>
                    ReferenceEquals(candidate.GetOwnershipIdentity(), identity)))
                throw new InvalidOperationException(
                    "Aggregate factories returned the same canonical component identity more than once.");
            var existingParent = child.GetParent();
            if (existingParent is not null)
                throw new InvalidOperationException(
                    $"Cannot populate aggregate slot with '{child.Name}': it already has a parent.");
            if (child.GetMemberOwner() is not null)
                throw new InvalidOperationException(
                    $"Cannot populate aggregate slot with '{child.Name}': it already has an owner.");

            if (ComponentOwnership.IsOwnerOnChain(parent, identity))
                throw new InvalidOperationException(
                    $"Cannot populate aggregate slot with '{child.Name}': parent cycle.");
        }
    }

    internal static void Commit(
        IParentCompositeVM parent,
        IEnumerable<IComponentVM?> previous,
        IEnumerable<IComponentVM> next)
    {
        foreach (var child in previous.OfType<IComponentVM>())
            if (ReferenceEquals(child.GetParent(), parent)) child.SetParent(null);
        foreach (var child in next) child.SetParent(parent);
    }
}
