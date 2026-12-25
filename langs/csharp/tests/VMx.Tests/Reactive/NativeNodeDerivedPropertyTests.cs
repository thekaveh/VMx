using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Properties;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native node of <see cref="DerivedProperty{TValue}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeDerivedPropertyTests : NativeTrackingTests
{
    private static Action<Action> Observe<T>(DerivedProperty<T> property)
        => callback => property.ValueChanged.Subscribe(_ => callback());

    [Fact]
    public void Value_Is_Announced_Once_Per_Distinct_Recompute()
    {
        // R15.1, R15.2.
        using var source = new Subject<int>();
        var property = DerivedProperty.From(source, n => n * 10);
        source.OnNext(1);
        AssertFollowed(() => property.Value, Observe(property),
            (() => source.OnNext(2), 20), (() => source.OnNext(3), 30));
        AssertHoldsTheDrain(Observe(property), () => source.OnNext(4));

        var value = new Watch<int>(new MessageHub(), () => property.Value);
        source.OnNext(4);
        value.Evaluations.Should().Be(1, "an equal recompute changes nothing");
    }

    [Fact]
    public void A_Computed_That_Read_No_Value_Yet_Evaluates_Again_After_The_First_One()
    {
        // R15.1, R16.1: the read is recorded before the getter throws, and the
        // first value, which ValueChanged does not emit, commits the node.
        using var source = new Subject<int>();
        var property = DerivedProperty.From(source, n => n);
        var value = new Watch<int>(new MessageHub(), () => property.Value);
        FluentActions.Invoking(() => value.Value).Should().Throw<InvalidOperationException>();

        source.OnNext(1);
        value.Announced.Should().Equal(1);
        value.Value.Should().Be(1);
    }

    [Fact]
    public void Values_Delivers_After_The_Commit_And_Before_The_Drain()
    {
        // R15.2: also for the first value, which ValueChanged does not emit.
        var hub = new MessageHub();
        using var source = new Subject<int>();
        var property = DerivedProperty.From(source, n => n * 10);
        var reader = new Watch<int>(hub, () => property.Value, "reader");
        var log = hub.Log();
        property.Values.Subscribe(value => log.Add($"{value}, reader {reader.Value}"));

        source.OnNext(1);
        source.OnNext(2);
        log.Should().Equal("10, reader 10", "reader.Value", "20, reader 20", "reader.Value");
    }

    [Fact]
    public void SetValue_Is_One_Write_And_The_Writes_Of_Its_Action_Deliver_As_They_Happen()
    {
        // R15.2.
        var hub = new MessageHub();
        using var source = new Subject<int>();
        var other = new SourceVM(hub, "other", initial: 0);
        var log = hub.Log();
        DerivedProperty<int> property = DerivedProperty.From(source, n => n, _ => true, value =>
        {
            source.OnNext(value - 1);
            other.N = value;
            log.Add("written");
            source.OnNext(value);
        });
        source.OnNext(0);
        var reader = new Watch<int>(hub, () => property.Value, "reader");

        property.SetValue(5);
        // The write of `other` settles the change that came before it.
        log.Should().Equal("other.N", "reader.Value", "written", "reader.Value");
        reader.Announced.Should().Equal(4, 5);
    }

    [Fact]
    public void A_Failing_Observer_Of_A_Dependent_Reaches_Neither_The_Source_Nor_The_Subscription()
    {
        // R16.10: a source causes the recompute, so the failure goes to the stream-fed route.
        using var reports = new StreamFedReports();
        using var source = new Subject<int>();
        var property = DerivedProperty.From(source, n => n);
        source.OnNext(1);
        var value = new Watch<int>(new MessageHub(), () => property.Value);
        value.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");

        source.OnNext(2);
        source.OnNext(3);
        value.Announced.Should().Equal(2, 3);
        reports.Messages.Should().Equal("observer failed", "observer failed");
    }

    [Fact]
    public void A_Source_That_Emits_Inside_An_Evaluation_Commits_When_The_Evaluation_Returns()
    {
        // R15.2: a library commit inside an evaluation frame is deferred, not dropped.
        var hub = new MessageHub();
        using var source = new Subject<int>();
        var property = DerivedProperty.From(source, n => n);
        source.OnNext(1);
        var value = new Watch<int>(hub, () => property.Value, "value");
        var next = 1;
        var emitter = new Watch<int>(hub, () =>
        {
            source.OnNext(next);
            return next;
        }, "emitter");

        next = 2;
        emitter.Invalidate(nameof(emitter.Value));
        value.Value.Should().Be(2);
        value.Announced.Should().Equal(2);
    }

    [Fact]
    public void A_Transform_Runs_Untracked_And_A_Disposed_Property_Keeps_No_Node()
    {
        // R5.8, R15.1.
        var hub = new MessageHub();
        var other = new SourceVM(hub);
        using var source = new Subject<int>();
        var property = DerivedProperty.From(source, n => n + other.N);
        var owner = new TestOwner("effects");
        var effect = new StubEffect(owner, () => source.OnNext(1));
        effect.Start();
        effect.Sources.Should().BeEmpty();

        _ = new Watch<int>(hub, () => property.Value);
        property.Dispose();
        NativeNodes.HasTable(property).Should().BeFalse();
    }
}
