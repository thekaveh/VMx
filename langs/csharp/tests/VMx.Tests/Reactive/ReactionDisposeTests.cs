using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>
/// The dispose sequence with reactions (R13.3) and the graph release (R17.1,
/// R17.2, R5.6), also when a membership transaction defers the disposal of a
/// container. Ports the prototype's <c>dispose</c> file.
/// </summary>
[Collection("Reactive")]
public class ReactionDisposeTests : TrackedCommandTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];

    // ── The order (R13.3) ───────────────────────────────────────────────────

    [Fact]
    public void The_Teardowns_Come_First_Then_The_Members_Disposed_The_Hook_And_The_Resources()
    {
        // R10.9, R13.3 steps 2 to 9
        var source = new HostVM(_hub, "source");
        var owner = new HostVM(_hub, "owner") { WhileDisposing = () => _log.Add($"onDispose:{source.ObserversOf("N")}") };
        var command = owner.Command(() => { }, () => source.N == 0);
        _ = command.Allowed();
        owner.Member(new HostVM(_hub, "member") { WhileDisposing = () => _log.Add("member:onDispose") });
        owner.WhileConstructed(() => new Teardown(() => _log.Add("teardown:a")));
        owner.WhileConstructed(() => new Teardown(() => _log.Add("teardown:b")));
        owner.Reaction(() => owner.N, (value, _) => _log.Add($"alive:{value}"), new() { Alive = true });
        owner.OwnForAlias(new Teardown(() => _log.Add("own:first")));
        owner.OwnForAlias(new Teardown(() => _log.Add($"own:last:{source.ObserversOf("N")}")));
        _hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage { Status: ConstructionStatus.Disposed } status)
                _log.Add($"Disposed:{status.SenderName}");
        });
        owner.Construct();
        owner.Dispose();
        _log.Take().Should().Equal("teardown:b", "teardown:a", "Disposed:member", "member:onDispose",
            "Disposed:owner", "onDispose:1", "own:last:0", "own:first");
        command.Allowed().Should().BeFalse("a helper command is a resource of its owner");
        owner.N = 1;
        owner.Dispose();
        _log.Should().BeEmpty();
    }

    [Fact]
    public void A_Disposal_Publishes_Nothing_And_The_Nodes_Keep_Their_Last_Values()
    {
        // R5.6, R13.3 steps 5 to 7, R17.1
        var settings = new HostVM(_hub, "settings");
        var item = new RegisteringVM("item", _hub);
        var label = item.Computed("Label", () => $"n={settings.N}");
        item.PropertyChanged += (_, _) => { };
        var echo = new Watch<string>(_hub, () => label.Value, "echo");
        var fromItem = item.LocalComputedNames();
        item.OwnForAlias(new Teardown(() => settings.N = 7));
        var node = (DerivedNode)item.NodeOf("Label");
        item.Dispose();
        fromItem.Should().BeEmpty();

        node.Released.Should().BeTrue();
        node.Sources.Should().BeEmpty();
        node.Observers.Should().BeEmpty();
        settings.ObserversOf(nameof(settings.N)).Should().Be(0);
        label.Value.Should().Be("n=0", "the last value");
        settings.N = 8;
        fromItem.Should().BeEmpty();
        label.Value.Should().Be("n=0");
        echo.Value.Should().Be("n=0");

        // R5.6: a frame that reads the released node records no dependency.
        var late = new Watch<string>(_hub, () => label.Value, "late");
        late.Sources().Should().NotContain(source => source.Contains("Label"));
    }

    [Fact]
    public void An_Effect_That_Disposes_Its_Own_ViewModel_Keeps_No_Edge_To_What_It_Read()
    {
        // R12.3, R17.1
        var settings = new PairVM(_hub, "settings");
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            _log.Add($"run:{settings.A}");
            if (settings.A == 2)
            {
                // A dependency that is new in this run, read before the disposal.
                _ = settings.B;
                vm.Dispose();
            }
            return () => _log.Add($"cleanup@{vm.UntrackedStatus}");
        });
        vm.Construct();
        settings.A = 2;
        vm.Status.Should().Be(ConstructionStatus.Disposed);
        settings.A = 3;
        _log.Should().Equal("run:1", "cleanup@Constructed", "run:2", "cleanup@Disposed");
        settings.ObserversOf(nameof(settings.A)).Should().Be(0);
        settings.ObserversOf(nameof(settings.B)).Should().Be(0);
    }

    // ── Collection (R17.2) ──────────────────────────────────────────────────

    private static void Collect()
    {
        for (var round = 0; round < 3; round++)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
        }
    }

    [Fact]
    public void A_Disposed_ViewModel_Is_Collected_While_Its_Former_Sources_Keep_Changing()
    {
        // R10.9, R17.1, R17.2: a computed, a memo, a tracked command, an effect and an alive reaction.
        var settings = new HostVM(_hub, "settings");
        var reader = Read();
        for (var n = 5; n < 8; n++) settings.N = n;
        Collect();
        reader.IsAlive.Should().BeFalse();
        settings.ObserversOf(nameof(settings.N)).Should().Be(0);

        [MethodImpl(MethodImplOptions.NoInlining)]
        WeakReference Read()
        {
            var vm = new HostVM(_hub, "reader");
            var shade = vm.Memo<int>(_ => settings.N + vm.N);
            var label = vm.Computed("Label", () => $"{shade.Value}/{settings.N}");
            var command = vm.Command(() => { }, () => settings.N > 0 && vm.N == 0);
            vm.Effect(() => _log.Add($"effect:{settings.N}:{vm.Name}"));
            vm.Reaction(() => settings.N, (value, _) => _log.Add($"alive:{value}:{vm.Name}"), new() { Alive = true });
            vm.Construct();
            command.Allowed().Should().BeFalse();
            settings.N = 1;
            label.Value.Should().Be("1/1");
            command.Allowed().Should().BeTrue();
            settings.ObserversOf(nameof(settings.N)).Should().Be(5);
            vm.Dispose();
            _log.Clear();
            return new WeakReference(vm);
        }
    }

    [Fact]
    public void The_Graph_Release_Drops_The_Functions_Of_The_Registrations()
    {
        // R17.1, R17.2: the caller keeps the memo and the reactions, as a queued run entry keeps one.
        var (kept, memo, payload) = Register();
        Collect();
        payload.IsAlive.Should().BeFalse();
        memo.Value.Should().Be(2);
        kept.Should().HaveCount(3).And.OnlyContain(reaction => reaction.IsRemoved && reaction.Released);

        [MethodImpl(MethodImplOptions.NoInlining)]
        (Reaction[] Kept, Memo<int> Memo, WeakReference Payload) Register()
        {
            var host = new CapturedVM(_hub);
            host.Construct();
            host.N.Value = 1;
            var reactions = host.ReactionsForTesting;
            host.Dispose();
            return (reactions, host.Doubled, host.Payload);
        }
    }

    /// <summary>A view-model whose registrations capture a payload that nothing else refers to.</summary>
    private sealed class CapturedVM : RegisteringVM
    {
        internal CapturedVM(IMessageHub hub) : base("captured", hub)
        {
            var payload = new object();
            Payload = new WeakReference(payload);
            N = Signal(0);
            Doubled = Memo<int>(_ =>
            {
                GC.KeepAlive(payload);
                return N.Value * 2;
            });
            Effect(() => GC.KeepAlive((payload, Doubled.Value)));
            Reaction(() => (N.Value, payload).Value, (_, _) => GC.KeepAlive(payload));
            WhileConstructed(() =>
            {
                GC.KeepAlive(payload);
                return null;
            });
        }

        internal WeakReference Payload { get; }

        internal Signal<int> N { get; }

        internal Memo<int> Doubled { get; }
    }

    // ── Deferred container disposal (R13.3) ─────────────────────────────────

    [Fact]
    public void A_Composite_Disposed_During_Its_Own_Current_Publication_Runs_No_Reaction_After_The_Call()
    {
        // R13.3 steps 1 and 2: only the later steps wait for the end of the transaction.
        var list = ConstructedList(_hub, "a", "b");
        var source = new HostVM(_hub, "source");
        list.Effect(() =>
        {
            _log.Add($"run:{source.N}");
            return () => _log.Add($"cleanup:{list.Count}");
        });
        list.Reaction(() => source.N, (value, _) => _log.Add($"alive:{value}"), new() { Alive = true });
        var disposed = false;
        list.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName != nameof(list.Current) || disposed) return;
            disposed = true;
            list.Dispose();
            _log.Add($"returned:{list.Status}");
            source.N = 1;
        };
        list.Current = list[1];
        list.Status.Should().Be(ConstructionStatus.Disposed);
        _log[0].Should().Be("run:0");
        _log[1].Should().Be("cleanup:2", "the teardown runs at the call, while the children are alive");
        _log.Skip(2).Should().ContainSingle().Which.Should().StartWith("returned:");
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Deferred_Container_Disposal_Tears_The_Reactions_Down_At_The_Call(bool group)
    {
        // R13.3 steps 1 to 3
        ComponentVMBase shelf = group ? Group(_hub, "shelf") : List(_hub, "shelf");
        var children = (ICollection<ComponentVM>)shelf;
        children.Add(Row(_hub, "child"));
        shelf.WhileConstructed(() => new Teardown(() => _log.Add("teardown")));
        shelf.Construct();
        _hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage { Status: ConstructionStatus.Disposed } status)
                _log.Add($"Disposed:{status.SenderName}");
        });
        var called = false;
        ((System.Collections.Specialized.INotifyCollectionChanged)shelf).CollectionChanged += (_, _) =>
        {
            if (called) return;
            called = true;
            shelf.Dispose();
            shelf.Effect(() => _log.Add("never")).Dispose();
            _log.Add($"returned:{shelf.Status}");
        };
        children.Add(Row(_hub, "late"));
        shelf.Status.Should().Be(ConstructionStatus.Disposed);
        _log.Should().Equal("teardown", "returned:Constructed", "Disposed:child", "Disposed:late", "Disposed:shelf");
    }

    [Fact]
    public void An_Aggregate_Tears_Its_Reactions_Down_Before_It_Disposes_Its_Components()
    {
        // R13.3 steps 2 and 3
        var part = new HostVM(_hub, "part") { WhileDisposing = () => _log.Add("part:onDispose") };
        var aggregate = VMx.Aggregates.AggregateVM1<HostVM>.Builder().Name("aggregate")
            .Services(_hub, new TestDispatcher()).Component1(() => part).Build();
        aggregate.WhileConstructed(() => new Teardown(() => _log.Add($"teardown:{part.Status}")));
        aggregate.Construct();
        aggregate.Dispose();
        _log.Should().Equal("teardown:Constructed", "part:onDispose");
    }

    // ── Calls from a teardown (R13.3 step 2) ────────────────────────────────

    [Fact]
    public void A_Dispose_Call_From_A_Teardown_Returns_At_Once_And_A_Lifecycle_Call_Fails()
    {
        // R13.3 step 2, spec/02 §7.2: as during the cascade that follows.
        var vm = new HostVM(_hub) { WhileDisposing = () => _log.Add("onDispose") };
        vm.WhileConstructed(() => new Teardown(() => _log.Add("first")));
        vm.WhileConstructed(() => new Teardown(() =>
        {
            foreach (var call in new Action[] { vm.Construct, vm.Destruct, vm.Reconstruct })
                _log.Add(ThrownBy(call) is StatusTransitionException ? "refused" : "accepted");
            vm.Dispose();
            _log.Add($"last@{vm.Status}");
        }));
        vm.Construct();
        vm.Dispose();
        vm.Status.Should().Be(ConstructionStatus.Disposed);
        _log.Should().Equal("refused", "refused", "refused", "last@Constructed", "first", "onDispose");
    }

    [Fact]
    public void Another_Reaction_Does_Not_Run_While_The_Teardowns_Run()
    {
        // R13.3 step 1: a teardown writes what an effect and an alive reaction read.
        var vm = new HostVM(_hub);
        vm.Effect(() => _log.Add($"effect:{vm.N}"));
        vm.Reaction(() => vm.N, (value, _) => _log.Add($"alive:{value}"), new() { Alive = true });
        vm.WhileConstructed(() => new Teardown(() => vm.N = 5));
        vm.Construct();
        vm.Dispose();
        vm.N.Should().Be(5, "the write was accepted before Disposed");
        _log.Should().Equal("effect:0");
    }
}
