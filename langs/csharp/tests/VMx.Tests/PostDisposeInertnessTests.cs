using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Commands;
using VMx.Components;
using VMx.Composites;
using VMx.Forms;
using VMx.Groups;
using VMx.Hierarchical;
using VMx.Properties;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests;

/// <summary>
/// Members documented as inert after disposal stay inert (disposal contract).
/// </summary>
public sealed class PostDisposeInertnessTests
{
    [Fact]
    public void A_disposed_child_does_not_change_its_parents_selection()
    {
        using var hub = new MessageHub();
        var dispatcher = RxDispatcher.Immediate();
        IComponentVM[] kids =
        [
            ComponentVM.Builder().Name("a").Services(hub, dispatcher).Build(),
            ComponentVM.Builder().Name("b").Services(hub, dispatcher).Build(),
        ];
        var parent = CompositeVM<IComponentVM>.Builder().Name("p").Services(hub, dispatcher)
            .Children(() => kids).Build();
        parent.Construct();
        parent.Current = kids[0];
        kids[1].Dispose();

        kids[1].CanSelect().Should().BeFalse();
        kids[1].Select();
        parent.Current.Should().BeSameAs(kids[0]);

        // Disposing the current child clears Current (spec/06 §4.3 rule 9,
        // ADR-0189); its own selection calls stay no-ops after that.
        kids[0].Dispose();
        parent.Current.Should().BeNull();

        kids[0].CanDeselect().Should().BeFalse();
        kids[0].Deselect();
        kids[0].Select();

        parent.Current.Should().BeNull();
    }

    private static (CompositeVM<IComponentVM> Composite, IComponentVM A, IComponentVM B) DisposedComposite()
    {
        var hub = new MessageHub();
        var dispatcher = RxDispatcher.Immediate();
        IComponentVM[] kids =
        [
            ComponentVM.Builder().Name("a").Services(hub, dispatcher).Build(),
            ComponentVM.Builder().Name("b").Services(hub, dispatcher).Build(),
        ];
        var composite = CompositeVM<IComponentVM>.Builder().Name("p").Services(hub, dispatcher)
            .Children(() => kids).Build();
        composite.Construct();
        composite.Current = kids[0];
        composite.Dispose();
        return (composite, kids[0], kids[1]);
    }

    [Fact]
    public void A_disposed_composite_refuses_membership_and_selection_changes()
    {
        // Disposal contract, C# exception: membership changes and a selection
        // other than the current child raise ObjectDisposedException (#1319).
        var extra = ComponentVM.Builder().Name("x").Services(new MessageHub(), RxDispatcher.Immediate()).Build();

        var add = DisposedComposite();
        add.Composite.Invoking(c => c.Add(extra)).Should().Throw<ObjectDisposedException>();

        var remove = DisposedComposite();
        remove.Composite.Invoking(c => c.Remove(remove.B)).Should().Throw<ObjectDisposedException>();

        var clear = DisposedComposite();
        clear.Composite.Invoking(c => c.Clear()).Should().Throw<ObjectDisposedException>();
        clear.Composite.Count.Should().Be(2);

        var other = DisposedComposite();
        other.Composite.Invoking(c => c.Current = other.B).Should().Throw<ObjectDisposedException>();
        other.Composite.Current.Should().BeSameAs(other.A);

        var nullClear = DisposedComposite();
        nullClear.Composite.Invoking(c => c.Current = null).Should().Throw<ObjectDisposedException>();
        nullClear.Composite.Current.Should().BeSameAs(nullClear.A);

        var same = DisposedComposite();
        same.Composite.Current = same.A;
        same.Composite.Current.Should().BeSameAs(same.A);
    }

