using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: KEYED-001 to KEYED-005 — a composite that opens one child per key
/// (spec/06-composite-vm.md §10; ADR-0452).
/// </summary>
public sealed class KeyedCompositeConformanceTests : IDisposable
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];
    private readonly List<string> _created = [];

    /// <summary>A child that records its construct, destruct and dispose hooks.</summary>
    private sealed class Page(string name, MessageHub hub, List<string> log)
        : ComponentVMBase(name, hub, new TestDispatcher())
    {
        internal bool FailsConstruct { get; init; }
        internal bool FailsDestruct { get; set; }

        public override ViewModelType Type => ViewModelType.Component;

        protected override void OnConstruct()
        {
            log.Add($"construct {Name}");
            if (FailsConstruct) throw new NotSupportedException($"construct {Name} failed");
        }

        protected override void OnDestruct()
        {
            log.Add($"destruct {Name}");
            if (FailsDestruct) throw new NotSupportedException($"destruct {Name} failed");
        }

        protected override void OnDispose() => log.Add($"dispose {Name}");
    }

    public void Dispose() => _hub.Dispose();

    private Page Create(string key)
    {
        _created.Add(key);
        return new Page(key, _hub, _log);
    }

    private CompositeVM<Page> Other() => CompositeVM<Page>.Builder().Name("other")
        .Services(_hub, new TestDispatcher()).Children(() => []).Build();

    /// <summary>A Constructed composite, whose hub messages go to the log.</summary>
    private KeyedCompositeVM<string, Page> Pages(KeyedRetention? retention = null)
    {
        var pages = retention is { } policy
            ? new KeyedCompositeVM<string, Page>("pages", _hub, new TestDispatcher(), policy)
            : new KeyedCompositeVM<string, Page>("pages", _hub, new TestDispatcher());
        pages.Construct();
        _hub.Messages.Subscribe(message =>
        {
            if (!ReferenceEquals(message.SenderObject, pages)) return;
            if (message is ICollectionChangedMessage<Page> change) _log.Add($"{change.Action}");
            if (message is IPropertyChangedMessage<object> property) _log.Add(property.PropertyName);
        });
        return pages;
    }

    /// <summary>KEYED-001: Open creates one child per key, and finds and selects it again.</summary>
    [Fact, Trait("Conformance", "KEYED-001")]
    public void KEYED_001_Open_CreatesOneChildPerKey_AndSelectsItAgain()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        var seen = new List<Page?>();
        pages.CollectionChanged += (_, _) => seen.Add(pages.TryGet("a"));

        var a = pages.Open("a", Create);

        _created.Should().Equal("a");
        pages.Should().Equal(a);
        a.Status.Should().Be(ConstructionStatus.Constructed);
        pages.Current.Should().BeSameAs(a);
        pages.ActiveKey.Should().Be("a");
        pages.TryGet("a").Should().BeSameAs(a);
        seen.Should().Equal(a);
        pages.TryGet("b").Should().BeNull();

        pages.Open("b", Create);
        pages.ActiveKey.Should().Be("b");
        pages.Open("a", Create).Should().BeSameAs(a);
        _created.Should().Equal("a", "b");
        pages.Current.Should().BeSameAs(a);
        pages.ActiveKey.Should().Be("a");

        var unkeyed = new Page("u", _hub, _log);
        pages.Add(unkeyed);
        pages.Current = unkeyed;
        pages.ActiveKey.Should().BeNull();

        pages.Current = null;
        pages.ActiveKey.Should().BeNull();
        pages.Select(page => page.Name).Should().Equal("a", "b", "u");
    }

    /// <summary>KEYED-001: a key can open before the construct.</summary>
    [Fact, Trait("Conformance", "KEYED-001")]
    public void KEYED_001_Open_BeforeConstruct_AddsAndSelectsWithoutAConstruct()
    {
        using var pages = new KeyedCompositeVM<string, Page>("pages", _hub, new TestDispatcher());

        var a = pages.Open("a", Create);
        pages.Current.Should().BeSameAs(a);
        a.Status.Should().Be(ConstructionStatus.Destructed);

        pages.Construct();
        pages.Current.Should().BeSameAs(a);
        a.Status.Should().Be(ConstructionStatus.Constructed);
    }

    /// <summary>KEYED-002: the previous child leaves after the switch.</summary>
    [Fact, Trait("Conformance", "KEYED-002")]
    public void KEYED_002_DisposeInactive_EndsThePreviousChildAfterTheSwitch()
    {
        using var pages = Pages();
        var a = pages.Open("a", Create);
        _log.Clear();

        var b = pages.Open("b", Create);

        _log.Should().Equal("construct b", "Add", "Current", "Remove", "destruct a", "dispose a");
        a.Status.Should().Be(ConstructionStatus.Disposed);
        pages.Should().Equal(b);
        pages.TryGet("a").Should().BeNull();
        pages.Current.Should().BeSameAs(b);
    }

    /// <summary>KEYED-002: an Open ends only the child that it replaces.</summary>
    [Fact, Trait("Conformance", "KEYED-002")]
    public void KEYED_002_Open_EndsOnlyTheChildThatItReplaces()
    {
        using var pages = Pages();
        var b = pages.Open("b", Create);
        pages.Current = null;
        var c = pages.Open("c", Create);
        b.Status.Should().Be(ConstructionStatus.Constructed);
        pages.TryGet("b").Should().BeSameAs(b);

        pages.Current = b;
        c.Status.Should().Be(ConstructionStatus.Constructed);
        pages.TryGet("c").Should().BeSameAs(c);

        _created.Clear();
        pages.Open("c", Create).Should().BeSameAs(c);
        _created.Should().BeEmpty();
        b.Status.Should().Be(ConstructionStatus.Disposed);
        pages.Should().Equal(c);

        var returned = false;
        using var subscription = _hub.Messages.Subscribe(message =>
        {
            if (returned || !ReferenceEquals(message.SenderObject, pages) ||
                message is not IPropertyChangedMessage<object>) return;
            returned = true;
            pages.Current = c;
        });
        var d = pages.Open("d", Create);
        pages.Current.Should().BeSameAs(c);
        c.Status.Should().Be(ConstructionStatus.Constructed);
        pages.ActiveKey.Should().Be("c");
        pages.Should().Equal(c, d);
    }

    /// <summary>KEYED-002: an Open ends the child that was active before a destruct.</summary>
    [Fact, Trait("Conformance", "KEYED-002")]
    public void KEYED_002_Open_EndsTheChildThatWasActiveBeforeADestruct()
    {
        using var pages = Pages();
        var a = pages.Open("a", Create);
        pages.Destruct();
        var b = pages.Open("b", Create);
        pages.Construct();

        a.Status.Should().Be(ConstructionStatus.Disposed);
        pages.Should().Equal(b);
        pages.TryGet("a").Should().BeNull();
        pages.Current.Should().BeSameAs(b);
        b.Status.Should().Be(ConstructionStatus.Constructed);
    }

    /// <summary>KEYED-002: RetainAll keeps the previous child and its key.</summary>
    [Fact, Trait("Conformance", "KEYED-002")]
    public void KEYED_002_RetainAll_KeepsThePreviousChild()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        var a = pages.Open("a", Create);
        var b = pages.Open("b", Create);

        a.Status.Should().Be(ConstructionStatus.Constructed);
        pages.Current.Should().BeSameAs(b);
        pages.Should().Equal(a, b);
        pages.TryGet("a").Should().BeSameAs(a);
    }

    /// <summary>KEYED-003: a failed create or add keeps the previous child.</summary>
    [Fact, Trait("Conformance", "KEYED-003")]
    public void KEYED_003_FailedCreateOrAdd_KeepsThePreviousChild()
    {
        using var pages = Pages();
        var a = pages.Open("a", Create);
        using var other = Other();
        var owned = new Page("owned", _hub, _log) { FailsConstruct = true };
        other.Add(owned);
        var failing = new Page("b", _hub, _log) { FailsConstruct = true };

        (Func<string, Page> Create, string Error)[] cases =
        [
            (_ => throw new NotSupportedException("create failed"), "create failed"),
            (_ => failing, "construct b failed"),
            (_ => a, "*already contains*"),
            (_ => owned, "construct owned failed"),
        ];
        foreach (var (create, error) in cases)
        {
            _log.Clear();
            pages.Invoking(p => p.Open("b", create)).Should().Throw<Exception>().WithMessage(error);

            pages.Should().Equal(a);
            pages.Current.Should().BeSameAs(a);
            a.Status.Should().Be(ConstructionStatus.Constructed);
            pages.ActiveKey.Should().Be("a");
            pages.TryGet("a").Should().BeSameAs(a);
            pages.TryGet("b").Should().BeNull();
            _log.Should().NotContain(["Add", "Remove", "Current"]);
        }

        failing.Status.Should().Be(ConstructionStatus.Disposed);
        failing.Parent.Should().BeNull();
        other.Should().Equal(owned);
        owned.Status.Should().Be(ConstructionStatus.Destructed);
    }

    /// <summary>KEYED-003: a failure of the leave is thrown when the switch is complete.</summary>
    [Fact, Trait("Conformance", "KEYED-003")]
    public void KEYED_003_FailureOfTheLeave_IsThrownAfterTheSwitch()
    {
        using var pages = Pages();
        var a = pages.Open("a", Create);
        a.FailsDestruct = true;

        pages.Invoking(p => p.Open("b", Create)).Should().Throw<NotSupportedException>()
            .WithMessage("destruct a failed");

        pages.Select(page => page.Name).Should().Equal("b");
        pages.ActiveKey.Should().Be("b");
        pages.Current.Should().BeSameAs(pages.TryGet("b"));
        a.Status.Should().Be(ConstructionStatus.Disposed);
    }

    /// <summary>KEYED-004: Close ends a child, and a child that leaves in another way loses its key.</summary>
    [Fact, Trait("Conformance", "KEYED-004")]
    public void KEYED_004_Close_EndsAChild_AndOtherLeavesDropTheKey()
    {
        var pages = Pages(KeyedRetention.RetainAll);
        var opened = "abcdef".Select(key => pages.Open(key.ToString(), Create)).ToArray();
        var (a, b, c, d, e, f) = (opened[0], opened[1], opened[2], opened[3], opened[4], opened[5]);
        _log.Clear();

        pages.Close("x").Should().BeFalse();
        pages.Close("a").Should().BeTrue();
        pages.Close("f").Should().BeTrue();
        _log.Should().Equal(
            "Remove", "destruct a", "dispose a", "Current", "Remove", "destruct f", "dispose f");
        new[] { a.Status, f.Status }.Should().AllBeEquivalentTo(ConstructionStatus.Disposed);
        pages.Should().Equal(b, c, d, e);
        pages.Current.Should().BeNull();
        pages.ActiveKey.Should().BeNull();

        pages.Remove(b);
        pages.TryGet("b").Should().BeNull();
        pages[0] = new Page("n", _hub, _log);
        pages.TryGet("c").Should().BeNull();
        using var other = Other();
        other.Add(d);
        pages.TryGet("d").Should().BeNull();
        pages.TryGet("e").Should().BeSameAs(e);
        pages.Clear();
        pages.TryGet("e").Should().BeNull();
        new[] { b, c, d, e }.Should().OnlyContain(page => page.Status == ConstructionStatus.Constructed);

        foreach (var page in new[] { b, c, d, e }) pages.Add(page);
        pages.Current = d;
        "bcde".Should().Match(keys => keys.All(key => pages.TryGet(key.ToString()) == null));
        pages.ActiveKey.Should().BeNull();
        _created.Clear();
        pages.Open("b", Create);
        _created.Should().Equal("b");

        pages.Dispose();
        pages.TryGet("b").Should().BeNull();
        pages.ActiveKey.Should().BeNull();
        pages.Close("b").Should().BeFalse();
        var late = new Page("late", _hub, _log);
        pages.Invoking(p => p.Open("b", _ => late)).Should().Throw<ObjectDisposedException>();
        late.Status.Should().Be(ConstructionStatus.Disposed);
    }

    /// <summary>KEYED-005: one Open or Close runs at a time, on any thread.</summary>
    [Fact, Trait("Conformance", "KEYED-005")]
    public async Task KEYED_005_OpenAndClose_AreRefusedWhileOneRuns()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        var a = pages.Open("a", Create);

        void AssertBusy()
        {
            pages.Invoking(p => p.Open("d", Create)).Should().Throw<InvalidOperationException>()
                .WithMessage("*already opening or closing*");
            pages.Invoking(p => p.Close("a")).Should().Throw<InvalidOperationException>()
                .WithMessage("*already opening or closing*");
        }

        var b = pages.Open("b", key =>
        {
            AssertBusy();
            return Create(key);
        });
        _created.Should().Equal("a", "b");
        pages.TryGet("a").Should().BeSameAs(a);
        pages.Current.Should().BeSameAs(b);

        using var creating = new ManualResetEventSlim();
        using var proceed = new ManualResetEventSlim();
        var opener = Task.Run(() => pages.Open("c", key =>
        {
            creating.Set();
            proceed.Wait(TimeSpan.FromSeconds(10)).Should().BeTrue();
            return Create(key);
        }));
        creating.Wait(TimeSpan.FromSeconds(10)).Should().BeTrue();
        try
        {
            AssertBusy();
            pages.Should().Equal(a, b);
        }
        finally { proceed.Set(); }
        (await opener).Should().BeSameAs(pages.Current);
        pages.ActiveKey.Should().Be("c");
        _created.Should().Equal("a", "b", "c");
    }

    /// <summary>KEYED-005: a reconstruct restores the active key.</summary>
    [Fact, Trait("Conformance", "KEYED-005")]
    public void KEYED_005_Reconstruct_RestoresTheActiveKey()
    {
        using var pages = Pages(KeyedRetention.RetainAll);
        var a = pages.Open("a", Create);
        var b = pages.Open("b", Create);

        pages.Open("a", Create);
        pages.Reconstruct();
        pages.Current.Should().BeSameAs(a);
        pages.ActiveKey.Should().Be("a");
        new[] { a, b }.Should().OnlyContain(page => page.Status == ConstructionStatus.Constructed);

        pages.Current = null;
        pages.Reconstruct();
        pages.Current.Should().BeNull();

        pages.Open("a", Create);
        pages.Destruct();
        pages.Remove(a);
        pages.Construct();
        pages.Current.Should().BeNull();
    }
}
