using FluentAssertions;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Composites;

/// <summary>
/// The cases of <see cref="KeyedCompositeVM{TKey, VM}"/> that no conformance ID covers
/// (spec/06 §10, ADR-0452).
/// </summary>
public sealed class KeyedCompositeTests : IDisposable
{
    private readonly MessageHub _hub = new();
    private readonly TestDispatcher _dispatcher = new();

    private sealed class Failing(string name, IMessageHub hub, Action onDispose)
        : ComponentVMBase(name, hub, new TestDispatcher())
    {
        public override ViewModelType Type => ViewModelType.Component;

        protected override void OnConstruct() => throw new NotSupportedException("construct failed");

        protected override void OnDispose() => onDispose();
    }

    private enum Mode
    {
        Map,
        List,
    }

    public void Dispose() => _hub.Dispose();

    private ComponentVM Page(string name) => ComponentVM.Builder().Name(name).Services(_hub, _dispatcher).Build();

    private ComponentVM Page(string name, Action onDestruct) => ComponentVM.Builder().Name(name)
        .Services(_hub, _dispatcher).OnDestruct(onDestruct).Build();

    /// <summary>Runs <paramref name="action"/> once, at the next Current message of <paramref name="pages"/>.</summary>
    private void AtNextCurrent(IComponentVM pages, Action action)
    {
        var done = false;
        _hub.Messages.Subscribe(message =>
        {
            if (done || !ReferenceEquals(message.SenderObject, pages) ||
                message is not IPropertyChangedMessage<object>) return;
            done = true;
            action();
        });
    }

    private KeyedCompositeVM<string, IComponentVM> Pages(KeyedRetention retention = KeyedRetention.DisposeInactive)
    {
        var pages = new KeyedCompositeVM<string, IComponentVM>("pages", _hub, _dispatcher, retention);
        pages.Construct();
        return pages;
    }

    private CompositeVM<IComponentVM> Composite() => CompositeVM<IComponentVM>.Builder().Name("other")
        .Services(_hub, _dispatcher).Children(() => []).Build();

    [Fact]
    public void TryGetActiveKey_TellsNoKeyFromTheDefaultValue()
    {
        using var modes = new KeyedCompositeVM<Mode, ComponentVM>("modes", _hub, _dispatcher);
        modes.TryGetActiveKey(out _).Should().BeFalse();
        modes.ActiveKey.Should().Be(Mode.Map);

        modes.Open(Mode.Map, mode => Page(mode.ToString()));
        modes.TryGetActiveKey(out var active).Should().BeTrue();
        active.Should().Be(Mode.Map);

        modes.Open(Mode.List, mode => Page(mode.ToString()));
        modes.ActiveKey.Should().Be(Mode.List);
    }

    [Fact]
    public void Open_CompletesTheSwitch_WhenASubscriberThrows()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        pages.CollectionChanged += (_, _) => throw new NotSupportedException("subscriber failed");

        pages.Invoking(p => p.Open("b", Page)).Should().Throw<NotSupportedException>();

        var b = pages.TryGet("b")!;
        pages.Should().Equal(b);
        pages.Current.Should().BeSameAs(b);
        a.Status.Should().Be(ConstructionStatus.Disposed);

