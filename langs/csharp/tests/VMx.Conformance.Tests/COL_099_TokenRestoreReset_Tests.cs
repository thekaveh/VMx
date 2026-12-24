using FluentAssertions;
using VMx.Collections;
using VMx.Commands;
using VMx.Components;
using VMx.Lifecycle;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

/// <summary>
/// COL-099..COL-101: <c>Restore</c> and <c>Reset</c> of a token pager
/// (spec/21-collections.md §6.2, ADR-0454).
/// </summary>
public class COL_099_TokenRestoreReset_Tests
{
    private static readonly string[] s_properties =
        ["Items", "CurrentToken", "HasMore", "load re-signal", "refresh re-signal"];

    private static readonly string[] s_replaced = ["Reset", .. s_properties];

    /// <summary>Serves <c>[1, 2]</c> first, then <c>[3]</c>, and records each requested token.</summary>
    private sealed class Backend
    {
        public List<string?> Requested { get; } = [];

        public Task<TokenPage<int, string>> Fetch(string? token)
        {
            Requested.Add(token);
            return Task.FromResult(token is null
                ? new TokenPage<int, string>([1, 2], "t1")
                : new TokenPage<int, string>([3], null));
        }
    }

    /// <summary>A pager that holds <c>[1]</c> with the token <c>t1</c>, and whose fetch the test settles.</summary>
    private sealed class Gated
    {
        public Gated()
        {
            Sut = new TokenPagedComposition<int, string>(_ => Page.Task, cleanupItem: Released.Add);
            Sut.Restore([1], "t1");
        }

        public TaskCompletionSource<TokenPage<int, string>> Page { get; } =
            new(TaskCreationOptions.RunContinuationsAsynchronously);

        public List<int> Released { get; } = [];

        public TokenPagedComposition<int, string> Sut { get; }
    }

    private static List<string> Trace(TokenPagedComposition<int, string> sut)
    {
        var trace = new List<string>();
        sut.CollectionChanged += (_, e) => trace.Add(e.Action.ToString());
        sut.PropertyChanged += (_, e) => trace.Add(e.PropertyName!);
        sut.LoadMoreCommand.CanExecuteChanged += (_, _) => trace.Add("load re-signal");
        sut.RefreshCommand.CanExecuteChanged += (_, _) => trace.Add("refresh re-signal");
        return trace;
    }

    private static void AssertState(
        TokenPagedComposition<int, string> sut, int[] items, string? token, bool hasMore)
    {
        sut.Items.Should().Equal(items);
        sut.CurrentToken.Should().Be(token);
        sut.HasMore.Should().Be(hasMore);
    }

    /// <summary>Runs one of the two operations.</summary>
    private static void Run(TokenPagedComposition<int, string> sut, bool restore)
    {
        if (restore) sut.Restore([7], "t2");
        else sut.Reset();
    }

    /// <summary>Asserts the state that <see cref="Run"/> leaves.</summary>
    private static void AssertRan(TokenPagedComposition<int, string> sut, bool restore)
        => AssertState(sut, restore ? [7] : [], restore ? "t2" : null, hasMore: true);

    [Fact, Trait("Conformance", "COL-099")]
    public async Task COL_099_Restore_InstallsItemsAndTokenWithoutAFetch()
    {
        var backend = new Backend();
        using var sut = new TokenPagedComposition<int, string>(backend.Fetch);
        await sut.LoadMoreCommand.ExecuteAsync();
        var trace = Trace(sut);
        var saved = new List<int> { 7, 8 };

        sut.Restore(saved, "t2");
        saved.Add(9);

        AssertState(sut, [7, 8], "t2", hasMore: true);
        trace.Should().Equal(s_replaced);
        backend.Requested.Should().Equal([null]);

        await sut.LoadMoreCommand.ExecuteAsync();
        backend.Requested.Should().Equal(null, "t2");
        AssertState(sut, [7, 8, 3], null, hasMore: false);
    }

    [Fact, Trait("Conformance", "COL-099")]
    public void COL_099_Restore_WithATerminalToken_LeavesNothingToLoad()
    {
        using var sut = new TokenPagedComposition<int, string>(new Backend().Fetch);
        var trace = Trace(sut);

        // The second call announces equal values again.
        for (var call = 0; call < 2; call++)
        {
            sut.Restore([7], null);
            AssertState(sut, [7], null, hasMore: false);
            sut.LoadMoreCommand.CanExecute(null).Should().BeFalse();
            trace.Should().Equal(s_replaced);
            trace.Clear();
        }
    }

