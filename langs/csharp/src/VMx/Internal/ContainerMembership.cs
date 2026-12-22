using System.Collections.Specialized;
using System.Runtime.ExceptionServices;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;

namespace VMx.Internal;

/// <summary>
/// The collection-change delivery, auto-construct-on-add, and late-child start
/// steps shared by composites and groups (spec/01 §1.4, spec/06 §5.1). Each
/// container member only forwards here with its own event, flags, start
/// records, and disposal check.
/// </summary>
internal static class ContainerMembership
{
    /// <summary>
    /// Raises the local event through <paramref name="handler"/>, then
    /// publishes one equivalent <see cref="CollectionChangedMessage{T}"/> sent
    /// by <paramref name="container"/> through the hub's ordinary <c>Send</c>
    /// (spec/01 §1.4, ADR-0142). <paramref name="canPublish"/> runs after the
    /// local handlers, so a container they dispose publishes nothing. While
    /// native tracking is on, the delivery is a publication of the container:
    /// its queued announcements go first (R9.8). The change committed the
    /// membership node where it changed the children list (R15.2).
    /// </summary>
    internal static void DeliverCollectionChanged<TContainer, VM>(
        TContainer container,
        NotifyCollectionChangedEventHandler? handler,
        NotifyCollectionChangedEventArgs args,
        Func<TContainer, bool> canPublish)
        where TContainer : ComponentVMBase
        where VM : class, IComponentVM
    {
        if (!ReactiveGraph.NativeTracking)
        {
            Deliver<TContainer, VM>(container, handler, args, canPublish);
            return;
        }
        container.PublishNative(null, (Container: container, Handler: handler, Args: args, CanPublish: canPublish),
            static s => Deliver<TContainer, VM>(s.Container, s.Handler, s.Args, s.CanPublish));
    }

    private static void Deliver<TContainer, VM>(
        TContainer container,
        NotifyCollectionChangedEventHandler? handler,
        NotifyCollectionChangedEventArgs args,
        Func<TContainer, bool> canPublish)
        where TContainer : ComponentVMBase
        where VM : class, IComponentVM
    {
        // A throwing local handler stops neither the later handlers nor the
        // hub message for the committed change (spec/01 §1.4, spec/03 §3.6,
        // #723, ADR-0191): send it, then rethrow. The first failure wins, as
        // in NotifyPropertyChanged and Python.
        ExceptionDispatchInfo? firstFailure =
            FanOut.Raise(handler, h => h(container, args));
        if (canPublish(container))
        {
            // The message carries the container's Name (ADR-0194).
            FirstFailure.Capture(
                ref firstFailure,
                (Container: container, Args: args),
                static state => state.Container.Hub.Send(
                    CollectionChangedMessage<VM>.From(state.Container, state.Args) with { SenderName = state.Container.Name }));
        }
        firstFailure?.Throw();
    }

    /// <summary>
    /// Constructs <paramref name="item"/> on add when
    /// <paramref name="autoConstructOnAdd"/> is set, the
    /// <paramref name="container"/> is Constructed, and the item is not.
    /// </summary>
    internal static void MaybeAutoConstruct<VM>(
        ComponentVMBase container,
        bool autoConstructOnAdd,
        VM item)
        where VM : class, IComponentVM
    {
        if (!autoConstructOnAdd) return;
        // While Constructing, only an add with a start record starts its
        // child; any other child is in the construct walk's snapshot.
        var status = container.Status;
        if (status != ConstructionStatus.Constructed) return;
        if (item.Status == ConstructionStatus.Constructed) return;
        item.Construct();
    }

    /// <summary>
    /// Called under the gate as an add attaches <paramref name="item"/>: an
    /// add that will auto-start the child while the
    /// <paramref name="container"/> is Constructing registers a start record
    /// the construct walk waits on.
    /// </summary>
    internal static LateChildStarts.Record? AttachLateStartLocked<VM>(
        ComponentVMBase container,
        LateChildStarts lateStarts,
        bool autoConstructOnAdd,
        VM item)
        where VM : class, IComponentVM
        => lateStarts.AttachLocked(
            item, autoConstructOnAdd && container.Status == ConstructionStatus.Constructing);