        pages.Invoking(p => p.Close("b")).Should().Throw<NotSupportedException>();
        pages.Should().BeEmpty();
        b.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Fact]
    public void Open_RefusesItselfAndAMissingChild_AndDisposesNeither()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);

        pages.Invoking(p => p.Open("b", _ => pages)).Should().Throw<InvalidOperationException>()
            .WithMessage("*parent cycle*");
        pages.Invoking(p => p.Open("b", _ => null!)).Should().Throw<ArgumentNullException>();
        pages.Invoking(p => p.Open("b", null!)).Should().Throw<ArgumentNullException>();

        pages.Status.Should().Be(ConstructionStatus.Constructed);
        pages.Current.Should().BeSameAs(a);
    }

    [Fact]
    public void Open_TakesADisposedChildOutAgain()
    {
        using var pages = new KeyedCompositeVM<string, IComponentVM>("idle", _hub, _dispatcher);
        var a = pages.Open("a", Page);
        var dead = Page("dead");
        dead.Dispose();

        pages.Invoking(p => p.Open("b", _ => dead)).Should().Throw<InvalidOperationException>()
            .WithMessage("*not a member*");

        pages.Should().Equal(a);
        pages.Current.Should().BeSameAs(a);
        pages.TryGet("b").Should().BeNull();
    }

    [Fact]
    public void AChildThatDisposedItself_KeepsItsKeyUntilClose()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        a.Dispose();

        pages.ActiveKey.Should().BeNull();
        pages.Invoking(p => p.Open("a", Page)).Should().Throw<InvalidOperationException>()
            .WithMessage("*not a member*");
        pages.Close("a").Should().BeTrue();
        pages.Open("a", Page).Should().NotBeSameAs(a);
    }

    [Fact]
    public void Open_InsideABatch_ResetsAfterTheLeave()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        var events = new List<string>();
        pages.CollectionChanged += (_, e) => events.Add($"{e.Action} {a.Status}");

        using (pages.BatchUpdate())
        {
            pages.Open("b", Page);
            events.Should().BeEmpty();
        }

        events.Should().Equal("Reset Disposed");
    }

    [Fact]
    public void Open_DoesNotDisposeAPreviousChildThatHasANewOwner()
    {
        using var pages = Pages();
        using var other = Composite();
        var a = pages.Open("a", Page);
        pages.CollectionChanged += (_, e) =>
        {
            if (e.OldItems is not null) other.Add(a);
        };

        pages.Open("b", Page);

        other.Should().Equal(a);
        a.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void OtherChanges_KeepOrDropTheKeys()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        var a = pages.Open("a", Page);
        var b = pages.Open("b", Page);
        pages.Move(0, 1);
        var closed = Composite();
        closed.Dispose();
        closed.Invoking(c => c.Add(b)).Should().Throw<ObjectDisposedException>();
        pages.TryGet("a").Should().BeSameAs(a);
        pages.TryGet("b").Should().BeSameAs(b);
        pages.ActiveKey.Should().Be("b");

        pages.Reconcile(["b", "c"], key => key, child => child.Name, Page);

        pages.Select(child => child.Name).Should().Equal("b", "c");
        pages.TryGet("a").Should().BeNull();
        pages.TryGet("b").Should().BeSameAs(b);
        pages.TryGet("c").Should().BeNull();
        a.Status.Should().Be(ConstructionStatus.Disposed);

        pages.RemoveAt(0);
        pages.TryGet("b").Should().BeNull();
        b.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void AFilteredView_ReadsItAsAnyComposite()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        using var view = new FilteredCompositeVM<IComponentVM>(pages, child => child.Name != "a");
        pages.Open("a", Page);
        var b = pages.Open("b", Page);
        view.Visible.Should().Equal(b);
    }

    [Fact]
    public void ADisposalDuringTheOpen_DisposesTheNewChild()
    {
        var pages = Pages();
        var late = Page("late");
        var a = pages.Open("a", Page);
        pages.Invoking(p => p.Open("b", _ =>
        {
            pages.Dispose();
            return late;
        })).Should().Throw<ObjectDisposedException>();
        new[] { a, late, pages }.Should().OnlyContain(vm => vm.Status == ConstructionStatus.Disposed);

        var kept = Pages();
        kept.CollectionChanged += (_, _) => kept.Dispose();
        var added = Page("added");
        kept.Invoking(p => p.Open("b", _ => added)).Should().Throw<ObjectDisposedException>();
        new IComponentVM[] { added, kept }.Should().OnlyContain(vm => vm.Status == ConstructionStatus.Disposed);
    }

    [Fact]
    public void ASelectionMadeWhileDestructed_WinsOverTheRememberedKey()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        pages.Open("a", Page);
        pages.Destruct();
        var b = pages.Open("b", Page);

        pages.Construct();

        pages.Current.Should().BeSameAs(b);
        b.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void AChildThatDisposedItself_IsNoLongerActive()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        a.Dispose();
        pages.Reconstruct();
        pages.Current.Should().BeNull();

        var b = pages.Open("b", Page);

        pages.Should().Equal(a, b);
        pages.TryGet("a").Should().BeSameAs(a);
    }

    [Fact]
    public void AChildThatDisposedItselfWhileDestructed_LeavesAtTheNextOpen()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        pages.Destruct();
        a.Dispose();

        var b = pages.Open("b", Page);

        pages.Should().Equal(b);
        pages.TryGet("a").Should().BeNull();
    }

    /// <summary>
    /// Removes and adds <paramref name="child"/> again, once, after a call found it by its key and before
    /// the call selects or removes it, as another thread can.
    /// </summary>
    private static void TakeTheKeyAfterTheLookup(KeyedCompositeVM<string, IComponentVM> pages, IComponentVM child)
        => pages.BeforeKeyedChangeForTesting = () =>
        {
            pages.BeforeKeyedChangeForTesting = null;
            pages.Remove(child).Should().BeTrue();
            pages.Add(child);
        };

    [Fact]
    public void Close_EndsNoChild_ThatLostItsKeyAfterTheLookup()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        TakeTheKeyAfterTheLookup(pages, a);

        pages.Close("a").Should().BeFalse();

        pages.Should().Equal(a);
        a.Status.Should().Be(ConstructionStatus.Constructed);
        pages.TryGet("a").Should().BeNull();
    }

    [Fact]
    public void Open_EndsNoPreviousChild_ThatLostItsKey()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        TakeTheKeyAfterTheLookup(pages, a);

        var b = pages.Open("b", Page);

        pages.Should().Equal(b, a);
        a.Status.Should().Be(ConstructionStatus.Constructed);
        pages.Current.Should().BeSameAs(b);
    }

    [Fact]
    public void Open_CreatesAChild_WhenTheFoundOneLostItsKey()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        pages.Current = null;
        TakeTheKeyAfterTheLookup(pages, a);
        IComponentVM? selected = null;
        AtNextCurrent(pages, () => selected = pages.Current);

        var opened = pages.Open("a", Page);

        selected.Should().BeSameAs(opened, "the child without the key was never current");
        opened.Should().NotBeSameAs(a);
        pages.Should().Equal(a, opened);
        pages.TryGet("a").Should().BeSameAs(opened);
        pages.Current.Should().BeSameAs(opened);
        a.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void ACurrentChildWithoutAKey_IsNotEnded()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        var unkeyed = Page("u");
        pages.Add(unkeyed);
        pages.Current = unkeyed;

        var b = pages.Open("b", Page);

        pages.Current.Should().BeSameAs(b);
        unkeyed.Status.Should().Be(ConstructionStatus.Constructed);
        pages.Should().Equal(a, unkeyed, b);
    }

    [Fact]
    public void ThePreviousChild_Ends_WhenAHandlerSelectsAThirdOne()
    {
        using var pages = Pages();
        var c = pages.Open("c", Page);
        pages.Current = null;
        var a = pages.Open("a", Page);
        AtNextCurrent(pages, () => pages.Current = c);

        var b = pages.Open("b", Page);

        pages.Current.Should().BeSameAs(c);
        pages.TryGet("b").Should().BeSameAs(b);
        b.Status.Should().Be(ConstructionStatus.Constructed);
        a.Status.Should().Be(ConstructionStatus.Disposed);
        pages.Should().Equal(c, b);
    }

    [Fact]
    public void AnotherChildThatACallbackAdds_GetsNoKey()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        var (x, y) = (Page("x"), Page("y"));
        AtNextCurrent(pages, () => pages.Add(y));

        var b = pages.Open("b", key =>
        {
            pages.Add(x);
            return Page(key);
        });

        pages.Should().Equal(x, b, y);
        pages.TryGet("b").Should().BeSameAs(b);
        foreach (var child in new[] { x, y })
        {
            pages.Current = child;
            pages.ActiveKey.Should().BeNull();
        }
    }

    [Fact]
    public void AChildThatAFailedCandidateAdds_GetsNoKey()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        var z = Page("z");

        pages.Invoking(p => p.Open("b", name => new Failing(name, _hub, () => pages.Add(z))))
            .Should().Throw<NotSupportedException>();

        pages.Should().Equal(z);
        pages.TryGet("b").Should().BeNull();
    }

    [Fact]
    public void AFailingSubscriberOfTheAdd_ComesBeforeTheRefusalOfTheSetter()
    {
        using var pages = Pages();
        var a = pages.Open("a", Page);
        pages.CollectionChanged += (_, e) =>
        {
            if (e.NewItems is null) return;
            pages.TryGet("b")!.Dispose();
            throw new NotSupportedException("subscriber failed");
        };

        pages.Invoking(p => p.Open("b", Page)).Should().Throw<NotSupportedException>();

        pages.Should().Equal(a);
        pages.ActiveKey.Should().Be("a");
    }

    [Fact]
    public void OnlyTheAddOfTheOpen_GivesTheKey()
    {
        using var pages = Pages(KeyedRetention.RetainAll);

        void AddAgain()
        {
            var child = pages.Current!;
            pages.Remove(child);
            pages.Add(child);
            pages.Current = child;
        }

        AtNextCurrent(pages, AddAgain);
        var b = pages.Open("b", Page);
        pages.Should().Equal(b);
        pages.TryGet("b").Should().BeNull();

        var a = pages.Open("a", Page);
        pages.Current = b;
        pages.ActiveKey.Should().BeNull();
        AtNextCurrent(pages, AddAgain);
        pages.Open("a", Page).Should().BeSameAs(a);
        pages.Should().Equal(b, a);
        pages.TryGet("a").Should().BeNull();
        pages.Current.Should().BeSameAs(a);
    }

    [Fact]
    public void ASwitchThatACallbackMade_Completes_AndTheFirstFailureIsThrown()
    {
        using var pages = Pages();
        var a = pages.Open("a", name => Page(name, () => throw new NotSupportedException("destruct failed")));
        pages.CollectionChanged += (_, e) =>
        {
            if (e.NewItems is null) return;
            pages.Current = pages.TryGet("b");
            pages.TryGet("b")!.Dispose();
        };

        // The refusal of the setter comes before the failure of the leave.
        pages.Invoking(p => p.Open("b", Page)).Should().Throw<InvalidOperationException>()
            .WithMessage("*not a member*");

        a.Status.Should().Be(ConstructionStatus.Disposed);
        pages.Current.Should().BeNull();
        pages.Select(child => child.Name).Should().Equal("b");
    }

    [Fact]
    public void ACurrentChildWithoutAKey_IsNotRemembered()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        pages.Open("a", Page);
        var unkeyed = Page("u");
        pages.Add(unkeyed);
        pages.Current = unkeyed;

        pages.Reconstruct();

        pages.Current.Should().BeNull();
    }

    [Fact]
    public void AnOpenWhileDestructing_ChangesNoSelection()
    {
        using var pages = Pages();
        IComponentVM? b = null;
        var a = pages.Open("a", name => Page(name, () => b ??= pages.Open("b", Page)));

        pages.Destruct();
        pages.Should().Equal(a, b!);
        pages.Current.Should().BeNull();

        pages.Construct();
        pages.Current.Should().BeSameAs(a);
        pages.TryGet("b").Should().BeSameAs(b);
    }

    [Fact]
    public void AnUnknownRetention_IsRefused()
    {
        var create = () => Pages((KeyedRetention)2);
        create.Should().Throw<ArgumentOutOfRangeException>().WithParameterName("retention");
    }

    [Fact]
    public async Task AChildThatAnotherThreadRemoved_StaysAlive_UnderContention()
    {
        // The other thread's Remove holds its transaction in the subscriber, so the container's own
        // Remove throws. It has not taken the child out then (rule 7).
        const int Rounds = 20_000;
        KeyedCompositeVM<string, IComponentVM> pages = null!;
        IComponentVM a = null!;
        var removed = false;
        using var barrier = new Barrier(2);
        var remover = Task.Factory.StartNew(() =>
        {
            for (var round = 0; round < Rounds; round++)
            {
                barrier.SignalAndWait();
                Thread.SpinWait(round % 40);
                removed = false;
                try
                {
                    removed = pages.Remove(a);
                    if (removed && round % 2 == 0) pages.Add(a);
                }
                catch (InvalidOperationException)
                {
                    // The container's own removal holds the transaction.
                }
                barrier.SignalAndWait();
            }
        }, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);

        var stolen = 0;
        for (var round = 0; round < Rounds; round++)
        {
            pages = Pages();
            a = pages.Open("a", Page);
            pages.CollectionChanged += (_, _) => Thread.SpinWait(500);
            barrier.SignalAndWait();
            Thread.SpinWait(round / 40 % 40);
            try { pages.Close("a"); }
            catch (InvalidOperationException)
            {
                // The other thread's removal was refused or won.
            }
            barrier.SignalAndWait();
            if (removed && a.Status == ConstructionStatus.Disposed) stolen++;
        }
        await remover;

        stolen.Should().Be(0);
    }

    [Fact]
    public async Task TheKeysFollowTheMembers_UnderContention()
    {
        using var pages = Pages();
        string[] keys = ["0", "1", "2", "3", "4"];

        void Work(int seed)
        {
            for (var step = 0; step < 500; step++)
            {
                var key = keys[(seed + step) % keys.Length];
                try
                {
                    if (step % 3 == 0) pages.Close(key);
                    else pages.Open(key, Page);
                    if (step % 7 == 0 && pages.Current is { } current) pages.Remove(current);
                }
                catch (InvalidOperationException)
                {
                    // A concurrent call or change was refused.
                }
            }
        }

        await Task.WhenAll(Enumerable.Range(0, 4).Select(seed => Task.Run(() => Work(seed))));

        // The composite can be empty: a Remove takes the last child while an Open still runs, and that
        // Open refuses the other calls. OnlyContain would fail then.
        var members = pages.Snapshot();
        members.Should().NotContain(child => child.Status != ConstructionStatus.Constructed);
        foreach (var key in keys)
        {
            if (pages.TryGet(key) is not { } child) continue;
            members.Should().Contain(child);
            child.Name.Should().Be(key);
        }
        pages.Close("0"); // No call is left running.
    }
}
