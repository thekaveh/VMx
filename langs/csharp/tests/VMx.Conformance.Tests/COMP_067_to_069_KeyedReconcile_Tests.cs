using FluentAssertions;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: COMP-067 to COMP-069 — the keyed reconcile of a composite
/// (spec/06-composite-vm.md §4.5; ADR-0451).
/// </summary>
public sealed class KeyedReconcileConformanceTests : IDisposable
{
    private static readonly string[] s_reset = ["local Reset", "hub Reset"];

    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];
    private readonly Row _a;
    private readonly Row _b;
    private readonly Row _c;
    private readonly CompositeVM<Row> _composite;

    /// <summary>A child with a key and a value, which records the end of its life.</summary>
    private sealed class Row(Item item, MessageHub hub, List<string> log)
        : ComponentVMBase(item.Key, hub, new TestDispatcher())
    {
        internal string Key { get; } = item.Key;
        internal int Value { get; set; } = item.Value;
        internal bool FailsConstruct { get; init; }
        internal bool FailsDestruct { get; set; }

        public override ViewModelType Type => ViewModelType.Component;

        protected override void OnConstruct()
        {
            if (FailsConstruct) throw new NotSupportedException($"construct {Key} failed");
        }

        protected override void OnDestruct()
        {
            log.Add($"destruct {Key}");
            if (FailsDestruct) throw new NotSupportedException($"destruct {Key} failed");
        }

        protected override void OnDispose() => log.Add($"dispose {Key}");
    }

    private sealed record Item(string Key, int Value);

    public KeyedReconcileConformanceTests()
    {
        (_a, _b, _c) = (NewRow("a"), NewRow("b"), NewRow("c"));
        _composite = CompositeVM<Row>.Builder().Name("palette").Services(_hub, new TestDispatcher())
            .Children(() => [_a, _b, _c]).AutoConstructOnAdd(true).Build();
        _composite.Construct();
        _composite.CollectionChanged += (_, e) => _log.Add($"local {e.Action}");
        _hub.Messages.Subscribe(message =>
        {
            if (!ReferenceEquals(message.SenderObject, _composite)) return;
            if (message is ICollectionChangedMessage<Row> change) _log.Add($"hub {change.Action}");
            if (message is IPropertyChangedMessage<object> property) _log.Add($"hub {property.PropertyName}");
        });
    }

    public void Dispose()
    {
        _composite.Dispose();
        _hub.Dispose();
    }

    private Row NewRow(string key) => new(new Item(key, 0), _hub, _log);

    private Row Create(Item item)
    {
        _log.Add($"create {item.Key}");
        return new Row(item, _hub, _log);
    }

    private void Update(Row row, Item item)
    {
        _log.Add($"update {row.Key}");
        row.Value = item.Value;
    }

    // Each letter of keys is the key of one item.
    private void Reconcile(
        string keys, int value = 1, Func<Item, Row>? create = null, Action<Row, Item>? update = null)
    {
        _log.Clear();
        _composite.Reconcile(
            keys.Select(key => new Item(key.ToString(), value)),
            item => item.Key,
            row => row.Key,
            create ?? Create,
            update ?? Update);
    }

    private string Keys => string.Concat(_composite.Select(row => row.Key));

    /// <summary>COMP-067: one Reset covers the added, moved and removed children.</summary>
    [Fact, Trait("Conformance", "COMP-067")]
    public void COMP_067_AddsUpdatesMovesAndRemoves_WithOneReset()
    {
        Reconcile("cbd");

        _log.Should().Equal(["update c", "update b", "create d", .. s_reset, "destruct a", "dispose a"]);
        Keys.Should().Be("cbd");
        _composite[0].Should().BeSameAs(_c);
        _composite[1].Should().BeSameAs(_b);
        (_c.Value, _b.Value).Should().Be((1, 1));
        _composite.Should().OnlyContain(row => row.Status == ConstructionStatus.Constructed);
        _a.Status.Should().Be(ConstructionStatus.Disposed);
    }

    /// <summary>COMP-067: updates alone publish nothing.</summary>
    [Fact, Trait("Conformance", "COMP-067")]
    public void COMP_067_PublishesNothing_WhenMembersAndOrderStay()
    {
        Reconcile("abc", 2);

        _log.Should().Equal("update a", "update b", "update c");
        _composite.Should().Equal(_a, _b, _c);
        _composite.Should().OnlyContain(row => row.Value == 2);
    }

    /// <summary>COMP-067: a new order moves the children and does not end or start one.</summary>
    [Fact, Trait("Conformance", "COMP-067")]
    public void COMP_067_ANewOrder_KeepsEveryChild()
    {
        Reconcile("acb");

        _log.Should().Equal(["update a", "update c", "update b", .. s_reset]);
        _composite.Should().Equal(_a, _c, _b);
    }

    /// <summary>COMP-067: an empty snapshot removes every child, and a second one publishes nothing.</summary>
    [Fact, Trait("Conformance", "COMP-067")]
    public void COMP_067_AnEmptySnapshot_RemovesEveryChildOnce()
    {
        Reconcile("");
        _log.Should().Equal(
            [.. s_reset, "destruct a", "dispose a", "destruct b", "dispose b", "destruct c", "dispose c"]);

        Reconcile("");
        _log.Should().BeEmpty();
    }

    /// <summary>COMP-068: Current survives a move and clears with its child, before the Reset.</summary>
    [Fact, Trait("Conformance", "COMP-068")]
    public void COMP_068_Current_SurvivesAMove_AndClearsWithItsChild()
    {
        _composite.Current = _b;

        Reconcile("cba");
        _log.Should().Equal(["update c", "update b", "update a", .. s_reset]);
        _composite.Current.Should().BeSameAs(_b);
        _b.IsCurrent.Should().BeTrue();

        Reconcile("ca");
        _log.Should().Equal(
            ["hub Current", "update c", "update a", .. s_reset, "destruct b", "dispose b"]);
        _composite.Current.Should().BeNull();
    }

    /// <summary>COMP-068: a failing removed child stops no other one, and its failure is thrown.</summary>
    [Fact, Trait("Conformance", "COMP-068")]
    public void COMP_068_EveryRemovedChildIsDisposed_AndTheFirstFailureIsThrown()
    {
        _a.Destruct();
        _b.FailsDestruct = true;

        var act = () => Reconcile("");

        act.Should().Throw<NotSupportedException>().WithMessage("destruct b failed");
        _log.Should().Equal(
            [.. s_reset, "dispose a", "destruct b", "dispose b", "destruct c", "dispose c"]);
        _composite.Should().BeEmpty();
    }

    /// <summary>COMP-068: a removed child that has an owner again is not disposed.</summary>
    [Fact, Trait("Conformance", "COMP-068")]
    public void COMP_068_ARemovedChildWithAnOwnerAgain_IsNotDisposed()
    {
        Reconcile("bz", create: _ => _a);

        _log.Should().Equal(["update b", .. s_reset, "destruct c", "dispose c"]);
        _composite.Should().Equal(_b, _a);
        _a.Status.Should().Be(ConstructionStatus.Constructed);
    }

    /// <summary>COMP-069: duplicate keys of items or children change nothing.</summary>
    [Fact, Trait("Conformance", "COMP-069")]
    public void COMP_069_DuplicateKeys_ChangeNothing()
    {
        var items = () => Reconcile("xx");
        var children = () => _composite.Reconcile(["x"], item => item, _ => "same", _ => NewRow("x"));

        items.Should().Throw<ArgumentException>();
        children.Should().Throw<ArgumentException>();

        _log.Should().BeEmpty();
        _composite.Should().Equal(_a, _b, _c);
    }

    /// <summary>COMP-069: a failing create keeps the changes so far and disposes the removed children.</summary>
    [Fact, Trait("Conformance", "COMP-069")]
    public void COMP_069_AFailingCreate_KeepsTheChangesSoFar()
    {
        var act = () => Reconcile("bxyc", create: item =>
            item.Key == "y" ? throw new NotSupportedException("create y failed") : Create(item));

        act.Should().Throw<NotSupportedException>().WithMessage("create y failed");
        _log.Should().Equal(["update b", "create x", .. s_reset, "destruct a", "dispose a"]);
        Keys.Should().Be("bxc");
    }

    /// <summary>COMP-069: a created child that the composite refuses stays with the caller.</summary>
    [Fact, Trait("Conformance", "COMP-069")]
    public void COMP_069_ARefusedChild_StaysWithTheCaller()
    {
        var broken = new Row(new Item("x", 1), _hub, _log) { FailsConstruct = true };

        var act = () => Reconcile("abx", create: _ => broken);

        act.Should().Throw<NotSupportedException>().WithMessage("construct x failed");
        _log.Should().Equal(["update a", "update b", .. s_reset, "destruct c", "dispose c"]);
        _composite.Should().Equal(_a, _b);
        broken.Status.Should().Be(ConstructionStatus.Destructed);
    }

    /// <summary>COMP-069: a nested reconcile is refused before it reads a key.</summary>
    [Fact, Trait("Conformance", "COMP-069")]
    public void COMP_069_ANestedReconcile_IsRefusedBeforeAnyChange()
    {
        var nestedKeys = 0;

        Reconcile("abc", update: (_, _) =>
        {
            var nested = () => _composite.Reconcile(["z"], item => item, row => $"{row.Key}{++nestedKeys}", NewRow);
            nested.Should().Throw<InvalidOperationException>();
        });

        nestedKeys.Should().Be(0);
        _log.Should().BeEmpty();
        _composite.Should().Equal(_a, _b, _c);
    }

    /// <summary>COMP-069: a callback that changes the composite stops the call.</summary>
    [Fact, Trait("Conformance", "COMP-069")]
    public void COMP_069_AChangeFromACallback_StopsTheCall()
    {
        var act = () => Reconcile("abc", update: (_, _) => _composite.Add(NewRow("z")));

        act.Should().Throw<InvalidOperationException>();
        _log.Should().Equal(s_reset);
        Keys.Should().Be("abcz");
    }

    /// <summary>COMP-069: a disposed composite refuses the call and runs no callback.</summary>
    [Fact, Trait("Conformance", "COMP-069")]
    public void COMP_069_ADisposedComposite_RefusesTheCall()
    {
        _composite.Dispose();
        _log.Clear();

        var act = () => _composite.Reconcile(["a"], item => item, row =>
        {
            _log.Add($"key {row.Key}");
            return row.Key;
        }, NewRow);

        act.Should().Throw<ObjectDisposedException>();
        _log.Should().BeEmpty();
    }
}