    /// <summary>The add's auto-construct of a child it attached with <paramref name="record"/>.</summary>
    internal static void AutoConstructAttached<VM>(
        ComponentVMBase container,
        LateChildStarts lateStarts,
        bool autoConstructOnAdd,
        VM item,
        LateChildStarts.Record? record)
        where VM : class, IComponentVM
    {
        if (record is null)
        {
            MaybeAutoConstruct(container, autoConstructOnAdd, item);
            return;
        }
        // The construct walk never starts a late child; it waits for this
        // attempt, then joins the child (spec/06 §5.1). The add marks the
        // record done only after it ends its membership transaction, on
        // success or after its rollback undid the attach, so the walk sees no
        // failed member and publishes Constructed outside the transaction
        // (ADR-0186, ADR-0218 rule 4).
        lateStarts.Probe(item, LateChildStage.Attached);
        if (item.Status == ConstructionStatus.Destructed)
        {
            lateStarts.Probe(item, LateChildStage.Starting);
            StartUnlessInFlight(item);
        }
        if (container.Status != ConstructionStatus.Constructing) lateStarts.Remove(item, record);
    }

    /// <summary>
    /// Starts <paramref name="item"/>, or leaves a construct of it that
    /// another starter, such as the construct walk, began after the add read
    /// its status (ADR-0218 rule 6). The add does not wait for it: the walk
    /// joins it.
    /// </summary>
    private static void StartUnlessInFlight(IComponentVM item)
    {
        try
        {
            item.Construct();
        }
        catch (StatusTransitionException) when (
            item is IComponentVMInternals internals && internals.ConstructInFlightOrConstructed())
        {
        }
    }

    /// <summary>
    /// The lifecycle compensation of a failed add, insert, replacement or
    /// population for one child (spec/06 §4.2). Only a child that was
    /// Destructed before the attempt is compensated. A Constructed child is
    /// destructed now, and a failure joins <paramref name="failures"/>. A
    /// child whose construct is still in flight is not waited for: once it
    /// settles Constructed with no parent, it is destructed (ADR-0218 rule 7).
    /// </summary>
    internal static void Compensate(
        IComponentVM child, ConstructionStatus originalStatus, List<Exception> failures)
    {
        if (originalStatus != ConstructionStatus.Destructed) return;
        var status = child.Status;
        if (status == ConstructionStatus.Constructed)
        {
            try { child.DestructAsync().GetAwaiter().GetResult(); }
            catch (Exception error) { failures.Add(error); }
            return;
        }
        if (status != ConstructionStatus.Constructing || child is not IComponentVMInternals internals) return;
        _ = internals.JoinConstructAsync().ContinueWith(
            static (settled, state) =>
            {
                // A failed construct leaves the child Destructed: nothing to undo.
                _ = settled.Exception;
                DestructIfOrphaned((IComponentVM)state!);
            },
            child,
            CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);
    }

    /// <summary>
    /// The deferred compensation: destructs a child that settled Constructed
    /// with no parent. A child that another container adopted is left alone.
    /// The failed operation already returned, so a failure here is not
    /// reported to it; a background child reports a hook failure through its
    /// own background path (spec/02 §2.5).
    /// </summary>
    private static void DestructIfOrphaned(IComponentVM child)
    {
        if (child.Status != ConstructionStatus.Constructed || child.GetParent() is not null) return;
        Task destruct;
        try { destruct = child.DestructAsync(); }
        catch (Exception) { return; }
        _ = destruct.ContinueWith(
            static failed => _ = failed.Exception,
            CancellationToken.None,
            TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);
    }
}
