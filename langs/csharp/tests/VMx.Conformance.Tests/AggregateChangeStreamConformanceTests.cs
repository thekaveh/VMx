using System.Reactive;
using System.Reactive.Disposables;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

/// <summary>Conformance tests for the dynamic aggregate change stream.</summary>
public sealed class AggregateChangeStreamConformanceTests
{
    [Fact, Trait("Conformance", "AGCH-001")]
    public void AGCH_001_InitialIsAtomicSubscriberLocalAndDoesNotReplayHistory()
    {
        var first = new TestItem("first");
        var source = new TestSource<TestItem>(first);
        using var aggregate = CreateAggregate(source);

        first.Changes.Emit();
        var withoutInitial = new List<AggregateChange<TestItem>>();
        var withInitial = new List<AggregateChange<TestItem>>();
        using var plainSubscription = aggregate.Observe().Subscribe(withoutInitial.Add);
        using var initialSubscription = aggregate.Observe(emitInitial: true).Subscribe(change =>
        {
            withInitial.Add(change);
            if (change.Reason == AggregateChangeReason.Initial)
                source.Add(new TestItem("racing"));
        });

        Assert.Empty(withoutInitial.Where(change => change.Reason == AggregateChangeReason.Initial));
        Assert.Equal(AggregateChangeReason.Initial, withInitial[0].Reason);
        Assert.Equal(AggregateChangeReason.Membership, withInitial[1].Reason);
        Assert.Single(withInitial.Where(change => change.Reason == AggregateChangeReason.Initial));
        Assert.Single(withoutInitial);
        Assert.Equal(AggregateChangeReason.Membership, withoutInitial[0].Reason);

        var queuedFirst = new TestItem("queued-first");
        var queuedSource = new TestSource<TestItem>(queuedFirst);
        using var queuedAggregate = CreateAggregate(queuedSource);
        var lateChanges = new List<AggregateChange<TestItem>>();
        IDisposable? lateSubscription = null;
        using var drivingSubscription = queuedAggregate.Observe().Subscribe(change =>
        {
            if (change.Reason != AggregateChangeReason.Item) return;
            queuedSource.Add(new TestItem("queued-before-subscribe"));
            lateSubscription = queuedAggregate.Observe(emitInitial: true).Subscribe(lateChanges.Add);
        });

        queuedFirst.Changes.Emit();

        Assert.Single(lateChanges);
        Assert.Equal(AggregateChangeReason.Initial, lateChanges[0].Reason);
        lateSubscription!.Dispose();
    }

    [Fact, Trait("Conformance", "AGCH-002")]
    public void AGCH_002_SetupRaceCommitsLatestMembershipAndStagesBehindMembership()
    {
        var first = new TestItem("first");
        var raced = new TestItem("raced");
        var source = new TestSource<TestItem>(first);
        var firstSnapshot = true;
        source.SnapshotOverride = () =>
        {
            TestItem[] snapshot = source.Items.ToArray();
            if (firstSnapshot)
            {
                firstSnapshot = false;
                source.AddWithoutPulse(raced);
                source.Pulse();
            }

            return snapshot;
        };

        using var aggregate = CreateAggregate(source);
        Assert.Equal(2, source.SnapshotCount);
        Assert.Equal(1, first.Changes.SubscribeCount);
        Assert.Equal(1, raced.Changes.SubscribeCount);

        var observed = new List<AggregateChange<TestItem>>();
        using var subscription = aggregate.Observe().Subscribe(observed.Add);
        var synchronous = new TestItem("synchronous");
        synchronous.Changes.EmitOnSubscribe = true;

        source.Add(synchronous);

        Assert.Equal(
            new[] { AggregateChangeReason.Membership, AggregateChangeReason.Item },
            observed.Select(change => change.Reason));
        Assert.Same(synchronous, observed[1].Item);

        var setupStructuralObserved = new List<AggregateChange<TestItem>>();
        var setupStructuralFirst = new TestItem("setup-structural-first");
        var setupStructuralRaced = new TestItem("setup-structural-raced");
        var setupStructuralSource = new TestSource<TestItem>(setupStructuralFirst);
        IDisposable? setupStructuralSubscription = null;
        Thread? setupStructuralThread = null;
        var runStructuralRace = true;
        setupStructuralSource.SnapshotOverride = () =>
        {
            TestItem[] snapshot = setupStructuralSource.Items.ToArray();
            if (!runStructuralRace) return snapshot;

            runStructuralRace = false;
            setupStructuralSource.AddWithoutPulse(setupStructuralRaced);
            var constructingAggregate = Assert.IsType<AggregateChangeStream<TestItem>>(
                setupStructuralSource.CallbackTarget);
            setupStructuralSubscription = constructingAggregate.Observe()
                .Subscribe(setupStructuralObserved.Add);
            setupStructuralThread = setupStructuralSource.PulseOnBackgroundAndWaitUntilBlocked();
            return snapshot;
        };

        using var setupStructuralAggregate = CreateAggregate(setupStructuralSource);
        Assert.True(setupStructuralThread!.Join(HangGuard));
        Assert.Equal(1, setupStructuralRaced.Changes.SubscribeCount);
        Assert.Empty(setupStructuralObserved);
        setupStructuralSubscription!.Dispose();

        var setupItemObserved = new List<AggregateChange<TestItem>>();
        var setupItem = new TestItem("setup-item");
        var setupItemSource = new TestSource<TestItem>(setupItem);
        IDisposable? setupItemSubscription = null;
        setupItem.Changes.BeforeBackgroundEmitOnSubscribe = () =>
        {
            var constructingAggregate = Assert.IsType<AggregateChangeStream<TestItem>>(
                setupItemSource.CallbackTarget);
            setupItemSubscription = constructingAggregate.Observe().Subscribe(setupItemObserved.Add);
        };
        setupItem.Changes.EmitFromBackgroundOnSubscribe = true;

        using var setupItemAggregate = CreateAggregate(setupItemSource);
        Assert.True(setupItem.Changes.BackgroundEmitThread!.Join(HangGuard));
        Assert.Empty(setupItemObserved);
        setupItemSubscription!.Dispose();
    }