    [Fact, Trait("Conformance", "COL-099")]
    public async Task COL_099_Restore_OfNoItemsIntoAnEmptyPager_PublishesNoReset()
    {
        var backend = new Backend();
        using var sut = new TokenPagedComposition<int, string>(backend.Fetch);
        var trace = Trace(sut);

        sut.Restore([], "t5");

        AssertState(sut, [], "t5", hasMore: true);
        trace.Should().Equal(s_properties);
        await sut.LoadMoreCommand.ExecuteAsync();
        backend.Requested.Should().Equal("t5");
    }

    [Fact, Trait("Conformance", "COL-099")]
    public async Task COL_099_ARefresh_ComparesItsPageWithTheRestoredHead()
    {
        using var sut = new TokenPagedComposition<int, string>(new Backend().Fetch);
        sut.Restore([1, 2, 9], "t9");
        var trace = Trace(sut);

        await sut.RefreshCommand.ExecuteAsync();
        AssertState(sut, [1, 2, 9], "t9", hasMore: true);
        trace.Should().NotContain("Reset");

        sut.Restore([5, 2, 9], "t9");
        await sut.RefreshCommand.ExecuteAsync();
        AssertState(sut, [1, 2], "t1", hasMore: true);
    }

    [Fact, Trait("Conformance", "COL-099")]
    public void COL_099_Restore_DoesNotConstructItsItems()
    {
        var item = ComponentVM.Builder().Name("item").WithNullServices().Build();
        using var sut = new TokenPagedComposition<ComponentVM, string>(
            _ => Task.FromResult(new TokenPage<ComponentVM, string>([], null)), autoConstructOnAdd: true);

        sut.Restore([item], null);

        sut.Items.Should().Equal(item);
        item.Status.Should().Be(ConstructionStatus.Destructed);
    }

    [Fact, Trait("Conformance", "COL-099")]
    public async Task COL_099_AnEnumerableThatThrows_ChangesNothing()
    {
        static IEnumerable<int> Failing()
        {
            yield return 7;
            throw new InvalidOperationException("half way");
        }

        var gated = new Gated();
        using var sut = gated.Sut;
        var load = sut.LoadMoreCommand.ExecuteAsync();
        var trace = Trace(sut);

        sut.Invoking(s => s.Restore(Failing(), "t2"))
            .Should().Throw<InvalidOperationException>().WithMessage("half way");
        sut.Invoking(s => s.Restore(null!, "t2")).Should().Throw<ArgumentNullException>();

        AssertState(sut, [1], "t1", hasMore: true);
        trace.Should().BeEmpty();
        gated.Released.Should().BeEmpty();
        // The load in flight is not superseded.
        gated.Page.SetResult(new TokenPage<int, string>([2], null));
        await load.WaitAsync(HangGuard);
        AssertState(sut, [1, 2], null, hasMore: false);
    }

    [Fact, Trait("Conformance", "COL-100")]
    public async Task COL_100_Reset_ReturnsToTheNeverLoadedState()
    {
        var backend = new Backend();
        using var sut = new TokenPagedComposition<int, string>(backend.Fetch);
        await sut.LoadMoreCommand.ExecuteAsync();
        await sut.LoadMoreCommand.ExecuteAsync();
        sut.LoadMoreCommand.CanExecute(null).Should().BeFalse();
        var trace = Trace(sut);

        sut.Reset();

        AssertState(sut, [], null, hasMore: true);
        trace.Should().Equal(s_replaced);
        sut.LoadMoreCommand.CanExecute(null).Should().BeTrue();

        await sut.LoadMoreCommand.ExecuteAsync();
        backend.Requested.Should().Equal(null, "t1", null);
        AssertState(sut, [1, 2], "t1", hasMore: true);
    }

    [Fact, Trait("Conformance", "COL-100")]
    public void COL_100_Reset_OfANeverLoadedPager_PublishesNoReset()
    {
        using var sut = new TokenPagedComposition<int, string>(new Backend().Fetch);
        var trace = Trace(sut);

        sut.Reset();

        trace.Should().Equal(s_properties);
        AssertState(sut, [], null, hasMore: true);
    }

