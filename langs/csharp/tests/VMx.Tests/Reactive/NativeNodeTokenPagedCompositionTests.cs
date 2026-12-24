using FluentAssertions;
using VMx.Collections;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>The native nodes of <see cref="TokenPagedComposition{TVM, TToken}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeTokenPagedCompositionTests : NativeTrackingTests
{
    /// <summary>A pager whose loads complete at once with the next queued page, so each one runs on the test thread.</summary>
    private static TokenPagedComposition<string, string> Pager(params TokenPage<string, string>[] pages)
    {
        var queue = new Queue<TokenPage<string, string>>(pages);
        return new TokenPagedComposition<string, string>(_ => Task.FromResult(queue.Dequeue()));
    }

    [Fact]
    public async Task Items_CurrentToken_And_HasMore_Are_Announced_Once_Per_Page_And_Read_Fresh()
    {
        // R15.1, R15.2.
        var hub = new MessageHub();
        var pages = Pager(new(["a", "b"], "1"), new([], null), new(["x"], "5"));
        Watch<string>? items = null;
        Watch<string?>? token = null;
        Watch<bool>? more = null;
        var seen = new List<string>();
        pages.CollectionChanged += (_, _) => Observe("reset");
        pages.PropertyChanged += (_, args) => Observe(args.PropertyName!);
        items = new Watch<string>(hub, () => string.Join(",", pages.Items), "items");
        token = new Watch<string?>(hub, () => pages.CurrentToken, "token");
        more = new Watch<bool>(hub, () => pages.HasMore, "more");

        await pages.LoadMoreCommand.ExecuteAsync();
        seen.Take().Should().Equal("reset a,b|1|True", "Items a,b|1|True", "CurrentToken a,b|1|True", "HasMore a,b|1|True");
        // An empty page: no collection event, only the property notifications.
        await pages.LoadMoreCommand.ExecuteAsync();
        seen.Take().Should().Equal("Items a,b||False", "CurrentToken a,b||False", "HasMore a,b||False");
        await pages.RefreshCommand.ExecuteAsync();

        items.Announced.Should().Equal("a,b", "x");
        token.Announced.Should().Equal("1", null, "5");
        more.Announced.Should().Equal(false, true);
        items.Evaluations.Should().Be(4, "the first one, and one per committed page");

        void Observe(string channel) => seen.Add($"{channel} {items!.Value}|{token!.Value}|{more!.Value}");
    }

    [Fact]
    public async Task A_Page_Is_One_Publication_And_A_Failing_Observer_Of_A_Dependent_Does_Not_Fail_The_Load()
    {
        // R15.2, R16.10: the load reports through its command's task.
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var pages = Pager(new TokenPage<string, string>(["a"], "1"));
        var other = new SourceVM(hub, "other");
        var log = new List<string>();
        pages.CollectionChanged += (_, _) => other.N++;
        pages.PropertyChanged += (_, args) => log.Add(args.PropertyName!);
        hub.Messages.Subscribe(_ => log.Add("other"));
        other.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");

        await pages.LoadMoreCommand.ExecuteAsync();
        log.Should().Equal("Items", "CurrentToken", "HasMore", "other");
        reports.Messages.Should().Equal("observer failed");
    }

    [Fact]
    public void Restore_And_Reset_Are_Each_Announced_Once_And_Read_Fresh()
    {
        // R15.1, R15.2.
        var pages = Pager();
        Watch<string>? all = null;
        var seen = new List<string>();
        pages.CollectionChanged += (_, _) => seen.Add(all!.Value);
        pages.PropertyChanged += (_, _) => seen.Add(all!.Value);
        all = new Watch<string>(new MessageHub(), () => $"{string.Join(",", pages.Items)}|{pages.CurrentToken}|{pages.HasMore}");

        pages.Restore(["a", "b"], "1");
        seen.Take().Should().Equal(Enumerable.Repeat("a,b|1|True", 4));
        pages.Reset();
        seen.Take().Should().Equal(Enumerable.Repeat("||True", 4));
        pages.Restore([], null);
        seen.Take().Should().Equal(Enumerable.Repeat("||False", 3));

        all.Announced.Should().Equal("a,b|1|True", "||True", "||False");
    }

    [Fact]
    public void A_Disposed_Pager_Keeps_No_Node()
    {
        // R15.1.
        var pages = Pager();
        _ = new Watch<bool>(new MessageHub(), () => pages.HasMore);
        NativeNodes.HasTable(pages).Should().BeTrue();

        pages.Dispose();
        NativeNodes.HasTable(pages).Should().BeFalse();
        new Watch<bool>(new MessageHub(), () => pages.HasMore).Sources().Should().BeEmpty();
    }
}