    [Fact, Trait("Conformance", "AGCH-003")]
    public void AGCH_003_SelectedChangeCarriesCurrentMemberIdentity()
    {
        var item = new TestItem("nested");
        var source = new TestSource<TestItem>(item);
        using var aggregate = CreateAggregate(source);
        var observed = new List<AggregateChange<TestItem>>();
        using var subscription = aggregate.Observe().Subscribe(observed.Add);

        item.Changes.Emit();

        var envelope = Assert.Single(observed);
        Assert.Equal(AggregateChangeReason.Item, envelope.Reason);
        Assert.Same(item, envelope.Item);
    }

    [Fact, Trait("Conformance", "AGCH-004")]
    public void AGCH_004_ZeroRefcountAndTerminalEpochsStaySilentUntilReadd()
    {
        var first = new TestItem("first");
        var second = new TestItem("second");
        // `live` is never terminal, so its zero-refcount removal is the only
        // thing that can detach it: a deferred detach is observable.
        var live = new TestItem("live");
        var source = new ServicedObservableCollection<TestItem> { first, second, live };
        using var aggregate = CreateAggregate(source);
        var observed = new List<AggregateChange<TestItem>>();
        // Record (outside the aggregate's delivery path) the detach count seen
        // at each Membership delivery while a member is absent from the source.
        var disposeCountsAtMembership = new List<int>();
        var liveDisposeCountsAtMembership = new List<int>();
        using var subscription = aggregate.Observe().Subscribe(change =>
        {
            if (change.Reason == AggregateChangeReason.Membership && !source.Contains(first))
                disposeCountsAtMembership.Add(first.Changes.DisposeCount);
            if (change.Reason == AggregateChangeReason.Membership && !source.Contains(live))
                liveDisposeCountsAtMembership.Add(live.Changes.DisposeCount);
            observed.Add(change);
        });

        first.Changes.Complete();
        first.Changes.EmitStale();
        second.Changes.Error(new SelectedStreamException());
        second.Changes.EmitStale();
        Assert.Empty(observed);

        source.Move(0, 1);
        source.ReplaceAll(new[] { second, first, live });
        source.Add(first);
        Assert.Equal(1, first.Changes.SubscribeCount);
        Assert.Equal(1, second.Changes.SubscribeCount);
        Assert.Equal(1, live.Changes.SubscribeCount);

        source.Remove(first);
        Assert.Equal(1, first.Changes.DisposeCount);
        Assert.Empty(disposeCountsAtMembership);
        source.Remove(first);
        Assert.Equal(1, first.Changes.DisposeCount);
        Assert.Equal([1], disposeCountsAtMembership);
        Assert.Equal(AggregateChangeReason.Membership, observed.Last().Reason);
        first.Changes.EmitStale();
        source.Add(first);
        Assert.Equal(2, first.Changes.SubscribeCount);
        first.Changes.Emit();
        Assert.Same(first, observed.Last().Item);

        // A live (non-terminal) member's zero-refcount removal detaches it
        // before that Membership is delivered.
        Assert.Equal(0, live.Changes.DisposeCount);
        source.Remove(live);
        Assert.Equal([1], liveDisposeCountsAtMembership);
        Assert.Equal(1, live.Changes.DisposeCount);
        Assert.Equal(AggregateChangeReason.Membership, observed.Last().Reason);
        live.Changes.EmitStale();
        Assert.Equal(AggregateChangeReason.Membership, observed.Last().Reason);
    }

    [Fact, Trait("Conformance", "AGCH-004")]
    public void AGCH_004_ReplaceToZeroRefcountDetachesBeforeMembership()
    {
        var replaced = new TestItem("replaced");
        var replacement = new TestItem("replacement");
        var source = new ServicedObservableCollection<TestItem> { replaced };
        using var aggregate = CreateAggregate(source);
        var detachCountsAtMembership = new List<int>();
        var observed = new List<AggregateChange<TestItem>>();
        using var subscription = aggregate.Observe().Subscribe(change =>
        {
            if (change.Reason == AggregateChangeReason.Membership)
                detachCountsAtMembership.Add(replaced.Changes.DisposeCount);
            observed.Add(change);
        });

        source[0] = replacement;

        Assert.Equal([1], detachCountsAtMembership);
        Assert.Equal(1, replacement.Changes.SubscribeCount);
        replaced.Changes.EmitStale();
        Assert.DoesNotContain(observed, change => change.Reason == AggregateChangeReason.Item);

        // Replace retaining the same identity keeps its epoch and subscription.
        source[0] = replacement;
        Assert.Equal(1, replacement.Changes.SubscribeCount);
        Assert.Equal(0, replacement.Changes.DisposeCount);
        replacement.Changes.Emit();
        Assert.Same(replacement, observed.Last().Item);
    }

