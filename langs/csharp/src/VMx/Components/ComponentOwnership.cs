using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using VMx.Internal;

namespace VMx.Components;

/// <summary>Shared identity validation and old-parent staging for container mutations.</summary>
internal static class ComponentOwnership
{
    private static readonly object Coordinator = new();

    private sealed class ReservationBatch : IDisposable
    {
        private readonly OwnershipState[] _states;
        private readonly bool _exclusive;
        private bool _disposed;

        internal ReservationBatch(OwnershipState[] states, bool exclusive = false)
        {
            _states = states;
            _exclusive = exclusive;
        }

        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            if (_exclusive)
                foreach (var state in _states) state.InProgress = false;
            for (var index = _states.Length - 1; index >= 0; index--)
                Exit(_states[index]);
        }
    }

    private sealed class OwnershipState
    {
        internal readonly object Gate = new();
        internal bool InProgress;

        // Re-entrant holds by the thread that holds Gate; guarded by Gate.
        internal int HoldCount;
    }

    // Records the holder of an identity in the wait graph on its first hold, so
    // a thread that waits for the identity can see a wait-for cycle through
    // it (#1047). Call only while holding the gate.
    private static void Hold(OwnershipState state)
    {
        if (state.HoldCount++ == 0)
            WaitForGraph.Shared.Acquire(state.Gate, Environment.CurrentManagedThreadId);
    }

    // Leaves the gate; the last exit removes the holder from the wait graph.
    private static void Exit(OwnershipState state)
    {
        if (--state.HoldCount == 0) WaitForGraph.Shared.Release(state.Gate);
        Monitor.Exit(state.Gate);
    }

    // Waits until the holder of a blocked identity lets it go. The wait joins
    // the wait graph: a wait that would close a wait-for cycle through
    // membership transactions, ownership gates or both is refused instead of
    // deadlocking (#1047).
    private static void WaitForRelease(OwnershipState blocked)
    {
        var caller = Environment.CurrentManagedThreadId;
        var waits = WaitForGraph.Shared;
        if (!waits.TryBeginWait(blocked.Gate, caller))
            throw new InvalidOperationException(
                "A component ownership transaction is in progress on a thread that " +
                "waits for this one; waiting would deadlock.");
        try
        {
            Monitor.Enter(blocked.Gate);
            Monitor.Exit(blocked.Gate);
        }
        finally
        {
            waits.EndWait(caller);
        }
    }

    private static readonly ConditionalWeakTable<IComponentVM, OwnershipState> States = new();

    private static OwnershipState StateFor(IComponentVM child)
        => States.GetValue(child.GetOwnershipIdentity(), static _ => new OwnershipState());

    private static OwnershipState[] AcquireStates(IEnumerable<IComponentVM> children)
    {
        var states = children
            .Select(StateFor)
            .Distinct()
            .ToArray();
        while (true)
        {
            var acquired = new List<OwnershipState>(states.Length);
            OwnershipState? blocked = null;
            lock (Coordinator)
            {
                foreach (var state in states)
                {
                    if (Monitor.TryEnter(state.Gate))
                    {
                        Hold(state);
                        acquired.Add(state);
                    }
                    else
                    {
                        blocked = state;
                        break;
                    }
                }
                if (blocked is null) return states;
                for (var index = acquired.Count - 1; index >= 0; index--)
                    Exit(acquired[index]);
            }

            // Never wait for one identity while retaining the coordinator or
            // another identity. Once the blocker moves, retry the complete set.
            WaitForRelease(blocked);
        }
    }

    internal static IDisposable BeginReservationBatch(IEnumerable<IComponentVM> children)
        => new ReservationBatch(AcquireStates(children));

    /// <summary>
    /// True while an ownership transaction holds the identity of
    /// <paramref name="child"/>. Read without the identity's gate, so a caller
    /// never waits for that transaction.
    /// </summary>
    internal static bool IsInProgress(IComponentVM child)
        => Volatile.Read(ref StateFor(child).InProgress);

    internal static IDisposable BeginExclusiveReservationBatch(
        IEnumerable<IComponentVM> children)
    {
        var states = AcquireStates(children);
        if (states.Any(state => state.InProgress))
        {
            for (var index = states.Length - 1; index >= 0; index--)
                Exit(states[index]);
            throw new InvalidOperationException(
                "An ownership transaction is already in progress for a reserved component.");
        }
        foreach (var state in states) state.InProgress = true;
        return new ReservationBatch(states, exclusive: true);
    }

    internal static void CommitThenPublish(
        ParentTransferToken? transfer,
        Action publish)
        => CommitThenPublish([transfer], publish);

    internal static void CommitThenPublish(
        IEnumerable<ParentTransferToken?> transfers,
        Action publish)
    {
        ExceptionDispatchInfo? firstError = null;
        foreach (var transfer in transfers)
            FirstFailure.Capture(ref firstError, transfer, static token => token?.Commit());
        FirstFailure.Capture(ref firstError, publish);
        firstError?.Throw();
    }

    // True when an owner on the chain from parent up through OwnerParent has the
    // given canonical identity (ADR-0124). A link with no Owner is skipped.
    internal static bool IsOwnerOnChain(IParentCompositeVM? parent, IComponentVM identity)
    {
        for (IParentCompositeVM? cursor = parent; cursor is not null; cursor = cursor.OwnerParent)
            if (cursor.Owner is not null &&
                ReferenceEquals(cursor.Owner.GetOwnershipIdentity(), identity))
                return true;
        return false;
    }

    internal static ParentTransferToken? BeginTransfer(
        IComponentVM child,
        IParentCompositeVM destination)
    {
        var identity = child.GetOwnershipIdentity();
        var state = StateFor(identity);
        AcquireStates([identity]);
        if (state.InProgress)
        {
            Exit(state);
            throw new InvalidOperationException(
                $"Cannot transfer '{child.Name}': an ownership transaction is already in progress.");
        }
        state.InProgress = true;

        ParentTransferToken? staged;
        try
        {
            if (destination.ContainsChild(child))
                throw new InvalidOperationException(
                    $"Cannot add '{child.Name}': the destination already contains that identity.");

            if (IsOwnerOnChain(destination, identity))
                throw new InvalidOperationException(
                    $"Cannot add '{child.Name}': the operation would create a parent cycle.");

            // A container refuses a view-model that has an owner (ADR-0236 §2.1 rule 2).
            if (identity.GetMemberOwner() is { } owner)
                throw new InvalidOperationException(
                    $"Cannot add '{child.Name}': it is a member of '{owner.Name}'.");

            staged = child.GetParent()?.DetachForTransfer(child);
        }
        catch
        {
            state.InProgress = false;
            Exit(state);
            throw;
        }

        void Finish(bool commit)
        {
            try
            {
                if (staged is not null)
                {
                    if (commit) staged.Commit();
                    else staged.Rollback();
                }
            }
            finally
            {
                state.InProgress = false;
                Exit(state);
            }
        }

        return new ParentTransferToken(() => Finish(true), () => Finish(false));
    }
}