    [Fact]
    public void A_disposed_group_refuses_membership_changes()
    {
        var hub = new MessageHub();
        var dispatcher = RxDispatcher.Immediate();
        var a = ComponentVM.Builder().Name("a").Services(hub, dispatcher).Build();
        var group = GroupVM<IComponentVM>.Builder().Name("g").Services(hub, dispatcher)
            .Children(() => [a]).Build();
        group.Construct();
        group.Dispose();

        var extra = ComponentVM.Builder().Name("x").Services(hub, dispatcher).Build();
        group.Invoking(g => g.Add(extra)).Should().Throw<ObjectDisposedException>();
        group.Invoking(g => g.Remove(a)).Should().Throw<ObjectDisposedException>();
        group.Invoking(g => g.Clear()).Should().Throw<ObjectDisposedException>();
        group.Count.Should().Be(1);
    }

    [Fact]
    public void A_disposed_composite_refuses_index_and_move_changes()
    {
        var (composite, a, b) = DisposedComposite();
        var extra = ComponentVM.Builder().Name("x").Services(new MessageHub(), RxDispatcher.Immediate()).Build();

        composite.Invoking(c => c.Insert(0, extra)).Should().Throw<ObjectDisposedException>();
        composite.Invoking(c => c.RemoveAt(1)).Should().Throw<ObjectDisposedException>();
        composite.Invoking(c => c[1] = extra).Should().Throw<ObjectDisposedException>();
        composite.Invoking(c => c.Move(0, 1)).Should().Throw<ObjectDisposedException>();
        composite.Should().Equal(a, b);
        composite.Current.Should().BeSameAs(a);
    }

    [Fact]
    public void A_disposed_group_refuses_index_and_move_changes()
    {
        var hub = new MessageHub();
        var dispatcher = RxDispatcher.Immediate();
        var a = ComponentVM.Builder().Name("a").Services(hub, dispatcher).Build();
        var b = ComponentVM.Builder().Name("b").Services(hub, dispatcher).Build();
        var group = GroupVM<IComponentVM>.Builder().Name("g").Services(hub, dispatcher)
            .Children(() => [a, b]).Build();
        group.Construct();
        group.Dispose();

        var extra = ComponentVM.Builder().Name("x").Services(hub, dispatcher).Build();
        group.Invoking(g => g.Insert(0, extra)).Should().Throw<ObjectDisposedException>();
        group.Invoking(g => g.RemoveAt(1)).Should().Throw<ObjectDisposedException>();
        group.Invoking(g => g[1] = extra).Should().Throw<ObjectDisposedException>();
        group.Invoking(g => g.Move(0, 1)).Should().Throw<ObjectDisposedException>();
        group.Should().Equal(a, b);
    }

    [Fact]
    public void A_disposed_derived_property_rejects_writes()
    {
        var writes = new List<int>();
        using var source = new BehaviorSubject<int>(1);
        var property = DerivedProperty.From<int, int>(source, v => v, _ => true, writes.Add);
        property.Dispose();

        property.CanSet(7).Should().BeFalse();
        var write = () => property.SetValue(7);
        write.Should().Throw<InvalidOperationException>();
        writes.Should().BeEmpty();
    }

    public static TheoryData<string> LateSubscribeStreams => new()
    {
        "ExpandableState.IsExpandedChanged",
        "DiscriminatorVM.ActiveChanged",
        "AsyncRelayCommand.Errors",
        "ConfirmationDecoratorCommand.Errors",
        "TreeSelection.CurrentChanged",
        "FormVM.OnApproved",
        "FormVM.ApproveErrors",
        "FormVM.ErrorsChanged",
        "DerivedProperty.ValueChanged",
        "DerivedProperty.Values",
        "SearchableState.Filtered",
        "MessageHub.Messages",
    };

    /// <summary>
    /// A subscription made after disposal completes and gets no value or error,
    /// for every stream in the inventory (spec/01 §4, ADR-0310).
    /// </summary>
    [Theory]
    [MemberData(nameof(LateSubscribeStreams))]
    public void A_late_subscription_after_dispose_receives_completion_only(string stream)
    {
        LateSubscribeEvents(stream).Should().Equal("completed");
    }