    [Fact, Trait("Conformance", "AGCH-005")]
    public void AGCH_005_KeyedResetRebuildsTransactionallyAndRetainsIdentities()
    {
        var first = new TestItem("first");
        var retained = new TestItem("retained");
        var added = new TestItem("added");
        var source = new KeyedServicedObservableCollection<string, TestItem>(item => item.Name)
        {
            first,
            retained,
        };
        using var aggregate = CreateAggregate(source);
        var observed = new List<AggregateChange<TestItem>>();
        using var subscription = aggregate.Observe().Subscribe(observed.Add);

        source.ReplaceAll(new[] { retained, added });

        Assert.Single(observed);
        Assert.Equal(AggregateChangeReason.Membership, observed[0].Reason);
        Assert.Equal(1, first.Changes.DisposeCount);
        Assert.Equal(1, retained.Changes.SubscribeCount);
        Assert.Equal(1, added.Changes.SubscribeCount);
        added.Changes.Emit();
        Assert.Same(added, observed.Last().Item);
    }

    [Fact, Trait("Conformance", "AGCH-006")]
    public void AGCH_006_DuplicateReferencesShareOneRefcountedSubscription()
    {
        var item = new TestItem("duplicate");
        var source = new ServicedObservableCollection<TestItem> { item, item };
        using var aggregate = CreateAggregate(source);
        var observed = new List<AggregateChange<TestItem>>();
        var detachCountsAtMembership = new List<int>();
        using var subscription = aggregate.Observe().Subscribe(change =>
        {
            if (change.Reason == AggregateChangeReason.Membership)
                detachCountsAtMembership.Add(item.Changes.DisposeCount);
            observed.Add(change);
        });

        Assert.Equal(1, item.Changes.SubscribeCount);
        item.Changes.Emit();
        Assert.Single(observed.Where(change => change.Reason == AggregateChangeReason.Item));

        source.RemoveAt(0);
        Assert.Equal(0, item.Changes.DisposeCount);
        item.Changes.Emit();
        Assert.Equal(2, observed.Count(change => change.Reason == AggregateChangeReason.Item));

        source.RemoveAt(0);
        Assert.Equal(1, item.Changes.DisposeCount);
        // First removal: subscription still live at its Membership; final
        // removal: detached before its Membership was delivered.
        Assert.Equal([0, 1], detachCountsAtMembership);
        item.Changes.EmitStale();
        Assert.Equal(2, observed.Count(change => change.Reason == AggregateChangeReason.Item));
    }

    [Fact, Trait("Conformance", "AGCH-007")]
    public void AGCH_007_NestedExceptionalBatchEmitsOnceAndPreservesBodyFailure()
    {
        var item = new TestItem("item");
        var source = new TestSource<TestItem>(item);
        using var aggregate = CreateAggregate(source);
        var observed = new List<AggregateChange<TestItem>>();
        using var safe = aggregate.Observe().Subscribe(observed.Add);
        using var throwing = aggregate.Observe().Subscribe(change =>
        {
            if (change.Reason == AggregateChangeReason.Batch)
                throw new DeliveryException();
        });
        var added = new TestItem("added");

        BodyException failure = Assert.Throws<BodyException>(() =>
            aggregate.Batch(() => aggregate.Batch(() =>
            {
                source.Add(added);
                item.Changes.Emit();
                throw new BodyException();
            })));

        Assert.NotNull(failure);
        Assert.Single(observed);
        Assert.Equal(AggregateChangeReason.Batch, observed[0].Reason);
        source.Remove(item);
        Assert.Equal(AggregateChangeReason.Membership, observed.Last().Reason);

        Assert.Throws<DeliveryException>(() => aggregate.Batch(added.Changes.Emit));
    }

