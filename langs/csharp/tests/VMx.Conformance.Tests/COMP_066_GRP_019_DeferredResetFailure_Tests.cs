using System.Collections.Specialized;
using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// A batch whose Reset waits for an add's membership transaction fails to publish
/// that Reset after the add fails. The add's own exception is thrown, and the Reset
/// failure takes the C# stream-fed route: it is discarded, so nothing else escapes
/// (spec/06 §4.1, spec/07 §5, spec/03 §3.6 rule 4, ADR-0408): COMP-066 and GRP-019.
/// </summary>
public class COMP_066_GRP_019_DeferredResetFailure_Tests
{
    private static readonly TestDispatcher Dispatcher = new();

    private sealed class ConstructFailedException() : Exception("construct failed");

    private sealed class ResetSubscriberFailedException() : Exception("reset subscriber failed");

    private static ComponentVM<string> Child(MessageHub hub, string name, Action? onConstruct = null)
    {
        var builder = ComponentVM<string>.Builder().Name(name).Services(hub, Dispatcher).Model(name);
        return (onConstruct is null ? builder : builder.OnConstruct(onConstruct)).Build();
    }

    /// <summary>
    /// Adds a child V whose construct hook closes a dirty batch, so its Reset waits
    /// for the add's transaction, and then fails. A Reset subscriber also fails.
    /// </summary>
    private static void AssertTheAddFailureIsThrownAlone(
        MessageHub hub,
        INotifyCollectionChanged container,
        Func<IDisposable> batchUpdate,
        Action<int, int> move,
        Action<IComponentVM> add,
        Func<IReadOnlyList<IComponentVM>> snapshot)
    {
        var batch = batchUpdate();
        move(0, 1); // suppressed, so the batch is dirty
        var resets = 0;
        container.CollectionChanged += (_, e) =>
        {
            if (e.Action != NotifyCollectionChangedAction.Reset) return;
            resets++;
            throw new ResetSubscriberFailedException();
        };
        var v = Child(hub, "v", () =>
        {
            batch.Dispose();
            throw new ConstructFailedException();
        });

        var act = () => add(v);

        act.Should().Throw<ConstructFailedException>("the add's own failure is the thrown one");
        resets.Should().Be(1, "the deferred Reset is delivered once");
        snapshot().Should().NotContain(v, "the failed add leaves V out");
    }

    [Fact, Trait("Conformance", "COMP-066")]
    public void COMP_066_A_Failed_Add_Throws_Its_Own_Failure_And_Discards_The_Deferred_Reset_Failure()
    {
        using var hub = new MessageHub();
        var p = CompositeVM<IComponentVM>.Builder().Name("p").Services(hub, Dispatcher)
            .AutoConstructOnAdd(true).Children(() => []).Build();
        p.Add(Child(hub, "x"));
        p.Add(Child(hub, "y"));
        p.Construct();

        AssertTheAddFailureIsThrownAlone(
            hub, p, p.BatchUpdate, (from, to) => p.Move(from, to), p.Add,
            () => [.. p.Snapshot()]);
    }

    [Fact, Trait("Conformance", "GRP-019")]
    public void GRP_019_A_Failed_Add_Throws_Its_Own_Failure_And_Discards_The_Deferred_Reset_Failure()
    {
        using var hub = new MessageHub();
        var g = GroupVM<IComponentVM>.Builder().Name("g").Services(hub, Dispatcher)
            .AutoConstructOnAdd(true).Children(() => []).Build();
        g.Add(Child(hub, "x"));
        g.Add(Child(hub, "y"));
        g.Construct();

        AssertTheAddFailureIsThrownAlone(
            hub, g, g.BatchUpdate, (from, to) => g.Move(from, to), g.Add,
            () => [.. g.Snapshot()]);
    }
}
