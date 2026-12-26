using FluentAssertions;
using VMx.Collections;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: COL-094 and COL-102 — a failed token-page fetch fails
/// through the command that triggered it, changes no state, and publishes
/// nothing, also when a later run superseded it (spec 21 §6.2).
/// </summary>
public class COL_094_TokenFetchFailureTests
{
    /// <summary>The first page loads once; the next fetch fails while <see cref="Fail"/> is set.</summary>
    private sealed class Backend
    {
        public bool Fail { get; set; }

        public Task<TokenPage<int, string>> Fetch(string? token)
        {
            if (Fail) return Task.FromException<TokenPage<int, string>>(new InvalidOperationException("offline"));
            var page = token is null
                ? new TokenPage<int, string>([1, 2], "t2")
                : new TokenPage<int, string>([3, 4], "t3");
            return Task.FromResult(page);
        }
    }

    /// <summary>
    /// Records what the pager publishes. A command's own in-flight
    /// <c>CanExecuteChanged</c> flips are the command's (chapter 04), so each test
    /// records the other command's signal, which only a commit re-sends.
    /// </summary>
    private static List<string> Trace(TokenPagedComposition<int, string> sut)
    {
        var trace = new List<string>();
        sut.CollectionChanged += (_, e) => trace.Add($"collection:{e.Action}");
        sut.PropertyChanged += (_, e) => trace.Add($"property:{e.PropertyName}");
        return trace;
    }

    [Fact, Trait("Conformance", "COL-094")]
    public async Task COL_094_FailedLoadFailsThroughTheCommandAndChangesNothing()
    {
        var api = new Backend();
        using var sut = new TokenPagedComposition<int, string>(api.Fetch);
        await sut.LoadMoreCommand.ExecuteAsync();
        api.Fail = true;
        var trace = Trace(sut);
        sut.RefreshCommand.CanExecuteChanged += (_, _) => trace.Add("Refresh:CanExecuteChanged");

        var act = () => sut.LoadMoreCommand.ExecuteAsync();

        await act.Should().ThrowAsync<InvalidOperationException>().WithMessage("offline");
        sut.Items.Should().Equal(1, 2);
        sut.CurrentToken.Should().Be("t2");
        sut.HasMore.Should().BeTrue();
        trace.Should().BeEmpty();
        sut.LoadMoreCommand.IsExecuting.Should().BeFalse();
    }

    [Fact, Trait("Conformance", "COL-094")]
    public async Task COL_094_FailedRefreshFailsThroughTheCommandAndChangesNothing()
    {
        var api = new Backend();
        using var sut = new TokenPagedComposition<int, string>(api.Fetch);
        await sut.LoadMoreCommand.ExecuteAsync();
        api.Fail = true;
        var trace = Trace(sut);
        sut.LoadMoreCommand.CanExecuteChanged += (_, _) => trace.Add("LoadMore:CanExecuteChanged");

        var act = () => sut.RefreshCommand.ExecuteAsync();

        await act.Should().ThrowAsync<InvalidOperationException>().WithMessage("offline");
        sut.Items.Should().Equal(1, 2);
        sut.CurrentToken.Should().Be("t2");
        sut.HasMore.Should().BeTrue();
        trace.Should().BeEmpty();
        sut.RefreshCommand.IsExecuting.Should().BeFalse();
    }

    [Fact, Trait("Conformance", "COL-094")]
    public async Task COL_094_LoadAfterAFailedFetchCommitsNormally()
    {
        var api = new Backend();
        using var sut = new TokenPagedComposition<int, string>(api.Fetch);
        await sut.LoadMoreCommand.ExecuteAsync();
        api.Fail = true;
        var act = () => sut.LoadMoreCommand.ExecuteAsync();
        await act.Should().ThrowAsync<InvalidOperationException>();
        api.Fail = false;

        await sut.LoadMoreCommand.ExecuteAsync();

        sut.Items.Should().Equal(1, 2, 3, 4);
        sut.CurrentToken.Should().Be("t3");
    }

    [Theory, Trait("Conformance", "COL-102")]
    [InlineData(true)]
    [InlineData(false)]
    public async Task COL_102_AFailedSupersededRunReachesItsOwnCommand(bool loadIsOlder)
    {
        var held = new TaskCompletionSource<TokenPage<int, string>>(TaskCreationOptions.RunContinuationsAsynchronously);
        var fetches = 0;
        using var sut = new TokenPagedComposition<int, string>(token =>
        {
            if (++fetches == 1) return held.Task;
            return Task.FromResult(token is null
                ? new TokenPage<int, string>([7], "t7")
                : new TokenPage<int, string>([2], "t2"));
        });
        sut.Restore([1], "t1");
        var (older, newer) = loadIsOlder
            ? (sut.LoadMoreCommand, sut.RefreshCommand)
            : (sut.RefreshCommand, sut.LoadMoreCommand);
        var errors = new List<string>();
        var reported = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var olderErrors = older.Errors.Subscribe(error =>
        {
            errors.Add($"older:{error.Message}");
            reported.TrySetResult();
        });
        using var newerErrors = newer.Errors.Subscribe(error => errors.Add($"newer:{error.Message}"));
        older.Execute(null);
        await newer.ExecuteAsync();
        older.IsExecuting.Should().BeTrue("VMx does not cancel the superseded run");
        var trace = Trace(sut);
        newer.CanExecuteChanged += (_, _) => trace.Add("newer:CanExecuteChanged");

        held.SetException(new InvalidOperationException("offline"));
        await reported.Task.WaitAsync(HangGuard);
        await older.WhenIdleAsync().WaitAsync(HangGuard);

        errors.Should().Equal("older:offline");
        sut.Items.Should().Equal(loadIsOlder ? [7] : [1, 2]);
        sut.CurrentToken.Should().Be(loadIsOlder ? "t7" : "t2");
        sut.HasMore.Should().BeTrue();
        trace.Should().BeEmpty();
    }
}