    [Fact, Trait("Conformance", "AGCH-008")]
    public void AGCH_008_EmptyBatchAndMovePreserveSilenceAndSubscriptionsAcrossSourceFamilies()
    {
        var first = new TestItem("first");
        var second = new TestItem("second");
        var source = new TestSource<TestItem>(first, second);
        using var aggregate = CreateAggregate(source);
        var observed = new List<AggregateChange<TestItem>>();
        using var subscription = aggregate.Observe().Subscribe(observed.Add);

        aggregate.Batch(() => { });
        Assert.Empty(observed);
        source.Move(0, 1);
        Assert.Single(observed);
        Assert.Equal(AggregateChangeReason.Membership, observed[0].Reason);
        Assert.Equal(1, first.Changes.SubscribeCount);
        Assert.Equal(0, first.Changes.DisposeCount);

        var pendingItem = new TestItem("pending-item");
        var pendingSource = new TestSource<TestItem>(pendingItem);
        using var pendingAggregate = CreateAggregate(pendingSource);
        var pendingObserved = new List<AggregateChange<TestItem>>();
        var drivePendingBatch = true;
        using var pendingSubscription = pendingAggregate.Observe().Subscribe(change =>
        {
            pendingObserved.Add(change);
            if (!drivePendingBatch || change.Reason != AggregateChangeReason.Item) return;
            drivePendingBatch = false;
            pendingAggregate.Batch(() => pendingSource.Add(new TestItem("pending-added")));
        });

        pendingItem.Changes.Emit();
        Assert.Equal(
            new[] { AggregateChangeReason.Item, AggregateChangeReason.Batch },
            pendingObserved.Select(change => change.Reason));
        pendingObserved.Clear();
        pendingAggregate.Batch(() => { });
        Assert.Empty(pendingObserved);

        var eligibilityItem = new TestItem("eligibility-item");
        var eligibilitySource = new TestSource<TestItem>(eligibilityItem);
        using var eligibilityAggregate = CreateAggregate(eligibilitySource);
        var earlyBatchChanges = new List<AggregateChange<TestItem>>();
        var lateBatchChanges = new List<AggregateChange<TestItem>>();
        using var earlyBatchSubscription = eligibilityAggregate.Observe()
            .Subscribe(earlyBatchChanges.Add);
        IDisposable? lateBatchSubscription = null;

        eligibilityAggregate.Batch(() =>
        {
            eligibilityItem.Changes.Emit();
            lateBatchSubscription = eligibilityAggregate.Observe().Subscribe(lateBatchChanges.Add);
        });

        Assert.Single(earlyBatchChanges);
        Assert.Equal(AggregateChangeReason.Batch, earlyBatchChanges[0].Reason);
        Assert.Empty(lateBatchChanges);
        lateBatchSubscription!.Dispose();

        earlyBatchChanges.Clear();
        var joinedBeforeSecondChange = new List<AggregateChange<TestItem>>();
        IDisposable? joinedBeforeSecondSubscription = null;
        eligibilityAggregate.Batch(() =>
        {
            eligibilityItem.Changes.Emit();
            joinedBeforeSecondSubscription = eligibilityAggregate.Observe()
                .Subscribe(joinedBeforeSecondChange.Add);
            eligibilityItem.Changes.Emit();
        });

        Assert.Single(earlyBatchChanges);
        Assert.Single(joinedBeforeSecondChange);
        Assert.Equal(AggregateChangeReason.Batch, joinedBeforeSecondChange[0].Reason);
        joinedBeforeSecondSubscription!.Dispose();

        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var child = ComponentVM<string>.Builder()
            .Name("child").Services(hub, dispatcher).Model("before").Build();
        var composite = CompositeVM<ComponentVM<string>>.Builder()
            .Name("composite").Services(hub, dispatcher)
            .Children(() => Array.Empty<ComponentVM<string>>()).Build();
        var group = GroupVM<ComponentVM<string>>.Builder()
            .Name("group").Services(hub, dispatcher)
            .Children(() => Array.Empty<ComponentVM<string>>()).Build();
        AssertMembershipCapability(composite, child);
        AssertMembershipCapability(group, child);
    }

    [Fact, Trait("Conformance", "AGCH-009")]
    public void AGCH_009_ReentrantRemovalIsFifoAndRejectsQueuedStaleEpochWork()
    {
        var item = new TestItem("item");
        var source = new TestSource<TestItem>(item);
        using var aggregate = CreateAggregate(source);
        var observed = new List<AggregateChange<TestItem>>();
        using var subscription = aggregate.Observe().Subscribe(change =>
        {
            observed.Add(change);
            if (change.Reason == AggregateChangeReason.Item)
            {
                source.Remove(item);
                item.Changes.EmitStale();
            }
        });

        item.Changes.Emit();

        Assert.Equal(
            new[] { AggregateChangeReason.Item, AggregateChangeReason.Membership },
            observed.Select(change => change.Reason));
        source.Add(item);
        Assert.Equal(2, item.Changes.SubscribeCount);
        item.Changes.Emit();
        Assert.Equal(2, observed.Count(change => change.Reason == AggregateChangeReason.Item));
    }

