using System.Reactive;
using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native node of <see cref="SearchableState{TItem}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeSearchableStateTests : NativeTrackingTests
{
    private static readonly string[] s_items = ["ab", "b"];

    private static SearchableState<string> Search(Func<IEnumerable<string>>? items = null, IObservable<Unit>? sourceChanged = null)
        => new(items ?? (() => s_items), (item, term) => item.Contains(term, StringComparison.Ordinal),
            debounce: TimeSpan.Zero, sourceChanged: sourceChanged);

    /// <summary>The values of <c>Filtered</c> after the one that a subscription replays.</summary>
    private static Action<Action> Observe(SearchableState<string> search) => callback =>
    {
        var replayed = false;
        search.Filtered.Subscribe(_ =>
        {
            if (replayed) callback();
        });
        replayed = true;
    };

    [Fact]
    public void SearchTerm_Is_Announced_Once_Per_Change_And_Filtered_Delivers_Inside_The_Assignment()
    {
        // R15.1, R15.2: with a zero debounce, Filtered delivers inside the setter.
        var search = Search();
        AssertFollowed(() => search.SearchTerm, Observe(search),
            (() => search.SearchTerm = "a", "a"), (() => search.SearchTerm = "ab", "ab"));

        var term = new Watch<string>(new MessageHub(), () => search.SearchTerm);
        search.SearchTerm = "ab";
        term.Evaluations.Should().Be(1, "an equal term changes nothing");
    }

    [Fact]
    public void An_Assignment_A_Search_And_A_Source_Signal_Hold_The_Drain()
    {
        // R15.2.
        using var pulse = new Subject<Unit>();
        var search = Search(sourceChanged: pulse);
        AssertHoldsTheDrain(Observe(search),
            () => search.SearchTerm = "a", search.Search, () => pulse.OnNext(Unit.Default));
    }

    [Fact]
    public void Each_Recompute_Runs_Untracked()
    {
        // R5.7, R5.8: the item source and the predicate are user code.
        var hub = new MessageHub();
        var other = new SourceVM(hub);
        using var pulse = new Subject<Unit>();
        var search = Search(() => [$"{other.N}"], pulse);
        var effect = new StubEffect(new TestOwner("effects"), () =>
        {
            search.SearchTerm = "a";
            search.Search();
            pulse.OnNext(Unit.Default);
        });
        effect.Start();
        effect.Sources.Should().BeEmpty();
    }

    [Fact]
    public void A_Failing_Observer_Of_A_Dependent_Does_Not_End_The_Source_Signal()
    {
        // R16.10: the signal causes the recompute, so the failure goes to the stream-fed route.
        using var reports = new StreamFedReports();
        using var pulse = new Subject<Unit>();
        var search = Search(sourceChanged: pulse);
        var hub = new MessageHub();
        var other = new SourceVM(hub);
        other.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");
        var recomputes = 0;
        Observe(search)(() =>
        {
            recomputes++;
            other.N++;
        });

        pulse.OnNext(Unit.Default);
        pulse.OnNext(Unit.Default);
        recomputes.Should().Be(2);
        reports.Messages.Should().Equal("observer failed", "observer failed");
    }

    [Fact]
    public void Disposal_Commits_The_Term_That_Reads_Empty_And_Drops_The_Node()
    {
        // R15.1.
        var search = Search();
        search.SearchTerm = "a";
        var term = new Watch<string>(new MessageHub(), () => search.SearchTerm);

        search.Dispose();
        term.Announced.Should().Equal("");
        NativeNodes.HasTable(search).Should().BeFalse();
    }

    [Fact]
    public void A_Search_Whose_Attach_Read_Fails_Inside_A_Computed_Still_Leaves_The_Source_Signal()
    {
        // R5.7: Dispose() is refused in a frame, and the failed constructor must still detach (ADR-0232).
        using var pulse = new Subject<Unit>();
        var calls = 0;
        var reader = new Watch<bool>(new MessageHub(), () =>
        {
            _ = Search(() => ++calls % 2 == 0 ? throw new InvalidOperationException("items failed") : [], pulse);
            return true;
        });

        FluentActions.Invoking(() => reader.Value).Should().Throw<InvalidOperationException>().WithMessage("items failed");
        pulse.HasObservers.Should().BeFalse();
    }
}
