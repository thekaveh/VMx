using FluentAssertions;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Forwarding;
using VMx.Groups;
using VMx.Lifecycle;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Collections;

/// <summary>
/// Edge cases of <see cref="VmCollectionReconcileExtensions"/> beside COMP-067 to COMP-069
/// (spec/06 §4.5, ADR-0451).
/// </summary>
public sealed class KeyedReconcileTests : IDisposable
{
    private readonly MessageHub _hub = new();
    private readonly TestDispatcher _dispatcher = new();

    public void Dispose() => _hub.Dispose();

    private sealed class Decorator(ICompositeVM<ComponentVM> wrapped) : ForwardingCompositeVM<ComponentVM>(wrapped);

    private sealed class Owner(MessageHub hub, TestDispatcher dispatcher) : ComponentVMBase("owner", hub, dispatcher)
    {
        public override ViewModelType Type => ViewModelType.Component;
        internal void Take(ComponentVM member) => OwnMember(member);
    }

    private ComponentVM NewRow(string key) => ComponentVM.Builder().Name(key).Services(_hub, _dispatcher).Build();

    private CompositeVM<ComponentVM> Composite(string keys, Action<ComponentVM?>? onCurrentChanged = null)
    {
        var builder = CompositeVM<ComponentVM>.Builder().Name("rows").Services(_hub, _dispatcher)
            .Children(() => [.. keys.Select(key => NewRow(key.ToString()))]);
        if (onCurrentChanged is not null) builder = builder.OnCurrentChanged(onCurrentChanged);
        var composite = builder.Build();
        composite.Construct();
        return composite;
    }

    private GroupVM<ComponentVM> Group(string keys)
    {
        var group = GroupVM<ComponentVM>.Builder().Name("rows").Services(_hub, _dispatcher)
            .Children(() => [.. keys.Select(key => NewRow(key.ToString()))]).Build();
        group.Construct();
        return group;
    }

    private static List<string> Actions(IVmCollection<ComponentVM> collection)
    {
        var actions = new List<string>();
        collection.CollectionChanged += (_, e) => actions.Add(e.Action.ToString());
        return actions;
    }

    private void Apply(
        IVmCollection<ComponentVM> collection,
        string keys,
        Func<string, ComponentVM>? create = null,
        Action<ComponentVM, string>? update = null)
        => collection.Reconcile(
            keys.Select(key => key.ToString()), key => key, row => row.Name, create ?? NewRow, update);

    private static string Names(IEnumerable<ComponentVM> rows) => string.Concat(rows.Select(row => row.Name));

    // Every ordered selection of size keys.
    private static IEnumerable<string> Arrangements(string keys, int size)
        => size == 0
            ? [""]
            : keys.SelectMany(key => Arrangements(keys.Replace(key.ToString(), ""), size - 1), (key, rest) => key + rest);

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void EverySnapshot_GivesItsOrder_AndKeepsTheChildren(bool grouped)
    {
        foreach (var wanted in Enumerable.Range(0, 6).SelectMany(size => Arrangements("abcxy", size)))
        {
            IVmCollection<ComponentVM> collection = grouped ? Group("abc") : Composite("abc");
            var before = collection.ToDictionary(row => row.Name);
            var actions = Actions(collection);

            Apply(collection, wanted);

            Names(collection).Should().Be(wanted);
            foreach (var row in collection)
                if (before.TryGetValue(row.Name, out var kept)) row.Should().BeSameAs(kept);
            foreach (var (name, row) in before)
                (row.Status == ConstructionStatus.Disposed).Should().Be(!wanted.Contains(name), wanted);
            actions.Should().Equal(wanted == "abc" ? [] : ["Reset"], wanted);
        }
    }

    [Fact]
    public void TheItemsAndEveryKey_AreReadOnce()
    {
        var composite = Composite("ab");
        var reads = new List<string>();
        IEnumerable<string> Items()
        {
            foreach (var key in new[] { "b", "c" })
            {
                reads.Add($"read {key}");
                yield return key;
            }
        }
        string KeyOf(string kind, string key)
        {
            reads.Add($"{kind} {key}");
            return key;
        }

        composite.Reconcile(Items(), key => KeyOf("item", key), row => KeyOf("child", row.Name), NewRow);

        reads.Should().Equal("read b", "read c", "item b", "item c", "child a", "child b");
    }

    [Fact]
    public void AFailingKeyFunction_ChangesNothing()
    {
        var composite = Composite("ab");
        var actions = Actions(composite);

        var act = () => composite.Reconcile<ComponentVM, string, string>(
            ["b"], _ => throw new NotSupportedException(), row => row.Name, NewRow);

        act.Should().Throw<NotSupportedException>();
        Names(composite).Should().Be("ab");
        actions.Should().BeEmpty();
    }

    [Fact]
    public void AKeyFunctionThatChangesTheCollection_StopsTheCallFirst()
    {
        var composite = Composite("ab");
        var actions = Actions(composite);

        var act = () => composite.Reconcile<ComponentVM, string, string>([], key => key, row =>
        {
            if (row.Name == "a") composite.Move(0, 1);
            return row.Name;
        }, NewRow);

        act.Should().Throw<InvalidOperationException>();
        Names(composite).Should().Be("ba");
        actions.Should().Equal("Move");
    }