    [Fact, Trait("Conformance", "AGCH-010")]
    public void AGCH_010_FailureDisposalOwnershipAndSubscriberEffectsAreBounded()
    {
        var valid = new TestItem("valid");
        var nullSource = new TestSource<TestItem>();
        nullSource.AddWithoutPulse(null!);
        Assert.Throws<ArgumentException>(() => CreateAggregate(nullSource));
        Assert.Equal(0, nullSource.StructuralSubscriberCount);

        var constructionFailure = new TestSource<TestItem>(valid, new TestItem("bad"));
        Assert.Throws<SelectorException>(() => new AggregateChangeStream<TestItem>(
            constructionFailure,
            item => item.Name == "bad" ? throw new SelectorException() : item.Changes));
        Assert.Equal(0, constructionFailure.StructuralSubscriberCount);
        Assert.Equal(1, valid.Changes.DisposeCount);

        var staged = new TestItem("staged");
        var subscribeFailureItem = new TestItem("subscribe-failure");
        var subscribeFailure = new SubscriptionException();
        subscribeFailureItem.Changes.SubscribeError = subscribeFailure;
        var subscriptionFailureSource = new TestSource<TestItem>(staged, subscribeFailureItem);
        Exception observedSubscriptionFailure = Assert.Throws<SubscriptionException>(() =>
            CreateAggregate(subscriptionFailureSource));
        Assert.Same(subscribeFailure, observedSubscriptionFailure);
        Assert.Equal(1, staged.Changes.DisposeCount);
        Assert.Equal(0, subscriptionFailureSource.StructuralSubscriberCount);

        var nullSelectedSource = new TestSource<TestItem>(new TestItem("null-selected"));
        Assert.Throws<InvalidOperationException>(() => new AggregateChangeStream<TestItem>(
            nullSelectedSource,
            _ => null!));
        Assert.Equal(0, nullSelectedSource.StructuralSubscriberCount);

        var laterValid = new TestItem("later-valid");
        var laterBad = new TestItem("later-bad");
        var source = new TestSource<TestItem>(laterValid);
        using var aggregate = new AggregateChangeStream<TestItem>(
            source,
            item => item.Name == "later-bad" ? throw new SelectorException() : item.Changes);
        Exception? terminal = null;
        var completed = 0;
        using var subscription = aggregate.Observe().Subscribe(_ => { }, error => terminal = error, () => completed++);

        source.Add(laterBad);

        Assert.IsType<SelectorException>(terminal);
        Assert.Equal(0, source.StructuralSubscriberCount);
        Assert.Equal(1, laterValid.Changes.DisposeCount);
        source.Add(new TestItem("ignored"));
        Assert.IsType<SelectorException>(terminal);

        aggregate.Dispose();
        aggregate.Dispose();
        Assert.Equal(0, laterValid.DisposeCount);
        Assert.Equal(0, completed);

        var componentHub = new TestHub();
        var dispatcher = new TestDispatcher();
        var component = ComponentVM<string>.Builder()
            .Name("component").Services(componentHub, dispatcher).Model("before").Build();
        var components = new ServicedObservableCollection<ComponentVM<string>> { component };
        using var componentAggregate = AggregateChangeStream.ForComponents(components);
        var componentChanges = new List<AggregateChange<ComponentVM<string>>>();
        var componentCompletions = 0;
        using var componentSubscription = componentAggregate.Observe().Subscribe(
            componentChanges.Add,
            () => componentCompletions++);
        component.Model = "after";
        Assert.Contains(componentChanges, change =>
            change.Reason == AggregateChangeReason.Item && ReferenceEquals(change.Item, component));

        componentAggregate.Dispose();
        componentAggregate.Dispose();
        Assert.Equal(1, componentCompletions);
        Assert.Equal("after", component.Model);

        var reentrantFirst = new TestItem("reentrant-first");
        var reentrantSecond = new TestItem("reentrant-second");
        var reentrantSource = new TestSource<TestItem>(reentrantFirst);
        using var reentrantAggregate = CreateAggregate(reentrantSource);
        var safeChanges = new List<AggregateChange<TestItem>>();
        var lateInitialChanges = new List<AggregateChange<TestItem>>();
        IDisposable? lateInitialSubscription = null;
        var throwOnce = true;
        using var failingObserver = reentrantAggregate.Observe().Subscribe(change =>
        {
            if (!throwOnce || change.Reason != AggregateChangeReason.Item) return;
            throwOnce = false;
            reentrantSource.Add(reentrantSecond);
            lateInitialSubscription = reentrantAggregate.Observe(emitInitial: true)
                .Subscribe(lateInitialChanges.Add);
            throw new DeliveryException();
        });
        using var safeObserver = reentrantAggregate.Observe().Subscribe(safeChanges.Add);

        Assert.Throws<DeliveryException>(reentrantFirst.Changes.Emit);
        Assert.Single(lateInitialChanges);
        Assert.Equal(AggregateChangeReason.Initial, lateInitialChanges[0].Reason);
        reentrantSecond.Changes.Emit();
        Assert.Equal(1, reentrantSecond.Changes.SubscribeCount);
        Assert.Contains(safeChanges, change =>
            change.Reason == AggregateChangeReason.Item && ReferenceEquals(change.Item, reentrantSecond));
        lateInitialSubscription!.Dispose();

        var completionItem = new TestItem("completion-item");
        var completionSource = new TestSource<TestItem>(completionItem);
        using var completionAggregate = CreateAggregate(completionSource);
        var completionCount = 0;
        using var completionFailingObserver = completionAggregate.Observe().Subscribe(change =>
        {
            if (change.Reason != AggregateChangeReason.Item) return;
            completionAggregate.Dispose();
            throw new DeliveryException();
        });
        using var completionObserver = completionAggregate.Observe().Subscribe(
            _ => { },
            () => completionCount++);
        Assert.Throws<DeliveryException>(completionItem.Changes.Emit);
        Assert.Equal(1, completionCount);

        var silentItem = new TestItem("silent");
        var silentSource = new TestSource<TestItem>(silentItem);
        var silentAggregate = CreateAggregate(silentSource);
        var silentChanges = new List<AggregateChange<TestItem>>();
        using var silentObserver = silentAggregate.Observe().Subscribe(silentChanges.Add);
        silentAggregate.Dispose();
        silentAggregate.Dispose();
        silentItem.Changes.Emit();
        silentSource.Add(new TestItem("after-dispose"));
        Assert.Empty(silentChanges);
    }

