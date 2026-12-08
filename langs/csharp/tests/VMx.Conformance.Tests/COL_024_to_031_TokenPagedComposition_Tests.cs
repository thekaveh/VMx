using FluentAssertions;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Lifecycle;
using VMx.Services;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: COL-024..COL-031 — token pagination and composite source paging.
/// </summary>
public class COL_024_to_031_TokenPagedCompositionTests
{
    [Fact, Trait("Conformance", "COL-024")]
    public void COL_024_TokenPagedInitialState()
    {
        var sut = new TokenPagedComposition<int, string>(_ =>
            Task.FromResult(new TokenPage<int, string>([1, 2], "next")));

        sut.Items.Should().BeEmpty();
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeTrue();
        sut.LoadMoreCommand.CanExecute(null).Should().BeTrue();
    }

    [Fact, Trait("Conformance", "COL-025")]
    public async Task COL_025_LoadMoreAppendsItemsAndAdvancesToken()
    {
        var calls = new List<string?>();
        var sut = new TokenPagedComposition<int, string>(token =>
        {
            calls.Add(token);
            return Task.FromResult(token is null
                ? new TokenPage<int, string>([1, 2], "two")
                : new TokenPage<int, string>([3], null));
        });

        await sut.LoadMoreCommand.ExecuteAsync();
        sut.Items.Should().Equal(1, 2);
        sut.CurrentToken.Should().Be("two");
        sut.HasMore.Should().BeTrue();

        await sut.LoadMoreCommand.ExecuteAsync();
        sut.Items.Should().Equal(1, 2, 3);
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeFalse();
        calls.Should().Equal(null, "two");
    }

    [Fact]
    public async Task LoadMore_Does_Not_Mutate_Or_Notify_When_Disposed_During_Fetch()
    {
        var page = new TaskCompletionSource<TokenPage<int, string>>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        using var sut = new TokenPagedComposition<int, string>(_ => page.Task);
        var collectionEvents = 0;
        var propertyEvents = 0;
        sut.CollectionChanged += (_, _) => collectionEvents++;
        sut.PropertyChanged += (_, _) => propertyEvents++;

        var load = sut.LoadMoreCommand.ExecuteAsync();
        sut.Dispose();
        page.SetResult(new TokenPage<int, string>([1, 2], "next"));
        await load;

        sut.Items.Should().BeEmpty();
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeTrue();
        collectionEvents.Should().Be(0);
        propertyEvents.Should().Be(0);
    }

    // Value-type cursors (#332): a non-nullable value type cannot represent the
    // absent initial/terminal token, so TToken must be a reference type or Nullable<T>.
    [Fact]
    public void NonNullableValueTypeToken_IsRejectedWithNullableGuidance()
    {
        var act = () => new TokenPagedComposition<int, int>(_ =>
            Task.FromResult(new TokenPage<int, int>([1], 0)));

        act.Should().Throw<NotSupportedException>()
            .WithMessage("*Int32?*null*");
    }

    [Fact]
    public async Task OptionalIntegerCursor_TreatsZeroAsAValidTokenAndNullAsExhaustion()
    {
        var calls = new List<int?>();
        using var sut = new TokenPagedComposition<int, int?>(token =>
        {
            calls.Add(token);
            return Task.FromResult(token switch
            {
                null => new TokenPage<int, int?>([1], 0),
                0 => new TokenPage<int, int?>([2], 5),
                _ => new TokenPage<int, int?>([3], null),
            });
        });

        sut.HasMore.Should().BeTrue();
        sut.CurrentToken.Should().BeNull();
        sut.LoadMoreCommand.CanExecute(null).Should().BeTrue();

        await sut.LoadMoreCommand.ExecuteAsync();
        sut.Items.Should().Equal(1);
        sut.CurrentToken.Should().Be(0);
        sut.HasMore.Should().BeTrue("a zero cursor is a valid continuation, not exhaustion");
        sut.LoadMoreCommand.CanExecute(null).Should().BeTrue();

        await sut.LoadMoreCommand.ExecuteAsync();
        sut.Items.Should().Equal(1, 2);
        sut.CurrentToken.Should().Be(5);
        sut.HasMore.Should().BeTrue();

        await sut.LoadMoreCommand.ExecuteAsync();
        sut.Items.Should().Equal(1, 2, 3);
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeFalse();
        sut.LoadMoreCommand.CanExecute(null).Should().BeFalse();
        calls.Should().Equal(null, 0, 5);
    }

