using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// No frame keeps an object reachable through a native or announcement node
/// (R15.3, R17.2). Each object is made in a method that is not inlined, so
/// that no local of the test refers to it, and each reader keeps the
/// dependency: it is not evaluated again.
/// </summary>
[Collection("Reactive")]
public sealed class NativeNodeRetentionTests : NativeTrackingTests
{
    /// <summary>Holds what a reader's getter reads, so that the test can drop it.</summary>
    private sealed class Slot<T> where T : class
    {
        internal T? Value { get; set; }
    }

    /// <summary>Several rounds: a <c>ConditionalWeakTable</c> that nothing refers to frees its entries in its second finalization.</summary>
    private static void Collect()
    {
        for (var round = 0; round < 3; round++)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
        }
    }

    /// <summary>Makes the object, lets a computed read it, disposes it and drops it from the slot.</summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static (WeakReference Object, Watch<object?> Reader) ReadAndDispose<T>(
        Func<T> make, Func<T, object?> read, Action<T> dispose) where T : class
    {
        var slot = new Slot<T> { Value = make() };
        var reader = new Watch<object?>(new MessageHub(), () => slot.Value is { } value ? read(value) : null);
        reader.Sources().Should().NotBeEmpty();
        var weak = new WeakReference(slot.Value);
        dispose(slot.Value!);
        slot.Value = null;
        return (weak, reader);
    }

    [Fact]
    public void A_Disposed_ExpandableState_Is_Not_Retained_By_A_Frame()
    {
        // R17.2.
        var (state, reader) = ReadAndDispose(() => new ExpandableState(), state => state.IsExpanded, state => state.Dispose());
        Collect();
        state.IsAlive.Should().BeFalse();
        reader.Sources().Should().Equal("Native IsExpanded");
    }

    [Fact]
    public void A_Disposed_Source_Of_An_Announcement_Node_Is_Not_Retained_By_A_Frame()
    {
        // R15.3, R17.1, R17.2.
        var (source, reader) = ReadAndDispose(() => new LegacyVM(new MessageHub()),
            vm => ReactiveGraph.Read(vm, nameof(vm.Count), () => vm.Count), vm => vm.Dispose());
        Collect();
        source.IsAlive.Should().BeFalse();
        reader.Sources().Should().BeEmpty("the graph release removed the edge");
    }

    [Fact]
    public void A_Disposed_View_Model_Is_Not_Retained_By_A_Frame_That_Read_A_Native_Property()
    {
        // R17.1, R17.2.
        var (vm, reader) = ReadAndDispose(() => new LabelVM(new MessageHub()), vm => vm.Model, vm => vm.Dispose());
        Collect();
        vm.IsAlive.Should().BeFalse();
        reader.Sources().Should().BeEmpty("the graph release removed the edge");
    }

    [Fact]
    public void A_Node_Keeps_Neither_A_Live_Decorator_Nor_The_View_Model_It_Wraps_Alive()
    {
        // R15.3, R17.2.
        var (decorator, wrapped, reader) = Follow();
        Collect();
        decorator.IsAlive.Should().BeFalse();
        wrapped.IsAlive.Should().BeFalse();
        reader.Sources().Should().Equal("Announcement Label", "Announcement Label");

        [MethodImpl(MethodImplOptions.NoInlining)]
        static (WeakReference Decorator, WeakReference Wrapped, Watch<string?> Reader) Follow()
        {
            var inner = new LabelVM(new MessageHub());
            var slot = new Slot<LabelDecorator> { Value = new LabelDecorator(inner) };
            var reader = new Watch<string?>(new MessageHub(),
                () => slot.Value is { } value ? ReactiveGraph.Read(value, "Label", () => value.Label) : null);
            var weak = new WeakReference(slot.Value);
            slot.Value = null;
            return (weak, new WeakReference(inner), reader);
        }
    }

    [Fact]
    public void Short_Lived_Decorators_Leave_No_Nodes_On_The_View_Model_They_Wrap()
    {
        // R15.3: each evaluation makes a decorator, reads through it and drops it.
        var hub = new MessageHub();
        var inner = new LabelVM(hub);
        var made = new List<WeakReference>();
        var reader = Run();
        Collect();
        made.Should().HaveCount(2_001);
        made.Count(weak => weak.IsAlive).Should().Be(0);
        reader.Sources().Should().Equal("Announcement Label", "Announcement Label");

        [MethodImpl(MethodImplOptions.NoInlining)]
        Watch<string> Run()
        {
            var watch = new Watch<string>(hub, () =>
            {
                var decorator = new LabelDecorator(inner);
                made.Add(new WeakReference(decorator));
                return ReactiveGraph.Read(decorator, "Label", () => decorator.Label);
            });
            for (var i = 0; i < 2_000; i++) watch.Invalidate(nameof(watch.Value));
            return watch;
        }
    }

    [Fact]
    public void A_Followed_Decorator_Releases_Its_Readers_At_The_Disposal_Of_The_View_Model()
    {
        // R15.3, R17.1: a followed source refers to its readers until then.
        var inner = new LabelVM(new MessageHub());
        var decorator = new LabelDecorator(inner);
        var reader = Read(decorator);
        Collect();
        reader.IsAlive.Should().BeTrue();

        inner.Dispose();
        Collect();
        reader.IsAlive.Should().BeFalse();
        GC.KeepAlive(decorator);

        [MethodImpl(MethodImplOptions.NoInlining)]
        static WeakReference Read(LabelDecorator decorator)
            => new(new Watch<string>(new MessageHub(), () => ReactiveGraph.Read(decorator, "Label", () => decorator.Label)));
    }
}