    [Fact, Trait("Conformance", "AGCH-011")]
    public void AGCH_011_SubscribersOfOneEnvelopeReceiveItInSubscriptionOrder()
    {
        var source = new TestSource<TestItem>(new TestItem("first"));
        var aggregate = CreateAggregate(source);
        var order = new List<string>();
        var subscriptions = Enumerable.Range(0, 5)
            .Select(label => aggregate.Observe().Subscribe(
                change => order.Add($"{change.Reason}:{label}"),
                () => order.Add($"Completed:{label}")))
            .ToList();

        source.Add(new TestItem("plain"));
        Assert.Equal(Enumerable.Range(0, 5).Select(label => $"Membership:{label}"), order);

        order.Clear();
        aggregate.Batch(() => source.Add(new TestItem("batched")));
        Assert.Equal(Enumerable.Range(0, 5).Select(label => $"Batch:{label}"), order);

        order.Clear();
        aggregate.Dispose();
        Assert.Equal(Enumerable.Range(0, 5).Select(label => $"Completed:{label}"), order);
        subscriptions.ForEach(subscription => subscription.Dispose());
    }

    private static readonly int[] ResubscribedOrder = [0, 2, 3, 4, 1];

    [Fact, Trait("Conformance", "AGCH-011")]
    public void AGCH_011_ResubscriptionReceivesEnvelopesLast()
    {
        var source = new TestSource<TestItem>(new TestItem("first"));
        using var aggregate = CreateAggregate(source);
        var order = new List<int>();
        var completions = new List<int>();
        IDisposable Observe(int label) => aggregate.Observe().Subscribe(
            _ => order.Add(label),
            () => completions.Add(label));
        var subscriptions = Enumerable.Range(0, 5).Select(Observe).ToList();

        subscriptions[1].Dispose();
        subscriptions[1] = Observe(1);
        source.Add(new TestItem("plain"));
        Assert.Equal(ResubscribedOrder, order);

        order.Clear();
        aggregate.Batch(() => source.Add(new TestItem("batched")));
        Assert.Equal(ResubscribedOrder, order);

        aggregate.Dispose();
        Assert.Equal(ResubscribedOrder, completions);
        subscriptions.ForEach(subscription => subscription.Dispose());
    }

    // AGCH-012 (ADR-0214, #1325): the aggregate holds no gate while it calls the
    // source, the selector, a selected stream's subscribe or a subscription's
    // disposal. A source that raises its structural callback under its own lock
    // therefore cannot deadlock with the aggregate.
    private static readonly TimeSpan JoinBound = TimeSpan.FromSeconds(5);

    [Fact, Trait("Conformance", "AGCH-012")]
    public void AGCH_012_SetupDoesNotDeadlockWithASourceThatNotifiesUnderItsLock()
    {
        var source = new LockingSource();
        var first = new LockedItem("first");
        var second = new LockedItem("second");
        source.AddThenNotify(first);
        Thread? adder = null;
        AggregateChangeStream<LockedItem>? aggregate = null;
        IObservable<Unit> Select(LockedItem item)
        {
            if (ReferenceEquals(item, first) && adder is null)
            {
                adder = Background(() => source.AddUnderLock(second));
                Assert.True(source.Holding.Wait(JoinBound));
                Thread.Sleep(200);
            }

            return item.Changes;
        }

        Thread constructor = Background(() => aggregate = new AggregateChangeStream<LockedItem>(source, Select));

        Assert.True(constructor.Join(JoinBound));
        Assert.True(adder!.Join(JoinBound));
        var changes = new List<AggregateChange<LockedItem>>();
        using var subscription = aggregate!.Observe().Subscribe(changes.Add);
        second.Changes.OnNext(Unit.Default);
        AggregateChange<LockedItem> change = Assert.Single(changes);
        Assert.Equal(AggregateChangeReason.Item, change.Reason);
        Assert.Same(second, change.Item);
        aggregate.Dispose();
    }

    [Fact, Trait("Conformance", "AGCH-012")]
    public void AGCH_012_DrainDoesNotDeadlockWithASourceThatNotifiesUnderItsLock()
    {
        var source = new LockingSource();
        var trigger = new LockedItem("trigger");
        var second = new LockedItem("second");
        Thread? adder = null;
        IObservable<Unit> Select(LockedItem item)
        {
            if (ReferenceEquals(item, trigger) && adder is null)
            {
                adder = Background(() => source.AddUnderLock(second));
                Assert.True(source.Holding.Wait(JoinBound));
                Thread.Sleep(200);
            }

            return item.Changes;
        }

        using var aggregate = new AggregateChangeStream<LockedItem>(source, Select);
        var changes = new List<AggregateChange<LockedItem>>();
        using var subscription = aggregate.Observe().Subscribe(changes.Add);

        Thread drainer = Background(() => source.AddThenNotify(trigger));

        Assert.True(drainer.Join(JoinBound));
        Assert.True(adder!.Join(JoinBound));
        changes.Clear();
        second.Changes.OnNext(Unit.Default);
        AggregateChange<LockedItem> change = Assert.Single(changes);
        Assert.Equal(AggregateChangeReason.Item, change.Reason);
        Assert.Same(second, change.Item);
    }