    [Fact]
    public void AKeyThatUpdateChanges_CountsInTheNextReconcile()
    {
        var composite = Composite("ab");
        var a = composite[0];
        var keys = new Dictionary<string, string>();
        void Reconcile(params string[] wanted) => composite.Reconcile(
            wanted, key => key, row => keys.GetValueOrDefault(row.Name, row.Name), NewRow,
            (row, key) => keys[row.Name] = $"new {key}");

        Reconcile("a", "b");
        composite[0].Should().BeSameAs(a);

        keys["b"] = "b";
        Reconcile("b", "new a");
        composite[1].Should().BeSameAs(a);
        Names(composite).Should().Be("ba");
    }

    [Fact]
    public void ACallbackThatReplacesAPlacedChild_IsFoundAtTheEnd()
    {
        var composite = Composite("ab");

        var act = () => Apply(composite, "ab", update: (row, _) =>
        {
            if (row.Name == "b") composite[0] = NewRow("z");
        });

        act.Should().Throw<InvalidOperationException>();
        Names(composite).Should().Be("zb");
    }

    [Fact]
    public void ACallbackThatDisposesTheCollection_StopsTheCall()
    {
        var composite = Composite("abc");
        var removed = composite[0];
        var created = 0;

        var act = () => Apply(composite, "bxc",
            create: key =>
            {
                created++;
                return NewRow(key);
            },
            update: (_, _) => composite.Dispose());

        act.Should().Throw<ObjectDisposedException>();
        created.Should().Be(0);
        removed.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Fact]
    public void AResetHandler_CanDisposeTheCollection_ButNotReconcileIt()
    {
        var composite = Composite("abc");
        var refused = 0;
        composite.CollectionChanged += (_, _) =>
        {
            var nested = () => Apply(composite, "a");
            nested.Should().Throw<InvalidOperationException>().WithMessage("*already*");
            refused++;
            composite.Dispose();
        };

        Apply(composite, "cb");

        refused.Should().Be(1);
        composite.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Fact]
    public void ARemovalThatThrowsAfterItsCommit_StillDisposesTheChild()
    {
        var composite = Composite("abc", current =>
        {
            if (current is null) throw new NotSupportedException();
        });
        var (a, b) = (composite[0], composite[1]);
        composite.Current = a;

        var act = () => Apply(composite, "c");

        act.Should().Throw<NotSupportedException>();
        Names(composite).Should().Be("bc");
        a.Status.Should().Be(ConstructionStatus.Disposed);
        b.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void TheFirstFailure_WinsOverAFailingResetHandler()
    {
        var composite = Composite("ab");
        var a = composite[0];
        composite.CollectionChanged += (_, _) => throw new NotSupportedException();

        var failing = () => Apply(composite, "b", update: (_, _) => throw new DivideByZeroException());
        failing.Should().Throw<DivideByZeroException>();
        a.Status.Should().Be(ConstructionStatus.Disposed);

        var adding = () => Apply(composite, "bx");
        adding.Should().Throw<NotSupportedException>();
    }

    [Fact]
    public void AChildOfAnotherContainer_MovesOver()
    {
        var (composite, other) = (Composite("ab"), Group("xy"));
        var x = other[0];

        Apply(composite, "bx", create: _ => x);

        Names(composite).Should().Be("bx");
        Names(other).Should().Be("y");
        composite[1].Should().BeSameAs(x);
    }

    [Fact]
    public void ARemovedChildThatACallbackGaveAnOwner_IsNotDisposed()
    {
        var (composite, other) = (Composite("abc"), Group(""));
        var owner = new Owner(_hub, _dispatcher);
        var (a, b) = (composite[0], composite[1]);

        Apply(composite, "c", update: (_, _) =>
        {
            other.Add(a);
            owner.Take(b);
        });

        a.Status.Should().Be(ConstructionStatus.Constructed);
        b.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void AnOuterBatch_PublishesTheResetWhenItCloses()
    {
        var composite = Composite("abc");
        var a = composite[0];
        var actions = Actions(composite);

        using (composite.BatchUpdate())
        {
            Apply(composite, "cb");
            actions.Should().BeEmpty();
            a.Status.Should().Be(ConstructionStatus.Disposed);
        }

        actions.Should().Equal("Reset");
    }

    [Fact]
    public void ADecoratorAndItsComposite_AreOneCollection()
    {
        var composite = Composite("ab");
        var refusals = 0;

        Apply(new Decorator(composite), "ba", update: (_, _) =>
        {
            var nested = () => Apply(composite, "");
            nested.Should().Throw<InvalidOperationException>().WithMessage("*already*");
            refusals++;
        });

        refusals.Should().Be(2);
        Names(composite).Should().Be("ba");
    }

    [Fact]
    public void AnotherThread_IsRefusedWhileAReconcileRuns()
    {
        var composite = Composite("ab");
        Exception? foreign = null;

        Apply(composite, "a", update: (_, _) =>
        {
            var thread = new Thread(() => foreign = Record.Exception(() => Apply(composite, "")));
            thread.Start();
            thread.Join(Liveness.HangGuard).Should().BeTrue();
        });

        foreign.Should().BeOfType<InvalidOperationException>();
        Names(composite).Should().Be("a");
        Apply(composite, "");
        composite.Should().BeEmpty();
    }
}