    [Fact]
    public async Task OptionalIntegerCursor_RefreshToAnEmptyTerminalPageReportsExhaustion()
    {
        var refreshed = false;
        using var sut = new TokenPagedComposition<int, int?>(token => Task.FromResult(
            refreshed
                ? new TokenPage<int, int?>([], null)
                : token is null
                    ? new TokenPage<int, int?>([1], 0)
                    : new TokenPage<int, int?>([2], null)));
        await sut.LoadMoreCommand.ExecuteAsync();
        sut.CurrentToken.Should().Be(0);

        refreshed = true;
        await sut.RefreshCommand.ExecuteAsync();

        sut.Items.Should().BeEmpty();
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeFalse();
        sut.LoadMoreCommand.CanExecute(null).Should().BeFalse();
    }

    [Fact]
    public async Task OptionalIntegerCursor_FailingLoaderLeavesItemsAndCursorUnchanged()
    {
        var fail = false;
        using var sut = new TokenPagedComposition<int, int?>(token => fail
            ? Task.FromException<TokenPage<int, int?>>(new InvalidOperationException("offline"))
            : Task.FromResult(new TokenPage<int, int?>([1], 0)));
        await sut.LoadMoreCommand.ExecuteAsync();

        fail = true;
        var act = () => sut.LoadMoreCommand.ExecuteAsync();

        await act.Should().ThrowAsync<InvalidOperationException>();
        sut.Items.Should().Equal(1);
        sut.CurrentToken.Should().Be(0);
        sut.HasMore.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "COL-026")]
    public async Task COL_026_TerminalTokenDisablesLoadMore()
    {
        var sut = new TokenPagedComposition<int, string>(_ =>
            Task.FromResult(new TokenPage<int, string>([1], null)));

        await sut.LoadMoreCommand.ExecuteAsync();

        sut.HasMore.Should().BeFalse();
        sut.LoadMoreCommand.CanExecute(null).Should().BeFalse();
    }

    // #1161 / spec 21 §6.2 (ADR-0169): pages [1] and [101] are loaded, then a
    // refresh commits a terminal token after LoadMore was admitted but before its
    // body starts. The load must fetch nothing and append nothing. Before the fix
    // it refetched page 1 with the null token and appended it again.
    [Fact, Trait("Conformance", "COL-026")]
    public async Task COL_026_TerminalTokenCommittedAfterAdmission_LoadFetchesNothing()
    {
        var calls = new List<string?>();
        var queued = new Queue<TokenPage<int, string>>();
        var sut = new TokenPagedComposition<int, string>(token =>
        {
            calls.Add(token);
            if (queued.Count > 0) return Task.FromResult(queued.Dequeue());
            return Task.FromResult(token is null
                ? new TokenPage<int, string>([1], "1")
                : new TokenPage<int, string>([101], "2"));
        });
        await sut.LoadMoreCommand.ExecuteAsync().WaitAsync(HangGuard);
        await sut.LoadMoreCommand.ExecuteAsync().WaitAsync(HangGuard);
        sut.Items.Should().Equal(1, 101);
        sut.CurrentToken.Should().Be("2");

        var resets = 0;
        sut.CollectionChanged += (_, _) => resets++;
        var callsBeforeCommit = 0;
        var armed = true;
        // AsyncRelayCommand raises CanExecuteChanged after admission and before
        // the task body, so this handler commits a terminal refresh in that window.
        sut.LoadMoreCommand.CanExecuteChanged += (_, _) =>
        {
            if (!armed) return;
            armed = false;
            callsBeforeCommit = calls.Count;
            queued.Enqueue(new TokenPage<int, string>([1, 101, 555], null));
            // Without the fix the load fetches null again; give it page 1.
            queued.Enqueue(new TokenPage<int, string>([1], null));
            sut.RefreshCommand.ExecuteAsync().IsCompleted.Should().BeTrue(
                "the refresh fetch completes synchronously");
        };

        await sut.LoadMoreCommand.ExecuteAsync().WaitAsync(HangGuard);

        sut.Items.Should().Equal(1, 101, 555);
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeFalse();
        calls.Skip(callsBeforeCommit).Should().Equal(
            [null], "only the refresh fetches; the gated-out load fetches nothing");
        resets.Should().Be(1, "only the refresh publishes a Reset");
        sut.LoadMoreCommand.CanExecute(null).Should().BeFalse();
    }

    // #1161 / spec 21 §6.2 (ADR-0169): a load that finds a terminal token at body
    // start is not an operation start, so it does not supersede a refresh that
    // started after the terminal commit and is still in flight.
    [Fact, Trait("Conformance", "COL-026")]
    public async Task COL_026_GatedOutLoad_DoesNotSupersedeAnInFlightRefresh()
    {
        var held = new TaskCompletionSource<TokenPage<int, string>>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        var queued = new Queue<Task<TokenPage<int, string>>>();
        var sut = new TokenPagedComposition<int, string>(token =>
        {
            if (queued.Count > 0) return queued.Dequeue();
            return Task.FromResult(token is null
                ? new TokenPage<int, string>([1], "1")
                : new TokenPage<int, string>([101], "2"));
        });
        await sut.LoadMoreCommand.ExecuteAsync().WaitAsync(HangGuard);
        await sut.LoadMoreCommand.ExecuteAsync().WaitAsync(HangGuard);

        Task? laterRefresh = null;
        var armed = true;
        sut.LoadMoreCommand.CanExecuteChanged += (_, _) =>
        {
            if (!armed) return;
            armed = false;
            // A terminal refresh commits, then a later refresh starts and holds.
            queued.Enqueue(Task.FromResult(new TokenPage<int, string>([1, 101, 555], null)));
            queued.Enqueue(held.Task);
            // Without the fix the load fetches null; give it a terminal page.
            queued.Enqueue(Task.FromResult(new TokenPage<int, string>([1], null)));
            sut.RefreshCommand.ExecuteAsync().IsCompleted.Should().BeTrue();
            laterRefresh = sut.RefreshCommand.ExecuteAsync();
        };

        await sut.LoadMoreCommand.ExecuteAsync().WaitAsync(HangGuard);
        sut.Items.Should().Equal(1, 101, 555);
        sut.HasMore.Should().BeFalse();

        held.SetResult(new TokenPage<int, string>([7], "x"));
        laterRefresh.Should().NotBeNull();
        await laterRefresh!.WaitAsync(HangGuard);

        sut.Items.Should().Equal(7);
        sut.CurrentToken.Should().Be("x");
        sut.HasMore.Should().BeTrue();
    }

    // A change driven by one command must re-raise the OTHER command's
    // CanExecuteChanged (parity with Python/TS/Swift, which share a command-changed
    // trigger): a Refresh that flips HasMore back to true re-enables LoadMore.
    [Fact]
    public async Task Refresh_ReSignals_LoadMore_CanExecuteChanged()
    {
        var pages = new Queue<TokenPage<int, string>>([
            new([1], null),    // first LoadMore → terminal token, HasMore = false
            new([2], "more"),  // Refresh refetch → non-null token, HasMore = true
        ]);
        var sut = new TokenPagedComposition<int, string>(_ => Task.FromResult(pages.Dequeue()));

        await sut.LoadMoreCommand.ExecuteAsync();
        sut.LoadMoreCommand.CanExecute(null).Should().BeFalse("terminal token disabled LoadMore");

        var loadMoreRequeries = 0;
        sut.LoadMoreCommand.CanExecuteChanged += (_, _) => loadMoreRequeries++;

        await sut.RefreshCommand.ExecuteAsync();

        sut.HasMore.Should().BeTrue("refresh refetched a page with a non-null token");
        loadMoreRequeries.Should().BeGreaterThan(0,
            "a Refresh re-enabling LoadMore must re-raise LoadMore's CanExecuteChanged");
        sut.LoadMoreCommand.CanExecute(null).Should().BeTrue();
    }

    [Fact, Trait("Conformance", "COL-027")]
    public async Task COL_027_RefreshClearsAndRefetchesFirstPage()
    {
        var pages = new Queue<TokenPage<int, string>>([
            new([1, 2], "next"),
            new([9], null),
        ]);
        var sut = new TokenPagedComposition<int, string>(token =>
        {
            token.Should().BeNull();
            return Task.FromResult(pages.Dequeue());
        });

        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();

        sut.Items.Should().Equal(9);
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeFalse();
    }

    [Fact]
    public async Task Refresh_Supersedes_An_Older_InFlight_LoadMore()
    {
        var pages = new[]
        {
            new TaskCompletionSource<TokenPage<int, string>>(
                TaskCreationOptions.RunContinuationsAsynchronously),
            new TaskCompletionSource<TokenPage<int, string>>(
                TaskCreationOptions.RunContinuationsAsynchronously),
        };
        var call = -1;
        var sut = new TokenPagedComposition<int, string>(
            _ => pages[Interlocked.Increment(ref call)].Task);

        var load = sut.LoadMoreCommand.ExecuteAsync();
        var refresh = sut.RefreshCommand.ExecuteAsync();
        pages[1].SetResult(new TokenPage<int, string>([9], "fresh"));
        await refresh;
        sut.Items.Should().Equal(9);

        pages[0].SetResult(new TokenPage<int, string>([1], "stale"));
        await load;

        sut.Items.Should().Equal(9);
        sut.CurrentToken.Should().Be("fresh");
    }

    [Fact]
    public async Task Refresh_Does_Not_Mutate_Or_Notify_When_Disposed_During_Fetch()
    {
        var page = new TaskCompletionSource<TokenPage<int, string>>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        using var sut = new TokenPagedComposition<int, string>(_ => page.Task);
        var collectionEvents = 0;
        var propertyEvents = 0;
        sut.CollectionChanged += (_, _) => collectionEvents++;
        sut.PropertyChanged += (_, _) => propertyEvents++;

        var refresh = sut.RefreshCommand.ExecuteAsync();
        sut.Dispose();
        page.SetResult(new TokenPage<int, string>([9], null));
        await refresh;

        sut.Items.Should().BeEmpty();
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeTrue();
        collectionEvents.Should().Be(0);
        propertyEvents.Should().Be(0);
    }

    [Fact, Trait("Conformance", "COL-028")]
    public async Task COL_028_RefreshDedupGuardSuppressesRedundantMutation()
    {
        var sut = new TokenPagedComposition<int, string>(_ =>
            Task.FromResult(new TokenPage<int, string>([1, 2], "next")));
        var events = 0;
        sut.CollectionChanged += (_, _) => events++;

        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();

        sut.Items.Should().Equal(1, 2);
        events.Should().Be(1);
    }

    [Fact, Trait("Conformance", "COL-029")]
    public async Task COL_029_CollectionChangedUsesReset()
    {
        var sut = new TokenPagedComposition<int, string>(_ =>
            Task.FromResult(new TokenPage<int, string>([1, 2], null)));
        var actions = new List<System.Collections.Specialized.NotifyCollectionChangedAction>();
        sut.CollectionChanged += (_, e) => actions.Add(e.Action);

        await sut.LoadMoreCommand.ExecuteAsync();

        actions.Should().Equal(System.Collections.Specialized.NotifyCollectionChangedAction.Reset);
    }

    [Fact, Trait("Conformance", "COL-030")]
    public async Task COL_030_AutoConstructsAddedComponentVMs()
    {
        var child = ComponentVM.Builder().Name("child").WithNullServices().Build();
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(new TokenPage<ComponentVM, string>([child], null)),
            autoConstructOnAdd: true);
        var observedAtReset = new List<bool>();
        sut.CollectionChanged += (_, e) =>
        {
            e.Action.Should().Be(System.Collections.Specialized.NotifyCollectionChangedAction.Reset);
            observedAtReset.Add(child.IsConstructed);
        };

        child.IsConstructed.Should().BeFalse();
        await sut.LoadMoreCommand.ExecuteAsync();

        observedAtReset.Should().Equal(
            [true],
            "the added component VM is constructed before subscribers observe the Reset");
        child.IsConstructed.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "COL-075")]
    public async Task COL_075_FailedAutoConstructLoadRollsBackThePage()
    {
        var first = ComponentVM.Builder().Name("first").WithNullServices().Build();
        var second = ComponentVM.Builder().Name("second").WithNullServices()
            .OnConstruct(() => throw new InvalidOperationException("construct failed")).Build();
        var third = ComponentVM.Builder().Name("third").WithNullServices().Build();
        var page = new[] { first, second, third };
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(new TokenPage<ComponentVM, string>(page, "next")),
            autoConstructOnAdd: true);
        var notifications = new List<string>();
        sut.CollectionChanged += (_, e) => notifications.Add(e.Action.ToString());
        sut.PropertyChanged += (_, e) => notifications.Add(e.PropertyName ?? string.Empty);

        Func<Task> load = () => sut.LoadMoreCommand.ExecuteAsync();
        await load.Should().ThrowAsync<InvalidOperationException>().WithMessage("construct failed");

        sut.Items.Should().BeEmpty();
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeTrue();
        notifications.Should().BeEmpty();
        page.Select(vm => vm.Status).Should().Equal(
            [ConstructionStatus.Destructed, ConstructionStatus.Destructed, ConstructionStatus.Destructed]);
    }

    [Fact, Trait("Conformance", "COL-075")]
    public async Task COL_075_FailedAutoConstructRefreshKeepsTheAccumulator()
    {
        var kept = ComponentVM.Builder().Name("kept").WithNullServices().Build();
        var fresh = new[]
        {
            ComponentVM.Builder().Name("fresh-1").WithNullServices().Build(),
            ComponentVM.Builder().Name("fresh-2").WithNullServices()
                .OnConstruct(() => throw new InvalidOperationException("construct failed")).Build(),
            ComponentVM.Builder().Name("fresh-3").WithNullServices().Build(),
        };
        var pages = new Queue<TokenPage<ComponentVM, string>>(
        [
            new TokenPage<ComponentVM, string>([kept], "next"),
            new TokenPage<ComponentVM, string>(fresh, null),
        ]);
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(pages.Dequeue()), autoConstructOnAdd: true);
        await sut.LoadMoreCommand.ExecuteAsync();
        var notifications = new List<string>();
        sut.CollectionChanged += (_, e) => notifications.Add(e.Action.ToString());
        sut.PropertyChanged += (_, e) => notifications.Add(e.PropertyName ?? string.Empty);

        Func<Task> refresh = () => sut.RefreshCommand.ExecuteAsync();
        await refresh.Should().ThrowAsync<InvalidOperationException>().WithMessage("construct failed");

        sut.Items.Should().ContainSingle().Which.Should().BeSameAs(kept);
        sut.CurrentToken.Should().Be("next");
        notifications.Should().BeEmpty();
        fresh.Select(vm => vm.Status).Should().Equal(
            [ConstructionStatus.Destructed, ConstructionStatus.Destructed, ConstructionStatus.Destructed]);
        kept.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact, Trait("Conformance", "COL-075")]
    public async Task COL_075_FailedAutoConstructLoadKeepsAnItemConstructedBeforeIt()
    {
        var prior = ComponentVM.Builder().Name("prior").WithNullServices().Build();
        prior.Construct();
        var fresh = ComponentVM.Builder().Name("fresh").WithNullServices().Build();
        var bad = ComponentVM.Builder().Name("bad").WithNullServices()
            .OnConstruct(() => throw new InvalidOperationException("construct failed")).Build();
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(new TokenPage<ComponentVM, string>([prior, fresh, bad], null)),
            autoConstructOnAdd: true);

        Func<Task> load = () => sut.LoadMoreCommand.ExecuteAsync();
        await load.Should().ThrowAsync<InvalidOperationException>().WithMessage("construct failed");

        sut.Items.Should().BeEmpty();
        prior.Status.Should().Be(ConstructionStatus.Constructed);
        fresh.Status.Should().Be(ConstructionStatus.Destructed);
        bad.Status.Should().Be(ConstructionStatus.Destructed);
    }

    [Fact, Trait("Conformance", "COL-075")]
    public async Task COL_075_FailedRollbackRejectsOnceWithBothFailures()
    {
        var stuck = ComponentVM.Builder().Name("stuck").WithNullServices()
            .OnDestruct(() => throw new InvalidOperationException("destruct failed")).Build();
        var bad = ComponentVM.Builder().Name("bad").WithNullServices()
            .OnConstruct(() => throw new InvalidOperationException("construct failed")).Build();
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(new TokenPage<ComponentVM, string>([stuck, bad], "next")),
            autoConstructOnAdd: true);

        Func<Task> load = () => sut.LoadMoreCommand.ExecuteAsync();

        var failure = (await load.Should().ThrowAsync<AggregateException>()).Which;
        failure.InnerExceptions.Should().HaveCount(2);
        failure.InnerExceptions[0].Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Be("construct failed");
        failure.InnerExceptions[1].Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Be("destruct failed");
        sut.Items.Should().BeEmpty();
        sut.CurrentToken.Should().BeNull();
    }

    [Fact]
    public async Task AutoConstruct_ReentrantDispose_DoesNotCommitOrFault()
    {
        TokenPagedComposition<ComponentVM, string>? sut = null;
        var child = ComponentVM.Builder()
            .Name("child")
            .WithNullServices()
            .OnConstruct(() => sut!.Dispose())
            .Build();
        sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(new TokenPage<ComponentVM, string>([child], "next")),
            autoConstructOnAdd: true);
        var collectionEvents = 0;
        var propertyEvents = 0;
        sut.CollectionChanged += (_, _) => collectionEvents++;
        sut.PropertyChanged += (_, _) => propertyEvents++;

        var act = () => sut.LoadMoreCommand.ExecuteAsync();

        await act.Should().NotThrowAsync();
        child.IsConstructed.Should().BeTrue();
        sut.Items.Should().BeEmpty("disposal won before the fetched page was committed");
        sut.CurrentToken.Should().BeNull();
        sut.HasMore.Should().BeTrue();
        collectionEvents.Should().Be(0);
        propertyEvents.Should().Be(0);
    }

    [Fact]
    public async Task Refresh_PageComparer_DoesNotRunUnderStateGate()
    {
        TokenPagedComposition<int, string>? sut = null;
        var comparerReadCompleted = false;
        sut = new TokenPagedComposition<int, string>(
            _ => Task.FromResult(new TokenPage<int, string>([1], null)),
            pagesEqual: (left, right) =>
            {
                var read = Task.Run(() => sut!.Items.Count);
                comparerReadCompleted = read.Wait(HangGuard);
                return comparerReadCompleted && left.SequenceEqual(right);
            });

        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();

        comparerReadCompleted.Should().BeTrue(
            "custom comparers must not be invoked while the composition state gate is held");
    }

    [Fact]
    public async Task CollectionObserver_ReentrantDispose_DoesNotFaultOrPublishProperties()
    {
        var sut = new TokenPagedComposition<int, string>(_ =>
            Task.FromResult(new TokenPage<int, string>([1], null)));
        var propertyEvents = 0;
        sut.CollectionChanged += (_, _) => sut.Dispose();
        sut.PropertyChanged += (_, _) => propertyEvents++;

        var act = () => sut.LoadMoreCommand.ExecuteAsync();

        await act.Should().NotThrowAsync();
        sut.Items.Should().ContainSingle().Which.Should().Be(
            1,
            "the page committed before its reset observer disposed the pager");
        propertyEvents.Should().Be(0, "disposal is terminal for later notifications");
    }

    [Fact, Trait("Conformance", "COL-031")]
    public void COL_031_PagedCompositionObservesCompositeCollectionChanges()
    {
        var composite = CompositeVM<ComponentVM>.Builder()
            .Name("source")
            .Services(NullMessageHub.Instance, NullDispatcher.Instance)
            .Children(() => [])
            .Build();
        using var sut = new PagedComposition<ComponentVM>(composite, pageSize: 2);
        var seen = new List<string?>();
        sut.PropertyChanged += (_, e) => seen.Add(e.PropertyName);

        composite.Add(ComponentVM.Builder().Name("a").WithNullServices().Build());

        sut.PageCount.Should().Be(1);
        seen.Should().Contain(nameof(PagedComposition<ComponentVM>.Items));
    }

    /// <summary>COL-077: a token pager never disposes the items it holds or drops.</summary>
    [Fact, Trait("Conformance", "COL-077")]
    public async Task COL_077_TokenPagerNeverDisposesItsItems()
    {
        var a1 = ComponentVM.Builder().Name("a1").WithNullServices().Build();
        var a2 = ComponentVM.Builder().Name("a2").WithNullServices().Build();
        var b1 = ComponentVM.Builder().Name("b1").WithNullServices().Build();
        var b2 = ComponentVM.Builder().Name("b2").WithNullServices().Build();
        var pages = new Queue<TokenPage<ComponentVM, string>>(
        [
            new TokenPage<ComponentVM, string>([a1, a2], "next"),
            new TokenPage<ComponentVM, string>([b1, b2], null),
        ]);
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(pages.Dequeue()), autoConstructOnAdd: true);
        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();

        a1.Status.Should().Be(ConstructionStatus.Constructed);
        a2.Status.Should().Be(ConstructionStatus.Constructed);
        sut.Dispose();
        sut.Dispose();
        new[] { a1, a2, b1, b2 }.Select(vm => vm.Status).Should().Equal(
            [ConstructionStatus.Constructed, ConstructionStatus.Constructed,
             ConstructionStatus.Constructed, ConstructionStatus.Constructed]);
    }

    /// <summary>COL-078: a load whose page is empty publishes no Reset, only the property notifications.</summary>
    [Fact, Trait("Conformance", "COL-078")]
    public async Task COL_078_Empty_Page_Publishes_No_Reset()
    {
        var sut = new TokenPagedComposition<int, string>(_ =>
            Task.FromResult(new TokenPage<int, string>([], null)));
        var notifications = new List<string>();
        sut.CollectionChanged += (_, _) => notifications.Add("Reset");
        sut.PropertyChanged += (_, e) => notifications.Add(e.PropertyName ?? string.Empty);

        await sut.LoadMoreCommand.ExecuteAsync().WaitAsync(HangGuard);

        notifications.Should().Equal("Items", "CurrentToken", "HasMore");
        sut.HasMore.Should().BeFalse();
    }

    /// <summary>COL-079: cleanupItem runs once for each displaced and each held item, after the Reset.</summary>
    [Fact, Trait("Conformance", "COL-079")]
    public async Task COL_079_CleanupItemRunsOnceForEachDisplacedAndHeldItem()
    {
        var a1 = new TokenItem("a1");
        var a2 = new TokenItem("a2");
        var b1 = new TokenItem("b1");
        var b2 = new TokenItem("b2");
        var pages = new Queue<TokenPage<TokenItem, string>>(
        [
            new TokenPage<TokenItem, string>([a1, a2], "next"),
            new TokenPage<TokenItem, string>([b1, b2], null),
        ]);
        var released = new List<string>();
        var releasedAtReset = new List<string>();
        var sut = new TokenPagedComposition<TokenItem, string>(
            _ => Task.FromResult(pages.Dequeue()),
            cleanupItem: item => released.Add(item.Name));
        sut.CollectionChanged += (_, _) => releasedAtReset.AddRange(released);
        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();

        releasedAtReset.Should().BeEmpty("an item is released only after the Reset that drops it");
        released.Should().Equal("a1", "a2");
        sut.Dispose();
        sut.Dispose();
        released.Should().Equal("a1", "a2", "b1", "b2");
    }

    /// <summary>COL-080: a refresh page that keeps the accumulator is released once, and the accumulator stays.</summary>
    [Fact, Trait("Conformance", "COL-080")]
    public async Task COL_080_RetainedRefreshPageIsReleasedOnce()
    {
        var a1 = new TokenItem("a1");
        var a2 = new TokenItem("a2");
        var r1 = new TokenItem("a1");
        var r2 = new TokenItem("a2");
        var pages = new Queue<TokenPage<TokenItem, string>>(
        [
            new TokenPage<TokenItem, string>([a1, a2], "next"),
            new TokenPage<TokenItem, string>([r1, r2], "next-2"),
        ]);
        var released = new List<TokenItem>();
        var sut = new TokenPagedComposition<TokenItem, string>(
            _ => Task.FromResult(pages.Dequeue()),
            pagesEqual: (left, right) => left.Select(i => i.Name).SequenceEqual(right.Select(i => i.Name)),
            cleanupItem: released.Add);
        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();

        sut.Items.Should().Equal(a1, a2);
        sut.CurrentToken.Should().Be("next-2");
        released.Should().Equal(r1, r2);
    }

    /// <summary>COL-080: a stale load page and a page that completes after dispose are each released once.</summary>
    [Fact, Trait("Conformance", "COL-080")]
    public async Task COL_080_StaleAndPostDisposePagesAreReleasedOnce()
    {
        var first = new TokenItem("first");
        var fresh = new TokenItem("fresh");
        var stale = new TokenItem("stale");
        var late = new TokenItem("late");
        var loaded = false;
        var staleGate = new TaskCompletionSource<TokenPage<TokenItem, string>>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        var lateGate = new TaskCompletionSource<TokenPage<TokenItem, string>>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        var released = new List<string>();
        var sut = new TokenPagedComposition<TokenItem, string>(token =>
        {
            if (token == "next") return staleGate.Task;
            if (!loaded)
            {
                loaded = true;
                return Task.FromResult(new TokenPage<TokenItem, string>([first], "next"));
            }
            return Task.FromResult(new TokenPage<TokenItem, string>([fresh], null));
        }, cleanupItem: item => released.Add(item.Name));
        await sut.LoadMoreCommand.ExecuteAsync();

        var staleLoad = sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();
        staleGate.SetResult(new TokenPage<TokenItem, string>([stale], "x"));
        await staleLoad;

        sut.Items.Should().Equal(fresh);
        released.Should().Equal("first", "stale");

        var lateLoad = new TokenPagedComposition<TokenItem, string>(_ => lateGate.Task,
            cleanupItem: item => released.Add(item.Name));
        var postDisposeLoad = lateLoad.LoadMoreCommand.ExecuteAsync();
        lateLoad.Dispose();
        lateGate.SetResult(new TokenPage<TokenItem, string>([late], null));
        await postDisposeLoad;

        lateLoad.Items.Should().BeEmpty();
        released.Should().Equal("first", "stale", "late");
    }

    /// <summary>COL-080: items of an auto-construct page that rolled back are released once, after the rollback.</summary>
    [Fact, Trait("Conformance", "COL-080")]
    public async Task COL_080_RolledBackAutoConstructPageIsReleasedOnce()
    {
        var first = ComponentVM.Builder().Name("first").WithNullServices().Build();
        var second = ComponentVM.Builder().Name("second").WithNullServices()
            .OnConstruct(() => throw new InvalidOperationException("construct failed")).Build();
        var page = new[] { first, second };
        var released = new List<ComponentVM>();
        var statusesAtRelease = new List<ConstructionStatus>();
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(new TokenPage<ComponentVM, string>(page, "next")),
            autoConstructOnAdd: true,
            cleanupItem: vm =>
            {
                released.Add(vm);
                statusesAtRelease.Add(vm.Status);
            });

        Func<Task> load = () => sut.LoadMoreCommand.ExecuteAsync();
        await load.Should().ThrowAsync<InvalidOperationException>().WithMessage("construct failed");

        released.Should().Equal(first, second);
        statusesAtRelease.Should().Equal(ConstructionStatus.Destructed, ConstructionStatus.Destructed);
        sut.Items.Should().BeEmpty();
    }

    /// <summary>COL-081: a failing cleanupItem skips no later cleanup, and the refresh still succeeds.</summary>
    [Fact, Trait("Conformance", "COL-081")]
    public async Task COL_081_FailingCleanupItemSkipsNoLaterCleanup()
    {
        var a1 = new TokenItem("a1");
        var a2 = new TokenItem("a2");
        var b1 = new TokenItem("b1");
        var b2 = new TokenItem("b2");
        var pages = new Queue<TokenPage<TokenItem, string>>(
        [
            new TokenPage<TokenItem, string>([a1, a2], "next"),
            new TokenPage<TokenItem, string>([b1, b2], null),
        ]);
        var received = new List<string>();
        var notifications = new List<string>();
        var sut = new TokenPagedComposition<TokenItem, string>(
            _ => Task.FromResult(pages.Dequeue()),
            cleanupItem: item =>
            {
                received.Add(item.Name);
                if (ReferenceEquals(item, a1)) throw new InvalidOperationException("cleanup failed");
            });
        await sut.LoadMoreCommand.ExecuteAsync();
        sut.CollectionChanged += (_, _) => notifications.Add("Reset");
        sut.PropertyChanged += (_, e) => notifications.Add(e.PropertyName ?? string.Empty);

        await sut.RefreshCommand.ExecuteAsync();

        received.Should().Equal("a1", "a2");
        notifications.Should().Equal("Reset", "Items", "CurrentToken", "HasMore");
        sut.Items.Should().Equal(b1, b2);
    }

    /// <summary>Without cleanupItem the same operations complete and keep the displaced items' status.</summary>
    [Fact]
    public async Task CleanupItem_Absent_LeavesDisplacedItemsUntouched()
    {
        var a1 = ComponentVM.Builder().Name("a1").WithNullServices().Build();
        var b1 = ComponentVM.Builder().Name("b1").WithNullServices().Build();
        var pages = new Queue<TokenPage<ComponentVM, string>>(
        [
            new TokenPage<ComponentVM, string>([a1], "next"),
            new TokenPage<ComponentVM, string>([b1], null),
        ]);
        var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(pages.Dequeue()), autoConstructOnAdd: true);
        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.RefreshCommand.ExecuteAsync();
        sut.Dispose();

        sut.Items.Should().Equal(b1);
        a1.Status.Should().Be(ConstructionStatus.Constructed);
        b1.Status.Should().Be(ConstructionStatus.Constructed);
    }

    private sealed class TokenItem(string name)
    {
        public string Name { get; } = name;
    }
}