    [Fact, Trait("Conformance", "AGCH-012")]
    public void AGCH_012_DisposeDoesNotDeadlockWithASourceThatNotifiesUnderItsLock()
    {
        var source = new LockingSource();
        source.AddThenNotify(new LockedItem("first"));
        var aggregate = new AggregateChangeStream<LockedItem>(source, item => item.Changes);
        // The adder holds the source lock, waits so that Dispose reaches the
        // unsubscribe (which takes the same lock), then raises the callback.
        source.WhileHoldingLock = () => Thread.Sleep(200);

        Thread adder = Background(() => source.AddUnderLock(new LockedItem("second")));
        Assert.True(source.Holding.Wait(JoinBound));
        Thread disposer = Background(aggregate.Dispose);

        Assert.True(disposer.Join(JoinBound));
        Assert.True(adder.Join(JoinBound));
        Assert.Equal(0, source.HandlerCount);
    }

    private static Thread Background(Action action)
    {
        var thread = new Thread(() => action()) { IsBackground = true };
        thread.Start();
        return thread;
    }

    // ADR-0214, #1325: setup holds no gate, so a Dispose() can run before setup
    // commits. Setup then releases what it subscribed instead of keeping it.
    [Fact]
    public void DisposeDuringSetupReleasesTheStagedAndStructuralSubscriptions()
    {
        var staged = new TestItem("staged");
        var stagedSource = new TestSource<TestItem>(staged);
        var stagedAggregate = new AggregateChangeStream<TestItem>(stagedSource, item =>
        {
            Assert.IsType<AggregateChangeStream<TestItem>>(stagedSource.CallbackTarget).Dispose();
            return item.Changes;
        });

        Assert.Equal(1, staged.Changes.SubscribeCount);
        Assert.Equal(1, staged.Changes.DisposeCount);
        Assert.Equal(0, stagedSource.StructuralSubscriberCount);
        stagedAggregate.Dispose();

        var structural = new TestItem("structural");
        var structuralSource = new TestSource<TestItem>(structural);
        structuralSource.AfterSubscribe = () =>
            Assert.IsType<AggregateChangeStream<TestItem>>(structuralSource.CallbackTarget).Dispose();
        var structuralAggregate = CreateAggregate(structuralSource);

        Assert.Equal(0, structuralSource.StructuralSubscriberCount);
        Assert.Equal(0, structuralSource.SnapshotCount);
        Assert.Equal(0, structural.Changes.SubscribeCount);
        structuralAggregate.Dispose();
    }

    [Fact]
    public void Batch_After_Completion_Or_Failure_Names_The_Full_Type_Name()
    {
        var expected = typeof(AggregateChangeStream<TestItem>).FullName;

        var completedSource = new TestSource<TestItem>(new TestItem("completed"));
        var completed = CreateAggregate(completedSource);
        completed.Dispose();
        var completedError = Assert.Throws<ObjectDisposedException>(() => completed.Batch(() => { }));
        Assert.Equal(expected, completedError.ObjectName);

        var failedSource = new TestSource<TestItem>(new TestItem("valid"));
        using var failed = new AggregateChangeStream<TestItem>(
            failedSource,
            item => item.Name == "later-bad" ? throw new SelectorException() : item.Changes);
        Exception? terminal = null;
        using var subscription = failed.Observe().Subscribe(_ => { }, error => terminal = error);

        failedSource.Add(new TestItem("later-bad"));

        Assert.IsType<SelectorException>(terminal);
        var failedError = Assert.Throws<ObjectDisposedException>(() => failed.Batch(() => { }));
        Assert.Equal(expected, failedError.ObjectName);
    }

    private static AggregateChangeStream<TestItem> CreateAggregate(
        IObservableMembershipSource<TestItem> source) =>
        new(source, item => item.Changes);

    private static void AssertMembershipCapability(
        IList<ComponentVM<string>> collection,
        ComponentVM<string> child)
    {
        var source = Assert.IsAssignableFrom<IObservableMembershipSource<ComponentVM<string>>>(collection);
        var pulses = 0;
        using var subscription = source.SubscribeMembership(() => pulses++);
        collection.Add(child);
        Assert.Equal(1, pulses);
        Assert.Single(source.Snapshot());
        collection.Remove(child);
        Assert.Equal(2, pulses);
    }

    private sealed class TestSource<T> : IObservableMembershipSource<T>
        where T : class
    {
        private readonly List<Action> _handlers = new();

        internal TestSource(params T[] items) => Items.AddRange(items);

        internal List<T> Items { get; } = new();

        internal Func<IReadOnlyList<T>>? SnapshotOverride { get; set; }

        internal int SnapshotCount { get; private set; }

        internal int StructuralSubscriberCount => _handlers.Count;

        internal object? CallbackTarget { get; private set; }

        internal Action? AfterSubscribe { get; set; }

        public IReadOnlyList<T> Snapshot()
        {
            SnapshotCount++;
            return SnapshotOverride?.Invoke() ?? Items.ToArray();
        }

        public IDisposable SubscribeMembership(Action callback)
        {
            CallbackTarget = callback.Target;
            _handlers.Add(callback);
            IDisposable subscription = Disposable.Create(() => _handlers.Remove(callback));
            AfterSubscribe?.Invoke();
            return subscription;
        }

        internal void Add(T item)
        {
            Items.Add(item);
            Pulse();
        }

        internal void AddWithoutPulse(T item) => Items.Add(item);

        internal void Remove(T item)
        {
            Items.Remove(item);
            Pulse();
        }

        internal void Move(int oldIndex, int newIndex)
        {
            T item = Items[oldIndex];
            Items.RemoveAt(oldIndex);
            Items.Insert(newIndex, item);
            Pulse();
        }

        internal void Pulse()
        {
            foreach (Action handler in _handlers.ToArray()) handler();
        }

        /// <summary>
        /// Pulses on a background thread and waits until that thread blocks or
        /// finishes. Setup holds no gate while it snapshots (ADR-0214), so the
        /// pulse may finish at once.
        /// </summary>
        internal Thread PulseOnBackgroundAndWaitUntilBlocked()
        {
            var thread = new Thread(Pulse);
            thread.Start();
            Assert.True(SpinWait.SpinUntil(
                () => (thread.ThreadState & (ThreadState.WaitSleepJoin | ThreadState.Stopped)) != 0,
                HangGuard));
            return thread;
        }
    }

