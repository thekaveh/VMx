using System.Windows.Input;
using FluentAssertions;
using VMx.Commands;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Tracked predicates through the command combinators (R10.7, R10.8): the
/// decorator case of the prototype's <c>fix-r2</c>, K4 of
/// <c>attack-r1-commands</c> and CM1 to CM4 of <c>attack-r2-commands</c>, with
/// an <see cref="AsyncResourceVM{T}"/> in place of a keyed resource (#2153).
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveCommandCombinatorTests : TrackedCommandTests
{
    private readonly MessageHub _hub = new();

    private AsyncResourceVM<string> Resource(Func<CancellationToken, Task<string>>? loader = null)
        => new("query", loader ?? (_ => Task.FromResult("data")), _hub, new TestDispatcher());

    [Fact]
    public void A_Decorator_Forwards_Its_Inner_Raise_Once_And_Raises_Once_For_Its_Own_Predicate()
    {
        // R10.8 (fix-r2).
        var gate = new GateVM(_hub);
        var other = new GateVM(_hub, "other");
        var guarded = new EditorVM(_hub).Command(() => { }, () => gate.Open).WrapWith(() => other.Open);
        var counter = new RaiseCounter(guarded, () => _ = guarded.Allowed());
        guarded.Allowed().Should().BeTrue();

        other.Open = false;
        counter.Count.Should().Be(1, "the decorator's own predicate");
        other.Open = true;
        counter.Count.Should().Be(2);
        gate.Open = false;
        counter.Count.Should().Be(3, "the inner raise, forwarded once");
    }

    [Fact]
    public void A_Computed_Over_A_Decorator_Reads_Its_Extra_Predicate_But_Not_Its_Inner_Command()
    {
        // R10.7, R10.8: an inner change reaches the computed through the forwarded raise.
        var gate = new GateVM(_hub);
        var other = new GateVM(_hub, "other");
        var guarded = RelayCommand.Builder().Predicate(() => gate.Open).Build().WrapWith(() => other.Open);
        var log = new List<string>();
        var enabled = new Watch<bool>(_hub, () => guarded.Allowed());
        enabled.PropertyChanged += (_, _) => log.Add("announced");
        guarded.CanExecuteChanged += (_, _) => log.Add("raise");

        other.Open = false;
        log.Take().Should().Equal("announced", "raise");
        other.Open = true;
        _ = log.Take();
        gate.Open = false;
        log.Take().Should().Equal("raise", "announced");
        enabled.Value.Should().BeFalse();
    }

    [Fact]
    public async Task A_Decorator_Over_A_Library_Command_Is_Raised_When_The_State_Of_Its_Predicate_Changes()
    {
        // R10.8, R10.10 (CM1).
        var gate = new GateVM(_hub);
        var query = Resource();
        var retry = query.ReloadCommand.WrapWith(() => gate.Open);
        await query.LoadAsync();
        retry.Allowed().Should().BeTrue();
        var counter = new RaiseCounter(retry);

        gate.Open = false;
        retry.Allowed().Should().BeFalse();
        counter.Count.Should().Be(1);
    }

    [Fact]
    public async Task A_Helper_Command_Over_A_Library_Command_And_State_Is_Raised()
    {
        // R10.2, R10.7 (CM2).
        var gate = new GateVM(_hub);
        var query = Resource();
        var retry = new EditorVM(_hub).AsyncCommand(query.ReloadAsync, () => query.ReloadCommand.Allowed() && gate.Open);
        await query.LoadAsync();
        retry.Allowed().Should().BeTrue();
        var counter = new RaiseCounter(retry);

        gate.Open = false;
        counter.Count.Should().Be(1);
        retry.Allowed().Should().BeFalse();
    }

    [Fact]
    public void A_Predicate_That_Delegates_To_A_Library_Command_Is_Raised_When_That_Command_Raises()
    {
        // R10.7, R10.10 (K4): a tracked delegation needs no diagnostic.
        using var reports = new StreamFedReports();
        var loaded = new TaskCompletionSource<string>();
        var query = Resource(_ => loaded.Task);
        var retry = new EditorVM(_hub).Command(() => { }, () => query.ReloadCommand.Allowed());
        var counter = new RaiseCounter(retry);
        retry.Allowed().Should().BeFalse("Idle: nothing to reload");

        _ = query.LoadAsync();
        counter.Count.Should().Be(1, "the load raises ReloadCommand");
        _ = retry.Allowed();
        NativeSupport.Inline(() => loaded.SetResult("data"));
        counter.Count.Should().Be(2, "the load completed");
        retry.Allowed().Should().BeTrue();
        reports.Errors.Should().BeEmpty();
    }

    [Fact]
    public void SucceedWith_Forwards_Each_Tracked_Raise_Of_Its_Commands()
    {
        // R10.8 (CM3).
        var first = new GateVM(_hub, "first");
        var second = new GateVM(_hub, "second");
        var toolbar = new EditorVM(_hub);
        var both = toolbar.Command(() => { }, () => first.Open).SucceedWith(toolbar.Command(() => { }, () => second.Open));
        // The composite evaluates its second command only while the first one refuses.
        var counter = new RaiseCounter(both, () => _ = both.Allowed());
        both.Allowed().Should().BeTrue();

        first.Open = false;
        second.Open = false;
        counter.Count.Should().Be(2);
        both.Allowed().Should().BeFalse();
    }

    [Fact]
    public void A_Predicate_Over_A_Computed_Of_A_ViewModel_Activated_Later_Keeps_Raising()
    {
        // R3.10, R4.4, R10.2 (CM4).
        var source = new SourceVM(_hub, initial: 0);
        var positive = source.Computed("Positive", () => source.N > 0);
        var go = new EditorVM(_hub).Command(() => { }, () => positive.Value);
        var counter = new RaiseCounter(go, () => _ = go.Allowed());
        go.Allowed().Should().BeFalse("a plain call: the frame reads N");

        ReactiveGraph.Activate(source);
        source.N = 1;
        counter.Count.Should().Be(1);
        source.N = 2;
        source.N = 0;
        counter.Count.Should().Be(2, "the computed stayed true at 2");
        go.Allowed().Should().BeFalse();
    }

    [Fact]
    public void A_Confirmation_Decorator_Forwards_The_Tracked_And_The_Imperative_Raise()
    {
        // R10.8.
        var gate = new GateVM(_hub);
        var inner = RelayCommand.Builder().Predicate(() => gate.Open).Build();
        var counter = new RaiseCounter(new ConfirmationDecoratorCommand(inner, () => Task.FromResult(true)));
        inner.Allowed().Should().BeTrue();

        gate.Open = false;
        counter.Count.Should().Be(1);
        inner.RaiseCanExecuteChanged();
        counter.Count.Should().Be(2);
    }

    private static ICommand[] Wrappers(ICommand inner) =>
    [
        inner.WrapWith(),
        inner.SucceedWith(RelayCommand.Builder().Predicate(() => false).Build()),
        new ConfirmationDecoratorCommand(inner, () => Task.FromResult(true)),
        inner.WrapWith().WrapWith(),
    ];

    [Fact]
    public void A_Computed_Over_A_Wrapper_That_Nobody_Else_Observes_Follows_Its_Inner_Command()
    {
        // R10.7, R10.8, ADR-0355: also over an inner command that is no VMx class.
        var ready = false;
        var relay = RelayCommand.Builder().Predicate(() => ready).Build();
        var foreign = new ForeignCommand { Allowed = false };
        foreach (var (inner, change) in new (ICommand, Action)[]
                 {
                     (relay, relay.RaiseCanExecuteChanged),
                     (foreign, () =>
                     {
                         foreign.Allowed = !foreign.Allowed;
                         foreign.Raise();
                     }),
                 })
        {
            var enabled = Wrappers(inner).Select(wrapper => new Watch<bool>(_hub, () => wrapper.Allowed())).ToArray();
            ready = true;
            change();
            foreach (var watch in enabled) watch.Announced.Should().Equal(true);
            ready = false;
            change();
            foreach (var watch in enabled) watch.Announced.Should().Equal(true, false);
        }
    }

    [Fact]
    public void A_Wrapper_Detaches_Once_No_Frame_And_No_Handler_Observes_It()
    {
        // ADR-0355: an unobserved wrapper does not stay reachable through its inner command.
        var foreign = new ForeignCommand();
        var wrapper = new DecoratorCommand(foreign);
        wrapper.Allowed().Should().BeTrue();
        foreign.Handlers.Should().Be(0, "a call outside every frame observes nothing");

        var reader = RelayCommand.Builder().Predicate(() => wrapper.Allowed()).Build();
        reader.Allowed().Should().BeTrue();
        foreign.Handlers.Should().Be(1);
        EventHandler handler = (_, _) => { };
        wrapper.CanExecuteChanged += handler;
        wrapper.CanExecuteChanged -= handler;
        foreign.Handlers.Should().Be(1, "the frame still follows the wrapper");

        reader.Dispose();
        foreign.Raise();
        foreign.Handlers.Should().Be(0);
    }

    [Fact]
    public void A_Disposed_Decorator_Raises_Nothing_More_And_Keeps_No_Edge()
    {
        // R10.8, R10.9: the inner command stays with its creator.
        var gate = new GateVM(_hub);
        var inner = RelayCommand.Builder().Build();
        var guarded = new DecoratorCommand(inner, extraPredicate: () => gate.Open);
        var counter = new RaiseCounter(guarded);
        guarded.Allowed().Should().BeTrue();
        gate.Observers.Should().Be(1);

        guarded.Dispose();
        counter.Count.Should().Be(1, "the final notification");
        gate.Observers.Should().Be(0);
        gate.Open = false;
        inner.RaiseCanExecuteChanged();
        counter.Count.Should().Be(1);
        inner.Allowed().Should().BeTrue();
    }
}