    [Theory, Trait("Conformance", "COL-101")]
    [InlineData(true, true, false)]
    [InlineData(true, true, true)]
    [InlineData(true, false, false)]
    [InlineData(true, false, true)]
    [InlineData(false, true, false)]
    [InlineData(false, true, true)]
    [InlineData(false, false, false)]
    [InlineData(false, false, true)]
    public async Task COL_101_ARunInFlight_IsSuperseded(bool restore, bool load, bool fails)
    {
        var gated = new Gated();
        using var sut = gated.Sut;
        AsyncRelayCommand command = load ? sut.LoadMoreCommand : sut.RefreshCommand;
        var run = command.ExecuteAsync();
        var trace = Trace(sut);
        // The callback runs after the re-signal step.
        EventHandler atReSignal = (_, _) => trace.Add($"released {gated.Released.Count}");
        sut.RefreshCommand.CanExecuteChanged += atReSignal;

        Run(sut, restore);

        AssertRan(sut, restore);
        trace.Should().Equal([.. s_replaced, "released 0"]);
        gated.Released.Should().Equal(1);
        command.IsExecuting.Should().BeTrue("VMx does not cancel the superseded run");

        sut.RefreshCommand.CanExecuteChanged -= atReSignal;
        trace.Clear();
        if (fails)
        {
            gated.Page.SetException(new InvalidOperationException("offline"));
            Func<Task> ended = () => run.WaitAsync(HangGuard);
            await ended.Should().ThrowAsync<InvalidOperationException>().WithMessage("offline");
        }
        else
        {
            gated.Page.SetResult(new TokenPage<int, string>([4], "t4"));
            await run.WaitAsync(HangGuard);
        }

        AssertRan(sut, restore);
        // The superseded command signals its own end, and nothing else is published.
        trace.Should().Equal(load ? "load re-signal" : "refresh re-signal");
        gated.Released.Should().Equal(fails ? [1] : [1, 4]);
    }

    [Theory, Trait("Conformance", "COL-101")]
    [InlineData(true)]
    [InlineData(false)]
    public async Task COL_101_ACallFromTheFetchFunction_SupersedesItsOwnLoad(bool restore)
    {
        TokenPagedComposition<int, string>? sut = null;
        sut = new TokenPagedComposition<int, string>(_ =>
        {
            Run(sut!, restore);
            return Task.FromResult(new TokenPage<int, string>([4], "t4"));
        });

        await sut.LoadMoreCommand.ExecuteAsync();

        AssertRan(sut, restore);
        sut.Dispose();
    }

    [Theory, Trait("Conformance", "COL-101")]
    [InlineData(true)]
    [InlineData(false)]
    public void COL_101_ACallFromANotification_Commits(bool restore)
    {
        foreach (var step in new[] { "Reset", "Items", "CurrentToken", "HasMore" })
        {
            var gated = new Gated();
            using var sut = gated.Sut;
            var ran = 0;
            void Nested(string? name)
            {
                if (name != step || ran > 0) return;
                ran++;
                Run(sut, restore);
            }

            sut.CollectionChanged += (_, e) => Nested(e.Action.ToString());
            sut.PropertyChanged += (_, e) => Nested(e.PropertyName);

            sut.Restore([5, 6], "t5");

            ran.Should().Be(1);
            AssertRan(sut, restore);
            gated.Released.Should().BeEquivalentTo([1, 5, 6]);
        }
    }

    [Fact, Trait("Conformance", "COL-101")]
    public async Task COL_101_BothCalls_AreInertAfterDispose()
    {
        var released = new List<int>();
        var sut = new TokenPagedComposition<int, string>(new Backend().Fetch, cleanupItem: released.Add);
        await sut.LoadMoreCommand.ExecuteAsync();
        var trace = Trace(sut);
        sut.Dispose();
        trace.Clear();

        sut.Restore([7, 8], "t2");
        sut.Reset();

        AssertState(sut, [1, 2], "t1", hasMore: true);
        trace.Should().BeEmpty();
        // The composition holds none of the given items, so it releases them at once.
        released.Should().Equal(1, 2, 7, 8);
    }

    /// <summary>The rule of COL-073, for a synchronous call (spec 03 §3.6 rule 5).</summary>
    [Fact]
    public void AFailingSubscriber_SkipsNoLaterStep_AndReachesTheCaller()
    {
        var gated = new Gated();
        using var sut = gated.Sut;
        sut.CollectionChanged += (_, _) => throw new InvalidOperationException("subscriber failed");
        var trace = Trace(sut);

        sut.Invoking(s => s.Reset())
            .Should().Throw<InvalidOperationException>().WithMessage("subscriber failed");

        trace.Should().Equal(s_replaced);
        gated.Released.Should().Equal(1);
        AssertState(sut, [], null, hasMore: true);
    }
}