    private sealed class TestItem : IDisposable
    {
        internal TestItem(string name) => Name = name;

        internal string Name { get; }

        internal CountedObservable Changes { get; } = new();

        internal int DisposeCount { get; private set; }

        public void Dispose() => DisposeCount++;
    }

    private sealed class CountedObservable : IObservable<Unit>
    {
        private readonly List<Observation> _observations = new();

        internal int SubscribeCount { get; private set; }

        internal int DisposeCount { get; private set; }

        internal bool EmitOnSubscribe { get; set; }

        internal bool EmitFromBackgroundOnSubscribe { get; set; }

        internal Action? BeforeBackgroundEmitOnSubscribe { get; set; }

        internal Thread? BackgroundEmitThread { get; private set; }

        internal Exception? SubscribeError { get; set; }

        public IDisposable Subscribe(IObserver<Unit> observer)
        {
            SubscribeCount++;
            if (SubscribeError is not null) throw SubscribeError;
            var observation = new Observation(observer);
            _observations.Add(observation);
            if (EmitOnSubscribe) observer.OnNext(Unit.Default);
            if (EmitFromBackgroundOnSubscribe)
            {
                BeforeBackgroundEmitOnSubscribe?.Invoke();
                BackgroundEmitThread = new Thread(() => observer.OnNext(Unit.Default));
                BackgroundEmitThread.Start();
                Assert.True(SpinWait.SpinUntil(
                    () => (BackgroundEmitThread.ThreadState
                        & (ThreadState.WaitSleepJoin | ThreadState.Stopped)) != 0,
                    HangGuard));
            }
            return Disposable.Create(() =>
            {
                if (!observation.Active) return;
                observation.Active = false;
                DisposeCount++;
            });
        }

        internal void Emit()
        {
            foreach (Observation observation in _observations.Where(item => item.Active).ToArray())
                observation.Observer.OnNext(Unit.Default);
        }

        internal void EmitStale()
        {
            foreach (Observation observation in _observations.ToArray())
                observation.Observer.OnNext(Unit.Default);
        }

        internal void Complete()
        {
            foreach (Observation observation in _observations.Where(item => item.Active).ToArray())
                observation.Observer.OnCompleted();
        }

        internal void Error(Exception error)
        {
            foreach (Observation observation in _observations.Where(item => item.Active).ToArray())
                observation.Observer.OnError(error);
        }

        private sealed class Observation
        {
            internal Observation(IObserver<Unit> observer) => Observer = observer;

            internal IObserver<Unit> Observer { get; }

            internal bool Active { get; set; } = true;
        }
    }

    /// <summary>
    /// A membership source that adds an item and raises its structural callback
    /// while it holds its own lock. Its snapshot and unsubscribe take that lock.
    /// </summary>
    private sealed class LockingSource : IObservableMembershipSource<LockedItem>
    {
        private readonly object _lock = new();
        private readonly List<LockedItem> _items = new();
        private readonly List<Action> _handlers = new();

        internal ManualResetEventSlim Holding { get; } = new();

        internal Action? WhileHoldingLock { get; set; }

        internal int HandlerCount
        {
            get
            {
                lock (_lock) return _handlers.Count;
            }
        }

        public IReadOnlyList<LockedItem> Snapshot()
        {
            lock (_lock) return _items.ToArray();
        }

        public IDisposable SubscribeMembership(Action callback)
        {
            lock (_lock) _handlers.Add(callback);
            return Disposable.Create(() =>
            {
                lock (_lock) _handlers.Remove(callback);
            });
        }

        internal void AddUnderLock(LockedItem item)
        {
            lock (_lock)
            {
                _items.Add(item);
                Holding.Set();
                WhileHoldingLock?.Invoke();
                foreach (Action handler in _handlers.ToArray()) handler();
            }
        }

        internal void AddThenNotify(LockedItem item)
        {
            Action[] handlers;
            lock (_lock)
            {
                _items.Add(item);
                handlers = _handlers.ToArray();
            }

            foreach (Action handler in handlers) handler();
        }
    }

    private sealed class LockedItem
    {
        internal LockedItem(string name) => Name = name;

        internal string Name { get; }

        internal System.Reactive.Subjects.Subject<Unit> Changes { get; } = new();
    }

    private sealed class BodyException : Exception;

    private sealed class DeliveryException : Exception;

    private sealed class SelectedStreamException : Exception;

    private sealed class SelectorException : Exception;

    private sealed class SubscriptionException : Exception;
}