    private static List<string> LateSubscribeEvents(string stream) => stream switch
    {
        "ExpandableState.IsExpandedChanged" => AfterDispose(new ExpandableState(), o => o.IsExpandedChanged),
        "DiscriminatorVM.ActiveChanged" => AfterDispose(new DiscriminatorVM<string>("a"), o => o.ActiveChanged),
        "AsyncRelayCommand.Errors" => AfterDispose(AsyncRelayCommand.Builder().Build(), o => o.Errors),
        "ConfirmationDecoratorCommand.Errors" => AfterDispose(
            new ConfirmationDecoratorCommand(AsyncRelayCommand.Builder().Build(), () => Task.FromResult(true)),
            o => o.Errors),
        "TreeSelection.CurrentChanged" => AfterDispose(
            new TreeSelection<LateModel, LateNode>(new LateNode(new TestHub())), o => o.CurrentChanged),
        "FormVM.OnApproved" => AfterDispose(NewForm(), o => o.OnApproved),
        "FormVM.ApproveErrors" => AfterDispose(NewForm(), o => o.ApproveErrors),
        "FormVM.ErrorsChanged" => AfterDispose(NewForm(), o => o.ErrorsChanged),
        "DerivedProperty.ValueChanged" => AfterDispose(DerivedProperty.From(new Subject<int>(), v => v), o => o.ValueChanged),
        "DerivedProperty.Values" => AfterDispose(DerivedProperty.From(new BehaviorSubject<int>(1), v => v), o => o.Values),
        "SearchableState.Filtered" => AfterDispose(
            new SearchableState<string>(() => ["a"], (_, _) => true, TimeSpan.Zero), o => o.Filtered),
        "MessageHub.Messages" => AfterDispose(new MessageHub(), o => o.Messages),
        _ => throw new ArgumentOutOfRangeException(nameof(stream), stream, "Unknown stream."),
    };

    private static List<string> AfterDispose<TOwner, TStream>(
        TOwner owner, Func<TOwner, IObservable<TStream>> stream)
        where TOwner : IDisposable
    {
        owner.Dispose();
        var events = new List<string>();
        stream(owner).Subscribe(
            _ => events.Add("next"),
            _ => events.Add("error"),
            () => events.Add("completed"));
        return events;
    }

    private static FormVM<LateModel> NewForm() => FormVM<LateModel>.Builder()
        .Initial(new LateModel())
        .Persister(_ => Task.CompletedTask)
        .Snapshotter(model => model)
        .Build();

    private sealed class LateModel
    {
    }

    private sealed class LateNode : HierarchicalVM<LateModel, LateNode>
    {
        public LateNode(IMessageHub hub)
            : base(new LateModel(), _ => [], hub, new TestDispatcher(), null)
        {
        }

        public override ViewModelType Type => ViewModelType.Component;
    }

    /// <summary>A value whose comparison with the current value waits for <see cref="Release"/>.</summary>
    private sealed class HeldValue : IEquatable<HeldValue>
    {
        public ManualResetEventSlim Comparing { get; } = new();

        public ManualResetEventSlim Release { get; } = new();

        public bool Equals(HeldValue? other)
        {
            Comparing.Set();
            Release.Wait(Liveness.HangGuard).Should().BeTrue();
            return ReferenceEquals(this, other);
        }

        public override bool Equals(object? obj) => Equals(obj as HeldValue);

        public override int GetHashCode() => 0;
    }

    [Fact]
    public async Task A_derived_property_drops_a_value_that_meets_a_disposal_on_another_thread()
    {
        using var source = new BehaviorSubject<HeldValue>(new HeldValue());
        var property = DerivedProperty.From(source, value => value);
        var changes = 0;
        var completions = 0;
        using var subscription = property.ValueChanged.Subscribe(_ => changes++, () => completions++);
        var later = new List<HeldValue>();
        using var laterSubscription = source.Subscribe(later.Add);
        var held = new HeldValue();

        var emitter = Task.Run(() => source.OnNext(held));
        try
        {
            held.Comparing.Wait(Liveness.HangGuard).Should().BeTrue();
            property.Dispose();
        }
        finally
        {
            held.Release.Set();
        }

        await emitter.WaitAsync(Liveness.HangGuard);
        later.Should().HaveCount(2).And.EndWith(held);
        (changes, completions).Should().Be((0, 1));
    }
}
